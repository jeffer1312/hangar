# Continuar a sessão em outra máquina (#788)

Status: rascunho para aprovação (2026-12-06). Decisões do dono tomadas em 06/12: **1A** conversa
inteira onde dá e resumo no resto; **2A** a worktree do Hangar na origem é apagada depois da
confirmação, a branch fica; **3A** grupo, pai e filhas ligadas vão junto.

Referência: T3 Code, "Continue on another machine…" (PRs pingdotgg/t3code#44774 e #44775, código em
`apps/server/src/peer/handoff/HandoffGit.ts`). A parte do git abaixo segue o mesmo desenho, com uma
diferença: aqui o índice (o que estava em stage) também chega igual.

## Problema

Uma sessão nova já pode nascer em outra máquina (balanceamento, `machine`, `servidor::nome`,
clone quando falta), e a conversa já passa de conta ou de agente na mesma máquina
(`hangar-conversation-transfer`, troca no limite). Uma sessão **aberta** não muda de máquina:

- o balanceamento prende onde está a sessão com trabalho não publicado (`folder_state.rs`,
  `Unpublished` → `pinned()`), e só no modo `auto`;
- com máquina explícita, a abertura lá parte do que está no `origin`
  (`WorktreeSpec.fresh`, `placement/forward.rs`): commit local e mudança não commitada ficam para
  trás sem aviso;
- nada copia arquivo de conversa entre máquinas: o `/api/archive/-/{sid}/resume` de outra máquina
  só acha conversa que já está no disco de lá.

## O que a pessoa vê

1. No menu da sessão (nativo e Expo), **Continuar em outra máquina…**. A janela lista as máquinas
   do dono com o estado de cada uma (fora do ar, versão sem o recurso, tem o repositório, vai
   clonar, carga) e, para a escolhida, uma prévia: branch, commits locais, arquivos alterados e
   novos, tamanho, como a conversa vai (inteira ou resumo, com o motivo), o que fica (arquivos
   ignorados como `.env`, `node_modules`), e avisos (convite de compartilhamento encerrado,
   tarefas agendadas desta sessão, servidores de desenvolvimento abertos).
2. **Continuar lá**. Com a sessão trabalhando, a mudança espera o fim do turno (como a troca de
   agente pelo seletor). A linha da sessão mostra a fase ("esperando o turno", "empacotando",
   "enviando", "abrindo lá").
3. Deu certo: a sessão aparece na outra máquina com o mesmo nome, a conversa continua de onde
   parou, a pasta tem a branch, os commits, o que estava em stage e o que não estava, e os
   arquivos novos. Aqui a sessão fecha e a worktree do Hangar sai (a branch fica).
4. Deu errado: a sessão volta aqui como estava, e a mensagem diz em que etapa falhou e o que não
   voltou. Sem resposta da outra máquina, o Hangar pergunta a ela o estado do pedido antes de
   decidir; nunca abre as duas.

O agente pede o mesmo pela tool MCP `continue_on_machine` (e `hangar-send --continuar-em`): a
mudança roda quando o turno dele termina, sem pergunta (as máquinas são do dono).

## Conversa, harness por harness

Medição e fontes na pesquisa de 06/12 (código do repositório e documentação de cada CLI). A Task 1
do plano confirma em máquinas reais antes de qualquer código; o que ela contrariar muda esta
tabela antes da implementação.

