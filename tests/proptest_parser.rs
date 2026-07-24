//! Property tests for the instruction-data parser (`src/helpers.rs`).
//!
//! The mollusk suites check hand-picked inputs; this checks the parser against
//! *arbitrary* bytes — the assurance an immutable program can't add after deploy.
//! Pure-function only (no SBF/mollusk), so it runs on the host:
//!
//!   cargo test --test proptest_parser
//!
//! Properties proven (randomized, with shrinking):
//!  - `read_u64_le` / `read_u16_le` / `read_address` never panic on any
//!    `(bytes, cursor)`; on `Ok` they advance the cursor by exactly their width
//!    and never past `len`; they return `Ok` iff enough bytes remain.
//!  - `parse_transfer_section` never panics; on `Ok`, `transfer_nb ∈ 1..=MAX` and
//!    the cursor advanced by exactly `1 + transfer_nb * (32 + 8)`.
//!  - the full refund / refund_foreign preimage parse round-trips: serialize any
//!    structured intent → parse it back → every field matches and the whole
//!    buffer is consumed (mirrors `refund_foreign.rs:21-45`).
//!  - `execute`'s CPI-block section never panics on arbitrary bytes and, on
//!    success, honors every per-CPI bound and consumes the buffer exactly; and a
//!    structured round-trip recovers every spec (mirrors `execute.rs:70-255`).
//!
//! Note: `execute` inlines its CPI parser rather than exposing a helper, and the
//! deployed program is finalized for immutable release — so that instruction is
//! left byte-for-byte untouched. The CPI mirror lives in
//! `intent_factory::parser_mirror` (off-chain-only, excluded from the SBF build)
//! so this suite and the `cargo kani` proofs share ONE definition, built on the
//! SAME `read_u16_le` + `MAX_*` constants. A drift-proof pin would require
//! extracting the real parser into a shared helper (as `parse_transfer_section`
//! already is).

use intent_factory::constants::{
    MAX_ACC_PER_CPI, MAX_CPI_NB, MAX_OVERRIDE_PER_CPI, MAX_TRANSFER_NB,
};
use intent_factory::helpers::{parse_transfer_section, read_address, read_u16_le, read_u64_le};
use intent_factory::parser_mirror::{
    parse_cpi_section, serialize_cpi_section, validate_cpi_section, CpiSpec,
};
use pinocchio::Address;
use proptest::prelude::*;

const MAX: usize = MAX_TRANSFER_NB as usize;

fn bytes32() -> impl Strategy<Value = [u8; 32]> {
    proptest::array::uniform32(any::<u8>())
}

/// Generates a structurally valid CPI spec: `acc_count ∈ 1..=MAX_ACC_PER_CPI`, up
/// to `MAX_OVERRIDE_PER_CPI` overrides each with `pos < acc_count`, and a small
/// inner-data length.
fn cpi_spec() -> impl Strategy<Value = CpiSpec> {
    (1u8..=MAX_ACC_PER_CPI).prop_flat_map(|acc_count| {
        (
            Just(acc_count),
            prop::collection::vec((0u8..acc_count, any::<u8>()), 0..=MAX_OVERRIDE_PER_CPI as usize),
            0usize..64,
        )
            .prop_map(|(acc_count, overrides, inner_data_len)| CpiSpec {
                acc_count,
                overrides,
                inner_data_len,
            })
    })
}

