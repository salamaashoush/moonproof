import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/legacy.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

import 'ui_prefs_state.dart';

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
  final custom = ref.watch(customNetworksProvider).value ?? const [];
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

/// `true` when the wallet is locked — session has been securely
/// dropped and the seed/keys wiped, but `activeWalletNameProvider`
/// still points at the keystore so the lock screen knows which
/// wallet to re-open.
///
/// Auto-lock and manual "Lock now" both flip this. The lock screen
/// re-opens the session via [`openSessionWithKeystore`] after a
/// password (or biometric-stored password) is verified.
///
/// Sign-out is the heavier path: drops the session AND clears the
/// active wallet name, sending the user back to the wallets list.
final lockedProvider = StateProvider<bool>((ref) => false);

/// User-selected network — drives the next [`session_connect`] call.
/// Defaults to local-dev for fresh installs.
final selectedNetworkProvider = StateProvider<NetworkInfo>((ref) {
  return defaultLocalDevNetwork();
});

/// `true` once the proving keys have been pre-warmed at least once
/// for the active session. Lets the SendView skip the
/// `prepare_native_send_proving` modal on subsequent sends — the
/// keys live in the on-disk cache, so re-running the resolver is
/// fast but unnecessary.
final provingKeysReadyProvider = StateProvider.autoDispose<bool>((ref) {
  // Resets when the session changes (autoDispose) — fresh unlock,
  // fresh prep cycle.
  ref.watch(activeSessionProvider);
  return false;
});

/// Cached snapshot of the active session's addresses. Lazy — fetched
/// the first time a screen reads it after unlock.
final activeAddressesProvider = FutureProvider<WalletAddresses?>((ref) async {
  final session = ref.watch(activeSessionProvider);
  if (session == null) return null;
  return sessionAddresses(session: session);
});

/// Reactive sync stream for the active session. Drives both
/// [walletBalancesProvider] and [walletSyncStatusProvider] —
/// `Stream<SyncEvent>` from the SDK pushes balance + status + progress
/// frames as the indexer ticks; the providers split the stream by
/// `event.kind` so widgets watch only what they need.
///
/// `autoDispose` so the long-lived Rust task closes when no widget
/// is listening (the next `sink.add` returns Err and the loop
/// exits). When a wallet locks, the stream provider rebuilds
/// against `null` and yields the empty stream, which the Rust task
/// notices via the dropped Dart subscription.
final _syncEventsStreamProvider =
    StreamProvider.autoDispose<SyncEvent>((ref) {
  final session = ref.watch(activeSessionProvider);
  if (session == null) {
    return const Stream<SyncEvent>.empty();
  }
  return sessionSubscribeSyncEvents(session: session);
});

/// Latest balances from the reactive sync stream. `null` while the
/// session is locked or before the first balance frame lands.
final walletBalancesProvider = NotifierProvider<WalletBalancesNotifier, AsyncValue<WalletBalances?>>(
  WalletBalancesNotifier.new,
);

class WalletBalancesNotifier extends Notifier<AsyncValue<WalletBalances?>> {
  /// Last balance we surfaced. Held as a Notifier field so non-balance
  /// frames (status / progress) don't blank the UI — Riverpod
  /// disallows reading `state` from inside `build()`, so we keep the
  /// prior value here instead.
  WalletBalances? _last;

  @override
  AsyncValue<WalletBalances?> build() {
    final session = ref.watch(activeSessionProvider);
    if (session == null) {
      _last = null;
      return const AsyncData(null);
    }
    final ev = ref.watch(_syncEventsStreamProvider);
    if (ev is AsyncError) {
      return AsyncError(
        (ev as AsyncError).error,
        (ev as AsyncError).stackTrace,
      );
    }
    final value = ev.value;
    if (value == null) {
      return _last == null ? const AsyncLoading() : AsyncData(_last);
    }
    if (value.kind == 'balances') {
      _last = WalletBalances(
        nightAvailableAtomic: value.nightAtomic ?? '0',
        dustAvailableAtomic: value.dustAtomic ?? '0',
        nightRegistered: value.nightRegistered ?? false,
      );
      return AsyncData(_last);
    }
    // `failed` frame with no prior balance: don't leave UI stuck on
    // an infinite spinner. Render dashes instead — the dedicated
    // sync-error banner already shows the cause.
    if (value.kind == 'failed' && _last == null) {
      return const AsyncData(null);
    }
    // Non-balance frame — keep prior cache.
    return _last == null ? const AsyncLoading() : AsyncData(_last);
  }

