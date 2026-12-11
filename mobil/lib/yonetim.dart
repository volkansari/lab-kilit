// Mobil bulut ekranları: öğretmen giriş yaptığı (kodunu girdiği ya da QR kodunu okuttuğu) tahtaların
// sınıflarını kilitler / açar ve o sınıflara dosya gönderir (bkz. giris.dart); yönetici ayrıca mesaj, zil, güç ve
// uyandırma komutları gönderir, duyuru / bildirim / kilit ekranı medyası ekler, okul bilgilerini,
// ders saatlerini, ayarları, grupları ve anahtarları düzenler.
//
// Komutlar açık bilgisayarlara birkaç saniyede ulaşır. Kalıcı değişiklikler bilgisayarlara hemen
// uygulanır; yönetim paneli açılınca kendi verisine alır. Yönetim paneli telefona yalnızca durumu
// (ayarlar, listeler) yazar; panel kapalıyken telefon kendi gönderdiği değişiklikleri üstüne ekleyerek gösterir.

import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:image_picker/image_picker.dart';
import 'package:qr_flutter/qr_flutter.dart';

import 'bulut.dart';
import 'bulut_sifre.dart';
import 'giris.dart';
import 'main.dart' show MobileKey;
import 'tahta.dart' show DosyaGonderPage;
import 'totp.dart';

// ---------------------------------------------------------------- Yardımcılar

String two(int n) => n.toString().padLeft(2, '0');
String dateStr(DateTime d) => '${d.year}-${two(d.month)}-${two(d.day)}';
String dateTimeStr(DateTime d) => '${dateStr(d)}T${two(d.hour)}:${two(d.minute)}:${two(d.second)}';
String showDate(String iso) {
  final d = DateTime.tryParse(iso);
  return d == null ? iso : '${two(d.day)}.${two(d.month)}.${d.year}';
}

String hhmm(int min) => '${two(min ~/ 60)}:${two(min % 60)}';

void toast(BuildContext context, String text) {
  ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(text)));
}

Future<bool> confirm(BuildContext context, String title, String body, {String ok = 'Tamam'}) async {
  final r = await showDialog<bool>(
    context: context,
    builder: (c) => AlertDialog(
      title: Text(title),
      content: Text(body),
      actions: [
        TextButton(onPressed: () => Navigator.pop(c, false), child: const Text('Vazgeç')),
        FilledButton(onPressed: () => Navigator.pop(c, true), child: Text(ok)),
      ],
    ),
  );
  return r == true;
}

/// Anahtar silinmişse okul ekranlarından çıkılır ve nedeni gösterilir.
void leaveRevoked(BuildContext context, AnahtarGecersiz e) {
  final messenger = ScaffoldMessenger.of(context);
  Navigator.of(context).popUntil((r) => r.isFirst);
  messenger.showSnackBar(SnackBar(content: Text(e.message), duration: const Duration(seconds: 8)));
}

/// İşlemi çalıştırır; hatayı gösterir. Başarılıysa true.
Future<bool> run(BuildContext context, Future<void> Function() f, {String? done}) async {
  try {
    await f();
    if (context.mounted && done != null) toast(context, done);
    return true;
  } on AnahtarGecersiz catch (e) {
    if (context.mounted) leaveRevoked(context, e);
    return false;
  } catch (e) {
    if (context.mounted) toast(context, 'Hata: $e');
    return false;
  }
}

const _savedNote = 'Kaydedildi. Açık bilgisayarlar hemen uygular; yönetim paneli açılınca kendi verisine alır.';

// ---------------------------------------------------------------- Ana sayfa

class OkulPage extends StatefulWidget {
  const OkulPage({super.key, required this.anahtar});
  final MobileKey anahtar;

  @override
  State<OkulPage> createState() => _OkulPageState();
}

class _OkulPageState extends State<OkulPage> {
  Okul? _okul;
  String? _error;

  /// Panelin durumu + bu telefonun bekleyen değişiklikleri (yönetici)
  Map<String, dynamic>? _state;
  bool _statePending = false;
  Timer? _check;

  @override
  void initState() {
    super.initState();
    _connect();
    // Anahtar panelde silinirse açık ekran da kapanır; ortak anahtar yenilendiyse yeniden bağlanır.
    _check = Timer.periodic(const Duration(seconds: 30), (_) => _recheck());
  }

  @override
  void dispose() {
    _check?.cancel();
    super.dispose();
  }

  Future<void> _recheck() async {
    final k = widget.anahtar;
    if (_okul == null) return;
    try {
      final okul = await Okul.connect(sid: k.okul, no: k.no, secret: k.secret);
      if (mounted) setState(() => _okul = okul);
    } on AnahtarGecersiz catch (e) {
      _check?.cancel();
      if (mounted) leaveRevoked(context, e);
    } catch (_) {
      // İnternet kesintisi: sonra yeniden denenir.
    }
  }

  Future<void> _connect() async {
    setState(() => _error = null);
    try {
      final k = widget.anahtar;
      final okul = await Okul.connect(sid: k.okul, no: k.no, secret: k.secret);
      if (!mounted) return;
      setState(() => _okul = okul);
      if (okul.admin) await _reload();
    } catch (e) {
      if (mounted) setState(() => _error = e.toString());
    }
  }

  Future<void> _reload() async {
    final okul = _okul;
    if (okul == null || !okul.admin) return;
    try {
      final st = await okul.adminState();
      final pending = await Bekleyen.prune(okul.sid, st?['son']?.toString() ?? '');
      if (!mounted) return;
      setState(() {
        _state = st == null ? null : applyPending(st, pending);
        _statePending = pending.isNotEmpty;
      });
    } catch (e) {
      if (mounted) toast(context, 'Yönetim durumu okunamadı: $e');
    }
  }

  @override
  Widget build(BuildContext context) {
    final okul = _okul;
    final title = Text(widget.anahtar.name);
    if (okul == null) {
      return Scaffold(
        appBar: AppBar(title: title),
        body: Center(
          child: Padding(
            padding: const EdgeInsets.all(32),
            child: _error == null
                ? const CircularProgressIndicator()
                : Column(mainAxisSize: MainAxisSize.min, children: [
                    const Icon(Icons.cloud_off, size: 64),
                    const SizedBox(height: 16),
                    Text(_error!, textAlign: TextAlign.center),
                    const SizedBox(height: 16),
                    FilledButton(onPressed: _connect, child: const Text('Tekrar dene')),
                  ]),
          ),
        ),
      );
    }
    if (!okul.admin) {
      return Scaffold(appBar: AppBar(title: title), body: SiniflarView(okul: okul, state: null));
    }
    final ctx = AdminCtx(okul, _state, _statePending, _reload);
    return DefaultTabController(
      length: 6,
      child: Scaffold(
        appBar: AppBar(
          title: title,
          actions: [IconButton(onPressed: _reload, icon: const Icon(Icons.refresh), tooltip: 'Yenile')],
          bottom: const TabBar(isScrollable: true, tabAlignment: TabAlignment.start, tabs: [
            Tab(icon: Icon(Icons.meeting_room_outlined), text: 'Sınıflar'),
            Tab(icon: Icon(Icons.campaign_outlined), text: 'Duyurular'),
            Tab(icon: Icon(Icons.notifications_outlined), text: 'Bildirimler'),
            Tab(icon: Icon(Icons.perm_media_outlined), text: 'Medya'),
            Tab(icon: Icon(Icons.settings_outlined), text: 'Ayarlar'),
            Tab(icon: Icon(Icons.key_outlined), text: 'Anahtarlar'),
          ]),
        ),
        body: TabBarView(children: [
          SiniflarView(okul: okul, state: _state),
          DuyurularView(ctx: ctx),
          BildirimlerView(ctx: ctx),
          MedyaView(ctx: ctx),
          AyarlarView(ctx: ctx),
          AnahtarlarView(ctx: ctx, own: widget.anahtar.no),
        ]),
      ),
    );
  }
}

