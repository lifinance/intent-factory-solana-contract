//! `refund_foreign_bridge` (variant 4) — v2 asset recovery.
//!
//! The happy paths are ported case-for-case from `tests/refund_foreign.rs`, since
//! blocks 2, 3 and 5 of the instruction are that instruction's verbatim. What is
//! new, and what most of this file is about, is the commitment: the delivery
//! terms arrive on the wire here rather than being recovered from a carrier, and
//! the only thing standing between a wrong set of terms and someone else's vault
//! is the address derivation. `funds_are_untouched_when_the_terms_are_wrong` is
//! the test that argument rests on.

mod helpers;

use helpers::*;
use intent_factory::bridge::commitment::Terms;
use intent_factory::errors::IntentSolverError;
use mollusk_svm::result::types::TransactionProgramResult;
use mollusk_svm::result::Check;
use mollusk_svm::Mollusk;
use mollusk_svm_programs_token_2022::{
    MemoTransfer, TokenAccountExtension, TransferFeeAmount, TransferHookAccount,
};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_program_error::ProgramError;
use solana_pubkey::Pubkey;

const AMOUNT_IN: u64 = 20_000_000;
/// The reference amounts the captured route's rates are minted from.
const REFERENCE_INPUT: u64 = 19_950_000;
const REFERENCE_OUTPUT: u128 = 19_932_910;
const NONCE: u64 = 42;
const RECOVERED: u64 = 1_234_567;
const DECIMALS: u8 = 6;

/// Who signs the recovery.
#[derive(Clone, Copy, PartialEq)]
enum Signer {
    Funder,
    Executor,
    Both,
    Neither,
}

/// A v2 recovery, with the knobs the refusal cases turn.
///
/// `committed_*` fields build the address; `wire_*` fields override only what
/// goes on the wire. When they differ the caller is claiming an intent the funds
/// do not belong to — which is the whole point of the core-property group.
struct Recovery {
    program_id: Pubkey,
    executor: Pubkey,
    funder: Pubkey,
    /// The mint the intent is bound to (System program id for a SOL intent).
    bound_mint: Pubkey,
    /// The mint actually sitting on the PDA. Equal to `bound_mint` for the
    /// superset case, different for a genuine foreign recovery.
    recovered_mint: Pubkey,
    token_program: Pubkey,
    sol_path: bool,
    committed_terms: Terms,
    wire_terms: Option<Terms>,
    flags: u8,
    wire_flags: Option<u8>,
    nonce: u64,
    wire_nonce: Option<u64>,
    min_in_rate: u64,
    wire_min_in_rate: Option<u64>,
    min_out_rate: u128,
    wire_min_out_rate: Option<u128>,
    wire_bound_mint: Option<Pubkey>,
    signer: Signer,
    executor_writable: bool,
    /// Pre-create the funder's ATA instead of letting the instruction create it.
    funder_ata_exists: bool,
    /// Tokens on the PDA's source ATA.
    recovered_amount: u64,
    data_tail: Vec<u8>,
    /// Replaces the recovered mint's account, e.g. with a Token-2022 mint carrying extensions.
    mint_override: Option<Account>,
    /// Replaces the PDA's source ATA account.
    vault_override: Option<Account>,
    /// Replaces the funder's ATA account, e.g. with an existing one carrying extensions.
    funder_ata_override: Option<Account>,
}

impl Recovery {
    fn spl() -> Self {
        let token_program = mollusk_svm_programs_token::token::ID;
        let bound_mint = Pubkey::new_unique();
        let (min_in_rate, min_out_rate) =
            commitment_rates(AMOUNT_IN, REFERENCE_INPUT, REFERENCE_OUTPUT);
        Self {
            program_id: Pubkey::new_unique(),
            executor: Pubkey::new_unique(),
            funder: Pubkey::new_unique(),
            bound_mint,
            recovered_mint: Pubkey::new_unique(),
            token_program,
            sol_path: false,
            committed_terms: refund_bridge_terms(),
            wire_terms: None,
            flags: 0,
            wire_flags: None,
            nonce: NONCE,
            wire_nonce: None,
            min_in_rate,
            wire_min_in_rate: None,
            min_out_rate,
            wire_min_out_rate: None,
            wire_bound_mint: None,
            signer: Signer::Funder,
            executor_writable: true,
            funder_ata_exists: false,
            recovered_amount: RECOVERED,
            data_tail: Vec::new(),
            mint_override: None,
            vault_override: None,
            funder_ata_override: None,
        }
    }

    /// The same recovery from a Token-2022 vault.
    fn token_2022() -> Self {
        Self {
            token_program: mollusk_svm_programs_token::token2022::ID,
            ..Self::spl()
        }
    }

    /// A SOL-bound intent whose PDA holds stray lamports.
    fn sol() -> Self {
        Self {
            bound_mint: solana_sdk_ids::system_program::ID,
            recovered_mint: solana_sdk_ids::system_program::ID,
            sol_path: true,
            ..Self::spl()
        }
    }

    /// The vault address — always from the committed values.
    fn pda(&self) -> Pubkey {
        derive_intent_pda_v2(
            &self.program_id,
            &self.funder,
            &self.bound_mint,
            &self.executor,
            &self.committed_terms,
            if self.flags & 1 != 0 {
                None
            } else {
                Some(self.nonce)
            },
            self.min_in_rate,
            self.min_out_rate,
        )
    }

