//! Sentinel resolution surface.
//!
//! Sentinels are `@`-prefixed tokens that the encoder substitutes at
//! call time:
//!
//! - `@wallet`                 — caller's coin / enc / signing key
//! - `@wallet:<name>`          — same but for a named wallet
//! - `@contract:<name>`        — `ContractAddress` for the named
//!   deployed contract on the current network
//! - `@contract:<name>@<network>` — explicit network override
//! - `@now`                    — chain-tip Timestamp (u64 seconds)
//! - `@hex32:<value>`          — pad-to-32-bytes hex shorthand
//! - `@nonce`                  — fresh 32-byte random nonce
//! - `@domain:<label>`         — sha256(label) right-padded
//! - `@bech32:<addr>`          — decode bech32 → coin/contract bytes
//!
//! The encoder doesn't care where the resolution comes from — it
//! depends on the [`SentinelContext`] trait.  Production callers wire
//! it to the unlocked keystore + deployment cache; tests use
//! [`NoSentinels`] which fails on every sentinel lookup.

use std::collections::BTreeMap;

use moonproof_runtime_ir::ir::TypeDescriptor;
use moonproof_runtime_ir::RuntimeValue as Value;
use rand::RngCore;
use sha2::{Digest, Sha256};

#[derive(Debug, thiserror::Error)]
pub enum SentinelError {
    #[error("unknown sentinel `{0}` — see `moonproof contract call --help`")]
    Unknown(String),
    #[error("sentinel `{0}` not supported in this context: {1}")]
    Unsupported(String, String),
    #[error("malformed sentinel `{0}`: {1}")]
    Malformed(String, String),
    #[error("sentinel `{name}` failed: {reason}")]
    Resolve { name: String, reason: String },
}

/// Result of resolving a sentinel: a JSON value shaped like the
/// surrounding `TypeDescriptor` expects.  Concrete shapes:
///
/// - `Bytes<32>` field → hex string
/// - `Struct{ZswapCoinPublicKey,..}` → `{"bytes": "<hex>"}`
/// - `Struct{ContractAddress,..}` → `{"bytes": "<hex>"}`
/// - `Uint{..}` → number / decimal string (used for `@now`)
#[derive(Debug, Clone)]
pub struct ResolvedSentinel(pub Value);

/// Host context resolving sentinels to JSON values typed against the
/// surrounding descriptor.
pub trait SentinelContext: Send + Sync {
    /// Resolve a single `@…` sentinel against the surrounding type.
    /// `raw` is the full sentinel text including the leading `@`.
    fn resolve(
        &self,
        raw: &str,
        descriptor: &TypeDescriptor,
    ) -> std::result::Result<ResolvedSentinel, SentinelError>;
}

/// Sentinel context that fails on every lookup — for tests and
/// situations where sentinels must not be expanded.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoSentinels;

impl SentinelContext for NoSentinels {
    fn resolve(
        &self,
        raw: &str,
        _descriptor: &TypeDescriptor,
    ) -> std::result::Result<ResolvedSentinel, SentinelError> {
        Err(SentinelError::Unsupported(
            raw.to_owned(),
            "no sentinel context wired (this command path runs without a wallet/cache)".into(),
        ))
    }
}

/// Pre-resolved key material associated with one keystore.
#[derive(Debug, Clone)]
pub struct WalletKeys {
    pub coin_pk: [u8; 32],
    pub enc_pk: [u8; 32],
}

/// Production sentinel resolver wired against an unlocked wallet, the
/// network's deployment cache, and the chain-tip block timestamp.
pub struct CallSentinels {
    /// Bare `@wallet` resolves against this set.
    pub primary: WalletKeys,
    /// Named `@wallet:<name>` lookups.
    pub named_wallets: BTreeMap<String, WalletKeys>,
    /// Network → contract-name → 32-byte address.
    pub contracts: BTreeMap<String, BTreeMap<String, [u8; 32]>>,
    /// Network resolved at call time (used when `@contract:<name>` has
    /// no `@<network>` qualifier).
    pub current_network: String,
    /// Chain-tip block timestamp in seconds since Unix epoch — used by
    /// `@now`.
    pub block_ts_secs: u64,
}

