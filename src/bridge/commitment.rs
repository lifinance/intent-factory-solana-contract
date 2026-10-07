//! The v2 (cross-chain) intent commitment: terms, salt and intent hash.
//!
//! A v1 intent commits to on-chain outcomes — `(destination, min_amount)` pairs
//! the program asserts by balance delta. A cross-chain intent has no such
//! outcome: the value leaves via a carrier and the delivery happens on another
//! chain. v2 therefore commits to the *terms of the delivery* instead, by folding
//! them into the 32-byte `salt` the intent hash already carries:
//!
//! ```text
//! terms = dest_chain_id(LE) ‖ recipient ‖ dest_token                    (72 bytes)
//! salt  = sha256("isv2-salt" ‖ funder ‖ terms [‖ nonce(LE)])
//! hash  = sha256("isv2" ‖ funder ‖ mint ‖ salt ‖ executor
//!                ‖ 0x01 ‖ custody_slot ‖ min_in_rate(LE) ‖ min_out_rate(LE, 16))
//! ```
//!
//! The deposit amount is not a commitment field: two deposits by the same funder
//! with identical terms, nonce and rates share an address, and uniqueness rests
//! on the nonce. The two rate words are fixed-point shares (see `ratio`): the
//! share of the vault balance the carrier must take, and the output it must
//! promise per unit it takes. `policy::bind` compares the carrier's own bytes
//! against them in proportion to what the vault actually holds.
//!
//! `execute_bridge` never receives the salt: it decodes the carrier instruction,
//! rebuilds the terms from the bytes it is about to execute, recomputes the salt,
//! and derives the PDA. A route whose terms differ from the ones committed at
//! mint therefore yields a different PDA and fails `InvalidPda` — the commitment
//! is verified by address derivation, with no separate comparison to get wrong.
//!
//! The field order of the intent hash is v1's, with `transfer_nb` pinned to 1 and
//! the single destination slot holding the sentinel from [`custody_slot`] — so
//! the two encodings read side by side, and the `isv2` domain separator makes a
//! v1 and a v2 preimage impossible to confuse.
//!
//! Both v2 instructions commit through [`commit_v2`] rather than calling
//! [`salt_v2`] and [`hash_intent_v2`] themselves, so the custody-slot convention
//! is stated once and cannot be mis-spelled at a call site.

use pinocchio::{error::ProgramError, Address};
use sha2::{Digest, Sha256};

use crate::bridge::reader::read_bytes32;
use crate::errors::IntentSolverError;
use crate::helpers::read_u64_le;
use crate::intent_hash::INTENT_PDA_SEED;

/// Domain separator for the v2 intent hash. Distinct from `isv1`, so a v1 and a
/// v2 intent can never collide even with otherwise identical fields.
pub const PREIMAGE_DOMAIN_V2: &[u8] = b"isv2";

/// Domain separator for the v2 salt preimage.
pub const SALT_DOMAIN_V2: &[u8] = b"isv2-salt";

/// Every v2 intent commits to exactly one destination slot — the custody sentinel.
pub const BRIDGE_TRANSFER_NB: u8 = 1;

/// `flags` bit 0: the intent is perpetual, so the salt carries no nonce.
pub const FLAG_PERPETUAL: u8 = 1;

/// The user-intent terms a cross-chain bundle commits to.
///
/// Normalized across carriers on purpose: this is what the *user* asked for
/// (where the value goes, to whom, in what asset), never a carrier's internal
/// plumbing. Carrier-specific pins (oracles, settlers, provers) are deliberately
/// absent — each carrier's decoder pins them as code constants, and hashing
/// them here would make the deposit address carrier-specific.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Terms {
    pub dest_chain_id: u64,
    pub recipient: [u8; 32],
    pub dest_token: [u8; 32],
}

impl Terms {
    pub const LEN: usize = 8 + 32 + 32;

    /// `dest_chain_id(LE) ‖ recipient ‖ dest_token`. Non-Solana addresses are
    /// right-aligned in their 32-byte word by the encoder that produced them (an
    /// EVM address is 12 zero bytes then 20 significant ones), so this encoding
    /// is VM-agnostic.
    pub fn encode(&self) -> [u8; Self::LEN] {
        let mut out = [0u8; Self::LEN];
        out[..8].copy_from_slice(&self.dest_chain_id.to_le_bytes());
        out[8..40].copy_from_slice(&self.recipient);
        out[40..].copy_from_slice(&self.dest_token);
        out
    }

