import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

import '../state/error_messages.dart';
import '../state/wallet_state.dart';
import '../widgets/responsive.dart';
import 'configure_midnight_step.dart';

/// Lace-style 3-step Restore flow:
///   1. Recovery setup    — enter mnemonic
///   2. Wallet setup      — name + password
///   3. Configure Midnight — network + proof server + endpoints
class RestoreWalletView extends ConsumerStatefulWidget {
  const RestoreWalletView({super.key});

  @override
  ConsumerState<RestoreWalletView> createState() => _RestoreWalletViewState();
}

enum _Step { mnemonic, walletSetup, configureMidnight, saving }

class _RestoreWalletViewState extends ConsumerState<RestoreWalletView> {
  _Step _step = _Step.mnemonic;
  final _mnemonic = TextEditingController();
  bool _mnemonicValid = false;

  final _name = TextEditingController(
    text: 'wallet-${DateTime.now().millisecondsSinceEpoch ~/ 1000}',
  );
  final _password = TextEditingController();
  final _passwordConfirm = TextEditingController();
  String? _error;

  @override
  void dispose() {
    _mnemonic.dispose();
    _name.dispose();
    _password.dispose();
    _passwordConfirm.dispose();
    super.dispose();
  }

  Future<void> _validateMnemonic() async {
    final phrase = _mnemonic.text.trim().split(RegExp(r'\s+')).join(' ');
    final ok = validateMnemonic(phrase: phrase);
    setState(() => _mnemonicValid = ok);
  }

  bool get _walletSetupOk =>
      _name.text.trim().isNotEmpty &&
      _password.text.length >= 8 &&
      _password.text == _passwordConfirm.text;

  Future<void> _saveAndConnect(MidnightConfig cfg) async {
    final name = _name.text.trim();
    final password = _password.text;
    setState(() {
      _step = _Step.saving;
      _error = null;
    });
    try {
      final phrase = _mnemonic.text.trim().split(RegExp(r'\s+')).join(' ');
      await ref.read(walletListProvider.notifier).create(
            name: name,
            password: password,
            mnemonic: phrase,
            network: cfg.network.networkId,
          );
      ref.read(selectedNetworkProvider.notifier).state = cfg.network;
      await ref.read(walletActionsProvider).unlock(
            name: name,
            password: password,
            network: cfg.network,
          );
      // Password no longer needed — clear the controllers so it
      // doesn't linger after the flow leaves this screen. (Kept on
      // the failure path so a retry from the Midnight step works.)
      _password.clear();
      _passwordConfirm.clear();
      try {
        await ref.read(walletActionsProvider).connect(network: cfg.network);
      } on Object {
        // ignore — Home banner shows offline state.
      }
      if (mounted) GoRouter.of(context).go('/home');
    } on Object catch (e) {
      setState(() {
        _error = friendlyError(e);
        _step = _Step.configureMidnight;
      });
      // Don't rethrow — `configure_midnight_step` would catch + render
      // its own duplicate error banner. The parent owns the display.
    }
  }

  void _onBack() {
    switch (_step) {
      case _Step.mnemonic:
        context.go('/welcome');
      case _Step.walletSetup:
        setState(() => _step = _Step.mnemonic);
      case _Step.configureMidnight:
        setState(() => _step = _Step.walletSetup);
      case _Step.saving:
        break;
    }
  }

