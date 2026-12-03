// Foundry-grade Swift ergonomics layered on top of the generated UniFFI bindings
// (`Moonproof.swift`) inside the `Moonproof` module.
//
// Adds:
// - Scoped cheatcode helpers (`Chain.withPrank`, `Contract.withWitness`,
//   `MoonproofContractHandle.withWitness`) that always clean up even when `body` throws
// - Ergonomic witness, state-diff (`callWithDiff` / `txWithDiff`), and static privacy
//   audit (`audit` / `assertPrivacyClean`) helpers on `Contract`, `MoonproofContractHandle`,
//   and `Artifact`
// - Declarative `@resultBuilder` (`InvariantSuiteBuilder`) and fluent `InvariantSuite`
//   driving `InvariantSession` for stateful fuzzing + delta-debugging shrinking

import Foundation

// MARK: - Chain Foundry ergonomics

public extension Chain {
    /// Override the caller account for the duration of `body` and always stop pranking
    /// on return or error.
    func withPrank<T>(
        _ account: Account,
        _ body: () async throws -> T
    ) async throws -> T {
        try await startPrank(account: account)
        do {
            let value = try await body()
            try await stopPrank()
            return value
        } catch {
            try? await stopPrank()
            throw error
        }
    }

    /// Resolve a named account on this chain and prank as it for the duration of `body`.
    func withPrank<T>(
        accountName: String,
        _ body: () async throws -> T
    ) async throws -> T {
        let acct = try account(name: accountName)
        return try await withPrank(acct, body)
    }

    /// Set the chain's block timestamp to `timestampSecs` seconds since the Unix epoch.
    func warp(to timestampSecs: UInt64) async throws {
        try await warp(timestampSecs: timestampSecs)
    }

    /// Set `holder`'s exact balance of `token` (NIGHT when `nil`) to `amount` (decimal `u128`).
    func deal(
        _ holder: HolderRef,
        amount: String,
        token: String? = nil
    ) async throws {
        try await deal(holder: holder, amount: amount, token: token)
    }

    /// Set `holder`'s exact balance of `token` (NIGHT when `nil`) to `amount`.
    func deal(
        _ holder: HolderRef,
        amount: UInt64,
        token: String? = nil
    ) async throws {
        try await deal(holder: holder, amount: String(amount), token: token)
    }

    /// Override the caller account for the next call only.
    func prank(_ account: Account) async throws {
        try await prank(account: account)
    }

    /// Override the caller account for all subsequent calls until `stopPrank()`.
    func startPrank(_ account: Account) async throws {
        try await startPrank(account: account)
    }

    /// Compute structured per-contract ledger state diffs since `snapshotId`.
    func diffSince(_ snapshotId: UInt64) async throws -> [ContractStateDiffRecord] {
        try await diffSince(snapshotId: snapshotId)
    }

    /// Begin building a fluent programmatic `InvariantSuite` bound to this chain.
    func invariants() -> InvariantSuite {
        InvariantSuite(chain: self)
    }

    /// Run a declarative stateful invariant fuzzing campaign using `InvariantSuiteBuilder`.
    func invariants(
        config: InvariantConfigRecord,
        @InvariantSuiteBuilder _ content: () -> [InvariantSuiteItem]
    ) async throws -> InvariantReportDto {
        try await InvariantSuite(chain: self, content).run(on: self, config: config)
    }

    /// Run a declarative stateful invariant fuzzing campaign using `InvariantSuiteBuilder`.
    func invariants(
        runs: UInt32 = 32,
        depth: UInt32 = 16,
        seed: UInt64 = 0,
        maxShrinkSteps: UInt32 = 64,
        @InvariantSuiteBuilder _ content: () -> [InvariantSuiteItem]
    ) async throws -> InvariantReportDto {
        let config = InvariantConfigRecord(
            runs: runs,
            depth: depth,
            seed: seed,
            maxShrinkSteps: maxShrinkSteps
        )
        return try await invariants(config: config, content)
    }
}

// MARK: - Contract Foundry ergonomics

