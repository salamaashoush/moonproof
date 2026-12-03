// Idiomatic Swift facade layered on top of the generated UniFFI bindings
// (`Moonproof.swift`) inside the same `Moonproof` module.
//
// Adds:
// - Literal conformances (`ExpressibleByIntegerLiteral`, `String`, `Bool`, `Nil`, `Array`)
//   and typed value extractors on `RuntimeValue`
// - Default-argument `deploy`, `join`, `call`, `tx`, `exposes` overloads
// - Async throwing closures for `chain.batch { ... }` and `chain.withSnapshot { ... }`
// - `AsyncThrowingStream` adapters for indexer & node streams

import Foundation

/// NIGHT, the native unshielded token string (64 zero hex digits).
public let NIGHT: String = nightToken()

/// Load a compiled contract artifact from `.compact`, `managed/<name>/`, or `runtime-ir.cbor`.
public func load(_ path: String) throws -> Artifact {
    try loadArtifact(path: path)
}

/// Connect directly to a live Midnight network without requiring `moonproof.toml`.
public func connectEndpoint(
    indexerUri: String,
    nodeWsUrl: String,
    networkId: String = "undeployed",
    proofServerUrl: String? = nil,
    walletMnemonic: String? = nil,
    walletSeedHex: String? = nil
) async throws -> Chain {
    try await connectEndpoint(
        config: NetworkEndpointConfig(
            indexerUri: indexerUri,
            nodeWsUrl: nodeWsUrl,
            networkId: networkId,
            proofServerUrl: proofServerUrl,
            walletMnemonic: walletMnemonic,
            walletSeedHex: walletSeedHex
        )
    )
}

// MARK: - Shared contract execution context records

public struct CircuitContext {
    public var contractAddressBytes: Data
    public var contractStateBytes: Data
    public var privateState: Any
    public var coinPublicKeyBytes: Data
    public var currentTimeSecs: Int64
    public var ledgerParametersBytes: Data?

    public init(
        contractAddressBytes: Data,
        contractStateBytes: Data,
        privateState: Any,
        coinPublicKeyBytes: Data,
        currentTimeSecs: Int64,
        ledgerParametersBytes: Data? = nil
    ) {
        self.contractAddressBytes = contractAddressBytes
        self.contractStateBytes = contractStateBytes
        self.privateState = privateState
        self.coinPublicKeyBytes = coinPublicKeyBytes
        self.currentTimeSecs = currentTimeSecs
        self.ledgerParametersBytes = ledgerParametersBytes
    }
}

public struct CircuitResults {
    public var result: Any
    public var context: CircuitContext
    public var inputBytes: Data
    public var outputBytes: Data

    public init(
        result: Any,
        context: CircuitContext,
        inputBytes: Data,
        outputBytes: Data
    ) {
        self.result = result
        self.context = context
        self.inputBytes = inputBytes
        self.outputBytes = outputBytes
    }
}

public struct ConstructorContext {
    public var initialPrivateState: Any
    public var coinPublicKeyBytes: Data
    public var signingKeyBytes: Data?

    public init(
        initialPrivateState: Any,
        coinPublicKeyBytes: Data,
        signingKeyBytes: Data? = nil
    ) {
        self.initialPrivateState = initialPrivateState
        self.coinPublicKeyBytes = coinPublicKeyBytes
        self.signingKeyBytes = signingKeyBytes
    }
}

public struct ConstructorResult {
    public var initialContractStateBytes: Data
    public var initialPrivateState: Any

    public init(
        initialContractStateBytes: Data,
        initialPrivateState: Any
    ) {
        self.initialContractStateBytes = initialContractStateBytes
        self.initialPrivateState = initialPrivateState
    }
}

// MARK: - Shared Compact stdlib nominal types

public extension CompactZswapCoinPublicKey {
    func toRuntimeValue() -> RuntimeValue {
        RuntimeValue.object(entries: [RuntimeValueEntry(key: "bytes", value: RuntimeValue.bytes(value: bytes))])
    }
}

public extension CompactContractAddress {
    func toRuntimeValue() -> RuntimeValue {
        RuntimeValue.object(entries: [RuntimeValueEntry(key: "bytes", value: RuntimeValue.bytes(value: bytes))])
    }
}

public struct CompactUserAddress {
    public let bytes: Data
    public init(bytes: Data) { self.bytes = bytes }
    public func toRuntimeValue() -> RuntimeValue {
        RuntimeValue.object(entries: [RuntimeValueEntry(key: "bytes", value: RuntimeValue.bytes(value: bytes))])
    }
}

