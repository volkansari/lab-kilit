import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:lab_kilit_mobil/main.dart';
import 'package:shared_preferences/shared_preferences.dart';

void main() {
  testWidgets('anahtar yokken yönlendirme gösterilir', (tester) async {
    SharedPreferences.setMockInitialValues({});
    await tester.pumpWidget(const LabKilitApp());
    await tester.pump();
    expect(find.text('Henüz anahtar yok'), findsOneWidget);
    expect(find.text('Anahtar ekle'), findsOneWidget);
  });

  testWidgets('kayıtlı anahtarın 5 haneli kodu gösterilir', (tester) async {
    SharedPreferences.setMockInitialValues({
      'anahtarlar': '[{"ad":"Bilişim Lab","anahtar":"ABCD-EFGH-JKLM-NPQR"}]',
    });
    await tester.pumpWidget(const LabKilitApp());
    await tester.pump();
    expect(find.text('Bilişim Lab'), findsOneWidget);
    expect(find.textContaining(RegExp(r'^\d{5}$')), findsOneWidget);
    // Periyodik zamanlayıcıyı kapatmak için ağacı kaldır.
    await tester.pumpWidget(const SizedBox());
  });
}
