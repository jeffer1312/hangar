# Continuar a sessão em outra máquina (#788)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** "Continuar em outra máquina" leva uma sessão aberta, com a conversa, a branch, os commits
locais, o stage, as mudanças e os arquivos novos, para outra máquina do dono, pelo canal dos peers,
sem publicar nada no remoto; a origem só fecha depois que o destino confirma.

**Architecture:** crate novo `hangar-machine-move` (registro, fases, manifesto, pacote do git, `tar`,
escolha inteira/resumo) sobre o `hangar-core`; `hangar-archive-resume` coleta e põe a conversa;
`hangar-server/src/machine_move/` coordena as duas fases, a trava única em A, as rotas de A e de B e a
recuperação na subida; a espera do turno e o campo `handoff` da linha são os da troca de agente,
estendidos com a máquina; os clientes nativo e Expo têm menu, janela com prévia e a fase na linha.

**Tech Stack:** Rust (`hangar-machine-move` novo, `hangar-archive-resume`, `hangar-conversation-transfer`,
`hangar-group-store`, `hangar-server`, `hangar-send`, `hangar-telemetry`), GPUI
(`desktop-native/`), Expo (`mobile/`), `packages/core`, `messages/*.json`.

**Spec:** `docs/superpowers/specs/2026-12-06-continuar-em-outra-maquina-design.md`. Decisões do dono
(06/12): **1A** conversa inteira onde dá, resumo no resto; **2A** a worktree do Hangar na origem sai
depois da confirmação, a branch fica; **3A** grupo, pai e filhas ligadas vão junto; **4A** a worktree sai
mesmo com ignorados dentro, listados na prévia.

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
- Rotas novas `owner_only`, fora da 8766, em `owned_routes.rs`, em `API_ROUTES` e com os códigos
  novos em `SERVER_CODES` (`hangar-telemetry/src/events/catalog.rs`) na mesma Task que as cria.
- Fase seguinte gravada no disco antes de cada chamada à outra máquina; toda rota de B repetível pelo id.
- "Handoff" já é a troca de agente: nada novo com esse nome, salvo a extensão do campo `handoff` da linha.
- Repositório público: nada de caminho da máquina, nome de pessoa ou de máquina nos commits e docs.

## Review Focus

1. Nunca as duas vivas: com registro entre `parked` e `closing_source`, nenhuma entrada revive a
   sessão em A (acordar, reabrir, restore, linha caída, troca no limite, agendada, recado, retorno de
   filha); a recuperação roda antes do restore; "desconhecido" em B nunca é desfeito (Task 7).
2. Nada some calado: toda falha diz a etapa e o que não voltou, em A e em B (Tasks 6 e 7).
3. O pacote nunca muda a origem: refs, índice, pasta e stash de A iguais antes e depois (Task 2).
4. O desfazer em B só apaga o que B criou: worktree nova, branch com troca condicionada (Task 2 e 6).
5. Transcript do Claude só sai de A depois de o processo antigo sair (regra de esperar os pids).
6. O pacote vai lido do disco em fluxo, com prazo pelo tamanho, rede local e endereço salvo antes do
   Connect, teto de 100 MiB (Tasks 6 e 7).
7. A worktree apagada em A é só a de `~/.hangar/worktrees`, pelo `remove_with_guard`; a pasta principal
   nunca (Task 7).
8. Depois de `opened` em B só se anda para frente: `abort` recusado, A fecha (Tasks 6 e 7).

## Lotes — o que corre em paralelo

- **Lote 0:** Task 1 (medição). Ela pode mudar a tabela por harness da spec antes do resto.
- **Lote 1 (paralelo):** Tasks 2, 3, 4, 5 e 8.
- **Lote 2:** Task 6 (B), depois Task 7 (A).
- **Lote 3 (paralelo):** Tasks 9, 10, 11 e 12. A Task 10 só confere a lista: os códigos e rotas entram
  nas Tasks 6 e 7.
- **Lote 4:** Task 13, depois Task 14 (uso real).

---

### Task 1: Medir a cópia e a retomada de cada harness entre duas máquinas

Status: ready-for-agent

