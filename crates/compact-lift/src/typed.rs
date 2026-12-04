//! Lift a contract from three compactc outputs that describe the same
//! program, cross-checked against each other:
//!
//! - `compiler/typed-ir.sexp`: the `prepare-for-typescript` pass from
//!   `compactc --trace-passes`, the typed tree `contract/index.js` is
//!   printed from. Every binding, argument, result, default, cast and
//!   struct literal in it carries its type, so it is the source of every
//!   body and every type.
//! - `contract/index.js`: the ledger VM-op recipes, which the trace prints
//!   abbreviated, the natives table, the registered operations and the
//!   constructor's field resets.
//! - `compiler/contract-info.json`: the exported signatures, ledger
//!   layout and versions.
//!
//! The JS and the typed tree are paired structurally: their functions
//! appear in the same order, each JS binder carries the base name of the
//! typed binder it prints, and each ledger operation keeps its field and
//! name. Any disagreement is an error naming the contract part involved,
//! never a guess.

use std::collections::VecDeque;

use moonproof_ir::RuntimeValue;
use moonproof_ir::ir::{
    AdtOpInvocation, Argument, BindingTarget, CircuitBody, Constructor, Expression, FieldType,
    IntLit, MoonIr, Native, Statement, StructField, TupleItem, TypeDescriptor, VmInstr, Witness,
};
use rustc_hash::FxHashMap;

use crate::contract::{ConstructorParts, JsMethodKind, JsParts};
use crate::contract_info::{CiCircuitSig, ContractInfo};
use crate::descriptors::Descriptors;
use crate::error::{LiftError, Result};
use crate::sexp::Sexp;
use crate::value_encode::{descriptor_to_value, expr_to_value, stmt_to_value, value_to_expr};

use moonproof_ir::EMIT_PAYLOAD_VAR;

/// Printer-generated JS helpers with no typed counterpart.
const JS_HELPERS: [&str; 3] = ["equal", "folder", "mapper"];

fn err(what: &str, detail: impl Into<String>) -> LiftError {
    LiftError::shape(what, detail)
}

/// `%name.17` / `%#{name gensym}.17` → `name`; `_name_3` → `name`.
fn typed_base(id: &str) -> &str {
    let s = id.strip_prefix('%').unwrap_or(id);
    let s = s.rsplit_once('.').map_or(s, |(head, _)| head);
    match s.strip_prefix("#{") {
        Some(g) => g.split_once(' ').map_or(g, |(name, _)| name),
        None => s,
    }
}

fn js_base(name: &str) -> &str {
    match name.rsplit_once('_') {
        Some((head, suffix))
            if !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) =>
        {
            head
        }
        _ => name,
    }
}

fn js_method_base(method: &str) -> &str {
    js_base(method.strip_prefix('_').unwrap_or(method))
}

fn list<'a>(s: &'a Sexp, what: &str) -> Result<&'a [Sexp]> {
    s.as_list()
        .ok_or_else(|| err(what, format!("expected a list, got {s}")))
}

fn atom<'a>(s: &'a Sexp, what: &str) -> Result<&'a str> {
    s.as_atom()
        .ok_or_else(|| err(what, format!("expected an atom, got {s}")))
}

fn nat(s: &Sexp, what: &str) -> Result<IntLit> {
    let a = atom(s, what)?;
    a.parse::<IntLit>()
        .map_err(|_| err(what, format!("expected a natural number, got {a}")))
}

fn nat_u32(s: &Sexp, what: &str) -> Result<u32> {
    nat(s, what)?
        .as_u32()
        .ok_or_else(|| err(what, format!("{s} does not fit u32")))
}

// ===========================================================================
// Types
// ===========================================================================

fn field_type(s: &Sexp) -> Result<FieldType> {
    let what = "field type";
    let items = list(s, what)?;
    let curve = || -> Result<&str> {
        items
            .get(1)
            .and_then(Sexp::head)
            .ok_or_else(|| err(what, format!("no curve in {s}")))
    };
    Ok(match (atom(&items[0], what)?, items.len()) {
        ("field-native", 1) => FieldType::Field,
        ("field-base", 2) => match curve()? {
            "curve-jubjub" => FieldType::Field,
            "curve-secp256k1" => FieldType::Secp256k1Base,
            "curve-secp256r1" => FieldType::Secp256r1Base,
            "curve-curve25519" => FieldType::Curve25519Base,
            other => return Err(err(what, format!("unknown curve {other}"))),
        },
        ("field-scalar", 2) => match curve()? {
            "curve-jubjub" => FieldType::JubjubScalar,
            "curve-secp256k1" => FieldType::Secp256k1Scalar,
            "curve-secp256r1" => FieldType::Secp256r1Scalar,
            "curve-curve25519" => FieldType::Curve25519Scalar,
            other => return Err(err(what, format!("unknown curve {other}"))),
        },
        _ => return Err(err(what, format!("unknown field type {s}"))),
    })
}

fn field_descriptor(ft: FieldType) -> TypeDescriptor {
    match ft {
        FieldType::Field => TypeDescriptor::Field,
        FieldType::JubjubScalar => TypeDescriptor::JubjubScalar,
        FieldType::Secp256k1Base => TypeDescriptor::Secp256k1Base,
        FieldType::Secp256k1Scalar => TypeDescriptor::Secp256k1Scalar,
        FieldType::Secp256r1Base => TypeDescriptor::Secp256r1Base,
        FieldType::Secp256r1Scalar => TypeDescriptor::Secp256r1Scalar,
        FieldType::Curve25519Base => TypeDescriptor::Curve25519Base,
        FieldType::Curve25519Scalar => TypeDescriptor::Curve25519Scalar,
    }
}

fn uint(maxval: IntLit) -> TypeDescriptor {
    TypeDescriptor::Uint {
        maxval,
        alignment_bytes: None,
    }
}

fn byte_type() -> TypeDescriptor {
    uint(IntLit::from_u128(255))
}

fn unit_type() -> TypeDescriptor {
    TypeDescriptor::Tuple { types: Vec::new() }
}

/// Convert a printed `Type`.
pub(crate) fn type_of(s: &Sexp) -> Result<TypeDescriptor> {
    let what = "type";
    let items = list(s, what)?;
    let head = atom(items.first().ok_or_else(|| err(what, "empty type"))?, what)?;
    let arg = |i: usize| -> Result<&Sexp> {
        items
            .get(i)
            .ok_or_else(|| err(what, format!("{head} is missing operand {i}: {s}")))
    };
    Ok(match head {
        "tboolean" => TypeDescriptor::Boolean,
        "tfield" => field_descriptor(field_type(arg(1)?)?),
        "tunsigned" => uint(nat(arg(1)?, what)?),
        "tpoint" => match arg(1)?.head() {
            Some("curve-jubjub") => TypeDescriptor::JubjubPoint,
            Some("curve-secp256k1") => TypeDescriptor::Secp256k1Point,
            Some("curve-secp256r1") => TypeDescriptor::Secp256r1Point,
            Some("curve-curve25519") => TypeDescriptor::Curve25519Point,
            _ => return Err(err(what, format!("unknown point {s}"))),
        },
        "tbytes" => TypeDescriptor::Bytes {
            length: nat_u32(arg(1)?, what)?,
        },
        "topaque" => TypeDescriptor::Opaque {
            ts_type: match arg(1)? {
                Sexp::Str(t) => t.clone(),
                other => atom(other, what)?.to_owned(),
            },
        },
        "tvector" => TypeDescriptor::Vector {
            length: nat_u32(arg(1)?, what)?,
            elt_type: Box::new(type_of(arg(2)?)?),
        },
        "ttuple" => TypeDescriptor::Tuple {
            types: items[1..].iter().map(type_of).collect::<Result<_>>()?,
        },
        "tstruct" => TypeDescriptor::Struct {
            name: atom(arg(1)?, what)?.to_owned(),
            elements: items[2..]
                .iter()
                .map(|e| {
                    let pair = list(e, what)?;
                    match pair {
                        [name, ty] => Ok(StructField {
                            name: atom(name, what)?.to_owned(),
                            field_type: type_of(ty)?,
                        }),
                        _ => Err(err(what, format!("bad struct element {e}"))),
                    }
                })
                .collect::<Result<_>>()?,
        },
        "tenum" => TypeDescriptor::Enum {
            name: atom(arg(1)?, what)?.to_owned(),
            elements: items[2..]
                .iter()
                .map(|e| atom(e, what).map(str::to_owned))
                .collect::<Result<_>>()?,
        },
        "talias" => {
            // (talias nominal? name type): only a nominal alias is a type
            // of its own.
            let nominal = matches!(arg(1)?, Sexp::Bool(true));
            let of = type_of(arg(3)?)?;
            if nominal {
                TypeDescriptor::Alias {
                    name: atom(arg(2)?, what)?.to_owned(),
                    of: Box::new(of),
                }
            } else {
                of
            }
        }
        "tcontract" => TypeDescriptor::Contract {
            name: atom(arg(1)?, what)?.to_owned(),
            circuits: items[2..]
                .iter()
                .map(|c| {
                    let parts = list(c, what)?;
                    match parts {
                        [name, _pure, args, result] => Ok(moonproof_ir::ir::ContractCircuitSig {
                            name: atom(name, what)?.to_owned(),
                            argument_types: list(args, what)?
                                .iter()
                                .map(type_of)
                                .collect::<Result<_>>()?,
                            result_type: type_of(result)?,
                        }),
                        _ => Err(err(what, format!("bad contract circuit {c}"))),
                    }
                })
                .collect::<Result<_>>()?,
        },
        "tunknown" => TypeDescriptor::Unknown,
        other => match ledger_type(other, items)? {
            Some(t) => t,
            None => return Err(err(what, format!("unknown type `{other}` in {s}"))),
        },
    })
}

