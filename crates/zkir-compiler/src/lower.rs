//! Direct single-IR lowering from [`moonproof_runtime_ir::MoonIr`] to Midnight ZKIR v3.2.
//!
//! Lowers statements, expressions, internal helper circuits (with cycle detection),
//! guarded straight-line SSA control flow, witnesses (`private_input`), ledger VM
//! operations (`impact` + `public_input`), and cryptographic intrinsics into canonical
//! ZKIR v3.2 JSON and [`moonproof_ledger::zkir_v3::IrSource`].

#![allow(clippy::similar_names)]

use std::collections::{BTreeMap, BTreeSet};
#[cfg(not(feature = "ledger8"))]
use std::io::Cursor;

use ethnum::{I256, U256};
use moonproof_ledger::onchain_runtime::state::EntryPointBuf;
use moonproof_runtime_ir::ir::{
    AdtOpInvocation, Argument, CircuitBody, ContractCircuitSig, Expression, FieldType, IntLit,
    MoonIr, Native, Statement, StructField, TupleItem, TypeDescriptor, VmInstr, Witness,
};
use moonproof_runtime_ir::layout::{
    AtomLayout, ChunkOrder, FR_BYTES_STORED, FieldLayout, bytes_field_slots, bytes_to_field_chunks,
    reorder_chunks, split_foreign_limbs, uint_byte_width,
};
use moonproof_runtime_ir::{RuntimeValue, canonical_intrinsic_name};
use serde_json::Value as JsonValue;

use crate::error::CompileError;
use crate::zkir::{
    ZkirInput, ZkirOperand, ZkirProgram, ZkirType, alignment_field_repr_operands, instr,
};

/// Maximum number of public inputs Midnight allows for a single contract circuit call.
pub const MAX_CALL_PUBLIC_INPUTS: usize = 65_536;

/// Native BLS12-381 scalar field bit length.
const FR_BITS: u32 = 255;

/// Native BLS12-381 scalar field prime modulus `r`.
const FR_MODULUS: U256 = U256::from_words(
    0x73ED_A753_299D_7D48_3339_D808_09A1_D805,
    0x53BD_A402_FFFE_5BFE_FFFF_FFFF_0000_0001,
);

/// Canonical Ed25519 compressed encoding of the Curve25519 basepoint `B`
/// (`y = 4/5 mod (2^255 - 19)`, sign bit 0).
const ED25519_GENERATOR_BYTES: [u8; 32] = [
    0x58, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66,
    0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66,
];

/// Compiled ZKIR v3.2 circuit output.
#[derive(Debug, Clone)]
pub struct CompiledCircuit {
    /// Exported circuit name.
    pub name: String,
    /// Canonical ZKIR v3.2 JSON representation.
    pub zkir_json: JsonValue,
    /// Total public inputs emitted (`binding_input` + communications commitment + `impact` inputs).
    pub public_inputs: usize,
    /// Deserialized Midnight ZKIR v3 `IrSource`, ready for `check`, `keygen`, and proving.
    #[cfg(not(feature = "ledger8"))]
    pub ir_source: moonproof_ledger::zkir_v3::IrSource,
}

/// Compile a single named circuit from [`MoonIr`] into canonical ZKIR v3.2 JSON.
pub fn compile_circuit_to_zkir_json(
    ir: &MoonIr,
    circuit_name: &str,
) -> Result<JsonValue, CompileError> {
    let circuit = find_circuit(ir, circuit_name, None)
        .ok_or_else(|| CompileError::CircuitNotFound(circuit_name.to_owned()))?;
    let (program, public_inputs) = lower_circuit(ir, circuit)?;
    if public_inputs > MAX_CALL_PUBLIC_INPUTS {
        return Err(CompileError::TooManyPublicInputs {
            circuit: circuit.name.clone(),
            count: public_inputs,
            limit: MAX_CALL_PUBLIC_INPUTS,
        });
    }
    Ok(program.to_json())
}

/// Compile a single named circuit from [`MoonIr`] into a live ZKIR v3 `IrSource`.
#[cfg(not(feature = "ledger8"))]
pub fn compile_circuit_to_ir_source(
    ir: &MoonIr,
    circuit_name: &str,
) -> Result<moonproof_ledger::zkir_v3::IrSource, CompileError> {
    let json = compile_circuit_to_zkir_json(ir, circuit_name)?;
    zkir_json_to_ir_source(&json)
}

/// Deserialize canonical ZKIR v3.2 JSON into [`moonproof_ledger::zkir_v3::IrSource`].
#[cfg(not(feature = "ledger8"))]
pub fn zkir_json_to_ir_source(
    json: &JsonValue,
) -> Result<moonproof_ledger::zkir_v3::IrSource, CompileError> {
    let bytes = serde_json::to_vec(json)
        .map_err(|e| CompileError::ZkirCodec(format!("failed to encode ZKIR JSON: {e}")))?;
    moonproof_ledger::zkir_v3::IrSource::load(Cursor::new(bytes))
        .map_err(|e| CompileError::ZkirCodec(format!("failed to load ZKIR v3.2 IrSource: {e}")))
}

/// Compile all exported `proof: true` circuits in `ir` to ZKIR v3.2, enforcing
/// [`MAX_CALL_PUBLIC_INPUTS`] on every circuit.
pub fn compile_contract_to_zkir(
    ir: &MoonIr,
) -> Result<BTreeMap<String, CompiledCircuit>, CompileError> {
    let mut compiled = BTreeMap::new();
    for circuit in &ir.circuits {
        if !circuit.exported || !circuit.proof {
            continue;
        }
        let (program, public_inputs) = lower_circuit(ir, circuit)?;
        if public_inputs > MAX_CALL_PUBLIC_INPUTS {
            return Err(CompileError::TooManyPublicInputs {
                circuit: circuit.name.clone(),
                count: public_inputs,
                limit: MAX_CALL_PUBLIC_INPUTS,
            });
        }
        let zkir_json = program.to_json();
        #[cfg(not(feature = "ledger8"))]
        let ir_source = zkir_json_to_ir_source(&zkir_json)?;
        compiled.insert(
            circuit.name.clone(),
            CompiledCircuit {
                name: circuit.name.clone(),
                zkir_json,
                public_inputs,
                #[cfg(not(feature = "ledger8"))]
                ir_source,
            },
        );
    }
    Ok(compiled)
}

/// A single SSA slot carrying its ZKIR operand and ZKIR type.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TypedSlot {
    operand: ZkirOperand,
    ir_type: ZkirType,
}

/// Lowered SSA representation of a [`MoonIr`] value.
///
/// Multi-chunk `Bytes<N>` atoms are stored as `ceil(N / 31)` `Native` slots in
/// FAB MSB-chunk-first order (`[msb_chunk, ..., lsb_chunk]`), matching
/// `AlignedValue::field_repr`, `ProofPreimage`, `impact`, and `persistent_hash`.
/// Conversions to/from ZKIR `Bytes<N>` instructions flip chunk order via
/// [`moonproof_runtime_ir::layout::reorder_chunks`].
#[derive(Debug, Clone)]
struct LoweredValue {
    ty: TypeDescriptor,
    slots: Vec<TypedSlot>,
}

impl LoweredValue {
    fn unit() -> Self {
        Self {
            ty: TypeDescriptor::Tuple { types: Vec::new() },
            slots: Vec::new(),
        }
    }

    fn single_native(ty: TypeDescriptor, operand: ZkirOperand) -> Self {
        Self {
            ty,
            slots: vec![TypedSlot {
                operand,
                ir_type: ZkirType::Native,
            }],
        }
    }

    fn single_typed(ty: TypeDescriptor, ir_type: ZkirType, operand: ZkirOperand) -> Self {
        Self {
            ty,
            slots: vec![TypedSlot { operand, ir_type }],
        }
    }

    fn expect_single_slot(&self, ctx: &str) -> Result<&TypedSlot, CompileError> {
        if self.slots.len() != 1 {
            return Err(CompileError::TypeError(format!(
                "{ctx}: expected 1 slot for type {}, got {}",
                self.ty,
                self.slots.len()
            )));
        }
        Ok(&self.slots[0])
    }

    fn expect_single_native(&self, ctx: &str) -> Result<&ZkirOperand, CompileError> {
        let slot = self.expect_single_slot(ctx)?;
        if slot.ir_type != ZkirType::Native {
            return Err(CompileError::TypeError(format!(
                "{ctx}: expected native scalar slot, got {:?}",
                slot.ir_type
            )));
        }
        Ok(&slot.operand)
    }
}

/// Stateful SSA lowering context for one top-level circuit.
struct Lowerer<'a> {
    ir: &'a MoonIr,
    next_id: usize,
    inputs: Vec<ZkirInput>,
    instructions: Vec<JsonValue>,
    env: BTreeMap<String, LoweredValue>,
    guard: ZkirOperand,
    call_stack: BTreeSet<(String, Option<u64>)>,
    impact_public_inputs: usize,
}

fn lower_circuit(ir: &MoonIr, circuit: &CircuitBody) -> Result<(ZkirProgram, usize), CompileError> {
    let do_communications_commitment = true;
    let mut lowerer = Lowerer {
        ir,
        next_id: 0,
        inputs: Vec::new(),
        instructions: Vec::new(),
        env: BTreeMap::new(),
        guard: ZkirOperand::one(),
        call_stack: BTreeSet::new(),
        impact_public_inputs: 0,
    };

    lowerer
        .call_stack
        .insert((circuit.internal_name.clone(), circuit.internal_uniq));

    // Declare circuit inputs and emit input range/type constraints.
    for arg in &circuit.arguments {
        let slot_types = descriptor_zkir_slots(&arg.arg_type)?;
        let mut slots = Vec::with_capacity(slot_types.len());
        for ir_type in slot_types {
            let var_name = lowerer.fresh_named(&arg.name);
            lowerer.inputs.push(ZkirInput {
                name: var_name.clone(),
                val_t: ir_type,
            });
            slots.push(TypedSlot {
                operand: ZkirOperand::Var(var_name),
                ir_type,
            });
        }
        let val = LoweredValue {
            ty: arg.arg_type.clone(),
            slots,
        };
        lowerer.emit_type_constraints(&val, false)?;
        lowerer.env.insert(arg.name.clone(), val);
    }

    // Lower circuit body.
    let result = lowerer.lower_stmt(&circuit.body, Some(&circuit.result_type))?;

    // Emit circuit outputs if result type has non-zero slots.
    let output_types = descriptor_zkir_slots(&circuit.result_type)?;
    if !output_types.is_empty() {
        let coerced = lowerer.coerce_value(result, &circuit.result_type)?;
        if coerced.slots.len() != output_types.len() {
            return Err(CompileError::TypeError(format!(
                "circuit `{}` returned {} slots, expected {} for {}",
                circuit.name,
                coerced.slots.len(),
                output_types.len(),
                circuit.result_type
            )));
        }
        let vals: Vec<ZkirOperand> = coerced.slots.into_iter().map(|s| s.operand).collect();
        lowerer.instructions.push(instr::output(&vals));
    }

    let public_inputs =
        1 + usize::from(do_communications_commitment) + lowerer.impact_public_inputs;

    let program = ZkirProgram {
        do_communications_commitment,
        inputs: lowerer.inputs,
        outputs: output_types,
        instructions: lowerer.instructions,
    };

    Ok((program, public_inputs))
}

impl<'a> Lowerer<'a> {
    fn fresh_var(&mut self) -> String {
        let id = self.next_id;
        self.next_id += 1;
        format!("%v.{id}")
    }

    fn fresh_named(&mut self, hint: &str) -> String {
        let id = self.next_id;
        self.next_id += 1;
        let sanitized: String = hint
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if sanitized.is_empty() {
            format!("%v.{id}")
        } else {
            format!("%{sanitized}.{id}")
        }
    }

    fn guard_opt(&self) -> Option<&ZkirOperand> {
        if self.guard.is_one() {
            None
        } else {
            Some(&self.guard)
        }
    }

    // -----------------------------------------------------------------------
    // Primitive gate emitters (with constant folding for guards)
    // -----------------------------------------------------------------------

    fn emit_not(&mut self, a: &ZkirOperand) -> ZkirOperand {
        if a.is_zero() {
            return ZkirOperand::one();
        }
        if a.is_one() {
            return ZkirOperand::zero();
        }
        let out = self.fresh_var();
        self.instructions.push(instr::not(a, &out));
        ZkirOperand::Var(out)
    }

    fn emit_and(&mut self, a: &ZkirOperand, b: &ZkirOperand) -> ZkirOperand {
        if a.is_zero() || b.is_zero() {
            return ZkirOperand::zero();
        }
        if a.is_one() {
            return b.clone();
        }
        if b.is_one() {
            return a.clone();
        }
        let out = self.fresh_var();
        self.instructions.push(instr::mul(a, b, &out));
        ZkirOperand::Var(out)
    }

    fn emit_or(&mut self, a: &ZkirOperand, b: &ZkirOperand) -> ZkirOperand {
        if a.is_one() || b.is_one() {
            return ZkirOperand::one();
        }
        if a.is_zero() {
            return b.clone();
        }
        if b.is_zero() {
            return a.clone();
        }
        let na = self.emit_not(a);
        let nb = self.emit_not(b);
        let nab = self.emit_and(&na, &nb);
        self.emit_not(&nab)
    }

    fn emit_add(&mut self, a: &ZkirOperand, b: &ZkirOperand) -> ZkirOperand {
        let out = self.fresh_var();
        self.instructions.push(instr::add(a, b, &out));
        ZkirOperand::Var(out)
    }

    fn emit_mul(&mut self, a: &ZkirOperand, b: &ZkirOperand) -> ZkirOperand {
        let out = self.fresh_var();
        self.instructions.push(instr::mul(a, b, &out));
        ZkirOperand::Var(out)
    }

    fn emit_neg(&mut self, a: &ZkirOperand) -> ZkirOperand {
        let out = self.fresh_var();
        self.instructions.push(instr::neg(a, &out));
        ZkirOperand::Var(out)
    }

    fn emit_cond_select_operand(
        &mut self,
        bit: &ZkirOperand,
        a: &ZkirOperand,
        b: &ZkirOperand,
    ) -> ZkirOperand {
        if bit.is_one() || a == b {
            return a.clone();
        }
        if bit.is_zero() {
            return b.clone();
        }
        let out = self.fresh_var();
        self.instructions.push(instr::cond_select(bit, a, b, &out));
        ZkirOperand::Var(out)
    }

    fn emit_cond_select_value(
        &mut self,
        bit: &ZkirOperand,
        a: &LoweredValue,
        b: &LoweredValue,
    ) -> Result<LoweredValue, CompileError> {
        if a.slots.len() != b.slots.len() {
            return Err(CompileError::TypeError(format!(
                "cond_select branch mismatch: {} ({} slots) vs {} ({} slots)",
                a.ty,
                a.slots.len(),
                b.ty,
                b.slots.len()
            )));
        }
        let mut slots = Vec::with_capacity(a.slots.len());
        for (sa, sb) in a.slots.iter().zip(&b.slots) {
            if sa.ir_type != sb.ir_type {
                return Err(CompileError::TypeError(format!(
                    "cond_select slot type mismatch: {:?} vs {:?}",
                    sa.ir_type, sb.ir_type
                )));
            }
            let op = self.emit_cond_select_operand(bit, &sa.operand, &sb.operand);
            slots.push(TypedSlot {
                operand: op,
                ir_type: sa.ir_type,
            });
        }
        Ok(LoweredValue {
            ty: a.ty.clone(),
            slots,
        })
    }

    fn emit_guarded_assert(&mut self, cond: &ZkirOperand) {
        let one = ZkirOperand::one();
        let guard = self.guard.clone();
        let guarded = self.emit_cond_select_operand(&guard, cond, &one);
        self.instructions.push(instr::assert(&guarded));
    }

    fn emit_guarded_inv(&mut self, slot: &TypedSlot) -> Result<TypedSlot, CompileError> {
        let one_op = self.load_field_one(slot.ir_type)?;
        let guard = self.guard.clone();
        let safe = self.emit_cond_select_operand(&guard, &slot.operand, &one_op);
        let out = self.fresh_var();
        self.instructions.push(instr::inv(&safe, &out));
        Ok(TypedSlot {
            operand: ZkirOperand::Var(out),
            ir_type: slot.ir_type,
        })
    }

    fn load_field_zero(&mut self, ir_type: ZkirType) -> Result<ZkirOperand, CompileError> {
        self.load_field_constant(ir_type, U256::ZERO)
    }

    fn load_field_one(&mut self, ir_type: ZkirType) -> Result<ZkirOperand, CompileError> {
        self.load_field_constant(ir_type, U256::ONE)
    }

    fn load_field_constant(
        &mut self,
        ir_type: ZkirType,
        value: U256,
    ) -> Result<ZkirOperand, CompileError> {
        match ir_type {
            ZkirType::Native => Ok(ZkirOperand::imm_u256(value)),
            ZkirType::JubjubScalar => {
                let out = self.fresh_var();
                self.instructions.push(instr::load_constant(
                    ir_type,
                    &[ZkirOperand::imm_u256(value)],
                    &out,
                ));
                Ok(ZkirOperand::Var(out))
            }
            ZkirType::Secp256k1Base
            | ZkirType::Secp256k1Scalar
            | ZkirType::Secp256r1Base
            | ZkirType::Secp256r1Scalar
            | ZkirType::Curve25519Base
            | ZkirType::Curve25519Scalar => {
                let ft = zkir_type_to_field_type(ir_type).ok_or_else(|| {
                    CompileError::TypeError(format!("not a field type: {ir_type:?}"))
                })?;
                let (lo, hi) = split_foreign_limbs(ft, value).ok_or_else(|| {
                    CompileError::InvalidIr(format!(
                        "constant {value} out of range for field {ft:?}"
                    ))
                })?;
                let out = self.fresh_var();
                self.instructions.push(instr::load_constant(
                    ir_type,
                    &[
                        ZkirOperand::imm_le_bytes(&lo),
                        ZkirOperand::imm_le_bytes(&hi),
                    ],
                    &out,
                ));
                Ok(ZkirOperand::Var(out))
            }
            other => Err(CompileError::TypeError(format!(
                "cannot load field constant for non-field type {other:?}"
            ))),
        }
    }

    fn emit_impact(&mut self, inputs: &[ZkirOperand]) {
        self.impact_public_inputs = self.impact_public_inputs.saturating_add(inputs.len());
        self.instructions.push(instr::impact(&self.guard, inputs));
    }

    // -----------------------------------------------------------------------
    // Range and type constraints
    // -----------------------------------------------------------------------

    fn emit_type_constraints(
        &mut self,
        val: &LoweredValue,
        guarded: bool,
    ) -> Result<(), CompileError> {
        let mut cursor = 0;
        self.emit_type_constraints_slice(&val.ty, &val.slots, &mut cursor, guarded)
    }