  /// Cosmetic refresh trigger — the underlying stream polls on its
  /// own cadence, but this lets the user force a rebuild of the
  /// stream provider (which kicks the Rust loop awake).
  void refresh() {
    ref.invalidate(_syncEventsStreamProvider);
  }

  /// Drop the cached balance so the UI shows a loading state instead of
  /// a stale value. Used on network switch — the previous chain's
  /// balance must never linger while the new chain syncs.
  void reset() {
    _last = null;
    state = const AsyncValue.loading();
  }
}

/// High-level sync status: `'online'` | `'offline'` | `'reconnecting'`.
/// Derived from the latest `SyncEvent` with `kind == 'status'` plus
/// a fallback to `'offline'` while the session is locked.
final walletSyncStatusProvider = Provider<String>((ref) {
  final session = ref.watch(activeSessionProvider);
  if (session == null) return 'offline';
  final ev = ref.watch(_syncEventsStreamProvider);
  final value = ev.value;
  if (value == null) return 'connecting';
  if (value.kind == 'status') return value.status ?? 'offline';
  // Implicit online: a balances/progress frame just landed.
  return 'online';
});

/// Latest sync progress frame. `null` until the first `progress`
/// event lands.
final walletSyncProgressProvider = Provider<SyncEvent?>((ref) {
  final session = ref.watch(activeSessionProvider);
  if (session == null) return null;
  final ev = ref.watch(_syncEventsStreamProvider);
  final value = ev.value;
  if (value == null) return null;
  if (value.kind == 'progress') return value;
  return null;
});

/// Last sync failure surfaced by the reactive sync stream. Cleared
/// on the next successful balances/progress frame. Watched by Home
/// to show a dismissible error banner.
final walletSyncErrorProvider =
    NotifierProvider<WalletSyncErrorNotifier, String?>(
  WalletSyncErrorNotifier.new,
);

class WalletSyncErrorNotifier extends Notifier<String?> {
  String? _last;

  @override
  String? build() {
    final session = ref.watch(activeSessionProvider);
    if (session == null) {
      _last = null;
      return null;
    }
    final ev = ref.watch(_syncEventsStreamProvider);
    if (ev is AsyncError) {
      _last = (ev as AsyncError).error.toString();
      return _last;
    }
    final value = ev.value;
    if (value == null) return _last;
    if (value.kind == 'failed') {
      _last = value.error ?? 'sync failed';
      return _last;
    }
    if (value.kind == 'balances' || value.kind == 'progress') {
      _last = null;
      return null;
    }
    return _last;
  }

  /// Dismiss the current banner. Stays cleared until the next failed
  /// frame.
  void dismiss() {
    _last = null;
    state = null;
  }
}

/// One-time informational notices pushed by the Rust sync loop
/// (`kind == 'notice'`), e.g. "the on-disk activity database was
/// unreadable and was set aside". Sticky until dismissed — the Rust
/// side emits each notice exactly once, so the provider must hold it
/// until the user has seen it.
final walletNoticeProvider =
    NotifierProvider<WalletNoticeNotifier, String?>(
  WalletNoticeNotifier.new,
);

class WalletNoticeNotifier extends Notifier<String?> {
  String? _last;

  @override
  String? build() {
    final session = ref.watch(activeSessionProvider);
    if (session == null) {
      _last = null;
      return null;
    }
    final ev = ref.watch(_syncEventsStreamProvider);
    final value = ev.value;
    if (value == null) return _last;
    if (value.kind == 'notice') {
      _last = value.error;
      return _last;
    }
    return _last;
  }

  /// Dismiss the notice. It does not come back — the Rust side only
  /// emits it once per occurrence.
  void dismiss() {
    _last = null;
    state = null;
  }
}

/// Auto-resubscribes the sync stream when it terminates with an error.
/// The Rust sync loop already retries internally (1s→60s backoff,
/// emitting `reconnecting` frames), so the Dart stream rarely ends —
/// but if it does (FRB stream break, task abort), this re-subscribes
/// after a bounded exponential backoff instead of stranding the wallet
/// until a manual resync. The retry budget resets on the next healthy
/// frame. Watched by Home to keep it alive while the wallet is open.
final syncAutoRetryProvider =
    NotifierProvider<SyncAutoRetryNotifier, int>(SyncAutoRetryNotifier.new);

class SyncAutoRetryNotifier extends Notifier<int> {
  Timer? _timer;
  int _attempts = 0;
  static const _maxAttempts = 5;

  @override
  int build() {
    ref.onDispose(_cancel);
    final session = ref.watch(activeSessionProvider);
    if (session == null) {
      _reset();
      return _attempts;
    }
    final ev = ref.watch(_syncEventsStreamProvider);
    if (ev is AsyncError) {
      _scheduleRetry();
    } else if (ev.value != null) {
      // A healthy frame landed — clear the retry budget.
      _reset();
    }
    return _attempts;
  }

