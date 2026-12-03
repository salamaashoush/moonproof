use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use moonproof_codegen_core::TypedContractIR;
use moonproof_runtime::types::VerifierKey;
use moonproof_runtime_ir::ir::{CircuitBody, Constructor, LedgerField, MoonIr, Witness};
use moonproof_simulator::ContractAuditReport;

use crate::error::{Error, Result};

/// A compiled contract: its runtime IR and the typed view of it that
/// decodes ledger fields and checks circuit names.
#[derive(Clone)]
pub struct Artifact {
    name: String,
    dir: PathBuf,
    url: Option<String>,
    typed: Arc<TypedContractIR>,
    verifier_keys: Arc<HashMap<String, VerifierKey>>,
}

impl std::fmt::Debug for Artifact {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Artifact")
            .field("name", &self.name)
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

impl Artifact {
    /// The compiled contract at `path`: a `.compact` source, compiled on
    /// demand into a cache keyed by its contents (lifting stock compactc
    /// output when the compiler is not the runtime-IR fork); a contract's
    /// output directory or its `compiler/` subdirectory; or its
    /// `contract.mpir`.
    ///
    /// # Errors
    ///
    /// When `path` is none of those, or the source does not compile.
    pub fn load(path: &Path) -> Result<Self> {
        let fail = |message: String| Error::Load {
            name: path.display().to_string(),
            message,
        };
        if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("compact") {
            #[cfg(target_arch = "wasm32")]
            {
                return Err(fail(
                    "compiling .compact sources is not supported in a browser; load a compiled artifact directory".to_owned(),
                ));
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                let source = std::fs::read(path).map_err(|e| fail(e.to_string()))?;
                let digest = hex_digest(&source);
                let out_dir = dirs::cache_dir()
                    .ok_or_else(|| fail("no cache directory for compiled contracts".to_owned()))?
                    .join("moonproof")
                    .join("compactc")
                    .join(digest);
                std::fs::create_dir_all(&out_dir).map_err(|e| fail(e.to_string()))?;
                moonproof_compactc_runner::ensure_runtime_ir(
                    &out_dir,
                    path,
                    moonproof_compactc_runner::IrSource::Auto,
                )
                .map_err(|e| fail(format!("{e:#}")))?;
                let name = path
                    .file_stem()
                    .and_then(|n| n.to_str())
                    .unwrap_or("contract");
                return Self::from_dir(name, &out_dir);
            }
        }
        let dir = if path.is_file() {
            path.parent().unwrap_or(path)
        } else {
            path
        };
        let dir = if dir.file_name().and_then(|n| n.to_str()) == Some("compiler") {
            dir.parent().unwrap_or(dir)
        } else {
            dir
        };
        let name = dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("contract");
        Self::from_dir(name, dir)
    }

    /// The contract compiled into `dir` (its `contract.mpir` at the top
    /// or under `compiler/`), named `name`.
    ///
    /// # Errors
    ///
    /// When `dir` holds no runtime IR or the IR does not load.
    pub fn from_dir(name: &str, dir: &Path) -> Result<Self> {
        if !dir.join("contract.mpir").is_file()
            && !dir.join("compiler").join("contract.mpir").is_file()
        {
            return Err(Error::MissingArtifact(
                dir.join("compiler").join("contract.mpir"),
            ));
        }
        let typed =
            moonproof_codegen_core::load::load_typed_contract_ir(name, dir).map_err(|e| {
                Error::Load {
                    name: name.to_owned(),
                    message: e.to_string(),
                }
            })?;
        let verifier_keys = typed
            .runtime_ir
            .constructor
            .register_operations
            .iter()
            .filter_map(|circuit| {
                let path = dir.join("keys").join(format!("{circuit}.verifier"));
                std::fs::read(path)
                    .ok()
                    .map(|bytes| (circuit.clone(), VerifierKey::new(bytes)))
            })
            .collect();
        Ok(Self {
            name: name.to_owned(),
            dir: dir.to_path_buf(),
            url: None,
            typed: Arc::new(typed),
            verifier_keys: Arc::new(verifier_keys),
        })
    }

