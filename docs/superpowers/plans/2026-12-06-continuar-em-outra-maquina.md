# Continuar a sessão em outra máquina (#788)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** "Continuar em outra máquina" leva uma sessão aberta, com a conversa, a branch, os commits
locais, o stage, as mudanças e os arquivos novos, para outra máquina do dono, pelo canal dos peers,
sem publicar nada no remoto; a origem só fecha depois que o destino confirma.

**Architecture:** crate novo `hangar-handoff` (registro, fases, manifesto, pacote do git, `tar`,
escolha inteira/resumo) sobre o `hangar-core`; `hangar-archive-resume` põe a conversa na conta e
na pasta de lá; `hangar-server/src/handoff/` coordena as duas fases, as rotas de A e de B e a
recuperação na subida; os clientes nativo e Expo têm menu, janela com prévia e a fase na linha.

**Tech Stack:** Rust (`hangar-handoff` novo, `hangar-archive-resume`, `hangar-conversation-transfer`,
`hangar-group-store`, `hangar-server`, `hangar-send`, `hangar-telemetry`), GPUI
(`desktop-native/`), Expo (`mobile/`), `packages/core`, `messages/*.json`.

**Spec:** `docs/superpowers/specs/2026-12-06-continuar-em-outra-maquina-design.md`. Decisões do dono
(06/12): **1A** conversa inteira onde dá, resumo no resto; **2A** a worktree do Hangar na origem sai
depois da confirmação, a branch fica; **3A** grupo, pai e filhas ligadas vão junto.

## Global Constraints

- Nada nasce no Python: nenhuma linha nova em `backend/app/`.
- Módulo novo é crate próprio sobre o `hangar-core`; nenhum crate depende do `hangar-server`.
- Build e teste automatizado só com ordem do dono, um por vez, por `scripts/cargo-pinned`. Cada Task
  escreve os testes do comportamento dela; rodar segue o `CLAUDE.md`. Sem push e sem PR sem ordem.
- Git em teste: repositório temporário, `GIT_CONFIG_GLOBAL=/dev/null`, sem hooks globais.
- Todo git do pacote com `-c core.hooksPath=/dev/null -c submodule.recurse=false`,
  `GIT_LFS_SKIP_SMUDGE=1`, `GIT_TERMINAL_PROMPT=0`, pelo `hangar_workspace::process` (caminho nunca
  lido da saída como texto).
- Texto de tela por `m.<chave>()`/`tr_web`, `pt.json` e `en.json` no mesmo commit. A web
  (`frontend/`) não muda.
- Recurso visível entra no nativo e no Expo; mudança na linha da sessão vale para todas as listas
  (nativo: barra cheia e trilho, abas, seletor, busca; Expo: lista, barra do tablet, seletor).
- Rotas novas `owner_only`, fora da 8766. Evento de telemetria novo entra em `events.rs` e em
  `docs/telemetria.md` no mesmo commit.
- Repositório público: nada de caminho da máquina, nome de pessoa ou de máquina nos commits e docs.

## Review Focus

1. Nunca as duas vivas: A não acorda nem reabre enquanto B pode estar com a sessão aberta; a dúvida
   se resolve pela consulta a B (Task 7).
2. Nada some calado: toda falha diz a etapa e o que não voltou, em A e em B (Tasks 6 e 7).
3. O pacote nunca muda a origem: refs, índice, pasta e stash de A iguais antes e depois (Task 2).
4. O desfazer em B só apaga o que B criou: worktree nova, branch com troca condicionada (Task 2 e 6).
5. Transcript do Claude só sai de A depois de o processo antigo sair (regra de esperar os pids).
6. O pacote prefere o endereço salvo ao Connect (`send_secret`), com teto de 100 MiB (Task 6).
7. A worktree apagada em A é só a de `~/.hangar/worktrees`; a pasta principal nunca (Task 7).

## Lotes — o que corre em paralelo

- **Lote 0:** Task 1 (medição). Ela pode mudar a tabela por harness da spec antes do resto.
- **Lote 1 (paralelo):** Tasks 2, 3, 4, 5 e 8.
- **Lote 2:** Task 6 (B), depois Task 7 (A).
- **Lote 3 (paralelo):** Tasks 9, 10, 11 e 12.
- **Lote 4:** Task 13, depois Task 14 (uso real).

---

### Task 1: Medir a cópia e a retomada de cada harness entre duas máquinas

Status: ready-for-agent

Responde o "Não conferido" da spec antes de código. Duas máquinas Linux do dono e a VM Windows,
sessões descartáveis, nada do trabalho dele.

