//! In-process Go emitter — turns a [`TypedContractIR`] into a single
//! `<name>.go` source file. Targets the `NordSecurity` uniffi-bindgen-go
//! output of `moonproof-ffi`.

use std::fmt::Write as _;

use moonproof_codegen_core::{
    to_pascal, value_conv, BindingModel, CircuitModel, PayloadShape, TypedContractIR, ValueConv,
};
use moonproof_runtime_ir::ir::{Argument, Storage, TypeDescriptor};

use crate::{snake_case, EmittedContract, RenderError};

const LANG: &str = "go";

/// Module path of the published moonproof-ffi Go binding.
const FFI_MODULE: &str = "github.com/salamaashoush/moonproof-go";

/// Exported Go identifier: `PascalCase`, prefixing leading digits with `N`
/// so Go exports them (e.g. `1foo` → `N1foo`, not unexported `_1foo`).
pub(crate) fn go_ident(raw: &str) -> String {
    let base = to_pascal(raw);
    if let Some(rest) = base.strip_prefix('_') {
        if rest.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            return format!("N{rest}");
        }
    }
    base
}

fn go_package(raw: &str) -> String {
    const GO_KEYWORDS: &[&str] = &[
        "break",
        "case",
        "chan",
        "const",
        "continue",
        "default",
        "defer",
        "else",
        "fallthrough",
        "for",
        "func",
        "go",
        "goto",
        "if",
        "import",
        "interface",
        "map",
        "package",
        "range",
        "return",
        "select",
        "struct",
        "switch",
        "type",
        "var",
    ];
    let mut seg = snake_case(raw);
    if seg.is_empty() || seg == "_" {
        return "contract".to_owned();
    }
    if seg.as_bytes()[0].is_ascii_digit() {
        seg.insert(0, 'p');
    }
    if GO_KEYWORDS.contains(&seg.as_str()) {
        seg.push('_');
    }
    seg
}