public extension Contract {
    /// Temporarily install dynamic witness overrides for the duration of `body`,
    /// snapshotting and restoring witness overrides, sequence cursors, and call logs
    /// even when `body` throws.
    func withWitness<T>(
        _ overrides: [String: RuntimeValue],
        _ body: () async throws -> T
    ) async throws -> T {
        let snap = try await snapshotWitnesses()
        do {
            for (name, value) in overrides.sorted(by: { $0.key < $1.key }) {
                try await setWitness(name: name, value: value)
            }
            let value = try await body()
            try await revertWitnesses(snapshotId: snap)
            return value
        } catch {
            try? await revertWitnesses(snapshotId: snap)
            throw error
        }
    }

    /// Temporarily install a single dynamic witness override for the duration of `body`.
    func withWitness<T>(
        _ name: String,
        _ value: RuntimeValue,
        _ body: () async throws -> T
    ) async throws -> T {
        try await withWitness([name: value], body)
    }

    /// Configure a dynamic constant witness override returning `value`.
    func setWitness(_ name: String, _ value: RuntimeValue) async throws {
        try await setWitness(name: name, value: value)
    }

    /// Configure a dynamic constant witness override returning `value` and rotating private state.
    func setWitnessWithState(
        _ name: String,
        _ value: RuntimeValue,
        nextPrivateState: RuntimeValue
    ) async throws {
        try await setWitnessWithState(name: name, value: value, nextPrivateState: nextPrivateState)
    }

    /// Configure a scripted witness sequence yielding `values` in order.
    func setWitnessSequence(_ name: String, _ values: [RuntimeValue]) async throws {
        try await setWitnessSequence(name: name, values: values)
    }

    /// Remove any dynamic witness override for `name`.
    func removeWitness(_ name: String) async throws {
        try await removeWitness(name: name)
    }

    /// Restore dynamic witness overrides, sequence cursors, and call log from `snapshotId`.
    func revertWitnesses(_ snapshotId: UInt64) async throws {
        try await revertWitnesses(snapshotId: snapshotId)
    }

    /// Call `circuit` with variadic `args` and return both the `Receipt` and structured state diffs.
    func callWithDiff(_ circuit: String, _ args: RuntimeValue...) async throws -> CallWithDiffResult {
        try await runOnLargeStack {
            try self.callWithDiffSync(circuit: circuit, args: args)
        }
    }

    /// Alias for `callWithDiff(circuit:args:)` matching `tx(_:_:)`.
    func txWithDiff(circuit: String, args: [RuntimeValue]) async throws -> CallWithDiffResult {
        try await runOnLargeStack {
            try self.callWithDiffSync(circuit: circuit, args: args)
        }
    }

    /// Alias for `callWithDiff(_:_:)` matching `tx(_:_:)`.
    func txWithDiff(_ circuit: String, _ args: RuntimeValue...) async throws -> CallWithDiffResult {
        try await runOnLargeStack {
            try self.callWithDiffSync(circuit: circuit, args: args)
        }
    }

    /// Run the static `MP001`–`MP005` privacy auditor over this contract's artifact.
    func audit() async throws -> StaticAuditReportRecord {
        try await staticAudit()
    }
}

// MARK: - MoonproofContractHandle Foundry ergonomics

public extension MoonproofContractHandle {
    /// Temporarily install dynamic witness overrides for the duration of `body`,
    /// always restoring witnesses on return or throw.
    func withWitness<T>(
        _ overrides: [String: RuntimeValue],
        _ body: () async throws -> T
    ) async throws -> T {
        try await contract.withWitness(overrides, body)
    }

    /// Temporarily install a single dynamic witness override for the duration of `body`.
    func withWitness<T>(
        _ name: String,
        _ value: RuntimeValue,
        _ body: () async throws -> T
    ) async throws -> T {
        try await contract.withWitness(name, value, body)
    }

    func setWitness(name: String, value: RuntimeValue) async throws {
        try await contract.setWitness(name: name, value: value)
    }

    func setWitness(_ name: String, _ value: RuntimeValue) async throws {
        try await contract.setWitness(name: name, value: value)
    }

    func setWitnessWithState(
        name: String,
        value: RuntimeValue,
        nextPrivateState: RuntimeValue
    ) async throws {
        try await contract.setWitnessWithState(
            name: name,
            value: value,
            nextPrivateState: nextPrivateState
        )
    }

    func setWitnessWithState(
        _ name: String,
        _ value: RuntimeValue,
        nextPrivateState: RuntimeValue
    ) async throws {
        try await contract.setWitnessWithState(
            name: name,
            value: value,
            nextPrivateState: nextPrivateState
        )
    }

