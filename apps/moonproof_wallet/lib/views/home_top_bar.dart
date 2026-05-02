import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

import '../state/error_messages.dart';
import '../state/wallet_state.dart';
import '../widgets/responsive.dart';

/// Lace-style top bar: app logo + Midnight badge, active network
/// pill, sync status + resync icon, Receive / Send buttons, wallet
/// switcher dropdown.
///
/// Adapts to width. Compact (< 600px): badge text hides, sync label
/// hides, Receive / Send become icon-only, wallet switcher shows
/// avatar+caret only. Medium / desktop: full layout.
class HomeTopBar extends ConsumerWidget implements PreferredSizeWidget {
  const HomeTopBar({super.key, required this.activeWalletName});

  final String activeWalletName;

  /// Reserve the system status-bar inset so the bar doesn't sit
  /// underneath the OS clock / notification icons. `preferredSize`
  /// can't read MediaQuery — fall back to the first PlatformDispatcher
  /// view's padding which Scaffold uses to lay the appBar out.
  @override
  Size get preferredSize {
    final view = WidgetsBinding.instance.platformDispatcher.views.first;
    final topPx = view.padding.top / view.devicePixelRatio;
    return Size.fromHeight(64 + topPx);
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = Theme.of(context);
    final network = ref.watch(selectedNetworkProvider);
    final wsOpen = ref.watch(sessionOnlineProvider);
    final balances = ref.watch(walletBalancesProvider);
    final status = ref.watch(walletSyncStatusProvider);
    final online = wsOpen && status == 'online';
    final reconnecting = status == 'reconnecting';
    final syncing = !reconnecting &&
        (balances is AsyncLoading || status == 'connecting');
    final compact = isCompact(context);
    final topInset = MediaQuery.viewPaddingOf(context).top;

    return Container(
      height: 64 + topInset,
      padding: EdgeInsets.fromLTRB(
        compact ? 8 : 16,
        topInset,
        compact ? 8 : 16,
        0,
      ),
      decoration: BoxDecoration(
        color: theme.colorScheme.surface,
        border: Border(
          bottom: BorderSide(color: theme.colorScheme.outlineVariant),
        ),
      ),
      child: Row(
        children: [
          _MidnightBadge(compact: compact),
          SizedBox(width: compact ? 4 : 8),
          _NetworkPill(
            network: network,
            onTap: () => _showNetworkPicker(context, ref),
          ),
          SizedBox(width: compact ? 6 : 12),
          _SyncStatus(
            online: online,
            syncing: syncing,
            reconnecting: reconnecting,
            compact: compact,
            onResync: !syncing
                ? () => ref.read(walletBalancesProvider.notifier).refresh()
                : null,
          ),
          const Spacer(),
          if (compact) ...[
            IconButton(
              tooltip: 'Receive',
              icon: const Icon(Icons.arrow_downward, size: 20),
              visualDensity: VisualDensity.compact,
              padding: const EdgeInsets.all(6),
              constraints: const BoxConstraints(minWidth: 32, minHeight: 32),
              onPressed: () => context.go('/home/receive'),
            ),
            IconButton(
              tooltip: 'Send',
              icon: const Icon(Icons.arrow_upward, size: 20),
              visualDensity: VisualDensity.compact,
              padding: const EdgeInsets.all(6),
              constraints: const BoxConstraints(minWidth: 32, minHeight: 32),
              onPressed: online ? () => context.go('/home/send') : null,
            ),
          ] else ...[
            OutlinedButton.icon(
              onPressed: () => context.go('/home/receive'),
              icon: const Icon(Icons.arrow_downward, size: 16),
              label: const Text('Receive'),
              style: OutlinedButton.styleFrom(
                minimumSize: const Size(0, 36),
                padding: const EdgeInsets.symmetric(horizontal: 16),
                textStyle: const TextStyle(fontWeight: FontWeight.w500),
              ),
            ),
            const SizedBox(width: 8),
            FilledButton.icon(
              onPressed: online ? () => context.go('/home/send') : null,
              icon: const Icon(Icons.arrow_upward, size: 16),
              label: const Text('Send'),
              style: FilledButton.styleFrom(
                minimumSize: const Size(0, 36),
                padding: const EdgeInsets.symmetric(horizontal: 16),
                textStyle: const TextStyle(fontWeight: FontWeight.w500),
              ),
            ),
          ],
          SizedBox(width: compact ? 4 : 12),
          _WalletSwitcher(activeName: activeWalletName, compact: compact),
        ],
      ),
    );
  }
}

