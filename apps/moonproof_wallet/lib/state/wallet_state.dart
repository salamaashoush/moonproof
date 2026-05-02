import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:moonproof_sdk/moonproof_sdk.dart';

/// Built-in Midnight network presets, sourced from the SDK (single
/// source of truth: `crates/wallet/src/session/presets.rs`). Compile
/// time — never empty.
final builtinNetworkPresets = listNetworkPresets();

/// User-saved custom network entries persisted at
/// `<keystoreDir>/custom-networks.json`. Reactive — invalidate to
/// refresh after [`CustomNetworksNotifier.add`] /
/// [`CustomNetworksNotifier.remove`].
final customNetworksProvider =
    AsyncNotifierProvider<CustomNetworksNotifier, List<NetworkInfo>>(
  CustomNetworksNotifier.new,
);

class CustomNetworksNotifier extends AsyncNotifier<List<NetworkInfo>> {
  @override
  Future<List<NetworkInfo>> build() async {
    return listCustomNetworks();
  }

  Future<void> save(NetworkInfo entry) async {
    await saveCustomNetwork(entry: entry);
    state = const AsyncLoading();
    state = await AsyncValue.guard(() => listCustomNetworks());
  }

  Future<void> remove(String name) async {
    await deleteCustomNetwork(name: name);
    state = const AsyncLoading();
    state = await AsyncValue.guard(() => listCustomNetworks());
  }
}

/// Combined list — built-in presets first, then user-saved custom
/// entries. UIs render this directly.
final allNetworksProvider = Provider<List<NetworkInfo>>((ref) {
  final custom = ref.watch(customNetworksProvider).valueOrNull ?? const [];
  return [...builtinNetworkPresets, ...custom];
});

/// Default network the wallet opens against — `localdev`. The first
/// preset is always local-dev by convention; the user can switch in
/// Settings.
NetworkInfo defaultLocalDevNetwork() {
  return builtinNetworkPresets.firstWhere(
    (p) => p.name == 'localdev',
    orElse: () => builtinNetworkPresets.first,
  );
}

/// All keystores present in the platform-default keystore directory.
/// Reactive to mutations performed through `walletActionsProvider`.
final walletListProvider = AsyncNotifierProvider<WalletListNotifier, List<KeystoreSummary>>(
  WalletListNotifier.new,
);

class WalletListNotifier extends AsyncNotifier<List<KeystoreSummary>> {
  @override
  Future<List<KeystoreSummary>> build() async {
    return keystoreList();
  }

  Future<void> refresh() async {
    state = const AsyncLoading();
    state = await AsyncValue.guard(() => keystoreList());
  }

  Future<KeystoreSummary> create({
    required String name,
    required String password,
    required String mnemonic,
    required String network,
  }) async {
    final summary = await keystoreCreate(
      name: name,
      password: password,
      mnemonic: mnemonic,
      network: network,
    );
    await refresh();
    return summary;
  }

  Future<void> delete(String name) async {
    await keystoreDelete(name: name);
    await refresh();
  }
}

/// The currently-unlocked wallet session. `null` when locked. Held as
/// a plain `StateProvider<Session?>` because frb's opaque handle is
/// reference-counted on the Rust side — assigning `null` here drops
/// the last Dart-side reference and the Rust session releases.
final activeSessionProvider = StateProvider<Session?>((ref) => null);

/// Name of the keystore the active session was unlocked from. `null`
/// when locked. Set in [`WalletActions.unlock`], cleared in
/// [`WalletActions.lock`].
final activeWalletNameProvider = StateProvider<String?>((ref) => null);

/// Whether the active session has an open node WebSocket. `false`
/// when locked or after a network failure. Re-checked after
/// connect / disconnect / errors.
final sessionOnlineProvider = StateProvider<bool>((ref) => false);

/// User-selected network — drives the next [`session_connect`] call.
/// Defaults to local-dev for fresh installs.
final selectedNetworkProvider = StateProvider<NetworkInfo>((ref) {
  return defaultLocalDevNetwork();
});

/// Cached snapshot of the active session's addresses. Lazy — fetched
/// the first time a screen reads it after unlock.
final activeAddressesProvider = FutureProvider<WalletAddresses?>((ref) async {
  final session = ref.watch(activeSessionProvider);
  if (session == null) return null;
  return sessionAddresses(session: session);
});

/// Live balances for the active session. Kicks off a sync the first
/// time a screen reads it; subsequent reads return cached values
/// until `walletSyncProvider.refresh()` runs.
final walletBalancesProvider = AsyncNotifierProvider<WalletBalancesNotifier, WalletBalances?>(
  WalletBalancesNotifier.new,
);

class WalletBalancesNotifier extends AsyncNotifier<WalletBalances?> {
  @override
  Future<WalletBalances?> build() async {
    final session = ref.watch(activeSessionProvider);
    if (session == null) return null;
    return sessionCachedBalances(session: session);
  }

