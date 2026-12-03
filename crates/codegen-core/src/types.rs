//! Type-mapping table — the versioned [`TypesTable`] + the recursive
//! resolver that turns one Compact [`TypeDescriptor`] into a Rust
//! binding ([`RustBinding`]).
//!
//! Leaf rules (Boolean / Field / Counter / Uint-ladder) live in
//! `data/types.toml`.  Recursive descriptors compose from those leaves
//! via the resolver in this file.
//!
//! Determinism: the resolver walks descriptors in IR-declared order
//! (an [`indexmap::IndexMap`]).  Two runs against the same IR produce
//! byte-identical bindings, including the canonical names assigned to
//! nominal types.

use std::collections::BTreeMap;

use indexmap::IndexMap;
use moonproof_runtime_ir::ir::{IntLit, StructField, TypeDescriptor};
use serde::Deserialize;

use crate::error::{CodegenError, Result};

/// The table loaded from `data/types.toml`.  See the file for the
/// expected shape; the schema-version field ticks when consumers must
/// adapt.
#[derive(Debug, Clone, Deserialize)]
pub struct TypesTable {
    #[serde(rename = "schema-version")]
    pub schema_version: u32,
    pub uint_ladder: Vec<UintRung>,
    #[serde(default)]
    pub primitives: PrimitiveBindings,
    /// Per-host-language leaf spellings, keyed by emitter language id
    /// (`ts`, `python`, `kotlin`, `swift`, `go`, `csharp`).
    #[serde(default)]
    pub host: BTreeMap<String, HostLeafTable>,
}

/// Leaf type spellings for one host language. Composite syntax
/// (vectors / tuples / maps / sets / lists) stays in the emitter;
/// only leaves live in the table.
#[derive(Debug, Clone, Deserialize)]
pub struct HostLeafTable {
    pub boolean: String,
    pub field: String,
    pub bytes: String,
    pub uint: String,
    pub counter: String,
    pub contract: String,
    pub unknown: String,
    #[serde(rename = "opaque-string")]
    pub opaque_string: String,
    #[serde(rename = "opaque-bytes")]
    pub opaque_bytes: String,
    #[serde(default)]
    pub uint_ladder: Vec<HostUintRung>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HostUintRung {
    pub max: String,
    #[serde(rename = "type")]
    pub ty: String,
}

impl HostLeafTable {
    /// Spelling for `Uint<0..maxval>`: smallest ladder rung whose max
    /// covers the bound, falling back to the language's default `uint`.
    #[must_use]
    pub fn uint_for(&self, maxval: &IntLit) -> &str {
        for rung in &self.uint_ladder {
            let max: IntLit = rung
                .max
                .parse::<ethnum::I256>()
                .map_or(IntLit::ZERO, IntLit);
            if maxval.0 <= max.0 {
                return rung.ty.as_str();
            }
        }
        self.uint.as_str()
    }
}

/// The host leaf table for `lang`, from the bundled `types.toml`.
/// Panics if the language has no table — emitter languages are a
/// closed set that ships with the file.
#[must_use]
pub fn host_leaves(lang: &str) -> &'static HostLeafTable {
    use std::sync::OnceLock;
    static TABLE: OnceLock<TypesTable> = OnceLock::new();
    TABLE
        .get_or_init(TypesTable::load)
        .host
        .get(lang)
        .unwrap_or_else(|| panic!("types.toml has no [host.{lang}] table"))
}

#[derive(Debug, Clone, Deserialize)]
pub struct UintRung {
    pub max: String,
    pub rust: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PrimitiveBindings {
    pub boolean: String,
    pub field: String,
    pub counter: String,
}

impl Default for PrimitiveBindings {
    fn default() -> Self {
        Self {
            boolean: "bool".to_owned(),
            field: "[u8; 32]".to_owned(),
            counter: "u64".to_owned(),
        }
    }
}

const TYPES_TOML: &str = include_str!("../data/types.toml");

impl TypesTable {
    /// Load the embedded table.  Panics if the bundled file is
    /// malformed — the file is shipped with the crate, parse failures
    /// are unrecoverable consumer-side.
    #[must_use]
    pub fn load() -> Self {
        Self::from_toml_str(TYPES_TOML).expect("bundled types.toml parses")
    }

