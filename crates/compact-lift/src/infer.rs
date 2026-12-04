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

use rustc_hash::FxHashMap;

use moonproof_ir::RuntimeValue;
use moonproof_ir::ir::{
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
/// each helper circuit's keyed by `internal-uniq` (paired with source name to
/// guard against native/circuit uniq overlap without allocating on lookup).
#[derive(Default)]
pub struct Sigs(
    pub FxHashMap<String, Sig>,
    FxHashMap<u64, (String, Sig)>,
    FxHashMap<u64, (String, Sig)>,
);

const UNKNOWN: TypeDescriptor = TypeDescriptor::Unknown;

impl Sigs {
    pub fn from_contract_info(ci: &ContractInfo) -> Self {
        let mut map = FxHashMap::default();
        map.reserve(ci.circuits.len() + ci.witnesses.len() + crate::natives::NAMES.len());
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
        let mut s = Self(map, FxHashMap::default(), FxHashMap::default());
        s.add_native_catalog();
        s
    }

    /// Register each lifted native's signature under its uniq, from the
    /// catalog entry of the compact-runtime function it calls.
    #[must_use]
    pub fn with_natives(mut self, natives: &[moonproof_ir::ir::Native]) -> Self {
        self.1.reserve(natives.len());
        for n in natives {
            let host = n.host_symbol.strip_prefix("__compactRuntime.");
            if let (Some(uniq), Some((args, result))) = (
                n.internal_uniq,
                host.and_then(crate::natives::inference_sig),
            ) {
                self.1.insert(uniq, (n.name.clone(), Sig { args, result }));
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
    /// resolves to. Zero-allocation O(1) lookup.
    pub fn for_call(&self, name: &str, uniq: Option<u64>) -> Option<&Sig> {
        uniq.and_then(|u| {
            self.2
                .get(&u)
                .filter(|(n, _)| n == name)
                .or_else(|| self.1.get(&u).filter(|(n, _)| n == name))
                .map(|(_, sig)| sig)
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
            (true, Some(u)) => {
                &mut self
                    .2
                    .entry(u)
                    .or_insert_with(|| (c.name.to_owned(), Sig::default()))
                    .1
            }
            _ => self.0.entry(c.name.to_owned()).or_default(),
        }
    }
}

type Env = FxHashMap<String, TypeDescriptor>;

/// Infer types over a single circuit body with fixed signatures.
pub fn infer_body(
    body: Statement,
    result: &TypeDescriptor,
    args: &[(String, TypeDescriptor)],
    sigs: &Sigs,
) -> Statement {
    let mut ref_types = Env::default();
    seed_env_from_refs(&body, &mut ref_types);
    infer_body_with_ref_types(body, result, args, sigs, &ref_types)
}

/// Infer types over a circuit body reusing pre-computed vm-op ref seeds from
/// the signature fixed-point pass (avoids re-scanning the AST).
pub(crate) fn infer_body_with_seeds(
    body: Statement,
    result: &TypeDescriptor,
    args: &[(String, TypeDescriptor)],
    sigs: &Sigs,
    ref_seeds: &[(String, TypeDescriptor)],
) -> Statement {
    let mut ref_types = Env::default();
    ref_types.reserve(ref_seeds.len());
    for (name, td) in ref_seeds {
        ref_types.insert(name.clone(), td.clone());
    }
    infer_body_with_ref_types(body, result, args, sigs, &ref_types)
}

fn infer_body_with_ref_types(
    body: Statement,
    result: &TypeDescriptor,
    args: &[(String, TypeDescriptor)],
    sigs: &Sigs,
    ref_types: &Env,
) -> Statement {
    let mut env = Env::default();
    env.reserve(args.len() + ref_types.len());
    for (k, v) in args {
        env.insert(k.clone(), v.clone());
    }
    for (k, v) in ref_types {
        env.entry(k.clone()).or_insert_with(|| v.clone());
    }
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
    // comma-sequence that assigns it; `MoonIr` wants the typed binding).
    if !inf.assign_types.is_empty() {
        let mut assigns = Env::default();
        for (name, ty) in inf.assign_types {
            if !matches!(ty, TypeDescriptor::Unknown) {
                assigns.entry(name).or_insert(ty);
            }
        }
        if !assigns.is_empty() {
            backfill_destructure_types(&mut typed, &assigns);
        }
    }
    // Foreign-field types demanded at use sites, for the alias back-fill
    // below.
    if !inf.var_obs.is_empty() {
        let mut foreign_uses = Env::default();
        for (name, ty) in inf.var_obs {
            if foreign_field_of(&ty).is_some() {
                foreign_uses.entry(name).or_insert(ty);
            }
        }
        if !foreign_uses.is_empty() {
            let retyped = backfill_alias_casts(&mut typed, &foreign_uses);
            // The call-site coercion ran while those aliases still looked like
            // native-field values, so it wrapped their uses too. Now that the
            // binding itself carries the foreign field, that second cast is a
            // no-op — drop it.
            if !retyped.is_empty() {
                strip_redundant_casts(&mut typed, &retyped);
            }
        }
    }
    if !ref_types.is_empty() {
        widen_ref_aliases(&mut typed, ref_types);
    }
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
fn strip_redundant_casts(s: &mut Statement, retyped: &FxHashMap<String, FieldType>) {
    fn fix_expr(e: &mut Expression, retyped: &FxHashMap<String, FieldType>) {
        if let Expression::CastToField {
            field_type, value, ..
        } = e
            && let Expression::Var { name } = value.as_ref()
            && retyped.get(name) == Some(field_type)
        {
            *e = (**value).clone();
            return;
        }
        visit_expr_children_mut(e, &mut |child| fix_expr(child, retyped));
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
fn backfill_alias_casts(s: &mut Statement, foreign_uses: &Env) -> FxHashMap<String, FieldType> {
    fn walk(s: &mut Statement, foreign_uses: &Env, out: &mut FxHashMap<String, FieldType>) {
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

    let mut out = FxHashMap::default();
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

pub(crate) fn infer_signatures_borrowed(circuits: &[CircuitDefRef<'_>], sigs: Sigs) -> Sigs {
    infer_signatures_borrowed_with_seeds(circuits, sigs).0
}

pub(crate) fn infer_signatures_borrowed_with_seeds(
    circuits: &[CircuitDefRef<'_>],
    mut sigs: Sigs,
) -> (Sigs, Vec<Vec<(String, TypeDescriptor)>>) {
    // Ref-anchored type seeds (`{vm:"ref", type:T, value:var(P)}` ⇒ P:T)
    // depend only on each body, which is constant across fixed-point
    // iterations — compute them once and return them so the final
    // `infer_body_with_seeds` pass reuses them without re-walking.
    let ref_seeds: Vec<Vec<(String, TypeDescriptor)>> = circuits
        .iter()
        .map(|c| {
            let mut e = Env::default();
            seed_env_from_refs(c.body, &mut e);
            e.into_iter().collect()
        })
        .collect();
    // Per-circuit local hints, densely indexed by circuit index `ci`.
    let mut local_hints: Vec<Env> = vec![Env::default(); circuits.len()];
    for _ in 0..16 {
        let obs = observe_pass(circuits, &sigs, &ref_seeds, &local_hints);
        let mut changed = apply_call_observations(circuits, &mut sigs, &obs);
        changed |= apply_use_sites(circuits, &mut sigs, &ref_seeds, &obs);
        changed |= update_local_hints(&obs.var_uses, &mut local_hints);
        if !changed {
            break;
        }
    }
    (sigs, ref_seeds)
}

#[derive(Default)]
struct PassObservations {
    callsites: FxHashMap<SigKey, Vec<Vec<TypeDescriptor>>>,
    results: Vec<TypeDescriptor>,
    result_obs: FxHashMap<SigKey, Vec<TypeDescriptor>>,
    // Per-circuit `(var_name, expected_type)` observed at use sites,
    // densely indexed by circuit index `ci`.
    var_uses: Vec<Vec<(String, TypeDescriptor)>>,
}

fn observe_pass(
    circuits: &[CircuitDefRef<'_>],
    sigs: &Sigs,
    ref_seeds: &[Vec<(String, TypeDescriptor)>],
    local_hints: &[Env],
) -> PassObservations {
    let mut obs = PassObservations {
        callsites: FxHashMap::default(),
        results: Vec::with_capacity(circuits.len()),
        result_obs: FxHashMap::default(),
        var_uses: Vec::with_capacity(circuits.len()),
    };
    let mut env = Env::default();
    let mut inf = Inferrer {
        sigs,
        obs: Vec::new(),
        obs_result: Vec::new(),
        var_obs: Vec::new(),
        assign_types: Vec::new(),
    };
    for (ci, c) in circuits.iter().enumerate() {
        env.clear();
        let def_sig = sigs.for_def(c);
        for (i, p) in c.params.iter().enumerate() {
            let ty = def_sig
                .and_then(|s| s.args.get(i))
                .cloned()
                .unwrap_or(UNKNOWN);
            env.insert(p.clone(), ty);
        }
        for (name, td) in &ref_seeds[ci] {
            env.entry(name.clone()).or_insert_with(|| td.clone());
        }
        for (name, td) in &local_hints[ci] {
            env.entry(name.clone()).or_insert_with(|| td.clone());
        }

        let result_expect = def_sig.map_or(UNKNOWN, |s| s.result.clone());
        inf.obs.clear();
        inf.obs_result.clear();
        inf.var_obs.clear();
        // Zero-clone borrowed observation pass — walks `&c.body` directly
        // without cloning or rebuilding any AST nodes.
        let rty = inf.observe_stmt(c.body, &result_expect, &mut env);
        obs.results.push(rty);
        for (callee, atypes) in inf.obs.drain(..) {
            obs.callsites.entry(callee).or_default().push(atypes);
        }
        for (callee, rt) in inf.obs_result.drain(..) {
            obs.result_obs.entry(callee).or_default().push(rt);
        }
        obs.var_uses.push(std::mem::take(&mut inf.var_obs));
    }
    obs
}

fn apply_call_observations(
    circuits: &[CircuitDefRef<'_>],
    sigs: &mut Sigs,
    obs: &PassObservations,
) -> bool {
    let mut changed = false;
    for (ci, c) in circuits.iter().enumerate() {
        // Result type: helpers learn it from their body; exported
        // circuits keep their contract-info result.
        if c.known.is_none() {
            let body_rty = obs.results.get(ci).cloned().unwrap_or(UNKNOWN);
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
        let arglists: Vec<&Vec<TypeDescriptor>> = c
            .observed_keys()
            .filter_map(|k| obs.callsites.get(&k))
            .flatten()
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
    for (ci, c) in circuits.iter().enumerate() {
        if c.known.is_some() {
            continue;
        }
        let circuit_uses = &obs.var_uses[ci];
        for (i, pname) in c.params.iter().enumerate() {
            let used = circuit_uses
                .iter()
                .find(|(var, t)| var == pname && !matches!(t, TypeDescriptor::Unknown))
                .map(|(_, t)| t);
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
                let picked = pick_type(entry.args[i].clone(), t.clone());
                if type_differs(&entry.args[i], &picked) {
                    entry.args[i] = picked;
                    changed = true;
                }
            }
        }
    }
    changed
}

fn update_local_hints(var_uses: &[Vec<(String, TypeDescriptor)>], local_hints: &mut [Env]) -> bool {
    let mut changed = false;
    for (ci, uses) in var_uses.iter().enumerate() {
        let hints = &mut local_hints[ci];
        for (var, t) in uses {
            if !matches!(t, TypeDescriptor::Unknown) && !hints.contains_key(var) {
                hints.insert(var.clone(), t.clone());
                changed = true;
            }
        }
    }
    changed
}

fn merge_positional(lists: &[&Vec<TypeDescriptor>], arity: usize) -> Vec<TypeDescriptor> {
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
                for v in instr.0.values() {
                    scan_ref(v, env);
                }
            }
        } else if let Expression::Emit { vm_ops, .. } = e {
            for instr in vm_ops {
                for v in instr.0.values() {
                    scan_ref(v, env);
                }
            }
        }
        visit_expr_children(e, &mut |child| walk_expr(child, env));
    }
    fn scan_ref(v: &RuntimeValue, env: &mut Env) {
        if let RuntimeValue::Object(map) = v {
            if map.get("vm").and_then(RuntimeValue::as_str) == Some("ref")
                && let (Some(ty), Some(RuntimeValue::Object(val))) =
                    (map.get("type"), map.get("value"))
                && val.get("expr").and_then(RuntimeValue::as_str) == Some("var")
                && let Some(RuntimeValue::String(name)) = val.get("name")
                && let Ok(td) = moonproof_ir::from_runtime_value::<TypeDescriptor>(ty)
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

/// Zero-allocation visitor over immediate child expressions.
pub(crate) fn for_each_child_expr<'a>(e: &'a Expression, f: &mut impl FnMut(&'a Expression)) {
    visit_expr_children(e, f);
}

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

/// Zero-allocation mutable visitor over immediate child expressions.
fn visit_expr_children_mut(e: &mut Expression, f: &mut impl FnMut(&mut Expression)) {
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
        | Expression::Binop { left, right, .. } => {
            f(left);
            f(right);
        }
        Expression::Not { value }
        | Expression::Assert { cond: value, .. }
        | Expression::EltRef { value, .. }
        | Expression::FieldToBytes { value, .. }
        | Expression::CastFromBytes { value, .. }
        | Expression::Cast { value, .. }
        | Expression::CastToField { value, .. }
        | Expression::CastFromField { value, .. }
        | Expression::SafeCast { value, .. } => f(value),
        Expression::Call { arguments, .. } | Expression::New { arguments, .. } => {
            for arg in arguments {
                f(arg);
            }
        }
        Expression::Tuple { items } | Expression::Vector { items } => {
            for item in items {
                f(&mut item.value);
            }
        }
        _ => {}
    }
}

/// Immediate child expressions, kept for external callers.
pub fn child_exprs(e: &Expression) -> Vec<&Expression> {
    let mut out = Vec::new();
    visit_expr_children(e, &mut |c| out.push(c));
    out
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
    /// Zero-clone borrowed observation pass over a circuit body during the
    /// signature fixed-point loop. Computes the exact same inferred types and
    /// collects the exact same call/result/var observations as `self.stmt`,
    /// without cloning or rebuilding any AST nodes.
    fn observe_stmt(
        &mut self,
        stmt: &Statement,
        result: &TypeDescriptor,
        env: &mut Env,
    ) -> TypeDescriptor {
        self.observe_stmt_inner::<true>(stmt, result, env)
    }

    fn observe_stmt_inner<const RECORD: bool>(
        &mut self,
        stmt: &Statement,
        result: &TypeDescriptor,
        env: &mut Env,
    ) -> TypeDescriptor {
        match stmt {
            Statement::Seq { items } => {
                let n = items.len();
                let mut last_ty = UNKNOWN;
                for (i, s) in items.iter().enumerate() {
                    let expected = if i + 1 == n { result } else { &UNKNOWN };
                    let t = self.observe_stmt_inner::<RECORD>(s, expected, env);
                    if i + 1 == n {
                        last_ty = t;
                    }
                }
                last_ty
            }
            Statement::If { cond, then, r#else } => {
                self.observe_expr_inner::<RECORD>(cond, Some(&TypeDescriptor::Boolean), env);
                let tt = if matches!(then.as_ref(), Statement::Expr { .. } | Statement::Noop) {
                    self.observe_stmt_inner::<RECORD>(then, result, env)
                } else {
                    self.observe_stmt_inner::<RECORD>(then, result, &mut env.clone())
                };
                if let Some(e) = r#else {
                    if matches!(e.as_ref(), Statement::Expr { .. } | Statement::Noop) {
                        self.observe_stmt_inner::<RECORD>(e, result, env);
                    } else {
                        self.observe_stmt_inner::<RECORD>(e, result, &mut env.clone());
                    }
                }
                tt
            }
            Statement::Const { binding, value } => {
                let seeded = env.get(&binding.name).cloned();
                let vt = self.observe_expr_inner::<RECORD>(value, seeded.as_ref(), env);
                let ty = pick_type(vt, seeded.unwrap_or(UNKNOWN));
                env.insert(binding.name.clone(), ty);
                UNKNOWN
            }
            Statement::Expr { value } => {
                self.observe_expr_inner::<RECORD>(value, Some(result), env)
            }
            _ => UNKNOWN,
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "borrowed read-only mirror of `expr` dispatch"
    )]
    fn observe_expr_inner<const RECORD: bool>(
        &mut self,
        expr: &Expression,
        expected: Option<&TypeDescriptor>,
        env: &Env,
    ) -> TypeDescriptor {
        match expr {
            Expression::Literal { value } => literal_type(value, expected),
            Expression::Var { name } => {
                if RECORD
                    && let Some(t) = expected
                    && !matches!(t, TypeDescriptor::Unknown)
                {
                    self.var_obs.push((name.clone(), t.clone()));
                }
                pick_type(
                    env.get(name).cloned().unwrap_or(UNKNOWN),
                    expected.cloned().unwrap_or(UNKNOWN),
                )
            }
            Expression::EltRef { value, field, .. } => {
                let obj_ty = self.observe_expr_inner::<RECORD>(value, None, env);
                struct_field(&obj_ty, field).1
            }
            Expression::New { of_type, arguments } => {
                let struct_ty = if matches!(of_type, TypeDescriptor::Unknown) {
                    expected.unwrap_or(of_type)
                } else {
                    of_type
                };
                let fields = types::struct_fields(struct_ty);
                let mut inferred_fields: Option<Vec<TypeDescriptor>> = None;
                let has_unknown_field = fields.is_some_and(|fs| {
                    fs.iter()
                        .any(|f| matches!(f.field_type, TypeDescriptor::Unknown))
                });
                if has_unknown_field {
                    inferred_fields = Some(Vec::with_capacity(arguments.len()));
                }
                for (i, a) in arguments.iter().enumerate() {
                    let ft = fields
                        .and_then(|f| f.get(i))
                        .map(|f| &f.field_type)
                        .filter(|t| !matches!(t, TypeDescriptor::Unknown));
                    let vt = self.observe_expr_inner::<RECORD>(a, ft, env);
                    if let Some(vec) = inferred_fields.as_mut() {
                        vec.push(vt);
                    }
                }
                if let (Some(vts), TypeDescriptor::Struct { name, elements }) =
                    (inferred_fields, struct_ty)
                {
                    let elements = elements
                        .iter()
                        .zip(vts)
                        .map(|(f, vt)| moonproof_ir::ir::StructField {
                            name: f.name.clone(),
                            field_type: if matches!(f.field_type, TypeDescriptor::Unknown) {
                                vt
                            } else {
                                f.field_type.clone()
                            },
                        })
                        .collect();
                    return TypeDescriptor::Struct {
                        name: name.clone(),
                        elements,
                    };
                }
                struct_ty.clone()
            }
            Expression::Call {
                function,
                function_uniq,
                arguments,
            } => {
                let sig = self.sigs.for_call(function, *function_uniq);
                let mut arg_types = if RECORD {
                    Vec::with_capacity(arguments.len())
                } else {
                    Vec::new()
                };
                for (i, a) in arguments.iter().enumerate() {
                    let at = sig.and_then(|s| s.args.get(i));
                    let t = self.observe_expr_inner::<RECORD>(a, at, env);
                    if RECORD {
                        arg_types.push(t);
                    }
                }
                if RECORD {
                    self.obs
                        .push(((function.clone(), *function_uniq), arg_types));
                    if let Some(e) = expected {
                        self.obs_result
                            .push(((function.clone(), *function_uniq), e.clone()));
                    }
                }
                sig.map_or(UNKNOWN, |s| s.result.clone())
            }
            Expression::Eq { left, right, .. } | Expression::Neq { left, right, .. } => {
                if RECORD {
                    let lt = self.probe(left, env);
                    let rt = self.probe(right, env);
                    let common = pick_type(lt, rt);
                    let exp = opt_ref(&common);
                    self.observe_expr_inner::<true>(left, exp, env);
                    self.observe_expr_inner::<true>(right, exp, env);
                }
                TypeDescriptor::Boolean
            }
            Expression::Assert { cond, .. } => {
                if RECORD {
                    self.observe_expr_inner::<true>(cond, Some(&TypeDescriptor::Boolean), env);
                }
                TypeDescriptor::Tuple { types: Vec::new() }
            }
            Expression::Not { value } => {
                if RECORD {
                    self.observe_expr_inner::<true>(value, Some(&TypeDescriptor::Boolean), env);
                }
                TypeDescriptor::Boolean
            }
            Expression::And { left, right } | Expression::Or { left, right } => {
                if RECORD {
                    self.observe_expr_inner::<true>(left, Some(&TypeDescriptor::Boolean), env);
                    self.observe_expr_inner::<true>(right, Some(&TypeDescriptor::Boolean), env);
                }
                TypeDescriptor::Boolean
            }
            Expression::If { cond, then, r#else } => {
                if RECORD {
                    self.observe_expr_inner::<true>(cond, Some(&TypeDescriptor::Boolean), env);
                }
                let tt = self.observe_expr_inner::<RECORD>(then, expected, env);
                let et = self.observe_expr_inner::<RECORD>(r#else, expected, env);
                if expected.is_none()
                    && let (Some(a), Some(b)) = (uint_bound(then, &tt), uint_bound(r#else, &et))
                {
                    return uint_type(a.max(b));
                }
                expected.cloned().unwrap_or(tt)
            }
            Expression::Binop {
                op,
                of_type,
                left,
                right,
                ..
            } => {
                if let Some(field_ty) = of_type
                    .as_ref()
                    .filter(|t| FieldType::of_descriptor(types::unwrap_alias(t)).is_some())
                {
                    if RECORD {
                        self.observe_expr_inner::<true>(left, Some(field_ty), env);
                        self.observe_expr_inner::<true>(right, Some(field_ty), env);
                    }
                    return field_ty.clone();
                }
                let is_cmp = matches!(op.as_str(), "<" | "<=" | ">" | ">=");
                if is_cmp && !RECORD {
                    return TypeDescriptor::Boolean;
                }
                let lt = self.observe_expr_inner::<RECORD>(left, None, env);
                let rt = self.observe_expr_inner::<RECORD>(right, opt_ref(&lt), env);
                if is_cmp {
                    return TypeDescriptor::Boolean;
                }
                if let ("+" | "*", Some(m), Some(n)) =
                    (op.as_str(), uint_bound(left, &lt), uint_bound(right, &rt))
                {
                    let bound = if op == "+" {
                        m.0.checked_add(n.0)
                    } else {
                        m.0.checked_mul(n.0)
                    };
                    if let Some(bound) = bound {
                        return uint_type(IntLit(bound));
                    }
                }
                pick_type(lt, rt)
            }
            Expression::Seq { items } => {
                let has_assign = items.iter().any(|e| matches!(e, Expression::Assign { .. }));
                let last = items.len().saturating_sub(1);
                let mut result_ty = UNKNOWN;
                if has_assign {
                    let mut local = env.clone();
                    for (i, item) in items.iter().enumerate() {
                        let exp = if i == last { expected } else { None };
                        let t = self.observe_expr_inner::<RECORD>(item, exp, &local);
                        if let Expression::Assign { name, .. } = item {
                            local.insert(name.clone(), t.clone());
                        }
                        result_ty = t;
                    }
                } else {
                    for (i, item) in items.iter().enumerate() {
                        let exp = if i == last { expected } else { None };
                        result_ty = self.observe_expr_inner::<RECORD>(item, exp, env);
                    }
                }
                result_ty
            }
            Expression::Assign { name, value } => {
                let want = env.get(name);
                self.observe_expr_inner::<RECORD>(value, want, env)
            }
            Expression::Tuple { items } => {
                let exp_vec_elt = expected.and_then(|e| match types::unwrap_alias(e) {
                    TypeDescriptor::Vector { elt_type, .. } => Some(elt_type.as_ref()),
                    _ => None,
                });
                let exp_tuple_tys = expected.and_then(|e| match types::unwrap_alias(e) {
                    TypeDescriptor::Tuple { types } => Some(types.as_slice()),
                    _ => None,
                });
                let has_known_expected =
                    expected.is_some_and(|e| !matches!(e, TypeDescriptor::Unknown));
                let has_spread = items.iter().any(|it| it.kind == "spread");
                let mut total_len: u32 = 0;
                let mut inferred_elt: Option<TypeDescriptor> = None;
                let mut inferred_tuple_tys: Vec<TypeDescriptor> =
                    if has_known_expected || has_spread {
                        Vec::new()
                    } else {
                        Vec::with_capacity(items.len())
                    };
                for (i, it) in items.iter().enumerate() {
                    if it.kind == "spread" {
                        let vt = self.observe_expr_inner::<RECORD>(&it.value, None, env);
                        if !has_known_expected {
                            match types::unwrap_alias(&vt) {
                                TypeDescriptor::Vector { length, elt_type } => {
                                    total_len = total_len.saturating_add(*length);
                                    if inferred_elt.is_none() {
                                        inferred_elt = Some((**elt_type).clone());
                                    }
                                }
                                TypeDescriptor::Tuple { types } => {
                                    total_len = total_len.saturating_add(
                                        u32::try_from(types.len()).unwrap_or(u32::MAX),
                                    );
                                }
                                _ => {}
                            }
                        }
                    } else {
                        let item_exp =
                            exp_vec_elt.or_else(|| exp_tuple_tys.and_then(|ts| ts.get(i)));
                        let vt = self.observe_expr_inner::<RECORD>(&it.value, item_exp, env);
                        if !has_known_expected {
                            if inferred_elt.is_none() && !matches!(vt, TypeDescriptor::Unknown) {
                                inferred_elt = Some(vt.clone());
                            }
                            if !has_spread {
                                inferred_tuple_tys.push(vt);
                            }
                            total_len = total_len.saturating_add(1);
                        }
                    }
                }
                if let Some(exp) = expected.filter(|e| !matches!(e, TypeDescriptor::Unknown)) {
                    exp.clone()
                } else if has_spread {
                    TypeDescriptor::Vector {
                        length: total_len,
                        elt_type: Box::new(inferred_elt.unwrap_or(UNKNOWN)),
                    }
                } else if items.is_empty() {
                    TypeDescriptor::Tuple { types: Vec::new() }
                } else if inferred_tuple_tys
                    .iter()
                    .all(|t| !matches!(t, TypeDescriptor::Unknown))
                {
                    let first = &inferred_tuple_tys[0];
                    if inferred_tuple_tys.iter().all(|t| t == first) {
                        TypeDescriptor::Vector {
                            length: total_len,
                            elt_type: Box::new(first.clone()),
                        }
                    } else {
                        TypeDescriptor::Tuple {
                            types: inferred_tuple_tys,
                        }
                    }
                } else {
                    UNKNOWN
                }
            }
            Expression::Vector { items } => {
                let mut total_len: u32 = 0;
                let mut elt: Option<TypeDescriptor> = None;
                for it in items {
                    let t = self.observe_expr_inner::<RECORD>(&it.value, None, env);
                    if it.kind == "spread" {
                        match types::unwrap_alias(&t) {
                            TypeDescriptor::Vector { length, elt_type } => {
                                total_len = total_len.saturating_add(*length);
                                if elt.is_none() {
                                    elt = Some((**elt_type).clone());
                                }
                            }
                            TypeDescriptor::Tuple { types } => {
                                total_len = total_len
                                    .saturating_add(u32::try_from(types.len()).unwrap_or(u32::MAX));
                            }
                            _ => {}
                        }
                    } else {
                        total_len = total_len.saturating_add(1);
                        if elt.is_none() && !matches!(t, TypeDescriptor::Unknown) {
                            elt = Some(t);
                        }
                    }
                }
                TypeDescriptor::Vector {
                    length: total_len,
                    elt_type: Box::new(elt.unwrap_or(UNKNOWN)),
                }
            }
            Expression::FieldToBytes { length, value, .. } => {
                if RECORD {
                    self.observe_expr_inner::<true>(value, None, env);
                }
                TypeDescriptor::Bytes { length: *length }
            }
            Expression::CastFromBytes { to, value, .. } => {
                if RECORD {
                    self.observe_expr_inner::<true>(value, None, env);
                }
                to.clone()
            }
            Expression::Fold {
                function,
                initial,
                arguments,
                ..
            } => {
                let mut elt_types = Vec::with_capacity(arguments.len());
                for a in arguments {
                    let coll_ty = a.get("value").map(rv_to_expr).map_or(UNKNOWN, |e| {
                        self.observe_expr_inner::<RECORD>(&e, None, env)
                    });
                    elt_types.push(vector_elt(&coll_ty));
                }
                let acc_ty = initial.get("value").map(rv_to_expr).map_or(UNKNOWN, |e| {
                    self.observe_expr_inner::<RECORD>(&e, None, env)
                });
                let mut params = vec![acc_ty.clone()];
                params.extend(elt_types);
                if let Some(name) = fref_name(function) {
                    if RECORD {
                        self.obs.push(((name.clone(), None), params));
                        self.obs_result.push(((name, None), acc_ty.clone()));
                    }
                    acc_ty
                } else if is_lambda(function) {
                    let lres =
                        self.observe_lambda::<RECORD>(function, &params, opt_ref(&acc_ty), env);
                    pick_type(acc_ty, lres)
                } else {
                    acc_ty
                }
            }
            Expression::Map {
                length,
                function,
                arguments,
            } => {
                let mut elt_types = Vec::with_capacity(arguments.len());
                for a in arguments {
                    let coll_ty = a.get("value").map(rv_to_expr).map_or(UNKNOWN, |e| {
                        self.observe_expr_inner::<RECORD>(&e, None, env)
                    });
                    elt_types.push(vector_elt(&coll_ty));
                }
                let fres = if let Some(name) = fref_name(function) {
                    let fres = self.sigs.get(&name).map_or(UNKNOWN, |s| s.result.clone());
                    if RECORD {
                        self.obs.push(((name, None), elt_types));
                    }
                    fres
                } else if is_lambda(function) {
                    self.observe_lambda::<RECORD>(function, &elt_types, None, env)
                } else {
                    UNKNOWN
                };
                TypeDescriptor::Vector {
                    length: length.as_u32().unwrap_or(0),
                    elt_type: Box::new(fres),
                }
            }
            Expression::AdtOp(inv) => inv.result_type.clone(),
            Expression::TupleRef { value, index } => {
                let vt = self.observe_expr_inner::<RECORD>(value, None, env);
                match (types::unwrap_alias(&vt), index.as_u32()) {
                    (TypeDescriptor::Vector { elt_type, .. }, _) => (**elt_type).clone(),
                    (TypeDescriptor::Tuple { types }, Some(i)) => {
                        types.get(i as usize).cloned().unwrap_or(UNKNOWN)
                    }
                    _ => UNKNOWN,
                }
            }
            Expression::TupleSlice {
                value,
                start,
                length,
                ..
            } => {
                let vt = self.observe_expr_inner::<RECORD>(value, None, env);
                let len_u32 = length.as_u32().unwrap_or(0);
                match types::unwrap_alias(&vt) {
                    TypeDescriptor::Vector { elt_type, .. } => TypeDescriptor::Vector {
                        length: len_u32,
                        elt_type: elt_type.clone(),
                    },
                    TypeDescriptor::Bytes { .. } => TypeDescriptor::Bytes { length: len_u32 },
                    TypeDescriptor::Tuple { types } => {
                        let s = start.as_u32().unwrap_or(0) as usize;
                        let e = (s + len_u32 as usize).min(types.len());
                        TypeDescriptor::Tuple {
                            types: types.get(s..e).unwrap_or(&[]).to_vec(),
                        }
                    }
                    _ => expected.cloned().unwrap_or(UNKNOWN),
                }
            }
            Expression::VectorRef { value, index, .. } => {
                let vt = self.observe_expr_inner::<RECORD>(value, None, env);
                if RECORD {
                    self.observe_expr_inner::<true>(index, None, env);
                }
                vector_elt(&vt)
            }
            Expression::BytesRef { value, index, .. } => {
                if RECORD {
                    self.observe_expr_inner::<true>(value, None, env);
                    self.observe_expr_inner::<true>(index, None, env);
                }
                byte_type()
            }
            Expression::BytesToVector { length, value } => {
                let vt = self.observe_expr_inner::<RECORD>(value, None, env);
                let len = match types::unwrap_alias(&vt) {
                    TypeDescriptor::Bytes { length } => *length,
                    _ => *length,
                };
                TypeDescriptor::Vector {
                    length: len,
                    elt_type: Box::new(byte_type()),
                }
            }
            Expression::VectorToBytes { length, value } => {
                let vt = self.observe_expr_inner::<RECORD>(value, None, env);
                let len = match types::unwrap_alias(&vt) {
                    TypeDescriptor::Vector { length, .. } => *length,
                    _ => *length,
                };
                TypeDescriptor::Bytes { length: len }
            }
            Expression::BytesSlice {
                value,
                start,
                length,
                ..
            } => {
                let vt = self.observe_expr_inner::<RECORD>(value, None, env);
                if RECORD {
                    self.observe_expr_inner::<true>(start, None, env);
                }
                match types::unwrap_alias(&vt) {
                    TypeDescriptor::Vector { elt_type, .. } => TypeDescriptor::Vector {
                        length: length.as_u32().unwrap_or(0),
                        elt_type: elt_type.clone(),
                    },
                    _ => TypeDescriptor::Bytes {
                        length: length.as_u32().unwrap_or(0),
                    },
                }
            }
            Expression::DowncastUnsigned { to_bits, value, .. } => {
                if RECORD {
                    self.observe_expr_inner::<true>(value, None, env);
                }
                TypeDescriptor::Uint {
                    maxval: *to_bits,
                    alignment_bytes: None,
                }
            }
            Expression::CastToField {
                field_type, value, ..
            } => {
                if RECORD {
                    self.observe_expr_inner::<true>(value, None, env);
                }
                field_type.descriptor()
            }
            Expression::CastFromEnum { to, value, .. } => {
                let vt = self.observe_expr_inner::<RECORD>(value, None, env);
                if let Some(exp) = expected.filter(|t| !matches!(t, TypeDescriptor::Unknown)) {
                    exp.clone()
                } else if !matches!(to, TypeDescriptor::Unknown) {
                    to.clone()
                } else if matches!(
                    types::unwrap_alias(&vt),
                    TypeDescriptor::Enum { .. } | TypeDescriptor::Boolean
                ) {
                    byte_type()
                } else {
                    vt
                }
            }
            Expression::CastToEnum { to, value, .. } => {
                if RECORD {
                    self.observe_expr_inner::<true>(value, None, env);
                }
                if matches!(to, TypeDescriptor::Unknown) {
                    expected.cloned().unwrap_or(UNKNOWN)
                } else {
                    to.clone()
                }
            }
            Expression::Default { of_type } => match (of_type, expected) {
                (TypeDescriptor::Vector { elt_type, .. }, Some(exp))
                    if matches!(elt_type.as_ref(), TypeDescriptor::Unknown)
                        && !matches!(exp, TypeDescriptor::Unknown) =>
                {
                    exp.clone()
                }
                (TypeDescriptor::Unknown, Some(exp)) if !matches!(exp, TypeDescriptor::Unknown) => {
                    exp.clone()
                }
                _ => of_type.clone(),
            },
            Expression::Emit {
                payload_length,
                payload,
                ..
            } => {
                if RECORD {
                    let payload_ty = TypeDescriptor::Bytes {
                        length: *payload_length,
                    };
                    self.observe_expr_inner::<true>(payload, Some(&payload_ty), env);
                }
                TypeDescriptor::Tuple { types: Vec::new() }
            }
            _ => expected.cloned().unwrap_or(UNKNOWN),
        }
    }

    fn observe_lambda<const RECORD: bool>(
        &mut self,
        function: &RuntimeValue,
        param_types: &[TypeDescriptor],
        expected_result: Option<&TypeDescriptor>,
        outer_env: &Env,
    ) -> TypeDescriptor {
        let Some(arg_defs) = function.get("arguments").and_then(RuntimeValue::as_array) else {
            return UNKNOWN;
        };
        let Some(body_rv) = function.get("body") else {
            return UNKNOWN;
        };
        let Some(body) = crate::value_encode::value_to_stmt(body_rv) else {
            return UNKNOWN;
        };
        let mut child_env = outer_env.clone();
        seed_env_from_refs(&body, &mut child_env);
        for (i, def) in arg_defs.iter().enumerate() {
            if let Some(name) = def.get("name").and_then(RuntimeValue::as_str)
                && let Some(ty) = param_types.get(i)
                && !matches!(ty, TypeDescriptor::Unknown)
            {
                child_env.insert(name.to_owned(), ty.clone());
            }
        }
        let exp = expected_result.cloned().unwrap_or(UNKNOWN);
        let res_ty = self.observe_stmt_inner::<RECORD>(&body, &exp, &mut child_env);
        pick_type(res_ty, exp)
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
                        binding: moonproof_ir::ir::BindingTarget {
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

    #[expect(
        clippy::too_many_lines,
        reason = "central IR expression inference dispatch"
    )]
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
                op,
                of_type,
                left,
                right,
                ..
            } => self.binop(op, of_type, *left, *right, env),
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
            Expression::TupleSlice {
                value,
                start,
                length,
                ..
            } => self.tuple_slice(value, start, length, expected, env),
            Expression::VectorRef { value, index, .. } => self.vector_ref(value, index, env),
            Expression::BytesRef { value, index, .. } => self.bytes_ref(value, index, env),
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
            Expression::CastFromEnum { from, to, value } => {
                self.cast_from_enum(from, to, value, expected, env)
            }
            Expression::CastToEnum { from, to, value } => {
                self.cast_to_enum(from, to, value, expected, env)
            }
            Expression::Default { of_type } => Self::expr_default(of_type, expected),
            Expression::Emit {
                event_version,
                event_tag,
                payload_length,
                payload,
                vm_ops,
            } => self.expr_emit(
                event_version,
                event_tag,
                payload_length,
                payload,
                vm_ops,
                env,
            ),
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
        let mut fields = types::struct_fields(&struct_ty).map(<[_]>::to_vec);
        let typed: Vec<(Expression, TypeDescriptor)> = arguments
            .into_iter()
            .enumerate()
            .map(|(i, a)| {
                let ft = fields
                    .as_ref()
                    .and_then(|f| f.get(i))
                    .map(|f| &f.field_type)
                    .filter(|t| !matches!(t, TypeDescriptor::Unknown));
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
        // If this is a synthesized inline struct (e.g. an event struct absent
        // from the descriptor table), populate any `Unknown` field types from
        // the inferred argument types.
        let struct_ty = match struct_ty {
            TypeDescriptor::Struct { name, mut elements }
                if elements
                    .iter()
                    .any(|f| matches!(f.field_type, TypeDescriptor::Unknown)) =>
            {
                for (f, (_, vt)) in elements.iter_mut().zip(&typed) {
                    if matches!(f.field_type, TypeDescriptor::Unknown)
                        && !matches!(vt, TypeDescriptor::Unknown)
                    {
                        f.field_type = vt.clone();
                    }
                }
                fields = Some(elements.clone());
                TypeDescriptor::Struct { name, elements }
            }
            other => other,
        };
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
        let exp_vec_elt = expected.and_then(|e| match types::unwrap_alias(e) {
            TypeDescriptor::Vector { elt_type, .. } => Some(elt_type.as_ref()),
            _ => None,
        });
        let exp_tuple_tys = expected.and_then(|e| match types::unwrap_alias(e) {
            TypeDescriptor::Tuple { types } => Some(types.as_slice()),
            _ => None,
        });
        let mut total_len: u32 = 0;
        let mut inferred_elt: Option<TypeDescriptor> = None;
        let mut inferred_tuple_tys: Vec<TypeDescriptor> = Vec::with_capacity(items.len());
        let has_spread = items.iter().any(|it| it.kind == "spread");
        let items = items
            .into_iter()
            .enumerate()
            .map(|(i, mut it)| {
                if it.kind == "spread" {
                    let (v, vt) = self.expr(it.value, None, env);
                    it.value = v;
                    match types::unwrap_alias(&vt) {
                        TypeDescriptor::Vector { length, elt_type } => {
                            it.length = Some(IntLit::from_u128(u128::from(*length)));
                            total_len = total_len.saturating_add(*length);
                            if inferred_elt.is_none() {
                                inferred_elt = Some((**elt_type).clone());
                            }
                        }
                        TypeDescriptor::Tuple { types } => {
                            let n = u32::try_from(types.len()).unwrap_or(u32::MAX);
                            it.length = Some(IntLit::from_u128(u128::from(n)));
                            total_len = total_len.saturating_add(n);
                        }
                        _ => {}
                    }
                    it
                } else {
                    let item_exp = exp_vec_elt.or_else(|| exp_tuple_tys.and_then(|ts| ts.get(i)));
                    let (v, vt) = self.expr(it.value, item_exp, env);
                    let v = match item_exp {
                        Some(target) => coerce(v, &vt, target),
                        None => v,
                    };
                    if inferred_elt.is_none() && !matches!(vt, TypeDescriptor::Unknown) {
                        inferred_elt = Some(vt.clone());
                    }
                    inferred_tuple_tys.push(vt);
                    total_len = total_len.saturating_add(1);
                    it.value = v;
                    it
                }
            })
            .collect();
        let ty = if let Some(exp) = expected.filter(|e| !matches!(e, TypeDescriptor::Unknown)) {
            exp.clone()
        } else if has_spread {
            TypeDescriptor::Vector {
                length: total_len,
                elt_type: Box::new(inferred_elt.unwrap_or(UNKNOWN)),
            }
        } else if inferred_tuple_tys.is_empty() {
            TypeDescriptor::Tuple { types: Vec::new() }
        } else if inferred_tuple_tys
            .iter()
            .all(|t| !matches!(t, TypeDescriptor::Unknown))
        {
            // If every element shares the same type, leave unknown unless context asks,
            // except preserve tuple type for multi-element heterogeneous tuples.
            let first = &inferred_tuple_tys[0];
            if inferred_tuple_tys.iter().all(|t| t == first) {
                TypeDescriptor::Vector {
                    length: total_len,
                    elt_type: Box::new(first.clone()),
                }
            } else {
                TypeDescriptor::Tuple {
                    types: inferred_tuple_tys,
                }
            }
        } else {
            UNKNOWN
        };
        (Expression::Tuple { items }, ty)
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
        let init_raw = initial
            .get("value")
            .map_or(Expression::Unimplemented, rv_to_expr);
        let (init_v, acc_ty) = self.expr(init_raw, None, env);
        let new_initial = obj2([("value", expr_to_rv(&init_v)), ("type", td_to_rv(&acc_ty))]);
        // The per-element function: params [acc, elt…], result acc.
        let mut params = vec![acc_ty.clone()];
        params.extend(elt_types);
        let (function, res_ty) = if let Some(name) = fref_name(&function) {
            self.obs.push(((name.clone(), None), params));
            self.obs_result.push(((name, None), acc_ty.clone()));
            (function, acc_ty)
        } else if is_lambda(&function) {
            let (typed_fn, lres) = self.type_lambda(function, &params, opt_ref(&acc_ty), env);
            (typed_fn, pick_type(acc_ty, lres))
        } else {
            (function, acc_ty)
        };
        (
            Expression::Fold {
                length,
                function,
                initial: new_initial,
                arguments: new_args,
            },
            res_ty,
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
        let (function, fres) = if let Some(name) = fref_name(&function) {
            let fres = self.sigs.get(&name).map_or(UNKNOWN, |s| s.result.clone());
            self.obs.push(((name, None), elt_types));
            (function, fres)
        } else if is_lambda(&function) {
            self.type_lambda(function, &elt_types, None, env)
        } else {
            (function, UNKNOWN)
        };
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

    /// Type an inline `lambda` inside `fold`/`map`: bind its parameters in a
    /// child env seeded with the element/accumulator types and any vm-op refs
    /// in the body, type the body statement, and re-encode the lambda node.
    fn type_lambda(
        &mut self,
        function: RuntimeValue,
        param_types: &[TypeDescriptor],
        expected_result: Option<&TypeDescriptor>,
        outer_env: &Env,
    ) -> (RuntimeValue, TypeDescriptor) {
        let Some(arg_defs) = function.get("arguments").and_then(RuntimeValue::as_array) else {
            return (function, UNKNOWN);
        };
        let Some(body_rv) = function.get("body") else {
            return (function, UNKNOWN);
        };
        let Some(body) = crate::value_encode::value_to_stmt(body_rv) else {
            return (function, UNKNOWN);
        };
        let mut child_env = outer_env.clone();
        seed_env_from_refs(&body, &mut child_env);
        let mut arg_names: Vec<String> = Vec::with_capacity(arg_defs.len());
        for (i, def) in arg_defs.iter().enumerate() {
            let name = def
                .get("name")
                .and_then(RuntimeValue::as_str)
                .unwrap_or("")
                .to_owned();
            if let Some(ty) = param_types.get(i)
                && !matches!(ty, TypeDescriptor::Unknown)
            {
                child_env.insert(name.clone(), ty.clone());
            }
            arg_names.push(name);
        }
        let exp = expected_result.cloned().unwrap_or(UNKNOWN);
        let (typed_body, res_ty) = self.stmt(body, &exp, &mut child_env);
        let final_res = pick_type(res_ty, exp);
        let typed_args = RuntimeValue::Array(
            arg_names
                .into_iter()
                .enumerate()
                .map(|(i, name)| {
                    let ty = child_env
                        .get(&name)
                        .cloned()
                        .or_else(|| param_types.get(i).cloned())
                        .unwrap_or(UNKNOWN);
                    obj2([
                        ("name", RuntimeValue::String(name)),
                        ("type", td_to_rv(&ty)),
                    ])
                })
                .collect(),
        );
        let lambda = obj2([
            ("kind", RuntimeValue::String("lambda".to_owned())),
            ("arguments", typed_args),
            ("body", crate::value_encode::stmt_to_value(&typed_body)),
            ("result-type", td_to_rv(&final_res)),
        ]);
        (lambda, final_res)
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
        let mut total_len: u32 = 0;
        let mut elt: Option<TypeDescriptor> = None;
        let items: Vec<TupleItem> = items
            .into_iter()
            .map(|mut it| {
                let (v, t) = self.expr(it.value, None, env);
                it.value = v;
                if it.kind == "spread" {
                    match types::unwrap_alias(&t) {
                        TypeDescriptor::Vector { length, elt_type } => {
                            it.length = Some(IntLit::from_u128(u128::from(*length)));
                            total_len = total_len.saturating_add(*length);
                            if elt.is_none() {
                                elt = Some((**elt_type).clone());
                            }
                        }
                        TypeDescriptor::Tuple { types } => {
                            let n = u32::try_from(types.len()).unwrap_or(u32::MAX);
                            it.length = Some(IntLit::from_u128(u128::from(n)));
                            total_len = total_len.saturating_add(n);
                        }
                        _ => {}
                    }
                } else {
                    total_len = total_len.saturating_add(1);
                    if elt.is_none() && !matches!(t, TypeDescriptor::Unknown) {
                        elt = Some(t);
                    }
                }
                it
            })
            .collect();
        (
            Expression::Vector { items },
            TypeDescriptor::Vector {
                length: total_len,
                elt_type: Box::new(elt.unwrap_or(UNKNOWN)),
            },
        )
    }

    fn tuple_slice(
        &mut self,
        value: Box<Expression>,
        start: IntLit,
        length: IntLit,
        expected: Option<&TypeDescriptor>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let (value, vt) = self.expr(*value, None, env);
        let len_u32 = length.as_u32().unwrap_or(0);
        let slice_ty = match types::unwrap_alias(&vt) {
            TypeDescriptor::Vector { elt_type, .. } => TypeDescriptor::Vector {
                length: len_u32,
                elt_type: elt_type.clone(),
            },
            TypeDescriptor::Bytes { .. } => TypeDescriptor::Bytes { length: len_u32 },
            TypeDescriptor::Tuple { types } => {
                let s = start.as_u32().unwrap_or(0) as usize;
                let e = (s + len_u32 as usize).min(types.len());
                TypeDescriptor::Tuple {
                    types: types.get(s..e).unwrap_or(&[]).to_vec(),
                }
            }
            _ => expected.cloned().unwrap_or(UNKNOWN),
        };
        (
            Expression::TupleSlice {
                value: Box::new(value),
                start,
                length,
                result_type: vt,
            },
            slice_ty,
        )
    }

    fn vector_ref(
        &mut self,
        value: Box<Expression>,
        index: Box<Expression>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let (value, vt) = self.expr(*value, None, env);
        let (index, _) = self.expr(*index, None, env);
        let elt = vector_elt(&vt);
        (
            Expression::VectorRef {
                value: Box::new(value),
                index: Box::new(index),
                result_type: vt,
            },
            elt,
        )
    }

    fn bytes_ref(
        &mut self,
        value: Box<Expression>,
        index: Box<Expression>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let (value, vt) = self.expr(*value, None, env);
        let (index, _) = self.expr(*index, None, env);
        (
            Expression::BytesRef {
                value: Box::new(value),
                index: Box::new(index),
                result_type: vt,
            },
            byte_type(),
        )
    }

    fn cast_from_enum(
        &mut self,
        from: TypeDescriptor,
        to: TypeDescriptor,
        value: Box<Expression>,
        expected: Option<&TypeDescriptor>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let (value, vt) = self.expr(*value, None, env);
        let target = expected
            .filter(|t| !matches!(t, TypeDescriptor::Unknown))
            .cloned()
            .unwrap_or_else(|| {
                if matches!(to, TypeDescriptor::Unknown) {
                    byte_type()
                } else {
                    to
                }
            });
        match types::unwrap_alias(&vt) {
            TypeDescriptor::Enum { .. } => (
                Expression::CastFromEnum {
                    from: vt,
                    to: target.clone(),
                    value: Box::new(value),
                },
                target,
            ),
            TypeDescriptor::Boolean => {
                // `BigInt(bool)` evaluates to `1n` / `0n` in JS.
                let one = coerce(
                    Expression::Literal {
                        value: RuntimeValue::Int(1),
                    },
                    &TypeDescriptor::Uint {
                        maxval: IntLit::from_i128(1),
                        alignment_bytes: None,
                    },
                    &target,
                );
                let zero = coerce(
                    Expression::Literal {
                        value: RuntimeValue::Int(0),
                    },
                    &TypeDescriptor::Uint {
                        maxval: IntLit::from_i128(0),
                        alignment_bytes: None,
                    },
                    &target,
                );
                (
                    Expression::If {
                        cond: Box::new(value),
                        then: Box::new(one),
                        r#else: Box::new(zero),
                    },
                    target,
                )
            }
            _ if matches!(from, TypeDescriptor::Enum { .. }) => (
                Expression::CastFromEnum {
                    from,
                    to: target.clone(),
                    value: Box::new(value),
                },
                target,
            ),
            _ => {
                let coerced = coerce(value, &vt, &target);
                (coerced, target)
            }
        }
    }

    fn cast_to_enum(
        &mut self,
        from: TypeDescriptor,
        to: TypeDescriptor,
        value: Box<Expression>,
        expected: Option<&TypeDescriptor>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let (value, vt) = self.expr(*value, None, env);
        let from = if matches!(from, TypeDescriptor::Unknown) {
            vt
        } else {
            from
        };
        let to = if matches!(to, TypeDescriptor::Unknown) {
            expected.cloned().unwrap_or(UNKNOWN)
        } else {
            to
        };
        (
            Expression::CastToEnum {
                from,
                to: to.clone(),
                value: Box::new(value),
            },
            to,
        )
    }

    fn expr_default(
        of_type: TypeDescriptor,
        expected: Option<&TypeDescriptor>,
    ) -> (Expression, TypeDescriptor) {
        let resolved = match (&of_type, expected) {
            (TypeDescriptor::Vector { elt_type, .. }, Some(exp))
                if matches!(elt_type.as_ref(), TypeDescriptor::Unknown)
                    && !matches!(exp, TypeDescriptor::Unknown) =>
            {
                exp.clone()
            }
            (TypeDescriptor::Unknown, Some(exp)) if !matches!(exp, TypeDescriptor::Unknown) => {
                exp.clone()
            }
            _ => of_type,
        };
        (
            Expression::Default {
                of_type: resolved.clone(),
            },
            resolved,
        )
    }

    fn expr_emit(
        &mut self,
        event_version: u32,
        event_tag: u32,
        payload_length: u32,
        payload: Box<Expression>,
        mut vm_ops: Vec<VmInstr>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let payload_ty = TypeDescriptor::Bytes {
            length: payload_length,
        };
        let (payload, _) = self.expr(*payload, Some(&payload_ty), env);
        // Keep the embedded `vm:ref` payload inside `vm_ops[0]` in sync with
        // the typed payload expression (e.g. `EltRef.index`, `New.of_type`).
        if let Some(push) = vm_ops.first_mut()
            && let Some(RuntimeValue::Object(sv)) = push.0.get_mut("value")
            && let Some(RuntimeValue::Array(vals)) = sv.get_mut("values")
            && let Some(RuntimeValue::Object(cell)) = vals.get_mut(2)
            && let Some(RuntimeValue::Object(ref_obj)) = cell.get_mut("value")
            && ref_obj.get("vm").and_then(RuntimeValue::as_str) == Some("ref")
        {
            ref_obj.insert("value".to_owned(), expr_to_rv(&payload));
        }
        (
            Expression::Emit {
                event_version,
                event_tag,
                payload_length,
                payload: Box::new(payload),
                vm_ops,
            },
            TypeDescriptor::Tuple { types: Vec::new() },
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

    // The source bound is the operand's `Uint` bound. If the operand is a
    // field element (`Field` or a foreign curve field), compactc emits the
    // exact same `if (t1 > Nn) throw; return t1;` arrow as for `Uint`
    // narrowing, whereas the IR distinguishes `cast-from-field` from
    // `downcast-unsigned`.
    fn downcast_unsigned(
        &mut self,
        from_bits: Option<IntLit>,
        to_bits: IntLit,
        value: Box<Expression>,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        let (value, vt) = self.expr(*value, None, env);
        let result = TypeDescriptor::Uint {
            maxval: to_bits,
            alignment_bytes: None,
        };
        if let Some(field_type) = FieldType::of_descriptor(types::unwrap_alias(&vt)) {
            return (
                Expression::CastFromField {
                    maxval: to_bits,
                    field_type,
                    value: Box::new(value),
                },
                result,
            );
        }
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
            result,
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

    /// Zero-clone read-only type probe (does not pollute call-site
    /// observations or allocate/clone any AST nodes).
    fn probe(&self, expr: &Expression, env: &Env) -> TypeDescriptor {
        let mut scratch = Inferrer {
            sigs: self.sigs,
            obs: Vec::new(),
            obs_result: Vec::new(),
            var_obs: Vec::new(),
            assign_types: Vec::new(),
        };
        scratch.observe_expr_inner::<false>(expr, None, env)
    }

    /// Decode a fold/map argument's `value` (a serialized expression),
    /// infer it, and return the typed expression + its (collection) type.
    fn type_maparg_value(&mut self, arg: &RuntimeValue, env: &Env) -> (Expression, TypeDescriptor) {
        let value = arg
            .get("value")
            .map_or(Expression::Unimplemented, rv_to_expr);
        self.expr(value, None, env)
    }

    fn binop(
        &mut self,
        op: String,
        explicit_type: Option<TypeDescriptor>,
        left: Expression,
        right: Expression,
        env: &Env,
    ) -> (Expression, TypeDescriptor) {
        if let Some(field_ty) =
            explicit_type.filter(|t| FieldType::of_descriptor(types::unwrap_alias(t)).is_some())
        {
            let (left, lt) = self.expr(left, Some(&field_ty), env);
            let (right, rt) = self.expr(right, Some(&field_ty), env);
            return (
                Expression::Binop {
                    op,
                    bits: None,
                    of_type: Some(field_ty.clone()),
                    left: Box::new(coerce(left, &lt, &field_ty)),
                    right: Box::new(coerce(right, &rt, &field_ty)),
                },
                field_ty,
            );
        }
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
        // the shape the MoonIr fork emits for the same source.
        let (bits, of_type) = if is_cmp {
            (uint_bits(&common), None)
        } else if matches!(types::unwrap_alias(&common), TypeDescriptor::Field) {
            // JS `+`/`-`/`*` (no explicit `addField`/`subField`/`mulField`) is
            // unsigned integer arithmetic, never BLS12-381 field arithmetic.
            (None, None)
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
    // the cast is the target type, which reaches here from the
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

/// The JS spells an enum value as its variant index, so a numeric type
/// learned from such a literal yields to an enum seen elsewhere.
fn pick_type(a: TypeDescriptor, b: TypeDescriptor) -> TypeDescriptor {
    if matches!(a, TypeDescriptor::Unknown)
        || (matches!(
            types::unwrap_alias(&a),
            TypeDescriptor::Uint { .. } | TypeDescriptor::Field
        ) && matches!(types::unwrap_alias(&b), TypeDescriptor::Enum { .. }))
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

fn rv_to_expr(rv: &RuntimeValue) -> Expression {
    crate::value_encode::value_to_expr(rv).unwrap_or(Expression::Unimplemented)
}

fn expr_to_rv(e: &Expression) -> RuntimeValue {
    crate::value_encode::expr_to_value(e)
}

fn td_to_rv(t: &TypeDescriptor) -> RuntimeValue {
    crate::value_encode::descriptor_to_value(t)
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
        RuntimeValue::Object(m) if m.get("kind").and_then(RuntimeValue::as_str) == Some("fref") => {
            m.get("name")
                .and_then(RuntimeValue::as_str)
                .map(str::to_owned)
        }
        _ => None,
    }
}

fn is_lambda(function: &RuntimeValue) -> bool {
    matches!(
        function.get("kind").and_then(RuntimeValue::as_str),
        Some("lambda")
    )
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
        TypeDescriptor::Bytes { .. } => byte_type(),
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
