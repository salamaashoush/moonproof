//! Read a tagged-serialized finalized transaction (hex, stdin or
//! arg) and print its ledger transaction_hash + identifiers — to
//! check they match what the indexer stores.

use moonproof_ledger::serialize::Serializable;
use moonproof_wallet::FinalizedTransaction;

fn main() -> anyhow::Result<()> {
    let hex_in = match std::env::args().nth(1) {
        Some(a) => a,
        None => {
            use std::io::Read;
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s)?;
            s
        }
    };
    let bytes = hex::decode(hex_in.trim().trim_start_matches("0x"))?;
    let tx: FinalizedTransaction = moonproof_ledger::serialize::tagged_deserialize(&bytes[..])?;

    let h = tx.transaction_hash();
    println!("transaction_hash: {}", hex::encode(h.0 .0));
    println!("identifiers:");
    for id in tx.identifiers() {
        let mut buf = Vec::new();
        Serializable::serialize(&id, &mut buf)?;
        println!("  {}", hex::encode(buf));
    }
    Ok(())
}
