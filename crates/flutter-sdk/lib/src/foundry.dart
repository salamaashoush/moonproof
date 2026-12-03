import 'chain.dart';
import 'compact_types.dart';
import 'generated/api/chain.dart' as frb;
import 'values.dart';

/// Assertion failure raised by Moonproof Foundry test helpers
/// (`expectPrivacyClean`, `expectZkirPassed`, `expectInvariantsHold`,
/// `expectStateChanged`).
class MoonproofAssertionError extends AssertionError {
  MoonproofAssertionError(String super.message);

  @override
  String toString() => 'MoonproofAssertionError: $message';
}

/// Foundry testing ergonomics forwarded onto every codegen-emitted
/// `<Contract>Handle extends MoonproofContractHandle`.
extension MoonproofContractHandleFoundry on MoonproofContractHandle {
  Future<void> setWitness(String name, Object? value) =>
      contract.setWitness(name, value);

  Future<void> setWitnessWithState(
    String name,
    Object? value,
    Object? nextPrivateState,
  ) =>
      contract.setWitnessWithState(name, value, nextPrivateState);

  Future<void> setWitnessSequence(String name, List<Object?> values) =>
      contract.setWitnessSequence(name, values);

  Future<void> removeWitness(String name) => contract.removeWitness(name);

  Future<void> clearWitnesses() => contract.clearWitnesses();

  Future<List<frb.WitnessCallDto>> witnessCalls() => contract.witnessCalls();

  Future<void> clearWitnessLog() => contract.clearWitnessLog();

  Future<BigInt> snapshotWitnesses() => contract.snapshotWitnesses();

  Future<void> revertWitnesses(BigInt snapshot) =>
      contract.revertWitnesses(snapshot);

  Future<T> withWitness<T>(
    Map<String, Object?> overrides,
    Future<T> Function() body,
  ) =>
      contract.withWitness(overrides, body);

  Future<MoonproofReceipt> tx(
    String circuit, [
    List<Object?> args = const [],
  ]) =>
      contract.tx(circuit, args);

  Future<MoonproofCallWithDiff> txWithDiff(
    String circuit,
    List<Object?> args, {
    frb.Account? caller,
  }) =>
      contract.txWithDiff(circuit, args, caller: caller);

  Future<MoonproofCallWithDiff> callWithDiff(
    String circuit,
    List<Object?> args, {
    frb.Account? caller,
  }) =>
      contract.callWithDiff(circuit, args, caller: caller);

  Future<frb.StaticAuditReportDto> staticAudit() => contract.staticAudit();

  Future<frb.StaticAuditReportDto> audit() => contract.audit();

  Future<frb.StaticAuditReportDto> assertPrivacyClean() =>
      contract.assertPrivacyClean();
}

/// Convenience extensions on raw FRB [frb.Artifact] handles.
extension MoonproofArtifactRawExtensions on frb.Artifact {
  /// Convenience alias for [frb.Artifact.staticAudit].
  frb.StaticAuditReportDto audit() => staticAudit();

  /// Wrap this raw FRB artifact into an idiomatic [MoonproofArtifact].
  MoonproofArtifact toMoonproof() => MoonproofArtifact(this);
}

/// Ergonomic value decoders on [frb.WitnessCallDto].
extension WitnessCallDtoExtensions on frb.WitnessCallDto {
  MoonproofValue get argsValue => fromFrbRuntimeValue(args);
  MoonproofValue get observedValue => fromFrbRuntimeValue(observed);
  MoonproofValue get nextPrivateStateValue =>
      fromFrbRuntimeValue(nextPrivateState);
}

/// Ergonomic field map decoders on [frb.LedgerContractSnapshotDto].
extension LedgerContractSnapshotDtoExtensions on frb.LedgerContractSnapshotDto {
  Map<String, MoonproofValue> get fieldValues => {
        for (final entry in fields) entry.key: fromFrbRuntimeValue(entry.value),
      };

  Map<String, Object?> get nativeFields => {
        for (final entry in fields)
          entry.key: fromFrbRuntimeValue(entry.value).toNative(),
      };
}

/// Assert synchronously that a [frb.StaticAuditReportDto] has zero medium/high
/// privacy findings, throwing [MoonproofAssertionError] otherwise.
frb.StaticAuditReportDto assertPrivacyReportClean(
  frb.StaticAuditReportDto report,
) {
  if (!report.clean) {
    throw MoonproofAssertionError(
      'Static privacy audit failed for `${report.contractName}`:\n'
      '${report.pretty}',
    );
  }
  return report;
}

