import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

import '../state/error_messages.dart';
import '../state/wallet_state.dart';

/// Result emitted by [ConfigureMidnightStep] when the user finishes
/// the network + proof-server configuration step.
class MidnightConfig {
  const MidnightConfig({required this.network});
  final NetworkInfo network;
}

/// Step 3 of the Lace-style onboarding flow — pick network + proof
/// server, with the indexer / node URLs editable so users can point
/// at a private testnet or staging endpoint without going through the
/// "Add custom network" path first.
class ConfigureMidnightStep extends ConsumerStatefulWidget {
  const ConfigureMidnightStep({
    super.key,
    required this.onSubmit,
    required this.submitLabel,
  });

  final Future<void> Function(MidnightConfig) onSubmit;
  final String submitLabel;

  @override
  ConsumerState<ConfigureMidnightStep> createState() =>
      _ConfigureMidnightStepState();
}

class _ConfigureMidnightStepState extends ConsumerState<ConfigureMidnightStep> {
  late String _selectedNetworkName;
  late TextEditingController _nodeWs;
  late TextEditingController _indexerHttp;
  late TextEditingController _proofServer;
  bool _useRemoteProver = false;
  bool _busy = false;
  String? _error;

  List<NetworkInfo> get _presets => ref.read(allNetworksProvider);

  NetworkInfo get _selected =>
      _presets.firstWhere((p) => p.name == _selectedNetworkName);

  @override
  void initState() {
    super.initState();
    final initial = _initialNetwork();
    _selectedNetworkName = initial.name;
    _nodeWs = TextEditingController(text: initial.nodeWs);
    _indexerHttp = TextEditingController(text: initial.indexerHttp);
    _proofServer = TextEditingController(
      text: initial.proofServerUrl ?? 'http://127.0.0.1:6300',
    );
  }

  NetworkInfo _initialNetwork() {
    final list = ref.read(allNetworksProvider);
    // Default to preprod (most-likely-target for new users) if
    // present, else local-dev, else first.
    return list.firstWhere(
      (p) => p.name == 'preprod',
      orElse: () => list.firstWhere(
        (p) => p.name == 'localdev',
        orElse: () => list.first,
      ),
    );
  }

  @override
  void dispose() {
    _nodeWs.dispose();
    _indexerHttp.dispose();
    _proofServer.dispose();
    super.dispose();
  }

  void _switchNetwork(String name) {
    final preset = _presets.firstWhere((p) => p.name == name);
    setState(() {
      _selectedNetworkName = name;
      _nodeWs.text = preset.nodeWs;
      _indexerHttp.text = preset.indexerHttp;
      _proofServer.text =
          preset.proofServerUrl ?? 'http://127.0.0.1:6300';
    });
  }