    fn data(&self) -> Vec<u8> {
        let mut data = refund_foreign_bridge_payload(
            self.wire_flags.unwrap_or(self.flags),
            self.wire_nonce.unwrap_or(self.nonce),
            self.wire_min_in_rate.unwrap_or(self.min_in_rate),
            self.wire_min_out_rate.unwrap_or(self.min_out_rate),
            &self.wire_bound_mint.unwrap_or(self.bound_mint),
            &self.wire_terms.unwrap_or(self.committed_terms),
        );
        data.extend_from_slice(&self.data_tail);
        data
    }

    fn signs(&self) -> (bool, bool) {
        match self.signer {
            Signer::Funder => (false, true),
            Signer::Executor => (true, false),
            Signer::Both => (true, true),
            Signer::Neither => (false, false),
        }
    }

    fn build(&self) -> (Mollusk, Instruction, Vec<(Pubkey, Account)>, Pubkey, Pubkey) {
        let pda = self.pda();
        let (executor_signs, funder_signs) = self.signs();
        let mut mollusk = Mollusk::new(&self.program_id, "intent_factory");

        if self.sol_path {
            let ix = build_refund_foreign_bridge_sol_instruction(
                self.program_id,
                self.executor,
                pda,
                self.funder,
                executor_signs,
                funder_signs,
                self.data(),
            );
            let accounts = vec![
                (self.executor, empty_account()),
                (
                    pda,
                    Account::new(1_500_000, 0, &solana_sdk_ids::system_program::ID),
                ),
                (self.funder, empty_account()),
                (
                    solana_sdk_ids::system_program::ID,
                    executable_system_program_account(),
                ),
            ];
            return (mollusk, ix, accounts, pda, pda);
        }

        // A Token-2022 vault runs against the real Token-2022 program; any other
        // `token_program` (including the wrong-program refusal) keeps SPL Token loaded.
        let token_2022 = self.token_program == mollusk_svm_programs_token::token2022::ID;
        if token_2022 {
            mollusk_svm_programs_token::token2022::add_program(&mut mollusk);
        } else {
            mollusk_svm_programs_token::token::add_program(&mut mollusk);
        }
        mollusk_svm_programs_token::associated_token::add_program(&mut mollusk);
        add_memo_program(&mut mollusk);

        let pda_ata =
            derive_associated_token_address(&pda, &self.recovered_mint, &self.token_program);
        let funder_ata = derive_associated_token_address(
            &self.funder,
            &self.recovered_mint,
            &self.token_program,
        );

        let ix = build_refund_foreign_bridge_spl_instruction(
            self.program_id,
            self.executor,
            pda,
            self.funder,
            self.token_program,
            pda_ata,
            funder_ata,
            self.recovered_mint,
            executor_signs,
            funder_signs,
            self.executor_writable,
            self.data(),
        );

        let accounts = vec![
            (
                self.executor,
                Account::new(10_000_000, 0, &solana_sdk_ids::system_program::ID),
            ),
            (pda, Account::default()),
            (
                self.funder,
                Account::new(10_000_000, 0, &solana_sdk_ids::system_program::ID),
            ),
            if token_2022 {
                mollusk_svm_programs_token::token2022::keyed_account()
            } else {
                mollusk_svm_programs_token::token::keyed_account()
            },
            (
                pda_ata,
                self.vault_override.clone().unwrap_or_else(|| {
                    token_account(
                        &pda,
                        &self.recovered_mint,
                        self.recovered_amount,
                        &self.token_program,
                    )
                }),
            ),
            (
                funder_ata,
                self.funder_ata_override.clone().unwrap_or_else(|| {
                    if self.funder_ata_exists {
                        token_account(&self.funder, &self.recovered_mint, 0, &self.token_program)
                    } else {
                        Account::default()
                    }
                }),
            ),
            (
                self.recovered_mint,
                self.mint_override
                    .clone()
                    .unwrap_or_else(|| mint_account(DECIMALS, &self.token_program)),
            ),
            (
                solana_sdk_ids::system_program::ID,
                executable_system_program_account(),
            ),
            mollusk_svm_programs_token::associated_token::keyed_account(),
            memo_keyed_account(),
        ];

        (mollusk, ix, accounts, pda_ata, funder_ata)
    }

    fn expect_ok(&self) -> mollusk_svm::result::InstructionResult {
        let (mollusk, ix, accounts, _, _) = self.build();
        mollusk.process_and_validate_instruction(&ix, &accounts, &[Check::success()])
    }

    fn expect_err(&self, error: IntentSolverError) {
        let (mollusk, ix, accounts, _, _) = self.build();
        mollusk.process_and_validate_instruction(
            &ix,
            &accounts,
            &[Check::err(ProgramError::Custom(error as u32))],
        );
    }

    fn expect_program_err(&self, error: ProgramError) {
        let (mollusk, ix, accounts, _, _) = self.build();
        mollusk.process_and_validate_instruction(&ix, &accounts, &[Check::err(error)]);
    }
}

fn token_amount(data: &[u8]) -> u64 {
    u64::from_le_bytes(data[64..72].try_into().unwrap())
}

fn account_of<'a>(result: &'a mollusk_svm::result::InstructionResult, key: &Pubkey) -> &'a Account {
    result
        .resulting_accounts
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, a)| a)
        .expect("account in result")
}

// ---------------------------------------------------------------------------
// The core property: the terms are proven by derivation, not by comparison
// ---------------------------------------------------------------------------

