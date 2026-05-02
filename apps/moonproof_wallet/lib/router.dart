import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

import 'state/wallet_state.dart';
import 'views/activity_view.dart';
import 'views/address_book_view.dart';
import 'views/create_wallet_view.dart';
import 'views/home_view.dart';
import 'views/lock_view.dart';
import 'views/receive_view.dart';
import 'views/restore_wallet_view.dart';
import 'views/send_view.dart';
import 'views/settings_view.dart';
import 'views/wallets_view.dart';
import 'views/welcome_view.dart';
import 'widgets/app_shell.dart';

final routerProvider = Provider<GoRouter>((ref) {
  return GoRouter(
    initialLocation: '/',
    redirect: (context, state) {
      final wallets = ref.read(walletListProvider).value ?? const [];
      final hasSession = ref.read(activeSessionProvider) != null;
      final hasName = ref.read(activeWalletNameProvider) != null;
      final locked = ref.read(lockedProvider);
      final loc = state.matchedLocation;

      if (wallets.isEmpty &&
          loc != '/welcome' &&
          loc != '/create' &&
          loc != '/restore') {
        return '/welcome';
      }
      // Locked state: session is dropped (secrets wiped) but the
      // active wallet name is still set so the lock screen knows
      // which keystore to re-open. Force /lock everywhere else.
      if (locked && hasName) {
        return loc == '/lock' ? null : '/lock';
      }
      // Locked flag with no active name shouldn't happen, but if
      // it does, treat it as fully signed out.
      if (locked && !hasName) {
        return '/wallets';
      }
      // Stale /lock route after the user resumed or signed out.
      if (!locked && loc == '/lock') {
        return hasSession ? '/home' : '/wallets';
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
        path: '/lock',
        builder: (_, _) => const LockView(),
      ),
      // ShellRoute wraps the post-unlock destinations with the
      // adaptive AppShell — bottom nav on phone, navigation rail
      // on tablet+. Modal flows (send / receive) sit OUTSIDE the
      // shell so their full-screen back button doesn't collide
      // with the rail's nav state.
      ShellRoute(
        builder: (context, state, child) => AppShell(
          currentRoute: state.matchedLocation,
          child: child,
        ),
        routes: [
          GoRoute(
            path: '/home',
            builder: (_, _) => const HomeView(),
          ),
          GoRoute(
            path: '/home/activity',
            builder: (_, _) => const ActivityView(),
          ),
          GoRoute(
            path: '/home/contacts',
            builder: (_, _) => const AddressBookView(),
          ),
          GoRoute(
            path: '/home/settings',
            builder: (_, _) => const SettingsView(),
          ),
        ],
      ),
      GoRoute(
        path: '/home/send',
        builder: (_, _) => const SendView(),
      ),
      GoRoute(
        path: '/home/receive',
        builder: (_, _) => const ReceiveView(),
      ),
    ],
  );
});

class _RouterRefreshNotifier extends ChangeNotifier {
  _RouterRefreshNotifier(Ref ref) {
    ref.listen(walletListProvider, (_, _) => notifyListeners());
    ref.listen(activeSessionProvider, (_, _) => notifyListeners());
    ref.listen(activeWalletNameProvider, (_, _) => notifyListeners());
    ref.listen(lockedProvider, (_, _) => notifyListeners());
  }
}
