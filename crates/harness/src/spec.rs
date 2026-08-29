//! Harness specification — defaults baked as Rust constants in this
//! file, with per-service overrides from the layered config (see
//! [`SpecOverrides`]).
//!
//! Bumping a default image tag is a normal source-code edit, commit,
//! release; project- or user-level config can override the same
//! fields without rebuilding the binary.

/// Default image pin shipped with the binary.
#[derive(Debug, Clone)]
pub struct ImagePin {
    pub container_name: String,
    pub image: String,
    pub tag: String,
    /// Optional `sha256:...` digest. When set, the orchestrator
    /// refuses to use a pulled image whose `RepoDigest` doesn't match.
    /// When unset, the pull proceeds with a `tracing::warn`.
    pub digest: Option<String>,
}

impl ImagePin {
    pub fn image_ref(&self) -> String {
        match &self.digest {
            Some(d) => format!("{}@{}", self.image, d),
            None => format!("{}:{}", self.image, self.tag),
        }
    }
}

/// Override fragment from layered config. Each field is optional;
/// `None` means "keep the default".
#[derive(Debug, Default, Clone)]
pub struct ImageOverride {
    pub container_name: Option<String>,
    pub image: Option<String>,
    pub tag: Option<String>,
    pub digest: Option<String>,
}

impl ImagePin {
    pub fn with_override(mut self, ov: &ImageOverride) -> Self {
        if let Some(v) = ov.container_name.clone() {
            self.container_name = v;
        }
        if let Some(v) = ov.image.clone() {
            self.image = v;
        }
        if let Some(v) = ov.tag.clone() {
            self.tag = v;
        }
        if ov.digest.is_some() {
            self.digest = ov.digest.clone();
        }
        self
    }
}

/// Which ledger generation a harness stack speaks.
///
/// Mirrors `moonproof_ledger::LedgerEra`, spelled here so the harness
/// keeps its bollard-only dependency set — callers that already know
/// the generation pass it in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Ledger {
    /// Ledger 8 — what mainnet, preview and preprod run.
    #[default]
    V8,
    /// Ledger 9 — release-candidate images across the whole stack.
    V9,
}

impl Ledger {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::V8 => "ledger8",
            Self::V9 => "ledger9",
        }
    }
}

impl std::str::FromStr for Ledger {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "8" | "ledger8" | "v8" => Ok(Self::V8),
            "9" | "ledger9" | "v9" => Ok(Self::V9),
            other => Err(format!("unknown ledger generation `{other}` (expected 8 or 9)")),
        }
    }
}

/// Default image pin set for a generation. The ledger-8 defaults track
/// the same tags the vendored `harness/standalone.yml` carries;
/// bumping them is a commit + release in this file. The ledger-9 set
/// is release-candidate across the board — no live network runs it.
#[must_use]
pub fn default_proof_server_for(ledger: Ledger) -> ImagePin {
    ImagePin {
        container_name: "midnight-proof-server".to_owned(),
        image: "midnightntwrk/proof-server".to_owned(),
        tag: match ledger {
            Ledger::V8 => "8.1.0",
            // 9.0.0-rc.7 exists only as `-amd64` / `-arm64` tags with no
            // multi-arch manifest; rc.6 is the newest pullable on both.
            Ledger::V9 => "9.0.0-rc.6",
        }
        .to_owned(),
        digest: None,
    }
}

#[must_use]
pub fn default_indexer_for(_ledger: Ledger) -> ImagePin {
    // One image serves both generations. 4.4.0 indexes the ledger 8->9
    // hardfork crossing, so it reads pre-fork ledger-8 blocks and
    // post-fork ledger-9 blocks alike, and its GraphQL schema is the one
    // vendored under crates/indexer-client. The 4.3.x line carries the
    // same dust tblock fix but only 68 of the schema's 104 definitions —
    // it drops the bridge and contract-event types the client is built
    // against.
    ImagePin {
        container_name: "midnight-indexer".to_owned(),
        image: "midnightntwrk/indexer-standalone".to_owned(),
        tag: "4.4.0-rc.2".to_owned(),
        digest: None,
    }
}

