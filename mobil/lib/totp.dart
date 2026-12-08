// Lab Kilit mobil kod algoritması.
//
// Yönetim panelindeki `common/src/totp.rs` ile birebir aynıdır:
// - Anahtar: öğretmene verilen şifre; harf ve rakam dışındaki karakterler atılır,
//   büyük harfe çevrilir. HMAC anahtarı bu metnin ASCII baytlarıdır.
// - Adım: unix_saniye ~/ 30, 8 baytlık big-endian tamsayı.
// - Kod: HMAC-SHA256(anahtar, adım), RFC 4226 dinamik kesme, mod 100000, 5 hane.

import 'dart:convert';
import 'dart:typed_data';

import 'package:crypto/crypto.dart';

const int stepSecs = 30;
const int codeDigits = 5;

/// Karışabilecek karakterler (I, O, 0, 1) çıkarılmış alfabe; yönetim paneli anahtarları bununla üretir.
const String secretAlphabet = 'ABCDEFGHJKLMNPQRSTUVWXYZ23456789';

String normalizeSecret(String s) => s.replaceAll(RegExp(r'[^A-Za-z0-9]'), '').toUpperCase();

/// Kullanıcının yazdığı metni büyük harfe çevirir; Türkçe klavyenin İ/ı/i harflerini I yapar
/// (anahtarda I olmadığı için hata mesajında gösterilir, sessizce silinmez).
String upperInput(String s) => s
    .replaceAll('İ', 'I')
    .replaceAll('ı', 'I')
    .replaceAll('i', 'I')
    .toUpperCase()
    .replaceAll(RegExp(r'[^A-Z0-9]'), '');

/// Anahtardaki sorunu açıklar; geçerliyse null.
String? secretProblem(String s) {
  final n = upperInput(s);
  final bad = n.split('').where((c) => !secretAlphabet.contains(c)).toSet().toList()..sort();
  if (bad.isNotEmpty) {
    return 'Anahtarda şu karakter(ler) bulunmaz: ${bad.join(', ')}. '
        'Lab Kilit anahtarlarında 0 (sıfır), 1 (bir), I ve O kullanılmaz; '
        'büyük olasılıkla benzer bir harf/rakam yanlış okundu (ör. 0 yerine D veya Q, 1 yerine L). '
        'Anahtarı yönetim panelinde tekrar kontrol edin.';
  }
  if (n.length != 16) {
    return 'Anahtar 16 karakter olmalı, şu an ${n.length} karakter var.';
  }
  return null;
}

/// Anahtarı 4'lü gruplar hâlinde gösterir: ABCD-EFGH-JKLM-NPQR
String formatSecret(String s) {
  final n = normalizeSecret(s);
  final parts = <String>[];
  for (var i = 0; i < n.length; i += 4) {
    parts.add(n.substring(i, i + 4 > n.length ? n.length : i + 4));
  }
  return parts.join('-');
}

/// Anahtar geçerli mi? (16 karakter, yönetim panelinin alfabesinden)
bool isValidSecret(String s) {
  final n = normalizeSecret(s);
  return n.length == 16 && n.split('').every(secretAlphabet.contains);
}

/// QR koddan okunan anahtar. `okul` / `no` doluysa anahtar mobil buluta bağlıdır
/// (internetten sınıf kilidi; `yonetici` ise yönetim de).
typedef KeyLink = ({String name, String secret, String okul, int no, bool yonetici});

/// Okul kimliği biçimi (yönetim panelinin ürettiği base64url).
final _schoolId = RegExp(r'^[A-Za-z0-9_-]{22,64}$');

/// Yönetim panelinin gösterdiği QR kodu çözer (bkz. `common/src/totp.rs`: `key_uri`):
/// `labkilit://anahtar?ad=<öğretmen>&k=<ABCD-EFGH-JKLM-NPQR>[&o=<okul>&n=<no>[&y=1]]`.
/// Yalnızca anahtar yazılı bir QR kod da kabul edilir (ad boş döner).
/// Lab Kilit anahtarı değilse null döner.
KeyLink? parseKeyUri(String raw) {
  final text = raw.trim();
  if (text.toLowerCase().startsWith('labkilit:')) {
    final Uri uri;
    try {
      uri = Uri.parse(text);
    } catch (_) {
      return null;
    }
    final q = uri.queryParameters;
    final secret = q['k'] ?? '';
    if (!isValidSecret(secret)) return null;
    var okul = q['o'] ?? '';
    final no = int.tryParse(q['n'] ?? '') ?? 0;
    if (!_schoolId.hasMatch(okul) || no <= 0) okul = '';
    return (
      name: (q['ad'] ?? '').trim(),
      secret: formatSecret(secret),
      okul: okul,
      no: okul.isEmpty ? 0 : no,
      yonetici: okul.isNotEmpty && q['y'] == '1',
    );
  }
  if (text.length <= 24 && isValidSecret(text)) {
    return (name: '', secret: formatSecret(text), okul: '', no: 0, yonetici: false);
  }
  return null;
}

/// Anahtarın QR bağlantısı (yönetim panelindeki `key_uri` ile aynı biçim).
String keyUri(String teacher, String secret, {String okul = '', int no = 0, bool yonetici = false}) {
  var s = 'labkilit://anahtar?ad=${Uri.encodeComponent(teacher.trim())}&k=${formatSecret(secret)}';
  if (okul.isNotEmpty) {
    s += '&o=$okul&n=$no';
    if (yonetici) s += '&y=1';
  }
  return s;
}

String codeAt(String secret, int step) {
  final key = ascii.encode(normalizeSecret(secret));
  final msg = Uint8List(8);
  var v = step;
  for (var i = 7; i >= 0; i--) {
    msg[i] = v & 0xff;
    v = v >> 8;
  }
  final mac = Hmac(sha256, key).convert(msg).bytes;
  final off = mac[31] & 0x0f;
  final bin = ((mac[off] & 0x7f) << 24) | (mac[off + 1] << 16) | (mac[off + 2] << 8) | mac[off + 3];
  return (bin % 100000).toString().padLeft(codeDigits, '0');
}

int stepOf(int unixSecs) => unixSecs ~/ stepSecs;

int unixNow() => DateTime.now().millisecondsSinceEpoch ~/ 1000;

String currentCode(String secret) => codeAt(secret, stepOf(unixNow()));

/// Geçerli kodun bitmesine kalan saniye (1..30).
int secondsLeft() => stepSecs - (unixNow() % stepSecs);
