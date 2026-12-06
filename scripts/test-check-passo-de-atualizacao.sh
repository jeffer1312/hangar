#!/usr/bin/env bash
# Confere o scripts/check-passo-de-atualizacao.sh --staged num repositório descartável, inclusive no
# commit de merge, que só deve cobrar o que nasceu na resolução ou o que nunca foi publicado.
# Usage: bash scripts/test-check-passo-de-atualizacao.sh
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CHECK="$ROOT/scripts/check-passo-de-atualizacao.sh"
failed=0

d="$(mktemp -d)"
trap 'rm -rf "$d"' EXIT
# Nada da máquina entra: config global, hooks e o repositório de quem chamou.
unset GIT_DIR GIT_COMMON_DIR GIT_INDEX_FILE GIT_WORK_TREE GIT_PREFIX HANGAR_SEM_PASSO
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 HOME="$d/home" XDG_CONFIG_HOME="$d/home/.config"
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
mkdir -p "$d/repo/scripts" "$HOME"
git init -q --bare "$d/origin.git"
cd "$d/repo" || exit 1
git init -q -b main .
git remote add origin "$d/origin.git"

commit() { git add -A && git commit -q --no-verify -m "$1"; }

check_case() {   # $1 = rótulo, $2 = saída esperada; cobrança só vale pelo aviso, não por erro
    local got out
    out="$(bash "$CHECK" --staged 2>&1)"; got=$?
    [[ "$got" == 1 && "$out" != *"falta o passo de atualização"* ]] && got="1 sem o aviso: $out"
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
printf 'echo a\necho b\necho c\necho d\necho e\n' > scripts/comum.sh
commit base
git checkout -q -b pr
echo 'da branch' > pr.txt
printf 'if x; then\n    echo pr\nfi\n' >> scripts/comum.sh
commit 'na branch'
git checkout -q main
echo 'echo publicado' > scripts/publicado.sh
{ printf 'if y; then\n    echo main\nfi\n'; cat scripts/comum.sh; } > scripts/comum.tmp
mv scripts/comum.tmp scripts/comum.sh
commit 'na main'
git push -q origin main 2>/dev/null
git fetch -q origin

git checkout -q pr
mkdir -p scripts
echo 'echo fora' > scripts/fora.sh
git add scripts/fora.sh
check_case "fora de merge, script novo → 1" 1
git rm -q --cached scripts/fora.sh && rm scripts/fora.sh

merge_staged main
check_case "merge que só traz da main publicada, inclusive o script que os dois lados mexeram → 0" 0
git merge --abort

git checkout -q main
mkdir -p docs/atualizacoes
echo 'passo da main' > docs/atualizacoes/2026-01-01-da-main.md
commit 'passo na main'
git push -q origin main 2>/dev/null
git fetch -q origin
git checkout -q pr
merge_staged main

echo 'echo resolucao' > scripts/resolucao.sh
git add scripts/resolucao.sh
check_case "merge com script novo escrito na resolução, passo só da main → 1" 1

echo 'passo da resolução' > docs/atualizacoes/2026-01-02-da-resolucao.md
git add docs/atualizacoes/2026-01-02-da-resolucao.md
check_case "merge com script e passo escritos na resolução → 0" 0
git merge --abort
rm -f scripts/resolucao.sh docs/atualizacoes/2026-01-02-da-resolucao.md

merge_staged main
grep -v 'echo main' scripts/comum.sh > scripts/comum.tmp && cat scripts/comum.tmp > scripts/comum.sh && rm scripts/comum.tmp
git add scripts/comum.sh
check_case "merge que só apaga na resolução uma linha que a main trouxe → 1" 1
git merge --abort

git checkout -q -b local main~1
mkdir -p scripts
echo 'echo local' > scripts/local.sh
commit 'só local, sem passar pela trava'
git checkout -q pr
merge_staged local
check_case "merge de branch nunca publicada com script novo → 1" 1

(( failed )) && { echo "test-check-passo-de-atualizacao: FALHOU"; exit 1; }
echo "test-check-passo-de-atualizacao: ok"