| Harness | Onde a conversa fica | Como retoma | Depende do caminho | Na outra máquina |
|---|---|---|---|---|
| Claude (com e sem terminal) | `<config>/projects/<cwd codificado>/<sid>.jsonl` + pasta `<sid>/` (subagentes, resultados longos) e `file-history/<sid>/` | `--resume <sid>`; o CLI procura o id no projeto e depois em todos (só se achar um) | nome da pasta do projeto, `cwd` em cada linha, caminhos dentro das ferramentas | **inteira**: arquivos copiados para a conta escolhida lá, na pasta do cwd de lá, pelo mesmo `move_with` do Arquivo |
| Codex (com e sem terminal) | `<CODEX_HOME>/sessions/AAAA/MM/DD/rollout-*-<id>.jsonl` + sqlite de estado | `thread/resume{threadId, cwd}`; sem linha no sqlite o Codex acha o rollout pelo nome do arquivo e conserta o índice | `cwd` gravado (o `resume` aceita outro) e a confiança no `config.toml` | **inteira**: rollout copiado para o `sessions/` da conta lá, mesmo nome; retomada com o cwd novo; provedor da thread tem de existir lá |
| Pi | `~/.pi/agent/sessions/--<cwd>--/<ts>_<id>.jsonl` | `pi --session-id <id>` na pasta | pasta codificada e `cwd` no cabeçalho | **inteira** se o cwd lá for o mesmo caminho absoluto; senão **resumo** |
| omp | `~/.omp/agent/sessions/…/<ts>_<id>.jsonl` + artefatos ao lado | `omp -r <caminho>` | `cwd` no cabeçalho | **inteira** com o mesmo caminho; senão **resumo** |
| Kimi Code | `~/.kimi-code/sessions/wd_<slug>_<sha256(cwd)>/session_<id>/` + `session_index.jsonl` + confiança | `kimi --session <id>` | hash do cwd no nome, `sessionDir` absoluto no índice | **inteira** com o mesmo caminho (pasta, linha do índice e confiança); senão **resumo** |
| Antigravity | `<conta>/antigravity-cli/` (`brain/<uuid>/`, `conversations/`, `history.jsonl`), formato não documentado | `agy --conversation <uuid>` / ACP `session/resume` | `workspace` no `history.jsonl` | **resumo** até a Task 1 provar a cópia |

- **Resumo** é o `portable_dossier` que a troca de agente já usa: só texto de usuário e assistente,
  pedido original e mensagens recentes primeiro, dentro do envelope `<hangar-handoff-context>`
  já retirado do `/history`. Perde pensamento, anexos e estado de ferramenta. Hoje a origem do
  resumo cobre Claude, Codex, Kimi e Antigravity, e o destino Kimi e Antigravity; Pi e omp entram
  como origem e como destino (mesmo formato JSONL do Pi; destino pelo mesmo envelope no primeiro
  turno).
- **Inteira, cwd diferente** (Claude, Codex): o primeiro turno lá recebe uma nota curta no mesmo
  envelope `<hangar-handoff-context>`: de qual máquina veio, a pasta de antes e a de agora. Os
  caminhos antigos dentro da conversa continuam lá; a nota é o que impede o agente de usá-los.
- **O que nunca vai**: sidecars, pids, sockets, tokens, confiança de pasta (o destino grava a dele),
  `session-env`, `shell-snapshots`, imagem colada que mora no temporário, índices sqlite do Codex
  (refeitos lá), o tíquete do pane de Pi/Kimi/Antigravity (refeito na abertura).
- **Conta lá**: a abertura de lá decide (`resolve_open()`: pedido, padrão salvo, conta de mais
  folga), no mesmo provedor; motor (`engine`) que não existe lá recusa antes de qualquer efeito.
  Modelo, esforço e modo de permissão vão explícitos, os da sessão daqui.
- **Fila**: linhas que esperam entrega vão no pacote e entram na fila de lá na mesma ordem; linha
  entregue sem confirmação segura a mudança (como `blocks_transfer`).

## O pacote do git

Uma só referência: o **bundle** com os commits locais da branch e dois commits de retrato, que
nunca viram ref na origem e não mexem no índice, na pasta nem na lista de stash dela. Medido em
git 2.55 com rename e deleção em stage, arquivo com mudança em stage e fora dele, bit de execução,
binário, symlink, arquivo novo em pasta nova e nome fora de UTF-8: o `git status` lá saiu
idêntico ao daqui.

