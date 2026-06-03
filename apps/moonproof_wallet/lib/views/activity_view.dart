import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

import '../state/activity_state.dart';
import '../state/address_book_state.dart';
import '../state/wallet_state.dart';
import 'address_book_view.dart';

/// Activity tab — local tx-history + pending-tx rendering for the
/// active session. All data lives in the per-(owner, network) redb
/// store next to the keystore, so switching networks swaps the list
/// rather than mixing them.
class ActivityView extends ConsumerWidget {
  const ActivityView({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = Theme.of(context);
    final view = ref.watch(activityViewProvider);
    final filter = ref.watch(activityFilterProvider);

    return Scaffold(
      appBar: AppBar(
        title: const Text('Activity'),
        automaticallyImplyLeading: false,
        actions: [
          IconButton(
            tooltip: 'Forget local activity',
            icon: const Icon(Icons.delete_outline),
            onPressed: () => _confirmClear(context, ref),
          ),
        ],
      ),
      body: SafeArea(
        child: Column(
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 12, 16, 8),
              child: Wrap(
                spacing: 8,
                runSpacing: 8,
                children: [
                  for (final f in ActivityFilter.values)
                    ChoiceChip(
                      label: Text(f.label),
                      selected: filter == f,
                      onSelected: (_) => ref
                          .read(activityFilterProvider.notifier)
                          .state = f,
                    ),
                ],
              ),
            ),
            Expanded(
              child: view.when(
                loading: () => const Center(child: CircularProgressIndicator()),
                error: (e, _) => Center(
                  child: Padding(
                    padding: const EdgeInsets.all(16),
                    child: Text(
                      '$e',
                      style: TextStyle(color: theme.colorScheme.error),
                    ),
                  ),
                ),
                data: (data) => _ActivityList(
                  filter: filter,
                  entries: data.entries,
                  pending: data.pending,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Future<void> _confirmClear(BuildContext context, WidgetRef ref) async {
    final session = ref.read(activeSessionProvider);
    if (session == null) return;
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Forget local activity?'),
        content: const Text(
          'Clears the on-disk transaction history and pending list for '
          'this wallet on this network. The chain itself is untouched.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: const Text('Cancel'),
          ),
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(true),
            style: TextButton.styleFrom(
              foregroundColor: Theme.of(ctx).colorScheme.error,
            ),
            child: const Text('Forget'),
          ),
        ],
      ),
    );
    if (ok == true) {
      await sessionClearActivity(session: session);
    }
  }
}

class _ActivityList extends StatelessWidget {
  const _ActivityList({
    required this.filter,
    required this.entries,
    required this.pending,
  });

  final ActivityFilter filter;
  final List<TxHistoryEntryDto> entries;
  final List<PendingTxEntryDto> pending;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final showPending = filter == ActivityFilter.all ||
        filter == ActivityFilter.pending;
    final pendingInFlight =
        pending.where((p) => p.status == 'pending').toList();

    if (filter == ActivityFilter.pending && pendingInFlight.isEmpty) {
      return _emptyState(theme, 'Nothing in flight.');
    }
    if (filter != ActivityFilter.pending && entries.isEmpty &&
        (!showPending || pendingInFlight.isEmpty)) {
      return _emptyState(
        theme,
        filter == ActivityFilter.all
            ? 'No activity yet. Sent and received transfers show up here.'
            : 'No ${filter.label.toLowerCase()} transactions.',
      );
    }
    return ListView(
      padding: const EdgeInsets.fromLTRB(16, 8, 16, 24),
      children: [
        if (showPending && pendingInFlight.isNotEmpty) ...[
          Padding(
            padding: const EdgeInsets.fromLTRB(4, 4, 4, 8),
            child: Text(
              'In flight',
              style: theme.textTheme.titleSmall
                  ?.copyWith(color: theme.colorScheme.outline),
            ),
          ),
          for (final p in pendingInFlight) _PendingTile(entry: p),
          const SizedBox(height: 16),
        ],
        if (filter != ActivityFilter.pending && entries.isNotEmpty) ...[
          Padding(
            padding: const EdgeInsets.fromLTRB(4, 4, 4, 8),
            child: Text(
              'History',
              style: theme.textTheme.titleSmall
                  ?.copyWith(color: theme.colorScheme.outline),
            ),
          ),
          for (final e in entries) _HistoryTile(entry: e),
        ],
      ],
    );
  }

  Widget _emptyState(ThemeData theme, String text) {
    return Center(
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 32, vertical: 16),
        child: Text(
          text,
          textAlign: TextAlign.center,
          style: TextStyle(color: theme.colorScheme.outline),
        ),
      ),
    );
  }
}

