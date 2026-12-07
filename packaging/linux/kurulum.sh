#!/bin/sh
# Lab Kilit @VERSION@ - Debian / Ubuntu / Pardus kurulum programı
#
# Bu dosya kendi içinde lab-yonetim ve lab-istemci .deb paketlerini taşır.
#
# Kullanım:
#   sudo sh LabKilit-Setup-@VERSION@@SUFFIX@-@ARCH@.run                 (soru sorarak kurar)
#   sudo sh LabKilit-Setup-@VERSION@@SUFFIX@-@ARCH@.run --ogrenci --sunucu 192.168.1.10 --grup 10-A --sessiz
#   sudo sh LabKilit-Setup-@VERSION@@SUFFIX@-@ARCH@.run --ogretmen --sessiz
#   sudo sh LabKilit-Setup-@VERSION@@SUFFIX@-@ARCH@.run --kaldir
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
#   --x11              giriş ekranını ve masaüstünü X11'e geçirir (tek başına da kullanılabilir)
#   --x11-yok          öğrenci kurulumunda X11 önerisini sorma
#   --wayland          --x11 ile yapılan değişikliği geri alır
#   --otomatik-giris [kullanıcı]
#                      bilgisayar şifre sormadan bu hesapla açılsın (öğrenci kurulumunda varsayılan;
#                      kullanıcı verilmezse kurulumu yapan hesap). Tek başına da kullanılabilir.
#   --otomatik-giris-yok    öğrenci kurulumunda otomatik giriş ayarlama
#   --otomatik-giris-kaldir otomatik girişi kapatır (giriş ekranı yeniden şifre sorar)
#   --anahtarlar <dosya>    panelin Kurulum penceresinin oluşturduğu anahtarlar.json (panel anahtarı
#                      ve kilit açma anahtarları): bilgisayar yönetime bağlanmadan da açılabilir
#
# Öğrenci bilgisayarlarında X11 önerilir: Wayland, programların ekran görüntüsü almasına
# (uzak masaüstü) ve kilit ekranının her zaman üstte kalmasına izin vermez.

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
X11=""   # "" = sor, evet, hayir, geri
AUTOLOGIN=""        # "" = varsayılan (açık; etkileşimli kurulumda hesap sorulur), evet, hayir, kaldir
AUTOLOGIN_USER=""
KEYS=""             # --anahtarlar dosyası

say() { printf '%s\n' "$*"; }
die() { printf 'HATA: %s\n' "$*" >&2; exit 1; }

usage() {
  awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"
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
    --x11) X11="evet" ;;
    --x11-yok) X11="hayir" ;;
    --wayland) X11="geri" ;;
    --otomatik-giris)
      AUTOLOGIN="evet"
      case "${2:-}" in ""|-*) ;; *) shift; AUTOLOGIN_USER="$1" ;; esac ;;
    --otomatik-giris=*) AUTOLOGIN="evet"; AUTOLOGIN_USER="${1#*=}" ;;
    --otomatik-giris-yok) AUTOLOGIN="hayir" ;;
    --otomatik-giris-kaldir) AUTOLOGIN="kaldir" ;;
    --anahtarlar) shift; KEYS="${1:-}" ;;
    --anahtarlar=*) KEYS="${1#*=}" ;;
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
    case "$X11" in evet) X11ARG="--x11" ;; hayir) X11ARG="--x11-yok" ;; geri) X11ARG="--wayland" ;; *) X11ARG="" ;; esac
    case "$AUTOLOGIN" in evet) ALARG="--otomatik-giris" ;; hayir) ALARG="--otomatik-giris-yok" ;; kaldir) ALARG="--otomatik-giris-kaldir" ;; *) ALARG="" ;; esac
    # shellcheck disable=SC2086
    exec sudo sh "$0" ${ROLE:+--$ROLE} ${SERVER:+--sunucu "$SERVER"} ${GROUP:+--grup "$GROUP"} \
      $( [ "$SILENT" -eq 1 ] && echo --sessiz ) $( [ "$UNINSTALL" -eq 1 ] && echo --kaldir ) $X11ARG \
      $ALARG ${AUTOLOGIN_USER:+"$AUTOLOGIN_USER"} ${KEYS:+--anahtarlar "$KEYS"}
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
  autologin_off
  if ufw_active; then
    ufw delete allow "$CLIENT_FILE_PORT/tcp" >/dev/null 2>&1 || true
    for p in $SERVER_TCP_PORTS; do ufw delete allow "$p/tcp" >/dev/null 2>&1 || true; done
    ufw delete allow "$DISCOVERY_PORT/udp" >/dev/null 2>&1 || true
  fi
  say "Lab Kilit kaldırıldı."
  exit 0
}

