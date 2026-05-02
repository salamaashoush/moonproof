import 'dart:async';

import 'package:flutter/material.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

/// Modal sheet that drives a `prepareNativeSendProving` stream and
/// resolves with `true` once `kind == "ready"`. Resolves with `false`
/// when the user cancels; resolves with the failure error message
/// (string) when the stream hits a `failed` event.
///
/// The Send flow shows this modal on the first send of a session
/// (or whenever the resolver hits a cold cache) so the user sees
/// per-key download progress instead of a stalled spinner.
Future<ProvingPrepResult> showProvingPrepModal(
  BuildContext context, {
  required List<String> expectedKeys,
}) async {
  final result = await showModalBottomSheet<ProvingPrepResult>(
    context: context,
    isDismissible: false,
    enableDrag: false,
    isScrollControlled: true,
    builder: (_) => _ProvingPrepSheet(expectedKeys: expectedKeys),
  );
  return result ?? const ProvingPrepResult.cancelled();
}

class ProvingPrepResult {
  const ProvingPrepResult.ready()
      : ready = true,
        cancelled = false,
        error = null;
  const ProvingPrepResult.cancelled()
      : ready = false,
        cancelled = true,
        error = null;
  const ProvingPrepResult.failure(this.error)
      : ready = false,
        cancelled = false;

  final bool ready;
  final bool cancelled;
  final String? error;
}

class _ProvingPrepSheet extends StatefulWidget {
  const _ProvingPrepSheet({required this.expectedKeys});
  final List<String> expectedKeys;

  @override
  State<_ProvingPrepSheet> createState() => _ProvingPrepSheetState();
}

class _ProvingPrepSheetState extends State<_ProvingPrepSheet> {
  late final StreamSubscription<ProvingPrepEvent> _sub;
  final Set<String> _resolved = {};
  String? _currentKey;
  bool _ready = false;
  String? _failure;

  @override
  void initState() {
    super.initState();
    _sub = prepareNativeSendProving().listen(
      _onEvent,
      onError: (e) {
        if (!mounted) return;
        setState(() => _failure = '$e');
      },
      onDone: () {
        // Stream completion without `ready` is a noop; the sheet
        // stays open until the user dismisses or the prove path is
        // tried again.
      },
    );
  }

  void _onEvent(ProvingPrepEvent e) {
    if (!mounted) return;
    setState(() {
      switch (e.kind) {
        case 'probing':
          _currentKey = null;
          break;
        case 'resolving':
          if (_currentKey != null) _resolved.add(_currentKey!);
          _currentKey = e.keyLocation;
          break;
        case 'ready':
          if (_currentKey != null) _resolved.add(_currentKey!);
          _currentKey = null;
          _ready = true;
          break;
        case 'failed':
          _failure = e.error ?? 'unknown error preparing proving keys';
          break;
      }
    });
    if (_ready) {
      Navigator.of(context).pop(const ProvingPrepResult.ready());
    } else if (_failure != null) {
      Navigator.of(context).pop(ProvingPrepResult.failure(_failure!));
    }
  }

  @override
  void dispose() {
    _sub.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final total = widget.expectedKeys.length;
    final completed = _resolved.length;
    return SafeArea(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(20, 24, 20, 24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              'Preparing proving keys',
              style: theme.textTheme.titleLarge,
            ),
            const SizedBox(height: 8),
            Text(
              'First-time setup downloads ZSwap and Dust circuit keys '
              'from the Midnight bucket. ~30s on Wi-Fi, longer on cellular. '
              'Cached forever after.',
              style: TextStyle(color: theme.colorScheme.outline),
            ),
            const SizedBox(height: 16),
            LinearProgressIndicator(
              value: total == 0 ? null : completed / total,
            ),
            const SizedBox(height: 16),
            for (final key in widget.expectedKeys)
              _PrepRow(
                label: _shortKeyLabel(key),
                state: _stateOf(key),
              ),
            if (_failure != null) ...[
              const SizedBox(height: 16),
              Container(
                padding: const EdgeInsets.all(12),
                decoration: BoxDecoration(
                  color: theme.colorScheme.errorContainer,
                  borderRadius: BorderRadius.circular(8),
                ),
                child: Text(
                  _failure!,
                  style: TextStyle(color: theme.colorScheme.onErrorContainer),
                ),
              ),
            ],
            const SizedBox(height: 12),
            Align(
              alignment: Alignment.centerRight,
              child: TextButton(
                onPressed: () => Navigator.of(context)
                    .pop(const ProvingPrepResult.cancelled()),
                child: const Text('Cancel'),
              ),
            ),
          ],
        ),
      ),
    );
  }

  _PrepState _stateOf(String key) {
    if (_resolved.contains(key)) return _PrepState.done;
    if (_currentKey == key) return _PrepState.active;
    return _PrepState.pending;
  }
}

enum _PrepState { pending, active, done }

class _PrepRow extends StatelessWidget {
  const _PrepRow({required this.label, required this.state});
  final String label;
  final _PrepState state;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final Widget icon;
    switch (state) {
      case _PrepState.pending:
        icon = Icon(
          Icons.radio_button_unchecked,
          color: theme.colorScheme.outline,
          size: 18,
        );
        break;
      case _PrepState.active:
        icon = const SizedBox(
          width: 18,
          height: 18,
          child: CircularProgressIndicator(strokeWidth: 2),
        );
        break;
      case _PrepState.done:
        icon = Icon(
          Icons.check_circle,
          color: theme.colorScheme.primary,
          size: 18,
        );
        break;
    }
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 4),
      child: Row(
        children: [
          icon,
          const SizedBox(width: 12),
          Expanded(
            child: Text(
              label,
              style: TextStyle(
                color: state == _PrepState.pending
                    ? theme.colorScheme.outline
                    : theme.colorScheme.onSurface,
              ),
            ),
          ),
        ],
      ),
    );
  }
}

String _shortKeyLabel(String location) {
  // `midnight/zswap/spend` → `ZSwap spend`. Avoids surfacing the
  // full midnight/* prefix in the UI without losing distinction.
  final parts = location.split('/');
  if (parts.length < 3) return location;
  String pretty(String s) =>
      s.isEmpty ? s : '${s[0].toUpperCase()}${s.substring(1)}';
  return '${pretty(parts[1])} ${parts[2]}';
}
