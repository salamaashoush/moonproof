import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:moonproof_wallet_bridge/moonproof_wallet_bridge.dart';

/// Stream of dApp approval requests sourced from the Rust bridge —
/// a single feed that carries both loopback HTTP and deep-link
/// originated requests so the UI doesn't need to differentiate.
///
/// Hot — the StreamProvider keeps the underlying frb subscription
/// alive while any widget watches it. The router watches it
/// indirectly via [`pendingDappRequestsProvider`] to surface the
/// approval modal.
final dappRequestStreamProvider =
    StreamProvider<DappRequestEvent>((ref) {
  final controller = StreamController<DappRequestEvent>();
  final sub = dappBridgeSubscribe().listen(
    controller.add,
    onError: controller.addError,
    onDone: controller.close,
  );
  ref.onDispose(() {
    sub.cancel();
    controller.close();
  });
  return controller.stream;
});

/// Pending dApp approval requests — appended on each new event,
/// removed once the user resolves / rejects. The wallet UI shows
/// one modal per item, FIFO.
final pendingDappRequestsProvider =
    NotifierProvider<PendingDappRequestsNotifier, List<DappRequestEvent>>(
  PendingDappRequestsNotifier.new,
);

class PendingDappRequestsNotifier extends Notifier<List<DappRequestEvent>> {
  @override
  List<DappRequestEvent> build() {
    ref.listen(dappRequestStreamProvider, (_, next) {
      next.whenData((event) {
        // Append. dedupe by pending_id in case a transport replays.
        if (state.any((r) => r.pendingId == event.pendingId)) return;
        state = [...state, event];
      });
    });
    return const [];
  }

  void remove(String pendingId) {
    state = state.where((r) => r.pendingId != pendingId).toList();
  }
}

/// Approve `request` with the (possibly user-edited) `params` map.
/// Wraps frb call + state cleanup.
Future<void> approveDappRequest(
  WidgetRef ref, {
  required DappRequestEvent request,
  required Map<String, dynamic> params,
}) async {
  await dappBridgeResolve(
    pendingId: request.pendingId,
    paramsJson: jsonEncode(params),
  );
  ref.read(pendingDappRequestsProvider.notifier).remove(request.pendingId);
}

/// Reject `request`. `reason` is forwarded to the dApp as
/// `error.data.reason`.
Future<void> rejectDappRequest(
  WidgetRef ref, {
  required DappRequestEvent request,
  String? reason,
}) async {
  await dappBridgeReject(
    pendingId: request.pendingId,
    reason: reason,
  );
  ref.read(pendingDappRequestsProvider.notifier).remove(request.pendingId);
}

/// Dispatch an incoming `moonproof://` URL through the Rust deep-link
/// handler. Returns the callback URL the wallet should open (empty
/// string if the dApp didn't supply one).
Future<String?> handleIncomingDeepLink(String url) async {
  if (kIsWeb) return null;
  if (!url.startsWith('moonproof://')) return null;
  try {
    final outcome = await dappHandleDeepLink(url: url);
    if (outcome.callbackUrl.isEmpty) return null;
    return outcome.callbackUrl;
  } on Object {
    // Surface the parse error in the dev console; UI shows nothing
    // because there's no callback to redirect to.
    return null;
  }
}
