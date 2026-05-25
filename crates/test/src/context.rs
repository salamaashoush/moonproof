//! [`TestContext`] — the entry point a test body receives.
//!
//! Owns the active backend (simulator or sandbox) plus the named-
//! signer registry. Test code calls `ctx.deploy::<C>()` and the
//! context dispatches to whichever backend is active.

#[cfg(feature = "sandbox")]
use std::path::PathBuf;

use crate::contract::Contract;
use crate::deployed::Deployed;
use crate::error::Result;
use crate::signer::{Signer, SignerRegistry};

/// Which backend a test runs against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    /// In-process layer-2 simulator. No docker, no proving. Cheap.
    /// The default — runs on every plain `cargo test`.
    #[cfg(feature = "simulator")]
    Simulator,
    /// Full ZK proving + docker harness. Slow (`~30 s` cold start).
    /// Opt in via `cargo test -- --ignored`.
    #[cfg(feature = "sandbox")]
    Sandbox,
}

impl Default for Layer {
    fn default() -> Self {
        #[cfg(feature = "simulator")]
        {
            return Layer::Simulator;
        }
        #[cfg(all(not(feature = "simulator"), feature = "sandbox"))]
        {
            return Layer::Sandbox;
        }
        #[cfg(all(not(feature = "simulator"), not(feature = "sandbox")))]
        {
            unreachable!("Layer::default requires either `simulator` or `sandbox` feature");
        }
    }
}

enum BackendKind {
    #[cfg(feature = "simulator")]
    Simulator(crate::simulator::SimulatorRuntime),
    #[cfg(feature = "sandbox")]
    Sandbox(crate::sandbox::SandboxRuntime),
}

/// Per-test context — receive one in your `#[moonproof::test]` body.
pub struct TestContext {
    backend: BackendKind,
    signers: SignerRegistry,
}

impl TestContext {
    /// Acquire a context for `layer`. The backend is constructed
    /// lazily — the docker harness only spins up on the first
    /// sandbox-layer deploy/call.
    pub async fn for_layer(layer: Layer) -> Result<Self> {
        match layer {
            #[cfg(feature = "simulator")]
            Layer::Simulator => Ok(Self {
                backend: BackendKind::Simulator(crate::simulator::SimulatorRuntime::new()),
                signers: SignerRegistry::with_defaults(),
            }),
            #[cfg(feature = "sandbox")]
            Layer::Sandbox => {
                let project_root = resolve_project_root()?;
                Ok(Self {
                    backend: BackendKind::Sandbox(crate::sandbox::SandboxRuntime::new(project_root)),
                    signers: SignerRegistry::with_defaults(),
                })
            }
        }
    }

    /// Sandbox-only escape hatch: build a sandbox-backed context with
    /// an explicit project root (instead of resolving from CWD via
    /// `moonproof.toml`). Useful when the test binary's CWD doesn't
    /// sit inside the project tree.
    #[cfg(feature = "sandbox")]
    pub fn for_sandbox_at(project_root: PathBuf) -> Result<Self> {
        Ok(Self {
            backend: BackendKind::Sandbox(crate::sandbox::SandboxRuntime::new(project_root)),
            signers: SignerRegistry::with_defaults(),
        })
    }

    /// Deploy a contract using its codegen-default constructor args
    /// + default witnesses. The default signer is `alice`.
    pub async fn deploy<C: Contract>(&mut self) -> Result<Deployed<C>>
    where
        C::Witnesses: Clone,
    {
        self.deploy_with::<C>(C::ConstructorArgs::default()).await
    }

    /// Deploy a contract with caller-supplied constructor args.
    pub async fn deploy_with<C: Contract>(
        &mut self,
        args: C::ConstructorArgs,
    ) -> Result<Deployed<C>>
    where
        C::Witnesses: Clone,
    {
        let signer = self.alice();
        let executable = C::build_executable()?;
        let ctor_args = C::ctor_args_to_runtime_value(args);
        match &self.backend {
            #[cfg(feature = "simulator")]
            BackendKind::Simulator(rt) => {
                let (handle, initial_state) =
                    rt.deploy::<C>(executable.clone(), ctor_args, &signer).await?;
                Ok(Deployed::new(handle, executable, initial_state, signer))
            }
            #[cfg(feature = "sandbox")]
            BackendKind::Sandbox(rt) => {
                let (handle, initial_state) =
                    rt.deploy::<C>(executable.clone(), ctor_args, &signer).await?;
                Ok(Deployed::new(handle, executable, initial_state, signer))
            }
        }
    }

    /// Deploy with caller-supplied witness implementation. Used for
    /// tests that script witness behaviour via the codegen-emitted
    /// `Mock<Name>Witnesses`.
    pub async fn deploy_with_witnesses<C: Contract>(
        &mut self,
        args: C::ConstructorArgs,
        witnesses: C::Witnesses,
    ) -> Result<Deployed<C>>
    where
        C::Witnesses: Clone,
    {
        let signer = self.alice();
        let executable = C::build_executable_with_witnesses(witnesses)?;
        let ctor_args = C::ctor_args_to_runtime_value(args);
        match &self.backend {
            #[cfg(feature = "simulator")]
            BackendKind::Simulator(rt) => {
                let (handle, initial_state) =
                    rt.deploy::<C>(executable.clone(), ctor_args, &signer).await?;
                Ok(Deployed::new(handle, executable, initial_state, signer))
            }
            #[cfg(feature = "sandbox")]
            BackendKind::Sandbox(rt) => {
                let (handle, initial_state) =
                    rt.deploy::<C>(executable.clone(), ctor_args, &signer).await?;
                Ok(Deployed::new(handle, executable, initial_state, signer))
            }
        }
    }

    /// Look up a signer by name; auto-registers at the next free
    /// derivation index if unseen.
    pub fn signer(&self, name: &str) -> Signer {
        self.signers.get_or_register(name)
    }

    pub fn alice(&self) -> Signer {
        self.signer("alice")
    }
    pub fn bob(&self) -> Signer {
        self.signer("bob")
    }
    pub fn charlie(&self) -> Signer {
        self.signer("charlie")
    }
    pub fn dave(&self) -> Signer {
        self.signer("dave")
    }
    pub fn eve(&self) -> Signer {
        self.signer("eve")
    }
    pub fn ferdie(&self) -> Signer {
        self.signer("ferdie")
    }

    /// Borrow the signer registry for advanced multi-party tests
    /// (registering custom names, querying derivation indices).
    pub fn signers(&self) -> &SignerRegistry {
        &self.signers
    }
}

#[cfg(feature = "sandbox")]
fn resolve_project_root() -> Result<PathBuf> {
    use crate::error::TestError;
    use moonproof_config::resolver::resolve as resolve_config;
    use std::path::Path;

    let cfg = resolve_config()
        .map_err(|e| TestError::SandboxSetup(format!("loading moonproof.toml: {e:#}")))?;
    let project_path = cfg.project_path.ok_or_else(|| {
        TestError::SandboxSetup(
            "no moonproof.toml found from current directory; \
             run `cargo test` from inside a moonproof project"
                .to_owned(),
        )
    })?;
    project_path
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            TestError::SandboxSetup(format!(
                "moonproof.toml at `{}` has no parent directory",
                project_path.display()
            ))
        })
}
