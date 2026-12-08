// Mobil bulut: Firebase Realtime Database (REST) üzerinden öğrenci bilgisayarlarına komut ve
// değişiklik gönderme. Yönetim panelinin açık olması gerekmez; bilgisayarlar kayıtları kendileri
// dinler ve Lab Kilit servisi telefonun anahtarıyla doğrular. Ayrıntılar: `common/src/bulut.rs`.

import 'dart:convert';

import 'package:http/http.dart' as http;
import 'package:shared_preferences/shared_preferences.dart';

import 'bulut_sifre.dart';
import 'totp.dart';

const databaseUrl = 'https://labkilit-bulut-default-rtdb.europe-west1.firebasedatabase.app';
const onlineSecs = 7 * 60;
const partSize = 512 * 1024;
const maxUpload = 25 * 1024 * 1024;

class BulutHatasi implements Exception {
  BulutHatasi(this.message);
  final String message;
  @override
  String toString() => message;
}

/// Anahtar yönetim panelinde silinmiş (ya da telefondan eklenip henüz etkinleşmemiş).
class AnahtarGecersiz extends BulutHatasi {
  AnahtarGecersiz()
      : super('Bu anahtar yönetim panelinde silinmiş ya da henüz etkinleşmemiş. Sınıflara erişemez ve komut '
            'gönderemezsiniz. (Telefondan yeni eklenen anahtarlar yönetim paneli bir kez açılınca etkinleşir.)');
}

/// Bir okulun düğümüne REST erişimi (`okullar/{sid}`).
class Rtdb {
  Rtdb(this.sid);
  final String sid;
  final _client = http.Client();

  Uri _uri(String path, [Map<String, String>? q]) => Uri.parse('$databaseUrl/okullar/$sid/$path.json').replace(queryParameters: q);

  Never _fail(http.Response r) {
    String msg = r.body;
    try {
      msg = (jsonDecode(r.body) as Map)['error']?.toString() ?? msg;
    } catch (_) {}
    throw BulutHatasi('Firebase ${r.statusCode}: $msg');
  }

  Future<http.Response> _run(Future<http.Response> f) async {
    try {
      return await f.timeout(const Duration(seconds: 60));
    } catch (e) {
      throw BulutHatasi('İnternet bağlantısı kurulamadı ($e)');
    }
  }

  Future<dynamic> get(String path, {bool shallow = false}) async {
    final r = await _run(_client.get(_uri(path, shallow ? {'shallow': 'true'} : null)));
    if (r.statusCode != 200) _fail(r);
    return jsonDecode(r.body);
  }

  Future<void> put(String path, Object? value) async {
    final r = await _run(_client.put(_uri(path, {'print': 'silent'}), body: jsonEncode(value)));
    if (r.statusCode != 200 && r.statusCode != 204) _fail(r);
  }

  Future<void> delete(String path) async {
    final r = await _run(_client.delete(_uri(path, {'print': 'silent'})));
    if (r.statusCode != 200 && r.statusCode != 204) _fail(r);
  }
}

/// Bir öğrenci bilgisayarının son bildirdiği durum.
class Bilgisayar {
  Bilgisayar(this.id, Map j)
      : ad = j['ad']?.toString() ?? '',
        grup = j['grup']?.toString() ?? '',
        kilitli = j['kilitli'] == true,
        acan = j['acan']?.toString(),
        surum = j['surum']?.toString() ?? '',
        nics = (j['nics'] as List? ?? []).whereType<Map>().toList(),
        t = (j['t'] as num?)?.toInt() ?? 0;
  final String id;
  final String ad;
  final String grup;
  final bool kilitli;
  final String? acan;
  final String surum;
  final List<Map> nics;
  final int t;

  bool get online => (unixNow() - t).abs() <= onlineSecs;
  List<String> get macs => nics.map((n) => n['mac']?.toString() ?? '').where((m) => m.isNotEmpty).toList();
}

/// Telefondaki bir anahtarın okul bağlantısı.
class Okul {
  Okul._(this.db, this.no, this.own, this.kt, this.ka, this.admin, this.teacher);
  final Rtdb db;
  final String no;
  final List<int> own;
  final List<int> kt;
  final List<int>? ka;
  final bool admin;
  final String teacher;

  String get sid => db.sid;