    fn emit_type_constraints_slice(
        &mut self,
        ty: &TypeDescriptor,
        slots: &[TypedSlot],
        cursor: &mut usize,
        guarded: bool,
    ) -> Result<(), CompileError> {
        match ty {
            TypeDescriptor::Boolean => {
                let slot = &slots[*cursor];
                *cursor += 1;
                self.instructions
                    .push(instr::constrain_to_boolean(&slot.operand));
            }
            TypeDescriptor::Field
            | TypeDescriptor::JubjubScalar
            | TypeDescriptor::Secp256k1Base
            | TypeDescriptor::Secp256k1Scalar
            | TypeDescriptor::Secp256r1Base
            | TypeDescriptor::Secp256r1Scalar
            | TypeDescriptor::Curve25519Base
            | TypeDescriptor::Curve25519Scalar
            | TypeDescriptor::JubjubPoint
            | TypeDescriptor::Secp256k1Point
            | TypeDescriptor::Secp256r1Point
            | TypeDescriptor::Curve25519Point
            | TypeDescriptor::Opaque { .. } => {
                *cursor += 1;
            }
            TypeDescriptor::Uint { maxval, .. } => {
                let slot = &slots[*cursor];
                *cursor += 1;
                self.emit_uint_range_check(&slot.operand, maxval, guarded)?;
            }
            TypeDescriptor::Counter => {
                let slot = &slots[*cursor];
                *cursor += 1;
                self.emit_uint_range_check(
                    &slot.operand,
                    &IntLit::from_u128(u128::from(u64::MAX)),
                    guarded,
                )?;
            }
            TypeDescriptor::Enum { elements, .. } => {
                let slot = &slots[*cursor];
                *cursor += 1;
                let max = elements.len().saturating_sub(1);
                let maxlit = IntLit::from_u128(max as u128);
                self.emit_uint_range_check(&slot.operand, &maxlit, guarded)?;
            }
            TypeDescriptor::Bytes { length } => {
                for bits in bytes_chunk_bit_widths_msb(*length) {
                    let slot = &slots[*cursor];
                    *cursor += 1;
                    self.instructions
                        .push(instr::constrain_bits(&slot.operand, bits));
                }
            }
            TypeDescriptor::Contract { .. } => {
                for bits in bytes_chunk_bit_widths_msb(32) {
                    let slot = &slots[*cursor];
                    *cursor += 1;
                    self.instructions
                        .push(instr::constrain_bits(&slot.operand, bits));
                }
            }
            TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of } => {
                self.emit_type_constraints_slice(of, slots, cursor, guarded)?;
            }
            TypeDescriptor::Tuple { types } => {
                for t in types {
                    self.emit_type_constraints_slice(t, slots, cursor, guarded)?;
                }
            }
            TypeDescriptor::Vector { length, elt_type } => {
                for _ in 0..*length {
                    self.emit_type_constraints_slice(elt_type, slots, cursor, guarded)?;
                }
            }
            TypeDescriptor::Struct { elements, .. } => {
                for field in elements {
                    self.emit_type_constraints_slice(&field.field_type, slots, cursor, guarded)?;
                }
            }
            other => {
                return Err(CompileError::TypeError(format!(
                    "cannot emit circuit constraints for non-flat type {other}"
                )));
            }
        }
        Ok(())
    }

    fn emit_uint_range_check(
        &mut self,
        val: &ZkirOperand,
        maxval: &IntLit,
        guarded: bool,
    ) -> Result<(), CompileError> {
        let max_u256 = int_lit_to_u256(maxval)?;
        let checked_val = if guarded && !self.guard.is_one() {
            let guard = self.guard.clone();
            let zero = ZkirOperand::zero();
            self.emit_cond_select_operand(&guard, val, &zero)
        } else {
            val.clone()
        };

        if max_u256 == U256::ZERO {
            if guarded && !self.guard.is_one() {
                let eq = self.fresh_var();
                self.instructions
                    .push(instr::test_eq(&checked_val, &ZkirOperand::zero(), &eq));
                self.emit_guarded_assert(&ZkirOperand::Var(eq));
            } else {
                self.instructions
                    .push(instr::constrain_eq(&checked_val, &ZkirOperand::zero()));
            }
            return Ok(());
        }

        let bits = u256_bit_width(max_u256);
        if bits >= FR_BITS {
            return Err(CompileError::TypeError(format!(
                "Uint bound {maxval} requires {bits} bits, exceeding native field width"
            )));
        }

        self.instructions
            .push(instr::constrain_bits(&checked_val, bits));

        let pow2_minus_1 = (U256::ONE << bits) - U256::ONE;
        if max_u256 < pow2_minus_1 {
            // Non-power-of-two upper bound: enforce `val < maxval + 1`.
            let limit = ZkirOperand::imm_u256(max_u256 + U256::ONE);
            let ok = self.fresh_var();
            self.instructions
                .push(instr::less_than(&checked_val, &limit, bits, &ok));
            if guarded && !self.guard.is_one() {
                self.emit_guarded_assert(&ZkirOperand::Var(ok));
            } else {
                self.instructions.push(instr::assert(&ZkirOperand::Var(ok)));
            }
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Encoding helpers (FAB MSB-first <-> ZKIR Bytes LSB-first & Encode)
    // -----------------------------------------------------------------------

    /// Flatten a [`LoweredValue`] into raw native `Scalar<BLS12-381>` operands
    /// in canonical FAB order (calling `encode` on curve/foreign-field slots).
    fn value_to_fab_native_operands(&mut self, val: &LoweredValue) -> Vec<ZkirOperand> {
        let mut out = Vec::new();
        for slot in &val.slots {
            match slot.ir_type {
                ZkirType::Native => out.push(slot.operand.clone()),
                ZkirType::Bytes(n) => {
                    let count = bytes_field_slots(n);
                    let mut lsb_names = Vec::with_capacity(count);
                    for _ in 0..count {
                        lsb_names.push(self.fresh_var());
                    }
                    self.instructions
                        .push(instr::bytes_into_natives(&slot.operand, &lsb_names));
                    let lsb_ops: Vec<ZkirOperand> =
                        lsb_names.into_iter().map(ZkirOperand::Var).collect();
                    let msb_ops =
                        reorder_chunks(&lsb_ops, ChunkOrder::LsbFirst, ChunkOrder::MsbFirst);
                    out.extend(msb_ops);
                }
                other => {
                    let width = other.encoded_len();
                    let mut names = Vec::with_capacity(width);
                    for _ in 0..width {
                        names.push(self.fresh_var());
                    }
                    self.instructions.push(instr::encode(&slot.operand, &names));
                    out.extend(names.into_iter().map(ZkirOperand::Var));
                }
            }
        }
        out
    }

    /// Convert a `Bytes<N>` [`LoweredValue`] (MSB-chunk-first native slots) into a
    /// ZKIR `Bytes<N>` SSA operand via `bytes_from_natives` (LSB-chunk-first).
    fn fab_bytes_to_zkir_bytes(
        &mut self,
        val: &LoweredValue,
        length: u32,
    ) -> Result<ZkirOperand, CompileError> {
        if length == 0 {
            return Err(CompileError::TypeError(
                "ZKIR Bytes<N> requires length >= 1".to_owned(),
            ));
        }
        let expected = bytes_field_slots(length);
        if val.slots.len() != expected {
            return Err(CompileError::TypeError(format!(
                "Bytes<{length}> expected {expected} field slots, got {}",
                val.slots.len()
            )));
        }
        let msb_ops: Vec<ZkirOperand> = val.slots.iter().map(|s| s.operand.clone()).collect();
        let lsb_ops = reorder_chunks(&msb_ops, ChunkOrder::MsbFirst, ChunkOrder::LsbFirst);
        let out = self.fresh_var();
        self.instructions
            .push(instr::bytes_from_natives(&lsb_ops, length, &out));
        Ok(ZkirOperand::Var(out))
    }

    /// Convert a ZKIR `Bytes<N>` SSA operand (LSB-chunk-first) into a `Bytes<N>`
    /// [`LoweredValue`] (FAB MSB-chunk-first native slots) via `bytes_into_natives`.
    fn zkir_bytes_to_fab_value(&mut self, bytes_op: &ZkirOperand, length: u32) -> LoweredValue {
        let count = bytes_field_slots(length);
        let mut lsb_names = Vec::with_capacity(count);
        for _ in 0..count {
            lsb_names.push(self.fresh_var());
        }
        self.instructions
            .push(instr::bytes_into_natives(bytes_op, &lsb_names));
        let lsb_ops: Vec<ZkirOperand> = lsb_names.into_iter().map(ZkirOperand::Var).collect();
        let msb_ops = reorder_chunks(&lsb_ops, ChunkOrder::LsbFirst, ChunkOrder::MsbFirst);
        let slots = msb_ops
            .into_iter()
            .map(|operand| TypedSlot {
                operand,
                ir_type: ZkirType::Native,
            })
            .collect();
        LoweredValue {
            ty: TypeDescriptor::Bytes { length },
            slots,
        }
    }

    /// Coerce a lowered value to match an expected target [`TypeDescriptor`] when
    /// compatible (e.g., `Alias`/`Cell` unwrap, `Uint` widening, `Contract` <-> `Bytes<32>`).
    fn coerce_value(
        &mut self,
        val: LoweredValue,
        target: &TypeDescriptor,
    ) -> Result<LoweredValue, CompileError> {
        let target_slots = descriptor_zkir_slots(target)?;
        if val.slots.len() == target_slots.len()
            && val
                .slots
                .iter()
                .zip(&target_slots)
                .all(|(s, t)| s.ir_type == *t)
        {
            return Ok(LoweredValue {
                ty: target.clone(),
                slots: val.slots,
            });
        }
        // Native `Field` -> `JubjubScalar`
        if matches!(target, TypeDescriptor::JubjubScalar)
            && val.slots.len() == 1
            && val.slots[0].ir_type == ZkirType::Native
        {
            let out = self.fresh_var();
            self.instructions.push(instr::jubjub_scalar_from_native(
                &val.slots[0].operand,
                &out,
            ));
            return Ok(LoweredValue::single_typed(
                target.clone(),
                ZkirType::JubjubScalar,
                ZkirOperand::Var(out),
            ));
        }
        Err(CompileError::TypeError(format!(
            "cannot coerce {} ({} slots) to {} ({} slots)",
            val.ty,
            val.slots.len(),
            target,
            target_slots.len()
        )))
    }

    // -----------------------------------------------------------------------
    // Statement lowering
    // -----------------------------------------------------------------------

    fn lower_stmt(
        &mut self,
        stmt: &Statement,
        expected_ty: Option<&TypeDescriptor>,
    ) -> Result<LoweredValue, CompileError> {
        match stmt {
            Statement::Noop => Ok(LoweredValue::unit()),
            Statement::Unimplemented => Err(CompileError::Unsupported(
                "Statement::Unimplemented sentinel in MoonIr".to_owned(),
            )),
            Statement::Seq { items } => {
                let mut last = LoweredValue::unit();
                let len = items.len();
                for (i, item) in items.iter().enumerate() {
                    let exp = if i + 1 == len { expected_ty } else { None };
                    last = self.lower_stmt(item, exp)?;
                }
                Ok(last)
            }
            Statement::Const { binding, value } => {
                let evaluated = self.lower_expr(value, Some(&binding.binding_type))?;
                let coerced = self.coerce_value(evaluated, &binding.binding_type)?;
                self.env.insert(binding.name.clone(), coerced);
                Ok(LoweredValue::unit())
            }
            Statement::ConstDestructure { bindings } => {
                for binding in bindings {
                    let default_val = self.lower_default(&binding.binding_type)?;
                    self.env.insert(binding.name.clone(), default_val);
                }
                Ok(LoweredValue::unit())
            }
            Statement::Expr { value } => self.lower_expr(value, expected_ty),
            Statement::If { cond, then, r#else } => {
                let cond_val = self.lower_expr(cond, Some(&TypeDescriptor::Boolean))?;
                let c = cond_val.expect_single_native("if condition")?.clone();

                let old_guard = self.guard.clone();
                let g_then = self.emit_and(&old_guard, &c);
                let not_c = self.emit_not(&c);
                let g_else = self.emit_and(&old_guard, &not_c);

                let env_before = self.env.clone();

                // Lower `then` branch.
                self.guard = g_then;
                let res_then = self.lower_stmt(then, expected_ty)?;
                let env_then = std::mem::replace(&mut self.env, env_before.clone());

                // Lower `else` branch (if present).
                self.guard = g_else;
                let res_else = if let Some(else_stmt) = r#else {
                    self.lower_stmt(else_stmt, expected_ty)?
                } else {
                    LoweredValue::unit()
                };
                let env_else = std::mem::replace(&mut self.env, env_before);

                self.guard = old_guard;

                // Merge any bindings present before the `if` that were mutated in either branch.
                let before_entries: Vec<(String, LoweredValue)> = self
                    .env
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                let mut merged_env = self.env.clone();
                for (name, before_val) in &before_entries {
                    let t_val = env_then.get(name).unwrap_or(before_val);
                    let e_val = env_else.get(name).unwrap_or(before_val);
                    if t_val.slots != e_val.slots {
                        let merged = self.emit_cond_select_value(&c, t_val, e_val)?;
                        merged_env.insert(name.clone(), merged);
                    }
                }
                self.env = merged_env;

                if r#else.is_some() {
                    if res_then.slots.is_empty() && res_else.slots.is_empty() {
                        Ok(LoweredValue::unit())
                    } else if res_then.slots.len() == res_else.slots.len() {
                        self.emit_cond_select_value(&c, &res_then, &res_else)
                    } else {
                        Err(CompileError::InvalidIr(format!(
                            "Statement::If branch slot mismatch: then has {} slots ({}) vs else has {} slots ({})",
                            res_then.slots.len(),
                            res_then.ty,
                            res_else.slots.len(),
                            res_else.ty
                        )))
                    }
                } else {
                    Ok(LoweredValue::unit())
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Expression lowering
    // -----------------------------------------------------------------------

    #[allow(clippy::too_many_lines)]
    fn lower_expr(
        &mut self,
        expr: &Expression,
        expected_ty: Option<&TypeDescriptor>,
    ) -> Result<LoweredValue, CompileError> {
        match expr {
            Expression::Var { name } => self
                .env
                .get(name)
                .cloned()
                .ok_or_else(|| CompileError::UnboundVariable(name.clone())),

            Expression::Literal { value } => self.lower_literal(value, expected_ty),

            Expression::Default { of_type } => self.lower_default(of_type),

            Expression::EnumRef { of_type, variant } => match of_type {
                TypeDescriptor::Enum { name, elements } => {
                    let idx = elements.iter().position(|e| e == variant).ok_or_else(|| {
                        CompileError::InvalidIr(format!("enum `{name}` has no variant `{variant}`"))
                    })?;
                    Ok(LoweredValue::single_native(
                        of_type.clone(),
                        ZkirOperand::imm_u64(idx as u64),
                    ))
                }
                other => Err(CompileError::TypeError(format!(
                    "EnumRef descriptor is not an Enum: {other}"
                ))),
            },

            Expression::Seq { items } => {
                let mut last = LoweredValue::unit();
                let len = items.len();
                for (i, item) in items.iter().enumerate() {
                    let exp = if i + 1 == len { expected_ty } else { None };
                    last = self.lower_expr(item, exp)?;
                }
                Ok(last)
            }

            Expression::Assign { name, value } => {
                let target_ty = self.env.get(name).map(|v| v.ty.clone());
                let evaluated = self.lower_expr(value, target_ty.as_ref().or(expected_ty))?;
                let coerced = if let Some(ref ty) = target_ty {
                    self.coerce_value(evaluated, ty)?
                } else {
                    evaluated
                };
                self.env.insert(name.clone(), coerced.clone());
                Ok(coerced)
            }

            Expression::If { cond, then, r#else } => {
                let cond_val = self.lower_expr(cond, Some(&TypeDescriptor::Boolean))?;
                let c = cond_val.expect_single_native("if expr condition")?.clone();

                let old_guard = self.guard.clone();
                let g_then = self.emit_and(&old_guard, &c);
                let not_c = self.emit_not(&c);
                let g_else = self.emit_and(&old_guard, &not_c);

                let env_before = self.env.clone();

                self.guard = g_then;
                let res_then = self.lower_expr(then, expected_ty)?;
                let env_then = std::mem::replace(&mut self.env, env_before.clone());

                self.guard = g_else;
                let res_else = self.lower_expr(r#else, expected_ty.or(Some(&res_then.ty)))?;
                let env_else = std::mem::replace(&mut self.env, env_before);

                self.guard = old_guard;

                let before_entries: Vec<(String, LoweredValue)> = self
                    .env
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                let mut merged_env = self.env.clone();
                for (name, before_val) in &before_entries {
                    let t_val = env_then.get(name).unwrap_or(before_val);
                    let e_val = env_else.get(name).unwrap_or(before_val);
                    if t_val.slots != e_val.slots {
                        let merged = self.emit_cond_select_value(&c, t_val, e_val)?;
                        merged_env.insert(name.clone(), merged);
                    }
                }
                self.env = merged_env;

                self.emit_cond_select_value(&c, &res_then, &res_else)
            }

            Expression::Assert { cond, .. } => {
                let cond_val = self.lower_expr(cond, Some(&TypeDescriptor::Boolean))?;
                let c = cond_val.expect_single_native("assert condition")?.clone();
                self.emit_guarded_assert(&c);
                Ok(LoweredValue::unit())
            }

            Expression::Not { value } => {
                let v = self.lower_expr(value, Some(&TypeDescriptor::Boolean))?;
                let b = v.expect_single_native("not operand")?.clone();
                let res = self.emit_not(&b);
                Ok(LoweredValue::single_native(TypeDescriptor::Boolean, res))
            }

            Expression::And { left, right } => {
                let l = self.lower_expr(left, Some(&TypeDescriptor::Boolean))?;
                let lb = l.expect_single_native("and lhs")?.clone();
                // Short-circuit side effects on `right` by threading `guard && lb`.
                let old_guard = self.guard.clone();
                self.guard = self.emit_and(&old_guard, &lb);
                let r = self.lower_expr(right, Some(&TypeDescriptor::Boolean))?;
                self.guard = old_guard;
                let rb = r.expect_single_native("and rhs")?.clone();
                let res = self.emit_and(&lb, &rb);
                Ok(LoweredValue::single_native(TypeDescriptor::Boolean, res))
            }

            Expression::Or { left, right } => {
                let l = self.lower_expr(left, Some(&TypeDescriptor::Boolean))?;
                let lb = l.expect_single_native("or lhs")?.clone();
                let not_lb = self.emit_not(&lb);
                let old_guard = self.guard.clone();
                self.guard = self.emit_and(&old_guard, &not_lb);
                let r = self.lower_expr(right, Some(&TypeDescriptor::Boolean))?;
                self.guard = old_guard;
                let rb = r.expect_single_native("or rhs")?.clone();
                let res = self.emit_or(&lb, &rb);
                Ok(LoweredValue::single_native(TypeDescriptor::Boolean, res))
            }

            Expression::Eq {
                of_type,
                left,
                right,
            } => {
                let eq = self.lower_equality(of_type.as_ref(), left, right)?;
                Ok(LoweredValue::single_native(TypeDescriptor::Boolean, eq))
            }

            Expression::Neq {
                of_type,
                left,
                right,
            } => {
                let eq = self.lower_equality(of_type.as_ref(), left, right)?;
                let neq = self.emit_not(&eq);
                Ok(LoweredValue::single_native(TypeDescriptor::Boolean, neq))
            }

            Expression::Binop {
                op,
                bits,
                of_type,
                left,
                right,
            } => self.lower_binop(op, *bits, of_type.as_ref(), left, right, expected_ty),

            Expression::Tuple { items } => self.lower_tuple_or_vector(items, expected_ty, false),
            Expression::Vector { items } => self.lower_tuple_or_vector(items, expected_ty, true),

            Expression::New { of_type, arguments } => {
                let TypeDescriptor::Struct { elements, .. } = unwrap_alias(of_type) else {
                    return Err(CompileError::TypeError(format!(
                        "New target is not a Struct: {of_type}"
                    )));
                };
                if arguments.len() != elements.len() {
                    return Err(CompileError::InvalidIr(format!(
                        "New {of_type}: expected {} fields, got {}",
                        elements.len(),
                        arguments.len()
                    )));
                }
                let mut slots = Vec::new();
                for (arg_expr, field) in arguments.iter().zip(elements) {
                    let val = self.lower_expr(arg_expr, Some(&field.field_type))?;
                    let coerced = self.coerce_value(val, &field.field_type)?;
                    slots.extend(coerced.slots);
                }
                Ok(LoweredValue {
                    ty: of_type.clone(),
                    slots,
                })
            }

            Expression::EltRef {
                value,
                field,
                index,
            } => {
                let base = self.lower_expr(value, None)?;
                let TypeDescriptor::Struct { elements, name } = unwrap_alias(&base.ty) else {
                    return Err(CompileError::TypeError(format!(
                        "EltRef `.{field}` on non-struct type {}",
                        base.ty
                    )));
                };
                let target_idx = elements
                    .iter()
                    .position(|f| f.name == *field)
                    .or_else(|| index.as_u32().map(|i| i as usize))
                    .ok_or_else(|| {
                        CompileError::TypeError(format!("struct `{name}` has no field `{field}`"))
                    })?;
                let mut offset = 0;
                for (i, sf) in elements.iter().enumerate() {
                    let w = descriptor_zkir_slots(&sf.field_type)?.len();
                    if i == target_idx {
                        return Ok(LoweredValue {
                            ty: sf.field_type.clone(),
                            slots: base.slots[offset..offset + w].to_vec(),
                        });
                    }
                    offset += w;
                }
                Err(CompileError::TypeError(format!(
                    "struct `{name}` field index {target_idx} out of bounds"
                )))
            }

            Expression::TupleRef { value, index } => {
                let base = self.lower_expr(value, None)?;
                let idx = index.as_u32().ok_or_else(|| {
                    CompileError::InvalidIr(format!("TupleRef index out of u32: {index}"))
                })? as usize;
                Self::project_sequence_index(&base, idx)
            }

            Expression::TupleSlice {
                value,
                start,
                length,
                result_type,
            } => {
                let base = self.lower_expr(value, None)?;
                let s = start.as_u32().ok_or_else(|| {
                    CompileError::InvalidIr(format!("TupleSlice start out of u32: {start}"))
                })? as usize;
                let l = length.as_u32().ok_or_else(|| {
                    CompileError::InvalidIr(format!("TupleSlice length out of u32: {length}"))
                })? as usize;
                Self::project_sequence_slice(&base, s, l, result_type)
            }

            Expression::VectorRef {
                value,
                index,
                result_type,
            } => {
                let base = self.lower_expr(value, None)?;
                if let Some(const_idx) = try_const_usize(index) {
                    return Self::project_sequence_index(&base, const_idx);
                }
                // Dynamic index: enforce `index < length` under the current guard, then
                // select across all vector elements using `test_eq` + `cond_select`.
                let idx_val = self.lower_expr(index, None)?;
                let idx_op = idx_val.expect_single_native("vector index")?.clone();
                let TypeDescriptor::Vector { length, elt_type } = unwrap_alias(&base.ty) else {
                    return Err(CompileError::TypeError(format!(
                        "VectorRef on non-vector type {}",
                        base.ty
                    )));
                };
                if *length == 0 {
                    return Err(CompileError::InvalidIr(
                        "VectorRef on empty vector".to_owned(),
                    ));
                }
                let safe_idx = if self.guard.is_one() {
                    idx_op
                } else {
                    let g = self.guard.clone();
                    let z = ZkirOperand::zero();
                    self.emit_cond_select_operand(&g, &idx_op, &z)
                };
                let len_bits = u256_bit_width(U256::from(*length)).max(1);
                self.instructions
                    .push(instr::constrain_bits(&safe_idx, len_bits));
                let in_bounds = self.fresh_var();
                self.instructions.push(instr::less_than(
                    &safe_idx,
                    &ZkirOperand::imm_u64(u64::from(*length)),
                    len_bits,
                    &in_bounds,
                ));
                self.emit_guarded_assert(&ZkirOperand::Var(in_bounds));

                let elt_w = descriptor_zkir_slots(elt_type)?.len();
                let mut acc = LoweredValue {
                    ty: result_type.clone(),
                    slots: base.slots[0..elt_w].to_vec(),
                };
                for i in 1..(*length as usize) {
                    let eq = self.fresh_var();
                    self.instructions.push(instr::test_eq(
                        &safe_idx,
                        &ZkirOperand::imm_u64(i as u64),
                        &eq,
                    ));
                    let cand = LoweredValue {
                        ty: result_type.clone(),
                        slots: base.slots[i * elt_w..(i + 1) * elt_w].to_vec(),
                    };
                    acc = self.emit_cond_select_value(&ZkirOperand::Var(eq), &cand, &acc)?;
                }
                Ok(acc)
            }

            Expression::VectorSlice {
                value,
                start,
                length,
                result_type,
            } => {
                let base = self.lower_expr(value, None)?;
                let s = try_const_usize(start).ok_or_else(|| {
                    CompileError::Unsupported(
                        "VectorSlice with non-constant start index in ZKIR".to_owned(),
                    )
                })?;
                let l = length.as_u32().ok_or_else(|| {
                    CompileError::InvalidIr(format!("VectorSlice length out of u32: {length}"))
                })? as usize;
                Self::project_sequence_slice(&base, s, l, result_type)
            }

            Expression::BytesRef {
                value,
                index,
                result_type,
            } => {
                let base = self.lower_expr(value, None)?;
                let TypeDescriptor::Bytes { length } = unwrap_alias(&base.ty) else {
                    return Err(CompileError::TypeError(format!(
                        "BytesRef on non-Bytes type {}",
                        base.ty
                    )));
                };
                let idx = try_const_u32(index).ok_or_else(|| {
                    CompileError::Unsupported("BytesRef with non-constant index".to_owned())
                })?;
                let bytes_op = self.fab_bytes_to_zkir_bytes(&base, *length)?;
                let byte_var = self.fresh_var();
                self.instructions
                    .push(instr::nth(&bytes_op, idx, &byte_var));
                let out_var = self.fresh_var();
                self.instructions.push(instr::encode(
                    &ZkirOperand::Var(byte_var),
                    std::slice::from_ref(&out_var),
                ));
                Ok(LoweredValue::single_native(
                    result_type.clone(),
                    ZkirOperand::Var(out_var),
                ))
            }

            Expression::BytesSlice {
                value,
                start,
                length,
                result_type,
            } => {
                let base = self.lower_expr(value, None)?;
                let TypeDescriptor::Bytes { length: src_len } = unwrap_alias(&base.ty) else {
                    return Err(CompileError::TypeError(format!(
                        "BytesSlice on non-Bytes type {}",
                        base.ty
                    )));
                };
                let s = try_const_u32(start).ok_or_else(|| {
                    CompileError::Unsupported("BytesSlice with non-constant start".to_owned())
                })?;
                let l = length.as_u32().ok_or_else(|| {
                    CompileError::InvalidIr(format!("BytesSlice length out of u32: {length}"))
                })?;
                if l == 0 {
                    return Ok(LoweredValue {
                        ty: result_type.clone(),
                        slots: Vec::new(),
                    });
                }
                let bytes_op = self.fab_bytes_to_zkir_bytes(&base, *src_len)?;
                let sliced = self.fresh_var();
                self.instructions
                    .push(instr::slice(&bytes_op, s, l, &sliced));
                Ok(self.zkir_bytes_to_fab_value(&ZkirOperand::Var(sliced), l))
            }

            Expression::Cast { to, value } | Expression::SafeCast { to, value, .. } => {
                self.lower_cast(value, to)
            }

            Expression::DowncastUnsigned { to_bits, value, .. } => {
                let v = self.lower_expr(value, None)?;
                let op = v.expect_single_native("downcast-unsigned")?.clone();
                let bits = to_bits.as_u32().ok_or_else(|| {
                    CompileError::InvalidIr(format!("downcast to-bits out of u32: {to_bits}"))
                })?;
                if bits >= FR_BITS {
                    return Err(CompileError::InvalidIr(format!(
                        "downcast-unsigned to_bits ({bits}) must be < {FR_BITS}"
                    )));
                }
                let max_u256 = if bits == 0 {
                    U256::ZERO
                } else {
                    (U256::ONE << bits) - U256::ONE
                };
                let maxval = u256_to_int_lit(max_u256)?;
                self.emit_uint_range_check(&op, &maxval, true)?;
                Ok(LoweredValue::single_native(
                    TypeDescriptor::Uint {
                        maxval,
                        alignment_bytes: None,
                    },
                    op,
                ))
            }

            Expression::FieldToBytes {
                length,
                field_type,
                value,
            } => {
                let expected = field_type.map(FieldType::descriptor);
                let v = self.lower_expr(value, expected.as_ref())?;
                let slot = v.expect_single_slot("field->bytes")?;
                let b32 = self.fresh_var();
                self.instructions.push(instr::to_bytes(&slot.operand, &b32));
                let target_op = if *length == 32 {
                    ZkirOperand::Var(b32)
                } else if *length > 0 && *length < 32 {
                    let sliced = self.fresh_var();
                    self.instructions.push(instr::slice(
                        &ZkirOperand::Var(b32),
                        0,
                        *length,
                        &sliced,
                    ));
                    ZkirOperand::Var(sliced)
                } else if *length == 0 {
                    return Ok(LoweredValue {
                        ty: TypeDescriptor::Bytes { length: 0 },
                        slots: Vec::new(),
                    });
                } else {
                    return Err(CompileError::Unsupported(format!(
                        "field->bytes length {length} > 32"
                    )));
                };
                Ok(self.zkir_bytes_to_fab_value(&target_op, *length))
            }

            Expression::CastToField {
                field_type,
                from,
                value,
            } => {
                let v = self.lower_expr(value, Some(from))?;
                let target_ty = field_type.descriptor();
                let target_zkir = field_type_to_zkir_type(*field_type);
                match unwrap_alias(from) {
                    TypeDescriptor::Bytes { length } => {
                        let bytes_op = self.fab_bytes_to_zkir_bytes(&v, *length)?;
                        let out = self.fresh_var();
                        self.instructions
                            .push(instr::from_bytes(&bytes_op, target_zkir, &out));
                        let out_op = ZkirOperand::Var(out);
                        if *field_type != FieldType::JubjubScalar && *length >= 32 {
                            self.emit_assert_canonical_bytes_to_field(&out_op, &bytes_op, *length);
                        }
                        Ok(LoweredValue::single_typed(target_ty, target_zkir, out_op))
                    }
                    _ if *field_type == FieldType::Field => {
                        let op = v.expect_single_native("cast-to-field")?.clone();
                        Ok(LoweredValue::single_native(TypeDescriptor::Field, op))
                    }
                    _ if *field_type == FieldType::JubjubScalar
                        && v.slots.len() == 1
                        && v.slots[0].ir_type == ZkirType::Native =>
                    {
                        let out = self.fresh_var();
                        self.instructions
                            .push(instr::jubjub_scalar_from_native(&v.slots[0].operand, &out));
                        Ok(LoweredValue::single_typed(
                            target_ty,
                            ZkirType::JubjubScalar,
                            ZkirOperand::Var(out),
                        ))
                    }
                    _ => {
                        // Convert via `to_bytes` -> `from_bytes`.
                        let slot = v.expect_single_slot("cast-to-field")?;
                        let bytes_var = self.fresh_var();
                        self.instructions
                            .push(instr::to_bytes(&slot.operand, &bytes_var));
                        let out = self.fresh_var();
                        self.instructions.push(instr::from_bytes(
                            &ZkirOperand::Var(bytes_var),
                            target_zkir,
                            &out,
                        ));
                        Ok(LoweredValue::single_typed(
                            target_ty,
                            target_zkir,
                            ZkirOperand::Var(out),
                        ))
                    }
                }
            }

            Expression::CastFromField {
                maxval,
                field_type,
                value,
            } => {
                let v = self.lower_expr(value, Some(&field_type.descriptor()))?;
                let native_op = if *field_type == FieldType::Field {
                    v.expect_single_native("cast-from-field")?.clone()
                } else {
                    let slot = v.expect_single_slot("cast-from-field")?;
                    let b = self.fresh_var();
                    self.instructions.push(instr::to_bytes(&slot.operand, &b));
                    let n = self.fresh_var();
                    self.instructions.push(instr::from_bytes(
                        &ZkirOperand::Var(b),
                        ZkirType::Native,
                        &n,
                    ));
                    ZkirOperand::Var(n)
                };
                self.emit_uint_range_check(&native_op, maxval, true)?;
                Ok(LoweredValue::single_native(
                    TypeDescriptor::Uint {
                        maxval: *maxval,
                        alignment_bytes: None,
                    },
                    native_op,
                ))
            }

            Expression::CastFromBytes { to, length, value } => {
                let v = self.lower_expr(value, Some(&TypeDescriptor::Bytes { length: *length }))?;
                self.lower_cast_from_bytes(&v, *length, to)
            }

            Expression::VectorToBytes { length, value } => {
                let v = self.lower_expr(value, None)?;
                if *length == 0 {
                    return Ok(LoweredValue {
                        ty: TypeDescriptor::Bytes { length: 0 },
                        slots: Vec::new(),
                    });
                }
                if v.slots.len() != *length as usize {
                    return Err(CompileError::TypeError(format!(
                        "vector->bytes expected {length} byte elements, got {}",
                        v.slots.len()
                    )));
                }
                // Pack each single-byte native element into Bytes<1>, concat, then convert to FAB slots.
                let mut byte_vars = Vec::with_capacity(v.slots.len());
                for slot in &v.slots {
                    let b = self.fresh_var();
                    self.instructions.push(instr::bytes_from_natives(
                        std::slice::from_ref(&slot.operand),
                        1,
                        &b,
                    ));
                    byte_vars.push(ZkirOperand::Var(b));
                }
                let joined = if byte_vars.len() == 1 {
                    byte_vars.remove(0)
                } else {
                    let out = self.fresh_var();
                    self.instructions.push(instr::concat(&byte_vars, &out));
                    ZkirOperand::Var(out)
                };
                Ok(self.zkir_bytes_to_fab_value(&joined, *length))
            }

            Expression::BytesToVector { length, value } => {
                let v = self.lower_expr(value, Some(&TypeDescriptor::Bytes { length: *length }))?;
                let elt_ty = TypeDescriptor::Uint {
                    maxval: IntLit::from_u128(255),
                    alignment_bytes: Some(1),
                };
                let vec_ty = TypeDescriptor::Vector {
                    length: *length,
                    elt_type: Box::new(elt_ty),
                };
                if *length == 0 {
                    return Ok(LoweredValue {
                        ty: vec_ty,
                        slots: Vec::new(),
                    });
                }
                let bytes_op = self.fab_bytes_to_zkir_bytes(&v, *length)?;
                let mut slots = Vec::with_capacity(*length as usize);
                for i in 0..*length {
                    let byte_var = self.fresh_var();
                    self.instructions.push(instr::nth(&bytes_op, i, &byte_var));
                    let nat_var = self.fresh_var();
                    self.instructions.push(instr::encode(
                        &ZkirOperand::Var(byte_var),
                        std::slice::from_ref(&nat_var),
                    ));
                    slots.push(TypedSlot {
                        operand: ZkirOperand::Var(nat_var),
                        ir_type: ZkirType::Native,
                    });
                }
                Ok(LoweredValue { ty: vec_ty, slots })
            }

            Expression::CastFromEnum { to, value, .. } => {
                let v = self.lower_expr(value, None)?;
                let op = v.expect_single_native("cast-from-enum")?.clone();
                if let TypeDescriptor::Uint { maxval, .. } = unwrap_alias(to) {
                    self.emit_uint_range_check(&op, maxval, true)?;
                }
                Ok(LoweredValue::single_native(to.clone(), op))
            }

            Expression::CastToEnum { to, value, .. } => {
                let v = self.lower_expr(value, None)?;
                let op = v.expect_single_native("cast-to-enum")?.clone();
                let res = LoweredValue::single_native(to.clone(), op);
                self.emit_type_constraints(&res, true)?;
                Ok(res)
            }

            Expression::Call {
                function,
                function_uniq,
                arguments,
            } => self.lower_call(function, *function_uniq, arguments, expected_ty),

            Expression::AdtOp(inv) => self.lower_adt_op(inv),

            Expression::Emit {
                payload, vm_ops, ..
            } => {
                let _ = self.lower_expr(payload, None)?;
                let _ = self.lower_vm_ops(vm_ops, &TypeDescriptor::Tuple { types: Vec::new() })?;
                Ok(LoweredValue::unit())
            }

            Expression::Map { .. } | Expression::Fold { .. } => Err(CompileError::Unsupported(
                "higher-order Map/Fold expressions must be unrolled prior to ZKIR lowering"
                    .to_owned(),
            )),

            Expression::ContractCall {
                circuit,
                address,
                address_type,
                arguments,
            } => self.lower_contract_call(circuit, address, address_type, arguments),

            Expression::Unimplemented => Err(CompileError::Unsupported(
                "Expression::Unimplemented sentinel in MoonIr".to_owned(),
            )),
        }
    }

    // -----------------------------------------------------------------------
    // Literals and Defaults
    // -----------------------------------------------------------------------

    fn lower_default(&mut self, ty: &TypeDescriptor) -> Result<LoweredValue, CompileError> {
        let slot_types = descriptor_zkir_slots(ty)?;
        let mut slots = Vec::with_capacity(slot_types.len());
        for ir_type in slot_types {
            let operand = match ir_type {
                ZkirType::Native => ZkirOperand::zero(),
                ZkirType::JubjubScalar
                | ZkirType::Secp256k1Base
                | ZkirType::Secp256k1Scalar
                | ZkirType::Secp256r1Base
                | ZkirType::Secp256r1Scalar
                | ZkirType::Curve25519Base
                | ZkirType::Curve25519Scalar => self.load_field_zero(ir_type)?,
                ZkirType::JubjubPoint => {
                    // Jubjub identity is (0, 1).
                    let out = self.fresh_var();
                    self.instructions.push(instr::load_constant(
                        ZkirType::JubjubPoint,
                        &[ZkirOperand::zero(), ZkirOperand::one()],
                        &out,
                    ));
                    ZkirOperand::Var(out)
                }
                ZkirType::Secp256k1Point | ZkirType::Secp256r1Point => {
                    // Weierstrass identity: x=0, y=0 (rotated), is_identity=1.
                    let base_ft = if ir_type == ZkirType::Secp256k1Point {
                        FieldType::Secp256k1Base
                    } else {
                        FieldType::Secp256r1Base
                    };
                    let (lo, hi) = split_foreign_limbs(base_ft, U256::ZERO).ok_or_else(|| {
                        CompileError::InvalidIr("failed to encode Weierstrass zero".to_owned())
                    })?;
                    let lo_op = ZkirOperand::imm_le_bytes(&lo);
                    let hi_op = ZkirOperand::imm_le_bytes(&hi);
                    let out = self.fresh_var();
                    self.instructions.push(instr::load_constant(
                        ir_type,
                        &[
                            lo_op.clone(),
                            hi_op.clone(),
                            lo_op,
                            hi_op,
                            ZkirOperand::one(),
                        ],
                        &out,
                    ));
                    ZkirOperand::Var(out)
                }
                ZkirType::Curve25519Point => {
                    // Edwards identity: (0, 1).
                    let (x_lo, x_hi) = split_foreign_limbs(FieldType::Curve25519Base, U256::ZERO)
                        .ok_or_else(|| {
                        CompileError::InvalidIr("failed to encode Curve25519 0".to_owned())
                    })?;
                    let (y_lo, y_hi) = split_foreign_limbs(FieldType::Curve25519Base, U256::ONE)
                        .ok_or_else(|| {
                            CompileError::InvalidIr("failed to encode Curve25519 1".to_owned())
                        })?;
                    let out = self.fresh_var();
                    self.instructions.push(instr::load_constant(
                        ZkirType::Curve25519Point,
                        &[
                            ZkirOperand::imm_le_bytes(&x_lo),
                            ZkirOperand::imm_le_bytes(&x_hi),
                            ZkirOperand::imm_le_bytes(&y_lo),
                            ZkirOperand::imm_le_bytes(&y_hi),
                        ],
                        &out,
                    ));
                    ZkirOperand::Var(out)
                }
                ZkirType::Bool | ZkirType::Byte | ZkirType::Bytes(_) => {
                    return Err(CompileError::TypeError(format!(
                        "unexpected non-canonical slot type {ir_type:?}"
                    )));
                }
            };
            slots.push(TypedSlot { operand, ir_type });
        }
        Ok(LoweredValue {
            ty: ty.clone(),
            slots,
        })
    }

    fn lower_literal(
        &mut self,
        value: &RuntimeValue,
        expected_ty: Option<&TypeDescriptor>,
    ) -> Result<LoweredValue, CompileError> {
        if let Some(ty) = expected_ty {
            return self.lower_typed_literal(value, ty);
        }
        match value {
            RuntimeValue::Null => Ok(LoweredValue::unit()),
            RuntimeValue::Bool(b) => Ok(LoweredValue::single_native(
                TypeDescriptor::Boolean,
                if *b {
                    ZkirOperand::one()
                } else {
                    ZkirOperand::zero()
                },
            )),
            RuntimeValue::Int(n) => {
                if *n < 0 {
                    let pos = n.unsigned_abs();
                    let neg_op = self.emit_neg(&ZkirOperand::imm_u128(pos));
                    Ok(LoweredValue::single_native(TypeDescriptor::Field, neg_op))
                } else {
                    let u = u128::try_from(*n).map_err(|_| {
                        CompileError::InvalidIr(format!("integer literal out of range: {n}"))
                    })?;
                    Ok(LoweredValue::single_native(
                        TypeDescriptor::Uint {
                            maxval: IntLit::from_u128(u),
                            alignment_bytes: None,
                        },
                        ZkirOperand::imm_u128(u),
                    ))
                }
            }
            RuntimeValue::Bytes(bytes) => {
                let length = u32::try_from(bytes.len()).map_err(|_| {
                    CompileError::InvalidIr("bytes literal length exceeds u32".to_owned())
                })?;
                Ok(bytes_slice_to_fab_value(bytes, length))
            }
            RuntimeValue::String(s) => {
                let bytes = s.as_bytes();
                let length = u32::try_from(bytes.len()).map_err(|_| {
                    CompileError::InvalidIr("string literal length exceeds u32".to_owned())
                })?;
                Ok(bytes_slice_to_fab_value(bytes, length))
            }
            RuntimeValue::Array(items) => {
                let mut types = Vec::with_capacity(items.len());
                let mut slots = Vec::new();
                for item in items {
                    let lv = self.lower_literal(item, None)?;
                    types.push(lv.ty);
                    slots.extend(lv.slots);
                }
                Ok(LoweredValue {
                    ty: TypeDescriptor::Tuple { types },
                    slots,
                })
            }
            RuntimeValue::Object(_) => Err(CompileError::TypeError(
                "untyped struct literal requires an expected TypeDescriptor".to_owned(),
            )),
        }
    }

    #[allow(clippy::too_many_lines)]
    fn lower_typed_literal(
        &mut self,
        value: &RuntimeValue,
        ty: &TypeDescriptor,
    ) -> Result<LoweredValue, CompileError> {
        match unwrap_alias(ty) {
            TypeDescriptor::Boolean => {
                let b = match value {
                    RuntimeValue::Bool(b) => *b,
                    RuntimeValue::Int(0) => false,
                    RuntimeValue::Int(1) => true,
                    other => {
                        return Err(CompileError::TypeError(format!(
                            "expected Boolean literal, got {other:?}"
                        )));
                    }
                };
                Ok(LoweredValue::single_native(
                    TypeDescriptor::Boolean,
                    if b {
                        ZkirOperand::one()
                    } else {
                        ZkirOperand::zero()
                    },
                ))
            }
            TypeDescriptor::Field => {
                let op = runtime_value_to_native_imm(value)?;
                Ok(LoweredValue::single_native(TypeDescriptor::Field, op))
            }
            TypeDescriptor::Uint { .. } | TypeDescriptor::Counter => {
                let n = runtime_value_to_u256(value)?;
                Ok(LoweredValue::single_native(
                    ty.clone(),
                    ZkirOperand::imm_u256(n),
                ))
            }
            TypeDescriptor::Bytes { length } => {
                let raw = match value {
                    RuntimeValue::Bytes(b) => b.clone(),
                    RuntimeValue::String(s) => s.as_bytes().to_vec(),
                    RuntimeValue::Array(arr) => arr
                        .iter()
                        .map(|v| match v {
                            RuntimeValue::Int(n) => u8::try_from(*n).map_err(|_| {
                                CompileError::InvalidIr(format!("byte value out of u8 range: {n}"))
                            }),
                            other => Err(CompileError::TypeError(format!(
                                "expected byte integer in array, got {other:?}"
                            ))),
                        })
                        .collect::<Result<Vec<u8>, _>>()?,
                    other => {
                        return Err(CompileError::TypeError(format!(
                            "expected Bytes<{length}> literal, got {other:?}"
                        )));
                    }
                };
                if raw.len() > *length as usize {
                    return Err(CompileError::InvalidIr(format!(
                        "Bytes<{length}> literal has {} bytes",
                        raw.len()
                    )));
                }
                let mut padded = vec![0u8; *length as usize];
                padded[..raw.len()].copy_from_slice(&raw);
                Ok(bytes_slice_to_fab_value(&padded, *length))
            }
            TypeDescriptor::Enum { name, elements } => {
                let idx = match value {
                    RuntimeValue::String(s) => {
                        elements.iter().position(|e| e == s).ok_or_else(|| {
                            CompileError::InvalidIr(format!("enum `{name}` has no variant `{s}`"))
                        })? as u64
                    }
                    RuntimeValue::Int(n) => u64::try_from(*n).map_err(|_| {
                        CompileError::InvalidIr(format!("enum index out of range: {n}"))
                    })?,
                    other => {
                        return Err(CompileError::TypeError(format!(
                            "expected Enum `{name}` literal, got {other:?}"
                        )));
                    }
                };
                Ok(LoweredValue::single_native(
                    ty.clone(),
                    ZkirOperand::imm_u64(idx),
                ))
            }
            TypeDescriptor::JubjubScalar
            | TypeDescriptor::Secp256k1Base
            | TypeDescriptor::Secp256k1Scalar
            | TypeDescriptor::Secp256r1Base
            | TypeDescriptor::Secp256r1Scalar
            | TypeDescriptor::Curve25519Base
            | TypeDescriptor::Curve25519Scalar => {
                let ir_type = descriptor_zkir_slots(ty)?[0];
                let n = runtime_value_to_u256(value)?;
                let op = self.load_field_constant(ir_type, n)?;
                Ok(LoweredValue::single_typed(ty.clone(), ir_type, op))
            }
            TypeDescriptor::Tuple { types } => {
                if types.is_empty() && matches!(value, RuntimeValue::Null) {
                    return Ok(LoweredValue::unit());
                }
                let RuntimeValue::Array(items) = value else {
                    return Err(CompileError::TypeError(format!(
                        "expected array for {ty}, got {value:?}"
                    )));
                };
                if items.len() != types.len() {
                    return Err(CompileError::TypeError(format!(
                        "tuple literal length {} != expected {}",
                        items.len(),
                        types.len()
                    )));
                }
                let mut slots = Vec::new();
                for (item, item_ty) in items.iter().zip(types) {
                    slots.extend(self.lower_typed_literal(item, item_ty)?.slots);
                }
                Ok(LoweredValue {
                    ty: ty.clone(),
                    slots,
                })
            }
            TypeDescriptor::Vector { length, elt_type } => {
                let RuntimeValue::Array(items) = value else {
                    return Err(CompileError::TypeError(format!(
                        "expected array for {ty}, got {value:?}"
                    )));
                };
                if items.len() != *length as usize {
                    return Err(CompileError::TypeError(format!(
                        "vector literal length {} != expected {length}",
                        items.len()
                    )));
                }
                let mut slots = Vec::new();
                for item in items {
                    slots.extend(self.lower_typed_literal(item, elt_type)?.slots);
                }
                Ok(LoweredValue {
                    ty: ty.clone(),
                    slots,
                })
            }
            TypeDescriptor::Struct { elements, name } => {
                let RuntimeValue::Object(map) = value else {
                    return Err(CompileError::TypeError(format!(
                        "expected object for Struct `{name}`, got {value:?}"
                    )));
                };
                let mut slots = Vec::new();
                for sf in elements {
                    let field_val = map.get(&sf.name).ok_or_else(|| {
                        CompileError::InvalidIr(format!(
                            "struct `{name}` literal missing field `{}`",
                            sf.name
                        ))
                    })?;
                    slots.extend(self.lower_typed_literal(field_val, &sf.field_type)?.slots);
                }
                Ok(LoweredValue {
                    ty: ty.clone(),
                    slots,
                })
            }
            TypeDescriptor::Contract { .. } => {
                self.lower_typed_literal(value, &TypeDescriptor::Bytes { length: 32 })
            }
            other => Err(CompileError::Unsupported(format!(
                "typed literal lowering for {other}"
            ))),
        }
    }

    // -----------------------------------------------------------------------
    // Binary ops, equality, casts, sequences
    // -----------------------------------------------------------------------

    fn lower_equality(
        &mut self,
        of_type: Option<&TypeDescriptor>,
        left: &Expression,
        right: &Expression,
    ) -> Result<ZkirOperand, CompileError> {
        let l = self.lower_expr(left, of_type)?;
        let r = self.lower_expr(right, of_type.or(Some(&l.ty)))?;
        if l.slots.len() != r.slots.len() {
            return Err(CompileError::TypeError(format!(
                "equality operand slot mismatch: {} ({}) vs {} ({})",
                l.ty,
                l.slots.len(),
                r.ty,
                r.slots.len()
            )));
        }
        if l.slots.is_empty() {
            return Ok(ZkirOperand::one());
        }
        let mut acc: Option<ZkirOperand> = None;
        for (sl, sr) in l.slots.iter().zip(&r.slots) {
            let eq = self.fresh_var();
            self.instructions
                .push(instr::test_eq(&sl.operand, &sr.operand, &eq));
            let eq_op = ZkirOperand::Var(eq);
            acc = Some(match acc {
                None => eq_op,
                Some(prev) => self.emit_and(&prev, &eq_op),
            });
        }
        Ok(acc.unwrap_or_else(ZkirOperand::one))
    }

    #[allow(clippy::too_many_lines)]
    fn lower_binop(
        &mut self,
        op: &str,
        bits: Option<u32>,
        of_type: Option<&TypeDescriptor>,
        left: &Expression,
        right: &Expression,
        expected_ty: Option<&TypeDescriptor>,
    ) -> Result<LoweredValue, CompileError> {
        match op {
            "<" | "<=" | ">" | ">=" => {
                let l = self.lower_expr(left, of_type)?;
                let r = self.lower_expr(right, of_type.or(Some(&l.ty)))?;
                let lo = l.expect_single_native("comparison lhs")?.clone();
                let ro = r.expect_single_native("comparison rhs")?.clone();
                let cmp_bits = if let Some(b) = bits {
                    if b == 0 || b >= FR_BITS {
                        return Err(CompileError::InvalidIr(format!(
                            "comparison `{op}` bit width ({b}) must be in 1..{FR_BITS}"
                        )));
                    }
                    b
                } else {
                    let lb = try_infer_uint_bits(&l.ty).ok_or_else(|| {
                        CompileError::TypeError(format!(
                            "comparison `{op}` on unbounded type {} requires explicit `bits` or Uint operands",
                            l.ty
                        ))
                    })?;
                    let rb = try_infer_uint_bits(&r.ty).ok_or_else(|| {
                        CompileError::TypeError(format!(
                            "comparison `{op}` on unbounded type {} requires explicit `bits` or Uint operands",
                            r.ty
                        ))
                    })?;
                    let w = lb.max(rb).max(1);
                    if w >= FR_BITS {
                        return Err(CompileError::TypeError(format!(
                            "comparison `{op}` inferred width ({w}) exceeds native field width"
                        )));
                    }
                    w
                };
                let (safe_l, safe_r) = if self.guard.is_one() {
                    (lo, ro)
                } else {
                    let g = self.guard.clone();
                    let z = ZkirOperand::zero();
                    (
                        self.emit_cond_select_operand(&g, &lo, &z),
                        self.emit_cond_select_operand(&g, &ro, &z),
                    )
                };
                let res = match op {
                    "<" => {
                        let out = self.fresh_var();
                        self.instructions
                            .push(instr::less_than(&safe_l, &safe_r, cmp_bits, &out));
                        ZkirOperand::Var(out)
                    }
                    ">" => {
                        let out = self.fresh_var();
                        self.instructions
                            .push(instr::less_than(&safe_r, &safe_l, cmp_bits, &out));
                        ZkirOperand::Var(out)
                    }
                    "<=" => {
                        let gt = self.fresh_var();
                        self.instructions
                            .push(instr::less_than(&safe_r, &safe_l, cmp_bits, &gt));
                        self.emit_not(&ZkirOperand::Var(gt))
                    }
                    ">=" => {
                        let lt = self.fresh_var();
                        self.instructions
                            .push(instr::less_than(&safe_l, &safe_r, cmp_bits, &lt));
                        self.emit_not(&ZkirOperand::Var(lt))
                    }
                    _ => unreachable!(),
                };
                Ok(LoweredValue::single_native(TypeDescriptor::Boolean, res))
            }
            "+" | "-" | "*" => {
                let operand_ty = of_type.or(expected_ty);
                let l = self.lower_expr(left, operand_ty)?;
                let r = self.lower_expr(right, operand_ty.or(Some(&l.ty)))?;
                let ls = l.expect_single_slot("arith lhs")?.clone();
                let rs = r.expect_single_slot("arith rhs")?.clone();

                // Field / foreign field modular arithmetic (no Uint overflow check).
                let is_field_arith = of_type
                    .or(Some(&l.ty))
                    .and_then(|t| FieldType::of_descriptor(unwrap_alias(t)))
                    .is_some();

                if is_field_arith {
                    let res_op = match op {
                        "+" => self.emit_add(&ls.operand, &rs.operand),
                        "-" => {
                            let neg_r = self.emit_neg(&rs.operand);
                            self.emit_add(&ls.operand, &neg_r)
                        }
                        "*" => self.emit_mul(&ls.operand, &rs.operand),
                        _ => unreachable!(),
                    };
                    let res_ty = of_type.cloned().unwrap_or(l.ty);
                    return Ok(LoweredValue::single_typed(res_ty, ls.ir_type, res_op));
                }

                // Unsigned integer arithmetic with overflow / underflow constraints.
                let res_ty = match (of_type, expected_ty) {
                    (Some(t), _) | (_, Some(t))
                        if matches!(unwrap_alias(t), TypeDescriptor::Uint { .. }) =>
                    {
                        t.clone()
                    }
                    _ => infer_uint_result_type(op, &l.ty, &r.ty)?,
                };
                let l_max = operand_maxval(&l.ty);
                let r_max = operand_maxval(&r.ty);

                match op {
                    "+" => {
                        let sum = if let TypeDescriptor::Uint { maxval, .. } = unwrap_alias(&res_ty)
                        {
                            self.emit_checked_uint_add(
                                &ls.operand,
                                &rs.operand,
                                l_max,
                                r_max,
                                maxval,
                            )?
                        } else {
                            self.emit_add(&ls.operand, &rs.operand)
                        };
                        Ok(LoweredValue::single_native(res_ty, sum))
                    }
                    "*" => {
                        let prod =
                            if let TypeDescriptor::Uint { maxval, .. } = unwrap_alias(&res_ty) {
                                self.emit_checked_uint_mul(
                                    &ls.operand,
                                    &rs.operand,
                                    l_max,
                                    r_max,
                                    maxval,
                                )?
                            } else {
                                self.emit_mul(&ls.operand, &rs.operand)
                            };
                        Ok(LoweredValue::single_native(res_ty, prod))
                    }
                    "-" => {
                        let lb = try_infer_uint_bits(&l.ty).ok_or_else(|| {
                            CompileError::TypeError(format!(
                                "unsigned subtraction on unbounded lhs type {}",
                                l.ty
                            ))
                        })?;
                        let rb = try_infer_uint_bits(&r.ty).ok_or_else(|| {
                            CompileError::TypeError(format!(
                                "unsigned subtraction on unbounded rhs type {}",
                                r.ty
                            ))
                        })?;
                        let res_b = try_infer_uint_bits(&res_ty).unwrap_or(1);
                        let cmp_bits = lb.max(rb).max(res_b).max(1);
                        if cmp_bits >= FR_BITS {
                            return Err(CompileError::TypeError(format!(
                                "unsigned subtraction width ({cmp_bits}) exceeds native field width"
                            )));
                        }
                        let (safe_l, safe_r) = if self.guard.is_one() {
                            (ls.operand.clone(), rs.operand.clone())
                        } else {
                            let g = self.guard.clone();
                            let z = ZkirOperand::zero();
                            (
                                self.emit_cond_select_operand(&g, &ls.operand, &z),
                                self.emit_cond_select_operand(&g, &rs.operand, &z),
                            )
                        };
                        let underflow = self.fresh_var();
                        self.instructions
                            .push(instr::less_than(&safe_l, &safe_r, cmp_bits, &underflow));
                        let ok = self.emit_not(&ZkirOperand::Var(underflow));
                        self.emit_guarded_assert(&ok);

                        let neg_r = self.emit_neg(&safe_r);
                        let diff = self.emit_add(&safe_l, &neg_r);
                        if let TypeDescriptor::Uint { maxval, .. } = unwrap_alias(&res_ty) {
                            self.emit_uint_range_check(&diff, maxval, true)?;
                        }
                        Ok(LoweredValue::single_native(res_ty, diff))
                    }
                    _ => unreachable!(),
                }
            }
            other => Err(CompileError::Unsupported(format!(
                "binary operator `{other}`"
            ))),
        }
    }

    /// Decompose a native scalar into `n_limbs` (`1..=4`) little-endian 64-bit
    /// native limbs using `to_bytes` + 8-byte `slice` + `bytes_into_natives`.
    /// Each returned limb is guaranteed to lie in `[0, 2^64 - 1]`.
    fn split_native_u64_limbs(&mut self, val: &ZkirOperand, n_limbs: u32) -> Vec<ZkirOperand> {
        let b32 = self.fresh_var();
        self.instructions.push(instr::to_bytes(val, &b32));
        let mut limbs = Vec::with_capacity(n_limbs as usize);
        for i in 0..n_limbs {
            let slice_var = self.fresh_var();
            self.instructions.push(instr::slice(
                &ZkirOperand::Var(b32.clone()),
                i * 8,
                8,
                &slice_var,
            ));
            let limb_var = self.fresh_var();
            self.instructions.push(instr::bytes_into_natives(
                &ZkirOperand::Var(slice_var),
                std::slice::from_ref(&limb_var),
            ));
            limbs.push(ZkirOperand::Var(limb_var));
        }
        limbs
    }

    /// Split a native scalar `val < 2^136` into `(val mod 2^64, val >> 64)` using
    /// `to_bytes`, an 8-byte low slice, and a `hi_bytes`-byte high slice (`8` or `9`).
    fn split_low64_and_carry(
        &mut self,
        val: &ZkirOperand,
        hi_bytes: u32,
    ) -> (ZkirOperand, ZkirOperand) {
        let b32 = self.fresh_var();
        self.instructions.push(instr::to_bytes(val, &b32));
        let lo_slice = self.fresh_var();
        self.instructions.push(instr::slice(
            &ZkirOperand::Var(b32.clone()),
            0,
            8,
            &lo_slice,
        ));
        let lo_var = self.fresh_var();
        self.instructions.push(instr::bytes_into_natives(
            &ZkirOperand::Var(lo_slice),
            std::slice::from_ref(&lo_var),
        ));
        let hi_slice = self.fresh_var();
        self.instructions
            .push(instr::slice(&ZkirOperand::Var(b32), 8, hi_bytes, &hi_slice));
        let hi_var = self.fresh_var();
        self.instructions.push(instr::bytes_into_natives(
            &ZkirOperand::Var(hi_slice),
            std::slice::from_ref(&hi_var),
        ));
        (ZkirOperand::Var(lo_var), ZkirOperand::Var(hi_var))
    }

    /// Overflow-sound unsigned addition `a + b <= maxval` that prevents wrap-around
    /// modulo `Fr::MODULUS` even when `l_max + r_max >= Fr::MODULUS`.
    fn emit_checked_uint_add(
        &mut self,
        a: &ZkirOperand,
        b: &ZkirOperand,
        l_max: U256,
        r_max: U256,
        maxval: &IntLit,
    ) -> Result<ZkirOperand, CompileError> {
        // Fast path: operands cannot sum to >= Fr::MODULUS, so native `add` is exact over Z.
        if l_max.checked_add(r_max).is_some_and(|s| s < FR_MODULUS) {
            let sum = self.emit_add(a, b);
            self.emit_uint_range_check(&sum, maxval, true)?;
            return Ok(sum);
        }

        // Guarded safe path: enforce `safe_a <= maxval`, `safe_b <= maxval`, and
        // `safe_b <= maxval - safe_a` so `safe_a + safe_b` can never wrap mod `r`.
        let max_u256 = int_lit_to_u256(maxval)?;
        let res_bits = u256_bit_width(max_u256);
        if res_bits >= FR_BITS {
            return Err(CompileError::TypeError(format!(
                "Uint bound {maxval} requires {res_bits} bits, exceeding native field width"
            )));
        }

        let (safe_a, safe_b) = if self.guard.is_one() {
            (a.clone(), b.clone())
        } else {
            let g = self.guard.clone();
            let z = ZkirOperand::zero();
            (
                self.emit_cond_select_operand(&g, a, &z),
                self.emit_cond_select_operand(&g, b, &z),
            )
        };

        self.emit_uint_range_check(&safe_a, maxval, false)?;
        self.emit_uint_range_check(&safe_b, maxval, false)?;

        if max_u256 > U256::ZERO {
            let neg_a = self.emit_neg(&safe_a);
            let rem = self.emit_add(&ZkirOperand::imm_u256(max_u256), &neg_a);
            let overflow = self.fresh_var();
            self.instructions
                .push(instr::less_than(&rem, &safe_b, res_bits, &overflow));
            let ok = self.emit_not(&ZkirOperand::Var(overflow));
            self.emit_guarded_assert(&ok);
        }

        Ok(self.emit_add(&safe_a, &safe_b))
    }

    /// Overflow-sound unsigned multiplication `a * b <= maxval` that prevents
    /// wrap-around modulo `Fr::MODULUS` via 64-bit limb decomposition whenever
    /// `l_max * r_max >= Fr::MODULUS` (e.g., `Uint<128> * Uint<128>`).
    #[allow(clippy::too_many_lines)]
    fn emit_checked_uint_mul(
        &mut self,
        a: &ZkirOperand,
        b: &ZkirOperand,
        l_max: U256,
        r_max: U256,
        maxval: &IntLit,
    ) -> Result<ZkirOperand, CompileError> {
        // Fast path: `l_max * r_max < Fr::MODULUS`, so native `mul` cannot wrap mod `r`.
        if l_max.checked_mul(r_max).is_some_and(|p| p < FR_MODULUS) {
            let prod = self.emit_mul(a, b);
            self.emit_uint_range_check(&prod, maxval, true)?;
            return Ok(prod);
        }

        let max_u256 = int_lit_to_u256(maxval)?;
        let res_bits = u256_bit_width(max_u256);
        if res_bits >= FR_BITS {
            return Err(CompileError::TypeError(format!(
                "Uint bound {maxval} requires {res_bits} bits, exceeding native field width"
            )));
        }

        let (safe_a, safe_b) = if self.guard.is_one() {
            (a.clone(), b.clone())
        } else {
            let g = self.guard.clone();
            let z = ZkirOperand::zero();
            (
                self.emit_cond_select_operand(&g, a, &z),
                self.emit_cond_select_operand(&g, b, &z),
            )
        };

        let l_bits = u256_bit_width(l_max);
        let r_bits = u256_bit_width(r_max);
        let pow64 = ZkirOperand::imm_u128(1u128 << 64);
        let zero = ZkirOperand::zero();

        if l_bits <= 128 && r_bits <= 128 && res_bits <= 128 {
            // 2-limb 64-bit split: a = a_lo + 2^64 * a_hi, b = b_lo + 2^64 * b_hi.
            let a_limbs = self.split_native_u64_limbs(&safe_a, 2);
            let b_limbs = self.split_native_u64_limbs(&safe_b, 2);
            let (a_lo, a_hi) = (&a_limbs[0], &a_limbs[1]);
            let (b_lo, b_hi) = (&b_limbs[0], &b_limbs[1]);

            // Re-verify `safe_a == a_lo + 2^64 * a_hi` and `safe_b == b_lo + 2^64 * b_hi`
            // so even an unverified input cannot smuggle bits >= 128.
            let a_hi_sh = self.emit_mul(a_hi, &pow64);
            let a_recon = self.emit_add(a_lo, &a_hi_sh);
            self.instructions
                .push(instr::constrain_eq(&a_recon, &safe_a));
            let b_hi_sh = self.emit_mul(b_hi, &pow64);
            let b_recon = self.emit_add(b_lo, &b_hi_sh);
            self.instructions
                .push(instr::constrain_eq(&b_recon, &safe_b));

            // High-high product (< 2^128 << r) must vanish for product < 2^128.
            let p_hi = self.emit_mul(a_hi, b_hi);
            self.instructions.push(instr::constrain_eq(&p_hi, &zero));

            // Cross term `mid = a_lo * b_hi + a_hi * b_lo < 2^129 << r`; constrain < 2^64.
            let cross1 = self.emit_mul(a_lo, b_hi);
            let cross2 = self.emit_mul(a_hi, b_lo);
            let mid = self.emit_add(&cross1, &cross2);
            self.instructions.push(instr::constrain_bits(&mid, 64));

            // Reconstruct `prod = a_lo * b_lo + 2^64 * mid < 2^129 << r` and check <= maxval.
            let p_lo = self.emit_mul(a_lo, b_lo);
            let mid_sh = self.emit_mul(&mid, &pow64);
            let prod = self.emit_add(&p_lo, &mid_sh);
            self.emit_uint_range_check(&prod, maxval, false)?;
            return Ok(prod);
        }

        // General 4-limb 64-bit schoolbook multiplication (covers operands and results
        // up to 254 bits without any intermediate exceeding 2^131 << r).
        let al = self.split_native_u64_limbs(&safe_a, 4);
        let bl = self.split_native_u64_limbs(&safe_b, 4);

        // Any limb pair with i + j >= 4 contributes at >= 2^256 > maxval, so must be 0.
        for (i, ai) in al.iter().enumerate() {
            for bj in &bl[(4 - i)..] {
                let p = self.emit_mul(ai, bj);
                self.instructions.push(instr::constrain_eq(&p, &zero));
            }
        }

        // Column 0: c0 = a0*b0 < 2^128
        let c0 = self.emit_mul(&al[0], &bl[0]);
        let (d0, carry0) = self.split_low64_and_carry(&c0, 8);

        // Column 1: c1 = carry0 + a0*b1 + a1*b0 < 2^130
        let t10 = self.emit_mul(&al[0], &bl[1]);
        let t11 = self.emit_mul(&al[1], &bl[0]);
        let s1 = self.emit_add(&carry0, &t10);
        let c1 = self.emit_add(&s1, &t11);
        let (d1, carry1) = self.split_low64_and_carry(&c1, 9);

        // Column 2: c2 = carry1 + a0*b2 + a1*b1 + a2*b0 < 2^130
        let t20 = self.emit_mul(&al[0], &bl[2]);
        let t21 = self.emit_mul(&al[1], &bl[1]);
        let t22 = self.emit_mul(&al[2], &bl[0]);
        let s2a = self.emit_add(&carry1, &t20);
        let s2b = self.emit_add(&s2a, &t21);
        let c2 = self.emit_add(&s2b, &t22);
        let (d2, carry2) = self.split_low64_and_carry(&c2, 9);

        // Column 3: c3 = carry2 + a0*b3 + a1*b2 + a2*b1 + a3*b0 < 2^131
        let t30 = self.emit_mul(&al[0], &bl[3]);
        let t31 = self.emit_mul(&al[1], &bl[2]);
        let t32 = self.emit_mul(&al[2], &bl[1]);
        let t33 = self.emit_mul(&al[3], &bl[0]);
        let s3a = self.emit_add(&carry2, &t30);
        let s3b = self.emit_add(&s3a, &t31);
        let s3c = self.emit_add(&s3b, &t32);
        let c3 = self.emit_add(&s3c, &t33);

        let d1_sh = self.emit_mul(&d1, &pow64);
        let low128 = self.emit_add(&d0, &d1_sh);

        let prod = if res_bits <= 128 {
            self.instructions.push(instr::constrain_eq(&c3, &zero));
            self.instructions.push(instr::constrain_eq(&d2, &zero));
            low128
        } else if res_bits <= 192 {
            self.instructions.push(instr::constrain_eq(&c3, &zero));
            let pow128 = ZkirOperand::imm_u256(U256::ONE << 128);
            let d2_sh = self.emit_mul(&d2, &pow128);
            self.emit_add(&low128, &d2_sh)
        } else {
            self.instructions
                .push(instr::constrain_bits(&c3, res_bits - 192));
            let pow128 = ZkirOperand::imm_u256(U256::ONE << 128);
            let pow192 = ZkirOperand::imm_u256(U256::ONE << 192);
            let d2_sh = self.emit_mul(&d2, &pow128);
            let low192 = self.emit_add(&low128, &d2_sh);
            let c3_sh = self.emit_mul(&c3, &pow192);
            self.emit_add(&low192, &c3_sh)
        };

        self.emit_uint_range_check(&prod, maxval, false)?;
        Ok(prod)
    }

    /// Enforce that `field_op` (decoded via `from_bytes(&src_bytes, field_t)`) did
    /// not reduce modulo the field order, i.e., `src_bytes` (as a little-endian
    /// integer of `length >= 32` bytes) is strictly below the target field's modulus.
    fn emit_assert_canonical_bytes_to_field(
        &mut self,
        field_op: &ZkirOperand,
        src_bytes: &ZkirOperand,
        length: u32,
    ) {
        if length < 32 {
            return;
        }
        let rt = self.fresh_var();
        self.instructions.push(instr::to_bytes(field_op, &rt));
        let lo32 = if length == 32 {
            src_bytes.clone()
        } else {
            let sliced = self.fresh_var();
            self.instructions
                .push(instr::slice(src_bytes, 0, 32, &sliced));
            ZkirOperand::Var(sliced)
        };
        let eq_lo = self.fresh_var();
        self.instructions
            .push(instr::test_eq(&ZkirOperand::Var(rt), &lo32, &eq_lo));
        let mut ok = ZkirOperand::Var(eq_lo);

        if length > 32 {
            let hi = self.fresh_var();
            self.instructions
                .push(instr::slice(src_bytes, 32, length - 32, &hi));
            let hi_fab = self.zkir_bytes_to_fab_value(&ZkirOperand::Var(hi), length - 32);
            let zero = ZkirOperand::zero();
            for slot in &hi_fab.slots {
                let is_zero = self.fresh_var();
                self.instructions
                    .push(instr::test_eq(&slot.operand, &zero, &is_zero));
                ok = self.emit_and(&ok, &ZkirOperand::Var(is_zero));
            }
        }
        self.emit_guarded_assert(&ok);
    }

    fn lower_tuple_or_vector(
        &mut self,
        items: &[TupleItem],
        expected_ty: Option<&TypeDescriptor>,
        is_vector: bool,
    ) -> Result<LoweredValue, CompileError> {
        let mut slots = Vec::new();
        let mut elem_types = Vec::new();

        let expected_elems: Option<Vec<&TypeDescriptor>> =
            expected_ty.and_then(|ty| match unwrap_alias(ty) {
                TypeDescriptor::Tuple { types } => Some(types.iter().collect()),
                TypeDescriptor::Vector { elt_type, .. } => Some(vec![elt_type.as_ref()]),
                _ => None,
            });

        for (i, item) in items.iter().enumerate() {
            match item.kind.as_str() {
                "single" => {
                    let exp = expected_elems.as_ref().and_then(|v| {
                        if is_vector {
                            v.first().copied()
                        } else {
                            v.get(i).copied()
                        }
                    });
                    let lv = self.lower_expr(&item.value, exp)?;
                    elem_types.push(lv.ty);
                    slots.extend(lv.slots);
                }
                "spread" => {
                    let lv = self.lower_expr(&item.value, None)?;
                    match unwrap_alias(&lv.ty) {
                        TypeDescriptor::Tuple { types } => elem_types.extend(types.iter().cloned()),
                        TypeDescriptor::Vector { length, elt_type } => {
                            for _ in 0..*length {
                                elem_types.push((**elt_type).clone());
                            }
                        }
                        other => {
                            return Err(CompileError::TypeError(format!(
                                "spread item must be Tuple or Vector, got {other}"
                            )));
                        }
                    }
                    slots.extend(lv.slots);
                }
                other => {
                    return Err(CompileError::InvalidIr(format!(
                        "unknown TupleItem kind `{other}`"
                    )));
                }
            }
        }

        let ty = if let Some(exp) =
            expected_ty.filter(|t| !matches!(unwrap_alias(t), TypeDescriptor::Unknown))
        {
            let exp_slots = descriptor_zkir_slots(exp)?;
            if exp_slots.len() != slots.len()
                || !exp_slots.iter().zip(&slots).all(|(et, s)| *et == s.ir_type)
            {
                return Err(CompileError::TypeError(format!(
                    "tuple/vector literal has {} slots, incompatible with expected type {} ({} slots)",
                    slots.len(),
                    exp,
                    exp_slots.len()
                )));
            }
            exp.clone()
        } else if is_vector {
            let len = u32::try_from(elem_types.len())
                .map_err(|_| CompileError::InvalidIr("vector length exceeds u32".to_owned()))?;
            let elt = elem_types
                .into_iter()
                .next()
                .unwrap_or(TypeDescriptor::Unknown);
            TypeDescriptor::Vector {
                length: len,
                elt_type: Box::new(elt),
            }
        } else {
            TypeDescriptor::Tuple { types: elem_types }
        };

        Ok(LoweredValue { ty, slots })
    }

    fn project_sequence_index(
        base: &LoweredValue,
        idx: usize,
    ) -> Result<LoweredValue, CompileError> {
        match unwrap_alias(&base.ty) {
            TypeDescriptor::Tuple { types } => {
                if idx >= types.len() {
                    return Err(CompileError::TypeError(format!(
                        "tuple index {idx} out of bounds (len {})",
                        types.len()
                    )));
                }
                let mut offset = 0;
                for (i, t) in types.iter().enumerate() {
                    let w = descriptor_zkir_slots(t)?.len();
                    if i == idx {
                        return Ok(LoweredValue {
                            ty: t.clone(),
                            slots: base.slots[offset..offset + w].to_vec(),
                        });
                    }
                    offset += w;
                }
                unreachable!()
            }
            TypeDescriptor::Vector { length, elt_type } => {
                if idx >= *length as usize {
                    return Err(CompileError::TypeError(format!(
                        "vector index {idx} out of bounds (len {length})"
                    )));
                }
                let w = descriptor_zkir_slots(elt_type)?.len();
                let start = idx * w;
                Ok(LoweredValue {
                    ty: (**elt_type).clone(),
                    slots: base.slots[start..start + w].to_vec(),
                })
            }
            other => Err(CompileError::TypeError(format!(
                "sequence index on non-sequence type {other}"
            ))),
        }
    }

    fn project_sequence_slice(
        base: &LoweredValue,
        start: usize,
        length: usize,
        result_type: &TypeDescriptor,
    ) -> Result<LoweredValue, CompileError> {
        match unwrap_alias(&base.ty) {
            TypeDescriptor::Tuple { types } => {
                if start + length > types.len() {
                    return Err(CompileError::TypeError(format!(
                        "tuple slice [{start}..{}] out of bounds (len {})",
                        start + length,
                        types.len()
                    )));
                }
                let mut slot_start = 0;
                for t in &types[..start] {
                    slot_start += descriptor_zkir_slots(t)?.len();
                }
                let mut slot_len = 0;
                for t in &types[start..start + length] {
                    slot_len += descriptor_zkir_slots(t)?.len();
                }
                Ok(LoweredValue {
                    ty: result_type.clone(),
                    slots: base.slots[slot_start..slot_start + slot_len].to_vec(),
                })
            }
            TypeDescriptor::Vector {
                length: vec_len,
                elt_type,
            } => {
                if start + length > *vec_len as usize {
                    return Err(CompileError::TypeError(format!(
                        "vector slice [{start}..{}] out of bounds (len {vec_len})",
                        start + length
                    )));
                }
                let w = descriptor_zkir_slots(elt_type)?.len();
                Ok(LoweredValue {
                    ty: result_type.clone(),
                    slots: base.slots[start * w..(start + length) * w].to_vec(),
                })
            }
            other => Err(CompileError::TypeError(format!(
                "sequence slice on non-sequence type {other}"
            ))),
        }
    }

    fn lower_cast(
        &mut self,
        value: &Expression,
        to: &TypeDescriptor,
    ) -> Result<LoweredValue, CompileError> {
        let v = self.lower_expr(value, None)?;
        if let TypeDescriptor::Bytes { length } = unwrap_alias(&v.ty) {
            return self.lower_cast_from_bytes(&v, *length, to);
        }
        if let TypeDescriptor::Uint { maxval, .. } = unwrap_alias(to)
            && v.slots.len() == 1
            && v.slots[0].ir_type == ZkirType::Native
        {
            self.emit_uint_range_check(&v.slots[0].operand, maxval, true)?;
            return Ok(LoweredValue::single_native(
                to.clone(),
                v.slots[0].operand.clone(),
            ));
        }
        self.coerce_value(v, to)
    }

    fn lower_cast_from_bytes(
        &mut self,
        val: &LoweredValue,
        length: u32,
        to: &TypeDescriptor,
    ) -> Result<LoweredValue, CompileError> {
        if matches!(unwrap_alias(to), TypeDescriptor::Bytes { length: l } if *l == length) {
            return Ok(LoweredValue {
                ty: to.clone(),
                slots: val.slots.clone(),
            });
        }
        if let Some(ft) = FieldType::of_descriptor(unwrap_alias(to)) {
            let bytes_op = self.fab_bytes_to_zkir_bytes(val, length)?;
            let target_zkir = field_type_to_zkir_type(ft);
            let out = self.fresh_var();
            self.instructions
                .push(instr::from_bytes(&bytes_op, target_zkir, &out));
            let out_op = ZkirOperand::Var(out);
            if ft == FieldType::Field && length >= 32 {
                self.emit_assert_canonical_bytes_to_field(&out_op, &bytes_op, length);
            }
            return Ok(LoweredValue::single_typed(to.clone(), target_zkir, out_op));
        }
        if matches!(
            unwrap_alias(to),
            TypeDescriptor::JubjubPoint
                | TypeDescriptor::Secp256k1Point
                | TypeDescriptor::Secp256r1Point
                | TypeDescriptor::Curve25519Point
        ) {
            let bytes_op = self.fab_bytes_to_zkir_bytes(val, length)?;
            let target_zkir = descriptor_zkir_slots(to)?[0];
            let out = self.fresh_var();
            self.instructions
                .push(instr::from_bytes(&bytes_op, target_zkir, &out));
            return Ok(LoweredValue::single_typed(
                to.clone(),
                target_zkir,
                ZkirOperand::Var(out),
            ));
        }
        if matches!(
            unwrap_alias(to),
            TypeDescriptor::Uint { .. } | TypeDescriptor::Boolean
        ) && length <= FR_BYTES_STORED
            && val.slots.len() == 1
        {
            let op = val.slots[0].operand.clone();
            let res = LoweredValue::single_native(to.clone(), op);
            self.emit_type_constraints(&res, true)?;
            return Ok(res);
        }
        Err(CompileError::Unsupported(format!(
            "cast from Bytes<{length}> to {to}"
        )))
    }

    // -----------------------------------------------------------------------
    // Calls: internal circuit inlining, witnesses, native crypto intrinsics
    // -----------------------------------------------------------------------

    fn lower_call(
        &mut self,
        function: &str,
        function_uniq: Option<u64>,
        arguments: &[Expression],
        expected_ty: Option<&TypeDescriptor>,
    ) -> Result<LoweredValue, CompileError> {
        // `disclose` is a privacy-type marker; identity at the ZKIR level.
        if function == "disclose" && arguments.len() == 1 {
            return self.lower_expr(&arguments[0], expected_ty);
        }

        // 1. Internal helper circuit -> inline with cycle detection.
        if let Some(callee) = find_circuit(self.ir, function, function_uniq) {
            return self.inline_circuit_call(callee, arguments);
        }

        // 2. Declared witness -> `private_input` + type range constraints.
        if let Some(witness) = find_witness(self.ir, function) {
            return self.lower_witness_call(witness, arguments);
        }

        // 3. Declared native -> witness-class natives (and kernel witnesses such as
        //    `ownPublicKey`, `createZswapOutput`, `createZswapInput`) emit `private_input`;
        //    all other natives resolve via `Native::resolve_intrinsic()`.
        if let Some(native) = find_native(self.ir, function, function_uniq) {
            let intrinsic = native.resolve_intrinsic().to_owned();
            if native.class == "witness"
                || matches!(
                    intrinsic.as_str(),
                    "ownPublicKey" | "createZswapOutput" | "createZswapInput"
                )
            {
                return self.lower_private_input_call(
                    &native.name,
                    &native.arguments,
                    &native.result_type,
                    arguments,
                );
            }
            return self.lower_native_intrinsic(&intrinsic, Some(native), arguments, expected_ty);
        }

        // 4. Direct intrinsic fallback (for frontends emitting intrinsics directly).
        let intrinsic = canonical_intrinsic_name(function);
        self.lower_native_intrinsic(intrinsic, None, arguments, expected_ty)
    }

    fn inline_circuit_call(
        &mut self,
        callee: &'a CircuitBody,
        arguments: &[Expression],
    ) -> Result<LoweredValue, CompileError> {
        let key = (callee.internal_name.clone(), callee.internal_uniq);
        if self.call_stack.contains(&key) {
            return Err(CompileError::CyclicCall(callee.name.clone()));
        }
        if arguments.len() != callee.arguments.len() {
            return Err(CompileError::InvalidIr(format!(
                "call to `{}`: expected {} args, got {}",
                callee.name,
                callee.arguments.len(),
                arguments.len()
            )));
        }

        let mut arg_env = BTreeMap::new();
        for (expr, param) in arguments.iter().zip(&callee.arguments) {
            let v = self.lower_expr(expr, Some(&param.arg_type))?;
            let coerced = self.coerce_value(v, &param.arg_type)?;
            arg_env.insert(param.name.clone(), coerced);
        }

        self.call_stack.insert(key.clone());
        let saved_env = std::mem::replace(&mut self.env, arg_env);
        let result = self.lower_stmt(&callee.body, Some(&callee.result_type));
        self.env = saved_env;
        self.call_stack.remove(&key);

        let val = result?;
        self.coerce_value(val, &callee.result_type)
    }

    fn lower_witness_call(
        &mut self,
        witness: &'a Witness,
        arguments: &[Expression],
    ) -> Result<LoweredValue, CompileError> {
        self.lower_private_input_call(
            &witness.name,
            &witness.arguments,
            &witness.result_type,
            arguments,
        )
    }

    /// Lower a witness or witness-class native call (`ownPublicKey`,
    /// `createZswapOutput`, `createZswapInput`, or custom `class == "witness"`
    /// natives) by evaluating arguments under the current guard, emitting one
    /// guarded `private_input` per ZKIR slot of `result_type`, and constraining
    /// the returned slots to match `result_type`.
    fn lower_private_input_call(
        &mut self,
        name: &str,
        arg_defs: &[Argument],
        result_type: &TypeDescriptor,
        arguments: &[Expression],
    ) -> Result<LoweredValue, CompileError> {
        // Evaluate arguments under current guard for any side effects.
        for (i, arg_expr) in arguments.iter().enumerate() {
            let exp = arg_defs.get(i).map(|a| &a.arg_type);
            let _ = self.lower_expr(arg_expr, exp)?;
        }

        self.emit_private_input_value(name, result_type)
    }

    fn emit_private_input_value(
        &mut self,
        name: &str,
        result_type: &TypeDescriptor,
    ) -> Result<LoweredValue, CompileError> {
        let slot_types = descriptor_zkir_slots(result_type)?;
        let guard_copy = self.guard_opt().cloned();
        let mut slots = Vec::with_capacity(slot_types.len());
        for ir_type in slot_types {
            let out = self.fresh_named(name);
            self.instructions
                .push(instr::private_input(guard_copy.as_ref(), ir_type, &out));
            slots.push(TypedSlot {
                operand: ZkirOperand::Var(out),
                ir_type,
            });
        }
        let val = LoweredValue {
            ty: result_type.clone(),
            slots,
        };
        self.emit_type_constraints(&val, true)?;
        Ok(val)
    }

    /// Lower a cross-contract call (`Expression::ContractCall`) into the ZKIR
    /// sequence matching `kernel.claimContractCall`:
    /// 1. Lower the callee address (`Bytes<32>`, 2 FAB MSB-first field atoms) and arguments.
    /// 2. Read the callee's return value (with type/range constraints) and commitment
    ///    randomness (`cc_rand`) from the private transcript under the active path guard.
    /// 3. Compute `comm = transient_hash([cc_rand, arg_atoms..., return_atoms...])`.
    /// 4. Emit the 9 guarded `impact` instructions inserting
    ///    `(seq, address, ep_hash, comm)` into kernel `claimedContractCalls` (field 3).
    fn lower_contract_call(
        &mut self,
        circuit: &str,
        address: &Expression,
        address_type: &TypeDescriptor,
        arguments: &[Expression],
    ) -> Result<LoweredValue, CompileError> {
        let sig = find_contract_circuit(self.ir, address_type, circuit)?;
        if arguments.len() != sig.argument_types.len() {
            return Err(CompileError::InvalidIr(format!(
                "contract-call `{circuit}` expects {} argument(s), got {}",
                sig.argument_types.len(),
                arguments.len()
            )));
        }

        // Lower callee address and extract its 2 FAB MSB-first `Bytes<32>` slots.
        let addr_val = self.lower_expr(address, Some(address_type))?;
        let addr_ops = self.value_to_fab_native_operands(&addr_val);
        if addr_ops.len() != 2 {
            return Err(CompileError::TypeError(format!(
                "contract-call `{circuit}` address must lower to 2 Bytes<32> field slots, got {}",
                addr_ops.len()
            )));
        }

        // Lower and coerce each argument to the callee signature's parameter type.
        let mut eval_args = Vec::with_capacity(arguments.len());
        for (arg_expr, arg_ty) in arguments.iter().zip(&sig.argument_types) {
            let lowered = self.lower_expr(arg_expr, Some(arg_ty))?;
            eval_args.push(self.coerce_value(lowered, arg_ty)?);
        }

        // Receive return value and commitment randomness from private transcript.
        let ret_val = self.emit_private_input_value("cc_ret", &sig.result_type)?;
        let cc_rand_var = self.fresh_named("cc_rand");
        let guard_copy = self.guard_opt().cloned();
        self.instructions.push(instr::private_input(
            guard_copy.as_ref(),
            ZkirType::Native,
            &cc_rand_var,
        ));
        let cc_rand_op = ZkirOperand::Var(cc_rand_var);

        // Communications commitment: `transient_commit([args..., ret...], cc_rand)`
        // = `transient_hash([cc_rand, arg_atoms..., return_atoms...])`.
        let mut comm_inputs = Vec::new();
        comm_inputs.push(cc_rand_op);
        for arg_val in &eval_args {
            comm_inputs.extend(self.value_to_fab_native_operands(arg_val));
        }
        comm_inputs.extend(self.value_to_fab_native_operands(&ret_val));
        let comm_var = self.fresh_named("comm");
        self.instructions
            .push(instr::transient_hash(&comm_inputs, &comm_var));
        let comm_op = ZkirOperand::Var(comm_var);

        // Entry-point hash `EntryPointBuf::from(circuit).ep_hash()` as 2 FAB `Bytes<32>` limbs.
        let entry_point: EntryPointBuf = circuit.as_bytes().into();
        let ep_hash_val = bytes_slice_to_fab_value(&entry_point.ep_hash().0, 32);
        let ep_hash_ops = self.value_to_fab_native_operands(&ep_hash_val);
        debug_assert_eq!(ep_hash_ops.len(), 2);

        // Emit `kernel.claimContractCall(address, ep_hash, comm)` under current guard:
        //   Swap(0)
        //   Idx(cached=true, push_path=true, [Key::Value(3u8)])
        //   Dup(0)
        //   Size
        //   Push(storage=false, Cell([Bytes<32>(addr), Bytes<32>(ep_hash), Field(comm)]))
        //   Concat(cached=true, n=160)
        //   Push(storage=false, Null)
        //   Ins(cached=true, n=2)
        //   Swap(0)
        self.emit_impact(&[ZkirOperand::imm_u64(0x40)]);
        self.emit_impact(&[
            ZkirOperand::imm_u64(0x80),
            ZkirOperand::one(),
            ZkirOperand::one(),
            ZkirOperand::imm_u64(0x03),
        ]);
        self.emit_impact(&[ZkirOperand::imm_u64(0x30)]);
        self.emit_impact(&[ZkirOperand::imm_u64(0x04)]);
        self.emit_impact(&[
            ZkirOperand::imm_u64(0x10),
            ZkirOperand::one(),
            ZkirOperand::imm_u64(0x03),
            ZkirOperand::imm_u64(0x20),
            ZkirOperand::imm_u64(0x20),
            ZkirOperand::neg_two(),
            addr_ops[0].clone(),
            addr_ops[1].clone(),
            ep_hash_ops[0].clone(),
            ep_hash_ops[1].clone(),
            comm_op,
        ]);
        self.emit_impact(&[ZkirOperand::imm_u64(0x17), ZkirOperand::imm_u64(160)]);
        self.emit_impact(&[ZkirOperand::imm_u64(0x10), ZkirOperand::zero()]);
        self.emit_impact(&[ZkirOperand::imm_u64(0xa2)]);
        self.emit_impact(&[ZkirOperand::imm_u64(0x40)]);

        Ok(ret_val)
    }

    #[allow(clippy::too_many_lines)]
    fn lower_native_intrinsic(
        &mut self,
        intrinsic: &str,
        native_def: Option<&'a Native>,
        arguments: &[Expression],
        expected_ty: Option<&TypeDescriptor>,
    ) -> Result<LoweredValue, CompileError> {
        let mut eval_args = Vec::with_capacity(arguments.len());
        for (i, expr) in arguments.iter().enumerate() {
            let exp = native_def
                .and_then(|n| n.arguments.get(i))
                .map(|a| &a.arg_type);
            eval_args.push(self.lower_expr(expr, exp)?);
        }

        match intrinsic {
            "persistentHash" => {
                let [val] = eval_args.as_slice() else {
                    return Err(CompileError::InvalidIr(
                        "persistentHash expects 1 argument".to_owned(),
                    ));
                };
                let layout = FieldLayout::from_descriptor(&val.ty).ok_or_else(|| {
                    CompileError::TypeError(format!(
                        "persistentHash input type {} is not flat",
                        val.ty
                    ))
                })?;
                let inputs = self.value_to_fab_native_operands(val);
                let out = self.fresh_named("phash");
                self.instructions
                    .push(instr::persistent_hash(&layout, &inputs, &out));
                Ok(self.zkir_bytes_to_fab_value(&ZkirOperand::Var(out), 32))
            }

            "persistentCommit" => {
                let [val, opening] = eval_args.as_slice() else {
                    return Err(CompileError::InvalidIr(
                        "persistentCommit expects 2 arguments (value, opening)".to_owned(),
                    ));
                };
                let opening_layout =
                    FieldLayout::from_descriptor(&opening.ty).ok_or_else(|| {
                        CompileError::TypeError(format!(
                            "persistentCommit opening type {} is not flat",
                            opening.ty
                        ))
                    })?;
                let val_layout = FieldLayout::from_descriptor(&val.ty).ok_or_else(|| {
                    CompileError::TypeError(format!(
                        "persistentCommit value type {} is not flat",
                        val.ty
                    ))
                })?;
                let mut atoms = opening_layout.atoms;
                atoms.extend(val_layout.atoms);
                let combined_layout = FieldLayout { atoms };
                let mut inputs = self.value_to_fab_native_operands(opening);
                inputs.extend(self.value_to_fab_native_operands(val));
                let out = self.fresh_named("pcommit");
                self.instructions
                    .push(instr::persistent_hash(&combined_layout, &inputs, &out));
                Ok(self.zkir_bytes_to_fab_value(&ZkirOperand::Var(out), 32))
            }

            "transientHash" => {
                let [val] = eval_args.as_slice() else {
                    return Err(CompileError::InvalidIr(
                        "transientHash expects 1 argument".to_owned(),
                    ));
                };
                let inputs = self.value_to_fab_native_operands(val);
                let out = self.fresh_named("thash");
                self.instructions.push(instr::transient_hash(&inputs, &out));
                Ok(LoweredValue::single_native(
                    TypeDescriptor::Field,
                    ZkirOperand::Var(out),
                ))
            }

            "transientCommit" => {
                let [val, opening] = eval_args.as_slice() else {
                    return Err(CompileError::InvalidIr(
                        "transientCommit expects 2 arguments (value, opening)".to_owned(),
                    ));
                };
                let mut inputs = self.value_to_fab_native_operands(opening);
                inputs.extend(self.value_to_fab_native_operands(val));
                let out = self.fresh_named("tcommit");
                self.instructions.push(instr::transient_hash(&inputs, &out));
                Ok(LoweredValue::single_native(
                    TypeDescriptor::Field,
                    ZkirOperand::Var(out),
                ))
            }

            "degradeToTransient" => {
                let [val] = eval_args.as_slice() else {
                    return Err(CompileError::InvalidIr(
                        "degradeToTransient expects 1 argument".to_owned(),
                    ));
                };
                // `Bytes<32>` in FAB MSB-first has [byte[31], bytes[0..31]]; `degrade_to_transient`
                // extracts the second field element (`field_vec()[1]`).
                if val.slots.len() != 2 {
                    return Err(CompileError::TypeError(format!(
                        "degradeToTransient expects Bytes<32> (2 slots), got {} slots",
                        val.slots.len()
                    )));
                }
                Ok(LoweredValue::single_native(
                    TypeDescriptor::Field,
                    val.slots[1].operand.clone(),
                ))
            }

            "upgradeFromTransient" => {
                let [val] = eval_args.as_slice() else {
                    return Err(CompileError::InvalidIr(
                        "upgradeFromTransient expects 1 argument".to_owned(),
                    ));
                };
                let op = val.expect_single_native("upgradeFromTransient")?.clone();
                let b32 = self.fresh_var();
                self.instructions.push(instr::to_bytes(&op, &b32));
                let b31 = self.fresh_var();
                self.instructions
                    .push(instr::slice(&ZkirOperand::Var(b32), 0, 31, &b31));
                let low = self.fresh_var();
                self.instructions.push(instr::bytes_into_natives(
                    &ZkirOperand::Var(b31),
                    std::slice::from_ref(&low),
                ));
                Ok(LoweredValue {
                    ty: TypeDescriptor::Bytes { length: 32 },
                    slots: vec![
                        TypedSlot {
                            operand: ZkirOperand::zero(),
                            ir_type: ZkirType::Native,
                        },
                        TypedSlot {
                            operand: ZkirOperand::Var(low),
                            ir_type: ZkirType::Native,
                        },
                    ],
                })
            }

            "keccak256" => {
                let [val] = eval_args.as_slice() else {
                    return Err(CompileError::InvalidIr(
                        "keccak256 expects 1 argument".to_owned(),
                    ));
                };
                let layout = FieldLayout::from_descriptor(&val.ty).ok_or_else(|| {
                    CompileError::TypeError(format!("keccak256 input type {} is not flat", val.ty))
                })?;
                let inputs = self.value_to_fab_native_operands(val);
                let out = self.fresh_named("keccak");
                self.instructions
                    .push(instr::keccak256(&layout, &inputs, &out));
                Ok(self.zkir_bytes_to_fab_value(&ZkirOperand::Var(out), 32))
            }

            "sha512" => {
                let [val] = eval_args.as_slice() else {
                    return Err(CompileError::InvalidIr(
                        "sha512 expects 1 argument".to_owned(),
                    ));
                };
                let layout = FieldLayout::from_descriptor(&val.ty).ok_or_else(|| {
                    CompileError::TypeError(format!("sha512 input type {} is not flat", val.ty))
                })?;
                let inputs = self.value_to_fab_native_operands(val);
                let out = self.fresh_named("sha512");
                self.instructions
                    .push(instr::sha512(&layout, &inputs, &out));
                Ok(self.zkir_bytes_to_fab_value(&ZkirOperand::Var(out), 64))
            }

            "hashToCurve" => {
                let [val] = eval_args.as_slice() else {
                    return Err(CompileError::InvalidIr(
                        "hashToCurve expects 1 argument".to_owned(),
                    ));
                };
                let inputs = self.value_to_fab_native_operands(val);
                let out = self.fresh_named("h2c");
                self.instructions.push(instr::hash_to_curve(&inputs, &out));
                Ok(LoweredValue::single_typed(
                    TypeDescriptor::JubjubPoint,
                    ZkirType::JubjubPoint,
                    ZkirOperand::Var(out),
                ))
            }

            "tokenType" => {
                let [domain_sep, contract_addr] = eval_args.as_slice() else {
                    return Err(CompileError::InvalidIr(
                        "tokenType expects 2 arguments (domain_sep, contract_address)".to_owned(),
                    ));
                };
                let mut prefix = [0u8; 32];
                let tag = b"midnight:derive_token";
                prefix[..tag.len()].copy_from_slice(tag);
                let prefix_val = bytes_slice_to_fab_value(&prefix, 32);
                let layout = FieldLayout {
                    atoms: vec![
                        AtomLayout::Bytes { length: 32 },
                        AtomLayout::Bytes { length: 32 },
                        AtomLayout::Bytes { length: 32 },
                    ],
                };
                let mut inputs = self.value_to_fab_native_operands(&prefix_val);
                inputs.extend(self.value_to_fab_native_operands(domain_sep));
                inputs.extend(self.value_to_fab_native_operands(contract_addr));
                let out = self.fresh_named("toktype");
                self.instructions
                    .push(instr::persistent_hash(&layout, &inputs, &out));
                Ok(self.zkir_bytes_to_fab_value(&ZkirOperand::Var(out), 32))
            }

            "ecAdd" | "secp256k1Add" | "secp256r1Add" | "curve25519Add" => {
                let [a, b] = eval_args.as_slice() else {
                    return Err(CompileError::InvalidIr(format!(
                        "{intrinsic} expects 2 arguments"
                    )));
                };
                let sa = a.expect_single_slot(intrinsic)?;
                let sb = b.expect_single_slot(intrinsic)?;
                let out = self.emit_add(&sa.operand, &sb.operand);
                Ok(LoweredValue::single_typed(a.ty.clone(), sa.ir_type, out))
            }

            "ecMul" | "secp256k1Mul" | "secp256r1Mul" | "curve25519Mul" => {
                let [pt, scalar] = eval_args.as_slice() else {
                    return Err(CompileError::InvalidIr(format!(
                        "{intrinsic} expects 2 arguments"
                    )));
                };
                let spt = pt.expect_single_slot(intrinsic)?;
                let ss = scalar.expect_single_slot(intrinsic)?;
                let scalar_op =
                    if spt.ir_type == ZkirType::JubjubPoint && ss.ir_type == ZkirType::Native {
                        let conv = self.fresh_var();
                        self.instructions
                            .push(instr::jubjub_scalar_from_native(&ss.operand, &conv));
                        ZkirOperand::Var(conv)
                    } else {
                        ss.operand.clone()
                    };
                let out = self.fresh_var();
                self.instructions
                    .push(instr::ec_mul(&spt.operand, &scalar_op, &out));
                Ok(LoweredValue::single_typed(
                    pt.ty.clone(),
                    spt.ir_type,
                    ZkirOperand::Var(out),
                ))
            }

            "ecMulGenerator"
            | "secp256k1MulGenerator"
            | "secp256r1MulGenerator"
            | "curve25519MulGenerator" => {
                let [scalar] = eval_args.as_slice() else {
                    return Err(CompileError::InvalidIr(format!(
                        "{intrinsic} expects 1 argument"
                    )));
                };
                let ss = scalar.expect_single_slot(intrinsic)?;
                let (scalar_op, point_ty, point_zkir) = match ss.ir_type {
                    ZkirType::Native => {
                        let conv = self.fresh_var();
                        self.instructions
                            .push(instr::jubjub_scalar_from_native(&ss.operand, &conv));
                        (
                            ZkirOperand::Var(conv),
                            TypeDescriptor::JubjubPoint,
                            ZkirType::JubjubPoint,
                        )
                    }
                    ZkirType::JubjubScalar => (
                        ss.operand.clone(),
                        TypeDescriptor::JubjubPoint,
                        ZkirType::JubjubPoint,
                    ),
                    ZkirType::Secp256k1Scalar => (
                        ss.operand.clone(),
                        TypeDescriptor::Secp256k1Point,
                        ZkirType::Secp256k1Point,
                    ),
                    ZkirType::Secp256r1Scalar => (
                        ss.operand.clone(),
                        TypeDescriptor::Secp256r1Point,
                        ZkirType::Secp256r1Point,
                    ),
                    ZkirType::Curve25519Scalar => (
                        ss.operand.clone(),
                        TypeDescriptor::Curve25519Point,
                        ZkirType::Curve25519Point,
                    ),
                    other => {
                        return Err(CompileError::TypeError(format!(
                            "{intrinsic}: invalid scalar type {other:?}"
                        )));
                    }
                };
                let out = self.fresh_var();
                self.instructions
                    .push(instr::ec_mul_generator(&scalar_op, &out));
                Ok(LoweredValue::single_typed(
                    point_ty,
                    point_zkir,
                    ZkirOperand::Var(out),
                ))
            }

            "ecNeg"
            | "neg"
            | "secp256k1BaseNeg"
            | "secp256k1ScalarNeg"
            | "secp256r1BaseNeg"
            | "secp256r1ScalarNeg"
            | "curve25519BaseNeg"
            | "curve25519ScalarNeg" => {
                let [val] = eval_args.as_slice() else {
                    return Err(CompileError::InvalidIr(format!(
                        "{intrinsic} expects 1 argument"
                    )));
                };
                let s = val.expect_single_slot(intrinsic)?;
                let out = self.emit_neg(&s.operand);
                Ok(LoweredValue::single_typed(val.ty.clone(), s.ir_type, out))
            }

            "inv"
            | "secp256k1BaseInv"
            | "secp256k1ScalarInv"
            | "secp256r1BaseInv"
            | "secp256r1ScalarInv"
            | "curve25519BaseInv"
            | "curve25519ScalarInv" => {
                let [val] = eval_args.as_slice() else {
                    return Err(CompileError::InvalidIr(format!(
                        "{intrinsic} expects 1 argument"
                    )));
                };
                let s = val.expect_single_slot(intrinsic)?.clone();
                let inv_slot = self.emit_guarded_inv(&s)?;
                Ok(LoweredValue {
                    ty: val.ty.clone(),
                    slots: vec![inv_slot],
                })
            }

            "jubjubPointX" | "secp256k1PointX" | "secp256r1PointX" | "curve25519PointX" => {
                let [pt] = eval_args.as_slice() else {
                    return Err(CompileError::InvalidIr(format!(
                        "{intrinsic} expects 1 argument"
                    )));
                };
                let s = pt.expect_single_slot(intrinsic)?;
                let (base_ty, base_zkir) = point_base_type(s.ir_type)?;
                let x = self.fresh_var();
                let y = self.fresh_var();
                self.instructions
                    .push(instr::into_coordinates(&s.operand, &x, &y));
                Ok(LoweredValue::single_typed(
                    base_ty,
                    base_zkir,
                    ZkirOperand::Var(x),
                ))
            }

            "jubjubPointY" | "secp256k1PointY" | "secp256r1PointY" | "curve25519PointY" => {
                let [pt] = eval_args.as_slice() else {
                    return Err(CompileError::InvalidIr(format!(
                        "{intrinsic} expects 1 argument"
                    )));
                };
                let s = pt.expect_single_slot(intrinsic)?;
                let (base_ty, base_zkir) = point_base_type(s.ir_type)?;
                let x = self.fresh_var();
                let y = self.fresh_var();
                self.instructions
                    .push(instr::into_coordinates(&s.operand, &x, &y));
                Ok(LoweredValue::single_typed(
                    base_ty,
                    base_zkir,
                    ZkirOperand::Var(y),
                ))
            }

            "constructJubjubPoint" => {
                let [x, y] = eval_args.as_slice() else {
                    return Err(CompileError::InvalidIr(
                        "constructJubjubPoint expects 2 arguments".to_owned(),
                    ));
                };
                let sx = x.expect_single_slot(intrinsic)?;
                let sy = y.expect_single_slot(intrinsic)?;
                let out = self.fresh_var();
                self.instructions
                    .push(instr::from_coordinates(&sx.operand, &sy.operand, &out));
                Ok(LoweredValue::single_typed(
                    TypeDescriptor::JubjubPoint,
                    ZkirType::JubjubPoint,
                    ZkirOperand::Var(out),
                ))
            }

            "jubjubScalarFromNative" | "reduceModJubjubOrder" => {
                let [x] = eval_args.as_slice() else {
                    return Err(CompileError::InvalidIr(format!(
                        "{intrinsic} expects 1 argument"
                    )));
                };
                let sx = x.expect_single_native(intrinsic)?.clone();
                let out = self.fresh_var();
                self.instructions
                    .push(instr::jubjub_scalar_from_native(&sx, &out));
                Ok(LoweredValue::single_typed(
                    expected_ty.cloned().unwrap_or(TypeDescriptor::JubjubScalar),
                    ZkirType::JubjubScalar,
                    ZkirOperand::Var(out),
                ))
            }

            "ed25519Verify" => self.lower_ed25519_verify(&eval_args),

            "secp256r1EcdsaVerify" => self.lower_ecdsa_verify(&eval_args, EcdsaCurve::Secp256r1),

            "secp256k1EcdsaVerify" => self.lower_ecdsa_verify(&eval_args, EcdsaCurve::Secp256k1),

            "ownPublicKey" => {
                if !eval_args.is_empty() {
                    return Err(CompileError::InvalidIr(
                        "ownPublicKey expects 0 arguments".to_owned(),
                    ));
                }
                let result_ty = expected_ty
                    .cloned()
                    .unwrap_or_else(|| TypeDescriptor::Struct {
                        name: "ZswapCoinPublicKey".to_owned(),
                        elements: vec![StructField {
                            name: "bytes".to_owned(),
                            field_type: TypeDescriptor::Bytes { length: 32 },
                        }],
                    });
                self.emit_private_input_value("ownPublicKey", &result_ty)
            }

            "createZswapOutput" | "createZswapInput" => Ok(LoweredValue::unit()),

            other => Err(CompileError::Unsupported(format!(
                "native intrinsic `{other}`"
            ))),
        }
    }

    /// Decode a FAB `Bytes<32>` value as a `Point<Curve25519>` under `self.guard`,
    /// substituting the canonical Ed25519 generator encoding when `guard == 0` so
    /// untaken branches never make `from_bytes` unsatisfiable.
    fn emit_guarded_curve25519_point_from_fab(
        &mut self,
        fab_bytes: &LoweredValue,
    ) -> Result<ZkirOperand, CompileError> {
        let safe_bytes = if self.guard.is_one() {
            self.fab_bytes_to_zkir_bytes(fab_bytes, 32)?
        } else {
            let gen_fab = bytes_slice_to_fab_value(&ED25519_GENERATOR_BYTES, 32);
            let guard = self.guard.clone();
            let selected = self.emit_cond_select_value(&guard, fab_bytes, &gen_fab)?;
            self.fab_bytes_to_zkir_bytes(&selected, 32)?
        };
        let out = self.fresh_var();
        self.instructions.push(instr::from_bytes(
            &safe_bytes,
            ZkirType::Curve25519Point,
            &out,
        ));
        Ok(ZkirOperand::Var(out))
    }

    /// Decode a ZKIR `Bytes<32>` operand as a `Point<Curve25519>` under `self.guard`,
    /// substituting the canonical Ed25519 generator encoding when `guard == 0`.
    fn emit_guarded_curve25519_point_from_bytes(
        &mut self,
        bytes_op: &ZkirOperand,
    ) -> Result<ZkirOperand, CompileError> {
        if self.guard.is_one() {
            let out = self.fresh_var();
            self.instructions
                .push(instr::from_bytes(bytes_op, ZkirType::Curve25519Point, &out));
            return Ok(ZkirOperand::Var(out));
        }
        let raw_fab = self.zkir_bytes_to_fab_value(bytes_op, 32);
        self.emit_guarded_curve25519_point_from_fab(&raw_fab)
    }

    /// Lower standard Ed25519 verification `ed25519Verify(msg: Bytes<N>, sig, pk)` into ZKIR v3.2:
    /// `[s]B == R + [SHA512(R || A || msg) mod L]A`, rejecting non-canonical `s >= L`.
    fn lower_ed25519_verify(
        &mut self,
        args: &[LoweredValue],
    ) -> Result<LoweredValue, CompileError> {
        let [msg, sig, pk] = args else {
            return Err(CompileError::InvalidIr(
                "ed25519Verify expects 3 arguments (msg, sig, pk)".to_owned(),
            ));
        };

        // Extract (R: Point<Curve25519>, s: Scalar<Curve25519>, s_canon: Bool) from sig.
        let (r_point, s_scalar, s_canon) = self.extract_ed25519_sig(sig)?;

        // Extract A: Point<Curve25519> from pk (accepts Point<Curve25519> or Bytes<32>).
        let a_point = if pk.slots.len() == 1 && pk.slots[0].ir_type == ZkirType::Curve25519Point {
            pk.slots[0].operand.clone()
        } else {
            self.emit_guarded_curve25519_point_from_fab(pk)?
        };

        // Compress R and A to 32-byte Ed25519 encodings and convert to FAB slots for sha512.
        let r_b32 = self.fresh_var();
        self.instructions.push(instr::to_bytes(&r_point, &r_b32));
        let r_fab = self.zkir_bytes_to_fab_value(&ZkirOperand::Var(r_b32), 32);

        let a_b32 = self.fresh_var();
        self.instructions.push(instr::to_bytes(&a_point, &a_b32));
        let a_fab = self.zkir_bytes_to_fab_value(&ZkirOperand::Var(a_b32), 32);

        let msg_layout = FieldLayout::from_descriptor(&msg.ty).ok_or_else(|| {
            CompileError::TypeError(format!("ed25519Verify msg type {} is not flat", msg.ty))
        })?;
        let mut atoms = vec![
            AtomLayout::Bytes { length: 32 },
            AtomLayout::Bytes { length: 32 },
        ];
        atoms.extend(msg_layout.atoms);
        let sha_layout = FieldLayout { atoms };

        let mut sha_inputs = self.value_to_fab_native_operands(&r_fab);
        sha_inputs.extend(self.value_to_fab_native_operands(&a_fab));
        sha_inputs.extend(self.value_to_fab_native_operands(msg));

        let h64 = self.fresh_named("ed_h");
        self.instructions
            .push(instr::sha512(&sha_layout, &sha_inputs, &h64));

        // Reduce 64-byte LE digest mod Curve25519 scalar order L.
        let k = self.fresh_named("ed_k");
        self.instructions.push(instr::from_bytes(
            &ZkirOperand::Var(h64),
            ZkirType::Curve25519Scalar,
            &k,
        ));

        let lhs = self.fresh_named("ed_sb");
        self.instructions
            .push(instr::ec_mul_generator(&s_scalar, &lhs));

        let ka = self.fresh_named("ed_ka");
        self.instructions
            .push(instr::ec_mul(&a_point, &ZkirOperand::Var(k), &ka));

        let rhs = self.emit_add(&r_point, &ZkirOperand::Var(ka));

        let eq_ok = self.fresh_named("ed_ok");
        self.instructions
            .push(instr::test_eq(&ZkirOperand::Var(lhs), &rhs, &eq_ok));
        let ok = self.emit_and(&ZkirOperand::Var(eq_ok), &s_canon);

        Ok(LoweredValue::single_native(TypeDescriptor::Boolean, ok))
    }

    fn extract_ed25519_sig(
        &mut self,
        sig: &LoweredValue,
    ) -> Result<(ZkirOperand, ZkirOperand, ZkirOperand), CompileError> {
        if sig.slots.len() == 2
            && sig.slots[0].ir_type == ZkirType::Curve25519Point
            && sig.slots[1].ir_type == ZkirType::Curve25519Scalar
        {
            return Ok((
                sig.slots[0].operand.clone(),
                sig.slots[1].operand.clone(),
                ZkirOperand::one(),
            ));
        }
        // Fallback: struct { r: Bytes<32>, s: Bytes<32> } (4 native slots).
        if let TypeDescriptor::Struct { elements, .. } = unwrap_alias(&sig.ty)
            && elements.len() == 2
            && matches!(
                unwrap_alias(&elements[0].field_type),
                TypeDescriptor::Bytes { length: 32 }
            )
            && matches!(
                unwrap_alias(&elements[1].field_type),
                TypeDescriptor::Bytes { length: 32 }
            )
            && sig.slots.len() == 4
        {
            let r_val = LoweredValue {
                ty: TypeDescriptor::Bytes { length: 32 },
                slots: sig.slots[0..2].to_vec(),
            };
            let s_val = LoweredValue {
                ty: TypeDescriptor::Bytes { length: 32 },
                slots: sig.slots[2..4].to_vec(),
            };
            let r_pt = self.emit_guarded_curve25519_point_from_fab(&r_val)?;
            let s_b = self.fab_bytes_to_zkir_bytes(&s_val, 32)?;
            let s_sc = self.fresh_var();
            self.instructions
                .push(instr::from_bytes(&s_b, ZkirType::Curve25519Scalar, &s_sc));
            let s_rt = self.fresh_var();
            self.instructions
                .push(instr::to_bytes(&ZkirOperand::Var(s_sc.clone()), &s_rt));
            let s_canon = self.fresh_var();
            self.instructions
                .push(instr::test_eq(&ZkirOperand::Var(s_rt), &s_b, &s_canon));
            return Ok((r_pt, ZkirOperand::Var(s_sc), ZkirOperand::Var(s_canon)));
        }
        // Fallback: Bytes<64> (4 native slots).
        if let TypeDescriptor::Bytes { length: 64 } = unwrap_alias(&sig.ty) {
            let b64 = self.fab_bytes_to_zkir_bytes(sig, 64)?;
            let r_b = self.fresh_var();
            let s_b = self.fresh_var();
            self.instructions.push(instr::slice(&b64, 0, 32, &r_b));
            self.instructions.push(instr::slice(&b64, 32, 32, &s_b));
            let r_pt = self.emit_guarded_curve25519_point_from_bytes(&ZkirOperand::Var(r_b))?;
            let s_sc = self.fresh_var();
            self.instructions.push(instr::from_bytes(
                &ZkirOperand::Var(s_b.clone()),
                ZkirType::Curve25519Scalar,
                &s_sc,
            ));
            let s_rt = self.fresh_var();
            self.instructions
                .push(instr::to_bytes(&ZkirOperand::Var(s_sc.clone()), &s_rt));
            let s_canon = self.fresh_var();
            self.instructions.push(instr::test_eq(
                &ZkirOperand::Var(s_rt),
                &ZkirOperand::Var(s_b),
                &s_canon,
            ));
            return Ok((r_pt, ZkirOperand::Var(s_sc), ZkirOperand::Var(s_canon)));
        }
        Err(CompileError::TypeError(format!(
            "unsupported Ed25519 signature layout: {}",
            sig.ty
        )))
    }

    /// Lower ECDSA verification over secp256r1 (P-256) or secp256k1.
    #[allow(clippy::too_many_lines)]
    fn lower_ecdsa_verify(
        &mut self,
        args: &[LoweredValue],
        curve: EcdsaCurve,
    ) -> Result<LoweredValue, CompileError> {
        let [msg_hash, sig, pk] = args else {
            return Err(CompileError::InvalidIr(
                "ECDSA verify expects 3 arguments (msg_hash, sig, pk)".to_owned(),
            ));
        };
        let (scalar_t, point_t) = match curve {
            EcdsaCurve::Secp256r1 => (ZkirType::Secp256r1Scalar, ZkirType::Secp256r1Point),
            EcdsaCurve::Secp256k1 => (ZkirType::Secp256k1Scalar, ZkirType::Secp256k1Point),
        };

        // Convert big-endian 32-byte hash to scalar (reverse to LE, then from_bytes).
        let h_be = self.fab_bytes_to_zkir_bytes(msg_hash, 32)?;
        let h_le = self.fresh_var();
        self.instructions.push(instr::reverse(&h_be, &h_le));
        let z = self.fresh_named("ecdsa_z");
        self.instructions
            .push(instr::from_bytes(&ZkirOperand::Var(h_le), scalar_t, &z));

        // Extract (r, s) scalars and canonicality flag from sig.
        let (r_sc, s_sc, sig_canon) = self.extract_ecdsa_sig(sig, scalar_t)?;

        // Extract pk point.
        let pk_pt = if pk.slots.len() == 1 && pk.slots[0].ir_type == point_t {
            pk.slots[0].operand.clone()
        } else {
            return Err(CompileError::TypeError(format!(
                "ECDSA pk must be {point_t:?}, got {}",
                pk.ty
            )));
        };

        // Ensure r != 0, s != 0, and canonical `r, s < n`, and guard inversion of s.
        let zero_sc = self.load_field_zero(scalar_t)?;
        let one_sc = self.load_field_one(scalar_t)?;

        let r_is_zero = self.fresh_var();
        self.instructions
            .push(instr::test_eq(&r_sc, &zero_sc, &r_is_zero));
        let s_is_zero = self.fresh_var();
        self.instructions
            .push(instr::test_eq(&s_sc, &zero_sc, &s_is_zero));

        let r_nonzero = self.emit_not(&ZkirOperand::Var(r_is_zero));
        let s_nonzero = self.emit_not(&ZkirOperand::Var(s_is_zero));
        let rs_nonzero = self.emit_and(&r_nonzero, &s_nonzero);
        let rs_valid = self.emit_and(&rs_nonzero, &sig_canon);

        let guard = self.guard.clone();
        let can_inv = self.emit_and(&guard, &s_nonzero);
        let safe_s = self.emit_cond_select_operand(&can_inv, &s_sc, &one_sc);
        let s_inv = self.fresh_named("ecdsa_sinv");
        self.instructions.push(instr::inv(&safe_s, &s_inv));

        let u1 = self.emit_mul(&ZkirOperand::Var(z), &ZkirOperand::Var(s_inv.clone()));
        let u2 = self.emit_mul(&r_sc, &ZkirOperand::Var(s_inv));

        let p1 = self.fresh_named("ecdsa_p1");
        self.instructions.push(instr::ec_mul_generator(&u1, &p1));
        let p2 = self.fresh_named("ecdsa_p2");
        self.instructions.push(instr::ec_mul(&pk_pt, &u2, &p2));

        let pt = self.emit_add(&ZkirOperand::Var(p1), &ZkirOperand::Var(p2));

        // Guard `into_coordinates` against the identity point `O = 0 * G`: check
        // `pt == O`, select generator `G` when inactive or `pt == O`, and require `!pt_is_id`.
        let identity_pt = self.fresh_var();
        self.instructions
            .push(instr::ec_mul_generator(&zero_sc, &identity_pt));
        let pt_is_id = self.fresh_var();
        self.instructions.push(instr::test_eq(
            &pt,
            &ZkirOperand::Var(identity_pt),
            &pt_is_id,
        ));
        let pt_not_id = self.emit_not(&ZkirOperand::Var(pt_is_id));
        let use_pt = self.emit_and(&can_inv, &pt_not_id);

        let generator_pt = self.fresh_var();
        self.instructions
            .push(instr::ec_mul_generator(&one_sc, &generator_pt));
        let safe_pt = self.emit_cond_select_operand(&use_pt, &pt, &ZkirOperand::Var(generator_pt));

        let x_base = self.fresh_var();
        let y_base = self.fresh_var();
        self.instructions
            .push(instr::into_coordinates(&safe_pt, &x_base, &y_base));

        // Reduce x coordinate modulo scalar order via `to_bytes` -> `from_bytes`.
        let x_bytes = self.fresh_var();
        self.instructions
            .push(instr::to_bytes(&ZkirOperand::Var(x_base), &x_bytes));
        let x_sc = self.fresh_var();
        self.instructions.push(instr::from_bytes(
            &ZkirOperand::Var(x_bytes),
            scalar_t,
            &x_sc,
        ));

        let x_eq_r = self.fresh_var();
        self.instructions
            .push(instr::test_eq(&ZkirOperand::Var(x_sc), &r_sc, &x_eq_r));

        let valid_pt = self.emit_and(&rs_valid, &pt_not_id);
        let ok = self.emit_and(&valid_pt, &ZkirOperand::Var(x_eq_r));
        Ok(LoweredValue::single_native(TypeDescriptor::Boolean, ok))
    }

    fn extract_ecdsa_sig(
        &mut self,
        sig: &LoweredValue,
        scalar_t: ZkirType,
    ) -> Result<(ZkirOperand, ZkirOperand, ZkirOperand), CompileError> {
        if sig.slots.len() == 2
            && sig.slots[0].ir_type == scalar_t
            && sig.slots[1].ir_type == scalar_t
        {
            return Ok((
                sig.slots[0].operand.clone(),
                sig.slots[1].operand.clone(),
                ZkirOperand::one(),
            ));
        }
        // Fallback: struct { r: Bytes<32>, s: Bytes<32> } (4 native slots) or Bytes<64>.
        let (r_be, s_be) = if let TypeDescriptor::Struct { elements, .. } = unwrap_alias(&sig.ty)
            && elements.len() == 2
            && matches!(
                unwrap_alias(&elements[0].field_type),
                TypeDescriptor::Bytes { length: 32 }
            )
            && matches!(
                unwrap_alias(&elements[1].field_type),
                TypeDescriptor::Bytes { length: 32 }
            )
            && sig.slots.len() == 4
        {
            let r_val = LoweredValue {
                ty: TypeDescriptor::Bytes { length: 32 },
                slots: sig.slots[0..2].to_vec(),
            };
            let s_val = LoweredValue {
                ty: TypeDescriptor::Bytes { length: 32 },
                slots: sig.slots[2..4].to_vec(),
            };
            (
                self.fab_bytes_to_zkir_bytes(&r_val, 32)?,
                self.fab_bytes_to_zkir_bytes(&s_val, 32)?,
            )
        } else if let TypeDescriptor::Bytes { length: 64 } = unwrap_alias(&sig.ty) {
            let b64 = self.fab_bytes_to_zkir_bytes(sig, 64)?;
            let r_slice = self.fresh_var();
            let s_slice = self.fresh_var();
            self.instructions.push(instr::slice(&b64, 0, 32, &r_slice));
            self.instructions.push(instr::slice(&b64, 32, 32, &s_slice));
            (ZkirOperand::Var(r_slice), ZkirOperand::Var(s_slice))
        } else {
            return Err(CompileError::TypeError(format!(
                "unsupported ECDSA signature layout for {scalar_t:?}: {}",
                sig.ty
            )));
        };

        let r_le = self.fresh_var();
        self.instructions.push(instr::reverse(&r_be, &r_le));
        let r_sc = self.fresh_var();
        self.instructions.push(instr::from_bytes(
            &ZkirOperand::Var(r_le.clone()),
            scalar_t,
            &r_sc,
        ));
        let r_rt = self.fresh_var();
        self.instructions
            .push(instr::to_bytes(&ZkirOperand::Var(r_sc.clone()), &r_rt));
        let r_canon = self.fresh_var();
        self.instructions.push(instr::test_eq(
            &ZkirOperand::Var(r_rt),
            &ZkirOperand::Var(r_le),
            &r_canon,
        ));

        let s_le = self.fresh_var();
        self.instructions.push(instr::reverse(&s_be, &s_le));
        let s_sc = self.fresh_var();
        self.instructions.push(instr::from_bytes(
            &ZkirOperand::Var(s_le.clone()),
            scalar_t,
            &s_sc,
        ));
        let s_rt = self.fresh_var();
        self.instructions
            .push(instr::to_bytes(&ZkirOperand::Var(s_sc.clone()), &s_rt));
        let s_canon = self.fresh_var();
        self.instructions.push(instr::test_eq(
            &ZkirOperand::Var(s_rt),
            &ZkirOperand::Var(s_le),
            &s_canon,
        ));

        let sig_canon = self.emit_and(&ZkirOperand::Var(r_canon), &ZkirOperand::Var(s_canon));
        Ok((ZkirOperand::Var(r_sc), ZkirOperand::Var(s_sc), sig_canon))
    }

    // -----------------------------------------------------------------------
    // ADT-Op / VM-Instr -> ZKIR `impact` + `public_input` lowering
    // -----------------------------------------------------------------------

    fn lower_adt_op(&mut self, inv: &AdtOpInvocation) -> Result<LoweredValue, CompileError> {
        // Evaluate ADT-op arguments for any side effects (expressions referenced via
        // `vm: ref` inside `vm_ops` are resolved against `self.env`).
        for arg in &inv.arguments {
            let _ = self.lower_expr(arg, None)?;
        }
        self.lower_vm_ops(&inv.vm_ops, &inv.result_type)
    }

    #[allow(clippy::too_many_lines)]
    fn lower_vm_ops(
        &mut self,
        vm_ops: &[VmInstr],
        default_result_type: &TypeDescriptor,
    ) -> Result<LoweredValue, CompileError> {
        let mut last_read: Option<LoweredValue> = None;

        for vm_instr in vm_ops {
            let op_name = vm_instr
                .op()
                .ok_or_else(|| CompileError::InvalidIr("VmInstr missing `op` field".to_owned()))?;

            match op_name {
                "lt" => self.emit_impact(&[ZkirOperand::imm_u64(0x01)]),
                "eq" => self.emit_impact(&[ZkirOperand::imm_u64(0x02)]),
                "type" => self.emit_impact(&[ZkirOperand::imm_u64(0x03)]),
                "size" => self.emit_impact(&[ZkirOperand::imm_u64(0x04)]),
                "new" => self.emit_impact(&[ZkirOperand::imm_u64(0x05)]),
                "and" => self.emit_impact(&[ZkirOperand::imm_u64(0x06)]),
                "or" => self.emit_impact(&[ZkirOperand::imm_u64(0x07)]),
                "neg" => self.emit_impact(&[ZkirOperand::imm_u64(0x08)]),
                "log" => self.emit_impact(&[ZkirOperand::imm_u64(0x09)]),
                "root" => self.emit_impact(&[ZkirOperand::imm_u64(0x0a)]),
                "pop" => self.emit_impact(&[ZkirOperand::imm_u64(0x0b)]),
                "add" => self.emit_impact(&[ZkirOperand::imm_u64(0x14)]),
                "sub" => self.emit_impact(&[ZkirOperand::imm_u64(0x15)]),
                "member" => self.emit_impact(&[ZkirOperand::imm_u64(0x18)]),
                "ckpt" => self.emit_impact(&[ZkirOperand::imm_u64(0xff)]),

                "noop" => {
                    let n_u64 = match vm_instr.0.get("n") {
                        None | Some(RuntimeValue::Null) => 0,
                        Some(v) => eval_static_vm_int_arg(v)?,
                    };
                    let n = usize::try_from(n_u64).map_err(|_| {
                        CompileError::InvalidIr(format!("noop count {n_u64} exceeds usize"))
                    })?;
                    if n > MAX_CALL_PUBLIC_INPUTS {
                        return Err(CompileError::InvalidIr(format!(
                            "noop count {n} exceeds max public inputs {MAX_CALL_PUBLIC_INPUTS}"
                        )));
                    }
                    if n > 0 {
                        let zeros = vec![ZkirOperand::zero(); n];
                        self.emit_impact(&zeros);
                    }
                }

                "rem" => {
                    let cached = vm_field_bool(vm_instr, "cached")?;
                    let opcode = if cached { 0x1a } else { 0x19 };
                    self.emit_impact(&[ZkirOperand::imm_u64(opcode)]);
                }

                "dup" => {
                    let n = vm_field_nibble(vm_instr, "n", "dup")?;
                    self.emit_impact(&[ZkirOperand::imm_u64(u64::from(0x30 | n))]);
                }

                "swap" => {
                    let n = vm_field_nibble(vm_instr, "n", "swap")?;
                    self.emit_impact(&[ZkirOperand::imm_u64(u64::from(0x40 | n))]);
                }

                "ins" => {
                    let cached = vm_field_bool(vm_instr, "cached")?;
                    let n = vm_field_nibble(vm_instr, "n", "ins")?;
                    let base = if cached { 0xa0u8 } else { 0x90u8 };
                    self.emit_impact(&[ZkirOperand::imm_u64(u64::from(base | n))]);
                }

                "addi" => {
                    let imm = self.lower_vm_int_arg(vm_field(vm_instr, "immediate")?)?;
                    self.emit_impact(&[ZkirOperand::imm_u64(0x0e), imm]);
                }

                "subi" => {
                    let imm = self.lower_vm_int_arg(vm_field(vm_instr, "immediate")?)?;
                    self.emit_impact(&[ZkirOperand::imm_u64(0x0f), imm]);
                }

                "branch" => {
                    let skip = self.lower_vm_int_arg(vm_field(vm_instr, "skip")?)?;
                    self.emit_impact(&[ZkirOperand::imm_u64(0x12), skip]);
                }

                "jmp" => {
                    let skip = self.lower_vm_int_arg(vm_field(vm_instr, "skip")?)?;
                    self.emit_impact(&[ZkirOperand::imm_u64(0x13), skip]);
                }

                "concat" => {
                    let cached = vm_field_bool(vm_instr, "cached")?;
                    let n = self.lower_vm_int_arg(vm_field(vm_instr, "n")?)?;
                    let opcode = if cached { 0x17 } else { 0x16 };
                    self.emit_impact(&[ZkirOperand::imm_u64(opcode), n]);
                }

                "idx" => {
                    let cached = vm_field_bool(vm_instr, "cached")?;
                    let push_path = vm_field_bool(vm_instr, "pushPath")?;
                    let path = vm_field(vm_instr, "path")?.as_array().ok_or_else(|| {
                        CompileError::InvalidIr("idx.path must be an array".to_owned())
                    })?;
                    if path.is_empty() || path.len() > 16 {
                        return Err(CompileError::InvalidIr(format!(
                            "idx.path length {} must be in 1..=16",
                            path.len()
                        )));
                    }
                    let base = match (cached, push_path) {
                        (false, false) => 0x50u8,
                        (true, false) => 0x60u8,
                        (false, true) => 0x70u8,
                        (true, true) => 0x80u8,
                    };
                    #[allow(clippy::cast_possible_truncation)]
                    let opcode = base | ((path.len() - 1) as u8);
                    let mut inputs = vec![ZkirOperand::imm_u64(u64::from(opcode))];
                    for elt in path {
                        self.push_vm_path_elt_operands(elt, &mut inputs)?;
                    }
                    self.emit_impact(&inputs);
                }

                "push" => {
                    let storage = vm_field_bool(vm_instr, "storage")?;
                    let val = vm_field(vm_instr, "value")?;
                    let opcode = if storage { 0x11u64 } else { 0x10u64 };
                    let mut inputs = vec![ZkirOperand::imm_u64(opcode)];
                    self.push_vm_state_value_operands(val, &mut inputs)?;
                    self.emit_impact(&inputs);
                }

                "popeq" => {
                    let cached = vm_field_bool(vm_instr, "cached")?;
                    let read_ty = if let Some(desc_val) = vm_instr
                        .0
                        .get("result-descriptor")
                        .or_else(|| vm_instr.0.get("type"))
                    {
                        decode_runtime_value_as::<TypeDescriptor>(desc_val)?
                    } else {
                        default_result_type.clone()
                    };
                    let layout = FieldLayout::from_descriptor(&read_ty).ok_or_else(|| {
                        CompileError::TypeError(format!("popeq result type {read_ty} is not flat"))
                    })?;
                    let slot_types = descriptor_zkir_slots(&read_ty)?;
                    let guard_copy = self.guard_opt().cloned();
                    let mut slots = Vec::with_capacity(slot_types.len());
                    for ir_type in slot_types {
                        let out = self.fresh_named("pub");
                        self.instructions.push(instr::public_input(
                            guard_copy.as_ref(),
                            ir_type,
                            &out,
                        ));
                        slots.push(TypedSlot {
                            operand: ZkirOperand::Var(out),
                            ir_type,
                        });
                    }
                    let read_val = LoweredValue { ty: read_ty, slots };
                    self.emit_type_constraints(&read_val, true)?;
                    let value_ops = self.value_to_fab_native_operands(&read_val);
                    let opcode = if cached { 0x0du64 } else { 0x0cu64 };
                    let mut inputs = vec![ZkirOperand::imm_u64(opcode)];
                    inputs.extend(alignment_field_repr_operands(&layout));
                    inputs.extend(value_ops);
                    self.emit_impact(&inputs);
                    last_read = Some(read_val);
                }

                other => {
                    return Err(CompileError::Unsupported(format!(
                        "VM instruction `{other}`"
                    )));
                }
            }
        }

        Ok(last_read.unwrap_or_else(LoweredValue::unit))
    }

    fn lower_vm_int_arg(&mut self, value: &RuntimeValue) -> Result<ZkirOperand, CompileError> {
        if let Some(n) = value.as_u128() {
            return Ok(ZkirOperand::imm_u128(n));
        }
        if let Some(s) = value.as_str()
            && let Ok(n) = s.parse::<u128>()
        {
            return Ok(ZkirOperand::imm_u128(n));
        }
        let obj = value.as_object().ok_or_else(|| {
            CompileError::InvalidIr(format!("expected VM int arg object, got {value:?}"))
        })?;
        let vm_kind = obj
            .get("vm")
            .and_then(RuntimeValue::as_str)
            .ok_or_else(|| CompileError::InvalidIr("VM int arg missing `vm` key".to_owned()))?;
        match vm_kind {
            "align" => {
                let inner = obj.get("value").ok_or_else(|| {
                    CompileError::InvalidIr("vm:align missing `value`".to_owned())
                })?;
                let n = runtime_value_to_u256(inner)?;
                Ok(ZkirOperand::imm_u256(n))
            }
            "value->int" => {
                let inner = obj.get("value").ok_or_else(|| {
                    CompileError::InvalidIr("vm:value->int missing `value`".to_owned())
                })?;
                self.lower_vm_int_arg(inner)
            }
            "ref" => {
                let inner = obj
                    .get("value")
                    .ok_or_else(|| CompileError::InvalidIr("vm:ref missing `value`".to_owned()))?;
                let ty = obj
                    .get("type")
                    .map(decode_runtime_value_as::<TypeDescriptor>)
                    .transpose()?;
                let lv = self.lower_vm_ref_expr(inner, ty.as_ref())?;
                Ok(lv.expect_single_native("vm int ref")?.clone())
            }
            "add" => {
                let l = self.lower_vm_int_arg(obj.get("left").ok_or_else(|| {
                    CompileError::InvalidIr("vm:add missing `left`".to_owned())
                })?)?;
                let r = self.lower_vm_int_arg(obj.get("right").ok_or_else(|| {
                    CompileError::InvalidIr("vm:add missing `right`".to_owned())
                })?)?;
                Ok(self.emit_add(&l, &r))
            }
            "max-sizeof" => {
                let type_val = obj.get("type").ok_or_else(|| {
                    CompileError::InvalidIr("vm:max-sizeof missing `type`".to_owned())
                })?;
                let desc: TypeDescriptor = decode_runtime_value_as(type_val)?;
                let layout = FieldLayout::from_descriptor(&desc).ok_or_else(|| {
                    CompileError::TypeError(format!("max-sizeof type {desc} is not flat"))
                })?;
                Ok(ZkirOperand::imm_u64(max_aligned_size(&layout) as u64))
            }
            other => Err(CompileError::Unsupported(format!(
                "VM int wrapper `{other}`"
            ))),
        }
    }

    fn push_vm_path_elt_operands(
        &mut self,
        elt: &RuntimeValue,
        out: &mut Vec<ZkirOperand>,
    ) -> Result<(), CompileError> {
        if elt.as_str() == Some("@stack") {
            out.push(ZkirOperand::neg_one());
            return Ok(());
        }
        let obj = elt.as_object().ok_or_else(|| {
            CompileError::InvalidIr(format!("idx path element not an object: {elt:?}"))
        })?;
        let vm_kind = obj
            .get("vm")
            .and_then(RuntimeValue::as_str)
            .ok_or_else(|| CompileError::InvalidIr("path element missing `vm` key".to_owned()))?;
        match vm_kind {
            "stack" => out.push(ZkirOperand::neg_one()),
            "align" | "ref" | "null" | "aligned-concat" => {
                self.push_vm_aligned_value_operands(elt, out)?;
            }
            other => {
                return Err(CompileError::Unsupported(format!(
                    "idx path element `{other}`"
                )));
            }
        }
        Ok(())
    }

    fn push_vm_state_value_operands(
        &mut self,
        val: &RuntimeValue,
        out: &mut Vec<ZkirOperand>,
    ) -> Result<(), CompileError> {
        let obj = val.as_object().ok_or_else(|| {
            CompileError::InvalidIr(format!("state-value not an object: {val:?}"))
        })?;
        if obj.get("vm").and_then(RuntimeValue::as_str) != Some("state-value") {
            return Err(CompileError::InvalidIr(format!(
                "expected vm=state-value, got {val:?}"
            )));
        }
        let kind = obj
            .get("kind")
            .and_then(RuntimeValue::as_str)
            .ok_or_else(|| CompileError::InvalidIr("state-value missing `kind`".to_owned()))?;
        match kind {
            "null" => out.push(ZkirOperand::zero()),
            "cell" | "adt" => {
                let inner = obj.get("value").ok_or_else(|| {
                    CompileError::InvalidIr(format!("state-value `{kind}` missing `value`"))
                })?;
                out.push(ZkirOperand::one());
                self.push_vm_aligned_value_operands(inner, out)?;
            }
            "map" => {
                let entries = obj
                    .get("entries")
                    .and_then(RuntimeValue::as_array)
                    .map_or(0, Vec::len);
                if entries != 0 {
                    return Err(CompileError::Unsupported(
                        "non-empty state-value map literal in ZKIR".to_owned(),
                    ));
                }
                out.push(ZkirOperand::imm_u64(2));
            }
            "array" => {
                let values = obj
                    .get("values")
                    .and_then(RuntimeValue::as_array)
                    .ok_or_else(|| {
                        CompileError::InvalidIr("state-value array missing `values`".to_owned())
                    })?;
                let tag = 3u64 | ((values.len() as u64) << 4);
                out.push(ZkirOperand::imm_u64(tag));
                for item in values {
                    self.push_vm_state_value_operands(item, out)?;
                }
            }
            "merkle-tree" => {
                let depth = obj
                    .get("depth")
                    .and_then(RuntimeValue::as_u64)
                    .ok_or_else(|| {
                        CompileError::InvalidIr("merkle-tree missing `depth`".to_owned())
                    })?;
                let tag = 4u128 | (u128::from(depth) << 4);
                out.push(ZkirOperand::imm_u128(tag));
            }
            other => {
                return Err(CompileError::Unsupported(format!(
                    "state-value kind `{other}`"
                )));
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    fn collect_vm_aligned_parts(
        &mut self,
        val: &RuntimeValue,
    ) -> Result<(Vec<AtomLayout>, Vec<ZkirOperand>), CompileError> {
        let obj = val.as_object().ok_or_else(|| {
            CompileError::InvalidIr(format!("aligned-value not an object: {val:?}"))
        })?;
        let kind = obj
            .get("vm")
            .and_then(RuntimeValue::as_str)
            .ok_or_else(|| CompileError::InvalidIr("aligned-value missing `vm` key".to_owned()))?;
        match kind {
            "align" => {
                let inner = obj.get("value").ok_or_else(|| {
                    CompileError::InvalidIr("vm:align missing `value`".to_owned())
                })?;
                let byte_len = obj.get("bytes").and_then(RuntimeValue::as_u64).unwrap_or(1);
                let byte_len_u32 = u32::try_from(byte_len).map_err(|_| {
                    CompileError::InvalidIr(format!("align bytes out of u32: {byte_len}"))
                })?;
                let raw_bytes = if let RuntimeValue::Bytes(b) = inner {
                    let mut padded = vec![0u8; byte_len_u32 as usize];
                    let n = b.len().min(padded.len());
                    padded[..n].copy_from_slice(&b[..n]);
                    padded
                } else {
                    let v = runtime_value_to_u256(inner)?;
                    let le = v.to_le_bytes();
                    let mut padded = vec![0u8; byte_len_u32 as usize];
                    let n = le.len().min(padded.len());
                    padded[..n].copy_from_slice(&le[..n]);
                    padded
                };
                let chunks = bytes_to_field_chunks(&raw_bytes, ChunkOrder::MsbFirst);
                let ops: Vec<ZkirOperand> = chunks
                    .iter()
                    .map(|c| ZkirOperand::imm_le_bytes(c))
                    .collect();
                Ok((
                    vec![AtomLayout::Bytes {
                        length: byte_len_u32,
                    }],
                    ops,
                ))
            }
            "ref" => {
                let inner = obj
                    .get("value")
                    .ok_or_else(|| CompileError::InvalidIr("vm:ref missing `value`".to_owned()))?;
                let ty = obj
                    .get("type")
                    .map(decode_runtime_value_as::<TypeDescriptor>)
                    .transpose()?;
                let lv = self.lower_vm_ref_expr(inner, ty.as_ref())?;
                let effective_ty = ty.as_ref().unwrap_or(&lv.ty);
                let layout = FieldLayout::from_descriptor(effective_ty).ok_or_else(|| {
                    CompileError::TypeError(format!("vm:ref type {effective_ty} is not flat"))
                })?;
                let ops = self.value_to_fab_native_operands(&lv);
                Ok((layout.atoms, ops))
            }
            "null" => {
                let type_val = obj
                    .get("type")
                    .ok_or_else(|| CompileError::InvalidIr("vm:null missing `type`".to_owned()))?;
                let desc: TypeDescriptor = decode_runtime_value_as(type_val)?;
                let layout = FieldLayout::from_descriptor(&desc).ok_or_else(|| {
                    CompileError::TypeError(format!("vm:null type {desc} is not flat"))
                })?;
                let zero_ops = vec![ZkirOperand::zero(); layout.field_slots()];
                Ok((layout.atoms, zero_ops))
            }
            "aligned-concat" => {
                let values = obj
                    .get("values")
                    .and_then(RuntimeValue::as_array)
                    .ok_or_else(|| {
                        CompileError::InvalidIr("vm:aligned-concat missing `values`".to_owned())
                    })?;
                let mut atoms = Vec::new();
                let mut ops = Vec::new();
                for item in values {
                    let (a, o) = self.collect_vm_aligned_parts(item)?;
                    atoms.extend(a);
                    ops.extend(o);
                }
                Ok((atoms, ops))
            }
            "leaf-hash" => {
                let inner = obj.get("value").ok_or_else(|| {
                    CompileError::InvalidIr("vm:leaf-hash missing `value`".to_owned())
                })?;
                let (inner_atoms, inner_ops) = self.collect_vm_aligned_parts(inner)?;
                let domain = b"mdn:lh";
                let tag_val = bytes_slice_to_fab_value(domain, 6);
                let mut atoms = vec![AtomLayout::Bytes { length: 6 }];
                atoms.extend(inner_atoms);
                let layout = FieldLayout { atoms };
                let mut inputs = self.value_to_fab_native_operands(&tag_val);
                inputs.extend(inner_ops);
                let hash_var = self.fresh_named("lh");
                self.instructions
                    .push(instr::persistent_hash(&layout, &inputs, &hash_var));
                let hash_val = self.zkir_bytes_to_fab_value(&ZkirOperand::Var(hash_var), 32);
                let ops = self.value_to_fab_native_operands(&hash_val);
                Ok((vec![AtomLayout::Bytes { length: 32 }], ops))
            }
            other => Err(CompileError::Unsupported(format!(
                "aligned-value wrapper `{other}`"
            ))),
        }
    }

    fn push_vm_aligned_value_operands(
        &mut self,
        val: &RuntimeValue,
        out: &mut Vec<ZkirOperand>,
    ) -> Result<(), CompileError> {
        let (atoms, ops) = self.collect_vm_aligned_parts(val)?;
        let layout = FieldLayout { atoms };
        out.extend(alignment_field_repr_operands(&layout));
        out.extend(ops);
        Ok(())
    }

    fn lower_vm_ref_expr(
        &mut self,
        inner: &RuntimeValue,
        expected_ty: Option<&TypeDescriptor>,
    ) -> Result<LoweredValue, CompileError> {
        if let Some(obj) = inner.as_object() {
            match obj.get("kind").and_then(RuntimeValue::as_str) {
                Some("var") => {
                    let name = obj
                        .get("name")
                        .and_then(RuntimeValue::as_str)
                        .ok_or_else(|| {
                            CompileError::InvalidIr("vm ref var missing `name`".to_owned())
                        })?;
                    return self
                        .env
                        .get(name)
                        .cloned()
                        .ok_or_else(|| CompileError::UnboundVariable(name.to_owned()));
                }
                Some("literal") => {
                    let lit = obj.get("value").ok_or_else(|| {
                        CompileError::InvalidIr("vm ref literal missing `value`".to_owned())
                    })?;
                    return self.lower_literal(lit, expected_ty);
                }
                _ => {}
            }
        }
        let expr: Expression = decode_runtime_value_as(inner)?;
        self.lower_expr(&expr, expected_ty)
    }
}

#[derive(Debug, Clone, Copy)]
enum EcdsaCurve {
    Secp256r1,
    Secp256k1,
}

// ===========================================================================
// Pure helper functions
// ===========================================================================

fn unwrap_alias(ty: &TypeDescriptor) -> &TypeDescriptor {
    let mut cur = ty;
    loop {
        match cur {
            TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of } => cur = of,
            other => return other,
        }
    }
}

fn find_circuit<'a>(ir: &'a MoonIr, name: &str, uniq: Option<u64>) -> Option<&'a CircuitBody> {
    if let Some(u) = uniq
        && let Some(c) = ir
            .circuits
            .iter()
            .find(|c| (c.name == name || c.internal_name == name) && c.internal_uniq == Some(u))
    {
        return Some(c);
    }
    ir.circuits
        .iter()
        .find(|c| c.name == name || c.internal_name == name)
}

fn find_witness<'a>(ir: &'a MoonIr, name: &str) -> Option<&'a Witness> {
    ir.witnesses.iter().find(|w| w.name == name)
}

fn find_native<'a>(ir: &'a MoonIr, name: &str, uniq: Option<u64>) -> Option<&'a Native> {
    if let Some(u) = uniq
        && let Some(n) = ir
            .natives
            .iter()
            .find(|n| n.name == name && n.internal_uniq == Some(u))
    {
        return Some(n);
    }
    ir.natives.iter().find(|n| n.name == name)
}

