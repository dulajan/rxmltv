#!/bin/sh
# Builds an .ipk, the package format of opkg, for an OpenWrt router or an Enigma2 satellite/cable receiver.
#
#   build-ipk.sh <openwrt|enigma2> <opkg architecture> <version> <rxmltv binary> <output folder>
#
# The architecture must be the one opkg knows the device by ("opkg print-architecture" lists them), because opkg
# refuses packages of an architecture it does not have. The binary is a static one, so it needs nothing else.
set -eu

flavour=$1
arch=$2
version=$3
binary=$4
out=$5

here=$(cd "$(dirname "$0")" && pwd)
[ -d "$here/$flavour" ] || { echo "unknown flavour: $flavour (openwrt or enigma2)" >&2; exit 1; }
[ -f "$binary" ] || { echo "no such binary: $binary" >&2; exit 1; }

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
data="$work/data"
ctl="$work/control"
mkdir -p "$data/usr/bin" "$data/etc/init.d" "$data/etc/rxmltv/.rxmltv" "$ctl" "$out"

install -m 755 "$binary" "$data/usr/bin/rxmltv"
install -m 755 "$here/$flavour/rxmltv.init" "$data/etc/init.d/rxmltv"
install -m 644 "$here/$flavour/rxmltv.conf" "$data/etc/rxmltv/.rxmltv/rxmltv.conf"

install -m 755 "$here/$flavour/postinst" "$ctl/postinst"
install -m 755 "$here/$flavour/prerm" "$ctl/prerm"
echo "/etc/rxmltv/.rxmltv/rxmltv.conf" > "$ctl/conffiles"

size=$(du -sk "$data" | cut -f1)
cat > "$ctl/control" <<CONTROL
Package: rxmltv
Version: ${version}-1
Architecture: ${arch}
Maintainer: rxmltv maintainers <noreply@example.com>
Section: utils
Priority: optional
Installed-Size: ${size}
Description: XMLTV/EPG generator for Czech and Slovak television
 Downloads TV listings and writes an XMLTV file; as a service (rxmltv --service) it updates the guide
 at set times, shares it over HTTP and can send notifications through Apprise.
CONTROL

echo "2.0" > "$work/debian-binary"
tar --owner=0 --group=0 --numeric-owner -C "$data" -czf "$work/data.tar.gz" .
tar --owner=0 --group=0 --numeric-owner -C "$ctl" -czf "$work/control.tar.gz" .

# An ipk is a gzip-compressed tar of these three files (the form OpenWrt itself builds; opkg also reads the ar form).
file="$out/rxmltv-${version}-${flavour}-${arch}.ipk"
tar --owner=0 --group=0 --numeric-owner -C "$work" -czf "$file" ./debian-binary ./control.tar.gz ./data.tar.gz
echo "$file"