public struct CompactMerkleTreeDigest {
    public let field: Data
    public init(field: Data) { self.field = field }
    public func toRuntimeValue() -> RuntimeValue {
        RuntimeValue.object(entries: [RuntimeValueEntry(key: "field", value: RuntimeValue.bytes(value: field))])
    }
}

public struct CompactMerkleTreePathEntry {
    public let sibling: CompactMerkleTreeDigest
    public let goes_left: Bool
    public init(sibling: CompactMerkleTreeDigest, goes_left: Bool) {
        self.sibling = sibling
        self.goes_left = goes_left
    }
    public func toRuntimeValue() -> RuntimeValue {
        RuntimeValue.object(entries: [
            RuntimeValueEntry(key: "sibling", value: sibling.toRuntimeValue()),
            RuntimeValueEntry(key: "goes_left", value: RuntimeValue.bool(value: goes_left)),
        ])
    }
}

public struct CompactEither {
    public let is_left: Bool
    public let left: CompactZswapCoinPublicKey
    public let right: CompactContractAddress

    public init(is_left: Bool, left: CompactZswapCoinPublicKey, right: CompactContractAddress) {
        self.is_left = is_left
        self.left = left
        self.right = right
    }

    public func toRuntimeValue() -> RuntimeValue {
        RuntimeValue.object(entries: [
            RuntimeValueEntry(key: "is_left", value: RuntimeValue.bool(value: is_left)),
            RuntimeValueEntry(key: "left", value: left.toRuntimeValue()),
            RuntimeValueEntry(key: "right", value: right.toRuntimeValue()),
        ])
    }

    public static func coinPublicKey(_ bytes: Data) -> CompactEither {
        CompactEither(
            is_left: true,
            left: CompactZswapCoinPublicKey(bytes: bytes),
            right: CompactContractAddress(bytes: Data(count: 32))
        )
    }

    public static func contract(_ bytes: Data) -> CompactEither {
        CompactEither(
            is_left: false,
            left: CompactZswapCoinPublicKey(bytes: Data(count: 32)),
            right: CompactContractAddress(bytes: bytes)
        )
    }
}

// MARK: - Codegen support helpers

public func decodeEmbeddedIr(_ base64: String) throws -> Data {
    guard let bytes = Data(base64Encoded: base64) else {
        throw NSError(domain: "moonproof.contract", code: 1)
    }
    return bytes
}

public func artifactFromBase64(name: String, base64: String) throws -> Artifact {
    try artifactFromBytes(name: name, runtimeIr: try decodeEmbeddedIr(base64), verifierKeys: [:])
}

public extension IrExecutable {
    func runInitialize(ctx: ConstructorContext, args: RuntimeValue) async throws -> ConstructorResult {
        let record = ConstructorContextRecord(
            initialPrivateState: ctx.initialPrivateState as! RuntimeValue,
            coinPublicKeyBytes: ctx.coinPublicKeyBytes,
            signingKeyBytes: ctx.signingKeyBytes
        )
        let res = try await initialize(ctx: record, args: args)
        return ConstructorResult(
            initialContractStateBytes: res.initialContractStateBytes,
            initialPrivateState: res.initialPrivateState
        )
    }

    func runCircuit(_ circuitName: String, ctx: CircuitContext, args: RuntimeValue) async throws -> CircuitResults {
        let record = CircuitCallContextRecord(
            contractAddressBytes: ctx.contractAddressBytes,
            privateState: ctx.privateState as! RuntimeValue,
            coinPublicKeyBytes: ctx.coinPublicKeyBytes,
            currentTimeSecs: ctx.currentTimeSecs,
            ledgerParametersBytes: ctx.ledgerParametersBytes
        )
        let res = try await executeCircuit(
            circuitName: circuitName,
            ctx: record,
            contractStateBytes: ctx.contractStateBytes,
            args: args
        )
        var nextCtx = ctx
        nextCtx.contractStateBytes = res.nextContractStateBytes
        nextCtx.privateState = res.nextPrivateState
        return CircuitResults(
            result: res.result,
            context: nextCtx,
            inputBytes: res.inputBytes,
            outputBytes: res.outputBytes
        )
    }
}

/// Shared base class for codegen-emitted typed contract handles.
open class MoonproofContractHandle {
    public let contract: Contract

    public init(contract: Contract) { self.contract = contract }

    public var address: String { contract.address() }
    public var name: String { contract.name() }

