//! `execute_bridge` (variant 3) against the real lifiIntents settler.
//!
//! The happy path runs LiFi's actual mainnet `InputSettlerEscrow` ELF, so the
//! account constraints, the order encoding and the escrow derivation are the
//! carrier's own rather than a mock's. Every refusal case below starts from that
//! same working execution and changes exactly one thing, which is what makes the
//! error each one pins meaningful.

mod helpers;

use helpers::*;
use intent_factory::errors::IntentSolverError;
use mollusk_svm::result::{Check, InstructionResult, ProgramResult};
use mollusk_svm::Mollusk;
use mollusk_svm_programs_token_2022::{
    TokenAccountExtension, TransferFeeAmount, TransferHookAccount,
};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_program_error::ProgramError;
use solana_pubkey::Pubkey;

/// What `Scenario::build` hands back: the configured runtime, the instruction,
/// the account set, and the two addresses tests assert against.
type BuiltScenario = (Mollusk, Instruction, Vec<(Pubkey, Account)>, Pubkey, Pubkey);

/// Builds an account from the PDA it belongs to.
type AccountForPda = Box<dyn Fn(&Pubkey) -> Account>;

const AMOUNT_IN: u64 = 20_000_000;
const DECIMALS: u8 = 6;

/// A funded, working cross-chain execution, with the knobs the refusal tests
/// turn. Defaults are the captured route with a single `open` CPI that pulls the
/// whole deposit.
struct Scenario {
    program_id: Pubkey,
    executor: Pubkey,
    funder: Pubkey,
    mint: Pubkey,
    token_program: Pubkey,
    amount_in: u64,
    /// The reference deposit the rates were minted against (`quote_time_source_amount`).
    reference_deposit: u64,
    /// The quote-time post-fee carrier input (`quote_time_post_fee_quote_amount`).
    reference_input: u64,
    /// The quote-time destination minimum (`destinationAmountMin`).
    reference_output: u128,
    input_amount: u64,
    flags: u8,
    nonce: u64,
    clock: i64,
    /// Mutates the order after it is built from the capture.
    order_tweak: Option<Box<dyn Fn(&mut OpenParams)>>,
    /// Mutates the encoded `open` data after Borsh encoding.
    data_tweak: Option<Box<dyn Fn(&mut Vec<u8>)>>,
    /// Substitutes the carrier's own custody slot (inner account 6).
    custody_override: Option<Pubkey>,
    /// Replaces the terms the deposit address is derived from, so a test can
    /// mint an intent that promises something the route does not deliver.
    committed_terms: Option<intent_factory::bridge::commitment::Terms>,
    /// Sends a different nonce than the address was derived from, i.e. the
    /// caller claims an intent the funds do not belong to.
    wire_nonce: Option<u64>,
    /// Same, for the perpetual flag.
    wire_flags: Option<u8>,
    /// Same, for the committed output rate.
    wire_min_out_rate: Option<u128>,
    /// Extra instruction-data bytes appended after the CPI section.
    data_tail: Vec<u8>,
    /// Appends another CPI block plus its accounts.
    extra_cpi: Option<(Vec<u8>, Vec<AccountMeta>)>,
    /// Drops the carrier CPI entirely.
    drop_carrier: bool,
    /// Another CPI block plus its accounts, placed *ahead* of the carrier.
    extra_cpi_before: Option<(Vec<u8>, Vec<AccountMeta>)>,
    /// Lamports already on the PDA before execution (third-party dust).
    pda_lamports: u64,
    /// Replaces the mint account, e.g. with a Token-2022 mint carrying extensions.
    mint_override: Option<Account>,
    /// Builds the PDA's source ATA account from the PDA, replacing the plain one.
    vault_override: Option<AccountForPda>,
}

impl Scenario {
    fn new() -> Self {
        let token_program = mollusk_svm_programs_token::token::ID;
        Self {
            program_id: Pubkey::new_unique(),
            executor: Pubkey::new_unique(),
            funder: Pubkey::new_unique(),
            mint: Pubkey::new_unique(),
            token_program,
            amount_in: AMOUNT_IN,
            reference_deposit: AMOUNT_IN,
            reference_input: AMOUNT_IN,
            reference_output: helpers::CAPTURED_OUTPUT_AMOUNT,
            input_amount: AMOUNT_IN,
            flags: 0,
            nonce: 42,
            clock: i64::from(CAPTURED_FILL_DEADLINE) - 3600,
            order_tweak: None,
            data_tweak: None,
            custody_override: None,
            committed_terms: None,
            wire_nonce: None,
            wire_flags: None,
            wire_min_out_rate: None,
            data_tail: Vec::new(),
            extra_cpi: None,
            drop_carrier: false,
            extra_cpi_before: None,
            pda_lamports: 0,
            mint_override: None,
            vault_override: None,
        }
    }

    /// The same execution from a Token-2022 vault.
    fn token_2022() -> Self {
        Self {
            token_program: mollusk_svm_programs_token::token2022::ID,
            ..Self::new()
        }
    }

    /// The committed rates, minted from the reference amounts exactly as the SDK does.
    fn rates(&self) -> (u64, u128) {
        commitment_rates(
            self.reference_deposit,
            self.reference_input,
            self.reference_output,
        )
    }

    fn order(&self) -> OpenParams {
        let pda = self.pda_placeholder();
        let mut params = OpenParams::captured(pda, self.mint, self.input_amount);
        if let Some(tweak) = &self.order_tweak {
            tweak(&mut params);
        }
        params
    }

    /// The PDA depends on the terms, which depend on the order, which names the
    /// PDA — so the address is derived from the *committed* terms and the order
    /// is then written to name it. Both sides therefore agree unless a test
    /// deliberately makes them disagree.
    fn pda_placeholder(&self) -> Pubkey {
        let terms = self.committed_terms.unwrap_or_else(|| {
            OpenParams::captured(Pubkey::default(), self.mint, self.input_amount).terms()
        });
        let (min_in_rate, min_out_rate) = self.rates();
        derive_intent_pda_v2(
            &self.program_id,
            &self.funder,
            &self.mint,
            &self.executor,
            &terms,
            if self.flags & 1 != 0 {
                None
            } else {
                Some(self.nonce)
            },
            min_in_rate,
            min_out_rate,
        )
    }

    fn open_data(&self) -> Vec<u8> {
        let mut data = lifi_open_data(&self.order());
        if let Some(tweak) = &self.data_tweak {
            tweak(&mut data);
        }
        data
    }