fn go_str(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('"');
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Go expression lowering `expr` (a host-typed value) into a
/// `runtimeffi.RuntimeValue`. See [`moonproof_codegen_core::convert`].
fn conv_go(conv: &ValueConv, expr: &str) -> Result<String, RenderError> {
    Ok(match conv {
        ValueConv::Identity => expr.to_owned(),
        ValueConv::Bool => format!("runtimeffi.RuntimeValueBool{{Value: {expr}}}"),
        // `%d` renders both rungs of the uint ladder — `uint64` and
        // `*big.Int` — in decimal, which is what RuntimeValue::Int
        // carries over the FFI.
        ValueConv::Int => {
            format!("runtimeffi.RuntimeValueInt{{Value: fmt.Sprintf(\"%d\", {expr})}}")
        }
        ValueConv::Field | ValueConv::Bytes => {
            format!("runtimeffi.RuntimeValueBytes{{Value: {expr}}}")
        }
        ValueConv::Str => format!("runtimeffi.RuntimeValueStr{{Value: {expr}}}"),
        ValueConv::Struct { .. } => format!("{expr}.ToRuntimeValue()"),
        // A Go enum is a defined string type, so the variant name is
        // the value itself — which is what `encode_enum` looks up.
        ValueConv::EnumName { .. } => {
            format!("runtimeffi.RuntimeValueStr{{Value: string({expr})}}")
        }
        ValueConv::Vector(inner) => format!(
            "func() runtimeffi.RuntimeValue {{ \
             __items := make([]runtimeffi.RuntimeValue, 0, len({expr})); \
             for _, __e := range {expr} {{ __items = append(__items, {}) }}; \
             return runtimeffi.RuntimeValueArray{{Items: __items}} }}()",
            conv_go(inner, "__e")?
        ),
        // `descriptor_go` renders every tuple as `interface{}`, which
        // has no member accessors — there is nothing correct to emit.
        ValueConv::Tuple(_) => {
            return Err(RenderError::new(
                LANG,
                "tuple arguments have no Go host representation \
                 (`descriptor_go` renders them as `interface{}`)"
                    .to_owned(),
            ))
        }
        ValueConv::JubjubPoint | ValueConv::Curve25519Point => format!(
            "runtimeffi.RuntimeValueObject{{Entries: []runtimeffi.RuntimeValueEntry{{\
             {{Key: \"x\", Value: runtimeffi.RuntimeValueBytes{{Value: {expr}.X}}}}, \
             {{Key: \"y\", Value: runtimeffi.RuntimeValueBytes{{Value: {expr}.Y}}}}}}}}"
        ),
        ValueConv::Secp256k1Point | ValueConv::Secp256r1Point => format!(
            "runtimeffi.RuntimeValueObject{{Entries: []runtimeffi.RuntimeValueEntry{{\
             {{Key: \"x\", Value: runtimeffi.RuntimeValueBytes{{Value: {expr}.X}}}}, \
             {{Key: \"y\", Value: runtimeffi.RuntimeValueBytes{{Value: {expr}.Y}}}}, \
             {{Key: \"identity\", Value: runtimeffi.RuntimeValueBool{{Value: {expr}.Identity}}}}}}}}"
        ),
        ValueConv::ContractAddress => format!(
            "runtimeffi.RuntimeValueObject{{Entries: []runtimeffi.RuntimeValueEntry{{\
             {{Key: \"bytes\", Value: runtimeffi.RuntimeValueBytes{{Value: {expr}}}}}}}}}"
        ),
    })
}

fn arg_conv_go(a: &Argument, expr: &str) -> Result<String, RenderError> {
    let conv = value_conv(&a.arg_type).map_err(|e| RenderError::new(LANG, e.to_string()))?;
    conv_go(&conv, expr)
}

/// The single `RuntimeValue` an argument list lowers into.
fn payload_go(
    payload: &PayloadShape<'_>,
    arguments: &[Argument],
    prefix: &str,
) -> Result<String, RenderError> {
    // Go exports by capitalisation, so both constructor-arg fields and
    // circuit parameters carry the pascal-cased spelling.
    let arg_expr = |n: &str| -> String {
        if prefix.is_empty() {
            go_ident(n)
        } else {
            format!("{prefix}.{}", go_ident(n))
        }
    };
    Ok(match payload {
        PayloadShape::Null => "runtimeffi.RuntimeValueNull{}".to_owned(),
        PayloadShape::Single(n) => arg_conv_go(argument_named(arguments, n)?, &arg_expr(n))?,
        PayloadShape::Array(names) => {
            let mut items = Vec::with_capacity(names.len());
            for n in names {
                items.push(arg_conv_go(argument_named(arguments, n)?, &arg_expr(n))?);
            }
            format!(
                "runtimeffi.RuntimeValueArray{{Items: []runtimeffi.RuntimeValue{{ {} }}}}",
                items.join(", ")
            )
        }
    })
}

fn argument_named<'a>(arguments: &'a [Argument], name: &str) -> Result<&'a Argument, RenderError> {
    arguments.iter().find(|a| a.name == name).ok_or_else(|| {
        RenderError::new(
            LANG,
            format!("payload names argument `{name}`, which the circuit does not declare"),
        )
    })
}

