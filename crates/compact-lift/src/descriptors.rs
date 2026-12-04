//! Lift the descriptor table.
//!
//! compactc emits one `const _descriptor_N = …` per distinct Compact
//! type, interleaved with `class _Name_K { … }` definitions for struct /
//! enum shapes, in dependency order (every `_descriptor_M` a descriptor
//! references is declared earlier). A single forward pass therefore
//! resolves the whole table:
//!
//! ```js
//! const _descriptor_0 = __compactRuntime.CompactTypeBoolean;
//! const _descriptor_1 = new __compactRuntime.CompactTypeBytes(32);
//! class _ZswapCoinPublicKey_0 { fromValue(v) { return { bytes: _descriptor_1.fromValue(v) } } … }
//! const _descriptor_2 = new _ZswapCoinPublicKey_0();
//! const _descriptor_5 = new __compactRuntime.CompactTypeUnsignedInteger(255n, 1);
//! const _descriptor_6 = new __compactRuntime.CompactTypeVector(8, _descriptor_9);
//! ```
//!
//! The fork's `contract.mpir` inlines composite descriptors fully
//! (a `Vector`'s element type, a `Struct`'s field types are expanded in
//! place, not referenced by id), so resolution stores each descriptor
//! fully expanded and clones earlier entries when a later one refers to
//! them.

use indexmap::IndexMap;
use moonproof_runtime_ir::ir::{IntLit, StructField};
use moonproof_runtime_ir::{RuntimeValue, TypeDescriptor};
use oxc_ast::ast::{ClassElement, Expression, ObjectPropertyKind, Program, PropertyKey, Statement};

use crate::ast_util as ast;
use crate::error::{LiftError, Result};

pub struct Descriptors {
    /// Fully-resolved descriptor per dense id (`_descriptor_N` → index N).
    by_id: Vec<TypeDescriptor>,
    /// Pre-encoded lean `RuntimeValue` per dense id (`vm:ref` / `vm:null` /
    /// `vm:max-sizeof` type slot), built once so repeated refs avoid
    /// re-walking the descriptor tree.
    value_by_id: Vec<RuntimeValue>,
    /// Indices into `by_id` whose entry is `TypeDescriptor::Struct` (speeds
    /// up `find_struct` and `struct_by_field_names` without scanning scalars).
    struct_ids: Vec<usize>,
    /// Scalar alignment byte-count per id, where defined. Drives the
    /// `idx`/`member` align-form `bytes` field in [`crate::vmops`].
    /// `None` for composite types (whose alignment is a multi-segment
    /// shape never used as a ledger key).
    align_bytes: Vec<Option<u32>>,
}

impl Descriptors {
    /// Resolved descriptor by id.
    #[must_use]
    pub fn get(&self, id: usize) -> Option<&TypeDescriptor> {
        self.by_id.get(id)
    }

    /// Pre-encoded lean `RuntimeValue` of `_descriptor_<id>`.
    #[must_use]
    pub fn value_of(&self, id: usize) -> Option<&RuntimeValue> {
        self.value_by_id.get(id)
    }

    /// Scalar alignment (byte count) of a descriptor used as a ledger
    /// key — i.e. the value `_descriptor_N.alignment()` evaluates to in
    /// a single-segment context.
    #[must_use]
    pub fn scalar_align(&self, id: usize) -> Option<u32> {
        self.align_bytes.get(id).copied().flatten()
    }

    /// First resolved `Struct` descriptor with the given name — used to
    /// anchor native result types (e.g. `ownPublicKey → ZswapCoinPublicKey`).
    #[must_use]
    pub fn find_struct(&self, name: &str) -> Option<&TypeDescriptor> {
        self.struct_ids.iter().find_map(|&id| {
            let d = &self.by_id[id];
            matches!(d, TypeDescriptor::Struct { name: n, .. } if n == name).then_some(d)
        })
    }