Responde o "Não conferido" da spec antes de código. Duas máquinas Linux do dono e a VM Windows,
sessões descartáveis, nada do trabalho dele.

**Files:**
- Modify: `docs/decisoes/harnesses.md` (entrada nova "Conversa levada para outra máquina", com a medição)
- Modify: `docs/superpowers/specs/2026-12-06-continuar-em-outra-maquina-design.md` (tabela por harness, se mudar)

- [x] **Step 1: Claude, cwd diferente (verificação manual)** — conversa curta com palavra-chave e uma
  ferramenta; copiar `<sid>.jsonl` + `<sid>/` + `file-history/<sid>/` para outra conta da outra
  máquina, na pasta do cwd de lá; `claude --resume <sid>` com e sem terminal. Anotar: lembrou a
  palavra, o `/rewind` funciona, o prompt de sistema cita o cwd antigo.
- [x] **Step 2: Codex (verificação manual)** — rollout copiado para `sessions/AAAA/MM/DD/` de outra
  conta lá, sem tocar no sqlite; `thread/resume{threadId, cwd}` com cwd novo, thread paginada e não
  paginada; rollout comprimido, se houver.
- [x] **Step 3: Pi e omp (verificação manual)** — mesmo caminho absoluto: copiar e retomar; caminho
  diferente: anotar o que o CLI faz sob o tmux do Hangar (`--session-id`, `-r`, `--fork`).
- [ ] **Step 4: Kimi Code (verificação manual)** — mesmo caminho: pasta da sessão + linha do
  `session_index.jsonl` + confiança; testar também sem a linha do índice.
- [ ] **Step 5: Antigravity (verificação manual)** — mesma conta Google nas duas: copiar `brain/<uuid>/`,
  `conversations/`, linha do `history.jsonl`; `agy --conversation`. Sem prova, fica resumo.
- [ ] **Step 6: Git no Windows (verificação manual)** — importar o pacote da spec na VM: symlink, bit de
  execução, nome com maiúscula diferente, `autocrlf`.
- [x] **Step 7: Registrar** — entrada em `harnesses.md` com versão de cada CLI e o resultado; corrigir a
  tabela da spec onde a medição contrariar; commit.

### Task 2: Pacote do git no crate `hangar-machine-move`

Status: ready-for-agent

Tarefa de base e de risco (contrato entre as duas pontas).

**Files:**
- Create: `crates/hangar-machine-move/Cargo.toml`, `src/lib.rs`, `src/git.rs`, `tests/git.rs`
- Modify: `crates/Cargo.toml` (membro novo)

- [x] **Step 1: Recusas da origem** — teste: merge/rebase/cherry-pick/revert/bisect em andamento,
  qualquer submódulo, ponteiro LFS, sparse checkout, sem `origin`, sem commit → erro com código
  (`machine_move_git_in_progress`, `_submodule`, `_lfs`, `_sparse`, `_no_origin`, `_empty`).
- [x] **Step 2: Exportar** — `export(git_cwd, id) -> Package{bundle, manifest}` com os retratos I e W da
  spec e `--not --remotes=<remoto do origin>` (teste com um segundo remoto `upstream`); teste: refs, índice, pasta, stash e `git status -z` da origem iguais antes e depois.
- [x] **Step 3: Importar numa worktree nova** — `import(repo, bundle, manifest, dest)`: `verify`, busca
  da base no `origin` quando falta, ref privada, branch criada ou só avançada, `worktree add
  --no-checkout`, `checkout --no-overlay`, `read-tree`; teste com o caso da pesquisa (rename e
  deleção em stage, `MM`, bit de execução, binário, symlink, arquivo novo em pasta nova, nome fora de
  UTF-8): `git status --porcelain=v1 -z` igual dos dois lados.
- [x] **Step 4: Conferir e desfazer** — `verify(dest)` (HEAD, `write-tree` do índice, retrato da pasta);
  `undo(Imported)` remove a worktree, volta a branch com troca condicionada ou a apaga, apaga a ref;
  teste: branch divergente e branch aberta noutra pasta (mesmo no mesmo commit) recusam sem efeito;
  desfazer deixa o repositório como antes; `checkout` que falha desfaz e devolve o erro do git.
