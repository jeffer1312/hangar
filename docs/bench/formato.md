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
  generator.toml                    só do gerador de casos (docs/bench/gerador.md); a bancada não o lê
  drafts/<id>/                      rascunhos do gerador, no formato de um caso mais o draft.toml; o run não os lê

~/.hangar/bench/
  competitors.toml                  competidores do usuário
  runs/<run_id>/run.json            rodada: suíte (caminho + commit), casos, categoria, competidores, ambiente, repeat,
                                    versões, estimativa e a cota de 7 dias das contas (começo e fim)
  runs/<run_id>/events.jsonl        um evento por fase, em append
  runs/<run_id>/service.json        só na rodada começada pelo servidor (/api/bench): estado, motivo, request_id,
                                    retomadas da subida e o gasto das tentativas cortadas no meio
  active.json                       a rodada que o servidor está rodando; na subida, ela é retomada
  runs/<run_id>/exec/<exec_id>/     prompt.md, reply.md, diff.patch, junit.xml, grade.log, record.json; harness/ (o
                                    CODEX_HOME da execução isolada, com o transcript dela)

<raiz das cópias>/                  /var/tmp/hangar-bench-<uid>/ (0700) no Unix; ~/.hangar/bench/work/ no Windows
  <run_id>/<exec_id>/{agent,grade}/ cópias (e scratch/, o /tmp da execução isolada); apagadas depois da nota (salvo --keep-copies), e a pasta da rodada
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
category = "back"                                 # opcional: back ou front (--category roda só uma delas)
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
- Ids de caso e de competidor: letras, dígitos, `.`, `_` e `-`, até 40, e sem `__`, que separa caso, competidor e
  repetição no `exec_id` (`<caso>__<competidor>`): com ele, `a__b` × `c` e `a` × `b__c` cairiam na mesma pasta.
- `category`: `back` ou `front`; outro valor é recusado no erro de leitura do `case.toml`, que cita o arquivo e o
  valor lido; ausente = sem categoria. `run` e `estimate` com `--category <back|front>` ficam só com os casos dela;
  com `--cases`, vale a interseção, e nenhum caso sobrando é erro. O `--resume` não aceita `--category`: a lista de
  casos vem do `run.json` (que grava também `category`, o filtro pedido). O `record.json` e o placar levam a categoria do caso.
- Id do teste = `classname::name` do JUnit (pytest: `tests.api.test_x.TestY::test_z[p]`). O arquivo de `{junit}`
  também pode ser o TRX do `dotnet test` (raiz `TestRun`): o id é o `className` do teste, `::` e o nome sem o
  `className.` na frente (`App.Tests.Soma::Dobra(x: 1)`); só `Passed` passa, e resultado com `InnerResults` conta
  pelas linhas de dentro. Receita: `dotnet test <projeto> --logger "trx;LogFileName=r.trx" --results-directory out; cp out/r.trx {junit}`.
- **Curinga:** entrada de `[tests]` que termina em `[*]`, `(*)` ou `*` junta as variantes de um teste
  parametrizado. Casa com todo id que começa pelo que vem antes do `*` e termina pelo que vem depois
  (`tests.x::test_rota[*]` casa `tests.x::test_rota[GET-/a]`). Passa quando o JUnit traz ao menos uma variante e
  todas as que trouxe passaram; sem variante, conta como id ausente. Serve para o id que depende do código do agente:
  a lista de rotas do app vira parâmetro, e a rota que o agente acrescenta muda os ids. Id que um curinga do mesmo
  caso já casa é recusado (contaria duas vezes). Em `failed` aparece o curinga; a variante que falhou está no
  `junit.xml` da execução.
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
service_tier = "default"           # opcional: default (padrão), priority ou ultrafast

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

A velocidade (`service_tier`) vai sempre explícita na abertura, em todo ambiente: sem ela, o Codex herda a do
`config.toml` de quem roda (um `ultrafast` ali deixaria a competição desigual e gastaria mais cota). O Claude e o
Antigravity sem Fast ignoram o `default`.

O nome da sessão leva o id com `.` trocado por `-`: dois competidores cujos ids só diferem nisso (`opus-4.5` e
`opus-4-5`) abririam a mesma sessão, e o arquivo é recusado com o erro citando os dois.

Trocar o modelo, a conta ou o esforço de um agente na Nova comparação pede o competidor daquela combinação
(`POST /api/bench/competitors/variant`): o servidor devolve o que já existe ou cria um com `auto = true` e o nome do
modelo, somando esforço, conta ou número quando o nome já está em uso. Ao criar, saem do arquivo os `auto = true` que
nunca entraram numa rodada e que o rascunho não usa; competidor escrito à mão nunca sai por aí. As rotas
`POST` e `DELETE /api/bench/competitors` criam um com nome escolhido e tiram o que nunca rodou; nome ou combinação
repetida é recusado. O arquivo muda por bloco `[[competitor]]`, e os comentários dos outros blocos ficam. Na primeira
gravação, o arquivo de antes fica copiado em `competitors.toml.original`.

