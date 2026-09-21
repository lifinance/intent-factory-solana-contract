//! The instruction-data prefixes of the two v2 instructions.
//!
//! ```text
//! execute_bridge (3):
//!   flags u8 | amount_in u64 | nonce u64 | min_amount u64 | min_out u128 | hint_mask u8
//!            | hints (0..=72 bytes, in bit order) | cpi_count u8 | CPI blocks…
//!
//! refund_foreign_bridge (4):
//!   flags u8 | amount_in u64 | nonce u64 | min_amount u64 | min_out u128 | bound_mint [32]
//!            | terms [72]                                          (145 bytes, fixed)
//! ```
//!
//! Both open with the same 41-byte head, read by one [`read_v2_head`] so the two
//! cannot fork on what a flag byte means.
//!
//! `execute_bridge`'s CPI blocks are framed exactly as `execute`'s, so a reader of
//! one can read the other. Neither v2 encoding carries the salt: variant 3
//! recomputes it from the carrier's own bytes, and variant 4 from the terms on
//! the wire (see `commitment`). Variant 3's prefix is 43 bytes after the variant
//! byte against `execute`'s 41: the 32-byte salt is replaced by an 8-byte nonce
//! and a 16-byte output floor.

use pinocchio::{error::ProgramError, Address};

use crate::bridge::commitment::{
    Hints, Terms, FLAG_PERPETUAL, HINT_ALL, HINT_CHAIN, HINT_RECIPIENT, HINT_TOKEN,
};
use crate::bridge::reader::{read_bytes32, read_u128_le, read_u8};
use crate::constants::MAX_CPI_NB;
use crate::errors::IntentSolverError;
use crate::helpers::{read_address, read_u64_le};

/// The fields both v2 instruction encodings open with, in the same order and at
/// the same offsets: `flags u8 | amount_in u64 | nonce u64 | min_amount u64 | min_out u128`.
pub struct V2Head {
    pub flags: u8,
    pub amount_in: u64,
    pub nonce: u64,
    pub min_amount: u64,
    pub min_out: u128,
}

/// Reads the 41-byte head shared by `execute_bridge` and `refund_foreign_bridge`.
///
/// Shared rather than copied so the two v2 parsers cannot disagree about what a
/// flag byte means. `flags` and `nonce` reach the deposit address through the
/// salt, so a bit one variant tolerated and the other refused would be two wire
/// encodings for one address — which is exactly the ambiguity the refusals below
/// exist to prevent.
pub fn read_v2_head(rest: &[u8], cursor: &mut usize) -> Result<V2Head, ProgramError> {
    let flags = read_u8(rest, cursor)?;
    if flags & !FLAG_PERPETUAL != 0 {
        return Err(IntentSolverError::InvalidBridgeFlags.into());
    }

    let amount_in = read_u64_le(rest, cursor)?;
    let nonce = read_u64_le(rest, cursor)?;
    let min_amount = read_u64_le(rest, cursor)?;
    let min_out = read_u128_le(rest, cursor)?;

    // A perpetual intent does not hash its nonce, so a non-zero one would be an
    // unverifiable field on the wire — two encodings for one address. Pin it.
    if flags & FLAG_PERPETUAL != 0 && nonce != 0 {
        return Err(IntentSolverError::InvalidBridgeFlags.into());
    }

    Ok(V2Head {
        flags,
        amount_in,
        nonce,
        min_amount,
        min_out,
    })
}

#[derive(Clone, Copy, Debug)]
pub struct BridgePrefix {
    pub flags: u8,
    pub amount_in: u64,
    pub nonce: u64,
    pub min_amount: u64,
    pub min_out: u128,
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
///
/// The head is shared with `refund_foreign_bridge` — see [`read_v2_head`].
pub fn parse_prefix(rest: &[u8]) -> Result<(BridgePrefix, usize), ProgramError> {
    let mut cursor = 0usize;

    let V2Head {
        flags,
        amount_in,
        nonce,
        min_amount,
        min_out,
    } = read_v2_head(rest, &mut cursor)?;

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
            min_out,
            hints,
            cpi_count,
        },
        cursor,
    ))
}

/// `refund_foreign_bridge`'s instruction data: a fixed 145 bytes after the
/// variant byte, with no hints and no CPI section.
///
/// Where `execute_bridge` recovers the terms from the carrier instruction it is
/// about to run, this carries them on the wire. That is safe for a structurally
/// different reason than variant 3's inversion: a refund performs no delivery, so
/// there is nothing for the caller to misstate. Every field here is a pure
/// commitment input — it selects no account, no amount and no destination, it
/// only addresses the vault. Wrong values derive a different PDA and fail
/// `InvalidPda` with the funds untouched.
///
/// That argument holds only while these fields feed nothing but the commitment.
/// Do not reach for `terms`, `amount_in`, `min_amount` or `min_out` anywhere else in the
/// refund path.
#[derive(Clone, Copy, Debug)]
pub struct RefundBridgePrefix {
    pub flags: u8,
    pub amount_in: u64,
    pub nonce: u64,
    pub min_amount: u64,
    pub min_out: u128,
    /// The intent's bound mint (the System program id for a SOL intent).
    /// Identifies the PDA; independent of the asset being recovered — v1's rule,
    /// unchanged.
    pub bound_mint: Address,
    pub terms: Terms,
}