fn find_contract_circuit<'a>(
    ir: &'a MoonIr,
    address_type: &'a TypeDescriptor,
    circuit: &str,
) -> Result<&'a ContractCircuitSig, CompileError> {
    let TypeDescriptor::Contract { name, circuits } = unwrap_alias(address_type) else {
        return Err(CompileError::TypeError(format!(
            "contract-call `{circuit}` through non-contract type {address_type}"
        )));
    };
    if let Some(sig) = circuits.iter().find(|c| c.name == circuit) {
        return Ok(sig);
    }
    for contract in &ir.contracts {
        if let TypeDescriptor::Contract {
            name: contract_name,
            circuits: contract_circuits,
        } = unwrap_alias(contract)
            && contract_name == name
            && let Some(sig) = contract_circuits.iter().find(|c| c.name == circuit)
        {
            return Ok(sig);
        }
    }
    Err(CompileError::InvalidIr(format!(
        "contract type `{name}` declares no circuit `{circuit}`"
    )))
}

/// Flatten a [`TypeDescriptor`] into its ordered ZKIR v3.2 slot types.
///
/// `Bytes<N>` expands to `ceil(N / 31)` `Native` slots (FAB MSB-first order);
/// curve points and foreign fields remain typed ZKIR values (`Point<*>`,
/// `Base<*>`, `Scalar<*>`).
fn descriptor_zkir_slots(ty: &TypeDescriptor) -> Result<Vec<ZkirType>, CompileError> {
    let mut out = Vec::new();
    push_descriptor_zkir_slots(ty, &mut out)?;
    Ok(out)
}

