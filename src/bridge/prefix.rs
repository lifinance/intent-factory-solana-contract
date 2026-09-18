//! The `execute_bridge` instruction-data prefix.
//!
//! ```text
//! flags u8 | amount_in u64 | nonce u64 | min_amount u64 | hint_mask u8
//!          | hints (0..=72 bytes, in bit order) | cpi_count u8 | CPI blocks…
//! ```
//!
//! The CPI blocks that follow are framed exactly as `execute`'s, so a reader of
//! one can read the other. Unlike `execute`, the salt is not on the wire — it is
//! recomputed from the carrier's own bytes (see `commitment`), which is why the
//! fixed prefix is 27 bytes after the variant byte where `execute`'s is 41.

use pinocchio::error::ProgramError;

use crate::bridge::commitment::{
    Hints, FLAG_PERPETUAL, HINT_ALL, HINT_CHAIN, HINT_RECIPIENT, HINT_TOKEN,
};
use crate::bridge::reader::{read_bytes32, read_u8};
use crate::constants::MAX_CPI_NB;
use crate::errors::IntentSolverError;
use crate::helpers::read_u64_le;

#[derive(Clone, Copy, Debug)]
pub struct BridgePrefix {
    pub flags: u8,
    pub amount_in: u64,
    pub nonce: u64,
    pub min_amount: u64,
    pub hints: Hints,
    pub cpi_count: u8,
}

impl BridgePrefix {
    pub fn is_perpetual(&self) -> bool {
        self.flags & FLAG_PERPETUAL != 0
    }

    /// The nonce as the salt preimage takes it: `None` for a perpetual intent,
    /// whose address is deliberately reusable.
    pub fn nonce_for_salt(&self) -> Option<u64> {
        if self.is_perpetual() {
            None
        } else {
            Some(self.nonce)
        }
    }
}

/// Parses the prefix and returns it with the cursor positioned at the first CPI
/// block.
///
/// Unknown `flags` bits and unknown `hint_mask` bits are refused rather than
/// ignored: both are hashed (directly or through the terms) into the deposit
/// address, so tolerating a bit this program does not understand would let two
/// different wire encodings claim the same intent.

