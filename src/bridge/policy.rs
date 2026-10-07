//! The generic bind: every comparison between a carrier's [`CarrierFacts`] and
//! the intent being executed, in one place and in one order, for every carrier.
//!
//! The decoder proved the carrier instruction is well-formed and consistent with
//! its own account list. This module proves it is *this intent's*: the right
//! mint and floors, the PDA in the slots the carrier debits, the executor paying
//! the carrier's rent, the custody slot holding the account the decoder derived,
//! and a refund that reaches the vault or the funder within the carrier's
//! registry horizon. The order of the checks is part of the contract — it is
//! what the tamper suite pins — so a new check goes after the existing ones
//! rather than ahead of them.

use pinocchio::{error::ProgramError, Address};

use crate::bridge::commitment::Terms;
use crate::bridge::facts::{CarrierFacts, InnerAccounts};
use crate::bridge::ratio::{input_meets_rate, output_meets_rate};
use crate::errors::IntentSolverError;

/// What the policy compares the facts against. `mint` came from
/// `verify_spl_source_ata` and `executor` signed the transaction; `pda` and
/// `funder` are proven by the address derivation that follows `bind`, so a
/// substituted one fails `InvalidPda`.
pub struct BindCtx<'a> {
    pub executor: &'a Address,
    pub pda: &'a Address,
    /// The refund wallet the intent commits to.
    pub funder: &'a Address,
    /// The intent's source ATA, proven canonical by `verify_spl_source_ata`.
    pub pda_ata: &'a Address,
    pub mint: &'a Address,
    pub from_program: &'a Address,
    /// The source ATA balance, read before any CPI can move it: what the carrier
    /// must take a committed share of.
    pub deposit: u64,
    /// The committed share of `deposit` the carrier must take, fixed-point over
    /// `ratio::RATE_SCALE`.
    pub min_in_rate: u64,
    /// The committed destination output per raw unit the carrier takes, in raw
    /// units of `dest_token` on `dest_chain_id`, fixed-point over `RATE_SCALE`.
    /// Compared against what the carrier promises: the program can observe
    /// nothing on the destination, so the promise is the leg it binds.
    pub min_out_rate: u128,
    /// `Clock::unix_timestamp` at execution, in seconds.
    pub now: u64,
    /// From the carrier's registry entry: the latest, in seconds after `now`,
    /// its refund may open.
    pub max_refund_horizon: u64,
}

/// What `bind` hands back to the instruction: the custody slot to snapshot, the
/// amount the delta must equal, and the terms to commit.
pub struct Bound {
    pub custody_slot: usize,
    pub input_amount: u64,
    pub terms: Terms,
}

