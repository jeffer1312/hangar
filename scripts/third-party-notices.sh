#!/usr/bin/env bash
# Gera desktop-native/licenses/rust-crates.txt, os avisos das dependências Rust do app nativo, a partir do
# desktop-native/Cargo.lock com o cargo-about (versão fixa, binário publicado conferido pelo sha256).
# Uso: scripts/third-party-notices.sh           (regrava o arquivo)
#      scripts/third-party-notices.sh --check   (falha se o arquivo não for o que o Cargo.lock gera; o portão roda assim)
# Só Linux x86_64. A configuração fica em desktop-native/about.toml; dependência com licença fora da lista
# aceita ali faz a geração falhar.
set -euo pipefail
# De dentro do desktop-native: o cargo usa o toolchain fixado no rust-toolchain.toml de lá.
cd "$(dirname "$0")/../desktop-native"

VERSION=0.9.3
SHA256=3ad1e94ea1e63d69d1961f4fb15ccbbe9575d906111f96d2cb4dce6df48f71b4
ASSET=cargo-about-$VERSION-x86_64-unknown-linux-musl
OUTPUT=licenses/rust-crates.txt
CHECK=0; [ "${1:-}" = --check ] && CHECK=1

[ "$(uname -s)-$(uname -m)" = Linux-x86_64 ] || { echo "third-party-notices: só Linux x86_64" >&2; exit 2; }

tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
about="${XDG_CACHE_HOME:-$HOME/.cache}/hangar/$ASSET/cargo-about"
if [ ! -x "$about" ]; then
  curl -fsSL --retry 3 -o "$tmp/$ASSET.tar.gz" "https://github.com/EmbarkStudios/cargo-about/releases/download/$VERSION/$ASSET.tar.gz"
  echo "$SHA256  $tmp/$ASSET.tar.gz" | sha256sum -c --quiet
  tar -xzf "$tmp/$ASSET.tar.gz" -C "$tmp"
  install -Dm755 "$tmp/$ASSET/cargo-about" "$about"
fi

cargo fetch --locked
generated="$tmp/rust-crates.txt"
# --frozen: só os arquivos dos crates baixados, sem ir à rede atrás de licença, para a saída ser a mesma em toda máquina.
"$about" generate --frozen --fail -c about.toml -o "$generated" tools/third-party-notices.hbs
if [ "$CHECK" = 1 ]; then
  cmp -s "$generated" "$OUTPUT" || {
    echo "desktop-native/$OUTPUT não é o que o desktop-native/Cargo.lock gera: rode scripts/third-party-notices.sh e faça commit do resultado" >&2
    exit 1
  }
else
  mv "$generated" "$OUTPUT"
fi
