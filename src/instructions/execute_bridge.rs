//! `execute_bridge` (variant 3): execute a cross-chain intent.
//!
//! The sibling of `execute` for intents whose value leaves the chain. It keeps
//! that instruction's shape — a fixed account header, the same CPI framing, drain
//! and delta checks and close — and replaces one thing: where `execute` reads
//! the delivery terms from the instruction data, this one *recovers* them from
//! the carrier instruction it is about to run, and re-derives the deposit address
//! from them.
//!
//! That inversion is the whole design. The caller never supplies the salt, so it
//! cannot assert a delivery it is not performing: if the route in front of the
//! program would send the value to a different chain, recipient or token than the
//! depositor was promised, the recomputed address simply is not the account
//! holding the funds, and the transaction fails `InvalidPda`.
//!
//! Variant 3 is SPL-only. A native-SOL v2 intent is never executed — its carrier
//! would have to name an SPL mint, and there is no ATA to bind — so a System
//! `from_program` is refused before the CPI section is read, and such a vault is
//! recovered through `refund_foreign_bridge`.
//!
//! The two floors it enforces are proportional (`bridge::ratio`): the carrier
//! must take a committed share of what the vault holds and promise a committed
//! output per unit it takes, so a larger deposit obliges a larger pull and a
//! larger promise.
//!
//! Numbered to match `execute.rs` block for block, so the two read side by side.

use pinocchio::{
    cpi::{Seed, Signer},
    error::ProgramError,
    sysvars::{clock::Clock, Sysvar},
    AccountView, Address, ProgramResult,
};

use crate::bridge::commitment::commit_v2;
use crate::bridge::cpi_scan::{bind_accounts, invoke_all, scan_framing};
use crate::bridge::facts::DecodeCtx;
use crate::bridge::log::log_bytes;
use crate::bridge::policy::{bind, BindCtx};
use crate::bridge::prefix::parse_prefix;
use crate::bridge::{decode_carrier, registered_carrier};
use crate::errors::IntentSolverError;
use crate::helpers::{close_pda_ata, read_spl_balance, verify_spl_source_ata};
use crate::intent_hash::INTENT_PDA_SEED;

