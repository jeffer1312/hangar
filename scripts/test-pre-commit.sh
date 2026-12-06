#!/usr/bin/env bash
# Confere a trava de vazamento (scripts/hooks/pre-commit) num repositório descartável, inclusive no
# commit de merge, que só deve recusar o que nasceu na resolução.
# Usage: bash scripts/test-pre-commit.sh
set -uo pipefail

RAIZ="$(cd "$(dirname "$0")/.." && pwd)"
HOOK="$RAIZ/scripts/hooks/pre-commit"
falhou=0

d="$(mktemp -d)"
trap 'rm -rf "$d"' EXIT
# Nada da máquina entra: config global, padrões privados e hooks.
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 HOME="$d/home" XDG_CONFIG_HOME="$d/home/.config"
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
mkdir -p "$d/repo" "$HOME"
cd "$d/repo" || exit 1
git init -q -b main .

# Valor de exemplo montado em partes, para este arquivo não casar o padrão.
CHAVE="AKIA""EXAMPLEEXAMPLE12"

commit() { git add -A && git commit -q --no-verify -m "$1"; }

confere() {   # $1 = rótulo, $2 = saída esperada
    local obtido
    bash "$HOOK" >/dev/null 2>&1; obtido=$?
    if [[ "$obtido" != "$2" ]]; then
        printf 'FALHOU %s: saiu %s, esperado %s\n' "$1" "$obtido" "$2"
        falhou=1
    else
        printf 'ok %s\n' "$1"
    fi
}

echo base > README.md
commit base
git checkout -q -b pr
echo 'da branch' > pr.txt
commit 'na branch'
git checkout -q main
echo "chave = $CHAVE" > publicado.txt
commit 'na main'

git checkout -q pr
echo "chave = $CHAVE" > fora.txt
git add fora.txt
confere "fora de merge, linha nova com o padrão → 1" 1
git rm -q --cached fora.txt && rm fora.txt

git merge -q --no-ff --no-commit main >/dev/null 2>&1
confere "merge que só traz o que a main já tem → 0" 0

echo "outra = $CHAVE" >> pr.txt
git add pr.txt
confere "merge com linha nova com o padrão na resolução → 1" 1

(( falhou )) && { echo "test-pre-commit: FALHOU"; exit 1; }
echo "test-pre-commit: ok"
