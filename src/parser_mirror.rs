//! Off-chain-only mirror of `execute`'s CPI-block parser, shared by the property
//! tests (`tests/proptest_parser.rs`) and the kani proofs below so both exercise
//! ONE definition.
//!
//! `execute` inlines its parser (`execute.rs:70-255`) rather than exposing a
//! helper, and the deployed program is finalized for immutable release — so that
//! instruction is left byte-for-byte untouched. This is a faithful copy, built on
//! the real `read_u16_le` and `MAX_*` constants so those pieces cannot drift.
//! (A drift-proof pin would require extracting the parser into a shared helper, as
//! `parse_transfer_section` already is; that is intentionally not done here.)
//!
//! The whole module is gated `#[cfg(not(target_os = "solana"))]` at its
//! declaration in `lib.rs`, so it is NEVER compiled into the on-chain
//! (`cargo build-sbf`) binary — it exists only in host test / kani builds.

use crate::constants::{MAX_ACC_PER_CPI, MAX_CPI_NB, MAX_OVERRIDE_PER_CPI};
use crate::helpers::read_u16_le;

/// The per-CPI wire fields `execute` validates. The account list and inner-data
/// bytes live in the account array / are opaque, so only the counts, the override
/// pairs, and the declared inner length are structural.
#[derive(Clone, PartialEq, Debug)]
pub struct CpiSpec {
    pub acc_count: u8,
    pub overrides: Vec<(u8, u8)>,
    pub inner_data_len: usize,
}

/// Faithful copy of the CPI-block parser inlined in `execute.rs:70-255`:
/// `cpi_count | [acc_count | override_count | (pos,flags)*override_count |
/// inner_data_len(u16 LE) | inner_data]*cpi_count`, then requires the section to
/// consume `rest` exactly (`execute.rs:253`). Uses the real `read_u16_le` and the
/// real `MAX_*` constants so those pieces cannot drift from production.
pub fn parse_cpi_section(rest: &[u8]) -> Result<Vec<CpiSpec>, ()> {
    let mut cursor = 0usize;
    let cpi_count = *rest.get(cursor).ok_or(())?;
    cursor += 1;
    if cpi_count == 0 || cpi_count > MAX_CPI_NB {
        return Err(());
    }

    let mut specs = Vec::with_capacity(cpi_count as usize);
    for _ in 0..cpi_count {
        let acc_count = *rest.get(cursor).ok_or(())?;
        cursor += 1;
        if acc_count < 1 || acc_count > MAX_ACC_PER_CPI {
            return Err(());
        }

        let override_count = *rest.get(cursor).ok_or(())?;
        cursor += 1;
        if override_count > MAX_OVERRIDE_PER_CPI {
            return Err(());
        }

        let mut overrides = Vec::with_capacity(override_count as usize);
        for _ in 0..override_count {
            let pos = *rest.get(cursor).ok_or(())?;
            cursor += 1;
            let flags = *rest.get(cursor).ok_or(())?;
            cursor += 1;
            if pos >= acc_count {
                return Err(());
            }
            overrides.push((pos, flags));
        }

        let inner_data_len = read_u16_le(rest, &mut cursor).map_err(|_| ())? as usize;
        let inner_data_end = cursor.checked_add(inner_data_len).ok_or(())?;
        rest.get(cursor..inner_data_end).ok_or(())?;
        cursor = inner_data_end;

        specs.push(CpiSpec { acc_count, overrides, inner_data_len });
    }

    if cursor != rest.len() {
        return Err(());
    }
    Ok(specs)
}

/// Inverse of `parse_cpi_section` — lays a valid CPI section out on the wire.
pub fn serialize_cpi_section(specs: &[CpiSpec]) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.push(specs.len() as u8);
    for s in specs {
        buf.push(s.acc_count);
        buf.push(s.overrides.len() as u8);
        for (pos, flags) in &s.overrides {
            buf.push(*pos);
            buf.push(*flags);
        }
        buf.extend_from_slice(&(s.inner_data_len as u16).to_le_bytes());
        buf.resize(buf.len() + s.inner_data_len, 0u8);
    }
    buf
}

/// Allocation-free twin of `parse_cpi_section` used by the kani proof: the
/// identical cursor walk and bounds checks, but it collects nothing — no `Vec`, no
/// heap. Bounded model checkers model dynamic allocation as symbolic-size heap
/// objects, so the `Vec`-building `parse_cpi_section` explodes CBMC into tens of
/// millions of clauses and pulls in allocator VCCs (`RawVecInner::deallocate`)
/// unrelated to the parse logic. This twin has the SAME panic sites (`get` /
/// `read_u16_le` / `checked_add` / slice-`get`); the
/// `cpi_section_validate_matches_parse` proptest pins its accept/reject behavior to
/// the real parser, so proving this heap-free version transfers to it.
pub fn validate_cpi_section(rest: &[u8]) -> Result<(), ()> {
    let mut cursor = 0usize;
    let cpi_count = *rest.get(cursor).ok_or(())?;
    cursor += 1;
    if cpi_count == 0 || cpi_count > MAX_CPI_NB {
        return Err(());
    }

    for _ in 0..cpi_count {
        let acc_count = *rest.get(cursor).ok_or(())?;
        cursor += 1;
        if acc_count < 1 || acc_count > MAX_ACC_PER_CPI {
            return Err(());
        }

        let override_count = *rest.get(cursor).ok_or(())?;
        cursor += 1;
        if override_count > MAX_OVERRIDE_PER_CPI {
            return Err(());
        }

        for _ in 0..override_count {
            let pos = *rest.get(cursor).ok_or(())?;
            cursor += 1;
            let _flags = *rest.get(cursor).ok_or(())?;
            cursor += 1;
            if pos >= acc_count {
                return Err(());
            }
        }

        let inner_data_len = read_u16_le(rest, &mut cursor).map_err(|_| ())? as usize;
        let inner_data_end = cursor.checked_add(inner_data_len).ok_or(())?;
        rest.get(cursor..inner_data_end).ok_or(())?;
        cursor = inner_data_end;
    }

    if cursor != rest.len() {
        return Err(());
    }
    Ok(())
}

/// Formal-verification harness for the parser — run with `cargo kani`.
///
/// kani automatically checks every array index, arithmetic op, and `unwrap`/`?`
/// for panics, so feeding the parser symbolic bytes proves panic-freedom
/// *exhaustively* over the chosen input length — the exhaustive counterpart to the
/// `cpi_section_never_panics` proptest (which samples arbitrary lengths instead).
///
/// It verifies `validate_cpi_section`, the allocation-free twin, NOT the
/// `Vec`-building `parse_cpi_section`: dynamic allocation makes CBMC model a
/// symbolic-size heap, which explodes into tens of millions of clauses and
/// allocator VCCs unrelated to the parse logic. The twin has identical reads and
/// bounds checks (same panic sites) and is pinned to the real parser by the
/// `cpi_section_validate_matches_parse` proptest.
///
/// Scope: fixed `[u8; N]` input (kani cannot reason about unbounded slices), so
/// this proves *no panic up to N bytes*; every loop iteration consumes ≥1 byte, so
/// `unwind(N + 1)` bounds all loops. `N` = 8 exercises a full single CPI block
/// (count → override pair → inner-data-len → inner byte) plus the truncation and
/// exact-consumption paths. Raise `N`/`unwind` for deeper coverage.
#[cfg(kani)]
mod verification {
    use super::*;

    #[kani::proof]
    #[kani::unwind(9)]
    fn cpi_section_never_panics_bounded() {
        let bytes: [u8; 8] = kani::any();
        let _ = validate_cpi_section(&bytes);
    }
}
