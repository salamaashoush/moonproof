//! Canonical ZKIR v3.2 JSON AST and immediate encoding helpers.
//!
//! Emits JSON directly consumable by `moonproof_ledger::zkir_v3::IrSource::load`
//! (version `{"major": 3, "minor": 2}`) with deterministic ordering and exact
//! little-endian hex immediate formatting.

use ethnum::U256;
use moonproof_runtime_ir::layout::{AtomLayout, FieldLayout};
use serde_json::{Map, Value, json};

/// ZKIR v3.2 major version.
pub const ZKIR_MAJOR_VERSION: u8 = 3;

/// ZKIR v3.2 minor version.
pub const ZKIR_MINOR_VERSION: u8 = 2;

/// Value types in ZKIR v3.2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ZkirType {
    /// Native BLS12-381 scalar field (`Scalar<BLS12-381>`).
    Native,
    /// Boolean (`Bool`).
    Bool,
    /// Single byte (`Byte`).
    Byte,
    /// Fixed-length byte string (`Bytes<N>`, `N >= 1`).
    Bytes(u32),
    /// Jubjub curve point (`Point<Jubjub>`).
    JubjubPoint,
    /// Jubjub scalar field (`Scalar<Jubjub>`).
    JubjubScalar,
    /// secp256k1 curve point (`Point<Secp256k1>`).
    Secp256k1Point,
    /// secp256k1 base field (`Base<Secp256k1>`).
    Secp256k1Base,
    /// secp256k1 scalar field (`Scalar<Secp256k1>`).
    Secp256k1Scalar,
    /// secp256r1 (P-256) curve point (`Point<Secp256r1>`).
    Secp256r1Point,
    /// secp256r1 base field (`Base<Secp256r1>`).
    Secp256r1Base,
    /// secp256r1 scalar field (`Scalar<Secp256r1>`).
    Secp256r1Scalar,
    /// Curve25519 Edwards point (`Point<Curve25519>`).
    Curve25519Point,
    /// Curve25519 base field (`Base<Curve25519>`).
    Curve25519Base,
    /// Curve25519 scalar field (`Scalar<Curve25519>`).
    Curve25519Scalar,
}

impl ZkirType {
    /// Canonical ZKIR v3.2 JSON type string.
    #[must_use]
    pub fn as_json_string(self) -> String {
        match self {
            Self::Native => "Scalar<BLS12-381>".to_owned(),
            Self::Bool => "Bool".to_owned(),
            Self::Byte => "Byte".to_owned(),
            Self::Bytes(n) => format!("Bytes<{n}>"),
            Self::JubjubPoint => "Point<Jubjub>".to_owned(),
            Self::JubjubScalar => "Scalar<Jubjub>".to_owned(),
            Self::Secp256k1Point => "Point<Secp256k1>".to_owned(),
            Self::Secp256k1Base => "Base<Secp256k1>".to_owned(),
            Self::Secp256k1Scalar => "Scalar<Secp256k1>".to_owned(),
            Self::Secp256r1Point => "Point<Secp256r1>".to_owned(),
            Self::Secp256r1Base => "Base<Secp256r1>".to_owned(),
            Self::Secp256r1Scalar => "Scalar<Secp256r1>".to_owned(),
            Self::Curve25519Point => "Point<Curve25519>".to_owned(),
            Self::Curve25519Base => "Base<Curve25519>".to_owned(),
            Self::Curve25519Scalar => "Scalar<Curve25519>".to_owned(),
        }
    }

    /// Number of raw native `Fr` elements produced by `Instruction::Encode` for this type.
    #[must_use]
    pub const fn encoded_len(self) -> usize {
        match self {
            Self::Native | Self::Bool | Self::Byte | Self::JubjubScalar => 1,
            Self::Bytes(n) => n.div_ceil(31) as usize,
            Self::JubjubPoint
            | Self::Secp256k1Base
            | Self::Secp256k1Scalar
            | Self::Secp256r1Base
            | Self::Secp256r1Scalar
            | Self::Curve25519Base
            | Self::Curve25519Scalar => 2,
            Self::Curve25519Point => 4,
            Self::Secp256k1Point | Self::Secp256r1Point => 5,
        }
    }
}

