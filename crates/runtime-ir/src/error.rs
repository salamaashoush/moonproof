use thiserror::Error;

#[derive(Debug, Error)]
pub enum IrError {
    #[error("I/O error reading IR: {0}")]
    Io(#[from] std::io::Error),

    #[error("CBOR parse error: {0}")]
    Cbor(String),

    #[error("JSON parse error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("unsupported schema-version {actual}; this consumer supports {supported}")]
    UnsupportedSchemaVersion { actual: u32, supported: u32 },

    #[error("invalid descriptor reference '{0}'")]
    InvalidDescriptor(String),

    #[error("hex decode error: {0}")]
    Hex(#[from] hex::FromHexError),

    #[error("interpreter error: {0}")]
    Interp(String),
}

pub type Result<T> = std::result::Result<T, IrError>;
