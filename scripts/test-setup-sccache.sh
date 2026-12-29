#!/usr/bin/env bash
# Confere o RUSTC_WRAPPER que o scripts/setup-sccache.sh exporta, com um sccache falso no lugar do baixado:
# no Linux ele tira CARGO_PRIMARY_PACKAGE e repassa as outras variáveis, argumentos e código de saída; no Windows vai o sccache
# direto; e sccache que não sobe ou intermediário que não grava não derrubam o passo.
# Usage: ./scripts/test-setup-sccache.sh
set -uo pipefail

S="$(realpath "$(dirname "$0")/setup-sccache.sh")"
falhou=0
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
versao="$(sed -n 's/^VERSION="\(.*\)"$/\1/p' "$S")"

# prepara <caso> <binário>: pasta com espaço e o sccache falso já "baixado".
prepara() {
    raiz="$tmp/$1 dir"
    dest="$raiz/hangar-sccache-$versao"
    mkdir -p "$dest"
    cat > "$dest/$2" <<'EOF'
#!/usr/bin/env bash
[[ "${1:-}" == --start-server ]] && exit "${FAKE_START:-0}"
echo "primary=${CARGO_PRIMARY_PACKAGE-ausente} args=$*"
[[ "${1:-}" == rustc ]] && exit 7
[[ "${1:-}" == hifen ]] && { env | grep '^CARGO_BIN_EXE_a-b='; exit; }
exit 0
EOF
    chmod +x "$dest/$2"
    : > "$raiz/env"
}
roda() {
    env RUNNER_OS="$1" RUNNER_ARCH=X64 RUNNER_TEMP="$raiz" GITHUB_ENV="$raiz/env" GITHUB_PATH="$raiz/path" \
        SCCACHE_BUCKET=b SCCACHE_ENDPOINT=e AWS_ACCESS_KEY_ID=k AWS_SECRET_ACCESS_KEY=s \
        bash "$S" --read-only > "$raiz/log" 2>&1 || { echo "FALHOU $raiz: o passo saiu com erro"; falhou=1; }
    wrapper="$(sed -n 's/^RUSTC_WRAPPER=//p' "$raiz/env")"
}
confere() { [[ "$2" == "$3" ]] || { echo "FALHOU $1: \"$2\", esperado \"$3\""; falhou=1; }; }

prepara linux sccache; roda Linux
confere "macros no cache" "$(grep -c '^SCCACHE_CACHE_PROC_MACROS=1$' "$raiz/env")" 1
confere "nome que o crate cc reconhece" "$(basename "$wrapper")" sccache
saida="$(CARGO_PRIMARY_PACKAGE=1 "$wrapper" rustc "a b")"; codigo=$?
confere "variável e argumentos" "$saida" "primary=ausente args=rustc a b"
confere "código de saída" "$codigo" 7
confere "variável com hífen no nome" "$(env 'CARGO_BIN_EXE_a-b=/x' "$wrapper" hifen | tail -n 1)" "CARGO_BIN_EXE_a-b=/x"
confere "--show-stats" "$("$wrapper" --show-stats)" "primary=ausente args=--show-stats"

prepara windows sccache.exe; roda Windows
confere "Windows sem intermediário" "$(basename "$wrapper")" sccache.exe

prepara sem-gravar sccache; : > "$dest/wrapper"; roda Linux
confere "intermediário que não grava" "$wrapper" "$dest/sccache"

prepara parado sccache; FAKE_START=1 roda Linux
confere "sccache que não sobe" "$wrapper" ""

(( falhou )) || echo "ok"
exit "$falhou"