/// The test the whole "terms on the wire are safe here" argument rests on.
///
/// Present terms the vault was not minted with. The instruction must not merely
/// fail — it must leave every balance exactly as it found it, and must not create
/// the destination ATA, because a partial effect on a mis-addressed recovery is
/// the failure mode that would make caller-supplied terms unsafe.
#[test]
fn funds_are_untouched_when_the_terms_are_wrong() {
    let mut recovery = Recovery::spl();
    recovery.wire_terms = Some(Terms {
        recipient: evm_word([0xEE; 20]),
        ..recovery.committed_terms
    });

    let (mollusk, ix, accounts, pda_ata, funder_ata) = recovery.build();
    let before = accounts.clone();
    let result = mollusk.process_and_validate_instruction(
        &ix,
        &accounts,
        &[Check::err(ProgramError::Custom(
            IntentSolverError::InvalidPda as u32,
        ))],
    );

    let source_before = before.iter().find(|(k, _)| *k == pda_ata).unwrap();
    assert_eq!(
        token_amount(&account_of(&result, &pda_ata).data),
        token_amount(&source_before.1.data),
        "source balance moved on a mis-addressed recovery"
    );
    assert!(
        account_of(&result, &funder_ata).data.is_empty(),
        "destination ATA was created on a mis-addressed recovery"
    );
}

/// Same property on the SOL path: the sweep must not have run.
#[test]
fn sol_lamports_are_untouched_when_the_terms_are_wrong() {
    let mut recovery = Recovery::sol();
    recovery.wire_terms = Some(Terms {
        dest_chain_id: 42161,
        ..recovery.committed_terms
    });

    let (mollusk, ix, accounts, pda, _) = recovery.build();
    let before = accounts.iter().find(|(k, _)| *k == pda).unwrap().1.lamports;
    let result = mollusk.process_and_validate_instruction(
        &ix,
        &accounts,
        &[Check::err(ProgramError::Custom(
            IntentSolverError::InvalidPda as u32,
        ))],
    );
    assert_eq!(account_of(&result, &pda).lamports, before);
}

#[test]
fn a_different_recipient_derives_a_different_address() {
    let mut recovery = Recovery::spl();
    recovery.wire_terms = Some(Terms {
        recipient: evm_word([0xEE; 20]),
        ..recovery.committed_terms
    });
    recovery.expect_err(IntentSolverError::InvalidPda);
}

#[test]
fn a_different_destination_chain_derives_a_different_address() {
    let mut recovery = Recovery::spl();
    recovery.wire_terms = Some(Terms {
        dest_chain_id: 42161,
        ..recovery.committed_terms
    });
    recovery.expect_err(IntentSolverError::InvalidPda);
}

#[test]
fn a_different_destination_token_derives_a_different_address() {
    let mut recovery = Recovery::spl();
    recovery.wire_terms = Some(Terms {
        dest_token: evm_word([0xAB; 20]),
        ..recovery.committed_terms
    });
    recovery.expect_err(IntentSolverError::InvalidPda);
}

#[test]
fn a_different_nonce_derives_a_different_address() {
    let mut recovery = Recovery::spl();
    recovery.wire_nonce = Some(NONCE + 1);
    recovery.expect_err(IntentSolverError::InvalidPda);
}

#[test]
fn flipping_the_perpetual_flag_derives_a_different_address() {
    let mut recovery = Recovery::spl();
    recovery.wire_flags = Some(1);
    recovery.wire_nonce = Some(0);
    recovery.expect_err(IntentSolverError::InvalidPda);
}

/// `min_in_rate` is a pure hash input on this path — never enforced, always
/// bound: there is no delivery here to measure it against.
#[test]
fn a_different_min_in_rate_derives_a_different_address() {
    let mut recovery = Recovery::spl();
    recovery.wire_min_in_rate = Some(recovery.min_in_rate + 1);
    recovery.expect_err(IntentSolverError::InvalidPda);
}

/// And `min_out_rate`, for the same reason: the refund path measures no delivery.
#[test]
fn a_different_min_out_rate_derives_a_different_address() {
    let mut recovery = Recovery::spl();
    recovery.wire_min_out_rate = Some(recovery.min_out_rate + 1);
    recovery.expect_err(IntentSolverError::InvalidPda);
}

#[test]
fn a_different_bound_mint_derives_a_different_address() {
    let mut recovery = Recovery::spl();
    recovery.wire_bound_mint = Some(Pubkey::new_unique());
    recovery.expect_err(IntentSolverError::InvalidPda);
}

// ---------------------------------------------------------------------------
// Cross-version isolation
// ---------------------------------------------------------------------------

/// A v1 vault is unreachable by variant 4 — the domains are separate, so the v2
/// commitment cannot address it however the payload is filled in.
#[test]
fn a_v1_intent_is_not_reachable_by_variant_4() {
    let recovery = Recovery::spl();
    let v1_pda = derive_intent_pda(
        &recovery.program_id,
        &recovery.funder,
        &recovery.bound_mint,
        AMOUNT_IN,
        &REFUND_SALT,
        &recovery.executor,
        &[Pubkey::new_unique()],
        &[0],
    );

    let mollusk = Mollusk::new(&recovery.program_id, "intent_factory");
    let ix = build_refund_foreign_bridge_sol_instruction(
        recovery.program_id,
        recovery.executor,
        v1_pda,
        recovery.funder,
        false,
        true,
        recovery.data(),
    );
    let accounts = vec![
        (recovery.executor, empty_account()),
        (
            v1_pda,
            Account::new(1_500_000, 0, &solana_sdk_ids::system_program::ID),
        ),
        (recovery.funder, empty_account()),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
    ];
    mollusk.process_and_validate_instruction(
        &ix,
        &accounts,
        &[Check::err(ProgramError::Custom(
            IntentSolverError::InvalidPda as u32,
        ))],
    );
}

