# Máquina principal: a mesma configuração em todas as máquinas

> **For agentic workers:** execute task a task, marcando `- [x]`. Recorte só a Task da vez. O mock aprovado é contrato.

**Goal:** quem usa mais de uma máquina escolhe uma principal, uma vez, sem poder pular. Dali em diante, ajustes do
Hangar, chaves de API e regras pessoais mudados em qualquer máquina valem em todas. Skills, plugins, hooks e MCP não vão
sozinhos: a diferença aparece e a pessoa manda com um toque.

**Architecture:** crate novo `hangar-main-machine` com a decisão pura (escolha da principal, base de cada entrada, quem
vence, diferenças ignoradas); `hangar-config-bundle` e `hangar-harness-setup` continuam donos do que viaja e de como se
aplica, agora com remoção e parte portável; `hangar-server/src/main_machine/` tem as rotas, o ciclo de cada máquina com a
principal e o aviso; `packages/core` junta os estados das máquinas; nativo e Expo têm a tela obrigatória e as diferenças.

**Tech Stack:** Rust (`crates/`), GPUI (`desktop-native/`), Expo (`mobile/`), `packages/core`, `messages/*.json`.

**Mock aprovado (26/12/2026, já com os checks de quem recebe):** `docs/mocks/2026-12-26-maquina-principal/mock.html` (`?m=desk` e `?m=mob`; abre no navegador e
roda sozinho), `folha-desktop.webp` e `folha-celular.webp`. A faixa de legenda, a câmera do desktop e os nomes das máquinas são só do vídeo.

**Decisões do dono (26/12/2026):**
- Editar em qualquer máquina vale em todas: a mudança vai à principal e dela às outras. Principal desligada: vai quando voltar.
- Vão sozinhos: ajustes do Hangar, chaves de API e regras pessoais. O resto só com o toque dele.
- A escolha aparece ao abrir o app, fora das novidades, e não dá para pular.
- Na mesma tela, depois da principal, cada outra máquina tem um check, marcado por padrão. A desmarcada fica separada: não
  recebe nem manda nada. O mesmo ajuste fica em Máquinas ("Receber ajustes da principal").
- Diferença avisa até ser sincronizada ou marcada com "Deixar assim".

## Como funciona

**Quem fala com quem.** Só cada máquina com a principal (estrela), pelo `PeerClient`. Quem decide é sempre a máquina
que não é a principal. Ela puxa a cada 60 s, e a principal a acorda com um aviso quando algo muda. Se ela não alcança a
principal, o estado diz isso, com o que fazer; não fica "esperando".

**Quem vence, sem relógio.** Cada máquina guarda, por entrada (`item/chave`), a *base*: o par de hashes (o daqui, o da
principal) na última vez em que as duas ficaram acertadas. São dois porque o destino pode gravar algo diferente do que
recebeu (versão sem um campo novo, Windows sem permissão de execução). Cada lado se compara com o seu.

| Base | Aqui | Principal | O que acontece |
|---|---|---|---|
| qualquer | igual à principal | — | só grava a base |
| tem | sumiu | sumiu | tira a entrada da base |
| tem | não mudou | mudou | traz da principal |
| tem | mudou | não mudou | manda à principal |
| tem | mudou | mudou | vale a principal; o daqui vai para o backup e fica registrado como conflito |
| tem | sumiu | existe | diferença: "Apagar em todas" ou "Trazer de volta" |
| tem | existe | sumiu | diferença: "Apagar em todas" ou "Manter" |
| não tem | não existe | existe | traz da principal |
| não tem | existe | existe, outro valor | vale a principal; o daqui vai para o backup e fica registrado como conflito |
| não tem | existe, na primeira vez | não existe | fica aqui e vira diferença |
| não tem | existe, depois da primeira vez | não existe | é novo: manda à principal |
| qualquer | retida ou não lida, de qualquer lado | — | nada acontece e a base não muda |

**Nada é apagado sozinho.** Sumir nunca apaga nas outras: vira diferença e espera o toque. Assim um backup velho, uma
principal reinstalada ou uma leitura errada não levam a configuração das outras junto.

**Ausente é sempre "sumiu".** O arquivo de ajustes pode ser recriado com um campo só (abrir uma sessão já faz isso), e ler o
resto como "padrão" limparia as outras. Voltar ao padrão só viaja quando a pessoa redefine no Hangar: `POST /api/config` registra
a preferência em `resets`, e ela passa a valer como um valor. Serviço com chave nunca entra em `resets`.

