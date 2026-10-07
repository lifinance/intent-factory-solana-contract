//! The instruction-data prefixes of the two v2 instructions.
//!
//! ```text
//! execute_bridge (3):
//!   flags u8 | nonce u64 | min_in_rate u64 | min_out_rate u128 | cpi_count u8 | CPI blocks…
//!
//! refund_foreign_bridge (4):
//!   flags u8 | nonce u64 | min_in_rate u64 | min_out_rate u128 | bound_mint [32] | terms [72]
//!                                                                (137 bytes, fixed)
//! ```
//!
//! Both open with the same 33-byte head, read by one [`read_v2_head`] so the two
//! cannot fork on what a flag byte means.
//!
//! `execute_bridge`'s CPI blocks are framed exactly as `execute`'s, so a reader of
//! one can read the other. Neither v2 encoding carries the salt: variant 3
//! recomputes it from the carrier's own bytes, and variant 4 from the terms on
//! the wire (see `commitment`). Neither carries the deposit amount either — the
//! floors are rates of it, not amounts (see `ratio`) — so variant 3's fixed prefix
//! is 34 bytes after the variant byte: an 8-byte nonce, an 8-byte input share and
//! a 16-byte output rate where `execute` has a 32-byte salt, an 8-byte amount and
//! per-destination minimums.

use pinocchio::{error::ProgramError, Address};

use crate::bridge::commitment::{Terms, FLAG_PERPETUAL};
use crate::bridge::reader::{read_u128_le, read_u8};
use crate::constants::MAX_CPI_NB;
use crate::errors::IntentSolverError;
use crate::helpers::{read_address, read_u64_le};

/// The fields both v2 instruction encodings open with, in the same order and at
/// the same offsets: `flags u8 | nonce u64 | min_in_rate u64 | min_out_rate u128`.
pub struct V2Head {
    pub flags: u8,
    pub nonce: u64,
    pub min_in_rate: u64,
    pub min_out_rate: u128,
}

/// Reads the 33-byte head shared by `execute_bridge` and `refund_foreign_bridge`.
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

    let nonce = read_u64_le(rest, cursor)?;
    let min_in_rate = read_u64_le(rest, cursor)?;
    let min_out_rate = read_u128_le(rest, cursor)?;

    // A perpetual intent does not hash its nonce, so a non-zero one would be an
    // unverifiable field on the wire — two encodings for one address. Pin it.
    if flags & FLAG_PERPETUAL != 0 && nonce != 0 {
        return Err(IntentSolverError::InvalidBridgeFlags.into());
    }

    Ok(V2Head {
        flags,
        nonce,
        min_in_rate,
        min_out_rate,
    })
}

#[derive(Clone, Copy, Debug)]
pub struct BridgePrefix {
    pub flags: u8,
    pub nonce: u64,
    pub min_in_rate: u64,
    pub min_out_rate: u128,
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
/// Unknown `flags` bits are refused rather than ignored: they reach the deposit
/// address through the salt, so tolerating a bit this program does not
/// understand would let two different wire encodings claim the same intent.
///
/// The head is shared with `refund_foreign_bridge` — see [`read_v2_head`].
pub fn parse_prefix(rest: &[u8]) -> Result<(BridgePrefix, usize), ProgramError> {
    let mut cursor = 0usize;

    let V2Head {
        flags,
        nonce,
        min_in_rate,
        min_out_rate,
    } = read_v2_head(rest, &mut cursor)?;

    let cpi_count = read_u8(rest, &mut cursor)?;
    if cpi_count == 0 || cpi_count > MAX_CPI_NB {
        return Err(IntentSolverError::InvalidCpiCount.into());
    }

    Ok((
        BridgePrefix {
            flags,
            nonce,
            min_in_rate,
            min_out_rate,
            cpi_count,
        },
        cursor,
    ))
}

/// `refund_foreign_bridge`'s instruction data: a fixed 137 bytes after the
/// variant byte, with no CPI section.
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
/// Do not reach for `terms`, `min_in_rate` or `min_out_rate` anywhere else in
/// the refund path.
#[derive(Clone, Copy, Debug)]
pub struct RefundBridgePrefix {
    pub flags: u8,
    pub nonce: u64,
    pub min_in_rate: u64,
    pub min_out_rate: u128,
    /// The mint the intent hashes (the `pda_ata` mint for an executable intent).
    /// Identifies the PDA; independent of the asset being recovered, as in
    /// `refund_foreign`.
    pub bound_mint: Address,
    pub terms: Terms,
}

impl RefundBridgePrefix {
    pub const LEN: usize = 1 + 8 + 8 + 16 + 32 + Terms::LEN;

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
        nonce,
        min_in_rate,
        min_out_rate,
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
        nonce,
        min_in_rate,
        min_out_rate,
        bound_mint,
        terms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(flags: u8, nonce: u64, min: u64, min_out: u128, cpi_count: u8) -> Vec<u8> {
        let mut v = Vec::new();
        v.push(flags);
        v.extend_from_slice(&nonce.to_le_bytes());
        v.extend_from_slice(&min.to_le_bytes());
        v.extend_from_slice(&min_out.to_le_bytes());
        v.push(cpi_count);
        v
    }