/// An operand in ZKIR v3.2: either a named `%...` SSA variable or a hex immediate.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ZkirOperand {
    /// Named SSA variable (always starts with `%`).
    Var(String),
    /// Canonical little-endian hex immediate (starts with `0x` or `-0x`).
    Imm(String),
}

impl ZkirOperand {
    /// Immediate `0` (`"0x00"`).
    #[must_use]
    pub fn zero() -> Self {
        Self::Imm("0x00".to_owned())
    }

    /// Immediate `1` (`"0x01"`).
    #[must_use]
    pub fn one() -> Self {
        Self::Imm("0x01".to_owned())
    }

    /// Immediate `-1` (`"-0x01"`).
    #[must_use]
    pub fn neg_one() -> Self {
        Self::Imm("-0x01".to_owned())
    }

    /// Immediate `-2` (`"-0x02"`).
    #[must_use]
    pub fn neg_two() -> Self {
        Self::Imm("-0x02".to_owned())
    }

    /// Encode a `u64` into a canonical little-endian hex immediate.
    #[must_use]
    pub fn imm_u64(v: u64) -> Self {
        Self::imm_le_bytes(&v.to_le_bytes())
    }

    /// Encode a `u128` into a canonical little-endian hex immediate.
    #[must_use]
    pub fn imm_u128(v: u128) -> Self {
        Self::imm_le_bytes(&v.to_le_bytes())
    }

    /// Encode a `U256` into a canonical little-endian hex immediate.
    #[must_use]
    pub fn imm_u256(v: U256) -> Self {
        Self::imm_le_bytes(&v.to_le_bytes())
    }

    /// Encode little-endian bytes into a canonical ZKIR hex immediate, trimming
    /// trailing zero bytes down to at least one byte (`"0x00"`).
    #[must_use]
    pub fn imm_le_bytes(le_bytes: &[u8]) -> Self {
        let mut end = le_bytes.len();
        while end > 1 && le_bytes[end - 1] == 0 {
            end -= 1;
        }
        if end == 0 {
            return Self::zero();
        }
        Self::Imm(format!("0x{}", hex::encode(&le_bytes[..end])))
    }

    /// Returns `true` if this operand is the constant immediate `"0x00"`.
    #[must_use]
    pub fn is_zero(&self) -> bool {
        matches!(self, Self::Imm(s) if s == "0x00")
    }

    /// Returns `true` if this operand is the constant immediate `"0x01"`.
    #[must_use]
    pub fn is_one(&self) -> bool {
        matches!(self, Self::Imm(s) if s == "0x01")
    }

    /// Returns `true` if this operand is a constant immediate (`Imm`).
    #[must_use]
    pub const fn is_imm(&self) -> bool {
        matches!(self, Self::Imm(_))
    }

    /// Raw string representation used in JSON serialization.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Var(s) | Self::Imm(s) => s.as_str(),
        }
    }

    /// Convert into a `serde_json::Value::String`.
    #[must_use]
    pub fn to_json(&self) -> Value {
        Value::String(self.as_str().to_owned())
    }
}

/// Convert a [`FieldLayout`] into the ZKIR v3.2 JSON `alignment` array expected
/// by `persistent_hash`, `keccak256`, and `sha512`.
#[must_use]
pub fn alignment_to_json(layout: &FieldLayout) -> Value {
    let segments: Vec<Value> = layout
        .atoms
        .iter()
        .map(|atom| match *atom {
            AtomLayout::Bytes { length } => json!({
                "tag": "atom",
                "value": { "tag": "bytes", "length": length }
            }),
            AtomLayout::Field => json!({
                "tag": "atom",
                "value": { "tag": "field" }
            }),
            AtomLayout::Compress => json!({
                "tag": "atom",
                "value": { "tag": "compress" }
            }),
        })
        .collect();
    Value::Array(segments)
}

