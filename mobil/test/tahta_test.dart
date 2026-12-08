import 'package:flutter_test/flutter_test.dart';
import 'package:lab_kilit_mobil/tahta.dart';

void main() {
  test('tahta QR kodu (common/src/tahta.rs ile aynı dize)', () {
    final t = parseTahtaUri('labkilit://tahta?ad=Tahta%2010-A&ip=192.168.7.21&mac=AA%3ABB%3ACC%3ADD%3AEE%3AFF&g=10-A&c=k7Xp2Qa9')!;
    expect(t.ad, 'Tahta 10-A');
    expect(t.ip, '192.168.7.21');
    expect(t.mac, 'AA:BB:CC:DD:EE:FF');
    expect(t.grup, '10-A');
    expect(t.kimlik, 'k7Xp2Qa9');
  });

  test('başka QR kodları tahta sayılmaz', () {
    expect(parseTahtaUri('labkilit://anahtar?ad=Ali&k=ABCD-EFGH-JKLM-NPQR'), isNull);
    expect(parseTahtaUri('https://example.com'), isNull);
    expect(parseTahtaUri('labkilit://tahta?ip=1.2.3.4'), isNull);
    // Sınıfı olmayan tahta
    expect(parseTahtaUri('labkilit://tahta?ad=PC1&ip=&mac=&g=&c=x')!.grup, '');
  });

  test('boyut yazısı', () {
    expect(sizeText(512), '512 bayt');
    expect(sizeText(2048), '2 KB');
    expect(sizeText(3 * 1024 * 1024 + 1024 * 512), '3.5 MB');
  });
}
