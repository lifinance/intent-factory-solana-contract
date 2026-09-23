//! The `lifiIntents` carrier arm: LiFi's own OIF `InputSettlerEscrow` on Solana.
//!
//! The carrier instruction is `open(order: StandardOrder)`, and its Borsh-encoded
//! argument *is* the intent: source user, input mint and amount, destination chain,
//! output token, recipient, exact output amount and both deadlines are all in the
//! bytes this program is about to execute. Nothing has to be taken on trust from
//! the quote, and no external evidence has to be forwarded.
//!
//! Custody is equally self-evident: every account the settler uses derives from
//! `order_id = keccak256(borsh(order))`, so the escrow token account can be
//! recomputed here from the same bytes and compared to the account the caller
//! passed — proving where the value lands without reading a single account.
//!
//! What this arm deliberately does *not* check: the oracle, settler and prover
//! pins inside the order. They are the carrier's internal plumbing rather than
//! the user's intent, they are enforced by the settler itself, and hashing them
//! into the deposit address would make the address carrier-specific. The solver
//! pins them off-chain, where they can change without a program upgrade.
//!
//! Layout verified byte-for-byte against a live mainnet `open`
//! (`5SB7LgJG…HSYZh`, slot 447542629) and a live sponsored PDA-source route; the
//! captures live in the monorepo at `docs/solana-program/fixtures/lifiintents/`.

use pinocchio::{error::ProgramError, AccountView, Address};

use crate::bridge::commitment::PartialTerms;
use crate::bridge::reader::{
    assert_consumed, read_bytes32, read_len_prefixed, read_u128_le, read_u256_be_as_u128,
    read_u256_be_as_u64, read_u32_le,
};
use crate::bridge::{Arm, BindCtx};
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

/// Seed of the per-order context PDA the escrow token account belongs to.
pub const ORDER_CONTEXT_SEED: &[u8] = b"order_context";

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
/// order is walked to keep the parse exact, then dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenOrder {
    pub user: Address,
    pub origin_chain_id: u128,
    pub expires: u32,
    pub fill_deadline: u32,
    pub input_token: Address,
    pub input_amount: u64,
    pub dest_chain_id: u64,
    pub dest_token: [u8; 32],
    pub output_amount: u128,
    pub recipient: [u8; 32],
    pub order_id: [u8; 32],
}

/// `order_id = keccak256(borsh(order))` — the discriminator is not part of the
/// preimage. Verified against the live `open`: the resulting id reproduces the
/// settler's own `order_context` and `consumed_order` PDAs.
pub fn order_id(inner_data: &[u8]) -> Result<[u8; 32], ProgramError> {
    let body = inner_data
        .get(8..)
        .ok_or(IntentSolverError::UnknownCarrierInstruction)?;
    Ok(solana_keccak_hasher::hashv(&[body]).to_bytes())
}

pub struct LifiIntents;

impl Arm for LifiIntents {
    const PROGRAM_ID: Address = PROGRAM_ID;
    /// The order carries every term, so no hint is ever accepted.
    const UNBINDABLE_MASK: u8 = 0;
    type Decoded = OpenOrder;

    /// Walks the Borsh `StandardOrder` at its verified offsets.
    ///
    /// Single-output only: a multi-output order would deliver to more than one
    /// destination while the commitment can describe just one, so it is refused
    /// rather than partially bound. A non-empty `callback_data` is refused for
    /// the same reason — it is a destination call this intent never authorized.
    fn decode(inner_data: &[u8]) -> Result<OpenOrder, ProgramError> {
        let discriminator = inner_data
            .get(..8)
            .ok_or(IntentSolverError::UnknownCarrierInstruction)?;
        if discriminator != OPEN_DISCRIMINATOR {
            return Err(IntentSolverError::UnknownCarrierInstruction.into());
        }

        let mut cursor = 8usize;
        let user = read_address(inner_data, &mut cursor)?;
        let _nonce = read_u128_le(inner_data, &mut cursor)?;
        let origin_chain_id = read_u128_le(inner_data, &mut cursor)?;
        let expires = read_u32_le(inner_data, &mut cursor)?;
        let fill_deadline = read_u32_le(inner_data, &mut cursor)?;
        let _input_oracle = read_address(inner_data, &mut cursor)?;
        let input_token = read_address(inner_data, &mut cursor)?;
        let input_amount = read_u64_le(inner_data, &mut cursor)?;

        let outputs_len = read_u32_le(inner_data, &mut cursor)?;
        if outputs_len != 1 {
            return Err(IntentSolverError::MalformedCarrierData.into());
        }

        let _oracle = read_bytes32(inner_data, &mut cursor)?;
        let _settler = read_bytes32(inner_data, &mut cursor)?;
        let dest_chain_id = read_u256_be_as_u64(inner_data, &mut cursor)?;
        let dest_token = read_bytes32(inner_data, &mut cursor)?;
        let output_amount = read_u256_be_as_u128(inner_data, &mut cursor)?;
        let recipient = read_bytes32(inner_data, &mut cursor)?;

        let callback_data = read_len_prefixed(inner_data, &mut cursor)?;
        if !callback_data.is_empty() {
            return Err(IntentSolverError::MalformedCarrierData.into());
        }
        // The exclusive-solver context is the carrier's own scheduling data; it
        // is walked so the parse stays exact, and otherwise ignored.
        let _context = read_len_prefixed(inner_data, &mut cursor)?;

        assert_consumed(cursor, inner_data.len())?;

        Ok(OpenOrder {
            user,
            origin_chain_id,
            expires,
            fill_deadline,
            input_token,
            input_amount,
            dest_chain_id,
            dest_token,
            output_amount,
            recipient,
            order_id: order_id(inner_data)?,
        })
    }