    public func state() async throws -> RuntimeValue { try await contract.state() }
    public func privateState() async throws -> RuntimeValue { try await contract.privateState() }
    public func publicState() async throws -> Data { try await contract.publicState() }
}

// MARK: - RuntimeValue Swift ergonomics

extension RuntimeValue: ExpressibleByNilLiteral {
    public init(nilLiteral: ()) {
        self = .null
    }
}

extension RuntimeValue: ExpressibleByBooleanLiteral {
    public init(booleanLiteral value: Bool) {
        self = .bool(value: value)
    }
}

extension RuntimeValue: ExpressibleByIntegerLiteral {
    public init(integerLiteral value: Int64) {
        self = .int(value: String(value))
    }
}

extension RuntimeValue: ExpressibleByStringLiteral {
    public init(stringLiteral value: String) {
        self = .str(value: value)
    }
}

extension RuntimeValue: ExpressibleByArrayLiteral {
    public init(arrayLiteral elements: RuntimeValue...) {
        self = .array(items: elements)
    }
}

public extension RuntimeValue {
    static func integer(_ value: Int64) -> RuntimeValue { .int(value: String(value)) }
    static func uinteger(_ value: UInt64) -> RuntimeValue { .int(value: String(value)) }
    static func bytesValue(_ data: Data) -> RuntimeValue { .bytes(value: data) }

    var int64Value: Int64? {
        if case .int(let s) = self { return Int64(s) }
        return nil
    }

    var uint64Value: UInt64? {
        if case .int(let s) = self { return UInt64(s) }
        return nil
    }

    var stringValue: String? {
        if case .str(let s) = self { return s }
        return nil
    }

    var boolValue: Bool? {
        if case .bool(let b) = self { return b }
        return nil
    }

    var dataValue: Data? {
        if case .bytes(let d) = self { return d }
        return nil
    }
}

// MARK: - Chain ergonomics

public extension Chain {
    func deploy(
        _ contract: String,
        as account: String? = nil,
        args: RuntimeValue? = nil,
        privateState: RuntimeValue? = nil,
        witnesses: Witnesses? = nil
    ) async throws -> Contract {
        if account == nil && args == nil && privateState == nil && witnesses == nil {
            return try await deploy(contract: contract)
        }
        return try await deployWith(
            contract: contract,
            options: DeployOptions(account: account, args: args, privateState: privateState),
            witnesses: witnesses
        )
    }

    func deploy(
        _ artifact: Artifact,
        as account: String? = nil,
        args: RuntimeValue? = nil,
        privateState: RuntimeValue? = nil,
        witnesses: Witnesses? = nil
    ) async throws -> Contract {
        if account == nil && args == nil && privateState == nil && witnesses == nil {
            return try await deployArtifact(artifact: artifact)
        }
        return try await deployArtifactWith(
            artifact: artifact,
            options: DeployOptions(account: account, args: args, privateState: privateState),
            witnesses: witnesses
        )
    }

    func join(
        _ contract: String,
        address: String,
        privateState: RuntimeValue? = nil,
        witnesses: Witnesses? = nil
    ) async throws -> Contract {
        if privateState == nil && witnesses == nil {
            return try await join(contract: contract, address: address)
        }
        return try await joinWith(
            contract: contract,
            address: address,
            privateState: privateState,
            witnesses: witnesses
        )
    }

    func join(
        _ artifact: Artifact,
        address: String,
        privateState: RuntimeValue? = nil,
        witnesses: Witnesses? = nil
    ) async throws -> Contract {
        if privateState == nil && witnesses == nil {
            return try await joinArtifact(artifact: artifact, address: address)
        }
        return try await joinArtifactWith(
            artifact: artifact,
            address: address,
            privateState: privateState,
            witnesses: witnesses
        )
    }

    /// Execute `body` inside an atomic batch; commits on normal return, aborts on error.
    func batch<T>(_ body: (UInt64) async throws -> T) async throws -> (result: T, landed: LandedTx?) {
        let batchId = try await beginBatch()
        do {
            let value = try await body(batchId)
            let landed = try await commitBatch(batchId: batchId)
            return (value, landed)
        } catch {
            try? await abortBatch(batchId: batchId)
            throw error
        }
    }

    /// Save a snapshot before running `body` and always revert afterwards.
    func withSnapshot<T>(_ body: () async throws -> T) async throws -> T {
        let snap = try await snapshot()
        do {
            let value = try await body()
            try await revert(snapshotId: snap)
            return value
        } catch {
            try? await revert(snapshotId: snap)
            throw error
        }
    }
}

