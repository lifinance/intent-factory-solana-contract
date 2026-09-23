//! The decoder/execution contract: what a carrier decoder returns and what the
//! generic policy binds.
//!
//! A decoder owns *shape*: the discriminator, the byte walk at verified offsets,
//! exact consumption, its own refusals (a single output, empty callback data,
//! its origin pin), its slot constants and its custody derivation. It returns
//! [`CarrierFacts`] and nothing else — no verdict and no comparison with the
//! intent. `policy::bind` owns every comparison against the committed intent
//! and runs the same way for every carrier.
//!
//! Two conventions carry error codes and hold for every decoder:
//!
//! * A decoder compares its bytes only against **its own** inner account list
//!   and [`DecodeCtx`]. It never sees the intent PDA, the executor or the floors
//!   — `DecodeCtx` has two fields on purpose — so a mismatch it reports is the
//!   carrier contradicting itself, and a mismatch with the intent is always the
//!   policy's to report.
//! * `expected_custody` is derived from `ctx.mint`, the verified source mint,
//!   never from the decoded input token. A tampered token word therefore
//!   surfaces as `CarrierDataMismatch` at the policy, as it did before the
//!   split, rather than as a custody mismatch during decoding.

use pinocchio::{error::ProgramError, AccountView, Address};

use crate::bridge::commitment::Terms;

/// How the carrier settles when nobody fills.
///
/// `Filled`: a third party decides whether to deliver, so the carrier carries a
/// refund recipient and time words, and the policy binds the recipient.
/// `Final`: the source call irrevocably obligates the protocol and no refund
/// word exists. No admitted carrier is `Final` today; the variant exists so the
/// policy states both rules rather than assuming one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settlement {
    Filled,
    Final,
}

/// Where the carrier's own account list keeps the accounts the policy binds.
/// Indices are into the inner accounts: the CPI block's callee is stripped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slots {
    /// The signer the carrier debits — must be the intent PDA.
    pub funds_source: usize,
    /// The token account the carrier debits — must be the PDA's source ATA.
    pub source_ata: usize,
    pub mint: Option<usize>,
    pub token_program: Option<usize>,
    /// The account paying the carrier's rent — must be the executor when present.
    pub rent_payer: Option<usize>,
    /// The account the carrier credits; the instruction snapshots it for the delta.
    pub custody: usize,
}

/// One carrier instruction, normalized.
///
/// Every delivery field is required. A carrier that cannot express one from its
/// bytes, its own account list or a canonical table it vendors is not
/// admissible, rather than admitted with a hole the policy would have to skip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CarrierFacts {
    pub settlement: Settlement,

    // Delivery layer.
    pub input_token: Address,
    /// What the carrier pulls; the custody delta must equal it exactly.
    pub input_amount: u64,
    pub dest_chain_id: u64,
    pub recipient: [u8; 32],
    pub dest_token: [u8; 32],
    /// The output the carrier promises, compared against the committed floor.
    pub output_amount: u128,
    /// Whether the route carries a destination call. Must be provably `false`.
    pub destination_call: bool,

    // Funds-source layer.
    pub slots: Slots,
    pub inner_account_count: usize,
    /// Re-derived from the bytes and `DecodeCtx`, never read off the accounts.
    pub expected_custody: Address,

    // Failure layer (`Filled`). Reported by the decoder; the policy binds the
    // refund recipient. The time words are not checked on-chain (EXBE-615):
    // the settler enforces its own window.
    pub refund_recipient: Address,
    pub fill_deadline: u64,
    pub refund_after: u64,
}

impl CarrierFacts {
    /// The user-facing terms the commitment is rebuilt from.
    pub fn terms(&self) -> Terms {
        Terms {
            dest_chain_id: self.dest_chain_id,
            recipient: self.recipient,
            dest_token: self.dest_token,
        }
    }
}

/// What a decoder may consult besides the carrier's own bytes and accounts: the
/// verified source mint and its token program. Nothing about the intent.
pub struct DecodeCtx<'a> {
    pub mint: &'a Address,
    pub from_program: &'a Address,
}

/// The carrier's inner account list, seen only as addresses.
///
/// Implemented for `[AccountView]` in the program and for `[Address]` in unit
/// tests, so decoders and the policy are testable without fabricating account
/// views, which pinocchio does not let a test construct.
pub trait InnerAccounts {
    fn count(&self) -> usize;
    fn address_at(&self, index: usize) -> Option<&Address>;
}

impl InnerAccounts for [AccountView] {
    fn count(&self) -> usize {
        self.len()
    }

    fn address_at(&self, index: usize) -> Option<&Address> {
        self.get(index).map(|account| account.address())
    }
}

#[cfg(test)]
impl InnerAccounts for [Address] {
    fn count(&self) -> usize {
        self.len()
    }

    fn address_at(&self, index: usize) -> Option<&Address> {
        self.get(index)
    }
}

/// The contract a carrier decoder implements.
///
/// A trait so a second carrier has a checklist rather than a pattern to imitate,
/// and so its constants are compile-time facts of the decoder rather than values
/// threaded through call sites.
pub trait CarrierDecoder {
    /// The carrier program this decoder understands.
    const PROGRAM_ID: Address;
    const SETTLEMENT: Settlement;
    /// Terms this carrier's wire format cannot express, which the caller may
    /// therefore supply as hints. Zero for every admitted carrier.
    const UNBINDABLE_MASK: u8;

    /// Parses the carrier instruction and checks it against the carrier's own
    /// account list. Refuses malformed or self-contradicting input; never
    /// compares anything with the intent.
    fn decode<A: InnerAccounts + ?Sized>(
        inner_data: &[u8],
        inner_accounts: &A,
        ctx: &DecodeCtx,
    ) -> Result<CarrierFacts, ProgramError>;
}