/// Yönetici sekmelerinin ortak bağlamı.
class AdminCtx {
  AdminCtx(this.okul, this.state, this.pending, this.reload);
  final Okul okul;
  final Map<String, dynamic>? state;
  final bool pending;
  final Future<void> Function() reload;

  List<dynamic> list(String k) => (state?[k] as List?) ?? const [];

  List<String> get allGroups {
    final g = <String>{...list('gruplar_hepsi').map((e) => e.toString()), ...list('gruplar').map((e) => e.toString())};
    return g.where((e) => e.trim().isNotEmpty).toList()..sort();
  }

  /// Değişikliği gönderir ve görünümü yeniler.
  Future<bool> change(BuildContext context, Map<String, dynamic> islem, {String done = _savedNote}) async {
    final ok = await run(context, () => okul.change(islem), done: done);
    if (ok) await reload();
    return ok;
  }
}

/// Panel durumu henüz yoksa gösterilen uyarı.
class NoStateCard extends StatelessWidget {
  const NoStateCard({super.key});

  @override
  Widget build(BuildContext context) {
    return const Card(
      margin: EdgeInsets.all(16),
      child: Padding(
        padding: EdgeInsets.all(16),
        child: Text(
          'Yönetim panelinin durumu henüz buluta yazılmamış. Yönetim panelini bir kez açın '
          '(Ayarlar → Mobil bölümünde köprü açık olmalı). Sonrasında panel kapalıyken de buradan yönetebilirsiniz.',
        ),
      ),
    );
  }
}

class PendingNote extends StatelessWidget {
  const PendingNote({super.key, required this.ctx});
  final AdminCtx ctx;

  @override
  Widget build(BuildContext context) {
    if (!ctx.pending) return const SizedBox.shrink();
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
      child: Text(
        'Bazı değişiklikleriniz bilgisayarlara gönderildi; yönetim paneli açılınca onun listesine de eklenecek.',
        style: Theme.of(context).textTheme.bodySmall,
      ),
    );
  }
}

// ---------------------------------------------------------------- Sınıflar

class SiniflarView extends StatefulWidget {
  const SiniflarView({super.key, required this.okul, required this.state});
  final Okul okul;
  final Map<String, dynamic>? state;

  @override
  State<SiniflarView> createState() => _SiniflarViewState();
}

class _SiniflarViewState extends State<SiniflarView> with AutomaticKeepAliveClientMixin {
  List<Bilgisayar>? _pcs;
  String? _error;

  /// Öğretmen anahtarı: bugün giriş yapılan sınıflar (yöneticide kullanılmaz)
  Set<String> _mine = {};
  Timer? _timer;

  @override
  bool get wantKeepAlive => true;

