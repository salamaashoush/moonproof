import { describe, it, expect } from 'bun:test';

const i = require('../index.js') as typeof import('../index');

// =============================================================================
// Smoke tests — exercise the @moonproof/native-indexer surface against
// the already-built native binary. The harness assumes `bun run
// build:debug` has produced the .node + index.* files in the package
// root.
//
// These are purely structural — no network calls, no live indexer.
// Hosts that need full integration tests run them against a
// docker-compose harness via scripts/start-local-dev.sh.
// =============================================================================

describe('@moonproof/native-indexer', () => {
  describe('package metadata', () => {
    it('exports a version string', () => {
      const v = i.version();
      expect(typeof v).toBe('string');
      expect(v.length).toBeGreaterThan(0);
    });
  });

  describe('IndexerClient constructor', () => {
    it('accepts a GraphQL endpoint URL', () => {
      const client = new i.IndexerClient('http://example.com/api/v3/graphql');
      expect(client).toBeDefined();
      // A handful of HTTP methods should be available — just check the
      // shape, not the behavior. No live calls.
      expect(typeof client.blockTip).toBe('function');
      expect(typeof client.blockByHeight).toBe('function');
      expect(typeof client.blockByHash).toBe('function');
      expect(typeof client.contractActionLatest).toBe('function');
    });

    it('accepts a bare host URL', () => {
      const client = new i.IndexerClient('http://example.com');
      expect(client).toBeDefined();
    });
  });

  describe('subscription factory functions', () => {
    const factories = [
      'openBlockSubscription',
      'openContractActionSubscription',
      'openDustGenerationsSubscription',
      'openDustLedgerEventSubscription',
      'openDustNullifierSubscription',
      'openShieldedNullifierSubscription',
      'openShieldedTxSubscription',
      'openUnshieldedTxSubscription',
      'openZswapLedgerEventSubscription',
    ] as const;

    for (const name of factories) {
      it(`exports ${name}`, () => {
        expect(typeof (i as any)[name]).toBe('function');
      });
    }
  });

  describe('subscription stream classes', () => {
    const streams = [
      'BlockStream',
      'ContractActionStream',
      'DustGenerationsStream',
      'DustLedgerEventStream',
      'DustNullifierStream',
      'ShieldedNullifierStream',
      'ShieldedTxStream',
      'UnshieldedTxStream',
      'ZswapLedgerEventStream',
    ] as const;

    for (const name of streams) {
      it(`exports the ${name} class`, () => {
        expect(typeof (i as any)[name]).toBe('function');
      });
    }
  });
});