pub fn emit(typed: &TypedContractIR) -> crate::Result<EmittedContract> {
    let name = &typed.contract_name;
    let cap = go_ident(name);
    // Go package = directory name. Per-contract subdir matches the
    // canonical `managed/<name>/contract/` layout: file lands at
    // `managed/<name>/contract/<name>.go` with `package <name>`.
    let pkg = go_package(name);
    let model = BindingModel::build(typed).map_err(|e| RenderError::new(LANG, e.to_string()))?;

    let mut s = String::new();

    write_preamble(&mut s, &model, &pkg)?;
    write_metadata(&mut s, &model, name)?;

    let mut decls = String::new();
    for desc in &model.nominals {
        render_nominal(desc, &mut decls);
    }
    if !decls.is_empty() {
        s.push_str(&decls);
        s.push('\n');
    }

    write_args_struct(&mut s, &model, &cap)?;
    write_ledger_struct(&mut s, &model, &cap)?;
    write_contract_struct(&mut s, &model, &cap)?;

    for c in &model.circuits {
        emit_circuit_dispatcher(&mut s, c, &cap)?;
    }
    writeln!(s).map_err(render_err)?;
    write_handle_struct(&mut s, &model, &cap)?;

    // Go refuses unused imports — keep only what the generated body
    // actually references (`fmt` / `math/big` / `strconv` vary with
    // the contract's ledger + type shapes).
    let s = prune_go_imports(&s);

    Ok(EmittedContract {
        source: s,
        source_filename: format!("{name}.go"),
        runtime_ir_cbor: Vec::new(),
        runtime_ir_filename: format!("{name}.runtime-ir.cbor"),
    })
}

fn write_preamble(s: &mut String, model: &BindingModel<'_>, pkg: &str) -> Result<(), RenderError> {
    writeln!(
        s,
        "// AUTO-GENERATED by moonproof-codegen v{ver} from compactc {cv}\n\
         // language: {lv}, runtime: {rv}, schema: v{sv}\n\
         // Do not edit by hand. Re-run `moonproof codegen --lang go`.",
        ver = env!("CARGO_PKG_VERSION"),
        cv = model.meta.compiler_version,
        lv = model.meta.language_version,
        rv = model.meta.runtime_version,
        sv = model.meta.schema_version,
    )
    .map_err(render_err)?;

    writeln!(
        s,
        "package {pkg}\n\n\
         import (\n    \
             \"encoding/base64\"\n    \
             \"fmt\"\n    \
             \"math/big\"\n    \
             runtimeffi \"{FFI_MODULE}\"\n\
         )\n"
    )
    .map_err(render_err)
}

fn write_metadata(s: &mut String, model: &BindingModel<'_>, name: &str) -> Result<(), RenderError> {
    let cbor_b64 = &model.meta.cbor_base64;
    let name_lit = go_str(name);
    let provable_list = model
        .meta
        .provable_circuits
        .iter()
        .map(|c| go_str(c))
        .collect::<Vec<_>>()
        .join(", ");

    writeln!(
        s,
        "const ContractName = {name_lit}\n\nvar ProvableCircuits = []string{{ {provable_list} }}"
    )
    .map_err(render_err)?;

    writeln!(s, "\nvar VerifierKeyDigests = map[string]string{{").map_err(render_err)?;
    for (k, v) in &model.meta.verifier_key_digests {
        writeln!(s, "    {}: {},", go_str(k), go_str(v)).map_err(render_err)?;
    }
    writeln!(s, "}}\n").map_err(render_err)?;

    writeln!(
        s,
        "// runtime-ir.cbor bytes, base64-encoded.\nconst RuntimeIrCborBase64 = \"{cbor_b64}\"\n"
    )
    .map_err(render_err)
}

fn write_args_struct(
    s: &mut String,
    model: &BindingModel<'_>,
    cap: &str,
) -> Result<(), RenderError> {
    writeln!(s, "type {cap}Args struct {{").map_err(render_err)?;
    for a in model.constructor.arguments {
        writeln!(
            s,
            "    {} {}",
            go_ident(&a.name),
            descriptor_go(&a.arg_type)
        )
        .map_err(render_err)?;
    }
    writeln!(s, "}}\n").map_err(render_err)
}

fn write_ledger_struct(
    s: &mut String,
    model: &BindingModel<'_>,
    cap: &str,
) -> Result<(), RenderError> {
    writeln!(s, "type {cap}Ledger struct {{").map_err(render_err)?;
    for (_, f) in model.exported_ledger() {
        let ty = ledger_field_go(&f.storage);
        writeln!(s, "    {} {}", go_ident(&f.name), ty).map_err(render_err)?;
    }
    writeln!(s, "}}\n").map_err(render_err)
}