**Um serviço é uma entrada só.** Endereço, chave, modelo e vínculo do cadastro mudam juntos, com um hash e um vencedor:
nunca o endereço de uma máquina com a chave de outra.

**Retida** é a entrada que fica na máquina: serviço em endereço local ou de rede privada (`local_host()`), ou chave gravada que a versão de um dos lados não
conhece (cada lado declara as que conhece). **Não lida** é arquivo ilegível ou link quebrado. Arquivo que não existe é "não existe".

**De quem é a base.** Da principal atual: ela tem um `store_id` aleatório, criado junto com o estado, um `counter` que só cresce
e uma *trilha*: uma marca aleatória por passo do `counter`, as últimas 1000 em ordem. Quem segue guarda a última marca que viu.
- Trocou só o nome (mesmo `store_id`): nada muda além do nome.
- Ficou separada: ao sair e ao voltar, o acerto é esquecido, e a volta é uma primeira vez.
- Trocou de `store_id`: fica a base das entradas em que a nova principal tem o mesmo hash que a base, para não
  perder edição ainda não enviada. O resto recomeça como primeira vez, e as liberações que já existem lá contam como vistas.
- A última marca vista não está na trilha (backup velho restaurado, mesmo que o `counter` já tenha alcançado o de antes): nada é trazido sozinho. Cada entrada que difere vira diferença, até a pessoa escolher.

**A escolha** é um valor só, com a principal, as máquinas separadas e `(stamp, origin)`. Todas a repassam a todas, como o
`hide-children` já faz, e toda resposta entre máquinas a leva junto. Quem não é a principal, ou recebe pedido de uma separada, recusa.

**O que vai sozinho:**

| Item | O que leva | O que fica na máquina |
|---|---|---|
| `hangar_prefs` | as chaves editáveis do `runtime-config.json`, `worktrees` e `placement` | `sync`, `term_origins`, `scan_roots`, `editor`, `tts_local_cmd`, `jev_texto_cmd`, `last_session_provider`; linhas de `transcription_providers` do tipo `whisper_cpp` ou com endereço local; serviço em endereço local |
| `engines` | motores e as chaves deles | motor com `base_url` local |
| `api_keys` (novo) | cadastro de chaves e o vínculo `memory_semantic` (os outros vínculos vão com o serviço, em `hangar_prefs`) | chave com endereço local; vínculo `memory_dream`, que é só de quem sonha |
| `hangar_settings` (novo) | padrões e opções de sessão, ocultar sessões | ordem das contas: as contas são de cada máquina e o id leva o caminho da pasta |
| `claude_instructions` | `~/.claude/*.md` e `rules/` | `CLAUDE.local.md`; o bloco que o Hangar escreve no `CLAUDE.md` (muda com a versão) |

**O que só vai com o toque:** `claude_skills`, `claude_agents`, `claude_hooks`, `claude_plugins`, `claude_mcp`, `claude_env`,
`claude_settings`, `codex`. **Nunca:** login de conta, porta, IP, tokens, tarefas agendadas, cofre, aparência.

**Um toque leva a todas, inclusive às desligadas:** a principal guarda a entrada como *liberada*, com o hash (ou "apagar") e um número.
Cada máquina aplica cada liberação uma vez só e guarda o número; o que for editado depois volta a ser diferença. A
principal só entrega se o conteúdo de agora for o liberado. "Deixar assim" numa máquina vence
a liberação enquanto o conteúdo dali for o mesmo. Máquina nova não aplica liberação anterior à entrada dela. Não há fila.

## Global Constraints

- Nada no Python. Módulo novo é crate próprio sobre o `hangar-core`; nenhum crate depende do `hangar-server`.
- Build e teste só com pedido do dono no turno, um por vez, por `scripts/cargo-pinned`. Cada Task escreve os testes do
  comportamento dela e diz que não rodaram. No fim, só `cargo check` do que mudou e `npm run check`.
- Teste: HOME temporário, relógio injetado, espera por sinal, dublê só na rede entre máquinas.
- Texto por `m.<chave>()`/`tr_shared`, `pt.json` e `en.json` no mesmo commit.
- Rota nova: só do dono, fora da 8766, em `routes.rs`, `owned_routes.rs`, `API_ROUTES` e `SERVER_CODES`
  (`crates/hangar-telemetry/src/events/catalog.rs`) na mesma Task.
- Valor de segredo nunca em log, diário, erro, evento ou estado: só o nome da entrada.
- Repositório público: sem nome de pessoa, de máquina ou caminho real em commit e doc.

