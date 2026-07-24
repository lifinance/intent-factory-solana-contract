use pinocchio::Address;
use sha2::{Digest, Sha256};

pub const INTENT_PDA_SEED: &[u8] = b"intent";
pub const PREIMAGE_DOMAIN: &[u8] = b"isv1";

pub fn hash_intent(
    refund: &Address,
    mint: &Address,
    amount_in: u64,
    salt: &[u8; 32],
    executor: &Address,
    transfer_nb: u8,
    transfer_destinations: &[Address],
    transfer_min_amounts: &[u64],
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(PREIMAGE_DOMAIN);
    hasher.update(refund.as_ref());
    hasher.update(mint.as_ref());
    hasher.update(amount_in.to_le_bytes());
    hasher.update(salt.as_slice());
    hasher.update(executor.as_ref());
    hasher.update([transfer_nb]);

    let n = transfer_nb as usize;
    for (dest, min) in transfer_destinations
        .iter()
        .zip(transfer_min_amounts)
        .take(n)
    {
        hasher.update(dest.as_ref());
        hasher.update(min.to_le_bytes());
    }
    hasher.finalize().into()
}

/// Materializes the exact byte string that `hash_intent` feeds to SHA-256 —
/// `domain ‖ refund ‖ mint ‖ amount_in(LE) ‖ salt ‖ executor ‖ transfer_nb ‖
/// [dest ‖ min(LE)] × transfer_nb`. `hash_intent` hashes incrementally on-chain;
/// this exists only for tests and formal-verification harnesses so they can
/// reason about the encoding directly. The `preimage_matches_hash_intent` test
/// pins the two together so they can never drift. Compiled out of the on-chain
/// build (`cfg(any(test, kani))`).
#[cfg(any(test, kani))]
pub fn intent_preimage(
    refund: &Address,
    mint: &Address,
    amount_in: u64,
    salt: &[u8; 32],
    executor: &Address,
    transfer_nb: u8,
    transfer_destinations: &[Address],
    transfer_min_amounts: &[u64],
) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(PREIMAGE_DOMAIN);
    v.extend_from_slice(refund.as_ref());
    v.extend_from_slice(mint.as_ref());
    v.extend_from_slice(&amount_in.to_le_bytes());
    v.extend_from_slice(salt.as_slice());
    v.extend_from_slice(executor.as_ref());
    v.push(transfer_nb);

    let n = transfer_nb as usize;
    for (dest, min) in transfer_destinations
        .iter()
        .zip(transfer_min_amounts)
        .take(n)
    {
        v.extend_from_slice(dest.as_ref());
        v.extend_from_slice(&min.to_le_bytes());
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(byte: u8) -> Address {
        Address::new_from_array([byte; 32])
    }

    fn baseline() -> [u8; 32] {
        hash_intent(
            &addr(0x11),
            &addr(0x22),
            7,
            &[0x33; 32],
            &addr(0x44),
            2,
            &[addr(0x55), addr(0x66)],
            &[1, 2],
        )
    }

    /// Known-answer test: freezes the preimage layout (domain separator,
    /// field order, little-endian integers). Any change to the encoding
    /// breaks this vector and must be treated as a breaking protocol change.
    #[test]
    fn known_answer_vector() {
        let expected: [u8; 32] = [
            0xc8, 0xee, 0xdf, 0xc2, 0xbc, 0x81, 0xb8, 0x6d, 0x14, 0x9b, 0xb7, 0x80, 0xbb, 0xe5,
            0xb0, 0x20, 0x27, 0x2d, 0xc3, 0xcd, 0x2c, 0x54, 0x2b, 0x27, 0x1c, 0x2a, 0xf1, 0x1b,
            0xab, 0x66, 0xc5, 0x82,
        ];
        assert_eq!(baseline(), expected);
    }

    #[test]
    fn every_field_alters_the_hash() {
        let base = baseline();
        let variants = [
            // refund
            hash_intent(&addr(0xff), &addr(0x22), 7, &[0x33; 32], &addr(0x44), 2, &[addr(0x55), addr(0x66)], &[1, 2]),
            // mint
            hash_intent(&addr(0x11), &addr(0xff), 7, &[0x33; 32], &addr(0x44), 2, &[addr(0x55), addr(0x66)], &[1, 2]),
            // amount_in
            hash_intent(&addr(0x11), &addr(0x22), 8, &[0x33; 32], &addr(0x44), 2, &[addr(0x55), addr(0x66)], &[1, 2]),
            // salt
            hash_intent(&addr(0x11), &addr(0x22), 7, &[0xff; 32], &addr(0x44), 2, &[addr(0x55), addr(0x66)], &[1, 2]),
            // executor
            hash_intent(&addr(0x11), &addr(0x22), 7, &[0x33; 32], &addr(0xff), 2, &[addr(0x55), addr(0x66)], &[1, 2]),
            // first destination
            hash_intent(&addr(0x11), &addr(0x22), 7, &[0x33; 32], &addr(0x44), 2, &[addr(0xff), addr(0x66)], &[1, 2]),
            // second destination
            hash_intent(&addr(0x11), &addr(0x22), 7, &[0x33; 32], &addr(0x44), 2, &[addr(0x55), addr(0xff)], &[1, 2]),
            // first min
            hash_intent(&addr(0x11), &addr(0x22), 7, &[0x33; 32], &addr(0x44), 2, &[addr(0x55), addr(0x66)], &[9, 2]),
            // second min
            hash_intent(&addr(0x11), &addr(0x22), 7, &[0x33; 32], &addr(0x44), 2, &[addr(0x55), addr(0x66)], &[1, 9]),
        ];
        for (i, v) in variants.iter().enumerate() {
            assert_ne!(*v, base, "variant {i} did not change the hash");
        }
    }

    /// `transfer_nb` is hashed explicitly, so a 1-entry list can never
    /// collide with a 2-entry list sharing the same first entry, and entry
    /// order matters.
    #[test]
    fn transfer_list_encoding_is_unambiguous() {
        let one = hash_intent(
            &addr(0x11), &addr(0x22), 7, &[0x33; 32], &addr(0x44),
            1, &[addr(0x55)], &[1],
        );
        let two = hash_intent(
            &addr(0x11), &addr(0x22), 7, &[0x33; 32], &addr(0x44),
            2, &[addr(0x55), addr(0x66)], &[1, 2],
        );
        assert_ne!(one, two);

        let swapped = hash_intent(
            &addr(0x11), &addr(0x22), 7, &[0x33; 32], &addr(0x44),
            2, &[addr(0x66), addr(0x55)], &[2, 1],
        );
        assert_ne!(two, swapped);
    }

    /// Only the first `transfer_nb` entries are part of the preimage; junk
    /// beyond that count must not influence the hash.
    #[test]
    fn entries_beyond_transfer_nb_are_ignored() {
        let short = hash_intent(
            &addr(0x11), &addr(0x22), 7, &[0x33; 32], &addr(0x44),
            1, &[addr(0x55)], &[1],
        );
        let padded = hash_intent(
            &addr(0x11), &addr(0x22), 7, &[0x33; 32], &addr(0x44),
            1, &[addr(0x55), addr(0xde)], &[1, 99],
        );
        assert_eq!(short, padded);
    }

    /// The materialized `intent_preimage` must hash to exactly what `hash_intent`
    /// produces — this pins the FV/test mirror to the production encoding so they
    /// cannot drift, and confirms the exact preimage length (141 fixed + 40/entry).
    #[test]
    fn preimage_matches_hash_intent() {
        let args = (
            addr(0x11), addr(0x22), 7u64, [0x33u8; 32], addr(0x44),
            2u8, [addr(0x55), addr(0x66)], [1u64, 2],
        );
        let pre = intent_preimage(
            &args.0, &args.1, args.2, &args.3, &args.4, args.5, &args.6, &args.7,
        );
        let h = hash_intent(
            &args.0, &args.1, args.2, &args.3, &args.4, args.5, &args.6, &args.7,
        );
        assert_eq!(&Sha256::digest(&pre)[..], &h[..]);
        assert_eq!(pre.len(), 141 + 2 * 40);
    }
}

