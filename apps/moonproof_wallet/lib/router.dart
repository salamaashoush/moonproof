import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

import 'state/wallet_state.dart';
import 'views/create_wallet_view.dart';
import 'views/home_view.dart';
import 'views/receive_view.dart';
import 'views/restore_wallet_view.dart';
import 'views/send_view.dart';
import 'views/settings_view.dart';
import 'views/wallets_view.dart';
import 'views/welcome_view.dart';

final routerProvider = Provider<GoRouter>((ref) {
  return GoRouter(
    initialLocation: '/',
    redirect: (context, state) {
      final wallets = ref.read(walletListProvider).valueOrNull ?? const [];
      final hasSession = ref.read(activeSessionProvider) != null;
      final loc = state.matchedLocation;

      if (wallets.isEmpty &&
          loc != '/welcome' &&
          loc != '/create' &&
          loc != '/restore') {
        return '/welcome';
      }
      if (wallets.isNotEmpty && !hasSession && loc == '/welcome') {
        return '/wallets';
      }
      if (hasSession && (loc == '/welcome' || loc == '/wallets')) {
        return '/home';
      }
      return null;
    },
    refreshListenable: _RouterRefreshNotifier(ref),
    routes: [
      GoRoute(
        path: '/',
        redirect: (_, _) => '/welcome',
      ),
      GoRoute(
        path: '/welcome',
        builder: (_, _) => const WelcomeView(),
      ),
      GoRoute(
        path: '/wallets',
        builder: (_, _) => const WalletsView(),
      ),
      GoRoute(
        path: '/create',
        builder: (_, _) => const CreateWalletView(),
      ),
      GoRoute(
        path: '/restore',
        builder: (_, _) => const RestoreWalletView(),
      ),
      GoRoute(
        path: '/home',
        builder: (_, _) => const HomeView(),
        routes: [
          GoRoute(
            path: 'send',
            builder: (_, _) => const SendView(),
          ),
          GoRoute(
            path: 'receive',
            builder: (_, _) => const ReceiveView(),
          ),
          GoRoute(
            path: 'settings',
            builder: (_, _) => const SettingsView(),
          ),
        ],
      ),
    ],
  );
});

class _RouterRefreshNotifier extends ChangeNotifier {
  _RouterRefreshNotifier(Ref ref) {
    ref.listen(walletListProvider, (_, _) => notifyListeners());
    ref.listen(activeSessionProvider, (_, _) => notifyListeners());
  }
}
