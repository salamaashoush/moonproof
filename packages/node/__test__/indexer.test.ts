import { describe, it, expect } from 'bun:test';

const i = require('../index.js') as typeof import('../index');

// =============================================================================
// Smoke tests — exercise the indexer bindings against
// the already-built native binary. The harness assumes `bun run
// build:debug` has produced the .node + index.* files in the package
// root.
//
// The structural tests need no network. With MOONPROOF_LIVE set and
// `moonproof dev start` running, the last block reads the local indexer.
// =============================================================================

describe('indexer', () => {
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

const INDEXER = 'http://127.0.0.1:8088/api/v4/graphql';

describe.if(Boolean(process.env.MOONPROOF_LIVE))('indexer on the local devnet', () => {
  it('answers blocks and transactions as objects', async () => {
    const client = new i.IndexerClient(INDEXER);
    const tip = await client.blockTip();
    expect(tip?.height).toBeGreaterThan(0);
    const block = await client.blockByHeight(1);
    expect(block?.parent?.height).toBe(0);
    expect(typeof block?.ledgerParameters).toBe('string');
  });

  it('streams ticks that fold straight back into a facade', async () => {
    const network = i.networkIdUndeployed();
    const genesis = i.Wallet.genesis(network);
    const stream = await i.openUnshieldedTxSubscription(INDEXER, genesis.bech32Address());
    const ticks: import('../index').UnshieldedTxRaw[] = [];
    // The indexer sends its progress first, then the wallet's history.
    for await (const tick of stream) {
      ticks.push(tick);
      if (ticks.filter((t) => t.kind === 'UnshieldedTransaction').length === 3) break;
    }
    const first = ticks.find((t) => t.kind === 'UnshieldedTransaction');
    expect(typeof first?.transactionId).toBe('number');
    expect(first?.createdUtxos.length).toBeGreaterThan(0);

    const zswap = i.ZswapSecretKeys.fromSeed(Buffer.alloc(32, 1));
    const dustSk = i.DustSecretKey.derive(Buffer.alloc(32, 2));
    const facade = i.FacadeState.new(
      i.ShieldedState.initEmpty(zswap, network),
      i.UnshieldedState.empty(),
      i.DustState.initEmpty(i.DustParameters.new('1000', 1, 60), dustSk, network),
      network,
    );
    i.foldUnshieldedTicks(facade, genesis.ownerBytes(), ticks);
    expect(facade.progress().unshielded.isConnected).toBe(true);
    expect(Number(facade.progress().unshielded.highestIndex)).toBeGreaterThan(0);
  }, 60_000);
});
