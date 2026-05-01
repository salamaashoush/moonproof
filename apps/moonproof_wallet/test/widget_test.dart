import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:moonproof_wallet/main.dart';

void main() {
  testWidgets('Smoke screen renders the generate button', (tester) async {
    await tester.pumpWidget(const MoonproofWalletApp());
    await tester.pump();
    expect(find.text('Moonproof Wallet'), findsOneWidget);
    expect(find.widgetWithText(FilledButton, 'Generate 24-word mnemonic'), findsOneWidget);
  });
}
