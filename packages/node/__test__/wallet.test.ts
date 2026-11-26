import { describe, it, expect } from 'bun:test';

const w = require('../index.js') as typeof import('../index');

// =============================================================================
// Smoke tests — exercise the wallet bindings against the
// already-built native binary. The harness assumes `bun run build:debug`
// has produced the .node + index.* files in the package root.
// =============================================================================

describe('wallet', () => {
  describe('package metadata', () => {
    it('exports a version string', () => {
      const v = w.version();
      expect(typeof v).toBe('string');
      expect(v.length).toBeGreaterThan(0);
    });
  });

  describe('NetworkId factories', () => {
    it('returns a tagged label for each built-in network', () => {
      expect(w.networkIdMainNet()).toEqual({ label: 'mainnet' });
      expect(w.networkIdTestNet()).toEqual({ label: 'testnet' });
      expect(w.networkIdDevNet()).toEqual({ label: 'devnet' });
      expect(w.networkIdQaNet()).toEqual({ label: 'qanet' });
      expect(w.networkIdPreview()).toEqual({ label: 'preview' });
      expect(w.networkIdPreProd()).toEqual({ label: 'preprod' });
      expect(w.networkIdUndeployed()).toEqual({ label: 'undeployed' });
    });

    it('preserves arbitrary labels via `networkIdCustom`', () => {
      expect(w.networkIdCustom('custom-label')).toEqual({ label: 'custom-label' });
    });
  });

  describe('HD derivation', () => {
    const mnemonic =
      'test test test test test test test test test test test junk';

    it('reads BIP39 mnemonics', () => {
      const hd = w.HdWallet.fromMnemonic(mnemonic);
      expect(hd).toBeDefined();
    });

    it('derives the same secret key for the same path across two wallets', () => {
      const hd1 = w.HdWallet.fromMnemonic(mnemonic);
      const hd2 = w.HdWallet.fromMnemonic(mnemonic);
      const sk1 = hd1.derive(0, 0, 0);
      const sk2 = hd2.derive(0, 0, 0);
      expect(Buffer.compare(sk1, sk2)).toBe(0);
      expect(sk1.length).toBe(32);
    });

    it('produces distinct secret keys for distinct indices', () => {
      const hd = w.HdWallet.fromMnemonic(mnemonic);
      const sk0 = hd.derive(0, 0, 0);
      const sk1 = hd.derive(0, 0, 1);
      expect(Buffer.compare(sk0, sk1)).not.toBe(0);
    });

    it('round-trips fromHexSeed deterministically', () => {
      const seed = w.genesisMintWalletSeedHex();
      expect(seed.length).toBe(64);
      const hd1 = w.HdWallet.fromHexSeed(seed);
      const hd2 = w.HdWallet.fromHexSeed(seed);
      const sk1 = hd1.derive(7, 0, 3);
      const sk2 = hd2.derive(7, 0, 3);
      expect(Buffer.compare(sk1, sk2)).toBe(0);
    });
  });

  describe('Wallet', () => {
    const network = w.networkIdMainNet();

    it('genesis() yields a stable bech32m address per network', () => {
      const fw1 = w.Wallet.genesis(network);
      const fw2 = w.Wallet.genesis(network);
      expect(fw1.bech32Address()).toBe(fw2.bech32Address());
      expect(fw1.bech32Address()).toMatch(/^mn_addr1/);
    });

    it('exposes a 32-byte owner buffer + a tagged dust public key', () => {
      const fw = w.Wallet.genesis(network);
      expect(fw.ownerBytes().length).toBe(32);
      // Dust public key rides as tagged-serialize bytes (length includes
      // the `midnight:dust-public-key:` tag prefix + payload).
      expect(fw.dustPublicKeyBytes().length).toBeGreaterThan(32);
    });
  });

  describe('amount helpers', () => {
    it('parses + checks signs correctly', () => {
      const a = w.parseAmount('123');
      expect(typeof a).toBe('string');
      expect(w.amountIsPositive(a)).toBe(true);
      expect(w.amountIsZero(a)).toBe(false);
      expect(w.amountIsNegative(a)).toBe(false);
      expect(w.amountTryToU128(a)).toBe('123');
    });

    it('handles negative + zero', () => {
      const zero = w.parseAmount('0');
      expect(w.amountIsZero(zero)).toBe(true);
      expect(w.amountIsPositive(zero)).toBe(false);

      const neg = w.parseAmount('-7');
      expect(w.amountIsNegative(neg)).toBe(true);
      expect(w.amountIsPositive(neg)).toBe(false);
      expect(w.amountTryToI128(neg)).toBe('-7');
    });

    it('round-trips checked arithmetic', () => {
      const a = w.parseAmount('10');
      const b = w.parseAmount('3');
      expect(w.amountCheckedAdd(a, b)).toBe(w.parseAmount('13'));
      expect(w.amountCheckedSub(a, b)).toBe(w.parseAmount('7'));
      expect(w.amountCheckedMul(a, b)).toBe(w.parseAmount('30'));
      expect(w.amountAbs(w.amountCheckedNeg(a))).toBe(a);
    });
  });

  describe('TransactionCostModel', () => {
    it('zero cost-model is exposed for testing', () => {
      const m = w.transactionCostModelZero();
      expect(m).toBeDefined();
    });
  });

  describe('facade sync folds', () => {
    const network = w.networkIdUndeployed();

    function emptyFacade() {
      const zswap = w.ZswapSecretKeys.fromSeed(Buffer.alloc(32, 1));
      const dustSk = w.DustSecretKey.derive(Buffer.alloc(32, 2));
      const params = w.DustParameters.new('1000', 1, 60);
      const shielded = w.ShieldedState.initEmpty(zswap, network);
      const unshielded = w.UnshieldedState.empty();
      const dust = w.DustState.initEmpty(params, dustSk, network);
      return { facade: w.FacadeState.new(shielded, unshielded, dust, network), zswap, dustSk };
    }

    it('foldUnshieldedTicks drains an empty batch and flips is_connected', () => {
      const { facade } = emptyFacade();
      const owner = w.Wallet.genesis(network).ownerBytes();
      w.foldUnshieldedTicks(facade, owner, []);
      expect(facade.progress().unshielded.isConnected).toBe(true);
    });

    it('foldUnshieldedTicks applies a progress sentinel tick', () => {
      const { facade } = emptyFacade();
      const owner = w.Wallet.genesis(network).ownerBytes();
      const tick = {
        kind: 'UnshieldedTransactionsProgress',
        status: null,
        transactionId: null,
        transactionHash: null,
        block: null,
        blockTimeSecs: null,
        createdUtxos: [],
        spentUtxos: [],
        highestTransactionId: 42,
      };
      w.foldUnshieldedTicks(facade, owner, [tick]);
      const p = facade.progress().unshielded;
      expect(p.isConnected).toBe(true);
      expect(p.highestIndex).toBe('42');
    });

    it('foldShieldedTicks drains an empty batch and flips is_connected', () => {
      const { facade, zswap } = emptyFacade();
      w.foldShieldedTicks(facade, zswap, []);
      expect(facade.progress().shielded.isConnected).toBe(true);
    });

    it('foldShieldedTicks rejects a tick that is not one', () => {
      const { facade, zswap } = emptyFacade();
      expect(() => w.foldShieldedTicks(facade, zswap, [{ kind: 'RelevantTransaction' }])).toThrow(
        'foldShieldedTicks',
      );
    });

    it('foldDustEvents drains an empty batch and flips is_connected', () => {
      const { facade, dustSk } = emptyFacade();
      const changes = w.foldDustEvents(facade, dustSk, [], 0);
      expect(changes).toEqual([]);
      expect(facade.progress().dust.isConnected).toBe(true);
    });

    it('revertFailedSegments refuses bytes that are no transaction', () => {
      const { facade } = emptyFacade();
      expect(() => w.revertFailedSegments(facade, Buffer.from([1, 2, 3]), [1])).toThrow(
        /not a finalized, proven or unproven transaction/,
      );
    });

    it('revertFailedSegments refuses a segment id the ledger cannot hold', () => {
      const { facade } = emptyFacade();
      expect(() => w.revertFailedSegments(facade, Buffer.from([1, 2, 3]), [70000])).toThrow(
        /segment id 70000/,
      );
    });
  });

  describe('ConnectedWallet', () => {
    const localdev = () => {
      const network = w.networkPreset('localdev');
      if (network === null) throw new Error('localdev preset missing');
      return network;
    };

    it('needs exactly one of a seed and a mnemonic', async () => {
      await expect(w.ConnectedWallet.open({ network: localdev() })).rejects.toThrow(
        /exactly one of seedHex and mnemonic/,
      );
      await expect(
        w.ConnectedWallet.open({ network: localdev(), seedHex: '01', mnemonic: 'abandon' }),
      ).rejects.toThrow(/exactly one of seedHex and mnemonic/);
    });
  });
});