    /// The contract `name` from its runtime IR (`contract.mpir`) and
    /// the verifier key of each of its circuits, held in memory: what a
    /// browser has after fetching a compiled contract.
    ///
    /// # Errors
    ///
    /// When the IR does not decode or a type in it does not resolve.
    pub fn from_bytes(
        name: &str,
        runtime_ir: &[u8],
        verifier_keys: HashMap<String, Vec<u8>>,
    ) -> Result<Self> {
        let load = |message: String| Error::Load {
            name: name.to_owned(),
            message,
        };
        let ir =
            moonproof_runtime_ir::from_cbor_slice(runtime_ir).map_err(|e| load(e.to_string()))?;
        let manifest =
            moonproof_codegen_core::manifest::ContentAddressedManifest::from_verifier_keys(
                verifier_keys
                    .iter()
                    .map(|(circuit, bytes)| (circuit.as_str(), bytes.as_slice())),
            );
        let typed = moonproof_codegen_core::load::typed_contract_ir(name, ir, manifest)
            .map_err(|e| load(e.to_string()))?;
        let verifier_keys = verifier_keys
            .into_iter()
            .map(|(circuit, bytes)| (circuit, VerifierKey::new(bytes)))
            .collect();
        Ok(Self {
            name: name.to_owned(),
            dir: PathBuf::new(),
            url: None,
            typed: Arc::new(typed),
            verifier_keys: Arc::new(verifier_keys),
        })
    }

    /// Record the base URL this artifact was fetched from (so a network
    /// chain can lazily fetch `keys/<circuit>.prover` and `zkir/<circuit>.bzkir`).
    #[must_use]
    pub fn with_url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }

    /// The base URL this artifact was fetched from, when loaded over HTTP.
    #[must_use]
    pub fn url(&self) -> Option<&str> {
        self.url.as_deref()
    }

    /// The project contract `name`, from `[contracts.<name>]` in the
    /// project at `root`: its `output_dir` when set, else
    /// `managed/<name>/`.
    ///
    /// # Errors
    ///
    /// When the project declares no such contract or it has not been
    /// built.
    pub fn from_project(
        root: &Path,
        config: &moonproof_config::Config,
        name: &str,
    ) -> Result<Self> {
        let Some(section) = config.contracts.get(name) else {
            return Err(Error::UnknownContract {
                name: name.to_owned(),
                declared: config
                    .contracts
                    .keys()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", "),
            });
        };
        let dir = section.output_dir.as_deref().map_or_else(
            || moonproof_config::paths::managed_dir(root, name),
            |out| root.join(out),
        );
        Self::from_dir(name, &dir)
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The directory the artifact was loaded from.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Where the runtime IR lives in [`Self::dir`].
    #[must_use]
    pub fn ir_path(&self) -> PathBuf {
        let nested = self.dir.join("compiler").join("contract.mpir");
        if nested.is_file() {
            nested
        } else {
            self.dir.join("contract.mpir")
        }
    }

    /// The contract's runtime IR.
    #[must_use]
    pub fn ir(&self) -> &Arc<MoonIr> {
        &self.typed.runtime_ir
    }

    /// The verifier key of each circuit the contract registers, from its
    /// `keys/` directory; a circuit without a key file is absent.
    #[must_use]
    pub fn verifier_keys(&self) -> &HashMap<String, VerifierKey> {
        &self.verifier_keys
    }

    /// Every exported circuit.
    #[must_use]
    pub fn circuits(&self) -> &[CircuitBody] {
        &self.typed.runtime_ir.circuits
    }

    /// The constructor, with the arguments a deploy passes it.
    #[must_use]
    pub fn constructor(&self) -> &Constructor {
        &self.typed.runtime_ir.constructor
    }

    /// Every ledger field, in declaration order.
    #[must_use]
    pub fn ledger_fields(&self) -> &[LedgerField] {
        &self.typed.runtime_ir.ledger
    }

    /// The witnesses its circuits call, with their argument and result types.
    #[must_use]
    pub fn witnesses(&self) -> &[Witness] {
        &self.typed.runtime_ir.witnesses
    }