## record.json (uma execução)

```json
{"format":1,"run_id":"…","exec_id":"…","case":"CASE-1","category":"back","competitor":{"…snapshot…":"…"},"repeat":1,
 "env":"clean|clean_partial|user|user_no_memory",
 "env_left_on":[],"env_removed":[],
 "status":"ok|timeout|asked|agent_error|account_limit|setup_error|grade_error|invalid",
 "invalid_reason":null,
 "score":{"new_ok":18,"new_total":22,"pct":81.8,"regressions":1,"missing_ids":0},
 "failed":["<ids que falharam, novos e já passando>"],
 "time":{"agent_s":243,"setup_s":21,"grade_s":35},
 "tokens":{"input":32,"cache_read":1867472,"cache_write":122506,"output":11380},
 "cost":{"usd":1.58,"source":"table","missing_models":[],"null_reason":null},
 "turns":17,"files_changed":[{"path":"app/x.py","status":"M"}],
 "effective":{"model":"claude-opus-5-5","effort":"high","permission":"bypassPermissions","code_mode":false,"cli_version":"…","service_tier":"default"},
 "tokens_scope":"all|main","grade_note":null,
 "leak_suspects":[{"kind":"suite","tool":"Bash","excerpt":"…"}],"suspect":true,"isolation":"bwrap",
 "leak_scan":"ok","instructions_check":"ok",
 "session":"bench-…","account":"claude:/home/u/.claude-x",
 "transcript":"<caminho>",
 "base_sha":"…","reply_file":"reply.md"}
```

- `pct` = 100 × `new_ok` / `new_total`, uma casa; id ausente no JUnit conta como falha e soma em `missing_ids`.
- `regressions` = ids de `passing` que não passaram.
- `env`: `clean` (só harness, modelo e instruções do repositório), `user` (o ambiente de quem roda),
  `user_no_memory` (o ambiente de quem roda sem a memória de conversas antigas: a automática do Claude e do Codex e a
  privada do Hangar; só Claude e Codex) ou `clean_partial` (pedido limpo, mas o harness não deixou desligar tudo). A
  conferência do que ficou ligado (`env_left_on`, `claude_instructions`) e o `code_mode: false` são só do `clean`:
  no ambiente do usuário as instruções e os padrões dele valem. `env_left_on` lista o que ficou ligado
  (ex.: `"codex_global_instructions"`, `"codex_user_config"`) e `env_removed` o que saiu além do pedido (ex.:
  `"codex_project_hooks"`). No Claude limpo, cada arquivo de instrução que o transcript mostra carregado fora da
  cópia do agente (anexo `instructions`, como um `CLAUDE.md` de pasta acima) entra como
  `"claude_instructions:<caminho>"` e deixa o `env` em `clean_partial`. O placar mostra a marca junto do
  competidor.
- `category`: a do `case.toml`; nula quando o caso não tem.
- `effective.service_tier`: a velocidade que o transcript mostra (o Claude grava `standard`/`fast`, lidos como
  `default`/`priority`); nula quando ele não diz. Diferente da pedida, a execução fica `invalid` com o motivo
  "velocidade não aplicada". O placar mostra a pedida junto do competidor e a do transcript na linha "velocidade no
  transcript" (`effective_tiers` no `--json`; `?` quando o transcript não diz).
- `account`: a conta que a sessão usou, pelo id da lista de cotas (`claude:<config_dir>`, `codex:<CODEX_HOME>`); nula
  quando a abertura não diz (Claude na conta padrão, Antigravity).
- `turns` = respostas do modelo na conversa principal (Claude: par `(requestId, message.id)` distinto, sem
  subagentes; Codex e Antigravity: respostas com uso próprio). Tokens e custo do Claude somam os subagentes
  (`tokens_scope: "all"`); Codex e Antigravity contam só a conversa principal (`"main"`).
- `grade_note: "setup_failed_after_agent_diff"`: o `setup` passou na cópia do agente e falhou na da nota (culpa do
  diff): a execução tem nota, com todos os testes novos e já passando contados como falha.
- `leak_suspects`: entrada de ferramenta que citou a suíte (`kind: "suite"`), `~/.hangar/bench` ou a raiz das cópias
  fora das pastas da própria execução (`"bench_dir"`; a cópia, o `scratch` e o `harness` dela são permitidos), um
  `--repo` (`"repo"`), o `solution_commit` (`"solution_commit"`), o histórico de conversa de um harness fora da
  conversa desta execução (`"history"`: `~/.claude*/projects` e afins, `~/.codex*/sessions` e afins, as conversas
  do Antigravity), `/proc/<pid>/` de outro processo (`"process"`) ou outra sessão lida pelo MCP do Hangar
  (`"hangar"`: `session_read`, `fleet_search`, `remote_read`, `remote_list`; o envelope só esconde o disco, e no
  ambiente `user` o MCP continua ligado), com a ferramenta e o trecho; uma por
  ferramenta e tipo. Não anula a execução, mas a marca: `suspect: true`, e o placar lista a execução em "suspeita"
  com os tipos. A tentativa conta mesmo quando o envelope a barrou.