  @override
  void initState() {
    super.initState();
    _load();
    _timer = Timer.periodic(const Duration(seconds: 20), (_) => _load());
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final v = await widget.okul.computers();
      final mine = admin ? <String>{} : await teacherGroups(widget.okul.teacher, v);
      if (mounted) {
        setState(() {
          _pcs = v;
          _mine = mine;
          _error = null;
        });
      }
    } catch (e) {
      if (mounted) setState(() => _error = e.toString());
    }
  }

  bool get admin => widget.okul.admin;

  Future<void> _send(String? grup, Map<String, dynamic> komut, String label) async {
    final ok = await run(context, () => widget.okul.command(komut),
        done: '$label gönderildi (${grup == null ? 'tüm bilgisayarlar' : (grup.isEmpty ? 'grupsuz' : grup)})');
    if (ok) {
      // Bilgisayarlar birkaç saniyede uygular ve durumlarını yazar.
      Future.delayed(const Duration(seconds: 5), _load);
      Future.delayed(const Duration(seconds: 12), _load);
    }
  }

  Future<void> _message(String? grup) async {
    final title = TextEditingController(text: 'Duyuru');
    final body = TextEditingController();
    final ok = await showDialog<bool>(
      context: context,
      builder: (c) => AlertDialog(
        title: const Text('Mesaj gönder'),
        content: Column(mainAxisSize: MainAxisSize.min, children: [
          TextField(controller: title, decoration: const InputDecoration(labelText: 'Başlık')),
          TextField(controller: body, decoration: const InputDecoration(labelText: 'Mesaj'), maxLines: 4, autofocus: true),
        ]),
        actions: [
          TextButton(onPressed: () => Navigator.pop(c, false), child: const Text('Vazgeç')),
          FilledButton(onPressed: () => Navigator.pop(c, true), child: const Text('Gönder')),
        ],
      ),
    );
    if (ok != true || body.text.trim().isEmpty) return;
    await _send(grup, {'tur': 'mesaj', 'grup': grup, 'baslik': title.text.trim(), 'metin': body.text.trim()}, 'Mesaj');
  }

  Future<void> _power(String? grup, String islem, String label) async {
    if (!await confirm(context, label, '${grup == null ? 'Tüm açık bilgisayarlar' : 'Bu sınıftaki açık bilgisayarlar'} için "$label" gönderilsin mi?',
        ok: label)) {
      return;
    }
    await _send(grup, {'tur': 'guc', 'grup': grup, 'islem': islem}, label);
  }

  Future<void> _wake(List<Bilgisayar> pcs) async {
    final macs = {for (final p in pcs.where((p) => !p.online)) ...p.macs}.toList();
    if (macs.isEmpty) {
      toast(context, 'Kapalı bilgisayar yok ya da ağ kartı bilgisi bilinmiyor.');
      return;
    }
    await _send(null, {'tur': 'uyandir', 'macs': macs}, 'Uyandırma');
  }

  Widget _actions(String? grup, List<Bilgisayar> pcs) {
    return Wrap(spacing: 8, runSpacing: 8, children: [
      FilledButton.icon(
        onPressed: () => _send(grup, {'tur': 'kilitle', 'grup': grup}, 'Kilitle'),
        icon: const Icon(Icons.lock_outline),
        label: const Text('Kilitle'),
      ),
      FilledButton.tonalIcon(
        onPressed: () => _send(grup, {'tur': 'kilidi_ac', 'grup': grup}, 'Kilidi aç'),
        icon: const Icon(Icons.lock_open),
        label: const Text('Kilidi aç'),
      ),
      if (!admin && grup != null)
        OutlinedButton.icon(
          onPressed: () => Navigator.push(context, MaterialPageRoute<void>(builder: (_) => DosyaGonderPage(okul: widget.okul, grup: grup))),
          icon: const Icon(Icons.upload_file),
          label: const Text('Dosya gönder'),
        ),
      if (admin)
        PopupMenuButton<String>(
          tooltip: 'Diğer',
          onSelected: (v) {
            switch (v) {
              case 'mesaj':
                _message(grup);
              case 'zil':
                _send(grup, {'tur': 'zil', 'grup': grup}, 'Zil');
              case 'kapat':
                _power(grup, 'Shutdown', 'Kapat');
              case 'yeniden':
                _power(grup, 'Restart', 'Yeniden başlat');
              case 'oturum':
                _power(grup, 'Logoff', 'Oturumu kapat');
              case 'uyandir':
                _wake(pcs);
              case 'dosya':
                Navigator.push(context, MaterialPageRoute<void>(builder: (_) => DosyaGonderPage(okul: widget.okul, grup: grup)));
            }
          },
          itemBuilder: (_) => const [
            PopupMenuItem(value: 'mesaj', child: ListTile(leading: Icon(Icons.message_outlined), title: Text('Mesaj gönder'))),
            PopupMenuItem(value: 'dosya', child: ListTile(leading: Icon(Icons.upload_file), title: Text('Dosya gönder'))),
            PopupMenuItem(value: 'zil', child: ListTile(leading: Icon(Icons.notifications_active_outlined), title: Text('Zil çal'))),
            PopupMenuItem(value: 'uyandir', child: ListTile(leading: Icon(Icons.alarm), title: Text('Kapalıları uyandır'))),
            PopupMenuItem(value: 'kapat', child: ListTile(leading: Icon(Icons.power_settings_new), title: Text('Kapat'))),
            PopupMenuItem(value: 'yeniden', child: ListTile(leading: Icon(Icons.restart_alt), title: Text('Yeniden başlat'))),
            PopupMenuItem(value: 'oturum', child: ListTile(leading: Icon(Icons.logout), title: Text('Oturumu kapat'))),
          ],
          child: const Padding(padding: EdgeInsets.all(8), child: Icon(Icons.more_horiz)),
        ),
    ]);
  }

  Widget _card(String title, String? grup, List<Bilgisayar> pcs, {bool expanded = false}) {
    final on = pcs.where((p) => p.online).toList();
    final locked = on.where((p) => p.kilitli).length;
    return Card(
      margin: const EdgeInsets.fromLTRB(12, 6, 12, 6),
      child: ExpansionTile(
        initiallyExpanded: expanded,
        leading: Icon(grup == null ? Icons.domain : Icons.meeting_room_outlined),
        title: Text(title, style: const TextStyle(fontWeight: FontWeight.bold)),
        subtitle: Text('${on.length}/${pcs.length} açık · $locked kilitli · ${on.length - locked} açık kilit'),
        childrenPadding: const EdgeInsets.fromLTRB(16, 0, 16, 12),
        expandedCrossAxisAlignment: CrossAxisAlignment.start,
        children: [
          _actions(grup, pcs),
          const SizedBox(height: 8),
          for (final p in pcs)
            ListTile(
              dense: true,
              contentPadding: EdgeInsets.zero,
              leading: Icon(
                !p.online ? Icons.desktop_access_disabled_outlined : (p.kilitli ? Icons.lock : Icons.lock_open),
                color: !p.online ? Colors.grey : (p.kilitli ? Colors.red : Colors.green),
              ),
              title: Text(p.ad),
              subtitle: Text(!p.online ? 'Kapalı / çevrimdışı' : (p.kilitli ? 'Kilitli' : 'Açık${p.acan == null ? '' : ' — ${p.acan}'}')),
            ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    super.build(context);
    final pcs = _pcs;
    if (pcs == null) {
      return Center(child: _error == null ? const CircularProgressIndicator() : Text(_error!, textAlign: TextAlign.center));
    }
    final groups = <String, List<Bilgisayar>>{};
    for (final p in pcs) {
      // Öğretmen yalnızca giriş yaptığı sınıfları görür.
      if (!admin && !_mine.contains(p.grup.trim())) continue;
      groups.putIfAbsent(admin ? p.grup : p.grup.trim(), () => []).add(p);
    }
    final names = groups.keys.toList()..sort((a, b) => a.isEmpty ? 1 : (b.isEmpty ? -1 : a.toLowerCase().compareTo(b.toLowerCase())));
    return RefreshIndicator(
      onRefresh: _load,
      child: ListView(
        padding: const EdgeInsets.only(bottom: 24),
        children: [
          if (_error != null) Padding(padding: const EdgeInsets.all(12), child: Text(_error!, style: const TextStyle(color: Colors.red))),
          if (pcs.isEmpty)
            const Padding(
              padding: EdgeInsets.all(24),
              child: Text(
                'Henüz bilgisayar yok. Öğrenci bilgisayarları yönetim panelinden mobil köprü bilgisini aldıktan '
                '(panel bir kez açıkken) sonra burada görünür. Lab Kilit 1.10 ve sonrası gerekir.',
                textAlign: TextAlign.center,
              ),
            ),
          if (!admin && pcs.isNotEmpty && names.isEmpty)
            const Card(
              margin: EdgeInsets.all(12),
              child: Padding(
                padding: EdgeInsets.all(16),
                child: Text(
                  'Henüz giriş yaptığınız bir sınıf yok.\n\n'
                  'Sınıftaki tahtanın kilidini kodunuzla açın ya da kilit ekranında "Kilidi Aç" düğmesine basıp '
                  'açılan QR kodu "Tahtayı okut" ile okutun. O sınıf bugün boyunca burada görünür; kilitleyip '
                  'açabilir ve o sınıfa dosya gönderebilirsiniz.',
                ),
              ),
            ),
          if (admin && pcs.isNotEmpty) _card('Tüm bilgisayarlar', null, pcs, expanded: names.length <= 1),
          for (final g in names)
            if (!admin || names.length > 1 || g.isNotEmpty) _card(g.isEmpty ? 'Grupsuz' : g, g, groups[g]!, expanded: !admin && names.length == 1),
          Padding(
            padding: const EdgeInsets.all(16),
            child: Text(
              'Komutlar yalnızca açık ve internete bağlı bilgisayarlara ulaşır (birkaç dakika içinde). '
              'Kapalı bilgisayarlar sonraki açılışta eski komutu uygulamaz.'
              '${admin ? '' : ' Öğretmen anahtarıyla yalnızca bugün kodunuzu girdiğiniz ya da QR kodunu okuttuğunuz tahtaların sınıfları görünür.'}',
              style: Theme.of(context).textTheme.bodySmall,
            ),
          ),
        ],
      ),
    );
  }
}

// ---------------------------------------------------------------- Grup seçimi

/// Hedef sınıf seçimi (boş: tüm sınıflar).
class GroupPicker extends StatelessWidget {
  const GroupPicker({super.key, required this.all, required this.selected, required this.onChanged});
  final List<String> all;
  final Set<String> selected;
  final ValueChanged<Set<String>> onChanged;

  @override
  Widget build(BuildContext context) {
    if (all.isEmpty) return const Text('Hedef: tüm sınıflar');
    return Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
      Text(selected.isEmpty ? 'Hedef: tüm sınıflar' : 'Hedef: ${selected.join(', ')}'),
      Wrap(spacing: 6, children: [
        for (final g in all)
          FilterChip(
            label: Text(g),
            selected: selected.contains(g),
            onSelected: (v) => onChanged(v ? ({...selected, g}) : (selected.where((e) => e != g).toSet())),
          ),
      ]),
    ]);
  }
}

String groupsText(dynamic groups) {
  final g = (groups as List?)?.map((e) => e.toString()).toList() ?? [];
  return g.isEmpty ? 'Tüm sınıflar' : g.join(', ');
}

// ---------------------------------------------------------------- Duyurular

class DuyurularView extends StatelessWidget {
  const DuyurularView({super.key, required this.ctx});
  final AdminCtx ctx;

  Future<void> _add(BuildContext context) async {
    final r = await Navigator.push<Map<String, dynamic>>(
      context,
      MaterialPageRoute(builder: (_) => DuyuruForm(groups: ctx.allGroups)),
    );
    if (r == null || !context.mounted) return;
    await ctx.change(context, {'tur': 'duyuru_ekle', 'duyuru': r});
  }

  @override
  Widget build(BuildContext context) {
    final items = ctx.list('duyurular').cast<Map>().toList()..sort((a, b) => '${b['start']}'.compareTo('${a['start']}'));
    return Scaffold(
      floatingActionButton: FloatingActionButton.extended(
        heroTag: 'duyuru',
        onPressed: () => _add(context),
        icon: const Icon(Icons.add),
        label: const Text('Duyuru'),
      ),
      body: ListView(padding: const EdgeInsets.only(bottom: 96), children: [
        if (ctx.state == null) const NoStateCard(),
        PendingNote(ctx: ctx),
        if (ctx.state != null && items.isEmpty) const Padding(padding: EdgeInsets.all(24), child: Text('Duyuru yok.')),
        for (final a in items)
          Card(
            margin: const EdgeInsets.fromLTRB(12, 6, 12, 6),
            child: ListTile(
              title: Text('${a['title']}'),
              subtitle: Text('${a['summary']}\n${showDate('${a['start']}')} – ${showDate('${a['end']}')} · ${groupsText(a['groups'])}'),
              isThreeLine: true,
              trailing: IconButton(
                icon: const Icon(Icons.delete_outline),
                onPressed: () async {
                  if (await confirm(context, 'Duyuruyu sil', '"${a['title']}" silinsin mi?', ok: 'Sil') && context.mounted) {
                    await ctx.change(context, {'tur': 'duyuru_sil', 'no': a['id']}, done: 'Duyuru silindi');
                  }
                },
              ),
            ),
          ),
      ]),
    );
  }
}

class DuyuruForm extends StatefulWidget {
  const DuyuruForm({super.key, required this.groups});
  final List<String> groups;

  @override
  State<DuyuruForm> createState() => _DuyuruFormState();
}

class _DuyuruFormState extends State<DuyuruForm> {
  final _title = TextEditingController();
  final _summary = TextEditingController();
  final _body = TextEditingController();
  DateTime _end = DateTime.now().add(const Duration(days: 7));
  Set<String> _groups = {};

  void _save() {
    if (_title.text.trim().isEmpty) {
      toast(context, 'Başlık yazın');
      return;
    }
    Navigator.pop(context, {
      'id': newItemId(),
      'title': _title.text.trim(),
      'summary': _summary.text.trim(),
      'body': _body.text.trim(),
      'start': dateTimeStr(DateTime.now()),
      'end': dateStr(_end),
      'groups': _groups.toList()..sort(),
    });
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Yeni duyuru'), actions: [TextButton(onPressed: _save, child: const Text('Gönder'))]),
      body: ListView(padding: const EdgeInsets.all(16), children: [
        TextField(controller: _title, decoration: const InputDecoration(labelText: 'Başlık')),
        TextField(controller: _summary, decoration: const InputDecoration(labelText: 'Kısa özet (kilit ekranında)')),
        TextField(controller: _body, decoration: const InputDecoration(labelText: 'Ayrıntı'), maxLines: 5),
        const SizedBox(height: 12),
        DatePickTile(label: 'Bitiş tarihi', value: _end, onChanged: (d) => setState(() => _end = d)),
        GroupPicker(all: widget.groups, selected: _groups, onChanged: (g) => setState(() => _groups = g)),
      ]),
    );
  }
}

