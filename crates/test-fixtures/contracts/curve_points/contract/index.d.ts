import type * as __compactRuntime from '@midnight-ntwrk/compact-runtime';

export type WeierstrassKeys = { jubjub: __compactRuntime.JubjubPoint;
                                k1: __compactRuntime.Secp256k1Point
                              };

export type Witnesses<PS> = {
}

export type ImpureCircuits<PS> = {
  swapJubjub(context: __compactRuntime.CircuitContext<PS>,
             p_0: __compactRuntime.JubjubPoint): Promise<__compactRuntime.CircuitResults<PS, __compactRuntime.JubjubPoint>>;
  swapK1(context: __compactRuntime.CircuitContext<PS>,
         p_0: __compactRuntime.Secp256k1Point): Promise<__compactRuntime.CircuitResults<PS, __compactRuntime.Secp256k1Point>>;
  swapR1(context: __compactRuntime.CircuitContext<PS>,
         p_0: __compactRuntime.Secp256r1Point): Promise<__compactRuntime.CircuitResults<PS, __compactRuntime.Secp256r1Point>>;
  swapEd(context: __compactRuntime.CircuitContext<PS>,
         p_0: __compactRuntime.Curve25519Point): Promise<__compactRuntime.CircuitResults<PS, __compactRuntime.Curve25519Point>>;
  setEdFromSignature(context: __compactRuntime.CircuitContext<PS>,
                     sig_0: { r: __compactRuntime.Curve25519Point, s: bigint }): Promise<__compactRuntime.CircuitResults<PS, []>>;
  setWeierstrass(context: __compactRuntime.CircuitContext<PS>,
                 keys_0: WeierstrassKeys): Promise<__compactRuntime.CircuitResults<PS, []>>;
}

export type ProvableCircuits<PS> = {
  swapJubjub(context: __compactRuntime.CircuitContext<PS>,
             p_0: __compactRuntime.JubjubPoint): Promise<__compactRuntime.CircuitResults<PS, __compactRuntime.JubjubPoint>>;
  swapK1(context: __compactRuntime.CircuitContext<PS>,
         p_0: __compactRuntime.Secp256k1Point): Promise<__compactRuntime.CircuitResults<PS, __compactRuntime.Secp256k1Point>>;
  swapR1(context: __compactRuntime.CircuitContext<PS>,
         p_0: __compactRuntime.Secp256r1Point): Promise<__compactRuntime.CircuitResults<PS, __compactRuntime.Secp256r1Point>>;
  swapEd(context: __compactRuntime.CircuitContext<PS>,
         p_0: __compactRuntime.Curve25519Point): Promise<__compactRuntime.CircuitResults<PS, __compactRuntime.Curve25519Point>>;
  setEdFromSignature(context: __compactRuntime.CircuitContext<PS>,
                     sig_0: { r: __compactRuntime.Curve25519Point, s: bigint }): Promise<__compactRuntime.CircuitResults<PS, []>>;
  setWeierstrass(context: __compactRuntime.CircuitContext<PS>,
                 keys_0: WeierstrassKeys): Promise<__compactRuntime.CircuitResults<PS, []>>;
}

export type PureCircuits = {
}

export type Circuits<PS> = {
  swapJubjub(context: __compactRuntime.CircuitContext<PS>,
             p_0: __compactRuntime.JubjubPoint): Promise<__compactRuntime.CircuitResults<PS, __compactRuntime.JubjubPoint>>;
  swapK1(context: __compactRuntime.CircuitContext<PS>,
         p_0: __compactRuntime.Secp256k1Point): Promise<__compactRuntime.CircuitResults<PS, __compactRuntime.Secp256k1Point>>;
  swapR1(context: __compactRuntime.CircuitContext<PS>,
         p_0: __compactRuntime.Secp256r1Point): Promise<__compactRuntime.CircuitResults<PS, __compactRuntime.Secp256r1Point>>;
  swapEd(context: __compactRuntime.CircuitContext<PS>,
         p_0: __compactRuntime.Curve25519Point): Promise<__compactRuntime.CircuitResults<PS, __compactRuntime.Curve25519Point>>;
  setEdFromSignature(context: __compactRuntime.CircuitContext<PS>,
                     sig_0: { r: __compactRuntime.Curve25519Point, s: bigint }): Promise<__compactRuntime.CircuitResults<PS, []>>;
  setWeierstrass(context: __compactRuntime.CircuitContext<PS>,
                 keys_0: WeierstrassKeys): Promise<__compactRuntime.CircuitResults<PS, []>>;
}

export type Ledger = {
  readonly jubjub: __compactRuntime.JubjubPoint;
  readonly k1: __compactRuntime.Secp256k1Point;
  readonly r1: __compactRuntime.Secp256r1Point;
  readonly ed: __compactRuntime.Curve25519Point;
}

export declare class Contract<PS = any, W extends Witnesses<PS> = Witnesses<PS>> {
  witnesses: W;
  circuits: Circuits<PS>;
  impureCircuits: ImpureCircuits<PS>;
  provableCircuits: ProvableCircuits<PS>;
  constructor(witnesses: W);
  initialState(context: __compactRuntime.ConstructorContext<PS>): Promise<__compactRuntime.ConstructorResult<PS>>;
}

export declare function ledger(state: __compactRuntime.StateValue | __compactRuntime.ChargedState): Ledger;
export declare const pureCircuits: PureCircuits;
export declare const expectedVk: Record<string, string>;
export declare const circuitSignatures: __compactRuntime.CircuitSignatures;
export declare const declaredInterfaces: __compactRuntime.DeclaredInterfaces;
