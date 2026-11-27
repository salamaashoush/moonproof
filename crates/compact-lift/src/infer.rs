//! Bidirectional type-inference pass over lifted circuit bodies, plus a
//! call-graph fixed-point that recovers the signatures of helper
//! circuits (which `contract-info.json` omits — it lists exported
//! circuits only).
//!
//! The TS backend erases types and the `default<T>` abstraction; this
//! pass refills them. Types flow top-down from anchors (circuit
//! argument + result types, struct field types, call signatures, ledger
//! op result types, native catalog) and bottom-up from leaves (literals,
//! `var`s bound by `const`, vm-op `ref` forms that carry a var's
//! descriptor). Where a typed value equals its type's default, the
//! erased literal is rewritten to a `default` node.

use std::collections::HashMap;

use moonproof_runtime_ir::RuntimeValue;
use moonproof_runtime_ir::ir::{
    Expression, FieldType, IntLit, Statement, TupleItem, TypeDescriptor, VmInstr,
};

use crate::contract_info::ContractInfo;
use crate::types;

/// Signature of a callable (circuit / witness / native).
#[derive(Clone)]
pub struct Sig {
    pub args: Vec<TypeDescriptor>,
    pub result: TypeDescriptor,
}

impl Default for Sig {
    fn default() -> Self {
        Self {
            args: Vec::new(),
            result: TypeDescriptor::Unknown,
        }
    }
}

/// What a signature is filed under: a callable's source name, and the
/// `internal-uniq` that tells apart the definitions sharing it.
pub type SigKey = (String, Option<u64>);

/// Callable signatures keyed by source name, plus each lifted native's and
/// each helper circuit's keyed by name and `internal-uniq`. A call site
/// that carries a uniq resolves through those first: the source name alone
/// is ambiguous when one Compact name covers a native per curve or field,
/// or a generic helper per instantiation (`left<ContractAddress,
/// UserAddress>` and `left<Bytes<32>, Bytes<32>>` are both `left`).
#[derive(Default)]
pub struct Sigs(
    pub HashMap<String, Sig>,
    HashMap<(String, u64), Sig>,
    HashMap<(String, u64), Sig>,
);

const UNKNOWN: TypeDescriptor = TypeDescriptor::Unknown;

impl Sigs {
    pub fn from_contract_info(ci: &ContractInfo) -> Self {
        let mut map = HashMap::new();
        for c in &ci.circuits {
            map.insert(
                c.name.clone(),
                Sig {
                    args: c.arguments.iter().map(|a| a.arg_type.clone()).collect(),
                    result: c.result_type.clone(),
                },
            );
        }
        for w in &ci.witnesses {
            map.insert(
                w.name.clone(),
                Sig {
                    args: w.arguments.iter().map(|a| a.arg_type.clone()).collect(),
                    result: w.result_type.clone(),
                },
            );
        }
        let mut s = Self(map, HashMap::new(), HashMap::new());
        s.add_native_catalog();
        s
    }

    /// Register each lifted native's signature under its uniq, from the
    /// catalog entry of the compact-runtime function it calls.
    #[must_use]
    pub fn with_natives(mut self, natives: &[moonproof_runtime_ir::ir::Native]) -> Self {
        for n in natives {
            let host = n.host_symbol.strip_prefix("__compactRuntime.");
            if let (Some(uniq), Some((args, result))) = (
                n.internal_uniq,
                host.and_then(crate::natives::inference_sig),
            ) {
                self.1.insert((n.name.clone(), uniq), Sig { args, result });
            }
        }
        self
    }

    /// Add natives whose result is a struct (looked up by name in the
    /// descriptor table), e.g. `ownPublicKey → ZswapCoinPublicKey`.
    #[must_use]
    pub fn with_struct_natives(mut self, descriptors: &crate::descriptors::Descriptors) -> Self {
        if let Some(zk) = descriptors.find_struct("ZswapCoinPublicKey") {
            self.0.entry("ownPublicKey".to_owned()).or_insert(Sig {
                args: Vec::new(),
                result: zk.clone(),
            });
        }
        self
    }

    /// The Compact stdlib native catalog (signatures fixed by the runtime
    /// version). Both argument and result types are seeded: the result
    /// types the `const` bindings that capture native results, and the
    /// fixed argument types back-propagate to callers (e.g. a value passed
    /// as `createZswapOutput`'s `recipient` is inferred to be `Either`).
    fn add_native_catalog(&mut self) {
        for &name in crate::natives::NAMES {
            if let Some((args, result)) = crate::natives::inference_sig(name) {
                self.0
                    .entry(name.to_owned())
                    .or_insert(Sig { args, result });
            }
        }
    }

    fn get(&self, name: &str) -> Option<&Sig> {
        self.0.get(name)
    }

    /// The signature a call to `name` (with `uniq`, when it carries one)
    /// resolves to.
    pub fn for_call(&self, name: &str, uniq: Option<u64>) -> Option<&Sig> {
        uniq.and_then(|u| {
            let key = (name.to_owned(), u);
            self.2.get(&key).or_else(|| self.1.get(&key))
        })
        .or_else(|| self.get(name))
    }

    fn for_def(&self, c: &CircuitDefRef<'_>) -> Option<&Sig> {
        self.for_call(c.name, c.uniq)
    }

    /// The entry a definition's inferred signature is written to: a
    /// helper's own, by uniq; otherwise the one its name shares.
    fn def_entry(&mut self, c: &CircuitDefRef<'_>) -> &mut Sig {
        match (c.known.is_none(), c.uniq) {
            (true, Some(u)) => self.2.entry((c.name.to_owned(), u)).or_default(),
            _ => self.0.entry(c.name.to_owned()).or_default(),
        }
    }
}

type Env = HashMap<String, TypeDescriptor>;

/// Infer types over a single circuit body with fixed signatures.
pub fn infer_body(
    body: Statement,
    result: &TypeDescriptor,
    args: &[(String, TypeDescriptor)],
    sigs: &Sigs,
) -> Statement {
    let mut env: Env = args.iter().cloned().collect();
    seed_env_from_refs(&body, &mut env);
    // The type each variable a ledger op pushes is written as, for the
    // alias widening below.
    let mut ref_types = Env::default();
    seed_env_from_refs(&body, &mut ref_types);
    let mut inf = Inferrer {
        sigs,
        obs: Vec::new(),
        obs_result: Vec::new(),
        var_obs: Vec::new(),
        assign_types: Vec::new(),
    };
    let mut typed = inf.stmt(body, result, &mut env).0;
    // Back-fill the type of each uninitialized `let t;` destructure from
    // the value later assigned to it (the JS declares the temp before the
    // comma-sequence that assigns it; the fork carries the typed binding).
    let mut assigns: Env = HashMap::new();
    for (name, ty) in inf.assign_types {
        if !matches!(ty, TypeDescriptor::Unknown) {
            assigns.entry(name).or_insert(ty);
        }
    }
    backfill_destructure_types(&mut typed, &assigns);
    // Foreign-field types demanded at use sites, for the alias back-fill
    // below.
    let mut foreign_uses: Env = HashMap::new();
    for (name, ty) in inf.var_obs {
        if foreign_field_of(&ty).is_some() {
            foreign_uses.entry(name).or_insert(ty);
        }
    }
    let retyped = backfill_alias_casts(&mut typed, &foreign_uses);
    // The call-site coercion ran while those aliases still looked like
    // native-field values, so it wrapped their uses too. Now that the
    // binding itself carries the foreign field, that second cast is a
    // no-op — drop it.
    strip_redundant_casts(&mut typed, &retyped);
    widen_ref_aliases(&mut typed, &ref_types);
    typed
}