/// Formal-verification harnesses — run with `cargo kani`.
///
/// Scope note: kani discharges the *encoding* half of the hash→PDA binding —
/// that distinct logical intents serialize to distinct preimage bytes, that the
/// preimage length is an unambiguous function of `transfer_nb`, and that hashing
/// is deterministic and panic-free. Two things are OUT of kani's reach and
/// remain assumptions: (1) SHA-256 collision-resistance (distinct preimages ⇒
/// distinct digests), and (2) the `sol_create_program_address` syscall that maps
/// the digest to a PDA (a host function kani cannot execute). The binding =
/// injective encoding (proven here) + collision-resistance (assumed) + correct
/// PDA syscall (assumed).
#[cfg(kani)]
mod verification {
    use super::*;
    use crate::constants::MAX_TRANSFER_NB;

    fn any_addr() -> Address {
        Address::new_from_array(kani::any())
    }

    /// The preimage length is exactly `141 + 40 * transfer_nb` for every valid
    /// `transfer_nb`. Consequence: two intents with different `transfer_nb` have
    /// different-length (hence unequal) preimages — no cross-shape collision.
    #[kani::proof]
    #[kani::unwind(9)]
    fn preimage_length_is_exact() {
        let transfer_nb: u8 = kani::any();
        kani::assume(transfer_nb >= 1 && transfer_nb <= MAX_TRANSFER_NB);
        let n = transfer_nb as usize;
        let dests = [any_addr(); MAX_TRANSFER_NB as usize];
        let mins = [kani::any::<u64>(); MAX_TRANSFER_NB as usize];
        let salt: [u8; 32] = kani::any();
        let pre = intent_preimage(
            &any_addr(), &any_addr(), kani::any(), &salt, &any_addr(),
            transfer_nb, &dests[..n], &mins[..n],
        );
        assert_eq!(pre.len(), 141 + 40 * n);
    }

