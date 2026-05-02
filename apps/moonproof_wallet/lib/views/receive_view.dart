import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:qr_flutter/qr_flutter.dart';
import 'package:share_plus/share_plus.dart';

import '../state/wallet_state.dart';
import '../widgets/responsive.dart';
import 'qr_scan_view.dart';

class ReceiveView extends ConsumerStatefulWidget {
  const ReceiveView({super.key});

  @override
  ConsumerState<ReceiveView> createState() => _ReceiveViewState();
}

class _ReceiveViewState extends ConsumerState<ReceiveView>
    with SingleTickerProviderStateMixin {
  late final TabController _tab;

  @override
  void initState() {
    super.initState();
    _tab = TabController(length: 2, vsync: this);
  }

  @override
  void dispose() {
    _tab.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final addresses = ref.watch(activeAddressesProvider);
    return Scaffold(
      appBar: AppBar(
        title: const Text('Receive'),
        bottom: TabBar(
          controller: _tab,
          tabs: const [Tab(text: 'NIGHT'), Tab(text: 'Shielded')],
        ),
      ),
      body: addresses.when(
        loading: () => const Center(child: CircularProgressIndicator()),
        error: (e, _) => Center(child: Text('error: $e')),
        data: (a) {
          if (a == null) return const SizedBox.shrink();
          return TabBarView(
            controller: _tab,
            children: [
              _AddressPanel(label: 'NIGHT (unshielded)', value: a.nightBech32),
              _AddressPanel(
                label: 'Shielded',
                value: a.shieldedBech32 ?? '(not derived for this network)',
                disabled: a.shieldedBech32 == null,
              ),
            ],
          );
        },
      ),
    );
  }
}

class _AddressPanel extends StatelessWidget {
  const _AddressPanel({
    required this.label,
    required this.value,
    this.disabled = false,
  });

  final String label;
  final String value;
  final bool disabled;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return SafeArea(
      child: ResponsiveBody(
        maxWidth: 520,
        padding: const EdgeInsets.all(24),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.center,
          children: [
            Text(label, style: theme.textTheme.titleMedium),
            const SizedBox(height: 16),
            if (!disabled)
              Container(
                padding: const EdgeInsets.all(16),
                decoration: BoxDecoration(
                  color: Colors.white,
                  borderRadius: BorderRadius.circular(16),
                ),
                child: QrImageView(
                  data: value,
                  size: 240,
                  version: QrVersions.auto,
                  backgroundColor: Colors.white,
                ),
              ),
            const SizedBox(height: 24),
            SelectableText(
              value,
              textAlign: TextAlign.center,
              style: const TextStyle(fontFamily: 'monospace', fontSize: 12),
            ),
            const SizedBox(height: 16),
            Wrap(
              spacing: 12,
              children: [
                FilledButton.icon(
                  onPressed: disabled
                      ? null
                      : () {
                          Clipboard.setData(ClipboardData(text: value));
                          ScaffoldMessenger.of(context).showSnackBar(
                            const SnackBar(content: Text('Address copied')),
                          );
                        },
                  icon: const Icon(Icons.copy),
                  label: const Text('Copy'),
                ),
                if (isMobilePlatform())
                  OutlinedButton.icon(
                    onPressed: disabled
                        ? null
                        : () => SharePlus.instance.share(
                              ShareParams(
                                text: value,
                                subject: '$label address',
                              ),
                            ),
                    icon: const Icon(Icons.share),
                    label: const Text('Share'),
                  ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}
