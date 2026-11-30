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
| `message_sent` | `provider`, `surface` (`terminal`, `headless`), `steer` (sim/não), `origin` (`person`, ou `session` quando a mensagem é recado de outra sessão) | Mensagem que você mandou pelo app ou pela API |
| `session_opened` (faixa) | `provider`, `surface`, `model` (lista curta de modelos; motor do `engines.json` sai `engine`, nunca o nome), `effort`, `permission`, `opened_by` (`person`, `agent`, `restore`, `scheduled`, `other`), e sim/não para `restore`, `jev`, `prewarm`, `worktree` | Sessão que você abriu, com o tempo que levou. `opened_by` diz quem pediu: você pela tela, um agente (pedido com sessão criadora, pelo MCP ou pelo `hangar-send --new` de dentro de uma sessão), a restauração depois de reboot ou uma tarefa agendada. Sessão aberta por convidado não conta |
| `feature_used` | `feature` (código da lista `FEATURE_ROUTES` ou `session.upload`) | Ação sua que deu certo, como renomear, buscar ou enviar um anexo. Leituras que os apps repetem sozinhos (lista, conversa, status) não contam |
| `mcp_tool` | `tool` (nome da tool do MCP `hangar`), `error` (sim/não) | Chamada de tool do MCP `hangar` por um agente. Sessão de convidado com login não conta |
| `voice_call` (faixa) | — | Duração da chamada de voz |
| `dictation` (faixa) | `route` (`ditado`, `relimpar`, `sessao`), `status` (`ok`, `warning`, `error`, `cancelled`), `provider` (`openai`, `groq`, `elevenlabs`, `whisper_cpp`, `other`; o nome que você deu ao serviço não sai), `audio` (duração do áudio: `lt5s`, `lt15s`, `lt30s`, `lt1m`, `lt2m`, `ge2m`, ou `unknown` quando não dá para ler a duração) | Ditado, com o tempo total. WAV e MP4/M4A informam a duração pelo cabeçalho. Sem transcrição (cancelado antes do serviço), sem `provider` |
| `turn_finished` (faixa) | `provider` | Turno do agente, do começo do trabalho até parar, só em sessão que você abriu ou para a qual escreveu desde a subida do servidor, começado nesta vida do servidor e no período de coleta e visto terminar na hora |
| `session_placed` | `outcome` (`here`, `elsewhere`, `refused`), `reason` (`same_folder`, `unpublished`, `plain_dir`, `project_rule`, `local_within_limits`, `least_loaded`, `no_candidate`, `not_balanced`), `clone` (sim/não) | Sessão que você pediu com a escolha automática de máquina: onde ela ficou e por quê. A sugestão que a tela mostra antes não conta; máquina e projeto não saem |

`provider` é `claude`, `codex`, `pi`, `omp`, `kimi`, `antigravity` ou `other`.

Entre as ações contadas estão `session.auto_continue`, `session.baton`, `session.rename_suggestion`,
`session.codex_permissions`, `session.mod_press`, `placement.clone`, `plugins.update`, `plugins.enable`,
`plugins.disable`, `plugins.uninstall`, `plugins.marketplace_add`, `integrations.add` e `resource_catalog`.
O diário também reconhece as telas `anexos`, `conversa`, `integrations`, `servidores` e `work_review`.

### Erros

| Evento | Dimensões | O que conta |
|---|---|---|
| `session_open_failed` | `provider`, `code`, `cause` (a causa da tabela `HEALTH` quando o código é `erro_criacao_sessao`) | Sessão que você pediu e não abriu, também a recusada antes de começar (nome em uso, pasta fora do permitido, worktree) |
| `send_failed` | `code` | Mensagem recusada |
| `client_fatal` | `client`, `code` (tipo do erro, como `typeerror`) | Queda do app com horário comprovado. O texto do erro nunca sai |
| `diary_dropped` | `part` (`records`, `trail`) | Registros e passos fora dos tetos do formato ou do tamanho em bytes |

### Atualização

| Evento | Dimensões | O que conta |
|---|---|---|
| `update_finished` | `result` (`updated`, `updated_manual`, `up_to_date`, `failed`), `from` e `to` (versões), `channel`, `origin` (`manual`, `auto`, `other`) | Fim de uma atualização |
| `update_step` (faixa) | `step` (`download`, `swap`, `steps`, `restart`, `other`), `ok` (sim/não) | Tempo de cada etapa da atualização |
| `update_failed_code` | `code` | Código do erro da atualização que falhou |

### Máquinas, rede e lentidão