class _PendingTile extends ConsumerWidget {
  const _PendingTile({required this.entry});
  final PendingTxEntryDto entry;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = Theme.of(context);
    return Card(
      margin: const EdgeInsets.symmetric(vertical: 4),
      child: ListTile(
        leading: CircleAvatar(
          backgroundColor: theme.colorScheme.tertiaryContainer,
          child: const SizedBox(
            width: 16,
            height: 16,
            child: CircularProgressIndicator(strokeWidth: 2),
          ),
        ),
        title: const Text('Pending submission'),
        subtitle: Text(
          _shortHash(entry.txHash),
          style: const TextStyle(fontFamily: 'monospace', fontSize: 12),
        ),
        trailing: Text(
          _relativeTime(entry.creationTimeMs.toInt()),
          style: TextStyle(
            color: theme.colorScheme.outline,
            fontSize: 12,
          ),
        ),
        onTap: () => _showTxDetail(context, ref, txHash: entry.txHash),
      ),
    );
  }
}

class _HistoryTile extends ConsumerWidget {
  const _HistoryTile({required this.entry});
  final TxHistoryEntryDto entry;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = Theme.of(context);
    final contacts = ref.watch(scopedAddressBookProvider);
    final contactName = entry.counterparty == null
        ? null
        : lookupContactName(contacts, entry.counterparty!);
    final isSent = entry.direction == 'sent';
    final isReceived = entry.direction == 'received';
    final amountStr = entry.amountAtomic == null
        ? null
        : formatNightAmount(entry.amountAtomic!);
    final colour = entry.status == 'success'
        ? (isSent ? theme.colorScheme.primary : theme.colorScheme.tertiary)
        : theme.colorScheme.error;

    final IconData icon;
    if (entry.status != 'success') {
      icon = Icons.error_outline;
    } else if (isReceived) {
      icon = Icons.arrow_downward;
    } else if (isSent) {
      icon = Icons.arrow_upward;
    } else {
      icon = Icons.swap_horiz;
    }

    final title = StringBuffer();
    if (isSent) {
      title.write('Sent');
    } else if (isReceived) {
      title.write('Received');
    } else {
      title.write('Transaction');
    }
    if (amountStr != null) {
      title.write(' $amountStr ');
      title.write((entry.token ?? 'NIGHT').toUpperCase());
    }

    return Card(
      margin: const EdgeInsets.symmetric(vertical: 4),
      child: ListTile(
        leading: CircleAvatar(
          backgroundColor: colour.withValues(alpha: 0.15),
          child: Icon(icon, color: colour, size: 20),
        ),
        title: Text(title.toString()),
        subtitle: Text(
          [
            ?contactName,
            if (contactName == null && entry.counterparty != null)
              _shortAddr(entry.counterparty!),
            _shortHash(entry.txHash),
          ].join(' · '),
          style: TextStyle(
            fontFamily: contactName != null ? null : 'monospace',
            fontSize: 12,
          ),
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
        ),
        trailing: Column(
          crossAxisAlignment: CrossAxisAlignment.end,
          mainAxisAlignment: MainAxisAlignment.center,
          children: [
            if (entry.timestampMs != null)
              Text(
                _relativeTime(entry.timestampMs!.toInt()),
                style: TextStyle(
                  color: theme.colorScheme.outline,
                  fontSize: 12,
                ),
              ),
            if (entry.status != 'success')
              Text(
                entry.status,
                style: TextStyle(
                  color: theme.colorScheme.error,
                  fontSize: 11,
                  fontWeight: FontWeight.w500,
                ),
              ),
          ],
        ),
        onTap: () => _showTxDetail(context, ref, entry: entry),
      ),
    );
  }
}

