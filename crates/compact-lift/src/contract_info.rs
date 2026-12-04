//! Load `compiler/contract-info.json` — the structured metadata sidecar
//! the stock compactc emits next to `contract/index.js`.
//!
//! It carries the three version strings and the `ledger` table (whose
//! shape is byte-identical to `MoonIr`'s `ledger`), plus witness and
//! exported-circuit signatures. The descriptor table, the full circuit
//! set (helpers included), and circuit/constructor bodies are not here —
//! those are lifted from `index.js`.

use std::borrow::Cow;
use std::path::Path;

use moonproof_runtime_ir::ir::{Argument, LedgerField, TypeDescriptor, Witness};
use serde::Deserialize;

use crate::error::{LiftError, Result};

#[derive(Debug, Deserialize)]
pub struct ContractInfo {
    #[serde(rename = "compiler-version")]
    pub compiler_version: String,
    #[serde(rename = "language-version")]
    pub language_version: String,
    #[serde(rename = "runtime-version")]
    pub runtime_version: String,

    /// Identical wire shape to the IR's `ledger` — deserializes straight
    /// into [`LedgerField`].
    #[serde(default)]
    pub ledger: Vec<LedgerField>,

    #[serde(default)]
    pub witnesses: Vec<CiWitness>,

    #[serde(default)]
    pub circuits: Vec<CiCircuitSig>,

    /// The contract types the program declares, for its cross-contract
    /// calls.
    #[serde(default)]
    pub contracts: Vec<CiContractType>,
}

/// A declared contract type. The IR spells the same entry as a tagged
/// [`TypeDescriptor::Contract`].
#[derive(Debug, Deserialize)]
pub struct CiContractType {
    pub name: String,
    #[serde(default)]
    pub circuits: Vec<moonproof_runtime_ir::ir::ContractCircuitSig>,
}

/// Witness entry. Differs from the IR's [`Witness`] only in the
/// `result type` (space) key versus the IR's `result-type` (hyphen).
#[derive(Debug, Deserialize)]
pub struct CiWitness {
    pub name: String,
    #[serde(default)]
    pub arguments: Vec<Argument>,
    #[serde(rename = "result type")]
    pub result_type: TypeDescriptor,
}

/// Exported-circuit signature. Used to cross-check / supplement the
/// signatures recovered from the `index.js` method walk.
#[derive(Debug, Deserialize)]
pub struct CiCircuitSig {
    pub name: String,
    pub pure: bool,
    pub proof: bool,
    #[serde(default)]
    pub arguments: Vec<Argument>,
    #[serde(rename = "result-type")]
    pub result_type: TypeDescriptor,
}

