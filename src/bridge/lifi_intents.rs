//! The `lifiIntents` carrier decoder: LiFi's own OIF `InputSettlerEscrow` on Solana.
//!
//! See the bridge module docs.
//!
//! This module owns shape only: the walk, its refusals, the consistency of the
//! order with the settler's own account list, and the custody derivation. Every
//! comparison with the intent — mint, floors, the PDA in the debited slots, the
//! executor as sponsor — is `policy::bind`'s.
//!
//! The oracle, settler and exclusive-filler context inside the order are the
//! carrier's trust roots, and this module pins them as code constants. The settler
//! *uses* those words without validating them — its `finalise` only checks an
//! attestation for consistency with the order, and the intents protocol accepts
//! any signer as attestator — so an order naming another oracle would let its
//! author finalise against a forged proof. They stay out of the commitment so the
//! deposit address is carrier-neutral; a LiFi rotation needs a new build (see `DEPLOY.md`).
//!
//! Layout verified byte-for-byte against a live mainnet `open`
//! (`5SB7LgJG…HSYZh`, slot 447542629) and a live sponsored PDA-source route; the
//! captures live in the monorepo at `docs/solana-program/fixtures/lifiintents/`.

use pinocchio::{error::ProgramError, Address};

use crate::bridge::commitment::Terms;
use crate::bridge::policy::{CarrierFacts, InnerAccounts, Slots};
use crate::bridge::reader::{read_len_prefixed, read_u256_be_low, take};
use crate::errors::IntentSolverError;
use crate::helpers::{associated_token_address, read_address, read_u64_le};

/// `LiFiRp8RM7nJUZyUYC9FPPpDr7sAy5XPfBN6ABzBgT7` — the OIF `InputSettlerEscrow`.
pub const PROGRAM_ID: Address = Address::new_from_array([
    0x05, 0x0c, 0xae, 0x5a, 0xd2, 0x86, 0xa6, 0xa6, 0x22, 0x7a, 0x55, 0xfd, 0x65, 0x0d, 0x63, 0xa3,
    0xec, 0xcc, 0x86, 0x6d, 0x6c, 0x29, 0x3c, 0x94, 0xb8, 0x78, 0x39, 0xe5, 0xcb, 0x6d, 0xba, 0x86,
]);

/// Anchor discriminator for `open`.
pub const OPEN_DISCRIMINATOR: [u8; 8] = [0xe4, 0xdc, 0x9b, 0x47, 0xc7, 0xbd, 0x3c, 0x2d];

/// LiFi's chain id for Solana mainnet, as the order's `origin_chain_id`.
pub const SOLANA_ORIGIN_CHAIN_ID: u128 = 1_151_111_081_099_710;

/// The longest, in seconds after execution, the settler may hold the input before
/// its permissionless refund opens.
pub const MAX_REFUND_HORIZON: i64 = 3 * 24 * 60 * 60;

/// Seed of the per-order context PDA the escrow token account belongs to.
pub const ORDER_CONTEXT_SEED: &[u8] = b"order_context";

/// `AT9CvSMc1pq8SfrXagsb9VLGV8foJHaPMfoKK645XDiZ` — the state account of LiFi's
/// Wormhole oracle program (`LiFixrxyzmt1Degd42wQCsQNhDNLjbrRwtwopX5VUrt`) on
/// Solana, the order's `input_oracle`: whose attestations the settler honours.
/// The value the solver pins off-chain (`lifi-intents-oif.ts`). A rotation needs
/// a new build.
pub const INPUT_ORACLE: Address = Address::new_from_array([
    0x8c, 0x6b, 0x8f, 0xb8, 0x5e, 0x2d, 0xf1, 0x07, 0x66, 0x84, 0x6e, 0x75, 0x5b, 0x85, 0xac, 0xd5,
    0x60, 0x5a, 0x6a, 0x1d, 0x27, 0xe1, 0x9d, 0xfb, 0xee, 0x29, 0x42, 0xd4, 0xc7, 0xa5, 0x3f, 0x2a,
]);