/// And the converse: variant 2 cannot reach a v2 vault. This is why variant 4
/// has to exist at all.
#[test]
fn a_v2_intent_is_not_reachable_by_variant_2() {
    let recovery = Recovery::sol();
    let v2_pda = recovery.pda();
    let transfer_dest = Pubkey::new_unique();

    let mollusk = Mollusk::new(&recovery.program_id, "intent_factory");
    let ix = Instruction::new_with_bytes(
        recovery.program_id,
        &refund_foreign_payload(&recovery.bound_mint, &transfer_dest),
        vec![
            solana_instruction::AccountMeta::new_readonly(recovery.executor, false),
            solana_instruction::AccountMeta::new(v2_pda, false),
            solana_instruction::AccountMeta::new(recovery.funder, true),
            solana_instruction::AccountMeta::new_readonly(
                solana_sdk_ids::system_program::ID,
                false,
            ),
        ],
    );
    let accounts = vec![
        (recovery.executor, empty_account()),
        (
            v2_pda,
            Account::new(1_500_000, 0, &solana_sdk_ids::system_program::ID),
        ),
        (recovery.funder, empty_account()),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
    ];
    mollusk.process_and_validate_instruction(
        &ix,
        &accounts,
        &[Check::err(ProgramError::Custom(
            IntentSolverError::InvalidPda as u32,
        ))],
    );
}

// ---------------------------------------------------------------------------
// Happy paths — ported from tests/refund_foreign.rs
// ---------------------------------------------------------------------------

/// A foreign mint mis-sent to a v2 vault, recovered by the funder.
#[test]
fn spl_funder_signs_recovers_a_foreign_mint() {
    let recovery = Recovery::spl();
    let (_, _, _, pda_ata, funder_ata) = recovery.build();
    let result = recovery.expect_ok();

    assert_eq!(
        token_amount(&account_of(&result, &funder_ata).data),
        RECOVERED
    );
    let source = account_of(&result, &pda_ata);
    assert_eq!(source.lamports, 0);
    assert!(source.data.is_empty());
}

#[test]
fn spl_executor_signs_still_pays_the_funder() {
    let mut recovery = Recovery::spl();
    recovery.signer = Signer::Executor;
    let (_, _, _, _, funder_ata) = recovery.build();
    let result = recovery.expect_ok();
    assert_eq!(
        token_amount(&account_of(&result, &funder_ata).data),
        RECOVERED
    );
}

/// The superset property: with the recovered mint equal to the bound mint this
/// behaves like a plain refund — which is why no plain v2 refund exists.
#[test]
fn recovers_the_bound_mint_too() {
    let mut recovery = Recovery::spl();
    recovery.recovered_mint = recovery.bound_mint;
    let (_, _, _, _, funder_ata) = recovery.build();
    let result = recovery.expect_ok();
    assert_eq!(
        token_amount(&account_of(&result, &funder_ata).data),
        RECOVERED
    );
}

/// An SPL mint stranded on a SOL-bound v2 intent: the PDA holds no lamports, and
/// the seeds still authorize the token CPI.
#[test]
fn recovers_an_spl_mint_stranded_on_a_sol_intent() {
    let mut recovery = Recovery::spl();
    recovery.bound_mint = solana_sdk_ids::system_program::ID;
    let (_, _, _, _, funder_ata) = recovery.build();
    let result = recovery.expect_ok();
    assert_eq!(
        token_amount(&account_of(&result, &funder_ata).data),
        RECOVERED
    );
}

#[test]
fn recovers_into_an_existing_funder_ata() {
    let mut recovery = Recovery::spl();
    recovery.funder_ata_exists = true;
    let (_, _, _, _, funder_ata) = recovery.build();
    let result = recovery.expect_ok();
    assert_eq!(
        token_amount(&account_of(&result, &funder_ata).data),
        RECOVERED
    );
}

/// Nothing to move, but the vault path still closes and the rent is returned.
#[test]
fn an_empty_source_ata_still_closes() {
    let mut recovery = Recovery::spl();
    recovery.recovered_amount = 0;
    let (_, _, _, pda_ata, _) = recovery.build();
    let result = recovery.expect_ok();
    let source = account_of(&result, &pda_ata);
    assert_eq!(source.lamports, 0);
    assert!(source.data.is_empty());
}

#[test]
fn both_sign_prefers_the_funder_as_payer() {
    let mut recovery = Recovery::spl();
    recovery.signer = Signer::Both;
    let (_, _, accounts, pda_ata, _) = recovery.build();
    let executor_before = accounts
        .iter()
        .find(|(k, _)| *k == recovery.executor)
        .unwrap()
        .1
        .lamports;
    let result = recovery.expect_ok();

    // The closed ATA's rent went to the funder, so the executor is untouched.
    assert_eq!(
        account_of(&result, &recovery.executor).lamports,
        executor_before
    );
    assert_eq!(account_of(&result, &pda_ata).lamports, 0);
}

