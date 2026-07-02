use bytemuck::pod_read_unaligned;
use pinocchio::{
    cpi::Signer,
    error::ProgramError,
    AccountView, Address, ProgramResult,
};

use crate::errors::IntentSolverError;

pub fn is_cpi_program_denied(program_id: &Address) -> bool {
    *program_id == solana_sdk_ids::bpf_loader::ID
        || *program_id == solana_sdk_ids::bpf_loader_upgradeable::ID
        || *program_id == solana_sdk_ids::bpf_loader_deprecated::ID
        || *program_id == solana_sdk_ids::loader_v4::ID
}

pub fn is_token_program_owned(account: &AccountView) -> bool {
    account.owner() == &pinocchio_token::ID || account.owner() == &pinocchio_token_2022::ID
}

pub fn read_u64_le(rest: &[u8], cursor: &mut usize) -> Result<u64, ProgramError> {
    let end = cursor
        .checked_add(8)
        .ok_or(IntentSolverError::InsufficientData)?;
    let slice = rest
        .get(*cursor..end)
        .ok_or(IntentSolverError::InsufficientData)?;
    *cursor = end;
    Ok(pod_read_unaligned::<u64>(slice))
}

pub fn read_u16_le(rest: &[u8], cursor: &mut usize) -> Result<u16, ProgramError> {
    let end = cursor
        .checked_add(2)
        .ok_or(IntentSolverError::InsufficientData)?;
    let slice = rest
        .get(*cursor..end)
        .ok_or(IntentSolverError::InsufficientData)?;
    *cursor = end;
    Ok(pod_read_unaligned::<u16>(slice))
}

pub fn read_address(rest: &[u8], cursor: &mut usize) -> Result<Address, ProgramError> {
    let end = cursor
        .checked_add(32)
        .ok_or(IntentSolverError::InsufficientData)?;
    let slice = rest
        .get(*cursor..end)
        .ok_or(IntentSolverError::InsufficientData)?;
    *cursor = end;
    let mut bytes = [0u8; 32];
    bytes.copy_from_slice(slice);
    Ok(Address::new_from_array(bytes))
}

pub fn associated_token_address(
    wallet: &Address,
    mint: &Address,
    token_program: &Address,
) -> Result<Address, ProgramError> {
    let seeds: [&[u8]; 3] = [wallet.as_ref(), token_program.as_ref(), mint.as_ref()];
    let (ata, _) = Address::derive_program_address(&seeds, &pinocchio_associated_token_account::ID)
        .ok_or(IntentSolverError::AtaDerivationFailed)?;
    Ok(ata)
}

pub fn verify_spl_source_ata(
    pda: &AccountView,
    from_program: &AccountView,
    pda_ata: &AccountView,
) -> Result<Address, ProgramError> {
    if pda_ata.owner() != from_program.address() {
        return Err(IntentSolverError::InvalidSourceAta.into());
    }

    let mint = if from_program.address() == &pinocchio_token::ID {
        let ta = pinocchio_token::state::Account::from_account_view(pda_ata)
            .map_err(|_| IntentSolverError::InvalidSourceAta)?;
        if ta.owner() != pda.address() {
            return Err(IntentSolverError::InvalidSourceAta.into());
        }
        *ta.mint()
    } else if from_program.address() == &pinocchio_token_2022::ID {
        let ta = pinocchio_token_2022::state::Account::from_account_view(pda_ata)
            .map_err(|_| IntentSolverError::InvalidSourceAta)?;
        if ta.owner() != pda.address() {
            return Err(IntentSolverError::InvalidSourceAta.into());
        }
        *ta.mint()
    } else {
        return Err(IntentSolverError::WrongTokenProgram.into());
    };

    let expected = associated_token_address(pda.address(), &mint, from_program.address())?;
    if pda_ata.address() != &expected {
        return Err(IntentSolverError::InvalidSourceAta.into());
    }

    Ok(mint)
}

pub fn read_spl_balance(account: &AccountView) -> Result<u64, ProgramError> {
    if account.is_data_empty() || account.owner() == &pinocchio_system::ID {
        return Ok(0);
    }

    if account.owner() == &pinocchio_token::ID {
        let ta = pinocchio_token::state::Account::from_account_view(account)?;
        return Ok(ta.amount());
    }

    if account.owner() == &pinocchio_token_2022::ID {
        let ta = pinocchio_token_2022::state::Account::from_account_view(account)?;
        return Ok(ta.amount());
    }

    Ok(0)
}

pub fn sweep_pda_sol(
    pda: &AccountView,
    recipient: &AccountView,
    pda_signers: &[Signer],
) -> ProgramResult {
    let amount = pda.lamports();
    if amount == 0 {
        return Ok(());
    }

    pinocchio_system::instructions::Transfer {
        from: pda,
        to: recipient,
        lamports: amount,
    }
    .invoke_signed(pda_signers)
}

pub fn create_ata_idempotent(
    payer: &AccountView,
    ata: &AccountView,
    wallet: &AccountView,
    mint: &AccountView,
    system_program_account: &AccountView,
    token_program: &AccountView,
) -> ProgramResult {
    pinocchio_associated_token_account::instructions::CreateIdempotent {
        funding_account: payer,
        account: ata,
        wallet,
        mint,
        system_program: system_program_account,
        token_program,
    }
    .invoke()
}

pub fn transfer_pda_ata_all(
    pda: &AccountView,
    pda_ata: &AccountView,
    dest_ata: &AccountView,
    mint: &AccountView,
    token_program: &AccountView,
    pda_signers: &[Signer],
) -> ProgramResult {
    let amount = read_spl_balance(pda_ata)?;
    if amount == 0 {
        return Ok(());
    }

    let decimals = if token_program.address() == &pinocchio_token::ID {
        pinocchio_token::state::Mint::from_account_view(mint)?.decimals()
    } else {
        pinocchio_token_2022::state::Mint::from_account_view(mint)?.decimals()
    };

    pinocchio_token_2022::instructions::TransferChecked {
        from: pda_ata,
        mint,
        to: dest_ata,
        authority: pda,
        amount,
        decimals,
        token_program: token_program.address(),
    }
    .invoke_signed(pda_signers)
}

pub fn close_pda_ata(
    pda: &AccountView,
    pda_ata: &AccountView,
    recipient: &AccountView,
    token_program: &AccountView,
    pda_signers: &[Signer],
) -> ProgramResult {
    pinocchio_token_2022::instructions::CloseAccount {
        account: pda_ata,
        destination: recipient,
        authority: pda,
        token_program: token_program.address(),
    }
    .invoke_signed(pda_signers)
}