    #[test]
    fn parses_the_prefix_and_reports_34_bytes() {
        let bytes = encode(0, 42, 19_950_000, 19_932_910, 2);
        let (prefix, cursor) = parse_prefix(&bytes).unwrap();
        assert_eq!(cursor, 34);
        assert_eq!(cursor, bytes.len());
        assert_eq!(prefix.nonce, 42);
        assert_eq!(prefix.min_in_rate, 19_950_000);
        assert_eq!(prefix.min_out_rate, 19_932_910);
        assert_eq!(prefix.cpi_count, 2);
        assert_eq!(prefix.nonce_for_salt(), Some(42));
    }

    #[test]
    fn perpetual_omits_the_nonce_from_the_salt() {
        let bytes = encode(FLAG_PERPETUAL, 0, 0, 0, 1);
        let (prefix, _) = parse_prefix(&bytes).unwrap();
        assert!(prefix.is_perpetual());
        assert_eq!(prefix.nonce_for_salt(), None);
    }

    #[test]
    fn perpetual_with_a_nonzero_nonce_is_refused() {
        let bytes = encode(FLAG_PERPETUAL, 7, 0, 0, 1);
        assert_eq!(
            parse_prefix(&bytes).unwrap_err(),
            IntentSolverError::InvalidBridgeFlags.into()
        );
    }

    #[test]
    fn unknown_flag_bits_are_refused() {
        let flagged = encode(0x02, 0, 0, 0, 1);
        assert_eq!(
            parse_prefix(&flagged).unwrap_err(),
            IntentSolverError::InvalidBridgeFlags.into()
        );
    }

    #[test]
    fn cpi_count_bounds_match_execute() {
        for count in [0u8, MAX_CPI_NB + 1, 0xFF] {
            let bytes = encode(0, 0, 0, 0, count);
            assert_eq!(
                parse_prefix(&bytes).unwrap_err(),
                IntentSolverError::InvalidCpiCount.into()
            );
        }
        for count in [1u8, MAX_CPI_NB] {
            let bytes = encode(0, 0, 0, 0, count);
            assert_eq!(parse_prefix(&bytes).unwrap().0.cpi_count, count);
        }
    }