  Future<void> _submit() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final base = _selected;
      final config = MidnightConfig(
        network: NetworkInfo(
          name: base.name,
          indexerHttp: _indexerHttp.text.trim(),
          nodeWs: _nodeWs.text.trim(),
          networkId: base.networkId,
          chainKind: base.chainKind,
          proofServerUrl:
              _useRemoteProver ? _proofServer.text.trim() : null,
        ),
      );
      await widget.onSubmit(config);
    } on Object catch (e) {
      setState(() => _error = friendlyError(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  bool get _canSubmit {
    if (_busy) return false;
    if (_nodeWs.text.trim().isEmpty) return false;
    if (_indexerHttp.text.trim().isEmpty) return false;
    if (_useRemoteProver && _proofServer.text.trim().isEmpty) return false;
    return true;
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final presets = _presets;
    return SingleChildScrollView(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(
            'Network',
            style: theme.textTheme.titleMedium?.copyWith(fontWeight: FontWeight.w600),
          ),
          const SizedBox(height: 8),
          Wrap(
            spacing: 12,
            runSpacing: 8,
            children: [
              for (final preset in presets)
                ChoiceChip(
                  label: Text(preset.name),
                  selected: preset.name == _selectedNetworkName,
                  onSelected: _busy ? null : (_) => _switchNetwork(preset.name),
                ),
            ],
          ),
          const SizedBox(height: 24),
          Text(
            'Proof server',
            style: theme.textTheme.titleMedium?.copyWith(fontWeight: FontWeight.w600),
          ),
          const SizedBox(height: 8),
          RadioGroup<bool>(
            groupValue: _useRemoteProver,
            onChanged: (v) {
              if (_busy) return;
              setState(() => _useRemoteProver = v ?? false);
            },
            child: Column(
              children: [
                RadioListTile<bool>(
                  value: true,
                  title: const Text('Remote'),
                  subtitle: TextField(
                    controller: _proofServer,
                    enabled: _useRemoteProver && !_busy,
                    decoration: const InputDecoration(
                      isDense: true,
                      hintText: 'http://127.0.0.1:6300',
                    ),
                  ),
                  contentPadding: EdgeInsets.zero,
                ),
                RadioListTile<bool>(
                  value: false,
                  title: const Text('Local'),
                  subtitle: const Text(
                    'In-process ProverEngine. SRS files lazy-fetched on first prove.',
                  ),
                  contentPadding: EdgeInsets.zero,
                ),
              ],
            ),
          ),
          const SizedBox(height: 16),
          Text(
            'Endpoints',
            style: theme.textTheme.titleMedium?.copyWith(fontWeight: FontWeight.w600),
          ),
          const SizedBox(height: 8),
          TextField(
            controller: _nodeWs,
            enabled: !_busy,
            onChanged: (_) => setState(() {}),
            decoration: const InputDecoration(
              labelText: 'Node address',
              helperText: 'wss://rpc.<network>.midnight.network',
            ),
            keyboardType: TextInputType.url,
          ),
          const SizedBox(height: 12),
          TextField(
            controller: _indexerHttp,
            enabled: !_busy,
            onChanged: (_) => setState(() {}),
            decoration: const InputDecoration(
              labelText: 'Indexer address',
              helperText: 'https://indexer.<network>.midnight.network/api/v4/graphql',
            ),
            keyboardType: TextInputType.url,
          ),
          if (_error != null) ...[
            const SizedBox(height: 16),
            Container(
              padding: const EdgeInsets.all(12),
              decoration: BoxDecoration(
                color: theme.colorScheme.errorContainer,
                borderRadius: BorderRadius.circular(8),
              ),
              child: Text(
                _error!,
                style: TextStyle(color: theme.colorScheme.onErrorContainer, fontSize: 12),
              ),
            ),
          ],
          const SizedBox(height: 24),
          FilledButton(
            onPressed: _canSubmit ? _submit : null,
            child: _busy
                ? const SizedBox(width: 20, height: 20, child: CircularProgressIndicator(strokeWidth: 2))
                : Text(widget.submitLabel),
          ),
        ],
      ),
    );
  }
}

/// Horizontal "Step N of 3" indicator with labels — shown at the top
/// of every onboarding screen. Compact enough for desktop + mobile.
class OnboardingStepIndicator extends StatelessWidget {
  const OnboardingStepIndicator({
    super.key,
    required this.currentStep,
    required this.steps,
  });

  final int currentStep; // zero-indexed
  final List<String> steps;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Row(
      crossAxisAlignment: CrossAxisAlignment.center,
      children: [
        for (var i = 0; i < steps.length; i++) ...[
          Container(
            width: 24,
            height: 24,
            alignment: Alignment.center,
            decoration: BoxDecoration(
              shape: BoxShape.circle,
              color: i <= currentStep
                  ? theme.colorScheme.primary
                  : theme.colorScheme.surfaceContainerHighest,
            ),
            child: Text(
              '${i + 1}',
              style: TextStyle(
                color: i <= currentStep
                    ? theme.colorScheme.onPrimary
                    : theme.colorScheme.outline,
                fontWeight: FontWeight.w600,
                fontSize: 12,
              ),
            ),
          ),
          const SizedBox(width: 8),
          Text(
            steps[i],
            style: TextStyle(
              color: i <= currentStep
                  ? theme.colorScheme.onSurface
                  : theme.colorScheme.outline,
              fontWeight: i == currentStep ? FontWeight.w600 : FontWeight.w400,
            ),
          ),
          if (i < steps.length - 1) ...[
            const SizedBox(width: 12),
            Expanded(
              child: Container(
                height: 2,
                color: i < currentStep
                    ? theme.colorScheme.primary
                    : theme.colorScheme.surfaceContainerHighest,
              ),
            ),
            const SizedBox(width: 12),
          ],
        ],
      ],
    );
  }
}
