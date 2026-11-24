import type * as __compactRuntime from '@midnight-ntwrk/compact-runtime';

export type Witnesses<PS> = {
}

export type ImpureCircuits<PS> = {
}

export type ProvableCircuits<PS> = {
}

export type PureCircuits = {
  verifySchnorrN3(msg_0: bigint[],
                  sig_0: { announcement: __compactRuntime.JubjubPoint,
                           response: bigint
                         },
                  pk_0: __compactRuntime.JubjubPoint): boolean;
}

export type Circuits<PS> = {
  verifySchnorrN3(context: __compactRuntime.CircuitContext<PS>,
                  msg_0: bigint[],
                  sig_0: { announcement: __compactRuntime.JubjubPoint,
                           response: bigint
                         },
                  pk_0: __compactRuntime.JubjubPoint): Promise<__compactRuntime.CircuitResults<PS, boolean>>;
}

export type Ledger = {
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