| Evento | Dimensões | O que conta |
|---|---|---|
| `peers` | `kind` (`lan`, `tailscale`, `connect`, `public`, `disabled`) | Uma vez por dia: quantas máquinas do `peers.json` há de cada tipo. O tipo é decidido na máquina; o endereço não sai |
| `client_route` (faixa quando há tempo) | `client`, `failed` (sim/não), e `route` (`principal`, `rede_local`, `tailscale`, `connect`) ou `code` da falha | Caminho que o app escolheu para chegar ao servidor |
| `server_startup` (faixa) | — | Tempo de subida do servidor |
| `server_startup_step` (faixa) | `step` (`listen`: porta aberta; `update_steps`: passos da atualização; `harness`: hooks e skills; `prepare_sessions`: sessões preparadas; `restore`: sessões com terminal restauradas), e na `restore` `restored` (`0`, `1`, `2-3`, `4-9`, `ge10`) | Cada etapa da subida, contada do nascimento do processo até ela terminar, uma vez por vida |
| `chat_open` (faixa) | `client`, e quando o app manda: `provider`, `surface`, `route` (`principal`, `rede_local`, `tailscale`, `connect`), `history` (itens carregados: `0`, `lt50`, `lt200`, `lt500`, `ge500`), `cache` (`warm`: a conversa já estava no aparelho; `cold`: veio do servidor; só o celular manda), `load`/`cpu` e `mem_free` (veja "Estado da máquina nas medidas de tempo") | Tempo para abrir uma conversa |

### Velocidade

Tempos de espera em faixas, contados pelo servidor. Sessão aberta por convidado não entra: o relógio só
acompanha a sessão que você abriu ou para a qual você escreveu desde a subida do servidor. Medida sem sinal
em 10 min cai, sem número.