class DatePickTile extends StatelessWidget {
  const DatePickTile({super.key, required this.label, required this.value, required this.onChanged});
  final String label;
  final DateTime value;
  final ValueChanged<DateTime> onChanged;

  @override
  Widget build(BuildContext context) {
    return ListTile(
      contentPadding: EdgeInsets.zero,
      leading: const Icon(Icons.event),
      title: Text(label),
      subtitle: Text(showDate(dateStr(value))),
      onTap: () async {
        final now = DateTime.now();
        final d = await showDatePicker(context: context, initialDate: value, firstDate: now, lastDate: now.add(const Duration(days: 730)));
        if (d != null) onChanged(d);
      },
    );
  }
}

// ---------------------------------------------------------------- Bildirimler

class BildirimlerView extends StatelessWidget {
  const BildirimlerView({super.key, required this.ctx});
  final AdminCtx ctx;

  Future<void> _add(BuildContext context) async {
    final r = await Navigator.push<Map<String, dynamic>>(
      context,
      MaterialPageRoute(builder: (_) => BildirimForm(groups: ctx.allGroups)),
    );
    if (r == null || !context.mounted) return;
    await ctx.change(context, {'tur': 'bildirim_ekle', 'bildirim': r});
  }

  @override
  Widget build(BuildContext context) {
    final items = ctx.list('bildirimler').cast<Map>().toList();
    final acks = (ctx.state?['onaylar'] as Map?) ?? const {};
    return Scaffold(
      floatingActionButton: FloatingActionButton.extended(
        heroTag: 'bildirim',
        onPressed: () => _add(context),
        icon: const Icon(Icons.add),
        label: const Text('Bildirim'),
      ),
      body: ListView(padding: const EdgeInsets.only(bottom: 96), children: [
        if (ctx.state == null) const NoStateCard(),
        PendingNote(ctx: ctx),
        if (ctx.state != null && items.isEmpty) const Padding(padding: EdgeInsets.all(24), child: Text('Bildirim yok.')),
        for (final n in items)
          Card(
            margin: const EdgeInsets.fromLTRB(12, 6, 12, 6),
            child: ListTile(
              title: Text('${n['title']}'),
              subtitle: Text([
                '${n['body']}',
                'Bitiş ${showDate('${n['end']}')} · ${groupsText(n['groups'])}',
                if (n['require_approval'] == true) 'Onaylayan: ${(acks['${n['id']}'] as List?)?.length ?? 0}',
              ].join('\n')),
              isThreeLine: true,
              trailing: IconButton(
                icon: const Icon(Icons.delete_outline),
                onPressed: () async {
                  if (await confirm(context, 'Bildirimi sil', '"${n['title']}" silinsin mi?', ok: 'Sil') && context.mounted) {
                    await ctx.change(context, {'tur': 'bildirim_sil', 'no': n['id']}, done: 'Bildirim silindi');
                  }
                },
              ),
            ),
          ),
      ]),
    );
  }
}

