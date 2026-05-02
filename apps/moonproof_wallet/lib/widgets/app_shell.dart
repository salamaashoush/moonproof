import 'package:flutter/material.dart';
import 'package:go_router/go_router.dart';

import '../views/dev_console_view.dart';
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
    // Dev console floats above every shell route — accessible from
    // any destination without going through Settings. Tappable bug
    // icon at bottom-right opens it as a side sheet (desktop) or
    // full-height bottom sheet (phone).
    return _ShellWithDevConsole(child: inner);
  }
}

/// Wraps `child` in a Stack that puts a small floating button in
/// the bottom-right corner. Tapping it opens the dev console as a
/// drawer-style overlay; tapping outside dismisses it.
class _ShellWithDevConsole extends StatefulWidget {
  const _ShellWithDevConsole({required this.child});
  final Widget child;

  @override
  State<_ShellWithDevConsole> createState() => _ShellWithDevConsoleState();
}

class _ShellWithDevConsoleState extends State<_ShellWithDevConsole> {
  bool _open = false;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final width = MediaQuery.sizeOf(context).width;
    final wide = width >= Breakpoints.compactMax;
    return Stack(
      children: [
        Positioned.fill(child: widget.child),
        // Backdrop to dismiss when console open. Inserted before
        // the panel so taps on the panel itself fall through.
        if (_open)
          Positioned.fill(
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onTap: () => setState(() => _open = false),
              child: Container(
                color: Colors.black.withValues(alpha: 0.35),
              ),
            ),
          ),
        // Side sheet on desktop / tablet, bottom sheet on phone.
        if (_open)
          Positioned(
            right: 0,
            top: wide ? 0 : null,
            bottom: 0,
            left: wide ? null : 0,
            width: wide ? width.clamp(420, 720).toDouble() : null,
            height: wide ? null : (MediaQuery.sizeOf(context).height * 0.75),
            child: Material(
              elevation: 12,
              color: theme.colorScheme.surface,
              borderRadius: wide
                  ? const BorderRadius.only(
                      topLeft: Radius.circular(16),
                      bottomLeft: Radius.circular(16),
                    )
                  : const BorderRadius.vertical(top: Radius.circular(16)),
              clipBehavior: Clip.antiAlias,
              child: const DevConsoleView(embedded: true),
            ),
          ),
        Positioned(
          right: 16,
          bottom: 16 + (wide ? 0 : 80), // clear bottom nav on phone
          child: FloatingActionButton.small(
            heroTag: 'dev_console_fab',
            tooltip: _open ? 'Close dev console' : 'Open dev console',
            backgroundColor: theme.colorScheme.tertiary,
            foregroundColor: theme.colorScheme.onTertiary,
            onPressed: () => setState(() => _open = !_open),
            child: Icon(_open ? Icons.close : Icons.terminal),
          ),
        ),
      ],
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