/// Binds the decoded facts to this execution and refuses anything the program
/// will not execute: wrong source, short amounts, misplaced accounts, a refund
/// that goes elsewhere or opens too late.
///
/// `rent_payer == executor` matters beyond bookkeeping: the carrier refunds its
/// rent to that account when the order finalises or refunds, so letting it be
/// any other account would hand a third party the executor's lamports.
pub fn bind<A: InnerAccounts + ?Sized>(
    facts: &CarrierFacts,
    ctx: &BindCtx,
    inner_accounts: &A,
) -> Result<Bound, ProgramError> {
    // A destination call is a delivery this intent never authorized. Decoders
    // refuse it at parse time; the policy states the rule so it cannot be lost.
    if facts.destination_call {
        return Err(IntentSolverError::MalformedCarrierData.into());
    }

    // The carrier must take THIS intent's mint...
    if facts.input_token != *ctx.mint {
        return Err(IntentSolverError::CarrierDataMismatch.into());
    }
    // ...at least the committed share of what the vault holds, and must promise
    // the depositor at least the committed output per unit it takes. Together the
    // two rates bind both legs in proportion to the deposit: a larger deposit
    // buys a larger pull and a larger promise, so the surplus can neither be
    // routed elsewhere nor promised away. A zero pull is refused outright — an
    // empty order on a funded vault binds nothing.
    if facts.input_amount == 0
        || !input_meets_rate(facts.input_amount, ctx.deposit, ctx.min_in_rate)
    {
        return Err(IntentSolverError::BridgeAmountBelowMin.into());
    }
    if !output_meets_rate(facts.output_amount, facts.input_amount, ctx.min_out_rate) {
        return Err(IntentSolverError::BridgeOutputBelowMin.into());
    }

    // The carrier's own account list must debit this intent's PDA and its ATA,
    // name this intent's mint and token program, and let the executor pay.
    let slot = |index: usize| {
        inner_accounts
            .address_at(index)
            .ok_or(IntentSolverError::CarrierAccountMismatch)
    };
    if slot(facts.slots.funds_source)? != ctx.pda || slot(facts.slots.source_ata)? != ctx.pda_ata {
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

    // A non-fill refunds the carrier's input to this recipient. It must be the
    // vault, where the depositor's recovery path reads, or the refund wallet the
    // intent commits to, and never the executor.
    let refund = &facts.refund_recipient;
    if (refund != ctx.pda && refund != ctx.funder) || refund == ctx.executor {
        return Err(IntentSolverError::CarrierDataMismatch.into());
    }

    // ...and the carrier may hold the input no longer than its registry entry
    // allows before that refund opens. A refund that is already open passes.
    // The carrier's fill window is its own: the horizon caps what a non-fill
    // costs, whatever the window.
    if facts.refund_after.saturating_sub(ctx.now) > ctx.max_refund_horizon {
        return Err(IntentSolverError::BridgeRefundHorizonTooLong.into());
    }

    Ok(Bound {
        custody_slot: facts.slots.custody,
        input_amount: facts.input_amount,
        terms: facts.terms(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::facts::Slots;
    use crate::bridge::ratio::RATE_SCALE;

    fn addr(byte: u8) -> Address {
        Address::new_from_array([byte; 32])
    }

    const EXECUTOR: u8 = 1;
    const PDA: u8 = 2;
    const PDA_ATA: u8 = 3;
    const MINT: u8 = 4;
    const TOKEN_PROGRAM: u8 = 5;
    const CUSTODY: u8 = 6;
    const FUNDER: u8 = 7;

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
            expected_custody: addr(CUSTODY),
            refund_recipient: addr(PDA),
            refund_after: 300,
        }
    }

    struct Fixture {
        executor: Address,
        pda: Address,
        funder: Address,
        pda_ata: Address,
        mint: Address,
        token_program: Address,
    }

    impl Fixture {
        fn new() -> Self {
            Fixture {
                executor: addr(EXECUTOR),
                pda: addr(PDA),
                funder: addr(FUNDER),
                pda_ata: addr(PDA_ATA),
                mint: addr(MINT),
                token_program: addr(TOKEN_PROGRAM),
            }
        }

        fn ctx(&self) -> BindCtx<'_> {
            BindCtx {
                executor: &self.executor,
                pda: &self.pda,
                funder: &self.funder,
                pda_ata: &self.pda_ata,
                mint: &self.mint,
                from_program: &self.token_program,
                // Facts: input 100 of a 100-unit vault, output 1_000 — rates of
                // exactly 1 and 10, so the fixture sits on both floors.
                deposit: 100,
                min_in_rate: RATE_SCALE,
                min_out_rate: 10 * u128::from(RATE_SCALE),
                // A refund at 300 opens exactly the horizon after 100, so the
                // fixture sits on the time bound too.
                now: 100,
                max_refund_horizon: 200,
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
        assert_eq!(bound.input_amount, 100);
        assert_eq!(bound.terms, facts().terms());
    }

    /// The account count is the decoder's to check. `bind` reads only the slots
    /// the facts name, and refuses a list too short to hold one of them.
    #[test]
    fn refuses_a_slot_beyond_the_account_list() {
        let fx = Fixture::new();
        assert_eq!(
            err_of(bind(&facts(), &fx.ctx(), &accounts()[..5])),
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

    /// One more unit in the vault than the carrier takes, at a share of 1.
    #[test]
    fn refuses_an_input_below_the_committed_share() {
        let fx = Fixture::new();
        let mut ctx = fx.ctx();
        ctx.deposit = 101;
        assert_eq!(
            err_of(bind(&facts(), &ctx, &accounts()[..])),
            IntentSolverError::BridgeAmountBelowMin.into()
        );
    }

    /// A rate one unit above what the order promises per unit taken.
    #[test]
    fn refuses_an_output_below_the_committed_rate() {
        let fx = Fixture::new();
        let mut ctx = fx.ctx();
        ctx.min_out_rate = 10 * u128::from(RATE_SCALE) + 1;
        assert_eq!(
            err_of(bind(&facts(), &ctx, &accounts()[..])),
            IntentSolverError::BridgeOutputBelowMin.into()
        );
    }

    /// The floors are proportional: a vault holding 250 needs a pull of 250 and
    /// a promise of 2_500 under the same rates; the reference-level pull and the
    /// reference-level promise are both short.
    #[test]
    fn floors_scale_with_the_deposit() {
        let fx = Fixture::new();
        let mut ctx = fx.ctx();
        ctx.deposit = 250;

        let f = facts();
        assert_eq!(
            err_of(bind(&f, &ctx, &accounts()[..])),
            IntentSolverError::BridgeAmountBelowMin.into()
        );

        let mut f = facts();
        f.input_amount = 250;
        assert_eq!(
            err_of(bind(&f, &ctx, &accounts()[..])),
            IntentSolverError::BridgeOutputBelowMin.into()
        );
        f.output_amount = 2_499;
        assert_eq!(
            err_of(bind(&f, &ctx, &accounts()[..])),
            IntentSolverError::BridgeOutputBelowMin.into()
        );
        f.output_amount = 2_500;
        assert_eq!(bind(&f, &ctx, &accounts()[..]).unwrap().input_amount, 250);
    }

    /// A zero rate is "no floor" on either leg — but a zero pull is still refused.
    #[test]
    fn zero_rates_are_no_floor_and_a_zero_pull_is_refused() {
        let fx = Fixture::new();
        let mut ctx = fx.ctx();
        ctx.min_in_rate = 0;
        ctx.min_out_rate = 0;

        let mut f = facts();
        f.input_amount = 1;
        f.output_amount = 0;
        assert!(bind(&f, &ctx, &accounts()[..]).is_ok());

        f.input_amount = 0;
        assert_eq!(
            err_of(bind(&f, &ctx, &accounts()[..])),
            IntentSolverError::BridgeAmountBelowMin.into()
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
    fn refuses_a_refund_recipient_other_than_the_vault_or_funder() {
        let fx = Fixture::new();
        let mut f = facts();
        f.refund_recipient = addr(0x77);
        assert_eq!(
            err_of(bind(&f, &fx.ctx(), &accounts()[..])),
            IntentSolverError::CarrierDataMismatch.into()
        );
    }

    /// A carrier with its own refund-address field may refund the funder, the
    /// refund wallet the intent commits to, directly.
    #[test]
    fn accepts_the_funder_as_refund_recipient() {
        let fx = Fixture::new();
        let mut f = facts();
        f.refund_recipient = addr(FUNDER);
        assert!(bind(&f, &fx.ctx(), &accounts()[..]).is_ok());
    }

    /// The executor never receives a refund: neither named as the recipient,
    /// nor as a funder that is the executor.
    #[test]
    fn refuses_the_executor_as_refund_recipient() {
        let fx = Fixture::new();
        let mut f = facts();
        f.refund_recipient = addr(EXECUTOR);
        assert_eq!(
            err_of(bind(&f, &fx.ctx(), &accounts()[..])),
            IntentSolverError::CarrierDataMismatch.into()
        );

        let mut fx = Fixture::new();
        fx.funder = addr(EXECUTOR);
        assert_eq!(
            err_of(bind(&f, &fx.ctx(), &accounts()[..])),
            IntentSolverError::CarrierDataMismatch.into()
        );
    }

    /// One second past the carrier's horizon is refused.
    #[test]
    fn refuses_a_refund_that_opens_beyond_the_horizon() {
        let fx = Fixture::new();
        let mut f = facts();
        f.refund_after = 301;
        assert_eq!(
            err_of(bind(&f, &fx.ctx(), &accounts()[..])),
            IntentSolverError::BridgeRefundHorizonTooLong.into()
        );
    }

    /// A refund that is already open holds nothing back.
    #[test]
    fn a_refund_already_open_is_within_the_horizon() {
        let fx = Fixture::new();
        let mut f = facts();
        for refund_after in [100, 99] {
            f.refund_after = refund_after;
            assert!(
                bind(&f, &fx.ctx(), &accounts()[..]).is_ok(),
                "refund_after {refund_after}"
            );
        }
    }

    /// The far end of the range is refused, not overflowed.
    #[test]
    fn refuses_a_refund_after_at_u64_max() {
        let fx = Fixture::new();
        let mut f = facts();
        f.refund_after = u64::MAX;
        assert_eq!(
            err_of(bind(&f, &fx.ctx(), &accounts()[..])),
            IntentSolverError::BridgeRefundHorizonTooLong.into()
        );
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

        // The refund recipient follows custody: a substituted custody slot is
        // reported first.
        let mut f = facts();
        f.expected_custody = addr(0x55);
        f.refund_recipient = addr(0x77);
        assert_eq!(
            err_of(bind(&f, &fx.ctx(), &accounts()[..])),
            IntentSolverError::CustodyAccountMismatch.into()
        );

        // The horizon runs last: a refund to the wrong recipient is reported
        // first.
        let mut f = facts();
        f.refund_recipient = addr(0x77);
        f.refund_after = 301;
        assert_eq!(
            err_of(bind(&f, &fx.ctx(), &accounts()[..])),
            IntentSolverError::CarrierDataMismatch.into()
        );
    }
}
