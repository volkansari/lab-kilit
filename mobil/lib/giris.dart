// Öğretmenin "giriş yaptığı" tahtalar: bugün kilit kodunu girdiği (bilgisayarın durumunda kilidi
// açan olarak öğretmenin adı görünür) ya da kilit ekranındaki QR kodunu okuttuğu bilgisayarlar.
//
// Öğretmen anahtarı (yönetici olmayan) uzaktan yalnızca bu bilgisayarların sınıflarını kilitler /
// açar ve yalnızca o sınıflara dosya gönderir. Liste telefonda tutulur ve gün değişince sıfırlanır.
// Öğrenci bilgisayarları da öğretmen anahtarından gelen "tüm bilgisayarlar" komutlarını ve birden
// çok sınıfa dosya gönderimini reddeder (common/src/bulut.rs: teacher_allowed).

import 'dart:convert';

import 'package:shared_preferences/shared_preferences.dart';

import 'bulut.dart';

class Girisler {
  static const _key = 'tahta_girisleri';

  static String _today() {
    final d = DateTime.now();
    return '${d.year}-${d.month}-${d.day}';
  }

  /// Bugünkü girişler: bilgisayar kimliği -> giriş anındaki sınıfı.
  static Future<Map<String, String>> load() async {
    final p = await SharedPreferences.getInstance();
    try {
      final j = jsonDecode(p.getString(_key) ?? '{}') as Map<String, dynamic>;
      if (j['gun'] != _today()) return {};
      return (j['tahtalar'] as Map<String, dynamic>? ?? {}).map((k, v) => MapEntry(k, '$v'));
    } catch (_) {
      return {};
    }
  }

  static Future<void> _save(Map<String, String> v) async {
    final p = await SharedPreferences.getInstance();
    await p.setString(_key, jsonEncode({'gun': _today(), 'tahtalar': v}));
  }

  /// Tahtaya giriş kaydeder (QR okutma ya da kodla kilit açma).
  static Future<void> add(String kimlik, String grup) async {
    if (kimlik.isEmpty) return;
    final v = await load();
    if (v[kimlik] == grup) return;
    v[kimlik] = grup;
    await _save(v);
  }
}

/// Bilgisayarın kilidini bu öğretmen mi açtı (kodla ya da telefondan)?
bool unlockedBy(Bilgisayar p, String teacher) {
  final a = p.acan;
  final t = teacher.trim();
  if (a == null || t.isEmpty) return false;
  return a == '$t (mobil kod)' || a == '$t (mobil kod, çevrimdışı)' || a == '$t (telefon)';
}

/// Öğretmenin bugün giriş yaptığı sınıflar. Kilidini öğretmenin açtığı bilgisayarlar girişlere eklenir
/// (sonradan kilitlense de sınıf gün boyunca listede kalır). Sınıfı olmayan bilgisayarlar sayılmaz:
/// komut ya da dosya sınıfa gider, sınıfsız bir tahta için tüm sınıfsız bilgisayarlara giderdi.
Future<Set<String>> teacherGroups(String teacher, List<Bilgisayar> pcs) async {
  final girisler = await Girisler.load();
  for (final p in pcs) {
    if (unlockedBy(p, teacher) && girisler[p.id] != p.grup) {
      girisler[p.id] = p.grup;
      await Girisler.add(p.id, p.grup);
    }
  }
  final byId = {for (final p in pcs) p.id: p};
  final out = <String>{};
  girisler.forEach((id, grup) {
    // Bilgisayarın sınıfı sonradan değiştiyse güncel sınıfı geçerlidir.
    final g = (byId[id]?.grup ?? grup).trim();
    if (g.isNotEmpty) out.add(g);
  });
  return out;
}
