import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

/// Reactive UI preferences — theme mode, auto-lock timeout, biometric
/// toggle. Persisted at `<data_dir>/ui-prefs.json` via the bridge.
///
/// Single source of truth: every Settings tile + the auto-lock timer
/// + the unlock sheet read this notifier instead of hitting disk
/// directly. Mutations write through the bridge first, then update
/// state — the on-disk JSON stays authoritative.
final uiPrefsProvider =
    AsyncNotifierProvider<UiPrefsNotifier, UiPrefs>(UiPrefsNotifier.new);

class UiPrefsNotifier extends AsyncNotifier<UiPrefs> {
  @override
  Future<UiPrefs> build() async {
    return readUiPrefs();
  }

  Future<void> setThemeMode(String mode) async {
    final current = state.value;
    if (current == null) return;
    final next = UiPrefs(
      themeMode: mode,
      autoLockMinutes: current.autoLockMinutes,
      biometricUnlock: current.biometricUnlock,
      activeWalletName: current.activeWalletName,
      selectedNetworkName: current.selectedNetworkName,
    );
    await writeUiPrefs(prefs: next);
    state = AsyncData(next);
  }

  Future<void> setAutoLockMinutes(int minutes) async {
    final current = state.value;
    if (current == null) return;
    final next = UiPrefs(
      themeMode: current.themeMode,
      autoLockMinutes: minutes,
      biometricUnlock: current.biometricUnlock,
      activeWalletName: current.activeWalletName,
      selectedNetworkName: current.selectedNetworkName,
    );
    await writeUiPrefs(prefs: next);
    state = AsyncData(next);
  }

  Future<void> setBiometric(bool enabled) async {
    final current = state.value;
    if (current == null) return;
    final next = UiPrefs(
      themeMode: current.themeMode,
      autoLockMinutes: current.autoLockMinutes,
      biometricUnlock: enabled,
      activeWalletName: current.activeWalletName,
      selectedNetworkName: current.selectedNetworkName,
    );
    await writeUiPrefs(prefs: next);
    state = AsyncData(next);
  }

  /// Persist (or clear) the keystore name the user is currently
  /// unlocked into. Reads on next process boot — main.dart routes
  /// to /lock when this is set + the in-memory session is gone.
  Future<void> setActiveWalletName(String? name) async {
    final current = state.value ?? await readUiPrefs();
    final next = UiPrefs(
      themeMode: current.themeMode,
      autoLockMinutes: current.autoLockMinutes,
      biometricUnlock: current.biometricUnlock,
      activeWalletName: name,
      selectedNetworkName: current.selectedNetworkName,
    );
    await writeUiPrefs(prefs: next);
    state = AsyncData(next);
  }

  /// Persist the network the user picked so the next process boot
  /// opens against the same one. Resolved at boot against
  /// `listNetworkPresets()` + custom networks.
  Future<void> setSelectedNetworkName(String? name) async {
    final current = state.value ?? await readUiPrefs();
    final next = UiPrefs(
      themeMode: current.themeMode,
      autoLockMinutes: current.autoLockMinutes,
      biometricUnlock: current.biometricUnlock,
      activeWalletName: current.activeWalletName,
      selectedNetworkName: name,
    );
    await writeUiPrefs(prefs: next);
    state = AsyncData(next);
  }
}

/// Cheap derived view: ThemeMode the MaterialApp consumes. Defaults
/// to system while prefs load.
final themeModeProvider = Provider<ThemeMode>((ref) {
  final prefs = ref.watch(uiPrefsProvider).value;
  return _parseThemeMode(prefs?.themeMode);
});

ThemeMode _parseThemeMode(String? mode) {
  switch (mode) {
    case 'light':
      return ThemeMode.light;
    case 'dark':
      return ThemeMode.dark;
    case 'system':
    case null:
    default:
      return ThemeMode.system;
  }
}
