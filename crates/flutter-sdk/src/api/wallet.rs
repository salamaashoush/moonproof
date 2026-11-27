//! Wallet address derivation helpers for Flutter & Dart applications.

use flutter_rust_bridge::frb;
use moonproof_keystore::seed as ks_seed;
use moonproof_wallet::abstractions::NetworkId;

/// Derived Midnight addresses for a BIP39 mnemonic + network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivedAddresses {
    pub network: String,
    pub night_address: Option<String>,
    pub shielded_address: Option<String>,
    pub dust_address: Option<String>,
    pub coin_pk_hex: String,
    pub enc_pk_hex: String,
}

/// Derive Midnight addresses (unshielded NIGHT, shielded, dust) from a
/// BIP39 mnemonic phrase for `network` (`"undeployed"`, `"preview"`,
/// `"preprod"`, `"mainnet"`).
#[frb]
pub fn derive_addresses_from_mnemonic(
    mnemonic: String,
    network: String,
) -> anyhow::Result<DerivedAddresses> {
    let net = NetworkId::from_label(&network);
    let seed = ks_seed::seed_from_mnemonic(&mnemonic)
        .map_err(|e| anyhow::anyhow!("parsing mnemonic: {e}"))?;
    let addrs = seed.expose(|b| moonproof_wallet::derive_addresses(&b.0, &net))?;
    Ok(DerivedAddresses {
        network: addrs.network,
        night_address: addrs.night_bech32,
        shielded_address: addrs.shielded_bech32,
        dust_address: addrs.dust_bech32,
        coin_pk_hex: addrs.coin_pk_hex,
        enc_pk_hex: addrs.enc_pk_hex,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::keystore::generate_mnemonic;

    #[test]
    fn derives_addresses_from_generated_mnemonic() {
        let mnemonic = generate_mnemonic(12).expect("mnemonic");
        let addrs = derive_addresses_from_mnemonic(mnemonic, "undeployed".to_owned())
            .expect("derive addresses");
        assert!(addrs.night_address.is_some());
        assert_ne!(addrs.coin_pk_hex, "");
    }
}
