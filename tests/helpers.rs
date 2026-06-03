#![allow(dead_code)]

use sha2::{Digest, Sha256};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

pub fn empty_account() -> Account {
    Account::new(1_000_000, 0, &solana_sdk_ids::system_program::ID)
}

pub fn executable_system_program_account() -> Account {
    Account {
        lamports: 1_000_000,
        data: vec![],
        owner: solana_sdk_ids::native_loader::ID,
        executable: true,
        rent_epoch: 0,
    }
}

pub const EXECUTE_AMOUNT_IN: u64 = 1;
pub const REFUND_AMOUNT_IN: u64 = 1;
pub const EXECUTE_SALT: [u8; 32] = [7u8; 32];
pub const REFUND_SALT: [u8; 32] = [9u8; 32];

pub fn derive_intent_pda(
    program_id: &Pubkey,
    funder: &Pubkey,
    mint: &Pubkey,
    amount_in: u64,
    salt: &[u8; 32],
    executor: &Pubkey,
    transfer_destinations: &[Pubkey],
    transfer_min_amounts: &[u64],
) -> Pubkey {
    let transfer_nb = transfer_destinations.len() as u8;
    let mut hasher = Sha256::new();
    hasher.update(b"isv1");
    hasher.update(funder.to_bytes());
    hasher.update(mint.to_bytes());
    hasher.update(amount_in.to_le_bytes());
    hasher.update(salt);
    hasher.update(executor.to_bytes());
    hasher.update([transfer_nb]);
    for (dest, min) in transfer_destinations.iter().zip(transfer_min_amounts.iter()) {
        hasher.update(dest.to_bytes());
        hasher.update(min.to_le_bytes());
    }
    let intent_hash: [u8; 32] = hasher.finalize().into();
    Pubkey::find_program_address(&[b"intent", intent_hash.as_ref()], program_id).0
}

pub fn cpi_block(acc_count: u8, overrides: &[(u8, u8)], inner_data: &[u8]) -> Vec<u8> {
    let mut block = Vec::new();
    block.push(acc_count);
    block.push(overrides.len() as u8);
    for (pos, flags) in overrides {
        block.push(*pos);
        block.push(*flags);
    }
    block.extend_from_slice(&(inner_data.len() as u16).to_le_bytes());
    block.extend_from_slice(inner_data);
    block
}

pub fn system_transfer_ix_data(lamports: u64) -> [u8; 12] {
    let mut data = [0u8; 12];
    data[..4].copy_from_slice(&2u32.to_le_bytes());
    data[4..].copy_from_slice(&lamports.to_le_bytes());
    data
}

pub fn execute_data(transfer_nb: u8, cpi_blocks: &[Vec<u8>]) -> Vec<u8> {
    let mut data = Vec::new();
    data.push(0); // variant execute
    data.extend_from_slice(&EXECUTE_AMOUNT_IN.to_le_bytes());
    data.extend_from_slice(&EXECUTE_SALT);
    data.push(transfer_nb);
    for _ in 0..transfer_nb {
        data.extend_from_slice(&0u64.to_le_bytes());
    }
    data.push(cpi_blocks.len() as u8);
    for block in cpi_blocks {
        data.extend_from_slice(block);
    }
    data
}

pub fn execute_data_with_mins(transfer_mins: &[u64], cpi_blocks: &[Vec<u8>]) -> Vec<u8> {
    let mut data = Vec::new();
    data.push(0); // variant execute
    data.extend_from_slice(&EXECUTE_AMOUNT_IN.to_le_bytes());
    data.extend_from_slice(&EXECUTE_SALT);
    data.push(transfer_mins.len() as u8);
    for min in transfer_mins {
        data.extend_from_slice(&min.to_le_bytes());
    }
    data.push(cpi_blocks.len() as u8);
    for block in cpi_blocks {
        data.extend_from_slice(block);
    }
    data
}

pub fn refund_data(transfer_nb: u8) -> Vec<u8> {
    let mut data = Vec::new();
    data.push(1); // variant refund
    data.extend_from_slice(&REFUND_AMOUNT_IN.to_le_bytes());
    data.extend_from_slice(&REFUND_SALT);
    data.push(transfer_nb);
    for _ in 0..transfer_nb {
        data.extend_from_slice(&Pubkey::new_unique().to_bytes()); // destination
        data.extend_from_slice(&0u64.to_le_bytes()); // min
    }
    data
}

pub fn derive_associated_token_address(
    wallet: &Pubkey,
    mint: &Pubkey,
    token_program: &Pubkey,
) -> Pubkey {
    Pubkey::find_program_address(
        &[wallet.as_ref(), token_program.as_ref(), mint.as_ref()],
        &pinocchio_associated_token_account::ID,
    )
    .0
}

pub fn token_account(owner: &Pubkey, mint: &Pubkey, amount: u64, token_program: &Pubkey) -> Account {
    let mut data = vec![0u8; pinocchio_token::state::Account::LEN];
    data[0..32].copy_from_slice(&mint.to_bytes());
    data[32..64].copy_from_slice(&owner.to_bytes());
    data[64..72].copy_from_slice(&amount.to_le_bytes());
    data[108] = 1; // AccountState::Initialized
    Account {
        lamports: 1_000_000,
        data,
        owner: *token_program,
        executable: false,
        rent_epoch: 0,
    }
}

pub fn build_execute_instruction(
    program_id: Pubkey,
    executor: Pubkey,
    pda: Pubkey,
    funder: Pubkey,
    destination: Pubkey,
    cpi_accounts: Vec<AccountMeta>,
    cpi_blocks: &[Vec<u8>],
) -> Instruction {
    let mut metas = vec![
        AccountMeta::new_readonly(executor, true),
        AccountMeta::new(pda, false),
        AccountMeta::new_readonly(funder, false),
        AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
        AccountMeta::new_readonly(destination, false),
    ];
    metas.extend(cpi_accounts);
    Instruction::new_with_bytes(program_id, &execute_data(1, cpi_blocks), metas)
}
