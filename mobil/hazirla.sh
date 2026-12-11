#!/bin/sh
# Lab Kilit Mobil: Android, iOS ve web platform klasörlerini üretir ve uygulama adını ayarlar.
# Depoda yalnızca Dart kodu tutulur; `flutter create` var olan dosyaların üzerine yazmaz.
# Kullanım (mobil/ klasöründe): sh hazirla.sh
set -e
cd "$(dirname "$0")"

flutter create --platforms=android,ios,web --org com.labkilit --project-name lab_kilit_mobil --description "Lab Kilit Mobil" .

# Uygulamanın telefonda görünen adı
if [ -f android/app/src/main/AndroidManifest.xml ]; then
  sed -i.bak 's/android:label="[^"]*"/android:label="Lab Kilit Mobil"/' android/app/src/main/AndroidManifest.xml
  # QR kod okutmak için kamera izni (mobile_scanner da ekler; burada açıkça yazılı olsun)
  if ! grep -q 'android.permission.CAMERA' android/app/src/main/AndroidManifest.xml; then
    sed -i.bak 's|<application|<uses-permission android:name="android.permission.CAMERA" /> <application|' android/app/src/main/AndroidManifest.xml
  fi
  # Mobil bulut (sınıfları internetten kilitleme / yönetim) için; Flutter sürüm derlemesine kendiliğinden eklemez.
  if ! grep -q 'android.permission.INTERNET' android/app/src/main/AndroidManifest.xml; then
    sed -i.bak 's|<application|<uses-permission android:name="android.permission.INTERNET" /> <application|' android/app/src/main/AndroidManifest.xml
  fi
  rm -f android/app/src/main/AndroidManifest.xml.bak
fi
# Sürüm derlemesindeki lint denetimi kapatılır: Android lint, image_picker eklentisini incelerken
# kendi hatasıyla çöküyor ("Unexpected failure during lint analysis") ve APK derlenmiyor.
for f in android/app/build.gradle.kts android/app/build.gradle; do
  if [ -f "$f" ] && ! grep -q 'checkReleaseBuilds' "$f"; then
    printf '\n// hazirla.sh: sürüm derlemesinde lint (bkz. hazirla.sh)\nandroid {\n    lint {\n        checkReleaseBuilds = false\n        abortOnError = false\n    }\n}\n' >> "$f"
    break
  fi
done
if [ -f ios/Runner/Info.plist ] && command -v plutil >/dev/null 2>&1; then
  plutil -replace CFBundleDisplayName -string "Lab Kilit Mobil" ios/Runner/Info.plist
  plutil -replace CFBundleName -string "Lab Kilit" ios/Runner/Info.plist
  plutil -replace NSCameraUsageDescription -string "Yönetim panelindeki mobil anahtar QR kodunu okutmak için kamera kullanılır." ios/Runner/Info.plist
  plutil -replace NSPhotoLibraryUsageDescription -string "Mobil anahtarın QR kod resmini ve kilit ekranında gösterilecek resim ve videoyu seçmek için kullanılır." ios/Runner/Info.plist
fi

flutter pub get

# Uygulama simgesi (pubspec.yaml içindeki flutter_launcher_icons ayarlarından)
dart run flutter_launcher_icons
