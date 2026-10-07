//! CPI-section scanning and invocation for `execute_bridge`.
//!
//! `execute` parses each CPI block and invokes it in the same pass. A bridge
//! execution cannot: it must find the carrier's instruction *before* anything is
//! invoked, because the carrier's bytes are what the deposit address is derived
//! from. So the section is walked once into fixed-size descriptors
//! (`scan_framing`), bound to the account array (`bind_accounts`), and only then
//! replayed through `invoke_all`.
//!
//! The framing rules, their error codes and their order are a faithful copy of
//! `execute.rs`'s inlined parser — deliberately, per the policy recorded in
//! `parser_mirror.rs`: the audited instruction is never refactored to share code.
//! The accept/reject set is identical to `execute`'s; only the *timing* differs,
//! and strictly in the safe direction: the self-CPI check, the callee denylist
//! and the exact-consumption check all run before the first `invoke_signed`
//! here, where `execute` runs them between invocations.
//!
//! `parser_mirror` pins `execute`'s framing off-chain; `proptest_bridge` pins
//! this one against that same mirror, so the two parsers cannot silently diverge.

use pinocchio::{
    cpi::{invoke_signed_with_slice, Signer},
    error::ProgramError,
    instruction::{InstructionAccount, InstructionView},
    AccountView, Address, ProgramResult,
};

use crate::bridge::is_registered_carrier;
use crate::bridge::reader::read_u8;
use crate::constants::{
    FLAG_INNER_SIGNER, FLAG_INNER_WRITABLE, MAX_ACC_PER_CPI, MAX_CPI_NB, MAX_OVERRIDE_PER_CPI,
};
use crate::errors::IntentSolverError;
use crate::helpers::{is_cpi_program_denied, read_u16_le};

/// Where one CPI block's pieces live, so the section is walked exactly once.
///
/// Override pairs are referenced by offset rather than stored: 16 blocks × 32
/// pairs would be 1 KiB of stack for data that is cheap to re-read, and
/// `read_overrides` gives both passes one definition to disagree about.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct CpiBlock {
    pub acc_count: u8,
    pub override_count: u8,
    /// Offset of the first `(pos, flags)` pair in the instruction data.
    pub overrides_at: usize,
    pub data_start: usize,
    pub data_end: usize,
    /// Index of this block's callee in the account array; set by `bind_accounts`.
    pub acc_start: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct Framing {
    pub blocks: [CpiBlock; MAX_CPI_NB as usize],
    pub count: u8,
}

#[derive(Clone, Copy, Debug)]
pub struct Scan {
    pub framing: Framing,
    /// Index of the block whose callee is the registered carrier.
    pub carrier: u8,
}

impl Scan {
    pub fn carrier_block(&self) -> &CpiBlock {
        &self.framing.blocks[self.carrier as usize]
    }
}

/// Walks the CPI section without touching accounts.
///
/// Byte-for-byte the same framing contract as `execute.rs`: `acc_count`
/// (`1..=MAX_ACC_PER_CPI`), `override_count` (`<=MAX_OVERRIDE_PER_CPI`), that
/// many `(pos, flags)` pairs with `pos < acc_count`, a `u16` inner-data length
/// and its body — then the section must end exactly at the end of the
/// instruction data.
// The bound check below is written as `< 1 || > MAX` rather than clippy's
// preferred range form, because it must read identically to the audited original
// in `execute.rs` — a reviewer diffing the two parsers should see no difference
// at all. The same lint fires on `execute.rs` and `parser_mirror.rs`.
#[allow(clippy::manual_range_contains)]
pub fn scan_framing(rest: &[u8], cursor: usize, cpi_count: u8) -> Result<Framing, ProgramError> {
    let mut framing = Framing {
        blocks: [CpiBlock::default(); MAX_CPI_NB as usize],
        count: cpi_count,
    };
    let mut cursor = cursor;

    for i in 0..cpi_count as usize {
        let acc_count = read_u8(rest, &mut cursor)?;
        if acc_count < 1 || acc_count > MAX_ACC_PER_CPI {
            return Err(IntentSolverError::InvalidCpiAccountSpec.into());
        }

        let override_count = read_u8(rest, &mut cursor)?;
        if override_count > MAX_OVERRIDE_PER_CPI {
            return Err(IntentSolverError::InvalidCpiAccountSpec.into());
        }

        let overrides_at = cursor;
        for _ in 0..override_count {
            let pos = read_u8(rest, &mut cursor)?;
            let _flags = read_u8(rest, &mut cursor)?;
            if pos >= acc_count {
                return Err(IntentSolverError::InvalidCpiAccountSpec.into());
            }
        }

        let inner_data_len = read_u16_le(rest, &mut cursor)? as usize;
        let data_start = cursor;
        let data_end = cursor
            .checked_add(inner_data_len)
            .ok_or(IntentSolverError::InsufficientData)?;
        // Prove the body is present now; both passes then slice it infallibly.
        rest.get(data_start..data_end)
            .ok_or(IntentSolverError::InsufficientData)?;
        cursor = data_end;

        framing.blocks[i] = CpiBlock {
            acc_count,
            override_count,
            overrides_at,
            data_start,
            data_end,
            acc_start: 0,
        };
    }

    // Same guard as `execute.rs`: trailing bytes mean the caller and this parser
    // disagree about the payload.
    if cursor != rest.len() {
        return Err(ProgramError::InvalidInstructionData);
    }

    Ok(framing)
}