- [x] **Step 5: Bordas** — HEAD solto, origem worktree, destino atrasado (`fetch origin`) e raso sem a
  base (recusa), teto de 100 MiB com os maiores arquivos novos na recusa, ignorados não vão.
- [x] **Step 6: Commit**

### Task 3: Registro, fases, manifesto e `tar` no `hangar-machine-move`

Status: ready-for-agent

**Files:**
- Create: `crates/hangar-machine-move/src/record.rs`, `src/manifest.rs`, `src/archive.rs`, `src/mode.rs`

- [x] **Step 1: Fases** — `OutgoingPhase` (`checking`, `waiting_idle`, `parked`, `packed`, `sent`,
  `opening`, `closing_source`, `complete`, `restoring`, `rolled_back`, `failed`) e
  `IncomingPhase` (`offered`, `received`, `opening`, `opened`, `committed`, `undone`); transições
  válidas como função pura (`opened` não volta a `undone`); teste das inválidas.
- [x] **Step 2: Registro durável** — gravação atômica em `~/.hangar/machine-moves/<id>.json` e
  `…/incoming/<id>.json`; ilegível vira erro com código, nunca registro vazio; `recovery_action(phase)`
  da tabela da spec; `blocks_revival(phase)` (`parked` a `closing_source`); validade de 1 h de
  `offered`/`received`; teste.
- [x] **Step 3: Manifesto** — sessão (nome, provedor, superfície, modelo, esforço, permissão, motor),
  git (da Task 2), conversa (`native` com a lista de arquivos e hashes, ou `summary`), fila pendente,
  sistema e cwd da origem; versão do formato; teste de ida e volta.
- [x] **Step 4: `tar`** — montar e ler em fluxo com o crate `tar` do workspace (`default-features = false`),
  no cache em disco; só arquivo comum e pasta, caminho relativo sem `..`, symlink e hardlink recusados;
  sha256 do arquivo inteiro; teste de entrada maliciosa recusada.
- [x] **Step 5: Inteira ou resumo** — `mode(provider, cwd_here, planned_cwd_there)` com a tabela da
  spec (após a Task 1); o cwd de lá é o que a oferta de B devolve; teste por harness.
- [x] **Step 6: Commit**

### Task 4: Coletar, pôr e aposentar a conversa nativa (`hangar-archive-resume`)

Status: ready-for-agent

**Files:**
- Modify: `crates/hangar-archive-resume/src/lib.rs` (`plan()`, `move_with` passa a público no crate), `src/agent_paths.rs`
- Create: `crates/hangar-archive-resume/src/portable.rs`, `tests/portable.rs`

- [x] **Step 1: Coletar na origem** — por harness, a lista de arquivos da conversa (Claude: `.jsonl` e
  `<sid>/`, sem `file-history`; Codex: rollout; Pi/omp: jsonl e artefatos ao lado; Kimi: pasta
  da sessão e a linha do índice); teste com árvores falsas.
- [x] **Step 2: Pôr no destino** — com a conta já resolvida pela abertura: arquivos postos no lugar
  nativo do cwd de lá e o mover do Arquivo (`plan()`/`move_with`) leva à conta;
  Codex no `sessions/` da data do rollout, retomado com o cwd de lá explícito; Pi em qualquer pasta (mesmo
  caminho: `--session-id`; outro: `pi --fork <arquivo>`, id novo que o spec da sessão passa a guardar);
  omp/Kimi só com o mesmo cwd (Kimi acrescenta a linha do
  índice e a confiança); cópia velha do mesmo id substituída só quando é prefixo da nova, senão
  recusa; cada um devolve o desfazer; teste.
- [x] **Step 3: Aposentar na origem** — no fechamento, a conversa de A vai para a lixeira do Hangar e
  sai do Arquivo; teste da ida e volta (A → B → A) sem `erro_conversa_ja_na_conta`.
- [x] **Step 4: Commit**

### Task 5: Resumo com origem e destino Pi e omp

Status: ready-for-agent

