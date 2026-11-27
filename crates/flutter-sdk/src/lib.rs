#![recursion_limit = "256"]

//! Reusable Flutter / Dart SDK for Moonproof.
//!
//! Exposes the unified Moonproof SDK surface (`Chain`, `Contract`,
//! `Artifact`, `Receipt`, `Account`, `Prover`, `IndexerClient`,
//! `Keystore`, and `Wallet`) over `flutter_rust_bridge` so any Flutter
//! or Dart application — including the Moonproof reference wallet —
//! shares one canonical, strongly-typed Rust implementation.

pub mod api;

#[allow(unsafe_code, clippy::all, clippy::pedantic)]
mod frb_generated;
