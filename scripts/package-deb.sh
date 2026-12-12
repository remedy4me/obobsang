#!/bin/sh
# Package an existing native build for Debian 13. No cargo, network or root needed.
# scripts/package-deb.sh target/release /tmp/obobsang.deb
set -eu
export LC_ALL=C
umask 022

fail() { printf '%s\n' "$*" >&2; exit 1; }
[ "$#" = 2 ] || fail "Usage: $0 DIRECTORY_WITH_BOTH_BINARIES OUTPUT.deb"
root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
bin=$(CDPATH='' cd -- "$1" && pwd -P)
case "$2" in *.deb) ;; *) fail 'Expected an output file ending in .deb' ;; esac
parent=$(CDPATH='' cd -- "$(dirname -- "$2")" && pwd -P)
output="$parent/$(basename -- "$2")"
[ ! -e "$output" ] && [ ! -L "$output" ] || fail "Output already exists: $output"

work=$(mktemp -d -- "$parent/.obobsang-deb.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
trap 'exit 1' HUP INT TERM
pkg="$work/root"
doc="$pkg/usr/share/doc/obobsang"
install -d -m 0755 "$pkg/DEBIAN" "$pkg/usr/bin" "$doc"
arch=$(dpkg --print-architecture)
version=$(sed -n 's/^version = "\([^"]*\)"$/\1/p' "$root/Cargo.toml" | head -1)
dpkg --validate-version "$version"

for name in obobsang obobsang-cli; do
    [ -f "$bin/$name" ] && [ -x "$bin/$name" ] || fail "Missing executable: $bin/$name"
    install -m 0755 "$bin/$name" "$pkg/usr/bin/$name"
    exe="$pkg/usr/bin/$name"
    machine=$(readelf -h "$exe" | sed -n 's/^ *Machine: *//p')
    case "$arch/$machine" in
        'amd64/Advanced Micro Devices X86-64'|arm64/AArch64) ;;
        *) fail "Unsupported native architecture: $arch/$machine" ;;
    esac
    readelf -d "$exe" >>"$work/dynamic"
    readelf --version-info "$exe" >>"$work/versions"
done

# Smoke builds inject a test driver at startup, unsuitable for installation.
if grep -aFq OBOBSANG_TEST_GUIDE "$pkg/usr/bin/obobsang"; then
    fail 'Use a normal desktop binary built without the smoke feature.'
fi
grep -Fq '[libwebkit2gtk-4.1.so.0]' "$work/dynamic" || fail 'Expected WebKitGTK 4.1'
if grep -Eq '\((RPATH|RUNPATH)\)' "$work/dynamic"; then
    fail 'Unexpected embedded library search path'
fi

# Use ELF metadata, not ldd or the host package database. Build machines may
# supply WebKitGTK from an extracted development sysroot.
glibc=$(sed -n 's/.*Name: GLIBC_\([0-9.]*\) .*/\1/p' "$work/versions" | sort -V | tail -1)
[ -n "$glibc" ] || fail 'Missing glibc symbol versions'
sed -n 's/.*(NEEDED).*\[\(.*\)\].*/\1/p' "$work/dynamic" | sort -u >"$work/needed"
while read -r lib; do
    case "$lib" in
        ld-linux-*|libc.so.6|libm.so.6|libpthread.so.0|libdl.so.2) echo "libc6 (>= $glibc)" ;;
        libgcc_s.so.1) echo libgcc-s1 ;;
        libglib-2.0.so.0|libgobject-2.0.so.0|libgio-2.0.so.0) echo libglib2.0-0t64 ;;
        libgtk-3.so.0|libgdk-3.so.0) echo libgtk-3-0t64 ;;
        libgdk_pixbuf-2.0.so.0) echo libgdk-pixbuf-2.0-0 ;;
        libcairo.so.2) echo libcairo2 ;;
        libsoup-3.0.so.0) echo libsoup-3.0-0 ;;
        libjavascriptcoregtk-4.1.so.0) echo libjavascriptcoregtk-4.1-0 ;;
        libwebkit2gtk-4.1.so.0) echo libwebkit2gtk-4.1-0 ;;
        *) fail "Unmapped shared library: $lib" ;;
    esac
done <"$work/needed" >"$work/dependencies"
depends=$(sort -u "$work/dependencies" | paste -sd, - | sed 's/,/, /g')

install -Dm 0644 "$root/icons/icon.png" "$pkg/usr/share/icons/hicolor/128x128/apps/obobsang.png"
install -d -m 0755 "$pkg/usr/share/applications"
desktop="$pkg/usr/share/applications/obobsang.desktop"
cat >"$desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=obobsang
GenericName=Note Editor
GenericName[zh_CN]=笔记编辑器
Comment=Edit local notes and browse imported workspaces
Comment[zh_CN]=编辑本地笔记，浏览已导入的工作空间
Exec=obobsang --open %u
MimeType=application/x-siyuan-document;text/markdown;x-scheme-handler/siyuan;
Icon=obobsang
Terminal=false
Categories=Office;
DESKTOP
if command -v desktop-file-validate >/dev/null; then
    desktop-file-validate "$desktop"
fi
# Debian's MIME and desktop database triggers register candidates. Do not
# install a defaults list or run xdg-mime default on behalf of a user.
install -d -m 0755 "$pkg/usr/share/mime/packages"
cat >"$pkg/usr/share/mime/packages/obobsang.xml" <<'MIME'
<?xml version="1.0" encoding="UTF-8"?>
<mime-info xmlns="http://www.freedesktop.org/standards/shared-mime-info">
  <mime-type type="application/x-siyuan-document">
    <comment>SiYuan document</comment>
    <comment xml:lang="zh_CN">思源笔记文档</comment>
    <glob pattern="*.sy"/>
  </mime-type>
</mime-info>
MIME
{
    printf 'obobsang contributors\nLicense: AGPL-3.0-or-later\n\n'
    sed '/^use /,$d; s|^// *||' "$root/src/cards/fsrs.rs"
    cat "$root/LICENSE"
} >"$doc/copyright"
gzip -n -c "$root/README.md" >"$doc/README.md.gz"
cat >"$pkg/DEBIAN/control" <<CONTROL
Package: obobsang
Version: $version-1~local1
Architecture: $arch
Section: editors
Priority: optional
Maintainer: Local Builder <root@localhost>
Depends: $depends, desktop-file-utils, shared-mime-info
Suggests: tesseract-ocr (>= 5), tesseract-ocr-chi-sim, tesseract-ocr-eng
Installed-Size: $(du -sk "$pkg/usr" | cut -f1)
Description: Local desktop note editor and command line tools
 Development build of obobsang using Tauri and the system WebKitGTK 4.1.
 Includes the obobsang-cli utility for local data management.
CONTROL

dpkg-deb --root-owner-group -Zxz -z3 --build "$pkg" "$work/package.deb"
# Publish only the completed package. Never replace an existing destination.
ln -T -- "$work/package.deb" "$output"
printf 'Created %s\n' "$output"
