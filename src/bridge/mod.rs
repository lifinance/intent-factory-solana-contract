//! Cross-chain (v2) intent support: the carrier registry and the pieces
//! `execute_bridge` composes.
//!
//! A v1 intent proves delivery by balance delta on this chain. A cross-chain
//! intent cannot — the value leaves through a carrier and arrives elsewhere — so
//! v2 proves two different things instead:
//!
//! * **Terms** — the carrier instruction about to be executed is decoded, its
//!   user-facing terms (destination chain, recipient, token) are rebuilt from the
//!   bytes, and the deposit address is re-derived from them. A route that would
//!   deliver anywhere other than what the depositor was promised produces a
//!   different address and cannot be executed. See `commitment`.
//! * **Custody** — the account the carrier credits is re-derived from the same
//!   bytes and the existing balance-delta machinery asserts the funds arrived
//!   there. See each arm's `custody_account`.
//!
//! Neither proof names a carrier in the commitment: the arm is chosen by the
//! program id of the one registered carrier CPI in the batch, so a bundle stays
//! free to route through any admitted carrier at solve time — the same latitude
//! the EVM side has, with a stronger on-chain check than it can make.

pub mod commitment;
pub mod cpi_scan;
pub mod lifi_intents;
pub mod log;
pub mod prefix;
pub mod reader;

use pinocchio::{error::ProgramError, AccountView, Address};

use crate::bridge::commitment::PartialTerms;
use crate::errors::IntentSolverError;

/// What an arm may inspect when binding its decoded instruction to this
/// execution. Everything here is already proven by the caller: `pda` is the
/// address being derived, `mint` came from `verify_spl_source_ata`, and
/// `executor` signed the transaction.
pub struct BindCtx<'a> {
    pub executor: &'a Address,
    pub pda: &'a Address,
    /// The intent's source ATA; `None` on the native-SOL source path.
    pub pda_ata: Option<&'a Address>,
    pub mint: &'a Address,
    pub from_program: &'a Address,
    pub min_amount: u64,
    /// The committed destination-output floor, in raw units of `dest_token` on
    /// `dest_chain_id`. Compared against what the carrier promises: the program
    /// can observe nothing on the destination, so the promise is the leg it binds.
    pub min_out: u128,
    /// `Clock::unix_timestamp` at execution.
    pub now: i64,
}

/// The contract a carrier arm implements.
///
/// Written as a trait so a second carrier has a checklist rather than a pattern
/// to imitate, and so `UNBINDABLE_MASK` is a compile-time constant of the arm
/// rather than a value threaded through call sites.
pub trait Arm {
    /// The carrier program this arm decodes.
    const PROGRAM_ID: Address;
    /// Terms this carrier's wire format cannot express, and which the caller may
    /// therefore supply as hints. Every other term must come from the bytes.
    const UNBINDABLE_MASK: u8;
    type Decoded;

    /// Parses the carrier instruction. Pure: no account access, no clock.
    fn decode(inner_data: &[u8]) -> Result<Self::Decoded, ProgramError>;

    /// Binds the decoded instruction to this intent and refuses anything the
    /// program will not execute (wrong source, stale deadlines, short amount).
    fn policy(
        decoded: &Self::Decoded,
        ctx: &BindCtx,
        inner_accounts: &[AccountView],
    ) -> Result<(), ProgramError>;

    /// The user-facing terms recovered from the bytes.
    fn partial_terms(decoded: &Self::Decoded) -> PartialTerms;

    /// The amount the carrier instruction says it will pull, which the custody
    /// delta must equal exactly.
    fn amount(decoded: &Self::Decoded) -> u64;

    /// Re-derives the account the carrier credits and names the inner-account
    /// slot that must hold it, so the instruction snapshots custody from the
    /// carrier's own slice rather than from an extra header account.
    fn custody_account(
        decoded: &Self::Decoded,
        ctx: &BindCtx,
        inner_accounts: &[AccountView],
    ) -> Result<(usize, Address), ProgramError>;
}

/// Every carrier program this build can decode. `bind_accounts` refuses a batch
/// unless exactly one CPI targets a member of this set.
pub const REGISTERED_CARRIERS: &[Address] = &[lifi_intents::PROGRAM_ID];

pub fn is_registered_carrier(program_id: &Address) -> bool {
    REGISTERED_CARRIERS.iter().any(|id| id == program_id)
}

/// One decoded carrier instruction.
///
/// An enum rather than a `dyn Arm`: dispatch is a `match` the compiler can see
/// through, and no vtable reaches the deployed binary.
#[derive(Debug)]
pub enum Carrier {
    LifiIntents(lifi_intents::OpenOrder),
}

impl Carrier {
    /// Decodes with the arm that owns `program_id`.
    ///
    /// Only ever called for a program `is_registered_carrier` accepted, so the
    /// fallback is unreachable; it refuses rather than panicking.
    pub fn decode(program_id: &Address, inner_data: &[u8]) -> Result<Self, ProgramError> {
        if program_id == &lifi_intents::PROGRAM_ID {
            return Ok(Carrier::LifiIntents(lifi_intents::LifiIntents::decode(
                inner_data,
            )?));
        }
        Err(IntentSolverError::NoCarrierCpi.into())
    }

    pub fn policy(
        &self,
        ctx: &BindCtx,
        inner_accounts: &[AccountView],
    ) -> Result<(), ProgramError> {
        match self {
            Carrier::LifiIntents(order) => {
                lifi_intents::LifiIntents::policy(order, ctx, inner_accounts)
            }
        }
    }

    pub fn unbindable_mask(&self) -> u8 {
        match self {
            Carrier::LifiIntents(_) => lifi_intents::LifiIntents::UNBINDABLE_MASK,
        }
    }

    pub fn partial_terms(&self) -> PartialTerms {
        match self {
            Carrier::LifiIntents(order) => lifi_intents::LifiIntents::partial_terms(order),
        }
    }

    pub fn amount(&self) -> u64 {
        match self {
            Carrier::LifiIntents(order) => lifi_intents::LifiIntents::amount(order),
        }
    }

    pub fn custody_account(
        &self,
        ctx: &BindCtx,
        inner_accounts: &[AccountView],
    ) -> Result<(usize, Address), ProgramError> {
        match self {
            Carrier::LifiIntents(order) => {
                lifi_intents::LifiIntents::custody_account(order, ctx, inner_accounts)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_registry_recognises_exactly_its_members() {
        assert!(is_registered_carrier(&lifi_intents::PROGRAM_ID));
        assert!(!is_registered_carrier(&Address::new_from_array([0u8; 32])));
        assert!(!is_registered_carrier(&pinocchio_token::ID));
        assert!(!is_registered_carrier(&pinocchio_system::ID));
    }

    #[test]
    fn decode_refuses_an_unregistered_program() {
        assert_eq!(
            Carrier::decode(&pinocchio_token::ID, &[0u8; 8]).unwrap_err(),
            IntentSolverError::NoCarrierCpi.into()
        );
    }
}
