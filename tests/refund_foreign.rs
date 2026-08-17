mod helpers;

use helpers::{
    add_memo_program, derive_associated_token_address, derive_intent_pda, empty_account,
    executable_system_program_account, memo_keyed_account, mint_account, refund_foreign_data,
    refund_foreign_payload, token_account, MEMO_PROGRAM_ID, REFUND_AMOUNT_IN, REFUND_SALT,
};
use mollusk_svm::Mollusk;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

/// Reads the SPL amount from a classic token-account's data (offset 64..72).
fn spl_amount(data: &[u8]) -> u64 {
    u64::from_le_bytes(data[64..72].try_into().unwrap())
}

// ------------------------------------------------------------------------------------------------
// Happy paths — SPL
// ------------------------------------------------------------------------------------------------

#[test]
fn refund_foreign_spl_refund_signs_succeeds() {
    // A foreign mint (M2) mis-sent to an SPL-bound (M1) intent's PDA is recovered
    // to the refund account, authorized by the refund account itself.
    let program_id = Pubkey::new_unique();
    let mut mollusk = Mollusk::new(&program_id, "intent_factory");
    mollusk_svm_programs_token::token::add_program(&mut mollusk);
    mollusk_svm_programs_token::associated_token::add_program(&mut mollusk);
    add_memo_program(&mut mollusk);

    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let bound_mint = Pubkey::new_unique(); // intent bound to M1
    let foreign_mint = Pubkey::new_unique(); // mis-sent M2
    let token_program = mollusk_svm_programs_token::token::ID;
    let transfer_dest = Pubkey::new_unique();

    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &bound_mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &foreign_mint, &token_program);
    let refund_ata = derive_associated_token_address(&refund, &foreign_mint, &token_program);

    const RECOVERED_TOKENS: u64 = 12_345;

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_foreign_payload(&bound_mint, &transfer_dest),
        vec![
            AccountMeta::new_readonly(executor, false),
            AccountMeta::new(pda, false),
            AccountMeta::new(refund, true), // refund signs + pays
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(refund_ata, false),
            AccountMeta::new_readonly(foreign_mint, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new_readonly(pinocchio_associated_token_account::ID, false),
            AccountMeta::new_readonly(MEMO_PROGRAM_ID, false),
        ],
    );

    let mut refund_account = empty_account();
    refund_account.lamports = 10_000_000; // funds refund_ata creation
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, refund_account),
        (token_program, mollusk_svm_programs_token::token::account()),
        (
            pda_ata,
            token_account(&pda, &foreign_mint, RECOVERED_TOKENS, &token_program),
        ),
        (refund_ata, solana_account::Account::default()),
        (foreign_mint, mint_account(6, &token_program)),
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
        .map(|(_, a)| a)
        .unwrap();
    assert_eq!(spl_amount(&refund_ata_after.data), RECOVERED_TOKENS);

    let pda_ata_after = result
        .resulting_accounts
        .iter()
        .find(|(key, _)| *key == pda_ata)
        .map(|(_, a)| a)
        .unwrap();
    assert_eq!(pda_ata_after.lamports, 0);
    assert!(pda_ata_after.data.is_empty());
}

#[test]
fn refund_foreign_spl_executor_signs_succeeds() {
    // Executor may also authorize. Crucially, funds still land at ATA(refund, M2),
    // never anywhere the executor controls — the hard-fixed destination.
    let program_id = Pubkey::new_unique();
    let mut mollusk = Mollusk::new(&program_id, "intent_factory");
    mollusk_svm_programs_token::token::add_program(&mut mollusk);
    mollusk_svm_programs_token::associated_token::add_program(&mut mollusk);
    add_memo_program(&mut mollusk);

    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let bound_mint = Pubkey::new_unique();
    let foreign_mint = Pubkey::new_unique();
    let token_program = mollusk_svm_programs_token::token::ID;
    let transfer_dest = Pubkey::new_unique();

    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &bound_mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &foreign_mint, &token_program);
    let refund_ata = derive_associated_token_address(&refund, &foreign_mint, &token_program);

    const RECOVERED_TOKENS: u64 = 9_000;

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_foreign_payload(&bound_mint, &transfer_dest),
        vec![
            AccountMeta::new(executor, true), // executor signs + pays
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(refund_ata, false),
            AccountMeta::new_readonly(foreign_mint, false),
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
        (token_program, mollusk_svm_programs_token::token::account()),
        (
            pda_ata,
            token_account(&pda, &foreign_mint, RECOVERED_TOKENS, &token_program),
        ),
        (refund_ata, solana_account::Account::default()),
        (foreign_mint, mint_account(6, &token_program)),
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
        .map(|(_, a)| a)
        .unwrap();
    assert_eq!(spl_amount(&refund_ata_after.data), RECOVERED_TOKENS);
}

