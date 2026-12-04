//! Values for constructor and circuit arguments and witness results: the
//! same value on moonproof's side and, in the worker's typed wire
//! encoding, on the official runtime's. A [`Sample`] picks which: every
//! type's zero, every type's largest value, or a seeded random one.

use std::collections::HashMap;

use ethnum::U256;
use moonproof_ir::RuntimeValue;
use moonproof_ir::ir::{Argument, FieldType, TypeDescriptor};
use moonproof_vm::IrResult;
use moonproof_vm::witnesses::WitnessResult;
use serde_json::{Value, json};

/// The zero value of `ty` as moonproof represents it.
///
/// # Errors
///
/// When moonproof cannot encode a default for `ty`.
pub fn default_value(ty: &TypeDescriptor) -> Result<RuntimeValue, String> {
    let av = moonproof_vm::ir::descriptor::encode_default(ty).map_err(|e| e.to_string())?;
    moonproof_vm::decode_aligned_value_full(ty, &av).map_err(|e| e.to_string())
}

/// The zero value of `ty` in the worker's wire encoding (`$bi` bigints,
/// `$u8` byte arrays).
///
/// # Errors
///
/// For a type the worker has no encoding for.
pub fn default_wire(ty: &TypeDescriptor) -> Result<Value, String> {
    let zero = || json!({ "$bi": "0" });
    Ok(match ty {
        TypeDescriptor::Boolean => Value::Bool(false),
        TypeDescriptor::Field
        | TypeDescriptor::JubjubScalar
        | TypeDescriptor::Secp256k1Base
        | TypeDescriptor::Secp256k1Scalar
        | TypeDescriptor::Secp256r1Base
        | TypeDescriptor::Secp256r1Scalar
        | TypeDescriptor::Curve25519Base
        | TypeDescriptor::Curve25519Scalar
        | TypeDescriptor::Uint { .. } => zero(),
        TypeDescriptor::Bytes { length } => json!({ "$u8": "00".repeat(*length as usize) }),
        TypeDescriptor::Opaque { ts_type } if ts_type == "string" => Value::String(String::new()),
        TypeDescriptor::Opaque { ts_type } if ts_type == "Uint8Array" => json!({ "$u8": "" }),
        TypeDescriptor::Vector { elt_type, length } => Value::Array(
            (0..*length)
                .map(|_| default_wire(elt_type))
                .collect::<Result<_, _>>()?,
        ),
        TypeDescriptor::Tuple { types } => {
            Value::Array(types.iter().map(default_wire).collect::<Result<_, _>>()?)
        }
        TypeDescriptor::Struct { elements, .. } => {
            let mut fields = serde_json::Map::new();
            for f in elements {
                fields.insert(f.name.clone(), default_wire(&f.field_type)?);
            }
            Value::Object(fields)
        }
        TypeDescriptor::Enum { .. } => json!(0),
        TypeDescriptor::Alias { of, .. } => default_wire(of)?,
        TypeDescriptor::JubjubPoint | TypeDescriptor::Curve25519Point => {
            json!({ "x": zero(), "y": { "$bi": "1" } })
        }
        TypeDescriptor::Secp256k1Point | TypeDescriptor::Secp256r1Point => {
            json!({ "x": zero(), "y": zero(), "identity": true })
        }
        TypeDescriptor::Contract { .. } => json!({ "bytes": { "$u8": "00".repeat(32) } }),
        other => return Err(format!("no wire default for {other:?}")),
    })
}

/// Default arguments for a circuit or constructor, moonproof side: null
/// for none, the value for one, an array for several.
///
/// # Errors
///
/// When an argument type has no default.
pub fn default_args(args: &[Argument]) -> Result<RuntimeValue, String> {
    match args {
        [] => Ok(RuntimeValue::Null),
        [one] => default_value(&one.arg_type),
        many => Ok(RuntimeValue::Array(
            many.iter()
                .map(|a| default_value(&a.arg_type))
                .collect::<Result<_, _>>()?,
        )),
    }
}