#[test]
fn sol_funder_signs_sweeps_the_pda() {
    let recovery = Recovery::sol();
    let (_, _, _, pda, _) = recovery.build();
    let result = recovery.expect_ok();
    assert_eq!(account_of(&result, &pda).lamports, 0);
    assert!(account_of(&result, &recovery.funder).lamports > 1_000_000);
}

#[test]
fn sol_executor_signs_sweeps_to_the_funder() {
    let mut recovery = Recovery::sol();
    recovery.signer = Signer::Executor;
    let (_, _, accounts, pda, _) = recovery.build();
    let funder_before = accounts
        .iter()
        .find(|(k, _)| *k == recovery.funder)
        .unwrap()
        .1
        .lamports;
    let result = recovery.expect_ok();
    assert_eq!(account_of(&result, &pda).lamports, 0);
    assert!(account_of(&result, &recovery.funder).lamports > funder_before);
}

/// Lamports on a vault bound to an SPL mint: the only way a v2 vault holds SOL,
/// since `execute_bridge` is SPL-only. The SOL path sweeps them all the same,
/// whatever mint the intent is bound to.
#[test]
fn recovers_lamports_stranded_on_an_spl_intent() {
    let recovery = Recovery {
        bound_mint: Pubkey::new_unique(),
        ..Recovery::sol()
    };
    let (_, _, accounts, pda, _) = recovery.build();
    let funder_before = accounts
        .iter()
        .find(|(k, _)| *k == recovery.funder)
        .unwrap()
        .1
        .lamports;
    let result = recovery.expect_ok();
    assert_eq!(account_of(&result, &pda).lamports, 0);
    assert!(account_of(&result, &recovery.funder).lamports > funder_before);
}

/// A perpetual v2 intent hashes no nonce, and is refundable just the same.
#[test]
fn a_perpetual_intent_is_refundable() {
    let mut recovery = Recovery::spl();
    recovery.flags = 1;
    recovery.nonce = 0;
    let (_, _, _, _, funder_ata) = recovery.build();
    let result = recovery.expect_ok();
    assert_eq!(
        token_amount(&account_of(&result, &funder_ata).data),
        RECOVERED
    );
}

// ---------------------------------------------------------------------------
// Refusals
// ---------------------------------------------------------------------------

#[test]
fn rejects_when_neither_account_signs() {
    let mut recovery = Recovery::spl();
    recovery.signer = Signer::Neither;
    recovery.expect_program_err(ProgramError::MissingRequiredSignature);
}

#[test]
fn rejects_a_payer_that_is_not_writable() {
    let mut recovery = Recovery::spl();
    recovery.signer = Signer::Executor;
    recovery.executor_writable = false;
    recovery.expect_err(IntentSolverError::SignerNotWritable);
}

#[test]
fn rejects_an_unknown_flag_bit() {
    let mut recovery = Recovery::spl();
    recovery.wire_flags = Some(0x02);
    recovery.expect_err(IntentSolverError::InvalidBridgeFlags);
}

#[test]
fn rejects_a_perpetual_intent_with_a_nonzero_nonce() {
    let mut recovery = Recovery::spl();
    recovery.wire_flags = Some(1);
    recovery.wire_nonce = Some(7);
    recovery.expect_err(IntentSolverError::InvalidBridgeFlags);
}

#[test]
fn rejects_trailing_bytes() {
    let mut recovery = Recovery::spl();
    recovery.data_tail = vec![0u8];
    recovery.expect_program_err(ProgramError::InvalidInstructionData);
}

#[test]
fn rejects_every_truncation() {
    let recovery = Recovery::sol();
    let pda = recovery.pda();
    let full = recovery.data();
    let mollusk = Mollusk::new(&recovery.program_id, "intent_factory");

    for width in 1..full.len() {
        let ix = build_refund_foreign_bridge_sol_instruction(
            recovery.program_id,
            recovery.executor,
            pda,
            recovery.funder,
            false,
            true,
            full[..width].to_vec(),
        );
        let accounts = vec![
            (recovery.executor, empty_account()),
            (
                pda,
                Account::new(1_500_000, 0, &solana_sdk_ids::system_program::ID),
            ),
            (recovery.funder, empty_account()),
            (
                solana_sdk_ids::system_program::ID,
                executable_system_program_account(),
            ),
        ];
        let result = mollusk.process_instruction(&ix, &accounts);
        assert!(
            result.program_result.is_err(),
            "a {width}-byte payload was accepted"
        );
    }
}

#[test]
fn rejects_a_wrong_token_program() {
    let mut recovery = Recovery::spl();
    recovery.token_program = mollusk_svm_programs_token::associated_token::ID;
    recovery.expect_err(IntentSolverError::WrongTokenProgram);
}