pub fn parse_prefix(rest: &[u8]) -> Result<(BridgePrefix, usize), ProgramError> {
    let mut cursor = 0usize;

    let flags = read_u8(rest, &mut cursor)?;
    if flags & !FLAG_PERPETUAL != 0 {
        return Err(IntentSolverError::InvalidBridgeFlags.into());
    }

    let amount_in = read_u64_le(rest, &mut cursor)?;
    let nonce = read_u64_le(rest, &mut cursor)?;
    let min_amount = read_u64_le(rest, &mut cursor)?;

    // A perpetual intent does not hash its nonce, so a non-zero one would be an
    // unverifiable field on the wire — two encodings for one address. Pin it.
    if flags & FLAG_PERPETUAL != 0 && nonce != 0 {
        return Err(IntentSolverError::InvalidBridgeFlags.into());
    }

    let mask = read_u8(rest, &mut cursor)?;
    if mask & !HINT_ALL != 0 {
        return Err(IntentSolverError::InvalidHintMask.into());
    }

    let mut hints = Hints {
        mask,
        ..Default::default()
    };
    // Bit order, so the layout is a function of the mask alone.
    if mask & HINT_CHAIN != 0 {
        hints.dest_chain_id = read_u64_le(rest, &mut cursor)?;
    }
    if mask & HINT_RECIPIENT != 0 {
        hints.recipient = read_bytes32(rest, &mut cursor)?;
    }
    if mask & HINT_TOKEN != 0 {
        hints.dest_token = read_bytes32(rest, &mut cursor)?;
    }

    let cpi_count = read_u8(rest, &mut cursor)?;
    if cpi_count == 0 || cpi_count > MAX_CPI_NB {
        return Err(IntentSolverError::InvalidCpiCount.into());
    }

    Ok((
        BridgePrefix {
            flags,
            amount_in,
            nonce,
            min_amount,
            hints,
            cpi_count,
        },
        cursor,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(
        flags: u8,
        amount_in: u64,
        nonce: u64,
        min: u64,
        hints: &Hints,
        cpi_count: u8,
    ) -> Vec<u8> {
        let mut v = Vec::new();
        v.push(flags);
        v.extend_from_slice(&amount_in.to_le_bytes());
        v.extend_from_slice(&nonce.to_le_bytes());
        v.extend_from_slice(&min.to_le_bytes());
        v.push(hints.mask);
        if hints.mask & HINT_CHAIN != 0 {
            v.extend_from_slice(&hints.dest_chain_id.to_le_bytes());
        }
        if hints.mask & HINT_RECIPIENT != 0 {
            v.extend_from_slice(&hints.recipient);
        }
        if hints.mask & HINT_TOKEN != 0 {
            v.extend_from_slice(&hints.dest_token);
        }
        v.push(cpi_count);
        v
    }

    #[test]
    fn parses_the_hintless_prefix_and_reports_27_bytes() {
        let bytes = encode(0, 20_000_000, 42, 19_950_000, &Hints::default(), 2);
        let (prefix, cursor) = parse_prefix(&bytes).unwrap();
        assert_eq!(cursor, 27);
        assert_eq!(cursor, bytes.len());
        assert_eq!(prefix.amount_in, 20_000_000);
        assert_eq!(prefix.nonce, 42);
        assert_eq!(prefix.min_amount, 19_950_000);
        assert_eq!(prefix.cpi_count, 2);
        assert_eq!(prefix.nonce_for_salt(), Some(42));
    }

    #[test]
    fn perpetual_omits_the_nonce_from_the_salt() {
        let bytes = encode(FLAG_PERPETUAL, 1, 0, 0, &Hints::default(), 1);
        let (prefix, _) = parse_prefix(&bytes).unwrap();
        assert!(prefix.is_perpetual());
        assert_eq!(prefix.nonce_for_salt(), None);
    }

    #[test]
    fn perpetual_with_a_nonzero_nonce_is_refused() {
        let bytes = encode(FLAG_PERPETUAL, 1, 7, 0, &Hints::default(), 1);
        assert_eq!(
            parse_prefix(&bytes).unwrap_err(),
            IntentSolverError::InvalidBridgeFlags.into()
        );
    }

    #[test]
    fn unknown_flag_and_hint_bits_are_refused() {
        let flagged = encode(0x02, 1, 0, 0, &Hints::default(), 1);
        assert_eq!(
            parse_prefix(&flagged).unwrap_err(),
            IntentSolverError::InvalidBridgeFlags.into()
        );

        let masked = encode(
            0,
            1,
            0,
            0,
            &Hints {
                mask: 0x08,
                ..Default::default()
            },
            1,
        );
        assert_eq!(
            parse_prefix(&masked).unwrap_err(),
            IntentSolverError::InvalidHintMask.into()
        );
    }

    #[test]
    fn hint_bodies_are_read_in_bit_order() {
        let hints = Hints {
            mask: HINT_ALL,
            dest_chain_id: 8453,
            recipient: [0x66; 32],
            dest_token: [0x77; 32],
        };
        let bytes = encode(0, 1, 2, 3, &hints, 1);
        let (prefix, cursor) = parse_prefix(&bytes).unwrap();
        assert_eq!(cursor, 27 + 8 + 32 + 32);
        assert_eq!(prefix.hints.dest_chain_id, 8453);
        assert_eq!(prefix.hints.recipient, [0x66; 32]);
        assert_eq!(prefix.hints.dest_token, [0x77; 32]);

        // One hint only: the body is 8 bytes and the cursor proves the layout is
        // a function of the mask.
        let chain_only = Hints {
            mask: HINT_CHAIN,
            dest_chain_id: 42161,
            ..Default::default()
        };
        let bytes = encode(0, 1, 2, 3, &chain_only, 1);
        let (prefix, cursor) = parse_prefix(&bytes).unwrap();
        assert_eq!(cursor, 27 + 8);
        assert_eq!(prefix.hints.dest_chain_id, 42161);
    }

    #[test]
    fn cpi_count_bounds_match_execute() {
        for count in [0u8, MAX_CPI_NB + 1, 0xFF] {
            let bytes = encode(0, 1, 0, 0, &Hints::default(), count);
            assert_eq!(
                parse_prefix(&bytes).unwrap_err(),
                IntentSolverError::InvalidCpiCount.into()
            );
        }
        for count in [1u8, MAX_CPI_NB] {
            let bytes = encode(0, 1, 0, 0, &Hints::default(), count);
            assert_eq!(parse_prefix(&bytes).unwrap().0.cpi_count, count);
        }
    }

    #[test]
    fn truncation_is_insufficient_data_at_every_width() {
        let full = encode(
            0,
            1,
            2,
            3,
            &Hints {
                mask: HINT_ALL,
                ..Default::default()
            },
            1,
        );
        for width in 0..full.len() {
            assert!(parse_prefix(&full[..width]).is_err());
        }
        assert!(parse_prefix(&full).is_ok());
    }
}