/// Default arguments in the worker's wire encoding.
///
/// # Errors
///
/// When an argument type has no wire default.
pub fn default_wire_args(args: &[Argument]) -> Result<Vec<Value>, String> {
    args.iter().map(|a| default_wire(&a.arg_type)).collect()
}

/// Which value a run passes for every argument and witness result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sample {
    Zero,
    Max,
    Random(u64),
}

impl Sample {
    /// What a finding for this sample is filed under: the circuit's name,
    /// suffixed except for the zero sample.
    #[must_use]
    pub fn subject(self, name: &str) -> String {
        match self {
            Self::Zero => name.to_owned(),
            Self::Max => format!("{name}@max"),
            Self::Random(seed) => format!("{name}@random{seed}"),
        }
    }
}

/// The samples every circuit runs with.
pub const SAMPLES: [Sample; 4] = [
    Sample::Zero,
    Sample::Max,
    Sample::Random(1),
    Sample::Random(2),
];

/// The scalar field of BLS12-381, the native `Field`.
const FIELD_MODULUS: U256 = U256::from_words(
    0x73ed_a753_299d_7d48_3339_d808_09a1_d805,
    0x53bd_a402_fffe_5bfe_ffff_ffff_0000_0001,
);

/// splitmix64: enough for a reproducible spread of values.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn u256(&mut self) -> U256 {
        U256::from_words(
            u128::from(self.next()) << 64 | u128::from(self.next()),
            u128::from(self.next()) << 64 | u128::from(self.next()),
        )
    }

    /// Uniform enough in `0..=max`.
    fn up_to(&mut self, max: U256) -> U256 {
        if max == U256::MAX {
            self.u256()
        } else {
            self.u256() % (max + U256::ONE)
        }
    }
}

fn big(n: U256) -> Value {
    json!({ "$bi": n.to_string() })
}

/// A sampled value as moonproof accepts it before canonicalizing, and
/// in the worker's encoding.
fn loose(
    ty: &TypeDescriptor,
    sample: Sample,
    rng: &mut Rng,
) -> Result<(RuntimeValue, Value), String> {
    let pick = |rng: &mut Rng, max: U256| match sample {
        Sample::Zero => U256::ZERO,
        Sample::Max => max,
        Sample::Random(_) => rng.up_to(max),
    };
    Ok(match ty {
        TypeDescriptor::Boolean => {
            let b = match sample {
                Sample::Zero => false,
                Sample::Max => true,
                Sample::Random(_) => rng.next() & 1 == 1,
            };
            (RuntimeValue::Bool(b), Value::Bool(b))
        }
        TypeDescriptor::Uint { maxval, .. } => {
            let max = maxval.as_u256().ok_or("negative Uint bound")?;
            let n = pick(rng, max);
            (RuntimeValue::String(n.to_string()), big(n))
        }
        TypeDescriptor::Field => {
            let n = pick(rng, FIELD_MODULUS - U256::ONE);
            (RuntimeValue::Bytes(n.to_le_bytes().to_vec()), big(n))
        }
        t if FieldType::of_descriptor(t).is_some() => {
            let ft = FieldType::of_descriptor(t).ok_or("field type")?;
            let modulus = moonproof_vm::ir::curve::modulus_of(ft).ok_or("field modulus")?;
            let n = pick(rng, modulus - U256::ONE);
            (RuntimeValue::String(n.to_string()), big(n))
        }
        TypeDescriptor::Bytes { length } => {
            let bytes: Vec<u8> = (0..*length)
                .map(|_| match sample {
                    Sample::Zero => 0,
                    Sample::Max => u8::MAX,
                    Sample::Random(_) => rng.next().to_le_bytes()[0],
                })
                .collect();
            let wire = json!({ "$u8": hex::encode(&bytes) });
            (RuntimeValue::Bytes(bytes), wire)
        }
        TypeDescriptor::Opaque { ts_type } if ts_type == "string" => {
            let text = match sample {
                Sample::Zero => String::new(),
                Sample::Max => "x".repeat(64),
                Sample::Random(_) => format!("s{}", rng.next()),
            };
            (RuntimeValue::String(text.clone()), Value::String(text))
        }
        TypeDescriptor::Enum { elements, .. } => {
            let last = U256::from(
                u32::try_from(elements.len().saturating_sub(1)).map_err(|_| "enum too large")?,
            );
            let i = usize::try_from(pick(rng, last).as_u32()).map_err(|_| "enum index")?;
            let variant = elements.get(i).ok_or("enum variant")?;
            (RuntimeValue::String(variant.clone()), json!(i))
        }
        TypeDescriptor::Vector { elt_type, length } => {
            let (ours, wire): (Vec<_>, Vec<_>) = (0..*length)
                .map(|_| loose(elt_type, sample, rng))
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .unzip();
            (RuntimeValue::Array(ours), Value::Array(wire))
        }
        TypeDescriptor::Tuple { types } => {
            let (ours, wire): (Vec<_>, Vec<_>) = types
                .iter()
                .map(|t| loose(t, sample, rng))
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .unzip();
            (RuntimeValue::Array(ours), Value::Array(wire))
        }
        TypeDescriptor::Struct { elements, .. } => {
            let mut ours = std::collections::BTreeMap::new();
            let mut wire = serde_json::Map::new();
            for f in elements {
                let (o, w) = loose(&f.field_type, sample, rng)?;
                ours.insert(f.name.clone(), o);
                wire.insert(f.name.clone(), w);
            }
            (RuntimeValue::Object(ours), Value::Object(wire))
        }
        TypeDescriptor::Alias { of, .. } => loose(of, sample, rng)?,
        // Points, `Uint8Array` opaques and contract addresses keep their
        // zero: a random point is off its curve.
        other => (default_value(other)?, default_wire(other)?),
    })
}