    /// The unique `Struct` descriptor whose field names match `fields`
    /// exactly and in order. Returns `None` if there is no match or more
    /// than one (the caller then relies on the expected type to
    /// disambiguate — e.g. `{bytes}` is both `ZswapCoinPublicKey` and
    /// `ContractAddress`). Recovers the struct type of an object-literal
    /// construction whose name the JS erased.
    #[must_use]
    pub fn struct_by_field_names(&self, fields: &[&str]) -> Option<&TypeDescriptor> {
        let mut found = None;
        for &id in &self.struct_ids {
            let d = &self.by_id[id];
            if let TypeDescriptor::Struct { elements, .. } = d
                && elements.len() == fields.len()
                && elements.iter().zip(fields).all(|(e, f)| e.name == *f)
            {
                if found.is_some() {
                    return None; // ambiguous
                }
                found = Some(d);
            }
        }
        found
    }

    /// The descriptor table in the IR's wire shape: string id → fully
    /// resolved descriptor, in declaration order.
    #[must_use]
    pub fn table(&self) -> IndexMap<String, TypeDescriptor> {
        self.by_id
            .iter()
            .enumerate()
            .map(|(i, d)| (i.to_string(), d.clone()))
            .collect()
    }

    /// Walk the module top-level and resolve every descriptor + struct
    /// class.
    pub fn extract(program: &Program<'_>) -> Result<Self> {
        Self::extract_with_enums(program, Vec::new())
    }

    /// Like [`Self::extract`], with `known_enums` (name and variants)
    /// tried after the exported enums the JS declares. Only exported
    /// enums appear in `index.js`; `contract-info.json` names the rest.
    pub fn extract_with_enums(
        program: &Program<'_>,
        known_enums: Vec<(String, Vec<String>)>,
    ) -> Result<Self> {
        let mut by_id: Vec<TypeDescriptor> = Vec::new();
        let mut align_bytes: Vec<Option<u32>> = Vec::new();
        // Class identifier (`_Either_0`) → its resolved Struct/Enum
        // descriptor, available the moment `new _Either_0()` appears.
        let mut classes: IndexMap<String, (TypeDescriptor, Option<u32>)> = IndexMap::new();
        // Enums by name and variants, matched to `new CompactTypeEnum(maxVal,
        // align)` by variant count: the known ones, then any exported
        // TypeScript-style enum IIFE (`export var State; (function (State) { ... })`)
        // not already among them.
        let mut enums: Vec<(String, Vec<String>)> = known_enums;

        for stmt in &program.body {
            match stmt {
                Statement::ExpressionStatement(expr_stmt) => {
                    if let Some((name, variants)) = extract_enum_iife(&expr_stmt.expression)
                        && !enums.iter().any(|(known, _)| *known == name)
                    {
                        enums.push((name, variants));
                    }
                }
                Statement::ClassDeclaration(class) => {
                    let Some(id) = class.id.as_ref() else {
                        continue;
                    };
                    let name = id.name.as_str();
                    if !is_generated_class(name) {
                        continue;
                    }
                    let resolved = resolve_struct_class(name, class, &by_id, &align_bytes)?;
                    classes.insert(name.to_owned(), resolved);
                }
                Statement::VariableDeclaration(decl) => {
                    for d in &decl.declarations {
                        let Some(binding) = d.id.get_identifier_name() else {
                            continue;
                        };
                        let Some(id) = ast::descriptor_id(binding.as_str()) else {
                            continue;
                        };
                        let Some(init) = d.init.as_ref() else {
                            return Err(LiftError::shape(
                                format!("_descriptor_{id}"),
                                "declaration has no initializer",
                            ));
                        };
                        let (desc, align) = resolve_descriptor(init, &by_id, &classes, &mut enums)?;
                        ensure_index(&mut by_id, &mut align_bytes, id);
                        by_id[id] = desc;
                        align_bytes[id] = align;
                    }
                }
                _ => {}
            }
        }

        if by_id.is_empty() {
            return Err(LiftError::shape(
                "descriptors",
                "no `_descriptor_N` declarations found",
            ));
        }
        let value_by_id = by_id
            .iter()
            .map(crate::value_encode::descriptor_to_value)
            .collect();
        let struct_ids = by_id
            .iter()
            .enumerate()
            .filter_map(|(i, d)| matches!(d, TypeDescriptor::Struct { .. }).then_some(i))
            .collect();
        Ok(Self {
            by_id,
            value_by_id,
            struct_ids,
            align_bytes,
        })
    }
}

