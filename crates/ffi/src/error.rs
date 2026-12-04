//! FFI-facing error enums for every Moonproof crate exposed through
//! `UniFFI`.
//!
//! Each error type mirrors the corresponding Rust crate's error enum
//! variant-for-variant (with `String` payloads where Rust uses
//! `Box<dyn Error>`), so hosts can react with the same granularity they
//! have in Rust. `From<RustError>` impls live next to each FFI type.
//!
//! UDL-mode would have required the variant fields to be named exactly
//! "details" (or whatever the UDL specified) to avoid the `Throwable.message`
//! collision `UniFFI` Kotlin's bindgen produces. With proc-macros we
//! deliberately keep the field name `details` everywhere for the same
//! reason — `message` collides with `kotlin.Throwable.message` when the
//! Kotlin bindgen emits a `data class Refused(val message: String)`.

use moonproof_indexer_client::IndexerError as RustIndexerError;
use moonproof_node_client::NodeClientError as RustNodeClientError;
use moonproof_prover::ProverError as RustProverError;
use moonproof_wallet::WalletError as RustWalletError;
use thiserror::Error;

// ---------------------------------------------------------------------------
// RuntimeError — shared flat error for every runtime-side callback.
// ---------------------------------------------------------------------------

/// Errors raised by runtime-side surfaces (`IrExecutable`,
/// `ContractStateHandle`, walker / ledger readers, providers). Every
/// variant flattens to `{ details: String }` for cross-binding
/// portability.
// `RuntimeError` is a built-in exception in Python and Ruby; under that
// name the generated Ruby module shadows Ruby's own class.
#[derive(Debug, Error, uniffi::Error)]
#[uniffi(name = "ContractRuntimeError")]
pub enum RuntimeError {
    /// Free-form runtime-side error.
    #[error("runtime: {details}")]
    Runtime { details: String },
}

impl RuntimeError {
    pub fn runtime(details: impl Into<String>) -> Self {
        Self::Runtime {
            details: details.into(),
        }
    }
}

impl From<moonproof_runtime::ContractRuntimeError> for RuntimeError {
    fn from(e: moonproof_runtime::ContractRuntimeError) -> Self {
        Self::runtime(e.to_string())
    }
}

impl From<moonproof_runtime::IrDriverError> for RuntimeError {
    fn from(e: moonproof_runtime::IrDriverError) -> Self {
        Self::runtime(e.to_string())
    }
}

impl From<moonproof_contracts::error::ContractRuntimeError> for RuntimeError {
    fn from(e: moonproof_contracts::error::ContractRuntimeError) -> Self {
        Self::runtime(e.to_string())
    }
}

// ---------------------------------------------------------------------------
// BuildError — structured failure reasons for `ContractProvidersBuilder`.
// ---------------------------------------------------------------------------

/// Errors that surface from
/// [`crate::runtime_builtin_providers::ContractProvidersBuilder::build`].
///
/// Each variant carries typed payload fields so hosts can pattern-match
/// without parsing strings — the structured shape projects natively to
/// Swift `enum: Error`, Kotlin `sealed class : Exception`, Python
/// exception subclass per variant, Ruby exception subclass, C# typed
/// exception properties, Go variant predicates.
#[derive(Debug, Error, uniffi::Error)]
pub enum BuildError {
    /// A required provider slot wasn't filled before `.build()`. The
    /// `slot` payload names the slot exactly: `"private_state"`,
    /// `"public_data"`, `"zk_config"`, `"proof"`, `"wallet"`, or
    /// `"midnight"`.
    #[error("required provider slot is missing: {slot}")]
    MissingSlot { slot: String },
    /// A host-callback provider rejected the build itself — typically
    /// because the wallet's async key-materialisation handshake failed.
    /// `provider` names the slot, `reason` is the surfaced message.
    #[error("provider `{provider}` rejected during build: {reason}")]
    ProviderRejected { provider: String, reason: String },
}

// ---------------------------------------------------------------------------
// SigningError — local to the FFI crate (no underlying Rust source).
// ---------------------------------------------------------------------------

/// Errors a host signer can surface back to the runtime.
#[derive(Debug, Error, uniffi::Error)]
pub enum SigningError {
    /// Host signer explicitly refused (user cancelled, KMS denied,
    /// hardware wallet locked). Not a transient error — runtime should
    /// not retry.
    #[error("signing was refused by the host: {details}")]
    Refused { details: String },
    /// Catch-all for unexpected host-side failures (transport, OS, etc).
    #[error("host signer internal error: {details}")]
    Internal { details: String },
}

// ---------------------------------------------------------------------------
// ProverError — mirror of `moonproof_prover::ProverError`.
// ---------------------------------------------------------------------------

#[derive(Debug, Error, uniffi::Error)]
pub enum ProverError {
    #[error("zkir parse: {details}")]
    ZkirParse { details: String },
    #[error("proving: {details}")]
    Proving { details: String },
    #[error("verification: {details}")]
    Verification { details: String },
    #[error("srs load: {details}")]
    SrsLoad { details: String },
    #[error("invalid witness: {details}")]
    InvalidWitness { details: String },
    #[error("deserialization: {details}")]
    Deserialization { details: String },
    #[error("io: {details}")]
    Io { details: String },
    #[error("serialization: {details}")]
    Serialization { details: String },
    #[error("internal: {details}")]
    Internal { details: String },
}

impl From<RustProverError> for ProverError {
    fn from(err: RustProverError) -> Self {
        match err {
            RustProverError::ZkirParse(s) => Self::ZkirParse { details: s },
            RustProverError::Proving(s) => Self::Proving { details: s },
            RustProverError::Verification(s) => Self::Verification { details: s },
            RustProverError::SrsLoad(s) => Self::SrsLoad { details: s },
            RustProverError::InvalidWitness(s) => Self::InvalidWitness { details: s },
            RustProverError::Deserialization(s) => Self::Deserialization { details: s },
            RustProverError::Io(e) => Self::Io {
                details: e.to_string(),
            },
            RustProverError::Serialization(s) => Self::Serialization { details: s },
        }
    }
}

// ---------------------------------------------------------------------------
// WalletError — mirror of `moonproof_wallet::WalletError`.
// ---------------------------------------------------------------------------

#[derive(Debug, Error, uniffi::Error)]
pub enum WalletError {
    #[error("invalid mnemonic: {details}")]
    Mnemonic { details: String },
    #[error("invalid seed length {actual}: BIP32 master seeds must be 16..=64 bytes")]
    SeedLength { actual: u64 },
    #[error("invalid seed encoding: {details}")]
    InvalidSeed { details: String },
    #[error("BIP32 derivation error: {details}")]
    Derivation { details: String },
    #[error("BIP32 derivation produced an out-of-bounds key")]
    KeyOutOfBounds,
    #[error("invalid Bech32 address: {details}")]
    Bech32 { details: String },
    #[error("insufficient funds: could not balance token `{token}`")]
    InsufficientFunds { token: String },
    /// A first-time registration's generated dust does not yet cover
    /// its fee. Amounts are decimal Specks. `covered_at_secs` is when
    /// generation will cover it; `None` with `reason` `no_generation` or
    /// `exceeds_cap` when waiting will not help.
    #[error("insufficient dust for the registration fee: {fee_payment} generated, fee {fee}")]
    InsufficientDustForFee {
        fee: String,
        fee_payment: String,
        covered_at_secs: Option<u64>,
        reason: String,
    },
    #[error("amount arithmetic overflow")]
    AmountOverflow,
    #[error("unshielded UTXO not found: intent_hash=0x{intent_hash_hex} output_no={output_no}")]
    UtxoNotFound {
        intent_hash_hex: String,
        output_no: u32,
    },
    #[error("invalid update status: expected {expected}, got {got}")]
    InvalidUpdateStatus { expected: String, got: String },
    #[error("invalid token type: {details}")]
    InvalidTokenType { details: String },
    #[error("signing failed: {details}")]
    SigningFailed { details: String },
    #[error("serialization failed: {details}")]
    Serialization { details: String },
    #[error("invalid amount: {details}")]
    InvalidAmount { details: String },
    #[error("dust replay error: {details}")]
    DustReplay { details: String },
    #[error("dust spend error: {details}")]
    DustSpend { details: String },
    #[error("dust wallet error: {details}")]
    Dust { details: String },
    #[error("unshielded sync error: {details}")]
    UnshieldedSync { details: String },
    #[error("shielded offer build error: {details}")]
    ShieldedOffer { details: String },
    #[error("shielded sync error: {details}")]
    ShieldedSync { details: String },
    #[error("transaction submission failed: {details}")]
    Submission { details: String },
    #[error(
        "stale snapshot: chain reports highest {scope} index {chain_highest} below the \
         snapshot's applied index {snapshot_applied}"
    )]
    StaleSnapshot {
        scope: String,
        snapshot_applied: i64,
        chain_highest: i64,
    },
    #[error(
        "shielded transaction at block {height} predates the ledger-9 fork (protocol version \
         {protocol_version}); its pre-fork shielded coins cannot be restored by moonproof"
    )]
    PreForkHistory { height: i64, protocol_version: u32 },
    #[error("I/O error: {details}")]
    Io { details: String },
    #[error("operation refused: {details}")]
    Refused { details: String },
}