impl std::fmt::Debug for CallSentinels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallSentinels")
            .field("current_network", &self.current_network)
            .field("block_ts_secs", &self.block_ts_secs)
            .field(
                "named_wallets",
                &self.named_wallets.keys().collect::<Vec<_>>(),
            )
            .field(
                "contracts",
                &self
                    .contracts
                    .iter()
                    .map(|(net, m)| (net.clone(), m.keys().cloned().collect::<Vec<_>>()))
                    .collect::<Vec<_>>(),
            )
            .finish_non_exhaustive()
    }
}

impl SentinelContext for CallSentinels {
    fn resolve(
        &self,
        raw: &str,
        descriptor: &TypeDescriptor,
    ) -> std::result::Result<ResolvedSentinel, SentinelError> {
        let inner = raw
            .strip_prefix('@')
            .ok_or_else(|| SentinelError::Malformed(raw.into(), "missing leading `@`".into()))?;
        let (head, tail) = inner.split_once(':').map_or((inner, ""), |(a, b)| (a, b));
        match head {
            "wallet" => self.resolve_wallet(
                raw,
                descriptor,
                tail.is_empty()
                    .then_some("primary")
                    .map_or(Some(tail), Some),
            ),
            "contract" => self.resolve_contract(raw, descriptor, tail),
            "now" => self.resolve_now(raw, descriptor),
            "nonce" => Ok(ResolvedSentinel(Value::Bytes(random_nonce().to_vec()))),
            "hex32" => Self::resolve_hex32(raw, tail),
            "domain" => Self::resolve_domain(raw, tail),
            "bech32" => Err(SentinelError::Unsupported(
                raw.to_owned(),
                "bech32 sentinel resolves only against ZswapCoinPublicKey-shaped args; \
                 not yet implemented at the CLI surface — pass the bech32 via \
                 --recipient when that flag lands"
                    .into(),
            )),
            other => Err(SentinelError::Unknown(format!("@{other}"))),
        }
    }
}

impl CallSentinels {
    fn resolve_wallet(
        &self,
        raw: &str,
        descriptor: &TypeDescriptor,
        keystore: Option<&str>,
    ) -> std::result::Result<ResolvedSentinel, SentinelError> {
        let keys = match keystore {
            None | Some("" | "primary") => &self.primary,
            Some(name) => self
                .named_wallets
                .get(name)
                .ok_or_else(|| SentinelError::Resolve {
                    name: raw.into(),
                    reason: format!(
                        "no pre-unlocked wallet `{name}` available — pass --wallet \
                         {name} (and unlock first) or list it via the CLI's named-wallet path"
                    ),
                })?,
        };
        wrap_pubkey_for_descriptor(raw, descriptor, keys).map(ResolvedSentinel)
    }

    fn resolve_contract(
        &self,
        raw: &str,
        descriptor: &TypeDescriptor,
        tail: &str,
    ) -> std::result::Result<ResolvedSentinel, SentinelError> {
        let (name, network) = if let Some((n, net)) = tail.split_once('@') {
            (n.trim(), net.trim().to_owned())
        } else {
            (tail, self.current_network.clone())
        };
        if name.is_empty() {
            return Err(SentinelError::Malformed(
                raw.into(),
                "expected `@contract:<name>[@<network>]`".into(),
            ));
        }
        let by_net = self
            .contracts
            .get(&network)
            .ok_or_else(|| SentinelError::Resolve {
                name: raw.into(),
                reason: format!("no deployment cache loaded for network `{network}`"),
            })?;
        let address = by_net.get(name).ok_or_else(|| SentinelError::Resolve {
            name: raw.into(),
            reason: format!("contract `{name}` not deployed on network `{network}`"),
        })?;
        wrap_address_for_descriptor(raw, descriptor, address).map(ResolvedSentinel)
    }

