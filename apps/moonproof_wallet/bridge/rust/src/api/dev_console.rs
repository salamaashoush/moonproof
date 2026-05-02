//! Developer console — tracing event stream + in-app log feed.
//!
//! Captures every `tracing` event emitted by the bridge crate (and
//! deps that opt into tracing), fans them out over a
//! `tokio::sync::broadcast` channel, and exposes them as a Dart
//! `Stream<DevLogEntry>` so the in-app developer console can render
//! a live log feed.
//!
//! The internal tracing layer lives in `crate::log_capture` rather
//! than this module so flutter_rust_bridge's codegen can't observe
//! the helper structs.

use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use flutter_rust_bridge::frb;
use tokio::sync::broadcast;
use tracing::Level;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::{EnvFilter, Registry};

use crate::frb_generated::StreamSink;

/// One captured tracing event. Flat shape so frb can codegen Dart
/// bindings without needing freezed.
#[derive(Debug, Clone)]
pub struct DevLogEntry {
    pub timestamp_ms: i64,
    /// `"trace"` | `"debug"` | `"info"` | `"warn"` | `"error"`.
    pub level: String,
    pub target: String,
    pub message: String,
}

const CHANNEL_CAPACITY: usize = 1024;
/// Max entries kept in the replay ring buffer. Subscribers (the
/// in-app dev console view) get this snapshot up front so events
/// emitted before they connected are visible — without it the
/// console looks empty until the next async log fires.
const REPLAY_CAPACITY: usize = 500;

static LOG_BUS: OnceLock<broadcast::Sender<DevLogEntry>> = OnceLock::new();
static REPLAY: OnceLock<Mutex<VecDeque<DevLogEntry>>> = OnceLock::new();
static SUBSCRIBER_INSTALLED: OnceLock<()> = OnceLock::new();

pub(crate) fn bus() -> &'static broadcast::Sender<DevLogEntry> {
    LOG_BUS.get_or_init(|| {
        let (tx, _rx) = broadcast::channel(CHANNEL_CAPACITY);
        tx
    })
}

fn replay_buf() -> &'static Mutex<VecDeque<DevLogEntry>> {
    REPLAY.get_or_init(|| Mutex::new(VecDeque::with_capacity(REPLAY_CAPACITY)))
}

/// Push an entry onto both the live broadcast channel and the
/// replay ring buffer. Called from `crate::log_capture` on every
/// captured tracing event.
pub(crate) fn record(entry: DevLogEntry) {
    if let Ok(mut buf) = replay_buf().lock() {
        if buf.len() >= REPLAY_CAPACITY {
            buf.pop_front();
        }
        buf.push_back(entry.clone());
    }
    let _ = bus().send(entry);
}

fn snapshot_replay() -> Vec<DevLogEntry> {
    replay_buf()
        .lock()
        .map(|b| b.iter().cloned().collect())
        .unwrap_or_default()
}

pub(crate) fn level_str(level: &Level) -> &'static str {
    match *level {
        Level::ERROR => "error",
        Level::WARN => "warn",
        Level::INFO => "info",
        Level::DEBUG => "debug",
        Level::TRACE => "trace",
    }
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Install the tracing subscriber that fans events into the dev
/// console. Idempotent: extra calls are no-ops. On failure (a
/// global subscriber was already installed by another crate), the
/// reason is logged to stderr so the host can diagnose the silent
/// "no logs in console" symptom.
#[frb]
pub fn init_dev_console() {
    SUBSCRIBER_INSTALLED.get_or_init(|| {
        let _ = bus();
        // Matches every moonproof_* crate. EnvFilter target matching
        // is per-crate (underscore-preserving), so a single
        // `moonproof=debug` directive does NOT match `moonproof_wallet`,
        // `moonproof_wallet_bridge`, etc — every crate has to be
        // listed explicitly when we want their debug events surfaced.
        let env_filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| {
            EnvFilter::new(
                "info,\
                 moonproof_wallet=debug,\
                 moonproof_wallet_bridge=debug,\
                 moonproof_runtime=debug,\
                 moonproof_indexer_client=debug,\
                 moonproof_node_client=debug,\
                 moonproof_keystore=debug,\
                 moonproof_prover=debug",
            )
        });
        let subscriber = Registry::default()
            .with(env_filter)
            .with(crate::log_capture::InAppLogLayer);
        if let Err(e) = tracing::subscriber::set_global_default(subscriber) {
            eprintln!(
                "[moonproof-sdk] dev console NOT installed — another tracing \
                 subscriber is already global: {e}. App-side log feed will \
                 stay empty."
            );
        } else {
            // Push a marker so consumers know subscription is live.
            tracing::info!(
                target: "dev_console",
                "moonproof-sdk dev console subscriber installed"
            );
        }
    });
}

/// Subscribe to live tracing events. The stream stays open until
/// the Dart subscriber drops; on overflow (more than
/// `CHANNEL_CAPACITY` events between sink reads) the consumer sees
/// a synthetic `[overflow]` warning and the stream resumes from the
/// latest event.
///
/// Replays the most recent [`REPLAY_CAPACITY`] entries up front so
/// the dev console isn't blank when the user opens it after boot
/// or a sync iteration.
#[frb]
pub async fn subscribe_dev_logs(sink: StreamSink<DevLogEntry>) -> anyhow::Result<()> {
    init_dev_console();
    // Subscribe BEFORE replaying so events that arrive during the
    // replay loop aren't lost.
    let mut rx = bus().subscribe();
    for entry in snapshot_replay() {
        if sink.add(entry).is_err() {
            return Ok(());
        }
    }
    loop {
        match rx.recv().await {
            Ok(entry) => {
                if sink.add(entry).is_err() {
                    break;
                }
            }
            Err(broadcast::error::RecvError::Lagged(n)) => {
                let _ = sink.add(DevLogEntry {
                    timestamp_ms: now_ms(),
                    level: "warn".to_owned(),
                    target: "dev_console".to_owned(),
                    message: format!("[overflow] dropped {n} log entries"),
                });
            }
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
    Ok(())
}

/// Emit a sentinel event the Dart-side dev console interprets as
/// "wipe my buffer". Broadcast channels don't expose a drain, so the
/// host clears its own list when this lands.
#[frb(sync)]
pub fn clear_dev_logs() {
    let _ = bus().send(DevLogEntry {
        timestamp_ms: now_ms(),
        level: "info".to_owned(),
        target: "dev_console".to_owned(),
        message: "__clear__".to_owned(),
    });
}
