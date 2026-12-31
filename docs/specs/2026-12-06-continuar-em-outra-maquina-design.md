# Continuar a sessão em outra máquina (#788)

Status: rascunho para aprovação (2026-12-06). Decisões do dono tomadas em 06/12: **1A** conversa
inteira onde dá e resumo no resto; **2A** a worktree do Hangar na origem é apagada depois da
confirmação, a branch fica; **3A** grupo, pai e filhas ligadas vão junto; **4A** a worktree é apagada
mesmo com arquivos ignorados dentro (`.env`, banco local), que somem: a prévia os lista antes do
"Continuar lá".

Referência: T3 Code, "Continue on another machine…" (PRs pingdotgg/t3code#44774 e #44775, código em
`apps/server/src/peer/handoff/HandoffGit.ts`). A parte do git abaixo segue o mesmo desenho, com uma
diferença: aqui o índice (o que estava em stage) também chega igual.

## Problema

Uma sessão nova já pode nascer em outra máquina (balanceamento, `machine`, `servidor::nome`,
clone quando falta), e a conversa já passa de conta ou de agente na mesma máquina
(`hangar-conversation-transfer`, troca no limite). Uma sessão **aberta** não muda de máquina:

- o balanceamento prende onde está a sessão com trabalho não publicado (`folder_state.rs` dá o
  `Pending`, que vira `Unpublished` e `pinned()` em `hangar-placement/src/choose.rs`), e só no modo `auto`;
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
   ignorados, listados como **apagados aqui** quando a worktree sai), por onde o pacote vai (rede
   local, endereço salvo ou Connect), e avisos (convite de compartilhamento encerrado,
   tarefas agendadas desta sessão, servidores de desenvolvimento abertos).
