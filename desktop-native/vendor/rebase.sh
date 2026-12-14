#!/usr/bin/env bash
# Reaplica os ajustes do Hangar numa versão nova de um crate vendorizado, e exporta os ajustes como patch.
#
#   vendor/rebase.sh bump <crate> <versão-atual> <versão-nova> [<crate-novo>...]
#       baixa as duas versões originais do crates.io, cria vendor/<crate-novo>-<nova> a partir da original nova e funde
#       cada ajuste nosso por 3 vias (original atual → nossa cópia → original nova). Arquivo que o upstream não tocou
#       entra limpo; onde os dois mexeram ficam marcadores <<<<<<< upstream / >>>>>>> ours para resolver à mão.
#       Crate renomeado ou dividido: passar os nomes novos; cada arquivo vai para o primeiro que tiver o mesmo caminho,
#       e o que mudou de lugar segue vendor/renomeados.txt. Não apaga a cópia atual nem mexe no Cargo.toml.
#   vendor/rebase.sh export [<crate>-<versão> ...]
#       regrava vendor/patches/<crate>-<versão>.patch = diff da original do crates.io para a nossa cópia.
#       Sem argumento, exporta todas as cópias de vendor/. Rodar depois de qualquer mudança num crate vendorizado.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
cache=${REBASE_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/hangar-vendor}
mkdir -p "$cache" "$here/patches"

pristine() { # <crate> <versão> → imprime o diretório da original extraída
    local dir="$cache/$1-$2"
    if [ ! -d "$dir" ]; then
        curl -fsSL "https://crates.io/api/v1/crates/$1/$2/download" | tar -xz -C "$cache"
    fi
    printf '%s\n' "$dir"
}

# Ruído de empacotamento do crates.io, fora dos ajustes.
noise() { case "$1" in .cargo_vcs_info.json|.cargo-ok|Cargo.lock|Cargo.toml.orig) return 0;; esac; return 1; }

export_one() { # <crate>-<versão>
    local copy=$1 crate=${1%-*} version=${1##*-} orig out
    orig=$(pristine "$crate" "$version")
    out="$here/patches/$copy.patch"
    # Sem data nos cabeçalhos: o patch só muda quando o ajuste muda.
    (cd "$cache" && diff -ruN -x .cargo_vcs_info.json -x .cargo-ok -x Cargo.lock -x Cargo.toml.orig \
        "$copy" "$here/$copy" | sed -E "s#$here/##g; s/^((---|\+\+\+) [^\t]+)\t.*/\1/") > "$out" || true
    echo "$out: $(grep -c '^+++ ' "$out") arquivos"
}

# Destino de um arquivo nosso em crate renomeado: linha "<crate>/<caminho> <crate-novo>/<caminho>".
renamed() { # <crate> <caminho>
    [ -f "$here/renomeados.txt" ] || return 1
    awk -v k="$1/$2" '$1 == k { print $2; found = 1 } END { exit !found }' "$here/renomeados.txt"
}

bump() { # <crate> <atual> <nova> [<crate-novo>...]
    local crate=$1 old=$2 new=$3 ours="$here/$1-$2" o t rel to tcrate trel
    shift 3
    local targets=("$@"); [ ${#targets[@]} -gt 0 ] || targets=("$crate")
    [ -d "$ours" ] || { echo "sem cópia em $ours" >&2; exit 1; }
    for t in "${targets[@]}"; do
        [ -e "$here/$t-$new" ] && { echo "$here/$t-$new já existe" >&2; exit 1; }
    done
    o=$(pristine "$crate" "$old")
    for t in "${targets[@]}"; do cp -a "$(pristine "$t" "$new")" "$here/$t-$new"; done
    (cd "$ours" && find . -type f -printf '%P\n') | while read -r rel; do
        noise "$(basename "$rel")" && continue
        [ -e "$o/$rel" ] && cmp -s "$o/$rel" "$ours/$rel" && continue
        to=""
        if to=$(renamed "$crate" "$rel"); then
            tcrate=${to%%/*}; trel=${to#*/}
        else
            tcrate=""; trel=$rel
            for t in "${targets[@]}"; do
                if [ -e "$cache/$t-$new/$rel" ]; then tcrate=$t; break; fi
            done
            if [ -z "$tcrate" ] && [ ! -e "$o/$rel" ]; then tcrate=${targets[0]}; fi
        fi
        if [ -z "$tcrate" ]; then echo "SUMIU      $rel (o upstream removeu; portar à mão)"; continue; fi
        local dest="$here/$tcrate-$new/$trel"
        if [ ! -e "$o/$rel" ]; then
            mkdir -p "$(dirname "$dest")"; cp "$ours/$rel" "$dest"; echo "nosso      $rel → $tcrate/$trel"
        elif [ ! -e "$dest" ]; then
            echo "SUMIU      $rel → $tcrate/$trel não existe (portar à mão)"
        elif git merge-file -L upstream -L "orig-$old" -L ours "$dest" "$o/$rel" "$ours/$rel"; then
            echo "limpo      $rel → $tcrate/$trel"
        else
            echo "CONFLITO   $rel → $tcrate/$trel"
        fi
    done
    echo "Resolva os CONFLITO, confira os limpos contra o que o upstream mudou, depois: $0 export <crate-novo>-$new"
}

case "${1:-}" in
    bump) shift; bump "$@" ;;
    export) shift
        if [ $# -eq 0 ]; then set -- $(cd "$here" && ls -d */ | tr -d / | grep -v '^patches$'); fi
        for copy in "$@"; do export_one "$copy"; done ;;
    *) sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac
