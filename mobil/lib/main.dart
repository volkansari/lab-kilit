// Lab Kilit Mobil
//
// Öğretmene yönetim panelinde verilen mobil anahtar (ör. ABCD-EFGH-JKLM-NPQR) bir kez
// girilir ya da paneldeki QR kodu okutulur; uygulama her 30 saniyede değişen 5 haneli kilit açma kodunu gösterir.
// Kod, öğrenci bilgisayarındaki kilit ekranına yazılır. Kod üretmek için internet gerekmez
// (kamera yalnızca QR okutmada açılır); telefonun saati doğru olmalıdır.
//
// Panelde mobil köprü açıksa QR kod okul bilgisini de taşır: öğretmen internet üzerinden istediği
// sınıfı kilitler / açar; yönetici anahtarı duyuru, bildirim, kilit ekranı medyası, ayarlar ve
// anahtarları da yönetir (bkz. bulut.dart, yonetim.dart). Yönetim panelinin açık olması gerekmez.
//
// Kilit ekranındaki tahta QR kodu okutulunca tahtanın adı, IP / MAC adresi ve sınıfı gösterilir,
// kilidi açacak kod üretilir ve o sınıfa dosya gönderilebilir (bkz. tahta.dart).
//
// Web sürümü (Firebase Hosting) aynı koddan `flutter build web` ile derlenir. Anahtarlar yalnızca
// telefonun tarayıcısında (localStorage) saklanır, sunucuya gönderilmez; sayfa bir kez açıldıktan
// sonra çevrimdışı da çalışır (web/sw.js).

import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:image_picker/image_picker.dart';
import 'package:mobile_scanner/mobile_scanner.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'qr_resim.dart';
import 'tahta.dart';
import 'totp.dart';
import 'yonetim.dart';

void main() => runApp(const LabKilitApp());

/// Sürüm, derlemede `--dart-define=APP_VERSION=x.y.z` ile verilir.
const String appVersion = String.fromEnvironment('APP_VERSION', defaultValue: '1.14.0');

void showAboutPage(BuildContext context) {
  Navigator.push(context, MaterialPageRoute<void>(builder: (_) => const AboutPage()));
}

class AboutPage extends StatelessWidget {
  const AboutPage({super.key});

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context).textTheme;
    return Scaffold(
      appBar: AppBar(title: const Text('Hakkında')),
      body: ListView(
        padding: const EdgeInsets.all(24),
        children: [
          Center(child: Image.asset('assets/ikon/lab-kilit-256.png', width: 112, height: 112)),
          const SizedBox(height: 12),
          Text('Lab Kilit Mobil', style: t.headlineSmall, textAlign: TextAlign.center),
          Text('Sürüm $appVersion', style: t.bodyMedium, textAlign: TextAlign.center),
          const SizedBox(height: 24),
          const Text(
            'Öğretmene yönetim panelinde verilen mobil anahtarla her 30 saniyede değişen '
            '5 haneli kilit açma kodunu üretir. Kod telefonda üretilir, internet bağlantısı gerekmez; '
            'telefonun saatinin doğru olması yeterlidir.',
            textAlign: TextAlign.center,
          ),
          if (kIsWeb) ...[
            const SizedBox(height: 16),
            const Text(
              'Web sürümü: anahtarlar yalnızca bu tarayıcıda saklanır, hiçbir sunucuya gönderilmez. '
              'Tarayıcı verilerini silerseniz anahtarları yeniden eklemeniz gerekir. '
              'Sayfayı "Ana ekrana ekle" ile uygulama gibi kullanabilirsiniz; bir kez açıldıktan sonra çevrimdışı da çalışır.',
              textAlign: TextAlign.center,
            ),
          ],
          const SizedBox(height: 32),
          const Text('Volkan Sarı tarafından yapay zekâ desteğiyle geliştirildi.', textAlign: TextAlign.center),
          const SizedBox(height: 4),
          const Text('MIT lisansıyla dağıtılır.', textAlign: TextAlign.center),
        ],
      ),
    );
  }
}

class LabKilitApp extends StatelessWidget {
  const LabKilitApp({super.key});

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'Lab Kilit Mobil',
      debugShowCheckedModeBanner: false,
      theme: ThemeData(colorSchemeSeed: const Color(0xFF123460), useMaterial3: true),
      darkTheme: ThemeData(colorSchemeSeed: const Color(0xFF123460), brightness: Brightness.dark, useMaterial3: true),
      home: const HomePage(),
    );
  }
}