impl From<RustWalletError> for WalletError {
    fn from(err: RustWalletError) -> Self {
        match err {
            RustWalletError::Mnemonic(s) => Self::Mnemonic { details: s },
            RustWalletError::SeedLength(n) => Self::SeedLength { actual: n as u64 },
            RustWalletError::InvalidSeed(s) => Self::InvalidSeed { details: s },
            RustWalletError::Derivation(s) => Self::Derivation { details: s },
            RustWalletError::KeyOutOfBounds => Self::KeyOutOfBounds,
            RustWalletError::Bech32(s) => Self::Bech32 { details: s },
            RustWalletError::InsufficientFunds { token } => Self::InsufficientFunds { token },
            RustWalletError::InsufficientDustForFee {
                fee,
                fee_payment,
                estimate,
            } => {
                use moonproof_wallet::dust::FeeCoverageEstimate as E;
                let (covered_at_secs, reason) = match estimate {
                    E::Reachable { at, .. } => (Some(at.to_secs()), "reachable"),
                    E::NoGeneration => (None, "no_generation"),
                    E::ExceedsCap => (None, "exceeds_cap"),
                };
                Self::InsufficientDustForFee {
                    fee: fee.to_string(),
                    fee_payment: fee_payment.to_string(),
                    covered_at_secs,
                    reason: reason.to_owned(),
                }
            }
            RustWalletError::AmountOverflow => Self::AmountOverflow,
            RustWalletError::UtxoNotFound { id } => Self::UtxoNotFound {
                intent_hash_hex: hex::encode(id.intent_hash),
                output_no: id.output_no,
            },
            RustWalletError::InvalidUpdateStatus { expected, got } => Self::InvalidUpdateStatus {
                expected: expected.to_string(),
                got: got.to_string(),
            },
            RustWalletError::InvalidTokenType(s) => Self::InvalidTokenType { details: s },
            RustWalletError::SigningFailed(s) => Self::SigningFailed { details: s },
            RustWalletError::Serialization(s) => Self::Serialization { details: s },
            RustWalletError::InvalidAmount(s) => Self::InvalidAmount { details: s },
            RustWalletError::DustReplay(s) => Self::DustReplay { details: s },
            RustWalletError::DustSpend(s) => Self::DustSpend { details: s },
            RustWalletError::Dust(s) => Self::Dust { details: s },
            RustWalletError::UnshieldedSync(s) => Self::UnshieldedSync { details: s },
            RustWalletError::ShieldedOffer(s) => Self::ShieldedOffer { details: s },
            RustWalletError::ShieldedSync(s) => Self::ShieldedSync { details: s },
            RustWalletError::Submission(s) => Self::Submission { details: s },
            RustWalletError::StaleSnapshot {
                scope,
                snapshot_applied,
                chain_highest,
            } => Self::StaleSnapshot {
                scope: scope.to_string(),
                snapshot_applied,
                chain_highest,
            },
            RustWalletError::PreForkHistory {
                height,
                protocol_version,
            } => Self::PreForkHistory {
                height,
                protocol_version,
            },
            RustWalletError::Io(e) => Self::Io {
                details: e.to_string(),
            },
        }
    }
}

