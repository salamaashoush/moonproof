import type * as __compactRuntime from '@midnight-ntwrk/compact-runtime';

export type Witnesses<PS> = {
  membership(context: __compactRuntime.WitnessContext<Ledger, PS>,
             member_0: Uint8Array): [PS, { leaf: Uint8Array,
                                           path: { sibling: { field: bigint },
                                                   goes_left: boolean
                                                 }[]
                                         }];
}

export type ImpureCircuits<PS> = {
  join(context: __compactRuntime.CircuitContext<PS>, member_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, []>>;
  prove(context: __compactRuntime.CircuitContext<PS>, member_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, []>>;
}

export type ProvableCircuits<PS> = {
  join(context: __compactRuntime.CircuitContext<PS>, member_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, []>>;
  prove(context: __compactRuntime.CircuitContext<PS>, member_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, []>>;
}

export type PureCircuits = {
}

export type Circuits<PS> = {
  join(context: __compactRuntime.CircuitContext<PS>, member_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, []>>;
  prove(context: __compactRuntime.CircuitContext<PS>, member_0: Uint8Array): Promise<__compactRuntime.CircuitResults<PS, []>>;
}

export type Ledger = {
  members: {
    isFull(): boolean;
    checkRoot(rt_0: { field: bigint }): boolean;
    root(): __compactRuntime.MerkleTreeDigest;
    firstFree(): bigint;
    pathForLeaf(index_0: bigint, leaf_0: Uint8Array): __compactRuntime.MerkleTreePath<Uint8Array>;
    findPathForLeaf(leaf_0: Uint8Array): __compactRuntime.MerkleTreePath<Uint8Array> | undefined
  };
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
