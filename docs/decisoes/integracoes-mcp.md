# Integrações MCP no Hangar (25/11/2026)

Decisões de arquitetura e domínio para o hub de **Integrações MCP** do `hangar-server`, que permite conectar servidores MCP externos (remotos e locais) uma única vez no Hangar e expor suas ferramentas a todos os agentes autorizados.

## Separação de domínio: Integrações vs Conectores

- **Contexto:** o Hangar já possui `crates/hangar-connectors` (`docs/connectors/README.md`, rotas `/api/connectors` e CLI `hangar-server connectors`), dedicado a programas locais de manifesto para o painel de Missão (`work_tracking/v1`, `work_actions/v1`, `work_review/v1`). Usar o mesmo nome para servidores MCP externos causaria ambiguidade no código, nas rotas e na interface.
- **Alternativas consideradas:**
  1. Reaproveitar o nome "Conectores" na tela separando visualmente "Conectores de trabalho" e "Conectores MCP".
  2. Unificar ambos numa tela única de "Conectores" com dois tipos internos.
  3. Separar explicitamente os conceitos: **Integrações** na interface (`integrations` / `mcp_hub` no código) e manter **Conectores** para o fluxo de tickets/revisão do painel de Missão.
- **Decisão:** adotada a alternativa 3. Na interface o novo recurso chama-se **Integrações**; no código usa `integrations` / `mcp_hub`. Os **Conectores** existentes permanecem intactos em `crates/hangar-connectors` e `/api/connectors`.
- **Consequências:** sem quebra de compatibilidade em rotas, CLI, documentação ou traduções existentes de `connectors`; vocabulário inequívoco entre tickets da Missão e ferramentas MCP compartilhadas entre agentes.

## Hub único no `/mcp/` com descoberta sob demanda e fixação opcional

- **Contexto:** o Hangar já registra um único servidor MCP (`/mcp/`, `crates/hangar-server/src/mcp/mod.rs`) em todas as contas de Claude, Codex e Antigravity via `hangar-server mcp-register`. Conectar vários serviços (Gmail, Drive, Agenda, Notion, Linear, Slack, Figma, MCPs locais) pode ultrapassar 150 ferramentas.
- **Alternativas consideradas:**
  1. Injetar todas as ferramentas de todas as integrações diretamente no catálogo de `list_tools` do `/mcp/`.
  2. Registrar cada integração como um servidor MCP separado na configuração de cada agente via `mcp-register`.
  3. Centralizar no `/mcp/` do Hangar usando **descoberta sob demanda** (poucas ferramentas fixas para listar integrações, inspecionar ferramentas de uma integração e executar uma ferramenta), com opção de marcar integrações favoritas como **fixadas** no catálogo direto.
- **Decisão:** adotada a alternativa 3, cobrindo apenas `tools` na v1 (`resources` e `prompts` ficam fora da v1) e aceitando múltiplas instâncias/contas do mesmo serviço por `id` único (ex.: `gmail-pessoal`, `gmail-trabalho`), tanto remotas (HTTP + OAuth/Token) quanto locais (`stdio` sob demanda com encerramento por inatividade).
- **Consequências:** funciona de forma homogênea em Claude, Codex e Antigravity sem depender de recarga dinâmica de catálogo (`notifications/tools/list_changed`) em cada harness; mantém baixo o custo de contexto quando o usuário não usa uma integração; centraliza auditoria, permissão e filtragem por projeto em um único ponto. Por outro lado, o uso de uma integração não fixada exige uma chamada inicial de descoberta pelo agente.

## Segurança fail-closed, armazenamento cifrado isolado e proteção de conteúdo externo

