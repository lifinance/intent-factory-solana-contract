mod helpers;

use helpers::{
    add_memo_program, derive_associated_token_address, derive_intent_pda, empty_account,
    executable_system_program_account, memo_keyed_account, mint_account, refund_data,
    token_account, MEMO_PROGRAM_ID, REFUND_AMOUNT_IN, REFUND_SALT,
};
use mollusk_svm::Mollusk;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

#[test]
fn refund_rejects_transfer_nb_zero() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let instruction = Instruction::new_with_bytes(program_id, &refund_data(0), vec![]);
    let result = mollusk.process_instruction(&instruction, &[]);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_rejects_truncated_payload() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let mut data = refund_data(1);
    data.pop();
    let instruction = Instruction::new_with_bytes(program_id, &data, vec![]);
    let result = mollusk.process_instruction(&instruction, &[]);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_requires_executor_signature() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &solana_sdk_ids::system_program::ID,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let instruction = Instruction::new_with_bytes(
        program_id,
        &{
            let mut data = Vec::new();
            data.push(1);
            data.extend_from_slice(&REFUND_AMOUNT_IN.to_le_bytes());
            data.extend_from_slice(&REFUND_SALT);
            data.push(1);
            data.extend_from_slice(&transfer_dest.to_bytes());
            data.extend_from_slice(&0u64.to_le_bytes());
            data
        },
        vec![
            AccountMeta::new_readonly(executor, false), // not signer
            AccountMeta::new(pda, false),
            AccountMeta::new(refund, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
        ],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (solana_sdk_ids::system_program::ID, empty_account()),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_rejects_wrong_token_program() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &solana_sdk_ids::system_program::ID,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let wrong_program = Pubkey::new_unique();
    let instruction = Instruction::new_with_bytes(
        program_id,
        &{
            let mut data = Vec::new();
            data.push(1);
            data.extend_from_slice(&REFUND_AMOUNT_IN.to_le_bytes());
            data.extend_from_slice(&REFUND_SALT);
            data.push(1);
            data.extend_from_slice(&transfer_dest.to_bytes());
            data.extend_from_slice(&0u64.to_le_bytes());
            data
        },
        vec![
            AccountMeta::new_readonly(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new(refund, false),
            AccountMeta::new_readonly(wrong_program, false),
        ],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (wrong_program, empty_account()),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_rejects_transfer_nb_too_large() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let instruction = Instruction::new_with_bytes(program_id, &refund_data(9), vec![]);
    let result = mollusk.process_instruction(&instruction, &[]);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_rejects_pda_mismatch() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let transfer_dest = Pubkey::new_unique();
    let wrong_pda = Pubkey::new_unique();
    let instruction = Instruction::new_with_bytes(
        program_id,
        &{
            let mut data = Vec::new();
            data.push(1);
            data.extend_from_slice(&REFUND_AMOUNT_IN.to_le_bytes());
            data.extend_from_slice(&REFUND_SALT);
            data.push(1);
            data.extend_from_slice(&transfer_dest.to_bytes());
            data.extend_from_slice(&0u64.to_le_bytes());
            data
        },
        vec![
            AccountMeta::new_readonly(executor, true),
            AccountMeta::new(wrong_pda, false),
            AccountMeta::new(refund, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
        ],
    );
    let accounts = vec![
        (executor, empty_account()),
        (wrong_pda, empty_account()),
        (refund, empty_account()),
        (solana_sdk_ids::system_program::ID, empty_account()),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}


#[test]
fn refund_sol_happy_path_succeeds() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &solana_sdk_ids::system_program::ID,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let data = {
        let mut data = Vec::new();
        data.push(1);
        data.extend_from_slice(&REFUND_AMOUNT_IN.to_le_bytes());
        data.extend_from_slice(&REFUND_SALT);
        data.push(1);
        data.extend_from_slice(&transfer_dest.to_bytes());
        data.extend_from_slice(&0u64.to_le_bytes());
        data
    };
    let instruction = Instruction::new_with_bytes(
        program_id,
        &data,
        vec![
            AccountMeta::new_readonly(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new(refund, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
        ],
    );

    let mut pda_account = empty_account();
    pda_account.lamports = 1_500_000;
    let accounts = vec![
        (executor, empty_account()),
        (pda, pda_account),
        (refund, empty_account()),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_ok());
}

#[test]
fn refund_spl_classic_happy_path_succeeds() {
    let program_id = Pubkey::new_unique();
    let mut mollusk = Mollusk::new(&program_id, "intent_factory");
    mollusk_svm_programs_token::token::add_program(&mut mollusk);
    mollusk_svm_programs_token::associated_token::add_program(&mut mollusk);
    add_memo_program(&mut mollusk);

    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let token_program = mollusk_svm_programs_token::token::ID;
    let transfer_dest = Pubkey::new_unique();

    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &mint, &token_program);
    let refund_ata = derive_associated_token_address(&refund, &mint, &token_program);

    const REFUNDED_TOKENS: u64 = 12_345;

    let mut data = Vec::new();
    data.push(1);
    data.extend_from_slice(&REFUND_AMOUNT_IN.to_le_bytes());
    data.extend_from_slice(&REFUND_SALT);
    data.push(1);
    data.extend_from_slice(&transfer_dest.to_bytes());
    data.extend_from_slice(&0u64.to_le_bytes());

    let instruction = Instruction::new_with_bytes(
        program_id,
        &data,
        vec![
            AccountMeta::new(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(refund_ata, false),
            AccountMeta::new_readonly(mint, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new_readonly(pinocchio_associated_token_account::ID, false),
            AccountMeta::new_readonly(MEMO_PROGRAM_ID, false),
        ],
    );

    let mut executor_account = empty_account();
    executor_account.lamports = 10_000_000; // funds refund_ata creation
    let accounts = vec![
        (executor, executor_account),
        (pda, empty_account()),
        (refund, empty_account()),
        (
            token_program,
            mollusk_svm_programs_token::token::account(),
        ),
        (
            pda_ata,
            token_account(&pda, &mint, REFUNDED_TOKENS, &token_program),
        ),
        (refund_ata, solana_account::Account::default()),
        (mint, mint_account(6, &token_program)),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
        (
            pinocchio_associated_token_account::ID,
            mollusk_svm_programs_token::associated_token::account(),
        ),
        memo_keyed_account(),
    ];

    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_ok());

    // Full balance lands in refund_ata (amount field at offset 64..72).
    let refund_ata_after = result
        .resulting_accounts
        .iter()
        .find(|(key, _)| *key == refund_ata)
        .map(|(_, account)| account)
        .unwrap();
    let amount = u64::from_le_bytes(refund_ata_after.data[64..72].try_into().unwrap());
    assert_eq!(amount, REFUNDED_TOKENS);

    // Source ATA closed: no lamports, no data.
    let pda_ata_after = result
        .resulting_accounts
        .iter()
        .find(|(key, _)| *key == pda_ata)
        .map(|(_, account)| account)
        .unwrap();
    assert_eq!(pda_ata_after.lamports, 0);
    assert!(pda_ata_after.data.is_empty());
}

#[test]
fn refund_spl_token_2022_with_transfer_fee_happy_path_succeeds() {
    use mollusk_svm_programs_token_2022::{
        create_account_for_mint_with_extensions, create_account_for_token_account_with_extensions,
        required_account_extensions_for_mint, AccountState, Mint, MintExtension,
        StateWithExtensions, TokenAccount, TransferFeeConfig,
    };
    use solana_program_option::COption;
    use spl_token_2022_interface::extension::transfer_fee::TransferFee;

    let program_id = Pubkey::new_unique();
    let mut mollusk = Mollusk::new(&program_id, "intent_factory");
    mollusk_svm_programs_token::token2022::add_program(&mut mollusk);
    mollusk_svm_programs_token::associated_token::add_program(&mut mollusk);
    add_memo_program(&mut mollusk);

    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let token_program = mollusk_svm_programs_token::token2022::ID;
    let transfer_dest = Pubkey::new_unique();

    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &mint, &token_program);
    let refund_ata = derive_associated_token_address(&refund, &mint, &token_program);

    const REFUNDED_TOKENS: u64 = 10_000;
    const FEE_BPS: u16 = 100; // 1%
    const EXPECTED_FEE: u64 = 100; // 1% of 10_000

    let fee = TransferFee {
        epoch: 0.into(),
        maximum_fee: 5_000.into(),
        transfer_fee_basis_points: FEE_BPS.into(),
    };
    let fee_authority = Pubkey::new_unique();
    let mint_account = create_account_for_mint_with_extensions(
        Mint {
            mint_authority: COption::None,
            supply: REFUNDED_TOKENS,
            decimals: 6,
            is_initialized: true,
            freeze_authority: COption::None,
        },
        &[MintExtension::TransferFeeConfig(TransferFeeConfig {
            transfer_fee_config_authority: Some(fee_authority).try_into().unwrap(),
            withdraw_withheld_authority: Some(fee_authority).try_into().unwrap(),
            withheld_amount: 0.into(),
            older_transfer_fee: fee,
            newer_transfer_fee: fee,
        })],
    );
    let required_extensions = required_account_extensions_for_mint(&mint_account.data);
    let pda_ata_account = create_account_for_token_account_with_extensions(
        TokenAccount {
            mint,
            owner: pda,
            amount: REFUNDED_TOKENS,
            delegate: COption::None,
            state: AccountState::Initialized,
            is_native: COption::None,
            delegated_amount: 0,
            close_authority: COption::None,
        },
        &required_extensions,
    );

    let mut data = Vec::new();
    data.push(1);
    data.extend_from_slice(&REFUND_AMOUNT_IN.to_le_bytes());
    data.extend_from_slice(&REFUND_SALT);
    data.push(1);
    data.extend_from_slice(&transfer_dest.to_bytes());
    data.extend_from_slice(&0u64.to_le_bytes());

    let instruction = Instruction::new_with_bytes(
        program_id,
        &data,
        vec![
            AccountMeta::new(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(refund_ata, false),
            AccountMeta::new_readonly(mint, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new_readonly(pinocchio_associated_token_account::ID, false),
            AccountMeta::new_readonly(MEMO_PROGRAM_ID, false),
        ],
    );

    let mut executor_account = empty_account();
    executor_account.lamports = 10_000_000; // funds refund_ata creation
    let accounts = vec![
        (executor, executor_account),
        (pda, empty_account()),
        (refund, empty_account()),
        (
            token_program,
            mollusk_svm_programs_token::token2022::account(),
        ),
        (pda_ata, pda_ata_account),
        (refund_ata, solana_account::Account::default()),
        (mint, mint_account),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
        (
            pinocchio_associated_token_account::ID,
            mollusk_svm_programs_token::associated_token::account(),
        ),
        memo_keyed_account(),
    ];

    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_ok());

    // The refund_ata receives amount minus the withheld transfer fee.
    let refund_ata_after = result
        .resulting_accounts
        .iter()
        .find(|(key, _)| *key == refund_ata)
        .map(|(_, account)| account)
        .unwrap();
    let state = StateWithExtensions::<TokenAccount>::unpack(&refund_ata_after.data).unwrap();
    assert_eq!(state.base.amount, REFUNDED_TOKENS - EXPECTED_FEE);

    // Source ATA closed: no lamports, no data.
    let pda_ata_after = result
        .resulting_accounts
        .iter()
        .find(|(key, _)| *key == pda_ata)
        .map(|(_, account)| account)
        .unwrap();
    assert_eq!(pda_ata_after.lamports, 0);
    assert!(pda_ata_after.data.is_empty());
}

/// Builds the standard 1-destination refund payload used by the SPL-path tests.
fn refund_payload(transfer_dest: &Pubkey) -> Vec<u8> {
    let mut data = Vec::new();
    data.push(1);
    data.extend_from_slice(&REFUND_AMOUNT_IN.to_le_bytes());
    data.extend_from_slice(&REFUND_SALT);
    data.push(1);
    data.extend_from_slice(&transfer_dest.to_bytes());
    data.extend_from_slice(&0u64.to_le_bytes());
    data
}

#[test]
fn refund_rejects_source_ata_owned_by_wrong_wallet() {
    // Token account sits at the canonical ATA address but its `owner` field is
    // not the intent PDA -> InvalidSourceAta.
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let token_program = pinocchio_token::ID;
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &mint, &token_program);
    let wrong_wallet = Pubkey::new_unique();

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_payload(&transfer_dest),
        vec![
            AccountMeta::new_readonly(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
        ],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (token_program, empty_account()),
        (
            pda_ata,
            token_account(&wrong_wallet, &mint, 1, &token_program),
        ),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_rejects_non_canonical_source_ata() {
    // Valid token account owned by the PDA, but not at the canonical ATA
    // address for (pda, mint, token_program) -> InvalidSourceAta.
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let token_program = pinocchio_token::ID;
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let non_canonical_ata = Pubkey::new_unique();

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_payload(&transfer_dest),
        vec![
            AccountMeta::new_readonly(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(non_canonical_ata, false),
        ],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (token_program, empty_account()),
        (
            non_canonical_ata,
            token_account(&pda, &mint, 1, &token_program),
        ),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_rejects_source_ata_owner_program_mismatch() {
    // `from_program` claims classic SPL Token but the account is owned by the
    // Token-2022 program -> InvalidSourceAta (owner-program check).
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let token_program = pinocchio_token::ID;
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &mint, &token_program);

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_payload(&transfer_dest),
        vec![
            AccountMeta::new_readonly(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
        ],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (token_program, empty_account()),
        // Account data is a valid token account but owned by Token-2022.
        (
            pda_ata,
            token_account(&pda, &mint, 1, &pinocchio_token_2022::ID),
        ),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_rejects_mint_account_mismatch() {
    // Valid canonical source ATA for mint M, but the passed mint account is a
    // different mint M2 -> InvalidDestinationAta (mint check).
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let other_mint = Pubkey::new_unique();
    let token_program = pinocchio_token::ID;
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &mint, &token_program);
    let refund_ata = derive_associated_token_address(&refund, &mint, &token_program);

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_payload(&transfer_dest),
        vec![
            AccountMeta::new_readonly(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(refund_ata, false),
            AccountMeta::new_readonly(other_mint, false), // wrong mint account
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new_readonly(pinocchio_associated_token_account::ID, false),
            AccountMeta::new_readonly(MEMO_PROGRAM_ID, false),
        ],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (token_program, empty_account()),
        (pda_ata, token_account(&pda, &mint, 1, &token_program)),
        (refund_ata, empty_account()),
        (other_mint, mint_account(6, &token_program)),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
        (
            pinocchio_associated_token_account::ID,
            empty_account(),
        ),
        (MEMO_PROGRAM_ID, empty_account()),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_rejects_wrong_ata_program_account() {
    // The account supplied in the associated-token-program slot is not the ATA
    // program -> IncorrectProgramId, before any ATA-create CPI is attempted.
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let token_program = pinocchio_token::ID;
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &mint, &token_program);
    let refund_ata = derive_associated_token_address(&refund, &mint, &token_program);
    let wrong_ata_program = Pubkey::new_unique();

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_payload(&transfer_dest),
        vec![
            AccountMeta::new_readonly(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(refund_ata, false),
            AccountMeta::new_readonly(mint, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new_readonly(wrong_ata_program, false),
        ],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (token_program, empty_account()),
        (pda_ata, token_account(&pda, &mint, 1, &token_program)),
        (refund_ata, empty_account()),
        (mint, mint_account(6, &token_program)),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
        (wrong_ata_program, empty_account()),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_spl_into_existing_refund_ata_succeeds() {
    // The refund destination ATA already exists with a balance; CreateIdempotent
    // must no-op and the refunded amount must be added on top.
    let program_id = Pubkey::new_unique();
    let mut mollusk = Mollusk::new(&program_id, "intent_factory");
    mollusk_svm_programs_token::token::add_program(&mut mollusk);
    mollusk_svm_programs_token::associated_token::add_program(&mut mollusk);
    add_memo_program(&mut mollusk);

    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let token_program = mollusk_svm_programs_token::token::ID;
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &mint, &token_program);
    let refund_ata = derive_associated_token_address(&refund, &mint, &token_program);

    const REFUNDED_TOKENS: u64 = 7_000;
    const PRE_EXISTING_TOKENS: u64 = 50;

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_payload(&transfer_dest),
        vec![
            AccountMeta::new(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(refund_ata, false),
            AccountMeta::new_readonly(mint, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new_readonly(pinocchio_associated_token_account::ID, false),
            AccountMeta::new_readonly(MEMO_PROGRAM_ID, false),
        ],
    );

    let mut executor_account = empty_account();
    executor_account.lamports = 10_000_000;
    let accounts = vec![
        (executor, executor_account),
        (pda, empty_account()),
        (refund, empty_account()),
        (
            token_program,
            mollusk_svm_programs_token::token::account(),
        ),
        (
            pda_ata,
            token_account(&pda, &mint, REFUNDED_TOKENS, &token_program),
        ),
        (
            refund_ata,
            token_account(&refund, &mint, PRE_EXISTING_TOKENS, &token_program),
        ),
        (mint, mint_account(6, &token_program)),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
        (
            pinocchio_associated_token_account::ID,
            mollusk_svm_programs_token::associated_token::account(),
        ),
        memo_keyed_account(),
    ];

    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_ok());

    let refund_ata_after = result
        .resulting_accounts
        .iter()
        .find(|(key, _)| *key == refund_ata)
        .map(|(_, account)| account)
        .unwrap();
    let amount = u64::from_le_bytes(refund_ata_after.data[64..72].try_into().unwrap());
    assert_eq!(amount, PRE_EXISTING_TOKENS + REFUNDED_TOKENS);
}

#[test]
fn refund_spl_empty_vault_still_closes_source_ata() {
    // Nothing to transfer (source ATA amount 0): the transfer is skipped and
    // the source ATA is still closed, returning its rent to the executor.
    let program_id = Pubkey::new_unique();
    let mut mollusk = Mollusk::new(&program_id, "intent_factory");
    mollusk_svm_programs_token::token::add_program(&mut mollusk);
    mollusk_svm_programs_token::associated_token::add_program(&mut mollusk);
    add_memo_program(&mut mollusk);

    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let token_program = mollusk_svm_programs_token::token::ID;
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &mint, &token_program);
    let refund_ata = derive_associated_token_address(&refund, &mint, &token_program);

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_payload(&transfer_dest),
        vec![
            AccountMeta::new(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(refund_ata, false),
            AccountMeta::new_readonly(mint, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new_readonly(pinocchio_associated_token_account::ID, false),
            AccountMeta::new_readonly(MEMO_PROGRAM_ID, false),
        ],
    );

    let mut executor_account = empty_account();
    executor_account.lamports = 10_000_000;
    let executor_start = executor_account.lamports;
    let pda_ata_rent = token_account(&pda, &mint, 0, &token_program).lamports;
    let accounts = vec![
        (executor, executor_account),
        (pda, empty_account()),
        (refund, empty_account()),
        (
            token_program,
            mollusk_svm_programs_token::token::account(),
        ),
        (pda_ata, token_account(&pda, &mint, 0, &token_program)),
        (refund_ata, solana_account::Account::default()),
        (mint, mint_account(6, &token_program)),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
        (
            pinocchio_associated_token_account::ID,
            mollusk_svm_programs_token::associated_token::account(),
        ),
        memo_keyed_account(),
    ];

    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_ok());

    let account_of = |key: &Pubkey| {
        result
            .resulting_accounts
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, a)| a)
            .unwrap()
    };
    // Source ATA closed.
    assert_eq!(account_of(&pda_ata).lamports, 0);
    assert!(account_of(&pda_ata).data.is_empty());
    // Executor paid for refund_ata creation and got the source ATA rent back.
    let refund_ata_rent = account_of(&refund_ata).lamports;
    assert_eq!(
        account_of(&executor).lamports,
        executor_start - refund_ata_rent + pda_ata_rent
    );
}

#[test]
fn refund_token_2022_transfer_hook_mint_reverts() {
    // Pins the documented "mint-level risks" limitation: a Token-2022 mint
    // with a TransferHook extension cannot be refunded, because the program's
    // TransferChecked CPI does not (and cannot generically) forward the hook
    // program and its extra accounts. Funds in such a vault are stuck; this
    // test is executable documentation of that behavior. If a future change
    // makes this pass, the README known-limitations section must be updated.
    use mollusk_svm_programs_token_2022::{
        create_account_for_mint_with_extensions, create_account_for_token_account_with_extensions,
        required_account_extensions_for_mint, AccountState, Mint, MintExtension, TokenAccount,
        TransferHook,
    };
    use solana_program_option::COption;

    let program_id = Pubkey::new_unique();
    let mut mollusk = Mollusk::new(&program_id, "intent_factory");
    mollusk_svm_programs_token::token2022::add_program(&mut mollusk);
    mollusk_svm_programs_token::associated_token::add_program(&mut mollusk);
    add_memo_program(&mut mollusk);

    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let token_program = mollusk_svm_programs_token::token2022::ID;
    let transfer_dest = Pubkey::new_unique();
    let hook_program = Pubkey::new_unique();

    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &mint, &token_program);
    let refund_ata = derive_associated_token_address(&refund, &mint, &token_program);

    let mint_acc = create_account_for_mint_with_extensions(
        Mint {
            mint_authority: COption::None,
            supply: 10_000,
            decimals: 6,
            is_initialized: true,
            freeze_authority: COption::None,
        },
        &[MintExtension::TransferHook(TransferHook {
            authority: Some(hook_program).try_into().unwrap(),
            program_id: Some(hook_program).try_into().unwrap(),
        })],
    );
    let required_extensions = required_account_extensions_for_mint(&mint_acc.data);
    let pda_ata_account = create_account_for_token_account_with_extensions(
        TokenAccount {
            mint,
            owner: pda,
            amount: 10_000,
            delegate: COption::None,
            state: AccountState::Initialized,
            is_native: COption::None,
            delegated_amount: 0,
            close_authority: COption::None,
        },
        &required_extensions,
    );

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_payload(&transfer_dest),
        vec![
            AccountMeta::new(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(refund_ata, false),
            AccountMeta::new_readonly(mint, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new_readonly(pinocchio_associated_token_account::ID, false),
            AccountMeta::new_readonly(MEMO_PROGRAM_ID, false),
        ],
    );

    let mut executor_account = empty_account();
    executor_account.lamports = 10_000_000;
    let accounts = vec![
        (executor, executor_account),
        (pda, empty_account()),
        (refund, empty_account()),
        (
            token_program,
            mollusk_svm_programs_token::token2022::account(),
        ),
        (pda_ata, pda_ata_account),
        (refund_ata, solana_account::Account::default()),
        (mint, mint_acc),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
        (
            pinocchio_associated_token_account::ID,
            mollusk_svm_programs_token::associated_token::account(),
        ),
        memo_keyed_account(),
    ];

    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_rejects_trailing_instruction_bytes() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let mut data = refund_data(1);
    data.push(42);
    let instruction = Instruction::new_with_bytes(program_id, &data, vec![]);
    let result = mollusk.process_instruction(&instruction, &[]);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_rejects_invalid_destination_ata() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");

    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let token_program = pinocchio_token::ID;
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &mint, &token_program);
    let wrong_refund_ata = Pubkey::new_unique();

    let mut data = Vec::new();
    data.push(1);
    data.extend_from_slice(&REFUND_AMOUNT_IN.to_le_bytes());
    data.extend_from_slice(&REFUND_SALT);
    data.push(1);
    data.extend_from_slice(&transfer_dest.to_bytes());
    data.extend_from_slice(&0u64.to_le_bytes());

    let instruction = Instruction::new_with_bytes(
        program_id,
        &data,
        vec![
            AccountMeta::new_readonly(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(wrong_refund_ata, false),
            AccountMeta::new_readonly(mint, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new_readonly(pinocchio_associated_token_account::ID, false),
            AccountMeta::new_readonly(MEMO_PROGRAM_ID, false),
        ],
    );

    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (token_program, empty_account()),
        (pda_ata, token_account(&pda, &mint, 1, &token_program)),
        (wrong_refund_ata, empty_account()),
        (mint, empty_account()),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
        (
            pinocchio_associated_token_account::ID,
            empty_account(),
        ),
        (MEMO_PROGRAM_ID, empty_account()),
    ];

    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_spl_token_2022_memo_required_refund_ata_succeeds() {
    // Audit L-02 regression: the refund ATA pre-exists with the Token-2022
    // `MemoTransfer` extension requiring incoming memos. The program emits its
    // own Memo CPI immediately before `TransferChecked` (the extension only
    // accepts a memo that is the transfer's immediately preceding sibling at
    // the same invocation depth), so the refund must succeed.
    use mollusk_svm_programs_token_2022::{
        create_account_for_token_account_with_extensions, AccountState, MemoTransfer,
        TokenAccount, TokenAccountExtension,
    };
    use solana_program_option::COption;

    let program_id = Pubkey::new_unique();
    let mut mollusk = Mollusk::new(&program_id, "intent_factory");
    mollusk_svm_programs_token::token2022::add_program(&mut mollusk);
    mollusk_svm_programs_token::associated_token::add_program(&mut mollusk);
    add_memo_program(&mut mollusk);

    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let token_program = mollusk_svm_programs_token::token2022::ID;
    let transfer_dest = Pubkey::new_unique();

    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &mint, &token_program);
    let refund_ata = derive_associated_token_address(&refund, &mint, &token_program);

    const REFUNDED_TOKENS: u64 = 12_345;

    let refund_ata_account = create_account_for_token_account_with_extensions(
        TokenAccount {
            mint,
            owner: refund,
            amount: 0,
            delegate: COption::None,
            state: AccountState::Initialized,
            is_native: COption::None,
            delegated_amount: 0,
            close_authority: COption::None,
        },
        &[TokenAccountExtension::MemoTransfer(MemoTransfer {
            require_incoming_transfer_memos: true.into(),
        })],
    );

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_payload(&transfer_dest),
        vec![
            AccountMeta::new(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(refund_ata, false),
            AccountMeta::new_readonly(mint, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new_readonly(pinocchio_associated_token_account::ID, false),
            AccountMeta::new_readonly(MEMO_PROGRAM_ID, false),
        ],
    );

    let mut executor_account = empty_account();
    executor_account.lamports = 10_000_000;
    let accounts = vec![
        (executor, executor_account),
        (pda, empty_account()),
        (refund, empty_account()),
        (
            token_program,
            mollusk_svm_programs_token::token2022::account(),
        ),
        (
            pda_ata,
            token_account(&pda, &mint, REFUNDED_TOKENS, &token_program),
        ),
        (refund_ata, refund_ata_account),
        (mint, mint_account(6, &token_program)),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
        (
            pinocchio_associated_token_account::ID,
            mollusk_svm_programs_token::associated_token::account(),
        ),
        memo_keyed_account(),
    ];

    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_ok());

    // Full balance lands in the memo-required refund ATA (amount at 64..72).
    let refund_ata_after = result
        .resulting_accounts
        .iter()
        .find(|(key, _)| *key == refund_ata)
        .map(|(_, account)| account)
        .unwrap();
    let amount = u64::from_le_bytes(refund_ata_after.data[64..72].try_into().unwrap());
    assert_eq!(amount, REFUNDED_TOKENS);

    // Source ATA closed: no lamports, no data.
    let pda_ata_after = result
        .resulting_accounts
        .iter()
        .find(|(key, _)| *key == pda_ata)
        .map(|(_, account)| account)
        .unwrap();
    assert_eq!(pda_ata_after.lamports, 0);
    assert!(pda_ata_after.data.is_empty());
}

#[test]
fn refund_rejects_wrong_memo_program_account() {
    // The account supplied in the memo-program slot is not the memo program ->
    // IncorrectProgramId, before any CPI is attempted.
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let token_program = pinocchio_token::ID;
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &mint, &token_program);
    let refund_ata = derive_associated_token_address(&refund, &mint, &token_program);
    let wrong_memo_program = Pubkey::new_unique();

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_payload(&transfer_dest),
        vec![
            AccountMeta::new_readonly(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(refund_ata, false),
            AccountMeta::new_readonly(mint, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new_readonly(pinocchio_associated_token_account::ID, false),
            AccountMeta::new_readonly(wrong_memo_program, false),
        ],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (token_program, empty_account()),
        (pda_ata, token_account(&pda, &mint, 1, &token_program)),
        (refund_ata, empty_account()),
        (mint, mint_account(6, &token_program)),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
        (
            pinocchio_associated_token_account::ID,
            empty_account(),
        ),
        (wrong_memo_program, empty_account()),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}
