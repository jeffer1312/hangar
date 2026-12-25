#!/usr/bin/env bash
# Confere o scripts/podar-target num target falso: o que sai e o que fica em cada modo.
# Usage: ./scripts/test-podar-target.sh
set -uo pipefail

P="$(cd "$(dirname "$0")" && pwd)/podar-target"
falhou=0

# Data de "$1 horas atrás" no formato do `touch -t`, com o `date` do GNU ou do BSD.
horas_atras() {
    local t=$(( $(date +%s) - $1 * 3600 ))
    date -d "@$t" +%Y%m%d%H%M.%S 2>/dev/null || date -r "$t" +%Y%m%d%H%M.%S
}

arquivo() {   # $1 = caminho, $2 = idade em horas ("" = agora), $3 = x para executável
    mkdir -p "$(dirname "$1")"
    head -c 4096 /dev/urandom > "$1"
    [[ -z "${2:-}" ]] || touch -t "$(horas_atras "$2")" "$1"
    [[ "${3:-}" != x ]] || chmod +x "$1"
}

sobrou() {   # $1 = raiz; imprime os arquivos restantes, relativos, numa linha
    (cd "$1" && find . -type f | sed 's|^\./||' | LC_ALL=C sort | tr '\n' ' ')
}

confere() {   # $1 = rótulo, $2 = obtido, $3 = esperado
    [[ "$2" == "$3" ]] || { printf 'FALHOU %s\n  sobrou:   "%s"\n  esperado: "%s"\n' "$1" "$2" "$3"; falhou=1; }
}

# ── máquina: por nome, a cópia mais nova e as do mesmo build; as velhas saem ──────────────────
d="$(mktemp -d)"
t="$d/target/debug"
arquivo "$t/deps/it-aaaaaaaaaaaaaaaa" "" x                       # executável de teste atual
arquivo "$t/deps/it-aaaaaaaaaaaaaaaa.d"
arquivo "$t/deps/it-bbbbbbbbbbbbbbbb" 72 x             # cópia velha do mesmo teste
arquivo "$t/deps/it-bbbbbbbbbbbbbbbb.d" 72
arquivo "$t/deps/hangar_server-cccccccccccccccc" "" x            # bin e teste unitário do mesmo build
arquivo "$t/deps/hangar_server-dddddddddddddddd" 2 x
arquivo "$t/deps/hangar_server-eeeeeeeeeeeeeeee" 120 x
arquivo "$t/deps/proxy-ffffffffffffffff" 216 x          # sozinho: fica, mesmo velho
arquivo "$t/deps/libserde-1111111111111111.rlib" 216    # biblioteca nunca sai
arquivo "$t/deps/libserde-2222222222222222.rlib"
arquivo "$t/deps/libserde_derive-3333333333333333.so" 216 x
arquivo "$t/deps/libserde_derive-4444444444444444.so" "" x
arquivo "$t/incremental/hangar_server-1abc/s-novo/a"
arquivo "$t/incremental/hangar_server-2def/s-velho/a" 96
touch -t "$(horas_atras 96)" "$t/incremental/hangar_server-2def"
arquivo "$t/incremental/it-3ghi/s/a" 96
touch -t "$(horas_atras 96)" "$t/incremental/it-3ghi"
"$P" "$d/target" >/dev/null || { echo "FALHOU podar-target saiu com erro (máquina)"; falhou=1; }
confere "máquina" "$(sobrou "$t")" "deps/hangar_server-cccccccccccccccc deps/hangar_server-dddddddddddddddd deps/it-aaaaaaaaaaaaaaaa deps/it-aaaaaaaaaaaaaaaa.d deps/libserde-1111111111111111.rlib deps/libserde-2222222222222222.rlib deps/libserde_derive-3333333333333333.so deps/libserde_derive-4444444444444444.so deps/proxy-ffffffffffffffff incremental/hangar_server-1abc/s-novo/a incremental/it-3ghi/s/a "
rm -rf "$d"

# ── máquina, layout novo (build/<pacote>/<hash>/): a unidade velha sai inteira ────────────────
d="$(mktemp -d)"
t="$d/target/debug"
arquivo "$t/build/hangar-server/aaaaaaaaaaaaaaaa/out/it-aaaaaaaaaaaaaaaa" "" x           # teste atual
arquivo "$t/build/hangar-server/aaaaaaaaaaaaaaaa/fingerprint/test-it"
arquivo "$t/build/hangar-server/bbbbbbbbbbbbbbbb/out/it-bbbbbbbbbbbbbbbb" 72 x           # cópia velha do mesmo teste
arquivo "$t/build/hangar-server/bbbbbbbbbbbbbbbb/out/it-bbbbbbbbbbbbbbbb.d" 72
arquivo "$t/build/hangar-server/bbbbbbbbbbbbbbbb/fingerprint/test-it" 72
arquivo "$t/build/hangar-server/cccccccccccccccc/out/hangar_server" "" x                 # binário não leva hash no nome
arquivo "$t/build/hangar-server/dddddddddddddddd/out/hangar_server" 120 x
arquivo "$t/build/hangar-server/eeeeeeeeeeeeeeee/out/libhangar_server-eeeeeeeeeeeeeeee.rlib" 216   # biblioteca nunca sai
arquivo "$t/build/hangar-cano/ffffffffffffffff/out/it-ffffffffffffffff" 216 x            # `it` de outro pacote, sozinho
arquivo "$t/build/serde_derive/1111111111111111/out/libserde_derive-1111111111111111.so" 216 x
arquivo "$t/build/ring/2222222222222222/out/build_script_build" 216 x                    # script de build fica
arquivo "$t/build/ring/3333333333333333/out/build_script_build" "" x
arquivo "$t/build/ring-4444444444444444/out/bin/gerado" 216 x                            # saída de script do layout antigo
"$P" "$d/target" >/dev/null || { echo "FALHOU podar-target saiu com erro (máquina, layout novo)"; falhou=1; }
confere "máquina, layout novo" "$(sobrou "$t")" "build/hangar-cano/ffffffffffffffff/out/it-ffffffffffffffff build/hangar-server/aaaaaaaaaaaaaaaa/fingerprint/test-it build/hangar-server/aaaaaaaaaaaaaaaa/out/it-aaaaaaaaaaaaaaaa build/hangar-server/cccccccccccccccc/out/hangar_server build/hangar-server/eeeeeeeeeeeeeeee/out/libhangar_server-eeeeeeeeeeeeeeee.rlib build/ring-4444444444444444/out/bin/gerado build/ring/2222222222222222/out/build_script_build build/ring/3333333333333333/out/build_script_build build/serde_derive/1111111111111111/out/libserde_derive-1111111111111111.so "
rm -rf "$d"

