use std::path::PathBuf;

pub type Result<T> = std::result::Result<T, LiftError>;

#[derive(Debug, thiserror::Error)]
pub enum LiftError {
    #[error("read {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("parse {path}: {message}")]
    Parse { path: PathBuf, message: String },

    /// The emit shape does not match what the lifter recognizes. Carries
    /// a precise location hint so an emit-shape drift surfaces as a clear
    /// error rather than a silently-wrong IR.
    #[error("unrecognized emit at {context}: {detail}")]
    Shape { context: String, detail: String },

    #[error("unsupported {kind} `{name}`: {detail}")]
    Unsupported {
        kind: String,
        name: String,
        detail: String,
    },

    #[error("cbor encode: {0}")]
    Cbor(String),
}

impl LiftError {
    pub(crate) fn shape(context: impl Into<String>, detail: impl Into<String>) -> Self {
        LiftError::Shape {
            context: context.into(),
            detail: detail.into(),
        }
    }

    pub(crate) fn lone_surrogate(context: impl Into<String>) -> Self {
        LiftError::shape(context, "string literal holds a lone surrogate")
    }
}