    /// Binds the decoded order to this execution.
    ///
    /// `sponsor == executor` matters beyond bookkeeping: the sponsor pays the
    /// order's rent and is refunded it when the order finalises or refunds, so
    /// letting it be any other account would hand a third party the executor's
    /// lamports.
    fn policy(
        order: &OpenOrder,
        ctx: &BindCtx,
        inner_accounts: &[AccountView],
    ) -> Result<(), ProgramError> {
        if inner_accounts.len() != OPEN_INNER_ACCOUNTS {
            return Err(IntentSolverError::CarrierAccountMismatch.into());
        }

        // The order must spend THIS intent's funds, from this intent's mint, on
        // this chain.
        if &order.user != ctx.pda {
            return Err(IntentSolverError::CarrierDataMismatch.into());
        }
        if &order.input_token != ctx.mint {
            return Err(IntentSolverError::CarrierDataMismatch.into());
        }
        if order.origin_chain_id != SOLANA_ORIGIN_CHAIN_ID {
            return Err(IntentSolverError::CarrierDataMismatch.into());
        }

        // The carrier must receive at least what the intent committed to.
        if order.input_amount < ctx.min_amount {
            return Err(IntentSolverError::BridgeAmountBelowMin.into());
        }
        // ...and must promise the depositor at least the committed destination
        // output. Together the two floors bind both legs: what the carrier takes
        // here and what it owes there.
        if order.output_amount < ctx.min_out {
            return Err(IntentSolverError::BridgeOutputBelowMin.into());
        }

        // An order whose fill window has closed can only ever be refunded, so
        // opening one would strand the deposit for the refund delay.
        if ctx.now >= i64::from(order.fill_deadline) {
            return Err(IntentSolverError::BridgeDeadlineExpired.into());
        }
        // The settler requires `fill_deadline <= expires`; refuse before paying
        // for a CPI that cannot succeed.
        if order.fill_deadline > order.expires {
            return Err(IntentSolverError::BridgeDeadlineOrder.into());
        }

        let pda_ata = ctx
            .pda_ata
            .ok_or(IntentSolverError::CarrierAccountMismatch)?;
        let slot = |i: usize| inner_accounts[i].address();
        if slot(acc::SPONSOR) != ctx.executor
            || slot(acc::USER) != ctx.pda
            || slot(acc::USER_TOKEN) != pda_ata
            || slot(acc::MINT) != ctx.mint
            || slot(acc::TOKEN_PROGRAM) != ctx.from_program
        {
            return Err(IntentSolverError::CarrierAccountMismatch.into());
        }

        Ok(())
    }

    fn partial_terms(order: &OpenOrder) -> PartialTerms {
        PartialTerms {
            dest_chain_id: Some(order.dest_chain_id),
            recipient: Some(order.recipient),
            dest_token: Some(order.dest_token),
        }
    }

    fn amount(order: &OpenOrder) -> u64 {
        order.input_amount
    }