/// Encode a [`FieldLayout`] as its `Alignment::field_repr()` operand sequence
/// for `impact` instructions (`[atom_count, atom_tag_0, ...]`).
#[must_use]
pub fn alignment_field_repr_operands(layout: &FieldLayout) -> Vec<ZkirOperand> {
    let mut ops = Vec::with_capacity(1 + layout.atoms.len());
    ops.push(ZkirOperand::imm_u64(
        u64::try_from(layout.atoms.len()).unwrap_or(u64::MAX),
    ));
    for atom in &layout.atoms {
        match *atom {
            AtomLayout::Bytes { length } => ops.push(ZkirOperand::imm_u64(u64::from(length))),
            AtomLayout::Compress => ops.push(ZkirOperand::neg_one()),
            AtomLayout::Field => ops.push(ZkirOperand::neg_two()),
        }
    }
    ops
}

/// Typed circuit input declaration in ZKIR v3.2.
#[derive(Debug, Clone)]
pub struct ZkirInput {
    pub name: String,
    pub val_t: ZkirType,
}

impl ZkirInput {
    #[must_use]
    pub fn to_json(&self) -> Value {
        let mut obj = Map::new();
        obj.insert("name".to_owned(), Value::String(self.name.clone()));
        obj.insert(
            "type".to_owned(),
            Value::String(self.val_t.as_json_string()),
        );
        Value::Object(obj)
    }
}

/// A complete ZKIR v3.2 circuit program ready to serialize to JSON.
#[derive(Debug, Clone)]
pub struct ZkirProgram {
    pub do_communications_commitment: bool,
    pub inputs: Vec<ZkirInput>,
    pub outputs: Vec<ZkirType>,
    pub instructions: Vec<Value>,
}

impl ZkirProgram {
    /// Serialize the program to canonical ZKIR v3.2 JSON.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let mut version = Map::new();
        version.insert("major".to_owned(), Value::from(ZKIR_MAJOR_VERSION));
        version.insert("minor".to_owned(), Value::from(ZKIR_MINOR_VERSION));

        let mut root = Map::new();
        root.insert("version".to_owned(), Value::Object(version));
        root.insert(
            "do_communications_commitment".to_owned(),
            Value::Bool(self.do_communications_commitment),
        );
        root.insert(
            "inputs".to_owned(),
            Value::Array(self.inputs.iter().map(ZkirInput::to_json).collect()),
        );
        root.insert(
            "outputs".to_owned(),
            Value::Array(
                self.outputs
                    .iter()
                    .map(|t| Value::String(t.as_json_string()))
                    .collect(),
            ),
        );
        root.insert(
            "instructions".to_owned(),
            Value::Array(self.instructions.clone()),
        );
        Value::Object(root)
    }
}

/// Instruction builder helpers producing exact ZKIR v3.2 JSON objects.
pub mod instr {
    use super::{FieldLayout, Value, ZkirOperand, ZkirType, alignment_to_json};
    use serde_json::json;

    #[must_use]
    pub fn add(a: &ZkirOperand, b: &ZkirOperand, output: &str) -> Value {
        json!({ "op": "add", "a": a.to_json(), "b": b.to_json(), "output": output })
    }

    #[must_use]
    pub fn mul(a: &ZkirOperand, b: &ZkirOperand, output: &str) -> Value {
        json!({ "op": "mul", "a": a.to_json(), "b": b.to_json(), "output": output })
    }

    #[must_use]
    pub fn neg(a: &ZkirOperand, output: &str) -> Value {
        json!({ "op": "neg", "a": a.to_json(), "output": output })
    }

    #[must_use]
    pub fn inv(a: &ZkirOperand, output: &str) -> Value {
        json!({ "op": "inv", "a": a.to_json(), "output": output })
    }

    #[must_use]
    pub fn not(a: &ZkirOperand, output: &str) -> Value {
        json!({ "op": "not", "a": a.to_json(), "output": output })
    }

    #[must_use]
    pub fn assert(cond: &ZkirOperand) -> Value {
        json!({ "op": "assert", "cond": cond.to_json() })
    }

    #[must_use]
    pub fn cond_select(bit: &ZkirOperand, a: &ZkirOperand, b: &ZkirOperand, output: &str) -> Value {
        json!({
            "op": "cond_select",
            "bit": bit.to_json(),
            "a": a.to_json(),
            "b": b.to_json(),
            "output": output
        })
    }