    func setWitnessSequence(name: String, values: [RuntimeValue]) async throws {
        try await contract.setWitnessSequence(name: name, values: values)
    }

    func setWitnessSequence(_ name: String, _ values: [RuntimeValue]) async throws {
        try await contract.setWitnessSequence(name: name, values: values)
    }

    func removeWitness(name: String) async throws {
        try await contract.removeWitness(name: name)
    }

    func removeWitness(_ name: String) async throws {
        try await contract.removeWitness(name: name)
    }

    func clearWitnesses() async throws {
        try await contract.clearWitnesses()
    }

    func witnessCalls() async throws -> [WitnessCallRecord] {
        try await contract.witnessCalls()
    }

    func clearWitnessLog() async throws {
        try await contract.clearWitnessLog()
    }

    func snapshotWitnesses() async throws -> UInt64 {
        try await contract.snapshotWitnesses()
    }

    func revertWitnesses(snapshotId: UInt64) async throws {
        try await contract.revertWitnesses(snapshotId: snapshotId)
    }

    func revertWitnesses(_ snapshotId: UInt64) async throws {
        try await contract.revertWitnesses(snapshotId: snapshotId)
    }

    func callWithDiff(circuit: String, args: [RuntimeValue]) async throws -> CallWithDiffResult {
        try await contract.txWithDiff(circuit: circuit, args: args)
    }

    func callWithDiff(_ circuit: String, _ args: RuntimeValue...) async throws -> CallWithDiffResult {
        try await contract.txWithDiff(circuit: circuit, args: args)
    }

    func txWithDiff(circuit: String, args: [RuntimeValue]) async throws -> CallWithDiffResult {
        try await contract.txWithDiff(circuit: circuit, args: args)
    }

    func txWithDiff(_ circuit: String, _ args: RuntimeValue...) async throws -> CallWithDiffResult {
        try await contract.txWithDiff(circuit: circuit, args: args)
    }

    func staticAudit() async throws -> StaticAuditReportRecord {
        try await contract.staticAudit()
    }

    func audit() async throws -> StaticAuditReportRecord {
        try await contract.staticAudit()
    }

    @discardableResult
    func assertPrivacyClean() async throws -> StaticAuditReportRecord {
        try await contract.assertPrivacyClean()
    }
}

// MARK: - Artifact & report helpers

public extension Artifact {
    /// Alias for `staticAudit()` running the `MP001`–`MP005` static privacy auditor.
    func audit() -> StaticAuditReportRecord {
        staticAudit()
    }
}

public extension StaticAuditReportRecord {
    /// Whether the audit reported zero medium/high findings.
    var isClean: Bool { clean }

    /// Whether any finding matched `ruleId` (e.g., `"MP001"`).
    func hasRule(_ ruleId: String) -> Bool {
        findings.contains { $0.ruleId == ruleId }
    }
}

public extension ContractStateDiffRecord {
    /// Look up the change record for a specific ledger field name.
    func change(for field: String) -> FieldChangeRecord? {
        changes.first { $0.field == field }
    }
}

public extension InvariantReportDto {
    /// Whether the invariant campaign passed without any violation.
    var isOk: Bool { passed }
}

// MARK: - Stateful Invariant Fuzzing DSL (`@resultBuilder` + fluent `InvariantSuite`)

/// Error thrown from an `Invariant` check closure to signal a violated invariant.
public struct InvariantViolation: Error, LocalizedError, CustomStringConvertible, Sendable, Equatable, Hashable {
    public let message: String

    public init(_ message: String) {
        self.message = message
    }

    public var description: String { message }
    public var errorDescription: String? { message }
}

/// Assert `condition` inside an `Invariant` closure, throwing `InvariantViolation` if false.
public func invariantAssert(
    _ condition: @autoclosure () -> Bool,
    _ message: @autoclosure () -> String
) throws {
    if !condition() {
        throw InvariantViolation(message())
    }
}

/// A single weighted fuzzing action in an `InvariantSuite`.
///
/// Throwing from the action body signals an expected revert (`submitAction(ok: false, ...)`),
/// which the fuzzer records and strips when shrinking counterexamples.
public struct Action: Sendable {
    public typealias Body = @Sendable (UInt64) async throws -> String

    public let name: String
    public let weight: UInt32
    public let body: Body

