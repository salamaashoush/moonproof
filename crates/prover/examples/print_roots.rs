//! Print the built-in artifact roots this build resolves, so a
//! generation mismatch in the ledger's versioned key paths is visible
//! without running a proof.
fn main() {
    for (label, files) in [
        ("zswap", moonproof_ledger::zswap::ZSWAP_EXPECTED_FILES),
        ("dust", moonproof_ledger::ledger::dust::DUST_EXPECTED_FILES),
    ] {
        println!("{label}:");
        for (path, hash, _) in files {
            println!("   {path}  expected-sha256={}", hex::encode(hash));
        }
    }
}
