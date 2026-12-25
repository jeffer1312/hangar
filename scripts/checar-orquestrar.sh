#!/usr/bin/env bash
# Confere que a skill `orquestrar` nao se contradiz depois da mudanca de 30/08/2026, em que o
# commit passou a acontecer DEPOIS da revisao e o arbitro saiu do transporte.
#
# Por que existe: a primeira tentativa daquele patch deixou QUATRO contradicoes espalhadas pelas
# paginas, e uma delas INVERTIA um criterio de escolha de ferramenta (o texto reprovava ferramenta
# que le mudanca nao commitada, que passou a ser justamente a certa). Leitura humana nao pegou;
# uma varredura pegou. Sao 16 arquivos e ~5 mil linhas: contradicao aqui e barata de criar e cara
# de descobrir, porque quem descobre e uma execucao real ja em andamento.
#
# Uso:
#   scripts/checar-orquestrar.sh
#
# Sai 0 se tudo bate; 1 listando cada achado com arquivo:linha.
#
# Falso positivo vai para a ALLOWLIST abaixo, com o motivo — nunca afrouxando o padrao. E o
# mesmo criterio do packages/core/i18n-allow.json deste repo.

set -uo pipefail

raiz="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
skill="$raiz/skills/orquestrar"

if [ ! -d "$skill" ]; then
  echo "PARE: nao achei $skill" >&2
  exit 1
fi

