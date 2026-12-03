//! Live ZKIR v3.2 transcript verification and static `MP001`–`MP005` privacy
//! audit integration for the offline simulator.
//!
//! Two complementary verification layers compose cleanly with
//! [`crate::CircuitSimulator`]:
//!
//! 1. **Live ZKIR v3.2 verification** (`ZkirVerifier`, enabled under
//!    `zkir-check` on Ledger 9 builds): compiles every exported provable circuit
//!    in a [`MoonIr`] once via `moonproof-zkir-compiler`, caches each compiled
//!    `IrSource` alongside its instruction count and optimal Halo2 `k`, builds
//!    the canonical Ledger 9 `ProofPreimage` from a simulated
//!    `ExecuteCircuitResult`, and runs live `IrSource::check(&preimage)` to
//!    prove constraint satisfaction and public-transcript alignment.
//! 2. **Static privacy audit** ([`audit_contract`], [`assert_privacy_clean`]):
//!    runs the inter-procedural `MP001`–`MP005` static taint analyzer over
//!    [`MoonIr`] and fails with formatted diagnostics whenever error (`High`)
//!    or warning (`Medium`) findings are present.

use std::fmt;

use moonproof_contracts::audit::{audit_ir, format_human};
pub use moonproof_contracts::audit::{
    AuditRule, ContractAuditReport, Severity, SinkKind, StaticAuditOptions, StaticFinding,
};
use moonproof_runtime_ir::MoonIr;
use serde::{Deserialize, Serialize};

use crate::error::{Result, SimulatorError};

/// Convenience alias for [`ContractAuditReport`] from `moonproof-privacy-audit`.
pub type AuditReport = ContractAuditReport;

/// Summary returned by a successful live ZKIR v3.2 verification pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZkirCheckReport {
    /// Name of the verified exported circuit.
    pub circuit: String,
    /// Total ZKIR v3.2 instruction count in the compiled circuit.
    pub instruction_count: usize,
    /// Optimal Halo2 circuit size parameter `k` (`2^k` rows).
    pub halo2_k: u32,
    /// Number of public-transcript `impact` operations executed and verified.
    pub verified_public_ops: usize,
    /// Number of guarded `impact` operations skipped on untaken branches.
    pub guarded_skipped_ops: usize,
    /// Number of field-element atoms supplied in the private transcript.
    pub private_transcript_atoms: usize,
}

impl fmt::Display for ZkirCheckReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "zkir-check `{}`: {} instrs, k={}, {} public ops ({} guarded skipped), {} private atoms",
            self.circuit,
            self.instruction_count,
            self.halo2_k,
            self.verified_public_ops,
            self.guarded_skipped_ops,
            self.private_transcript_atoms,
        )
    }
}

#[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
mod zkir_verifier {
    use std::borrow::Cow;
    use std::collections::BTreeMap;

    use moonproof_ledger::base_crypto::fab::AlignedValue;
    use moonproof_ledger::onchain_runtime::ops::Op;
    use moonproof_ledger::onchain_runtime::result_mode::{ResultModeGather, ResultModeVerify};
    use moonproof_ledger::transient_crypto::curve::Fr;
    use moonproof_ledger::transient_crypto::fab::ValueReprAlignedValue;
    use moonproof_ledger::transient_crypto::hash::transient_commit;
    use moonproof_ledger::transient_crypto::proofs::{KeyLocation, ProofPreimage, Zkir as _};
    use moonproof_ledger::transient_crypto::repr::FieldRepr;
    use moonproof_ledger::zkir_v3::IrSource;
    use moonproof_ledger::Db;
    use moonproof_runtime::{CalleeCall, ExecuteCircuitResult};
    use moonproof_runtime_ir::MoonIr;
    use moonproof_zkir_compiler::compile_contract_to_zkir;

    use super::ZkirCheckReport;
    use crate::error::{Result, SimulatorError};

    /// Deterministic non-zero opening randomness used for offline simulation
    /// communications commitments.
    const DEFAULT_COMM_RAND: u64 = 123_456_789;

