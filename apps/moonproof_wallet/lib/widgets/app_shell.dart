import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

import '../state/ui_prefs_state.dart';
import '../state/wallet_state.dart';
import 'responsive.dart';

/// Top-level navigation destinations available once a wallet is
/// unlocked.
enum AppDestination {
  home(label: 'Home', icon: Icons.home_outlined, selected: Icons.home, route: '/home'),
  activity(
    label: 'Activity',
    icon: Icons.history_outlined,
    selected: Icons.history,
    route: '/home/activity',
  ),
  contacts(
    label: 'Contacts',
    icon: Icons.contacts_outlined,
    selected: Icons.contacts,
    route: '/home/contacts',
  ),
  settings(
    label: 'Settings',
    icon: Icons.settings_outlined,
    selected: Icons.settings,
    route: '/home/settings',
  );

  const AppDestination({
    required this.label,
    required this.icon,
    required this.selected,
    required this.route,
  });
  final String label;
  final IconData icon;
  final IconData selected;
  final String route;
}

/// Adaptive navigation chrome wrapping post-unlock content.
///
/// Rolled by hand rather than `NavigationRail` so the brand row,
/// destination icons, and labels all share one padding column —
/// no Material-internal indicator-padding drift between leading
/// slot and destinations.
class AppShell extends StatelessWidget {
  const AppShell({
    super.key,
    required this.currentRoute,
    required this.child,
  });

  final String currentRoute;
  final Widget child;

  AppDestination get _selected {
    for (final d in AppDestination.values) {
      if (currentRoute == d.route) return d;
    }
    if (currentRoute.startsWith('/home')) return AppDestination.home;
    return AppDestination.home;
  }

  @override
  Widget build(BuildContext context) {
    final width = MediaQuery.sizeOf(context).width;
    final inner = width < Breakpoints.compactMax
        ? _PhoneLayout(currentRoute: currentRoute, selected: _selected, child: child)
        : _RailLayout(
            currentRoute: currentRoute,
            selected: _selected,
            extended: width >= Breakpoints.mediumMax,
            child: child,
          );
    // _IdleAutoLock wraps the whole shell so any pointer / key event
    // resets the lock timer regardless of which destination is on
    // screen. The dev-tools FAB now lives at the MaterialApp builder
    // level so it floats over every screen (welcome, wallets, lock,
    // unlocked shell, etc.) — see widgets/dev_tools_overlay.dart.
    return _IdleAutoLock(child: inner);
  }
}

/// Wraps the post-unlock shell with an idle timer that locks the
/// wallet after `prefs.autoLockMinutes` of no input. `0` disables
/// the timer.
///
/// Listens for any pointer or key event at the top of the widget
/// tree — a single Listener is enough because Flutter dispatches
/// every input event through the root before delivering it to a
/// hit-tested widget.
class _IdleAutoLock extends ConsumerStatefulWidget {
  const _IdleAutoLock({required this.child});
  final Widget child;

  @override
  ConsumerState<_IdleAutoLock> createState() => _IdleAutoLockState();
}

class _IdleAutoLockState extends ConsumerState<_IdleAutoLock> {
  Timer? _timer;

  void _arm(Duration? d) {
    _timer?.cancel();
    if (d == null) {
      _timer = null;
      return;
    }
    _timer = Timer(d, _lock);
  }

  Duration? _currentTimeout() {
    final minutes = ref.read(uiPrefsProvider).value?.autoLockMinutes ?? 5;
    if (minutes <= 0) return null;
    return Duration(minutes: minutes);
  }

  void _bump() {
    _arm(_currentTimeout());
  }

  Future<void> _lock() async {
    if (!mounted) return;
    final session = ref.read(activeSessionProvider);
    if (session == null) return;
    // Real lock: drops the session, zeros the seed + signing keys
    // in Rust, flips `lockedProvider` true. Router redirect sends
    // every shell route to /lock; the user must re-enter the
    // keystore password (or pass biometrics with the cached one)
    // to come back.
    await ref.read(walletActionsProvider).lock();
  }

  bool _onKey(KeyEvent _) {
    _bump();
    // Don't swallow the event; let it propagate to focused widgets.
    return false;
  }

  @override
  void initState() {
    super.initState();
    HardwareKeyboard.instance.addHandler(_onKey);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _bump();
    });
  }

  @override
  void dispose() {
    HardwareKeyboard.instance.removeHandler(_onKey);
    _timer?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    // Reset the timer whenever the user changes the timeout.
    ref.listen<AsyncValue>(uiPrefsProvider, (_, _) => _bump());
    // Pause the timer while no session is active — locking a
    // locked wallet is a no-op, but the cancel keeps cycles low.
    ref.listen(activeSessionProvider, (_, next) {
      if (next == null) {
        _timer?.cancel();
        _timer = null;
      } else {
        _bump();
      }
    });
    return Listener(
      behavior: HitTestBehavior.translucent,
      onPointerDown: (_) => _bump(),
      onPointerMove: (_) => _bump(),
      onPointerSignal: (_) => _bump(),
      child: widget.child,
    );
  }
}


