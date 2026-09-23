//! The generic bind: every comparison between a carrier's [`CarrierFacts`] and
//! the intent being executed, in one place and in one order, for every carrier.
//!
//! The decoder proved the carrier instruction is well-formed and consistent with
//! its own account list. This module proves it is *this intent's*: the right
//! mint and floors, the PDA in the slots the carrier debits, the executor paying
//! the carrier's rent, and the custody slot holding the account the decoder
//! derived. The order of the checks is part of the contract — it is what the
//! tamper suite pins — so a new check is appended where its code lands today
//! rather than inserted ahead of an existing one.

use pinocchio::{error::ProgramError, Address};

use crate::bridge::commitment::{PartialTerms, Terms};
use crate::bridge::facts::{CarrierFacts, InnerAccounts, Settlement};
use crate::errors::IntentSolverError;

/// What the policy compares the facts against. Everything here is already
/// proven by the caller: `pda` is the address being derived, `mint` came from
/// `verify_spl_source_ata`, and `executor` signed the transaction.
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

/// What `bind` hands back to the instruction: the slot to snapshot, the address
/// it must hold, the amount the delta must equal, and the terms to commit.
pub struct Bound {
    pub custody_slot: usize,
    pub expected_custody: Address,
    pub input_amount: u64,
    pub terms: Terms,
}

impl Bound {
    /// The terms as `resolve_terms` takes them: every one bound by the carrier.
    pub fn partial_terms(&self) -> PartialTerms {
        PartialTerms {
            dest_chain_id: Some(self.terms.dest_chain_id),
            recipient: Some(self.terms.recipient),
            dest_token: Some(self.terms.dest_token),
        }
    }
}

