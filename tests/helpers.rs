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

// ============================================================================
// execute_bridge (variant 3) — cross-chain intents
// ============================================================================

use intent_factory::bridge::commitment::{commit_v2, Terms};
use intent_factory::bridge::lifi_intents::{
    OPEN_DISCRIMINATOR, ORDER_CONTEXT_SEED, PROGRAM_ID as LIFI_INTENTS_PROGRAM_ID,
    SOLANA_ORIGIN_CHAIN_ID,
};
use intent_factory::bridge::ratio::RATE_SCALE;

/// The lifiIntents `InputSettlerEscrow`, as a `Pubkey` for the harness.
pub const LIFI_INTENTS_ID: Pubkey = Pubkey::new_from_array([
    0x05, 0x0c, 0xae, 0x5a, 0xd2, 0x86, 0xa6, 0xa6, 0x22, 0x7a, 0x55, 0xfd, 0x65, 0x0d, 0x63, 0xa3,
    0xec, 0xcc, 0x86, 0x6d, 0x6c, 0x29, 0x3c, 0x94, 0xb8, 0x78, 0x39, 0xe5, 0xcb, 0x6d, 0xba, 0x86,
]);

/// The settler's mainnet ELF, dumped from `LiFiRp8R…` (see
/// `tests/fixtures/README.md`). Tests run against the real program so a layout
/// or account-constraint change upstream fails here rather than on a funded
/// bundle.
pub const SETTLER_ELF: &[u8] = include_bytes!("fixtures/lifi_intents_settler.so");

/// The captured `open` instruction data of a live sponsored PDA-source route.
pub const FIXTURE_OPEN: &[u8] = include_bytes!("fixtures/lifi_intents_open_sponsored.bin");

pub fn add_settler_program(mollusk: &mut Mollusk) {
    mollusk.add_program_with_loader_and_elf(
        &LIFI_INTENTS_ID,
        &mollusk_svm::program::loader_keys::LOADER_V3,
        SETTLER_ELF,
    );
}

pub fn settler_keyed_account() -> (Pubkey, Account) {
    assert_eq!(
        LIFI_INTENTS_ID.to_bytes(),
        *LIFI_INTENTS_PROGRAM_ID.as_array(),
        "harness settler id drifted from the program's lifi_intents::PROGRAM_ID",
    );
    (
        LIFI_INTENTS_ID,
        mollusk_svm::program::create_program_account_loader_v3(&LIFI_INTENTS_ID),
    )
}

/// `PDA(["input_settler_escrow"], settler)` — the settler's config account.
pub fn settler_escrow_pda() -> Pubkey {
    Pubkey::find_program_address(&[b"input_settler_escrow"], &LIFI_INTENTS_ID).0
}

/// The settler's 25-byte config account, captured from mainnet
/// (`Cj3mSoPJtgi5bubC9rLz8oM1DuXoJj97RMw1uC6ev9zm`): an 8-byte discriminator,
/// the origin chain id as a `u128`, and the PDA bump.
pub fn settler_escrow_account() -> Account {
    let mut data = vec![0u8; 25];
    data[..8].copy_from_slice(&[0x55, 0x70, 0xa2, 0xd7, 0x16, 0x0d, 0x10, 0x48]);
    data[8..24].copy_from_slice(&SOLANA_ORIGIN_CHAIN_ID.to_le_bytes());
    data[24] = Pubkey::find_program_address(&[b"input_settler_escrow"], &LIFI_INTENTS_ID).1;
    Account {
        lamports: 1_064_880,
        data,
        owner: LIFI_INTENTS_ID,
        executable: false,
        rent_epoch: 0,
    }
}

/// One `MandateOutput` of a `StandardOrder`.
#[derive(Clone)]
pub struct OutputSpec {
    pub oracle: [u8; 32],
    pub settler: [u8; 32],
    pub chain_id: [u8; 32],
    pub token: [u8; 32],
    pub amount: [u8; 32],
    pub recipient: [u8; 32],
    pub callback: Vec<u8>,
    pub context: Vec<u8>,
}

