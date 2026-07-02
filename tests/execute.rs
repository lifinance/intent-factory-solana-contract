mod helpers;

use helpers::{
    build_execute_instruction, cpi_block, derive_associated_token_address, derive_intent_pda,
    empty_account, executable_system_program_account, execute_data, execute_data_with_mins,
    mint_account, system_transfer_ix_data, token_account, EXECUTE_AMOUNT_IN, EXECUTE_SALT,
};
use mollusk_svm::Mollusk;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;
use solana_rent::Rent;

#[test]
fn intent_factory_execute_does_not_panic_on_malformed_input() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let pda = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let from_program = solana_sdk_ids::system_program::ID;

    let instruction = Instruction::new_with_bytes(
        program_id,
        &execute_data(1, &[cpi_block(1, &[], &[])]),
        vec![
            AccountMeta::new_readonly(Pubkey::new_unique(), false), // executor (not signer)
            AccountMeta::new(pda, false),
            AccountMeta::new(refund, false),
            AccountMeta::new_readonly(from_program, false),
        ],
    );
    let accounts = vec![
        (instruction.accounts[0].pubkey, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (from_program, empty_account()),
    ];

    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn reject_empty_instruction_data() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let instruction = Instruction::new_with_bytes(program_id, &[], vec![]);
    let result = mollusk.process_instruction(&instruction, &[]);
    assert!(result.program_result.is_err());
}

#[test]
fn reject_unknown_variant() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let instruction = Instruction::new_with_bytes(program_id, &[99], vec![]);
    let result = mollusk.process_instruction(&instruction, &[]);
    assert!(result.program_result.is_err());
}

#[test]
fn execute_requires_executor_signature() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let pda = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let from_program = solana_sdk_ids::system_program::ID;

    let instruction = Instruction::new_with_bytes(
        program_id,
        &execute_data(1, &[cpi_block(1, &[], &[])]),
        vec![
            AccountMeta::new_readonly(executor, false), // not signer
            AccountMeta::new(pda, false),
            AccountMeta::new(refund, false),
            AccountMeta::new_readonly(from_program, false),
        ],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (from_program, empty_account()),
    ];

    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn execute_rejects_transfer_nb_zero() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let instruction = Instruction::new_with_bytes(program_id, &execute_data(0, &[cpi_block(1, &[], &[])]), vec![]);
    let result = mollusk.process_instruction(&instruction, &[]);
    assert!(result.program_result.is_err());
}

#[test]
fn execute_rejects_cpi_count_zero() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let instruction = Instruction::new_with_bytes(program_id, &execute_data(1, &[]), vec![]);
    let result = mollusk.process_instruction(&instruction, &[]);
    assert!(result.program_result.is_err());
}

#[test]
fn execute_rejects_cpi_count_too_large() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let mut data = execute_data(1, &[cpi_block(1, &[], &[])]);
    let cpi_count_offset = 1 + 8 + 32 + 1 + 8;
    data[cpi_count_offset] = 17;
    let instruction = Instruction::new_with_bytes(program_id, &data, vec![]);
    let result = mollusk.process_instruction(&instruction, &[]);
    assert!(result.program_result.is_err());
}

#[test]
fn execute_rejects_transfer_count_too_large() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let instruction =
        Instruction::new_with_bytes(program_id, &execute_data(9, &[cpi_block(1, &[], &[])]), vec![]);
    let result = mollusk.process_instruction(&instruction, &[]);
    assert!(result.program_result.is_err());
}