## Review Focus

1. **Nada se perde calado:** todo valor trocado ou removido vai antes para `~/.hangar/config-sync/backups/`; conflito aparece no estado.
2. **Sem vaivém:** aplicar o que veio da principal não conta como mudança local; a base só anda depois de gravar dos dois lados.
3. **Corrida:** toda gravação, aqui e na principal, leva o hash esperado da entrada, conferido dentro da trava do arquivo na hora de gravar. Mudou no meio: a entrada é recusada e o ciclo decide de novo.
4. **Só o toque apaga:** nenhum caminho automático remove nada. Hoje o `runtime-config.json` ilegível sai como `{}` com `ok: true` (`export.rs`): precisa sair como não lido.
5. **Link continua link:** `CLAUDE.md` que aponta para `AGENTS.md`, ou para fora da pasta, não pode virar cópia solta.
6. **Ninguém preso:** a tela obrigatória só abre com pelo menos uma máquina que possa ser escolhida, e falha ao gravar tem "Tentar de novo".
7. **Parado custa quase nada:** sem mudança, só `stat` dos arquivos e um pedido pequeno por minuto. Skill só é relida quando um arquivo dela mudou.

## Lotes

- **Lote 1 (paralelo):** Tasks 1 e 2.
- **Lote 2 (serial):** Task 3, depois Task 4.
- **Lote 3:** Task 5.
- **Lote 4 (paralelo):** Tasks 6 e 7.
- **Lote 5:** Task 8, depois Task 9.

---

### Task 1: Crate `hangar-main-machine`, a decisão

Status: ready-for-agent

**Files:**
- Create: `crates/hangar-main-machine/Cargo.toml`, `src/lib.rs`, `src/choice.rs`, `src/plan.rs`, `src/state.rs`
- Modify: `crates/Cargo.toml`
- Referência: `crates/hangar-hide-children/src/lib.rs`

- [x] **Step 1: Escolha** — `Choice { main: String, apart: BTreeSet<String>, stamp: i64, origin: String }` em
  `~/.hangar/main-machine/choice.json`, com `choose`, `receive` e trava de arquivo no formato do `hangar-hide-children`, mais
  `role(machine) -> Main | Follower | Apart` e `renamed(old, new)`. Teste: a mais nova vence, empate pela origem, a igual não
  regrava, identificador trocado na principal e numa separada.
- [x] **Step 2: Estado local** — `~/.hangar/main-machine/state.json` (0600). De quem segue: `main`, `main_store`, `main_counter`,
  `first_done: bool`, `rewound: bool`, `base: BTreeMap<Entry, Agreed { here, main }>`, `held` (só daqui na primeira vez), `ignored: BTreeMap<Entry, Pair>`,
  `applied: BTreeMap<Entry, u64>`, `conflicts: BTreeMap<Entry, Conflict { at, backup }>`. Da máquina: `resets: BTreeSet<Entry>`. De
  quem é a principal: `store_id`, `counter`, `released: BTreeMap<Entry, Release { hash: Option<String>, number }>` (sem hash =
  apagar), limpo ao assumir ou deixar o papel. Ilegível é erro, nunca estado vazio.
- [x] **Step 3: Decidir** — `follow(state, main)` trata troca de principal, `store_id` e recuo do `counter`. `plan(local, main, state) ->
  Plan { take, send, conflicts, held, gone, settled, forgotten, releases }` é pura. Cada lado chega como `Present(hash) | Absent | Retained |
  Unread`. Teste: uma linha por linha da tabela; arquivo recriado com um campo só; máquina nova diante de "apagar" antigo; A, B e
  A de novo; `counter` que recua; edição pendente na troca; "Deixar assim" seguido de liberação; regra apagada e recriada; destino
  que gravou diferente do recebido não gera vaivém; só `releases` pode apagar.
- [x] **Step 4: Diferenças** — `differences(local, main, state) -> Vec<Difference { entry, side: OnlyHere | OnlyMain | Changed | GoneHere | GoneMain, versions }>`,
  sem as ignoradas com o mesmo par de hashes. Teste: ignorada some, e volta quando um dos lados muda.
- [x] **Step 5: Commit** — `feat(main-machine): decide which side wins from the last agreed state`.

### Task 2: O que viaja: parte portável, itens novos, remoção e link

Status: ready-for-agent

