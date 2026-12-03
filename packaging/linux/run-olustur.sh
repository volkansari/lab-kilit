#!/bin/sh
# .deb paketlerinden tek dosyalık Debian kurulumu (.run) oluşturur.
#
# Kullanım: sh packaging/linux/run-olustur.sh <sürüm> <mimari> <ek> <deb-klasörü> <çıktı.run>
#   <ek>: dosya adı eki; genel derleme için "", Pardus 23 / Debian 12 için "-pardus23"
#
# Paketlerin istediği en düşük glibc sürümü (Depends: libc6 (>= X)) kuruluma yazılır;
# kurulum daha eski glibc'li bir sistemde anlaşılır bir hata verip doğru dosyayı söyler.
set -eu

VERSION="$1"
ARCH="$2"
SUFFIX="$3"
DEBS="$4"
OUT="$5"
HERE=$(cd "$(dirname "$0")" && pwd)

MIN_GLIBC=""
for deb in "$DEBS"/*.deb; do
  v=$(dpkg-deb -f "$deb" Depends | sed -n 's/.*libc6 (>= \([^)]*\)).*/\1/p')
  [ -n "$v" ] || continue
  if [ -z "$MIN_GLIBC" ] || dpkg --compare-versions "$v" gt "$MIN_GLIBC"; then MIN_GLIBC="$v"; fi
done
echo "En düşük glibc: ${MIN_GLIBC:-yok}"

PAYLOAD=$(mktemp)
tar -C "$DEBS" -czf "$PAYLOAD" $(cd "$DEBS" && ls *.deb)
sed -e "s/@VERSION@/$VERSION/g" -e "s/@ARCH@/$ARCH/g" -e "s/@SUFFIX@/$SUFFIX/g" \
    -e "s/@MIN_GLIBC@/$MIN_GLIBC/g" "$HERE/kurulum.sh" > "$OUT"
cat "$PAYLOAD" >> "$OUT"
rm -f "$PAYLOAD"
chmod +x "$OUT"
sh -n "$HERE/kurulum.sh"
echo "Oluşturuldu: $OUT"
