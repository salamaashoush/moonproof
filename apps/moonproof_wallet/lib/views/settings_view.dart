import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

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
        automaticallyImplyLeading: false,
      ),
      body: ListView(
        children: [
          _SectionHeader(title: 'Network'),
          ListTile(
            leading: const Icon(Icons.account_tree_outlined),
            title: const Text('Network'),
            subtitle: Text('${network.name} · ${online ? "online" : "offline"}'),
            trailing: const Icon(Icons.chevron_right),
            onTap: () => _showNetworkPicker(context, ref),
          ),
          const Divider(height: 1),
          ListTile(
            leading: const Icon(Icons.contacts_outlined),
            title: const Text('Address book'),
            subtitle: const Text('Saved bech32 contacts on this network'),
            trailing: const Icon(Icons.chevron_right),
            onTap: () => context.go('/home/contacts'),
          ),
          const Divider(height: 1),
          const _ProvingBackendTile(),

          _SectionHeader(title: 'Wallet'),
          const _RevealSeedTile(),
          const Divider(height: 1),
          const _ChangePasswordTile(),
          const Divider(height: 1),
          ListTile(
            leading: const Icon(Icons.lock_outline),
            title: const Text('Lock wallet'),
            subtitle:
                const Text('Returns to the wallets list. Re-unlock with your password.'),
            onTap: () async {
              await ref.read(walletActionsProvider).lock();
              if (context.mounted) context.go('/wallets');
            },
          ),
          const Divider(height: 1),
          const _ForgetWalletTile(),

          _SectionHeader(title: 'Diagnostics'),
          ListTile(
            leading: const Icon(Icons.terminal),
            title: const Text('Developer console'),
            subtitle:
                const Text('Live tracing logs from the SDK — sync events, indexer, prover.'),
            trailing: const Icon(Icons.chevron_right),
            onTap: () => context.go('/home/devconsole'),
          ),
          const Divider(height: 1),
          ListTile(
            leading: const Icon(Icons.bug_report_outlined),
            title: const Text('System diagnostics'),
            subtitle:
                const Text('Paths, sizes, version — non-secret, safe to share.'),
            trailing: const Icon(Icons.chevron_right),
            onTap: () => _showDiagnosticsSheet(context),
          ),
          const Divider(height: 1),
          ListTile(
            leading: const Icon(Icons.info_outline),
            title: const Text('About Moonproof'),
            subtitle: const Text(
                'Self-custodial Midnight wallet built on the moonproof Rust core.'),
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

class _SectionHeader extends StatelessWidget {
  const _SectionHeader({required this.title});
  final String title;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 24, 16, 8),
      child: Text(
        title.toUpperCase(),
        style: theme.textTheme.labelSmall?.copyWith(
          color: theme.colorScheme.primary,
          letterSpacing: 1.2,
          fontWeight: FontWeight.w600,
        ),
      ),
    );
  }
}

class _RevealSeedTile extends ConsumerWidget {
  const _RevealSeedTile();

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final activeName = ref.watch(activeWalletNameProvider);
    return ListTile(
      leading: const Icon(Icons.visibility_outlined),
      title: const Text('Reveal recovery key'),
      subtitle: const Text(
        'Decrypt the keystore and show the raw 64-byte BIP39 seed (hex). '
        'Mnemonic phrase is not recoverable post-creation.',
      ),
      onTap: activeName == null
          ? null
          : () => _showRevealSeedSheet(context, activeName),
    );
  }
}

class _ChangePasswordTile extends ConsumerWidget {
  const _ChangePasswordTile();

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final activeName = ref.watch(activeWalletNameProvider);
    return ListTile(
      leading: const Icon(Icons.key_outlined),
      title: const Text('Change password'),
      subtitle: const Text('Re-encrypt the keystore under a new password.'),
      onTap: activeName == null
          ? null
          : () => _showChangePasswordSheet(context, activeName),
    );
  }
}