/// A `StandardOrder`, defaulted to the captured route so a test only states the
/// field it is exercising.
#[derive(Clone)]
pub struct OpenParams {
    pub user: Pubkey,
    pub nonce: u128,
    pub origin_chain_id: u128,
    pub expires: u32,
    pub fill_deadline: u32,
    pub input_oracle: Pubkey,
    pub input_token: Pubkey,
    pub input_amount: u64,
    pub outputs: Vec<OutputSpec>,
}

/// Right-aligns a 20-byte EVM address in a 32-byte word.
pub fn evm_word(addr: [u8; 20]) -> [u8; 32] {
    let mut word = [0u8; 32];
    word[12..].copy_from_slice(&addr);
    word
}

/// A 32-byte big-endian `u256`, the way the carrier encodes chain ids.
pub fn be_u256(value: u64) -> [u8; 32] {
    let mut word = [0u8; 32];
    word[24..].copy_from_slice(&value.to_be_bytes());
    word
}

/// A 32-byte big-endian `u256` from a `u128`, the way the carrier encodes amounts.
pub fn be_u256_u128(value: u128) -> [u8; 32] {
    let mut word = [0u8; 32];
    word[16..].copy_from_slice(&value.to_be_bytes());
    word
}

/// Base USDC, the destination token of the captured route.
pub const CAPTURED_DEST_TOKEN: [u8; 20] = [
    0x83, 0x35, 0x89, 0xfc, 0xd6, 0xed, 0xb6, 0xe0, 0x8f, 0x4c, 0x7c, 0x32, 0xd4, 0xf7, 0x1b, 0x54,
    0xbd, 0xa0, 0x29, 0x13,
];

/// The EVM recipient of the captured route.
pub const CAPTURED_RECIPIENT: [u8; 20] = [
    0x55, 0x20, 0x08, 0xc0, 0xf6, 0x87, 0x0c, 0x2f, 0x77, 0xe5, 0xcc, 0x1d, 0x2e, 0xb9, 0xbd, 0xff,
    0x03, 0xe3, 0x0e, 0xa0,
];

pub const CAPTURED_EXPIRES: u32 = 1_789_755_579;
pub const CAPTURED_FILL_DEADLINE: u32 = 1_789_589_979;
pub const CAPTURED_DEST_CHAIN: u64 = 8453;
pub const CAPTURED_INPUT_AMOUNT: u64 = 19_950_000;
/// `outputs[0].amount` of the captured route (`FIXTURE_OPEN[284..316]`): the
/// quote's `toAmountMin`, and the default committed output floor in tests.
pub const CAPTURED_OUTPUT_AMOUNT: u128 = 19_932_910;

impl OpenParams {
    /// The captured route with `user`, `input_token` and `input_amount` swapped
    /// for the ones a test actually funds. Every other field — oracles, settler,
    /// the exclusive-solver context — is the capture's, so the real settler sees
    /// the shape it saw on mainnet.
    pub fn captured(user: Pubkey, input_token: Pubkey, input_amount: u64) -> Self {
        let mut oracle = [0u8; 32];
        oracle.copy_from_slice(&FIXTURE_OPEN[156..188]);
        let mut settler = [0u8; 32];
        settler.copy_from_slice(&FIXTURE_OPEN[188..220]);
        let mut output_amount = [0u8; 32];
        output_amount.copy_from_slice(&FIXTURE_OPEN[284..316]);
        let mut input_oracle = [0u8; 32];
        input_oracle.copy_from_slice(&FIXTURE_OPEN[80..112]);

        Self {
            user,
            nonce: 2_935_707_422,
            origin_chain_id: SOLANA_ORIGIN_CHAIN_ID,
            expires: CAPTURED_EXPIRES,
            fill_deadline: CAPTURED_FILL_DEADLINE,
            input_oracle: Pubkey::new_from_array(input_oracle),
            input_token,
            input_amount,
            outputs: vec![OutputSpec {
                oracle,
                settler,
                chain_id: be_u256(CAPTURED_DEST_CHAIN),
                token: evm_word(CAPTURED_DEST_TOKEN),
                amount: output_amount,
                recipient: evm_word(CAPTURED_RECIPIENT),
                callback: Vec::new(),
                context: FIXTURE_OPEN[356..393].to_vec(),
            }],
        }
    }