    /// Parse a caller-supplied table.  Useful for tests.
    pub fn from_toml_str(s: &str) -> Result<Self> {
        Ok(toml::from_str(s)?)
    }

    /// Pick the Rust binding for a `Uint<0..maxval>` literal.
    fn rust_uint(&self, maxval: &IntLit) -> Result<&str> {
        for rung in &self.uint_ladder {
            let max: IntLit = rung
                .max
                .parse::<ethnum::I256>()
                .map_or(IntLit::ZERO, IntLit);
            if maxval.0 <= max.0 {
                return Ok(rung.rust.as_str());
            }
        }
        Err(CodegenError::UintOutOfRange {
            maxval: maxval.to_string(),
        })
    }
}

// ===========================================================================
// Resolved bindings
// ===========================================================================

/// One descriptor's resolved Rust binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustBinding {
    /// The Rust expression to drop into a generated signature
    /// (e.g. `"u64"`, `"[u8; 32]"`, `"Either"`).
    pub rendered: String,
    /// Discriminator for downstream emitters: nominal types want a
    /// sibling `pub struct …` declaration, primitives don't.
    pub kind: BindingKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindingKind {
    /// A built-in Rust type — no sibling decl needed.
    Primitive,
    /// `[T; N]` from `Bytes<N>` or `Vector<N, T>` — no sibling decl.
    Array,
    /// `(T1, T2, ...)` from `Tuple` — no sibling decl.
    Tuple,
    /// `()` — empty tuple / unit type.
    Unit,
    /// A nominal struct.  The emitter should produce a sibling
    /// `pub struct {canonical_name} { ... }` once per unique
    /// `(canonical_name, fields)` pair.
    Struct(NominalDecl),
    /// A nominal enum (sum-of-variants).  Sibling `pub enum
    /// {canonical_name} { ... }` once per unique pair.
    Enum(NominalDecl),
}

/// Nominal-type metadata shared by struct and enum bindings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NominalDecl {
    /// IR-declared name (`"Either"`, `"ContractAddress"`, ...).
    pub ir_name: String,
    /// Disambiguated name used in generated Rust source.  Equals
    /// `ir_name` whenever no other descriptor in the contract
    /// declares an `ir_name`-named type with a different shape;
    /// otherwise suffixed with `_d{descriptor_id}` to keep the
    /// contract source well-formed.
    pub canonical_name: String,
    /// For structs: the typed field list.  For enums: an empty vec
    /// (variants live in [`enum_variants`](Self::enum_variants)).
    pub fields: Vec<NominalField>,
    /// For enums: the variant identifiers.  Empty for structs.
    pub enum_variants: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NominalField {
    /// IR-declared field identifier.  Used verbatim as the Rust
    /// field name (the IR emitter already produces snake_case-friendly
    /// identifiers; `safe_ident` only escapes Rust keywords).
    pub name: String,
    /// The full Rust binding for the field's type.  Recursive — a
    /// field whose type is another struct points at that struct's
    /// canonical name.
    pub binding: RustBinding,
}

// ===========================================================================
// Resolver
// ===========================================================================

/// Walks every descriptor in an IR's [`IndexMap`] and returns the
/// resolved Rust binding per descriptor id, plus a parallel map keyed
/// by the canonical nominal name pointing at the canonical field
/// shape — emitters use the latter to dedupe sibling decls.
pub struct Resolver<'a> {
    table: &'a TypesTable,
    /// Canonical-name registry.  Keys are IR-declared names; values are
    /// the `(canonical_name, fields, variants)` shape of the first
    /// descriptor with that name.  Subsequent descriptors with the
    /// same name and shape reuse the canonical name; differing shapes
    /// suffix with `_d{descriptor_id}`.
    seen_nominals: BTreeMap<String, NominalDecl>,
}