**Files:**
- Modify: `crates/hangar-config-bundle/src/{bundle.rs,apply.rs,files.rs,source.rs}`
- Modify: `crates/hangar-harness-setup/src/config_sync/{export.rs,apply.rs,apply_run.rs,preferences.rs}`
- Modify: `crates/hangar-harness-setup/src/config_sync/runtime.rs`, `crates/hangar-memory-service/src/api_keys.rs`,
  `crates/hangar-runtime/src/session_defaults/store.rs`, `crates/hangar-server/src/session_defaults.rs`,
  `crates/hangar-server/src/config_sync/{http.rs,apply_http.rs,runtime_http.rs}`
- Modify: `packages/core/src/configSync.ts`, `desktop-native/src/app/shared_config.rs` (as outras duas cópias da lista de itens)

- [x] **Step 1: Leitura honesta** — `read_json(..).unwrap_or_else({})` do `hangar_prefs`, e link quebrado saem no manifesto
  como não lidos, com a entrada quando houver; arquivo inexistente sai como não existe. `worktrees` e `placement` sem arquivo
  também. `POST /api/config` com valor redefinido registra em `resets`. `remember_provider` (`session_open/server.rs`) passa a gravar pela
  trava `WRITES`: hoje regrava o arquivo inteiro sem ela e pode desfazer o que o ciclo aplicou. O manifesto traz também a lista de preferências que a versão conhece. A cópia manual segue igual. Teste: arquivo
  corrompido não gera ação; HOME vazio recebe tudo da principal.
- [x] **Step 2: Serviços e parte portável** — `portable(item, value)` separa o que fica na máquina, listado como retido, e
  `overlay(item, local, incoming)` o devolve ao gravar. Cada serviço é uma entrada, com os campos listados por nome: transcrição
  (`transcription_base_url`, `transcription_model`, `groq_api_key`, `transcription_providers` e o vínculo, que é um só), organização
  (`llm_*`), resumo (`llm_briefing_*`), Jev (`jev_endpoint` e os dele), `jev_texto_*`, `jev_aux_*`, ElevenLabs. Os nomes saem de
  `SECRETS`, `preferences.rs` e `propagate_features`; um teste falha se um segredo ficar fora de grupo. Local é o que `local_host()`
  (`hangar-accounts-service/src/engines/store.rs`) diz, redes privadas incluídas; ela desce para o `hangar-core`. Fila só com linhas locais sai como retida,
  nunca vazia. Teste: linha local da fila sobrevive na mesma posição; serviço que virou local não muda nas outras; os dois lados mudam partes diferentes e um vence inteiro.
- [x] **Step 3: Cadastro de chaves** — item `api_keys`, uma entrada por chave, mais `binding/memory_semantic`. Aplicar grava o cadastro
  sem propagar para os serviços do mesmo pacote: cada um já viaja com a chave dentro, e propagar aqui mudaria o hash dele no meio.
  O serviço que não veio (retido na origem, ou cópia só das chaves) e ainda usa o segredo de antes acompanha a chave. Por isso a
  chave e os serviços dela vão sempre no mesmo pacote.
  `memory_dream` do destino é propagado se a chave dele mudou. Teste: segredo e modelo trocados juntos chegam juntos; o vínculo da
  transcrição continua; trocar para IA local numa máquina não tira o vínculo das outras.
- [x] **Step 4: Mesma chave, ids diferentes** — cada máquina migrou com um `ak_<aleatório>` próprio. Na primeira vez, rodar a migração
  local e casar por provedor, endereço e segredo, adotando o id da principal em `keys`, `bindings` e `api_key_id`. Teste: duas
  máquinas com as mesmas chaves não terminam com o dobro.
- [x] **Step 5: Vínculo depois da cópia** — aplicar `hangar_prefs` mantém o `api_key_id` que veio (hoje `apply_checked` o tira quando a
  chave muda) e chama `reconcile_runtime_changes` no fim, como `POST /api/config`. Hoje não chama, e a próxima troca de chave
  pode gravar a antiga por cima; vale também para a cópia manual. Teste com esse caso.
- [x] **Step 6: `hangar_settings`** — `session-defaults.json`, `session-options.json` e `session-auto-hide.json`: uma entrada por escopo nos padrões e uma por arquivo nos outros dois.
  A gravação dos dois primeiros desce de `crates/hangar-server/src/session_defaults.rs` para
  `crates/hangar-runtime/src/session_defaults/store.rs`; o terceiro já tem `session_visibility/config.rs`. O servidor passa esses
  donos ao `hangar-harness-setup` pelos `services` do `Apply`, sem dependência nova entre os crates. O valor é lido pelo tipo local
  antes de gravar: esses arquivos recusam campo desconhecido, e gravar um impediria criar sessão. Teste com campo de versão mais nova.
