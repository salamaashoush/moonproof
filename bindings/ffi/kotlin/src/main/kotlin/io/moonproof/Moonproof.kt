// Idiomatic Kotlin facade for Moonproof (`package io.moonproof`).
//
// Wraps the generated UniFFI bindings (`uniffi.moonproof.*`) with:
// - Suspend-first `Chain` and `Contract` handles safe for UI & server coroutines
// - Automatic Kotlin <-> `RuntimeValue` coercion (`Int`, `Long`, `BigInteger`, `String`, `ByteArray`, `List`, `Map`)
// - Scoped `chain.batch { ... }` and `chain.withSnapshot { ... }` lambdas
// - Kotlin `Flow<T>` adapters for indexer & node streams

package io.moonproof

import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow
import uniffi.moonproof.Account
import uniffi.moonproof.Artifact
import uniffi.moonproof.BlockStream
import uniffi.moonproof.BlockTickRaw
import uniffi.moonproof.ContractActionStream
import uniffi.moonproof.ContractActionTickRaw
import uniffi.moonproof.DeployOptions
import uniffi.moonproof.HolderRef
import uniffi.moonproof.LandedTx
import uniffi.moonproof.Receipt
import uniffi.moonproof.RuntimeValue
import uniffi.moonproof.RuntimeValueEntry
import uniffi.moonproof.SubmissionEvent
import uniffi.moonproof.SubmissionStream
import uniffi.moonproof.Witnesses
import java.math.BigInteger
import uniffi.moonproof.Chain as RawChain
import uniffi.moonproof.Contract as RawContract

/** NIGHT, the native unshielded token string (64 zero hex digits). */
val NIGHT: String by lazy { uniffi.moonproof.nightToken() }

/** Open a fresh in-process simulator resolved from the working directory (or `MOONPROOF_PROJECT_ROOT`). */
fun simulator(projectRoot: String? = null): Chain =
    Chain(
        if (projectRoot != null) uniffi.moonproof.simulatorAt(projectRoot)
        else uniffi.moonproof.simulator(),
    )

/** Connect asynchronously to a configured network. */
suspend fun connect(
    network: String? = null,
    wallet: String? = null,
    projectRoot: String? = null,
): Chain =
    Chain(
        if (projectRoot != null) uniffi.moonproof.connectAt(projectRoot, network, wallet)
        else uniffi.moonproof.connect(network, wallet),
    )

/** Connect directly to a live Midnight network without requiring `moonproof.toml`. */
suspend fun connectEndpoint(
    indexerUri: String,
    nodeWsUrl: String,
    networkId: String = "undeployed",
    proofServerUrl: String? = null,
    walletMnemonic: String? = null,
    walletSeedHex: String? = null,
): Chain =
    Chain(
        uniffi.moonproof.connectEndpoint(
            uniffi.moonproof.NetworkEndpointConfig(
                indexerUri = indexerUri,
                nodeWsUrl = nodeWsUrl,
                networkId = networkId,
                proofServerUrl = proofServerUrl,
                walletMnemonic = walletMnemonic,
                walletSeedHex = walletSeedHex,
            ),
        ),
    )

/** Open the chain selected by `MOONPROOF_CHAIN` (`simulator` by default). */
suspend fun chainFromEnv(): Chain = Chain(uniffi.moonproof.chainFromEnv())

/** Load a compiled contract artifact from `.compact`, `managed/<name>/`, or `runtime-ir.cbor`. */
fun load(path: String): Artifact = uniffi.moonproof.loadArtifact(path)

/** Construct an [Artifact] directly from raw `runtime-ir.cbor` bytes and verifier keys. */
fun artifactFromBytes(
    name: String,
    runtimeIr: ByteArray,
    verifierKeys: Map<String, ByteArray> = emptyMap(),
): Artifact = uniffi.moonproof.artifactFromBytes(name, runtimeIr, verifierKeys)