# ---------------------------------------------------------------------------
# X11 sihirbazı
# ---------------------------------------------------------------------------

SDDM_CONF=/etc/sddm.conf.d/10-labkilit-x11.conf

# Varsayılan giriş yöneticisi: gdm3, sddm, lightdm, ...
detect_dm() {
  dm=""
  if [ -f /etc/X11/default-display-manager ]; then
    dm=$(basename "$(cat /etc/X11/default-display-manager)")
  fi
  if [ -z "$dm" ] && command -v systemctl >/dev/null 2>&1; then
    dm=$(basename "$(readlink -f /etc/systemd/system/display-manager.service 2>/dev/null)" .service)
  fi
  echo "$dm"
}

gdm_conf() {
  for f in /etc/gdm3/daemon.conf /etc/gdm3/custom.conf /etc/gdm/custom.conf; do
    [ -f "$f" ] && { echo "$f"; return; }
  done
  echo /etc/gdm3/daemon.conf
}

# Açık bir Wayland oturumu var mı?
wayland_session_open() {
  command -v loginctl >/dev/null 2>&1 || return 1
  for s in $(loginctl list-sessions --no-legend 2>/dev/null | awk '{print $1}'); do
    [ "$(loginctl show-session "$s" -p Type --value 2>/dev/null)" = "wayland" ] && return 0
  done
  return 1
}