    /// Create a weighted action returning a detail string attached to counterexample traces.
    @_disfavoredOverload
    public init(
        _ name: String,
        weight: UInt32 = 1,
        body: @escaping Body
    ) {
        self.name = name
        self.weight = weight
        self.body = body
    }

    /// Create a weighted action with no custom detail string.
    public init(
        _ name: String,
        weight: UInt32 = 1,
        body: @escaping @Sendable (UInt64) async throws -> Void
    ) {
        self.name = name
        self.weight = weight
        self.body = { seed in
            try await body(seed)
            return ""
        }
    }
}

/// A single invariant predicate evaluated after each action step in an `InvariantSuite`.
///
/// Throwing any `Error` (such as `InvariantViolation`) signals a violation and triggers
/// delta-debugging shrinking.
public struct Invariant: Sendable {
    public typealias Body = @Sendable () async throws -> Void

    public let name: String
    public let body: Body

    public init(
        _ name: String,
        body: @escaping Body
    ) {
        self.name = name
        self.body = body
    }
}

/// Item accepted inside an `@InvariantSuiteBuilder` block.
public enum InvariantSuiteItem: Sendable {
    case action(Action)
    case invariant(Invariant)
}

/// Declarative `@resultBuilder` for composing `Action` and `Invariant` declarations.
@resultBuilder
public struct InvariantSuiteBuilder {
    public static func buildExpression(_ action: Action) -> [InvariantSuiteItem] {
        [.action(action)]
    }

    public static func buildExpression(_ invariant: Invariant) -> [InvariantSuiteItem] {
        [.invariant(invariant)]
    }

    public static func buildExpression(_ items: [InvariantSuiteItem]) -> [InvariantSuiteItem] {
        items
    }

    public static func buildBlock(_ components: [InvariantSuiteItem]...) -> [InvariantSuiteItem] {
        components.flatMap { $0 }
    }

    public static func buildOptional(_ component: [InvariantSuiteItem]?) -> [InvariantSuiteItem] {
        component ?? []
    }

    public static func buildEither(first component: [InvariantSuiteItem]) -> [InvariantSuiteItem] {
        component
    }

    public static func buildEither(second component: [InvariantSuiteItem]) -> [InvariantSuiteItem] {
        component
    }

    public static func buildArray(_ components: [[InvariantSuiteItem]]) -> [InvariantSuiteItem] {
        components.flatMap { $0 }
    }

    public static func buildLimitedAvailability(_ component: [InvariantSuiteItem]) -> [InvariantSuiteItem] {
        component
    }
}

/// Fluent, composable stateful invariant fuzzing suite backed by `InvariantSession`.
public struct InvariantSuite: Sendable {
    private let boundChain: Chain?
    public private(set) var actions: [Action]
    public private(set) var invariants: [Invariant]

    public init(
        chain: Chain? = nil,
        actions: [Action] = [],
        invariants: [Invariant] = []
    ) {
        self.boundChain = chain
        self.actions = actions
        self.invariants = invariants
    }

    public init(
        chain: Chain? = nil,
        @InvariantSuiteBuilder _ content: () -> [InvariantSuiteItem]
    ) {
        var actions: [Action] = []
        var invariants: [Invariant] = []
        for item in content() {
            switch item {
            case .action(let action):
                actions.append(action)
            case .invariant(let invariant):
                invariants.append(invariant)
            }
        }
        self.boundChain = chain
        self.actions = actions
        self.invariants = invariants
    }

    /// Return a new suite with `action` appended.
    public func action(_ action: Action) -> InvariantSuite {
        var copy = self
        copy.actions.append(action)
        return copy
    }

    /// Return a new suite with a weighted action returning a trace detail string appended.
    @_disfavoredOverload
    public func action(
        _ name: String,
        weight: UInt32 = 1,
        _ body: @escaping Action.Body
    ) -> InvariantSuite {
        action(Action(name, weight: weight, body: body))
    }

    /// Return a new suite with a weighted action appended.
    public func action(
        _ name: String,
        weight: UInt32 = 1,
        _ body: @escaping @Sendable (UInt64) async throws -> Void
    ) -> InvariantSuite {
        action(Action(name, weight: weight, body: body))
    }

    /// Return a new suite with `invariant` appended.
    public func invariant(_ invariant: Invariant) -> InvariantSuite {
        var copy = self
        copy.invariants.append(invariant)
        return copy
    }

