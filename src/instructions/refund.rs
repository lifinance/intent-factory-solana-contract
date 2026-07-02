use pinocchio::{
    cpi::{Seed, Signer},
    error::ProgramError,
    AccountView, Address, ProgramResult,
};

use crate::constants::MAX_TRANSFER_NB;
use crate::errors::IntentSolverError;
use crate::helpers::{
    associated_token_address, close_pda_ata, create_ata_idempotent, read_address,
    read_u64_le, transfer_pda_ata_all, verify_spl_source_ata, sweep_pda_sol
};
use crate::intent_hash::{hash_intent, INTENT_PDA_SEED};

pub fn refund(program_id: &Address, accounts: &mut [AccountView], rest: &[u8]) -> ProgramResult {
    // ---- 1. Parse instruction data (full intent preimage, no CPI blob) -------------------
    let mut cursor = 0usize;
    let amount_in = read_u64_le(rest, &mut cursor)?;
    let salt_slice = rest
        .get(cursor..cursor + 32)
        .ok_or(IntentSolverError::InsufficientData)?;
    let mut salt = [0u8; 32];
    salt.copy_from_slice(salt_slice);
    cursor += 32;

    let transfer_nb = *rest.get(cursor).ok_or(IntentSolverError::InsufficientData)?;
    cursor += 1;
    if transfer_nb == 0 || transfer_nb > MAX_TRANSFER_NB {
        return Err(IntentSolverError::InvalidTransferNb.into());
    }

    let mut transfer_dest_pubkeys = [Address::default(); MAX_TRANSFER_NB as usize];
    let mut transfer_min_amounts = [0u64; MAX_TRANSFER_NB as usize];
    for i in 0..transfer_nb as usize {
        transfer_dest_pubkeys[i] = read_address(rest, &mut cursor)?;
        transfer_min_amounts[i] = read_u64_le(rest, &mut cursor)?;
    }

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

    if !executor.is_signer() {
        return Err(ProgramError::MissingRequiredSignature);
    }

    // ---- 3. From-token path + mint for preimage (SOL vs SPL canonical ATA -> ta.mint) ----
    let (from_is_spl, pda_ata, mint_pubkey) = if from_program.address() == &pinocchio_system::ID {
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

    // ---- 4. Intent hash, PDA verify, CPI signer seeds ------------------------------------
    let intent_hash = hash_intent(
        refund.address(),
        &mint_pubkey,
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

    // ---- 5. Refund funds to the `refund` account, then close the vault -------------------
    if from_is_spl {
        let pda_ata = pda_ata.ok_or(IntentSolverError::NotEnoughAccounts)?;
        let refund_ata = accounts.get(idx).ok_or(IntentSolverError::NotEnoughAccounts)?;
        idx += 1;
        let mint = accounts.get(idx).ok_or(IntentSolverError::NotEnoughAccounts)?;
        idx += 1;
        let system_program_account = accounts.get(idx).ok_or(IntentSolverError::NotEnoughAccounts)?;
        idx += 1;
        let ata_program = accounts.get(idx).ok_or(IntentSolverError::NotEnoughAccounts)?;

        if ata_program.address() != &pinocchio_associated_token_account::ID {
            return Err(ProgramError::IncorrectProgramId);
        }
        if mint.address() != &mint_pubkey {
            return Err(IntentSolverError::InvalidDestinationAta.into());
        }
        let expected_refund_ata =
            associated_token_address(refund.address(), mint.address(), from_program.address())?;
        if refund_ata.address() != &expected_refund_ata {
            return Err(IntentSolverError::InvalidDestinationAta.into());
        }

        create_ata_idempotent(
            executor,
            refund_ata,
            refund,
            mint,
            system_program_account,
            from_program,
        )?;
        transfer_pda_ata_all(pda, pda_ata, refund_ata, mint, from_program, &pda_signers)?;
        close_pda_ata(pda, pda_ata, executor, from_program, &pda_signers)?;
    } else {
        sweep_pda_sol(pda, refund, &pda_signers)?;
    }

    Ok(())
}
