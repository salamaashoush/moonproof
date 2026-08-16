//! End-to-end test that drives the embedded engine the same way a
//! REPL session does, against the running local-dev harness.
//!
//! Marked `#[ignore]` because the test needs:
//!
//! - the bollard-driven sandbox up (`moonproof dev start`),
//! - a funded wallet keystore on the user's machine,
//! - `MOONPROOF_WALLET_PASSWORD` set so the unlock can proceed
//!   unattended.
//!
//! Run with:
//!
//!   moonproof dev start
//!   moonproof wallet new console-e2e --scope user --no-keychain
//!   MOONPROOF_WALLET_PASSWORD=consoletest123 \
//!     moonproof faucet --wallet console-e2e --no-keychain
//!   MOONPROOF_WALLET_PASSWORD=consoletest123 \
//!     cargo test -p moonproof-console --test console_e2e -- --ignored
//!
//! `moonproof faucet` funds from the genesis mint wallet, which only
//! exists on the local chain, so the active network has to be the
//! local preset for that step: `moonproof network use localdev` (the
//! test itself pins `localdev` regardless of the configured default).
//!
//! `MOONPROOF_CONSOLE_E2E_WALLET` overrides the default wallet name,
//! `MOONPROOF_CONSOLE_E2E_NETWORK` the network.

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
        std::env::var("MOONPROOF_WALLET_PASSWORD").is_ok(),
        "set MOONPROOF_WALLET_PASSWORD so the keystore unlock runs unattended"
    );
    let counter = counter_dir();
    assert!(
        counter.join("runtime-ir.cbor").exists(),
        "counter fixture missing at {}",
        counter.display()
    );

    // Pin the network: left unset the session inherits
    // `default_network` from the user's `~/.config/moonproof/config.toml`,
    // so whoever last ran `moonproof network use preview` sends this
    // test at a public network where the keystore has no dust.
    let args = ConsoleArgs {
        network: Some(
            std::env::var("MOONPROOF_CONSOLE_E2E_NETWORK").unwrap_or_else(|_| "localdev".into()),
        ),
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