    /// Recomputes the escrow token account from the order bytes.
    ///
    /// `order_context = PDA(["order_context", order_id])` and the custody account
    /// is its canonical ATA for the source mint. Deriving both here — rather than
    /// trusting the account the caller placed in the CPI — is what makes "the
    /// funds went to this carrier's escrow for this exact order" a fact the
    /// program establishes on its own.
    ///
    /// Returns the inner slot the instruction snapshots, so no header account
    /// carries what the carrier's own account list already does.
    fn custody_account(
        order: &OpenOrder,
        ctx: &BindCtx,
        inner_accounts: &[AccountView],
    ) -> Result<(usize, Address), ProgramError> {
        let (order_context, _bump) =
            Address::derive_program_address(&[ORDER_CONTEXT_SEED, &order.order_id], &PROGRAM_ID)
                .ok_or(IntentSolverError::CustodyAccountMismatch)?;

        if inner_accounts[acc::ORDER_CONTEXT].address() != &order_context {
            return Err(IntentSolverError::CarrierAccountMismatch.into());
        }

        let custody = associated_token_address(&order_context, ctx.mint, ctx.from_program)?;
        if inner_accounts[acc::CUSTODY].address() != &custody {
            return Err(IntentSolverError::CustodyAccountMismatch.into());
        }

        Ok((acc::CUSTODY, custody))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `open` instruction data of a live sponsored PDA-source route
    /// (20 USDC Solana → Base USDC, `fromAddress` = off-curve PDA,
    /// `svmSponsor` = executor), captured from `li.quest` on 2026-09-16 and
    /// byte-identical in shape to the mainnet `open` at slot 447542629.
    ///
    /// Decoding the real bytes — rather than a hand-assembled lookalike — is
    /// what makes these tests evidence: if the carrier changes its layout, the
    /// recapture fails here rather than on a funded bundle.
    const FIXTURE_OPEN: &[u8] =
        include_bytes!("../../../tests/fixtures/lifi_intents_open_sponsored.bin");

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
        let order = LifiIntents::decode(FIXTURE_OPEN).unwrap();

        assert_eq!(order.origin_chain_id, SOLANA_ORIGIN_CHAIN_ID);
        assert_eq!(order.input_amount, 19_950_000);
        assert_eq!(order.output_amount, 19_932_910);
        assert_eq!(order.dest_chain_id, 8453);
        assert_eq!(order.expires, 1_789_755_579);
        assert_eq!(order.fill_deadline, 1_789_589_979);
        assert!(order.fill_deadline <= order.expires);

        // Base USDC and the EVM recipient of the captured route.
        assert_eq!(
            order.dest_token,
            evm_word([
                0x83, 0x35, 0x89, 0xfc, 0xd6, 0xed, 0xb6, 0xe0, 0x8f, 0x4c, 0x7c, 0x32, 0xd4, 0xf7,
                0x1b, 0x54, 0xbd, 0xa0, 0x29, 0x13
            ])
        );
        assert_eq!(
            order.recipient,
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
            LifiIntents::decode(&data).unwrap_err(),
            IntentSolverError::UnknownCarrierInstruction.into()
        );
        assert_eq!(
            LifiIntents::decode(&data[..4]).unwrap_err(),
            IntentSolverError::UnknownCarrierInstruction.into()
        );
    }

    #[test]
    fn refuses_multi_output_orders() {
        let mut data = fixture_open();
        data[152..156].copy_from_slice(&2u32.to_le_bytes());
        assert_eq!(
            LifiIntents::decode(&data).unwrap_err(),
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
            LifiIntents::decode(&tampered).unwrap_err(),
            IntentSolverError::MalformedCarrierData.into()
        );
    }

    #[test]
    fn refuses_trailing_and_truncated_payloads() {
        let mut trailing = fixture_open();
        trailing.push(0);
        assert_eq!(
            LifiIntents::decode(&trailing).unwrap_err(),
            IntentSolverError::MalformedCarrierData.into()
        );

        let data = fixture_open();
        for width in 8..data.len() {
            assert!(LifiIntents::decode(&data[..width]).is_err());
        }
    }

    #[test]
    fn refuses_a_chain_id_beyond_u64() {
        let mut data = fixture_open();
        // outputs[0] starts at 156; chain_id is the third 32-byte word.
        data[156 + 64] = 1;
        assert_eq!(
            LifiIntents::decode(&data).unwrap_err(),
            IntentSolverError::MalformedCarrierData.into()
        );
    }

    #[test]
    fn refuses_an_output_amount_beyond_u128() {
        let mut data = fixture_open();
        // outputs[0] starts at 156; amount is the fifth 32-byte word, at 284.
        data[284 + 15] = 1;
        assert_eq!(
            LifiIntents::decode(&data).unwrap_err(),
            IntentSolverError::MalformedCarrierData.into()
        );
    }

    #[test]
    fn order_id_excludes_the_discriminator() {
        let data = fixture_open();
        let expected = solana_keccak_hasher::hashv(&[&data[8..]]).to_bytes();
        assert_eq!(order_id(&data).unwrap(), expected);
    }
}