/// Assigns each block its slice of the account array and locates the carrier.
///
/// The callee checks (`CpiToSelfNotAllowed`, `CpiProgramDenied`) are `execute`'s,
/// hoisted ahead of every invocation. Exactly one carrier CPI is required: zero
/// means nothing binds the commitment, and two would leave the program asserting
/// one route's terms while a second moved value on its own.
pub fn bind_accounts(
    framing: Framing,
    accounts: &[AccountView],
    first_cpi_account: usize,
    program_id: &Address,
) -> Result<Scan, ProgramError> {
    let mut framing = framing;
    let mut idx = first_cpi_account;
    let mut carrier: Option<u8> = None;

    for i in 0..framing.count as usize {
        let acc_count = framing.blocks[i].acc_count as usize;
        let cpi_slice = accounts
            .get(idx..idx + acc_count)
            .ok_or(IntentSolverError::NotEnoughAccounts)?;
        framing.blocks[i].acc_start = idx;
        idx += acc_count;

        let program_id_inner = cpi_slice[0].address();
        if program_id_inner == program_id {
            return Err(IntentSolverError::CpiToSelfNotAllowed.into());
        }
        if is_cpi_program_denied(program_id_inner) {
            return Err(IntentSolverError::CpiProgramDenied.into());
        }

        if is_registered_carrier(program_id_inner) {
            if carrier.is_some() {
                return Err(IntentSolverError::MultipleCarrierCpis.into());
            }
            carrier = Some(i as u8);
        }
    }

    let carrier = carrier.ok_or(IntentSolverError::NoCarrierCpi)?;
    Ok(Scan { framing, carrier })
}

/// Re-reads one block's `(pos, flags)` pairs. Shared by the scan and the invoke
/// pass so the two can never read the overrides differently.
pub fn read_overrides(
    rest: &[u8],
    block: &CpiBlock,
) -> Result<[(u8, u8); MAX_OVERRIDE_PER_CPI as usize], ProgramError> {
    let mut pairs = [(0u8, 0u8); MAX_OVERRIDE_PER_CPI as usize];
    let mut cursor = block.overrides_at;

    for pair in pairs.iter_mut().take(block.override_count as usize) {
        let pos = read_u8(rest, &mut cursor)?;
        let flags = read_u8(rest, &mut cursor)?;
        if pos >= block.acc_count {
            return Err(IntentSolverError::InvalidCpiAccountSpec.into());
        }
        *pair = (pos, flags);
    }

    Ok(pairs)
}

/// Invokes every block in order, signed by the intent PDA.
///
/// A copy of `execute.rs`'s invocation body, driven by descriptors instead of a
/// live cursor.
pub fn invoke_all(
    rest: &[u8],
    scan: &Scan,
    accounts: &[AccountView],
    pda: &Address,
    executor: &Address,
    pda_signers: &[Signer],
) -> ProgramResult {
    for i in 0..scan.framing.count as usize {
        let block = &scan.framing.blocks[i];
        let override_pairs = read_overrides(rest, block)?;

        let cpi_slice = accounts
            .get(block.acc_start..block.acc_start + block.acc_count as usize)
            .ok_or(IntentSolverError::NotEnoughAccounts)?;
        let program_id_inner = cpi_slice[0].address();
        let inner_accounts = &cpi_slice[1..];

        let mut cpi_metas = Vec::with_capacity(inner_accounts.len());
        for (j, account) in inner_accounts.iter().enumerate() {
            let slice_idx = (j + 1) as u8;
            cpi_metas.push(inner_account_meta(
                account,
                slice_idx,
                &override_pairs,
                block.override_count as usize,
                pda,
                executor,
            )?);
        }

        let inner_ix = InstructionView {
            program_id: program_id_inner,
            accounts: &cpi_metas,
            data: rest
                .get(block.data_start..block.data_end)
                .ok_or(IntentSolverError::InsufficientData)?,
        };
        invoke_signed_with_slice(&inner_ix, inner_accounts, pda_signers)?;
    }

    Ok(())
}