pub fn execute_bridge(
    program_id: &Address,
    accounts: &mut [AccountView],
    rest: &[u8],
) -> ProgramResult {
    // ---- 1. Parse instruction data (bridge prefix; CPI blob follows) --------------------
    let (prefix, cpi_start) = parse_prefix(rest)?;

    // ---- 2. Account list (executor, pda, funder, from_program, pda_ata, CPIs) ------------
    let mut idx = 0usize;
    let executor = accounts
        .get(idx)
        .ok_or(IntentSolverError::NotEnoughAccounts)?;
    idx += 1;
    let pda = accounts
        .get(idx)
        .ok_or(IntentSolverError::NotEnoughAccounts)?;
    idx += 1;
    let funder = accounts
        .get(idx)
        .ok_or(IntentSolverError::NotEnoughAccounts)?;
    idx += 1;
    let from_program = accounts
        .get(idx)
        .ok_or(IntentSolverError::NotEnoughAccounts)?;
    idx += 1;

    if !executor.is_signer() {
        return Err(ProgramError::MissingRequiredSignature);
    }

    // ---- 3. From-token path: SPL only (canonical ATA -> ta.mint for the preimage) --------
    // A native-SOL v2 intent is never executed — its carrier would have to name
    // an SPL mint, and `bind` would have no ATA to bind — so a System
    // `from_program` is refused here, before the CPI section is read, with the
    // code the other instructions use for an unaccepted token program. Native
    // SOL is recovered through `refund_foreign_bridge`.
    if from_program.address() != &pinocchio_token::ID
        && from_program.address() != &pinocchio_token_2022::ID
    {
        return Err(IntentSolverError::WrongTokenProgram.into());
    }
    let pda_ata = accounts
        .get(idx)
        .ok_or(IntentSolverError::NotEnoughAccounts)?;
    idx += 1;
    let mint_pubkey = verify_spl_source_ata(pda, from_program, pda_ata)?;
    // The vault balance the committed share is measured against, read before
    // any CPI can move it.
    let deposit = read_spl_balance(pda_ata)?;

    // ---- 4. Scan the CPI section and locate the carrier ----------------------------------
    // Nothing is invoked yet: the carrier's bytes decide the deposit address, so
    // they must be read — and every framing, callee and consumption rule
    // enforced — before the first CPI runs.
    let scan = bind_accounts(
        scan_framing(rest, cpi_start, prefix.cpi_count)?,
        accounts,
        idx,
        program_id,
    )?;

    let carrier_block = scan.carrier_block();
    let carrier_slice = accounts
        .get(carrier_block.acc_start..carrier_block.acc_start + carrier_block.acc_count as usize)
        .ok_or(IntentSolverError::NotEnoughAccounts)?;
    let carrier_program = carrier_slice[0].address();
    let carrier_accounts = &carrier_slice[1..];
    let carrier_data = rest
        .get(carrier_block.data_start..carrier_block.data_end)
        .ok_or(IntentSolverError::InsufficientData)?;

    // ---- 5. Decode the carrier instruction and bind its facts to this intent -------------
    // The decoder owns shape and returns normalized facts; `bind` owns every
    // comparison with the intent and runs the same way for every carrier.
    let facts = decode_carrier(
        carrier_program,
        carrier_data,
        carrier_accounts,
        &DecodeCtx {
            mint: &mint_pubkey,
            from_program: from_program.address(),
        },
    )?;
    // The scan admitted this program as a carrier, so the lookup cannot miss;
    // it refuses with `decode_carrier`'s own fallback code rather than panicking.
    let carrier = registered_carrier(carrier_program).ok_or(IntentSolverError::NoCarrierCpi)?;
    // A live cluster's clock is never before 1970. Read as 0, a negative one
    // would make the horizon refuse every real order rather than pass one.
    let now = u64::try_from(Clock::get()?.unix_timestamp).unwrap_or(0);
    let ctx = BindCtx {
        executor: executor.address(),
        pda: pda.address(),
        funder: funder.address(),
        pda_ata: pda_ata.address(),
        mint: &mint_pubkey,
        from_program: from_program.address(),
        deposit,
        min_in_rate: prefix.min_in_rate,
        min_out_rate: prefix.min_out_rate,
        now,
        max_refund_horizon: carrier.max_refund_horizon,
    };
    let bound = bind(&facts, &ctx, carrier_accounts)?;

    // ---- 6. Rebuild the commitment and verify the PDA ------------------------------------
    let intent = commit_v2(
        program_id,
        funder.address(),
        &mint_pubkey,
        &bound.terms,
        prefix.nonce_for_salt(),
        executor.address(),
        prefix.min_in_rate,
        prefix.min_out_rate,
    )?;

    if pda.address() != &intent.address {
        // The only diagnostic this program emits: without it a terms mismatch is
        // indistinguishable from a malformed request, and the operator has
        // nothing to diff against the bundle row.
        log_bytes(&[&intent.salt, &intent.hash]);
        return Err(IntentSolverError::InvalidPda.into());
    }
    let bump_seed = [intent.bump];
    let pda_seed_arr = [
        Seed::from(INTENT_PDA_SEED),
        Seed::from(intent.hash.as_ref()),
        Seed::from(&bump_seed),
    ];
    let pda_signers = [Signer::from(&pda_seed_arr)];

    // ---- 7. Custody: the carrier's own account, re-derived from its bytes ----------------
    // Custody is not a header account: `bind` proved this slot holds the account
    // the carrier's own bytes derive, so the snapshot below reads that account.
    let custody = carrier_accounts
        .get(bound.custody_slot)
        .ok_or(IntentSolverError::CarrierAccountMismatch)?;

    // ---- 8. Pre-snapshot the custody balance ---------------------------------------------
    // The escrow token account usually does not exist yet — the carrier creates
    // it — so the pre-balance reads 0: `read_spl_balance` returns 0 for an empty
    // or non-token account and parses only a token account.
    let pre_spl = read_spl_balance(custody)?;

    // ---- 9. Multi-CPI loop ----------------------------------------------------------------
    invoke_all(
        rest,
        &scan,
        accounts,
        pda.address(),
        executor.address(),
        &pda_signers,
    )?;

    // ---- 10. Outcome checks: (a) source ATA empty, (b) PDA lamport-free, (c) delta -------
    if read_spl_balance(pda_ata)? != 0 {
        return Err(IntentSolverError::FromAtaNotEmpty.into());
    }

    // The drain invariant `execute` also enforces (README, "What v2 does not
    // support"): lamports on the PDA fail the execution unless a route CPI moves
    // them; otherwise `refund_foreign_bridge`'s SOL path recovers them.
    if pda.lamports() != 0 {
        return Err(IntentSolverError::SolSourcePdaNotDrained.into());
    }

    // Custody is the carrier's token account, so the delta is its token balance;
    // a slot that is still not a token account after the CPIs reads 0 and fails
    // the checks below.
    let delta = read_spl_balance(custody)?.saturating_sub(pre_spl);

    // What the carrier instruction declared it would pull is what custody must
    // have received. The committed share was proven on those bytes in `bind`;
    // this ties them to the value that actually moved, so a route cannot declare
    // one amount and move another.
    if delta != bound.input_amount {
        return Err(IntentSolverError::CustodyDeltaMismatch.into());
    }

    // ---- 11. Cleanup: close the source ATA, rent to the executor --------------------------
    close_pda_ata(pda, pda_ata, executor, from_program, &pda_signers)?;

    Ok(())
}
