import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:lab_kilit_mobil/bulut.dart';
import 'package:lab_kilit_mobil/bulut_sifre.dart';
import 'package:lab_kilit_mobil/totp.dart';

String hexOf(List<int> b) => b.map((e) => e.toRadixString(16).padLeft(2, '0')).join();

void main() {
  // Rust tarafındaki testle aynı vektör (common/src/bulut.rs: vector_matches_mobile).
  // Farklılaşırsa telefonun komutlarını bilgisayarlar doğrulayamaz.
  test('ortak şifreleme vektörü', () async {
    final key = keyFromSecret('abcd-efgh-jklm-npqr');
    expect(hexOf(key), '4b4eed38df2864546d3025fdf32efbf560cfa220b724317b73c377ede271f9c3');
    final nonce = List<int>.generate(12, (i) => i);
    final a = aad('komut', 'OKUL1234567890abcdefgh', '7');
    final c = await sealWithNonce(key, nonce, a, utf8.encode('{"t":1}'));
    expect(hexOf(c), '9eeee041aa0d68d35d850659f86238ff9241e765f1eb9b');
    expect(utf8.decode(await openBytes(key, nonce, a, c)), '{"t":1}');
    expect(() => openBytes(key, nonce, aad('komut', 'OKUL1234567890abcdefgh', '8'), c), throwsFormatException);
  });

  test('kayıt gidiş-dönüş', () async {
    final key = randomBytes(32);
    final r = await Kayit.seal('3', key, 'lk1|islem|s|i', {'t': 5});
    expect(base64.decode(r.n).length, 12);
    expect(r.n.length, 16);
    expect(await Kayit.fromJson(r.toJson())!.open(key, 'lk1|islem|s|i'), {'t': 5});
  });

  test('kimlikler', () {
    final a = newRecordId();
    expect(a.length, 19);
    expect(int.parse(a.substring(0, 13)), closeTo(DateTime.now().millisecondsSinceEpoch, 5000));
    expect(newItemId() < (1 << 53), isTrue);
    expect(isValidSecret(newSecret()), isTrue);
  });

  test('okul bilgili QR kodu', () {
    const sid = 'AbCdEfGhIjKlMnOpQrStUv';
    final k = parseKeyUri('labkilit://anahtar?ad=Ay%C5%9Fe&k=ABCD-EFGH-JKLM-NPQR&o=$sid&n=12&y=1')!;
    expect((k.name, k.okul, k.no, k.yonetici), ('Ayşe', sid, 12, true));
    final t = parseKeyUri(keyUri('Ali', 'abcdefghjklmnpqr', okul: sid, no: 5))!;
    expect((t.name, t.secret, t.okul, t.no, t.yonetici), ('Ali', 'ABCD-EFGH-JKLM-NPQR', sid, 5, false));
    // Okul bilgisi bozuksa yalnızca kod anahtarı olarak eklenir.
    final b = parseKeyUri('labkilit://anahtar?ad=X&k=ABCD-EFGH-JKLM-NPQR&o=kisa&n=5')!;
    expect((b.okul, b.no), ('', 0));
  });

  test('bekleyen değişiklikler görünüme eklenir', () {
    final st = <String, dynamic>{
      'duyurular': [
        {'id': 1, 'title': 'eski'}
      ],
      'medya': [
        {'id': 7, 'enabled': true, 'seconds': 10}
      ],
    };
    final v = applyPending(st, [
      {'id': 'a', 'islem': {'tur': 'duyuru_ekle', 'duyuru': {'id': 2, 'title': 'yeni'}}},
      {'id': 'b', 'islem': {'tur': 'duyuru_sil', 'no': 1}},
      {'id': 'c', 'islem': {'tur': 'medya_duzenle', 'no': 7, 'etkin': false, 'sure': null, 'gruplar': null}},
    ]);
    expect((v['duyurular'] as List).map((e) => e['title']), ['yeni']);
    expect((v['medya'] as List).single['enabled'], false);
    // Asıl durum değişmez.
    expect((st['duyurular'] as List).length, 1);
  });
}