// ---------------------------------------------------------------------------
// NodeClientError — mirror of `moonproof_node_client::NodeClientError`.
// ---------------------------------------------------------------------------

#[derive(Debug, Error, uniffi::Error)]
pub enum NodeClientError {
    #[error("submission failed: {details}")]
    Submission { details: String },
    #[error("connection error: {details}")]
    Connection { details: String },
    #[error("transaction did not reach desired stage: {details}")]
    TransactionProgress { details: String },
    #[error("parse error: {details}")]
    Parse { details: String },
    #[error("transaction usurped (replaced in pool by another matching tx)")]
    TransactionUsurped,
    #[error("transaction dropped from mempool")]
    TransactionDropped,
    #[error("transaction rejected as invalid: {details}")]
    TransactionInvalid { details: String },
}

impl From<RustNodeClientError> for NodeClientError {
    fn from(err: RustNodeClientError) -> Self {
        match err {
            RustNodeClientError::Submission { message, .. } => {
                Self::Submission { details: message }
            }
            RustNodeClientError::Connection { message, .. } => {
                Self::Connection { details: message }
            }
            RustNodeClientError::TransactionProgress { message, .. } => {
                Self::TransactionProgress { details: message }
            }
            RustNodeClientError::Parse { message, .. } => Self::Parse { details: message },
            RustNodeClientError::TransactionUsurped { .. } => Self::TransactionUsurped,
            RustNodeClientError::TransactionDropped { .. } => Self::TransactionDropped,
            RustNodeClientError::TransactionInvalid { source, .. } => Self::TransactionInvalid {
                details: source
                    .map_or_else(|| "node rejected as invalid".to_owned(), |e| e.to_string()),
            },
        }
    }
}

// ---------------------------------------------------------------------------
// IndexerError — mirror of `moonproof_indexer_client::IndexerError`.
// ---------------------------------------------------------------------------

#[derive(Debug, Error, uniffi::Error)]
pub enum IndexerError {
    #[error("HTTP transport error: {details}")]
    Http { details: String },
    #[error("GraphQL error: {details}")]
    GraphQl { details: String },
    #[error("indexer returned no data and no errors")]
    EmptyResponse,
    #[error("invalid response shape: {details}")]
    InvalidResponse { details: String },
    #[error("invalid URL: {details}")]
    InvalidUrl { details: String },
}

/// Errors raised by encrypted keystore operations (`keystore_*`, mnemonic generation).
#[derive(Debug, Error, uniffi::Error)]
pub enum KeystoreError {
    #[error("keystore already exists: {details}")]
    AlreadyExists { details: String },
    #[error("keystore not found: {details}")]
    NotFound { details: String },
    #[error("wrong password or corrupted keystore: {details}")]
    Decrypt { details: String },
    #[error("invalid mnemonic: {details}")]
    InvalidMnemonic { details: String },
    #[error("keystore I/O error: {details}")]
    Io { details: String },
    #[error("keystore error: {details}")]
    Other { details: String },
}

impl From<RustIndexerError> for IndexerError {
    fn from(err: RustIndexerError) -> Self {
        match err {
            RustIndexerError::Http(e) => Self::Http {
                details: e.to_string(),
            },
            RustIndexerError::GraphQl(s) => Self::GraphQl { details: s },
            RustIndexerError::EmptyResponse => Self::EmptyResponse,
            RustIndexerError::InvalidResponse(s) => Self::InvalidResponse { details: s },
            RustIndexerError::InvalidUrl(e) => Self::InvalidUrl {
                details: e.to_string(),
            },
        }
    }
}
