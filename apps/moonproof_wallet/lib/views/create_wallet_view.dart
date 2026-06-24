import 'dart:math';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

import '../widgets/screen_shield.dart';

import '../state/error_messages.dart';
import '../state/wallet_state.dart';
import '../widgets/responsive.dart';
import 'configure_midnight_step.dart';

/// Lace-style 3-step Create flow:
///   1. Recovery setup    — generate + display + verify mnemonic
///   2. Wallet setup      — name + password
///   3. Configure Midnight — network + proof server + endpoints
class CreateWalletView extends ConsumerStatefulWidget {
  const CreateWalletView({super.key});

  @override
  ConsumerState<CreateWalletView> createState() => _CreateWalletViewState();
}

enum _Step { recoveryDisplay, recoveryVerify, walletSetup, configureMidnight, saving }

class _CreateWalletViewState extends ConsumerState<CreateWalletView> {
  _Step _step = _Step.recoveryDisplay;
  String? _mnemonic;
  bool _ackPhrase = false;

  // Verify state
  late List<int> _verifyIndices;
  late List<TextEditingController> _verifyInputs;

  // Wallet setup state
  final _name = TextEditingController(
    text: 'wallet-${DateTime.now().millisecondsSinceEpoch ~/ 1000}',
  );
  final _password = TextEditingController();
  final _passwordConfirm = TextEditingController();

  String? _error;

  @override
  void initState() {
    super.initState();
    _verifyIndices = [];
    _verifyInputs = [];
    _generate();
  }

  @override
  void dispose() {
    _name.dispose();
    _password.dispose();
    _passwordConfirm.dispose();
    for (final c in _verifyInputs) {
      c.dispose();
    }
    super.dispose();
  }

  Future<void> _generate() async {
    try {
      final phrase = await generateMnemonic(words: 24);
      setState(() {
        _mnemonic = phrase;
        _ackPhrase = false;
      });
    } on Object catch (e) {
      setState(() => _error = friendlyError(e));
    }
  }

  void _startVerify() {
    final rng = Random.secure();
    final pool = List<int>.generate(24, (i) => i)..shuffle(rng);
    _verifyIndices = pool.take(4).toList()..sort();
    for (final c in _verifyInputs) {
      c.dispose();
    }
    _verifyInputs = List.generate(_verifyIndices.length, (_) => TextEditingController());
    setState(() {
      _step = _Step.recoveryVerify;
      _error = null;
    });
  }

  bool get _verifyOk {
    if (_mnemonic == null) return false;
    final words = _mnemonic!.split(' ');
    for (var i = 0; i < _verifyIndices.length; i++) {
      final idx = _verifyIndices[i];
      if (_verifyInputs[i].text.trim().toLowerCase() != words[idx]) return false;
    }
    return true;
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
      await ref.read(walletListProvider.notifier).create(
            name: name,
            password: password,
            mnemonic: _mnemonic!,
            network: cfg.network.networkId,
          );
      ref.read(selectedNetworkProvider.notifier).state = cfg.network;
      await ref.read(walletActionsProvider).unlock(
            name: name,
            password: password,
            network: cfg.network,
          );
      // The keystore is sealed + the session is open — the password
      // is no longer needed; don't leave it sitting in the
      // controllers while the app navigates away. (Kept on the
      // failure path so a retry from the Midnight step still works.)
      _password.clear();
      _passwordConfirm.clear();
      // Best-effort connect — failures here surface on Home as offline.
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
      case _Step.recoveryDisplay:
        context.go('/welcome');
      case _Step.recoveryVerify:
        setState(() => _step = _Step.recoveryDisplay);
      case _Step.walletSetup:
        setState(() => _step = _Step.recoveryVerify);
      case _Step.configureMidnight:
        setState(() => _step = _Step.walletSetup);
      case _Step.saving:
        // No-op; saving has no back button.
        break;
    }
  }

  int get _stepIndex => switch (_step) {
        _Step.recoveryDisplay || _Step.recoveryVerify => 0,
        _Step.walletSetup => 1,
        _Step.configureMidnight => 2,
        _Step.saving => 2,
      };

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: const Text('Create wallet'),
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
      case _Step.recoveryDisplay:
        if (_mnemonic == null) {
          return const Center(child: CircularProgressIndicator());
        }
        return ScreenShield(
          child: _DisplayMnemonic(
            mnemonic: _mnemonic!,
            ack: _ackPhrase,
            onToggle: (v) => setState(() => _ackPhrase = v),
            onNext: _ackPhrase ? _startVerify : null,
          ),
        );
      case _Step.recoveryVerify:
        return _VerifyMnemonic(
          indices: _verifyIndices,
          inputs: _verifyInputs,
          onChanged: () => setState(() {}),
          onBackToDisplay: () => setState(() => _step = _Step.recoveryDisplay),
          onNext: _verifyOk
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
            Text(
              'Configure Midnight',
              style: Theme.of(context).textTheme.headlineSmall,
            ),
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
                submitLabel: 'Create wallet',
              ),
            ),
          ],
        );
      case _Step.saving:
        return const Center(child: CircularProgressIndicator());
    }
  }
}