/// Telefonda kayıtlı bir mobil anahtar. `okul` doluysa mobil buluta bağlıdır.
class MobileKey {
  MobileKey(this.name, this.secret, {this.okul = '', this.no = 0, this.yonetici = false});
  final String name;
  final String secret;
  final String okul;
  final int no;
  final bool yonetici;

  bool get cloud => okul.isNotEmpty && no > 0;

  static MobileKey fromLink(KeyLink k, String name) => MobileKey(name, k.secret, okul: k.okul, no: k.no, yonetici: k.yonetici);

  Map<String, Object> toJson() => {'ad': name, 'anahtar': secret, if (cloud) ...{'okul': okul, 'no': no, 'yonetici': yonetici}};
  static MobileKey fromJson(Map<String, dynamic> j) => MobileKey(
        j['ad'] as String? ?? '',
        j['anahtar'] as String? ?? '',
        okul: j['okul'] as String? ?? '',
        no: (j['no'] as num?)?.toInt() ?? 0,
        yonetici: j['yonetici'] == true,
      );
}

class KeyStore {
  static const _prefsKey = 'anahtarlar';

  static Future<List<MobileKey>> load() async {
    final p = await SharedPreferences.getInstance();
    final raw = p.getString(_prefsKey);
    if (raw == null) return [];
    try {
      return (jsonDecode(raw) as List).map((e) => MobileKey.fromJson(e as Map<String, dynamic>)).toList();
    } catch (_) {
      return [];
    }
  }

  static Future<void> save(List<MobileKey> keys) async {
    final p = await SharedPreferences.getInstance();
    await p.setString(_prefsKey, jsonEncode(keys.map((k) => k.toJson()).toList()));
  }
}

class HomePage extends StatefulWidget {
  const HomePage({super.key});

  @override
  State<HomePage> createState() => _HomePageState();
}

class _HomePageState extends State<HomePage> {
  List<MobileKey> _keys = [];
  bool _loading = true;
  Timer? _timer;

  @override
  void initState() {
    super.initState();
    KeyStore.load().then((k) => setState(() {
          _keys = k;
          _loading = false;
        }));
    // Kod ve geri sayım her saniye yenilenir.
    _timer = Timer.periodic(const Duration(seconds: 1), (_) => setState(() {}));
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  Future<void> _addKey() async {
    final k = await showDialog<MobileKey>(context: context, builder: (_) => const AddKeyDialog());
    if (k == null || !mounted) return;
    final same = normalizeSecret(k.secret);
    final i = _keys.indexWhere((e) => normalizeSecret(e.secret) == same);
    if (i >= 0 && k.cloud && !_keys[i].cloud) {
      // Aynı anahtarın okul bilgili (yeni) QR kodu okutuldu: internet özellikleri açılır.
      setState(() => _keys[i] = MobileKey(_keys[i].name, _keys[i].secret, okul: k.okul, no: k.no, yonetici: k.yonetici));
      await KeyStore.save(_keys);
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text('"${_keys[i].name}" anahtarı okula bağlandı')),
      );
      return;
    }
    if (i >= 0) {
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text('Bu anahtar zaten kayıtlı: "${_keys[i].name}"')),
      );
      return;
    }
    setState(() => _keys.add(k));
    await KeyStore.save(_keys);
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(content: Text('"${k.name}" anahtarı kaydedildi'), duration: const Duration(seconds: 2)),
    );
  }

  /// Kilit ekranındaki tahta QR kodunu okutur: tahta bilgisi, kod ve dosya gönderme.
  Future<void> _scanBoard() async {
    final t = await Navigator.push<Tahta>(
      context,
      MaterialPageRoute(
        builder: (_) => const ScanPage<Tahta>(
          parse: parseTahtaUri,
          title: 'Tahtayı okut',
          help: 'Tahtanın kilit ekranında "Kilidi Aç" düğmesine basın; açılan paneldeki QR kodu çerçeveye alın.',
          wrong: 'Bu bir Lab Kilit tahta kodu değil. Kilit ekranında "Kilidi Aç" panelindeki QR kodu okutun.',
        ),
      ),
    );
    if (t == null || !mounted) return;
    await Navigator.push(context, MaterialPageRoute<void>(builder: (_) => TahtaPage(tahta: t, keys: _keys)));
  }

  Future<void> _deleteKey(int i) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (c) => AlertDialog(
        title: const Text('Anahtarı sil'),
        content: Text('"${_keys[i].name}" anahtarı bu telefondan silinsin mi?'),
        actions: [
          TextButton(onPressed: () => Navigator.pop(c, false), child: const Text('Vazgeç')),
          FilledButton(onPressed: () => Navigator.pop(c, true), child: const Text('Sil')),
        ],
      ),
    );
    if (ok != true) return;
    setState(() => _keys.removeAt(i));
    await KeyStore.save(_keys);
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: const Text('Lab Kilit Mobil'),
        actions: [
          IconButton(
            tooltip: 'Tahtayı okut (kod ve dosya gönderme)',
            icon: const Icon(Icons.qr_code_scanner),
            onPressed: _scanBoard,
          ),
          IconButton(
            tooltip: 'Hakkında',
            icon: const Icon(Icons.info_outline),
            onPressed: () => showAboutPage(context),
          ),
        ],
      ),
      floatingActionButton: FloatingActionButton.extended(
        onPressed: _addKey,
        icon: const Icon(Icons.add),
        label: const Text('Anahtar ekle'),
      ),
      body: _loading
          ? const Center(child: CircularProgressIndicator())
          : _keys.isEmpty
              ? const _EmptyState()
              : ListView.builder(
                  padding: const EdgeInsets.fromLTRB(16, 16, 16, 96),
                  itemCount: _keys.length,
                  itemBuilder: (c, i) => CodeCard(
                    item: _keys[i],
                    onDelete: () => _deleteKey(i),
                    onCloud: () => Navigator.push(context, MaterialPageRoute<void>(builder: (_) => OkulPage(anahtar: _keys[i]))),
                  ),
                ),
    );
  }
}

