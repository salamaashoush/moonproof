import { describe, it, expect, beforeAll } from 'bun:test';
import { readFileSync, existsSync } from 'fs';
import { join, resolve } from 'path';
import { MidnightProver, initTracing } from '../index.js';

const fixturesDir = join(__dirname, 'fixtures');
const srsDir = resolve(__dirname, '../../../srs');

// Compact compiler ZKIR — uses v2 ops like constrain_bits, persistent_hash, etc.
const compactZkir = readFileSync(join(fixturesDir, 'isTrusted.zkir'), 'utf-8');

const hasSrs = existsSync(join(srsDir, 'bls_filecoin_2p19'))
  || existsSync(join(srsDir, 'bls_filecoin_2p10'));

describe('MidnightProver', () => {
  let prover: MidnightProver;

  beforeAll(() => {
    initTracing('warn');
    prover = new MidnightProver(srsDir);
  });

  // =========================================================================
  // Native binary loading & instantiation
  // =========================================================================

  describe('instantiation', () => {
    it('should load the native binary and construct with explicit SRS dir', () => {
      const p = new MidnightProver(srsDir);
      expect(p).toBeDefined();
      expect(p).toBeInstanceOf(MidnightProver);
    });

    it('should construct with null (defaults to SRS_DIR env or ./srs)', () => {
      const p = new MidnightProver(null);
      expect(p).toBeDefined();
    });

    it('should construct with no arguments', () => {
      const p = new MidnightProver();
      expect(p).toBeDefined();
    });
  });

  // =========================================================================
  // SRS cache management
  // =========================================================================

  describe('SRS cache', () => {
    it('returns false for unloaded k values', () => {
      expect(prover.isSrsCached(10)).toBe(false);
      expect(prover.isSrsCached(15)).toBe(false);
      expect(prover.isSrsCached(19)).toBe(false);
    });

    if (hasSrs) {
      it('preloadSrs loads and caches SRS parameters', () => {
        prover.preloadSrs([10]);
        expect(prover.isSrsCached(10)).toBe(true);
      });
    } else {
      it('preloadSrs throws when SRS files are missing', () => {
        expect(() => prover.preloadSrs([10])).toThrow(/SRS/i);
      });
    }
  });

  // =========================================================================
  // ZKIR parsing — Compact compiler output
  // =========================================================================

  describe('ZKIR parsing', () => {
    it('rejects invalid JSON', () => {
      expect(() => prover.getCircuitK('not json at all')).toThrow();
    });

    it('rejects empty object', () => {
      expect(() => prover.getCircuitK('{}')).toThrow();
    });

    it('rejects empty string', () => {
      expect(() => prover.getCircuitK('')).toThrow();
    });

    // The Compact compiler (v0.29) outputs ZKIR v2 with ops like constrain_bits,
    // persistent_hash, cond_select, pi_skip. The midnight-zk library (branch: next)
    // expects a different ISA: load, publish, assert_equal, add, sub, mul, etc.
    //
    // This will fail until either:
    // 1. midnight-zk is updated to support Compact's ZKIR v2 ops, or
    // 2. A translation layer is added between Compact ZKIR and midnight-zk ZKIR
    it('reports Compact ZKIR v2 format incompatibility', () => {
      expect(() => prover.getCircuitK(compactZkir)).toThrow(/constrain_bits/);
    });
  });

  // =========================================================================
  // Prove/verify error handling
  // =========================================================================

  describe('prove error handling', () => {
    it('rejects invalid ZKIR in prove', async () => {
      await expect(prover.prove('{}', '{}')).rejects.toThrow();
    });

    it('rejects invalid ZKIR in verify', async () => {
      await expect(prover.verify('{}', '{}', 'deadbeef')).rejects.toThrow();
    });

    it('rejects invalid ZKIR in setupVk', async () => {
      await expect(prover.setupVk('{}')).rejects.toThrow();
    });
  });

  // =========================================================================
  // Full prove/verify cycle (requires SRS + compatible ZKIR)
  // =========================================================================

  const describeFull = hasSrs ? describe : describe.skip;

  describeFull('full prove/verify cycle (with SRS)', () => {
    // NOTE: These tests are skipped until we have a ZKIR fixture compatible
    // with midnight-zk's ZkirRelation format. The Compact compiler ZKIR uses
    // a different instruction set.

    it.todo('should generate a proof from a compatible ZKIR circuit');
    it.todo('should verify a valid proof');
    it.todo('should reject a tampered proof');
    it.todo('should setup a verifying key');
  });
});