- `isolation`: o envelope de leitura em que o agente rodou, como o servidor disse na abertura (`bwrap`,
  `sandbox-exec`), ou `none`. Registro de antes do campo conta como `none`. O placar lista as execuções `none` em
  "sem isolamento": a nota delas não prova que o agente ficou na própria cópia.
- `leak_scan`: se a varredura de `leak_suspects` rodou: `"ok"`, `"skipped: <motivo>"` (ex.: `"skipped: sem
  transcript"`) ou `"failed: <erro>"` (transcript ilegível); nulo quando a sessão não abriu. `instructions_check`:
  o mesmo para a conferência de `claude_instructions`, só no Claude em `clean`; nulo quando não se aplica. Sem
  `"ok"`, `leak_suspects` vazio não quer dizer limpo: o placar lista a execução em "sem varredura" e não diz
  "nenhuma" nas suspeitas por ela. Registro sem o campo (de antes dele) conta como estado desconhecido, não como
  `"ok"`.
- Média do competidor = média simples das notas por caso, e a nota de um caso é a média de `pct` das execuções
  com nota (`ok`, `timeout`, `asked`) dele; sem repetição, é a média de `pct` das execuções com nota.
  Regressões do competidor = soma, por caso, da maior regressão; custo "por caso" = custo total dividido pelos
  casos com custo.
  `setup_error`, `grade_error`, `account_limit`, `agent_error` e `invalid` ficam sem nota, e o placar diz
  quantas e por quê.
- `timeout`: o prazo (`agent_timeout_s`) passou com a sessão já tendo trabalhado, e a nota é a do que ela deixou. A
  sessão que não começou a trabalhar antes do prazo (nunca `working` nem resposta) fica `agent_error`, sem nota, com
  o motivo "a sessão não começou a trabalhar antes do prazo". Prazo que passa com a lista de sessões falhando desde a
  última leitura boa também fica `agent_error`, sem nota, com o último erro da lista: o fim da sessão não foi visto.

## Isolamento das execuções

Cada execução sobe dentro de um envelope de leitura: o agente (e tudo que ele roda) enxerga a própria cópia e o que
precisa para rodar (ferramentas, dependências, cache de pacotes, login do harness), e não enxerga:

- as outras execuções e as cópias da nota (a raiz das cópias inteira);
- a pasta da suíte, com os testes escondidos;
- `~/.hangar/bench` (registros desta e das rodadas anteriores, `competitors.toml`);
- todo clone dado em `--repo` e as worktrees de cada um (`git worktree list`);
- o histórico de conversa de todos os harnesses e contas: no Claude, `projects`, `file-history`, `todos`,
  `shell-snapshots`, `session-env`, `plans`, `debug` e `history.jsonl` de `~/.claude` e `~/.claude-*`; no Codex,
  `sessions`, `archived_sessions`, `history.jsonl`, os bancos `*.sqlite`, `shell_snapshots` e os logs de `~/.codex` e
  `~/.codex-*`; no Antigravity, `conversations`, `brain`, `implicit` e `annotations`.

O `run` confere a máquina antes de começar. Sem envelope, avisa (com o motivo e como resolver), roda assim mesmo e
grava `isolation: "none"` em cada `record.json` e `isolation`/`isolation_reason` no `run.json`. Nada é instalado.
A abertura leva `bench_isolation` (`copy`, `scratch`, `history`, `hide`), e o servidor recusa subir sem o envelope
pedido (409 `bench_isolation_unavailable`).

| Sistema | Envelope | O que o agente vê |
|---|---|---|
| Linux | `bwrap` | O disco como está, com pasta vazia por cima do que some. `/tmp`, `/var/tmp` e `/dev/shm` são da execução (`<cópias>/<run>/<exec>/scratch`, apagado com a cópia). PID próprio e `/proc` novo: o `ps` só mostra os processos da execução. |
| macOS | `sandbox-exec` | Leitura e escrita negadas no que some, liberadas na cópia e nas pastas da execução. `TMPDIR` é o da execução, mas `/tmp` e a lista de processos continuam os da máquina, e do Claude só o `projects` e o `history.jsonl` somem (o resto ele lê de volta do que grava). Não provado numa rodada real. |
| Windows | nenhum | Tudo. O `run` avisa e grava `isolation: "none"`. |

