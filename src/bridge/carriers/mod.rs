//! The carrier registry: every carrier program this build can decode, one
//! module per carrier.
//!
//! A carrier is admitted by adding its module here, its program id to
//! [`REGISTERED_CARRIERS`] and its arm to [`decode_carrier`]. `cpi_scan::bind_accounts`
//! refuses a batch unless exactly one CPI targets a member of that set, so the
//! registry is also the gate on which programs `execute_bridge` will ever sign for.

pub mod lifi_intents;

use pinocchio::{error::ProgramError, Address};

use crate::bridge::facts::{CarrierDecoder, CarrierFacts, DecodeCtx, InnerAccounts};
use crate::errors::IntentSolverError;

/// Every carrier program this build can decode. `bind_accounts` refuses a batch
/// unless exactly one CPI targets a member of this set.
pub const REGISTERED_CARRIERS: &[Address] = &[lifi_intents::PROGRAM_ID];

pub fn is_registered_carrier(program_id: &Address) -> bool {
    REGISTERED_CARRIERS.iter().any(|id| id == program_id)
}

/// Decodes with the carrier that owns `program_id`, returning its facts and the
/// mask of terms it cannot bind.
///
/// A `match` on the program id rather than a `dyn` dispatch: the compiler sees
/// through it and no vtable reaches the deployed binary. Only ever called for a
/// program `is_registered_carrier` accepted, so the fallback is unreachable; it
/// refuses rather than panicking.
pub fn decode_carrier<A: InnerAccounts + ?Sized>(
    program_id: &Address,
    inner_data: &[u8],
    inner_accounts: &A,
    ctx: &DecodeCtx,
) -> Result<(CarrierFacts, u8), ProgramError> {
    if program_id == &lifi_intents::PROGRAM_ID {
        return run::<lifi_intents::LifiIntents, A>(inner_data, inner_accounts, ctx);
    }
    Err(IntentSolverError::NoCarrierCpi.into())
}

fn run<D: CarrierDecoder, A: InnerAccounts + ?Sized>(
    inner_data: &[u8],
    inner_accounts: &A,
    ctx: &DecodeCtx,
) -> Result<(CarrierFacts, u8), ProgramError> {
    Ok((
        D::decode(inner_data, inner_accounts, ctx)?,
        D::UNBINDABLE_MASK,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::facts::{Settlement, Slots};
    use crate::helpers::associated_token_address;

    /// The captured sponsored `open` (see `carriers/lifi_intents.rs`).
    const FIXTURE_OPEN: &[u8] =
        include_bytes!("../../../tests/fixtures/lifi_intents_open_sponsored.bin");

    fn word(range: core::ops::Range<usize>) -> [u8; 32] {
        FIXTURE_OPEN[range].try_into().unwrap()
    }

    fn filler(byte: u8) -> Address {
        Address::new_from_array([byte; 32])
    }

    #[test]
    fn the_registry_recognises_exactly_its_members() {
        assert!(is_registered_carrier(&lifi_intents::PROGRAM_ID));
        assert!(!is_registered_carrier(&Address::new_from_array([0u8; 32])));
        assert!(!is_registered_carrier(&pinocchio_token::ID));
        assert!(!is_registered_carrier(&pinocchio_system::ID));
    }

    #[test]
    fn decode_carrier_refuses_an_unregistered_program() {
        let mint = filler(7);
        let ctx = DecodeCtx {
            mint: &mint,
            from_program: &pinocchio_token::ID,
        };
        let accounts: [Address; 0] = [];
        assert_eq!(
            decode_carrier(&pinocchio_token::ID, &[0u8; 8], &accounts[..], &ctx).unwrap_err(),
            IntentSolverError::NoCarrierCpi.into()
        );
    }

    /// Every field of the lifiIntents fact sheet is filled from the captured
    /// bytes: no zero refund word, no zero deadline, custody derived rather than
    /// read. A decoder that could not fill a field would not be admissible, so
    /// this pins that today's coverage cannot silently loosen.
    #[test]
    fn the_lifi_intents_decoder_fills_every_fact() {
        let user = Address::new_from_array(word(8..40));
        let mint = Address::new_from_array(word(112..144));
        let token_program = pinocchio_token::ID;
        let order_context =
            lifi_intents::order_context(&lifi_intents::order_id(FIXTURE_OPEN).unwrap()).unwrap();
        let custody = associated_token_address(&order_context, &mint, &token_program).unwrap();
        let accounts = [
            filler(0xA0),
            user,
            filler(0xA2),
            filler(0xA3),
            order_context,
            filler(0xA5),
            custody,
            mint,
            token_program,
            filler(0xA9),
            filler(0xAA),
        ];
        let ctx = DecodeCtx {
            mint: &mint,
            from_program: &token_program,
        };

        let (facts, mask) =
            decode_carrier(&lifi_intents::PROGRAM_ID, FIXTURE_OPEN, &accounts[..], &ctx).unwrap();

        assert_eq!(mask, 0);
        assert_eq!(facts.settlement, Settlement::Filled);
        assert_eq!(
            facts.settlement,
            <lifi_intents::LifiIntents as CarrierDecoder>::SETTLEMENT
        );
        assert_eq!(facts.input_token, mint);
        assert_eq!(facts.input_amount, 19_950_000);
        assert_eq!(facts.dest_chain_id, 8453);
        assert_eq!(facts.dest_token, word(252..284));
        assert_eq!(facts.recipient, word(316..348));
        assert_eq!(facts.output_amount, 19_932_910);
        assert!(!facts.destination_call);
        assert_eq!(
            facts.slots,
            Slots {
                funds_source: 1,
                source_ata: 3,
                mint: Some(7),
                token_program: Some(8),
                rent_payer: Some(0),
                custody: 6,
            }
        );
        assert_eq!(facts.inner_account_count, 11);
        assert_eq!(facts.expected_custody, custody);
        assert_eq!(facts.refund_recipient, user);
        assert_ne!(facts.refund_recipient, Address::new_from_array([0u8; 32]));
        assert_eq!(facts.fill_deadline, 1_789_589_979);
        assert_eq!(facts.refund_after, 1_789_755_579);
        assert!(facts.fill_deadline <= facts.refund_after);
    }
}