    fn resolve_now(
        &self,
        raw: &str,
        descriptor: &TypeDescriptor,
    ) -> std::result::Result<ResolvedSentinel, SentinelError> {
        match descriptor {
            TypeDescriptor::Uint { .. } | TypeDescriptor::Counter | TypeDescriptor::Field => {
                Ok(ResolvedSentinel(Value::Int(i128::from(self.block_ts_secs))))
            }
            TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of } => {
                self.resolve_now(raw, of)
            }
            other => Err(SentinelError::Unsupported(
                raw.into(),
                format!("@now expects Uint/Counter/Field-shaped argument, got {other:?}"),
            )),
        }
    }

    fn resolve_hex32(
        raw: &str,
        tail: &str,
    ) -> std::result::Result<ResolvedSentinel, SentinelError> {
        let trimmed = tail.trim_start_matches("0x");
        let bytes = hex::decode(trimmed).map_err(|e| {
            SentinelError::Malformed(
                raw.into(),
                format!("expected hex value after `@hex32:`: {e}"),
            )
        })?;
        if bytes.len() > 32 {
            return Err(SentinelError::Malformed(
                raw.into(),
                format!("@hex32 input must be ≤ 32 bytes, got {}", bytes.len()),
            ));
        }
        let mut padded = bytes;
        padded.resize(32, 0);
        Ok(ResolvedSentinel(Value::Bytes(padded)))
    }

    fn resolve_domain(
        raw: &str,
        tail: &str,
    ) -> std::result::Result<ResolvedSentinel, SentinelError> {
        if tail.is_empty() {
            return Err(SentinelError::Malformed(
                raw.into(),
                "expected `@domain:<label>`".into(),
            ));
        }
        let mut h = Sha256::new();
        h.update(tail.as_bytes());
        let digest = h.finalize();
        Ok(ResolvedSentinel(Value::Bytes(digest.to_vec())))
    }
}

fn random_nonce() -> [u8; 32] {
    let mut buf = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut buf);
    buf
}

/// Render a wallet pubkey into the JSON shape `descriptor` expects.
fn wrap_pubkey_for_descriptor(
    raw: &str,
    descriptor: &TypeDescriptor,
    keys: &WalletKeys,
) -> std::result::Result<Value, SentinelError> {
    match descriptor {
        TypeDescriptor::Bytes { length: 32 } => Ok(Value::Bytes(keys.coin_pk.to_vec())),
        TypeDescriptor::Struct { name, elements } if elements.len() == 1 => {
            let pk = if name == "EncPublicKey" {
                keys.enc_pk
            } else {
                keys.coin_pk
            };
            let mut obj = std::collections::BTreeMap::new();
            obj.insert(elements[0].name.clone(), Value::Bytes(pk.to_vec()));
            Ok(Value::Object(obj))
        }
        // Compact OpenZeppelin `Either<ZswapCoinPublicKey, ContractAddress>` —
        // wallet keys occupy the `left` branch (`is_left = true`).
        TypeDescriptor::Struct { name, elements } if name == "Either" && elements.len() == 3 => {
            wrap_either_for_descriptor(raw, elements, true, &keys.coin_pk, keys)
        }
        TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of } => {
            wrap_pubkey_for_descriptor(raw, of, keys)
        }
        other => Err(SentinelError::Unsupported(
            raw.into(),
            format!(
                "@wallet expects Bytes<32>, single-field PublicKey-shaped struct, or Either<ZswapCoinPublicKey, ContractAddress>, got {other:?}"
            ),
        )),
    }
}

/// Render a contract address into the JSON shape `descriptor` expects.
fn wrap_address_for_descriptor(
    raw: &str,
    descriptor: &TypeDescriptor,
    address: &[u8; 32],
) -> std::result::Result<Value, SentinelError> {
    match descriptor {
        TypeDescriptor::Bytes { length: 32 } => Ok(Value::Bytes(address.to_vec())),
        // `encode_literal` lowers `TypeDescriptor::Contract` via
        // `TypeDescriptor::contract_address()`, which expects `{ "bytes": Bytes<32> }`.
        TypeDescriptor::Contract { .. } => {
            let mut obj = std::collections::BTreeMap::new();
            obj.insert("bytes".to_owned(), Value::Bytes(address.to_vec()));
            Ok(Value::Object(obj))
        }
        TypeDescriptor::Struct { name, elements } if elements.len() == 1 => {
            let _ = name; // any single-`bytes`-field struct is acceptable
            let mut obj = std::collections::BTreeMap::new();
            obj.insert(elements[0].name.clone(), Value::Bytes(address.to_vec()));
            Ok(Value::Object(obj))
        }
        // Compact OpenZeppelin `Either<ZswapCoinPublicKey, ContractAddress>` —
        // contract addresses occupy the `right` branch (`is_left = false`).
        TypeDescriptor::Struct { name, elements } if name == "Either" && elements.len() == 3 => {
            wrap_either_for_descriptor(
                raw,
                elements,
                false,
                address,
                &WalletKeys {
                    coin_pk: [0u8; 32],
                    enc_pk: [0u8; 32],
                },
            )
        }
        TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of } => {
            wrap_address_for_descriptor(raw, of, address)
        }
        other => Err(SentinelError::Unsupported(
            raw.into(),
            format!(
                "@contract sentinel expects Bytes<32> / single-field address struct / Contract<…> / Either<ZswapCoinPublicKey, ContractAddress>, got {other:?}"
            ),
        )),
    }
}