/// `ty`'s value for `sample`, as moonproof holds it and in the worker's
/// encoding. moonproof's side goes through the descriptor's own encode
/// and decode, so it is the canonical form the interpreter produces.
///
/// # Errors
///
/// For a type either side has no encoding for.
pub fn sample_value(
    ty: &TypeDescriptor,
    sample: Sample,
    seed: u64,
) -> Result<(RuntimeValue, Value), String> {
    if sample == Sample::Zero {
        return Ok((default_value(ty)?, default_wire(ty)?));
    }
    let mut rng = Rng(seed);
    let (ours, wire) = loose(ty, sample, &mut rng)?;
    let av = moonproof_vm::encode_literal(ty, &ours).map_err(|e| e.to_string())?;
    let ours = moonproof_vm::decode_aligned_value_full(ty, &av).map_err(|e| e.to_string())?;
    Ok((ours, wire))
}

/// Arguments for `sample`, moonproof side (null for none, the value for
/// one, an array for several) and in the worker's encoding.
///
/// # Errors
///
/// When an argument type has no value for the sample.
pub fn sample_args(
    args: &[Argument],
    sample: Sample,
    seed: u64,
) -> Result<(RuntimeValue, Vec<Value>), String> {
    let mut ours = Vec::with_capacity(args.len());
    let mut wire = Vec::with_capacity(args.len());
    for (i, a) in args.iter().enumerate() {
        let (o, w) = sample_value(&a.arg_type, sample, seed ^ (i as u64 + 1) << 32)?;
        ours.push(o);
        wire.push(w);
    }
    let ours = match ours.len() {
        0 => RuntimeValue::Null,
        1 => ours.remove(0),
        _ => RuntimeValue::Array(ours),
    };
    Ok((ours, wire))
}

/// Witnesses that answer every call with one fixed value each and leave
/// private state unchanged.
#[derive(Debug)]
pub struct FixedWitnesses(pub HashMap<String, RuntimeValue>);

impl moonproof_vm::Witnesses for FixedWitnesses {
    fn invoke(
        &self,
        name: &str,
        _args: &RuntimeValue,
        private_state: &RuntimeValue,
    ) -> IrResult<WitnessResult> {
        let observed = self.0.get(name).cloned().ok_or_else(|| {
            moonproof_vm::IrDriverError::Witness(format!("unknown witness {name}"))
        })?;
        Ok(WitnessResult {
            observed,
            next_private_state: private_state.clone(),
        })
    }
}