  void _scheduleRetry() {
    if (_timer != null || _attempts >= _maxAttempts) return;
    _attempts++;
    final secs = (1 << (_attempts - 1)).clamp(1, 30);
    _timer = Timer(Duration(seconds: secs), () {
      _timer = null;
      ref.invalidate(_syncEventsStreamProvider);
    });
  }

  void _reset() {
    _attempts = 0;
    _cancel();
  }

  void _cancel() {
    _timer?.cancel();
    _timer = null;
  }
}

/// Action surface for unlock / lock / send. Kept separate from the
/// list/notifiers so screens import a single `walletActionsProvider`
/// to mutate session state.
final walletActionsProvider = Provider<WalletActions>(WalletActions.new);

class WalletActions {
  WalletActions(this._ref);

  final Ref _ref;

  /// Unlock a keystore + open the node WebSocket. Connect runs in
  /// the background — UI lands on Home immediately, sync status
  /// pill flips to "online" once the WS is up. A connect failure
  /// flips `sessionOnlineProvider` to `false`; the user can retry
  /// from the network picker.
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
    // Persist active wallet name so process restart (Android OOM
    // kill while idle, app swap) routes back to /lock instead of
    // dropping the user on /wallets. Also persist the network so
    // the resumed session opens against the same chain.
    unawaited(
      _ref.read(uiPrefsProvider.notifier).setActiveWalletName(name).catchError((_) {}),
    );
    unawaited(
      _ref
          .read(uiPrefsProvider.notifier)
          .setSelectedNetworkName(net.name)
          .catchError((_) {}),
    );
    // Fire-and-forget connect — failures surface via the sync
    // stream's "reconnecting" status + dev console logs.
    unawaited(_autoConnect(session, net));
  }

  Future<void> _autoConnect(Session session, NetworkInfo net) async {
    try {
      await sessionConnect(session: session, network: net);
      _ref.read(sessionOnlineProvider.notifier).state = true;
      // Mount the live session into the dApp loopback bridge so
      // browser companion / native dApps can talk to this wallet.
      // Best-effort — bridge may not have booted (port in use).
      try {
        await dappBridgeSetSession(session: session);
      } on Object {/* ignore */}
      // Sync stream watches `is_online` and resumes on its own —
      // a manual refresh here would invalidate the stream provider
      // and spawn a *second* sync loop racing the first.
    } on Object {
      _ref.read(sessionOnlineProvider.notifier).state = false;
    }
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
    // The bridge re-derives addresses under the new network's HRP in
    // place (same Session handle), so the address FutureProvider —
    // keyed on the unchanged session object — won't re-run on its own.
    // Invalidate it so the UI shows the new network's bech32 addresses
    // (`mn_addr_<network>1…`) instead of the previous chain's.
    _ref.invalidate(activeAddressesProvider);
    // Drop the previous chain's cached balance so the card shows a
    // loading state, not the old network's numbers, until the new
    // chain emits its first balance frame.
    _ref.read(walletBalancesProvider.notifier).reset();
    // Persist the network the user just switched to so process
    // restart resumes against the same chain.
    unawaited(
      _ref
          .read(uiPrefsProvider.notifier)
          .setSelectedNetworkName(net.name)
          .catchError((_) {}),
    );
    // Reactive sync stream picks up the connect on its next tick —
    // no manual refresh needed.
    _ref.read(walletBalancesProvider.notifier).refresh();
  }

  Future<void> disconnect() async {
    final session = _ref.read(activeSessionProvider);
    if (session == null) return;
    await sessionDisconnect(session: session);
    _ref.read(sessionOnlineProvider.notifier).state = false;
  }

  /// Securely lock the wallet: drop the active session + zero the
  /// in-memory seed/keys, but keep `activeWalletNameProvider` set
  /// so the lock screen knows which keystore to re-open. The user
  /// must re-enter the keystore password (or pass biometric) to
  /// resume.
  ///
  /// This is the path the idle auto-lock timer and the "Lock now"
  /// tile take. Distinct from [`switchWallet`] which also forgets
  /// the active wallet and sends the user back to the wallets list.
  Future<void> lock() async {
    final session = _ref.read(activeSessionProvider);
    if (session == null) {
      // Nothing to drop. Still flip the flag in case the caller
      // wants the lock screen up regardless.
      _ref.read(lockedProvider.notifier).state = true;
      return;
    }
    // Eager-wipe the Rust session FIRST, while the opaque handle is
    // still definitely alive. Dropping the Dart handle (nulling the
    // provider) lets the autoDispose stream providers release their
    // refs, which can dispose the shared frb opaque — so calling
    // sessionClose AFTER that races into a DroppableDisposedException.
    // Guard it regardless: the session's seed is `Zeroizing` and is
    // zeroed on the Rust-side `Drop` even if this explicit call is a
    // no-op, so a disposed handle here is harmless.
    try {
      await sessionClose(session: session);
    } on Object {/* already disposed — seed is zeroized on drop anyway */}
    // Unmount from the dApp bridge — incoming requests from
    // connected dApps now get NoSession's `WALLET_LOCKED` error.
    try {
      await dappBridgeClearSession();
    } on Object {/* ignore */}
    _ref.read(activeSessionProvider.notifier).state = null;
    _ref.read(sessionOnlineProvider.notifier).state = false;
    _ref.read(lockedProvider.notifier).state = true;
  }

  /// Re-open the session against the active wallet using the
  /// password the lock screen verified. Throws on failure; the
  /// caller surfaces it as a friendly error.
  Future<void> resumeFromLock({required String password}) async {
    final name = _ref.read(activeWalletNameProvider);
    if (name == null) {
      throw StateError('no active wallet name to resume — sign in fresh');
    }
    final net = _ref.read(selectedNetworkProvider);
    final session = await openSessionWithKeystore(
      keystoreName: name,
      password: password,
      network: net,
    );
    _ref.read(activeSessionProvider.notifier).state = session;
    _ref.read(sessionOnlineProvider.notifier).state = false;
    _ref.read(lockedProvider.notifier).state = false;
    unawaited(_autoConnect(session, net));
  }

  /// Drop the active session AND forget which wallet was active.
  /// Caller routes to `/wallets` afterwards. Use this when the
  /// user explicitly chooses "Switch wallet" — fully wipes the
  /// in-memory session so a different keystore can be opened.
  Future<void> switchWallet() async {
    final session = _ref.read(activeSessionProvider);
    _ref.read(activeSessionProvider.notifier).state = null;
    _ref.read(activeWalletNameProvider.notifier).state = null;
    _ref.read(sessionOnlineProvider.notifier).state = false;
    _ref.read(lockedProvider.notifier).state = false;
    // Forget the persisted wallet name — next process boot will
    // land on /wallets, not /lock.
    unawaited(
      _ref.read(uiPrefsProvider.notifier).setActiveWalletName(null).catchError((_) {}),
    );
    try {
      await dappBridgeClearSession();
    } on Object {/* ignore */}
    if (session != null) {
      await sessionClose(session: session);
    }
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
    // Reactive sync picks up the post-send balance change; force a
    // stream rebuild so the next tick lands without waiting out the
    // poll interval.
    _ref.read(walletBalancesProvider.notifier).refresh();
    return outcome;
  }

  /// Designate this wallet's NIGHT for dust generation (register) — the
  /// Lace "dust designation" flow. After it lands, DUST starts accruing.
  Future<TransferOutcome> designateDust() async {
    final session = _ref.read(activeSessionProvider);
    if (session == null) {
      throw StateError('no active session — unlock a wallet first');
    }
    final outcome = await sessionRegisterDust(session: session);
    _ref.read(walletBalancesProvider.notifier).refresh();
    return outcome;
  }

  /// Stop dust generation (deregister). Its fee is paid from
  /// already-generated DUST, so the wallet needs some spendable DUST.
  Future<TransferOutcome> undesignateDust() async {
    final session = _ref.read(activeSessionProvider);
    if (session == null) {
      throw StateError('no active session — unlock a wallet first');
    }
    final outcome = await sessionDeregisterDust(session: session);
    _ref.read(walletBalancesProvider.notifier).refresh();
    return outcome;
  }
}

/// Format a NIGHT atomic-unit string into a readable decimal. NIGHT has
/// 6 decimal places (1 NIGHT = 1e6 Stars) per the Midnight design.
String formatNightAmount(String atomic) => _formatAtomicAmount(atomic, 6);

/// Format a DUST atomic-unit string into a readable decimal. DUST has
/// 15 decimal places (1 DUST = 1e15 Specks) — a different scale from
/// NIGHT, so it must not be formatted with [formatNightAmount].
String formatDustAmount(String atomic) => _formatAtomicAmount(atomic, 15);

/// Scale a raw atomic integer string by `10^scale` and render the
/// decimal with trailing fractional zeros trimmed.
String _formatAtomicAmount(String atomic, int scale) {
  if (atomic.isEmpty) return '0';
  final big = BigInt.tryParse(atomic) ?? BigInt.zero;
  if (big == BigInt.zero) return '0';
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