impl<'a> Resolver<'a> {
    #[must_use]
    pub fn new(table: &'a TypesTable) -> Self {
        Self {
            table,
            seen_nominals: BTreeMap::new(),
        }
    }

    /// Resolve every descriptor in `descriptors`.  Returns the per-id
    /// binding map in the same iteration order as the input
    /// (preserves the IR's declaration order so downstream emitters
    /// produce byte-identical output across runs).
    ///
    /// # Errors
    ///
    /// Surfaces any unmapped variant or out-of-range `Uint` as a typed
    /// [`CodegenError`].  Callers that hit either know the IR carries
    /// a Compact construct codegen-core does not yet handle.
    pub fn resolve_descriptor_table(
        &mut self,
        descriptors: &IndexMap<String, TypeDescriptor>,
    ) -> Result<IndexMap<String, RustBinding>> {
        let mut out = IndexMap::with_capacity(descriptors.len());
        for (id, desc) in descriptors {
            let binding = self.resolve(id, desc)?;
            out.insert(id.clone(), binding);
        }
        Ok(out)
    }

    /// Resolve one descriptor.  Recursive — nested descriptors (struct
    /// fields, vector elements, tuple components) resolve via this
    /// same method.
    pub fn resolve(&mut self, descriptor_id: &str, desc: &TypeDescriptor) -> Result<RustBinding> {
        match desc {
            TypeDescriptor::Boolean => Ok(RustBinding {
                rendered: self.table.primitives.boolean.clone(),
                kind: BindingKind::Primitive,
            }),
            // A `JubjubScalar` and the secp field elements are all
            // 32-byte little-endian scalars at the binding surface —
            // they differ in their valid range and (for secp) in their
            // atom layout, neither of which changes the host type.
            TypeDescriptor::Field
            | TypeDescriptor::JubjubScalar
            | TypeDescriptor::Secp256k1Base
            | TypeDescriptor::Secp256k1Scalar
            | TypeDescriptor::Secp256r1Base
            | TypeDescriptor::Secp256r1Scalar
            | TypeDescriptor::Curve25519Base
            | TypeDescriptor::Curve25519Scalar => Ok(RustBinding {
                rendered: self.table.primitives.field.clone(),
                kind: BindingKind::Primitive,
            }),
            TypeDescriptor::JubjubPoint => Ok(RustBinding {
                rendered: "::moonproof::__codegen::runtime::JubjubPoint".to_owned(),
                kind: BindingKind::Primitive,
            }),
            TypeDescriptor::Secp256k1Point => Ok(RustBinding {
                rendered: "::moonproof::__codegen::runtime::Secp256k1Point".to_owned(),
                kind: BindingKind::Primitive,
            }),
            TypeDescriptor::Secp256r1Point => Ok(RustBinding {
                rendered: "::moonproof::__codegen::runtime::Secp256r1Point".to_owned(),
                kind: BindingKind::Primitive,
            }),
            TypeDescriptor::Curve25519Point => Ok(RustBinding {
                rendered: "::moonproof::__codegen::runtime::Curve25519Point".to_owned(),
                kind: BindingKind::Primitive,
            }),
            TypeDescriptor::Counter => Ok(RustBinding {
                rendered: self.table.primitives.counter.clone(),
                kind: BindingKind::Primitive,
            }),
            TypeDescriptor::Uint { maxval, .. } => Ok(RustBinding {
                rendered: self.table.rust_uint(maxval)?.to_owned(),
                kind: BindingKind::Primitive,
            }),
            TypeDescriptor::Bytes { length } => Ok(RustBinding {
                rendered: format!("[u8; {length}]"),
                kind: BindingKind::Array,
            }),
            TypeDescriptor::Vector { length, elt_type } => {
                let inner = self.resolve(descriptor_id, elt_type)?;
                Ok(RustBinding {
                    rendered: format!("[{}; {length}]", inner.rendered),
                    kind: BindingKind::Array,
                })
            }
            TypeDescriptor::Tuple { types } => self.resolve_tuple(descriptor_id, types),
            TypeDescriptor::Struct { name, elements } => {
                self.resolve_struct(descriptor_id, name, elements)
            }
            TypeDescriptor::Enum { name, elements } => {
                Ok(self.resolve_enum(descriptor_id, name, elements))
            }
            TypeDescriptor::Cell { of } | TypeDescriptor::Alias { of, .. } => {
                self.resolve(descriptor_id, of)
            }
            TypeDescriptor::Opaque { ts_type } => resolve_opaque(ts_type),
            TypeDescriptor::Map { .. } => {
                Err(CodegenError::UnsupportedDescriptor { variant: "Map" })
            }
            TypeDescriptor::Set { .. } => {
                Err(CodegenError::UnsupportedDescriptor { variant: "Set" })
            }
            TypeDescriptor::List { .. } => {
                Err(CodegenError::UnsupportedDescriptor { variant: "List" })
            }
            TypeDescriptor::MerkleTree { .. } => Err(CodegenError::UnsupportedDescriptor {
                variant: "MerkleTree",
            }),
            TypeDescriptor::HistoricMerkleTree { .. } => Err(CodegenError::UnsupportedDescriptor {
                variant: "HistoricMerkleTree",
            }),
            TypeDescriptor::Contract { .. } => Ok(RustBinding {
                rendered: "[u8; 32]".to_owned(),
                kind: BindingKind::Array,
            }),
            TypeDescriptor::Unknown => {
                Err(CodegenError::UnsupportedDescriptor { variant: "Unknown" })
            }
        }
    }