#[test]
fn execute_rejects_cpi_to_self() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &solana_sdk_ids::system_program::ID,
        EXECUTE_AMOUNT_IN,
        &EXECUTE_SALT,
        &executor,
        &[destination],
        &[0],
    );
    let instruction = build_execute_instruction(
        program_id,
        executor,
        pda,
        refund,
        destination,
        vec![AccountMeta::new_readonly(program_id, false)],
        &[cpi_block(1, &[], &[])],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (solana_sdk_ids::system_program::ID, empty_account()),
        (destination, empty_account()),
        (program_id, empty_account()),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn execute_rejects_denied_cpi_program() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &solana_sdk_ids::system_program::ID,
        EXECUTE_AMOUNT_IN,
        &EXECUTE_SALT,
        &executor,
        &[destination],
        &[0],
    );
    let denied = solana_sdk_ids::bpf_loader::ID;
    let instruction = build_execute_instruction(
        program_id,
        executor,
        pda,
        refund,
        destination,
        vec![AccountMeta::new_readonly(denied, false)],
        &[cpi_block(1, &[], &[])],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (solana_sdk_ids::system_program::ID, empty_account()),
        (destination, empty_account()),
        (denied, empty_account()),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn execute_rejects_invalid_cpi_account_spec() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &solana_sdk_ids::system_program::ID,
        EXECUTE_AMOUNT_IN,
        &EXECUTE_SALT,
        &executor,
        &[destination],
        &[0],
    );
    let cpi_program = Pubkey::new_unique();
    let target = Pubkey::new_unique();
    let instruction = build_execute_instruction(
        program_id,
        executor,
        pda,
        refund,
        destination,
        vec![
            AccountMeta::new_readonly(cpi_program, false),
            AccountMeta::new_readonly(target, false),
        ],
        &[cpi_block(2, &[(2, 0b01)], &[])], // pos out of range
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (solana_sdk_ids::system_program::ID, empty_account()),
        (destination, empty_account()),
        (cpi_program, empty_account()),
        (target, empty_account()),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn execute_rejects_inner_signer_escalation() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &solana_sdk_ids::system_program::ID,
        EXECUTE_AMOUNT_IN,
        &EXECUTE_SALT,
        &executor,
        &[destination],
        &[0],
    );
    let cpi_program = Pubkey::new_unique();
    let target = Pubkey::new_unique();
    let instruction = build_execute_instruction(
        program_id,
        executor,
        pda,
        refund,
        destination,
        vec![
            AccountMeta::new_readonly(cpi_program, false),
            AccountMeta::new_readonly(target, false),
        ],
        &[cpi_block(2, &[(1, 0b10)], &[])],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (solana_sdk_ids::system_program::ID, empty_account()),
        (destination, empty_account()),
        (cpi_program, empty_account()),
        (target, empty_account()),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn execute_rejects_writable_escalation() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &solana_sdk_ids::system_program::ID,
        EXECUTE_AMOUNT_IN,
        &EXECUTE_SALT,
        &executor,
        &[destination],
        &[0],
    );
    let cpi_program = Pubkey::new_unique();
    let target = Pubkey::new_unique();
    let instruction = build_execute_instruction(
        program_id,
        executor,
        pda,
        refund,
        destination,
        vec![
            AccountMeta::new_readonly(cpi_program, false),
            AccountMeta::new_readonly(target, false), // outer readonly
        ],
        &[cpi_block(2, &[(1, 0b01)], &[])], // escalate writable
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (solana_sdk_ids::system_program::ID, empty_account()),
        (destination, empty_account()),
        (cpi_program, empty_account()),
        (target, empty_account()),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn execute_sol_multi_leg_multi_cpi_happy_path_succeeds() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let destination_a = Pubkey::new_unique();
    let destination_b = Pubkey::new_unique();

    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &solana_sdk_ids::system_program::ID,
        EXECUTE_AMOUNT_IN,
        &EXECUTE_SALT,
        &executor,
        &[destination_a, destination_b],
        &[0, 0],
    );

    // Fund the PDA with `rent_min` and split it across both legs so it is fully
    // drained to 0 by the time the post-CPI check runs (mirrors the native-SOL
    // input flow where the whole PDA balance is consumed by the swap CPIs).
    let rent_min = Rent::default().minimum_balance(0);
    let leg_a_amount = rent_min / 2;
    let leg_b_amount = rent_min - leg_a_amount;
    let cpi_ix_data_a = system_transfer_ix_data(leg_a_amount);
    let cpi_ix_data_b = system_transfer_ix_data(leg_b_amount);
    let data = execute_data_with_mins(
        &[0, 0],
        &[
            cpi_block(3, &[(1, 0b11)], &cpi_ix_data_a),
            cpi_block(3, &[(1, 0b11)], &cpi_ix_data_b),
        ],
    );
    let instruction = Instruction::new_with_bytes(
        program_id,
        &data,
        vec![
            AccountMeta::new(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new(destination_a, false),
            AccountMeta::new(destination_b, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new(pda, false),
            AccountMeta::new(destination_a, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new(pda, false),
            AccountMeta::new(destination_b, false),
        ],
    );

    let mut pda_account = empty_account();
    pda_account.lamports = rent_min;

    let accounts = vec![
        (executor, empty_account()),
        (pda, pda_account),
        (refund, empty_account()),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
        (destination_a, empty_account()),
        (destination_b, empty_account()),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_ok());
}

#[test]
fn execute_sol_output_sweep_credits_recipient() {
    // Native-SOL output (single System-owned destination): the swap CPIs leave the
    // positive-slippage surplus on the PDA (modelled here as the whole `rent_min`, with
    // the swap leg transferring 0). Step 6b must sweep that residual to the recipient so
    // it meets its min and the PDA drains to 0. Pre-sweep this would have tripped both
    // `MinAmountNotMet` (delta 0 < min) and the drain check.
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let rent_min = Rent::default().minimum_balance(0);
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &solana_sdk_ids::system_program::ID,
        EXECUTE_AMOUNT_IN,
        &EXECUTE_SALT,
        &executor,
        &[destination],
        &[rent_min],
    );
    let cpi_ix_data = system_transfer_ix_data(0);
    let instruction = Instruction::new_with_bytes(
        program_id,
        &execute_data_with_mins(&[rent_min], &[cpi_block(3, &[(1, 0b11)], &cpi_ix_data)]),
        vec![
            AccountMeta::new_readonly(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new(destination, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new(pda, false),
            AccountMeta::new(destination, false),
        ],
    );
    let mut pda_account = empty_account();
    pda_account.lamports = rent_min;
    let destination_start = empty_account().lamports;
    let accounts = vec![
        (executor, empty_account()),
        (pda, pda_account),
        (refund, empty_account()),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
        (destination, empty_account()),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_ok());

    let lamports_of = |key: &Pubkey| {
        result
            .resulting_accounts
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, a)| a.lamports)
            .expect("account present in result")
    };
    // PDA fully drained; recipient credited the entire residual via the sweep.
    assert_eq!(lamports_of(&pda), 0);
    assert_eq!(lamports_of(&destination), destination_start + rent_min);
}

#[test]
fn execute_sol_output_sweep_targets_largest_inflow_destination() {
    // Multiple System-owned destinations (e.g. swap output + a native fee): the sweep must
    // credit the surplus to the destination that *received the most this tx*, not the one
    // with the largest absolute balance. The fee wallet starts rich but gets a small inflow,
    // while the swap recipient starts at the default but gets a larger inflow; the residual
    // must land on the swap recipient.
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let fee_dest = Pubkey::new_unique();
    let swap_dest = Pubkey::new_unique();
    let rent_min = Rent::default().minimum_balance(0);
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &solana_sdk_ids::system_program::ID,
        EXECUTE_AMOUNT_IN,
        &EXECUTE_SALT,
        &executor,
        &[fee_dest, swap_dest],
        &[0, 0],
    );

    let fee_inflow: u64 = 100_000;
    let swap_inflow: u64 = 300_000;
    let residual = rent_min - fee_inflow - swap_inflow;
    let data = execute_data_with_mins(
        &[0, 0],
        &[
            cpi_block(3, &[(1, 0b11)], &system_transfer_ix_data(fee_inflow)),
            cpi_block(3, &[(1, 0b11)], &system_transfer_ix_data(swap_inflow)),
        ],
    );
    let instruction = Instruction::new_with_bytes(
        program_id,
        &data,
        vec![
            AccountMeta::new_readonly(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new(fee_dest, false),
            AccountMeta::new(swap_dest, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new(pda, false),
            AccountMeta::new(fee_dest, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new(pda, false),
            AccountMeta::new(swap_dest, false),
        ],
    );

    let mut pda_account = empty_account();
    pda_account.lamports = rent_min;
    // Fee wallet starts rich; swap recipient starts at the default. By absolute balance the
    // fee wallet is larger, so a correct sweep must key off inflow, not balance.
    let fee_start: u64 = 10_000_000;
    let mut fee_account = empty_account();
    fee_account.lamports = fee_start;
    let swap_start = empty_account().lamports;
    let accounts = vec![
        (executor, empty_account()),
        (pda, pda_account),
        (refund, empty_account()),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
        (fee_dest, fee_account),
        (swap_dest, empty_account()),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_ok());

    let lamports_of = |key: &Pubkey| {
        result
            .resulting_accounts
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, a)| a.lamports)
            .expect("account present in result")
    };
    // PDA drained; fee dest got only its inflow; swap dest (largest inflow) got inflow + surplus.
    assert_eq!(lamports_of(&pda), 0);
    assert_eq!(lamports_of(&fee_dest), fee_start + fee_inflow);
    assert_eq!(lamports_of(&swap_dest), swap_start + swap_inflow + residual);
}

#[test]
fn execute_sol_replay_after_success_fails() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &solana_sdk_ids::system_program::ID,
        EXECUTE_AMOUNT_IN,
        &EXECUTE_SALT,
        &executor,
        &[destination],
        &[0],
    );

    // Fund the PDA with `rent_min` and transfer the whole balance out in the
    // single leg so the PDA is drained to 0 (native-SOL input flow).
    let rent_min = Rent::default().minimum_balance(0);
    let cpi_ix_data = system_transfer_ix_data(rent_min);
    let instruction = Instruction::new_with_bytes(
        program_id,
        &execute_data_with_mins(&[0], &[cpi_block(3, &[(1, 0b11)], &cpi_ix_data)]),
        vec![
            AccountMeta::new(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new(destination, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new(pda, false),
            AccountMeta::new(destination, false),
        ],
    );

    let mut pda_account = empty_account();
    pda_account.lamports = rent_min;
    let accounts = vec![
        (executor, empty_account()),
        (pda, pda_account),
        (refund, empty_account()),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
        (destination, empty_account()),
    ];
    let first = mollusk.process_instruction(&instruction, &accounts);
    assert!(first.program_result.is_ok());
    let second = mollusk.process_instruction(&instruction, &first.resulting_accounts);
    assert!(second.program_result.is_err());
}

#[test]
fn execute_rejects_min_amount_not_met() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let rent_min = Rent::default().minimum_balance(0);
    // Native-SOL output: the step-6b sweep credits the System-owned destination with the
    // PDA's entire residual (here `rent_min`), so a transfer min set just above the full
    // PDA balance can never be met. This exercises `MinAmountNotMet` rather than the drain
    // check (which the sweep clears by draining the PDA to 0).
    let transfer_min = rent_min + 1;
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &solana_sdk_ids::system_program::ID,
        EXECUTE_AMOUNT_IN,
        &EXECUTE_SALT,
        &executor,
        &[destination],
        &[transfer_min],
    );
    let cpi_ix_data = system_transfer_ix_data(0);
    let instruction = Instruction::new_with_bytes(
        program_id,
        &execute_data_with_mins(&[transfer_min], &[cpi_block(3, &[(1, 0b11)], &cpi_ix_data)]),
        vec![
            AccountMeta::new_readonly(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new(destination, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new(pda, false),
            AccountMeta::new(destination, false),
        ],
    );
    let mut pda_account = empty_account();
    pda_account.lamports = rent_min;
    let accounts = vec![
        (executor, empty_account()),
        (pda, pda_account),
        (refund, empty_account()),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
        (destination, empty_account()),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn execute_rejects_sol_source_pda_not_drained() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    // SPL output (token-account destination): the step-6b native-SOL sweep only targets
    // System-owned destinations, so it is skipped here. With the PDA still holding lamports
    // the swap CPIs did not consume, the strict drain check must fire (`SolSourcePdaNotDrained`).
    let token_program = pinocchio_token::ID;
    let mint = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &solana_sdk_ids::system_program::ID,
        EXECUTE_AMOUNT_IN,
        &EXECUTE_SALT,
        &executor,
        &[destination],
        &[0],
    );
    let cpi_ix_data = system_transfer_ix_data(0);
    let instruction = Instruction::new_with_bytes(
        program_id,
        &execute_data_with_mins(&[0], &[cpi_block(3, &[(1, 0b11)], &cpi_ix_data)]),
        vec![
            AccountMeta::new_readonly(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new(destination, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new(pda, false),
            AccountMeta::new(destination, false),
        ],
    );
    let rent_min = Rent::default().minimum_balance(0);
    let mut pda_account = empty_account();
    pda_account.lamports = rent_min + 1;
    let accounts = vec![
        (executor, empty_account()),
        (pda, pda_account),
        (refund, empty_account()),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
        (destination, token_account(&refund, &mint, 0, &token_program)),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn execute_spl_destination_ata_created_during_route_ignores_lamport_prefund() {
    // Unit-mixing griefing guard: the destination ATA does not exist at snapshot
    // time and its address is prefunded with lamports (griefing dust). The route
    // creates the ATA and transfers exactly `min` tokens. The pre-balance was
    // measured in lamports and the post-balance in token units, so without
    // treating pre as 0 the delta would be `min - dust` and the execute would
    // fail `MinAmountNotMet` despite the intent being fully satisfied.
    let program_id = Pubkey::new_unique();
    let mut mollusk = Mollusk::new(&program_id, "intent_factory");
    mollusk_svm_programs_token::token::add_program(&mut mollusk);
    mollusk_svm_programs_token::associated_token::add_program(&mut mollusk);

    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let user_wallet = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let token_program = mollusk_svm_programs_token::token::ID;

    const TOKENS: u64 = 1_000_000;
    const GRIEFING_DUST_LAMPORTS: u64 = 5_000;

    let dest_ata = derive_associated_token_address(&user_wallet, &mint, &token_program);
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &mint,
        EXECUTE_AMOUNT_IN,
        &EXECUTE_SALT,
        &executor,
        &[dest_ata],
        &[TOKENS],
    );
    let pda_ata = derive_associated_token_address(&pda, &mint, &token_program);

    // CPI 1: ATA CreateIdempotent for dest_ata (funded by executor).
    // Slice: [ata_program, funding, ata, wallet, mint, system, token]
    let create_idempotent_data = [1u8];
    // CPI 2: classic SPL Transfer of all tokens, authority = pda (signer override).
    // Slice: [token_program, source, destination, authority]
    let mut transfer_data = Vec::with_capacity(9);
    transfer_data.push(3u8); // Transfer discriminator
    transfer_data.extend_from_slice(&TOKENS.to_le_bytes());

    let data = execute_data_with_mins(
        &[TOKENS],
        &[
            cpi_block(7, &[(1, 0b11)], &create_idempotent_data), // executor: writable+signer
            cpi_block(4, &[(3, 0b10)], &transfer_data),          // pda: signer
        ],
    );

    let instruction = Instruction::new_with_bytes(
        program_id,
        &data,
        vec![
            // header
            AccountMeta::new(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            // transfer-check destination
            AccountMeta::new(dest_ata, false),
            // CPI 1 slice
            AccountMeta::new_readonly(pinocchio_associated_token_account::ID, false),
            AccountMeta::new(executor, true),
            AccountMeta::new(dest_ata, false),
            AccountMeta::new_readonly(user_wallet, false),
            AccountMeta::new_readonly(mint, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new_readonly(token_program, false),
            // CPI 2 slice
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(dest_ata, false),
            AccountMeta::new(pda, false),
        ],
    );

    let mut executor_account = empty_account();
    executor_account.lamports = 10_000_000; // funds dest_ata creation
    // Griefing dust: dest_ata address exists as a System account with lamports.
    let mut dest_ata_account = solana_account::Account::default();
    dest_ata_account.lamports = GRIEFING_DUST_LAMPORTS;
    // SPL source flow: the PDA itself holds no lamports (the vault is the ATA).
    let pda_account = solana_account::Account::default();

    let accounts = vec![
        (executor, executor_account),
        (pda, pda_account),
        (refund, empty_account()),
        (
            token_program,
            mollusk_svm_programs_token::token::account(),
        ),
        (pda_ata, token_account(&pda, &mint, TOKENS, &token_program)),
        (dest_ata, dest_ata_account),
        (
            pinocchio_associated_token_account::ID,
            mollusk_svm_programs_token::associated_token::account(),
        ),
        (user_wallet, empty_account()),
        (mint, mint_account(6, &token_program)),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
    ];

    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_ok());

    // Destination received the full min amount despite the lamport prefund.
    let dest_after = result
        .resulting_accounts
        .iter()
        .find(|(key, _)| *key == dest_ata)
        .map(|(_, account)| account)
        .unwrap();
    let amount = u64::from_le_bytes(dest_after.data[64..72].try_into().unwrap());
    assert_eq!(amount, TOKENS);

    // Source ATA drained and closed to the executor.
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
fn execute_rejects_wrong_token_program() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let pda = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let wrong_program = Pubkey::new_unique();
    let destination = Pubkey::new_unique();

    let instruction = Instruction::new_with_bytes(
        program_id,
        &execute_data(1, &[cpi_block(1, &[], &[])]),
        vec![
            AccountMeta::new_readonly(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(wrong_program, false),
            AccountMeta::new(destination, false),
        ],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (wrong_program, empty_account()),
        (destination, empty_account()),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn execute_spl_token_2022_with_transfer_fee_happy_path_succeeds() {
    // Token-2022 source vault with a transfer-fee mint: the route drains the
    // source via TransferChecked (fee withheld on the destination), the
    // net-of-fee delta satisfies the min, and the extension-carrying source
    // ATA is closed to the executor.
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

    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let user_wallet = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let token_program = mollusk_svm_programs_token::token2022::ID;

    const TOKENS: u64 = 10_000;
    const EXPECTED_FEE: u64 = 100; // 100 bps of 10_000
    const MIN_OUT: u64 = TOKENS - EXPECTED_FEE;
    const DECIMALS: u8 = 6;

    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &mint,
        EXECUTE_AMOUNT_IN,
        &EXECUTE_SALT,
        &executor,
        &[destination],
        &[MIN_OUT],
    );
    let pda_ata = derive_associated_token_address(&pda, &mint, &token_program);

    let fee = TransferFee {
        epoch: 0.into(),
        maximum_fee: 5_000.into(),
        transfer_fee_basis_points: 100u16.into(),
    };
    let fee_authority = Pubkey::new_unique();
    let mint_acc = create_account_for_mint_with_extensions(
        Mint {
            mint_authority: COption::None,
            supply: TOKENS,
            decimals: DECIMALS,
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
    let token_2022_account = |owner: Pubkey, amount: u64| {
        create_account_for_token_account_with_extensions(
            TokenAccount {
                mint,
                owner,
                amount,
                delegate: COption::None,
                state: AccountState::Initialized,
                is_native: COption::None,
                delegated_amount: 0,
                close_authority: COption::None,
            },
            &required_extensions,
        )
    };

    // Single CPI: Token-2022 TransferChecked pda_ata -> destination, pda signs.
    // Slice: [token_program, source, mint, destination, authority]
    let mut transfer_checked_data = Vec::with_capacity(10);
    transfer_checked_data.push(12u8); // TransferChecked discriminator
    transfer_checked_data.extend_from_slice(&TOKENS.to_le_bytes());
    transfer_checked_data.push(DECIMALS);

    let data = execute_data_with_mins(
        &[MIN_OUT],
        &[cpi_block(5, &[(4, 0b10)], &transfer_checked_data)],
    );

    let instruction = Instruction::new_with_bytes(
        program_id,
        &data,
        vec![
            // header
            AccountMeta::new(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            // transfer-check destination
            AccountMeta::new(destination, false),
            // CPI slice
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new_readonly(mint, false),
            AccountMeta::new(destination, false),
            AccountMeta::new(pda, false),
        ],
    );

    let accounts = vec![
        (executor, empty_account()),
        (pda, solana_account::Account::default()),
        (refund, empty_account()),
        (
            token_program,
            mollusk_svm_programs_token::token2022::account(),
        ),
        (pda_ata, token_2022_account(pda, TOKENS)),
        (destination, token_2022_account(user_wallet, 0)),
        (mint, mint_acc),
    ];

    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_ok());

    // Destination received net-of-fee, satisfying the min.
    let dest_after = result
        .resulting_accounts
        .iter()
        .find(|(key, _)| *key == destination)
        .map(|(_, account)| account)
        .unwrap();
    let state = StateWithExtensions::<TokenAccount>::unpack(&dest_after.data).unwrap();
    assert_eq!(state.base.amount, MIN_OUT);

    // Source ATA drained and closed.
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
fn execute_destination_aliased_to_executor_accounted_correctly() {
    // Account-aliasing check. Note that destination == pda (or pda_ata) is not
    // constructible: the PDA is derived from the destination list, so listing
    // it as its own destination would require a SHA-256 fixed point. The
    // aliasing that IS constructible is a destination equal to another header
    // account, e.g. the executor. Verify the delta accounting stays exact when
    // the executor is itself the paid destination.
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let rent_min = Rent::default().minimum_balance(0);
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &solana_sdk_ids::system_program::ID,
        EXECUTE_AMOUNT_IN,
        &EXECUTE_SALT,
        &executor,
        &[executor],
        &[rent_min],
    );
    // Route: transfer the whole vault to the executor (pda signs).
    let cpi_ix_data = system_transfer_ix_data(rent_min);
    let instruction = Instruction::new_with_bytes(
        program_id,
        &execute_data_with_mins(&[rent_min], &[cpi_block(3, &[(1, 0b11)], &cpi_ix_data)]),
        vec![
            AccountMeta::new(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new(executor, true), // destination == executor
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new(pda, false),
            AccountMeta::new(executor, true),
        ],
    );
    let mut pda_account = empty_account();
    pda_account.lamports = rent_min;
    let executor_start = empty_account().lamports;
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

    let account_of = |key: &Pubkey| {
        result
            .resulting_accounts
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, a)| a.lamports)
            .unwrap()
    };
    assert_eq!(account_of(&pda), 0);
    assert_eq!(account_of(&executor), executor_start + rent_min);
}

#[test]
fn execute_mixed_sol_and_spl_destinations_succeeds() {
    // One token-account destination and one System-wallet destination in the
    // same execute, both with nonzero mins: each delta must be measured in its
    // own unit (tokens vs lamports).
    let program_id = Pubkey::new_unique();
    let mut mollusk = Mollusk::new(&program_id, "intent_factory");
    mollusk_svm_programs_token::token::add_program(&mut mollusk);

    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let user_wallet = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let token_program = mollusk_svm_programs_token::token::ID;
    let sol_dest = Pubkey::new_unique();

    const TOKENS: u64 = 42_000;
    const LAMPORTS_OUT: u64 = 100_000;

    let token_dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &mint,
        EXECUTE_AMOUNT_IN,
        &EXECUTE_SALT,
        &executor,
        &[token_dest, sol_dest],
        &[TOKENS, LAMPORTS_OUT],
    );
    let pda_ata = derive_associated_token_address(&pda, &mint, &token_program);

    // CPI 1: classic SPL Transfer pda_ata -> token_dest, pda signs.
    let mut transfer_data = Vec::with_capacity(9);
    transfer_data.push(3u8);
    transfer_data.extend_from_slice(&TOKENS.to_le_bytes());
    // CPI 2: System transfer executor -> sol_dest.
    let sol_transfer_data = system_transfer_ix_data(LAMPORTS_OUT);

    let data = execute_data_with_mins(
        &[TOKENS, LAMPORTS_OUT],
        &[
            cpi_block(4, &[(3, 0b10)], &transfer_data), // pda: signer
            cpi_block(3, &[(1, 0b11)], &sol_transfer_data), // executor: writable+signer
        ],
    );

    let instruction = Instruction::new_with_bytes(
        program_id,
        &data,
        vec![
            // header
            AccountMeta::new(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            // transfer-check destinations
            AccountMeta::new(token_dest, false),
            AccountMeta::new(sol_dest, false),
            // CPI 1 slice
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(token_dest, false),
            AccountMeta::new(pda, false),
            // CPI 2 slice
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new(executor, true),
            AccountMeta::new(sol_dest, false),
        ],
    );

    let sol_dest_start = empty_account().lamports;
    let accounts = vec![
        (executor, empty_account()),
        (pda, solana_account::Account::default()),
        (refund, empty_account()),
        (
            token_program,
            mollusk_svm_programs_token::token::account(),
        ),
        (pda_ata, token_account(&pda, &mint, TOKENS, &token_program)),
        (token_dest, token_account(&user_wallet, &mint, 0, &token_program)),
        (sol_dest, empty_account()),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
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
    let token_amount =
        u64::from_le_bytes(account_of(&token_dest).data[64..72].try_into().unwrap());
    assert_eq!(token_amount, TOKENS);
    assert_eq!(account_of(&sol_dest).lamports, sol_dest_start + LAMPORTS_OUT);
    // Source ATA drained and closed.
    assert_eq!(account_of(&pda_ata).lamports, 0);
    assert!(account_of(&pda_ata).data.is_empty());
}

#[test]
fn execute_spl_source_with_lamport_dust_on_pda_reverts() {
    // Pins the documented dust-griefing limitation: for an SPL-source intent,
    // a third party can send lamports to the (System-owned) intent PDA address
    // before execution. The route fully satisfies the intent, but with only
    // token-account destinations the residual-SOL sweep has nowhere to go, so
    // the strict drain check fires (`SolSourcePdaNotDrained`) and the execute
    // reverts. This is executable documentation: if a future change makes this
    // pass, the README known-limitations section must be updated.
    let program_id = Pubkey::new_unique();
    let mut mollusk = Mollusk::new(&program_id, "intent_factory");
    mollusk_svm_programs_token::token::add_program(&mut mollusk);

    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let user_wallet = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let token_program = mollusk_svm_programs_token::token::ID;

    const TOKENS: u64 = 10_000;
    const THIRD_PARTY_DUST_LAMPORTS: u64 = 1;

    let dest = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &mint,
        EXECUTE_AMOUNT_IN,
        &EXECUTE_SALT,
        &executor,
        &[dest],
        &[TOKENS],
    );
    let pda_ata = derive_associated_token_address(&pda, &mint, &token_program);

    // Single CPI: classic SPL Transfer of the full vault, pda signs.
    let mut transfer_data = Vec::with_capacity(9);
    transfer_data.push(3u8);
    transfer_data.extend_from_slice(&TOKENS.to_le_bytes());

    let instruction = Instruction::new_with_bytes(
        program_id,
        &execute_data_with_mins(&[TOKENS], &[cpi_block(4, &[(3, 0b10)], &transfer_data)]),
        vec![
            AccountMeta::new(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(dest, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new(dest, false),
            AccountMeta::new(pda, false),
        ],
    );

    // The PDA itself carries third-party dust (it should hold 0 lamports for
    // an SPL-source intent).
    let mut pda_account = solana_account::Account::default();
    pda_account.lamports = THIRD_PARTY_DUST_LAMPORTS;

    let accounts = vec![
        (executor, empty_account()),
        (pda, pda_account),
        (refund, empty_account()),
        (
            token_program,
            mollusk_svm_programs_token::token::account(),
        ),
        (pda_ata, token_account(&pda, &mint, TOKENS, &token_program)),
        (dest, token_account(&user_wallet, &mint, 0, &token_program)),
    ];

    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn execute_rejects_cpi_inner_data_len_past_end() {
    // CPI wire-format edge case: the block declares an inner-data length that
    // points past the end of the instruction data.
    //
    // This is the only wire-format corruption case we test, deliberately. The
    // parser has other malformed shapes (acc_count > 128, override_count > 32,
    // blob truncated mid-block, duplicate override positions), but they all
    // funnel through the same bounds-checked `rest.get(..)` reads exercised
    // here, so their marginal value is low — and SVM transaction-size and
    // account-lock limits make most of them unconstructible in a real
    // transaction anyway.
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &solana_sdk_ids::system_program::ID,
        EXECUTE_AMOUNT_IN,
        &EXECUTE_SALT,
        &executor,
        &[destination],
        &[0],
    );
    let cpi_program = Pubkey::new_unique();
    // Manually built block: acc_count=1, override_count=0, inner_data_len=100
    // but zero bytes of inner data follow.
    let mut malformed_block = Vec::new();
    malformed_block.push(1u8);
    malformed_block.push(0u8);
    malformed_block.extend_from_slice(&100u16.to_le_bytes());
    let instruction = build_execute_instruction(
        program_id,
        executor,
        pda,
        refund,
        destination,
        vec![AccountMeta::new_readonly(cpi_program, false)],
        &[malformed_block],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (solana_sdk_ids::system_program::ID, empty_account()),
        (destination, empty_account()),
        (cpi_program, empty_account()),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn execute_rejects_duplicate_transfer_destinations() {
    // Duplicate destinations share one pre/post snapshot, so their mins would be
    // non-additive (max instead of sum); the program must reject them upfront.
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &solana_sdk_ids::system_program::ID,
        EXECUTE_AMOUNT_IN,
        &EXECUTE_SALT,
        &executor,
        &[destination, destination],
        &[0, 0],
    );
    let cpi_program = Pubkey::new_unique();
    let instruction = Instruction::new_with_bytes(
        program_id,
        &execute_data_with_mins(&[0, 0], &[cpi_block(1, &[], &[])]),
        vec![
            AccountMeta::new_readonly(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new(destination, false),
            AccountMeta::new(destination, false),
            AccountMeta::new_readonly(cpi_program, false),
        ],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (solana_sdk_ids::system_program::ID, empty_account()),
        (destination, empty_account()),
        (cpi_program, empty_account()),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn execute_rejects_denied_loader_v4_cpi_program() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &solana_sdk_ids::system_program::ID,
        EXECUTE_AMOUNT_IN,
        &EXECUTE_SALT,
        &executor,
        &[destination],
        &[0],
    );
    let denied = solana_sdk_ids::loader_v4::ID;
    let instruction = build_execute_instruction(
        program_id,
        executor,
        pda,
        refund,
        destination,
        vec![AccountMeta::new_readonly(denied, false)],
        &[cpi_block(1, &[], &[])],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (refund, empty_account()),
        (solana_sdk_ids::system_program::ID, empty_account()),
        (destination, empty_account()),
        (denied, empty_account()),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

#[test]
fn execute_rejects_trailing_instruction_bytes() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let mut data = execute_data(1, &[cpi_block(1, &[], &[])]);
    data.push(255);
    let instruction = Instruction::new_with_bytes(program_id, &data, vec![]);
    let result = mollusk.process_instruction(&instruction, &[]);
    assert!(result.program_result.is_err());
}

#[test]
fn execute_rejects_from_ata_not_empty() {
    let program_id = Pubkey::new_unique();
    let mollusk = Mollusk::new(&program_id, "intent_factory");
    let executor = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let token_program = pinocchio_token::ID;
    let pda = derive_intent_pda(
        &program_id,
        &refund,
        &mint,
        EXECUTE_AMOUNT_IN,
        &EXECUTE_SALT,
        &executor,
        &[destination],
        &[0],
    );
    let pda_ata = derive_associated_token_address(&pda, &mint, &token_program);
    let cpi_ix_data = system_transfer_ix_data(0);
    let instruction = Instruction::new_with_bytes(
        program_id,
        &execute_data_with_mins(&[0], &[cpi_block(3, &[(1, 0b11)], &cpi_ix_data)]),
        vec![
            AccountMeta::new_readonly(executor, true),
            AccountMeta::new(pda, false),
            AccountMeta::new_readonly(refund, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new_readonly(pda_ata, false),
            AccountMeta::new(destination, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
            AccountMeta::new(pda, false),
            AccountMeta::new(destination, false),
        ],
    );
    let rent_min = Rent::default().minimum_balance(0);
    let mut pda_account = empty_account();
    pda_account.lamports = rent_min;
    let accounts = vec![
        (executor, empty_account()),
        (pda, pda_account),
        (refund, empty_account()),
        (token_program, empty_account()),
        (pda_ata, token_account(&pda, &mint, 1, &token_program)),
        (destination, empty_account()),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
    ];
    let result = mollusk.process_instruction(&instruction, &accounts);
    assert!(result.program_result.is_err());
}