fn write_contract_struct(
    s: &mut String,
    model: &BindingModel<'_>,
    cap: &str,
) -> Result<(), RenderError> {
    let ctor_args_decl = if model.constructor.arguments.is_empty() {
        String::new()
    } else {
        format!(", args {cap}Args")
    };
    let ctor_args_payload = payload_go(
        &model.constructor.payload,
        model.constructor.arguments,
        "args",
    )?;

    let exported_ledger = model.exported_ledger();
    let ledger_body = build_go_ledger_body(&exported_ledger, cap)?;

    // Type names use PascalCase contract name so multiple Go packages
    // (one per contract) don't collide under common patterns where
    // they're imported with dot-aliases. Package name (per-contract)
    // also disambiguates by directory.
    writeln!(
        s,
        "type {cap} struct {{\n    \
             WitnessesCallback   runtimeffi.Witnesses\n    \
             RuntimeIrCborBytes  []byte\n    \
             executable          *runtimeffi.IrExecutable\n    \
             ledgerSchemas       *runtimeffi.LedgerSchemasHandle\n    \
             Circuits            *{cap}Circuits\n\
         }}\n\n\
         func New{cap}(witnesses runtimeffi.Witnesses) (*{cap}, error) {{\n    \
             bytes, err := base64.StdEncoding.DecodeString(RuntimeIrCborBase64)\n    \
             if err != nil {{ return nil, err }}\n    \
             exec, err := runtimeffi.IrExecutableFromCborSlice(bytes, witnesses)\n    \
             if err != nil {{ return nil, err }}\n    \
             schemas := exec.LedgerSchemas()\n    \
             return &{cap}{{\n        \
                 WitnessesCallback:  witnesses,\n        \
                 RuntimeIrCborBytes: bytes,\n        \
                 executable:         exec,\n        \
                 ledgerSchemas:      schemas,\n        \
                 Circuits:           &{cap}Circuits{{ executable: exec }},\n    \
             }}, nil\n\
         }}\n\n\
         func (c *{cap}) InitialState(ctx runtimeffi.ConstructorContext{ctor_args_decl}) (runtimeffi.ConstructorResult, error) {{\n    \
             return runtimeffi.RunInitialize(c.executable, ctx, {ctor_args_payload})\n\
         }}\n\n\
         func (c *{cap}) Ledger(state []byte) ({cap}Ledger, error) {{\n    \
             handle, err := runtimeffi.ContractStateHandleFromBytesWithSchemas(state, c.ledgerSchemas)\n    \
             if err != nil {{ return {cap}Ledger{{}}, err }}\n    \
             _ = handle\n{ledger_body}\
         }}\n\n\
         type {cap}Circuits struct {{\n    \
             executable *runtimeffi.IrExecutable\n\
         }}\n"
    )
    .map_err(render_err)
}

fn prune_go_imports(source: &str) -> String {
    let mut keep = Vec::new();
    let body_after_imports = source.split_once(")\n").map_or(source, |(_, rest)| rest);
    if body_after_imports.contains("base64.") {
        keep.push("    \"encoding/base64\"\n");
    }
    if body_after_imports.contains("fmt.") {
        keep.push("    \"fmt\"\n");
    }
    if body_after_imports.contains("big.") {
        keep.push("    \"math/big\"\n");
    }
    if body_after_imports.contains("strconv.") {
        keep.push("    \"strconv\"\n");
    }
    let old_block = format!(
        "import (\n    \"encoding/base64\"\n    \"fmt\"\n    \"math/big\"\n    runtimeffi \"{FFI_MODULE}\"\n)\n"
    );
    let new_block = format!(
        "import (\n{}    runtimeffi \"{FFI_MODULE}\"\n)\n",
        keep.concat()
    );
    source.replace(&old_block, &new_block)
}

fn render_err(e: std::fmt::Error) -> RenderError {
    RenderError::new(LANG, e.to_string())
}