- [x] **Step 7: Resultado por entrada** — aplicar devolve `applied | refused(code) | stale` por entrada: preferência recusada hoje vira
  aviso e o item termina como certo. O hash esperado é conferido dentro da trava de cada arquivo, a mesma de `POST /api/config`.
  `engines.json` tem duas travas hoje (`lock_config` na cópia, `engines.lock` na tela): gravar pela função do `engines/store.rs`.
  Depois de aplicar, a entrada é relida e esse hash vai para a base.
- [x] **Step 8: Apagar** — `removed: { item: [chaves] }` no `manifest.json` do pacote, preenchido só por uma liberação "apagar". Faz backup
  e remove motor, chave, regra ou entrada de pasta. Pacote sem o campo não remove nada (cópia manual continua como é).
- [x] **Step 9: Regras: link e bloco do Hangar** — `*.md` que é link para outro do conjunto viaja como link relativo, e cópia idêntica ao
  alvo vira link. Arquivo que fica em branco sem o bloco do Hangar conta como não existe: o instalador cria um assim, e uma principal
  sem regras limparia as das outras. Link para arquivo comum fora do conjunto: grava no alvo, como `claude_md_block.rs` faz. No Windows sem permissão de
  link, cópia com aviso. O trecho entre os marcadores do bloco do Hangar sai do hash e do pacote, e o do destino é mantido.
  Teste no Unix: os dois links continuam links; versões diferentes do bloco não geram mudança.
- [x] **Step 10: Permissão de execução** — o Windows não a enxerga: o manifesto de lá a declara desconhecida, a comparação a ignora e o
  Linux mantém a que tinha.
- [x] **Step 11: Itens nas três listas** — `ITEMS`, `CONFIG_SYNC_ITEMS` e a do nativo, com os rótulos em `pt.json` e `en.json`. Máquina
  antiga ignora item que não conhece no manifesto; o pedido a ela só leva os itens que ela listou.
- [x] **Step 12: Commit** — `feat(config-sync): carry API keys and session settings, and confirmed removals`.

### Task 3: Servidor: escolha, ciclo e estado

Status: ready-for-agent

**Files:**
- Create: `crates/hangar-server/src/main_machine/{mod.rs,routes.rs,cycle.rs,snapshot.rs}`, `crates/hangar-server/tests/it/main_machine.rs`
- Modify: `crates/hangar-server/src/{lib.rs,routes.rs,owned_routes.rs,machine_peers/mod.rs}`, `crates/hangar-server/src/config_sync/apply_http.rs`,
  `crates/hangar-telemetry/src/events/catalog.rs`

- [x] **Step 1: Retrato barato** — `snapshot.rs` guarda os hashes dos itens automáticos e refaz só o item cujo arquivo mudou
  (tamanho e data de cada arquivo). Gravação pelas rotas do Hangar acorda o ciclo na hora; edição feita fora aparece na volta de 60 s.
- [x] **Step 2: Aplicar sem HTTP** — extrair de `apply_http.rs` uma função `apply(state, bundle, items)` com a mesma trava `APPLYING`; a rota passa a chamá-la.
- [x] **Step 3: Rotas** — `GET /api/main-machine` (escolha, papel, por etapa `settings`/`keys`/`rules` o estado
  `waiting|sending|done|failed`, última vez em dia, conflitos, código do erro, diferenças); `PUT /api/main-machine`
  (`{main, apart, known}` do dono ou `{main, apart, version}` de outra máquina); `POST /api/main-machine/conflicts/seen` ("Entendi");
  `GET /api/main-machine/entries?revision=` (`store_id`, `counter`, escolha, versão do app, hashes e liberadas; `{same: true}` com 200 se igual, porque o
  `PeerClient` trata 304 como recusa); `POST /api/main-machine/deposit`
  (pacote só com itens automáticos e o hash esperado de cada entrada; responde o resultado por entrada); `POST /api/main-machine/wake`.
- [x] **Step 4: Ciclo** — uma tarefa por servidor. Toda máquina repassa a escolha a todas. A principal acorda as outras quando a revisão muda. As
  que seguem: lê as entradas, decide pelo crate, traz por `GET /api/config-sync/bundle`, manda por `deposit`, grava a base.
  Chave e os serviços vinculados a ela vão no mesmo pacote.
  Todo item pedido leva a lista dele em `keys` (item sem lista vai inteiro), em lotes que caibam na URL. Itens automáticos só por
  `send_secret`. `worktrees` e `placement` vindos de versão mais antiga que a da principal são recusados: ela apagaria campo que não
  conhece. Uma rodada por vez; a separada não roda.
