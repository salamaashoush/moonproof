import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:moonproof_sdk/moonproof_sdk.dart';

import '../state/error_messages.dart';
import '../state/wallet_state.dart';

class SettingsView extends ConsumerWidget {
  const SettingsView({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final network = ref.watch(selectedNetworkProvider);
    final online = ref.watch(sessionOnlineProvider);
    return Scaffold(
      appBar: AppBar(
        title: const Text('Settings'),
        leading: BackButton(onPressed: () => context.go('/home')),
      ),
      body: ListView(
        children: [
          ListTile(
            leading: const Icon(Icons.account_tree_outlined),
            title: const Text('Network'),
            subtitle: Text('${network.name} · ${online ? "online" : "offline"}'),
            trailing: const Icon(Icons.chevron_right),
            onTap: () => _showNetworkPicker(context, ref),
          ),
          const Divider(height: 1),
          ListTile(
            leading: const Icon(Icons.lock_outline),
            title: const Text('Lock wallet'),
            subtitle: const Text('Returns to the wallets list. Re-unlock with your password.'),
            onTap: () async {
              await ref.read(walletActionsProvider).lock();
              if (context.mounted) context.go('/wallets');
            },
          ),
          const Divider(height: 1),
          ListTile(
            leading: const Icon(Icons.security_outlined),
            title: const Text('Proving backend'),
            subtitle: const Text('Local — in-process ProverEngine'),
            enabled: false,
          ),
          const Divider(height: 1),
          ListTile(
            leading: const Icon(Icons.info_outline),
            title: const Text('About Moonproof'),
            subtitle: const Text('Self-custodial Midnight wallet built on the moonproof Rust core.'),
            onTap: () => showAboutDialog(
              context: context,
              applicationName: 'Moonproof Wallet',
              applicationVersion: '0.1.0',
              applicationLegalese: '© Moonproof — Apache-2.0 / MIT.',
            ),
          ),
        ],
      ),
    );
  }
}

Future<void> _showNetworkPicker(BuildContext context, WidgetRef ref) async {
  final current = ref.read(selectedNetworkProvider);
  await showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    showDragHandle: true,
    builder: (ctx) => _NetworkPickerSheet(currentName: current.name),
  );
}

class _NetworkPickerSheet extends ConsumerStatefulWidget {
  const _NetworkPickerSheet({required this.currentName});
  final String currentName;

  @override
  ConsumerState<_NetworkPickerSheet> createState() => _NetworkPickerSheetState();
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
      // Disconnect current node, then connect against the new
      // network. UI reflects the change via sessionOnlineProvider.
      await ref.read(walletActionsProvider).disconnect();
      ref.read(selectedNetworkProvider.notifier).state = info;
      await ref.read(walletActionsProvider).connect(network: info);
      if (mounted) Navigator.of(context).pop();
    } on Object catch (e) {
      // Connection failure: keep the new selection so the user can
      // retry from the Home banner.
      ref.read(selectedNetworkProvider.notifier).state = info;
      if (mounted) {
        setState(() => _error = friendlyError(e));
      }
    } finally {
      if (mounted) setState(() => _busy = null);
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final all = ref.watch(allNetworksProvider);
    final customNames = (ref.watch(customNetworksProvider).valueOrNull ?? const [])
        .map((n) => n.name)
        .toSet();
    return SafeArea(
      child: SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 12),
              child: Text('Pick a network', style: theme.textTheme.titleLarge),
            ),
            for (final preset in all)
              Dismissible(
                key: ValueKey('net-${preset.name}'),
                direction: customNames.contains(preset.name)
                    ? DismissDirection.endToStart
                    : DismissDirection.none,
                background: Container(
                  alignment: Alignment.centerRight,
                  padding: const EdgeInsets.symmetric(horizontal: 24),
                  color: theme.colorScheme.errorContainer,
                  child: Icon(Icons.delete, color: theme.colorScheme.onErrorContainer),
                ),
                onDismissed: (_) async {
                  await ref.read(customNetworksProvider.notifier).remove(preset.name);
                },
                child: ListTile(
                  title: Row(
                    children: [
                      Text(preset.name),
                      if (customNames.contains(preset.name)) ...[
                        const SizedBox(width: 8),
                        Container(
                          padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                          decoration: BoxDecoration(
                            color: theme.colorScheme.secondaryContainer,
                            borderRadius: BorderRadius.circular(4),
                          ),
                          child: Text(
                            'custom',
                            style: TextStyle(
                              fontSize: 10,
                              color: theme.colorScheme.onSecondaryContainer,
                            ),
                          ),
                        ),
                      ],
                    ],
                  ),
                  subtitle: Text(
                    preset.nodeWs,
                    style: const TextStyle(fontFamily: 'monospace', fontSize: 12),
                  ),
                  trailing: preset.name == widget.currentName
                      ? const Icon(Icons.check)
                      : (_busy == preset.name
                          ? const SizedBox(width: 18, height: 18, child: CircularProgressIndicator(strokeWidth: 2))
                          : null),
                  onTap: _busy != null ? null : () => _switchTo(preset),
                ),
              ),
            const Divider(),
            ListTile(
              leading: const Icon(Icons.add),
              title: const Text('Add custom network'),
              subtitle: const Text('Point at a private testnet or staging endpoint.'),
              onTap: _busy != null
                  ? null
                  : () async {
                      Navigator.of(context).pop();
                      await _showAddCustomSheet(context, ref);
                    },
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

Future<void> _showAddCustomSheet(BuildContext context, WidgetRef ref) async {
  await showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    showDragHandle: true,
    builder: (ctx) => Padding(
      padding: EdgeInsets.only(bottom: MediaQuery.of(ctx).viewInsets.bottom),
      child: const _AddCustomNetworkForm(),
    ),
  );
}