fn ensure_index(by_id: &mut Vec<TypeDescriptor>, align: &mut Vec<Option<u32>>, id: usize) {
    if id >= by_id.len() {
        by_id.resize(id + 1, TypeDescriptor::Unknown);
        align.resize(id + 1, None);
    }
}

/// A compactc-generated descriptor class is `_<Name>_<n>`.
fn is_generated_class(name: &str) -> bool {
    let Some(rest) = name.strip_prefix('_') else {
        return false;
    };
    rest.rsplit_once('_')
        .is_some_and(|(_, suffix)| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
}

/// `_ZswapCoinPublicKey_0` → `ZswapCoinPublicKey`.
fn struct_name_of(class_name: &str) -> &str {
    let stripped = class_name.strip_prefix('_').unwrap_or(class_name);
    match stripped.rsplit_once('_') {
        Some((head, suffix))
            if !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) =>
        {
            head
        }
        _ => stripped,
    }
}

/// Resolve a generated `class _Name_K { fromValue(v){ return { f: _descriptor_M.fromValue(v), … } } }`
/// into a `Struct` descriptor. Field names + order come from the
/// `fromValue` return object; field types from the referenced
/// descriptors. Its alignment is composite (multi-segment) — not a
/// ledger-key scalar — so `align` is `None`.
///
/// compactc 0.36 also emits a class per tuple type, `class _tuple_K`,
/// whose `fromValue` returns an array literal of the same
/// `_descriptor_M.fromValue(v)` calls; that resolves to a `Tuple`. The
/// shape of the return, not the class name, decides: a user struct may
/// itself be called `tuple`.
fn resolve_struct_class(
    class_name: &str,
    class: &oxc_ast::ast::Class<'_>,
    by_id: &[TypeDescriptor],
    _align: &[Option<u32>],
) -> Result<(TypeDescriptor, Option<u32>)> {
    let ctx = || format!("class {class_name}");

    let from_value = class.body.body.iter().find_map(|el| match el {
        ClassElement::MethodDefinition(m) => (method_key(&m.key) == Some("fromValue")).then_some(m),
        _ => None,
    });
    let Some(from_value) = from_value else {
        return Err(LiftError::shape(ctx(), "no `fromValue` method"));
    };

    let body = from_value
        .value
        .body
        .as_ref()
        .ok_or_else(|| LiftError::shape(ctx(), "empty `fromValue` body"))?;
    let ret = body
        .statements
        .iter()
        .find_map(|s| match s {
            Statement::ReturnStatement(r) => r.argument.as_ref(),
            _ => None,
        })
        .ok_or_else(|| LiftError::shape(ctx(), "`fromValue` has no return"))?;

    if let Some(arr) = ast::as_array(ret) {
        let types = arr
            .elements
            .iter()
            .enumerate()
            .map(|(i, el)| {
                let what = format!("element {i}");
                let e = el.as_expression().ok_or_else(|| {
                    LiftError::shape(ctx(), format!("{what} is not an expression"))
                })?;
                from_value_descriptor(e, by_id, &ctx, &what)
            })
            .collect::<Result<_>>()?;
        return Ok((TypeDescriptor::Tuple { types }, None));
    }

    let obj = ast::as_object(ret).ok_or_else(|| {
        LiftError::shape(
            ctx(),
            "`fromValue` returns neither an object nor an array literal",
        )
    })?;

    let mut elements = Vec::new();
    for p in &obj.properties {
        let ObjectPropertyKind::ObjectProperty(op) = p else {
            return Err(LiftError::shape(ctx(), "spread in `fromValue` return"));
        };
        let field_name =
            ast::key_name(&op.key).ok_or_else(|| LiftError::shape(ctx(), "computed field key"))?;
        let field_type =
            from_value_descriptor(&op.value, by_id, &ctx, &format!("field `{field_name}`"))?;
        elements.push(StructField {
            name: field_name.to_owned(),
            field_type,
        });
    }

    Ok((
        TypeDescriptor::Struct {
            name: struct_name_of(class_name).to_owned(),
            elements,
        },
        None,
    ))
}