    /// Deterministic non-zero binding input used for offline simulation
    /// transcript checks.
    const DEFAULT_BINDING_INPUT: u64 = 999;

    #[derive(Debug, Clone)]
    struct CachedCircuit {
        ir_source: IrSource,
        instruction_count: usize,
        halo2_k: u32,
    }

    /// Compiled cache of live ZKIR v3.2 circuits for one contract [`MoonIr`].
    ///
    /// Construct once per contract with [`Self::compile`], then call
    /// [`Self::verify_call`] after any [`crate::CircuitSimulator::call`] to
    /// validate its execution transcript directly against `IrSource::check`.
    #[derive(Debug, Clone)]
    pub struct ZkirVerifier {
        circuits: BTreeMap<String, CachedCircuit>,
    }

    impl ZkirVerifier {
        /// Compile all exported provable circuits in `ir` to ZKIR v3.2 and
        /// cache their deserialized `IrSource`, instruction counts, and optimal
        /// Halo2 `k` values.
        pub fn compile(ir: &MoonIr) -> Result<Self> {
            let compiled = compile_contract_to_zkir(ir).map_err(|err| {
                SimulatorError::InvalidState(format!("ZKIR v3.2 compilation failed: {err}"))
            })?;

            let mut circuits = BTreeMap::new();
            for (name, circuit) in compiled {
                let instruction_count = circuit
                    .zkir_json
                    .get("instructions")
                    .and_then(serde_json::Value::as_array)
                    .map_or(0, Vec::len);
                let halo2_k = u32::from(circuit.ir_source.k());
                circuits.insert(
                    name,
                    CachedCircuit {
                        ir_source: circuit.ir_source,
                        instruction_count,
                        halo2_k,
                    },
                );
            }

            Ok(Self { circuits })
        }

        /// Cached `(instruction_count, halo2_k)` metrics for `circuit`, if it
        /// was compiled from the contract IR.
        pub fn circuit_stats(&self, circuit: &str) -> Option<(usize, u32)> {
            self.circuits
                .get(circuit)
                .map(|cached| (cached.instruction_count, cached.halo2_k))
        }

        /// Sorted names of all compiled circuits held by this verifier.
        pub fn circuit_names(&self) -> impl Iterator<Item = &str> {
            self.circuits.keys().map(String::as_str)
        }

        /// Number of compiled circuits cached by this verifier.
        pub fn len(&self) -> usize {
            self.circuits.len()
        }

        /// Returns `true` when the contract contained no exported provable
        /// circuits.
        pub fn is_empty(&self) -> bool {
            self.circuits.is_empty()
        }

        /// Assemble the canonical Ledger 9 [`ProofPreimage`] and executed
        /// public-transcript op count from a simulated [`ExecuteCircuitResult`].
        ///
        /// Drops empty `Op::Idx { path: [] }` and zero-length `Op::Ins { n: 0 }`
        /// ops, pairs every `Op::Popeq` with its gathered read result in order,
        /// and commits `(inputs || outputs)` under deterministic simulation
        /// randomness.
        pub fn build_preimage(
            res: &ExecuteCircuitResult,
            entry_point: &str,
        ) -> Result<(ProofPreimage, usize)> {
            Self::build_preimage_with_randomness(
                res,
                entry_point,
                Fr::from(DEFAULT_COMM_RAND),
                Fr::from(DEFAULT_BINDING_INPUT),
            )
        }

        /// Assemble a canonical Ledger 9 [`ProofPreimage`] with caller-chosen
        /// communications-commitment randomness and binding input.
        pub fn build_preimage_with_randomness(
            res: &ExecuteCircuitResult,
            entry_point: &str,
            comm_rand: Fr,
            binding_input: Fr,
        ) -> Result<(ProofPreimage, usize)> {
            Self::build_preimage_parts(
                &res.input,
                &res.output,
                &res.public_transcript,
                &res.private_transcript_outputs,
                &res.popeq_read_results,
                entry_point,
                comm_rand,
                binding_input,
            )
        }

