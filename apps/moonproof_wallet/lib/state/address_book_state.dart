import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

import 'wallet_state.dart';

/// Full address book on disk. UI usually wants the
/// network-scoped slice — see [scopedAddressBookProvider].
final addressBookProvider =
    AsyncNotifierProvider<AddressBookNotifier, List<AddressBookEntry>>(
  AddressBookNotifier.new,
);

class AddressBookNotifier extends AsyncNotifier<List<AddressBookEntry>> {
  @override
  Future<List<AddressBookEntry>> build() async {
    return listAddressBook();
  }

  Future<void> save(AddressBookEntry entry) async {
    await saveAddressBookEntry(entry: entry);
    state = const AsyncLoading();
    state = await AsyncValue.guard(listAddressBook);
  }

  Future<void> remove({required String bech32, required String networkId}) async {
    await deleteAddressBookEntry(bech32: bech32, networkId: networkId);
    state = const AsyncLoading();
    state = await AsyncValue.guard(listAddressBook);
  }
}

/// Contacts saved under the active network. Send + Activity render
/// from this slice — testnet contacts don't surface on mainnet.
final scopedAddressBookProvider = Provider<List<AddressBookEntry>>((ref) {
  final net = ref.watch(selectedNetworkProvider);
  final all = ref.watch(addressBookProvider).value ??
      const <AddressBookEntry>[];
  return all.where((e) => e.networkId == net.networkId).toList()
    ..sort((a, b) => a.name.toLowerCase().compareTo(b.name.toLowerCase()));
});

/// Resolve `bech32` against `entries` and return the contact name
/// when it's saved. Cheap; entries are pre-sorted by the provider.
String? lookupContactName(
  Iterable<AddressBookEntry> entries,
  String bech32,
) {
  for (final e in entries) {
    if (e.bech32 == bech32) return e.name;
  }
  return null;
}