**Files:**
- Modify: `crates/hangar-conversation-transfer/src/sources.rs` (Pi e omp como `SourceProvider`)
- Modify: `crates/hangar-server/src/runtime/claude_reopen/transfer/destinations.rs` (Pi e omp como destino do envelope `<hangar-handoff-context>`)
- Modify: `crates/hangar-limit-switch/src/config.rs` só se a troca entre agentes também passar a aceitá-los (perguntar antes)

- [x] **Step 1: Origem** — `normalize_source` lê o JSONL do Pi/omp (texto de usuário e assistente);
  teste com amostra real anonimizada.
- [x] **Step 2: Destino** — conversa nova com o envelope no primeiro turno pela fila, retirado do
  `/history` e das respostas automáticas como no Kimi; teste.
- [x] **Step 3: Nota de mudança de máquina** — o mesmo envelope leva `kind="machine_move"` com máquina e
  pastas de antes e de agora, usado também na conversa inteira com cwd diferente; teste da retirada.
- [x] **Step 4: Commit**

### Task 6: Lado do destino (B): rotas `/api/machine-moves/incoming*`

Status: ready-for-agent

Tarefa de risco (contrato entre máquinas, prazo, desfazer).

**Files:**
- Create: `crates/hangar-server/src/machine_move/mod.rs`, `incoming.rs`, `tests/it/machine_move_incoming.rs`
- Modify: `crates/hangar-server/src/routes.rs` (rotas, `owner_only`), `owned_routes.rs`
- Modify: `crates/hangar-telemetry/src/events/catalog.rs` (`SERVER_CODES`, `API_ROUTES`)
- Modify: `crates/hangar-server/src/session_open/` (nome ocupado também consulta os registros de entrada)

- [x] **Step 1: Oferta** — `POST /api/machine-moves/incoming`: confere nome livre, provedor e motor
  instalados, conta possível, repositório (presente ou a clonar), cwd planejado; com `dry_run` só
  responde; sem ele grava o registro `offered`, que é a reserva do nome (vale 1 h); teste, inclusive
  de abertura comum recusada pelo nome reservado.
- [x] **Step 2: Pacote** — `PUT …/{id}/package` lê corpo cru em fluxo para o disco com `http_body_limit`
  (100 MiB, `precheck` do `content-length`), confere sha256; mesmo sha repetido = 200; teste do teto,
  do hash errado e da repetição.
- [x] **Step 3: Abrir** — `POST …/{id}/open` responde 202 e roda em tarefa própria: grava `opening`,
  clone pelo passo do balanceamento quando falta, `fetch`, importa (Task 2), confere, resolve a
  abertura (conta), põe a conversa (Task 4) ou prepara o resumo (Task 5), reenfileira a fila, abre pelo
  lançador único com `resume_existing`, grava `opened` com o `target`; falha desfaz na ordem inversa e
  grava `etapa`, `codigo`, `nao_desfeito`; teste.
- [x] **Step 4: Estado, `commit` e `abort`** — `GET …/{id}`; `commit` apaga o desfazer; `abort` desfaz
  antes de `opened` e responde 409 depois; repetidos devolvem o estado; `opened` nunca se conclui
  sozinho; recuperação na subida (`opening` encerra o processo que houver e desfaz); teste.
- [x] **Step 5: Commit**

### Task 7: Lado da origem (A): prévia, pedido, duas fases e recuperação

Status: ready-for-agent

Tarefa de risco (concorrência com a fila, prazo, as duas vivas).

**Files:**
- Create: `crates/hangar-server/src/machine_move/outgoing.rs`, `preview.rs`, `guard.rs`, `tests/it/machine_move_outgoing.rs`
- Modify: `crates/hangar-server/src/groups/peers.rs` (envio de arquivo em fluxo, prazo pelo tamanho, rede local e salvo antes do Connect; o `send_secret` longo tem 30 s no total e não serve)
- Modify: `crates/hangar-server/src/session_write/handoff.rs` (a espera do turno e o cancelamento servem às duas mudanças)
- Modify: `crates/hangar-api/src/session.rs` (`Handoff` ganha `machine` e a fase), `crates/hangar-server/src/list/sig.rs`
- Modify: `crates/hangar-session-open-policy/src/model.rs` (`ChangeReason::MachineMove`)
- Modify: pontos de reviver a sessão (`runtime/gateway.rs` acordar, `reopen_session`, `session_open/restore.rs`, `session_open/fallen.rs`, `session_write/limit_switch.rs`) pela trava de `guard.rs`
- Modify: `crates/hangar-server/src/routes.rs`, `owned_routes.rs`, `crates/hangar-telemetry/src/events/catalog.rs`