fn write_handle_struct(
    s: &mut String,
    model: &BindingModel<'_>,
    cap: &str,
) -> Result<(), RenderError> {
    writeln!(
        s,
        "// {cap}Handle is a typed handle to a deployed or joined {cap} contract on a Chain.\n\
         type {cap}Handle struct {{\n    \
             Contract *runtimeffi.Contract\n\
         }}\n\n\
         // Deploy deploys {cap} on chain and returns a typed handle.\n\
         func Deploy(chain *runtimeffi.Chain, opts ...runtimeffi.DeployOption) (*{cap}Handle, error) {{\n    \
             c, err := chain.DeployContract(ContractName, opts...)\n    \
             if err != nil {{ return nil, err }}\n    \
             return &{cap}Handle{{Contract: c}}, nil\n\
         }}\n\n\
         // Join attaches to an already-deployed {cap} instance on chain.\n\
         func Join(chain *runtimeffi.Chain, address string) (*{cap}Handle, error) {{\n    \
             c, err := chain.JoinSync(ContractName, address)\n    \
             if err != nil {{ return nil, err }}\n    \
             return &{cap}Handle{{Contract: c}}, nil\n\
         }}\n\n\
         func (h *{cap}Handle) Address() string {{ return h.Contract.Address() }}\n\
         func (h *{cap}Handle) Name() string    {{ return h.Contract.Name() }}\n\n\
         func (h *{cap}Handle) AsAccount(name string) (*{cap}Handle, error) {{\n    \
             c, err := h.Contract.AsAccount(name)\n    \
             if err != nil {{ return nil, err }}\n    \
             return &{cap}Handle{{Contract: c}}, nil\n\
         }}\n\n\
         func (h *{cap}Handle) State() (runtimeffi.RuntimeValue, error) {{\n    \
             return h.Contract.StateSync()\n\
         }}\n"
    )
    .map_err(render_err)?;

    for c in &model.circuits {
        let n_pas = go_ident(c.name);
        let raw_lit = go_str(c.name);
        let args_decl: String = c
            .arguments
            .iter()
            .map(|a| format!("{} {}", go_ident(&a.name), descriptor_go(&a.arg_type)))
            .collect::<Vec<_>>()
            .join(", ");
        let mut rv_items = Vec::with_capacity(c.arguments.len());
        for a in c.arguments {
            rv_items.push(arg_conv_go(a, &go_ident(&a.name))?);
        }
        let rv_slice = if rv_items.is_empty() {
            "[]runtimeffi.RuntimeValue{}".to_owned()
        } else {
            format!("[]runtimeffi.RuntimeValue{{{}}}", rv_items.join(", "))
        };
        writeln!(
            s,
            "func (h *{cap}Handle) {n_pas}({args_decl}) (runtimeffi.RuntimeValue, error) {{\n    \
                 return h.Contract.CallSync({raw_lit}, {rv_slice})\n\
             }}\n\n\
             func (h *{cap}Handle) {n_pas}Tx({args_decl}) (*runtimeffi.Receipt, error) {{\n    \
                 return h.Contract.TxSync({raw_lit}, {rv_slice})\n\
             }}\n\n\
             func (h *{cap}Handle) Prove{n_pas}({args_decl}) ([]byte, error) {{\n    \
                 return h.Contract.ProveSync({raw_lit}, {rv_slice})\n\
             }}\n",
        )
        .map_err(render_err)?;
    }

    write_handle_ledger_methods(s, model, cap)
}