  /// Anahtarın ortak anahtar kaydını okur (`anahtarlar/{no}`).
  static Future<Okul> connect({required String sid, required int no, required String secret}) async {
    final db = Rtdb(sid);
    final own = keyFromSecret(secret);
    final j = await _keyRecord(db, '$no', own);
    final a = j['a'] as String?;
    return Okul._(db, '$no', own, decodeKey(j['t'] as String), a == null ? null : decodeKey(a), j['y'] == true, j['ad']?.toString() ?? '');
  }

  /// Anahtarın kaydı (`anahtarlar/{no}`). Panel anahtarı silince kayıt da silinir: `AnahtarGecersiz`.
  static Future<Map> _keyRecord(Rtdb db, String no, List<int> own) async {
    final rec = Kayit.fromJson(await db.get('anahtarlar/$no'));
    if (rec == null) throw AnahtarGecersiz();
    try {
      return await rec.open(own, aad('anahtar', db.sid, no)) as Map;
    } catch (_) {
      throw AnahtarGecersiz();
    }
  }

  /// Anahtar hâlâ geçerli mi (her komut ve değişiklikten önce)? Değilse `AnahtarGecersiz`.
  Future<void> ensureValid() => _keyRecord(db, no, own);

  /// Bilgisayarların durumları (okunamayan kayıtlar atlanır).
  Future<List<Bilgisayar>> computers() async {
    final raw = await db.get('bilgisayarlar');
    if (raw is! Map) return [];
    final out = <Bilgisayar>[];
    for (final e in raw.entries) {
      final rec = Kayit.fromJson(e.value);
      if (rec == null) continue;
      try {
        out.add(Bilgisayar(e.key as String, await rec.open(kt, aad('bilgisayar', sid, e.key as String)) as Map));
      } catch (_) {}
    }
    out.sort((a, b) => a.ad.toLowerCase().compareTo(b.ad.toLowerCase()));
    return out;
  }

  /// Yönetim panelinin son yazdığı durum (ayarlar, listeler); panel hiç açılmadıysa null.
  Future<Map<String, dynamic>?> adminState() async {
    if (ka == null) return null;
    final rec = Kayit.fromJson(await db.get('durum/yonetici'));
    if (rec == null) return null;
    return (await rec.open(ka!, aad('durum', sid, 'yonetici'))) as Map<String, dynamic>;
  }

  /// Anlık komut (kilitle, kilidi aç, mesaj, zil, güç, uyandır). Açık bilgisayarlar birkaç saniyede uygular.
  Future<void> command(Map<String, dynamic> komut) async {
    await ensureValid();
    final id = newRecordId();
    final rec = await Kayit.seal(no, own, aad('komut', sid, id), {'t': unixNow(), 'komut': komut});
    await db.put('olay/komutlar/$id', rec.toJson());
    _cleanCommands();
  }

  /// Eski komutları siler (yalnızca birkaç dakika geçerlidirler).
  Future<void> _cleanCommands() async {
    try {
      final keys = await db.get('olay/komutlar', shallow: true);
      if (keys is! Map) return;
      final limit = DateTime.now().millisecondsSinceEpoch - 10 * 60 * 1000;
      for (final id in keys.keys.cast<String>()) {
        final t = id.length >= 13 ? int.tryParse(id.substring(0, 13)) : null;
        if (t != null && t < limit) await db.delete('olay/komutlar/$id');
      }
    } catch (_) {}
  }

  /// Kalıcı değişiklik (yalnızca yönetici). Kimliği döner.
  Future<String> change(Map<String, dynamic> islem) async {
    await ensureValid();
    final id = newRecordId();
    final rec = await Kayit.seal(no, own, aad('islem', sid, id), {'t': unixNow(), 'islem': islem});
    await db.put('olay/islemler/$id', rec.toJson());
    await Bekleyen.add(sid, id, islem);
    return id;
  }

  /// Dosyayı ortak anahtarla şifreli parçalar hâlinde yükler; yükleme kimliğini döner.
  Future<String> upload(List<int> data, void Function(double) progress) async {
    await ensureValid();
    final upload = newRecordId();
    final parts = (data.length + partSize - 1) ~/ partSize;
    for (var i = 0; i < parts; i++) {
      final end = (i + 1) * partSize > data.length ? data.length : (i + 1) * partSize;
      final rec = await Kayit.sealBytes('', kt, aad('parca', sid, '$upload-$i'), data.sublist(i * partSize, end));
      await db.put('parcalar/$upload/$i', rec.toJson());
      progress((i + 1) / parts);
    }
    return upload;
  }
}

