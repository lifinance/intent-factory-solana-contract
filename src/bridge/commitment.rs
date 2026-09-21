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
//! hash  = sha256("isv2" ‖ funder ‖ mint ‖ amount_in(LE) ‖ salt ‖ executor
//!                ‖ 0x01 ‖ custody_slot ‖ min_amount(LE) ‖ min_out(LE, 16))
//! ```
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

pub const HINT_CHAIN: u8 = 1;
pub const HINT_RECIPIENT: u8 = 2;
pub const HINT_TOKEN: u8 = 4;
/// Every hint bit this program understands.
pub const HINT_ALL: u8 = HINT_CHAIN | HINT_RECIPIENT | HINT_TOKEN;

/// The user-intent terms a cross-chain bundle commits to.
///
/// Normalized across carriers on purpose: this is what the *user* asked for
/// (where the value goes, to whom, in what asset), never a carrier's internal
/// plumbing. Carrier-specific pins (oracles, settlers, provers) are deliberately
/// absent — they are the solver's business off-chain, and hashing them here would
/// make the deposit address carrier-specific.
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

/// What a carrier arm could bind from its own instruction bytes. `None` marks a
/// term this carrier's wire format cannot express, which the caller must supply
/// as a hint.
#[derive(Clone, Copy, Default, Debug)]
pub struct PartialTerms {
    pub dest_chain_id: Option<u64>,
    pub recipient: Option<[u8; 32]>,
    pub dest_token: Option<[u8; 32]>,
}

/// Terms supplied in the instruction data for fields the carrier cannot bind.
#[derive(Clone, Copy, Default, Debug)]
pub struct Hints {
    pub mask: u8,
    pub dest_chain_id: u64,
    pub recipient: [u8; 32],
    pub dest_token: [u8; 32],
}

/// Folds what the arm decoded together with what the caller hinted.
///
/// The asymmetry is the security property: a hint is accepted **only** for a term
/// the arm declares it cannot bind (`unbindable_mask`). A caller can therefore
/// never substitute its own value for a field that is present in the carrier
/// bytes — the strongest available source always wins, and a hint on a bindable
/// field is a refusal rather than a silent override.
pub fn resolve_terms(
    arm: PartialTerms,
    unbindable_mask: u8,
    hints: &Hints,
) -> Result<Terms, ProgramError> {
    if hints.mask & !unbindable_mask != 0 {
        return Err(IntentSolverError::HintNotAllowed.into());
    }

    let dest_chain_id = resolve_field(
        arm.dest_chain_id,
        hints.mask & HINT_CHAIN != 0,
        hints.dest_chain_id,
    )?;
    let recipient = resolve_field(
        arm.recipient,
        hints.mask & HINT_RECIPIENT != 0,
        hints.recipient,
    )?;
    let dest_token = resolve_field(
        arm.dest_token,
        hints.mask & HINT_TOKEN != 0,
        hints.dest_token,
    )?;

    Ok(Terms {
        dest_chain_id,
        recipient,
        dest_token,
    })
}

