import 'dart:io' show Platform;

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';
import 'package:screen_protector/screen_protector.dart';

/// Wraps `child` with screenshot / screen-recording protection
/// while the widget is mounted. Mobile-only — Android sets
/// `FLAG_SECURE`, iOS overlays the screen on capture/recording.
/// On desktop the plugin is a no-op, so the wrapper is harmless.
///
/// Used around the recovery-mnemonic display so a user can't
/// accidentally screenshot their seed phrase.
class ScreenShield extends StatefulWidget {
  const ScreenShield({super.key, required this.child});
  final Widget child;

  @override
  State<ScreenShield> createState() => _ScreenShieldState();
}

class _ScreenShieldState extends State<ScreenShield> {
  bool _enabled = false;

  @override
  void initState() {
    super.initState();
    _enable();
  }

  bool get _supported {
    if (kIsWeb) return false;
    return Platform.isAndroid || Platform.isIOS;
  }

  Future<void> _enable() async {
    if (!_supported) return;
    try {
      if (Platform.isAndroid) {
        await ScreenProtector.protectDataLeakageOn();
      } else if (Platform.isIOS) {
        await ScreenProtector.preventScreenshotOn();
        await ScreenProtector.protectDataLeakageWithBlur();
      }
      _enabled = true;
    } on Object {
      // Plugin not wired or platform refused — leave the screen
      // unprotected rather than blocking the entire flow. Mnemonic
      // display still has the user-facing warning banner.
    }
  }

  Future<void> _disable() async {
    if (!_enabled) return;
    try {
      if (Platform.isAndroid) {
        await ScreenProtector.protectDataLeakageOff();
      } else if (Platform.isIOS) {
        await ScreenProtector.preventScreenshotOff();
        await ScreenProtector.protectDataLeakageWithBlurOff();
      }
    } on Object {
      // Best effort — nothing useful we can do on failure.
    }
    _enabled = false;
  }

  @override
  void dispose() {
    _disable();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.child;
}