fn push_descriptor_zkir_slots(
    ty: &TypeDescriptor,
    out: &mut Vec<ZkirType>,
) -> Result<(), CompileError> {
    match ty {
        TypeDescriptor::Boolean
        | TypeDescriptor::Field
        | TypeDescriptor::Uint { .. }
        | TypeDescriptor::Enum { .. }
        | TypeDescriptor::Counter => out.push(ZkirType::Native),

        TypeDescriptor::JubjubScalar => out.push(ZkirType::JubjubScalar),
        TypeDescriptor::Secp256k1Base => out.push(ZkirType::Secp256k1Base),
        TypeDescriptor::Secp256k1Scalar => out.push(ZkirType::Secp256k1Scalar),
        TypeDescriptor::Secp256r1Base => out.push(ZkirType::Secp256r1Base),
        TypeDescriptor::Secp256r1Scalar => out.push(ZkirType::Secp256r1Scalar),
        TypeDescriptor::Curve25519Base => out.push(ZkirType::Curve25519Base),
        TypeDescriptor::Curve25519Scalar => out.push(ZkirType::Curve25519Scalar),
        TypeDescriptor::JubjubPoint => out.push(ZkirType::JubjubPoint),
        TypeDescriptor::Secp256k1Point => out.push(ZkirType::Secp256k1Point),
        TypeDescriptor::Secp256r1Point => out.push(ZkirType::Secp256r1Point),
        TypeDescriptor::Curve25519Point => out.push(ZkirType::Curve25519Point),

        TypeDescriptor::Bytes { length } => {
            for _ in 0..bytes_field_slots(*length) {
                out.push(ZkirType::Native);
            }
        }
        TypeDescriptor::Contract { .. } => {
            for _ in 0..bytes_field_slots(32) {
                out.push(ZkirType::Native);
            }
        }
        TypeDescriptor::Opaque { ts_type } => {
            if ts_type == "JubjubPoint" {
                out.push(ZkirType::JubjubPoint);
            } else {
                out.push(ZkirType::Native);
            }
        }
        TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of } => {
            push_descriptor_zkir_slots(of, out)?;
        }
        TypeDescriptor::Tuple { types } => {
            for t in types {
                push_descriptor_zkir_slots(t, out)?;
            }
        }
        TypeDescriptor::Vector { length, elt_type } => {
            let elem_slots = descriptor_zkir_slots(elt_type)?;
            for _ in 0..*length {
                out.extend_from_slice(&elem_slots);
            }
        }
        TypeDescriptor::Struct { elements, .. } => {
            for StructField { field_type, .. } in elements {
                push_descriptor_zkir_slots(field_type, out)?;
            }
        }
        other => {
            return Err(CompileError::TypeError(format!(
                "non-flat type `{other}` cannot be lowered to ZKIR slots"
            )));
        }
    }
    Ok(())
}