    fn build(&self) -> BuiltScenario {
        let pda = self.pda_placeholder();
        let open_data = self.open_data();
        let order_id = lifi_order_id(&open_data);
        let pda_ata = derive_associated_token_address(&pda, &self.mint, &self.token_program);
        let custody = lifi_custody_ata(&order_id, &self.mint, &self.token_program);
        let order_context = order_context_pda(&order_id);
        let consumed = consumed_order_pda(&order_id);

        let mut cpi_blocks = Vec::new();
        let mut cpi_accounts = Vec::new();
        if let Some((block, metas)) = &self.extra_cpi_before {
            cpi_blocks.push(block.clone());
            cpi_accounts.extend(metas.clone());
        }
        if !self.drop_carrier {
            cpi_blocks.push(cpi_block(12, &[(1, 0b11), (2, 0b10)], &open_data));
            let carrier_at = cpi_accounts.len();
            cpi_accounts.push(AccountMeta::new_readonly(LIFI_INTENTS_ID, false));
            cpi_accounts.extend(lifi_open_cpi_accounts(
                &self.executor,
                &pda,
                &self.mint,
                &self.token_program,
                &order_id,
            ));
            if let Some(substitute) = self.custody_override {
                // Inner slot 6 is the settler's `order_pda_token_account`, the
                // account the arm re-derives; the callee id sits at index 0.
                cpi_accounts[carrier_at + 1 + 6] = AccountMeta::new(substitute, false);
            }
        }
        if let Some((block, metas)) = &self.extra_cpi {
            cpi_blocks.push(block.clone());
            cpi_accounts.extend(metas.clone());
        }

        let (min_in_rate, min_out_rate) = self.rates();
        let mut data = execute_bridge_data(
            self.wire_flags.unwrap_or(self.flags),
            self.wire_nonce.unwrap_or(self.nonce),
            min_in_rate,
            self.wire_min_out_rate.unwrap_or(min_out_rate),
            &cpi_blocks,
        );
        data.extend_from_slice(&self.data_tail);

        let instruction = build_execute_bridge_instruction(
            self.program_id,
            self.executor,
            pda,
            self.funder,
            self.token_program,
            pda_ata,
            cpi_accounts,
            data,
        );

        let mut mollusk = Mollusk::new(&self.program_id, "intent_factory");
        let token_2022 = self.token_program == mollusk_svm_programs_token::token2022::ID;
        if token_2022 {
            mollusk_svm_programs_token::token2022::add_program(&mut mollusk);
        } else {
            mollusk_svm_programs_token::token::add_program(&mut mollusk);
        }
        mollusk_svm_programs_token::associated_token::add_program(&mut mollusk);
        add_settler_program(&mut mollusk);
        mollusk.sysvars.clock.unix_timestamp = self.clock;

        let accounts = vec![
            (
                self.executor,
                Account::new(1_000_000_000, 0, &solana_sdk_ids::system_program::ID),
            ),
            (
                pda,
                Account {
                    lamports: self.pda_lamports,
                    ..Account::default()
                },
            ),
            (self.funder, empty_account()),
            if token_2022 {
                mollusk_svm_programs_token::token2022::keyed_account()
            } else {
                mollusk_svm_programs_token::token::keyed_account()
            },
            (
                pda_ata,
                self.vault_override.as_ref().map_or_else(
                    || token_account(&pda, &self.mint, self.amount_in, &self.token_program),
                    |vault| vault(&pda),
                ),
            ),
            (custody, Account::default()),
            (self.custody_override.unwrap_or(custody), Account::default()),
            settler_keyed_account(),
            (settler_escrow_pda(), settler_escrow_account()),
            (order_context, Account::default()),
            (consumed, Account::default()),
            (
                self.mint,
                self.mint_override
                    .clone()
                    .unwrap_or_else(|| mint_account(DECIMALS, &self.token_program)),
            ),
            mollusk_svm_programs_token::associated_token::keyed_account(),
            (
                solana_sdk_ids::system_program::ID,
                executable_system_program_account(),
            ),
        ];

        (mollusk, instruction, accounts, pda, custody)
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

// ---------------------------------------------------------------------------
// Fixture provenance
// ---------------------------------------------------------------------------

/// The settler is upgradeable, so the program these tests prove things against
/// can change upstream. Pinning its bytes means a swapped fixture is a failure
/// here rather than a silent change of what "tested against the real carrier"
/// means. See `scripts/dump-settler.sh`.
#[test]
fn settler_elf_sha256_is_pinned() {
    use sha2::{Digest, Sha256};
    let expected: [u8; 32] = [
        0xc0, 0x96, 0xbc, 0x41, 0xfb, 0x86, 0x4a, 0x72, 0x27, 0x8a, 0x99, 0x9b, 0xe8, 0xd7, 0xc3,
        0x71, 0xcf, 0xcc, 0x85, 0x1d, 0x91, 0x87, 0xb9, 0xc7, 0x0a, 0x8e, 0xa1, 0x44, 0xbc, 0xa7,
        0x7d, 0xa1,
    ];
    assert_eq!(&Sha256::digest(SETTLER_ELF)[..], &expected[..]);
    assert_eq!(SETTLER_ELF.len(), 480_792);
}

/// Closes the gap between "an order this harness encoded" and "an order LiFi's
/// order service produced".
///
/// Every execution test below builds its order with `lifi_open_data`, because the
/// captured order names a PDA that cannot be the one under test (a v2 address is
/// a function of the commitment, so an order minted before the scheme existed can
/// never satisfy `user == pda`). That makes the encoder the single point where
/// these tests could agree with themselves and disagree with production — so it
/// is pinned here: fed the captured order's own fields, it must reproduce the
/// captured bytes exactly.
#[test]
fn the_order_encoder_reproduces_the_captured_bytes() {
    let user = Pubkey::new_from_array(FIXTURE_OPEN[8..40].try_into().unwrap());
    let input_token = Pubkey::new_from_array(FIXTURE_OPEN[112..144].try_into().unwrap());
    let input_amount = u64::from_le_bytes(FIXTURE_OPEN[144..152].try_into().unwrap());

    let params = OpenParams::captured(user, input_token, input_amount);
    assert_eq!(
        lifi_open_data(&params),
        FIXTURE_OPEN,
        "harness encoder diverged from the order LiFi actually produced"
    );
    assert_eq!(
        helpers::be_u256_u128(helpers::CAPTURED_OUTPUT_AMOUNT)[..],
        FIXTURE_OPEN[284..316],
        "the output-floor constant drifted from the captured order"
    );
}

// ---------------------------------------------------------------------------
// Happy path
// ---------------------------------------------------------------------------

/// The whole mechanism, end to end, against LiFi's real settler: the deposit is
/// drawn, the carrier's escrow receives exactly what its instruction declared,
/// the source ATA is closed, and the order is recorded on-chain.
#[test]
fn execute_bridge_opens_a_lifi_intents_order() {
    let scenario = Scenario::new();
    let (mollusk, ix, accounts, pda, custody) = scenario.build();
    let result = mollusk.process_and_validate_instruction(&ix, &accounts, &[Check::success()]);

    let find = |key: &Pubkey| {
        result
            .resulting_accounts
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, a)| a)
            .unwrap()
    };

    // The carrier's escrow holds the deposit.
    assert_eq!(token_amount(&find(&custody).data), AMOUNT_IN);

    // The intent's source ATA is drained and closed, and the vault holds nothing.
    let pda_ata = derive_associated_token_address(&pda, &scenario.mint, &scenario.token_program);
    let source = find(&pda_ata);
    assert_eq!(source.lamports, 0);
    assert!(source.data.is_empty());
    assert_eq!(find(&pda).lamports, 0);

    // The settler recorded the order, so a replay cannot open it twice.
    let order_id = lifi_order_id(&scenario.open_data());
    assert!(!find(&consumed_order_pda(&order_id)).data.is_empty());

    println!(
        "execute_bridge (lifiIntents open): {} compute units",
        result.compute_units_consumed
    );
    assert!(
        result.compute_units_consumed < 250_000,
        "compute budget regressed: {}",
        result.compute_units_consumed
    );
}

