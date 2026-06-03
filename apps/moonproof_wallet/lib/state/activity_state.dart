import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/legacy.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

import 'wallet_state.dart';

/// Live tx-history feed for the active session. Empty list when
/// locked or when the disk store couldn't be opened.
final txHistoryStreamProvider =
    StreamProvider.autoDispose<List<TxHistoryEntryDto>>((ref) {
  final session = ref.watch(activeSessionProvider);
  if (session == null) {
    return const Stream<List<TxHistoryEntryDto>>.empty();
  }
  return sessionSubscribeTxHistory(session: session);
});

/// Live pending-tx feed for the active session.
final pendingTxStreamProvider =
    StreamProvider.autoDispose<List<PendingTxEntryDto>>((ref) {
  final session = ref.watch(activeSessionProvider);
  if (session == null) {
    return const Stream<List<PendingTxEntryDto>>.empty();
  }
  return sessionSubscribePendingTxs(session: session);
});

/// Filter chips on the Activity tab. `pending` is a separate facet
/// from `sent` / `received` because a pending tx hasn't yet recorded
/// its direction; switching to it shows the live pending list.
enum ActivityFilter { all, pending, sent, received }

extension ActivityFilterX on ActivityFilter {
  String get label {
    switch (this) {
      case ActivityFilter.all:
        return 'All';
      case ActivityFilter.pending:
        return 'Pending';
      case ActivityFilter.sent:
        return 'Sent';
      case ActivityFilter.received:
        return 'Received';
    }
  }
}

final activityFilterProvider = StateProvider<ActivityFilter>(
  (ref) => ActivityFilter.all,
);

/// Combined view used by the Activity tab body. `entries` are
/// already filtered + sorted; `pending` always carries the full
/// pending list so the status pill can show even when the user
/// drilled into a different filter.
class ActivityView {
  ActivityView({required this.entries, required this.pending});

  final List<TxHistoryEntryDto> entries;
  final List<PendingTxEntryDto> pending;
}

final activityViewProvider = Provider<AsyncValue<ActivityView>>((ref) {
  final history = ref.watch(txHistoryStreamProvider);
  final pending = ref.watch(pendingTxStreamProvider);
  final filter = ref.watch(activityFilterProvider);

  if (history is AsyncError) {
    return AsyncValue.error(
      (history as AsyncError).error,
      (history as AsyncError).stackTrace,
    );
  }
  if (pending is AsyncError) {
    return AsyncValue.error(
      (pending as AsyncError).error,
      (pending as AsyncError).stackTrace,
    );
  }
  // Partial loading: only show the full-screen spinner while NEITHER
  // stream has produced data yet. Once either has emitted, render what
  // we have so the slower store (e.g. tx-history) never gates the
  // faster one (pending) behind a spinner.
  if (history.value == null && pending.value == null) {
    return const AsyncValue.loading();
  }
  final hist = history.value ?? const <TxHistoryEntryDto>[];
  final pend = pending.value ?? const <PendingTxEntryDto>[];

  late final List<TxHistoryEntryDto> filtered;
  switch (filter) {
    case ActivityFilter.all:
      filtered = hist;
      break;
    case ActivityFilter.pending:
      filtered = const <TxHistoryEntryDto>[];
      break;
    case ActivityFilter.sent:
      filtered = hist.where((e) => e.direction == 'sent').toList();
      break;
    case ActivityFilter.received:
      filtered = hist.where((e) => e.direction == 'received').toList();
      break;
  }
  return AsyncValue.data(
    ActivityView(entries: filtered, pending: pend),
  );
});
