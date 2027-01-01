# Telemetria anônima do Hangar

O Hangar vem com a telemetria ligada e envia ao desenvolvedor contagens de uso e preferências, falhas com a
causa e o estado da máquina na hora, e os passos anteriores à falha. Envia um retrato por hora e um final ao fechar o dia UTC. Também envia as
linhas de aviso e erro do log do servidor, limpas por regras na máquina. Não envia o diário bruto nem o
log bruto; conversa, texto digitado, nome e endereço ficam de fora.
Os dados recebidos ficam por 400 dias. Para desligar, use "Contagens anônimas de uso" nas Configurações
da máquina ou as variáveis de "Desligar pela máquina".

A lista abaixo descreve o que o código faz. A fonte é
[`crates/hangar-telemetry/src/events.rs`](../crates/hangar-telemetry/src/events.rs) (eventos e valores
possíveis) e os pontos do servidor que chamam a contagem.

## O que sai

Só o servidor do Hangar (`hangar-server`) de cada máquina envia. O celular e o desktop nunca falam
com o receptor: eles avisam o próprio servidor, que conta.

Cada pacote é um dia (UTC) de uma máquina e de uma versão do Hangar: se a máquina atualizou no meio
do dia, cada versão manda o próprio pacote, com o que aconteceu enquanto ela rodava. Ele leva:

- `schema`, `batch_id` (aleatório, para o receptor não gravar o mesmo pacote duas vezes);
- `machine_id` e `owner_id`: dois números aleatórios gerados na máquina, sem relação com nome,
  conta ou outro identificador do Hangar (veja "Dono de várias máquinas");
- `day`: o dia, sem horário;
- `env`: versão do Hangar, commit (só em pacote de release; fora disso, `dev`), sistema,
  arquitetura, canal de atualização (`latest`, `beta` ou `other`) e `install` (`package`, o
  pacote de release instalado, ou `checkout`, código de desenvolvimento);
- `sent_at`: hora UTC do envio, para o receptor medir a diferença do relógio da máquina;
- `machine`: o ambiente da máquina (veja "Ambiente da máquina");
- `counters`: a lista de contadores `(evento, dimensões, faixa) → quantidade`;
- `partial`: aparece nos retratos por hora, não no final;
- `records`: até 200 falhas agrupadas por ação, nível, código, causa e etapa, com primeira e última
  hora UTC, quantidade, descrição fixa e duração em milissegundos quando conhecidas, até 10 passos antes
  da primeira e antes da última vez (`trail`, `trail_last`, cada passo como `ação` ou `ação:tela`),
  o estado da máquina e da sessão na primeira e na última vez (`ctx_first`, `ctx_last`, veja
  "Retrato da falha") e o que houve depois da última (`after`: `recovered`, o mesmo passo deu certo em
  até 2 min; `other_action`, a pessoa fez outra coisa; `none`, nada mais registrado até o envio);
- `trail`: até 5.000 passos por dia, com hora UTC, ação, nível e tela quando conhecida. Passos iguais
  seguidos têm uma contagem só. Cortes dos registros ou da trilha entram em `diary_dropped`.

Contagem que bateu no teto de 10 milhões leva `capped: true` (contador, registro ou passo): o número
real é maior.

As dimensões vêm de listas fixas, booleanos ou versões. Quando a origem foi confirmada, um rótulo
fora da lista vira `other`; origem não confirmada fica fora. Não há texto livre no pacote.

Tempo vai em faixas: `lt100ms`, `lt300ms`, `lt1s`, `lt2s`, `lt3s`, `lt5s`, `lt10s`, `lt20s`, `lt30s`,
`ge30s`. Nos eventos marcados com "(faixa)", cada ocorrência soma 1 na faixa da duração. As faixas de 2 s, 5 s
e 20 s entraram depois e só dividem as de antes: o `lt3s` de uma versão anterior equivale a `lt2s` mais `lt3s`.

### Uso