class _ForgetWalletTile extends ConsumerWidget {
  const _ForgetWalletTile();

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = Theme.of(context);
    final activeName = ref.watch(activeWalletNameProvider);
    return ListTile(
      leading: Icon(Icons.delete_forever_outlined, color: theme.colorScheme.error),
      title: Text('Forget this wallet',
          style: TextStyle(color: theme.colorScheme.error)),
      subtitle: const Text(
        'Removes the keystore from disk. Recover later with the seed phrase.',
      ),
      onTap: activeName == null
          ? null
          : () async {
              final ok = await showDialog<bool>(
                context: context,
                builder: (ctx) => AlertDialog(
                  title: Text('Forget $activeName?'),
                  content: const Text(
                    'This deletes the encrypted keystore from disk. The funds '
                    'remain on-chain — restore later from the seed phrase.',
                  ),
                  actions: [
                    TextButton(
                      onPressed: () => Navigator.of(ctx).pop(false),
                      child: const Text('Cancel'),
                    ),
                    FilledButton(
                      style: FilledButton.styleFrom(
                        backgroundColor: theme.colorScheme.error,
                      ),
                      onPressed: () => Navigator.of(ctx).pop(true),
                      child: const Text('Forget'),
                    ),
                  ],
                ),
              );
              if (ok != true) return;
              await ref.read(walletActionsProvider).lock();
              await ref.read(walletListProvider.notifier).delete(activeName);
              if (context.mounted) context.go('/wallets');
            },
    );
  }
}

Future<void> _showRevealSeedSheet(BuildContext context, String name) async {
  await showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    showDragHandle: true,
    builder: (ctx) => Padding(
      padding: EdgeInsets.only(bottom: MediaQuery.of(ctx).viewInsets.bottom),
      child: _RevealSeedSheet(name: name),
    ),
  );
}

class _RevealSeedSheet extends StatefulWidget {
  const _RevealSeedSheet({required this.name});
  final String name;

  @override
  State<_RevealSeedSheet> createState() => _RevealSeedSheetState();
}

class _RevealSeedSheetState extends State<_RevealSeedSheet> {
  final _password = TextEditingController();
  bool _busy = false;
  String? _error;
  String? _seedHex;

  @override
  void dispose() {
    _password.dispose();
    super.dispose();
  }

  Future<void> _reveal() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final hex = await keystoreExportSeedHex(
        name: widget.name,
        password: _password.text,
      );
      setState(() => _seedHex = hex);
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
          Text('Reveal recovery key', style: theme.textTheme.titleLarge),
          const SizedBox(height: 8),
          Text(
            'Anyone with this 64-byte hex string controls every key '
            'derived from this wallet. Keep it offline.',
            style: TextStyle(color: theme.colorScheme.outline),
          ),
          const SizedBox(height: 16),
          if (_seedHex == null) ...[
            TextField(
              controller: _password,
              obscureText: true,
              autofocus: true,
              decoration: const InputDecoration(labelText: 'Password'),
              onSubmitted: (_) => _busy ? null : _reveal(),
            ),
            if (_error != null) ...[
              const SizedBox(height: 12),
              Text(_error!, style: TextStyle(color: theme.colorScheme.error)),
            ],
            const SizedBox(height: 16),
            FilledButton(
              onPressed: _busy ? null : _reveal,
              child: _busy
                  ? const SizedBox(
                      width: 18,
                      height: 18,
                      child: CircularProgressIndicator(strokeWidth: 2),
                    )
                  : const Text('Reveal'),
            ),
          ] else ...[
            Container(
              padding: const EdgeInsets.all(12),
              decoration: BoxDecoration(
                color: theme.colorScheme.errorContainer,
                borderRadius: BorderRadius.circular(8),
              ),
              child: SelectableText(
                _seedHex!,
                style: const TextStyle(
                  fontFamily: 'monospace',
                  fontSize: 12,
                ),
              ),
            ),
            const SizedBox(height: 16),
            Row(
              mainAxisAlignment: MainAxisAlignment.end,
              children: [
                FilledButton(
                  onPressed: () => Navigator.of(context).pop(),
                  child: const Text('Done'),
                ),
              ],
            ),
          ],
        ],
      ),
    );
  }
}

Future<void> _showChangePasswordSheet(BuildContext context, String name) async {
  await showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    showDragHandle: true,
    builder: (ctx) => Padding(
      padding: EdgeInsets.only(bottom: MediaQuery.of(ctx).viewInsets.bottom),
      child: _ChangePasswordSheet(name: name),
    ),
  );
}

class _ChangePasswordSheet extends StatefulWidget {
  const _ChangePasswordSheet({required this.name});
  final String name;

  @override
  State<_ChangePasswordSheet> createState() => _ChangePasswordSheetState();
}

class _ChangePasswordSheetState extends State<_ChangePasswordSheet> {
  final _old = TextEditingController();
  final _newPw = TextEditingController();
  final _confirm = TextEditingController();
  bool _busy = false;
  String? _error;
  bool _done = false;

