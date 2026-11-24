import type * as __compactRuntime from '@midnight-ntwrk/compact-runtime';

export type Witnesses<PS> = {
}

export type ImpureCircuits<PS> = {
  capture(context: __compactRuntime.CircuitContext<PS>): Promise<__compactRuntime.CircuitResults<PS, { is_some: boolean,
                                                                                                       value: { is_left: boolean,
                                                                                                                left: { bytes: Uint8Array
                                                                                                                      },
                                                                                                                right: { bytes: Uint8Array
                                                                                                                       }
                                                                                                              }
                                                                                                     }>>;
  get(context: __compactRuntime.CircuitContext<PS>): Promise<__compactRuntime.CircuitResults<PS, { is_some: boolean,
                                                                                                   value: { is_left: boolean,
                                                                                                            left: { bytes: Uint8Array
                                                                                                                  },
                                                                                                            right: { bytes: Uint8Array
                                                                                                                   }
                                                                                                          }
                                                                                                 }>>;
}

export type ProvableCircuits<PS> = {
  capture(context: __compactRuntime.CircuitContext<PS>): Promise<__compactRuntime.CircuitResults<PS, { is_some: boolean,
                                                                                                       value: { is_left: boolean,
                                                                                                                left: { bytes: Uint8Array
                                                                                                                      },
                                                                                                                right: { bytes: Uint8Array
                                                                                                                       }
                                                                                                              }
                                                                                                     }>>;
  get(context: __compactRuntime.CircuitContext<PS>): Promise<__compactRuntime.CircuitResults<PS, { is_some: boolean,
                                                                                                   value: { is_left: boolean,
                                                                                                            left: { bytes: Uint8Array
                                                                                                                  },
                                                                                                            right: { bytes: Uint8Array
                                                                                                                   }
                                                                                                          }
                                                                                                 }>>;
}

export type PureCircuits = {
}

export type Circuits<PS> = {
  capture(context: __compactRuntime.CircuitContext<PS>): Promise<__compactRuntime.CircuitResults<PS, { is_some: boolean,
                                                                                                       value: { is_left: boolean,
                                                                                                                left: { bytes: Uint8Array
                                                                                                                      },
                                                                                                                right: { bytes: Uint8Array
                                                                                                                       }
                                                                                                              }
                                                                                                     }>>;
  get(context: __compactRuntime.CircuitContext<PS>): Promise<__compactRuntime.CircuitResults<PS, { is_some: boolean,
                                                                                                   value: { is_left: boolean,
                                                                                                            left: { bytes: Uint8Array
                                                                                                                  },
                                                                                                            right: { bytes: Uint8Array
                                                                                                                   }
                                                                                                          }
                                                                                                 }>>;
}

export type Ledger = {
  readonly last_caller: { is_some: boolean,
                          value: { is_left: boolean,
                                   left: { bytes: Uint8Array },
                                   right: { bytes: Uint8Array }
                                 }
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