/// The descriptor a `_descriptor_M.fromValue(value_0)` component of a
/// generated class's `fromValue` decodes with: `M`, pulled from the
/// callee's member chain.
fn from_value_descriptor(
    e: &Expression<'_>,
    by_id: &[TypeDescriptor],
    ctx: &dyn Fn() -> String,
    what: &str,
) -> Result<TypeDescriptor> {
    let call = ast::as_call(e)
        .ok_or_else(|| LiftError::shape(ctx(), format!("{what} is not a fromValue call")))?;
    let chain = ast::member_chain(&call.callee)
        .ok_or_else(|| LiftError::shape(ctx(), format!("{what} callee not a member chain")))?;
    let did = chain
        .first()
        .and_then(|head| ast::descriptor_id(head))
        .ok_or_else(|| LiftError::shape(ctx(), format!("{what} not a `_descriptor_N` ref")))?;
    by_id.get(did).cloned().ok_or_else(|| {
        LiftError::shape(
            ctx(),
            format!("{what} references unresolved _descriptor_{did}"),
        )
    })
}

fn method_key<'b>(key: &'b PropertyKey<'_>) -> Option<&'b str> {
    ast::key_name(key)
}

/// Resolve a single `_descriptor_N = <init>` initializer.
fn resolve_descriptor(
    init: &Expression<'_>,
    by_id: &[TypeDescriptor],
    classes: &IndexMap<String, (TypeDescriptor, Option<u32>)>,
    enums: &mut Vec<(String, Vec<String>)>,
) -> Result<(TypeDescriptor, Option<u32>)> {
    // Singleton form: `__compactRuntime.CompactTypeBoolean` / `…Field`.
    if let Some(chain) = ast::member_chain(init)
        && let [obj, ty] = chain.as_slice()
        && *obj == "__compactRuntime"
    {
        return scalar_descriptor(ty);
    }

    // Constructor form: `new <callee>(<args>)`.
    if let Some(new) = ast::as_new(init) {
        let chain = ast::member_chain(&new.callee).ok_or_else(|| {
            LiftError::shape(
                "descriptor",
                "`new` callee is not a member/identifier chain",
            )
        })?;

        // `new _ClassName_0()` → look up the resolved struct/enum.
        if let [class_name] = chain.as_slice() {
            return classes.get(*class_name).cloned().ok_or_else(|| {
                LiftError::shape(
                    "descriptor",
                    format!("unknown descriptor class `{class_name}`"),
                )
            });
        }

        // `new __compactRuntime.CompactTypeX(args)`.
        if let [obj, ty] = chain.as_slice()
            && *obj == "__compactRuntime"
        {
            return constructed_descriptor(ty, &new.arguments, by_id, enums);
        }

        return Err(LiftError::shape(
            "descriptor",
            format!("unrecognized constructor `{}`", chain.join(".")),
        ));
    }

    Err(LiftError::shape(
        "descriptor",
        "initializer is neither a `__compactRuntime` member nor a `new` expression",
    ))
}

