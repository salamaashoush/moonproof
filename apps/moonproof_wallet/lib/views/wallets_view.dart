import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

import '../state/error_messages.dart';
import '../state/ui_prefs_state.dart';
import '../state/wallet_state.dart';
import '../widgets/biometric.dart';
import '../widgets/responsive.dart';

class WalletsView extends ConsumerWidget {
  const WalletsView({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final wallets = ref.watch(walletListProvider);
    return Scaffold(
      appBar: AppBar(title: const Text('Wallets')),
      body: wallets.when(
        loading: () => const Center(child: CircularProgressIndicator()),
        error: (e, _) => Center(child: Text('error: $e')),
        data: (list) {
          if (list.isEmpty) {
            return _Empty(onCreate: () => context.go('/create'));
          }
          return ResponsiveBody(
            maxWidth: 640,
            padding: EdgeInsets.zero,
            child: ListView.separated(
              padding: const EdgeInsets.all(16),
              itemCount: list.length,
              separatorBuilder: (_, _) => const SizedBox(height: 8),
              itemBuilder: (_, i) => _WalletTile(summary: list[i]),
            ),
          );
        },
      ),
      floatingActionButton: FloatingActionButton.extended(
        onPressed: () => context.go('/create'),
        icon: const Icon(Icons.add),
        label: const Text('New wallet'),
      ),
      bottomNavigationBar: SafeArea(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
          child: TextButton.icon(
            onPressed: () => context.go('/restore'),
            icon: const Icon(Icons.restore),
            label: const Text('Restore from seed phrase'),
          ),
        ),
      ),
    );
  }
}

class _Empty extends StatelessWidget {
  const _Empty({required this.onCreate});
  final VoidCallback onCreate;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(32),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(Icons.account_balance_wallet_outlined, size: 64, color: theme.colorScheme.outline),
            const SizedBox(height: 16),
            Text('No wallets yet', style: theme.textTheme.titleLarge),
            const SizedBox(height: 8),
            Text(
              'Create a new wallet or restore one from a seed phrase to get started.',
              textAlign: TextAlign.center,
              style: theme.textTheme.bodyMedium?.copyWith(color: theme.colorScheme.outline),
            ),
            const SizedBox(height: 24),
            FilledButton(onPressed: onCreate, child: const Text('Create wallet')),
          ],
        ),
      ),
    );
  }
}

class _WalletTile extends ConsumerWidget {
  const _WalletTile({required this.summary});
  final KeystoreSummary summary;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = Theme.of(context);
    return Card(
      margin: EdgeInsets.zero,
      child: ListTile(
        contentPadding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
        leading: CircleAvatar(
          backgroundColor: theme.colorScheme.primaryContainer,
          foregroundColor: theme.colorScheme.onPrimaryContainer,
          child: Text(summary.name.isNotEmpty ? summary.name[0].toUpperCase() : '?'),
        ),
        title: Text(summary.name, style: theme.textTheme.titleMedium),
        subtitle: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (summary.network != null) Text('network: ${summary.network}'),
            if (summary.nightAddress != null)
              Text(
                _shorten(summary.nightAddress!),
                style: TextStyle(
                  fontFamily: 'monospace',
                  fontSize: 12,
                  color: theme.colorScheme.outline,
                ),
              ),
          ],
        ),
        trailing: PopupMenuButton<String>(
          onSelected: (v) => _onAction(context, ref, v),
          itemBuilder: (_) => const [
            PopupMenuItem(value: 'delete', child: Text('Delete')),
          ],
        ),
        onTap: () => _showUnlockSheet(context, ref, summary),
      ),
    );
  }

  Future<void> _onAction(BuildContext context, WidgetRef ref, String action) async {
    if (action != 'delete') return;
    final ok = await showDialog<bool>(
      context: context,
      builder: (_) => AlertDialog(
        title: Text('Delete ${summary.name}?'),
        content: const Text(
          'This removes the keystore file from disk. The funds remain on chain — you can '
          'restore them later from the seed phrase.',
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Cancel')),
          TextButton(
            onPressed: () => Navigator.pop(context, true),
            style: TextButton.styleFrom(
              foregroundColor: Theme.of(context).colorScheme.error,
            ),
            child: const Text('Delete'),
          ),
        ],
      ),
    );
    if (ok ?? false) {
      await BiometricGate.clearStoredPassword(keystoreName: summary.name);
      await ref.read(walletListProvider.notifier).delete(summary.name);
    }
  }
}

