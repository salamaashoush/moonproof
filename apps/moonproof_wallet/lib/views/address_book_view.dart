import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

import '../state/address_book_state.dart';
import '../state/wallet_state.dart';

class AddressBookView extends ConsumerWidget {
  const AddressBookView({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = Theme.of(context);
    final entries = ref.watch(scopedAddressBookProvider);
    final network = ref.watch(selectedNetworkProvider);

    return Scaffold(
      appBar: AppBar(
        title: const Text('Address book'),
        automaticallyImplyLeading: false,
      ),
      floatingActionButton: FloatingActionButton.extended(
        onPressed: () => _showEditor(context, ref, networkId: network.networkId),
        icon: const Icon(Icons.person_add_alt),
        label: const Text('Add contact'),
      ),
      body: SafeArea(
        child: entries.isEmpty
            ? _empty(theme, network.name)
            : ListView.separated(
                padding: const EdgeInsets.fromLTRB(16, 16, 16, 80),
                itemCount: entries.length,
                separatorBuilder: (_, _) => const Divider(height: 1),
                itemBuilder: (_, i) {
                  final e = entries[i];
                  return ListTile(
                    leading: CircleAvatar(
                      backgroundColor: theme.colorScheme.primaryContainer,
                      child: Text(
                        e.name.isEmpty
                            ? '?'
                            : e.name[0].toUpperCase(),
                        style: TextStyle(
                          color: theme.colorScheme.onPrimaryContainer,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ),
                    title: Text(e.name),
                    subtitle: Text(
                      [
                        if (e.note != null && e.note!.isNotEmpty) e.note!,
                        _shortAddr(e.bech32),
                      ].join(' · '),
                      style: const TextStyle(
                        fontFamily: 'monospace',
                        fontSize: 12,
                      ),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                    trailing: PopupMenuButton<String>(
                      onSelected: (action) {
                        switch (action) {
                          case 'copy':
                            Clipboard.setData(
                              ClipboardData(text: e.bech32),
                            );
                            ScaffoldMessenger.of(context).showSnackBar(
                              const SnackBar(content: Text('Address copied')),
                            );
                            break;
                          case 'edit':
                            _showEditor(
                              context,
                              ref,
                              existing: e,
                              networkId: e.networkId,
                            );
                            break;
                          case 'delete':
                            _confirmDelete(context, ref, e);
                            break;
                        }
                      },
                      itemBuilder: (_) => const [
                        PopupMenuItem(value: 'copy', child: Text('Copy address')),
                        PopupMenuItem(value: 'edit', child: Text('Edit')),
                        PopupMenuItem(value: 'delete', child: Text('Delete')),
                      ],
                    ),
                    onTap: () => _showEditor(
                      context,
                      ref,
                      existing: e,
                      networkId: e.networkId,
                    ),
                  );
                },
              ),
      ),
    );
  }

  Widget _empty(ThemeData theme, String networkName) {
    return Center(
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 32),
        child: Column(
          mainAxisAlignment: MainAxisAlignment.center,
          children: [
            Icon(
              Icons.contacts_outlined,
              size: 48,
              color: theme.colorScheme.outline,
            ),
            const SizedBox(height: 12),
            Text(
              'No contacts on $networkName yet.',
              style: TextStyle(color: theme.colorScheme.outline),
            ),
            const SizedBox(height: 4),
            Text(
              'Tap "Add contact" to save a bech32 address with a name.',
              textAlign: TextAlign.center,
              style: TextStyle(color: theme.colorScheme.outline),
            ),
          ],
        ),
      ),
    );
  }

  Future<void> _confirmDelete(
    BuildContext context,
    WidgetRef ref,
    AddressBookEntry e,
  ) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Delete contact?'),
        content: Text('"${e.name}" will be removed from your address book.'),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: const Text('Cancel'),
          ),
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(true),
            style: TextButton.styleFrom(
              foregroundColor: Theme.of(ctx).colorScheme.error,
            ),
            child: const Text('Delete'),
          ),
        ],
      ),
    );
    if (ok == true) {
      await ref
          .read(addressBookProvider.notifier)
          .remove(bech32: e.bech32, networkId: e.networkId);
    }
  }
}