  @override
  void dispose() {
    _old.dispose();
    _newPw.dispose();
    _confirm.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    if (_newPw.text != _confirm.text) {
      setState(() => _error = "new password doesn't match confirmation");
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await keystoreChangePassword(
        name: widget.name,
        oldPassword: _old.text,
        newPassword: _newPw.text,
      );
      if (mounted) setState(() => _done = true);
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
          Text('Change password', style: theme.textTheme.titleLarge),
          const SizedBox(height: 16),
          if (_done) ...[
            Container(
              padding: const EdgeInsets.all(12),
              decoration: BoxDecoration(
                color: theme.colorScheme.primaryContainer,
                borderRadius: BorderRadius.circular(8),
              ),
              child: Text(
                'Password updated. Use the new one next time you unlock.',
                style: TextStyle(color: theme.colorScheme.onPrimaryContainer),
              ),
            ),
            const SizedBox(height: 16),
            FilledButton(
              onPressed: () => Navigator.of(context).pop(),
              child: const Text('Done'),
            ),
          ] else ...[
            TextField(
              controller: _old,
              obscureText: true,
              autofocus: true,
              decoration: const InputDecoration(labelText: 'Current password'),
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _newPw,
              obscureText: true,
              decoration: const InputDecoration(labelText: 'New password'),
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _confirm,
              obscureText: true,
              decoration: const InputDecoration(labelText: 'Confirm new password'),
              onSubmitted: (_) => _busy ? null : _submit(),
            ),
            if (_error != null) ...[
              const SizedBox(height: 12),
              Text(_error!, style: TextStyle(color: theme.colorScheme.error)),
            ],
            const SizedBox(height: 16),
            FilledButton(
              onPressed: _busy ? null : _submit,
              child: _busy
                  ? const SizedBox(
                      width: 18,
                      height: 18,
                      child: CircularProgressIndicator(strokeWidth: 2),
                    )
                  : const Text('Change password'),
            ),
          ],
        ],
      ),
    );
  }
}

Future<void> _showDiagnosticsSheet(BuildContext context) async {
  await showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    showDragHandle: true,
    builder: (_) => const _DiagnosticsSheet(),
  );
}

class _DiagnosticsSheet extends StatefulWidget {
  const _DiagnosticsSheet();

  @override
  State<_DiagnosticsSheet> createState() => _DiagnosticsSheetState();
}

class _DiagnosticsSheetState extends State<_DiagnosticsSheet> {
  Diagnostics? _diag;
  String? _error;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    try {
      final d = await readDiagnostics();
      if (!mounted) return;
      setState(() => _diag = d);
    } on Object catch (e) {
      if (!mounted) return;
      setState(() => _error = '$e');
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final d = _diag;
    return SafeArea(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(20, 8, 20, 24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text('System diagnostics', style: theme.textTheme.titleLarge),
            const SizedBox(height: 16),
            if (_error != null)
              Text(_error!, style: TextStyle(color: theme.colorScheme.error))
            else if (d == null)
              const Padding(
                padding: EdgeInsets.symmetric(vertical: 24),
                child: Center(child: CircularProgressIndicator()),
              )
            else
              ConstrainedBox(
                constraints: const BoxConstraints(maxHeight: 480),
                child: SingleChildScrollView(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      _DiagRow('SDK version', d.sdkVersion),
                      _DiagRow(
                        'Build',
                        d.gitCommit.isEmpty
                            ? d.buildProfile
                            : '${d.buildProfile} · ${d.gitCommit}',
                      ),
                      const Divider(),
                      _DiagRow('Keystore dir', d.keystoreDir),
                      _DiagRow(
                        'wallet.redb',
                        '${_fmtBytes(d.walletRedbBytes)} · ${d.walletRedbPath}',
                      ),
                      _DiagRow(
                        'address-book.json',
                        '${_fmtBytes(d.addressBookBytes)} · ${d.addressBookPath}',
                      ),
                      _DiagRow(
                        'custom-networks.json',
                        '${_fmtBytes(d.customNetworksBytes)} · ${d.customNetworksPath}',
                      ),
                      _DiagRow(
                        'proving-backend.json',
                        '${_fmtBytes(d.provingBackendBytes)} · ${d.provingBackendPath}',
                      ),
                      const Divider(),
                      _DiagRow(
                        'Midnight SRS dir',
                        '${_fmtBytes(d.midnightDataBytes)} · ${d.midnightDataDir}',
                      ),
                    ],
                  ),
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class _DiagRow extends StatelessWidget {
  const _DiagRow(this.label, this.value);
  final String label;
  final String value;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 6),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            label,
            style: TextStyle(
              fontSize: 12,
              color: theme.colorScheme.outline,
              fontWeight: FontWeight.w500,
            ),
          ),
          SelectableText(
            value,
            style: const TextStyle(fontFamily: 'monospace', fontSize: 12),
          ),
        ],
      ),
    );
  }
}

