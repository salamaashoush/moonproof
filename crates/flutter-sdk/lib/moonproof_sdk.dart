/// Unified Moonproof SDK for Flutter & Dart.
///
/// Re-exports the idiomatic Dart wrappers (`MoonproofSdk`, `MoonproofChain`,
/// `MoonproofContract`, `MoonproofWitnesses`, `MoonproofValue`, `CompactCrypto`)
/// alongside the typed Rust bridge surfaces for Keystore, Wallet, Prover, and
/// IndexerClient.
library moonproof_sdk;

export 'src/chain.dart';
export 'src/compact_types.dart';
export 'src/crypto.dart';
export 'src/generated/api/chain.dart'
    show
        Account,
        Artifact,
        BalanceChange,
        CallEffects,
        ContractEvent,
        HolderRef,
        LandedTx,
        NetworkEndpointConfig,
        Receipt,
        WitnessStore;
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
export 'src/runtime.dart';
export 'src/values.dart';
