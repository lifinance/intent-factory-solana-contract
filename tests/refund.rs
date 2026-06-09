mod helpers;

use helpers::{
    derive_associated_token_address, derive_intent_pda, empty_account,
    executable_system_program_account, refund_data, token_account, REFUND_AMOUNT_IN, REFUND_SALT,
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
    ];

    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}
