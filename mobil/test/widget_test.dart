import 'package:flutter/material.dart';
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

  testWidgets('ad girilmeden anahtar eklenebilir', (tester) async {
    SharedPreferences.setMockInitialValues({});
    await tester.pumpWidget(const LabKilitApp());
    await tester.pump();
    await tester.tap(find.text('Anahtar ekle'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField).last, 'abcd efgh jklm npqr');
    await tester.pump();
    expect(find.text('16/16 karakter (tireler sayılmaz)'), findsOneWidget);
    await tester.tap(find.text('Kaydet'));
    await tester.pumpAndSettle();
    expect(find.text('Lab Kilit'), findsOneWidget);
    expect(find.textContaining(RegExp(r'^\d{5}$')), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('hakkında sayfası', (tester) async {
    SharedPreferences.setMockInitialValues({});
    await tester.pumpWidget(const LabKilitApp());
    await tester.pump();
    await tester.tap(find.byIcon(Icons.info_outline));
    await tester.pumpAndSettle();
    expect(find.text('Volkan Sarı tarafından yapay zekâ desteğiyle geliştirildi.'), findsOneWidget);
    expect(find.text('MIT lisansıyla dağıtılır.'), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
  });
}