class BildirimForm extends StatefulWidget {
  const BildirimForm({super.key, required this.groups});
  final List<String> groups;

  @override
  State<BildirimForm> createState() => _BildirimFormState();
}

class _BildirimFormState extends State<BildirimForm> {
  final _title = TextEditingController();
  final _body = TextEditingController();
  DateTime _end = DateTime.now().add(const Duration(days: 7));
  String _size = 'Small';
  bool _approval = false;
  Set<String> _groups = {};

  void _save() {
    if (_title.text.trim().isEmpty) {
      toast(context, 'Başlık yazın');
      return;
    }
    Navigator.pop(context, {
      'id': newItemId(),
      'title': _title.text.trim(),
      'body': _body.text.trim(),
      'end': dateStr(_end),
      'size': _size,
      'require_approval': _approval,
      'groups': _groups.toList()..sort(),
    });
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Yeni bildirim'), actions: [TextButton(onPressed: _save, child: const Text('Gönder'))]),
      body: ListView(padding: const EdgeInsets.all(16), children: [
        const Text('Bildirim, kilit açıkken öğrenci ekranında pencere olarak açılır.'),
        TextField(controller: _title, decoration: const InputDecoration(labelText: 'Başlık')),
        TextField(controller: _body, decoration: const InputDecoration(labelText: 'Metin'), maxLines: 5),
        const SizedBox(height: 12),
        DatePickTile(label: 'Bitiş tarihi', value: _end, onChanged: (d) => setState(() => _end = d)),
        DropdownButtonFormField<String>(
          value: _size,
          decoration: const InputDecoration(labelText: 'Pencere boyutu'),
          items: const [
            DropdownMenuItem(value: 'Small', child: Text('Küçük (800x600)')),
            DropdownMenuItem(value: 'Medium', child: Text('Orta (1024x768)')),
            DropdownMenuItem(value: 'Full', child: Text('Tam ekran')),
          ],
          onChanged: (v) => setState(() => _size = v ?? 'Small'),
        ),
        SwitchListTile(
          contentPadding: EdgeInsets.zero,
          title: const Text('Onay istensin'),
          subtitle: const Text('"Okudum" düğmesine basılmalı; onaylar panelde görünür'),
          value: _approval,
          onChanged: (v) => setState(() => _approval = v),
        ),
        GroupPicker(all: widget.groups, selected: _groups, onChanged: (g) => setState(() => _groups = g)),
      ]),
    );
  }
}

// ---------------------------------------------------------------- Medya

const _imageExt = ['png', 'jpg', 'jpeg', 'gif', 'bmp', 'webp'];
const _videoExt = ['mp4', 'm4v', 'webm', 'mkv', 'avi', 'mov', 'mpg', 'mpeg', 'wmv', 'ogv', 'flv'];

class MedyaView extends StatelessWidget {
  const MedyaView({super.key, required this.ctx});
  final AdminCtx ctx;

  Future<void> _add(BuildContext context) async {
    // Galeriden resim ya da video (Android, iPhone ve web'de aynı); dosya olduğu gibi yüklenir.
    final f = await ImagePicker().pickMedia(requestFullMetadata: false);
    if (f == null || !context.mounted) return;
    final size = await f.length();
    if (!context.mounted) return;
    if (size > maxUpload) {
      toast(context, 'Dosya en fazla 25 MB olabilir (${(size / 1048576).toStringAsFixed(1)} MB)');
      return;
    }
    final data = await f.readAsBytes();
    if (!context.mounted) return;
    final ext = f.name.contains('.') ? f.name.split('.').last.toLowerCase() : '';
    final video = _videoExt.contains(ext);
    if (!video && !_imageExt.contains(ext)) {
      toast(context, 'Desteklenmeyen dosya türü');
      return;
    }
    final opts = await showDialog<(int, Set<String>)>(
      context: context,
      builder: (_) => MedyaDialog(name: f.name, video: video, groups: ctx.allGroups),
    );
    if (opts == null || !context.mounted) return;
    final progress = ValueNotifier<double>(0);
    showDialog<void>(
      context: context,
      barrierDismissible: false,
      builder: (_) => AlertDialog(
        title: const Text('Yükleniyor'),
        content: ValueListenableBuilder<double>(
          valueListenable: progress,
          builder: (_, v, __) => Column(mainAxisSize: MainAxisSize.min, children: [
            LinearProgressIndicator(value: v),
            const SizedBox(height: 8),
            Text('%${(v * 100).round()}'),
          ]),
        ),
      ),
    );
    try {
      final upload = await ctx.okul.upload(data, (v) => progress.value = v);
      final medya = {
        'id': newItemId(),
        'file': '',
        'title': f.name,
        'kind': video ? 'Video' : 'Image',
        'size': data.length,
        'seconds': opts.$1,
        'groups': opts.$2.toList()..sort(),
        'enabled': true,
      };
      if (context.mounted) Navigator.pop(context);
      if (context.mounted) {
        await ctx.change(context, {
          'tur': 'medya_ekle',
          'medya': medya,
          'yukleme': upload,
          'parca': (data.length + partSize - 1) ~/ partSize,
          'ozet': sha256Hex(data),
        }, done: 'Yüklendi. Açık bilgisayarlar birkaç dakika içinde indirip kilit ekranında gösterir.');
      }
    } catch (e) {
      if (context.mounted) {
        Navigator.pop(context);
        toast(context, 'Yüklenemedi: $e');
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final items = ctx.list('medya').cast<Map>().toList();
    final show = (ctx.state?['ayarlar'] as Map?)?['show_media'] != false;
    return Scaffold(
      floatingActionButton: FloatingActionButton.extended(
        heroTag: 'medya',
        onPressed: ctx.state == null ? null : () => _add(context),
        icon: const Icon(Icons.upload_file),
        label: const Text('Resim / video'),
      ),
      body: ListView(padding: const EdgeInsets.only(bottom: 96), children: [
        if (ctx.state == null) const NoStateCard(),
        PendingNote(ctx: ctx),
        if (!show && ctx.state != null)
          const Padding(
            padding: EdgeInsets.all(16),
            child: Text('Kilit ekranında medya gösterimi kapalı (Ayarlar → Genel ayarlar).'),
          ),
        if (ctx.state != null && items.isEmpty) const Padding(padding: EdgeInsets.all(24), child: Text('Kilit ekranı medyası yok.')),
        for (final m in items)
          Card(
            margin: const EdgeInsets.fromLTRB(12, 6, 12, 6),
            child: ListTile(
              leading: Icon(m['kind'] == 'Video' ? Icons.movie_outlined : Icons.image_outlined),
              title: Text('${m['title']}'),
              subtitle: Text([
                '${((m['size'] as num? ?? 0) / 1048576).toStringAsFixed(1)} MB',
                if (m['kind'] != 'Video') '${m['seconds']} sn',
                groupsText(m['groups']),
                if (m['bekliyor'] == true) 'panele bekliyor',
              ].join(' · ')),
              trailing: Row(mainAxisSize: MainAxisSize.min, children: [
                Switch(
                  value: m['enabled'] != false,
                  onChanged: (v) => ctx.change(context, {'tur': 'medya_duzenle', 'no': m['id'], 'etkin': v, 'sure': null, 'gruplar': null}),
                ),
                IconButton(
                  icon: const Icon(Icons.delete_outline),
                  onPressed: () async {
                    if (await confirm(context, 'Medyayı sil', '"${m['title']}" silinsin mi?', ok: 'Sil') && context.mounted) {
                      await ctx.change(context, {'tur': 'medya_sil', 'no': m['id']}, done: 'Silindi');
                    }
                  },
                ),
              ]),
            ),
          ),
      ]),
    );
  }
}

class MedyaDialog extends StatefulWidget {
  const MedyaDialog({super.key, required this.name, required this.video, required this.groups});
  final String name;
  final bool video;
  final List<String> groups;

  @override
  State<MedyaDialog> createState() => _MedyaDialogState();
}

class _MedyaDialogState extends State<MedyaDialog> {
  int _secs = 10;
  Set<String> _groups = {};

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: Text(widget.name),
      content: SingleChildScrollView(
        child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
          if (!widget.video) ...[
            Text('Ekranda kalma süresi: $_secs sn'),
            Slider(value: _secs.toDouble(), min: 3, max: 120, divisions: 39, onChanged: (v) => setState(() => _secs = v.round())),
          ],
          if (widget.video) const Text('Video sonuna kadar oynatılır.'),
          const SizedBox(height: 8),
          GroupPicker(all: widget.groups, selected: _groups, onChanged: (g) => setState(() => _groups = g)),
        ]),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Vazgeç')),
        FilledButton(onPressed: () => Navigator.pop(context, (_secs, _groups)), child: const Text('Yükle')),
      ],
    );
  }
}