/// A ledger state type, printed by its ADT name: `(Map k v)`.
fn ledger_type(head: &str, items: &[Sexp]) -> Result<Option<TypeDescriptor>> {
    let what = "ledger type";
    let arg = |i: usize| -> Result<&Sexp> {
        items
            .get(i)
            .ok_or_else(|| err(what, format!("{head} is missing operand {i}")))
    };
    Ok(Some(match head {
        "__compact_Cell" | "Cell" => TypeDescriptor::Cell {
            of: Box::new(type_of(arg(1)?)?),
        },
        "Counter" => TypeDescriptor::Counter,
        "Set" => TypeDescriptor::Set {
            of: Box::new(type_of(arg(1)?)?),
        },
        "List" => TypeDescriptor::List {
            of: Box::new(type_of(arg(1)?)?),
        },
        "Map" => TypeDescriptor::Map {
            key: Box::new(type_of(arg(1)?)?),
            value: Box::new(type_of(arg(2)?)?),
        },
        "MerkleTree" => TypeDescriptor::MerkleTree {
            depth: nat(arg(1)?, what)?,
            of: Box::new(type_of(arg(2)?)?),
        },
        "HistoricMerkleTree" => TypeDescriptor::HistoricMerkleTree {
            depth: nat(arg(1)?, what)?,
            of: Box::new(type_of(arg(2)?)?),
        },
        _ => return Ok(None),
    }))
}

fn strip_alias(t: &TypeDescriptor) -> &TypeDescriptor {
    match t {
        TypeDescriptor::Alias { of, .. } => strip_alias(of),
        other => other,
    }
}

/// The element types of a tuple or vector value, `len` of them.
fn element_types(t: &TypeDescriptor) -> Option<Vec<TypeDescriptor>> {
    match strip_alias(t) {
        TypeDescriptor::Tuple { types } => Some(types.clone()),
        TypeDescriptor::Vector { length, elt_type } => {
            Some(vec![(**elt_type).clone(); *length as usize])
        }
        TypeDescriptor::Bytes { length } => Some(vec![byte_type(); *length as usize]),
        _ => None,
    }
}

// ===========================================================================
// Program structure
// ===========================================================================

#[derive(Clone)]
enum FnKind {
    Circuit { uniq: u64 },
    Native { uniq: u64 },
    Witness,
}

#[derive(Clone)]
struct FnInfo {
    /// The name `MoonIr` calls it by.
    name: String,
    kind: FnKind,
    params: Vec<TypeDescriptor>,
    result: TypeDescriptor,
}

struct LedgerField {
    name: String,
}

/// The parts of the printed program a lift needs.
struct TypedProgram<'a> {
    kernels: Vec<String>,
    fields: FxHashMap<String, LedgerField>,
    constructor: (Vec<(String, TypeDescriptor)>, &'a Sexp),
    /// `(circuit|native|witness id (args) type [body])`, in order.
    functions: Vec<&'a [Sexp]>,
}

fn read_args(s: &Sexp, what: &str) -> Result<Vec<(String, TypeDescriptor)>> {
    list(s, what)?
        .iter()
        .map(|a| match list(a, what)? {
            [id, ty] => Ok((atom(id, what)?.to_owned(), type_of(ty)?)),
            _ => Err(err(what, format!("bad argument {a}"))),
        })
        .collect()
}

fn collect_ledger_fields(s: &Sexp, out: &mut FxHashMap<String, LedgerField>) -> Result<()> {
    let items = list(s, "public ledger")?;
    // A binding is `(id (path...) type)`; anything else is a nested array.
    if let [Sexp::Atom(id), Sexp::List(_), Sexp::List(_)] = items
        && id.starts_with('%')
    {
        out.insert(
            id.clone(),
            LedgerField {
                name: typed_base(id).to_owned(),
            },
        );
        return Ok(());
    }
    for item in items {
        collect_ledger_fields(item, out)?;
    }
    Ok(())
}

fn read_program(p: &Sexp) -> Result<TypedProgram<'_>> {
    let what = "typed program";
    let items = list(p, what)?;
    if items.first().and_then(Sexp::as_atom) != Some("program") {
        return Err(err(what, "does not start with `program`"));
    }
    let mut kernels = Vec::new();
    let mut fields = FxHashMap::default();
    let mut constructor = None;
    let mut functions = Vec::new();
    for pelt in &items[1..] {
        let parts = list(pelt, what)?;
        match pelt.head() {
            Some("type-descriptors" | "export-typedef") => {}
            Some("kernel-declaration") => {
                for binding in &parts[1..] {
                    let b = list(binding, what)?;
                    kernels.push(atom(&b[0], what)?.to_owned());
                }
            }
            Some("public-ledger-declaration") => {
                let [_, array, ctor] = parts else {
                    return Err(err(what, "public-ledger-declaration shape"));
                };
                collect_ledger_fields(array, &mut fields)?;
                let c = list(ctor, what)?;
                match c {
                    [head, args, body] if head.as_atom() == Some("constructor") => {
                        constructor = Some((read_args(args, what)?, body));
                    }
                    _ => return Err(err(what, format!("constructor shape {ctor}"))),
                }
            }
            Some("circuit" | "native" | "witness") => functions.push(parts),
            other => return Err(err(what, format!("unknown program element {other:?}"))),
        }
    }
    Ok(TypedProgram {
        kernels,
        fields,
        constructor: constructor.ok_or_else(|| err(what, "no constructor"))?,
        functions,
    })
}

// ===========================================================================
// JS harvest: binders and ledger operations, in traversal order
// ===========================================================================

/// What a ledger operation is matched by. Operations on one field keep
/// their order in both outputs; the operation's name comes from the
/// typed tree, since the JS spells only its VM ops.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum OpKey {
    Field(String),
    Kernel,
    Emit(u32, u32),
}

#[derive(Default)]
struct Harvest {
    binders: Vec<String>,
    ops: FxHashMap<OpKey, VecDeque<Expression>>,
}