// MARK: - Contract ergonomics

public extension Contract {
    func call(_ circuit: String, _ args: RuntimeValue...) async throws -> RuntimeValue {
        try await runOnLargeStack {
            try self.callSync(circuit: circuit, args: args)
        }
    }

    func tx(_ circuit: String, _ args: RuntimeValue...) async throws -> Receipt {
        try await runOnLargeStack {
            try self.txSync(circuit: circuit, args: args)
        }
    }

    func prove(_ circuit: String, _ args: RuntimeValue...) async throws -> Data {
        try await runOnLargeStack {
            try self.proveSync(circuit: circuit, args: args)
        }
    }

    func readInt64(_ field: String) async throws -> Int64 {
        let value = try await read(field: field)
        guard let n = value.int64Value else {
            throw TestkitError.InvalidArgument(details: "field `\(field)` is not an Int64: \(value)")
        }
        return n
    }

    func callVoid(_ circuit: String, args: [RuntimeValue]) async throws {
        _ = try await call(circuit: circuit, args: args)
    }

    func callBool(_ contractName: String, circuit: String, args: [RuntimeValue]) async throws -> Bool {
        let raw = try await call(circuit: circuit, args: args)
        guard case .bool(let v) = raw else {
            throw TestkitError.Call(contract: contractName, circuit: circuit, details: "expected Bool result, got \(raw)")
        }
        return v
    }

    func callData(_ contractName: String, circuit: String, args: [RuntimeValue]) async throws -> Data {
        let raw = try await call(circuit: circuit, args: args)
        guard case .bytes(let v) = raw else {
            throw TestkitError.Call(contract: contractName, circuit: circuit, details: "expected Data result, got \(raw)")
        }
        return v
    }

    func callString(_ contractName: String, circuit: String, args: [RuntimeValue]) async throws -> String {
        let raw = try await call(circuit: circuit, args: args)
        guard case .str(let v) = raw else {
            throw TestkitError.Call(contract: contractName, circuit: circuit, details: "expected String result, got \(raw)")
        }
        return v
    }

    func callUInt<T: FixedWidthInteger & UnsignedInteger>(
        _ contractName: String,
        circuit: String,
        args: [RuntimeValue],
        as type: T.Type = T.self
    ) async throws -> T {
        let raw = try await call(circuit: circuit, args: args)
        guard case .int(let s) = raw, let v = T(s) else {
            throw TestkitError.Call(contract: contractName, circuit: circuit, details: "expected \(T.self) result, got \(raw)")
        }
        return v
    }

    func callEnum<E: RawRepresentable>(
        _ contractName: String,
        circuit: String,
        args: [RuntimeValue],
        as type: E.Type = E.self
    ) async throws -> E where E.RawValue == String {
        let raw = try await call(circuit: circuit, args: args)
        guard case .str(let s) = raw, let v = E(rawValue: s) else {
            throw TestkitError.Call(contract: contractName, circuit: circuit, details: "expected \(E.self) result, got \(raw)")
        }
        return v
    }
}

// MARK: - AsyncSequence stream adapters

public extension BlockStream {
    func values() -> AsyncThrowingStream<BlockTickRaw, Error> {
        AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    while let item = try await self.next() {
                        continuation.yield(item)
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }
}

public extension ContractActionStream {
    func values() -> AsyncThrowingStream<ContractActionTickRaw, Error> {
        AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    while let item = try await self.next() {
                        continuation.yield(item)
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }
}

public extension SubmissionStream {
    func values() -> AsyncThrowingStream<SubmissionEvent, Error> {
        AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    while let item = try await self.next() {
                        continuation.yield(item)
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }
}

// MARK: - Declarative WitnessMap builder

/// Thread-safe, closure-based `Witnesses` implementation so Swift apps never
/// have to write repetitive `switch witnessName` boilerplate.
public final class WitnessMap: Witnesses, @unchecked Sendable {
    public typealias StatelessHandler = @Sendable (RuntimeValue) throws -> RuntimeValue
    public typealias StatefulHandler = @Sendable (RuntimeValue, RuntimeValue) throws -> WitnessInvocation

    private let lock = NSLock()
    private var handlers: [String: StatefulHandler] = [:]

    public init() {}