/// Build an `Either<L, R>` struct value where `is_left` selects whether the
/// active 32-byte key/address populates `left` (`@wallet`) or `right`
/// (`@contract:<name>`), zero-filling the inactive arm.
fn wrap_either_for_descriptor(
    raw: &str,
    elements: &[moonproof_runtime_ir::ir::StructField],
    is_left: bool,
    bytes: &[u8; 32],
    keys: &WalletKeys,
) -> std::result::Result<Value, SentinelError> {
    let find = |n: &str| elements.iter().find(|f| f.name == n);
    let (Some(left_f), Some(right_f)) = (find("left"), find("right")) else {
        return Err(SentinelError::Unsupported(
            raw.into(),
            "Either struct must contain `is_left`, `left`, and `right` fields".into(),
        ));
    };
    let zero_keys = WalletKeys {
        coin_pk: [0u8; 32],
        enc_pk: [0u8; 32],
    };
    let (left_val, right_val) = if is_left {
        (
            wrap_pubkey_for_descriptor(raw, &left_f.field_type, keys)?,
            wrap_address_for_descriptor(raw, &right_f.field_type, &[0u8; 32])?,
        )
    } else {
        (
            wrap_pubkey_for_descriptor(raw, &left_f.field_type, &zero_keys)?,
            wrap_address_for_descriptor(raw, &right_f.field_type, bytes)?,
        )
    };
    let mut obj = std::collections::BTreeMap::new();
    obj.insert("is_left".to_owned(), Value::Bool(is_left));
    obj.insert("left".to_owned(), left_val);
    obj.insert("right".to_owned(), right_val);
    Ok(Value::Object(obj))
}

#[cfg(test)]
mod tests {
    use super::*;
    use moonproof_runtime_ir::ir::StructField;

    fn coin_pk() -> [u8; 32] {
        let mut a = [0u8; 32];
        a[0] = 0xaa;
        a
    }
    fn enc_pk() -> [u8; 32] {
        let mut a = [0u8; 32];
        a[0] = 0xbb;
        a
    }

    fn ctx() -> CallSentinels {
        let mut named = BTreeMap::new();
        named.insert(
            "alice".into(),
            WalletKeys {
                coin_pk: [0x01; 32],
                enc_pk: [0x02; 32],
            },
        );
        let mut by_net = BTreeMap::new();
        by_net.insert("counter".to_owned(), [0xcc; 32]);
        let mut contracts = BTreeMap::new();
        contracts.insert("undeployed".to_owned(), by_net);
        CallSentinels {
            primary: WalletKeys {
                coin_pk: coin_pk(),
                enc_pk: enc_pk(),
            },
            named_wallets: named,
            contracts,
            current_network: "undeployed".into(),
            block_ts_secs: 1_700_000_000,
        }
    }

    fn pubkey_struct(name: &str) -> TypeDescriptor {
        TypeDescriptor::Struct {
            name: name.into(),
            elements: vec![StructField {
                name: "bytes".into(),
                field_type: TypeDescriptor::Bytes { length: 32 },
            }],
        }
    }

    #[test]
    fn wallet_resolves_into_zswap_coin_pk() {
        let s = ctx();
        let v = s
            .resolve("@wallet", &pubkey_struct("ZswapCoinPublicKey"))
            .unwrap();
        assert_eq!(v.0.get("bytes"), Some(&Value::Bytes(coin_pk().to_vec())));
    }

