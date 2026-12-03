// Idiomatic Kotlin facade for Moonproof (`package io.moonproof`).
//
// Wraps the generated UniFFI bindings (`uniffi.moonproof.*`) with:
// - Suspend-first `Chain` and `Contract` handles safe for UI & server coroutines
// - Automatic Kotlin <-> `RuntimeValue` coercion (`Int`, `Long`, `BigInteger`, `String`, `ByteArray`, `List`, `Map`)
// - Scoped `chain.batch { ... }` and `chain.withSnapshot { ... }` lambdas
// - Kotlin `Flow<T>` adapters for indexer & node streams

package io.moonproof

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow
import uniffi.moonproof.Account
import uniffi.moonproof.Artifact
import uniffi.moonproof.BlockStream
import uniffi.moonproof.BlockTickRaw
import uniffi.moonproof.CallWithDiffResult
import uniffi.moonproof.CircuitProfileRecord
import uniffi.moonproof.ContractActionStream
import uniffi.moonproof.ContractActionTickRaw
import uniffi.moonproof.ContractStateDiffRecord
import uniffi.moonproof.DeployOptions
import uniffi.moonproof.HolderRef
import uniffi.moonproof.InvariantActionSpec
import uniffi.moonproof.InvariantConfigRecord
import uniffi.moonproof.InvariantReportDto
import uniffi.moonproof.InvariantSession
import uniffi.moonproof.InvariantStep
import uniffi.moonproof.LandedTx
import uniffi.moonproof.LedgerContractSnapshotRecord
import uniffi.moonproof.Receipt
import uniffi.moonproof.RuntimeValue
import uniffi.moonproof.RuntimeValueEntry
import uniffi.moonproof.StaticAuditReportRecord
import uniffi.moonproof.SubmissionEvent
import uniffi.moonproof.SubmissionStream
import uniffi.moonproof.WitnessCallRecord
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

/** Run the static `MP001`–`MP005` privacy auditor over this artifact's runtime IR. */
fun Artifact.audit(): StaticAuditReportRecord = staticAudit()