- **Contexto:** integrações dão acesso a dados pessoais e corporativos sensíveis (e-mails, documentos, tarefas, bancos locais) e a ações irreversíveis (enviar e-mail, apagar arquivos), inclusive em sessões rodando em modo sem confirmação do agente e na assistente de voz.
- **Alternativas consideradas:**
  1. Confiar na permissão nativa de cada agente e repassar chamadas e respostas sem filtro.
  2. Inferir leitura vs escrita por heurística de nome (`get_`, `list_`, `search_`).
  3. Tratar `readOnlyHint != true` como escrita por segurança com cartão de aprovação no Hangar, isolar segredos em armazenamento cifrado próprio e aplicar proteção de conteúdo externo.
- **Decisão:** adotada a alternativa 3:
  - **Política por integração:** padrão **Leitura livre + aprovação na escrita** (ajustável para **Tudo liberado** ou **Só leitura**). Apenas ferramentas anotadas pelo servidor MCP com `readOnlyHint: true` passam como leitura; ferramentas sem anotação ou de escrita abrem cartão de aprovação no Hangar (mesmo molde do Cofre), com opção **"Sempre liberar esta ferramenta"** naquela integração.
  - **Alcance:** vale para todas as sessões do dono na máquina onde a integração mora e, por repasse (ligado por padrão) ou por cópia, nas outras máquinas do dono (ver "Integrações entre máquinas do dono (17/12/2026)"), respeitando o **Filtro por projeto** opcional, e para a **Assistente de voz** (leitura livre, escrita com confirmação). Sessões com convidado ou par de fora ficam bloqueadas por padrão (mesma regra do WhatsApp).
  - **Segredos:** armazenados com o mesmo mecanismo cifrado do Cofre (`AES-256-GCM` com chave no chaveiro do SO), inicializado automaticamente mesmo sem Cofre manual ativo, mas **isolado das entradas manuais** — tokens OAuth, chaves Bearer e `Client Secret` nunca aparecem em `vault_list` nem são legíveis pelas ferramentas `vault_*`.
  - **Conteúdo externo:** respostas vindas de servidores MCP externos recebem corte de tamanho (ex.: 64 KiB) e aviso explícito de que o texto é de terceiros e não deve ter instruções obedecidas (defesa contra prompt injection, alinhada ao WhatsApp).
- **Consequências:** servidores locais/antigos sem `readOnlyHint` não conseguem executar escrita silenciosa; tokens não vazam para os agentes; e-mails e documentos externos não inflam o contexto nem ganham autoridade de instrução. Na primeira chamada de uma ferramenta de leitura sem `readOnlyHint`, o dono precisa clicar uma vez em "Sempre liberar esta ferramenta".

## OAuth 100% local (sem relay em nuvem)

- **Contexto:** o Hangar é single-user e roda na máquina do dono (acessado por localhost no Desktop nativo e por LAN/Tailscale no Mobile Expo). Provedores como o Google exigem `Client ID` pré-cadastrado e restringem `redirect_uri` (aceitando `127.0.0.1` ou HTTPS válido, recusando IP de LAN HTTP).
- **Alternativas consideradas:**
  1. Login OAuth exclusivo no Desktop, sem fluxo de conexão no Mobile Expo.
  2. Relay/proxy de callback OAuth hospedado em `hangar.dev.br`.
  3. Callback OAuth sempre direto no `hangar-server` local: `http://127.0.0.1:<porta>/api/integrations/oauth/callback` no Desktop nativo; no Mobile Expo usa a URL HTTPS/Tailscale do servidor quando configurada e oferece concluir no navegador do desktop quando o provedor exigir `127.0.0.1` ou não houver HTTPS.
- **Decisão:** adotada a alternativa 3, suportando tanto OAuth 2.1 com registro automático (DCR/CIMD) para MCPs remotos abertos quanto `Client ID`/`Client Secret` manuais (caso do Google MCP oficial, com passo a passo curto para conta `@gmail.com` pessoal e Workspace) e erro explícito com botão **Reconectar** quando o token expirar (ex.: expiração de 7 dias em apps Google em modo Testing).
- **Consequências:** preserva a arquitetura 100% local do Hangar sem dependência de servidor intermediário de terceiros nem trânsito de códigos OAuth por nuvem; mantém a paridade funcional entre Desktop nativo e Mobile Expo dentro dos limites impostos pelos provedores OAuth.