**Files:**
- Modify: `docs/decisoes/harnesses.md` (entrada nova "Conversa levada para outra máquina", com a medição)
- Modify: `docs/superpowers/specs/2026-12-06-continuar-em-outra-maquina-design.md` (tabela por harness, se mudar)

- [ ] **Step 1: Claude, cwd diferente (verificação manual)** — conversa curta com palavra-chave e uma
  ferramenta; copiar `<sid>.jsonl` + `<sid>/` + `file-history/<sid>/` para outra conta da outra
  máquina, na pasta do cwd de lá; `claude --resume <sid>` com e sem terminal. Anotar: lembrou a
  palavra, o `/rewind` funciona, o prompt de sistema cita o cwd antigo.
- [ ] **Step 2: Codex (verificação manual)** — rollout copiado para `sessions/AAAA/MM/DD/` de outra
  conta lá, sem tocar no sqlite; `thread/resume{threadId, cwd}` com cwd novo, thread paginada e não
  paginada; rollout comprimido, se houver.
- [ ] **Step 3: Pi e omp (verificação manual)** — mesmo caminho absoluto: copiar e retomar; caminho
  diferente: anotar o que o CLI faz sob o tmux do Hangar (`--session-id`, `-r`, `--fork`).
- [ ] **Step 4: Kimi Code (verificação manual)** — mesmo caminho: pasta da sessão + linha do
  `session_index.jsonl` + confiança; testar também sem a linha do índice.
- [ ] **Step 5: Antigravity (verificação manual)** — mesma conta Google nas duas: copiar `brain/<uuid>/`,
  `conversations/`, linha do `history.jsonl`; `agy --conversation`. Sem prova, fica resumo.
- [ ] **Step 6: Git no Windows (verificação manual)** — importar o pacote da spec na VM: symlink, bit de
  execução, nome com maiúscula diferente, `autocrlf`.
- [ ] **Step 7: Registrar** — entrada em `harnesses.md` com versão de cada CLI e o resultado; corrigir a
  tabela da spec onde a medição contrariar; commit.

### Task 2: Pacote do git no crate `hangar-handoff`

Status: ready-for-agent

Tarefa de base e de risco (contrato entre as duas pontas).

**Files:**
- Create: `crates/hangar-handoff/Cargo.toml`, `src/lib.rs`, `src/git.rs`, `tests/git.rs`
- Modify: `crates/Cargo.toml` (membro novo)

- [ ] **Step 1: Recusas da origem** — teste: merge/rebase/cherry-pick/revert/bisect em andamento,
  submódulo sujo ou com commit não publicado, ponteiro LFS, repositório sem commit → erro com código
  (`handoff_git_in_progress`, `handoff_git_submodule`, `handoff_git_lfs`, `handoff_git_empty`).
- [ ] **Step 2: Exportar** — `export(repo, id) -> Package{bundle, manifest}` com os retratos I e W da
  spec; teste: refs, índice, pasta, stash e `git status -z` da origem iguais antes e depois.
- [ ] **Step 3: Importar numa worktree nova** — `import(repo, bundle, manifest, dest)`: `verify`, busca
  da base no `origin` quando falta, ref privada, branch criada ou só avançada, `worktree add
  --no-checkout`, `checkout --no-overlay`, `read-tree`; teste com o caso da pesquisa (rename e
  deleção em stage, `MM`, bit de execução, binário, symlink, arquivo novo em pasta nova, nome fora de
  UTF-8): `git status --porcelain=v1 -z` igual dos dois lados.
- [ ] **Step 4: Conferir e desfazer** — `verify(dest)` (HEAD, `write-tree` do índice, retrato da pasta);
  `undo(Imported)` remove a worktree, volta a branch com troca condicionada ou a apaga, apaga a ref;
  teste: branch divergente e branch aberta noutra pasta recusam sem efeito; desfazer deixa o repositório
  como antes.
- [ ] **Step 5: Bordas** — sem remoto (histórico inteiro, clone do bundle tira o `origin`), HEAD solto,
  origem worktree, destino raso, teto de 100 MiB com os maiores arquivos novos na recusa, destino
  Windows (nomes por maiúscula, fora de UTF-8, proibidos) recusado pelo manifesto.
- [ ] **Step 6: Commit**

### Task 3: Registro, fases, manifesto e `tar` no `hangar-handoff`

Status: ready-for-agent

**Files:**
- Create: `crates/hangar-handoff/src/record.rs`, `src/manifest.rs`, `src/archive.rs`, `src/mode.rs`