/// Builds one inner account's meta, applying the caller's sparse overrides.
///
/// A verbatim copy of the private `inner_account_meta` in `execute.rs`. It is
/// duplicated rather than shared because the audited instruction is left
/// byte-for-byte untouched (`parser_mirror.rs`); the copy is pinned to the
/// original by `inner_account_meta_is_pinned_to_execute` below, so the two cannot
/// drift silently.
pub fn inner_account_meta<'a>(
    account: &'a AccountView,
    slice_idx: u8,
    overrides: &[(u8, u8)],
    override_len: usize,
    pda: &'a Address,
    executor: &'a Address,
) -> Result<InstructionAccount<'a>, ProgramError> {
    let mut is_signer = false;
    let mut is_writable = account.is_writable();
    for (pos, flags) in overrides.iter().take(override_len) {
        if *pos == slice_idx {
            is_writable = (*flags & FLAG_INNER_WRITABLE) != 0;
            is_signer = (*flags & FLAG_INNER_SIGNER) != 0;
        }
    }
    if is_signer && account.address() != pda && account.address() != executor {
        return Err(IntentSolverError::InnerSignerNotAllowed.into());
    }
    if is_writable && !account.is_writable() {
        return Err(IntentSolverError::WritableEscalationNotAllowed.into());
    }
    Ok(InstructionAccount {
        address: account.address(),
        is_signer,
        is_writable,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    const EXECUTE_RS: &str = include_str!("../instructions/execute.rs");
    const CPI_SCAN_RS: &str = include_str!("cpi_scan.rs");

    /// Extracts a function's body — everything between its signature's opening
    /// brace and the first column-0 closing brace.
    fn body_of(source: &str, signature_start: &str) -> String {
        let start = source
            .find(signature_start)
            .unwrap_or_else(|| panic!("{signature_start} not found"));
        let open = source[start..].find(" {\n").expect("opening brace") + start + 3;
        let close = source[open..].find("\n}\n").expect("closing brace") + open;
        source[open..close].to_string()
    }

    /// The duplicated `inner_account_meta` must stay identical to the audited
    /// original. If `execute.rs` ever changes this logic, this fails rather than
    /// leaving variant 3 enforcing a different CPI sandbox from variant 0.
    #[test]
    fn inner_account_meta_is_pinned_to_execute() {
        let original = body_of(EXECUTE_RS, "fn inner_account_meta<'a>(");
        let copy = body_of(CPI_SCAN_RS, "pub fn inner_account_meta<'a>(");
        assert_eq!(
            original, copy,
            "inner_account_meta drifted from the audited copy in execute.rs"
        );
    }

    /// The audited instruction is deployed and must not change. Any edit to it —
    /// including one that keeps `inner_account_meta` identical — breaks this pin
    /// and forces a deliberate re-review.
    #[test]
    fn execute_rs_is_unchanged_since_the_audit() {
        let expected: [u8; 32] = [
            0x8a, 0xd4, 0xe3, 0xce, 0x05, 0xcb, 0x9e, 0xa8, 0xb9, 0xfe, 0xbc, 0x6b, 0xa5, 0xab,
            0x14, 0x6c, 0xed, 0x1c, 0x1e, 0x83, 0x3c, 0xcf, 0x77, 0x1c, 0xb4, 0xac, 0xfe, 0x34,
            0x70, 0x51, 0xa6, 0x97,
        ];
        assert_eq!(&Sha256::digest(EXECUTE_RS.as_bytes())[..], &expected[..]);
    }

    fn block(acc_count: u8, overrides: &[(u8, u8)], data: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        v.push(acc_count);
        v.push(overrides.len() as u8);
        for (pos, flags) in overrides {
            v.push(*pos);
            v.push(*flags);
        }
        v.extend_from_slice(&(data.len() as u16).to_le_bytes());
        v.extend_from_slice(data);
        v
    }

    #[test]
    fn scans_blocks_and_records_their_offsets() {
        let mut rest = Vec::new();
        rest.extend_from_slice(&block(4, &[(1, 0b11)], &[1, 2, 3]));
        rest.extend_from_slice(&block(12, &[(1, 0b11), (2, 0b10)], &[9; 40]));

        let framing = scan_framing(&rest, 0, 2).unwrap();
        assert_eq!(framing.count, 2);
        assert_eq!(framing.blocks[0].acc_count, 4);
        assert_eq!(framing.blocks[0].override_count, 1);
        assert_eq!(
            &rest[framing.blocks[0].data_start..framing.blocks[0].data_end],
            &[1, 2, 3]
        );
        assert_eq!(framing.blocks[1].acc_count, 12);
        assert_eq!(framing.blocks[1].override_count, 2);
        assert_eq!(
            framing.blocks[1].data_end - framing.blocks[1].data_start,
            40
        );

        let pairs = read_overrides(&rest, &framing.blocks[1]).unwrap();
        assert_eq!(pairs[0], (1, 0b11));
        assert_eq!(pairs[1], (2, 0b10));
    }

    #[test]
    fn refuses_the_same_framing_violations_as_execute() {
        // acc_count 0 and above the cap.
        for bad in [0u8, MAX_ACC_PER_CPI + 1] {
            let rest = block(bad, &[], &[]);
            assert_eq!(
                scan_framing(&rest, 0, 1).unwrap_err(),
                IntentSolverError::InvalidCpiAccountSpec.into()
            );
        }

        // Override position outside the block's account list.
        let rest = block(3, &[(3, 0b01)], &[]);
        assert_eq!(
            scan_framing(&rest, 0, 1).unwrap_err(),
            IntentSolverError::InvalidCpiAccountSpec.into()
        );

        // Too many overrides.
        let many: Vec<(u8, u8)> = (0..=MAX_OVERRIDE_PER_CPI).map(|_| (0u8, 0u8)).collect();
        let rest = block(4, &many, &[]);
        assert_eq!(
            scan_framing(&rest, 0, 1).unwrap_err(),
            IntentSolverError::InvalidCpiAccountSpec.into()
        );

        // Declared inner length running past the buffer.
        let mut rest = block(4, &[], &[1, 2, 3]);
        let len_at = rest.len() - 2 - 3;
        rest[len_at..len_at + 2].copy_from_slice(&999u16.to_le_bytes());
        assert_eq!(
            scan_framing(&rest, 0, 1).unwrap_err(),
            IntentSolverError::InsufficientData.into()
        );
    }

    #[test]
    fn refuses_trailing_bytes_after_the_section() {
        let mut rest = block(4, &[], &[1, 2, 3]);
        assert!(scan_framing(&rest, 0, 1).is_ok());
        rest.push(0);
        assert_eq!(
            scan_framing(&rest, 0, 1).unwrap_err(),
            ProgramError::InvalidInstructionData
        );
    }

    #[test]
    fn truncation_is_refused_at_every_width() {
        let rest = block(4, &[(1, 0b11)], &[1, 2, 3]);
        for width in 0..rest.len() {
            assert!(scan_framing(&rest[..width], 0, 1).is_err());
        }
        assert!(scan_framing(&rest, 0, 1).is_ok());
    }
}

/// Formal-verification harnesses — run with `cargo kani`.
///
/// Bounded like `parser_mirror`'s own proof. `cpi_count` is assumed in
/// `1..=MAX_CPI_NB`: `framing.blocks[i]` has no guard of its own, and the range is
/// what `parse_prefix` enforces (`prefix::verification::parse_prefix_never_panics`)
/// before every call.
#[cfg(kani)]
mod verification {
    use super::*;
    use crate::parser_mirror::validate_cpi_section;

    #[kani::proof]
    #[kani::unwind(9)]
    fn scan_framing_never_panics_bounded() {
        let bytes: [u8; 8] = kani::any();
        let len: usize = kani::any();
        kani::assume(len <= bytes.len());
        let cpi_count: u8 = kani::any();
        kani::assume(cpi_count >= 1 && cpi_count <= MAX_CPI_NB);
        let _ = scan_framing(&bytes[..len], 0, cpi_count);
    }

    /// Accepts exactly what `execute`'s parser accepts, as
    /// `bridge_scan_matches_the_execute_parser_mirror` samples.
    #[kani::proof]
    #[kani::unwind(9)]
    fn scan_framing_accepts_what_execute_accepts() {
        let bytes: [u8; 8] = kani::any();
        let len: usize = kani::any();
        kani::assume(len >= 1 && len <= bytes.len());
        let rest = &bytes[..len];
        kani::assume(rest[0] >= 1 && rest[0] <= MAX_CPI_NB);
        assert_eq!(
            scan_framing(rest, 1, rest[0]).is_ok(),
            validate_cpi_section(rest).is_ok()
        );
    }
}