    /// The inverse of `encode`, on the shared cursor readers.
    ///
    /// `execute_bridge` never calls this — it rebuilds the terms from the
    /// carrier's own bytes, because a caller proposing a route must not be
    /// allowed to state the delivery. `refund_foreign_bridge` does, because a
    /// refund performs no delivery: wrong terms simply derive a different
    /// address and fail `InvalidPda` with the funds untouched. That is the same
    /// argument v1 already makes for `bound_mint` travelling in data.
    ///
    /// `read_bytes32` rather than `read_address`: `recipient` and `dest_token`
    /// are frequently EVM words right-aligned in 32 bytes, not Solana addresses.
    pub fn decode(rest: &[u8], cursor: &mut usize) -> Result<Self, ProgramError> {
        // Field order IS the wire order — this must read as `encode` reversed.
        let dest_chain_id = read_u64_le(rest, cursor)?;
        let recipient = read_bytes32(rest, cursor)?;
        let dest_token = read_bytes32(rest, cursor)?;
        Ok(Terms {
            dest_chain_id,
            recipient,
            dest_token,
        })
    }
}

/// `sha256("isv2-salt" ‖ funder ‖ terms [‖ nonce(LE)])`.
///
/// A perpetual intent omits the nonce entirely (rather than hashing a zero), so
/// its deposit address is a pure function of who funds it and what it promises —
/// the same user asking for the same delivery reuses one address, matching v1's
/// perpetual semantics.
pub fn salt_v2(funder: &Address, terms: &Terms, nonce: Option<u64>) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(SALT_DOMAIN_V2);
    hasher.update(funder.as_ref());
    hasher.update(terms.encode());
    if let Some(nonce) = nonce {
        hasher.update(nonce.to_le_bytes());
    }
    hasher.finalize().into()
}

/// `sha256("isv2" ‖ funder ‖ mint ‖ salt ‖ executor ‖ 0x01
/// ‖ custody_slot ‖ min_in_rate(LE) ‖ min_out_rate(LE, 16))` — v1's field order with
/// `transfer_nb = 1`, then the two rates.
///
/// The two rates are hash fields rather than salt fields on purpose. The salt
/// is rebuilt from the carrier's decoded values, so it can only express
/// equality; a floor is an inequality, so it travels in instruction data,
/// enters the hash from there, and the policy compares the carrier's promise
/// against it. `min_in_rate` is the share of the vault balance the carrier must
/// take; `min_out_rate` is the destination output it must promise per raw unit
/// it takes, in raw units of the committed destination token. Both are
/// fixed-point over `ratio::RATE_SCALE`.
pub fn hash_intent_v2(
    funder: &Address,
    mint: &Address,
    salt: &[u8; 32],
    executor: &Address,
    custody_slot: &Address,
    min_in_rate: u64,
    min_out_rate: u128,
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(PREIMAGE_DOMAIN_V2);
    hasher.update(funder.as_ref());
    hasher.update(mint.as_ref());
    hasher.update(salt.as_slice());
    hasher.update(executor.as_ref());
    hasher.update([BRIDGE_TRANSFER_NB]);
    hasher.update(custody_slot.as_ref());
    hasher.update(min_in_rate.to_le_bytes());
    hasher.update(min_out_rate.to_le_bytes());
    hasher.finalize().into()
}

/// The address a v2 intent hash pins into its single destination slot: the
/// program's own id.
///
/// v1 hashes `(transfer_nb, destinations[], mins[])` — real accounts the program
/// will assert deltas on. A v2 intent has exactly one "destination" and it cannot
/// be named at mint time, because the carrier's escrow does not exist yet. The
/// slot therefore holds a sentinel that is constant per deployment and can never
/// collide with a destination a depositor would choose.
///
/// Named, rather than passed positionally, so that no instruction file ever
/// spells the convention: every v2 commitment goes through `commit_v2`. Passing
/// this by hand is how a transposition with `executor` would compile cleanly and
/// silently change every deposit address.
#[inline(always)]
pub fn custody_slot(program_id: &Address) -> &Address {
    program_id
}