cd "$skill" || exit 1
# O roteador e as paginas de papel. As fichas de modelo moram em ~/.hangar/orq/modelos/, fora da skill.
arquivos=(SKILL.md references/*.md)

falhou=0

# Trechos LITERAIS que podem casar um padrao proibido e mesmo assim estao certos.
# Cada um traz o motivo: sem isso a allowlist vira lixeira. (Skill traduzida pra ingles em
# 31/08/2026 — os padroes e a allowlist acompanham o texto novo.)
allow=(
  '`- [ ] **Step N: …**`'                      # formato literal que o planprog.py casa por regex
  '(the word is literal here)'                 # o mesmo formato, enunciado no plano
  'Task with Steps on one side'                # descreve os DOIS formatos, superpowers x mattpocock
  "it's a Step"                                # a definicao de "step" (camada de baixo)
  'the word `Step` there is literal'           # a excecao declarada da barra de progresso
  'the word `Step` by regex'                   # a mesma excecao, dita no roteador
  'There is no "correction commit"'            # a frase que ANUNCIA que nao existe
  'there is no "correction commit"'
  'Steps:'                                     # rotulo de campo do template da receita (revisor-receita.md)
)

permitido() {  # $1 = linha inteira do grep
  local linha="$1" a
  for a in "${allow[@]}"; do
    case "$linha" in *"$a"*) return 0 ;; esac
  done
  return 1
}

# proibido <padrao-grep> <explicacao> [flags extras do grep]
proibido() {
  local pat="$1" msg="$2" flags="${3:-}" achou=0 linha
  while IFS= read -r linha; do
    [ -z "$linha" ] && continue
    permitido "$linha" && continue
    if [ "$achou" = 0 ]; then
      echo
      echo "✗ $msg"
      achou=1
      falhou=1
    fi
    echo "    $linha"
  done < <(grep -rn ${flags:+"$flags"} -- "$pat" "${arquivos[@]}" 2>/dev/null)
}

# obrigatorio <arquivo> <padrao-grep-F> <explicacao> — regra que nao pode sumir da pagina.
obrigatorio() {
  local f="$1" pat="$2" msg="$3"
  if ! grep -qF -- "$pat" "$f"; then
    echo
    echo "✗ $msg"
    echo "    $f: falta \`$pat\`"
    falhou=1
  fi
}

# 0. A skill nao nomeia metodo: quem planeja e executa vem do contrato (Method:/Executes with:).
#    Nome de skill de planejamento no texto vira padrao implicito e prende a skill a um metodo.
proibido 'superpowers\|mattpocock\|/implement\|to-tickets\|to-spec\|/grill\|writing-plans\|executing-plans' \
  'A skill nao nomeia metodo de planejamento/execucao — isso vem do contrato, o usuario nomeia.'

# 0b. A linha `Executes with:` existe onde o contrato e o kick-off sao definidos.
for f in SKILL.md references/planejamento.md references/arbitro-lancamento.md references/executor.md; do
  obrigatorio "$f" 'Executes with:' \
    'A linha `Executes with:` (metade executora do metodo) tem de aparecer no contrato e no kick-off.'
done

# 0c. A rota (audit | full) e decidida na fase 1, vive no contrato e so escala.
for f in SKILL.md references/planejamento.md references/arbitro-lancamento.md; do
  obrigatorio "$f" 'Route:' 'A linha `Route:` tem de aparecer no contrato, no kick-off e no lancamento.'
done
obrigatorio SKILL.md 'never downgrades' 'A rota so escala (audit -> full); rebaixar nao existe.'
obrigatorio references/planejamento.md 'no answer → `full`' 'Sem resposta do usuario a rota e `full`.'
obrigatorio references/revisao-final.md 'audit' 'Na rota audit a revisao final e a UNICA revisao — a pagina tem de dizer o que muda.'

# 0d. Motor por risco: a coluna `vez` aceita `low`/`high` e a Task carrega a coluna `Risk`.
for f in references/planejamento.md references/arbitro-lancamento.md; do
  obrigatorio "$f" '`Risk` column' 'A coluna `Risk` por Task (seletor de linha por risco) tem de estar no plano e no lancamento.'
done
obrigatorio references/arbitro.md 'upward only' 'Escalada de risco e so pra cima; o arbitro nao rebaixa.'

# 0e. `Decided alone:` — relato do executor, julgado pelo revisor, varrido pela retrospectiva.
for f in references/executor.md references/revisor.md references/retrospectiva.md; do
  obrigatorio "$f" 'Decided alone:' 'A linha `Decided alone:` liga executor -> revisor -> retrospectiva; sumiu de uma ponta, a cadeia quebra.'
done

# 0f. Data literal nao entra no texto da skill: a medicao mora no commit e no registro do trabalho.
proibido '20[0-9][0-9]-[01][0-9]-[0-3][0-9]\|[0-3][0-9]/[01][0-9]/20[0-9][0-9]' \
  'Skill nao carrega data literal — a evidencia datada vai pra mensagem de commit ou pro registro.'

# 0g. A skill e generica: extensao de arquivo, pixel e ferramenta de navegador sao do projeto.
#     `build` fica fora do padrao: aparece de forma legitima como exemplo de checagem.
proibido '\.svelte|\.tsx|\.vue|pixel|screenshot|agent-browser|hangar-preview' \
  'A skill e generica: isso e do plano (`## Projeto`, roteiro) ou da skill provar-tela.' -iE

# 3. "Step" (maiusculo) nao enuncia mecanica em lugar nenhum — a camada de baixo se chama "step".
proibido 'Step' \
  'A camada de baixo se chama "step" (minusculo). "Step" so vale como formato literal do app.'

# 2. "correction commit" nao e parte do ciclo: a correcao acontece ANTES do commit.
proibido 'correction commit' \
  'Nao existe commit de correcao no ciclo — a rodada reprovada nao vira commit.'

# 1. O executor nao reporta hash ao arbitro fora do fechamento, e o arbitro nao carrega o hash.
proibido 'sends the hash to the reviewer\|relays the hash\|forwards the hash\|relays, the executor applies' \
  'O arbitro saiu do transporte: nao carrega hash nem receita entre executor e revisor.'

# 5. A prova da rodada e `git diff HEAD` — depois do `git add`, `git diff` sai VAZIO.
proibido 'git diff >' \
  'Grave a prova com `git diff HEAD >` — depois do `git add` o `git diff` sai vazio.'

# 5b. `git stash create` sozinho devolve objeto dangling; so o `store` da uma ref que sobrevive ao gc.
for f in "${arquivos[@]}"; do
  while IFS= read -r n; do
    [ -z "$n" ] && continue
    # o `store` tem de aparecer nas 5 linhas seguintes (bloco de comandos ou frase logo abaixo)
    if ! sed -n "${n},$((n + 5))p" "$f" | grep -q 'stash store'; then
      echo
      echo "✗ \`git stash create\` sem \`git stash store\` logo abaixo: o objeto fica dangling."
      echo "    $f:$n"
      falhou=1
    fi
  done < <(grep -n 'stash create' "$f" 2>/dev/null | cut -d: -f1)
done

# 6. Ponteiro para pagina que nao existe. Fatiar uma pagina em varias e a operacao que quebra
#    referencia cruzada em silencio: o texto continua legivel e o leitor abre o arquivo errado.
#    Arquivos que a EXECUCAO cria (nao paginas da skill) nao sao ponteiro e nao entram na conta.
for f in "${arquivos[@]}"; do
  while IFS= read -r alvo; do
    [ -z "$alvo" ] && continue
    case "$alvo" in licoes.md|registro.md|regras.md) continue ;; esac
    if [ ! -f "references/$alvo" ] && [ ! -f "$alvo" ] && [ ! -f "references/modelos/$alvo" ]; then
      echo
      echo "✗ $f aponta para \`$alvo\`, que nao existe."
      falhou=1
    fi
  done < <(grep -oh '`\(references/\)\?[a-z][a-z0-9-]*\.md`' "$f" 2>/dev/null \
             | tr -d '`' | sed 's|^references/||' | sort -u)
done

# 4. As paginas que descrevem o mesmo fluxo em outro contexto usam o fluxo novo.
for f in references/revisao-final.md references/paralelo-worktree.md references/replanejar.md; do
  if ! grep -qi 'round\|dirty tree\|stash' "$f"; then
    echo
    echo "✗ $f nao menciona o fluxo novo (rodada / arvore suja / stash) — provavel pagina esquecida."
    falhou=1
  fi
done

# 7. Teto de tamanho por arquivo. A skill e relida em cada resposta de cada sessao; texto que
#    entra empurra outro pra fora (a regra de escrita esta em references/retrospectiva.md, secao 5).
teto_skill=8000
teto_pagina=13000
for f in "${arquivos[@]}"; do
  tam=$(wc -m < "$f")   # caracteres, nao bytes: a regra e em caracteres e o texto tem acento
  teto=$teto_pagina
  [ "$f" = SKILL.md ] && teto=$teto_skill
  if [ "$tam" -gt "$teto" ]; then
    echo
    echo "✗ $f tem $tam caracteres; teto e $teto. Enxugue ou funda outro trecho do mesmo arquivo."
    falhou=1
  fi
done

# 8. Pagina de papel que nao carrega a skill nao pode mandar ler o SKILL.md nem invoca-la.
#    (a retrospectiva fica de fora: ela propoe patch pra skill inteira, SKILL.md incluso.)
for f in references/executor*.md references/revisor*.md references/revisao-final.md references/prova-lote.md; do
  if grep -q 'SKILL\.md\|invoke the `orquestrar` skill\|Invoke the orquestrar skill' "$f"; then
    echo
    echo "✗ $f aponta para o SKILL.md ou manda invocar a skill: executor, revisor, revisao final e retrospectiva leem SO a pagina do papel."
    grep -n 'SKILL\.md\|invoke the `orquestrar` skill\|Invoke the orquestrar skill' "$f" | sed 's/^/    /'
    falhou=1
  fi
done

# 9. orquestrar-auto: as mesmas regras de escrita, teto proprio por pagina, ponteiros que existem
#    e moldes de kick-off so com os campos que o `orq` preenche (`render_kickoff`).
n_orq=${#arquivos[@]}
auto="$raiz/skills/orquestrar-auto"
if [ ! -d "$auto" ]; then
  echo "PARE: nao achei $auto" >&2
  exit 1
fi
cd "$auto" || exit 1
arquivos=(SKILL.md references/*.md)

proibido 'superpowers\|mattpocock\|/implement\|to-tickets\|to-spec\|/grill\|writing-plans\|executing-plans' \
  'A skill nao nomeia metodo de planejamento/execucao — isso vem do contrato, o usuario nomeia.'
proibido '20[0-9][0-9]-[01][0-9]-[0-3][0-9]\|[0-3][0-9]/[01][0-9]/20[0-9][0-9]' \
  'Skill nao carrega data literal — a evidencia datada vai pra mensagem de commit ou pro registro.'
proibido '\.svelte|\.tsx|\.vue|pixel|screenshot|agent-browser|hangar-preview' \
  'A skill e generica: isso e do plano (`## Projeto`, roteiro) ou da skill provar-tela.' -iE
proibido 'Step' \
  'A camada de baixo se chama "step" (minusculo). "Step" so vale como formato literal do app.'

for f in "${arquivos[@]}"; do
  # Nome solto e pagina DESTA skill; pagina da orquestrar vai pelo caminho inteiro.
  while IFS= read -r alvo; do
    [ -z "$alvo" ] && continue
    case "$alvo" in licoes.md|registro.md|regras.md) continue ;; esac
    if [ ! -f "references/$alvo" ]; then
      echo
      echo "✗ $f aponta para \`$alvo\`, que nao existe na orquestrar-auto (pagina da orquestrar: caminho inteiro)."
      falhou=1
    fi
  done < <(grep -oh '`\(references/\)\?[a-z][a-z0-9-]*\.md`' "$f" 2>/dev/null \
             | tr -d '`' | sed 's|^references/||' | sort -u)
  # Caminho inteiro de skill: o arquivo tem de existir neste repositorio.
  while IFS= read -r alvo; do
    [ -z "$alvo" ] && continue
    if [ ! -f "$raiz/skills/$alvo" ]; then
      echo
      echo "✗ $f aponta para \`~/.claude/skills/$alvo\`, que nao existe."
      falhou=1
    fi
  done < <(grep -oh '~/\.claude/skills/[a-z-]*/[A-Za-z0-9/_-]*\.\(md\|py\|sh\)' "$f" 2>/dev/null \
             | sed 's|^~/\.claude/skills/||' | sort -u)
done

declare -A teto_auto=(
  [SKILL.md]=8000
  [references/lancamento.md]=6000
  [references/arbitro.md]=9000
  [references/kickoff-executor.md]=2000
  [references/kickoff-revisor.md]=2000
)
for f in "${arquivos[@]}"; do
  teto=${teto_auto[$f]:-}
  if [ -z "$teto" ]; then
    echo
    echo "✗ $f nao tem teto em teto_auto: pagina nova entra com o seu."
    falhou=1
    continue
  fi
  tam=$(wc -m < "$f")
  if [ "$tam" -gt "$teto" ]; then
    echo
    echo "✗ $f tem $tam caracteres; teto e $teto. Enxugue."
    falhou=1
  fi
done

for papel in executor revisor; do
  obrigatorio "references/kickoff-$papel.md" "~/.claude/skills/orquestrar/references/$papel.md" \
    'O molde manda ler a pagina do papel na orquestrar, e so ela.'
done

# Campo fora da lista, chave solta ou `{}` quebram o `str.format_map` do `orq` na hora de soltar a Task.
for f in references/kickoff-*.md; do
  if ! saida=$(python3 - "$f" <<'EOF'
import string
import sys

CAMPOS = {"task", "title", "worktree", "branch", "base", "run_dir", "plan", "contract", "untouchables",
          "executor", "reviewer", "arbiter"}
texto = open(sys.argv[1], encoding="utf-8").read()
try:
    sobra = {n for _, n, _, _ in string.Formatter().parse(texto) if n is not None} - CAMPOS
except ValueError as e:
    sobra = {f"chave solta ({e})"}
if sobra:
    print(", ".join(sorted(sobra)))
    sys.exit(1)
EOF
  ); then
    echo
    echo "✗ $f tem campo que o orq nao preenche: $saida"
    falhou=1
  fi
done

echo
if [ "$falhou" = 0 ]; then
  echo "orquestrar OK — $n_orq arquivos; orquestrar-auto OK — ${#arquivos[@]} arquivos; nenhuma contradicao."
  exit 0
fi
echo "PARE: a skill se contradiz nos pontos acima."
exit 1