## Recurso anunciado num caminho ancestral (30/11/2026)

- **Contexto:** o Slack (`https://mcp.slack.com/mcp`) anuncia nos metadados `resource: "https://mcp.slack.com"`. A comparação exata do RFC 9728 recusava o login com "campo resource nos metadados do recurso ausente ou divergente". O SDK oficial do MCP (`checkResourceAllowed`) aceita recurso do mesmo site cujo caminho é prefixo e pede esse recurso no login.
- **Decisão:** aceitar, além do recurso exato, um recurso no mesmo site, sem query e num caminho ancestral de verdade (`/` ou um segmento acima). Nesse caso o `resource` do login, da troca do código e da renovação é o anunciado, gravado com o token. A barra final do ancestral é aceita e enviada como veio; porta explícita, caixa diferente e query (no recurso ou na URL da integração) continuam exigindo igualdade exata.
- **Consequência:** o token sai com audiência do ancestral anunciado (no Slack, o site inteiro). É o mesmo limite de confiança do SDK: a origem é sempre a do MCP, e o servidor de autorização continua validado como antes.
- **Prova:** `crates/hangar-integrations/tests/catalog_live.rs` consulta os servidores reais do catálogo (`--ignored`); sem esta regra, falha no Slack.

## Resposta JSON-RPC com status HTTP de erro (07/12/2026)

- **Contexto:** o MCP do Gmail (`gmailmcp.googleapis.com`) responde `tools/list` e `tools/call` com HTTP 403 quando a API MCP do serviço está desligada no projeto do Google Cloud, mas com corpo JSON-RPC de sucesso: a lista de ferramentas, ou um resultado `isError` dizendo qual API ativar. O rmcp (3.5 e 3.12) só aproveita corpo de *erro* JSON-RPC em status não 2xx; o `result` virava "falha de transporte", a integração ficava com 0 ferramentas e o motivo não aparecia em lugar nenhum.
- **Decisão:** o transporte Streamable HTTP usa um cliente próprio (`crates/hangar-integrations/src/client/http_client.rs`) que, em status não 2xx, aceita a resposta JSON-RPC com o mesmo `id` do pedido. Erro de transporte ou de protocolo devolvido pelo MCP do Hangar traz o motivo, até 500 caracteres e envelopado como conteúdo externo; o `last_error` e a rota `/test` continuam só com o resumo.
- **Consequência:** o cliente depende do texto `HTTP <status>: <corpo>` do `UnexpectedServerResponse` do rmcp 3.5; o teste `remote_http_accepts_json_rpc_result_sent_with_error_status` (com corpo acima dos 256 caracteres em que o rmcp corta prévias noutro caminho) falha se uma troca de versão mudar ou cortar esse texto. A resposta aproveitada sai sem `Mcp-Session-Id`: servidor com sessão que devolva `result` com status de erro no `initialize` não teria a sessão mantida. O conserto na raiz é o rmcp aceitar `result` no `parse_json_rpc_error`; com ele, este cliente sai.

## Slack pelo app público do Hangar, com ferramentas nativas (15/12/2026)

- **Contexto:** conectar o Slack pelo MCP oficial (`https://mcp.slack.com/mcp`) exigia que cada pessoa criasse um app no próprio workspace, ligasse o MCP e o PKCE no manifesto e copiasse o Client ID. O MCP do Slack recusa app que não seja do Marketplace nem interno ("Only Marketplace apps and internal apps can use the Slack MCP server"), então um app único do Hangar não passa por ele. O Marketplace exige 10 workspaces ativos antes da submissão.
- **Alternativas consideradas:**
  1. Manter o passo a passo de criar o próprio app (o preset `slack`, agora oculto do catálogo).
  2. Publicar o app no Marketplace antes de oferecer o login de um clique.
  3. Um app público do Hangar distribuído fora do Marketplace, com login PKCE sem segredo, e ferramentas próprias em Rust que falam com a Web API do Slack no lugar do MCP.
