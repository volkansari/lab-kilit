// Android / iOS: mobile_scanner resimdeki QR kodları çözer (kamera açılmaz).

import 'package:mobile_scanner/mobile_scanner.dart';

/// Resimdeki QR kodların metinleri (bulunamazsa boş liste).
Future<List<String>> decodeQrImage(String path) async {
  final c = MobileScannerController(formats: const [BarcodeFormat.qrCode], autoStart: false);
  try {
    final r = await c.analyzeImage(path, formats: const [BarcodeFormat.qrCode]);
    return [
      for (final b in r?.barcodes ?? const <Barcode>[])
        if ((b.rawValue ?? '').isNotEmpty) b.rawValue!,
    ];
  } finally {
    await c.dispose();
  }
}