    #[test]
    fn wallet_and_contract_resolve_into_either_owner() {
        let either_desc = TypeDescriptor::Struct {
            name: "Either".into(),
            elements: vec![
                StructField {
                    name: "is_left".into(),
                    field_type: TypeDescriptor::Boolean,
                },
                StructField {
                    name: "left".into(),
                    field_type: pubkey_struct("ZswapCoinPublicKey"),
                },
                StructField {
                    name: "right".into(),
                    field_type: pubkey_struct("ContractAddress"),
                },
            ],
        };
        let s = ctx();
        let left = s.resolve("@wallet", &either_desc).unwrap().0;
        assert_eq!(left.get("is_left"), Some(&Value::Bool(true)));
        assert_eq!(
            left.get("left").and_then(|v| v.get("bytes")),
            Some(&Value::Bytes(coin_pk().to_vec()))
        );
        assert_eq!(
            left.get("right").and_then(|v| v.get("bytes")),
            Some(&Value::Bytes(vec![0u8; 32]))
        );

        let right = s.resolve("@contract:counter", &either_desc).unwrap().0;
        assert_eq!(right.get("is_left"), Some(&Value::Bool(false)));
        assert_eq!(
            right.get("left").and_then(|v| v.get("bytes")),
            Some(&Value::Bytes(vec![0u8; 32]))
        );
        assert_eq!(
            right.get("right").and_then(|v| v.get("bytes")),
            Some(&Value::Bytes(vec![0xccu8; 32]))
        );
    }

    #[test]
    fn wallet_resolves_into_enc_pk() {
        let s = ctx();
        let v = s
            .resolve("@wallet", &pubkey_struct("EncPublicKey"))
            .unwrap();
        assert_eq!(v.0.get("bytes"), Some(&Value::Bytes(enc_pk().to_vec())));
    }

    #[test]
    fn named_wallet_lookup() {
        let s = ctx();
        let v = s
            .resolve("@wallet:alice", &pubkey_struct("ZswapCoinPublicKey"))
            .unwrap();
        assert_eq!(v.0.get("bytes"), Some(&Value::Bytes(vec![0x01u8; 32])));
    }

    #[test]
    fn contract_resolves_against_default_network() {
        let s = ctx();
        let v = s
            .resolve("@contract:counter", &pubkey_struct("ContractAddress"))
            .unwrap();
        assert_eq!(v.0.get("bytes"), Some(&Value::Bytes(vec![0xccu8; 32])));
    }

    #[test]
    fn contract_resolves_with_explicit_network() {
        let s = ctx();
        let v = s
            .resolve(
                "@contract:counter@undeployed",
                &pubkey_struct("ContractAddress"),
            )
            .unwrap();
        assert_eq!(v.0.get("bytes"), Some(&Value::Bytes(vec![0xccu8; 32])));
    }

    #[test]
    fn unknown_contract_errors() {
        let s = ctx();
        let err = s
            .resolve("@contract:missing", &pubkey_struct("ContractAddress"))
            .unwrap_err();
        assert!(matches!(err, SentinelError::Resolve { .. }));
    }

    #[test]
    fn now_into_uint() {
        let s = ctx();
        let v = s
            .resolve(
                "@now",
                &TypeDescriptor::Uint {
                    maxval: moonproof_runtime_ir::ir::IntLit::from_u128(u128::from(u64::MAX)),
                    alignment_bytes: None,
                },
            )
            .unwrap();
        assert_eq!(v.0, Value::Int(1_700_000_000i128));
    }

    #[test]
    fn nonce_returns_32_byte_buffer() {
        let s = ctx();
        let v = s
            .resolve("@nonce", &TypeDescriptor::Bytes { length: 32 })
            .unwrap();
        assert_eq!(v.0.as_bytes().unwrap().len(), 32);
    }

    #[test]
    fn domain_hashes_label() {
        let s = ctx();
        let v = s
            .resolve("@domain:test", &TypeDescriptor::Bytes { length: 32 })
            .unwrap();
        let mut h = Sha256::new();
        h.update(b"test");
        let expect = h.finalize().to_vec();
        assert_eq!(v.0, Value::Bytes(expect));
    }

    #[test]
    fn hex32_pads_short_hex() {
        let s = ctx();
        let v = s
            .resolve("@hex32:abcd", &TypeDescriptor::Bytes { length: 32 })
            .unwrap();
        let mut expect = vec![0u8; 32];
        expect[0] = 0xab;
        expect[1] = 0xcd;
        assert_eq!(v.0, Value::Bytes(expect));
    }
}
