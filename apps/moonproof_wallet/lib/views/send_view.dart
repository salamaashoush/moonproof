import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

import '../state/error_messages.dart';
import '../state/wallet_state.dart';

class SendView extends ConsumerStatefulWidget {
  const SendView({super.key});

  @override
  ConsumerState<SendView> createState() => _SendViewState();
}

class _SendViewState extends ConsumerState<SendView> {
  final _to = TextEditingController();
  final _amount = TextEditingController();
  bool _busy = false;
  String? _error;
  String? _success;

  @override
  void dispose() {
    _to.dispose();
    _amount.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    setState(() {
      _busy = true;
      _error = null;
      _success = null;
    });
    try {
      final atomic = parseNightAmount(_amount.text);
      final outcome = await ref.read(walletActionsProvider).send(
            toBech32: _to.text.trim(),
            amountAtomic: atomic,
            waitMode: 'in-block',
          );
      if (mounted) {
        setState(() {
          _success = 'Submitted ${outcome.txHash}';
        });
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
    final balances = ref.watch(walletBalancesProvider);
    return Scaffold(
      appBar: AppBar(
        title: const Text('Send NIGHT'),
        leading: BackButton(onPressed: () => context.go('/home')),
      ),
      body: SafeArea(
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              balances.when(
                loading: () => const SizedBox.shrink(),
                error: (_, _) => const SizedBox.shrink(),
                data: (b) {
                  if (b == null) return const SizedBox.shrink();
                  return Padding(
                    padding: const EdgeInsets.only(bottom: 16),
                    child: Text(
                      'Available: ${formatNightAmount(b.nightAvailableAtomic)} NIGHT',
                      style: TextStyle(color: theme.colorScheme.outline),
                    ),
                  );
                },
              ),
              TextField(
                controller: _to,
                decoration: const InputDecoration(
                  labelText: 'Recipient address',
                  helperText: 'bech32m unshielded address (mn_addr_…)',
                ),
                autofocus: true,
              ),
              const SizedBox(height: 12),
              TextField(
                controller: _amount,
                decoration: const InputDecoration(
                  labelText: 'Amount',
                  suffixText: 'NIGHT',
                ),
                keyboardType: const TextInputType.numberWithOptions(decimal: true),
              ),
              if (_error != null) ...[
                const SizedBox(height: 16),
                Text(_error!, style: TextStyle(color: theme.colorScheme.error)),
              ],
              if (_success != null) ...[
                const SizedBox(height: 16),
                Container(
                  padding: const EdgeInsets.all(12),
                  decoration: BoxDecoration(
                    color: theme.colorScheme.primaryContainer,
                    borderRadius: BorderRadius.circular(12),
                  ),
                  child: Text(
                    _success!,
                    style: TextStyle(color: theme.colorScheme.onPrimaryContainer),
                  ),
                ),
              ],
              const Spacer(),
              FilledButton(
                onPressed: _busy ? null : _submit,
                child: _busy
                    ? const SizedBox(width: 20, height: 20, child: CircularProgressIndicator(strokeWidth: 2))
                    : const Text('Send'),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