- [x] **Step 5: Identificador** — `PUT /api/peers/identificador` na principal ou numa separada regrava a escolha com o nome novo e carimbo novo, e repassa.
  Escolha que aponta para um identificador que nenhuma máquina usa vale como sem escolha. Teste com a troca.
- [x] **Step 6: Falhas** — principal fora do ar é estado normal (espera); a que nunca foi alcançada daqui é "não alcança a principal". Token recusado, versão antiga (404 sem código) e item com erro
  têm código próprio no estado e um aviso no log por causa, sem repetir a cada volta.
- [x] **Step 7: Testes de integração** — dois e três servidores: mudar na principal chega; mudar na outra chega em todas; as duas
  mudam e a principal vence com backup; principal fora e volta; principal reinstalada com o mesmo id não apaga nada;
  arquivo ilegível não apaga nada; edição no meio da aplicação não se perde; máquina desligada na
  troca de principal acha a nova; backup velho restaurado na principal não reverte as outras; a separada não recebe nem manda.
- [x] **Step 8: Commit** — `feat(main-machine): keep settings, keys and rules equal through the main machine`.

### Task 4: Diferenças: mostrar, sincronizar e deixar assim

Status: ready-for-agent

**Files:**
- Create: `crates/hangar-server/src/main_machine/differences.rs`
- Modify: `crates/hangar-config-bundle/src/{apply.rs,install.rs}`, `crates/hangar-harness-setup/src/config_sync/export.rs`,
  `crates/hangar-server/src/{routes.rs,owned_routes.rs}`, `crates/hangar-server/src/main_machine/{routes.rs,cycle.rs}`, `crates/hangar-server/tests/it/main_machine.rs`, `crates/hangar-telemetry/src/events/catalog.rs`

- [x] **Step 1: Medir só quando muda** — a cada 5 min, `stat` de todos os arquivos de cada skill, agente, comando e hook (sem as pastas
  pesadas que o pacote já pula), do `settings.json` e do `config.toml` do Codex. Só a entrada que mudou é relida. Do `.claude.json`, que
  o Claude regrava durante o uso, só conta `mcpServers`. Teste: editar `skills/x/scripts/y` aparece; mexer no resto do `.claude.json` não relê nada.
- [x] **Step 2: Sincronizar** — `POST /api/main-machine/differences/sync { entries: [{entry, keep: "here" | "main" | "delete"}] }`: `here` manda
  à principal, que libera a entrada; `main` libera a que já está lá; `delete` libera o apagar em todas. Vale também para o que sumiu
  dos itens automáticos. Responde na hora com um `id`, e o andamento por entrada e por máquina sai no `GET /api/main-machine`.
  Só apaga o que `can_delete` diz: o que é automático, skills, agentes, comandos, variáveis, hooks (evento ou arquivo) e plugins. MCP, ajustes soltos do
  `settings.json`, barra do Claude e Codex ficam de fora: o espelho das contas não tira delas o que falta no principal, ou outro dono também os grava.
- [x] **Step 3: Liberadas** — o ciclo aplica cada liberação uma vez (`applied`), inclusive na máquina que estava desligada, e nunca por cima
  de "Deixar assim". Conteúdo pesado vai por rota própria, `POST /api/main-machine/heavy`, uma entrada por pacote, prazo pelo tamanho
  (`upload_timeout`), que responde com `id` e aplica depois: instalar um plugin leva minutos. `deposit` continua síncrono. O corpo é uma linha de JSON com a ordem e, em `here`,
  o pacote cru depois dela; `GET` na mesma rota diz como a ordem está, segurando a resposta por alguns segundos.
- [x] **Step 4: Plugin que falhou não conta como igual** — hoje `enabledPlugins` é gravado antes de instalar e a falha vira aviso. Neste
  caminho ele só é gravado depois da instalação, e a comparação olha também `installed_plugins.json`. A diferença continua na
  tela com o motivo que o `claude` deu, e só outro toque tenta de novo. Teste com instalação que falha.