Future<void> _showUnlockSheet(BuildContext context, WidgetRef ref, KeystoreSummary summary) async {
  // Non-dismissable: a half-typed password shouldn't vanish on a
  // backdrop tap, and dismissing without unlocking historically
  // left the UI in a confused state. Force an explicit Cancel /
  // Unlock decision.
  await showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    showDragHandle: false,
    isDismissible: false,
    enableDrag: false,
    builder: (ctx) => Padding(
      padding: EdgeInsets.only(
        bottom: MediaQuery.of(ctx).viewInsets.bottom,
      ),
      child: _UnlockSheet(summary: summary),
    ),
  );
}

class _UnlockSheet extends ConsumerStatefulWidget {
  const _UnlockSheet({required this.summary});
  final KeystoreSummary summary;

  @override
  ConsumerState<_UnlockSheet> createState() => _UnlockSheetState();
}

class _UnlockSheetState extends ConsumerState<_UnlockSheet> {
  final _password = TextEditingController();
  bool _busy = false;
  String? _error;
  bool _bioOffered = false;

  @override
  void dispose() {
    _password.dispose();
    super.dispose();
  }

  @override
  void initState() {
    super.initState();
    // Try biometric path on first build — don't block UI; if it
    // fails the user just types the password.
    WidgetsBinding.instance.addPostFrameCallback((_) => _maybeBio());
  }

  Future<void> _maybeBio() async {
    if (_bioOffered) return;
    _bioOffered = true;
    final prefs = ref.read(uiPrefsProvider).value;
    if (prefs == null || !prefs.biometricUnlock) return;
    if (!await BiometricGate.isAvailable()) return;
    final pw = await BiometricGate.readPassword(keystoreName: widget.summary.name);
    if (pw == null) return;
    final ok = await BiometricGate.authenticate(
      reason: 'Unlock ${widget.summary.name}',
    );
    if (!ok || !mounted) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await ref.read(walletActionsProvider).unlock(
            name: widget.summary.name,
            password: pw,
          );
      if (mounted) {
        Navigator.of(context).pop();
        GoRouter.of(context).go('/home');
      }
    } on Object catch (e) {
      // Stored password no longer matches — drop it so the user
      // re-types and we don't keep retrying with stale credentials.
      await BiometricGate.clearStoredPassword(keystoreName: widget.summary.name);
      if (mounted) setState(() => _error = friendlyError(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _submit() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await ref.read(walletActionsProvider).unlock(
            name: widget.summary.name,
            password: _password.text,
          );
      // First successful password unlock with biometric enabled?
      // Cache the password so subsequent unlocks can skip the form.
      final prefs = ref.read(uiPrefsProvider).value;
      if (prefs?.biometricUnlock == true && await BiometricGate.isAvailable()) {
        await BiometricGate.storePassword(
          keystoreName: widget.summary.name,
          password: _password.text,
        );
      }
      if (mounted) {
        Navigator.of(context).pop();
        GoRouter.of(context).go('/home');
      }
    } on Object catch (e) {
      setState(() => _error = friendlyError(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Padding(
      padding: const EdgeInsets.fromLTRB(24, 8, 24, 24),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text('Unlock ${widget.summary.name}', style: theme.textTheme.titleLarge),
          const SizedBox(height: 16),
          TextField(
            controller: _password,
            obscureText: true,
            autofocus: true,
            decoration: const InputDecoration(labelText: 'Password'),
            onSubmitted: (_) => _busy ? null : _submit(),
          ),
          if (_error != null) ...[
            const SizedBox(height: 12),
            Container(
              padding: const EdgeInsets.all(12),
              decoration: BoxDecoration(
                color: theme.colorScheme.errorContainer,
                borderRadius: BorderRadius.circular(8),
              ),
              child: Text(
                _error!,
                style: TextStyle(color: theme.colorScheme.onErrorContainer, fontSize: 13),
              ),
            ),
          ],
          const SizedBox(height: 16),
          Row(
            children: [
              Expanded(
                child: OutlinedButton(
                  onPressed: _busy
                      ? null
                      : () => Navigator.of(context).pop(),
                  child: const Text('Cancel'),
                ),
              ),
              const SizedBox(width: 12),
              Expanded(
                child: FilledButton(
                  onPressed: _busy ? null : _submit,
                  child: _busy
                      ? const SizedBox(
                          width: 18,
                          height: 18,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        )
                      : const Text('Unlock'),
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }
}

String _shorten(String s) {
  if (s.length <= 24) return s;
  return '${s.substring(0, 14)}…${s.substring(s.length - 8)}';
}
