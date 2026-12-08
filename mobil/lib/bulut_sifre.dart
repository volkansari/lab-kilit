// Mobil bulut kayıtlarının şifrelenmesi. `common/src/bulut.rs` ile birebir aynıdır:
// - Anahtar: SHA-256("labkilit-bulut-v1|" + normalize(gizli anahtar))
// - ChaCha20-Poly1305, 12 baytlık rastgele nonce; şifreli veri = şifreli metin + 16 baytlık etiket
// - Ek doğrulanan veri (AAD): "lk1|<tür>|<okul>|<kimlik>"
// - Kayıt: {"k": anahtar no, "n": nonce (base64), "v": şifreli veri (base64)}

import 'dart:convert';
import 'dart:math';
import 'dart:typed_data';

import 'package:crypto/crypto.dart' as c;
import 'package:cryptography/cryptography.dart';

import 'totp.dart';

final _algo = Chacha20.poly1305Aead();
final _rng = Random.secure();

List<int> keyFromSecret(String secret) => c.sha256.convert(utf8.encode('labkilit-bulut-v1|${normalizeSecret(secret)}')).bytes;

String aad(String kind, String sid, String id) => 'lk1|$kind|$sid|$id';

List<int> randomBytes(int n) => List<int>.generate(n, (_) => _rng.nextInt(256));

String sha256Hex(List<int> data) => c.sha256.convert(data).toString();

Future<List<int>> sealWithNonce(List<int> key, List<int> nonce, String aadText, List<int> plain) async {
  final box = await _algo.encrypt(plain, secretKey: SecretKey(key), nonce: nonce, aad: utf8.encode(aadText));
  return [...box.cipherText, ...box.mac.bytes];
}

Future<List<int>> openBytes(List<int> key, List<int> nonce, String aadText, List<int> data) async {
  if (data.length < 16) throw const FormatException('kısa kayıt');
  final box = SecretBox(data.sublist(0, data.length - 16), nonce: nonce, mac: Mac(data.sublist(data.length - 16)));
  try {
    return await _algo.decrypt(box, secretKey: SecretKey(key), aad: utf8.encode(aadText));
  } on SecretBoxAuthenticationError {
    throw const FormatException('kayıt doğrulanamadı');
  }
}

/// Veritabanındaki şifreli kayıt.
class Kayit {
  Kayit(this.k, this.n, this.v);
  final String k;
  final String n;
  final String v;

  Map<String, String> toJson() => {'k': k, 'n': n, 'v': v};

  static Kayit? fromJson(Object? j) {
    if (j is! Map) return null;
    final k = j['k'], n = j['n'], v = j['v'];
    if (k is! String || n is! String || v is! String) return null;
    return Kayit(k, n, v);
  }

  static Future<Kayit> sealBytes(String k, List<int> key, String aadText, List<int> plain) async {
    final nonce = randomBytes(12);
    final data = await sealWithNonce(key, nonce, aadText, plain);
    return Kayit(k, base64.encode(nonce), base64.encode(data));
  }

  static Future<Kayit> seal(String k, List<int> key, String aadText, Object? value) =>
      sealBytes(k, key, aadText, utf8.encode(jsonEncode(value)));

  Future<List<int>> openRaw(List<int> key, String aadText) => openBytes(key, base64.decode(n), aadText, base64.decode(v));

  Future<dynamic> open(List<int> key, String aadText) async => jsonDecode(utf8.decode(await openRaw(key, aadText)));
}

/// Kayıt kimliği: 13 haneli unix ms + rastgele ek (sözlük sırası zaman sırasıdır).
String newRecordId() {
  const chars = 'abcdefghijklmnopqrstuvwxyz0123456789';
  final ms = DateTime.now().millisecondsSinceEpoch.toString().padLeft(13, '0');
  return ms + List.generate(6, (_) => chars[_rng.nextInt(chars.length)]).join();
}

/// Duyuru, bildirim, medya ve anahtar numarası (web'de de tam sayı kalsın diye 2^53'ün altında).
int newItemId() => DateTime.now().millisecondsSinceEpoch * 1000 + _rng.nextInt(1000);

/// Yeni mobil anahtar (yönetim panelinin alfabesiyle 16 karakter).
String newSecret() => formatSecret(List.generate(16, (_) => secretAlphabet[_rng.nextInt(secretAlphabet.length)]).join());

Uint8List decodeKey(String s) => base64.decode(s);