/// Telefonun gönderdiği, panelin henüz uygulamadığı değişiklikler (görünümde panelin durumuna eklenir).
class Bekleyen {
  static String _key(String sid) => 'bekleyen_$sid';

  static Future<List<Map<String, dynamic>>> load(String sid) async {
    final p = await SharedPreferences.getInstance();
    try {
      return (jsonDecode(p.getString(_key(sid)) ?? '[]') as List).cast<Map<String, dynamic>>();
    } catch (_) {
      return [];
    }
  }

  static Future<void> add(String sid, String id, Map<String, dynamic> islem) async {
    final v = await load(sid);
    v.add({'id': id, 'islem': islem});
    final p = await SharedPreferences.getInstance();
    await p.setString(_key(sid), jsonEncode(v));
  }

  /// Panelin uyguladıkları (`son` ve öncesi) ve 30 günden eskiler atılır.
  static Future<List<Map<String, dynamic>>> prune(String sid, String son) async {
    final limit = DateTime.now().millisecondsSinceEpoch - 30 * 24 * 3600 * 1000;
    final v = (await load(sid)).where((e) {
      final id = e['id'] as String;
      final t = int.tryParse(id.length >= 13 ? id.substring(0, 13) : '') ?? 0;
      return id.compareTo(son) > 0 && t > limit;
    }).toList();
    final p = await SharedPreferences.getInstance();
    await p.setString(_key(sid), jsonEncode(v));
    return v;
  }
}

/// Bekleyen değişiklikleri panelin durumuna uygular (panel kodundaki `apply_islem` ile aynı mantık).
Map<String, dynamic> applyPending(Map<String, dynamic> state, List<Map<String, dynamic>> pending) {
  final s = jsonDecode(jsonEncode(state)) as Map<String, dynamic>;
  List<dynamic> list(String k) => (s[k] ??= <dynamic>[]) as List<dynamic>;
  for (final p in pending) {
    final i = p['islem'] as Map<String, dynamic>;
    switch (i['tur']) {
      case 'okul':
        s['okul_bilgi'] = i['okul'];
      case 'ders_saatleri':
        s['dersler'] = i['dersler'];
      case 'ayarlar':
        s['ayarlar'] = i['ayarlar'];
      case 'gruplar':
        s['gruplar'] = i['gruplar'];
      case 'duyuru_ekle':
        list('duyurular')
          ..removeWhere((a) => a['id'] == i['duyuru']['id'])
          ..add(i['duyuru']);
      case 'duyuru_sil':
        list('duyurular').removeWhere((a) => a['id'] == i['no']);
      case 'bildirim_ekle':
        list('bildirimler')
          ..removeWhere((a) => a['id'] == i['bildirim']['id'])
          ..add(i['bildirim']);
      case 'bildirim_sil':
        list('bildirimler').removeWhere((a) => a['id'] == i['no']);
      case 'medya_ekle':
        list('medya')
          ..removeWhere((a) => a['id'] == i['medya']['id'])
          ..add({...i['medya'] as Map, 'bekliyor': true});
      case 'medya_duzenle':
        for (final m in list('medya')) {
          if (m['id'] != i['no']) continue;
          if (i['etkin'] != null) m['enabled'] = i['etkin'];
          if (i['sure'] != null) m['seconds'] = i['sure'];
          if (i['gruplar'] != null) m['groups'] = i['gruplar'];
        }
      case 'medya_sil':
        list('medya').removeWhere((a) => a['id'] == i['no']);
      case 'anahtar_ekle':
        list('anahtarlar').add({
          'no': i['no'],
          'ad': i['ogretmen'],
          'tur': i['yonetici'] == true ? 'Mobil kod (yönetici)' : 'Mobil kod (öğretmen)',
          'mobil': true,
          'yonetici': i['yonetici'],
          'olusturma': '',
          'bekliyor': true,
        });
      case 'anahtar_sil':
        list('anahtarlar').removeWhere((a) => a['no'] == i['no']);
    }
  }
  return s;
}
