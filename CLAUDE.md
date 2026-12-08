# Hangar

Drive live Claude Code, Codex, Pi, omp, Kimi, and Antigravity sessions from your phone over LAN/VPN. Terminal
sessions run in `tmux`; Claude and Codex can instead run as Hangar-managed headless processes.
Single-user, LAN/VPN-only by design. Server: Rust `hangar-server` (`crates/`); `backend/` keeps only test
fixtures (`backend/tests/fixtures/`) and `peers.json.example`; no Python runs in the server. Frontend: Svelte 5 PWA (`frontend/`).

- **Architecture + full API table + run guide:** [`README.md`](README.md).
- **End-user / setup guide** (pairing, Tailscale, install as PWA, every feature): [`docs/USAGE.md`](docs/USAGE.md).
- Other docs in `docs/`: design brief, onboarding/network, polish backlog, tmux setup, future features.

## Architecture at a glance

The app never scrapes the terminal for chat content — it reads structured transcripts/events.
Only terminal sessions use the tmux pane for live **state** and input. Server pieces:

- Lista, transcript, estado, entrada e fila das sessões Claude/Codex são do Rust. O servidor
  coordena a execução em `runtime/`, `list/` e `state/`. A persistência e os recibos da fila
  moram em `crates/hangar-runtime-queue/`. O motor que interpreta eventos e comandos do Claude
  sem terminal fica em `crates/hangar-claude-engine/`.
- Codex (`runtime/codex*.rs`) — um app-server WebSocket de loopback por sessão Codex; o servidor
  consome eventos JSON-RPC enquanto a TUI `codex --remote` da mesma thread roda no tmux.
  O app-server é do PANE, não do servidor. Sem terminal, ele roda em stdio
  como filho do mesmo cano do Claude sem terminal, e o servidor abre a thread e responde as
  aprovações por cartão. Decisões e armadilhas:
  [`docs/decisoes/harnesses.md`](docs/decisoes/harnesses.md).
- Voz ao vivo — roda no `hangar-server` (rotas em `crates/hangar-server/src/voice/`, motor em
  `crates/hangar-voice/`), **disponível em todo
  servidor com Codex instalado e ao menos uma conta Codex**, sem interruptor; o microfone só abre
  quando a pessoa liga a chamada. Uma chamada por
  servidor, só do dono (`/api/voice`); o áudio fica no
  aparelho. Clientes: nativo (`desktop-native/src/voice/`) e PWA no celular
  (`lib/liveVoice.ts`). Contrato: "Regras vigentes" de
  [`docs/decisoes/harnesses.md`](docs/decisoes/harnesses.md).
- `crates/hangar-server/src/runtime/other_terminal/` — atores Pi, omp e Kimi: identidade da vida,
  estado, prévia, perguntas, fila, entrada, fechamento e troca de nome. Os leitores estruturados
  ficam em `hangar-transcript`; hooks e guarda do Kimi/Pi são comandos Rust em `provider_hooks/`.
- O SSE do chat (`/events`) é do hub do Rust (`crates/hangar-server/src/side.rs`, uma fonte por
  chave, não uma por conexão). O diário de uso (`/api/diag`, `/api/diag/arquivo`) é do Rust
  (`crates/hangar-usage-diary`).
- Partida: o systemd, a tarefa do Windows ou o launchd chamam o `hangar-launcher launch backend`, que
  abre o `hangar-server` da versão em uso (`boot: direct` no manifesto); a configuração vem do `.env`
  (`crates/hangar-boot`). Versão sem esse campo (volta da atualização) ainda sobe pelo Python dela.
- `crates/hangar-server/src/commands/` — catálogo de comandos do Claude, sonda compartilhada e
  filtro em processo; o Python não atende essas rotas.
- `site/` — landing page de `hangar.dev.br` (HTML estático em PT/EN gerado por `site/build.py`,
  publicado no Cloudflare Pages); vídeos do app gravados por `site/tools/record/`. Ver `site/README.md`.

Frontend (`frontend/src/`): `screens/` (Chat, Board, …), `components/` (MessageList, NavBar, Composer,
bubbles, sheets, Spinner/Lottie, …), `lib/` (`api.ts` SSE client, `activity.ts`, `markdown.ts`,
`format.ts`, `types.ts`), `app.css` (design tokens + shared keyframes).

**Three sibling desktop views**, toggled by the grid button in the sidebar header/rail:
- **list + chat** — `Sidebar` + `Chat` (the original).
- **board** (`#/board`) — `screens/Board.svelte`: a kanban of sessions in 3 columns by state
  (`awaiting_input` / `working` / `idle`), each card a live mini-chat (`components/BoardCard.svelte`):
  tail of the conversation, an inline input, and option buttons for a pending picker. Clicking a card
  opens the **real `Chat`** as an overlay via the route `#/board/<serverId>/<name>` (so deep-link, browser
  back and reload all work). Entering the board auto-collapses the sidebar to its rail.
  - **The board must never open an SSE per card** — browsers cap ~6 per host. Live state comes from the
    aggregated `openSessionsStream` (one per *server*); the card's conversation comes from
    `GET /history?limit=N` on mount only. There is no `dead` column: `classify()` never returns `dead`
    for a live terminal row (only the per-session SSE does). The list does carry `dead` rows for a headless
    process that died (`headless_processo_caiu`) and for a terminal session the systemd killed
    (`terminal_out_of_memory`/`terminal_died`, `session_open/fallen.rs`: Reabrir and Dispensar); the board,
    home and canvas leave those out.
- **canvas** (`#/canvas`) — `screens/Canvas.svelte`: the free-form sibling of the board. Same
  `BoardCard` (now with a `fill` prop), but each card is a floating tile you drag by its handle and
  resize with the native CSS resize corner (a `ResizeObserver` captures the size). No columns and no
  auto-grouping by state — the trade-off the user chose for full position/size freedom. Same
  invariants as the board: **never an SSE per card** (state comes from the shared `sessionsStore`),
  and clicking a card opens the real `Chat` as an overlay via `#/canvas/<serverId>/<name>` (peek
  covers the canvas, Esc restores). Layout is persisted in `localStorage` under `cp_canvas_layout`,
  keyed `serverId::name`; first-seen cards get an initial slot in per-server columns via
  `lib/canvasLayout.ts` (`placeNew`). Mobile falls back to `SessionList` (canvas is desktop-only).

## Dev commands

Requirements: `tmux`, `claude` (Claude Code), a current `codex` CLI with `--remote`,
`python3` (standard library only, for `scripts/`), Node 20+. Optional, one per provider you use:
`pi`, `omp` (oh-my-pi), `kimi`.
Frontend uses **npm** (has `package-lock.json`).

