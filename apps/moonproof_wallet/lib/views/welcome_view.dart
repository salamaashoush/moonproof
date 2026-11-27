import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:go_router/go_router.dart';

import '../widgets/responsive.dart';

class WelcomeView extends StatelessWidget {
  const WelcomeView({super.key});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Scaffold(
      body: SafeArea(
        child: ResponsiveBody(
          maxWidth: 480,
          padding: const EdgeInsets.symmetric(horizontal: 24, vertical: 32),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              const Spacer(),
              _Logo(scheme: theme.colorScheme),
              const SizedBox(height: 24),
              Text(
                'Moonproof Wallet',
                textAlign: TextAlign.center,
                style: theme.textTheme.headlineMedium?.copyWith(fontWeight: FontWeight.w700),
              ),
              const SizedBox(height: 8),
              Text(
                'A self-custodial wallet for Midnight — keystore, sync, and proving all on-device.',
                textAlign: TextAlign.center,
                style: theme.textTheme.bodyMedium?.copyWith(color: theme.colorScheme.outline),
              ),
              const Spacer(flex: 2),
              FilledButton.icon(
                onPressed: () => context.go('/create'),
                icon: const Icon(Icons.add),
                label: const Text('Create new wallet'),
              ),
              const SizedBox(height: 12),
              OutlinedButton.icon(
                onPressed: () => context.go('/restore'),
                icon: const Icon(Icons.restore),
                label: const Text('Restore from seed phrase'),
              ),
              if (_isDesktop) ...[
                const SizedBox(height: 24),
                Text(
                  'CLI keystores at ~/.config/moonproof/keystores show up automatically.',
                  textAlign: TextAlign.center,
                  style: theme.textTheme.bodySmall?.copyWith(color: theme.colorScheme.outline),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}

/// `true` on Linux / macOS / Windows. Mobile + web hide CLI-keystore
/// guidance because there's no on-device CLI to share state with.
bool get _isDesktop {
  if (kIsWeb) return false;
  switch (defaultTargetPlatform) {
    case TargetPlatform.linux:
    case TargetPlatform.macOS:
    case TargetPlatform.windows:
      return true;
    default:
      return false;
  }
}

class _Logo extends StatelessWidget {
  const _Logo({required this.scheme});
  final ColorScheme scheme;

  @override
  Widget build(BuildContext context) {
    return Center(
      child: Container(
        width: 84,
        height: 84,
        alignment: Alignment.center,
        decoration: BoxDecoration(
          gradient: LinearGradient(
            colors: [
              scheme.primary,
              Color.lerp(scheme.primary, Colors.black, 0.25)!,
            ],
            begin: Alignment.topLeft,
            end: Alignment.bottomRight,
          ),
          borderRadius: BorderRadius.circular(22),
          border: Border.all(color: Colors.white.withValues(alpha: 0.2)),
          boxShadow: [
            BoxShadow(
              color: scheme.primary.withValues(alpha: 0.35),
              blurRadius: 28,
              spreadRadius: -4,
            ),
          ],
        ),
        child: Icon(Icons.nights_stay_rounded, size: 46, color: scheme.onPrimary),
      ),
    );
  }
}