  int get _stepIndex => switch (_step) {
        _Step.mnemonic => 0,
        _Step.walletSetup => 1,
        _Step.configureMidnight => 2,
        _Step.saving => 2,
      };

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: const Text('Restore wallet'),
        leading: BackButton(onPressed: _onBack),
      ),
      body: SafeArea(
        child: ResponsiveBody(
          maxWidth: 720,
          padding: const EdgeInsets.symmetric(horizontal: 24, vertical: 16),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              OnboardingStepIndicator(
                currentStep: _stepIndex,
                steps: const ['Recovery', 'Wallet', 'Midnight'],
              ),
              const SizedBox(height: 24),
              Expanded(child: _buildStep()),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildStep() {
    switch (_step) {
      case _Step.mnemonic:
        return _MnemonicEntry(
          controller: _mnemonic,
          valid: _mnemonicValid,
          onChanged: _validateMnemonic,
          onNext: _mnemonicValid
              ? () => setState(() => _step = _Step.walletSetup)
              : null,
        );
      case _Step.walletSetup:
        return _WalletSetupForm(
          name: _name,
          password: _password,
          passwordConfirm: _passwordConfirm,
          onChanged: () => setState(() {}),
          onNext: _walletSetupOk
              ? () => setState(() {
                    _step = _Step.configureMidnight;
                    _error = null;
                  })
              : null,
        );
      case _Step.configureMidnight:
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text('Configure Midnight', style: Theme.of(context).textTheme.headlineSmall),
            const SizedBox(height: 8),
            Text(
              'Pick the network this wallet targets and how it proves transactions.',
              style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                    color: Theme.of(context).colorScheme.outline,
                  ),
            ),
            const SizedBox(height: 16),
            if (_error != null) ...[
              Container(
                padding: const EdgeInsets.all(12),
                decoration: BoxDecoration(
                  color: Theme.of(context).colorScheme.errorContainer,
                  borderRadius: BorderRadius.circular(8),
                ),
                child: Text(
                  _error!,
                  style: TextStyle(color: Theme.of(context).colorScheme.onErrorContainer),
                ),
              ),
              const SizedBox(height: 16),
            ],
            Expanded(
              child: ConfigureMidnightStep(
                onSubmit: _saveAndConnect,
                submitLabel: 'Restore wallet',
              ),
            ),
          ],
        );
      case _Step.saving:
        return const Center(child: CircularProgressIndicator());
    }
  }
}

class _MnemonicEntry extends StatelessWidget {
  const _MnemonicEntry({
    required this.controller,
    required this.valid,
    required this.onChanged,
    required this.onNext,
  });

  final TextEditingController controller;
  final bool valid;
  final VoidCallback onChanged;
  final VoidCallback? onNext;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text('Recovery setup', style: theme.textTheme.headlineSmall),
        const SizedBox(height: 4),
        Text(
          'Type or paste the 12 / 15 / 18 / 21 / 24-word BIP39 mnemonic.',
          style: theme.textTheme.bodyMedium?.copyWith(color: theme.colorScheme.outline),
        ),
        const SizedBox(height: 16),
        TextField(
          controller: controller,
          maxLines: 6,
          decoration: InputDecoration(
            labelText: 'Seed phrase',
            suffixIcon: valid
                ? Icon(Icons.check_circle, color: theme.colorScheme.primary)
                : null,
          ),
          onChanged: (_) => onChanged(),
          autofocus: true,
        ),
        if (controller.text.trim().isNotEmpty && !valid) ...[
          const SizedBox(height: 8),
          Text(
            'Mnemonic does not validate against the BIP39 wordlist + checksum.',
            style: TextStyle(color: theme.colorScheme.error),
          ),
        ],
        const Spacer(),
        FilledButton(onPressed: onNext, child: const Text('Continue')),
      ],
    );
  }
}

class _WalletSetupForm extends StatelessWidget {
  const _WalletSetupForm({
    required this.name,
    required this.password,
    required this.passwordConfirm,
    required this.onChanged,
    required this.onNext,
  });

  final TextEditingController name;
  final TextEditingController password;
  final TextEditingController passwordConfirm;
  final VoidCallback onChanged;
  final VoidCallback? onNext;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text('Wallet setup', style: theme.textTheme.headlineSmall),
        const SizedBox(height: 4),
        Text(
          'Pick a name and a password. The password unlocks the keystore on this device.',
          style: theme.textTheme.bodyMedium?.copyWith(color: theme.colorScheme.outline),
        ),
        const SizedBox(height: 16),
        TextField(
          controller: name,
          decoration: const InputDecoration(labelText: 'Wallet name'),
          onChanged: (_) => onChanged(),
          autofocus: true,
        ),
        const SizedBox(height: 12),
        TextField(
          controller: password,
          obscureText: true,
          decoration: const InputDecoration(
            labelText: 'Password',
            helperText: 'Min 8 characters.',
          ),
          onChanged: (_) => onChanged(),
        ),
        const SizedBox(height: 12),
        TextField(
          controller: passwordConfirm,
          obscureText: true,
          decoration: const InputDecoration(labelText: 'Confirm password'),
          onChanged: (_) => onChanged(),
        ),
        const Spacer(),
        FilledButton(onPressed: onNext, child: const Text('Continue')),
      ],
    );
  }
}
