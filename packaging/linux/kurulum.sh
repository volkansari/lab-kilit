#!/bin/sh
# Lab Kilit @VERSION@ - Debian / Ubuntu / Pardus kurulum programı
#
# Bu dosya kendi içinde lab-yonetim ve lab-istemci .deb paketlerini taşır.
#
# Kullanım:
#   sudo sh LabKilit-Setup-@VERSION@-amd64.run                 (soru sorarak kurar)
#   sudo sh LabKilit-Setup-@VERSION@-amd64.run --ogrenci --sunucu 192.168.1.10 --grup 10-A --sessiz
#   sudo sh LabKilit-Setup-@VERSION@-amd64.run --ogretmen --sessiz
#   sudo sh LabKilit-Setup-@VERSION@-amd64.run --kaldir
#
# Seçenekler:
#   --ogretmen         yönetim panelini kurar (lab-yonetim)
#   --ogrenci          öğrenci istemcisini kurar (lab-istemci)
#   --tam              ikisini birden kurar
#   --sunucu <adres>   öğrenci bilgisayarı için yönetim bilgisayarının adresi (boş: ağda otomatik bul)
#   --grup <ad>        öğrenci bilgisayarının sınıfı / grubu
#   --sessiz           soru sormaz
#   --cikar <klasör>   yalnızca .deb paketlerini klasöre çıkarır
#   --kaldir           Lab Kilit'i kaldırır

set -e

VERSION="@VERSION@"
CLIENT_FILE_PORT=7880
SERVER_TCP_PORTS="7877 7878"
DISCOVERY_PORT=7879

ROLE=""
SERVER=""
GROUP=""
SILENT=0
UNINSTALL=0
EXTRACT=""

say() { printf '%s\n' "$*"; }
die() { printf 'HATA: %s\n' "$*" >&2; exit 1; }

usage() {
  sed -n '2,20p' "$0" | sed 's/^# \{0,1\}//'
}

while [ $# -gt 0 ]; do
  case "$1" in
    --ogretmen) ROLE="ogretmen" ;;
    --ogrenci) ROLE="ogrenci" ;;
    --tam) ROLE="tam" ;;
    --sunucu) shift; SERVER="${1:-}" ;;
    --sunucu=*) SERVER="${1#*=}" ;;
    --grup) shift; GROUP="${1:-}" ;;
    --grup=*) GROUP="${1#*=}" ;;
    --sessiz|-q) SILENT=1 ;;
    --kaldir) UNINSTALL=1 ;;
    --cikar) shift; EXTRACT="${1:-}" ;;
    -h|--help|--yardim) usage; exit 0 ;;
    *) die "Bilinmeyen seçenek: $1 (yardım için --yardim)" ;;
  esac
  shift
done

# Paketleri bu dosyanın sonundaki arşivden çıkarır.
extract_payload() {
  dest="$1"
  line=$(awk '/^__LABKILIT_PAYLOAD__$/ { print NR + 1; exit }' "$0")
  [ -n "$line" ] || die "Kurulum dosyası bozuk (paket arşivi bulunamadı)."
  tail -n +"$line" "$0" | tar -xzf - -C "$dest" || die "Paketler çıkarılamadı. Dosya eksik indirilmiş olabilir."
}

if [ -n "$EXTRACT" ]; then
  mkdir -p "$EXTRACT"
  extract_payload "$EXTRACT"
  say "Paketler çıkarıldı: $EXTRACT"
  ls -1 "$EXTRACT"
  exit 0
fi

# Root değilse sudo ile yeniden başlat.
if [ "$(id -u)" -ne 0 ]; then
  if command -v sudo >/dev/null 2>&1; then
    say "Yönetici yetkisi gerekiyor, sudo ile yeniden başlatılıyor..."
    exec sudo sh "$0" ${ROLE:+--$ROLE} ${SERVER:+--sunucu "$SERVER"} ${GROUP:+--grup "$GROUP"} \
      $( [ "$SILENT" -eq 1 ] && echo --sessiz ) $( [ "$UNINSTALL" -eq 1 ] && echo --kaldir )
  fi
  die "Bu kurulumu root olarak çalıştırın: sudo sh $0"
fi

ufw_active() {
  command -v ufw >/dev/null 2>&1 && ufw status 2>/dev/null | grep -q "Status: active\|Durum: etkin"
}

# whiptail varsa ve terminal etkileşimliyse pencereli sorular, yoksa düz metin.
use_dialog() {
  [ "$SILENT" -eq 0 ] && [ -t 0 ] && command -v whiptail >/dev/null 2>&1
}

ask_role() {
  if use_dialog; then
    ROLE=$(whiptail --title "Lab Kilit $VERSION Kurulumu" --menu "Bu bilgisayar hangisi?" 15 70 3 \
      ogrenci "Öğrenci bilgisayarı (kilit ekranı, istemci)" \
      ogretmen "Öğretmen / yönetim bilgisayarı (yönetim paneli)" \
      tam "Tam kurulum (ikisi birden)" 3>&1 1>&2 2>&3) || exit 1
  else
    say "Lab Kilit $VERSION kurulumu"
    say "  1) Öğrenci bilgisayarı"
    say "  2) Öğretmen / yönetim bilgisayarı"
    say "  3) Tam kurulum"
    printf 'Seçiminiz [1]: '
    read -r ans || ans=1
    case "${ans:-1}" in
      2) ROLE="ogretmen" ;;
      3) ROLE="tam" ;;
      *) ROLE="ogrenci" ;;
    esac
  fi
}

