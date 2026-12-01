//! Shared helpers and declarative macros consumed by `moonproof-codegen`
//! generated Rust contract modules. Keeps generated files concise and free of
//! per-contract lifecycle / schema-cache boilerplate.

use std::sync::{Arc, OnceLock};

use moonproof_runtime::{IrExecutable, NoWitnesses};

use crate::error::{SdkError, SdkResult};

/// Load and cache a witness-free schema `IrExecutable` from embedded CBOR bytes.
pub fn load_cached_schema_executable(
    cache: &'static OnceLock<Arc<IrExecutable<NoWitnesses>>>,
    contract_name: &str,
    cbor: &[u8],
) -> SdkResult<Arc<IrExecutable<NoWitnesses>>> {
    if let Some(exec) = cache.get() {
        return Ok(Arc::clone(exec));
    }
    let exec = Arc::new(
        IrExecutable::from_cbor_slice(cbor, Arc::new(NoWitnesses))
            .map_err(|e| SdkError::Chain(format!("load embedded IR for `{contract_name}`: {e}")))?,
    );
    Ok(Arc::clone(cache.get_or_init(|| exec)))
}

/// Emit the standard `artifact()`, `<Name>LedgerView`, `ledger_from_state()`,
/// and `<Name>Client` lifecycle/state boilerplate for a generated contract.
#[macro_export]
macro_rules! impl_typed_client_base {
    (
        contract_name = $contract_name:ident,
        cbor = $cbor:ident,
        args = $args:ident,
        default_witnesses = $default_w:ident,
        ledger = $ledger:ident,
        ledger_fn = $ledger_fn:ident,
        ledger_view = $ledger_view:ident,
        client = $client:ident $(,)?
    ) => {
        /// Build an in-memory `Artifact` from this contract's embedded `RUNTIME_IR_CBOR`.
        pub fn artifact() -> $crate::SdkResult<$crate::Artifact> {
            $crate::Artifact::from_bytes($contract_name, $cbor, ::std::collections::HashMap::new())
                .map_err($crate::SdkError::from)
        }

        /// Owned, `'static` typed ledger view over a `ContractState`.
        pub struct $ledger_view {
            state: $crate::ContractState<$crate::InMemoryDB>,
            executable: ::std::sync::Arc<$crate::IrExecutable<$default_w>>,
        }

        impl $ledger_view {
            /// Borrow the underlying ledger reader view.
            #[must_use]
            pub fn as_ledger(&self) -> $ledger<'_, $default_w> {
                $ledger_fn(&self.state, ::std::sync::Arc::clone(&self.executable))
            }

            /// Inspect the underlying raw `ContractState`.
            #[must_use]
            pub fn state(&self) -> &$crate::ContractState<$crate::InMemoryDB> {
                &self.state
            }
        }

        /// Decode an owned `ContractState` into a typed ledger view using a cached schema executable.
        pub fn ledger_from_state(
            state: $crate::ContractState<$crate::InMemoryDB>,
        ) -> $crate::SdkResult<$ledger_view> {
            static EXEC: ::std::sync::OnceLock<::std::sync::Arc<$crate::IrExecutable<$default_w>>> =
                ::std::sync::OnceLock::new();
            let executable = $crate::codegen_support::load_cached_schema_executable(
                &EXEC,
                $contract_name,
                $cbor,
            )?;
            Ok($ledger_view { state, executable })
        }

        /// Typed high-level handle over a Moonproof `Client` (simulator or live network).
        #[derive(::std::fmt::Debug, ::std::clone::Clone)]
        pub struct $client {
            handle: $crate::ContractHandle,
        }

        impl $client {
            /// Deploy this contract on a simulator `Client` with custom witnesses.
            pub async fn deploy<W: $crate::Witnesses + 'static>(
                client: &$crate::Client,
                args: $args,
                witnesses: W,
            ) -> $crate::SdkResult<Self> {
                let handle = client
                    .deploy_from_ir(
                        $contract_name,
                        $cbor,
                        $crate::RuntimeValue::from(args),
                        ::std::sync::Arc::new(witnesses),
                    )
                    .await?;
                Ok(Self { handle })
            }

            /// Deploy this contract on a simulator `Client` without witnesses.
            pub async fn deploy_stateless(
                client: &$crate::Client,
                args: $args,
            ) -> $crate::SdkResult<Self> {
                Self::deploy(client, args, $crate::NoWitnesses).await
            }

            /// Attach to a deployed contract address on a live network `Client` with custom witnesses.
            pub fn attach<W: $crate::Witnesses + 'static>(
                client: &$crate::Client,
                address: impl ::std::convert::Into<::std::string::String>,
                witnesses: W,
            ) -> $crate::SdkResult<Self> {
                let handle = client.attach(
                    $contract_name,
                    address,
                    $cbor,
                    ::std::sync::Arc::new(witnesses),
                )?;
                Ok(Self { handle })
            }

            /// Attach to a deployed contract address on a live network `Client` without witnesses.
            pub fn attach_stateless(
                client: &$crate::Client,
                address: impl ::std::convert::Into<::std::string::String>,
            ) -> $crate::SdkResult<Self> {
                Self::attach(client, address, $crate::NoWitnesses)
            }

            /// Wrap an existing low-level `ContractHandle`.
            #[must_use]
            pub fn from_handle(handle: $crate::ContractHandle) -> Self {
                Self { handle }
            }

            /// Access the underlying low-level `ContractHandle`.
            #[must_use]
            pub fn raw(&self) -> &$crate::ContractHandle {
                &self.handle
            }

            /// Lowercase 64-char hex contract address.
            #[must_use]
            pub fn address(&self) -> &str {
                self.handle.address()
            }

            /// Decoded 32-byte contract address.
            pub fn address_bytes(&self) -> $crate::SdkResult<[u8; 32]> {
                self.handle.address_bytes()
            }

            /// Fetch the contract's current on-chain `ContractState`.
            pub async fn state(
                &self,
            ) -> $crate::SdkResult<::std::option::Option<$crate::ContractState<$crate::InMemoryDB>>>
            {
                self.handle.state().await
            }

            /// Fetch and decode the contract's current typed ledger view.
            pub async fn ledger(&self) -> $crate::SdkResult<::std::option::Option<$ledger_view>> {
                self.handle
                    .state()
                    .await?
                    .map(ledger_from_state)
                    .transpose()
            }

            /// Fetch a tagged-serialized snapshot for off-chain/holder proving.
            pub async fn snapshot(&self) -> $crate::SdkResult<$crate::ContractSnapshot> {
                self.handle.snapshot().await
            }
        }
    };
}