void _showTxDetail(
  BuildContext context,
  WidgetRef ref, {
  TxHistoryEntryDto? entry,
  String? txHash,
}) {
  final hash = entry?.txHash ?? txHash ?? '';
  final networkId = ref.read(selectedNetworkProvider).networkId;
  final contacts = ref.read(scopedAddressBookProvider);
  final contactName = entry?.counterparty == null
      ? null
      : lookupContactName(contacts, entry!.counterparty!);
  showModalBottomSheet<void>(
    context: context,
    showDragHandle: true,
    isScrollControlled: true,
    builder: (ctx) {
      final theme = Theme.of(ctx);
      return SafeArea(
        child: Padding(
          padding: EdgeInsets.fromLTRB(
            20,
            8,
            20,
            24 + MediaQuery.of(ctx).viewInsets.bottom,
          ),
          child: SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
              Text(
                entry == null
                    ? 'Pending transaction'
                    : (entry.direction == 'sent'
                        ? 'Sent transaction'
                        : entry.direction == 'received'
                            ? 'Received transaction'
                            : 'Transaction'),
                style: theme.textTheme.titleLarge,
              ),
              const SizedBox(height: 16),
              _DetailRow(label: 'Hash', value: hash, copyable: true),
              if (entry != null) ...[
                if (entry.counterparty != null) ...[
                  _DetailRow(
                    label: 'Counterparty',
                    value: contactName != null
                        ? '$contactName · ${entry.counterparty!}'
                        : entry.counterparty!,
                    copyable: true,
                  ),
                  if (contactName == null)
                    Padding(
                      padding: const EdgeInsets.only(left: 96, top: 4),
                      child: TextButton.icon(
                        onPressed: () async {
                          Navigator.of(ctx).pop();
                          await showAddressBookEditor(
                            context,
                            ref,
                            networkId: networkId,
                            prefilledBech32: entry.counterparty,
                          );
                        },
                        icon: const Icon(Icons.person_add_alt, size: 16),
                        label: const Text('Save as contact'),
                      ),
                    ),
                ],
                if (entry.amountAtomic != null)
                  _DetailRow(
                    label: 'Amount',
                    value:
                        '${formatNightAmount(entry.amountAtomic!)} ${(entry.token ?? "NIGHT").toUpperCase()}',
                  ),
                _DetailRow(label: 'Status', value: entry.status),
                if (entry.stage != null)
                  _DetailRow(label: 'Stage', value: entry.stage!),
                if (entry.blockHeight != null)
                  _DetailRow(
                    label: 'Block',
                    value:
                        '${entry.blockHeight} (${_shortHash(entry.blockHash ?? "")})',
                  ),
                if (entry.timestampMs != null)
                  _DetailRow(
                    label: 'Time',
                    value: DateTime.fromMillisecondsSinceEpoch(
                      entry.timestampMs!.toInt(),
                    ).toLocal().toString(),
                  ),
              ],
            ],
            ),
          ),
        ),
      );
    },
  );
}

class _DetailRow extends StatelessWidget {
  const _DetailRow({
    required this.label,
    required this.value,
    this.copyable = false,
  });

  final String label;
  final String value;
  final bool copyable;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 6),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          SizedBox(
            width: 96,
            child: Text(
              label,
              style: TextStyle(color: theme.colorScheme.outline),
            ),
          ),
          Expanded(
            child: SelectableText(
              value,
              style: const TextStyle(fontFamily: 'monospace', fontSize: 12),
            ),
          ),
          if (copyable)
            IconButton(
              tooltip: 'Copy',
              icon: const Icon(Icons.copy, size: 16),
              onPressed: () {
                Clipboard.setData(ClipboardData(text: value));
                ScaffoldMessenger.of(context).showSnackBar(
                  SnackBar(content: Text('$label copied')),
                );
              },
            ),
        ],
      ),
    );
  }
}

String _shortHash(String h) {
  if (h.length <= 14) return h;
  return '${h.substring(0, 8)}…${h.substring(h.length - 6)}';
}

String _shortAddr(String a) {
  if (a.length <= 18) return a;
  return '${a.substring(0, 10)}…${a.substring(a.length - 6)}';
}

String _relativeTime(int unixMs) {
  final now = DateTime.now().millisecondsSinceEpoch;
  final delta = now - unixMs;
  if (delta < 0) return 'just now';
  final secs = delta ~/ 1000;
  if (secs < 60) return '${secs}s ago';
  final mins = secs ~/ 60;
  if (mins < 60) return '${mins}m ago';
  final hrs = mins ~/ 60;
  if (hrs < 24) return '${hrs}h ago';
  final days = hrs ~/ 24;
  if (days < 7) return '${days}d ago';
  return DateTime.fromMillisecondsSinceEpoch(unixMs)
      .toLocal()
      .toString()
      .substring(0, 10);
}
