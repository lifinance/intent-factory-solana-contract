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
}
