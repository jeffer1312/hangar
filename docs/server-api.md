# Rotas do hangar-server

Referência das rotas do dono documentadas fora do código. Arquitetura e instalação: [README](../README.md).

**Apresentações (Rust, somente o dono):** a página publicada com `presentation` traz `hangar_page.presentation` (`key`, `scenes`, `summary`).
`PUT /api/sessions/{name}/pages/{id}/state` grava `{"state": …}` (até 1 MiB), que volta embutido no documento seguinte;
`POST /api/sessions/{name}/pages/{id}/keep` copia para as guardadas e devolve `{"id"}`. As guardadas ficam em `GET /api/presentations`,
`GET|DELETE /api/presentations/{id}` e `PUT /api/presentations/{id}/state`, e não somem com a sessão. O `GET` aceita também o id da página publicada. Página ausente: `404 erro_pagina_expirou`.

**API de artefatos (Rust, somente o dono):** `GET /api/sessions/{name}/artifacts` retorna
`items` com referências de artefatos Claude (`id`, `url`, `title` e `version` opcional).
A consulta é passiva e não publica conteúdo.

**Lista ao vivo:** `GET /api/sessions/events` manda no evento `sessions` a lista inteira, um array de linhas, a cada mudança.
Com `list_delta=1` na URL, os quadros `sessions` dessa conexão são objetos:

| Quadro | Quando | O que o cliente faz |
| --- | --- | --- |
| `{seq, rows}` | o primeiro, e sempre que a diferença não for menor | troca a lista |
| `{base, seq, rows, removed, order?}` | os seguintes | sobre o retrato `base`: tira os nomes de `removed`, troca no lugar as linhas de `rows` e põe as novas no fim. `order`, com todos os nomes, só vem quando a ordem não é essa |

`seq` identifica o retrato e não diz nada além disso. Com um `base` que não é o seu, o cliente fecha a conexão e abre outra sem
`list_delta`. `GET /api/sessions?list_delta=1` devolve o retrato em `x-hangar-list-rev`; mandado em `list_rev` na lista ao vivo aberta em seguida,
o primeiro quadro já sai como diferença sobre ele. Vale uma vez, só para quem leu e enquanto o servidor não reinicia; fora disso,
sai a lista inteira. Vale igual para convidado, sobre as linhas que ele vê.

**Modo noite (Rust, somente o dono):** `GET /api/night` traz o estado, as sessões e o prazo das perguntas abertas;
`POST /api/night` liga ou atualiza (hora de fim, sessões de fora, quem pode mesclar) e `POST /api/night/stop` desliga.
`GET /api/night/reports` lista os relatórios e `POST /api/night/reports` marca visto, autoriza um item ou troca uma escolha.