    /// The circuit `name`.
    ///
    /// # Errors
    ///
    /// When the contract has no such circuit.
    pub fn circuit(&self, name: &str) -> Result<&CircuitBody> {
        self.circuits()
            .iter()
            .find(|c| c.name == name && c.exported && c.proof)
            .or_else(|| {
                self.circuits()
                    .iter()
                    .find(|c| c.name == name && c.exported)
            })
            .or_else(|| self.circuits().iter().find(|c| c.name == name))
            .ok_or_else(|| Error::UnknownCircuit {
                contract: self.name.clone(),
                circuit: name.to_owned(),
                available: self
                    .circuits()
                    .iter()
                    .filter(|c| c.exported)
                    .map(|c| c.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            })
    }

    /// The ledger field `name`.
    ///
    /// # Errors
    ///
    /// When the contract has no such field.
    pub fn ledger_field(&self, name: &str) -> Result<&LedgerField> {
        self.ledger_fields()
            .iter()
            .find(|f| f.name == name && f.exported)
            .or_else(|| self.ledger_fields().iter().find(|f| f.name == name))
            .ok_or_else(|| Error::UnknownField {
                contract: self.name.clone(),
                field: name.to_owned(),
                available: self
                    .ledger_fields()
                    .iter()
                    .filter(|f| f.exported)
                    .map(|f| f.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            })
    }

    /// Run the static `MP001`–`MP005` privacy auditor over this artifact's
    /// runtime IR.
    #[must_use]
    pub fn static_audit(&self) -> ContractAuditReport {
        moonproof_simulator::audit_contract(&self.name, self.ir())
    }

    /// Run the static `MP001`–`MP005` privacy auditor over this artifact and
    /// fail with formatted diagnostics if any warning (`Medium`) or error
    /// (`High`) finding is present.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Verify`] containing the formatted findings when the
    /// contract fails the static privacy audit.
    pub fn assert_privacy_clean(&self) -> Result<ContractAuditReport> {
        moonproof_simulator::assert_privacy_clean(&self.name, self.ir()).map_err(|e| {
            Error::Verify {
                contract: self.name.clone(),
                message: e.to_string(),
            }
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn hex_digest(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    use std::fmt::Write as _;
    sha2::Sha256::digest(bytes)
        .iter()
        .fold(String::new(), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        })
}

/// What a compiled contract declares, as `moonproof inspect contract` and
/// every binding show it.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactSummary {
    pub name: String,
    pub compactc_version: String,
    pub language_version: String,
    pub runtime_version: String,
    pub schema_version: u32,
    pub contract_dir: String,
    pub manifest: ManifestSummary,
    /// The exported, provable circuits.
    pub circuits: Vec<Signature>,
    pub ledger: Vec<FieldSummary>,
    pub witnesses: Vec<Signature>,
}

/// How many keys and circuits the compiler wrote.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestSummary {
    pub verifier_keys: usize,
    pub prover_keys: usize,
    pub zkir: usize,
}

/// A circuit's or a witness's signature: `name: Type` per argument.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Signature {
    pub name: String,
    pub arguments: Vec<String>,
    pub result: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct FieldSummary {
    pub name: String,
    pub exported: bool,
    pub storage: moonproof_runtime_ir::ir::Storage,
}

impl Artifact {
    /// What the contract declares: its compiler, keys, circuits, ledger
    /// fields and witnesses.
    #[must_use]
    pub fn summary(&self) -> ArtifactSummary {
        let ir = &self.typed.runtime_ir;
        let signature =
            |name: &str,
             arguments: &[moonproof_runtime_ir::ir::Argument],
             result: &moonproof_runtime_ir::ir::TypeDescriptor| Signature {
                name: name.to_owned(),
                arguments: arguments
                    .iter()
                    .map(|a| format!("{}: {}", a.name, a.arg_type))
                    .collect(),
                result: result.to_string(),
            };
        ArtifactSummary {
            name: self.name.clone(),
            compactc_version: ir.compiler_version.clone(),
            language_version: ir.language_version.clone(),
            runtime_version: ir.runtime_version.clone(),
            schema_version: ir.schema_version,
            contract_dir: self.dir.display().to_string(),
            manifest: ManifestSummary {
                verifier_keys: self.typed.manifest.verifier_keys.len(),
                prover_keys: self.typed.manifest.prover_keys.len(),
                zkir: self.typed.manifest.zkir.len(),
            },
            circuits: ir
                .circuits
                .iter()
                .filter(|c| c.exported && c.proof)
                .map(|c| signature(&c.name, &c.arguments, &c.result_type))
                .collect(),
            ledger: ir
                .ledger
                .iter()
                .map(|f| FieldSummary {
                    name: f.name.clone(),
                    exported: f.exported,
                    storage: f.storage.clone(),
                })
                .collect(),
            witnesses: ir
                .witnesses
                .iter()
                .map(|w| signature(&w.name, &w.arguments, &w.result_type))
                .collect(),
        }
    }
}