String _fmtBytes(int? bytes) {
  if (bytes == null) return '—';
  if (bytes < 1024) return '$bytes B';
  if (bytes < 1024 * 1024) {
    return '${(bytes / 1024).toStringAsFixed(1)} KB';
  }
  if (bytes < 1024 * 1024 * 1024) {
    return '${(bytes / (1024 * 1024)).toStringAsFixed(1)} MB';
  }
  return '${(bytes / (1024 * 1024 * 1024)).toStringAsFixed(2)} GB';
}

/// Persistent proving-backend toggle. Local proving works today; the
/// Remote / Local+serve options surface user intent and are wired
/// through to the bridge `ProvingBackend` JSON file so the choice
/// outlives the session. The actual prove path is still Local
/// in-process — a banner makes that clear so the user isn't
/// surprised.
/// Per-network proving backend tile. Subtitle shows the active
/// network's resolved choice (in-process / local proof server /
/// remote / custom). Tapping opens a Lace-style "Configure
/// Midnight Nodes" sheet — pick the proof server for THIS
/// network. Other networks' choices are independent.
class _ProvingBackendTile extends ConsumerStatefulWidget {
  const _ProvingBackendTile();

  @override
  ConsumerState<_ProvingBackendTile> createState() =>
      _ProvingBackendTileState();
}

class _ProvingBackendTileState extends ConsumerState<_ProvingBackendTile> {
  ProvingBackend? _backend;
  String? _loadError;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    final net = ref.read(selectedNetworkProvider);
    try {
      final b = await readProvingBackend(networkId: net.networkId);
      if (!mounted) return;
      setState(() => _backend = b);
    } on Object catch (e) {
      if (!mounted) return;
      setState(() => _loadError = '$e');
    }
  }

  String _summarize(ProvingBackend b, NetworkInfo net) {
    switch (b.kind) {
      case 'in_process':
        return 'In-process · moonproof ProverEngine';
      case 'local_proof_server':
        return 'Local proof server · ${b.url ?? "http://localhost:6300"}';
      case 'remote_official':
        return 'Remote (${net.name}) · ${b.url ?? net.proofServerRemoteUrl ?? "(none)"}';
      case 'custom':
        return 'Custom · ${b.url ?? "(no URL)"}';
      default:
        return b.kind;
    }
  }

  @override
  Widget build(BuildContext context) {
    final net = ref.watch(selectedNetworkProvider);
    // Reload when network changes.
    ref.listen(selectedNetworkProvider, (_, _) => _load());
    final subtitle = _loadError != null
        ? 'load error: $_loadError'
        : _backend == null
            ? 'loading…'
            : _summarize(_backend!, net);
    return ListTile(
      leading: const Icon(Icons.security_outlined),
      title: Text('Proving backend (${net.name})'),
      subtitle: Text(subtitle),
      trailing: const Icon(Icons.chevron_right),
      onTap: _backend == null
          ? null
          : () => showModalBottomSheet<void>(
                context: context,
                showDragHandle: true,
                isScrollControlled: true,
                builder: (_) => _ProvingBackendSheet(
                  network: net,
                  initial: _backend!,
                  onSaved: (b) {
                    setState(() => _backend = b);
                    Navigator.of(context).pop();
                  },
                ),
              ),
    );
  }
}

/// Backend kind keys. Match the Rust [`ProvingBackend.kind`] strings.
class _BackendKind {
  static const inProcess = 'in_process';
  static const localServer = 'local_proof_server';
  static const remoteOfficial = 'remote_official';
  static const custom = 'custom';
}

class _ProvingBackendSheet extends ConsumerStatefulWidget {
  const _ProvingBackendSheet({
    required this.network,
    required this.initial,
    required this.onSaved,
  });

  final NetworkInfo network;
  final ProvingBackend initial;
  final void Function(ProvingBackend) onSaved;

  @override
  ConsumerState<_ProvingBackendSheet> createState() =>
      _ProvingBackendSheetState();
}

class _ProvingBackendSheetState extends ConsumerState<_ProvingBackendSheet> {
  late String _kind;
  late TextEditingController _customUrl;
  bool _busy = false;
  String? _error;

  static const _defaultLocalUrl = 'http://127.0.0.1:6300';