proptest! {
    #[test]
    fn read_u64_le_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..64), start in 0usize..80) {
        let mut cursor = start;
        match read_u64_le(&bytes, &mut cursor) {
            Ok(_) => { prop_assert!(start + 8 <= bytes.len()); prop_assert_eq!(cursor, start + 8); }
            Err(_) => prop_assert!(start + 8 > bytes.len()),
        }
    }

    #[test]
    fn read_u16_le_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..64), start in 0usize..80) {
        let mut cursor = start;
        match read_u16_le(&bytes, &mut cursor) {
            Ok(_) => { prop_assert!(start + 2 <= bytes.len()); prop_assert_eq!(cursor, start + 2); }
            Err(_) => prop_assert!(start + 2 > bytes.len()),
        }
    }

    #[test]
    fn read_address_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..128), start in 0usize..160) {
        let mut cursor = start;
        match read_address(&bytes, &mut cursor) {
            Ok(_) => { prop_assert!(start + 32 <= bytes.len()); prop_assert_eq!(cursor, start + 32); }
            Err(_) => prop_assert!(start + 32 > bytes.len()),
        }
    }

    /// Never panics on arbitrary bytes; on success the count is bounded and the
    /// cursor advanced by exactly the section width.
    #[test]
    fn parse_transfer_section_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
        let mut cursor = 0usize;
        let mut dests = [Address::default(); MAX];
        let mut mins = [0u64; MAX];
        match parse_transfer_section(&bytes, &mut cursor, &mut dests, &mut mins) {
            Ok(nb) => {
                prop_assert!(nb >= 1 && nb <= MAX_TRANSFER_NB);
                prop_assert_eq!(cursor, 1 + nb as usize * (32 + 8));
            }
            Err(_) => { /* any rejection is fine — the property is "no panic" */ }
        }
    }

    /// Serialize any structured refund_foreign preimage, parse it back through the
    /// real helpers, and require an exact round-trip with the whole buffer consumed.
    #[test]
    fn refund_foreign_preimage_roundtrips(
        amount_in in any::<u64>(),
        salt in bytes32(),
        bound_mint in bytes32(),
        entries in prop::collection::vec((bytes32(), any::<u64>()), 1..=MAX),
    ) {
        // ---- serialize: amount_in | salt | bound_mint | transfer_nb | [dest|min]* ----
        let mut buf = Vec::new();
        buf.extend_from_slice(&amount_in.to_le_bytes());
        buf.extend_from_slice(&salt);
        buf.extend_from_slice(&bound_mint);
        buf.push(entries.len() as u8);
        for (d, m) in &entries {
            buf.extend_from_slice(d);
            buf.extend_from_slice(&m.to_le_bytes());
        }

        // ---- parse: mirrors refund_foreign.rs:21-45 ----
        let mut cursor = 0usize;
        let parsed_amount = read_u64_le(&buf, &mut cursor).unwrap();
        let mut parsed_salt = [0u8; 32];
        parsed_salt.copy_from_slice(&buf[cursor..cursor + 32]);
        cursor += 32;
        let parsed_bound = read_address(&buf, &mut cursor).unwrap();
        let mut dests = [Address::default(); MAX];
        let mut mins = [0u64; MAX];
        let nb = parse_transfer_section(&buf, &mut cursor, &mut dests, &mut mins).unwrap();

        // ---- round-trip identity + exact-length consumption ----
        prop_assert_eq!(parsed_amount, amount_in);
        prop_assert_eq!(parsed_salt, salt);
        prop_assert_eq!(parsed_bound, Address::new_from_array(bound_mint));
        prop_assert_eq!(nb as usize, entries.len());
        prop_assert_eq!(cursor, buf.len());
        for (i, (d, m)) in entries.iter().enumerate() {
            prop_assert_eq!(dests[i], Address::new_from_array(*d));
            prop_assert_eq!(mins[i], *m);
        }
    }

    /// `execute`'s CPI-block parser never panics on arbitrary bytes; on success
    /// every per-CPI count is within bounds and the buffer is consumed exactly.
    #[test]
    fn cpi_section_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..1024)) {
        match parse_cpi_section(&bytes) {
            Ok(specs) => {
                prop_assert!(!specs.is_empty() && specs.len() <= MAX_CPI_NB as usize);
                for s in &specs {
                    prop_assert!(s.acc_count >= 1 && s.acc_count <= MAX_ACC_PER_CPI);
                    prop_assert!(s.overrides.len() <= MAX_OVERRIDE_PER_CPI as usize);
                    for (pos, _) in &s.overrides {
                        prop_assert!(*pos < s.acc_count);
                    }
                }
            }
            Err(()) => { /* any rejection is fine — the property is "no panic" */ }
        }
    }

    /// Serialize any list of valid CPI specs, parse it back through the mirror,
    /// and require an exact round-trip with the whole buffer consumed.
    #[test]
    fn cpi_section_roundtrips(specs in prop::collection::vec(cpi_spec(), 1..=MAX_CPI_NB as usize)) {
        let parsed = parse_cpi_section(&serialize_cpi_section(&specs)).unwrap();
        prop_assert_eq!(parsed, specs);
    }

    /// The allocation-free `validate_cpi_section` (what kani proves) accepts and
    /// rejects exactly what the real `parse_cpi_section` does — pinning the kani
    /// twin to the parser it stands in for.
    #[test]
    fn cpi_section_validate_matches_parse(bytes in prop::collection::vec(any::<u8>(), 0..1024)) {
        prop_assert_eq!(validate_cpi_section(&bytes).is_ok(), parse_cpi_section(&bytes).is_ok());
    }

    /// The exact-consumption guard (`execute.rs:253`) rejects any trailing bytes
    /// after an otherwise-valid CPI section — no silently-ignored suffix.
    #[test]
    fn cpi_section_rejects_trailing_bytes(
        specs in prop::collection::vec(cpi_spec(), 1..=MAX_CPI_NB as usize),
        tail in prop::collection::vec(any::<u8>(), 1..8),
    ) {
        let mut buf = serialize_cpi_section(&specs);
        buf.extend_from_slice(&tail);
        prop_assert!(parse_cpi_section(&buf).is_err());
    }
}
