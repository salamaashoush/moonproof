import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:moonproof_sdk/moonproof_sdk.dart';
import 'package:test/test.dart';

String _findDylib() {
  final envPath = Platform.environment['MOONPROOF_FLUTTER_SDK_LIB'];
  if (envPath != null && File(envPath).existsSync()) return envPath;
  final candidates = [
    '../../target/debug/libmoonproof_flutter_sdk.dylib',
    '../../target/release/libmoonproof_flutter_sdk.dylib',
    '../../target/debug/libmoonproof_flutter_sdk.so',
    '../../target/release/libmoonproof_flutter_sdk.so',
  ];
  for (final c in candidates) {
    final f = File(c);
    if (f.existsSync()) return f.absolute.path;
  }
  throw StateError(
    'Could not find libmoonproof_flutter_sdk dylib. '
    'Run `cargo build -p moonproof-flutter-sdk` first.',
  );
}

String _fixtureDir(String name) {
  final dir = Directory('../test-fixtures/contracts/$name');
  if (!dir.existsSync()) {
    throw StateError('Missing test fixture directory: ${dir.path}');
  }
  return dir.absolute.path;
}

Uint8List _hexToBytes(String hex) {
  final clean = hex.startsWith('0x') ? hex.substring(2) : hex;
  final out = Uint8List(clean.length ~/ 2);
  for (var i = 0; i < out.length; i++) {
    out[i] = int.parse(clean.substring(i * 2, i * 2 + 2), radix: 16);
  }
  return out;
}

/// Minimal generated-style contract handle to verify
/// `MoonproofContractHandleFoundry` extension forwarding.
class _TestRegistryHandle extends MoonproofContractHandle {
  const _TestRegistryHandle(super.contract);

  Future<MoonproofValue> incrementBy(int amount) =>
      contract.call('incrementBy', [MoonproofInt(amount.toString())]);

  Future<BigInt> readRound() => readCounter('round');
}