  @override
  void initState() {
    super.initState();
    _kind = widget.initial.kind;
    _customUrl = TextEditingController(
      text: widget.initial.kind == _BackendKind.custom
          ? (widget.initial.url ?? '')
          : '',
    );
  }

  @override
  void dispose() {
    _customUrl.dispose();
    super.dispose();
  }

  /// Resolve the URL stored alongside `kind` based on the network's
  /// presets. In-process: null. Local: localhost:6300. Remote
  /// official: network's preset remote. Custom: user-entered.
  String? _resolveUrl(String kind) {
    switch (kind) {
      case _BackendKind.inProcess:
        return null;
      case _BackendKind.localServer:
        return widget.network.proofServerUrl ?? _defaultLocalUrl;
      case _BackendKind.remoteOfficial:
        return widget.network.proofServerRemoteUrl;
      case _BackendKind.custom:
        return _customUrl.text.trim();
      default:
        return null;
    }
  }

  bool get _remoteAvailable => widget.network.proofServerRemoteUrl != null;

  Future<void> _save() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final url = _resolveUrl(_kind);
      if (_kind == _BackendKind.custom && (url == null || url.isEmpty)) {
        throw FormatException('Custom URL required');
      }
      if (_kind == _BackendKind.remoteOfficial && url == null) {
        throw FormatException(
            'No published remote proof server for ${widget.network.name}');
      }
      final next = ProvingBackend(kind: _kind, url: url);
      await writeProvingBackend(
        networkId: widget.network.networkId,
        backend: next,
      );
      if (mounted) widget.onSaved(next);
    } on Object catch (e) {
      setState(() => _error = '$e');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return SafeArea(
      child: Padding(
        padding: EdgeInsets.fromLTRB(
          20,
          0,
          20,
          24 + MediaQuery.of(context).viewInsets.bottom,
        ),
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Padding(
                padding: const EdgeInsets.symmetric(vertical: 12),
                child: Text('Configure Midnight Nodes',
                    style: theme.textTheme.titleLarge),
              ),
              Text(
                'Proof server for ${widget.network.name}',
                style: theme.textTheme.bodyMedium?.copyWith(
                  color: theme.colorScheme.outline,
                ),
              ),
              const SizedBox(height: 16),
              RadioGroup<String>(
                groupValue: _kind,
                onChanged: (v) => setState(() => _kind = v ?? _kind),
                child: Column(
                  children: [
                    RadioListTile<String>(
                      value: _BackendKind.inProcess,
                      title: const Text('In-process'),
                      subtitle: const Text(
                        "Moonproof's built-in ProverEngine. No external "
                        'proof server. SRS lazy-fetched on first send.',
                      ),
                      contentPadding: EdgeInsets.zero,
                    ),
                    RadioListTile<String>(
                      value: _BackendKind.localServer,
                      title: const Text('Local proof server'),
                      subtitle: Text(
                        widget.network.proofServerUrl ?? _defaultLocalUrl,
                      ),
                      contentPadding: EdgeInsets.zero,
                    ),
                    // Hide the official remote option for networks
                    // without a published proof server (localdev).
                    if (_remoteAvailable)
                      RadioListTile<String>(
                        value: _BackendKind.remoteOfficial,
                        title: const Text('Remote (official)'),
                        subtitle: Text(widget.network.proofServerRemoteUrl!),
                        contentPadding: EdgeInsets.zero,
                      ),
                    RadioListTile<String>(
                      value: _BackendKind.custom,
                      title: const Text('Custom URL'),
                      subtitle:
                          const Text('Point at any HTTP proof server.'),
                      contentPadding: EdgeInsets.zero,
                    ),
                  ],
                ),
              ),
              if (_kind == _BackendKind.custom) ...[
                const SizedBox(height: 8),
                TextField(
                  controller: _customUrl,
                  decoration: const InputDecoration(
                    labelText: 'Custom proof-server URL',
                    hintText: 'https://proof.example.com',
                  ),
                  keyboardType: TextInputType.url,
                ),
              ],
              if (_error != null) ...[
                const SizedBox(height: 12),
                Text(_error!, style: TextStyle(color: theme.colorScheme.error)),
              ],
              const SizedBox(height: 16),
              FilledButton(
                onPressed: _busy ? null : _save,
                child: _busy
                    ? const SizedBox(
                        width: 20,
                        height: 20,
                        child: CircularProgressIndicator(strokeWidth: 2),
                      )
                    : const Text('Save'),
              ),
            ],
          ),
        ),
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
    final customNames = (ref.watch(customNetworksProvider).value ?? const [])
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
