#!/usr/bin/env bash
# Instala o app nativo do Hangar (desktop-native) da release `native-latest`, no pacote do sistema e
# do processador desta máquina, conferido pelo sha256 do manifesto antes de tocar em qualquer coisa.
# Máquina sem build na release sai 0 com aviso: o servidor segue, e o app do celular ou o de outro computador entra nele.
# Release que ainda não tem o build deste sistema sai 3: o app instalado continua.
# No Linux também garante o Chromium do navegador do painel (scripts/install-chromium.sh), e nos dois a libmpv do
# player de vídeo (scripts/install-libmpv.sh).
# Uso: scripts/install-native.sh [--forcar]   (sem --forcar, pula quando a versão instalada já é a da release)
#      scripts/install-native.sh --licenses  (só copia as licenças de terceiros desta versão para o app instalado)
set -euo pipefail
cd "$(dirname "$0")/.."

RELEASE=${HANGAR_NATIVE_UPDATE_URL:-https://github.com/jeffer1312/hangar/releases/download/native-latest}
MARCA_DIR="$HOME/.hangar/native"
MARCA="$MARCA_DIR/release.json"
FORCAR=0; [ "${1:-}" = --forcar ] && FORCAR=1
LICENSES_ONLY=0; [ "${1:-}" = --licenses ] && LICENSES_ONLY=1

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) PACOTE=Hangar-linux-x86_64.tar.gz; APP="$HOME/.local/bin/hangar-native" ;;
  Darwin-arm64) PACOTE=Hangar-macos-aarch64.zip; APP="$HOME/Applications/Hangar.app" ;;
  Darwin-x86_64) PACOTE=Hangar-macos-x86_64.zip; APP="$HOME/Applications/Hangar.app" ;;
  *) PACOTE= ;;
esac

marca() { mkdir -p "$MARCA_DIR"; printf '%s\n' "$1" > "$MARCA"; }
# Prova do passo do link hangar://: aqui (sem build, macOS) não há o que registrar, então a marca só diz "passo feito nesta máquina".
marca_esquema() { mkdir -p "$MARCA_DIR"; : > "$MARCA_DIR/scheme-hangar"; }
versao_de() { grep -o '"version": *"[^"]*"' "$1" 2>/dev/null | grep -o '[0-9][0-9.]*' || true; }