/// Open the add/edit modal. Pass `existing` to edit; omit to add.
Future<AddressBookEntry?> showAddressBookEditor(
  BuildContext context,
  WidgetRef ref, {
  AddressBookEntry? existing,
  required String networkId,
  String? prefilledBech32,
}) {
  return showModalBottomSheet<AddressBookEntry>(
    context: context,
    isScrollControlled: true,
    showDragHandle: true,
    builder: (_) => _AddressBookEditor(
      existing: existing,
      networkId: networkId,
      prefilledBech32: prefilledBech32,
    ),
  );
}

Future<void> _showEditor(
  BuildContext context,
  WidgetRef ref, {
  AddressBookEntry? existing,
  required String networkId,
}) async {
  await showAddressBookEditor(
    context,
    ref,
    existing: existing,
    networkId: networkId,
  );
}

class _AddressBookEditor extends ConsumerStatefulWidget {
  const _AddressBookEditor({
    this.existing,
    required this.networkId,
    this.prefilledBech32,
  });

  final AddressBookEntry? existing;
  final String networkId;
  final String? prefilledBech32;

  @override
  ConsumerState<_AddressBookEditor> createState() => _AddressBookEditorState();
}

class _AddressBookEditorState extends ConsumerState<_AddressBookEditor> {
  late final TextEditingController _name;
  late final TextEditingController _bech32;
  late final TextEditingController _note;
  bool _busy = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    _name = TextEditingController(text: widget.existing?.name ?? '');
    _bech32 = TextEditingController(
      text: widget.existing?.bech32 ?? widget.prefilledBech32 ?? '',
    );
    _note = TextEditingController(text: widget.existing?.note ?? '');
  }

  @override
  void dispose() {
    _name.dispose();
    _bech32.dispose();
    _note.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final entry = AddressBookEntry(
        name: _name.text.trim(),
        bech32: _bech32.text.trim(),
        networkId: widget.networkId,
        note: _note.text.trim().isEmpty ? null : _note.text.trim(),
      );
      await ref.read(addressBookProvider.notifier).save(entry);
      if (mounted) Navigator.of(context).pop(entry);
    } on Object catch (e) {
      setState(() => _error = '$e');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final isEdit = widget.existing != null;
    return Padding(
      padding: EdgeInsets.fromLTRB(
        20,
        0,
        20,
        24 + MediaQuery.of(context).viewInsets.bottom,
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: const EdgeInsets.symmetric(vertical: 12),
            child: Text(
              isEdit ? 'Edit contact' : 'Add contact',
              style: theme.textTheme.titleLarge,
            ),
          ),
          TextField(
            controller: _name,
            decoration: const InputDecoration(labelText: 'Name'),
            autofocus: true,
            textCapitalization: TextCapitalization.words,
          ),
          const SizedBox(height: 12),
          TextField(
            controller: _bech32,
            decoration: const InputDecoration(
              labelText: 'Address',
              hintText: 'mn_addr_…',
            ),
            style: const TextStyle(fontFamily: 'monospace', fontSize: 12),
            maxLines: 2,
            minLines: 1,
            readOnly: isEdit, // edit form keeps address fixed; user must delete + re-add to change
          ),
          const SizedBox(height: 12),
          TextField(
            controller: _note,
            decoration: const InputDecoration(
              labelText: 'Note (optional)',
            ),
            textCapitalization: TextCapitalization.sentences,
          ),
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
                : Text(isEdit ? 'Save changes' : 'Save contact'),
          ),
        ],
      ),
    );
  }
}

String _shortAddr(String a) {
  if (a.length <= 22) return a;
  return '${a.substring(0, 12)}…${a.substring(a.length - 8)}';
}
