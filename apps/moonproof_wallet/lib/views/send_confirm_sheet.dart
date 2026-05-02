import 'package:flutter/material.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

import '../state/wallet_state.dart';

/// Bottom sheet shown before submitting a Send. Resolves with `true`
/// when the user confirms, `false` (or null) on cancel.
///
/// Fee preview: NIGHT-side fees are paid out of DUST on Midnight, so
/// `availableAfter` is the literal `available - amount` for NIGHT.
/// DUST fee is computed at submit time inside the recipe builder —
/// surfaced in the sheet as a one-line note rather than a fake
/// estimate.
Future<bool> showSendConfirmSheet(
  BuildContext context, {
  required String recipientBech32,
  required String? contactName,
  required String amountAtomic,
  required WalletBalances? balances,
}) async {
  final result = await showModalBottomSheet<bool>(
    context: context,
    showDragHandle: true,
    isScrollControlled: true,
    builder: (ctx) => _SendConfirmSheet(
      recipientBech32: recipientBech32,
      contactName: contactName,
      amountAtomic: amountAtomic,
      balances: balances,
    ),
  );
  return result ?? false;
}

class _SendConfirmSheet extends StatelessWidget {
  const _SendConfirmSheet({
    required this.recipientBech32,
    required this.contactName,
    required this.amountAtomic,
    required this.balances,
  });

  final String recipientBech32;
  final String? contactName;
  final String amountAtomic;
  final WalletBalances? balances;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final amount = BigInt.tryParse(amountAtomic) ?? BigInt.zero;
    final avail = BigInt.tryParse(balances?.nightAvailableAtomic ?? '0') ??
        BigInt.zero;
    final after = avail - amount;
    final hasEnough = after >= BigInt.zero;

    return SafeArea(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(20, 8, 20, 24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 12),
              child: Text('Confirm send', style: theme.textTheme.titleLarge),
            ),
            _Row(
              label: 'Amount',
              child: Text(
                '${formatNightAmount(amountAtomic)} NIGHT',
                style: theme.textTheme.titleMedium
                    ?.copyWith(fontWeight: FontWeight.w600),
              ),
            ),
            const Divider(),
            _Row(
              label: 'To',
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  if (contactName != null)
                    Text(
                      contactName!,
                      style:
                          const TextStyle(fontWeight: FontWeight.w500),
                    ),
                  SelectableText(
                    recipientBech32,
                    style: const TextStyle(
                      fontFamily: 'monospace',
                      fontSize: 12,
                    ),
                  ),
                ],
              ),
            ),
            const Divider(),
            _Row(
              label: 'Available',
              child: Text(
                '${formatNightAmount(avail.toString())} NIGHT',
                style: TextStyle(color: theme.colorScheme.outline),
              ),
            ),
            _Row(
              label: 'After send',
              child: Text(
                hasEnough
                    ? '${formatNightAmount(after.toString())} NIGHT'
                    : 'insufficient balance',
                style: TextStyle(
                  color: hasEnough
                      ? theme.colorScheme.onSurface
                      : theme.colorScheme.error,
                ),
              ),
            ),
            const SizedBox(height: 8),
            Container(
              padding: const EdgeInsets.all(12),
              decoration: BoxDecoration(
                color: theme.colorScheme.surfaceContainerHighest,
                borderRadius: BorderRadius.circular(8),
              ),
              child: Row(
                children: [
                  Icon(
                    Icons.info_outline,
                    size: 18,
                    color: theme.colorScheme.outline,
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text(
                      'Network fees are paid from your DUST balance and '
                      'computed when the transaction is built.',
                      style: TextStyle(
                        color: theme.colorScheme.outline,
                        fontSize: 12,
                      ),
                    ),
                  ),
                ],
              ),
            ),
            const SizedBox(height: 20),
            Row(
              children: [
                Expanded(
                  child: OutlinedButton(
                    onPressed: () => Navigator.of(context).pop(false),
                    child: const Text('Cancel'),
                  ),
                ),
                const SizedBox(width: 12),
                Expanded(
                  child: FilledButton(
                    onPressed: hasEnough
                        ? () => Navigator.of(context).pop(true)
                        : null,
                    child: const Text('Confirm'),
                  ),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _Row extends StatelessWidget {
  const _Row({required this.label, required this.child});
  final String label;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 8),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          SizedBox(
            width: 96,
            child: Text(label, style: TextStyle(color: theme.colorScheme.outline)),
          ),
          Expanded(child: child),
        ],
      ),
    );
  }
}