class _EmptyState extends StatelessWidget {
  const _EmptyState();

  @override
  Widget build(BuildContext context) {
    return const Center(
      child: Padding(
        padding: EdgeInsets.all(32),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(Icons.lock_clock, size: 72),
            SizedBox(height: 16),
            Text('Henüz anahtar yok', style: TextStyle(fontSize: 20, fontWeight: FontWeight.bold)),
            SizedBox(height: 8),
            Text(
              '"Anahtar ekle" ile yönetim panelindeki QR kodu okutun ya da size verilen '
              'anahtarı (ör. ABCD-EFGH-JKLM-NPQR) elle girin.',
              textAlign: TextAlign.center,
            ),
          ],
        ),
      ),
    );
  }
}

/// Bir anahtarın güncel kodunu ve geri sayımı gösteren kart.
class CodeCard extends StatelessWidget {
  const CodeCard({super.key, required this.item, required this.onDelete, required this.onCloud});
  final MobileKey item;
  final VoidCallback onDelete;
  final VoidCallback onCloud;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final code = currentCode(item.secret);
    final left = secondsLeft();
    final next = codeAt(item.secret, stepOf(unixNow()) + 1);
    final urgent = left <= 5;
    return Card(
      margin: const EdgeInsets.only(bottom: 16),
      child: InkWell(
        borderRadius: BorderRadius.circular(12),
        onTap: () {
          Clipboard.setData(ClipboardData(text: code));
          ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Kod kopyalandı'), duration: Duration(seconds: 1)));
        },
        onLongPress: onDelete,
        child: Padding(
          padding: const EdgeInsets.all(20),
          child: Column(
            children: [
              Row(
                children: [
                  const Icon(Icons.person_outline),
                  const SizedBox(width: 8),
                  Expanded(child: Text(item.name, style: Theme.of(context).textTheme.titleMedium)),
                  IconButton(onPressed: onDelete, icon: const Icon(Icons.delete_outline), tooltip: 'Sil'),
                ],
              ),
              const SizedBox(height: 8),
              Text(
                code,
                style: TextStyle(
                  fontSize: 64,
                  fontWeight: FontWeight.bold,
                  letterSpacing: 12,
                  fontFeatures: const [FontFeature.tabularFigures()],
                  color: urgent ? scheme.error : scheme.primary,
                ),
              ),
              const SizedBox(height: 12),
              ClipRRect(
                borderRadius: BorderRadius.circular(4),
                child: LinearProgressIndicator(
                  value: left / stepSecs,
                  minHeight: 8,
                  color: urgent ? scheme.error : scheme.primary,
                ),
              ),
              const SizedBox(height: 8),
              Text(
                urgent ? '$left sn kaldı — sonraki kod: $next' : 'Kod $left saniye sonra değişecek',
                style: Theme.of(context).textTheme.bodySmall,
              ),
              if (item.cloud) ...[
                const SizedBox(height: 12),
                SizedBox(
                  width: double.infinity,
                  child: FilledButton.tonalIcon(
                    onPressed: onCloud,
                    icon: Icon(item.yonetici ? Icons.admin_panel_settings_outlined : Icons.meeting_room_outlined),
                    label: Text(item.yonetici ? 'Sınıflar ve yönetim' : 'Sınıflarım (kilitle / aç)'),
                  ),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}

class AddKeyDialog extends StatefulWidget {
  const AddKeyDialog({super.key});

  @override
  State<AddKeyDialog> createState() => _AddKeyDialogState();
}

class _AddKeyDialogState extends State<AddKeyDialog> {
  final _name = TextEditingController();
  final _secret = TextEditingController();
  String? _error;

  /// QR kod resmi çözülüyor
  bool _reading = false;

  @override
  void dispose() {
    _name.dispose();
    _secret.dispose();
    super.dispose();
  }

  void _save() {
    final secret = upperInput(_secret.text);
    final problem = secretProblem(secret);
    if (problem != null) {
      setState(() => _error = problem);
      return;
    }
    // Ad isteğe bağlıdır; boş bırakılırsa varsayılan ad kullanılır.
    final name = _name.text.trim().isEmpty ? 'Lab Kilit' : _name.text.trim();
    Navigator.pop(context, MobileKey(name, formatSecret(secret)));
  }

  /// QR kodu okutur; geçerli bir anahtar okunursa sorulmadan kaydedilir.
  Future<void> _scan() async {
    final k = await Navigator.push<KeyLink>(
      context,
      MaterialPageRoute(
        builder: (_) => const ScanPage<KeyLink>(
          parse: parseKeyUri,
          help: 'Yönetim panelinde Anahtarlar → Kayıtlı Anahtarlar → "QR kodu göster" ile açılan kodu '
              'çerçeveye alın. Anahtar okununca kendiliğinden kaydedilir.',
          wrong: 'Bu bir Lab Kilit anahtarı değil. Yönetim panelindeki QR kodu okutun.',
        ),
      ),
    );
    if (k == null || !mounted) return;
    // Ad önce QR koddan (öğretmen adı), yoksa elle yazılandan alınır.
    final typed = _name.text.trim();
    final name = k.name.isNotEmpty ? k.name : (typed.isNotEmpty ? typed : 'Lab Kilit');
    Navigator.pop(context, MobileKey.fromLink(k, name));
  }

  /// QR kod resmini (ör. panelden indirilen, altında öğretmen adı yazan resim) seçip okur.
  Future<void> _fromImage() async {
    final XFile? img;
    try {
      img = await ImagePicker().pickImage(source: ImageSource.gallery, requestFullMetadata: false);
    } catch (e) {
      setState(() => _error = 'Resim seçilemedi: $e');
      return;
    }
    if (img == null || !mounted) return;
    setState(() {
      _reading = true;
      _error = null;
    });
    List<String> texts;
    try {
      texts = await decodeQrImage(img.path);
    } catch (e) {
      if (mounted) {
        setState(() {
          _reading = false;
          _error = '$e';
        });
      }
      return;
    }
    if (!mounted) return;
    setState(() => _reading = false);
    for (final t in texts) {
      final k = parseKeyUri(t);
      if (k == null) continue;
      final typed = _name.text.trim();
      final name = k.name.isNotEmpty ? k.name : (typed.isNotEmpty ? typed : 'Lab Kilit');
      Navigator.pop(context, MobileKey.fromLink(k, name));
      return;
    }
    setState(() => _error = texts.isEmpty
        ? 'Resimde QR kod bulunamadı. Yönetim panelinden alınan QR kod resmini seçin; resim net ve kırpılmamış olmalı.'
        : 'Resimdeki QR kod bir Lab Kilit anahtarı değil.');
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Anahtar ekle'),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            SizedBox(
              width: double.infinity,
              child: FilledButton.tonalIcon(
                onPressed: _scan,
                icon: const Icon(Icons.qr_code_scanner),
                label: const Text('QR kodu okut'),
              ),
            ),
            const SizedBox(height: 8),
            SizedBox(
              width: double.infinity,
              child: OutlinedButton.icon(
                onPressed: _reading ? null : _fromImage,
                icon: _reading
                    ? const SizedBox(width: 18, height: 18, child: CircularProgressIndicator(strokeWidth: 2))
                    : const Icon(Icons.image_outlined),
                label: Text(_reading ? 'Resim okunuyor…' : 'QR kod resmi yükle'),
              ),
            ),
            const SizedBox(height: 4),
            Text(
              'Yönetim paneli: Anahtarlar → Kayıtlı Anahtarlar → QR kodu göster. '
              'Panelden indirilen ya da size gönderilen QR kod resmini de yükleyebilirsiniz.',
              style: Theme.of(context).textTheme.bodySmall,
              textAlign: TextAlign.center,
            ),
            const SizedBox(height: 8),
            const Row(children: [
              Expanded(child: Divider()),
              Padding(padding: EdgeInsets.symmetric(horizontal: 8), child: Text('veya elle girin')),
              Expanded(child: Divider()),
            ]),
            TextField(
              controller: _name,
              decoration: const InputDecoration(labelText: 'Ad (isteğe bağlı)', hintText: 'ör. Bilişim Lab 1'),
              textCapitalization: TextCapitalization.words,
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _secret,
              decoration: InputDecoration(
                labelText: 'Mobil anahtar',
                hintText: 'ABCD-EFGH-JKLM-NPQR',
                helperText: '${upperInput(_secret.text).length}/16 karakter (tireler sayılmaz)',
              ),
              textCapitalization: TextCapitalization.characters,
              keyboardType: TextInputType.visiblePassword,
              autocorrect: false,
              enableSuggestions: false,
              style: const TextStyle(fontFamily: 'monospace', letterSpacing: 2),
              onChanged: (_) => setState(() => _error = null),
              onSubmitted: (_) => _save(),
            ),
            if (_error != null) ...[
              const SizedBox(height: 12),
              Text(_error!, style: TextStyle(color: Theme.of(context).colorScheme.error)),
            ],
          ],
        ),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Vazgeç')),
        FilledButton(onPressed: _save, child: const Text('Kaydet')),
      ],
    );
  }
}

/// Yönetim panelindeki QR kodu kamerayla okur; geçerli bir Lab Kilit anahtarı bulunca
/// `({name, secret})` ile kapanır.
/// QR kod okutma sayfası; `parse` geçerli bir değer döndürünce sayfa onu döndürerek kapanır.
class ScanPage<T> extends StatefulWidget {
  const ScanPage({super.key, required this.parse, required this.help, required this.wrong, this.title = 'QR kodu okut'});
  final T? Function(String) parse;
  final String title;
  final String help;
  final String wrong;

  @override
  State<ScanPage<T>> createState() => _ScanPageState<T>();
}

class _ScanPageState<T> extends State<ScanPage<T>> {
  final _controller = MobileScannerController(
    formats: const [BarcodeFormat.qrCode],
    detectionSpeed: DetectionSpeed.noDuplicates,
  );
  bool _done = false;
  String? _hint;

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _onDetect(BarcodeCapture capture) {
    if (_done) return;
    for (final b in capture.barcodes) {
      final k = widget.parse(b.rawValue ?? '');
      if (k != null) {
        _done = true;
        Navigator.pop(context, k);
        return;
      }
    }
    setState(() => _hint = widget.wrong);
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: Text(widget.title)),
      body: Stack(
        children: [
          MobileScanner(
            controller: _controller,
            onDetect: _onDetect,
            errorBuilder: (context, error) => Center(
              child: Padding(
                padding: const EdgeInsets.all(32),
                child: Text(
                  error.errorCode == MobileScannerErrorCode.permissionDenied
                      ? (kIsWeb
                          ? 'Kamera izni verilmedi. Tarayıcının site ayarlarından bu sayfa için kamera iznini açın '
                              'ya da anahtarı elle girin.'
                          : 'Kamera izni verilmedi. Telefonun ayarlarından Lab Kilit Mobil için kamera iznini açın '
                              'ya da anahtarı elle girin.')
                      : 'Kamera açılamadı. Anahtarı elle girebilirsiniz.',
                  textAlign: TextAlign.center,
                  style: const TextStyle(color: Colors.white),
                ),
              ),
            ),
          ),
          Align(
            alignment: Alignment.bottomCenter,
            child: Container(
              width: double.infinity,
              color: Colors.black54,
              padding: const EdgeInsets.all(16),
              child: Text(
                _hint ?? widget.help,
                textAlign: TextAlign.center,
                style: const TextStyle(color: Colors.white),
              ),
            ),
          ),
        ],
      ),
    );
  }
}
