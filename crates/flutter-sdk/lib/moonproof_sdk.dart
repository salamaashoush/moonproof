/// Unified Moonproof SDK for Flutter & Dart.
///
/// Re-exports the idiomatic Dart wrappers (`MoonproofSdk`, `MoonproofChain`,
/// `MoonproofContract`, `MoonproofArtifact`, `MoonproofReceipt`,
/// `MoonproofCallWithDiff`, `MoonproofWitnesses`, `MoonproofValue`,
/// `InvariantSuite`, `CompactCrypto`) alongside the typed Rust bridge surfaces
/// for Foundry testing, Keystore, Wallet, Prover, and IndexerClient.
library moonproof_sdk;

export 'src/chain.dart';
export 'src/compact_types.dart';
export 'src/crypto.dart';
export 'src/foundry.dart';
export 'src/generated/api/chain.dart'
    show
        Account,
        ActionRecordDto,
        Artifact,
        BalanceChange,
        CallEffects,
        CallWithDiffDto,
        CircuitProfileDto,
        ContractEvent,
        ContractStateDiffDto,
        FieldChangeDto,
        HolderRef,
        HolderRef_Contract,
        HolderRef_User,
        InvariantActionSpecDto,
        InvariantConfigDto,
        InvariantFailureDto,
        InvariantReportDto,
        InvariantSession,
        InvariantStepDto,
        InvariantStepDto_CheckInvariant,
        InvariantStepDto_Finished,
        InvariantStepDto_RunAction,
        LandedTx,
        LedgerContractSnapshotDto,
        NetworkEndpointConfig,
        Receipt,
        StaticAuditReportDto,
        StaticFindingDto,
        WitnessCallDto,
        WitnessStore,
        ZkirCheckReportDto,
        artifactFromBytes,
        loadArtifact;
export 'src/generated/api/crypto.dart'
    show
        CompactMerkleEntryDto,
        CompactMerklePathDto,
        TxActionDto,
        TxInspectionDto,
        TxIntentDto;
export 'src/generated/api/indexer.dart'
    show
        Block,
        BlockRef,
        BlockStream,
        BlockTick,
        ContractAction,
        ContractActionStream,
        ContractActionTick,
        ContractBalance,
        DustLedgerEventStream,
        DustLedgerEventTick,
        IndexerClient,
        ShieldedTxStream,
        ShieldedTxTick,
        UnshieldedTxStream,
        UnshieldedTxTick;
export 'src/generated/api/keystore.dart'
    show
        KeystoreSummary,
        defaultKeystoreDir,
        generateMnemonic,
        keystoreChangePassword,
        keystoreCreate,
        keystoreDelete,
        keystoreExportSeedHex,
        keystoreList,
        keystoreRead,
        keystoreVerifyPassword,
        validateMnemonic;
export 'src/generated/api/prover.dart'
    show
        Prover,
        nativeSendKeyLocations,
        resolveBuiltinProvingKey,
        zkirCircuitK;
export 'src/generated/api/wallet.dart'
    show DerivedAddresses, deriveAddressesFromMnemonic;
export 'src/generated/frb_generated.dart' show MoonproofSdkBridge;
export 'src/invariants.dart';
export 'src/runtime.dart';
export 'src/values.dart';