2. **Continuar lá**. Com a sessão trabalhando, a mudança espera o fim do turno pelo mesmo mecanismo da
   troca de agente pelo seletor (`session_write/handoff.rs`, `hold_handoff`, `queue_held`): o que
   chega nesse meio fica na fila e vai junto para lá. A linha da sessão mostra a fase pelo campo
   `handoff` que a lista já publica, acrescido da máquina ("esperando o turno", "empacotando",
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
| Claude (com e sem terminal) | `<config>/projects/<cwd codificado>/<sid>.jsonl` + pasta `<sid>/` (subagentes, resultados longos) e `file-history/<sid>/` | `--resume <sid>`; o CLI procura o id no projeto e depois em todos (só se achar um) | nome da pasta do projeto, `cwd` em cada linha, caminhos dentro das ferramentas, `realParentDir` no `file-history` | **inteira**: arquivos copiados para a conta escolhida lá, na pasta do cwd de lá, pelo mesmo `move_with` do Arquivo; a CLI avisa o cwd novo sozinha; com cwd diferente o `/rewind` volta só a conversa (o código é pulado) |
| Codex (com e sem terminal) | `<CODEX_HOME>/sessions/AAAA/MM/DD/rollout-*-<id>.jsonl` + sqlite de estado | `thread/resume{threadId, cwd}`; sem linha no sqlite o Codex acha o rollout pelo nome do arquivo e conserta o índice | `cwd` gravado (o `resume` aceita outro) e a confiança no `config.toml` | **inteira**: rollout copiado para o `sessions/` da conta lá, mesmo nome (outra conta ChatGPT serve); retomada com o cwd novo passado explícito (sem ele roda no cwd gravado); provedor da thread tem de existir lá |
| Pi | `~/.pi/agent/sessions/--<cwd>--/<ts>_<id>.jsonl` | `pi --session-id <id>` na pasta; `pi --fork <arquivo>` em outro cwd | pasta codificada e `cwd` no cabeçalho | **inteira**: mesmo caminho, arquivo na pasta do cwd e `--session-id`; caminho diferente, `pi --fork <arquivo>` no cwd de lá (id novo, `parentSession` aponta o arquivo; `--session` recusa no `-p` e pergunta na TUI) |
| omp | `~/.omp/agent/sessions/…/<ts>_<id>.jsonl` + artefatos ao lado | `omp -r <caminho>` | `cwd` no cabeçalho | **inteira** com o mesmo caminho; senão **resumo** |
| Kimi Code | `~/.kimi-code/sessions/wd_<slug>_<sha256(cwd)>/session_<id>/` + `session_index.jsonl` + confiança | `kimi --session <id>` | hash do cwd no nome, `sessionDir` absoluto no índice | **inteira** com o mesmo caminho (pasta, linha do índice e confiança); senão **resumo** |
| Antigravity | `<conta>/antigravity-cli/` (`brain/<uuid>/`, `conversations/`, `history.jsonl`), formato não documentado | `agy --conversation <uuid>` / ACP `session/resume` | `workspace` no `history.jsonl` | **resumo** até a Task 1 provar a cópia |

- **Na prática, omp e Kimi quase sempre vão por resumo** (o Pi vai inteiro pelo `--fork`, com id novo
  que a sessão do Hangar passa a seguir): B sempre abre numa worktree nova, no
  lugar de worktrees de lá, e a pasta pessoal costuma ter outro nome. A oferta de B devolve o cwd
  planejado, e é com ele que a prévia decide inteira ou resumo.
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
- **Ordem em B**: primeiro a resolução da abertura (`resolve_open()`) dá a conta; depois a conversa é
  posta nessa conta, reaproveitando o `plan()` e o mover do Arquivo (`hangar-archive-resume`, que já
  acha conversa de Claude, Codex, Kimi e Antigravity e move a do Claude entre contas), com
  sem o `file-history/<sid>/` (com cwd diferente o `/rewind` pula o código de qualquer jeito); só então o
  lançador.
- **Conta lá**: a abertura de lá decide (`resolve_open()`: pedido, padrão salvo, conta de mais
  folga), no mesmo provedor; motor (`engine`) que não existe lá recusa antes de qualquer efeito.
  Modelo, esforço e modo de permissão vão explícitos, os da sessão daqui.
- **Fila**: linhas que esperam entrega vão no pacote e entram na fila de lá na mesma ordem; linha
  entregue sem confirmação segura a mudança (como `blocks_transfer`). Linha que chega a A depois do
  pacote (corrida no fechamento) é repassada a B no `closing_source`.
- **Ida e volta**: no fechamento, a conversa que ficou em A vai para a lixeira do Hangar, e o Arquivo
  de A deixa de oferecê-la; ao receber de volta, a cópia velha não barra a nova.

## O pacote do git

O repositório empacotado é o `git_cwd` da sessão (a worktree onde o agente trabalha), não a
pasta de abertura.

Uma só referência: o **bundle** com os commits locais da branch e dois commits de retrato, que
nunca viram ref na origem e não mexem no índice, na pasta nem na lista de stash dela. Medido em
git 2.55 com rename e deleção em stage, arquivo com mudança em stage e fora dele, bit de execução,
binário, symlink, arquivo novo em pasta nova e nome fora de UTF-8: o `git status` lá saiu
idêntico ao daqui.

Exportar (origem; todo comando com `-c core.hooksPath=/dev/null -c submodule.recurse=false`,
`GIT_LFS_SKIP_SMUDGE=1`, `GIT_TERMINAL_PROMPT=0`, pelo `hangar_workspace::process`):

```sh
TIP=$(git rev-parse HEAD); BR=$(git symbolic-ref --short -q HEAD)      # vazio = HEAD solto
I=$(git commit-tree "$(git write-tree)" -p $TIP -m "hangar machine move $ID index")
cp <git-path index> $T; GIT_INDEX_FILE=$T git add --all -- ':/'       # índice provisório
W=$(git commit-tree "$(GIT_INDEX_FILE=$T git write-tree)" -p $I -m "hangar machine move $ID worktree")
git update-ref refs/hangar/machine-move/$ID $W
git bundle create repo.bundle refs/hangar/machine-move/$ID --not --remotes=origin   # a cadeia W -> I -> TIP já traz os commits locais
git update-ref -d refs/hangar/machine-move/$ID
```

Importar (destino), sempre numa **worktree nova**, nunca numa pasta que já existe: é isso que deixa
o desfazer apagar sem risco.

```sh
git bundle verify repo.bundle || git fetch --no-tags origin    # faltou a base: busca do origin
git fetch --no-tags repo.bundle refs/hangar/machine-move/$ID:refs/hangar/machine-move-in/$ID
# confere W, a cadeia W -> I -> TIP
git update-ref refs/heads/$BR $TIP ""                           # branch ausente: cria
# branch presente: só avança (merge-base --is-ancestor); divergiu: recusa
git worktree add --no-checkout <pasta nova> $BR                 # ou --detach $TIP
git -C <pasta> checkout --no-overlay $W -- ':/'
git -C <pasta> read-tree $I                                     # o stage como estava
git update-ref -d refs/hangar/machine-move-in/$ID
```

Conferência antes de confirmar: `HEAD == TIP`, `write-tree == I^{tree}` e o retrato da pasta lá
(`add --all` num índice provisório) `== W^{tree}`. Desfazer lá: remover a worktree, voltar a
branch com troca condicionada (`update-ref ref <antes> $TIP`) ou apagá-la, apagar a ref privada.

Manifesto ao lado: `{branch, tip, index, worktree, origin, bundle_sha256, bytes}`.

| Caso | Comportamento |
|---|---|
| branch sem upstream, base só local | vai (`--not --remotes=<origin>` cobre; outro remoto, como `upstream` de fork, não conta como publicado) |
| só mudança, sem commit local | vai (a ref do retrato impede o bundle vazio) |
| repositório sem remoto | recusa na v1 (o balanceamento já recusa com `placement_repo_unpublished`) |
| HEAD solto | vai, lá abre solto no mesmo commit |
| merge, rebase, cherry-pick, revert ou bisect em andamento | recusa antes de tudo: "termine ou aborte o merge antes" |
| repositório com submódulo | recusa na v1 |
| Git LFS | recusa na v1 (o bundle levaria só os ponteiros) |
| origem é worktree | vai (`--git-path index` acha o índice dela) |
| sparse checkout | recusa na v1 |
| destino raso sem a base | `fetch origin`; faltando ainda, recusa |
| repositório ausente lá | clone pelo passo do balanceamento (`POST /api/placement/clone`) |
| repositório atrasado lá | `fetch origin` e confere de novo |
| branch aberta lá noutra pasta (mesmo no mesmo commit) ou divergente | recusa citando a pasta |
| arquivos ignorados (`.env`, `node_modules`, `target`) | não vão; com a worktree apagada aqui, somem (decisão 4A); a prévia lista os que não se refazem (`.env`, banco local) em destaque |
| pacote acima de 100 MiB | recusa com os maiores arquivos novos listados |
| destino Windows ou macOS com nome que o sistema de lá não aceita | o `checkout` de B falha, B desfaz e a mensagem traz o erro do git; symlink e bit de execução seguem a configuração do git de lá |
| fim de linha (`autocrlf`) | o conteúdo do git é o mesmo; os bytes na pasta seguem a configuração de lá |

## Duas fases e o desfazer

Origem A, destino B. Registro durável dos dois lados, só do Rust: `~/.hangar/machine-moves/<id>.json`
em A e `~/.hangar/machine-moves/incoming/<id>.json` em B. Tudo que pode recusar vem antes do primeiro
efeito (o padrão do `session_rename`). O trabalho roda numa tarefa própria: cliente que cai não
o interrompe no meio. **A fase seguinte é gravada no disco antes de cada chamada à outra máquina**, e
toda rota de B é repetível pelo id (mesmo pacote com o mesmo sha256 = 200; `open`, `commit` e
`abort` repetidos devolvem o estado atual).

**Trava única em A.** Com registro de A entre `parked` e `closing_source`, nada revive a sessão
aqui: acordar, `reopen_session`, o restore depois do reboot, o Reabrir da linha caída, a troca no
limite, tarefa agendada, recado e retorno de filha ligada passam pelo mesmo ponto, que consulta o
registro e recusa com 409 `session_machine_move_busy` (escrita de texto entra na fila e vai junto).
Na subida, a recuperação das mudanças roda **antes** do restore das sessões.

| Fase em A | O que acontece | Falha aqui |
|---|---|---|
| `checking` | sessão existe, não é `orq` nem de convidado, sem pergunta ou permissão aberta, git aceito; B responde a oferta (nome livre e reservado no registro de B, motor, conta, repositório, cwd planejado, versão da dona do grupo) | recusa, nada mudou |
| `waiting_idle` | espera o fim do turno pelo `hold_handoff`; a fila segura e o que chega vai junto | cancelar volta ao normal |
| `parked` | agente parado pelos caminhos da transferência (`stop_claude`, `close_locked_as`), com motivo próprio (`ChangeReason::MachineMove`) e erro explícito, nunca o `sleep_*` (que desiste calado e acorda na próxima escrita); pids conferidos fora antes de ler a conversa; spec e sidecars ficam | reabre pelo spec |
| `packed` | bundle, conversa (inteira ou resumo), fila pendente e manifesto num `tar` em disco (`~/.cache`, nunca tmpfs) | reabre aqui |
| `sent` | `PUT …/package` lido do disco em fluxo, prazo pelo tamanho; endereço salvo ou rede local primeiro, Connect só se nenhum responder, dito na prévia | `abort` a B e reabre aqui |
| `opening` | `POST …/open` responde 202; A consulta `GET …/{id}` até `opened` ou `undone` (clone até 660 s, abertura até 150 s) | `undone`: reabre aqui. B sem resposta: fica parada aqui, nunca reabre sozinha |
| `closing_source` | fecha a sessão aqui (spec, sidecars, fila, convite), repassa linhas atrasadas, conversa para a lixeira, `Move` do grupo, worktree apagada pelo `remove_with_guard` (só em `~/.hangar/worktrees`; pasta principal nunca), `commit` a B | o que não fechou vai na resposta e no diário; B segue valendo |
| `complete` | registro guardado 7 dias para a tela e o diário | — |

Depois de B dizer `opened`, o caminho só anda para frente: B recusa `abort` (409) e A fecha a origem.
"Desconhecido" em B nunca vale como desfeito. **Voltar aqui** (com B fora do ar no `opening`) só
reabre em A com o `abort` confirmado por B, ou por escolha explícita da pessoa num aviso de que
podem ficar duas cópias.

Subida do servidor com registro no meio: `checking`/`waiting_idle` → cancela; `parked`/`packed` →
reabre aqui; `sent` → `abort` a B e reabre com a confirmação; `opening` → consulta B;
`closing_source` → termina de fechar.

Em B as fases são `offered → received → opening → opened → committed` ou `undone`; `opening` é
gravada antes do lançador, para a recuperação saber que pode haver processo a encerrar. O registro
guarda o desfazer (worktree criada, branch antes, arquivos de conversa postos) e reserva o nome:
a conferência de nome ocupado consulta os registros de B, o nome é conferido de novo no `open`, e
`offered`/`received` vencem em 1 h, apagando o pacote. Registro `opened` nunca se conclui sozinho:
espera o `commit`.

## Grupo, filhas e o resto da sessão

- **Grupo**: item novo `Move{from, to}` na fila do grupo entre máquinas, aplicado pela dona como o
  `owner_rename` (membros, `links`, `linked_by`); o contrato fica na dona. Membro de fora
  (`outside`) é avisado pelo aviso de grupo de sempre.
- **Pai e filhas ligadas**: só a sessão escolhida muda; o vínculo segue reescrito pelo mesmo `Move`.
  A filha que fica aqui passa a ter o pai em `B::nome`: o retorno e o `interrupt` já atravessam
  máquinas, mas `child_status` e `child_answer` só alcançam filha da mesma máquina (limite da v1,
  dito na prévia). Dona do grupo em versão sem o `Move` recusa já no `checking`.
- **`orq`** recusa (o grupo `orq` não aceita membro de fora). **Convidado** não pede.
- **Convite de compartilhamento** desta sessão é encerrado no fechamento; a prévia avisa.
- **Tarefas agendadas** que apontam para esta sessão e **portas** abertas por ela: só aviso na
  prévia, nada é levado.
- **Nome**: o mesmo; ocupado lá, recusa `handoff_name_taken` antes de qualquer efeito.

## Onde fica o código

- **Crate novo `hangar-machine-move`** sobre o `hangar-core` (nome distinto de "handoff", que já é
  a troca de agente): registro e fases (puros), manifesto, pacote do git (exportar, importar,
  conferir, desfazer) pelo `hangar_workspace::process` (`run_program`), montagem e leitura do
  `tar` (entrada só arquivo comum ou pasta, caminho relativo sem `..`; symlink e hardlink recusados),
  e a escolha inteira/resumo por harness. Não depende do `hangar-server`.
- **`hangar-archive-resume`**: coletar a conversa na origem e pô-la na conta e na pasta de lá
  reaproveitando `plan()` e o mover (`move_with`, hoje privado), sem `file-history`, e a cópia velha
  substituída quando é prefixo da nova.
- **`hangar-conversation-transfer`**: Pi e omp como origem do resumo; `hangar-server`
  `runtime/claude_reopen/transfer/destinations.rs`: Pi e omp como destino do envelope.
- **`hangar-server/src/groups/outbox.rs` e `groups/fed_exit.rs`**: o `OutboxItem::Move` (o enum tem
  `deny_unknown_fields`: máquina antiga não o lê, daí a conferência da versão no `checking`).
- **`hangar-server/src/machine_move/`**: rotas, coordenação das fases, consulta de estado, trava
  única, recuperação na subida, tool MCP, telemetria (`SERVER_CODES`, `API_ROUTES`) e a tabela de
  rotas do Rust (`owned_routes.rs`). A espera do turno reaproveita `session_write/handoff.rs`; a
  linha da lista reaproveita o campo `handoff` (`hangar-api` `Handoff`) com a máquina e a fase.
- **`hangar-send`**: `--continuar-em <máquina>`.
- **Clientes**: `desktop-native` e `mobile` (menu, janela, prévia, fase na linha, quatro estados),
  `packages/core` (tipos, cliente da rota, fase), `messages/*.json`. A web (`frontend/`) não muda.
- **Python**: nada.

## Rotas

| Rota | Quem | O quê |
|---|---|---|
| `GET /api/sessions/{name}/move/preview?machine=` | dono, em A | prévia e recusas; pede a B a oferta sem reservar |
| `POST /api/sessions/{name}/move` `{machine}` | dono, em A | 202 `{id}`; corre em tarefa própria |
| `DELETE /api/sessions/{name}/move` | dono, em A | cancela só em `waiting_idle` |
| `GET /api/machine-moves/{id}` | dono, em A | fase, erro, `target` |
| `POST /api/machine-moves/{id}/back` | dono, em A | "Voltar aqui", com o `abort` de B ou `force` |
| `POST /api/machine-moves/incoming` | dono (A chamando B) | oferta (`dry_run` para a prévia) |
| `PUT /api/machine-moves/incoming/{id}/package` | idem | `tar` cru, teto 100 MiB (`http_body_limit`); o que a versão antiga manda |
| `PUT /api/machine-moves/incoming/{id}/package/{part}?sha256=` | idem | parte do pacote compactado, até 16 MiB |
| `POST /api/machine-moves/incoming/{id}/package` | idem | todas as partes chegaram |
| `POST /api/machine-moves/incoming/{id}/open` | idem | 202; importa e abre |
| `GET /api/machine-moves/incoming/{id}` | idem | fase, `target`, erro com `etapa` e `nao_desfeito` |
| `POST /api/machine-moves/incoming/{id}/commit` · `/abort` | idem | fecha o desfazer · desfaz (recusa depois de `opened`) |

Todas `owner_only`, fora da 8766, na tabela de `owned_routes.rs`. Pela 8768 (Connect) passam como
rota do dono. Versão sem o recurso (404 sem código na oferta) aparece na janela como "atualize a
máquina".

## Fora do escopo

Levar `.env`, dependências instaladas, banco local e servidores rodando; Git LFS; mover várias
sessões de uma vez; mover sessão de convidado; escolher a máquina pelo balanceamento sozinho
(a janela já mostra a carga, a escolha é da pessoa).

## Não conferido

Medido em 06/12 nesta máquina, trocando conta e cwd (entrada "Conversa levada para outra máquina" em
`docs/decisoes/harnesses.md`): Claude, Codex e Pi. Falta:

- omp e Kimi (não instalados na máquina da medição) e Antigravity (uma conta só): ficam como na tabela.
- `thread/resume` do app-server com cwd novo e rollout comprimido do Codex.
- Limites de corpo do `frpc` e do serviço do Connect na VPS (repositório privado).
- Git LFS, sistema de arquivos sem distinção de maiúsculas e o git do Windows com symlink.