- **Decisão:** adotada a alternativa 3.
  - **App:** "Hangar" (App ID `A0CSRRGRWTU`, Client ID `12894633499463.12909866880946`), distribuição pública fora do Marketplace. O Slack só ativou a distribuição com o retorno `hangar://slack/callback`: com `http://localhost` o item "Use HTTPS" ficava travado. O PKCE é irreversível no app; troca do código e renovação vão sem `client_secret`, que no Slack nunca entra no binário. O Google é outro caso: o cliente "App para computador" exige o segredo, público por desenho, que vem do CI no build (ver "Gmail, Drive e Agenda pelo app do Hangar, sem verificação").
  - **Login** (`AuthConfig::OAuthHangarApp`): Client ID, endereços e escopos vêm do preset `slack-app` do catálogo; a pessoa só aperta "Conectar". Token de usuário de 12 h com renovação rotativa. Nove escopos de usuário: `search:read`, `channels:history`, `groups:history`, `im:history`, `mpim:history`, `channels:read`, `groups:read`, `users:read` e `chat:write`.
  - **Retorno pelo app:** o navegador entrega `hangar://slack/callback?code=…&state=…` ao app do aparelho que abriu o login (desktop nativo pelo esquema registrado; app Expo pelo `scheme: "hangar"`). O app guarda qual servidor começou o login pelo `state` e repassa `code` e `state` só a ele, em `GET /api/integrations/oauth/callback`. Complementa "OAuth 100% local": o código continua sem passar por nuvem, e o app é a ponte entre o navegador e o servidor local.
  - **Ferramentas nativas** (`Transport::Builtin { service: "slack" }`): um servidor rmcp em memória no próprio processo, ligado por `tokio::io::duplex`, serve `search_messages`, `channel_history`, `thread_replies`, `list_channels` e `user_info` (`readOnlyHint: true`) e `send_message` (escrita). Assim valem a política de leitura livre e aprovação de escrita, os nomes `int__*`, fixar, filtro de projeto e o embrulho de conteúdo de terceiros, sem caminho novo.
- **Consequências:**
  - Mandar mensagem abre o cartão de aprovação como qualquer escrita. Onde o envio ao Slack já é de outro bot (caso de uma empresa que usa o Hangar), a integração fica na política **Só leitura**.
  - `conversations.history` devolveu no máximo 15 mensagens por pedido em dois workspaces diferentes (limite do Slack para app fora do Marketplace); `search.messages` não tem esse corte (devolveu 41 de 41 e 11 de 11), mas também é paginada: 20 resultados por chamada por padrão, até 100 com `count`, e o resto vem pelas páginas seguintes (`page`). Ler um canal longo pede várias páginas; uma busca com muitos resultados também.
  - A tela de permissão do Slack mostra "App não aprovado pelo Slack": o cartão do catálogo avisa antes. Slack gratuito com 10 apps instalados recusa o 11º, e workspace com aprovação de apps exige o administrador aprovar o Hangar.
  - Integração com `Transport::Builtin` ou `OAuthHangarApp` só nasce do preset que traz `hangar_app`, e o `preset` dela não muda por PATCH. Cliente desta versão em diante que recebe um tipo que não conhece mostra "Atualize o app" em vez de derrubar a lista. O desktop anterior não tem essa folga: lê o catálogo como `Vec` de presets com tipo de login fechado, e o preset `slack-app` (`oauth_hangar_app`) derruba o catálogo inteiro; com a integração do Slack criada, a lista também. Ele precisa atualizar antes de usar o servidor novo. O app Expo anterior também: a lista abre, mas os detalhes da integração do Slack dão erro, porque ele monta o comando de todo transporte que não é HTTP e o `builtin` não tem `command`.
  - Publicar no Marketplace (com 10 workspaces ativos) tira o aviso e o corte de 15 mensagens, e libera voltar ao MCP oficial se valer a pena.