/// Bit widths of each field chunk of `Bytes<length>` in FAB MSB-first order.
/// E.g. `Bytes<32>` -> `[8, 248]`; `Bytes<64>` -> `[16, 248, 248]`.
fn bytes_chunk_bit_widths_msb(length: u32) -> Vec<u32> {
    if length == 0 {
        return Vec::new();
    }
    let full_chunks = length / FR_BYTES_STORED;
    let stray = length % FR_BYTES_STORED;
    let mut out = Vec::with_capacity(bytes_field_slots(length));
    if stray > 0 {
        out.push(stray * 8);
    }
    for _ in 0..full_chunks {
        out.push(FR_BYTES_STORED * 8);
    }
    out
}

fn bytes_slice_to_fab_value(bytes: &[u8], length: u32) -> LoweredValue {
    let chunks = bytes_to_field_chunks(bytes, ChunkOrder::MsbFirst);
    let slots = chunks
        .iter()
        .map(|limb| TypedSlot {
            operand: ZkirOperand::imm_le_bytes(limb),
            ir_type: ZkirType::Native,
        })
        .collect();
    LoweredValue {
        ty: TypeDescriptor::Bytes { length },
        slots,
    }
}

fn field_type_to_zkir_type(ft: FieldType) -> ZkirType {
    match ft {
        FieldType::Field => ZkirType::Native,
        FieldType::JubjubScalar => ZkirType::JubjubScalar,
        FieldType::Secp256k1Base => ZkirType::Secp256k1Base,
        FieldType::Secp256k1Scalar => ZkirType::Secp256k1Scalar,
        FieldType::Secp256r1Base => ZkirType::Secp256r1Base,
        FieldType::Secp256r1Scalar => ZkirType::Secp256r1Scalar,
        FieldType::Curve25519Base => ZkirType::Curve25519Base,
        FieldType::Curve25519Scalar => ZkirType::Curve25519Scalar,
    }
}

