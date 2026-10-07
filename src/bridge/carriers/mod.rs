//! The carrier registry: every carrier program this build can decode, one
//! module per carrier.
//!
//! A carrier is admitted by adding its module here, its entry to
//! [`REGISTERED_CARRIERS`] and its arm to [`decode_carrier`]. `cpi_scan::bind_accounts`
//! refuses a batch unless exactly one CPI targets a member of that set, so the
//! registry is also the set of programs `execute_bridge` accepts as a carrier.

pub mod lifi_intents;

use pinocchio::{error::ProgramError, Address};

use crate::bridge::facts::{CarrierDecoder, CarrierFacts, DecodeCtx, InnerAccounts};
use crate::errors::IntentSolverError;

/// A carrier this build admits, with the policy values that belong to it rather
/// than to every carrier.
pub struct CarrierEntry {
    pub program_id: Address,
    /// The longest, in seconds after execution, the carrier may hold the deposit
    /// before its own refund opens. `policy::bind` refuses an order whose
    /// `refund_after` lies further out. Required, so no carrier is admitted
    /// without one.
    pub max_refund_horizon: u64,
}

/// Every carrier this build can decode. `bind_accounts` refuses a batch unless
/// exactly one CPI targets a member of this set.
pub const REGISTERED_CARRIERS: &[CarrierEntry] = &[CarrierEntry {
    program_id: lifi_intents::PROGRAM_ID,
    // Three days, the EVM lane's bound for the same carrier (D43). The order
    // server sets `expires` about 48 hours after the quote.
    max_refund_horizon: 3 * 24 * 60 * 60,
}];

/// The registry entry for `program_id`, if it is a registered carrier.
pub fn registered_carrier(program_id: &Address) -> Option<&'static CarrierEntry> {
    REGISTERED_CARRIERS
        .iter()
        .find(|entry| &entry.program_id == program_id)
}

pub fn is_registered_carrier(program_id: &Address) -> bool {
    registered_carrier(program_id).is_some()
}

/// Decodes with the carrier that owns `program_id`.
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
) -> Result<CarrierFacts, ProgramError> {
    if program_id == &lifi_intents::PROGRAM_ID {
        return lifi_intents::LifiIntents::decode(inner_data, inner_accounts, ctx);
    }
    Err(IntentSolverError::NoCarrierCpi.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::facts::Slots;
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

    /// The lifiIntents entry lets the carrier hold a deposit for three days
    /// before its refund opens, as the EVM lane does (D43).
    #[test]
    fn the_lifi_intents_entry_allows_three_days() {
        let entry = registered_carrier(&lifi_intents::PROGRAM_ID).unwrap();
        assert_eq!(entry.max_refund_horizon, 259_200);
        assert!(registered_carrier(&pinocchio_token::ID).is_none());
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
    /// bytes: no zero refund word, no zero refund time, custody derived rather
    /// than read. A decoder that could not fill a field would not be
    /// admissible, so this pins that the coverage cannot silently loosen.
    #[test]
    fn the_lifi_intents_decoder_fills_every_fact() {
        let user = Address::new_from_array(word(8..40));
        let mint = Address::new_from_array(word(112..144));
        let token_program = pinocchio_token::ID;
        let order_context =
            lifi_intents::order_context(&lifi_intents::order_id(&FIXTURE_OPEN[8..])).unwrap();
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

        let facts =
            decode_carrier(&lifi_intents::PROGRAM_ID, FIXTURE_OPEN, &accounts[..], &ctx).unwrap();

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
        assert_eq!(facts.expected_custody, custody);
        assert_eq!(facts.refund_recipient, user);
        assert_ne!(facts.refund_recipient, Address::new_from_array([0u8; 32]));
        assert_eq!(facts.refund_after, 1_789_755_579);
    }
}