/** Convert a native Kotlin value into a Moonproof [RuntimeValue]. */
fun Any?.toRuntimeValue(): RuntimeValue = when (this) {
    null -> RuntimeValue.Null
    is RuntimeValue -> this
    is Boolean -> RuntimeValue.Bool(this)
    is Byte -> RuntimeValue.Int(this.toString())
    is Short -> RuntimeValue.Int(this.toString())
    is Int -> RuntimeValue.Int(this.toString())
    is Long -> RuntimeValue.Int(this.toString())
    is ULong -> RuntimeValue.Int(this.toString())
    is BigInteger -> RuntimeValue.Int(this.toString())
    is ByteArray -> RuntimeValue.Bytes(this)
    is String -> RuntimeValue.Str(this)
    is List<*> -> RuntimeValue.Array(this.map { it.toRuntimeValue() })
    is Map<*, *> -> RuntimeValue.Object(
        this.entries.map { (k, v) -> RuntimeValueEntry(k.toString(), v.toRuntimeValue()) },
    )
    else -> throw IllegalArgumentException("cannot convert ${this::class.qualifiedName} to RuntimeValue")
}

/** Convert a Moonproof [RuntimeValue] into a native Kotlin value. */
fun RuntimeValue.toNative(): Any? = when (this) {
    is RuntimeValue.Null -> null
    is RuntimeValue.Bool -> value
    is RuntimeValue.Int -> BigInteger(value)
    is RuntimeValue.Bytes -> value
    is RuntimeValue.Str -> value
    is RuntimeValue.Array -> items.map { it.toNative() }
    is RuntimeValue.Object -> entries.associate { it.key to it.value.toNative() }
}

fun RuntimeValue.asLong(): Long = when (this) {
    is RuntimeValue.Int -> value.toLong()
    else -> throw IllegalStateException("expected RuntimeValue.Int, got $this")
}

fun RuntimeValue.asBigInteger(): BigInteger = when (this) {
    is RuntimeValue.Int -> BigInteger(value)
    else -> throw IllegalStateException("expected RuntimeValue.Int, got $this")
}

/** Deployed or joined contract handle on a [Chain]. */
class Contract internal constructor(
    val raw: RawContract,
    private val activeBatch: () -> ULong?,
) : AutoCloseable {
    val name: String get() = raw.name()
    val address: String get() = raw.address()
    val holder: HolderRef get() = raw.holder()
    val account: Account get() = raw.account()

    fun asAccount(name: String): Contract = Contract(raw.asAccount(name), activeBatch)

    suspend fun call(circuit: String, vararg args: Any?): Any? {
        val rvArgs = args.map { it.toRuntimeValue() }
        val batchId = activeBatch()
        val rv = if (batchId != null) {
            raw.callInBatch(batchId, circuit, rvArgs).result()
        } else {
            raw.call(circuit, rvArgs)
        }
        return rv.toNative()
    }

    suspend fun tx(circuit: String, vararg args: Any?): Receipt {
        val rvArgs = args.map { it.toRuntimeValue() }
        val batchId = activeBatch()
        return if (batchId != null) {
            raw.callInBatch(batchId, circuit, rvArgs)
        } else {
            raw.tx(circuit, rvArgs)
        }
    }

    /** Generate an unbalanced, ZK-proven `ProvenTx` payload without submitting. */
    suspend fun prove(circuit: String, vararg args: Any?): ByteArray =
        raw.prove(circuit, args.map { it.toRuntimeValue() })

    /** Extract a live Merkle path for `leaf` from a `MerkleTree`/`HistoricMerkleTree` ledger field. */
    suspend fun merklePath(field: String, leaf: Any?, index: ULong? = null): RuntimeValue? =
        raw.merklePath(field, leaf.toRuntimeValue(), index)

    suspend fun read(field: String): Any? = raw.read(field).toNative()

    suspend fun readLong(field: String): Long = raw.read(field).asLong()

    suspend fun readBigInt(field: String): BigInteger = raw.read(field).asBigInteger()

    @Suppress("UNCHECKED_CAST")
    suspend fun state(): Map<String, Any?> = raw.state().toNative() as Map<String, Any?>

    suspend fun privateState(): Any? = raw.privateState().toNative()

    suspend fun publicState(): ByteArray = raw.publicState()

    suspend fun mintedToken(domainSep: ByteArray): String = raw.mintedToken(domainSep)

    suspend fun exposes(secret: ByteArray): Boolean = raw.exposesBytes(secret)
    suspend fun exposes(secret: String): Boolean = raw.exposesString(secret)
    suspend fun exposes(secret: Long): Boolean = raw.exposesInt(secret.toString())
    suspend fun exposes(secret: BigInteger): Boolean = raw.exposesInt(secret.toString())

    suspend fun removeVerifierKey(circuit: String): LandedTx? = raw.removeVerifierKey(circuit)
    suspend fun insertVerifierKey(circuit: String, verifierKey: ByteArray): LandedTx? =
        raw.insertVerifierKey(circuit, verifierKey)
    suspend fun replaceAuthority(signingKey: ByteArray): LandedTx? = raw.replaceAuthority(signingKey)

    override fun close() = raw.close()
}