class _MidnightBadge extends StatelessWidget {
  const _MidnightBadge({this.compact = false});
  final bool compact;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Container(
      padding: EdgeInsets.symmetric(
        horizontal: compact ? 8 : 12,
        vertical: 6,
      ),
      decoration: BoxDecoration(
        color: theme.colorScheme.surfaceContainerHighest,
        borderRadius: BorderRadius.circular(20),
        border: Border.all(color: theme.colorScheme.outlineVariant),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Container(
            width: 18,
            height: 18,
            decoration: BoxDecoration(
              gradient: LinearGradient(
                colors: [theme.colorScheme.primary, theme.colorScheme.tertiary],
              ),
              shape: BoxShape.circle,
            ),
            child: Icon(Icons.nights_stay_rounded, size: 12, color: theme.colorScheme.onPrimary),
          ),
          if (!compact) ...[
            const SizedBox(width: 8),
            const Text(
              'Midnight',
              style: TextStyle(fontWeight: FontWeight.w600, fontSize: 13),
            ),
          ],
        ],
      ),
    );
  }
}

class _NetworkPill extends StatelessWidget {
  const _NetworkPill({required this.network, required this.onTap});
  final NetworkInfo network;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(20),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
        decoration: BoxDecoration(
          color: theme.colorScheme.surfaceContainerHighest,
          borderRadius: BorderRadius.circular(20),
        ),
        child: Text(
          _capitalize(network.name),
          style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w500),
        ),
      ),
    );
  }
}

class _SyncStatus extends StatelessWidget {
  const _SyncStatus({
    required this.online,
    required this.syncing,
    required this.reconnecting,
    required this.onResync,
    this.compact = false,
  });
  final bool online;
  final bool syncing;
  final bool reconnecting;
  final bool compact;
  final VoidCallback? onResync;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final (color, label) = reconnecting
        ? (theme.colorScheme.error, 'Sync error')
        : syncing
            ? (theme.colorScheme.tertiary, 'Syncing…')
            : online
                ? (Colors.greenAccent.shade400, 'Wallet synced')
                : (theme.colorScheme.outline, 'Offline');
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Container(
          width: 8,
          height: 8,
          decoration: BoxDecoration(color: color, shape: BoxShape.circle),
        ),
        if (!compact) ...[
          const SizedBox(width: 6),
          Text(
            label,
            style: TextStyle(fontSize: 12, color: theme.colorScheme.onSurfaceVariant),
          ),
        ],
        const SizedBox(width: 4),
        IconButton(
          icon: syncing
              ? const SizedBox(
                  width: 14,
                  height: 14,
                  child: CircularProgressIndicator(strokeWidth: 2),
                )
              : Icon(
                  reconnecting ? Icons.sync_problem_outlined : Icons.refresh,
                  size: 16,
                  color: reconnecting ? theme.colorScheme.error : null,
                ),
          onPressed: onResync,
          padding: EdgeInsets.zero,
          constraints: const BoxConstraints(minWidth: 28, minHeight: 28),
          tooltip: reconnecting ? 'Retry sync' : 'Sync now',
        ),
      ],
    );
  }
}

class _WalletSwitcher extends ConsumerWidget {
  const _WalletSwitcher({required this.activeName, this.compact = false});
  final String activeName;
  final bool compact;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = Theme.of(context);
    final wallets = ref.watch(walletListProvider).value ?? const [];
    return PopupMenuButton<String>(
      tooltip: 'Switch wallet',
      offset: const Offset(0, 44),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(12)),
      onSelected: (action) async {
        if (action.startsWith('switch:')) {
          final name = action.substring('switch:'.length);
          if (name == activeName) return;
          // Sign out of the current session, then prompt for the
          // picked wallet — session-switch needs a fresh unlock,
          // not just a lock-screen gate.
          await ref.read(walletActionsProvider).switchWallet();
          if (context.mounted) {
            await _showSwitchUnlockSheet(context, ref, name);
          }
        }
      },
      itemBuilder: (_) {
        final items = <PopupMenuEntry<String>>[
          PopupMenuItem(
            value: 'header',
            enabled: false,
            child: _ActiveHeader(name: activeName),
          ),
          const PopupMenuDivider(),
        ];
        for (final w in wallets) {
          if (w.name == activeName) continue;
          items.add(
            PopupMenuItem<String>(
              value: 'switch:${w.name}',
              child: ListTile(
                contentPadding: EdgeInsets.zero,
                dense: true,
                leading: CircleAvatar(
                  radius: 14,
                  backgroundColor: theme.colorScheme.primaryContainer,
                  child: Text(
                    w.name.isNotEmpty ? w.name[0].toUpperCase() : '?',
                    style: TextStyle(
                      color: theme.colorScheme.onPrimaryContainer,
                      fontSize: 12,
                    ),
                  ),
                ),
                title: Text(w.name, style: const TextStyle(fontSize: 13)),
              ),
            ),
          );
        }
        return items;
      },
      child: Container(
        padding: EdgeInsets.symmetric(
          horizontal: compact ? 6 : 10,
          vertical: 5,
        ),
        decoration: BoxDecoration(
          color: theme.colorScheme.primaryContainer.withValues(alpha: 0.4),
          borderRadius: BorderRadius.circular(20),
          border: Border.all(color: theme.colorScheme.primary, width: 1.5),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(
              Icons.account_balance_wallet_outlined,
              size: 16,
              color: theme.colorScheme.primary,
            ),
            if (!compact) ...[
              const SizedBox(width: 8),
              Text(
                activeName,
                style: TextStyle(
                  fontSize: 13,
                  fontWeight: FontWeight.w600,
                  color: theme.colorScheme.primary,
                ),
              ),
            ],
            const SizedBox(width: 4),
            Icon(Icons.expand_more, size: 16, color: theme.colorScheme.primary),
          ],
        ),
      ),
    );
  }
}