fn zkir_type_to_field_type(zt: ZkirType) -> Option<FieldType> {
    match zt {
        ZkirType::Native => Some(FieldType::Field),
        ZkirType::JubjubScalar => Some(FieldType::JubjubScalar),
        ZkirType::Secp256k1Base => Some(FieldType::Secp256k1Base),
        ZkirType::Secp256k1Scalar => Some(FieldType::Secp256k1Scalar),
        ZkirType::Secp256r1Base => Some(FieldType::Secp256r1Base),
        ZkirType::Secp256r1Scalar => Some(FieldType::Secp256r1Scalar),
        ZkirType::Curve25519Base => Some(FieldType::Curve25519Base),
        ZkirType::Curve25519Scalar => Some(FieldType::Curve25519Scalar),
        _ => None,
    }
}

fn point_base_type(point_t: ZkirType) -> Result<(TypeDescriptor, ZkirType), CompileError> {
    match point_t {
        ZkirType::JubjubPoint => Ok((TypeDescriptor::Field, ZkirType::Native)),
        ZkirType::Secp256k1Point => Ok((TypeDescriptor::Secp256k1Base, ZkirType::Secp256k1Base)),
        ZkirType::Secp256r1Point => Ok((TypeDescriptor::Secp256r1Base, ZkirType::Secp256r1Base)),
        ZkirType::Curve25519Point => Ok((TypeDescriptor::Curve25519Base, ZkirType::Curve25519Base)),
        other => Err(CompileError::TypeError(format!(
            "expected curve point type, got {other:?}"
        ))),
    }
}