    @discardableResult
    public func on(_ name: String, _ handler: @escaping StatelessHandler) -> Self {
        lock.lock()
        handlers[name] = { args, privateState in
            let observed = try handler(args)
            return WitnessInvocation(observed: observed, nextPrivateState: privateState)
        }
        lock.unlock()
        return self
    }

    @discardableResult
    public func stateful(_ name: String, _ handler: @escaping StatefulHandler) -> Self {
        lock.lock()
        handlers[name] = handler
        lock.unlock()
        return self
    }

    @discardableResult
    public func bytes(_ name: String, _ provider: @escaping @Sendable () throws -> Data) -> Self {
        on(name) { _ in .bytes(value: try provider()) }
    }

    @discardableResult
    public func uint(_ name: String, _ provider: @escaping @Sendable () throws -> UInt64) -> Self {
        on(name) { _ in .int(value: String(try provider())) }
    }

    @discardableResult
    public func merklePath(
        _ name: String,
        _ provider: @escaping @Sendable () throws -> CompactMerklePathProof
    ) -> Self {
        on(name) { _ in try provider().runtimeValue }
    }

    public func invoke(
        witnessName: String,
        args: RuntimeValue,
        privateState: RuntimeValue
    ) throws -> WitnessInvocation {
        lock.lock()
        let handler = handlers[witnessName]
        lock.unlock()
        guard let handler else {
            throw ContractRuntimeError.Runtime(details: "unexpected witness `\(witnessName)`")
        }
        do {
            return try handler(args, privateState)
        } catch let err as ContractRuntimeError {
            throw err
        } catch {
            throw ContractRuntimeError.Runtime(details: "\(witnessName): \(error.localizedDescription)")
        }
    }
}

// MARK: - Compact off-chain crypto & transaction inspection

public enum CompactCrypto {
    /// Right-pad a UTF-8 string with zero bytes to 32 bytes (`pad(32, s)` in Compact).
    public static func pad32(_ label: String) -> Data {
        compactPad32(label: label)
    }

    /// Encode a 64-bit unsigned integer as a 32-byte little-endian Compact `Field` (`v as Field as Bytes<32>`).
    public static func fieldBytes32(_ value: UInt64) -> Data {
        compactFieldBytes32(value: value)
    }

    /// SHA-256 over concatenated byte chunks (`persistentHash<Vector<N, Bytes<32>>>` in Compact).
    public static func persistentHash(_ chunks: [Data]) -> Data {
        compactPersistentHash(chunks: chunks)
    }

    /// Decode a hex string (optional `0x` prefix) into `Data`.
    public static func fromHex(_ hex: String) -> Data? {
        let clean = hex.hasPrefix("0x") || hex.hasPrefix("0X") ? String(hex.dropFirst(2)) : hex
        guard clean.count % 2 == 0 else { return nil }
        var bytes = Data(capacity: clean.count / 2)
        var idx = clean.startIndex
        while idx < clean.endIndex {
            let next = clean.index(idx, offsetBy: 2)
            guard let byte = UInt8(clean[idx..<next], radix: 16) else { return nil }
            bytes.append(byte)
            idx = next
        }
        return bytes
    }

    /// Lowercase hex encoding of `Data`.
    public static func toHex(_ data: Data) -> String {
        data.map { String(format: "%02x", $0) }.joined()
    }

    public static func degradeToTransient(_ bytes32: Data) throws -> Data {
        try compactDegradeToTransient(bytes32: bytes32)
    }

    public static func transientHash(_ fields: [Data]) throws -> Data {
        try compactTransientHash(fields: fields)
    }

    public static func leafHash(_ leaf: Data) throws -> Data {
        try compactLeafHashBytes32(leaf: leaf)
    }

    public static func merklePath(
        depth: UInt8,
        leaves: [Data],
        leafIndex: UInt32
    ) throws -> CompactMerklePathProof {
        try compactMerkleTreePathBytes32(depth: depth, leaves: leaves, leafIndex: leafIndex)
    }

    public static func ownerEither(coinPublicKey: Data) throws -> RuntimeValue {
        try compactOwnerEitherCoinPk(coinPublicKey: coinPublicKey)
    }

    public static func ownerEither(contractAddress: Data) throws -> RuntimeValue {
        try compactOwnerEitherContract(contractAddress: contractAddress)
    }
}

public func inspectProvenTx(bytes: Data) throws -> TxInspection {
    try inspectProvenTxBytes(bytes: bytes)
}

public func inspectProvenTx(hex: String) throws -> TxInspection {
    try inspectProvenTxHex(hexStr: hex)
}