/// `outputs[0].oracle` per destination chain: LiFi's Wormhole oracle there,
/// left-padded to 32 bytes. The oracle that proves the fill is a different
/// contract on each chain, so the pin is a table, and a destination without an
/// entry is refused.
pub const OUTPUT_ORACLES: [(u64, [u8; 32]); 7] = [
    // Ethereum: `0x940a87f18ceb24e58c447851cbb3a57c6fa8d52c`.
    (
        1,
        evm_oracle_word([
            0x94, 0x0a, 0x87, 0xf1, 0x8c, 0xeb, 0x24, 0xe5, 0x8c, 0x44, 0x78, 0x51, 0xcb, 0xb3,
            0xa5, 0x7c, 0x6f, 0xa8, 0xd5, 0x2c,
        ]),
    ),
    // Optimism: `0x0068f705f4b6739671021c60104239cf94b2c75e`.
    (
        10,
        evm_oracle_word([
            0x00, 0x68, 0xf7, 0x05, 0xf4, 0xb6, 0x73, 0x96, 0x71, 0x02, 0x1c, 0x60, 0x10, 0x42,
            0x39, 0xcf, 0x94, 0xb2, 0xc7, 0x5e,
        ]),
    ),
    // BNB Chain: `0x940a87f18ceb24e58c447851cbb3a57c6fa8d52c`.
    (
        56,
        evm_oracle_word([
            0x94, 0x0a, 0x87, 0xf1, 0x8c, 0xeb, 0x24, 0xe5, 0x8c, 0x44, 0x78, 0x51, 0xcb, 0xb3,
            0xa5, 0x7c, 0x6f, 0xa8, 0xd5, 0x2c,
        ]),
    ),
    // Polygon: `0x6941d83e74d3da1c056e34eed97d1fc580ed7f5c`.
    (
        137,
        evm_oracle_word([
            0x69, 0x41, 0xd8, 0x3e, 0x74, 0xd3, 0xda, 0x1c, 0x05, 0x6e, 0x34, 0xee, 0xd9, 0x7d,
            0x1f, 0xc5, 0x80, 0xed, 0x7f, 0x5c,
        ]),
    ),
    // Robinhood Chain: `0x00ab70c0a23c3959b9e6c804776c6c27c6a9d7b6`.
    (
        4663,
        evm_oracle_word([
            0x00, 0xab, 0x70, 0xc0, 0xa2, 0x3c, 0x39, 0x59, 0xb9, 0xe6, 0xc8, 0x04, 0x77, 0x6c,
            0x6c, 0x27, 0xc6, 0xa9, 0xd7, 0xb6,
        ]),
    ),
    // Base: `0x935a2dd6ae8153f2c71fa8c1942e1fe0b5a82e72`.
    (
        8453,
        evm_oracle_word([
            0x93, 0x5a, 0x2d, 0xd6, 0xae, 0x81, 0x53, 0xf2, 0xc7, 0x1f, 0xa8, 0xc1, 0x94, 0x2e,
            0x1f, 0xe0, 0xb5, 0xa8, 0x2e, 0x72,
        ]),
    ),
    // Arbitrum: `0xe1718d27c1abdaa009aa8f4d3bef3afce7d81f80`.
    (
        42161,
        evm_oracle_word([
            0xe1, 0x71, 0x8d, 0x27, 0xc1, 0xab, 0xda, 0xa0, 0x09, 0xaa, 0x8f, 0x4d, 0x3b, 0xef,
            0x3a, 0xfc, 0xe7, 0xd8, 0x1f, 0x80,
        ]),
    ),
];

/// Right-aligns an EVM 20-byte address in a 32-byte word.
const fn evm_oracle_word(address: [u8; 20]) -> [u8; 32] {
    let mut word = [0u8; 32];
    let mut i = 0;
    while i < 20 {
        word[12 + i] = address[i];
        i += 1;
    }
    word
}

/// The pinned `outputs[0].oracle` word for `dest_chain_id`, if the lane serves it.
pub fn output_oracle(dest_chain_id: u64) -> Option<&'static [u8; 32]> {
    OUTPUT_ORACLES
        .iter()
        .find(|(chain_id, _)| *chain_id == dest_chain_id)
        .map(|(_, oracle)| oracle)
}

/// `outputs[0].settler`: `OutputSettlerSimple` `0x75220B76…0068`, left-padded.
pub const OUTPUT_SETTLER: [u8; 32] = [
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x75, 0x22, 0x0b, 0x76,
    0x00, 0xc3, 0x00, 0x00, 0x50, 0x38, 0x43, 0x2a, 0x00, 0x00, 0xf3, 0x08, 0xe0, 0x00, 0x00, 0x68,
];