class _AddCustomNetworkForm extends ConsumerStatefulWidget {
  const _AddCustomNetworkForm();

  @override
  ConsumerState<_AddCustomNetworkForm> createState() => _AddCustomNetworkFormState();
}

class _AddCustomNetworkFormState extends ConsumerState<_AddCustomNetworkForm> {
  final _name = TextEditingController();
  final _indexerHttp = TextEditingController();
  final _nodeWs = TextEditingController();
  final _networkId = TextEditingController(text: 'undeployed');
  final _chainKind = TextEditingController();
  final _proofServer = TextEditingController();
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    for (final c in [_name, _indexerHttp, _nodeWs, _networkId, _chainKind, _proofServer]) {
      c.dispose();
    }
    super.dispose();
  }

  bool get _ok =>
      _name.text.trim().isNotEmpty &&
      _indexerHttp.text.trim().isNotEmpty &&
      _nodeWs.text.trim().isNotEmpty &&
      _networkId.text.trim().isNotEmpty;

  Future<void> _submit() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final entry = NetworkInfo(
        name: _name.text.trim(),
        indexerHttp: _indexerHttp.text.trim(),
        nodeWs: _nodeWs.text.trim(),
        networkId: _networkId.text.trim(),
        chainKind: _chainKind.text.trim().isEmpty ? null : _chainKind.text.trim(),
        proofServerUrl:
            _proofServer.text.trim().isEmpty ? null : _proofServer.text.trim(),
      );
      await ref.read(customNetworksProvider.notifier).save(entry);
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
    return SafeArea(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(24, 8, 24, 24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text('Add custom network', style: theme.textTheme.titleLarge),
            const SizedBox(height: 16),
            TextField(
              controller: _name,
              decoration: const InputDecoration(
                labelText: 'Name',
                helperText: 'Used as the entry label. Cannot be a built-in preset name.',
              ),
              autofocus: true,
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _indexerHttp,
              decoration: const InputDecoration(
                labelText: 'Indexer HTTP URL',
                hintText: 'https://indexer.example.midnight.network/api/v4/graphql',
              ),
              keyboardType: TextInputType.url,
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _nodeWs,
              decoration: const InputDecoration(
                labelText: 'Node WebSocket URL',
                hintText: 'wss://rpc.example.midnight.network',
              ),
              keyboardType: TextInputType.url,
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _networkId,
              decoration: const InputDecoration(
                labelText: 'Network ID',
                helperText: 'Stamped on outgoing transactions. Use a known preset id or a custom label.',
              ),
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _chainKind,
              decoration: const InputDecoration(
                labelText: 'Chain kind (optional)',
                helperText: 'Drives the mainnet-refusal guard. Leave blank to default to the network ID.',
              ),
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _proofServer,
              decoration: const InputDecoration(
                labelText: 'Proof server URL (optional)',
                hintText: 'http://127.0.0.1:6300',
              ),
              keyboardType: TextInputType.url,
            ),
            if (_error != null) ...[
              const SizedBox(height: 12),
              Text(_error!, style: TextStyle(color: theme.colorScheme.error)),
            ],
            const SizedBox(height: 16),
            FilledButton(
              onPressed: _busy || !_ok ? null : _submit,
              child: _busy
                  ? const SizedBox(width: 18, height: 18, child: CircularProgressIndicator(strokeWidth: 2))
                  : const Text('Save'),
            ),
          ],
        ),
      ),
    );
  }
}