/// Singleton (no-arg) descriptor types.
fn scalar_descriptor(ty: &str) -> Result<(TypeDescriptor, Option<u32>)> {
    match ty {
        "CompactTypeBoolean" => Ok((TypeDescriptor::Boolean, Some(1))),
        "CompactTypeField" => Ok((TypeDescriptor::Field, Some(32))),
        // Same single-atom alignment as `Field`; only the valid range
        // differs.
        "CompactTypeJubjubScalar" => Ok((TypeDescriptor::JubjubScalar, Some(32))),
        // Opaque host types have dynamic/variable length, so no fixed scalar alignment.
        "CompactTypeOpaqueString" => Ok((
            TypeDescriptor::Opaque {
                ts_type: "string".to_owned(),
            },
            None,
        )),
        "CompactTypeOpaqueUint8Array" => Ok((
            TypeDescriptor::Opaque {
                ts_type: "Uint8Array".to_owned(),
            },
            None,
        )),
        // Curve points and secp field elements are composite (multiple
        // atoms), never a ledger-key scalar, so `align` is `None`.
        "CompactTypeJubjubPoint" => Ok((TypeDescriptor::JubjubPoint, None)),
        "CompactTypeSecp256k1Point" => Ok((TypeDescriptor::Secp256k1Point, None)),
        "CompactTypeSecp256k1Base" => Ok((TypeDescriptor::Secp256k1Base, None)),
        "CompactTypeSecp256k1Scalar" => Ok((TypeDescriptor::Secp256k1Scalar, None)),
        "CompactTypeSecp256r1Point" => Ok((TypeDescriptor::Secp256r1Point, None)),
        "CompactTypeSecp256r1Base" => Ok((TypeDescriptor::Secp256r1Base, None)),
        "CompactTypeSecp256r1Scalar" => Ok((TypeDescriptor::Secp256r1Scalar, None)),
        "CompactTypeCurve25519Point" => Ok((TypeDescriptor::Curve25519Point, None)),
        "CompactTypeCurve25519Base" => Ok((TypeDescriptor::Curve25519Base, None)),
        "CompactTypeCurve25519Scalar" => Ok((TypeDescriptor::Curve25519Scalar, None)),
        other => Err(LiftError::Unsupported {
            kind: "descriptor".into(),
            name: other.into(),
            detail: "unknown singleton CompactType".into(),
        }),
    }
}

