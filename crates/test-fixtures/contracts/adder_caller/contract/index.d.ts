import type * as __compactRuntime from '@midnight-ntwrk/compact-runtime';

export type Witnesses<PS> = {
}

export type ImpureCircuits<PS> = {
  setAdder(context: __compactRuntime.CircuitContext<PS>,
           a_0: { bytes: Uint8Array }): Promise<__compactRuntime.CircuitResults<PS, []>>;
  add(context: __compactRuntime.CircuitContext<PS>, value_0: bigint): Promise<__compactRuntime.CircuitResults<PS, bigint>>;
  addTwice(context: __compactRuntime.CircuitContext<PS>, value_0: bigint): Promise<__compactRuntime.CircuitResults<PS, bigint>>;
  addVia(context: __compactRuntime.CircuitContext<PS>,
         a_0: { bytes: Uint8Array },
         value_0: bigint): Promise<__compactRuntime.CircuitResults<PS, bigint>>;
}

export type ProvableCircuits<PS> = {
  setAdder(context: __compactRuntime.CircuitContext<PS>,
           a_0: { bytes: Uint8Array }): Promise<__compactRuntime.CircuitResults<PS, []>>;
  add(context: __compactRuntime.CircuitContext<PS>, value_0: bigint): Promise<__compactRuntime.CircuitResults<PS, bigint>>;
  addTwice(context: __compactRuntime.CircuitContext<PS>, value_0: bigint): Promise<__compactRuntime.CircuitResults<PS, bigint>>;
  addVia(context: __compactRuntime.CircuitContext<PS>,
         a_0: { bytes: Uint8Array },
         value_0: bigint): Promise<__compactRuntime.CircuitResults<PS, bigint>>;
}

export type PureCircuits = {
}

export type Circuits<PS> = {
  setAdder(context: __compactRuntime.CircuitContext<PS>,
           a_0: { bytes: Uint8Array }): Promise<__compactRuntime.CircuitResults<PS, []>>;
  add(context: __compactRuntime.CircuitContext<PS>, value_0: bigint): Promise<__compactRuntime.CircuitResults<PS, bigint>>;
  addTwice(context: __compactRuntime.CircuitContext<PS>, value_0: bigint): Promise<__compactRuntime.CircuitResults<PS, bigint>>;
  addVia(context: __compactRuntime.CircuitContext<PS>,
         a_0: { bytes: Uint8Array },
         value_0: bigint): Promise<__compactRuntime.CircuitResults<PS, bigint>>;
}

export type Ledger = {
  readonly adder: { bytes: Uint8Array };
  readonly last: bigint;
}

export declare class Contract<PS = any, W extends Witnesses<PS> = Witnesses<PS>> {
  witnesses: W;
  circuits: Circuits<PS>;
  impureCircuits: ImpureCircuits<PS>;
  provableCircuits: ProvableCircuits<PS>;
  constructor(witnesses: W);
  initialState(context: __compactRuntime.ConstructorContext<PS>,
               a_0: { bytes: Uint8Array }): Promise<__compactRuntime.ConstructorResult<PS>>;
}

export declare function ledger(state: __compactRuntime.StateValue | __compactRuntime.ChargedState): Ledger;
export declare const pureCircuits: PureCircuits;
export declare const expectedVk: Record<string, string>;
export declare const circuitSignatures: __compactRuntime.CircuitSignatures;
export declare const declaredInterfaces: __compactRuntime.DeclaredInterfaces;