/// `outputs[0].context` is either empty or the exclusive-filler shape
/// `0xe0 ‖ bytes32 filler ‖ u32 start`, exactly 37 bytes.
pub const EXCLUSIVE_FILLER_TAG: u8 = 0xe0;
pub const EXCLUSIVE_FILLER_CONTEXT_LEN: usize = 37;

/// `open` takes exactly 11 accounts; the CPI block adds the callee in front.
pub const OPEN_INNER_ACCOUNTS: usize = 11;

/// Inner-account indices (the CPI block's callee is stripped before these apply).
pub mod acc {
    pub const SPONSOR: usize = 0;
    pub const USER: usize = 1;
    pub const USER_TOKEN: usize = 3;
    pub const ORDER_CONTEXT: usize = 4;
    pub const CUSTODY: usize = 6;
    pub const MINT: usize = 7;
    pub const TOKEN_PROGRAM: usize = 8;
}

/// The fields of `StandardOrder` this program binds. Everything else in the
/// order is walked to keep the parse exact — the trust roots compared against
/// this module's constants on the way — then dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenOrder {
    pub user: Address,
    pub origin_chain_id: u128,
    pub expires: u32,
    pub input_token: Address,
    pub input_amount: u64,
    pub terms: Terms,
    pub output_amount: u128,
    pub order_id: [u8; 32],
}

/// `order_id = keccak256(borsh(order))`, over the instruction data after the
/// discriminator. Verified against the live `open`: the resulting id reproduces
/// the settler's own `order_context` and `consumed_order` PDAs.
pub fn order_id(order_bytes: &[u8]) -> [u8; 32] {
    solana_keccak_hasher::hashv(&[order_bytes]).to_bytes()
}

/// Walks the Borsh `StandardOrder` at its verified offsets. Pure: no account
/// access, no clock.
///
/// Single-output only: a multi-output order would deliver to more than one
/// destination while the commitment can describe just one, so it is refused
/// rather than partially bound. A non-empty `callback_data` is refused for
/// the same reason — it is a destination call this intent never authorized.
/// The input oracle, the output oracle of the destination chain and the output
/// settler must be the pinned production words, and the context empty or the
/// exclusive-filler shape.
pub fn parse_order(inner_data: &[u8]) -> Result<OpenOrder, ProgramError> {
    let (discriminator, order_bytes) = inner_data
        .split_first_chunk::<8>()
        .ok_or(IntentSolverError::UnknownCarrierInstruction)?;
    if *discriminator != OPEN_DISCRIMINATOR {
        return Err(IntentSolverError::UnknownCarrierInstruction.into());
    }

    let mut cursor = 0usize;
    let user = read_address(order_bytes, &mut cursor)?;
    let _nonce = take::<16>(order_bytes, &mut cursor)?;
    let origin_chain_id = u128::from_le_bytes(take(order_bytes, &mut cursor)?);
    let expires = u32::from_le_bytes(take(order_bytes, &mut cursor)?);
    // The settler enforces its own fill window; the policy bounds only `expires`.
    let _fill_deadline = take::<4>(order_bytes, &mut cursor)?;
    // The source-side trust root: whose attestations the settler will honour.
    if read_address(order_bytes, &mut cursor)? != INPUT_ORACLE {
        return Err(IntentSolverError::CarrierDataMismatch.into());
    }
    let input_token = read_address(order_bytes, &mut cursor)?;
    let input_amount = read_u64_le(order_bytes, &mut cursor)?;

    let outputs_len = u32::from_le_bytes(take(order_bytes, &mut cursor)?);
    if outputs_len != 1 {
        return Err(IntentSolverError::MalformedCarrierData.into());
    }

    // The destination-side trust roots: the oracle that proves the fill and
    // the settler that pays it. The oracle is pinned per destination chain, so
    // its word is compared once the chain that follows it is read.
    let output_oracle_word = take::<32>(order_bytes, &mut cursor)?;
    if take::<32>(order_bytes, &mut cursor)? != OUTPUT_SETTLER {
        return Err(IntentSolverError::CarrierDataMismatch.into());
    }
    let dest_chain_id = u64::from_be_bytes(read_u256_be_low(order_bytes, &mut cursor)?);
    if output_oracle(dest_chain_id) != Some(&output_oracle_word) {
        return Err(IntentSolverError::CarrierDataMismatch.into());
    }
    let dest_token = take::<32>(order_bytes, &mut cursor)?;
    let output_amount = u128::from_be_bytes(read_u256_be_low(order_bytes, &mut cursor)?);
    let recipient = take::<32>(order_bytes, &mut cursor)?;

    let callback_data = read_len_prefixed(order_bytes, &mut cursor)?;
    if !callback_data.is_empty() {
        return Err(IntentSolverError::MalformedCarrierData.into());
    }
    // The exclusive-solver context is the carrier's own scheduling data: empty,
    // or the 37-byte `0xe0 ‖ filler ‖ start` shape. Any other shape is refused.
    let context = read_len_prefixed(order_bytes, &mut cursor)?;
    if !(context.is_empty()
        || (context.len() == EXCLUSIVE_FILLER_CONTEXT_LEN
            && context.first() == Some(&EXCLUSIVE_FILLER_TAG)))
    {
        return Err(IntentSolverError::MalformedCarrierData.into());
    }

    // The payload is fixed-shape, so a trailing byte means the decoder and the
    // payload disagree.
    if cursor != order_bytes.len() {
        return Err(IntentSolverError::MalformedCarrierData.into());
    }

    Ok(OpenOrder {
        user,
        origin_chain_id,
        expires,
        input_token,
        input_amount,
        terms: Terms {
            dest_chain_id,
            recipient,
            dest_token,
        },
        output_amount,
        order_id: order_id(order_bytes),
    })
}

