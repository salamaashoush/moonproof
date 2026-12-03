---
title: Dart & Flutter SDK
description: Build and test Midnight contracts in Dart and Flutter with moonproof_sdk (powered by flutter_rust_bridge), ergonomic simulator testing, pure-Dart assertion helpers, invariant fuzzing, and mobile wallet integration.
---

# Dart & Flutter SDK

`moonproof_sdk` (`crates/flutter-sdk`) brings Moonproof's full Rust runtime — in-process simulator, live ZKIR v3.2 verification, layered witnesses, state diffs, static privacy auditing, 5D profiling, stateful invariant fuzzing, local Halo2 proving, BIP39/HD wallet derivation, encrypted keystore, and live GraphQL indexer streams — to Dart and Flutter apps via **`flutter_rust_bridge` v2**.

## Setup & Codegen

Generate strongly typed Dart contract clients (extending `MoonproofContractHandle`) from your compiled `contract.mpir` (`MoonIr`):

```bash title="Terminal"
moonproof codegen --lang dart --out apps/flutter/lib/contracts
```

Add `moonproof_sdk` to your `pubspec.yaml`:

```yaml title="pubspec.yaml"
dependencies:
  moonproof_sdk:
    path: ../../crates/flutter-sdk
```

Initialize the native bridge once before opening a simulator or connecting to a network:

```dart title="lib/main.dart"
import 'package:moonproof_sdk/moonproof_sdk.dart';

Future<void> main() async {
  // Automatically locates the bundled library or `MOONPROOF_FLUTTER_SDK_LIB`.
  await MoonproofSdk.init();
}
```

## Simulator Testing in Pure Dart

Use `MoonproofSdk.simulatorStandalone()` to run fast in-process contract tests in pure Dart (`dart test`) without requiring a `moonproof.toml` file on disk, or `MoonproofSdk.simulator()` inside a Moonproof workspace.

Every codegen-emitted `<Contract>Handle extends MoonproofContractHandle` automatically exposes `setWitness`, `withWitness`, `txWithDiff`, `audit`, `assertPrivacyClean`, and the rest of the simulator testing surface when importing `package:moonproof_sdk/moonproof_sdk.dart`.

### Live ZKIR v3.2 Verification, Witnesses, Diffs, Audit & Cheatcodes

