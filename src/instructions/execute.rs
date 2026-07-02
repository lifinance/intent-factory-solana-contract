use pinocchio::{
    cpi::{invoke_signed_with_slice, Seed, Signer},
    error::ProgramError,
    instruction::{InstructionAccount, InstructionView},
    AccountView, Address, ProgramResult,
};

use crate::constants::{
    FLAG_INNER_SIGNER, FLAG_INNER_WRITABLE, MAX_ACC_PER_CPI, MAX_CPI_NB, MAX_OVERRIDE_PER_CPI,
    MAX_TRANSFER_NB,
};
use crate::errors::IntentSolverError;
use crate::helpers::{
    close_pda_ata, is_cpi_program_denied, is_token_program_owned, read_spl_balance,
    read_u16_le, read_u64_le, sweep_pda_sol, verify_spl_source_ata,
};
use crate::intent_hash::{hash_intent, INTENT_PDA_SEED};

fn inner_account_meta<'a>(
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

pub fn execute(program_id: &Address, accounts: &mut [AccountView], rest: &[u8]) -> ProgramResult {
    // ---- 1. Parse instruction data (intent prefix; CPI blob follows) --------------------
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

    let mut transfer_min_amounts = [0u64; MAX_TRANSFER_NB as usize];
    for amount in transfer_min_amounts.iter_mut().take(transfer_nb as usize) {
        *amount = read_u64_le(rest, &mut cursor)?;
    }

    let mut cpi_cursor = cursor;
    let cpi_count = *rest
        .get(cpi_cursor)
        .ok_or(IntentSolverError::InsufficientData)?;
    cpi_cursor += 1;
    if cpi_count == 0 || cpi_count > MAX_CPI_NB {
        return Err(IntentSolverError::InvalidCpiCount.into());
    }

    // ---- 2. Account list (executor, pda, refund, from_program, [pda_ata], checks, CPIs) ---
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

    // ---- 3. From-token path + mint for preimage (SOL vs SPL canonical ATA -> ta.mint) -----
    let (from_is_spl, token_program_from, pda_ata, mint_pubkey) =
        if from_program.address() == &pinocchio_system::ID {
            (false, None, None, pinocchio_system::ID)
        } else if from_program.address() == &pinocchio_token::ID
            || from_program.address() == &pinocchio_token_2022::ID
        {
            let pa = accounts.get(idx).ok_or(IntentSolverError::NotEnoughAccounts)?;
            idx += 1;
            let mint = verify_spl_source_ata(pda, from_program, pa)?;
            (true, Some(from_program), Some(pa), mint)
        } else {
            return Err(IntentSolverError::WrongTokenProgram.into());
        };

    let transfer_section_start = idx;
    let mut transfer_dest_pubkeys = [Address::default(); MAX_TRANSFER_NB as usize];
    for (i, dest) in accounts
        .iter()
        .skip(transfer_section_start)
        .take(transfer_nb as usize)
        .enumerate()
    {
        transfer_dest_pubkeys[i] = *dest.address();
    }
    if transfer_nb as usize > accounts.len().saturating_sub(transfer_section_start) {
        return Err(IntentSolverError::NotEnoughAccounts.into());
    }
    idx += transfer_nb as usize;

    for i in 0..transfer_nb as usize {
        for j in 0..i {
            if transfer_dest_pubkeys[i] == transfer_dest_pubkeys[j] {
                return Err(IntentSolverError::DuplicateTransferDestination.into());
            }
        }
    }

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

    // ---- 5. Pre-snapshot balances at transfer-check destinations -------------------------
    // Non-existing ATAs are indistinguishable from SOL accounts; post-balance picks the right one.
    let mut pre_lamports = [0u64; MAX_TRANSFER_NB as usize];
    let mut pre_spl = [0u64; MAX_TRANSFER_NB as usize];
    for (i, dest) in accounts
        .iter()
        .skip(transfer_section_start)
        .take(transfer_nb as usize)
        .enumerate()
    {
        pre_lamports[i] = dest.lamports();
        pre_spl[i] = read_spl_balance(dest)?;
    }

    // ---- 6. Multi-CPI loop (wire after intent prefix: cpi_count + repeated CPI specs) -----
    for _ in 0..cpi_count {
        let acc_count = *rest
            .get(cpi_cursor)
            .ok_or(IntentSolverError::InsufficientData)?;
        cpi_cursor += 1;
        if acc_count < 1 || acc_count > MAX_ACC_PER_CPI {
            return Err(IntentSolverError::InvalidCpiAccountSpec.into());
        }

        let override_count = *rest
            .get(cpi_cursor)
            .ok_or(IntentSolverError::InsufficientData)?;
        cpi_cursor += 1;
        if override_count > MAX_OVERRIDE_PER_CPI {
            return Err(IntentSolverError::InvalidCpiAccountSpec.into());
        }

        let mut override_pairs = [(0u8, 0u8); MAX_OVERRIDE_PER_CPI as usize];
        for pair in override_pairs.iter_mut().take(override_count as usize) {
            let pos = *rest
                .get(cpi_cursor)
                .ok_or(IntentSolverError::InsufficientData)?;
            cpi_cursor += 1;
            let flags = *rest
                .get(cpi_cursor)
                .ok_or(IntentSolverError::InsufficientData)?;
            cpi_cursor += 1;
            if pos >= acc_count {
                return Err(IntentSolverError::InvalidCpiAccountSpec.into());
            }
            *pair = (pos, flags);
        }

        let inner_data_len = read_u16_le(rest, &mut cpi_cursor)? as usize;
        let inner_data_end = cpi_cursor
            .checked_add(inner_data_len)
            .ok_or(IntentSolverError::InsufficientData)?;
        let inner_ix_data = rest
            .get(cpi_cursor..inner_data_end)
            .ok_or(IntentSolverError::InsufficientData)?;
        cpi_cursor = inner_data_end;

        let acc_count_usize = acc_count as usize;
        let cpi_slice = accounts
            .get(idx..idx + acc_count_usize)
            .ok_or(IntentSolverError::NotEnoughAccounts)?;
        idx += acc_count_usize;

        let program_id_inner = cpi_slice[0].address();
        if program_id_inner == program_id {
            return Err(IntentSolverError::CpiToSelfNotAllowed.into());
        }
        if is_cpi_program_denied(program_id_inner) {
            return Err(IntentSolverError::CpiProgramDenied.into());
        }

        let inner_accounts = &cpi_slice[1..];
        let mut cpi_metas = Vec::with_capacity(inner_accounts.len());
        for (j, account) in inner_accounts.iter().enumerate() {
            let slice_idx = (j + 1) as u8;
            cpi_metas.push(inner_account_meta(
                account,
                slice_idx,
                &override_pairs,
                override_count as usize,
                pda.address(),
                executor.address(),
            )?);
        }

        let inner_ix = InstructionView {
            program_id: program_id_inner,
            accounts: &cpi_metas,
            data: inner_ix_data,
        };
        invoke_signed_with_slice(&inner_ix, inner_accounts, &pda_signers)?;
    }

    if cpi_cursor != rest.len() {
        return Err(ProgramError::InvalidInstructionData);
    }

    // ---- 6b. Native-SOL output: sweep PDA residual to the swap recipient ------------------
    if pda.lamports() != 0 {
        let mut best_idx: Option<usize> = None;
        let mut best_received: u64 = 0;
        for i in 0..transfer_nb as usize {
            let dest = accounts
                .get(transfer_section_start + i)
                .ok_or(IntentSolverError::NotEnoughAccounts)?;
            if dest.owner() != &pinocchio_system::ID {
                continue;
            }
            let received = dest.lamports().saturating_sub(pre_lamports[i]);
            if best_idx.is_none() || received > best_received {
                best_idx = Some(i);
                best_received = received;
            }
        }
        if let Some(i) = best_idx {
            let recipient = accounts
                .get(transfer_section_start + i)
                .ok_or(IntentSolverError::NotEnoughAccounts)?;
            sweep_pda_sol(pda, recipient, &pda_signers)?;
        }
    }

    // ---- 7. Outcome checks: (a) source wallet empty, (b) transfer min deltas ------------
    if from_is_spl {
        let pa = pda_ata.ok_or(IntentSolverError::NotEnoughAccounts)?;
        if read_spl_balance(pa)? != 0 {
            return Err(IntentSolverError::FromAtaNotEmpty.into());
        }
    }

    if pda.lamports() != 0 {
        return Err(IntentSolverError::SolSourcePdaNotDrained.into());
    }

    for (i, dest) in accounts
        .iter()
        .skip(transfer_section_start)
        .take(transfer_nb as usize)
        .enumerate()
    {
        let delta = if is_token_program_owned(dest) {
            read_spl_balance(dest)?.saturating_sub(pre_spl[i])
        } else if dest.owner() == &pinocchio_system::ID {
            dest.lamports().saturating_sub(pre_lamports[i])
        } else {
            0
        };

        if delta < transfer_min_amounts[i] {
            return Err(IntentSolverError::MinAmountNotMet.into());
        }
    }

    // ---- 8. Cleanup (close SPL ATA; for SOL, full lamports transferred in swap) ------------------------------------
    if from_is_spl {
        let tp = token_program_from.ok_or(IntentSolverError::NotEnoughAccounts)?;
        let pa = pda_ata.ok_or(IntentSolverError::NotEnoughAccounts)?;
        close_pda_ata(pda, pa, executor, tp, &pda_signers)?;
    }

    Ok(())
}