/// Binds the decoded facts to this execution and refuses anything the program
/// will not execute: wrong source, short amounts, misplaced accounts.
///
/// `rent_payer == executor` matters beyond bookkeeping: the carrier refunds its
/// rent to that account when the order finalises or refunds, so letting it be
/// any other account would hand a third party the executor's lamports.
pub fn bind<A: InnerAccounts + ?Sized>(
    facts: &CarrierFacts,
    ctx: &BindCtx,
    inner_accounts: &A,
) -> Result<Bound, ProgramError> {
    if inner_accounts.count() != facts.inner_account_count {
        return Err(IntentSolverError::CarrierAccountMismatch.into());
    }
    // A destination call is a delivery this intent never authorized. Decoders
    // refuse it at parse time; the policy states the rule so it cannot be lost.
    if facts.destination_call {
        return Err(IntentSolverError::MalformedCarrierData.into());
    }

    // The carrier must take THIS intent's mint...
    if facts.input_token != *ctx.mint {
        return Err(IntentSolverError::CarrierDataMismatch.into());
    }
    // ...at least the committed amount, and must promise the depositor at least
    // the committed destination output. Together the two floors bind both legs:
    // what the carrier takes here and what it owes there.
    if facts.input_amount < ctx.min_amount {
        return Err(IntentSolverError::BridgeAmountBelowMin.into());
    }
    if facts.output_amount < ctx.min_out {
        return Err(IntentSolverError::BridgeOutputBelowMin.into());
    }

    // An order whose fill window has closed can only ever be refunded, so
    // opening one would strand the deposit for the refund delay; and a window
    // that closes after its own expiry cannot be opened at all.
    if u64::try_from(ctx.now).is_ok_and(|now| now >= facts.fill_deadline) {
        return Err(IntentSolverError::BridgeDeadlineExpired.into());
    }
    if facts.fill_deadline > facts.refund_after {
        return Err(IntentSolverError::BridgeDeadlineOrder.into());
    }

    // The carrier's own account list must debit this intent's PDA and its ATA,
    // name this intent's mint and token program, and let the executor pay.
    let pda_ata = ctx
        .pda_ata
        .ok_or(IntentSolverError::CarrierAccountMismatch)?;
    let slot = |index: usize| {
        inner_accounts
            .address_at(index)
            .ok_or(IntentSolverError::CarrierAccountMismatch)
    };
    if slot(facts.slots.funds_source)? != ctx.pda || slot(facts.slots.source_ata)? != pda_ata {
        return Err(IntentSolverError::CarrierAccountMismatch.into());
    }
    if let Some(index) = facts.slots.mint {
        if slot(index)? != ctx.mint {
            return Err(IntentSolverError::CarrierAccountMismatch.into());
        }
    }
    if let Some(index) = facts.slots.token_program {
        if slot(index)? != ctx.from_program {
            return Err(IntentSolverError::CarrierAccountMismatch.into());
        }
    }
    if let Some(index) = facts.slots.rent_payer {
        if slot(index)? != ctx.executor {
            return Err(IntentSolverError::CarrierAccountMismatch.into());
        }
    }

    // The slot the carrier credits must hold the account its own bytes derive.
    if slot(facts.slots.custody)? != &facts.expected_custody {
        return Err(IntentSolverError::CustodyAccountMismatch.into());
    }

    // Under `Filled` a non-fill refunds the carrier's input to this recipient,
    // so it must be the vault the depositor's recovery path reads from.
    if facts.settlement == Settlement::Filled && facts.refund_recipient != *ctx.pda {
        return Err(IntentSolverError::CarrierDataMismatch.into());
    }

    Ok(Bound {
        custody_slot: facts.slots.custody,
        expected_custody: facts.expected_custody,
        input_amount: facts.input_amount,
        terms: facts.terms(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::facts::Slots;

    fn addr(byte: u8) -> Address {
        Address::new_from_array([byte; 32])
    }

    const EXECUTOR: u8 = 1;
    const PDA: u8 = 2;
    const PDA_ATA: u8 = 3;
    const MINT: u8 = 4;
    const TOKEN_PROGRAM: u8 = 5;
    const CUSTODY: u8 = 6;

    /// Eleven inner accounts laid out like the lifiIntents `open` list.
    fn accounts() -> [Address; 11] {
        [
            addr(EXECUTOR),
            addr(PDA),
            addr(0x10),
            addr(PDA_ATA),
            addr(0x11),
            addr(0x12),
            addr(CUSTODY),
            addr(MINT),
            addr(TOKEN_PROGRAM),
            addr(0x13),
            addr(0x14),
        ]
    }

    fn facts() -> CarrierFacts {
        CarrierFacts {
            settlement: Settlement::Filled,
            input_token: addr(MINT),
            input_amount: 100,
            dest_chain_id: 8453,
            recipient: [0x66; 32],
            dest_token: [0x77; 32],
            output_amount: 1_000,
            destination_call: false,
            slots: Slots {
                funds_source: 1,
                source_ata: 3,
                mint: Some(7),
                token_program: Some(8),
                rent_payer: Some(0),
                custody: 6,
            },
            inner_account_count: 11,
            expected_custody: addr(CUSTODY),
            refund_recipient: addr(PDA),
            fill_deadline: 200,
            refund_after: 300,
        }
    }

    struct Fixture {
        executor: Address,
        pda: Address,
        pda_ata: Address,
        mint: Address,
        token_program: Address,
    }

    impl Fixture {
        fn new() -> Self {
            Fixture {
                executor: addr(EXECUTOR),
                pda: addr(PDA),
                pda_ata: addr(PDA_ATA),
                mint: addr(MINT),
                token_program: addr(TOKEN_PROGRAM),
            }
        }

        fn ctx(&self) -> BindCtx<'_> {
            BindCtx {
                executor: &self.executor,
                pda: &self.pda,
                pda_ata: Some(&self.pda_ata),
                mint: &self.mint,
                from_program: &self.token_program,
                min_amount: 100,
                min_out: 1_000,
                now: 100,
            }
        }
    }

    fn err_of(result: Result<Bound, ProgramError>) -> ProgramError {
        result.err().expect("bind should refuse")
    }

    #[test]
    fn binds_a_consistent_fact_sheet() {
        let fx = Fixture::new();
        let bound = bind(&facts(), &fx.ctx(), &accounts()[..]).unwrap();
        assert_eq!(bound.custody_slot, 6);
        assert_eq!(bound.expected_custody, addr(CUSTODY));
        assert_eq!(bound.input_amount, 100);
        assert_eq!(bound.terms, facts().terms());
        assert_eq!(bound.partial_terms().dest_chain_id, Some(8453));
    }

    #[test]
    fn refuses_a_wrong_inner_account_count() {
        let fx = Fixture::new();
        let mut f = facts();
        f.inner_account_count = 10;
        assert_eq!(
            err_of(bind(&f, &fx.ctx(), &accounts()[..])),
            IntentSolverError::CarrierAccountMismatch.into()
        );
        assert_eq!(
            err_of(bind(&facts(), &fx.ctx(), &accounts()[..10])),
            IntentSolverError::CarrierAccountMismatch.into()
        );
    }

    #[test]
    fn refuses_a_destination_call() {
        let fx = Fixture::new();
        let mut f = facts();
        f.destination_call = true;
        assert_eq!(
            err_of(bind(&f, &fx.ctx(), &accounts()[..])),
            IntentSolverError::MalformedCarrierData.into()
        );
    }

    #[test]
    fn refuses_a_foreign_input_token() {
        let fx = Fixture::new();
        let mut f = facts();
        f.input_token = addr(0x99);
        assert_eq!(
            err_of(bind(&f, &fx.ctx(), &accounts()[..])),
            IntentSolverError::CarrierDataMismatch.into()
        );
    }

    #[test]
    fn refuses_an_input_below_the_floor() {
        let fx = Fixture::new();
        let mut ctx = fx.ctx();
        ctx.min_amount = 101;
        assert_eq!(
            err_of(bind(&facts(), &ctx, &accounts()[..])),
            IntentSolverError::BridgeAmountBelowMin.into()
        );
    }

    #[test]
    fn refuses_an_output_below_the_floor() {
        let fx = Fixture::new();
        let mut ctx = fx.ctx();
        ctx.min_out = 1_001;
        assert_eq!(
            err_of(bind(&facts(), &ctx, &accounts()[..])),
            IntentSolverError::BridgeOutputBelowMin.into()
        );
    }

    #[test]
    fn refuses_a_closed_fill_window() {
        let fx = Fixture::new();
        let mut ctx = fx.ctx();
        ctx.now = 200;
        assert_eq!(
            err_of(bind(&facts(), &ctx, &accounts()[..])),
            IntentSolverError::BridgeDeadlineExpired.into()
        );
    }

    #[test]
    fn refuses_inverted_deadlines() {
        let fx = Fixture::new();
        let mut f = facts();
        f.refund_after = 199;
        assert_eq!(
            err_of(bind(&f, &fx.ctx(), &accounts()[..])),
            IntentSolverError::BridgeDeadlineOrder.into()
        );
    }

    #[test]
    fn refuses_a_native_source() {
        let fx = Fixture::new();
        let mut ctx = fx.ctx();
        ctx.pda_ata = None;
        assert_eq!(
            err_of(bind(&facts(), &ctx, &accounts()[..])),
            IntentSolverError::CarrierAccountMismatch.into()
        );
    }

    #[test]
    fn refuses_each_misbound_slot() {
        let fx = Fixture::new();
        for index in [0usize, 1, 3, 7, 8] {
            let mut accounts = accounts();
            accounts[index] = addr(0xEE);
            assert_eq!(
                err_of(bind(&facts(), &fx.ctx(), &accounts[..])),
                IntentSolverError::CarrierAccountMismatch.into(),
                "slot {index}"
            );
        }
    }

    #[test]
    fn optional_slots_are_not_checked_when_absent() {
        let fx = Fixture::new();
        let mut f = facts();
        f.slots.mint = None;
        f.slots.token_program = None;
        f.slots.rent_payer = None;
        let mut accounts = accounts();
        accounts[0] = addr(0xEE);
        accounts[7] = addr(0xEE);
        accounts[8] = addr(0xEE);
        assert!(bind(&f, &fx.ctx(), &accounts[..]).is_ok());
    }

    #[test]
    fn refuses_a_substituted_custody_slot() {
        let fx = Fixture::new();
        let mut accounts = accounts();
        accounts[6] = addr(0xEE);
        assert_eq!(
            err_of(bind(&facts(), &fx.ctx(), &accounts[..])),
            IntentSolverError::CustodyAccountMismatch.into()
        );
    }

    #[test]
    fn refuses_a_refund_recipient_other_than_the_vault() {
        let fx = Fixture::new();
        let mut f = facts();
        f.refund_recipient = addr(0x77);
        assert_eq!(
            err_of(bind(&f, &fx.ctx(), &accounts()[..])),
            IntentSolverError::CarrierDataMismatch.into()
        );
    }

    #[test]
    fn final_settlement_binds_no_refund_recipient() {
        let fx = Fixture::new();
        let mut f = facts();
        f.settlement = Settlement::Final;
        f.refund_recipient = addr(0x77);
        assert!(bind(&f, &fx.ctx(), &accounts()[..]).is_ok());
    }

    /// Two faults at once resolve to the earlier check's code: the tamper suite
    /// pins this order, so a reordering would show up here before it did there.
    #[test]
    fn checks_fire_in_the_documented_order() {
        let fx = Fixture::new();
        let mut f = facts();
        f.input_token = addr(0x99);
        f.input_amount = 1;
        assert_eq!(
            err_of(bind(&f, &fx.ctx(), &accounts()[..])),
            IntentSolverError::CarrierDataMismatch.into()
        );
    }
}