/// A v2 intent's commitment and the vault address it derives.
pub struct IntentV2 {
    pub salt: [u8; 32],
    pub hash: [u8; 32],
    pub address: Address,
    pub bump: u8,
}

/// Terms → salt → hash → PDA, in one step.
///
/// The single entry point for both v2 instructions. Returning the salt alongside
/// the hash is what lets a caller log the diagnostic and build its signer seeds
/// without re-deriving anything.
#[allow(clippy::too_many_arguments)]
pub fn commit_v2(
    program_id: &Address,
    funder: &Address,
    mint: &Address,
    terms: &Terms,
    nonce: Option<u64>,
    executor: &Address,
    min_in_rate: u64,
    min_out_rate: u128,
) -> Result<IntentV2, ProgramError> {
    let salt = salt_v2(funder, terms, nonce);
    let hash = hash_intent_v2(
        funder,
        mint,
        &salt,
        executor,
        custody_slot(program_id),
        min_in_rate,
        min_out_rate,
    );
    let (address, bump) =
        Address::derive_program_address(&[INTENT_PDA_SEED, hash.as_ref()], program_id)
            .ok_or(IntentSolverError::InvalidPda)?;
    Ok(IntentV2 {
        salt,
        hash,
        address,
        bump,
    })
}

/// Materializes the byte string `salt_v2` hashes. Tests and formal-verification
/// harnesses only; pinned to `salt_v2` by `salt_preimage_matches_salt_v2`.
#[cfg(any(test, kani))]
pub fn salt_preimage_v2(funder: &Address, terms: &Terms, nonce: Option<u64>) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(SALT_DOMAIN_V2);
    v.extend_from_slice(funder.as_ref());
    v.extend_from_slice(&terms.encode());
    if let Some(nonce) = nonce {
        v.extend_from_slice(&nonce.to_le_bytes());
    }
    v
}

