import 'package:flutter/material.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

/// Read-only build + on-disk-state inspector. Lives inside the
/// app-wide dev-tools overlay's Diagnostics tab — no link from
/// Settings, since end users have no reason to read it.
class SystemDiagnosticsView extends StatefulWidget {
  const SystemDiagnosticsView({super.key});

  @override
  State<SystemDiagnosticsView> createState() => _SystemDiagnosticsViewState();
}

class _SystemDiagnosticsViewState extends State<SystemDiagnosticsView> {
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
    if (_error != null) {
      return Padding(
        padding: const EdgeInsets.all(16),
        child: Text(_error!, style: TextStyle(color: theme.colorScheme.error)),
      );
    }
    if (d == null) {
      return const Center(child: CircularProgressIndicator());
    }
    return ListView(
      padding: const EdgeInsets.fromLTRB(16, 12, 16, 24),
      children: [
        _DiagRow('SDK version', d.sdkVersion),
        _DiagRow(
          'Build',
          d.gitCommit.isEmpty ? d.buildProfile : '${d.buildProfile} · ${d.gitCommit}',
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
