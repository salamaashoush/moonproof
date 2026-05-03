//! End-to-end test that drives the embedded engine the same way a
//! REPL session does, against the running local-dev harness.
//!
//! Marked `#[ignore]` because the test needs:
//!
//! - the bollard-driven sandbox up (`moonproof dev start`),
//! - a funded wallet keystore on the user's machine,
//! - `MOONPROOF_KEYSTORE_PASSWORD` set so the unlock can proceed
//!   unattended.
//!
//! Run with:
//!
//!   moonproof dev start
//!   moonproof wallet new console-e2e --scope user --no-keychain
//!   MOONPROOF_KEYSTORE_PASSWORD=consoletest123 \
//!     moonproof faucet --keystore console-e2e --no-keychain
//!   MOONPROOF_KEYSTORE_PASSWORD=consoletest123 \
//!     cargo test -p moonproof-console --test console_e2e -- --ignored
//!
//! `MOONPROOF_CONSOLE_E2E_WALLET` overrides the default wallet name.

use std::path::PathBuf;

use moonproof_console::{ConsoleArgs, Engine};

fn counter_dir() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("test-fixtures/contracts/counter");
    p
}

#[test]
#[ignore]
fn console_load_deploy_increment_round_trip() {
    let wallet = std::env::var("MOONPROOF_CONSOLE_E2E_WALLET")
        .unwrap_or_else(|_| "console-e2e".to_owned());
    assert!(
        std::env::var("MOONPROOF_KEYSTORE_PASSWORD").is_ok(),
        "set MOONPROOF_KEYSTORE_PASSWORD so the keystore unlock runs unattended"
    );
    let counter = counter_dir();
    assert!(
        counter.join("runtime-ir.cbor").exists(),
        "counter fixture missing at {}",
        counter.display()
    );

    let args = ConsoleArgs {
        wallet: Some(wallet),
        history_path: Some(std::env::temp_dir().join("moonproof-console-e2e-history")),
        ..ConsoleArgs::default()
    };
    let engine = Engine::new(args).expect("engine constructs");

    // Drive the e2e gate from the RFC, step-by-step. Pin handles to
    // `globalThis.__irHandle` / `__c` so each `engine.eval` call is
    // self-contained — separate calls don't share local-let scope.
    let ir_setup = format!(
        r#"globalThis.__irHandle = load("{}")"#,
        counter.display().to_string().replace('\\', "/")
    );
    engine.eval(&ir_setup).expect("load");
    engine
        .eval("globalThis.__c = await deploy(__irHandle)")
        .expect("deploy");

    // First increment; round should be 1.
    engine.eval("await __c.increment()").expect("increment 1");
    let round_after_first = engine
        .eval("await __c.ledger.round()")
        .expect("read round after first increment");
    assert_eq!(round_after_first.as_deref(), Some("1"));

    // Five more increments; round should be 6.
    for i in 0..5 {
        engine
            .eval("await __c.increment()")
            .unwrap_or_else(|e| panic!("increment {}: {e:#}", i + 2));
    }
    let round_after_six = engine
        .eval("await __c.ledger.round()")
        .expect("read round after sixth increment");
    assert_eq!(round_after_six.as_deref(), Some("6"));
}
