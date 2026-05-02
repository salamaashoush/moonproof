import 'dart:collection';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/legacy.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

/// Ring-buffered log feed pushed by the SDK's tracing layer. Keep
/// the most recent N entries to bound memory; older lines fall off.
final devLogsProvider =
    NotifierProvider<DevLogsNotifier, List<DevLogEntry>>(DevLogsNotifier.new);

class DevLogsNotifier extends Notifier<List<DevLogEntry>> {
  static const _maxEntries = 2000;
  final Queue<DevLogEntry> _buf = Queue();

  @override
  List<DevLogEntry> build() {
    final sub = subscribeDevLogs().listen(
      (entry) {
        if (entry.message == '__clear__' && entry.target == 'dev_console') {
          _buf.clear();
          state = const [];
          return;
        }
        _buf.addLast(entry);
        while (_buf.length > _maxEntries) {
          _buf.removeFirst();
        }
        state = List.unmodifiable(_buf);
      },
    );
    ref.onDispose(sub.cancel);
    return const [];
  }

  void clear() {
    clearDevLogs();
    _buf.clear();
    state = const [];
  }
}

/// Filter chips on the dev console.
enum DevLogLevel { all, debug, info, warn, error }

extension DevLogLevelX on DevLogLevel {
  String get label {
    switch (this) {
      case DevLogLevel.all:
        return 'All';
      case DevLogLevel.debug:
        return 'Debug+';
      case DevLogLevel.info:
        return 'Info+';
      case DevLogLevel.warn:
        return 'Warn+';
      case DevLogLevel.error:
        return 'Error';
    }
  }

  /// Numeric severity: error=4, warn=3, info=2, debug=1, trace=0.
  int rank(String levelStr) {
    switch (levelStr) {
      case 'error':
        return 4;
      case 'warn':
        return 3;
      case 'info':
        return 2;
      case 'debug':
        return 1;
      case 'trace':
        return 0;
      default:
        return 2;
    }
  }

  bool matches(DevLogEntry e) {
    final r = rank(e.level);
    switch (this) {
      case DevLogLevel.all:
        return true;
      case DevLogLevel.debug:
        return r >= 1;
      case DevLogLevel.info:
        return r >= 2;
      case DevLogLevel.warn:
        return r >= 3;
      case DevLogLevel.error:
        return r >= 4;
    }
  }
}

final devLogLevelFilterProvider =
    StateProvider<DevLogLevel>((_) => DevLogLevel.info);

final devLogSearchProvider = StateProvider<String>((_) => '');
