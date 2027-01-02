#!/usr/bin/env bash
# Monta os pacotes .deb e .rpm do app nativo a partir do binário já compilado: abrem com dois cliques na loja de programas.
# Uso: tools/package-linux.sh <binário> <versão> <pasta-de-saída> <nome-base>
#   tools/package-linux.sh target/release/hangar-native 0.1.0.2533 out Hangar-linux-x86_64
set -euo pipefail
bin=$(realpath "$1"); version=$2; out=$(realpath "$3"); name=$4
here=$(cd "$(dirname "$0")/.." && pwd)
# A glibc mais velha em que o app promete abrir (Ubuntu 24.04).
max_glibc=2.39
needed=$(objdump -T "$bin" | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -1)
echo "hangar-native exige $needed"
[[ "$(printf '%s\n' "$needed" "GLIBC_$max_glibc" | sort -V | tail -1)" == "GLIBC_$max_glibc" ]] \
  || { echo "o binário exige $needed, acima da GLIBC_$max_glibc: não abriria no Ubuntu 24.04" >&2; exit 1; }
root=$(mktemp -d); trap 'rm -rf "$root"' EXIT
pkg="$root/pkg"
install -Dm755 "$bin" "$pkg/usr/bin/hangar-native"
install -Dm644 "$here/assets/brand/icon.png" "$pkg/usr/share/icons/hicolor/512x512/apps/com.hangar.native.png"
install -Dm644 -t "$pkg/usr/share/doc/hangar" "$here"/licenses/*.txt
install -Dm644 -t "$pkg/usr/share/doc/hangar/fonts" "$here"/assets/fonts/LICENSES/*.txt
# O License do .rpm: a do Hangar, a das fontes e a linha "Licenses:" do rust-crates.txt (as dos crates, já em SPDX).
crate_licenses=$(sed -n 's/^Licenses: //p' "$here/licenses/rust-crates.txt")
[[ -n "$crate_licenses" ]] || { echo 'licenses/rust-crates.txt sem a linha "Licenses:"' >&2; exit 1; }
licenses=$(printf 'AGPL-3.0-only AND OFL-1.1 AND %s' "$crate_licenses" | sed 's/ AND /\n/g' | sort -u | sed ':a;N;$!ba;s/\n/ AND /g')
mkdir -p "$pkg/usr/share/applications"
# O mesmo .desktop do install-linux.sh, com o caminho do pacote.
printf '[Desktop Entry]\nType=Application\nName=Hangar\nExec=/usr/bin/hangar-native %%u\nIcon=com.hangar.native\nTerminal=false\nCategories=Development;\nMimeType=x-scheme-handler/hangar;\nStartupWMClass=com.hangar.native\n' \
  > "$pkg/usr/share/applications/com.hangar.native.desktop"

deb="$root/deb"
cp -a "$pkg" "$deb"
mkdir -p "$deb/DEBIAN"
# Sem o Depends da glibc, o dpkg instala num sistema mais velho um app que não abre. O libxkbcommon-x11 e o curl, que o
# assistente de instalação exige, não vêm no Ubuntu recém-instalado. As outras bibliotecas ligadas (alsa, xcb, xkbcommon)
# vêm em todo desktop Debian/Ubuntu; o dpkg-shlibdeps gravaria os nomes t64 do runner e exigiria uma árvore debian/ só para isto.
cat > "$deb/DEBIAN/control" <<EOF
Package: hangar
Version: $version
Architecture: amd64
Depends: libc6 (>= $max_glibc), libxkbcommon-x11-0, curl
Maintainer: Hangar <jeffer1312@users.noreply.github.com>
Section: devel
Priority: optional
Homepage: https://hangar.dev.br
Description: Hangar desktop app
 Native desktop client for the Hangar server.
EOF
dpkg-deb --root-owner-group --build "$deb" "$out/$name.deb"

mkdir -p "$root/rpm/SPECS"
cat > "$root/rpm/SPECS/hangar.spec" <<EOF
%global debug_package %{nil}
%define _build_id_links none
Name: hangar
Version: $version
Release: 1
Summary: Hangar desktop app
License: $licenses
URL: https://hangar.dev.br
Requires: curl
%description
Native desktop client for the Hangar server.
%install
cp -a $pkg/. %{buildroot}/
%files
/usr/bin/hangar-native
/usr/share/applications/com.hangar.native.desktop
/usr/share/icons/hicolor/512x512/apps/com.hangar.native.png
/usr/share/doc/hangar
EOF
rpmbuild -bb --define "_topdir $root/rpm" "$root/rpm/SPECS/hangar.spec"
cp "$root"/rpm/RPMS/x86_64/hangar-*.rpm "$out/$name.rpm"
