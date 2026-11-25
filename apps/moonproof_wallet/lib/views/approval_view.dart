import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

import '../state/dapp_state.dart';
import '../state/wallet_state.dart';

/// Bottom-sheet modal shown for each pending dApp request. Decodes
/// the request method into a per-method summary card so the user
/// sees what they're approving in plain language.
///
/// The sheet is non-dismissable (no backdrop tap, no swipe-down):
/// the user must press Approve or Reject so the dApp always gets a
/// structured reply.
class ApprovalSheet extends ConsumerStatefulWidget {
  const ApprovalSheet({super.key, required this.request});

  final DappRequestEvent request;

  @override
  ConsumerState<ApprovalSheet> createState() => _ApprovalSheetState();
}

class _ApprovalSheetState extends ConsumerState<ApprovalSheet> {
  bool _busy = false;
  String? _error;

  Future<void> _approve() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final params =
          (jsonDecode(widget.request.paramsJson) as Map?)?.cast<String, dynamic>() ?? {};
      await approveDappRequest(ref, request: widget.request, params: params);
      if (mounted) Navigator.of(context).pop();
    } on Object catch (e) {
      if (mounted) setState(() => _error = '$e');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _reject() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await rejectDappRequest(ref, request: widget.request, reason: 'User rejected');
      if (mounted) Navigator.of(context).pop();
    } on Object catch (e) {
      if (mounted) setState(() => _error = '$e');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final activeNetwork = ref.watch(selectedNetworkProvider);
    return SafeArea(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(20, 8, 20, 24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _Header(origin: widget.request.origin, network: activeNetwork.name),
            const SizedBox(height: 16),
            _MethodCard(
              method: widget.request.method,
              paramsJson: widget.request.paramsJson,
            ),
            if (_error != null) ...[
              const SizedBox(height: 12),
              Container(
                padding: const EdgeInsets.all(12),
                decoration: BoxDecoration(
                  color: theme.colorScheme.errorContainer,
                  borderRadius: BorderRadius.circular(8),
                ),
                child: Text(_error!,
                    style: TextStyle(color: theme.colorScheme.onErrorContainer)),
              ),
            ],
            const SizedBox(height: 20),
            Row(
              children: [
                Expanded(
                  child: OutlinedButton(
                    onPressed: _busy ? null : _reject,
                    child: const Text('Reject'),
                  ),
                ),
                const SizedBox(width: 12),
                Expanded(
                  child: FilledButton(
                    onPressed: _busy ? null : _approve,
                    child: _busy
                        ? const SizedBox(
                            width: 18,
                            height: 18,
                            child: CircularProgressIndicator(strokeWidth: 2),
                          )
                        : const Text('Approve'),
                  ),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _Header extends StatelessWidget {
  const _Header({required this.origin, required this.network});
  final String origin;
  final String network;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Row(
          children: [
            Icon(Icons.security, color: theme.colorScheme.primary),
            const SizedBox(width: 8),
            Text(
              'dApp request',
              style: theme.textTheme.titleLarge,
            ),
          ],
        ),
        const SizedBox(height: 4),
        Text(
          'From $origin · network: $network',
          style: TextStyle(
            color: theme.colorScheme.outline,
            fontSize: 12,
          ),
        ),
      ],
    );
  }
}

class _MethodCard extends StatelessWidget {
  const _MethodCard({required this.method, required this.paramsJson});
  final String method;
  final String paramsJson;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final summary = _summarize(method, paramsJson);
    return Container(
      padding: const EdgeInsets.all(16),
      decoration: BoxDecoration(
        color: theme.colorScheme.surfaceContainerHighest,
        borderRadius: BorderRadius.circular(12),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(method, style: theme.textTheme.titleMedium),
          const SizedBox(height: 8),
          Text(
            summary.headline,
            style: theme.textTheme.bodyMedium,
          ),
          if (summary.details.isNotEmpty) ...[
            const SizedBox(height: 12),
            for (final entry in summary.details)
              Padding(
                padding: const EdgeInsets.only(bottom: 4),
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    SizedBox(
                      width: 100,
                      child: Text(
                        entry.$1,
                        style: TextStyle(
                          color: theme.colorScheme.outline,
                          fontSize: 12,
                        ),
                      ),
                    ),
                    Expanded(
                      child: SelectableText(
                        entry.$2,
                        style: const TextStyle(fontFamily: 'monospace', fontSize: 12),
                      ),
                    ),
                  ],
                ),
              ),
          ],
        ],
      ),
    );
  }

  _Summary _summarize(String method, String paramsJson) {
    Map<String, dynamic> params;
    try {
      params = (jsonDecode(paramsJson) as Map?)?.cast<String, dynamic>() ?? {};
    } on Object {
      params = {};
    }
    switch (method) {
      case 'connect':
        return _Summary(
          headline: 'The dApp wants to connect to your wallet.',
          details: [
            ('Network', '${params['networkId'] ?? 'undeployed'}'),
          ],
        );
      case 'getUnshieldedAddress':
      case 'getShieldedAddresses':
      case 'getDustAddress':
      case 'getUnshieldedBalances':
      case 'getShieldedBalances':
      case 'getDustBalance':
      case 'getTxHistory':
        return _Summary(
          headline: 'Read-only request — share this information with the dApp.',
          details: const [],
        );
      case 'hintUsage':
        final names = (params['methodNames'] as List?) ?? const [];
        return _Summary(
          headline:
              'Let the dApp use these read-only methods without asking each time.',
          details: [for (final name in names) ('method', name.toString())],
        );
      case 'makeTransfer':
        final outputs = (params['desiredOutputs'] as List?) ?? const [];
        return _Summary(
          headline: 'Build a transfer transaction with ${outputs.length} output(s).',
          details: [
            for (final o in outputs.cast<Map>().take(4))
              (o['type']?.toString() ?? 'token',
                  '${o['value']} → ${o['recipient']}'),
          ],
        );
      case 'submitTransaction':
        return _Summary(
          headline: 'Submit a pre-built transaction to the network.',
          details: [
            ('tx (truncated)', _truncate(params['tx']?.toString() ?? '')),
          ],
        );
      case 'signData':
        return _Summary(
          headline: 'Sign arbitrary data using your wallet key.',
          details: [
            ('encoding', params['options']?['encoding']?.toString() ?? '(unknown)'),
            ('data', _truncate(params['data']?.toString() ?? '')),
          ],
        );
      default:
        return _Summary(
          headline: 'Approve $method to let the dApp continue.',
          details: const [],
        );
    }
  }
}

class _Summary {
  _Summary({required this.headline, required this.details});
  final String headline;
  final List<(String, String)> details;
}

String _truncate(String s) {
  if (s.length <= 32) return s;
  return '${s.substring(0, 16)}…${s.substring(s.length - 8)}';
}