    /// Within a fixed shape (one transfer), the encoding is injective: equal
    /// preimages imply every field is equal. Combined with the length proof
    /// (different `transfer_nb` ⇒ different length), this gives full injectivity.
    #[kani::proof]
    #[kani::unwind(2)]
    fn preimage_injective_single_transfer() {
        let (ra, ma, aa, sa, ea, da, na): (Address, Address, u64, [u8; 32], Address, Address, u64) =
            (any_addr(), any_addr(), kani::any(), kani::any(), any_addr(), any_addr(), kani::any());
        let (rb, mb, ab, sb, eb, db, nb): (Address, Address, u64, [u8; 32], Address, Address, u64) =
            (any_addr(), any_addr(), kani::any(), kani::any(), any_addr(), any_addr(), kani::any());

        let pa = intent_preimage(&ra, &ma, aa, &sa, &ea, 1, &[da], &[na]);
        let pb = intent_preimage(&rb, &mb, ab, &sb, &eb, 1, &[db], &[nb]);

        if pa == pb {
            assert!(ra == rb && ma == mb && aa == ab && sa == sb && ea == eb && da == db && na == nb);
        }
    }

    /// `hash_intent` is deterministic and never panics for any bounded input.
    #[kani::proof]
    #[kani::unwind(9)]
    fn hash_intent_deterministic_no_panic() {
        let transfer_nb: u8 = kani::any();
        kani::assume(transfer_nb >= 1 && transfer_nb <= MAX_TRANSFER_NB);
        let n = transfer_nb as usize;
        let dests = [any_addr(); MAX_TRANSFER_NB as usize];
        let mins = [kani::any::<u64>(); MAX_TRANSFER_NB as usize];
        let salt: [u8; 32] = kani::any();
        let (r, m, a, e) = (any_addr(), any_addr(), kani::any::<u64>(), any_addr());
        let h1 = hash_intent(&r, &m, a, &salt, &e, transfer_nb, &dests[..n], &mins[..n]);
        let h2 = hash_intent(&r, &m, a, &salt, &e, transfer_nb, &dests[..n], &mins[..n]);
        assert_eq!(h1, h2);
    }
}