/// Assert that [target] (`MoonproofContract`, `MoonproofContractHandle`,
/// `MoonproofArtifact`, `Artifact`, or `StaticAuditReportDto`) passes static
/// privacy auditing (`MP001`–`MP005`) with zero medium/high findings.
Future<frb.StaticAuditReportDto> expectPrivacyClean(Object target) async {
  final frb.StaticAuditReportDto report;
  if (target is frb.StaticAuditReportDto) {
    report = target;
  } else if (target is MoonproofArtifact) {
    report = target.staticAudit();
  } else if (target is frb.Artifact) {
    report = target.staticAudit();
  } else if (target is MoonproofContract) {
    report = await target.staticAudit();
  } else if (target is MoonproofContractHandle) {
    report = await target.staticAudit();
  } else {
    throw ArgumentError.value(
      target,
      'target',
      'expected StaticAuditReportDto, MoonproofArtifact, Artifact, '
          'MoonproofContract, or MoonproofContractHandle',
    );
  }
  return assertPrivacyReportClean(report);
}

/// Assert that live ZKIR v3.2 verification passed for [target]
/// (`MoonproofReceipt`, `MoonproofCallWithDiff`, `Receipt`, `CallWithDiffDto`,
/// or `List<ZkirCheckReportDto>`).
List<frb.ZkirCheckReportDto> expectZkirPassed(
  Object target, {
  int minReports = 1,
}) {
  final List<frb.ZkirCheckReportDto> reports;
  if (target is MoonproofReceipt) {
    reports = target.zkirReports;
  } else if (target is MoonproofCallWithDiff) {
    reports = target.receipt.zkirReports;
  } else if (target is frb.Receipt) {
    reports = target.zkirReports();
  } else if (target is frb.CallWithDiffDto) {
    reports = target.receipt.zkirReports();
  } else if (target is List<frb.ZkirCheckReportDto>) {
    reports = target;
  } else {
    throw ArgumentError.value(
      target,
      'target',
      'expected MoonproofReceipt, MoonproofCallWithDiff, Receipt, '
          'CallWithDiffDto, or List<ZkirCheckReportDto>',
    );
  }

  if (reports.length < minReports) {
    throw MoonproofAssertionError(
      'Expected at least $minReports ZKIR check report(s), got '
      '${reports.length} (did you call chain.setZkirCheck(true)?)',
    );
  }
  for (final r in reports) {
    if (!r.passed) {
      throw MoonproofAssertionError(
        'ZKIR verification failed for circuit `${r.circuit}`: '
        '${r.error ?? 'unknown error'}',
      );
    }
    if (r.k <= 0 || r.instructionCount <= BigInt.zero) {
      throw MoonproofAssertionError(
        'ZKIR report for circuit `${r.circuit}` has invalid metrics '
        '(k=${r.k}, instructions=${r.instructionCount})',
      );
    }
  }
  return reports;
}

/// Assert that an invariant campaign [report] passed with zero violations,
/// throwing [MoonproofAssertionError] with the shrunk counterexample otherwise.
frb.InvariantReportDto expectInvariantsHold(frb.InvariantReportDto report) {
  if (!report.passed) {
    throw MoonproofAssertionError(
      'Invariant campaign failed:\n${report.pretty}',
    );
  }
  return report;
}

/// Assert that at least one non-empty contract state diff exists in [target]
/// (optionally verifying that ledger [field] changed).
List<frb.ContractStateDiffDto> expectStateChanged(
  Object target, {
  String? field,
}) {
  final List<frb.ContractStateDiffDto> diffs;
  if (target is MoonproofCallWithDiff) {
    diffs = target.diffs;
  } else if (target is MoonproofReceipt) {
    diffs = target.stateDiffs;
  } else if (target is frb.CallWithDiffDto) {
    diffs = target.diffs;
  } else if (target is frb.Receipt) {
    diffs = target.stateDiffs();
  } else if (target is List<frb.ContractStateDiffDto>) {
    diffs = target;
  } else {
    throw ArgumentError.value(
      target,
      'target',
      'expected MoonproofCallWithDiff, MoonproofReceipt, CallWithDiffDto, '
          'Receipt, or List<ContractStateDiffDto>',
    );
  }

  final nonEmpty = diffs.where((d) => !d.isEmpty).toList(growable: false);
  if (nonEmpty.isEmpty) {
    throw MoonproofAssertionError(
      'Expected at least one ledger state change, but all diffs were empty.',
    );
  }
  if (field != null) {
    final matched = nonEmpty.any(
      (d) => d.changes.any((c) => c.field == field),
    );
    if (!matched) {
      final seen = nonEmpty
          .expand((d) => d.changes.map((c) => '${d.contractName}.${c.field}'))
          .join(', ');
      throw MoonproofAssertionError(
        'Expected ledger field `$field` to change, but only saw: [$seen]',
      );
    }
  }
  return nonEmpty;
}
