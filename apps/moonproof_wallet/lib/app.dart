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
  final isDark = brightness == Brightness.dark;
  const accent = Color(0xFFFF7A1A);
  const accentHi = Color(0xFFFF9447);

  final scheme = isDark
      ? const ColorScheme.dark(
          primary: accent,
          onPrimary: Color(0xFFFFFFFF),
          primaryContainer: Color(0x28FF7A1A),
          onPrimaryContainer: accentHi,
          secondary: Color(0xFF38BDF8),
          onSecondary: Color(0xFF07080B),
          secondaryContainer: Color(0x24FF7A1A),
          onSecondaryContainer: Color(0xFFFFFFFF),
          tertiary: Color(0xFF3FD68C),
          onTertiary: Color(0xFF07080B),
          surface: Color(0xFF07080B),
          onSurface: Color(0xFFECEEF3),
          onSurfaceVariant: Color(0xFFA6ADBB),
          surfaceContainerLowest: Color(0xFF07080B),
          surfaceContainerLow: Color(0xFF0B0D12),
          surfaceContainer: Color(0xFF11141B),
          surfaceContainerHigh: Color(0xFF161A23),
          surfaceContainerHighest: Color(0xFF1C2230),
          error: Color(0xFFFF6B6B),
          onError: Color(0xFFFFFFFF),
          errorContainer: Color(0x26FF6B6B),
          onErrorContainer: Color(0xFFFFB4B4),
          outline: Color(0xFF6B7384),
          outlineVariant: Color(0x1AFFFFFF),
        )
      : const ColorScheme.light(
          primary: Color(0xFFE5630A),
          onPrimary: Color(0xFFFFFFFF),
          primaryContainer: Color(0xFFFFE7D6),
          onPrimaryContainer: Color(0xFF7A2E00),
          secondary: Color(0xFF0284C7),
          onSecondary: Color(0xFFFFFFFF),
          secondaryContainer: Color(0xFFFFEFE3),
          onSecondaryContainer: Color(0xFF5A2100),
          tertiary: Color(0xFF159A5B),
          onTertiary: Color(0xFFFFFFFF),
          surface: Color(0xFFF7F8FA),
          onSurface: Color(0xFF11141B),
          onSurfaceVariant: Color(0xFF525A6B),
          surfaceContainerLowest: Color(0xFFFFFFFF),
          surfaceContainerLow: Color(0xFFF3F5F8),
          surfaceContainer: Color(0xFFECEFF4),
          surfaceContainerHigh: Color(0xFFE5E9F0),
          surfaceContainerHighest: Color(0xFFFFFFFF),
          error: Color(0xFFD93838),
          onError: Color(0xFFFFFFFF),
          errorContainer: Color(0xFFFFE5E5),
          onErrorContainer: Color(0xFF7F1D1D),
          outline: Color(0xFF7C8598),
          outlineVariant: Color(0xFFDDE2EC),
        );

  final base = isDark
      ? ThemeData.dark(useMaterial3: true)
      : ThemeData.light(useMaterial3: true);

  return base.copyWith(
    colorScheme: scheme,
    scaffoldBackgroundColor: scheme.surface,
    appBarTheme: AppBarTheme(
      backgroundColor: isDark ? const Color(0xFF0B0D12) : scheme.surface,
      foregroundColor: scheme.onSurface,
      elevation: 0,
      scrolledUnderElevation: 0,
      surfaceTintColor: Colors.transparent,
      centerTitle: false,
    ),
    cardTheme: CardThemeData(
      color: isDark ? const Color(0xFF161A23) : const Color(0xFFFFFFFF),
      elevation: 0,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(16),
        side: BorderSide(color: scheme.outlineVariant),
      ),
    ),
    navigationBarTheme: NavigationBarThemeData(
      backgroundColor: isDark ? const Color(0xFF0B0D12) : const Color(0xFFFFFFFF),
      indicatorColor: scheme.primaryContainer,
      surfaceTintColor: Colors.transparent,
    ),
    bottomSheetTheme: BottomSheetThemeData(
      backgroundColor: isDark ? const Color(0xFF11141B) : const Color(0xFFFFFFFF),
      surfaceTintColor: Colors.transparent,
      shape: RoundedRectangleBorder(
        borderRadius: const BorderRadius.vertical(top: Radius.circular(24)),
        side: BorderSide(color: scheme.outlineVariant),
      ),
    ),
    dialogTheme: DialogThemeData(
      backgroundColor: isDark ? const Color(0xFF161A23) : const Color(0xFFFFFFFF),
      surfaceTintColor: Colors.transparent,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(20),
        side: BorderSide(color: scheme.outlineVariant),
      ),
    ),
    dividerTheme: DividerThemeData(
      color: scheme.outlineVariant,
      thickness: 1,
    ),
    pageTransitionsTheme: const PageTransitionsTheme(builders: {
      TargetPlatform.iOS: CupertinoPageTransitionsBuilder(),
      TargetPlatform.macOS: CupertinoPageTransitionsBuilder(),
      TargetPlatform.android: FadeUpwardsPageTransitionsBuilder(),
      TargetPlatform.linux: FadeUpwardsPageTransitionsBuilder(),
      TargetPlatform.windows: FadeUpwardsPageTransitionsBuilder(),
    }),
    filledButtonTheme: FilledButtonThemeData(
      style: FilledButton.styleFrom(
        minimumSize: const Size.fromHeight(50),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
        textStyle: const TextStyle(fontSize: 15, fontWeight: FontWeight.w600),
      ),
    ),
    outlinedButtonTheme: OutlinedButtonThemeData(
      style: OutlinedButton.styleFrom(
        minimumSize: const Size.fromHeight(50),
        side: BorderSide(color: scheme.outlineVariant),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
        textStyle: const TextStyle(fontSize: 15, fontWeight: FontWeight.w600),
      ),
    ),
    inputDecorationTheme: InputDecorationTheme(
      filled: true,
      fillColor: isDark ? const Color(0xFF11141B) : const Color(0xFFFFFFFF),
      border: OutlineInputBorder(
        borderRadius: BorderRadius.circular(14),
        borderSide: BorderSide(color: scheme.outlineVariant),
      ),
      enabledBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(14),
        borderSide: BorderSide(color: scheme.outlineVariant),
      ),
      focusedBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(14),
        borderSide: BorderSide(color: scheme.primary, width: 1.5),
      ),
      contentPadding: const EdgeInsets.symmetric(horizontal: 16, vertical: 14),
    ),
  );
}
