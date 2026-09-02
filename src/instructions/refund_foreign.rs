use pinocchio::{
    cpi::{Seed, Signer},
    error::ProgramError,
    AccountView, Address, ProgramResult,
};

use crate::constants::MAX_TRANSFER_NB;
use crate::errors::IntentSolverError;
use crate::helpers::{
    parse_transfer_section, read_address, read_u64_le, refund_spl_to_wallet, sweep_pda_sol,
    verify_spl_source_ata,
};
use crate::intent_hash::{hash_intent, INTENT_PDA_SEED};

pub fn refund_foreign(
    program_id: &Address,
    accounts: &mut [AccountView],
    rest: &[u8],
) -> ProgramResult {
    // ---- 1. Parse instruction data (full intent preimage, incl. the bound mint) ----------
    let mut cursor = 0usize;
    let amount_in = read_u64_le(rest, &mut cursor)?;
    let salt_slice = rest
        .get(cursor..cursor + 32)
        .ok_or(IntentSolverError::InsufficientData)?;
    let mut salt = [0u8; 32];
    salt.copy_from_slice(salt_slice);
    cursor += 32;

    // The bound mint travels in the data (it cannot be read from the source ATA, which
    // holds the *recovered* asset). It identifies the intent PDA but not what is swept.
    let bound_mint = read_address(rest, &mut cursor)?;

    let mut transfer_dest_pubkeys = [Address::default(); MAX_TRANSFER_NB as usize];
    let mut transfer_min_amounts = [0u64; MAX_TRANSFER_NB as usize];
    let transfer_nb = parse_transfer_section(
        rest,
        &mut cursor,
        &mut transfer_dest_pubkeys,
        &mut transfer_min_amounts,
    )?;

    if cursor != rest.len() {
        return Err(ProgramError::InvalidInstructionData);
    }

    // ---- 2. Account header ---------------------------------------------------------------
    let mut idx = 0usize;
    let executor = accounts.get(idx).ok_or(IntentSolverError::NotEnoughAccounts)?;
    idx += 1;
    let pda = accounts.get(idx).ok_or(IntentSolverError::NotEnoughAccounts)?;
    idx += 1;
    let refund = accounts.get(idx).ok_or(IntentSolverError::NotEnoughAccounts)?;
    idx += 1;
    let from_program = accounts.get(idx).ok_or(IntentSolverError::NotEnoughAccounts)?;
    idx += 1;

    // Either the refund account or the executor may authorize a foreign refund.
    if !refund.is_signer() && !executor.is_signer() {
        return Err(ProgramError::MissingRequiredSignature);
    }

    // ---- 3. From-token path + recovered mint (SOL vs SPL canonical ATA -> ta.mint). The
    //         recovered mint comes from the source ATA and is independent of `bound_mint`. -
    let (from_is_spl, pda_ata, recovered_mint) =
        if from_program.address() == &pinocchio_system::ID {
            (false, None, pinocchio_system::ID)
        } else if from_program.address() == &pinocchio_token::ID
            || from_program.address() == &pinocchio_token_2022::ID
        {
            let pa = accounts.get(idx).ok_or(IntentSolverError::NotEnoughAccounts)?;
            idx += 1;
            let mint = verify_spl_source_ata(pda, from_program, pa)?;
            (true, Some(pa), mint)
        } else {
            return Err(IntentSolverError::WrongTokenProgram.into());
        };

    // ---- 4. Intent hash (bound mint from data), PDA verify, CPI signer seeds -------------
    let intent_hash = hash_intent(
        refund.address(),
        &bound_mint,
        amount_in,
        &salt,
        executor.address(),
        transfer_nb,
        &transfer_dest_pubkeys[..transfer_nb as usize],
        &transfer_min_amounts[..transfer_nb as usize],
    );

    let (pda_expected, bump) = Address::derive_program_address(
        &[INTENT_PDA_SEED, intent_hash.as_ref()],
        program_id,
    )
    .ok_or(IntentSolverError::InvalidPda)?;
    if pda.address() != &pda_expected {
        return Err(IntentSolverError::InvalidPda.into());
    }
    let bump_seed = [bump];
    let pda_seed_arr = [
        Seed::from(INTENT_PDA_SEED),
        Seed::from(intent_hash.as_ref()),
        Seed::from(&bump_seed),
    ];
    let pda_signers = [Signer::from(&pda_seed_arr)];

    // ---- 5. Recover funds to the `refund` account, then close the vault path --------------
    if from_is_spl {
        let pda_ata = pda_ata.ok_or(IntentSolverError::NotEnoughAccounts)?;
        let refund_ata = accounts.get(idx).ok_or(IntentSolverError::NotEnoughAccounts)?;
        idx += 1;
        let mint = accounts.get(idx).ok_or(IntentSolverError::NotEnoughAccounts)?;
        idx += 1;
        let system_program_account = accounts.get(idx).ok_or(IntentSolverError::NotEnoughAccounts)?;
        idx += 1;
        let ata_program = accounts.get(idx).ok_or(IntentSolverError::NotEnoughAccounts)?;
        idx += 1;
        let memo_program = accounts.get(idx).ok_or(IntentSolverError::NotEnoughAccounts)?;

        // Payer / rent recipient = whichever eligible account signed (prefer refund).
        let payer = if refund.is_signer() && refund.is_writable() {
            refund
        } else if executor.is_signer() && executor.is_writable() {
            executor
        } else {
            return Err(IntentSolverError::SignerNotWritable.into());
        };

        refund_spl_to_wallet(
            pda,
            pda_ata,
            refund,
            refund_ata,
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
        sweep_pda_sol(pda, refund, &pda_signers)?;
    }

    Ok(())
}
