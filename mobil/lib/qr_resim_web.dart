// Tarayıcı: mobile_scanner'ın web sürümü resimden okuyamaz; kameradan okurken de kullandığı ZXing
// kitaplığı (aynı sürüm, aynı adres) yüklenip resim ondan çözülür. Kitaplık için internet gerekir.

import 'dart:async';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';

const _zxingUrl = 'https://unpkg.com/@zxing/library@0.23.0';

Future<void> _loadZxing() async {
  if (globalContext.has('ZXing')) return;
  final doc = globalContext['document'] as JSObject;
  final script = doc.callMethod<JSObject>('createElement'.toJS, 'script'.toJS);
  final done = Completer<void>();
  script['src'] = _zxingUrl.toJS;
  script['onload'] = ((JSAny? _) {
    if (!done.isCompleted) done.complete();
  }).toJS;
  script['onerror'] = ((JSAny? _) {
    if (!done.isCompleted) done.completeError('QR okuyucu yüklenemedi. İnternet bağlantısını kontrol edin.');
  }).toJS;
  (doc['head'] as JSObject).callMethod<JSAny?>('appendChild'.toJS, script);
  await done.future.timeout(
    const Duration(seconds: 30),
    onTimeout: () => throw 'QR okuyucu yüklenemedi. İnternet bağlantısını kontrol edin.',
  );
}

/// Resimdeki QR kodun metni (bulunamazsa boş liste). `path`: image_picker'ın verdiği blob: adresi.
Future<List<String>> decodeQrImage(String path) async {
  await _loadZxing();
  final zxing = globalContext['ZXing'] as JSObject;
  final reader = (zxing['BrowserMultiFormatReader'] as JSFunction).callAsConstructor<JSObject>();
  try {
    final result = await reader.callMethod<JSPromise<JSObject>>('decodeFromImageUrl'.toJS, path.toJS).toDart;
    final text = result.callMethod<JSString>('getText'.toJS).toDart;
    return text.isEmpty ? [] : [text];
  } catch (_) {
    // QR kod bulunamadı (ZXing NotFoundException)
    return [];
  }
}