```dart title="test/simulator_test.dart"
import 'package:moonproof_sdk/moonproof_sdk.dart';
import 'package:test/test.dart';

void main() {
  setUpAll(() async {
    await MoonproofSdk.init();
  });

  test('ZKIR v3.2, layered witnesses, state diffs, privacy audit & cheatcodes', () async {
    final chain = MoonproofSdk.simulatorStandalone();
    chain.setZkirCheck(true);

    final adderArt = MoonproofSdk.loadArtifact('managed/adder');
    final counterArt = MoonproofSdk.loadArtifact('managed/counter');
    final registryArt = MoonproofSdk.loadArtifact('managed/registry');

    // 1. Live ZKIR v3.2 verification on circuit calls
    final adder = await chain.deployArtifact(adderArt);
    final receipt = await adder.tx('add', [5]);
    final reports = expectZkirPassed(receipt);
    expect(reports.first.circuit, 'add');
    expect(reports.first.k, greaterThan(0));

    // 2. Layered dynamic witnesses with scoped rollback (`withWitness`)
    final registry = await chain.deployArtifact(registryArt);
    await registry.setWitness('localCount', 42);
    final scoped = await registry.withWitness({'localCount': 777}, () async {
      final res = await registry.call('incrementBy', [const MoonproofInt('1')]);
      final calls = await registry.witnessCalls();
      expect(calls.last.observedValue.toNative(), BigInt.from(777));
      return res.toNative();
    });
    expect(scoped, BigInt.from(777));

    // Scripted FIFO sequence + witness snapshot/revert
    await registry.setWitnessSequence('localCount', [10, 20, 30]);
    final wSnap = await registry.snapshotWitnesses();
    await registry.call('incrementBy', [const MoonproofInt('1')]);
    await registry.revertWitnesses(wSnap);

    // 3. Structured state diffs (`txWithDiff`, `diffSince`, `inspectAllLedgers`)
    final baseline = await chain.snapshot();
    final counter = await chain.deployArtifact(counterArt);
    final txDiff = await counter.txWithDiff('increment', []);
    expectStateChanged(txDiff, field: 'round');
    expect(txDiff.diffs.first.changes.first.after, '1');

    final since = await chain.diffSince(baseline);
    expect(since.any((d) => d.contractName == 'counter'), isTrue);

    final ledgers = await chain.inspectAllLedgers();
    final counterLedger = ledgers.firstWhere((l) => l.contractName == 'counter');
    expect(counterLedger.nativeFields['round'], BigInt.one);

    // 4. Static MP001-MP005 privacy audit
    expect((await counter.audit()).clean, isTrue);
    await counter.assertPrivacyClean();
    await expectPrivacyClean(counter);

    // 5. Cheatcodes (`warp`, `deal`, `prank`, `withPrank`, `withSnapshot`) & 5D profiler
    final bob = chain.account('bob');
    final bobHolder = chain.holderForAccount('bob');
    await chain.deal(bobHolder, BigInt.from(500));
    await chain.warp((await chain.now()) + BigInt.from(3600));

    await chain.withPrank(bob, () async {
      // Executes with `bob` as the caller; always calls `stopPrank()` in `finally`.
    });

    await chain.withSnapshot(() async {
      await counter.call('increment');
      expect((await counter.read('round')).toNative(), BigInt.two);
    });
    expect((await counter.read('round')).toNative(), BigInt.one);

    // 5D profiler Markdown table, JSON, and reset
    print(await chain.profilerTable());
    await chain.resetProfiler();
  });
}
```

### Stateful Invariant Fuzzing (Cascade & Fluent Styles)

`chain.invariants()` returns an `InvariantSuite` backed by Moonproof's Rust delta-debugging pull-stepper. It supports both idiomatic Dart cascades (`..action(..)..invariant(..)`) and fluent chaining (`.action(..).invariant(..)`):

```dart title="test/invariants_test.dart"
import 'package:moonproof_sdk/moonproof_sdk.dart';
import 'package:test/test.dart';

void main() {
  test('stateful invariant fuzzing with cascade syntax', () async {
    final chain = MoonproofSdk.simulatorStandalone();
    final counter = await chain.deployArtifact(MoonproofSdk.loadArtifact('managed/counter'));

    // Dart cascade style (`..action`, `..invariant`)
    final report = await (chain.invariants()
          ..action('inc', (seed) async {
            await counter.call('increment');
            return 'increment(seed=$seed)';
          }, weight: 3)
          ..action('expected_revert', (seed) async {
            throw StateError('expected revert ignored by fuzzer');
          }, weight: 1)
          ..invariant('round_non_negative', () async {
            final round = (await counter.read('round')).toNative() as BigInt;
            return round >= BigInt.zero;
          }))
        .run(runs: 16, depth: 8, seed: 42, shrinkBudget: 64);

    expectInvariantsHold(report);
    // Chain is automatically restored to its initial snapshot after the campaign.
    expect((await counter.read('round')).toNative(), BigInt.zero);
  });
}
```

You can also call `.assertHolds(runs: 16, depth: 8, seed: 42)` on `InvariantSuite` to run and throw a `StateError` containing the shrunk minimal counterexample and structured `stateDiffs` on violation.

### Pure-Dart Test Assertion Helpers

All assertion helpers ship inside `package:moonproof_sdk/moonproof_sdk.dart` with zero Flutter widget dependencies and throw `MoonproofAssertionError` with formatted diagnostics on failure:

