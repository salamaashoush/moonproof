/**
 * Typed view wrappers around the JSON snapshots produced by
 * `runtime::ledger` for the multi-element storage shapes
 * (Map / Set / List / MerkleTree / HistoricMerkleTree).
 *
 * Mirrors the per-shape op-class methods that compactc's TS ledger
 * emission exposes
 * (`compact/compiler/typescript-passes.ss:935-1028`) — `lookup`,
 * `member`, `size`, `isEmpty`, `head`, `length`, `root`,
 * `checkRoot`, etc.
 *
 * Owned snapshots: no on-chain re-query inside view methods.
 * Codegen emits one async ledger-reader per field that fetches a
 * fresh snapshot; each call returns a view reflecting the chain
 * head at fetch time.
 */

import {
  DecodeError,
  decodeArray,
  decodeObject,
  decodeString,
  objectField,
} from "./decode.js";

/** Typed wrapper over a `Map<K, V>` ledger snapshot. */
export class CompactMap<K, V> implements Iterable<[K, V]> {
  private readonly inner: Map<K, V>;

  constructor(entries: Iterable<[K, V]>) {
    this.inner = new Map(entries);
  }

  lookup(k: K): V | undefined {
    return this.inner.get(k);
  }
  member(k: K): boolean {
    return this.inner.has(k);
  }
  size(): bigint {
    return BigInt(this.inner.size);
  }
  isEmpty(): boolean {
    return this.inner.size === 0;
  }
  *[Symbol.iterator](): IterableIterator<[K, V]> {
    yield* this.inner;
  }
  entries(): IterableIterator<[K, V]> {
    return this.inner.entries();
  }
  keys(): IterableIterator<K> {
    return this.inner.keys();
  }
  values(): IterableIterator<V> {
    return this.inner.values();
  }
}

/** Typed wrapper over a `Set<T>` snapshot. */
export class CompactSet<T> implements Iterable<T> {
  private readonly inner: Set<T>;

  constructor(elements: Iterable<T>) {
    this.inner = new Set(elements);
  }

  member(t: T): boolean {
    return this.inner.has(t);
  }
  size(): bigint {
    return BigInt(this.inner.size);
  }
  isEmpty(): boolean {
    return this.inner.size === 0;
  }
  *[Symbol.iterator](): IterableIterator<T> {
    yield* this.inner;
  }
}

/**
 * Typed wrapper over a `List<T>` snapshot. Compact lists are
 * bounded (≤ 16 entries on the wire); the methods mirror midnight-
 * js's interface — `head`, `isEmpty`, `length`, plus iteration.
 */
export class CompactList<T> implements Iterable<T> {
  constructor(private readonly inner: readonly T[]) {}

  head(): T | undefined {
    return this.inner[0];
  }
  isEmpty(): boolean {
    return this.inner.length === 0;
  }
  length(): bigint {
    return BigInt(this.inner.length);
  }
  *[Symbol.iterator](): IterableIterator<T> {
    yield* this.inner;
  }
  toArray(): T[] {
    return [...this.inner];
  }
}

/**
 * Summary view of a `MerkleTree<depth, T>` ledger field. The full
 * tree is rarely useful at the read boundary; the runtime helper
 * returns `{ root, height }` and we surface it as a typed object.
 */
export interface CompactMerkleTreeView {
  /** Hex root digest. Empty string when the tree has no leaves. */
  root(): string;
  /** Tree depth at the time of the read. */
  height(): number;
  /**
   * Mirrors midnight-js's `MerkleTree.isFull()`. Without the full
   * tree state this can't be definitive — surfaces as `false`.
   * Callers needing a definitive answer pull the full ledger state
   * and inspect it directly.
   */
  isFull(): boolean;
}

class CompactMerkleTreeViewImpl implements CompactMerkleTreeView {
  constructor(
    private readonly _root: string,
    private readonly _height: number,
  ) {}

  root(): string {
    return this._root;
  }
  height(): number {
    return this._height;
  }
  isFull(): boolean {
    return false;
  }
}

/** Summary view of a `HistoricMerkleTree<depth, T>` field. */
export interface CompactHistoricMerkleTreeView {
  /** Live tree at the time of the read. */
  live(): CompactMerkleTreeView;
  /** Bounded history window of prior roots. */
  history(): readonly CompactMerkleTreeView[];
  /**
   * Mirrors `HistoricMerkleTree.checkRoot(r)` — true when `root`
   * equals the live root or appears anywhere in the history window.
   */
  checkRoot(root: string): boolean;
}

class CompactHistoricMerkleTreeViewImpl implements CompactHistoricMerkleTreeView {
  constructor(
    private readonly _live: CompactMerkleTreeView,
    private readonly _history: readonly CompactMerkleTreeView[],
  ) {}

  live(): CompactMerkleTreeView {
    return this._live;
  }
  history(): readonly CompactMerkleTreeView[] {
    return this._history;
  }
  checkRoot(root: string): boolean {
    if (this._live.root() === root) return true;
    return this._history.some((h) => h.root() === root);
  }
}

/** Decode the runtime's `read_merkle_tree_field` JSON into the typed view. */
export function decodeMerkleTreeView(v: unknown): CompactMerkleTreeView {
  const obj = decodeObject(v);
  const root = decodeString(objectField(obj, "root"));
  const heightRaw = objectField(obj, "height");
  if (typeof heightRaw !== "number" || !Number.isInteger(heightRaw) || heightRaw < 0) {
    throw new DecodeError(`MerkleTree height must be a non-negative integer, got ${heightRaw}`);
  }
  return new CompactMerkleTreeViewImpl(root, heightRaw);
}

/** Decode the runtime's `read_historic_merkle_tree_field` JSON into the typed view. */
export function decodeHistoricMerkleTreeView(v: unknown): CompactHistoricMerkleTreeView {
  const obj = decodeObject(v);
  const live = decodeMerkleTreeView(objectField(obj, "live"));
  const history = decodeArray(objectField(obj, "history"), decodeMerkleTreeView);
  return new CompactHistoricMerkleTreeViewImpl(live, history);
}
