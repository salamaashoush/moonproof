import 'dart:io' show Platform;

import 'package:flutter/foundation.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:local_auth/local_auth.dart';

/// Thin wrapper around `local_auth` + `flutter_secure_storage` so the
/// rest of the app talks to a stable surface.
///
/// On platforms without biometric support (Linux desktop today) the
/// availability probe returns `false`, which Settings reads to hide
/// the toggle and the unlock sheet reads to fall back to password.
class BiometricGate {
  BiometricGate._();

  static final LocalAuthentication _auth = LocalAuthentication();
  static const FlutterSecureStorage _store = FlutterSecureStorage();

  /// `true` when the device has at least one enrolled biometric and
  /// the platform plugin supports it. Cached false on web — the
  /// plugin throws on unsupported platforms.
  static Future<bool> isAvailable() async {
    if (kIsWeb) return false;
    if (!(Platform.isAndroid || Platform.isIOS || Platform.isMacOS)) {
      return false;
    }
    try {
      final canCheck = await _auth.canCheckBiometrics;
      final supported = await _auth.isDeviceSupported();
      if (!canCheck && !supported) return false;
      final list = await _auth.getAvailableBiometrics();
      return list.isNotEmpty;
    } on Object {
      return false;
    }
  }

  /// Prompt the OS biometric sheet. Returns `true` on success.
  /// Wrap any throw — plugin surfaces channel errors when the user
  /// cancels on some platforms.
  static Future<bool> authenticate({required String reason}) async {
    try {
      return await _auth.authenticate(
        localizedReason: reason,
        options: const AuthenticationOptions(
          stickyAuth: true,
          biometricOnly: true,
        ),
      );
    } on Object {
      return false;
    }
  }

  /// Save `password` against `keystoreName` so a later `read` can
  /// hand it back after biometric success. Storage is the platform
  /// keychain (Keychain / Keystore / libsecret / DPAPI).
  static Future<void> storePassword({
    required String keystoreName,
    required String password,
  }) async {
    await _store.write(key: _key(keystoreName), value: password);
  }

  /// Read the stored password, or `null` when none was saved for
  /// this keystore.
  static Future<String?> readPassword({required String keystoreName}) async {
    return _store.read(key: _key(keystoreName));
  }

  /// Drop the stored password for one keystore — called when the
  /// user revokes biometric for that wallet or deletes the keystore.
  static Future<void> clearStoredPassword({required String keystoreName}) async {
    await _store.delete(key: _key(keystoreName));
  }

  /// Wipe every stored bio-gated password. Called when the user
  /// disables biometric unlock globally in Settings.
  static Future<void> clearAllStoredPasswords() async {
    final all = await _store.readAll();
    for (final k in all.keys) {
      if (k.startsWith(_prefix)) {
        await _store.delete(key: k);
      }
    }
  }

  static const _prefix = 'bio:pw:';
  static String _key(String keystoreName) => '$_prefix$keystoreName';
}