# ── cache do CI: sai tudo do workspace, ficam as dependências de terceiros ────────────────────
d="$(mktemp -d)"
mkdir -p "$d/ws/membro/src"
cat > "$d/ws/Cargo.toml" <<'EOF'
[workspace]
resolver = "3"
members = ["membro"]
EOF
cat > "$d/ws/membro/Cargo.toml" <<'EOF'
[package]
name = "hangar-membro"
version = "0.1.0"
edition = "2024"

[[bin]]
name = "hangar-membro"
path = "src/main.rs"

[[test]]
name = "it"
path = "src/it.rs"

[[test]]
name = "http"
path = "src/http.rs"
EOF
touch "$d/ws/membro/src/main.rs" "$d/ws/membro/src/it.rs" "$d/ws/membro/src/http.rs"
for perfil in debug dist x86_64-unknown-linux-gnu/dist; do
    t="$d/ws/target/$perfil"
    arquivo "$t/hangar-membro" "" x
    arquivo "$t/hangar-membro.d"
    arquivo "$t/deps/hangar_membro-aaaaaaaaaaaaaaaa" "" x
    arquivo "$t/deps/it-bbbbbbbbbbbbbbbb" "" x
    arquivo "$t/deps/it-bbbbbbbbbbbbbbbb.d"
    arquivo "$t/deps/libserde-1111111111111111.rlib"
    arquivo "$t/.fingerprint/hangar-membro-aaaaaaaaaaaaaaaa/x"
    arquivo "$t/.fingerprint/serde-1111111111111111/x"
    arquivo "$t/build/hangar-membro-aaaaaaaaaaaaaaaa/out"
    arquivo "$t/build/ring-2222222222222222/out"
    arquivo "$t/build/hangar-membro/dddddddddddddddd/out/it-dddddddddddddddd" "" x   # layout novo
    arquivo "$t/build/hangar-membro/dddddddddddddddd/fingerprint/x"
    arquivo "$t/build/serde/3333333333333333/out/libserde-3333333333333333.rlib"
    arquivo "$t/deps/http-7777777777777777" "" x                              # teste do membro, e a dependência homônima
    arquivo "$t/deps/libhttp-8888888888888888.rlib"
    arquivo "$t/.fingerprint/http-8888888888888888/x"
    arquivo "$t/build/http/8888888888888888/out/libhttp-8888888888888888.rlib"
    arquivo "$t/.fingerprint/hangar-membro-extra-5555555555555555/x"            # dependência com o mesmo prefixo
    arquivo "$t/build/hangar-membro-extra-5555555555555555/out"
    arquivo "$t/build/hangar-membro-extra/6666666666666666/out/libhangar_membro_extra-6666666666666666.rlib"
    arquivo "$t/incremental/hangar_membro-1abc/s/a"
    arquivo "$t/examples/exemplo-cccccccccccccccc" "" x
done
# O jq do Windows fecha as linhas com CRLF: aqui um intermediário faz o mesmo em qualquer sistema.
mkdir "$d/bin"
printf '#!/usr/bin/env bash\nset -o pipefail\n%q "$@" | sed "s/\$/\r/"\n' "$(command -v jq)" > "$d/bin/jq"
chmod +x "$d/bin/jq"
PATH="$d/bin:$PATH" "$P" --cache "$d/ws/target" >/dev/null || { echo "FALHOU podar-target saiu com erro (cache)"; falhou=1; }
for perfil in debug dist x86_64-unknown-linux-gnu/dist; do
    confere "cache $perfil" "$(sobrou "$d/ws/target/$perfil")" ".fingerprint/hangar-membro-extra-5555555555555555/x .fingerprint/http-8888888888888888/x .fingerprint/serde-1111111111111111/x build/hangar-membro-extra-5555555555555555/out build/hangar-membro-extra/6666666666666666/out/libhangar_membro_extra-6666666666666666.rlib build/http/8888888888888888/out/libhttp-8888888888888888.rlib build/ring-2222222222222222/out build/serde/3333333333333333/out/libserde-3333333333333333.rlib deps/libhttp-8888888888888888.rlib deps/libserde-1111111111111111.rlib "
done
rm -rf "$d"

(( falhou )) && exit 1
echo "ok: podar-target"