fn write_handle_ledger_methods(
    s: &mut String,
    model: &BindingModel<'_>,
    cap: &str,
) -> Result<(), RenderError> {
    for (_, f) in model.exported_ledger() {
        let f_pas = go_ident(&f.name);
        let raw_lit = go_str(&f.name);
        match &f.storage {
            Storage::Counter => {
                writeln!(
                    s,
                    "func (h *{cap}Handle) Read{f_pas}() (uint64, error) {{\n    \
                         v, err := h.Contract.ReadSync({raw_lit})\n    \
                         if err != nil {{ return 0, err }}\n    \
                         return runtimeffi.AsUint64(v)\n\
                     }}\n",
                )
                .map_err(render_err)?;
            }
            Storage::MerkleTree { .. } | Storage::HistoricMerkleTree { .. } => {
                writeln!(
                    s,
                    "func (h *{cap}Handle) Read{f_pas}() (runtimeffi.RuntimeValue, error) {{\n    \
                         return h.Contract.ReadSync({raw_lit})\n\
                     }}\n\n\
                     func (h *{cap}Handle) {f_pas}MerklePath(leaf []byte, index *uint64) (*runtimeffi.RuntimeValue, error) {{\n    \
                         return h.Contract.MerklePathSync({raw_lit}, runtimeffi.RuntimeValueBytes{{Value: leaf}}, index)\n\
                     }}\n",
                )
                .map_err(render_err)?;
            }
            _ => {
                writeln!(
                    s,
                    "func (h *{cap}Handle) Read{f_pas}() (runtimeffi.RuntimeValue, error) {{\n    \
                         return h.Contract.ReadSync({raw_lit})\n\
                     }}\n",
                )
                .map_err(render_err)?;
            }
        }
    }
    Ok(())
}

fn ledger_field_go(storage: &Storage) -> String {
    // Map ledger field types to the runtime-ffi typed records exposed
    // through the NordSecurity uniffi-bindgen-go output. Cell / Set /
    // List values come back as `runtimeffi.RuntimeValue`; the inner
    // descriptor tells the user which variant to expect.
    match storage {
        // Counter is u64 in the runtime; uint64 is the exact-width
        // spelling (matches ULong / UInt64 / ulong in the other hosts).
        Storage::Counter => "uint64".into(),
        Storage::Cell { .. } => "runtimeffi.RuntimeValue".into(),
        Storage::Map { .. } => "[]runtimeffi.MapEntry".into(),
        Storage::Set { .. } | Storage::List { .. } => "[]runtimeffi.RuntimeValue".into(),
        Storage::MerkleTree { .. } => "runtimeffi.MerkleTreeSnapshot".into(),
        Storage::HistoricMerkleTree { .. } => "runtimeffi.HistoricMerkleTreeSnapshot".into(),
    }
}

fn build_go_ledger_body(
    ledger: &[(usize, &moonproof_runtime_ir::ir::LedgerField)],
    cap: &str,
) -> Result<String, RenderError> {
    let mut body = String::new();
    if ledger.is_empty() {
        writeln!(body, "    return {cap}Ledger{{}}, nil").map_err(render_err)?;
        return Ok(body);
    }
    writeln!(body, "    out := {cap}Ledger{{}}").map_err(render_err)?;
    writeln!(body, "    var raw string").map_err(render_err)?;
    writeln!(body, "    var rawErr error").map_err(render_err)?;
    writeln!(body, "    _ = raw").map_err(render_err)?;
    writeln!(body, "    _ = rawErr").map_err(render_err)?;
    for &(idx, f) in ledger {
        let n_pas = go_ident(&f.name);
        let line = match &f.storage {
            // Counter is u64 on the Rust side; the FFI marshals it
            // as a decimal string. Parse into the exact-width uint64.
            Storage::Counter => format!(
                "    raw, rawErr = handle.ReadCounterField(uint32({idx}))\n    if rawErr != nil {{ return {cap}Ledger{{}}, rawErr }}\n    out.{n_pas}, rawErr = strconv.ParseUint(raw, 10, 64)\n    if rawErr != nil {{ return {cap}Ledger{{}}, rawErr }}"
            ),
            Storage::Cell { .. } => format!(
                "    out.{n_pas}, rawErr = handle.ReadCellField(uint32({idx}))\n    if rawErr != nil {{ return {cap}Ledger{{}}, rawErr }}"
            ),
            Storage::Map { .. } => format!(
                "    out.{n_pas}, rawErr = handle.ReadMapField(uint32({idx}))\n    if rawErr != nil {{ return {cap}Ledger{{}}, rawErr }}"
            ),
            Storage::Set { .. } => format!(
                "    out.{n_pas}, rawErr = handle.ReadSetField(uint32({idx}))\n    if rawErr != nil {{ return {cap}Ledger{{}}, rawErr }}"
            ),
            Storage::List { .. } => format!(
                "    out.{n_pas}, rawErr = handle.ReadListField(uint32({idx}))\n    if rawErr != nil {{ return {cap}Ledger{{}}, rawErr }}"
            ),
            Storage::MerkleTree { .. } => {
                format!(
                    "    out.{n_pas}, rawErr = handle.ReadMerkleTreeField(uint32({idx}))\n    if rawErr != nil {{ return {cap}Ledger{{}}, rawErr }}"
                )
            }
            Storage::HistoricMerkleTree { .. } => format!(
                "    out.{n_pas}, rawErr = handle.ReadHistoricMerkleTreeField(uint32({idx}))\n    if rawErr != nil {{ return {cap}Ledger{{}}, rawErr }}"
            ),
        };
        writeln!(body, "{line}").map_err(render_err)?;
    }
    writeln!(body, "    return out, nil").map_err(render_err)?;
    Ok(body)
}

