import 'dart:io';

import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';

/// Native (iOS / Android / macOS / Linux / Windows) library resolver for
/// `MoonproofSdk.init`.
ExternalLibrary? tryOpenNativeLibrary(String? explicitPath) {
  final candidates = <String>[
    if (explicitPath != null && explicitPath.isNotEmpty) explicitPath,
    if (Platform.environment['MOONPROOF_FLUTTER_SDK_LIB'] case final envPath?
        when envPath.isNotEmpty)
      envPath,
  ];
  for (final path in candidates) {
    if (File(path).existsSync()) {
      return ExternalLibrary.open(path);
    }
  }
  if (Platform.isMacOS) {
    final exeDir = File(Platform.resolvedExecutable).parent.path;
    final bundleDylib = '$exeDir/../Frameworks/libmoonproof_flutter_sdk.dylib';
    if (File(bundleDylib).existsSync()) {
      return ExternalLibrary.open(bundleDylib);
    }
  }
  return null;
}