# Passo de atualização: as licenças saem desta versão (checkout ou pacote), sem depender da release nativa,
# que sai depois e às vezes sem algum sistema. Sem app instalado só fica a marca: passo de máquina sem prova
# desfaz a atualização, e a instalação futura do app já traz as licenças no pacote.
if [ "$LICENSES_ONLY" = 1 ]; then
  SOURCE=desktop-native/licenses
  FONTS=desktop-native/assets/fonts/LICENSES
  for d in "$SOURCE/rust-crates.txt" "$FONTS"; do
    [ -e "$d" ] || { echo "licenças de terceiros: $d não está nesta versão" >&2; exit 1; }
  done
  INSTALLED=0
  case "$PACOTE" in
    # O .deb e o .rpm põem o app em /usr/bin; o texto vai para a pasta do usuário, sem tocar em /usr.
    *.tar.gz) TARGET="${XDG_DATA_HOME:-$HOME/.local/share}/doc/hangar"
              { [ -e "$APP" ] || [ -e /usr/bin/hangar-native ]; } && INSTALLED=1 ;;
    *.zip) TARGET="$APP/Contents/Resources/licenses"; [ -e "$APP" ] && INSTALLED=1 ;;
    *) TARGET= ;;
  esac
  if [ "$INSTALLED" = 1 ]; then
    mkdir -p "$TARGET/fonts"
    cp "$SOURCE"/*.txt "$TARGET"/
    cp "$FONTS"/*.txt "$TARGET/fonts"/
  fi
  # Uma marca por passo que roda este modo: o das fontes e o das demais licenças.
  mkdir -p "$MARCA_DIR"; : > "$MARCA_DIR/font-licenses"; : > "$MARCA_DIR/third-party-licenses"
  exit 0
fi

if [ -z "$PACOTE" ]; then
  echo "app nativo: a release não tem build para $(uname -s) $(uname -m); use o app do celular ou o de outro computador"
  marca '{"sem_build": true}'; marca_esquema
  exit 0
fi
# O navegador do painel lateral é um Chromium sem janela: sem ele o app funciona, só sem a linha "Navegador".
# Por isso nunca para a instalação, e roda antes da checagem de versão para valer também em quem já está em dia.
case "$PACOTE" in *linux*) ./scripts/install-chromium.sh || true ;; esac
# A libmpv do player de vídeo: sem ela o vídeo abre no player do sistema. Mesmo motivo para vir antes da versão.
./scripts/install-libmpv.sh || true

TMP=$(mktemp -d); trap 'rm -rf "$TMP"' EXIT
# Transferência parada por um minuto desiste: sem isto um download preso segurava a instalação inteira.
baixa() { curl -fsSL --retry 2 --connect-timeout 15 --speed-limit 1024 --speed-time 60 -o "$2" "$1"; }

baixa "$RELEASE/native-latest.json" "$TMP/manifesto.json" \
  || { echo "app nativo: não consegui ler a release em $RELEASE" >&2; exit 1; }
VERSAO=$(versao_de "$TMP/manifesto.json")
if [ "$FORCAR" = 0 ] && [ -e "$APP" ] && [ -n "$VERSAO" ] && [ "$(versao_de "$MARCA")" = "$VERSAO" ]; then
  echo "app nativo já na versão $VERSAO"
  exit 0
fi
SHA=$(grep -o "\"$PACOTE\": *\"[0-9a-f]\{64\}\"" "$TMP/manifesto.json" | grep -o '[0-9a-f]\{64\}' || true)
if [ -z "$SHA" ]; then
  # Manifesto legível sem o build deste sistema (falhou no CI ou ainda não saiu): sai 3, que o instalador lê como
  # "o app instalado continua". Manifesto ilegível é falha.
  if [ -n "$VERSAO" ] && grep -q '"files": *{' "$TMP/manifesto.json"; then
    echo "app nativo: a release $VERSAO ainda não tem $PACOTE; o app instalado continua como está" >&2; exit 3
  fi
  echo "app nativo: $PACOTE não está no manifesto da release" >&2; exit 1
fi
baixa "$RELEASE/$PACOTE" "$TMP/$PACOTE" || { echo "app nativo: download de $PACOTE falhou" >&2; exit 1; }
LIDO=$({ sha256sum "$TMP/$PACOTE" 2>/dev/null || shasum -a 256 "$TMP/$PACOTE"; } | cut -d' ' -f1)
[ "$LIDO" = "$SHA" ] || { echo "app nativo: sha256 de $PACOTE não confere com a release; nada foi instalado" >&2; exit 1; }

case "$PACOTE" in
  *.tar.gz)
    tar -xzf "$TMP/$PACOTE" -C "$TMP"
    "$TMP/install-linux.sh" >/dev/null
    APPS="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
    # Atalho de instalação antiga, com o ícone velho: o dock escolhe qualquer um dos dois pela mesma classe de janela.
    rm -f "$APPS/hangar-native.desktop"
    if command -v update-desktop-database >/dev/null 2>&1; then update-desktop-database "$APPS" 2>/dev/null || true; fi
    ;;
  *.zip)
    mkdir -p "$TMP/app" "$HOME/Applications"
    unzip -q "$TMP/$PACOTE" -d "$TMP/app"
    # O anterior só sai depois que o novo entrou: se o pacote vier sem Hangar.app, o app de antes fica.
    [ -d "$TMP/app/Hangar.app" ] || { echo "app nativo: o pacote não trouxe Hangar.app; nada foi instalado" >&2; exit 1; }
    rm -rf "$APP.old"; [ -e "$APP" ] && mv "$APP" "$APP.old"
    if mv "$TMP/app/Hangar.app" "$APP"; then rm -rf "$APP.old"; else [ -e "$APP.old" ] && mv "$APP.old" "$APP"; exit 1; fi
    marca_esquema
    ;;
esac
# A marca é a prova do passo de atualização: só existe se o app ficou de fato no lugar.
[ -x "$APP" ] || [ -d "$APP" ] || { echo "app nativo: $APP não ficou no lugar; nada foi marcado" >&2; exit 1; }

# Primeira abertura já conectada ao backend desta máquina. Só quando o app ainda não tem conexão:
# a que a pessoa escolheu depois nunca é sobrescrita.
CFG="${XDG_CONFIG_HOME:-$HOME/.config}/hangar-native"
# Dados do usuário: `~/.hangar/config/` quando o arquivo está lá; senão a `backend/` (não migrada).
ENV_FILE="$HOME/.hangar/config/.env"
[ -e "$ENV_FILE" ] || ENV_FILE=backend/.env
TOKEN=$(grep '^CP_AUTH_TOKEN=' "$ENV_FILE" 2>/dev/null | tail -1 | cut -d= -f2- || true)
if [ ! -f "$CFG/connection.json" ] && [ -n "$TOKEN" ]; then
  PORTA=$(grep '^CP_PORT=' "$ENV_FILE" 2>/dev/null | tail -1 | cut -d= -f2- || true)
  mkdir -p "$CFG" && chmod 700 "$CFG"
  (umask 077; printf '{"address": "http://127.0.0.1:%s", "token": "%s"}\n' "${PORTA:-8765}" "$TOKEN" > "$CFG/connection.json")
elif [ ! -f "$CFG/connection.json" ]; then
  echo "app nativo: sem a senha do backend (CP_AUTH_TOKEN) em $ENV_FILE; na primeira abertura o app pede o endereço e a senha" >&2
fi

marca "$(cat "$TMP/manifesto.json")"
echo "app nativo $VERSAO instalado em $APP"
