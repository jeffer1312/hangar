# Formato da bancada de agentes

A bancada (`hangar-server bench`) roda **competidores** nos **casos** de uma **suíte**. A suíte é uma
pasta versionada fora do Hangar (um repositório privado): o Hangar só conhece este formato, nada do
conteúdo. Este arquivo é o contrato entre o Hangar e quem gera a suíte.

Todo arquivo TOML recusa campo desconhecido. `format = 1` é obrigatório no `suite.toml` e no
`case.toml`. Os erros dizem o arquivo e o campo.

## Pastas

```
<suíte>/
  suite.toml
  preamble.md                       regras desta execução, antes do enunciado
  cases/<id>/case.toml
  cases/<id>/prompt.md              enunciado: descrição + critério de pronto
  cases/<id>/interface.md           opcional: nomes que os testes usam
  cases/<id>/hidden/<caminho>       testes escondidos: só entram na cópia da nota
  cases/<id>/helpers/<caminho>      auxiliares (fakes, conftest): cópia do agente e cópia da nota
  cases/<id>/solution.patch         opcional: solução de referência, para validar o caso

~/.hangar/bench/
  competitors.toml                  competidores do usuário
  runs/<run_id>/run.json            rodada: suíte (caminho + commit), competidores, ambiente, repeat, versões, estimativa
  runs/<run_id>/events.jsonl        um evento por fase, em append
  runs/<run_id>/exec/<exec_id>/     prompt.md, reply.md, diff.patch, junit.xml, grade.log, record.json

<raiz das cópias>/                  /var/tmp/hangar-bench-<uid>/ (0700) no Unix; ~/.hangar/bench/work/ no Windows
  <run_id>/<exec_id>/{agent,grade}/ cópias; apagadas depois da nota (salvo --keep-copies), e a pasta da rodada
                                    sai quando fica vazia
```

A raiz das cópias fica fora da pasta do usuário: o Claude Code lê o `CLAUDE.md` de cada pasta acima do cwd, e
`~/.claude/CLAUDE.md` seria uma delas. `HANGAR_BENCH_WORK` troca a raiz; o `run.json` grava a usada
(`work_root`), e o `--resume` continua nela. No Windows a cópia fica na pasta do usuário, e a conferência das
instruções (`claude_instructions`, abaixo) marca o que o Claude ler de fora dela.

Os caminhos de `hidden/` e `helpers/` são relativos à raiz do repositório. Um mesmo caminho não pode
estar nas duas pastas, e `hidden/` não pode ficar vazia.

## suite.toml

```toml
format = 1
name = "exemplo (python)"
preamble = "preamble.md"                          # opcional; relativo à pasta da suíte
forbidden_in_prompt = ["Resumo das alterações"]   # trechos que o prompt.md não pode ter
[repos.app]
url = "git@example.com:grupo/app.git"             # informativo; a cópia vem de --repo app=/caminho/do/clone
```

O repositório de cada caso vem só de `--repo <nome>=<clone>` (clone local, só leitura). Sem `--repo` para
um repositório da suíte, o comando diz qual falta.

## case.toml

```toml
format = 1
id = "CASE-1"
repo = "app"                                      # chave de [repos]
commit = "0123456789abcdef0123456789abcdef01234567"   # partida: SHA completo (40 hex), nunca "sha^" nem branch
solution_commit = "89abcdef0123456789abcdef0123456789abcdef"   # opcional: só para reconhecer leitura da resposta
setup = ["uv sync --frozen --quiet"]              # opcional; nas duas cópias, fora do tempo medido
agent_timeout_s = 1800                            # opcional, padrão 1800
[grade]
command = "UV_NO_SYNC=1 uv run pytest -p no:cacheprovider --junitxml={junit} tests/test_x.py"
timeout_s = 900                                   # opcional, padrão 900
[tests]
new = ["tests.test_x::test_a"]                    # falham na partida, passam com a solução (ao menos um)
passing = ["tests.test_x::test_b"]                # passam nos dois
```

- `grade.command` roda por shell (`sh -c` no Unix, `cmd /C` no Windows) e precisa de `{junit}`, que o
  Hangar troca pelo caminho do JUnit XML, já escapado. O código de saída não decide a nota.
- `id` é o nome da pasta `cases/<id>`: `--cases` e `--resume` acham o caso pela pasta; outro id é recusado.
- Id do teste = `classname::name` do JUnit (pytest: `tests.api.test_x.TestY::test_z[p]`).
- O `prompt.md` é recusado se tiver algum trecho de `forbidden_in_prompt`.

## competitors.toml

```toml
[[competitor]]
id = "cc-opus"                     # estável: agrupa o histórico (estimativa); não se repete
name = "Claude Code · Opus"
harness = "claude"                 # claude | codex | antigravity (este só com --env user)
model = "claude-opus-5-5"
effort = "high"                    # opcional
account = "~/.claude-outra"        # opcional: config_dir (claude), codex_account (codex), conta do agy

[[competitor]]
id = "cc-motor"
name = "Claude Code · outro modelo por motor"
harness = "claude"                 # engine só vale com harness = "claude"
engine = "<nome do hangar-engine --list>"
engine_account = "<opcional>"
model = "<modelo do motor>"
effort = "high"

[[competitor]]
id = "codex"
name = "Codex"
harness = "codex"
model = "<modelo do Codex>"
effort = "high"
```

## record.json (uma execução)

