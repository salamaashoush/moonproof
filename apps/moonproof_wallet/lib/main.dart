import 'package:flutter/material.dart';
import 'package:moonproof_sdk/moonproof_sdk.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  await RustLib.init();
  runApp(const MoonproofWalletApp());
}

class MoonproofWalletApp extends StatelessWidget {
  const MoonproofWalletApp({super.key});

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'Moonproof Wallet',
      theme: ThemeData(
        useMaterial3: true,
        colorScheme: ColorScheme.fromSeed(seedColor: Colors.deepPurple),
      ),
      home: const _SmokeScreen(),
    );
  }
}

class _SmokeScreen extends StatefulWidget {
  const _SmokeScreen();

  @override
  State<_SmokeScreen> createState() => _SmokeScreenState();
}

class _SmokeScreenState extends State<_SmokeScreen> {
  String? _phrase;
  bool? _valid;
  String? _error;

  Future<void> _generate() async {
    try {
      final phrase = await generateMnemonic(words: 24);
      if (!mounted) return;
      setState(() {
        _phrase = phrase;
        _valid = validateMnemonic(phrase: phrase);
        _error = null;
      });
    } on Object catch (e) {
      if (!mounted) return;
      setState(() {
        _error = e.toString();
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Scaffold(
      appBar: AppBar(
        backgroundColor: theme.colorScheme.inversePrimary,
        title: const Text('Moonproof Wallet'),
      ),
      body: Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text('SDK smoke screen', style: theme.textTheme.headlineSmall),
            const SizedBox(height: 8),
            Text(
              'Drives moonproof_sdk → moonproof-keystore::seed via '
              'flutter_rust_bridge. Real onboarding lands in a follow-up.',
              style: theme.textTheme.bodyMedium,
            ),
            const SizedBox(height: 16),
            FilledButton(
              onPressed: _generate,
              child: const Text('Generate 24-word mnemonic'),
            ),
            const SizedBox(height: 16),
            if (_phrase != null) ...[
              Text('Mnemonic', style: theme.textTheme.titleMedium),
              const SizedBox(height: 4),
              SelectableText(
                _phrase!,
                style: const TextStyle(fontFamily: 'monospace', height: 1.4),
              ),
              const SizedBox(height: 8),
              Text('validateMnemonic → $_valid'),
            ],
            if (_error != null) ...[
              const SizedBox(height: 16),
              Text(
                'Error: $_error',
                style: TextStyle(color: theme.colorScheme.error),
              ),
            ],
          ],
        ),
      ),
    );
  }
}