fn int_lit_to_u256(lit: &IntLit) -> Result<U256, CompileError> {
    if lit.0 < I256::ZERO {
        return Err(CompileError::InvalidIr(format!(
            "expected non-negative integer bound, got {lit}"
        )));
    }
    Ok(U256::from_le_bytes(lit.0.to_le_bytes()))
}

fn u256_to_int_lit(v: U256) -> Result<IntLit, CompileError> {
    let signed = I256::from_le_bytes(v.to_le_bytes());
    if signed < I256::ZERO {
        return Err(CompileError::InvalidIr(format!(
            "U256 value {v} exceeds signed IntLit range"
        )));
    }
    Ok(IntLit(signed))
}

fn u256_bit_width(v: U256) -> u32 {
    if v == U256::ZERO {
        0
    } else {
        256 - v.leading_zeros()
    }
}

fn try_infer_uint_bits(ty: &TypeDescriptor) -> Option<u32> {
    match unwrap_alias(ty) {
        TypeDescriptor::Boolean => Some(1),
        TypeDescriptor::Counter => Some(64),
        TypeDescriptor::Uint {
            maxval,
            alignment_bytes,
        } => {
            if let Ok(u) = int_lit_to_u256(maxval) {
                return Some(u256_bit_width(u).max(1));
            }
            uint_byte_width(maxval, *alignment_bytes).map(|b| (b * 8).max(1))
        }
        TypeDescriptor::Enum { elements, .. } => {
            let max = elements.len().saturating_sub(1) as u64;
            Some(u256_bit_width(U256::from(max)).max(1))
        }
        _ => None,
    }
}

