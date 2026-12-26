# Rotas do hangar-server

Referência das rotas do dono documentadas fora do código. Arquitetura e instalação: [README](../README.md).

**API de artefatos (Rust, somente o dono):** `GET /api/sessions/{name}/artifacts` retorna
`items` com referências de artefatos Claude (`id`, `url`, `title` e `version` opcional).
A consulta é passiva e não publica conteúdo.

**Modo noite (Rust, somente o dono):** `GET /api/night` traz o estado, as sessões e o prazo das perguntas abertas;
`POST /api/night` liga ou atualiza (hora de fim, sessões de fora, quem pode mesclar) e `POST /api/night/stop` desliga.
`GET /api/night/reports` lista os relatórios e `POST /api/night/reports` marca visto, autoriza um item ou troca uma escolha.

**Tarefas por horário (Rust, somente o dono):** `GET /api/scheduled-tasks` lista as tarefas e o
fuso do servidor; `POST` cria (o `request_id` opcional faz a repetição devolver a mesma tarefa)
e `PUT /api/scheduled-tasks/{id}` edita com revisão. A mesma tarefa
oferece `PATCH /enabled`, `POST /run` e `DELETE` para ativar/pausar, executar agora e excluir.
Na tarefa que roda com webhook, `POST /webhook/rotate` troca o endereço e o segredo (devolvidos uma vez só), `POST /webhook/github`
(`{"repo"}`) cadastra o webhook no repositório pelo `gh` da máquina e `GET /webhook/deliveries` traz os últimos 100 avisos. A lista só
mostra essas tarefas com `?webhooks=1`.
O app nativo e o app do celular apresentam a lista e o editor em Configurações > Tarefas agendadas.
Veja [os horários, destinos e a retomada](USAGE.md#tarefas-agendadas).
