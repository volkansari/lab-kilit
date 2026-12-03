// Lab Kilit Mobil
//
// Öğretmene yönetim panelinde verilen mobil anahtar (ör. ABCD-EFGH-JKLM-NPQR) bir kez
// girilir; uygulama her 30 saniyede değişen 5 haneli kilit açma kodunu gösterir.
// Kod, öğrenci bilgisayarındaki kilit ekranına yazılır ve yönetim bilgisayarı doğrular.
// Uygulama internet veya ağ bağlantısı kullanmaz; yalnızca telefonun saati doğru olmalıdır.

import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'totp.dart';

void main() => runApp(const LabKilitApp());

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

/// Telefonda kayıtlı bir mobil anahtar.
class MobileKey {
  MobileKey(this.name, this.secret);
  final String name;
  final String secret;

  Map<String, String> toJson() => {'ad': name, 'anahtar': secret};
  static MobileKey fromJson(Map<String, dynamic> j) => MobileKey(j['ad'] as String? ?? '', j['anahtar'] as String? ?? '');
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
    if (k == null) return;
    setState(() => _keys.add(k));
    await KeyStore.save(_keys);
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
      appBar: AppBar(title: const Text('Lab Kilit Mobil')),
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
                  itemBuilder: (c, i) => CodeCard(item: _keys[i], onDelete: () => _deleteKey(i)),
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
              'Yönetim panelinde Anahtarlar → Mobil Anahtar bölümünden size verilen '
              'anahtarı (ör. ABCD-EFGH-JKLM-NPQR) "Anahtar ekle" ile girin.',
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
  const CodeCard({super.key, required this.item, required this.onDelete});
  final MobileKey item;
  final VoidCallback onDelete;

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

  @override
  void dispose() {
    _name.dispose();
    _secret.dispose();
    super.dispose();
  }

  void _save() {
    final name = _name.text.trim();
    final secret = _secret.text;
    if (name.isEmpty) {
      setState(() => _error = 'Bir ad girin (ör. okulun veya laboratuvarın adı).');
      return;
    }
    if (!isValidSecret(secret)) {
      setState(() => _error = 'Anahtar 16 karakter olmalı (ör. ABCD-EFGH-JKLM-NPQR). Lütfen kontrol edin.');
      return;
    }
    Navigator.pop(context, MobileKey(name, formatSecret(secret)));
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Anahtar ekle'),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            TextField(
              controller: _name,
              decoration: const InputDecoration(labelText: 'Ad', hintText: 'ör. Bilişim Lab 1'),
              textCapitalization: TextCapitalization.words,
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _secret,
              decoration: const InputDecoration(labelText: 'Mobil anahtar', hintText: 'ABCD-EFGH-JKLM-NPQR'),
              textCapitalization: TextCapitalization.characters,
              autocorrect: false,
              enableSuggestions: false,
              style: const TextStyle(fontFamily: 'monospace', letterSpacing: 2),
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