    fn resolve_tuple(
        &mut self,
        descriptor_id: &str,
        types: &[TypeDescriptor],
    ) -> Result<RustBinding> {
        if types.is_empty() {
            return Ok(RustBinding {
                rendered: "()".to_owned(),
                kind: BindingKind::Unit,
            });
        }
        let mut parts = Vec::with_capacity(types.len());
        for t in types {
            parts.push(self.resolve(descriptor_id, t)?.rendered);
        }
        let rendered = if types.len() == 1 {
            format!("({},)", parts[0])
        } else {
            format!("({})", parts.join(", "))
        };
        Ok(RustBinding {
            rendered,
            kind: BindingKind::Tuple,
        })
    }

    fn resolve_struct(
        &mut self,
        descriptor_id: &str,
        name: &str,
        elements: &[StructField],
    ) -> Result<RustBinding> {
        let mut fields = Vec::with_capacity(elements.len());
        for f in elements {
            fields.push(NominalField {
                name: safe_ident(&f.name),
                binding: self.resolve(descriptor_id, &f.field_type)?,
            });
        }
        let canonical_name = self.canonical_struct_name(name, &fields, descriptor_id);
        let decl = NominalDecl {
            ir_name: name.to_owned(),
            canonical_name: canonical_name.clone(),
            fields,
            enum_variants: Vec::new(),
        };
        self.seen_nominals
            .entry(canonical_name.clone())
            .or_insert_with(|| decl.clone());
        Ok(RustBinding {
            rendered: canonical_name,
            kind: BindingKind::Struct(decl),
        })
    }

    fn resolve_enum(
        &mut self,
        descriptor_id: &str,
        name: &str,
        elements: &[String],
    ) -> RustBinding {
        let canonical_name = self.canonical_enum_name(name, elements, descriptor_id);
        let decl = NominalDecl {
            ir_name: name.to_owned(),
            canonical_name: canonical_name.clone(),
            fields: Vec::new(),
            enum_variants: elements.to_vec(),
        };
        self.seen_nominals
            .entry(canonical_name.clone())
            .or_insert_with(|| decl.clone());
        RustBinding {
            rendered: canonical_name,
            kind: BindingKind::Enum(decl),
        }
    }

