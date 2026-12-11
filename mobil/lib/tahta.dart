// Tahta QR kodu: öğrenci bilgisayarının / akıllı tahtanın kilit ekranındaki ("Kilidi Aç" paneli) QR kod
// okutulunca tahtanın adı, IP ve MAC adresi, sınıfı gelir; telefon kilidi açacak 5 haneli kodu
// gösterir ve (okul bağlantılı anahtarla) o sınıfa dosya gönderir.
//
// Biçim (common/src/tahta.rs ile aynı): labkilit://tahta?ad=..&ip=..&mac=..&g=<sınıf>&c=<kimlik>
//
// Dosya, buluta ortak anahtarla şifreli parçalar hâlinde yüklenir ve "dosya_gonder" değişikliğiyle
// bildirilir: sınıftaki bilgisayarlar doğrudan indirir (~/LabKilit/Drive/<sınıf>), yönetim paneli
// açılınca dosyayı sınıfın Google Drive klasörüne de koyar. Öğretmen anahtarı yalnızca giriş yaptığı
// (okuttuğu ya da kodunu girdiği) tahtanın sınıfına, yönetici anahtarı tüm sınıflara gönderebilir.
// Okutulan tahta bugünkü girişlere eklenir (giris.dart).

import 'dart:async';

import 'package:file_selector/file_selector.dart';
import 'package:flutter/material.dart';

import 'bulut.dart';
import 'bulut_sifre.dart';
import 'giris.dart';
import 'main.dart' show MobileKey;
import 'totp.dart';
import 'yonetim.dart' show leaveRevoked, run, toast;

class Tahta {
  const Tahta({required this.ad, required this.ip, required this.mac, required this.grup, required this.kimlik});
  final String ad;
  final String ip;
  final String mac;

  /// Sınıf (grup); yoksa boş
  final String grup;

  /// Bilgisayarın buluttaki kimliği
  final String kimlik;
}

/// Kilit ekranındaki tahta QR kodunu çözer; başka bir kodsa null.
Tahta? parseTahtaUri(String raw) {
  final u = Uri.tryParse(raw.trim());
  if (u == null || u.scheme != 'labkilit' || u.host != 'tahta') return null;
  final q = u.queryParameters;
  final ad = (q['ad'] ?? '').trim();
  if (ad.isEmpty) return null;
  return Tahta(ad: ad, ip: q['ip'] ?? '', mac: q['mac'] ?? '', grup: (q['g'] ?? '').trim(), kimlik: q['c'] ?? '');
}

String sizeText(int n) {
  if (n >= 1024 * 1024) return '${(n / (1024 * 1024)).toStringAsFixed(1)} MB';
  if (n >= 1024) return '${(n / 1024).toStringAsFixed(0)} KB';
  return '$n bayt';
}

// ---------------------------------------------------------------- Tahta ekranı

class TahtaPage extends StatefulWidget {
  const TahtaPage({super.key, required this.tahta, required this.keys});
  final Tahta tahta;
  final List<MobileKey> keys;

  @override
  State<TahtaPage> createState() => _TahtaPageState();
}

class _TahtaPageState extends State<TahtaPage> {
  Timer? _timer;