- [x] **Step 5: Deixar assim** — `POST /api/main-machine/differences/ignore { entries }` grava o par de hashes.
- [x] **Step 6: Testes** — skill só numa máquina chega à principal e à terceira; terceira desligada recebe ao voltar; ignorada volta ao mudar; versão escolhida vence nas três;
  editar depois de liberada não é desfeito e vira diferença;
  apagar em todas apaga nas três, com backup; liberação de uma principal nova não é confundida com a da antiga.
- [x] **Step 7: Commit** — `feat(main-machine): show what differs and send it with one tap`.

### Task 5: Núcleo dos clientes

Status: ready-for-agent

**Files:**
- Create: `packages/core/src/mainMachine.ts`, `packages/core/src/mainMachine.test.ts`
- Create: `desktop-native/src/api/main_machine.rs`
- Modify: `desktop-native/src/api/mod.rs`, `mobile/src/features/machines/api.ts`, `messages/pt.json`, `messages/en.json`

- [x] **Step 1: Quando perguntar** — `mainMachineGate(servers, reads)`: duas ou mais máquinas próprias (sem convite, sem demonstração,
  sem desativada), nenhuma com escolha e pelo menos uma escolhível. Diz por máquina: escolhível, desligada, token recusado ou desatualizada.
- [x] **Step 2: Gravar** — `chooseMain(main, apart)` grava em toda máquina própria que responde e, onde falta, liga cada uma à principal com
  `POST /api/peers`. Hoje essa chamada só existe em `mobile/src/features/machines/api.ts` (`registerPeer`, `registerBoth`) e em
  `desktop-native/src/app/machines/add.rs`: a do Expo desce para o core. Ligação que já existe não é regravada, porque trocar o
  endereço derruba a rota do Connect. `peerSecret` e `ownerAddress` descem junto. Máquina que entrou pelo Connect só tem credencial de aparelho, que
  nunca vira credencial de outra máquina: ela aparece como "Falta ligar", com o botão que abre o fluxo atual de Máquinas.
- [x] **Step 3: Quem chegou depois** — máquina própria que responde sem a escolha, com uma mais velha, ou sem ligação com a principal, recebe as duas do app
  sozinha, sem perguntar de novo: a que estava desligada na hora e a adicionada depois. Chamado ao abrir o app e ao adicionar máquina.
- [x] **Step 4: Juntar** — etapas das três linhas e estado por máquina para a animação; diferenças de todas as máquinas numa lista só, pela entrada.
- [x] **Step 5: Repetir no nativo** com os mesmos casos, em `packages/core/src/mainMachine.fixtures.json` lido pelos dois.
- [x] **Step 6: Textos** — os do mock, em pt e en, mais os de falha: "Não deu para gravar em {machines}. Tentar de novo" e "{machine} não recebeu: {reason}"; "Apagado em {machine}", "Apagar em todas",
  "Trazer de volta" e "Manter"; "Falta ligar"; o da principal inalcançável dos dois lados.
- [x] **Step 7: Commit** — `feat(core): decide when to ask for the main machine`.

### Task 6: Nativo

Status: ready-for-agent

**Files:**
- Create: `desktop-native/src/app/main_machine.rs`, `desktop-native/src/app/main_machine/stage.rs`, `desktop-native/src/app/main_machine/differences.rs`
- Modify: `desktop-native/src/app.rs` (`run_post_connect`), `desktop-native/src/app/{machines.rs,topbar.rs,settings.rs,settings/navigation.rs}`,
  `desktop-native/src/tour/{anchors.rs,steps.rs}`, `desktop-native/tools/galeria.sh`

- [x] **Step 1: Ordem da abertura** — a pergunta vem antes do relatório automático e da telemetria, que esperam ela fechar.
- [x] **Step 2: Diálogo** — 600 px, `popup::dialog` sem X, `keyboard(false)`, `overlay_closable(false)`; lista, etapas e botão com os textos
  do mock. Escolhida a principal, os círculos das outras viram checks marcados e o botão conta quantas ("Ligar 3 máquinas"; nenhuma:
  "Usar só o Notebook"). Tocar na principal volta à escolha dela. Foco começa na lista; setas e Enter escolhem; leitor de tela anuncia a etapa.
- [x] **Step 3: Palco** — `connect_mark` no alto, máquinas, linhas e anéis em `canvas`, ícones que viajam pela curva. Tempos e curvas do mock,
  tirados de `motion.rs`. O ícone só parte quando a etapa começa de verdade e o ✓ só entra com a confirmação; duração mínima de 700 ms por etapa.
  Com movimento reduzido, estados finais sem viagem. GPUI não escala `div`: animar tamanho e posição.
