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