fn emit_circuit_dispatcher(
    s: &mut String,
    c: &CircuitModel<'_>,
    cap: &str,
) -> Result<(), RenderError> {
    let n_pas = go_ident(c.name);
    let raw_lit = go_str(c.name);
    let args_decl = if c.arguments.is_empty() {
        String::new()
    } else {
        let parts: Vec<String> = c
            .arguments
            .iter()
            .map(|a| format!("{} {}", go_ident(&a.name), descriptor_go(&a.arg_type)))
            .collect();
        format!(", {}", parts.join(", "))
    };
    let args_payload = payload_go(&c.payload, c.arguments, "")?;
    writeln!(
        s,
        "func (cs *{cap}Circuits) {n_pas}(ctx runtimeffi.CircuitContext{args_decl}) (runtimeffi.CircuitResults, error) {{\n    \
             return runtimeffi.RunCircuit(cs.executable, {raw_lit}, ctx, {args_payload})\n\
         }}",
    )
    .map_err(render_err)?;
    Ok(())
}

pub(crate) fn descriptor_go(d: &TypeDescriptor) -> String {
    let leaves = moonproof_codegen_core::host_leaves("go");
    match d {
        TypeDescriptor::Boolean => leaves.boolean.clone(),
        // JubjubScalar and the secp field elements share Field's
        // 32-byte scalar surface; only range (and, for secp, atom
        // layout) differ, neither of which is visible in the host type.
        TypeDescriptor::Field
        | TypeDescriptor::JubjubScalar
        | TypeDescriptor::Secp256k1Base
        | TypeDescriptor::Secp256k1Scalar
        | TypeDescriptor::Secp256r1Base
        | TypeDescriptor::Secp256r1Scalar
        | TypeDescriptor::Curve25519Base
        | TypeDescriptor::Curve25519Scalar => leaves.field.clone(),
        // Curve points are records of the runtime binding package, so
        // they are qualified like every other type from it.
        TypeDescriptor::JubjubPoint => "runtimeffi.JubjubPoint".to_owned(),
        TypeDescriptor::Secp256k1Point => "runtimeffi.Secp256k1Point".to_owned(),
        TypeDescriptor::Secp256r1Point => "runtimeffi.Secp256r1Point".to_owned(),
        TypeDescriptor::Curve25519Point => "runtimeffi.Curve25519Point".to_owned(),
        TypeDescriptor::Uint { maxval, .. } => leaves.uint_for(maxval).to_owned(),
        TypeDescriptor::Bytes { .. } => leaves.bytes.clone(),
        TypeDescriptor::Opaque { ts_type } => match ts_type.as_str() {
            "string" => leaves.opaque_string.clone(),
            "Uint8Array" => leaves.opaque_bytes.clone(),
            other => other.to_string(),
        },
        TypeDescriptor::Vector { elt_type, .. } => format!("[]{}", descriptor_go(elt_type)),
        TypeDescriptor::Tuple { .. } => "interface{}".into(),
        TypeDescriptor::Struct { name, .. }
        | TypeDescriptor::Enum { name, .. }
        | TypeDescriptor::Alias { name, .. } => go_ident(name),
        TypeDescriptor::Contract { .. } => leaves.contract.clone(),
        TypeDescriptor::Unknown => leaves.unknown.clone(),
        TypeDescriptor::Cell { of } => descriptor_go(of),
        TypeDescriptor::Counter => leaves.counter.clone(),
        TypeDescriptor::Map { key, value } => {
            format!("map[{}]{}", descriptor_go(key), descriptor_go(value))
        }
        TypeDescriptor::Set { of } | TypeDescriptor::List { of } => {
            format!("[]{}", descriptor_go(of))
        }
        TypeDescriptor::MerkleTree { .. } | TypeDescriptor::HistoricMerkleTree { .. } => {
            "interface{}".into()
        }
    }
}