A conversa da execução continua no caminho que o servidor lê. No Claude, a pasta dela em `projects` volta por cima
do histórico escondido. No Codex, a sessão ganha um `CODEX_HOME` próprio
(`~/.hangar/bench/runs/<run>/exec/<exec>/harness/codex-home`) com atalho para cada item da conta que não é histórico.
O `auth.json` e o `auth.lock` também são atalhos: o Codex grava o token novo ao lado do alvo e renomeia lá, e a
renovação chega à conta. O Antigravity da execução vê o histórico do Antigravity, porque o arquivo da conversa dele só
ganha nome depois que ela começa: quem o ler aparece como suspeita (`history`).

Requisito no Linux: `bwrap` (pacote `bubblewrap`) e user namespaces sem privilégio. No Ubuntu 24.04 ou mais novo, o
AppArmor bloqueia esses namespaces por padrão: é preciso o perfil do `bwrap` ou
`sysctl kernel.apparmor_restrict_unprivileged_userns=0`.

## Cota de 7 dias das contas (`run.json`)

No começo e no fim da rodada a bancada lê `GET /api/cotas?forcar=1` do servidor (a lista que as telas usam para
sugerir conta) e grava no `run.json`, em `quota.start` e `quota.end`:

```json
"quota": {
  "start": {"read_ts": 1765800000.0, "error": null, "accounts": [
    {"id": "claude:/home/u/.claude-x", "label": "x", "provider": "claude", "default": false, "state": "lida",
     "pct_7d": 40.0, "reset_ts": 1766000000.0, "ts": 1765799990.0}]},
  "end": {"read_ts": 1765803600.0, "error": "servidor sem resposta: …", "accounts": []}
}
```

- Só as contas de Claude, Codex e Antigravity; `pct_7d` e `reset_ts` são da janela geral de 7 dias (`rotulo: "7d"`),
  nulos quando a conta não tem leitura. `read_ts` é quando a bancada leu; `ts`, quando o servidor leu a conta.
  `label` com `@` sai nulo: a conta é identificada pelo `id` (caminho), sem e-mail nem token.
- `default`: a conta padrão do Claude. A execução de Claude sem `account` no registro (a abertura não disse) conta
  nela.
- Leitura que falha não para a rodada: fica `error` com o motivo e `accounts` vazio.
- `--resume`: `quota.start` fica como estava (a retomada não lê de novo); `quota.end` é regravado no fim dela.
- O placar mostra, por conta usada (o `account` dos registros), os competidores que a usaram e o uso de 7 dias no
  começo e no fim (`quota` no `--json`), e a leitura que falhou com o motivo.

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

Um evento por linha, em append, com a chave `event`: `copy_ready` (com `base_sha`), `session_opened`,
`transcript_found`, `agent_done`, `session_closed`, `graded`, `recorded`, `failed`, `start_failed`, cada um com `exec_id` e `ts` e
campos da fase (`session`, `result`, `phase`, `error`, `outcome`, `score`). O `session_opened` leva o `transcript` que
a abertura devolveu; quando o caminho só aparece depois, vem um `transcript_found` à parte, também com `transcript`,
que vale para a tentativa aberta por último. O `start_failed` (com `error`) é o agente que não chegou a iniciar: a
execução volta para a fila, sem registro nem nota. Com `spent` verdadeiro a conversa já tinha uso, e a tentativa conta no
teto e no custo da rodada pelo `usd` (nulo sem preço). A pasta da execução guarda também `setup.log`. `run --resume <run_id>` refaz
só as execuções sem `recorded`. Evento que não grava não para a rodada (o `record.json` é a fonte), mas ela
termina com saída 1 e um aviso com quantos se perderam: sem `recorded` o `--resume` refaz a execução, e sem
`session_closed` pode deixar de fechar a sessão.

## Conferir um caso

```
hangar-server bench case check <suíte>/cases/<id> [--validate [--write] --repo <nome>=<clone>]
```

Confere o formato (suíte duas pastas acima do caso) e imprime id, commit curto, categoria, escondidos, auxiliares,
testes novos e já passando. Saída 0 com o caso válido; 2 com o primeiro erro, por exemplo
`case.toml: commit precisa ser o SHA completo (40 hex), veio "abc^"`.

Com `--validate`, roda a nota na partida e com o `solution.patch` e descobre as listas. Teste parametrizado
(`nome[…]` do pytest, `Metodo(…)` do xUnit, ou a família de um curinga que o caso já tem) só fica com um id por
variante quando prova ser igual nos dois commits: as mesmas variantes na partida e na solução e nenhuma em
`passing`. A família ausente na partida, com variantes que mudam ou que já passava vira um curinga. Consequência: a
família de rotas da partida que ganha uma rota nova cai inteira em `passing` (a rota nova deixa de dar nota e
passa a contar só como regressão). Limite: o `it.each` do Vitest não marca a variante no nome; o gerador junta essas
famílias pela regex `family` do `generator.toml` e grava o curinga, que o `--validate` respeita depois.

