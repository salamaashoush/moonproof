//! In-browser 9-language typed SDK codegen powered by `moonproof-codegen`.

use moonproof_codegen::Lang;
use moonproof_codegen_core::ContentAddressedManifest;
use moonproof_codegen_core::load::typed_contract_ir;
use serde::{Deserialize, Serialize};

/// Generated binding source for one target language.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedBinding {
    pub language: String,
    pub filename: String,
    pub monaco_language: String,
    pub source: String,
}

/// Supported target languages in display order.
pub const SUPPORTED_LANGUAGES: &[(&str, &str)] = &[
    ("typescript", "TypeScript"),
    ("rust", "Rust"),
    ("python", "Python"),
    ("go", "Go"),
    ("kotlin", "Kotlin"),
    ("swift", "Swift"),
    ("csharp", "C#"),
    ("ruby", "Ruby"),
    ("dart", "Dart / Flutter"),
];

/// Emit typed SDK source code for `lang_id` directly from `runtime-ir.cbor` bytes.
pub fn emit_binding(
    contract_name: &str,
    cbor: &[u8],
    lang_id: &str,
) -> Result<GeneratedBinding, String> {
    let (lang, ext, monaco_lang) = match lang_id.to_ascii_lowercase().as_str() {
        "ts" | "typescript" => (Lang::Ts, "ts", "typescript"),
        "rs" | "rust" => (Lang::Rust, "rs", "rust"),
        "py" | "python" => (Lang::Python, "py", "python"),
        "go" | "golang" => (Lang::Go, "go", "go"),
        "kt" | "kotlin" => (Lang::Kotlin, "kt", "kotlin"),
        "swift" => (Lang::Swift, "swift", "swift"),
        "cs" | "csharp" | "c#" => (Lang::Csharp, "cs", "csharp"),
        "rb" | "ruby" => (Lang::Ruby, "rb", "ruby"),
        "dart" | "flutter" => (Lang::Dart, "dart", "dart"),
        other => {
            return Err(format!(
                "unsupported codegen language `{other}`; expected one of typescript, rust, python, go, kotlin, swift, csharp, ruby, dart"
            ));
        }
    };

    let runtime_ir = moonproof_runtime_ir::from_cbor_slice(cbor)
        .map_err(|e| format!("decode runtime IR for `{contract_name}`: {e}"))?;
    let typed = typed_contract_ir(
        contract_name,
        runtime_ir,
        ContentAddressedManifest::default(),
    )
    .map_err(|e| format!("load typed IR for `{contract_name}`: {e}"))?;
    let emitted = moonproof_codegen::emit(&typed, lang)
        .map_err(|e| format!("emit {lang_id} binding for `{contract_name}`: {e}"))?;

    let filename = format!("{contract_name}.{ext}");
    Ok(GeneratedBinding {
        language: lang_id.to_owned(),
        filename,
        monaco_language: monaco_lang.to_owned(),
        source: emitted.source,
    })
}
