import { describe, it, expect } from 'bun:test';
import { resolve } from 'path';
import { readFileSync } from 'fs';

import {
  ContractProvidersBuilder,
  FinalizedTx,
  InMemoryPrivateStateProvider,
  MidnightProvider,
  ProofProvider,
  ProvenTx,
  RuntimeIrHandle,
  TxStatus,
  UnprovenTx,
  WalletProvider,
  ttlOneHourSecs,
  txStatusIsSuccess,
  version,
} from '../index';

const counterFixture = resolve(
  __dirname,
  '..',
  '..',
  '..',
  'crates',
  'runtime-ir',
  'tests',
  'fixtures',
  'counter.cbor',
);

// =============================================================================
// Smoke tests — exercise the @moonproof/native-runtime surface against a
// known runtime-ir.cbor fixture. The harness assumes `bun run build:debug`
// has produced the .node + index.* files in the package root.
// =============================================================================

describe('@moonproof/native-runtime', () => {
  describe('package metadata', () => {
    it('exports a version string', () => {
      const v = version();
      expect(typeof v).toBe('string');
      expect(v.length).toBeGreaterThan(0);
    });
  });

  describe('RuntimeIrHandle introspection on counter.cbor', () => {
    it('parses from path', () => {
      const ir = RuntimeIrHandle.fromPath(counterFixture);
      expect(ir).toBeDefined();
    });

    it('parses from CBOR buffer', () => {
      const bytes = readFileSync(counterFixture);
      const ir = RuntimeIrHandle.fromCbor(bytes);
      expect(ir).toBeDefined();
    });

    it('exposes circuit names + ledger fields + contract metadata', () => {
      const ir = RuntimeIrHandle.fromPath(counterFixture);
      expect(ir.circuitNames()).toEqual(['increment']);
      expect(ir.witnessNames()).toEqual([]);
      expect(ir.ledgerFieldNames()).toEqual(['round']);

      const meta = ir.contractMetadata();
      expect(meta.circuitCount).toBe(1);
      expect(meta.witnessCount).toBe(0);
      expect(meta.ledgerFieldCount).toBe(1);
      expect(typeof meta.compilerVersion).toBe('string');
    });

    it('returns a typed circuit signature for `increment`', () => {
      const ir = RuntimeIrHandle.fromPath(counterFixture);
      const sigs = ir.circuitSignatures();
      expect(sigs).toHaveLength(1);
      const inc = sigs[0];
      expect(inc.name).toBe('increment');
      expect(inc.exported).toBe(true);
      expect(inc.proof).toBe(true);
      expect(inc.arguments).toEqual([]);
      // `resultTypeJson` rides as JSON — Tuple<>.
      const resultType = JSON.parse(inc.resultTypeJson);
      expect(resultType['type-name']).toBe('Tuple');
    });

    it('exposes ledger field metadata', () => {
      const ir = RuntimeIrHandle.fromPath(counterFixture);
      const fields = ir.ledgerFields();
      expect(fields).toHaveLength(1);
      expect(fields[0].name).toBe('round');
      expect(fields[0].exported).toBe(true);
    });
  });

  describe('Status enums', () => {
    it('TxStatus.SucceedEntirely tagged as success', () => {
      expect(txStatusIsSuccess(TxStatus.SucceedEntirely)).toBe(true);
      expect(txStatusIsSuccess(TxStatus.FailEntirely)).toBe(false);
      expect(txStatusIsSuccess(TxStatus.FailFallible)).toBe(false);
    });
  });

  describe('Provider builder', () => {
    it('rejects build() with empty slots and surfaces a typed MissingSlot code', () => {
      const builder = new ContractProvidersBuilder();
      try {
        builder.build();
        throw new Error('expected build() to throw');
      } catch (e: any) {
        expect(e.code).toBe('MissingSlot');
        const payload = JSON.parse(e.message);
        expect(payload.slot).toBe('private_state');
      }
    });

    it('lets the builder chain via Reference<Self> setter returns', () => {
      const builder = new ContractProvidersBuilder();
      const psp = InMemoryPrivateStateProvider.new();
      // `useInMemoryPrivateState` returns the same builder so chained
      // `useX()` calls assemble the bundle in one expression.
      const same = builder.useInMemoryPrivateState(psp);
      expect(same).toBeDefined();
      // Build still throws — `private_state` is filled but the next
      // missing slot is `public_data`.
      try {
        same.build();
        throw new Error('expected build() to throw');
      } catch (e: any) {
        expect(e.code).toBe('MissingSlot');
        expect(JSON.parse(e.message).slot).toBe('public_data');
      }
    });
  });

  describe('Maintenance utility helpers', () => {
    it('ttlOneHourSecs is exactly +3600 seconds', () => {
      const ttl = ttlOneHourSecs(1_000_000);
      expect(ttl).toBe(1_000_000 + 3600);
    });
  });

  describe('Typed transaction phase handles (RFC 0006 Phase 1)', () => {
    it('UnprovenTx.fromBytes rejects malformed input', () => {
      expect(() => UnprovenTx.fromBytes(Buffer.from([0x00, 0x01, 0x02])))
        .toThrow();
    });

    it('ProvenTx.fromBytes rejects malformed input', () => {
      expect(() => ProvenTx.fromBytes(Buffer.from([0xff])))
        .toThrow();
    });

    it('FinalizedTx.fromBytes rejects malformed input', () => {
      expect(() => FinalizedTx.fromBytes(Buffer.from([])))
        .toThrow();
    });

    it('ProofProvider, WalletProvider, MidnightProvider construct with typed-handle callbacks', () => {
      // Compile-time + smoke check that the typed-handle callback
      // signatures wire through. The callbacks receive class instances
      // (UnprovenTx, ProvenTx, FinalizedTx) and return class instances
      // (ProvenTx, FinalizedTx) or strings.
      const proof = new ProofProvider(async (_unproven, _ttl) => {
        // Host would call _unproven.toBytes() here, run the prover,
        // then return ProvenTx.fromBytes(provenBytes).
        throw new Error('prove_tx not exercised in this smoke test');
      });
      expect(proof).toBeDefined();

      const coinKey = Buffer.alloc(32);
      const encKey = Buffer.alloc(32);
      const wallet = new WalletProvider(coinKey, encKey, async (_proven, _ttl) => {
        throw new Error('balance_tx not exercised in this smoke test');
      });
      expect(wallet).toBeDefined();

      const midnight = new MidnightProvider(async (_finalized) => {
        throw new Error('submit_tx not exercised in this smoke test');
      });
      expect(midnight).toBeDefined();
    });
  });
});