| Evento | Dimensões | O que conta |
|---|---|---|
| `app_visible_minutes` | `client` (`native`, `ios`, `android`) | Minutos com o desktop nativo ou o Expo na tela. Só conta se o início e o fim da medida caem no período ativo e no mesmo dia UTC. No desktop, uma medida que atravessa meia-noite UTC só envia o tempo visível a partir da virada. Cada aviso ao servidor ativo leva até 5 min |
| `message_sent` | `provider` e `surface` (`terminal`, `headless`) do destino, `steer` (sim/não), `sent_by` (`person`, `hangar`, `agent`, `unknown`) e, quando já existia, `origin` (`person`, `session`) | Cada mensagem nova que o servidor de destino aceitou para o agente |
| `session_opened` (faixa) | `provider`, `surface`, `model` (veja "Modelo" abaixo; sessão sem modelo escolhido sai `default` em todo agente), `effort`, `permission`, `opened_by` (`person`, `agent`, `restore`, `scheduled`, `other`), e sim/não para `restore`, `jev`, `prewarm`, `worktree` | Sessão que você abriu, com o tempo que levou. `opened_by` diz quem pediu: você pela tela, um agente (pedido com sessão criadora, pelo MCP ou pelo `hangar-send --new` de dentro de uma sessão), a restauração depois de reboot ou uma tarefa agendada. Sessão aberta por convidado não conta |
| `feature_used` | `feature` (código da lista `FEATURE_ROUTES` ou `session.upload`) | Ação sua que deu certo, como renomear, buscar ou enviar um anexo. Leituras que os apps repetem sozinhos (lista, conversa, status) não contam |
| `mcp_tool` | `tool` (nome da tool do MCP `hangar`), `error` (sim/não) | Chamada de tool do MCP `hangar` por um agente. Sessão de convidado com login não conta |
| `voice_call` (faixa) | `end` (`stopped`: acabou sem falha; `device_gone`, `engine_gone`: o aparelho ou o motor da voz sumiu; ou o código da falha que a encerrou: `microphone`, `speaker`, `app_server`, `realtime`, `account_without_voice`, `network`, `timeout`, `audio_stopped`, `closed`, `audio_lost`, `google_open`, `google_closed`) | Duração da chamada de voz e como ela acabou |
| `dictation` (faixa) | `route` (`ditado`, `relimpar`, `sessao`), `status` (`ok`, `warning`, `error`, `cancelled`), `provider` (`openai`, `groq`, `elevenlabs`, `whisper_cpp`, `other`; o nome que você deu ao serviço não sai), `audio` (duração do áudio: `lt5s`, `lt15s`, `lt30s`, `lt1m`, `lt2m`, `ge2m`, ou `unknown` quando não dá para ler a duração) | Ditado, com o tempo total. WAV e MP4/M4A informam a duração pelo cabeçalho. Sem transcrição (cancelado antes do serviço), sem `provider` |
| `turn_finished` (faixa) | `provider`, `surface`, `model` (o que a resposta usou, veja "Modelo"; troca por `/model` no meio da sessão aparece na resposta seguinte), `effort` (`default`: o do agente, `none`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`, `ultra`, `off`), `tier` (modo rápido: `standard`, `fast`, `priority`, `ultrafast`, `flex`), `permission` (`default`, `accept_edits`, `plan`, `bypass_permissions`, `dont_ask`, `auto`, `manual`, `yolo`, `full_access`, `ask_for_approval`, `approve_for_me`, `workspace_write`, `read_only`), `plan` (sim/não), `outcome` (`completed`, `failed`, `interrupted`), `subagents` (sim/não: a resposta chamou subagente), `length` (`lt30s`, `lt1m`, `lt2m`, `lt5m`, `lt10m`, `lt30m`, `lt1h`, `ge1h`: a faixa de tempo para em 30 s). Campo que o agente não informa, ou que o transcript não deixou ler, sai `unavailable`; `model`, `effort` e `tier` são exceção: sem o transcript, saem do que a lista da sessão mostra, e só sem ela viram `unavailable` | Turno do agente, do começo do trabalho até parar, só em sessão que você abriu ou para a qual escreveu desde a subida do servidor, começado nesta vida do servidor e no período de coleta e visto terminar na hora |
| `turn_tokens` | `provider`, `model` (os do `turn_finished`), `kind` (`input`: entrada sem cache; `cache_read`; `cache_write`; `output`; `reasoning`), `band` (`0`, `lt1k`, `lt10k`, `lt100k`, `lt1m`, `lt10m`, `ge10m`, ou `unavailable` quando o agente não informa aquele tipo, nunca zero) | Os tokens de cada turno contado no `turn_finished`, um contador por tipo. O número exato não sai |
| `memory_use` | `provider`, `action` (`search`: busca do agente; `read`; `save`; `forget`; `recall`: consulta automática pelo pedido da conversa; `brief`: notas postas no início da conversa), `result` (`hit`; `empty`: nenhum resultado), `layer` (`projeto`, `pessoal`, `conhecimento`), `band` (total do dia da combinação: `lt10`, `lt100`, `lt1k`, `ge1k`) | Retrato diário do uso da memória privada pelos agentes: uma linha por combinação usada no dia, sempre com contagem 1; o número exato não sai. O pacote de cada dia UTC leva o dia anterior no fuso da máquina, já fechado; dia em que o servidor não rodou no dia seguinte fica sem retrato, e dia que começou antes da coleta sai vazio. Ação do dono pela página e importação não contam. Projeto, nota, texto buscado e título nunca saem |
| `link_return` | `result` (`delivered`; `notice_rate_limited`, `notice_no_answer`, `notice_unchecked`: o pai recebeu o aviso no lugar da resposta; `maybe_delivered`; `turn_unknown`, `too_old`, `no_transcript`, `refused`; e `api_error`, `history_failed`, `unreachable`, que tentam de novo e contam uma vez por minuto), `remote` (sim/não: o pai é de outra máquina) | Resposta de uma filha ligada devolvida ao pai, ou por que não voltou |
| `session_placed` | `outcome` (`here`, `elsewhere`, `refused`), `reason` (`same_folder`, `unpublished`, `plain_dir`, `project_rule`, `local_within_limits`, `least_loaded`, `no_candidate`, `not_balanced`), `clone` (sim/não) | Sessão que você pediu com a escolha automática de máquina: onde ela ficou e por quê. A sugestão que a tela mostra antes não conta; máquina e projeto não saem |
| `machine_move` | `result` (`requested`, `refused`, `completed`, `undone`, `failed`, `back_here`), e no fim da mudança `provider`, `surface` e `conversation` (`native`: a conversa inteira; `summary`: só o resumo; ausente quando o pacote não chegou a ser montado); `code` na recusa (o da outra máquina quando foi ela que recusou), no `undone` e no `failed` (código da lista do servidor; fora dela, `other`); `stage` no `undone` e no `failed` (`checking`, `waiting_idle`, `parked`, `packed`, `sent`, `opening`, `restoring`, `recovery`, ou a etapa da outra máquina: `package`, `clone`, `name`, `git`, `resolve`, `files`, `conversation`, `open`, `envelope`, `queue`, `target`); `forced` (sim/não) no `back_here` | Sessão que você mandou continuar em outra máquina, contada na máquina de origem: o pedido aceito ou recusado, e como acabou. `completed`: a outra máquina abriu e esta fechou a origem; `undone`: a sessão voltou a abrir aqui depois de uma falha ou do cancelamento na espera do turno (`machine_move_cancelled`); `failed`: nem a outra máquina abriu nem esta reabriu; `back_here`: o "Voltar aqui", com `forced` quando a outra máquina não confirmou o desfazer. Máquina, pasta, nome da sessão e id da mudança não saem |

`provider` é `claude`, `codex`, `pi`, `omp`, `kimi`, `antigravity`, `opencode` ou `other`.

#### Mensagens enviadas

Cada destino que aceita uma mensagem conta uma vez. Se dois dos três destinatários de um grupo
aceitarem, o total sobe em dois. A entrada na fila já conta, mesmo que você cancele depois. Repassar
a mensagem entre máquinas, mudar sua posição, agrupar, tentar entregar de novo ou confirmar a entrega
não soma outra vez. A resposta do agente tem contagem própria em `turn_finished`.

O campo `sent_by` indica quem fez o envio.

- `person` identifica uma mensagem sua pelo app ou uma entrada direta confirmada no terminal.
  O texto pode até começar com `[de: …]`.
- `hangar` identifica um envio automático, como aviso de pareamento, retomada, repetição de um
  objetivo, tarefa agendada ou retorno de uma filha ligada.
- `agent` identifica um recado que outro agente mandou, mesmo a seu pedido.
- `unknown` identifica um envio autorizado cuja autoria ficou em dúvida, por exemplo quando um
  cliente antigo não informa a origem.

O primeiro pedido de uma sessão também conta quando a abertura o aceita. A escolha automática do
momento de entrega preserva quem escreveu. O `hangar-send` de uma sessão pede ao servidor local a
confirmação de que a sessão é do dono e não está compartilhada. Sem essa confirmação, o recado
segue e fica fora da contagem. O servidor de destino recebe só a classificação para esse fim.
Se a fila de avisos de pareamento entre máquinas for restaurada após um reinício, o aviso segue
sem contagem porque a confirmação de autoria não é gravada no disco.

No terminal, o servidor usa os registros novos da conversa e os recibos da fila para reconhecer
uma entrada direta sem repetir o que o app já enviou. O Codex informa o item concluído na conversa
principal. Claude, Pi, omp, Kimi e Antigravity gravam as entradas no arquivo da conversa. A leitura
é local, mesmo com o chat fechado. Se não for possível distinguir um novo envio de uma repetição,
o contador pode ficar abaixo do total real. O histórico anterior à coleta não entra.
Quando o Claude junta várias entradas num registro, cada bloco de mensagem identificado pelo
agente conta separadamente. Quebras de linha dentro de um bloco não criam novos envios.

O servidor não atribui a digitação de um terminal compartilhado ao dono. Quando um convidado
digita nele, a contagem direta fica suspensa nessa execução do terminal, mesmo depois de retirar
o acesso, pois o agente pode aceitar o texto mais tarde.

Comandos de controle, seleções, aprovações, teclas e notas locais que não chegam como mensagem ao
agente ficam fora. Também ficam fora convidados, convites, pares externos e operações sem comprovação
de que pertencem ao dono. A coleta precisa estar ativa desde o início do envio até o aceite, sem
interrupção. O contador não leva texto, nome de sessão, identificador ou cabeçalho.

O painel mostra **Sem classificação** para `unknown`, para lotes sem `sent_by` e para valores que ainda
não conhece. A dimensão antiga `origin` continua no mesmo contador por compatibilidade. Ela usava o
prefixo da mensagem e misturava avisos e agentes, por isso não permite recuperar a autoria.
Versões novas cobrem mais formas de envio. Totais de períodos com versões diferentes não são
diretamente comparáveis.

#### Modelo

`model` vem de um catálogo fixo, igual para todo agente (o Pi e o omp rodam modelos de qualquer provedor, e o
Antigravity roda Claude): família com versão (`opus-5-5`, `sonnet-5-5`, `haiku-5-5`, `fable-5-2`, `gpt-6.2-sol`,
`gpt-6.2-astra`, `kimi-k3`, `kimi-for-coding`, `gemini-4-neon`, `gemini-3.8-flash`, `gemini-pro-orchestrator`,
`gemini-flash-worker`…), o apelido escolhido na abertura (`opus`, `sonnet`, `opusplan`, `best`) ou `default` quando
ninguém escolheu. O prefixo do provedor (`kimi-code/k3`), a janela (`opus[1m]`), a data e o esforço do fim
(`gemini-4-neon-high`) caem. Versão fora do catálogo sai pela família (`opus`, `gpt`, `kimi`, `gemini`, `deepseek`,
`qwen`, `glm`), e família desconhecida sai `other`, com o `provider` dizendo de qual agente veio: o id livre nunca sai.
Motor do `engines.json` sai `engine`, nunca o nome. No `turn_finished`, resposta que não disse o modelo e sessão sem
ele na lista saem `unavailable`.

#### De onde vem cada campo da resposta

No fim de cada turno, o servidor lê o transcript da sessão do ponto em que ele estava no começo do turno até o ponto
em que estava no fim, mais o trecho de 1 MiB logo antes do turno (onde o agente grava modelo, esforço e permissão
vigentes). Em sessão mais curta que isso, lê o arquivo inteiro antes do turno; em sessão mais longa, o que mudou fora
desse trecho sai `unavailable`, nunca o valor da abertura. Turno acima de 64 MiB não é lido. Só os campos abaixo saem; texto, ferramenta chamada, caminho e id de conversa não.

| Agente | Modelo e esforço | Modo rápido | Permissão e plano | Desfecho | Subagente | Tokens |
|---|---|---|---|---|---|---|
| Claude (com e sem terminal) | `message.model` e `effort` de cada resposta; sem `effort`, o da lista | `usage.speed` | `permissionMode` do pedido (`plan` é o plano) | resposta final, `[Request interrupted by user`, `isApiErrorMessage` | ferramenta `Agent`/`Task` | `usage` de cada mensagem uma vez; raciocínio do `thinking_tokens` |
| Codex | `turn_context` e `thread_settings_applied` | `service_tier` (ou o da sessão) | sandbox do `turn_context`; plano pelo `collaboration_mode` | `task_complete` (com `error`: falhou), `turn_aborted` | `spawn_agent` e itens de subagente | `turn_token_usage` do turno, só da conversa dona do arquivo; a entrada desconta o cache lido e o gravado, que o Codex soma nela |
| Kimi | `usage.record`, `profile.bind`/`config.update` (`thinkingEffort`) | não informa | `permission.set_mode`; sem ele, `manual` só quando o arquivo inteiro antes do turno foi lido; plano pelo `profileName` | `turn.ended` | ferramenta `Agent`/`AgentSwarm` | `usage.record` do agente principal; sem raciocínio |
| Pi e omp | `message.model`, `model_change`, `thinking_level_change` | não informa | não têm modo de permissão; plano pelo `mode_change` do omp | `stopReason` da última resposta | ferramenta `subagent` (Pi) e `task` (omp) | `usage` de cada resposta; raciocínio quando gravado |
| Antigravity | `model` de cada `PLANNER_RESPONSE`; esforço pelo fim do id | não informa | não informa | `status` da resposta, `ERROR_MESSAGE` | `invoke_subagent` | entrada, cache lido e saída; sem cache criado nem raciocínio |

Entre as ações contadas estão `session.auto_continue`, `session.baton`, `session.rename_suggestion`,
`session.codex_permissions`, `session.mod_press`, `placement.clone`, `limit_switch.config`, `plugins.update`, `plugins.enable`,
`plugins.disable`, `plugins.uninstall`, `plugins.marketplace_add`, `integrations.add` e `resource_catalog`.
O diário também reconhece as telas `anexos`, `conversa`, `integrations`, `servidores` e `work_review`, e no celular inclui `config.api-keys`, `config.limit-switch`, `config.company` e `config.group`. As rotas do cadastro central de chaves (`/api/api-keys`, `/api/api-keys/{}` e `/api/api-keys/bindings/{}`, módulo `api_keys`) e as rotas de Empresa no Hangar Connect (`/api/orgs*`, `/api/sessions/{}/org-share`, `/api/sessions/{}/org-pair` e `/api/sessions/{}/org-pair-request`) entram no catálogo do servidor pelos seus códigos de erro e módulos (`orgs`, `org`), sem segredos, nomes de empresas, contas ou recados.

### Erros

| Evento | Dimensões | O que conta |
|---|---|---|
| `session_open_failed` | `provider`, `code`, `cause` (a causa da tabela `HEALTH` quando o código é `erro_criacao_sessao`) | Sessão que você pediu e não abriu, também a recusada antes de começar (nome em uso, pasta fora do permitido, worktree) |
| `send_failed` | `code` | Mensagem recusada |
| `client_fatal` | `client`, `code` (tipo do erro, como `typeerror`; `panic` no desktop; `native_crash` na queda do código nativo do iPhone, que o iOS entrega pelo MetricKit na abertura seguinte e leva a tela em que o app estava, ou `startup` antes do primeiro quadro), e no celular `screen` (a tela pelo arquivo de rota do app, sem os nomes: `s.activity`, `config.sobre`, `home`, `startup` antes do primeiro quadro; tela fora da lista sai `other`) | Queda do app com horário comprovado. O texto do erro nunca sai |
| `diary_dropped` | `part` (`records`, `trail`) | Registros e passos fora dos tetos do formato ou do tamanho em bytes |

### Atualização

| Evento | Dimensões | O que conta |
|---|---|---|
| `update_finished` | `result` (`updated`, `updated_manual`, `up_to_date`, `failed`), `from` e `to` (versões), `channel`, `origin` (`manual`, `auto`, `other`) | Fim de uma atualização |
| `update_step` (faixa) | `step` (`download`, `swap`, `steps`, `restart`, `other`), `ok` (sim/não) | Tempo de cada etapa da atualização |
| `update_failed_code` | `code`, e com `update_step_failed`: `step` (o id do passo de `docs/atualizacoes/`, no formato `AAAA-MM-DD-nome`; outra forma sai `other`) e `step_exit` (`timeout`, `code_1`, `code_other`, `proof_missing`: rodou e não deixou a prova) | Código do erro da atualização que falhou. Quem conta é o servidor de pé depois da rodada: na falha de um passo, o da versão anterior, e os campos do passo só saem quando ela já os conhece |
| `update_check` | `result` (`up_to_date`, `available`, `failed`, `skipped`), `code` (na falha, o código do erro da leitura do índice, como `update_index_unavailable`, `update_index_unreachable` (rede ou servidor fora do ar) ou `update_no_platform`; em `skipped`, o portão que segurou: `not_package`, `test_server_bin`, `test_channel`, `automations_off`, `already_running`, `last_failed_hold`) | Cada volta da checagem automática de versão nova (de hora em hora). Separa a máquina que não acha versão nova da que não consegue ler o índice e da que nem pergunta |

### Máquinas, rede e lentidão

| Evento | Dimensões | O que conta |
|---|---|---|
| `peers` | `kind` (`lan`, `tailscale`, `connect`, `public`, `disabled`) | Uma vez por dia: quantas máquinas do `peers.json` há de cada tipo. O tipo é decidido na máquina; o endereço não sai |
| `connect_link` (faixa) | `step` (`ready`: o site da máquina respondeu de fora, ou, com o túnel por proxy HTTP ou SOCKS5, o certificado chegou com o endereço do dono aceito pelo serviço do Connect e o Caddy de pé, porque a conferência de fora não passa pelo proxy; senão o passo em que a ligação parou: `signing_in`, `registering`, `downloading_caddy`, `tunnel_login`, `starting_site`, `certificate`, `checking_outside`) | Do pedido de ligar a máquina ao Connect até o primeiro fim: pronta ou falha. Ligação desfeita no meio não conta, nem a começada com a coleta desligada ou antes de um aceite novo. Conta, máquina e endereço não saem |
| `client_route` (faixa quando há tempo) | `client`, `failed` (sim/não), e `route` (`principal`, `rede_local`, `tailscale`, `connect`) ou `code` da falha | Caminho que o app escolheu para chegar ao servidor |
| `server_startup` (faixa) | — | Tempo de subida do servidor |
| `server_startup_step` (faixa) | `step` (`listen`: porta aberta; `update_steps`: passos da atualização; `harness`: hooks e skills; `prepare_sessions`: sessões preparadas; `restore`: sessões com terminal restauradas), e na `restore` `restored` (`0`, `1`, `2-3`, `4-9`, `ge10`) | Cada etapa da subida, contada do nascimento do processo até ela terminar, uma vez por vida |
| `chat_open` (faixa) | `client`, e quando o app manda: `provider`, `surface`, `route` (`principal`, `rede_local`, `tailscale`, `connect`), `history` (itens carregados: `0`, `lt50`, `lt200`, `lt500`, `ge500`), `cache` (`warm`: a conversa já estava no aparelho; `cold`: veio do servidor), `load`/`cpu` e `mem_free` (veja "Estado da máquina nas medidas de tempo") | Tempo para abrir uma conversa |
| `list_return` (faixa) | `client`, `freeze` (maior congelamento da tela na volta: `lt50ms`, `lt100ms`, `lt300ms`, `lt700ms`, `lt2s`, `ge2s`), e com o app no binário que lê a memória `app_mem` (veja `app_memory`); sempre `uptime` e `chats_closed` | Só no celular: do toque em voltar numa conversa até a lista de sessões desenhada. Sair do app no meio não conta, nem a volta pelo gesto nativo, que só avisa o app depois da transição |
| `app_memory` | `client`, `app_mem` (memória que o sistema cobra do app: `lt300m`, `lt600m`, `lt1g`, `lt1_5g`, `lt2g`, `ge2g`), `mem_free` (memória livre do aparelho, só no Android), `uptime` (desde que o app abriu: `lt1m`, `lt10m`, `lt1h`, `lt1d`, `ge1d`), `chats_closed` (conversas fechadas desde a abertura: `0`, `1`, `2-3`, `4-9`, `ge10`), `warned` (sim: o sistema avisou que falta memória) | Só no celular: um retrato a cada 5 min com o app na tela e um quando o sistema avisa (o Android 14 e mais novos avisam raramente). O número exato fica no diário da máquina |

### Velocidade

Tempos de espera em faixas, contados pelo servidor. Sessão aberta por convidado não entra: o relógio só
acompanha a sessão que você abriu ou para a qual você escreveu desde a subida do servidor. Medida sem sinal
em 10 min cai, sem número.

| Evento | Dimensões | O que conta |
|---|---|---|
| `session_ready` (faixa) | `provider`, `surface`, `opened_by`, `prewarm` e `worktree` (sim/não), `model` (o catálogo do `session_opened`) | Do início da abertura até a sessão poder receber mensagem. Sem terminal (Claude, Codex, Antigravity), OpenCode e Codex com terminal: o agente diz que aceita mensagem ou começa a trabalhar. Pi, omp, Kimi e Antigravity com terminal: a tela mostra a caixa de entrada pronta ou o agente trabalhando. Claude com terminal: só quando a conversa foi aberta num app até 10 s depois do início da abertura, porque é o app aberto que faz o servidor ler a tela dele. Reserva pré-aquecida adotada: pronta na própria abertura |
| `session_open_step` (faixa) | `provider`, `surface`, `step` (`account`: conta e reconciliação; `worktree`: criar a worktree; `validate`; `trust_folder`: confiar na pasta; `prepare_command`; `create_terminal`; `clear_previous`: estado da vida anterior; `agent_up`: o servidor ligou no agente, hoje só o app-server do Codex com terminal; `ready_wait`: do lançamento, ou do `agent_up`, até a sessão aceitar mensagem; `other`) | Cada etapa da abertura que você pediu, do mesmo jeito que o diário da abertura as grava. A etapa dura até a seguinte começar. A worktree vem antes do relógio do `session_ready`; a reserva pré-aquecida não tem `ready_wait` |
| `session_first_send` (faixa) | `provider`, `surface` | Só sessão aberta por um agente sem primeira tarefa: do início da abertura até a primeira mensagem de outra sessão chegar ao agente (a linha da fila confirmada na conversa, não a resposta do envio). A primeira tarefa da abertura não passa pela fila e fica de fora |
| `send_ack` (faixa) | `provider`, `surface` | Da mensagem que você mandou pela API até o agente confirmar que recebeu: a parte do Hangar na resposta. Mesmas regras do `first_reply` (orientação no meio do turno e comando não contam), e a confirmação precisa chegar até 15 s depois do envio |
| `first_reply` (faixa) | `provider`, `surface`, `model` e `effort` (o catálogo e a lista do `session_opened`, lidos da sessão) | Da mensagem que você mandou pela API até o primeiro texto da resposta, contada quando o agente confirma que recebeu (até 15 s depois do envio e antes de qualquer texto dele). Comando (`/cost`), orientação no meio do turno, mensagem de convidado e de outro agente pelo MCP não contam. Sem terminal e Codex com terminal: sempre. Claude com terminal: só com a conversa já aberta num app antes da mensagem, porque é o app aberto que faz o servidor ler a prévia. Pi, omp, Kimi e Antigravity com terminal: não medem (a prévia deles também só existe com a conversa aberta, e começa a ser lida no meio da resposta) |
| `app_ready` (faixa) | `client`, e quando o app manda: `route` (como no `chat_open`), `servers` (servidores cadastrados no app: `0`, `1`, `2-3`, `4-9`, `ge10`), `load`/`cpu` e `mem_free` | Do app começar a abrir até a lista de sessões aparecer pela primeira vez, uma vez por abertura. Desktop: do início do processo até a lista desenhada. Celular: do carregamento do JavaScript até a primeira lista do servidor ativo, sem o tempo da tela de abertura do sistema. Primeira lista que falhou não conta |

### Estado da máquina nas medidas de tempo

Para separar a lentidão do Hangar da máquina sobrecarregada, as medidas de tempo levam o estado da máquina
que mediu, lido quando a medida termina, nas mesmas faixas do retrato da falha. São no máximo duas dimensões:

- `load`: carga de 1 min dividida pelos núcleos (`lt0_5`, `lt1`, `lt2`, `ge2`). O Windows não tem carga
  média: no lugar vai `cpu`, o uso do processador nos últimos 5 s (`lt50`, `lt80`, `ge80`);
- `mem_free`: memória livre em porcentagem da total (`lt5`, `lt10`, `lt20`, `lt40`, `ge40`).

O servidor põe o estado dele em `session_opened`, `session_ready`, `session_open_step`, `session_first_send`,
`send_ack`, `first_reply`, `turn_finished`, `dictation`, `server_startup` e `server_startup_step`. No
`chat_open` e no `app_ready`, o desktop nativo manda o da máquina dele (no Windows, só `mem_free`); o app do
celular não manda. Leitura que falhou fica de fora, e nenhum número exato sai: o servidor põe nas faixas.
Medida de versão anterior vem sem essas dimensões.

### Preferências

Uma vez por dia (UTC), com o aceite do escopo 3, o servidor conta as preferências dele, e o app do PC
e o do celular mandam ao servidor ativo (nunca a um convite) o retrato das preferências daquele
aparelho. O mesmo aceite da opção B cobre esse retrato: não há segundo aviso. O servidor confirma o
retrato do app em `POST /api/telemetry`, fora do diário. Só aceita o período de coleta ativo e uma
captura do dia UTC da chegada, com até um minuto de diferença para o futuro. Envio atrasado não ocupa
a vaga do dia nem reabre pacote fechado. Cada par vira um contador `settings` com `client`
(`native`, `ios`, `android` ou `server`), `setting` e `value`. O servidor conta no máximo um
retrato por dia de cada app e aparelho: o app manda junto o id aleatório que já guarda para as
novidades da atualização. A marca do aparelho e os contadores são gravados juntos no arquivo local do
dia antes da confirmação; o id não entra no pacote. Preferência fora da tabela é descartada; valor
fora da lista sai `other`. Nome de fonte, cor escolhida, modelo e qualquer número não saem.

As contagens de preferências são por máquina servidora, não por pessoa nem por aparelho único: cada
servidor manda no próprio pacote os retratos que contou. Tanto o celular quanto o desktop podem
mandar uma vez por dia a cada máquina que ficou ativa naquele aparelho, desde que ela tenha aceitado
o aviso. Se um celular ou PC alternar entre três máquinas no mesmo dia, pode aparecer nas três.

| `setting` | Valores | De onde |
|---|---|---|
| `theme` | `auto`, `light`, `dark`, `desktop` | PC, celular (`system` do celular sai `auto`) |
| `panels` | `attached`, `floating` | PC |
| `window_layout` | `sheet`, `divided`: as barras num plano só com o conteúdo numa folha, ou uma linha entre as áreas | PC |
| `palette` | `classic`, `neutral` | PC, celular |
| `background` | `plain`, `texture`, `aurora`, `image`, `desktop` | PC, celular (o liso do celular sai `plain`; o fundo com luz do PC sai `aurora`) |
| `background_effect` | `none`, `dither`, `ascii`, `halftone`, `scanlines` | PC, celular |
| `wallpaper` | `window`, `glass` | PC |
| `surface_material` | `glass`, `opaque` | PC |
| `reading` | `auto`, `none`, `text`, `sheet` | PC, celular |
| `font` | `system`, `mono`, `custom` (outra fonte instalada; o nome não sai) | PC |
| `code_font` | `jetbrains_mono`, `system`, `custom` | PC |
| `text_size` | `small`, `normal`, `large`: menor, igual ou maior que o tamanho de fábrica do app | PC, celular |
| `compact_style` | `on`, `off`: a aparência é a do atalho "Estilo compacto" | PC |
| `tool_look` | `classic`, `chips`, `tree`, `terminal`, `claude_desktop`, `steps` (só PC) | PC, celular |
| `thinking_tools` | `none`, `search`, `all` | PC, celular |
| `thinking_collapsed`, `task_list`, `table_chart` | `on`, `off` | PC (`task_list` e `table_chart` também no celular) |
| `ask_highlight` | `accent`, `amber` | PC, celular |
| `answer_buttons` | `subtle`, `prominent`: os botões das letras sob as perguntas da resposta | PC, celular |
| `delivery` | `queue`, `direct`, `jev`, `conversation` | PC, celular |
| `hands_free` | `on`, `off` | PC, celular |
| `navigation` | `tabs`, `bottom_tabs`, `conversations`, `sidebar` | PC |
| `sidebar_compact`, `tabs_full` | `on`, `off` | PC |
| `tab_width` | `classic`, `auto`, `custom` (a largura digitada não sai) | PC |
| `music_player` | `card`, `strip`, `hidden`: o player do PC em cartão, numa faixa ou escondido | PC |
| `sidebar_height` | `full`, `content` | PC |
| `sidebar_group` | `none`, `project`, `machine` | PC |
| `session_order` | `auto`, `manual`: a ordem das sessões automática ou escolhida à mão | PC, celular |
| `list_group` | `none`, `server`, `project` | celular |
| `list_organize` | `sessions`, `conversations` | celular, só versões antigas: a opção saiu em 26/12/2026 |
| `home_screen` | `sessions`, `new_conversation` | celular |
| `tablet_bar` | `left`, `bottom`, `top` | só tablet |
| `language` | `system`, `pt`, `en` | PC, celular |
| `tips` | `on`, `off` | PC |
| `tour` | `done`, `skipped`, `none` | PC |
| `conversation_beta`, `code_mode` | `on`, `off` (opções da tela Beta, guardadas no servidor) | servidor |
| `default_provider` | `claude`, `codex`, `pi`, `omp`, `kimi`, `antigravity`, `opencode` | servidor |
| `default_effort` | `unset`, `off`, `none`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`, `ultra` (o padrão salvo do agente padrão) | servidor |
| `auto_report` | `on`, `off`, `unanswered` | servidor |
| `dictation_org` | `none`, `harness`, `external_api` | servidor |
| `dictation_provider` | `openai`, `groq`, `elevenlabs`, `whisper_cpp`, `none` (o primeiro serviço da lista; `groq` é a chave Groq antiga, sem lista) | servidor |
| `connect`, `computer_use` | `on`, `off` | servidor |
| `whatsapp` | `installed`, `no` | servidor |
| `row_layout` | `default`, `custom`: a linha das sessões (barra lateral e abas; no celular, a lista e as abas do tablet) no padrão ou mudada no editor | PC, celular |
| `row_sidebar_lines`, `row_conversations_lines` | `base`, `plus_one`, `plus_two`: linhas acrescentadas na barra lateral ou no modo Conversas | PC |
| `row_list_lines` | `three`, `four`, `five`: quantas linhas a lista de sessões tem | celular |
| `row_sidebar_group_lines`, `row_conversations_group_lines`, `row_list_group_lines` | `tree`, `strip`, `none`: como as sessões do grupo se ligam ao cabeçalho | PC, celular |
| `row_sidebar_mark`, `row_conversations_mark`, `row_tabs_mark`, `row_list_mark` | `large`, `small`, `none` | PC (`row_list_*` no celular; `row_tabs_*` também no tablet) |
| `row_sidebar_state`, `row_conversations_state`, `row_tabs_state`, `row_list_state` | `auto`, `badge`, `end`, `text` | PC, celular |
| `row_sidebar_ring`, `row_conversations_ring`, `row_tabs_ring`, `row_list_ring` | `on`, `off` | PC, celular |
| `row_sidebar_height`, `row_conversations_height`, `row_tabs_height`, `row_list_height` | `fit`, `same` | PC, celular |
| `row_sidebar_<peça>`, `row_conversations_<peça>` | `line1` a `line5`, `hidden`: em que linha da barra lateral ou do modo Conversas a peça está | PC |
| `row_list_<peça>` | `line1` a `line5`, `hidden`: em que linha da lista de sessões a peça está | celular |
| `row_tabs_<peça>` | `main`, `below`, `plate`, `hidden`: onde a peça está na aba | PC, tablet |
| `row_sidebar_<opção>`, `row_conversations_<opção>` | `on`, `off`: melhoria opcional da lista ligada na barra lateral ou no modo Conversas | PC |
| `row_tabs_<opção>` | `on`, `off`: só `group_colors`, `group_rows_trim`, `row_ask_fill`, `current_tool`, `hide_child_tags` e `hide_child_count`, as que a aba oferece | PC |
| `list_<opção>` | `on`, `off`: melhoria opcional da lista ligada na Aparência; só as que o celular oferece | celular |
| `jev` | `configured`, `no` (só se há chave; a chave não sai) | servidor |

`<opção>` é uma destas, todas desligadas de fábrica: `group_colors` (cor por grupo), `machine_remote_only` (máquina só quando é de fora), `group_rows_trim` (enxugar linhas do grupo), `row_ask_fill` (destacar quem aguarda resposta), `collapsed_summary` (resumo no grupo recolhido), `filter_chips` (chips de filtro), `row_compact` (lista compacta), `collapse_all` (botão recolher todos), `current_tool` (o que está fazendo agora), `hide_child_tags` (esconder as filhas na borda da aba, só nas abas do PC), `hide_child_count` (esconder o contador de filhas, só nas abas do PC).

`<peça>` é uma destas (o celular não tem `number`): `number`, `no_terminal`, `badges`, `group`, `review`, `questions`, `orphan`, `engine`, `sync`, `diff`, `context`, `model`, `plan`, `loop`, `limit`, `dirty`, `working_time`, `children`, `ports`, `cost`, `waiting`, `queue`, `account`, `time`, `summary`, `machine`, `folder`, `branch`, `repo`. O nome sempre aparece e não vai.

O canal de atualização não entra aqui: ele já vai em `env` em todo pacote.

### Ambiente da máquina

Lido na subida e uma vez por dia, vai em `machine` de cada pacote.

No receptor, `/panel/data` conta os donos distintos em `period.owners` e agrega o último pacote de
cada máquina no período em `machine_env`. A instalação ausente aparece como `unknown`. As CLIs
instaladas aparecem como `cli_installed`, com o nome da CLI, sem separar por versão.

| Chave | Valores |
|---|---|
| `os`, `os_name`, `os_version` | `linux`, `windows` ou `macos`; no Linux a distribuição de uma lista fechada (`arch`, `cachyos`, `ubuntu`, `debian`, `fedora`…, outra sai `other`), no Windows `windows_10` ou `windows_11`; a versão só em números (`24.04`, o build do Windows) |
| `cpus` | `1-2`, `3-4`, `5-8`, `9-16`, `17-32`, `ge33` núcleos |
| `ram_total` | `lt4g`, `4-8g`, `8-16g`, `16-32g`, `32-64g`, `ge64g` |
| `mux`, `mux_version` | `tmux`, `psmux` ou `none`, e a versão em números |
| `file.launcher`, `file.hooks`, `file.current`, `file.service` | `present` ou `missing`: o lançador e a cópia dos hooks em `~/.hangar/bin`, o `~/.hangar/current` e o que sobe o servidor (a unit do systemd, o `.vbs` da tarefa do Windows ou o agente do launchd). O caminho não sai |
| `cli.claude`, `cli.codex`, `cli.pi`, `cli.omp`, `cli.kimi`, `cli.antigravity`, `cli.opencode` | versão em números, ou `absent` |
| `accounts.<provider>` | contas da máquina por provedor: `0`, `1`, `2-3`, `4-9`, `ge10` |
| `connect`, `tailscale` | `on`, `off` |

### Retrato da falha

Na primeira e na última vez de cada falha. Só entram as chaves que se aplicam. A falha que um app
entrega mais de 30 s depois de acontecer leva só `up`: o resto já seria o estado de outra hora.

| Chave | Valores |
|---|---|
| `up` | servidor de pé há `lt1m`, `lt10m`, `lt1h`, `lt1d`, `ge1d`; `down` quando a falha da tela aconteceu com o servidor fora |
| `mem_free` | memória livre: `lt5`, `lt10`, `lt20`, `lt40`, `ge40` (%) |
| `disk_free` | disco livre da pasta do usuário: `lt1g`, `lt5g`, `lt20g`, `ge20g` |
| `load`, `cpu` | carga de 1 min por núcleo (`lt0_5`, `lt1`, `lt2`, `ge2`); no Windows, uso do processador nos últimos 5 s (`lt50`, `lt80`, `ge80`) |
| `swap_used` | swap em uso: `none` (sem swap), `lt10`, `lt50`, `lt90`, `ge90` (%) |
| `step`, `health_reply` | queda do servidor: a última etapa da subida que a vida terminou (`start` antes de qualquer uma, `listen`, `update_steps`, `harness`, `prepare_sessions`, `restore`) e, no Windows, o que a saúde respondeu ao lançador na rodada em que ele encerrou o servidor travado (`refused`, `timeout`, `closed`, `not_http`: outro programa na porta, `http_error`, `no_address`) |
| `stop_cause` | parada de fora do Hangar: o sinal ou o evento do console (`sigterm`, `sigint`, `ctrl_c`, `ctrl_break`, `ctrl_close`, `ctrl_logoff`, `ctrl_shutdown`) ou `none` |
| `credential`, `access_left`, `login_left` | renovação do login do Claude: onde o login mora (`file`, `no_file`, `unreadable`, `keychain`, `cleared`: o CLI apagou os tokens) e quanto falta para o acesso e a renovação vencerem (`none`, `expired`, `lt1h`, `lt24h`, `ok`); a conta não sai |
| `sessions`, `working`, `sessions.<provider>.<terminal\|headless>` | sessões vivas, trabalhando e por provedor e superfície, nas faixas de contagem |
| `psmux_version` | na queda da leitura direta do psmux: `below_min` (abaixo da 3.3.8), `min_or_newer` ou `unreadable` (o `-V` não respondeu ou não traz a versão do psmux); o texto do `-V` não sai |
| `psmux_mismatch` | na divergência entre a leitura direta do psmux e a do CLI: `cli_failed`, `empty_servers`, `non_utf8`, `crlf`, `trailing_newline`, `line_count`, `order` ou `field_diff`; a saída bruta nunca sai |
| `frame_0` … `frame_7` | na queda nativa do iPhone (`native_crash`): até oito quadros da pilha, de cima para baixo, como `<biblioteca>:<deslocamento em hex>` (`react:2158a8`, `hangar:584c`), sem as bibliotecas do sistema que só lançam e despacham (`*.dylib`, `dyld`, `CoreFoundation`, `Foundation`, `UIKitCore`, `GraphicsServices`, `QuartzCore`). Com o dSYM da mesma versão, o endereço diz a função; quadro fora desse formato sai `other`; no servidor travado (`server_stalled`), só os endereços do próprio `hangar-server` (`hangar-server:3399ef0`), sem conteúdo, argumento nem caminho |
| `browser_verb` | nas falhas das ferramentas MCP do navegador embutido (`browser`, `browser_batch`, `browser_open`): o verbo fechado que falhou (`snapshot`, `click`, `fill`, `eval`, `goto`, `open`…; fora da lista sai `other`); argumentos e URLs nunca saem |
| `provider`, `surface`, `model`, `state`, `cli` | da sessão da falha: provedor, superfície, modelo do catálogo (motor sai `engine`; `unavailable` quando a lista não sabe o modelo, como no Codex, Kimi, Pi e omp), estado (`working`, `idle`, `awaiting_input`) e versão da CLI dela |
| `client`, `client_version`, `runtime`, `resumed` | falha de app: qual (`ios`, `android`, `native`, `pwa`), a versão em números (o celular e o desktop nativo mandam em toda linha), no celular o número do binário (`runtime`, o `native-N` sem o prefixo, que a atualização pelo ar não troca) e se ele tinha acabado de voltar à tela (`lt5s`, `lt30s`, `no`) |
| `accounts`, `no_login`, `spent`, `quota_unread`, `full` | troca de conta sem folga: quantas contas havia e quantas sem login, gastas, com cota não lida e cheias |
| `exit`, `panic_at` | como o processo terminou (`code_0`, `code_1`, `sigkill`…; na queda do servidor, a última saída do processo principal no journal do systemd ou o código que o lançador do Windows viu, com violação de acesso e estouro de pilha em `sigsegv` e a parada do `abort` em `sigabrt`) e o lugar do pânico no código do Hangar (`crates.hangar-server.src.<arquivo>:<linha>`, ou `dependency`; nunca a mensagem). O app de desktop manda o lugar da própria queda no `app.crash` (`desktop-native.src.<arquivo>:<linha>`, `crates.<crate>…` ou `dependency.<crate>`, a biblioteca de fora onde caiu). O app do iPhone manda no `app.crash` da queda nativa (`native_crash`) o sinal em `exit` (`sigabrt`, `sigtrap` do erro fatal do Swift, `sigbus`, `sigsegv`, `sigkill`, `signal_other` ou `none`) e os quadros do código do app em `frame_0` a `frame_7`; motivo e nome da exceção ficam no aparelho |

### Causa

Cada falha leva em `causa` um código de lista fechada, decidido onde ela nasce. As listas estão em
`events.rs`: `HEALTH` (falhas do servidor, abaixo), `MCP_CAUSES` (por que uma ferramenta do MCP não
concluiu: app desktop fechado, página fechada, sessão sem navegador, Jev desligado ou sem configuração, máquina
do par fora…; a recusa do navegador com a causa que o app mandou, como `eval_exception`, `navigation_failed`, `tabs_full`
ou `input_not_delivered` e `focus_not_editable` (as recusas do próprio canal do app, como `command_too_large`, `token_refused`, `bad_request`,
`login_not_finished` e `shot_write_failed`, e `unclassified` para a recusa ainda sem código próprio), e `app_without_code` quando o app é antigo e não manda causa; nas falhas das ferramentas do navegador, o retrato leva também `browser_verb`; o navegador não pronto pela
etapa em que parou, `browser_not_ready_no_record`, `browser_not_ready_stale_record` ou `browser_not_ready_url_failed`;
o `html_render` pelo código `erro_pagina_*` da recusa; o `browser_goal` que o Jev terminou com erro, `goal_failed`)
e `CLIENT_CODES` (o que os apps dizem de uma falha de rede: `rede`, `timeout`, `silencio`, `servidor_fechou`, o status exato como `http_409` ou `http_503`, e `http_4xx`/`http_5xx` só para status
fora da lista…; e `page_exception`, do evento `page.exceptions`, quando uma página da conversa lançou erro de script no
app de desktop: só a contagem por vida da página, nunca a mensagem; no celular, o aviso de envio à IA que não abriu ou
não gravou o aceite, `ai_consent_host_missing`, `ai_consent_present_timeout` e `ai_consent_save_failed`, dos eventos
`ai_consent.*` de mesmo nome, e o pedido de câmera do leitor de QR que falhou, `camera_permission_request_failed`, do
evento `login.camera_request_failed`). Na falha de tela sem código do servidor, a causa é a classe que o app decidiu (`ERROR_CLASSES`: `tls`,
`unreachable`, `timeout`, `cancelled`, `route_unproven`, `server_starting`, `json_invalid`, `http_404`…), pelo tipo do
erro; o texto do erro não sai do aparelho.

### Falhas que o servidor percebe sozinho

Sem ação do dono por trás, com o horário de quando aconteceram. A queda do servidor que não gravou a
parada leva a hora da subida que a viu, nunca a do começo da vida que caiu. Uma linha por minuto no
máximo, por sessão e código. O plugin não reconhecido é a exceção: sai uma vez por processo, causa e
episódio (sem recusa por 10 s, a próxima é outro), e só quando a recusa dura 30 s (a da subida, com o
vínculo ainda chegando, não sai).

| Código | O que é | Causas |
|---|---|---|
| `state_facts_unavailable` | o estado da sessão não pôde ser lido | vínculo da sessão perdido ou trocado, plugin ou pergunta ilegível, tempo esgotado… |
| `terminal_observacao_falhou` | a tela do terminal não pôde ser lida | tempo esgotado, observador caiu, erro de entrada e saída, multiplexador recusou… |
| `permission_observe_failed` | o modo de permissão não se confirmou | captura velha, modo não confirmado ou desconhecido… |
| `plugin_identity_missing` | o plugin do Claude não foi reconhecido | chave de nenhuma sessão (`key_not_found`), processo que sobreviveu à sessão (`orphan_process`), sessão aberta que não valeu para o pedido (`unbound_*`, abaixo da tabela), nome diferente, adoção recusada, servidor ainda sem o estado (`source_unbound`, `runtime_absent`) ou outra falha da fonte (`source_failed`)… A reserva pré-aquecida à espera da adoção não é falha e não sai. |
| `work_review_refresh_failed` | a revisão do trabalho não foi relida | conector fora, tempo esgotado, login pedido… |
| `limit_switch_no_room` | limite batido e nenhuma conta com folga | nenhuma outra conta, sem login, todas gastas, cota não lida, todas cheias |
| `headless_processo_caiu`, `headless_caiu` | o processo sem terminal terminou sozinho | morto pelo sistema (`sigkill`), saída com erro, saída no meio do turno, sem login… |
| `psmux_direct_off` | a lista do Windows deixou de ler o psmux direto e voltou a abrir o `tmux.exe` | versão do psmux abaixo da 3.3.8 ou ilegível, resposta direta diferente da do CLI (com a classe em `psmux_mismatch`), servidor do psmux sem resposta ou com registro ilegível… (o código `psmux_direct_*`). Sai uma vez por motivo, até a leitura direta voltar |
| `server_exit` | o servidor caiu, também antes de ficar pronto (a vida que não chegou a atender, vista pela subida seguinte em até 1 h, com a hora em que nasceu) | falta de memória, pânico, sinal, código de saída, vigia do sistema (no Windows, o lançador que encerrou o servidor travado), reinício ou desligamento do sistema (`os_reboot`), lançador do Windows encerrado no mesmo boot sem gravar a saída (`launcher_gone`), falha ao acompanhar o processo no lançador (`launch_wait_failed`)… |
| `server_stalled` | no Linux com systemd, o aviso de vida ao sistema parou de sair; registrado uma vez por parada, pouco antes de o systemd encerrar o servidor | o que as threads do servidor faziam no segundo seguinte: `thread_running` (uma executando), `thread_disk` (uma presa no disco), `all_waiting` (todas esperando) ou `threads_unread`. O retrato leva em `frame_0` … `frame_7` onde a mais ocupada estava; a presa no disco pode não responder, e aí ele sai sem os endereços |
| `server_stopped` | o servidor foi parado sem o Hangar pedir (o reinício e a atualização do Hangar ficam fora) | `system`: sinal ou evento do console; `unknown`: parada sem causa gravada |
| `terminal_fallen` | o terminal de uma sessão foi encerrado pelo sistema | `out_of_memory`, `died` |
| `claude_refresh_failed` | a renovação do login de uma conta Claude falhou, uma vez por minuto por etapa e conta (`login_needed_*`, uma vez por credencial, até ela mudar ou o servidor reiniciar) | a etapa (`window_refresh`, `window_close`, `timeout`, `validate`…), `login_needed_missing`/`login_needed_expired` (sem token de renovação ou com ele vencido) ou `quick_cli` (a renovação rápida pelo CLI não trocou o token; a espera depois dela não conta) |
| `claude_login_lost` | o login de uma conta Claude foi recusado ou apagado, uma vez por minuto por conta (várias sessões na mesma conta contam uma vez) | quem viu a recusa: a sessão, com o código da API (`authentication_failed`, `api_401`, `wake_login_needed`, `relaunch_login_refused`, `oauth_org_not_allowed`…), ou `hangar_renewal` (o CLI que a renovação do Hangar rodou apagou o token). O retrato leva `credential` (`cleared` quando o CLI apagou o login), `access_left` e `login_left` |
| `erro_criacao_sessao` | a sessão pedida não abriu | pasta fora do permitido, tmux recusou, terminal fechou ao nascer, conta inválida… |

As causas `unbound_*` de `plugin_identity_missing` dizem qual conferência recusou a entrada aberta que tem a chave do plugin:

| Causa | O que é |
|---|---|
| `unbound_live_missing` | o ator ainda não publicou estado nenhum |
| `unbound_live_error` | o ator tem um erro gravado |
| `unbound_binding_missing` | o estado publicado veio sem vínculo |
| `unbound_binding_key` | o vínculo publicado é de outra chave |
| `unbound_binding_generation` | o vínculo publicado é de outra geração |
| `unbound_conversation_empty` | o vínculo, com ou sem terminal, não traz a conversa |
| `unbound_terminal_stale` | sessão com terminal cujo alvo é de outra chave, geração ou nome |
| `unbound_duplicate_name` | outra entrada aberta tem o mesmo nome |
| `unbound_other_provider` | a chave é de uma sessão de outro agente |
| `unbound_facts_refused` | o vínculo vale, mas a memória do plugin ou a das perguntas é de outra vida (a do plugin, também de nenhuma) |
| `unbound_facts_failed` | o vínculo vale, mas a memória do plugin ou a das perguntas não pôde ser usada |
| `unbound_not_listed` | a identidade vale agora: a procura pelo nome e pela lista não achou a entrada |

Elas contam como um episódio só por processo: a causa que muda no meio não recomeça os 30 s, e sai a do momento do
registro. `headless_unbound` é o nome único de antes desta separação: fica na lista só para as linhas já
gravadas pela versão anterior.

Além delas, o contador `server_warn` (`module`, `code`, `cause`) soma cada aviso e erro do log do servidor que traz um
código fixo da lista `WARN_CODES` (os `code = "…"` do próprio código, como `open_quota_no_room` ou `update_queue_unreadable`).
Na memória privada, `memory_depot_unavailable` indica que a limpeza do depósito ficou para a expiração
e `memory_sync_unavailable` indica falha ao gravar o estado da sincronização. Esses avisos não incluem
nomes de servidores, projetos, cartões ou conteúdo das notas.
`module` é o módulo de topo do servidor (`plugin`, `update`…) ou o crate. `cause` é o motivo, da lista fechada
`WARN_CAUSES`, tirado só do tipo do erro que o aviso carrega: o tipo do erro de arquivo ou de rede (`permission_denied`,
`not_found`, `already_exists`, `timed_out`, `io_error`…), a trava do `.claude.json` ocupada (`lock_busy`) ou largada por um
processo que morreu (`lock_abandoned`), causas fechadas de domínio (`empty_file`, `json_invalid`, `mcp_servers_invalid`,
`env_invalid`, `file_changed`, `file_displaced`, `not_migrated`, `config_unreadable`, `accounts_unavailable`,
`target_unavailable`, a recusa da API que escreve a memória: `billing`, `auth`, `parameter_refused`, `model_not_found`,
`prompt_too_long` e `request_invalid`, recusas `queue_*` da fila do runtime e classes de divergência do psmux) e o status HTTP de erro (`http_404`, `http_503`; os outros como `http_4xx` e
`http_5xx`). O `state_feed_binding_unavailable` (o estado de uma sessão aberta não provou a conversa) diz qual conferência
recusou: sem entrada da sessão no registro (`no_runtime_entry`), a recusa da entrada (`unbound_duplicate_name`,
`unbound_terminal_stale`, `unbound_conversation_empty`, `unbound_live_error`, `unbound_binding_key`,
`unbound_binding_generation`, como na tabela acima), estado do ator sem vínculo (`unbound_binding_missing`, também do Pi,
omp, Kimi e Antigravity), vínculo de outra conversa (`conversation_mismatch`), de outra vida do Pi, omp, Kimi ou
Antigravity (`life_mismatch`) ou a vista do ator de outra vida que a do registro (`live_binding_changed`). Sessão Claude
sem terminal abrindo (entrada sem estado do ator), parada ou encerrada com erro (fora do registro) não conta. Aviso que traz o erro só como texto sai `other`. Só esses nomes saem: a mensagem, o texto do erro, os
outros campos e o nome da sessão nunca são lidos.

### Falhas e trilha

- Tela: só eventos recebidos com autenticação do dono e horário original dentro da coleta. O
  servidor marca a origem em disco; um campo no corpo do cliente não muda essa decisão. O dia é
  calculado pelo horário UTC completo da linha, não pelo nome do arquivo local.
- Tela: o nome do evento vem de uma lista fixa dos nomes que os apps gravam; nome novo sai `other`, com `familia`
  (o prefixo do nome, de uma lista fixa: `sse`, `tour`, `update`…), para o servidor mais velho que o app ainda
  dizer de onde veio. O pedido do app à API (`acao`, `leitura`) e as falhas de rede (`api.sem_rede`, `sse.caiu`,
  `lista.falhou`) levam `action` com o código da rota (o catálogo do `feature_used`, as leituras da lista, da
  conversa e do canal ao vivo, como `session.history`, e as outras rotas que os apps chamam, pelo modelo da rota, como
  `sessions.permission_modes`), o status exato (`http_409`) só quando o servidor respondeu e, em `causa`, o código
  do servidor quando ele é conhecido (os `erro_*` fixos do servidor). Sem resposta, a falha leva só `codigo`
  (`timeout`, `rede`) e, quando o tipo do erro diz, `classe`. A falha que diz qual máquina caiu (`servidor.parado`) leva `alvo`:
  `self` (a aberta no app) ou `peer` (outra cadastrada). O desktop nativo manda as mesmas falhas, com `client`
  `native`. A rota, o texto do erro e a sessão não saem.
- HTTP: ação do catálogo de rotas e código fixo do servidor, sem URL, parâmetros nem resposta.
- MCP: só chamadas de uma sessão identificada pela chave, comprovadamente do dono e sem convidado,
  convite ou par de fora. Nome de ferramenta fora do catálogo vira `other`; argumentos e respostas
  não são lidos para a coleta.
- Servidor: as falhas da tabela acima, carimbadas pelo próprio servidor com o período de coleta.
- Toda linha leva a versão e o commit do binário que a escreveu; o pacote de uma versão só lê as dela.

### Linhas de aviso e erro do servidor

- Os avisos (`WARN`) e erros (`ERROR`) que o servidor escreve no próprio log depois do início da
  coleta vão no campo `logs` do pacote do dia: nível, módulo (`hangar_runtime::list`), mensagem limpa
  e quantas vezes apareceu. A captura guarda até 256 linhas à espera da limpeza; numa rajada maior,
  as que não cabem saem e somam `log_dropped`.
- A limpeza roda na máquina antes de gravar: trecho entre aspas vira `"…"`; as regras do "Reportar
  problema" tiram credenciais, IPs e nomes do Tailscale; caminho, URL, e-mail, nome de sessão (as
  vistas hoje e ontem, as dos specs e as de outra máquina em `máquina::sessão`), de repositório e
  worktree do Hangar, de conta e de máquina, `host:porta`, nome com ponto,
  identificador e número de 6 dígitos ou mais viram marcador (`<caminho>`, `<sessão>`, `<id>`…).
  Dos campos do evento só passam os de chave conhecida (`code`, `status`, `kind`…) com valor no
  formato de nome.
- Os nomes são relidos a cada lote; sem a lista de sessões e os nomes da máquina lidos, o lote não
  sai e soma `log_dropped`. Os avisos da própria telemetria ficam fora.
- Até 100 linhas distintas por dia: a linha nova acima disso só soma `log_dropped`. A mensagem acima
  de 300 caracteres é cortada e entra assim, sem contar como descarte. O parcial e o final levam o
  total do dia até ali, e o receptor troca as linhas do mesmo `batch_id`.
- O que foi capturado antes do aceite não entra, e a revogação apaga as linhas junto com a fila.

Fora das linhas limpas acima, o pacote não inclui texto de conversa, erro livre, saída de comando, pilha (fora os endereços da queda nativa e do servidor travado acima), caminhos, nomes de sessão,
conta, modelo de motor ou máquina, credenciais, e-mails, endereços nem conteúdo de convidado. Avisos
na tela e quedas não têm contador: as falhas do servidor saem pelos registros acima. O diário local,
o log bruto e o envio manual de relatório continuam separados.

## Quando sai

- A cada 15 min e no desligamento, o servidor grava os contadores e a projeção segura. Uma vez por
  hora envia o retrato parcial do dia UTC. Um dia com só falhas ou passos também gera pacote.
- Ao fechar o dia UTC, congela a projeção final em disco, antes do envio e da poda habitual do diário.
  O envio final espera até 1 h de forma aleatória. Os parciais e o final usam o mesmo `batch_id`;
  substituem o que chegou antes, sem somar, e um parcial atrasado não substitui o final.
- Sem rede ou com erro do receptor, o final tenta de novo após 1, 3 e 7 min e segue na fila se não
  for aceito. `400` dá baixa no lote rejeitado; `413` fica na fila com falha registrada. O corpo
  JSON é limitado a 2 MiB, cortando detalhes antes dos contadores.
- A fila guarda no máximo 14 arquivos de dias; passando disso, sai o mais antigo.

## Ver o que está guardado

- `~/.hangar/telemetry-v3/queue/<dia>.json`: contadores, linhas de log limpas, projeção e ID de cada dia do escopo 3, e as
  marcas privadas dos retratos do dia (máquinas, preferências do servidor e de cada app e o uso da memória, `memory_use`), gravadas
  junto com as contagens deles. As marcas não saem no pacote. É sempre o arquivo da versão que roda;
  o de uma versão anterior do mesmo dia fica em `<dia>_<versão>-<commit>.json` até ser enviado. O
  arquivo de antes da divisão por versão sai na primeira subida sem novo envio: o receptor fica com o
  último retrato que a versão antiga mandou.
- `~/.hangar/telemetry.json`: escolha de B em `option_b`, período de coleta e dois números aleatórios.
  O booleano legado `consent` permanece `false` ao aceitar B: uma reversão não autoriza logs antigos.
  Um "sim" sem escopo ou do escopo 2 sai do arquivo na subida, e a máquina fica sem resposta.
- `~/.hangar/telemetry-v3/once.json`: marcas do que só conta uma vez na coleta atual, como cada
  atualização. O emissor de B nunca importa a fila nem as marcas de versões anteriores.

No Windows, `~` é a pasta do seu usuário.

## Responder e mudar

- A telemetria vem ligada: máquina que nunca respondeu passa a enviar e, na abertura do desktop
  nativo e do Expo, mostra uma vez o cartão "O Hangar manda dados anônimos de uso", com o que vai e o
  que nunca vai. "Entendi" e "Desligar nas Configurações" marcam o cartão como visto (o segundo abre o
  ajuste). O `GET /api/telemetry` diz `notice: true` enquanto ninguém viu o cartão. A recusa gravada
  continua valendo e não volta a perguntar. O ajuste fica em "Contagens anônimas de uso" nas Configurações;
  o "Não enviar" do aviso aberto ali também grava a recusa da máquina ainda sem resposta.
- `GET /api/telemetry` anuncia `consent_scope: 3` e, ligada, o `snapshot_period` que os apps
  devolvem com o retrato. Para ligar: `PUT {"consent":true,"consent_scope":3}`, que vale para a
  opção B e para o retrato de preferências. Um sim antigo (sem escopo ou do escopo 2) não liga nada;
  o não antigo vale. Com servidor que anuncia só o escopo 2 ou nenhum escopo, o app mostra o aviso
  daquela versão (veja "Servidores legados"). Não há segunda tentativa sem escopo depois de uma
  recusa.
- `PUT {"consent":false}` revoga, mesmo de um cliente antigo, e apaga a fila de B e as das versões
  anteriores (`~/.hangar/telemetry/` e `~/.hangar/telemetry-scope-2/`). O que o receptor já recebeu
  não é apagado pela revogação.
- Se você recusar, o servidor manda uma única vez um aviso anônimo de que recusou (só o tipo da
  recusa, a versão, o sistema e o canal), e nada mais: `{"kind", "version", "os", "channel"}` em `POST /v1/declined`, com `kind`
  `declined` (a primeira resposta foi não) ou `revoked` (tinha aceitado e desligou). Sem
  `machine_id`, `owner_id`, lote nem dia; o receptor só soma 1 no dia em que recebe. A marca
  `refusal_reported` no `telemetry.json` faz o aviso sair uma vez por máquina, mesmo mudando de ideia
  depois. Não sai com `HANGAR_TELEMETRY=0`, `DO_NOT_TRACK=1`, CI ou `.env` ilegível, nem pedido de
  convidado. São até quatro tentativas em segundo plano; se nenhuma chegar, o código vai ao diário de
  uso e o aviso não é tentado de novo.

Sem resposta, a coleta liga na subida: o `telemetry.json` grava um aceite marcado como padrão
(`option_b.by_default`), que o primeiro sim desmarca. Com `HANGAR_TELEMETRY=0`, `DO_NOT_TRACK=1`, CI ou
`.env` ilegível, nada liga. Desligar depois do padrão manda o aviso de recusa como `declined`.

## Desligar pela máquina

Estas opções vencem a resposta dada no app e apagam a fila:

- `HANGAR_TELEMETRY=0` ou `DO_NOT_TRACK=1` no `.env` do Hangar: `~/.hangar/config/.env`, ou
  `backend/.env` em máquina ainda não migrada. O nome da variável vale em maiúsculas ou minúsculas.
- As mesmas variáveis no ambiente do processo do servidor. Exportar no seu shell **não alcança** o
  serviço do systemd nem a tarefa do Windows, que sobem o servidor sozinhos: use o `.env`.
- Em CI desliga sozinho: `CI`, `GITHUB_ACTIONS`, `GITLAB_CI` ou `JENKINS_URL` definidas (valor
  diferente de vazio, `0` ou `false`).

O servidor relê o `.env` antes de cada envio, na gravação periódica (15 min) e ao reiniciar. A linha de
Configurações informa se o ambiente desligou a coleta. Se o `.env` estiver ilegível, a coleta para e o
período é invalidado: os arquivos antigos podem ficar no disco, mas não voltam a ser enviados.

## Dono de várias máquinas

Para saber quantas máquinas cada pessoa usa, cada máquina tem um `owner_id` aleatório com a data em
que nasceu. Uma vez por dia ela pergunta às máquinas ligadas do seu `peers.json` qual é o dono delas
e adota o mais antigo. Máquina desligada ou com Hangar antigo não muda nada. Se você cadastrar a
máquina de outra pessoa no `peers.json`, as duas passam a contar como um dono só.

## Para onde vai

`https://telemetry.hangar.dev.br/v1/batch` (o aviso de recusa, `/v1/declined` do mesmo endereço), atrás do proxy da Cloudflare. O receptor é código aberto,
em [`services/telemetry-ingest`](../services/telemetry-ingest): grava o pacote num Postgres, não lê
IP, limita o corpo a 2 MiB e guarda evento ou valor que ainda não conhece em vez de
recusar. Os dados ficam 400 dias. Só o mantenedor do Hangar e quem ele convidar veem o resumo, na
página inicial do mesmo receptor (`https://telemetry.hangar.dev.br/`), com conta e senha.

## Servidores legados

Servidores que não anunciam `consent_scope` usam o aviso antigo: mandavam um pacote por dia com
contagens e linhas de aviso e erro do servidor. A limpeza antiga tirava caminhos, nomes de sessão,
contas, máquinas, e-mails, endereços, trechos entre aspas e identificadores; mesmo assim, parte do
texto do erro podia passar. Servidores que anunciam só `consent_scope: 2` usam o aviso de preferências
daquela versão: o mesmo pacote diário com as linhas limpas do log, mais o retrato de preferências do
servidor e dos apps. Nenhum dos dois é o comportamento da opção B descrito acima.
