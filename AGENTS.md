# Hangar

Drive live Claude Code, Codex, Pi, omp, Kimi, Antigravity, and OpenCode sessions from your phone over LAN/VPN. Terminal
sessions run in `tmux`; Claude and Codex can instead run as Hangar-managed headless processes.
Single-user, LAN/VPN-only by design. Server: Rust `hangar-server` (`crates/`); `backend/` keeps only test
fixtures (`backend/tests/fixtures/`) and `peers.json.example`; no Python runs in the server. Clients: Rust desktop (`desktop-native/`) and Expo phone app (`mobile/`); there is no web screen.

- **Architecture + run guide:** [`README.md`](README.md). **Server routes:** [`docs/server-api.md`](docs/server-api.md).
- **End-user / setup guide** (pairing, Tailscale, every feature): [`docs/USAGE.md`](docs/USAGE.md).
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
  servidor com conta Codex ou, escolhido o Google, com o `agy` logado**, sem interruptor; o microfone só abre
  quando a pessoa liga a chamada. Uma chamada por
  servidor, só do dono (`/api/voice`); no Codex, o áudio fica no
  aparelho. Clientes: nativo (`desktop-native/src/voice/`) e celular
  (`mobile/src/features/voice/`). Contrato: "Regras vigentes" de
  [`docs/decisoes/harnesses.md`](docs/decisoes/harnesses.md).
- `crates/hangar-runtime/src/runtime/other_terminal/` — atores Pi, omp e Kimi: identidade da vida,
  estado, prévia, perguntas, fila, entrada, fechamento e troca de nome. Os leitores estruturados
  ficam em `hangar-transcript`; hooks e guarda do Kimi/Pi são comandos Rust em `provider_hooks/`.
- O SSE do chat (`/events`) é do hub do Rust (`crates/hangar-runtime/src/side.rs`, uma fonte por
  chave, não uma por conexão). O diário de uso (`/api/diag`, `/api/diag/arquivo`) é do Rust
  (`crates/hangar-usage-diary`).
- Partida: o systemd, a tarefa do Windows ou o launchd chamam o `hangar-launcher launch backend`, que
  abre o `hangar-server` da versão em uso (`boot: direct` no manifesto); a configuração vem do `.env`
  (`crates/hangar-boot`). Versão sem esse campo (volta da atualização) ainda sobe pelo Python dela.
- `crates/hangar-server/src/commands/` — catálogo de comandos do Claude, sonda compartilhada e
  filtro em processo; o Python não atende essas rotas.
- `site/` — landing page de `hangar.dev.br` (HTML estático em PT/EN gerado por `site/build.py`,
  publicado no Cloudflare Pages); vídeos do app gravados por `site/tools/record/`. Ver `site/README.md`.

## Dev commands

Requirements: `tmux`, `claude` (Claude Code), a current `codex` CLI with `--remote`,
`python3` (standard library only, for `scripts/`), Node 20+. Optional, one per provider you use:
`pi`, `omp` (oh-my-pi), `kimi`.
O TypeScript usa **npm** (`package-lock.json`).