class _DisplayMnemonic extends StatelessWidget {
  const _DisplayMnemonic({
    required this.mnemonic,
    required this.ack,
    required this.onToggle,
    required this.onNext,
  });

  final String mnemonic;
  final bool ack;
  final ValueChanged<bool> onToggle;
  final VoidCallback? onNext;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final words = mnemonic.split(' ');
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text('Recovery setup', style: theme.textTheme.headlineSmall),
        const SizedBox(height: 4),
        Text(
          'Write down these 24 words in order. They are the only way to recover this wallet on any network.',
          style: theme.textTheme.bodyMedium?.copyWith(color: theme.colorScheme.outline),
        ),
        const SizedBox(height: 16),
        Container(
          padding: const EdgeInsets.all(12),
          decoration: BoxDecoration(
            color: theme.colorScheme.errorContainer,
            borderRadius: BorderRadius.circular(8),
          ),
          child: Row(
            children: [
              Icon(Icons.warning_amber_rounded, color: theme.colorScheme.onErrorContainer),
              const SizedBox(width: 12),
              Expanded(
                child: Text(
                  'Anyone with these 24 words owns this wallet. Never store them in a screenshot, password manager, or cloud sync.',
                  style: TextStyle(color: theme.colorScheme.onErrorContainer, fontSize: 12),
                ),
              ),
            ],
          ),
        ),
        const SizedBox(height: 16),
        Expanded(
          child: GridView.builder(
            gridDelegate: const SliverGridDelegateWithFixedCrossAxisCount(
              crossAxisCount: 3,
              mainAxisSpacing: 8,
              crossAxisSpacing: 8,
              childAspectRatio: 3.2,
            ),
            itemCount: words.length,
            itemBuilder: (_, i) => Container(
              padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 8),
              decoration: BoxDecoration(
                color: theme.colorScheme.surfaceContainerHighest,
                borderRadius: BorderRadius.circular(10),
              ),
              alignment: Alignment.centerLeft,
              child: Row(
                children: [
                  SizedBox(
                    width: 24,
                    child: Text(
                      '${i + 1}.',
                      style: TextStyle(color: theme.colorScheme.outline, fontSize: 12),
                    ),
                  ),
                  Expanded(
                    child: Text(
                      words[i],
                      style: const TextStyle(fontFamily: 'monospace', fontWeight: FontWeight.w500),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
        const SizedBox(height: 8),
        OutlinedButton.icon(
          onPressed: () {
            Clipboard.setData(ClipboardData(text: mnemonic));
            ScaffoldMessenger.of(context).showSnackBar(
              const SnackBar(content: Text('Copied — clear your clipboard once written down')),
            );
          },
          icon: const Icon(Icons.copy),
          label: const Text('Copy seed phrase'),
        ),
        const SizedBox(height: 8),
        CheckboxListTile(
          value: ack,
          onChanged: (v) => onToggle(v ?? false),
          title: const Text('I have written these words down somewhere safe'),
          contentPadding: EdgeInsets.zero,
          controlAffinity: ListTileControlAffinity.leading,
        ),
        const SizedBox(height: 8),
        FilledButton(onPressed: onNext, child: const Text('Continue')),
      ],
    );
  }
}

class _VerifyMnemonic extends StatelessWidget {
  const _VerifyMnemonic({
    required this.indices,
    required this.inputs,
    required this.onChanged,
    required this.onBackToDisplay,
    required this.onNext,
  });

  final List<int> indices;
  final List<TextEditingController> inputs;
  final VoidCallback onChanged;
  final VoidCallback onBackToDisplay;
  final VoidCallback? onNext;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text('Verify your seed', style: theme.textTheme.headlineSmall),
        const SizedBox(height: 4),
        Text(
          'Type the requested words to confirm you wrote them down.',
          style: theme.textTheme.bodyMedium?.copyWith(color: theme.colorScheme.outline),
        ),
        const SizedBox(height: 16),
        ...List.generate(indices.length, (i) {
          return Padding(
            padding: const EdgeInsets.only(bottom: 12),
            child: TextField(
              controller: inputs[i],
              decoration: InputDecoration(labelText: 'Word #${indices[i] + 1}'),
              onChanged: (_) => onChanged(),
              autofocus: i == 0,
            ),
          );
        }),
        const SizedBox(height: 8),
        TextButton.icon(
          onPressed: onBackToDisplay,
          icon: const Icon(Icons.visibility),
          label: const Text('Show seed phrase again'),
        ),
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