- [x] **Step 1: Prévia** — `GET /api/sessions/{name}/move/preview?machine=`: recusas locais (`orq`,
  convidado, pergunta aberta, git do `git_cwd`), oferta `dry_run` em B (nome, repositório, cwd
  planejado, versão da dona do grupo), números do pacote, modo da conversa, caminho do envio, avisos
  (convite, tarefas agendadas, portas e shells que morrem, ignorados apagados com a worktree, com os que não se refazem em destaque,
  `child_status` fora de alcance); B sem a rota (404 sem código) vira `machine_move_peer_outdated`;
  teste.
- [x] **Step 2: Pedido e espera do turno** — `POST /api/sessions/{name}/move` 202 `{id}`, tarefa própria;
  `waiting_idle` pelo `hold_handoff` da troca de agente (texto que chega fica na fila e vai junto);
  `DELETE` só nessa fase; a linha mostra `handoff` com a máquina; teste.
- [x] **Step 3: Trava única** — `guard.rs` consulta o registro e recusa com 409
  `session_machine_move_busy` em todo ponto que revive a sessão (lista dos Files); a recuperação roda
  antes do restore na subida; o 409 entra nas listas de recusa dos clientes
  (`desktop-native/src/api/mod.rs`, `isInputRefusal` do core); teste por ponto de entrada.
- [x] **Step 4: Parar a origem** — `stop_claude`/`close_locked_as` com `ChangeReason::MachineMove` e erro
  explícito; espera os pids saírem antes de ler a conversa; desfazer reabre pelo spec; teste por harness
  e superfície.
- [x] **Step 5: Empacotar, enviar, abrir lá** — fase gravada antes de cada chamada; `packed` → `sent` →
  `opening` com consulta a B até `opened`/`undone`; falha antes de `opened` manda `abort` a B e reabre
  aqui; B mudo deixa parada aqui; "Voltar aqui" (`POST /api/machine-moves/{id}/back`) só com o `abort`
  de B ou `force`; teste com B falso que cai em cada etapa e com A reiniciado em cada fase.
- [x] **Step 6: Fechar a origem** — fecha a sessão (spec, sidecars, fila, convite), repassa a B as linhas
  que chegaram depois do pacote, aposenta a conversa (Task 4), pede o `Move` do grupo (Task 8), apaga a
  worktree pelo `remove_with_guard` só em `~/.hangar/worktrees` (mesmo com ignorados dentro, decisão 4A),
  manda `commit` a B; o que não fechou vai na resposta e no diário; teste.
- [x] **Step 7: Recuperação na subida** — tabela da spec por fase; teste de cada uma.
- [x] **Step 8: Commit**

### Task 8: Grupo e filhas mudam de máquina (`Move`)

Status: ready-for-agent

**Files:**
- Modify: `crates/hangar-server/src/groups/outbox.rs` (`OutboxItem::Move{from, to}`; o enum tem `deny_unknown_fields`)
- Modify: `crates/hangar-server/src/groups/fed_exit.rs` (aplicar na dona como o `owner_rename`)

- [x] **Step 1: Item e aplicação** — a dona troca o membro `A::nome` por `B::nome`, reescreve `links`,
  `linked_by` e `linked_children`; a versão da dona é conferida no `checking` (Task 7), antes de B abrir;
  teste.
- [x] **Step 2: Grupo local vira entre máquinas** — sessão num grupo só desta máquina entra lá pela
  entrada federada que já existe, com a dona aqui; teste.
- [x] **Step 3: Commit**

### Task 9: Tool MCP `continue_on_machine` e `hangar-send --continuar-em`

Status: ready-for-agent

**Files:**
- Modify: `crates/hangar-server/src/mcp/catalog.json`, `mcp/tools.rs`, `shared_guard.rs`
- Modify: `crates/hangar-send/src/`, `help.txt`

