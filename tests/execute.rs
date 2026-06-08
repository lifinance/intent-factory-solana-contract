mod helpers;

use helpers::{
    build_execute_instruction, cpi_block, derive_associated_token_address, derive_intent_pda,
    empty_account, executable_system_program_account, execute_data, execute_data_with_mins,
    system_transfer_ix_data, token_account, EXECUTE_AMOUNT_IN, EXECUTE_SALT,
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
    let funder = Pubkey::new_unique();
    let from_program = solana_sdk_ids::system_program::ID;

    let instruction = Instruction::new_with_bytes(
        program_id,
        &execute_data(1, &[cpi_block(1, &[], &[])]),
        vec![
            AccountMeta::new_readonly(Pubkey::new_unique(), false), // executor (not signer)
            AccountMeta::new(pda, false),
            AccountMeta::new(funder, false),
            AccountMeta::new_readonly(from_program, false),
        ],
    );
    let accounts = vec![
        (instruction.accounts[0].pubkey, empty_account()),
        (pda, empty_account()),
        (funder, empty_account()),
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
    let funder = Pubkey::new_unique();
    let from_program = solana_sdk_ids::system_program::ID;

    let instruction = Instruction::new_with_bytes(
        program_id,
        &execute_data(1, &[cpi_block(1, &[], &[])]),
        vec![
            AccountMeta::new_readonly(executor, false), // not signer
            AccountMeta::new(pda, false),
            AccountMeta::new(funder, false),
            AccountMeta::new_readonly(from_program, false),
        ],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (funder, empty_account()),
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
    let funder = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &funder,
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
        funder,
        destination,
        vec![AccountMeta::new_readonly(program_id, false)],
        &[cpi_block(1, &[], &[])],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (funder, empty_account()),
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
    let funder = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &funder,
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
        funder,
        destination,
        vec![AccountMeta::new_readonly(denied, false)],
        &[cpi_block(1, &[], &[])],
    );
    let accounts = vec![
        (executor, empty_account()),
        (pda, empty_account()),
        (funder, empty_account()),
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
    let funder = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &funder,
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
        funder,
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
        (funder, empty_account()),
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
    let funder = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &funder,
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
        funder,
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
        (funder, empty_account()),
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
    let funder = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &funder,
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
        funder,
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
        (funder, empty_account()),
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
    let funder = Pubkey::new_unique();
    let destination_a = Pubkey::new_unique();
    let destination_b = Pubkey::new_unique();

    let pda = derive_intent_pda(
        &program_id,
        &funder,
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
            AccountMeta::new_readonly(funder, false),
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
        (funder, empty_account()),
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
    let funder = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let rent_min = Rent::default().minimum_balance(0);
    let pda = derive_intent_pda(
        &program_id,
        &funder,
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
            AccountMeta::new_readonly(funder, false),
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
        (funder, empty_account()),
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
    let funder = Pubkey::new_unique();
    let fee_dest = Pubkey::new_unique();
    let swap_dest = Pubkey::new_unique();
    let rent_min = Rent::default().minimum_balance(0);
    let pda = derive_intent_pda(
        &program_id,
        &funder,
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
            AccountMeta::new_readonly(funder, false),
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
        (funder, empty_account()),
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
    let funder = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &funder,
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
            AccountMeta::new_readonly(funder, false),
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
        (funder, empty_account()),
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
    let funder = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let rent_min = Rent::default().minimum_balance(0);
    // Native-SOL output: the step-6b sweep credits the System-owned destination with the
    // PDA's entire residual (here `rent_min`), so a transfer min set just above the full
    // PDA balance can never be met. This exercises `MinAmountNotMet` rather than the drain
    // check (which the sweep clears by draining the PDA to 0).
    let transfer_min = rent_min + 1;
    let pda = derive_intent_pda(
        &program_id,
        &funder,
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
            AccountMeta::new_readonly(funder, false),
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
        (funder, empty_account()),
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
    let funder = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    // SPL output (token-account destination): the step-6b native-SOL sweep only targets
    // System-owned destinations, so it is skipped here. With the PDA still holding lamports
    // the swap CPIs did not consume, the strict drain check must fire (`SolSourcePdaNotDrained`).
    let token_program = pinocchio_token::ID;
    let mint = Pubkey::new_unique();
    let pda = derive_intent_pda(
        &program_id,
        &funder,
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
            AccountMeta::new_readonly(funder, false),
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
        (funder, empty_account()),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
        (destination, token_account(&funder, &mint, 0, &token_program)),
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
    let funder = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let token_program = pinocchio_token::ID;
    let pda = derive_intent_pda(
        &program_id,
        &funder,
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
            AccountMeta::new_readonly(funder, false),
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
        (funder, empty_account()),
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