/** Simulator or live network chain. */
class Chain internal constructor(val raw: RawChain) : AutoCloseable {
    private var currentBatch: ULong? = null

    val kind: String get() = raw.kind()

    suspend fun deploy(
        contract: String,
        account: String? = null,
        args: Any? = null,
        privateState: Any? = null,
        witnesses: Witnesses? = null,
    ): Contract {
        val handle = if (account == null && args == null && privateState == null && witnesses == null) {
            raw.deploy(contract)
        } else {
            raw.deployWith(
                contract,
                DeployOptions(account, args?.toRuntimeValue(), privateState?.toRuntimeValue()),
                witnesses,
            )
        }
        return Contract(handle) { currentBatch }
    }

    suspend fun deploy(
        artifact: Artifact,
        account: String? = null,
        args: Any? = null,
        privateState: Any? = null,
        witnesses: Witnesses? = null,
    ): Contract {
        val handle = if (account == null && args == null && privateState == null && witnesses == null) {
            raw.deployArtifact(artifact)
        } else {
            raw.deployArtifactWith(
                artifact,
                DeployOptions(account, args?.toRuntimeValue(), privateState?.toRuntimeValue()),
                witnesses,
            )
        }
        return Contract(handle) { currentBatch }
    }

    suspend fun join(
        contract: String,
        address: String,
        privateState: Any? = null,
        witnesses: Witnesses? = null,
    ): Contract {
        val handle = if (privateState == null && witnesses == null) {
            raw.join(contract, address)
        } else {
            raw.joinWith(contract, address, privateState?.toRuntimeValue(), witnesses)
        }
        return Contract(handle) { currentBatch }
    }

    suspend fun join(
        artifact: Artifact,
        address: String,
        privateState: Any? = null,
        witnesses: Witnesses? = null,
    ): Contract {
        val handle = if (privateState == null && witnesses == null) {
            raw.joinArtifact(artifact, address)
        } else {
            raw.joinArtifactWith(artifact, address, privateState?.toRuntimeValue(), witnesses)
        }
        return Contract(handle) { currentBatch }
    }

    fun account(name: String): Account = raw.account(name)

    fun holderForAccount(name: String): HolderRef = raw.holderForAccount(name)

    suspend fun fund(holder: HolderRef, amount: Long, token: String? = null) =
        raw.fund(holder, amount.toString(), token)

    suspend fun fund(holder: HolderRef, amount: BigInteger, token: String? = null) =
        raw.fund(holder, amount.toString(), token)

    suspend fun fund(accountName: String, amount: Long, token: String? = null) =
        raw.fund(raw.holderForAccount(accountName), amount.toString(), token)

    suspend fun balance(holder: HolderRef, token: String? = null): BigInteger =
        BigInteger(raw.balance(holder, token))

    suspend fun balance(accountName: String, token: String? = null): BigInteger =
        BigInteger(raw.balance(raw.holderForAccount(accountName), token))

    suspend fun now(): ULong = raw.now()

    suspend fun advance(seconds: ULong) = raw.advance(seconds)

    suspend fun snapshot(): ULong = raw.snapshot()