    /// The terms this order commits the deposit address to.
    pub fn terms(&self) -> Terms {
        let output = &self.outputs[0];
        let mut chain = [0u8; 8];
        chain.copy_from_slice(&output.chain_id[24..]);
        Terms {
            dest_chain_id: u64::from_be_bytes(chain),
            recipient: output.recipient,
            dest_token: output.token,
        }
    }
}

/// Borsh-encodes `open(order)`, discriminator included.
pub fn lifi_open_data(params: &OpenParams) -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(&OPEN_DISCRIMINATOR);
    data.extend_from_slice(&params.user.to_bytes());
    data.extend_from_slice(&params.nonce.to_le_bytes());
    data.extend_from_slice(&params.origin_chain_id.to_le_bytes());
    data.extend_from_slice(&params.expires.to_le_bytes());
    data.extend_from_slice(&params.fill_deadline.to_le_bytes());
    data.extend_from_slice(&params.input_oracle.to_bytes());
    data.extend_from_slice(&params.input_token.to_bytes());
    data.extend_from_slice(&params.input_amount.to_le_bytes());
    data.extend_from_slice(&(params.outputs.len() as u32).to_le_bytes());
    for output in &params.outputs {
        data.extend_from_slice(&output.oracle);
        data.extend_from_slice(&output.settler);
        data.extend_from_slice(&output.chain_id);
        data.extend_from_slice(&output.token);
        data.extend_from_slice(&output.amount);
        data.extend_from_slice(&output.recipient);
        data.extend_from_slice(&(output.callback.len() as u32).to_le_bytes());
        data.extend_from_slice(&output.callback);
        data.extend_from_slice(&(output.context.len() as u32).to_le_bytes());
        data.extend_from_slice(&output.context);
    }
    data
}

/// `keccak256(borsh(order))`, the id every settler account derives from.
pub fn lifi_order_id(open_data: &[u8]) -> [u8; 32] {
    solana_keccak_hasher::hashv(&[&open_data[8..]]).to_bytes()
}

pub fn order_context_pda(order_id: &[u8; 32]) -> Pubkey {
    Pubkey::find_program_address(&[ORDER_CONTEXT_SEED, order_id], &LIFI_INTENTS_ID).0
}

pub fn consumed_order_pda(order_id: &[u8; 32]) -> Pubkey {
    Pubkey::find_program_address(&[b"consumed_order", order_id], &LIFI_INTENTS_ID).0
}

/// The escrow token account the carrier credits: `ATA(order_context, mint)`.
pub fn lifi_custody_ata(order_id: &[u8; 32], mint: &Pubkey, token_program: &Pubkey) -> Pubkey {
    derive_associated_token_address(&order_context_pda(order_id), mint, token_program)
}

/// The eleven accounts `open` takes, in IDL order, with the roles the captured
/// route used. The PDA signs via CPI and the executor sponsors, so both are
/// marked in the overrides rather than here.
pub fn lifi_open_cpi_accounts(
    sponsor: &Pubkey,
    user: &Pubkey,
    mint: &Pubkey,
    token_program: &Pubkey,
    order_id: &[u8; 32],
) -> Vec<AccountMeta> {
    let order_context = order_context_pda(order_id);
    vec![
        AccountMeta::new(*sponsor, false),
        AccountMeta::new_readonly(*user, false),
        AccountMeta::new_readonly(settler_escrow_pda(), false),
        AccountMeta::new(
            derive_associated_token_address(user, mint, token_program),
            false,
        ),
        AccountMeta::new(order_context, false),
        AccountMeta::new(consumed_order_pda(order_id), false),
        AccountMeta::new(
            derive_associated_token_address(&order_context, mint, token_program),
            false,
        ),
        AccountMeta::new_readonly(*mint, false),
        AccountMeta::new_readonly(*token_program, false),
        AccountMeta::new_readonly(pinocchio_associated_token_account::ID.into(), false),
        AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
    ]
}

