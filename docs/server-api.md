# Rotas do hangar-server

Referência das rotas do dono documentadas fora do código. Arquitetura e instalação: [README](../README.md).

**API de artefatos (Rust, somente o dono):** `GET /api/sessions/{name}/artifacts` retorna
`items` com referências de artefatos Claude (`id`, `url`, `title` e `version` opcional).
A consulta é passiva e não publica conteúdo.

**Modo noite (Rust, somente o dono):** `GET /api/night` traz o estado, as sessões e o prazo das perguntas abertas;
`POST /api/night` liga ou atualiza (hora de fim, sessões de fora, quem pode mesclar) e `POST /api/night/stop` desliga.
`GET /api/night/reports` lista os relatórios e `POST /api/night/reports` marca visto, autoriza um item ou troca uma escolha.

**Máquina principal (Rust, somente o dono):** a mesma configuração em todas as máquinas. Veja
[o que vai sozinho e o que espera o toque](USAGE.md#máquina-principal-a-mesma-configuração-em-todas).

| Rota | Quem chama | O que faz |
| --- | --- | --- |
| `GET /api/main-machine` | app | a escolha, o papel desta máquina, o andamento das três etapas (`settings`, `keys`, `rules`), as falhas, os conflitos, as diferenças e os envios. Nunca traz valor de segredo |
| `PUT /api/main-machine` | app ou outra máquina | grava a escolha: `{main, apart, known}` do app, `{main, apart, version}` repassada por outra máquina |
| `POST /api/main-machine/conflicts/seen` | app | `{seen: [{entry, at}]}`: o "Entendi" |
| `POST /api/main-machine/differences/sync` | app | `{entries: [{entry, keep}]}`, com `keep` = `here`, `main` ou `delete`. Responde `{id}` na hora, e o andamento sai no `GET` |
| `POST /api/main-machine/differences/copy` | app | o mesmo pedido, só para quem não tem a entrada: nenhuma outra versão é trocada. `keep` = `here` ou `main` |
| `POST /api/main-machine/differences/ignore` | app | `{entries}`: o "Deixar como está" |
| `GET /api/main-machine/entries` | outra máquina | o que a principal tem, em hashes; `{same: true}` se nada mudou desde a `revision` pedida |
| `POST /api/main-machine/deposit` | outra máquina | entrega à principal o que vai sozinho, com o hash esperado de cada entrada |
| `POST` e `GET /api/main-machine/heavy` | outra máquina | a ordem de um toque (uma entrada por pedido) e como ela está |
| `POST /api/main-machine/heavy/copy` | outra máquina | a ordem de `differences/copy`; o andamento sai no `GET` de `heavy` |
| `POST /api/main-machine/wake` | outra máquina | avisa que há novidade; a resposta traz a escolha em vigor |

**Tarefas por horário (Rust, somente o dono):** `GET /api/scheduled-tasks` lista as tarefas e o
fuso do servidor; `POST` cria (o `request_id` opcional faz a repetição devolver a mesma tarefa)
e `PUT /api/scheduled-tasks/{id}` edita com revisão. A mesma tarefa
oferece `PATCH /enabled`, `POST /run` e `DELETE` para ativar/pausar, executar agora e excluir.
Na tarefa que roda com webhook, `POST /webhook/rotate` troca o endereço e o segredo (devolvidos uma vez só), `POST /webhook/github`
(`{"repo"}`) cadastra o webhook no repositório pelo `gh` da máquina e `GET /webhook/deliveries` traz os últimos 100 avisos. A lista só
mostra essas tarefas com `?webhooks=1`.
O app nativo e o app do celular apresentam a lista e o editor em Configurações > Tarefas agendadas.
Veja [os horários, destinos e a retomada](USAGE.md#tarefas-agendadas).