        #[allow(clippy::too_many_arguments)]
        fn build_preimage_parts(
            input: &AlignedValue,
            output: &AlignedValue,
            public_transcript: &[Op<ResultModeGather, Db>],
            private_transcript_outputs: &[AlignedValue],
            popeq_read_results: &[AlignedValue],
            entry_point: &str,
            comm_rand: Fr,
            binding_input: Fr,
        ) -> Result<(ProofPreimage, usize)> {
            let mut inputs = Vec::new();
            ValueReprAlignedValue(input.clone()).field_repr(&mut inputs);

            let mut outputs = Vec::new();
            ValueReprAlignedValue(output.clone()).field_repr(&mut outputs);

            let mut private_transcript = Vec::new();
            for obs in private_transcript_outputs {
                ValueReprAlignedValue(obs.clone()).field_repr(&mut private_transcript);
            }

            let mut verify_ops: Vec<Op<ResultModeVerify, Db>> =
                Vec::with_capacity(public_transcript.len());
            let mut read_iter = popeq_read_results.iter();
            let mut public_transcript_outputs = Vec::new();

            for op in public_transcript {
                match op {
                    Op::Idx { path, .. } if path.is_empty() => {}
                    Op::Ins { n: 0, .. } => {}
                    Op::Popeq { cached, .. } => {
                        let read_val = read_iter
                            .next()
                            .ok_or_else(|| {
                                SimulatorError::InvalidState(format!(
                                    "circuit `{entry_point}` emitted more Op::Popeq ops than \
                                     popeq_read_results supplied"
                                ))
                            })?
                            .clone();
                        ValueReprAlignedValue(read_val.clone())
                            .field_repr(&mut public_transcript_outputs);
                        verify_ops.push(Op::Popeq {
                            cached: *cached,
                            result: read_val,
                        });
                    }
                    other => {
                        verify_ops.push(
                            other.clone().translate(|()| {
                                unreachable!("only Op::Popeq carries a read result")
                            }),
                        );
                    }
                }
            }

            let leftover_reads = read_iter.len();
            if leftover_reads > 0 {
                return Err(SimulatorError::InvalidState(format!(
                    "circuit `{entry_point}` supplied {leftover_reads} unused popeq_read_results"
                )));
            }

            let mut public_transcript_inputs = Vec::new();
            for op in &verify_ops {
                op.field_repr(&mut public_transcript_inputs);
            }

            let mut comm_inputs = inputs.clone();
            comm_inputs.extend_from_slice(&outputs);
            let comm = transient_commit(&comm_inputs, comm_rand);

            let preimage = ProofPreimage {
                inputs,
                private_transcript,
                public_transcript_inputs,
                public_transcript_outputs,
                binding_input,
                communications_commitment: Some((comm, comm_rand)),
                key_location: KeyLocation(Cow::Owned(entry_point.to_owned())),
            };

            Ok((preimage, verify_ops.len()))
        }

        /// Verify a simulated circuit call against its live ZKIR v3.2
        /// `IrSource::check(&preimage)`.
        ///
        /// Confirms both constraint satisfaction and that the number of
        /// non-skipped `impact` statements equals the number of executed public
        /// transcript ops recorded by the simulator.
        pub fn verify_call(
            &self,
            circuit: &str,
            res: &ExecuteCircuitResult,
        ) -> Result<ZkirCheckReport> {
            let (preimage, expected_public_ops) = Self::build_preimage(res, circuit)?;
            self.check_preimage(circuit, &preimage, expected_public_ops)
        }

        /// Verify a cross-contract [`CalleeCall`] frame against its live
        /// ZKIR v3.2 `IrSource::check(&preimage)`.
        ///
        /// Reuses the caller's communications-commitment randomness when
        /// non-zero (falling back to the deterministic simulation default) and
        /// performs the exact same transcript-alignment check as
        /// [`Self::verify_call`].
        pub fn verify_callee_call(&self, call: &CalleeCall) -> Result<ZkirCheckReport> {
            let comm_rand = if call.communication_commitment_rand == Fr::from(0u64) {
                Fr::from(DEFAULT_COMM_RAND)
            } else {
                call.communication_commitment_rand
            };
            let (preimage, expected_public_ops) = Self::build_preimage_parts(
                &call.input,
                &call.output,
                &call.public_transcript,
                &call.private_transcript_outputs,
                &call.popeq_read_results,
                &call.circuit_id,
                comm_rand,
                Fr::from(DEFAULT_BINDING_INPUT),
            )?;
            self.check_preimage(&call.circuit_id, &preimage, expected_public_ops)
        }

