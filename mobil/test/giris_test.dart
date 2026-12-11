import 'package:flutter_test/flutter_test.dart';
import 'package:lab_kilit_mobil/bulut.dart';
import 'package:lab_kilit_mobil/giris.dart';
import 'package:shared_preferences/shared_preferences.dart';

Bilgisayar pc(String id, String grup, {String? acan}) => Bilgisayar(id, {'ad': id, 'grup': grup, 'kilitli': acan == null, 'acan': acan});

void main() {
  setUp(() => SharedPreferences.setMockInitialValues({}));

  test('kilidi öğretmenin açtığı bilgisayar', () {
    expect(unlockedBy(pc('a', '10-A', acan: 'Ali (mobil kod)'), 'Ali'), isTrue);
    expect(unlockedBy(pc('a', '10-A', acan: 'Ali (mobil kod, çevrimdışı)'), 'Ali'), isTrue);
    expect(unlockedBy(pc('a', '10-A', acan: 'Ali (telefon)'), 'Ali'), isTrue);
    expect(unlockedBy(pc('a', '10-A', acan: 'Ali Veli (mobil kod)'), 'Ali'), isFalse);
    expect(unlockedBy(pc('a', '10-A', acan: 'Yönetici'), 'Ali'), isFalse);
    expect(unlockedBy(pc('a', '10-A'), 'Ali'), isFalse);
  });

  test('öğretmen yalnızca giriş yaptığı sınıfları görür', () async {
    final pcs = [
      pc('a', '10-A', acan: 'Ali (mobil kod)'),
      pc('b', '11-B', acan: 'Ayşe (mobil kod)'),
      pc('c', '12-C'),
      pc('d', '', acan: 'Ali (mobil kod)'),
    ];
    expect(await teacherGroups('Ali', pcs), {'10-A'});

    // Kilitlense de sınıf gün boyunca kalır; QR okutulan tahtanın sınıfı eklenir.
    pcs[0] = pc('a', '10-A');
    await Girisler.add('c', '12-C');
    expect(await teacherGroups('Ali', pcs), {'10-A', '12-C'});

    // Listede olmayan (okutulmuş) tahta: okuttuğu andaki sınıfı geçerlidir.
    await Girisler.add('ad:Tahta 9', '9-D');
    expect(await teacherGroups('Ali', pcs), {'10-A', '12-C', '9-D'});
    expect(await teacherGroups('Ali', pcs), isNot(contains('11-B')));
  });
}