  /// Force a sync and update state with the fresh balances.
  Future<void> sync() async {
    final session = ref.read(activeSessionProvider);
    if (session == null) return;
    state = const AsyncLoading();
    state = await AsyncValue.guard(() => sessionSyncNow(session: session));
  }
}

/// Action surface for unlock / lock / send. Kept separate from the
/// list/notifiers so screens import a single `walletActionsProvider`
/// to mutate session state.
final walletActionsProvider = Provider<WalletActions>(WalletActions.new);

class WalletActions {
  WalletActions(this._ref);

  final Ref _ref;

  /// Unlock a keystore — does NOT open the node WebSocket. UI lands
  /// on Home immediately; user explicitly triggers `connect` when
  /// they want sync / send.
  Future<void> unlock({
    required String name,
    required String password,
    NetworkInfo? network,
  }) async {
    final NetworkInfo net = network ?? _ref.read(selectedNetworkProvider);
    final session = await openSessionWithKeystore(
      keystoreName: name,
      password: password,
      network: net,
    );
    _ref.read(activeSessionProvider.notifier).state = session;
    _ref.read(activeWalletNameProvider.notifier).state = name;
    _ref.read(sessionOnlineProvider.notifier).state = false;
    _ref.read(selectedNetworkProvider.notifier).state = net;
  }

  /// Open the node WebSocket against `network` (or the currently
  /// selected one). Re-syncs on success. Failures are surfaced to
  /// the caller.
  Future<void> connect({NetworkInfo? network}) async {
    final session = _ref.read(activeSessionProvider);
    if (session == null) {
      throw StateError('no active session — unlock a wallet first');
    }
    final NetworkInfo net = network ?? _ref.read(selectedNetworkProvider);
    await sessionConnect(session: session, network: net);
    _ref.read(sessionOnlineProvider.notifier).state = true;
    _ref.read(selectedNetworkProvider.notifier).state = net;
    unawaited(_ref.read(walletBalancesProvider.notifier).sync());
  }

  Future<void> disconnect() async {
    final session = _ref.read(activeSessionProvider);
    if (session == null) return;
    await sessionDisconnect(session: session);
    _ref.read(sessionOnlineProvider.notifier).state = false;
  }

  Future<void> lock() async {
    final session = _ref.read(activeSessionProvider);
    if (session == null) return;
    _ref.read(activeSessionProvider.notifier).state = null;
    _ref.read(activeWalletNameProvider.notifier).state = null;
    _ref.read(sessionOnlineProvider.notifier).state = false;
    await sessionClose(session: session);
  }

  Future<TransferOutcome> send({
    required String toBech32,
    required String amountAtomic,
    String waitMode = 'in-block',
  }) async {
    final session = _ref.read(activeSessionProvider);
    if (session == null) {
      throw StateError('no active session — unlock a wallet first');
    }
    final outcome = await sessionSendNative(
      session: session,
      toBech32: toBech32,
      amountAtomic: amountAtomic,
      wait: waitMode,
    );
    // Refresh balances post-send.
    unawaited(_ref.read(walletBalancesProvider.notifier).sync());
    return outcome;
  }
}

/// Convenience: format an atomic-unit string into a NIGHT-readable
/// decimal. NIGHT has 6 decimal places per the Midnight design.
String formatNightAmount(String atomic) {
  if (atomic.isEmpty) return '0';
  final big = BigInt.tryParse(atomic) ?? BigInt.zero;
  if (big == BigInt.zero) return '0';
  const scale = 6;
  final divisor = BigInt.from(10).pow(scale);
  final whole = big ~/ divisor;
  final frac = big % divisor;
  if (frac == BigInt.zero) return whole.toString();
  final fracStr = frac.toString().padLeft(scale, '0').replaceFirst(RegExp(r'0+$'), '');
  return fracStr.isEmpty ? whole.toString() : '$whole.$fracStr';
}

/// Convert a user-entered NIGHT amount (e.g. `"1.5"`) to an
/// atomic-unit string for the SDK. Throws on malformed input.
String parseNightAmount(String input) {
  final s = input.trim();
  if (s.isEmpty) throw FormatException('amount required');
  final parts = s.split('.');
  if (parts.length > 2) throw FormatException('invalid number');
  const scale = 6;
  final whole = parts[0].isEmpty ? '0' : parts[0];
  String frac = parts.length == 2 ? parts[1] : '';
  if (frac.length > scale) {
    throw FormatException('NIGHT amount has at most $scale decimal places');
  }
  frac = frac.padRight(scale, '0');
  final atomicStr = '$whole$frac'.replaceFirst(RegExp(r'^0+(?=\d)'), '');
  return atomicStr.isEmpty ? '0' : atomicStr;
}

@visibleForTesting
void unawaited(Future<void> f) {
  f.catchError((_) {});
}
