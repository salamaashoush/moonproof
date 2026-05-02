import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

import '../state/dev_console_state.dart';

class DevConsoleView extends ConsumerStatefulWidget {
  const DevConsoleView({super.key, this.embedded = false});

  /// Renders without a Scaffold/AppBar wrapper — used by the
  /// floating overlay in [`AppShell`] which already provides its
  /// own surface + corner header.
  final bool embedded;

  @override
  ConsumerState<DevConsoleView> createState() => _DevConsoleViewState();
}

class _DevConsoleViewState extends ConsumerState<DevConsoleView> {
  final _scroll = ScrollController();
  bool _autoscroll = true;

  @override
  void initState() {
    super.initState();
    _scroll.addListener(_onScroll);
  }

  void _onScroll() {
    if (!_scroll.hasClients) return;
    final pos = _scroll.position;
    final atBottom = pos.pixels >= pos.maxScrollExtent - 16;
    if (atBottom != _autoscroll) {
      setState(() => _autoscroll = atBottom);
    }
  }

  @override
  void dispose() {
    _scroll.removeListener(_onScroll);
    _scroll.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final logs = ref.watch(devLogsProvider);
    final filter = ref.watch(devLogLevelFilterProvider);
    final search = ref.watch(devLogSearchProvider);

    final filtered = logs
        .where(filter.matches)
        .where((e) =>
            search.isEmpty ||
            e.message.toLowerCase().contains(search.toLowerCase()) ||
            e.target.toLowerCase().contains(search.toLowerCase()))
        .toList();

    // Auto-scroll to the latest line when the user is pinned to
    // the bottom. Uses a post-frame callback so the new list has
    // laid out before the jump.
    if (_autoscroll) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!_scroll.hasClients) return;
        _scroll.jumpTo(_scroll.position.maxScrollExtent);
      });
    }

    final compactBtn = const VisualDensity(horizontal: -4, vertical: -4);
    const compactConstraints = BoxConstraints(minWidth: 32, minHeight: 32);
    const compactPad = EdgeInsets.all(4);
    final actions = [
      IconButton(
        tooltip: 'Copy all visible',
        icon: const Icon(Icons.copy_all_outlined, size: 18),
        visualDensity: compactBtn,
        constraints: compactConstraints,
        padding: compactPad,
        onPressed: () {
          final text = filtered
              .map((e) =>
                  '${_fmtTime(e.timestampMs.toInt())} [${e.level}] ${e.target} ${e.message}')
              .join('\n');
          Clipboard.setData(ClipboardData(text: text));
          ScaffoldMessenger.of(context).showSnackBar(
            SnackBar(content: Text('Copied ${filtered.length} lines')),
          );
        },
      ),
      IconButton(
        tooltip: 'Clear',
        icon: const Icon(Icons.delete_sweep_outlined, size: 18),
        visualDensity: compactBtn,
        constraints: compactConstraints,
        padding: compactPad,
        onPressed: () => ref.read(devLogsProvider.notifier).clear(),
      ),
    ];
    if (widget.embedded) {
      // Host (DevToolsOverlay) owns the panel chrome (title +
      // segmented tabs + close). Render only the body — actions
      // are inlined at the top of the body via [`_buildBody`]'s
      // `trailingActions` slot, saving a full row of vertical
      // padding on phones.
      return _buildBody(theme, filter, search, logs, filtered, actions);
    }
    return Scaffold(
      appBar: AppBar(
        title: const Text('Developer console'),
        leading: BackButton(onPressed: () => context.go('/home/settings')),
        actions: actions,
      ),
      body: SafeArea(child: _buildBody(theme, filter, search, logs, filtered)),
    );
  }

  Widget _buildBody(
    ThemeData theme,
    DevLogLevel filter,
    String search,
    List<DevLogEntry> logs,
    List<DevLogEntry> filtered, [
    List<Widget> trailingActions = const [],
  ]) {
    return Column(
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(12, 6, 8, 4),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.center,
            children: [
              Expanded(
                child: Wrap(
                  spacing: 4,
                  runSpacing: 4,
                  children: [
                    for (final f in DevLogLevel.values)
                      ChoiceChip(
                        label: Text(f.label),
                        selected: filter == f,
                        visualDensity: VisualDensity.compact,
                        materialTapTargetSize: MaterialTapTargetSize.shrinkWrap,
                        labelStyle: const TextStyle(fontSize: 12),
                        padding:
                            const EdgeInsets.symmetric(horizontal: 6, vertical: 0),
                        onSelected: (_) =>
                            ref.read(devLogLevelFilterProvider.notifier).state = f,
                      ),
                  ],
                ),
              ),
              ...trailingActions,
            ],
          ),
        ),
        Padding(
          padding: const EdgeInsets.fromLTRB(12, 0, 12, 6),
          child: TextField(
            decoration: const InputDecoration(
              prefixIcon: Icon(Icons.search, size: 18),
              hintText: 'Filter logs',
              isDense: true,
              contentPadding: EdgeInsets.symmetric(horizontal: 8, vertical: 8),
            ),
            style: const TextStyle(fontSize: 13),
            onChanged: (v) => ref.read(devLogSearchProvider.notifier).state = v,
          ),
        ),
        const Divider(height: 1),
        Expanded(
          child: filtered.isEmpty
              ? Center(
                  child: Text(
                    logs.isEmpty
                        ? 'Waiting for log events…'
                        : 'No entries match the current filter.',
                    style: TextStyle(color: theme.colorScheme.outline),
                  ),
                )
              : ListView.builder(
                  controller: _scroll,
                  padding:
                      const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
                  itemCount: filtered.length,
                  itemBuilder: (_, i) => _LogRow(entry: filtered[i]),
                ),
        ),
        if (!_autoscroll)
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 4, 16, 12),
            child: FilledButton.tonalIcon(
              onPressed: () {
                setState(() => _autoscroll = true);
                if (_scroll.hasClients) {
                  _scroll.jumpTo(_scroll.position.maxScrollExtent);
                }
              },
              icon: const Icon(Icons.vertical_align_bottom),
              label: const Text('Jump to latest'),
            ),
          ),
      ],
    );
  }
}