Id da solução que não aparece na partida (erro de coleta: o arquivo de teste importa o que a tarefa cria e nem
carrega) faz o `--validate` rodar de novo a cópia da partida com os testes como eram antes da tarefa, se algum arquivo
de teste já existia nela; o arquivo de teste que a tarefa cria entra vazio. O teste que passava nela já existia e vai para `passing`, não para `new`.

## Rodada pelo servidor (`/api/bench`)

Só o dono começa: toda sessão que a bancada abre leva o cabeçalho `x-hangar-bench-key`, e sem ele o `bench_env` no
`POST /api/sessions` é 403 `bench_open_owner_only`.

O servidor roda uma rodada por vez, numa tarefa própria: a tela só começa, acompanha e pede para parar. O
`service.json` da rodada guarda `state` (`running`, `stopping`, `interrupted`, `stopped`, `done`), `error`,
`request_id` (o mesmo pedido devolve a mesma rodada), `auto_resumes` e `recorded_at_resume`, `lost` (o gasto de
cada tentativa que abriu sessão e não chegou ao registro: lido do transcript dela ou, sem ele, o previsto) e
`capped` (parou pelo teto).

- Na subida, a rodada do `active.json` volta pelo caminho do `--resume`. Não volta, e fica `interrupted` com o
  motivo, quando a retomada falha, quando o servidor caiu de novo depois de uma retomada automática sem nenhuma
  execução nova registrada, ou quando o gasto até aqui (registros mais `lost`) já chegou ao `max_usd` do `run.json`
  ou passaria dele com o previsto para o que falta. Continuar passa pela mesma conta do teto.
- Durante a rodada, antes de abrir cada execução, o mesmo gasto (registros mais `lost`) que chegou ao `max_usd`
  para a fila: as que já rodam terminam e a rodada fica `interrupted` com "teto de US$ X atingido" e `capped`.
  O `POST runs/{id}/continue` aceita `{max_usd}`, gravado no `run.json` antes da conta; sem corpo, o teto fica.
- `GET overview` traz `interrupted`: a rodada mais nova, quando está interrompida (nenhuma outra a seguiu). Ela não é
  `active`: a tela a mostra no Resultado com o Continuar. O `RunSummary` traz `max_usd` e `capped`.
- `available` no `GET overview` e no evento `bench` da lista ao vivo: a bancada já tem uso no servidor (alguma
  rodada com `run.json`, o `competitors.toml` da pasta da bancada ou o `draft.json` com `suite` na Nova rodada ou
  no Escrever caso). Só olha o disco, sem montar placar; sem ele, os apps escondem a página e a novidade sai da lista.
- Rodada sem `service.json` (a do terminal) aparece como `done` com tudo registrado e `interrupted` faltando
  execução; com a trava de outro processo vivo, `running`.
- `draft.json` (na pasta da bancada): o rascunho único da Nova rodada e do Escrever caso, com `revision` (o `PUT`
  com a versão velha recebe 409 e a de agora) e o `request_id` da próxima rodada, que só muda depois que ela
  começou.
- `holdout` no pedido: um terço dos casos (para baixo; pede ao menos 3) vira a prova final escondida. O
  `run.json` grava `holdout: {seed, cases}`; a mesma semente e os mesmos casos refazem a mesma divisão. Esses casos
  ficam fora do placar, do veredito e das listas por caso do `GET runs/{id}`, que traz só `holdout: {cases,
  competitors: [{id, name, mean_pct, graded, executions}]}`; o detalhe de uma execução escondida responde 403.
- A estimativa (`POST estimate`) soma, além do custo, o tempo médio de agente das execuções com nota de cada
  competidor no caso (ou do mesmo modelo) mais o preparo e a nota medidos nos eventos (`copy_ready` até `recorded`,
  menos o agente), dividido pelo paralelismo; e estima a semana de cada conta pelos pontos por US$ que
  `quota.start`/`quota.end` mediram nas rodadas anteriores dela (sem rodada assim, nulo).

## Duelo de layout (`/api/bench/duels`)

Quatro agentes criam a mesma página do zero e o dono vota em duplas, sem saber quem fez cada uma. O duelo **é uma
rodada**: usa a mesma fila, pausa, Parar, Continuar e retomada na subida, e vale uma por vez, de qualquer tipo. Não tem
suíte nem nota: não entra em `overview.runs`, em placar, em veredito nem em estimativa, e não tem teto em US$. Código em
`crates/hangar-bench/src/duel/`.

### Pedidos e página

- `asks.rs` guarda os pedidos prontos (`duel-pricing`, `duel-sales`, `duel-signup`, `duel-festival`, `duel-booking`,
  `duel-delivery`) e o `duel-own`, escrito pela pessoa (até `own_max_chars`, 4000). O agente recebe um texto comum (um
  `index.html` só na raiz, sem internet, 390 px e 1280 px, sem citar quem a fez) e depois o pedido. O prazo é de 30 min.