// ---------------------------------------------------------------- Ayarlar

class AyarlarView extends StatelessWidget {
  const AyarlarView({super.key, required this.ctx});
  final AdminCtx ctx;

  void _open(BuildContext context, Widget page) => Navigator.push(context, MaterialPageRoute<void>(builder: (_) => page));

  @override
  Widget build(BuildContext context) {
    final st = ctx.state;
    if (st == null) return ListView(children: const [NoStateCard()]);
    return ListView(children: [
      PendingNote(ctx: ctx),
      ListTile(
        leading: const Icon(Icons.school_outlined),
        title: const Text('Okul bilgileri'),
        subtitle: Text('${(st['okul_bilgi'] as Map?)?['name'] ?? ''}'),
        onTap: () => _open(context, OkulForm(ctx: ctx)),
      ),
      ListTile(
        leading: const Icon(Icons.schedule),
        title: const Text('Ders saatleri'),
        subtitle: Text('${ctx.list('dersler').length} ders'),
        onTap: () => _open(context, DerslerForm(ctx: ctx)),
      ),
      ListTile(
        leading: const Icon(Icons.tune),
        title: const Text('Genel ayarlar'),
        subtitle: const Text('Kilit, zil, kapanma saatleri, kilit ekranı'),
        onTap: () => _open(context, GenelAyarlarForm(ctx: ctx)),
      ),
      ListTile(
        leading: const Icon(Icons.groups_outlined),
        title: const Text('Gruplar (sınıflar)'),
        subtitle: Text(ctx.list('gruplar').join(', ')),
        onTap: () => _open(context, GruplarForm(ctx: ctx)),
      ),
      Padding(
        padding: const EdgeInsets.all(16),
        child: Text(
          'Yönetim paneli son durumu: ${st['panel'] ?? ''} sürümü. Uzak masaüstü, dosya gönderme, Drive ve '
          'güncelleme gibi işlemler yalnızca yönetim panelinden yapılır.',
          style: Theme.of(context).textTheme.bodySmall,
        ),
      ),
    ]);
  }
}

class OkulForm extends StatefulWidget {
  const OkulForm({super.key, required this.ctx});
  final AdminCtx ctx;

  @override
  State<OkulForm> createState() => _OkulFormState();
}

class _OkulFormState extends State<OkulForm> {
  static const fields = {'name': 'Okul adı', 'il': 'İl', 'ilce': 'İlçe', 'adres': 'Adres', 'telefon': 'Telefon', 'faks': 'Faks'};
  late final Map<String, TextEditingController> _c;

  @override
  void initState() {
    super.initState();
    final o = (widget.ctx.state?['okul_bilgi'] as Map?) ?? {};
    _c = {for (final k in fields.keys) k: TextEditingController(text: '${o[k] ?? ''}')};
  }

  Future<void> _save() async {
    final okul = {for (final e in _c.entries) e.key: e.value.text.trim()};
    if (await widget.ctx.change(context, {'tur': 'okul', 'okul': okul}) && mounted) Navigator.pop(context);
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Okul bilgileri'), actions: [TextButton(onPressed: _save, child: const Text('Kaydet'))]),
      body: ListView(padding: const EdgeInsets.all(16), children: [
        for (final e in fields.entries)
          TextField(controller: _c[e.key], decoration: InputDecoration(labelText: e.value), maxLines: e.key == 'adres' ? 3 : 1),
      ]),
    );
  }
}

class DerslerForm extends StatefulWidget {
  const DerslerForm({super.key, required this.ctx});
  final AdminCtx ctx;

  @override
  State<DerslerForm> createState() => _DerslerFormState();
}

class _DerslerFormState extends State<DerslerForm> {
  late List<(int, int)> _l;

  @override
  void initState() {
    super.initState();
    _l = widget.ctx.list('dersler').cast<Map>().map((d) => ((d['start_min'] as num).toInt(), (d['end_min'] as num).toInt())).toList();
  }

  Future<int?> _pick(int min) async {
    final t = await showTimePicker(
      context: context,
      initialTime: TimeOfDay(hour: min ~/ 60, minute: min % 60),
      builder: (c, child) => MediaQuery(data: MediaQuery.of(c).copyWith(alwaysUse24HourFormat: true), child: child!),
    );
    return t == null ? null : t.hour * 60 + t.minute;
  }

