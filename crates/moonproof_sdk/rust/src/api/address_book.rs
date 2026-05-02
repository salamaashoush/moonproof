//! Address book — local bech32 contacts saved alongside the
//! keystores at `<data_dir>/address-book.json`.
//!
//! Network-scoped: each entry stores the `network_id` it was saved
//! under so testnet contacts don't surface on mainnet (and the same
//! human label can map to different bech32 strings per network).
//!
//! Validation: every save round-trips the bech32 through
//! [`moonproof_wallet::address::UnshieldedAddress::parse`] so the
//! UI catches typos at save time rather than later at send time.

use std::path::PathBuf;

use flutter_rust_bridge::frb;
use moonproof_wallet::address::UnshieldedAddress;

const ADDRESS_BOOK_FILENAME: &str = "address-book.json";

/// One contact in the local address book.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AddressBookEntry {
    pub name: String,
    pub bech32: String,
    /// Network id label (matches `NetworkInfo::network_id`) so
    /// network-scoped reads stay isolated.
    pub network_id: String,
    /// Optional free-form note. Lace lets users annotate contacts
    /// with stuff like "Alice — exchange withdrawal".
    pub note: Option<String>,
}

/// Read every saved contact. Returns an empty list when the file
/// is missing or unreadable; callers can filter by `network_id` on
/// the Dart side rather than burning round-trip bandwidth pulling
/// all entries every read.
#[frb]
pub fn list_address_book(data_dir: Option<String>) -> anyhow::Result<Vec<AddressBookEntry>> {
    let path = address_book_path(data_dir)?;
    if !path.exists() {
        return Ok(Vec::new());
    }
    let bytes =
        std::fs::read(&path).map_err(|e| anyhow::anyhow!("reading {}: {e}", path.display()))?;
    let entries: Vec<AddressBookEntry> = serde_json::from_slice(&bytes)
        .map_err(|e| anyhow::anyhow!("parsing address book: {e}"))?;
    Ok(entries)
}

/// Insert or replace `entry`. Existing rows match on
/// `(network_id, bech32)` — saving the same address twice updates
/// the `name` / `note` rather than duplicating. Validates the bech32
/// up front so a typo can't poison the file.
#[frb]
pub fn save_address_book_entry(
    entry: AddressBookEntry,
    data_dir: Option<String>,
) -> anyhow::Result<()> {
    if entry.name.trim().is_empty() {
        anyhow::bail!("contact name is required");
    }
    UnshieldedAddress::parse(&entry.bech32)
        .map_err(|e| anyhow::anyhow!("invalid bech32 address: {e}"))?;
    let mut all = list_address_book(data_dir.clone()).unwrap_or_default();
    all.retain(|e| !(e.network_id == entry.network_id && e.bech32 == entry.bech32));
    all.push(entry);
    write_address_book(&all, data_dir)
}

/// Drop the contact identified by `(network_id, bech32)`. Quiet
/// no-op when the row doesn't exist.
#[frb]
pub fn delete_address_book_entry(
    bech32: String,
    network_id: String,
    data_dir: Option<String>,
) -> anyhow::Result<()> {
    let mut all = list_address_book(data_dir.clone()).unwrap_or_default();
    let before = all.len();
    all.retain(|e| !(e.network_id == network_id && e.bech32 == bech32));
    if all.len() == before {
        return Ok(());
    }
    write_address_book(&all, data_dir)
}

/// Look up a single contact by `(network_id, bech32)`. Used by the
/// Activity tab to render `Sent X NIGHT to Alice` instead of a raw
/// bech32 when the recipient is in the book.
#[frb]
pub fn find_address_book_entry(
    bech32: String,
    network_id: String,
    data_dir: Option<String>,
) -> anyhow::Result<Option<AddressBookEntry>> {
    let all = list_address_book(data_dir).unwrap_or_default();
    Ok(all
        .into_iter()
        .find(|e| e.network_id == network_id && e.bech32 == bech32))
}

fn address_book_path(data_dir: Option<String>) -> anyhow::Result<PathBuf> {
    let base = match data_dir {
        Some(s) => PathBuf::from(s),
        None => dirs::config_dir()
            .map(|p| p.join("moonproof").join("keystores"))
            .ok_or_else(|| anyhow::anyhow!("could not resolve a default config dir"))?,
    };
    Ok(base.join(ADDRESS_BOOK_FILENAME))
}

fn write_address_book(
    entries: &[AddressBookEntry],
    data_dir: Option<String>,
) -> anyhow::Result<()> {
    let path = address_book_path(data_dir)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| anyhow::anyhow!("create_dir_all {}: {e}", parent.display()))?;
    }
    let bytes = serde_json::to_vec_pretty(entries)
        .map_err(|e| anyhow::anyhow!("serializing address book: {e}"))?;
    std::fs::write(&path, &bytes)
        .map_err(|e| anyhow::anyhow!("writing {}: {e}", path.display()))?;
    Ok(())
}