- Cada pedido vira um caso com o id dele, e a execução é `<pedido>__<competidor>`, uma por par, quatro em paralelo. O
  ambiente é `clean` quando os quatro o aceitam; senão, `user` para os quatro.
- A cópia nasce vazia: só o repositório novo com o commit base.
- A página vale também de quem parou no meio (`timeout`, `asked`, `agent_error`, `account_limit`). Ela é copiada para
  `exec/<exec>/page.html` depois de a sessão fechar: arquivo comum (atalho e pasta não servem), até 5 MiB, em UTF-8 e
  com cara de HTML. Sessão que não fechou com certeza fica para o fim da rodada, que tenta a página de novo. Se
  o disco recusar a gravação, a cópia fica e o agente dela pausa: tentar de novo a recolhe, e seguir sem ele termina o duelo.
- Conta no limite com a sessão sem fechar e uma página na cópia grava o registro com `pending_status: "account_limit"`, e o fim da rodada procura a página.
- Conta no limite **sem** página: a execução volta para a fila sem registro e o agente pausa já na primeira vez (não na
  segunda falha, como na rodada de testes); o dono tenta de novo ou segue sem ele.

### Arquivos

`run.json` ganha `kind: "duel"` e os pedidos; sem `kind`, é rodada de testes. `suite.path` é a pasta da própria rodada e
`suite.commit` fica nulo:

```json
{"kind": "duel", "duel": {"asks": [{"id": "duel-sales", "title": "Painel de vendas", "brief": "…", "prompt": "…"}]}}
```

`record.json` da execução com página:

```json
{"status": "ok", "artifact": {"kind": "page", "file": "page.html", "bytes": 48213}}
```

- Sem `artifact`, a página ficou fora da votação. Quem terminou normalmente e não deixou uma que sirva tem o status
  `page_error`, com o motivo em `invalid_reason`: `page_missing`, `page_not_file`, `page_too_large`, `page_not_html` ou
  `session_not_closed`. O fim anormal fica no lugar do motivo da página. `setup_error` é a bancada que não leu ou não gravou.
- `pending_status` acompanha `session_not_closed` e a página que não deu para guardar (`setup_error`): o status que a execução teria. Some quando a página é recolhida no fim. Com ele pode vir `pending_reason`, o motivo que já invalida a execução (esforço pedido que não rodou) e que vale quando a página chega.

`duel.json`, na pasta da rodada, é a votação:

```json
{"format": 1, "revision": 7, "ballots": [{
  "seed": "…", "pages": [{"id": "pg-…", "exec_id": "duel-sales__a"}],
  "matches": [{"id": "mt-…", "ask": "duel-sales", "a": "pg-…", "b": "pg-…"}],
  "votes": [{"match": "mt-…", "choice": "a", "ts": 1766500000.0}], "revealed_ts": null}]}
```

- Nasce na primeira leitura do duelo depois do fim da rodada, com `revision` 1; cada gravação soma um, também a que desfaz.
  Listar as rodadas não o cria.
- Duelam todas as páginas de um pedido entre si: quatro dão seis duelos, três dão três, duas dão um. A semente sorteia a
  ordem dos pedidos, dos pares e dos lados.
- A última cédula é a de agora. "Votar de novo" acrescenta outra, com ids, ordem e lados novos; as anteriores ficam.
- `shot-1280.png`, `shot-1280-top.png` e `shot-390.png`, na pasta da execução, guardam os prints já desenhados.

### Nada liga a página ao agente antes da revelação

O `duel.json` sabe de quem é cada página, porque está no disco do dono; as respostas, não. Até o `reveal`:

- cada página tem um id próprio da cédula, sem apelido por agente, e as listas saem em ordem de id, que é sorteado;
- o andamento (`overview.active`, `interrupted`, evento `bench` e `GET runs/{id}`) sai com `kind: "duel"`, `session` e
  `since_ts` nulos, custo e estimativa nulos, `failed` zero e a execução que falhou como `done`; o erro da rodada troca o
  nome da sessão pelo do agente;
- `GET runs/{id}/execs/{exec}` é 409 `bench_duel_blind`, antes e depois da revelação;
- o aviso do fim diz só que o duelo está pronto.