    fn refund_encode(
        flags: u8,
        nonce: u64,
        min: u64,
        min_out: u128,
        bound_mint: &[u8; 32],
        terms: &Terms,
    ) -> Vec<u8> {
        let mut v = Vec::new();
        v.push(flags);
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
    fn parses_the_137_byte_refund_prefix() {
        let bytes = refund_encode(0, 42, 19_950_000, 19_932_910, &[0x22; 32], &sample_terms());
        assert_eq!(bytes.len(), RefundBridgePrefix::LEN);
        assert_eq!(RefundBridgePrefix::LEN, 137);

        let prefix = parse_refund_prefix(&bytes).unwrap();
        assert_eq!(prefix.nonce, 42);
        assert_eq!(prefix.min_in_rate, 19_950_000);
        assert_eq!(prefix.min_out_rate, 19_932_910);
        assert_eq!(prefix.bound_mint.as_array(), &[0x22; 32]);
        assert_eq!(prefix.terms, sample_terms());
        assert_eq!(prefix.nonce_for_salt(), Some(42));
    }

    #[test]
    fn refund_prefix_perpetual_omits_the_nonce() {
        let bytes = refund_encode(FLAG_PERPETUAL, 0, 0, 0, &[0x22; 32], &sample_terms());
        let prefix = parse_refund_prefix(&bytes).unwrap();
        assert!(prefix.is_perpetual());
        assert_eq!(prefix.nonce_for_salt(), None);
    }

    #[test]
    fn refund_prefix_refuses_bad_flags_and_trailing_bytes() {
        let flagged = refund_encode(0x02, 0, 0, 0, &[0x22; 32], &sample_terms());
        assert_eq!(
            parse_refund_prefix(&flagged).unwrap_err(),
            IntentSolverError::InvalidBridgeFlags.into()
        );

        let perpetual_nonce = refund_encode(FLAG_PERPETUAL, 7, 0, 0, &[0x22; 32], &sample_terms());
        assert_eq!(
            parse_refund_prefix(&perpetual_nonce).unwrap_err(),
            IntentSolverError::InvalidBridgeFlags.into()
        );

        let mut trailing = refund_encode(0, 2, 3, 5, &[0x22; 32], &sample_terms());
        trailing.push(0);
        assert_eq!(
            parse_refund_prefix(&trailing).unwrap_err(),
            ProgramError::InvalidInstructionData
        );
    }

    #[test]
    fn refund_prefix_refuses_every_truncation() {
        let full = refund_encode(0, 2, 3, 5, &[0x22; 32], &sample_terms());
        for width in 0..full.len() {
            assert!(parse_refund_prefix(&full[..width]).is_err());
        }
        assert!(parse_refund_prefix(&full).is_ok());
    }

    /// The two v2 parsers must agree, byte for byte, on what a flag/nonce pair
    /// means. They share `read_v2_head`; this pins that they agree.
    #[test]
    fn both_v2_parsers_agree_on_the_head() {
        for flags in 0u8..=u8::MAX {
            for nonce in [0u64, 1] {
                let execute = encode(flags, nonce, 3, 5, 1);
                let refund = refund_encode(flags, nonce, 3, 5, &[0x22; 32], &sample_terms());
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
        let full = encode(0, 2, 3, 5, 1);
        for width in 0..full.len() {
            assert!(parse_prefix(&full[..width]).is_err());
        }
        assert!(parse_prefix(&full).is_ok());
    }
}

/// Formal-verification harnesses — run with `cargo kani`.
///
/// Both v2 parsers return an error rather than panic for every input up to one
/// byte past their fixed layouts, every truncation included, and accept only the
/// exact layout.
#[cfg(kani)]
mod verification {
    use super::*;

    /// Also proves the `cpi_count` range `scan_framing` relies on.
    #[kani::proof]
    fn parse_prefix_never_panics() {
        let bytes: [u8; 35] = kani::any();
        let len: usize = kani::any();
        kani::assume(len <= bytes.len());
        if let Ok((prefix, cursor)) = parse_prefix(&bytes[..len]) {
            assert_eq!(cursor, 34);
            assert!(prefix.cpi_count >= 1 && prefix.cpi_count <= MAX_CPI_NB);
        }
    }

    /// Also discharges the parser's `debug_assert` on the consumed length.
    #[kani::proof]
    fn parse_refund_prefix_never_panics() {
        let bytes: [u8; RefundBridgePrefix::LEN + 1] = kani::any();
        let len: usize = kani::any();
        kani::assume(len <= bytes.len());
        if parse_refund_prefix(&bytes[..len]).is_ok() {
            assert_eq!(len, RefundBridgePrefix::LEN);
        }
    }
}
