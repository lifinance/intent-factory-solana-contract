use pinocchio::error::ProgramError;

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntentSolverError {
    InvalidPda = 0,
    MinAmountNotMet = 1,
    WrongTokenProgram = 2,
    InvalidTransferNb = 3,
    InsufficientData = 4,
    NotEnoughAccounts = 5,
    FromAtaNotEmpty = 6,
    AtaDerivationFailed = 7,
    InvalidCpiCount = 8,
    InvalidCpiAccountSpec = 9,
    CpiToSelfNotAllowed = 10,
    CpiProgramDenied = 11,
    InnerSignerNotAllowed = 12,
    WritableEscalationNotAllowed = 13,
    SolSourcePdaNotDrained = 14,
    InvalidSourceAta = 15,
    InvalidDestinationAta = 16,
    DuplicateTransferDestination = 17,
    SignerNotWritable = 18,
    // --- execute_bridge (variant 3) ------------------------------------------
    // Fixed and never renumbered: the codes are the wire contract with the TS
    // client and the README error table.
    /// `flags` carries a bit other than `FLAG_PERPETUAL`, or a perpetual intent
    /// carries a non-zero nonce.
    InvalidBridgeFlags = 19,
    /// Reserved: never raised. Assigned so that no other error takes its
    /// number.
    InvalidHintMask = 20,
    /// Reserved: see `InvalidHintMask`.
    HintNotAllowed = 21,
    /// Reserved: see `InvalidHintMask`.
    MissingTermHint = 22,
    /// No CPI in the batch targets a registered carrier program.
    NoCarrierCpi = 23,
    /// More than one CPI targets a registered carrier program.
    MultipleCarrierCpis = 24,
    /// The carrier CPI's instruction data is too short for a discriminator, or
    /// the discriminator is not one this arm decodes.
    UnknownCarrierInstruction = 25,
    /// The carrier instruction data does not match the layout this arm decodes.
    MalformedCarrierData = 26,
    /// A decoded carrier field contradicts the intent (input token, refund
    /// recipient), the carrier's own accounts or origin, or a pinned trust root.
    CarrierDataMismatch = 27,
    /// A carrier CPI account slot is not the account the intent requires.
    CarrierAccountMismatch = 28,
    /// The carrier takes less than the committed share of the vault balance
    /// (`min_in_rate`), or nothing at all.
    BridgeAmountBelowMin = 29,
    /// Reserved: never raised. Assigned so that no other error takes its
    /// number.
    BridgeDeadlineExpired = 30,
    /// Reserved: never raised. Assigned so that no other error takes its
    /// number.
    BridgeDeadlineOrder = 31,
    /// The custody account slot is not the account derived from the route.
    CustodyAccountMismatch = 32,
    /// Custody received a different amount than the carrier instruction declared.
    CustodyDeltaMismatch = 33,
    /// The carrier promises less destination output per unit it takes than the
    /// committed rate (`min_out_rate`).
    BridgeOutputBelowMin = 34,
    /// The carrier's refund opens further after execution than its registry
    /// entry's `max_refund_horizon` allows.
    BridgeRefundHorizonTooLong = 35,
}

impl From<IntentSolverError> for ProgramError {
    fn from(value: IntentSolverError) -> Self {
        ProgramError::Custom(value as u32)
    }
}
