//! {{name}} — moonproof Rust dapp.
//!
//! Workflow:
//!
//!   1. moonproof dev start                # node + indexer + prover
//!   2. moonproof wallet new dev           # encrypted keystore
//!   3. moonproof faucet --keystore dev    # fund + register dust
//!   4. moonproof build                    # compactc + codegen rust
//!   5. moonproof deploy                   # submit deploy tx
//!   6. MOONPROOF_KEYSTORE_PASSWORD=... cargo run
//!
//! The dapp opens the project's `moonproof.toml`, unlocks the `dev`
//! keystore, finds the deployed counter on-chain, prints the current
//! `round` value, calls the `increment` circuit (with full ZK proving
//! + dust-fee balancing through the wallet provider), and prints the
//! advanced `round` value once the tx lands in a block.

mod contracts;

use anyhow::{Context, Result};
use moonproof_dapp::{find_deployed_contract, FindDeployedContractOptions, Project};
use moonproof_runtime::runtime_ir::RuntimeValue;
use moonproof_runtime::IrExecutable;

use crate::contracts::counter::{ledger, Counter, DefaultCounterWitnesses};

#[tokio::main]
async fn main() -> Result<()> {
    let project = Project::open()?;
    eprintln!("network: {}", project.network().name);

    let session = project
        .unlock_session("dev", false)
        .await
        .context("unlock keystore `dev` and sync wallet")?;

    let contract =
        Counter::new(DefaultCounterWitnesses).context("compile counter from runtime IR")?;
    let executable = contract.executable().clone();

    let providers = session.providers(&project.contract_dir("counter"))?;
    let address = project.deployed_address("counter")?;

    let mut rng = rand::rngs::OsRng;
    let found = find_deployed_contract(
        &mut rng,
        executable.clone(),
        providers.clone(),
        FindDeployedContractOptions {
            contract_address: address,
            signing_key: None,
            private_state_id: None,
            initial_private_state_bytes: None,
        },
    )
    .await
    .context("find deployed counter contract")?;

    let before = read_round(&providers, &address, executable.clone()).await?;
    eprintln!("counter before: {before}");

    eprintln!("calling increment (proving + balancing dust fee + submitting)...");
    let outcome = found
        .calls()
        .call(
            &mut rng,
            "increment",
            RuntimeValue::Null,
            session.call_options(),
        )
        .await
        .context("call increment")?;
    eprintln!(
        "increment landed: tx_hash={:?} block={}",
        outcome.finalized.tx_hash, outcome.finalized.block_height,
    );

    let after = read_round(&providers, &address, executable).await?;
    eprintln!("counter after:  {after}");
    println!("counter incremented: {before} -> {after}");
    Ok(())
}

async fn read_round(
    providers: &std::sync::Arc<moonproof_dapp::providers::ErasedProviders>,
    address: &moonproof_dapp::types::ContractAddress,
    executable: std::sync::Arc<IrExecutable<DefaultCounterWitnesses>>,
) -> Result<u64> {
    let state = moonproof_dapp::query_full(providers.as_ref(), address)
        .await
        .context("query contract state")?;
    let view = ledger(&state, executable);
    Ok(view.round()?)
}