#[test]
fn refund_foreign_m2_equals_bound_mint_succeeds() {
    // With M2 == the bound mint, refund_foreign behaves like refund's SPL path,
    // but authorized by refund (not only the executor).
    let program_id = Pubkey::new_unique();
    let mut mollusk = Mollusk::new(&program_id, "intent_factory");
    mollusk_svm_programs_token::token::add_program(&mut mollusk);
    mollusk_svm_programs_token::associated_token::add_program(&mut mollusk);
    add_memo_program(&mut mollusk);

    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let mint = Pubkey::new_unique(); // bound mint == recovered mint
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

    const RECOVERED_TOKENS: u64 = 4_242;

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_foreign_payload(&mint, &transfer_dest),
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
        (token_program, mollusk_svm_programs_token::token::account()),
        (
            pda_ata,
            token_account(&pda, &mint, RECOVERED_TOKENS, &token_program),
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

    let refund_ata_after = result
        .resulting_accounts
        .iter()
        .find(|(key, _)| *key == refund_ata)
        .map(|(_, a)| a)
        .unwrap();
    assert_eq!(spl_amount(&refund_ata_after.data), RECOVERED_TOKENS);
}

#[test]
fn refund_foreign_on_sol_bound_intent_succeeds() {
    // Headline case: an SPL mint mis-sent to a *SOL* intent's PDA (bound mint =
    // System) is recoverable — even though the plain SOL refund never touches it.
    let program_id = Pubkey::new_unique();
    let mut mollusk = Mollusk::new(&program_id, "intent_factory");
    mollusk_svm_programs_token::token::add_program(&mut mollusk);
    mollusk_svm_programs_token::associated_token::add_program(&mut mollusk);
    add_memo_program(&mut mollusk);

    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let bound_mint = solana_sdk_ids::system_program::ID; // SOL-bound intent
    let foreign_mint = Pubkey::new_unique();
    let token_program = mollusk_svm_programs_token::token::ID;
    let transfer_dest = Pubkey::new_unique();

    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &bound_mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &foreign_mint, &token_program);
    let refund_ata = derive_associated_token_address(&refund, &foreign_mint, &token_program);

    const RECOVERED_TOKENS: u64 = 777;

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_foreign_payload(&bound_mint, &transfer_dest),
        vec![
            AccountMeta::new_readonly(executor, false),
            AccountMeta::new(pda, false),
            AccountMeta::new(refund, true),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(refund_ata, false),
            AccountMeta::new_readonly(foreign_mint, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new_readonly(pinocchio_associated_token_account::ID, false),
            AccountMeta::new_readonly(MEMO_PROGRAM_ID, false),
        ],
    );

    let mut refund_account = empty_account();
    refund_account.lamports = 10_000_000;
    // 0-lamport PDA: it never held SOL, yet its seeds still authorize the CPI.
    let accounts = vec![
        (executor, empty_account()),
        (pda, solana_account::Account::default()),
        (refund, refund_account),
        (token_program, mollusk_svm_programs_token::token::account()),
        (
            pda_ata,
            token_account(&pda, &foreign_mint, RECOVERED_TOKENS, &token_program),
        ),
        (refund_ata, solana_account::Account::default()),
        (foreign_mint, mint_account(6, &token_program)),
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
        .map(|(_, a)| a)
        .unwrap();
    assert_eq!(spl_amount(&refund_ata_after.data), RECOVERED_TOKENS);
}

#[test]
fn refund_foreign_into_existing_refund_ata_succeeds() {
    // Pre-existing refund_ata: CreateIdempotent no-ops and the amount adds on top.
    let program_id = Pubkey::new_unique();
    let mut mollusk = Mollusk::new(&program_id, "intent_factory");
    mollusk_svm_programs_token::token::add_program(&mut mollusk);
    mollusk_svm_programs_token::associated_token::add_program(&mut mollusk);
    add_memo_program(&mut mollusk);

    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let bound_mint = Pubkey::new_unique();
    let foreign_mint = Pubkey::new_unique();
    let token_program = mollusk_svm_programs_token::token::ID;
    let transfer_dest = Pubkey::new_unique();

    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &bound_mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &foreign_mint, &token_program);
    let refund_ata = derive_associated_token_address(&refund, &foreign_mint, &token_program);

    const RECOVERED_TOKENS: u64 = 7_000;
    const PRE_EXISTING_TOKENS: u64 = 50;

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_foreign_payload(&bound_mint, &transfer_dest),
        vec![
            AccountMeta::new(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(refund_ata, false),
            AccountMeta::new_readonly(foreign_mint, false),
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
        (token_program, mollusk_svm_programs_token::token::account()),
        (
            pda_ata,
            token_account(&pda, &foreign_mint, RECOVERED_TOKENS, &token_program),
        ),
        (
            refund_ata,
            token_account(&refund, &foreign_mint, PRE_EXISTING_TOKENS, &token_program),
        ),
        (foreign_mint, mint_account(6, &token_program)),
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
        .map(|(_, a)| a)
        .unwrap();
    assert_eq!(
        spl_amount(&refund_ata_after.data),
        PRE_EXISTING_TOKENS + RECOVERED_TOKENS
    );
}

#[test]
fn refund_foreign_spl_empty_source_ata_still_closes() {
    // Source amount 0: transfer is skipped, source ATA is still closed and its
    // rent returned to the payer.
    let program_id = Pubkey::new_unique();
    let mut mollusk = Mollusk::new(&program_id, "intent_factory");
    mollusk_svm_programs_token::token::add_program(&mut mollusk);
    mollusk_svm_programs_token::associated_token::add_program(&mut mollusk);
    add_memo_program(&mut mollusk);

    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let bound_mint = Pubkey::new_unique();
    let foreign_mint = Pubkey::new_unique();
    let token_program = mollusk_svm_programs_token::token::ID;
    let transfer_dest = Pubkey::new_unique();

    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &bound_mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &foreign_mint, &token_program);
    let refund_ata = derive_associated_token_address(&refund, &foreign_mint, &token_program);

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_foreign_payload(&bound_mint, &transfer_dest),
        vec![
            AccountMeta::new(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(refund_ata, false),
            AccountMeta::new_readonly(foreign_mint, false),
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
        (token_program, mollusk_svm_programs_token::token::account()),
        (pda_ata, token_account(&pda, &foreign_mint, 0, &token_program)),
        (refund_ata, solana_account::Account::default()),
        (foreign_mint, mint_account(6, &token_program)),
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

    let pda_ata_after = result
        .resulting_accounts
        .iter()
        .find(|(key, _)| *key == pda_ata)
        .map(|(_, a)| a)
        .unwrap();
    assert_eq!(pda_ata_after.lamports, 0);
    assert!(pda_ata_after.data.is_empty());
}

#[test]
fn refund_foreign_both_sign_prefers_refund_as_payer() {
    // When both sign, refund is the payer/rent-recipient; executor is untouched.
    let program_id = Pubkey::new_unique();
    let mut mollusk = Mollusk::new(&program_id, "intent_factory");
    mollusk_svm_programs_token::token::add_program(&mut mollusk);
    mollusk_svm_programs_token::associated_token::add_program(&mut mollusk);
    add_memo_program(&mut mollusk);

    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let bound_mint = Pubkey::new_unique();
    let foreign_mint = Pubkey::new_unique();
    let token_program = mollusk_svm_programs_token::token::ID;
    let transfer_dest = Pubkey::new_unique();

    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &bound_mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &foreign_mint, &token_program);
    let refund_ata = derive_associated_token_address(&refund, &foreign_mint, &token_program);

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_foreign_payload(&bound_mint, &transfer_dest),
        vec![
            AccountMeta::new(executor, true), // both sign + writable
            AccountMeta::new(pda, false),
            AccountMeta::new(refund, true),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(refund_ata, false),
            AccountMeta::new_readonly(foreign_mint, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new_readonly(pinocchio_associated_token_account::ID, false),
            AccountMeta::new_readonly(MEMO_PROGRAM_ID, false),
        ],
    );

    let mut executor_account = empty_account();
    executor_account.lamports = 10_000_000;
    let executor_start = executor_account.lamports;
    let mut refund_account = empty_account();
    refund_account.lamports = 10_000_000;
    let accounts = vec![
        (executor, executor_account),
        (pda, empty_account()),
        (refund, refund_account),
        (token_program, mollusk_svm_programs_token::token::account()),
        (
            pda_ata,
            token_account(&pda, &foreign_mint, 1_000, &token_program),
        ),
        (refund_ata, solana_account::Account::default()),
        (foreign_mint, mint_account(6, &token_program)),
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

    // Executor paid nothing (refund is the preferred payer).
    let executor_after = result
        .resulting_accounts
        .iter()
        .find(|(key, _)| *key == executor)
        .map(|(_, a)| a)
        .unwrap();
    assert_eq!(executor_after.lamports, executor_start);
}

#[test]
fn refund_foreign_token_2022_transfer_fee_succeeds() {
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
    let bound_mint = Pubkey::new_unique();
    let foreign_mint = Pubkey::new_unique();
    let token_program = mollusk_svm_programs_token::token2022::ID;
    let transfer_dest = Pubkey::new_unique();

    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &bound_mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &foreign_mint, &token_program);
    let refund_ata = derive_associated_token_address(&refund, &foreign_mint, &token_program);

    const RECOVERED_TOKENS: u64 = 10_000;
    const FEE_BPS: u16 = 100; // 1%
    const EXPECTED_FEE: u64 = 100;

    let fee = TransferFee {
        epoch: 0.into(),
        maximum_fee: 5_000.into(),
        transfer_fee_basis_points: FEE_BPS.into(),
    };
    let fee_authority = Pubkey::new_unique();
    let mint_acc = create_account_for_mint_with_extensions(
        Mint {
            mint_authority: COption::None,
            supply: RECOVERED_TOKENS,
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
    let required_extensions = required_account_extensions_for_mint(&mint_acc.data);
    let pda_ata_account = create_account_for_token_account_with_extensions(
        TokenAccount {
            mint: foreign_mint,
            owner: pda,
            amount: RECOVERED_TOKENS,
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
        &refund_foreign_payload(&bound_mint, &transfer_dest),
        vec![
            AccountMeta::new(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(refund_ata, false),
            AccountMeta::new_readonly(foreign_mint, false),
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
        (token_program, mollusk_svm_programs_token::token2022::account()),
        (pda_ata, pda_ata_account),
        (refund_ata, solana_account::Account::default()),
        (foreign_mint, mint_acc),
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
        .map(|(_, a)| a)
        .unwrap();
    let state = StateWithExtensions::<TokenAccount>::unpack(&refund_ata_after.data).unwrap();
    assert_eq!(state.base.amount, RECOVERED_TOKENS - EXPECTED_FEE);
}

// ------------------------------------------------------------------------------------------------
// Happy paths — native SOL
// ------------------------------------------------------------------------------------------------

#[test]
fn refund_foreign_sol_refund_signs_succeeds() {
    // SOL-bound intent: refund sweeps the PDA lamports to itself.
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let bound_mint = solana_sdk_ids::system_program::ID;
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &bound_mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_foreign_payload(&bound_mint, &transfer_dest),
        vec![
            AccountMeta::new_readonly(executor, false),
            AccountMeta::new(pda, false),
            AccountMeta::new(refund, true),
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

    let pda_after = result
        .resulting_accounts
        .iter()
        .find(|(key, _)| *key == pda)
        .map(|(_, a)| a)
        .unwrap();
    assert_eq!(pda_after.lamports, 0);
}

#[test]
fn refund_foreign_sol_executor_signs_succeeds() {
    // Executor authorizes; the swept SOL still goes to refund, not to the executor.
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let bound_mint = solana_sdk_ids::system_program::ID;
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &bound_mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_foreign_payload(&bound_mint, &transfer_dest),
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

    // Swept SOL lands at refund (on top of its starting balance), never at the
    // signing executor.
    let refund_start = empty_account().lamports;
    let refund_after = result
        .resulting_accounts
        .iter()
        .find(|(key, _)| *key == refund)
        .map(|(_, a)| a)
        .unwrap();
    assert_eq!(refund_after.lamports, refund_start + 1_500_000);
}

#[test]
fn refund_foreign_sol_on_spl_bound_intent_succeeds() {
    // Stray SOL sitting on an *SPL*-bound intent's PDA (which plain refund's SPL
    // path never sweeps) is recoverable via the SOL branch.
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let bound_mint = Pubkey::new_unique(); // SPL-bound intent
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &bound_mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_foreign_payload(&bound_mint, &transfer_dest),
        vec![
            AccountMeta::new_readonly(executor, false),
            AccountMeta::new(pda, false),
            AccountMeta::new(refund, true),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
        ],
    );

    let mut pda_account = empty_account();
    pda_account.lamports = 2_000_000; // stray SOL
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

    let pda_after = result
        .resulting_accounts
        .iter()
        .find(|(key, _)| *key == pda)
        .map(|(_, a)| a)
        .unwrap();
    assert_eq!(pda_after.lamports, 0);
    let refund_start = empty_account().lamports;
    let refund_after = result
        .resulting_accounts
        .iter()
        .find(|(key, _)| *key == refund)
        .map(|(_, a)| a)
        .unwrap();
    assert_eq!(refund_after.lamports, refund_start + 2_000_000);
}

// ------------------------------------------------------------------------------------------------
// Rejections
// ------------------------------------------------------------------------------------------------

#[test]
fn refund_foreign_rejects_neither_signs() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let bound_mint = solana_sdk_ids::system_program::ID;
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &bound_mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_foreign_payload(&bound_mint, &transfer_dest),
        vec![
            AccountMeta::new_readonly(executor, false), // neither signs
            AccountMeta::new(pda, false),
            AccountMeta::new(refund, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
        ],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_foreign_rejects_transfer_nb_zero() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let instruction = Instruction::new_with_bytes(program_id, &refund_foreign_data(0), vec![]);
    let result = mollusk.process_instruction(&instruction, &[]);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_foreign_rejects_transfer_nb_too_large() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let instruction = Instruction::new_with_bytes(program_id, &refund_foreign_data(9), vec![]);
    let result = mollusk.process_instruction(&instruction, &[]);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_foreign_rejects_truncated_payload() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let mut data = refund_foreign_data(1);
    data.pop();
    let instruction = Instruction::new_with_bytes(program_id, &data, vec![]);
    let result = mollusk.process_instruction(&instruction, &[]);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_foreign_rejects_trailing_bytes() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let mut data = refund_foreign_data(1);
    data.push(42);
    let instruction = Instruction::new_with_bytes(program_id, &data, vec![]);
    let result = mollusk.process_instruction(&instruction, &[]);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_foreign_rejects_pda_mismatch() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let bound_mint = solana_sdk_ids::system_program::ID;
    let transfer_dest = Pubkey::new_unique();
    let wrong_pda = Pubkey::new_unique();

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_foreign_payload(&bound_mint, &transfer_dest),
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
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_foreign_rejects_wrong_bound_mint() {
    // Correct PDA account, but the `bound_mint` in the data differs from the one
    // the PDA was derived with -> the rebuilt hash mismatches -> InvalidPda.
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let bound_mint = Pubkey::new_unique();
    let wrong_bound_mint = Pubkey::new_unique();
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &bound_mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_foreign_payload(&wrong_bound_mint, &transfer_dest), // wrong mint in data
        vec![
            AccountMeta::new_readonly(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new(refund, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
        ],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_foreign_rejects_wrong_token_program() {
    // from_program is neither System nor a known token program -> WrongTokenProgram.
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let bound_mint = Pubkey::new_unique();
    let transfer_dest = Pubkey::new_unique();
    let wrong_program = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &bound_mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_foreign_payload(&bound_mint, &transfer_dest),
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
fn refund_foreign_rejects_source_ata_owned_by_wrong_wallet() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let bound_mint = Pubkey::new_unique();
    let foreign_mint = Pubkey::new_unique();
    let token_program = pinocchio_token::ID;
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &bound_mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &foreign_mint, &token_program);
    let wrong_wallet = Pubkey::new_unique();

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_foreign_payload(&bound_mint, &transfer_dest),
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
            token_account(&wrong_wallet, &foreign_mint, 1, &token_program),
        ),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_foreign_rejects_non_canonical_source_ata() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let bound_mint = Pubkey::new_unique();
    let foreign_mint = Pubkey::new_unique();
    let token_program = pinocchio_token::ID;
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &bound_mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let non_canonical_ata = Pubkey::new_unique();

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_foreign_payload(&bound_mint, &transfer_dest),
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
            token_account(&pda, &foreign_mint, 1, &token_program),
        ),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_foreign_rejects_mint_account_mismatch() {
    // Valid canonical source ATA for foreign_mint, but a different mint account is
    // passed in the mint slot -> InvalidDestinationAta.
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let bound_mint = Pubkey::new_unique();
    let foreign_mint = Pubkey::new_unique();
    let other_mint = Pubkey::new_unique();
    let token_program = pinocchio_token::ID;
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &bound_mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &foreign_mint, &token_program);
    let refund_ata = derive_associated_token_address(&refund, &foreign_mint, &token_program);

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_foreign_payload(&bound_mint, &transfer_dest),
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
        (
            pda_ata,
            token_account(&pda, &foreign_mint, 1, &token_program),
        ),
        (refund_ata, empty_account()),
        (other_mint, mint_account(6, &token_program)),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
        (pinocchio_associated_token_account::ID, empty_account()),
        (MEMO_PROGRAM_ID, empty_account()),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn refund_foreign_rejects_destination_spoof() {
    // Executor signs and supplies refund_ata = ATA(executor, M2) to try to divert
    // funds to itself. The destination pin rejects it (InvalidDestinationAta).
    let program_id = Pubkey::new_unique();
    let mut mollusk = Mollusk::new(&program_id, "intent_factory");
    mollusk_svm_programs_token::token::add_program(&mut mollusk);
    mollusk_svm_programs_token::associated_token::add_program(&mut mollusk);
    add_memo_program(&mut mollusk);

    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let bound_mint = Pubkey::new_unique();
    let foreign_mint = Pubkey::new_unique();
    let token_program = mollusk_svm_programs_token::token::ID;
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &bound_mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &foreign_mint, &token_program);
    let executor_ata = derive_associated_token_address(&executor, &foreign_mint, &token_program);

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_foreign_payload(&bound_mint, &transfer_dest),
        vec![
            AccountMeta::new(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(executor_ata, false), // spoofed destination
            AccountMeta::new_readonly(foreign_mint, false),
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
        (token_program, mollusk_svm_programs_token::token::account()),
        (
            pda_ata,
            token_account(&pda, &foreign_mint, 1_000, &token_program),
        ),
        (executor_ata, solana_account::Account::default()),
        (foreign_mint, mint_account(6, &token_program)),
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
fn refund_foreign_rejects_wrong_ata_program_account() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let bound_mint = Pubkey::new_unique();
    let foreign_mint = Pubkey::new_unique();
    let token_program = pinocchio_token::ID;
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &bound_mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &foreign_mint, &token_program);
    let refund_ata = derive_associated_token_address(&refund, &foreign_mint, &token_program);
    let wrong_ata_program = Pubkey::new_unique();

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_foreign_payload(&bound_mint, &transfer_dest),
        vec![
            AccountMeta::new(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(refund_ata, false),
            AccountMeta::new_readonly(foreign_mint, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new_readonly(wrong_ata_program, false),
        ],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (token_program, empty_account()),
        (
            pda_ata,
            token_account(&pda, &foreign_mint, 1, &token_program),
        ),
        (refund_ata, empty_account()),
        (foreign_mint, mint_account(6, &token_program)),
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
fn refund_foreign_rejects_payer_not_writable() {
    // The only signer (executor) is a readonly signer, so no writable payer is
    // available for the SPL path -> SignerNotWritable.
    let program_id = Pubkey::new_unique();
    let mut mollusk = Mollusk::new(&program_id, "intent_factory");
    mollusk_svm_programs_token::token::add_program(&mut mollusk);
    mollusk_svm_programs_token::associated_token::add_program(&mut mollusk);
    add_memo_program(&mut mollusk);

    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let bound_mint = Pubkey::new_unique();
    let foreign_mint = Pubkey::new_unique();
    let token_program = mollusk_svm_programs_token::token::ID;
    let transfer_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &bound_mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &foreign_mint, &token_program);
    let refund_ata = derive_associated_token_address(&refund, &foreign_mint, &token_program);

    let instruction = Instruction::new_with_bytes(
        program_id,
        &refund_foreign_payload(&bound_mint, &transfer_dest),
        vec![
            AccountMeta::new_readonly(executor, true), // readonly signer -> not a valid payer
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(refund_ata, false),
            AccountMeta::new_readonly(foreign_mint, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new_readonly(pinocchio_associated_token_account::ID, false),
            AccountMeta::new_readonly(MEMO_PROGRAM_ID, false),
        ],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (token_program, mollusk_svm_programs_token::token::account()),
        (
            pda_ata,
            token_account(&pda, &foreign_mint, 1_000, &token_program),
        ),
        (refund_ata, solana_account::Account::default()),
        (foreign_mint, mint_account(6, &token_program)),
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
fn refund_foreign_token_2022_transfer_hook_mint_reverts() {
    // A Token-2022 mint with a TransferHook cannot be recovered (the hook's extra
    // accounts are not forwarded), so the TransferChecked CPI reverts — same
    // documented limitation as refund.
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
    let bound_mint = Pubkey::new_unique();
    let foreign_mint = Pubkey::new_unique();
    let token_program = mollusk_svm_programs_token::token2022::ID;
    let transfer_dest = Pubkey::new_unique();
    let hook_program = Pubkey::new_unique();

    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &bound_mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &foreign_mint, &token_program);
    let refund_ata = derive_associated_token_address(&refund, &foreign_mint, &token_program);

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
            mint: foreign_mint,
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
        &refund_foreign_payload(&bound_mint, &transfer_dest),
        vec![
            AccountMeta::new(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(refund_ata, false),
            AccountMeta::new_readonly(foreign_mint, false),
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
        (token_program, mollusk_svm_programs_token::token2022::account()),
        (pda_ata, pda_ata_account),
        (refund_ata, solana_account::Account::default()),
        (foreign_mint, mint_acc),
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
fn refund_foreign_spl_token_2022_memo_required_refund_ata_succeeds() {
    // Audit L-02 regression (foreign-asset path): the refund ATA pre-exists
    // with the Token-2022 `MemoTransfer` extension requiring incoming memos.
    // The program emits its own Memo CPI immediately before `TransferChecked`,
    // so the recovery must succeed.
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
    let bound_mint = Pubkey::new_unique(); // intent bound to M1
    let foreign_mint = Pubkey::new_unique(); // mis-sent M2
    let token_program = mollusk_svm_programs_token::token2022::ID;
    let transfer_dest = Pubkey::new_unique();

    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &bound_mint,
        REFUND_AMOUNT_IN,
        &REFUND_SALT,
        &executor,
        &[transfer_dest],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &foreign_mint, &token_program);
    let refund_ata = derive_associated_token_address(&refund, &foreign_mint, &token_program);

    const RECOVERED_TOKENS: u64 = 12_345;

    let refund_ata_account = create_account_for_token_account_with_extensions(
        TokenAccount {
            mint: foreign_mint,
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
        &refund_foreign_payload(&bound_mint, &transfer_dest),
        vec![
            AccountMeta::new_readonly(executor, false),
            AccountMeta::new(pda, false),
            AccountMeta::new(refund, true), // refund signs + pays
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(refund_ata, false),
            AccountMeta::new_readonly(foreign_mint, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new_readonly(pinocchio_associated_token_account::ID, false),
            AccountMeta::new_readonly(MEMO_PROGRAM_ID, false),
        ],
    );

    let mut refund_account = empty_account();
    refund_account.lamports = 10_000_000;
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, refund_account),
        (
            token_program,
            mollusk_svm_programs_token::token2022::account(),
        ),
        (
            pda_ata,
            token_account(&pda, &foreign_mint, RECOVERED_TOKENS, &token_program),
        ),
        (refund_ata, refund_ata_account),
        (foreign_mint, mint_account(6, &token_program)),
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
        .map(|(_, a)| a)
        .unwrap();
    assert_eq!(spl_amount(&refund_ata_after.data), RECOVERED_TOKENS);

    let pda_ata_after = result
        .resulting_accounts
        .iter()
        .find(|(key, _)| *key == pda_ata)
        .map(|(_, a)| a)
        .unwrap();
    assert_eq!(pda_ata_after.lamports, 0);
    assert!(pda_ata_after.data.is_empty());
}
