#!/usr/bin/env bash
# Instala o sccache pinado (sha256 conferido) e inicia o daemon apontado para o bucket R2.
#
# Uso: scripts/setup-sccache.sh [--read-only]
#
# Requer no ambiente do passo: SCCACHE_BUCKET, SCCACHE_ENDPOINT, AWS_ACCESS_KEY_ID e
# AWS_SECRET_ACCESS_KEY. Se algum faltar (ex.: PR de fork) ou se o download/arranque falhar,
# sai com 0 sem ativar o wrapper para nunca derrubar o build.
# O daemon herda as credenciais só neste passo e fica de pé pelo job inteiro (SCCACHE_IDLE_TIMEOUT=0),
# sem expor as chaves S3 no $GITHUB_ENV dos passos de teste.
set -euo pipefail

VERSION="v0.21.0"
case "${1:-}" in
    "") RW_MODE="READ_WRITE" ;;
    "--read-only") RW_MODE="READ_ONLY" ;;
    *)
        echo "uso: $0 [--read-only]" >&2
        exit 2
        ;;
esac

if [[ -z "${SCCACHE_BUCKET:-}" || -z "${SCCACHE_ENDPOINT:-}" || -z "${AWS_ACCESS_KEY_ID:-}" || -z "${AWS_SECRET_ACCESS_KEY:-}" ]]; then
    if [[ "$RW_MODE" == "READ_WRITE" ]]; then
        echo "::warning::sccache: falta segredo no modo de escrita (bucket, endpoint ou a chave do ambiente sccache-rw); seguindo sem cache remoto."
    else
        echo "sccache: segredos ausentes; seguindo sem cache remoto."
    fi
    exit 0
fi

os="${RUNNER_OS:-$(uname -s)}"
arch="${RUNNER_ARCH:-$(uname -m)}"
case "$os:$arch" in
    Linux:X64|Linux:x86_64)
        target="x86_64-unknown-linux-musl"
        sha="178e37c0b0d48f8f95f72b6ea9e1f2c1327be93822dc98de36d25c851dc65c80"
        bin="sccache"
        ;;
    Windows:X64|Windows:x86_64|MINGW*:x86_64|MSYS*:x86_64)
        target="x86_64-pc-windows-msvc"
        sha="70c0123db19dca4599c572908846b974c4e1a24525e34a311ce2c6476504ca22"
        bin="sccache.exe"
        ;;
    macOS:ARM64|Darwin:arm64)
        target="aarch64-apple-darwin"
        sha="64d017986906adbec6cadbae46d3c43ede9ce9a330c5a79fc4f00aaa80abecb1"
        bin="sccache"
        ;;
    macOS:X64|Darwin:x86_64)
        target="x86_64-apple-darwin"
        sha="6147262d206bc0ab3ceff0bae4abdcbc22e9e0ff9993aea1f1d56217b84157de"
        bin="sccache"
        ;;
    *)
        echo "::warning::sccache: plataforma $os:$arch não suportada; seguindo sem cache remoto."
        exit 0
        ;;
esac

base_tmp="${RUNNER_TEMP:-/tmp}"
if command -v cygpath >/dev/null 2>&1; then
    base_tmp="$(cygpath -u "$base_tmp")"
fi
dest="${base_tmp}/hangar-sccache-${VERSION}"
exe="$dest/$bin"
if [[ ! -x "$exe" ]]; then
    mkdir -p "$dest"
    archive="$dest/sccache.tar.gz"
    url="https://github.com/mozilla/sccache/releases/download/${VERSION}/sccache-${VERSION}-${target}.tar.gz"
    if ! curl -fsSL --retry 3 --retry-all-errors --retry-delay 2 -o "$archive" "$url"; then
        rm -rf "$dest"
        echo "::warning::sccache: falha ao baixar ${url}; seguindo sem cache remoto."
        exit 0
    fi
    if command -v sha256sum >/dev/null 2>&1; then
        check_cmd=(sha256sum -c -)
    else
        check_cmd=(shasum -a 256 -c -)
    fi
    if ! printf '%s  %s\n' "$sha" "$archive" | "${check_cmd[@]}"; then
        rm -rf "$dest"
        echo "::warning::sccache: sha256 divergente para ${archive}; seguindo sem cache remoto."
        exit 0
    fi
    # Extrai relativo ao diretório de destino para o GNU tar no Windows não interpretar `D:` como host remoto.
    if ! (cd "$dest" && tar -xzf sccache.tar.gz --strip-components=1 "sccache-${VERSION}-${target}/${bin}"); then
        rm -rf "$dest"
        echo "::warning::sccache: falha ao extrair ${archive}; seguindo sem cache remoto."
        exit 0
    fi
    chmod +x "$exe"
    rm -f "$archive"
fi

export SCCACHE_REGION="auto"
export SCCACHE_S3_USE_SSL="true"
export SCCACHE_S3_KEY_PREFIX="${SCCACHE_S3_KEY_PREFIX:-v1}"
export SCCACHE_S3_RW_MODE="$RW_MODE"
export SCCACHE_IDLE_TIMEOUT="0"

if ! "$exe" --version; then
    echo "::warning::sccache não executa neste runner; seguindo sem cache remoto."
    exit 0
fi
# Para qualquer servidor anterior caso o runner reaproveite ambiente e sobe com o modo escolhido.
"$exe" --stop-server >/dev/null 2>&1 || true
if ! "$exe" --start-server; then
    echo "::warning::sccache não iniciou; seguindo sem cache remoto."
    exit 0
fi
"$exe" --show-stats || true

wrapper="$exe"
# O Cargo marca com CARGO_PRIMARY_PACKAGE os pacotes escolhidos no comando, e o sccache põe a variável na chave:
# o `-p` do PR não acertaria o que a main grava com `--workspace`. O intermediário a tira antes do sccache.
# Só Linux e macOS: no Windows o Cargo não executa script de shell como wrapper, e o Portão não compila lá.
# O arquivo precisa se chamar `sccache`: o crate `cc` só aproveita o RUSTC_WRAPPER para C por esse nome.
# Em bash, e não em sh: o dash do Ubuntu descarta variável com hífen no nome, e o Cargo passa CARGO_BIN_EXE_<bin>.
if [[ "$bin" == "sccache" ]]; then
    shim="$dest/wrapper/sccache"
    if mkdir -p "$dest/wrapper" &&
        printf '%s\n' '#!/usr/bin/env bash' 'unset CARGO_PRIMARY_PACKAGE' 'exec "${0%/*}/../sccache" "$@"' > "$shim" &&
        chmod +x "$shim" && "$shim" --version >/dev/null &&
        [[ "$(env 'HANGAR_TESTE-hifen=1' bash -c 'exec env')" == *'HANGAR_TESTE-hifen=1'* ]]; then
        wrapper="$shim"
    else
        echo "::warning::sccache: o intermediário não executa ou perde variáveis; seguindo com o sccache direto, com menos acertos no PR."
    fi
fi

export_dest="$dest"
export_exe="$wrapper"
if command -v cygpath >/dev/null 2>&1; then
    export_dest="$(cygpath -w "$dest")"
    export_exe="$(cygpath -w "$wrapper")"
fi

if [[ -n "${GITHUB_PATH:-}" ]]; then
    echo "$export_dest" >> "$GITHUB_PATH"
fi
if [[ -n "${GITHUB_ENV:-}" ]]; then
    echo "RUSTC_WRAPPER=$export_exe" >> "$GITHUB_ENV"
    echo "CARGO_INCREMENTAL=0" >> "$GITHUB_ENV"
fi