/// Materializes the byte string `hash_intent_v2` hashes. Tests and
/// formal-verification harnesses only; pinned by `preimage_matches_hash_v2`.
#[cfg(any(test, kani))]
pub fn intent_preimage_v2(
    funder: &Address,
    mint: &Address,
    salt: &[u8; 32],
    executor: &Address,
    custody_slot: &Address,
    min_in_rate: u64,
    min_out_rate: u128,
) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(PREIMAGE_DOMAIN_V2);
    v.extend_from_slice(funder.as_ref());
    v.extend_from_slice(mint.as_ref());
    v.extend_from_slice(salt.as_slice());
    v.extend_from_slice(executor.as_ref());
    v.push(BRIDGE_TRANSFER_NB);
    v.extend_from_slice(custody_slot.as_ref());
    v.extend_from_slice(&min_in_rate.to_le_bytes());
    v.extend_from_slice(&min_out_rate.to_le_bytes());
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::intent_hash::hash_intent;

    fn addr(byte: u8) -> Address {
        Address::new_from_array([byte; 32])
    }

    fn terms() -> Terms {
        Terms {
            dest_chain_id: 8453,
            recipient: [0x66; 32],
            dest_token: [0x77; 32],
        }
    }

    fn baseline_hash() -> [u8; 32] {
        hash_intent_v2(
            &addr(0x11),
            &addr(0x22),
            &[0x33; 32],
            &addr(0x44),
            &addr(0x55),
            3,
            5,
        )
    }

    /// Known-answer test: freezes the v2 intent-hash preimage layout. The
    /// TypeScript SDK reproduces this vector; any change here is a breaking
    /// protocol change that strands every deposit address already handed out:
    /// the 189-byte preimage is the wire contract.
    #[test]
    fn known_answer_vector_hash_v2() {
        let expected: [u8; 32] = [
            0xde, 0x29, 0x16, 0x36, 0xe7, 0x05, 0xdd, 0xa6, 0xdb, 0x6f, 0x5f, 0xd1, 0x39, 0xcf,
            0xa7, 0xce, 0xaa, 0x52, 0x60, 0xe0, 0xf6, 0xe5, 0x87, 0xb4, 0x18, 0x0d, 0x91, 0x58,
            0xeb, 0x62, 0x7d, 0x09,
        ];
        assert_eq!(baseline_hash(), expected);
    }

    /// Known-answer test for the nonced salt preimage.
    #[test]
    fn known_answer_vector_salt_v2_nonced() {
        let expected: [u8; 32] = [
            0x61, 0x78, 0xd0, 0x12, 0x49, 0xdc, 0xa1, 0xdb, 0x95, 0x4a, 0x2d, 0xb5, 0x99, 0x52,
            0x9d, 0x3e, 0xf3, 0x2d, 0x92, 0x19, 0x32, 0x71, 0xa0, 0x8d, 0xf4, 0x11, 0x06, 0x19,
            0x26, 0xc5, 0xd4, 0xc1,
        ];
        assert_eq!(salt_v2(&addr(0x11), &terms(), Some(42)), expected);
    }

    /// Known-answer test for the perpetual salt preimage (no nonce appended).
    #[test]
    fn known_answer_vector_salt_v2_perpetual() {
        let expected: [u8; 32] = [
            0x63, 0x91, 0x9a, 0x47, 0x6b, 0x81, 0xb4, 0xfe, 0x5b, 0xd9, 0x34, 0xd9, 0x59, 0x5e,
            0xd7, 0xe6, 0x7a, 0x9e, 0xe3, 0xaf, 0xd2, 0x9d, 0xe5, 0x46, 0x8a, 0xdf, 0x59, 0xe2,
            0x9f, 0xea, 0x22, 0xa2,
        ];
        assert_eq!(salt_v2(&addr(0x11), &terms(), None), expected);
    }

    #[test]
    fn every_hash_field_alters_the_digest() {
        let base = baseline_hash();
        let other = addr(0xAA);

        assert_ne!(
            base,
            hash_intent_v2(
                &other,
                &addr(0x22),
                &[0x33; 32],
                &addr(0x44),
                &addr(0x55),
                3,
                5
            )
        );
        assert_ne!(
            base,
            hash_intent_v2(
                &addr(0x11),
                &other,
                &[0x33; 32],
                &addr(0x44),
                &addr(0x55),
                3,
                5
            )
        );
        let mut salt2 = [0x33; 32];
        salt2[0] ^= 1;
        assert_ne!(
            base,
            hash_intent_v2(
                &addr(0x11),
                &addr(0x22),
                &salt2,
                &addr(0x44),
                &addr(0x55),
                3,
                5
            )
        );
        assert_ne!(
            base,
            hash_intent_v2(
                &addr(0x11),
                &addr(0x22),
                &[0x33; 32],
                &other,
                &addr(0x55),
                3,
                5
            )
        );
        assert_ne!(
            base,
            hash_intent_v2(
                &addr(0x11),
                &addr(0x22),
                &[0x33; 32],
                &addr(0x44),
                &other,
                3,
                5
            )
        );
        assert_ne!(
            base,
            hash_intent_v2(
                &addr(0x11),
                &addr(0x22),
                &[0x33; 32],
                &addr(0x44),
                &addr(0x55),
                4,
                5
            )
        );
        assert_ne!(
            base,
            hash_intent_v2(
                &addr(0x11),
                &addr(0x22),
                &[0x33; 32],
                &addr(0x44),
                &addr(0x55),
                3,
                6
            )
        );
    }

    #[test]
    fn every_terms_field_alters_the_salt() {
        let base = salt_v2(&addr(0x11), &terms(), Some(42));

        let mut chain = terms();
        chain.dest_chain_id = 42161;
        assert_ne!(base, salt_v2(&addr(0x11), &chain, Some(42)));

        let mut recipient = terms();
        recipient.recipient[31] ^= 1;
        assert_ne!(base, salt_v2(&addr(0x11), &recipient, Some(42)));

        let mut token = terms();
        token.dest_token[31] ^= 1;
        assert_ne!(base, salt_v2(&addr(0x11), &token, Some(42)));

        assert_ne!(base, salt_v2(&addr(0xAA), &terms(), Some(42)));
        assert_ne!(base, salt_v2(&addr(0x11), &terms(), Some(43)));
        assert_ne!(base, salt_v2(&addr(0x11), &terms(), None));
    }

    /// A v1 intent with one transfer check and a v2 intent over the same fields
    /// must not collide: only the domain separator distinguishes them.
    #[test]
    fn v1_and_v2_domains_are_separate() {
        let v1 = hash_intent(
            &addr(0x11),
            &addr(0x22),
            7,
            &[0x33; 32],
            &addr(0x44),
            1,
            &[addr(0x55)],
            &[3],
        );
        assert_ne!(v1, baseline_hash());
    }

    #[test]
    fn terms_decode_is_the_inverse_of_encode() {
        let encoded = terms().encode();
        let mut cursor = 0usize;
        assert_eq!(Terms::decode(&encoded, &mut cursor).unwrap(), terms());
        assert_eq!(cursor, Terms::LEN);
    }

    #[test]
    fn terms_decode_refuses_every_truncation() {
        let encoded = terms().encode();
        for width in 0..Terms::LEN {
            let mut cursor = 0usize;
            assert!(Terms::decode(&encoded[..width], &mut cursor).is_err());
        }
    }

    /// `commit_v2` must be exactly the composition of the three pinned
    /// primitives, with the custody slot being the program id and nothing else.
    /// This pins the convention in one place, so no call site passes the custody
    /// slot by position.
    #[test]
    fn commit_v2_pins_the_custody_slot_to_the_program_id() {
        let program_id = addr(0x99);
        let committed = commit_v2(
            &program_id,
            &addr(0x11),
            &addr(0x22),
            &terms(),
            Some(42),
            &addr(0x44),
            3,
            5,
        )
        .unwrap();

        let salt = salt_v2(&addr(0x11), &terms(), Some(42));
        assert_eq!(committed.salt, salt);
        assert_eq!(
            committed.hash,
            hash_intent_v2(
                &addr(0x11),
                &addr(0x22),
                &salt,
                &addr(0x44),
                &program_id,
                3,
                5
            )
        );

        let (expected, bump) = Address::derive_program_address(
            &[INTENT_PDA_SEED, committed.hash.as_ref()],
            &program_id,
        )
        .unwrap();
        assert_eq!(committed.address, expected);
        assert_eq!(committed.bump, bump);
    }

    /// Two deployments of the same program never share a vault, because the
    /// custody slot moves with the program id.
    #[test]
    fn commit_v2_separates_deployments() {
        let one = commit_v2(
            &addr(0x99),
            &addr(0x11),
            &addr(0x22),
            &terms(),
            Some(42),
            &addr(0x44),
            3,
            5,
        )
        .unwrap();
        let two = commit_v2(
            &addr(0x98),
            &addr(0x11),
            &addr(0x22),
            &terms(),
            Some(42),
            &addr(0x44),
            3,
            5,
        )
        .unwrap();
        assert_eq!(
            one.salt, two.salt,
            "the salt does not depend on the program id"
        );
        assert_ne!(one.hash, two.hash);
        assert_ne!(one.address, two.address);
    }

    #[test]
    fn terms_encoding_is_fixed_width() {
        assert_eq!(Terms::LEN, 72);
        let encoded = terms().encode();
        assert_eq!(&encoded[..8], &8453u64.to_le_bytes());
        assert_eq!(&encoded[8..40], &[0x66; 32]);
        assert_eq!(&encoded[40..], &[0x77; 32]);
    }

    #[test]
    fn preimage_matches_hash_v2() {
        let pre = intent_preimage_v2(
            &addr(0x11),
            &addr(0x22),
            &[0x33; 32],
            &addr(0x44),
            &addr(0x55),
            3,
            5,
        );
        // domain(4) + funder(32) + mint(32) + salt(32) + executor(32)
        // + transfer_nb(1) + custody(32) + min_in_rate(8) + min_out_rate(16)
        assert_eq!(pre.len(), 189);
        assert_eq!(&Sha256::digest(&pre)[..], &baseline_hash()[..]);
    }

    #[test]
    fn salt_preimage_matches_salt_v2() {
        let nonced = salt_preimage_v2(&addr(0x11), &terms(), Some(42));
        // domain(9) + funder(32) + terms(72) + nonce(8)
        assert_eq!(nonced.len(), 121);
        assert_eq!(
            &Sha256::digest(&nonced)[..],
            &salt_v2(&addr(0x11), &terms(), Some(42))[..]
        );

        let perpetual = salt_preimage_v2(&addr(0x11), &terms(), None);
        assert_eq!(perpetual.len(), 113);
        assert_eq!(
            &Sha256::digest(&perpetual)[..],
            &salt_v2(&addr(0x11), &terms(), None)[..]
        );
    }
}

