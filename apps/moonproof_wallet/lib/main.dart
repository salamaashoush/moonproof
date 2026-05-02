import 'dart:async';
import 'dart:io' show Platform;

import 'package:app_links/app_links.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';
import 'package:path_provider/path_provider.dart';
import 'package:url_launcher/url_launcher.dart';

import 'app.dart';
import 'state/dapp_state.dart';
// Hide the test-only `unawaited` re-export from wallet_state.dart;
// use `dart:async`'s public version (already imported above).
import 'state/wallet_state.dart' hide unawaited;

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  await RustLib.init();
  // Install the in-app log capture before any other Rust call so
  // every tracing event the SDK emits during boot lands in the
  // dev console. Idempotent.
  initDevConsole();

  // Pin the wallet's on-disk root to a platform-appropriate dir
  // before any keystore op. `dirs::config_dir()` returns garbage
  // on Android / iOS — path_provider does the right thing.
  // Desktop falls through to the Rust default.
  await _installDataDir();
  // Boot the dApp loopback bridge on 127.0.0.1:6301. Idempotent;
  // safe to call before any wallet is unlocked — `dapp_bridge_set_session`
  // mounts the live session later. A bind failure (port in use) is
  // logged but doesn't block the wallet — dApp connectivity is
  // optional from the user's perspective.
  try {
    await dappBridgeStart();
  } on Object catch (e) {
    // ignore — dev console captures the trace.
    debugPrint('dapp-bridge boot failed: $e');
  }

  // Subscribe to incoming moonproof:// deep links. Launched-from-cold
  // dApp invocations land via `getInitialLink`; subsequent ones come
  // through `uriLinkStream`. Both route through the same Rust deep-link
  // handler, which enqueues approval requests onto the shared
  // ApprovalQueue — the UI sees them via `dappRequestStreamProvider`.
  unawaited(_wireDeepLinks());

  // Seed persisted state from disk. If the user was unlocked when
  // the process died, ui-prefs.json carries the last-active wallet
  // + network — surface them so the router lands on /lock against
  // the same chain instead of dropping the user on /wallets +
  // localdev.
  final boot = await _loadPersistedBoot();

  runApp(
    ProviderScope(
      overrides: [
        if (boot.activeWalletName != null) ...[
          activeWalletNameProvider.overrideWith((_) => boot.activeWalletName),
          lockedProvider.overrideWith((_) => true),
        ],
        if (boot.network != null)
          selectedNetworkProvider.overrideWith((_) => boot.network!),
      ],
      child: const MoonproofWalletApp(),
    ),
  );
}

/// Aggregated UI prefs read at boot. Resolves the persisted network
/// name against built-in presets + custom networks. Errors degrade
/// to defaults so the app always boots.
class _PersistedBoot {
  _PersistedBoot({this.activeWalletName, this.network});
  final String? activeWalletName;
  final NetworkInfo? network;
}

Future<_PersistedBoot> _loadPersistedBoot() async {
  try {
    final prefs = await readUiPrefs();
    final name = prefs.activeWalletName;
    final activeWallet = (name == null || name.isEmpty) ? null : name;
    if (activeWallet != null) {
      debugPrint('moonproof: resuming locked session for "$activeWallet"');
    }

    NetworkInfo? net;
    final pickedName = prefs.selectedNetworkName;
    if (pickedName != null && pickedName.isNotEmpty) {
      // Built-in preset?
      for (final p in builtinNetworkPresets) {
        if (p.name == pickedName) {
          net = p;
          break;
        }
      }
      // Custom network fallback.
      if (net == null) {
        try {
          final customs = await listCustomNetworks();
          for (final c in customs) {
            if (c.name == pickedName) {
              net = c;
              break;
            }
          }
        } on Object {/* ignore */}
      }
      if (net == null) {
        debugPrint(
          'moonproof: persisted network "$pickedName" not found — falling back',
        );
      }
    }
    return _PersistedBoot(activeWalletName: activeWallet, network: net);
  } on Object catch (e) {
    debugPrint('readUiPrefs failed: $e');
    return _PersistedBoot();
  }
}

/// Resolve the platform's sandboxed app-storage dir + install it as
/// the wallet's data root. Mobile-only — desktop keeps the Rust
/// `dirs::config_dir()` default so existing CLI keystores under
/// `~/.config/moonproof/keystores` keep working.
Future<void> _installDataDir() async {
  if (kIsWeb) return;
  if (!(Platform.isAndroid || Platform.isIOS)) return;
  try {
    final dir = await getApplicationSupportDirectory();
    setDefaultDataDir(dir: dir.path);
    debugPrint('moonproof data dir: ${dir.path}');
  } on Object catch (e) {
    debugPrint('data dir resolve failed: $e');
  }
}

Future<void> _wireDeepLinks() async {
  try {
    final links = AppLinks();
    final initial = await links.getInitialLinkString();
    if (initial != null) {
      await _dispatch(initial);
    }
    links.stringLinkStream.listen(
      (uri) => _dispatch(uri),
      onError: (Object e) => debugPrint('deep-link stream: $e'),
    );
  } on Object catch (e) {
    debugPrint('deep-link wiring failed: $e');
  }
}

Future<void> _dispatch(String url) async {
  final cb = await handleIncomingDeepLink(url);
  if (cb == null || cb.isEmpty) return;
  // Open the dApp callback URL so the result lands back in the
  // dApp. `mode: externalApplication` so the dApp's browser /
  // native app handles it, not the wallet.
  try {
    final uri = Uri.parse(cb);
    await launchUrl(uri, mode: LaunchMode.externalApplication);
  } on Object catch (e) {
    debugPrint('callback launch failed: $e');
  }
}