/// Anchor discriminator for the settler's `refund`.
pub const REFUND_DISCRIMINATOR: [u8; 8] = [2, 96, 183, 251, 63, 208, 46, 46];

/// The settler's permissionless `refund(order)`, which returns an unfilled
/// order's input to its `user` once the order expires. Accounts in the order of
/// the settler IDL lifi-backend ships (`inputsettlerescrow_idl.json`).
pub fn lifi_refund_ix(
    signer: &Pubkey,
    sponsor: &Pubkey,
    user: &Pubkey,
    mint: &Pubkey,
    token_program: &Pubkey,
    open_data: &[u8],
) -> Instruction {
    let order_context = order_context_pda(&lifi_order_id(open_data));
    let mut data = REFUND_DISCRIMINATOR.to_vec();
    data.extend_from_slice(&open_data[8..]);
    Instruction {
        program_id: LIFI_INTENTS_ID,
        accounts: vec![
            AccountMeta::new(*signer, true),
            AccountMeta::new_readonly(*user, false),
            AccountMeta::new(*sponsor, false),
            AccountMeta::new_readonly(settler_escrow_pda(), false),
            AccountMeta::new(order_context, false),
            AccountMeta::new(
                derive_associated_token_address(&order_context, mint, token_program),
                false,
            ),
            AccountMeta::new(
                derive_associated_token_address(user, mint, token_program),
                false,
            ),
            AccountMeta::new(*mint, false),
            AccountMeta::new_readonly(*token_program, false),
            AccountMeta::new_readonly(pinocchio_associated_token_account::ID, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
        ],
        data,
    }
}

/// Derives the v2 (cross-chain) intent PDA through the program's own commitment
/// functions, so the harness can never drift from the on-chain encoding.
#[allow(clippy::too_many_arguments)]
pub fn derive_intent_pda_v2(
    program_id: &Pubkey,
    funder: &Pubkey,
    mint: &Pubkey,
    executor: &Pubkey,
    terms: &Terms,
    nonce: Option<u64>,
    min_in_rate: u64,
    min_out_rate: u128,
) -> Pubkey {
    let to_addr = |pk: &Pubkey| Address::new_from_array(pk.to_bytes());
    // Through `commit_v2` rather than composing the primitives here: the custody
    // slot is the program's own id, and a harness that spelled that convention
    // itself could drift from the on-chain one without any test noticing.
    let intent = commit_v2(
        &to_addr(program_id),
        &to_addr(funder),
        &to_addr(mint),
        terms,
        nonce,
        &to_addr(executor),
        min_in_rate,
        min_out_rate,
    )
    .expect("v2 commitment");
    Pubkey::new_from_array(*intent.address.as_array())
}

/// The two committed rates as the SDK mints them: floor division of the
/// quote-time amounts over `RATE_SCALE`. The one place the harness turns amounts
/// into rates, so every test and vector agrees with the program's `ratio`
/// module on what a rate means. A zero reference input is "no floor" on both
/// legs — there is no per-unit rate without a unit.
pub fn commitment_rates(
    reference_deposit: u64,
    reference_input: u64,
    reference_output: u128,
) -> (u64, u128) {
    let scale = u128::from(RATE_SCALE);
    let min_in_rate = u128::from(reference_input) * scale / u128::from(reference_deposit);
    let min_out_rate = if reference_input == 0 {
        0
    } else {
        reference_output * scale / u128::from(reference_input)
    };
    (
        u64::try_from(min_in_rate).expect("an input share never exceeds the scale"),
        min_out_rate,
    )
}

/// Serializes `execute_bridge` instruction data.
pub fn execute_bridge_data(
    flags: u8,
    nonce: u64,
    min_in_rate: u64,
    min_out_rate: u128,
    cpi_blocks: &[Vec<u8>],
) -> Vec<u8> {
    let mut data = Vec::new();
    data.push(3); // variant execute_bridge
    data.push(flags);
    data.extend_from_slice(&nonce.to_le_bytes());
    data.extend_from_slice(&min_in_rate.to_le_bytes());
    data.extend_from_slice(&min_out_rate.to_le_bytes());
    data.push(cpi_blocks.len() as u8);
    for block in cpi_blocks {
        data.extend_from_slice(block);
    }
    data
}

/// Builds an SPL-source `execute_bridge` instruction: the five header accounts
/// (the source ATA last), then each CPI's accounts. Custody is the carrier's own
/// account inside its slice.
#[allow(clippy::too_many_arguments)]
pub fn build_execute_bridge_instruction(
    program_id: Pubkey,
    executor: Pubkey,
    pda: Pubkey,
    funder: Pubkey,
    token_program: Pubkey,
    pda_ata: Pubkey,
    cpi_accounts: Vec<AccountMeta>,
    data: Vec<u8>,
) -> Instruction {
    let mut metas = vec![
        AccountMeta::new(executor, true),
        AccountMeta::new(pda, false),
        AccountMeta::new_readonly(funder, false),
        AccountMeta::new_readonly(token_program, false),
        AccountMeta::new(pda_ata, false),
    ];
    metas.extend(cpi_accounts);
    Instruction::new_with_bytes(program_id, &data, metas)
}

// ============================================================================
// refund_foreign_bridge (variant 4) — v2 asset recovery
// ============================================================================

/// A deterministic v2 terms triple for refund tests. EVM-shaped destination, so
/// the right-alignment convention is exercised rather than assumed.
pub fn refund_bridge_terms() -> Terms {
    Terms {
        dest_chain_id: 8453,
        recipient: evm_word(CAPTURED_RECIPIENT),
        dest_token: evm_word(CAPTURED_DEST_TOKEN),
    }
}

/// `refund_foreign_bridge` (variant 4) instruction data: a fixed 137 bytes after
/// the variant byte.
pub fn refund_foreign_bridge_payload(
    flags: u8,
    nonce: u64,
    min_in_rate: u64,
    min_out_rate: u128,
    bound_mint: &Pubkey,
    terms: &Terms,
) -> Vec<u8> {
    let mut data = Vec::new();
    data.push(4); // variant refund_foreign_bridge
    data.push(flags);
    data.extend_from_slice(&nonce.to_le_bytes());
    data.extend_from_slice(&min_in_rate.to_le_bytes());
    data.extend_from_slice(&min_out_rate.to_le_bytes());
    data.extend_from_slice(&bound_mint.to_bytes());
    data.extend_from_slice(&terms.encode());
    data
}

/// SOL-path metas: the v1 `refund_foreign` header with `funder` writable.
pub fn build_refund_foreign_bridge_sol_instruction(
    program_id: Pubkey,
    executor: Pubkey,
    pda: Pubkey,
    funder: Pubkey,
    executor_signs: bool,
    funder_signs: bool,
    data: Vec<u8>,
) -> Instruction {
    let metas = vec![
        AccountMeta::new_readonly(executor, executor_signs),
        AccountMeta::new(pda, false),
        AccountMeta::new(funder, funder_signs),
        AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
    ];
    Instruction::new_with_bytes(program_id, &data, metas)
}

/// SPL-path metas, in the `refund_foreign` tail order: the header plus
/// `pda_ata`, `funder_ata`, `mint`, `system_program`, `ata_program`, `memo_program`.
#[allow(clippy::too_many_arguments)]
pub fn build_refund_foreign_bridge_spl_instruction(
    program_id: Pubkey,
    executor: Pubkey,
    pda: Pubkey,
    funder: Pubkey,
    token_program: Pubkey,
    pda_ata: Pubkey,
    funder_ata: Pubkey,
    mint: Pubkey,
    executor_signs: bool,
    funder_signs: bool,
    executor_writable: bool,
    data: Vec<u8>,
) -> Instruction {
    let executor_meta = if executor_writable {
        AccountMeta::new(executor, executor_signs)
    } else {
        AccountMeta::new_readonly(executor, executor_signs)
    };
    let metas = vec![
        executor_meta,
        AccountMeta::new(pda, false),
        AccountMeta::new(funder, funder_signs),
        AccountMeta::new_readonly(token_program, false),
        AccountMeta::new(pda_ata, false),
        AccountMeta::new(funder_ata, false),
        AccountMeta::new_readonly(mint, false),
        AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
        AccountMeta::new_readonly(pinocchio_associated_token_account::ID.into(), false),
        AccountMeta::new_readonly(MEMO_PROGRAM_ID, false),
    ];
    Instruction::new_with_bytes(program_id, &data, metas)
}

// ============================================================================
// Token-2022 accounts with extensions
// ============================================================================

/// A Token-2022 mint that withholds `bps` of every transfer, capped at `max_fee`.
pub fn transfer_fee_mint(decimals: u8, supply: u64, bps: u16, max_fee: u64) -> Account {
    use mollusk_svm_programs_token_2022::{
        create_account_for_mint_with_extensions, Mint, MintExtension, TransferFeeConfig,
    };
    use solana_program_option::COption;
    use spl_token_2022_interface::extension::transfer_fee::TransferFee;

    let fee = TransferFee {
        epoch: 0.into(),
        maximum_fee: max_fee.into(),
        transfer_fee_basis_points: bps.into(),
    };
    let authority = Pubkey::new_unique();
    create_account_for_mint_with_extensions(
        Mint {
            mint_authority: COption::None,
            supply,
            decimals,
            is_initialized: true,
            freeze_authority: COption::None,
        },
        &[MintExtension::TransferFeeConfig(TransferFeeConfig {
            transfer_fee_config_authority: Some(authority).try_into().unwrap(),
            withdraw_withheld_authority: Some(authority).try_into().unwrap(),
            withheld_amount: 0.into(),
            older_transfer_fee: fee,
            newer_transfer_fee: fee,
        })],
    )
}

/// A Token-2022 mint whose transfers invoke `hook_program`.
pub fn transfer_hook_mint(decimals: u8, supply: u64, hook_program: &Pubkey) -> Account {
    use mollusk_svm_programs_token_2022::{
        create_account_for_mint_with_extensions, Mint, MintExtension, TransferHook,
    };
    use solana_program_option::COption;

    create_account_for_mint_with_extensions(
        Mint {
            mint_authority: COption::None,
            supply,
            decimals,
            is_initialized: true,
            freeze_authority: COption::None,
        },
        &[MintExtension::TransferHook(TransferHook {
            authority: Some(*hook_program).try_into().unwrap(),
            program_id: Some(*hook_program).try_into().unwrap(),
        })],
    )
}

/// A Token-2022 token account carrying `extensions`.
pub fn token_2022_account(
    owner: &Pubkey,
    mint: &Pubkey,
    amount: u64,
    extensions: &[mollusk_svm_programs_token_2022::TokenAccountExtension],
) -> Account {
    use mollusk_svm_programs_token_2022::{
        create_account_for_token_account_with_extensions, AccountState, TokenAccount,
    };
    use solana_program_option::COption;

    create_account_for_token_account_with_extensions(
        TokenAccount {
            mint: *mint,
            owner: *owner,
            amount,
            delegate: COption::None,
            state: AccountState::Initialized,
            is_native: COption::None,
            delegated_amount: 0,
            close_authority: COption::None,
        },
        extensions,
    )
}

/// Token-2022 `HarvestWithheldTokensToMint` (`[26, 4]`): moves the fees withheld on
/// `sources` into the mint. Permissionless, so any party can compose it ahead of
/// an instruction that closes one of those accounts.
pub fn harvest_withheld_ix(mint: &Pubkey, sources: &[Pubkey]) -> Instruction {
    let mut metas = vec![AccountMeta::new(*mint, false)];
    metas.extend(
        sources
            .iter()
            .map(|source| AccountMeta::new(*source, false)),
    );
    Instruction::new_with_bytes(mollusk_svm_programs_token::token2022::ID, &[26, 4], metas)
}

/// A Token-2022 token account's `(amount, withheld)`: the balance and the
/// transfer fees withheld on it (0 without the `TransferFeeAmount` extension).
pub fn token_2022_amount_and_withheld(data: &[u8]) -> (u64, u64) {
    use mollusk_svm_programs_token_2022::{
        BaseStateWithExtensions, StateWithExtensions, TokenAccount, TransferFeeAmount,
    };
    let state = StateWithExtensions::<TokenAccount>::unpack(data).unwrap();
    let withheld = state
        .get_extension::<TransferFeeAmount>()
        .map(|extension| u64::from(extension.withheld_amount))
        .unwrap_or(0);
    (state.base.amount, withheld)
}

/// The transfer fees a Token-2022 mint holds after a harvest.
pub fn token_2022_mint_withheld(data: &[u8]) -> u64 {
    use mollusk_svm_programs_token_2022::{
        BaseStateWithExtensions, Mint, StateWithExtensions, TransferFeeConfig,
    };
    let state = StateWithExtensions::<Mint>::unpack(data).unwrap();
    u64::from(
        state
            .get_extension::<TransferFeeConfig>()
            .unwrap()
            .withheld_amount,
    )
}

/// The amount of an SPL token account (bytes 64..72 of its data).
pub fn token_amount(data: &[u8]) -> u64 {
    u64::from_le_bytes(data[64..72].try_into().unwrap())
}

/// `key`'s account after the instruction ran.
pub fn account_of<'a>(
    result: &'a mollusk_svm::result::InstructionResult,
    key: &Pubkey,
) -> &'a Account {
    result
        .resulting_accounts
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, a)| a)
        .expect("account in result")
}