#[must_use]
pub fn default_node_for(ledger: Ledger) -> ImagePin {
    ImagePin {
        container_name: "midnight-node".to_owned(),
        image: "midnightntwrk/midnight-node".to_owned(),
        tag: match ledger {
            Ledger::V8 => "1.0.1",
            Ledger::V9 => "2.1.0-beta.1",
        }
        .to_owned(),
        digest: None,
    }
}

pub fn default_proof_server() -> ImagePin {
    default_proof_server_for(Ledger::default())
}

pub fn default_indexer() -> ImagePin {
    default_indexer_for(Ledger::default())
}

pub fn default_node() -> ImagePin {
    default_node_for(Ledger::default())
}

/// Readiness signal a service emits when it's safe to send traffic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadinessSignal {
    /// Tail container logs and match each line against this regex.
    /// Used for services that don't expose an HTTP `/health` endpoint.
    LogPattern(String),
    /// Poll the URL until it returns 2xx.
    HttpHealth(String),
    /// Poll a Substrate JSON-RPC endpoint until `chain_getBlockHash`
    /// resolves the given height. `/health` goes green at genesis, but
    /// the indexer's SPO stage reads block 1 on startup and aborts the
    /// whole standalone process if it isn't there yet.
    SubstrateBlock { rpc_url: String, height: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortMapping {
    pub host: u16,
    pub container: u16,
}

/// One service in the harness. The orchestrator pulls the image,
/// creates the container with these settings, starts it, then waits
/// for the readiness signal.
///
/// `depends_on` carries the keys of other services this one needs
/// running first (e.g. `indexer` depends on `node` for its
/// `ws://node:9944` env var to resolve). The orchestrator
/// topologically sorts on this field; the `services` Vec order is
/// not load-bearing.
#[derive(Debug, Clone)]
pub struct HarnessService {
    pub key: &'static str,
    pub container_name: String,
    pub image_ref: String,
    pub digest: Option<String>,
    pub command: Vec<String>,
    pub ports: Vec<PortMapping>,
    pub env: Vec<(String, String)>,
    pub depends_on: Vec<&'static str>,
    pub readiness: ReadinessSignal,
}

/// Midnight **chain** network ID baked into the harness — the same
/// value the indexer publishes via `APP__APPLICATION__NETWORK_ID` and
/// the runtime stamps on every transaction. Local-dev is always
/// `"undeployed"`; testnet / mainnet have their own values.
pub const CHAIN_NETWORK_ID: &str = "undeployed";

/// Docker network name the orchestrator creates and attaches every
/// harness container to. Not the same as the chain network ID — this
/// is purely the bridge name Docker's embedded DNS resolves on, so
/// the indexer's `ws://node:9944` env var can find the node container
/// by hostname.
pub const DOCKER_NETWORK_NAME: &str = "moonproof-harness";

#[derive(Debug, Clone)]
pub struct HarnessSpec {
    /// Midnight chain network ID. Constant `CHAIN_NETWORK_ID` for
    /// the harness; field is exposed so future test harnesses with
    /// their own genesis can supply a different value without
    /// rewriting downstream consumers.
    pub network_id: String,
    /// Docker network name for inter-container DNS.
    pub docker_network: String,
    pub services: Vec<HarnessService>,
}

impl HarnessSpec {
    /// Look up a service by its `key` (`node`, `indexer`,
    /// `proof-server`). Returns `None` for unknown keys.
    pub fn service(&self, key: &str) -> Option<&HarnessService> {
        self.services.iter().find(|s| s.key == key)
    }
}

/// Per-service config overrides keyed by the same identifiers
/// `default_spec` uses (`node`, `indexer`, `proof-server`).
#[derive(Debug, Default, Clone)]
pub struct SpecOverrides {
    /// Which ledger generation to pin images for. Overrides still win
    /// over the generation's defaults.
    pub ledger: Ledger,
    pub node: Option<ImageOverride>,
    pub indexer: Option<ImageOverride>,
    pub proof_server: Option<ImageOverride>,
    /// Extra env vars to append to a service's existing env list.
    /// Keyed by the same identifier `default_spec` uses (`node`,
    /// `indexer`, `proof-server`). Used for ergonomic builder shims
    /// like `SandboxBuilder::with_in_memory_storage()` that need to
    /// inject `APP__INFRA__STORAGE__CNN_URL=sqlite::memory:` without
    /// the caller hand-crafting the full `HarnessSpec`.
    pub extra_env: ExtraEnv,
}

/// Per-service env-var extension table.
#[derive(Debug, Default, Clone)]
pub struct ExtraEnv {
    pub node: Vec<(String, String)>,
    pub indexer: Vec<(String, String)>,
    pub proof_server: Vec<(String, String)>,
}

/// Build a fresh harness spec from defaults + the supplied overrides.
/// Service order is `node` → `indexer` → `proof-server` so the
/// orchestrator's start loop satisfies `depends_on` naturally.
pub fn default_spec_with_overrides(overrides: &SpecOverrides) -> HarnessSpec {
    let node_pin = default_node_for(overrides.ledger)
        .with_override(overrides.node.as_ref().unwrap_or(&ImageOverride::default()));
    let indexer_pin = default_indexer_for(overrides.ledger).with_override(
        overrides
            .indexer
            .as_ref()
            .unwrap_or(&ImageOverride::default()),
    );
    let proof_pin = default_proof_server_for(overrides.ledger).with_override(
        overrides
            .proof_server
            .as_ref()
            .unwrap_or(&ImageOverride::default()),
    );

    HarnessSpec {
        network_id: CHAIN_NETWORK_ID.to_owned(),
        docker_network: DOCKER_NETWORK_NAME.to_owned(),
        services: vec![
            HarnessService {
                key: "node",
                container_name: node_pin.container_name.clone(),
                image_ref: node_pin.image_ref(),
                digest: node_pin.digest.clone(),
                command: vec![],
                ports: vec![PortMapping {
                    host: 9944,
                    container: 9944,
                }],
                env: {
                    let mut e = vec![
                        ("CFG_PRESET".to_owned(), "dev".to_owned()),
                        (
                            "SIDECHAIN_BLOCK_BENEFICIARY".to_owned(),
                            "04bcf7ad3be7a5c790460be82a713af570f22e0f801f6659ab8e84a52be6969e"
                                .to_owned(),
                        ),
                    ];
                    e.extend(overrides.extra_env.node.iter().cloned());
                    e
                },
                depends_on: vec![],
                readiness: ReadinessSignal::SubstrateBlock {
                    rpc_url: "http://127.0.0.1:9944".to_owned(),
                    height: 1,
                },
            },
            HarnessService {
                key: "indexer",
                container_name: indexer_pin.container_name.clone(),
                image_ref: indexer_pin.image_ref(),
                digest: indexer_pin.digest.clone(),
                command: vec![],
                ports: vec![PortMapping {
                    host: 8088,
                    container: 8088,
                }],
                env: {
                    let mut e = vec![
                        (
                            "APP__APPLICATION__NETWORK_ID".to_owned(),
                            "undeployed".to_owned(),
                        ),
                        (
                            "APP__INFRA__NODE__URL".to_owned(),
                            "ws://node:9944".to_owned(),
                        ),
                        (
                            "APP__INFRA__STORAGE__PASSWORD".to_owned(),
                            "indexer".to_owned(),
                        ),
                        (
                            "APP__INFRA__PUB_SUB__PASSWORD".to_owned(),
                            "indexer".to_owned(),
                        ),
                        (
                            "APP__INFRA__LEDGER_STATE_STORAGE__PASSWORD".to_owned(),
                            "indexer".to_owned(),
                        ),
                        (
                            "APP__INFRA__SECRET".to_owned(),
                            "303132333435363738393031323334353637383930313233343536373839303132"
                                .to_owned(),
                        ),
                        // Required since indexer 4.3.2. On a local stack the
                        // SPO node is the same node and the Blockfrost id is
                        // never dereferenced.
                        (
                            "APP__INFRA__SPO_NODE__URL".to_owned(),
                            "ws://node:9944".to_owned(),
                        ),
                        (
                            "APP__INFRA__SPO_NODE__BLOCKFROST_ID".to_owned(),
                            "e2e-test-dummy-id".to_owned(),
                        ),
                        (
                            "RUST_LOG".to_owned(),
                            "indexer=info,chain_indexer=info,indexer_api=info,wallet_indexer=info,\
                             indexer_common=info,fastrace_opentelemetry=off,info"
                                .to_owned(),
                        ),
                    ];
                    e.extend(overrides.extra_env.indexer.iter().cloned());
                    e
                },
                depends_on: vec!["node"],
                readiness: ReadinessSignal::LogPattern("starting indexing".to_owned()),
            },
            HarnessService {
                key: "proof-server",
                container_name: proof_pin.container_name.clone(),
                image_ref: proof_pin.image_ref(),
                digest: proof_pin.digest.clone(),
                command: vec!["midnight-proof-server -v".to_owned()],
                ports: vec![PortMapping {
                    host: 6300,
                    container: 6300,
                }],
                env: {
                    let mut e = vec![("RUST_BACKTRACE".to_owned(), "full".to_owned())];
                    e.extend(overrides.extra_env.proof_server.iter().cloned());
                    e
                },
                depends_on: vec![],
                readiness: ReadinessSignal::LogPattern(
                    "Actix runtime found; starting in Actix runtime".to_owned(),
                ),
            },
        ],
    }
}

/// Build the default harness spec with no overrides applied.
pub fn default_spec() -> HarnessSpec {
    default_spec_with_overrides(&SpecOverrides::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_ref_uses_tag_when_digest_is_absent() {
        let p = ImagePin {
            container_name: "c".to_owned(),
            image: "registry/img".to_owned(),
            tag: "1.2.3".to_owned(),
            digest: None,
        };
        assert_eq!(p.image_ref(), "registry/img:1.2.3");
    }

    #[test]
    fn image_ref_uses_digest_when_present() {
        let p = ImagePin {
            container_name: "c".to_owned(),
            image: "registry/img".to_owned(),
            tag: "1.2.3".to_owned(),
            digest: Some("sha256:abc".to_owned()),
        };
        assert_eq!(p.image_ref(), "registry/img@sha256:abc");
    }

    #[test]
    fn override_replaces_only_specified_fields() {
        let pin = default_node().with_override(&ImageOverride {
            tag: Some("9.9.9".to_owned()),
            ..Default::default()
        });
        assert_eq!(pin.image, "midnightntwrk/midnight-node");
        assert_eq!(pin.tag, "9.9.9");
        assert!(pin.digest.is_none());
    }

    #[test]
    fn override_can_pin_digest() {
        let pin = default_indexer().with_override(&ImageOverride {
            digest: Some("sha256:cafebabe".to_owned()),
            ..Default::default()
        });
        assert_eq!(pin.digest.as_deref(), Some("sha256:cafebabe"));
        assert!(pin.image_ref().contains("@sha256:cafebabe"));
    }

    #[test]
    fn indexer_depends_on_node() {
        let spec = default_spec();
        assert_eq!(spec.service("indexer").unwrap().depends_on, vec!["node"]);
        assert!(spec.service("node").unwrap().depends_on.is_empty());
        assert!(spec.service("proof-server").unwrap().depends_on.is_empty());
    }

    #[test]
    fn default_spec_carries_undeployed_chain_network() {
        assert_eq!(default_spec().network_id, "undeployed");
    }

    #[test]
    fn default_spec_carries_moonproof_harness_docker_network() {
        assert_eq!(default_spec().docker_network, "moonproof-harness");
    }

    #[test]
    fn proof_server_carries_log_pattern_readiness() {
        let spec = default_spec();
        let ps = spec.service("proof-server").unwrap();
        match &ps.readiness {
            ReadinessSignal::LogPattern(p) => {
                assert!(p.contains("Actix runtime"));
            }
            other => panic!("expected log-pattern readiness, got {other:?}"),
        }
    }

    #[test]
    fn node_carries_substrate_block_readiness() {
        let spec = default_spec();
        let n = spec.service("node").unwrap();
        match &n.readiness {
            ReadinessSignal::SubstrateBlock { rpc_url, height } => {
                assert!(rpc_url.contains("9944"));
                assert_eq!(*height, 1);
            }
            other => panic!("expected substrate-block readiness, got {other:?}"),
        }
    }

    #[test]
    fn override_applied_to_full_spec_changes_image_ref() {
        let overrides = SpecOverrides {
            node: Some(ImageOverride {
                tag: Some("0.0.0-test".to_owned()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let spec = default_spec_with_overrides(&overrides);
        let node = spec.service("node").unwrap();
        assert!(node.image_ref.ends_with(":0.0.0-test"));
        // Indexer + proof-server still on defaults.
        assert!(spec
            .service("indexer")
            .unwrap()
            .image_ref
            .contains(&format!(":{}", default_indexer().tag)));
    }
}
