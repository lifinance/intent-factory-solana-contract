//! `refund_foreign_bridge` (variant 4): recover assets from a cross-chain intent.
//!
//! The v2 counterpart of `refund_foreign`, and the **only** way funds ever leave a
//! v2 vault other than a successful `execute_bridge`. The two commitments are
//! domain-separated (`isv1` / `isv2`), so variants 1 and 2 cannot derive a v2
//! address at all — without this instruction a cross-chain deposit that is never
//! executed is stranded permanently.
//!
//! Two cases it exists for:
//!
//! * the bundle was funded but never solved — quote expired, no route, carrier
//!   de-registered;
//! * the carrier refunded the order back to the PDA *after* `execute_bridge`
//!   already ran and closed the source ATA. lifiIntents' keeper prepends an
//!   idempotent ATA create before refunding, so the tokens reappear in a
//!   recreated `ATA(pda, mint)` that only a foreign-asset recovery can reach.
//!
//! Like v1's foreign variant it takes the bound mint from instruction data rather
//! than reading it off the source ATA, which is what lets it recover the bound
//! asset *and* anything else the PDA holds. There is no plain v2 `refund`: this is
//! a strict superset of one.
//!
//! Numbered to match `refund_foreign.rs` block for block, so the two read side by
//! side.

use pinocchio::{
    cpi::{Seed, Signer},
    error::ProgramError,
    AccountView, Address, ProgramResult,
};

use crate::bridge::commitment::commit_v2;
use crate::bridge::log::log_bytes;
use crate::bridge::prefix::parse_refund_prefix;
use crate::errors::IntentSolverError;
use crate::helpers::{refund_spl_to_wallet, sweep_pda_sol, verify_spl_source_ata};
use crate::intent_hash::INTENT_PDA_SEED;

pub fn refund_foreign_bridge(
    program_id: &Address,
    accounts: &mut [AccountView],
    rest: &[u8],
) -> ProgramResult {
    // ---- 1. Parse instruction data (full v2 preimage, incl. the bound mint) --------------
    // Every field here is a commitment input and nothing else: it selects no
    // account, no amount and no destination, it only addresses the vault. That is
    // what makes caller-supplied terms safe on this path where they would not be
    // on `execute_bridge`'s — a refund performs no delivery, so there is nothing
    // to misstate, and wrong values simply fail to derive the PDA holding the
    // funds. Do not use `prefix.terms`, `amount_in`, `min_amount` or `min_out` for
    // anything below; doing so would quietly invalidate that argument.
    let prefix = parse_refund_prefix(rest)?;

    // ---- 2. Account header ---------------------------------------------------------------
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

    // Either the funder or the executor may authorize a foreign refund. The
    // funder is readonly and never signs in `execute_bridge`; here it is the
    // recovery destination and one of the two eligible signers.
    if !funder.is_signer() && !executor.is_signer() {
        return Err(ProgramError::MissingRequiredSignature);
    }

    // ---- 3. From-token path + recovered mint (SOL vs SPL canonical ATA -> ta.mint). The
    //         recovered mint comes from the source ATA and is independent of `bound_mint`. -
    let (from_is_spl, pda_ata, recovered_mint) = if from_program.address() == &pinocchio_system::ID
    {
        (false, None, pinocchio_system::ID)
    } else if from_program.address() == &pinocchio_token::ID
        || from_program.address() == &pinocchio_token_2022::ID
    {
        let pa = accounts
            .get(idx)
            .ok_or(IntentSolverError::NotEnoughAccounts)?;
        idx += 1;
        let mint = verify_spl_source_ata(pda, from_program, pa)?;
        (true, Some(pa), mint)
    } else {
        return Err(IntentSolverError::WrongTokenProgram.into());
    };

    // ---- 4. Commitment (v2: terms -> salt -> hash), PDA verify, CPI signer seeds ----------
    let intent = commit_v2(
        program_id,
        funder.address(),
        &prefix.bound_mint,
        prefix.amount_in,
        &prefix.terms,
        prefix.nonce_for_salt(),
        executor.address(),
        prefix.min_amount,
        prefix.min_out,
    )?;

    if pda.address() != &intent.address {
        // Same diagnostic as `execute_bridge`: `InvalidPda` on its own cannot
        // tell an operator which field diverged from the bundle row.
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

    // ---- 5. Recover funds to the `funder` account, then close the vault path --------------
    if from_is_spl {
        let pda_ata = pda_ata.ok_or(IntentSolverError::NotEnoughAccounts)?;
        let funder_ata = accounts
            .get(idx)
            .ok_or(IntentSolverError::NotEnoughAccounts)?;
        idx += 1;
        let mint = accounts
            .get(idx)
            .ok_or(IntentSolverError::NotEnoughAccounts)?;
        idx += 1;
        let system_program_account = accounts
            .get(idx)
            .ok_or(IntentSolverError::NotEnoughAccounts)?;
        idx += 1;
        let ata_program = accounts
            .get(idx)
            .ok_or(IntentSolverError::NotEnoughAccounts)?;
        idx += 1;
        let memo_program = accounts
            .get(idx)
            .ok_or(IntentSolverError::NotEnoughAccounts)?;

        // Payer / rent recipient = whichever eligible account signed (prefer funder).
        let payer = if funder.is_signer() && funder.is_writable() {
            funder
        } else if executor.is_signer() && executor.is_writable() {
            executor
        } else {
            return Err(IntentSolverError::SignerNotWritable.into());
        };

        refund_spl_to_wallet(
            pda,
            pda_ata,
            funder,
            funder_ata,
            mint,
            system_program_account,
            ata_program,
            memo_program,
            from_program,
            payer,
            &recovered_mint,
            &pda_signers,
        )?;
    } else {
        sweep_pda_sol(pda, funder, &pda_signers)?;
    }

    Ok(())
}