    /// Pick the canonical Rust name for a struct.  When a previously
    /// seen struct with the same IR name has the same field shape,
    /// reuse its name.  When shapes differ, suffix the new occurrence
    /// with `_d{descriptor_id}` so both decls coexist in the emitted
    /// source.
    fn canonical_struct_name(
        &self,
        ir_name: &str,
        fields: &[NominalField],
        descriptor_id: &str,
    ) -> String {
        self.canonical_name(ir_name, descriptor_id, |prev| {
            prev.enum_variants.is_empty() && prev.fields == fields
        })
    }

    fn canonical_enum_name(
        &self,
        ir_name: &str,
        variants: &[String],
        descriptor_id: &str,
    ) -> String {
        self.canonical_name(ir_name, descriptor_id, |prev| {
            prev.fields.is_empty() && prev.enum_variants == variants
        })
    }

    /// Reuse the name of any earlier decl with this IR name and shape,
    /// not only the first one: a generic like `Either` can appear at
    /// several shapes, and a nested use of the second shape must land
    /// on the `_d{id}` name that shape was declared under rather than
    /// mint a name no decl carries.
    fn canonical_name(
        &self,
        ir_name: &str,
        descriptor_id: &str,
        same_shape: impl Fn(&NominalDecl) -> bool,
    ) -> String {
        if let Some(prev) = self
            .seen_nominals
            .values()
            .find(|prev| prev.ir_name == ir_name && same_shape(prev))
        {
            return prev.canonical_name.clone();
        }
        let base = if crate::names::is_ascii_ident(ir_name) {
            ir_name.to_owned()
        } else {
            crate::names::to_pascal(ir_name)
        };
        let safe = safe_ident(&base);
        if self.seen_nominals.contains_key(&safe) {
            format!("{safe}_d{descriptor_id}")
        } else {
            safe
        }
    }
}

fn resolve_opaque(ts_type: &str) -> Result<RustBinding> {
    // Mirror compactc's TS codegen
    // (compact/compiler/typescript-passes.ss:1271-1276,
    // 2813-2819, 3328-3333) and the runtime's
    // `descriptor::encode_opaque` arms — three passes,
    // same hardcoded match, same `else` error.
    //
    // `JubjubPoint` is a stdlib opaque laid out as two Field
    // atoms — public binding surfaces it as a
    // `{ x: Vec<u8>, y: Vec<u8> }` struct (32-byte LE Fr each).
    let rendered = match ts_type {
        "string" => "String",
        "Uint8Array" => "Vec<u8>",
        "JubjubPoint" => "::moonproof::__codegen::runtime::JubjubPoint",
        other => {
            return Err(CodegenError::UnsupportedOpaque {
                ts_type: other.to_owned(),
            });
        }
    };
    Ok(RustBinding {
        rendered: rendered.to_owned(),
        kind: BindingKind::Primitive,
    })
}

