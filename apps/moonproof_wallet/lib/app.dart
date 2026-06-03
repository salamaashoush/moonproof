import 'package:flutter/cupertino.dart' show CupertinoPageTransitionsBuilder;
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

import 'router.dart';
import 'state/dapp_state.dart';
import 'state/ui_prefs_state.dart';
import 'views/approval_view.dart';
import 'widgets/dev_tools_overlay.dart';

class MoonproofWalletApp extends ConsumerWidget {
  const MoonproofWalletApp({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final router = ref.watch(routerProvider);
    final themeMode = ref.watch(themeModeProvider);
    return MaterialApp.router(
      title: 'Moonproof Wallet',
      theme: _buildTheme(Brightness.light),
      darkTheme: _buildTheme(Brightness.dark),
      themeMode: themeMode,
      routerConfig: router,
      debugShowCheckedModeBanner: false,
      // Wrap every page with a driver that pops the ApprovalSheet
      // whenever a dApp request arrives — works regardless of which
      // route is on screen, so loopback / deep-link requests don't
      // get lost behind the lock screen or wallets list. Also mount
      // the app-wide dev-tools overlay so the debug FAB is reachable
      // from welcome / wallets / lock / unlocked shell.
      builder: (context, child) => DevToolsOverlay(
        child: _ApprovalDriver(child: child ?? const SizedBox()),
      ),
    );
  }
}

/// Watches `pendingDappRequestsProvider` and shows an `ApprovalSheet`
/// for the first pending request — sheet pops itself on resolve, the
/// driver shows the next one if any are still queued.
class _ApprovalDriver extends ConsumerStatefulWidget {
  const _ApprovalDriver({required this.child});
  final Widget child;

  @override
  ConsumerState<_ApprovalDriver> createState() => _ApprovalDriverState();
}

class _ApprovalDriverState extends ConsumerState<_ApprovalDriver> {
  bool _showing = false;

  Future<void> _showNext(BuildContext sheetContext) async {
    if (_showing) return;
    final pending = ref.read(pendingDappRequestsProvider);
    if (pending.isEmpty) return;
    _showing = true;
    try {
      await showModalBottomSheet<void>(
        context: sheetContext,
        isScrollControlled: true,
        isDismissible: false,
        enableDrag: false,
        showDragHandle: false,
        builder: (ctx) => Padding(
          padding: EdgeInsets.only(bottom: MediaQuery.of(ctx).viewInsets.bottom),
          child: ApprovalSheet(request: pending.first),
        ),
      );
    } finally {
      _showing = false;
      // If more requests piled up while the sheet was open, show
      // the next one on the next frame.
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted && ref.read(pendingDappRequestsProvider).isNotEmpty) {
          _showNext(sheetContext);
        }
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    ref.listen<List<DappRequestEvent>>(pendingDappRequestsProvider, (_, next) {
      if (next.isNotEmpty) {
        _showNext(context);
      }
    });
    return widget.child;
  }
}

ThemeData _buildTheme(Brightness brightness) {
  final scheme = ColorScheme.fromSeed(
    seedColor: const Color(0xFF6750A4),
    brightness: brightness,
  );
  final base = brightness == Brightness.dark
      ? ThemeData.dark(useMaterial3: true)
      : ThemeData.light(useMaterial3: true);
  return base.copyWith(
    colorScheme: scheme,
    scaffoldBackgroundColor: scheme.surface,
    appBarTheme: AppBarTheme(
      backgroundColor: scheme.surface,
      foregroundColor: scheme.onSurface,
      elevation: 0,
      centerTitle: false,
    ),
    pageTransitionsTheme: const PageTransitionsTheme(builders: {
      TargetPlatform.iOS: CupertinoPageTransitionsBuilder(),
      TargetPlatform.macOS: CupertinoPageTransitionsBuilder(),
      TargetPlatform.android: ZoomPageTransitionsBuilder(),
      TargetPlatform.linux: ZoomPageTransitionsBuilder(),
      TargetPlatform.windows: ZoomPageTransitionsBuilder(),
    }),
    filledButtonTheme: FilledButtonThemeData(
      style: FilledButton.styleFrom(
        minimumSize: const Size.fromHeight(52),
        textStyle: const TextStyle(fontSize: 16, fontWeight: FontWeight.w600),
      ),
    ),
    outlinedButtonTheme: OutlinedButtonThemeData(
      style: OutlinedButton.styleFrom(
        minimumSize: const Size.fromHeight(52),
        textStyle: const TextStyle(fontSize: 16, fontWeight: FontWeight.w500),
      ),
    ),
    inputDecorationTheme: InputDecorationTheme(
      filled: true,
      fillColor: scheme.surfaceContainerHighest,
      border: OutlineInputBorder(
        borderRadius: BorderRadius.circular(12),
        borderSide: BorderSide.none,
      ),
      contentPadding: const EdgeInsets.symmetric(horizontal: 16, vertical: 14),
    ),
  );
}
