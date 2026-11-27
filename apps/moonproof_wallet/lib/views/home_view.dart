import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

import '../state/activity_state.dart';
import '../state/wallet_state.dart';
import 'home_top_bar.dart';

class HomeView extends ConsumerWidget {
  const HomeView({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final addresses = ref.watch(activeAddressesProvider);
    final balances = ref.watch(walletBalancesProvider);
    final session = ref.watch(activeSessionProvider);
    final activeName = ref.watch(activeWalletNameProvider) ?? 'wallet';
    // Keep the sync auto-retry alive while Home is mounted — it
    // re-subscribes the sync stream after a transient terminal error.
    ref.watch(syncAutoRetryProvider);

    return Scaffold(
      appBar: HomeTopBar(activeWalletName: activeName),
      body: session == null
          ? const Center(child: CircularProgressIndicator())
          : Column(
              children: [
                const _SyncErrorBanner(),
                const _NoticeBanner(),
                Expanded(
                  child: RefreshIndicator(
                    onRefresh: () async =>
                        ref.read(walletBalancesProvider.notifier).refresh(),
                    child: LayoutBuilder(
                builder: (context, constraints) {
                  // Phone: stacked column.
                  // Desktop (>=900 with the rail eaten on the left,
                  // ~750px content width remaining): two-column —
                  // balance + addresses on the left, activity feed
                  // on the right.
                  final wide = constraints.maxWidth >= 900;
                  final balanceCard = _BalanceCard(balances: balances);
                  final addressesCard = _AddressesCard(addresses: addresses);
                  final activityCard = const _RecentActivitySection();

                  if (!wide) {
                    return ListView(
                      padding: const EdgeInsets.fromLTRB(16, 16, 16, 24),
                      children: [
                        balanceCard,
                        const SizedBox(height: 24),
                        addressesCard,
                        const SizedBox(height: 24),
                        activityCard,
                      ],
                    );
                  }
                  return SingleChildScrollView(
                    padding: const EdgeInsets.fromLTRB(24, 24, 24, 32),
                    child: Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Expanded(
                          flex: 5,
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: [
                              balanceCard,
                              const SizedBox(height: 24),
                              addressesCard,
                            ],
                          ),
                        ),
                        const SizedBox(width: 24),
                        Expanded(
                          flex: 4,
                          child: activityCard,
                        ),
                      ],
                    ),
                  );
                },
              ),
                  ),
                ),
              ],
            ),
    );
  }
}

class _SyncErrorBanner extends ConsumerWidget {
  const _SyncErrorBanner();

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = Theme.of(context);
    final err = ref.watch(walletSyncErrorProvider);
    if (err == null) return const SizedBox.shrink();
    return MaterialBanner(
      backgroundColor: theme.colorScheme.errorContainer,
      content: Text(
        err,
        style: TextStyle(color: theme.colorScheme.onErrorContainer),
      ),
      leading: Icon(
        Icons.sync_problem_outlined,
        color: theme.colorScheme.error,
      ),
      actions: [
        TextButton(
          onPressed: () =>
              ref.read(walletBalancesProvider.notifier).refresh(),
          child: const Text('Retry'),
        ),
        TextButton(
          onPressed: () =>
              ref.read(walletSyncErrorProvider.notifier).dismiss(),
          child: const Text('Dismiss'),
        ),
      ],
    );
  }
}

class _NoticeBanner extends ConsumerWidget {
  const _NoticeBanner();

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = Theme.of(context);
    final notice = ref.watch(walletNoticeProvider);
    if (notice == null) return const SizedBox.shrink();
    return MaterialBanner(
      backgroundColor: theme.colorScheme.surfaceContainerHighest,
      content: Text(notice),
      leading: Icon(
        Icons.info_outline,
        color: theme.colorScheme.primary,
      ),
      actions: [
        TextButton(
          onPressed: () =>
              ref.read(walletNoticeProvider.notifier).dismiss(),
          child: const Text('Dismiss'),
        ),
      ],
    );
  }
}

class _AddressesCard extends StatelessWidget {
  const _AddressesCard({required this.addresses});
  final AsyncValue<WalletAddresses?> addresses;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text('Addresses', style: theme.textTheme.titleMedium),
        const SizedBox(height: 8),
        addresses.when(
          loading: () => const Padding(
            padding: EdgeInsets.all(16),
            child: LinearProgressIndicator(),
          ),
          error: (e, _) => Text(
            'error: $e',
            style: TextStyle(color: theme.colorScheme.error),
          ),
          data: (a) => a == null
              ? const SizedBox.shrink()
              : Column(
                  children: [
                    _AddressTile(label: 'NIGHT', value: a.nightBech32),
                    if (a.shieldedBech32 != null)
                      _AddressTile(label: 'Shielded', value: a.shieldedBech32!),
                    if (a.dustBech32 != null)
                      _AddressTile(label: 'DUST', value: a.dustBech32!),
                  ],
                ),
        ),
      ],
    );
  }
}