| Helper | Accepted Targets | Assertion |
| --- | --- | --- |
| `expectPrivacyClean(target)` | `MoonproofContract`, `MoonproofContractHandle`, `MoonproofArtifact`, `Artifact`, `StaticAuditReportDto` | Static `MP001`–`MP005` audit passed with zero medium/high findings. |
| `expectZkirPassed(target, {minReports = 1})` | `MoonproofReceipt`, `MoonproofCallWithDiff`, `Receipt`, `CallWithDiffDto`, `List<ZkirCheckReportDto>` | At least `minReports` ZKIR v3.2 verification frames ran and passed with positive `k` and `instructionCount`. |
| `expectInvariantsHold(report)` | `InvariantReportDto` | Campaign passed with zero invariant violations (otherwise prints shrunk counterexample + `stateDiffs`). |
| `expectStateChanged(target, {field})` | `MoonproofCallWithDiff`, `MoonproofReceipt`, `CallWithDiffDto`, `Receipt`, `List<ContractStateDiffDto>` | At least one non-empty state diff was produced, optionally verifying a specific ledger `field`. |

## Flutter Mobile Wallet & Live Network Integration

On iOS, Android, macOS, Linux, and Windows, Flutter apps connect directly to Midnight endpoints without needing `moonproof.toml` or CLI keystores on disk.

### BIP39 Key Management & Endpoint Connection

```dart title="lib/wallet_service.dart"
import 'package:moonproof_sdk/moonproof_sdk.dart';

Future<void> connectMobileWallet() async {
  await MoonproofSdk.init();

  // Generate and validate a 24-word BIP39 mnemonic on device.
  final mnemonic = await MoonproofSdk.generateMnemonic(words: 24);
  assert(MoonproofSdk.validateMnemonic(mnemonic));

  // Derive unshielded NIGHT, shielded, and DUST addresses.
  final addresses = await MoonproofSdk.deriveAddresses(mnemonic, network: 'preprod');
  print('Unshielded: ${addresses.unshieldedAddress}');
  print('Shielded:   ${addresses.shieldedAddress}');

  // Connect directly to Midnight indexer + node + optional proof server.
  final chain = await MoonproofSdk.connectEndpoint(
    indexerUri: 'https://indexer.preprod.midnight.network/api/v4/graphql',
    nodeWsUrl: 'wss://rpc.preprod.midnight.network',
    networkId: 'preprod',
    proofServerUrl: 'http://127.0.0.1:6300',
    walletMnemonic: mnemonic,
  );

  // Stage private witness secrets strictly in memory and wipe in `finally`.
  final witnesses = MoonproofWitnesses();
  await witnesses.withScoped({'secret_key': mySecretBytes}, () async {
    final contract = await chain.join('vault', deployedAddress, witnesses: witnesses);
    await contract.tx('deposit', [100]);
  });
}
```

### Encrypted Local Keystore, Prover & Indexer Streams

`moonproof_sdk` also re-exports the underlying Rust bridge primitives for mobile wallets:

- Encrypted keystore helpers (`keystoreCreate`, `keystoreRead`, `keystoreList`, `keystoreVerifyPassword`, `keystoreChangePassword`, `keystoreExportSeedHex`, `keystoreDelete`, and `defaultKeystoreDir`).
- On-device prover APIs (`Prover`, `zkirCircuitK`, `resolveBuiltinProvingKey`, and `nativeSendKeyLocations`).
- Live `IndexerClient` streams for blocks (`BlockStream`), contract actions (`ContractActionStream`), shielded and unshielded transactions (`ShieldedTxStream`, `UnshieldedTxStream`), and DUST ledger events (`DustLedgerEventStream`).

:::info Local Checkout Note
When running `dart test` locally against an unreleased Moonproof checkout, build the native bridge once (`cargo build -p moonproof-flutter-sdk`) or set `MOONPROOF_FLUTTER_SDK_LIB=/path/to/libmoonproof_flutter_sdk.dylib` (`.so` on Linux).
:::
