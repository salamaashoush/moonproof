import 'dart:io' show Platform;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:mobile_scanner/mobile_scanner.dart';

/// Full-screen QR scanner used by the Send recipient field on
/// mobile. Pops the route with the decoded bech32 string on first
/// detection.
///
/// Desktop platforms don't ship the camera plugin natively — the
/// caller already gates this behind [`isMobilePlatform`] so the
/// camera button only appears on Android / iOS.
class QrScanView extends StatefulWidget {
  const QrScanView({super.key, required this.expectedPrefix});

  /// Bech32 HRP prefix the scanned address must start with (e.g.
  /// `mn_addr_undeployed`). Mismatches are surfaced as a dismissible
  /// banner; the camera keeps running.
  final String expectedPrefix;

  @override
  State<QrScanView> createState() => _QrScanViewState();
}

class _QrScanViewState extends State<QrScanView> {
  final MobileScannerController _controller = MobileScannerController(
    formats: const [BarcodeFormat.qrCode],
    detectionSpeed: DetectionSpeed.noDuplicates,
  );
  String? _bannerError;
  bool _popped = false;

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _onDetect(BarcodeCapture capture) {
    if (_popped) return;
    for (final b in capture.barcodes) {
      final raw = b.rawValue;
      if (raw == null || raw.isEmpty) continue;
      final value = _extract(raw);
      if (!value.startsWith(widget.expectedPrefix.split('1').first)) {
        setState(() => _bannerError =
            'Not a Midnight address — expected ${widget.expectedPrefix}…');
        continue;
      }
      _popped = true;
      Navigator.of(context).pop(value);
      return;
    }
  }

  /// QR payloads sometimes wrap the address in a URI (`midnight:<addr>?…`).
  /// Strip a leading scheme + querystring so the caller gets the raw
  /// bech32 every time.
  String _extract(String raw) {
    var s = raw.trim();
    final colon = s.indexOf(':');
    if (colon > 0 && colon < 32) {
      s = s.substring(colon + 1);
    }
    final q = s.indexOf('?');
    if (q >= 0) s = s.substring(0, q);
    return s;
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: const Text('Scan address QR'),
        actions: [
          IconButton(
            tooltip: 'Toggle torch',
            icon: const Icon(Icons.flash_on),
            onPressed: () => _controller.toggleTorch(),
          ),
          IconButton(
            tooltip: 'Switch camera',
            icon: const Icon(Icons.cameraswitch),
            onPressed: () => _controller.switchCamera(),
          ),
        ],
      ),
      body: Stack(
        children: [
          MobileScanner(
            controller: _controller,
            onDetect: _onDetect,
          ),
          if (_bannerError != null)
            Positioned(
              left: 16,
              right: 16,
              bottom: 24,
              child: Material(
                color: Theme.of(context).colorScheme.errorContainer,
                borderRadius: BorderRadius.circular(12),
                child: Padding(
                  padding: const EdgeInsets.all(12),
                  child: Row(
                    children: [
                      Icon(
                        Icons.error_outline,
                        color: Theme.of(context).colorScheme.onErrorContainer,
                      ),
                      const SizedBox(width: 12),
                      Expanded(
                        child: Text(
                          _bannerError!,
                          style: TextStyle(
                            color: Theme.of(context).colorScheme.onErrorContainer,
                          ),
                        ),
                      ),
                      IconButton(
                        tooltip: 'Dismiss',
                        icon: const Icon(Icons.close),
                        onPressed: () => setState(() => _bannerError = null),
                      ),
                    ],
                  ),
                ),
              ),
            ),
        ],
      ),
    );
  }
}

/// `true` on Android / iOS — gates the QR scanner button. Desktop +
/// web hide the button since `mobile_scanner` lacks plugin
/// implementations there.
bool isMobilePlatform() {
  if (kIsWeb) return false;
  return Platform.isAndroid || Platform.isIOS;
}
