# Sessões-irmãs (hangar-send) + pareamento

Sessões usam `scripts/hangar-send` para recados, pareamento e criação; consulte `--help` antes
dessas operações. Recados e pareamento alcançam outros servidores por `servidor::sessao`; o
pareamento forma um grupo entre as máquinas, e `--group` chega a todas. A sessão nasce no
modelo/esforço/permissão pedidos, validados no Rust (`session_open/`). Pareamento = grupo gravado
pelo Rust (`crates/hangar-server/src/groups/`, sidecars em `<config>/.hangar-pair/`) + prompt de
protocolo injetado em quem estava sem grupo; a UI mostra chip 🤝 (Composer), badges nas listas,
PairSheet (conversa do par + contrato compartilhado `grupo-<gid>.md` + split view desktop). O
contrato fica na máquina dona; de outra máquina, `hangar-send --contrato` ou a tool MCP `contract`.

**Par noutro modelo:** `--engine <motor>` faz a sessão nova nascer num motor de
`~/.claude/engines.json` (ver ["Model engines"](decisoes/harnesses.md#model-engines)). Vale pra parear uma sessão Claude com
uma Kimi/GPT no mesmo trabalho: o par continua no MESMO `~/.claude` — skills, hooks, contrato
compartilhado, PairSheet, tudo igual —, só o motor difere, e o consumo vai pra conta do provedor.
O flag só repassa `engine` pro `POST /api/sessions`, então motor inexistente volta `400 motor
invalido` e a sessão **não** nasce (nunca uma sessão que parece estar no motor e não está). O texto
do protocolo que as sessões leem vive em `crates/hangar-registration/src/claude_md_block.md`, que o servidor regrava ao subir — editar o
`~/.claude/CLAUDE.md` direto é perdido no próximo sync.

Skills do repo em `skills/` (symlinkadas em `~/.claude/skills/` pelo installer):
[`orquestrar`](../skills/orquestrar/SKILL.md) conduz um trabalho em um ou vários repositórios,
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
Recado que não pede nada ao outro lado: `hangar-send --notice <sessao> "…"` (tool `send` com `notice: true`). Como o marco do
`--group` que só conta o que já foi feito, não acorda a sessão parada: chega junto da próxima mensagem dela, ou em até 15 min. Enquanto ela espera a resposta do
dono, o prazo não vale: o aviso sai depois que ele responder.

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