/// Formal-verification harnesses — run with `cargo kani`.
///
/// The encoding half of the v2 address binding, as `intent_hash` states for v1:
/// both preimages have fixed lengths per shape, so no two shapes collide, and each
/// decodes back to every field, so the encoding is injective. Both hashes are
/// panic-free. SHA-256 collision resistance and the PDA syscall remain
/// assumptions, as for v1.
#[cfg(kani)]
mod verification {
    use super::*;

    fn any_address() -> Address {
        Address::new_from_array(kani::any())
    }

    fn any_terms() -> Terms {
        Terms {
            dest_chain_id: kani::any(),
            recipient: kani::any(),
            dest_token: kani::any(),
        }
    }

    fn word(bytes: &[u8], at: usize) -> u64 {
        u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
    }

    /// `field` sits at `at`, compared in 8-byte words rather than with `==` on the
    /// arrays, which CBMC would unroll byte by byte.
    fn holds(bytes: &[u8], at: usize, field: &[u8]) -> bool {
        word(bytes, at) == word(field, 0)
            && word(bytes, at + 8) == word(field, 8)
            && word(bytes, at + 16) == word(field, 16)
            && word(bytes, at + 24) == word(field, 24)
    }

    #[kani::proof]
    fn intent_preimage_v2_length_is_exact() {
        let salt: [u8; 32] = kani::any();
        let preimage = intent_preimage_v2(
            &any_address(),
            &any_address(),
            &salt,
            &any_address(),
            &any_address(),
            kani::any(),
            kani::any(),
        );
        assert_eq!(preimage.len(), 189);
    }