impl ContractInfo {
    /// Every enum type the contract's ledger, witnesses and circuits
    /// name, once each, in the order they first appear.
    #[must_use]
    pub fn enums(&self) -> Vec<(String, Vec<String>)> {
        fn walk(ty: &TypeDescriptor, out: &mut Vec<(String, Vec<String>)>) {
            match ty {
                TypeDescriptor::Enum { name, elements } => {
                    if !out.iter().any(|(n, _)| n == name) {
                        out.push((name.clone(), elements.clone()));
                    }
                }
                TypeDescriptor::Struct { elements, .. } => {
                    for f in elements {
                        walk(&f.field_type, out);
                    }
                }
                TypeDescriptor::Tuple { types } => {
                    for t in types {
                        walk(t, out);
                    }
                }
                TypeDescriptor::Vector { elt_type, .. } => walk(elt_type, out),
                TypeDescriptor::Alias { of, .. } => walk(of, out),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for field in &self.ledger {
            for ty in field.storage.types() {
                walk(ty, &mut out);
            }
        }
        for w in &self.witnesses {
            for a in &w.arguments {
                walk(&a.arg_type, &mut out);
            }
            walk(&w.result_type, &mut out);
        }
        for c in &self.circuits {
            for a in &c.arguments {
                walk(&a.arg_type, &mut out);
            }
            walk(&c.result_type, &mut out);
        }
        out
    }

    pub fn load(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).map_err(|source| LiftError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_bytes(&bytes, path)
    }

    /// Parse `contract-info.json` bytes directly from memory (used by WASM and tests).
    pub fn from_bytes(bytes: &[u8], path: &Path) -> Result<Self> {
        // Stock compactc writes `Uint` maxvals as bare JSON integers, and
        // a `Uint<128>` maxval (`2^128 − 1`) overflows `u64`. serde_json
        // (no `arbitrary_precision`) would round such a literal through
        // `f64`, losing the exact value before `IntLit` ever sees it — and
        // the nearest `f64` is *not* `2^128 − 1`. Quote every integer
        // literal that overflows `u64` first, routing it through
        // `IntLit`'s exact decimal-string path. The fork's cbor already
        // stores these as strings, so this only reconciles the two emits.
        let text = quote_oversized_integers(bytes);
        serde_json::from_slice(&text).map_err(|e| LiftError::Parse {
            path: path.to_path_buf(),
            message: format!("contract-info.json: {e}"),
        })
    }

    /// Declared contract types in IR shape.
    pub fn contract_types(&self) -> Vec<TypeDescriptor> {
        self.contracts
            .iter()
            .map(|c| TypeDescriptor::Contract {
                name: c.name.clone(),
                circuits: c.circuits.clone(),
            })
            .collect()
    }

    /// Witnesses in IR shape.
    pub fn witnesses(&self) -> Vec<Witness> {
        self.witnesses
            .iter()
            .map(|w| Witness {
                name: w.name.clone(),
                arguments: w.arguments.clone(),
                result_type: w.result_type.clone(),
            })
            .collect()
    }
}

/// Wrap every bare JSON integer literal that overflows `u64` in quotes,
/// leaving strings, floats, and in-range integers untouched. Returns
/// `Cow::Borrowed` with zero allocation when no oversized integer is present.
fn quote_oversized_integers(bytes: &[u8]) -> Cow<'_, [u8]> {
    let mut out: Option<Vec<u8>> = None;
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;
    while i < bytes.len() {
        let c = bytes[i];
        if in_string {
            if let Some(buf) = out.as_mut() {
                buf.push(c);
            }
            if escaped {
                escaped = false;
            } else if c == b'\\' {
                escaped = true;
            } else if c == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if c == b'"' {
            in_string = true;
            if let Some(buf) = out.as_mut() {
                buf.push(c);
            }
            i += 1;
            continue;
        }
        let num_start =
            c.is_ascii_digit() || (c == b'-' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit));
        if !num_start {
            if let Some(buf) = out.as_mut() {
                buf.push(c);
            }
            i += 1;
            continue;
        }
        // Scan the whole numeric token.
        let start = i;
        if c == b'-' {
            i += 1;
        }
        let mut integer = true;
        while i < bytes.len() {
            match bytes[i] {
                b'0'..=b'9' => i += 1,
                b'.' | b'e' | b'E' | b'+' | b'-' => {
                    integer = false;
                    i += 1;
                }
                _ => break,
            }
        }
        let token = &bytes[start..i];
        // Any integer with ≤18 digits fits in `i64`/`u64` without parsing.
        let needs_quoting = integer
            && token.len() >= 19
            && !std::str::from_utf8(token)
                .is_ok_and(|t| t.parse::<i64>().is_ok() || t.parse::<u64>().is_ok());
        if needs_quoting {
            let buf = out.get_or_insert_with(|| {
                let mut v = Vec::with_capacity(bytes.len() + 16);
                v.extend_from_slice(&bytes[..start]);
                v
            });
            buf.push(b'"');
            buf.extend_from_slice(token);
            buf.push(b'"');
        } else if let Some(buf) = out.as_mut() {
            buf.extend_from_slice(token);
        }
    }
    match out {
        Some(buf) => Cow::Owned(buf),
        None => Cow::Borrowed(bytes),
    }
}