/// The production shape: LiFi's fee is taken from the source ATA before the
/// carrier pulls the rest, so the deposit exceeds what reaches the escrow.
#[test]
fn execute_bridge_allows_a_fee_cpi_alongside_the_carrier() {
    const FEE: u64 = 50_000;
    let mut scenario = Scenario::new();
    scenario.input_amount = AMOUNT_IN - FEE;
    scenario.reference_input = AMOUNT_IN - FEE;

    let fee_ata = Pubkey::new_unique();
    let pda = scenario.pda_placeholder();
    let pda_ata = derive_associated_token_address(&pda, &scenario.mint, &scenario.token_program);

    // `TransferChecked`: amount, decimals; authority is the PDA at slice index 4.
    let mut fee_data = vec![12u8];
    fee_data.extend_from_slice(&FEE.to_le_bytes());
    fee_data.push(DECIMALS);
    scenario.extra_cpi = Some((
        cpi_block(5, &[(4, 0b10)], &fee_data),
        vec![
            AccountMeta::new_readonly(scenario.token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new_readonly(scenario.mint, false),
            AccountMeta::new(fee_ata, false),
            AccountMeta::new_readonly(pda, false),
        ],
    ));

    let (mollusk, ix, mut accounts, _, custody) = scenario.build();
    accounts.push((
        fee_ata,
        token_account(
            &Pubkey::new_unique(),
            &scenario.mint,
            0,
            &scenario.token_program,
        ),
    ));
    let result = mollusk.process_and_validate_instruction(&ix, &accounts, &[Check::success()]);

    let find = |key: &Pubkey| {
        result
            .resulting_accounts
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, a)| a)
            .unwrap()
    };
    assert_eq!(token_amount(&find(&custody).data), AMOUNT_IN - FEE);
    assert_eq!(token_amount(&find(&fee_ata).data), FEE);
}

// ---------------------------------------------------------------------------
// The commitment: a route that delivers elsewhere cannot be executed
// ---------------------------------------------------------------------------

/// The core property. The intent was minted promising delivery to one recipient;
/// the route in front of the program delivers to another. Nothing compares the
/// two — the address simply does not derive, so the funds are unreachable.
#[test]
fn a_different_recipient_derives_a_different_address() {
    let mut scenario = Scenario::new();
    let mut promised = OpenParams::captured(Pubkey::default(), scenario.mint, AMOUNT_IN).terms();
    promised.recipient = evm_word([0xEE; 20]);
    scenario.committed_terms = Some(promised);
    scenario.expect_err(IntentSolverError::InvalidPda);
}

#[test]
fn a_different_destination_chain_derives_a_different_address() {
    let mut scenario = Scenario::new();
    let mut promised = OpenParams::captured(Pubkey::default(), scenario.mint, AMOUNT_IN).terms();
    promised.dest_chain_id = 42161;
    scenario.committed_terms = Some(promised);
    scenario.expect_err(IntentSolverError::InvalidPda);
}

#[test]
fn a_different_destination_token_derives_a_different_address() {
    let mut scenario = Scenario::new();
    let mut promised = OpenParams::captured(Pubkey::default(), scenario.mint, AMOUNT_IN).terms();
    promised.dest_token = evm_word([0xAB; 20]);
    scenario.committed_terms = Some(promised);
    scenario.expect_err(IntentSolverError::InvalidPda);
}

#[test]
fn a_different_nonce_derives_a_different_address() {
    let mut scenario = Scenario::new();
    // The address commits to nonce 42; the caller presents 43.
    scenario.wire_nonce = Some(scenario.nonce + 1);
    scenario.expect_err(IntentSolverError::InvalidPda);
}

/// The committed output floor is a hash input: presenting a different one on the
/// wire derives a different address. One below, so the order's own promise still
/// clears the wire floor and the failure is the derivation, not the policy.
#[test]
fn a_different_min_out_rate_derives_a_different_address() {
    let mut scenario = Scenario::new();
    scenario.wire_min_out_rate = Some(scenario.rates().1 - 1);
    scenario.expect_err(IntentSolverError::InvalidPda);
}

#[test]
fn flipping_the_perpetual_flag_derives_a_different_address() {
    let mut scenario = Scenario::new();
    // The address commits to a nonced intent; the caller presents it as
    // perpetual, which hashes no nonce at all.
    scenario.wire_flags = Some(1);
    scenario.wire_nonce = Some(0);
    scenario.expect_err(IntentSolverError::InvalidPda);
}

// ---------------------------------------------------------------------------
// Carrier binds
// ---------------------------------------------------------------------------

#[test]
fn refuses_an_order_that_spends_another_account() {
    let mut scenario = Scenario::new();
    let stranger = Pubkey::new_unique();
    scenario.order_tweak = Some(Box::new(move |params| params.user = stranger));
    scenario.expect_err(IntentSolverError::CarrierDataMismatch);
}

#[test]
fn refuses_an_order_on_another_mint() {
    let mut scenario = Scenario::new();
    let other = Pubkey::new_unique();
    scenario.order_tweak = Some(Box::new(move |params| params.input_token = other));
    scenario.expect_err(IntentSolverError::CarrierDataMismatch);
}

#[test]
fn refuses_an_order_from_another_origin_chain() {
    let mut scenario = Scenario::new();
    scenario.order_tweak = Some(Box::new(|params| params.origin_chain_id = 1));
    scenario.expect_err(IntentSolverError::CarrierDataMismatch);
}

/// The first leg: at a committed share of 1 (reference input == reference
/// deposit) the order must pull the whole vault; one unit short is refused.
#[test]
fn refuses_an_order_that_pulls_less_than_the_committed_share() {
    let mut scenario = Scenario::new();
    scenario.input_amount = AMOUNT_IN - 1;
    scenario.expect_err(IntentSolverError::BridgeAmountBelowMin);
}

/// The second leg: the order must promise the depositor at least the committed
/// destination output. One unit short is refused.
#[test]
fn refuses_an_order_that_promises_less_than_the_committed_output() {
    let mut scenario = Scenario::new();
    scenario.order_tweak = Some(Box::new(|params| {
        params.outputs[0].amount = helpers::be_u256_u128(helpers::CAPTURED_OUTPUT_AMOUNT - 1);
    }));
    scenario.expect_err(IntentSolverError::BridgeOutputBelowMin);
}

/// `min_out_rate` is a floor, not an equality: a route that promises more than
/// the commitment executes, and the surplus is the depositor's.
#[test]
fn accepts_an_order_that_over_delivers() {
    let mut scenario = Scenario::new();
    scenario.order_tweak = Some(Box::new(|params| {
        params.outputs[0].amount = helpers::be_u256_u128(helpers::CAPTURED_OUTPUT_AMOUNT + 1);
    }));
    let (mollusk, ix, accounts, _, custody) = scenario.build();
    let result = mollusk.process_and_validate_instruction(&ix, &accounts, &[Check::success()]);
    let escrow = result
        .resulting_accounts
        .iter()
        .find(|(key, _)| *key == custody)
        .map(|(_, account)| account)
        .expect("custody account");
    assert_eq!(token_amount(&escrow.data), AMOUNT_IN);
}

/// A committed output rate of zero is "no floor", exactly like a zero input
/// share: the program refuses nothing that prepare is responsible for at mint.
#[test]
fn a_zero_output_rate_is_not_refused() {
    let mut scenario = Scenario::new();
    scenario.reference_output = 0;
    let (mollusk, ix, accounts, _, _) = scenario.build();
    mollusk.process_and_validate_instruction(&ix, &accounts, &[Check::success()]);
}

/// An output word wider than `u128` is refused rather than truncated.
#[test]
fn refuses_an_output_amount_beyond_u128_on_the_wire() {
    let mut scenario = Scenario::new();
    scenario.order_tweak = Some(Box::new(|params| {
        params.outputs[0].amount[15] = 1;
    }));
    scenario.expect_err(IntentSolverError::MalformedCarrierData);
}

/// The settler's own refusals for the two deadline rules it enforces and this
/// program does not. Anchor error numbers from the fixture ELF:
/// `TimestampPassed` ("Fill or expiry has passed") and
/// `FillDeadlineAfterExpiry` ("Fill deadline is after expiry").
const SETTLER_TIMESTAMP_PASSED: u32 = 6017;
const SETTLER_FILL_DEADLINE_AFTER_EXPIRY: u32 = 6014;

/// Codes 30 and 31 are reserved: the program binds no fill deadline, so neither
/// may surface.
fn assert_not_a_reserved_deadline_code(result: &ProgramResult) {
    for reserved in [
        IntentSolverError::BridgeDeadlineExpired,
        IntentSolverError::BridgeDeadlineOrder,
    ] {
        assert_ne!(
            *result,
            ProgramResult::Failure(ProgramError::Custom(reserved as u32))
        );
    }
}