    suspend fun revert(snapshotId: ULong) = raw.revert(snapshotId)

    /** Execute [block] inside an atomic batch; commits on normal completion, aborts on exception. */
    suspend fun <T> batch(block: suspend (ULong) -> T): Pair<T, LandedTx?> {
        val batchId = raw.beginBatch()
        val prev = currentBatch
        currentBatch = batchId
        val result = try {
            block(batchId)
        } catch (t: Throwable) {
            currentBatch = prev
            raw.abortBatch(batchId)
            throw t
        }
        currentBatch = prev
        val landed = raw.commitBatch(batchId)
        return result to landed
    }

    /** Save a snapshot before [block] and always revert afterwards. */
    suspend fun <T> withSnapshot(block: suspend () -> T): T {
        val snap = raw.snapshot()
        return try {
            block()
        } finally {
            raw.revert(snap)
        }
    }

    override fun close() = raw.close()
}

/** Adapt a UniFFI [BlockStream] into a cold Kotlin [Flow]. */
fun BlockStream.asFlow(): Flow<BlockTickRaw> = flow {
    while (true) {
        val item = next() ?: break
        emit(item)
    }
}

/** Adapt a UniFFI [ContractActionStream] into a cold Kotlin [Flow]. */
fun ContractActionStream.asFlow(): Flow<ContractActionTickRaw> = flow {
    while (true) {
        val item = next() ?: break
        emit(item)
    }
}

/** Adapt a UniFFI [SubmissionStream] into a cold Kotlin [Flow]. */
fun SubmissionStream.asFlow(): Flow<SubmissionEvent> = flow {
    while (true) {
        val item = next() ?: break
        emit(item)
    }
}

/** Declarative Kotlin DSL builder for Compact contract [Witnesses]. */
class WitnessMap : Witnesses {
    private val handlers = java.util.concurrent.ConcurrentHashMap<String, (RuntimeValue, RuntimeValue) -> uniffi.moonproof.WitnessInvocation>()

    fun on(name: String, provider: (Any?) -> Any?): WitnessMap {
        handlers[name] = { args, ps ->
            val result = provider(args.toNative())
            val observed = if (result is uniffi.moonproof.CompactMerklePathProof) {
                result.runtimeValue
            } else {
                result.toRuntimeValue()
            }
            uniffi.moonproof.WitnessInvocation(observed = observed, nextPrivateState = ps)
        }
        return this
    }

    fun value(name: String, provider: () -> Any?): WitnessMap = on(name) { provider() }

    override fun invoke(
        witnessName: String,
        args: RuntimeValue,
        privateState: RuntimeValue,
    ): uniffi.moonproof.WitnessInvocation {
        val handler = handlers[witnessName]
            ?: throw uniffi.moonproof.ContractRuntimeException.Runtime("unexpected witness `$witnessName`")
        return handler(args, privateState)
    }
}

/** Build a declarative [WitnessMap] using Kotlin DSL syntax. */
fun witnesses(block: WitnessMap.() -> Unit): WitnessMap = WitnessMap().apply(block)

/** Build an off-chain Compact `MerkleTreePath<depth, Bytes<32>>` proof. */
fun compactMerklePath(
    depth: UByte,
    leaves: List<ByteArray>,
    leafIndex: UInt,
): uniffi.moonproof.CompactMerklePathProof =
    uniffi.moonproof.compactMerkleTreePathBytes32(depth, leaves, leafIndex)

