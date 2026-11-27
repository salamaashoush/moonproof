//! `moonproof inspect address` — decode and classify Midnight Bech32m
//! addresses and 32-byte hex contract addresses / hashes.

use std::path::Path;

use anyhow::{bail, Result};
use moonproof_wallet::address::MidnightBech32m;
use serde::Serialize;

use crate::cli::InspectAddressArgs;
use crate::commands::deploy;
use crate::config::resolver::resolve;
use crate::output;
use crate::wallet::chain;

#[derive(Debug, Serialize)]
struct AddressInspection {
    input: String,
    format: &'static str,
    role: String,
    network: Option<String>,
    type_tag: Option<String>,
    byte_len: usize,
    hex: String,
    matched_contract: Option<String>,
}

pub fn inspect_address(args: &InspectAddressArgs) -> Result<()> {
    let raw = args.address.trim();
    if raw.is_empty() {
        bail!("address cannot be empty");
    }

    let inspection = if raw.starts_with("mn_") {
        inspect_bech32m(raw)?
    } else {
        inspect_hex(raw, args.network.as_deref())?
    };

    if output::is_json(args.json) {
        output::print_json(&inspection)?;
        return Ok(());
    }

    let mut kv = output::Kv::new();
    kv.row("format", inspection.format);
    kv.row("role", &inspection.role);
    if let Some(ref net) = inspection.network {
        kv.row("network", net);
    }
    if let Some(ref tag) = inspection.type_tag {
        kv.row("type_tag", tag);
    }
    kv.row("bytes", inspection.byte_len.to_string());
    kv.row("hex", &inspection.hex);
    if let Some(ref name) = inspection.matched_contract {
        kv.row("deployed_contract", name);
    }
    kv.print();
    Ok(())
}

fn inspect_bech32m(raw: &str) -> Result<AddressInspection> {
    let parsed = MidnightBech32m::parse(raw)?;
    let role = match parsed.type_tag.as_str() {
        "addr" => "Unshielded NIGHT address",
        "shield-addr" => "Shielded address (coin + encryption keys)",
        "shield-cpk" => "Shielded coin public key",
        "shield-epk" => "Shielded encryption public key",
        "shield-esk" => "Shielded viewing / encryption secret key",
        "dust" | "dust-addr" => "DUST address",
        other => other,
    };
    Ok(AddressInspection {
        input: raw.to_owned(),
        format: "bech32m",
        role: role.to_owned(),
        network: Some(parsed.network.as_str().to_owned()),
        type_tag: Some(parsed.type_tag),
        byte_len: parsed.data.len(),
        hex: hex::encode(&parsed.data),
        matched_contract: None,
    })
}

fn inspect_hex(raw: &str, network_override: Option<&str>) -> Result<AddressInspection> {
    let stripped = raw
        .strip_prefix("0x")
        .or_else(|| raw.strip_prefix("0X"))
        .unwrap_or(raw);
    let bytes = hex::decode(stripped).map_err(|e| {
        anyhow::anyhow!(
            "unrecognized address `{raw}`: expected Midnight Bech32m (`mn_...`) or hex ({e})"
        )
    })?;
    let canonical = hex::encode(&bytes);
    let role = match bytes.len() {
        32 => "32-byte contract address / coin public key / hash",
        64 => "64-byte shielded address payload (coin PK + encryption PK)",
        n => {
            return Ok(AddressInspection {
                input: raw.to_owned(),
                format: "hex",
                role: format!("{n}-byte raw hex payload"),
                network: None,
                type_tag: None,
                byte_len: n,
                hex: canonical,
                matched_contract: None,
            });
        }
    };

    let matched_contract = find_deployed_contract(&canonical, network_override);
    Ok(AddressInspection {
        input: raw.to_owned(),
        format: "hex",
        role: role.to_owned(),
        network: None,
        type_tag: None,
        byte_len: bytes.len(),
        hex: canonical,
        matched_contract,
    })
}

fn find_deployed_contract(hex_addr: &str, network_override: Option<&str>) -> Option<String> {
    let cfg = resolve().ok()?;
    let project_root = cfg
        .project_path
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_path_buf))?;
    let net = chain::resolve_network(network_override).ok()?;
    let cache =
        deploy::read_cache(&deploy::deployment_cache_path(&project_root, &net.name)).ok()?;
    cache
        .contracts
        .iter()
        .find(|(_, c)| c.address.eq_ignore_ascii_case(hex_addr))
        .map(|(name, _)| format!("{name} ({})", net.name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use moonproof_wallet::NetworkId;

    #[test]
    fn inspects_bech32m_unshielded_address() {
        let encoded = MidnightBech32m::new("addr", NetworkId::Undeployed, vec![0xAB; 32])
            .unwrap()
            .to_string()
            .unwrap();
        let out = inspect_bech32m(&encoded).unwrap();
        assert_eq!(out.format, "bech32m");
        assert_eq!(out.network.as_deref(), Some("undeployed"));
        assert_eq!(out.type_tag.as_deref(), Some("addr"));
        assert_eq!(out.byte_len, 32);
        assert_eq!(out.hex, hex::encode([0xAB; 32]));
    }

    #[test]
    fn inspects_hex_contract_address() {
        let hex_addr = format!("0x{}", "11".repeat(32));
        let out = inspect_hex(&hex_addr, None).unwrap();
        assert_eq!(out.format, "hex");
        assert_eq!(out.byte_len, 32);
        assert_eq!(out.hex, "11".repeat(32));
    }
}