- [x] **Step 1: Tool** — `continue_on_machine{machine}` age sobre quem chama, pela rota `POST …/move` da Task 7;
  resposta diz que a mudança roda no fim do turno e o `target`; recusa em sessão compartilhada e de
  convidado; teste.
- [x] **Step 2: CLI** — `--continuar-em <máquina>` pela mesma rota; teste.
- [x] **Step 3: Commit**

### Task 10: Telemetria

Status: ready-for-agent

**Files:**
- Modify: `crates/hangar-telemetry/src/events.rs`, `docs/telemetria.md`

- [x] **Step 1: Eventos** — pedido, concluído, recusado (código), falhou (etapa, código), desfeito,
  voltou aqui; modo da conversa e harness como valores fechados; confere que códigos e rotas das Tasks
  6 e 7 estão nas listas; teste da lista fechada.
- [x] **Step 2: Commit**

### Task 11: Desktop nativo

Status: ready-for-agent

**Files:**
- Modify: `desktop-native/src/app/sidebar.rs` (`session_menu`, perto de "A mesma conversa")
- Create: `desktop-native/src/app/machine_move/` (janela, prévia, quatro estados)
- Modify: linhas da sessão nas abas, seletor e busca; `desktop-native/src/tour/anchors.rs`, `steps.rs`
- Modify: `messages/pt.json`, `messages/en.json`

- [x] **Step 1: Menu e janela** — lista de máquinas com estado (fora, versão antiga, tem repositório, vai
  clonar, carga), prévia da escolhida, recusas com o texto do código, "Continuar lá".
- [x] **Step 2: Fase na linha** — o `handoff` da linha com `machine` mostra a fase da mudança em todas as
  listas do nativo; ao concluir, a seleção segue para `B::nome`; falha mostra a etapa e o que não
  voltou; B mudo oferece "Voltar aqui" com o aviso de duas cópias.
- [x] **Step 3: Dica do tour** — âncora `session-machine-move` e dica em `steps.rs`.
- [x] **Step 4: Ver na tela (verificação manual)** — print real ao lado do mock aprovado.
- [x] **Step 5: Commit**

### Task 12: App Expo

Status: ready-for-agent

**Files:**
- Modify: `packages/core/src/` (tipos, cliente das rotas, `handoff.ts` com o texto da fase por máquina, `isInputRefusal`), `packages/core/src/tour.ts` (`MOBILE_TIPS`)
- Modify: `mobile/src/chat/MoreSheet.tsx` (rota `machineMove`), `mobile/src/features/sessions/SessionRow.tsx` (`acoesMenu`)
- Create: `mobile/src/features/machineMove/`
- Modify: `messages/pt.json`, `messages/en.json`

- [x] **Step 1: Folha** — mesma lista de máquinas, prévia, quatro estados, lista de ajustes agrupados.
- [x] **Step 2: Fase na linha** — lista, barra do tablet e seletor; conclusão leva ao chat em `B::nome`.
- [x] **Step 3: Dica** — `mobile-tip:session-machine-move` com `useTourAnchor`.
- [ ] **Step 4: Ver no iPhone (verificação manual)**
- [x] **Step 5: Commit**

### Task 13: Novidade e decisão registrada

Status: ready-for-agent

**Files:**
- Create: `docs/novidades/AAAA-MM-DD-continuar-em-outra-maquina.md` (skill `hangar-novidade`, animação nativo e Expo)
- Modify: `docs/decisoes/plataforma.md` (entrada nova; "Fora do escopo" do balanceamento deixa de citar mover sessão aberta)
- Modify: `CLAUDE.md` (regra curta com link para a entrada)

- [x] **Step 1: Novidade** — pela skill `hangar-novidade`.
- [x] **Step 2: Decisão e regra** — entrada em `plataforma.md` com as fases, o pacote e as recusas; linha em
  `CLAUDE.md`.
- [x] **Step 3: Commit**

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
- [ ] **Step 6: Pacote grande pela rede de fora (verificação manual)** — pacote perto do teto pelo
  endereço salvo e pelo Connect; anotar os limites do `frpc` e da VPS.
