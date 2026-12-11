// Resimden QR kod okuma (ör. yönetim panelinden indirilen, altında öğretmen adı yazan QR kod
// resimleri). Telefonda mobile_scanner'ın resim çözücüsü, tarayıcıda ZXing kullanılır.
export 'qr_resim_io.dart' if (dart.library.js_interop) 'qr_resim_web.dart';