fn resolve_field<T>(bound: Option<T>, hinted: bool, hint: T) -> Result<T, ProgramError> {
    match (bound, hinted) {
        (Some(value), false) => Ok(value),
        (None, true) => Ok(hint),
        // The arm bound it AND a hint was supplied: unreachable, because the
        // mask check above already refused any hint outside `unbindable_mask`
        // and an arm never marks a field it binds as unbindable. Refuse loudly
        // rather than silently preferring one source.
        (Some(_), true) => Err(IntentSolverError::HintNotAllowed.into()),
        (None, false) => Err(IntentSolverError::MissingTermHint.into()),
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

/// `sha256("isv2" ‖ funder ‖ mint ‖ amount_in(LE) ‖ salt ‖ executor ‖ 0x01
/// ‖ custody_slot ‖ min_amount(LE) ‖ min_out(LE, 16))` — v1's field order with
/// `transfer_nb = 1`, then the destination-output floor.
///
/// The two floors are hash fields rather than salt fields on purpose. The salt
/// is rebuilt from the carrier's decoded values, so it can only express
/// equality; a floor is an inequality, so it travels in instruction data,
/// enters the hash from there, and the arm compares the carrier's promise
/// against it. `min_amount` is the least the carrier must take on this chain;
/// `min_out` is the least it must promise to deliver, in raw units of the
/// committed destination token.
#[allow(clippy::too_many_arguments)]
pub fn hash_intent_v2(
    funder: &Address,
    mint: &Address,
    amount_in: u64,
    salt: &[u8; 32],
    executor: &Address,
    custody_slot: &Address,
    min_amount: u64,
    min_out: u128,
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(PREIMAGE_DOMAIN_V2);
    hasher.update(funder.as_ref());
    hasher.update(mint.as_ref());
    hasher.update(amount_in.to_le_bytes());
    hasher.update(salt.as_slice());
    hasher.update(executor.as_ref());
    hasher.update([BRIDGE_TRANSFER_NB]);
    hasher.update(custody_slot.as_ref());
    hasher.update(min_amount.to_le_bytes());
    hasher.update(min_out.to_le_bytes());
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
    amount_in: u64,
    terms: &Terms,
    nonce: Option<u64>,
    executor: &Address,
    min_amount: u64,
    min_out: u128,
) -> Result<IntentV2, ProgramError> {
    let salt = salt_v2(funder, terms, nonce);
    let hash = hash_intent_v2(
        funder,
        mint,
        amount_in,
        &salt,
        executor,
        custody_slot(program_id),
        min_amount,
        min_out,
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
#[allow(clippy::too_many_arguments)]
pub fn intent_preimage_v2(
    funder: &Address,
    mint: &Address,
    amount_in: u64,
    salt: &[u8; 32],
    executor: &Address,
    custody_slot: &Address,
    min_amount: u64,
    min_out: u128,
) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(PREIMAGE_DOMAIN_V2);
    v.extend_from_slice(funder.as_ref());
    v.extend_from_slice(mint.as_ref());
    v.extend_from_slice(&amount_in.to_le_bytes());
    v.extend_from_slice(salt.as_slice());
    v.extend_from_slice(executor.as_ref());
    v.push(BRIDGE_TRANSFER_NB);
    v.extend_from_slice(custody_slot.as_ref());
    v.extend_from_slice(&min_amount.to_le_bytes());
    v.extend_from_slice(&min_out.to_le_bytes());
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
            7,
            &[0x33; 32],
            &addr(0x44),
            &addr(0x55),
            3,
            5,
        )
    }

    /// Known-answer test: freezes the v2 intent-hash preimage layout. The SDK
    /// (EXBE-600) reproduces this vector; any change here is a breaking protocol
    /// change that strands every deposit address already handed out.
    #[test]
    fn known_answer_vector_hash_v2() {
        let expected: [u8; 32] = [
            0xca, 0x21, 0x41, 0xf9, 0xea, 0x65, 0x54, 0xaf, 0x32, 0xf4, 0xd1, 0xaf, 0x34, 0x37,
            0xd5, 0xa5, 0xef, 0x66, 0xde, 0xf3, 0x09, 0x43, 0xcb, 0x85, 0xe5, 0xe0, 0x93, 0xf5,
            0x47, 0x10, 0xa9, 0x4f,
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
                7,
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
                7,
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
                &addr(0x22),
                8,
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
                7,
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
                7,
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
                7,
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
                7,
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
                7,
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
    /// This is the pin for a convention that used to live only as a positional
    /// argument at each call site.
    #[test]
    fn commit_v2_pins_the_custody_slot_to_the_program_id() {
        let program_id = addr(0x99);
        let committed = commit_v2(
            &program_id,
            &addr(0x11),
            &addr(0x22),
            7,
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
                7,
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
            7,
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
            7,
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
            7,
            &[0x33; 32],
            &addr(0x44),
            &addr(0x55),
            3,
            5,
        );
        // domain(4) + funder(32) + mint(32) + amount(8) + salt(32) + executor(32)
        // + transfer_nb(1) + custody(32) + min(8) + min_out(16)
        assert_eq!(pre.len(), 197);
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

    #[test]
    fn resolve_terms_prefers_bound_values_and_refuses_overrides() {
        let bound = PartialTerms {
            dest_chain_id: Some(8453),
            recipient: Some([0x66; 32]),
            dest_token: Some([0x77; 32]),
        };

        // An arm that binds everything, with no hints, resolves cleanly.
        let resolved = resolve_terms(bound, 0, &Hints::default()).unwrap();
        assert_eq!(resolved, terms());

        // A hint for a bindable field is refused, never silently applied.
        let hints = Hints {
            mask: HINT_TOKEN,
            dest_token: [0xEE; 32],
            ..Default::default()
        };
        assert_eq!(
            resolve_terms(bound, 0, &hints).unwrap_err(),
            IntentSolverError::HintNotAllowed.into()
        );
    }

    #[test]
    fn resolve_terms_accepts_hints_only_within_the_unbindable_mask() {
        let partial = PartialTerms {
            dest_chain_id: Some(8453),
            recipient: Some([0x66; 32]),
            dest_token: None,
        };
        let hints = Hints {
            mask: HINT_TOKEN,
            dest_token: [0x77; 32],
            ..Default::default()
        };

        assert_eq!(resolve_terms(partial, HINT_TOKEN, &hints).unwrap(), terms());

        // Same arm, no hint supplied: the term is unknowable, so refuse.
        assert_eq!(
            resolve_terms(partial, HINT_TOKEN, &Hints::default()).unwrap_err(),
            IntentSolverError::MissingTermHint.into()
        );
    }

    /// Resolution is total: every (mask, partial) combination either resolves or
    /// returns one of the two hint errors — it never panics.
    #[test]
    fn resolve_terms_is_total() {
        for mask in 0u8..=HINT_ALL {
            for bits in 0u8..8 {
                let partial = PartialTerms {
                    dest_chain_id: (bits & 1 != 0).then_some(8453),
                    recipient: (bits & 2 != 0).then_some([0x66; 32]),
                    dest_token: (bits & 4 != 0).then_some([0x77; 32]),
                };
                for hint_mask in 0u8..=HINT_ALL {
                    let hints = Hints {
                        mask: hint_mask,
                        dest_chain_id: 8453,
                        recipient: [0x66; 32],
                        dest_token: [0x77; 32],
                    };
                    match resolve_terms(partial, mask, &hints) {
                        Ok(t) => assert_eq!(t, terms()),
                        Err(e) => assert!(
                            e == IntentSolverError::HintNotAllowed.into()
                                || e == IntentSolverError::MissingTermHint.into()
                        ),
                    }
                }
            }
        }
    }
}
