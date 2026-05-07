/* auto-injected header — extends the napi-generated `index.d.ts` */

/**
 * Dynamic value enum surfaced to JS as native types:
 * `null` / `boolean` / `bigint` / `string` / `Uint8Array` /
 * `Array<RuntimeValue>` / `{ [k: string]: RuntimeValue }`.
 *
 * Mirrors `moonproof_runtime_ir::RuntimeValue`. Bytes ride as
 * `Uint8Array` (works on both Node and browsers; `Buffer` is a
 * `Uint8Array` subclass so passing a `Buffer` is also accepted).
 * Int rides as `bigint`, Object rides as plain object, Array rides
 * as JS array.
 */
export type RuntimeValue =
  | null
  | boolean
  | bigint
  | string
  | Uint8Array
  | Array<RuntimeValue>
  | { [key: string]: RuntimeValue };