    /// Return a new suite with an invariant check appended.
    public func invariant(
        _ name: String,
        _ body: @escaping Invariant.Body
    ) -> InvariantSuite {
        invariant(Invariant(name, body: body))
    }

    /// Execute this suite against `chain` using `config`.
    public func run(
        on chain: Chain,
        config: InvariantConfigRecord
    ) async throws -> InvariantReportDto {
        let specs = actions.map { InvariantActionSpec(name: $0.name, weight: $0.weight) }
        let names = invariants.map { $0.name }
        let session = chain.beginInvariants(
            actions: specs,
            invariantNames: names,
            config: config
        )

        while true {
            let step = try await session.nextStep()
            switch step {
            case let .runAction(actionIndex, actionName, stepSeed, _):
                let idx = Int(actionIndex)
                guard idx >= 0 && idx < actions.count else {
                    throw TestkitError.InvalidArgument(
                        details: "invariant session requested out-of-range action index \(actionIndex) (`\(actionName)`)"
                    )
                }
                do {
                    let detail = try await actions[idx].body(stepSeed)
                    await session.submitAction(ok: true, detail: detail)
                } catch {
                    await session.submitAction(ok: false, detail: describeInvariantError(error))
                }

            case let .checkInvariant(invariantIndex, invariantName):
                let idx = Int(invariantIndex)
                guard idx >= 0 && idx < invariants.count else {
                    throw TestkitError.InvalidArgument(
                        details: "invariant session requested out-of-range invariant index \(invariantIndex) (`\(invariantName)`)"
                    )
                }
                do {
                    try await invariants[idx].body()
                    await session.submitInvariant(violation: nil)
                } catch {
                    await session.submitInvariant(violation: describeInvariantError(error))
                }

            case let .finished(report):
                return report
            }
        }
    }

    /// Execute this suite against `chain`.
    public func run(
        on chain: Chain,
        runs: UInt32 = 32,
        depth: UInt32 = 16,
        seed: UInt64 = 0,
        maxShrinkSteps: UInt32 = 64
    ) async throws -> InvariantReportDto {
        try await run(
            on: chain,
            config: InvariantConfigRecord(
                runs: runs,
                depth: depth,
                seed: seed,
                maxShrinkSteps: maxShrinkSteps
            )
        )
    }

    /// Execute this suite against the bound chain supplied via `chain.invariants()` or `InvariantSuite(chain:)`.
    public func run(
        config: InvariantConfigRecord
    ) async throws -> InvariantReportDto {
        guard let chain = boundChain else {
            throw TestkitError.InvalidArgument(
                details: "InvariantSuite has no bound Chain; pass `run(on: chain, ...)` or create via `chain.invariants()`"
            )
        }
        return try await run(on: chain, config: config)
    }

    /// Execute this suite against the bound chain supplied via `chain.invariants()` or `InvariantSuite(chain:)`.
    public func run(
        runs: UInt32 = 32,
        depth: UInt32 = 16,
        seed: UInt64 = 0,
        maxShrinkSteps: UInt32 = 64
    ) async throws -> InvariantReportDto {
        try await run(
            config: InvariantConfigRecord(
                runs: runs,
                depth: depth,
                seed: seed,
                maxShrinkSteps: maxShrinkSteps
            )
        )
    }
}

private func describeInvariantError(_ error: Error) -> String {
    if let violation = error as? InvariantViolation {
        return violation.message
    }
    if let localized = error as? LocalizedError,
       let description = localized.errorDescription,
       !description.isEmpty {
        return description
    }
    return String(describing: error)
}

/// Runs a synchronous FFI call on a dedicated thread with an 8 MiB stack.
///
/// Swift's cooperative thread pool defaults to a 512 KiB stack on macOS, which
/// is insufficient for Halo2 / ZKIR v3.2 circuit synthesis (`ZkirVerifier::compile`).
internal func runOnLargeStack<T: Sendable>(
    _ work: @escaping @Sendable () throws -> T
) async throws -> T {
    try await withCheckedThrowingContinuation { continuation in
        let thread = Thread {
            do {
                let value = try work()
                continuation.resume(returning: value)
            } catch {
                continuation.resume(throwing: error)
            }
        }
        thread.stackSize = 8 * 1024 * 1024
        thread.name = "moonproof.ffi.large-stack"
        thread.start()
    }
}
