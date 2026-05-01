import 'package:flutter/material.dart';
import 'package:moonproof_sdk/moonproof_sdk.dart';

Future<void> main() async {
  await RustLib.init();
  runApp(const MoonproofSdkSmokeTest());
}

class MoonproofSdkSmokeTest extends StatefulWidget {
  const MoonproofSdkSmokeTest({super.key});

  @override
  State<MoonproofSdkSmokeTest> createState() => _MoonproofSdkSmokeTestState();
}

class _MoonproofSdkSmokeTestState extends State<MoonproofSdkSmokeTest> {
  String? _phrase;
  bool? _valid;
  String? _error;

  Future<void> _generate() async {
    try {
      final phrase = await generateMnemonic(words: 24);
      setState(() {
        _phrase = phrase;
        _valid = validateMnemonic(phrase: phrase);
        _error = null;
      });
    } on Object catch (e) {
      setState(() {
        _error = e.toString();
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      home: Scaffold(
        appBar: AppBar(title: const Text('Moonproof SDK smoke test')),
        body: Padding(
          padding: const EdgeInsets.all(16),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              ElevatedButton(
                onPressed: _generate,
                child: const Text('Generate 24-word mnemonic'),
              ),
              const SizedBox(height: 16),
              if (_phrase != null) ...[
                const Text('Mnemonic:', style: TextStyle(fontWeight: FontWeight.bold)),
                SelectableText(_phrase!),
                const SizedBox(height: 8),
                Text('validateMnemonic → $_valid'),
              ],
              if (_error != null) ...[
                const SizedBox(height: 16),
                Text('Error: $_error', style: const TextStyle(color: Colors.red)),
              ],
            ],
          ),
        ),
      ),
    );
  }
}