void main() {
  setUpAll(() async {
    await MoonproofSdk.init(libraryPath: _findDylib());
  });

  // =========================================================================
  // 1. Live ZKIR v3.2 verification (single & cross-contract)
  // =========================================================================
  test('1. Live ZKIR v3.2 verification across single and cross-contract calls',
      () async {
    final chain = MoonproofSdk.simulatorStandalone();
    expect(chain.zkirCheckEnabled, isFalse);

    chain.setZkirCheck(true);
    expect(chain.zkirCheckEnabled, isTrue);

    final adderArt = MoonproofSdk.loadArtifact(_fixtureDir('adder'));
    final callerArt = MoonproofSdk.loadArtifact(_fixtureDir('adder_caller'));

    final adder = await chain.deployArtifact(adderArt);
    final caller = await chain.deployArtifact(
      callerArt,
      options: DeployOptions(
        args: {'bytes': _hexToBytes(adder.address)},
      ),
    );

    // Direct call verified with live ZKIR v3.2.
    final directReceipt = await adder.tx('add', [5]);
    final directReports = expectZkirPassed(directReceipt);
    expect(directReports.length, 1);
    expect(directReports.first.circuit, 'add');
    expect(directReports.first.passed, isTrue);
    expect(directReports.first.k, greaterThan(0));
    expect(directReports.first.instructionCount, greaterThan(BigInt.zero));

    // Cross-contract call verifies both caller and callee circuits.
    final crossReceipt = await caller.tx('add', [7]);
    final crossReports = expectZkirPassed(crossReceipt, minReports: 2);
    expect(crossReports.length, 2);
    for (final r in crossReports) {
      expect(r.circuit, 'add');
      expect(r.passed, isTrue);
      expect(r.k, greaterThan(0));
      expect(r.instructionCount, greaterThan(BigInt.zero));
    }

    // Disabling ZKIR verification leaves zkirReports empty again.
    chain.setZkirCheck(false);
    expect(chain.zkirCheckEnabled, isFalse);
    final unchecked = await adder.tx('add', [1]);
    expect(unchecked.zkirReports, isEmpty);
    expect(
      () => expectZkirPassed(unchecked),
      throwsA(isA<MoonproofAssertionError>()),
    );
  });

  // =========================================================================
  // 2. Scoped withWitness, setWitnessSequence, witnessCalls log & revert
  // =========================================================================
  test(
      '2. Layered dynamic witnesses: withWitness, setWitnessSequence, '
      'witnessCalls log & revert', () async {
    final chain = MoonproofSdk.simulatorStandalone();
    final regArt = MoonproofSdk.loadArtifact(_fixtureDir('registry'));
    final reg = await chain.deployArtifact(regArt);
    final handle = _TestRegistryHandle(reg);

    // Constant witness override
    await handle.setWitness('localCount', 42);
    expect((await handle.incrementBy(1)).toNative(), BigInt.from(42));

    // Witness override with private state update
    await handle.setWitnessWithState('localCount', 55, 99);
    expect((await handle.incrementBy(1)).toNative(), BigInt.from(55));
    expect((await reg.privateState()).toNative(), BigInt.from(99));

    // Scoped withWitness applies override inside body and reverts afterward
    final scopedVal = await handle.withWitness({'localCount': 777}, () async {
      final res = await handle.incrementBy(2);
      final callsInScope = await handle.witnessCalls();
      expect(callsInScope.last.name, 'localCount');
      expect(callsInScope.last.observedValue.toNative(), BigInt.from(777));
      return res.toNative();
    });
    expect(scopedVal, BigInt.from(777));
    // Reverted back to previous override (55)
    expect((await handle.incrementBy(1)).toNative(), BigInt.from(55));

    // Scoped withWitness still reverts even when body throws
    await expectLater(
      handle.withWitness({'localCount': 999}, () async {
        expect((await handle.incrementBy(1)).toNative(), BigInt.from(999));
        throw StateError('boom inside withWitness');
      }),
      throwsStateError,
    );
    expect((await handle.incrementBy(1)).toNative(), BigInt.from(55));

    // Witness sequence + manual snapshot/revert + log inspection
    await handle.clearWitnessLog();
    expect(await handle.witnessCalls(), isEmpty);

    await handle.setWitnessSequence('localCount', [10, 20, 30]);
    final wSnap = await handle.snapshotWitnesses();
    expect((await handle.incrementBy(1)).toNative(), BigInt.from(10));
    expect((await handle.witnessCalls()).length, 1);

    await handle.revertWitnesses(wSnap);
    expect(await handle.witnessCalls(), isEmpty);

    expect((await handle.incrementBy(1)).toNative(), BigInt.from(10));
    expect((await handle.incrementBy(1)).toNative(), BigInt.from(20));
    expect((await handle.incrementBy(1)).toNative(), BigInt.from(30));

    final seqCalls = await handle.witnessCalls();
    expect(
      seqCalls.map((c) => c.observedValue.toNative()).toList(),
      [BigInt.from(10), BigInt.from(20), BigInt.from(30)],
    );

    await handle.clearWitnessLog();
    expect(await handle.witnessCalls(), isEmpty);

    await handle.removeWitness('localCount');
    await handle.clearWitnesses();
  });

  // =========================================================================
  // 3. txWithDiff / callWithDiff + diffSince + inspectAllLedgers
  // =========================================================================
  test('3. Structured state diffs via txWithDiff, callWithDiff, diffSince & '
      'inspectAllLedgers', () async {
    final chain = MoonproofSdk.simulatorStandalone();
    final counterArt = MoonproofSdk.loadArtifact(_fixtureDir('counter'));
    final adderArt = MoonproofSdk.loadArtifact(_fixtureDir('adder'));

    final counter = await chain.deployArtifact(counterArt);
    final adder = await chain.deployArtifact(adderArt);

    final snap = await chain.snapshot();

    final txDiff = await counter.txWithDiff('increment', []);
    expectStateChanged(txDiff, field: 'round');
    expect(txDiff.diffs.length, 1);
    expect(txDiff.diffs.first.contractName, 'counter');
    expect(txDiff.diffs.first.isEmpty, isFalse);
    expect(txDiff.diffs.first.pretty, isNotEmpty);
    final roundChange = txDiff.diffs.first.changes.first;
    expect(roundChange.field, 'round');
    expect(roundChange.kind, 'modified');
    expect(roundChange.before, '0');
    expect(roundChange.after, '1');
    expect(txDiff.receipt.stateDiffs.length, txDiff.diffs.length);
    expect(txDiff.receipt.stateDiffs.first.contractName,
        txDiff.diffs.first.contractName);
    expect(txDiff.receipt.stateDiffs.first.changes, txDiff.diffs.first.changes);
    expect(txDiff.receipt.stateDiffs.first.pretty, txDiff.diffs.first.pretty);

    final bob = chain.account('bob');
    final addDiff = await adder.callWithDiff('add', [5], caller: bob);
    expect(addDiff.diffs, isNotEmpty);
    expect(addDiff.diffs.first.contractName, 'adder');

    final since = await chain.diffSince(snap);
    expect(since.length, 2);
    final counterSince =
        since.firstWhere((d) => d.contractName == 'counter');
    expect(counterSince.changes.first.after, '1');

    final ledgers = await chain.inspectAllLedgers();
    expect(ledgers.length, 2);
    final counterLedger =
        ledgers.firstWhere((l) => l.contractName == 'counter');
    expect(counterLedger.nativeFields['round'], BigInt.one);
  });

  // =========================================================================
  // 4. Static privacy audit (clean vs leaky MP001)
  // =========================================================================
  test('4. Static privacy audit passes clean contracts and catches leaky MP001',
      () async {
    final chain = MoonproofSdk.simulatorStandalone();

    // Clean contract: counter (and pact_shielded_vault if present)
    final counterArt = MoonproofSdk.loadArtifact(_fixtureDir('counter'));
    final cleanArtReport = counterArt.staticAudit();
    expect(cleanArtReport.contractName, 'counter');
    expect(cleanArtReport.clean, isTrue);
    expect(cleanArtReport.findings, isEmpty);
    expect(cleanArtReport.pretty, contains('[PASS]'));
    expect(counterArt.assertPrivacyClean().clean, isTrue);
    await expectPrivacyClean(counterArt);

    final counter = await chain.deployArtifact(counterArt);
    expect((await counter.audit()).clean, isTrue);
    expect((await counter.assertPrivacyClean()).clean, isTrue);
    await expectPrivacyClean(counter);

    // Also test shielded_vault fixture if available
    final vaultFile =
        File('../zkir-compiler/tests/fixtures/pact_shielded_vault.mpir');
    if (vaultFile.existsSync()) {
      final vaultArt = MoonproofSdk.artifactFromBytes(
        'pact_shielded_vault',
        vaultFile.readAsBytesSync(),
      );
      await expectPrivacyClean(vaultArt);
    }

    // Leaky contract: registry directly returns disclose(localCount()) -> MP001
    final leakyArt = MoonproofSdk.loadArtifact(_fixtureDir('registry'));
    final leakyArtReport = leakyArt.audit();
    expect(leakyArtReport.clean, isFalse);
    expect(
      leakyArtReport.findings.any((f) => f.rule == 'MP001'),
      isTrue,
      reason: 'Expected MP001 finding in registry audit: ${leakyArtReport.pretty}',
    );
    expect(
      () => leakyArt.assertPrivacyClean(),
      throwsA(
        predicate<Object>((e) => e.toString().contains('MP001')),
      ),
    );
    await expectLater(
      expectPrivacyClean(leakyArt),
      throwsA(
        isA<MoonproofAssertionError>().having(
          (e) => e.toString(),
          'message',
          contains('MP001'),
        ),
      ),
    );

    final leaky = await chain.deployArtifact(leakyArt);
    final leakyReport = await leaky.staticAudit();
    expect(leakyReport.clean, isFalse);
    expect(leakyReport.findings.any((f) => f.rule == 'MP001'), isTrue);
    await expectLater(
      leaky.assertPrivacyClean(),
      throwsA(
        predicate<Object>((e) => e.toString().contains('MP001')),
      ),
    );
    await expectLater(
      expectPrivacyClean(leaky),
      throwsA(isA<MoonproofAssertionError>()),
    );
  });

  // =========================================================================
  // 5. 5D profiler + cheatcodes (warp, deal, prank/withPrank, withSnapshot)
  // =========================================================================
  test('5. 5D profiler, warp, deal, prank/withPrank, and withSnapshot',
      () async {
    final chain = MoonproofSdk.simulatorStandalone();
    chain.setZkirCheck(true);

    // warp with both BigInt and int
    final startNow = await chain.now();
    final unlockAt = startNow + BigInt.from(3600);
    final timelockArt = MoonproofSdk.loadArtifact(_fixtureDir('timelock'));
    final timelock = await chain.deployArtifact(
      timelockArt,
      options: DeployOptions(
        args: unlockAt,
        privateState: 0,
        witnesses: {'nextNonce': 0},
      ),
    );

    await expectLater(timelock.call('open'), throwsA(anything));
    await chain.warp(unlockAt + BigInt.one);
    expect(await chain.now(), unlockAt + BigInt.one);
    await timelock.call('open');

    await chain.warp(2000000000);
    expect(await chain.now(), BigInt.from(2000000000));

    // deal + prank + withPrank
    final bob = chain.account('bob');
    final bobHolder = chain.holderForAccount('bob');
    final depositArt = MoonproofSdk.loadArtifact(_fixtureDir('token_deposit'));
    final deposit = await chain.deployArtifact(depositArt);

    await chain.deal(bobHolder, BigInt.from(500));
    expect(await chain.balance(bobHolder), BigInt.from(500));
    // Re-dealing replaces balance
    await chain.deal(bobHolder, BigInt.from(300));
    expect(await chain.balance(bobHolder), BigInt.from(300));

    List<MoonproofValue> depositArgs() => [
          MoonproofObject({
            'nonce': MoonproofBytes(Uint8List.fromList(List.filled(32, 0x11))),
            'color': MoonproofBytes(Uint8List.fromList(List.filled(32, 0x22))),
            'value': const MoonproofInt('10'),
          }),
          const MoonproofInt('100'),
        ];

    // Default caller (alice) has 0 NIGHT -> fails
    await expectLater(deposit.call('deposit', depositArgs()), throwsA(anything));

    // One-shot prank succeeds once as bob
    await chain.prank(bob);
    await deposit.call('deposit', depositArgs());
    expect(await chain.balance(bobHolder), BigInt.from(200));
    await expectLater(deposit.call('deposit', depositArgs()), throwsA(anything));

    // Scoped withPrank persists across multiple calls and stops in finally
    await chain.withPrank(bob, () async {
      await deposit.call('deposit', depositArgs());
      await deposit.call('deposit', depositArgs());
    });
    expect(await chain.balance(bobHolder), BigInt.zero);

    await chain.deal(bobHolder, BigInt.from(100));
    await expectLater(deposit.call('deposit', depositArgs()), throwsA(anything));

    // withSnapshot restores state on normal return and on thrown exception
    final counterArt = MoonproofSdk.loadArtifact(_fixtureDir('counter'));
    final counter = await chain.deployArtifact(counterArt);
    await chain.withSnapshot(() async {
      await counter.call('increment');
      expect((await counter.read('round')).toNative(), BigInt.one);
    });
    expect((await counter.read('round')).toNative(), BigInt.zero);

    await expectLater(
      chain.withSnapshot(() async {
        await counter.call('increment');
        throw StateError('rollback me');
      }),
      throwsStateError,
    );
    expect((await counter.read('round')).toNative(), BigInt.zero);

    // 5D profiler summary / table / json / reset
    await counter.call('increment');
    final summary = await chain.profilerSummary();
    expect(summary, isNotEmpty);
    final counterProfile = summary.firstWhere(
      (p) => p.contract == 'counter' && p.circuit == 'increment',
    );
    expect(counterProfile.calls, greaterThanOrEqualTo(BigInt.one));
    expect(counterProfile.zkirInstructions, isNotNull);
    expect(counterProfile.halo2K, isNotNull);

    final table = await chain.profilerTable();
    expect(table, contains('increment'));

    final jsonStr = await chain.profilerJson();
    final parsed = jsonDecode(jsonStr);
    expect(parsed, isNotNull);
    expect(jsonStr, contains('increment'));

    await chain.resetProfiler();
    expect(await chain.profilerSummary(), isEmpty);
  });

  // =========================================================================
  // 6. Stateful chain.invariants(): passing + failing with shrunk counterexample
  // =========================================================================
  test(
      '6. Stateful chain.invariants() passing campaign and failing campaign '
      'with shrunk minimal counterexample + stateDiffs', () async {
    final chain = MoonproofSdk.simulatorStandalone();
    final counterArt = MoonproofSdk.loadArtifact(_fixtureDir('counter'));
    final counter = await chain.deployArtifact(counterArt);

    // Passing campaign using Dart cascade syntax (..action ..invariant)
    final passReport = await (chain.invariants()
          ..action('inc', (seed) async {
            await counter.call('increment');
            return 'increment(seed=$seed)';
          }, weight: 3)
          ..action('noop', (seed) async => 'noop()', weight: 1)
          ..action('expected_revert', (seed) async {
            throw StateError('expected revert');
          }, weight: 1)
          ..invariant('round_non_negative', () async {
            final round = (await counter.read('round')).toNative() as BigInt;
            return round >= BigInt.zero;
          }))
        .run(runs: 8, depth: 6, seed: 42);

    expectInvariantsHold(passReport);
    expect(passReport.passed, isTrue);
    expect(passReport.runsExecuted, 8);
    expect(passReport.stepsExecuted, greaterThan(0));
    expect(passReport.revertsIgnored, greaterThan(0));
    expect(passReport.failure, isNull);
    // Restored to initial snapshot after campaign
    expect((await counter.read('round')).toNative(), BigInt.zero);

    // Failing campaign using fluent chaining (.action .invariant)
    final failReport = await chain
        .invariants()
        .action('inc', (seed) async {
          await counter.call('increment');
          return 'increment()';
        }, weight: 2)
        .action('noop', (seed) async => 'noop()', weight: 2)
        .invariant('round_lt_2', () async {
          final round = (await counter.read('round')).toNative() as BigInt;
          if (round >= BigInt.two) {
            return 'round reached $round';
          }
          return null;
        })
        .run(runs: 8, depth: 8, seed: 7, shrinkBudget: 32);

    expect(failReport.passed, isFalse);
    final failure = failReport.failure;
    expect(failure, isNotNull);
    expect(failure!.invariantName, 'round_lt_2');
    expect(failure.message, contains('round reached 2'));
    expect(failure.minimalSequence.length, 2);
    expect(
      failure.minimalSequence.every((s) => s.actionName == 'inc'),
      isTrue,
    );
    expect(failure.stateDiffs, isNotEmpty);
    expect(failure.stateDiffs.first.contractName, 'counter');
    expect(failure.stateDiffs.first.changes.first.field, 'round');
    expect(failure.stateDiffs.first.changes.first.after, '2');

    expect(
      () => expectInvariantsHold(failReport),
      throwsA(isA<MoonproofAssertionError>()),
    );
    // Chain restored to initial snapshot after failing campaign
    expect((await counter.read('round')).toNative(), BigInt.zero);
  });
}