- [ ] **Step 1: Fases** — `OutgoingPhase` (`checking`, `waiting_idle`, `parked`, `packed`, `sent`,
  `opening`, `uncertain`, `closing_source`, `complete`, `restoring`, `rolled_back`, `failed`) e
  `IncomingPhase` (`offered`, `received`, `imported`, `opened`, `committed`, `undone`); transições
  válidas como função pura; teste das inválidas.
- [ ] **Step 2: Registro durável** — gravação atômica em `~/.hangar/handoffs/<id>.json` e
  `…/incoming/<id>.json`; ilegível vira erro com código, nunca registro vazio; `recovery_action(phase)`
  da tabela da spec; teste.
- [ ] **Step 3: Manifesto** — sessão (nome, provedor, superfície, modelo, esforço, permissão, motor),
  git (da Task 2), conversa (`native` com a lista de arquivos e hashes, ou `summary`), fila pendente,
  sistema e cwd da origem; versão do formato; teste de ida e volta.
- [ ] **Step 4: `tar`** — montar e ler com o crate `tar` do workspace; nome de entrada só relativo e
  sem `..`; sha256 do arquivo inteiro; teste de entrada maliciosa recusada.
- [ ] **Step 5: Inteira ou resumo** — `mode(provider, cwd_here, cwd_there, measured)` com a tabela da
  spec (após a Task 1); teste por harness.
- [ ] **Step 6: Commit**

### Task 4: Pôr e tirar a conversa nativa por harness (`hangar-archive-resume`)

Status: ready-for-agent

**Files:**
- Modify: `crates/hangar-archive-resume/src/lib.rs`, `src/agent_paths.rs`
- Create: `crates/hangar-archive-resume/src/portable.rs`, `tests/portable.rs`

- [ ] **Step 1: Coletar na origem** — por harness, a lista de arquivos da conversa (Claude: `.jsonl`,
  `<sid>/`, `file-history/<sid>/`; Codex: rollout; Pi/omp: jsonl e artefatos ao lado; Kimi: pasta
  da sessão e a linha do índice); teste com árvores falsas.
- [ ] **Step 2: Pôr no destino** — Claude pela `move_with` existente na pasta `sanitize_cwd(cwd de lá)`
  da conta escolhida, recusando o mesmo id já presente na conta; Codex no `sessions/` da data do
  rollout; Pi/omp/Kimi só com o mesmo cwd (Kimi acrescenta a linha do índice e a confiança); cada um
  devolve o desfazer; teste.
- [ ] **Step 3: Commit**

### Task 5: Resumo com origem e destino Pi e omp

Status: ready-for-agent

**Files:**
- Modify: `crates/hangar-conversation-transfer/src/sources.rs` (Pi e omp como `SourceProvider`)
- Modify: `crates/hangar-server/src/runtime/claude_reopen/transfer/destinations.rs` (Pi e omp como destino do envelope `<hangar-handoff-context>`)
- Modify: `crates/hangar-limit-switch/src/config.rs` só se a troca entre agentes também passar a aceitá-los (perguntar antes)

- [ ] **Step 1: Origem** — `normalize_source` lê o JSONL do Pi/omp (texto de usuário e assistente);
  teste com amostra real anonimizada.
- [ ] **Step 2: Destino** — conversa nova com o envelope no primeiro turno pela fila, retirado do
  `/history` e das respostas automáticas como no Kimi; teste.
- [ ] **Step 3: Nota de mudança de máquina** — o mesmo envelope leva `kind="machine_move"` com máquina e
  pastas de antes e de agora, usado também na conversa inteira com cwd diferente; teste da retirada.
- [ ] **Step 4: Commit**

### Task 6: Lado do destino (B): rotas `/api/handoffs/incoming*`

Status: ready-for-agent

Tarefa de risco (contrato entre máquinas, prazo, desfazer).

**Files:**
- Create: `crates/hangar-server/src/handoff/mod.rs`, `incoming.rs`, `tests/it/handoff_incoming.rs`
- Modify: `crates/hangar-server/src/routes.rs` (rotas, `owner_only`)

- [ ] **Step 1: Oferta** — `POST /api/handoffs/incoming`: confere nome livre (e o reserva com
  `NameClaim`), provedor e motor instalados, conta possível, repositório (presente, a clonar ou
  ausente sem `origin`), sistema contra o manifesto; responde aceito ou recusa com código; teste.