class _RecentActivitySection extends ConsumerWidget {
  const _RecentActivitySection();

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = Theme.of(context);
    final history = ref.watch(txHistoryStreamProvider);
    final pending = ref.watch(pendingTxStreamProvider);

    final pendingInFlight = (pending.value ?? const <PendingTxEntryDto>[])
        .where((p) => p.status == 'pending')
        .toList();
    final recent = (history.value ?? const <TxHistoryEntryDto>[])
        .take(3)
        .toList();

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            Text('Activity', style: theme.textTheme.titleMedium),
            const Spacer(),
            TextButton(
              onPressed: () => context.go('/home/activity'),
              child: const Text('See all'),
            ),
          ],
        ),
        const SizedBox(height: 8),
        if (pendingInFlight.isEmpty && recent.isEmpty)
          Padding(
            padding: const EdgeInsets.symmetric(vertical: 12),
            child: Text(
              'No transactions yet.',
              style: TextStyle(color: theme.colorScheme.outline),
            ),
          )
        else ...[
          for (final p in pendingInFlight.take(2))
            _CompactRow(
              icon: Icons.hourglass_top,
              colour: theme.colorScheme.tertiary,
              title: 'Pending',
              subtitle: _shortHash(p.txHash),
              onTap: () => context.go('/home/activity'),
            ),
          for (final e in recent)
            _CompactRow(
              icon: e.direction == 'received'
                  ? Icons.arrow_downward
                  : Icons.arrow_upward,
              colour: e.status == 'success'
                  ? theme.colorScheme.primary
                  : theme.colorScheme.error,
              title: e.amountAtomic != null
                  ? '${e.direction == "received" ? "Received" : "Sent"} ${formatNightAmount(e.amountAtomic!)} ${(e.token ?? "NIGHT").toUpperCase()}'
                  : (e.direction == 'received' ? 'Received' : 'Sent'),
              subtitle: _shortHash(e.txHash),
              onTap: () => context.go('/home/activity'),
            ),
        ],
      ],
    );
  }
}

class _CompactRow extends StatelessWidget {
  const _CompactRow({
    required this.icon,
    required this.colour,
    required this.title,
    required this.subtitle,
    required this.onTap,
  });

  final IconData icon;
  final Color colour;
  final String title;
  final String subtitle;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return ListTile(
      contentPadding: EdgeInsets.zero,
      leading: CircleAvatar(
        backgroundColor: colour.withValues(alpha: 0.15),
        child: Icon(icon, color: colour, size: 18),
      ),
      title: Text(title),
      subtitle: Text(
        subtitle,
        style: const TextStyle(fontFamily: 'monospace', fontSize: 12),
      ),
      onTap: onTap,
    );
  }
}

String _shortHash(String h) {
  if (h.length <= 14) return h;
  return '${h.substring(0, 8)}…${h.substring(h.length - 6)}';
}

class _BalanceCard extends StatelessWidget {
  const _BalanceCard({required this.balances});
  final AsyncValue balances;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final isDark = theme.brightness == Brightness.dark;
    return Container(
      padding: const EdgeInsets.all(22),
      decoration: BoxDecoration(
        gradient: LinearGradient(
          colors: isDark
              ? const [Color(0xFF231710), Color(0xFF161A23), Color(0xFF11141B)]
              : [scheme.primary, const Color(0xFFFF9447)],
          begin: Alignment.topLeft,
          end: Alignment.bottomRight,
        ),
        borderRadius: BorderRadius.circular(20),
        border: Border.all(
          color: isDark
              ? scheme.primary.withValues(alpha: 0.42)
              : Colors.transparent,
        ),
        boxShadow: [
          BoxShadow(
            color: (isDark ? Colors.black : scheme.primary).withValues(alpha: 0.25),
            blurRadius: 28,
            offset: const Offset(0, 14),
            spreadRadius: -10,
          ),
        ],
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(
            'BALANCE',
            style: TextStyle(
              fontSize: 11,
              fontWeight: FontWeight.w700,
              letterSpacing: 1.15,
              color: isDark
                  ? scheme.primary
                  : scheme.onPrimary.withValues(alpha: 0.85),
            ),
          ),
          const SizedBox(height: 8),
          // Render placeholder dashes immediately on first build —
          // the reactive sync stream emits the first balances frame
          // within a poll interval. Showing "—" instead of an
          // infinite progress bar keeps the UI honest about not
          // having any value yet.
          Builder(builder: (_) {
            final b = balances.value;
            final night =
                b == null ? '—' : formatNightAmount(b.nightAvailableAtomic);
            final dust =
                b == null ? '—' : formatDustAmount(b.dustAvailableAtomic);
            return Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  crossAxisAlignment: CrossAxisAlignment.center,
                  children: [
                    Text(
                      '$night NIGHT',
                      style: theme.textTheme.headlineMedium?.copyWith(
                        color: scheme.onPrimary,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                    if (balances is AsyncLoading) ...[
                      const SizedBox(width: 12),
                      SizedBox(
                        width: 14,
                        height: 14,
                        child: CircularProgressIndicator(
                          strokeWidth: 2,
                          color: scheme.onPrimary.withValues(alpha: 0.85),
                        ),
                      ),
                    ],
                  ],
                ),
                const SizedBox(height: 4),
                Text(
                  '$dust DUST available',
                  style: TextStyle(color: scheme.onPrimary.withValues(alpha: 0.85)),
                ),
                const SizedBox(height: 8),
                _DustDesignationButton(balances: b),
              ],
            );
          }),
        ],
      ),
    );
  }
}