/// The program binds the refund horizon, not the fill window: an order whose
/// fill window has closed is forwarded and the settler applies its own window.
/// The pinned outcome is the settler's `TimestampPassed`, observed against the
/// fixture ELF; the CPI fails before any value moves.
#[test]
fn forwards_an_order_whose_fill_window_has_closed_to_the_settler() {
    let mut scenario = Scenario::new();
    scenario.clock = i64::from(CAPTURED_FILL_DEADLINE) + 3600;
    let (mollusk, ix, accounts, _, _) = scenario.build();
    let result = mollusk.process_instruction(&ix, &accounts);
    assert_not_a_reserved_deadline_code(&result.program_result);
    assert_eq!(
        result.program_result,
        ProgramResult::Failure(ProgramError::Custom(SETTLER_TIMESTAMP_PASSED))
    );
}

/// Likewise `fill_deadline > expires`: the program forwards it and the settler
/// refuses it as `FillDeadlineAfterExpiry`.
#[test]
fn forwards_an_order_whose_deadlines_are_inverted_to_the_settler() {
    let mut scenario = Scenario::new();
    scenario.order_tweak = Some(Box::new(|params| {
        params.expires = params.fill_deadline - 1;
    }));
    let (mollusk, ix, accounts, _, _) = scenario.build();
    let result = mollusk.process_instruction(&ix, &accounts);
    assert_not_a_reserved_deadline_code(&result.program_result);
    assert_eq!(
        result.program_result,
        ProgramResult::Failure(ProgramError::Custom(SETTLER_FILL_DEADLINE_AFTER_EXPIRY))
    );
}

/// When the captured order's refund opens, as the decoder reports it: `expires`
/// itself, since the settler's `refund` succeeds from that second on.
const CAPTURED_REFUND_AFTER: i64 = CAPTURED_EXPIRES as i64;

/// The lifiIntents registry horizon, read from the program so the boundary tests
/// follow it; `the_lifi_intents_entry_allows_three_days` pins its value.
fn lifi_refund_horizon() -> i64 {
    use intent_factory::bridge::{carriers::lifi_intents, registered_carrier};
    let entry = registered_carrier(&lifi_intents::PROGRAM_ID).expect("lifiIntents is registered");
    i64::try_from(entry.max_refund_horizon).unwrap()
}

/// One second past the carrier's horizon is refused before the settler runs.
#[test]
fn refuses_an_order_whose_refund_opens_beyond_the_horizon() {
    let mut scenario = Scenario::new();
    scenario.clock = CAPTURED_REFUND_AFTER - lifi_refund_horizon() - 1;
    scenario.expect_err(IntentSolverError::BridgeRefundHorizonTooLong);
}

/// At exactly the horizon the order opens.
#[test]
fn opens_an_order_whose_refund_opens_at_the_horizon() {
    let mut scenario = Scenario::new();
    scenario.clock = CAPTURED_REFUND_AFTER - lifi_refund_horizon();
    let (mollusk, ix, accounts, _, custody) = scenario.build();
    let result = mollusk.process_and_validate_instruction(&ix, &accounts, &[Check::success()]);
    assert_eq!(token_amount(&account_in(&result, &custody).data), AMOUNT_IN);
}

/// An order that would hold the deposit until 2106 is refused, though the
/// settler would open it.
#[test]
fn refuses_an_order_expiring_at_u32_max() {
    let mut scenario = Scenario::new();
    scenario.order_tweak = Some(Box::new(|params| {
        params.expires = u32::MAX;
    }));
    scenario.expect_err(IntentSolverError::BridgeRefundHorizonTooLong);
}

/// The settler's refusal of a `refund` before the order expires, from the
/// fixture ELF: "Expiry has not passed".
const SETTLER_EXPIRY_NOT_PASSED: u32 = 6016;

/// `refund_after` is the first second the settler's permissionless `refund`
/// succeeds, observed against the fixture ELF: a second earlier it refuses, and
/// at `refund_after` it returns the whole input to the vault, where
/// `refund_foreign_bridge` recovers it. A keeper signs and first recreates the
/// vault's ATA, which execution closed, as LiFi's own keeper does.
#[test]
fn the_carriers_refund_opens_at_refund_after() {
    let scenario = Scenario::new();
    let (mut mollusk, ix, accounts, pda, custody) = scenario.build();
    let executed = mollusk.process_and_validate_instruction(&ix, &accounts, &[Check::success()]);

    let pda_ata = derive_associated_token_address(&pda, &scenario.mint, &scenario.token_program);
    let keeper = Pubkey::new_unique();
    let mut state = executed.resulting_accounts.clone();
    for (key, account) in state.iter_mut() {
        if *key == pda_ata {
            *account = token_account(&pda, &scenario.mint, 0, &scenario.token_program);
        }
    }
    state.push((
        keeper,
        Account::new(1_000_000_000, 0, &solana_sdk_ids::system_program::ID),
    ));
    let refund = lifi_refund_ix(
        &keeper,
        &scenario.executor,
        &pda,
        &scenario.mint,
        &scenario.token_program,
        &scenario.open_data(),
    );

    mollusk.sysvars.clock.unix_timestamp = CAPTURED_REFUND_AFTER - 1;
    mollusk.process_and_validate_instruction(
        &refund,
        &state,
        &[Check::err(ProgramError::Custom(SETTLER_EXPIRY_NOT_PASSED))],
    );

    mollusk.sysvars.clock.unix_timestamp = CAPTURED_REFUND_AFTER;
    let refunded = mollusk.process_and_validate_instruction(&refund, &state, &[Check::success()]);
    assert_eq!(
        token_amount(&account_in(&refunded, &pda_ata).data),
        AMOUNT_IN
    );
    assert_eq!(account_in(&refunded, &custody).lamports, 0);
}

#[test]
fn refuses_a_multi_output_order() {
    let mut scenario = Scenario::new();
    scenario.order_tweak = Some(Box::new(|params| {
        let extra = params.outputs[0].clone();
        params.outputs.push(extra);
    }));
    scenario.expect_err(IntentSolverError::MalformedCarrierData);
}

#[test]
fn refuses_an_order_carrying_a_destination_call() {
    let mut scenario = Scenario::new();
    scenario.order_tweak = Some(Box::new(|params| {
        params.outputs[0].callback = vec![0xAB];
    }));
    scenario.expect_err(IntentSolverError::MalformedCarrierData);
}

#[test]
fn refuses_a_foreign_carrier_instruction() {
    let mut scenario = Scenario::new();
    scenario.data_tweak = Some(Box::new(|data| data[0] ^= 0xFF));
    scenario.expect_err(IntentSolverError::UnknownCarrierInstruction);
}

#[test]
fn refuses_trailing_bytes_in_the_carrier_payload() {
    let mut scenario = Scenario::new();
    scenario.data_tweak = Some(Box::new(|data| data.push(0)));
    scenario.expect_err(IntentSolverError::MalformedCarrierData);
}