**Instalação seletiva:** `npm ci --workspace=@hangar/core`, inclusive no CI. `frontend/` é um workspace sem código, para
servidor antigo: [não o apague](docs/decisoes/frontend.md#a-tela-web-foi-removida-25122026). `mobile/` continua nos workspaces da raiz para o EAS incluir o core.
Para trabalhar no app, use `npm install` em `mobile/`, que tem lockfile próprio; preserve os
caminhos de workspace no Metro e `react-dom` dos testes na versão de `react`.
**Build do app no EAS gasta cota mensal:** antes de `eas build`, siga [quando gerar um build](mobile/README.md#quando-gerar-um-build-cota-do-eas); mudança só de JS vai por OTA.
Ao alterar instalação ou empacotamento, consulte a [evidência em instalacao.md](docs/decisoes/instalacao.md#instalação-seletiva-dos-workspaces).

```bash
# Conferência: a do que mudou, uma vez, no fim
scripts/cargo-pinned check -p <crate>      # crates/; em agente, o hangar-server só uma vez por push e sem --tests (a trava recusa)
scripts/cargo-pinned check --manifest-path ../desktop-native/Cargo.toml
npm run check -w @hangar/core               # tipos do core
npm run check:app                          # Expo; core ou messages/: `npm run check` na raiz, que cobre os dois
scripts/check-pr-locally --body-file <f>   # antes do gh pr create: as travas de diff do portão e a descrição (--pr N lê pelo gh)

# Testes: uma vez, antes do push, só os dos arquivos mexidos (regra abaixo)
scripts/cargo-pinned test -p <crate> -- <filtro> # compila na trava e roda os testes depois de soltá-la, cada executável com prazo HANGAR_TEST_TIMEOUT (padrão 20m)
(cd packages/core && npx vitest run src/x.test.ts)   # ou (cd mobile && …)

# Só com pedido do dono (regra abaixo)
# Server — binds http://127.0.0.1:8765 (set CP_LAN_BIND_IP to a LAN IP for phone access)
CP_AUTH_TOKEN=$(openssl rand -hex 24) CP_LAN_BIND_IP=127.0.0.1 ./scripts/hangar-server-command
node --test scripts/test-omp-extensions.mjs # provas das extensões OMP em Node (sem Python)
scripts/cargo-pinned build -p hangar-server   # um build por vez na máquina, jobs pela memória livre com o hangar_server em fila, cache entre worktrees; fixa o binário em crates/target da worktree
scripts/verificar-local                    # só o ligado aos arquivos mudados; --completo: o que o CI rodaria (Linux + VM Windows)
scripts/verificar-local --passos rust      # repete só um passo (o que já passou nesta árvore fica gravado)
./scripts/test-wrappers.sh                 # claude-engine (bash/zsh/fish) against a fake `claude`, no tmux
node scripts/test-pi-hangar-state.mjs          # hangar-state.ts: fork de subagente do Pi não rouba o pane
```

**Na máquina do dono** ([motivo](docs/decisoes/instalacao.md#build-e-teste-na-máquina-do-dono-21122026)):

- **Testes: uma vez, antes do push, num comando só, os dos arquivos que a entrega mexeu.** Falhou → corrija e
  repita só o que falhou. Antes disso, teste só para reproduzir defeito relatado ou a pedido.
- **Só com autorização dele na conversa** (pedido, opção escolhida que fala em compilar ou "pode" à pergunta; vale 12 h
  ou até ele recusar, sem exigir palavra exata): suíte inteira, de crate ou de pacote, `scripts/verificar-local`,
  build e subir servidor ou app. Etapa de outra regra ou skill que compile ou abra o app (novidade, galeria,
  atualização real) continua devida, mas espera o pedido. Pedido ver funcionando: a prova é o uso real (abrir a
  tela, clicar, rodar o fluxo). Pedido o completo: `npm run check` na raiz e `vitest` inteiro.
- **Build de prova: o de desenvolvimento** (sem `--release`). Release pede motivo forte, como medir desempenho, e
  aviso ao dono antes de compilar.
- **Subagente nunca compila nem testa.**

**Quem trava o PR é o CI (`merge-gate`), não a máquina**; o push não é bloqueado aqui, e os testes acima
continuam devidos. O PR leva `## Revisão local` na
descrição e diz o que foi conferido e o que ficou sem prova, inclusive o que o CI dele não roda: Rust e PowerShell
no Windows e os `scripts/test-*` fora dos workflows. Regra que a máquina confere ganha trava no portão; a que pede
julgamento é checagem do CodeRabbit (`.coderabbit.yaml`), que só avisa. A marca `HANGAR_<REGRA>_AUTORIZADO: <motivo>`
só entra num commit com a autorização dita pelo dono. Portão ou job do CI vermelho, mudança no próprio portão ou
`verificar-local` pedido: leia `merge-gate`, `CI` e `verificar-local` em
[Regras vigentes](docs/decisoes/instalacao.md#regras-vigentes).

**Esperar o CI, sempre em segundo plano e nunca em laço de `sleep`:** PR acompanhado, a skill `pr-review-auto`
(Monitor com `pr_watch.py`); fora dela, `gh pr checks <N> --watch --fail-fast`, com os checks já criados ("no checks reported" não é falha); run avulso,
`gh run watch <id> --exit-status --interval 10`. [Motivo](docs/decisoes/instalacao.md#espera-do-ci-sem-laço-de-sleep-25122026).

Claude sessions with a terminal must run as `claude --session-id <uuid>` **inside tmux** —
`scripts/install-claude-wrapper.sh` sets this up. Headless Claude/Codex sessions are created by the
app or `hangar-send --new ... --headless` and are discovered from their durable sidecars.
The same installer also wraps interactive `codex`: it calls the local backend through `scripts/hangar-codex`,
creates a managed Codex app-server/TUI pair, and attaches the caller to that tmux session. Codex
subcommands/advanced flags remain raw; `command codex` is the explicit bypass.

## Sessões-irmãs (hangar-send) + pareamento

`scripts/hangar-send`, grupos entre máquinas, par noutro motor, a skill `orquestrar` e o que rodar para
instalar ou atualizar numa máquina (`install-hangar-send.sh`, `install-claude-wrapper.sh`):
[`docs/sessoes-irmas.md`](docs/sessoes-irmas.md).

## Regras

Cada marcador é **a regra**. As que todo trabalho no repositório precisa ficam aqui; as de uma área
ficam na seção "Regras vigentes" de `docs/decisoes/<área>.md`, e aqui fica o gatilho de leitura. A
medição que sustenta cada regra — data, versão de CLI, o bug que ela evitou, o número que a provou —
está no mesmo arquivo de decisões, na entrada de mesmo título. **Antes de contrariar uma regra, leia a
entrada dela**: quase todas custaram um bug caro, e o arquivo de decisões diz qual.

Decisão nova entra assim: a regra em "Regras vigentes" da área (aqui só quando todo trabalho precisa
dela), a medição em `docs/decisoes/<assunto>.md`. Este arquivo é o único que Claude Code, Codex, Kimi
e Antigravity leem todos, e fica em até 24.000 bytes: o Antigravity ignora o que passa disso, e o
`scripts/check-rules.py` barra o PR que o faz crescer além
([motivo](docs/decisoes/plataforma.md#instruções-do-repositório-no-agentsmd-08122026)). Mecanismo que
deixou de existir vai para [`docs/decisoes/superado.md`](docs/decisoes/superado.md) — fica
registrado, fora do caminho de leitura, para não competir com o que vale hoje.

### Frontend — telas, CSS, i18n → [`docs/decisoes/frontend.md`](docs/decisoes/frontend.md)

- **Duas interfaces: desktop nativo (`desktop-native/`, Rust) e app do celular (`mobile/`, Expo).**
  Tela é por interface, escrita duas vezes; a lógica TypeScript mora em `packages/core`. A tela web foi
  [removida](docs/decisoes/frontend.md#a-tela-web-foi-removida-25122026): nenhum texto manda abrir o Hangar no navegador. O check
  completo do TypeScript é `npm run check` **na raiz**.
- **Melhoria visual ou recurso que o usuário vê entra no desktop nativo (`desktop-native/`) e no
  app Expo (`mobile/`), quando faz sentido nos dois.** O nativo costuma estar à frente e é a
  referência de comportamento. Quem implementa num cliente leva ao outro no mesmo trabalho ou deixa
  a pendência dita no relato.
- **Todo texto de interface vem de `m.<chave>()`** (Paraglide). `pt.json` e `en.json` no mesmo
  commit. Dado do servidor não vira chave, nem o texto que o Assistente monta nele (mensagens e
  linhas de "O que ele conferiu",
  [motivo](docs/decisoes/frontend.md#o-que-ele-conferiu-é-texto-do-servidor-em-pt-br-17122026)).
  A trava `packages/core/src/i18nGuard.test.ts` só desce. Rótulo de stub/fixture de teste que vive em árvore varrida
  pela trava é identificador (`abrir-term`), nunca frase. O Paraglide compila com `locale-modules`:
  um módulo por mensagem deixava os testes 3 a 4 vezes mais lentos.
  [Medição](docs/decisoes/frontend.md#paraglide-compila-um-módulo-por-idioma-11102026).
- **Mudança visível ou commit `feat` sem novidade barra o portão, e peça nova do nativo ganha dica.**
  `scripts/check-novidade.sh` falha sem arquivo novo em `docs/novidades/` (escape:
  `HANGAR_SEM_NOVIDADE` no próprio commit, só para o que a pessoa não percebe); toda âncora de `tour/anchors.rs` tem passo
  ou dica em `tour/steps.rs` (`every_anchor_has_a_tour_step_or_a_tip`). Quem escreve é a skill
  `hangar-novidade`. [Motivo](docs/decisoes/frontend.md#novidade-barra-o-portão-e-peça-nova-ganha-dica-28112026).
- **Mock de tela nativa é a folha da galeria (`desktop-native/tools/galeria.sh`); HTML só na primeira direção.**
  Prints aprovados ficam em `desktop-native/mocks/<tela>/<estado>.png`; PR que muda tela com mock aprovado traz a folha mock × app.
  [Regra](docs/decisoes/frontend.md#mock-de-tela-nativa-é-a-folha-da-galeria-19122026) · [Guia](desktop-native/tools/galeria.md).

**Antes de mexer numa tela** (`desktop-native/`, `mobile/`, `packages/core`, `messages/`):
**leia em "Regras vigentes" de `docs/decisoes/frontend.md` a parte dela** — [Todas as interfaces](docs/decisoes/frontend.md#todas-as-interfaces)
(lista de sessões, fila, envio, terminal, padrões de criação, i18n, quatro estados), [Desktop nativo](docs/decisoes/frontend.md#desktop-nativo),
[App Expo](docs/decisoes/frontend.md#app-expo), [Navegador embutido](docs/decisoes/frontend.md#navegador-embutido) e [Eventos SSE do chat](docs/decisoes/frontend.md#eventos-sse-do-chat).

### Harnesses — Claude, Codex, Pi, omp, Kimi, Antigravity, OpenCode → [`docs/decisoes/harnesses.md`](docs/decisoes/harnesses.md)

**Antes de mexer em** `crates/hangar-harness-setup/` (hooks, skills, integração do Codex), nas rotas dele em
`crates/hangar-server/src/{harness_setup,codex_setup,config_sync}/`,
`crates/hangar-antigravity/`, `crates/hangar-opencode/`, `crates/hangar-auto-continue/`, `crates/hangar-claude-engine/`,
`crates/hangar-server/src/session_write/limit_switch.rs`, `crates/hangar-limit-switch/`,
`crates/hangar-session-base/` (processos, cano, sidecars e entrada do terminal), `crates/hangar-runtime/` (atores Claude/Codex, lista, abertura,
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

**Antes de mexer em** `install.sh`/`install.ps1`, `scripts/install-*`,
`docs/atualizacoes/`, `VERSION`, na
criação de sessão sob escopo do systemd ou no pacote por versão (`crates/hangar-package`,
`crates/hangar-server/src/update/`, `scripts/montar-pacote.py`, `scripts/migrar-pacote.*`,
`scripts/hangar-server-lookup`, `~/.hangar/config`), no lançador e na subida (`crates/hangar-boot`,
`crates/hangar-server/src/install_root.rs`, `scripts/windows-tasks.ps1`): **leia "Regras vigentes"
de `docs/decisoes/instalacao.md`**. Ali está a atualização real obrigatória antes do merge.

### Plataforma — servidor e recursos → [`docs/decisoes/plataforma.md`](docs/decisoes/plataforma.md)

- **Comentário explica o PORQUÊ, e é curto.** Medição, versão de CLI e data envelhecem: num
  comentário viram afirmação falsa que ninguém revisa. Elas moram em `docs/decisoes/` e na
  mensagem de commit, datadas por construção.
- **Identificador NOVO é em inglês; comentário e texto de tela continuam em português.** Vale
  para função, variável, classe, campo, nome de tool MCP, chave de evento e arquivo novo. O que
  já existe em português FICA: este repositório nasceu assim, e renomear em massa não é tarefa —
  só entra no rename o que você já ia mexer por outro motivo. Nome público que muda (tool, rota,
  evento) leva ponte para o nome antigo enquanto houver sessão viva que o carregou no catálogo,
  e a ponte sai do catálogo para não cobrar contexto de quem abre depois.
- **Nada nasce no Python: o servidor, o pacote e os instaladores não têm Python.** O `backend/app/`
  foi apagado; rota, ponte, poller, integração e qualquer recurso novo vão para o Rust (`crates/`).
  Python só em ferramenta do fluxo git e do CI (`scripts/`, só biblioteca padrão) e no worker que a ferramenta de vídeo roda numa VM do Colab (`site/tools/video/colab/`). Código Python que
  volte ao servidor, ao pacote ou aos instaladores é perguntado ao usuário ANTES de escrever, dizendo
  o que é, por que o Rust sozinho não basta e o que se perde sem ele. Vale para migração, correção e
  subagente (que para e pergunta pela sessão); sem essa autorização é defeito na revisão. O
  `scripts/check-rules.py` barra linha nova em `backend/app` sem `HANGAR_PYTHON_AUTORIZADO`.
- **Revisão de código: o PR nasce pronto para mesclar.** Antes do `gh pr create`, o autor mescla a
  `origin/main`, roda `simplify` e `code-review high` em paralelo sobre o mesmo diff (`origin/main...HEAD`), só para achados (o
  `simplify` aplica sozinho: peça que só relate), e confere as regras deste arquivo e de `docs/decisoes/` que o
  diff toca. Só edita com os dois de volta: junta todas as correções e relê uma vez só o diff delas; nova rodada só se
  a correção mudou o desenho ou a releitura achou defeito. Roda `scripts/check-pr-locally` (as travas de diff do
  portão) e corrige o que falhar. Revisor exigido por hook de push continua igual. PR que muda uma regra muda o texto dela no
  mesmo PR e a lista em `## Regras alteradas` na descrição, com o motivo; a descrição traz
  `## Revisão local` com o commit em que a revisão rodou. Quem barra é o portão do CI (job `description`,
  `scripts/check-local-review.py`), qualquer que seja o agente ou a pessoa que abriu o PR; editar a
  descrição reexecuta o check sem commit novo (`pr-description.yml`). No Claude Code, o hook do
  `gh pr create` avisa antes, recusando a abertura sem a seção ou com trava do diff falhando; o pre-push só avisa. No PR, o app CodeRabbit revisa sozinho (`.coderabbit.yaml`) e o autor trata as conversas dele
  até ficarem resolvidas; PR aberto antes da instalação só com o comentário `@coderabbitai review`. CodeRabbit
  sem cota (check NEUTRAL) ou que pulou o PR por filtro de caminho ou excesso de arquivos (check SKIPPED) não segura o merge: vale a revisão local do head. Quem mescla corrige
  na branch do PR o que achar com razão (conversa do CodeRabbit, CI que falha por causa do PR, conflito
  com a `main`), publica e mescla; só decisão de produto ou de rumo vira comentário para o autor. A CLI local do
  CodeRabbit continua fora deste repositório. [Motivo](docs/decisoes/plataforma.md#o-pr-nasce-pronto-para-mesclar-04122026).

**Antes de mexer no servidor (`crates/`) ou num recurso dele, leia em "Regras vigentes" de
`docs/decisoes/plataforma.md` a parte da área:**

- [Sessões: abrir, listar, estado, escrita e fila](docs/decisoes/plataforma.md#sessões-abrir-listar-estado-escrita-e-fila) — `session_open/`, `list/`, `runtime/`, `session_write/`, `side.rs`, `state/`, sono,
  nome, descrição, porta 8765.
- [Grupos, filhas e orquestração](docs/decisoes/plataforma.md#grupos-filhas-e-orquestração) — `groups/`, `orchestration/`, `hangar-orq`, planos.
- [Rede, Connect e convidados](docs/decisoes/plataforma.md#rede-connect-e-convidados) — peers, rota local, compartilhar, par externo, empresa, portas e túnel.
- [Contas, cotas, motores e Jev](docs/decisoes/plataforma.md#contas-cotas-motores-e-jev) — conta sem escolha, login, cota, CLIProxy, configuração e proxy do Jev.
- [Ditado, voz e leitura](docs/decisoes/plataforma.md#ditado-voz-e-leitura) — transcrição, organização do ditado, TTS e traduções.
- [Conteúdo da conversa](docs/decisoes/plataforma.md#conteúdo-da-conversa) — arquivo citado, página, `<hangar-ref>`, Mermaid, vídeo, prints de antes e depois.
- [Diagnóstico, telemetria, avisos e segredos](docs/decisoes/plataforma.md#diagnóstico-telemetria-avisos-e-segredos) — logs, relatório, telemetria, aviso na tela, Status, chaveiro, cofre.
- [Integrações e recursos à parte](docs/decisoes/plataforma.md#integrações-e-recursos-à-parte) — MCP, plugins, conectores, Mission, WhatsApp, sonho, tarefas agendadas, worktrees,
  etiquetas, novidades da atualização, Computer Use.
- [Crates novos e Python fora do servidor](docs/decisoes/plataforma.md#crates-novos-e-python-fora-do-servidor) — módulo Rust novo, o que ainda passa pelo Python e como migrar o caminho inteiro.

## tmux + Claude Code truecolor

Preserve `COLORTERM=truecolor` e `CLAUDE_CODE_TMUX_TRUECOLOR=1` antes de iniciar o Claude;
`settings.json` não basta. Ao alterar wrappers/tmux ou diagnosticar cores, consulte
[`docs/tmux-truecolor-setup.md`](docs/tmux-truecolor-setup.md) e
[`docs/tmux.conf.example`](docs/tmux.conf.example).

## Agent skills

Para produzir ou revisar vídeos de divulgação, demonstrações e novidades do Hangar, siga
[`hangar-video`](.agents/skills/hangar-video/SKILL.md). A skill é do repositório. O modelo
executável em `site/tools/video/` usa gravações de demonstração e funciona sem chave de voz.

### Skills de terceiros

Skills de terceiros para quem trabalha no código moram em `.agents/skills/` (Codex e outros
agentes), com atalho em `.claude/skills/` (Claude Code), e o installer não as leva às máquinas.
Entram e se atualizam por `npx skills add <origem>@<skill>` sem `-g`, que fixa origem e hash no
`skills-lock.json`; o atalho de skill nova só entra no git com uma linha `!.claude/skills/<nome>`
no `.gitignore` (lá fica só o que foi escolhido para o repo). No Windows os atalhos só viram pasta
com `core.symlinks` ligado. Rust:
`rust-crate-architecture` decide crates, camadas e ciclos, com os crates em `crates/`;
`rust-code-style`, visibilidade e módulos; `rust-workspace` é leitura de apoio e, quando
diverge, vale a `rust-crate-architecture`.

### Issue tracker

Markdown versionado, não GitHub Issues: spec em `docs/specs/`, tickets como Tasks de um plano em
`docs/planos/` — que é de onde `crates/hangar-session-base/src/list/plan.rs` lê a barra de progresso e de
onde `skills/orquestrar` recorta a Task do executor. Os dois também leem `docs/superpowers/plans/`,
a pasta padrão do plugin Superpowers. O formato de `### Task N:`
e `- [ ] **Step N: …**` é casado por regex e não é livre. Ver
[`docs/agents/issue-tracker.md`](docs/agents/issue-tracker.md).

### Triage labels

Os cinco papéis canônicos (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`,
`wontfix`), escritos como linha `Status:` no corpo da Task — não há sistema de labels aqui. Ver
[`docs/agents/triage-labels.md`](docs/agents/triage-labels.md).

### Domain docs

Contexto único, mas **sem** `CONTEXT.md` e **sem** `docs/adr/`: o vocabulário e as decisões medidas
vivem neste `AGENTS.md` e nas "Regras vigentes" de `docs/decisoes/`, e decisão nova entra lá, no
mesmo formato. Inclui o glossário dos quatro termos que se confundem (servidor · peer · conta · motor).
Ver [`docs/agents/domain.md`](docs/agents/domain.md).