fn operand_maxval(ty: &TypeDescriptor) -> U256 {
    uint_maxval(ty).unwrap_or(FR_MODULUS - U256::ONE)
}

fn infer_uint_result_type(
    op: &str,
    lhs_ty: &TypeDescriptor,
    rhs_ty: &TypeDescriptor,
) -> Result<TypeDescriptor, CompileError> {
    let l_max = uint_maxval(lhs_ty)?;
    let r_max = uint_maxval(rhs_ty)?;
    let max = match op {
        "+" => l_max.saturating_add(r_max),
        "*" => l_max.saturating_mul(r_max),
        "-" => l_max,
        _ => l_max.max(r_max),
    };
    Ok(TypeDescriptor::Uint {
        maxval: u256_to_int_lit(max)?,
        alignment_bytes: None,
    })
}

fn uint_maxval(ty: &TypeDescriptor) -> Result<U256, CompileError> {
    match unwrap_alias(ty) {
        TypeDescriptor::Uint { maxval, .. } => int_lit_to_u256(maxval),
        TypeDescriptor::Counter => Ok(U256::from(u64::MAX)),
        TypeDescriptor::Boolean => Ok(U256::ONE),
        TypeDescriptor::Enum { elements, .. } => {
            Ok(U256::from(elements.len().saturating_sub(1) as u64))
        }
        other => Err(CompileError::TypeError(format!(
            "expected Uint operand, got {other}"
        ))),
    }
}

fn runtime_value_to_u256(v: &RuntimeValue) -> Result<U256, CompileError> {
    match v {
        RuntimeValue::Int(n) => {
            let u = u128::try_from(*n).map_err(|_| {
                CompileError::InvalidIr(format!("expected non-negative int, got {n}"))
            })?;
            Ok(U256::from(u))
        }
        RuntimeValue::Bool(b) => Ok(if *b { U256::ONE } else { U256::ZERO }),
        RuntimeValue::Bytes(bytes) => {
            if bytes.len() > 32 {
                return Err(CompileError::InvalidIr(format!(
                    "integer bytes length {} exceeds 32",
                    bytes.len()
                )));
            }
            let mut buf = [0u8; 32];
            buf[..bytes.len()].copy_from_slice(bytes);
            Ok(U256::from_le_bytes(buf))
        }
        RuntimeValue::String(s) => s
            .parse::<U256>()
            .map_err(|e| CompileError::InvalidIr(format!("invalid decimal integer `{s}`: {e}"))),
        other => Err(CompileError::TypeError(format!(
            "expected integer value, got {other:?}"
        ))),
    }
}

fn runtime_value_to_native_imm(v: &RuntimeValue) -> Result<ZkirOperand, CompileError> {
    match v {
        RuntimeValue::Int(n) if *n < 0 => {
            let mag = n.unsigned_abs();
            let mut le = mag.to_le_bytes().to_vec();
            while le.len() > 1 && le.last() == Some(&0) {
                le.pop();
            }
            Ok(ZkirOperand::Imm(format!("-0x{}", hex::encode(&le))))
        }
        _ => Ok(ZkirOperand::imm_u256(runtime_value_to_u256(v)?)),
    }
}

fn try_const_u32(expr: &Expression) -> Option<u32> {
    if let Expression::Literal { value } = expr {
        value.as_u64().and_then(|v| u32::try_from(v).ok())
    } else {
        None
    }
}

fn try_const_usize(expr: &Expression) -> Option<usize> {
    try_const_u32(expr).map(|v| v as usize)
}

fn vm_field<'a>(instr: &'a VmInstr, key: &str) -> Result<&'a RuntimeValue, CompileError> {
    instr
        .0
        .get(key)
        .ok_or_else(|| CompileError::InvalidIr(format!("VM instruction missing field `{key}`")))
}

fn vm_field_bool(instr: &VmInstr, key: &str) -> Result<bool, CompileError> {
    vm_field(instr, key)?.as_bool().ok_or_else(|| {
        CompileError::InvalidIr(format!("VM instruction field `{key}` is not a boolean"))
    })
}

fn vm_field_u8(instr: &VmInstr, key: &str) -> Result<u8, CompileError> {
    let v = vm_field(instr, key)?
        .as_u64()
        .ok_or_else(|| CompileError::InvalidIr(format!("VM field `{key}` is not an integer")))?;
    u8::try_from(v)
        .map_err(|_| CompileError::InvalidIr(format!("VM field `{key}` ({v}) out of u8 range")))
}

fn vm_field_nibble(instr: &VmInstr, key: &str, op: &str) -> Result<u8, CompileError> {
    let n = vm_field_u8(instr, key)?;
    if n >= 16 {
        return Err(CompileError::InvalidIr(format!(
            "VM `{op}` field `{key}` ({n}) must be < 16"
        )));
    }
    Ok(n)
}

/// Evaluate a compile-time-constant VM integer expression (`align`, `value->int`,
/// `max-sizeof`, `add`). Rejects dynamic expressions such as `vm: ref`.
fn eval_static_vm_int_arg(value: &RuntimeValue) -> Result<u64, CompileError> {
    if let Some(n) = value.as_u64() {
        return Ok(n);
    }
    if let Some(s) = value.as_str()
        && let Ok(n) = s.parse::<u64>()
    {
        return Ok(n);
    }
    let obj = value.as_object().ok_or_else(|| {
        CompileError::InvalidIr(format!("expected static VM int arg, got {value:?}"))
    })?;
    let vm_kind = obj
        .get("vm")
        .and_then(RuntimeValue::as_str)
        .ok_or_else(|| CompileError::InvalidIr("VM int arg missing `vm` key".to_owned()))?;
    match vm_kind {
        "align" => {
            let inner = obj
                .get("value")
                .ok_or_else(|| CompileError::InvalidIr("vm:align missing `value`".to_owned()))?;
            let n = runtime_value_to_u256(inner)?;
            u64::try_from(n).map_err(|_| {
                CompileError::InvalidIr(format!("static vm:align value {n} exceeds u64"))
            })
        }
        "value->int" => {
            let inner = obj.get("value").ok_or_else(|| {
                CompileError::InvalidIr("vm:value->int missing `value`".to_owned())
            })?;
            eval_static_vm_int_arg(inner)
        }
        "max-sizeof" => {
            let type_val = obj.get("type").ok_or_else(|| {
                CompileError::InvalidIr("vm:max-sizeof missing `type`".to_owned())
            })?;
            let desc: TypeDescriptor = decode_runtime_value_as(type_val)?;
            let layout = FieldLayout::from_descriptor(&desc).ok_or_else(|| {
                CompileError::TypeError(format!("max-sizeof type {desc} is not flat"))
            })?;
            Ok(max_aligned_size(&layout) as u64)
        }
        "add" => {
            let l = eval_static_vm_int_arg(
                obj.get("left")
                    .ok_or_else(|| CompileError::InvalidIr("vm:add missing `left`".to_owned()))?,
            )?;
            let r =
                eval_static_vm_int_arg(obj.get("right").ok_or_else(|| {
                    CompileError::InvalidIr("vm:add missing `right`".to_owned())
                })?)?;
            l.checked_add(r).ok_or_else(|| {
                CompileError::InvalidIr(format!("static vm:add overflow: {l} + {r}"))
            })
        }
        other => Err(CompileError::Unsupported(format!(
            "non-constant VM int wrapper `{other}` in static context"
        ))),
    }
}

fn decode_runtime_value_as<T: serde::de::DeserializeOwned>(
    val: &RuntimeValue,
) -> Result<T, CompileError> {
    let json = serde_json::to_value(val)
        .map_err(|e| CompileError::InvalidIr(format!("failed to convert RuntimeValue: {e}")))?;
    serde_json::from_value(json)
        .map_err(|e| CompileError::InvalidIr(format!("failed to decode IR node: {e}")))
}

fn max_aligned_size(layout: &FieldLayout) -> usize {
    layout
        .atoms
        .iter()
        .map(|atom| match *atom {
            AtomLayout::Field | AtomLayout::Compress => 34,
            AtomLayout::Bytes { length } => {
                let len = length as usize;
                let int_bytes = if len == 0 {
                    1
                } else {
                    len.bit_width().div_ceil(8) as usize
                };
                2 + int_bytes + len
            }
        })
        .sum()
}