ask_client_settings() {
  if use_dialog; then
    SERVER=$(whiptail --title "İstemci ayarları" --inputbox \
      "Yönetim bilgisayarının adresi (ör. 192.168.1.10).\nBoş bırakırsanız ağda otomatik bulunur." 11 70 "$SERVER" 3>&1 1>&2 2>&3) || exit 1
    GROUP=$(whiptail --title "İstemci ayarları" --inputbox \
      "Grup / sınıf (ör. 10-A). İsteğe bağlıdır." 10 70 "$GROUP" 3>&1 1>&2 2>&3) || exit 1
  else
    printf 'Yönetim bilgisayarının adresi (boş: ağda otomatik bul) [%s]: ' "$SERVER"
    read -r ans || ans=""
    [ -n "$ans" ] && SERVER="$ans"
    printf 'Grup / sınıf (isteğe bağlı) [%s]: ' "$GROUP"
    read -r ans || ans=""
    [ -n "$ans" ] && GROUP="$ans"
  fi
}

json_escape() {
  printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g'
}

install_debs() {
  export DEBIAN_FRONTEND=noninteractive
  if command -v apt-get >/dev/null 2>&1; then
    apt-get install -y "$@" || {
      say "apt-get başarısız oldu, dpkg ile deneniyor..."
      dpkg -i "$@" || true
      apt-get install -f -y
    }
  else
    dpkg -i "$@"
  fi
}

do_uninstall() {
  if [ "$SILENT" -eq 0 ] && [ -t 0 ]; then
    printf 'Lab Kilit kaldırılsın mı? [e/H]: '
    read -r ans || ans=""
    case "$ans" in e|E|evet|Evet) ;; *) say "Vazgeçildi."; exit 0 ;; esac
  fi
  pkill -x lab-istemci 2>/dev/null || true
  pkill -x lab-yonetim 2>/dev/null || true
  for p in lab-istemci lab-yonetim; do
    if dpkg -s "$p" >/dev/null 2>&1; then
      # purge: /etc altındaki autostart dosyası da silinsin
      apt-get purge -y "$p" 2>/dev/null || dpkg -P "$p"
    fi
  done
  rm -f /etc/lab-kilit/kurulum.json
  rmdir /etc/lab-kilit 2>/dev/null || true
  if ufw_active; then
    ufw delete allow "$CLIENT_FILE_PORT/tcp" >/dev/null 2>&1 || true
    for p in $SERVER_TCP_PORTS; do ufw delete allow "$p/tcp" >/dev/null 2>&1 || true; done
    ufw delete allow "$DISCOVERY_PORT/udp" >/dev/null 2>&1 || true
  fi
  say "Lab Kilit kaldırıldı."
  exit 0
}

[ "$UNINSTALL" -eq 1 ] && do_uninstall

[ "$(uname -m)" = "x86_64" ] || die "Bu kurulum yalnızca 64 bit (amd64) bilgisayarlar içindir."
command -v dpkg >/dev/null 2>&1 || die "Bu kurulum Debian tabanlı sistemler (Debian, Ubuntu, Pardus, Mint) içindir."

[ -n "$ROLE" ] || { [ "$SILENT" -eq 1 ] && die "--sessiz ile --ogretmen, --ogrenci veya --tam verilmelidir."; ask_role; }
if [ "$ROLE" != "ogretmen" ] && [ "$SILENT" -eq 0 ]; then
  ask_client_settings
fi

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
extract_payload "$TMP"

PKGS=""
case "$ROLE" in
  ogretmen) PKGS="$(ls "$TMP"/lab-yonetim_*.deb)" ;;
  ogrenci) PKGS="$(ls "$TMP"/lab-istemci_*.deb)" ;;
  tam) PKGS="$(ls "$TMP"/lab-yonetim_*.deb) $(ls "$TMP"/lab-istemci_*.deb)" ;;
  *) die "Geçersiz kurulum türü: $ROLE" ;;
esac

say "Paketler kuruluyor..."
# shellcheck disable=SC2086
install_debs $PKGS

if [ "$ROLE" != "ogretmen" ]; then
  # Makine geneli istemci ayarları (yalnızca root yazabilir; istemci bunları okur).
  mkdir -p /etc/lab-kilit
  cat > /etc/lab-kilit/kurulum.json <<EOF
{
  "server": "$(json_escape "$SERVER")",
  "group": "$(json_escape "$GROUP")"
}
EOF
  chmod 644 /etc/lab-kilit/kurulum.json
fi

if ufw_active; then
  say "Güvenlik duvarı (ufw) kuralları ekleniyor..."
  if [ "$ROLE" != "ogretmen" ]; then
    ufw allow "$CLIENT_FILE_PORT/tcp" >/dev/null
  fi
  if [ "$ROLE" != "ogrenci" ]; then
    for p in $SERVER_TCP_PORTS; do ufw allow "$p/tcp" >/dev/null; done
    ufw allow "$DISCOVERY_PORT/udp" >/dev/null
  fi
fi

say ""
say "Lab Kilit $VERSION kuruldu."
case "$ROLE" in
  ogretmen) say "Yönetim panelini uygulama menüsünden \"Lab Kilit Yönetim\" ile açın." ;;
  ogrenci) say "İstemci, kullanıcılar oturum açtığında otomatik başlar. Denemek için oturumu kapatıp açın." ;;
  tam) say "Yönetim paneli uygulama menüsünde; istemci oturum açılışında otomatik başlar." ;;
esac
if [ "$ROLE" != "ogretmen" ]; then
  say "Sunucu: ${SERVER:-ağda otomatik bulunur}   Grup: ${GROUP:--}"
fi
exit 0
__LABKILIT_PAYLOAD__
