import { describe, it, expect, beforeAll } from 'bun:test';
import { readFileSync } from 'fs';
import { join } from 'path';
import { MoonproofProver, initTracing } from '../index.js';

const fixturesDir = join(__dirname, 'fixtures');

// Compact compiler ZKIR v2 — uses ops like constrain_bits, persistent_hash, etc.
const compactZkir = readFileSync(join(fixturesDir, 'isTrusted.zkir'), 'utf-8');

describe('MoonproofProver', () => {
  let prover: MoonproofProver;

  beforeAll(() => {
    initTracing('warn');
    prover = new MoonproofProver();
  });

  // =========================================================================
  // Native binary loading & instantiation
  // =========================================================================

  describe('instantiation', () => {
    it('should load the native binary and construct', () => {
      const p = new MoonproofProver();
      expect(p).toBeDefined();
      expect(p).toBeInstanceOf(MoonproofProver);
    });
  });

  // =========================================================================
  // ZKIR parsing — Compact compiler output (ZKIR v2)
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

    it('parses Compact ZKIR v2 format and returns k', () => {
      const k = prover.getCircuitK(compactZkir);
      expect(k).toBeGreaterThanOrEqual(10);
      expect(k).toBeLessThanOrEqual(25);
    });

    it('returns circuit info from Compact ZKIR v2', () => {
      const info = prover.getCircuitInfo(compactZkir);
      expect(info.k).toBeGreaterThanOrEqual(10);
      expect(info.rows).toBeGreaterThan(0);
    });
  });

  // =========================================================================
  // Prove/verify (requires binary protocol with ProofPreimage)
  // =========================================================================

  describe('binary protocol', () => {
    it('rejects invalid binary in prove', async () => {
      const buf = Buffer.from([0x00, 0x01, 0x02]);
      await expect(prover.prove(buf)).rejects.toThrow();
    });

    it('rejects invalid binary in check', async () => {
      const buf = Buffer.from([0x00, 0x01, 0x02]);
      await expect(prover.check(buf)).rejects.toThrow();
    });

    it('rejects invalid binary in proveTx', async () => {
      const buf = Buffer.from([0x00, 0x01, 0x02]);
      await expect(prover.proveTx(buf)).rejects.toThrow('prove-tx payload');
    });
  });
});