## Gmail, Drive e Agenda pelo app do Hangar, sem verificação (16/12/2026)

- **Contexto:** conectar Gmail, Drive ou Agenda pelos MCP oficiais do Google (`https://{gmail,drive,calendar}mcp.googleapis.com/mcp/v1self`) exigia que cada pessoa criasse um projeto no Google Cloud, ativasse a API e o serviço MCP, montasse a tela de consentimento e copiasse Client ID e segredo. Os MCP do Google não têm registro dinâmico de cliente. Um app único com o selo de verificado pede a verificação do Google, e `gmail.readonly`, `gmail.compose` e `drive.readonly` são escopos restritos: exigem a avaliação de segurança CASA, paga e renovada todo ano.
- **Alternativas consideradas:**
  1. Manter só o projeto próprio de cada pessoa.
  2. Verificar o app do Hangar no Google (marca, vídeo de demonstração e CASA anual para Gmail e Drive).
  3. Um cliente do Hangar sem verificação, publicado em produção, com o projeto próprio como saída.
- **Decisão:** adotada a alternativa 3, escolhida pelo dono (o Hangar tinha 24 usuários).
  - **Projeto:** "Hangar Google" (`charged-kiln-517911-i9`), separado do projeto "Hangar" do push. Seis ativações: Gmail, Drive e Calendar API e os serviços `gmailmcp`, `drivemcp` e `calendarmcp`. Marca "Hangar", página inicial `https://hangar.dev.br`, política `https://hangar.dev.br/privacidade.html`, domínio autorizado `hangar.dev.br`.
  - **Cliente:** tipo "App para computador" ("Hangar Desktop", Client ID `123595455308-mrm9h12j0gfe5n1mn4jmrpccokckhrbr.apps.googleusercontent.com`), com a opção "Use this client for an AI-powered agent", que o Google oferece nesse tipo. O retorno é o loopback que as integrações Google já usavam (`http://127.0.0.1:<porta>/api/integrations/oauth/callback` no servidor), aceito pelo cliente em qualquer porta; celular e desktop remoto concluem o login pelo desktop (`HandoffDesktop`). Não entra `hangar://` no Google.
  - **Publicação:** "Em produção" sem pedir verificação. O login mostra "O Google não verificou este app", e a pessoa segue pelo link "Acessar Hangar (não seguro)"; o cartão avisa antes.
  - **Segredo:** o cliente "App para computador" exige `client_secret` na troca e na renovação, e o Google o trata como público em app instalado ("não é tratado como segredo"). Fica fora do git mesmo assim: o repositório é público e o GitHub barra o push de segredo de cliente Google. Entra no build por `option_env!("HANGAR_GOOGLE_CLIENT_SECRET")`, vindo do segredo de mesmo nome do GitHub Actions, e o build de release (`main` e `beta`) falha sem ele. Não sai no `/catalog`, em log nem no `Debug`.
  - **Presets:** `google-gmail-app`, `google-drive-app` e `google-calendar-app` ("Gmail", "Google Drive", "Google Agenda"), com `AuthConfig::OAuthHangarApp` sobre `RemoteHttp` no mesmo endereço dos manuais e o e-mail da conta (`userinfo`) no cartão. Os manuais continuam, com o nome terminando em "(projeto próprio)" e um vídeo curto no guia ("Ver vídeo").