class _ActiveHeader extends StatelessWidget {
  const _ActiveHeader({required this.name});
  final String name;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Row(
      children: [
        Icon(
          Icons.account_balance_wallet,
          color: theme.colorScheme.primary,
          size: 20,
        ),
        const SizedBox(width: 8),
        Text(
          name,
          style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 14),
        ),
      ],
    );
  }
}

Future<void> _showNetworkPicker(BuildContext context, WidgetRef ref) async {
  final selected = ref.read(selectedNetworkProvider);
  await showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    showDragHandle: true,
    builder: (_) => _NetworkPickerSheet(currentName: selected.name),
  );
}

class _NetworkPickerSheet extends ConsumerStatefulWidget {
  const _NetworkPickerSheet({required this.currentName});
  final String currentName;

  @override
  ConsumerState<_NetworkPickerSheet> createState() =>
      _NetworkPickerSheetState();
}

class _NetworkPickerSheetState extends ConsumerState<_NetworkPickerSheet> {
  String? _busy;
  String? _error;

  Future<void> _switchTo(NetworkInfo info) async {
    setState(() {
      _busy = info.name;
      _error = null;
    });
    try {
      await ref.read(walletActionsProvider).disconnect();
      ref.read(selectedNetworkProvider.notifier).state = info;
      await ref.read(walletActionsProvider).connect(network: info);
      if (mounted) Navigator.of(context).pop();
    } on Object catch (e) {
      ref.read(selectedNetworkProvider.notifier).state = info;
      if (mounted) setState(() => _error = friendlyError(e));
    } finally {
      if (mounted) setState(() => _busy = null);
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final all = ref.watch(allNetworksProvider);
    return SafeArea(
      child: SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 12),
              child: Text('Pick network', style: theme.textTheme.titleLarge),
            ),
            for (final preset in all)
              ListTile(
                title: Text(_capitalize(preset.name)),
                subtitle: Text(
                  preset.nodeWs,
                  style: const TextStyle(fontFamily: 'monospace', fontSize: 12),
                ),
                trailing: preset.name == widget.currentName
                    ? const Icon(Icons.check)
                    : (_busy == preset.name
                        ? const SizedBox(
                            width: 18,
                            height: 18,
                            child: CircularProgressIndicator(strokeWidth: 2),
                          )
                        : null),
                onTap: _busy != null ? null : () => _switchTo(preset),
              ),
            if (_error != null)
              Padding(
                padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
                child: Text(
                  _error!,
                  style: TextStyle(color: theme.colorScheme.error, fontSize: 12),
                ),
              ),
          ],
        ),
      ),
    );
  }
}

Future<void> _showSwitchUnlockSheet(
  BuildContext context,
  WidgetRef ref,
  String name,
) async {
  await showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    isDismissible: false,
    enableDrag: false,
    showDragHandle: false,
    builder: (ctx) => Padding(
      padding: EdgeInsets.only(bottom: MediaQuery.of(ctx).viewInsets.bottom),
      child: _SwitchUnlockSheet(targetName: name),
    ),
  );
}

class _SwitchUnlockSheet extends ConsumerStatefulWidget {
  const _SwitchUnlockSheet({required this.targetName});
  final String targetName;

  @override
  ConsumerState<_SwitchUnlockSheet> createState() =>
      _SwitchUnlockSheetState();
}

class _SwitchUnlockSheetState extends ConsumerState<_SwitchUnlockSheet> {
  final _password = TextEditingController();
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _password.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await ref.read(walletActionsProvider).unlock(
            name: widget.targetName,
            password: _password.text,
          );
      if (mounted) Navigator.of(context).pop();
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
          Text('Unlock ${widget.targetName}', style: theme.textTheme.titleLarge),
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

String _capitalize(String s) =>
    s.isEmpty ? s : s[0].toUpperCase() + s.substring(1);