    #[must_use]
    pub fn constrain_bits(val: &ZkirOperand, bits: u32) -> Value {
        json!({ "op": "constrain_bits", "val": val.to_json(), "bits": bits })
    }

    #[must_use]
    pub fn constrain_eq(a: &ZkirOperand, b: &ZkirOperand) -> Value {
        json!({ "op": "constrain_eq", "a": a.to_json(), "b": b.to_json() })
    }

    #[must_use]
    pub fn constrain_to_boolean(val: &ZkirOperand) -> Value {
        json!({ "op": "constrain_to_boolean", "val": val.to_json() })
    }

    #[must_use]
    pub fn test_eq(a: &ZkirOperand, b: &ZkirOperand, output: &str) -> Value {
        json!({ "op": "test_eq", "a": a.to_json(), "b": b.to_json(), "output": output })
    }

    #[must_use]
    pub fn less_than(a: &ZkirOperand, b: &ZkirOperand, bits: u32, output: &str) -> Value {
        json!({
            "op": "less_than",
            "a": a.to_json(),
            "b": b.to_json(),
            "bits": bits,
            "output": output
        })
    }

    #[must_use]
    pub fn encode(input: &ZkirOperand, outputs: &[String]) -> Value {
        json!({ "op": "encode", "input": input.to_json(), "outputs": outputs })
    }

    #[must_use]
    pub fn public_input(guard: Option<&ZkirOperand>, val_t: ZkirType, output: &str) -> Value {
        json!({
            "op": "public_input",
            "guard": guard.map(ZkirOperand::to_json),
            "type": val_t.as_json_string(),
            "output": output
        })
    }

    #[must_use]
    pub fn private_input(guard: Option<&ZkirOperand>, val_t: ZkirType, output: &str) -> Value {
        json!({
            "op": "private_input",
            "guard": guard.map(ZkirOperand::to_json),
            "type": val_t.as_json_string(),
            "output": output
        })
    }

    #[must_use]
    pub fn impact(guard: &ZkirOperand, inputs: &[ZkirOperand]) -> Value {
        json!({
            "op": "impact",
            "guard": guard.to_json(),
            "inputs": inputs.iter().map(ZkirOperand::to_json).collect::<Vec<_>>()
        })
    }

    #[must_use]
    pub fn output(vals: &[ZkirOperand]) -> Value {
        json!({
            "op": "output",
            "vals": vals.iter().map(ZkirOperand::to_json).collect::<Vec<_>>()
        })
    }

    #[must_use]
    pub fn transient_hash(inputs: &[ZkirOperand], output: &str) -> Value {
        json!({
            "op": "transient_hash",
            "inputs": inputs.iter().map(ZkirOperand::to_json).collect::<Vec<_>>(),
            "output": output
        })
    }

    #[must_use]
    pub fn persistent_hash(layout: &FieldLayout, inputs: &[ZkirOperand], output: &str) -> Value {
        json!({
            "op": "persistent_hash",
            "alignment": alignment_to_json(layout),
            "inputs": inputs.iter().map(ZkirOperand::to_json).collect::<Vec<_>>(),
            "output": output
        })
    }

    #[must_use]
    pub fn keccak256(layout: &FieldLayout, inputs: &[ZkirOperand], output: &str) -> Value {
        json!({
            "op": "keccak256",
            "alignment": alignment_to_json(layout),
            "inputs": inputs.iter().map(ZkirOperand::to_json).collect::<Vec<_>>(),
            "output": output
        })
    }

    #[must_use]
    pub fn sha512(layout: &FieldLayout, inputs: &[ZkirOperand], output: &str) -> Value {
        json!({
            "op": "sha512",
            "alignment": alignment_to_json(layout),
            "inputs": inputs.iter().map(ZkirOperand::to_json).collect::<Vec<_>>(),
            "output": output
        })
    }

