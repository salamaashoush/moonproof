/**
 * Atom walker. Mirrors compactc's `compact/runtime/src/compact-types.ts`
 * `CompactType<A>::fromValue` calls one-for-one, but takes the
 * `Buffer[]` (Uint8Array[]) shape `runtime::ledger::read_*_atoms`
 * exposes via NAPI instead of an `ocrt.Value`.
 *
 * Codegen-ts emits `new AtomCursor(buf)` per ledger field, then one
 * `decode*` call per descriptor leaf, then `finish()` to assert the
 * buffer was fully consumed. Walks happen at runtime; the descriptor
 * itself never crosses the wire.
 */

import { DecodeError } from "./decode.js";

/** Cursor over an atom buffer (one Uint8Array per atom). */
export class AtomCursor {
  private pos = 0;

  /**
   * Build a cursor over a sequence of atom byte buffers — exactly
   * the shape `DeployedFromIr.read*Atoms()` returns from NAPI.
   */
  constructor(private readonly atoms: ReadonlyArray<Uint8Array>) {}

  /** Atoms remaining at the cursor's current position. */
  remaining(): number {
    return Math.max(0, this.atoms.length - this.pos);
  }

  private nextAtom(label: string): Uint8Array {
    const atom = this.atoms[this.pos];
    if (atom === undefined) {
      throw new DecodeError(
        `atom buffer exhausted decoding \`${label}\` (cursor=${this.pos}, atoms=${this.atoms.length})`,
      );
    }
    this.pos += 1;
    return atom;
  }

  /**
   * Mirrors `CompactTypeBoolean.fromValue` — atom is 0 bytes
   * (false) or a single byte equal to `1` (true).
   */
  decodeBool(): boolean {
    const atom = this.nextAtom("bool");
    if (atom.length === 0) return false;
    if (atom.length === 1 && atom[0] === 1) return true;
    throw new DecodeError(`expected Boolean atom (0 bytes or [1]), got [${Array.from(atom).join(",")}]`);
  }

  /**
   * Mirrors `CompactTypeUnsignedInteger.fromValue(maxValue, length)`.
   * `byteLen` is the alignment-declared atom length; the atom may
   * be shorter (trailing zeros stripped), so we left-pad before
   * parsing. Returns a `bigint` so values above 2^53 round-trip.
   */
  decodeUint(byteLen: number): bigint {
    const atom = this.nextAtom("uint");
    if (atom.length > byteLen) {
      throw new DecodeError(`uint atom is ${atom.length} bytes, expected <= ${byteLen}`);
    }
    if (byteLen > 16) {
      throw new DecodeError(`uint byteLen ${byteLen} exceeds u128 capacity`);
    }
    let n = 0n;
    for (let i = atom.length - 1; i >= 0; i--) {
      n = (n << 8n) | BigInt(atom[i]);
    }
    return n;
  }

  /**
   * Mirrors `CompactTypeBytes.fromValue(length)` — read one atom,
   * zero-pad to declared length if the atom dropped trailing zeros.
   */
  decodeBytes(length: number): Uint8Array {
    const atom = this.nextAtom("bytes");
    if (atom.length > length) {
      throw new DecodeError(`Bytes<${length}> atom is ${atom.length} bytes, expected <= ${length}`);
    }
    if (atom.length === length) return atom.slice(0);
    const out = new Uint8Array(length);
    out.set(atom, 0);
    return out;
  }

  /**
   * Mirrors `CompactTypeField.fromValue`. Returns the 32-byte LE
   * representation of the BLS scalar.
   */
  decodeField(): Uint8Array {
    return this.decodeBytes(32);
  }

  /** Mirrors `CompactTypeOpaqueString.fromValue` — UTF-8 decode. */
  decodeOpaqueString(): string {
    const atom = this.nextAtom("opaque<string>");
    return new TextDecoder("utf-8", { fatal: true }).decode(atom);
  }

  /** Mirrors `CompactTypeOpaqueUint8Array.fromValue`. */
  decodeOpaqueBytes(): Uint8Array {
    const atom = this.nextAtom("opaque<Uint8Array>");
    return atom.slice(0);
  }

  /**
   * Mirrors `CompactTypeEnum.fromValue(maxValue, length)`. The
   * atom packs the variant index LE; `byteLen` is the alignment-
   * declared width (1 for ≤256 variants).
   */
  decodeEnumIndex(byteLen: number, maxValue: number): number {
    const atom = this.nextAtom("enum");
    if (atom.length > byteLen) {
      throw new DecodeError(`enum atom is ${atom.length} bytes, expected <= ${byteLen}`);
    }
    let n = 0;
    for (let i = atom.length - 1; i >= 0; i--) {
      n = (n << 8) | atom[i];
    }
    if (n > maxValue) {
      throw new DecodeError(`enum discriminant ${n} exceeds maxValue=${maxValue}`);
    }
    return n;
  }

  /**
   * Assert the cursor reached the end. Codegen calls this at the
   * bottom of every emitted ledger decoder so a descriptor /
   * on-chain mismatch surfaces immediately.
   */
  finish(): void {
    if (this.pos < this.atoms.length) {
      throw new DecodeError(
        `atom cursor finished with ${this.atoms.length - this.pos} atoms unconsumed (pos=${this.pos}, total=${this.atoms.length})`,
      );
    }
  }
}