        fn check_preimage(
            &self,
            circuit: &str,
            preimage: &ProofPreimage,
            expected_public_ops: usize,
        ) -> Result<ZkirCheckReport> {
            let cached = self.circuits.get(circuit).ok_or_else(|| {
                let available: Vec<&str> = self.circuits.keys().map(String::as_str).collect();
                SimulatorError::InvalidState(format!(
                    "no compiled ZKIR v3.2 circuit named `{circuit}` (available: {})",
                    available.join(", ")
                ))
            })?;

            let private_transcript_atoms = preimage.private_transcript.len();

            let pi_skips = cached.ir_source.check(preimage).map_err(|err| {
                SimulatorError::InvalidState(format!(
                    "ZKIR v3.2 check failed for circuit `{circuit}`: {err}"
                ))
            })?;

            let verified_public_ops = pi_skips.iter().filter(|skip| skip.is_none()).count();
            let guarded_skipped_ops = pi_skips.len().saturating_sub(verified_public_ops);

            if verified_public_ops != expected_public_ops {
                return Err(SimulatorError::InvalidState(format!(
                    "ZKIR v3.2 check for circuit `{circuit}` executed {verified_public_ops} \
                     public transcript ops, but simulator recorded {expected_public_ops} ops \
                     (skips={pi_skips:?})"
                )));
            }

            Ok(ZkirCheckReport {
                circuit: circuit.to_owned(),
                instruction_count: cached.instruction_count,
                halo2_k: cached.halo2_k,
                verified_public_ops,
                guarded_skipped_ops,
                private_transcript_atoms,
            })
        }
    }
}

#[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
pub use zkir_verifier::ZkirVerifier;

/// Run the static `MP001`–`MP005` privacy auditor over `ir` using default
/// [`StaticAuditOptions`].
pub fn audit_contract(name: &str, ir: &MoonIr) -> ContractAuditReport {
    audit_contract_with_options(name, ir, &StaticAuditOptions::default())
}

/// Run the static `MP001`–`MP005` privacy auditor over `ir` with explicit
/// [`StaticAuditOptions`].
pub fn audit_contract_with_options(
    name: &str,
    ir: &MoonIr,
    opts: &StaticAuditOptions,
) -> ContractAuditReport {
    audit_ir(name, ir, opts)
}

/// Audit `ir` and fail with formatted `MP001`–`MP005` findings if any error
/// (`Severity::High`) or warning (`Severity::Medium`) findings are present.
pub fn assert_privacy_clean(name: &str, ir: &MoonIr) -> Result<ContractAuditReport> {
    assert_privacy_clean_with_options(name, ir, &StaticAuditOptions::default(), Severity::Medium)
}