/// `new __compactRuntime.CompactTypeX(args)` descriptor types.
fn constructed_descriptor(
    ty: &str,
    args: &[oxc_ast::ast::Argument<'_>],
    by_id: &[TypeDescriptor],
    enums: &mut Vec<(String, Vec<String>)>,
) -> Result<(TypeDescriptor, Option<u32>)> {
    match ty {
        "CompactTypeEnum" => enum_descriptor(args, enums),
        "CompactTypeBytes" => {
            let length =
                u32::try_from(
                    ast::arg_as_int(args.first().ok_or_else(|| {
                        LiftError::shape("CompactTypeBytes", "missing length arg")
                    })?)
                    .ok_or_else(|| LiftError::shape("CompactTypeBytes", "length not an integer"))?,
                )
                .map_err(|_| LiftError::shape("CompactTypeBytes", "length out of range"))?;
            Ok((TypeDescriptor::Bytes { length }, Some(length)))
        }
        "CompactTypeUnsignedInteger" => {
            // (maxval_bigint, alignment_bytes_int). maxval can be as
            // wide as `2^128 − 1` (a `Uint<128>`), so it is parsed into
            // the 256-bit IntLit directly from the bigint digit string.
            let maxval_str = args
                .first()
                .and_then(ast::arg_as_bigint_str)
                .ok_or_else(|| {
                    LiftError::shape("CompactTypeUnsignedInteger", "maxval not a bigint")
                })?;
            let maxval: ethnum::I256 = maxval_str.parse().map_err(|_| {
                LiftError::shape("CompactTypeUnsignedInteger", "maxval not a valid integer")
            })?;
            let align = args
                .get(1)
                .and_then(ast::arg_as_int)
                .and_then(|n| u32::try_from(n).ok());
            Ok((
                TypeDescriptor::Uint {
                    maxval: IntLit(maxval),
                    // The fork's table always emits `alignment-bytes: null`;
                    // the constructor's 2nd arg only feeds `.alignment()`
                    // in the VM-op evaluator, captured in `align`.
                    alignment_bytes: None,
                },
                align,
            ))
        }
        "CompactTypeVector" => {
            // (length_int, _descriptor_M)
            let length = u32::try_from(
                ast::arg_as_int(
                    args.first()
                        .ok_or_else(|| LiftError::shape("CompactTypeVector", "missing length"))?,
                )
                .ok_or_else(|| LiftError::shape("CompactTypeVector", "length not an integer"))?,
            )
            .map_err(|_| LiftError::shape("CompactTypeVector", "length out of range"))?;
            let elt_ref = args
                .get(1)
                .and_then(ast::arg_as_ident)
                .and_then(ast::descriptor_id)
                .ok_or_else(|| {
                    LiftError::shape(
                        "CompactTypeVector",
                        "element type not a `_descriptor_N` ref",
                    )
                })?;
            let elt = by_id.get(elt_ref).cloned().ok_or_else(|| {
                LiftError::shape(
                    "CompactTypeVector",
                    format!("unresolved _descriptor_{elt_ref}"),
                )
            })?;
            Ok((
                TypeDescriptor::Vector {
                    length,
                    elt_type: Box::new(elt),
                },
                None,
            ))
        }
        other => Err(LiftError::Unsupported {
            kind: "descriptor".into(),
            name: other.into(),
            detail: "unknown CompactType constructor".into(),
        }),
    }
}

fn enum_descriptor(
    args: &[oxc_ast::ast::Argument<'_>],
    enums: &mut Vec<(String, Vec<String>)>,
) -> Result<(TypeDescriptor, Option<u32>)> {
    let max_val = usize::try_from(
        ast::arg_as_int(
            args.first()
                .ok_or_else(|| LiftError::shape("CompactTypeEnum", "missing max value arg"))?,
        )
        .ok_or_else(|| LiftError::shape("CompactTypeEnum", "max value not an integer"))?,
    )
    .map_err(|_| LiftError::shape("CompactTypeEnum", "max value out of range"))?;
    let align = args
        .get(1)
        .and_then(ast::arg_as_int)
        .and_then(|n| u32::try_from(n).ok());
    let expected_len = max_val + 1;
    if let Some(pos) = enums.iter().position(|(_, v)| v.len() == expected_len) {
        let (name, elements) = enums.remove(pos);
        return Ok((TypeDescriptor::Enum { name, elements }, align));
    }
    let elements = (0..expected_len).map(|i| format!("VARIANT_{i}")).collect();
    Ok((
        TypeDescriptor::Enum {
            name: format!("Enum{expected_len}"),
            elements,
        },
        align,
    ))
}

/// Extract a TypeScript-emitted enum IIFE:
/// `(function (State) { State[State['VACANT'] = 0] = 'VACANT'; ... })(State || (State = {}));`
fn extract_enum_iife(expr: &Expression<'_>) -> Option<(String, Vec<String>)> {
    let call = ast::as_call(expr)?;
    let Expression::FunctionExpression(func) = ast::unparen(&call.callee) else {
        return None;
    };
    let param = func.params.items.first()?;
    let enum_name = param.pattern.get_identifier_name()?.as_str().to_owned();
    let body = func.body.as_ref()?;
    let mut entries: Vec<(usize, String)> = Vec::new();
    for stmt in &body.statements {
        let Statement::ExpressionStatement(es) = stmt else {
            continue;
        };
        let Expression::AssignmentExpression(outer) = ast::unparen(&es.expression) else {
            continue;
        };
        let Expression::StringLiteral(lit) = ast::unparen(&outer.right) else {
            continue;
        };
        let variant_name = lit.value.as_str()?.to_owned();
        // Left side is `State[State['VACANT'] = 0]`: grab the numeric index.
        let oxc_ast::ast::AssignmentTarget::ComputedMemberExpression(member) = &outer.left else {
            continue;
        };
        let Expression::AssignmentExpression(inner) = ast::unparen(&member.expression) else {
            continue;
        };
        let Expression::NumericLiteral(num) = ast::unparen(&inner.right) else {
            continue;
        };
        let idx = ast::number_as::<usize>(num.value)?;
        entries.push((idx, variant_name));
    }
    if entries.is_empty() {
        return None;
    }
    entries.sort_by_key(|(idx, _)| *idx);
    let variants = entries.into_iter().map(|(_, v)| v).collect();
    Some((enum_name, variants))
}