/** Compact off-chain cryptography and encoding helpers matching Compact builtins. */
object CompactCrypto {
    fun pad32(label: String): ByteArray = uniffi.moonproof.compactPad32(label)
    fun fieldBytes32(value: ULong): ByteArray = uniffi.moonproof.compactFieldBytes32(value)
    fun persistentHash(chunks: List<ByteArray>): ByteArray = uniffi.moonproof.compactPersistentHash(chunks)
    fun degradeToTransient(bytes32: ByteArray): ByteArray = uniffi.moonproof.compactDegradeToTransient(bytes32)
    fun transientHash(fields: List<ByteArray>): ByteArray = uniffi.moonproof.compactTransientHash(fields)
    fun leafHash(leaf: ByteArray): ByteArray = uniffi.moonproof.compactLeafHashBytes32(leaf)
    fun merklePath(depth: UByte, leaves: List<ByteArray>, leafIndex: UInt): uniffi.moonproof.CompactMerklePathProof =
        uniffi.moonproof.compactMerkleTreePathBytes32(depth, leaves, leafIndex)
    fun ownerEitherCoinPk(coinPublicKey: ByteArray): RuntimeValue =
        uniffi.moonproof.compactOwnerEitherCoinPk(coinPublicKey)
    fun ownerEitherContract(contractAddress: ByteArray): RuntimeValue =
        uniffi.moonproof.compactOwnerEitherContract(contractAddress)
}

/** Decode and structurally inspect a hex-encoded `ProvenTx`. */
fun inspectProvenTx(hex: String): uniffi.moonproof.TxInspection =
    uniffi.moonproof.inspectProvenTxHex(hex)

/** Decode and structurally inspect a byte-encoded `ProvenTx`. */
fun inspectProvenTx(bytes: ByteArray): uniffi.moonproof.TxInspection =
    uniffi.moonproof.inspectProvenTxBytes(bytes)

// Shared execution context records and base handle for codegen-emitted contracts.

data class CircuitContext(
    val contractAddressBytes: ByteArray,
    val contractStateBytes: ByteArray,
    val privateState: Any,
    val coinPublicKeyBytes: ByteArray,
    val currentTimeSecs: Long,
    val ledgerParametersBytes: ByteArray? = null,
)

data class CircuitResults(
    val result: Any,
    val context: CircuitContext,
    val inputBytes: ByteArray,
    val outputBytes: ByteArray,
)

data class ConstructorContext(
    val initialPrivateState: Any,
    val coinPublicKeyBytes: ByteArray,
    val signingKeyBytes: ByteArray? = null,
)

data class ConstructorResult(
    val initialContractStateBytes: ByteArray,
    val initialPrivateState: Any,
)

suspend fun uniffi.moonproof.IrExecutable.runInitialize(
    ctx: ConstructorContext,
    args: RuntimeValue,
): ConstructorResult {
    val record = uniffi.moonproof.ConstructorContextRecord(
        initialPrivateState = ctx.initialPrivateState as RuntimeValue,
        coinPublicKeyBytes = ctx.coinPublicKeyBytes,
        signingKeyBytes = ctx.signingKeyBytes,
    )
    val res = initialize(record, args)
    return ConstructorResult(
        initialContractStateBytes = res.initialContractStateBytes,
        initialPrivateState = res.initialPrivateState,
    )
}

suspend fun uniffi.moonproof.IrExecutable.runCircuit(
    circuitName: String,
    ctx: CircuitContext,
    args: RuntimeValue,
): CircuitResults {
    val record = uniffi.moonproof.CircuitCallContextRecord(
        contractAddressBytes = ctx.contractAddressBytes,
        privateState = ctx.privateState as RuntimeValue,
        coinPublicKeyBytes = ctx.coinPublicKeyBytes,
        currentTimeSecs = ctx.currentTimeSecs,
        ledgerParametersBytes = ctx.ledgerParametersBytes,
    )
    val res = executeCircuit(circuitName, record, ctx.contractStateBytes, args)
    val nextCtx = ctx.copy(
        contractStateBytes = res.nextContractStateBytes,
        privateState = res.nextPrivateState,
    )
    return CircuitResults(
        result = res.result,
        context = nextCtx,
        inputBytes = res.inputBytes,
        outputBytes = res.outputBytes,
    )
}

open class ContractHandle(val contract: Contract) : AutoCloseable {
    val address: String get() = contract.address
    val name: String get() = contract.name

    suspend fun state(): Map<String, Any?> = contract.state()
    suspend fun privateState(): Any? = contract.privateState()
    suspend fun publicState(): ByteArray = contract.publicState()

    override fun close() = contract.close()
}
