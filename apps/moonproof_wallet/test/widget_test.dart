import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:moonproof_wallet/app.dart';

void main() {
  testWidgets('Welcome view renders the create + restore actions', (tester) async {
    await tester.pumpWidget(
      const ProviderScope(child: MoonproofWalletApp()),
    );
    // Initial frame; router redirect lands on /welcome.
    await tester.pump();
    expect(find.text('Moonproof Wallet'), findsOneWidget);
    expect(find.text('Create new wallet'), findsOneWidget);
    expect(find.text('Restore from seed phrase'), findsOneWidget);
  });
}
