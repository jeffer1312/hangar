#!/usr/bin/env bash
# Os portões do CI (.github/workflows/ci.yml), na mesma ordem, pra rodar ANTES do push.
#
# Uso:  scripts/ci-gates.sh              # roda tudo
#       scripts/ci-gates.sh <de> <ate>   # só o que o intervalo de commits tocou
#
# Com intervalo, omp só roda se extensões OMP/Pi mudaram e front só se `frontend/` mudou — um push só de
# docs não paga minutos de teste. O pre-push chama com o intervalo que vai sair.
set -uo pipefail

# O git exporta GIT_DIR/GIT_WORK_TREE pro pre-push; herdados pelos testes que fazem
# `git init` em pastas temporárias, operariam no repo principal e falhariam só dentro do gancho.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_PREFIX

RAIZ="$(cd "$(dirname "$(realpath "$0")")/.." && pwd)"
cd "$RAIZ" || exit 1

# Node do .node-version, o mesmo do CI: com outro, o jsdom do vitest fica sem localStorage e o front
# quebra. Troca pelo fnm quando existe.
node_ci="$(tr -d '[:space:]v' < .node-version 2>/dev/null)"
node_atual="$(node -p 'process.versions.node.split(".")[0]' 2>/dev/null)"
if [[ -n "$node_ci" && "$node_atual" != "$node_ci" ]]; then
    # Só troca se o fnm tiver a versão: sem ela, o exec derrubaria o script antes do aviso.
    if [[ -z "${CI_GATES_NODE_TROCADO:-}" ]] && command -v fnm >/dev/null && \
        fnm exec --using="$node_ci" node -v >/dev/null 2>&1; then
        CI_GATES_NODE_TROCADO=1 exec fnm exec --using="$node_ci" "$RAIZ/scripts/ci-gates.sh" "$@"
    fi
    echo "ci-gates: o CI usa Node $node_ci e aqui roda o ${node_atual:-nenhum}; o front pode falhar só por isso" \
        "(fnm install $node_ci resolve)." >&2
fi

roda_omp=1; roda_front=1; roda_skill=1
if (( $# == 2 )); then
    # --no-renames: um arquivo movido pra fora de frontend/ ou omp tem que contar como mudança lá.
    mudados="$(git diff --name-only --no-renames "$1" "$2" -- . 2>/dev/null)" || { echo "ci-gates: intervalo $1..$2 ilegível" >&2; exit 1; }
    grep -qE '^(plugins/hangar/|scripts/omp/|scripts/pi/|scripts/tests/|scripts/test-omp-extensions\.mjs)' <<< "$mudados" || roda_omp=0
    grep -q '^frontend/' <<< "$mudados" || roda_front=0
    grep -qE '^skills/orquestrar(-auto)?/|^scripts/checar-orquestrar\.sh' <<< "$mudados" || roda_skill=0
    grep -q '^\.github/workflows/' <<< "$mudados" && { roda_omp=1; roda_front=1; }
fi

falhou=0
portao() {
    local nome="$1"; shift
    printf '\n\033[36m── %s\033[0m\n' "$nome"
    if "$@"; then printf '\033[32m   ok %s\033[0m\n' "$nome"; else printf '\033[31m   FALHOU %s\033[0m\n' "$nome"; falhou=1; fi
}

if (( roda_skill )); then
    portao "skill orquestrar: checar-orquestrar" bash scripts/checar-orquestrar.sh
else
    echo "skill orquestrar: nada em skills/orquestrar/ mudou, pulando"
fi

if (( roda_omp )); then
    portao "omp: extensões OMP" node --test scripts/test-omp-extensions.mjs
else
    echo "omp: nada em extensões OMP mudou, pulando"
fi

if (( roda_front )); then
    portao "frontend: check (svelte-check + tsrs)" npm --prefix frontend run check
    portao "frontend: test (vitest)" npm --prefix frontend test
    portao "frontend: build" npm --prefix frontend run build
else
    echo "frontend: nada em frontend/ mudou, pulando"
fi

if (( falhou )); then
    printf '\n\033[31mci-gates: algum portão falhou — o CI vai falhar igual e o dist-latest não atualiza.\033[0m\n' >&2
    exit 1
fi
printf '\n\033[32mci-gates: tudo verde.\033[0m\n'
