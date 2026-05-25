//! Test cheats — declarative assertions + state mutators that adjust
//! subsequent calls.
//!
//! - [`ExpectedRevert`] — pair with [`crate::Deployed::expect_revert`]
//!   to assert the next call must fail and the error matches a
//!   predicate. Foundry's `vm.expectRevert(...)`.
//! - [`TestSnapshot`] — opaque per-backend state handle. Pair with
//!   [`crate::Deployed::snapshot`] / [`crate::Deployed::revert_to`]
//!   to bracket a destructive subsequence. Foundry's
//!   `vm.snapshot()` / `vm.revertTo(id)`.

use std::any::Any;
use std::fmt;
use std::sync::Arc;

#[cfg(feature = "simulator")]
pub use moonproof_simulator::cheats::{FuzzConfig, FuzzOutcome, FuzzReport};

/// Predicate over a reverting call's error message.
#[derive(Debug, Clone)]
pub enum ExpectedRevert {
    /// Match any error.
    Any,
    /// Error's `Display` must contain this substring.
    Contains(String),
    /// Error's `Display` must equal this string exactly.
    Exact(String),
}

impl ExpectedRevert {
    #[must_use]
    pub fn any() -> Self {
        Self::Any
    }

    #[must_use]
    pub fn contains(needle: impl Into<String>) -> Self {
        Self::Contains(needle.into())
    }

    #[must_use]
    pub fn exact(s: impl Into<String>) -> Self {
        Self::Exact(s.into())
    }

    pub(crate) fn matches(&self, actual: &str) -> bool {
        match self {
            Self::Any => true,
            Self::Contains(s) => actual.contains(s.as_str()),
            Self::Exact(s) => actual == s.as_str(),
        }
    }
}

/// Opaque, per-backend state snapshot returned by
/// [`crate::Deployed::snapshot`]. The inner type is backend-specific
/// (the simulator backend stores `moonproof_simulator::Snapshot`);
/// downcasting on the wrong backend or contract surfaces a clear
/// error from the matching `revert_to` call.
#[derive(Clone)]
pub struct TestSnapshot {
    inner: Arc<dyn Any + Send + Sync>,
    label: &'static str,
}

impl TestSnapshot {
    /// Construct from a backend-native snapshot value.
    #[must_use]
    pub fn new<T: Any + Send + Sync>(label: &'static str, snap: T) -> Self {
        Self {
            inner: Arc::new(snap),
            label,
        }
    }

    /// Backend identifier the snapshot was taken on (e.g. `"simulator"`).
    /// Used by `revert_to` impls to surface a typed mismatch error.
    #[must_use]
    pub fn label(&self) -> &'static str {
        self.label
    }

    /// Type-erased downcast. Returns `None` if the snapshot's inner
    /// type doesn't match `T` — typically because the snapshot was
    /// taken on a different backend.
    #[must_use]
    pub fn downcast<T: Any>(&self) -> Option<&T> {
        self.inner.downcast_ref::<T>()
    }
}

impl fmt::Debug for TestSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TestSnapshot")
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

impl fmt::Display for ExpectedRevert {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Any => write!(f, "<any error>"),
            Self::Contains(s) => write!(f, "contains({s:?})"),
            Self::Exact(s) => write!(f, "exact({s:?})"),
        }
    }
}