| Evento | Dimensões | O que conta |
|---|---|---|
| `session_ready` (faixa) | `provider`, `surface`, `opened_by`, `prewarm` e `worktree` (sim/não), `model` (a lista curta do `session_opened`) | Do início da abertura até a sessão poder receber mensagem. Sem terminal (Claude, Codex, Antigravity) e Codex com terminal: o agente diz que aceita mensagem ou começa a trabalhar. Pi, omp, Kimi e Antigravity com terminal: a tela mostra a caixa de entrada pronta ou o agente trabalhando. Claude com terminal: só quando a conversa foi aberta num app até 10 s depois do início da abertura, porque é o app aberto que faz o servidor ler a tela dele. Reserva pré-aquecida adotada: pronta na própria abertura |
| `session_open_step` (faixa) | `provider`, `surface`, `step` (`account`: conta e reconciliação; `worktree`: criar a worktree; `validate`; `trust_folder`: confiar na pasta; `prepare_command`; `create_terminal`; `clear_previous`: estado da vida anterior; `agent_up`: o servidor ligou no agente, hoje só o app-server do Codex com terminal; `ready_wait`: do lançamento, ou do `agent_up`, até a sessão aceitar mensagem; `other`) | Cada etapa da abertura que você pediu, do mesmo jeito que o diário da abertura as grava. A etapa dura até a seguinte começar. A worktree vem antes do relógio do `session_ready`; a reserva pré-aquecida não tem `ready_wait` |
| `session_first_send` (faixa) | `provider`, `surface` | Só sessão aberta por um agente sem primeira tarefa: do início da abertura até a primeira mensagem de outra sessão chegar ao agente (a linha da fila confirmada na conversa, não a resposta do envio). A primeira tarefa da abertura não passa pela fila e fica de fora |
| `send_ack` (faixa) | `provider`, `surface` | Da mensagem que você mandou pela API até o agente confirmar que recebeu: a parte do Hangar na resposta. Mesmas regras do `first_reply` (orientação no meio do turno e comando não contam), e a confirmação precisa chegar até 15 s depois do envio |
| `first_reply` (faixa) | `provider`, `surface`, `model` e `effort` (das listas do `session_opened`, lidos da sessão) | Da mensagem que você mandou pela API até o primeiro texto da resposta, contada quando o agente confirma que recebeu (até 15 s depois do envio e antes de qualquer texto dele). Comando (`/cost`), orientação no meio do turno, mensagem de convidado e de outro agente pelo MCP não contam. Sem terminal e Codex com terminal: sempre. Claude com terminal: só com a conversa já aberta num app antes da mensagem, porque é o app aberto que faz o servidor ler a prévia. Pi, omp, Kimi e Antigravity com terminal: não medem (a prévia deles também só existe com a conversa aberta, e começa a ser lida no meio da resposta) |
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
| `tool_look` | `classic`, `chips`, `tree`, `terminal`, `claude_desktop` | PC, celular |
| `thinking_tools` | `none`, `search`, `all` | PC, celular |
| `thinking_collapsed`, `task_list`, `table_chart` | `on`, `off` | PC (`task_list` e `table_chart` também no celular) |
| `ask_highlight` | `accent`, `amber` | PC, celular |
| `delivery` | `queue`, `direct`, `jev`, `conversation` | PC, celular |
| `hands_free` | `on`, `off` | PC, celular |
| `navigation` | `tabs`, `bottom_tabs`, `conversations`, `sidebar` | PC |
| `sidebar_compact`, `tabs_full` | `on`, `off` | PC |
| `sidebar_height` | `full`, `content` | PC |
| `sidebar_group` | `none`, `project`, `machine` | PC |
| `list_group` | `none`, `server`, `project` | celular |
| `list_organize` | `sessions`, `conversations` | celular |
| `home_screen` | `sessions`, `new_conversation` | celular |
| `tablet_bar` | `left`, `bottom`, `top` | só tablet |
| `language` | `system`, `pt`, `en` | PC, celular |
| `tips` | `on`, `off` | PC |
| `tour` | `done`, `skipped`, `none` | PC |
| `conversation_beta`, `code_mode` | `on`, `off` (opções da tela Beta, guardadas no servidor) | servidor |
| `default_provider` | `claude`, `codex`, `pi`, `omp`, `kimi`, `antigravity` | servidor |
| `default_effort` | `unset`, `off`, `none`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`, `ultra` (o padrão salvo do agente padrão) | servidor |
| `auto_report` | `on`, `off`, `unanswered` | servidor |
| `dictation_org` | `none`, `harness`, `external_api` | servidor |
| `dictation_provider` | `openai`, `groq`, `elevenlabs`, `whisper_cpp`, `none` (o primeiro serviço da lista; `groq` é a chave Groq antiga, sem lista) | servidor |
| `connect`, `computer_use` | `on`, `off` | servidor |
| `whatsapp` | `installed`, `no` | servidor |
| `row_layout` | `default`, `custom`: a linha das sessões (barra lateral e abas; no celular, a lista e as abas do tablet) no padrão ou mudada no editor | PC, celular |
| `row_sidebar_lines` | `base`, `plus_one`, `plus_two`: linhas acrescentadas na barra lateral | PC |
| `row_list_lines` | `three`, `four`, `five`: quantas linhas a lista de sessões tem | celular |
| `row_sidebar_mark`, `row_tabs_mark`, `row_list_mark` | `large`, `small`, `none` | PC (`row_list_*` no celular; `row_tabs_*` também no tablet) |
| `row_sidebar_state`, `row_tabs_state`, `row_list_state` | `auto`, `badge`, `end`, `text` | PC, celular |
| `row_sidebar_ring`, `row_tabs_ring`, `row_list_ring` | `on`, `off` | PC, celular |
| `row_sidebar_height`, `row_tabs_height`, `row_list_height` | `fit`, `same` | PC, celular |
| `row_sidebar_<peça>` | `line1` a `line5`, `hidden`: em que linha da barra lateral a peça está | PC |
| `row_list_<peça>` | `line1` a `line5`, `hidden`: em que linha da lista de sessões a peça está | celular |
| `row_tabs_<peça>` | `main`, `below`, `plate`, `hidden`: onde a peça está na aba | PC, tablet |
| `jev` | `configured`, `no` (só se há chave; a chave não sai) | servidor |

`<peça>` é uma destas (o celular não tem `number`): `number`, `no_terminal`, `badges`, `group`, `review`, `questions`, `orphan`, `engine`, `sync`, `diff`, `context`, `model`, `plan`, `loop`, `limit`, `dirty`, `working_time`, `children`, `ports`, `cost`, `waiting`, `queue`, `account`, `time`, `summary`, `machine`, `folder`, `branch`. O nome sempre aparece e não vai.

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
| `cli.claude`, `cli.codex`, `cli.pi`, `cli.omp`, `cli.kimi`, `cli.antigravity` | versão em números, ou `absent` |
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
| `sessions`, `working`, `sessions.<provider>.<terminal\|headless>` | sessões vivas, trabalhando e por provedor e superfície, nas faixas de contagem |
| `provider`, `surface`, `model`, `state`, `cli` | da sessão da falha: provedor, superfície, modelo da lista curta (motor sai `engine`), estado (`working`, `idle`, `awaiting_input`) e versão da CLI dela |
| `client`, `client_version`, `resumed` | falha de app: qual (`ios`, `android`, `native`, `pwa`), a versão em números e se ele tinha acabado de voltar à tela (`lt5s`, `lt30s`, `no`) |
| `accounts`, `no_login`, `spent`, `quota_unread`, `full` | troca de conta sem folga: quantas contas havia e quantas sem login, gastas, com cota não lida e cheias |
| `exit`, `io`, `panic_at` | como o processo terminou (`code_0`, `code_1`, `sigkill`…), o tipo do erro de entrada e saída (`timed_out`, `permission_denied`…) e o lugar do pânico no código do Hangar (`crates.hangar-server.src.<arquivo>:<linha>`, ou `dependency`; nunca a mensagem) |

### Causa

Cada falha leva em `causa` um código de lista fechada, decidido onde ela nasce. As listas estão em
`events.rs`: `HEALTH` (falhas do servidor, abaixo), `MCP_CAUSES` (por que uma ferramenta do MCP não
concluiu: app desktop fechado, página fechada, navegador não pronto, sessão sem navegador, Jev desligado
ou sem configuração, máquina do par fora…) e `CLIENT_CODES` (o que os apps dizem de uma falha de rede: `rede`, `timeout`,
`silencio`, `servidor_fechou`, `http_4xx`, `http_5xx`…).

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
| `plugin_identity_missing` | o plugin do Claude não foi reconhecido | chave de nenhuma sessão (`key_not_found`), processo que sobreviveu à sessão (`orphan_process`), sessão aberta sem vínculo da conversa (`headless_unbound`), nome diferente, adoção recusada… A reserva pré-aquecida à espera da adoção não é falha e não sai. |
| `work_review_refresh_failed` | a revisão do trabalho não foi relida | conector fora, tempo esgotado, login pedido… |
| `limit_switch_no_room` | limite batido e nenhuma conta com folga | nenhuma outra conta, sem login, todas gastas, cota não lida, todas cheias |
| `headless_processo_caiu`, `headless_caiu` | o processo sem terminal terminou sozinho | morto pelo sistema (`sigkill`), saída com erro, saída no meio do turno, sem login… |
| `server_exit` | o servidor caiu | falta de memória, pânico, sinal, código de saída, vigia do sistema… |
| `erro_criacao_sessao` | a sessão pedida não abriu | pasta fora do permitido, tmux recusou, terminal fechou ao nascer, conta inválida… |

### Falhas e trilha

- Tela: só eventos recebidos com autenticação do dono e horário original dentro da coleta. O
  servidor marca a origem em disco; um campo no corpo do cliente não muda essa decisão. O dia é
  calculado pelo horário UTC completo da linha, não pelo nome do arquivo local.
- Tela: o nome do evento vem de uma lista fixa dos nomes que os apps gravam; nome novo sai `other`. O pedido do
  app à API (`acao`, `leitura`) leva `action` com o código da rota (o catálogo do `feature_used` e as leituras
  da lista, da conversa e do canal ao vivo, como `session.history`), o status em `http_4xx`/`http_5xx` e, em
  `causa`, o código do servidor quando ele é conhecido. A rota, o texto do erro e a sessão não saem.
- HTTP: ação do catálogo de rotas e código fixo do servidor, sem URL, parâmetros nem resposta.
- MCP: só chamadas de uma sessão identificada pela chave, comprovadamente do dono e sem convidado,
  convite ou par de fora. Nome de ferramenta fora do catálogo vira `other`; argumentos e respostas
  não são lidos para a coleta.
- Servidor: as falhas da tabela acima, carimbadas pelo próprio servidor com o período de coleta.
- Toda linha leva a versão e o commit do binário que a escreveu; o pacote de uma versão só lê as dela.

### Linhas de aviso e erro do servidor

- Os avisos (`WARN`) e erros (`ERROR`) que o servidor escreve no próprio log depois do início da
  coleta vão no campo `logs` do pacote do dia: nível, módulo (`hangar_server::list`), mensagem limpa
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

Fora das linhas limpas acima, o pacote não inclui texto de conversa, erro livre, saída de comando, pilha, caminhos, nomes de sessão,
conta, modelo de motor ou máquina, credenciais, e-mails, endereços nem conteúdo de convidado. Os
contadores antigos de avisos e quedas, sem horário comprovado, ficam fora (o de turnos voltou com a prova de
horário e de dono descrita no `turn_finished`); as falhas do servidor
saem pelos registros acima. O diário local,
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
  marcas privadas dos retratos do dia (máquinas e preferências do servidor e de cada app), gravadas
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
  recusa. A PWA não oferece o ajuste.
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