/// Runs `ix` and expects it to fail with `error`.
pub fn assert_refused(
    mollusk: &Mollusk,
    ix: &Instruction,
    accounts: &[(Pubkey, Account)],
    error: intent_factory::errors::IntentSolverError,
) {
    mollusk.process_and_validate_instruction(
        ix,
        accounts,
        &[mollusk_svm::result::Check::err(
            solana_program_error::ProgramError::Custom(error as u32),
        )],
    );
}

/// Every prefix of `ix`'s account list is refused with `NotEnoughAccounts`.
pub fn assert_every_short_account_list_refused(
    mollusk: &Mollusk,
    ix: &Instruction,
    accounts: &[(Pubkey, Account)],
) {
    for n in 0..ix.accounts.len() {
        let mut short = ix.clone();
        short.accounts.truncate(n);
        assert_refused(
            mollusk,
            &short,
            accounts,
            intent_factory::errors::IntentSolverError::NotEnoughAccounts,
        );
    }
}

/// Every truncation of `ix`'s data past the variant byte is refused with
/// `InsufficientData`.
pub fn assert_every_truncation_refused(
    mollusk: &Mollusk,
    ix: &Instruction,
    accounts: &[(Pubkey, Account)],
) {
    for width in 1..ix.data.len() {
        let mut short = ix.clone();
        short.data.truncate(width);
        assert_refused(
            mollusk,
            &short,
            accounts,
            intent_factory::errors::IntentSolverError::InsufficientData,
        );
    }
}
