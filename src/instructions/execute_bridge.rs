//! `execute_bridge` (variant 3): execute a cross-chain intent.
//!
//! The sibling of `execute` for intents whose value leaves the chain. It keeps
//! that instruction's shape — same account header, same CPI framing, same drain
//! and delta checks, same close — and replaces one thing: where `execute` reads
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
//! Numbered to match `execute.rs` block for block, so the two read side by side.

use pinocchio::{
    cpi::{Seed, Signer},
    error::ProgramError,
    sysvars::{clock::Clock, Sysvar},
    AccountView, Address, ProgramResult,
};

use crate::bridge::commitment::{commit_v2, resolve_terms};
use crate::bridge::cpi_scan::{bind_accounts, invoke_all, scan_framing};
use crate::bridge::decode_carrier;
use crate::bridge::facts::DecodeCtx;
use crate::bridge::log::log_bytes;
use crate::bridge::policy::{bind, BindCtx};
use crate::bridge::prefix::parse_prefix;
use crate::errors::IntentSolverError;
use crate::helpers::{
    close_pda_ata, is_token_program_owned, read_spl_balance, sweep_pda_sol, verify_spl_source_ata,
};
use crate::intent_hash::INTENT_PDA_SEED;

pub fn execute_bridge(
    program_id: &Address,
    accounts: &mut [AccountView],
    rest: &[u8],
) -> ProgramResult {
    // ---- 1. Parse instruction data (bridge prefix; CPI blob follows) --------------------
    let (prefix, cpi_start) = parse_prefix(rest)?;

    // ---- 2. Account list (executor, pda, funder, from_program, [pda_ata], CPIs) ----------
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

    // ---- 3. From-token path + mint for preimage (SOL vs SPL canonical ATA -> ta.mint) -----
    let (from_is_spl, token_program_from, pda_ata, mint_pubkey) =
        if from_program.address() == &pinocchio_system::ID {
            (false, None, None, pinocchio_system::ID)
        } else if from_program.address() == &pinocchio_token::ID
            || from_program.address() == &pinocchio_token_2022::ID
        {
            let pa = accounts
                .get(idx)
                .ok_or(IntentSolverError::NotEnoughAccounts)?;
            idx += 1;
            let mint = verify_spl_source_ata(pda, from_program, pa)?;
            (true, Some(from_program), Some(pa), mint)
        } else {
            return Err(IntentSolverError::WrongTokenProgram.into());
        };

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
    let (facts, unbindable_mask) = decode_carrier(
        carrier_program,
        carrier_data,
        carrier_accounts,
        &DecodeCtx {
            mint: &mint_pubkey,
            from_program: from_program.address(),
        },
    )?;
    let ctx = BindCtx {
        executor: executor.address(),
        pda: pda.address(),
        pda_ata: pda_ata.map(|account| account.address()),
        mint: &mint_pubkey,
        from_program: from_program.address(),
        min_amount: prefix.min_amount,
        min_out: prefix.min_out,
        now: Clock::get()?.unix_timestamp,
    };
    let bound = bind(&facts, &ctx, carrier_accounts)?;

    // ---- 6. Rebuild the commitment and verify the PDA ------------------------------------
    let terms = resolve_terms(bound.partial_terms(), unbindable_mask, &prefix.hints)?;
    let intent = commit_v2(
        program_id,
        funder.address(),
        &mint_pubkey,
        prefix.amount_in,
        &terms,
        prefix.nonce_for_salt(),
        executor.address(),
        prefix.min_amount,
        prefix.min_out,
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
    // No header slot carries custody. The decoder derived the account the
    // carrier credits and `bind` proved the slot holds it; re-reading the slot
    // here ties the account snapshotted below to that proof — one fewer index
    // on the wire and nothing the caller can point elsewhere.
    let custody = carrier_accounts
        .get(bound.custody_slot)
        .ok_or(IntentSolverError::CarrierAccountMismatch)?;
    if custody.address() != &bound.expected_custody {
        return Err(IntentSolverError::CustodyAccountMismatch.into());
    }

    // ---- 8. Pre-snapshot the custody balance ---------------------------------------------
    // The escrow token account usually does not exist yet — the carrier creates
    // it — so lamports and token balance are both captured and the post-balance
    // decides which one the delta is measured in, exactly as `execute` does.
    let pre_lamports = custody.lamports();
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

    // ---- 9b. Native-SOL source: sweep the PDA residual to the custody account -------------
    // Only reachable on a native-SOL source, where custody is System-owned; a
    // token custody account is never a sweep target.
    if pda.lamports() != 0 && custody.owner() == &pinocchio_system::ID {
        sweep_pda_sol(pda, custody, &pda_signers)?;
    }

    // ---- 10. Outcome checks: (a) source wallet empty, (b) custody delta -------------------
    if from_is_spl {
        let pa = pda_ata.ok_or(IntentSolverError::NotEnoughAccounts)?;
        if read_spl_balance(pa)? != 0 {
            return Err(IntentSolverError::FromAtaNotEmpty.into());
        }
    }

    if pda.lamports() != 0 {
        return Err(IntentSolverError::SolSourcePdaNotDrained.into());
    }

    let delta = if is_token_program_owned(custody) {
        read_spl_balance(custody)?.saturating_sub(pre_spl)
    } else if custody.owner() == &pinocchio_system::ID {
        custody.lamports().saturating_sub(pre_lamports)
    } else {
        0
    };

    if delta < prefix.min_amount {
        return Err(IntentSolverError::MinAmountNotMet.into());
    }

    // What the carrier instruction declared it would pull is what custody must
    // have received. `min_amount` alone would let a route declare one amount and
    // move another; this ties the bytes that were bound to the value that moved.
    if delta != bound.input_amount {
        return Err(IntentSolverError::CustodyDeltaMismatch.into());
    }

    // ---- 11. Cleanup (close SPL ATA; for SOL, full lamports transferred in the route) -----
    if from_is_spl {
        let tp = token_program_from.ok_or(IntentSolverError::NotEnoughAccounts)?;
        let pa = pda_ata.ok_or(IntentSolverError::NotEnoughAccounts)?;
        close_pda_ata(pda, pa, executor, tp, &pda_signers)?;
    }

    Ok(())
}
