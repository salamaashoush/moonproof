import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../state/wallet_state.dart';
import 'home_top_bar.dart';

class HomeView extends ConsumerWidget {
  const HomeView({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = Theme.of(context);
    final addresses = ref.watch(activeAddressesProvider);
    final balances = ref.watch(walletBalancesProvider);
    final session = ref.watch(activeSessionProvider);
    final activeName = ref.watch(activeWalletNameProvider) ?? 'wallet';

    return Scaffold(
      appBar: HomeTopBar(activeWalletName: activeName),
      body: session == null
          ? const Center(child: CircularProgressIndicator())
          : RefreshIndicator(
              onRefresh: () => ref.read(walletBalancesProvider.notifier).sync(),
              child: ListView(
                padding: const EdgeInsets.fromLTRB(16, 16, 16, 24),
                children: [
                  _BalanceCard(balances: balances),
                  const SizedBox(height: 24),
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
              ),
            ),
    );
  }
}

class _BalanceCard extends StatelessWidget {
  const _BalanceCard({required this.balances});
  final AsyncValue balances;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    return Container(
      padding: const EdgeInsets.all(20),
      decoration: BoxDecoration(
        gradient: LinearGradient(
          colors: [scheme.primary, scheme.tertiary],
          begin: Alignment.topLeft,
          end: Alignment.bottomRight,
        ),
        borderRadius: BorderRadius.circular(16),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(
            'Balance',
            style: TextStyle(color: scheme.onPrimary.withValues(alpha: 0.85)),
          ),
          const SizedBox(height: 8),
          balances.when(
            loading: () => SizedBox(
              height: 32,
              child: LinearProgressIndicator(
                color: scheme.onPrimary,
                backgroundColor: scheme.onPrimary.withValues(alpha: 0.2),
              ),
            ),
            error: (e, _) => Text(
              'sync error: $e',
              style: TextStyle(color: scheme.onPrimary),
            ),
            data: (b) {
              final night = b == null ? '—' : formatNightAmount(b.nightAvailableAtomic);
              final dust = b == null ? '—' : formatNightAmount(b.dustAvailableAtomic);
              return Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    '$night NIGHT',
                    style: theme.textTheme.headlineMedium?.copyWith(
                      color: scheme.onPrimary,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                  const SizedBox(height: 4),
                  Text(
                    '$dust DUST available',
                    style: TextStyle(color: scheme.onPrimary.withValues(alpha: 0.85)),
                  ),
                ],
              );
            },
          ),
        ],
      ),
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