/// `order_context = PDA(["order_context", order_id])`, the per-order account the
/// escrow token account belongs to.
pub fn order_context(order_id: &[u8; 32]) -> Result<Address, ProgramError> {
    let (order_context, _bump) =
        Address::derive_program_address(&[ORDER_CONTEXT_SEED, order_id], &PROGRAM_ID)
            .ok_or(IntentSolverError::CustodyAccountMismatch)?;
    Ok(order_context)
}

/// Parses the order and checks it against the settler's own account list.
///
/// The order must name, as its `user`, the account the settler debits, and
/// its `order_context` slot must hold the PDA its own bytes derive; bytes
/// that contradict the account list they ship with are refused here. Which
/// account those slots must be for *this intent* is `policy::bind`'s call.
///
/// Custody is the canonical ATA of `order_context` for the verified source
/// `mint` under `token_program` — deriving it here rather than trusting the
/// account the caller placed in the CPI is what makes "the funds went to this
/// carrier's escrow for this exact order" a fact the program establishes on
/// its own.
pub fn decode<A: InnerAccounts + ?Sized>(
    inner_data: &[u8],
    inner_accounts: &A,
    mint: &Address,
    token_program: &Address,
) -> Result<CarrierFacts, ProgramError> {
    let order = parse_order(inner_data)?;

    if inner_accounts.count() != OPEN_INNER_ACCOUNTS {
        return Err(IntentSolverError::CarrierAccountMismatch.into());
    }
    // This decoder understands orders for the Solana deployment of the
    // settler only.
    if order.origin_chain_id != SOLANA_ORIGIN_CHAIN_ID {
        return Err(IntentSolverError::CarrierDataMismatch.into());
    }

    let slot = |index: usize| {
        inner_accounts
            .address_at(index)
            .ok_or(IntentSolverError::CarrierAccountMismatch)
    };
    if slot(acc::USER)? != &order.user {
        return Err(IntentSolverError::CarrierDataMismatch.into());
    }
    let order_context = order_context(&order.order_id)?;
    if slot(acc::ORDER_CONTEXT)? != &order_context {
        return Err(IntentSolverError::CarrierAccountMismatch.into());
    }
    let expected_custody = associated_token_address(&order_context, mint, token_program)?;

    Ok(CarrierFacts {
        input_token: order.input_token,
        input_amount: order.input_amount,
        terms: order.terms,
        output_amount: order.output_amount,
        slots: Slots {
            funds_source: acc::USER,
            source_ata: acc::USER_TOKEN,
            mint: acc::MINT,
            token_program: acc::TOKEN_PROGRAM,
            rent_payer: acc::SPONSOR,
            custody: acc::CUSTODY,
        },
        expected_custody,
        // The settler's permissionless `refund` succeeds from `expires` on,
        // inclusive; the earlier `refund_on_non_fill` needs an oracle
        // attestation, so it is not the worst case.
        refund_after: i64::from(order.expires),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `open` instruction data of a live sponsored PDA-source route
    /// (20 USDC Solana → Base USDC, `fromAddress` = off-curve PDA,
    /// `svmSponsor` = executor), captured from `li.quest` on 2026-09-16 and
    /// byte-identical in shape to the mainnet `open` at slot 447542629. Its two
    /// oracle fields are rewritten to the Wormhole pair (see the fixtures README).
    ///
    /// Decoding the real bytes — rather than a hand-assembled lookalike — is
    /// what makes these tests evidence: if the carrier changes its layout, the
    /// recapture fails here rather than on a funded bundle.
    const FIXTURE_OPEN: &[u8] =
        include_bytes!("../../tests/fixtures/lifi_intents_open_sponsored.bin");

    fn fixture_open() -> Vec<u8> {
        FIXTURE_OPEN.to_vec()
    }

    /// Right-aligns an EVM 20-byte address in a 32-byte word, the way the
    /// carrier encodes destination tokens and recipients.
    fn evm_word(hex20: [u8; 20]) -> [u8; 32] {
        let mut word = [0u8; 32];
        word[12..].copy_from_slice(&hex20);
        word
    }

    #[test]
    fn decodes_the_captured_order() {
        let order = parse_order(FIXTURE_OPEN).unwrap();

        assert_eq!(order.origin_chain_id, SOLANA_ORIGIN_CHAIN_ID);
        assert_eq!(order.input_amount, 19_950_000);
        assert_eq!(order.output_amount, 19_932_910);
        assert_eq!(order.terms.dest_chain_id, 8453);
        assert_eq!(order.expires, 1_789_755_579);

        // Base USDC and the EVM recipient of the captured route.
        assert_eq!(
            order.terms.dest_token,
            evm_word([
                0x83, 0x35, 0x89, 0xfc, 0xd6, 0xed, 0xb6, 0xe0, 0x8f, 0x4c, 0x7c, 0x32, 0xd4, 0xf7,
                0x1b, 0x54, 0xbd, 0xa0, 0x29, 0x13
            ])
        );
        assert_eq!(
            order.terms.recipient,
            evm_word([
                0x55, 0x20, 0x08, 0xc0, 0xf6, 0x87, 0x0c, 0x2f, 0x77, 0xe5, 0xcc, 0x1d, 0x2e, 0xb9,
                0xbd, 0xff, 0x03, 0xe3, 0x0e, 0xa0
            ])
        );

        // The carrier receives the deposit net of LiFi's own fee instruction:
        // 20_000_000 drawn, 50_000 fee, 19_950_000 into the escrow.
        assert_eq!(order.input_amount, 20_000_000 - 50_000);
    }

    #[test]
    fn refuses_a_foreign_discriminator() {
        let mut data = fixture_open();
        data[0] ^= 0xFF;
        assert_eq!(
            parse_order(&data).unwrap_err(),
            IntentSolverError::UnknownCarrierInstruction.into()
        );
        assert_eq!(
            parse_order(&data[..4]).unwrap_err(),
            IntentSolverError::UnknownCarrierInstruction.into()
        );
    }

    #[test]
    fn refuses_multi_output_orders() {
        let mut data = fixture_open();
        data[152..156].copy_from_slice(&2u32.to_le_bytes());
        assert_eq!(
            parse_order(&data).unwrap_err(),
            IntentSolverError::MalformedCarrierData.into()
        );
    }

    #[test]
    fn refuses_a_destination_call() {
        let data = fixture_open();
        // Rebuild with a one-byte callback payload.
        let callback_at = data.len() - 4 - 37 - 4;
        let mut tampered = data[..callback_at].to_vec();
        tampered.extend_from_slice(&1u32.to_le_bytes());
        tampered.push(0xAB);
        tampered.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(
            parse_order(&tampered).unwrap_err(),
            IntentSolverError::MalformedCarrierData.into()
        );
    }

    #[test]
    fn refuses_trailing_and_truncated_payloads() {
        let mut trailing = fixture_open();
        trailing.push(0);
        assert_eq!(
            parse_order(&trailing).unwrap_err(),
            IntentSolverError::MalformedCarrierData.into()
        );

        let data = fixture_open();
        for width in 8..data.len() {
            assert!(parse_order(&data[..width]).is_err());
        }
    }

    #[test]
    fn refuses_a_chain_id_beyond_u64() {
        let mut data = fixture_open();
        // outputs[0] starts at 156; chain_id is the third 32-byte word.
        data[156 + 64] = 1;
        assert_eq!(
            parse_order(&data).unwrap_err(),
            IntentSolverError::MalformedCarrierData.into()
        );
    }

    #[test]
    fn refuses_an_output_amount_beyond_u128() {
        let mut data = fixture_open();
        // outputs[0] starts at 156; amount is the fifth 32-byte word, at 284.
        data[284 + 15] = 1;
        assert_eq!(
            parse_order(&data).unwrap_err(),
            IntentSolverError::MalformedCarrierData.into()
        );
    }

    #[test]
    fn order_id_excludes_the_discriminator() {
        let data = fixture_open();
        let expected = solana_keccak_hasher::hashv(&[&data[8..]]).to_bytes();
        assert_eq!(parse_order(&data).unwrap().order_id, expected);
    }

    fn fixture_mint() -> Address {
        Address::new_from_array(FIXTURE_OPEN[112..144].try_into().unwrap())
    }

    fn filler(byte: u8) -> Address {
        Address::new_from_array([byte; 32])
    }

    /// The eleven `open` accounts as the settler expects them for `data`.
    fn accounts_for(data: &[u8], mint: &Address, token_program: &Address) -> [Address; 11] {
        let user = Address::new_from_array(data[8..40].try_into().unwrap());
        let order_context = order_context(&order_id(&data[8..])).unwrap();
        let custody = associated_token_address(&order_context, mint, token_program).unwrap();
        [
            filler(0xB0),
            user,
            filler(0xB2),
            filler(0xB3),
            order_context,
            filler(0xB5),
            custody,
            *mint,
            *token_program,
            filler(0xB9),
            filler(0xBA),
        ]
    }

    fn decode_with(
        data: &[u8],
        accounts: &[Address],
        mint: &Address,
    ) -> Result<CarrierFacts, ProgramError> {
        decode(data, accounts, mint, &pinocchio_token::ID)
    }

    #[test]
    fn decode_refuses_a_wrong_account_count() {
        let mint = fixture_mint();
        let accounts = accounts_for(FIXTURE_OPEN, &mint, &pinocchio_token::ID);
        assert!(decode_with(FIXTURE_OPEN, &accounts[..], &mint).is_ok());
        assert_eq!(
            decode_with(FIXTURE_OPEN, &accounts[..10], &mint).unwrap_err(),
            IntentSolverError::CarrierAccountMismatch.into()
        );
    }

    #[test]
    fn decode_refuses_a_foreign_origin() {
        let mint = fixture_mint();
        let accounts = accounts_for(FIXTURE_OPEN, &mint, &pinocchio_token::ID);
        let mut data = fixture_open();
        // `origin_chain_id` is the u128 at 56..72.
        data[56..72].copy_from_slice(&1u128.to_le_bytes());
        assert_eq!(
            decode_with(&data, &accounts[..], &mint).unwrap_err(),
            IntentSolverError::CarrierDataMismatch.into()
        );
    }

    /// The order's `user` word disagrees with the account the settler debits:
    /// the carrier contradicts itself, refused before any slot is compared
    /// with the intent.
    #[test]
    fn decode_refuses_a_user_that_contradicts_its_account_list() {
        let mint = fixture_mint();
        let accounts = accounts_for(FIXTURE_OPEN, &mint, &pinocchio_token::ID);
        let mut data = fixture_open();
        data[8..40].copy_from_slice(&[0xEE; 32]);
        assert_eq!(
            decode_with(&data, &accounts[..], &mint).unwrap_err(),
            IntentSolverError::CarrierDataMismatch.into()
        );
    }

    #[test]
    fn decode_refuses_a_misplaced_order_context() {
        let mint = fixture_mint();
        let mut accounts = accounts_for(FIXTURE_OPEN, &mint, &pinocchio_token::ID);
        accounts[acc::ORDER_CONTEXT] = filler(0xEE);
        assert_eq!(
            decode_with(FIXTURE_OPEN, &accounts[..], &mint).unwrap_err(),
            IntentSolverError::CarrierAccountMismatch.into()
        );
    }

    /// Custody follows the verified source mint, not the decoded token word,
    /// and the custody slot itself is not read here — that comparison is the
    /// policy's, after the mint has been bound.
    #[test]
    fn decode_derives_custody_from_the_source_mint() {
        let mint = fixture_mint();
        let other_mint = filler(0x42);
        let mut accounts = accounts_for(FIXTURE_OPEN, &mint, &pinocchio_token::ID);
        accounts[acc::CUSTODY] = filler(0xEE);
        let order_context = order_context(&order_id(&FIXTURE_OPEN[8..])).unwrap();

        let facts = decode_with(FIXTURE_OPEN, &accounts[..], &mint).unwrap();
        assert_eq!(
            facts.expected_custody,
            associated_token_address(&order_context, &mint, &pinocchio_token::ID).unwrap()
        );

        let facts = decode_with(FIXTURE_OPEN, &accounts[..], &other_mint).unwrap();
        assert_eq!(
            facts.expected_custody,
            associated_token_address(&order_context, &other_mint, &pinocchio_token::ID).unwrap()
        );
        assert_eq!(
            facts.input_token, mint,
            "the decoded token word is reported unchanged"
        );
    }

    /// The three trust roots are pinned to LiFi's production deployment: a
    /// rotated oracle or settler word is refused while the bytes are walked.
    #[test]
    fn refuses_a_rotated_trust_root() {
        // `input_oracle` at 80, `outputs[0].oracle` at 156, `outputs[0].settler` at 188.
        for offset in [80usize, 156, 188] {
            let mut data = fixture_open();
            data[offset] ^= 0xFF;
            assert_eq!(
                parse_order(&data).unwrap_err(),
                IntentSolverError::CarrierDataMismatch.into(),
                "offset {offset}"
            );
        }
    }

    /// Rewrites the captured order to deliver on `chain_id` and name `oracle`
    /// (a 20-byte EVM address, as hex) as `outputs[0].oracle`.
    fn order_to(chain_id: u64, oracle: &str) -> Vec<u8> {
        let mut data = fixture_open();
        data[156..168].fill(0);
        for (i, byte) in data[168..188].iter_mut().enumerate() {
            *byte = u8::from_str_radix(&oracle[2 * i..2 * i + 2], 16).unwrap();
        }
        // `outputs[0].chain_id` is the third word of the output, big-endian.
        data[220..244].fill(0);
        data[244..252].copy_from_slice(&chain_id.to_be_bytes());
        data
    }

    /// LiFi's Wormhole oracle on each destination the lane serves, written out
    /// again here so a wrong byte in the pinned table fails a test.
    const WORMHOLE_ORACLES: [(u64, &str); 7] = [
        (1, "940a87f18ceb24e58c447851cbb3a57c6fa8d52c"),
        (10, "0068f705f4b6739671021c60104239cf94b2c75e"),
        (56, "940a87f18ceb24e58c447851cbb3a57c6fa8d52c"),
        (137, "6941d83e74d3da1c056e34eed97d1fc580ed7f5c"),
        (4663, "00ab70c0a23c3959b9e6c804776c6c27c6a9d7b6"),
        (8453, "935a2dd6ae8153f2c71fa8c1942e1fe0b5a82e72"),
        (42161, "e1718d27c1abdaa009aa8f4d3bef3afce7d81f80"),
    ];

    #[test]
    fn accepts_the_wormhole_oracle_of_each_served_destination() {
        assert_eq!(OUTPUT_ORACLES.len(), WORMHOLE_ORACLES.len());
        for (chain_id, oracle) in WORMHOLE_ORACLES {
            let order = parse_order(&order_to(chain_id, oracle)).unwrap();
            assert_eq!(order.terms.dest_chain_id, chain_id);
        }
    }

    /// The oracle is pinned to the destination: another chain's oracle is refused.
    #[test]
    fn refuses_the_oracle_of_another_destination() {
        for (chain_id, _) in WORMHOLE_ORACLES {
            for (other_chain, oracle) in WORMHOLE_ORACLES {
                // Ethereum and BNB Chain share one oracle address.
                let own = WORMHOLE_ORACLES
                    .iter()
                    .find(|(c, _)| *c == chain_id)
                    .unwrap()
                    .1;
                if other_chain == chain_id || oracle == own {
                    continue;
                }
                assert_eq!(
                    parse_order(&order_to(chain_id, oracle)).unwrap_err(),
                    IntentSolverError::CarrierDataMismatch.into(),
                    "{chain_id} with the oracle of {other_chain}"
                );
            }
        }
    }

    /// A destination outside the table has no pinned oracle, whichever one the
    /// order names: HyperEVM with LiFi's oracle there, Pharos with Base's.
    #[test]
    fn refuses_a_destination_without_a_pinned_oracle() {
        for (chain_id, oracle) in [
            (999u64, "3e81fdc6afd40a08d867c7d74ce31876f0dde590"),
            (1672, "935a2dd6ae8153f2c71fa8c1942e1fe0b5a82e72"),
        ] {
            assert_eq!(
                parse_order(&order_to(chain_id, oracle)).unwrap_err(),
                IntentSolverError::CarrierDataMismatch.into(),
                "chain {chain_id}"
            );
        }
    }

    /// The Polymer pair this lane pinned before is refused, whole or in part.
    #[test]
    fn refuses_the_retired_polymer_pair() {
        const POLYMER_STATE: [u8; 32] = [
            0x2e, 0xe0, 0x88, 0xac, 0xe4, 0xac, 0x03, 0x0d, 0x22, 0x66, 0xe5, 0x0d, 0x82, 0x9f,
            0xee, 0xac, 0x73, 0xd1, 0xac, 0xb1, 0x3e, 0x58, 0x25, 0xef, 0x83, 0x5d, 0x6f, 0x33,
            0x18, 0x80, 0x47, 0x96,
        ];
        const POLYMER_EVM_ORACLE: &str = "008c3800f3ad9b3b662d002e90cc00000000ee17";

        let mut input_only = fixture_open();
        input_only[80..112].copy_from_slice(&POLYMER_STATE);
        let output_only = order_to(8453, POLYMER_EVM_ORACLE);
        let mut both = output_only.clone();
        both[80..112].copy_from_slice(&POLYMER_STATE);

        for data in [input_only, output_only, both] {
            assert_eq!(
                parse_order(&data).unwrap_err(),
                IntentSolverError::CarrierDataMismatch.into()
            );
        }
    }

    /// `outputs[0].context` is either empty or the 37-byte exclusive-filler
    /// shape; any other length or tag is refused.
    #[test]
    fn refuses_a_malformed_exclusive_filler_context() {
        let data = fixture_open();
        // The zero callback length word sits at 348, the context length word at 352.
        let context_at = data.len() - 4 - 37;
        let with_context = |context: &[u8]| {
            let mut tampered = data[..context_at].to_vec();
            tampered.extend_from_slice(&(context.len() as u32).to_le_bytes());
            tampered.extend_from_slice(context);
            tampered
        };
        for context in [vec![0xE0u8; 36], vec![0xE0; 38], vec![0xE1; 37]] {
            assert_eq!(
                parse_order(&with_context(&context)).unwrap_err(),
                IntentSolverError::MalformedCarrierData.into(),
                "{} bytes, tag 0x{:02x}",
                context.len(),
                context[0]
            );
        }
        assert!(parse_order(&with_context(&[])).is_ok());
        assert!(parse_order(&with_context(&data[context_at + 4..])).is_ok());
    }

    /// Every field of the fact sheet is filled from the captured bytes: no zero
    /// refund time, custody derived rather than read.
    #[test]
    fn the_lifi_intents_decoder_fills_every_fact() {
        let mint = fixture_mint();
        let token_program = pinocchio_token::ID;
        let accounts = accounts_for(FIXTURE_OPEN, &mint, &token_program);
        let custody = accounts[acc::CUSTODY];

        let facts = decode(FIXTURE_OPEN, &accounts[..], &mint, &token_program).unwrap();

        let word = |range: core::ops::Range<usize>| -> [u8; 32] {
            FIXTURE_OPEN[range].try_into().unwrap()
        };
        assert_eq!(facts.input_token, mint);
        assert_eq!(facts.input_amount, 19_950_000);
        assert_eq!(
            facts.terms,
            Terms {
                dest_chain_id: 8453,
                recipient: word(316..348),
                dest_token: word(252..284),
            }
        );
        assert_eq!(facts.output_amount, 19_932_910);
        assert_eq!(
            facts.slots,
            Slots {
                funds_source: 1,
                source_ata: 3,
                mint: 7,
                token_program: 8,
                rent_payer: 0,
                custody: 6,
            }
        );
        assert_eq!(facts.expected_custody, custody);
        assert_eq!(facts.refund_after, 1_789_755_579);
    }
}