/// Audit `ir` with explicit [`StaticAuditOptions`] and fail with formatted
/// `MP001`–`MP005` diagnostics if any finding reaches `min_severity` or above.
pub fn assert_privacy_clean_with_options(
    name: &str,
    ir: &MoonIr,
    opts: &StaticAuditOptions,
    min_severity: Severity,
) -> Result<ContractAuditReport> {
    let report = audit_ir(name, ir, opts);
    let failing = report.count_at_least(min_severity);
    if failing > 0 {
        let formatted = format_human(std::slice::from_ref(&report));
        return Err(SimulatorError::InvalidState(format!(
            "privacy audit failed for `{name}` with {failing} finding(s) at or above \
             `{min_severity}` severity:\n{formatted}"
        )));
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use moonproof_runtime_ir::ir::{
        Argument, BindingTarget, CircuitBody, Expression, MoonIr, Native, Statement,
        TypeDescriptor, Witness,
    };

    use super::*;

    fn clean_audit_ir() -> MoonIr {
        let mut ir = MoonIr::new_v3("0.36.1", "0.28.0", "0.14.0");
        ir.witnesses.push(Witness {
            name: "secret_key".to_owned(),
            arguments: Vec::new(),
            result_type: TypeDescriptor::Bytes { length: 32 },
        });
        ir.natives.push(Native {
            name: "persistentHash".to_owned(),
            internal_uniq: Some(10),
            host_symbol: "persistentHash".to_owned(),
            intrinsic: None,
            class: "circuit".to_owned(),
            arguments: Vec::new(),
            result_type: TypeDescriptor::Bytes { length: 32 },
        });
        ir.add_circuit(CircuitBody {
            name: "safe".to_owned(),
            internal_name: "_safe".to_owned(),
            internal_uniq: Some(1),
            exported: true,
            pure: false,
            proof: true,
            arguments: vec![Argument {
                name: "expected".to_owned(),
                arg_type: TypeDescriptor::Bytes { length: 32 },
            }],
            result_type: TypeDescriptor::Bytes { length: 32 },
            body: Statement::Seq {
                items: vec![
                    Statement::Const {
                        binding: BindingTarget {
                            name: "s".to_owned(),
                            binding_type: TypeDescriptor::Bytes { length: 32 },
                        },
                        value: Expression::Call {
                            function: "secret_key".to_owned(),
                            function_uniq: None,
                            arguments: Vec::new(),
                        },
                    },
                    Statement::Const {
                        binding: BindingTarget {
                            name: "h".to_owned(),
                            binding_type: TypeDescriptor::Bytes { length: 32 },
                        },
                        value: Expression::Call {
                            function: "persistentHash".to_owned(),
                            function_uniq: Some(10),
                            arguments: vec![Expression::Var {
                                name: "s".to_owned(),
                            }],
                        },
                    },
                    Statement::Expr {
                        value: Expression::Assert {
                            cond: Box::new(Expression::Eq {
                                of_type: None,
                                left: Box::new(Expression::Var {
                                    name: "h".to_owned(),
                                }),
                                right: Box::new(Expression::Var {
                                    name: "expected".to_owned(),
                                }),
                            }),
                            message: "bad secret".to_owned(),
                        },
                    },
                    Statement::Expr {
                        value: Expression::Var {
                            name: "h".to_owned(),
                        },
                    },
                ],
            },
        });
        ir
    }

    fn leaky_audit_ir() -> MoonIr {
        let mut ir = MoonIr::new_v3("0.36.1", "0.28.0", "0.14.0");
        ir.witnesses.push(Witness {
            name: "secret_key".to_owned(),
            arguments: Vec::new(),
            result_type: TypeDescriptor::Bytes { length: 32 },
        });
        ir.add_circuit(CircuitBody {
            name: "leak".to_owned(),
            internal_name: "_leak".to_owned(),
            internal_uniq: Some(1),
            exported: true,
            pure: false,
            proof: true,
            arguments: Vec::new(),
            result_type: TypeDescriptor::Bytes { length: 32 },
            body: Statement::Expr {
                value: Expression::Call {
                    function: "secret_key".to_owned(),
                    function_uniq: None,
                    arguments: Vec::new(),
                },
            },
        });
        ir
    }

    #[test]
    fn privacy_audit_passes_clean_contract_and_rejects_direct_leak() {
        let clean = clean_audit_ir();
        let report = assert_privacy_clean("clean-vault", &clean).expect("clean contract passes");
        assert_eq!(report.contract, "clean-vault");
        assert_eq!(report.findings.len(), 0);

        let leaky = leaky_audit_ir();
        let raw = audit_contract("leaky-vault", &leaky);
        assert!(raw
            .findings
            .iter()
            .any(|f| f.rule == AuditRule::DirectWitnessDisclosure));

        let err = assert_privacy_clean("leaky-vault", &leaky).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("MP001"), "expected MP001 in error: {msg}");
        assert!(
            msg.contains("leaky-vault"),
            "expected contract name in error: {msg}"
        );
    }

    #[test]
    fn zkir_check_report_display_and_serde_roundtrip() {
        let report = ZkirCheckReport {
            circuit: "deposit".to_owned(),
            instruction_count: 142,
            halo2_k: 12,
            verified_public_ops: 6,
            guarded_skipped_ops: 2,
            private_transcript_atoms: 4,
        };
        let rendered = report.to_string();
        assert!(rendered.contains("deposit"));
        assert!(rendered.contains("142 instrs"));
        assert!(rendered.contains("k=12"));

        let json = serde_json::to_string(&report).expect("serialize ZkirCheckReport");
        let back: ZkirCheckReport =
            serde_json::from_str(&json).expect("deserialize ZkirCheckReport");
        assert_eq!(back, report);
    }

    #[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
    #[tokio::test]
    async fn live_zkir_verifier_accepts_valid_call_and_rejects_tampered_output() {
        use std::sync::Arc;

        use moonproof_ledger::base_crypto::fab::AlignedValue;
        use moonproof_runtime::{IrExecutable, NoWitnesses};
        use moonproof_runtime_ir::ir::IntLit;
        use moonproof_runtime_ir::RuntimeValue;

        use crate::CircuitSimulator;

        let uint_ty = |max: u128| TypeDescriptor::Uint {
            maxval: IntLit::from_u128(max),
            alignment_bytes: None,
        };

        let mut ir = MoonIr::new_v3("0.36.1", "0.28.0", "0.14.0");
        ir.constructor.register_operations.push("add".to_owned());
        ir.add_circuit(CircuitBody {
            name: "add".to_owned(),
            internal_name: "_add".to_owned(),
            internal_uniq: Some(1),
            exported: true,
            pure: true,
            proof: true,
            arguments: vec![
                Argument {
                    name: "a".to_owned(),
                    arg_type: uint_ty(100),
                },
                Argument {
                    name: "b".to_owned(),
                    arg_type: uint_ty(100),
                },
            ],
            result_type: uint_ty(200),
            body: Statement::Expr {
                value: Expression::Binop {
                    op: "+".to_owned(),
                    bits: None,
                    of_type: Some(uint_ty(200)),
                    left: Box::new(Expression::Var {
                        name: "a".to_owned(),
                    }),
                    right: Box::new(Expression::Var {
                        name: "b".to_owned(),
                    }),
                },
            },
        });

        let verifier = ZkirVerifier::compile(&ir).expect("compile contract to ZKIR v3.2");
        assert_eq!(verifier.len(), 1);
        let (instrs, halo2_k) = verifier
            .circuit_stats("add")
            .expect("cached circuit stats for `add`");
        assert!(instrs > 0);
        assert!(halo2_k > 0);

        let exec = Arc::new(IrExecutable::new(Arc::new(ir), Arc::new(NoWitnesses)));
        let mut sim = CircuitSimulator::deploy(exec, RuntimeValue::Array(Vec::new()))
            .await
            .expect("deploy arithmetic contract");

        let res = sim
            .call(
                "add",
                RuntimeValue::Array(vec![RuntimeValue::Int(19), RuntimeValue::Int(23)]),
            )
            .await
            .expect("execute `add`");
        assert_eq!(res.result, RuntimeValue::Int(42));

        let report = verifier
            .verify_call("add", &res)
            .expect("live ZKIR v3.2 check must succeed");
        assert_eq!(report.circuit, "add");
        assert_eq!(report.instruction_count, instrs);
        assert_eq!(report.halo2_k, halo2_k);
        assert_eq!(report.verified_public_ops, 0);
        assert_eq!(report.guarded_skipped_ops, 0);
        assert_eq!(report.private_transcript_atoms, 0);

        let mut tampered = res.clone();
        tampered.output = AlignedValue::from(99u8);
        let err = verifier.verify_call("add", &tampered).unwrap_err();
        assert!(
            err.to_string().contains("ZKIR v3.2 check failed"),
            "expected ZKIR failure error, got: {err}"
        );

        let missing = verifier.verify_call("unknown", &res).unwrap_err();
        assert!(
            missing
                .to_string()
                .contains("no compiled ZKIR v3.2 circuit"),
            "expected missing-circuit error, got: {missing}"
        );
    }
}