class _PhoneLayout extends StatelessWidget {
  const _PhoneLayout({
    required this.currentRoute,
    required this.selected,
    required this.child,
  });
  final String currentRoute;
  final AppDestination selected;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      body: child,
      bottomNavigationBar: NavigationBar(
        selectedIndex: AppDestination.values.indexOf(selected),
        onDestinationSelected: (i) {
          final d = AppDestination.values[i];
          if (d.route == currentRoute) return;
          context.go(d.route);
        },
        destinations: [
          for (final d in AppDestination.values)
            NavigationDestination(
              icon: Icon(d.icon),
              selectedIcon: Icon(d.selected),
              label: d.label,
            ),
        ],
      ),
    );
  }
}

class _RailLayout extends StatelessWidget {
  const _RailLayout({
    required this.currentRoute,
    required this.selected,
    required this.extended,
    required this.child,
  });
  final String currentRoute;
  final AppDestination selected;
  final bool extended;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Scaffold(
      body: Row(
        children: [
          Container(
            width: extended ? 240 : 80,
            decoration: BoxDecoration(
              color: theme.colorScheme.surface,
              border: Border(
                right: BorderSide(color: theme.colorScheme.outlineVariant),
              ),
            ),
            child: SafeArea(
              right: false,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  _BrandHeader(extended: extended),
                  const SizedBox(height: 8),
                  for (final d in AppDestination.values)
                    _RailItem(
                      destination: d,
                      selected: d == selected,
                      extended: extended,
                      onTap: () {
                        if (d.route == currentRoute) return;
                        context.go(d.route);
                      },
                    ),
                ],
              ),
            ),
          ),
          Expanded(child: child),
        ],
      ),
    );
  }
}

/// Brand row at the top of the rail. Shares the same horizontal
/// inset (`_railIconColumnStart`) as destinations so the glyph
/// vertically aligns with the destination icons.
class _BrandHeader extends StatelessWidget {
  const _BrandHeader({required this.extended});
  final bool extended;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Padding(
      padding: const EdgeInsets.fromLTRB(
        _railIconColumnStart,
        20,
        16,
        20,
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          _BrandGlyph(scheme: theme.colorScheme),
          if (extended) ...[
            const SizedBox(width: _iconLabelGap),
            Flexible(
              child: Text(
                'Moonproof',
                style: theme.textTheme.titleMedium?.copyWith(
                  fontWeight: FontWeight.w700,
                ),
                overflow: TextOverflow.ellipsis,
              ),
            ),
          ],
        ],
      ),
    );
  }
}

/// Single destination row. Selected state renders an
/// `surfaceContainerHighest` pill that spans the full extended width
/// (or a 56x40 oval when collapsed).
class _RailItem extends StatelessWidget {
  const _RailItem({
    required this.destination,
    required this.selected,
    required this.extended,
    required this.onTap,
  });

  final AppDestination destination;
  final bool selected;
  final bool extended;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final fg = selected
        ? theme.colorScheme.onSecondaryContainer
        : theme.colorScheme.onSurfaceVariant;
    final bg = selected ? theme.colorScheme.secondaryContainer : Colors.transparent;
    // 32x32 column matches the brand glyph below so destination
    // icons share the same vertical center line as the glyph.
    final icon = SizedBox(
      width: 32,
      height: 32,
      child: Center(
        child: Icon(
          selected ? destination.selected : destination.icon,
          color: fg,
          size: 22,
        ),
      ),
    );

    if (!extended) {
      return Padding(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 4),
        child: Material(
          color: bg,
          borderRadius: BorderRadius.circular(16),
          child: InkWell(
            borderRadius: BorderRadius.circular(16),
            onTap: onTap,
            child: SizedBox(
              height: 56,
              child: Column(
                mainAxisAlignment: MainAxisAlignment.center,
                children: [
                  icon,
                  const SizedBox(height: 4),
                  Text(
                    destination.label,
                    style: theme.textTheme.labelSmall?.copyWith(
                      color: fg,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      );
    }

    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 2),
      child: Material(
        color: bg,
        borderRadius: BorderRadius.circular(28),
        child: InkWell(
          borderRadius: BorderRadius.circular(28),
          onTap: onTap,
          child: SizedBox(
            height: 48,
            child: Row(
              children: [
                // Icon column matches the brand glyph's left inset
                // (`_railIconColumnStart - 12` because we already
                // applied 12px outer padding above).
                const SizedBox(width: _railIconColumnStart - 12),
                icon,
                const SizedBox(width: _iconLabelGap),
                Expanded(
                  child: Text(
                    destination.label,
                    style: theme.textTheme.labelLarge?.copyWith(
                      color: fg,
                      fontWeight: selected ? FontWeight.w600 : FontWeight.w500,
                    ),
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// Distance from the rail's left edge to the leading edge of every
/// icon (brand glyph + destination icons). Single source of truth
/// so the brand row and destinations always agree.
const double _railIconColumnStart = 24;

/// Gap between an icon and its accompanying label.
const double _iconLabelGap = 16;

class _BrandGlyph extends StatelessWidget {
  const _BrandGlyph({required this.scheme});
  final ColorScheme scheme;

  @override
  Widget build(BuildContext context) {
    return Container(
      width: 32,
      height: 32,
      decoration: BoxDecoration(
        gradient: LinearGradient(
          colors: [scheme.primary, scheme.tertiary],
          begin: Alignment.topLeft,
          end: Alignment.bottomRight,
        ),
        borderRadius: BorderRadius.circular(10),
      ),
      child: Icon(Icons.nights_stay_rounded, color: scheme.onPrimary, size: 18),
    );
  }
}