/** Convert a native Kotlin value into a Moonproof [RuntimeValue]. */
fun Any?.toRuntimeValue(): RuntimeValue = when (this) {
    null -> RuntimeValue.Null
    is RuntimeValue -> this
    is uniffi.moonproof.CompactMerklePathProof -> this.runtimeValue
    is Boolean -> RuntimeValue.Bool(this)
    is Byte -> RuntimeValue.Int(this.toString())
    is UByte -> RuntimeValue.Int(this.toString())
    is Short -> RuntimeValue.Int(this.toString())
    is UShort -> RuntimeValue.Int(this.toString())
    is Int -> RuntimeValue.Int(this.toString())
    is UInt -> RuntimeValue.Int(this.toString())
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

    /** Call [circuit] and return both the [Receipt] and structured per-contract ledger diffs. */
    suspend fun callWithDiff(circuit: String, vararg args: Any?): CallWithDiffResult =
        raw.callWithDiff(circuit, args.map { it.toRuntimeValue() })

    /** Alias for [callWithDiff] matching [tx] naming. */
    suspend fun txWithDiff(circuit: String, vararg args: Any?): CallWithDiffResult =
        callWithDiff(circuit, *args)

    /** Configure a dynamic constant witness override preserving private state unchanged. */
    suspend fun setWitness(name: String, value: Any?) =
        raw.setWitness(name, value.toRuntimeValue())

    /** Configure a dynamic constant witness override and rotate private state. */
    suspend fun setWitnessWithState(name: String, value: Any?, nextPrivateState: Any?) =
        raw.setWitnessWithState(name, value.toRuntimeValue(), nextPrivateState.toRuntimeValue())

    /** Configure a scripted witness sequence yielding [values] in order across invocations. */
    suspend fun setWitnessSequence(name: String, values: List<Any?>) =
        raw.setWitnessSequence(name, values.map { it.toRuntimeValue() })

    /** Configure a scripted witness sequence yielding [values] in order across invocations. */
    suspend fun setWitnessSequence(name: String, vararg values: Any?) =
        setWitnessSequence(name, values.asList())

    /** Remove any dynamic witness override for [name]. */
    suspend fun removeWitness(name: String) = raw.removeWitness(name)

    /** Remove all dynamic witness overrides on this contract handle. */
    suspend fun clearWitnesses() = raw.clearWitnesses()

    /** Return all recorded witness invocations on this contract handle in call order. */
    suspend fun witnessCalls(): List<WitnessCallRecord> = raw.witnessCalls()

    /** Clear the recorded witness invocation log on this contract handle. */
    suspend fun clearWitnessLog() = raw.clearWitnessLog()

    /** Snapshot dynamic witness overrides, sequence cursors, and call log. */
    suspend fun snapshotWitnesses(): ULong = raw.snapshotWitnesses()

    /** Restore dynamic witness overrides, sequence cursors, and call log from [snapshotId]. */
    suspend fun revertWitnesses(snapshotId: ULong) = raw.revertWitnesses(snapshotId)

    /** Apply temporary witness [overrides] for [block] and always revert afterwards. */
    suspend fun <T> withWitness(overrides: Map<String, Any?>, block: suspend () -> T): T {
        val snap = raw.snapshotWitnesses()
        return try {
            for ((name, value) in overrides) {
                raw.setWitness(name, value.toRuntimeValue())
            }
            block()
        } finally {
            raw.revertWitnesses(snap)
        }
    }

    /** Apply temporary witness [overrides] for [block] and always revert afterwards. */
    suspend fun <T> withWitness(vararg overrides: Pair<String, Any?>, block: suspend () -> T): T =
        withWitness(overrides.toMap(), block)

    /** Run the static `MP001`–`MP005` privacy auditor over this contract's artifact. */
    suspend fun staticAudit(): StaticAuditReportRecord = raw.staticAudit()

    /** Alias for [staticAudit]. */
    suspend fun audit(): StaticAuditReportRecord = raw.staticAudit()

    /** Run the static `MP001`–`MP005` privacy auditor and throw if any medium/high finding exists. */
    suspend fun assertPrivacyClean(): StaticAuditReportRecord = raw.assertPrivacyClean()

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

    suspend fun fund(account: Account, amount: Long, token: String? = null) =
        raw.fund(HolderRef.User(account.userAddressHex), amount.toString(), token)

    suspend fun fund(account: Account, amount: BigInteger, token: String? = null) =
        raw.fund(HolderRef.User(account.userAddressHex), amount.toString(), token)

    suspend fun deal(holder: HolderRef, amount: Long, token: String? = null) =
        raw.deal(holder, amount.toString(), token)

    suspend fun deal(holder: HolderRef, amount: BigInteger, token: String? = null) =
        raw.deal(holder, amount.toString(), token)

    suspend fun deal(holder: HolderRef, amount: String, token: String? = null) =
        raw.deal(holder, amount, token)

    suspend fun deal(accountName: String, amount: Long, token: String? = null) =
        raw.deal(raw.holderForAccount(accountName), amount.toString(), token)

    suspend fun deal(accountName: String, amount: BigInteger, token: String? = null) =
        raw.deal(raw.holderForAccount(accountName), amount.toString(), token)

    suspend fun deal(accountName: String, amount: String, token: String? = null) =
        raw.deal(raw.holderForAccount(accountName), amount, token)

    suspend fun deal(account: Account, amount: Long, token: String? = null) =
        raw.deal(HolderRef.User(account.userAddressHex), amount.toString(), token)

    suspend fun deal(account: Account, amount: BigInteger, token: String? = null) =
        raw.deal(HolderRef.User(account.userAddressHex), amount.toString(), token)

    suspend fun balance(holder: HolderRef, token: String? = null): BigInteger =
        BigInteger(raw.balance(holder, token))

    suspend fun balance(accountName: String, token: String? = null): BigInteger =
        BigInteger(raw.balance(raw.holderForAccount(accountName), token))

    suspend fun balance(account: Account, token: String? = null): BigInteger =
        BigInteger(raw.balance(HolderRef.User(account.userAddressHex), token))

    suspend fun now(): ULong = raw.now()

    suspend fun advance(seconds: ULong) = raw.advance(seconds)

    suspend fun advance(seconds: Long) {
        require(seconds >= 0L) { "seconds must be >= 0, got $seconds" }
        raw.advance(seconds.toULong())
    }

    suspend fun warp(timestampSecs: ULong) = raw.warp(timestampSecs)

    suspend fun warp(timestampSecs: Long) {
        require(timestampSecs >= 0L) { "timestampSecs must be >= 0, got $timestampSecs" }
        raw.warp(timestampSecs.toULong())
    }

    /** Enable or disable live ZKIR v3.2 verification on subsequent calls. Simulator only. */
    fun setZkirCheck(enabled: Boolean) = raw.setZkirCheck(enabled)

    /** Whether live ZKIR v3.2 verification is currently enabled on this chain. */
    fun zkirCheckEnabled(): Boolean = raw.zkirCheckEnabled()

    /** Override the caller account for the next call only. Simulator only. */
    suspend fun prank(account: Account) = raw.prank(account)

    /** Override the caller account by name for the next call only. Simulator only. */
    suspend fun prank(accountName: String) = raw.prank(raw.account(accountName))

    /** Override the caller account for all subsequent calls until [stopPrank]. Simulator only. */
    suspend fun startPrank(account: Account) = raw.startPrank(account)

    /** Override the caller account by name for all subsequent calls until [stopPrank]. Simulator only. */
    suspend fun startPrank(accountName: String) = raw.startPrank(raw.account(accountName))

    /** Clear any active one-shot or persistent caller prank. Simulator only. */
    suspend fun stopPrank() = raw.stopPrank()

    /** Override the caller account for the duration of [block], always calling [stopPrank] afterwards. */
    suspend fun <T> withPrank(account: Account, block: suspend () -> T): T {
        raw.startPrank(account)
        return try {
            block()
        } finally {
            raw.stopPrank()
        }
    }

    /** Override the caller account by name for the duration of [block], always calling [stopPrank] afterwards. */
    suspend fun <T> withPrank(accountName: String, block: suspend () -> T): T =
        withPrank(raw.account(accountName), block)

    suspend fun snapshot(): ULong = raw.snapshot()

    suspend fun revert(snapshotId: ULong) = raw.revert(snapshotId)

    /** Compute structured per-contract ledger state diffs since [snapshotId]. Simulator only. */
    suspend fun diffSince(snapshotId: ULong): List<ContractStateDiffRecord> =
        raw.diffSince(snapshotId)

    /** Aggregated 5D circuit execution profile rows across all recorded calls. Simulator only. */
    suspend fun profilerSummary(): List<CircuitProfileRecord> = raw.profilerSummary()

    /** Render the 5D circuit execution profile as a Markdown/ASCII table. Simulator only. */
    suspend fun profilerTable(): String = raw.profilerTable()

    /** Render the 5D circuit execution profile as JSON. Simulator only. */
    suspend fun profilerJson(): String = raw.profilerJson()

    /** Clear all recorded profiler samples. Simulator only. */
    suspend fun resetProfiler() = raw.resetProfiler()

    /** Inspect every declared ledger field across every deployed contract on this chain. Simulator only. */
    suspend fun inspectAllLedgers(): List<LedgerContractSnapshotRecord> = raw.inspectAllLedgers()

    /** Start a low-level pull-stepper stateful invariant fuzzing session over this chain. */
    fun beginInvariants(
        actions: List<InvariantActionSpec>,
        invariantNames: List<String>,
        config: InvariantConfigRecord,
    ): InvariantSession = raw.beginInvariants(actions, invariantNames, config)

    /** Run a stateful invariant fuzzing campaign using an explicit [InvariantConfigRecord]. */
    suspend fun invariants(
        config: InvariantConfigRecord,
        block: InvariantSuiteBuilder.() -> Unit,
    ): InvariantReportDto {
        val suite = InvariantSuiteBuilder().apply(block)
        require(suite.actions.isNotEmpty()) { "invariants suite must register at least one action" }
        require(suite.invariants.isNotEmpty()) { "invariants suite must register at least one invariant" }
        val actionSpecs = suite.actions.map { it.spec }
        val invariantNames = suite.invariants.map { it.name }
        return raw.beginInvariants(actionSpecs, invariantNames, config).use { session ->
            while (true) {
                when (val step = session.nextStep()) {
                    is InvariantStep.RunAction -> {
                        val entry = suite.actions[step.actionIndex.toInt()]
                        try {
                            val outcome = entry.handler(step.stepSeed)
                            val detail = when (outcome) {
                                null, Unit -> ""
                                is String -> outcome
                                else -> outcome.toString()
                            }
                            session.submitAction(true, detail)
                        } catch (e: CancellationException) {
                            throw e
                        } catch (e: VirtualMachineError) {
                            throw e
                        } catch (t: Throwable) {
                            session.submitAction(false, t.message ?: t.toString())
                        }
                    }
                    is InvariantStep.CheckInvariant -> {
                        val entry = suite.invariants[step.invariantIndex.toInt()]
                        try {
                            entry.handler()
                            session.submitInvariant(null)
                        } catch (e: CancellationException) {
                            throw e
                        } catch (e: VirtualMachineError) {
                            throw e
                        } catch (t: Throwable) {
                            session.submitInvariant(t.message ?: t.toString())
                        }
                    }
                    is InvariantStep.Finished -> return@use step.report
                }
            }
            @Suppress("UNREACHABLE_CODE")
            error("unreachable")
        }
    }

    /** Run a stateful invariant fuzzing campaign with signed [Int]/[Long] parameters. */
    suspend fun invariants(
        runs: Int = 32,
        depth: Int = 16,
        seed: Long = 0x5EED_0001L,
        maxShrinkSteps: Int = 64,
        block: InvariantSuiteBuilder.() -> Unit,
    ): InvariantReportDto {
        require(runs >= 0) { "runs must be >= 0, got $runs" }
        require(depth >= 0) { "depth must be >= 0, got $depth" }
        require(maxShrinkSteps >= 0) { "maxShrinkSteps must be >= 0, got $maxShrinkSteps" }
        return invariants(
            InvariantConfigRecord(
                runs = runs.toUInt(),
                depth = depth.toUInt(),
                seed = seed.toULong(),
                maxShrinkSteps = maxShrinkSteps.toUInt(),
            ),
            block,
        )
    }

    /** Run a stateful invariant fuzzing campaign with unsigned [UInt]/[ULong] parameters. */
    suspend fun invariants(
        runs: UInt,
        depth: UInt = 16u,
        seed: ULong = 0x5EED_0001uL,
        maxShrinkSteps: UInt = 64u,
        block: InvariantSuiteBuilder.() -> Unit,
    ): InvariantReportDto = invariants(
        InvariantConfigRecord(
            runs = runs,
            depth = depth,
            seed = seed,
            maxShrinkSteps = maxShrinkSteps,
        ),
        block,
    )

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

/** DSL scope marker for [Chain.invariants] suites. */
@DslMarker
annotation class InvariantDsl

/** Type-safe Kotlin DSL builder for stateful invariant fuzzing campaigns via [Chain.invariants]. */
@InvariantDsl
class InvariantSuiteBuilder internal constructor() {
    internal data class ActionEntry(
        val spec: InvariantActionSpec,
        val handler: suspend (ULong) -> Any?,
    )

    internal data class InvariantEntry(
        val name: String,
        val handler: suspend () -> Unit,
    )

    internal val actions = mutableListOf<ActionEntry>()
    internal val invariants = mutableListOf<InvariantEntry>()

    /** Register a weighted action invoked with a deterministic per-step [ULong] seed. */
    fun action(name: String, weight: UInt = 1u, block: suspend (ULong) -> Any?) {
        require(weight > 0u) { "action `$name` weight must be > 0" }
        actions += ActionEntry(InvariantActionSpec(name = name, weight = weight), block)
    }

    /** Register a weighted action using a signed [Int] weight. */
    fun action(name: String, weight: Int, block: suspend (ULong) -> Any?) {
        require(weight > 0) { "action `$name` weight must be > 0, got $weight" }
        action(name, weight.toUInt(), block)
    }

    /** Register an invariant predicate checked after every non-reverted action step. */
    fun invariant(name: String, block: suspend () -> Unit) {
        invariants += InvariantEntry(name, block)
    }
}

open class ContractHandle(val contract: Contract) : AutoCloseable {
    val address: String get() = contract.address
    val name: String get() = contract.name

    suspend fun state(): Map<String, Any?> = contract.state()
    suspend fun privateState(): Any? = contract.privateState()
    suspend fun publicState(): ByteArray = contract.publicState()

    suspend fun callWithDiff(circuit: String, vararg args: Any?): CallWithDiffResult =
        contract.callWithDiff(circuit, *args)

    suspend fun txWithDiff(circuit: String, vararg args: Any?): CallWithDiffResult =
        contract.txWithDiff(circuit, *args)

    suspend fun setWitness(name: String, value: Any?) = contract.setWitness(name, value)

    suspend fun setWitnessWithState(name: String, value: Any?, nextPrivateState: Any?) =
        contract.setWitnessWithState(name, value, nextPrivateState)

    suspend fun setWitnessSequence(name: String, values: List<Any?>) =
        contract.setWitnessSequence(name, values)

    suspend fun setWitnessSequence(name: String, vararg values: Any?) =
        contract.setWitnessSequence(name, *values)

    suspend fun removeWitness(name: String) = contract.removeWitness(name)

    suspend fun clearWitnesses() = contract.clearWitnesses()

    suspend fun witnessCalls(): List<WitnessCallRecord> = contract.witnessCalls()

    suspend fun clearWitnessLog() = contract.clearWitnessLog()

    suspend fun snapshotWitnesses(): ULong = contract.snapshotWitnesses()

    suspend fun revertWitnesses(snapshotId: ULong) = contract.revertWitnesses(snapshotId)

    suspend fun <T> withWitness(overrides: Map<String, Any?>, block: suspend () -> T): T =
        contract.withWitness(overrides, block)

    suspend fun <T> withWitness(vararg overrides: Pair<String, Any?>, block: suspend () -> T): T =
        contract.withWitness(*overrides, block = block)

    suspend fun staticAudit(): StaticAuditReportRecord = contract.staticAudit()

    suspend fun audit(): StaticAuditReportRecord = contract.audit()

    suspend fun assertPrivacyClean(): StaticAuditReportRecord = contract.assertPrivacyClean()

    override fun close() = contract.close()
}