    #[must_use]
    pub fn hash_to_curve(inputs: &[ZkirOperand], output: &str) -> Value {
        json!({
            "op": "hash_to_curve",
            "inputs": inputs.iter().map(ZkirOperand::to_json).collect::<Vec<_>>(),
            "output": output
        })
    }

    #[must_use]
    pub fn ec_mul(a: &ZkirOperand, scalar: &ZkirOperand, output: &str) -> Value {
        json!({ "op": "ec_mul", "a": a.to_json(), "scalar": scalar.to_json(), "output": output })
    }

    #[must_use]
    pub fn ec_mul_generator(scalar: &ZkirOperand, output: &str) -> Value {
        json!({ "op": "ec_mul_generator", "scalar": scalar.to_json(), "output": output })
    }

    #[must_use]
    pub fn into_coordinates(point: &ZkirOperand, out_x: &str, out_y: &str) -> Value {
        json!({ "op": "into_coordinates", "point": point.to_json(), "outputs": [out_x, out_y] })
    }

    #[must_use]
    pub fn from_coordinates(x: &ZkirOperand, y: &ZkirOperand, output: &str) -> Value {
        json!({ "op": "from_coordinates", "inputs": [x.to_json(), y.to_json()], "output": output })
    }

    #[must_use]
    pub fn jubjub_scalar_from_native(native: &ZkirOperand, output: &str) -> Value {
        json!({
            "op": "jubjub_scalar_from_native",
            "native": native.to_json(),
            "output": output
        })
    }

    #[must_use]
    pub fn bytes_into_natives(bytes: &ZkirOperand, outputs: &[String]) -> Value {
        json!({ "op": "bytes_into_natives", "bytes": bytes.to_json(), "outputs": outputs })
    }

    #[must_use]
    pub fn bytes_from_natives(inputs: &[ZkirOperand], len: u32, output: &str) -> Value {
        json!({
            "op": "bytes_from_natives",
            "inputs": inputs.iter().map(ZkirOperand::to_json).collect::<Vec<_>>(),
            "len": len,
            "output": output
        })
    }

    #[must_use]
    pub fn to_bytes(input: &ZkirOperand, output: &str) -> Value {
        json!({ "op": "to_bytes", "input": input.to_json(), "output": output })
    }

    #[must_use]
    pub fn from_bytes(bytes: &ZkirOperand, val_t: ZkirType, output: &str) -> Value {
        json!({
            "op": "from_bytes",
            "bytes": bytes.to_json(),
            "type": val_t.as_json_string(),
            "output": output
        })
    }

    #[must_use]
    pub fn reverse(bytes: &ZkirOperand, output: &str) -> Value {
        json!({ "op": "reverse", "bytes": bytes.to_json(), "output": output })
    }

    #[must_use]
    pub fn slice(bytes: &ZkirOperand, start: u32, len: u32, output: &str) -> Value {
        json!({
            "op": "slice",
            "bytes": bytes.to_json(),
            "start": start,
            "len": len,
            "output": output
        })
    }

    #[must_use]
    pub fn nth(bytes: &ZkirOperand, index: u32, output: &str) -> Value {
        json!({ "op": "nth", "bytes": bytes.to_json(), "index": index, "output": output })
    }

    #[must_use]
    pub fn concat(inputs: &[ZkirOperand], output: &str) -> Value {
        json!({
            "op": "concat",
            "inputs": inputs.iter().map(ZkirOperand::to_json).collect::<Vec<_>>(),
            "output": output
        })
    }

    #[must_use]
    pub fn div_mod_power_of_two(
        val: &ZkirOperand,
        bits: u32,
        out_div: &str,
        out_mod: &str,
    ) -> Value {
        json!({
            "op": "div_mod_power_of_two",
            "val": val.to_json(),
            "bits": bits,
            "outputs": [out_div, out_mod]
        })
    }

    #[must_use]
    pub fn load_constant(val_t: ZkirType, encoding: &[ZkirOperand], output: &str) -> Value {
        json!({
            "op": "load_constant",
            "type": val_t.as_json_string(),
            "encoding": encoding.iter().map(ZkirOperand::to_json).collect::<Vec<_>>(),
            "output": output
        })
    }
}