**Máquina principal (Rust, somente o dono):** a mesma configuração em todas as máquinas. Veja
[o que vai sozinho e o que o Hangar pergunta](USAGE.md#máquina-principal-a-mesma-configuração-em-todas).

| Rota | Quem chama | O que faz |
| --- | --- | --- |
| `GET /api/main-machine` | app | a escolha, o papel desta máquina, o andamento das três etapas (`settings`, `keys`, `rules`), as falhas, os conflitos, as diferenças (com `about`, o que cada uma faz, e `version` e `main_version`, a versão desta máquina e a da principal, `null` no lado que não tem a entrada) e os envios (`syncs`: `{id, entry, name, keep, state, code, detail}`, com `state` = `sending`, `done` ou `failed`). Tudo o que a principal liberou e ainda falta aplicar nesta máquina aparece em `syncs` como `sending`, também antes da vez de cada um. `compared: false` diz que esta máquina ainda não terminou nenhuma comparação com a principal desde que o servidor subiu, e que lista vazia não quer dizer tudo igual; na principal, na separada e sem escolha é sempre `true`. `sends: true` diz que esta versão recebe só para si (`differences/send`), e `kept`, as entradas em "Deixar como está". O que falhou ao entrar continua em `syncs` como `failed`, também depois de reiniciar, até entrar. `can_undo: true` diz que esta versão sabe desfazer, e `batches` traz o que esta máquina fez em cada confirmação, da mais nova à mais velha: `{id, at, state, failures}`, com `state` = `applied`, `undoing`, `undone` ou `partial`. Em cada conflito, `returned: true` diz que a entrada voltou depois de apagada e saiu de novo, e `source`, o script ou a pasta que a traz (`null` quando não se sabe). Nunca traz valor de segredo |
| `PUT /api/main-machine` | app ou outra máquina | grava a escolha: `{main, apart, known}` do app, `{main, apart, version}` repassada por outra máquina |
| `POST /api/main-machine/conflicts/seen` | app | `{seen: [{entry, at}]}`: o "Entendi" |
| `POST /api/main-machine/differences/sync` | app | `{entries: [{entry, keep, missing, version, main_version}]}`, com `keep` = `here`, `main` ou `delete`. Responde `{id}` na hora, e o andamento sai no `GET`. `missing: true` (não vale com `delete`) só copia para quem não tem a entrada, como em `differences/copy`; os dois tipos no mesmo pedido fazem o hook esperar o script escolhido junto. `version` é a que a diferença mostrou nesta máquina: se o que está aqui agora é outra coisa, a entrada falha com `config_sync_item_changed` e nada muda. `main_version` é a que a mesma diferença mostrou da principal, conferida do mesmo jeito, e é ela que segue na ordem. Com `batch`, numa máquina que segue, a ausência de uma das duas quer dizer que aquele lado não tinha a entrada; sem `batch`, ou na principal, ausente não confere nada. Com `batch` e uma principal que não diz `undo` em `entries`, a entrada falha com `main_machine_outdated` antes de qualquer gravação. Um ajuste ou MCP apagado sai antes das contas que têm o mesmo valor, e o plugin, das que o têm com qualquer valor, tudo ou nada: com uma delas ocupada, a entrada falha com `config_sync_item_failed`, `detail` diz qual, e nada sai de nenhum lugar; a conta com arquivo ilegível não impede. O `batch` opcional (1 a 32 letras ou números, criado pelo app) junta tudo de uma confirmação, para desfazer depois |
| `POST /api/main-machine/differences/copy` | app | o mesmo pedido, só para quem não tem a entrada: nenhuma outra versão é trocada. `keep` = `here` ou `main`. Também aceita `batch` |
| `POST /api/main-machine/differences/send` | app | o mesmo pedido de `differences/sync`, numa máquina que segue e só com `keep: main`: traz a versão da principal só para ela, e as outras não mudam |
| `GET /api/main-machine/git-login` | app | `{sites: [{site, ready}]}`: se o Git desta máquina tem login em cada site. Sem `?sites=a,b`, nos sites HTTPS das lojas de plugins dela |
| `POST /api/main-machine/git-login` | app | `{site}`, numa máquina que segue: ela busca na principal o login do Git daquele site e o guarda. A resposta nunca traz o login. 409 com `main_machine_git_login_missing` (a principal não tem), `_temporary` (vence e só se renova lá), `_not_kept` (nenhum ajudante do Git guardou) ou `_unavailable` |
| `POST /api/main-machine/differences/ignore` | app | `{entries}`: o "Deixar como está". Também aceita `batch` |
| `POST /api/main-machine/differences/ask` | app | `{entries}`: o contrário de "Deixar como está". Cada uma volta a ser uma diferença que espera a pessoa, e nada se troca sozinho |
| `POST /api/main-machine/undo` | app | `{batch}`, só na principal: ela devolve o que tinha antes da confirmação e cada outra máquina devolve o dela na rodada seguinte, também a que estava desligada. O que mudou depois não é tocado e sai em `failures`. Falha que pode passar (arquivo preso, rede, programa) é tentada em algumas rodadas antes de aparecer ali; o mesmo pedido de novo tenta outra vez o que não voltou, em todas as máquinas, menos `config_sync_item_changed` e `main_machine_undo_expired`. O plugin devolvido é instalado de novo e pode vir numa versão mais nova que a de antes. A principal anuncia às outras só as últimas 50 confirmações desfeitas: a que ficou desligada além disso não desfaz as mais antigas. Noutra máquina, 409 `main_machine_not_main`; confirmação que ela não guarda, 404 `main_machine_batch_unknown` |
| `GET /api/main-machine/entries` | outra máquina | o que a principal tem, em hashes; `{same: true}` se nada mudou desde a `revision` pedida. As duas respostas trazem `undo: true`, esta principal sabe desfazer, e `undone`, as confirmações desfeitas; a completa traz `asked`, quantas vezes cada uma foi pedida de novo. Com `undo=1`, quem pede diz que sabe desfazer; sem ele, as liberações de uma confirmação não vêm, menos a cópia do que vai sozinho para quem não tem: é ela que mantém a versão própria da máquina |
| `POST /api/main-machine/deposit` | outra máquina | entrega à principal o que vai sozinho, com o hash esperado de cada entrada |
| `POST` e `GET /api/main-machine/heavy` | outra máquina | a ordem de um toque (uma entrada por pedido) e como ela está |
| `POST /api/main-machine/heavy/copy` | outra máquina | a ordem de `differences/copy`; o andamento sai no `GET` de `heavy` |
| `POST /api/main-machine/heavy/send` | outra máquina | a ordem de `differences/send`: a principal libera a entrada só para quem pediu, e a resposta já traz o recibo |
| `POST /api/main-machine/git-login/deliver` | outra máquina | `{machine, site}`, na principal: a única resposta que leva um login do Git, sem cache |
| `POST /api/main-machine/wake` | outra máquina | avisa que há novidade; a resposta traz a escolha em vigor |

**Pasta do assistente próprio (somente o dono):** `GET /api/own-assistant` devolve `{name, folder, base}` (`base`: onde as pastas
das sessões nascem, para ler) e `PUT` grava `name` e/ou `folder` (`""` volta à padrão). `POST /api/sessions` com
`assistant_folder: true` e `name`, sem `cwd`, abre em `<base>/<name>`, criada se faltar.

**Aparência do Assistente (somente o dono):** guardada em `~/.hangar/assistant/look/` da máquina em que o Assistente roda; o `look.json` também se edita à mão.
`GET /api/assistant/look` devolve `{look, rev, error, characters, images, own_characters, undo}`: `characters` traz os ids dos personagens prontos, `own_characters`
os de `images` que a pessoa criou (`character-…`, do mais antigo ao mais novo; desde a API 90, `CHARACTER_API`), `images` os arquivos da pessoa e os fundos que o Assistente desenhou (`generated-…`, apagados sozinhos quando ninguém mais os usa) e `undo` o id da mudança que o Desfazer volta agora (`null` quando não há ou algo mudou depois). Com o arquivo quebrado, `error` é `{line, message}` e `look`, a última
aparência que funcionou. Toda mudança manda o `rev` que leu e recebe a aparência nova no mesmo formato.

| Rota | O que faz |
| --- | --- |
| `PATCH /api/assistant/look` | `{rev, character?, accent?, surface?, background?, personality?, pieces?}`; campo ausente fica como está |
| `POST /api/assistant/look/undo` | `{id}`: volta a última mudança |
| `POST /api/assistant/look/restore` | `{rev}`: troca o arquivo quebrado pelo último que funcionou; o Desfazer devolve o quebrado |
| `GET` e `PUT /api/assistant/look/personality` | `{text, rev}`, até 2.000 caracteres, com `rev` próprio |
| `POST /api/assistant/look/images` | o arquivo cru no corpo (PNG, JPEG ou WebP, até 10 MB), reduzido a 2048 px de lado; responde `{file}`, que vale como `background` e, com `own:` na frente, como `character` |
| `POST /api/assistant/look/characters` | o mesmo corpo, guardado como personagem da pessoa (`character-…`), sem o pôr em uso; responde `{file}`. A imagem sem transparência vira um recorte redondo, e a outra perde as margens vazias |
| `GET` e `DELETE /api/assistant/look/images/{file}` | a imagem, com `ETag` e o nome codificado na URL; apagar a que está em uso volta o personagem ao orbe ou tira o fundo |
| `GET /api/assistant/look/characters/{id}` | o desenho do personagem pronto, com `ETag`; o `orb` é desenhado pelo app |

Recusas: 409 `look_changed` (outro mudou antes), 409 `look_invalid` (arquivo quebrado), 404 `look_undo_missing`, `look_image_missing` e `look_character_missing`, 400
`look_image_name` e `look_personality_too_long`, 413 `look_image_too_large` (arquivo) e `look_image_dimensions` (lado ou total de pixels), 415 `look_image_unsupported`, 503 `look_unavailable`. O evento `assistant` da lista do dono traz
`look_rev`, um valor que muda quando o `look.json`, o `personality.md`, a lista de arquivos de `images/` ou o `undo` mudam, também por um editor: a tela relê. Ele não é o `rev`
dos pedidos, e falta até a primeira leitura da aparência e do banco do Assistente.

**Personagem desenhado pela IA (somente o dono, desde a API 90):** um por vez na máquina, pelo `codex` e pela conta que a rodada do Assistente escolheria.
`GET /api/assistant/look/drawing` devolve `{state, id, source, description, error, available}`. `state` é `idle`, `drawing`, `ready` ou `failed`; `source` é `photo` ou
`description`; em `idle`, `id`, `source`, `description` e `error` vêm `null`. `available` diz se há o programa `codex` e uma conta Codex com login da OpenAI (a de outro
`model_provider` não conta), também quando ela está no limite. O estado vive na memória do servidor.

| Rota | O que faz |
| --- | --- |
| `POST /api/assistant/look/drawing` | `{description}` (1 a 500 caracteres) ou a foto crua no corpo, com `Content-Type: image/*` e os limites de `POST /look/images`; responde o estado, já em `drawing`. O desenho pronto e não usado é descartado |
| `GET /api/assistant/look/drawing/image?id=…` | o PNG pronto, sem cache |
| `POST /api/assistant/look/drawing/use` | `{id, rev}`: guarda o pronto como personagem, o põe em uso com Desfazer e devolve a aparência. Repetível: o mesmo `id`, com a aparência ainda como essa troca a deixou, devolve a aparência atual sem criar nada, com qualquer `rev`; se ela mudou depois, 404 `look_drawing_gone` |
| `DELETE /api/assistant/look/drawing?id=…` | cancela o desenho `id`, depois de matar o processo, ou o descarta se já terminou; responde o estado. Sem `id`, ou com o de outro desenho, nada muda |

Recusas: 409 `look_drawing_busy` (há um em andamento), 409 `look_drawing_no_codex`, 404 `look_drawing_gone` (o `id` não é o do pronto) e, em `use`, 409 `look_changed` e
`look_invalid`, que deixam o desenho pronto. Em `failed`, `error` é `{code, msg}`: `look_drawing_limit`, `look_drawing_refused` (terminou sem imagem), `look_drawing_timeout` (5 min),
`look_drawing_no_codex` ou `look_drawing_failed`, com o motivo em `msg`.

A pedido do dono, o Assistente muda a aparência pela tool `assistant_look` do MCP dele. A mensagem da rodada, em `GET /api/assistant/messages`, e a linha
"Mudou a aparência" de `steps`, em `GET /api/assistant/rounds/{id}`, trazem então `look_undo`, o `id` de `POST /api/assistant/look/undo`, que volta o que a
rodada mudou; se a pessoa mexeu na aparência no meio dela, só a parte depois dessa edição, que fica. O campo falta nas outras, e só vale enquanto for igual ao `undo` da aparência.

**Agenda do Assistente (somente o dono):** `GET /api/assistant/agenda` devolve `{state, day, time_zone, events}` com os compromissos de hoje no fuso da máquina do
Assistente, lidos da Google Agenda ligada nela sem rodada e sem cartão. `state` é `ready`, `missing` (nenhuma agenda ligada, ou só agenda restrita a projetos) ou `excluded` (há, mas está em
`excluded_integrations`); nos dois últimos, `events` vem vazio. Cada evento é `{id, title, start, end, all_day}`: `title` é `null` sem nome, e `start` e `end` são RFC 3339
com fuso, `null` no dia todo. Dia todo primeiro, depois pela hora; cancelado e recusado pela pessoa ficam fora. A leitura vale 5 min, e `?fresh=1` a refaz. A que falha é
503 `assistant_agenda_unreadable` com o motivo, nunca uma lista vazia. Desde a API 89 (`AGENDA_API`).

**Sessões de todos os PCs (somente o dono):** `GET /api/fleet/sessions` devolve `{machines: [{id, name?, this_machine, online, error?, sessions}]}`, esta
máquina primeiro e depois cada PC ativo do `peers.json`. `sessions` traz as linhas de `GET /api/sessions` como cada PC as deu, e `name` é o rótulo do
perfil da máquina. O PC cuja lista não veio aparece com `online: false`, o motivo em `error` e `sessions` vazia; se a lista que falhou é a daqui, vem
`error` com `online: true`. Cada PC tem 2,5 s para responder, mais 2,5 s pelo outro caminho quando o primeiro não respondeu; o que já estava fora do ar tem 1,2 s. Pedidos em até 3 s dividem a mesma leitura. Uma página de outra origem pode ler, com a
credencial de aparelho do dono no `Authorization`.

**Escrever e ler numa sessão de outro PC (somente o dono):** `POST /api/fleet/sessions/{machine}/{name}/{input|select|answer}` e
`GET /api/fleet/sessions/{machine}/{name}/{history|file}`, com `machine` igual ao `id` da lista acima e os segmentos codificados. O corpo, o
limite e os cabeçalhos `X-Hangar-Message-Source`, `X-Hangar-Client` e `X-Hangar-Machine` são os de `/api/sessions/{name}/…`; nenhum outro cabeçalho segue. No
sucesso, o status e o corpo são os daquele PC; na recusa, o status e só o `detail`, sem os campos ao lado dele nem o `Retry-After`. Outra ação ou outro método é
404. Do histórico seguem `limit`, `lite`, `before`, `work`, `work_from`, `work_to` e `no_reopen`; volta o `X-Hangar-History-Page`, e não o `ETag`. Do arquivo citado na conversa seguem
`path`, `w` e `download` (não o `root`), com `Range`, `If-Range` e `If-None-Match`; ele vem em fluxo, com o tipo, o tamanho, o trecho e a política daquele PC. Num pedido com `before` ou `work_from`/`work_to`, a resposta sem `X-Hangar-History-Page` é de um PC antigo, que devolveu a cauda. HTML ou XML sem política ganha `sandbox allow-scripts allow-popups`, e `nosniff` entra sempre, menos no 304. A escrita pode levar até 55 s para responder. A credencial do outro PC fica aqui. CORS como na lista. Falha no
caminho, em `{detail: {code, params, msg}}`, com o código daquele PC em `params.code` quando ele mandou um:

| Status e `code` | Quando |
|---|---|
| 404 `fleet_machine_unknown` | PC fora da lista, desligado nela, ou esta própria máquina (use `/api/sessions`) |
| 502 `fleet_machine_unreachable` | nada chegou à sessão: sem conexão, aquele PC recusou ou bloqueou a credencial deste, ou ainda está subindo; na leitura, também a queda no caminho e o 5xx sem código, e no histórico a resposta que não é JSON |
| 504 `fleet_delivery_uncertain` | pode ter chegado (queda depois do envio, 408, 5xx sem prova de que nada foi gravado): não mande de novo sem conferir a conversa. As outras recusas vêm com o status e o `code` daquele PC |

**Ligar o assistente próprio (somente o dono):** a tool `connect_assistant` (`name`, `url`) abre um pedido e espera a decisão por até 10 min (o aceite já em curso é aguardado até a chave ser emitida); devolve só
`{status}`: `connected`, `declined` ou `timed_out`. A lista do dono recebe `event: own_assistant` com `{requests: [{id, interaction_id, origin, name, url}]}`
ao abrir e a cada mudança. `POST /api/own-assistant/requests/{id}` com `{interaction_id, decision}` responde: `decline` devolve `{ok}`; `allow` emite a
credencial da página e devolve `{device_id, token}`, uma única vez e sem cache. Ligar de novo tira a chave anterior. `allow` só com a senha do dono: credencial de
aparelho leva 403 `connect_owner_secret_refused`, também pelo Connect; pedido encerrado, 404 `own_assistant_request_lost`; já respondido, 409 `own_assistant_request_answered`; cartão
antigo, 409 `erro_interacao_desatualizada`; chave não gravada, 503 `own_assistant_key_failed`, com o pedido ainda aberto. Revogar:
`DELETE /api/connect/devices/{device_id}`.

**Apps de fora (somente o dono; aparelho aprovado também):** `GET /api/outside-apps` devolve `{rev, address, fault, window, requests, apps}`; com
`?since=<rev>` espera até 8 s por um `rev` diferente. `address` é o endereço do MCP (`https://<máquina>.<conta>.hangar.dev.br/mcp/apps`), nulo sem o Connect.
`POST /api/outside-apps/window` com `{app, id}` (`id` sorteado por quem abre; `app`: `muse`, `chatgpt`, `claude`, `grok`, `other`) abre por 15 min a espera por um pedido, e `DELETE …/window/{id}` a fecha só se for a dela (id já fechado não abre mais: 409 `outside_app_window_closed`); sem Connect, 409
`outside_apps_need_connect`. `window` traz `{id, kind, stage, expires_at, app_id?}`, com `stage` em `waiting`, `found`, `linking`, `linked` ou `declined`. Cada item de `requests` é
`{id, code, name, returns_to}` e se responde em `POST /api/outside-apps/requests/{id}` com `{decision: "allow"|"decline"}`. Cada app é `{id, kind, name, address, last_seen, last_deed,
notes, opened}`; `opened` lista as sessões que ele abriu, `{session, at, state, delivered}`, com `state` em `working`, `asking`, `done`, `closed`, `elsewhere` ou `unknown`.
`GET /api/outside-apps/{id}/history?before=<id>` traz o que o app fez, da mais nova à mais velha, 30 por página: `{items: [{id, at, app, action, target?, ok}], more}`. `target` é a sessão, o
título da nota ou a integração, nunca o texto da mensagem; `action: "paused"` é o teto de pedidos (120 chamadas e 30 escritas por minuto, 20 sessões por hora), que o app recebe como
`outside_app_paused`. A mesma leitura repetida em 10 min é uma linha só. Guarda 30 dias.
`DELETE /api/outside-apps/{id}` corta o acesso na hora. `POST /api/outside-apps/{id}/notes` com `{text, from?}` deixa um recado (até 4000 caracteres), e `DELETE …/notes/{note}` o apaga. Não achou:
404 `outside_app_unknown`; arquivo ilegível ou não gravado: 503 `outside_apps_write_failed`.

**A porta dos apps de fora** só existe na entrada do Connect: `/mcp/apps` (MCP streamable HTTP, sem sessão guardada) com `Authorization: Bearer <acesso do app>`. Sem ele, 401 com
`WWW-Authenticate` apontando `/.well-known/oauth-protected-resource/mcp/apps`. O login é OAuth 2.1 com PKCE S256 e cliente público: `/.well-known/oauth-authorization-server`,
`POST /mcp/apps/register` (RFC 7591), `GET /mcp/apps/authorize` (página com o código de quatro números) e `POST /mcp/apps/token` (`authorization_code`, `refresh_token`). O acesso vale 24 h e
a renovação troca a cada uso; a anterior vale até a nova ser usada.

**Cauda sem a saída das ferramentas:** `GET /api/sessions/{name}/history?limit=N&lite=1` devolve os mesmos eventos, com os mesmos ids, ordem e cursor, sem os textos
acima de 512 bytes das chamadas antigas. O evento que perdeu texto leva `lite` (`{"result_lines"?}`); no resultado, `result` vem nulo e `result_lines` conta as linhas
dele. Vão inteiros: as 8 últimas chamadas, erro, chamada sem resultado, ferramenta com cartão próprio (`SHOWN_WHOLE`, em `work_summary.rs`), caminho, comando, `patch` e a
edição ou gravação cujo resultado não traz `patch`. O `ETag` é outro. Servidor antigo ignora o parâmetro e manda tudo, sem `lite` em evento nenhum. `lite` não vale com `before` nem com
`work_from`. A chamada inteira, com o resultado: `?work_from=<id>&work_to=<id>&limit=1`, com o id do `tool_use` (o do `tool_result` volta vazio).

**Pedido de tarefa na conversa:** em `/history`, `/events` e na conversa arquivada, a `user_msg` que uma tarefa agendada mandou leva `task_card`
(`{"task_id", "name", "source": "webhook"|"schedule", "schedule"?, "step"?, "title", "sent_at"}`; `schedule` no formato da tarefa, ausente no webhook; `sent_at` em
segundos), e o `text` dela, como o da entrada no evento `queue`, é o de tela: sem as etiquetas do aviso, as instruções do Hangar ao agente e as credenciais que o servidor reconhece pelo nome do campo ou pelo formato (a que não tem nenhum dos dois aparece). Mensagem que junta o pedido a outro texto não
leva `task_card`: só o trecho do pedido é trocado. A entrada da fila cujo texto de tela difere do gravado leva `task_request: true`, e `PATCH …/queue/{id}` nela volta 409 `queue_task_request`.

**Tarefas por horário (Rust, somente o dono):** `GET /api/scheduled-tasks` lista as tarefas e o
fuso do servidor; `POST` cria (o `request_id` opcional faz a repetição devolver a mesma tarefa)
e `PUT /api/scheduled-tasks/{id}` edita com revisão. A mesma tarefa
oferece `PATCH /enabled`, `POST /run` e `DELETE` para ativar/pausar, executar agora e excluir.
Na tarefa que roda com webhook, `POST /webhook/rotate` troca o endereço e o segredo (devolvidos uma vez só), `POST /webhook/github`
(`{"repo"}`) cadastra o webhook no repositório pelo `gh` da máquina, `POST /webhook/panel` (`{"code"}`, só `source` `other` com assinatura) entrega
endereço e segredo novos ao painel de vídeos e responde `{"ok": true}`, sem eles (código recusado:
409 `scheduled_webhook_panel_code`; sem confirmação: 502 `scheduled_webhook_panel_failed`; nos dois os de antes voltam, já ou quando o Connect responder), e `GET /webhook/deliveries` traz os últimos 100 avisos. A lista só
mostra essas tarefas com `?webhooks=1`. Em `schedule` do webhook, o opcional `continue_by` (caminho como o de `replay_key`) faz os
avisos com o mesmo valor seguirem numa conversa só; em `target` `new`, o opcional `session_name` dá o nome da conversa e aceita
`{{body.x}}`. Quem não manda esses campos numa edição do `schedule` ou do `target` os apaga. O opcional `card` (`{"step"?, "title"?}`, também com `{{body.x}}`,
até 256 caracteres cada) diz a etapa e o título do cartão do pedido na conversa; sem ele na edição os dois ficam, e `{}` os tira.
O app nativo e o app do celular apresentam a lista e o editor em Configurações > Tarefas agendadas.
Veja [os horários, destinos e a retomada](USAGE.md#tarefas-agendadas).

**Voz ao vivo:** `GET /api/voice/settings` traz `settings.provider` (`codex` ou `google`) e `providers`, com
`{id, available, reason}` de cada um nesta máquina; `enabled` responde pelo escolhido. `reason` é `null` quando serve; senão,
`codex_missing`, `no_account`, `google_missing` (sem o `agy`), `google_signed_out` (falta entrar na conta), `google_terms` (faltam os Termos do Google) ou `google_checking`
(a conferência ainda corre: consulte de novo). `PUT` com `provider` troca o fornecedor; sem o campo, fica o gravado. Na volta
do Google ao Codex, se a `codex_account` gravada já não existe, vale a `default` (ou a primeira visível) e a resposta traz a que ficou; nos
outros casos, conta que não existe volta 400 `unknown_account`. Convidado não vê
`provider` nem `providers` e usa sempre o Codex. No WebSocket `/api/voice`, a abertura recusa com `error{code}` `google_missing`,
`google_signed_out` ou `google_terms`. A chamada do Codex acaba com `account_without_voice` quando a conta do ChatGPT não tem a voz (plano grátis). A do Google acaba com `network` (sem caminho direto entre o aparelho e o servidor), `google_open` (a voz
não abriu) ou `google_closed` (o `agy` encerrou a conversa). A oferta e a resposta WebRTC têm o mesmo formato nos dois fornecedores.

`error` do `state` (`{"code", "text"}` ou `null`) vem da chamada ou de uma ação. O de uma ação some na fala seguinte dele;
o da chamada, quando `phase` volta a `live`. `phase` só é `live` com o aparelho conectado e, no Google, com o `agy` já
ouvindo; áudio caído volta a `connecting` até a oferta seguinte.

O `state` do WebSocket traz ainda três campos, iguais nos dois fornecedores; o cliente que não os conhece os ignora, e a tela segue sem eles
quando o servidor não os manda:

- `doing`: a ação sobre uma sessão que está em andamento, `{"id", "action", "text", "session"}` ou `null`. `action` é
  `close`, `interrupt`, `open` ou `send`; `text`, a frase pronta ("Fechando a sessão teste") e `session` é `null` enquanto a sessão ainda está nascendo. Sai quando a ação responde: se deu certo, aparece em `done`.
- `done`: o que a voz fez na chamada, até 20 itens, o mais novo primeiro: `{"id", "text", "asked", "at", "session"}`. `text` é a frase
  pronta ("Fechou a sessão teste"), `asked` a fala que pediu ou `null`, `at` em ms desde 1970 e `session` `{"server", "name"}` ou `null`
  (`server` vazio é este servidor). Só entra o que deu certo; leitura não entra. No Google, `asked` pode chegar num retrato seguinte.
- `unfulfilled`: `null` ou `{"id", "text", "action", "dismiss", "session"}`, quando a voz disse ter feito algo que não aconteceu. `action` é
  o texto do botão que faz a ação agora, `null` quando não há alvo certo; `dismiss`, o do que só tira o aviso.

O aparelho responde ao aviso com `{"type": "unfulfilled", "id", "run"}`: `run: true` faz a ação e `false` não; os dois tiram o aviso, e `id`
de um aviso que já saiu não faz nada. O resultado da ação aparece em `done`, ou em `error` se falhou.

**MCP da chamada do Google:** `/mcp/voice/`, só de loopback e só com o token da chamada aberta. Não é rota para clientes.

**Memória pela voz do dono:** as tools `memory_search`, `memory_read`, `memory_save` e `memory_forget` do `/mcp/` aceitam `sessao` quando quem
chama é a voz: com ela, o projeto da sessão e as camadas Pessoal e Conhecimento; sem ela, só as camadas, e o pedido da memória do
projeto volta `memory_voice_needs_session`. Pela voz, toda tool que muda algo
(`memory_save`, `memory_forget`, `send`, `scheduled_tasks`, as do `/mcp/assistant/` na rodada da chamada e a escrita de integração, também a
"sempre permitida" e a de outra máquina) volta `voice_not_asked` fora do turno de uma fala do dono.