- [x] **Step 4: Demora e falha** — passados 20 s, "Continuar" libera e o resto segue sozinho. Máquina que falhou fica com aviso e motivo no lugar do ✓.
- [x] **Step 5: Máquinas** — selo "Principal", "Ajustes em dia", "N diferenças"; painel da diferença com o palco pequeno, "Sincronizar" e "Deixar assim";
  "Tornar principal" e "Receber ajustes da principal" no detalhe da máquina. Muitas diferenças: grupos por tipo com "Marcar todas". Versões diferentes: escolher qual vale.
  Conflito e item apagado aparecem ali, o apagado com os dois botões da tabela.
- [x] **Step 6: Aviso na engrenagem** — número de diferenças no botão Configurações (`topbar-settings`) e em Máquinas na navegação; com ele, o clique abre Máquinas (`Page::Servers`) em vez de Aparência.
- [x] **Step 7: Galeria** — estados `choose`, `selected`, `sending`, `done`, `failed`, `difference`, `many`, com dados falsos.
- [ ] **Step 8: Folha mock × app (verificação manual)** — compila; só com o pedido do dono.
- [x] **Step 9: Commit** — `feat(desktop): choose the main machine and see what differs`.

### Task 7: Expo

Status: ready-for-agent

**Files:**
- Create: `mobile/src/features/mainMachine/{MainMachineGate.tsx,Stage.tsx,Differences.tsx,store.ts}` e testes
- Modify: `mobile/app/_layout.tsx`, `mobile/app/config/{maquinas.tsx,maquina.tsx,index.tsx,group/[id].tsx}`, `packages/core/src/tour.ts`

- [x] **Step 1: Tela obrigatória** — tela cheia por cima da lista, antes das perguntas de `startupQuestions`; o voltar do Android e o gesto não fecham.
  Só depois da primeira lista, sem atrasar a abertura.
- [x] **Step 2: Palco** — `ConnectMark` e `react-native-svg` com Reanimated; mesmas regras da Task 6 para início real, mínimo, demora, falha e movimento reduzido.
  Toque com `haptic.selection`; fim com `haptic.connected()`, que também vibra no Android.
- [x] **Step 3: Letra grande e tela baixa** — o palco encolhe e a lista rola; o botão fica sempre à vista.
- [x] **Step 4: Máquinas e aviso** — os mesmos selos, diferenças, conflitos, apagados e opções; número em Configurações e na linha Máquinas pelo `badge` de `SettingsMenu`.
- [x] **Step 5: Testes** — voltar não fecha; uma máquina só não mostra; escolha feita em outro aparelho fecha a tela; falha ao gravar mostra "Tentar de novo".
- [x] **Step 6: Commit** — `feat(mobile): choose the main machine and see what differs`.

### Task 8: Regra, novidade e guia

Status: ready-for-agent

**Files:**
- Modify: `docs/decisoes/plataforma.md`, `docs/USAGE.md`, `README.md` (tabela da API), `AGENTS.md` (só se couber no limite)
- Create: `docs/novidades/<data>-maquina-principal.md`

- [x] **Step 1: Regra vigente** — em "Regras vigentes" de `plataforma.md`: a principal, a base sem relógio, o que vai sozinho e o que não vai. A
  entrada "Configuração compartilhada" dizia "só manual" (25/09/2026): agora isso vale só para os itens pesados. Listar em `## Regras alteradas` do PR.
- [x] **Step 2: Novidade e dica** — pela skill `hangar-novidade`, com a animação da ligação.
- [x] **Step 3: Guia** — escolher, trocar, separar uma máquina, sincronizar uma skill.
- [x] **Step 4: Commit** — `docs(main-machine): record the sync rules`.

### Task 9: Uso real e entrega

Status: ready-for-human

- [ ] **Step 1: Duas máquinas Linux e uma Windows (verificação manual)** — com o pedido do dono: chave de transcrição cadastrada numa funciona na outra
  sem abrir configuração; regra editada fora do Hangar chega; skill instalada numa aparece como diferença e chega às três; máquina desligada recebe ao voltar.
- [ ] **Step 2: Custo parado (verificação manual)** — CPU do servidor por 10 min sem ninguém usando, antes e depois.
- [ ] **Step 3: Vídeo do app × vídeo do mock (verificação manual)** — celular e desktop, lado a lado.
- [ ] **Step 4: Revisão e PR** — `simplify`, `code-review high`, `scripts/check-pr-locally`, PR com `## Revisão local` e `## Regras alteradas`. Merge só com ok.