- [ ] **Step 2: Pacote** — `PUT …/{id}/package` lê corpo cru com `http_body_limit` (100 MiB, `precheck`
  do `content-length`), confere sha256, grava no cache; teste do teto e do hash errado.
- [ ] **Step 3: Abrir** — `POST …/{id}/open`: clone pelo passo do balanceamento quando falta, `fetch`,
  importa (Task 2), confere, põe a conversa (Task 4) ou prepara o resumo (Task 5), reenfileira a fila
  pendente, abre pelo lançador único com `resume_existing` e os campos do manifesto, responde
  `target`; falha desfaz na ordem inversa e responde `etapa`, `codigo`, `nao_desfeito`; teste.
- [ ] **Step 4: Estado, `commit` e `abort`** — `GET …/{id}`; `commit` apaga o desfazer; `abort` fecha a
  sessão de lá e desfaz; sem nenhum dos dois em 24 h com a sessão viva, dá por concluído; recuperação
  na subida; teste.
- [ ] **Step 5: Commit**

### Task 7: Lado da origem (A): prévia, pedido, duas fases e recuperação

Status: ready-for-agent

Tarefa de risco (concorrência com a fila, prazo, as duas vivas).

**Files:**
- Create: `crates/hangar-server/src/handoff/outgoing.rs`, `preview.rs`, `tests/it/handoff_outgoing.rs`
- Modify: `crates/hangar-server/src/groups/peers.rs` (envio do pacote cru pelo `send_secret` longo, sem o teto de 1 MiB na ida)
- Modify: `crates/hangar-server/src/list/` (campo `handoff` na linha: fase, máquina, erro)
- Modify: `crates/hangar-server/src/session_write/table.rs` (409 `session_handoff_busy` com a mudança em curso)

- [ ] **Step 1: Prévia** — `GET /api/sessions/{name}/handoff/preview?machine=`: recusas locais (`orq`,
  convidado, pergunta aberta, git), oferta em B sem reservar, números do pacote, modo da conversa,
  avisos (convite, tarefas agendadas, portas, ignorados com tamanho); B sem a rota (404 sem código)
  vira `handoff_peer_outdated`; teste.
- [ ] **Step 2: Pedido e espera do turno** — `POST` 202 `{id}`, tarefa própria; `waiting_idle` pelo mesmo
  freio da troca de agente (`queue_held`); `DELETE` só nessa fase; escrita nova 409; teste.
- [ ] **Step 3: Parar a origem** — porta de entrada fechada; Claude sem terminal e Codex pelo `sleep_*`;
  os demais fecham o pane mantendo spec e sidecars; espera os pids saírem antes de ler a conversa;
  desfazer acorda ou reabre pelo spec; teste.
- [ ] **Step 4: Empacotar, enviar, abrir lá** — `packed` → `sent` → `opening`; falha em qualquer uma manda
  `abort` a B e reabre aqui; sem resposta à abertura vira `uncertain` e resolve por `GET` em B; teste
  com B falso que cai em cada etapa.
- [ ] **Step 5: Fechar a origem** — fecha a sessão (spec, sidecars, fila, convite), pede o `Move` do grupo
  (Task 8), apaga a worktree só se estiver em `~/.hangar/worktrees` e o conteúdo conferido em B bater
  com o daqui, manda `commit` a B; o que não fechou vai na resposta e no diário; teste.
- [ ] **Step 6: Recuperação na subida** — tabela da spec por fase; teste de cada uma.
- [ ] **Step 7: Commit**

### Task 8: Grupo e filhas mudam de máquina (`Move`)

Status: ready-for-agent

**Files:**
- Modify: `crates/hangar-group-store/src/model.rs` (`OutboxItem::Move{from, to}`)
- Modify: `crates/hangar-server/src/groups/fed_exit.rs` (aplicar na dona como o `owner_rename`)

- [ ] **Step 1: Item e aplicação** — a dona troca o membro `A::nome` por `B::nome`, reescreve `links`,
  `linked_by` e `linked_children`; máquina antiga recusa o item com 4xx e a mudança avisa; teste.
- [ ] **Step 2: Grupo local vira entre máquinas** — sessão num grupo só desta máquina: o grupo passa a ter
  membros em duas, com a dona aqui; teste.
- [ ] **Step 3: Commit**

### Task 9: Tool MCP `continue_on_machine` e `hangar-send --continuar-em`

Status: ready-for-agent

**Files:**
- Modify: `crates/hangar-server/src/mcp/catalog.json`, `mcp/tools.rs`, `shared_guard.rs`
- Modify: `crates/hangar-send/src/`, `help.txt`

