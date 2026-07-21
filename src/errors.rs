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
}

impl From<IntentSolverError> for ProgramError {
    fn from(value: IntentSolverError) -> Self {
        ProgramError::Custom(value as u32)
    }
}
