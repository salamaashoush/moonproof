import type * as __compactRuntime from '@midnight-ntwrk/compact-runtime';

export type Witnesses<PS> = {
}

export type ImpureCircuits<PS> = {
  slice_vector(context: __compactRuntime.CircuitContext<PS>, xs_0: bigint[]): __compactRuntime.CircuitResults<PS, []>;
  slice_fields(context: __compactRuntime.CircuitContext<PS>, xs_0: bigint[]): __compactRuntime.CircuitResults<PS, []>;
  slice_bytes(context: __compactRuntime.CircuitContext<PS>, input_0: Uint8Array): __compactRuntime.CircuitResults<PS, []>;
}

export type ProvableCircuits<PS> = {
  slice_vector(context: __compactRuntime.CircuitContext<PS>, xs_0: bigint[]): __compactRuntime.CircuitResults<PS, []>;
  slice_fields(context: __compactRuntime.CircuitContext<PS>, xs_0: bigint[]): __compactRuntime.CircuitResults<PS, []>;
  slice_bytes(context: __compactRuntime.CircuitContext<PS>, input_0: Uint8Array): __compactRuntime.CircuitResults<PS, []>;
}

export type PureCircuits = {
}

export type Circuits<PS> = {
  slice_vector(context: __compactRuntime.CircuitContext<PS>, xs_0: bigint[]): __compactRuntime.CircuitResults<PS, []>;
  slice_fields(context: __compactRuntime.CircuitContext<PS>, xs_0: bigint[]): __compactRuntime.CircuitResults<PS, []>;
  slice_bytes(context: __compactRuntime.CircuitContext<PS>, input_0: Uint8Array): __compactRuntime.CircuitResults<PS, []>;
}

export type Ledger = {
  readonly first_two: bigint[];
  readonly middle_field: bigint[];
  readonly result_bytes: Uint8Array;
}

export type ContractReferenceLocations = any;

export declare const contractReferenceLocations : ContractReferenceLocations;

export declare class Contract<PS = any, W extends Witnesses<PS> = Witnesses<PS>> {
  witnesses: W;
  circuits: Circuits<PS>;
  impureCircuits: ImpureCircuits<PS>;
  provableCircuits: ProvableCircuits<PS>;
  constructor(witnesses: W);
  initialState(context: __compactRuntime.ConstructorContext<PS>): __compactRuntime.ConstructorResult<PS>;
}

export declare function ledger(state: __compactRuntime.StateValue | __compactRuntime.ChargedState): Ledger;
export declare const pureCircuits: PureCircuits;