#[test]
fn refuses_a_sponsor_that_is_not_the_executor() {
    let mut scenario = Scenario::new();
    let stranger = Pubkey::new_unique();
    let (mollusk, _, accounts, pda, _) = scenario.build();
    let _ = (mollusk, accounts, pda);

    // Rebuild with the sponsor slot pointed at a third party: the executor's
    // rent would be paid by — and refunded to — someone else.
    scenario.custody_override = None;
    let pda = scenario.pda_placeholder();
    let open_data = scenario.open_data();
    let order_id = lifi_order_id(&open_data);
    let mut metas = vec![AccountMeta::new_readonly(LIFI_INTENTS_ID, false)];
    let mut inner = lifi_open_cpi_accounts(
        &scenario.executor,
        &pda,
        &scenario.mint,
        &scenario.token_program,
        &order_id,
    );
    inner[0] = AccountMeta::new(stranger, false);
    metas.extend(inner);

    let data = execute_bridge_data(
        0,
        scenario.nonce,
        scenario.rates().0,
        scenario.rates().1,
        &[cpi_block(12, &[(1, 0b11), (2, 0b10)], &open_data)],
    );
    let pda_ata = derive_associated_token_address(&pda, &scenario.mint, &scenario.token_program);
    let custody = lifi_custody_ata(&order_id, &scenario.mint, &scenario.token_program);
    let ix = build_execute_bridge_instruction(
        scenario.program_id,
        scenario.executor,
        pda,
        scenario.funder,
        scenario.token_program,
        pda_ata,
        metas,
        data,
    );

    let mut mollusk = Mollusk::new(&scenario.program_id, "intent_factory");
    mollusk_svm_programs_token::token::add_program(&mut mollusk);
    mollusk_svm_programs_token::associated_token::add_program(&mut mollusk);
    add_settler_program(&mut mollusk);
    mollusk.sysvars.clock.unix_timestamp = scenario.clock;

    let accounts = vec![
        (
            scenario.executor,
            Account::new(1_000_000_000, 0, &solana_sdk_ids::system_program::ID),
        ),
        (pda, Account::default()),
        (scenario.funder, empty_account()),
        mollusk_svm_programs_token::token::keyed_account(),
        (
            pda_ata,
            token_account(
                &pda,
                &scenario.mint,
                scenario.amount_in,
                &scenario.token_program,
            ),
        ),
        (custody, Account::default()),
        settler_keyed_account(),
        (settler_escrow_pda(), settler_escrow_account()),
        (order_context_pda(&order_id), Account::default()),
        (consumed_order_pda(&order_id), Account::default()),
        (
            scenario.mint,
            mint_account(DECIMALS, &scenario.token_program),
        ),
        mollusk_svm_programs_token::associated_token::keyed_account(),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
        (stranger, empty_account()),
    ];

    mollusk.process_and_validate_instruction(
        &ix,
        &accounts,
        &[Check::err(ProgramError::Custom(
            IntentSolverError::CarrierAccountMismatch as u32,
        ))],
    );
}

/// `open` takes exactly eleven accounts, and the count is the decoder's to check:
/// a carrier CPI with one account too few or one too many is refused before
/// anything is invoked. The carrier block's account count sits right after the
/// 35-byte prefix.
#[test]
fn refuses_a_carrier_cpi_without_exactly_eleven_accounts() {
    let (mollusk, mut ix, accounts, _, _) = Scenario::new().build();
    ix.data[35] = 11;
    ix.accounts.pop();
    mollusk.process_and_validate_instruction(
        &ix,
        &accounts,
        &[Check::err(ProgramError::Custom(
            IntentSolverError::CarrierAccountMismatch as u32,
        ))],
    );

    let (mollusk, mut ix, mut accounts, _, _) = Scenario::new().build();
    let extra = Pubkey::new_unique();
    ix.data[35] = 13;
    ix.accounts.push(AccountMeta::new_readonly(extra, false));
    accounts.push((extra, empty_account()));
    mollusk.process_and_validate_instruction(
        &ix,
        &accounts,
        &[Check::err(ProgramError::Custom(
            IntentSolverError::CarrierAccountMismatch as u32,
        ))],
    );
}

// ---------------------------------------------------------------------------
// Custody
// ---------------------------------------------------------------------------

/// Custody is the carrier's own account, re-derived from the order bytes, so
/// substituting the account at that slot is refused before a single lamport
/// moves. The caller has no account to point elsewhere.
#[test]
fn refuses_a_substituted_custody_account() {
    let mut scenario = Scenario::new();
    scenario.custody_override = Some(Pubkey::new_unique());
    scenario.expect_err(IntentSolverError::CustodyAccountMismatch);
}

// ---------------------------------------------------------------------------
// CPI-section shape
// ---------------------------------------------------------------------------

#[test]
fn refuses_a_batch_with_no_carrier() {
    let mut scenario = Scenario::new();
    scenario.drop_carrier = true;
    scenario.extra_cpi = Some((
        cpi_block(1, &[], &[]),
        vec![AccountMeta::new_readonly(
            solana_sdk_ids::system_program::ID,
            false,
        )],
    ));
    scenario.expect_err(IntentSolverError::NoCarrierCpi);
}

#[test]
fn refuses_a_batch_with_two_carriers() {
    let mut scenario = Scenario::new();
    let pda = scenario.pda_placeholder();
    let open_data = scenario.open_data();
    let order_id = lifi_order_id(&open_data);
    let mut metas = vec![AccountMeta::new_readonly(LIFI_INTENTS_ID, false)];
    metas.extend(lifi_open_cpi_accounts(
        &scenario.executor,
        &pda,
        &scenario.mint,
        &scenario.token_program,
        &order_id,
    ));
    scenario.extra_cpi = Some((cpi_block(12, &[(1, 0b11), (2, 0b10)], &open_data), metas));
    scenario.expect_err(IntentSolverError::MultipleCarrierCpis);
}

#[test]
fn refuses_trailing_bytes_after_the_cpi_section() {
    let mut scenario = Scenario::new();
    scenario.data_tail = vec![0u8];
    scenario.expect_program_err(ProgramError::InvalidInstructionData);
}

// ---------------------------------------------------------------------------
// Prefix
// ---------------------------------------------------------------------------

#[test]
fn refuses_an_unknown_flag_bit() {
    let mut scenario = Scenario::new();
    scenario.flags = 0x02;
    scenario.expect_err(IntentSolverError::InvalidBridgeFlags);
}

// ---------------------------------------------------------------------------
// Source path: variant 3 is SPL-only
// ---------------------------------------------------------------------------

/// The header a native-SOL caller would build: `from_program = System`, no
/// `pda_ata`, CPI slices from index 4. Refused at step 3, before the CPI
/// section is scanned: the carrier data also carries a corrupted discriminator,
/// which would have surfaced as `UnknownCarrierInstruction` had the source
/// check let the header through.
#[test]
fn refuses_a_native_sol_source_header() {
    let mut scenario = Scenario::new();
    scenario.data_tweak = Some(Box::new(|data| data[0] ^= 0xFF));
    let (mollusk, mut ix, accounts, _, _) = scenario.build();
    ix.accounts[3] = AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false);
    ix.accounts.remove(4);
    mollusk.process_and_validate_instruction(
        &ix,
        &accounts,
        &[Check::err(ProgramError::Custom(
            IntentSolverError::WrongTokenProgram as u32,
        ))],
    );
}

/// Any other program in the slot is refused identically; the SPL layout is kept.
#[test]
fn refuses_a_from_program_that_is_not_a_token_program() {
    let (mollusk, mut ix, accounts, _, _) = Scenario::new().build();
    ix.accounts[3] =
        AccountMeta::new_readonly(mollusk_svm_programs_token::associated_token::ID, false);
    mollusk.process_and_validate_instruction(
        &ix,
        &accounts,
        &[Check::err(ProgramError::Custom(
            IntentSolverError::WrongTokenProgram as u32,
        ))],
    );
}

// ---------------------------------------------------------------------------
// Proportional floors: the deposit sets the scale
// ---------------------------------------------------------------------------