/// Render one nominal type. Collection order / dedup / recursion is
/// the model's job ([`BindingModel::nominals`]).
fn render_nominal(d: &TypeDescriptor, out: &mut String) {
    match d {
        TypeDescriptor::Struct { name, elements } => {
            let ty = go_ident(name);
            let _ = writeln!(out, "type {ty} struct {{");
            for f in elements {
                let _ = writeln!(
                    out,
                    "    {} {}",
                    go_ident(&f.name),
                    descriptor_go(&f.field_type)
                );
            }
            let _ = writeln!(out, "}}\n");

            // Object keys are the descriptor's field names, not the
            // exported Go spelling — `encode_struct` looks each one up
            // by the name the IR declares.
            let _ = writeln!(
                out,
                "func (v {ty}) ToRuntimeValue() runtimeffi.RuntimeValue {{"
            );
            let _ = writeln!(
                out,
                "    return runtimeffi.RuntimeValueObject{{Entries: []runtimeffi.RuntimeValueEntry{{"
            );
            for f in elements {
                let member = format!("v.{}", go_ident(&f.name));
                let inner = value_conv(&f.field_type)
                    .ok()
                    .and_then(|c| conv_go(&c, &member).ok())
                    .unwrap_or_else(|| member.clone());
                let _ = writeln!(out, "        {{Key: {}, Value: {inner}}},", go_str(&f.name));
            }
            let _ = writeln!(out, "    }}}}\n}}\n");
            if crate::is_oz_either_struct(name, elements) {
                let _ = writeln!(
                    out,
                    "func EitherCoinPublicKey(bytes []byte) {ty} {{\n    \
                         return {ty}{{\n        \
                             IsLeft: true,\n        \
                             Left:   ZswapCoinPublicKey{{Bytes: bytes}},\n        \
                             Right:  ContractAddress{{Bytes: make([]byte, 32)}},\n    \
                         }}\n\
                     }}\n\n\
                     func EitherContract(bytes []byte) {ty} {{\n    \
                         return {ty}{{\n        \
                             IsLeft: false,\n        \
                             Left:   ZswapCoinPublicKey{{Bytes: make([]byte, 32)}},\n        \
                             Right:  ContractAddress{{Bytes: bytes}},\n    \
                         }}\n\
                     }}\n"
                );
            }
        }
        TypeDescriptor::Enum { name, elements } => {
            let ty = go_ident(name);
            let _ = writeln!(out, "type {ty} string\n");
            let _ = writeln!(out, "const (");
            for v in elements {
                let _ = writeln!(out, "    {ty}{} {ty} = {}", go_ident(v), go_str(v));
            }
            let _ = writeln!(out, ")\n");
        }
        _ => {}
    }
}