/// The widened signer set must not widen where funds can go: a signing executor
/// supplying its own ATA as the destination is refused, because the destination
/// is pinned to the hash-bound funder.
#[test]
fn rejects_a_destination_spoof_by_the_executor() {
    let recovery = Recovery::spl();
    let mut spoofed = Recovery {
        signer: Signer::Executor,
        ..Recovery::spl()
    };
    spoofed.program_id = recovery.program_id;
    spoofed.executor = recovery.executor;
    spoofed.funder = recovery.funder;
    spoofed.bound_mint = recovery.bound_mint;
    spoofed.recovered_mint = recovery.recovered_mint;

    let pda = spoofed.pda();
    let pda_ata =
        derive_associated_token_address(&pda, &spoofed.recovered_mint, &spoofed.token_program);
    // The executor's own ATA, not the funder's.
    let executor_ata = derive_associated_token_address(
        &spoofed.executor,
        &spoofed.recovered_mint,
        &spoofed.token_program,
    );

    let mut mollusk = Mollusk::new(&spoofed.program_id, "intent_factory");
    mollusk_svm_programs_token::token::add_program(&mut mollusk);
    mollusk_svm_programs_token::associated_token::add_program(&mut mollusk);
    add_memo_program(&mut mollusk);

    let ix = build_refund_foreign_bridge_spl_instruction(
        spoofed.program_id,
        spoofed.executor,
        pda,
        spoofed.funder,
        spoofed.token_program,
        pda_ata,
        executor_ata,
        spoofed.recovered_mint,
        true,
        false,
        true,
        spoofed.data(),
    );

    let accounts = vec![
        (
            spoofed.executor,
            Account::new(10_000_000, 0, &solana_sdk_ids::system_program::ID),
        ),
        (pda, Account::default()),
        (
            spoofed.funder,
            Account::new(10_000_000, 0, &solana_sdk_ids::system_program::ID),
        ),
        mollusk_svm_programs_token::token::keyed_account(),
        (
            pda_ata,
            token_account(
                &pda,
                &spoofed.recovered_mint,
                RECOVERED,
                &spoofed.token_program,
            ),
        ),
        (executor_ata, Account::default()),
        (
            spoofed.recovered_mint,
            mint_account(DECIMALS, &spoofed.token_program),
        ),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
        mollusk_svm_programs_token::associated_token::keyed_account(),
        memo_keyed_account(),
    ];

    mollusk.process_and_validate_instruction(
        &ix,
        &accounts,
        &[Check::err(ProgramError::Custom(
            IntentSolverError::InvalidDestinationAta as u32,
        ))],
    );
}

fn assert_refused(
    mollusk: &Mollusk,
    ix: &Instruction,
    accounts: &[(Pubkey, Account)],
    error: IntentSolverError,
) {
    mollusk.process_and_validate_instruction(
        ix,
        accounts,
        &[Check::err(ProgramError::Custom(error as u32))],
    );
}

/// The source ATA sits at the canonical address but belongs to another wallet.
#[test]
fn rejects_a_source_ata_owned_by_another_wallet() {
    let mut recovery = Recovery::spl();
    recovery.vault_override = Some(token_account(
        &Pubkey::new_unique(),
        &recovery.recovered_mint,
        RECOVERED,
        &recovery.token_program,
    ));
    recovery.expect_err(IntentSolverError::InvalidSourceAta);
}

/// A token account the PDA owns, presented at an address other than its ATA.
#[test]
fn rejects_a_non_canonical_source_ata() {
    let recovery = Recovery::spl();
    let pda = recovery.pda();
    let (mollusk, mut ix, mut accounts, _, _) = recovery.build();
    let elsewhere = Pubkey::new_unique();
    ix.accounts[4] = AccountMeta::new(elsewhere, false);
    accounts.push((
        elsewhere,
        token_account(
            &pda,
            &recovery.recovered_mint,
            RECOVERED,
            &recovery.token_program,
        ),
    ));
    assert_refused(
        &mollusk,
        &ix,
        &accounts,
        IntentSolverError::InvalidSourceAta,
    );
}

/// `from_program` is SPL Token but the source account belongs to Token-2022.
#[test]
fn rejects_a_source_ata_under_the_other_token_program() {
    let mut recovery = Recovery::spl();
    let pda = recovery.pda();
    recovery.vault_override = Some(token_account(
        &pda,
        &recovery.recovered_mint,
        RECOVERED,
        &mollusk_svm_programs_token::token2022::ID,
    ));
    recovery.expect_err(IntentSolverError::InvalidSourceAta);
}

/// The mint account handed in is not the source ATA's mint, so the destination
/// it would derive is not the funder's ATA for the asset being moved.
#[test]
fn rejects_a_mint_other_than_the_source_mint() {
    let recovery = Recovery::spl();
    let (mollusk, mut ix, mut accounts, _, _) = recovery.build();
    let other_mint = Pubkey::new_unique();
    ix.accounts[6] = AccountMeta::new_readonly(other_mint, false);
    accounts.push((other_mint, mint_account(DECIMALS, &recovery.token_program)));
    assert_refused(
        &mollusk,
        &ix,
        &accounts,
        IntentSolverError::InvalidDestinationAta,
    );
}

#[test]
fn rejects_a_wrong_ata_program() {
    let recovery = Recovery::spl();
    let (mollusk, mut ix, mut accounts, _, _) = recovery.build();
    let impostor = Pubkey::new_unique();
    ix.accounts[8] = AccountMeta::new_readonly(impostor, false);
    accounts.push((impostor, empty_account()));
    mollusk.process_and_validate_instruction(
        &ix,
        &accounts,
        &[Check::err(ProgramError::IncorrectProgramId)],
    );
}

#[test]
fn rejects_a_wrong_memo_program() {
    let recovery = Recovery::spl();
    let (mollusk, mut ix, mut accounts, _, _) = recovery.build();
    let impostor = Pubkey::new_unique();
    ix.accounts[9] = AccountMeta::new_readonly(impostor, false);
    accounts.push((impostor, empty_account()));
    mollusk.process_and_validate_instruction(
        &ix,
        &accounts,
        &[Check::err(ProgramError::IncorrectProgramId)],
    );
}

