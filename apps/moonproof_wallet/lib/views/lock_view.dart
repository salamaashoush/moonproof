import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

import '../state/error_messages.dart';
import '../state/ui_prefs_state.dart';
import '../state/wallet_state.dart';
import '../widgets/biometric.dart';
import '../widgets/responsive.dart';

/// Lock screen — shown after the session has been securely dropped
/// (seed + signing keys wiped in the Rust core). Re-authenticates
/// against the on-disk keystore via password or biometric, then
/// re-opens a fresh session via [`WalletActions.resumeFromLock`] and
/// clears [`lockedProvider`] so the router returns the user to the
/// wallet routes.
///
/// "Switch wallet" drops back to the wallets list — the active
/// wallet name is cleared so a different keystore can be unlocked.
class LockView extends ConsumerStatefulWidget {
  const LockView({super.key});

  @override
  ConsumerState<LockView> createState() => _LockViewState();
}

class _LockViewState extends ConsumerState<LockView> {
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
    WidgetsBinding.instance.addPostFrameCallback((_) => _maybeBio());
  }

  Future<void> _maybeBio() async {
    if (_bioOffered) return;
    _bioOffered = true;
    final name = ref.read(activeWalletNameProvider);
    final prefs = ref.read(uiPrefsProvider).value;
    if (name == null || prefs == null || !prefs.biometricUnlock) return;
    if (!await BiometricGate.isAvailable()) return;
    final pw = await BiometricGate.readPassword(keystoreName: name);
    if (pw == null) return;
    final ok = await BiometricGate.authenticate(reason: 'Unlock $name');
    if (!ok || !mounted) return;
    await _verify(pw, viaBio: true);
  }

  Future<void> _verify(String password, {bool viaBio = false}) async {
    final name = ref.read(activeWalletNameProvider);
    if (name == null) {
      // No active wallet — bounce to wallets list.
      if (mounted) context.go('/wallets');
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    // The password is captured in the parameter — drop it from the
    // text field immediately so it doesn't linger in the controller.
    _password.clear();
    try {
      // Verify password against the on-disk keystore first — fast
      // failure path that doesn't trigger a full session re-open.
      final ok = await keystoreVerifyPassword(
        name: name,
        password: password,
      );
      if (!ok) {
        if (mounted) setState(() => _error = 'Wrong password');
        if (viaBio) {
          await BiometricGate.clearStoredPassword(keystoreName: name);
        }
        return;
      }
      // Re-derive the seed + open a fresh session. The previous
      // session was wiped on lock — this is a real re-key.
      await ref.read(walletActionsProvider).resumeFromLock(password: password);
      if (mounted) context.go('/home');
    } on Object catch (e) {
      if (mounted) setState(() => _error = friendlyError(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _bioButton() async {
    final name = ref.read(activeWalletNameProvider);
    if (name == null) return;
    final pw = await BiometricGate.readPassword(keystoreName: name);
    if (pw == null) {
      setState(() => _error = 'No biometric password stored — type below');
      return;
    }
    final ok = await BiometricGate.authenticate(reason: 'Unlock $name');
    if (ok) await _verify(pw, viaBio: true);
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final name = ref.watch(activeWalletNameProvider) ?? 'wallet';
    final prefs = ref.watch(uiPrefsProvider).value;
    final bioEnabled = prefs?.biometricUnlock ?? false;
    return Scaffold(
      // No app bar — locked screen, no destinations.
      body: SafeArea(
        child: ResponsiveBody(
          maxWidth: 460,
          padding: const EdgeInsets.fromLTRB(24, 32, 24, 24),
          child: Column(
            mainAxisAlignment: MainAxisAlignment.center,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Icon(Icons.lock_rounded,
                  size: 64, color: theme.colorScheme.primary),
              const SizedBox(height: 24),
              Text(
                'Wallet locked',
                style: theme.textTheme.headlineSmall,
                textAlign: TextAlign.center,
              ),
              const SizedBox(height: 8),
              Text(
                'Enter your password to unlock $name.',
                textAlign: TextAlign.center,
                style: TextStyle(color: theme.colorScheme.outline),
              ),
              const SizedBox(height: 32),
              TextField(
                controller: _password,
                obscureText: true,
                autofocus: true,
                decoration: const InputDecoration(labelText: 'Password'),
                onSubmitted: _busy ? null : (_) => _verify(_password.text),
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
                    style: TextStyle(
                      color: theme.colorScheme.onErrorContainer,
                      fontSize: 13,
                    ),
                  ),
                ),
              ],
              const SizedBox(height: 16),
              FilledButton(
                onPressed: _busy ? null : () => _verify(_password.text),
                child: _busy
                    ? const SizedBox(
                        width: 18,
                        height: 18,
                        child: CircularProgressIndicator(strokeWidth: 2),
                      )
                    : const Text('Unlock'),
              ),
              if (bioEnabled) ...[
                const SizedBox(height: 12),
                OutlinedButton.icon(
                  onPressed: _busy ? null : _bioButton,
                  icon: const Icon(Icons.fingerprint),
                  label: const Text('Use biometrics'),
                ),
              ],
              const SizedBox(height: 24),
              TextButton(
                onPressed: _busy
                    ? null
                    : () async {
                        await ref.read(walletActionsProvider).switchWallet();
                        if (context.mounted) context.go('/wallets');
                      },
                child: const Text('Switch wallet'),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
