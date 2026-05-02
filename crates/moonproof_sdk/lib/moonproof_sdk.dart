/// Moonproof Flutter SDK — public surface.
///
/// Re-exports the generated bridge bindings so consumers depend on the
/// stable `package:moonproof_sdk/moonproof_sdk.dart` umbrella import
/// rather than reaching into `src/rust/...`.
library;

export 'src/rust/api/indexer.dart';
export 'src/rust/api/keystore.dart';
export 'src/rust/api/prover.dart';
export 'src/rust/api/wallet.dart';
export 'src/rust/frb_generated.dart' show RustLib;