class _LogRow extends StatelessWidget {
  const _LogRow({required this.entry});
  final DevLogEntry entry;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final colour = _levelColour(theme.colorScheme, entry.level);
    final time = Text(
      _fmtTime(entry.timestampMs.toInt()),
      style: TextStyle(
        fontFamily: 'monospace',
        fontSize: 11,
        color: theme.colorScheme.outline,
      ),
    );
    final level = Text(
      entry.level.toUpperCase(),
      style: TextStyle(
        fontFamily: 'monospace',
        fontSize: 11,
        fontWeight: FontWeight.w700,
        color: colour,
      ),
    );
    final target = Text(
      entry.target,
      style: TextStyle(
        fontFamily: 'monospace',
        fontSize: 11,
        color: theme.colorScheme.primary,
      ),
      overflow: TextOverflow.ellipsis,
    );
    final message = SelectableText(
      entry.message,
      style: const TextStyle(fontFamily: 'monospace', fontSize: 12),
    );

    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 4),
      child: LayoutBuilder(
        builder: (context, constraints) {
          // Below ~520 px the fixed-width header columns leave the
          // message column with near-zero width, which triggers
          // character-per-line wrapping. Stack header + message
          // vertically instead.
          final wide = constraints.maxWidth >= 520;
          if (wide) {
            return Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                SizedBox(width: 80, child: time),
                SizedBox(width: 56, child: level),
                SizedBox(width: 220, child: target),
                Expanded(child: message),
              ],
            );
          }
          return Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Wrap(
                spacing: 8,
                runSpacing: 2,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: [time, level, target],
              ),
              const SizedBox(height: 2),
              message,
            ],
          );
        },
      ),
    );
  }
}

Color _levelColour(ColorScheme s, String level) {
  switch (level) {
    case 'error':
      return s.error;
    case 'warn':
      return s.tertiary;
    case 'info':
      return s.primary;
    case 'debug':
      return s.outline;
    case 'trace':
      return s.outlineVariant;
    default:
      return s.onSurface;
  }
}

String _fmtTime(int unixMs) {
  final d = DateTime.fromMillisecondsSinceEpoch(unixMs);
  String two(int n) => n.toString().padLeft(2, '0');
  String three(int n) => n.toString().padLeft(3, '0');
  return '${two(d.hour)}:${two(d.minute)}:${two(d.second)}.${three(d.millisecond)}';
}
