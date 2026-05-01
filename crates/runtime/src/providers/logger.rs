//! Logger provider trait — port of
//! `@midnight-ntwrk/midnight-js-types/src/logger-provider.ts`.
//!
//! The TS provider exposes `trace/debug/info/warn/error` with a free
//! `args` payload. The Rust port matches the same five levels and
//! accepts pre-formatted messages. A concrete `TracingLoggerProvider`
//! impl (not in this file) bridges to the `tracing` crate so log
//! output integrates with the rest of moonproof's tracing setup.

/// Log level emitted by [`LoggerProvider`]. Ordered from most to least
/// verbose to allow easy filtering (`level <= LogLevel::Debug`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

/// Optional logger attached to the [`super::ContractProviders`] bundle.
///
/// Callers that don't want logging can omit the provider entirely;
/// callers that do wire it get uniform call-site instrumentation from
/// the runtime's submit / call / find flows.
pub trait LoggerProvider: Send + Sync + std::fmt::Debug {
    /// Log `message` at `level`. Implementations MAY ignore levels
    /// below their configured threshold.
    fn log(&self, level: LogLevel, message: &str);

    /// Convenience: `log(Trace, message)`.
    fn trace(&self, message: &str) {
        self.log(LogLevel::Trace, message);
    }
    /// Convenience: `log(Debug, message)`.
    fn debug(&self, message: &str) {
        self.log(LogLevel::Debug, message);
    }
    /// Convenience: `log(Info, message)`.
    fn info(&self, message: &str) {
        self.log(LogLevel::Info, message);
    }
    /// Convenience: `log(Warn, message)`.
    fn warn(&self, message: &str) {
        self.log(LogLevel::Warn, message);
    }
    /// Convenience: `log(Error, message)`.
    fn error(&self, message: &str) {
        self.log(LogLevel::Error, message);
    }
}

impl<T: LoggerProvider + ?Sized> LoggerProvider for std::sync::Arc<T> {
    fn log(&self, level: LogLevel, message: &str) {
        (**self).log(level, message);
    }
}

impl<T: LoggerProvider + ?Sized> LoggerProvider for Box<T> {
    fn log(&self, level: LogLevel, message: &str) {
        (**self).log(level, message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Debug, Default)]
    struct CapturingLogger {
        calls: Mutex<Vec<(LogLevel, String)>>,
    }

    impl LoggerProvider for CapturingLogger {
        fn log(&self, level: LogLevel, message: &str) {
            self.calls.lock().unwrap().push((level, message.to_owned()));
        }
    }

    #[test]
    fn default_methods_dispatch_to_log() {
        let logger = CapturingLogger::default();
        logger.trace("a");
        logger.debug("b");
        logger.info("c");
        logger.warn("d");
        logger.error("e");

        let calls = logger.calls.lock().unwrap();
        assert_eq!(calls.len(), 5);
        assert_eq!(calls[0].0, LogLevel::Trace);
        assert_eq!(calls[1].0, LogLevel::Debug);
        assert_eq!(calls[2].0, LogLevel::Info);
        assert_eq!(calls[3].0, LogLevel::Warn);
        assert_eq!(calls[4].0, LogLevel::Error);
    }

    #[test]
    fn log_level_ordering_is_monotonic_from_trace_to_error() {
        assert!(LogLevel::Trace < LogLevel::Debug);
        assert!(LogLevel::Debug < LogLevel::Info);
        assert!(LogLevel::Info < LogLevel::Warn);
        assert!(LogLevel::Warn < LogLevel::Error);
    }
}