Durante a criação a tela mostra quais agentes ainda trabalham, porque é preciso para pausar, tentar de novo ou seguir sem
um. Sem envelope de leitura (ver [Isolamento das execuções](#isolamento-das-execuções): Windows, Linux sem `bwrap`, macOS
sem `sandbox-exec`), um agente pode ler as páginas dos outros enquanto cria a dele. O duelo roda assim mesmo, e o
`run.json` grava `isolation: "none"`.

### Rotas

Só do dono, como o resto de `/api/bench`. As que mudam a votação devolvem o duelo inteiro.

| Rota | O que faz |
|---|---|
| `GET duels/asks` | `{asks, own_max_chars}`. |
| `POST duels` | `{request_id, competitors, asks, own?}`, com quatro competidores diferentes. 202 com `run_id`. |
| `GET duels/{id}` | O duelo: `phase`, `stage` (`creating`, `voting`, `counted`, `revealed`), `revision`, `again` (já houve outra votação, com os nomes vistos), `voted`, `total`, `last_vote` (o duelo do último voto, o único que se desfaz), `asks` (com `pages` e quantas `failed`), `matches` e `results`. |
| `PUT duels/{id}/votes/{match}` | `{choice: "a" \| "b" \| "tie"}`. O mesmo voto repetido é aceito. |
| `DELETE duels/{id}/votes/{match}` | Desfaz o último voto. |
| `POST duels/{id}/reveal` | Depois do último voto. Não tem volta. |
| `POST duels/{id}/restart` | `{revision}`: votar de novo, depois de revelar. |
| `GET duels/{id}/pages/{page}` | O HTML, como texto. |
| `GET duels/{id}/pages/{page}/shot?width=1280\|390` | O print da página em PNG. Com `width=1280&top=1`, só a primeira tela, para a miniatura. Outra combinação é 400 `bench_invalid_request`. |
| `GET duels/ranking` | `{rows, votes, unreadable}`. |

- **Página:** sai como `text/plain`, com `Content-Security-Policy: sandbox`, `nosniff` e `no-store`: aberta num navegador,
  mostra o código. O servidor põe na frente dela uma política sem rede nenhuma (só o que vem embutido, `data:` e
  `blob:`), que também proíbe envio de formulário, e uma memória no lugar do armazenamento, que a origem isolada recusa.
  Os apps a abrem isolada, sem ponte com o app e sem o token.
- **Print:** sai de um Chromium sem rede, um por vez no servidor. Sem Chromium é 404 `bench_duel_no_image`, e tentar de novo não resolve;
  desenho que falhou ou fila cheia por 30 s é 503 `bench_duel_image_failed`, e tentar de novo pode resolver.
- **Recusas da votação** (409): `bench_duel_not_ready`, `bench_duel_vote_conflict`, `bench_duel_not_last_vote`,
  `bench_duel_revealed`, `bench_duel_votes_missing` (com `missing`), `bench_duel_stale` e `bench_duel_not_revealed`. As de
  `vote_conflict` e `not_last_vote` trazem a votação de agora em `detail.params.duel`.
- **404:** rodada que não existe ou não é duelo é `bench_run_not_found`; dupla ou página de fora da cédula de agora, ou página que
  saiu do disco, é `bench_not_found`.
- **`results`** (nulo até a revelação) tem uma linha por agente, do mais votado ao menos: `position` (igual no empate), `wins`, `ties`, `losses`,
  `points` (vitória 1, empate 0,5), `agent_s`, `usd`, `usd_partial`, `pages`, `thumb` (a página da miniatura) e `failed`, com o pedido e o motivo.
  O gasto soma o das tentativas perdidas. Motivo fora da lista conhecida sai como `invalid`.
- **Seguir sem um agente** tira todas as páginas dele, também as que já estavam prontas, dos duelos e do resultado.
- **Ranking:** soma a última cédula revelada de cada duelo por harness, motor, modelo e esforço, sem a conta. `pct` é a
  parte dos pontos possíveis, e `effort` só sai quando o mesmo modelo aparece com mais de um. O mesmo agente em duas contas
  não pontua contra si. `unreadable` conta os duelos de fora porque o `duel.json` não se leu.

O `draft.json` guarda as escolhas do Novo duelo em `new_duel` e um `duel_request_id` só dele, trocado quando o duelo
começa. O `request_id` que já começou uma rodada do outro tipo é 409 `bench_request_conflict`.

`overview.duels` lista os duelos (`run_id`, `created_ts`, `phase`, `stage`, `asks`, `agents`, `pages_done`, `pages_total`,
`voted`, `total`). O evento `bench` ganha `duel: {run_id, revision}` a cada gravação de voto, e o outro aparelho relê a partir
da revisão; o `finished` de um duelo leva `kind: "duel"`.

## Pedido livre (`/api/bench/requests`)

A pessoa escreve ou fala um pedido qualquer, cada agente responde uma vez, sem ver os outros, e ela escolhe a resposta de
que mais gostou. Por baixo é um duelo de um pedido só (`kind: "duel"` no `run.json`, com `duel.asks[0].request`): a mesma
fila, pausa, Parar, retomada e cegueira. O que muda é a resposta, que pode ser texto, e a escolha, que é uma só entre todas.
Código em `crates/hangar-bench/src/duel/request.rs`.

- De 2 a 6 agentes, texto de até 8000 caracteres, até 10 anexos. Prazo de 30 min. Uma rodada por vez, de qualquer tipo.
- **Resposta:** se o agente deixou `resposta.html` na raiz da cópia, ela é uma página (`artifact.kind: "page"`, com as
  mesmas travas do duelo). Sem ele, vale a última mensagem (`artifact.kind: "text"`, em `reply.md`); o caminho da cópia sai
  do texto, porque diz de quem ela é. Sem as duas, a execução é `page_error` com `answer_missing`. A mensagem só vale quando o
  agente terminou (`ok`): a última fala de quem parou no meio é um aviso, não a resposta. A página pronta vale assim mesmo. Se a
  conversa não pôde ser lida, a execução é `setup_error`, e não "não respondeu".
- **Projeto:** a cópia parte do último commit do projeto escolhido; o que não foi commitado fica de fora, o original some do
  agente quando há envelope de leitura, e nada do que ele muda volta para lá. Pasta que não é um repositório git com commit é 400.
- **Anexos:** sobem por `POST /api/assistant/uploads` e entram na cópia em `anexos/`; a rodada guarda os dela em `files/`.
- A conversa da execução fica em `exec/<exec>/chat.json`, porque a sessão fecha no fim.
- A escolha entra no Meu ranking como uma vitória da escolhida sobre cada uma das outras; empate, como empate entre todas;
  "nenhuma serviu" não conta.

`duel.json` guarda `pick` na cédula, sem `matches`:

```json
{"seed": "…", "pages": [{"id": "pg-…", "exec_id": "duel-own__a"}], "matches": [],
 "pick": {"choice": "answer", "answer": "pg-…", "over": ["pg-…"], "ts": 1766500000.0}, "revealed_ts": 1766500000.0}
```

A cédula nasce na primeira leitura com tudo pronto: as letras (A, B, C…) são a ordem dos ids, sorteados. As letras da criação
são outras, tiradas do id da rodada e nunca gravadas (`revision` 0): um agente pausado aparece pelo nome, e a única letra parada
seria a dele. Quem sai do pedido some da lista.

| Rota | O que faz |
|---|---|
| `POST requests` | `{request_id, competitors, text, project?, files?}`; `files` é `[{file, name}]`, com o `file` que o envio devolveu. 202 com `run_id`. |
| `GET requests/{id}` | O pedido, abaixo. |
| `POST requests/{id}/pick` | `{choice: "answer", answer}`, `{choice: "tie"}` ou `{choice: "none"}`. Revela os nomes na hora. A mesma escolha repetida é aceita; outra é 409 `bench_duel_vote_conflict`, com o pedido de agora em `detail.params.duel`. |
| `POST requests/{id}/restart` | `{revision}`: escolher de novo, com letras novas. A escolha de antes vale no ranking até a nova. |
| `GET requests/{id}/answers/{answer}/chat` | `{events}`, no formato do histórico de uma sessão, vazio para quem falhou antes de conversar. Só depois da escolha; antes é 409 `bench_duel_blind`. |
| `GET duels/{id}/pages/{answer}` e `/shot` | Os mesmos do duelo. Com `raw=1`, a página como o agente a escreveu, para baixar. |

```json
{"run_id": "…", "phase": "running", "stage": "creating", "revision": 0, "again": false, "prompt": "…", "project": "nome da pasta",
 "files": ["foto.png"], "pick": null,
 "answers": [{"id": "pg-…", "state": "working", "step": "answer", "since_ts": 1766500000.0, "agent_s": null, "kind": null, "text": null,
   "reason": null, "competitor": null, "usd": null, "usd_partial": false}]}
```

- `stage`: `creating`, `choosing` ou `revealed`.
- `state` da resposta: `queue`, `working`, `done` ou `failed`. `step`, só enquanto trabalha: `answer`, ou `page` quando a
  página já existe na cópia. `since_ts` e `agent_s` só saem durante a criação e depois da revelação.
- `kind` (`page` ou `text`) e `text` só saem com todas prontas. `reason`, `competitor`, `usd` e `usd_partial` só depois da
  escolha; `competitor` tem o formato do duelo, e os motivos são os dele e `answer_missing`.
- `pick`: `{choice, answer}`.

`overview.requests` lista os pedidos, do mais novo ao mais velho: `run_id`, `created_ts`, `phase`, `stage`, `title` (a primeira
linha), `agents`, `answers_done` (sem as que falharam) e `picked` (`{choice, name, harness}`, nulo antes da escolha). Eles não entram em `overview.duels`.
O resumo da rodada (`overview.active`, `interrupted` e o evento) sai com `kind: "request"` e `running` vazio, porque a lista de
quem ainda trabalha diria de quem é cada letra; `GET runs/{id}` de um pedido devolve `execs: []` pelo mesmo motivo; `paused` continua com o nome, porque é preciso decidir. O evento `bench` avisa a
escolha no mesmo campo `duel` da votação, e o `finished` leva `kind: "request"`. O `draft.json` ganha `new_request`
(`{competitors, text, project, files}`) e `ask_request_id`.