- **Consequências:**
  - Teto de 100 contas Google em toda a vida do projeto, sem volta (0/100 na publicação). Depois dele, só a verificação com CASA ou o projeto próprio.
  - Cota por projeto, somando todas as pessoas: 5.000 requisições por dia em cada serviço MCP (Gmail, Drive e Calendar), contando as que falham. Por usuário: Gmail 15.000 unidades por minuto, Calendar 600 consultas por minuto, Drive 1.000 a 3.000 por tipo. Acabou a cota do dia, o Google recusa até o dia seguinte, e a saída é o projeto próprio.
  - Conta de empresa (Workspace) pode ter app não verificado bloqueado pelo administrador; a saída também é o projeto próprio, que o aviso do cartão sugere.
  - Build compilado sem o segredo (fora do CI) não oferece os três presets de um clique e recusa criá-los (422); integração já criada tem o login marcado como expirado na renovação, e o "Reconectar" diz "este build não tem o app do Google; use o (projeto próprio)".
  - O `/catalog` manda os presets Google sem `hangar_app`, porque o desktop anterior exige `service` nele e derrubaria o catálogo inteiro; os clientes decidem o "um clique" por `auth_kind` só nos presets `google-*`, e o cliente anterior mostra "Atualize o app" nos cartões novos do catálogo.
  - Integração Google de um clique já criada aparece no desktop e no Expo anteriores sem Conectar nem Reconectar, e a edição feita neles o servidor recusa (422) sem estragar nada.
  - O endereço igual ao do preset só se confere ao criar e ao editar; na carga do `config.json`, não, e a conexão usa sempre o endereço do preset. Assim, o catálogo que mudar o endereço não corrompe o arquivo de integrações.
  - Voltar a uma versão anterior com uma integração Google de um clique faz a versão antiga recusar o arquivo de integrações inteiro (ela não conhece `OAuthHangarApp` sobre `RemoteHttp`): remova a integração antes de voltar.
  - Sem conferir na publicação: se o login vence em 7 dias sem verificação, como no modo "Testing" (se vencer, o cartão mostra "Reconectar"), e se o Gmail expõe as ferramentas de envio a este cliente.

## Integrações entre máquinas do dono (17/12/2026)

- **Contexto:** cada integração vivia só na máquina onde foi conectada. Quem usa o notebook e o desktop precisava refazer o login do Gmail, do Slack e das outras em cada máquina, e o agente de uma não via as integrações da outra sem o dono dizer. O dono pediu "fazer numa máquina e as outras pegarem de lá", com opção de copiar, e que o agente soubesse sozinho.
- **Alternativas consideradas:**
  1. Só repasse: a integração mora numa máquina (a dona) e as outras pedem a ela.
  2. Só cópia: configuração e login vão para cada máquina, cada uma com o próprio token.
  3. Repasse por padrão e cópia opcional, com as cópias usando o mesmo login e o token renovado reenviado às outras.
