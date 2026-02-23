use thiserror::Error;

#[derive(Error, Debug)]
pub enum ProverError {
    #[error("Failed to parse ZKIR: {0}")]
    ZkirParse(String),

    #[error("Proof generation failed: {0}")]
    Proving(String),

    #[error("Proof verification failed: {0}")]
    Verification(String),

    #[error("SRS not loaded for k={0}")]
    SrsNotLoaded(u32),

    #[error("SRS load failed: {0}")]
    SrsLoad(String),

    #[error("Key setup failed: {0}")]
    KeySetup(String),

    #[error("Invalid witness: {0}")]
    InvalidWitness(String),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Serialization error: {0}")]
    Serialization(String),
}