```json
{"format":1,"run_id":"…","exec_id":"…","case":"CASE-1","competitor":{"…snapshot…":"…"},"repeat":1,"env":"clean|clean_partial|user",
 "env_left_on":[],"env_removed":[],
 "status":"ok|timeout|asked|agent_error|account_limit|setup_error|grade_error|invalid",
 "invalid_reason":null,
 "score":{"new_ok":18,"new_total":22,"pct":81.8,"regressions":1,"missing_ids":0},
 "failed":["<ids que falharam, novos e já passando>"],
 "time":{"agent_s":243,"setup_s":21,"grade_s":35},
 "tokens":{"input":32,"cache_read":1867472,"cache_write":122506,"output":11380},
 "cost":{"usd":1.58,"source":"table","missing_models":[],"null_reason":null},
 "turns":17,"files_changed":[{"path":"app/x.py","status":"M"}],
 "effective":{"model":"claude-opus-5-5","effort":"high","permission":"bypassPermissions","code_mode":false,"cli_version":"…"},
 "tokens_scope":"all|main","grade_note":null,
 "leak_suspects":[{"kind":"suite","tool":"Bash","excerpt":"…"}],"session":"bench-…","transcript":"<caminho>",
 "base_sha":"…","reply_file":"reply.md"}
```

- `pct` = 100 × `new_ok` / `new_total`, uma casa; id ausente no JUnit conta como falha e soma em `missing_ids`.
- `regressions` = ids de `passing` que não passaram.
- `env`: `clean` (só harness, modelo e instruções do repositório), `user` (o ambiente de quem roda) ou
  `clean_partial` (pedido limpo, mas o harness não deixou desligar tudo). `env_left_on` lista o que ficou ligado
  (ex.: `"codex_global_instructions"`, `"codex_user_config"`) e `env_removed` o que saiu além do pedido (ex.:
  `"codex_project_hooks"`). No Claude limpo, cada arquivo de instrução que o transcript mostra carregado fora da
  cópia do agente (anexo `instructions`, como um `CLAUDE.md` de pasta acima) entra como
  `"claude_instructions:<caminho>"` e deixa o `env` em `clean_partial`. O placar mostra a marca junto do
  competidor.
- `turns` = respostas do modelo na conversa principal (Claude: par `(requestId, message.id)` distinto, sem
  subagentes; Codex e Antigravity: respostas com uso próprio). Tokens e custo do Claude somam os subagentes
  (`tokens_scope: "all"`); Codex e Antigravity contam só a conversa principal (`"main"`).
- `grade_note: "setup_failed_after_agent_diff"`: o `setup` passou na cópia do agente e falhou na da nota (culpa do
  diff): a execução tem nota, com todos os testes novos e já passando contados como falha.
- `leak_suspects`: entrada de ferramenta que citou a suíte (`kind: "suite"`), `~/.hangar/bench` fora da própria cópia
  (`"bench_dir"`), um `--repo` (`"repo"`) ou o `solution_commit` (`"solution_commit"`), com a ferramenta e o
  trecho; uma por ferramenta e tipo. Não anula a execução.
- Média do competidor = média simples das notas por caso, e a nota de um caso é a média de `pct` das execuções
  com nota (`ok`, `timeout`, `asked`) dele; sem repetição, é a média de `pct` das execuções com nota.
  Regressões do competidor = soma, por caso, da maior regressão; custo "por caso" = custo total dividido pelos
  casos com custo.
  `setup_error`, `grade_error`, `account_limit`, `agent_error` e `invalid` ficam sem nota, e o placar diz
  quantas e por quê.

## Repetição (`run --repeat N`)

Cada caso × competidor roda N vezes na mesma rodada (padrão 1), para medir a variação de referência.
`run.json` grava `"repeat": N`, e o `--resume` usa o gravado. Com N > 1, o `exec_id` e o nome da sessão
ganham a repetição (`<caso>__<competidor>__r2`, `bench-…-<caso>-<competidor>-r2`); com N = 1 ficam como sempre.
O `record.json` diz qual é a repetição em `repeat` (1 quando N = 1). A estimativa multiplica cada par por N.

No placar, com duas ou mais execuções com nota do mesmo competidor no mesmo caso:
- a nota do caso é a média das repetições com nota, e a média do competidor é a média simples das notas por
  caso (o caso repetido não pesa mais que os outros);
- a **variação observada** de um caso é a maior `pct` menos a menor; no competidor, a média dessas diferenças e
  a maior delas. No `--json`: `variation_by_case` (`{"<caso>": diferença}`) e
  `variation: {"mean", "max", "n_cases"}` no competidor; `runs` e `variation` na célula do caso;
- um teste só é suspeito se cada competidor comparado falhou nele em todas as repetições comparadas dele;
- repetição sem registro aparece na linha do competidor (`faltam: C1 r2, r3`, `missing_repeats` no `--json`), e a
  célula mostra `k/N` (`runs` e `repeat` no `--json`) no lugar de `N×`.

Sem repetição, a saída do placar não muda.

## events.jsonl

Um evento por linha, em append, com a chave `event`: `copy_ready` (com `base_sha`), `session_opened`, `agent_done`,
`session_closed`, `graded`, `recorded`, `failed`, cada um com `exec_id` e `ts` e campos da fase (`session`, `result`,
`phase`, `error`, `outcome`, `score`). A pasta da execução guarda também `setup.log`. `run --resume <run_id>` refaz
só as execuções sem `recorded`.

## Conferir um caso

```
hangar-server bench case check <suíte>/cases/<id>
```

Confere o formato (suíte duas pastas acima do caso) e imprime id, commit curto, escondidos, auxiliares,
testes novos e já passando. Saída 0 com o caso válido; 2 com o primeiro erro, por exemplo
`case.toml: commit precisa ser o SHA completo (40 hex), veio "abc^"`.