- [ ] **Step 1: Tool** — `continue_on_machine{machine}` age sobre quem chama, pela rota `POST` da Task 7;
  resposta diz que a mudança roda no fim do turno e o `target`; recusa em sessão compartilhada e de
  convidado; teste.
- [ ] **Step 2: CLI** — `--continuar-em <máquina>` pela mesma rota; teste.
- [ ] **Step 3: Commit**

### Task 10: Telemetria

Status: ready-for-agent

**Files:**
- Modify: `crates/hangar-telemetry/src/events.rs`, `docs/telemetria.md`

- [ ] **Step 1: Eventos** — pedido, concluído, recusado (código), falhou (etapa, código), desfeito,
  incerto resolvido; modo da conversa e harness como valores fechados; teste da lista fechada.
- [ ] **Step 2: Commit**

### Task 11: Desktop nativo

Status: ready-for-agent

**Files:**
- Modify: `desktop-native/src/app/sidebar.rs` (`session_menu`, perto de "A mesma conversa")
- Create: `desktop-native/src/app/handoff/` (janela, prévia, quatro estados)
- Modify: linhas da sessão nas abas, seletor e busca; `desktop-native/src/tour/anchors.rs`, `steps.rs`
- Modify: `messages/pt.json`, `messages/en.json`

- [ ] **Step 1: Menu e janela** — lista de máquinas com estado (fora, versão antiga, tem repositório, vai
  clonar, carga), prévia da escolhida, recusas com o texto do código, "Continuar lá".
- [ ] **Step 2: Fase na linha** — campo `handoff` da lista em todas as listas do nativo; ao concluir, a
  seleção segue para `B::nome`; falha mostra a etapa e o que não voltou; incerto oferece "Voltar aqui".
- [ ] **Step 3: Dica do tour** — âncora `session-handoff` e dica em `steps.rs`.
- [ ] **Step 4: Ver na tela (verificação manual)** — print real ao lado do mock aprovado.
- [ ] **Step 5: Commit**

### Task 12: App Expo

Status: ready-for-agent

**Files:**
- Modify: `packages/core/src/` (tipos, cliente das rotas, texto da fase), `packages/core/src/tour.ts` (`MOBILE_TIPS`)
- Modify: `mobile/src/chat/MoreSheet.tsx` (rota `handoff`), `mobile/src/features/sessions/SessionRow.tsx` (`acoesMenu`)
- Create: `mobile/src/features/handoff/`
- Modify: `messages/pt.json`, `messages/en.json`

- [ ] **Step 1: Folha** — mesma lista de máquinas, prévia, quatro estados, lista de ajustes agrupados.
- [ ] **Step 2: Fase na linha** — lista, barra do tablet e seletor; conclusão leva ao chat em `B::nome`.
- [ ] **Step 3: Dica** — `mobile-tip:session-handoff` com `useTourAnchor`.
- [ ] **Step 4: Ver no iPhone (verificação manual)**
- [ ] **Step 5: Commit**

### Task 13: Novidade e decisão registrada

Status: ready-for-agent

**Files:**
- Create: `docs/novidades/AAAA-MM-DD-continuar-em-outra-maquina.md` (skill `hangar-novidade`, animação nativo e Expo)
- Modify: `docs/decisoes/plataforma.md` (entrada nova; "Fora do escopo" do balanceamento deixa de citar mover sessão aberta)
- Modify: `CLAUDE.md` (regra curta com link para a entrada)

- [ ] **Step 1: Novidade** — pela skill `hangar-novidade`.
- [ ] **Step 2: Decisão e regra** — entrada em `plataforma.md` com as fases, o pacote e as recusas; linha em
  `CLAUDE.md`.
- [ ] **Step 3: Commit**

### Task 14: Uso real entre as máquinas

Status: ready-for-human

- [ ] **Step 1: Linux → Linux, cada harness (verificação manual)** — sessão com commit local, stage,
  mudança e arquivo novo; conversa continua lá; `git status` igual; worktree saiu daqui.
- [ ] **Step 2: Linux → Windows e volta (verificação manual)**
- [ ] **Step 3: Falhas (verificação manual)** — derrubar B no meio de cada fase; servidor A reiniciado no
  meio; a sessão volta ou fica lá, nunca nas duas.
- [ ] **Step 4: Grupo e filha ligada (verificação manual)** — pai muda de máquina, filha devolve a
  resposta e o `interrupt` chega.
- [ ] **Step 5: Ida e volta (verificação manual)** — levar e trazer a mesma sessão duas vezes.
