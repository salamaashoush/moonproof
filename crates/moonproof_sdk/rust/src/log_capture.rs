//! Internal tracing → broadcast bridge that powers the dev console.
//!
//! Lives outside `crate::api` so flutter_rust_bridge's codegen
//! doesn't try to expose `InAppLogLayer` / `MessageVisitor` to Dart
//! — frb scans the entire `api` tree (including private submodules)
//! when parsing structs, and unit / private-field structs trip its
//! parser. Putting the implementation here keeps it invisible to
//! the bridge.

use std::fmt::Write;

use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::Context;
use tracing_subscriber::{registry::LookupSpan, Layer};

use crate::api::dev_console::{self as dc, DevLogEntry};

pub(crate) struct InAppLogLayer;

impl<S> Layer<S> for InAppLogLayer
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let metadata = event.metadata();
        let level = dc::level_str(metadata.level()).to_owned();
        let target = metadata.target().to_owned();
        let mut visitor = MessageVisitor::default();
        event.record(&mut visitor);
        let entry = DevLogEntry {
            timestamp_ms: dc::now_ms(),
            level,
            target,
            message: visitor.message,
        };
        dc::record(entry);
    }
}

#[derive(Default)]
struct MessageVisitor {
    message: String,
}

impl Visit for MessageVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            let _ = write!(self.message, "{value:?}");
        } else {
            if !self.message.is_empty() {
                self.message.push(' ');
            }
            let _ = write!(self.message, "{}={value:?}", field.name());
        }
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message.push_str(value);
        } else {
            if !self.message.is_empty() {
                self.message.push(' ');
            }
            let _ = write!(self.message, "{}={value}", field.name());
        }
    }
}