  @override
  void initState() {
    super.initState();
    _timer = Timer.periodic(const Duration(seconds: 1), (_) => setState(() {}));
    // QR okutmak tahtaya giriştir: öğretmen bugün bu sınıfı kilitleyip açabilir, dosya gönderebilir.
    final t = widget.tahta;
    Girisler.add(t.kimlik.isNotEmpty ? t.kimlik : 'ad:${t.ad}', t.grup);
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  Widget _codeCard(MobileKey k) {
    final scheme = Theme.of(context).colorScheme;
    final code = currentCode(k.secret);
    final left = secondsLeft();
    final urgent = left <= 5;
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(children: [
          Row(children: [
            const Icon(Icons.person_outline),
            const SizedBox(width: 8),
            Expanded(child: Text(k.name, style: Theme.of(context).textTheme.titleMedium)),
          ]),
          const SizedBox(height: 4),
          Text(
            code,
            style: TextStyle(
              fontSize: 52,
              fontWeight: FontWeight.bold,
              letterSpacing: 10,
              fontFeatures: const [FontFeature.tabularFigures()],
              color: urgent ? scheme.error : scheme.primary,
            ),
          ),
          const SizedBox(height: 8),
          LinearProgressIndicator(value: left / stepSecs, minHeight: 6, color: urgent ? scheme.error : scheme.primary),
          const SizedBox(height: 6),
          Text('Tahtanın kilit ekranına bu kodu yazın ($left sn)', style: Theme.of(context).textTheme.bodySmall),
          if (k.cloud) ...[
            const SizedBox(height: 12),
            SizedBox(
              width: double.infinity,
              child: FilledButton.icon(
                onPressed: () => Navigator.push(
                  context,
                  MaterialPageRoute<void>(builder: (_) => DosyaGonderPage(anahtar: k, tahta: widget.tahta)),
                ),
                icon: const Icon(Icons.upload_file),
                label: Text(widget.tahta.grup.isEmpty ? 'Dosya gönder' : '${widget.tahta.grup} sınıfına dosya gönder'),
              ),
            ),
            if (!k.yonetici && widget.tahta.grup.isEmpty)
              Padding(
                padding: const EdgeInsets.only(top: 6),
                child: Text(
                  'Bu tahtaya sınıf atanmamış. Öğretmen anahtarıyla dosya göndermek ve uzaktan kilitlemek için '
                  'yönetim panelinde tahtaya sınıf (grup) atanmalı.',
                  style: Theme.of(context).textTheme.bodySmall,
                ),
              ),
          ],
        ]),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final cloud = widget.keys.any((k) => k.cloud);
    return Scaffold(
      appBar: AppBar(title: const Text('Kilit kodu')),
      body: ListView(padding: const EdgeInsets.all(12), children: [
        if (widget.keys.isEmpty)
          const Card(
            child: Padding(
              padding: EdgeInsets.all(16),
              child: Text('Kilit açma kodu için önce yönetim panelinden aldığınız anahtarı ekleyin.'),
            ),
          ),
        for (final k in widget.keys) _codeCard(k),
        if (widget.keys.isNotEmpty && !cloud)
          const Padding(
            padding: EdgeInsets.all(12),
            child: Text(
              'Dosya göndermek için anahtarın okula bağlı olması gerekir: yönetim panelinde mobil bulut açıkken '
              'anahtarın QR kodunu yeniden okutun.',
            ),
          ),
      ]),
    );
  }
}

// ---------------------------------------------------------------- Dosya gönderme

/// Sınıflara dosya gönderir. `tahta`: okutulan tahta (sınıfı seçili gelir). `okul` ile tahta okutmadan
/// da açılır; `grup` verilirse o sınıf, verilmezse (yalnızca yönetici) tüm sınıflar seçili gelir.
/// Öğretmen anahtarı yalnızca okuttuğu tahtanın ya da verilen (giriş yaptığı) sınıfa gönderir.
class DosyaGonderPage extends StatefulWidget {
  const DosyaGonderPage({super.key, this.anahtar, this.okul, this.tahta, this.grup});
  final MobileKey? anahtar;
  final Okul? okul;
  final Tahta? tahta;
  final String? grup;

  @override
  State<DosyaGonderPage> createState() => _DosyaGonderPageState();
}

class _DosyaGonderPageState extends State<DosyaGonderPage> {
  Okul? _okul;
  String? _error;
  List<String> _groups = [];
  final Set<String> _selected = {};
  bool _all = false;

  /// Öğretmen: sınıf değiştirilemez
  bool _locked = false;
  XFile? _file;
  int _size = 0;
  double? _progress;

  @override
  void initState() {
    super.initState();
    _connect();
  }

  Future<void> _connect() async {
    try {
      var okul = widget.okul;
      if (okul == null) {
        final k = widget.anahtar!;
        okul = await Okul.connect(sid: k.okul, no: k.no, secret: k.secret);
      }
      final groups = <String>{};
      final pcs = await okul.computers();
      for (final p in pcs) {
        if (p.grup.trim().isNotEmpty) groups.add(p.grup.trim());
      }
      if (!okul.admin) {
        // Öğretmen: yalnızca okutulan tahtanın (güncel) sınıfı ya da giriş yapılan sınıf.
        final t = widget.tahta;
        var g = (widget.grup ?? '').trim();
        if (t != null) {
          final pc = pcs.where((p) => p.id == t.kimlik).firstOrNull;
          g = (pc?.grup ?? t.grup).trim();
        } else if (g.isNotEmpty && !(await teacherGroups(okul.teacher, pcs)).contains(g)) {
          g = '';
        }
        if (g.isEmpty) {
          throw BulutHatasi(t != null
              ? 'Bu tahtaya sınıf atanmamış. Öğretmen anahtarıyla dosya göndermek için yönetim panelinde tahtaya sınıf (grup) atanmalı.'
              : 'Öğretmen anahtarıyla yalnızca bugün giriş yaptığınız (kodunuzu girdiğiniz ya da QR kodunu okuttuğunuz) tahtanın sınıfına dosya gönderebilirsiniz.');
        }
        if (!mounted) return;
        setState(() {
          _okul = okul;
          _groups = [g];
          _selected.add(g);
          _locked = true;
        });
        return;
      }
      if (okul.admin) {
        try {
          final st = await okul.adminState();
          for (final g in (st?['gruplar'] as List? ?? [])) {
            if ('$g'.trim().isNotEmpty) groups.add('$g'.trim());
          }
        } catch (_) {}
      }
      final pre = (widget.tahta?.grup ?? widget.grup ?? '').trim();
      if (pre.isNotEmpty) groups.add(pre);
      if (!mounted) return;
      setState(() {
        _okul = okul;
        _groups = groups.toList()..sort((a, b) => a.toLowerCase().compareTo(b.toLowerCase()));
        if (pre.isNotEmpty) {
          _selected.add(pre);
        } else if (okul!.admin && widget.tahta == null) {
          _all = true;
        }
      });
    } on AnahtarGecersiz catch (e) {
      if (mounted) leaveRevoked(context, e);
    } catch (e) {
      if (mounted) setState(() => _error = '$e');
    }
  }

