//! Shared IR-to-source walker. Drives a [`HostLang`] impl to emit a
//! complete per-contract source file.
//!
//! Mirrors the shape of `crates/runtime/src/walker/` — one module
//! does the IR traversal, languages bridge through a trait.

use base64::Engine as _;
use moonproof_codegen_core::TypedContractIR;
use moonproof_runtime_ir::ir::LedgerField;

use super::{parse_inner_descriptor, parse_storage_kind, HostLang, RenderError};
use crate::EmittedContract;

/// Emit a complete `<contract>.<ext>` source by stitching the
/// host-language hooks together.
pub fn emit<L: HostLang>(typed: &TypedContractIR, lang: &L) -> Result<EmittedContract, RenderError> {
    let name = &typed.contract_name;
    let ir = typed.runtime_ir.as_ref();

    let mut cbor_buf = Vec::with_capacity(2048);
    ciborium::ser::into_writer(&ir, &mut cbor_buf).map_err(|e| {
        RenderError::new(static_lang_name(lang), format!("CBOR serialize: {e}"))
    })?;
    let cbor_b64 = base64::engine::general_purpose::STANDARD.encode(&cbor_buf);

    let provable_names: Vec<&str> = ir
        .circuits
        .iter()
        .filter(|c| lang.include_circuit(c))
        .map(|c| c.name.as_str())
        .collect();
    let verifier_keys: Vec<(String, String)> = typed
        .manifest
        .verifier_keys
        .iter()
        .map(|(k, v)| (k.clone(), v.sha256.clone()))
        .collect();

    let mut out = String::with_capacity(8192);
    out.push_str(&lang.header(name, ir));
    out.push('\n');
    out.push_str(&lang.imports());
    out.push('\n');
    out.push_str(&lang.constants(name, &provable_names, &verifier_keys, &cbor_b64));
    out.push('\n');
    out.push_str(&lang.nominal_types(ir));
    out.push('\n');
    out.push_str(&lang.args_record(name, ir));
    out.push('\n');
    out.push_str(&lang.context_records());
    out.push('\n');
    out.push_str(&lang.ledger_section(ir)?);
    out.push('\n');
    out.push_str(&lang.contract_class(name, ir));
    out.push('\n');
    out.push_str(&lang.circuits_class(ir));
    out.push('\n');
    out.push_str(&lang.trailers());

    Ok(EmittedContract {
        source: out,
        source_filename: lang.source_filename(name),
        runtime_ir_cbor: Vec::new(),
        runtime_ir_filename: format!("{name}.runtime-ir.cbor"),
    })
}

/// Per-field reader call for a single `LedgerField`. Returns the
/// language-specific snippet (e.g. `handle.read_counter_field(0)`) by
/// dispatching on the storage discriminant.
pub fn ledger_field_reader<L: HostLang>(
    lang: &L,
    idx: usize,
    f: &LedgerField,
) -> Result<String, RenderError> {
    let lang_name = static_lang_name(lang);
    let storage = parse_storage_kind(&f.storage);
    Ok(match storage.as_str() {
        "Counter" => lang.read_counter(idx),
        "Cell" => {
            let inner = parse_inner_descriptor(&f.storage, "type", &f.name, lang_name)?;
            let json = super::descriptor_json(&inner, lang_name)?;
            lang.read_cell(idx, &json)
        }
        "Map" => {
            let key_d = parse_inner_descriptor(&f.storage, "key", &f.name, lang_name)?;
            let val_d = parse_inner_descriptor(&f.storage, "value", &f.name, lang_name)?;
            let key_json = super::descriptor_json(&key_d, lang_name)?;
            let val_json = super::descriptor_json(&val_d, lang_name)?;
            lang.read_map(idx, &key_json, &val_json)
        }
        "Set" => {
            let inner = parse_inner_descriptor(&f.storage, "type", &f.name, lang_name)?;
            let json = super::descriptor_json(&inner, lang_name)?;
            lang.read_set(idx, &json)
        }
        "List" => {
            let inner = parse_inner_descriptor(&f.storage, "type", &f.name, lang_name)?;
            let json = super::descriptor_json(&inner, lang_name)?;
            lang.read_list(idx, &json)
        }
        "MerkleTree" => lang.read_merkle(idx),
        "HistoricMerkleTree" => lang.read_historic_merkle(idx),
        other => {
            return Err(RenderError::new(
                lang_name,
                format!(
                    "ledger field `{}` has unsupported storage shape `{other}`",
                    f.name
                ),
            ));
        }
    })
}

/// Type expression for a ledger field's surface type (e.g. `int` for
/// Counter, the cell descriptor's type for Cell, etc.).
pub fn ledger_field_type<L: HostLang>(
    lang: &L,
    f: &LedgerField,
) -> Result<String, RenderError> {
    let lang_name = static_lang_name(lang);
    let storage = parse_storage_kind(&f.storage);
    Ok(match storage.as_str() {
        "Counter" => lang.ledger_counter_type().to_owned(),
        "Cell" => {
            let inner = parse_inner_descriptor(&f.storage, "type", &f.name, lang_name)?;
            lang.descriptor(&inner)
        }
        // Map / Set / List / MerkleTree fall back to the language's
        // descriptor mapping for the equivalent generic shape — each
        // HostLang impl maps these to its idiomatic container type
        // (e.g. List<Any> in Kotlin, [Any] in Swift).
        "Map" | "Set" | "List" | "MerkleTree" | "HistoricMerkleTree" => {
            // Coarse — concrete container types live in
            // `HostLang::ledger_section` if the lang wants them. The
            // walker only needs the field to TYPE-CHECK in the
            // emitted Ledger record.
            "Any".to_owned()
        }
        other => {
            return Err(RenderError::new(
                lang_name,
                format!(
                    "ledger field `{}` has unsupported storage shape `{other}`",
                    f.name
                ),
            ));
        }
    })
}

fn static_lang_name<L: HostLang>(lang: &L) -> &'static str {
    // Use the file extension as a stable lang id for error messages.
    lang.ext()
}