/// Dust-designation control on the balance card — registers (or
/// deregisters) the wallet's NIGHT for dust generation, the Lace "dust
/// designation" flow. Shows "Generating dust" once designated.
class _DustDesignationButton extends ConsumerStatefulWidget {
  const _DustDesignationButton({required this.balances});
  final WalletBalances? balances;
  @override
  ConsumerState<_DustDesignationButton> createState() =>
      _DustDesignationButtonState();
}

class _DustDesignationButtonState
    extends ConsumerState<_DustDesignationButton> {
  bool _busy = false;

  // Lace's `getDesignationTargetType`: designated when NIGHT is
  // registered for dust generation OR dust is already accruing. The
  // bridge now reports `nightRegistered` so this is accurate even
  // before any dust has accrued (avoids "designate" → "already
  // designated" when registered-but-zero-dust).
  bool get _designated {
    final b = widget.balances;
    if (b == null) return false;
    return b.nightRegistered ||
        (BigInt.tryParse(b.dustAvailableAtomic) ?? BigInt.zero) > BigInt.zero;
  }

  Future<void> _run(
    Future<TransferOutcome> Function() action,
    String verb,
  ) async {
    setState(() => _busy = true);
    try {
      final outcome = await action();
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text('$verb submitted (${outcome.stage})')),
      );
    } on Object catch (e) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text('$verb failed: $e'),
          backgroundColor: Theme.of(context).colorScheme.error,
        ),
      );
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final onCard = Theme.of(context).colorScheme.onPrimary;
    final actions = ref.read(walletActionsProvider);
    if (_busy) {
      return Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          SizedBox(
            width: 14,
            height: 14,
            child: CircularProgressIndicator(
              strokeWidth: 2,
              color: onCard.withValues(alpha: 0.85),
            ),
          ),
          const SizedBox(width: 8),
          Text('working…', style: TextStyle(color: onCard.withValues(alpha: 0.85))),
        ],
      );
    }
    if (_designated) {
      return Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(Icons.bolt, size: 16, color: onCard.withValues(alpha: 0.85)),
          const SizedBox(width: 4),
          Text('Generating dust',
              style: TextStyle(color: onCard.withValues(alpha: 0.85))),
          const SizedBox(width: 8),
          TextButton(
            onPressed: () => _run(actions.undesignateDust, 'Stop dust'),
            style: TextButton.styleFrom(
              foregroundColor: onCard,
              minimumSize: Size.zero,
              padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
            ),
            child: const Text('Stop'),
          ),
        ],
      );
    }
    return OutlinedButton.icon(
      onPressed: () => _run(actions.designateDust, 'Dust designation'),
      icon: const Icon(Icons.bolt, size: 16),
      style: OutlinedButton.styleFrom(
        foregroundColor: onCard,
        side: BorderSide(color: onCard.withValues(alpha: 0.5)),
        minimumSize: Size.zero,
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
      ),
      label: const Text('Designate NIGHT for dust'),
    );
  }
}

class _AddressTile extends StatelessWidget {
  const _AddressTile({required this.label, required this.value});
  final String label;
  final String value;

  @override
  Widget build(BuildContext context) {
    return Card(
      margin: const EdgeInsets.symmetric(vertical: 4),
      child: ListTile(
        title: Text(label),
        subtitle: Text(
          value,
          style: const TextStyle(fontFamily: 'monospace', fontSize: 12),
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
        ),
        trailing: IconButton(
          icon: const Icon(Icons.copy),
          onPressed: () {
            Clipboard.setData(ClipboardData(text: value));
            ScaffoldMessenger.of(context).showSnackBar(
              SnackBar(content: Text('$label address copied')),
            );
          },
        ),
      ),
    );
  }
}