**Instalação web seletiva:** `npm ci --workspace=@hangar/core --workspace=frontend`, inclusive no
CI e nos instaladores. `mobile/` continua nos workspaces da raiz para o EAS incluir o core.
Para trabalhar no app, use `npm install` em `mobile/`, que tem lockfile próprio; preserve os
caminhos de workspace no Metro e `react-dom` dos testes na versão de `react`.
Ao alterar instalação ou empacotamento, consulte a [evidência em instalacao.md](docs/decisoes/instalacao.md#instalação-seletiva-dos-workspaces).

```bash
# Server — binds http://127.0.0.1:8765 (set CP_LAN_BIND_IP to a LAN IP for phone access)
CP_AUTH_TOKEN=$(openssl rand -hex 24) CP_LAN_BIND_IP=127.0.0.1 ./scripts/hangar-server-command
node --test scripts/test-omp-extensions.mjs # provas das extensões OMP em Node (sem Python)

# Frontend (run from repo root with --prefix, or cd frontend first)
npm --prefix frontend run dev              # Vite dev server
npm --prefix frontend run build            # production build — does NOT typecheck
npm --prefix frontend run check            # svelte-check + tsc — THIS is the type gate

scripts/cargo-pinned build -p hangar-server   # um build por vez na máquina, jobs pela memória livre com o hangar_server em fila, cache entre worktrees; fixa o binário em crates/target da worktree
scripts/verificar-local                    # opcional: só o ligado aos arquivos mudados (quem trava o PR é o CI)
scripts/verificar-local --completo         # o que o CI rodaria para o commit (Linux + VM Windows)
scripts/verificar-local --passos rust      # repete só um passo (o que já passou nesta árvore fica gravado)
scripts/check-pr-locally --body-file <f>   # antes do gh pr create: as travas de diff do portão e a descrição (--pr N lê pelo gh)
./scripts/test-wrappers.sh                 # claude-engine (bash/zsh/fish) against a fake `claude`, no tmux
./scripts/test-statusline.sh               # statusline.js contract (engine sessions suppress cost), needs node
node scripts/test-pi-hangar-state.mjs          # hangar-state.ts: fork de subagente do Pi não rouba o pane
```

**A verificação da tarefa é o uso real**: abrir a tela, clicar, rodar o fluxo. **Teste
automatizado avulso (vitest, cargo test, check) só roda quando o usuário pedir** — ele pede no fim, antes do
push; nem entre edições, nem ao terminar a tarefa. Pedido o focado: num comando só, os testes dos
arquivos tocados (`cd frontend && npx vitest run src/x.test.ts src/y.test.ts`,
`scripts/cargo-pinned test -p hangar-server --test it -- <filtro>`); falhou → repita só o que falhou.
Pedido o completo: `npm run check` na raiz e `vitest` inteiro. **Quem trava o PR é o CI, não a
máquina**: o check `merge-gate` (`.github/workflows/gate.yml`) barra regra descumprida
(`scripts/check-*` e os testes de `scripts/rule-tests.py`), PR sem `## Revisão local` na descrição e o
que não compila ou quebra teste do que o PR mudou: crates mudados e os que dependem deles (`scripts/gate-areas.py`), o desktop inteiro e os
testes do Expo ligados aos arquivos mudados. A integração do `hangar-server` compila em três binários paralelos para
quatro fatias (`scripts/rust-pr-tests.py`). O workflow `CI` também seleciona os jobs pelo
diff do PR (`omp`, `frontend-check`, `frontend`, `dist`, `statusline`). As suítes inteiras e a publicação continuam no push da `main` e da `beta`. Push não
exige nada local; no Claude Code, o hook do `gh pr create` roda o `scripts/check-pr-locally`. Regra que a máquina confere ganha trava no portão; a que pede
julgamento é checagem do CodeRabbit (`.coderabbit.yaml`), que só avisa. A marca
`HANGAR_<REGRA>_AUTORIZADO: <motivo>` só entra num commit com a autorização dita pelo dono; decisão em
[instalacao.md](docs/decisoes/instalacao.md#portão-do-pr-compila-e-testa-o-que-mudou-24112026).
`scripts/verificar-local` é opcional, para conferir antes do push: ele roda, numa árvore fixa da
máquina e em fila única, só o ligado aos arquivos que o commit muda (`--completo`: o que o CI rodaria),
no Linux e, com arquivo de Windows no diff, na VM (`git config hangar.verificarWindows <host>`, teto de
10 min), e grava pela árvore cada passo que passou; commit cujo ancestral já passou roda só o que mudou
desde ele. De Rust o padrão confere se o workspace compila (`cargo check`) e testa os crates mudados e
os que dependem deles, menos o `hangar-server`. No Linux os
passos rodam em faixas paralelas: `git config hangar.verificarProcessos <n>`
(padrão 4; `1` = tudo em fila). O Node é o do `.node-version`, o mesmo do CI: com o `fnm` instalado, o
script e o `ci-gates.sh` trocam sozinhos; sem ele, o aviso diz que front e mobile podem falhar por isso. `npm run build` só para servir o `dist` local. Ao reportar, diga o que foi conferido no uso real e que os testes automatizados não rodaram.

Claude sessions with a terminal must run as `claude --session-id <uuid>` **inside tmux** —
`scripts/install-claude-wrapper.sh` sets this up. Headless Claude/Codex sessions are created by the
app or `hangar-send --new ... --headless` and are discovered from their durable sidecars.
The same installer also wraps interactive `codex`: it calls the local backend through `scripts/hangar-codex`,
creates a managed Codex app-server/TUI pair, and attaches the caller to that tmux session. Codex
subcommands/advanced flags remain raw; `command codex` is the explicit bypass.

## Sessões-irmãs (hangar-send) + pareamento

Sessões usam `scripts/hangar-send` para recados, pareamento e criação; consulte `--help` antes
dessas operações. Recados e pareamento alcançam outros servidores por `servidor::sessao`; o
pareamento forma um grupo entre as máquinas, e `--group` chega a todas. A sessão nasce no
modelo/esforço/permissão pedidos, validados no Rust (`session_open/`). Pareamento = grupo gravado
pelo Rust (`crates/hangar-server/src/groups/`, sidecars em `<config>/.hangar-pair/`) + prompt de
protocolo injetado em quem estava sem grupo; a UI mostra chip 🤝 (Composer), badges nas listas,
PairSheet (conversa do par + contrato compartilhado `grupo-<gid>.md` + split view desktop). O
contrato fica na máquina dona; de outra máquina, `hangar-send --contrato` ou a tool MCP `contract`.

**Par noutro modelo:** `--engine <motor>` faz a sessão nova nascer num motor de
`~/.claude/engines.json` (ver "Model engines" nas convenções). Vale pra parear uma sessão Claude com
uma Kimi/GPT no mesmo trabalho: o par continua no MESMO `~/.claude` — skills, hooks, contrato
compartilhado, PairSheet, tudo igual —, só o motor difere, e o consumo vai pra conta do provedor.
O flag só repassa `engine` pro `POST /api/sessions`, então motor inexistente volta `400 motor
invalido` e a sessão **não** nasce (nunca uma sessão que parece estar no motor e não está). O texto
do protocolo que as sessões leem vive em `crates/hangar-registration/src/claude_md_block.md`, que o servidor regrava ao subir — editar o
`~/.claude/CLAUDE.md` direto é perdido no próximo sync.

Skills do repo em `skills/` (symlinkadas em `~/.claude/skills/` pelo installer):
[`orquestrar`](skills/orquestrar/SKILL.md) conduz um trabalho em um ou vários repositórios,
quando o usuário pedir o fluxo ou o kick-off mandar invocá-lo com `Role:`. A rota é decidida na
fase 1 e só escala: `audit` (quem planejou escreve, uma revisão fresca do diff inteiro fecha) ou
`full` (após o planejamento aprovado, executor e revisor independente trabalham com portão entre
Tasks e revisão final da branch). A linha do executor na tabela do time pode ser escolhida pelo
`Risk:` da Task (`vez` = `low`/`high`) em vez de rodízio. Push depende de autorização do usuário. Um escritor por árvore; Tasks independentes rodam em paralelo por padrão, uma por
worktree. **Só planejador e árbitro invocam a skill**: executor, revisor, revisão final e
retrospectiva recebem no kick-off o caminho da página do papel
(`~/.claude/skills/orquestrar/references/<papel>.md`) e leem só ela e as irmãs que ela nomeia
no passo. Cada página é escrita como
regra imperativa, sem motivo nem caso, com teto de tamanho conferido por
`scripts/checar-orquestrar.sh`. Contrato visual, exceções de paralelismo e demais etapas ficam
na skill.

Skills de terceiros para quem trabalha no código moram em `.agents/skills/` (Codex e outros
agentes), com atalho em `.claude/skills/` (Claude Code), e o installer não as leva às máquinas.
Entram e se atualizam por `npx skills add <origem>@<skill>` sem `-g`, que fixa origem e hash no
`skills-lock.json`; o atalho de skill nova só entra no git com uma linha `!.claude/skills/<nome>`
no `.gitignore` (lá fica só o que foi escolhido para o repo). No Windows os atalhos só viram pasta
com `core.symlinks` ligado. Rust:
`rust-crate-architecture` decide crates, camadas e ciclos, com os crates em `crates/`;
`rust-code-style`, visibilidade e módulos; `rust-workspace` é leitura de apoio e, quando
diverge, vale a `rust-crate-architecture`.

**Instalar/atualizar numa máquina** (após `git pull`):

```bash
./scripts/install-hangar-send.sh          # symlink ~/.local/bin/hangar-send + skills/* + bloco "Sessões-irmãs" no ~/.claude/CLAUDE.md (idempotente)
./scripts/install-claude-wrapper.sh   # symlink ~/.local/bin/hangar-engine + wrapper claude-engine — sem isto,
                                       # motor configurado pelo celular abre um pane que morre na hora
                                       # (tmux new-session ainda retorna 0, o app reporta sucesso calado)
systemctl --user restart hangar-backend.service   # API de pareamento/preview
npm --prefix frontend run build                          # só se o front for servido estático (vite dev pega via HMR)
```

Sessões Claude já abertas não releem o CLAUDE.md global — só as novas conhecem o hangar-send.
Escopo: recados, pareamento, `--group` e `--list` alcançam OUTROS servidores via
endereço `servidor::sessao`: `backend/peers.json` (id → base_url+token, gitignored;
ver `peers.json.example`) + `CP_SERVER_ID` no `backend/.env`. Peer com `"enabled": false` sai da
VARREDURA (painel e `--list`) mas segue endereçável por `servidor::sessao` — é pra máquina que
você sabe que está desligada, senão cada poll paga o timeout de 4s esperando ela. O `--list` também lembra a
máquina que não respondeu (`~/.hangar/peer-reach.json`) e a pula pela espera crescente dos apps; `--list-all`
tenta todas (id desta máquina, endereço de
resposta do `[de: id::sessao]`). Recados usam o script; o pareamento remoto passa pelo backend
local e pela máquina dona do grupo (`/api/groups/{gid}/*`); `/pair-remote` só atende máquina
ainda na versão antiga.

## SSE event model

The frontend `EventSource` (`screens/Chat.svelte`) listens for:

- `message` — transcript events: `user_msg` / `assistant_msg` / `tool_use` / `tool_result`.
- `state` — live state + status line (model / context / cost / rate badges).
- `preview` — live in-flight assistant text (full-replace; dropped when the real block commits).
- `ask_question` — opens the native AskUserQuestion sheet.
- `ping` — liveness heartbeat; resets a 25s watchdog that reconnects on half-open connections.
- `reset` — transcript swapped (e.g. `/clear`) → wipe and reload history. Troca de provider
  também refaz parser, monitor e prévia via `__reprovider__`, sem esperar os polls de troca de
  arquivo. O drain resolve o adapter na hora. Ao mexer nesse fluxo, leia a
  [evidência de troca de provider](docs/decisoes/harnesses.md#troca-de-provider-durante-o-sse).

## Regras

Cada marcador abaixo é **a regra**. A medição que a sustenta — data, versão de CLI, o bug que
ela evitou, o número que a provou — está em `docs/decisoes/<arquivo>.md`, na entrada de mesmo
título. **Antes de contrariar uma regra, leia a entrada dela**: quase todas as que estão aqui
custaram um bug caro, e o arquivo de decisões diz qual.

Decisão nova entra assim: a regra aqui, a medição em `docs/decisoes/<assunto>.md`. Em Harnesses,
Windows e Instalação a regra entra na seção "Regras vigentes" do próprio doc, e aqui fica só o
gatilho de leitura: essas áreas são tocadas em poucas sessões e pesavam em todas. Mecanismo que
deixou de existir vai para [`docs/decisoes/superado.md`](docs/decisoes/superado.md) — fica
registrado, fora do caminho de leitura, para não competir com o que vale hoje.

### Frontend — telas, CSS, i18n → [`docs/decisoes/frontend.md`](docs/decisoes/frontend.md)

- **Duas interfaces, não uma: front web (`frontend/`, Svelte) e app nativo (`mobile/`, Expo).**
  Lógica (API, formatação, parser, tipos) entra em `packages/core` e serve as duas. Tela é por
  interface, escrita duas vezes. O check completo, quando pedido, é `npm run check` **na raiz**,
  que cobre as três.
- **Melhoria visual ou recurso que o usuário vê entra no desktop nativo (`desktop-native/`) e no
  app Expo (`mobile/`), quando faz sentido nos dois.** O nativo costuma estar à frente e é a
  referência de comportamento. Quem implementa num cliente leva ao outro no mesmo trabalho ou deixa
  a pendência dita no relato.
- **A web (`frontend/`, PWA incluído) não recebe recurso novo: fica com o que já tem.** Desktop
  evolui no Rust (`desktop-native/`) e celular no app `mobile/`. No Svelte entra só conserto do que
  já existe e o necessário para ele continuar funcionando com o servidor. O Electron e o desktop
  web estão em descontinuação: preserve o que existe; remoção exige pedido explícito. A paridade
  entre a web e os outros clientes deixou de ser requisito.
  O nativo não importa `packages/core`; compartilha a API do backend e `messages/*.json`.
  Decisão e alcance em [frontend.md](docs/decisoes/frontend.md#a-web-fica-com-o-que-já-tem-30102026).
  O nativo é o único app de desktop do instalador: ele o baixa da release `native-latest` no
  pacote da máquina (`scripts/install-native.sh`/`.ps1`); sem o nativo, a reserva é o navegador.
  O instalador não instala mais o Electron. No Windows e no Linux o nativo atende o
  `hangar-preview` e a tela remota do navegador no celular (um navegador por sessão, até 8 abas,
  repasse em `/cdp`): no Windows por CDP dentro do WebView2; no Linux por um Chromium sem janela
  com CDP por pipe, pintado no painel pelo screencast. Os passos `2026-10-02-electron-removido-*`
  tiram o Electron de quem ainda o tem. No macOS, quem já o tinha fica com ele.
- **Mudança numa lista ou barra de sessões é conferida em todas as outras.** Nativo: barra
  lateral (cheia e trilho), abas em cima ou embaixo, que não têm barra lateral, com a bandeja
  "Máquinas e convidados", seletor de sessões e busca. Expo: lista, barra do tablet e seletor. A
  `SessionList` do PWA entra só para conserto, pela regra acima. Cada uma recebe a mudança ou
  fica fora com o motivo dito no plano.
  [Motivo](docs/decisoes/frontend.md#mudança-numa-lista-de-sessões-vale-para-todas-31102026).
- **Melhorias da lista de sessões nascem desligadas, e cada vista tem as suas.** As nove opções
  (`group_colors` … `current_tool`) moram em `row_layout::ViewLayout.options` no nativo (barra lateral
  todas, abas quatro; o modo Conversas segue a barra lateral) e em `stores/rowOptions.ts` no Expo; opção
  nova entra desligada, com chave própria e na telemetria.
  [Decisão](docs/decisoes/frontend.md#melhorias-da-lista-de-sessões-nascem-desligadas-30112026).
- **A web existente tem duas vistas (820px):** `Sidebar` (desktop legado) e `SessionList`
  (mobile). Nenhuma das duas ganha recurso novo.
  Preserve as duas ao tocar código compartilhado. Lógica da lista vai
  no `lib/sessionListModel.svelte.ts`, e a agregação SSE no `lib/sessionsStore.svelte.ts` — uma
  por servidor, nunca uma por card.
- **Todo texto de interface vem de `m.<chave>()`** (Paraglide). `pt.json` e `en.json` no mesmo
  commit. Dado do servidor não vira chave. A trava `i18nGuard.test.ts` só desce. Rótulo de
  stub/fixture de teste que vive em árvore varrida pela trava é identificador (`abrir-term`),
  nunca frase. O Paraglide compila com `locale-modules` em todo lugar (scripts e `vite.config.ts`):
  um módulo por mensagem deixava os testes 3 a 4 vezes mais lentos.
  [Medição](docs/decisoes/frontend.md#paraglide-compila-um-módulo-por-idioma-11102026).
- **Markdown NUNCA aparece cru.** Todo `.md` exibido passa por `renderMarkdown`. Um `<pre>` com
  `**` e `##` à mostra é bug, não estilo.
- **Tela ou lista nova trata os quatro estados: carregando, vazio, erro e sucesso.**
- **O padrão de criação marcado no desktop é do servidor.** Modelo, esforço e permissão são
  publicados em `/api/session-defaults`, por provedor, motor e conta do motor; o APK lê o mesmo
  registro. Importar o arquivo local antigo nunca sobrepõe um padrão publicado ou removido.
  Falha de leitura bloqueia a criação e mostra o erro. Evidência em
  [frontend.md](docs/decisoes/frontend.md#padrões-de-criação-compartilhados-com-o-apk-19102026).
- **Config e opção moram em MODAL, não em painel docado.** Só o `DesktopSessionContext` fica
  docado. Tela de config usa **container query**, nunca media query — quem aperta a linha é a
  largura do painel.
- **Configurações do nativo: o conteúdo é um painel irmão da navegação, em três faixas.** A página
  devolve `SettingsPage` (cabeçalho fixo `PageHeader`, corpo que rola, rodapé fixo do Salvar) e o
  `render_settings` (`desktop-native/src/app/settings.rs`) monta o painel; página não põe título no
  corpo nem define largura. Coluna encostada à esquerda: 960 px (`page_column`), 1240 px nas grades
  (`wide_column`), `READING_WIDTH` no artigo do Manual. Cartão é `settings_box`, aviso é
  `settings_alert_banner`, linha em seção com `section_head` não repete o ícone (`row_plain`).
  [Decisão](docs/decisoes/frontend.md#configurações-do-nativo-painel-de-vidro-unificado-29112026).
- **Tema do nativo é dado: o arquivo do tema (`hangar-themes`) é a fonte de cores, fontes, raios e ajustes.**
  `theme.rs` lê a paleta do tema ativo (`appearance.theme_id`; sem ele, Clássico ou Neutro, que viraram temas
  embutidos com as cores de antes). Tema do usuário mora em `<config do nativo>/themes/<id>/`; o agente instala pela
  tool `theme` do MCP (rotas `/api/themes*`, só do dono), e o app aplica pelo `apply-request.json` que o laço da
  Aparência relê. Validação recusa texto abaixo de 4,5:1. Cor nova de interface entra como token do tema, não como
  constante. [Decisão](docs/decisoes/plataforma.md#temas-do-nativo-como-dado-05122026).
- **Configurações do Expo usam listas de ajustes agrupados.** Cada linha mostra o nome e o
  valor atual; o toque edita ou abre os detalhes. Agrupe opções relacionadas, com rótulos únicos
  e explicações curtas quando ajudarem a decidir. Ações frequentes ficam à vista; diagnóstico
  e manutenção entram em telas próprias. Preserve as funções ao reorganizar, sem cartões por
  informação, cabeçalhos duplicados ou botões repetidos em cada item. Ao melhorar outras
  configurações, siga a [direção aprovada em Servidores](docs/decisoes/frontend.md#configurações-do-expo-listas-de-ajustes-agrupados-23102026).
- **Transparência é padrão, não enfeite.** Superfície dentro de painel de vidro é `transparent`;
  precisando de material próprio, `--surface-raised` / `--surface-inset`. `--bg-elevated` cru só
  para realce de estado. Verificação: ligue um papel de parede e procure retângulo opaco.
- **Bloco com overflow próprio é `position: relative`.** Um `.sr-only` absoluto dentro dele vaza
  para a área rolável da conversa e trava o chat no fim.
- **Animação de `transform` NUNCA em `<svg>`/`<g>`/`<path>` — só em elemento HTML.** O Chromium
  não compõe isso e cada quadro repinta a página inteira. Compor é aninhar spans.
- **iOS: nada de `backdrop-filter`/`transform`/`translateZ` no vidro da NavBar/Composer.**
  Promovem camada que renderiza preto durante o scroll.
- **A lista de mensagens é janelada** (`WINDOW=120`). Não renderize o transcript inteiro.
- **O app renderiza `AskUserQuestion` nativamente**; use à vontade. Texto numerado é só fallback.
- **Mods no nativo começam minimizados e têm altura estável entre abas; Minimizar é local.**
  Perguntas ocupam o mesmo espaço do mod e só devolvem o painel quando a interação termina. Minimização manual, aba e
  rolagem pertencem à sessão. Evidência em [frontend.md](docs/decisoes/frontend.md#mods-altura-estável-e-pergunta-no-mesmo-espaço-16102026).
- **Tour, dicas e "Mostrar no app" do nativo são balões presos a peças reais, pelo módulo `tour/`.**
  A peça se registra com `popup::anchor` e um id de `tour/anchors.rs`; a posição vale só enquanto a
  área que a desenhou não redesenhou sem ela, e é lida no render da raiz. O balão avança pela ação
  real no ponto do código onde ela acontece, nunca por polling. O que foi visto fica em `tour.json`
  e em `/api/tour-progress` de cada servidor (junção que nunca desfaz). O primeiro acesso de um
  celular chega pelo parâmetro `device` da lista ao vivo do dono, lido só no ramo do dono; o aparelho
  que entra pelo Connect com credencial própria também é registrado. Só a visão geral abre sozinha e grava o visto, com
  a versão dela em `tips` (`tour-version:N`): quem já viu recebe só os passos com `since` maior. Os tours por área
  abrem pelo "?" da barra e não gravam nada; passo sem peça por 4 s é pulado. Evidência em [frontend.md](docs/decisoes/frontend.md#tour-de-primeiro-uso-do-nativo-30102026)
  e [tour por área](docs/decisoes/frontend.md#tour-por-área-com-visão-geral-versionada-08122026).
- **Mudança visível ou commit `feat` sem novidade barra o portão, e peça nova do nativo ganha dica.**
  `scripts/check-novidade.sh` falha sem arquivo novo em `docs/novidades/` (escape:
  `HANGAR_SEM_NOVIDADE` no próprio commit, só para o que a pessoa não percebe); toda âncora de `tour/anchors.rs` tem passo
  ou dica em `tour/steps.rs` (`every_anchor_has_a_tour_step_or_a_tip`). Quem escreve é a skill
  `hangar-novidade`. [Motivo](docs/decisoes/frontend.md#novidade-barra-o-portão-e-peça-nova-ganha-dica-28112026).
- **Tour e dicas do Expo seguem o nativo, com o mesmo `/api/tour-progress`.** Visão geral, tours de área e
  dicas em `MOBILE_TOUR`/`mobileAreaSteps`/`MOBILE_TIPS` (`packages/core/src/tour.ts`); a peça se registra
  com `useTourAnchor` e o balão é o `TourHost` (`mobile/src/features/tour/`). Os tours abrem pelo item Tours
  do ⋯ da lista. O visto do celular entra na lista `tips` (`mobile-tour:done|skipped`,
  `mobile-tour-version:N`, `mobile-tip:<id>`), sem campo novo no servidor; passo novo na visão geral sobe
  `MOBILE_OVERVIEW_VERSION` e leva `since`. `tips_off` vale para PC e celular. Recurso novo com peça própria
  no Expo também ganha dica.
- **Mensagem esperando na fila do Hangar aparece no painel "Na fila", não como bolha.** A lista e a
  ordem vêm do evento `queue`; o modelo é `packages/core/src/queuePanel.ts` (o nativo repete em
  `desktop-native/src/queue_panel.rs`). Exceção: linha mandada "Na conversa" (`queued_conversation`)
  já entregue ao agente (`queued_delivered`) fica fora do painel e aparece como bolha no fim da conversa, com "Em espera · Enviar agora", até o
  transcript confirmar. [Regra](docs/decisoes/harnesses.md#mensagem-na-conversa-sem-cortar-o-turno-16112026).
- **Dedup de fila/pending é delicado** — bolhas `pending`/`queued-` reconciliam por texto
  normalizado contra o transcript real.
- **Envio só é incerto quando pode ter chegado; 503 com código anterior à escrita e conexão que
  não abriu voltam o texto como recusa, e o incerto some quando a conversa mostra a mensagem.** As
  cópias são `input_not_sent`/`settle_input_refusal` (nativo) e `isInputRefusal` (core), com a
  mesma lista de códigos. [Medição](docs/decisoes/frontend.md#envio-que-não-saiu-e-envio-incerto-27112026).
- **Vite HMR pode servir componente VAZIO** (stub <1KB, sem erro no console): a tela some sem
  nada quebrar. Remédio: reiniciar o serviço do front. Verificação de front SEMPRE inclui abrir
  a tela e confirmar que montou.
- **Fechar uma sessão e criar outra com o MESMO nome**: a chave do `Chat` e a marca de exclusão
  não podem ser só o nome — sem a época de recriação, a conversa da morta fica montada; sem o
  `jsonl` na marca, a nova nasce escondida para sempre.
- **Terminal real no rodapé e no celular**: um PTY por WebSocket, backend não interpreta nada.
  Um painel por sessão em todas as portas; xterm com fundo `rgba(0,0,0,0)`, nunca `'transparent'`.
  Com o painel aberto, quem conta linha de pane responde 409 — e o app tem que MOSTRAR esse texto.
  O PTY e a porta de entrada são só do Rust (Windows incluído), em todas as portas: toda recusa
  do aperto de mão (sem token, token errado, Bearer/cookie, origem bloqueada) é 403 vazio do Rust,
  contado uma vez; o 409 do painel aberto é do Rust.
- **WebSocket do dono com `?token=` não confere Origin** (terminal, voz e navegador). A Origin
  (`terminal_origin_allowed`, `CP_TERM_ORIGINS`) só barra credencial que o navegador manda
  sozinho: hoje, o login de convidado no terminal. [Motivo](docs/decisoes/plataforma.md#websocket-do-dono-com-token-não-confere-origin-17102026).
- **Aba ativa do navegador embutido é UMA só, compartilhada entre painel e CLI**; `--aba` age em
  outra sem trocar o que está na tela. O sidecar do navegador é ADITIVO: `url`/`targetId` no topo
  são os da aba ativa, e é só isso que o backend lê.
- **Navegador do nativo: até 8 abas com o contrato do Electron, e download só no painel.** `_blank` e
  `window.open` sem features abrem aba no fim (cheio, navega na ativa); no Windows uma WebView2 por
  aba, criada pelo `Create` e dormindo escondida; `targetId` do sidecar sempre `null`. O download
  passa pela pasta de preparo `.hangar-baixando/` dentro de Downloads e entra com nome limpo e único;
  abrir executável ou script pede confirmação; página da conversa nunca baixa.
  [Decisão](docs/decisoes/frontend.md#navegador-do-nativo-com-abas-e-downloads-01122026).
- **O shell autenticado mantém a lista SSE mesmo com janela estreita ou outra tela aberta.**
  Pedidos de navegador de outras sessões chegam por ela; reutilize o `sessionsStore` compartilhado.
- **Aba escondida que NAVEGA para de compor quadro, e aí o Chromium engole mousedown e keydown.**
  Reemitir a mesma medida não ressuscita; quem reancora é uma medida DIFERENTE (ou um `shot`). Por
  isso `click`/`press` conferem a entrega com ouvinte em captura, reancoram, tentam UMA vez e só
  então respondem `erro:` — resposta de sucesso sem o evento ter chegado é o que custou uma
  sessão inteira de investigação. A sonda do clique escuta `pointerdown` antes de `mousedown`:
  `preventDefault` no primeiro suprime o segundo (todo combobox do Radix), e sonda só de
  `mousedown` fazia a retentativa alternar o componente de volta. Antes de concluir que a página
  não reage, prove com `document.addEventListener('click', …, true)` que o evento chegou.
- **Aba escondida NÃO pode navegar congelada**: o documento `frozen` é descartado na troca e leva
  junto a sessão do `webContents.debugger` (`Not attached to an active page`, e o navegador só
  volta com `close` + `open`). Quem for navegar abre a janela `navegando(true)` ANTES do
  `loadURL` e fecha no `did-stop-loading`.
- **Arquivo para a página do navegador embutido vai por caminho (`upload`), nunca pelo canal de comandos.**
  O caminho passa antes pela rota `/file` da sessão (citado na conversa); o `/cmd` lê o corpo acima do
  teto antes de recusar. [Medição](docs/decisoes/frontend.md#arquivo-para-a-página-do-navegador-embutido-vai-por-caminho-28112026).
- **Aba que NASCE com a sessão fora da tela vem 0×0**, apesar da skill prometer 1280×800
  (`main.cjs:688` assume visível quando não há aba anterior). Saída: `layout 1280 800`;
  `layout desktop` não serve, porque limpa a emulação. Confira com `eval 'innerWidth'`.
- **Arrastar sessão sobre sessão (Sidebar/Board/Canvas/celular) abre diálogo, nunca pareia
  direto**, porque parear funde os grupos inteiros e sair avisa quem ficou — sem desfazer. No
  Canvas o alvo é só a faixa de cabeçalho do card (tiles se sobrepõem livremente); no celular a
  alça mora na trilha do swipe; em tablet na largura desktop o arrasto HTML5 não responde ao
  toque, e ali o caminho é o `PairSheet` (também a alternativa exigida pela WCAG 2.2 SC 2.5.7).
- **Página da conversa no nativo do Linux: o quadro do screencast nunca estica.** Ele é pintado no
  tamanho lógico do `metadata` dele, e o screencast reinicia quando o resize assenta. A densidade do
  quadro é a do processo do Chromium (`--force-device-scale-factor`), nunca a emulada por alvo: as
  páginas têm um Chromium próprio em escala 2, e o painel fica no de escala 1.
  [Medição](docs/decisoes/frontend.md#página-da-conversa-no-linux-quadro-no-tamanho-dele-e-chromium-próprio-em-escala-2-15102026).
- **Página da conversa no nativo do Windows: o quadro é desenhado em fator inteiro, `ceil(escala × 2)`.**
  O dobro exato gasta menos pixels e deixa o texto pior em tela a 125%. Textura perdida com o device
  reinicia o screencast; o último quadro não fica guardado.
  [Medição](docs/decisoes/frontend.md#quadro-em-fator-inteiro-e-sem-guardar-o-último-quadro-10112026).
- **Bandeja do nativo: fechar ESCONDE a janela, nunca a destrói, e só com bandeja presente.** A tela
  não sobrevive a fechar e reabrir; quem esconde é `Window::set_hidden`, ajuste nosso no GPUI
  vendorizado, chamado de dentro do `should_close` (por isso ele não toca nos callbacks da
  janela). Sem ícone de pé ou sem hospedeiro de bandeja, fechar encerra: o app nunca fica vivo e
  invisível. No Wayland esconder troca os objetos xdg na mesma superfície; só desmapear com
  buffer nulo não volta no Hyprland.
- **App iOS (`mobile/`)** — interface e desempenho. Medição e exemplos em
  [frontend.md](docs/decisoes/frontend.md#app-ios-mobile-interface-e-desempenho-16102026).
  - A borda esquerda (0–20 pt) é o voltar do iOS: gaveta e arrasto próprio começam mais para dentro (`SessionsDrawer` `edgeStart`).
  - Alvo de toque mínimo 44×44 pt; visual menor ganha `hitSlop`.
  - Voltar e setas são `Icon` (`ChevronLeft`…), nunca caractere (‹ ▸).
  - Formulário em folha usa o `KeyboardAvoidingView` do `react-native-keyboard-controller` com `automaticOffset`.
  - Vibração só por `src/ui/haptics.ts` (iOS): seleção ao marcar, sucesso/erro no resultado; `toast.ok`/`toast.erro` já vibram.
  - Tela simples usa o cabeçalho nativo da pilha (`useGlassHeader`); chat e rota em `formSheet` usam cabeçalho local.
  - Conteúdo sob cabeçalho transparente: ScrollView com `contentInsetAdjustmentBehavior="automatic"` no iOS; o resto recua por `useHeaderHeight`.
  - Tamanho de texto vem de `theme.base.text.*`, mínimo 11 pt; `fontScaleGuard.test.ts` barra número solto.
  - Ícone Lucide novo ganha SF Symbol em `src/ui/sfSymbols.ts` quando houver um de mesmo sentido.
  - Texto ao vivo (prévia) publica no máximo a cada ~50 ms; nunca um render por token.
  - Composer e ChatHeader ficam em `memo` com callbacks estáveis; quem lê a prévia é só quem a desenha.
  - Animação contínua para fora da tela e com a gaveta fechada. Na thread de UI, sem trabalho
    por quadro no JS, acompanha a taxa da tela; animação que passa pelo JS fica em no máximo ~20 fps.
  - Lista, folha e vidro escondidos não montam: nascem na primeira abertura.
  - Linha que não mudou mantém o mesmo objeto (store e lista): evento novo não redesenha as outras.
- **App mobile chega por OTA (expo-updates), canal `preview`, iOS e Android.** Mudança só de
  JavaScript/assets em `mobile/`, `packages/core` ou `messages/` vai por OTA, sem build: o workflow
  `Mobile OTA` publica sozinho quando entra na main (`[skip ota]` no commit pula). À mão, de
  `mobile/`: `EXPO_TOKEN=… npx eas-cli@latest update --channel preview --environment preview
  --platform all --message "…"`. Mudança nativa (pacote com código nativo, permissão, plugin,
  versão do Expo) não vai por OTA: sobe `runtimeVersion` (`native-N`) no `mobile/app.json` e gera
  binário novo (iOS: `ios-dev.yml` Release + SideStore; Android: `eas build --profile preview`).
  Nunca publicar OTA de um push que falhou. Passo a passo em `mobile/README.md`.

### Harnesses — Claude, Codex, Pi, omp, Kimi, Antigravity → [`docs/decisoes/harnesses.md`](docs/decisoes/harnesses.md)

**Antes de mexer em** `crates/hangar-server/src/harness_setup/`,
`crates/hangar-antigravity/`, `crates/hangar-auto-continue/`, `crates/hangar-claude-engine/`,
`crates/hangar-server/src/session_write/limit_switch.rs`,
`crates/hangar-server/src/runtime/` (atores Claude/Codex,
lançamento, relançamento e religação ao mesmo cano em `cano_reconnect.rs`), statusline/prévia, hooks de estado, ou em sessão sem terminal:
**leia a seção "Regras vigentes" de `docs/decisoes/harnesses.md`**. Cada regra ali já custou um
bug calado.

### Windows → [`docs/decisoes/windows.md`](docs/decisoes/windows.md)

**Antes de mexer em** `install.ps1`, `scripts/*.ps1`, `crates/hangar-core/src/fs.rs`, psmux, encoding de
arquivo gerado, `subprocess`/código de retorno, ou teste que simula `os.name`: **leia "Regras
vigentes" de `docs/decisoes/windows.md`**.

### Instalação, atualização e serviços → [`docs/decisoes/instalacao.md`](docs/decisoes/instalacao.md)

- **Reiniciar o backend**: sem `--reload`; mate `-9` o pid da porta e suba destacado. No Linux é
  `systemctl --user restart`.

**Antes de mexer em** `install.sh`/`install.ps1`, `scripts/install-*`, `atualizar.py`,
`atualizacoes.py`, `docs/atualizacoes/`, `VERSION`, `frontend/dist` servido pelo backend, na
criação de sessão sob escopo do systemd ou no pacote por versão (`crates/hangar-package`,
`crates/hangar-server/src/update/`, `scripts/montar-pacote.py`, `scripts/migrar-pacote.*`,
`scripts/hangar-server-lookup`, `~/.hangar/config`), no lançador e na subida (`crates/hangar-boot`,
`crates/hangar-server/src/install_root.rs`, `scripts/windows-tasks.ps1`): **leia "Regras vigentes"
de `docs/decisoes/instalacao.md`**. Ali está a atualização real obrigatória antes do merge.

### Plataforma — nomes, pareamento, planos, ditado → [`docs/decisoes/plataforma.md`](docs/decisoes/plataforma.md)

- **TTS, narração, tradução de pensamento/descrições e sugestão de tarefa do grupo são do Rust.**
  `speech/` lê a configuração viva diretamente, preserva o cache de áudio e atende as rotas sem
  bridge ou motor Python. A voz ao vivo também não conserva transporte privado para o Connect do
  Python. A configuração geral mantém seus campos e escritor compartilhado; a capacidade
  de tradução é calculada no Rust. Contrato e capturas em
  [plataforma.md](docs/decisoes/plataforma.md#leitura-narração-e-traduções-no-rust-29102026).

- **Orquestração: um time por trabalho, editado pela tela ou pelo LLM.** Sem grupo usa
  rascunho da identidade atual; não importa time padrão/contrato anterior. Ao lançar, associa
  esse registro ao grupo por `/orq/grupo`, preservando escolhas. O vigia fecha executor e
  revisor concluídos; desarmar somente após conferir a limpeza. Evidência em plataforma.md.

- **Provas de orquestração usam temporário fora da pasta durável.** `orq proof` isola builds,
  caches e sandboxes; só resultados publicados permanecem no histórico. Depois da retrospectiva,
  `orq podar --apply` remove os diretórios regeneráveis de execução encerrada, e `--check`
  confere a limpeza. A atualização poda também execuções antigas válidas e registra as que
  preservou. Contrato em [plataforma.md](docs/decisoes/plataforma.md#armazenamento-das-provas-de-orquestração).

- **O nome antigo (`claude-pocket`) só existe em ponte de compatibilidade.** Escreva com o nome
  novo; nunca leia o antigo em código novo. O que resta é migração, e ela nunca funde duas pastas.
- **Comentário explica o PORQUÊ, e é curto.** Medição, versão de CLI e data envelhecem: num
  comentário viram afirmação falsa que ninguém revisa. Elas moram em `docs/decisoes/` e na
  mensagem de commit, datadas por construção.
- **Identificador NOVO é em inglês; comentário e texto de tela continuam em português.** Vale
  para função, variável, classe, campo, nome de tool MCP, chave de evento e arquivo novo. O que
  já existe em português FICA: este repositório nasceu assim, e renomear em massa não é tarefa —
  só entra no rename o que você já ia mexer por outro motivo. Nome público que muda (tool, rota,
  evento) leva ponte para o nome antigo enquanto houver sessão viva que o carregou no catálogo,
  e a ponte sai do catálogo para não cobrar contexto de quem abre depois.
- **Grupo: protocolo reinjetado no `SessionStart`, saída por UMA esteira, anti-loop no backend.**
  Só quem estava sem grupo recebe o protocolo, sem lista de membros; entrada, saída e troca de
  tarefa não acordam ninguém, e o grupo se consulta (`sessions`, `--list`). Grupo `orq` não recebe
  nem o protocolo: o kick-off traz canal e contrato. O texto é do Rust (`groups/text.rs`) e o hook
  é o `hangar-server pair-context`, sem rede, que responde com o servidor parado; só o Claude
  reinjeta.
  Varredura de sessão morta confirma ausência por TEMPO, nunca por número de polls. Aviso do app
  sai como `[painel: <rótulo com espaço>]`, nunca `[de: …]`: o modelo responde a quem assina.
- **Grupo de 1 só existe no grupo `orq` com execução `auto` viva.** Viva = `orq.json` com `auto`
  e sem `execucao_fim`, nunca o batimento do vigia; acabada (ou não iniciada em 1 h), a varredura
  do `list()` dissolve o grupo e arquiva o contrato.
- **Sessão orq: a conversa e o painel saem dos arquivos da execução, por um parser só**
  (`orchestration/timeline.rs`). O `ChatEvent` leva `orq` (texto cru mantido); o painel é um `GET` por
  execução em `/api/sessions/{name}/orq/panel`, fora do alcance do convidado e sem escrita, e o
  Time lê o estado da lista de sessões. O `orq` (`crates/hangar-orq`) só grava o que não dá para derivar.
- **Modelos Pi/omp/Kimi, sincronização omp e backend de orquestração pertencem ao Rust.**
  `provider_models/` decide catálogo, troca e confirmação no agente, incluindo o inbox Pi;
  `omp_sync/` reconcilia plugins e contexto e conduz o sincronizador em background;
  `orchestration/` lê execuções, watchdog, política, time, plano, timeline e painel e lança pelo
  lançador único; os leitores de execução, plano, papéis, triagem e armazenamento moram no crate
  `hangar-orq`. O motor externo da skill usa esses leitores pelo CLI Rust; o Python não tem essas
  rotas. Os fatos
  internos `orq/*` foram removidos. [Contrato](docs/decisoes/plataforma.md#provedores-e-orquestração-no-rust).
- **Worktrees mescladas usam a origem e a base publicada.** Base explícita vence; sem ela,
  referência nomeada de criação no reflog, com fallback para a branch principal. Base local usa
  seu upstream ou o único remoto correspondente. Worktree sem branch compara com a branch
  principal do remoto (`origin/HEAD`; sem `origin`, a do único remoto que a publica); sem ela, não
  há base.
  Ambiguidade e falha de leitura impedem marcar
  mesclada; upstream apagado nunca comprova merge. Pontas iguais continuam protegidas. Evidência
  e limites em [plataforma.md](docs/decisoes/plataforma.md#worktrees-mescladas-usam-a-origem-e-a-base-publicada).
- **Worktree registrada com pasta existente sem `.git` é residual.** A identidade vem da
  administração do repositório principal; apagar exige confirmação de todos os arquivos
  remanescentes e preserva a branch. Nunca entra na limpeza automática. Registro só sai depois
  da pasta, e interrupção admite retomada. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#recuperação-manual-de-worktrees-residuais).
  Descoberta global incompleta avisa sobre repositórios ainda não encontrados; não bloqueia a
  limpeza de worktrees conhecidas, cuja identidade, arquivos, locks e uso são reconferidos.
- **Plan progress lê o `.md` do plano**, sem arquivo de estado: blocos cercados são removidos
  preservando offsets. A lista, as rotas, o bastão e a prévia do plano nativo usam os leitores
  Rust e o mesmo rastreador da lista, para o painel e a linha elegerem o mesmo plano.
  A decoração e o parser Python foram retirados. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#plan-progress).
- **Ditado: a transcrição não é o problema, o que vem depois é.** Vocabulário vai para a Whisper
  (consertar depois é impossível por construção); regra de prompt só funciona com exemplo de
  entrada e saída; raciocínio no modelo de limpeza piora e não é calibragem. Quem manda no estilo
  é a pill que a pessoa leu antes de falar, não a config.
- **Transcrição, organização do texto e leitura são capacidades separadas.** A tela não leva nome
  de provedor no rótulo da transcrição; endpoint próprio de áudio nunca compartilha sua chave com
  o LLM padrão, e controles de voz só aparecem dentro do provedor que os oferece.
- **Organização do ditado nasce desligada e pertence ao Rust.** None conserva o STT; harness usa
  conta e modelo de organização próprios da conversa de destino; API externa usa sua chave própria.
  Falha conserva o cru e mostra a causa, sem reserva Python ou troca de conta/modelo. Referência das
  três últimas mensagens é opt-in e congelada por tentativa. O executor mínimo não leva ferramentas,
  plugins, skills, hooks, MCP nem instruções globais ou do projeto; Claude usa `--safe-mode` com
  a autenticação original da conta de destino, inclusive a assinatura OAuth. O SDK Claude acrescenta
  metadados de ambiente e identificação da conta; a captura não contém literalmente só o texto do Hangar.
  Contrato e prova em [plataforma.md](docs/decisoes/plataforma.md#organização-opcional-do-ditado-no-rust).
- **Transcrição é do Rust; Enviar encerra o ditado.** Configuração local aponta para executável e
  modelo instalados pelo usuário na máquina do servidor selecionado. O Hangar inicia e encerra
  o whisper.cpp em loopback, sem instalar componentes. Texto, imagem, arquivo e ditado passam
  pela mesma parada, esperando transcrição e organização antes de enviar. Ditado sem sessão,
  reorganização, catálogo e status/teste de provedores são atendidos só pelo Rust: as portas do
  Python não os repassam e não há motor STT de reserva. A tela web segue a mesma regra. Contrato e evidência em
  [plataforma.md](docs/decisoes/plataforma.md#transcrição-no-rust-e-envio-encerra-o-ditado).
- **Cota tem cache em disco e respeita 429**: restart do backend não relê todas as contas, e
  fonte que levou 429 espera 10 min antes de insistir.
- **Conta Claude que ninguém escolheu vai para a de mais folga por hora até o reset semanal.** Uma ordem só, o crate
  `hangar-quota-priority` (servidor e nativo; o core TS repete em `cotaResumo.ts`), para a sugestão da nova conversa, a abertura sem conta (omitida ou
  herdada) e a troca ao bater o limite; a conta escolhida, a retomada e a desligada da troca automática ficam de fora.
  [Decisão](docs/decisoes/plataforma.md#conta-claude-não-escolhida-vai-para-a-de-mais-folga-por-hora-até-o-reset-05122026).
- **O laço renova o login do Claude só na margem em que o CLI troca o token, e conta que precisa de login
  fica sem leitura automática até a credencial mudar ou um Atualizar.** Só token vencido em disco a estaciona.
  [Medição](docs/decisoes/accounts-uploads-rust.md#renovação-do-claude-só-na-margem-do-cli-02122026).
- **Redefinição guardada do Codex só vale com a janela de 7 dias em 100%.** O backend relê a cota
  antes de consumir, usa UUID idempotente por tentativa e força nova leitura após resultado definitivo.
- **Registro de peer nunca grava um endereço loopback, e endereço torto tem frase própria.**
  `127.0.0.1` gravado no outro lado aponta para ele mesmo: a volta bate nele, volta com o nome
  dele e o par falha PARECENDO registrado. Loopback → o endereço sai de `/api/alcance` do dono.
  `estranho` (atendeu OUTRA máquina) é tipo próprio antes do `parcial` e abre a correção; e
  "sem identificador" separa token recusado, máquina fora do ar e nome vazio — este último com
  campo no detalhe de qualquer servidor com token aqui.
- **Servidor que não responde sai da lista de sessões e volta a ser procurado automaticamente**:
  espera de 2 s, 5 s, 30 s, 1 min, 2 min, 4 min, 5 min, 10 min e depois 30 min, mantendo esse
  teto. A primeira queda NUNCA espera 30 s: backend reiniciando volta em segundos. O servidor
  ativo e o que serve a página nunca recebem prazo: tentam em 1, 2, 4, 8, 16 e 30 s.
  Prazo e contagem são persistidos para sobreviver à recarga.
  Só uma resposta confirma a recuperação; expirar o prazo apenas permite nova tentativa.
  Erro HTTP e cancelamento da página não são queda de rede. Reconectar permite tentar antes.
  Quem respondeu nas últimas 24 h para em 30 s (2 s, 5 s, 30 s…) e é tentado na hora quando o app
  abre ou volta a ficar visível: a queda dele é a suspensão do aparelho, não a máquina. No Expo,
  com três falhas seguidas, servidor inativo segue no prazo ao voltar e não abre SSE após erro de
  rede. O diário também recua por destino sem rede, até 30 min. Com outro servidor respondendo, esse
  inativo fica parado (`parkServer`): nada automático sai do aparelho para ele. Só uma resposta, abrir
  o servidor, Reconectar ou uma máquina ligada dizer por `/api/peers/check` que ele voltou o liberam.
  Todos falhando é o túnel do aparelho, e ninguém para.
  Falha com o app em segundo plano não conta (nem marca nem grava prazo): tenta a cada 30 s
  fixos e reconecta todos na volta.
  O aviso vermelho "offline" no topo da lista só aparece nos 30 s após a primeira falha da queda
  (`OFFLINE_NOTICE_MS`) e some enquanto a máquina continua fora; o início da queda tem registro
  gravado próprio, fora do prazo de tentativas (`startOutage`/`endOutage`), e só uma lista boa o encerra.
- **Rede local, depois Connect, depois o endereço salvo: `baseUrl` é identidade, a rota é `baseOf(s)`.**
  Toda URL de chamada a um servidor sai por `baseOf` (ou `getBaseUrl` do `ApiEnv`); `s.baseUrl` cru
  ignora a rota calado. O token só vai ao endereço local e ao Connect depois da prova HMAC
  (`/api/peers/prova`). Sem Connect, o local só vence se provar antes de o principal responder (IP
  local via VPN é mais lento). No nativo, o que o Connect recusa ou atende só como aparelho (bilhete de
  página, pareamento, peers, Connect) sai pelo endereço salvo que respondeu (`route::owner_route`). Entre servidores a
  ordem é a mesma, menos o pedido que pode levar senha (`send_secret`), que começa pelo endereço salvo.
  [Motivo](docs/decisoes/plataforma.md#rede-local-antes-do-tailscale-baseurl-é-identidade-a-rota-é-baseof).
- **Atalho No Hangar é uma cópia só por atalho, e de nenhuma sessão.** Dono vazio +
  `@cp_shortcut_key` no multiplexador: `close_all`/lista da sessão não o alcançam; clicar de novo
  reaproveita. A aba dele fica no painel de terminal de toda sessão. O estado chega pelo stream da
  lista (`shortcut_terminals`), nunca por SSE próprio; convidado não vê.
- **Revisão de código: o PR nasce pronto para mesclar.** Antes do `gh pr create`, o autor mescla a
  `origin/main`, roda `simplify` e depois `code-review high` no diff, confere as regras deste arquivo e
  de `docs/decisoes/` que o diff toca, roda `scripts/check-pr-locally` (as travas de diff do portão) e corrige o
  que achar. PR que muda uma regra muda o texto dela no
  mesmo PR e a lista em `## Regras alteradas` na descrição, com o motivo; a descrição traz
  `## Revisão local` com o commit em que a revisão rodou. Quem barra é o portão do CI (job `description`,
  `scripts/check-local-review.py`), qualquer que seja o agente ou a pessoa que abriu o PR; editar a
  descrição reexecuta o check sem commit novo (`pr-description.yml`). No Claude Code, o hook do
  `gh pr create` avisa antes, recusando a abertura sem a seção ou com trava do diff falhando; o pre-push só avisa. No PR, o app CodeRabbit revisa sozinho (`.coderabbit.yaml`) e o autor trata as conversas dele
  até ficarem resolvidas; PR aberto antes da instalação só com o comentário `@coderabbitai review`. CodeRabbit
  sem cota (check NEUTRAL) não segura o merge: vale a revisão local do head. Quem mescla corrige
  na branch do PR o que achar com razão (conversa do CodeRabbit, CI que falha por causa do PR, conflito
  com a `main`), publica e mescla; só decisão de produto ou de rumo vira comentário para o autor. A CLI local do
  CodeRabbit continua fora deste repositório. [Motivo](docs/decisoes/plataforma.md#o-pr-nasce-pronto-para-mesclar-04122026).
- **MCP `hangar` (`/mcp`) é do Rust (`crates/hangar-server/src/mcp/`); identidade do chamador vai no
  cabeçalho e o servidor resolve.** Assinatura da voz vence chave, chave vence pane, pane vence
  nome, pane ambíguo não resolve, nada resolvido é erro (nunca `cli`). O bearer do dono é conferido
  antes do servidor MCP e nunca entra no ambiente do pane: Claude via `headersHelper`, Codex via
  `http_headers`. Tool mapeia 1:1 numa rota que já existe, chamada dentro do processo; o CLI continua
  como fallback e resolve identidade sozinho. O Python não tem rota `/mcp`.
- **O git da sessão é o da worktree onde o agente trabalha (`git_cwd`), não o da pasta de
  abertura.** O Claude Code não grava a worktree irmã no `cwd` do transcript: o sinal são as
  chamadas recentes (`cd`, `git -C`, arquivo editado). Nada na principal tira a sessão da
  worktree: consultar a principal é rotina e faria o rótulo alternar. Arquivos e execução seguem
  no `cwd`.
  Evidência em [plataforma.md](docs/decisoes/plataforma.md#git-da-sessão-segue-a-worktree-onde-o-agente-trabalha).
- **Arquivo citado na conversa é LEGÍVEL e EDITÁVEL; a citação é o consentimento.** Fora da raiz
  da sessão a política de caminho é a citação no transcript verificado, não a raiz — e é a mesma
  para o `GET` e para o `POST` de `/file/text`. Leitura e escrita usam o núcleo Rust:
  digest da leitura, tmp+rename, `.git` fora por componente do realpath. Citação transferida
  exige snapshot, digest e fronteira verificados. Escrita nova fora da raiz entra por aqui,
  nunca afrouxando o `/files/write`.
- **HTML servido como arquivo executa isolado e sem o token na URL do documento interno.**
  Arquivos citados e uploads usam `file_response`; SVG/XML mantêm o MIME com scripts bloqueados.
- **Citação e elemento escolhido vão no texto da mensagem, como blocos `<hangar-ref>`.** O transcript
  é a única fonte. Três leitores seguem os mesmos casos (`packages/core/src/contextRefs.fixtures.json`):
  `packages/core`, `desktop-native/src/context_refs.rs` e `plugins/hangar`; formato novo muda os três e
  os casos no mesmo commit. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#citação-e-elemento-no-texto-da-mensagem-15102026).
- **Mermaid é desenhado pelo `hangar-server` (`POST /api/mermaid`), em PNG, num Chromium sem rede**,
  com a biblioteca embutida no binário; os clientes só exibem a imagem. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#mermaid-desenhado-no-servidor-15102026).
- **Vídeo subido com `media=later` responde ao gravar; quadros e fala saem por `upload-media?id=`, que espera.**
  A espera acha a mídia só pelo `media_id` (nunca pela sessão), uma tarefa de mídia por vez, registro só
  em memória; 404 faz o cliente seguir só com o vídeo; o teto do cliente conta só o tempo sem resposta.
  Sem o parâmetro a resposta é a de sempre. Motivo em
  [plataforma.md](docs/decisoes/plataforma.md#vídeo-do-celular-upload-responde-ao-gravar-quadros-e-fala-por-pedido-que-espera-17112026).
- **Plugins do Claude são do Rust (`hangar-plugins`), pela CLI oficial na pasta principal.** Vale
  para todas as contas da máquina: ligar e remover gravam no `~/.claude/settings.json` (remover
  grava `false`, porque o espelho não apaga nas contas), e toda subida de processo Claude em conta
  do Hangar reconcilia a conta antes. Uma mudança por servidor, numa tarefa que sobrevive ao
  cliente; argumento da CLI sempre validado e depois de `--`. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#plugins-do-claude-na-tela-a-cli-oficial-na-pasta-principal-09112026).
- **O que uma atualização trouxe é gravado pelo servidor NOVO, na subida, e cada aparelho vê uma
  vez.** `update_arrived` compara a versão em uso com a última vista (`~/.hangar/update-news.json`,
  crate `hangar-update-news`) e grava as novidades novas; nunca o executor da atualização, que roda o
  binário antigo. Nativo e Expo leem `GET /api/update/arrived?device=<id>` na abertura, na troca de
  versão e no fim do "Atualizar?", e marcam visto ao abrir o modal; não há lista local. Aparelho novo
  recebe só o que chegou nas últimas 24 h. Servidor sem a rota (404) não mostra nada. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#novidades-da-atualização-automática-gravadas-pelo-servidor-novo-10112026).
- **Conectores de trabalho (Help, Jira, Linear) são processos externos sob o host `hangar-connectors`.**
  O host só conhece manifesto, transporte JSON-RPC por linha e o contrato de cada capacidade
  (`work_tracking/v1`, só leitura); nada de fornecedor entra no core nem no servidor. Processo sob
  demanda, uma vida por conector, encerrada por ociosidade, desligamento ou remoção, com a árvore
  inteira; o filho não herda as chaves de `PRIVATE_ENV_KEYS`. Rotas `/api/connectors*` só do dono,
  nunca repassadas; credencial do fornecedor é do conector, nunca do manifesto. Guia em
  [`docs/connectors/`](docs/connectors/README.md); evidência em
  [plataforma.md](docs/decisoes/plataforma.md#conectores-de-trabalho-host-rust-e-processo-externo-por-capacidade-12112026).
- **Revisão do trabalho (`work_review/v1`) é capacidade do conector, e o Hangar relê; o conector não avisa.**
  Mora numa aba própria do painel (Revisão), que só existe com revisão. Releitura ao abrir a aba, no fim do turno pelas linhas da lista (vigia só assinado com conector
  da capacidade ligado), depois do envio e a cada tool `mission` desta máquina; uma chamada em voo por
  conector. Ticket pelo vínculo (`link::resolve`), senão pela branch. Rotas e evento `work_reviews` só
  do dono; falha em segundo plano vai ao diário. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#revisão-do-trabalho-work_reviewv1-capacidade-do-conector-releitura-no-fim-do-turno-18112026).
- **Mission Control (`hangar-mission`) guarda etapa, vínculo, portão e evidências; o ticket é do
  conector, e nada volta ao sistema de origem.** A sessão ligada informa etapa e anexa evidências pela
  tool `mission` (rota `/api/mission/report`); etapa com portão só é passada com a aprovação do dono,
  e voltar desfaz as aprovações daí em diante. Guia em [`docs/mission/`](docs/mission/README.md).
- **Busca, Perguntar e Arquivo são do Rust, com um índice de todos os agentes e contas.** A passada
  é por evento de arquivo; palavra inteira vem antes de pedaço (`whole`); o id do trecho é o do
  histórico. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#busca-perguntar-e-arquivo-no-rust-01112026).
- **Página da conversa mora no Rust e some com a sessão.** `html_render` publica dentro do processo
  do Rust (`pages::routes::publish_value`); lê o dono, convidado não vê. Link e URL do rascunho nunca
  levam token ao transcript; o documento da página nunca tem `allow-same-origin` nem token na URL
  (PWA `srcdoc` com fetch autenticado, casca `blob:`, nativo em contexto de navegador próprio).
  Limpeza só pela varredura contra a lista; conjunto incerto não apaga nada. A fonte exibida,
  copiada ou salva vem do servidor, sem o que ele injetou; link da página e do chat passam pela
  mesma `links::open_link`. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#página-da-conversa-mora-no-rust-e-some-com-a-sessão).
- **Configuração compartilhada leva o conteúdo, e o destino resolve caminho e programa.**
  A API, a aplicação e o pós-aplicar são do Rust (`config_sync/`), incluindo espelhos de skills,
  hooks e o agendamento da integração Codex; não há rota nem executor Python de reserva.
  Caminho vira marcador `⟦HOME⟧`/`⟦CLAUDE⟧`/`⟦CODEX⟧`/`⟦HANGAR⟧` (nunca `{HOME}`); quem envia vence;
  hooks e skills do Hangar, MCP `hangar`, credenciais e o login do `.claude.json` são sempre do
  destino. Regras e motivo em [plataforma.md](docs/decisoes/plataforma.md#configuração-compartilhada-leva-o-conteúdo-o-destino-resolve-caminho-e-programa).
- **Compartilhar sessão: só a porta do convidado (8766, por Funnel 8443 ou pelo site
  `<máquina>--guest.<conta>.hangar.dev.br` do Connect) vai à internet, ela é do Rust e recusa o
  token do dono.** Convites, chaves, porteiro e Funnel moram em `crates/hangar-server/src/share/`;
  Rust fora = 8766 fechada, sem reserva Python. `ShareState::public_guest_url` escolhe o endereço e
  não liga nada (a página e o resgate não têm token); `open_guest_url` abre a entrada e é só de rota
  do dono. Connect vale ligado e sem Tailscale confirmado (`tailscale` não instalado ou sem login), nunca por falha de um instante; com os dois fica o Funnel. O proxy do `frpc` e o site
  do Caddy nascem no primeiro convite (`guest_published` em `connect.json`) e ficam: cada host gasta
  um certificado do limite semanal de todo o `hangar.dev.br`. O `frpc` e o Caddy voltam uma vez, em
  tarefa própria, porque quem pediu pelo Connect perde a conexão ali. O site só entra no Caddyfile
  com a 8766 aberta por este servidor, senão o Caddy entregaria a internet a quem segura a porta;
  a porta abrindo depois volta só o Caddy. O que o Python
  ainda atende recebe o convidado já decidido em `x-hangar-guest` assinado. Confiança = usuário
  do sistema do dono. No servidor de convite, 410 e 401 são "encerrado" (nunca apagar o servidor
  nem abrir login); 502, 503 e conexão recusada são tentar de novo. Motivo em
  [plataforma.md](docs/decisoes/plataforma.md#compartilhar-sessão-a-porta-do-convidado-é-a-única-na-internet).
- **Link de convite pela internet só aparece conferido de fora.** A criação (Rust) espera o nome no
  DNS público e a página do Funnel ou do Connect igual à de `127.0.0.1:8766`; não abriu, revoga e responde 409
  `share_reach_failed` com a etapa. Nativo e PWA não chamam mais `/api/share/reachability`. Evidência em [plataforma.md](docs/decisoes/plataforma.md#link-de-convite-só-aparece-conferido-de-fora).
- **Par externo: o token de entrada é a raiz `Share` de `kind: "pair"`, o de saída mora
  em `external_pairs.json`; os dois arquivos são só do Rust.** A pessoa da empresa mora no registro do
  convite (`shares.json`, campo `person`) e sai com ele
  ([contrato](docs/decisoes/plataforma.md#pessoa-da-empresa-no-par-e-no-convite-07122026)). O Python pede por
  `/__hangar_server/share` (fechar, renomear, trocar de modo). Só endereço `https://*.ts.net:8443` ou
  `https://<máquina>--guest.<conta>.hangar.dev.br`, sem porta (`<máquina>.<conta>` é a porta do dono e
  recebe recusa, porque o link de par leva o token desta máquina); quem assina o recado é o token
  (`[de fora: alias::sessao]`), nunca o texto; só 410 desfaz o par; nome de sessão de fora é
  `[A-Za-z0-9._-]{1,64}`; chamada à outra máquina nunca segue redirect. Um token de convidado cobre
  várias sessões da mesma máquina. Cada lado escolhe o nível que DÁ (`full`/`view`), guardado como
  filho por sessão do grupo sob a raiz (`Kind::Share` = completo, `Kind::Pair` = ver e recado),
  nunca variante nova de `Kind`; resposta sem `level` = Hangar antigo = `view`. Toda entrada em
  grupo dá `view`; `full` só pela rota do dono `pair-access`, chamada pelos clientes (nunca por
  `hangar-send`/MCP). A âncora sair ou morrer desfaz o par; grupo `orq` recusa membro de fora;
  aviso de grupo atravessa o par com um salto só. Sessão de fora aparece dentro do grupo, nunca em
  seção própria. Motivo em
  [plataforma.md](docs/decisoes/plataforma.md#par-externo-sessões-de-pessoas-diferentes).
- **Sugestão de nome só para o nome que a pasta deu, e nunca aplicada sozinha.** `name_auto` no
  `SessionSpec` marca o nome genérico; o executor da organização do ditado gera a sugestão a pedido
  do cliente do dono; a faixa aplica a rota de renomear. Sem modelo de organização escolhido, o
  modelo sai do catálogo da conta (padrão marcado; no Codex, o do `config.toml`); vazio registra `rename_suggestion_no_model`.
  Claude e Codex usam a conta da sessão; Kimi, Pi, omp e Antigravity usam a API externa da organização quando
  ligada e, com ela desligada ou falhando (menos vaga ocupada), a conta Claude padrão e depois a Codex padrão.
  Sugestão `fraca` (pouco contexto) se refaz na próxima mensagem da pessoa; "Outra" (`?again=1`) refaz
  na hora. A vida da sessão é conferida pela mesma fonte da leitura inicial. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#sugestão-de-nome-para-sessão-com-nome-genérico-28102026).
- **Etiqueta de máquina e conta mora no servidor da máquina** (`/api/tags`, `~/.hangar/tags.json`,
  Rust) e chega aos clientes pelo evento `tags` da lista do dono, já resolvida por `conta` da linha.
  A `conta` da linha e o `id` de `/api/credenciais` saem de `accounts::catalog::resolved`; não crie
  outra canonização de caminho de conta. Cor e ícone são chave, nunca valor de cor. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#etiquetas-de-máquina-e-conta-moram-no-servidor-da-máquina-28102026).
- **Etiqueta do grupo mora no grupo, fora do `GroupRecord`.** Texto de até 12 caracteres e cor de
  `tags::COLORS` (chave, nunca valor), nos sidecars dos membros e, entre máquinas, em `groups/<gid>.tag` da
  dona. O app grava por `PUT /api/sessions/{name}/pair/tag`, que chega à dona por `PUT /api/groups/{gid}/tag`;
  a linha leva `pair_tag`. Máquina antiga: a participante nova pede o registro com `?with=tag`, o push
  reenvia sem `tag` só ao 422 `erro_corpo_invalido`, e a dona antiga (404) vira "atualize a máquina dona".
  Na fusão fica a etiqueta do grupo que sobrevive. [Contrato](docs/decisoes/plataforma.md#etiqueta-do-grupo-30112026).
- **Descrição da sessão: campo do spec, uma rota só do dono, sem busca em conector.** `SessionSpec::description`
  chega à linha como `description` e aparece só no cabeçalho do chat; sem ela, `pair_task`. Dono, tool MCP
  `session_description`, `hangar-send --descricao` e a CLI `ppc` gravam por `PUT /api/sessions/{name}/description`
  (normaliza, 160 caracteres). Sem descrição, o servidor preenche sozinho, sem aceite: `POST` na mesma rota
  (pedido pelo desktop) ou a sugestão de nome com veredito `boa`; só grava com veredito explícito. Todo `PUT`,
  apagar inclusive, marca `description_auto_done` e o preenchimento não volta.
  [Decisão](docs/decisoes/plataforma.md#descrição-da-sessão-no-cabeçalho-01122026).
- **`current_tool` só na linha da lista, nunca no `StateEvent`.** Família, nome e alvo curto, saneados por
  uma função só (nunca o argumento), só com `working`, e só depois de igual em duas voltas seguidas da
  lista, para ferramenta rápida não reenviar a lista inteira. Leitor sem fonte confiável deixa a linha sem
  o campo, e o cliente mostra o texto de antes.
  [Contrato](docs/decisoes/plataforma.md#ferramenta-em-uso-na-linha-da-lista-duas-voltas-iguais-30112026).
- **Aviso da CLI do Claude ignorado mora no servidor da máquina** (`/api/notice-ignores`,
  `~/.hangar/notice-ignores.json`, crate `hangar-notice-ignores`) e chega aos clientes pelo evento
  `notice_ignores` da lista do dono. A chave é o `notice_meta.key` do evento; aviso sem chave é
  bloqueio real e nunca ganha "Ignorar". Cliente ligado a várias máquinas guarda uma lista por
  máquina. Regra e chaves em [harnesses.md](docs/decisoes/harnesses.md#regras-vigentes).
- **Logs pertencem ao Hangar, não à conta.** Use `log_paths.base()`; diário exportável registra
  etapas, códigos e origem da falha. Texto de conversa, credenciais e saídas brutas ficam fora
  dele. O shell Electron também escreve lá (`privado/shell.log`): lançado pelo `.desktop`, o
  console dele vai pro `/dev/null`. Detalhes e compatibilidade em [plataforma.md](docs/decisoes/plataforma.md#diário-de-uso-causa-e-contexto-no-arquivo-exportado).
- **Reportar problema: o servidor monta o pacote e o envia ao worker `hangar-relatorio`.** Rota só
  do dono no Rust (`diag_report/`); dos logs privados só saem campos conhecidos (o log do Python, só
  contagem), e o `scrub` passa em cada parte do texto, antes de qualquer corte, e em cada linha do diário anexo. O diário vai
  completo, compactado, num segundo envio que o worker grava sem abrir. Motivo e invariante em
  [plataforma.md](docs/decisoes/plataforma.md#reportar-problema-o-pacote-de-diagnóstico-vai-ao-dono-27102026).
  Exceção única ao "só contagem": quando um reinício não volta (atualização, a volta dela ou
  reinício avulso) ou um passo de máquina da atualização falha, o executor grava como `update: saída`, com `scrub`, tudo o que explica a falha:
  tempo de cada etapa, cada mudança na resposta da saúde, a saída da versão nova reduzida
  (`startup_output::lines`: traceback, lançador, uvicorn e aviso/erro inteiros; INFO só nível e
  logger) e o retrato do fim do prazo (lançador, pacote, processos do Hangar, tarefa ou unit, porta).
  Atualização que falha manda o relatório sozinha apenas com o consentimento
  da máquina (`~/.hangar/auto-report.json`, perguntado uma vez pelos clientes; sem resposta, nada
  sai); o resultado mora em `.hangar-update/relatorio.json`, fora do `estado.json`. Contrato em
  [plataforma.md](docs/decisoes/plataforma.md#relatório-automático-quando-a-atualização-falha-30102026).
- **Telemetria anônima é do Rust: crate `hangar-telemetry`, ligado pelo servidor em
  `telemetry_routes.rs` e `telemetry_hooks.rs`.** Um aceite só, o do escopo 3 no
  `PUT /api/telemetry`, cobre a opção B e o retrato diário de preferências do servidor e dos apps
  (`POST /api/telemetry`, lista fechada de `events::SETTINGS`); servidor que anuncia só o escopo 2
  segue com o aviso de preferências. Máquina sem resposta coleta pelo padrão (aceite `by_default`; o
  `GET` diz `notice` até o primeiro sim, e os apps mostram uma vez o cartão informativo); a recusa
  gravada e os desligamentos do ambiente vencem. Um aceite anterior não liga B, e `consent: false` em qualquer
  versão revoga e apaga também as filas das versões anteriores. Fila e marcas de B são próprias
  (`telemetry-v3`); o booleano legado permanece desligado no aceite de B. Só sai ação comprovada do
  dono e situação de saúde da máquina, com campos de listas fechadas e descrições fixas, e as linhas de
  aviso e erro do log do servidor limpas na máquina (`telemetry_scrub.rs`, até 100 por dia); nunca log
  bruto nem diário bruto. A época de coleta é conferida a cada POST; `HANGAR_TELEMETRY=0`,
  `DO_NOT_TRACK=1` e CI vencem. O "Não enviar" do dono manda uma única vez por máquina o aviso
  anônimo `POST /v1/declined` (só tipo, versão, sistema e canal; marca `refusal_reported`), nunca com
  desligamento do ambiente nem por convidado. Retratos de hora em hora e final do dia UTC usam o mesmo
  `batch_id`; teto de 2 MiB no JSON, 413 não remove o lote. Evento ou valor novo entra em `events.rs` e em
  [`docs/telemetria.md`](docs/telemetria.md) no mesmo commit. Motivo em
  [plataforma.md](docs/decisoes/plataforma.md#telemetria-anônima-só-o-dono-lista-fechada-envio-diário-26112026).
- **Aviso na tela só para ação que falhou ou bloqueio real.** Falha de acompanhamento, dado velho
  ou condição que some sozinha vai ao diário de uso e ao log, nunca a faixa, anel ou linha. A
  classificação é uma só, `problem_gate::diagnostic`; os dois portões de saída (`gate_problem` da
  conversa em `side.rs`, `gate_problems` da lista em `list/bridge.rs`) tiram o código de
  diagnóstico do que publicam e o registram (`rust.problem_hidden`), e ele continua no estado
  interno. No produtor, código de tela vence diagnóstico. Nenhum cliente desenha estado
  "reconectando". `list_error` continua emitido; o cliente só o desenha com a lista vazia.
  Código novo de diagnóstico entra em `DIAGNOSTIC` de `problem_gate.rs`. Critério e tabela em
  [plataforma.md](docs/decisoes/plataforma.md#aviso-na-tela-só-para-ação-que-falhou-ou-bloqueio-real-20102026).
- **Chaveiro trancado é do Rust (`keyring.rs`): estado no evento `keyring` da lista do dono,
  senha só pelo `POST /api/keyring/unlock`.** O estado junta o `login` e o alias `default`, sem
  consulta periódica (a escuta lê nos sinais do daemon e em poucas releituras limitadas); com o
  `login` aberto o servidor pede o `default` sozinho, e só o desbloqueio com senha reinicia o
  daemon preso. Só o token do dono, nunca repassado ao Python; a
  senha vai pelo socket de controle do gnome-keyring, nunca por `gnome-keyring-daemon --unlock`
  (com daemon de pé ele sobe outro e não abre nada), linha de comando, log ou disco. Os três
  clientes mostram o aviso por servidor. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#chaveiro-trancado-no-boot-o-rust-detecta-e-o-dono-destranca-de-outra-máquina-26102026).
- **Cofre de senhas: um só, na máquina dona, chave no chaveiro dela; o valor nunca entra em
  transcript, evento, diário nem log.** As outras máquinas pedem pelos peers. Senha **pedir
  sempre** só sai com aprovação do dono num cartão; **liberada** sai direto. O agente usa por
  login preenchido no navegador da sessão, comando com variável de ambiente e saída apagada, ou
  arquivo 0600 de vida curta. O `guard-tmux` recusa ler esse arquivo (Claude: `Bash|PowerShell|Read|Grep`;
  Kimi: `Bash`; Codex ainda não). Convidado não vê nem aprova. A aprovação não é barreira contra um
  agente decidido: ele alcança o chaveiro. Decisão e limites em
  [plataforma.md](docs/decisoes/plataforma.md#cofre-de-senhas-uma-máquina-dona-chave-no-chaveiro-uso-aprovado-por-senha-30102026).
- **Chave secreta nunca vai no argv do `new-session`.** O escopo leva `--description`, e o
  `ProcessMux::run` passa `*_API_KEY`/`*_TOKEN`/`*_SECRET` por um arquivo 0600 que o pane lê e
  apaga: o systemd grava a linha de comando do escopo no journal. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#chave-secreta-do-pane-fora-da-linha-de-comando-26102026).
- **Uma configuração do Jev para navegador, orquestração, voz, Computer Use e escolha de envio.** `jev_api_key`,
  `jev_endpoint` e `jev_model` no `runtime_config`; no ambiente `TYPESAFE_API_KEY`, `JEV_ENDPOINT`
  e `JEV_MODEL`, já resolvidos. Não existe chave do Jev só para o Computer Use. A regra do destino
  (chave `sk-or-` ou endereço do OpenRouter) tem cinco cópias que mudam juntas: `destination` em
  `crates/hangar-voice/src/jev.rs`, `jev::destination` em
  `desktop-native/src/app/server_config.rs`, `destinoDoJev` em `shell/jev_objetivo.cjs` (só o CLI
  fora de sessão), `jev_destination` de `runtime/codex_launch.rs` (ambiente do Codex que o Rust
  lança) e `destination` em `crates/hangar-orq/src/cli/jev.rs` (triagem do `orq notify` e integração
  vermelha do `orq advance`). Precedência única: runtime-config acima do ambiente. O modelo auxiliar (texto e
  imagem) também é um só, `jev_aux_*`, lido pelo navegador e pelo Computer Use; com
  `jev_aux_mode=session` (ou vazio sem auxiliar gravado) nenhum dos dois o chama e a dúvida volta à sessão que chamou o
  Jev; no hangar-preview, a API que recusa por crédito ou chave (400 a 403) também devolve a dúvida e o texto cai no comando local. O hangar-preview
  manda o print ao Jev só quando a decisão sem ele sai fraca (o `confere`, só na faixa de dúvida); o
  Computer Use manda em todo passo; o print vai ao provedor do Jev sem exceção. Pelo OpenRouter a
  imagem só vale como parte `image_url` no `state` (o `assets` da Typesafe é ignorado calado); o
  formato segue o `tipo` do `destinoDoJev` e, no `hangar-computer-control`, o
  `url.contains("openrouter.ai")` de `crates/hcc-laco/src/jev.rs`, cópia que muda junto com a regra
  do destino. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#uma-configuração-do-jev-para-os-quatro-usos) e
  [plataforma.md](docs/decisoes/plataforma.md#jev-vê-o-print-21102026).
- **O modelo auxiliar do Jev passa pelo proxy do servidor, que soma os tokens por chave.** Sessões
  (`jev_pairs`) e o MCP do Computer Use (`jev_env`) recebem o endereço `/api/jev/aux/proxy` e uma senha
  derivada do token do servidor (`hangar-jev-aux-usage`), nunca o endereço nem a chave do provedor; sem
  como chegar ao proxy, a dúvida volta à sessão. A página do Computer Use mostra o auxiliar gravado
  (`jev_shown`). `GET /api/jev/aux/uso` (só o dono) devolve a soma do `usage` da chave atual, com
  `entrada` = `prompt_tokens` cru; trocar a chave zera. `LLM_*` que aponta para o proxy nunca é lido
  como auxiliar antigo. [Decisão](docs/decisoes/plataforma.md#modelo-auxiliar-pelo-proxy-do-servidor-07122026).
- **Hangar Connect entra por `127.0.0.1:8768`, que é do Rust, e nada que chega por ela é local.**
  O porteiro (`crates/hangar-server/src/connect/`) nega por padrão, recusa a senha do dono ali e só
  deixa passar o aparelho com credencial própria, aprovada na máquina; nunca decidir "local" por
  cabeçalho. A supervisão do `frpc` e do Caddy, a configuração e os aparelhos moram em
  `crates/hangar-connect`. O Python não tem porta nem rota do Connect. Cookie de login só autoriza
  `GET`/`HEAD` e, em https, só o `__Host-cp_token`: máquinas do Connect dividem o mesmo site.
  Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#hangar-connect-a-entrada-é-do-rust-e-cada-aparelho-tem-credencial-própria-07112026).
- **Primeiro acesso é pelo Connect, para o dono e para o convidado, sem endereço.** O cliente manda só
  o nome ao serviço (`/v1/lookup`); a senha do convidado vai só à máquina dele. Contas de convidado moram
  em `~/.hangar/guest-accounts.json` (crate `hangar-guest-accounts`, rotas `/api/guest-accounts` do
  dono), fora da configuração compartilhada; o login delas não depende da Sincronização e faz uma
  derivação só em todo caminho. Nome de convidado tem `.` ou `@`. Aparelho é liberado uma vez para a
  conta toda. `sync-vault.json` e `/api/sync/guests` ficam como estão. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#entrar-pelo-connect-e-convidados-pelo-connect-22112026).
- **Empresa no Hangar Connect: visibilidade mínima e entrega sobre a porta `8766`.** O diretório
  mostra só pessoas (`account`, `display_name`, `role`, `online`/`offline`), nunca máquinas nem
  sessões antes do convite. A foto vai junto (`avatar_url`/`avatar_version`); a miniatura sai por
  `GET /api/orgs/{slug}/members/{account}/avatar`, só para quem é da mesma empresa; o perfil só traz
  `avatar_version` quando o Connect aceita foto, e sem ele os clientes não oferecem enviar. Rotas `/api/orgs*` e `/api/sessions/{name}/org-*` ficam em
  `crates/hangar-server/src/orgs/mod.rs` sob `owner_only` (fora da `8766`); regras puras em
  `crates/hangar-org`. Agentes (`org_members` / `org_pair_request`, `--empresa` / `--pedir-par`)
  são bloqueados em sessão compartilhada (`shared_guard::ORGS`), só podem pedir par em nível `view`
  (`403 erro_org_agente_so_view`) e nunca aceitam convites; o aceite é manual no desktop nativo e
  no mobile. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#empresa-no-hangar-connect-05122026).
- **Prévia de porta pelo Connect: `127.0.0.1:8769` é um listener próprio (`hangar-connect/src/preview.rs`),
  fora de `hangar_auth`.** O link de uso único abre uma página com botão, e só o `POST` dela o gasta
  e vira cookie `__Host-` por 303, com sessão de 8 h. O projeto nunca vê credencial do Hangar e guarda
  os cookies dele, mas não grava cookie do Hangar, `Domain` nem `Clear-Site-Data`. O destino é o
  `127.0.0.1:<port>` gravado na criação, conferido a cada pedido contra as portas do próprio Hangar, e
  redirecionamento do projeto nunca é seguido. O site nasce na primeira prévia (`preview_published`),
  conferido de fora, e aponta sempre para a 8769; como o do convidado, só entra no Caddyfile com a
  porta aberta por este servidor. `SameSite` não separa as máquinas do Connect: `Origin` de fora é
  recusada, e `Sec-Fetch-Site` de fora também, salvo abrir o site numa aba. Script de service worker é
  recusado. A prévia pelo Tailscale é do crate `hangar-port-preview`, sem caminho Python. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#prévia-de-porta-pelo-connect-a-8769-é-um-listener-próprio-fora-de-hangar_auth-07112026).
- **Portas da sessão saem na linha do dono; túnel, navegador emprestado e parar servidor só com token.**
  `ports` vem de `list/ports.rs` (escopo, descendência, atalhos, `CP_SESSION_KEY` herdada; agente, cano, app-server e DevTools fora; convidado nunca).
  `/api/port-tunnel` (só loopback, nunca porta do Hangar, código no `x-hangar-tunnel`), `/api/browser-host` e `ports/{port}/stop`
  (nunca processo protegido, pid conferido pelo início) ficam em `public_routes`, sem cookie. Encaminhar escuta só em `127.0.0.1` e nunca
  na própria máquina (sonda). No Linux a página remota e o agente usam o SOCKS do servidor (agente: tudo por ele, rede daqui recusada);
  celular abre na WebView com túnel. O navegador do app serve só as máquinas do dono, sem pergunta.
  [Motivo](docs/decisoes/plataforma.md#portas-da-sessão-túnel-e-navegador-emprestado-23112026).
- **Cookie do OpenCode, webhook de deploy e prévia Tailscale são do Rust.** Os crates
  `hangar-opencode-cookie`, `hangar-deploy` e `hangar-port-preview` atendem os caminhos inteiros;
  o cookie invalida a cota em processo e a prévia só altera o slot 10000. Não há rotas ou pontes
  Python dessas responsabilidades. Contrato em
  [plataforma.md](docs/decisoes/plataforma.md#cookie-deploy-e-prévia-tailscale-no-rust-11112026).
- **O sonho da memória é do Rust (`hangar-dream` + `dream/` no servidor); uma máquina sonha por
  todas.** Ela é a `machine` de `~/.hangar/dream/config.json`, que guarda a chave e nunca entra na
  configuração compartilhada. O `claude -p` do sonho não herda `ANTHROPIC_*`/`CLAUDE_*` e só tem
  ferramentas de arquivo presas à pasta de trabalho. A memória é gravada arquivo a arquivo,
  condicionada ao resumo lido, com a trava `.consolidate-lock` do auto-dream nativo, e nunca troca
  a pasta, que pode ser atalho das outras contas. Diário e `last_error` guardam só o código.
  O registro de cada chamada guarda os passos do modelo, nunca o que as ferramentas devolvem; o
  Parar mata as chamadas, mas nunca interrompe a gravação da memória.
  [Medição](docs/decisoes/plataforma.md#sonho-da-memória-13112026).
- **Tela de Status: um retrato do Rust, produtor só com assinante (a tela ou o ícone), motivo da parada
  gravado na parada.** `GET /api/status` e o SSE `/api/status/events` (só do dono) entregam o
  `StatusSnapshot` de `hangar-api`; bloco sem fonte vem ausente; quem não mostra a tela pede `?light=1`.
  O número do ícone conta só problema sério de agora (`exits_crash` e máquina remota fora nunca), somado o das outras
  máquinas. O retrato de outra máquina vem pelo `GET /api/status/peer/{id}` do servidor local (o cliente não sabe qual servidor
  dele é cada máquina), puxado só com o ícone ativo: 10 s com o popover aberto, 25 s fechado (abaixo dos 30 s em que o produtor de lá para), 5 s na
  tela; o repasse espera até 25 s pelo primeiro retrato de lá e recusa o retrato que se diz desta máquina. O reinício recebe a intenção
  (`Restarter::restart(RestartIntent)`, `restart_service` do motor git), e quem de fato derruba o
  servidor grava a marca antes (`update/stop_intent.rs`). Com o servidor parado, o nativo age pelo crate folha `hangar-local-server`, que guarda as
  primitivas do `current` e a `UpdateLock`; nenhuma dessas ações ganha rota. O ponto na linha
  "Status" segue só o servidor. No Linux o disco da máquina vem do `statvfs` na casa e na pasta
  temporária, nunca da lista de montagens (mount FUSE parado trava a parada do servidor). [Decisão](docs/decisoes/plataforma.md#tela-de-status-17112026).
- **Computer Use e transferência de atalhos são do Rust.** `/api/computer-control*` mora no crate
  `hangar-computer-control-setup` e `/api/shortcuts/*` no `hangar-shortcut-transfer`, sem reserva
  Python. O hcu se instala sozinho da release e se atualiza só por tag
  semver mais nova, trocando mesmo com sessão aberta; `/install` responde 410
  `erro_computer_control_update_app`. Com máquina-alvo, o MCP se registra sozinho em todas as
  contas; no Windows sem alvo, o primeiro registro cria o alvo local `windows`; desligado à mão (tela ou fora do Hangar) fica desligado. A entrada do MCP tem um escritor
  só, no crate. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#computer-use-e-transferência-de-atalhos-são-do-rust-13112026).
- **CLIProxyAPI é instalado e configurado pelo Hangar (`hangar-cliproxy-setup`), sem a pessoa
  digitar chave.** Serviço próprio (`hangar-cliproxy`); proxy que já existe é `external` e só tem o
  config completado, com cópia, nunca reinstalado. Ele só passa ao Hangar a pedido da pessoa
  ("Deixar o Hangar cuidar"), com o mesmo config e as mesmas contas: o serviço de fora é desligado,
  nunca desinstalado, e volta se a versão do Hangar não responder. Atualiza só pelo botão,
  confirmando com sessão viva no proxy. Conta logada só no proxy entra no seletor como `cliproxy:cpa-…`.
  **Usar esta conta** vincula o próprio motor à identidade ChatGPT escolhida; motor vinculado não aceita
  outra conta nem cai no rodízio. A sessão grava o vínculo, e a cota vem da assinatura consultada pelo proxy,
  sem exigir login Codex. Motor antigo sem vínculo só é vinculado pelo editor, nunca pelo nome.
  O motor do assistente grava `fast`; ausente vale disponível, e a sessão nasce sem Fast. Ultra Fast
  só com conta fixa Pro/Pro Max e a regra do cabeçalho `X-Hangar-Speed` no config (proxy v8+). Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#cliproxyapi-instalado-e-configurado-pelo-hangar-19112026).
- **WhatsApp lê tudo e envia só rascunho que o dono aprovou, por um binário de fora
  (`jeffer1312/hangar-whatsapp`), só do dono.** O modelo só cria rascunho (`whatsapp_draft`); a
  mensagem sai pelo "Enviar" do cartão no desktop nativo ou no Expo, nunca por outro caminho. Tetos
  (3/min, 20/dia, rascunhos abertos), expiração em 10 min, recusa a contato novo, filtro de anexo e
  trava 463/475 sem reenvio ficam no binário. O dono pode editar só o texto no cartão (`send-edited`, binário api 3;
  binário antigo recebe 409 `whatsapp_edit_unsupported`, nunca o original no lugar). Atualiza sozinho: 2 min após a subida e de hora em hora, com os portões do hcu;
  release que muda o `user_version` só com confirmação do dono, e o binário grava
  `messages.db.schema<v>.bak` antes de migrar, que o Hangar tenta devolver se a nova não sobe; envio durante a troca é
  409 `whatsapp_updating` (outra operação na vez: `whatsapp_busy`). `whatsapp_draft` recusa em sessão compartilhada e sem o
  prazo longo do MCP; `MarkRead`, `SendPresence` e `SubscribePresence` seguem proibidos (lista fechada).
  Instalar exige aceite (`accepted.json`); o router usa `Edge::owner_only` e a 8766 não o monta; as
  ferramentas marcam texto de terceiros. Mídia antiga só a pedido, com teto. Loopback com HMAC nos dois
  sentidos: resposta sem assinatura é 502 `whatsapp_untrusted`. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#whatsapp-só-leitura-22112026) e
  [envio](docs/decisoes/plataforma.md#whatsapp-envio-por-rascunho-aprovado-24112026) e
  [edição](docs/decisoes/plataforma.md#whatsapp-foto-conversa-e-edição-no-cartão-26112026) e
  [atualização](docs/decisoes/plataforma.md#whatsapp-atualiza-sozinho-26112026).
- **Prints de antes e depois da tela são do Rust (`hangar-visual` e `visual.rs`), pelo navegador da sessão.**
  O antes sai na primeira edição do turno (plugin do Claude, `tool.call` de Edit, Write, MultiEdit e
  NotebookEdit) só com página local aberta; sempre ligado, sem interruptor geral, e só o da conversa (no
  Contexto) desliga. O depois sai no `classic.Stop`, recarrega, volta à rolagem, congela animações por CSS e
  compara. Nada abre sozinho: o resultado é o cartão no fim do turno e o item no Contexto. A diferença volta
  ao agente como bloqueio do Stop, no máximo 3 vezes por turno; os outros agentes usam a tool
  `visual_check`. A diferença é calculada e guardada no servidor (`diff.png`), refeita só quando as
  máscaras mudam; os clientes só exibem. [Decisão](docs/decisoes/plataforma.md#prints-de-antes-e-depois-da-tela-05122026).
- **Tarefas agendadas (`hangar-scheduled-tasks`): o despachante dorme até a próxima ocorrência, o
  SQLite roda fora das threads do servidor e a execução não sobe a revisão.** Intervalo com conversa
  nova não abre outra com a anterior aberta (`skipped`); falha comprovada se repete em 1, 5 e 15 min,
  incerta nunca; agentes usam a tool `scheduled_tasks` ou `hangar-send --tasks`. A conversa nova leva
  o nome da tarefa (`-2`… em uso) e o id dela no spec; a linha do dono mostra `scheduled`. O destino
  Sessão segue a sessão (`/clear`, outra vida no nome, retomada pelo Arquivo) e regrava o vínculo.
  [Regras](docs/decisoes/plataforma.md#tarefas-agendadas-limite-nova-tentativa-e-acesso-dos-agentes-29112026),
  [destino e marca](docs/decisoes/plataforma.md#tarefas-agendadas-nome-da-conversa-marca-na-lista-e-destino-que-segue-a-sessão-06122026).
- **Nada nasce no Python: o servidor, o pacote e os instaladores não têm Python.** O `backend/app/`
  foi apagado; rota, ponte, poller, integração e qualquer recurso novo vão para o Rust (`crates/`).
  Python só em ferramenta do fluxo git e do CI (`scripts/`, só biblioteca padrão). Código Python que
  volte ao servidor, ao pacote ou aos instaladores é perguntado ao usuário ANTES de escrever, dizendo
  o que é, por que o Rust sozinho não basta e o que se perde sem ele. Vale para migração, correção e
  subagente (que para e pergunta pela sessão); sem essa autorização é defeito na revisão. O
  `scripts/check-rules.py` barra linha nova em `backend/app` sem `HANGAR_PYTHON_AUTORIZADO`.
- **Módulo Rust novo nasce como crate próprio sobre o `hangar-core`.** Vale também
  para migração do Python. O `hangar-core` existe (`crates/hangar-core`): todo módulo novo nasce
  como crate próprio sobre ele, e o servidor só o liga (rota, estado). O que o módulo precisar do
  `hangar-server` desce antes para o `hangar-core`, ou vira trait no core que o servidor
  implementa. Nenhum crate depende do `hangar-server`. Motivo e plano da divisão em
  [plataforma.md](docs/decisoes/plataforma.md#módulo-novo-nasce-como-crate-próprio-06112026).
  Exceções: `hangar-connect-client`, crate folha compartilhado com o `desktop-native`, que não pode
  depender do `hangar-core` ([motivo](docs/decisoes/plataforma.md#entrar-pelo-connect-e-convidados-pelo-connect-22112026));
  `hangar-local-server` e `hangar-quota-priority` (compartilhados com o `desktop-native`);
  `hangar-terminal-shadow`, crate folha que encapsula apenas o modelo VT100 puro sobre `alacritty_terminal`;
  `hangar-themes`, crate folha do formato de tema compartilhado com o `desktop-native`; e
  `hangar-history-cli`, comando de diagnóstico que só fala HTTP com o servidor e recebe dele endereço e senha.
- **Motores, login de convidados e peers são do Rust.** Catálogo, CLIProxy, espelhos e instalação
  ficam em `engines/`, `harness_setup/` e `codex_setup/`; identidade, permissões, raízes e lista do
  convidado em `login_guests/`; configuração, descoberta e canal dos peers em `machine_peers/`.
  `guests.json` ilegível conserva a última leitura válida. A administração usa criar, alterar e
  excluir convidados e `/api/me`; não existe `GET /api/guests`. Não há ponte Python dessas rotas.
  A inicialização anuncia saúde antes dos passos demorados, mas bloqueia ações e adoção até
  concluir a preparação. Evidência em [plataforma.md](docs/decisoes/plataforma.md#motores-convidados-e-peers-no-rust).
- **Migrar do Python para o Rust é migrar o caminho inteiro.** Antes de dar a migração por feita,
  procure nos dois lados todo chamador da responsabilidade (rotas `/internal/*`, `*_bridge`,
  `to_thread` que esperam o Rust) e apague o que ficou no Python. O Rust nunca pergunta ao Python o
  que ele mesmo já é dono, e o Python nunca repergunta ao Rust dentro de uma chamada que o Rust
  fez: a volta Rust → Python → Rust prende o pool do Python e trava o backend na subida. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#migrar-é-migrar-o-caminho-inteiro).
- **O navegador remoto da sessão é do Rust (`remote_browser/`).** As rotas
  `/api/sessions/{name}/navegador` e `/api/sessions/{name}/nav-remoto` não têm motor Python:
  CDP, entrada, layout e descoberta são do Rust; o Python não tem essas rotas.
  Não há callback HTTP de autenticação nem volta Rust → Python → Rust. Contrato e provas em
  [plataforma.md](docs/decisoes/plataforma.md#navegador-remoto-e-contador-compartilhado-de-autenticação-28102026).
- **Pasta `hangar-auth-*` só sai com o marcador `state.alive` velho e sem trava.** Cada
  `SharedLimiter` aberto segura a trava compartilhada nele; a subida do Rust apaga as órfãs
  (`hangar_auth::sweep_orphans`, só Unix). Pasta sem marcador nunca sai; na dúvida, fica. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#pastas-órfãs-do-contador-de-autenticação-10112026).
- **Paleta e papel de parede da máquina são do Rust (`hangar-desktop-theme`).** O SCSS Material
  You e o ponteiro do wallpaper são relidos a cada pedido; no Windows, o ponteiro vem do registro
  do usuário. As duas rotas `/api/desktop/*` exigem o dono e cliente efetivo local. A imagem
  conserva `no-store`, metadados e intervalos; não há leitor ou testes Python desse recurso.
  Transporte compartilhado em `hangar-http-file`. Contrato e provas em
  [plataforma.md](docs/decisoes/plataforma.md#paleta-e-papel-de-parede-no-rust-10112026).
- **Workflows são lidos no Rust (`crates/hangar-workflows/`).** Lista, detalhe da execução e
  detalhe do agente leem os artefatos irmãos do transcript a cada pedido, sem cache por nome.
  As mesmas rotas atendem dono e convidados nos roteadores Rust, com as permissões vigentes;
  não há leitor, handler ou teste Python dessa responsabilidade. Contrato e provas em
  [plataforma.md](docs/decisoes/plataforma.md#workflows-lidos-no-rust-10112026).
- **O que ainda passa pelo Python.** Esta lista é o inventário
  vivo: migração que tira um item o apaga daqui no mesmo commit; item novo só entra com o arquivo
  e a linha. Conferir antes de afirmar que algo "é do Rust" ou "ainda é do Python".
  - Chat dos cinco provedores do dono: nada. `/history`, `/events`, mensagens, estado, prévia, fila, faixa
    `stats` (`stats.rs`), faixa e avisos de mod (`mods`) e pedido de navegador (`nav_requests.rs`)
    são do hub do Rust, sem conexão ao Python. O Python não tem `/events`, `/cost` nem `/nav`. O consumo da orquestração é calculado no Rust.
  - Lista do dono: montada pelo Rust; Pi/omp/Kimi publicam o estado pelos atores em processo,
    e a última resposta vem dos leitores nativos. Não existe `/internal/list/facts`.
  - Perguntas do Rust ao Python: nenhuma; não há Python atrás do Rust. Caminho sem handler leva
    o 404 do Rust.
    A preparação de contas Codex usa `hangar-codex-account-sync` em processo; a invalidação após
    login atua diretamente no catálogo Rust. A reconciliação Claude segue em `accounts/claude_config.rs`.
    Transcrição e organização do ditado leem a configuração efetiva diretamente no Rust.
  - Abrir editor, shell separado e terminal externo: do Rust (`hangar-session-tools`). As três
    rotas conservam os clientes existentes; não há lançador Python. O shell
    continua no multiplexador, com `@cp_hidden`, e usa os fechamentos e renomeações existentes.
    Evidência em [plataforma.md](docs/decisoes/plataforma.md#editor-shell-e-terminal-externo-no-rust-11112026).
  - Confirmação de entregas Codex: somente Rust, nunca pelo texto do rollout, que pode conter
    histórico importado. O SSE Rust aplica a mesma fronteira
    e os mesmos identificadores compostos do histórico transferido.
  - Mods (`press`/`close`/`show`/`input`), `~/.hangar/plugin.json` e `plugin-dir` publicados na
    subida e o download dos preços do models.dev: nada; são do Rust (`mods/`,
    `config_sync/plugin_publish.rs`, `costs/pricing_refresh.rs`).
  - Atalhos de projeto: identidade, GET/PUT, `shortcut-shell`, `run-code` e reinício são do Rust.
    Lista, fechamento, foco, respostas e WebSocket dos terminais são do Rust, sem consumidores
    Python. Runners por sessão são do `hangar-projects`, com as mesmas rotas e preferências.
    O bastão é montado, opcionalmente reescrito,
    gravado e entregue ao lançador pelo Rust, sem montador Python.
  - Git, arquivos e administração de worktrees são do Rust, inclusive contexto, validação,
    autorização, criação, exclusão e limpeza automática. O fetch usa credenciais configuradas,
    mas não pergunta login no terminal. Os handlers Python foram retirados. Não existem
    `/internal/worktrees/context`, `/internal/workspace/context` ou a porta privada genérica
    `/__hangar_server/workspace`. Evidência em
    [plataforma.md](docs/decisoes/plataforma.md#contexto-e-fetch-de-worktrees-sem-python-05112026).
  - Arquivo, busca e worktrees são do Rust; `archive.py` e `worktrees.py` foram apagados.
    Não existe `/internal/workspace/context`.
  - Atualização: rotas, passos iniciais, fetch e atualização automática são do Rust.
    O pacote usa `update/http.rs` e `update/periodic.rs`; o checkout usa `update/git_engine/`.
  - Partida: o `hangar-server` sobe sozinho (`crates/hangar-boot`), sem processo Python. Travada,
    limite e queda são avisados pelo Rust (`push/watch.rs`); a retomada dos loops ativos na subida
    também é só do Rust (`loops/watch.rs`). O systemd religa e vigia pelo `WatchdogSec`.
  - `backend/app/`, hooks Python e a `python/` do pacote: nada; foram apagados. O `backend/` guarda
    só `tests/fixtures/` (casos dos testes Rust) e `peers.json.example`. Instaladores, passos de
    atualização e lançadores não chamam Python; a versão antiga, na volta da atualização, sobe pelo
    Python do pacote dela.
- **Qual conversa é a da sessão é o Rust que decide** (`locate.rs`, a descoberta da lista), e a
  troca de transcript só vale lida duas vezes seguidas; provider, modo do Codex ou outra vida da
  sessão trocam na hora. Com o chat ao vivo aberto, o `/history` segue o transcript que o hub
  confirmou. A reabertura em erro também é do Rust
  (`RuntimeRegistry::request_reopen`), sem pedir ao Python. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#a-conversa-da-sessão-é-escolhida-pelo-rust-e-a-troca-espera-duas-leituras).
- **A porta 8765 é do `hangar-server` (Rust), sem Python atrás.**
  O Rust atende `/history` e `/events` de Claude/Codex, `/api/costs`, `/api/uso`, `/api/cotacao`, o
  custo de sessão Codex, a busca (`/api/search`, com o índice das conversas), o Perguntar
  (`/api/ask-history`) e o Arquivo (`/api/archive*`) com o token do dono, e o terminal real do dono (só pelo
  `?token=`, sem conferir Origin). Custos e uso têm índice próprio
  (`custos-rust.sqlite3`) no cache local; a faixa `stats` do chat também é do Rust. Contas
  Claude/Codex e cotas são só do Rust. Anexos, o `/transcribe` da sessão, a saída ao vivo de
  ferramenta (`bash-output`, `tool-progress`) e a imagem colada no terminal são só do Rust, com a
  sessão tirada da lista dele. Imagens de conversa transferida (`transfer:`)
  também são lidas no Rust, com conferência do snapshot e do vínculo da thread. Evidência em
  [accounts-uploads-rust.md](docs/decisoes/accounts-uploads-rust.md#anexos). Caminho sem handler
  leva 404 do Rust. A 8766 e a 8768 são do Rust. Quem sobe e religa o servidor é o gerenciador do
  sistema (systemd nunca desiste, com espera crescente até 10 min e `WatchdogSec`; tarefa do Windows
  com reinício em falha), pelo `hangar-launcher launch backend`. Formato de `ChatEvent`, ids de
  evento e contrato da porta privada sobem `INTERNAL_PROTOCOL`.
  Medidas e motivo em [plataforma.md](docs/decisoes/plataforma.md#hangar-server-a-porta-pública-em-rust-o-python-atrás).
  Índice, paridade e medidas de custos em [plataforma.md](docs/decisoes/plataforma.md#custos-e-uso-no-hangar-server).
- **As escritas do dono em sessão Claude e Codex, com e sem terminal, são do Rust.** `/input`
  (`/clear` incluído: o ator do terminal o conduz), `/steer`, `/interrupt`, `/keys`, `/select`,
  `/select/submit`, `/term-input`, `/answer`, o descarte da fila, o painel da fila (`PATCH` e
  `DELETE queue/<id>`, este com `?only_waiting`, `POST queue/reorder` e `POST queue/<id>/steer`) e
  os controles do Codex são decididos no `hangar-server` (`session_write/table.rs`). O `/input` e o
  `/api/broadcast` para nome sem entrada no Rust também são dele (`session_write/unowned.rs`): Codex
  rodando direto no tmux é digitado com prova, só com o campo vazio e pronto (senão 409
  `codex_composer_busy` ou `codex_menu_open`, sem fila); shell ou programa desconhecido, 400 na
  hora; nome inexistente, 404. `model-effort` fora do Claude é 409 `erro_model_effort_so_claude`.
  As outras rotas sem entrada no Rust levam o 404 do Rust. Entrada doente é 503
  `runtime_unhealthy`, corpo fora de forma é 422 `erro_corpo_invalido`, nunca repasse. Sessão sem
  terminal religando ao mesmo cano vivo não é entrada doente: a escrita vai ao ator e espera na
  fila até religar. Cada sessão
  tem uma porta de entrada no Rust: o Python a fecha antes de congelar ou transferir a sessão
  (renomear, trocar de conta) e a reabre depois; fechada pela troca de conversa, recusa na hora
  (409), fechada por congelamento curto, a escrita espera. A saúde diz o que o Rust atende em
  `owns` (`table::owned_modes`). O convidado (8766) é atendido pelos mesmos handlers do Rust; o
  Python não tem mais `input`, `broadcast`, `history`, `btw` nem as rotas de mod. Contrato e motivo em
  [plataforma.md](docs/decisoes/plataforma.md#escritas-do-claude-no-hangar-server) e
  [fronteira](docs/decisoes/plataforma.md#perguntas-permissões-e-ciclo-de-vida-no-rust-fronteira-com-o-python).
- **Pergunta, permissão e menu exibidos levam `interaction_id`, e a resposta devolve o do cartão
  em que a pessoa agiu.** `/select`, `/select/submit` e `/answer` sem ID recebem 409
  `erro_interacao_sem_identidade`; ID de pergunta trocada ou de outra vida, 409
  `erro_interacao_desatualizada`; vínculo ilegível, 503 `erro_interacao_indisponivel`. Nunca
  associar a resposta à pergunta atual: cliente antigo sem ID é recusado de propósito. O ID vem do
  que foi publicado (`StateEvent`, `AskQuestion`, linha da lista), nunca buscado depois do clique.
  Codex com terminal não informa quem resolveu: a resposta escrita sai 409
  `erro_sem_confirmacao_resposta` e o cartão fecha no `serverRequest/resolved`, sem "permitido" ou
  "negado por você".
- **Abrir, reabrir, retomar e restaurar sessão é do Rust, por um lançador só.** Toda origem (telas,
  voz, `hangar-send`, MCP, `orq`, outro servidor, `claude`/`codex`/`pi`/`omp`/`kimi` digitados no
  terminal) manda um `SessionOpenRequest`; `resolve_open()`, em `hangar-session-open-policy`,
  decide conta, modo, modelo, plugin e com/sem terminal. O servidor fornece os fatos, reserva
  o nome e grava o `SessionSpec` em `~/.hangar/session-specs/<chave>.json`. Modelo, esforço e
  permissão omitidos vêm do padrão
  salvo no servidor (`~/.hangar/session-defaults.json`), que vence a criadora; `inherit: true` traz
  a permissão dela; convidado não recebe. Reabrir é `reopen_session(spec ⊕ SessionChange)`;
  retomar do Arquivo e `/resume` passam pelas mesmas guardas da criação. Com o servidor fora, o
  comando de terminal `hangar-server open` abre igual e o servidor adota depois; `-p`, pipe,
  `--resume` explícito, subcomando e flag desconhecida seguem com o CLI cru. Depois de reboot ou
  queda do tmux o Rust restaura as sessões com terminal pelo spec (`~/.hangar/session-restore.json`,
  comando no `new-session`, nunca digitado no shell); o tmux-resurrect pula as sessões do Hangar.
  Servidor tmux da fotografia ainda vivo nunca ganha outro por cima (sem socket, `SIGUSR1` o faz
  recriá-lo), e a conversa presa num agente vivo não ganha um segundo processo pelo `--resume`;
  a lista não escolhe entre dois registros nativos vivos da mesma conversa. [Motivo](docs/decisoes/plataforma.md#servidor-tmux-antigo-vivo-não-ganha-outro-por-cima-27112026).
  Sessão que bate o limite de uso troca de conta ou de agente sozinha nos quatro harnesses (Claude,
  Antigravity, Codex e Kimi): a configuração e a decisão pura moram em `hangar-limit-switch`
  (`~/.hangar/limit-switch.json`), expostas em `/api/limit-switch/config` (somente dono, fora da porta
  8766). A política tenta primeiro outra conta com folga no mesmo harness e, sem ela (com
  `allow_cross_harness` ligado), segue a ordem configurável (padrão `Claude → Antigravity → Codex →
  Kimi`), transferindo na mesma sessão com dossiê sem ferramentas e consultando a cota do Antigravity
  da conta padrão sob demanda via `refresh_agy_accounts` antes de decidir. Login recusado
  segue o mesmo vigia: com login no disco reabre uma vez na mesma conta; recusou de novo ou o login
  sumiu, vai à conta logada de mais folga; sem nenhuma, avisa `limit_switch_login_lost`. Não há lançador
  Python. Decisões e medições em
  [plataforma.md](docs/decisoes/plataforma.md#abertura-de-sessão-única-no-rust) e
  [harnesses.md](docs/decisoes/harnesses.md#troca-automática-e-transferência-universal-entre-os-quatro-harnesses-02122026).
- **Padrão de abertura é do servidor; cliente só manda o que a pessoa escolheu naquela tela.**
  Opção nova de abertura entra no `SessionOpenRequest` como `Option` (omitido = padrão do
  servidor), com o padrão gravado no servidor (`session-defaults.json`, ou `session-options.json`
  para as opções da tela Beta) e aplicado no `resolve_open()`; nunca numa preferência do cliente
  (`appearance.json`, armazenamento do aparelho) posta no corpo. Todo campo do pedido está na
  tabela do crate `hangar-session-open-fields` e é dito pelo `hangar-send --new` e pelo MCP
  `new_session`. Travas: `every_open_field_is_said_by_the_cli_and_the_mcp_or_is_only_of_the_server`
  e `a_field_with_a_server_default_keeps_the_explicit_value` (`session_open/tests.rs`),
  `new_session_says_every_open_field` (`mcp/tools.rs`), `new_says_every_open_field`
  (`hangar-send/tests/open_fields.rs`) e `the_open_body_does_not_depend_on_what_this_computer_saved`
  (`desktop-native/src/app/create/default_tests.rs`). Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#padrão-de-abertura-é-do-servidor-22112026).
- **Continuar em outra máquina: duas fases, nunca as duas vivas.** O crate `hangar-machine-move` faz o pacote
  do git (bundle com retratos do índice e da pasta, origem intocada) e o registro; `machine_move/` no servidor
  conduz A e B. Fase gravada antes de cada chamada à outra máquina, rotas de B repetíveis pelo id, a trava
  (`machine_move/guard.rs`) barra todo caminho que revive a sessão em A até B confirmar, B mudo nunca vale
  como desfeito. B importa só em worktree nova e desfaz só o que criou. Grupo vai junto pelo `Move` da dona.
  [Decisão](docs/decisoes/plataforma.md#continuar-a-sessão-em-outra-máquina-06122026).
- **Balanceamento: a máquina da sessão nova é escolhida pelo servidor, só com `machine: "auto"`.**
  Passo antes do `decide()` no `POST /api/sessions` (`placement/`), com o `choose` puro no crate
  `hangar-placement`; nunca no `resolve_open()`. A tela pede `/api/placement/suggest` (sem efeito) e
  cria na máquina marcada; MCP e `hangar-send` sem máquina mandam `auto`. Não balanceia convidado,
  reserva, campo só daqui nem orquestração (criadora em grupo `orq` ou que conduz execução viva).
  Mesma raiz git de sessão aberta e trabalho não publicado ficam; regras do dono vencem a carga;
  limite, não pontuação. O id da máquina é o `CP_SERVER_ID` que ela informa nos fatos. O pedido
  encaminhado vai com `machine` fixada e a herança só da criadora, lida aqui sem a resolução da abertura.
  Prazos: fatos 2 s, abertura lá 150 s, clone 660 s, cliente (MCP, `hangar-send` com máquina) 900 s. Regras em
  `~/.hangar/placement.json`, gravadas pela tela em todas as máquinas.
  [Decisão](docs/decisoes/plataforma.md#balanceamento-de-sessões-entre-máquinas-27112026).
- **Trocar o nome da sessão é do Rust (`session_rename/`), com desfazer.** Tudo que recusa vem antes
  do primeiro efeito; a troca segura a reserva do nome novo e as portas dos dois nomes; a sessão viva
  fecha sem matar e reabre no nome novo na mesma geração; falha no meio desfaz e diz o que não voltou.
  O Python só repassa (convidado com conta). Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#trocar-o-nome-da-sessão-é-do-rust-23102026).
- **Nova conversa do Claude sem terminal usa uma reserva pré-aquecida** (`crates/hangar-server/src/prewarm/`):
  com a tela aberta o cliente pede `PUT /api/sessions/prewarm` e o create leva `prewarm`. A reserva
  nasce pelo mesmo lançador, sem sidecar até a adoção, com chave, id e nome definitivos; adota só
  com impressão, nome, conta, `config_marca` e pasta iguais, senão descarta e abre frio. Falha não
  vai à tela. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#reserva-pré-aquecida-da-nova-conversa-do-claude-22102026).
- **Sessão oculta e parada além do prazo adormece; ler não acorda, escrever acorda onde estava.**
  A vigia `session_sleep/` só pré-seleciona; o `sleep_*` do `RuntimeRegistry` reconfere sob a porta
  fechada e desiste calado. A marca `asleep` mora no sidecar sem terminal e o spec segue com a
  superfície de antes: acorda com terminal se tinha, também na subida do Rust. Um acordar por vez
  (`waking` + `rewake`), texto pela fila durável. O Codex com terminal acorda com a permissão menor
  entre rollout e sidecar e só adormece sem ninguém ligado depois da última rodada. Claude sem
  terminal segue no estacionamento de 65 min. O cliente só manda `sleep` a servidor cujo `GET` o
  trouxe. Evidência e limites em
  [plataforma.md](docs/decisoes/plataforma.md#sessão-oculta-adormece-e-acorda-onde-estava-03112026).
- **Perguntas, permissões e ciclo de vida da sessão aberta são do Rust.** Rust: plugin do Claude (`/api/plugin/*`, `plugin::Store`), fatos e entrega, modos de
  permissão (sondagem, troca, memória), Codex e Claude com terminal adotados (o Claude pela
  `CP_SESSION_KEY` do pane, que o vínculo do Python também usa), pane morto, fechamento, `/clear`,
  troca de conversa e sidecar, e toda reabertura pelo spec (`claude_reopen.rs`, `codex_relaunch`):
  terminal↔sem terminal, `/recarregar`, `/conta` com a conta ChatGPT fixa, o modelo e o Fast dela, e
  o bypass; o modo vem do spec e do observado, nunca do rodapé lido na hora. A transferência
  Claude→Codex (`/conta` com `credential_id`) também é do Rust: conversão e registro em
  `hangar-conversation-transfer`, importação em `hangar-codex-transfer`, ciclo de vida no servidor.
  A origem só é substituída depois da persistência integral, e falha restaura o Claude; não há
  motor nem ponte Python da transferência. Todo `DELETE`, do dono e do convidado que alcança a
  sessão (`caller.can`), fecha inteiro no Rust, pelo nome quando não há entrada
  (`runtime/close_name.rs`), com `then`, nome fechado, grupo, convites, atalhos e cofre; o Python
  não recebe nada. Processo que sobrevive é 500 `session_kill_unconfirmed`, com fila, sidecar e
  convite intactos. Quem um handler viu por `routes::gate` ou `routes::who` que não é o dono nunca chega ao Python:
  o `pass` responde o 401 contado (429 bloqueado) ou o 403 do convidado com login. Python:
  autorização das portas dele. Responsabilidade migrada nunca volta ao Python: Rust indisponível
  é erro visível. Modo de permissão gravado desconhecido é
  recusado; ausente é o padrão da abertura.
- **Tempo da sessão parada vem da conversa, não do mtime do transcript.** Com `idle`, `last_activity`
  sai do `ReplyCache` (último evento da conversa); o mtime anda sozinho e impediria ocultar e
  adormecer. O mtime segue como chave dos caches. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#tempo-da-sessão-parada-vem-da-conversa-não-do-mtime-05112026).
- **A lista do dono é do Rust; o estado vem dos atores em processo.** `GET /api/sessions` e
  `/api/sessions/events` do dono saem do `ListHub` (`list/hub.rs`): um produtor por servidor,
  ligado enquanto houver lista aberta ou assinatura interna (filha ligada; continuar sozinho com sessão
  Claude com terminal ativa há pouco ou à espera da rede), tique de 1,5 s, JSON só quando a assinatura muda; cada
  conexão só lê o publicado. Escrita nas pastas de estado das contas (marcador, registro nativo,
  pergunta aberta) reclassifica só a sessão afetada sobre a última rodada boa, juntada em 150 ms;
  observador que falha vai ao diário e o tique continua valendo. Pi/omp/Kimi usam o estado
  dos atores com identidade da vida e conversa; transferências, `orq`,
  acesso de convidado, atalhos e problema do Claude sem terminal a ponte lê do disco
  (`list/local_*.rs`); sessão sem terminal e Codex com terminal adotado, do
  `RuntimeRegistry`; pergunta segurada e presença do app no Claude, do `plugin::Store`. Falha
  nunca vira lista vazia nem a do Python: 503 com código no `GET`, `list_error` com código no SSE,
  `problema` interno na linha quando só os fatos caíram (a saída o tira e o registra no diário).
  Medidas em [plataforma.md](docs/decisoes/plataforma.md#lista-do-dono-no-hangar-server).
- **Os grupos são só do Rust; o Python não tem lógica de grupo.** Sidecars, fusão, contrato,
  texto do protocolo e a varredura de membro morto (ausência por tempo, lista sem fatos não varre)
  moram em `groups/`. O Python só lê o arquivo de grupo; não há ponte de grupos. Sem pastas de grupo,
  as rotas respondem 503 `erro_grupo_indisponivel` (`detalhe: groups_bridge_off`). Motivo em
  [plataforma.md](docs/decisoes/plataforma.md#grupos-o-rust-grava).
- **Grupo entre máquinas do dono: uma dona, um `gid`, fila em disco.** Parear com
  `servidor::sessao` junta as máquinas do `peers.json` num grupo só; a máquina dona guarda o
  registro (`.hangar-pair/groups/<gid>.json`) e o contrato, e entrada, saída, troca de nome, aviso
  e contrato passam por ela. Saída e troca de nome vão por `groups/outbox.json` e esperam a
  máquina voltar; aviso de grupo não espera (`pulados`). Rede, 503 `groups_need_rust_server`,
  409 `busy`, 429, 401 e 408 tentam de novo; outro 4xx com código é recusa. Membro de fora só
  alcança a máquina do par; par 1:1 antigo vira grupo sozinho. Sem rede sob o lock de grupo.
  Evidência em [plataforma.md](docs/decisoes/plataforma.md#grupo-entre-máquinas-do-dono-uma-dona-um-gid-e-fila-em-disco-20102026).
- **Sessão filha ligada: `link` na abertura, vínculo no arquivo de grupo da filha.** Só o dono liga
  (`erro_link_convidado`), a criadora é desta máquina (`erro_link_remoto`), nunca em grupo `orq`. A
  filha pode abrir noutra máquina (`servidor::nome`, `machine`): a ligação é feita daqui, e o vínculo
  vai pela federação (`GroupRecord.links`, `linked_by = "<id A>::pai"` no sidecar da filha lá). O
  vínculo vale só com o pai entre os `peers`; o pai sair o apaga, pela fila do grupo quando é de outra
  máquina. Ligar não injeta protocolo de grupo, nem no `SessionStart`: a filha desta máquina recebe uma
  linha curta no começo do `initial_prompt` (sem ele, nada). `interrupt` (MCP) só alcança filha ligada
  a quem chama; a de outra máquina, por `POST /api/sessions/{name}/linked-interrupt`, que confere
  `linked_parent` lá. `child_status` e `child_answer` (MCP) só alcançam filha ligada desta máquina. A
  resposta final de turno pedido pelo pai volta sozinha como `[de: <filha>]` (de outra máquina,
  `[de: <id B>::filha]`, pela rede, com a mesma fila de 2 h; só Claude e Codex), por uma assinatura
  interna da lista que não conta como app aberto; sem esperar bloqueante. A pergunta
  (`AskUserQuestion`) da filha desta máquina chega ao pai uma vez por `interaction_id` e é respondida
  por `child_answer` (sem a tool no catálogo, por `hangar-send --responder`, que chama a mesma função pela rota
  `POST /api/sessions/{name}/child-answer` do roteador do MCP); a mesma chamada avisada de novo com outro ID
  diz que é a pergunta de antes; menu e permissão só avisam. Respondida pelo dono na filha, o pai sabe pela chamada
  (`tool_use_id`), com o resultado dela no transcript: a pergunta de repasse dele com `metadata.source`
  `hangar-child:<chamada>` é respondida pelo servidor quando a rota aceita texto livre (sem terminal ou pelo
  plugin); múltipla escolha pelas teclas do terminal, ou sem a marca, recebe um recado. Parar (botão e tool `interrupt`) para só a sessão,
  nunca as filhas. Fechar o pai com filhas abertas pergunta antes se fecha também as filhas; fechar só
  o pai, pelo dono e com a morte confirmada, interrompe as filhas (pelo convidado, não) e as mantém
  abertas; toda saída do grupo grava `orphaned_from` nelas. Pai com filha ligada noutra máquina não
  adormece. Os clientes calculam a linha "N subagentes" da lista. Motivo em
  [plataforma.md](docs/decisoes/plataforma.md#sessão-filha-ligada-a-quem-a-abriu) e
  [plataforma.md](docs/decisoes/plataforma.md#filhas-ligadas-pergunta-ao-pai-parar-só-na-sessão-e-pai-que-fecha-27112026).
- **A porta privada de loopback do Rust mora no mesmo processo**, anunciada na saúde somente como
  endereço; o segredo é gerado na subida e nunca sai dele. O pane é lido da tela-sombra do
  `TerminalPool` (`hangar-terminal-shadow`, alimentada pelo `%output` do observador `-C`), com
  `capture-pane` só quando ela não pode responder: quem lê o pane de Claude com terminal para o
  estado ao vivo é o `Monitor` (abaixo; modo de permissão, entrega e captura avulsa do push também
  são do Rust); o Python não observa pane para estado nem prévia. Pi, omp e Kimi compartilham a captura
  e o estado temporal no ator Rust; Codex conserva estado e prévia nativos. `/clear` ou troca do filho
  descartam leituras antigas; sidecar Claude vazio continua sendo uma resposta; erro de captura
  vira `problema` registrado no diário e no log (não chega à tela), nunca leitura Python.
  Evidência em [plataforma.md](docs/decisoes/plataforma.md#observação-terminal-rust-erro-visível-sem-captura-python).
- **Estado ao vivo de Claude com terminal é do `Monitor` do Rust, em qualquer porta.** Um por hub (`side.rs`), nascido com o primeiro assinante: o `/events` do dono
  ou o canal privado `/__hangar_server/state/{name}/events`. Ele publica `state`, `preview`, `ask_question` e `suggest` pelo retrato do hub, com o
  `interaction_id` da pergunta ou permissão em aberto, e drena a fila direto no `RuntimeRegistry`
  (`LiveSources::deliverable`); o Python não tem monitor de estado nem de prévia. Captura em processo
  (`-C`; psmux avulso no Windows), fatos do plugin lidos do `plugin::Store` do Rust; leitura que
  não vem é `problema=state_facts_unavailable`, nunca estado inventado, e esse código vai ao diário
  e ao log, não à tela (portão de saída, regra "Aviso na tela só para ação que falhou"). O `Sources` não tem método com corpo
  padrão: fonte que esquece um não compila. A lista lê o último `state` do `Monitor` vivo
  (`state/published.rs`) e não captura o pane dessa sessão.
  Codex (`info.headless`), Claude (provider `ClaudeHeadless`) sem terminal e Codex com terminal
  cujo ator é do Rust (`codex_terminal_owned` em `side.rs`) têm no lugar do `Monitor` o feed do runtime
  (`state/runtime_feed.rs`): o ator escreve vista, erro e prévia num canal em processo
  (`RuntimeRegistry::live`), fora do `/runtime/events`, e o feed publica os seis eventos (os quatro
  mais `pensamento`/`ferramenta`) coalescidos em 150 ms; o Python não os produz nem os repassa. No
  Claude a sugestão sai do `plugin::Store`, e a sessão parada mostra o estado
  estacionado (linha de status, modo de permissão, `dead` sem sidecar nem troca), tudo no Rust; o
  Python não os produz em nenhum modo. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#estado-do-claude-sem-terminal-no-feed-do-runtime).
- **A fila durável ao vivo do chat é do hub do Rust, em qualquer porta.**
  Estado, persistência, lotes e recibos estão no `hangar-runtime-queue`. O servidor fornece a
  telemetria de entrega, chamada depois da gravação durável.
  Um produtor por hub e por geração (`queue_feed.rs`) lê a projeção da fila e publica
  `message`/`queue_confirmed` pelo retrato; o login de convidado lê o mesmo hub no Rust. A
  baixa da fila do Codex sem terminal é pedida pelo hub ao ator, em processo. Contrato e diferenças em
  [plataforma.md](docs/decisoes/plataforma.md#fila-durável-ao-vivo-no-hub-do-rust).
- **Só o Rust lê o arquivo de estado da fila (`runtime/<chave>.json`).** No Windows a leitura de
  fora no meio da troca do Rust falha e faz a troca falhar. O que precisava dele é do Rust
  (`patch_meta`/`clear_cano` do Claude, `native_message`, recibos na caixa do Rust). O sidecar do
  Claude é gravado só pelo Rust, sob a trava `<nome>.lock`; leitura de sidecar passa por
  `hangar_core::fs::read_replaced`, que no Windows espera a troca em andamento. Evidência em
  [plataforma.md](docs/decisoes/plataforma.md#o-python-fora-do-arquivo-de-estado-da-fila).

## tmux + Claude Code truecolor

Preserve `COLORTERM=truecolor` e `CLAUDE_CODE_TMUX_TRUECOLOR=1` antes de iniciar o Claude;
`settings.json` não basta. Ao alterar wrappers/tmux ou diagnosticar cores, consulte
[`docs/tmux-truecolor-setup.md`](docs/tmux-truecolor-setup.md) e
[`docs/tmux.conf.example`](docs/tmux.conf.example).

## Agent skills

### Issue tracker

Markdown versionado, não GitHub Issues: spec em `docs/superpowers/specs/`, tickets como Tasks de um
plano em `docs/superpowers/plans/` — que é de onde `crates/hangar-server/src/list/plan.rs` lê a barra
de progresso e de onde `skills/orquestrar` recorta a Task do executor. O formato de `### Task N:`
e `- [ ] **Step N: …**` é casado por regex e não é livre. Ver
[`docs/agents/issue-tracker.md`](docs/agents/issue-tracker.md).

### Triage labels

Os cinco papéis canônicos (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`,
`wontfix`), escritos como linha `Status:` no corpo da Task — não há sistema de labels aqui. Ver
[`docs/agents/triage-labels.md`](docs/agents/triage-labels.md).

### Domain docs

Contexto único, mas **sem** `CONTEXT.md` e **sem** `docs/adr/`: o vocabulário e as decisões medidas
vivem neste `CLAUDE.md`, e decisão nova entra aqui, no mesmo formato. Inclui o glossário dos quatro
termos que se confundem (servidor · peer · conta · motor). Ver
[`docs/agents/domain.md`](docs/agents/domain.md).
