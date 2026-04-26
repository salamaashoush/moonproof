import { describe, it, expect } from 'bun:test';
import { resolve } from 'path';
import { readFileSync } from 'fs';

const r = require('../index.js') as typeof import('../index');

const counterFixture = resolve(
  __dirname,
  '..',
  '..',
  '..',
  'crates',
  'runtime-ir',
  'tests',
  'fixtures',
  'counter.json',
);

// =============================================================================
// Smoke tests — exercise the @moonproof/native-runtime surface against a
// known runtime-ir.json fixture. The harness assumes `bun run build:debug`
// has produced the .node + index.* files in the package root.
// =============================================================================

describe('@moonproof/native-runtime', () => {
  describe('package metadata', () => {
    it('exports a version string', () => {
      const v = r.version();
      expect(typeof v).toBe('string');
      expect(v.length).toBeGreaterThan(0);
    });
  });

  describe('RuntimeIrHandle introspection on counter.json', () => {
    it('parses from path', () => {
      const ir = r.RuntimeIrHandle.fromPath(counterFixture);
      expect(ir).toBeDefined();
    });

    it('parses from JSON string', () => {
      const json = readFileSync(counterFixture, 'utf-8');
      const ir = r.RuntimeIrHandle.fromJson(json);
      expect(ir).toBeDefined();
    });

    it('exposes circuit names + ledger fields + contract metadata', () => {
      const ir = r.RuntimeIrHandle.fromPath(counterFixture);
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
      const ir = r.RuntimeIrHandle.fromPath(counterFixture);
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
      const ir = r.RuntimeIrHandle.fromPath(counterFixture);
      const fields = ir.ledgerFields();
      expect(fields).toHaveLength(1);
      expect(fields[0].name).toBe('round');
      expect(fields[0].exported).toBe(true);
    });
  });

  describe('Status enums', () => {
    it('TxStatus.SucceedEntirely tagged as success', () => {
      expect(r.txStatusIsSuccess(r.TxStatus.SucceedEntirely)).toBe(true);
      expect(r.txStatusIsSuccess(r.TxStatus.FailEntirely)).toBe(false);
      expect(r.txStatusIsSuccess(r.TxStatus.FailFallible)).toBe(false);
    });
  });

  describe('Provider builder', () => {
    it('rejects build() with empty slots', () => {
      const builder = new r.ContractProvidersBuilder();
      expect(() => builder.build()).toThrow();
    });

    it('lets the builder accept a built-in private-state provider', () => {
      const builder = new r.ContractProvidersBuilder();
      const psp = r.InMemoryPrivateStateProvider.new();
      builder.useInMemoryPrivateState(psp);
      // Build still fails — only one slot is set — but the slot
      // assignment shouldn't throw.
      expect(() => builder.build()).toThrow();
    });
  });

  describe('Maintenance utility helpers', () => {
    it('ttlOneHourSecs is exactly +3600 seconds', () => {
      const ttl = r.ttlOneHourSecs(1_000_000);
      expect(ttl).toBe(1_000_000 + 3600);
    });
  });
});
