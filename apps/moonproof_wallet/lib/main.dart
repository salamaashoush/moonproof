import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

import 'app.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  await RustLib.init();
  // Install the in-app log capture before any other Rust call so
  // every tracing event the SDK emits during boot lands in the
  // dev console. Idempotent.
  initDevConsole();
  runApp(const ProviderScope(child: MoonproofWalletApp()));
}