impl Harvest {
    fn stmt(&mut self, s: &Statement) {
        match s {
            Statement::Seq { items } => items.iter().for_each(|i| self.stmt(i)),
            Statement::If { cond, then, r#else } => {
                self.expr(cond);
                self.stmt(then);
                if let Some(e) = r#else {
                    self.stmt(e);
                }
            }
            Statement::Const { binding, value } => {
                self.binders.push(binding.name.clone());
                self.expr(value);
            }
            Statement::ConstDestructure { bindings } => {
                self.binders.extend(bindings.iter().map(|b| b.name.clone()));
            }
            Statement::Expr { value } => self.expr(value),
            Statement::Unimplemented | Statement::Noop => {}
        }
    }

    fn function(&mut self, f: &RuntimeValue) {
        if f.get("kind").and_then(RuntimeValue::as_str) != Some("lambda") {
            return;
        }
        if let Some(args) = f.get("arguments").and_then(RuntimeValue::as_array) {
            for a in args {
                if let Some(n) = a.get("name").and_then(RuntimeValue::as_str) {
                    self.binders.push(n.to_owned());
                }
            }
        }
        if let Some(body) = f.get("body").and_then(crate::value_encode::value_to_stmt) {
            self.stmt(&body);
        }
    }

    fn rv_expr(&mut self, v: &RuntimeValue) {
        if let Some(e) = v.get("value").and_then(value_to_expr) {
            self.expr(&e);
        }
    }

    fn expr(&mut self, e: &Expression) {
        match e {
            Expression::AdtOp(inv) => {
                let key = if inv.adt == "Kernel" {
                    OpKey::Kernel
                } else {
                    OpKey::Field(inv.field.clone().unwrap_or_default())
                };
                self.ops.entry(key).or_default().push_back(e.clone());
            }
            Expression::Emit {
                event_version,
                event_tag,
                ..
            } => {
                self.ops
                    .entry(OpKey::Emit(*event_version, *event_tag))
                    .or_default()
                    .push_back(e.clone());
            }
            Expression::Map {
                function,
                arguments,
                ..
            } => {
                self.function(function);
                for a in arguments {
                    self.rv_expr(a);
                }
            }
            Expression::Fold {
                function,
                initial,
                arguments,
                ..
            } => {
                self.function(function);
                self.rv_expr(initial);
                for a in arguments {
                    self.rv_expr(a);
                }
            }
            Expression::ContractCall {
                address, arguments, ..
            } => {
                self.expr(address);
                for a in arguments {
                    self.expr(a);
                }
            }
            other => visit_expr_children(other, &mut |c| self.expr(c)),
        }
    }
}

// ===========================================================================
// Body conversion
// ===========================================================================

struct Ctx<'p> {
    functions: &'p FxHashMap<String, FnInfo>,
    kernels: &'p [String],
    fields: &'p FxHashMap<String, LedgerField>,
}

struct Body<'p> {
    ctx: &'p Ctx<'p>,
    what: String,
    /// Typed id → (`MoonIr` name, type).
    vars: FxHashMap<String, (String, TypeDescriptor)>,
    js_binders: Vec<String>,
    js_cursor: usize,
    /// JS name → `MoonIr` name, where they differ (parameters).
    renames: FxHashMap<String, String>,
    ops: FxHashMap<OpKey, VecDeque<Expression>>,
}

impl<'p> Body<'p> {
    fn new(ctx: &'p Ctx<'p>, what: String, harvest: Harvest) -> Self {
        Self {
            ctx,
            what,
            vars: FxHashMap::default(),
            js_binders: harvest.binders,
            js_cursor: 0,
            renames: FxHashMap::default(),
            ops: harvest.ops,
        }
    }

    fn fail(&self, detail: impl Into<String>) -> LiftError {
        err(&self.what, detail)
    }

    /// The JS name the printer gave typed binder `id`: the next JS binder
    /// with the same base name.
    fn next_js_binder(&mut self, id: &str) -> Result<String> {
        let base = typed_base(id);
        let found = self.js_binders[self.js_cursor..]
            .iter()
            .position(|n| js_base(n) == base)
            .ok_or_else(|| {
                self.fail(format!(
                    "typed binder {id} has no JS binder named {base}_N after `{}`",
                    self.js_binders
                        .get(self.js_cursor.wrapping_sub(1))
                        .map_or("the start", String::as_str)
                ))
            })?;
        let at = self.js_cursor + found;
        self.js_cursor = at + 1;
        Ok(self.js_binders[at].clone())
    }

    /// Bind typed `id`, named after its JS binder.
    fn bind_local(&mut self, id: &str, ty: TypeDescriptor) -> Result<String> {
        let name = self.next_js_binder(id)?;
        self.vars.insert(id.to_owned(), (name.clone(), ty));
        Ok(name)
    }

    /// Bind a circuit parameter under its source name.
    fn bind_param(&mut self, id: &str, ty: TypeDescriptor) -> Result<String> {
        let js = self.next_js_binder(id)?;
        let name = typed_base(id).to_owned();
        if js != name {
            self.renames.insert(js, name.clone());
        }
        self.vars.insert(id.to_owned(), (name.clone(), ty));
        Ok(name)
    }

    fn finish(self) -> Result<FxHashMap<String, String>> {
        if let Some((key, left)) = self.ops.iter().find(|(_, q)| !q.is_empty()) {
            return Err(err(
                &self.what,
                format!(
                    "the JS has {} more {key:?} operation(s) than the typed tree",
                    left.len()
                ),
            ));
        }
        Ok(self.renames)
    }

    fn stmt(&mut self, s: &Sexp, result: &TypeDescriptor) -> Result<Statement> {
        let items = s.as_list().unwrap_or_default();
        match (s.head(), items.len()) {
            (Some("seq"), _) => {
                let n = items.len() - 1;
                let mut out = Vec::with_capacity(n);
                for (i, item) in items[1..].iter().enumerate() {
                    let expect = if i + 1 == n {
                        result.clone()
                    } else {
                        TypeDescriptor::Unknown
                    };
                    out.push(self.stmt(item, &expect)?);
                }
                Ok(Statement::Seq { items: out })
            }
            (Some("if"), 3 | 4) => {
                let (cond, _) = self.expr(&items[1], Some(&TypeDescriptor::Boolean))?;
                let then = Box::new(self.stmt(&items[2], result)?);
                let r#else = match items.get(3) {
                    Some(e) => Some(Box::new(self.stmt(e, result)?)),
                    None => None,
                };
                Ok(Statement::If { cond, then, r#else })
            }
            (Some("const"), 3) => {
                let binding = list(&items[1], &self.what)?;
                let [id, ty] = binding else {
                    return Err(self.fail(format!("bad const binding {}", items[1])));
                };
                let id = atom(id, &self.what)?;
                let ty = type_of(ty)?;
                // The printer names the binder before its value, and a typed
                // id is never in scope in its own initializer.
                let name = self.bind_local(id, ty.clone())?;
                let (value, _) = self.expr(&items[2], Some(&ty))?;
                Ok(Statement::Const {
                    binding: BindingTarget {
                        name,
                        binding_type: ty,
                    },
                    value,
                })
            }
            (Some("const"), 2) => {
                let mut bindings = Vec::new();
                for b in list(&items[1], &self.what)? {
                    let [id, ty] = list(b, &self.what)? else {
                        return Err(self.fail(format!("bad const declaration {b}")));
                    };
                    let ty = type_of(ty)?;
                    let name = self.bind_local(atom(id, &self.what)?, ty.clone())?;
                    bindings.push(BindingTarget {
                        name,
                        binding_type: ty,
                    });
                }
                Ok(Statement::ConstDestructure { bindings })
            }
            _ => {
                let expect = (!matches!(result, TypeDescriptor::Unknown)).then_some(result);
                let (value, _) = self.expr(s, expect)?;
                Ok(Statement::Expr { value })
            }
        }
    }

    fn exprs(&mut self, items: &[Sexp], expect: &[TypeDescriptor]) -> Result<Vec<Expression>> {
        items
            .iter()
            .enumerate()
            .map(|(i, e)| self.expr(e, expect.get(i)).map(|(e, _)| e))
            .collect()
    }

    fn literal(
        &self,
        s: &Sexp,
        expect: Option<&TypeDescriptor>,
    ) -> Result<(Expression, TypeDescriptor)> {
        Ok(match s {
            Sexp::Bool(b) => (
                Expression::Literal {
                    value: RuntimeValue::Bool(*b),
                },
                TypeDescriptor::Boolean,
            ),
            Sexp::Bytes(b) => (
                Expression::Literal {
                    value: RuntimeValue::Bytes(b.clone()),
                },
                TypeDescriptor::Bytes {
                    length: u32::try_from(b.len())
                        .map_err(|_| self.fail("byte literal too long"))?,
                },
            ),
            Sexp::Atom(a) => {
                let n: IntLit = a
                    .parse()
                    .map_err(|_| self.fail(format!("unbound identifier or bad literal `{a}`")))?;
                let value = match n.as_i128() {
                    Some(i) => RuntimeValue::Int(i),
                    None => RuntimeValue::String(a.clone()),
                };
                let ty = expect.cloned().unwrap_or_else(|| uint(n));
                (Expression::Literal { value }, ty)
            }
            Sexp::Str(t) => (
                Expression::Literal {
                    value: RuntimeValue::String(t.clone()),
                },
                TypeDescriptor::Opaque {
                    ts_type: "string".to_owned(),
                },
            ),
            Sexp::List(_) => return Err(self.fail(format!("not a literal: {s}"))),
        })
    }

    fn is_literal(s: &Sexp) -> bool {
        match s {
            Sexp::Atom(a) => !a.starts_with('%'),
            Sexp::Bool(_) | Sexp::Bytes(_) | Sexp::Str(_) => true,
            Sexp::List(_) => false,
        }
    }

    /// Two operands of one type: synthesize the non-literal side first.
    fn operands(
        &mut self,
        l: &Sexp,
        r: &Sexp,
        expect: Option<&TypeDescriptor>,
    ) -> Result<(Expression, Expression, TypeDescriptor)> {
        if expect.is_some() {
            let (le, lt) = self.expr(l, expect)?;
            let (re, _) = self.expr(r, Some(&lt))?;
            return Ok((le, re, lt));
        }
        if Self::is_literal(l) && !Self::is_literal(r) {
            let (re, rt) = self.expr(r, None)?;
            let (le, _) = self.expr(l, Some(&rt))?;
            Ok((le, re, rt))
        } else {
            let (le, lt) = self.expr(l, None)?;
            let (re, _) = self.expr(r, Some(&lt))?;
            Ok((le, re, lt))
        }
    }

    fn function_ref(&self, id: &str) -> Result<&'p FnInfo> {
        self.ctx
            .functions
            .get(id)
            .ok_or_else(|| self.fail(format!("call of unknown function {id}")))
    }

