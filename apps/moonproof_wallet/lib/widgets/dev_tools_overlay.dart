import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../views/dev_console_view.dart';
import '../views/system_diagnostics_view.dart';
import 'responsive.dart';

/// App-wide dev-tools overlay. Renders a small floating action
/// button at the bottom-right that expands into a panel with two
/// tabs — Console + Diagnostics. Mounted at the MaterialApp builder
/// level so it floats on top of every route (welcome, wallets,
/// lock screen, post-unlock home, etc.) without polluting any
/// individual view.
///
/// Mobile bottom-sheet variant slides up; desktop/tablet shows the
/// panel as a right-anchored side sheet. Backdrop tap dismisses.
class DevToolsOverlay extends ConsumerStatefulWidget {
  const DevToolsOverlay({super.key, required this.child});
  final Widget child;

  @override
  ConsumerState<DevToolsOverlay> createState() => _DevToolsOverlayState();
}

enum _DevTab { console, diagnostics }

class _DevToolsOverlayState extends ConsumerState<DevToolsOverlay> {
  bool _open = false;
  _DevTab _tab = _DevTab.console;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final width = MediaQuery.sizeOf(context).width;
    final wide = width >= Breakpoints.compactMax;
    return Stack(
      children: [
        Positioned.fill(child: widget.child),
        if (_open)
          Positioned.fill(
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onTap: () => setState(() => _open = false),
              child: Container(color: Colors.black.withValues(alpha: 0.4)),
            ),
          ),
        if (_open)
          Positioned(
            right: 0,
            top: wide ? 0 : null,
            bottom: 0,
            left: wide ? null : 0,
            width: wide ? width.clamp(420, 720).toDouble() : null,
            height: wide ? null : (MediaQuery.sizeOf(context).height * 0.78),
            // Wrap the panel content in a fresh `Overlay` so any
            // Tooltip / IconButton-with-tooltip / SnackBar / popup
            // inside the panel has an Overlay ancestor. The outer
            // Stack sits at MaterialApp.router.builder level, ABOVE
            // the Navigator's Overlay — without this wrapper the
            // panel's own widgets crash with "No Overlay widget
            // found."
            child: Material(
              elevation: 16,
              color: theme.colorScheme.surface,
              borderRadius: wide
                  ? const BorderRadius.only(
                      topLeft: Radius.circular(20),
                      bottomLeft: Radius.circular(20),
                    )
                  : const BorderRadius.vertical(top: Radius.circular(20)),
              clipBehavior: Clip.antiAlias,
              // Bottom-sheet panel — Positioned puts it below the
              // status bar, so no SafeArea(top:true) needed here
              // (that would re-pad the system inset and waste a
              // full status-bar row of vertical space).
              child: Overlay(
                initialEntries: [
                  OverlayEntry(
                    builder: (_) => Column(
                      children: [
                        _DevToolsHeader(
                          tab: _tab,
                          onTab: (t) => setState(() => _tab = t),
                          onClose: () => setState(() => _open = false),
                        ),
                        Expanded(
                          child: _tab == _DevTab.console
                              ? const DevConsoleView(embedded: true)
                              : const SystemDiagnosticsView(),
                        ),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ),
        Positioned(
          right: 12,
          // Lift the FAB above the bottom nav on phones; flush on
          // tablets / desktop where the nav rail is on the side.
          bottom: 12 + (wide ? 0 : 80),
          child: _DevFab(
            open: _open,
            onTap: () => setState(() => _open = !_open),
          ),
        ),
      ],
    );
  }
}

class _DevFab extends StatelessWidget {
  const _DevFab({required this.open, required this.onTap});
  final bool open;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return AnimatedContainer(
      duration: const Duration(milliseconds: 180),
      curve: Curves.easeOut,
      width: 44,
      height: 44,
      decoration: BoxDecoration(
        gradient: LinearGradient(
          begin: Alignment.topLeft,
          end: Alignment.bottomRight,
          colors: [
            theme.colorScheme.tertiary,
            theme.colorScheme.primary,
          ],
        ),
        shape: BoxShape.circle,
        boxShadow: [
          BoxShadow(
            color: Colors.black.withValues(alpha: 0.18),
            blurRadius: 8,
            offset: const Offset(0, 2),
          ),
        ],
      ),
      child: Material(
        color: Colors.transparent,
        shape: const CircleBorder(),
        clipBehavior: Clip.antiAlias,
        // Tooltip skipped intentionally — `MaterialApp.router.builder`
        // sits ABOVE the Navigator's Overlay, so a `Tooltip` here
        // throws "No Overlay widget found." Semantics label still
        // gives screen readers the affordance.
        child: Semantics(
          label: open ? 'Close dev tools' : 'Open dev tools',
          button: true,
          child: InkWell(
            onTap: onTap,
            customBorder: const CircleBorder(),
            child: Center(
              child: Icon(
                open ? Icons.close_rounded : Icons.developer_mode,
                color: theme.colorScheme.onPrimary,
                size: 22,
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _DevToolsHeader extends StatelessWidget {
  const _DevToolsHeader({
    required this.tab,
    required this.onTab,
    required this.onClose,
  });
  final _DevTab tab;
  final ValueChanged<_DevTab> onTab;
  final VoidCallback onClose;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Container(
      padding: const EdgeInsets.fromLTRB(12, 4, 4, 4),
      decoration: BoxDecoration(
        border: Border(
          bottom: BorderSide(color: theme.colorScheme.outlineVariant),
        ),
      ),
      child: Row(
        children: [
          Icon(Icons.developer_mode, size: 18, color: theme.colorScheme.tertiary),
          const SizedBox(width: 8),
          Text(
            'Dev tools',
            style: theme.textTheme.titleSmall?.copyWith(fontWeight: FontWeight.w600),
          ),
          const SizedBox(width: 12),
          Expanded(
            child: LayoutBuilder(
              builder: (ctx, constraints) {
                // Tight phones can't fit "Diagnostics" + "Console"
                // text in a SegmentedButton without wrap. Drop
                // labels under 220 px; icon + selected outline is
                // enough.
                final iconOnly = constraints.maxWidth < 220;
                return SegmentedButton<_DevTab>(
                  segments: [
                    ButtonSegment(
                      value: _DevTab.console,
                      label: iconOnly ? null : const Text('Console'),
                      icon: const Icon(Icons.terminal, size: 16),
                    ),
                    ButtonSegment(
                      value: _DevTab.diagnostics,
                      label: iconOnly ? null : const Text('Diag'),
                      icon: const Icon(Icons.bug_report_outlined, size: 16),
                    ),
                  ],
                  selected: {tab},
                  onSelectionChanged: (s) => onTab(s.first),
                  style: ButtonStyle(
                    visualDensity: VisualDensity.compact,
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                    textStyle: WidgetStatePropertyAll(
                      const TextStyle(fontSize: 12),
                    ),
                    padding: const WidgetStatePropertyAll(
                      EdgeInsets.symmetric(horizontal: 8, vertical: 4),
                    ),
                  ),
                  showSelectedIcon: false,
                );
              },
            ),
          ),
          IconButton(
            // No `tooltip:` — see _DevFab comment, MaterialApp.builder
            // sits above the Navigator's Overlay so Tooltip can't find
            // an ancestor here.
            icon: const Icon(Icons.close, size: 20),
            onPressed: onClose,
          ),
        ],
      ),
    );
  }
}