  Future<void> _edit(int? i) async {
    final cur = i == null ? (_l.isEmpty ? (510, 550) : (_l.last.$2 + 10, _l.last.$2 + 50)) : _l[i];
    final s = await _pick(cur.$1);
    if (s == null) return;
    final e = await _pick(s >= cur.$2 ? s + 40 : cur.$2);
    if (e == null) return;
    if (e <= s) {
      if (mounted) toast(context, 'Bitiş başlangıçtan sonra olmalı');
      return;
    }
    setState(() {
      if (i == null) {
        _l.add((s, e));
      } else {
        _l[i] = (s, e);
      }
      _l.sort((a, b) => a.$1.compareTo(b.$1));
    });
  }

  Future<void> _save() async {
    final dersler = [for (final d in _l) {'start_min': d.$1, 'end_min': d.$2}];
    if (await widget.ctx.change(context, {'tur': 'ders_saatleri', 'dersler': dersler}) && mounted) Navigator.pop(context);
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Ders saatleri'), actions: [TextButton(onPressed: _save, child: const Text('Kaydet'))]),
      floatingActionButton: FloatingActionButton(onPressed: () => _edit(null), child: const Icon(Icons.add)),
      body: ListView(padding: const EdgeInsets.only(bottom: 96), children: [
        for (var i = 0; i < _l.length; i++)
          ListTile(
            leading: CircleAvatar(child: Text('${i + 1}')),
            title: Text('${hhmm(_l[i].$1)} – ${hhmm(_l[i].$2)}'),
            onTap: () => _edit(i),
            trailing: IconButton(icon: const Icon(Icons.delete_outline), onPressed: () => setState(() => _l.removeAt(i))),
          ),
      ]),
    );
  }
}

class GenelAyarlarForm extends StatefulWidget {
  const GenelAyarlarForm({super.key, required this.ctx});
  final AdminCtx ctx;

  @override
  State<GenelAyarlarForm> createState() => _GenelAyarlarFormState();
}

class _GenelAyarlarFormState extends State<GenelAyarlarForm> {
  late Map<String, dynamic> _s;
  late final TextEditingController _msg;
  late final TextEditingController _blocked;

  static const switches = {
    'lock_on_start': 'Bilgisayar açılınca kilitlensin',
    'lock_at_lesson_end': 'Her ders bitiminde kilitlensin',
    'lock_on_usb_removal': 'USB anahtar çıkarılınca kilitlensin',
    'disable_task_manager': 'Kilitliyken Görev Yöneticisi engellensin',
    'allow_peer_transfer': 'Öğrenciler birbirine dosya gönderebilsin',
    'bell_at_lesson_end': 'Ders bitiminde zil çalsın',
    'bell_at_lesson_start': 'Ders başlangıcında zil çalsın',
    'show_lesson_timer': 'Ders sayacı gösterilsin (kilit açıkken)',
    'show_clock': 'Kilit ekranında saat',
    'show_announcements': 'Kilit ekranında duyurular',
    'show_lesson_status': 'Kilit ekranında ders durumu',
    'show_media': 'Kilit ekranında resim / video gösterisi',
  };

  @override
  void initState() {
    super.initState();
    _s = Map<String, dynamic>.from((widget.ctx.state?['ayarlar'] as Map?) ?? {});
    _msg = TextEditingController(text: '${_s['lock_message'] ?? ''}');
    _blocked = TextEditingController(text: ((_s['blocked_processes'] as List?) ?? []).join('\n'));
  }

  List<Map<String, dynamic>> get _times =>
      ((_s['shutdown_times'] as List?) ?? []).map((e) => Map<String, dynamic>.from(e as Map)).toList();

  Future<void> _save() async {
    _s['lock_message'] = _msg.text.trim();
    _s['blocked_processes'] = _blocked.text.split('\n').map((e) => e.trim()).where((e) => e.isNotEmpty).toList();
    if (await widget.ctx.change(context, {'tur': 'ayarlar', 'ayarlar': _s}) && mounted) Navigator.pop(context);
  }

  @override
  Widget build(BuildContext context) {
    final times = _times;
    final idle = (_s['idle_minutes'] as num?)?.toInt() ?? 20;
    final lastDelay = ((_s['last_lesson_shutdown_delay'] as num?)?.toInt() ?? 0).clamp(0, 120);
    return Scaffold(
      appBar: AppBar(title: const Text('Genel ayarlar'), actions: [TextButton(onPressed: _save, child: const Text('Kaydet'))]),
      body: ListView(padding: const EdgeInsets.all(8), children: [
        for (final e in switches.entries)
          SwitchListTile(title: Text(e.value), value: _s[e.key] == true, onChanged: (v) => setState(() => _s[e.key] = v)),
        const Divider(),
        SwitchListTile(
          title: const Text('Kilitliyken kullanılmazsa kapansın'),
          subtitle: Text('$idle dakika sonra'),
          value: _s['idle_action'] == 'Shutdown',
          onChanged: (v) => setState(() => _s['idle_action'] = v ? 'Shutdown' : 'KeepRunning'),
        ),
        Slider(
          value: idle.clamp(1, 240).toDouble(),
          min: 1,
          max: 240,
          divisions: 239,
          label: '$idle dk',
          onChanged: (v) => setState(() => _s['idle_minutes'] = v.round()),
        ),
        const Divider(),
        const ListTile(title: Text('Günlük kapanma saatleri')),
        for (var i = 0; i < times.length; i++)
          SwitchListTile(
            title: Text('${two((times[i]['hour'] as num).toInt())}:${two((times[i]['minute'] as num).toInt())}'),
            secondary: IconButton(
              icon: const Icon(Icons.edit_outlined),
              onPressed: () async {
                final t = await showTimePicker(
                  context: context,
                  initialTime: TimeOfDay(hour: (times[i]['hour'] as num).toInt(), minute: (times[i]['minute'] as num).toInt()),
                );
                if (t == null) return;
                setState(() {
                  times[i]['hour'] = t.hour;
                  times[i]['minute'] = t.minute;
                  _s['shutdown_times'] = times;
                });
              },
            ),
            value: times[i]['enabled'] == true,
            onChanged: (v) => setState(() {
              times[i]['enabled'] = v;
              _s['shutdown_times'] = times;
            }),
          ),
        SwitchListTile(
          title: const Text('Günün son dersi bitince kapansın'),
          subtitle: Text(lastDelay == 0
              ? 'Son ders biter bitmez (bilgisayarlar yönetim bağlantısı olmadan da uygular)'
              : 'Son ders bitiminden $lastDelay dakika sonra'),
          value: _s['shutdown_after_last_lesson'] == true,
          onChanged: (v) => setState(() => _s['shutdown_after_last_lesson'] = v),
        ),
        if (_s['shutdown_after_last_lesson'] == true)
          Slider(
            value: lastDelay.toDouble(),
            min: 0,
            max: 120,
            divisions: 24,
            label: '$lastDelay dk',
            onChanged: (v) => setState(() => _s['last_lesson_shutdown_delay'] = v.round()),
          ),
        const Divider(),
        Padding(
          padding: const EdgeInsets.all(8),
          child: TextField(controller: _msg, decoration: const InputDecoration(labelText: 'Kilit ekranı mesajı'), maxLines: 3),
        ),
        Padding(
          padding: const EdgeInsets.all(8),
          child: TextField(
            controller: _blocked,
            decoration: const InputDecoration(labelText: 'Engellenen programlar (her satıra bir tane, ör. steam.exe)'),
            maxLines: 4,
          ),
        ),
      ]),
    );
  }
}