Exportar (origem; todo comando com `-c core.hooksPath=/dev/null -c submodule.recurse=false`,
`GIT_LFS_SKIP_SMUDGE=1`, `GIT_TERMINAL_PROMPT=0`, pelo `hangar_workspace::process`):

```sh
TIP=$(git rev-parse HEAD); BR=$(git symbolic-ref --short -q HEAD)      # vazio = HEAD solto
I=$(git commit-tree "$(git write-tree)" -p $TIP -m "hangar handoff $ID index")
cp <git-path index> $T; GIT_INDEX_FILE=$T git add --all -- ':/'       # índice provisório
W=$(git commit-tree "$(GIT_INDEX_FILE=$T git write-tree)" -p $I -m "hangar handoff $ID worktree")
git update-ref refs/hangar/handoff/$ID $W
git bundle create repo.bundle ${BR:+refs/heads/$BR} refs/hangar/handoff/$ID --not --remotes
git update-ref -d refs/hangar/handoff/$ID
```

Importar (destino), sempre numa **worktree nova**, nunca numa pasta que já existe: é isso que deixa
o desfazer apagar sem risco.

```sh
git bundle verify repo.bundle || git fetch --no-tags origin    # faltou a base: busca do origin
git fetch --no-tags repo.bundle refs/hangar/handoff/$ID:refs/hangar/in/$ID
# confere W, a cadeia W -> I -> TIP
git update-ref refs/heads/$BR $TIP ""                           # branch ausente: cria
# branch presente: só avança (merge-base --is-ancestor); divergiu: recusa
git worktree add --no-checkout <pasta nova> $BR                 # ou --detach $TIP
git -C <pasta> checkout --no-overlay $W -- ':/'
git -C <pasta> read-tree $I                                     # o stage como estava
git update-ref -d refs/hangar/in/$ID
```

Conferência antes de confirmar: `HEAD == TIP`, `write-tree == I^{tree}` e o retrato da pasta lá
(`add --all` num índice provisório) `== W^{tree}`. Desfazer lá: remover a worktree, voltar a
branch com troca condicionada (`update-ref ref <antes> $TIP`) ou apagá-la, apagar a ref privada.

Manifesto ao lado: `{branch, tip, index, worktree, origin, bundle_sha256, bytes}`.

| Caso | Comportamento |
|---|---|
| branch sem upstream, base só local | vai (`--not --remotes` cobre) |
| só mudança, sem commit local | vai (a ref do retrato impede o bundle vazio) |
| repositório sem remoto | vai o histórico inteiro, dentro do teto; lá sem o repositório, clona do bundle e tira o `origin` apontado para o arquivo |
| HEAD solto | vai, lá abre solto no mesmo commit |
| merge, rebase, cherry-pick, revert ou bisect em andamento | recusa antes de tudo: "termine ou aborte o merge antes" |
| submódulo sujo ou com commit não publicado | recusa; submódulo limpo e publicado vai (lá `submodule update`) |
| Git LFS | recusa na v1 (o bundle levaria só os ponteiros) |
| origem é worktree | vai (`--git-path index` acha o índice dela) |
| sparse checkout | vai; lá `checkout --ignore-skip-worktree-bits` |
| destino raso sem a base | `fetch --depth=1 origin <sha>`, senão `--unshallow` |
| repositório ausente lá | clone pelo passo do balanceamento (`POST /api/placement/clone`) |
| repositório atrasado lá | `fetch origin` e confere de novo |
| branch aberta lá noutra pasta, em outro commit, ou divergente | recusa citando a pasta |
| arquivos ignorados (`.env`, `node_modules`, `target`) | ficam; a prévia diz quais pastas e o tamanho |
| pacote acima de 100 MiB | recusa com os maiores arquivos novos listados |
| destino Windows: nome só diferente por maiúscula, nome fora de UTF-8, nome proibido lá | recusa citando o arquivo; symlink e bit de execução viram aviso (o git de lá decide) |
| fim de linha (`autocrlf`) | o conteúdo do git é o mesmo; os bytes na pasta seguem a configuração de lá |

