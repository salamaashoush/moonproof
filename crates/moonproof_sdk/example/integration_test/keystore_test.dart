import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:moonproof_sdk/moonproof_sdk.dart';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(() async => await RustLib.init());

  test('generateMnemonic produces a valid 24-word phrase', () async {
    final phrase = await generateMnemonic(words: 24);
    expect(phrase.split(' ').length, 24);
    expect(validateMnemonic(phrase: phrase), isTrue);
  });

  test('generateMnemonic supports BIP39 word counts 12/15/18/21/24', () async {
    for (final wc in const [12, 15, 18, 21, 24]) {
      final phrase = await generateMnemonic(words: wc);
      expect(phrase.split(' ').length, wc, reason: 'words=$wc');
      expect(validateMnemonic(phrase: phrase), isTrue);
    }
  });

  test('validateMnemonic rejects bad checksum', () {
    expect(validateMnemonic(phrase: 'abandon ' * 23 + 'abandon'), isFalse);
  });

  test('generateMnemonic rejects unsupported word count', () async {
    expect(() => generateMnemonic(words: 13), throwsA(anything));
  });
}
