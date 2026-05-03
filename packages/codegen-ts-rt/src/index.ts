/**
 * Runtime helpers consumed by the TypeScript source emitted by
 * `moonproof codegen --lang ts`. TS analog of compactc's
 * `compact/runtime/src/compact-types.ts`.
 *
 * ## Layering
 *
 * ```
 *   runtime-ir          IR data types (Rust)
 *   runtime             on-chain ops + generic ledger readers
 *                       (returns serde_json::Value — language-agnostic)
 *   codegen-core        cross-language type resolver
 *   codegen-ts-rt       ← this package (TS-specific runtime helpers)
 *   codegen             multi-language source emitter
 *     ts/               emits TS that imports from this package
 *     rust/, …          each language has its own *-rt parallel package
 * ```
 *
 * The on-chain runtime returns `JSON` from its ledger readers — the
 * canonical language-agnostic intermediate. This package wraps those
 * values in typed TS shapes so emitted bindings can return
 * `Promise<bigint>` / `CompactMap<K, V>` / `Uint8Array` instead of
 * leaking `unknown` to the user.
 *
 * Pure data — no I/O, no on-chain coupling. Safe anywhere the
 * emitted bindings end up (browser, Node, Bun, Deno).
 */

export {
  decodeBool,
  decodeBigInt,
  decodeUint64,
  decodeString,
  decodeHexBytes,
  decodeHexBytesN,
  decodeArray,
  decodeArrayN,
  decodeObject,
  objectField,
  decodeEnum,
  decodeMap,
  tupleElem,
  DecodeError,
} from "./decode.js";

export {
  CompactMap,
  CompactSet,
  CompactList,
  CompactMerkleTreeView,
  CompactHistoricMerkleTreeView,
  decodeMerkleTreeView,
  decodeHistoricMerkleTreeView,
} from "./views.js";

export type {
  JubjubPoint,
  MerkleTreeDigest,
  MerkleTreePathEntry,
  MerkleTreePath,
  Recipient,
  ZswapCoinPublicKey,
  ContractAddress,
  ShieldedCoinInfo,
  ShieldedCoinRecipient,
} from "./types.js";

export {
  decodeField,
  decodeJubjubPoint,
  decodeMerkleTreeDigest,
  decodeMerkleTreePathEntry,
  decodeMerkleTreePath,
  decodeZswapCoinPublicKey,
  decodeContractAddress,
  decodeShieldedCoinInfo,
  decodeShieldedCoinRecipient,
  decodeRecipient,
} from "./descriptors.js";

export { AtomCursor } from "./atoms.js";
