import 'dart:async';

import 'generated/api/chain.dart' as frb;

/// Callback invoked for each fuzzing step of a registered invariant action.
///
/// Receives the deterministic per-step [seed]. May return an optional `String`
/// describing the action invocation (recorded in [frb.ActionRecordDto.detail]).
/// Throwing any error signals an expected revert, which the engine ignores and
/// counts in [frb.InvariantReportDto.revertsIgnored].
typedef InvariantActionCallback = FutureOr<Object?> Function(BigInt seed);

/// Callback invoked to verify a registered invariant after each action step.
///
/// Signals a violation by throwing any error, returning `false`, or returning
/// a non-null `String` describing the failure. Returning `null` or `true`
/// signals that the invariant holds.
typedef InvariantCheckCallback = FutureOr<Object?> Function();

final class _RegisteredAction {
  const _RegisteredAction(this.name, this.weight, this.body);

  final String name;
  final int weight;
  final InvariantActionCallback body;
}

final class _RegisteredInvariant {
  const _RegisteredInvariant(this.name, this.check);

  final String name;
  final InvariantCheckCallback check;
}

/// Stateful invariant fuzzing campaign builder backed by the Rust
/// delta-debugging pull-stepper (`InvariantSession`).
///
/// Supports both Dart cascades (`..action(...)..invariant(...)`) and fluent
/// chaining (`.action(...).invariant(...)`):
///
/// ```dart
/// final report = await (chain.invariants()
///       ..action('deposit', (seed) async { ... }, weight: 4)
///       ..invariant('bounded', () async { ... }))
///     .run(runs: 16, depth: 8, seed: 42);
/// ```
class InvariantSuite {
  InvariantSuite(this._chain);

  final frb.Chain _chain;
  final List<_RegisteredAction> _actions = [];
  final List<_RegisteredInvariant> _invariants = [];

  /// Register a weighted fuzzing action.
  ///
  /// Returns `this` so both cascade (`..action(...)`) and fluent
  /// (`.action(...)`) styles work seamlessly.
  InvariantSuite action(
    String name,
    InvariantActionCallback body, {
    int weight = 1,
  }) {
    if (name.isEmpty) {
      throw ArgumentError.value(name, 'name', 'action name must not be empty');
    }
    if (weight <= 0) {
      throw ArgumentError.value(weight, 'weight', 'weight must be positive');
    }
    _actions.add(_RegisteredAction(name, weight, body));
    return this;
  }

  /// Register an invariant property checked after every successful action step.
  ///
  /// Returns `this` so both cascade (`..invariant(...)`) and fluent
  /// (`.invariant(...)`) styles work seamlessly.
  InvariantSuite invariant(String name, InvariantCheckCallback check) {
    if (name.isEmpty) {
      throw ArgumentError.value(
        name,
        'name',
        'invariant name must not be empty',
      );
    }
    _invariants.add(_RegisteredInvariant(name, check));
    return this;
  }

  /// Execute the stateful invariant fuzzing campaign and return the resulting
  /// [frb.InvariantReportDto] (including delta-debugged minimal counterexample
  /// and structured state diffs if any invariant fails).
  Future<frb.InvariantReportDto> run({
    int runs = 32,
    int depth = 16,
    Object seed = 1,
    int shrinkBudget = 64,
    bool failFast = true,
  }) async {
    if (_actions.isEmpty) {
      throw StateError(
        'InvariantSuite requires at least one registered action.',
      );
    }
    if (_invariants.isEmpty) {
      throw StateError(
        'InvariantSuite requires at least one registered invariant.',
      );
    }
    if (runs <= 0) {
      throw ArgumentError.value(runs, 'runs', 'runs must be positive');
    }
    if (depth <= 0) {
      throw ArgumentError.value(depth, 'depth', 'depth must be positive');
    }
    if (shrinkBudget < 0) {
      throw ArgumentError.value(
        shrinkBudget,
        'shrinkBudget',
        'shrinkBudget must be non-negative',
      );
    }

    final BigInt seedValue;
    if (seed is int) {
      if (seed < 0) {
        throw ArgumentError.value(seed, 'seed', 'seed must be non-negative');
      }
      seedValue = BigInt.from(seed);
    } else if (seed is BigInt) {
      if (seed.isNegative) {
        throw ArgumentError.value(seed, 'seed', 'seed must be non-negative');
      }
      seedValue = seed;
    } else {
      throw ArgumentError.value(seed, 'seed', 'expected int or BigInt');
    }

    final session = _chain.beginInvariants(
      actions: [
        for (final a in _actions)
          frb.InvariantActionSpecDto(name: a.name, weight: a.weight),
      ],
      invariantNames: [for (final inv in _invariants) inv.name],
      config: frb.InvariantConfigDto(
        runs: runs,
        depth: depth,
        seed: seedValue,
        shrinkBudget: shrinkBudget,
        failFast: failFast,
      ),
    );

    while (true) {
      final step = await session.nextStep();
      switch (step) {
        case frb.InvariantStepDto_RunAction(
            :final actionIndex,
            :final stepSeed,
          ):
          final registered = _actions[actionIndex];
          try {
            final result = await registered.body(stepSeed);
            final detail = result is String ? result : '';
            await session.submitAction(ok: true, detail: detail);
          } catch (err) {
            await session.submitAction(ok: false, detail: err.toString());
          }
        case frb.InvariantStepDto_CheckInvariant(
            :final invariantIndex,
            :final invariantName,
          ):
          final registered = _invariants[invariantIndex];
          String? violation;
          try {
            final result = await registered.check();
            if (result is String) {
              violation = result.isEmpty
                  ? 'invariant `$invariantName` violated'
                  : result;
            } else if (result is bool && !result) {
              violation = 'invariant `$invariantName` returned false';
            }
          } catch (err) {
            violation = err.toString();
          }
          await session.submitInvariant(violation: violation);
        case frb.InvariantStepDto_Finished(:final report):
          return report;
      }
    }
  }

  /// Execute the campaign and throw [StateError] with the pretty-printed
  /// counterexample report if any invariant fails.
  Future<frb.InvariantReportDto> assertHolds({
    int runs = 32,
    int depth = 16,
    Object seed = 1,
    int shrinkBudget = 64,
    bool failFast = true,
  }) async {
    final report = await run(
      runs: runs,
      depth: depth,
      seed: seed,
      shrinkBudget: shrinkBudget,
      failFast: failFast,
    );
    if (!report.passed) {
      throw StateError(report.pretty);
    }
    return report;
  }
}