## Duas fases e o desfazer

Origem A, destino B. Registro durável dos dois lados, só do Rust: `~/.hangar/handoffs/<id>.json`
em A e `~/.hangar/handoffs/incoming/<id>.json` em B. Tudo que pode recusar vem antes do primeiro
efeito (o padrão do `session_rename`). O trabalho roda numa tarefa própria: cliente que cai não
o interrompe no meio.

| Fase em A | O que acontece | Falha aqui |
|---|---|---|
| `checking` | sessão existe, não é `orq` nem de convidado, sem pergunta ou permissão aberta, git aceito, motor existe lá; B responde `POST /api/handoffs/incoming` com a oferta (nome livre, conta, repositório, sistema) | recusa, nada mudou |
| `waiting_idle` | espera o fim do turno; fila segura (`queue_held`), escrita nova responde 409 `session_handoff_busy` | cancelar (`DELETE`) volta ao normal |
| `parked` | porta de entrada fechada; agente parado e pids conferidos fora (Claude: regra de esperar a saída antes de mover o transcript); Claude sem terminal e Codex pelo `sleep_*` do `RuntimeRegistry`; Pi, omp, Kimi, Antigravity e Claude com terminal fecham o pane mantendo spec e sidecars | acorda/reabre pelo spec |
| `packed` | bundle, conversa (inteira ou resumo), fila pendente e manifesto num `tar` no cache | reabre aqui |
| `sent` | `PUT /api/handoffs/incoming/{id}/package`, corpo cru, sha256, pelo `send_secret` (endereço salvo antes do Connect: o pacote leva código e conversa) | reabre aqui; B apaga o recebido |
| `opening` | `POST …/{id}/open`: B clona/busca, importa numa worktree nova, confere, põe a conversa, abre pelo lançador único (`resume_existing`) e responde `target` | B desfaz e responde o que não voltou; A reabre |
| `uncertain` | B não respondeu à abertura | A pergunta `GET …/{id}`: `opened` segue; `undone`/desconhecido reabre aqui; sem resposta fica parada, com "Voltar aqui" (que antes manda `abort` a B) |
| `closing_source` | fecha a sessão aqui (spec, sidecars, fila), sai do grupo pela fila do grupo, apaga a worktree do Hangar (só se o caminho for de `~/.hangar/worktrees`; pasta principal nunca), manda `commit` a B | o que não fechou vai na resposta e no diário; B segue valendo |
| `complete` | registro guardado 7 dias para a tela e o diário | — |

Subida do servidor com registro no meio: `checking`/`waiting_idle` → cancela; `parked`/`packed`/
`sent` → manda `abort` a B e reabre aqui; `opening`/`uncertain` → resolve pela consulta a B;
`closing_source` → termina de fechar.

Em B, o registro guarda o desfazer (worktree criada, branch antes, arquivos de conversa postos,
sessão aberta) até o `commit` de A; `abort` antes do `commit` fecha a sessão de lá e desfaz.
Sem `commit` nem `abort` em 24 h com a sessão viva, B dá por concluído.

## Grupo, filhas e o resto da sessão

- **Grupo**: item novo `Move{from, to}` na fila do grupo entre máquinas, aplicado pela dona como o
  `owner_rename` (membros, `links`, `linked_by`); o contrato fica na dona. Membro de fora
  (`outside`) é avisado pelo aviso de grupo de sempre.
- **Pai e filhas ligadas**: o vínculo segue reescrito pelo mesmo `Move`; a filha que fica aqui
  passa a ter o pai em `B::nome` (o retorno e o `interrupt` já atravessam máquinas).
