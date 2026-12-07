import 'package:flutter_test/flutter_test.dart';
import 'package:lab_kilit_mobil/totp.dart';

void main() {
  // Bu değerler Rust tarafındaki testle aynıdır (common/src/totp.rs: shared_vectors).
  // İkisi farklılaşırsa telefonun ürettiği kod bilgisayarlarda kabul edilmez.
  test('ortak test vektörleri', () {
    expect(codeAt('ABCD-EFGH-JKLM-NPQR', 0), '38773');
    expect(codeAt('ABCD-EFGH-JKLM-NPQR', 1), '41125');
    expect(codeAt('ABCD-EFGH-JKLM-NPQR', 60000000), '62265');
  });

  test('anahtar biçimi', () {
    expect(normalizeSecret(' abcd-efgh jkLM '), 'ABCDEFGHJKLM');
    expect(formatSecret('abcdefghjklmnpqr'), 'ABCD-EFGH-JKLM-NPQR');
    expect(codeAt('abcd efgh jklm npqr', 5), codeAt('ABCD-EFGH-JKLM-NPQR', 5));
    expect(isValidSecret('ABCD-EFGH-JKLM-NPQR'), isTrue);
    expect(isValidSecret('ABCD-EFGH-JKLM'), isFalse);
    expect(isValidSecret('ABCD-EFGH-JKLM-NPQ0'), isFalse);
  });

  test('anahtar sorunları açıklanır', () {
    expect(secretProblem('ABCD-EFGH-JKLM-NPQR'), isNull);
    expect(secretProblem('abcd efgh jklm npqr'), isNull);
    expect(secretProblem('ABCD-EFGH-JKLM'), contains('12 karakter'));
    expect(secretProblem('ABCD-EFGH-JKLM-NPQ0'), contains('0'));
    // Türkçe klavyedeki i/ı/İ, anahtarda olmayan I olarak bildirilir.
    expect(upperInput('ışİ'), 'II');
    expect(secretProblem('ABCD-EFGH-JKLM-NPQı'), contains('I'));
  });

  // Rust tarafındaki testle aynı bağlantı (common/src/totp.rs: key_uri_vector).
  test('QR kod bağlantısı çözülür', () {
    final k = parseKeyUri('labkilit://anahtar?ad=Ay%C5%9Fe%20%C3%96%C4%9Fretmen&k=ABCD-EFGH-JKLM-NPQR');
    expect(k, isNotNull);
    expect(k!.name, 'Ayşe Öğretmen');
    expect(k.secret, 'ABCD-EFGH-JKLM-NPQR');
    expect(parseKeyUri('abcdefghjklmnpqr')?.secret, 'ABCD-EFGH-JKLM-NPQR');
    expect(parseKeyUri('abcdefghjklmnpqr')?.name, '');
    expect(parseKeyUri('labkilit://anahtar?ad=X&k=ABCD-EFGH-JKLM-NPQ0'), isNull);
    expect(parseKeyUri('labkilit://anahtar?ad=X'), isNull);
    expect(parseKeyUri('https://eba.gov.tr'), isNull);
  });

  test('kod 5 hane', () {
    for (var s = 0; s < 200; s++) {
      expect(codeAt('ZZZZ-2345-6789-ABCD', s).length, 5);
    }
  });
}