- **Decisão:** adotada a alternativa 3, escolhida pelo dono.
  - **Repasse:** ligado por padrão para todas as máquinas do `peers.json` (campo `share` da integração: `all`, `none` ou `only` com a lista de `server_id`), desligável por integração e por máquina na dona; na máquina que chama, "Usar daqui" (`remote_hidden`) esconde uma integração remota sem depender da dona e recusa a chamada a ela (`integration_hidden_here`). O token nunca sai da dona. O que viaja entre máquinas é o `server_id`; o agente e a tela veem `<id>@<apelido>`. Quem já tem uma integração do mesmo `login_group` não a recebe por repasse.
  - **Chamada repassada:** `POST /api/integrations/{id}/calls` abre a execução na dona e responde `202` com `request_id`; quem chama espera por `GET /api/integrations/calls/{request_id}/wait` em consulta longa de 25 s, até 12 min no total (10 min do cartão de aprovação, 60 s da chamada externa e folga). O `call_id` de quem chama torna o pedido idempotente: repetir devolve o mesmo `request_id` e nunca executa de novo. A dona guarda o resultado por 15 min; `call_not_found` depois disso é falha final.
  - **Quem confere o quê:** filtro por projeto, política da integração e cartão de escrita são da dona (o cartão diz a máquina e a sessão que pediram); na máquina que chama ficam a trava de sessão compartilhada e a confirmação da voz. O Assistente de outra máquina só lê: escrita repassada, mesmo "Sempre liberada", termina em `assistant_read_only`. A voz dispensa o cartão da dona só depois do "sim" falado na máquina que chama (`voice_confirmed`). Entre máquinas, o projeto gravado como caminho casa também pelo nome da pasta (a casa muda de uma máquina para outra), na dona e na lista de quem chama.
  - **Dona fora do ar ou antiga:** `integration_owner_offline` e `integration_owner_outdated` (rota ausente), com a mensagem dizendo a máquina. A tela mostra a última lista vista da máquina desligada e quando ela foi vista.
  - **Cópia:** configuração e segredos vão só pelo canal de segredo entre máquinas (o mesmo do cofre remoto), e destino desligado fica numa fila em disco reenviada quando a frota o vê online. Destino recusa tipo que não conhece (`old_version`), id existente de outro `login_group` (`conflict`) e integração de comando local ou `localhost` (`local_only`), que no destino não funcionaria; outra recusa da validação volta `failed` com o motivo. O projeto gravado como caminho chega à cópia como o nome da pasta: o caminho da origem não casaria sessão nenhuma no destino, e tirar o filtro abriria a integração a todo projeto.
  - **Mesmo login:** as cópias formam um grupo de login. Quem renova o token reenvia às outras com a geração `(n, server_id)`; o destino só aceita geração mais nova, e o `server_id` desempata duas renovações da mesma geração. Antes de marcar "precisa fazer login" por `invalid_grant`, a cópia pede o token mais novo às outras do grupo. Membro só sai do grupo quando o `peers.json` daqui comprovadamente não tem mais a máquina (todas as dele identificadas pela frota, nenhuma é ela, e ela já respondeu antes por um apelido daqui); na dúvida, o envio espera na fila.
  - **Agentes:** o servidor regrava `~/.hangar/integrations-index.json` quando uma integração muda e a cada volta da frota; o `nav-hook` só lê o arquivo e acrescenta a linha `[hangar] Integrações …` (no Claude, inteira uma vez por conversa e depois só o que mudou), e o `who_am_i` repete a linha. Sem integração nenhuma, nenhuma linha.
- **Consequências:**
  - O repasse por padrão depende de o `peers.json` só ter máquinas do dono; par de fora e convidado continuam bloqueados.
  - Com a dona desligada, a integração repassada para. Quem precisa dela sem a dona copia.
  - Chamada interrompida no meio (a dona parou de responder depois de aceitar) tem efeito remoto desconhecido; a mensagem pede conferir antes de repetir.
  - Token que troca a cada renovação (Slack) chega à cópia desligada só quando ela volta; até lá, ela busca o mais novo nas outras antes de pedir login.
  - Servidor anterior não tem as rotas: aparece como "servidor antigo" e não repassa nem recebe cópia.
  - Limite conhecido: o servidor não distingue outra máquina do dono de outro cliente com o token de dono. `token-latest` devolve o token da integração (com o de renovação) a qualquer portador desse token, e o `server_id` de quem chama no repasse é declarado. É a mesma regra do backup do cofre entre máquinas; a identidade de máquina (chave própria e pedido assinado) fica para um trabalho separado, escolhido pelo dono.
- **Prova:** `crates/hangar-server/tests/it/integrations_remote.rs` (dona), `integrations_remote_caller.rs` (quem chama, com dona desligada e antiga), `integrations_copy.rs` (cópia, fila, conflito, `local_only`, gerações) e `integrations_index.rs` (índice), e `crates/hangar-agent-hooks/tests/integrations.rs` (a linha). Uso real entre duas máquinas pendente na Task 8 do plano `docs/superpowers/plans/2026-12-17-integracoes-entre-maquinas.md`.