- **`orq`** recusa (o grupo `orq` não aceita membro de fora). **Convidado** não pede.
- **Convite de compartilhamento** desta sessão é encerrado no fechamento; a prévia avisa.
- **Tarefas agendadas** que apontam para esta sessão e **portas** abertas por ela: só aviso na
  prévia, nada é levado.
- **Nome**: o mesmo; ocupado lá, recusa `handoff_name_taken` antes de qualquer efeito.

## Onde fica o código

- **Crate novo `hangar-handoff`** sobre o `hangar-core`: registro e fases (puros), manifesto,
  pacote do git (exportar, importar, conferir, desfazer) pelo `hangar_workspace::process`,
  montagem e leitura do `tar`, e a escolha inteira/resumo por harness. Não depende do
  `hangar-server`.
- **`hangar-archive-resume`**: pôr a conversa na conta e na pasta de lá (`move_with` já move
  `.jsonl` + pasta irmã com desfazer); Codex, Pi, omp e Kimi ganham o "pôr" equivalente.
- **`hangar-conversation-transfer`**: Pi e omp como origem do resumo; `hangar-server`
  `runtime/claude_reopen/transfer/destinations.rs`: Pi e omp como destino do envelope.
- **`hangar-group-store` / `groups/fed_exit.rs`**: o `Move`.
- **`hangar-server/src/handoff/`**: rotas, coordenação das fases, consulta de estado, recuperação
  na subida, campo `handoff` na linha da lista, tool MCP, telemetria.
- **`hangar-send`**: `--continuar-em <máquina>`.
- **Clientes**: `desktop-native` e `mobile` (menu, janela, prévia, fase na linha, quatro estados),
  `packages/core` (tipos, cliente da rota, fase), `messages/*.json`. A web (`frontend/`) não muda.
- **Python**: nada.

## Rotas

| Rota | Quem | O quê |
|---|---|---|
| `GET /api/sessions/{name}/handoff/preview?machine=` | dono, em A | prévia e recusas, sem efeito |
| `POST /api/sessions/{name}/handoff` `{machine}` | dono, em A | 202 `{id}`; corre em tarefa própria |
| `DELETE /api/sessions/{name}/handoff` | dono, em A | cancela só em `waiting_idle` |
| `GET /api/handoffs/{id}` | dono, em A | fase, erro, `target` |
| `POST /api/handoffs/incoming` | dono (A chamando B) | oferta: B confere e reserva o nome |
| `PUT /api/handoffs/incoming/{id}/package` | idem | corpo cru, teto 100 MiB (`http_body_limit`) |
| `POST /api/handoffs/incoming/{id}/open` | idem | importa, abre, responde `target` |
| `GET /api/handoffs/incoming/{id}` | idem | estado para resolver a dúvida |
| `POST /api/handoffs/incoming/{id}/commit` · `/abort` | idem | fecha o desfazer · desfaz |

Todas `owner_only`, fora da 8766. Pela 8768 (Connect) passam como rota do dono; o pacote prefere
o endereço salvo. Versão sem o recurso (404 sem código em `/api/handoffs/incoming`) aparece na
janela como "atualize a máquina".

## Fora do escopo

Levar `.env`, dependências instaladas, banco local e servidores rodando; Git LFS; mover várias
sessões de uma vez; mover sessão de convidado; escolher a máquina pelo balanceamento sozinho
(a janela já mostra a carga, a escolha é da pessoa).

## Não conferido na pesquisa

- Cópia e retomada reais entre duas máquinas, em qualquer harness (Task 1 mede).
- Se o prompt de sistema gravado pelo Claude prende o cwd antigo.
- Codex 0.172 achando rollout copiado sem a linha no sqlite, e refazendo o índice paginado.
- Kimi `--session` sem a linha do índice; omp com cwd diferente sob o Hangar; Antigravity inteiro.
- Limites de corpo do `frpc` e do serviço do Connect na VPS (repositório privado).
- Git LFS, sistema de arquivos sem distinção de maiúsculas e o git do Windows com symlink.