/// Escape Rust keywords + characters that would break an identifier.
/// IR identifiers are already snake/Camel-cased ASCII; this is a
/// safety net for the rare name like `type` or `crate`.
/// Keywords forbidden as raw identifiers (`self`, `Self`, `super`, `crate`)
/// are suffixed with `_` instead of emitting illegal `r#...` tokens.
#[must_use]
pub fn safe_ident(raw: &str) -> String {
    const NON_RAW_RUST_KEYWORDS: &[&str] = &["self", "Self", "super", "crate"];
    const RUST_KEYWORDS: &[&str] = &[
        "as", "break", "const", "continue", "else", "enum", "extern", "false", "fn", "for", "if",
        "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return",
        "static", "struct", "trait", "true", "type", "unsafe", "use", "where", "while", "async",
        "await", "dyn", "abstract", "become", "box", "do", "final", "macro", "override", "priv",
        "typeof", "unsized", "virtual", "yield", "try",
    ];
    if NON_RAW_RUST_KEYWORDS.contains(&raw) {
        format!("{raw}_")
    } else if RUST_KEYWORDS.contains(&raw) {
        format!("r#{raw}")
    } else {
        raw.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uint_ladder_picks_smallest_rung() {
        let t = TypesTable::load();
        assert_eq!(t.rust_uint(&IntLit::from_u128(1)).unwrap(), "u8");
        assert_eq!(t.rust_uint(&IntLit::from_u128(255)).unwrap(), "u8");
        assert_eq!(t.rust_uint(&IntLit::from_u128(256)).unwrap(), "u16");
        assert_eq!(t.rust_uint(&IntLit::from_u128(65_535)).unwrap(), "u16");
        assert_eq!(t.rust_uint(&IntLit::from_u128(65_536)).unwrap(), "u32");
        assert_eq!(
            t.rust_uint(&IntLit::from_u128(u128::from(u64::MAX)))
                .unwrap(),
            "u64"
        );
        assert_eq!(t.rust_uint(&IntLit::from_u128(u128::MAX)).unwrap(), "u128");
    }

    #[test]
    fn primitive_descriptors_resolve() {
        let t = TypesTable::load();
        let mut r = Resolver::new(&t);
        assert_eq!(
            r.resolve("0", &TypeDescriptor::Boolean).unwrap().rendered,
            "bool"
        );
        assert_eq!(
            r.resolve("0", &TypeDescriptor::Field).unwrap().rendered,
            "[u8; 32]"
        );
        assert_eq!(
            r.resolve("0", &TypeDescriptor::Counter).unwrap().rendered,
            "u64"
        );
    }

    #[test]
    fn curve_points_resolve_to_runtime_host_types() {
        let t = TypesTable::load();
        let mut r = Resolver::new(&t);
        for (d, rendered) in [
            (
                TypeDescriptor::JubjubPoint,
                "::moonproof::__codegen::runtime::JubjubPoint",
            ),
            (
                TypeDescriptor::Secp256k1Point,
                "::moonproof::__codegen::runtime::Secp256k1Point",
            ),
            (
                TypeDescriptor::Secp256r1Point,
                "::moonproof::__codegen::runtime::Secp256r1Point",
            ),
            (
                TypeDescriptor::Curve25519Point,
                "::moonproof::__codegen::runtime::Curve25519Point",
            ),
        ] {
            assert_eq!(r.resolve("0", &d).unwrap().rendered, rendered, "{d:?}");
        }
    }

    #[test]
    fn bytes_renders_as_array_with_length() {
        let t = TypesTable::load();
        let mut r = Resolver::new(&t);
        let b = r
            .resolve("0", &TypeDescriptor::Bytes { length: 32 })
            .unwrap();
        assert_eq!(b.rendered, "[u8; 32]");
        assert!(matches!(b.kind, BindingKind::Array));
    }

    #[test]
    fn tuple_renders_n_arity() {
        let t = TypesTable::load();
        let mut r = Resolver::new(&t);
        let unit = r
            .resolve("0", &TypeDescriptor::Tuple { types: vec![] })
            .unwrap();
        assert_eq!(unit.rendered, "()");
        assert!(matches!(unit.kind, BindingKind::Unit));
        let pair = r
            .resolve(
                "0",
                &TypeDescriptor::Tuple {
                    types: vec![TypeDescriptor::Boolean, TypeDescriptor::Bytes { length: 4 }],
                },
            )
            .unwrap();
        assert_eq!(pair.rendered, "(bool, [u8; 4])");
        let single = r
            .resolve(
                "0",
                &TypeDescriptor::Tuple {
                    types: vec![TypeDescriptor::Boolean],
                },
            )
            .unwrap();
        assert_eq!(single.rendered, "(bool,)");
    }

    #[test]
    fn struct_resolves_to_canonical_name() {
        let t = TypesTable::load();
        let mut r = Resolver::new(&t);
        let either = TypeDescriptor::Struct {
            name: "Either".into(),
            elements: vec![
                StructField {
                    name: "is_left".into(),
                    field_type: TypeDescriptor::Boolean,
                },
                StructField {
                    name: "left".into(),
                    field_type: TypeDescriptor::Bytes { length: 32 },
                },
                StructField {
                    name: "right".into(),
                    field_type: TypeDescriptor::Bytes { length: 32 },
                },
            ],
        };
        let b = r.resolve("4", &either).unwrap();
        assert_eq!(b.rendered, "Either");
        let BindingKind::Struct(decl) = b.kind else {
            panic!("expected Struct");
        };
        assert_eq!(decl.fields.len(), 3);
        assert_eq!(decl.fields[0].name, "is_left");
        assert_eq!(decl.fields[1].binding.rendered, "[u8; 32]");
    }

    #[test]
    fn struct_collision_disambiguates_with_descriptor_id() {
        let t = TypesTable::load();
        let mut r = Resolver::new(&t);
        let a = TypeDescriptor::Struct {
            name: "Either".into(),
            elements: vec![StructField {
                name: "is_left".into(),
                field_type: TypeDescriptor::Boolean,
            }],
        };
        let b = TypeDescriptor::Struct {
            name: "Either".into(),
            elements: vec![
                StructField {
                    name: "is_left".into(),
                    field_type: TypeDescriptor::Boolean,
                },
                StructField {
                    name: "extra".into(),
                    field_type: TypeDescriptor::Boolean,
                },
            ],
        };
        let first = r.resolve("4", &a).unwrap();
        let second = r.resolve("9", &b).unwrap();
        assert_eq!(first.rendered, "Either");
        assert_eq!(second.rendered, "Either_d9");
    }

    /// compactc 0.36 declares `Maybe<Either<ContractAddress,
    /// UserAddress>>` beside the contract's own `Either`. The nested
    /// `Either` has the second shape, so it must take the name that
    /// shape was already declared under, not one derived from the
    /// enclosing descriptor that no decl carries.
    #[test]
    fn nested_struct_reuses_a_later_shapes_name() {
        let t = TypesTable::load();
        let mut r = Resolver::new(&t);
        let field = |name: &str| StructField {
            name: name.into(),
            field_type: TypeDescriptor::Boolean,
        };
        let either_a = TypeDescriptor::Struct {
            name: "Either".into(),
            elements: vec![field("is_left")],
        };
        let either_b = TypeDescriptor::Struct {
            name: "Either".into(),
            elements: vec![field("is_left"), field("extra")],
        };
        let maybe = TypeDescriptor::Struct {
            name: "Maybe".into(),
            elements: vec![
                field("is_some"),
                StructField {
                    name: "value".into(),
                    field_type: either_b.clone(),
                },
            ],
        };
        r.resolve("4", &either_a).unwrap();
        assert_eq!(r.resolve("8", &either_b).unwrap().rendered, "Either_d8");
        let BindingKind::Struct(decl) = r.resolve("9", &maybe).unwrap().kind else {
            panic!("Maybe resolves to a struct");
        };
        assert_eq!(decl.fields[1].binding.rendered, "Either_d8");
    }

    #[test]
    fn unsupported_descriptors_hard_error() {
        let t = TypesTable::load();
        let mut r = Resolver::new(&t);
        assert!(r
            .resolve(
                "0",
                &TypeDescriptor::Set {
                    of: Box::new(TypeDescriptor::Boolean),
                },
            )
            .is_err());
        assert!(r
            .resolve(
                "0",
                &TypeDescriptor::Map {
                    key: Box::new(TypeDescriptor::Boolean),
                    value: Box::new(TypeDescriptor::Boolean),
                },
            )
            .is_err());
    }

    #[test]
    fn types_toml_schema_version_is_one() {
        let t = TypesTable::load();
        assert_eq!(t.schema_version, 1);
    }

    #[test]
    fn safe_ident_escapes_rust_keywords() {
        assert_eq!(safe_ident("Either"), "Either");
        assert_eq!(safe_ident("type"), "r#type");
        assert_eq!(safe_ident("crate"), "crate_");
        assert_eq!(safe_ident("self"), "self_");
        assert_eq!(safe_ident("Self"), "Self_");
        assert_eq!(safe_ident("super"), "super_");
    }
}