impl RefundBridgePrefix {
    pub const LEN: usize = 1 + 8 + 8 + 8 + 16 + 32 + Terms::LEN;

    pub fn is_perpetual(&self) -> bool {
        self.flags & FLAG_PERPETUAL != 0
    }

    /// The nonce as the salt preimage takes it: `None` for a perpetual intent.
    pub fn nonce_for_salt(&self) -> Option<u64> {
        if self.is_perpetual() {
            None
        } else {
            Some(self.nonce)
        }
    }
}

/// Parses `refund_foreign_bridge`'s fixed payload.
pub fn parse_refund_prefix(rest: &[u8]) -> Result<RefundBridgePrefix, ProgramError> {
    let mut cursor = 0usize;

    let V2Head {
        flags,
        amount_in,
        nonce,
        min_amount,
        min_out,
    } = read_v2_head(rest, &mut cursor)?;

    let bound_mint = read_address(rest, &mut cursor)?;
    let terms = Terms::decode(rest, &mut cursor)?;

    // Exact length, as `refund_foreign` requires of its own fixed layout: a
    // trailing byte means the caller and this program disagree about the payload.
    if cursor != rest.len() {
        return Err(ProgramError::InvalidInstructionData);
    }
    debug_assert_eq!(cursor, RefundBridgePrefix::LEN);

    Ok(RefundBridgePrefix {
        flags,
        amount_in,
        nonce,
        min_amount,
        min_out,
        bound_mint,
        terms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(
        flags: u8,
        amount_in: u64,
        nonce: u64,
        min: u64,
        min_out: u128,
        hints: &Hints,
        cpi_count: u8,
    ) -> Vec<u8> {
        let mut v = Vec::new();
        v.push(flags);
        v.extend_from_slice(&amount_in.to_le_bytes());
        v.extend_from_slice(&nonce.to_le_bytes());
        v.extend_from_slice(&min.to_le_bytes());
        v.extend_from_slice(&min_out.to_le_bytes());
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
    fn parses_the_hintless_prefix_and_reports_43_bytes() {
        let bytes = encode(
            0,
            20_000_000,
            42,
            19_950_000,
            19_932_910,
            &Hints::default(),
            2,
        );
        let (prefix, cursor) = parse_prefix(&bytes).unwrap();
        assert_eq!(cursor, 43);
        assert_eq!(cursor, bytes.len());
        assert_eq!(prefix.amount_in, 20_000_000);
        assert_eq!(prefix.nonce, 42);
        assert_eq!(prefix.min_amount, 19_950_000);
        assert_eq!(prefix.min_out, 19_932_910);
        assert_eq!(prefix.cpi_count, 2);
        assert_eq!(prefix.nonce_for_salt(), Some(42));
    }

    #[test]
    fn perpetual_omits_the_nonce_from_the_salt() {
        let bytes = encode(FLAG_PERPETUAL, 1, 0, 0, 0, &Hints::default(), 1);
        let (prefix, _) = parse_prefix(&bytes).unwrap();
        assert!(prefix.is_perpetual());
        assert_eq!(prefix.nonce_for_salt(), None);
    }

    #[test]
    fn perpetual_with_a_nonzero_nonce_is_refused() {
        let bytes = encode(FLAG_PERPETUAL, 1, 7, 0, 0, &Hints::default(), 1);
        assert_eq!(
            parse_prefix(&bytes).unwrap_err(),
            IntentSolverError::InvalidBridgeFlags.into()
        );
    }

    #[test]
    fn unknown_flag_and_hint_bits_are_refused() {
        let flagged = encode(0x02, 1, 0, 0, 0, &Hints::default(), 1);
        assert_eq!(
            parse_prefix(&flagged).unwrap_err(),
            IntentSolverError::InvalidBridgeFlags.into()
        );

        let masked = encode(
            0,
            1,
            0,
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
        let bytes = encode(0, 1, 2, 3, 5, &hints, 1);
        let (prefix, cursor) = parse_prefix(&bytes).unwrap();
        assert_eq!(cursor, 43 + 8 + 32 + 32);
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
        let bytes = encode(0, 1, 2, 3, 5, &chain_only, 1);
        let (prefix, cursor) = parse_prefix(&bytes).unwrap();
        assert_eq!(cursor, 43 + 8);
        assert_eq!(prefix.hints.dest_chain_id, 42161);
    }

    #[test]
    fn cpi_count_bounds_match_execute() {
        for count in [0u8, MAX_CPI_NB + 1, 0xFF] {
            let bytes = encode(0, 1, 0, 0, 0, &Hints::default(), count);
            assert_eq!(
                parse_prefix(&bytes).unwrap_err(),
                IntentSolverError::InvalidCpiCount.into()
            );
        }
        for count in [1u8, MAX_CPI_NB] {
            let bytes = encode(0, 1, 0, 0, 0, &Hints::default(), count);
            assert_eq!(parse_prefix(&bytes).unwrap().0.cpi_count, count);
        }
    }

    fn refund_encode(
        flags: u8,
        amount_in: u64,
        nonce: u64,
        min: u64,
        min_out: u128,
        bound_mint: &[u8; 32],
        terms: &Terms,
    ) -> Vec<u8> {
        let mut v = Vec::new();
        v.push(flags);
        v.extend_from_slice(&amount_in.to_le_bytes());
        v.extend_from_slice(&nonce.to_le_bytes());
        v.extend_from_slice(&min.to_le_bytes());
        v.extend_from_slice(&min_out.to_le_bytes());
        v.extend_from_slice(bound_mint);
        v.extend_from_slice(&terms.encode());
        v
    }

    fn sample_terms() -> Terms {
        Terms {
            dest_chain_id: 8453,
            recipient: [0x66; 32],
            dest_token: [0x77; 32],
        }
    }

    #[test]
    fn parses_the_145_byte_refund_prefix() {
        let bytes = refund_encode(
            0,
            20_000_000,
            42,
            19_950_000,
            19_932_910,
            &[0x22; 32],
            &sample_terms(),
        );
        assert_eq!(bytes.len(), RefundBridgePrefix::LEN);
        assert_eq!(RefundBridgePrefix::LEN, 145);

        let prefix = parse_refund_prefix(&bytes).unwrap();
        assert_eq!(prefix.amount_in, 20_000_000);
        assert_eq!(prefix.nonce, 42);
        assert_eq!(prefix.min_amount, 19_950_000);
        assert_eq!(prefix.min_out, 19_932_910);
        assert_eq!(prefix.bound_mint.as_array(), &[0x22; 32]);
        assert_eq!(prefix.terms, sample_terms());
        assert_eq!(prefix.nonce_for_salt(), Some(42));
    }

    #[test]
    fn refund_prefix_perpetual_omits_the_nonce() {
        let bytes = refund_encode(FLAG_PERPETUAL, 1, 0, 0, 0, &[0x22; 32], &sample_terms());
        let prefix = parse_refund_prefix(&bytes).unwrap();
        assert!(prefix.is_perpetual());
        assert_eq!(prefix.nonce_for_salt(), None);
    }

    #[test]
    fn refund_prefix_refuses_bad_flags_and_trailing_bytes() {
        let flagged = refund_encode(0x02, 1, 0, 0, 0, &[0x22; 32], &sample_terms());
        assert_eq!(
            parse_refund_prefix(&flagged).unwrap_err(),
            IntentSolverError::InvalidBridgeFlags.into()
        );

        let perpetual_nonce =
            refund_encode(FLAG_PERPETUAL, 1, 7, 0, 0, &[0x22; 32], &sample_terms());
        assert_eq!(
            parse_refund_prefix(&perpetual_nonce).unwrap_err(),
            IntentSolverError::InvalidBridgeFlags.into()
        );

        let mut trailing = refund_encode(0, 1, 2, 3, 5, &[0x22; 32], &sample_terms());
        trailing.push(0);
        assert_eq!(
            parse_refund_prefix(&trailing).unwrap_err(),
            ProgramError::InvalidInstructionData
        );
    }

    #[test]
    fn refund_prefix_refuses_every_truncation() {
        let full = refund_encode(0, 1, 2, 3, 5, &[0x22; 32], &sample_terms());
        for width in 0..full.len() {
            assert!(parse_refund_prefix(&full[..width]).is_err());
        }
        assert!(parse_refund_prefix(&full).is_ok());
    }

    /// The two v2 parsers must agree, byte for byte, on what a flag/nonce pair
    /// means. They share `read_v2_head`; this pins that they still do.
    #[test]
    fn both_v2_parsers_agree_on_the_head() {
        for flags in 0u8..=u8::MAX {
            for nonce in [0u64, 1] {
                let execute = encode(flags, 1, nonce, 3, 5, &Hints::default(), 1);
                let refund = refund_encode(flags, 1, nonce, 3, 5, &[0x22; 32], &sample_terms());
                assert_eq!(
                    parse_prefix(&execute).is_ok(),
                    parse_refund_prefix(&refund).is_ok(),
                    "parsers disagree for flags={flags:#04x} nonce={nonce}"
                );
            }
        }
    }

    #[test]
    fn truncation_is_insufficient_data_at_every_width() {
        let full = encode(
            0,
            1,
            2,
            3,
            5,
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