    #[expect(clippy::too_many_lines, reason = "one arm per printed expression form")]
    fn expr(
        &mut self,
        form: &Sexp,
        expect: Option<&TypeDescriptor>,
    ) -> Result<(Expression, TypeDescriptor)> {
        let items = match form {
            Sexp::Atom(a) if a.starts_with('%') => {
                let (name, ty) = self
                    .vars
                    .get(a.as_str())
                    .ok_or_else(|| self.fail(format!("unbound variable {a}")))?;
                return Ok((Expression::Var { name: name.clone() }, ty.clone()));
            }
            Sexp::List(items) if !items.is_empty() => items.as_slice(),
            _ => return self.literal(form, expect),
        };
        let head = atom(&items[0], &self.what)?;
        let arg = |i: usize| -> Result<&Sexp> {
            items.get(i).ok_or_else(|| {
                err(
                    "typed expression",
                    format!("{head} is missing operand {i}: {form}"),
                )
            })
        };
        let bx = Box::new;
        Ok(match head {
            "default" => {
                let ty = type_of(arg(1)?)?;
                (
                    Expression::Default {
                        of_type: ty.clone(),
                    },
                    ty,
                )
            }
            "if" => {
                let (cond, _) = self.expr(arg(1)?, Some(&TypeDescriptor::Boolean))?;
                let (then, ty) = self.expr(arg(2)?, expect)?;
                let (r#else, _) = self.expr(arg(3)?, Some(&ty))?;
                (
                    Expression::If {
                        cond: bx(cond),
                        then: bx(then),
                        r#else: bx(r#else),
                    },
                    ty,
                )
            }
            "elt-ref" => {
                let (value, vt) = self.expr(arg(1)?, None)?;
                let field = atom(arg(2)?, &self.what)?.to_owned();
                let index = nat(arg(3)?, &self.what)?;
                let ty = match strip_alias(&vt) {
                    TypeDescriptor::Struct { elements, .. } => elements
                        .iter()
                        .find(|e| e.name == field)
                        .map(|e| e.field_type.clone())
                        .ok_or_else(|| self.fail(format!("struct has no field {field}")))?,
                    other => return Err(self.fail(format!("elt-ref of a non-struct {other:?}"))),
                };
                (
                    Expression::EltRef {
                        value: bx(value),
                        field,
                        index,
                    },
                    ty,
                )
            }
            "enum-ref" => {
                let ty = type_of(arg(1)?)?;
                (
                    Expression::EnumRef {
                        of_type: ty.clone(),
                        variant: atom(arg(2)?, &self.what)?.to_owned(),
                    },
                    ty,
                )
            }
            "tuple" | "vector" => self.tuple(head == "vector", &items[1..], expect)?,
            "tuple-ref" => {
                let (value, vt) = self.expr(arg(1)?, None)?;
                let index = nat(arg(2)?, &self.what)?;
                let i = index.as_u32().unwrap_or(u32::MAX) as usize;
                let ty = element_types(&vt)
                    .and_then(|ts| ts.get(i).cloned())
                    .ok_or_else(|| self.fail(format!("tuple-ref {i} of {vt:?}")))?;
                (
                    Expression::TupleRef {
                        value: bx(value),
                        index,
                    },
                    ty,
                )
            }
            "tuple-slice" => {
                let (value, vt) = self.expr(arg(1)?, None)?;
                let start = nat(arg(2)?, &self.what)?;
                let length = nat(arg(3)?, &self.what)?;
                let ty = slice_type(&vt, &start, &length)
                    .ok_or_else(|| self.fail(format!("tuple-slice of {vt:?}")))?;
                (
                    Expression::TupleSlice {
                        value: bx(value),
                        start,
                        length,
                        result_type: vt,
                    },
                    ty,
                )
            }
            "vector-ref" | "bytes-ref" => {
                let (value, vt) = self.expr(arg(1)?, None)?;
                let (index, _) = self.expr(arg(2)?, None)?;
                let ty = if head == "bytes-ref" {
                    byte_type()
                } else {
                    match strip_alias(&vt) {
                        TypeDescriptor::Vector { elt_type, .. } => (**elt_type).clone(),
                        other => return Err(self.fail(format!("vector-ref of {other:?}"))),
                    }
                };
                let (value, index) = (bx(value), bx(index));
                let e = if head == "bytes-ref" {
                    Expression::BytesRef {
                        value,
                        index,
                        result_type: vt,
                    }
                } else {
                    Expression::VectorRef {
                        value,
                        index,
                        result_type: vt,
                    }
                };
                (e, ty)
            }
            "vector-slice" | "bytes-slice" => {
                let (value, vt) = self.expr(arg(1)?, None)?;
                let (start, _) = self.expr(arg(2)?, None)?;
                let length = nat(arg(3)?, &self.what)?;
                let n = length.as_u32().ok_or_else(|| self.fail("slice length"))?;
                let ty = if head == "bytes-slice" {
                    TypeDescriptor::Bytes { length: n }
                } else {
                    match strip_alias(&vt) {
                        TypeDescriptor::Vector { elt_type, .. } => TypeDescriptor::Vector {
                            length: n,
                            elt_type: elt_type.clone(),
                        },
                        other => return Err(self.fail(format!("vector-slice of {other:?}"))),
                    }
                };
                let (value, start) = (bx(value), bx(start));
                let e = if head == "bytes-slice" {
                    Expression::BytesSlice {
                        value,
                        start,
                        length,
                        result_type: vt,
                    }
                } else {
                    Expression::VectorSlice {
                        value,
                        start,
                        length,
                        result_type: vt,
                    }
                };
                (e, ty)
            }
            "+" | "-" | "*" => {
                let ty = type_of(arg(1)?)?;
                let (left, _) = self.expr(arg(2)?, Some(&ty))?;
                let (right, _) = self.expr(arg(3)?, Some(&ty))?;
                (
                    Expression::Binop {
                        op: head.to_owned(),
                        bits: None,
                        of_type: Some(ty.clone()),
                        left: bx(left),
                        right: bx(right),
                    },
                    ty,
                )
            }
            "<" | "<=" | ">" | ">=" => {
                let (left, right, _) = self.operands(arg(1)?, arg(2)?, None)?;
                (
                    Expression::Binop {
                        op: head.to_owned(),
                        bits: None,
                        of_type: None,
                        left: bx(left),
                        right: bx(right),
                    },
                    TypeDescriptor::Boolean,
                )
            }
            "==" | "!=" => {
                let (left, right, ty) = self.operands(arg(1)?, arg(2)?, None)?;
                let (left, right, of_type) = (bx(left), bx(right), Some(ty));
                let e = if head == "==" {
                    Expression::Eq {
                        of_type,
                        left,
                        right,
                    }
                } else {
                    Expression::Neq {
                        of_type,
                        left,
                        right,
                    }
                };
                (e, TypeDescriptor::Boolean)
            }
            "and" | "or" => {
                let b = TypeDescriptor::Boolean;
                let (left, _) = self.expr(arg(1)?, Some(&b))?;
                let (right, _) = self.expr(arg(2)?, Some(&b))?;
                let (left, right) = (bx(left), bx(right));
                let e = if head == "and" {
                    Expression::And { left, right }
                } else {
                    Expression::Or { left, right }
                };
                (e, b)
            }
            "not" => {
                let (value, _) = self.expr(arg(1)?, Some(&TypeDescriptor::Boolean))?;
                (
                    Expression::Not { value: bx(value) },
                    TypeDescriptor::Boolean,
                )
            }
            "=" => {
                let id = atom(arg(1)?, &self.what)?;
                let (name, ty) = self
                    .vars
                    .get(id)
                    .cloned()
                    .ok_or_else(|| self.fail(format!("assignment to unbound {id}")))?;
                let (value, _) = self.expr(arg(2)?, Some(&ty))?;
                (
                    Expression::Assign {
                        name,
                        value: bx(value),
                    },
                    ty,
                )
            }
            "call" => {
                let f = self.function_ref(atom(arg(1)?, &self.what)?)?;
                let arguments = self.exprs(&items[2..], &f.params)?;
                let function_uniq = match f.kind {
                    FnKind::Circuit { uniq } | FnKind::Native { uniq } => Some(uniq),
                    FnKind::Witness => None,
                };
                (
                    Expression::Call {
                        function: f.name.clone(),
                        function_uniq,
                        arguments,
                    },
                    f.result.clone(),
                )
            }
            "new" => {
                let ty = type_of(arg(1)?)?;
                let fields: Vec<TypeDescriptor> = match strip_alias(&ty) {
                    TypeDescriptor::Struct { elements, .. } => {
                        elements.iter().map(|e| e.field_type.clone()).collect()
                    }
                    _ => Vec::new(),
                };
                let arguments = self.exprs(&items[2..], &fields)?;
                (
                    Expression::New {
                        of_type: ty.clone(),
                        arguments,
                    },
                    ty,
                )
            }
            "seq" => {
                let count = items.len() - 1;
                let mut out = Vec::with_capacity(count);
                let mut last = unit_type();
                for (i, item) in items[1..].iter().enumerate() {
                    let item_expect = if i + 1 == count { expect } else { None };
                    let (x, t) = self.expr(item, item_expect)?;
                    out.push(x);
                    last = t;
                }
                (Expression::Seq { items: out }, last)
            }
            "assert" => {
                let (cond, _) = self.expr(arg(1)?, Some(&TypeDescriptor::Boolean))?;
                let message = match arg(2)? {
                    Sexp::Str(m) => m.clone(),
                    other => return Err(self.fail(format!("assert message {other}"))),
                };
                (
                    Expression::Assert {
                        cond: bx(cond),
                        message,
                    },
                    unit_type(),
                )
            }
            "field->bytes" => {
                let length = nat_u32(arg(1)?, &self.what)?;
                let ft = field_type(arg(2)?)?;
                let (value, _) = self.expr(arg(3)?, Some(&field_descriptor(ft)))?;
                (
                    Expression::FieldToBytes {
                        length,
                        field_type: Some(ft),
                        value: bx(value),
                    },
                    TypeDescriptor::Bytes { length },
                )
            }
            "cast-from-bytes" => {
                let to = type_of(arg(1)?)?;
                let length = nat_u32(arg(2)?, &self.what)?;
                let (value, _) = self.expr(arg(3)?, Some(&TypeDescriptor::Bytes { length }))?;
                (
                    Expression::CastFromBytes {
                        to: to.clone(),
                        length,
                        value: bx(value),
                    },
                    to,
                )
            }
            "vector->bytes" => {
                let length = nat_u32(arg(1)?, &self.what)?;
                let vt = TypeDescriptor::Vector {
                    length,
                    elt_type: Box::new(byte_type()),
                };
                let (value, _) = self.expr(arg(2)?, Some(&vt))?;
                (
                    Expression::VectorToBytes {
                        length,
                        value: bx(value),
                    },
                    TypeDescriptor::Bytes { length },
                )
            }
            "bytes->vector" => {
                let length = nat_u32(arg(1)?, &self.what)?;
                let (value, _) = self.expr(arg(2)?, Some(&TypeDescriptor::Bytes { length }))?;
                (
                    Expression::BytesToVector {
                        length,
                        value: bx(value),
                    },
                    TypeDescriptor::Vector {
                        length,
                        elt_type: Box::new(byte_type()),
                    },
                )
            }
            "cast-from-enum" | "cast-to-enum" => {
                let to = type_of(arg(1)?)?;
                let from = type_of(arg(2)?)?;
                let (value, _) = self.expr(arg(3)?, Some(&from))?;
                let e = if head == "cast-from-enum" {
                    Expression::CastFromEnum {
                        from,
                        to: to.clone(),
                        value: bx(value),
                    }
                } else {
                    Expression::CastToEnum {
                        from,
                        to: to.clone(),
                        value: bx(value),
                    }
                };
                (e, to)
            }
            "cast-to-field" => {
                let ft = field_type(arg(1)?)?;
                let from = type_of(arg(2)?)?;
                let (value, _) = self.expr(arg(3)?, Some(&from))?;
                (
                    Expression::CastToField {
                        field_type: ft,
                        from,
                        value: bx(value),
                    },
                    field_descriptor(ft),
                )
            }
            "cast-from-field" => {
                let maxval = nat(arg(1)?, &self.what)?;
                let ft = field_type(arg(2)?)?;
                let (value, _) = self.expr(arg(3)?, Some(&field_descriptor(ft)))?;
                (
                    Expression::CastFromField {
                        maxval,
                        field_type: ft,
                        value: bx(value),
                    },
                    uint(maxval),
                )
            }
            "safe-cast" => {
                let to = type_of(arg(1)?)?;
                let from = type_of(arg(2)?)?;
                let (value, _) = self.expr(arg(3)?, Some(&from))?;
                (
                    Expression::SafeCast {
                        to: to.clone(),
                        from,
                        value: bx(value),
                    },
                    to,
                )
            }
            "downcast-unsigned" => {
                let from = nat(arg(1)?, &self.what)?;
                let to = nat(arg(2)?, &self.what)?;
                let (value, _) = self.expr(arg(3)?, Some(&uint(from)))?;
                (
                    Expression::DowncastUnsigned {
                        from_bits: Some(from),
                        to_bits: to,
                        value: bx(value),
                    },
                    uint(to),
                )
            }
            "map" => self.map(&items[1..])?,
            "fold" => self.fold(&items[1..])?,
            "public-ledger" => self.ledger_op(&items[1..], expect)?,
            "emit" => self.emit(&items[1..])?,
            "contract-call" => self.contract_call(&items[1..])?,
            other => return Err(self.fail(format!("unknown expression form `{other}`: {form}"))),
        })
    }

    fn tuple(
        &mut self,
        vector: bool,
        args: &[Sexp],
        expect: Option<&TypeDescriptor>,
    ) -> Result<(Expression, TypeDescriptor)> {
        let expected = expect.and_then(element_types);
        let mut items = Vec::with_capacity(args.len());
        let mut types = Vec::new();
        for a in args {
            if a.head() == Some("spread") {
                let parts = list(a, &self.what)?;
                let [_, n, e] = parts else {
                    return Err(self.fail(format!("bad spread {a}")));
                };
                let length = nat(n, &self.what)?;
                let (value, vt) = self.expr(e, None)?;
                types.extend(
                    element_types(&vt).ok_or_else(|| self.fail(format!("spread of {vt:?}")))?,
                );
                items.push(TupleItem {
                    kind: "spread".to_owned(),
                    length: Some(length),
                    value,
                });
            } else {
                let e = expected.as_ref().and_then(|ts| ts.get(types.len()));
                let (value, t) = self.expr(a, e)?;
                types.push(t);
                items.push(TupleItem {
                    kind: "single".to_owned(),
                    length: None,
                    value,
                });
            }
        }
        let ty = match (vector, expect.map(strip_alias)) {
            (_, Some(t @ (TypeDescriptor::Vector { .. } | TypeDescriptor::Tuple { .. }))) => {
                t.clone()
            }
            (true, _) => TypeDescriptor::Vector {
                length: u32::try_from(types.len()).map_err(|_| self.fail("vector too long"))?,
                elt_type: Box::new(types.first().cloned().unwrap_or(TypeDescriptor::Unknown)),
            },
            (false, _) => TypeDescriptor::Tuple { types },
        };
        let e = if vector {
            Expression::Vector { items }
        } else {
            Expression::Tuple { items }
        };
        Ok((e, ty))
    }

    /// A `map` / `fold` callback: a circuit reference or an inline
    /// circuit, with its parameter and result types.
    fn callback(
        &mut self,
        f: &Sexp,
    ) -> Result<(RuntimeValue, Vec<TypeDescriptor>, TypeDescriptor)> {
        let obj = |pairs: Vec<(&str, RuntimeValue)>| {
            RuntimeValue::Object(pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
        };
        if let Some(id) = f.as_atom() {
            let info = self.function_ref(id)?;
            let mut pairs = vec![
                ("kind", RuntimeValue::String("fref".to_owned())),
                ("name", RuntimeValue::String(info.name.clone())),
            ];
            if let FnKind::Circuit { uniq } = info.kind {
                pairs.push(("uniq", RuntimeValue::Int(i128::from(uniq))));
            }
            return Ok((obj(pairs), info.params.clone(), info.result.clone()));
        }
        let parts = list(f, &self.what)?;
        let [head, args, result, body] = parts else {
            return Err(self.fail(format!("bad callback {f}")));
        };
        if head.as_atom() != Some("circuit") {
            return Err(self.fail(format!("callback is not a circuit: {f}")));
        }
        let args = read_args(args, &self.what)?;
        let result = type_of(result)?;
        let mut arguments = Vec::with_capacity(args.len());
        let mut params = Vec::with_capacity(args.len());
        for (id, ty) in args {
            let name = self.bind_local(&id, ty.clone())?;
            arguments.push(obj(vec![
                ("name", RuntimeValue::String(name)),
                ("type", descriptor_to_value(&ty)),
            ]));
            params.push(ty);
        }
        let body = self.stmt(body, &result)?;
        Ok((
            obj(vec![
                ("kind", RuntimeValue::String("lambda".to_owned())),
                ("arguments", RuntimeValue::Array(arguments)),
                ("result-type", descriptor_to_value(&result)),
                ("body", stmt_to_value(&body)),
            ]),
            params,
            result,
        ))
    }

    fn map_args(
        &mut self,
        args: &[Sexp],
        cast_to: &[TypeDescriptor],
    ) -> Result<(Vec<RuntimeValue>, u32)> {
        let mut out = Vec::with_capacity(args.len());
        let mut length = None;
        for (i, a) in args.iter().enumerate() {
            let (value, ty) = self.expr(a, None)?;
            let n = match strip_alias(&ty) {
                TypeDescriptor::Vector { length, .. } | TypeDescriptor::Bytes { length } => *length,
                TypeDescriptor::Tuple { types } => {
                    u32::try_from(types.len()).map_err(|_| self.fail("tuple too long"))?
                }
                other => return Err(self.fail(format!("map over {other:?}"))),
            };
            length.get_or_insert(n);
            let elt = cast_to.get(i).cloned().unwrap_or(TypeDescriptor::Unknown);
            out.push(RuntimeValue::Object(
                [
                    ("value".to_owned(), expr_to_value(&value)),
                    ("type".to_owned(), descriptor_to_value(&ty)),
                    ("cast-to".to_owned(), descriptor_to_value(&elt)),
                ]
                .into_iter()
                .collect(),
            ));
        }
        Ok((
            out,
            length.ok_or_else(|| self.fail("map with no collection"))?,
        ))
    }

    fn map(&mut self, rest: &[Sexp]) -> Result<(Expression, TypeDescriptor)> {
        let (f, args) = rest.split_first().ok_or_else(|| self.fail("empty map"))?;
        let (function, params, result) = self.callback(f)?;
        let (arguments, length) = self.map_args(args, &params)?;
        Ok((
            Expression::Map {
                length: IntLit::from_u128(u128::from(length)),
                function,
                arguments,
            },
            TypeDescriptor::Vector {
                length,
                elt_type: Box::new(result),
            },
        ))
    }

    fn fold(&mut self, rest: &[Sexp]) -> Result<(Expression, TypeDescriptor)> {
        let [f, init, args @ ..] = rest else {
            return Err(self.fail("fold needs a function and an initial value"));
        };
        let (function, params, result) = self.callback(f)?;
        let (initial, _) = self.expr(init, Some(&result))?;
        let (arguments, length) = self.map_args(args, params.get(1..).unwrap_or_default())?;
        let initial = RuntimeValue::Object(
            [
                ("value".to_owned(), expr_to_value(&initial)),
                ("type".to_owned(), descriptor_to_value(&result)),
            ]
            .into_iter()
            .collect(),
        );
        Ok((
            Expression::Fold {
                length: IntLit::from_u128(u128::from(length)),
                function,
                initial,
                arguments,
            },
            result,
        ))
    }

    fn take_op(&mut self, key: &OpKey) -> Result<Expression> {
        self.ops
            .get_mut(key)
            .and_then(VecDeque::pop_front)
            .ok_or_else(|| {
                self.fail(format!(
                    "the typed tree has a {key:?} operation the JS lacks"
                ))
            })
    }

    fn ledger_op(
        &mut self,
        rest: &[Sexp],
        expect: Option<&TypeDescriptor>,
    ) -> Result<(Expression, TypeDescriptor)> {
        let [field, _path, op, args @ ..] = rest else {
            return Err(self.fail("public-ledger shape"));
        };
        let field = atom(field, &self.what)?;
        let op = atom(op, &self.what)?.to_owned();
        let key = if self.ctx.kernels.iter().any(|k| k == field) {
            OpKey::Kernel
        } else {
            let name = self
                .ctx
                .fields
                .get(field)
                .map(|f| f.name.clone())
                .ok_or_else(|| self.fail(format!("unknown ledger field {field}")))?;
            OpKey::Field(name)
        };
        // Arguments print as variables or constants; every variable must
        // be one this body binds.
        for a in args {
            if let Some(id) = a.as_atom()
                && id.starts_with('%')
                && !self.vars.contains_key(id)
            {
                return Err(self.fail(format!("ledger operation reads unbound {id}")));
            }
        }
        let mut e = self.take_op(&key)?;
        let ty = match &mut e {
            Expression::AdtOp(inv) => {
                inv.operation = op;
                // The typed context states the exact type a read decodes to.
                if let Some(t) = expect
                    && !matches!(t, TypeDescriptor::Unknown)
                    && inv.op_class == "read"
                {
                    inv.result_type = t.clone();
                }
                inv.result_type.clone()
            }
            other => return Err(self.fail(format!("{key:?} harvested as {other:?}"))),
        };
        Ok((e, ty))
    }

    fn emit(&mut self, rest: &[Sexp]) -> Result<(Expression, TypeDescriptor)> {
        let [version, tag, payload] = rest else {
            return Err(self.fail("emit shape"));
        };
        let key = OpKey::Emit(nat_u32(version, &self.what)?, nat_u32(tag, &self.what)?);
        let harvested = self.take_op(&key)?;
        let Expression::Emit {
            event_version,
            event_tag,
            payload_length,
            vm_ops,
            ..
        } = harvested
        else {
            return Err(self.fail(format!("{key:?} harvested as a non-emit")));
        };
        let (payload, _) = self.expr(payload, None)?;
        Ok((
            Expression::Emit {
                event_version,
                event_tag,
                payload_length,
                payload: Box::new(payload),
                vm_ops: read_payload_from_local(vm_ops),
            },
            unit_type(),
        ))
    }

    fn contract_call(&mut self, rest: &[Sexp]) -> Result<(Expression, TypeDescriptor)> {
        let [circuit, address, args @ ..] = rest else {
            return Err(self.fail("contract-call shape"));
        };
        let circuit = atom(circuit, &self.what)?.to_owned();
        let [addr, addr_type] = list(address, &self.what)? else {
            return Err(self.fail(format!("contract-call address {address}")));
        };
        let address_type = type_of(addr_type)?;
        let (address, _) = self.expr(addr, Some(&address_type))?;
        let sig = match &address_type {
            TypeDescriptor::Contract { circuits, .. } => circuits
                .iter()
                .find(|c| c.name == circuit)
                .cloned()
                .ok_or_else(|| self.fail(format!("contract type has no circuit {circuit}")))?,
            other => return Err(self.fail(format!("contract-call on {other:?}"))),
        };
        let arguments = self.exprs(args, &sig.argument_types)?;
        Ok((
            Expression::ContractCall {
                circuit,
                address: Box::new(address),
                address_type,
                arguments,
            },
            sig.result_type,
        ))
    }
}

/// Each immediate child expression of `e`.
fn visit_expr_children<'a>(e: &'a Expression, f: &mut impl FnMut(&'a Expression)) {
    match e {
        Expression::If { cond, then, r#else } => {
            f(cond);
            f(then);
            f(r#else);
        }
        Expression::And { left, right }
        | Expression::Or { left, right }
        | Expression::Eq { left, right, .. }
        | Expression::Neq { left, right, .. }
        | Expression::Binop { left, right, .. }
        | Expression::VectorRef {
            value: left,
            index: right,
            ..
        }
        | Expression::BytesRef {
            value: left,
            index: right,
            ..
        }
        | Expression::VectorSlice {
            value: left,
            start: right,
            ..
        }
        | Expression::BytesSlice {
            value: left,
            start: right,
            ..
        } => {
            f(left);
            f(right);
        }
        Expression::Not { value }
        | Expression::Assert { cond: value, .. }
        | Expression::EltRef { value, .. }
        | Expression::TupleRef { value, .. }
        | Expression::TupleSlice { value, .. }
        | Expression::Assign { value, .. }
        | Expression::FieldToBytes { value, .. }
        | Expression::CastFromBytes { value, .. }
        | Expression::Cast { value, .. }
        | Expression::SafeCast { value, .. }
        | Expression::DowncastUnsigned { value, .. }
        | Expression::CastToField { value, .. }
        | Expression::CastFromField { value, .. }
        | Expression::VectorToBytes { value, .. }
        | Expression::BytesToVector { value, .. }
        | Expression::CastFromEnum { value, .. }
        | Expression::CastToEnum { value, .. }
        | Expression::Emit { payload: value, .. } => f(value),
        Expression::Call {
            arguments: items, ..
        }
        | Expression::New {
            arguments: items, ..
        }
        | Expression::Seq { items } => {
            for item in items {
                f(item);
            }
        }
        Expression::Tuple { items } | Expression::Vector { items } => {
            for item in items {
                f(&item.value);
            }
        }
        _ => {}
    }
}

fn slice_type(vt: &TypeDescriptor, start: &IntLit, length: &IntLit) -> Option<TypeDescriptor> {
    let (s, n) = (start.as_u32()? as usize, length.as_u32()?);
    Some(match strip_alias(vt) {
        TypeDescriptor::Vector { elt_type, .. } => TypeDescriptor::Vector {
            length: n,
            elt_type: elt_type.clone(),
        },
        TypeDescriptor::Tuple { types } => TypeDescriptor::Tuple {
            types: types.get(s..s + n as usize)?.to_vec(),
        },
        _ => return None,
    })
}

/// Point an emit's payload reference at [`EMIT_PAYLOAD_VAR`], so the
/// payload is evaluated once, by the emit itself.
fn read_payload_from_local(mut vm_ops: Vec<VmInstr>) -> Vec<VmInstr> {
    fn walk(v: &mut RuntimeValue) {
        if let RuntimeValue::Object(o) = v {
            if o.get("vm").and_then(RuntimeValue::as_str) == Some("ref") {
                o.insert(
                    "value".to_owned(),
                    expr_to_value(&Expression::Var {
                        name: EMIT_PAYLOAD_VAR.to_owned(),
                    }),
                );
                return;
            }
            o.values_mut().for_each(walk);
        } else if let RuntimeValue::Array(a) = v {
            a.iter_mut().for_each(walk);
        }
    }
    for op in &mut vm_ops {
        op.0.values_mut().for_each(walk);
    }
    vm_ops
}

// ===========================================================================
// Assembly
// ===========================================================================

/// Assemble a [`MoonIr`] from the typed tree, the JS harvest and the
/// contract info.
#[expect(
    clippy::too_many_lines,
    reason = "the top-level pairing of the three outputs"
)]
pub(crate) fn assemble(
    typed: &Sexp,
    parts: JsParts,
    descriptors: &Descriptors,
    info: &ContractInfo,
) -> Result<MoonIr> {
    let program = read_program(typed)?;
    let JsParts {
        methods,
        natives,
        exported_methods,
        ctor,
    } = parts;

    // Pair every typed function with its JS method, in order.
    let mut js = methods.into_iter().peekable();
    let mut paired = Vec::with_capacity(program.functions.len());
    for f in &program.functions {
        let id = atom(&f[1], "typed program")?;
        let base = typed_base(id);
        let m = loop {
            let Some(m) = js.next() else {
                return Err(err("typed program", format!("no JS method for {id}")));
            };
            if js_method_base(&m.method) == base {
                break m;
            }
            if !JS_HELPERS.contains(&js_method_base(&m.method)) {
                return Err(err(
                    "typed program",
                    format!("typed {id} meets JS method {} out of order", m.method),
                ));
            }
        };
        paired.push((*f, m));
    }
    if let Some(m) = js.find(|m| !JS_HELPERS.contains(&js_method_base(&m.method))) {
        return Err(err(
            "typed program",
            format!("JS method {} has no typed function", m.method),
        ));
    }

    // The function table every call resolves through.
    let mut functions = FxHashMap::default();
    for (f, m) in &paired {
        let id = atom(&f[1], "typed program")?.to_owned();
        let args = read_args(&f[2], "typed program")?;
        let result = type_of(&f[3])?;
        let kind = match (f[0].as_atom(), &m.kind) {
            (Some("circuit"), JsMethodKind::Circuit { uniq, .. }) => {
                FnKind::Circuit { uniq: *uniq }
            }
            (Some("native"), JsMethodKind::Native(i)) => FnKind::Native {
                uniq: u64::try_from(*i).expect("native index fits u64"),
            },
            (Some("witness"), JsMethodKind::Other) => FnKind::Witness,
            (kind, _) => {
                return Err(err(
                    "typed program",
                    format!("{id} is a typed {kind:?} but JS method {} is not", m.method),
                ));
            }
        };
        let export = exported_methods
            .get(&m.method)
            .or_else(|| exported_methods.get(&m.name));
        functions.insert(
            id,
            FnInfo {
                name: match (&kind, export) {
                    (FnKind::Circuit { .. }, Some(export)) => export.clone(),
                    _ => m.name.clone(),
                },
                kind,
                params: args.into_iter().map(|(_, t)| t).collect(),
                result,
            },
        );
    }

    let ctx = Ctx {
        functions: &functions,
        kernels: &program.kernels,
        fields: &program.fields,
    };
    let exported: FxHashMap<&str, &CiCircuitSig> =
        info.circuits.iter().map(|c| (c.name.as_str(), c)).collect();

    let mut circuits = Vec::new();
    let mut witnesses = Vec::new();
    for (f, m) in paired {
        let id = atom(&f[1], "typed program")?;
        let args = read_args(&f[2], "typed program")?;
        let result = type_of(&f[3])?;
        match m.kind {
            JsMethodKind::Circuit {
                uniq,
                body: js_body,
                params,
                pure,
            } => {
                let mut harvest = Harvest {
                    binders: params,
                    ..Harvest::default()
                };
                harvest.stmt(&js_body);
                let mut body = Body::new(&ctx, format!("circuit {}", m.name), harvest);
                let mut arguments = Vec::with_capacity(args.len());
                for (aid, ty) in &args {
                    arguments.push(Argument {
                        name: body.bind_param(aid, ty.clone())?,
                        arg_type: ty.clone(),
                    });
                }
                let stmt = f
                    .get(4)
                    .ok_or_else(|| err("typed program", format!("{id} has no body")))?;
                let typed_body = body.stmt(stmt, &result)?;
                let renames = body.finish()?;
                let typed_body = crate::contract::rename_body(typed_body, &renames);
                let export = exported_methods
                    .get(&m.method)
                    .or_else(|| exported_methods.get(&m.name))
                    .cloned();
                let is_exported = export.is_some();
                let name = export.unwrap_or_else(|| m.name.clone());
                if is_exported && let Some(sig) = exported.get(name.as_str()) {
                    check_signature(&name, sig, &arguments, &result)?;
                }
                let proof = is_exported && exported.get(name.as_str()).map_or(!pure, |c| c.proof);
                circuits.push(CircuitBody {
                    internal_name: m.name,
                    name,
                    internal_uniq: Some(uniq),
                    exported: is_exported,
                    pure,
                    proof,
                    arguments,
                    result_type: result,
                    body: typed_body,
                });
            }
            JsMethodKind::Other => witnesses.push(Witness {
                name: m.name,
                arguments: args
                    .iter()
                    .map(|(aid, t)| Argument {
                        name: typed_base(aid).to_owned(),
                        arg_type: t.clone(),
                    })
                    .collect(),
                result_type: result,
            }),
            JsMethodKind::Native(_) => {}
        }
    }

    let constructor = typed_constructor(&ctx, &program, ctor, info)?;

    Ok(MoonIr {
        contracts: info.contract_types(),
        schema_version: moonproof_ir::SCHEMA_VERSION,
        compiler_version: info.compiler_version.clone(),
        language_version: info.language_version.clone(),
        runtime_version: info.runtime_version.clone(),
        ledger: info.ledger.clone(),
        witnesses: if witnesses.is_empty() {
            info.witnesses()
        } else {
            witnesses
        },
        natives: retype_natives(natives, &functions),
        circuits,
        descriptors: descriptors.table(),
        constructor,
        external_contracts: Vec::new(),
        pure_circuits: Vec::new(),
        frontend: None,
        debug_info: None,
        capabilities: None,
        workflows: Vec::new(),
        privacy: None,
        type_roles: indexmap::IndexMap::new(),
    })
}

/// Natives keep the JS table (host symbols, uniqs) with the typed
/// signatures.
fn retype_natives(mut natives: Vec<Native>, functions: &FxHashMap<String, FnInfo>) -> Vec<Native> {
    for f in functions.values() {
        if let FnKind::Native { uniq } = f.kind
            && let Some(n) = natives.iter_mut().find(|n| n.internal_uniq == Some(uniq))
        {
            for (a, t) in n.arguments.iter_mut().zip(&f.params) {
                a.arg_type = t.clone();
            }
            n.result_type = f.result.clone();
        }
    }
    natives
}

fn check_signature(
    name: &str,
    sig: &CiCircuitSig,
    arguments: &[Argument],
    result: &TypeDescriptor,
) -> Result<()> {
    let theirs: Vec<&TypeDescriptor> = sig.arguments.iter().map(|a| &a.arg_type).collect();
    let ours: Vec<&TypeDescriptor> = arguments.iter().map(|a| &a.arg_type).collect();
    if theirs != ours || &sig.result_type != result {
        return Err(err(
            "contract-info",
            format!(
                "circuit {name}: typed signature ({ours:?}) -> {result:?} disagrees with contract-info ({theirs:?}) -> {:?}",
                sig.result_type
            ),
        ));
    }
    Ok(())
}

fn typed_constructor(
    ctx: &Ctx<'_>,
    program: &TypedProgram<'_>,
    ctor: ConstructorParts,
    info: &ContractInfo,
) -> Result<Constructor> {
    let ConstructorParts {
        params,
        init_ops,
        register_operations,
        body: js_body,
    } = ctor;
    let mut harvest = Harvest {
        binders: params,
        ..Harvest::default()
    };
    harvest.stmt(&js_body);
    let mut body = Body::new(ctx, "constructor".to_owned(), harvest);
    let (args, stmt) = &program.constructor;
    let mut arguments = Vec::with_capacity(args.len());
    for (id, ty) in args {
        arguments.push(Argument {
            name: body.bind_param(id, ty.clone())?,
            arg_type: ty.clone(),
        });
    }
    let typed_body = body.stmt(stmt, &unit_type())?;
    let renames = body.finish()?;
    let init_ops = init_ops
        .into_iter()
        .map(|mut e| {
            if let Expression::AdtOp(inv) = &mut e {
                rename_inv(inv, &renames);
            }
            e
        })
        .collect();
    Ok(Constructor {
        arguments,
        initial_state: crate::contract::build_initial_state(&info.ledger),
        init_ops,
        register_operations,
        body: crate::contract::rename_body(typed_body, &renames),
    })
}

fn rename_inv(inv: &mut AdtOpInvocation, renames: &FxHashMap<String, String>) {
    let mut e = Expression::AdtOp(inv.clone());
    e = match crate::contract::rename_body(Statement::Expr { value: e }, renames) {
        Statement::Expr { value } => value,
        _ => unreachable!("rename keeps the statement shape"),
    };
    if let Expression::AdtOp(renamed) = e {
        *inv = renamed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_names_match_across_the_two_spellings() {
        assert_eq!(
            typed_base("%#{fields mtlyk9ry6k0fu6rdqj11jnxal-1}.2"),
            "fields"
        );
        assert_eq!(typed_base("%tmp.122"), "tmp");
        assert_eq!(
            typed_base("%_unsafeTransferOwnership.50"),
            "_unsafeTransferOwnership"
        );
        assert_eq!(js_base("tmp_0"), "tmp");
        assert_eq!(js_base("bytes2_0"), "bytes2");
        assert_eq!(
            js_method_base("__unsafeTransferOwnership_0"),
            "_unsafeTransferOwnership"
        );
    }

    #[test]
    fn reads_printed_types() {
        let t = |s: &str| type_of(&crate::sexp::read_all(s).unwrap()[0]).unwrap();
        assert_eq!(
            t("(tvector 4 (tfield (field-native)))"),
            TypeDescriptor::Vector {
                length: 4,
                elt_type: Box::new(TypeDescriptor::Field)
            }
        );
        assert_eq!(
            t("(tfield (field-scalar (curve-jubjub)))"),
            TypeDescriptor::JubjubScalar
        );
        assert_eq!(
            t("(tfield (field-base (curve-jubjub)))"),
            TypeDescriptor::Field
        );
        assert!(matches!(
            t("(tstruct Either (is_left (tboolean)) (left (tbytes 32)) (right (tbytes 32)))"),
            TypeDescriptor::Struct { name, elements } if name == "Either" && elements.len() == 3
        ));
        assert!(matches!(
            t("(HistoricMerkleTree 32 (tbytes 32))"),
            TypeDescriptor::HistoricMerkleTree { .. }
        ));
    }
}
