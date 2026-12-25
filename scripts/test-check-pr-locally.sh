#!/usr/bin/env bash
# Confere o scripts/check-pr-locally num repositório descartável: roda todas as travas de diff do portão, junta as
# falhas num resumo só, usa a origin/main como base padrão e confere a descrição por arquivo ou pelo gh.
# Usage: bash scripts/test-check-pr-locally.sh
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CHECK="$ROOT/scripts/check-pr-locally"
failed=0

export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
unset GITHUB_ACTIONS HANGAR_SEM_PASSO HANGAR_SEM_CLIENT_API

dir="$(mktemp -d)"
trap 'rm -rf "$dir"' EXIT
cd "$dir" || exit 1
git init -q -b main .

commit() { git add -A && git commit -q --no-verify -m "$1"; }

# $1 = rótulo, $2 = saída esperada, $3 = trecho que a saída precisa ter (vazio: nenhum), resto = argumentos.
check_case() {
    local label="$1" expected="$2" needle="$3" got out
    shift 3
    out="$(bash "$CHECK" "$@" 2>&1)"; got=$?
    if [[ "$got" != "$expected" ]]; then
        printf 'FALHOU %s: saiu %s, esperado %s\n%s\n' "$label" "$got" "$expected" "$out"
        failed=1
    elif [[ -n "$needle" ]] && ! grep -qF -- "$needle" <<<"$out"; then
        printf 'FALHOU %s: a saída não traz "%s"\n%s\n' "$label" "$needle" "$out"
        failed=1
    else
        printf 'ok %s\n' "$label"
    fi
}

mkdir -p crates/x/src docs
echo 'fn b() {}' > crates/x/src/lib.rs
echo 'x' > README.md
commit base
base="$(git rev-parse HEAD)"

git checkout -q -b clean "$base"
echo 'y' >> README.md; commit 'docs: readme'
check_case "só docs → 0" 0 "" --base "$base"

git checkout -q -b feature "$base"
echo 'fn c() {}' >> crates/x/src/lib.rs; commit 'feat(x): recurso novo'
check_case "feat sem novidade → 1, nomeada no resumo" 1 "falhou: novidade" --base "$base"

git checkout -q -b two "$base"
echo 'claude-pocket' > notes.txt; commit 'fix: nome'
echo 'fn c() {}' >> crates/x/src/lib.rs; commit 'feat(x): recurso novo'
check_case "duas travas falham → as duas no resumo (regras)" 1 "falhou: regras do diff" --base "$base"
check_case "duas travas falham → as duas no resumo (novidade)" 1 "falhou: novidade" --base "$base"

git checkout -q clean
git update-ref refs/remotes/origin/main "$base"
check_case "sem --base usa a origin/main" 0 ""
git checkout -q feature
check_case "sem --base usa a origin/main e cobra o intervalo dela" 1 "falhou: novidade"

git checkout -q clean
printf '## Resumo\nx\n' > "$dir/sem.md"
printf '## Resumo\nx\n\n## Revisão local\nabc123\n' > "$dir/com.md"
check_case "descrição sem Revisão local → 1" 1 "falhou: descrição" --body-file "$dir/sem.md"
check_case "descrição com Revisão local → 0" 0 "" --body-file "$dir/com.md"
check_case "arquivo de descrição ausente → 2" 2 "" --body-file "$dir/nao-existe.md"

mkdir -p "$dir/bin"
printf '#!/usr/bin/env bash\n[[ "$*" == "pr view 7 --json body --jq .body" ]] && cat "%s" && exit 0\nexit 1\n' "$dir/com.md" > "$dir/bin/gh"
chmod +x "$dir/bin/gh"
PATH="$dir/bin:$PATH" check_case "--pr lê a descrição pelo gh" 0 "" --pr 7
PATH="$dir/bin:$PATH" check_case "--pr que o gh não lê → 1" 1 "falhou: descrição" --pr 8

check_case "base inexistente → 2" 2 "" --base nao-existe
check_case "opção desconhecida → 2" 2 "" --qualquer

git checkout -q feature
out="$(bash "$CHECK" --quiet --base "$base" 2>&1)"
if grep -q ': ok$' <<<"$out" || ! grep -qF 'falhou: novidade' <<<"$out"; then
    printf 'FALHOU --quiet mostra só o que falhou\n%s\n' "$out"; failed=1
else
    printf 'ok --quiet mostra só o que falhou\n'
fi

# O outro hook do .claude/settings.json: o aviso só chega ao agente como JSON no stdout.
core_notice() { jq -n --arg f "$1" '{tool_input: {file_path: $f}}' | node "$ROOT/scripts/hook-core-tocado.mjs"; }
if core_notice '/x/packages/core/src/a.ts' |
        jq -e '.hookSpecificOutput | .hookEventName == "PostToolUse" and (.additionalContext | contains("npm run check"))' >/dev/null &&
    [[ -z "$(core_notice '/x/frontend/src/a.ts')$(core_notice '/x/packages/core/src/paraglide/a.js')" ]]; then
    printf 'ok hook do core avisa o agente só no packages/core\n'
else
    printf 'FALHOU hook do core avisa o agente só no packages/core\n'; failed=1
fi

(( failed )) && { echo "test-check-pr-locally: FALHOU"; exit 1; }
echo "test-check-pr-locally: ok"