/// The captured route's post-fee input. With `AMOUNT_IN` as the reference deposit
/// it mints `min_in_rate = 0.9975 · 1e18` and
/// `min_out_rate = floor(19_932_910 · 1e18 / 19_950_000)`.
const REFERENCE_INPUT: u64 = AMOUNT_IN - 50_000;
/// A deposit a quarter larger than the reference.
const LARGER_DEPOSIT: u64 = 25_000_000;
/// `ceil(25_000_000 · 0.9975)`: the least the carrier may pull from it.
const PROPORTIONAL_PULL: u64 = 24_937_500;
/// `ceil(24_937_500 · min_out_rate / 1e18)`: the least it may promise for that pull.
const PROPORTIONAL_OUTPUT: u128 = 24_916_138;

/// A vault funded above the reference, under the captured rates.
fn larger_deposit() -> Scenario {
    let mut scenario = Scenario::new();
    scenario.reference_input = REFERENCE_INPUT;
    scenario.amount_in = LARGER_DEPOSIT;
    scenario
}

/// Appends LiFi's fee `TransferChecked` as a companion CPI so the vault drains
/// exactly; returns the fee ATA the caller must add to the account set.
fn add_fee_leg(scenario: &mut Scenario, fee: u64) -> Pubkey {
    let fee_ata = Pubkey::new_unique();
    let pda = scenario.pda_placeholder();
    let pda_ata = derive_associated_token_address(&pda, &scenario.mint, &scenario.token_program);
    // `TransferChecked`: amount, decimals; authority is the PDA at slice index 4.
    let mut fee_data = vec![12u8];
    fee_data.extend_from_slice(&fee.to_le_bytes());
    fee_data.push(DECIMALS);
    scenario.extra_cpi = Some((
        cpi_block(5, &[(4, 0b10)], &fee_data),
        vec![
            AccountMeta::new_readonly(scenario.token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new_readonly(scenario.mint, false),
            AccountMeta::new(fee_ata, false),
            AccountMeta::new_readonly(pda, false),
        ],
    ));
    fee_ata
}

fn account_in<'a>(result: &'a InstructionResult, key: &Pubkey) -> &'a Account {
    result
        .resulting_accounts
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, a)| a)
        .expect("account in result")
}

/// The surplus-extraction attack: the vault holds more than the reference, the
/// carrier pulls only the reference-level amount, and the rest would leave as
/// "fees". The committed share refuses it before any CPI runs.
#[test]
fn a_larger_deposit_raises_the_input_floor() {
    let mut scenario = larger_deposit();
    scenario.input_amount = REFERENCE_INPUT;
    scenario.expect_err(IntentSolverError::BridgeAmountBelowMin);
}

/// One unit under the proportional pull is still short.
#[test]
fn the_proportional_pull_is_exact() {
    let mut scenario = larger_deposit();
    scenario.input_amount = PROPORTIONAL_PULL - 1;
    scenario.expect_err(IntentSolverError::BridgeAmountBelowMin);
}

/// The honest route for the larger deposit: the carrier pulls its share, the
/// fee leg takes the rest so the vault drains, and the order promises the
/// proportional output. Custody receives exactly the declared pull.
#[test]
fn a_larger_deposit_executes_with_a_proportional_pull() {
    const FEE: u64 = LARGER_DEPOSIT - PROPORTIONAL_PULL;
    let mut scenario = larger_deposit();
    scenario.input_amount = PROPORTIONAL_PULL;
    scenario.order_tweak = Some(Box::new(|params| {
        params.outputs[0].amount = helpers::be_u256_u128(PROPORTIONAL_OUTPUT);
    }));
    let fee_ata = add_fee_leg(&mut scenario, FEE);

    let (mollusk, ix, mut accounts, _, custody) = scenario.build();
    accounts.push((
        fee_ata,
        token_account(
            &Pubkey::new_unique(),
            &scenario.mint,
            0,
            &scenario.token_program,
        ),
    ));
    let result = mollusk.process_and_validate_instruction(&ix, &accounts, &[Check::success()]);
    assert_eq!(
        token_amount(&account_in(&result, &custody).data),
        PROPORTIONAL_PULL
    );
    assert_eq!(token_amount(&account_in(&result, &fee_ata).data), FEE);
}

/// The second leg scales too: for the proportional pull, one unit under the
/// proportional output — and the reference-level output in particular — is
/// refused. No fee leg is needed: the refusal precedes every CPI.
#[test]
fn a_larger_deposit_raises_the_output_floor() {
    for short in [PROPORTIONAL_OUTPUT - 1, helpers::CAPTURED_OUTPUT_AMOUNT] {
        let mut scenario = larger_deposit();
        scenario.input_amount = PROPORTIONAL_PULL;
        scenario.order_tweak = Some(Box::new(move |params| {
            params.outputs[0].amount = helpers::be_u256_u128(short);
        }));
        scenario.expect_err(IntentSolverError::BridgeOutputBelowMin);
    }
}

/// A zero input share is "no floor" for the pull…
#[test]
fn a_zero_input_share_is_not_refused() {
    let mut scenario = Scenario::new();
    scenario.reference_input = 0;
    scenario.reference_output = 0;
    let (mollusk, ix, accounts, _, _) = scenario.build();
    mollusk.process_and_validate_instruction(&ix, &accounts, &[Check::success()]);
}

/// …but a zero pull is refused even then: an empty order binds nothing.
#[test]
fn refuses_a_zero_pull() {
    let mut scenario = Scenario::new();
    scenario.reference_input = 0;
    scenario.reference_output = 0;
    scenario.input_amount = 0;
    scenario.expect_err(IntentSolverError::BridgeAmountBelowMin);
}

// ---------------------------------------------------------------------------
// Trust roots
// ---------------------------------------------------------------------------

/// The oracle triple is pinned in the lifiIntents arm: an order naming another
/// input oracle, output oracle or output settler is refused while the carrier
/// bytes are decoded, before any CPI runs.
#[test]
fn refuses_an_order_naming_another_trust_root() {
    fn refuses(tweak: impl Fn(&mut OpenParams) + 'static) {
        let mut scenario = Scenario::new();
        scenario.order_tweak = Some(Box::new(tweak));
        scenario.expect_err(IntentSolverError::CarrierDataMismatch);
    }
    refuses(|params| params.input_oracle = Pubkey::new_unique());
    refuses(|params| params.outputs[0].oracle = [0xEE; 32]);
    refuses(|params| params.outputs[0].settler = [0xEE; 32]);
}

/// `outputs[0].context` must be empty or the 37-byte exclusive-filler shape.
#[test]
fn refuses_a_context_that_is_not_the_exclusive_filler_shape() {
    let mut scenario = Scenario::new();
    scenario.order_tweak = Some(Box::new(|params| {
        params.outputs[0].context = vec![0xE1; 37]
    }));
    scenario.expect_err(IntentSolverError::MalformedCarrierData);
}

// ---------------------------------------------------------------------------
// Header, signer and framing
// ---------------------------------------------------------------------------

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

/// The executor is the one signer `execute_bridge` requires.
#[test]
fn refuses_an_executor_that_did_not_sign() {
    let scenario = Scenario::new();
    let (mollusk, mut ix, accounts, _, _) = scenario.build();
    ix.accounts[0] = AccountMeta::new(scenario.executor, false);
    mollusk.process_and_validate_instruction(
        &ix,
        &accounts,
        &[Check::err(ProgramError::MissingRequiredSignature)],
    );
}