# X11 oturum dosyası var mı? (GNOME 49 ve sonrası X11 oturumunu kaldırdı)
has_x11_sessions() {
  ls /usr/share/xsessions/*.desktop >/dev/null 2>&1
}

# Giriş yöneticisi Wayland'ı varsayılan olarak mı açıyor? 0 = evet (X11'e geçiş önerilir)
default_is_wayland() {
  case "$(detect_dm)" in
    gdm3|gdm)
      ! grep -Eq '^[[:space:]]*WaylandEnable[[:space:]]*=[[:space:]]*false' "$(gdm_conf)" 2>/dev/null ;;
    sddm)
      [ ! -f "$SDDM_CONF" ] && ls /usr/share/wayland-sessions/*.desktop >/dev/null 2>&1 ;;
    *)
      # LightDM (Xfce, MATE, Cinnamon, Pardus) ve diğerleri çoğunlukla X11 kullanır.
      wayland_session_open ;;
  esac
}

backup_once() {
  [ -f "$1" ] && [ ! -f "$1.labkilit-yedek" ] && cp -p "$1" "$1.labkilit-yedek"
  return 0
}

enable_x11() {
  dm=$(detect_dm)
  if ! has_x11_sessions; then
    say "UYARI: Bu bilgisayarda X11 masaüstü oturumu bulunamadı (/usr/share/xsessions boş)."
    say "  Yeni GNOME sürümleri (49 ve sonrası) X11'i desteklemiyor. Öğrenci bilgisayarları için"
    say "  X11 kullanan bir masaüstü önerilir, örneğin:  sudo apt install xfce4 lightdm"
  fi
  case "$dm" in
    gdm3|gdm)
      f=$(gdm_conf)
      mkdir -p "$(dirname "$f")"
      backup_once "$f"
      if [ ! -f "$f" ]; then
        printf '[daemon]\nWaylandEnable=false\n' > "$f"
      elif grep -Eq '^[#[:space:]]*WaylandEnable[[:space:]]*=' "$f"; then
        sed -i -E 's/^[#[:space:]]*WaylandEnable[[:space:]]*=.*/WaylandEnable=false/' "$f"
      elif grep -q '^\[daemon\]' "$f"; then
        sed -i '/^\[daemon\]/a WaylandEnable=false' "$f"
      else
        printf '\n[daemon]\nWaylandEnable=false\n' >> "$f"
      fi
      say "GDM: Wayland kapatıldı ($f). Giriş ekranı ve masaüstü X11 (Xorg) ile açılacak."
      ;;
    sddm)
      mkdir -p /etc/sddm.conf.d
      printf '# Lab Kilit: giriş ekranı X11 ile çalışsın (geri almak için: --wayland)\n[General]\nDisplayServer=x11\n' > "$SDDM_CONF"
      # Varsayılan oturum olarak Plasma (X11) seçilsin.
      xs=$(ls /usr/share/xsessions/plasmax11.desktop /usr/share/xsessions/plasma.desktop 2>/dev/null | head -n 1)
      if [ -z "$xs" ] && command -v apt-get >/dev/null 2>&1; then
        say "Plasma X11 oturumu kuruluyor (kwin-x11)..."
        DEBIAN_FRONTEND=noninteractive apt-get install -y kwin-x11 >/dev/null 2>&1 || true
        xs=$(ls /usr/share/xsessions/plasmax11.desktop /usr/share/xsessions/plasma.desktop 2>/dev/null | head -n 1)
      fi
      [ -z "$xs" ] && xs=$(ls /usr/share/xsessions/*.desktop 2>/dev/null | head -n 1)
      if [ -n "$xs" ]; then
        st=/var/lib/sddm/state.conf
        mkdir -p /var/lib/sddm
        backup_once "$st"
        if [ -f "$st" ] && grep -q '^Session=' "$st"; then
          sed -i "s|^Session=.*|Session=$xs|" "$st"
        elif [ -f "$st" ] && grep -q '^\[Last\]' "$st"; then
          sed -i "/^\[Last\]/a Session=$xs" "$st"
        else
          printf '[Last]\nSession=%s\n' "$xs" >> "$st"
        fi
        chown sddm:sddm "$st" 2>/dev/null || true
        say "SDDM: giriş ekranı X11'e geçirildi, varsayılan oturum: $(basename "$xs" .desktop)"
      else
        say "SDDM: giriş ekranı X11'e geçirildi, ancak X11 masaüstü oturumu bulunamadı."
      fi
      ;;
    lightdm)
      say "LightDM kullanılıyor: masaüstü zaten X11 ile açılıyor."
      ;;
    *)
      say "Giriş yöneticisi tanınmadı (${dm:-bilinmiyor}). Giriş ekranında X11 / Xorg oturumunu elle seçin."
      ;;
  esac
  say "Değişikliğin geçerli olması için bilgisayarı yeniden başlatın."
}

disable_x11() {
  for f in /etc/gdm3/daemon.conf /etc/gdm3/custom.conf /etc/gdm/custom.conf /var/lib/sddm/state.conf; do
    if [ -f "$f.labkilit-yedek" ]; then
      mv -f "$f.labkilit-yedek" "$f"
      say "Geri yüklendi: $f"
    fi
  done
  rm -f "$SDDM_CONF"
  say "Wayland ayarları eski hâline getirildi. Bilgisayarı yeniden başlatın."
}

# Öğrenci kurulumunda X11 önerisi.
x11_wizard() {
  case "$X11" in
    evet) enable_x11; return ;;
    hayir) return ;;
  esac
  default_is_wayland || return 0
  msg="Bu bilgisayar Wayland masaüstü kullanıyor.

Wayland, programların ekran görüntüsü almasına izin vermez ve tam ekran pencereleri
sınırlar. Bu yüzden öğretmen bu bilgisayarın ekranını uzak masaüstünden göremez ve
kilit ekranı daha kolay atlatılabilir.

Öğrenci bilgisayarlarında X11 (Xorg) önerilir. X11'e geçilsin mi?
(Daha sonra geri almak için: sudo sh $(basename "$0") --wayland)"
  if [ "$SILENT" -eq 1 ]; then
    say "ÖNERİ: Bu bilgisayar Wayland kullanıyor; uzak masaüstü için X11'e geçin: sudo sh $0 --x11"
    return 0
  fi
  if use_dialog; then
    if whiptail --title "X11 önerisi" --yesno "$msg" 18 78; then enable_x11; fi
  else
    say ""
    say "$msg"
    printf '[E/h]: '
    read -r ans || ans="e"
    case "${ans:-e}" in h|H|hayir|hayır|Hayır) say "X11'e geçilmedi." ;; *) enable_x11 ;; esac
  fi
}

# ---------------------------------------------------------------------------
# Otomatik giriş: öğrenci bilgisayarı açılınca işletim sistemi şifre sormadan oturum açar
# (ekranı Lab Kilit korur). Kaldırınca ya da --otomatik-giris-kaldir ile eski hâline döner.
# ---------------------------------------------------------------------------

AUTOLOGIN_LIGHTDM=/etc/lightdm/lightdm.conf.d/90-labkilit-otomatik-giris.conf
AUTOLOGIN_SDDM=/etc/sddm.conf.d/90-labkilit-otomatik-giris.conf
AUTOLOGIN_MARK="# labkilit-otomatik-giris"
# Lab Kilit'in devre dışı bıraktığı eski otomatik giriş satırlarının öneki (geri alınırken silinir)
AUTOLOGIN_OFF="#labkilit# "

# Kurulumu başlatan kullanıcı (sudo / pkexec), yoksa açık oturumun sahibi. Root ve sistem hesapları hariç.
detect_login_user() {
  u="${SUDO_USER:-}"
  if [ -z "$u" ] && [ -n "${PKEXEC_UID:-}" ]; then u=$(id -nu "$PKEXEC_UID" 2>/dev/null || true); fi
  if [ -z "$u" ] || [ "$u" = "root" ]; then
    u=""
    if command -v loginctl >/dev/null 2>&1; then
      for c in $(loginctl list-sessions --no-legend 2>/dev/null | awk '{print $3}'); do
        if [ "$c" != "root" ] && [ "$(id -u "$c" 2>/dev/null || echo 0)" -ge 1000 ]; then u="$c"; break; fi
      done
    fi
  fi
  [ "$u" = "root" ] && u=""
  printf '%s' "$u"
}

# Dosyadaki etkin anahtar satırlarını (ör. autologin-user=) geri alınabilir biçimde yorum yapar.
comment_keys() {
  f="$1"; shift
  [ -f "$f" ] || return 0
  for k in "$@"; do
    sed -i -E "s/^([[:space:]]*${k}[[:space:]]*=)/${AUTOLOGIN_OFF}\1/" "$f"
  done
}

# SDDM için masaüstü oturumu: son kullanılan, yoksa (X11 ayarlıysa X11) ilk bulunan.
sddm_session() {
  s=$(sed -n 's/^Session=//p' /var/lib/sddm/state.conf 2>/dev/null | tail -n 1)
  if [ -z "$s" ]; then
    if [ -f "$SDDM_CONF" ]; then
      s=$(ls /usr/share/xsessions/*.desktop 2>/dev/null | head -n 1)
    else
      s=$(ls /usr/share/wayland-sessions/*.desktop /usr/share/xsessions/*.desktop 2>/dev/null | head -n 1)
    fi
  fi
  if [ -n "$s" ]; then basename "$s"; fi
}

autologin_off() {
  rm -f "$AUTOLOGIN_LIGHTDM" "$AUTOLOGIN_SDDM"
  for f in /etc/gdm3/daemon.conf /etc/gdm3/custom.conf /etc/gdm/custom.conf; do
    [ -f "$f" ] || continue
    sed -i "/^${AUTOLOGIN_MARK}\$/,+2d" "$f"
  done
  for f in /etc/lightdm/lightdm.conf /etc/sddm.conf /etc/gdm3/daemon.conf /etc/gdm3/custom.conf /etc/gdm/custom.conf; do
    [ -f "$f" ] && sed -i "s/^${AUTOLOGIN_OFF}//" "$f"
  done
  return 0
}

autologin_on() {
  u="$1"
  id "$u" >/dev/null 2>&1 || { say "UYARI: '$u' kullanıcısı yok, otomatik giriş ayarlanmadı."; return 0; }
  [ "$u" = "root" ] && { say "UYARI: root için otomatik giriş ayarlanmaz."; return 0; }
  autologin_off
  dm=$(detect_dm)
  case "$dm" in
    lightdm)
      mkdir -p /etc/lightdm/lightdm.conf.d
      # lightdm.conf, conf.d dosyalarından sonra okunur: oradaki eski ayar bizimkini ezmesin.
      comment_keys /etc/lightdm/lightdm.conf autologin-user autologin-user-timeout
      printf '# Lab Kilit: öğrenci bilgisayarı şifre sormadan açılır (geri almak için: --otomatik-giris-kaldir)\n[Seat:*]\nautologin-user=%s\nautologin-user-timeout=0\n' "$u" > "$AUTOLOGIN_LIGHTDM"
      # Bazı dağıtımlarda (Ubuntu) LightDM otomatik girişi "autologin" grubundaki kullanıcılara izin verir.
      if getent group autologin >/dev/null 2>&1; then usermod -aG autologin "$u" 2>/dev/null || true; fi
      ;;
    gdm3|gdm)
      f=$(gdm_conf)
      [ -f "$f" ] || { mkdir -p "$(dirname "$f")"; printf '[daemon]\n' > "$f"; }
      comment_keys "$f" AutomaticLoginEnable AutomaticLogin
      if grep -q '^\[daemon\]' "$f"; then
        sed -i "/^\[daemon\]/a ${AUTOLOGIN_MARK}\nAutomaticLoginEnable=true\nAutomaticLogin=$u" "$f"
      else
        printf '\n[daemon]\n%s\nAutomaticLoginEnable=true\nAutomaticLogin=%s\n' "$AUTOLOGIN_MARK" "$u" >> "$f"
      fi
      ;;
    sddm)
      mkdir -p /etc/sddm.conf.d
      # /etc/sddm.conf, conf.d dosyalarını ezer.
      comment_keys /etc/sddm.conf User Session
      s=$(sddm_session)
      printf '# Lab Kilit: öğrenci bilgisayarı şifre sormadan açılır (geri almak için: --otomatik-giris-kaldir)\n[Autologin]\nUser=%s\nSession=%s\nRelogin=false\n' "$u" "$s" > "$AUTOLOGIN_SDDM"
      ;;
    *)
      say "UYARI: Giriş yöneticisi tanınmadı (${dm:-bilinmiyor}); otomatik giriş ayarlanamadı. Sistem ayarlarından elle açın."
      return 0
      ;;
  esac
  say "Otomatik giriş açıldı: bilgisayar '$u' hesabıyla şifre sormadan açılır ($dm)."
  say "  Geri almak için: sudo sh $(basename "$0") --otomatik-giris-kaldir"
}

# Öğrenci kurulumunda otomatik giriş (varsayılan: açık, kurulumu yapan hesapla).
autologin_wizard() {
  [ "$AUTOLOGIN" = "hayir" ] && return 0
  [ -n "$AUTOLOGIN_USER" ] || AUTOLOGIN_USER=$(detect_login_user)
  if [ "$SILENT" -eq 0 ] && [ "$AUTOLOGIN" != "evet" ]; then
    if use_dialog; then
      AUTOLOGIN_USER=$(whiptail --title "Otomatik giriş" --inputbox \
        "Bilgisayar açılınca işletim sistemi şifre sormadan bu hesapla oturum açsın.\nEkranı Lab Kilit korur.\n\nHesap adı (boş bırakırsanız otomatik giriş ayarlanmaz):" \
        13 74 "$AUTOLOGIN_USER" 3>&1 1>&2 2>&3) || AUTOLOGIN_USER=""
    else
      printf 'Bilgisayar açılınca şifre sormadan oturum açılacak hesap (boş: otomatik giriş yok) [%s]: ' "$AUTOLOGIN_USER"
      read -r ans || ans=""
      [ -n "$ans" ] && AUTOLOGIN_USER="$ans"
      [ "$ans" = "-" ] && AUTOLOGIN_USER=""
    fi
  fi
  if [ -z "$AUTOLOGIN_USER" ]; then
    say "Otomatik giriş ayarlanmadı (hesap belirlenemedi). Ayarlamak için: sudo sh $(basename "$0") --otomatik-giris <kullanıcı>"
    return 0
  fi
  autologin_on "$AUTOLOGIN_USER"
}

if [ -n "$KEYS" ] && [ ! -f "$KEYS" ]; then die "Anahtar dosyası bulunamadı: $KEYS"; fi

[ "$UNINSTALL" -eq 1 ] && do_uninstall

# Yalnızca otomatik giriş ayarı istendiyse paket kurmadan çık.
if [ "$AUTOLOGIN" = "kaldir" ]; then autologin_off; say "Otomatik giriş kapatıldı; giriş ekranı yeniden şifre sorar."; exit 0; fi
if [ -z "$ROLE" ] && [ "$AUTOLOGIN" = "evet" ]; then
  [ -n "$AUTOLOGIN_USER" ] || AUTOLOGIN_USER=$(detect_login_user)
  [ -n "$AUTOLOGIN_USER" ] || die "Hesap belirlenemedi: --otomatik-giris <kullanıcı>"
  autologin_on "$AUTOLOGIN_USER"; exit 0
fi

# Yalnızca X11 / Wayland ayarı istendiyse paket kurmadan çık.
if [ -z "$ROLE" ] && [ "$X11" = "evet" ]; then enable_x11; exit 0; fi
if [ "$X11" = "geri" ]; then disable_x11; exit 0; fi

command -v dpkg >/dev/null 2>&1 || die "Bu kurulum Debian tabanlı sistemler (Debian, Ubuntu, Pardus, Mint) içindir."
# Paketler bu mimari için derlendi: amd64 (64 bit) veya i386 (32 bit).
PKG_ARCH="@ARCH@"
SYS_ARCH=$(dpkg --print-architecture)
[ "$SYS_ARCH" = "$PKG_ARCH" ] || die "Bu kurulum $PKG_ARCH bilgisayarlar içindir, bu bilgisayar $SYS_ARCH. Doğru dosyayı indirin: LabKilit-Setup-@VERSION@@SUFFIX@-$SYS_ARCH.run"
# Paketlerin derlendiği sistemin en düşük glibc sürümü. Ubuntu 24.04'te derlenen genel amd64
# paketleri glibc 2.39 ister; Pardus 23 / Debian 12'de 2.36 vardır. Bu sistemlere ayrı
# "pardus23" kurulumu (Debian 12 üzerinde derlenir) yayımlanır.
MIN_GLIBC="@MIN_GLIBC@"
case "$MIN_GLIBC" in @*) MIN_GLIBC="" ;; esac
SYS_GLIBC=$(dpkg-query -W -f='${Version}' libc6 2>/dev/null || true)
if [ -n "$MIN_GLIBC" ] && [ -n "$SYS_GLIBC" ] && dpkg --compare-versions "$SYS_GLIBC" lt "$MIN_GLIBC"; then
  die "Bu kurulum glibc $MIN_GLIBC veya üstünü ister, bu bilgisayarda ${SYS_GLIBC%%-*} var.
Pardus 23 (23.x) ve Debian 12 için şu dosyayı indirin: LabKilit-Setup-@VERSION@-pardus23-$SYS_ARCH.run"
fi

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
  # Panel anahtarı ve kilit açma anahtarları servisin korumalı klasörüne (/var/lib/lab-kilit).
  if [ -n "$KEYS" ]; then
    /usr/bin/lab-istemci anahtar-yukle "$KEYS" || say "UYARI: anahtarlar aktarılamadı ($KEYS)."
  fi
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

if [ "$ROLE" != "ogretmen" ]; then
  x11_wizard
  autologin_wizard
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
  if ! command -v ffmpeg >/dev/null 2>&1; then
    say "Not: ffmpeg kurulu değil. Kilit ekranında video göstermek için: sudo apt install ffmpeg"
    say "     (Resimler ffmpeg olmadan da gösterilir.)"
  fi
fi
exit 0
__LABKILIT_PAYLOAD__