/// Restore the `Uint` widening compactc erases into a temporary.
///
/// A ledger op that takes a `Uint<128>` gets a `Uint<64>` value through a
/// temp bound to it (`const tmp = amount;`), and pushes the temp as a
/// `Uint<128>` ref. compactc types that temp `Uint<128>` and its value a
/// `safe-cast`; the emit keeps only the alias. Where an alias of a
/// narrower `Uint` is pushed as a wider one, the binding takes the wider
/// type and its value the cast.
fn widen_ref_aliases(s: &mut Statement, ref_types: &Env) {
    match s {
        Statement::Seq { items } => items
            .iter_mut()
            .for_each(|i| widen_ref_aliases(i, ref_types)),
        Statement::If { then, r#else, .. } => {
            widen_ref_aliases(then, ref_types);
            if let Some(e) = r#else {
                widen_ref_aliases(e, ref_types);
            }
        }
        Statement::Const { binding, value } => {
            if !matches!(value, Expression::Var { .. }) {
                return;
            }
            let Some(target) = ref_types.get(&binding.name) else {
                return;
            };
            if !uint_widens(&binding.binding_type, target) {
                return;
            }
            let from = std::mem::replace(&mut binding.binding_type, target.clone());
            let inner = std::mem::replace(
                value,
                Expression::Literal {
                    value: RuntimeValue::Null,
                },
            );
            *value = Expression::SafeCast {
                value: Box::new(inner),
                from,
                to: target.clone(),
            };
        }
        _ => {}
    }
}

/// Whether `to` is a `Uint` with a larger bound than the `Uint` `from`.
fn uint_widens(from: &TypeDescriptor, to: &TypeDescriptor) -> bool {
    match (from, to) {
        (TypeDescriptor::Uint { maxval: a, .. }, TypeDescriptor::Uint { maxval: b, .. }) => {
            a.0 < b.0
        }
        _ => false,
    }
}

/// Remove `cast-to-field` wrappers around variables already bound at
/// that field.
fn strip_redundant_casts(s: &mut Statement, retyped: &HashMap<String, FieldType>) {
    fn fix_expr(e: &mut Expression, retyped: &HashMap<String, FieldType>) {
        if let Expression::CastToField {
            field_type, value, ..
        } = e
            && let Expression::Var { name } = value.as_ref()
            && retyped.get(name) == Some(field_type)
        {
            *e = (**value).clone();
            return;
        }
        for child in child_exprs_mut(e) {
            fix_expr(child, retyped);
        }
    }
    if retyped.is_empty() {
        return;
    }
    match s {
        Statement::Seq { items } => items
            .iter_mut()
            .for_each(|i| strip_redundant_casts(i, retyped)),
        Statement::If { cond, then, r#else } => {
            fix_expr(cond, retyped);
            strip_redundant_casts(then, retyped);
            if let Some(e) = r#else {
                strip_redundant_casts(e, retyped);
            }
        }
        Statement::Const { value, .. } | Statement::Expr { value } => fix_expr(value, retyped),
        _ => {}
    }
}

/// Restore the `x as JubjubScalar` casts compactc erases.
///
/// The emit drops the cast but still writes the binding it produced, so
/// an erased cast shows up as a redundant alias — `const c_0 =
/// cNative_0;` — that would otherwise have no reason to exist. Where
/// such an alias is later used somewhere a foreign field is required,
/// that use is the evidence of the cast, and the binding takes the
/// foreign field's type with a `cast-to-field` around its value.
///
/// Only bare-`Var` values qualify. A binding whose value does real work
/// (a field projection, a call) is a genuine binding, and its own cast —
/// if any — belongs at the use site, which the call-argument coercion
/// already handles.
fn backfill_alias_casts(s: &mut Statement, foreign_uses: &Env) -> HashMap<String, FieldType> {
    fn walk(s: &mut Statement, foreign_uses: &Env, out: &mut HashMap<String, FieldType>) {
        match s {
            Statement::Seq { items } => items.iter_mut().for_each(|i| walk(i, foreign_uses, out)),
            Statement::If { then, r#else, .. } => {
                walk(then, foreign_uses, out);
                if let Some(e) = r#else {
                    walk(e, foreign_uses, out);
                }
            }
            Statement::Const { binding, value } => {
                if !matches!(value, Expression::Var { .. }) {
                    return;
                }
                let Some(target) = foreign_uses.get(&binding.name) else {
                    return;
                };
                let Some(field_type) = foreign_field_of(target) else {
                    return;
                };
                if foreign_field_of(&binding.binding_type).is_some() {
                    return;
                }
                let from = binding.binding_type.clone();
                binding.binding_type = target.clone();
                let inner = std::mem::replace(
                    value,
                    Expression::Literal {
                        value: RuntimeValue::Null,
                    },
                );
                *value = Expression::CastToField {
                    field_type,
                    from,
                    value: Box::new(inner),
                };
                out.insert(binding.name.clone(), field_type);
            }
            _ => {}
        }
    }

    let mut out = HashMap::new();
    walk(s, foreign_uses, &mut out);
    out
}

/// Fill the type of single-binding destructures (lifted from an
/// uninitialized `let t;`) whose value is assigned later in the body.
fn backfill_destructure_types(s: &mut Statement, assigns: &Env) {
    match s {
        Statement::Seq { items } => items
            .iter_mut()
            .for_each(|i| backfill_destructure_types(i, assigns)),
        Statement::If { then, r#else, .. } => {
            backfill_destructure_types(then, assigns);
            if let Some(e) = r#else {
                backfill_destructure_types(e, assigns);
            }
        }
        Statement::ConstDestructure { bindings } => {
            for b in bindings {
                if matches!(b.binding_type, TypeDescriptor::Unknown)
                    && let Some(t) = assigns.get(&b.name)
                {
                    b.binding_type = t.clone();
                }
            }
        }
        _ => {}
    }
}

/// A circuit awaiting signature inference.
pub struct CircuitDef {
    pub name: String,
    /// The `internal-uniq` its call sites name it by; `None` for the
    /// constructor.
    pub uniq: Option<u64>,
    pub params: Vec<String>,
    pub body: Statement,
    /// Result type when known up front (exported circuits from
    /// contract-info); `None` for helpers.
    pub known: Option<Sig>,
}

/// Borrowed view of a circuit awaiting signature inference — lets
/// `contract::assemble` run the fixed-point without cloning every circuit's
/// `Statement` AST.
pub(crate) struct CircuitDefRef<'a> {
    pub name: &'a str,
    pub uniq: Option<u64>,
    pub params: &'a [String],
    pub body: &'a Statement,
    pub known: Option<&'a Sig>,
}

impl CircuitDefRef<'_> {
    fn key(&self) -> SigKey {
        (self.name.to_owned(), self.uniq)
    }

    /// The keys its call sites file observations under: its own, and the
    /// bare name a call without a uniq (a fold's function reference) uses.
    fn observed_keys(&self) -> impl Iterator<Item = SigKey> + '_ {
        std::iter::once(self.key()).chain(self.uniq.map(|_| (self.name.to_owned(), None)))
    }
}

/// Call-graph fixed-point: starting from the exported-circuit + witness +
/// native signatures, repeatedly infer every body, propagating result
/// types (bottom-up from the body) and argument types (from call sites +
/// vm-op ref anchors) until the signature table stops changing.
pub fn infer_signatures(circuits: &[CircuitDef], sigs: Sigs) -> Sigs {
    let refs: Vec<CircuitDefRef<'_>> = circuits
        .iter()
        .map(|c| CircuitDefRef {
            name: &c.name,
            uniq: c.uniq,
            params: &c.params,
            body: &c.body,
            known: c.known.as_ref(),
        })
        .collect();
    infer_signatures_borrowed(&refs, sigs)
}

