#![allow(dead_code)]

use intent_factory::intent_hash::{hash_intent, INTENT_PDA_SEED};
use mollusk_svm::Mollusk;
use pinocchio::Address;
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

/// SPL Memo program v2, mirroring `intent_factory::constants::MEMO_PROGRAM_ID`
/// (asserted equal in `memo_keyed_account`).
pub const MEMO_PROGRAM_ID: Pubkey = Pubkey::new_from_array([
    0x05, 0x4a, 0x53, 0x5a, 0x99, 0x29, 0x21, 0x06, 0x4d, 0x24, 0xe8, 0x71, 0x60, 0xda, 0x38, 0x7c,
    0x7c, 0x35, 0xb5, 0xdd, 0xbc, 0x92, 0xbb, 0x81, 0xe4, 0x1f, 0xa8, 0x40, 0x41, 0x05, 0x44, 0x8d,
]);

pub const MEMO_ELF: &[u8] = include_bytes!("fixtures/spl_memo.so");

pub fn add_memo_program(mollusk: &mut Mollusk) {
    mollusk.add_program_with_loader_and_elf(
        &MEMO_PROGRAM_ID,
        &mollusk_svm::program::loader_keys::LOADER_V2,
        MEMO_ELF,
    );
}

pub fn memo_keyed_account() -> (Pubkey, Account) {
    assert_eq!(
        MEMO_PROGRAM_ID.to_bytes(),
        *intent_factory::constants::MEMO_PROGRAM_ID.as_array(),
    );
    (
        MEMO_PROGRAM_ID,
        mollusk_svm::program::create_program_account_loader_v2(MEMO_ELF),
    )
}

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

/// Derives the intent PDA using the program's real `hash_intent`, so the test
/// harness can never drift from the on-chain preimage encoding.
pub fn derive_intent_pda(
    program_id: &Pubkey,
    refund: &Pubkey,
    mint: &Pubkey,
    amount_in: u64,
    salt: &[u8; 32],
    executor: &Pubkey,
    transfer_destinations: &[Pubkey],
    transfer_min_amounts: &[u64],
) -> Pubkey {
    let to_addr = |pk: &Pubkey| Address::new_from_array(pk.to_bytes());
    let destinations: Vec<Address> = transfer_destinations.iter().map(to_addr).collect();
    let intent_hash = hash_intent(
        &to_addr(refund),
        &to_addr(mint),
        amount_in,
        salt,
        &to_addr(executor),
        transfer_destinations.len() as u8,
        &destinations,
        transfer_min_amounts,
    );
    Pubkey::find_program_address(&[INTENT_PDA_SEED, intent_hash.as_ref()], program_id).0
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

/// `refund_foreign` (variant 2) data with a random bound mint and `transfer_nb`
/// junk destinations — for malformed-payload tests.
pub fn refund_foreign_data(transfer_nb: u8) -> Vec<u8> {
    let mut data = Vec::new();
    data.push(2); // variant refund_foreign
    data.extend_from_slice(&REFUND_AMOUNT_IN.to_le_bytes());
    data.extend_from_slice(&REFUND_SALT);
    data.extend_from_slice(&Pubkey::new_unique().to_bytes()); // bound_mint
    data.push(transfer_nb);
    for _ in 0..transfer_nb {
        data.extend_from_slice(&Pubkey::new_unique().to_bytes()); // destination
        data.extend_from_slice(&0u64.to_le_bytes()); // min
    }
    data
}

/// Standard 1-destination `refund_foreign` payload. `bound_mint` identifies the
/// intent PDA (the SPL mint for an SPL intent, or the System program id for a SOL
/// intent); it is independent of the asset being recovered.
pub fn refund_foreign_payload(bound_mint: &Pubkey, transfer_dest: &Pubkey) -> Vec<u8> {
    let mut data = Vec::new();
    data.push(2); // variant refund_foreign
    data.extend_from_slice(&REFUND_AMOUNT_IN.to_le_bytes());
    data.extend_from_slice(&REFUND_SALT);
    data.extend_from_slice(&bound_mint.to_bytes());
    data.push(1);
    data.extend_from_slice(&transfer_dest.to_bytes());
    data.extend_from_slice(&0u64.to_le_bytes());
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

/// Classic SPL Token mint (82-byte layout), no authorities.
pub fn mint_account(decimals: u8, token_program: &Pubkey) -> Account {
    let mut data = vec![0u8; 82];
    // mint_authority: COption::None (tag 0), supply 0
    data[44] = decimals;
    data[45] = 1; // is_initialized
    // freeze_authority: COption::None (tag 0)
    Account {
        lamports: 1_000_000,
        data,
        owner: *token_program,
        executable: false,
        rent_epoch: 0,
    }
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
    refund: Pubkey,
    destination: Pubkey,
    cpi_accounts: Vec<AccountMeta>,
    cpi_blocks: &[Vec<u8>],
) -> Instruction {
    let mut metas = vec![
        AccountMeta::new_readonly(executor, true),
        AccountMeta::new(pda, false),
        AccountMeta::new_readonly(refund, false),
        AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
        AccountMeta::new_readonly(destination, false),
    ];
    metas.extend(cpi_accounts);
    Instruction::new_with_bytes(program_id, &execute_data(1, cpi_blocks), metas)
}