/// Every prefix of the account list is refused with the same error, on both
/// paths: each account is read before anything is checked against it.
#[test]
fn rejects_every_short_account_list() {
    for recovery in [Recovery::spl(), Recovery::sol()] {
        let (mollusk, ix, accounts, _, _) = recovery.build();
        for n in 0..ix.accounts.len() {
            let mut short = ix.clone();
            short.accounts.truncate(n);
            assert_refused(
                &mollusk,
                &short,
                &accounts,
                IntentSolverError::NotEnoughAccounts,
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Token-2022
// ---------------------------------------------------------------------------

/// The transfer-fee mint below withholds 1% of every transfer.
const FEE_BPS: u16 = 100;
const FEE_CAP: u64 = 1_000_000_000;
/// What the depositor sent to the vault.
const FEE_MINT_DEPOSIT: u64 = 1_000_000;
/// `ceil(1_000_000 · 1%)`: withheld on the vault by the deposit.
const DEPOSIT_FEE: u64 = 10_000;
/// The vault's balance once the deposit fee is withheld.
const FEE_MINT_VAULT: u64 = FEE_MINT_DEPOSIT - DEPOSIT_FEE;
/// `ceil(990_000 · 1%)`: withheld on the funder's ATA by the refund.
const REFUND_FEE: u64 = 9_900;
/// Token-2022 `NoMemo`.
const TOKEN_2022_NO_MEMO: u32 = 36;
/// Token-2022 `AccountHasWithheldTransferFees`.
const TOKEN_2022_ACCOUNT_HAS_WITHHELD_TRANSFER_FEES: u32 = 35;

fn memo_required() -> TokenAccountExtension {
    TokenAccountExtension::MemoTransfer(MemoTransfer {
        require_incoming_transfer_memos: true.into(),
    })
}

/// A transfer-fee recovery with the vault as a deposit leaves it: the balance net
/// of `withheld`, and `withheld` held on the vault itself.
fn fee_mint_recovery(signer: Signer, balance: u64, withheld: u64) -> Recovery {
    let mut recovery = Recovery {
        signer,
        ..Recovery::token_2022()
    };
    let pda = recovery.pda();
    recovery.mint_override = Some(transfer_fee_mint(
        DECIMALS,
        FEE_MINT_DEPOSIT,
        FEE_BPS,
        FEE_CAP,
    ));
    recovery.vault_override = Some(token_2022_account(
        &pda,
        &recovery.recovered_mint,
        balance,
        &[
            TokenAccountExtension::TransferFeeAmount(TransferFeeAmount {
                withheld_amount: withheld.into(),
            }),
            TokenAccountExtension::ImmutableOwner,
        ],
    ));
    recovery
}

/// A plain Token-2022 vault: the same recovery under the other token program.
#[test]
fn recovers_a_token_2022_mint() {
    let recovery = Recovery::token_2022();
    let (_, _, _, pda_ata, funder_ata) = recovery.build();
    let result = recovery.expect_ok();
    assert_eq!(
        token_amount(&account_of(&result, &funder_ata).data),
        RECOVERED
    );
    let source = account_of(&result, &pda_ata);
    assert_eq!(source.lamports, 0);
    assert!(source.data.is_empty());
}

/// Audit L-02 on the v2 path. A funder ATA that requires incoming memos still
/// receives the refund, because the program emits its own Memo CPI immediately
/// before `TransferChecked`. The control shows the flag is live: a plain transfer
/// into the same account, with no memo ahead of it, is refused.
#[test]
fn recovers_into_a_memo_required_funder_ata() {
    for signer in [Signer::Funder, Signer::Executor] {
        let mut recovery = Recovery {
            signer,
            ..Recovery::token_2022()
        };
        recovery.funder_ata_override = Some(token_2022_account(
            &recovery.funder,
            &recovery.recovered_mint,
            0,
            &[memo_required(), TokenAccountExtension::ImmutableOwner],
        ));
        let (mollusk, ix, accounts, pda_ata, funder_ata) = recovery.build();

        let sender = Pubkey::new_unique();
        let sender_ata = Pubkey::new_unique();
        let mut data = vec![12u8];
        data.extend_from_slice(&1u64.to_le_bytes());
        data.push(DECIMALS);
        let plain = Instruction::new_with_bytes(
            recovery.token_program,
            &data,
            vec![
                AccountMeta::new(sender_ata, false),
                AccountMeta::new_readonly(recovery.recovered_mint, false),
                AccountMeta::new(funder_ata, false),
                AccountMeta::new_readonly(sender, true),
            ],
        );
        let mut control = accounts.clone();
        control.push((
            sender_ata,
            token_account(
                &sender,
                &recovery.recovered_mint,
                1,
                &recovery.token_program,
            ),
        ));
        control.push((sender, empty_account()));
        mollusk.process_and_validate_instruction(
            &plain,
            &control,
            &[Check::err(ProgramError::Custom(TOKEN_2022_NO_MEMO))],
        );

        let result = mollusk.process_and_validate_instruction(&ix, &accounts, &[Check::success()]);
        assert_eq!(
            token_amount(&account_of(&result, &funder_ata).data),
            RECOVERED
        );
        let source = account_of(&result, &pda_ata);
        assert_eq!(source.lamports, 0);
        assert!(source.data.is_empty());
    }
}

/// A transfer-fee deposit leaves its fee withheld on the vault, and Token-2022
/// does not close an account that holds withheld fees: the recovery on its own
/// fails at the close.
#[test]
fn a_fee_mint_vault_does_not_close_without_a_harvest() {
    let recovery = fee_mint_recovery(Signer::Funder, FEE_MINT_VAULT, DEPOSIT_FEE);
    let (mollusk, ix, accounts, _, _) = recovery.build();
    mollusk.process_and_validate_instruction(
        &ix,
        &accounts,
        &[Check::err(ProgramError::Custom(
            TOKEN_2022_ACCOUNT_HAS_WITHHELD_TRANSFER_FEES,
        ))],
    );
}

/// The same recovery with the permissionless `HarvestWithheldTokensToMint` ahead
/// of it in one transaction, audit L-01's resolution: the withheld fee moves to
/// the mint, the vault closes, and the funder receives the balance net of the
/// refund's own transfer fee. Either eligible signer can compose it.
#[test]
fn recovers_a_fee_mint_after_a_harvest_in_the_same_transaction() {
    for signer in [Signer::Funder, Signer::Executor] {
        let recovery = fee_mint_recovery(signer, FEE_MINT_VAULT, DEPOSIT_FEE);
        let (mollusk, ix, accounts, pda_ata, funder_ata) = recovery.build();
        let result = mollusk.process_transaction_instructions(
            &[
                harvest_withheld_ix(&recovery.recovered_mint, &[pda_ata]),
                ix,
            ],
            &accounts,
        );
        assert_eq!(
            result.program_result,
            TransactionProgramResult::Success,
            "{:?}",
            result.program_result
        );
        assert_eq!(
            token_2022_amount_and_withheld(&result.get_account(&funder_ata).unwrap().data),
            (FEE_MINT_VAULT - REFUND_FEE, REFUND_FEE)
        );
        assert_eq!(
            token_2022_mint_withheld(&result.get_account(&recovery.recovered_mint).unwrap().data),
            DEPOSIT_FEE
        );
        let source = result.get_account(&pda_ata).unwrap();
        assert_eq!(source.lamports, 0);
        assert!(source.data.is_empty());
    }
}

/// Both extensions at once: a transfer-fee vault, harvested in the same
/// transaction, refunded into a funder ATA that requires memos.
#[test]
fn recovers_a_fee_mint_into_a_memo_required_funder_ata() {
    let mut recovery = fee_mint_recovery(Signer::Funder, FEE_MINT_VAULT, DEPOSIT_FEE);
    recovery.funder_ata_override = Some(token_2022_account(
        &recovery.funder,
        &recovery.recovered_mint,
        0,
        &[
            TokenAccountExtension::TransferFeeAmount(TransferFeeAmount {
                withheld_amount: 0.into(),
            }),
            memo_required(),
            TokenAccountExtension::ImmutableOwner,
        ],
    ));
    let (mollusk, ix, accounts, pda_ata, funder_ata) = recovery.build();
    let result = mollusk.process_transaction_instructions(
        &[
            harvest_withheld_ix(&recovery.recovered_mint, &[pda_ata]),
            ix,
        ],
        &accounts,
    );
    assert_eq!(
        result.program_result,
        TransactionProgramResult::Success,
        "{:?}",
        result.program_result
    );
    assert_eq!(
        token_2022_amount_and_withheld(&result.get_account(&funder_ata).unwrap().data),
        (FEE_MINT_VAULT - REFUND_FEE, REFUND_FEE)
    );
    let source = result.get_account(&pda_ata).unwrap();
    assert_eq!(source.lamports, 0);
    assert!(source.data.is_empty());
}

/// A fee-mint vault with nothing withheld, e.g. minted to directly, closes
/// without a harvest; the refund's own transfer fee is still withheld on the
/// funder's ATA. The v2 counterpart of v1's
/// `refund_foreign_token_2022_transfer_fee_succeeds`.
#[test]
fn recovers_a_fee_mint_with_nothing_withheld() {
    /// `ceil(1_000_000 · 1%)`: the refund's fee on the full, unwithheld balance.
    const FULL_BALANCE_FEE: u64 = 10_000;
    let recovery = fee_mint_recovery(Signer::Funder, FEE_MINT_DEPOSIT, 0);
    let (_, _, _, pda_ata, funder_ata) = recovery.build();
    let result = recovery.expect_ok();
    assert_eq!(
        token_2022_amount_and_withheld(&account_of(&result, &funder_ata).data),
        (FEE_MINT_DEPOSIT - FULL_BALANCE_FEE, FULL_BALANCE_FEE)
    );
    let source = account_of(&result, &pda_ata);
    assert_eq!(source.lamports, 0);
    assert!(source.data.is_empty());
}

/// A Token-2022 mint with a transfer hook cannot leave the vault: the program
/// forwards no extra accounts to `TransferChecked`, so Token-2022 cannot invoke
/// the hook and refuses the transfer. The README lists this limitation.
#[test]
fn a_transfer_hook_mint_cannot_be_recovered() {
    let mut recovery = Recovery::token_2022();
    let pda = recovery.pda();
    recovery.mint_override = Some(transfer_hook_mint(
        DECIMALS,
        RECOVERED,
        &Pubkey::new_unique(),
    ));
    recovery.vault_override = Some(token_2022_account(
        &pda,
        &recovery.recovered_mint,
        RECOVERED,
        &[
            TokenAccountExtension::TransferHookAccount(TransferHookAccount {
                transferring: false.into(),
            }),
            TokenAccountExtension::ImmutableOwner,
        ],
    ));
    recovery.expect_program_err(ProgramError::NotEnoughAccountKeys);
}