pub(crate) fn infer_signatures_borrowed(circuits: &[CircuitDefRef<'_>], mut sigs: Sigs) -> Sigs {
    // Ref-anchored type seeds (`{vm:"ref", type:T, value:var(P)}` ⇒ P:T)
    // depend only on each body, which is constant across fixed-point
    // iterations — compute them once instead of re-walking + re-parsing
    // every vm-op `type` (a serde round-trip) on each of the ≤16 passes.
    let ref_seeds: Vec<Vec<(String, TypeDescriptor)>> = circuits
        .iter()
        .map(|c| {
            let mut e = Env::default();
            seed_env_from_refs(c.body, &mut e);
            e.into_iter().collect()
        })
        .collect();
    // A local's type as its uses expect it, from the previous pass: lets a
    // binding whose type only its later use reveals (a helper's result
    // passed to a typed call) hand that type to the call that produces it.
    let mut local_hints: HashMap<SigKey, Env> = HashMap::new();
    for _ in 0..16 {
        let obs = observe_pass(circuits, &sigs, &ref_seeds, &local_hints);
        let mut changed = apply_call_observations(circuits, &mut sigs, &obs);
        changed |= apply_use_sites(circuits, &mut sigs, &ref_seeds, &obs);
        changed |= update_local_hints(&obs.var_uses, &mut local_hints);
        if !changed {
            break;
        }
    }
    sigs
}

#[derive(Default)]
struct PassObservations {
    callsites: HashMap<SigKey, Vec<Vec<TypeDescriptor>>>,
    results: HashMap<SigKey, TypeDescriptor>,
    result_obs: HashMap<SigKey, Vec<TypeDescriptor>>,
    // (circuit, param-var) -> expected types observed at use sites.
    var_uses: HashMap<(SigKey, String), Vec<TypeDescriptor>>,
}

fn observe_pass(
    circuits: &[CircuitDefRef<'_>],
    sigs: &Sigs,
    ref_seeds: &[Vec<(String, TypeDescriptor)>],
    local_hints: &HashMap<SigKey, Env>,
) -> PassObservations {
    let mut obs = PassObservations::default();
    for (ci, c) in circuits.iter().enumerate() {
        let arg_types = sigs.for_def(c).map_or_else(
            || vec![UNKNOWN; c.params.len()],
            |s| {
                let mut a = s.args.clone();
                a.resize(c.params.len(), UNKNOWN);
                a
            },
        );
        let mut env: Env = c.params.iter().cloned().zip(arg_types).collect();
        // Params take priority over ref seeds (`or_insert`), matching
        // the original in-loop `seed_env_from_refs(&body, &mut env)`
        // where params were already present.
        for (name, td) in &ref_seeds[ci] {
            env.entry(name.clone()).or_insert_with(|| td.clone());
        }
        if let Some(hints) = local_hints.get(&c.key()) {
            for (name, td) in hints {
                env.entry(name.clone()).or_insert_with(|| td.clone());
            }
        }

        let result_expect = sigs.for_def(c).map_or(UNKNOWN, |s| s.result.clone());
        let mut inf = Inferrer {
            sigs,
            obs: Vec::new(),
            obs_result: Vec::new(),
            var_obs: Vec::new(),
            assign_types: Vec::new(),
        };
        let (_, rty) = inf.infer_stmt_collect(c.body.clone(), &result_expect, &mut env);
        obs.results.insert(c.key(), rty);
        for (callee, atypes) in inf.obs {
            obs.callsites.entry(callee).or_default().push(atypes);
        }
        for (callee, rt) in inf.obs_result {
            obs.result_obs.entry(callee).or_default().push(rt);
        }
        for (var, t) in inf.var_obs {
            obs.var_uses.entry((c.key(), var)).or_default().push(t);
        }
    }
    obs
}

fn apply_call_observations(
    circuits: &[CircuitDefRef<'_>],
    sigs: &mut Sigs,
    obs: &PassObservations,
) -> bool {
    let mut changed = false;
    for c in circuits {
        // Result type: helpers learn it from their body; exported
        // circuits keep their contract-info result.
        if c.known.is_none() {
            let body_rty = obs.results.get(&c.key()).cloned().unwrap_or(UNKNOWN);
            let caller_rty = c
                .observed_keys()
                .filter_map(|k| obs.result_obs.get(&k))
                .flatten()
                .find(|t| !matches!(t, TypeDescriptor::Unknown))
                .cloned()
                .unwrap_or(UNKNOWN);
            let rty = pick_type(body_rty, caller_rty);
            if !matches!(rty, TypeDescriptor::Unknown) {
                let entry = sigs.def_entry(c);
                if type_differs(&entry.result, &rty) {
                    entry.result = rty;
                    changed = true;
                }
            }
        }
        // Argument types: merge observations across call sites.
        let arglists: Vec<Vec<TypeDescriptor>> = c
            .observed_keys()
            .filter_map(|k| obs.callsites.get(&k))
            .flatten()
            .cloned()
            .collect();
        if !arglists.is_empty() {
            let merged = merge_positional(&arglists, c.params.len());
            let entry = sigs.def_entry(c);
            if entry.args.len() != merged.len() {
                entry.args = vec![UNKNOWN; c.params.len()];
            }
            for (i, t) in merged.into_iter().enumerate() {
                if !matches!(t, TypeDescriptor::Unknown)
                    && c.known.is_none()
                    && type_differs(&entry.args[i], &t)
                {
                    entry.args[i] = t;
                    changed = true;
                }
            }
        }
    }
    changed
}

fn apply_use_sites(
    circuits: &[CircuitDefRef<'_>],
    sigs: &mut Sigs,
    ref_seeds: &[Vec<(String, TypeDescriptor)>],
    obs: &PassObservations,
) -> bool {
    let mut changed = false;
    // Parameter types from use sites (param Var passed to a typed
    // position) — a strictly lower-priority fallback that fills only
    // params the call-site merge and ref anchors left `Unknown`. A
    // use site is often a coercion target (e.g. a `Uint<64>` argument
    // flowing into a `Uint<128>` struct field), so it must never
    // override a type a caller or ledger op already pinned.
    for (ci, c) in circuits.iter().enumerate() {
        if c.known.is_some() {
            continue;
        }
        for (i, pname) in c.params.iter().enumerate() {
            let key = (c.key(), pname.clone());
            // A parameter whose only typed use is a ledger write
            // (a vm-op `ref`) learns its type from that anchor; the
            // constructor, which has no callers, relies on this.
            let used = obs
                .var_uses
                .get(&key)
                .and_then(|v| v.iter().find(|t| !matches!(t, TypeDescriptor::Unknown)));
            let anchored = || {
                ref_seeds[ci]
                    .iter()
                    .find(|(name, _)| name == pname)
                    .map(|(_, t)| t)
            };
            if let Some(t) = used.or_else(anchored) {
                let entry = sigs.def_entry(c);
                if entry.args.len() < c.params.len() {
                    entry.args.resize(c.params.len(), UNKNOWN);
                }
                if matches!(entry.args[i], TypeDescriptor::Unknown) {
                    entry.args[i] = t.clone();
                    changed = true;
                }
            }
        }
    }
    changed
}

fn update_local_hints(
    var_uses: &HashMap<(SigKey, String), Vec<TypeDescriptor>>,
    local_hints: &mut HashMap<SigKey, Env>,
) -> bool {
    let mut changed = false;
    for ((key, var), types) in var_uses {
        if let Some(t) = types.iter().find(|t| !matches!(t, TypeDescriptor::Unknown)) {
            let hints = local_hints.entry(key.clone()).or_default();
            if !hints.contains_key(var) {
                hints.insert(var.clone(), t.clone());
                changed = true;
            }
        }
    }
    changed
}

fn merge_positional(lists: &[Vec<TypeDescriptor>], arity: usize) -> Vec<TypeDescriptor> {
    let mut out = vec![UNKNOWN; arity];
    for list in lists {
        for (i, t) in list.iter().enumerate() {
            if i < arity
                && matches!(out[i], TypeDescriptor::Unknown)
                && !matches!(t, TypeDescriptor::Unknown)
            {
                out[i] = t.clone();
            }
        }
    }
    out
}

fn type_differs(a: &TypeDescriptor, b: &TypeDescriptor) -> bool {
    // Structural inequality. `TypeDescriptor`'s `Serialize` is injective
    // over its `PartialEq` (no `skip_serializing_if`, `IntLit` renders
    // deterministically from its value), so this is identical to the
    // former `serde_json::to_value(a) != serde_json::to_value(b)` but
    // avoids serializing both sides to a `serde_json::Value` on every
    // signature-table comparison.
    a != b
}

/// Seed `env` from vm-op `ref` forms in the body: a
/// `{vm:"ref", type:T, value:{expr:"var", name:P}}` proves `P : T`.
fn seed_env_from_refs(body: &Statement, env: &mut Env) {
    fn walk_stmt(s: &Statement, env: &mut Env) {
        match s {
            Statement::Seq { items } => items.iter().for_each(|i| walk_stmt(i, env)),
            Statement::If { cond, then, r#else } => {
                walk_expr(cond, env);
                walk_stmt(then, env);
                if let Some(e) = r#else {
                    walk_stmt(e, env);
                }
            }
            Statement::Const { value, .. } | Statement::Expr { value } => walk_expr(value, env),
            _ => {}
        }
    }
    fn walk_expr(e: &Expression, env: &mut Env) {
        if let Expression::AdtOp(inv) = e {
            for instr in &inv.vm_ops {
                scan_ref(&instr_as_value(instr), env);
            }
        }
        for child in child_exprs(e) {
            walk_expr(child, env);
        }
    }
    fn scan_ref(v: &RuntimeValue, env: &mut Env) {
        if let RuntimeValue::Object(map) = v {
            if map.get("vm").and_then(RuntimeValue::as_str) == Some("ref")
                && let (Some(ty), Some(RuntimeValue::Object(val))) =
                    (map.get("type"), map.get("value"))
                && val.get("expr").and_then(RuntimeValue::as_str) == Some("var")
                && let Some(RuntimeValue::String(name)) = val.get("name")
                && let Ok(td) = moonproof_runtime_ir::from_runtime_value::<TypeDescriptor>(ty)
            {
                env.entry(name.clone()).or_insert(td);
            }
            for c in map.values() {
                scan_ref(c, env);
            }
        } else if let RuntimeValue::Array(items) = v {
            for c in items {
                scan_ref(c, env);
            }
        }
    }
    walk_stmt(body, env);
}

fn instr_as_value(instr: &VmInstr) -> RuntimeValue {
    RuntimeValue::Object(instr.0.clone().into_iter().collect())
}

/// Immediate child expressions, for the ref-scan walk.
pub fn child_exprs(e: &Expression) -> Vec<&Expression> {
    match e {
        Expression::If { cond, then, r#else } => vec![cond, then, r#else],
        Expression::And { left, right }
        | Expression::Or { left, right }
        | Expression::Eq { left, right, .. }
        | Expression::Neq { left, right, .. }
        | Expression::Binop { left, right, .. } => vec![left, right],
        Expression::Not { value }
        | Expression::Assert { cond: value, .. }
        | Expression::EltRef { value, .. }
        | Expression::FieldToBytes { value, .. }
        | Expression::CastFromBytes { value, .. }
        | Expression::Cast { value, .. }
        | Expression::SafeCast { value, .. } => vec![value],
        Expression::Call { arguments, .. } | Expression::New { arguments, .. } => {
            arguments.iter().collect()
        }
        Expression::Tuple { items } | Expression::Vector { items } => {
            items.iter().map(|i| &i.value).collect()
        }
        _ => Vec::new(),
    }
}

/// Immediate child expressions, mutably — the rewriting counterpart of
/// [`child_exprs`].
fn child_exprs_mut(e: &mut Expression) -> Vec<&mut Expression> {
    match e {
        Expression::If { cond, then, r#else } => vec![cond, then, r#else],
        Expression::And { left, right }
        | Expression::Or { left, right }
        | Expression::Eq { left, right, .. }
        | Expression::Neq { left, right, .. }
        | Expression::Binop { left, right, .. } => vec![left, right],
        Expression::Not { value }
        | Expression::Assert { cond: value, .. }
        | Expression::EltRef { value, .. }
        | Expression::FieldToBytes { value, .. }
        | Expression::CastFromBytes { value, .. }
        | Expression::Cast { value, .. }
        | Expression::CastToField { value, .. }
        | Expression::CastFromField { value, .. }
        | Expression::SafeCast { value, .. } => vec![value],
        Expression::Call { arguments, .. } | Expression::New { arguments, .. } => {
            arguments.iter_mut().collect()
        }
        Expression::Tuple { items } | Expression::Vector { items } => {
            items.iter_mut().map(|i| &mut i.value).collect()
        }
        _ => Vec::new(),
    }
}

/// Carries the signature table and accumulates call-site observations:
/// `obs` = argument types seen at each call; `obs_result` = the result
/// type expected where a call's value is consumed (lets a helper learn
/// its result type from its callers).
struct Inferrer<'a> {
    sigs: &'a Sigs,
    obs: Vec<(SigKey, Vec<TypeDescriptor>)>,
    obs_result: Vec<(SigKey, TypeDescriptor)>,
    /// `var name → expected type` seen at a typed use site. Lets a
    /// circuit's parameter learn its type from how it is used (e.g.
    /// passed to a call whose parameter type is known).
    var_obs: Vec<(String, TypeDescriptor)>,
    /// `temp name → assigned value type` seen at an `assign` expression.
    /// Back-fills the type of the uninitialized `let t;` destructure that
    /// declared the temp (the compiler types it, the JS does not).
    assign_types: Vec<(String, TypeDescriptor)>,
}

impl Inferrer<'_> {
    fn infer_stmt_collect(
        &mut self,
        body: Statement,
        result: &TypeDescriptor,
        env: &mut Env,
    ) -> (Statement, TypeDescriptor) {
        self.stmt(body, result, env)
    }

    /// Returns the retyped statement and the type of the value it
    /// produces (a circuit body's result is its final statement's value).
    fn stmt(
        &mut self,
        stmt: Statement,
        result: &TypeDescriptor,
        env: &mut Env,
    ) -> (Statement, TypeDescriptor) {
        match stmt {
            Statement::Seq { items } => {
                let n = items.len();
                let mut last_ty = UNKNOWN;
                let items = items
                    .into_iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let expected = if i + 1 == n { result } else { &UNKNOWN };
                        let (s, t) = self.stmt(s, expected, env);
                        if i + 1 == n {
                            last_ty = t;
                        }
                        s
                    })
                    .collect();
                (Statement::Seq { items }, last_ty)
            }
            Statement::If { cond, then, r#else } => {
                let (cond, _) = self.expr(cond, Some(&TypeDescriptor::Boolean), env);
                let (then, tt) = self.stmt(*then, result, &mut env.clone());
                let r#else = r#else.map(|e| Box::new(self.stmt(*e, result, &mut env.clone()).0));
                (
                    Statement::If {
                        cond,
                        then: Box::new(then),
                        r#else,
                    },
                    tt,
                )
            }
            Statement::Const { binding, value } => {
                // A binding pre-seeded from a vm-op `ref` (its later use)
                // anchors the value's expected type — lets a helper call
                // whose result feeds a ledger write learn its result type.
                let seeded = env.get(&binding.name).cloned();
                let (value, vt) = self.expr(value, seeded.as_ref(), env);
                // A foreign-field type seeded from a use site beats the
                // value's own type. compactc erases `x as JubjubScalar`
                // in its JS emit, so the binding's inferred type is the
                // pre-cast one (`Field`); the use site — a native's
                // declared argument — is the only remaining evidence
                // that the value was cast, and it is strictly more
                // specific.
                let ty = pick_type(vt.clone(), seeded.unwrap_or(UNKNOWN));
                // A narrower value bound to a wider integer type is
                // widened with a `safe-cast`, as the compiler does.
                let value = coerce(value, &vt, &ty);
                env.insert(binding.name.clone(), ty.clone());
                (
                    Statement::Const {
                        binding: moonproof_runtime_ir::ir::BindingTarget {
                            name: binding.name,
                            binding_type: ty,
                        },
                        value,
                    },
                    UNKNOWN,
                )
            }
            Statement::Expr { value } => {
                let (value, t) = self.expr(value, Some(result), env);
                (Statement::Expr { value }, t)
            }
            other => (other, UNKNOWN),
        }
    }

    fn expr(
        &mut self,
        expr: Expression,
        expected: Option<&TypeDescriptor>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        match expr {
            Expression::Literal { value } => Self::expr_literal(value, expected),
            Expression::Var { name } => self.expr_var(name, expected, env),
            Expression::EltRef { value, field, .. } => self.elt_ref(value, field, env),
            Expression::New { of_type, arguments } => {
                self.expr_new(of_type, arguments, expected, env)
            }
            Expression::Call {
                function,
                function_uniq,
                arguments,
            } => self.expr_call(function, function_uniq, arguments, expected, env),
            Expression::Eq { left, right, .. } => self.expr_eq(*left, *right, env, false),
            Expression::Neq { left, right, .. } => self.expr_eq(*left, *right, env, true),
            Expression::Assert { cond, message } => self.expr_assert(cond, message, env),
            Expression::Not { value } => self.expr_not(value, env),
            Expression::And { left, right } => {
                let (left, right) = self.bool_operands(*left, *right, env);
                (Expression::And { left, right }, TypeDescriptor::Boolean)
            }
            Expression::Or { left, right } => {
                let (left, right) = self.bool_operands(*left, *right, env);
                (Expression::Or { left, right }, TypeDescriptor::Boolean)
            }
            Expression::If { cond, then, r#else } => {
                self.expr_if(cond, then, r#else, expected, env)
            }
            Expression::Binop {
                op, left, right, ..
            } => self.binop(op, *left, *right, env),
            Expression::Seq { items } => self.expr_seq(items, expected, env),
            Expression::Assign { name, value } => self.expr_assign(name, value, env),
            Expression::Tuple { items } => self.expr_tuple(items, expected, env),
            Expression::FieldToBytes {
                length,
                field_type,
                value,
            } => self.field_to_bytes(length, field_type, value, env),
            Expression::CastFromBytes { to, length, value } => {
                self.cast_from_bytes(to, length, value, env)
            }
            Expression::Fold {
                length,
                function,
                initial,
                arguments,
            } => self.expr_fold(length, function, &initial, arguments, env),
            Expression::Map {
                length,
                function,
                arguments,
            } => self.expr_map(length, function, arguments, env),
            Expression::AdtOp(inv) => {
                let result = inv.result_type.clone();
                (Expression::AdtOp(inv), result)
            }
            Expression::TupleRef { value, index } => self.tuple_ref(value, index, env),
            Expression::BytesToVector { length, value } => self.bytes_to_vector(length, value, env),
            Expression::VectorToBytes { length, value } => self.vector_to_bytes(length, value, env),
            Expression::Vector { items } => self.expr_vector(items, env),
            Expression::BytesSlice {
                value,
                start,
                length,
                ..
            } => self.bytes_slice(value, start, length, env),
            Expression::DowncastUnsigned {
                from_bits,
                to_bits,
                value,
            } => self.downcast_unsigned(from_bits, to_bits, value, env),
            Expression::CastToField {
                field_type,
                from,
                value,
            } => self.cast_to_field(field_type, from, value, env),
            other => {
                let ty = expected.cloned().unwrap_or(UNKNOWN);
                (other, ty)
            }
        }
    }

    fn expr_literal(
        value: RuntimeValue,
        expected: Option<&TypeDescriptor>,
    ) -> (Expression, TypeDescriptor) {
        if let Some(t) = expected
            && let TypeDescriptor::Enum { elements, .. } = types::unwrap_alias(t)
            && let RuntimeValue::Int(i) = value
            && let Ok(idx) = usize::try_from(i)
            && let Some(variant) = elements.get(idx)
        {
            return (
                Expression::EnumRef {
                    of_type: t.clone(),
                    variant: variant.clone(),
                },
                t.clone(),
            );
        }
        let ty = literal_type(&value, expected);
        let lit = Expression::Literal { value };
        if let Some(t) = expected
            && types::is_composite(t)
            && types::is_default(&lit, t)
        {
            return (types::default_node(t), t.clone());
        }
        (lit, ty)
    }

    fn expr_var(
        &mut self,
        name: String,
        expected: Option<&TypeDescriptor>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        // Record the expected type so a parameter can learn its
        // type from this use site.
        if let Some(t) = expected
            && !matches!(t, TypeDescriptor::Unknown)
        {
            self.var_obs.push((name.clone(), t.clone()));
        }
        let ty = pick_type(
            env.get(&name).cloned().unwrap_or(UNKNOWN),
            expected.cloned().unwrap_or(UNKNOWN),
        );
        (Expression::Var { name }, ty)
    }

    fn elt_ref(
        &mut self,
        value: Box<Expression>,
        field: String,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let (value, obj_ty) = self.expr(*value, None, env);
        let (index, field_ty) = struct_field(&obj_ty, &field);
        (
            Expression::EltRef {
                value: Box::new(value),
                field,
                index,
            },
            field_ty,
        )
    }

    fn expr_new(
        &mut self,
        of_type: TypeDescriptor,
        arguments: Vec<Expression>,
        expected: Option<&TypeDescriptor>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let struct_ty = if matches!(of_type, TypeDescriptor::Unknown) {
            expected.cloned().unwrap_or(of_type)
        } else {
            of_type
        };
        let fields = types::struct_fields(&struct_ty).map(<[_]>::to_vec);
        let typed: Vec<(Expression, TypeDescriptor)> = arguments
            .into_iter()
            .enumerate()
            .map(|(i, a)| {
                let ft = fields
                    .as_ref()
                    .and_then(|f| f.get(i))
                    .map(|f| &f.field_type);
                let (a, t) = self.expr(a, ft, env);
                // compactc prints `default<T>` for a struct as the
                // same object literal as a construction of it, so
                // which one the source wrote is a guess. A struct
                // literal nested in another reads as `default<T>`
                // even over sub-defaults (`none<T>()` is
                // `Maybe { false, default<T> }` for a struct `T`);
                // the outermost one only over bare leaves, below.
                match ft {
                    Some(ft)
                        if matches!(a, Expression::New { .. })
                            && types::is_composite(ft)
                            && types::is_default_of_defaults(&a, ft) =>
                    {
                        (types::default_node(ft), ft.clone())
                    }
                    _ => (a, t),
                }
            })
            .collect();
        // `default<T>` recognition runs on the uncoerced node — its
        // leaf zeros must stay bare for the all-zero check.
        let uncoerced = Expression::New {
            of_type: struct_ty.clone(),
            arguments: typed.iter().map(|(e, _)| e.clone()).collect(),
        };
        if types::is_composite(&struct_ty) && types::is_default(&uncoerced, &struct_ty) {
            return (types::default_node(&struct_ty), struct_ty);
        }
        // Otherwise widen each field value to its declared type,
        // inserting a `safe-cast` where the value is narrower
        // (e.g. a `Uint<64>` argument for a `Uint<128>` field).
        let arguments = typed
            .into_iter()
            .enumerate()
            .map(|(i, (e, vt))| {
                match fields
                    .as_ref()
                    .and_then(|f| f.get(i))
                    .map(|f| &f.field_type)
                {
                    Some(ft) => coerce(e, &vt, ft),
                    None => e,
                }
            })
            .collect();
        (
            Expression::New {
                of_type: struct_ty.clone(),
                arguments,
            },
            struct_ty,
        )
    }

    fn expr_call(
        &mut self,
        function: String,
        function_uniq: Option<u64>,
        arguments: Vec<Expression>,
        expected: Option<&TypeDescriptor>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let sig = self.sigs.for_call(&function, function_uniq).cloned();
        let mut arg_types = Vec::with_capacity(arguments.len());
        let arguments = arguments
            .into_iter()
            .enumerate()
            .map(|(i, a)| {
                let at = sig.as_ref().and_then(|s| s.args.get(i));
                let (e, t) = self.expr(a, at, env);
                // An argument whose declared type is a foreign
                // field carries a cast the JS emit erased — the
                // callee's signature is the evidence it happened.
                let e = match at {
                    Some(declared) => coerce(e, &t, declared),
                    None => e,
                };
                arg_types.push(t);
                e
            })
            .collect();
        self.obs
            .push(((function.clone(), function_uniq), arg_types));
        if let Some(e) = expected {
            self.obs_result
                .push(((function.clone(), function_uniq), e.clone()));
        }
        let result = sig.map_or(UNKNOWN, |s| s.result);
        (
            Expression::Call {
                function,
                function_uniq,
                arguments,
            },
            result,
        )
    }

    fn expr_assert(
        &mut self,
        cond: Box<Expression>,
        message: String,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let (cond, _) = self.expr(*cond, Some(&TypeDescriptor::Boolean), env);
        (
            Expression::Assert {
                cond: Box::new(cond),
                message,
            },
            TypeDescriptor::Tuple { types: Vec::new() },
        )
    }

    fn expr_not(&mut self, value: Box<Expression>, env: &Env) -> (Expression, TypeDescriptor) {
        let (value, _) = self.expr(*value, Some(&TypeDescriptor::Boolean), env);
        (
            Expression::Not {
                value: Box::new(value),
            },
            TypeDescriptor::Boolean,
        )
    }

    fn expr_if(
        &mut self,
        cond: Box<Expression>,
        then: Box<Expression>,
        r#else: Box<Expression>,
        expected: Option<&TypeDescriptor>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let (cond, _) = self.expr(*cond, Some(&TypeDescriptor::Boolean), env);
        let (then, tt) = self.expr(*then, expected, env);
        let (r#else, et) = self.expr(*r#else, expected, env);
        // Untyped by context, two `Uint` branches join at the
        // wider one, the narrower widened to it (infer-types.ss).
        if expected.is_none()
            && let (Some(a), Some(b)) = (uint_bound(&then, &tt), uint_bound(&r#else, &et))
        {
            let joined = uint_type(a.max(b));
            return (
                Expression::If {
                    cond: Box::new(cond),
                    then: Box::new(coerce(then, &tt, &joined)),
                    r#else: Box::new(coerce(r#else, &et, &joined)),
                },
                joined,
            );
        }
        (
            Expression::If {
                cond: Box::new(cond),
                then: Box::new(then),
                r#else: Box::new(r#else),
            },
            expected.cloned().unwrap_or(tt),
        )
    }

    // `(e1, e2, …)` — items thread a local env so an `assign` in
    // one is visible (typed) to a later item; the seq's type is
    // its last item's.
    fn expr_seq(
        &mut self,
        items: Vec<Expression>,
        expected: Option<&TypeDescriptor>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let mut local = env.clone();
        let last = items.len().saturating_sub(1);
        let mut out = Vec::with_capacity(items.len());
        let mut result_ty = UNKNOWN;
        for (i, item) in items.into_iter().enumerate() {
            let exp = if i == last { expected } else { None };
            let (e, t) = self.expr(item, exp, &local);
            if let Expression::Assign { name, value } = &e {
                let vt = self.probe(value, &local);
                local.insert(name.clone(), vt);
            }
            result_ty = t;
            out.push(e);
        }
        (Expression::Seq { items: out }, result_ty)
    }

    // `t = expr` — the temp learns the assigned value's type, both
    // for later uses in the enclosing seq and to back-fill the
    // `let t;` destructure that declared it.
    fn expr_assign(
        &mut self,
        name: String,
        value: Box<Expression>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let want = env.get(&name).cloned();
        let (value, vt) = self.expr(*value, want.as_ref(), env);
        self.assign_types.push((name.clone(), vt.clone()));
        (
            Expression::Assign {
                name,
                value: Box::new(value),
            },
            vt,
        )
    }

    fn expr_tuple(
        &mut self,
        items: Vec<TupleItem>,
        expected: Option<&TypeDescriptor>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let items = items
            .into_iter()
            .map(|mut it| {
                it.value = self.expr(it.value, None, env).0;
                it
            })
            .collect();
        (
            Expression::Tuple { items },
            expected.cloned().unwrap_or(UNKNOWN),
        )
    }

    fn field_to_bytes(
        &mut self,
        length: u32,
        field_type: Option<FieldType>,
        value: Box<Expression>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let (value, vt) = self.expr(*value, None, env);
        // The JS emit does not name the source field, so recover
        // it from the operand's inferred type; fall back to the
        // native field, which is what pre-0.33 emits meant.
        // `field->bytes` operates on a field element by
        // definition, so an operand that is not curve-typed
        // (a `Uint`, or a type inference could not pin down)
        // is drawn from the native field — the only other
        // option.
        let field_type = field_type.or_else(|| {
            Some(FieldType::of_descriptor(types::unwrap_alias(&vt)).unwrap_or(FieldType::Field))
        });
        let target = field_type.map_or(TypeDescriptor::Field, FieldType::descriptor);
        let value = coerce(value, &vt, &target);
        (
            Expression::FieldToBytes {
                length,
                field_type,
                value: Box::new(value),
            },
            TypeDescriptor::Bytes { length },
        )
    }

    fn cast_from_bytes(
        &mut self,
        to: TypeDescriptor,
        length: u32,
        value: Box<Expression>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let (value, _) = self.expr(*value, None, env);
        (
            Expression::CastFromBytes {
                to: to.clone(),
                length,
                value: Box::new(value),
            },
            to,
        )
    }

    fn expr_fold(
        &mut self,
        length: IntLit,
        function: RuntimeValue,
        initial: &RuntimeValue,
        arguments: Vec<RuntimeValue>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        // Type the collection args; element type = the vector's
        // element. Each map-arg becomes {value, type:collection,
        // cast-to:element}.
        let mut elt_types = Vec::new();
        let new_args = arguments
            .into_iter()
            .map(|a| {
                let (value, coll_ty) = self.type_maparg_value(&a, env);
                let elt = vector_elt(&coll_ty);
                elt_types.push(elt.clone());
                maparg(&value, &coll_ty, Some(&elt))
            })
            .collect();
        // Initial accumulator.
        let (init_v, acc_ty) = self.expr(rv_to_expr(rv_get(initial, "value")), None, env);
        let new_initial = obj2([("value", expr_to_rv(&init_v)), ("type", td_to_rv(&acc_ty))]);
        // The per-element function: params [acc, elt…], result acc.
        if let Some(name) = fref_name(&function) {
            let mut params = vec![acc_ty.clone()];
            params.extend(elt_types);
            self.obs.push(((name.clone(), None), params));
            self.obs_result.push(((name, None), acc_ty.clone()));
        }
        (
            Expression::Fold {
                length,
                function,
                initial: new_initial,
                arguments: new_args,
            },
            acc_ty,
        )
    }

    fn expr_map(
        &mut self,
        length: IntLit,
        function: RuntimeValue,
        arguments: Vec<RuntimeValue>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let mut elt_types = Vec::new();
        let new_args = arguments
            .into_iter()
            .map(|a| {
                let (value, coll_ty) = self.type_maparg_value(&a, env);
                let elt = vector_elt(&coll_ty);
                elt_types.push(elt.clone());
                maparg(&value, &coll_ty, Some(&elt))
            })
            .collect();
        let fres = fref_name(&function)
            .and_then(|n| self.sigs.get(&n).map(|s| s.result.clone()))
            .unwrap_or(UNKNOWN);
        if let Some(name) = fref_name(&function) {
            self.obs.push(((name, None), elt_types));
        }
        let result = TypeDescriptor::Vector {
            length: length.as_u32().unwrap_or(0),
            elt_type: Box::new(fres),
        };
        (
            Expression::Map {
                length,
                function,
                arguments: new_args,
            },
            result,
        )
    }

    fn tuple_ref(
        &mut self,
        value: Box<Expression>,
        index: IntLit,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let (value, vt) = self.expr(*value, None, env);
        let elt = match (types::unwrap_alias(&vt), index.as_u32()) {
            (TypeDescriptor::Vector { elt_type, .. }, _) => (**elt_type).clone(),
            (TypeDescriptor::Tuple { types }, Some(i)) => {
                types.get(i as usize).cloned().unwrap_or(UNKNOWN)
            }
            _ => UNKNOWN,
        };
        (
            Expression::TupleRef {
                value: Box::new(value),
                index,
            },
            elt,
        )
    }

    // The lifter leaves a non-literal operand's length for the
    // operand's type to supply.
    fn bytes_to_vector(
        &mut self,
        length: u32,
        value: Box<Expression>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let (value, vt) = self.expr(*value, None, env);
        let length = match types::unwrap_alias(&vt) {
            TypeDescriptor::Bytes { length } => *length,
            _ => length,
        };
        (
            Expression::BytesToVector {
                length,
                value: Box::new(value),
            },
            TypeDescriptor::Vector {
                length,
                elt_type: Box::new(byte_type()),
            },
        )
    }

    fn vector_to_bytes(
        &mut self,
        length: u32,
        value: Box<Expression>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let (value, vt) = self.expr(*value, None, env);
        let length = match types::unwrap_alias(&vt) {
            TypeDescriptor::Vector { length, .. } => *length,
            _ => length,
        };
        (
            Expression::VectorToBytes {
                length,
                value: Box::new(value),
            },
            TypeDescriptor::Bytes { length },
        )
    }

    fn expr_vector(&mut self, items: Vec<TupleItem>, env: &Env) -> (Expression, TypeDescriptor) {
        let items: Vec<_> = items
            .into_iter()
            .map(|mut it| {
                let (v, t) = self.expr(it.value, None, env);
                it.value = v;
                (it, t)
            })
            .collect();
        let elt = items.first().map_or(UNKNOWN, |(_, t)| t.clone());
        let length = u32::try_from(items.len()).unwrap_or(u32::MAX);
        (
            Expression::Vector {
                items: items.into_iter().map(|(it, _)| it).collect(),
            },
            TypeDescriptor::Vector {
                length,
                elt_type: Box::new(elt),
            },
        )
    }

    // `bytes-slice` and `vector-slice` print identically; the
    // operand's type tells them apart. Both record the operand's
    // type, not the slice's, as their `result-type`
    // (infer-types.ss).
    fn bytes_slice(
        &mut self,
        value: Box<Expression>,
        start: Box<Expression>,
        length: IntLit,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let (value, vt) = self.expr(*value, None, env);
        let (start, _) = self.expr(*start, None, env);
        match types::unwrap_alias(&vt).clone() {
            TypeDescriptor::Vector { elt_type, .. } => (
                Expression::VectorSlice {
                    value: Box::new(value),
                    start: Box::new(start),
                    length,
                    result_type: vt,
                },
                TypeDescriptor::Vector {
                    length: length.as_u32().unwrap_or(0),
                    elt_type,
                },
            ),
            _ => (
                Expression::BytesSlice {
                    value: Box::new(value),
                    start: Box::new(start),
                    length,
                    result_type: vt,
                },
                TypeDescriptor::Bytes {
                    length: length.as_u32().unwrap_or(0),
                },
            ),
        }
    }

    // The source bound is the operand's `Uint` bound.
    fn downcast_unsigned(
        &mut self,
        from_bits: Option<IntLit>,
        to_bits: IntLit,
        value: Box<Expression>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let (value, vt) = self.expr(*value, None, env);
        let from_bits = from_bits.or(match types::unwrap_alias(&vt) {
            TypeDescriptor::Uint { maxval, .. } => Some(*maxval),
            _ => None,
        });
        (
            Expression::DowncastUnsigned {
                from_bits,
                to_bits,
                value: Box::new(value),
            },
            TypeDescriptor::Uint {
                maxval: to_bits,
                alignment_bytes: None,
            },
        )
    }

    // An explicit cast (compactc 0.36's `convertNumericToJubjubScalar`)
    // names its target but not its operand's type.
    fn cast_to_field(
        &mut self,
        field_type: FieldType,
        from: TypeDescriptor,
        value: Box<Expression>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let (value, operand_ty) = self.expr(*value, None, env);
        let from = if matches!(from, TypeDescriptor::Unknown) {
            operand_ty
        } else {
            from
        };
        (
            Expression::CastToField {
                field_type,
                from,
                value: Box::new(value),
            },
            field_type.descriptor(),
        )
    }

    fn expr_eq(
        &mut self,
        left: Expression,
        right: Expression,
        env: &Env,
        negated: bool,
    ) -> (Expression, TypeDescriptor) {
        let (left, right, of_type) = self.eq_operands(left, right, env);
        let (of_type, left, right) = (opt(of_type), Box::new(left), Box::new(right));
        let e = if negated {
            Expression::Neq {
                of_type,
                left,
                right,
            }
        } else {
            Expression::Eq {
                of_type,
                left,
                right,
            }
        };
        (e, TypeDescriptor::Boolean)
    }

    fn bool_operands(
        &mut self,
        left: Expression,
        right: Expression,
        env: &Env,
    ) -> (Box<Expression>, Box<Expression>) {
        let (left, _) = self.expr(left, Some(&TypeDescriptor::Boolean), env);
        let (right, _) = self.expr(right, Some(&TypeDescriptor::Boolean), env);
        (Box::new(left), Box::new(right))
    }

    fn eq_operands(
        &mut self,
        left: Expression,
        right: Expression,
        env: &Env,
    ) -> (Expression, Expression, TypeDescriptor) {
        // Probe both sides for the common type, then type each side with
        // it — so an untyped `default`/literal operand opposite a typed
        // one is recognized (e.g. `keyOrAddress.left == default<…>`).
        let lt = self.probe(&left, env);
        let rt = self.probe(&right, env);
        let common = pick_type(lt, rt);
        let expect = opt_ref(&common);
        let (mut left, _) = self.expr(left, expect, env);
        let (mut right, _) = self.expr(right, expect, env);
        // A literal operand opposite a wider Uint is widened with a
        // `safe-cast` from its tightest `Uint<value>`, as the compiler does
        // (`change == 0` ⇒ `change == safe-cast<Uint<0>,Uint<128>>(0)`).
        if let TypeDescriptor::Uint { .. } = types::unwrap_alias(&common) {
            left = widen_literal(left, &common);
            right = widen_literal(right, &common);
        }
        (left, right, common)
    }

    /// Infer a clone's type only, on a throwaway collector (so probing
    /// does not pollute the real call-site observations).
    fn probe(&self, expr: &Expression, env: &Env) -> TypeDescriptor {
        let mut scratch = Inferrer {
            sigs: self.sigs,
            obs: Vec::new(),
            obs_result: Vec::new(),
            var_obs: Vec::new(),
            assign_types: Vec::new(),
        };
        scratch.expr(expr.clone(), None, env).1
    }

    /// Decode a fold/map argument's `value` (a serialized expression),
    /// infer it, and return the typed expression + its (collection) type.
    fn type_maparg_value(&mut self, arg: &RuntimeValue, env: &Env) -> (Expression, TypeDescriptor) {
        let value = rv_to_expr(rv_get(arg, "value"));
        self.expr(value, None, env)
    }

    fn binop(
        &mut self,
        op: String,
        left: Expression,
        right: Expression,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let is_cmp = matches!(op.as_str(), "<" | "<=" | ">" | ">=");
        let (mut left, lt) = self.expr(left, None, env);
        let (mut right, rt) = self.expr(right, opt_ref(&lt), env);
        // `Uint<0..m> + Uint<0..n>` is `Uint<0..m+n>` and `*` likewise
        // `Uint<0..m*n>`, each operand widened to the result
        // (infer-types.ss). A literal operand counts at its own value.
        if let ("+" | "*", Some(m), Some(n)) =
            (op.as_str(), uint_bound(&left, &lt), uint_bound(&right, &rt))
        {
            let bound = if op == "+" {
                m.0.checked_add(n.0)
            } else {
                m.0.checked_mul(n.0)
            };
            if let Some(bound) = bound {
                let result = uint_type(IntLit(bound));
                return (
                    Expression::Binop {
                        op,
                        bits: None,
                        of_type: Some(result.clone()),
                        left: Box::new(coerce(left, &lt, &result)),
                        right: Box::new(coerce(right, &rt, &result)),
                    },
                    result,
                );
            }
        }
        let common = pick_type(lt, rt);
        if let TypeDescriptor::Uint { .. } = types::unwrap_alias(&common) {
            left = widen_literal(left, &common);
            right = widen_literal(right, &common);
        }
        // Comparisons carry the operand bit-width; arithmetic carries the
        // operand type. This is the split compactc 0.33 introduced, and
        // the shape the runtime-ir fork emits for the same source.
        let (bits, of_type) = if is_cmp {
            (uint_bits(&common), None)
        } else {
            (None, Some(common.clone()))
        };
        let result = if is_cmp {
            TypeDescriptor::Boolean
        } else {
            common.clone()
        };
        (
            Expression::Binop {
                op,
                bits,
                of_type,
                left: Box::new(left),
                right: Box::new(right),
            },
            result,
        )
    }
}

// --- coercion + type helpers (free fns) ---

fn coerce(expr: Expression, from_ty: &TypeDescriptor, target: &TypeDescriptor) -> Expression {
    let from = match &expr {
        Expression::Literal {
            value: RuntimeValue::Int(v),
        } if *v >= 0 => TypeDescriptor::Uint {
            maxval: IntLit::from_i128(*v),
            alignment_bytes: None,
        },
        _ => from_ty.clone(),
    };
    // Moving into a foreign field is a `cast-to-field`, not a widening
    // safe-cast. compactc erases the `as JubjubScalar` cast entirely in
    // its JS emit — `const c_0 = cNative_0;` — so the only way back to
    // the fork's node is the target type, which reaches here from the
    // use site (a native's declared argument type, say `ecMul`'s
    // scalar).
    if let Some(field_type) = foreign_field_of(target)
        && foreign_field_of(&from) != Some(field_type)
    {
        return Expression::CastToField {
            field_type,
            from,
            value: Box::new(expr),
        };
    }
    if !is_widening(&from, target) {
        return expr;
    }
    Expression::SafeCast {
        to: target.clone(),
        from,
        value: Box::new(expr),
    }
}

/// The foreign field a type names, if it is one. The native `Field` is
/// deliberately excluded: a value already in the native field needs no
/// cast to stay there.
fn foreign_field_of(ty: &TypeDescriptor) -> Option<FieldType> {
    FieldType::of_descriptor(types::unwrap_alias(ty)).filter(|f| *f != FieldType::Field)
}

fn is_widening(from: &TypeDescriptor, to: &TypeDescriptor) -> bool {
    match (types::unwrap_alias(from), types::unwrap_alias(to)) {
        (TypeDescriptor::Uint { .. }, TypeDescriptor::Field) => true,
        (TypeDescriptor::Uint { maxval: a, .. }, TypeDescriptor::Uint { maxval: b, .. }) => {
            a.0 < b.0
        }
        _ => false,
    }
}

fn widen_literal(expr: Expression, common: &TypeDescriptor) -> Expression {
    coerce(expr, common, common)
}

fn uint_bits(ty: &TypeDescriptor) -> Option<u32> {
    match types::unwrap_alias(ty) {
        TypeDescriptor::Uint { maxval, .. } => {
            let m = maxval.0;
            if m <= ethnum::I256::ZERO {
                Some(0)
            } else {
                Some(255 - m.leading_zeros() + 1)
            }
        }
        _ => None,
    }
}

fn opt_ref(t: &TypeDescriptor) -> Option<&TypeDescriptor> {
    if matches!(t, TypeDescriptor::Unknown) {
        None
    } else {
        Some(t)
    }
}

fn opt(t: TypeDescriptor) -> Option<TypeDescriptor> {
    if matches!(t, TypeDescriptor::Unknown) {
        None
    } else {
        Some(t)
    }
}

fn pick_type(a: TypeDescriptor, b: TypeDescriptor) -> TypeDescriptor {
    if matches!(a, TypeDescriptor::Unknown)
        || (matches!(types::unwrap_alias(&a), TypeDescriptor::Uint { .. })
            && matches!(types::unwrap_alias(&b), TypeDescriptor::Enum { .. }))
    {
        b
    } else {
        a
    }
}

fn struct_field(obj: &TypeDescriptor, field: &str) -> (IntLit, TypeDescriptor) {
    if let Some(fields) = types::struct_fields(obj)
        && let Some((i, f)) = fields.iter().enumerate().find(|(_, f)| f.name == field)
    {
        return (IntLit::from_i128(i as i128), f.field_type.clone());
    }
    (IntLit::ZERO, UNKNOWN)
}

// --- fold/map RuntimeValue <-> typed helpers ---

fn rv_get(rv: &RuntimeValue, key: &str) -> RuntimeValue {
    match rv {
        RuntimeValue::Object(m) => m.get(key).cloned().unwrap_or(RuntimeValue::Null),
        _ => RuntimeValue::Null,
    }
}

fn rv_to_expr(rv: RuntimeValue) -> Expression {
    let json: serde_json::Value = rv.into();
    serde_json::from_value(json).unwrap_or(Expression::Unimplemented)
}

fn expr_to_rv(e: &Expression) -> RuntimeValue {
    serde_json::to_value(e).map_or(RuntimeValue::Null, RuntimeValue::from)
}

fn td_to_rv(t: &TypeDescriptor) -> RuntimeValue {
    serde_json::to_value(t).map_or(RuntimeValue::Null, RuntimeValue::from)
}

fn obj2<const N: usize>(fields: [(&str, RuntimeValue); N]) -> RuntimeValue {
    RuntimeValue::Object(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

/// Build a `map`/`fold` argument: `{value, type:<collection>, cast-to:<element>}`.
fn maparg(
    value: &Expression,
    coll_ty: &TypeDescriptor,
    elt: Option<&TypeDescriptor>,
) -> RuntimeValue {
    let mut m = vec![("value", expr_to_rv(value)), ("type", td_to_rv(coll_ty))];
    if let Some(e) = elt {
        m.push(("cast-to", td_to_rv(e)));
    }
    RuntimeValue::Object(m.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

fn fref_name(function: &RuntimeValue) -> Option<String> {
    match function {
        RuntimeValue::Object(m) => m
            .get("name")
            .and_then(RuntimeValue::as_str)
            .map(str::to_owned),
        _ => None,
    }
}

/// `Uint<8>`, the element of a vector a `Bytes` value converts to.
fn byte_type() -> TypeDescriptor {
    uint_type(IntLit::from_u128(255))
}

fn uint_type(maxval: IntLit) -> TypeDescriptor {
    TypeDescriptor::Uint {
        maxval,
        alignment_bytes: None,
    }
}

/// The bound of an unsigned operand: a non-negative integer literal's
/// own value (its Compact type is `Uint<0..v>`, whatever the context
/// typed it as), otherwise its type's `maxval` if that is a `Uint`.
fn uint_bound(expr: &Expression, ty: &TypeDescriptor) -> Option<IntLit> {
    match (expr, types::unwrap_alias(ty)) {
        (
            Expression::Literal {
                value: RuntimeValue::Int(v),
            },
            _,
        ) if *v >= 0 => Some(IntLit::from_i128(*v)),
        (_, TypeDescriptor::Uint { maxval, .. }) => Some(*maxval),
        _ => None,
    }
}

fn vector_elt(ty: &TypeDescriptor) -> TypeDescriptor {
    match types::unwrap_alias(ty) {
        TypeDescriptor::Vector { elt_type, .. } => (**elt_type).clone(),
        _ => UNKNOWN,
    }
}

fn literal_type(value: &RuntimeValue, expected: Option<&TypeDescriptor>) -> TypeDescriptor {
    if let Some(t) = expected {
        return t.clone();
    }
    match value {
        RuntimeValue::Bool(_) => TypeDescriptor::Boolean,
        RuntimeValue::Bytes(b) => {
            u32::try_from(b.len()).map_or(UNKNOWN, |length| TypeDescriptor::Bytes { length })
        }
        RuntimeValue::Int(_) => TypeDescriptor::Field,
        _ => UNKNOWN,
    }
}