  Future<void> _pick() async {
    final f = await openFile();
    if (f == null) return;
    final n = await f.length();
    if (n == 0) {
      if (mounted) toast(context, 'Dosya boş.');
      return;
    }
    if (n > maxUpload) {
      if (mounted) toast(context, 'Dosya en fazla ${maxUpload ~/ (1024 * 1024)} MB olabilir (seçilen: ${sizeText(n)}).');
      return;
    }
    setState(() {
      _file = f;
      _size = n;
    });
  }

  Future<void> _send() async {
    final okul = _okul;
    final f = _file;
    if (okul == null || f == null) return;
    final gruplar = _all ? <String>[] : (_selected.toList()..sort());
    if (!_all && gruplar.isEmpty) {
      toast(context, 'En az bir sınıf seçin.');
      return;
    }
    final target = _all ? 'tüm sınıflar' : gruplar.join(', ');
    final ok = await run(context, () async {
      final data = await f.readAsBytes();
      if (data.length != _size || data.length > maxUpload) throw 'Dosya okunamadı.';
      setState(() => _progress = 0);
      final upload = await okul.upload(data, (p) {
        if (mounted) setState(() => _progress = p);
      });
      await okul.change({
        'tur': 'dosya_gonder',
        'ad': f.name,
        'boyut': data.length,
        'gruplar': gruplar,
        'yukleme': upload,
        'parca': (data.length + partSize - 1) ~/ partSize,
        'ozet': sha256Hex(data),
        if (widget.tahta != null) 'tahta': widget.tahta!.ad,
      });
    }, done: '${f.name} gönderildi ($target). Açık bilgisayarlar birkaç saniyede alır.');
    if (!mounted) return;
    setState(() => _progress = null);
    if (ok) Navigator.pop(context);
  }

  @override
  Widget build(BuildContext context) {
    final okul = _okul;
    final busy = _progress != null;
    return Scaffold(
      appBar: AppBar(title: const Text('Dosya gönder')),
      body: okul == null
          ? Center(
              child: _error == null
                  ? const CircularProgressIndicator()
                  : Padding(padding: const EdgeInsets.all(24), child: Text(_error!, textAlign: TextAlign.center)),
            )
          : ListView(padding: const EdgeInsets.all(12), children: [
              Card(
                child: ListTile(
                  leading: const Icon(Icons.attach_file),
                  title: Text(_file?.name ?? 'Dosya seçin'),
                  subtitle: Text(_file == null ? 'En fazla ${maxUpload ~/ (1024 * 1024)} MB; her tür dosya' : sizeText(_size)),
                  trailing: OutlinedButton(onPressed: busy ? null : _pick, child: Text(_file == null ? 'Seç' : 'Değiştir')),
                ),
              ),
              const SizedBox(height: 8),
              const Padding(
                padding: EdgeInsets.symmetric(horizontal: 4),
                child: Text('Gönderilecek sınıflar', style: TextStyle(fontWeight: FontWeight.bold)),
              ),
              if (okul.admin)
                SwitchListTile(
                  title: const Text('Tüm sınıflar (tüm bilgisayarlar)'),
                  value: _all,
                  onChanged: busy ? null : (v) => setState(() => _all = v),
                ),
              if (!_all)
                Padding(
                  padding: const EdgeInsets.all(4),
                  child: _groups.isEmpty
                      ? const Text('Sınıf bulunamadı: bilgisayarlara yönetim panelinde sınıf (grup) atanmalı.')
                      : Wrap(spacing: 8, runSpacing: 4, children: [
                          for (final g in _groups)
                            FilterChip(
                              label: Text(g),
                              selected: _selected.contains(g),
                              onSelected: busy || _locked
                                  ? null
                                  : (v) => setState(() {
                                        if (v) {
                                          _selected.add(g);
                                        } else {
                                          _selected.remove(g);
                                        }
                                      }),
                            ),
                        ]),
                ),
              const SizedBox(height: 8),
              const Padding(
                padding: EdgeInsets.symmetric(horizontal: 4),
                child: Text(
                  'Dosya, seçilen sınıflardaki bilgisayarlarda LabKilit/Drive/<sınıf> klasörüne iner. Yönetim paneli '
                  'açılınca sınıfın Google Drive klasörüne de konur; o sırada kapalı olan bilgisayarlar da alır.',
                  style: TextStyle(fontSize: 12),
                ),
              ),
              const SizedBox(height: 16),
              if (busy) ...[
                LinearProgressIndicator(value: _progress),
                const SizedBox(height: 8),
                Text('Yükleniyor… %${((_progress ?? 0) * 100).round()}', textAlign: TextAlign.center),
              ] else
                FilledButton.icon(
                  onPressed: _file == null ? null : _send,
                  icon: const Icon(Icons.send),
                  label: const Text('Gönder'),
                ),
            ]),
    );
  }
}