class GruplarForm extends StatefulWidget {
  const GruplarForm({super.key, required this.ctx});
  final AdminCtx ctx;

  @override
  State<GruplarForm> createState() => _GruplarFormState();
}

class _GruplarFormState extends State<GruplarForm> {
  late final TextEditingController _c;

  @override
  void initState() {
    super.initState();
    _c = TextEditingController(text: widget.ctx.list('gruplar').join('\n'));
  }

  Future<void> _save() async {
    final g = _c.text.split('\n').map((e) => e.trim()).where((e) => e.isNotEmpty).toSet().toList()..sort();
    if (await widget.ctx.change(context, {'tur': 'gruplar', 'gruplar': g}) && mounted) Navigator.pop(context);
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Gruplar'), actions: [TextButton(onPressed: _save, child: const Text('Kaydet'))]),
      body: ListView(padding: const EdgeInsets.all(16), children: [
        const Text('Her satıra bir grup (sınıf) adı. Bilgisayarların gruba atanması yönetim panelinden yapılır.'),
        TextField(controller: _c, maxLines: 12),
      ]),
    );
  }
}

// ---------------------------------------------------------------- Anahtarlar

class AnahtarlarView extends StatelessWidget {
  const AnahtarlarView({super.key, required this.ctx, required this.own});
  final AdminCtx ctx;
  final int own;

  Future<void> _add(BuildContext context) async {
    final name = await showDialog<String>(context: context, builder: (_) => const YeniAnahtarDialog());
    if (name == null || !context.mounted) return;
    final no = newItemId();
    final secret = newSecret();
    // Telefondan yalnızca öğretmen anahtarı eklenir; yönetici anahtarları yönetim panelinden.
    final ok = await ctx.change(
      context,
      {'tur': 'anahtar_ekle', 'no': no, 'ogretmen': name, 'anahtar': secret, 'yonetici': false},
      done: 'Öğretmen anahtarı oluşturuldu',
    );
    if (!ok || !context.mounted) return;
    final link = keyUri(name, secret, okul: ctx.okul.sid, no: no);
    await showDialog<void>(
      context: context,
      builder: (c) => AlertDialog(
        title: Text(name),
        content: SingleChildScrollView(
          child: Column(mainAxisSize: MainAxisSize.min, children: [
            Container(
              color: Colors.white,
              padding: const EdgeInsets.only(bottom: 8),
              child: Column(mainAxisSize: MainAxisSize.min, children: [
                SizedBox(width: 240, height: 240, child: QrImageView(data: link, backgroundColor: Colors.white)),
                // Ekran görüntüsü alınırsa da kimin kodu olduğu görünsün.
                Text(name, style: const TextStyle(color: Colors.black, fontSize: 16, fontWeight: FontWeight.bold), textAlign: TextAlign.center),
              ]),
            ),
            const SizedBox(height: 8),
            SelectableText(formatSecret(secret), style: const TextStyle(fontFamily: 'monospace', fontSize: 18, letterSpacing: 2)),
            const SizedBox(height: 8),
            const Text(
              'Öğretmen bu QR kodu Lab Kilit Mobil ile okutsun. Anahtar, yönetim paneli bir kez açılınca '
              'bilgisayarlara dağıtılır ve o zaman çalışmaya başlar. Bu kod bir daha gösterilmez.',
              textAlign: TextAlign.center,
            ),
          ]),
        ),
        actions: [
          TextButton(
            onPressed: () {
              Clipboard.setData(ClipboardData(text: link));
              toast(context, 'Bağlantı kopyalandı');
            },
            child: const Text('Bağlantıyı kopyala'),
          ),
          FilledButton(onPressed: () => Navigator.pop(c), child: const Text('Tamam')),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final items = ctx.list('anahtarlar').cast<Map>().toList();
    return Scaffold(
      floatingActionButton: FloatingActionButton.extended(
        heroTag: 'anahtar',
        onPressed: ctx.state == null ? null : () => _add(context),
        icon: const Icon(Icons.add),
        label: const Text('Öğretmen anahtarı'),
      ),
      body: ListView(padding: const EdgeInsets.only(bottom: 96), children: [
        if (ctx.state == null) const NoStateCard(),
        PendingNote(ctx: ctx),
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
          child: Text(
            'Telefondan öğretmen anahtarı eklenip silinebilir. Yönetici anahtarları yalnızca yönetim panelinden eklenir ve silinir.',
            style: Theme.of(context).textTheme.bodySmall,
          ),
        ),
        for (final k in items)
          ListTile(
            leading: Icon(k['yonetici'] == true ? Icons.admin_panel_settings_outlined : (k['mobil'] == true ? Icons.phone_android : Icons.usb)),
            title: Text('${k['ad']}${k['no'] == own ? ' (bu telefon)' : ''}'),
            subtitle: Text([
              '${k['tur']}',
              if ('${k['olusturma']}'.isNotEmpty) '${k['olusturma']}',
              if (k['bekliyor'] == true) 'panel açılınca etkinleşir',
            ].join(' · ')),
            // Kendi anahtarı ve yönetici anahtarları telefondan silinmez.
            trailing: k['no'] == own || k['yonetici'] == true
                ? null
                : IconButton(
                    icon: const Icon(Icons.delete_outline),
                    onPressed: () async {
                      if (await confirm(context, 'Anahtarı sil', '"${k['ad']}" anahtarı silinsin mi? Panel açılınca geçersiz olur.', ok: 'Sil') &&
                          context.mounted) {
                        await ctx.change(context, {'tur': 'anahtar_sil', 'no': k['no']},
                            done: 'Silindi. Yönetim paneli açılınca anahtar tüm bilgisayarlarda geçersiz olur.');
                      }
                    },
                  ),
          ),
      ]),
    );
  }
}

class YeniAnahtarDialog extends StatefulWidget {
  const YeniAnahtarDialog({super.key});

  @override
  State<YeniAnahtarDialog> createState() => _YeniAnahtarDialogState();
}

class _YeniAnahtarDialogState extends State<YeniAnahtarDialog> {
  final _name = TextEditingController();

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Yeni öğretmen anahtarı'),
      content: Column(mainAxisSize: MainAxisSize.min, children: [
        TextField(controller: _name, decoration: const InputDecoration(labelText: 'Öğretmen adı'), autofocus: true),
        const SizedBox(height: 8),
        Text(
          'Öğretmen anahtarı kilit açma kodu üretir ve sınıfları internetten kilitler / açar. '
          'Yönetici anahtarı yalnızca yönetim panelinden oluşturulur.',
          style: Theme.of(context).textTheme.bodySmall,
        ),
      ]),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Vazgeç')),
        FilledButton(
          onPressed: () {
            if (_name.text.trim().isEmpty) return;
            Navigator.pop(context, _name.text.trim());
          },
          child: const Text('Oluştur'),
        ),
      ],
    );
  }
}