/// Every prefix of the account list is refused with the same error: the header,
/// the source ATA and each CPI slice are read before anything is checked
/// against them.
#[test]
fn refuses_every_short_account_list() {
    let (mollusk, ix, accounts, _, _) = Scenario::new().build();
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

/// Every truncation of the instruction data is refused as short data: each read
/// is bounds-checked, and the CPI section must end exactly where the data does.
#[test]
fn refuses_every_truncation() {
    let (mollusk, ix, accounts, _, _) = Scenario::new().build();
    for width in 1..ix.data.len() {
        let mut short = ix.clone();
        short.data.truncate(width);
        assert_refused(
            &mollusk,
            &short,
            &accounts,
            IntentSolverError::InsufficientData,
        );
    }
}

/// `cpi_count` must be in `1..=16`, as in `execute`. It sits after the variant
/// byte and the 33-byte head.
#[test]
fn refuses_a_cpi_count_of_zero_or_above_the_cap() {
    for count in [0u8, 17] {
        let (mollusk, mut ix, accounts, _, _) = Scenario::new().build();
        ix.data[34] = count;
        assert_refused(&mollusk, &ix, &accounts, IntentSolverError::InvalidCpiCount);
    }
}

/// An override naming a slot past its block's account count is refused while
/// the section is framed, before any account is bound.
#[test]
fn refuses_an_override_outside_its_block() {
    let mut scenario = Scenario::new();
    let callee = Pubkey::new_unique();
    let target = Pubkey::new_unique();
    scenario.extra_cpi = Some((
        cpi_block(2, &[(2, 0b00)], &[]),
        vec![
            AccountMeta::new_readonly(callee, false),
            AccountMeta::new_readonly(target, false),
        ],
    ));
    let (mollusk, ix, mut accounts, _, _) = scenario.build();
    accounts.push((callee, empty_account()));
    accounts.push((target, empty_account()));
    assert_refused(
        &mollusk,
        &ix,
        &accounts,
        IntentSolverError::InvalidCpiAccountSpec,
    );
}

// ---------------------------------------------------------------------------
// Custody check: what the CPIs actually did
// ---------------------------------------------------------------------------

/// A PDA-signed `TransferChecked` of `amount` from the vault to `to`, as a
/// companion CPI block plus its accounts.
fn transfer_leg(scenario: &Scenario, amount: u64, to: Pubkey) -> (Vec<u8>, Vec<AccountMeta>) {
    let pda = scenario.pda_placeholder();
    let pda_ata = derive_associated_token_address(&pda, &scenario.mint, &scenario.token_program);
    let mut data = vec![12u8];
    data.extend_from_slice(&amount.to_le_bytes());
    data.push(DECIMALS);
    (
        cpi_block(5, &[(4, 0b10)], &data),
        vec![
            AccountMeta::new_readonly(scenario.token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new_readonly(scenario.mint, false),
            AccountMeta::new(to, false),
            AccountMeta::new_readonly(pda, false),
        ],
    )
}

/// The order clears the input floor but pulls less than the vault holds, and no
/// fee leg takes the rest: the vault must be empty after the CPIs.
#[test]
fn refuses_a_route_that_leaves_tokens_on_the_source_ata() {
    const FEE: u64 = 50_000;
    let mut scenario = Scenario::new();
    scenario.input_amount = AMOUNT_IN - FEE;
    scenario.reference_input = AMOUNT_IN - FEE;
    scenario.expect_err(IntentSolverError::FromAtaNotEmpty);
}

/// The documented dust limitation: one lamport on the PDA, which no route CPI
/// moves, refuses the execution. Variant 4's SOL path recovers it.
#[test]
fn refuses_lamports_left_on_the_pda() {
    let mut scenario = Scenario::new();
    scenario.pda_lamports = 1;
    scenario.expect_err(IntentSolverError::SolSourcePdaNotDrained);
}

/// Custody must receive exactly what the carrier instruction declared. A
/// companion CPI that tops custody up after the `open` makes the delta differ
/// from the bound input, and the execution is refused.
#[test]
fn refuses_custody_receiving_more_than_the_order_declares() {
    const FEE: u64 = 50_000;
    let mut scenario = Scenario::new();
    scenario.input_amount = AMOUNT_IN - FEE;
    scenario.reference_input = AMOUNT_IN - FEE;
    let custody = lifi_custody_ata(
        &lifi_order_id(&scenario.open_data()),
        &scenario.mint,
        &scenario.token_program,
    );
    scenario.extra_cpi = Some(transfer_leg(&scenario, FEE, custody));
    scenario.expect_err(IntentSolverError::CustodyDeltaMismatch);
}

// ---------------------------------------------------------------------------
// CPI sandbox: execute's rules at variant 3's own call sites
// ---------------------------------------------------------------------------

/// A companion CPI back into this program is refused before anything is invoked.
#[test]
fn refuses_a_cpi_into_this_program() {
    let mut scenario = Scenario::new();
    scenario.extra_cpi = Some((
        cpi_block(1, &[], &[]),
        vec![AccountMeta::new_readonly(scenario.program_id, false)],
    ));
    scenario.expect_err(IntentSolverError::CpiToSelfNotAllowed);
}

/// No companion CPI may reach a loader, which could deploy, upgrade or close
/// programs with the PDA's signature.
#[test]
fn refuses_a_cpi_into_a_loader() {
    for loader in [
        solana_sdk_ids::bpf_loader::ID,
        solana_sdk_ids::bpf_loader_upgradeable::ID,
        solana_sdk_ids::bpf_loader_deprecated::ID,
        solana_sdk_ids::loader_v4::ID,
    ] {
        let mut scenario = Scenario::new();
        scenario.extra_cpi = Some((
            cpi_block(1, &[], &[]),
            vec![AccountMeta::new_readonly(loader, false)],
        ));
        let (mollusk, ix, mut accounts, _, _) = scenario.build();
        accounts.push((loader, empty_account()));
        assert_refused(
            &mollusk,
            &ix,
            &accounts,
            IntentSolverError::CpiProgramDenied,
        );
    }
}

/// An override may make only the PDA or the executor a signer of an inner
/// instruction. The check runs as each block is invoked, so the carrier's
/// `open` has already run when the companion is refused, and the whole
/// instruction reverts.
#[test]
fn refuses_an_inner_signer_other_than_the_pda_or_executor() {
    let mut scenario = Scenario::new();
    let callee = Pubkey::new_unique();
    let stranger = Pubkey::new_unique();
    scenario.extra_cpi = Some((
        cpi_block(2, &[(1, 0b10)], &[]),
        vec![
            AccountMeta::new_readonly(callee, false),
            AccountMeta::new_readonly(stranger, false),
        ],
    ));
    let (mollusk, ix, mut accounts, _, _) = scenario.build();
    accounts.push((callee, empty_account()));
    accounts.push((stranger, empty_account()));
    assert_refused(
        &mollusk,
        &ix,
        &accounts,
        IntentSolverError::InnerSignerNotAllowed,
    );
}

/// An override may not make writable an account the caller passed read-only.
#[test]
fn refuses_a_writable_escalation() {
    let mut scenario = Scenario::new();
    let callee = Pubkey::new_unique();
    let target = Pubkey::new_unique();
    scenario.extra_cpi = Some((
        cpi_block(2, &[(1, 0b01)], &[]),
        vec![
            AccountMeta::new_readonly(callee, false),
            AccountMeta::new_readonly(target, false),
        ],
    ));
    let (mollusk, ix, mut accounts, _, _) = scenario.build();
    accounts.push((callee, empty_account()));
    accounts.push((target, empty_account()));
    assert_refused(
        &mollusk,
        &ix,
        &accounts,
        IntentSolverError::WritableEscalationNotAllowed,
    );
}

// ---------------------------------------------------------------------------
// Replay
// ---------------------------------------------------------------------------

/// After an execution the source ATA is closed, so the same instruction finds
/// no source account to draw from.
#[test]
fn refuses_a_second_execution_of_the_same_vault() {
    let (mollusk, ix, accounts, _, _) = Scenario::new().build();
    let first = mollusk.process_and_validate_instruction(&ix, &accounts, &[Check::success()]);
    assert_refused(
        &mollusk,
        &ix,
        &first.resulting_accounts,
        IntentSolverError::InvalidSourceAta,
    );
}

/// The System program's `AccountAlreadyInUse`, which the settler's `init`
/// surfaces when an order's accounts already exist.
const SYSTEM_ACCOUNT_ALREADY_IN_USE: u32 = 0;

/// Re-funding the vault does not let the same order run again: the settler
/// records every order it opens and refuses to open one twice. Code 0 is the
/// System program's, from the settler's `init`, and not this program's
/// `InvalidPda` (also 0): the identical instruction derived the same address one
/// call earlier.
#[test]
fn the_same_order_cannot_be_opened_twice() {
    let scenario = Scenario::new();
    let (mollusk, ix, accounts, pda, _) = scenario.build();
    let first = mollusk.process_and_validate_instruction(&ix, &accounts, &[Check::success()]);

    let pda_ata = derive_associated_token_address(&pda, &scenario.mint, &scenario.token_program);
    let mut refunded = first.resulting_accounts.clone();
    for (key, account) in refunded.iter_mut() {
        if *key == pda_ata {
            *account = token_account(&pda, &scenario.mint, AMOUNT_IN, &scenario.token_program);
        }
    }
    mollusk.process_and_validate_instruction(
        &ix,
        &refunded,
        &[Check::err(ProgramError::Custom(
            SYSTEM_ACCOUNT_ALREADY_IN_USE,
        ))],
    );
}

// ---------------------------------------------------------------------------
// Execution shapes
// ---------------------------------------------------------------------------

/// A perpetual intent hashes no nonce, and executes like a nonced one.
#[test]
fn a_perpetual_intent_executes() {
    let mut scenario = Scenario::new();
    scenario.flags = 1;
    scenario.nonce = 0;
    let (mollusk, ix, accounts, _, custody) = scenario.build();
    let result = mollusk.process_and_validate_instruction(&ix, &accounts, &[Check::success()]);
    assert_eq!(token_amount(&account_in(&result, &custody).data), AMOUNT_IN);
}

/// The production order: LiFi's fee leg runs first and the carrier second, so
/// the carrier is block 1. The scan locates it wherever it sits.
#[test]
fn executes_with_the_fee_leg_ahead_of_the_carrier() {
    const FEE: u64 = 50_000;
    let mut scenario = Scenario::new();
    scenario.input_amount = AMOUNT_IN - FEE;
    scenario.reference_input = AMOUNT_IN - FEE;
    let fee_ata = Pubkey::new_unique();
    scenario.extra_cpi_before = Some(transfer_leg(&scenario, FEE, fee_ata));

    let (mollusk, ix, mut accounts, _, custody) = scenario.build();
    accounts.push((
        fee_ata,
        token_account(
            &Pubkey::new_unique(),
            &scenario.mint,
            0,
            &scenario.token_program,
        ),
    ));
    let result = mollusk.process_and_validate_instruction(&ix, &accounts, &[Check::success()]);
    assert_eq!(
        token_amount(&account_in(&result, &custody).data),
        AMOUNT_IN - FEE
    );
    assert_eq!(token_amount(&account_in(&result, &fee_ata).data), FEE);
}

/// The README's second recovery case. After `execute_bridge` has closed the
/// source ATA, the carrier can refund the order to the PDA: its keeper recreates
/// `ATA(pda, mint)` and returns the input there. Only `refund_foreign_bridge`
/// reaches those tokens, from the same commitment the execution proved.
#[test]
fn a_carrier_refund_after_execution_is_recoverable() {
    let scenario = Scenario::new();
    let (mut mollusk, ix, accounts, pda, _) = scenario.build();
    let executed = mollusk.process_and_validate_instruction(&ix, &accounts, &[Check::success()]);

    let pda_ata = derive_associated_token_address(&pda, &scenario.mint, &scenario.token_program);
    let funder_ata =
        derive_associated_token_address(&scenario.funder, &scenario.mint, &scenario.token_program);
    let mut refunded = executed.resulting_accounts.clone();
    for (key, account) in refunded.iter_mut() {
        if *key == pda_ata {
            *account = token_account(&pda, &scenario.mint, AMOUNT_IN, &scenario.token_program);
        }
    }
    refunded.push((funder_ata, Account::default()));
    refunded.push(memo_keyed_account());
    add_memo_program(&mut mollusk);

    let terms =
        OpenParams::captured(Pubkey::default(), scenario.mint, scenario.input_amount).terms();
    let (min_in_rate, min_out_rate) = scenario.rates();
    let recover = build_refund_foreign_bridge_spl_instruction(
        scenario.program_id,
        scenario.executor,
        pda,
        scenario.funder,
        scenario.token_program,
        pda_ata,
        funder_ata,
        scenario.mint,
        true,
        false,
        true,
        refund_foreign_bridge_payload(
            scenario.flags,
            scenario.nonce,
            min_in_rate,
            min_out_rate,
            &scenario.mint,
            &terms,
        ),
    );
    let result = mollusk.process_and_validate_instruction(&recover, &refunded, &[Check::success()]);
    assert_eq!(
        token_amount(&account_in(&result, &funder_ata).data),
        AMOUNT_IN
    );
    let source = account_in(&result, &pda_ata);
    assert_eq!(source.lamports, 0);
    assert!(source.data.is_empty());
}

// ---------------------------------------------------------------------------
// Token-2022 sources
// ---------------------------------------------------------------------------

/// A Token-2022 source runs through the real settler like an SPL Token one.
#[test]
fn executes_a_token_2022_source() {
    let scenario = Scenario::token_2022();
    let (mollusk, ix, accounts, pda, custody) = scenario.build();
    let result = mollusk.process_and_validate_instruction(&ix, &accounts, &[Check::success()]);
    assert_eq!(token_amount(&account_in(&result, &custody).data), AMOUNT_IN);
    let pda_ata = derive_associated_token_address(&pda, &scenario.mint, &scenario.token_program);
    let source = account_in(&result, &pda_ata);
    assert_eq!(source.lamports, 0);
    assert!(source.data.is_empty());
}

/// A transfer-fee mint credits custody the order's input minus the fee, so the
/// custody check refuses the execution (README, "What v2 does not support").
/// Such a deposit leaves through `refund_foreign_bridge`, with a harvest.
#[test]
fn a_transfer_fee_mint_source_cannot_execute() {
    let mut scenario = Scenario::token_2022();
    scenario.mint_override = Some(transfer_fee_mint(DECIMALS, AMOUNT_IN, 100, u64::MAX));
    let mint = scenario.mint;
    scenario.vault_override = Some(Box::new(move |pda| {
        token_2022_account(
            pda,
            &mint,
            AMOUNT_IN,
            &[
                TokenAccountExtension::TransferFeeAmount(TransferFeeAmount {
                    withheld_amount: 0.into(),
                }),
                TokenAccountExtension::ImmutableOwner,
            ],
        )
    }));
    scenario.expect_err(IntentSolverError::CustodyDeltaMismatch);
}

/// A transfer-hook mint cannot leave the vault through the carrier either: the
/// settler's `open` passes a fixed account list, so Token-2022 cannot invoke the
/// hook and refuses the transfer.
#[test]
fn a_transfer_hook_mint_source_reverts() {
    let mut scenario = Scenario::token_2022();
    scenario.mint_override = Some(transfer_hook_mint(
        DECIMALS,
        AMOUNT_IN,
        &Pubkey::new_unique(),
    ));
    let mint = scenario.mint;
    scenario.vault_override = Some(Box::new(move |pda| {
        token_2022_account(
            pda,
            &mint,
            AMOUNT_IN,
            &[
                TokenAccountExtension::TransferHookAccount(TransferHookAccount {
                    transferring: false.into(),
                }),
                TokenAccountExtension::ImmutableOwner,
            ],
        )
    }));
    scenario.expect_program_err(ProgramError::NotEnoughAccountKeys);
}
