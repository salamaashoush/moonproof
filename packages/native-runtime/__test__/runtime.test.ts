import { describe, it, expect } from 'bun:test';
import { resolve } from 'path';
import { readFileSync } from 'fs';

import {
  ContractProvidersBuilder,
  FinalizedTx,
  MidnightProvider,
  PrivateStateProvider,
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

    it('chains via with* setters that return the same builder', () => {
      const builder = new ContractProvidersBuilder();
      // PrivateStateProvider.inMemory() is the in-memory factory;
      // withPrivateState() returns the same builder so calls chain.
      const same = builder.withPrivateState(PrivateStateProvider.inMemory());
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

  describe('Typed transaction phase handles ', () => {
    it('UnprovenTx.fromBytes rejects malformed input', () => {
      expect(() => UnprovenTx.fromBytes(Buffer.fromDelegate([0x00, 0x01, 0x02])))
        .toThrow();
    });

    it('ProvenTx.fromBytes rejects malformed input', () => {
      expect(() => ProvenTx.fromBytes(Buffer.fromDelegate([0xff])))
        .toThrow();
    });

    it('FinalizedTx.fromBytes rejects malformed input', () => {
      expect(() => FinalizedTx.fromBytes(Buffer.fromDelegate([])))
        .toThrow();
    });

    it('ProofProvider, WalletProvider, MidnightProvider host-callback factories wire through', () => {
      // Compile-time + smoke check that the typed-handle callback
      // signatures wire through. The callbacks receive class instances
      // (UnprovenTx, ProvenTx, FinalizedTx) and return class instances
      // (ProvenTx, FinalizedTx) or strings.
      const proof = ProofProvider.fromDelegate(async (_unproven, _ttl) => {
        // Host would call _unproven.toBytes() here, run the prover,
        // then return ProvenTx.fromBytes(provenBytes).
        throw new Error('prove_tx not exercised in this smoke test');
      });
      expect(proof).toBeDefined();

      const coinKey = Buffer.alloc(32);
      const encKey = Buffer.alloc(32);
      const wallet = WalletProvider.fromDelegate(coinKey, encKey, async (_proven, _ttl) => {
        throw new Error('balance_tx not exercised in this smoke test');
      });
      expect(wallet).toBeDefined();

      const midnight = MidnightProvider.fromDelegate(async (_finalized) => {
        throw new Error('submit_tx not exercised in this smoke test');
      });
      expect(midnight).toBeDefined();
    });

    it('built-in factories produce usable Provider instances', () => {
      // Stateless wallet with all-zero keys.
      const wallet = WalletProvider.statelessZeroKeys();
      expect(wallet).toBeDefined();
      // In-memory private-state.
      const psp = PrivateStateProvider.inMemory();
      expect(psp).toBeDefined();
    });
  });
});