    /// Nonced and perpetual salts have different lengths, so one can never
    /// produce the other's preimage.
    #[kani::proof]
    fn salt_preimage_v2_length_separates_the_shapes() {
        let nonce: Option<u64> = if kani::any() { Some(kani::any()) } else { None };
        let preimage = salt_preimage_v2(&any_address(), &any_terms(), nonce);
        assert_eq!(preimage.len(), if nonce.is_some() { 121 } else { 113 });
    }

    #[kani::proof]
    fn intent_preimage_v2_is_injective() {
        let (funder, mint, executor, custody) =
            (any_address(), any_address(), any_address(), any_address());
        let salt: [u8; 32] = kani::any();
        let min_in_rate: u64 = kani::any();
        let min_out_rate: u128 = kani::any();
        let p = intent_preimage_v2(
            &funder,
            &mint,
            &salt,
            &executor,
            &custody,
            min_in_rate,
            min_out_rate,
        );
        assert!(holds(&p, 4, funder.as_ref()));
        assert!(holds(&p, 36, mint.as_ref()));
        assert!(holds(&p, 68, &salt));
        assert!(holds(&p, 100, executor.as_ref()));
        assert!(holds(&p, 133, custody.as_ref()));
        assert_eq!(word(&p, 165), min_in_rate);
        assert_eq!(
            u128::from_le_bytes(p[173..189].try_into().unwrap()),
            min_out_rate
        );
    }

    /// Within a shape (the length tells them apart) the salt preimage decodes back
    /// to every field.
    #[kani::proof]
    fn salt_preimage_v2_is_injective() {
        let funder = any_address();
        let terms = any_terms();
        let nonce: Option<u64> = if kani::any() { Some(kani::any()) } else { None };
        let p = salt_preimage_v2(&funder, &terms, nonce);
        assert!(holds(&p, 9, funder.as_ref()));
        assert_eq!(word(&p, 41), terms.dest_chain_id);
        assert!(holds(&p, 49, &terms.recipient));
        assert!(holds(&p, 81, &terms.dest_token));
        if let Some(nonce) = nonce {
            assert_eq!(word(&p, 113), nonce);
        }
    }

    #[kani::proof]
    #[kani::unwind(65)]
    fn hash_intent_v2_never_panics() {
        let salt: [u8; 32] = kani::any();
        let _ = hash_intent_v2(
            &any_address(),
            &any_address(),
            &salt,
            &any_address(),
            &any_address(),
            kani::any(),
            kani::any(),
        );
    }

    #[kani::proof]
    #[kani::unwind(65)]
    fn salt_v2_never_panics() {
        let nonce: Option<u64> = if kani::any() { Some(kani::any()) } else { None };
        let _ = salt_v2(&any_address(), &any_terms(), nonce);
    }
}
