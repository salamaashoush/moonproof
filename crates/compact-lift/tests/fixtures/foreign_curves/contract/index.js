import * as __compactRuntime from '@midnight-ntwrk/compact-runtime';
__compactRuntime.checkRuntimeVersion('0.22.0');

const _descriptor_0 = new __compactRuntime.CompactTypeBytes(5);

const _descriptor_1 = __compactRuntime.CompactTypeCurve25519Point;

const _descriptor_2 = __compactRuntime.CompactTypeCurve25519Scalar;

class _Ed25519Signature_0 {
  alignment() {
    return _descriptor_1.alignment().concat(_descriptor_2.alignment());
  }
  fromValue(value_0) {
    return {
      r: _descriptor_1.fromValue(value_0),
      s: _descriptor_2.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_1.toValue(value_0.r).concat(_descriptor_2.toValue(value_0.s));
  }
}

const _descriptor_3 = new _Ed25519Signature_0();

const _descriptor_4 = __compactRuntime.CompactTypeBoolean;

const _descriptor_5 = __compactRuntime.CompactTypeSecp256k1Point;

const _descriptor_6 = new __compactRuntime.CompactTypeBytes(20);

const _descriptor_7 = new __compactRuntime.CompactTypeBytes(32);

const _descriptor_8 = __compactRuntime.CompactTypeSecp256k1Scalar;

class _Secp256k1EcdsaSignature_0 {
  alignment() {
    return _descriptor_8.alignment().concat(_descriptor_8.alignment());
  }
  fromValue(value_0) {
    return {
      r: _descriptor_8.fromValue(value_0),
      s: _descriptor_8.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_8.toValue(value_0.r).concat(_descriptor_8.toValue(value_0.s));
  }
}

const _descriptor_9 = new _Secp256k1EcdsaSignature_0();

const _descriptor_10 = __compactRuntime.CompactTypeSecp256r1Scalar;

class _Secp256r1EcdsaSignature_0 {
  alignment() {
    return _descriptor_10.alignment().concat(_descriptor_10.alignment());
  }
  fromValue(value_0) {
    return {
      r: _descriptor_10.fromValue(value_0),
      s: _descriptor_10.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_10.toValue(value_0.r).concat(_descriptor_10.toValue(value_0.s));
  }
}

const _descriptor_11 = new _Secp256r1EcdsaSignature_0();

const _descriptor_12 = __compactRuntime.CompactTypeSecp256r1Point;

class _ZswapCoinPublicKey_0 {
  alignment() {
    return _descriptor_7.alignment();
  }
  fromValue(value_0) {
    return {
      bytes: _descriptor_7.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_7.toValue(value_0.bytes);
  }
}

const _descriptor_13 = new _ZswapCoinPublicKey_0();

const _descriptor_14 = new __compactRuntime.CompactTypeBytes(64);

const _descriptor_15 = __compactRuntime.CompactTypeSecp256r1Base;

const _descriptor_16 = __compactRuntime.CompactTypeCurve25519Base;

class _tuple_0 {
  alignment() {
    return _descriptor_8.alignment().concat(_descriptor_15.alignment().concat(_descriptor_2.alignment().concat(_descriptor_16.alignment().concat(_descriptor_7.alignment()))));
  }
  fromValue(value_0) {
    return [
      _descriptor_8.fromValue(value_0),
      _descriptor_15.fromValue(value_0),
      _descriptor_2.fromValue(value_0),
      _descriptor_16.fromValue(value_0),
      _descriptor_7.fromValue(value_0)
    ]
  }
  toValue(value_0) {
    return _descriptor_8.toValue(value_0[0]).concat(_descriptor_15.toValue(value_0[1]).concat(_descriptor_2.toValue(value_0[2]).concat(_descriptor_16.toValue(value_0[3]).concat(_descriptor_7.toValue(value_0[4])))));
  }
}

const _descriptor_17 = new _tuple_0();

const _descriptor_18 = __compactRuntime.CompactTypeJubjubScalar;

const _descriptor_19 = __compactRuntime.CompactTypeJubjubPoint;

const _descriptor_20 = __compactRuntime.CompactTypeField;

const _descriptor_21 = new __compactRuntime.CompactTypeVector(3, _descriptor_20);

class _tuple_1 {
  alignment() {
    return _descriptor_7.alignment().concat(_descriptor_14.alignment());
  }
  fromValue(value_0) {
    return [
      _descriptor_7.fromValue(value_0),
      _descriptor_14.fromValue(value_0)
    ]
  }
  toValue(value_0) {
    return _descriptor_7.toValue(value_0[0]).concat(_descriptor_14.toValue(value_0[1]));
  }
}

const _descriptor_22 = new _tuple_1();

class _tuple_2 {
  alignment() {
    return _descriptor_1.alignment().concat(_descriptor_1.alignment().concat(_descriptor_16.alignment().concat(_descriptor_16.alignment())));
  }
  fromValue(value_0) {
    return [
      _descriptor_1.fromValue(value_0),
      _descriptor_1.fromValue(value_0),
      _descriptor_16.fromValue(value_0),
      _descriptor_16.fromValue(value_0)
    ]
  }
  toValue(value_0) {
    return _descriptor_1.toValue(value_0[0]).concat(_descriptor_1.toValue(value_0[1]).concat(_descriptor_16.toValue(value_0[2]).concat(_descriptor_16.toValue(value_0[3]))));
  }
}

const _descriptor_23 = new _tuple_2();

class _tuple_3 {
  alignment() {
    return _descriptor_12.alignment().concat(_descriptor_12.alignment().concat(_descriptor_15.alignment().concat(_descriptor_15.alignment())));
  }
  fromValue(value_0) {
    return [
      _descriptor_12.fromValue(value_0),
      _descriptor_12.fromValue(value_0),
      _descriptor_15.fromValue(value_0),
      _descriptor_15.fromValue(value_0)
    ]
  }
  toValue(value_0) {
    return _descriptor_12.toValue(value_0[0]).concat(_descriptor_12.toValue(value_0[1]).concat(_descriptor_15.toValue(value_0[2]).concat(_descriptor_15.toValue(value_0[3]))));
  }
}

const _descriptor_24 = new _tuple_3();

const _descriptor_25 = __compactRuntime.CompactTypeSecp256k1Base;

class _tuple_4 {
  alignment() {
    return _descriptor_5.alignment().concat(_descriptor_5.alignment().concat(_descriptor_25.alignment().concat(_descriptor_25.alignment())));
  }
  fromValue(value_0) {
    return [
      _descriptor_5.fromValue(value_0),
      _descriptor_5.fromValue(value_0),
      _descriptor_25.fromValue(value_0),
      _descriptor_25.fromValue(value_0)
    ]
  }
  toValue(value_0) {
    return _descriptor_5.toValue(value_0[0]).concat(_descriptor_5.toValue(value_0[1]).concat(_descriptor_25.toValue(value_0[2]).concat(_descriptor_25.toValue(value_0[3]))));
  }
}

const _descriptor_26 = new _tuple_4();

class _tuple_5 {
  alignment() {
    return _descriptor_16.alignment().concat(_descriptor_16.alignment().concat(_descriptor_16.alignment().concat(_descriptor_16.alignment().concat(_descriptor_16.alignment()))));
  }
  fromValue(value_0) {
    return [
      _descriptor_16.fromValue(value_0),
      _descriptor_16.fromValue(value_0),
      _descriptor_16.fromValue(value_0),
      _descriptor_16.fromValue(value_0),
      _descriptor_16.fromValue(value_0)
    ]
  }
  toValue(value_0) {
    return _descriptor_16.toValue(value_0[0]).concat(_descriptor_16.toValue(value_0[1]).concat(_descriptor_16.toValue(value_0[2]).concat(_descriptor_16.toValue(value_0[3]).concat(_descriptor_16.toValue(value_0[4])))));
  }
}

const _descriptor_27 = new _tuple_5();

class _tuple_6 {
  alignment() {
    return _descriptor_2.alignment().concat(_descriptor_2.alignment().concat(_descriptor_2.alignment().concat(_descriptor_2.alignment().concat(_descriptor_2.alignment()))));
  }
  fromValue(value_0) {
    return [
      _descriptor_2.fromValue(value_0),
      _descriptor_2.fromValue(value_0),
      _descriptor_2.fromValue(value_0),
      _descriptor_2.fromValue(value_0),
      _descriptor_2.fromValue(value_0)
    ]
  }
  toValue(value_0) {
    return _descriptor_2.toValue(value_0[0]).concat(_descriptor_2.toValue(value_0[1]).concat(_descriptor_2.toValue(value_0[2]).concat(_descriptor_2.toValue(value_0[3]).concat(_descriptor_2.toValue(value_0[4])))));
  }
}

const _descriptor_28 = new _tuple_6();

class _tuple_7 {
  alignment() {
    return _descriptor_15.alignment().concat(_descriptor_15.alignment().concat(_descriptor_15.alignment().concat(_descriptor_15.alignment().concat(_descriptor_15.alignment()))));
  }
  fromValue(value_0) {
    return [
      _descriptor_15.fromValue(value_0),
      _descriptor_15.fromValue(value_0),
      _descriptor_15.fromValue(value_0),
      _descriptor_15.fromValue(value_0),
      _descriptor_15.fromValue(value_0)
    ]
  }
  toValue(value_0) {
    return _descriptor_15.toValue(value_0[0]).concat(_descriptor_15.toValue(value_0[1]).concat(_descriptor_15.toValue(value_0[2]).concat(_descriptor_15.toValue(value_0[3]).concat(_descriptor_15.toValue(value_0[4])))));
  }
}

const _descriptor_29 = new _tuple_7();

class _tuple_8 {
  alignment() {
    return _descriptor_10.alignment().concat(_descriptor_10.alignment().concat(_descriptor_10.alignment().concat(_descriptor_10.alignment().concat(_descriptor_10.alignment()))));
  }
  fromValue(value_0) {
    return [
      _descriptor_10.fromValue(value_0),
      _descriptor_10.fromValue(value_0),
      _descriptor_10.fromValue(value_0),
      _descriptor_10.fromValue(value_0),
      _descriptor_10.fromValue(value_0)
    ]
  }
  toValue(value_0) {
    return _descriptor_10.toValue(value_0[0]).concat(_descriptor_10.toValue(value_0[1]).concat(_descriptor_10.toValue(value_0[2]).concat(_descriptor_10.toValue(value_0[3]).concat(_descriptor_10.toValue(value_0[4])))));
  }
}

const _descriptor_30 = new _tuple_8();

class _tuple_9 {
  alignment() {
    return _descriptor_25.alignment().concat(_descriptor_25.alignment().concat(_descriptor_25.alignment().concat(_descriptor_25.alignment().concat(_descriptor_25.alignment()))));
  }
  fromValue(value_0) {
    return [
      _descriptor_25.fromValue(value_0),
      _descriptor_25.fromValue(value_0),
      _descriptor_25.fromValue(value_0),
      _descriptor_25.fromValue(value_0),
      _descriptor_25.fromValue(value_0)
    ]
  }
  toValue(value_0) {
    return _descriptor_25.toValue(value_0[0]).concat(_descriptor_25.toValue(value_0[1]).concat(_descriptor_25.toValue(value_0[2]).concat(_descriptor_25.toValue(value_0[3]).concat(_descriptor_25.toValue(value_0[4])))));
  }
}

const _descriptor_31 = new _tuple_9();

class _tuple_10 {
  alignment() {
    return _descriptor_8.alignment().concat(_descriptor_8.alignment().concat(_descriptor_8.alignment().concat(_descriptor_8.alignment().concat(_descriptor_8.alignment()))));
  }
  fromValue(value_0) {
    return [
      _descriptor_8.fromValue(value_0),
      _descriptor_8.fromValue(value_0),
      _descriptor_8.fromValue(value_0),
      _descriptor_8.fromValue(value_0),
      _descriptor_8.fromValue(value_0)
    ]
  }
  toValue(value_0) {
    return _descriptor_8.toValue(value_0[0]).concat(_descriptor_8.toValue(value_0[1]).concat(_descriptor_8.toValue(value_0[2]).concat(_descriptor_8.toValue(value_0[3]).concat(_descriptor_8.toValue(value_0[4])))));
  }
}

const _descriptor_32 = new _tuple_10();

class _tuple_11 {
  alignment() {
    return _descriptor_7.alignment().concat(_descriptor_7.alignment().concat(_descriptor_0.alignment()));
  }
  fromValue(value_0) {
    return [
      _descriptor_7.fromValue(value_0),
      _descriptor_7.fromValue(value_0),
      _descriptor_0.fromValue(value_0)
    ]
  }
  toValue(value_0) {
    return _descriptor_7.toValue(value_0[0]).concat(_descriptor_7.toValue(value_0[1]).concat(_descriptor_0.toValue(value_0[2])));
  }
}

const _descriptor_33 = new _tuple_11();

const _descriptor_34 = new __compactRuntime.CompactTypeUnsignedInteger(255n, 1);

const _descriptor_35 = new __compactRuntime.CompactTypeVector(32, _descriptor_34);

class _tuple_12 {
  alignment() {
    return _descriptor_35.alignment().concat(_descriptor_35.alignment());
  }
  fromValue(value_0) {
    return [
      _descriptor_35.fromValue(value_0),
      _descriptor_35.fromValue(value_0)
    ]
  }
  toValue(value_0) {
    return _descriptor_35.toValue(value_0[0]).concat(_descriptor_35.toValue(value_0[1]));
  }
}

const _descriptor_36 = new _tuple_12();

const _descriptor_37 = new __compactRuntime.CompactTypeUnsignedInteger(18446744073709551615n, 8);

class _Either_0 {
  alignment() {
    return _descriptor_4.alignment().concat(_descriptor_7.alignment().concat(_descriptor_7.alignment()));
  }
  fromValue(value_0) {
    return {
      is_left: _descriptor_4.fromValue(value_0),
      left: _descriptor_7.fromValue(value_0),
      right: _descriptor_7.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_4.toValue(value_0.is_left).concat(_descriptor_7.toValue(value_0.left).concat(_descriptor_7.toValue(value_0.right)));
  }
}

const _descriptor_38 = new _Either_0();

const _descriptor_39 = new __compactRuntime.CompactTypeUnsignedInteger(340282366920938463463374607431768211455n, 16);

class _ContractAddress_0 {
  alignment() {
    return _descriptor_7.alignment();
  }
  fromValue(value_0) {
    return {
      bytes: _descriptor_7.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_7.toValue(value_0.bytes);
  }
}

const _descriptor_40 = new _ContractAddress_0();

class _UserAddress_0 {
  alignment() {
    return _descriptor_7.alignment();
  }
  fromValue(value_0) {
    return {
      bytes: _descriptor_7.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_7.toValue(value_0.bytes);
  }
}

const _descriptor_41 = new _UserAddress_0();

class _Either_1 {
  alignment() {
    return _descriptor_4.alignment().concat(_descriptor_40.alignment().concat(_descriptor_41.alignment()));
  }
  fromValue(value_0) {
    return {
      is_left: _descriptor_4.fromValue(value_0),
      left: _descriptor_40.fromValue(value_0),
      right: _descriptor_41.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_4.toValue(value_0.is_left).concat(_descriptor_40.toValue(value_0.left).concat(_descriptor_41.toValue(value_0.right)));
  }
}

const _descriptor_42 = new _Either_1();

class _Maybe_0 {
  alignment() {
    return _descriptor_4.alignment().concat(_descriptor_42.alignment());
  }
  fromValue(value_0) {
    return {
      is_some: _descriptor_4.fromValue(value_0),
      value: _descriptor_42.fromValue(value_0)
    }
  }
  toValue(value_0) {
    return _descriptor_4.toValue(value_0.is_some).concat(_descriptor_42.toValue(value_0.value));
  }
}

const _descriptor_43 = new _Maybe_0();

const _descriptor_44 = new __compactRuntime.CompactTypeUnsignedInteger(4294967295n, 4);

export class Contract {
  witnesses;
  constructor(...args_0) {
    if (args_0.length !== 1) {
      throw new __compactRuntime.CompactError(`Contract constructor: expected 1 argument, received ${args_0.length}`);
    }
    const witnesses_0 = args_0[0];
    if (typeof(witnesses_0) !== 'object') {
      throw new __compactRuntime.CompactError('first (witnesses) argument to Contract constructor is not an object');
    }
    this.witnesses = witnesses_0;
    this.circuits = {
      async k1BaseOps(context, ...args_1) {
        return { result: pureCircuits.k1BaseOps(...args_1), context };
      },
      async k1ScalarOps(context, ...args_1) {
        return { result: pureCircuits.k1ScalarOps(...args_1), context };
      },
      async r1BaseOps(context, ...args_1) {
        return { result: pureCircuits.r1BaseOps(...args_1), context };
      },
      async r1ScalarOps(context, ...args_1) {
        return { result: pureCircuits.r1ScalarOps(...args_1), context };
      },
      async c25519BaseOps(context, ...args_1) {
        return { result: pureCircuits.c25519BaseOps(...args_1), context };
      },
      async c25519ScalarOps(context, ...args_1) {
        return { result: pureCircuits.c25519ScalarOps(...args_1), context };
      },
      async k1Points(context, ...args_1) {
        return { result: pureCircuits.k1Points(...args_1), context };
      },
      async k1Identity(context, ...args_1) {
        return { result: pureCircuits.k1Identity(...args_1), context };
      },
      async r1Points(context, ...args_1) {
        return { result: pureCircuits.r1Points(...args_1), context };
      },
      async r1Identity(context, ...args_1) {
        return { result: pureCircuits.r1Identity(...args_1), context };
      },
      async c25519Points(context, ...args_1) {
        return { result: pureCircuits.c25519Points(...args_1), context };
      },
      async c25519Identity(context, ...args_1) {
        return { result: pureCircuits.c25519Identity(...args_1), context };
      },
      async jubjubNeg(context, ...args_1) {
        return { result: pureCircuits.jubjubNeg(...args_1), context };
      },
      async hashes(context, ...args_1) {
        return { result: pureCircuits.hashes(...args_1), context };
      },
      myKey: async (...args_1) => {
        if (args_1.length !== 1) {
          throw new __compactRuntime.CompactError(`myKey: expected 1 argument (as invoked from Typescript), received ${args_1.length}`);
        }
        const contextOrig_0 = args_1[0];
        if (!(typeof(contextOrig_0) === 'object' && contextOrig_0.callContext.currentQueryContext != undefined)) {
          __compactRuntime.typeError('myKey',
                                     'argument 1 (as invoked from Typescript)',
                                     'extracted_foreign_curves.compact line 73 char 1',
                                     'CircuitContext',
                                     contextOrig_0)
        }
        const context = __compactRuntime.copyCircuitContext(contextOrig_0);
        const partialProofData = {
          input: { value: [], alignment: [] },
          output: undefined,
          publicTranscript: [],
          privateTranscriptOutputs: []
        };
        const result_0 = await this._myKey_0(context, partialProofData);
        partialProofData.output = { value: _descriptor_13.toValue(result_0), alignment: _descriptor_13.alignment() };
        __compactRuntime.finalizeCallProofData(context, partialProofData);
        return { result: result_0, context: context, gasCost: context.callContext.currentGasCost };
      },
      async casts(context, ...args_1) {
        return { result: pureCircuits.casts(...args_1), context };
      },
      async verifyK1(context, ...args_1) {
        return { result: pureCircuits.verifyK1(...args_1), context };
      },
      async verifyR1(context, ...args_1) {
        return { result: pureCircuits.verifyR1(...args_1), context };
      },
      async verifyEd(context, ...args_1) {
        return { result: pureCircuits.verifyEd(...args_1), context };
      },
      async ethAddress(context, ...args_1) {
        return { result: pureCircuits.ethAddress(...args_1), context };
      }
    };
    this.impureCircuits = { myKey: this.circuits.myKey };
    this.provableCircuits = {};
  }
  async initialState(...args_0) {
    if (args_0.length !== 1) {
      throw new __compactRuntime.CompactError(`Contract state constructor: expected 1 argument (as invoked from Typescript), received ${args_0.length}`);
    }
    const constructorContext_0 = args_0[0];
    if (typeof(constructorContext_0) !== 'object') {
      throw new __compactRuntime.CompactError(`Contract state constructor: expected 'constructorContext' in argument 1 (as invoked from Typescript) to be an object`);
    }
    if (!('initialZswapLocalState' in constructorContext_0)) {
      throw new __compactRuntime.CompactError(`Contract state constructor: expected 'initialZswapLocalState' in argument 1 (as invoked from Typescript)`);
    }
    if (typeof(constructorContext_0.initialZswapLocalState) !== 'object') {
      throw new __compactRuntime.CompactError(`Contract state constructor: expected 'initialZswapLocalState' in argument 1 (as invoked from Typescript) to be an object`);
    }
    const state_0 = new __compactRuntime.ContractState();
    let stateValue_0 = __compactRuntime.StateValue.newArray();
    state_0.data = new __compactRuntime.ChargedState(stateValue_0);
    const context = __compactRuntime.createCircuitContext({circuitId: 'constructor', contractAddress: __compactRuntime.dummyContractAddress(), coinPublicKeyOrZswapState: constructorContext_0.initialZswapLocalState.coinPublicKey, contractState: state_0.data, privateState: constructorContext_0.initialPrivateState});
    const partialProofData = {
      input: { value: [], alignment: [] },
      output: undefined,
      publicTranscript: [],
      privateTranscriptOutputs: []
    };
    state_0.data = new __compactRuntime.ChargedState(context.callContext.currentQueryContext.state.state);
    return {
      currentContractState: state_0,
      currentPrivateState: context.callContext.currentPrivateState,
      currentZswapLocalState: context.callContext.currentZswapLocalState
    }
  }
  _reverseBytes32_0(b_0) {
    const v_0 = Array.from(b_0, BigInt);
    return Uint8Array.from([v_0[31],
                            v_0[30],
                            v_0[29],
                            v_0[28],
                            v_0[27],
                            v_0[26],
                            v_0[25],
                            v_0[24],
                            v_0[23],
                            v_0[22],
                            v_0[21],
                            v_0[20],
                            v_0[19],
                            v_0[18],
                            v_0[17],
                            v_0[16],
                            v_0[15],
                            v_0[14],
                            v_0[13],
                            v_0[12],
                            v_0[11],
                            v_0[10],
                            v_0[9],
                            v_0[8],
                            v_0[7],
                            v_0[6],
                            v_0[5],
                            v_0[4],
                            v_0[3],
                            v_0[2],
                            v_0[1],
                            v_0[0]],
                           Number);
  }
  _secp256k1EcdsaVerify_0(msgHash_0, sig_0, pk_0) {
    __compactRuntime.assert(!this._equal_0(pk_0,
                                           ({x: 0n, y: 0n, identity: true})),
                            'Secp256k1Point identity is not a permitted secp256k1EcdsaVerify verification key');
    const z_0 = __compactRuntime.convertBytesToField(115792089237316195423570985008687907852837564279074904382605163141518161494336n,
                                                     32,
                                                     this._reverseBytes32_0(msgHash_0),
                                                     'Secp256k1Scalar',
                                                     '<standard library>');
    const __compact_pattern_tmp3_0 = sig_0;
    const r_0 = __compact_pattern_tmp3_0.r;
    const s_0 = __compact_pattern_tmp3_0.s;
    const w_0 = this._inv_1(s_0);
    const u1_0 = __compactRuntime.secp256k1ScalarMul(z_0, w_0);
    const u2_0 = __compactRuntime.secp256k1ScalarMul(r_0, w_0);
    const point_0 = this._ecAdd_0(this._ecMulGenerator_1(u1_0),
                                  this._ecMul_0(pk_0, u2_0));
    return __compactRuntime.convertBytesToField(115792089237316195423570985008687907852837564279074904382605163141518161494336n,
                                                32,
                                                __compactRuntime.convertBigintToBytes(32,
                                                                                      this._secp256k1PointX_0(point_0),
                                                                                      '<standard library>'),
                                                'Secp256k1Scalar',
                                                '<standard library>')
           ===
           r_0;
  }
  _secp256k1BaseBigEndian_0(b_0) {
    const vec_0 = Array.from(__compactRuntime.convertBigintToBytes(32,
                                                                   b_0,
                                                                   '<standard library>'),
                             BigInt);
    return [vec_0[31],
            vec_0[30],
            vec_0[29],
            vec_0[28],
            vec_0[27],
            vec_0[26],
            vec_0[25],
            vec_0[24],
            vec_0[23],
            vec_0[22],
            vec_0[21],
            vec_0[20],
            vec_0[19],
            vec_0[18],
            vec_0[17],
            vec_0[16],
            vec_0[15],
            vec_0[14],
            vec_0[13],
            vec_0[12],
            vec_0[11],
            vec_0[10],
            vec_0[9],
            vec_0[8],
            vec_0[7],
            vec_0[6],
            vec_0[5],
            vec_0[4],
            vec_0[3],
            vec_0[2],
            vec_0[1],
            vec_0[0]];
  }
  _secp256k1EthereumAddress_0(pk_0) {
    __compactRuntime.assert(!this._equal_1(pk_0,
                                           ({x: 0n, y: 0n, identity: true})),
                            'Secp256k1Point identity is not a permitted input to secp256k1EthereumAddress');
    const hash_0 = this._keccak256_1([this._secp256k1BaseBigEndian_0(this._secp256k1PointX_0(pk_0)),
                                      this._secp256k1BaseBigEndian_0(this._secp256k1PointY_0(pk_0))]);
    return ((e, i) => e.slice(i, i+20))(hash_0, Number(12n));
  }
  _secp256r1EcdsaVerify_0(msgHash_0, sig_0, pk_0) {
    __compactRuntime.assert(!this._equal_2(pk_0,
                                           ({x: 0n, y: 0n, identity: true})),
                            'Secp256r1Point identity is not a permitted secp256r1EcdsaVerify verification key');
    const z_0 = __compactRuntime.convertBytesToField(115792089210356248762697446949407573529996955224135760342422259061068512044368n,
                                                     32,
                                                     this._reverseBytes32_0(msgHash_0),
                                                     'Secp256r1Scalar',
                                                     '<standard library>');
    const __compact_pattern_tmp2_0 = sig_0;
    const r_0 = __compact_pattern_tmp2_0.r;
    const s_0 = __compact_pattern_tmp2_0.s;
    const w_0 = this._inv_3(s_0);
    const u1_0 = __compactRuntime.secp256r1ScalarMul(z_0, w_0);
    const u2_0 = __compactRuntime.secp256r1ScalarMul(r_0, w_0);
    const point_0 = this._ecAdd_1(this._ecMulGenerator_2(u1_0),
                                  this._ecMul_1(pk_0, u2_0));
    return __compactRuntime.convertBytesToField(115792089210356248762697446949407573529996955224135760342422259061068512044368n,
                                                32,
                                                __compactRuntime.convertBigintToBytes(32,
                                                                                      this._secp256r1PointX_0(point_0),
                                                                                      '<standard library>'),
                                                'Secp256r1Scalar',
                                                '<standard library>')
           ===
           r_0;
  }
  _curve25519BaseIsOdd_0(x_0) {
    const b_0 = Array.from(__compactRuntime.convertBigintToBytes(32,
                                                                 x_0,
                                                                 '<standard library>'),
                           BigInt)[0];
    const b6_0 = b_0 >= 128n ?
                 (__compactRuntime.assert(b_0 >= 128n,
                                          'result of subtraction would be negative'),
                  b_0 - 128n)
                 :
                 b_0;
    const b5_0 = b6_0 >= 64n ?
                 (__compactRuntime.assert(b6_0 >= 64n,
                                          'result of subtraction would be negative'),
                  b6_0 - 64n)
                 :
                 b6_0;
    const b4_0 = b5_0 >= 32n ?
                 (__compactRuntime.assert(b5_0 >= 32n,
                                          'result of subtraction would be negative'),
                  b5_0 - 32n)
                 :
                 b5_0;
    const b3_0 = b4_0 >= 16n ?
                 (__compactRuntime.assert(b4_0 >= 16n,
                                          'result of subtraction would be negative'),
                  b4_0 - 16n)
                 :
                 b4_0;
    const b2_0 = b3_0 >= 8n ?
                 (__compactRuntime.assert(b3_0 >= 8n,
                                          'result of subtraction would be negative'),
                  b3_0 - 8n)
                 :
                 b3_0;
    const b1_0 = b2_0 >= 4n ?
                 (__compactRuntime.assert(b2_0 >= 4n,
                                          'result of subtraction would be negative'),
                  b2_0 - 4n)
                 :
                 b2_0;
    return (b1_0 >= 2n ?
            (__compactRuntime.assert(b1_0 >= 2n,
                                     'result of subtraction would be negative'),
             b1_0 - 2n)
            :
            b1_0)
           ===
           1n;
  }
  _ed25519Encode_0(p_0) {
    const y_0 = Array.from(__compactRuntime.convertBigintToBytes(32,
                                                                 this._curve25519PointY_0(p_0),
                                                                 '<standard library>'),
                           BigInt);
    const sign_0 = this._curve25519BaseIsOdd_0(this._curve25519PointX_0(p_0)) ?
                   128n :
                   0n;
    return Uint8Array.from([y_0[0],
                            y_0[1],
                            y_0[2],
                            y_0[3],
                            y_0[4],
                            y_0[5],
                            y_0[6],
                            y_0[7],
                            y_0[8],
                            y_0[9],
                            y_0[10],
                            y_0[11],
                            y_0[12],
                            y_0[13],
                            y_0[14],
                            y_0[15],
                            y_0[16],
                            y_0[17],
                            y_0[18],
                            y_0[19],
                            y_0[20],
                            y_0[21],
                            y_0[22],
                            y_0[23],
                            y_0[24],
                            y_0[25],
                            y_0[26],
                            y_0[27],
                            y_0[28],
                            y_0[29],
                            y_0[30],
                            ((t1) => {
                              if (t1 > 255n) {
                                throw new __compactRuntime.CompactError('<standard library>: cast from Field or Uint value to smaller Uint value failed: ' + t1 + ' is greater than 255');
                              }
                              return t1;
                            })(y_0[31] + sign_0)],
                           Number);
  }
  _ed25519Verify_0(msg_0, sig_0, pk_0) {
    __compactRuntime.assert(!this._equal_3(__compactRuntime.convertBigintToBytes(32,
                                                                                 this._curve25519PointX_0(pk_0),
                                                                                 '<standard library>'),
                                           new Uint8Array([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])),
                            'Curve25519Point identity is not a permitted ed25519Verify verification key');
    const __compact_pattern_tmp1_0 = sig_0;
    const r_0 = __compact_pattern_tmp1_0.r;
    const s_0 = __compact_pattern_tmp1_0.s;
    const k_0 = __compactRuntime.convertBytesToField(7237005577332262213973186563042994240857116359379907606001950938285454250988n,
                                                     64,
                                                     this._sha512_1([this._ed25519Encode_0(r_0),
                                                                     this._ed25519Encode_0(pk_0),
                                                                     msg_0]),
                                                     'Curve25519Scalar',
                                                     '<standard library>');
    return this._equal_4(this._ecMulGenerator_3(s_0),
                         this._ecAdd_2(r_0, this._ecMul_2(pk_0, k_0)));
  }
  _keccak256_0(value_0) {
    const result_0 = __compactRuntime.keccak256(_descriptor_21, value_0);
    return result_0;
  }
  _keccak256_1(value_0) {
    const result_0 = __compactRuntime.keccak256(_descriptor_36, value_0);
    return result_0;
  }
  _sha512_0(value_0) {
    const result_0 = __compactRuntime.sha512(_descriptor_0, value_0);
    return result_0;
  }
  _sha512_1(value_0) {
    const result_0 = __compactRuntime.sha512(_descriptor_33, value_0);
    return result_0;
  }
  _neg_0(s_0) {
    const result_0 = __compactRuntime.secp256k1BaseNeg(s_0);
    return result_0;
  }
  _inv_0(s_0) {
    const result_0 = __compactRuntime.secp256k1BaseInv(s_0);
    return result_0;
  }
  _neg_1(s_0) {
    const result_0 = __compactRuntime.secp256k1ScalarNeg(s_0);
    return result_0;
  }
  _inv_1(s_0) {
    const result_0 = __compactRuntime.secp256k1ScalarInv(s_0);
    return result_0;
  }
  _neg_2(s_0) {
    const result_0 = __compactRuntime.secp256r1BaseNeg(s_0);
    return result_0;
  }
  _inv_2(s_0) {
    const result_0 = __compactRuntime.secp256r1BaseInv(s_0);
    return result_0;
  }
  _neg_3(s_0) {
    const result_0 = __compactRuntime.secp256r1ScalarNeg(s_0);
    return result_0;
  }
  _inv_3(s_0) {
    const result_0 = __compactRuntime.secp256r1ScalarInv(s_0);
    return result_0;
  }
  _neg_4(s_0) {
    const result_0 = __compactRuntime.curve25519BaseNeg(s_0);
    return result_0;
  }
  _inv_4(s_0) {
    const result_0 = __compactRuntime.curve25519BaseInv(s_0);
    return result_0;
  }
  _neg_5(s_0) {
    const result_0 = __compactRuntime.curve25519ScalarNeg(s_0);
    return result_0;
  }
  _inv_5(s_0) {
    const result_0 = __compactRuntime.curve25519ScalarInv(s_0);
    return result_0;
  }
  _ecNeg_0(a_0) {
    const result_0 = __compactRuntime.ecNeg(a_0);
    return result_0;
  }
  _ecMulGenerator_0(b_0) {
    const result_0 = __compactRuntime.ecMulGenerator(b_0);
    return result_0;
  }
  _secp256k1PointX_0(pt_0) {
    const result_0 = __compactRuntime.secp256k1PointX(pt_0);
    return result_0;
  }
  _secp256k1PointY_0(pt_0) {
    const result_0 = __compactRuntime.secp256k1PointY(pt_0);
    return result_0;
  }
  _ecAdd_0(a_0, b_0) {
    const result_0 = __compactRuntime.secp256k1Add(a_0, b_0);
    return result_0;
  }
  _ecMul_0(a_0, b_0) {
    const result_0 = __compactRuntime.secp256k1Mul(a_0, b_0);
    return result_0;
  }
  _ecMulGenerator_1(b_0) {
    const result_0 = __compactRuntime.secp256k1MulGenerator(b_0);
    return result_0;
  }
  _secp256r1PointX_0(pt_0) {
    const result_0 = __compactRuntime.secp256r1PointX(pt_0);
    return result_0;
  }
  _secp256r1PointY_0(pt_0) {
    const result_0 = __compactRuntime.secp256r1PointY(pt_0);
    return result_0;
  }
  _ecAdd_1(a_0, b_0) {
    const result_0 = __compactRuntime.secp256r1Add(a_0, b_0);
    return result_0;
  }
  _ecMul_1(a_0, b_0) {
    const result_0 = __compactRuntime.secp256r1Mul(a_0, b_0);
    return result_0;
  }
  _ecMulGenerator_2(b_0) {
    const result_0 = __compactRuntime.secp256r1MulGenerator(b_0);
    return result_0;
  }
  _curve25519PointX_0(pt_0) {
    const result_0 = __compactRuntime.curve25519PointX(pt_0);
    return result_0;
  }
  _curve25519PointY_0(pt_0) {
    const result_0 = __compactRuntime.curve25519PointY(pt_0);
    return result_0;
  }
  _ecAdd_2(a_0, b_0) {
    const result_0 = __compactRuntime.curve25519Add(a_0, b_0);
    return result_0;
  }
  _ecMul_2(a_0, b_0) {
    const result_0 = __compactRuntime.curve25519Mul(a_0, b_0);
    return result_0;
  }
  _ecMulGenerator_3(b_0) {
    const result_0 = __compactRuntime.curve25519MulGenerator(b_0);
    return result_0;
  }
  _ownPublicKey_0(context, partialProofData) {
    const result_0 = __compactRuntime.ownPublicKey(context);
    partialProofData.privateTranscriptOutputs.push({
      value: _descriptor_13.toValue(result_0),
      alignment: _descriptor_13.alignment()
    });
    return result_0;
  }
  _k1BaseOps_0(a_0, b_0) {
    return [__compactRuntime.secp256k1BaseAdd(a_0, b_0),
            __compactRuntime.secp256k1BaseSub(a_0, b_0),
            __compactRuntime.secp256k1BaseMul(a_0, b_0),
            this._neg_0(a_0),
            this._inv_0(b_0)];
  }
  _k1ScalarOps_0(a_0, b_0) {
    return [__compactRuntime.secp256k1ScalarAdd(a_0, b_0),
            __compactRuntime.secp256k1ScalarSub(a_0, b_0),
            __compactRuntime.secp256k1ScalarMul(a_0, b_0),
            this._neg_1(a_0),
            this._inv_1(b_0)];
  }
  _r1BaseOps_0(a_0, b_0) {
    return [__compactRuntime.secp256r1BaseAdd(a_0, b_0),
            __compactRuntime.secp256r1BaseSub(a_0, b_0),
            __compactRuntime.secp256r1BaseMul(a_0, b_0),
            this._neg_2(a_0),
            this._inv_2(b_0)];
  }
  _r1ScalarOps_0(a_0, b_0) {
    return [__compactRuntime.secp256r1ScalarAdd(a_0, b_0),
            __compactRuntime.secp256r1ScalarSub(a_0, b_0),
            __compactRuntime.secp256r1ScalarMul(a_0, b_0),
            this._neg_3(a_0),
            this._inv_3(b_0)];
  }
  _c25519BaseOps_0(a_0, b_0) {
    return [__compactRuntime.curve25519BaseAdd(a_0, b_0),
            __compactRuntime.curve25519BaseSub(a_0, b_0),
            __compactRuntime.curve25519BaseMul(a_0, b_0),
            this._neg_4(a_0),
            this._inv_4(b_0)];
  }
  _c25519ScalarOps_0(a_0, b_0) {
    return [__compactRuntime.curve25519ScalarAdd(a_0, b_0),
            __compactRuntime.curve25519ScalarSub(a_0, b_0),
            __compactRuntime.curve25519ScalarMul(a_0, b_0),
            this._neg_5(a_0),
            this._inv_5(b_0)];
  }
  _k1Points_0(s_0, t_0) {
    const p_0 = this._ecMulGenerator_1(s_0);
    const q_0 = this._ecMul_0(p_0, t_0);
    const r_0 = this._ecAdd_0(p_0, q_0);
    return [q_0, r_0, this._secp256k1PointX_0(r_0), this._secp256k1PointY_0(r_0)];
  }
  _k1Identity_0(s_0) {
    return this._ecAdd_0(this._ecMulGenerator_1(s_0),
                         this._ecMulGenerator_1(this._neg_1(s_0)));
  }
  _r1Points_0(s_0, t_0) {
    const p_0 = this._ecMulGenerator_2(s_0);
    const q_0 = this._ecMul_1(p_0, t_0);
    const r_0 = this._ecAdd_1(p_0, q_0);
    return [q_0, r_0, this._secp256r1PointX_0(r_0), this._secp256r1PointY_0(r_0)];
  }
  _r1Identity_0(s_0) {
    return this._ecAdd_1(this._ecMulGenerator_2(s_0),
                         this._ecMulGenerator_2(this._neg_3(s_0)));
  }
  _c25519Points_0(s_0, t_0) {
    const p_0 = this._ecMulGenerator_3(s_0);
    const q_0 = this._ecMul_2(p_0, t_0);
    const r_0 = this._ecAdd_2(p_0, q_0);
    return [q_0,
            r_0,
            this._curve25519PointX_0(r_0),
            this._curve25519PointY_0(r_0)];
  }
  _c25519Identity_0(s_0) {
    return this._ecAdd_2(this._ecMulGenerator_3(s_0),
                         this._ecMulGenerator_3(this._neg_5(s_0)));
  }
  _jubjubNeg_0(s_0) { return this._ecNeg_0(this._ecMulGenerator_0(s_0)); }
  _hashes_0(v_0, b_0) { return [this._keccak256_0(v_0), this._sha512_0(b_0)]; }
  async _myKey_0(context, partialProofData) {
    return this._ownPublicKey_0(context, partialProofData);
  }
  _casts_0(b_0, w_0, x_0) {
    return [__compactRuntime.convertBytesToField(115792089237316195423570985008687907852837564279074904382605163141518161494336n,
                                                 32,
                                                 b_0,
                                                 'Secp256k1Scalar',
                                                 'extracted_foreign_curves.compact line 78 char 20'),
            __compactRuntime.convertBytesToField(115792089210356248762697446949407573530086143415290314195533631308867097853950n,
                                                 32,
                                                 b_0,
                                                 'Secp256r1Base',
                                                 'extracted_foreign_curves.compact line 78 char 42'),
            __compactRuntime.convertBytesToField(7237005577332262213973186563042994240857116359379907606001950938285454250988n,
                                                 64,
                                                 w_0,
                                                 'Curve25519Scalar',
                                                 'extracted_foreign_curves.compact line 78 char 62'),
            __compactRuntime.convertBytesToField(57896044618658097711785492504343953926634992332820282019728792003956564819948n,
                                                 32,
                                                 b_0,
                                                 'Curve25519Base',
                                                 'extracted_foreign_curves.compact line 78 char 85'),
            __compactRuntime.convertBigintToBytes(32,
                                                  x_0,
                                                  'extracted_foreign_curves.compact line 78 char 106')];
  }
  _verifyK1_0(h_0, sig_0, pk_0) {
    return this._secp256k1EcdsaVerify_0(h_0, sig_0, pk_0);
  }
  _verifyR1_0(h_0, sig_0, pk_0) {
    return this._secp256r1EcdsaVerify_0(h_0, sig_0, pk_0);
  }
  _verifyEd_0(msg_0, sig_0, pk_0) {
    return this._ed25519Verify_0(msg_0, sig_0, pk_0);
  }
  _ethAddress_0(pk_0) { return this._secp256k1EthereumAddress_0(pk_0); }
  _equal_0(x0, y0) {
    if (x0.identity) { return y0.identity; }
    if (y0.identity || x0.x != y0.x || x0.y != y0.y) {
      return false;
    }
    return true;
  }
  _equal_1(x0, y0) {
    if (x0.identity) { return y0.identity; }
    if (y0.identity || x0.x != y0.x || x0.y != y0.y) {
      return false;
    }
    return true;
  }
  _equal_2(x0, y0) {
    if (x0.identity) { return y0.identity; }
    if (y0.identity || x0.x != y0.x || x0.y != y0.y) {
      return false;
    }
    return true;
  }
  _equal_3(x0, y0) {
    if (!x0.every((x, i) => y0[i] === x)) { return false; }
    return true;
  }
  _equal_4(x0, y0) {
    if (x0.x != y0.x || x0.y != y0.y) {
      return false;
    }
    return true;
  }
}
export function ledger(stateOrChargedState) {
  const state = stateOrChargedState instanceof __compactRuntime.StateValue ? stateOrChargedState : stateOrChargedState.state;
  const chargedState = stateOrChargedState instanceof __compactRuntime.StateValue ? new __compactRuntime.ChargedState(stateOrChargedState) : stateOrChargedState;
  const context = {
    callContext: { currentQueryContext: new __compactRuntime.QueryContext(chargedState, __compactRuntime.dummyContractAddress()), currentGasCost: __compactRuntime.emptyRunningCost() },
    costModel: __compactRuntime.CostModel.initialCostModel()
  };
  const partialProofData = {
    input: { value: [], alignment: [] },
    output: undefined,
    publicTranscript: [],
    privateTranscriptOutputs: []
  };
  return {
  };
}
const _emptyContext = {
  callContext: { currentQueryContext: new __compactRuntime.QueryContext(new __compactRuntime.ContractState().data, __compactRuntime.dummyContractAddress()), currentGasCost: __compactRuntime.emptyRunningCost() }
};
const _dummyContract = new Contract({ });
export const pureCircuits = {
  k1BaseOps: (...args_0) => {
    if (args_0.length !== 2) {
      throw new __compactRuntime.CompactError(`k1BaseOps: expected 2 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    const a_0 = args_0[0];
    const b_0 = args_0[1];
    if (!(typeof(a_0) === 'bigint' && a_0 >= 0 && a_0 <= __compactRuntime.MAX_SECP256K1_BASE)) {
      __compactRuntime.typeError('k1BaseOps',
                                 'argument 1',
                                 'extracted_foreign_curves.compact line 8 char 1',
                                 'Secp256k1Base',
                                 a_0)
    }
    if (!(typeof(b_0) === 'bigint' && b_0 >= 0 && b_0 <= __compactRuntime.MAX_SECP256K1_BASE)) {
      __compactRuntime.typeError('k1BaseOps',
                                 'argument 2',
                                 'extracted_foreign_curves.compact line 8 char 1',
                                 'Secp256k1Base',
                                 b_0)
    }
    return _dummyContract._k1BaseOps_0(a_0, b_0);
  },
  k1ScalarOps: (...args_0) => {
    if (args_0.length !== 2) {
      throw new __compactRuntime.CompactError(`k1ScalarOps: expected 2 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    const a_0 = args_0[0];
    const b_0 = args_0[1];
    if (!(typeof(a_0) === 'bigint' && a_0 >= 0 && a_0 <= __compactRuntime.MAX_SECP256K1_SCALAR)) {
      __compactRuntime.typeError('k1ScalarOps',
                                 'argument 1',
                                 'extracted_foreign_curves.compact line 12 char 1',
                                 'Secp256k1Scalar',
                                 a_0)
    }
    if (!(typeof(b_0) === 'bigint' && b_0 >= 0 && b_0 <= __compactRuntime.MAX_SECP256K1_SCALAR)) {
      __compactRuntime.typeError('k1ScalarOps',
                                 'argument 2',
                                 'extracted_foreign_curves.compact line 12 char 1',
                                 'Secp256k1Scalar',
                                 b_0)
    }
    return _dummyContract._k1ScalarOps_0(a_0, b_0);
  },
  r1BaseOps: (...args_0) => {
    if (args_0.length !== 2) {
      throw new __compactRuntime.CompactError(`r1BaseOps: expected 2 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    const a_0 = args_0[0];
    const b_0 = args_0[1];
    if (!(typeof(a_0) === 'bigint' && a_0 >= 0 && a_0 <= __compactRuntime.MAX_SECP256R1_BASE)) {
      __compactRuntime.typeError('r1BaseOps',
                                 'argument 1',
                                 'extracted_foreign_curves.compact line 16 char 1',
                                 'Secp256r1Base',
                                 a_0)
    }
    if (!(typeof(b_0) === 'bigint' && b_0 >= 0 && b_0 <= __compactRuntime.MAX_SECP256R1_BASE)) {
      __compactRuntime.typeError('r1BaseOps',
                                 'argument 2',
                                 'extracted_foreign_curves.compact line 16 char 1',
                                 'Secp256r1Base',
                                 b_0)
    }
    return _dummyContract._r1BaseOps_0(a_0, b_0);
  },
  r1ScalarOps: (...args_0) => {
    if (args_0.length !== 2) {
      throw new __compactRuntime.CompactError(`r1ScalarOps: expected 2 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    const a_0 = args_0[0];
    const b_0 = args_0[1];
    if (!(typeof(a_0) === 'bigint' && a_0 >= 0 && a_0 <= __compactRuntime.MAX_SECP256R1_SCALAR)) {
      __compactRuntime.typeError('r1ScalarOps',
                                 'argument 1',
                                 'extracted_foreign_curves.compact line 20 char 1',
                                 'Secp256r1Scalar',
                                 a_0)
    }
    if (!(typeof(b_0) === 'bigint' && b_0 >= 0 && b_0 <= __compactRuntime.MAX_SECP256R1_SCALAR)) {
      __compactRuntime.typeError('r1ScalarOps',
                                 'argument 2',
                                 'extracted_foreign_curves.compact line 20 char 1',
                                 'Secp256r1Scalar',
                                 b_0)
    }
    return _dummyContract._r1ScalarOps_0(a_0, b_0);
  },
  c25519BaseOps: (...args_0) => {
    if (args_0.length !== 2) {
      throw new __compactRuntime.CompactError(`c25519BaseOps: expected 2 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    const a_0 = args_0[0];
    const b_0 = args_0[1];
    if (!(typeof(a_0) === 'bigint' && a_0 >= 0 && a_0 <= __compactRuntime.MAX_CURVE25519_BASE)) {
      __compactRuntime.typeError('c25519BaseOps',
                                 'argument 1',
                                 'extracted_foreign_curves.compact line 24 char 1',
                                 'Curve25519Base',
                                 a_0)
    }
    if (!(typeof(b_0) === 'bigint' && b_0 >= 0 && b_0 <= __compactRuntime.MAX_CURVE25519_BASE)) {
      __compactRuntime.typeError('c25519BaseOps',
                                 'argument 2',
                                 'extracted_foreign_curves.compact line 24 char 1',
                                 'Curve25519Base',
                                 b_0)
    }
    return _dummyContract._c25519BaseOps_0(a_0, b_0);
  },
  c25519ScalarOps: (...args_0) => {
    if (args_0.length !== 2) {
      throw new __compactRuntime.CompactError(`c25519ScalarOps: expected 2 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    const a_0 = args_0[0];
    const b_0 = args_0[1];
    if (!(typeof(a_0) === 'bigint' && a_0 >= 0 && a_0 <= __compactRuntime.MAX_CURVE25519_SCALAR)) {
      __compactRuntime.typeError('c25519ScalarOps',
                                 'argument 1',
                                 'extracted_foreign_curves.compact line 28 char 1',
                                 'Curve25519Scalar',
                                 a_0)
    }
    if (!(typeof(b_0) === 'bigint' && b_0 >= 0 && b_0 <= __compactRuntime.MAX_CURVE25519_SCALAR)) {
      __compactRuntime.typeError('c25519ScalarOps',
                                 'argument 2',
                                 'extracted_foreign_curves.compact line 28 char 1',
                                 'Curve25519Scalar',
                                 b_0)
    }
    return _dummyContract._c25519ScalarOps_0(a_0, b_0);
  },
  k1Points: (...args_0) => {
    if (args_0.length !== 2) {
      throw new __compactRuntime.CompactError(`k1Points: expected 2 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    const s_0 = args_0[0];
    const t_0 = args_0[1];
    if (!(typeof(s_0) === 'bigint' && s_0 >= 0 && s_0 <= __compactRuntime.MAX_SECP256K1_SCALAR)) {
      __compactRuntime.typeError('k1Points',
                                 'argument 1',
                                 'extracted_foreign_curves.compact line 32 char 1',
                                 'Secp256k1Scalar',
                                 s_0)
    }
    if (!(typeof(t_0) === 'bigint' && t_0 >= 0 && t_0 <= __compactRuntime.MAX_SECP256K1_SCALAR)) {
      __compactRuntime.typeError('k1Points',
                                 'argument 2',
                                 'extracted_foreign_curves.compact line 32 char 1',
                                 'Secp256k1Scalar',
                                 t_0)
    }
    return _dummyContract._k1Points_0(s_0, t_0);
  },
  k1Identity: (...args_0) => {
    if (args_0.length !== 1) {
      throw new __compactRuntime.CompactError(`k1Identity: expected 1 argument (as invoked from Typescript), received ${args_0.length}`);
    }
    const s_0 = args_0[0];
    if (!(typeof(s_0) === 'bigint' && s_0 >= 0 && s_0 <= __compactRuntime.MAX_SECP256K1_SCALAR)) {
      __compactRuntime.typeError('k1Identity',
                                 'argument 1',
                                 'extracted_foreign_curves.compact line 39 char 1',
                                 'Secp256k1Scalar',
                                 s_0)
    }
    return _dummyContract._k1Identity_0(s_0);
  },
  r1Points: (...args_0) => {
    if (args_0.length !== 2) {
      throw new __compactRuntime.CompactError(`r1Points: expected 2 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    const s_0 = args_0[0];
    const t_0 = args_0[1];
    if (!(typeof(s_0) === 'bigint' && s_0 >= 0 && s_0 <= __compactRuntime.MAX_SECP256R1_SCALAR)) {
      __compactRuntime.typeError('r1Points',
                                 'argument 1',
                                 'extracted_foreign_curves.compact line 43 char 1',
                                 'Secp256r1Scalar',
                                 s_0)
    }
    if (!(typeof(t_0) === 'bigint' && t_0 >= 0 && t_0 <= __compactRuntime.MAX_SECP256R1_SCALAR)) {
      __compactRuntime.typeError('r1Points',
                                 'argument 2',
                                 'extracted_foreign_curves.compact line 43 char 1',
                                 'Secp256r1Scalar',
                                 t_0)
    }
    return _dummyContract._r1Points_0(s_0, t_0);
  },
  r1Identity: (...args_0) => {
    if (args_0.length !== 1) {
      throw new __compactRuntime.CompactError(`r1Identity: expected 1 argument (as invoked from Typescript), received ${args_0.length}`);
    }
    const s_0 = args_0[0];
    if (!(typeof(s_0) === 'bigint' && s_0 >= 0 && s_0 <= __compactRuntime.MAX_SECP256R1_SCALAR)) {
      __compactRuntime.typeError('r1Identity',
                                 'argument 1',
                                 'extracted_foreign_curves.compact line 50 char 1',
                                 'Secp256r1Scalar',
                                 s_0)
    }
    return _dummyContract._r1Identity_0(s_0);
  },
  c25519Points: (...args_0) => {
    if (args_0.length !== 2) {
      throw new __compactRuntime.CompactError(`c25519Points: expected 2 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    const s_0 = args_0[0];
    const t_0 = args_0[1];
    if (!(typeof(s_0) === 'bigint' && s_0 >= 0 && s_0 <= __compactRuntime.MAX_CURVE25519_SCALAR)) {
      __compactRuntime.typeError('c25519Points',
                                 'argument 1',
                                 'extracted_foreign_curves.compact line 54 char 1',
                                 'Curve25519Scalar',
                                 s_0)
    }
    if (!(typeof(t_0) === 'bigint' && t_0 >= 0 && t_0 <= __compactRuntime.MAX_CURVE25519_SCALAR)) {
      __compactRuntime.typeError('c25519Points',
                                 'argument 2',
                                 'extracted_foreign_curves.compact line 54 char 1',
                                 'Curve25519Scalar',
                                 t_0)
    }
    return _dummyContract._c25519Points_0(s_0, t_0);
  },
  c25519Identity: (...args_0) => {
    if (args_0.length !== 1) {
      throw new __compactRuntime.CompactError(`c25519Identity: expected 1 argument (as invoked from Typescript), received ${args_0.length}`);
    }
    const s_0 = args_0[0];
    if (!(typeof(s_0) === 'bigint' && s_0 >= 0 && s_0 <= __compactRuntime.MAX_CURVE25519_SCALAR)) {
      __compactRuntime.typeError('c25519Identity',
                                 'argument 1',
                                 'extracted_foreign_curves.compact line 61 char 1',
                                 'Curve25519Scalar',
                                 s_0)
    }
    return _dummyContract._c25519Identity_0(s_0);
  },
  jubjubNeg: (...args_0) => {
    if (args_0.length !== 1) {
      throw new __compactRuntime.CompactError(`jubjubNeg: expected 1 argument (as invoked from Typescript), received ${args_0.length}`);
    }
    const s_0 = args_0[0];
    if (!(typeof(s_0) === 'bigint' && s_0 >= 0 && s_0 <= __compactRuntime.MAX_JUBJUB_SCALAR)) {
      __compactRuntime.typeError('jubjubNeg',
                                 'argument 1',
                                 'extracted_foreign_curves.compact line 65 char 1',
                                 'JubjubScalar',
                                 s_0)
    }
    return _dummyContract._jubjubNeg_0(s_0);
  },
  hashes: (...args_0) => {
    if (args_0.length !== 2) {
      throw new __compactRuntime.CompactError(`hashes: expected 2 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    const v_0 = args_0[0];
    const b_0 = args_0[1];
    if (!(Array.isArray(v_0) && v_0.length === 3 && v_0.every((t) => typeof(t) === 'bigint' && t >= 0 && t <= __compactRuntime.MAX_FIELD))) {
      __compactRuntime.typeError('hashes',
                                 'argument 1',
                                 'extracted_foreign_curves.compact line 69 char 1',
                                 'Vector<3, Field>',
                                 v_0)
    }
    if (!(b_0.buffer instanceof ArrayBuffer && b_0.BYTES_PER_ELEMENT === 1 && b_0.length === 5)) {
      __compactRuntime.typeError('hashes',
                                 'argument 2',
                                 'extracted_foreign_curves.compact line 69 char 1',
                                 'Bytes<5>',
                                 b_0)
    }
    return _dummyContract._hashes_0(v_0, b_0);
  },
  casts: (...args_0) => {
    if (args_0.length !== 3) {
      throw new __compactRuntime.CompactError(`casts: expected 3 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    const b_0 = args_0[0];
    const w_0 = args_0[1];
    const x_0 = args_0[2];
    if (!(b_0.buffer instanceof ArrayBuffer && b_0.BYTES_PER_ELEMENT === 1 && b_0.length === 32)) {
      __compactRuntime.typeError('casts',
                                 'argument 1',
                                 'extracted_foreign_curves.compact line 77 char 1',
                                 'Bytes<32>',
                                 b_0)
    }
    if (!(w_0.buffer instanceof ArrayBuffer && w_0.BYTES_PER_ELEMENT === 1 && w_0.length === 64)) {
      __compactRuntime.typeError('casts',
                                 'argument 2',
                                 'extracted_foreign_curves.compact line 77 char 1',
                                 'Bytes<64>',
                                 w_0)
    }
    if (!(typeof(x_0) === 'bigint' && x_0 >= 0 && x_0 <= __compactRuntime.MAX_SECP256R1_BASE)) {
      __compactRuntime.typeError('casts',
                                 'argument 3',
                                 'extracted_foreign_curves.compact line 77 char 1',
                                 'Secp256r1Base',
                                 x_0)
    }
    return _dummyContract._casts_0(b_0, w_0, x_0);
  },
  verifyK1: (...args_0) => {
    if (args_0.length !== 3) {
      throw new __compactRuntime.CompactError(`verifyK1: expected 3 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    const h_0 = args_0[0];
    const sig_0 = args_0[1];
    const pk_0 = args_0[2];
    if (!(h_0.buffer instanceof ArrayBuffer && h_0.BYTES_PER_ELEMENT === 1 && h_0.length === 32)) {
      __compactRuntime.typeError('verifyK1',
                                 'argument 1',
                                 'extracted_foreign_curves.compact line 81 char 1',
                                 'Bytes<32>',
                                 h_0)
    }
    if (!(typeof(sig_0) === 'object' && typeof(sig_0.r) === 'bigint' && sig_0.r >= 0 && sig_0.r <= __compactRuntime.MAX_SECP256K1_SCALAR && typeof(sig_0.s) === 'bigint' && sig_0.s >= 0 && sig_0.s <= __compactRuntime.MAX_SECP256K1_SCALAR)) {
      __compactRuntime.typeError('verifyK1',
                                 'argument 2',
                                 'extracted_foreign_curves.compact line 81 char 1',
                                 'struct Secp256k1EcdsaSignature<r: Secp256k1Scalar, s: Secp256k1Scalar>',
                                 sig_0)
    }
    if (!(__compactRuntime.isValidSecp256k1Point(pk_0))) {
      __compactRuntime.typeError('verifyK1',
                                 'argument 3',
                                 'extracted_foreign_curves.compact line 81 char 1',
                                 'Secp256k1Point',
                                 pk_0)
    }
    return _dummyContract._verifyK1_0(h_0, sig_0, pk_0);
  },
  verifyR1: (...args_0) => {
    if (args_0.length !== 3) {
      throw new __compactRuntime.CompactError(`verifyR1: expected 3 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    const h_0 = args_0[0];
    const sig_0 = args_0[1];
    const pk_0 = args_0[2];
    if (!(h_0.buffer instanceof ArrayBuffer && h_0.BYTES_PER_ELEMENT === 1 && h_0.length === 32)) {
      __compactRuntime.typeError('verifyR1',
                                 'argument 1',
                                 'extracted_foreign_curves.compact line 85 char 1',
                                 'Bytes<32>',
                                 h_0)
    }
    if (!(typeof(sig_0) === 'object' && typeof(sig_0.r) === 'bigint' && sig_0.r >= 0 && sig_0.r <= __compactRuntime.MAX_SECP256R1_SCALAR && typeof(sig_0.s) === 'bigint' && sig_0.s >= 0 && sig_0.s <= __compactRuntime.MAX_SECP256R1_SCALAR)) {
      __compactRuntime.typeError('verifyR1',
                                 'argument 2',
                                 'extracted_foreign_curves.compact line 85 char 1',
                                 'struct Secp256r1EcdsaSignature<r: Secp256r1Scalar, s: Secp256r1Scalar>',
                                 sig_0)
    }
    if (!(__compactRuntime.isValidSecp256r1Point(pk_0))) {
      __compactRuntime.typeError('verifyR1',
                                 'argument 3',
                                 'extracted_foreign_curves.compact line 85 char 1',
                                 'Secp256r1Point',
                                 pk_0)
    }
    return _dummyContract._verifyR1_0(h_0, sig_0, pk_0);
  },
  verifyEd: (...args_0) => {
    if (args_0.length !== 3) {
      throw new __compactRuntime.CompactError(`verifyEd: expected 3 arguments (as invoked from Typescript), received ${args_0.length}`);
    }
    const msg_0 = args_0[0];
    const sig_0 = args_0[1];
    const pk_0 = args_0[2];
    if (!(msg_0.buffer instanceof ArrayBuffer && msg_0.BYTES_PER_ELEMENT === 1 && msg_0.length === 5)) {
      __compactRuntime.typeError('verifyEd',
                                 'argument 1',
                                 'extracted_foreign_curves.compact line 89 char 1',
                                 'Bytes<5>',
                                 msg_0)
    }
    if (!(typeof(sig_0) === 'object' && __compactRuntime.isValidCurve25519Point(sig_0.r) && typeof(sig_0.s) === 'bigint' && sig_0.s >= 0 && sig_0.s <= __compactRuntime.MAX_CURVE25519_SCALAR)) {
      __compactRuntime.typeError('verifyEd',
                                 'argument 2',
                                 'extracted_foreign_curves.compact line 89 char 1',
                                 'struct Ed25519Signature<r: Curve25519Point, s: Curve25519Scalar>',
                                 sig_0)
    }
    if (!(__compactRuntime.isValidCurve25519Point(pk_0))) {
      __compactRuntime.typeError('verifyEd',
                                 'argument 3',
                                 'extracted_foreign_curves.compact line 89 char 1',
                                 'Curve25519Point',
                                 pk_0)
    }
    return _dummyContract._verifyEd_0(msg_0, sig_0, pk_0);
  },
  ethAddress: (...args_0) => {
    if (args_0.length !== 1) {
      throw new __compactRuntime.CompactError(`ethAddress: expected 1 argument (as invoked from Typescript), received ${args_0.length}`);
    }
    const pk_0 = args_0[0];
    if (!(__compactRuntime.isValidSecp256k1Point(pk_0))) {
      __compactRuntime.typeError('ethAddress',
                                 'argument 1',
                                 'extracted_foreign_curves.compact line 93 char 1',
                                 'Secp256k1Point',
                                 pk_0)
    }
    return _dummyContract._ethAddress_0(pk_0);
  }
};
export const expectedVk = {};

export const circuitSignatures = {
  'k1BaseOps': {pure: true, provable: false, argumentTypes: [{tag: 'Secp256k1Base'}, {tag: 'Secp256k1Base'}], resultType: {tag: 'Vector', length: 5, type: {tag: 'Secp256k1Base'}}},
  'k1ScalarOps': {pure: true, provable: false, argumentTypes: [{tag: 'Secp256k1Scalar'}, {tag: 'Secp256k1Scalar'}], resultType: {tag: 'Vector', length: 5, type: {tag: 'Secp256k1Scalar'}}},
  'r1BaseOps': {pure: true, provable: false, argumentTypes: [{tag: 'Secp256r1Base'}, {tag: 'Secp256r1Base'}], resultType: {tag: 'Vector', length: 5, type: {tag: 'Secp256r1Base'}}},
  'r1ScalarOps': {pure: true, provable: false, argumentTypes: [{tag: 'Secp256r1Scalar'}, {tag: 'Secp256r1Scalar'}], resultType: {tag: 'Vector', length: 5, type: {tag: 'Secp256r1Scalar'}}},
  'c25519BaseOps': {pure: true, provable: false, argumentTypes: [{tag: 'Curve25519Base'}, {tag: 'Curve25519Base'}], resultType: {tag: 'Vector', length: 5, type: {tag: 'Curve25519Base'}}},
  'c25519ScalarOps': {pure: true, provable: false, argumentTypes: [{tag: 'Curve25519Scalar'}, {tag: 'Curve25519Scalar'}], resultType: {tag: 'Vector', length: 5, type: {tag: 'Curve25519Scalar'}}},
  'k1Points': {pure: true, provable: false, argumentTypes: [{tag: 'Secp256k1Scalar'}, {tag: 'Secp256k1Scalar'}], resultType: {tag: 'Tuple', types: [{tag: 'Secp256k1Point'}, {tag: 'Secp256k1Point'}, {tag: 'Secp256k1Base'}, {tag: 'Secp256k1Base'}]}},
  'k1Identity': {pure: true, provable: false, argumentTypes: [{tag: 'Secp256k1Scalar'}], resultType: {tag: 'Secp256k1Point'}},
  'r1Points': {pure: true, provable: false, argumentTypes: [{tag: 'Secp256r1Scalar'}, {tag: 'Secp256r1Scalar'}], resultType: {tag: 'Tuple', types: [{tag: 'Secp256r1Point'}, {tag: 'Secp256r1Point'}, {tag: 'Secp256r1Base'}, {tag: 'Secp256r1Base'}]}},
  'r1Identity': {pure: true, provable: false, argumentTypes: [{tag: 'Secp256r1Scalar'}], resultType: {tag: 'Secp256r1Point'}},
  'c25519Points': {pure: true, provable: false, argumentTypes: [{tag: 'Curve25519Scalar'}, {tag: 'Curve25519Scalar'}], resultType: {tag: 'Tuple', types: [{tag: 'Curve25519Point'}, {tag: 'Curve25519Point'}, {tag: 'Curve25519Base'}, {tag: 'Curve25519Base'}]}},
  'c25519Identity': {pure: true, provable: false, argumentTypes: [{tag: 'Curve25519Scalar'}], resultType: {tag: 'Curve25519Point'}},
  'jubjubNeg': {pure: true, provable: false, argumentTypes: [{tag: 'JubjubScalar'}], resultType: {tag: 'JubjubPoint'}},
  'hashes': {pure: true, provable: false, argumentTypes: [{tag: 'Vector', length: 3, type: {tag: 'Field'}}, {tag: 'Bytes', length: 5}], resultType: {tag: 'Tuple', types: [{tag: 'Bytes', length: 32}, {tag: 'Bytes', length: 64}]}},
  'myKey': {pure: false, provable: false, argumentTypes: [], resultType: {tag: 'Struct', name: 'ZswapCoinPublicKey', elements: [{name: 'bytes', type: {tag: 'Bytes', length: 32}}]}},
  'casts': {pure: true, provable: false, argumentTypes: [{tag: 'Bytes', length: 32}, {tag: 'Bytes', length: 64}, {tag: 'Secp256r1Base'}], resultType: {tag: 'Tuple', types: [{tag: 'Secp256k1Scalar'}, {tag: 'Secp256r1Base'}, {tag: 'Curve25519Scalar'}, {tag: 'Curve25519Base'}, {tag: 'Bytes', length: 32}]}},
  'verifyK1': {pure: true, provable: false, argumentTypes: [{tag: 'Bytes', length: 32}, {tag: 'Struct', name: 'Secp256k1EcdsaSignature', elements: [{name: 'r', type: {tag: 'Secp256k1Scalar'}}, {name: 's', type: {tag: 'Secp256k1Scalar'}}]}, {tag: 'Secp256k1Point'}], resultType: {tag: 'Boolean'}},
  'verifyR1': {pure: true, provable: false, argumentTypes: [{tag: 'Bytes', length: 32}, {tag: 'Struct', name: 'Secp256r1EcdsaSignature', elements: [{name: 'r', type: {tag: 'Secp256r1Scalar'}}, {name: 's', type: {tag: 'Secp256r1Scalar'}}]}, {tag: 'Secp256r1Point'}], resultType: {tag: 'Boolean'}},
  'verifyEd': {pure: true, provable: false, argumentTypes: [{tag: 'Bytes', length: 5}, {tag: 'Struct', name: 'Ed25519Signature', elements: [{name: 'r', type: {tag: 'Curve25519Point'}}, {name: 's', type: {tag: 'Curve25519Scalar'}}]}, {tag: 'Curve25519Point'}], resultType: {tag: 'Boolean'}},
  'ethAddress': {pure: true, provable: false, argumentTypes: [{tag: 'Secp256k1Point'}], resultType: {tag: 'Bytes', length: 20}},
};

export const declaredInterfaces = {};

//# sourceMappingURL=index.js.map
