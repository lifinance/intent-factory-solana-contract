use bytemuck::pod_read_unaligned;
use pinocchio::{
    cpi::{invoke_with_slice, Signer},
    error::ProgramError,
    instruction::InstructionView,
    AccountView, Address, ProgramResult,
};

use crate::constants::{MAX_TRANSFER_NB, MEMO_PROGRAM_ID};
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

/// Parses the transfer section shared by `refund` and `refund_foreign`:
/// `transfer_nb` (validated `1..=MAX_TRANSFER_NB`) followed by `transfer_nb`
/// `(destination, min_amount)` pairs, filling the caller's fixed-size buffers and
/// advancing `cursor`. Returns `transfer_nb`.
pub fn parse_transfer_section(
    rest: &[u8],
    cursor: &mut usize,
    transfer_dest_pubkeys: &mut [Address; MAX_TRANSFER_NB as usize],
    transfer_min_amounts: &mut [u64; MAX_TRANSFER_NB as usize],
) -> Result<u8, ProgramError> {
    let transfer_nb = *rest.get(*cursor).ok_or(IntentSolverError::InsufficientData)?;
    *cursor += 1;
    if transfer_nb == 0 || transfer_nb > MAX_TRANSFER_NB {
        return Err(IntentSolverError::InvalidTransferNb.into());
    }

    for i in 0..transfer_nb as usize {
        transfer_dest_pubkeys[i] = read_address(rest, cursor)?;
        transfer_min_amounts[i] = read_u64_le(rest, cursor)?;
    }

    Ok(transfer_nb)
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

/// SPL recovery tail shared by `refund` and `refund_foreign`: validates the
/// destination accounts against the source-verified `verified_mint`, then
/// ensures the `refund` wallet's canonical ATA exists, transfers the full source
/// balance into it, and closes the source ATA (rent to `payer`). `verified_mint`
/// is the mint returned by `verify_spl_source_ata` for `pda_ata`; the token move
/// always operates on that asset, whatever it is. The `refund_ata` equality
/// check pins the destination to the hash-bound `refund` wallet, so the caller's
/// signer can never redirect the funds elsewhere.
///
/// On the Token-2022 path a Memo CPI is emitted immediately before the
/// transfer: the `MemoTransfer` extension only accepts a memo that is the
/// transfer's immediately preceding sibling at the same invocation depth, so a
/// destination ATA requiring incoming memos is unrefundable unless this
/// program provides the memo itself.
#[allow(clippy::too_many_arguments)]
pub fn refund_spl_to_wallet(
    pda: &AccountView,
    pda_ata: &AccountView,
    refund: &AccountView,
    refund_ata: &AccountView,
    mint: &AccountView,
    system_program: &AccountView,
    ata_program: &AccountView,
    memo_program: &AccountView,
    from_program: &AccountView,
    payer: &AccountView,
    verified_mint: &Address,
    pda_signers: &[Signer],
) -> ProgramResult {
    if ata_program.address() != &pinocchio_associated_token_account::ID {
        return Err(ProgramError::IncorrectProgramId);
    }
    if memo_program.address() != &MEMO_PROGRAM_ID {
        return Err(ProgramError::IncorrectProgramId);
    }
    if mint.address() != verified_mint {
        return Err(IntentSolverError::InvalidDestinationAta.into());
    }
    let expected_refund_ata =
        associated_token_address(refund.address(), mint.address(), from_program.address())?;
    if refund_ata.address() != &expected_refund_ata {
        return Err(IntentSolverError::InvalidDestinationAta.into());
    }

    create_ata_idempotent(payer, refund_ata, refund, mint, system_program, from_program)?;
    if from_program.address() == &pinocchio_token_2022::ID {
        let memo_ix = InstructionView {
            program_id: memo_program.address(),
            accounts: &[],
            data: b"lifi-smart-deposit-refund",
        };
        invoke_with_slice::<&AccountView>(&memo_ix, &[])?;
    }
    transfer_pda_ata_all(pda, pda_ata, refund_ata, mint, from_program, pda_signers)?;
    close_pda_ata(pda, pda_ata, payer, from_program, pda_signers)?;
    Ok(())
}
