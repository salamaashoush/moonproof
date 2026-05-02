import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

import '../state/address_book_state.dart';
import '../state/error_messages.dart';
import '../state/wallet_state.dart';
import '../widgets/responsive.dart';
import 'proving_prep_modal.dart';
import 'qr_scan_view.dart';
import 'send_confirm_sheet.dart';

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

  Future<void> _pickContact() async {
    final entries = ref.read(scopedAddressBookProvider);
    if (entries.isEmpty) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Address book is empty on this network')),
      );
      return;
    }
    final picked = await showModalBottomSheet<AddressBookEntry>(
      context: context,
      showDragHandle: true,
      builder: (ctx) {
        return SafeArea(
          child: ListView.separated(
            shrinkWrap: true,
            padding: const EdgeInsets.fromLTRB(0, 8, 0, 16),
            itemCount: entries.length,
            separatorBuilder: (_, _) => const Divider(height: 1),
            itemBuilder: (_, i) {
              final e = entries[i];
              return ListTile(
                leading: const CircleAvatar(child: Icon(Icons.person)),
                title: Text(e.name),
                subtitle: Text(
                  e.bech32,
                  style: const TextStyle(fontFamily: 'monospace', fontSize: 12),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
                onTap: () => Navigator.of(ctx).pop(e),
              );
            },
          ),
        );
      },
    );
    if (picked != null && mounted) {
      setState(() => _to.text = picked.bech32);
    }
  }

  Future<void> _scanQr() async {
    final net = ref.read(selectedNetworkProvider);
    final prefix = 'mn_addr_${net.networkId}';
    final scanned = await Navigator.of(context).push<String>(
      MaterialPageRoute(
        builder: (_) => QrScanView(expectedPrefix: prefix),
        fullscreenDialog: true,
      ),
    );
    if (scanned != null && mounted) {
      setState(() => _to.text = scanned);
    }
  }

  Future<void> _submit() async {
    setState(() {
      _busy = true;
      _error = null;
      _success = null;
    });
    try {
      final atomic = parseNightAmount(_amount.text);
      final to = _to.text.trim();
      if (to.isEmpty) {
        setState(() {
          _busy = false;
          _error = 'recipient required';
        });
        return;
      }

      // Confirmation sheet — recap amount + recipient + balance
      // delta before any work happens. Cancellation here means no
      // proof generation, no submit.
      final contacts = ref.read(scopedAddressBookProvider);
      final contactName = lookupContactName(contacts, to);
      final balances = ref.read(walletBalancesProvider).value;
      if (!mounted) return;
      final confirmed = await showSendConfirmSheet(
        context,
        recipientBech32: to,
        contactName: contactName,
        amountAtomic: atomic,
        balances: balances,
      );
      if (!mounted) return;
      if (!confirmed) {
        setState(() => _busy = false);
        return;
      }

      // First send of this session: pre-warm proving keys with a
      // visible per-key checklist. Subsequent sends skip the modal —
      // resolution is cached on disk so the actual prove path is
      // fast.
      final keysReady = ref.read(provingKeysReadyProvider);
      if (!keysReady && mounted) {
        final result = await showProvingPrepModal(
          context,
          expectedKeys: nativeSendKeyLocations(),
        );
        if (!mounted) return;
        if (result.cancelled) {
          setState(() => _busy = false);
          return;
        }
        if (!result.ready) {
          setState(() {
            _busy = false;
            _error = result.error ?? 'preparing proving keys failed';
          });
          return;
        }
        ref.read(provingKeysReadyProvider.notifier).state = true;
      }

      final outcome = await ref.read(walletActionsProvider).send(
            toBech32: to,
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
        child: ResponsiveBody(
          maxWidth: 560,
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
                decoration: InputDecoration(
                  labelText: 'Recipient address',
                  helperText: 'bech32m unshielded address (mn_addr_…)',
                  suffixIcon: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      if (isMobilePlatform())
                        IconButton(
                          tooltip: 'Scan QR',
                          icon: const Icon(Icons.qr_code_scanner),
                          onPressed: _scanQr,
                        ),
                      IconButton(
                        tooltip: 'Pick from contacts',
                        icon: const Icon(Icons.contacts),
                        onPressed: _pickContact,
                      ),
                    ],
                  ),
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
