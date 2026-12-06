#!/usr/bin/env bash
# Confere a trava de vazamento (scripts/hooks/pre-commit) num repositório descartável, inclusive no
# commit de merge, que só deve recusar o que nasceu na resolução ou o que nunca foi publicado.
# Usage: bash scripts/test-pre-commit.sh
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
HOOK="$ROOT/scripts/hooks/pre-commit"
failed=0

d="$(mktemp -d)"
trap 'rm -rf "$d"' EXIT
# Nada da máquina entra: config global, padrões privados, hooks e o repositório de quem chamou.
unset GIT_DIR GIT_COMMON_DIR GIT_INDEX_FILE GIT_WORK_TREE GIT_PREFIX
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 HOME="$d/home" XDG_CONFIG_HOME="$d/home/.config"
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
mkdir -p "$d/repo" "$HOME"
git init -q --bare "$d/origin.git"
cd "$d/repo" || exit 1
git init -q -b main .
git remote add origin "$d/origin.git"

# Valor de exemplo montado em partes, para este arquivo não casar o padrão.
KEY="AKIA""EXAMPLEEXAMPLE12"

commit() { git add -A && git commit -q --no-verify -m "$1"; }

check_case() {   # $1 = rótulo, $2 = saída esperada; recusa só vale pelo padrão, não por erro de leitura
    local got out
    out="$(bash "$HOOK" 2>&1)"; got=$?
    [[ "$got" == 1 && "$out" != *"chave AWS"* ]] && got="1 sem o padrão: $out"
    if [[ "$got" != "$2" ]]; then
        printf 'FALHOU %s: saiu %s, esperado %s\n' "$1" "$got" "$2"
        failed=1
    else
        printf 'ok %s\n' "$1"
    fi
}

merge_staged() {   # $1 = branch; sem MERGE_HEAD o caso de merge passaria pelo caminho comum
    git merge -q --no-ff --no-commit "$1" >/dev/null 2>&1
    if ! git rev-parse -q --verify MERGE_HEAD >/dev/null; then
        echo "FALHOU merge de $1 não ficou pendente"
        exit 1
    fi
}

echo base > README.md
commit base
git checkout -q -b pr
echo 'da branch' > pr.txt
commit 'na branch'
git checkout -q main
echo "chave = $KEY" > publicado.txt
commit 'na main'
git push -q origin main 2>/dev/null
git fetch -q origin

git checkout -q pr
echo "chave = $KEY" > fora.txt
git add fora.txt
check_case "fora de merge, linha nova com o padrão → 1" 1
git rm -q --cached fora.txt && rm fora.txt

merge_staged main
check_case "merge que só traz o que a main publicada já tem → 0" 0

echo "outra = $KEY" >> pr.txt
git add pr.txt
check_case "merge com linha nova com o padrão na resolução → 1" 1
git merge --abort

git checkout -q -b local main~1
echo "local = $KEY" > local.txt
commit 'só local, sem passar pela trava'
git checkout -q pr
merge_staged local
check_case "merge de branch nunca publicada com o padrão → 1" 1

(( failed )) && { echo "test-pre-commit: FALHOU"; exit 1; }
echo "test-pre-commit: ok"
