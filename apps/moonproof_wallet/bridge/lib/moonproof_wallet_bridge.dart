/// Moonproof Flutter SDK — public surface.
///
/// Re-exports the generated bridge bindings so consumers depend on the
/// stable `package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart` umbrella import
/// rather than reaching into `src/rust/...`.
library;

export 'src/rust/api/activity.dart';
export 'src/rust/api/address_book.dart';
export 'src/rust/api/dapp.dart';
export 'src/rust/api/data_dir.dart';
export 'src/rust/api/dev_console.dart';
export 'src/rust/api/diagnostics.dart';
export 'src/rust/api/indexer.dart';
export 'src/rust/api/keystore.dart';
export 'src/rust/api/prover.dart';
export 'src/rust/api/sync.dart';
export 'src/rust/api/ui_prefs.dart';
export 'src/rust/api/wallet.dart';
export 'src/rust/frb_generated.dart' show RustLib;
