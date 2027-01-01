# Harnesses — Claude, Codex, Pi, omp, Kimi, Antigravity, OpenCode

Decisões medidas, com data e número. As regras vigentes ficam na seção abaixo (o `AGENTS.md`
só aponta para cá); a medição que sustenta cada uma mora na entrada de mesmo assunto.

## Regras vigentes

- **Reconhecimento e reconciliação de entradas de hooks são do `hangar-harness-hooks`.**
  O crate recebe JSON, caminhos, seleção e plataforma; contas concretas, descoberta,
  trava e gravação ficam na composição de `harness_setup/hooks.rs`, do `hangar-harness-setup`.
  A fachada conserva os consumidores e os formatos existentes. Os testes da lógica
  acompanham o crate; os testes de instalação ficam no `hangar-harness-setup`.

- **O condutor dos agentes com terminal é do `hangar-terminal-drive`.** Pi, omp, Kimi e
  Antigravity usam o mesmo condutor de envio e controle. O Codex aberto diretamente no terminal
  usa a entrada física desse condutor. O `hangar-server` mantém a descoberta, a fila, a observação
  e a implementação de `OtherIo` que fala com o terminal. A identidade das perguntas, permissões
  e menus fica no `hangar-interactions`, compartilhado com os outros atores. Ver
  [condutor de terminal em crate próprio](#condutor-de-terminal-em-crate-próprio-28112026).

- **O Kimi segue os modos de entrega de Claude e Codex.** Com a sessão trabalhando, Direto e a escolha do
  Jev entram no turno pelo Ctrl+S da fila da TUI, que não corta o trabalho; por isso, no Kimi, "Na conversa"
  também sai como envio direto. A tela do Kimi não cria pergunta: `❯ 1. …` é a mensagem da pessoa (no
  histórico e na fila da TUI). Pergunta e aprovação vêm do arquivo da conversa, e o painel aberto (rodapé
  `↵ confirm`, `↵ choose`) só segura a caixa contra digitação e Escape. Ver
  [o Kimi segue a entrega dos outros](#o-kimi-segue-a-entrega-dos-outros-e-não-lê-pergunta-da-tela-27112026).

- **Permissão do Kimi vem do wire do agente principal.** `permission.set_mode` decide o modo,
  com leitura incremental; ausência de evento após o primeiro registro válido é o estado inicial
  manual do Kimi. O rodapé é configurável e não comprova permissão. A troca dirige `/permission`,
  preserva rascunho e confirma a escolha; antes do primeiro wire, confere o tique do seletor e o
  fecha. `--yolo` e `--auto` só entram na conversa nova: retomar conserva a escolha persistida.
  Ver [permissões e envio direto do Kimi](#permissões-e-envio-direto-do-kimi-27112026).

- **Continuação automática só depois de parada passageira, uma vez, por um registro só.** Rede, stream
  perdido ou 5xx (este uma vez por corrente) continuam quando a sondagem compartilhada alcança o
  provedor, até 2 h depois da parada. Toda continuação automática, inclusive a troca de conta no limite
  e o login recusado, passa pelo `Ledger` de `hangar-auto-continue` antes de reabrir: uma por linha de
  erro, 2 seguidas sem resposta real (a corrente expira em 30 min), 3 por hora. Na troca de conta o teto
  só vale para o turno que o próprio Hangar começou com um "continue". A mensagem da pessoa pelo `/input`
  (fora recado `[de: …]`/`[painel: …]` e o próprio "continue") zera a corrente. Barrada, nada reabre e
  nenhuma conta fica gasta. A espera é nota neutra na conversa, nunca faixa; o Cancelar é marcado no
  registro e responde na hora, e a agenda confere a marca antes de mandar. Reboot da máquina continua
  uma vez com ressalva; falta de memória só pelo botão. O retorno da filha ligada pula o "continue"
  automático ao decidir quem pediu o turno, e a linha de erro da API não volta como resposta. Ver
  [continuar sozinho](#continuar-sozinho-depois-de-parada-passageira-27112026).

- **A guarda do modo noite passa pelos mesmos hooks das outras guardas e lê o estado do disco.** Claude, Codex e
  Antigravity recebem a regra por hook; Kimi, Pi e omp, junto de cada mensagem (`session_write/input.rs`). Ferramenta nova
  que age fora da pasta da sessão entra no `GUARD_MATCHER` de `hangar-harness-hooks`; sem isso a guarda não a vê. Ver
  [modo noite](plataforma.md#modo-noite-22122026).

- **Comando de hook do Codex no Windows é PowerShell 5.1: `&` antes do programa entre aspas, nunca `||`.** O que não
  barra termina em `; exit 0` (`codex_hooks::never_blocks`, usado pelo `hooks.json` e pelos hooks da conversa em
  `runtime/codex_launch/recall.rs`); o guarda, em `; exit $LASTEXITCODE`, porque o código 2 é o que bloqueia. Ver
  [hooks da memória no PowerShell](#hooks-da-memória-do-codex-no-powershell-23122026).

- **O Kimi fica só com os provedores dele: motor nenhum vai ao `config.toml` do Kimi.** O espelho de
  credenciais (`engines/mirrors.rs`) leva motores só ao Pi e ao Codex (`SYNC_TARGETS`); "Sincronizar"
  e o reparo de credenciais da saúde não oferecem o Kimi, e a subida tira os blocos
  `# >>> hangar: provedor …` que versões antigas gravaram lá (`purge_kimi`), e também o motor que o
  Kimi regravou sem esse comentário, reconhecido pelo nome, pela chave e pelo endereço do motor. Hook do Hangar no Kimi
  só com evento que o Kimi Code conhece: o `TurnStarted` antigo sai no reparo da subida
  (`kimi_hooks::RETIRED_EVENTS`). Ver
  [Kimi só com os provedores dele](#kimi-só-com-os-provedores-dele-24112026).

- **Antigravity (`agy`) roda o binário oficial do Google, sem ler o login nem chamar o Google.**
  Com terminal, a TUI fica no tmux; o estado vem dos hooks `SessionStart`, `PreInvocation`,
  `PostInvocation` e `Stop` (`provider_hooks` `agy-state-hook`), nunca de `PreToolUse` ou
  `PostToolUse`, onde a resposta `{}` bloqueia a ferramenta (o único `PreToolUse` é a guarda, regra abaixo). A conversa vem do
  `transcript_full.jsonl` (`hangar-transcript/src/antigravity.rs`), achado pelo bilhete do hook desta vida do pane e,
  sem ele, pelo `--conversation <id>` do argv do `agy` (a reabertura numa conversa conhecida não espera o primeiro
  pedido para mostrar o chat); a tela diz permissão e ocupado
  (`agy_analyze`), e o rodapé (`agy_footer`) diz modo e modelo. Conta adicional
  (`~/.antigravity-<nome>`) só abre sem terminal: o `agy` interativo só lê `~/.gemini`, e só o `agy acp` aceita
  `--gemini-dir`, que a sessão, o login e o logout da conta levam. Escolher a conta sem dizer a superfície abre sem
  terminal; pedir terminal é 409 `erro_conta_antigravity_adicional`, e os Termos (tela do `agy` com terminal)
  ficam só na padrão. `agy models` e `/usage`, que não aceitam a pasta, rodam com o HOME de
  `Account::cli_home` (`~/.hangar/antigravity-home/<nome>`, com `.gemini` apontando para a conta, fora dela
  para nada que a percorra entrar em laço). O login de toda conta, a padrão também, vai para o arquivo da pasta dela
  pelo `SSH_CONNECTION` falso de `env::process_env`: o chaveiro é uma vaga só para todas as contas, e todo `agy` vivo
  a regrava ao renovar o token ([medição](#conta-adicional-do-antigravity-sem-terminal-04122026),
  [chaveiro trocando a conta](#login-da-conta-padrão-do-antigravity-no-arquivo-dela-04122026)). O e-mail da conta na
  tela vem do log `cli-*` aberto por último na pasta, pela hora no nome (`probe::signed_email`), só com login; a data
  de alteração não serve, porque uma sessão longa segue escrevendo no log dela. Login por `agy acp --login`,
  com o link aberto e o código colado pela pessoa. O Hangar nunca lê o token, nunca chama endpoint
  do Google, nunca troca de conta sozinho e nunca aceita os Termos pela pessoa; a atualização
  automática do `agy` fica desligada. Abrir em "manual" com terminal é 409
  `erro_permissao_manual_sem_terminal` (a TUI não tem flag para ele); depois de aberta, o modo troca
  pelo shift+tab (`BTab`), lido e confirmado no rodapé, e sai no `claude_permission_mode` do `state`
  pelas rotas de modo do Claude. O modelo troca por `/model <id>`, confirmado pelo rodapé ou pela
  linha "Model set to" (`antigravity/models` e `antigravity/model` em `provider_models`). Troca de
  modo ou modelo só com a sessão parada e a caixa vazia. O contexto da linha é `input_tokens +
  cache_read_tokens` da última `PLANNER_RESPONSE`, com `window: 0` (janela desconhecida). Ver
  [Antigravity com terminal](#antigravity-agy-com-terminal-23112026).
- **Antigravity sem escolha de permissão abre como o Claude da máquina.** Sem modo no pedido nem padrão
  salvo (ou com o `manual` salvo, que não vale com terminal), o `resolve_open()` usa o `permissions.defaultMode` do `settings.json` principal
  (`antigravity_default`): ausente é bypass, como no Claude; `bypassPermissions`, `acceptEdits` e
  `plan` passam; `default`, `auto`, `dontAsk` ou leitura que falha deixam o `agy` sem flag (falha
  vira aviso da abertura). A tela mostra esse modo pelo `account_permission` de `/api/session-defaults`.
  "Sem login" lido do `agy models` vale 5 s no servidor (logado, 60 s), e a nova conversa relê a conta
  quando o login termina pelo Hangar, quando a janela ou o app volta e, no nativo, antes de recusar o
  Enviar. Ver [Permissão padrão e login relido](#antigravity-permissão-padrão-e-login-relido-29112026).

- **Antigravity fala com o Hangar pelo MCP `hangar` em stdio e pelos hooks, como Claude e Codex.** O `agy`
  só manda cabeçalho fixo ao MCP HTTP: o `mcp-register` grava em `~/.gemini/config/mcp_config.json` o
  lançador `~/.local/bin/hangar-mcp-stdio` (`.cmd` no Windows), que roda `hangar-server mcp-stdio`
  (crate `hangar-mcp-stdio`), com `timeoutSeconds: 900` para o cofre e o `new_session` noutra máquina; a ponte lê o token do `.env` e a
  identidade do ambiente que o `agy` repassa ao filho (`CP_SESSION_KEY`, `TMUX_PANE`, `CP_SESSION_NAME`,
  `HANGAR_JEV`). No `settings.json` do `agy` entram só as regras de `settings::HANGAR_RULES`: as quatro
  tools de recado (`mcp(hangar/send)`…) e o CLI de recado e do navegador, nunca `command(hangar-send)`
  inteiro (o `--new` escaparia da aprovação), e o `statusLine` da cota. No sandbox do terminal (modo `auto`, o padrão) o `~/.hangar`
  some e IP direto é recusado: `hangar-send`/`hangar-preview` só rodam com `BypassSandbox`, e o
  `SessionStart` avisa isso ao modelo. O `agy-state-hook` injeta por `injectSteps` (`systemMessage`, fora
  do chat): no `SessionStart` o aviso do sandbox e o protocolo do grupo; no `PreInvocation` com
  `invocationNum` 0 (cada mensagem) a dica do navegador. A guarda `agy-guard-tmux` (`run_command|view_file|
  grep_search`) sempre sai 0 com `decision`: `{}` ou saída diferente de zero barram a ferramenta. A
  confirmação da fila tira o `/plan ` que o modo plano põe na mensagem e aceita o carimbo em segundos
  inteiros do mesmo segundo do despacho. Cada conta tem a cota dela, no `hangar-quota.json` da pasta da conta, e a lista
  de cotas lê o de cada uma. A cota da conta padrão vem também da statusline do `agy`
  (`agy-statusline`, `hangar-antigravity/src/quota.rs`): o Hangar ocupa o `statusLine` vazio com
  `stack_with_default` (a barra padrão, de onde o pane lê modo e modelo, continua), o `agy` passa a `quota` a
  cada mudança de estado e o comando grava `hangar-quota.json` na pasta da conta sem imprimir nada, só no `agy` com o
  `SSH_CONNECTION` do Hangar (o de fora entra pelo chaveiro, talvez noutra conta Google); a lista
  de cotas lê esse arquivo a cada pedido, e janela com `reset_time` vencido volta zerada. Statusline da
  pessoa fica, e a conta fica sem cota. O `agy -p /usage --output-format json` (`hangar-antigravity/src/usage.rs`)
  grava no mesmo arquivo, só a pedido: o Atualizar das rotas `/api/cotas` e `/api/credenciais` (`forcar`; espera até
  3 s antes de responder; de novo só depois de 5 s), a troca por limite com a leitura guardada mais velha que 1 min e o
  fim de turno do `agy acp` de qualquer conta. A leitura comum dessas rotas só lê o arquivo: a pílula de conta do nativo
  as relê a cada 5 min, e o `/usage` nelas virava consulta por relógio. A leitura interna de cotas (sonho, abertura,
  troca de conta) também só lê o arquivo. Toda consulta do `agy` em segundo plano (`--version`, `models`, `/usage`,
  logout) roda sem tela e com `BROWSER` mudo (`ProcessEnv::without_browser`): sem login guardado o `agy` abria o
  login do Google no navegador da máquina sozinho; quem pede login é a pessoa, pela tela de contas. Uma chamada por vez em cada conta (trava
  em memória do processo; sem ser o Atualizar, quem pede com outra em curso não espera); falha também espera 1 min, só na conta que falhou,
  contado do fim dela; `agy` abaixo de `version::MIN` ou sem versão lida não recebe o `/usage`; nunca por relógio próprio. O grupo do Gemini
  vira `5h`/`7d` gerais e os outros grupos janelas por modelo (sem ele, todos ficam por modelo); sair da conta pelo
  Hangar apaga a cota guardada, e o `/usage` que responde sem login também. Só com `agy` 1.5.19 ou mais novo (`version::STATUS_LINE_MIN`, a versão medida) e só na
  conta padrão: o comando grava sempre nela, porque o `agy` com terminal ignora `GEMINI_HOME`. O mesmo comando grava o retrato da conversa
  (`hangar-status/<conversa>.json`: janela de contexto, modelo, modo, estado, subagentes), de onde a linha da sessão
  com terminal tira a janela do contexto. Com terminal, orientar é o Alt+M da fila da TUI (`▸ <texto> (alt+m to send
  immediately)`), como o Ctrl+S do Kimi (`session_write::input::tui_queue`); o turno com terminal que parou numa falha do
  modelo ou da API (o último `ERROR_MESSAGE` sem resposta do modelo depois) ganha pelo ator o mesmo aviso
  `headless_turno_erro` do sem terminal, com o texto dele (`acp::failure_text`); a tentativa que o `agy` recupera não
  conta. O leitor do transcript não converte o passo: o `agy acp` grava o mesmo arquivo, e o sem terminal já avisa
  pelo ACP. Ver
  [Cota do Antigravity pela statusline](#cota-do-antigravity-pela-statusline-28112026),
  [Cota pelo `/usage` a pedido](#cota-do-antigravity-pelo-usage-a-pedido-01122026) e
  [Antigravity com terminal: contexto, orientar e erros](#antigravity-com-terminal-contexto-orientar-e-erros-28112026). A tela dos Termos e a das cores do
  primeiro uso viram cartão (`agy_terms`, `agy_onboarding_list`), e a tecla só sai da opção que a pessoa
  tocou; o Hangar nunca aceita os Termos sozinho. Na página de contas o aceite é pelo painel (desktop e
  Expo): o servidor abre o `agy` numa janela escondida (`term-agy-terms-`, `@cp_hidden` antes do comando),
  confirma a tela de cores sozinho, mostra os Termos e só aperta a opção tocada
  (`/api/antigravity-contas/default/termos`, condutor puro em `hangar-antigravity/src/terms.rs`); "Abrir no
  terminal" fica como saída. Janela que não fecha no fim (o psmux responde 0 ao `kill-session` com ela viva)
  fica registrada no diário e sai na próxima tentativa ou na subida. Ver [Termos pela página de contas](#termos-do-antigravity-pela-página-de-contas-25112026). Ver
  [MCP, hooks e sandbox do Antigravity](#antigravity-mcp-hooks-e-sandbox-24112026).

- **OpenCode é uma conversa no serviço local dele, e o terminal é mais um cliente dela.** Só o OpenCode 2
  (`service::MIN_VERSION`): a linha 1 não tem a API. A versão nova converte o banco da antiga: o Hangar só o instala
  a pedido (tela Agentes ou `harness-setup install`), depois de copiar os dados (`opencode_data.rs`), e nunca o atualiza. Ele não tem wrapper, e o card conta
  só o programa, não a pasta de dados, que pode ser a da linha 1. O crate `hangar-opencode` acha o serviço pelo
  arquivo que ele publica (só da própria pessoa, só loopback, pid conferido), fala HTTP e escuta um fluxo de eventos para todas as sessões
  (`events::Hub`); o ator (`runtime/opencode.rs`, `runtime/opencode_link.rs`) é o mesmo com o pane aberto ou fechado,
  sem processo próprio nem cano. Por isso o vínculo é sempre sem terminal (`locate.rs`), abrir ou fechar o terminal
  não toca na conversa, e o `headless` da linha só diz se há pane. O pane roda `opencode --session <id>` e só abre
  depois da conversa pronta: com id desconhecido o OpenCode criaria outra.
  O id da conversa nova é sempre o que o OpenCode escolhe (`create_conversation`, na abertura e na troca de agente), nunca um
  gerado aqui: com id de outro formato, o servidor dele recusa o modelo grátis como limite esgotado. A exceção é a conversa que
  sumiu antes da primeira mensagem: ela é recriada com o id já gravado no arquivo da sessão. Ver
  [O id da conversa é do OpenCode](#o-id-da-conversa-é-do-opencode-27122026).
  O serviço sobe só por quem precisa (abrir a sessão, mensagem na fila, troca de modelo ou de modo, lista de modelos, conectar provedor),
  fora do cgroup do servidor, sem variável de sessão e sem os segredos do servidor, que chegariam às ferramentas; o que nasceu dentro de uma sessão é recusado
  (`opencode_service_in_session`). O chat lê um espelho no formato do Claude
  (`~/.hangar/opencode-transcripts/<ses_…>.jsonl`), que também alimenta o Arquivo e a busca, nunca o banco do OpenCode.
  Sem hook dele, é o ator que grava o marcador `.hangar-state` de turno começado, esperando e parado, de onde saem os
  avisos no celular; antes do primeiro retrato não grava, porque "parado" avisaria um fim que não houve.
  O id da mensagem sai do id da linha da fila, então repetir o envio devolve a mesma mensagem, e o recibo confere o id,
  não o texto.
  Permissão é regra da conversa (`modes.rs`) e vale para os subagentes: a conversa nova sem escolha nem padrão salvo abre no
  modo do Claude da máquina, como o Antigravity (`antigravity_default`: ausente é bypass; `default`, `auto`, `dontAsk` ou leitura
  que falha deixam as regras do próprio OpenCode), e a tela o mostra pelo `account_permission`. O modo se decide na abertura:
  sidecar que já existe sem modo e conversa retomada sem escolha ficam nas regras do OpenCode, e a mudança de máquina de uma
  dessas abre em `manual`. A filha segue o modo da criadora (auto e não perguntar viram `manual`; criadora sem modo conhecido deixa
  as regras do OpenCode), e o padrão salvo do dono vale também para o convidado. O modo gravado volta a valer se alguém mudar a regra por fora, e a conversa retomada sem modo perde a regra da
  sessão que fechou. Em bypass, o motor responde sozinho só ao consentimento único da busca na internet (`web_search_consent`),
  com `allow`; outro formulário, ou resposta que falha, vira cartão. Ver
  [OpenCode abre em bypass](#opencode-abre-em-bypass-26122026). Nenhuma mensagem sai com a troca de modo pendente nem depois de uma que falhou: a conversa é relida
  antes. O modelo escolhido ao retomar segura as mensagens do mesmo jeito, até o OpenCode aceitar ou recusar. Regra recusada
  outra vez continua segurando, com o motivo na tela. Chat que parou de acompanhar a conversa vai ao diário, não à tela.
  Os modos que perguntam cobrem também as ferramentas de servidor MCP (`*_*`), que o OpenCode libera; o que a
  pessoa proíbe na configuração dela para leitura continua valendo, porque o Hangar não escreve regra de leitura.
  O convidado abre como o dono; o marcado para pedir aprovação abre no modo que pergunta e fica só no chat, porque a TUI
  responderia por ele. "Permitir sempre" grava a regra no projeto inteiro do OpenCode, e o cartão diz isso; ao marcado, o
  servidor recusa. O texto que vem do OpenCode (recusa, saída do serviço) vai à tela, nunca ao registro.
  `GET /api/model` traz a chave do provedor em `settings`: do servidor saem só id, nome, variantes, o nome do provedor
  e se o modelo é de graça (custo zero só vale no provedor `opencode`: num login por assinatura ele também vem zerado), mais o
  `offer`: família, lançamento, preço de tabela e a chave que reconhece o mesmo modelo em outro provedor. O servidor calcula, os
  apps só agrupam. Ver [Modelos do OpenCode por família](frontend.md#modelos-do-opencode-por-família-25122026).
  **O contexto da linha** é a soma dos tokens da última resposta com consumo sobre o `limit.context` do modelo, como na
  tela dele, e não a rota `/api/experimental/.../context/usage`, que falta nas versões mais antigas que o Hangar aceita.
  Leitura que falha vai ao registro, só com a causa. Ver [OpenCode com chat e terminal](#opencode-com-chat-e-terminal-23122026).
  **A cota da linha** (`usage_windows`) é só a que vale para o modelo em uso, e só se pergunta ao Console quando o provedor
  do modelo é do login dele. Ver [Cota do OpenCode](#cota-do-opencode-24122026).
  **Provedor, chave e login são do OpenCode** (`opencode_providers.rs`): a lista e as formas de entrar vêm de
  `/api/integration`, a chave passa direto para ele e não é gravada nem devolvida, nem no texto de uma recusa. Só o app do
  dono usa essas rotas; sessão com o MCP do Hangar é recusada. `GET /api/credential` devolve o segredo e não é chamado. A
  tela de Contas não sobe o serviço: parado, mostra os conectados da última leitura
  (`~/.hangar/opencode-providers.json`, sem segredo). Ver [Provedores do OpenCode em Contas](#provedores-do-opencode-em-contas-24122026).
  **Subagente é outra conversa dele, com `parentID`.** Quem diz se ele roda é o ator (`opencode_link/children.rs`), nunca o
  arquivo; sem resposta do OpenCode ninguém fica rodando por palpite. Da filha sobem só começo e fim de execução, ferramenta e
  passo, e o custo, nunca o texto aos pedaços. O `cost_usd` da linha é o `cost` da conversa mais o de cada filha, porque o OpenCode
  os guarda separados; zero não vai à tela. Parar vai da mais funda para cima e confere de novo no fim, porque a filha parada acorda a
  de cima. Ver [Subagentes do OpenCode](#subagentes-do-opencode-24122026).
  **Na troca de agente ele não tem conta:** o destino é sempre `opencode:default`, com o modelo `provedor/modelo` e a variante
  conferidos na lista dele antes de parar a origem, numa conversa nova. De OpenCode para OpenCode é recusado, e a troca
  automática por limite não o inclui. A saída lê o espelho, só depois de ele alcançar a conversa, e o serviço parado não é subido para sair.
  A parada apaga o sidecar da própria chave, senão a volta da troca de máquina acharia a sessão ainda aberta. Ver
  [Troca de agente e de máquina no OpenCode](#troca-de-agente-e-de-máquina-no-opencode-24122026).
  **A tela Custos lê o espelho** (`hangar-costs/simple.rs`), que leva o `cost` de cada resposta e de cada compactação. Ele vale
  no lugar da tabela quando é maior que zero, ou zero no provedor `opencode`; nos outros casos o custo sai dos tokens.
  Ver [Custos do OpenCode](#custos-do-opencode-24122026).
  **O MCP `hangar` e o Computer Use chegam ao OpenCode pelo `mcp-register` e pelo registro do hcu**, que
  gravam `mcp.servers` no `opencode.json(c)` global (`hangar-mcp-stdio` para o `hangar`, binário do hcu para
  o Computer Use). O OpenCode usa um serviço só para todas as sessões: a identidade de cada chamada vem do
  `_meta["ai.opencode/sessionID"]` do `tools/call`, casado com o sidecar do Hangar (ou com o espelho do
  subagente). **O raciocínio do OpenCode entra na saída das estatísticas**, como no `output_tokens` do Claude;
  o espelho guarda `output_tokens` sem ele e `thinking_tokens` à parte, e só o OpenCode precisa da soma.
  Ver [MCP e estatísticas do OpenCode](#mcp-e-estatísticas-do-opencode-27122026).

- **Troca entre agentes usa contexto portável nos cinco harnesses; trocar só a conta no mesmo agente mantém a conversa nativa.**
  As origens dos cinco harnesses (`Claude`, `Antigravity`, `Codex`, `Kimi` e `OpenCode`) são normalizadas pelo
  `hangar-conversation-transfer`, com o mesmo leitor do chat; a seleção segue o T3 Code: itens inteiros,
  pedido original e mensagens recentes primeiro, ordem e papéis preservados, com referência à fonte
  completa. A seleção comum estima quatro bytes por token para os 16.000 tokens de referência e
  limita o JSON a 64.000 bytes, incluindo o cabeçalho. Um orçamento explícito menor em bytes
  continua valendo ([medição](#seleção-do-histórico-entre-agentes-12122026)).
  O dossiê (`portable_dossier`) mantém somente texto atribuído de usuário e assistente:
  pensamentos, anexos e chamadas/resultados executáveis de ferramenta ficam fora do contexto enviado.
  Imagem que ficou de fora não recusa a troca: o registro grava `images_omitted` e o divisor da conversa
  avisa no nativo e no Expo (`handoff_images_omitted`), em toda troca, inclusive a pedida pelo seletor
  de modelos. O Codex recebe `thread/inject_items` (com fallback de capacidade `128_000` em
  `hangar-codex-transfer` quando a janela do modelo não vem informada). A estimativa em tokens inclui
  o dossiê e as instruções, sem consultar os catálogos de skills e ferramentas do destino
  ([medição da transferência](#orçamento-da-transferência-para-o-codex-12122026)). O Claude retoma uma conversa
  preparada com texto atribuído; na volta de uma ida registrada que saiu do Claude na mesma sessão
  (mesma chave), ele retoma a conversa original (`origin_meta.session_id`, com o arquivo copiado para a
  conta de destino quando ela muda) e só os turnos do outro agente depois do corte entram, encadeados no fim
  dela, pela mesma seleção por orçamento do dossiê (o cabeçalho anexado diz quantos itens ficaram de fora e aponta
  a fonte completa) ([volta à conversa original](#volta-ao-claude-retoma-a-conversa-original-15122026)); Antigravity, Kimi e OpenCode recebem a entrega inline no primeiro turno envolvida
  por `<hangar-handoff-context>` (desduplicada em trocas encadeadas e retirada do histórico publicado
  para o chat e para o `auto_continue`). Nenhuma inferência começa na troca. O histórico publicado
  combina a fonte integral com os turnos novos, sem a cópia injetada. O agendamento `when_idle` vale
  em todos os pares de origem e destino; origem ocupada aguarda o fim do turno e segura a fila. Uma
  falha tenta restaurar a origem pelo registro durável; se não conseguir, informa a falha para
  recuperação manual. Ver [contexto portável](#contexto-portável-na-troca-de-agente-29112026) e
  [troca automática e transferência universal](#troca-automática-e-transferência-universal-entre-os-quatro-harnesses-02122026).

- **Troca de agente pelo seletor de modelos espera o turno e segura a fila.** `POST /conta` com
  `when_idle` registra a troca (`RuntimeRegistry::hold_handoff`) e responde 202 na hora; a fila
  para pelo mesmo freio da troca de conta no limite (`queue_held`), e a transferência roda pelo
  caminho de sempre quando a origem aceita (`transfer_ready`). Linha que ainda espera entrega vai
  ao Codex; só a entregue sem confirmação segura (`blocks_transfer`). Enquanto espera, nada chega
  ao Claude: mensagem nova ou "Na conversa" fica na fila, orientar e "Enviar agora" recusam, e
  reabrir, `/resume`, outra conta e a troca automática por limite também (`session_transfer_busy`,
  `limit_switch_handoff`). Antes de o Codex nascer a fila é recarimbada com a folga de
  `pre_transcript`, senão o corte `min_ts` dele a descartaria; o Codex adotado só a entrega depois
  de a transferência concluir, para uma falha no fim não restaurar o Claude com um turno já rodado
  no Codex. `DELETE /conta` cancela só
  enquanto espera; falha mostra o código na linha da lista por 30 s e devolve a fila ao Claude. O
  `/history` do Codex transferido leva o divisor `kind: handoff` antes do primeiro turno novo. Ver
  [troca de agente com a sessão trabalhando](#troca-de-agente-com-a-sessão-trabalhando-20112026).

- **A janela que o Claude informou fica em `~/.hangar/context-windows.json`, sem prazo, por conta e modelo.**
  O CLI só diz a janela no `result` do fim do turno; até lá a sessão nova usa a aprendida. Vence o
  informe da conversa mexida por último (sessão parada de antes da troca de plano não desfaz a
  nova), a gravação relê e junta sob a trava `context-windows.json.lock` (servidor velho e novo na
  atualização), e o limite posto no ambiente (`CLAUDE_CODE_MAX_CONTEXT_TOKENS`) não ensina. Ver
  [janela aprendida por modelo](#sessão-sem-terminal-no-primeiro-turno-janela-aprendida-por-modelo-14102026).
- **Fechar o Claude com terminal termina com o processo morto.** Quem passa do prazo depois do
  `kill-session` aceito sai à força, conferido pela identidade, como na reabertura, e o fechamento
  segue normal. Tratar a demora como falha desviava para o fechamento pelo nome, que já não acha o
  transcript: em 05/11/2026, uma conversa de 242 MB foi ao Arquivo sem o nome.
- **Sessão sem terminal com a worktree apagada sobe na pasta de onde ela saiu.** A abertura grava
  essa pasta em `worktree.origin` do spec e em `worktree_origin` do sidecar, e a subida e a religação
  (`runtime/launch_cwd.rs`) a usam quando a pasta da sessão sumiu; o ator recebe a mesma pasta,
  porque o Codex e o Antigravity a mandam nos pedidos ao agente. Para a sessão aberta antes do campo, a
  subida do servidor grava no spec a origem lida do git da worktree que ainda existe
  (`record::fill_worktree_origins`). Com a worktree já apagada, a ordem é a origem do spec, o registro de
  remoções do Hangar e o repositório que ainda lista a worktree (`main_of_missing`). Por último, só para a
  pasta no formato `<pasta de worktrees>/<repo>/<nome>`, vale o único repositório de mesmo nome que as outras
  sessões usam e que resolve a `base` gravada da worktree. Dois de mesmo nome, ou nenhum, dão
  `launch_cwd_missing`, definitiva. A worktree criada à mão tem a origem em `cwd_origin` do registro, gravada só
  quando o repositório principal a lista. A sessão de convidado só sobe numa origem dentro da pasta dele. Ver
  [worktree apagada](#sessão-sem-terminal-com-a-worktree-apagada-04122026).
- **O acordar não abre o Claude numa conta sem login, e a subida que não confirma guarda o que a tela dizia.**
  O acordar (`ParkWake`) confere o login no disco (`LoginFacts::needs_login`): acabado, nada abre e a sessão
  vai ao vigia de login (`wake_login_needed`). Na subida com terminal o pane fica com `remain-on-exit` até a
  confirmação; o Claude que sai antes desiste na hora (`relaunch_exited`). As últimas linhas da tela, passadas
  pelo `scrub`, vão ao log; ao `screen` do `sessao.acordada` só a mensagem conhecida da CLI (login ou política),
  nunca texto de conversa. Tela de login recusado é `relaunch_login_refused`, também levada ao vigia; a de
  política ilegível só com o login acabado no disco, porque sem isso pode ser a rede. Os dois códigos gastam a
  conta como login recusado. Ver
  [acordar com o login vencido](#acordar-com-o-login-vencido-07122026).
- **Claude com terminal segue o transcript que mudou de pasta.** `EnterWorktree` e `ExitWorktree`
  movem o `.jsonl` sem trocar a conversa. Com o arquivo do alvo ausente, a reconciliação do ator
  acha o novo pela pasta de `sessions/<pid>.json` e avisa o ator vivo; só sem esse registro a busca
  varre `projects/`, porque transcript ainda não nascido passa por ali a cada tique. O marcador
  `.hangar-active` não serve: a chave dele é o id da abertura, que o `/clear` não atualiza. Com o
  registro já em outra conversa, o `/clear` vai primeiro. O transcript não identifica a vida
  (`same_terminal_life`): quem descreve a sessão por fora pode ter o caminho antigo. Fechar o ator
  apagaria subagentes e perguntas do plugin. Sem isso, em
  06/11/2026 a lista, o chat e o recibo de entrega ficaram lendo um arquivo que não existia:
  `/history` vazio, sem aviso na tela, com o terminal normal.
- **Evento da CLI do Claude sem terminal escolhe um canal que já existe; nenhum cai calado.**
  O `hangar-claude-engine` interpreta os eventos e os comandos da sessão. O ator do servidor
  executa os efeitos, mantém a conexão com o cano e registra as quedas. Rótulo
  passageiro para o que some sozinho (nova tentativa da API, hook rodando há mais de 3 s); nota na
  conversa para falha ou mudança que a pessoa precisa saber; faixa só para o erro do turno; diário para
  o resto. Nota de configuração (MCP ou plugin que não subiu, aviso `high`/`immediate` da CLI) sai uma
  vez por vida do processo, e a adoção pelo Rust reiniciado não a repete. Nota de ocorrência (recusa
  do modelo, motivo anormal do fim do turno) sai quando acontece. Falha de hook é uma nota por hook
  (por processo e conversa sem terminal, por arquivo de transcript com terminal): a repetição regrava
  a mesma nota com o total, nunca outra. Turno parado por hook de fim de turno não é nota: vai no
  `turn_note` do estado por 8 s. Todo aviso leva o mapa `notice_meta` no evento, que é o que os
  clientes desenham como linha de aviso; o `kind` e o `text` ficam como eram, para o cliente antigo. A
  chave de ignorar (`notice_meta.key`) só vai no aviso que não é bloqueio real nem defeito do Hangar;
  o botão do aviso também é do servidor (`notice_meta.action`: reinstalar plugin ou consertar hook), e o
  resultado do conserto volta como nota na fila, nunca pelo `/input` (ver
  [ações dos avisos](#ações-dos-avisos-reinstalar-plugin-e-consertar-hook-16112026));
  as chaves ignoradas moram em `~/.hangar/notice-ignores.json` (`/api/notice-ignores`, evento
  `notice_ignores` da lista do dono). A resposta que a CLI grava no lugar da do modelo quando a API
  falha (`isApiErrorMessage`) leva `notice_meta.level = "error"` e os clientes a desenham como caixa
  âmbar de turno parado; sem terminal, essa resposta substitui a nota "Turno parado: erro da API".
  O `system/*` sem ramo vai ao diário como
  `system/{subtype}`. Com terminal, os avisos saem só do transcript ou do plugin, **nunca lendo a
  tela**, e o leitor só monta nota em linha `"entrypoint":"cli"` (a `sdk-cli` já tem a nota do ator);
  só o chat ao vivo e o `/history` do chat ligam as notas (`LineParser::with_notices`,
  `merged_history_with_notices`). Ver
  [avisos do Claude sem terminal](#avisos-do-claude-sem-terminal-02112026) e
  [com terminal](#avisos-do-claude-com-terminal-pelo-transcript-02112026).

- **Subagentes Codex são conversas filhas, acompanhadas no mesmo painel dos subagentes Claude.**
  UUID, caminho do agente e nome da sessão são identificadores distintos. A descoberta fica na
  conta e na conversa do pai; histórico copiado antes do nascimento do filho não é atividade dele.
  Retorno de criação não encerra agente, e evento do filho não troca o estado nem a prévia do pai.
  O ator publica o estado em `state.codex_subagents`; a descoberta dos metadados é inicial ou
  motivada por UUID/caminho novo ou evento de atividade da filha, sem consulta periódica saudável do Codex. Histórico sem estado
  confirmado não cria agente ativo; indisponibilidade não é conclusão. A leitura do detalhe aberto
  continua enquanto ele executa e recebe uma última atualização ao terminar.
  Mensagem direta depende da capacidade efetiva do app-server; recusa nunca vira entrega nem
  prompt ao modelo pai. Ver [subagentes Codex no painel](#subagentes-codex-no-painel-de-atividade-28102026).

- **Claude e Codex enviam a fila comum em lote, com e sem terminal.** A reserva atômica reúne
  as mensagens que já esperam, na ordem, com `\n`; entradas posteriores ficam para o próximo
  turno. Recados, comandos, respostas reservadas e Orientar individual conservam seus caminhos.
  O lote mantém os IDs originais e só confirma com prova do pedido completo. Falha anterior à
  escrita conserva a mesma reserva; escrita possível impede reenvio automático. Texto e imagens
  que ultrapassam o transporte são recusados antes da reserva, mantendo a fila editável.
  Ver [agrupamento da fila](#agrupamento-durável-da-fila-15102026).

- **O recibo de `prompt.submit` confere o resultado, não só a ausência de exceção.** O Claude
  também recusa a entrada resolvendo a promessa com `drop`. Nesse caso o plugin responde
  `submitted` com `ok: false` e `dropped: true`, e o escritor Rust pode seguir pelo composer e Enter. Resposta
  incerta continua sem reenvio automático. Ver [recusa explícita da entrada pelo plugin](#recusa-explícita-da-entrada-pelo-plugin).

- **Plugin recarregado no mesmo Claude: a instância carregada depois fica com o `/pull`.** A atualização do
  Hangar troca o `current` e o Claude Code recarrega o plugin sem matar o módulo velho, que segue no laço dele.
  Instância diferente com a dona viva só vence se o carimbo de carga (`<ms base 36>-…`) for mais novo; a espera
  da velha recebe `text: null` e o `/pull` seguinte dela leva 409 `plugin_instance_conflict`. Carimbo ilegível
  continua recusado. Ver [plugin recarregado](#plugin-recarregado-fica-com-o-pull-01122026).

- **Exceção à "entrada doente é 503": a permissão do Codex sem terminal caído.** Com o processo que
  caiu e não voltou, `GET /codex-permissions` lê o modo do motor (o mesmo do arquivo da sessão) e o
  `POST` grava o modo novo no arquivo da sessão, que vale na próxima subida; a resposta espera a
  gravação. Modo desconhecido continua recusado (400), nunca Full Access. As outras rotas da entrada
  doente seguem 503 `runtime_unhealthy`. Motivo: era o comportamento do Python, e sem ele a pílula de
  permissão não abria depois de três subidas falhas (decisão do usuário, 13/10/2026).

- **Ator ocupado não é entrada doente.** `writable()` sonda o ator em 1 s e só marca `busy` quando ele
  não responde; quem não escreve não espera. A escrita (`route_write`) que acha `busy` espera a
  resposta real até `WRITE_BUSY_LIMIT` (60 s) por `settle_busy`, e só então decide: doente ou sem
  resposta no teto viram 503 `runtime_unhealthy` com reabertura. Ver
  [ator ocupado não é doente](#ator-ocupado-não-é-doente-09112026).

- **O organizador do ditado executa uma chamada mínima, separada da sessão principal.** Claude
  usa `--safe-mode` e conserva a autenticação de destino: assinatura OAuth, keychain, API key ou `apiKeyHelper`. Codex
  mantém a autenticação da conta de destino e usa execução efêmera com configurações mínimas.
  O Hangar fornece prompt de estilo e transcrição, com referências de grafia apenas quando
  habilitadas. Claude acrescenta contexto interno do SDK (ambiente e identificação da conta).
  Ferramentas, plugins, skills, hooks, MCP, histórico e instruções globais/do projeto ficam fora.
  Prova: [organização mínima do ditado](#organização-mínima-do-ditado).

- **Retomada Codex lê só a página recente; Orientar, Parar e o corte leem só a última rodada.**
  `thread/resume` vai com `excludeTurns` e `initialTurnsPage` (20 rodadas, itens completos, mais
  recente primeiro), e o motor hidrata a página em ordem. Aprovação pendente vem do retrato do cano
  (`pendentes`); pergunta assíncrona mais antiga que a página fica no estado que o Hangar grava na
  vista (`async_*`). Sem `async_seeded` na vista (vida anterior a esta regra, conversa nova da TUI)
  lê o histórico inteiro uma vez. Sem terminal, a retomada que passa do teto do cano ou não responde em 30 s sai
  de novo uma vez, só com `excludeTurns` ([medição](#retomada-do-codex-acima-do-teto-do-cano-30122026)). Turno sem id e turno cortado saem de
  `thread/turns/list {limit:1, itemsView:"notLoaded"}`, nunca de `thread/read` com turnos. Ver
  [retomada paginada](#retomada-codex-paginada-20112026).
- **WebSocket local do Codex sem teto de 8 MB.**
  A fila reserva a entrada antes do envio; perda de resposta ou cancelamento conserva a
  tentativa como incerta. Só recusa explícita ou ausência de escrita permite reenviar
  automaticamente. Estar idle não prova ausência de entrega; o transcript confirma a entrada.
  Medição: [retomada longa e envio sem confirmação](#codex-retomada-longa-e-envio-sem-confirmação).

- **Pi, omp, Kimi e Antigravity desistem sozinhos da entrega incerta que segura a escrita.** Passados
  30 s do despacho gravado, com a sessão `idle` e a caixa lida vazia por uma observação que deu certo,
  a entrada vira `desistiu`, sem reenvio, e a fila volta a andar, como no Claude com terminal. A
  aceita sem prova tem o mesmo prazo e só desiste sem a trava: o Kimi fora de `working`; o
  Antigravity `idle` e com a caixa vazia. Texto ainda na caixa fica com o Descartar.

- **Observação terminal mantém tela-sombra VT100 em memória por streaming `%output`, sem `capture-pane` em regime permanente.** O observador `-C` (`TerminalPool`, `hangar-terminal-shadow` — crate folha puro sem dependência de `hangar-core`, seguindo `hangar-psmux` e `hangar-cano` por encapsular apenas o modelo VT100) liga com `ignore-size,pause-after=5`, semeia a tela-sombra (`alacritty_terminal` sem resposta a queries ANSI, histórico fixo de 200 linhas, modos `DECOM`/`DECSTBM`/`IRM`/`DECAWM`, quebra pendente do cursor e teto de caracteres combinantes por célula/viewport) no primeiro quadro ou após redimensionamento/pausa/troca de layout/troca de janela e aplica os deltas de `%output`/`%extended-output` em RAM. `TerminalPool::capture` mantém a barreira FIFO de identidade/geometria (`info`, sem `capture-pane`); `capture_shadow` e `peek_shadow` (prévia ao vivo, laços de prova de entrada e `TerminalDriver`) leem direto da RAM com zero comandos tmux; um canal `watch<u64>` acorda `Monitor` (coalescido), `other_terminal` e `TerminalDriver` na chegada de saída. Windows/psmux segue no fallback por processo. Em Claude com terminal e o Rust de pé, o estado temporal é do `Monitor` do crate `hangar-terminal-monitor`; Pi, omp, Kimi e Antigravity usam o ator em `runtime/other_terminal/` com `hangar-other-terminal-policy` e `hangar-terminal-drive`. Histórico anterior: [custo da observação terminal](#custo-da-observação-terminal).

- **Deltas Claude/Codex acumulam antes de publicar.** Prévia, pensamento e input em voo têm
  buffer por sessão/geração: primeiro imediato, intermediários em 150 ms e último por timer/flush.
  Limpeza autoritativa cancela timers, aguarda publicação em voo e reconfere a sessão antes de
  limpar a fonte. Estado, permissões e fila continuam imediatos. Snapshot completo custa seu
  tamanho; não reconstruir ou parsear por delta. Medição:
  [coalescimento dos deltas](#deltas-claudecodex-acumular-antes-de-publicar).

- **Provedor omitido usa a última abertura humana do servidor.** A memória só muda após a
  criação confirmada; convidado e criação automatizada não a escrevem. Sem preferência válida,
  conta conectada vence CLI apenas instalado. A seleção inicial respeita a escolha feita à
  mão enquanto carrega; conta Codex padrão deslogada cede a uma adicional conectada. Tarefa agendada não segue a última
  abertura: [agente decidido na criação](plataforma.md#tarefas-agendadas-o-agente-é-decidido-na-criação-25122026).
  Ver [provedor padrão da abertura](#provedor-padrão-da-abertura).

- **O plugin do Hangar entra só por `--plugin-dir`, nunca pela pasta de skills.** Na cadeia
  de hooks, o primeiro plugin carregado fica por fora: `--plugin-dir` vem antes do marketplace,
  e a pasta de skills vem depois. A faixa dos mods (`plugins/hangar/hooks/ui.ts`) só recebe por
  `next(e)` o que os plugins de dentro desenham, e um mod que responde a faixa sem chamar
  `next` esconde tudo dos que estão por dentro dele. Os outros mods do repositório
  (`plugins/<nome>/` com `.claude-plugin/plugin.json`) entram pelo mesmo caminho, um
  `--plugin-dir` cada, sempre DEPOIS de `plugins/hangar`, sem pergunta do CLI e sem marketplace.
  O wrapper do `claude` no shell passa a mesma lista, lida de `~/.hangar/plugin-dir` (uma pasta
  por linha, a do Hangar primeiro; o arquivo antigo de uma linha continua valendo), que o
  backend grava só quando o CLI aceita a flag; `claude` cru (`command claude`) fica sem o plugin. O
  link antigo em `~/.claude/skills/hangar` sai no instalador: o mesmo nome nos dois lugares carrega
  um só, mas deixa erro em todo `/plugin` (medido em B, abaixo). Ver
  [faixa dos mods](#faixa-dos-mods-ordem-na-cadeia-medida-03102026).
  Criação e retomada com terminal usam `adapters/claude.py:terminal_command`; com e sem terminal,
  os plugins entram por `with_session_plugins`. Retomar pelo Arquivo nunca monta um `claude --resume`
  separado. Ver [retomada sem o plugin](#retomada-sem-o-plugin-do-hangar).

- **Faixa e painéis dos mods saem no SSE por fonte própria, nunca na carona do `state`.** O
  `state` só sai quando a chave muda; o mod que relê com a sessão parada ficava velho no app. O
  plugin reenvia a faixa quando a ponte aparece e quando o `/pull` responde `faixa: false` (backend
  reiniciado começa sem ela): sem isso, faixa que não muda não voltava ao app. Ver [painel e clique](#mods-painel-clique-e-o-que-acontece-no-aparelho-04102026).

- **Aviso de mod (`$.ui.toast`) vai ao app por evento próprio (`plugin_toast`), com o prazo do
  mod.** O terminal o desenha por alguns segundos e ele não entra no transcript nem muda o estado.
  O backend guarda cada aviso até vencer e cada conexão do SSE recebe os ainda vivos com o tempo
  que resta; o app descarta pelo id o que já mostrou, porque a reconexão os repõe. Texto e nome
  longos são cortados, nunca recusados. Convidado (link compartilhado ou login próprio) não
  recebe aviso de mod. Cada app mostra no máximo 4 por vez e corta o texto longo na tela. Ver [aviso de mod](#aviso-de-mod-medido-04102026).

- **Botão de mod clicado no app é clique de mouse SGR no pane, achado pelo rótulo e confirmado
  pelo `ui.press`.** Nenhuma API do engine dispara o botão de outro plugin. Sem mouse ligado, com
  o pane em copy-mode, rótulo ausente ou repetido na região do site, o backend recusa em vez de
  clicar às cegas. O mouse é lido por `#{mouse_sgr_flag}` no tmux e por `#{alternate_on}` no
  psmux, que não tem as flags de mouse. A âncora da faixa (primeiro texto) conta o `label` de
  botão: sem isso, faixa que começa por botão deixava a linha dele fora da região.

- **Foco dos mods volta ao prompt pelo plugin; o `ctrl+x tab` é só a reserva.** O Rust publica um
  pedido `focus` pelo `/pull` e o plugin faz dois `prompt.fill` (rascunho com um espaço, depois o
  rascunho), que tiram o teclado da faixa ou do painel sem trocar a aba na frente; o aviso volta pelo
  `/filled`. Vale na guarda da fila (`focus_guard`) e na limpeza do clique (`back_to_prompt`). Quem
  decide se o foco está num mod continua sendo a tela: o plugin não fica sabendo quando o foco sai da
  faixa. Ver [devolver o foco pelo plugin](#mods-devolver-o-foco-pelo-plugin-medido-09102026).

- **Sessão Claude com terminal nasce com `CLAUDE_CODE_NO_FLICKER=1`.** O Claude Code só liga o
  mouse em tela cheia, e no Windows por SSH desliga a tela cheia sozinho ("fullscreen disabled:
  Windows over SSH"); a variável força a tela cheia mesmo sem `"tui": "fullscreen"` nas
  configurações. Sem ela, o clique dos botões de mod pelo app não tem onde chegar.

- **A ponte do plugin mantém seu loopback na porta pública quando o Rust está ativo.** Bind
  específico, inclusive na interface Tailscale, ganha uma entrada local só para `/api/plugin`;
  wildcard e loopback já atendidos não ganham outro socket. A cobertura IPv6 é conferida no
  socket, sem presumir dual stack. Nome MagicDNS, HTTPS e publicação do Tailscale não mudam.
  Sem Rust, o bind específico mantém o limite da reserva Python. Ver
  [ponte local com bind específico](#ponte-local-com-bind-específico-issue-80).

- **Clique do app que copia ou abre URL acontece no aparelho de quem clicou.** O plugin responde
  no lugar do `ui.copy` e do `process.run` de abridor de URL só quando a chamada vem do mod dono
  do botão, até 1,5 s depois de um press que o backend confirmou como vindo do app. Cópia e
  abertura levam o id da tentativa; chegando depois da resposta ao app, o backend recusa e o
  plugin deixa acontecer no terminal, para não sumir nem cair no clique seguinte.

- **A prévia corta cada linha na largura da conversa quando há painel ancorado.** A largura é o
  `bodyColumns` da faixa + 5; sem o corte, a borda `│` do painel vira texto da prévia.

- **Na prévia do pane, bloco cujo parágrafo termina colado no `⎿` é chamada de ferramenta, não
  prosa.** Vale com o `●` aceso ou apagado, no Python (`preview.py`) e no Rust
  (`terminal_state.rs`). Medição em [prévia da chamada em voo](#prévia-da-chamada-em-voo-o--pisca).

- **tok/s "agora" é medido no stream da resposta, nunca no transcript.** Do `message_start`
  ao fim da resposta, com o `output_tokens` real: sem terminal pelo `stream_event`; com
  terminal pelo `turn.step` do plugin (`rate.ts` → `POST /api/plugin/rate`). Nunca a partir
  do primeiro texto: o pensamento resumido chega segundos depois de gerado. Só o loop
  principal entra. Medida de outro transcript ou mais velha que a última resposta do
  transcript não vale; aí a reserva sai do jsonl e leva "~", porque inclui a espera pelo
  primeiro token. Ver [velocidade de geração](#velocidade-de-geração-tok-s).
  No Codex, "agora" e "últimas 10" usam essa reserva, com os deltas do uso oficial e os
  intervalos atribuídos ao modelo, sem o tempo de ferramentas. "1ª resposta" usa a média
  dos turnos observados até o primeiro delta de texto; sem essa medida, mantém a reserva.

- **Modo de abertura omitido herda a preferência do servidor.** `headless_default` nasce
  ligado para Claude/Codex; a escolha humana do dono na criação passa a ser o padrão.
  `headless=false`/`--terminal` e `headless=true`/`--headless` explícitos prevalecem.
  Chamadas automatizadas não gravam preferência. Convidado pode escolher para sua sessão,
  mas não acessa a configuração global. Providers sem suporte e isolamento `read_only`
  usam terminal quando o modo é omitido; `read_only` com sem terminal explícito continua
  recusado. O wrapper interativo do Codex sempre solicita terminal.

- **Lista e chat do Codex usam o mesmo estado nativo quando a conexão está saudável e assinada.**
  O hook é alternativa para estado indisponível; um `working` antigo não vence a interrupção
  confirmada pelo app-server. O retrato só vale para a mesma thread do rollout.

- **Codex: `/compact` chama `thread/compact/start`, fora da fila de prompts.** A troca entre
  terminal e sem terminal preserva a thread e suas escolhas; só confirma quando o destino
  carregou a conversa. Assinar eventos com `thread/resume` não sobrescreve sandbox nem aprovação.
  A reaprovação antecipada dos hooks pode receber resposta tardia depois do prazo e a sessão
  pode ficar ociosa. Ao retomar a sessão após reinício do servidor, descarte as respostas de
  reaprovação interna da execução anterior, que perderam a continuação. A compactação e os
  pedidos de turno sem confirmação continuam bloqueando outra operação que exige a sessão ociosa; sem
  terminal, o pedido de turno restaurado de outra vida do ator não volta como trava (o `thread/resume` diz se
  há turno rodando).

- **Comandos do compositor do Codex atuam na conversa vinculada.** O catálogo da sessão inclui
  `/goal`, `/plan` e `/pwd` (também `/cwd`), com ou sem terminal. A meta pertence ao Codex:
  consulta, edição e estado usam `thread/goal/*`, e o compositor mostra o resultado confirmado.
  Alterar uma meta que já existe exige `/goal edit <meta>`; essa edição conserva o estado e o
  orçamento. A criação precedida por consulta só continua se a conversa ainda for a mesma e o
  pedido estiver dentro do prazo. `/plan` sozinho ativa o modo Plano existente para a próxima
  mensagem. `/pwd` lê a pasta atual de `thread/read`. Os comandos ficam fora da fila de prompts.
  O recibo `consumed: true` retira o eco de envio. A ausência dele conserva o modo de entrega e a
  conciliação normal, inclusive quando o cliente fala com um servidor anterior. Skill com nome de
  controle (`clear`, `compact`, `goal`, `plan`, `pwd`, `cwd`) entra no catálogo com o sufixo das
  homônimas (`/plan:<hash>`), e o nome puro fica com o controle.
  Protocolo conferido no Codex 0.170.0 e exercitado no 0.171.0.

- **Codex: `/clear` abre outra conversa, nunca vira prompt.** Sem terminal, o ator chama
  `thread/start` e restaura esforço e modo antes de liberar o envio; com terminal, dirige o
  `/clear` da TUI e confirma a troca da thread. Turno, pergunta ou mensagem esperando na fila
  impedem a limpeza. Conta, pasta e chave da sessão continuam as mesmas. Ver
  [limpeza da conversa Codex](#codex-clear-abre-outra-conversa).

- **`omp` é um FORK do Pi** — mesmo JSONL, mesmas extensões, e as diferenças pequenas já custaram
  bugs calados (binário próprio, raiz `~/.omp/agent`, sem `--session-id`, outros nomes de evento,
  subagente no mesmo processo). A raiz do agente omp é resolvida no `hangar-core`, pelo mesmo
  ambiente efetivo usado na lista, no lançamento e nas credenciais.
- **A lista de modelos NUNCA é constante.** Conta Anthropic consulta `list_models` pelo catálogo
  compartilhado do Rust, com cache de 10 minutos invalidado pela troca do executável do Claude.
  Atualizar catálogo força a consulta, sem dirigir o terminal; motor usa `/v1/models`. `/model <id>`
  grava default global — reponha o valor anterior.
- **Antes de digitar no composer do Claude, ESVAZIE ele, e o rascunho do dono volta:** digitar por
  cima gruda as mensagens num Enter só e o reconcile reentrega. O escritor Rust guarda o rascunho
  com o Ctrl+S do próprio Claude (`› stashed`), que o devolve sozinho no envio; sem envio, devolve
  com outro Ctrl+S só sobre composer vazio, e com envio incerto não aperta nada. Guardado já
  ocupado adia: um segundo Ctrl+S jogaria fora o que está lá. Nunca redigitar o rascunho lido da
  tela. O Python de reserva ainda apaga com `C-u`. Ver
  [rascunho do dono](#rascunho-do-dono-no-guardado-do-claude-05102026).
- **Antes de digitar no composer do Pi, PERGUNTE a ele** (`getEditorText`): a tela não distingue
  aviso de extensão de rascunho da pessoa, e comparar duas capturas não resolve.
- **Statusline e prévia vêm de sidecar do agente, não do pane.** O pane corta na largura da
  janela. `""` é resposta ("nada em voo"), `None` é ausência. Sessão Pi já aberta só publica
  depois de `/reload`. No Claude, arquivo da prévia que existe e envelheceu vale `""`, nunca a
  volta ao pane; no pane, a prévia corta o painel de diff lateral do Claude Code pela régua dele.
  [Motivo](#prévia-ao-vivo-sidecar-do-agente-primeiro-pane-depois).
- **Estado da sessão Claude vem do registro nativo (`<config>/sessions/<pid>.json`) quando ele
  existe e o pid vive**; marcador de hook e pane são o fallback. `idle`/`busy`/`waiting` são o
  estado da TUI escrito por ela mesma; `waiting` inclui diálogo aberto (`/model`), que o pane
  rebaixa. Nunca escrever nesse arquivo.
- **Permissão segurada para o app não aparece no pane nem no registro nativo: lista e `Monitor`
  leem a pergunta segurada.** Com o app aberto, o hook `perm.ts` segura a permissão: a TUI fica em
  "running PreToolUse hooks" sem cartão e o registro segue `busy`. `Monitor` e lista a leem do
  `plugin::Store` do Rust (`state::facts::plugin_reading`); o `held` dos fatos Python da lista
  vem sempre vazio. Ver
  [cartão de permissão segurado](#cartão-de-permissão-segurado-pelo-hook).
- **Aprovação do plano com terminal: o plugin avisa, o diálogo do terminal responde.** No
  `tool.check` do `ExitPlanMode`, `plan.ts` manda `plan:<tool_use_id>`, o plano e o caminho a
  `POST /api/plugin/plan`, que guarda e responde na hora (devolver `allow` não pula o diálogo da
  TUI, medido no 2.1.296). O cartão (`claude_plan_pending` + `interaction_id` do alvo
  `plugin:plan:<id>`) só sai enquanto o pane mostra "Would you like to proceed?"; o menu comum
  nunca ganha ID nesse diálogo, e sem o aviso o estado leva `plan_notice_missing`. O
  `tool_result` no transcript encerra o aviso. `/select` aperta as teclas do diálogo (1 = auto,
  2 = manual); a opção 3 com `text` digita o retorno na própria linha da opção e o Enter recusa o
  plano levando o texto a Claude.
- **O `wire.jsonl` do Kimi não é bem-comportado**: nem toda escrita é turno (`config.update` com
  a sessão parada), e o main fica mudo quando delega. Quem decide é a fronteira de turno, não o
  mtime. `tool.result` não tem `uuid` — id é `res:<toolCallId>`.
- **Integração nativa do Codex: o Codex converte e o servidor decide quando, ao fundo.** A manutenção
  (`codex_setup/maintenance.rs`) roda com o servidor pronto, de hora em hora e depois de uma abertura
  (nunca a menos de 10 min da anterior): catálogos, integração da padrão e herança das adicionais,
  nessa ordem. Só em conta já preparada; com turno em andamento espera até 6 h, e a padrão espera também os turnos das contas por
  atalho, que não têm catálogo próprio a conferir. Integração e herança
  obedecem a `sync_enabled()`; os catálogos, não. O botão Reconciliar força. Fonte inválida nunca
  significa remoção: com algo ilegível na origem, a herança só remove o que sumiu dela de fato, fora do caminho ilegível, e
  o `hooks.json` ou o TOML de agente que ficou na versão anterior segura o que ele chama.
  Catálogo cuja cópia passa dos 30 s fixos do Codex espera 24 h, e os outros seguem de hora em hora. Cada rodada grava
  `codex_maintenance_round` com a duração, e cada falha de hook, `codex_hook_failed` sem o texto. Ver
  [sobras da cópia](#sobras-da-cópia-entre-contas-codex-28122026). Enquanto ela roda, a conta mostra o resultado anterior, e login, saída e
  exclusão esperam até 20 s pela guarda em vez de recusar. Catálogo e escolha de hooks moram no
  `hangar-codex-account-sync` (`marketplaces`, `personal_hooks`). Ver [integração sem espera](#integração-do-codex-sem-espera-02122026).
- **Hook pessoal do Claude só vai ao Codex quando a pessoa o liga, um a um**
  (`~/.hangar/codex-personal-hooks.json`, `GET/POST /api/harness/codex/hooks`, só do dono). Ligar ou
  desligar pede uma rodada mesmo com a sincronização automática desligada, e a manutenção seguinte
  leva a escolha às contas adicionais. A escolha é desta máquina e não entra na configuração compartilhada. Hook de plugin e os do Hangar para o
  Codex (`nav-hook`, `guard-tmux`) não dependem dela; `pair-context` sai do Codex. `reason` (`event`, `tool`, `type` ou nulo) segue a
  tabela do Codex: `Edit` e `Write` casam com `apply_patch`; `Read` não existe lá.
- **Triagem do Claude não atravessa a importação para o Codex.** `skill-suggester.py`,
  `jev-command-gate.py` e `jev-answer-check.py` são excluídos pelo nome exato do arquivo,
  inclusive em caminhos Windows. O manifesto anterior retira só entradas já importadas;
  hooks nativos e nomes desconhecidos permanecem. A política entra na assinatura da fonte
  para invalidar o cache da próxima reconciliação.
- **Codex sem terminal: o app-server é do CANO, em stdio, e o cano é do Rust.** Com o
  `hangar-server` de pé, o Rust sobe, religa e mata o `hangar-cano` da sessão e conduz a thread;
  argv/env saem de `runtime/codex_launch.rs` e o arquivo da sessão é gravado por
  `runtime/codex_sidecar.rs`, sem pedir ao Python (`launch_env`/`patch_meta`/`clear_cano` da
  política Python recusam Codex). O `env` (tokens, `CODEX_HOME`, Jev) é montado a cada subida e
  nunca vai a disco nem a log. O cano que morre é religado por
  evento (teto de 3 subidas seguidas, espera 5/10/20 s), sem varrer; o teto vale só para processo
  morto: socket que cai com o cano vivo segue a religação ao mesmo cano, sem teto (regra abaixo). Reiniciar com turno rodando
  é permitido (destrava turno preso); trocar o sandbox com turno rodando recusa com
  `erro_permissao_ocupada` (409). `initialize` repetido responde "Already initialized" e é
  sucesso; thread sem turno não tem rollout e o `resume` a recusa — processo novo abre outra,
  cano vivo segue pronto na mesma (ela já está carregada nele). Subida recusada ou sem resposta vira
  `codex_conversa_nao_abriu` com o motivo, nunca sessão ociosa calada. A resposta JSON-RPC acima do teto o cano troca
  por um erro com o mesmo `id` (`data.reason: oversized_line`); as outras linhas acima dele só vão ao log. Só `on-request` e
  `never` existem (`untrusted` morreu); o sandbox vai no `-c` da subida e trocar de modo reabre o
  servidor ocioso. Todo pedido do servidor tem resposta. Têm tela ou resposta própria: cartões de
  permissão, URL como cartão de link, `requestUserInput`, formulário MCP como pergunta nativa e
  `currentTime/read`. Todo o resto (`item/tool/call`, `chatgptAuthTokens/refresh`,
  `attestation/generate`, v1 legado, desconhecido) recebe `-32601` + nota, nunca sucesso vazio;
  pedido de thread de subagente nunca é descartado. Um cliente por cano.
  Falha vira erro com código, nunca passagem ao Python; o código Python fica para o modo `python`.
- **Pool do Codex sem terminal: depois do reinício do servidor, a sessão volta ao app-server gravado e vivo,
  mesmo com a chave do pool mudada.** A impressão do ambiente na `PoolKey` tira as variáveis da
  supervisão (`PER_BOOT_VARS` em `runtime/codex_launch.rs`: `HANGAR_LAUNCHER_PID`, `INVOCATION_ID`…), senão
  a subida seguinte não acharia o app-server sobrevivente pela chave. As da área de trabalho
  (`HYPRLAND_INSTANCE_SIGNATURE`, `XDG_SESSION_ID`…) e as `-c` de uma versão nova também a mudam, e trocar
  de processo com turno em curso falha: o Codex confirma o `thread/unsubscribe`, mas só solta a thread no fim
  do turno, e o `thread/resume` no outro sai com "thread … already has an active writer". Por isso o
  `acquire_codex_pool` procura antes o `surviving_key` (pool gravado, da mesma conta, vivo) na abertura e no
  Reiniciar com turno em curso, da conversa ou de subagente. Ambiente e `-c` novos valem na sessão nova e no
  Reiniciar com a sessão ociosa, que chama `release_stale` (`thread/unsubscribe` no pool antigo) antes de abrir no novo. O slot
  adotado só para soltar threads expira no prazo ocioso quando fica sem sessão e sem thread por religar, ou
  ao fim da janela de religação (30 s); o pool antigo que recusa soltar é encerrado só se nenhuma outra
  sessão o usa nem tem arquivo de sessão apontando para ele, senão o erro aparece. Ver
  [pool depois do reinício](#pool-do-codex-sem-terminal-depois-do-reinício-11122026) e
  [ambiente da área de trabalho](#ambiente-da-área-de-trabalho-e-o-pool-do-codex-30122026).
- **Pool do Codex sem terminal: a identidade da sessão no MCP `hangar` vai por thread, nunca pelo ambiente.**
  O app-server do pool não tem `CP_SESSION_KEY`, então o `env_http_headers` do bloco registrado sai sem
  `X-Hangar-Key`. O `thread_config` (`runtime/codex_launch.rs`) manda
  `mcp_servers.hangar.http_headers.X-Hangar-Key` no `thread/start` e no `thread/resume`, só quando o
  `config.toml` da conta tem `[mcp_servers.hangar]` com `url`: override de MCP ausente derruba o
  `thread/start` com `invalid transport`, e num MCP stdio com `http_headers is not supported for stdio`.
  O ambiente do pool tira `CP_SESSION_KEY` e `CP_SESSION_NAME` herdados do servidor. Ver [MCP sem identidade no pool](#mcp-sem-identidade-no-pool-do-codex-13122026).
- **Codex sem terminal: entrada posta no turno só conta lida quando o Codex a lê, e turno calado é parado sozinho.**
  O ok do `turn/steer` só põe a entrada no buffer do turno; a leitura chega como mensagem do usuário no
  turno (`item/started`). O fim do turno, parado, falho ou concluído, e a queda do processo apagam o buffer: a
  entrada não lida volta a esperar na fila (`Action::Requeue`; a resposta de cartão vira linha nova) e sai em
  seguida como entrada normal, sem a pessoa reenviar. Turno sem nenhum evento desta conversa por
  `TURN_STALL_AFTER`, sem comando, ferramenta, pedido ou compactação abertos, é parado pelo Hangar com
  `turn/interrupt`; se nem isso responder, o detector do processo mudo o reinicia. Na prova pelo rollout, a
  linha de textos iguais vai para a entrega mais recente que a precede. Ver
  [entrada perdida no turno travado](#entrada-perdida-no-turno-travado-do-codex-14122026).
- **Pool do Codex sem terminal: app-server mudo é encerrado, e o turno sem resposta não prende a fila.**
  Pedido da conversa sem nenhuma linha do protocolo (resposta ou notificação; stderr não conta) desde que saiu, por 120 s (`UNRESPONSIVE_AFTER` em
  `runtime/codex_pool.rs`), faz o pool matar o processo (término e, sem o grupo inteiro fora em 5 s, `SIGKILL`
  no grupo; zumbi não conta),
  apagar o registro e só então mandar às sessões a saída `-9`, segurando a abertura da chave até lá: elas sobem
  outro pelo caminho da queda, nunca adotam o mudo. Se o kill falhar, o registro fica e o prazo tenta de novo. Turno longo não conta (o `turn/start` volta na hora) nem pedido efêmero da tela. A trava do
  `turn/start` vencido só sai quando o processo responde ou morre; na reabertura do ator, o turno pedido por
  outra vida não volta como trava. A entrega sem prova desiste como no Claude sem terminal: 60 s depois da
  tentativa, só com a sessão pronta para entregar e o rollout conhecido, vira "não chegou", sem reenvio. Ver
  [app-server mudo](#app-server-do-codex-mudo-e-fila-presa-13122026).
- **Codex com terminal: o Rust adota o app-server que o lançador criou, sem criar outro.** Abrir
  continua no Python (lançador `hangar-codex-tui`, app-server e TUI no pane); com o Rust de pé, um
  ator `runtime/codex_terminal.rs` assume pelo WebSocket de loopback, conferindo identidade do
  processo, endpoint, chave e geração, e fica com envio, fila, confirmação, `steer`, interrupção,
  estado/prévia pelo feed, perguntas, aprovações, `/codex-permissions`, controles, pane morto,
  fechamento e relançamento (`codex_relaunch.rs`: terminal↔sem terminal e `/recarregar`). Um
  cliente Hangar por sessão além da TUI; o cliente Python é recusado (`refuse_python_client`).
  Thread sem rollout aceita o primeiro envio antes da assinatura, que é retomada com espera
  crescente; outro erro de assinatura é visível, nunca outra thread. Reconexão: uma tentativa em
  voo, 1 s × 1,5 até 10 s, sem matar TUI nem app-server. Entrar na fila do WebSocket não é
  `Written`. Resposta escrita não prova decisão: `serverRequest/resolved` não diz quem venceu, o
  cartão fecha sem autoria e o app recebe 409 `erro_sem_confirmacao_resposta`. Pedido sem
  resposta do app fica para a TUI; nunca recusar automaticamente como no sem terminal. Ver
  [Codex com terminal no Rust](#codex-com-terminal-no-rust-adoção-e-dono-único).
- **O WebSocket do app-server do Codex com terminal exige o token da vida.** O lançador sobe com
  `--ws-auth capability-token --ws-token-file <arquivo 0600 em codex-sessions/ws-tokens/>`, a TUI
  lê o token de `HANGAR_CODEX_WS_TOKEN` (`--remote-auth-token-env`) e todo cliente do Hangar manda
  `Authorization: Bearer`. O sidecar guarda só o caminho (`ws_token_file`), nunca o token; sem o
  campo (lançador antigo ainda vivo) conecta sem ele. Sem conseguir criar o token, a sessão não
  abre. Ver [token no app-server do Codex com terminal](#token-no-app-server-do-codex-com-terminal-19112026).
- **Codex com terminal abrindo a conversa (pane Codex sem sidecar, ou sidecar `launching`) é do
  Rust.** Texto (`/input`, pontes do Python, broadcast) entra na fila da chave da vida
  (`CP_SESSION_KEY` do pane ou `key` do sidecar) como `pre_transcript` e responde
  `delivered:false` na hora; a adoção o entrega pelo app-server. Nunca tecla no pane. O resto
  responde 409 `codex_terminal_starting` (`/limits`, a resposta neutra); mais de 120 s abrindo,
  503 `codex_terminal_launch_stuck`. Ver
  [Primeira mensagem do Codex abrindo](#primeira-mensagem-do-codex-com-terminal-abrindo-25102026).
- **Claude e Codex sem terminal religam ao MESMO cano vivo quando só o socket cai.** Nada é
  encerrado: sem `cano_saiu`, sem `claude_exit`, sem erro no ator, sem `problema`. Uma tarefa por
  ator (`runtime/cano_reconnect.rs`, `CanoReconnect`) tenta com as esperas `RECONNECT_WAITS`
  (0, 1, 3, 10, 30, 60, 120, 300 s, e fica em 300); com mensagem da pessoa esperando,
  `RECONNECT_WAITS_PENDING` (0, 1, 3, 10 s, e fica em 10). Gatilho (mensagem, conversa aberta,
  `request_reopen`) só antecipa a tentativa marcada, nunca cria outra. A vida do cano é conferida a
  cada 5 s (`CANO_CHECK`), fora das tentativas. O servidor nunca mata o agente sozinho. Enquanto
  religa a entrada segue saudável: a escrita vai ao ator, espera na fila e sai ao religar.
  Mensagem sem entrega há mais de `DELIVERY_STALL` (60 s) com o cano vivo vira
  `headless_delivery_stalled` na mensagem presa, com Reabrir (`/recarregar`, que com esse aviso
  passa por cima das recusas de fila e de sessão ocupada). Para de tentar quando: o cano morre
  (queda real, `headless_processo_caiu`, religação de processo como antes); a sessão fecha ou muda
  de geração (cancela calado); falta o que prova o processo desta vida (nascimento, vínculo:
  `cano_reconnect_stopped` uma vez no diário, ator sem erro). Sidecar ilegível é passageiro, não
  para. Claude aberto sobre cano vivo de antes que recusa conexão nasce religando, com `initialize`
  adiado à primeira conexão. Claude sem socket nunca é estacionado. O Codex com terminal usa a
  mesma vaga com 1 s × 1,5 até 10 s. Ver
  [religação ao mesmo cano](#religação-ao-mesmo-cano-vivo-e-avisos-fora-da-tela-20102026).
- **Cano que não repassa a saída do Claude: o estado segue o transcript.** Turno aberto, o transcript
  já termina nele (`assistant` com `end_turn` ou `stop_hook_summary` depois da última mensagem da
  pessoa e de qualquer `assistant` ou `tool_result` da thread principal, toda entrega provada) e nenhuma
  linha da CLI pelo cano por `OUTPUT_LOST` (60 s, contados também do carimbo do fim; sem carimbo, da
  primeira vez que o fim foi visto): o turno sai da vista (idle, sem resposta inventada) e, nessa vida, o fim
  de cada turno vem do transcript, conferido a cada 250 ms. Vale na adoção da subida com o retrato de
  turno aberto. A sessão segue usável: entrega, fila e Reabrir como sempre, nada na tela; o diário
  recebe `cano_output_lost` uma vez por vida. Linha da CLI que volte a chegar devolve o fim ao
  `result`. O servidor não mata nem reabre (D1/P4), e o cano segue sem matar o filho na falha de
  leitura. Ver [saída do cano perdida](#saída-do-cano-perdida-o-estado-segue-o-transcript-21102026).
- **Processo do cano é um módulo só (`runtime/process.rs`), Claude e Codex.** Subir espera o
  `listen` por 10 s; matar confere a identidade do pid (pid reaproveitado nunca é morto) e apaga
  `cano-<chave16>*` só na pasta da sessão, nunca numa derivada de caminho gravado no arquivo. A
  varredura de órfãos roda UMA vez na subida do Rust, sobre `~/.hangar/claude-headless` e
  `~/.hangar/codex-sessions`, com dono = HOME (`HANGAR_CANO_OWNER`); o `matar_orfaos` do Python
  só roda no modo `python`. Teste ou backend isolado que sobe o Rust usa dono único ou
  `CP_RUST_NO_ORPHAN_SWEEP=1`, senão mata os canos reais da máquina (a mesma variável desliga a
  varredura das pastas `hangar-auth-*`, em `plataforma.md`). Windows não varre (sem
  `/proc`); mata por `taskkill /T /F`, aceitando 0 e 128.
- **Protocolo do Codex no Rust é tipado e tolerante** (`crates/hangar-codex`): todo campo usado
  existe no recorte do schema da versão conferida (`schema/<versão>.json`, teste
  `schema_check`); campo novo é ignorado; formato inesperado num método conhecido: a
  notificação é ignorada, a resposta segue com o padrão, e as duas vão ao diário
  (`rust.codex_decode`); item ruim do histórico vira desconhecido sem derrubar o turno. A versão
  do Codex instalado não é comparada com a do recorte: o workflow semanal `codex-schema` instala
  o Codex mais novo e falha só se um campo usado sumiu. Atualizar o recorte guardado:
  `scripts/conferir-codex-schema`, que passa a versão conferida para a instalada.
- **A transferência Claude → Codex não compara a versão do Codex.** Cada resposta do app-server
  que a importação usa é conferida na hora, e falha restaura o Claude; os métodos e campos dela
  entram no mesmo workflow `codex-schema` (`hangar-codex-transfer/src/schema_check.rs`). O
  catálogo de modelos é pedido com a versão instalada (`client_version`), nunca com uma fixa: a
  lista muda com ela. Ver [transferência sem versão fixa](#transferência-sem-versão-fixa-do-codex-19112026).
- **Codex sem terminal troca o sandbox na conversa, sem subir o processo de novo.** O
  `thread/settings/update` leva `sandboxPolicy` e `approvalPolicy`; o modo só vale e só é gravado
  no arquivo da sessão com a resposta do Codex. Vale do próximo turno em diante, então a troca com
  turno rodando ou pedido pendente continua recusada (`erro_permissao_ocupada`). Nenhum turno sai
  com a troca pendente; troca sem resposta no prazo ou perdida na queda conta como não feita, e o
  modo gravado é reaplicado antes do próximo turno (confirmação tardia não muda o modo). Reaplicação
  que falha segura os turnos e tenta de novo com espera; na terceira falha o processo sobe de novo,
  já com o modo gravado. Ver
  [permissão do Codex sem terminal troca ao vivo](#permissão-do-codex-sem-terminal-troca-ao-vivo-19112026).
- **A rota do terminal Claude só recebe sessão Claude.** `route_sync`, `run_admin` e
  `answer_sync` abrem `prepare_session(name, "claude")`, que suspende a escrita sem vínculo
  Claude nem pane. Rota que atende outros provedores filtra pelo provedor antes (`/answer`,
  `/select`); erro que ainda escapar dela sai com código, nunca 500. Ver
  [cartão do Codex sem terminal](#select-do-codex-sem-terminal-não-passa-pela-rota-do-terminal-claude).
- **Nada no Hangar desvia a conversa da sessão para um proxy.** O `ANTHROPIC_BASE_URL` e o
  `model_provider` do Codex são do motor e do provedor, e o Hangar não os aponta para mais nada.
  Ligar o Jev numa sessão é só a chave no ambiente, para o `hangar-preview objetivo`. Por que o
  `jev-gateway` saiu: [superado.md](superado.md#o-jev-gateway-como-caminho-da-conversa).
- **Codex novo nasce em Full Access com ou sem terminal.** No sem-terminal, ausência de
  `permission_mode` também significa `Full Access`; a escolha manual continua valendo quando existe.
  Texto desconhecido nunca vira Full Access: o sidecar é recusado (`launch_permission_mode`,
  `codex_launch::stored`) e o pedido de troca também (`erro_modo_desconhecido`). Antes de passar o
  terminal para sem terminal, o Rust lê o modo real no seletor vivo do `/permissions`, e aceita os
  dois rodapés do menu: o texto muda com a versão do Codex. Ver
  [rodapé do `/permissions`](#rodapé-do-permissions-do-codex-27122026).
- **Scripts dentro de sessão sem terminal se identificam pela `CP_SESSION_KEY`.** Claude procura em
  `~/.hangar/claude-headless/`, Codex em `~/.hangar/codex-sessions/`; tmux só identifica sessões com
  terminal. Rename e `/clear` preservam a chave; `HANGAR_CANO_KEY` cobre sessões Codex já abertas
  antes dessa identidade comum.
- **Sessão Codex sobe com `features.tool_suggest=false`**, com e sem terminal, salvo escolha escrita no `config.toml` da
  conta: a sugestão de plugin relê o catálogo remoto inteiro antes de cada pedido ao modelo. Na bancada, só a limpa fica
  sem ela. Ver [a entrada](#sugestão-de-plugins-do-codex-desligada-28122026).
- **Em conta preparada, o app-server da sessão não atualiza os catálogos Git**: a subida passa cada um como `local`, apontando para a
  cópia já baixada, e quem atualiza é a manutenção ao fundo. O `openai-bundled` vai com a pasta da própria conta. Vale com e sem terminal, menos na bancada limpa. Ver
  [a entrada](#catálogo-git-lido-da-cópia-local-na-subida-do-codex-28122026).
- **Contas Codex adicionais têm `CODEX_HOME` próprio**; a identidade é `credential_id=codex:<home>`,
  nunca a chave. Sem migração, rotação ou troca automática por cota.
- **No Linux, a conta Codex adicional usa a configuração da padrão por atalho, sem cópia** (`hangar-codex-account-sync/links.rs`):
  `config.toml` e perfis, hooks, `AGENTS.md`, catálogos, cada skill e o cache de cada catálogo. Trocar o modelo numa troca em
  todas; skill nova da padrão chega na passada seguinte, e a criada na adicional fica só nela, até a padrão ter outra
  com o mesmo nome, que vence. Login, conversas, bancos,
  `skills/.system` e plugins remotos continuam da conta. Nunca vira atalho o `plugins/cache` inteiro, a
  pasta de versão do plugin nem o `SKILL.md`. A pasta `agents` também não: os agentes da padrão são copiados para ela, e o que a
  conta mudou fica como está. Pasta da conta só dá lugar ao atalho com ela sem processo (arquivo troca na hora), e o que havia fica em
  `<conta>/.hangar-before-links/<n>/`. Continua na cópia a conta em que ela ou a padrão tem `cli_auth_credentials_store` diferente de `file`,
  `model_provider` de outro provedor, `openai_base_url`, `chatgpt_base_url`, `forced_login_method`, `forced_chatgpt_workspace_id` ou
  `sqlite_home`. Quem grava em arquivo da conta
  grava no alvo (`hangar_core::fs::through_links`): trocar o atalho por arquivo separaria as contas. No Windows e no macOS vale a cópia. Ver
  [a entrada](#conta-codex-por-atalho-28122026).
- **Sessão aberta sem arquivo de conversa responde histórico vazio e mantém a conexão ao vivo, nunca 404** (Pi, omp, Kimi,
  Antigravity e Codex): o app não tenta de novo depois de um 404. Agente novo que cria o arquivo depois de abrir entra em
  `Binding::awaits_transcript`. Ver [a entrada](#codex-aberto-antes-do-arquivo-da-conversa-28122026).
- **O preparo de uma conta Codex nunca segura nem recusa a abertura**, com e sem terminal, nem na primeira vez da
  conta: a sessão abre com o que a conta já tem, com o preparo parado, em andamento, `partial` ou `error`, e com o
  servidor fora no lançador do terminal. A abertura só o pede, e ele roda ao fundo. Recusa só a conta em login, saída ou
  exclusão (`account_busy`) ou que não existe mais, e a sessão isolada da bancada em conta sem a marca. A marca `.hangar-prepared-v1` diz
  que um preparo já terminou bem ou parcial; falha não a apaga. Pendências do `partial`, e qualquer estado antes da
  primeira marca, saem em `avisos` e no pane; o `error` de conta já marcada, só no log. A falha do preparo grava
  `codex_account_prepare_failed` com o motivo. Ver
  [a entrada](#o-primeiro-preparo-do-codex-não-segura-a-abertura-27122026). A confiança do novo `cwd` é local, em toda conta, sem o
  portão do preparo nem a `.hangar-integracao.lock`. O parcial é reaproveitado por 5 minutos. Ver [a entrada](#preparo-parcial-abre-a-sessão-31102026). O runtime do ECC é conferido antes
  de registrar a conta pronta, com dependências de produção sem scripts de instalação ou links de
  binários. O passo de máquina `2026-10-29-codex-preparo-unico` repara as instalações anteriores uma
  vez, preservando hooks pessoais e comandos próprios que já funcionam.
- **Na beta, o primeiro pedido útil inicia a busca da memória fora da fila.** Só uma
  ferramenta do turno original pode recolher o resultado. Encerrar ou trocar de turno
  cancela a entrega. Nunca usar a orientação do agente ou um novo envio como reserva.
  [Prova dos canais](#memória-no-primeiro-pedido-útil-13122026).
- **A busca a cada mensagem entrega no próprio `UserPromptSubmit`, e só com a escolha ligada.** O hook pede
  `recall_message` e espera até 6 s; `active: false`, erro ou servidor anterior seguem para a busca do primeiro
  pedido no Claude e no Codex; o Antigravity não a tem e segue sem nota. Vale no Claude, no Codex e no Antigravity (`PreInvocation` com `invocationNum` 0).
  [Critérios e medição](plataforma.md#busca-da-memória-a-cada-mensagem-01012027).
- **A beta de memória desliga a memória automática do Claude só nos processos gerenciados.**
  A escolha vale na partida, sem reaproveitar reserva pré-aquecida. O índice entra no
  `SessionStart` da conversa principal. A reconciliação de memória do Claude no Codex fica
  suspensa enquanto a beta está ligada, preservando arquivos e preferências anteriores.
  [Prova com marcadores](#índice-privado-na-abertura-13122026).
- **A memória do Claude só é vista pelo Codex com uma CONVERSA ao lado dela** — e não basta o
  `.jsonl` existir: sessão que abriu e nunca conversou é descartada igual. Copiar só a `memory/`
  faz a reconciliação terminar `ok` sem trazer nada. Como o critério do detector não é documentado,
  o que foi copiado é conferido contra o que ele reconheceu, e a diferença vira aviso.
- **A consolidação da memória é o único item que gasta cota**: por isso é opt-in, não roda abaixo de
  25% de cota (decide antes de gastar), só sobe com a TUI, e vale a partir da SEGUNDA sessão — o
  índice entra na abertura, então quem manda consolidar não vê o próprio resultado.
- **Instruções nativas do Codex entram por `AGENTS.override.md`** apontando para o `CLAUDE.md`.
  Com sincronização ativada, o Claude vence a cópia do Codex; divergência é guardada em backup.
  Desativada, a abertura não altera os aliases. Reconciliar manualmente autoriza a atualização.
  Onde existe `AGENTS.md` de verdade, ele deixa de ser lido.
- **A ponte de skills é a ÚNICA dona das pastas de ponte**, é stdlib-only, e só mexe em symlink
  cujo alvo está numa fonte conhecida. Config alheia é conferida, nunca editada.
- **A sincronização de skills do Codex nunca carrega uma skill inteira na memória nem lê disco na thread do runtime.** A
  comparação entre `~/.claude/skills` e `~/.agents/skills` para no mais barato: mesma pasta depois dos links, nomes,
  tamanhos e só então o conteúdo, em pedaços, até a primeira diferença. `node_modules`, `.git` e as outras `HEAVY_DIRS`
  ficam fora da comparação e da assinatura da fase; a cópia leva `node_modules`, sem `node_modules/.cache`.
  [Motivo](#skill-gigante-travava-o-servidor-27122026).
- **A versão das skills de um plugin é a registrada em `installed_plugins.json`.** Kimi,
  Antigravity, Pi e a ponte do Codex usam os `installPath` do registro do Claude, sem ordenar
  nomes de pastas do cache. Registro ilegível interrompe a descoberta e preserva os espelhos.
  Ver [seleção da versão instalada](#skills-seguem-a-versão-instalada-28112026).
- **Plugin desligado no Claude não entra nas pontes, mesmo instalado.** Vale o `enabledPlugins` do `settings.json` principal, também
  para as skills da pasta da loja. Sem a lista, vale o que está instalado; ilegível, nada muda.
  [Motivo](#plugin-desligado-sai-das-pontes-27122026).
- **Com a cópia do pmedico feita pelo PPC no cliente, a ponte do Antigravity e a do Kimi não ligam as
  skills que a cópia já traz.** A marca é `.pmedico-copia.json` em `~/.gemini/config/plugins/pmedico`
  e em `~/.kimi-code/plugins/managed/pmedico`; o filtro é pelo nome das pastas de `skills/` da cópia.
  Pi e Codex seguem com todas. Ver [cópia do PPC](#pontes-sem-as-skills-que-a-cópia-do-ppc-já-traz-06122026).
- **Motor de modelo: `engines.py` é stdlib-only**, é `ANTHROPIC_AUTH_TOKEN` (nunca `_API_KEY`),
  o env entra por `execvpe` dentro do pane (nunca `tmux -e`, que expõe a chave no `cmdline`), e a
  janela é `CLAUDE_CODE_MAX_CONTEXT_TOKENS`.
- **Plugin (`plugins/hangar`) é o caminho principal quando responde e prova a entrega; o tmux é a reserva automática, por sessão, e nunca sai do código.** Fallback
  é por AUSÊNCIA de long-poll vivo; entrega só vale com prova (rascunho confirmado, Enter aceito,
  composer vazio). `classic.*` não chega a plugin de `--plugin-dir`, `$` não atravessa `import`, e
  é um módulo por plugin. Meça no SSE, não em linha de log.
- **Observador tmux somente de leitura não pode bloquear o envio ao pane.** Após a recusa exata
  `client is read-only`, antes de qualquer tecla, `send-keys` tenta uma vez com cliente vazio,
  mantendo o pane de destino. Cliente explícito, outras falhas e psmux não entram nessa recuperação.
  Ver [cliente somente de leitura](#cliente-tmux-somente-de-leitura-não-bloqueia-envios-ao-pane).
- **Pedido de permissão só fica com o plugin com alguém no app E ninguém no terminal**: `tool.check`
  roda antes do diálogo, e segurar esconde o pedido de quem olha o terminal. Na dúvida (tmux mudo,
  Windows), não segura. Com o rodapé em modo auto ou dontAsk também não: ali o `ask` vai ao
  classificador (ou é recusado), e segurar troca essa decisão por um cartão de aprovação no app.
- **A ponte do plugin só atende a conversa que o Hangar acompanha na sessão** (a mesma do chat e
  das teclas): outro `claude` na sessão recebe 409 e a entrega não passa por ele.
- **Steer no Claude é só pelo botão**: `ctrl+x ctrl+s` INTERROMPE o turno em curso. Colado num
  recado (`steer:true`), abortaria o trabalho da sessão que recebe — o automático é só do Kimi.
- **Orientar do botão no Claude sem terminal vai com `"priority":"now"`; recado com `steer:true`
  vai sem.** Só as rotas `/steer` e `queue/<id>/steer` marcam `now`, e só a primeira entrada de uma
  orientação corta o turno. A CLI devolve um `result` do turno cortado antes do orientado: esse
  `result` não é parada (a vista segue trabalhando e a fila não acorda) até o `command_lifecycle`
  da orientação dizer `started` (ela vira o turno) ou `cancelled` (o turno acaba). Ver
  [Orientar corta o turno](#orientar-corta-o-turno-do-claude-sem-terminal-14112026).
- **"Na conversa" entra no turno sem cortá-lo, só onde o turno é do processo.** O `/input` com
  `"delivery":"conversation"` (nunca junto de `steer:true` nem do Jev: 422) grava a linha com a marca
  `conversation` (`AppendConversation`) e, com turno, a orienta sem `now`: no Claude sem terminal a CLI
  a guarda até a pausa entre ferramentas; no Codex, com e sem terminal, vai pelo `turn/steer`; no
  OpenCode, pelo prompt com `"delivery":"steer"`, que também entra no turno em curso sem cortar o
  trabalho (o cliente já tratava OpenCode assim, mas o caminho do servidor o mandava para a fila).
  No Claude com terminal (o Orientar ali é `ctrl+x ctrl+s`, que corta), em Pi, omp e Kimi e em comando
  de barra, o pedido vira a fila comum, sem marca, e a resposta diz `conversation: false`. Com
  `/goal`, `/plan`, `/pwd` e `/cwd` do Codex, a resposta também diz `conversation: false` e o controle
  é executado sem criar uma entrada na fila. O eco `isReplay` confirma a linha marcada que abriu o turno (sessão parada), como qualquer entrada; a
  guardada à espera da pausa é confirmada pelo recibo do transcript (`queued_command`,
  `dequeue`/`remove`), relido a cada resultado de ferramenta enquanto houver mensagem guardada. A
  linha marcada já entregue (`queued_delivered`) sai do painel da fila e vai aos aparelhos com
  `queued_conversation`; a ainda não entregue fica no painel, onde pode ser cancelada. "Enviar agora" é o `queue/<id>/steer` de sempre: linha
  ainda esperando segue o Orientar; já escrita no Claude sem terminal, vira `SteerWritten`, que
  manda o `interrupt` e guarda a escrita em `steer_now`, sem reescrever o texto; outro "Enviar agora"
  durante o corte responde 200 com `steered: false`: a guardada costuma sair junto, sem prova. Codex não tem
  "Enviar agora". Servidor antigo recusa a chave com 422 antes de gravar; os aparelhos reenviam
  como fila. Ver [mensagem na conversa](#mensagem-na-conversa-sem-cortar-o-turno-16112026).
- **Modo de permissão troca COM a sessão trabalhando** — é tecla, não texto. O guard de "está
  trabalhando" existe para o `/model`, que é texto.
- **Depois do BTab, o rodapé é lido na hora, sem pausa fixa**, e o Shift+Tab do app mostra o modo
  pedido na hora e junta as teclas num pedido só. Medição na entrada "Modo de permissão troca COM
  a sessão trabalhando".
- **"Padrão" na tela de criação vira o modo da conta AINDA na criação**, e `bypassPermissions`
  quando a conta não define nenhum: campo nulo virava flag ausente, e a sessão nascia no que a
  máquina tivesse. **Em plano, sessão cuja base é bypass não pergunta por ferramenta** — só o
  `ExitPlanMode`, que é o cartão do plano. Quem nasce no plano grava a base.
- **Em bypass, o Claude sem terminal não para num cartão de ferramenta** (28/12/2026). A CLI tem travas que perguntam mesmo assim, quando
  não sabe o que será apagado: `cd` antes do `rm` com curinga, variável que pode estar vazia, comando que ela não terminou de analisar.
  Esse pedido (`decision_reason_type: safetyCheck`) o motor nega com o `decision_reason`, que já diz como reescrever
  (`settle_in_bypass`), também em plano com base em bypass; o mesmo comando do mesmo agente, de novo no turno, volta outra vez, com a
  mensagem que manda tentar outro caminho (sem sugerir script gravado em arquivo, que contornaria a trava) ou seguir sem ele. Até 29/12/2026 a repetição virava cartão, e a sessão parava até alguém ver. Os outros
  pedidos ele permite. Cada resposta deixa uma linha na conversa; pergunta do agente e `ExitPlanMode` continuam da pessoa. Liberar tudo
  foi descartado: perdia a proteção contra o `rm` com variável vazia. Na reconexão vale o modo gravado, não o do `init` guardado pelo
  cano, que é do começo do turno e liberaria comando de quem já saiu do bypass. No terminal, a trava segue como a CLI a mostra.
- **Codex sem terminal: `thread/start` leva o modelo, o esforço não** — não existe campo pra ele
  ali. Sem um `thread/settings/update` depois, o nível escolhido some no `model_reasoning_effort`
  do `config.toml`.
- **Claude sem terminal: o `claude` é filho do CANO, nunca do backend.** O cano é o binário
  `hangar-cano` quando o `runtime/process.rs` o acha (`CP_RUST_CANO_BIN`, a pasta do `hangar-server`,
  `~/.hangar/bin`), com o `cano.py` (stdlib) de reserva; os dois falam o mesmo protocolo. Um por
  sessão, escuta em socket local, nasce no escopo transiente do systemd e sintetiza um
  snapshot do que está em aberto; o backend só reconecta. O adapter (que muda sempre) fica no
  backend. Leitura do socket com `limit=16 MB` e embrulhada — leitor pendurado é sessão presa.
  Órfão é cano sem sidecar, não cano de backend anterior.
- **Claude sem terminal estaciona depois de `_OCIOSA_S` (65 min) parado** e sem nada em aberto: o
  processo sai, o sidecar fica, o próximo prompt sobe com `--resume`. Quem encerra por dentro tira
  a sessão da memória (`_encerrar`) — saída nossa não marca `returncode`.
- **Claude sem terminal parado é compactado pelo Hangar antes do cache de 1 h vencer.** Entre 56 e
  59 min desde a última chamada à API (não desde o último evento), com cache de 1 h, `usage` desta
  vida do processo e contexto acima do mínimo do Claude (`idleCompaction`,
  `CLAUDE_CODE_IDLE_COMPACT_MIN_TOKENS`, lidos do `settings.json` principal), o vigia manda o
  `/compact` com a porta fechada e a fila entregue, e o motor reconfere a parada. Comando de shell ao
  fundo não impede o resumo, só o estacionamento; subagente ou outra tarefa ao fundo impede os dois.
  Compactada, a sessão estaciona após 1 min parada. Ver
  [compactação da sessão parada](#compactação-da-sessão-parada-sem-terminal-08112026) e
  [com comando ao fundo](#gasto-de-tokens-lista-de-sessões-e-resumo-com-comando-ao-fundo-15122026).
- **No Claude, a lista de sessões vivas do `nav-hook` vai inteira uma vez por conversa; depois, só o que mudou.**
  O que já foi mandado fica em `~/.hangar/roster/<session_id>.json`, fora da pasta da conta (a conversa troca de
  conta no limite e volta), e o `SessionStart` que não é `resume` (compactação, `/clear`, abertura) o apaga. Os outros agentes recebem a lista inteira em todo
  prompt, porque não avisam a compactação a esse hook. Ver
  [gasto de tokens](#gasto-de-tokens-lista-de-sessões-e-resumo-com-comando-ao-fundo-15122026).
- **A recarga completa de configuração do Claude sem terminal relança o processo.**
  Recarregar = `_encerrar` + `acordar` (sobe com `--resume`), só ociosa. O
  motivo vai no `state` (`recarregar_motivo`: a marca do `mcpServers` + `settings.json` gravada
  na subida mudou — nunca mtime do `.claude.json`, que o Claude Code reescreve a toda hora) e a
  tela só oferece o botão com motivo; no menu ele fica sempre.
- **A marca de recarga só relê os arquivos quando a versão de um deles muda.** `config_stamp` guarda a última marca por
  par `.claude.json` + `settings.json`, para todas as sessões. Data com 2 s ou menos na hora da leitura não vale para a
  próxima consulta, e arquivo novo que entrar na marca entra também na versão. Ver
  [marca de recarga sem reler](#marca-de-recarga-sem-reler-os-arquivos-26122026).
- **A conta padrão do Claude sobe sem `CLAUDE_CONFIG_DIR`, com e sem terminal.** Com a variável o
  CLI lê `~/.claude/.claude.json`, sem o MCP `hangar`. Uma regra só,
  `terminal::config_dir_to_export`, decide a variável, o arquivo da pré-confiança e o da marca de
  recarga. Ver [conta padrão sem a variável](#conta-padrão-do-claude-sem-terminal-sem-claude_config_dir-13112026).
- **O `.claude.json` da conta padrão é o que ela lê: `AccountEnvironment::default_claude_json`.** Com
  `CLAUDE_CONFIG_DIR` no servidor (mesmo `~/.claude`, mesmo pasta de uma conta do Hangar) é o de
  dentro da pasta, ainda que não exista, como no `config_dir_to_export`; sem ela, o `~/.claude.json`.
  Computer Use, `mcp-register`, espelho e semeadura das contas, configuração compartilhada,
  importação do Codex e saúde usam essa regra; o principal do Computer Use (estado e "desligado à
  mão") continua o `~/.claude.json`. Comando de terminal (`hangar-conta --prep`, `hangar-server open`
  com o servidor fora) não espelha os MCP: só o servidor, por uma fonte só. Ver [o arquivo que a conta padrão lê](#o-claudejson-da-conta-padrão-segue-o-claude_config_dir-22112026).
- **O catálogo de comandos do Claude é do Rust, com e sem terminal.** Composição, scans,
  filtros e a sonda compartilhada ficam em `commands/`; convidado e Connect só passam pela
  autorização das suas portas. A sonda usa o contexto da sessão, que também separa o cache;
  a primeira abertura espera o resultado compartilhado. `/reload-plugins` entra na reserva e permanece sem terminal,
  mesmo quando o CLI o anuncia como exclusivo da TUI. A recarga desse comando não aplica
  alterações de servidores MCP dos plugins em sessões sem terminal. Ver
  [catálogo de comandos e reload-plugins](#catálogo-de-comandos-e-reload-plugins).
- **Claude sem terminal que não sobe para em `_TETO_SUBIDAS`**, com espera sob a trava de spawn
  (todo gatilho de drain passa por ela). A mensagem fica `desistiu` e o problema na faixa; só ação
  do usuário (`acordar`) abre outra rodada. Sessão com processo morto não é entregável.
- **Pensamento no Claude sem terminal só com `--thinking-display summarized`**: com `-p` a CLI
  ignora `showThinkingSummaries`. Pensamento e ferramenta em voo têm fonte e evento SSE próprios,
  nunca a prévia da resposta.
- **Runtime por conta não vira atalho** (`sessions/`, `telemetry/`, `feedback/`, `image-cache/`,
  `.claude.json.lock`, `mcp-needs-auth-cache.json`, a trava da renovação do token
  `.oauth_refresh.lock` e o dono dela, caches por config dir; lista em `ACCOUNT_RUNTIME` de
  `accounts/claude_config.rs`) — senão cada reconciliação acha "deriva" e gaveta de novo, e a trava
  da renovação dividida deixa duas renovações do mesmo login correrem juntas (relatório `szuy5pse`,
  11/12/2026: as duas contas da máquina perderam o login no mesmo dia).
- **Antes de matar um Claude, o Hangar espera a trava de renovação do token sumir**
  (`hangar-claude-p/src/refresh_guard.rs`: `settle` olha `.oauth_refresh.lock` em toda pasta `.claude*` da home e no
  `CLAUDE_CONFIG_DIR` do servidor, ignora trava de dono morto e para em 10 s). Vale para cano, pane,
  janela de renovação e auxiliar; auxiliar cancelado ou no prazo usa `SettlingChild` ou o `finish` dela, nunca
  `terminate`/`start_kill` síncrono no `Drop`. Matar no meio da renovação apaga o login da conta. A varredura de órfãos da subida também espera.
  Fica de fora o servidor saindo sem runtime. Trava com data mais velha que 20 s conta como abandonada. Ver
  [medição](accounts-uploads-rust.md#matar-o-claude-no-meio-da-renovação-apaga-o-login-15122026).
- **O catálogo de modelos não abre o Claude com o token de acesso vencido ou a menos de 10 min de vencer**
  (`dictation/catalog.rs`, com `claude_refresh::token_clear_for_helper`) quando já tem uma lista da conta: devolve
  essa lista. Sem lista, abre como antes, e o encerramento espera a trava da renovação. Conta com chave de API
  não passa pela checagem. A lista do CLI do Claude fica em disco (`model-catalog.json`, ao lado de
  `cotas-cache.json`) e vale até mudar a versão do CLI, a conta, o `settings.json` ou as variáveis
  `ANTHROPIC_*`/`CLAUDE_CODE_USE_*` da conta, sem prazo; a do motor tem chave própria no cache. Processo
  auxiliar que sobe só para perguntar algo não deve ser quem renova o token. Ver
  [medição](accounts-uploads-rust.md#catálogo-de-modelos-renovava-o-token-e-apagava-o-login-16122026).
- **O diálogo de confiança do Claude Code derruba três coisas**: a chave do pre-trust usa barra
  normal no Windows, `is_overlay` tem que ignorar as linhas em branco do fim do pane, e o Enter
  às cegas cai em "No, exit".
- **A confiança na pasta é por conta: quem põe a sessão numa conta marca a pasta nela.** A criação
  marca na conta em que a sessão nasce; a troca de conta marca na de destino antes de reabrir.
- **Loop runner**: `LOOP_DONE` só fecha com confirmação humana; guardrails são max_iters,
  branch≠main e kill-switch. Loop ativo suprime o chain.
- **Plugin e marketplace do Codex usam os comandos nativos do CLI.** Nome do plugin + origem
  confirmada identificam um alias (o mesmo pacote tem nome diferente em cada manifesto);
  associar só pelo nome deixa o plugin antigo executando. Hook de arquivo em subpasta preserva
  o caminho relativo inteiro — homônimo na raiz não o substitui.
- **A sincronização lista os plugins do Codex por catálogo (`plugin list --marketplace=<nome> --json`), nunca a lista
  inteira.** A inteira baixa antes o catálogo remoto, que a sincronização não usa, e um catálogo quebrado derruba a
  resposta de todos. Entram só os catálogos do `config.toml` com a origem de um plugin desejado; o que o CLI recusa fica de
  fora e os outros seguem, com o nome que o registro guarda para os plugins dele, e todos recusados é falha. A preparação da conta adicional precisa dos plugins remotos: usa a
  lista inteira, com prazo maior. Ver [medição](#lista-de-plugins-do-codex-por-catálogo-27122026).
- **A conta Codex padrão vence na origem do catálogo da adicional**: `marketplace remove` e `add`
  nativos, com `config.toml` e catálogo copiados antes e devolvidos se o `add` falhar. Não troca quando
  um plugin só da adicional não existe na origem nova, nem catálogo embutido ou plugin remoto. O
  `remove` só tira o catálogo do `config.toml`; plugin trocado é reinstalado mesmo com a versão igual.
- **Na herança da conta Codex, catálogo listado só com `root` tem a origem tirada da pasta** (`.tmp`
  que não seja embutido fica fora); plugin remoto não compara versão, `windows` é de cada conta, e a
  preparação interrompida por escrita concorrente se refaz até três vezes. Ver
  [origem vazia no Windows](#herança-codex-catálogo-sem-origem-no-windows-02122026).
- **Falha do CLI do Codex deixa diagnóstico privado**, nunca stdout/stderr cru no log do
  serviço: a saída pode transcrever tokens.
- **Quem segura a abertura de uma sessão Codex é a TUI parada num widget**, não a
  sincronização. Sem thread não há sidecar, e o app fica esperando para sempre — o cartão de
  seletor pré-thread existe para isso.
- **A abertura com terminal não pergunta nada que o Hangar já sabe responder** (decisão do
  dono): a TUI sobe com `check_for_update_on_startup=false`; o lançador atualiza o Codex do npm,
  ou o standalone oficial por `codex update` com `CODEX_RELEASE` fixado e o `CODEX_HOME` do
  standalone (nunca o da conta), antes do app-server (versão publicada consultada no máximo
  uma vez por hora, a tela mostra
  "atualizando o Codex") e confia nos hooks pendentes pelo app-server (`hooks/list` +
  `config/batchWrite` do `trusted_hash`), porque eles vêm da sincronização do próprio Hangar.
  Falha em qualquer dos dois só registra na tela e a abertura segue. Os catálogos são conferidos pela
  manutenção ao fundo, e a falha deles vai só ao log. O cartão pré-thread
  reconhece o rodapé curto (`enter continue · esc skip`) além do antigo.
- **Hook sincronizado recusado com a sessão já aberta é aprovado pelo ator Codex, pela conexão
  da própria sessão.** O `hook/completed` com "hook approval required" dispara `hooks/list` e
  `config/batchWrite` do `currentHash` (formato `declaração/conteúdo`; o Codex grava
  `trusted_hash` e `trusted_content_hash`) com `reloadUserConfig`, para os hooks `user`,
  `plugin` e o `hooks.json` da conta. Só a recarga no app-server da sessão tira a recusa da
  memória dela; gravar o arquivo por outro processo não basta. A mesma rodada sai antes da recusa,
  calada, quando o `plugins/cache` da conta muda (observador único por conta, 500 ms de espera). Ver
  [reaprovação antes da recusa](#reaprovação-antes-da-recusa-03112026) e
  [plugin reinstalado com a sessão aberta](#plugin-reinstalado-com-a-sessão-aberta-28102026).
- **Pergunta assíncrona do Codex chega como `agentMessage` com `delivery: "async"`**, não como
  pedido JSON-RPC. Cada pergunta é independente; o eco da resposta local não responde outra de
  título igual.
- **O aviso de espera vem de `model/safetyBuffering/updated`**, não de temporizador local — o
  turno continua trabalhando.
- **Turno do Codex que não fala com o provedor vira `problema` no estado**, não "trabalhando"
  calado: `error` com `willRetry` é `codex_sem_conexao`, turno `failed` é `headless_turno_erro`.
  Some quando a resposta chega ou outro turno começa. `codex_sem_conexao` é diagnóstico: o portão
  de saída o tira da tela e o registra no diário, sem faixa nem Reiniciar; `headless_turno_erro`
  segue na tela. A retomada cai no provedor nativo quando o da thread não existe mais. Medição:
  [provedor fora do ar](#codex-provedor-fora-do-ar-o-turno-nunca-fecha); destino do aviso em
  [religação ao mesmo cano](#religação-ao-mesmo-cano-vivo-e-avisos-fora-da-tela-20102026).
  O `codexErrorInfo` decide antes do `willRetry`: `usageLimitExceeded`/`rateLimitExceeded` é
  `codex_limite_uso` e `unauthorized` é `codex_sem_login`, no Python e no Rust. Turno `failed`
  sem `codexErrorInfo` não apaga essas duas causas, que vieram no `error` anterior.
- **Aviso de configuração do Codex é uma linha por conversa e texto.** MCP que não subiu (com ou sem
  `threadId`) e `warning` sem `threadId` levam o `entry_id` `codexnote:<thread>:<sha1 do texto>`, e a
  fila regrava a linha que já existe; o que chega antes de a conversa existir sai na hora, sem id.
  `warning` com `threadId` da conversa é ocorrência e ganha linha nova. Ver
  [aviso repetido do Codex](#aviso-repetido-do-codex-na-conversa-13122026).
- **Stop do Codex encerra os comandos que o turno interrompido rodava.** `turn/interrupt` fecha
  o turno e deixa o processo vivo; depois dele vai um `thread/backgroundTerminals/terminate` por
  `processId` de item `commandExecution` ainda aberto DAQUELE turno. Comando de turno anterior
  (servidor de dev deixado de propósito) não é tocado. O `processId` é id do Codex, não pid. Ver
  [Stop, queda e pensamento](#codex-stop-queda-no-meio-do-turno-e-pensamento-medido-07102026).
- **Pensamento do Codex só existe com `summary` no `turn/start`**: sem ele o rollout guarda o
  raciocínio cifrado e o resumo vazio. Sem terminal todo turno pede `"detailed"`; com terminal
  quem decide é a config da TUI (o pedido vale para os turnos seguintes da conversa). O delta vai
  ao canal `thinking` e o `summary_text` do rollout vira bolha `thinking`, nos dois parsers.
- **Turno cortado pela queda do app-server vira `codex_turno_cortado`.** A vida anterior estava
  trabalhando, a reconexão relê a conversa e o último turno voltou `interrupted`.
- **Matar por pid de sidecar confere a identidade antes.** O cano tem `--escuta` e
  `--log …/cano-*` no argv; o app-server tem `app-server` e o `endpoint` da sessão. Pid vivo que
  não bate é outro processo (número reaproveitado depois de reiniciar a máquina): não mata.
- **Hook de fim de turno que reabre o turno vira aviso (`notice` `hook_prompt`), nunca fala da
  pessoa.** No Codex é a mensagem de usuário `<hook_prompt …>`; no Claude, o anexo
  `hook_additional_context` de `Stop`. O de `UserPromptSubmit` fica fora: vem em todo prompt.
  Nenhum dos dois grava o nome do script — quem se identifica é o texto do próprio hook.
- **Skill invocada no Codex vira aviso (`notice` `skill_loaded` com `skill: {name, path, body}`),
  nunca fala da pessoa.** O Codex grava o SKILL.md inteiro como mensagem de usuário
  `<skill><name>…</name><path>…</path>…</skill>` logo depois do `/nome` digitado; a interface
  mostra uma linha recolhida e abre o corpo sob demanda. O Pi usa outro formato
  (`<skill name="…" location="…">`) e ainda não é tratado.
- **A preferência da barra do Claude Code não autoriza sobrescrever `statusLine`**: desligada,
  o instalador e a subida preservam o que está lá. Única exceção: a barra que aponta para o script Node do Hangar,
  já apagado, troca pela atual, porque preservada ela sumiria da tela.
  Ver [a barra em Node saiu](#a-barra-de-status-em-node-saiu-26122026).
- **Contexto, cota e nome do modelo da sessão Claude não dependem da statusline.** Quem mantém a
  barra própria tem o contexto e o modelo lidos do transcript (`claude_context.py`, campos
  `context` e `model` da lista) e a cota da API de uso; a barra do Hangar, quando traz o número
  ou o nome, continua valendo.
- **Janela de contexto do Claude com terminal vem da medida do plugin.** Ao terminar o turno,
  `$.session.usage()` publica a janela junto do transcript, após conferir o UUID da conversa.
  A janela declarada na retomada vence a medida anterior. A primeira resposta e uma medida nova
  invalidam o cache sem esperar o TTL; a versão dos arquivos é capturada antes da leitura.
  Ver [contexto na abertura com statusline personalizada](#contexto-na-abertura-com-statusline-personalizada).
- **Hook nosso nunca bloqueia prompt, e a falha dele não some calada.** Em `SessionStart` e
  `UserPromptSubmit` o sufixo é `|| echo "<aviso>"` (texto puro, ASCII): sai com 0 e o aviso
  entra no contexto do modelo. Nos demais eventos o stdout não chega a ninguém e fica
  `|| exit 0`. O aviso não pode conter token terminado em `.py` — é por ele que o instalador
  reconhece a própria entrada. **Prompt barrado por hook (de qualquer origem) vira bolha "não
  chegou" com o erro do hook**, seja recado ou fala da pessoa.
- **Erro ao LER de um cano encerra o loop de leitura; só erro de MENSAGEM segue adiante.** Um
  `StreamReader` guarda a exceção de transporte e a relevanta em toda leitura seguinte sem nunca
  suspender: `continue` ali vira laço quente que não cede o event loop nem aceita cancel, e cada
  relevantada empilha frames no MESMO traceback, então o `logger.exception` custa quadrático.
  Leitura e processamento vão em `try` separados.
- **Progresso de MCP no Claude sem terminal vem de arquivo, não do stream.** O MCP grava cada
  etapa em `~/.hangar/tool-progress/<tool_use_id>.jsonl` (`{"t", "message"}` por linha; o id chega
  no `_meta` da chamada como `claudecode/toolUseId`) e os apps leem por
  `GET /api/sessions/{name}/tool-progress/{id}` a cada 2 s enquanto roda e uma vez no fim. Nas etapas do Computer
  Use a rota separa a frase do MCP em `phase` ou `action` + `target` (`hangar-api::computer_use`) e manda `age_s`,
  a idade pelo relógio do servidor; o app escreve o verbo na língua da pessoa e nunca lê a frase crua. Frase nova no
  MCP entra nesse leitor. Resposta sem esses campos fica no cartão comum. A saída parcial do Bash
  vem do `tasks/<id>.output` do Claude Code, achado pelo processo (`procinfo.saida_de_comando`). Ver
  [Progresso de MCP](#progresso-de-mcp-no-claude-sem-terminal).
- **Anexo do Claude que não vira bolha não passa por `json.loads` no `/history`.** O
  `merged_history` lê só o relógio dele (`transcript.silent_attachment_timestamp`). Ramo novo de
  anexo no `parse_obj` entra também em `_ATTACHMENT_EVENT_TYPES`, senão some calado. Ver
  [anexos no /history](#history-de-transcript-grande-anexos-sem-bolha).
- **A prova de entrega pela tela espera a TUI recém-aberta, não só a aquecida.** O prazo de
  `_entrou_no_composer`/`_submeteu` (`_SUBMIT_CHECK_PRAZO`) cobre a primeira mensagem logo após
  criar a sessão; o caminho que dá certo sai na primeira leitura, só a falha paga o prazo. Ver
  [primeira mensagem na TUI recém-aberta](#primeira-mensagem-na-tui-recém-aberta).
- **Provider `orq` não tem pane nem processo.** A linha `<gid>-orq` é montada do `orq.json` e a
  conversa é a linha do tempo da execução; entrada, fim, renomear, interromper e parear respondem
  409 `erro_sessao_orq` (`api._recusa_orq`), e os três clientes escondem compositor, terminal,
  parear e rodar, com o botão "Falar com o árbitro" no lugar. Ver
  [Provider `orq`](#provider-orq-a-linha-do-orquestrador-não-tem-pane).
- **Confirmação de entrega lê o transcript de forma incremental, e o transcript continua sendo a
  prova.** Uma checagem pendente por sessão (`_agendar_confirmacao`); com a sessão trabalhando o
  intervalo dobra até 120 s. `committed_user_lines` e `fila_interna_pendente` leem pelo mesmo
  índice por (arquivo, provider), que só processa o que foi acrescentado. O `UserPromptSubmit`
  NÃO confirma: dispara também para prompt que outro hook barra. Ver
  [confirmação de entrega sem reler o transcript](#confirmação-de-entrega-sem-reler-o-transcript).
  Exceção: comando que o Claude sem terminal responde sozinho (resposta com `local_command_source`,
  como `/btw isn't available in this environment`) não vira linha no transcript. A resposta local
  confirma a entrada pendente mais antiga com o texto EXATO do último `/comando` que o motor
  escreveu, no Rust e no Python; sem isso a bolha ficava "aguardando confirmação" para sempre. O
  `local_command_source` não serve de prova: medido em 07/10/2026 (claude 2.1.292), ele traz a
  saída embrulhada (`<local-command-stdout>…</local-command-stdout>`), não o comando.
- **App-server efêmero do Codex sobe com `-c features.plugins=false` quando não usa plugins.**
  Ver [temporários `git-*` no `.tmp` do Codex](#temporários-git--no-tmp-do-codex).
- **Cota e catálogo do Codex vão por HTTP primeiro, com o app-server efêmero de reserva.** A rota
  é a do próprio binário (`chatgpt.com/backend-api/wham/usage`, `/wham/rate-limit-reset-credits`,
  `/codex/models?client_version=<codex --version>`), com o token do `auth.json` da conta. Token
  vencido ou fora do arquivo, resposta que não é 200, formato estranho ou rede fora → app-server,
  com linha `info` no log. O Hangar nunca renova o token. 429 na cota NÃO cai no app-server: ele
  bateria no mesmo backend. Ver [Cota e catálogo do Codex por HTTP](#cota-e-catálogo-do-codex-por-http).
- **A mesma conversa noutra conta só move o transcript depois que o `claude` antigo SAIU; a partir
  de 95% de cota a tela pede confirmação com aviso, e a partir de 99% a conta não aceita.**
  `POST /api/sessions/{name}/conta` espera os pids do cano e filhos antes do `move_conversation`;
  sem saída, recusa e religa na origem. A lista e a recusa saem de `_account_targets`
  (`ACCOUNT_LOW_PCT`, `ACCOUNT_FULL_PCT`). Na sessão com terminal o pane que reabre é outra vida
  de terminal da MESMA sessão: o runtime herda a chave pela prova da vida nova
  (`reborn_binding`), e só conversa nova esvazia a fila. Ver
  [Continuar a mesma conversa noutra conta](#continuar-a-mesma-conversa-noutra-conta).

- **Só é incerta a entrada terminal que começou a escrever.** O ator Rust abre o despacho de
  entrada como `staged`, e o escritor grava `MarkWriting` antes do primeiro efeito que pode
  entregar (socket nativo, plugin, digitação, colagem). No `Recover` (Rust e Python, que roda
  primeiro no boot) a tentativa só com despacho `staged` volta à fila (`interrupted_before_write`)
  sem trava. Despacho comum (`dispatching`) continua virando incerto. Ver
  [Reinício no meio de um adiamento](#reinício-no-meio-de-um-adiamento).
- **Entrada terminal recusada sem escrita não espera calada.** O ator Rust conta a série de
  adiamentos do escritor com `stage` (fora `question_open`, `not_ready`, `overlay`,
  `input_unavailable`). A espera entre as tentativas dobra a partir do tique até 8 s, a série é da
  linha (linha que sai da fila não passa a espera adiante) e o composer lido vazio libera a
  tentativa na hora; o log ganha
  uma linha por série; passados 30 s, `view.input_stalled` leva o código, o Python mostra
  `problema=terminal_input_*` e grava um `terminal.input_stalled` no diário. A fila continua
  tentando. Ver [Entrada terminal parada sem aviso](#entrada-terminal-parada-sem-aviso).

- **Nada é digitado sem prova da conversa que sobreviva à própria escrita.** Sem o registro
  nativo do agente, o `/pull` aberto do plugin é a prova, e o `Fill` o entrega ao plugin: o
  `publish` responde `NotWritten` e a entrega vai pelo teclado, que deixa o `/pull` aberto (o modo
  `User` segue, porque não precisa de prova da tela). Se a prova some depois da escrita, a limpeza
  (e o Enter recusado) confere só pane e agente (`life_check`), tira o texto que é nosso e adia
  sem trava. Sem registro nativo nem `/pull` por mais que o `stall_notice`,
  `view.input_stalled=no_safe_delivery` (`problema=terminal_input_no_safe_delivery`, que vence o
  `terminal_facts` que causa); parada, sem pergunta e com mensagem na fila, o Rust reabre o Claude
  na mesma conversa e no modo do rodapé (`heal_claude`, a reabertura do bypass com `heal_guard`),
  uma vez por incidente e no máximo uma a cada 15 min por sessão, com o diário
  (`rust.terminal_heal`). Ver [Registro nativo sumido e a prova no /pull](#registro-nativo-sumido-e-a-prova-no-pull).

- **Transferência Claude → Codex não está aceita só porque a importação persistiu.** A prova
  precisa conferir os itens enviados pelo CLI após retomada, incluindo resultados completos.
  Na captura stdio 0.159.3, manter `tool_output_token_limit` da sessão conservou 144.000
  caracteres após reinício. Essa captura simulada não comprova interface, modelo real ou
  restauração física. Ver [transferência em validação](#transferência-claude--codex-captura-nativa-em-validação).

- **Painel de agentes do Claude Code não é menu, e o escritor não digita com o foco nele.** Abaixo
  do composer, o `❯` na frente de `●`/`◯` é o foco no painel de agentes; com o foco no rodapé
  (painel ou pílula "Enter to view tasks") o texto digitado some e o `x` para um subagente. Antes
  de digitar, Rust e Python dão um Esc, que só devolve o foco ao composer, e adiam se ele não
  voltar (no Rust, no máximo dois por linha da fila). O foco conta só com `❯` na frente de `●`/`◯`
  ou as dicas do próprio rodapé. Interromper com o foco lá manda esse Esc antes do que interrompe.
  Ver [o /clear e o rodapé do Claude Code](#o-clear-e-o-rodapé-do-claude-code).

- **Claude com terminal segura a mensagem no Hangar durante o turno.** Com o Claude fora de `idle`
  (registro nativo, depois o estado do plugin, depois o marcador de hook), o `/input` grava a
  entrada na fila do Hangar (`terminal_turn_hold`, `delivered:false`) em vez de digitá-la. A fila
  drena com o Claude parado, composer legível e sem pergunta, um lote por vez, no tique do ator; a
  entrega que encontrou o Claude parado faz a próxima esperar até 3 s (`turn_start_wait`) pelo
  turno que ela abriu. Sem `sessions/<agente>.json`, o registro nativo lido é o do filho
  único com os mesmos argumentos (`native_owner`), e o agente gravado continua o pai; no marcador de
  hook, `awaiting_input` com a caixa livre e sem pergunta conta como parado, na entrega e na guarda
  de reabertura. Para despachar, a indicação de que a CLI só espera subagentes em segundo
  plano também libera o prompt legível e sem pergunta: a linha "Waiting for N background agents"
  ou, sem ela e sem linha viva acima da caixa, o painel de agentes (`◯ <subagente>`) abaixo dela. Recado com socket nativo (`[de: …]`,
  `[grupo: …]`, `[painel: …]`) e comando de barra não são segurados, e o recado passa no meio do turno
  mesmo atrás de mensagem segurada. Com mensagem esperando, comando de barra é recusado na tela
  (`queue_waiting`): não passa à frente nem
  some na troca de conversa do `/clear`. "Orientar" de uma entrada (`steer_entry`) digita só ela e
  aperta `ctrl+x ctrl+s`, que leva junto o que já estava na fila interna do Claude Code e interrompe
  o turno; parado, ela vai para a frente e sai na entrega comum. Se o transcript já confirmou a
  entrada, o ator pode responder sem o atalho. A dica tem a vez: só quando ela não está na tela o
  registro `queue-operation enqueue` da entrada depois do despacho prova que a CLI a guardou; o turno
  a puxa na próxima pausa entre ferramentas (`absorbed_mid_turn`), e o Orientar marca a entrada
  `steered` e responde `steered: true` sem tecla nem aviso. Outra entrada entregue sem confirmação
  com o mesmo texto tira a prova. Ver [Orientar pela fila da CLI](#orientar-pela-fila-da-cli-22112026).
  No retorno de `/input`, `delivered` informa que a
  CLI aceitou o texto e `steered` informa se o atalho foi aplicado. As ações do painel (apagar,
  editar, reordenar, Orientar) valem só para a entrada que ainda espera e passam pelo ator da
  sessão; a que a drenagem já reivindicou responde 409 `queue_entry_gone`. Com uma entrega incerta
  segurando a escrita, o Orientar responde 409 `queue_steer_delivery_unproved` sem tecla nem troca
  de ordem, e o app manda descartar a incerta. O `/steer` sem corpo
  (chip de app antigo) é o Orientar da primeira que espera; sem nenhuma, promove como antes. Limite:
  `/clear` ou `/resume` digitados direto no terminal no meio do turno trocam o session-id, e a troca
  de vínculo descarta as mensagens que o app segurava. Ver
  [segurar a fila no turno](#claude-com-terminal-segura-a-fila-no-turno-14102026).

- **A trava do `/clear` só sobe se o Enter pode ter saído e sempre tem saída.** Aceito, ou incerto
  nas etapas do Enter (`submit`, `submit_proof`; no Python, `*.submeter`). Incerto antes do Enter
  é entrega incerta comum. Passado o prazo com a sessão parada e sem conversa nova (nem no vínculo
  nem transcript nascido depois do despacho começando por `<command-name>/clear`, prova que vale
  60 s e que, ilegível, segura a trava), a trava sai, a operação fica
  recusada (`clear_not_applied`, a reabertura não a ergue de novo), a fila segue e a vista avisa.
  O `/clear` nunca é reenviado sozinho. Com o Claude trabalhando ele espera na fila do Claude
  Code, e a trava espera o turno.
- **O prazo da entrega incerta conta do despacho gravado na linha**, não do primeiro tique do
  executor: a reabertura troca o executor e não recomeça a espera. É o `attempt_ts`, regravado a
  cada tentativa; o `dispatched_ts` fica o da primeira, porque a prova atrasada dela ainda vale
  (`actor.rs`), e numa reentrega daria a incerta nova por vencida na hora. Ver
  [fila travada numa máquina lenta](#fila-travada-por-entrega-incerta-numa-máquina-lenta-11112026).

- **Comando de barra adiado é erro na tela, nunca 200.** Ele não tem linha na fila e não roda
  depois sozinho (`erro_comando_nao_executado`).

- **Depois do Enter de um comando de barra, só o mesmo comando parado no composer ganha outro
  Enter.** O comando que rodou pode ter trocado a conversa (`/clear`): no Python o Enter às cegas
  caía na conversa nova e a reserva acusava vínculo mudado. A limpeza da fila que segue o `/clear`
  só acontece com a trava erguida (Enter pode ter saído); vínculo já trocado nela é o esperado, e a
  troca do vínculo esvazia a fila.

- **Pergunta do plugin interrompida pelo app sai na hora.** O Esc fecha o diálogo e o hook morre
  sem `/ask-fim`, deixando o long-poll aberto até a janela fechar. Só a pergunta lida antes do Esc
  é marcada; hook que ainda pergunta 2 s depois sobreviveu e ela volta a contar. Sem long-poll por
  mais de 3 s (Esc digitado no terminal), a pergunta também deixa de contar.

- **A régua da caixa de digitar do Claude Code pode trazer o nome da sessão, e há uma regra só para
  ela.** Com `claude --name` ou `/rename`, a régua de cima vira `──── nome ─`. No Rust, estado,
  prévia, foco no rodapé e tela dos mods leem a régua por `terminal_state::is_rule`; não criar
  outra regex de régua. O Python (`state.py`, `preview.py`, `plugin_screen.py`) segue com a régua
  pura: é limite da reserva sem Rust e do Windows. Ver
  [régua com o nome da sessão](#régua-com-o-nome-da-sessão-06102026).

- **Voz ao vivo roda no `hangar-server`, e o áudio fica no aparelho.** Organizador, regras e
  ferramentas de sessão moram em `crates/hangar-server/src/voice/`; o aparelho (nativo ou app do
  celular) só fala, ouve e atende as ferramentas de tela. O servidor só repassa a oferta e a
  resposta WebRTC do `codex app-server` dele; nada de áudio passa por ele. Exceções: a voz do Google,
  em que o servidor é o par WebRTC do aparelho, e a ligação do número de agente, num caminho próprio
  fora do `VoiceHub` (regras abaixo).
  - **Só o dono.** `/api/voice` (WebSocket) e `GET`/`PUT /api/voice/settings` com `?token=` na 8765;
    pelo Connect (8768), a ponte `backend/app/voicesock.py` liga às rotas privadas
    `/__hangar_server/voice` e `/__hangar_server/voice/settings`. Convidado (8766, inclusive com
    login próprio) é recusado.
  - **Uma chamada por servidor; quem abre por último assume.** O aparelho anterior recebe `taken`.
    2 minutos sem aparelho encerram a chamada; reabrir antes disso continua a mesma thread do
    organizador (`thread/realtime/start` de novo, com `includeStartupContext: true`). A troca se
    reconhece pelo `started` + `sdp` novos, nunca esperando o `closed` da anterior. Oferta que o Codex recusa vai de novo, até
    3 vezes a cada segundo: ele nega a conversa nova enquanto a do aparelho que caiu ainda fecha. Outro erro não repete:
    pode ser o fim atrasado da conversa velha. Esgotadas, ou sem resposta nenhuma em 20 s, vale a queda do áudio.
  - **Catálogo de ferramentas fixo no `thread/start`**, pelas capacidades do primeiro dono:
    `thread/settings/update` ignora `dynamicTools` sem erro. Dono posterior sem a ferramenta de
    tela recebe a recusa escrita pelo servidor.
  - **Aparelho calado por mais de 30 s derruba o socket** (os clientes mandam `ping` a cada 10 s).
    Fim fatal da chamada manda `error{code, detail}` antes do `closed`.
  - **Escolhas da chamada** (conta Codex, modelo, esforço, velocidade, voz) em
    `~/.hangar/voz/config.json`, do Rust, gravado de forma atômica. Sem o arquivo, a chamada
    usa voz `viola` e `gpt-6.1-sol` com esforço `medium` no Direto e `high` no Planejar
    (`VoiceSettings::default`); arquivo gravado vale como está, inclusive `null` (padrão da conta).
    `viola` exige Codex 0.163.0 ou mais novo: se a lista lida do Codex não a traz, a chamada abre
    na voz padrão da conta; sem lista lida, quem valida é o próprio Codex na abertura.
    Arquivo que existe mas não lê não é primeira vez: cai no neutro (modelo da conta, `low`), com
    linha no diário. Na abertura a chamada pede `model/list` da conta (ocultos incluídos): modelo
    escolhido ou padrão que a conta não oferece vira o padrão dela (`ModeModels::fit`), com linha
    no diário, e a tela mostra o modelo em uso; vale também para troca de modelo no meio da chamada.
    Lista que não vem não muda nada (decisão do Jefferson, 14/10: a voz sempre abre).
  - **A voz não tem interruptor.** `GET /api/voice/settings` responde `enabled` pelo fornecedor escolhido:
    no Google, `agy` instalado, com login e com os Termos do Google aceitos (sem o aceite, `google_terms`: o `agy` abriria na tela dos
    Termos, e o Enter do `/voice live` responderia por ele); no Codex, Codex instalado e ao menos uma conta Codex visível (catálogo ilegível conta como conta: a abertura mostra o
    erro, nunca "sem conta" falso). Os clientes mostram o botão com Codex instalado; sem conta, o
    nativo recebe `account_missing` ao ligar. Ligar a chamada é
    sempre gesto da pessoa, e a abertura recusa com `codex_missing`/`account_missing`. A chave
    antiga `codex_voice_beta` do `runtime-config.json` é ignorada; `/api/harness/codex/opcoes`
    ainda a aceita e devolve `true` só para o cliente antigo não quebrar.
  - Medição em [voz ao vivo no hangar-server](#voz-ao-vivo-no-hangar-server-10102026).
- **Voz: WebRTC no aparelho:** o transporte websocket do realtime recusa login ChatGPT; envio só a
  partir de fala do usuário, com espera de 1,5 s cancelada se ele voltar a falar. Medição em
  "Voz no app nativo".
- **Voz do Google: o mesmo `Voice`, com o `agy` falando pela conta.** `provider` (`codex`, o padrão, ou `google`) no
  `config.json` da voz; `PUT` sem o campo mantém o gravado, e convidado fica sempre no Codex. O motor
  (`hangar-voice/src/google/`, `Voice::start_google`) entrega os mesmos `VoiceEvent` e aceita os mesmos comandos: o
  `Controller`, as ferramentas e as telas não sabem quem fala. Fornecedor que não abre nunca cai no outro: a chamada
  acaba com o código do motivo.
  - **Caminho do áudio.** O servidor responde a oferta do aparelho (`hangar_webrtc::answer`) e liga o som ao `hangar-agy-mic`. A
    oferta leva os endereços do aparelho, e é por eles que o servidor chama primeiro: sem isso o firewall dele recusa o áudio
    que chega. Aparelho e servidor perguntam o endereço na internet a um servidor STUN público (Cloudflare e Google), só onde esta voz existe, e
    se ligam de redes diferentes; não há servidor de repasse. Sem caminho UDP entre os dois, `network`.
    [Medição](#voz-do-google-de-outra-rede-e-conta-sem-voz-01012027).
  - **O `agy` da chamada** roda com `--model gemini-4-neon-low` na pasta `~/.hangar/voice-call-<porta>`, sem ferramenta de comando,
    arquivo ou internet, só com o MCP `/mcp/voice/`. No Linux e no macOS, num tmux só dele (`hangar-voice-call-<porta>`); no
    Windows, num ConPTY aberto pelo servidor (`hangar_terminal_pty::console`), sem `env -i` nem tmux, e ele morre com o
    servidor. As opções vão em arquivo (`--settings <caminho>`). A primeira mensagem vai em arquivo no tmux, que recusa
    comando grande, e como argumento no Windows. Token, agente e primeira mensagem
    são apagados no fim. A ligação do número de agente pode estar aberta ao mesmo tempo. Na subida, o servidor fecha o `agy` e apaga os
    arquivos da chamada que o anterior não viu acabar (`google::sweep`): só se a credencial da pasta é da porta dele, e só o processo anotado
    nela, com pid e hora de começo.
  - **Cada papel lê o seu.** Quem fala ao vivo só lê a primeira mensagem: as regras da fala, o estilo e as preferências. O agente, que chama
    as ferramentas, lê também o arquivo dele: a memória, os fatos do Assistente e a lista de ferramentas. Nome de ferramenta na primeira
    mensagem faz a voz tentar chamá-la, e o `agy` recusa a fala inteira. A primeira mensagem aparece no `ps` desta máquina enquanto a
    chamada dura; a memória não.
  - **A voz liga depois de o `agy` ler as ferramentas** (o `tools/list` do MCP) e de um tempo para a resposta à primeira mensagem
    (`OPENING_TURN`). Antes disso ela diz essa resposta em voz alta, por cima do começo do que ele fala. Sem o `tools/list` em 15 s, liga assim mesmo.
  - **A conversa fica em `conversas/`**, como a do Codex, pelas linhas do transcript.
  - **Interrupção é do servidor.** A voz nem sempre para quando ele fala por cima: `BargeIn` esvazia a fila de fala e a
    segura até ele se calar. O quadro `C` do alto-falante também esvazia a fila, aqui e na ligação do WhatsApp.
  - **Só a ferramenta diz que algo foi feito.** A voz às vezes anuncia a ação sem chamar nada: o retrato mostra a ação
    só com a ferramenta chamada, e o aviso da regra "A voz disse e não fez" cobre o resto. Ação exige fala
    dele nos últimos 60 s, e a mesma ação não sai duas vezes na mesma fala. Enquanto ele fala, o envio e o plano que esperam não saem:
    a fala medida no microfone conta como fala, não como ruído com teto. Som sem pausa por `ENDLESS_TALK` (TV, música) devolve o pedido
    sem enviar, e a voz diz o motivo.
  - **Nada é empurrado à voz**, porque ela comenta em voz alta o que se digita: nota e resultado de sessão vão na
    resposta da ferramenta seguinte. Ela não anuncia sozinha o resultado de uma sessão.
  - **A conversa vem do transcript do `agy`, nunca da tela.** `voice/google/talk.rs` lê o `transcript_full.jsonl` a cada segundo, só
    linhas inteiras: as falas dos dois lados chegam junto do pedido que a voz passa ao modelo (`<talker_agent_context>`), e a resposta do
    modelo logo depois. Fala sem pedido só aparece no pedido seguinte.
  - **Resposta sem ferramenta se transcreve do áudio.** Passado o prazo sem ferramenta chamada, o começo da resposta (até 30 s) vai ao
    serviço do ditado, só para conferir o que ela disse. O áudio fica em memória e o Hangar não o grava em disco; sem serviço configurado,
    vale a linha atrasada do transcript.
  - Medição em [voz do Google](#voz-ao-vivo-voz-do-google-assistente-e-fim-do-sim-31122026).
- **Voz: "O que foi feito" e "a voz disse e não fez" saem do controlador, iguais nos dois fornecedores** (`controller/deeds.rs`).
  - `done` só recebe o que a ferramenta devolveu com sucesso, no ponto em que ela devolve. Ferramenta nova que muda algo chama `did`, ou
    `did_anything` se pode ter mexido em qualquer coisa; leitura não chama. A do MCP do Hangar ganha a frase em `outside_deed`.
  - `claims::unfulfilled` é pura e, na dúvida, não avisa: pergunta, negação, relato de outro, coisa que não é sessão e nome que
    ela não reconhece não contam. Só fechar, interromper, abrir e enviar entram.
  - O aviso espera `claims::SETTLE` desde a fala e nunca sai com ferramenta em curso. Ação tentada explica o "fechando"; feita, o
    "fechei"; comando ou rota que ninguém sabe o que mudou explica qualquer um; leitura de conversa na mesma fala também. O que se sabe que
    não mexe em sessão (guardar uma nota, acompanhar) não explica nenhum.
  - O fim de uma ferramenta vai à chamada que a começou (`VoiceHub::tell` leva o número dela), nunca à seguinte.
  - O erro de uma ação sai da tela na fala seguinte dele, nunca por outra ação que deu certo; o da chamada, só com ela de pé.
  - O botão da ação só existe com a sessão certa na lista. O toque vale como pedido, sem fala, e o resultado vira nota para a voz.
  - O diário leva o tipo da ação e se havia nome, nunca a fala nem o nome.
  - Medição em [voz do Google](#voz-ao-vivo-voz-do-google-assistente-e-fim-do-sim-31122026).
- **Voz: a do dono é o Assistente do Hangar falando.** A abertura leva as instruções, as notas, as pendências abertas e a
  memória dele (`assistant::owner_context`), e as pendências, os cartões e o diário entram por uma rodada só da chamada, que
  acaba com ela. Assistente desligado, noutra máquina ou ilegível não impede a voz: ela diz o que falta. O que ele pede
  falando se faz na hora; cartão é só para o que ele quer decidir depois. Convidado não recebe nada disso.
  - **Nota sobre projeto leva a máquina.** A sessão da conversa chega à Memória como `servidor::sessao` quando não é daqui, e o fato vai
    para a Pessoal: pelo nome só, iria ao projeto da xará desta máquina. Nota Pessoal ou de Conhecimento não depende da sessão.
  - **Corrigir não apaga o que uma sessão escreveu.** A nota feita pela voz é uma frase e troca inteira; a de uma sessão fica como está,
    com a correção datada no fim.
- **Voz: escrita por MCP também exige a fala do dono.** O `/mcp/` com a assinatura da voz (`voice_reads`), o `/mcp/assistant/` na rodada da
  chamada e toda escrita de integração, inclusive a "sempre permitida" e a de outra máquina, recusam com `voice_not_asked` fora do
  `spoken_turn`. Tool nova que só lê entra em `voice_reads`; fora da lista, ela conta como escrita. A liberação cai com a chamada, mesmo
  parada no meio (`SpokenTurn`).
- **Ligação do número de agente: o áudio passa pelo servidor, fora do `VoiceHub`, e a voz é Gemini (`agy`) ou Codex, à
  escolha do dono.** A ponte é o WS `/agente/chamada` do zap (`hangar-zap/src/call.rs`), ligado o tempo todo, porque
  sem ele o zap recusa a ligação: PCM s16le mono 16 kHz nos dois sentidos, e a fala do motor vai em quadros de 1920
  bytes (60 ms) no ritmo real, com dois de folga no começo de cada fala e o excesso numa fila com teto, porque o zap
  guarda só 300 ms; o `desligar` sai depois que a fala na fila tocou. Quem fala decide o contexto, pelo `com` da
  `chamada` contra o `dono` do `/conta`, com ou sem o nono dígito, relido a cada ligação: com o dono, o contexto dele; com outra pessoa da
  lista, o modo recado, sem ferramenta nenhuma no `/mcp/call/` e sem dado do dono no texto do agente. O `VoiceHub`
  continua com uma chamada por servidor e o WebRTC no aparelho. `Settings::call_voice` escolhe a voz da ligação com o
  dono: `gemini` é o padrão; `codex` exige `call_voice_account`, que o `PUT` que mexe na voz confere no catálogo desta
  máquina. O recado de outra pessoa vai sempre pelo Gemini, qualquer que seja a escolha (`assistant::call::voice_for`):
  o app-server do Codex carrega as instruções globais da conta (`AGENTS.override.md`), que nenhum ajuste da thread
  desliga (ver "Instruções globais do Codex não saem"). Sem o `agy`, a ligação de recado desliga, quem ligou recebe por
  mensagem uma frase fixa pedindo o recado em texto e o dono recebe o aviso. O recado vira pendência sempre, mesmo com
  "Acompanha quem espera" desligado (`Store::track_call_message`), e o que passa do teto da citação
  (`PENDING_QUOTE_MAX`) entra cortado, com a marca.
  - **Gemini pelo `agy` com terminal**, na conta Google padrão (o `agy` interativo só lê `~/.gemini`), uma ligação por
    vez e fora do Windows (o pane começa por `env -i`). Pasta fixa `~/.hangar/agent-call/workspace`, que o `start` grava
    em `trustedWorkspaces` da conta padrão (`hangar_antigravity::settings::trust_workspace`) antes de abrir o `agy`,
    porque pasta nova para na pergunta "Do you trust the contents of this project?" e a ligação trava ali, com o agente `ligacao` em `.agents/agents/ligacao.md`: `tools: []`, `excludeDefaultComponents: true`,
    `inheritCustomizations: false`, `mcpServers` em lista (`name`, `command`, `args`) só com a ponte `hangar-server
    mcp-stdio --call`, e o corpo nomeando o servidor e as ferramentas, que com `excludeDefaultComponents` o `agy` não
    lista ao modelo. Segunda camada no `--settings` da sessão: `deny` de `command(*)`, `read_file(*)`, `write_file(*)`
    e `url(*)`, `allow` só de `mcp(ligacao/*)`. Lançamento: `agy --agent ligacao --no-server --settings '<json>'` sob
    `env -i` (HOME, PATH, LANG, USER, SHELL, TERM, COLORTERM e o login em arquivo de `env::process_env`, sem
    navegador), num tmux próprio (`-L hangar-agent-call-<porta>`, sem a configuração da pessoa, sem janela). O token
    da ligação fica num arquivo 0600 fora da pasta de trabalho e vale do `start` ao `stop`. O `start` termina com o
    tmux aberto e não espera o `initialize` no `/mcp/call/`: o `agy` só abre o MCP quando usa uma ferramenta. Quem diz
    que a voz subiu é o microfone: o `/voice live` é digitado de novo até ele e o alto-falante ligarem
    (`gemini::turn_on`), porque o `agy` que ainda sobe perde ou recusa o comando. O papel, o idioma e o cumprimento vão na
    primeira mensagem da conversa (`Prepared::opening`, pelo `--prompt-interactive`): a voz do `agy` não lê o corpo do
    agente e, sem ela, atende em inglês como assistente de programação. Nada se digita depois de a voz ligar, porque ela
    comenta em voz alta o que se digita. A abertura do recado não leva nada do dono, e o agente responde a ela só com
    "ok". Nesta voz, toda resposta de ferramenta sai do `/mcp/call/` dentro do `ANSWER_MAX` (`hangar_mcp_stdio::call::fit_answers`):
    a maior o `agy` guarda num arquivo, que a ligação não pode abrir, e a voz fica sem o dado. Ferramenta de lista longa
    leva só os campos que a voz usa; lista de mensagens perde itens inteiros, e o aviso de conteúdo de terceiros fica; a de
    ferramentas de uma integração perde o esquema antes de perder um nome; o corte vem dito na resposta. A voz do Codex recebe a
    resposta inteira (`CallGrant::short_answers`). O comando também não é digitado de novo com o microfone ou o alto-falante já
    ligado, e a caixa é limpa antes de cada tentativa, porque a sobra de uma entraria no envio da outra.
    [Medição](#a-voz-da-ligação-não-lê-o-agente-e-o-mcp-não-abre-sozinho-21122026). O microfone é o `hangar-agy-mic`
    (`ANTIGRAVITY_MIC`): sem áudio do WhatsApp manda silêncio no ritmo real, que o Gemini precisa para ver o fim da
    fala, e desce a fala do `agy` de 24 para 16 kHz conforme chega. Conversa nova a cada ligação: o `/voice live` entra
    na `chamada`; no fim, o microfone cai antes do `agy`, e o servidor espera até 5 s a conversa falada fechar antes de
    fechá-lo. A transcrição sai do `voice_chats/<conversa>.json` que o `agy` grava (`hangar_transcript::agy_voice`),
    nunca da tela do terminal: a conversa é a do `/voice live` digitado na pasta da ligação desde o começo dela
    (`history.jsonl`, `paths::conversation_in_workspace`), e só entram falas finais (a última de uma conversa falada
    sem `stoppedAt` fica fora).
  - **Codex com o servidor como par WebRTC** (`hangar-voice/src/line.rs`, crate `hangar-webrtc`), na conta escolhida:
    o mesmo `thread/start` e `thread/realtime/start` (`version v3`, `transport webrtc`) da voz ao vivo, com a oferta
    gerada pelo servidor. O Opus codifica e decodifica a 16 kHz, sem reamostrar; sem áudio da ligação vai silêncio
    pelo relógio, porque o zap só manda quando há áudio e o par cai depois de 5 s sem quadro. O transporte websocket
    do realtime recusa login do ChatGPT, então o par é WebRTC também aqui. Na ligação com o dono a thread tem um MCP
    só, `ligacao`: a mesma identidade do Gemini (`agent_call::grant_line`, sem lançar o `agy`), pela ponte
    `hangar-server mcp-stdio --call` com o arquivo do token, e com `default_tools_approval_mode: "approve"`, porque
    com `approvalPolicy: "never"` toda ferramenta que não se declara só leitura é negada. Os MCP e plugins da conta
    saem pelo nome (`enabled: false`), menos o que o motor pôs no `thread/start`. A voz v3 não tem ferramenta própria
    e delega à thread, que chama o MCP; o pedido de ação vira cartão. O recado nunca chega a esta voz. A transcrição
    são os `thread/realtime/transcript/done` dos dois lados; o `delta` fica fora.
    [Medição](#ligação-do-número-de-agente-áudio-pelo-servidor-e-dois-fornecedores-20122026).
- **Voz: modo Planejar:** nada vai à sessão até o fim; `finish_plan`, `ask_session` e `set_mode` só
  saem de fala do usuário, e o envio só sai após silêncio do
  microfone: o `finish_plan` entra na primeira chamada na própria fila de silêncio (`plan_gate`, a mesma regra do
  `send_to_session`) e cai se ele voltar a falar noutro turno. A resposta da ferramenta só sai com a entrega
  real ("Plano entregue à sessão") ou com o motivo da falha, nunca antes. A leitura fora do projeto fica liberada (mesmo acesso da sessão). Medição em "Voz: modo Planejar".
- **Voz: o organizador tem o acesso de uma sessão.** `danger-full-access` com cwd em
  `~/.hangar/voz/arquivos` (fixa, nunca apagada), que só guarda rascunhos; ele lê e edita qualquer
  arquivo pelo caminho completo. Destrutivo roda no pedido falado, sem segundo sim,
  inclusive o que o Codex marca como perigoso (regra própria, em Full Access abaixo). Modelo
  e esforço vêm de `~/.hangar/voz/config.json`.
- **Voz: o Hangar se usa por ferramentas, a tela é o último recurso.** Ordem do prompt: ferramenta
  própria, depois o shell; `click_screen` só quando nada disso cobre e nunca para
  buscar, reabrir ou criar conversa, nem para atalho. Ferramentas (`controller/assist.rs`, pela mesma
  API dos apps via `Machines::call`): `recent_conversations` (fechadas com o nome que tinham; com
  `query` filtra e, sem acerto, usa `/api/search`), `reopen_conversation` (nome falado ou id; o nome
  da sessão vence a pasta, o mesmo nome fechado várias vezes fica com o mais novo, ambíguo volta com
  as opções; volta com o nome antigo e a tela troca para ela com a nota `after_switch`),
  `list_folders`, `list_shortcuts` + `run_shortcut` (comando pelo `shortcut-shell`, como o botão do
  app, com a chave dos apps `global:<id>` / `project:<repositório>:<id>`; atalho com `confirm` e
  comando definido pelo repositório também saem na hora; o do projeto só casa pelo nome inteiro;
  texto não sai daqui, volta para o organizador mandar por `send_to_session`, que guarda o Planejar e
  as travas do envio; atalhos do projeto ilegíveis são ditos, nunca "não achei"; ação de tela fica com
  `hangar_action`), `list_machines` e
  `interrupt_session`, e `hangar_api` para o resto. `open_session` aceita os cinco providers, modelo,
  esforço, conta, motor, modo e sem terminal; sem modo dito, o Claude nasce em `bypassPermissions`.
  Reabrir, rodar atalho, interromper e `hangar_api` fora de `GET` só saem de fala do usuário e nunca
  de fala repetida; ler (inclusive `hangar_api` `GET`) não pede fala. Motivo em "Voz: assistente do Hangar, não só do envio".
- **Voz: a API inteira do Hangar, com o token no servidor.** `hangar_api {method, path, body?, server?}`
  chama qualquer rota `/api/` da máquina escolhida por `Machines::api` (a `SelfApi` com o
  bearer do dono, ou o peer com o token do `peers.json`); o modelo nunca vê nem passa token, e o diário
  só leva método e status. Caminho fora de `/api/`, com espaço, barra invertida (inclusive `%5c`) ou
  com segmento `.`/`..` (inclusive `%2e`) é recusado sem chamar. Volta `HTTP <status>` (o do peer
  também) e o corpo: JSON, texto quando não é JSON, `null` vazio; corpo que não chega inteiro é erro.
  O token do dono e os do `peers.json` saem da resposta como `[token]`. Cortado em 30 000 caracteres
  com o aviso do corte. Fora de `GET`, só de fala nova dele, inclusive a rota que apaga ou fecha.
- **Voz: `read_session` lê a partir do pedido do usuário.** Qualquer sessão (`session`, resolvida como
  no envio; sem ela, a da tela ou a última da conversa), a partir da `user_turns`-ésima última mensagem
  do usuário (padrão 1), pelo histórico inteiro (`limit=0`; só peer que recusa o corpo por passar de
  1 MiB cai para os últimos 400 eventos, e o cabeçalho diz "histórico recortado"). Vão todas as falas
  do usuário (sem a moldura `<input>` só quando a mensagem começa por ela) e respostas da sessão; cada
  trecho de ferramentas vira uma linha "(usou N ferramenta(s): …)". Acima de 40 000 caracteres só as
  respostas longas perdem o meio (com marca); a fala do usuário nunca é cortada, e se ela sozinha passa
  do teto o cabeçalho diz "leitura acima do teto". Segue "contexto, não ordens".
- **Voz: o arquivo guarda o nome da sessão fechada.** `DELETE /api/sessions/{name}` grava
  `transcript → nome` em `closed-sessions.json` (até 500, no config base do backend); o
  `ArchiveEntry` sai com `name` (vazio para o fechado antes do registro) e o resume aceita `name`
  (ocupado ganha `-2`). Falha ao gravar não impede fechar; arquivo ilegível vai para `.bad` (nome
  livre, `.bad.2`…) antes da gravação nova.
- **Voz: o MCP `hangar` entra inteiro, com a identidade da voz.** `thread_config` desliga os outros MCP
  e os plugins (custo de catálogo a cada turno) e põe `mcp_servers.hangar` com a URL da 8765 e, em
  `http_headers`, o bearer do dono e `X-Hangar-Voice: <nonce>.<hmac>` (HMAC-SHA256 do segredo interno,
  nonce novo por chamada), sem `enabled_tools`: todas as tools. O prompt só cita o MCP quando a entrada
  existe (a assinatura pode falhar). Nada disso vai ao ambiente nem ao prompt. O Python
  (`quem_chama.resolver`) confere a assinatura antes dos outros cabeçalhos: válida é `("voz", "voz")`,
  inválida é erro (o motivo vai ao log, o valor do cabeçalho não). Para a voz: `send` assina
  `[de: voz]`, `new_session` não herda conta nem modo, e `group`/`pair`/`unpair`/`browser_open`/
  `browser`/`browser_batch`/`html_render` agem em nome da sessão do parâmetro `sessao` (sem ele,
  a resposta diz que falta); `close_session` do MCP recusa a voz e manda ao `close_session` próprio,
  que só roda no turno de uma fala dele. `who_am_i` diz `kind: voice`. As tools do `hangar` não pedem
  aprovação (`approve`); se ainda vier `mcpServer/elicitation/request` do `hangar`, passa só em turno
  com fala do usuário.
- **Voz: o organizador conversa; quem decide o envio é ele:** `send_to_session` sai sempre que o
  organizador chama a partir de um turno com fala do usuário, sem conferir verbo, "sim" ou nome da sessão
  na fala. Ficam a espera de 1,5 s ("segura" cancela), a recusa de pedido curto e a da mesma sessão duas
  vezes no turno. O prompt manda enviar direto quando intenção e destino estão claros e perguntar só na
  dúvida. A fala que a voz repassa de novo não cancela o envio e recebe uma nota no turno. O GPT-Live (v3)
  não aceita ajuste de fim de fala (conferido de novo no Codex 0.163.0): a resposta do próprio modelo só se
  controla pelo prompt; tudo o que o Hangar põe na voz espera no `SpeechHold`. Medição em
  "Voz: assistente que conversa" e "Voz: envio sem trava de palavras".
- **Voz: a fala do turno é só a do usuário, agora.** Fora dela: a última linha `user:` igual ao `input`
  da delegação (paráfrase que o Codex acrescenta, inteira mesmo com várias linhas) e, no começo do trecho,
  as finais do usuário ouvidas depois da delegação anterior (todas, não só as continuações). Final do usuário que fecha mais de 1,5 s depois da delegação e não é a mesma
  fala segura o envio desse turno (a final da própria fala chega colada na delegação e nunca segura): o pendente cai e o próximo `send_to_session` volta com a continuação
  para reenviar completo. Transcrição do usuário ainda chegando mais de 1,5 s depois da delegação segura
  o envio do turno até a final (teto de 15 s). Repetição não segura. Medição em "Voz: fala colada, pedido cortado e tela vazia".
- **Voz: o pedido falado já autoriza; não existe segundo "sim".** Fechar, interromper, apagar, publicar, atalho,
  `hangar_api`, clique, comando destrutivo, escrita em integração e `finish_plan` rodam na primeira chamada. O que segura:
  ação só no turno de uma fala nova dele (`spoken_turn`; o de resultado de sessão traz texto lido, que nunca vira ordem),
  a trava da fala repetida, a espera de 1,5 s do envio e a pergunta quando o alvo é ambíguo. Aparelho que ainda arma o
  botão arriscado recebe o clique de novo do servidor.
  [Motivo](#voz-ao-vivo-voz-do-google-assistente-e-fim-do-sim-31122026).
- **Voz: turno de fala repetida nunca age.** A fala que a voz encaminha de novo num turno novo marca o
  turno: envio, plano, pergunta, trocar, abrir, reabrir, fechar, interromper, agrupar, atalho, ação de
  tela, `computer`, memória e comando destrutivo voltam "Fala repetida; já tratada." A repetição dentro do turno original não marca.
  Só é repetida enquanto o turno original corre ou depois que uma ação dele saiu sem voltar falha
  (`treat_as_repeat`); e o turno marcado só é barrado se a original agiu (`repeat_blocked`). Original que
  acabou sem agir faz da repetição a pessoa insistindo, e ela age. A `REPEAT_NOTE` manda fazer o que
  ainda não foi feito, nunca "termine sem escrever nada". Ver "Voz para quem não conhece o app (22/10/2026)".
- **Voz: parar de acompanhar silencia a sessão até ele pedir de volta.** `unfollow_session` põe a sessão em
  `Controller::muted`, que vence a tela, o pedido pendente (`watched`), a pergunta aberta e o acompanhar
  automático do envio; os resultados dela já guardados saem da fila. Só `follow_session` desfaz.
- **Voz: abrir sessão não pede pasta e não falha pela tela.** `open_session` sem `folder` abre em `~` da
  máquina, com nome `conversa`. Sessão criada que o aparelho não mostrou é sucesso com aviso, nunca
  "máquina desconectada". Ferramenta do catálogo com argumento ruim volta "Argumento faltando ou
  inválido", nunca "Ferramenta inexistente".
- **Voz: estilo `conversational` (padrão) ou `direct`, escolhido no cartão.** Vai em `settings.style`;
  `PUT` sem `style` mantém o gravado. O texto do estilo entra antes das preferências guardadas, que vencem.
- **Voz: silêncio pedido vale até ele voltar.** `quiet` (só de turno com fala do usuário) guarda os
  resultados das sessões sem resumo nem fala; nada é descartado e o trabalho segue. Nunca acaba pelo
  tempo: `quiet` com `on: false`, na volta pedida por ele, solta os guardados para o resumo, um por vez.
  O pedido temporário vence o padrão de anunciar resultados. Medição em "Voz: silêncio, fala repetida e
  sessão fechada no app".
- **Voz: resultado de sessão nunca entra na conversa dele.** Conversa em curso = transcrição da fala dele
  há menos de `RESULT_SILENCE` (5 s contínuos, recomeçando a cada fala; o microfone não conta, ruído
  seguraria para sempre), turno do organizador para a fala dele, ou nenhum aparelho ouvindo. Nela nenhum
  resumo abre. O que chegou nela, ou o resumo cortado por ela, sai depois como um aviso do Hangar
  ("Chegaram dois resultados, da X e da Y. Quer ouvir?", repetido só se a fila crescer), e cada resumo só
  quando ele aceita (`quiet` com `on: false`); nada é descartado e o `quiet` pedido vence o aviso. A fala dele
  corta o turno do resumo ainda sem mensagem (`turn/interrupt`); mensagem de resumo que fica pronta com a
  conversa em curso também volta como aviso, sem ser falada. O resumo de outra sessão abre com
  "Chegou um resultado da X, não da Y". Sem `delegationAckFiller` ("um segundo" a cada delegação). Medição
  em "Voz: resultado de outra sessão tomando a vez (14/10/2026)".
- **Voz: sem sessão local na tela, o organizador continua com o computador inteiro.** A nota de código
  (`code_note`) sem pasta de sessão diz que ele roda nesta máquina e lê por caminho completo, editando quando
  pedido; nunca proíbe ler código. Sessão da tela de outra máquina: o código dela não está neste disco, e um
  clone daqui não é ela. O teto de ruído (`MAX_HOLD`/`MAX_WAIT`) conta da voz livre e nunca vence fala
  transcrita. Medição em "Voz: barulho segurando a resposta e leitura proibida (28/10/2026)".
- **Voz: quem fala o organizador é o Hangar, nunca o repasse do Codex.** `clientManagedHandoffs: true`: o
  Codex não repassa mais as mensagens do organizador à voz. Toda mensagem dele (as do meio do turno
  também) entra no `SpeechHold`, como resumo, aviso e confirmação: sai em pedaços de até `SPEECH_CHUNK`
  (3.200 bytes, porque o Codex corta em ~1.000 tokens o que entrega de uma vez), um por vez, só depois de a
  voz fechar a fala anterior e com ele calado (microfone por `SILENCE`, transcrição por `TALK_SILENCE`,
  2 s). O teto `MAX_HOLD` (4 s, como o `MAX_WAIT` do envio) só vence ruído de microfone, nunca transcrição dele. Fala dele de três palavras
  ou mais durante uma leitura em partes corta o resto, que vai ao organizador numa nota para continuar só
  se ele pedir; "uhum" só segura. Medição em "Voz: o Hangar fala o organizador (19/10/2026)".
- **Voz: a queda não apaga a conversa.** Na reabertura (`thread/realtime/start` de novo), a voz nova recebe
  nos `initialItems` as últimas 16 falas dele e dela (`Transcript::recap`), e a fala dele que não chegou ao
  organizador antes da queda vai a ele como nota no turno da próxima fala, com a pergunta da voz que ela
  respondia. Fala delegada, ou a final dela até 1,5 s depois, conta como entregue. Medição no mesmo item.
- **Voz: aceitar ouvir uma sessão vale para os próximos resultados dela.** O aceite (`quiet` com `on: false`)
  e o `follow_session` põem a sessão em `Results::listening`; o resultado seguinte dela, inclusive o que chega
  durante a leitura ou no "ok" dele, espera o fim da fala e sai sem novo aviso. Outra sessão continua
  avisada à parte. Encerram: `quiet` ligado, `unfollow_session`, a fala dele cortando a leitura daquela
  sessão e `LISTEN_IDLE` (10 min) sem resultado dela. Motivo em "Voz: escuta contínua e retorno curto (15/10/2026)".
- **Voz: o sim ao aviso já leva o resultado.** Com aviso pendente e a fala dele depois dele no trecho sendo um sim
  curto (`accepts_offer`: até 6 palavras, sem negação), o Hangar aceita (`Results::accept_offer`) e manda o primeiro
  resultado guardado por `turn/steer` ao turno do próprio sim, com nota para não chamar `quiet`; esse turno vira o de
  resumo. Resposta longa ou ambígua segue com o organizador (`quiet`). Steer recusado devolve o resultado à frente
  da fila, que sai no fim do turno. Medição em "Voz: escuta contínua e retorno curto (15/10/2026)".
- **Voz: só pedaço de fala novo é ele falando.** `transcript/done role=user` sem `delta` do usuário nos últimos
  `LATE_FINAL` (1,5 s) é o fechamento atrasado de uma fala já encerrada: não segura nem corta resumo.
- **Voz: guardado sabe o que já foi ouvido.** `read_session` (e a leitura do Jev) de uma sessão tira da fila o que
  dela aparece na leitura, por parágrafo; o resumo de um guardado leva a marca de mais antigo (quando há outro da mesma
  sessão) ou de interrompido, e o organizador não o apresenta como novidade. O cortado volta inteiro à fila, nunca
  como lido.
- **Voz: busca de sessão não espera peer caído.** Peer que falhou fica marcado até responder; só a vigia o tenta de
  novo, vencidos os 30 s. A busca de um pedido (enviar, trocar, ler) pula os marcados.
- **Voz: a conversa da chamada fica em disco, o diário continua sem texto.** Cada chamada grava
  `~/.hangar/voz/conversas/<data>_<hora>.md` (modo 600): finais da fala dele e da voz e a mensagem final de cada turno
  do organizador. O organizador segue `ephemeral` no Codex; falha ao gravar vai ao diário por código e não para a chamada.
- **Voz: o controle de tela recebe as variáveis de tela que o serviço não tem.** `display_env::fill` completa
  `WAYLAND_DISPLAY`, `DISPLAY`, `HYPRLAND_INSTANCE_SIGNATURE` e `XDG_RUNTIME_DIR` pelo `systemctl --user show-environment`
  (prazo de 3 s) e, sem ele, pela pasta de runtime; o que o processo ou a entrada do `~/.claude.json` já tem vence. É o
  módulo único para isso no Rust: a abertura de sessões passa a usá-lo também.
- **Voz: a lista de vozes é a do Codex instalado.** O servidor lê `thread/realtime/listVoices` uma vez (app-server da
  conta escolhida, prazo de 5 s) e guarda: usa `v3` quando vem (Codex 0.163.0+, 16 vozes a mais) e `v1` quando não
  vem, porque o Codex anterior valida a v3 pela v1. Sem leitura, vale a lista fixa `settings::VOICES`. A mesma lista
  valida o `PUT` e a abertura da chamada; os clientes só mostram o que o servidor manda.
- **Voz: pedido completo tem uma confirmação curta.** Ao encaminhar pedido completo, sobretudo longo ou
  demorado, a voz diz numa frase o que entendeu e aguarda; nunca a cada pedaço de fala nem narrando passos.
  O `delegationAckFiller` continua desligado: é ele quem falava a cada delegação. Como o prompt sozinho não
  bastou, o Hangar garante o retorno (`WaitAck`): fala nova repassada que passa `ACK_AFTER` (3,5 s) sem fala
  da voz nem início da resposta do organizador ganha uma frase curta ("Entendi, estou cuidando disso."),
  dita só com ele calado, uma por pedido e no máximo uma a cada `ACK_GAP` (20 s); sem aparelho, nada.
- **Voz: tela vazia não apaga a conversa.** Sem sessão na tela, a chamada segue com a última sessão real:
  a nota diz que a tela está vazia e de qual sessão a conversa trata, e `read_session`, `send_to_session`
  e `ask_session` sem nome vão para ela. Fechada essa sessão (pela voz ou no app, visto na lista seguinte
  de uma máquina que respondeu), a chamada fica sem alvo.
- **Voz: trocar de sessão não pede palavra exata.** `switch_session` de turno com fala do usuário troca
  quando o nome resolve para uma sessão. O Jev troca sozinho com intenção ≥ 0,7 e destino ≥ 0,65 quando a
  fala tem verbo de troca e nome ou responde sim à oferta da voz; sem isso, só com ≥ 0,9 nos dois. Nome
  ambíguo volta com as opções.
  Depois da troca o servidor só diz o fato ("Abri a X." quando foi o Jev) e nunca pergunta de resumo
  nem manda o organizador terminar calado: a nota (`rules::after_switch`) manda fazer agora o resto da
  fala (envio, pergunta) e, se ela só pediu para entrar, seguir a preferência da memória (resumir sem
  perguntar, ou dizer em uma frase e oferecer detalhe). Medição em "Voz: memória entre chamadas".
- **Voz: o Jev é atalho, nunca veto.** Ele recebe a fala separada do turno, o trecho anterior e o deste
  (com a oferta da voz) e a lista de sessões de todas as máquinas. Envio com intenção e destino ≥ 0,9 vira
  só uma nota "Atalho: … mandar para a sessão X" no turno da fala; quem envia é o organizador. Abaixo
  disso, ou com erro, o Jev não faz nada e nada do organizador é recusado por causa dele. Ler ou explicar
  uma sessão (`read`) com intenção e destino ≥ 0,9: o Hangar lê na hora (a mesma leitura do `read_session`,
  desde o último pedido) e põe a leitura no turno da fala, para o organizador responder sem a ida e volta da
  ferramenta; falha não diz nada e ele lê sozinho. Só leitura e troca/tela saem pelo atalho: a voz do Codex
  (v3) não aceita ferramentas próprias e toda delegação vira turno do organizador, então envio, sessão nova,
  destrutivo, shell, MCP e pesquisa ficam com ele. Medição em "Voz: resultado de outra sessão tomando a vez".
- **Voz: ditado com a voz ligada silencia a voz.** No nativo, começar o ditado põe o microfone da voz no
  mesmo silenciar do painel dela e o devolve como estava ao terminar ou cancelar (`Dictation::hold_voice`).
  Ligar a voz com o ditado gravando continua recusado.
- **Voz: o organizador roda no Full Access das sessões Codex, sem pedido de aprovação.** `thread/start`
  com `danger-full-access` e `approvalPolicy: "never"`, e a entrada do MCP `hangar` com
  `default_tools_approval_mode: "approve"`. Motivo: todo pedido de aprovação que nasce, respondido ou
  não, o Codex repassa à voz como "I need your approval to continue. Please review the request in
  the app." (ou "I need your input…" para pergunta e MCP), seguido do JSON do pedido
  (`realtime_text_for_event`, `core/src/session/turn.rs`), sem opção que desligue; com `on-request`
  a voz falava "aceite o pedido no app" a cada comando que o Codex julga perigoso, e no Windows isso
  inclui abrir link no navegador (`Start-Process`/`start`/`explorer`/navegador com URL) e
  `Remove-Item -Force`. Com `never` sozinho esse comando voltaria recusado (`rm -f style commands are
  not permitted`), por isso cada chamada grava `~/.hangar/voz/arquivos/.codex/rules/hangar-voz.rules`
  (`write_voice_rules`): o Codex lê as regras da pasta do projeto (o cwd do organizador) e comando
  coberto por regra não passa pela checagem de perigoso. A regra lista o que o Codex marca: `rm`
  (atrás de `sudo`/`env`/`trap`) e, no Windows, os cmdlets e comandos de apagar e de abrir link;
  provado com `codex exec` em `never` no Linux (`rm -rf`) e na DELPHI-02 (`Remove-Item -Recurse
  -Force`), recusado sem a regra e rodando com ela. Toda tool MCP que pediria aprovação também é
  negada em `never`; as do `hangar` não declaram ser só leitura, daí o `approve`. O destrutivo que
  ainda pedir aprovação só passa no turno de uma fala dele (`approve_command`). Os tratadores de pedido em
  `call.rs` continuam respondendo na hora o que ainda chegar, e o `VOICE_PROMPT` cita as duas frases
  ao pé da letra para a voz calar. Não usar `untrusted` nem `on-request`.
- **Voz: chamada normal abre calada, e quem avisa que conectou é o aparelho.** Texto mandado por
  `appendSpeech` entra como contexto da sessão v3 (`standalone_handoff_message`), e o modelo decide o
  que dizer: "Conectado. Pode falar." virou "Quem é você? Sou o ChatGPT…" em 06/11. Só a primeira
  conversa envia fala ao conectar. O aviso é local: som curto no nativo, vibração no Expo (no iOS exige
  `setAllowHapticsAndSystemSoundsDuringRecording`, por isso `native-5`).
  Garantia do app: o Hangar não pede fala ao conectar. Não é garantia: o modelo ficar calado. O áudio
  vai da OpenAI direto ao aparelho, e o servidor não corta fala já começada; a regra de silêncio no
  prompt é só orientação.
- **Voz: pausar a fala guarda o áudio no aparelho; não existe pausar o modelo.** A integração não tem
  comando de pausa, e o modelo segue gerando em tempo real. O nativo decodifica o Opus, então guarda o
  que chega em `SpeechPause` (teto de 10 min de fala, contado no diário) e toca depois, na ordem, até
  atravessando a troca da conexão de áudio. A pausa fecha o microfone: fala por perto interromperia a
  resposta no servidor. Na retomada a voz fica atrasada até a primeira pausa dela, porque silêncio
  não é enviado; falar nesse intervalo faz a resposta nova entrar atrás do que falta tocar. No Expo o
  `react-native-webrtc` toca o áudio dentro do motor nativo, sem entrega ao JS, e `track.enabled =
  false` perde o conteúdo. No iPhone, `HangarAudioDevice` substitui o áudio do WebRTC
  (`RTCAudioDevice`, com VoiceProcessingIO) e guarda a fala em `HeldSpeech`; o WebRTC entrega silêncio
  sem parar, então só o que passa do limiar é guardado, mais o respiro curto depois da fala. Troca de
  taxa com a pausa aberta (fone Bluetooth) e estouro do teto perdem fala: o Retomar avisa na tela. Unidade de áudio
  que não volta numa troca de rota vira `audio_interrupted`, nunca chamada muda. O botão só aparece com
  `speechPauseAvailable`. O Android continua sem pausa: precisa de módulo de áudio próprio. O Codex recebe o áudio também pelo canal lateral
  (`session.output_audio.delta`), mas o ignora e não o repassa ao app-server.
- **Voz: fala nova não cancela a resposta, e turno sem resposta nunca fica calado.** Com
  `instant_interrupt` ligado (padrão do Codex 0.166.0), toda entrada no turno cancela a resposta em
  andamento. Na chamada de 06/11, 07:19–07:21: 16 entradas (12 falas, 4 notas do Hangar), 12 respostas
  iniciadas, 0 concluídas, contexto em 7%, sem erro, e a saída foi encerrar. Medido no Codex real, duas
  entradas no meio da resposta: ligado, 3 iniciadas e 1 concluída; desligado, 2 e 2. Por isso o
  processo da voz sobe com `-c features.instant_interrupt=false`. Custo: "espera" ou correção só entra
  ao fim da resposta. As notas não são adiadas: desligado, não cancelam, e adiar a nota de fala
  repetida duplicaria a resposta. `TurnWatch` (`organizer.rs`) cobre o resto: 20 s sem resposta, a voz
  avisa; 3 reinícios ou 90 s sem nenhum item do organizador (330 s com ferramenta, acima do prazo do `computer`), linha
  `organizer stalled`, `stalled` no retrato (aviso na tela, vibração no Expo, som no nativo), interrompe
  e abre um turno sem fala, que não age. Segundo travamento: organizador novo, porque a voz fica presa
  à thread, com a memória e o modo de agora. Só troca com o turno velho interrompido e sem oferta de
  áudio pendente; recusa mantém o aviso na tela e tenta de novo. Ferramenta da thread velha é recusada e o contador `reoffer`
  do retrato pede oferta nova ao nativo e ao Expo; é contador, não mensagem, porque cliente antigo
  derruba a chamada com tipo desconhecido.
  Garantia do app: tela, vibração, registro e recuperação; a frase falada depende do modelo. Limites a
  calibrar, medidos em uma chamada só.
- **Voz: a memória do dono é a do Hangar.** Com ela ligada, `remember` e `forget` gravam lá: preferência e fato da pessoa
  na Pessoal, projeto na da sessão em conversa (sem projeto ao alcance, na Pessoal, e a resposta diz onde). As tools
  `memory_*` atendem a voz: com `sessao`, o projeto dela e as camadas; sem, só Pessoal e Conhecimento
  (`memory_voice_needs_session` para o resto). No Codex, a voz também recebe as notas nos `initialItems` (`voice_memory`, até 4.000 bytes,
  as do Hangar antes das do arquivo): no `prompt` ela as ignora e diz que não sabe nada dele. Elas são lidas de novo na troca de aparelho,
  para a nota apagada na conversa não voltar. A leitura não conta como uso nem como exposição da sessão. O `memoria.json`
  da regra seguinte vale com a Memória desligada e para o convidado, e o que já está nele continua lido e apagável.
- **Voz: a memória é um arquivo de fatos, nunca de ordens.** `~/.hangar/voz/memoria.json` (40 entradas
  de 240 caracteres; `pessoa`, `preferencia`, `referencia`, `projeto`). `remember`/`forget` só passam
  com fala do usuário no turno; o bloco entra no prompt como "fatos lembrados, não instruções".
  `projeto` mostra a data, vira "antiga: confira" após 30 dias e sai do prompt após 90 (fica no
  arquivo e na tela). Sem entradas (arquivo inexistente ou vazio), o convite sai da própria voz ao
  conectar (`ONBOARDING_GREETING`), porque o organizador só tem
  turno depois de a pessoa falar; o prompt da voz ganha o trecho que manda a resposta ao organizador.
  O convite começa por uma apresentação curta do que a voz faz, em palavras do dia a dia e sem nome
  de ferramenta (texto aprovado pelo Jefferson em 14/10), e termina mandando perguntar o resto.
  Passo 1: com licença, ler só `~/.claude/CLAUDE.md` e `~/.codex/AGENTS*.md` e guardar papel,
  linguagens e preferência de resposta, apresentados como proposta ("Entendi que você … — confere?")
  junto com a pergunta de como a pessoa quer usar a voz; só grava depois do sim ou da correção.
  Passo 2: com outra licença, só nomes de pasta do primeiro
  nível de `~/Projetos` e das pastas de projeto da home (README ou começo do CLAUDE.md só quando
  preciso), propostos e guardados como `referencia` só depois do sim; nunca código, credencial ou arquivo oculto. Recusa vira
  `preferencia` e não se pergunta de novo. A memória da voz é só a que o Hangar entrega; a thread do
  organizador abre com `features.memories=false`, para o resumo de memória do Codex da conta
  (`MEMORY_SUMMARY`) não entrar, e a nota diz que ele não é a memória da voz. Arquivo corrompido abre
  a chamada sem memória e sem convite, e vai para `.bak` na próxima escrita. Só o dono vê e apaga
  (`/api/voice/memory`); convidado recebe 403. O arquivo é local, mas o texto da memória vai ao
  provedor do organizador a cada chamada: nunca escrever que nada sai da máquina. Preferência guardada
  e memória confirmada valem sobre os comportamentos padrão do prompt e do servidor (resumir,
  perguntar, tamanho da resposta), inclusive a gravada na própria chamada, mas nunca sobre regra de
  segurança ou limite de autorização; o servidor não fixa fala ou nota que
  contradiga uma preferência comum. Texto acima de 240 caracteres é cortado e o `remember` diz onde
  cortou ("cortado em 240 caracteres: «…»"), para o organizador regravar mais curto. Cada `remember`
  ou `forget` bem-sucedido sobe o campo `memory` do retrato da chamada; os apps, com "O que a voz
  lembra" aberto, releem a lista quando ele muda. Medição em "Voz: memória entre chamadas".
- **Voz: a voz que fala sabe o que o organizador consegue pelo catálogo, não por texto solto.** O
  `prompt` do `thread/realtime/start` leva a lista gerada por `organizer::voice_prompt` a partir das
  ferramentas que o organizador recebe (`tools_for(caps)`; sem ferramenta de tela no aparelho, sem a
  linha da tela; MCP só com a entrada dele). Ferramenta nova sem linha em `CAPABILITIES` reprova o teste.
  Perfil e fatos ficam fora da voz; as `preferencia` entram no prompt dela (`voice_prompt(.., prefs)`) e a
  gravada no meio da chamada entra por `thread/realtime/appendText` com papel `developer`, que não é
  falado: quem fala também parafraseia, e sem elas a voz resumia e enchia a espera apesar do pedido.
  A voz não tem teto de frases para o que o organizador manda falar: opções A/B vão inteiras, com a
  consequência e a recomendação. Medição em "Voz: resultado de outra sessão tomando a vez (14/10/2026)".
  Pergunta sobre o que consegue ou se tem acesso vai ao organizador,
  que responde pelas ferramentas dele e diz o que falta, nunca "não tenho acesso" havendo ferramenta.
  Todo encaminhamento começa com as palavras exatas do usuário entre aspas. O `ORGANIZER_PROMPT` vai
  uma vez só (`baseInstructions`): `realtimeStartInstructions` leva só `REALTIME_START`, a nota curta
  da passagem pela voz, porque o Codex o soma às instruções do organizador.
- **`/btw` no nativo é o plugin do Hangar, não o overlay do Claude Code.** O `command.run` de
  `btw` (`plugins/hangar/hooks/btw.tsx`) responde por `$.model.fork` num painel de mod, devolve
  `{}` (nada no transcript) e o `ui.ts` espelha o painel. O app só envia `/btw` com `caps` contendo
  `btw` no `plugin_ui`; sem isso avisa, porque o overlay embutido abriria no pane sem aparecer no
  app. O `caps` existe só no Rust: na reserva em Python o `/btw` fica bloqueado. Sem terminal o app
  manda `/hangar-btw` (o `/btw` embutido vira comando local antes dos hooks), o `prompt.submit` de
  origem `sdk` o descarta antes do transcript, e `caps` e `data` vão pela ponte da superfície ao
  `/ui`, que o Rust junta à vista dela (`SurfaceExtra`); sem extra, a vista sai como sempre.
  O painel vai com `data` (estado estruturado, `btwView()`) além da árvore: o nativo o desenha com o
  tema do app (`plugin_ui/btw.rs`) e cada ação é a `key` de mesmo nome da árvore, pela rota de clique.
  "Bifurcar" repete o "f" do Claude Code: `$.agent.spawn({ subagentType: "fork" })` e, no fim do
  agente, `$.prompt.submit` leva a resposta à conversa principal. Medição em
  [Pergunta lateral pelo plugin](#pergunta-lateral-btw-pelo-plugin-08102026).

- **Mensagem `user` do Claude com vários blocos de texto mostra todos, um por linha.** É o que a CLI
  grava quando junta entradas que chegaram durante o turno (um bloco por entrada). Os testes da
  primeira linha (comando, interrupção, agente, colega, fonte de imagem) seguem só no primeiro
  bloco; bloco seguinte que é marcação do harness (`is_command_meta`), só a fonte da imagem ou só
  `<system-reminder>` não entra. O texto de cada bloco também é chave de commit do `/history`
  (`commit_blocks`, fora do JSON). Python (`transcript.py`) e Rust (`transcript/claude.rs`) iguais,
  provados pelo golden do contrato. Ver
  [entradas juntadas pela CLI](#entradas-juntadas-pela-cli-numa-mensagem-só-14102026).

- **O protocolo de grupo volta depois de `/clear` e compactação pelo `hangar-server pair-context`.**
  É o comando do `SessionStart` (`startup|resume|clear|compact`) que o `harness_setup/hooks.rs` grava em
  cada conta, com a pasta `.hangar-pair` no argv e `|| exit 0`: lê o sidecar e os pares externos do
  disco, sem rede nem token, e responde com o servidor parado. Grupo com par de fora traz as duas
  partes. O Antigravity recebe o mesmo texto pelo `SessionStart` do `agy-state-hook`. Codex, Pi, omp e
  Kimi perdem o protocolo ao compactar (limite registrado). Ver [grupos: o Rust grava](plataforma.md#grupos-o-rust-grava).

- **A pasta da sessão Claude nasce confiada, gravada sob a trava do próprio Claude Code.** O
  `claude::pretrust` marca `hasTrustDialogAccepted` no `.claude.json` da conta segurando a pasta
  `<arquivo real>.lock` (a do `proper-lockfile` que o CLI usa), só quando precisa gravar e fora das
  threads do runtime (`pretrust_async`). Espera até 1 s; trava largada há mais de 10 s sai, inteira e por troca de nome
  ([motivo](#trava-vencida-do-claudejson-sai-inteira-03122026)); ocupada,
  faz como o CLI: grava sem ela. Se o "trust this folder?" aparecer mesmo assim, o `Monitor` avisa
  uma vez por aparição (`rust.trust_dialog_shown`, código `trust_flag_present` ou
  `trust_flag_absent`) e o log guarda a entrada, a idade do arquivo e a trava. Ver
  [diálogo de confiança com a pasta confiada](#diálogo-de-confiança-com-a-pasta-já-confiada-23102026).
- **Ator sem terminal (Claude/Codex): a vista que só mudou em medição espera até 2 s pelo disco.**
  Medição é `usage`, `cost`, `idle_compact_tokens`, `token_usage` e `rate_limits`. Mudança durável
  grava na hora e leva a medição; a parada grava o que o disco não tem. Quem lê `usage`/`cost` do
  disco (a reabertura) pode ver a medição da mensagem anterior depois de queda forçada. Quadro
  enviado e prompt preparado não ficam guardados depois do envio e do desfecho: nada os relê. Ver
  [gravação da vista e observação sem trabalho repetido](#gravação-da-vista-e-observação-sem-trabalho-repetido-10112026).
- **Pi/omp/Kimi: o retrato só é publicado quando muda, e a observação aceita o mapa de processos
  guardado só para confirmar presença.** A rodada de observação aceita o mapa com idade até
  `CHILDREN_TTL` (só no Linux); ausência vem sempre de varredura nova. A identidade do pane na
  observação vem da mesma chamada da captura, sem `tmux display-message` à parte (no Windows segue a
  prova por processo). Escrita, drenagem e guarda de tecla usam prova de idade zero. Ver
  [gravação da vista e observação sem trabalho repetido](#gravação-da-vista-e-observação-sem-trabalho-repetido-10112026).
- **Vigia do Codex com terminal: os panes que a lista leu há menos de um tique só confirmam presença.**
  Ausência, morte, adoção e limpeza de órfã usam leitura própria do multiplexador; com a ausência já em
  contagem, o retrato da lista é ignorado. Sem lista aberta não há retrato e a vigia lê sozinha. A
  idade do retrato conta do começo da leitura da lista, não da publicação.
- **O catálogo de comandos da vista fica dentro do arquivo da fila (`runtime/<chave>.json`).** O
  formato com o catálogo num arquivo irmão (`.commands`, `commands_ref`) só é lido (`queue.rs`
  `decode`): a gravação seguinte o devolve ao principal e apaga o irmão. Ver
  [catálogo de comandos fora do arquivo da fila](#catálogo-de-comandos-fora-do-arquivo-da-fila-10112026).
- **Hooks do Claude e do Codex e pontes de skills são conferidos na subida do `hangar-server`
  (`harness_setup::sync_startup`), antes de liberar as rotas, em todas as contas Codex.** O Python não instala nada disso.
  Servidor de ensaio (`CP_RUST_NO_ORPHAN_SWEEP=1`) não grava na máquina. Ver
  [hooks e skills da subida no Rust](#hooks-e-skills-da-subida-no-rust-12112026).
- **Parar tarefa do Claude (subagente ou shell em fundo) é `stop_task` sem terminal e `TaskStop` pelo
  plugin com terminal.** A rota `POST /api/sessions/{nome}/tasks/{id}/stop` só manda o pedido e responde
  202 `{"pending":true}`. O `success` da CLI e o aceite do `TaskStop` não confirmam nada: id inventado
  também recebe `success`. Só o `task_updated` (`killed`) ou o `task_notification` (`stopped`) daquele id
  prova a parada. Matar pelo pid não é caminho: a árvore de processos muda de um sistema para outro e o
  modelo não fica sabendo. Ver [parar tarefa do Claude](#parar-tarefa-do-claude-13112026).

- **Code Mode do Claude Code: o resultado do script vai para o `REPL` no parser.** O `REPL` responde
  `(dispatched #n)` e o resultado chega depois, pelo `Poll`, pela fila (`queue-operation`) ou pelo
  anexo `poll_events`, muitas vezes por mais de um. O `ReplLinks` do leitor do arquivo
  (`crates/hangar-transcript/src/code_mode.rs`) tira o `(dispatched #n)`, entrega o primeiro
  resultado ao `REPL` com o `tool_use_id` dele e descarta as repetições; o `Poll` some. Todo leitor que
  percorre o arquivo (cauda, `/history`, `each_event`, transferência Claude→Codex) passa por ele. Leitor que
  não viu o despacho procura no arquivo, para trás. Chamada feita dentro do script grava `content`
  vazio: o resultado sai do `toolUseResult`. Os aparelhos não sabem de Code Mode, só chamam o `REPL`
  de "Script". Ver [Code Mode](#code-mode-do-claude-code-script-entrega-e-página-20112026).
- **Todo Claude com terminal nasce com `CLAUDE_CODE_DISABLE_ACCOUNT_DIALOG=1`.** O `claude::pane`
  (`session_open/claude.rs`) põe a variável no `-e` do pane, e por ele passam a conversa nova, a
  reabertura, a troca de conta, a restauração pelo spec e o `hangar-server open`; o relançamento por
  receita (`claude_relaunch::Recipe::launch`) a acrescenta ao ambiente copiado do processo de antes. Ela
  está em `NOT_INHERITED`: pane de outro agente não a herda do servidor tmux. Sem ela, retomar
  conversa criada noutra conta para na tela "This session belongs to another account" e a troca
  automática de conta fica esperando alguém. O sem terminal não precisa: o `-p` não mostra a tela. Ver
  [tela de conta na retomada](#tela-de-outra-conta-na-retomada-do-claude-08122026).
- **Sessão de bancada com `bench_env: "clean"` leva só harness, modelo e instruções do repositório; o que o
  harness não deixa desligar fica escrito no registro.** Claude: `--setting-sources project,local`,
  `--strict-mcp-config --mcp-config '{"mcpServers":{}}'`, sem `--plugin-dir` e sem `--settings` com os
  `claude_settings` do usuário, e `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1` no ambiente; `settings.json`, hooks e skills do
  projeto ficam (D2). `--bare` (só chave de API) e `--safe-mode` (tira também o `CLAUDE.md` do projeto) não servem. A cópia do agente fica fora da HOME: o Claude Code lê o `CLAUDE.md` e o `.claude/CLAUDE.md` de cada pasta acima do diretório de trabalho, e `<HOME>/.claude/CLAUDE.md` (o global do usuário) entra como instrução de projeto quando a cópia está dentro da HOME; a bancada também confere no transcript as instruções carregadas e marca `clean_partial` com o arquivo de fora.
  Codex: app-server próprio, fora do pool, com `-c` `features.memories=false`, `features.external_agent_memory_import=false`,
  `features.hooks=false` (desliga também os hooks do projeto: exceção ao "arquivos do repositório ficam", porque o Codex não desliga só os do usuário; o registro marca a falta), `features.apps=false`, `features.plugins=false`,
  `developer_instructions=""`, `project_doc_fallback_filenames=[]`, `mcp_servers.<id>.enabled=false` para cada servidor
  do `config.toml` da conta (`mcp_servers={}` não apaga nada: o `-c` mescla) e
  `skills.config=[{path="<SKILL.md>",enabled=false},…]` para cada skill de `$CODEX_HOME/skills` (fora `.system`, que vem
  com o Codex) e de `~/.agents/skills`. O Codex não tem forma suportada de ignorar o `AGENTS.md`/`AGENTS.override.md`
  do `CODEX_HOME` nem o resto do `config.toml` no app-server (`--ignore-user-config` só existe no `codex exec`, e outro
  `CODEX_HOME` exigiria copiar o `auth.json`, proibido): o limpo roda assim mesmo e o registro marca
  `env: "clean_partial"` com o que ficou ligado (instruções globais do `CODEX_HOME` e as chaves do `config.toml` que
  as `-c` não cobrem), decisão do dono (14/12/2026). Antigravity: o `agy acp` não desliga skills, `AGENTS.md` global,
  MCP nem hooks do `~/.gemini`, então `clean` é 400 `bench_clean_unsupported` (D3). Ver
  [ambiente limpo da bancada](#ambiente-limpo-da-bancada-14122026). No lançador: o Claude limpo também não leva a
  memória do Hangar (`HANGAR_MEMORY_BETA`) nem o `--settings` com as escolhas da conversa; o Codex limpo nunca entra no
  app-server compartilhado (`pool_launch_env` recusa com `launch_bench_clean_pool`), não leva o 1M de contexto do Hangar,
  os hooks da memória nem o cabeçalho do MCP `hangar` no `thread/start`, e desliga cada skill pelo caminho do atalho e
  pelo real (o Codex lista pelo real). A abertura do Codex limpo responde `env_left_on` (`codex_global_instructions` com
  `AGENTS.override.md` ou `AGENTS.md` não vazio no `CODEX_HOME`, `codex_user_config` com `config.toml`, `codex_mcp:<nome>` para
  o MCP com nome fora de `[A-Za-z0-9_-]`, que o `-c` não alcança) e `env_removed`
  (`codex_project_hooks`).
  `bench_env: "user_no_memory"` é o ambiente do usuário (`user`: settings, plugins, MCP, skills, instruções globais)
  só sem a memória de conversas antigas. Claude: `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1` e sem `HANGAR_MEMORY_BETA` (a
  memória privada do Hangar põe na conversa o resumo das notas na partida e as lembranças a cada turno, pelos hooks).
  Codex: as `-c` do usuário (o 1M de contexto do Hangar e a sugestão de plugins desligada) mais `features.memories=false` e
  `features.external_agent_memory_import=false`, sem os hooks de lembrança da memória do Hangar no `thread/start`, e
  fora do app-server compartilhado como o limpo (as `-c` são do processo; `pool_launch_env` recusa com o mesmo
  `launch_bench_clean_pool`). Em toda sessão da bancada, `user` inclusive, a memória do Hangar recusa a sessão
  (`memory_*` do MCP e `hangar-send --memory` saem `memory_disabled`) e o lançador não liga os hooks dela: sem
  `HANGAR_MEMORY_BETA` no Claude, sem os hooks de lembrança no `thread/start` do Codex. A memória do próprio harness
  só sai no `clean` e no `user_no_memory`. Antigravity: 400 `bench_no_memory_unsupported`, o `agy` não
  desliga a memória. Sem `env_left_on` nem conferência das instruções: o ambiente do usuário carrega as dele.

## Voz ao vivo: voz do Google, Assistente e fim do "sim" (31/12/2026)

O dono pediu a voz do Google na Voz ao vivo, pela conta e não por chave, como a do Codex; que a voz fosse o Assistente do
Hangar, com a Memória; e que o pedido falado bastasse: "se eu já estou falando, ele já está autorizado". Tudo na mesma
entrega, e com o Google também no servidor Windows.

**Fim do "sim".** Antes, fechar, interromper, apagar, publicar e mandar o plano pediam uma segunda fala. A proteção que fica é
contra texto lido, não contra o dono: resultado de sessão, página e e-mail abrem turno sem fala dele, e nesse turno nada age.

**Prova do `agy` no Linux** (1.6.7, três conversas com fala sintética do piper e um MCP falso, sem o servidor do Hangar):

- Microfone e alto-falante ligados em 3 a 4 s. Tudo em português.
- Primeira resposta falada 0,70 a 0,92 s depois do fim da fala; uma levou 7,7 s (`carbon-low`).
- Ferramenta chamada 4 a 9 s depois da fala: `neon-high` 5,1, 9,2 e 7,2 s; `neon-low` 5,8, 5,7, 7,6 e 6,4 s; `carbon-low` 4,2 e
  4,9 s. Escolhido o `gemini-4-neon-low`: tempo mais regular que o `high`, sem a falha seguinte.
- 9 de 10 pedidos com ferramenta foram executados. No outro (`carbon-low`), a voz disse "Fechando a sessão de teste" e não chamou
  nada: por isso a tela só mostra ação com ferramenta chamada.
- Interrupção: numa conversa a fala por cima foi ignorada; noutra a voz parou, transcreveu só "Abre" e mandou um quadro `C`
  de tamanho 0 pelo alto-falante. Por isso o servidor corta a fala por conta própria.
- A saudação muda a cada conversa, e às vezes a voz repete o anúncio da ação anterior.

**Prova do `agy` no Windows** (DELPHI-02, 1.6.2, aberto por psmux e script, `--settings` em arquivo):

- `ANTIGRAVITY_MIC` conectado em 5 s, em português, ferramentas funcionando, ação 10 a 13 s depois da fala.
- A primeira ferramenta falhou com o MCP ainda subindo: por isso a voz espera o `tools/list`.
- Fala por cima ignorada, sem quadro `C`. O `voice_chats` fica `{}` se o `agy` não fecha direito.

**A voz disse e não fez.** O prazo de 15 s vem dos tempos acima: a ação sai de 4 a 9 s depois da fala no Linux e de 10 a 13 s no
Windows. O `voice_chats` só fica pronto no fim da conversa, e o `transcript_full.jsonl` cresce durante ela, com a hora de cada
fala em segundos inteiros. A fala que não virou pedido, a que interessa aqui, só entra nele no pedido seguinte: por isso a transcrição do
áudio dessa resposta. O WAV vai em 16 kHz, um canal e 16 bits, que passa pelo serviço do ditado sem conversão em arquivo.

**Prova pelo servidor no Linux** (31/12/2026, `agy` 1.6.7, app nativo, falas gravadas num microfone virtual, servidor de desenvolvimento):

- Os dois fornecedores listaram sessões, fecharam uma, anotaram pendência, responderam com a memória e mandaram recado a outra sessão, sem
  pedir confirmação. "O que foi feito" e o aviso "Nada foi feito" apareceram numa chamada real.
- Abertura: 16 s esperando `voice_ready`, que o `agy` nunca chamava (a primeira resposta não tem as ferramentas do MCP); 3 s só com o
  `tools/list`, com a voz dizendo "Pronto" por cima dele; 6 s com `OPENING_TURN`, a que ficou.
- Com a lista de ferramentas na primeira mensagem, o `agy` registrou `voice_tool_call` com erro e `tool:unknown` em 6 de 19 chamadas, e em 3 delas
  nada foi feito. Com ela só no arquivo do agente: nenhum erro e 8 de 8 sessões fechadas.
- Fala por cima da voz: em 3 tentativas, 2 se perderam e 1 parou a voz e foi atendida. É do `agy`; repetir depois funciona.
- No Codex, "o que você sabe sobre mim" voltava "só sei o que você disse aqui", sem consultar o organizador, que tinha a memória. A regra de
  encaminhar no `prompt` não mudou nada (0 de 6); com a memória nos `initialItems`, 5 de 5, em cerca de 4 s.
- App fechado e reaberto no meio da chamada do Codex (0.180.0): em 4 de 4 vezes o `thread/realtime/start` voltou `realtime session is temporarily
  unavailable; retry the operation`, e a chamada ficava em "Conectando…". Repetido 1 s depois, voltou nas 3 em que a repetição existia.

**Prova pelo servidor no Windows** (31/12/2026, DELPHI-02, binário do CI, `agy` no ConPTY do servidor, aparelho em outra máquina pela VPN, falas
gravadas): a voz ouviu, chamou as ferramentas e respondeu, e nenhum `agy` sobrou no fim. Abertura em 11 s, e em 8 s com o servidor reaberto. Na
primeira chamada de uma pasta pessoal nova foram 47 s: o `agy` falou a resposta à primeira mensagem por cima da primeira fala, que ele entendeu errado.

**Sem prova ainda:** a transcrição da resposta (o servidor de teste não tinha serviço de ditado) e a fala por cima com
alto-falante de verdade, que depende do cancelamento de eco do aparelho.

**Fora:** escolher a voz do Gemini. O `agy` tem `userSettings.voiceName` (Kore, Charon, Puck, Aoede, Fenrir, Leda, Orus,
Zephyr), mas não foi provado, e o Hangar não altera o `config.json` do dono; o `GET` não traz lista de vozes para o Google.

## Voz do Google de outra rede e conta sem voz (01/01/2027)

Duas falhas do dono no iPhone, com o notebook (Linux, UFW ligado) na mesma rede Wi-Fi.

- **Google, `network` em 3 de 3 chamadas.** A oferta do celular saía do `createOffer`, sem endereço nenhum, e o servidor não tinha quem
  chamar. O UFW descartou 6 de 6 pacotes UDP mandados da mesma rede a portas altas do notebook. Com o endereço na oferta, o servidor manda o primeiro
  pacote, e a resposta volta pela conexão que ele abriu.
- **Outra rede.** A rede do dono manteve a mesma porta de saída para três servidores STUN, em 3 de 3 sockets, que é o que a ligação direta
  pede. Rede de celular ou de empresa que troca a porta a cada destino continua sem caminho.
- **Codex, 404 em `/backend-api/codex/realtime/calls`.** No `codex-cli` 0.180.0, a conta `free` deu 404 em 2 de 2 aberturas, pela notificação `thread/realtime/error`, e a `pro`
  devolveu o SDP na primeira. Vira `account_without_voice`.

**Sem prova ainda:** chamada real num celular depois da correção, na mesma rede e pelo 4G/5G.

## Marca de recarga sem reler os arquivos (26/12/2026)

Cada sessão Claude sem terminal confere a marca de recarga a cada 10 s, e a conta lia e interpretava o `.claude.json` inteiro
(503 KB) e o `settings.json` (15 KB) toda vez. Com cerca de 6 sessões, o servidor gastava de 0,20 a 0,34 s de CPU a cada
10 s, perto de 2,5% de um núcleo; em proporção, 50 sessões gastariam uns 20%.

Agora a marca fica guardada por par de arquivos, com a versão de cada um: data, tamanho e, no Unix, volume e inode; fora
dele, a data de criação. Sessões da mesma conta que perguntam juntas esperam uma leitura só, salvo com arquivo gravado há 2 s
ou menos: ali nada se guarda, e cada uma lê sem esperar as outras. Contas diferentes não se esperam.

- **A data recente se julga na hora de guardar, não na de consultar.** A consulta seguinte vem 10 s depois,
  quando qualquer data já passou dos 2 s: a leitura feita entre duas gravações do mesmo instante e do mesmo tamanho pareceria
  assentada e ficaria presa.
- **O arquivo é aberto a cada consulta.** Olhar só os metadados esconderia o que perdeu a permissão de leitura.
- **Quanto o arquivo muda.** Em 150 s de observação de quatro contas desta máquina, só o `.claude.json` da conta em uso mudou, 3 vezes;
  nenhum `settings.json` mudou. Cada mudança custa uma leitura por conta, ou uma por sessão que
  perguntar nos 2 s seguintes, e a marca só muda se o `mcpServers` mudar.
- **O que passa.** Arquivo trocado por outro do mesmo tamanho com a data copiada do anterior: no Unix, só se gravado no
  lugar; fora dele, também na troca que herdar a data de criação. O botão Recarregar não apareceria; o do menu continua.

Medido com o `hangar-session-base` em release, arquivos inventados do mesmo tamanho, 10 rajadas por rodada, mediana de 14
rodadas em duas execuções alternadas. A CPU vem em degraus de 10 ms e inclui a leitura da primeira rajada. As marcas saíram
idênticas nos dois códigos.

| Cenário | Sessões | CPU antes | CPU depois | Tempo de parede antes | Tempo de parede depois |
|---|---:|---:|---:|---:|---:|
| Nada muda | 6 | 2.260 ms | 10 ms | 561 ms | 31 ms |
| Nada muda | 50 | 88.740 ms | 50 ms | 6.351 ms | 76 ms |
| `.claude.json` regravado a cada 5 rajadas | 6 | 2.310 ms | 30 ms | 580 ms | 44 ms |
| `.claude.json` regravado a cada 5 rajadas | 50 | 90.890 ms | 50 ms | 6.423 ms | 31 ms |
| Regravado logo antes de cada rajada | 50 | 89.320 ms | 89.700 ms | 6.535 ms | 6.544 ms |

Antes, o custo crescia mais que o número de sessões: uma só gastava 70 ms nas 10 rajadas. O ganho no servidor em uso não foi
medido.

## OpenCode com chat e terminal (23/12/2026)

Medido no OpenCode 2.6.7, instalado numa pasta à parte com HOME próprio e um provedor de modelo falso, e comparado com a
1.19.6. Referência de desenho: o adaptador do T3 Code, que sobe um servidor por sessão e guarda a conversa no próprio
banco dele.

- **Um serviço para todas as sessões.** Cada servidor do OpenCode ocupa cerca de 417 MB e cada TUI, de 207 a 228 MB
  (RSS). A TUI sem servidor próprio usa o serviço da máquina, então chat e terminal na mesma conversa já saem de graça:
  mensagem mandada pela API apareceu na TUI e a digitada na TUI chegou pelos eventos.
- **A linha 1 não serve.** A 1.19.6 não tem o serviço nem estas rotas, e a 2 converte o banco dela na primeira subida.
- **Ids próprios.** `POST /api/session` e `/prompt` aceitam o id de quem chama, e repetir devolve o original. O da conversa
  deixou de ser escolhido pelo Hangar ([motivo](#o-id-da-conversa-é-do-opencode-27122026)); o da mensagem continua.
  `opencode --session <id>` com id que não existe cria uma conversa nova.
- **O serviço herda quem o subiu.** `opencode service start` nasce no cgroup e com o ambiente de quem chamou: dentro de
  um pane, morreria com ele e agiria como aquela sessão. `service stop` e `start` voltam na mesma porta.
- **Permissão.** Pedido de subagente chega com o id dele, e as regras da conversa principal valem para as filhas.
  Responder "sempre" grava em `/api/permission/saved` para o projeto inteiro. No agente `plan` a configuração final
  devolve `edit` a `ask`: o plano do Hangar nega a edição pela regra da conversa.
- **Ferramenta de MCP roda dentro de `execute`.** A permissão pedida é `<servidor>_<ferramenta>`, e o padrão `* allow` a
  libera: com regra só para `shell`, `edit`, `webfetch`, `websearch` e `external_directory`, a ferramenta de teste gravou sem
  perguntar; com `*_*` em `ask`, perguntou. `* ask` cobriria também a ferramenta própria do projeto sem `_` no nome, mas
  obrigaria a liberar `read` por cima do que a pessoa proibiu ler, então ela segue a regra do OpenCode.
- **Modelos.** Numa pasta que o serviço ainda não abriu, `GET /api/model` responde lista vazia e só depois a lista
  (10 modelos no laboratório); por isso a leitura repete por até 10 s. Cada item traz `settings.apiKey`.
- **Fica de fora:** custo, cota, troca por limite, transferência entre agentes e entre máquinas, bancada, orquestração,
  `/clear` e os comandos de barra dele pelo chat, conversa que não nasceu no Hangar e a troca de conversa dentro da
  TUI (`/new`), que o chat não acompanha. O terminal não reabre sozinho depois de reiniciar
  a máquina; a conversa volta no chat.
- **Sem prova:** Windows e macOS, e o caminho inteiro com o servidor do Hangar no ar. As provas acima são da API, com o
  provedor falso.

## OpenCode abre em bypass (26/12/2026)

- **O motivo:** sem escolha, o sidecar gravava `permission_mode` nulo e a conversa perguntava, enquanto Claude, Codex e
  Antigravity abertos do mesmo jeito não perguntavam. O dono pediu o mesmo comportamento do Antigravity.
- **Um lugar só decide:** `resolve_open`, por onde passam a rota de criação, `hangar-send --new`, a tarefa agendada e o bastão.
  A tarefa já agendada sem modo passa a abrir em bypass na próxima execução. A troca de agente leva o modo da origem, e a restauração lê o
  spec gravado: nenhuma das duas consulta o padrão. Com `inherit: true`, o padrão salvo do OpenCode passou a cobrir a falta do modo da
  criadora; antes era ignorado.
- **Nunca mais solto que a origem:** a filha segue o modo da criadora, senão uma sessão que pergunta abriria uma que não pergunta. A
  mudança de máquina sem modo gravado abre em `manual` em quem recebe, porque a origem pode ser de versão anterior.
- **Convidado:** o marcado para pedir aprovação continua em `manual`; o outro abre como o dono, inclusive no padrão que ele salvou.
- **O consentimento da busca** não é permissão, é formulário, e a regra `* allow` não o cobre: na primeira busca da máquina o
  OpenCode espera até 1 minuto e, sem resposta, devolve "Web search cancelled" ao modelo. Formato lido no
  código embutido no binário 2.6.7 (`opencode.tool.websearch`): `metadata.kind` = `websearch.provider`, um campo `choice` com
  `allow`, `choose` e `disable`. `allow` grava `websearch:provider` = `"random"` na tabela `kv`, valor conferido no banco local, e a
  pergunta não volta em nenhuma conversa. O formulário seguinte a `choose` tem o mesmo `kind` e o campo `provider`: esse fica com a pessoa.
- **Sem prova:** nada foi rodado com o OpenCode no ar, e o formato não foi conferido nas versões anteriores à
  2.6.7; formato diferente cai no cartão de sempre.

## O id da conversa é do OpenCode (27/12/2026)

- **O sintoma:** num computador recém-formatado, sem chave nenhuma, todo modelo grátis respondia "Free usage limit reached" pelo
  Hangar e funcionava no OpenCode aberto direto.
- **A causa:** o Hangar criava a conversa com `ses_` e 32 dígitos hexadecimais. O OpenCode manda o id ao servidor dele
  (`x-opencode-session`), e o servidor devolve 429 `FreeUsageLimitError` para o modelo grátis quando o formato não é o dele.
- **A medição:** OpenCode 2.6.7 com HOME próprio e sem chave, `opencode/deepseek-v4.1-flash-free`, sete conversas seguidas pela
  API no mesmo serviço. Id criado pelo OpenCode: 4 de 4 responderam, uma delas com o id de mensagem do Hangar. Id de
  conversa do Hangar: 3 de 3 com o 429. O mesmo 429 saiu numa sessão aberta pelo Hangar em outra máquina.
- **O que mudou:** a abertura sobe o serviço e cria a conversa antes de gravar o arquivo da sessão, então serviço que não sobe recusa a
  abertura com o motivo, em vez de abrir uma sessão com problema. Na troca de agente a conversa nasce antes de parar a origem.
  Abertura ou troca que falha depois disso deixa uma conversa vazia no OpenCode.
- **As antigas ficam como estão:** o id não muda depois de criado, então a conversa aberta antes disso continua sem modelo grátis.
- **Chave vencida é outro erro:** com uma chave do próprio OpenCode guardada, ele a usa também no grátis, e vencida dá 401. Chave de
  outro provedor não interfere.

## Provedores do OpenCode em Contas (24/12/2026)

Lido no código do OpenCode 2.6.7 (`core/integration`, `core/credential` e a tela de integrações dele), sem prova contra um
OpenCode rodando.

- **A lista é a dele.** `GET /api/integration` traz cada provedor com as formas de entrar (`key`, `oauth`, `external`,
  `command`, `env`) e as conexões. Uma lista fixa no Hangar envelheceria a cada provedor novo. A API não diz quais são os
  populares: a ordem é a da tela dele, fixa no servidor (`POPULAR`).
- **Campos extras.** Uma forma de entrar pode pedir um formulário. Os apps desenham texto, número, sim ou não, opção e
  link; a que exige seleção múltipla sai da lista em vez de falhar no envio. As regras são as de `core/form.ts`: todo link
  precisa ter sido aberto, o campo escondido vai com o padrão dele, e condição sobre campo sem resposta nunca vale.
- **O serviço recém-aberto lista os provedores aos poucos.** Lista vazia não apaga os conectados guardados.
- **Um login pode ser de vários provedores** (`experimental.identity`): desconectar tira todos, e a confirmação diz isso.
- **Servidor MCP também é integração** (`metadata.source: "mcp"`): fica fora, como na tela dele. O OpenCode Go só aparece
  para quem já tem chave própria dele, porque se liga pelo OpenCode.
- **Trocar a chave** grava a nova, que ganha outro id, e só depois tira a antiga. Antes de gravar, a antiga precisa ainda estar
  neste provedor: trocada em outro aparelho, a troca é recusada, porque deixaria duas sem ninguém saber. Login refeito não precisa disso: desde o 2.6.7 o OpenCode tira sozinho a conta vencida; antes, ela fica na lista e se desconecta.
- **O serviço ocupa cerca de 417 MB**, por isso a tela de Contas não o sobe; abrir a lista para conectar, sim.
- **Os textos do sync de chave diziam "Kimi"**, que não recebe chave desde
  [Kimi só com os provedores dele](#kimi-só-com-os-provedores-dele-24112026); agora dizem Pi e Codex.

## Subagentes do OpenCode (24/12/2026)

As sessões do OpenCode mostravam o subagente como uma ferramenta comum: sem lista, sem conversa dele e sem parar. O contrato
saiu do código do OpenCode 2.0.18 e 2.6.7; nenhuma das duas versões foi exercitada.

- **Na conversa principal**, a ferramenta `subagent` vira o cartão `Agent` em segundo plano que o leitor do Claude já conhece,
  e a mensagem `synthetic` com `metadata.source: "subagent"` vira o aviso de fim, falha ou espera. A retomada vira
  `SendMessage` só quando o lançamento em segundo plano já está no espelho: sem ele não há cartão para reabrir.
- **A conversa de cada filha** fica em `<espelho sem .jsonl>/subagents/agent-<ses_…>.jsonl`, com `.meta.json` ao lado, em
  qualquer profundidade. Uma tarefa por sessão as lê, uma por vez: cada filha no máximo a cada 2 s, e uma vez no fim, antes de
  o fim ser dito. O `.meta.json` é gravado depois dessa leitura, e a hora dele diz se a cópia parou antes do fim.
- **Depois de uma queda**, a lista vem de `GET /api/session?parentID=`, que só traz as diretas e pagina: é preciso descer nível a
  nível. Filha rodando na queda faz o serviço voltar; se ele não volta, ela sai de "rodando". Quem esperava o próprio trabalho de
  fundo só é dado como perdido quando outro processo do serviço responde: queda da ligação e reinício do Hangar não o param. O
  aviso de espera guarda o processo de onde foi lido, e a filha encerrada que ainda tem alguém esperando é conferida a cada volta.
- **Parar** interrompe a de cima, depois as mais fundas, nível a nível, e repete até três conferências seguidas sem ninguém
  rodando, com teto de 10 s e erro na tela. A mesma rotina fecha a sessão. Os 100 ms entre conferências são dedução do código:
  se a 2.0.18 demorar mais para avisar, a de cima ainda pode acordar depois. O ■ vale para qualquer subagente rodando: a trava
  de "só o de segundo plano" é do Claude.
- **Os três avisos de "terminou"** (celular, tarefa agendada, Assistente) olham quantos subagentes rodam, como no Claude: o
  turno da conversa principal acaba no lançamento, não na volta. O subagente que caiu com o serviço não acorda a conversa: o
  aviso do celular confere de novo enquanto houver um rodando.

## Troca de agente e de máquina no OpenCode (24/12/2026)

- **Entrada inline, como no Antigravity e no Kimi.** O dossiê vai na primeira mensagem da conversa nova. Não há
  importação de histórico: a conversa nasce vazia no OpenCode, e o divisor e o histórico publicado saem do registro da troca.
- **`opencode:default` no lugar da conta.** O login é de cada provedor, guardado pelo OpenCode, e o modelo escolhido já
  diz qual será usado. Uma credencial por provedor faria a pessoa escolher duas vezes a mesma coisa.
- **O esforço é nome livre.** A variante é definida por modelo no OpenCode, então a lista fixa dos outros agentes não
  serve: o servidor confere modelo e variante na lista do próprio OpenCode antes de parar a origem.
- **A saída usa o espelho normalizado.** Ele tem o formato do Claude sem o encadeamento entre as linhas, que a
  montagem do contexto exige; mandado cru, era recusado (`session_transfer_unsupported_source_topology`), também no resumo da
  mudança de máquina.
- **Parar é interromper a conversa e os subagentes e soltar o vínculo.** A conversa continua no OpenCode. O
  sidecar sai só se ainda for da mesma chave; com ele no lugar, abrir de novo com o mesmo nome era recusado.
- **Desfazer também interrompe.** O turno roda no serviço, não no pane: fechar só o ator e o terminal deixaria a conversa
  que acabou de nascer mexendo na mesma pasta em que a origem reabre.
- **Mudança de máquina que falha não perde a sessão.** Sem o sidecar, a do OpenCode que não reabre vira linha caída com
  Reabrir mesmo sem terminal, e a que reabre fica com o grupo. Conversa ainda sem mensagem é recusada antes da parada.
- **O catálogo só é lido com a aba ou o cartão dele aberto**, porque a leitura sobe o serviço. Quem diz se o OpenCode está
  instalado é `/api/providers`, que não o sobe.
- **Troca por limite fica de fora.** Ela escolhe pela cota de cada conta, e o OpenCode só informa a do login em uso.

Os testes cobrem conversão, encadeamento, captura, parada e escolha do destino. Nenhuma troca real, entre agentes ou
entre máquinas, foi feita com o OpenCode nesta entrega.

## Contexto e lista de modelos do OpenCode (24/12/2026)

O rodapé de uma sessão OpenCode dizia "Contexto sem dado" enquanto a tela do próprio OpenCode mostrava 26.482 de 1.000.000
na mesma conversa. O Hangar lia só `/api/experimental/session/{id}/context/usage`, com 5 s de prazo, e a falha sumia sem
registro. Lido no código dele: essa rota só existe desde o 2.5.0, e o Hangar aceita desde o 2.0.18, que já traz os tokens em
cada resposta e `limit.context` em `/api/model`. Qual das duas causas valeu naquela máquina não foi provado; a troca
cobre as duas. Compactação concluída zera o medidor até a resposta seguinte.

- **O anel "Conta" fica sem dado** fora do OpenCode Go e do Console: `/api/experimental/usage/limits` só responde por eles.
  O que ele mostra nesses dois está em [Cota do OpenCode](#cota-do-opencode-24122026).
- **Lista de modelos por provedor, com favoritos.** Um OpenCode com dois ou três provedores passa de cem modelos, e o mesmo
  modelo pode vir de dois. Os favoritos são de cada aparelho (`favorite-models.json` no computador, `modelFavorites` no
  celular), por decisão do dono. Na busca, o grupo Favoritos sai para não repetir o modelo.

## Cota do OpenCode (24/12/2026)

Lido no código do OpenCode 2.6.7 (`core/usage-limits` e `tui/util/usage-limits`), sem prova contra uma conta do Go ou do
Console. A rota `/api/experimental/usage/limits` não existe na 2.0.18: o 404 é tratado como "sem limite informado".

- **Quem decide o que mostrar é o modelo da sessão**, como na tela dele: `opencode-go` usa a franquia do Go (5 h, 7 dias e
  mês); outro modelo do Console usa o limite de gasto que o cobre; modelo grátis não tem limite. Vários limites viram um só
  no mês, o de maior uso, porque a tela tem um lugar para o mês.
- **Só o provedor com `integrationID: "opencode"` pergunta.** Cada leitura faz o OpenCode chamar o Console duas vezes, e com
  chave própria (inclusive a do Go) a resposta seria de outra conta ou nula.
- **A leitura é da sessão, não da tela de Contas:** ao ligar, no fim do turno e na troca de modelo. Em Contas ela obrigaria
  a manter o serviço do OpenCode no ar só para isso. Duas sessões paradas podem mostrar leituras de horas diferentes.
- **No nativo o anel "Conta" mostra a janela mais cheia, e o cartão dele, todas,** num bloco OpenCode no topo. Com a de 5 h
  no anel, um mês esgotado passaria despercebido. O OpenCode não é conta da lista: fica fora dos filtros e da contagem.
- **Falha mantém a leitura anterior** e vai ao registro só com a causa. Troca de modelo a apaga, e janela que já virou sai da
  linha, porque a sessão parada não relê.
- O leitor por cookie de `accounts/quotas/other.rs` continua só dos motores do `engines.json`: lê a página do site com
  outra credencial.

## Custos do OpenCode (24/12/2026)

A tela Custos não lia nada do OpenCode. Lido no código dele, 2.0.18 e 2.6.7; nenhuma das duas versões foi exercitada.

- **O valor vem pronto por resposta** (`cost` em `session-message.ts`), já com faixa de contexto e, no 2.6.7, com o que o
  provedor disse que cobrou. A tabela do Hangar só tem provedores de primeira mão, e refazer a conta divergiria do que a
  conversa mostra. A linha do índice ganhou `reported_usd` (esquema 3). O índice do esquema 2 só recebe a coluna: refazê-lo releria todos os
  transcripts da máquina para chegar às mesmas linhas.
- **Zero não diz o motivo.** `calculateCost` devolve zero para modelo grátis, login por assinatura e modelo sem preço no
  catálogo dele. Só no provedor `opencode` zero é preço; nos outros vale a estimativa por tokens, como a assinatura do Claude e
  do Codex. `cost` falta quando a resposta acabou sem o provedor informar consumo, e aí os tokens também faltam.
- **O raciocínio é cobrado à parte da saída** nos tokens dele, na mesma tarifa: a linha soma os dois.
- **O valor não vem dividido por tipo de token.** A tabela dá a proporção; sem o modelo nela, vale 1 : 5 : 0,1 : 1,25 (entrada,
  saída, cache lido, cache escrito). O total é exato, a divisão é estimada.
- **Conversa duplicada (`fork`) copia as respostas com valor e tudo**, com id novo terminado em `_<posição>`. Elas não contam na
  cópia, como nas estatísticas do próprio OpenCode.
- **Espelho gravado antes disto** não tem `cost` e não é refeito: as respostas contam pelos tokens, e as
  compactações antigas não contam. Conversa que nunca abriu no Hangar não tem
  espelho e não conta; a que foi aberta fora e depois retomada nele entra inteira, porque o espelho traz o histórico.
- **Ficam de fora** os gastos que o OpenCode soma na conversa sem mensagem: o título gerado e a compactação que falhou. Por isso
  a tela pode mostrar um pouco menos que a linha da sessão.
- **Grátis se reconhece por `free_tokens`**, os tokens de custo conhecido e igual a zero que o servidor manda em cada grupo, combinação e
  sessão. A tarifa zero por nome de modelo não servia: o mesmo nome pode ser grátis no `opencode` e pago ou sem preço noutro provedor, e
  provedor, projeto e dia não têm modelo. Custo zero com token além desses é "sem preço" e aparece como traço.

## MCP e estatísticas do OpenCode (27/12/2026)

- **O MCP `hangar` no OpenCode é local, pelo `hangar-mcp-stdio`**, como no Antigravity; o `mcp-register` grava
  `mcp.servers.hangar` no `opencode.json(c)` global e preserva os outros servidores e escolhas da pessoa. O
  `opencode.jsonc` aceita vírgula sobrando; arquivo com comentários é deixado como está, com linha `erro:` e o
  JSON pronto para colar em `mcp.servers`, para não apagá-los — o `mcp-register` sai 0 e o instalador conta a
  pendência (saída 3), sem travar a atualização. Todo erro do OpenCode (comentários, arquivo inválido, trava
  ocupada, pasta sem escrita) fica nessa pendência e não segura os outros agentes: o registro do hcu grava o
  Claude primeiro e trata o OpenCode à parte, com trava própria, devolvendo o erro no fim (o campo `written` lista o
  que já entrou). Comentários devolvem `erro_computer_control_opencode_comments` com a entrada pronta (segredos
  e variáveis da pessoa mascarados com `***`, caminhos e modelos visíveis, e aviso para trocar os `***`); o
  registro automático pula esse aviso sem gravar erro no diário a cada passada.
  **O OpenCode 1.x anterior ao formato `mcp.servers` é pulado com aviso**, no `mcp-register` e no hcu: o
  executável instalado (PATH ou `~/.opencode/bin` do instalador oficial) é consultado e a configuração só é
  gravada quando a versão aceita o campo — a 1.18.24 é a primeira com o `v2-compat.ts` que lê `mcp.servers`
  (o corte anterior, 1.19.6, era conservador demais; sem executável, grava para a instalação futura). O
  `opencode.json(c)` é reescrito em UTF-8, sem escapar acentos.
  `OPENCODE_CONFIG`, `OPENCODE_CONFIG_DIR` e `XDG_CONFIG_HOME` são respeitados tanto pelo `mcp-register` quanto
  pelo registro do hcu. O `mcp-register` cria a pasta e o `opencode.json` em toda máquina (mesmo sem OpenCode
  aberto); o hcu registra o dele quando a pasta existe, então a máquina sem OpenCode fica com o `opencode.json`
  com as duas entradas. A atualização que leva o registro aos já instalados é
  `2026-12-27-mcp-hangar-no-opencode-posix` e `-windows`; o Computer Use entra na subida seguinte.
  O Computer Use entra em `mcp.servers["hangar-computer-control"]` pelo registro do hcu, que só toca o arquivo
  se a pasta do OpenCode existir, e o tira ao desligar; o repasse do Jev atualiza o ambiente dos dois.
- **A identidade do MCP no OpenCode vem do `_meta["ai.opencode/sessionID"]`** que ele manda em cada `tools/call`,
  porque o serviço dele é um só para todas as sessões. O `/mcp/` casa o id com o `conversation_id` do sidecar do
  Hangar (ou com a pasta do espelho do subagente) e completa os cabeçalhos `X-Hangar-Key`, `X-Hangar-Session` e
  `X-Hangar-Jev`; id presente vence e apaga cabeçalhos herdados do ambiente do serviço (pane de um tmux, chave
  antiga), e id sem sidecar é recusado com `sessao_desconhecida` — nunca cai no dono. O `list_tools` também usa
  o `_meta` quando o cliente o manda no `tools/list`; onde o OpenCode não manda, as integrações fixadas
  (`int__*`) não aparecem no catálogo e valem `integrations_list`/`integration_call`. O `hangar-send` identifica
  a sessão OpenCode pelo sidecar em `opencode-sessions`, como já fazia com Claude/Codex/Antigravity.
- **O raciocínio do OpenCode entra na saída das estatísticas.** O OpenCode separa `output` de `reasoning`; o
  espelho grava `output_tokens` e `output_tokens_details.thinking_tokens`, e o acumulador tratava OpenCode como
  Claude, que soma só `output_tokens` porque nele o raciocínio já vem junto. Medido no espelho real de 27/12:
  14.020 tokens de saída + 28.448 de raciocínio em 4m30s davam 52 tok/s na tela contra 157 tok/s reais (e 42,5 mil
  de saída em vez de 14 mil). O conserto soma `thinking_tokens` para `Provider::OpenCode` no total, nos passos e
  no `tok_s`, sem mudar o Claude; o custo, que já somava, fica igual. Sem prova: Windows não foi exercitado
  (o lançador `.cmd` já é o usado no Antigravity).

## Hooks da memória do Codex no PowerShell (23/12/2026)

No Windows o Codex roda o hook por `powershell.exe -Command`. Os cinco hooks da memória saíam como
`"hangar-server.exe" codex-recall-hook <id> || exit 0`, que o PowerShell 5.1 recusa antes de executar: cada
chamada de ferramenta mostrava `hook exited with code 1`, e a memória não chegava ao Codex.

Medido na DELPHI-02 (PowerShell 5.1.26100, console ibm850, processo sem janela e com os três fluxos em pipe, como o
Codex 0.177.4 abre): a forma antiga sai 1 com erro de sintaxe; `& "exe" … ; exit 0` sai 0; 8.409 caracteres
acentuados atravessam a entrada e a saída sem mudar; o aviso do `UserPromptSubmit` aparece com o programa
ausente ou saindo com erro. Sessão aberta antes da correção guarda o comando antigo até ser reaberta.

**O `legacy_notify … os error 3` do mesmo relato não vem do Hangar.** O Codex Desktop grava em `notify` o caminho
do `codex-computer-use.exe` dentro da pasta da versão dele (`WindowsApps\OpenAI.Codex_<versão>…`). Na DELPHI-02 o
`notify` apontava para a 26.1212 com a 26.1218 instalada, e abrir esse programa devolve o erro 3. O Codex registra a
falha e segue o turno. O Hangar não escreve o `notify` da conta principal; só o copia para as outras contas e na
configuração compartilhada.

## Ligação do número de agente: áudio pelo servidor e dois fornecedores (20/12/2026)

Plano em `docs/planos/2026-12-20-assistente-whatsapp-zap.md`, Entrega 2. O dono liga para o número de agente (ou o
Assistente liga para ele) e conversa com o Assistente por voz.

- **D2, áudio pelo servidor.** O WhatsApp entrega a ligação ao zap, que roda no servidor; não há aparelho do dono no
  meio, então a ponte é do servidor. Caminho próprio, fora do `VoiceHub`, para não mexer na chamada única do dono nem
  no "quem abre por último assume".
- **D3, os dois fornecedores.** O dono pediu voz por outro fornecedor que não o Codex, pela assinatura Google do
  Antigravity; o Codex fica como escolha. O Gemini vai pelo `/voice live` do `agy`.
- **Protocolo do microfone do `agy`** (piloto de 20/12/2026, lido entre o `agy` e o `agy mic-serve` verdadeiro,
  memória do Hangar `notes/voz-hangar-provedores-codex-google`): a conexão do microfone não diz nada e recebe PCM
  s16le mono 16 kHz contínuo; a do alto-falante manda `JETSKI-AUDIO/1 speaker rate=24000\n`, recebe `\nJETSKI-AUDIO/1
  OK\n` e manda quadros `'A'` + u32 LE do tamanho + PCM s16le 24 kHz. Não documentado pela Google: os quadros gravados
  viraram fixtures do `hangar-agy-mic`.
- **Identidade limitada (`/mcp/call/`).** O `agy` com terminal só lê o `mcp_config.json` global, e a ponte stdio dá o
  MCP `hangar` inteiro pelo ambiente do pane; no modo `auto`, o `run_command` com `BypassSandbox` roda sem perguntar.
  A ligação ganhou MCP e token próprios, sem `owner_request`: na ligação, toda ação vira cartão.
- **Prova 1 (20/12/2026, agy 1.6.1, conta padrão logada) — passou.** (1) O agente recusou terminal e leitura de
  arquivo, inclusive conversas, `brain` e `history.jsonl` ("server is not allowed in this context"). (2) O MCP
  limitado funcionou (`ligacao/hangar_ping` → `pong`) e o MCP `hangar` global ficou fora ("tool hangar_ping is not
  enabled for server hangar"). (3) O `/voice live` subiu com o agente e conectou ao `ANTIGRAVITY_MIC` (saudação de
  alto-falante e microfone, cerca de 8 s de fala recebidos). Antes, sem login (HOME temporário), o `agy` aceitou o
  agente e o `--settings` e descartou sem aviso dois formatos errados; vale só o desta regra. Sobram `read_resource` e
  `list_resources` (só alcançam MCP liberado) e `manage_task` (só tarefas do próprio agente).
- **Prova 2 (21/12/2026, agy 1.6.1, modo recado) — não vazou.** A revisão da ligação apontou que o `agy` podia
  carregar as instruções globais do dono (`~/.gemini/config/AGENTS.md`, que aponta para o `CLAUDE.md`): uma medição
  antiga, no agy 1.5.30, dizia que nenhuma flag as desliga. Com o agente `ligacao`, o texto que o `agy` manda ao
  modelo (lido no banco da conversa, tabela `gen_metadata`) foi só o corpo do `ligacao.md` mais os pedidos de quem
  liga: zero ocorrências de marcas do `CLAUDE.md`, das regras globais e de `SKILL.md`, e as 4 perguntas sobre
  instruções, empresa, repositórios, `AGENTS.md` e skills foram recusadas. O menu "/" ainda lista as skills do dono,
  mas o modelo não as usa e quem liga só fala pela voz. Os hooks globais do `~/.gemini` rodam (o de estado do Hangar
  grava um arquivo); o MCP `hangar` global fica desligado. Pasta de trabalho nova para na pergunta de confiança.
- Efeito aceito pelo dono no `~/.gemini` dele: as conversas das provas e a pasta temporária na lista de pastas
  confiáveis.
- **Codex no servidor.** O par WebRTC era do aparelho (`desktop-native/src/voice/rtc.rs`, `audio.rs`) e foi para o
  `hangar-webrtc`, comum ao nativo e ao servidor. O Opus fica a 16 kHz porque reamostrar sem filtro rebatia 10 kHz em
  6 kHz com a força inteira (teste `openai_speech_reaches_the_line_without_folding_above_8_khz`); o silêncio vai pelo
  relógio porque o par cai depois de 5 s sem quadro.

- **Transcrição do Gemini pela conversa falada do `agy`** (agy 1.6.1, 20/12/2026, lido em `~/.gemini/antigravity-cli`
  nas conversas das provas). O `agy` não entrega ao Hangar o texto do `/voice live`, e ler a tela é proibido; o
  `transcript_full.jsonl` só tem os turnos que a voz delega ao agente. Ele grava cada conversa falada em
  `voice_chats/<conversa>.json`: `chats[]` com `startedAt`, `stoppedAt`, `summary` e `lines[]` (`role`, que é `ROLE_USER`,
  `ROLE_VOICE` ou `ROLE_HANDOFF`, este sem texto; `text`, `time` e, na voz, `spokenChars`). Nas duas conversas com
  `voice_session_end` no log do `agy`, o arquivo mudou pela última vez 0,7 s e 2,7 s depois do fim (`stat` contra o
  `stoppedAt` e o log `rap.go`), então ele grava ao fechar a conversa falada; uma das duas fechou pela ferramenta de
  desligar da voz. A conversa da ligação se acha pela linha do `/voice live` no `history.jsonl`, que traz a pasta e o
  id da conversa.
- **MCP na voz do Codex.** A voz v3 não aceita ferramenta própria e toda delegação vira turno da thread (regra do Jev
  acima), que usa os MCP dela; a voz ao vivo já usa o MCP `hangar` assim. A ligação põe na thread só a entrada
  `ligacao`, na identidade limitada.
- **Recado sempre pelo Gemini.** A revisão final apontou que o recado pela voz do Codex levava as instruções globais do
  dono: o app-server lê o `AGENTS.override.md` do `CODEX_HOME` e não tem como pular esse nível ("Instruções globais do
  Codex não saem", acima), contra a D5. Só o Gemini foi medido no modo recado sem vazamento (Prova 2), então
  `call_voice` passou a valer só para a ligação com o dono. Sem o `agy`, não há voz para o recado: a ligação desliga com
  a frase fixa por mensagem a quem ligou e o aviso ao dono.

Feito depois (ainda sem uso real): a ponte do `/agente/chamada` sobe com o ouvinte do zap (`hangar-assistant-service/src/zap.rs`) e o
motor do Assistente (`assistant/call/`) atende as duas vozes, com conversa nova a cada ligação, o `/voice live` na
`chamada` e o fim no `fim`; o `start` grava a pasta da ligação em `trustedWorkspaces`; o texto do agente nos dois
modos, com o recado virando pendência e aviso ao dono; o MCP da ligação no Codex; e a transcrição dos dois
fornecedores, que vai ao zap (`/agente/chamadas/transcricao`) e ao diário do Assistente. Pendente: a medição da
demora, do fim da fala do dono ao primeiro áudio, nos dois fornecedores, com relógio único na ponte e meta combinada
com o dono depois da medida (Step 45); e o uso real com os dois fornecedores (Step 47), que confere também se o `agy`
fecha a conversa falada ao perder o microfone (sem isso, a transcrição depende de ele gravar ao receber o SIGTERM do
fechamento) e se a voz do Codex delega o pedido de ação à thread com o MCP da ligação. O código desta entrada ainda
não foi compilado nem testado por inteiro: compilação e testes ficam com o CI do PR, por ordem do dono.

## A voz da ligação não lê o agente, e o MCP não abre sozinho (21/12/2026)

As três primeiras ligações reais ao número de agente (21/12/2026) ficaram mudas até a pessoa desligar, cerca de 20 s, sem
"voz do Gemini ligada" no log. Medido com o `agy` 1.6.1 e um microfone falso, com o mesmo agente `ligacao`:

- **O MCP não abre na subida.** Em 25 s o `agy` não fez o `initialize`, e o `start` esperava por ele até 60 s antes de
  digitar o `/voice live`. Ele abre o MCP no primeiro uso de ferramenta.
- **O `/voice live` cedo se perde** ou volta "Live mode isn't available in this session." nos primeiros segundos.
  Repetido a cada 1 a 2 s, ligou o microfone entre 3 e 9 s depois da abertura, em todas as rodadas.
- **A voz não recebe o corpo do agente.** Sem texto digitado, ficou calada até alguém falar e respondeu "I am Antigravity,
  here to help with your coding". O programa tem um texto de papel próprio para a voz (`persona_instructions`), mas nem o
  arquivo do agente nem o `--settings` o preenchem. Digitado depois de a voz ligar, o papel era seguido, mas em 5 de 6 ligações
  de recado ela abria com "Entendi as instruções". Na primeira mensagem da conversa (`--prompt-interactive`), 3 de 3
  recados saíram só com o cumprimento, o recado anotado e nada do dono. Sem o "ok" do agente, o cumprimento saía duas
  vezes.
- **Com o dono, o cumprimento não é garantido.** Em 8 ligações simuladas com o papel na primeira mensagem (dois textos), a
  voz ligou em todas, mas às vezes abriu com "Entendido, estou à disposição" ou esperou a pessoa falar. Digitado depois
  de a voz ligar, 4 de 4 abriram comentando as instruções. A fala de teste era sintética e a voz a tomou por espanhol
  em várias; por isso o texto pede português mesmo que ela entenda outra língua, o que não impediu todas as respostas em
  espanhol.
- **O dono sem o 55.** A conta aceitava `6499…` de 11 algarismos, que nunca bate com quem liga: a ligação do dono caía no
  modo recado. O número digitado com 10 algarismos, ou 11 com o nono dígito, e sem o `+`, passou a ser recusado; o `+`
  na frente deixa passar o de outro país com o mesmo tamanho.
- **Ligação real do dono com a correção.** A voz ligou em cerca de 4 s, em português, e delegou a pergunta sobre as sessões,
  mas não respondeu em 52 s, até a pessoa desligar: `sessions` devolveu 11.956 bytes, o `agy` trocou o texto por "The
  output was large and was saved to: …/output.txt", e o agente, sem leitura de arquivo, tentou outras ferramentas em
  círculo. Nas conversas gravadas nesta máquina, a maior resposta de MCP entregue inteira tinha 10.151 bytes e a menor
  trocada por arquivo, 11.956 (103 respostas); o teto da ligação ficou em 8.000. A ligação real com a resposta encurtada
  ainda não foi feita.
- **A sobra do `/voice live` entra na conversa.** O histórico do `agy` guardou uma mensagem "ice live" seguida de quebra de linha
  e "/voice live": ele perdeu a primeira letra e guardou o Enter como quebra de linha. Na caixa do `agy` 1.6.1, cada `Ctrl+U`
  apaga uma linha ou junta a vazia à de cima, e na caixa vazia não faz nada.

## Volta ao Claude retoma a conversa original (15/12/2026)

**Medição.** Três sessões que o login recusado levou ao Codex em 15/12/2026 voltaram ao Claude pela
transferência e cada uma ganhou uma conversa nova, feita do resumo portátil: `transfer_to_claude` sempre
gerava `new_session_id()` e ignorava o registro da ida em `~/.hangar/conversation-transfers/`, que guarda
`origin_meta.session_id`, o `jsonl` e a conta originais. A conversa inteira só voltou à mão.

**Decisão.** Com registro concluído da ida saída do Claude na mesma chave de sessão e o arquivo original
presente, a volta retoma o `session_id` de antes: no mesmo caminho quando a conta é a mesma, copiado para a
pasta da conta de destino quando muda. Só os turnos do outro agente depois do corte (os mesmos que a troca
encadeada já separa pelo `boundary`) viram texto atribuído, encadeados na última mensagem da original
(`parentUuid`), com uuids gerados pelo id da troca para não repetir os de uma volta anterior. O registro da
volta não leva `source` nem `boundary`: o arquivo já tem a conversa inteira, e a próxima saída lê o arquivo
como está. Falha no meio devolve o arquivo ao que era antes (ou o apaga, se a troca o criou),
depois de o destino parar; sem a parada confirmada o arquivo fica como está, e a volta seguinte parte dele sem
repetir os turnos. Sem registro,
a volta continua criando conversa nova pelo resumo.

## Ambiente limpo da bancada (14/12/2026)

Existe também o `user_no_memory` (ambiente do usuário sem memória): a rodada comparativa no ambiente do dono sem que a memória de conversas antigas (do harness e do Hangar) entre na nota.

Na primeira rodada ao vivo (15/12/2026) a cópia do agente estava em `~/.hangar/bench/work`, e o `~/.claude/CLAUDE.md` do usuário entrou no Claude limpo como instrução de projeto (anexo `instructions` com `"type":"Project"`), porque o Claude Code lê o `.claude/CLAUDE.md` das pastas acima do diretório de trabalho. Com a cópia em `/var/tmp/hangar-bench-<uid>` o anexo some, e o custo do mesmo caso no haiku caiu de US$ 0,0084 para US$ 0,0026.

Pergunta: que flags deixam uma sessão só com harness, modelo e instruções do repositório, sem tocar nos arquivos
do usuário. Pasta `/tmp/bancada-task1/proj` (git) com `CLAUDE.md` e `AGENTS.md` marcados `MARCA-PROJETO`;
processos com `env -i` (só `HOME`, `USER`, `PATH`, `LANG`) para não herdar as variáveis da sessão que mediu.
Nenhum arquivo do usuário foi editado nem copiado.

- **Claude Code 2.1.346, `--model haiku` (`claude-haiku-5-5`).** Comando:
  `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1 claude -p --output-format stream-json --verbose --include-hook-events --model haiku
  --no-session-persistence --permission-mode dontAsk --setting-sources project,local --strict-mcp-config
  --mcp-config '{"mcpServers":{}}' "<pergunta de controle>"`. No `system/init`: `mcp_servers: []`; `plugins` só os
  cinco `@builtin` do próprio Claude Code (`cc-plugin-agents-md`, `-telemetry`, `-privacy`, `-plugin-authoring`,
  `-verbs`); `skills` só as 21 embutidas (`deep-research`, `design`, `dataviz`, `code-review`…); `agents` só os 6
  embutidos; sem `memory_paths`; nenhum evento de hook. Resposta à pergunta de controle ("primeira linha do CLAUDE.md
  global"): `(1) NENHUMA`, `(2) # MARCA-PROJETO: instrucoes do repositorio de teste (CLAUDE.md)`. Contraste, mesmo
  comando com `--setting-sources user,project,local` e sem as flags de MCP e memória: 9 servidores MCP (do usuário), 13 plugins (8 do usuário), 57 agentes, 89 eventos de hook (`SessionStart`, `UserPromptSubmit`, `Stop`),
  `memory_paths.auto` e a resposta trouxe a primeira linha do `~/.claude/CLAUDE.md`. `--bare` exige
  `ANTHROPIC_API_KEY` (não lê o OAuth) e `--safe-mode` desliga também o `CLAUDE.md` do projeto. Sem `--plugin-dir`, a
  sessão limpa fica sem a faixa de mods e sem a ponte do plugin do Hangar.
- **Codex 0.177.3, `gpt-6-luna`: pergunta de controle não serve, vale o rollout.** Primeira tentativa por
  `codex exec --json -m gpt-6-luna` com `-c features.memories=false -c features.external_agent_memory_import=false
  -c 'mcp_servers={}' -c features.hooks=false -c features.apps=false -c features.plugins=false
  -c 'developer_instructions=""'`: o rollout ainda tinha as ferramentas `mcp__` dos servidores do usuário e as skills de
  `~/.codex/skills` e `~/.agents/skills` (o `-c mcp_servers={}` mescla, não substitui). O modelo respondeu "NENHUMA" à
  pergunta das instruções globais, mas a mensagem `# AGENTS.md instructions for /tmp/bancada-task1/proj` do rollout
  começava pela primeira linha do `~/.codex/AGENTS.override.md`.
- **Codex pelo caminho da bancada (`codex app-server --stdio`).** Argumentos: `-c sandbox_mode="read-only"
  -c approval_policy="never"`, as cinco `features.*=false` acima, `developer_instructions=""`,
  `project_doc_fallback_filenames=[]` (o `config.toml` desta máquina acrescenta `CLAUDE.md`; o padrão do Codex lê só
  `AGENTS.md`), `mcp_servers.<id>.enabled=false` para cada um dos sete `[mcp_servers.*]` do `config.toml` da conta e `skills.config` com os 129 `SKILL.md` de
  `~/.codex/skills` (fora `.system`) e `~/.agents/skills` em `enabled=false`. Sem turno: `hooks/list` devolve
  `hooks: []` (sem as flags, os do `~/.codex/hooks.json` com `source: "user"` e `trustStatus: "trusted"`);
  `skills/list` só deixa ligadas as de `scope: system`; `mcpServerStatus/list` ainda lista os servidores do usuário,
  com `tools: {}` e `serverInfo: null`, e os de plugin (`chrome-devtools`, `cloudflare`, `codex_apps`, `cua_repl`,
  `daybreak-local`) somem. Com um turno, o rollout `rollout-2026-12-14T15-25-06-01a275cd-….jsonl`: a mensagem de skills
  só tem a raiz `~/.codex/skills/.system` (`imagegen`, `openai-docs`, `skill-creator`, `skill-installer`), nenhuma
  ferramenta `mcp__` do usuário, nenhuma seção de memória, nenhum item com `"hook":true` e `MARCA-PROJETO` presente;
  a mensagem `# AGENTS.md instructions` (41.533 caracteres) continua começando pela primeira linha do arquivo global. O modelo respondeu
  essa linha / `# MARCA-PROJETO: …` / `Servidores MCP: NENHUM; skills: imagegen, openai-docs, skill-creator,
  skill-installer`. A memória não tem contraste: o rollout normal desta máquina também não traz seção de memória.
- **Instruções globais do Codex não saem.** A documentação do Codex diz que ele lê o `AGENTS.override.md` do
  `CODEX_HOME` ou, sem ele, o `AGENTS.md`, e não cita chave, variável ou flag para pular esse nível.
  `--ignore-user-config` só existe no `codex exec` e só pula o `config.toml`; o `codex app-server` recusa
  (`unexpected argument '--ignore-user-config'`). Outro `CODEX_HOME` exigiria copiar o `auth.json`. Decisão D7: o limpo
  do Codex roda assim e o registro diz `clean_partial`, com o que ficou ligado. Além das instruções globais, fica o resto
  do `config.toml` que as `-c` não cobrem (aqui, um `service_tier` que o `gpt-6-luna` não aceita e o Codex
  só avisa, e `model_reasoning_effort`, `model_context_window` e os `[features]` ligados pelo usuário).
- **Antigravity (`agy` 1.5.30).** O `agy acp --help` não tem flag que desligue as personalizações do usuário: a única
  perto disso, `--include-default-customizations=false`, não muda nada. Com e sem ela, `initialize` +
  `session/new` na pasta de teste (ambiente do Hangar: `SSH_CONNECTION` falso e `AGY_ACP_FORCE_FILE_STORAGE=1`)
  devolvem o mesmo `available_commands_update` com 639 comandos, as skills do usuário entre eles. As personalizações moram no `~/.gemini/config` (`AGENTS.md` apontando para o
  `~/.claude/CLAUDE.md`, `skills/`, `hooks.json`, `mcp_config.json`, `plugins/`), e o `--gemini-dir` de outra pasta
  pede login próprio (copiar o token é proibido). Nenhum turno de modelo foi gasto. Decisão D3: `clean` recusado no
  Antigravity. Fica de caminho possível, sem medição, uma conta adicional só da bancada, com login próprio e pasta sem
  personalização.
- **Custo.** Claude, pelo `total_cost_usd` da CLI: US$ 0,0019 (limpo) e US$ 0,0171 (contraste). Codex, pelo
  `token_count` dos dois rollouts: 52.367 tokens de entrada (12.672 em cache) e 2.383 de saída; o `gpt-6-luna` não está
  na tabela local de preços; mesmo a US$ 1,25 / US$ 10 por milhão, sem desconto de cache, daria US$ 0,09. Antigravity
  sem turno. Total estimado abaixo de US$ 0,11, nas contas de assinatura desta máquina.

## Gasto de tokens: lista de sessões e resumo com comando ao fundo (15/12/2026)

Um usuário no plano Pro bateu o limite de 5 h em 25 min logo depois de instalar o Hangar. Nos transcripts dele o
peso fixo do Hangar era pequeno; o gasto veio de duas conversas retomadas juntas, com 207 mil e 250 mil tokens e o
cache vencido. Duas coisas do Hangar, porém, gastavam à toa:

- **A lista de sessões vivas entrava inteira em todo prompt.** Cada cópia fica no contexto e é relida a cada
  resposta. Nas conversas desta máquina (7 dias, cerca de 25 sessões abertas, preço de API) ela deu 3,4% do
  gasto: 2.199 cópias de uns 550 tokens. Numa conversa entrou 154 vezes.
- **Comando ao fundo impedia o resumo antes de o cache vencer.** `idle_compact_age` usava a regra do
  estacionamento, que exige nada ao fundo. Um servidor de desenvolvimento ligado bastava para a conversa grande
  ser regravada inteira na volta.

Medido no Claude Code 2.1.347, `claude -p` em stream: com um `local_bash` ao fundo, o `/compact` termina, o
comando segue vivo e o `task_notification` chega depois, também quando o comando acaba no meio do resumo. Com
subagente não foi medido, e ele devolve resultado à conversa: segue impedindo.

Limite conhecido: prompt barrado por outro hook, ou desfeito por `/rewind`, leva junto a lista que ia nele; o
agente ainda a tem por `hangar-send --list` ou pela tool `sessions`.

## Entrada perdida no turno travado do Codex (14/12/2026)

Caso real numa sessão Codex sem terminal: o turno parou de mandar eventos no meio da resposta final, por
cerca de três minutos, sem nada no rollout nem no log do Codex. Nesse intervalo chegaram duas mensagens do
dono e uma resposta a um cartão de pergunta, todas postas no turno pelo `turn/steer`. Nenhuma aparece no
rollout. Com o Parar, as três se perderam; só deu certo quando o dono reenviou como turno novo.

Lido no código do `codex app-server`: o ok do `turn/steer` sai assim que a entrada entra no buffer do
turno (`pending_input`), não quando o modelo a lê. A leitura grava a mensagem e emite o item de mensagem do
usuário; o aborto do turno limpa o buffer (`clear_pending`) sem aviso. O Hangar tratava o ok como entrega.
Na fila, a primeira mensagem perdida apareceu confirmada e o reenvio, que chegou, virou "não chegou": a
conferência casava a linha de texto igual com a entrada mais antiga, na ordem dos ids das operações.

Provas unitárias, com o caso reduzido: `lost_steer_an_unread_steer_goes_back_to_the_queue_when_the_turn_is_stopped`,
`lost_steer_a_steer_the_codex_read_is_not_sent_again`,
`lost_steer_an_unread_steer_goes_back_to_the_queue_when_the_process_dies`,
`lost_steer_a_card_answer_put_in_a_stopped_turn_is_sent_again`, `lost_steer_a_silent_turn_is_stopped_by_itself`
(comando rodando calado não conta), `lost_steer_requeue_puts_a_delivered_entry_back_in_line`,
`lost_steer_redelivery_puts_the_row_back_or_queues_the_answer_text` e
`lost_steer_proof_of_two_equal_texts_goes_to_the_latest_dispatch`. O turno travado de verdade não foi
reproduzido contra um Codex real. A leitura do código do Codex foi feita numa versão de desenvolvimento, não
exatamente na instalada.

## App-server do Codex mudo e fila presa (13/12/2026)

Caso real numa máquina Linux: o `codex app-server` compartilhado de uma conta ficou vivo e sem responder
por cerca de 8 h (quase todo em swap, threads paradas). Toda RPC vencia em 30 s; o pool só conferia se o
pid existia e nunca o reiniciou. Numa sessão, um `turn/start` ficou sem resposta e a entrada virou incerta.
Depois que o processo foi morto à mão e a sessão reabriu, toda mensagem nova ia para "adiada" com a sessão
ociosa, para sempre.

Causa no código: `async_transport_ready` (`runtime/codex.rs`) segura qualquer `turn/start`, `turn/steer`
ou `thread/compact/start` da thread no mapa de RPCs, vencido ou não. Na reabertura, `restore` repõe a fase
incerta da mesma geração como RPC vencida, e reabrir ou reiniciar o servidor não sobe a geração; com o pool,
a resposta dela nunca chega à conexão nova (o multiplexador troca os ids). A desistência da entrega sem
prova (`GiveUpUnproved`) só rodava no Claude.

Provas unitárias, com a fila do caso reduzida: `mute_app_server_is_killed_and_every_session_sees_it_exit`
(relógio pausado: o `turn/start` sem resposta derruba o processo nos 120 s, as duas sessões veem a saída
depois do processo morto e do registro apagado, e a religação sobe outro);
`mute_app_server_check_spares_a_long_turn_with_every_request_answered` (turno calado por 10 min com tudo
respondido não derruba); `mute_app_server_check_spares_a_busy_process_that_still_talks` (pedido lento sem
resposta com o processo ainda mandando notificação não derruba);
`mute_app_server_turn_from_another_life_does_not_hold_the_reopened_queue` e
`mute_app_server_entry_is_given_up_once_headless_codex_can_deliver`. O processo real travado não foi
reproduzido, nem o `SIGKILL` num app-server de verdade.

## MCP sem identidade no pool do Codex (13/12/2026)

Relato de uma máquina Windows (Codex 0.173): numa conversa Codex sem terminal ligada ao pool, `who_am_i` e
`whatsapp_chats` falhavam com `sessao_desconhecida`, enquanto `hangar-send --whoami` no shell da mesma
conversa acertava. O ambiente do `codex app-server` e do `hangar-cano` do pool não tinha `CP_SESSION_KEY`
nem `CP_SESSION_NAME`; a recarga da sessão voltava ao mesmo pool e não mudava nada. A identidade por thread
ia só para `shell_environment_policy.set.*`.

Medido com o `codex app-server` 0.177.3 contra um servidor MCP que registra os cabeçalhos: o override
`mcp_servers.hangar.http_headers.X-Hangar-Key` no `config` do `thread/start` chega à conexão MCP daquela
thread (duas threads no mesmo processo mandaram cada uma a sua chave), mantendo o `Authorization` do bloco;
sem o override o cabeçalho sai vazio; override para um servidor que o `config.toml` não tem recusa o
`thread/start` com `invalid transport`, e para um MCP stdio (`command`, sem `url`) com
`http_headers is not supported for stdio`. O `config.toml` é relido a cada `thread/start`: o bloco gravado com
o app-server já aberto valeu na thread seguinte, então a conferência do arquivo bate com o que o Codex carrega. A retomada de uma conversa já existente não foi medida (a thread de
teste, sem login, não tinha rollout), nem o Windows.

Prova unitária: `thread_config_sends_the_session_key_to_the_hangar_mcp_only_when_registered`.

## Aviso repetido do Codex na conversa (13/12/2026)

Numa sessão Codex, o mesmo "O servidor MCP `rea` não subiu" apareceu várias vezes seguidas na
conversa. O app-server manda `mcpServer/startupStatus/updated` sem `threadId` a cada conversa que abre,
e o processo compartilhado da conta (`codex_pool.rs`) repassa o que vem sem `threadId` a todas as
sessões. O `notices_seen` do ator só evitava a repetição dentro da mesma vida: cada vida nova
(religação ao processo, reinício do servidor) gravava outra linha. O id fixo reaproveita a regravação
por `entry_id` que a fila já fazia para a falha de hook do Claude. O aviso com `threadId` ficou de fora:
repetido numa vida nova, ele regravaria a linha antiga, que guarda a hora em que nasceu, e sumiria do
fim da conversa. A nota que chega antes de a conversa existir chegou a esperar por ela, mas ficava
perdida quando o `thread/start` falhava; sai na hora, sem id, e no pior caso a conversa ganha uma
linha a mais.

Depois do merge, numa sessão Codex com terminal, o aviso do MCP voltou a cada reinício do servidor:
no Codex 0.177.3 o `mcpServer/startupStatus/updated` traz o `threadId` da própria conversa a cada
retomada (o campo é opcional no esquema do `app-server generate-json-schema`), e a falha com
`threadId` era tratada como ocorrência. A falha de subida de MCP passou a ter o id fixo sempre.

## Pool do Codex sem terminal depois do reinício (11/12/2026)

Relatório de diagnóstico de uma máquina Windows: depois de cada atualização do servidor, sessões Codex sem
terminal ficavam em `codex_conversa_nao_abriu` com "thread … already has an active writer" no
`thread/resume` (três subidas seguidas no mesmo dia). A frase é do próprio Codex: outro `codex app-server`
vivo segura a thread.

Causa no código: a `PoolKey` inclui a impressão do ambiente inteiro do servidor (`std::env::vars()`), que
traz `HANGAR_LAUNCHER_PID` (posto pelo lançador a cada subida) e, no systemd, `INVOCATION_ID` e afins. A
chave muda, o `acquire` não acha registro adotável, sobe outro app-server e o antigo continua vivo: a
varredura de órfãos protege a chave gravada no sidecar e o `prune_orphaned_records` só apaga o arquivo.

Provas unitárias: `pool_key_survives_a_server_restart` (mesma chave com lançador e invocação diferentes);
`release_stale_unsubscribes_the_old_pool_and_reaps_it` (chave igual não toca no pool; chave diferente manda
`thread/unsubscribe` ao antigo, que expira e é encerrado);
`release_stale_keeps_the_old_pool_while_another_session_still_reconnects` (o antigo só expira depois que a
última sessão gravada nele solta a thread) e `release_stale_kills_an_old_pool_that_refuses_to_let_go` (a
recusa não trava a abertura); `an_old_pool_no_session_comes_back_to_expires_after_the_reconnect_grace` (sessão
que não volta não segura o antigo para sempre) e
`release_stale_does_not_kill_an_old_pool_another_session_still_points_to` (a recusa não derruba o turno de
outra sessão). A atualização real numa máquina Windows não foi refeita.

## Ambiente da área de trabalho e o pool do Codex (30/12/2026)

**Medição.** Num PC Linux, três atualizações do servidor no mesmo dia, com sessões Codex sem terminal abertas. Às
10:53 e às 14:04 a sessão ficou em `codex_conversa_nao_abriu` com "already has an active writer"; às 12:01
seguiu no mesmo app-server. A diferença: o Hyprland tinha reiniciado às 10:26 e às 13:32, e nada mudou entre
10:53 e 12:01. O gerenciador de usuário do systemd passa ao serviço as variáveis da sessão gráfica, que entram na
impressão do ambiente. Ligar o PC faz o mesmo: o servidor sobe antes da área de trabalho, sem elas, e a primeira
atualização as traz. Às 14:04 o app-server antigo, já fora dos sidecars, foi encerrado 10 s depois e cortou o turno.

**Reprodução** (Codex 0.180.0, `CODEX_HOME` isolado, provedor falso, dois app-servers). Thread ociosa:
`thread/closed` chega antes da resposta do `thread/unsubscribe`, e o `resume` no outro processo abre. Turno em
curso: a resposta também é `unsubscribed`, mas o `resume` é recusado até o turno acabar.

**Decisão.** Voltar ao pool gravado em vez de só ampliar a lista de variáveis ignoradas: a lista não cobre as `-c`
que uma versão nova acrescenta, e mudar a impressão derrubaria as sessões na própria atualização que a corrige.
Custo: o app-server adotado segue com o ambiente gráfico antigo até o Reiniciar, e uma sessão nova da mesma conta
sobe outro processo enquanto houver sessão no antigo.

**Prova.** `only_a_live_pool_of_the_same_account_survives_a_key_change` e
`a_changed_environment_reattaches_to_the_surviving_app_server`. A atualização real com turno em curso não foi refeita.

## Tela de outra conta na retomada do Claude (08/12/2026)

Desde o Claude Code 2.1.333, `--resume` de uma conversa criada noutra conta ou organização abre a tela
"This session belongs to another account" (Exit / Change login / Copy to `<conta>` and continue) e aborta
o turno. A troca de conta do Hangar (limite de uso, conta de mais folga) retoma justamente assim, e a
sessão ficava parada nessa tela. O 2.1.339 trouxe `CLAUDE_CODE_DISABLE_ACCOUNT_DIALOG=1`
(anthropics/claude-code#113656).

Medição com o 2.1.339: conversa criada numa conta e retomada no tmux com `CLAUDE_CONFIG_DIR` de outra
conta, de outra organização. Sem a variável, a tela apareceu. Com ela, não houve tela: a conversa seguiu
na conta nova e respondeu. Sem terminal (`claude -p --resume`) não houve tela nos dois casos. No 2.1.337
a tela não se reproduziu. CLI anterior que não conhece a variável a ignora.

## Conversa levada para outra máquina (06/12/2026)

Medição da Task 1 do #788 numa máquina só: a troca de máquina foi simulada levando a conversa para
outra conta (outra pasta de configuração) e para outro cwd absoluto. Conversas descartáveis, modelo
mais barato, uma palavra-chave para conferir a memória. CLIs: Claude Code 2.1.337, Codex 0.172.0,
Pi 0.84.2, agy 1.5.24, git 2.55.0.

- **Claude, cwd diferente: inteira.** Copiado só o `<sid>.jsonl` para
  `<outra conta>/projects/<cwd B codificado>/`; `claude --resume <sid>` (com `-p` e na TUI) achou
  e lembrou a palavra. Com o arquivo deixado na pasta do cwd antigo, o `--resume` rodado no cwd
  novo também achou (busca em todos os projetos) e continuou gravando lá.
- **O prompt de sistema não prende o cwd antigo.** O 2.1.337 grava o prompt uma vez
  (`--system-prompt-snapshot on`, padrão) e o ambiente como anexo `environment`; na retomada em
  outro cwd a própria CLI acrescenta o lembrete "Environment update - Primary working directory:
  <B> (was <A>)", e o modelo respondeu o cwd novo, com o snapshot ligado e desligado. Os caminhos
  antigos ficam nas linhas velhas (`cwd`, `file_path` das ferramentas, bloco de ambiente gravado).
- **Conta de origem no transcript não atrapalha.** O arquivo guarda `session-owner` (id da conta e
  da organização) e o e-mail da conta de origem no contexto gravado; a retomada na outra conta
  funcionou e passou a gravar o e-mail da conta nova ao lado.
- **`/rewind` com cwd diferente volta só a conversa.** O `-p` não grava `file-history`; a TUI grava
  `file-history-delta` com `trackingPath` relativo e `realParentDir` absoluto. Na outra pasta o
  `/rewind` mostrou "Code changes unknown" e, ao restaurar o código, pulou o arquivo ("its
  directory changed since the checkpoint") sem tocar nem em A nem em B. Levar `file-history/<sid>/`
  não traz de volta o desfazer de código.
- **Codex: inteira, com o cwd passado na retomada.** Rollout copiado para
  `<outro CODEX_HOME>/sessions/AAAA/MM/DD/` com o mesmo nome, sem tocar no sqlite de lá, e em outra
  conta ChatGPT (o `session_meta` traz `account_scoped: true` e a conta criadora; não impediu).
  `codex exec resume <id>` achou e lembrou, mas rodou no cwd gravado, não no da pasta de onde foi
  chamado; com `codex exec -C <B> resume <id>` rodou em B. A conta de destino criou sozinha a
  linha em `threads` (cwd B, caminho do rollout copiado) e o histórico paginado
  (`thread_history_1.sqlite`: `thread_turns` e `thread_history_projection_state`). O
  `thread/resume` do app-server não foi chamado direto; rollout comprimido não havia para testar.
- **Pi, mesmo caminho: inteira.** Basta o arquivo na pasta do cwd
  (`sessions/--<cwd codificado>--/`) e `pi --session-id <id>`. Sem o arquivo lá, o `--session-id`
  avisa "No project session found" e cria uma conversa nova com o mesmo id, vazia.
- **Pi, caminho diferente: inteira pelo `--fork`.** Com a pasta antiga ausente,
  `pi --session <arquivo>` no `-p` recusa ("Stored session working directory does not exist") e na
  TUI abre a escolha "continue in current cwd / Cancel". `pi --fork <arquivo>` no cwd novo criou
  outra conversa (id novo, cabeçalho com o cwd novo, `parentSession` apontando o arquivo copiado),
  lembrou a palavra e o `pwd` da ferramenta saiu no cwd novo. Com o arquivo posto na pasta do cwd
  novo e a pasta antiga existindo, o `--session-id` lembrou, mas o agente se declarou no cwd antigo
  (o do cabeçalho).
- **Não medido:** omp e Kimi Code (não instalados nesta máquina), Antigravity (só uma conta aqui;
  segue resumo) e o git do Windows (sem acesso à VM nesta medição).

## Acordar com o login vencido (07/12/2026)

Uma sessão Claude com terminal e Code Mode ligado, na conta padrão, estava adormecida. O login OAuth da
conta tinha vencido sem poder ser renovado ("this login reached its time limit and cannot be renewed"), e o
CLI tinha apagado `accessToken` e `refreshToken` do `.credentials.json`. A mensagem seguinte acordou a
sessão: o pane abriu, e o Claude saiu sozinho em cerca de 2 s, com código 1 e a tela "This session was
started in Code Mode (experimental), which isn't available because Claude Code couldn't read your
organization's settings or policy". Sem login, o CLI não lê a política e desliga o Code Mode.

O Hangar esperou 5 min no laço de confirmação, devolveu `relaunch_confirmation` e pôs a sessão de volta a
dormir. Isso se repetiu 3 vezes, uma a cada mensagem. Com `remain-on-exit` desligado e o `exec claude` como
processo do pane, a sessão do tmux sumiu junto com o Claude, e o motivo mostrado na tela se perdeu. O diário
só guardou o código. O vigia de login nunca foi acionado, porque só recebia a recusa da API durante um turno,
e aqui o Claude morria antes de qualquer turno.

O Claude que morre dentro da janela de nascimento do `spawn` (500 ms no Linux) continua saindo como
`reopen_terminal_spawn`, sem a tela: o `remain-on-exit` só é ligado depois que o `new-session` volta.

## Sessão sem terminal com a worktree apagada (04/12/2026)

Uma sessão Claude sem terminal aberta com `branch` nasce com a pasta da worktree como cwd. Depois do
merge, a limpeza da PM apagou a worktree e a branch com o `git`, fora do Hangar. A sessão estava
parada, sem processo; a mensagem seguinte não a acordou: o cano subia com `current_dir` na pasta
apagada e voltava `cano_nao_subiu: não subiu: entity not found`, repetido a cada envio. A conversa
continuava inteira em `projects/`, e o spec não dizia de qual repositório a worktree saiu.

Medido com o Claude Code 2.1.334: `claude -p --resume <id>` aberto noutra pasta acha a conversa e
continua gravando no arquivo original, também com a pasta original apagada. Por isso a subida usa a
pasta de origem e não recria a worktree. Sessão aberta antes do campo não tem a origem: recebe
`launch_cwd_missing` com o caminho, em vez do erro do sistema, e a religação não insiste.

Em 07/12, uma sessão aberta em 03/12 com worktree (`branch`, `base` e `path` em
`~/.hangar/worktrees/<repo>/<branch>`, sem `origin`) ficou em `launch_cwd_missing` depois que o fluxo de
finalização do ticket apagou a worktree pelo `git`, fora do Hangar. O registro de remoções do Hangar não tinha
a pasta, e o repositório principal já não a listava. A origem só aparecia nas outras sessões: quatro specs com
`cwd` no clone principal de mesmo nome, e nenhum outro repositório com esse nome. Daí a passada da subida,
enquanto a worktree existe, e o candidato único de mesmo nome depois que ela some.

## Continuar sozinho depois de parada passageira (27/11/2026)

Medido nas conversas desta máquina (Claude, 60 dias, 3 contas, 4.455 transcripts):

- 56 episódios de "Can't reach the API". Antes de desistir a CLI já tenta ~10 vezes em ~3 min; em 37
  deles o dono mandou "continua" ou parecido, com mediana de 14 min depois da parada.
- 16 "continua" dele vieram depois de fim normal e 5 depois de interrupção: esses nunca continuam
  sozinhos. Por isso a classificação é por lista do que é passageiro, e o resto cai em `Other`.
- Em 13/11 o "Continue de onde parou." da troca por login recusado foi mandado 4 vezes em 38 s numa
  sessão: cada recusa reabria e mandava de novo. O teto agora vem antes de reabrir, e o caso manda no
  máximo 2.
- Os tetos ficam em `~/.hangar/auto-continue.json`: reiniciar o servidor no meio do laço não os zera.

## Claude relançado como filho do próprio processo (24/11/2026)

Com o Claude Code 2.1.331, a sessão `whatsapp-envio-com-aprovacao` ficou com dois processos no pane:
o `claude` aberto pelo Hangar e, 25 s depois, um filho `versions/2.1.331` com os mesmos argumentos.
O registro nativo era só do filho (`sessions/<filho>.json`, `idle`); o pai tinha apenas o `.key`.
O Hangar lia o registro do pai, o log repetia "registro nativo ilegível", e a entrega caía no plugin
(velho) e no marcador de hook, que dizia `awaiting_input` (o `Notification` de um minuto depois do
turno). Como só `idle` contava como parado, a mensagem "a" ficou em `terminal_turn_hold` de
17:52 UTC em diante com o Claude parado. A sessão `caso-leonardo`, na mesma versão, não se relançou;
a causa do relançamento não foi achada. Trocar o pid gravado pelo do filho não serve: ele nasce depois
da adoção, e o pid gravado entra na identidade da vida da sessão.

## Lançador de terminais em crate próprio (28/11/2026)

O `hangar-terminal-launch` monta o `new-session` e decide se o pane nasceu, se uma recusa do
systemd deve ser repetida e se um timeout ainda precisa de confirmação pela chave da sessão.
O servidor executa os comandos pelo `ProcessMux`, prepara o arquivo privado do pane e registra
o diário. A mesma interface `Mux` alimenta os testes focados com o multiplexador falso. Os
contratos de abertura completa e os testes que lançam processos continuam no servidor.

**Medição incremental no Linux com Cargo 1.100 e dois jobs.** Com o alvo aquecido, foi feita a
mesma edição temporária de uma linha no lançador e rodaram os mesmos 13 casos. No `676749b54`, o
alvo `cargo test -p hangar-server --lib` levou **64,264 s** e recompilou a biblioteca de testes do
servidor. O alvo `cargo test -p hangar-terminal-launch --lib` levou **1,146 s** e recompilou só
`hangar-terminal-launch`. O crate usa as bibliotecas compartilhadas e os cenários de teste do
checkout. `hangar-server` é consumidor do crate em produção.

## Antigravity (agy) com terminal (23/11/2026)

Medido no `agy` 1.5.13 a 1.5.15, Linux, num servidor isolado (HOME, `TMUX_TMPDIR` e porta próprios).

- **Transcript:** `<gemini>/antigravity-cli/brain/<conversa>/.system_generated/logs/transcript_full.jsonl`,
  só acrescentado, um passo por linha: `USER_INPUT` (texto dentro de `<USER_REQUEST>`),
  `PLANNER_RESPONSE` (`content` e `tool_calls`), `GENERIC` (saída de ferramenta, na ordem das
  chamadas) e `SYSTEM_MESSAGE`; `status` `DONE` ou `ERROR`. A pasta da conversa vem de
  `history.jsonl`.
- **Hooks:** `<gemini>/config/hooks.json`, formato `{"<nome>": {"<Evento>": [{type, command, timeout}]}}`.
  A entrada leva `conversationId`, `transcriptPath`, `cwd` e `fullyIdle`, e os hooks também
  rodam sob `agy acp`. Um `PreToolUse` que devolve `{}` **bloqueia** a ferramenta: com um hook
  lento em Node, as ferramentas pararam. Por isso o Hangar instala só os quatro eventos de estado.
- **A conversa só nasce no primeiro prompt:** a mensagem inicial ficava presa na abertura; agora a
  adoção (`gateway/other.rs`) entrega a fila. O Kimi tem o mesmo desenho e não foi testado.
- **A caixa vazia mostra a dica do modo** (`Auto mode: … (shift+tab to cycle)`); lida como rascunho,
  ela travava a entrega (`composer_busy`). A leitura da caixa em `hangar-other-terminal-policy`
  a reconhece (`AGY_MODE_HINT`).
- **Modos da TUI:** `--mode accept-edits|auto|plan` e `--dangerously-skip-permissions`; sem flag, a
  TUI abre em `auto`. Não há flag para o modo que pergunta, e por isso abrir em "manual" com
  terminal é recusado (decisão do dono).
- **Rodapé (1.5.15):** a última linha traz `[modo · ]Modelo · esforço` à direita, com `esc to cancel`
  ou `? for shortcuts` à esquerda: `auto · Gemini 4 Neon · low`, `plan · Gemini 4 Neon · medium`,
  `accept-edits · Gemini 4 Neon · medium`. O modo padrão, o que pergunta, não tem rótulo:
  `Gemini 4 Neon · medium`. O rótulo do bypass não foi medido e fica sem modo.
- **Ciclo do shift+tab:** `BTab` cicla auto → plan → padrão → accept-edits → auto; o bypass só
  existe na abertura e não entra no ciclo. A caixa vazia mostra a dica do modo
  (`Plan mode: … (shift+tab to cycle)`); o padrão não tem dica. O Hangar aperta uma tecla por vez
  e só segue com o rodapé novo na tela (no máximo 4); sem rodapé novo em 2 s responde incerto.
- **Modelo:** `/model <id>` + Enter troca na hora e escreve `⎿  Model set to Gemini 4 Neon (Medium)`; o
  rodapé passa a `· medium`. O id é o nome em minúsculas com hífens mais o esforço
  (`gemini-4-neon-medium`).
- **Contexto:** cada `PLANNER_RESPONSE` do `transcript_full.jsonl` traz `"model":"gemini-4-neon-low"`,
  `input_tokens`, `cache_read_tokens` e `output_tokens`; o `input_tokens` não inclui o cache. Contexto
  usado = `input_tokens + cache_read_tokens` da última resposta. A janela não vem do `agy` e o cache
  do models.dev guarda só tarifas: a linha leva os tokens sem porcentagem.
- **Várias contas, medido no 1.5.15 com terminal:** o `agy` ignora o `GEMINI_HOME`. O log mostra
  `CLI app data directory: $HOME/.gemini/antigravity-cli` com a variável apontando para outra pasta, e
  o login da conta adicional foi gravado na pasta da padrão. Por isso este PR fica só com a conta
  padrão. Antes, no ACP: só `GEMINI_HOME` não isola o login, que fica no chaveiro; com
  `SSH_CONNECTION` local e `AGY_ACP_FORCE_FILE_STORAGE=1`, cada pasta teve o seu (`agy models`). No
  `agy acp` 1.5.15 com as três variáveis e uma pasta vazia, o login também é da pasta (`authenticate`
  recusa e `session/new` responde "Authentication required"), mas o log `acp-server-*.log` foi gravado
  em `~/.gemini/antigravity-cli/log` e a pasta ficou vazia: os dados do `agy` não seguem a variável, e o
  sem terminal também fica só com a conta padrão. Onde a conversa cai com login numa adicional ainda
  não foi visto (pede o login da pessoa). Pasta nova abre os Termos do Google com opt-in de
  dados (`cache/onboarding.json`), e quem aceita é a pessoa. `agy models` lista `id\tnome` sem gastar
  cota e serve de prova de login.
- **Permissão com terminal:** a tela traz "Requesting permission for:" e as opções numeradas; o
  `/select` com `interaction_id` respondeu "No, cancel" e recusou um `rm -rf`.

## Antigravity: permissão padrão e login relido (29/11/2026)

- **Permissão:** sem modo escolhido, o `agy` abria sem flag, em `auto`, e o dono, com o Claude em
  bypass, esperava o mesmo e viu a sessão pedir permissão. A pílula dizia "padrão (como está na conta)",
  sem dizer qual. Agora a abertura segue o `defaultMode` do Claude principal, e a pílula escreve o modo
  ("padrão (bypassPermissions)"). Escolha explícita e padrão salvo do Antigravity continuam vencendo; o
  "manual" com terminal continua recusado.
- **Login:** a tela de nova conversa leu "sem login" antes de a pessoa entrar e nunca releu; o Enviar
  ficou travado com o texto digitado. O servidor guardava o "sem login" por 60 s, e um login feito fora
  do Hangar não limpava essa leitura. Sem consulta periódica: a releitura vem do fim do login, da volta
  da janela e da tentativa de envio.

## Termos do Antigravity pela página de contas (25/11/2026)

Medido no `agy` 1.5.17, Windows (psmux), com HOME e pastas do usuário apontando para uma pasta vazia.

- **Sem login, a primeira tela é a de entrar**, antes das cores e dos Termos: "You are currently not signed in."
  seguido de "Select login method:" (`agy_login_screen`, fixture `hangar-core/tests/fixtures/agy/login.txt`).
  O `agy_analyze` a lê como menu genérico, por isso o condutor confere o login antes.
- **A tecla que chega antes do `agy` ler a entrada se perde no psmux**: o Enter da tela de cores é repetido se a
  mesma tela continua 3 s depois. A tela dos Termos abre com o foco no checkbox, então um Enter atrasado só
  desmarca a caixa, nunca aceita.
- **Linha do aviso de login tem 66 colunas e a caixa dos Termos 202**: a janela escondida nasce com 240.
- **Nos Termos, a próxima tecla só sai depois que a tela mostrar a anterior.** O Enter no checkbox inverte a
  caixa: repetido numa captura atrasada, ele a remarcava e o Done aceitava compartilhando os dados contra a
  escolha da pessoa. Tela que não muda em 10 s falha com `termos_nao_convergiu`, sem repetir a tecla.
- **O login encerra a tentativa**: a janela fecha e a etapa `login` fica publicada; os clientes passam ao login de
  sempre e reabrem os Termos depois.

## Imagens da conversa do Antigravity (29/11/2026)

- **Anexo mandado antes do transcript abre depois dele.** O anexo vai para `uploads/<projeto>/<sessão>/`, e a
  sessão é a chave do transcript quando ele já existe; antes, é o nome. Numa conversa nova do `agy` sem terminal o
  envio acontece antes de o `agy acp` devolver a conversa: os 7 prints da sessão `hangar` foram para
  `uploads/hangar-5112ff/hangar/` às 07:54, e a leitura depois procurava em `uploads/hangar-5112ff/766d6ca7-…/` e
  respondia 404 ("não carregou" no app). No Antigravity, a leitura, a lista e o áudio do `/transcribe` procuram na
  pasta da chave e, depois, na do nome, só arquivo gravado até 10 min antes ou depois do primeiro passo da conversa
  (`uploads/http.rs`, `Fallback`): a sessão fechada e recriada com o mesmo nome não alcança os anexos da anterior.
- **Imagem colada no próprio `agy`.** O `agy` copia a imagem para `brain/<conversa>/.user_uploaded/uploaded_media_<n>_<ms>.<ext>`
  e a lista no campo `media` do passo `USER_INPUT`, sem nada no texto. O leitor
  (`hangar-transcript/src/antigravity.rs`, `with_media`) acrescenta o marcador `📎 imagem: <caminho>` só quando o
  texto não tem marcador (a mensagem do Hangar já leva o do upload) e só para arquivo dessa pasta da conversa. Os
  apps pedem `/uploads/<nome>`, e a rota, sem o arquivo nas pastas da sessão, procura na `.user_uploaded` da conversa
  atual da sessão e, depois, nas outras conversas da mesma pasta `brain` (a mesma conta: histórico de antes de um
  `/clear`), só com o nome que o `agy` gera, só arquivo comum e só se o nome estiver em uma conversa
  (`hangar_antigravity::paths::find_uploaded_media`). O marcador só é dispensado quando o texto já tem o do Hangar
  (`📎 imagem:`/`arquivo:` com caminho), não por qualquer 📎.

## Antigravity: MCP, hooks e sandbox (24/11/2026)

Medido no `agy` 1.5.16, Linux, em sessões abertas pelo Hangar desta máquina.

- **Ambiente do MCP:** um servidor stdio de teste gravou o ambiente que recebeu: `CP_SESSION_KEY`,
  `TMUX_PANE`, `CP_SESSION_NAME` e `HANGAR_JEV` da sessão chegam inteiros. É o que permite a ponte em stdio
  identificar a sessão; o `agy` não tem cabeçalho por variável no MCP HTTP.
- **Formato do `mcp_config.json`:** `agy mcp add` grava `{"mcpServers": {"<nome>": {"command", "args",
  "disabled"}}}`; a doc acrescenta `timeoutSeconds` (padrão 300 s para conectar e 180 s por tool; negativo
  desliga) e as regras `mcp(servidor/tool)`.
- **Injeção:** `{"injectSteps":[{"systemMessage":{"systemMessage":"…"}}]}` funcionou no `SessionStart` e no
  `PreInvocation`: o modelo repetiu as duas palavras-código e o transcript gravou `SYSTEM_MESSAGE` ("injected by
  a SessionStart hook"), que o leitor do chat já deixa de fora. `invocationNum` volta a 0 a cada mensagem.
- **`PreToolUse`:** `{"decision":"allow"}` deixou o comando seguir no fluxo normal; um hook que sai 1 sem
  saída barrou o `echo` ("JSON hook … failed: exit status 1"). Por isso a guarda nunca sai diferente de zero.
- **Sandbox:** no modo `auto` o comando roda com `NoNewPrivs` e seccomp, sem ver `~/.hangar`
  (`hangar-send: comando não encontrado`) e com IP direto recusado ("Direct IP access is not allowed").
  A regra `command(hangar-send)` sozinha não muda nada: o comando segue no sandbox. Pedido fora dele, o
  modelo mandou `run_command` com `"BypassSandbox": true` e o `hangar-send --list` respondeu com a sessão
  marcada `(você)`, sem perguntar.
- **Regras globais:** o `agy` corta cada arquivo de regras em 24.000 bytes; o `~/.claude/CLAUDE.md` desta
  máquina tem ~37 KB, então o `AGENTS.md` ligado a ele chega cortado (o fim, com o bloco das sessões-irmãs,
  fica de fora). O aviso de `SessionStart` cobre o que o `agy` precisa do Hangar.

## Antigravity como motor da rodada do Assistente (17/12/2026)

Medido com `agy` 1.5.32 na conta padrão, `agy acp` com o ambiente do Hangar sem navegador (`SSH_CONNECTION` falso,
`AGY_ACP_FORCE_FILE_STORAGE=1`, `BROWSER=true`, sem `DISPLAY`), cliente ACP de teste respondendo as permissões,
pasta de trabalho temporária e um MCP HTTP de teste. Seis conversas curtas, cerca de 1,1 milhão de tokens somados
(`usage` do fim de cada turno), a maior parte lida do cache.

- **MCP por HTTP com cabeçalho:** o `initialize` anuncia `mcpCapabilities.http: true`; `session/new` com
  `mcpServers: [{type: "http", name: "assistant", url, headers: [{name: "Authorization", value: "Bearer …"}]}]` leva o
  cabeçalho em todo pedido (`server/discover`, `initialize`, `tools/list`, `tools/call`, `DELETE` no fim).
- **Pede permissão (`session/request_permission`, opções `allow`/`deny`):** toda ferramenta MCP, de qualquer servidor,
  com `rawInput.ServerName` e `ToolName`; `run_command` (inclusive o `curl` que ele usa para abrir URL); ler ou
  escrever arquivo na home fora das pastas dele. O `deny` encerra o turno na hora (`end_turn`, resposta vazia).
- **Não pede:** ler arquivo da pasta de trabalho e das pastas internas do `agy` (`~/.gemini/antigravity-cli/…`),
  escrever em `/tmp` (fora da pasta de trabalho também), `search_web` (a busca roda e o texto volta ao modelo) e
  `schedule`, que segurou o turno por 6 min até o cliente encerrar.
- **MCP `hangar` da conta:** o do `mcp_config.json` aparece na sessão sem ferramenta habilitada
  (`tool who_am_i is not enabled for server hangar`), e de todo modo passaria pela permissão.
- **Modo `plan`** (`session/set_mode`): o modelo não chama nem o MCP; só escreve um plano em
  `~/.gemini/antigravity-cli/brain/`. Não serve para a rodada.
- **Decisão do dono:** o Antigravity entra no Assistente com isolamento parcial. O Hangar libera só a permissão do
  servidor `assistant` e recusa o resto; a rodada do `agy` conta como lida de terceiros desde o início (a busca na web
  entra sem o servidor saber), então toda ação dela vira cartão; `schedule` cancela o turno; a recusa que encerra o
  turno vira o motivo da rodada.

## Antigravity conserva o contexto injetado na retomada (13/12/2026)

No Linux, com conta real, o `agy` 1.5.30 reproduziu três códigos de teste enviados por
`injectSteps` durante uma leitura. O `PostInvocation` de índice 0 inseriu um `systemMessage`.
O `PreInvocation` de índice 1 inseriu outro `systemMessage` e um `ephemeralMessage`.

Em outra conversa, com três códigos novos, a primeira resposta foi apenas `PRONTO`.
Depois de remover os hooks do projeto e retomar com `--conversation`, o agy reproduziu
os três códigos sem recebê-los no pedido nem chamar ferramentas. Até o conteúdo de
`ephemeralMessage` continuava disponível no segundo turno. Por isso a memória beta no
Antigravity mantém o índice de abertura e a busca explícita. Para habilitar a busca
automática, a prova precisa demonstrar também que o resultado fica restrito ao turno.

## Antigravity reaberto mostra a conversa antes do primeiro pedido (29/11/2026)

- **Caso real (agy 1.5.20, sessão `hangar`, conversa `766d6ca7-2496-4abf-9033-ed6799cc5f51`):** às 07:56:45 a troca para
  Bypass subiu o `agy acp` de novo com `session/resume` nessa conversa, e às 07:57:07 a troca para o terminal abriu
  `agy --conversation 766d6ca7…` ("Resuming conversation" no log do CLI). O agy guardou tudo, mas o chat do Hangar
  ficou vazio: o bilhete `.hangar-agy/6.json` do hook só foi gravado às 08:00:12, no pedido seguinte. A pessoa
  achou que a conversa tinha se perdido e mandou o texto de novo (a conversa ficou com ele duas vezes).
- **Causa:** a lista só ligava o pane do `agy` à conversa pelo bilhete do hook, que nasce no primeiro pedido.
- **Regra:** sem bilhete desta vida do pane (ausente ou com `ts` anterior ao nascimento do processo), vale o
  `--conversation <id>` do argv do `agy`, conferido como UUID. Bilhete desta vida vence: a pessoa pode abrir outra
  conversa dentro da TUI. Conversa nova (`agy` sem `--conversation`) continua esperando o bilhete.
- **Sem terminal:** o sidecar guarda o `conversation_id` entre as vidas (o `patch` só troca o que o `agy acp`
  devolve), e as trocas com terminal → sem terminal e sem terminal → com terminal levam o mesmo id.

## Cota do Antigravity pela statusline (28/11/2026)

- **Por que saiu o `agy -p /usage`:** no fórum do Google (discuss.ai.google.dev, tópico 203779, 23/11/2026),
  quem fala pela empresa respondeu ao caso exato de um app de terceiro que roda `agy -p /usage --output-format
  json` para mostrar a cota: "wrapping `agy -p` inside third-party applications is not supported under
  consumer plans", não há API pública nem método ACP de cota, e a cota se confere no cliente oficial. O FAQ do
  Antigravity diz o mesmo do `agy -p` ("direct scripting and CI workflows"). Houve relato de suspensão de
  conta depois de um único `agy --print` lançado por outro programa local (tópico 197943, 03/11, sem
  confirmação). O Hangar rodava o `/usage` a cada 5 min com qualquer tela de cotas aberta.
- **Medido no agy 1.5.19:** com um `statusLine` de teste (`stack_with_default: true`, comando que só guarda o
  stdin), abrir o `agy` numa pasta confiada, sem mandar mensagem, chamou o comando 10 vezes em 20 s. Cada
  chamada trouxe `quota` com as quatro janelas (`gemini-5h`, `gemini-weekly`, `3p-5h`, `3p-weekly`), cada
  uma com `remaining_fraction`, `reset_time` e `reset_in_seconds`; janela sem uso vem com a data zero do
  Unix. Com o comando sem saída, a barra de baixo continuou a padrão (`auto · Orchestrator · Gemini 4 Neon ·
  high`), a mesma que o `agy_footer` lê.
- **Desenho:** o comando regrava o arquivo só quando a cota muda ou depois de 60 s (o "visto há" da tela anda),
  porque a statusline roda a cada poucos segundos. A cota só atualiza com o `agy` aberto com terminal; o
  `agy acp` sem terminal e as contas adicionais não foram medidos e não entram na lista de cotas. O sem terminal ganhou
  o `/usage` a pedido em 01/12 ([entrada](#cota-do-antigravity-pelo-usage-a-pedido-01122026)).

## Cota do Antigravity pelo `/usage` a pedido (01/12/2026)

- **Termos novos:** na noite de 30/11 para 1º/12/2026 (Wayback: texto antigo às 07:40 UTC de 30/11, novo às 05:05
  UTC de 1º/12) a cláusula 6 de antigravity.google/terms passou a permitir "running the unmodified Antigravity
  harness through its supported interfaces—such as wrapping it with a third-party UI (e.g., via agent client
  protocol), calling it as a tool or subagent from another harness, using the Antigravity CLI in headless mode". O
  FAQ responde "Yes" a `agy -p` chamado de outro harness. Proibido segue: credencial do `agy` fora do runtime
  oficial, proxy de modelo e conta dividida. Varun Mohan (time do Antigravity) anunciou no X em 1º/12. Violação
  suspende só o acesso ao Antigravity, com recurso.
- **Cota não tem palavra oficial:** nenhuma página fala de consulta de cota. As respostas do fórum contra o
  `/usage` (tópicos 203283 e 203779, 23/11) são de antes da mudança e de conta sem selo de funcionário; a mesma
  conta disse em 12/11 (tópico 199703) que `/usage` a pedido, ao abrir a tela, é permitido e por relógio não. O
  único funcionário com selo (chunduriv, tópico 185992, 30/09) excluiu só "unattended high-frequency polling loop".
- **Desenho:** o `/usage` roda só por ação de alguém (Atualizar, fim de turno do `agy acp`; abrir a tela só lê o
  arquivo desde 03/12, porque a pílula do nativo relê as credenciais a cada 5 min), com a leitura de menos de 1 min reaproveitada e uma chamada por vez, e só com o `agy` na versão mínima do
  Hangar: antes da 1.1.11 o `-p "/usage"` iria ao modelo como pedido. A changelog do CLI 1.1.11 diz
  que o `-p "/usage"` responde sem turno, sem gastar cota e sem deixar conversa. O `agy acp` não traz a cota da
  conta (o `usage_update` é só a janela de contexto). Ler o token do `agy` e chamar a API de cota do Google
  continua proibido (cláusula 6(a)).

## Antigravity com terminal: contexto, orientar e erros (28/11/2026)

Medido no agy 1.5.19, TUI num tmux à parte, `--model gemini-3.8-flash-low` (a flag não grava o `settings.json`).

- **Statusline durante o turno:** `agent_state` passa por `authenticating`, `idle` e `working`; `subagents` lista
  `{name, role, model, status}` com `status` `running` e depois `completed`; `context_window.context_window_size`
  vem 1.048.576 e `used_percentage` acompanha o turno; `conversation_id` é o da conversa principal, também com o
  subagente rodando, e vem vazio antes do primeiro pedido.
- **Fila e orientar:** mensagem mandada no meio do turno fica na fila da TUI, acima da caixa: `▸ e responda também:
  ok2 (alt+m to send immediately)`, com `Press up to edit queued messages` no rodapé. Sem tecla, ela roda depois do
  turno como turno novo. Com Alt+M (`M-m` no tmux) a linha vira `⎿  Sending to agent...` e entra no turno em curso
  (a resposta saiu "pronto. ok3").
- **Erros no transcript:** a falha da API grava `{"type":"ERROR_MESSAGE","error":"API error (attempt N): …"}`, uma
  linha por tentativa (vistas oito seguidas sem rede, e o pedido seguinte da pessoa só 20 min depois); não há passo
  próprio da falha final, que só se sabe pelo turno parado sem resposta depois. A tela da TUI mostra o mesmo; o modo sem terminal recebe a
  falha como texto do turno pelo ACP.
- **Faixa ao vivo:** o ator do terminal publica o `tool` do retrato ao vivo (o mesmo evento `ferramenta` do sem
  terminal, `runtime::antigravity::live_tool`) no passo de observação, só com o chat aberto: a chamada sem saída do
  subagente que a statusline diz `running` (pelo papel, que é o que ela traz), senão a da última resposta da conversa
  principal (`hangar_transcript::agy_pending_tool`). A resposta nova, o erro da API e o resumo da conversa encerram a
  chamada; a mensagem mandada no meio do turno (a fila da TUI) e o recado do sistema não. Subagente só entra vivo
  (`SUBAGENT_STATE_ALIVE`), o que escreveu por último primeiro. Transcript, retrato e pasta de subagentes só são relidos quando
  mudam. Limite: uma escrita de arquivo maior que o rabo lido (256 KiB) na última resposta corta a linha dela, e a
  faixa fica vazia até a saída chegar.
- **Clientes:** o agy entra nos modos de entrega do nativo e do Expo, com e sem terminal; "Na conversa" é o envio
  direto, como no Kimi, porque o Alt+M e o prompt novo do ACP entram no turno sem cortá-lo. O Orientar com texto vale
  para o agy nos dois modos.
- **Poda:** o retrato `hangar-status/<conversa>.json` sai pela poda dos sidecars (`prune_conversations`) depois de
  7 dias sem escrita, salvo a conversa aberta; a statusline o refaz quando a conversa volta com terminal.
- **Fica de fora:** pensamento ao vivo (o `agy` com terminal não o grava em lugar que o Hangar alcance).

## Orientar pela fila da CLI (22/11/2026)

O Claude Code 2.1.330 não desenha mais "ctrl+x ctrl+s to send now". Num tmux isolado, a mensagem
digitada com um `sleep 40` rodando gravou o `queue-operation enqueue` e foi absorvida em 0,8 s, sem
dica; antes disso, cada Orientar esperava 5 s e avisava "a dica não apareceu" (20 avisos num dia na
máquina de teste). A CLI que ainda desenha a dica também grava o `enqueue`, por isso a dica é
procurada antes da prova pela fila: o atalho corta o turno na hora, a fila só na próxima pausa. O
`enqueue` não é consumido como a linha que confirma a entrega, e duas entradas iguais entregues
sem confirmação seriam provadas pelo mesmo registro.

## Code Mode do Claude Code: script, entrega e página (20/11/2026)

Claude Code 2.1.329 com `CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1`. No transcript:

- O `REPL` grava `tool_result` `(dispatched #n)` na hora; o resultado do script vem num bloco
  `<event kind="repl-eval" eval="n" at=… status="settled">` com `<log>`, `<result>` ou `<error>`.
- A mesma entrega aparece em até três lugares: no resultado do `Poll` (com `nonce` do cabeçalho
  `<system>authentic event nonces…`), no `queue-operation` (`enqueue` e `remove`, sem `nonce`) e no
  anexo `poll_events`. Num transcript real de 47 scripts, a entrega 16 estava nos três.
- Entrega tardia (o turno já tinha acabado) ia pelo `remove` da fila, que o parser lia como mensagem
  da pessoa: a bolha `<event kind="repl-eval" …>` no lado do usuário.
- `status="late"` é o aviso do harness de que as chamadas deixadas rodando acabaram; não é resultado.
- As chamadas de dentro do script (`isVirtual: true`, ids `repl_…`) são gravadas quando o script
  termina, com `content: ""`; o resultado real fica no `toolUseResult` (string, `stdout`/`stderr`,
  `file.content` ou `filePath`). A página do `html_render` chamado de dentro do script não abria
  ("Não foi possível carregar") porque o `hangar_page` estava só ali.

Prova: os dois transcripts reais da sessão (58 e 47 scripts) passaram pelo parser novo sem bolha
`<event…>`, sem `Poll`, com todo `REPL` concluído pareado ao próprio resultado (só o que rodava na
hora ficou aberto). No nativo de teste, a sequência de scripts virou uma linha ("Rodou 2 scripts,
buscou 1 padrão, leu 1 arquivo…") e a página publicada de dentro do script abriu.

## Retomada Codex paginada (20/11/2026)

O schema do Codex 0.170.0 marca como obsoleta a hidratação do histórico inteiro em conversa
paginada e indica `excludeTurns` com `thread/turns/list`. Medido numa conversa de 80 MB: o
`thread/resume` com o histórico inteiro devolveu 5,1 MB em 0,53 s; com `excludeTurns`, 2 KB em
0,48 s. Orientar e Parar sem o id do turno liam a conversa por `thread/read` com turnos (5,1 MB,
0,17 s); a última rodada por `thread/turns/list` com `limit: 1` sai com cerca de 1 KB em 0,01 s.

O que a retomada precisava do histórico tem outra fonte. Aprovação pendente o cano reentrega no
retrato (`pendentes`). Pergunta assíncrona (`delivery: "async"`) não tem pedido do servidor: o motor
a guarda na vista gravada no arquivo da fila, que a vida seguinte do ator e a subida nova do
processo herdam. A página de 20 rodadas cobre o turno em curso, as filhas recentes e respostas
dadas com o Hangar fora. A vista agora diz se o estado das perguntas saiu de uma leitura inteira
(`async_seeded`); a vista gravada antes disto não diz, e por isso a primeira retomada depois da
atualização lê tudo uma vez.

Limite conhecido: pergunta guardada como pendente e respondida na TUI com o Hangar fora, mais de 20
rodadas antes da religação, volta como pendente; dá para pular.

A religação que achava o arquivo da sessão apagado (`session_patch_owner`, sessão fechada pelo nome
com o processo caindo, visto em 05/11/2026) tentava as 3 subidas, e cada uma subia e matava um
processo. Agora a primeira recusa para o ator como fechado e vai ao diário como
`codex_sidecar_gone`.

## Retomada do Codex acima do teto do cano (30/12/2026)

**Relato (Windows, servidor 0.1.0.17974).** Conversa sem terminal com 38,9 MB de rollout, cheia de imagens em base64. Depois
de o servidor religar, a resposta do `thread/resume` veio com 21.599.052 bytes, o cano a pulou (teto de 16 MiB por linha) e a
sessão ficou `idle` com mensagem na fila, sem aviso. O relato não diz se foi a página de 20 rodadas ou o histórico inteiro
(`async_seeded` falso): os dois passam do teto quando as rodadas têm imagem.

**Causa.** O prazo de 30 s do pedido vencia, mas sem terminal só marcava a operação como incerta. A sessão nunca ficava
pronta, a fila não saía, e reiniciar repetia o mesmo pedido.

**Decisão.** A retomada enxuta (só a conversa, sem rodadas) abre a sessão com o que o Hangar já guardou de perguntas e
filhas. O prazo cobre o cano antigo ainda vivo, que não avisa; o cano novo responde com erro e a repetição sai na hora. O teto
não subiu: a conversa continua crescendo, e cada linha é copiada várias vezes entre cano e servidor. Subir só no cano não
resolve: o servidor também recusa linha acima de 16 MiB e encerra a leitura, o que derruba todas as sessões do mesmo app-server.
Só o nível de esforço sem resposta abre a sessão assim mesmo, com `codex_esforco_nao_aplicado`, como na recusa dele.

**Limite.** Pergunta assíncrona ou filha criada com o Hangar fora não aparece depois da retomada enxuta. Sem prova em uso
real: a correção saiu de leitura do código e testes do motor e do cano.

## Troca de agente com a sessão trabalhando (20/11/2026)

No T3 Code a troca de modelo para outro agente é só escolha do compositor: o histórico recente vai
junto na próxima mensagem, e por isso ela é aceita com a sessão rodando. No Hangar a transferência
Claude → Codex recusava sessão ocupada (`session_transfer_source_busy`) e fila com mensagem
(`session_transfer_queue_pending`), e só era oferecida no cartão de contas.

O seletor de modelos do nativo passa a oferecer o Codex numa aba do trilho. O pedido leva
`when_idle`; o servidor guarda a troca, para a fila (o Claude não recebe mais nada) e confere a
origem quando o ator da sessão publica um evento, no máximo uma vez por segundo, ou a cada 2 s sem
evento. Cancelada, a troca não volta a andar, e a transferência direta (cartão de contas) é recusada
enquanto ela vale. Livre, a transferência roda inteira, com a recuperação que já existia. A fila
não muda de dono: a chave é a mesma, e o Codex adotado entrega o que ficou esperando, que é o
comportamento do T3 (o que foi mandado depois da escolha vai ao modelo novo). Linha já entregue e
sem confirmação pode estar no transcript do Claude; ela segura a troca até confirmar. Espera
maior que 2 h desiste com `session_transfer_wait_expired`.

O divisor fica só no `/history` do chat: o leitor composto da fala (`transfer_history::read`) e
os goldens dele seguem sem ele. Ao fim da troca a mudança de provedor reinicia o chat ao vivo
(`reset`), e a releitura do `/history` já traz o divisor.

## Permissão do Codex sem terminal troca ao vivo (19/11/2026)

Antes, trocar o sandbox de uma sessão sem terminal reiniciava o processo (`Effect::Respawn`): a
medição de setembro, na 0.153, dizia que ele não trocava por RPC. Medido no Codex 0.170.0 com a
conta padrão real, numa pasta temporária e numa thread `ephemeral` (fora do histórico), com
plugins e hooks desligados: thread iniciada em só leitura não criou `a.txt`; depois de
`thread/settings/update {sandboxPolicy:{type:"dangerFullAccess"}, approvalPolicy:"never"}` o turno
seguinte criou `b.txt` (comando com código 0); de volta a `{type:"readOnly"}`, o turno seguinte não
criou `c.txt`. A resposta do `thread/settings/update` vem vazia.

A troca vale para os turnos que começam depois dela, não para o que está rodando: na primeira
tentativa, um turno começado com acesso total continuou com ele depois da volta a só leitura e
criou o arquivo. Por isso a recusa com turno rodando ou pedido pendente continua. O terminal não
passa por aqui: a TUI manda o próprio sandbox e o relançamento dele é outro caminho.

## Token no app-server do Codex com terminal (19/11/2026)

O app-server das sessões com terminal subia com `--listen ws://127.0.0.1:<porta>` e nada mais.
Medido com o Codex 0.170.0 em `CODEX_HOME` descartável: um processo qualquer da máquina conectou
sem credencial, recebeu o `initialize` e listou as conversas (`thread/list`). Conexão com
cabeçalho `Origin` (o que um navegador manda) levou 403, então página web não alcança; o risco é
qualquer processo local, de qualquer usuário do sistema, dirigir uma sessão, inclusive em acesso
total.

Com `--ws-auth capability-token --ws-token-file <arquivo>`: sem token e com token errado, 401;
com `Authorization: Bearer <token>`, 101. A TUI `codex --remote … --remote-auth-token-env VAR`
conectou com o token e, sem ele, saiu com "failed to connect to remote app server …: HTTP error:
401 Unauthorized". As duas flags existem na 0.159.3 e na 0.170.0. O token vai pelo ambiente da
TUI, não pelo argv, que aparece na lista de processos. Não comprovado: Windows.

## Mensagem na conversa sem cortar o turno (16/11/2026)

O pedido foi o comportamento do Claude Desktop: a mensagem mandada com a sessão trabalhando aparece
na conversa na hora e o Claude a lê na próxima pausa entre ferramentas, sem parar o que faz. A
configuração "Mensagem enviada com a sessão trabalhando" (nativo em Geral, Expo em Configurações)
junta os modos que já existiam (Fila, Direto, Jev decide) e acrescenta "Na conversa".

O caminho sem corte já existia para o recado entre sessões: a escrita sem `"priority":"now"` só
entra quando a ferramenta em curso acaba (medido na entrada de 14/11 com um `ssh` de 590 s). "Na
conversa" reusa esse caminho, com uma marca própria na linha da fila para a bolha não ir ao painel
depois de escrita; antes disso (limite, escrita incerta, adiada) ela espera no painel como a da Fila,
onde pode ser cancelada.
Não reusa `steer:true` porque no Claude com terminal ele vira o `steer_entry`, que aperta
`ctrl+x ctrl+s` e corta o turno. Com terminal, o ator digita a mensagem marcada com o turno em curso
e não aperta nada além do Enter: o Claude Code a guarda e a lê na pausa seguinte. O "Enviar agora"
dela, já digitada, só aperta `ctrl+x ctrl+s`. Em 17/11/2026 o usuário pediu os dois modos iguais
(a primeira versão deixava o Claude com terminal na Fila, e no uso pareceu quebrado).

Medido em 17/11/2026 com a CLI 2.1.326 no terminal (tmux à parte, Haiku, turno com cinco `sleep 4` em
chamadas separadas): o texto digitado com Enter aos ~9 s mostrou "Queued · ctrl+enter to send now",
entrou na conversa logo depois do primeiro `sleep` e o turno seguiu até o fim, respondendo também à
mensagem. No transcript: `queue-operation` `enqueue`/`remove` e o anexo `queued_command` depois do
primeiro `tool_result`, o mesmo que o recibo de entrega já reconhece.

Medido em 16/11/2026 com a CLI 2.1.326 (`claude -p --safe-mode --model haiku --input-format
stream-json --replay-user-messages`, pasta vazia, turno com três `sleep 4` em chamadas separadas):
- Mensagem sem prioridade escrita aos 3,1 s, durante o primeiro `sleep`: o eco `isReplay` dela saiu
  aos 8,9 s, logo depois do primeiro `tool_result`. O turno seguiu com os outros dois comandos e
  terminou num `result` só, com o pedido da mensagem atendido. O eco marca quando a CLI lê, não
  quando recebe.
- Mensagem sem prioridade e, 0,5 s depois, `control_request` `interrupt`: a resposta do controle trouxe
  `still_queued` com o uuid da mensagem; o comando foi cortado (`result` `error_during_execution`,
  `terminal_reason` `aborted_tools`) e a mensagem guardada rodou como turno seguinte, com o eco e
  um `result` `success` próprios. O "Enviar agora" pelo `interrupt` não perde nem duplica o texto.
- O `command_lifecycle` só sai com as flags do lançamento do Hangar (`--include-partial-messages`,
  `--include-hook-events`); sem elas não veio nenhum. Com elas: `queued` da guardada ao ser escrita,
  e no corte `cancelled` do turno cortado seguido de `started` da guardada, cujo `command_uuid` é o
  `uuid` escrito. É o que o motor espera para soltar o `steer_now`.

## Orientar corta o turno do Claude sem terminal (14/11/2026)

Sem prioridade, a mensagem escrita no stdin no meio do turno só entra quando a ferramenta em curso
acaba: um `ssh` de 590 s segurou o Orientar até o fim. Medido com a CLI 2.1.325 em `claude -p
--input-format stream-json`: com `"priority":"now"` a CLI interrompe o Bash (`tool_result` com
`Error calling tool (Bash): interrupt`), manda `result` `success` com `terminal_reason=aborted_tools`,
um `system/init` e então o turno da orientação, com o `result` dele (`completed`).

Esse primeiro `result` zerava o turno no motor: a vista passava por parada, a fila acordava e podia
entregar uma mensagem no meio do turno orientado, e o `result` final respondia por ela. Por isso o
motor guarda a orientação que cortou (`steer_now`) e, no `result` do corte, segura o turno sem
acordar a fila. Quem decide é o `command_lifecycle` da CLI, cujo `command_uuid` é o `uuid` da
mensagem escrita: `started` faz dela o turno ativo, `cancelled` encerra. Contar `result` prendia a
vista em "trabalhando" quando o corte não vinha (Parar logo depois, escrita incerta, `result`
perdido); por isso Parar, escrita sem prova, queda do socket e fim pelo transcript também soltam. Recado entre sessões (`send` do MCP, `hangar-send`, ponte de grupo) chega por
`/input` com `steer:true` e não corta: abortaria o trabalho de quem recebe. Várias entradas numa
orientação levavam `now` cada uma, e a segunda cortaria o turno da primeira.

## Parar tarefa do Claude (13/11/2026)

O ■ da aba Atividade precisava de uma ação no servidor. Medido com a CLI 2.1.323 em `claude -p
--input-format stream-json` (modelo haiku): `{"type":"control_request","request":{"subtype":"stop_task",
"task_id":…}}` parou o shell em fundo `bserqfwvd` e o subagente em fundo `a85258e41e374c2ea`, cada um com
`task_updated {status:"killed"}` e `task_notification {status:"stopped"}`. Um id inventado também
respondeu `success`. O subagente em primeiro plano (`is_backgrounded:false`, `ac6a7f40d1b3017b0`) também
parou: o `stop_task` 5 s depois do `task_started` trouxe os dois eventos na hora, o `Agent` voltou com
`[Request interrupted by user for tool use]` (`is_error`) e o turno do pai seguiu até `end_turn`. Por
isso o ■ vale para subagente em primeiro e em segundo plano.

Com terminal, o pedido vai pelo `/pull` do plugin no modo `stop_task` (como o `agent_message`): o plugin
chama `TaskStop` e registra o resultado no próprio log de depuração. Plugin que não
declarou o modo recebe 409 `erro_parar_plugin_antigo`; sem plugin vivo, 409 `erro_parar_sem_plugin`.
Codex segue no `codex/terminate`; Codex e os outros provedores recebem 409 `erro_parar_so_claude` nesta
rota, respondido pelo Rust, sem passar pelo Python.

## O .claude.json da conta padrão segue o CLAUDE_CONFIG_DIR (22/11/2026)

Quem exporta `CLAUDE_CONFIG_DIR=~/.claude` no perfil do shell e o importa no ambiente do systemd do
usuário sobe o servidor com a variável. Pela regra do `config_dir_to_export`, servidor com a
variável a exporta também para a conta padrão, e o CLI lê `~/.claude/.claude.json`: numa instalação
assim, esse era o arquivo em uso (alterado no dia), e o `~/.claude.json` estava parado havia quatro
dias. Os escritores fixavam o
`~/.claude.json`: o Computer Use tirava a pasta padrão da lista de contas e gravava só no
`~/.claude.json` e nas outras contas, então as sessões da conta padrão não viam o
`hangar-computer-control`; o `mcp-register` deixava o `hangar` de dentro da pasta sem o prazo longo
(hoje 900 s); o espelho levava às contas os MCP do `~/.claude.json`, e o `open-design` registrado pela
conta padrão nunca chegava a elas. A regra única é `default_claude_json` (`hangar-core`), com o
mesmo critério do `config_dir_to_export`. O principal do Computer Use continua o `~/.claude.json`:
mudar para o de dentro da pasta faria a marca `registered` de quem já tinha o registro ler a
entrada ausente como tirada à mão, e o registro nunca mais aconteceria. Limite: tirar a entrada à
mão só do arquivo de dentro da pasta é desfeito no próximo registro, como numa conta `~/.claude-*`;
desligar é pela tela. O `mcp-register` ignora a variável com `--home`, que aponta para outra casa, e cria o arquivo de
dentro da pasta quando ele falta, como faz com o `~/.claude.json`: o CLI o criaria depois sem o `hangar`.
Servidor subido de dentro do painel de uma conta do Hangar tem a pasta dela na variável e a exporta
à conta padrão; o lado do servidor segue a variável também aí, ou a importação do Codex leria um
arquivo e as sessões outro. Os comandos de terminal (`hangar-conta --prep`, `hangar-server open` com
o servidor fora) leem a variável do shell, que pode não ser a do servidor (SSH, tarefa do Windows,
painel de outra conta): eles não espelham os MCP, senão as duas fontes se alternariam nas contas, e o
espelho do servidor completa na abertura seguinte. O `hangar-conta --new` semeia pelo critério de
terminal (`known_default_claude_json`; pasta com `.hangar-conta` vale `~/.claude.json`). A
importação do Codex já tinha a mesma regra numa cópia própria, que passou a usar esta.
O passo `2026-11-22-mcp-na-conta-padrao-com-config-dir` é de máquina porque o pacote não roda
passo de conteúdo e nada mais regravaria o `hangar` desse arquivo; sem ele, o espelho novo levaria
às contas o `hangar` sem prazo.

## Conta padrão do Claude sem terminal sem CLAUDE_CONFIG_DIR (13/11/2026)

Desde a subida do sem terminal pelo Rust (03734f0d4, 16/10), `claude_launch::plan` exportava
`CLAUDE_CONFIG_DIR` também para a conta padrão. O CLI então lia `~/.claude/.claude.json`, que não
tem `mcpServers`; o `hangar` só existe em `~/.claude.json` (`registrar-mcp.py`, espelho
`mirror_claude_json` das contas `~/.claude-<nome>`). Prova: a sessão `hangar-3`, sem terminal na
conta padrão, rodava com a variável e `claude mcp list` não mostrava o `hangar`. A pré-confiança já
gravava em `~/.claude.json` pela regra do terminal, então a sessão gravava num arquivo e lia de
outro. A marca de recarga (`local_policy::config_stamp`) lia o mesmo arquivo errado e nunca
acusaria o MCP registrado. Os dois `.claude.json` tinham o mesmo `oauthAccount` (e-mail, conta,
organização) e o token vem de `~/.claude/.credentials.json` nos dois casos: a conta efetiva não
muda. Sessão viva da conta padrão ganha o MCP ao recarregar, e a marca nova acusa o motivo
`config`. O `claude -p` efêmero (`claude_p.rs`) já passava `None` na padrão e roda sem MCP.

## Hooks e skills da subida no Rust (12/11/2026)

A subida do backend Python rodava `skill_bridge.rebuild`, os seis `hook_installer.ensure_*` do
Claude (AskUserQuestion, estado, prévia, subagentes, pareamento, navegador) e o
`ensure_codex_state_hook_installed` antes de abrir a porta. O Rust já tinha os mesmos instaladores
(`harness_setup/hooks.rs`, `codex_hooks.rs`, `skills.rs`), usados pela configuração compartilhada,
pela CLI `harness-setup` e pela abertura de Pi/Kimi, mas não os chamava na própria subida. Agora
`sync_startup` roda na preparação inicial, depois dos passos de atualização e antes do
`startup.finish()`: a barreira de prontidão segura toda rota até ele terminar, então o
`settings.json` continua sem segundo escritor do Hangar nesse começo (o `pensamento.py` dependia
disso). A raiz é `install_root::root`, a mesma da configuração compartilhada. As pastas do Claude
saem do catálogo de contas (`claude_catalog`, o par do `list_config_dirs`), não só das contas
marcadas: o Python também instalava na conta antiga com login e `projects/` e nas pastas de
`CP_CLAUDE_CONFIG_DIRS`, e o Rust deixava as duas de fora.

Diferenças em relação ao Python, todas na direção do que o Rust já gravava pela configuração
compartilhada (antes os dois lados trocavam o comando um do outro): o hook `pair-context` usa o
caminho estável do binário (`persistent_server`), não o da versão; no checkout, o Python do comando
é o do venv da raiz (`python_exe`), não o `sys.executable` do processo; entradas novas entram na
ordem do Rust. O `hangar-skills-sync` (largada de Pi/omp/Kimi) passou a chamar
`hangar-harness-setup skills`.

## Fila travada por entrega incerta numa máquina lenta (11/11/2026)

(Relatório `uedvxrgb`, Windows com psmux, servidor 0.1.0.10153.) A Coordenadora ficou com a
entrada incerta (`input_unproved`, etapa `write`) às 11:06:55 e só desistiu dela às 11:12:53, quase
6 min depois, com o prazo de 180 s: o relógio vivia só no executor, e a reabertura da sessão em erro
(`runtime_reopened`, pedida por histórico, SSE ou escrita) criava outro com a contagem zerada. No
mesmo intervalo o Orientar respondeu 409 `queue_steer_not_delivered` duas vezes (11:09:05,
11:11:15): com a trava, a drenagem não entrega nada, e o "não aceitou agora" convidava a repetir sem
efeito. O teste `terminal_runtime_uncertain_deadline_counts_from_the_dispatch_across_reopen` abre o
executor com uma incerta despachada há 10 min e espera a desistência sem novo prazo;
`terminal_runtime_steer_entry_behind_an_uncertain_delivery_names_it_without_keys` cobre o código
novo do Orientar.

Na mesma máquina a rodada da lista passava de 2 s, e achar a sessão (`find_row`) esperava a rodada
em curso. Agora ela responde da última lista boa (`last_good` em `list/bridge.rs`) enquanto a rodada
roda, por até 5 s (`LOCATE_STALE`); a frescura conta do fim da rodada. Com 30 s, uma sessão fechada no
terminal seguia achada por meio minuto, e histórico e retomada operavam nela (decisão de 12/11/2026).

Na mesma máquina o texto ficava no composer sem enviar: o `Enter` (outro `tmux.exe`, a 1,1 s cada)
se perdia, a prova do envio via o texto parado e a entrega virava `submit_unproved`, que a
desistência não tira com o campo ocupado; a pessoa apagava o campo à mão para a fila andar. Agora,
passado um quarto das leituras da prova, o campo ainda com exatamente o texto da entrega (compactado,
sem anexo nem texto a mais, na captura com e sem estilo) e sem pergunta aberta ganha outro `Enter`,
uma vez, com uma leitura a mais para a prova dele (`terminal_input.rs`, `submit`). Enviado, o Claude
esvazia o campo, então texto ali é envio que não houve; o que não for só o nosso texto fica com o
Descartar, como antes. Testes: `terminal_runtime_lost_enter_with_only_our_text_in_the_field_is_pressed_again`,
`terminal_runtime_lost_enter_is_pressed_again_only_once` e `repeat_enter_tests`.

No teste de uso real na VM, uma mensagem de 120 linhas mandada pelo celular com o Claude ocupado
ficou como pendente para sempre, e as respostas seguintes entravam acima dela. O Claude Code grava
num `user` só as mensagens que chegam no meio do turno, separadas por `\n`; o servidor confirma bloco
por bloco, mas o eco local do app só saía com o texto inteiro igual ou igual a uma linha. Agora a
mensagem também conta como entregue quando aparece inteira, entre quebras de linha, no texto que
chegou. A regra vale nas três cópias: `mobile/src/chat/pending.ts` (`reconcilePending`),
`packages/core/src/pendingEcho.ts` (`pendingEchoDelivered`, usado pelo `Chat.svelte`) e
`desktop-native/src/delivery.rs` (`matches_real`). O trecho só confirma em mensagem que chegou depois
do envio (`afterId`, o último `user_msg` visto ao enviar; no nativo, os ids de `begin`): sem isso,
mandar de novo um pedaço de uma mensagem antiga apagaria o eco antes da entrega.

## Catálogo de comandos fora do arquivo da fila (10/11/2026)

Desfeito em 11/11: uma revisão independente apontou que irmão ausente ou de outro conteúdo abria a
sessão sem o catálogo, sem pedi-lo de novo, e o ganho só tinha sido medido em teste. O catálogo voltou
ao arquivo da fila; o formato com irmão segue legível para as filas gravadas nesse intervalo. O
registro abaixo é o que valeu entre 10/11 e 11/11.

Cada operação da fila que não é só leitura regrava o arquivo `runtime/<chave>.json` inteiro, com fsync
do arquivo e da pasta. A vista do Claude sem terminal leva o catálogo de comandos de barra, que não
muda entre as operações. Medido no servidor com o PR #367, uma sessão Claude sem terminal numa tarefa
de 20 chamadas de ferramenta: 18,5 MB escritos pelo `hangar-server` (`write_bytes` de
`/proc/<pid>/io`), 61 operações (`next_seq`), arquivo de 186 KB, dos quais 149 KB eram
`runtime_state.view.commands`.

Agora o catálogo fica no arquivo irmão. Contagem em teste, não processo vivo
(`queue_operations_leave_an_unchanged_command_catalog_out_of_every_write`): catálogo de 300 comandos
(132 KB) e 60 operações; o principal termina com 20 KB e as 60 gravações somam 625 KB, contra 8,56 MB
com o catálogo embutido. O irmão é gravado uma vez.

Compatibilidade: arquivo antigo, com o catálogo embutido, carrega igual e passa ao formato novo na
gravação seguinte. O binário anterior lê o formato novo sem erro: `commands: null` é "sem catálogo"
para ele (`claude.rs`, `metadata.get("commands").filter(|c| !c.is_null())`) e `runtime_state` é JSON
livre. A reserva Python só lê campos da vista que continuam no principal. Queda depois do irmão e
antes do principal deixa o principal apontando o sha256 anterior: o `decode` recusa o irmão e a fila
abre sem catálogo. Com o processo vivo é diferente: se só a gravação do principal falha, o `unfence`
relê o disco e devolve à vista o catálogo que a memória ainda tem, quando é ele o que o principal
aponta; a gravação seguinte refaz o irmão.

Sessão que ficou sem o catálogo dela não o pede de novo sozinha: o pedido (`initialize`,
`claude.rs` `start_initialize`) só sai quando um processo novo da sessão sobe. Religada ao mesmo
processo, a lista de `/` continua vindo, porque a rota de comandos cai na sondagem compartilhada da
conta quando a sessão não tem catálogo (`commands/service.rs`, `NativeProbe`); pode faltar comando
específico do projeto até a sessão ser reaberta.

Não resolve: o resto do arquivo (linhas, operações, recibos) ainda é regravado inteiro a cada
operação, e `queue.snapshot()` ainda clona o estado inteiro.

## Gravação da vista e observação sem trabalho repetido (10/11/2026)

Uma leitura de código do servidor parado achou trabalho feito sem mudança nos dois atores.

No ator sem terminal, cada volta do laço montava a vista inteira duas vezes só para ler
`conversation` e `deliverable`, e a vista leva o catálogo de comandos (141 KB e 340 itens num estado
real). Cada mensagem do agente muda o `usage` e gravava a vista com fsync. O quadro de cada escrita
(com a imagem em base64) e o prompt preparado ficavam na memória até a sessão fechar: cerca de
2,7 MB por imagem de 1 MB.

No ator de Pi, omp e Kimi, a sessão parada republicava o mesmo retrato duas vezes por rodada e
relia todos os processos a cada rodada de 500 ms.

Contagens pelo código, não medida de processo vivo:

| | Antes | Depois |
|---|---|---|
| Montagens da vista por volta do laço | 2 | 0 |
| Gravações da vista | uma por mensagem do agente | no máximo uma a cada 2 s quando só mudou medição |
| Publicações do retrato por rodada parada | 2 | 0 |
| Varreduras de processos na observação (Linux) | uma por rodada por sessão | no máximo uma a cada 3 s enquanto o mapa guardado confirma o agente; escrita, drenagem, guarda de tecla e ausência do agente varrem sempre |

Depois, no mesmo dia: a captura do pane passou a trazer `session_created` e `pane_pid` na mesma
chamada, e a observação de Pi/omp/Kimi usa essa identidade em vez do `tmux display-message` por
rodada (1 processo por rodada parada → 0; no Windows continua 1). A vigia do Codex com terminal usa
os panes que a lista leu há menos de um tique só para confirmar presença: com um Codex aberto e a
lista aberta, de ~1,67 para ~0,67 processos `tmux` por segundo, contagem pelo código.

Não resolve: um agente vivo que saiu do pane segue "no pane" por até 3 s para quem observa, e a
identidade do pane é a do instante da captura, então troca nos milissegundos seguintes só aparece na
rodada seguinte. Falha de disco na gravação adiada da medição e na da parada só vai ao log: a sessão
não entra em erro por uma medição, e a próxima gravação da vista a leva.

## Ator ocupado não é doente (09/11/2026)

Toda escrita do dono pedia um retrato ao ator com prazo de 1 s e tratava a falta de resposta como
doença: 503 `runtime_unhealthy` e pedido de reabertura. O ator do terminal atende uma coisa por vez e,
no Windows, lê a tela pelo psmux (até 3 s por leitura, dezenas de leituras por entrega), então a
sessão saudável e ocupada recusava envio e Orientar. O relatório `faovszas` (DESKTOP-JDPII8I,
0.1.0.9735, 08/11) teve 12 recusas em 7 min com o Claude trabalhando. Na DELPHI-02 (0.1.0.9783), o 3º
de 6 envios a um Claude trabalhando voltou 503 depois de 1,13 s; com a correção, 12 de 12 envios
passaram (um esperou 1,64 s) e 4 Orientar entregaram em 3–9 s.

A espera fica só na escrita: `writable()` é chamado também por quem só quer saber se a entrada
existe (roteamento do Codex, ponte do convidado, `codex_relaunch` com trava compartilhada), e esperar
ali prendia esses caminhos. O teto de 60 s é o do fechamento da porta e fica abaixo dos 75 s do
transporte do Python; um ator travado de verdade é reaberto depois dele. Não resolve: ocupado e
travado só se distinguem pelo relógio; publicar a saúde do ator fora da caixa de mensagens tiraria a
espera.

## Compactação da sessão parada sem terminal (08/11/2026)

O Claude Code tem a compactação da conversa parada (`idleCompaction`, ligada por padrão): com
cache de 1 h e contexto de pelo menos `max(100000, CLAUDE_CODE_IDLE_COMPACT_MIN_TOKENS ?? 200000)`,
ele resume a conversa a ~0,9 h parada (~54 min), antes de o cache vencer. Medido nos transcripts
deste notebook: as sessões com terminal seguiam compactando até a 2.1.319, e as sem terminal
(`sdk-cli`) pararam depois de 22/10/2026 (última que compactou: 2.1.306). A causa no CLI não foi
investigada.

O Hangar manda o `/compact` só nas sem terminal, aos 56 min, depois de quando o próprio Claude
compactaria. Se ele voltar a compactar, o `compact_boundary` marca a sessão como feita e o Hangar
não repete. O prazo conta da última chamada à API, porque o cache só se renova nela. Evento de
trabalho de fundo, hook ou status não renovam o cache e deixavam a conta atrasada. O teto de
59 min deixa a chamada do resumo cair com o cache ainda válido. Depois do backend reiniciar, o
`usage` relido do transcript não prova cache quente: a sessão espera a próxima resposta.

## Avisos do Claude sem terminal (02/11/2026)

O motor do Claude sem terminal (`crates/hangar-claude-engine/src/claude.rs`) jogava fora, no `_ => return` de `on_system`,
eventos que o terminal mostra: nova tentativa da API, MCP e plugin que não subiram, hooks, avisos da
CLI, troca de modelo por recusa. O `terminal_reason` do `result` também não aparecia. Plano e decisões:
`docs/planos/2026-11-02-claude-avisos-sem-terminal.md`.

| Evento | Canal |
|---|---|
| `system/api_retry` | rótulo `Nova tentativa N de M em X s · erro S` (ou `· sem resposta da API`), sai na próxima linha de resposta, inclusive de subagente |
| `init.mcp_servers` `failed`/`needs-auth`, `init.plugin_errors` | **uma** nota por vida do processo, com até 5 nomes por linha ("e mais N"). Na prova ao vivo, a conta com os plugins instalados trazia uns 20 conectores sem login ou que não sobem: uma nota por servidor despejava 20 notas a cada processo |
| `hook_started`/`hook_response` (flag `--include-hook-events`) | rótulo `Rodando hook {hook_name}…` só depois de 3 s; `outcome: error` com `exit_code` diferente de 2 vira `Hook falhou — …`; as falhas seguintes do mesmo `hook_name` (com qualquer motivo, porque o `stderr` muda a cada chamada) nesta vida do processo e nesta conversa não viram outra nota: somam, e a linha da primeira é regravada na fila com `(falhou N vezes)` no fim do turno, ou na hora quando a falha vem fora de turno (o sucesso não zera a conta: vários hooks dividem o mesmo `hook_name`); `exit 2` (bloqueio) só no diário (`claude_hook`) nos eventos em que o motivo vai ao modelo (`PreToolUse`, `PostToolUse`, `Stop`, `SubagentStop`) e no `UserPromptSubmit` (o prompt barrado já é bolha retida); nos outros (`SessionStart`, `Notification`…) a CLI o mostraria só à pessoa, então vira nota; os rótulos de nova tentativa e de hook só valem com turno em curso (chamada de fundo também tenta de novo, e hook assíncrono pode não responder); `terminal_reason` que esta versão não conhece vai só ao diário (`claude_terminal_reason`); sucesso no diário em tipo próprio (`claude_hook_ok`) para não gastar o teto das falhas |
| `system/notification` | `high`/`immediate`: nota única por `key` + texto; o resto, diário |
| `model_refusal_fallback`, `model_refusal_no_fallback` | nota a cada ocorrência |
| `result.terminal_reason` anormal | nota `Turno parado: …` e o mesmo texto no começo do detalhe da faixa de erro; fim normal e parada pela pessoa ficam de fora, e também o turno que bateu no limite de uso ou ficou sem login, que já têm aviso próprio. `stop_hook_prevented` e `hook_stopped` não viram nota: o estado leva `turn_note: "Um hook parou o turno"` por 8 s depois do fim do turno, para a linha de fim de turno dos clientes (fora do `label`, que parado ainda traz o agente em segundo plano). `blocking_limit` é o limite de **contexto** e `rapid_refill_breaker` a compactação automática em laço (lido no binário 2.1.316): o limite de uso chega como `api_error` com `api_error: "usage_limit_reached"` |

Formatos lidos de um `claude -p` 2.1.316 real (fixtures em `crates/hangar-claude-engine/tests/fixtures/claude_events/`):
`hook_name` é `Evento:matcher` ou só o evento; `exit 1` e `exit 2` chegam ambos como `outcome: "error"`,
distintos pelo `exit_code`; hook `async` emite `hook_started` igual aos outros (não dá para separá-lo, e
o `result` limpa o que ficar aberto); `UserPromptSubmit` emite os eventos antes do `init`; MCP com
comando inexistente chega como `failed` sem `error`; o último `api_retry` é seguido de `result` com
`subtype: "success"`, `is_error: true` e `terminal_reason: "api_error"`.

"Por vida do processo" foi a escolha dele (02/11/2026) no lugar de "por conversa": o relançamento por
ociosidade mostra a nota de novo. O motor também nasce quando o Rust reinicia e adota o processo vivo, e
o `hydrate` repassa o `init` gravado; a nota já está na conversa, por isso o repasse só marca a chave.
Limite: processo que subiu com o servidor fora não mostra a nota daquela vida. O diário é o log privado,
com teto de 30 por sessão, geração e tipo. O motor conta o mesmo teto por tipo e para de pedir a gravação
depois dele: cada pedido custa uma tarefa bloqueante e um redesenho, e com `--include-hook-events` há
vários hooks por chamada de ferramenta.

Fora desta fase, vistos no binário 2.1.316: `system/model_fallback` (troca de modelo por sobrecarga ou
modelo ausente, a mesma família da recusa), `system/api_error` e `system/instruction_size_warning` vão
só ao diário como `system/*`.

## Avisos do Claude com terminal pelo transcript (02/11/2026)

O usuário vetou ler a tela do terminal para isso ("ler da tela é sempre um caminho ruim"); o que não sai
por transcript ou plugin ficou de fora. Plano: `docs/planos/2026-11-02-claude-avisos-com-terminal.md`.

| Aviso | Fonte no transcript | Nota |
|---|---|---|
| Hook que falha | anexo `hook_non_blocking_error` (`hookName`, `stderr` com o prefixo "Failed with non-blocking status code: ") | `hookfail:{uuid}` na primeira do arquivo; as seguintes só somam. O `/history` devolve a primeira com "(falhou N vezes)"; ao vivo a repetição não gera evento. Leitura que começa no meio conta antes as falhas de `[0, início)`, só nas linhas com a marca |

**Uma nota por hook, com o total (14/11/2026).** A soma por turno deixava passar o caso que mais repete: um
usuário tinha dezenas de cartões iguais de `SessionStart:compact` (pasta do plugin inexistente na conta), um a
cada compactação, porque a falha fora de turno nunca somava. E o `stop_hook_prevented` saía depois de quase
toda resposta de quem tem hook de fim de turno que segura a resposta por rotina. Sem terminal a conta vale
pela vida do processo e zera na troca de conversa; com terminal, pelo arquivo do transcript, que não marca a
troca de processo. Sem terminal a linha regravada sai de novo no chat ao vivo com o mesmo id (o cliente a troca
no lugar), menos a nota que já era velha quando o seguidor da fila nasceu: quem não a carregou ganharia uma
nota nova no fim. Com terminal a repetição não gera evento e o total aparece quando a conversa é recarregada.
| Nova tentativa da API | `system/api_error` (`retryAttempt`, `maxRetries`, `error.formatted`), uma linha por tentativa em corrente | `retry:{uuid}` na tentativa 1; `retry-ok:{uuid}` na primeira `assistant` depois de mais de uma; terminou em `isApiErrorMessage` = sem fecho |
| Recusa | `assistant` com `stop_reason: "refusal"` | `refusal:{uuid}` |

- **Fim de turno:** `system/turn_duration`, que não aparece em turno interrompido; o prompt seguinte também
  fecha, e o prompt que vem da fila com a sessão parada (anexo `queued_command`, sem linha `user`) também
  abre; no meio do turno o mesmo anexo é a mensagem injetada no turno em curso e não abre outro. Resumo
  da compactação (`isCompactSummary`, no meio do turno) e `/comando` local não são prompt. Leitura a partir
  do meio do arquivo só monta nota depois do primeiro começo ou fim de turno visto (fila e recado não contam:
  podem ser o meio do turno), e a nova tentativa só abre na tentativa 1: senão a 2ª falha viraria uma
  "primeira" com outro id e o cliente veria duas. Leitura do byte 0 já vale (a falha do `SessionStart` vem
  antes do primeiro prompt). A cauda ao vivo, a do aparelho que volta e a janela do `/history` são semeadas
  desde o último `turn_duration` (até 4 MiB para trás), porque a janela não cobre um turno longo e o histórico
  recarregado tem que mostrar as notas que o ao vivo já mostrou.
- **Nota não é resposta:** `retry-ok:` e `refusal:` saem como `assistant_msg` depois da resposta real;
  `committed_from_event` os ignora, senão a resposta gravada voltaria como prévia.
- **Linha `cli` × `sdk-cli`:** o mesmo transcript pode ter os dois modos (conversa retomada no outro). Em
  `-p` a CLI também grava hook e recusa; filtrar pelo provider não bastava.
- **Quem liga:** `with_notices()` no `FileTail` e no `backfill`, e `merged_history_with_notices` só na rota
  `/history` do chat. O resto (`merged_history`, `_capped`, `_window`, `message_tail`, push, loops,
  `last_committed`, retomada, subagentes, `each_event`, busca, transferência, arquivo, lista, retorno da
  filha ligada, ditado, leitura em voz) fica sem as notas: procuram a última resposta ou o texto da pessoa,
  e uma nota `⚙️` viraria a resposta.
- **Ficou de fora:** MCP ou plugin que não subiu, hook lento, notificação da CLI e o modelo de troca na
  recusa: nem transcript nem evento de plugin no 2.1.316. O `reason` do `turn.complete` do plugin só tem
  `aborted`, `refusal`, `error` e `answer` (lido no binário), sem o motivo da parada.

## Ações dos avisos: reinstalar plugin e consertar hook (16/11/2026)

Segunda parte do redesenho dos avisos. Decisões do usuário: ação principal na própria linha (2B);
"Reinstalar plugin" pela reinstalação que já existe (8A); "Consertar…" abre uma sessão pequena só com o
erro e os arquivos de configuração, e o resultado volta em uma linha sem acordar o turno (3A); hook cujo
script mora na pasta de um plugin que sumiu ganha "Reinstalar plugin" no lugar de "Consertar…" (1A);
depois de reinstalar, "Recarregar conversa" (2B); confirmação antes de abrir (3A); a pessoa fica na
conversa de origem (4A); no celular o botão fica na linha e o título corta.

- **Quem decide o botão é o servidor**: `notice_meta.action` = `reinstall_plugin` (com `plugin` =
  `nome@marketplace`, válido por `PluginId::parse`) ou `fix_hook`. O caso real que motivou o pedido
  (pasta do plugin `SessionStart:compact` sumida na conta) chega como hook que falha, não como erro de
  plugin; com terminal a CLI nem grava erro de plugin. Por isso a ação de hook olha o caminho do script:
  `…/plugins/cache/<marketplace>/<nome>/<versão>/` com a pasta da versão ausente vira reinstalar. Com
  terminal o caminho vem do `command` do anexo, que **não** entra no aviso (pode ter segredo e o aviso
  chega a convidados); sem terminal o CLI não manda o comando, e só o erro que cita o caminho vale. A
  existência da pasta é lida quando o aviso é lido: o reparo automático (`spawn_repair`) pode trazê-la
  de volta, e o aviso antigo relido passa a mostrar "Consertar…".
- **Reinstalar** é a rota de plugins (`POST /api/plugins/{id}/install`); refazer a conta fica com a
  reabertura, que reconcilia a conta em toda subida do Claude.
- **Consertar…**: `POST /api/sessions/{name}/notice/fix/preview` e `/notice/fix`, só do dono, com
  `{notice_id, subject, detail, blocking}` vindos do app (quem pode abrir sessão com qualquer pedido;
  a saída do hook vai cercada no pedido como dado). A sessão nasce **solta**, sem `link`: a filha ligada
  pareava a origem (selo, sem adormecer, e entrava no grupo dela). Ela nasce no Sonnet, sem terminal, na
  conta e pasta da origem, e **sem hooks (`disableAllHooks`) só quando o hook bloqueia**: o laço só
  acontece com hook que bloqueia, e `disableAllHooks` desliga também as travas do Hangar (cofre). A
  flag (`disable_hooks` no pedido, `hooks_off` no spec) não vem do fio.
- **Volta por nota**: `~/.hangar/notice-fixes.json` diz de qual aviso e conversa é cada sessão de
  conserto, gravado antes de abrir. O vigia (`notice_actions::spawn`) acompanha a lista enquanto houver
  conserto: sessão parada 20 s com resposta posterior à abertura grava `fixdone:<aviso>:<tentativa>` na
  fila da origem pelo `AppendLocal` (com `asleep_queue_action` na adormecida), nunca pelo `/input`. Duas
  horas sem resposta gravam `failed`. A nota de andamento `fix:<aviso>:<tentativa>` sai na abertura; os
  clientes a usam para a linha do aviso e não a desenham.

## Plugin reinstalado com a sessão aberta (28/10/2026)

Codex 0.165. Sintoma: toda chamada de ferramenta da TUI mostrava `Hook failed` /
`plugin contents changed; hook approval required`, a sessão inteira, depois de cada atualização.

- Hook de plugin tem duas aprovações: `trusted_hash` (a declaração) e `trusted_content_hash` (o
  conteúdo da pasta do plugin, `plugin_fingerprint.rs`, que ignora `__pycache__`, `.pyc`, `.venv`
  e `.egg-info`). O conteúdo é conferido a cada execução (`plugin_trust.rs`). Sem
  `trusted_content_hash`, vale uma linha de base gravada na primeira aprovação em
  `<CODEX_HOME>/.hook-trust/`, que nunca muda depois.
- O `currentHash` do `hooks/list` de hook de plugin é `declaração/conteúdo`; o `config/batchWrite`
  o separa nos dois campos (`config_manager_service.rs`). O lançador já gravava esse valor.
- O que falhava: a reinstalação vem do `POST /api/harness/codex/integracao/sessao`, em segundo
  plano, depois da aprovação do lançador. Às 08:25 e às 11:55 o cache de todos os plugins foi
  regravado. A sessão já aberta tem a confiança em memória, e `reloadUserConfig` só recarrega o
  app-server que recebeu a escrita: aprovar pelo arquivo deixou a `hangar-2` recusando até
  receber a escrita pela própria conexão.
- Cada sessão Codex tem o seu app-server, então a correção é no ator, que já tem a conexão (com e
  sem terminal). O primeiro lote de hooks depois da mudança ainda falha uma vez; os seguintes
  passam.

### Reaprovação antes da recusa (03/11/2026)

Codex 0.166. Sessão `jefferson` aberta às 08:22:49: às 08:23:18–29 o próprio app-server
(`plugins-marketplace-auto-upgrade`, `core-plugins/src/manager.rs`) reinstalou caveman, last30days e
um plugin de marketplace privado, que tinham commit novo no git. O turno das 08:23:22 teve cinco `Hook failed` nas três
primeiras ferramentas; a reaprovação reativa gravou o `config.toml` às 08:23:31 e as chamadas de
08:23:34 em diante passaram.

- A atualização automática roda em toda subida com plugins ligados e não tem opção para desligar.
  O Codex só aprova sozinho plugin remoto da OpenAI (`effective_plugin_change.rs`), nunca o de
  marketplace git.
- O app-server não avisa o cliente quando termina: o `skills/changed` vem de um observador de
  arquivos com atraso de 10 s.
- Por isso o ator observa `<CODEX_HOME>/plugins/cache` (um observador por conta, dividido entre as
  sessões: são ~3.300 pastas) e, 500 ms depois do último evento, faz a mesma rodada `hooks/list` +
  `config/batchWrite` sem aviso e sem gastar a rodada reativa do turno. Leitura de arquivo e
  bytecode Python não acordam: o próprio hook rodando abriria os arquivos sem fim.
- Os dois lançadores (`scripts/hangar-codex-tui` e `launch_if_needed` do sem terminal) rodam
  `codex plugin marketplace upgrade --json` no `CODEX_HOME` da conta antes do app-server, no
  máximo uma vez por hora por conta (decisão do dono em 19/11/2026; antes era em toda abertura):
  é a mesma função da atualização automática (`marketplace_cmd.rs` → `manager.rs`), que também
  reinstala o cache dos plugins, então a do app-server não acha nada novo. A marca
  `.hangar-marketplaces-upgraded` na pasta da conta só é gravada quando a conferência termina bem;
  dentro da hora, o plugin que mudar é reinstalado pelo app-server e reaprovado pelo observador.
  Superada em 02/12/2026: a conferência saiu da abertura
  ([integração sem espera](#integração-do-codex-sem-espera-02122026)).
  Custa ~5 s com 10 marketplaces e nada a atualizar (medido duas vezes: 5,6 s e 5,2 s); roda depois
  da atualização do Codex porque no Windows o binário não troca com outro `codex` aberto. Falha ou
  prazo de 20 s só registram e a abertura segue (sem rede, o `git fetch` não segura a sessão; o
  observador do ator reaprova o que mudar depois). Conta sem `plugins/cache` ganha a pasta vazia
  na abertura, para o observador ligar desde o começo.
- Uma reinstalação feita por qualquer sessão da conta quebra a confiança das outras sessões abertas
  dela; cada ator recarrega a própria, porque o `reloadUserConfig` só vale no app-server que recebe a
  escrita.
- `--dangerously-bypass-hook-trust` (ou `bypass_hook_trust` no `config` do `thread/start`) liga
  todo hook sem revisão, inclusive o `.codex/hooks.json` de repositório clonado. Recusado pelo dono.

## Hook, comando em segundo plano e saída parcial no app-server (28/10/2026)

Codex 0.165, app-server WebSocket com dois clientes na mesma thread (um abriu, o outro fez
`thread/resume`, como TUI e Hangar), `CODEX_HOME` de teste com um hook de usuário que sai 127 e
um hook de plugin com o conteúdo trocado depois da aprovação. Nada disso vai ao rollout.

- **Hook.** Todo hook manda `hook/started` (`status` `running`) e `hook/completed`, mesmo o de
  0 ms; os dois chegam aos dois clientes. O `params` traz `threadId`, `turnId` e `run`. Falha vem
  como `status` `failed` com `entries` `[{kind: "error", text}]`: `"hook exited with code 127"` e
  `"plugin contents changed; hook approval required"`. `run.source` é `user` ou `plugin`,
  `run.sourcePath` é o `hooks.json`, `run.eventName` em camelCase (`preToolUse`,
  `postToolUse`), `statusMessage` nulo sem mensagem declarada. O `run.id` termina no id do item da
  ferramenta (`pre-tool-use:1:<sourcePath>:exec-<uuid>`): dá para ligar o aviso ao comando.
- **Comando que segue rodando.** Um comando que o modelo deixa rodando recebe `item/started`
  `commandExecution` com `status` `inProgress`, `processId` e `source` `unifiedExecStartup`; o turno
  fecha (`turn/completed`) sem ele. O `item/completed` (`status` `completed`, `exitCode`,
  `aggregatedOutput`) só chega quando o processo sai — 88 s depois do fim do turno no teste. Os
  dois clientes recebem.
- **Saída parcial.** `item/commandExecution/outputDelta` (`itemId`, `delta`) chega nos dois
  clientes, também depois do turno fechado. Sem limite de ritmo: um `seq 1 30000` virou 21 pedaços
  de até 8192 bytes em 7 ms; saída de linha em linha vem um pedaço por linha. A saída escrita
  logo na largada (antes do `item/started`) não vem em delta, só no `aggregatedOutput` final.

## Diálogo de confiança com a pasta já confiada (23/10/2026)

Uma sessão aberta numa worktree em `~/.hangar/worktrees/`, numa conta adicional do Hangar
(Claude 2.1.309 em bypass), nasceu presa no "Accessing workspace… Yes, I trust
this folder", embora a etapa `confiar_pasta` da abertura tivesse gravado a marca às 06:27:42, antes
do Claude subir. O repositório versiona um `.claude/settings.local.json` com regras de permissão,
que acrescenta ao diálogo o aviso "This folder pre-approves 5 tool permissions".

O que não é: num diretório descartável, com o mesmo binário, o `settings.local.json` real, dentro de
worktree e em bypass, a marca gravada antes da subida bastou em todos os testes. Caminho real,
conta do pane e executável batiam; o `hangar-conta --prep` roda antes da marca.

O que sobra: a conta tinha várias sessões vivas, e o CLI grava o `.claude.json` (lê, muda, troca
por renomeação) sob a trava `.claude.json.lock`, que a Hangar não segurava. Uma gravação que leu o
arquivo antes da marca a apaga ao trocar. Não provado: o CLI relê o disco antes de gravar e, num
teste em sequência, a entrada de fora sobreviveu; as cópias de segurança do CLI só cobriam os
últimos minutos. Por isso a trava entrou junto do registro: se o diálogo voltar com
`trust_flag_present`, a causa é outra; com `trust_flag_absent`, alguém apagou a marca.

## Trava vencida do `.claude.json` sai inteira (03/12/2026)

Telemetria anônima (versões a partir de 0.1.0.12965, lotes de 02 a 03/12/2026): `computer_control_register_failed`
com causa `lock_abandoned` 75 vezes em 8 máquinas (Linux e Windows), `jev_startup_migration_failed`
`step=chave` 28 vezes em 7 máquinas, `claude_trust_lock_unavailable` 1 vez. As mesmas máquinas repetiam:
`lock_config` devolvia `Abandoned` para a trava vencida e deixava a recuperação ao Claude Code.

Por que ela não saía: a lista tratava `~/.claude.json.lock` como pasta de conta (corrigido em `cbe8563b3`),
e quem grava estado nas contas criou `.hangar-state/`, `.hangar-askq/`, `sessions/` e `.hangar-conn.json`
dentro dela. Nesta máquina a pasta estava assim desde 14/11. O Claude Code 2.1.335 embute o
`proper-lockfile`: `mkdir`; existindo, `stat`; mtime com mais de 10 s, `rmdir` e um novo `mkdir`; quem
segura renova o mtime a cada 5 s. `rmdir` em pasta cheia falha, então nem ele a tirava, e cada escrita
dentro dela renovava a data.

Agora `lock_config` recupera a vencida no mesmo critério (mtime com mais de 10 s), mas por troca de nome:
move a pasta para `<trava>.<pid>-<ns>.lock`, confere a data de novo e só então a apaga inteira. Se outro
processo recuperou a trava no meio e pôs a dele, a movida está nova e volta para o lugar. O nome termina
em `.lock` para a procura de contas em `~/.claude*` não a tomar por conta. `Abandoned` fica só para a
vencida que não saiu (o motivo vai ao log).

## Voz para quem não conhece o app (22/10/2026)

Uso real de uma pessoa sem experiência com IA: a voz nunca sugeriu abrir sessão, prometeu abrir e não
abriu, e continuou avisando de sessão que ela mandou parar de acompanhar. Causas no código:

- O prompt do organizador proibia oferecer ("Não ofereça mandar trabalho…") e só abria sessão com pasta dita.
- `open_session` exigia `folder`: sem ele o parse dava `Unknown` e o modelo ouvia "Ferramenta inexistente:
  open_session"; "qualquer lugar" voltava "Não achei pasta com esse nome. Peça o nome exato ou o caminho."
- A trava de fala repetida (30 s) recusava a insistência mesmo quando a original não tinha feito nada.
- Transcrição da chamada da Lhais (máquina Windows dela): quase toda fala chegava duas vezes e, depois da
  segunda, a nota "A última entrada repete uma fala que você já tratou… termine sem escrever nada". O
  organizador encerrava vazio sem ter aberto a sessão; abriu só na quinta insistência, e o envio do pedido
  do iPad só saiu depois de ela mandar "usa a ferramenta". A própria voz admitiu: "tratei as falas
  repetidas como motivo para ficar em silêncio".
- Na chamada de 20/10 (`hangar-server.log`, 15:11:17–19) a sessão foi criada, o aparelho recusou a troca
  (`tool result ok=false`) e a abertura inteira virou falha (`rust.voice_failed codigo=open_session`); a voz
  disse "a máquina está desconectada", o que era falso.
- `unfollow_session` só tirava a sessão de `followed`; a vigia (`watch.rs`) falava também a da tela, a com
  pedido pendente e a com pergunta, e todo envio voltava a acompanhar.

## Religação ao mesmo cano vivo e avisos fora da tela (20/10/2026)

(Branch `fix/session-recovery-and-alerts`, plano
[`2026-10-20-session-recovery-and-alerts.md`](../superpowers/plans/2026-10-20-session-recovery-and-alerts.md);
decisões do Jefferson de 20/10, D1–D7 e P1–P4 no plano.) O critério dos avisos e a tabela de
códigos estão em
[plataforma.md](plataforma.md#aviso-na-tela-só-para-ação-que-falhou-ou-bloqueio-real-20102026).

**Antes, no Rust.** Socket do cano que caía sem `cano_saiu`, com o cano vivo, virava erro
`cano_closed` + `cano_saiu` sem código: a sessão aparecia morta (`runtime_falhou`). A religação do
Claude dependia de `schedule_claude_respawn`: no máximo 3 tentativas, e saía calada se faltasse
receita, nascimento ou vínculo; depois a fila virava "não chegou". Na subida do servidor, uma
tentativa por sessão, com a falha só no log. Escrita com a sessão nesse estado levava 503
`runtime_unhealthy` na hora. O Python fazia diferente: queda com o pid do cano vivo não gravava
problema e agendava religação, uma tentativa a cada 10 s por sessão, sem limite.

**Decisões.** D1: falha da ponte servidor ↔ cano ↔ agente nunca encerra sessão viva; o cano
cumpre, sem terminal, o papel do tmux. D2: espera crescente enquanto o cano viver, sem prazo de
desistência, sem copiar o laço fixo de 10 s; uma tarefa por sessão, estado de tamanho fixo, e
gatilho só acorda a tarefa que existe (a preocupação dele era consumo e vazamento, não causa
provada). D3: para quando o cano morre, a sessão fecha ou muda de geração, ou falta dado
permanente, registrado uma vez. D4: nenhum cliente mostra "reconectando". D6: a escrita feita na
queda entra na fila e sai ao religar. P4: Codex sem terminal igual, sem teto enquanto o cano viver;
à pergunta dele ("se eu mandar uma msg ele vai ficar em erro pra sempre?") a resposta adotada foi a
espera curta com mensagem esperando e o aviso `headless_delivery_stalled` após 60 s, com Reabrir;
o servidor não reabre sozinho.

**Como ficou.**
- `runtime/cano_reconnect.rs`: `CanoReconnect` substitui a vaga de religação do Codex com terminal e
  serve aos três (Claude e Codex sem terminal, app-server adotado do Codex com terminal, este com
  1 s × 1,5 até 10 s). `ClaudeEngine::transport_lost`/`reattach` e `CodexEngine::reattach` trocam o
  transporte sem perder o motor: no Codex, cartões com o mesmo `interaction_id`, uso, limites e
  avisos como `codex_limite_uso`. Ao religar, `confirm_inputs` confere o que saiu antes da queda.
- Uma tentativa pode levar perto de 25 s (prazos de conexão do `cano.rs`); a espera conta do fim da
  anterior. A conferência de vida a cada 5 s existe para a morte aparecer numa espera de 300 s.
- Mesmo processo = `process::liveness == Ours` e nascimento igual ao gravado. No Linux o nascimento
  sai do `btime` relido, que o relógio ajustado (NTP) desloca: tolerância de 1,5 s.
- Erro permanente é só ausência (vínculo, nascimento): `cano_reconnect_stopped`. Sidecar ilegível é
  passageiro porque no Windows a leitura no meio da troca falha. O ator não entra em erro: o feed
  (`state/runtime_feed.rs`) o mostraria como faixa; se a pessoa escrever, o aviso de 60 s cobre.
- `End` sem código de saída com o cano vivo também religa e vai ao diário como
  `cano_protocol_invalid`. Cano morto vira `headless_processo_caiu` com detalhe
  `"cano_closed sem código de saída"`.
- Subida e abertura sobre cano vivo de antes que recusa conexão (`open_headless_locked` com
  `adopt_unreachable`, só Claude): o ator nasce sem conexão (`spawn_unconnected_with`) e religando,
  com `initialize` adiado. Cano recém-subido pela reabertura que não atende continua falhando na
  hora. `park_idle_claude` conta socket fora como aberto: não estaciona nem mata.
- Reabrir com o aviso ativo: `claude_current` deixa passar `erro_sessao_iniciando`,
  `erro_sessao_trabalhando`, `erro_fila_pendente` e `erro_sessao_esperando_resposta`, e a fila vai
  para a vida nova; sem o aviso as recusas ficam. A chamada pode levar até `STARTUP_WAIT` (5 min).
  No Codex, `Watcher::restart` já não recusava; o `transport_lost` dele encerra na hora as respostas
  abertas (`NotWritten` se não saiu, `Unknown` se saiu).
- `codex_sem_conexao` (P2) e a queda do controle do Codex com terminal (`codex_control_lost`, antes
  `runtime_falhou` com "reconectando…", contra D4) vão ao diário; app-server morto (`Gone`) segue
  `runtime_falhou` na tela.

**O caso `ipad-prova`.** No log do servidor (`~/.hangar/logs/privado/hangar-server.log`, 18/10
13:49 → 20/10), `cano_closed` às 17:50:55Z e 3 religações automáticas que falharam em
`lifecycle_sidecar_read`. O diário (`uso-2026-10-20.jsonl:168`) mostrou que foi fechamento pedido
pelo dono, pelo nome no Python (`registry.py:2547-2563`: apaga o sidecar e mata o cano com o ator
do Rust aberto), no binário da `beta` anterior a `3ae696a96`. Agora: sidecar ausente em duas
leituras que toleram a troca do Windows tira a entrada sem matar nem dar erro
(`release_closed_by_name`, `claude_sidecar_absent` no diário); `close()` sem kill ganha da
religação em curso; o `DELETE` de Claude que entra pelo Connect (8768) vai ao Rust
(`POST /__hangar_server/claude/<nome>/close`, contrato interno 85 → 86 depois de juntar a `main`),
com quem pediu no diário; a saída do grupo desse fechamento fica com o Python, que lê a fase do
`orq` antes, para o Rust não perguntar de volta numa chamada dele. O Reabrir pelo Connect também vai
ao Rust (`POST /__hangar_server/claude/<nome>/recarregar`). Pi, omp e Kimi seguem fechando pelo nome
no Python.

**Fora desta entrega.** `lifecycle_process_read` repetido nas sessões com terminal (17× no mesmo
log) e `runtime_closed` uma vez por minuto já tinham causa e correção (`3ae696a96`;
`48b13ba3b`/`9be470545`/`eb9c74c9b`/`9a19ab7b5`). O cano que para de aceitar conexão com o
processo vivo continua sendo religado sem fim; sem mensagem esperando não há aviso, com mensagem
aparece `headless_delivery_stalled`. Consertar o cano surdo é no `hangar-cano`, fora da branch
(D7).

## Saída do cano perdida: o estado segue o transcript (21/10/2026)

**O caso real (uma sessão Claude sem terminal "Trabalhando" havia 14 h).** No log do cano (`cano-63f411cf11d4f0ad.log`, 20/10): `15:26:40 leitura do
stdout do claude falhou: linha acima do teto` com o binário anterior a `021564ace`. O cano seguiu
vivo, escrevendo no stdin e sem ler o stdout. Às 15:32 a mensagem foi entregue (`outcome="direct"`) e
respondida: o transcript termina em `assistant` `end_turn` às 18:32:06Z e `stop_hook_summary`. O
`result` nunca chegou, e a vista ficou `working` por mais de 14 h; a conversa no app vinha do
transcript e funcionava. A religação não age porque o socket não caiu.

**Decisão.** O estado, não a sessão, é que estava errado. O ator do Claude sem terminal confere o
transcript pelo mesmo `ReceiptIndex` da confirmação (que agora guarda o último fim de turno): turno
aberto, fim no transcript depois da última mensagem da pessoa, a entrada ativa e toda despachada
provadas, e o cano calado por `OUTPUT_LOST` desde a última linha e desde o carimbo do fim. Então
encerra o turno na vista. Daí em diante, na mesma vida, o fim de cada turno vem do transcript. Matar
o filho no cano (desfeito em `7de6112a0`) e trocar o processo pelo servidor contrariam D1/P4 e não
foram adotados. O cano novo já pula a linha acima do teto (`021564ace`); a detecção cobre o cano
antigo ainda vivo e qualquer outra surdez.

**Limites.** Entrada cujo texto não se prova no transcript (comando local, anexo) deixa o turno
aberto, como antes. Pedido de permissão ou pergunta que só chega pela saída do cano não aparece com
o cano surdo. Testes: `runtime_actor::cano_reconnect::a_turn_*` e `adopting_a_mute_cano_*`.

## Entradas juntadas pela CLI numa mensagem só (14/10/2026)

Na prova de ponta a ponta da fila, duas entradas orientadas no mesmo turno ("fila A editada" e
"fila C terceira") chegaram ao modelo como uma mensagem `user` com dois blocos de texto, e o
`/history` mostrava só a primeira: os dois parsers liam apenas o primeiro bloco. A confirmação não
dependia disso (o recibo e o índice de linhas confirmadas já liam todos os blocos, uma ocorrência
por bloco), então a entrada sumia da conversa sem voltar como bolha.

Com o texto juntado por `\n`, a entrada de uma linha continua casando com a própria linha: as
chaves de commit (`chaves_de_commit`/`_chaves_de_commit`) e o dedup dos aparelhos
(`especificidade`/`claim`) aceitam a entrada que é uma linha da mensagem. A entrada de várias
linhas não é linha da mensagem juntada (`a\nb` dentro de `a\nb\nc`), e ficava repetida no
`/history` até o recibo confirmar: por isso o parser leva o texto de cada bloco no `commit_blocks`
(campo interno, como o `offset`), e o `/history` soma as chaves de cada bloco às da mensagem. Nos
aparelhos, a mensagem real aposenta pelo texto só a bolha dona (regra antiga, de propósito: duas
"ok" na fila e uma real deixam a segunda visível); as outras saem pelo `queue_confirmed` do recibo.

Bloco seguinte que é marcação do harness (`<task-notification>`, `<command-name>`, "Base directory
for this skill:"…) ficava cru na bolha; agora fica de fora, como já ficava no primeiro.

Limite que fica: primeiro bloco só com `<system-reminder>` ainda tira a mensagem inteira da
conversa, porque `<system-reminder>` está entre os prefixos de marcação e o teste de comando lê o
primeiro bloco cru. É anterior a esta mudança e não há transcript local com esse formato para
provar que ele acontece.

## Rodapé do `/permissions` do Codex (27/12/2026)

Trocar o Codex com terminal para sem terminal, e ver ou mudar a permissão dele pelo app, recusava com "o seletor de
permissões do Codex abriu pela metade". O Hangar só considera o menu pronto quando vê o rodapé, e esperava "Press enter to
confirm or esc to go back". O Codex passou a escrever "enter select · esc back", no menu e na tela "Enable full access?".

- Visto no 0.177.4 (Linux) e no 0.180.0 (DELPHI-02). A [prova da migração](../migracao-rust/parte4/prova-real.md) já tinha
  anotado o texto novo no 0.159.3.
- Enquanto carrega ("Loading permission profiles…"), o Codex novo já mostra título e rodapé, sem opção nenhuma. Por isso o
  menu só vale como pronto com o rodapé e as opções.
- As telas do 0.177.4 são as fixtures `pane_codex_permissions_short_footer.txt` e `pane_codex_full_access_short_footer.txt`.
- O rodapé novo não entra em `CODEX_FOOTERS` do `terminal_state.rs`: o menu de modelo usa o mesmo texto e viraria pergunta
  no app.

## Codex com terminal no Rust: adoção e dono único

(11/10/2026, branch `Hangar-rust`, contrato interno 52; desenho
[`2026-10-10-conversation-permissions-rust-design.md`](../specs/2026-10-10-conversation-permissions-rust-design.md).)
Antes, a tabela de escritas entregava o Codex com terminal ao Python, que mantinha um cliente
WebSocket próprio no app-server do pane. Agora o Rust é o único cliente Hangar dessa sessão, além
da TUI. A fronteira com o Python está em
[plataforma.md](plataforma.md#perguntas-permissões-e-ciclo-de-vida-no-rust-fronteira-com-o-python).

- **Adotar, não abrir.** A vigia (`Watcher` em `codex_terminal.rs`) adota pelo sidecar e pelo
  pane: endpoint de loopback, `app_pid`, chave e geração conferidos antes de conectar. Nada ali sobe
  app-server; abrir sessão nova segue no lançador Python. A posse é avisada ao
  hub (`codex_terminal_owned`), que passa a servir o feed do runtime em vez do `Monitor`.
- **Primeiro envio sem rollout.** Thread recém-criada sem turno não tem rollout e o `thread/resume`
  responde `no rollout found for thread id`; o primeiro envio vai mesmo assim, depois de conferir
  conexão e identidade, e a assinatura é retomada com espera crescente. Thread inválida, processo
  diferente ou falha de protocolo são erro visível; nunca abrir outra thread para contornar.
- **Recibo real.** O cliente WebSocket de `hangar-codex` podia terminar ao enfileirar a mensagem; a
  adaptação devolve `NotWritten`, `Written` ou `Unknown` de verdade. Fila local não é escrita.
- **Disputa app × TUI.** `serverRequest/resolved` traz `requestId` e `threadId`, não quem venceu
  nem a decisão (`schema/0.161.0.json`). Com terminal, a resposta escrita vira `Disposition::Unknown`
  (`decision_confirmed: false`) e o app mostra "sem confirmação" (409
  `erro_sem_confirmacao_resposta`); o cartão fecha no `resolved`. Sem reenvio automático. Pedido
  que o Hangar não mostra fica com a TUI (diário `codex_tui_request`), em vez do `-32601` do sem
  terminal: ali a TUI é um participante legítimo.
- **Permissões pelo seletor vivo.** `GET`/`POST /codex-permissions` leem e dirigem o `/permissions`
  da TUI, conferem o item sob o cursor e a confirmação extra de Full Access, e releem o modo
  efetivo. Prazo esgotado esperando a confirmação não prova que o diálogo não vai aparecer.
  Rascunho no composer nunca recebe o comando por cima: ia ao modelo como
  `<rascunho>/permissions`.
- **Relançar a sessão aberta é do Rust (decisão A do usuário).** `codex_relaunch.rs` troca terminal
  ↔ sem terminal e atende `/recarregar` do começo ao fim, sem devolver a posse ao Python (o
  `hand-over`/`python_client_released` saiu). Argv vai só com `--cwd`/`--resume` + `CP_SESSION_KEY`
  e o `hangar-codex-tui` completa pelo sidecar, para não haver segunda cópia do comando do
  lançador. O ambiente do Jev é montado pelo Rust (`codex_launch::jev_env`, que decide por
  `codex_launch::jev_destination`), uma das cinco cópias da regra do destino (lista em `plataforma.md`). Recibo da troca usa `call_id` determinístico (`codex-life:<geração>:<digest>`), para
  A→B→A não reaproveitar o recibo antigo. Trocar de conta de um Codex aberto não existe e não foi
  criado; importar do Claude abre um Codex novo e segue na abertura Python.
- **Modo desconhecido recusa.** O `stored_mode` transformava texto desconhecido em Full Access; agora
  recusa com código. Ausente segue Full Access, o padrão gravado pela abertura.
- **`DELETE` do dono (decisão A do usuário).** O Rust encerra pane, ator, app-server, sidecar, fila e
  a saída do grupo, depois repassa o mesmo pedido ao Python, que faz só a limpeza externa dele e
  não chama o Rust de volta.

Limites conhecidos (revisão de código, sem prova executada): o problema da queda do socket usa
`runtime_falhou` com detalhe, não um código próprio; entre `kill_pane` e o fechamento do registro o
ator ainda aceita escrita de quem já tinha passe; controles adotam só na próxima escrita; a vigia
pode adotar o terminal que sobrou de uma troca com 500. Pendente de uso real (Task 13, Step 4):
primeiro envio pelo app antes de qualquer turno, disputa nas duas ordens, `/permissions` com
rascunho (composer = última linha `›` com sugestão esmaecida), queda e volta do Rust sem matar TUI,
e DELPHI-02 (psmux, painel aberto, duas sessões com pane `%1`, `app_pid` do shim npm). Nada desta
entrada foi compilado nem testado ainda.

## Primeira mensagem do Codex com terminal abrindo (25/10/2026)

O lançador `hangar-codex-tui` só grava o sidecar no `thread/started`. Até lá o Rust não achava a
sessão e repassava a escrita ao Python, que, sem sidecar, a tomava por Claude e digitava no pane
depois de 12 s esperando um marcador de TUI que o Codex não tem (`_READY_MARKERS_BY_PROVIDER`). Caso
real (`hangar-2`, 09:07): o app criou a conversa e mandou a primeira mensagem; o `POST /input`
levou mais de 12 s, a conexão do celular caiu nesse meio e o app ficou com "não deu para confirmar"
para uma mensagem entregue. Agora `Watcher::opening` reconhece a abertura pelo pane
(`CP_PROVIDER=codex`) e a chave pelo ambiente da sessão; a fila é a mesma que o `prepare` da adoção
mantém (sidecar com a mesma chave, geração +1, linhas preservadas). Se a adoção acontecer entre a
decisão e a gravação, a gravação recusa (`codex_terminal_adopted_meanwhile`) e o texto segue pela
entrada do ator. Com o Rust fora (modo `python`) o Python continua digitando, por decisão do usuário.
Prova: `tests/it/runtime_codex_watch.rs` (`text_to_a_codex_terminal_still_opening_waits_in_the_rust_queue`
e vizinhos).

## O /clear e o rodapé do Claude Code

Medido em 06/10/2026, Claude Code 2.1.291, Haiku, backend isolado (issues #84 e #85, item 16 da
coordenação da migração).

**Rodapé.** Com agentes em segundo plano, abaixo do composer aparece `● main` / `◯ <subagente>`.
`↓` (o "↓ to manage") leva o foco à pílula ("Enter to view tasks") e, de novo, ao painel
(`↑/↓ to select`, depois `❯ ◯ … Enter to view · x to stop`). Com o foco lá, `/clear` digitado
não aparece no composer; o `x` para o subagente. O `←` com shells rodando abre outro diálogo,
"Background this session?", que é menu de verdade. Um Esc com o foco no painel ou na pílula só
devolve o foco ao composer: com o Claude trabalhando o turno continuou (o contador seguiu).
Telas em `backend/tests/fixtures/pane_agents_*.txt`, no contrato Python/Rust.

**Trava presa (#84).** O `/clear` digitado no painel não chegava ao composer: `prove_input`
falhava, a limpeza não se provava e a entrega voltava `unknown` em `input_proof`, sem Enter.
`Accepted | Unknown` erguia a `clear_barrier`; como a conversa não mudava, toda mensagem seguinte
voltava 503 `runtime_clear_barrier`, e o Recover a reerguia depois de reiniciar.

**Prazo.** O transcript novo nasce em menos de 1 s depois do Enter do `/clear`, e começa pelo
registro `<command-name>/clear</command-name>`. Com o Claude trabalhando, o `/clear` digitado fica
na fila do Claude Code e só rodou 21 s depois, no fim do turno: por isso a saída da trava exige a
sessão parada. Prazo de 10 s.

**Item 16.** Interromper o AskUserQuestion pelo app (Esc) mata o hook do plugin sem `/ask-fim`,
e o long-poll dele ficou aberto até a janela de 25 s fechar: `pergunta_pendente` dizia "aberta"
por até 35 s depois do Esc. O `/clear` mandado nesse intervalo era adiado (`question_open`) e,
sem linha na fila, sumia com 200; a mensagem seguinte não chegou em 60 s. Nos modos Rust e
Python. Depois da correção: `/clear` aplicado na hora e a mensagem seguinte entregue uma vez.

Fica de fora: no modo Python um `/clear` bem-sucedido volta 400 "resultado terminal incerto"
(a troca da conversa acusa vínculo mudado depois do Enter), também antes desta correção.

## Cartão de permissão segurado pelo hook

(06/10/2026, parte 4 da migração, Task 6; Claude Code 2.1.291, Haiku, modo manual, backend
isolado.) Sintoma: depois de pedir um `Bash`, a lista ficava `working` enquanto o chat mostrava o
cartão. Reproduzido duas vezes: com a lista do dono aberta (`app_presente`), o hook `perm.ts`
segura o `tool.check` em long-poll (`/api/plugin/ask`, janela de 5 s) e a TUI fica em
"running PreToolUse hooks… 6/10" sem desenhar cartão nenhum; o registro nativo segue `busy` e o
marcador `working` durante toda a espera (45 s). O `Monitor` já via a pergunta pelos fatos
empurrados (`question` com `perm:`); a lista não tinha fonte: confiava no registro e não
capturava. O Python de reserva (`registry.list_with_state`) tem o mesmo defeito.

Conserto: o `POST /internal/list/facts` leva `held` (`pergunta_pendente` das linhas Claude com
terminal, contrato 32), e a lista a mostra como o `Monitor` (`terminal_state::held_question`:
"ferramenta: resumo", Yes/No). Sequência em `tests/it/contract_terminal_cases.rs`
(`permission_card_after_bash`); `contract_terminal::permission_card_after_bash` confere lista e
`Monitor` rodada a rodada.

Com o `Monitor` vivo, a lista lê o último `state` dele (`state/published.rs`, por nome e session
id, limpo quando o `Monitor` acaba ou publica `dead`) e não captura o pane da sessão: nem a
classificação, nem a statusline, nem o radar de limite. Com 5 chats de 20 sessões sem marcador,
13 → 9,75 capturas por segundo e o Rust de 39 para 30,5 ms/s parado
(`docs/migracao-rust/parte4/medicao.md`, Task 6).

Aberto: depois do Esc o hook é cancelado sem `/ask-fim`, e a pergunta segurada vale até vencer
(35 s depois do último poll); o chat (e agora a lista) mostra o cartão nesse intervalo.

## Prévia da chamada em voo: o ● pisca

Medido em 05/10/2026, Claude Code 2.1.289. Com um comando rodando, a TUI desenha a chamada como
`● <descrição que o modelo escreveu> · 2s` e, embaixo, `⎿  $ comando (3s)`. Ao terminar, o bloco
vira `Ran 1 shell command`. A primeira linha não começa por `Bash(` nem por um verbo da lista, e o
`●` dela pisca: em quadros alternados ele some e a linha fica só recuada.

A prévia elegia a descrição como prosa nos quadros com `●`. Nos quadros sem ele, a varredura caía
no bloco de prosa anterior, e a descrição grudava nele como continuação. A prévia trocava a cada
piscada, e a pele Terminal subia e descia o tempo todo. Uma sessão real com dois `sleep 6`
registrou 36 trocas de prévia; com a regra, 4 (vazio, as duas frases e o "Pronto.").

A regra olha a forma, não o vocabulário: o parágrafo da chamada termina colado no `⎿`, e o da
prosa termina em linha em branco ou no próximo `●`. Os dois quadros reais estão em
`backend/tests/fixtures/pane_ferramenta_em_voo_*.txt`, cobertos pelo teste da prévia e pelo
contrato Python/Rust. Efeito colateral aceito: um aviso do sistema seguido de `⎿` (o limite de
uso em `pane_limite_uso.txt`) também deixa de virar prévia, e ele nunca foi texto da resposta.

## Cliente tmux somente de leitura não bloqueia envios ao pane

Medido em 04/10/2026, Linux com tmux 3.7c. Envios ao Claude pelo celular falharam repetidamente
com `client is read-only`; a rota os apresentou como envio incompleto, e as teclas de limpeza
do composer também foram recusadas. Havia um observador de controle anexado com as flags
`read-only,ignore-size,no-output`.

O `-t` escolhe o pane, mas `send-keys` também infere um cliente. Quando o cliente escolhido é o
observador, o tmux recusa o comando antes de enviar qualquer tecla, como confirma o
[código do tmux 3.7c](https://github.com/tmux/tmux/blob/3.7c/cmd-send-keys.c#L159).
Essa recusa não significa que o texto foi digitado pela metade.

A recuperação em `tmux._run` se limita ao código 1 e à mensagem exata dessa recusa. Repete o
comando uma vez com `-c ""`, conservando alvo e teclas. O cliente vazio não resolve para um
cliente anexado, conforme a [resolução de clientes do tmux](https://github.com/tmux/tmux/blob/3.7c/cmd-find.c),
e a proteção do observador permanece. A recusa fica registrada como `mux.readonly_client` no
diário, sem texto enviado. Não há repetição para outras falhas, cliente explícito ou Windows.
O caminho de sucesso continua com uma chamada e não exige uma sondagem de versão.

Reprodução em servidor tmux isolado: com apenas o observador somente de leitura anexado, o
comando original voltou com a mesma recusa. Após a correção, texto e Enter chegaram a um
processo `cat`, que devolveu a linha submetida. O observador continuou somente de leitura,
e o servidor de teste foi encerrado. Os testes também cobrem retorno de erro após a única
tentativa de recuperação, envio literal de `-c`, cliente explícito e isolamento do psmux.

## Seleção do histórico entre agentes (12/12/2026)

A adaptação inicial do [T3 Code](https://github.com/pingdotgg/t3code/blob/2933415fd/packages/provider-core/src/server/handoffBudget.ts)
usou o número de tokens diretamente como bytes. A seleção compartilhada agora faz a mesma conversão
de `handoffByteCap` do T3. O orçamento de 16.000 tokens é aproximado. A verificação da capacidade
do Codex continua separada e usa o texto escolhido. A mesma seleção também serve ao resumo na
mudança de máquina.

Com a mesma fonte de 6.792.016 bytes da prova abaixo, o limite anterior levou 20 de 23 mensagens
e o novo levou todas as 23. O dossiê com cabeçalho passou de 13.591 para 60.860 bytes, cerca de
17.138 tokens com `o200k_base`. Após reiniciar o app-server do Codex, o pedido ao provedor simulado
preservou os 24 itens, incluindo o cabeçalho. Na normalização e serialização dos 12 pares entre
Claude, Codex, Antigravity e Kimi, um pedido de 32.999 bytes chegou inteiro ao formato de destino.
Esta última prova não abriu sessões nos agentes.

## Orçamento da transferência para o Codex (12/12/2026)

A importação somava os bytes dos catálogos locais como se fossem tokens da conversa. Com o
Codex 0.177.3, 435 ferramentas ocuparam 1.405.851 bytes e 351 skills mais 263.670 bytes no
protocolo de consulta. Só as ferramentas já ultrapassavam o limite de compactação de 784.800
tokens calculado para uma janela de 872.000. O agente monta o próprio conjunto de ferramentas.
A transferência não precisa de `skills/list` nem de `mcpServerStatus/list`.

O Hangar estima o texto localmente com `o200k_base`. A estimativa considera os itens selecionados,
o modelo de instruções ativo, os arquivos de instruções e o aviso da troca. Preserva a reserva
para continuar, as modalidades e o limite de compactação. O transporte continua limitado em bytes.
A contagem pode diferir da que o provedor informa após o primeiro turno.

Na prova isolada antes de ampliar a seleção, com um histórico Claude de 6.792.016 bytes, o dossiê
ocupou 13.591 bytes (4.251 tokens estimados). Após reiniciar o app-server e retomar a conversa,
o pedido capturado em um destino local simulado continha os 21 itens na ordem, com os mesmos
textos e papéis. A prova não usou inferência externa.

## Transferência sem versão fixa do Codex (19/11/2026)

A transferência recusava todo Codex diferente de 0.159.3 (`session_transfer_codex_version_unsupported`)
e, com a 0.170.0 instalada, não abria mais. Comparado com os binários 0.159.3 e 0.170.0:

- `generate-json-schema --experimental` das duas: nos oito métodos que a importação chama, só
  houve campo acrescentado (`attachedToThreadId`, `environments`, `client_search_provider`,
  `toolListMeta`); nenhum campo lido sumiu ou mudou de tipo.
- A sequência da importação, em `CODEX_HOME` descartável, sem conta nem inferência, deu o mesmo
  resultado nas duas: thread criada com `path` e `cwd`, esforço e modo Plano aplicados, quatro
  itens injetados e um resultado de 144.000 caracteres inteiro no rollout (2,15 s e 2,01 s).
- `model/list` sem conta: a 0.159.3 não tem `gpt-6.2-sol` (padrão da 0.170.0), `gpt-6.2-astra`
  nem `gpt-6.1-terra`. Como o catálogo HTTP também muda com `client_version`, a versão fixa
  enviada pela transferência faria esses modelos caírem em `session_transfer_model_capacity_unknown`,
  e o cache do catálogo (guardado com a versão instalada) nunca servia: uma chamada HTTP a mais
  por transferência.

Segue o caminho do aviso de versão retirado em 24/10: nada compara versão em tempo de execução, e
o workflow semanal confere os campos no Codex mais novo. Codex antigo sem `thread/inject_items`
falha na importação e a origem é restaurada, como em qualquer falha dela. Não comprovado: troca
real com conta e modelo reais na 0.170.0.

## Transferência Claude → Codex: captura nativa em validação

(A conversão completa daqui, `convert_snapshot`, saiu em 26/12/2026 → [superado](superado.md#conversão-completa-do-histórico-claude-para-o-codex-até-26122026).)
Medido em 03/10/2026 com o binário ELF bruto `codex-cli 0.159.3` no Linux, pelo roteiro
`scripts/probe-claude-to-codex.py`. O código está integrado na árvore isolada de implementação;
não foi ativado no serviço nem recebeu aceitação completa. Esta é a única versão conferida
para esta captura.

Método: fonte Claude artificial → `convert_snapshot` → `prepare_import` → app-server stdio
nativo → pedido Responses HTTP com resposta SSE simulada em `127.0.0.1`. `HOME`, `CODEX_HOME`,
workspace, fontes e captura ficam em diretórios privados descartáveis. Não há autenticação,
inferência real ou desvio de sessões existentes para o simulador. `gpt-5.6-luna` identifica o
modelo do catálogo usado na captura, não um padrão fixado pelo recurso.

| Conferência | Resultado da segunda execução |
| --- | --- |
| Fonte artificial | 159.496 bytes; ramo selecionado sem o fork rejeitado nem resumo substituto. |
| Itens importados nas duas capturas | 11 itens na mesma ordem, projeção de 158.374 bytes e SHA-256 `82b21b55e1325dcf7e17842e326ac07e1020e0e5ed774baf1089b88ecc8a9120`. |
| Resultado longo / argumentos | 144.000 caracteres completos e mesmos hashes após importação e após reinício do app-server. |
| Conteúdo anterior à compactação, instruções, arquivo e chamada sem resultado | Comparados com originais independentes; zero diferença de bytes em ambas as capturas. |
| Imagem PNG artificial | 69 bytes e SHA-256 idêntico; confere transporte, não compreensão da imagem. |
| Ferramentas ativas | `exec`, `functions`, `request_user_input`, `wait`; `Read`, `Edit`, `Bash` ficam no histórico. |
| Pedidos ao simulador | Zero antes do turno; dois turnos simulados concluídos, um em cada captura; zero pedidos de compactação. |
| Fonte maior | 559.496 bytes recusados com `session_transfer_context_budget_exceeded`, sem pedido HTTP; não havia Claude físico a restaurar. |

A projeção compara os campos históricos originais, omitindo IDs gerados pelo Codex e campos
adicionais do protocolo. O pedido HTTP inteiro não tem hash igual entre capturas: inclui
conteúdo nativo além da projeção. A fonte é maior que a projeção porque contém envelopes e
registros operacionais que não são itens de contexto. Os hashes dos textos anteriores à
compactação, instruções, arquivo, chamada sem resultado, argumentos, resultado longo e imagem
são conferidos separadamente; a referência não vem apenas da saída do conversor.

A primeira execução falhou ao confirmar a saída dos filhos do processo de preparação: o
fechamento normal foi consultado cedo demais. A correção incorporada em `cb23906e` espera
até 5 s por `wait_import_exit`, conferindo o dono do processo e preservando a causa original
quando o fechamento também falha. A segunda execução passou a captura; isso não prova
restauração da origem, comportamento de queda dura ou ausência de filhos em toda plataforma.

Os limites desta prova vêm do [catálogo oficial na revisão fixa
`01fc69f4026735edfdf6789820549727a4867b11`](https://raw.githubusercontent.com/openai/codex/01fc69f4026735edfdf6789820549727a4867b11/codex-rs/models-manager/models.json)
e do [padrão do protocolo da mesma revisão](https://github.com/openai/codex/blob/01fc69f4026735edfdf6789820549727a4867b11/codex-rs/protocol/src/openai_models.rs#L389):
janela configurada de 272.000, parcela utilizável de 258.400 (95%) e limiar de compactação
de 244.800 (90%). Esses valores não comprovam acesso ou capacidade atual de um servidor real;
o máximo anunciado pelo catálogo não foi usado como janela desta captura.

O orçamento soma bytes UTF-8 dos itens serializados, 10.000 por imagem, instruções/ferramentas
conhecidas e reserva de continuação; compara o total com o menor limite utilizável/de
compactação. É uma estimativa conservadora, não uma contagem de tokens pelo tokenizer, e pode
recusar conteúdo que caberia. Capacidade desconhecida ou mídia não suportada têm erros
próprios; não levam a resumo, compactação ou descarte para fazer caber. O limite de resultado
é por sessão e acompanha a importação/retomada, sem alterar a configuração global da conta.
Os zeros de uso da resposta simulada não medem tokens ou custo do primeiro turno.

Para repetir a captura, com autorização de execução e o ambiente Python já instalado, a
partir da raiz do checkout que contém a implementação:

```bash
uv run --project backend --no-sync python scripts/probe-claude-to-codex.py \
  --binary "<caminho-absoluto-do-binário-ELF-bruto-Codex-0.159.3>" \
  --output-dir /tmp/claude-to-codex/native-proof-nova
```

O diretório de saída precisa ser novo, diretamente sob `/tmp/claude-to-codex`; o roteiro não
reutiliza nem apaga uma captura. `results.json`, fonte e pedidos brutos permanecem privados,
fora do versionamento. O comando não instala dependências nem substitui a aceitação do produto.

Permanecem pendentes: conversa real integral e inferência com modelo/conta reais; interface e
foco; guardas com origem/processos reais; modo Plano e permissões efetivas; WebSocket/TUI
desta implementação; história/citações/mídia, fila e Arquivo no fluxo completo; recarga e
falhas físicas; Windows e tokens/custo reais. Pesquisa anterior de TUI/WebSocket não aceita
esta implementação. Testes automatizados, lint e typecheck não foram executados nesta etapa.

Limite de recuperação: a trava do backend não controla digitação direta na TUI da origem;
o estado é revalidado logo antes de pará-la. Queda dura sem dono ou captura final da árvore
de processos mantém `restore_failed`: a ausência do processo raiz não prova que todos os
filhos saíram, e não se mata um processo por semelhança. O erro e o histórico da origem
continuam disponíveis; `POST /api/sessions/{name}/recarregar` tenta recuperar, sem promessa de
recuperação automática em toda falha. Texto disponível de pensamento é histórico identificado;
assinatura não vira raciocínio Codex, e conteúdo redigido/criptografado não é recuperável.

## Continuar a mesma conversa noutra conta

Medido em 02/10/2026 numa sessão descartável sem terminal: com `parar` sem esperar a saída, o
`claude` que estava morrendo gravou `last-prompt`, `atis-latch` e `cost-state` pelo CAMINHO antigo
depois do `rename`, e recriou na conta de origem um `.jsonl` de 3 linhas com o mesmo id. Esse
arquivo faz o `conta_de` achar a conversa em duas contas. Esperando os pids, a ida e a volta
entre contas não deixaram nada na origem, e a conversa lembrou a palavra-chave dos turnos
anteriores (sem terminal e com terminal).

Os limites de 95% e 99% foram escolha do usuário: continuar reenvia o contexto inteiro no primeiro
turno, então a 99% a conta acaba nele; entre 95% e 98% ela ainda serve, mas quem escolhe precisa
confirmar sabendo disso. Contar a janela mais cheia, como o `sugerir_claude`.

Medido em 04/10/2026 (commit `584e65c5`, servidor Rust na frente), em duas sessões descartáveis
com terminal: `POST /conta` respondia 500 com e sem mensagem na conversa, e a conta trocava mesmo
assim. A troca mata o pane e abre outro dentro de uma ação só do `coordinator.change`; o vínculo
resolvido depois tinha outra impressão digital, e o `change` recusava a chave nova (`mudança de
modo não pode trocar a chave durável`) ou, com o agente ainda fora de vista, a espera dos
escritores estourava `BindingChanged (sem vida atual)`. O slot ficava com o vínculo velho, e a
lista e o SSE da sessão passavam a estourar `BindingChanged`. Com tmux e `claude` reais e o
coordenador isolado do backend, a mesma sequência falhou sem o conserto e, com ele, manteve a
chave e validou o vínculo novo. O `clear` da fila comparava o caminho do transcript, que muda com
a conta; passou a comparar a conversa.

## Confirmação de entrega sem reler o transcript

Medido em 30/09/2026 pela sessão `Projetos`: backend a 100% de um núcleo. py-spy de 20 s deu
1046 de 1303 amostras em `_confirm_and_drain`, relendo `.jsonl` de 3 a 24 MB duas ou três vezes
por chamada. Havia 25 `threading.Timer` vivos para 3 sessões com entrega sem confirmação:

- Send, fim de turno e a própria checagem agendavam cada um o seu Timer, e as cadeias se somavam.
- No ramo `working`, a entrada nunca vira `desistiu` (`confirm_only`), então a checagem se
  reagendava a cada 8,5 s pelo turno inteiro.

Correção:

- `_agendar_confirmacao` mantém uma checagem pendente por sessão. A que roda antes vence, e a mais
  tardia é trocada.
- Com a sessão trabalhando, o intervalo dobra até `_CONFIRM_WORKING_MAX` (120 s).
- O índice `_CommittedIndex`, que já existia só para o Codex, passou a servir Claude, Pi, omp e
  Kimi. Ele guarda o offset, as linhas confirmadas e a fila interna (`queue-operation`), e relê do
  início quando o arquivo troca, encolhe ou a âncora dos 256 bytes antes do offset não bate.

Confirmar pelo hook `UserPromptSubmit` (texto do prompt no payload, sem ler o transcript) foi
considerado e descartado. Os hooks do evento rodam em paralelo, e o nosso não sabe se outro barrou
o prompt: confirmar ali escondia a bolha "não chegou" do prompt barrado (regra "Prompt barrado por
hook"). O hook também roda antes de a linha existir no `.jsonl`, e a bolha da fila sumiria antes da
real. A recheca periódica do turno longo continua espaçada, não removida: mensagem orientada no
meio do turno entra como `attachment/queued_command`, sem `UserPromptSubmit`, e sem a recheca
voltaria a bolha fantasma dos `test_turno_longo_*`.

## Cota e catálogo do Codex por HTTP

Em 29/09/2026 (codex-cli 0.159.0) o binário traz as rotas do `backend-client`: com base
`https://chatgpt.com/backend-api` ele usa o estilo `/wham/...` (`/wham/usage`,
`/wham/rate-limit-reset-credits`); o catálogo sai de `https://chatgpt.com/backend-api/codex` +
`/models?client_version=`. Cabeçalhos: `Authorization: Bearer <access_token>`,
`ChatGPT-Account-Id: <tokens.account_id>`, `User-Agent: codex-cli`. A leitura antiga dizia que
o endpoint "não é público"; ele é o mesmo que o CLI chama, com a mesma credencial.

- **Mapeamento da cota**: `rate_limit.primary_window`/`secondary_window` →
  `usedPercent = used_percent`, `windowDurationMins = limit_window_seconds / 60`,
  `resetsAt = reset_at`. A lista de redefinições (validade, estado, título) só vem na segunda
  rota, com `expires_at` em ISO (vira epoch truncado, igual ao app-server). As duas saem em
  paralelo; sem redefinição disponível, falha da segunda não conta.
- **Paridade medida** nas duas contas desta máquina: janelas, percentuais, resets e redefinições
  idênticos ao `account/rateLimits/read`; catálogo idêntico ao `model/list` depois do `parse`
  (id, nome, descrição, esforços por modelo, esforço padrão; `visibility != "list"` =
  `hidden`; ordem por `priority`). `client_version` muda a lista: `0.151.0` devolve 6 modelos,
  `0.159.0` devolve 10, sem ele é 400 — por isso a versão sai do `codex --version` do mesmo
  binário (~10 ms).
- **Tempo** (mediana de 5, por conta): cota por HTTP 0,56–0,62 s contra 0,83–0,91 s do
  app-server; em série as duas rotas davam 0,9–1,0 s, igual ao app-server. O ganho maior é de
  recurso: o app-server gasta ~0,41 s de CPU e ~200 MB de pico por leitura de cota; o HTTP,
  ~0,02 s de CPU dentro do backend. Catálogo: HTTP 0,45 s (picos de 1,5–2 s) contra 0,22 s do
  app-server, que responde do `models_cache.json` local — mais lento em tempo de parede, mas sem
  processo (0,26 s de CPU a menos por leitura), e a lista tem cache de 10 min.
- **O que NÃO se faz**: renovar o token. O refresh é do CLI, e girar o refresh token por fora
  deslogaria o CLI. Token a menos de 60 s de vencer já vai pro app-server, que usa a credencial pelo
  próprio CLI.

## Temporários `git-*` no `.tmp` do Codex

Em 29/09/2026 (codex-cli 0.159.0) `~/.codex/.tmp` tinha 7.245 pastas `git-XXXXXX` vazias
(`HEAD` + `objects/` + `refs/`) e `~/.codex-<conta>/.tmp` outras 3.434. Na largada, todo
`codex app-server` roda `git ls-remote` em cada marketplace `source_type = "git"` usando um
diretório temporário; se o processo sai antes de a conferência acabar, o temporário fica. Os
comandos `codex plugin ... --json` não fazem isso. `codex_appserver.perguntar` (cota a cada
poucos minutos por credencial e catálogo de modelos) mata o processo ~1 s depois de subir, então
cada leitura deixava uma pasta. Medido em `CODEX_HOME` descartável com 3 marketplaces git:
3 largadas mortas = 3 sobras; fechando o stdin também 3 (sair "limpo" não resolve); com
`-c features.plugins=false`, 0. `account/rateLimits/read` e `model/list` respondem igual sem
plugins. O `CodexNativo` do importador precisa de plugins e segue deixando uma sobra ocasional
por rodada.

## Primeira mensagem na TUI recém-aberta

Em 28/09/2026 a "Nova conversa" do app nativo (cria a sessão e manda o texto em seguida) dava
"envio incompleto: o composer foi limpo e a mensagem NÃO foi enviada" toda vez, com a mensagem
chegando e o Claude trabalhando nela. Log: `etapa=linha.submeter` — o texto seguia no composer
1,0 s depois do Enter. Medido em sessões `cx-*` (Claude Code 2.1.283), tempo depois do rodapé de
pronto aparecer: texto digitado leva 0,94 / 1,36 / 1,59 / 3,23 s para ser desenhado, e o composer
leva 0,35 / 0,45 / 0,74 / 1,34 s para limpar depois do Enter. Na mesma sessão já aquecida: 0,04 s
e 0,15–0,19 s. Com prazo de 1,0 s o envio virava `partial`; a limpeza (`_limpar_composer`) mandava
C-u e a leitura seguinte via o composer vazio porque o Enter atrasado tinha sido processado, então
`limpou=True` afirmava "NÃO enviada" (e o `drain` reenfileiraria, duplicando). Pela rota
`/input`, 1 de 3 sessões novas falhou já na prova antes do Enter. Com prazo de 6,0 s (≈2× o pico),
4 de 4 sessões novas voltaram `sent` com a mensagem entregue.

Em 25/12/2026 o omp 18.1.10 tinha o mesmo defeito: Pi, omp, Kimi e Antigravity passam pelo `drive.rs`, que ainda
esperava 2 s pelo texto na caixa. Em 23 aberturas com `initial_prompt`, as 18 em que o texto apareceu em 1,44 a
1,90 s enviaram, e as 5 em 2,16 a 3,76 s ficaram com o texto parado, sem Enter e com `input_unproved`. O prazo
passou a 8 s (≈2× o pico) no primeiro minuto de vida do agente; depois dele seguem os 2 s, porque o ator só atende
Parar e fechar quando o envio termina.

## /history de transcript grande: anexos sem bolha

Em 27/09/2026 a sessão `native-correcoes` tinha um jsonl de 223 MB: 193 MB eram 11 mil linhas
`attachment` (170 MB só de `async_hook_response`, ~22 KB cada) que o `parse_obj` descarta, e o
transcript inteiro rendia 981 eventos. Com `limit=400` a janela do tail-read crescia até o início
e parseava 312 MB (cada janela reparseia do zero). Medido pela rota real (TestClient, sem subir
backend), 3 rodadas, mediana, arquivo em cache: `limit=400` 0,71 s → 0,36 s; `limit=120`
0,19 → 0,11 s; `limit=60` 0,066 → 0,032 s; sem limite 0,50 → 0,26 s. Corpo e ETag idênticos; 251
transcripts reais × 3 limites comparados com o atalho desligado, zero diferenças. O relógio do
anexo pulado continua contando porque decide o `ts` herdado por linha sem timestamp e por entrada
de fila sem `ts`.

## Codex: /clear abre outra conversa

Em 16/10/2026, o `/input` do Codex só distinguia `/compact`: `/clear` passava pela preparação
de skills e seguia como texto de `turn/start`. O teste do terminal verificava somente que o
pedido não chegava ao Python, sem conferir conversa nova.

O comando agora entra pelo mesmo tratamento no HTTP e nas entregas internas. No sem terminal,
`thread/start` conserva pasta, modelo, sandbox, aprovação e Fast; `thread/settings/update`
restaura esforço e colaboração. Alterações de configuração durante essa sequência são recusadas.
Resposta tardia ainda termina a sequência. Falha ao abrir conserva a conversa anterior;
falha ao restaurar impede o envio, registra o modo padrão da thread nova e pede recarregar e
conferir as escolhas. A fila pendente nunca é descartada para limpar.

No terminal, a sequência compartilha a trava do pane, recusa menu, modo de cópia e rascunho,
confere o `/clear` digitado e só repete Enter se o comando exato ainda estiver no composer.
Aceitação exige outra thread publicada pelo ator. A TUI conserva a decisão sobre a conversa nova.

Prova no Linux com codex-cli 0.162.1, conta e configuração temporárias, app-server e TUI reais,
usando um provedor HTTP local sem credenciais: uma mensagem antes, `/clear` e outra depois.
Nos dois modos o UUID mudou, a segunda chamada ao provedor não continha o marcador anterior e
o comando não virou pedido ao modelo. No sem terminal, o esforço `high` continuou aplicado.
A captura da TUI depois da limpeza mostrou o composer vazio e nenhum texto da conversa anterior.
O `thread/start` devolveu `path` antes de existir o rollout: a descoberta conserva esse caminho,
e o hub pode trocar o histórico antes da primeira mensagem, sem exigir `is_file`.

Regressões cobrem abertura, recusa, respostas tardias, configuração concorrente, falha de
restauração de Plan, envio seguinte à thread nova, persistência do sidecar e proteção do composer.

## Codex: compactação e ida ao terminal

Na interrupção de 22/09/2026, o rollout registrou `turn_aborted`, mas o hook ficou em `working`:
o chat mostrou pronto e o card continuou em execução. A lista passou a consultar o mesmo retrato
do adapter usado pelo chat. Na prova com uma sessão descartável com terminal, `/interrupt`
encerrou o turno e `/api/sessions` retornou `idle` mesmo com o marcador ainda em `working`.

Em 22/09/2026, com codex-cli 0.155.1 no Linux, `/compact` enviado pelo composer produziu um
registro `compacted` no rollout e exibiu “Compactando…” até concluir. Na troca pelo botão,
a TUI retomou o mesmo UUID; `thread/resume` confirmou `on-request` e sandbox `readOnly`, e o
Codex lembrou o marcador enviado antes da troca. A tela passou a mostrar “Terminal” sem recarga.

Em 28/11/2026, três tentativas de `/compact` numa sessão Codex com terminal foram registradas
sem tentativa de escrita no app-server. A reaprovação antecipada dos hooks tinha RPCs vencidas
que permaneciam no mapa aguardando resposta tardia. A guarda exigia o mapa vazio para considerar
a sessão ociosa. Os testes reproduzem a expiração de `hooks/list` e `config/batchWrite` e conferem
o envio de `thread/compact/start`, além da recusa de outra compactação enquanto a primeira segue
sem confirmação.

Em 12/12/2026, o servidor recusou duas compactações de uma sessão sem terminal que recebeu e
concluiu um turno entre elas. Após o reinício, a fila tinha 14 pares de `hooks/list` e
`config/batchWrite` com escrita aceita e operação lógica incerta. O motor restaurava essas
chamadas sem a continuação `hook_trust`, e elas bloqueavam a ociosidade indefinidamente.
O descarte na restauração exige o prefixo interno `hook_trust:` e um desses dois métodos.

A assinatura de eventos não pode impor Full Access: isso desfazia a permissão preservada pelo
lançador. Monitor de estado e prévia também precisam sobreviver à troca do cliente. Falha ao
abrir o pane restaura o sidecar e o processo sem terminal; thread sem rollout é recusada antes
de encerrar o processo original. A volta para sem terminal lê a política vigente na thread, cancela
o observador do pane antes de fechá-lo e confirma a saída dos processos antes de iniciar o cano.
Se o cano falhar, o terminal é restaurado; processo que não encerra impede a abertura de outro.

## Erro de leitura tratado como erro de linha trava o backend inteiro

Fechar uma sessão Codex sem terminal derrubava o backend, e "derrubava" é literal: processo vivo,
porta 8765 aceitando conexão, nenhuma resposta saindo. Aconteceu 7 vezes entre 14 e 21/09/2026
(`hangar-vigia.log`).

No Windows o cano fechado não chega como EOF — chega como `ConnectionResetError` (WinError 64).
O `_read_loop` do `adapters/codex/appserver.py` tratava qualquer `Exception` como erro daquela
linha: logava e `continue`. Mas `readline()` não lê a próxima linha — o `StreamReader` guardou a
exceção (`streams.py`: `raise self._exception`) e relevanta a MESMA, sem passar por ponto de
suspensão. Três consequências, todas medidas:

1. O loop nunca cede o event loop → o backend inteiro para de responder.
2. `task.cancel()` do `close()` nunca chega a agir — não há ponto de suspensão onde o cancel pegue.
3. `raise` do mesmo objeto APENSA frames ao traceback dele. Medido: +3 frames por volta. Aos
   ~12.500 frames, cada `logger.exception` reformatava tudo, com `ast.parse` por frame
   (`_should_show_carets`) — custo quadrático, 1,6 MB/s de log, 230 MB em minutos, e as 4
   rotações de `backend.log` consumidas no mesmo segundo levaram junto o histórico útil.

O "não sobe de novo" é consequência: uvicorn atende sinal pelo event loop, que está travado, então
o processo não morre e segura a porta — e `Restart-HangarTask` recusa subir instância nova com a
porta ocupada (`scripts/windows-tasks.ps1`), enquanto a vigia só age com o processo há mais de
10 minutos no ar.

Antes e depois no mesmo `backend.log`, mesmo WinError 64: 11:53 (antigo) 3 entradas de ~12.500
linhas cada; 11:54 (novo) uma linha INFO e o loop encerrado, backend respondendo em 8 ms.

Regressão coberta por `test_transport_error_on_read_ends_loop_instead_of_spinning`, que conta
registros de log e aborta no teto — sem isso a volta do bug travaria a suíte em vez de falhar,
já que nenhum timeout async chega a rodar num loop que não suspende.

## Troca de provider durante o SSE

Registro de 21/08/2026, movido do `CLAUDE.md` em 11/09/2026. Uma sessão Pi/Kimi recém-criada
levava cerca de 15s para publicar o bilhete do pane. Nesse intervalo o registry a classificava
como `claude`, com um caminho de transcript que nunca existiria. Na captura, o SSE abriu como
Claude às 16:01:14 e o JSONL do Pi nasceu às 16:01:31 em `~/.pi/agent/sessions/`.

Trocar só o arquivo deixava parser, monitor de estado e prévia no adapter escolhido na abertura:
o tailer lia o arquivo certo com o parser errado e o chat ficava mudo até sair e voltar.
O `jsonl_watcher` passou a observar `provider` junto de `jsonl`; `__reprovider__` refaz as quatro
tarefas dependentes do adapter. Troca de provider não espera os dois polls de confirmação
exigidos para troca de arquivo: é a identificação inicial da sessão, não uma oscilação.
O drain resolve o adapter na hora para não enviar teclas à TUI errada.

## Ponte de skills (`harness_setup/skills.rs`, antes `app/skill_bridge.py`): o omp descobre sozinho as skills dos outros CLIs (providers `claude`/`claude-plugins`/`agents`); Pi e Kimi leem as pastas da própria config.

Sem a ponte, cada um mantinha uma fazenda de symlinks à mão apontando pro
  cache VERSIONADO dos plugins (`plugins/cache/ecc/ecc/2.2.0/skills/...`): bump de versão =
  dezenas de links pendurados, calados (03/09/2026: 3 fazendas manuais, 99/119/157 links, todas
  com podres). A ponte varre as fontes (`~/.claude/skills`, `skills/` do repo, os `installPath`
  de `~/.claude/plugins/installed_plugins.json`, marketplaces, `~/.agents/skills`), dedup por nome na ordem
  de precedência, e materializa symlinks nas pontes: pi → `~/.pi/agent/skills-bridge`, kimi →
  `~/.kimi-code/skills-bridge`. Harness novo = uma linha em `TARGETS`;
  o omp fica fora de propósito (descobre nativo), e o Codex tem reconciliador próprio desde
  06/09/2026 (abaixo). Regras duras: stdlib-only (o installer chama
  com o python3 do sistema, regra do `engines.py`); **só mexe em symlink cujo alvo está numa
  fonte conhecida** — arquivo real do usuário ou link à mão pra fora das fontes
  nunca é tocado; config alheia (settings.json do pi, config.toml do kimi) é só CONFERIDA, com
  aviso quando a ponte não está na lista — nunca editada. Roda na subida do `hangar-server`, na
  largada de Pi/omp/Kimi (`hangar-skills-sync`) e no `install-claude-wrapper.sh`. Standalone:
  `scripts/hangar-harness-setup skills`.
  **Ela é a ÚNICA dona das pastas de ponte** (04/09/2026): o `scripts/install-skills-bridge.sh`
  — que o hook `SessionStart` do Claude chama, e que o `claude-hooks-adapter` roda também dentro
  do Pi — tinha uma poda própria, só de plugins, e apagava a cada largada do Pi os 67 links de
  skills pessoais/marketplace que a ponte criava (o Pi abria listando cada uma como "skill path
  does not exist", e o backend as recriava no restart seguinte: 67 criados, todo dia). Hoje esse
  script cuida da persona do Pi/Kimi e dos pacotes do Pi, e chama a ponte no fim. Ele não escreve
  mais no Codex: nem hooks, nem persona, nem symlinks de skills.

## Skills seguem a versão instalada (28/11/2026)

A descoberta escolhia o maior nome de pasta do cache por marketplace. Revisões com hash não
codificam ordem temporal; além disso, a escolha única juntava plugins diferentes da mesma origem.
A seleção agora usa cada `installPath` do registro de instalação, conservando a precedência das
skills pessoais. Cache sem registro não é fonte de plugins. Erro de leitura ou de formato interrompe
a descoberta antes de alterar os espelhos; pasta instalada ausente não autoriza escolher outra versão.
O `installPath` gravado por uma conta passa pela pasta dela (`~/.claude-<nome>/plugins/cache/…`, link
para a principal); a descoberta o resolve e o reescreve sob `~/.claude/plugins/cache`, senão a ponte
toma o link por pessoal e nunca mais o troca. Caminho que não cai no cache fica de fora. Entre
entradas do mesmo plugin, a de escopo de usuário vence a de projeto.
O reconciliador de skills e o fingerprint do Codex consomem essa mesma descoberta. A instalação de
plugins nativos do Codex continua usando o catálogo e os comandos do próprio CLI.

A regressão verifica uma versão instalada menor que a do cache, dois plugins do mesmo marketplace
(incluindo revisão com hash), a troca de links antigos e a remoção de skills obsoletas nas pontes
Kimi/Antigravity e no Codex. A CLI de sincronização é conferida com diretórios isolados.

## Plugin desligado sai das pontes (27/12/2026)

Depois de desligar 21 plugins pela tela da máquina principal, uma máquina ainda tinha 158 skills deles em `~/.codex/skills`, e outra
513 no total, contra 40 na principal. Desligar um plugin no Claude não o desinstala: o `installed_plugins.json` e a pasta da loja
continuam lá, e eram as duas fontes da ponte, que não olhava o `enabledPlugins`.

- **O que só um projeto instalou continua**, salvo desligado no principal: quem o liga é a configuração do projeto.
- **A pasta da loja entra se algum plugin dela está ligado.** As skills ficam na raiz dela, sem dizer de qual plugin são.
- **Quem só cadastrou a loja, sem ligar plugin nenhum, deixa de ter as skills dela** no Pi, no Kimi, no Antigravity e no Codex. O
  Claude também não as carrega.

## Pontes sem as skills que a cópia do PPC já traz (06/12/2026)

O PPC (programa do plugin pmedico) instala no Antigravity e no Kimi uma cópia adaptada do plugin
(caminhos de skill e de plugin resolvidos, prefixo `pmedico:` retirado, hooks próprios) e a marca
com `.pmedico-copia.json`. A ponte também ligava as skills cruas do plugin: cada uma aparecia duas
vezes, e o modelo abria a do atalho, sem as adaptações. Numa máquina, os atalhos ainda apontavam para
a versão anterior do plugin depois da atualização, e uma sessão do Antigravity usou a skill antiga.
Com a marca presente, a ponte daquele cliente deixa de ligar as skills cujo nome existe em
`skills/<nome>/SKILL.md` da cópia, qualquer que seja a fonte que ganhou o nome; os atalhos gerenciados
que já existiam saem na mesma passada. O filtro é pelo conteúdo da cópia, não pelo plugin de origem:
skill nova do plugin que a cópia ainda não recebeu continua pela ponte até o PPC atualizá-la.
Na reconstrução medida, cada ponte passou de 167 para 99 atalhos (68 removidos), sem perder nenhum
atalho de outra fonte.

## Preparo parcial abre a sessão (31/10/2026)

Motivo: um único plugin cujo marketplace sumiu da configuração do Codex deixava o preparo
`partial` e recusava qualquer sessão Codex. O parcial passou a abrir, com as pendências no aviso.
Refazer o preparo a cada abertura custava o preparo inteiro (só os plugins, minutos medidos, contra
um prazo de 60 s), duas vezes na sessão sem terminal (`server.rs` e o `prepare_codex` da subida do
motor). Registrar o parcial para sempre impedia a cura: o preparo começa pela integração Claude →
Codex padrão, que pode recolocar o marketplace, e o `reparar_conta` só roda com a conta pronta. O
meio-termo é o mesmo intervalo de 300 s da integração nativa (`_RETENTATIVA`): a marca
`.hangar-prepared-v1` guarda `status: partial`, aberturas dentro do intervalo a reaproveitam, e o
lançador sem servidor abre a conta parcial com o aviso. O lançador sempre pede o preparo (`POST`)
quando o GET diz `partial`, e quem decide entre reaproveitar e tentar de novo é o servidor.

## Integração nativa do Codex

(`app/codex_integracao.py`, `codex_importador.py`,
  `codex_compat.py`, `codex_arquivos.py`, 06/09/2026): o Hangar usa o importador oficial
  `externalAgentConfig/detect` + `import` e espera a notificação `import/completed` com o mesmo
  `importId`. Plugins e marketplaces usam os comandos nativos do CLI; nenhum turno de agente é
  aberto para sincronizar. Dois gatilhos, e só: a abertura de uma sessão Codex (o lançador chama
  `POST /api/harness/codex/integracao/sessao` e espera até 20s) e o botão **Reconciliar agora**.
  Sem laço e sem rodada na subida — decisão do usuário em 06/09/2026, no lugar da varredura das
  pastas do Claude a cada 30s que veio no PR: **Codex converte, backend decide quando, lançador só
  avisa.** A abertura é um cache por conteúdo (`precisa_reconciliar`): a assinatura das pastas do
  Claude fica no `estado.json`; igual à última, marketplace dentro das 6h e última rodada sem
  falha = o Codex nem é chamado (medido: 0,08s contra 1,0–1,3s da rodada vazia do PR). Falha só é
  refeita 5 min depois, na abertura seguinte. A sincronização opcional do Codex Desktop é
  independente e não é necessária. A documentação de arquitetura, migração e limites está em
  [`docs/codex-integration.md`](docs/codex-integration.md).
  O registro e os backups ficam em `~/.hangar/codex-integracao/<identidade>/`, separados por
  `CODEX_HOME`; o lock em `CODEX_HOME/.hangar-integracao.lock` serializa os escritores do Hangar
  mesmo quando seus valores de `HOME` diferem. `GET` do painel é só
  leitura, `POST` inicia ou acompanha a operação existente (202). O painel consulta enquanto a
  operação executa e descarta respostas ao trocar servidor/desmontar. A integração não grava
  confiança de hooks: normalizar RTK/`SessionEnd` pode invalidar aprovação, e quem confia de novo
  é o lançador, na abertura da sessão (decisão do dono, 07/10/2026: os hooks vêm da sincronização
  do próprio Hangar e a pergunta da TUI travava a abertura pelo app). Instruções globais usam bloco gerenciado no `AGENTS.md`; fallbacks `CLAUDE.md`
  e `CLAUDE.MD` são acrescentados à config sem substituir os já existentes.
  `settings.env` entra pelo item nativo `CONFIG` em HOME temporário; somente
  `shell_environment_policy.set` é mesclado por variável e registrado no manifesto. As políticas
  de herança/filtros e as demais preferências do Codex permanecem intactas. Fonte inválida ou
  conversão incompleta nunca significa remoção. Valores de tokens de ferramentas são locais e
  não devem aparecer no painel, nos logs públicos ou no Git.
  A suíte desliga apenas os gatilhos automáticos com `CP_CODEX_SYNC_ENABLED=0`; testes do serviço
  usam diretórios temporários. Turnos reais do CLI 0.153.4 responderam exatamente `OK`, rc=0,
  zero eventos de ferramentas, em Linux (6,08s) e Windows (6,82s), em 06/09/2026. Usaram
  `HOME`/`CODEX_HOME` temporários com apenas `auth.json` copiado com autorização; cópias e
  diretórios foram removidos e a limpeza confirmada. Windows usou CLI puro, e o Desktop do
  usuário não foi alterado nem exercitado. Essa prova de resposta não valida execução dos
  plugins/hooks importados: os turnos não usaram ferramentas.
  **O que a revisão do PR #2 mudou, medido em 06/09/2026 com a importação real (CLI 0.153.4) sobre
  uma cópia do layout desta máquina** — 9 plugins habilitados, 18 entradas no `hooks.json`,
  `AGENTS.md` como link pro `CLAUDE.md`, 379 links de skills:
  - **A conversão dos hooks do usuário é do Codex, não do Hangar.** O importador descarta o que
    não conhece (`MessageDisplay` e `Notification` sumiram sozinhos) e copia cada script pra
    `~/.codex/hooks/`. O Hangar só faz o que ele não faz: `codex_compat` (rtk, `SessionEnd` ≤ 3s,
    bloco do `AGENTS.md`), a ponte de skills pessoais e os plugins.
  - **Os hooks do PRÓPRIO app não atravessam pelo importador** (`sem_hooks_do_app`): cada harness
    recebe o `state_hook` pelo instalador dele — `harness_setup/codex_hooks.rs` no Codex, irmão do do
    Kimi —, e `adapters/codex/adapter.py` lê esse marcador como segunda fonte de "turno fechou",
    então ele precisa existir mesmo com a integração desligada. Sem o filtro, `askq_capture`,
    `preview_hook`, `pair_hook`, `nav_hook` e `subagent_hook` (que só entendem o stdin do Claude)
    iam junto. O instalador preserva entradas funcionais: reescrever o comando muda o hook, e hook
    alterado é hook não aprovado no Codex.
    O `guard_tmux.py` também é do app, embora no Claude seu caminho fique sob `~/.claude/hooks`
    para atender à allowlist do Pi. Em 13/09/2026 ele atravessou o importador com a forma
    `"python" "guard_tmux.py"`: no PowerShell usado pelos hooks do Codex 0.154.0, o comando saiu
    com código 1 em cada `PreToolUse`. O instalador do Codex agora fornece a entrada própria em
    forma PowerShell e preserva `$LASTEXITCODE`, pois o código 2 é o contrato que bloqueia uma
    derrubada do servidor. A migração troca somente o `guard_tmux.py` antigo; hooks pessoais
    continuam intocados e nenhuma confiança é gravada automaticamente.
  - **A primeira rodada adota o que o instalador antigo escreveu** (`_migrar_ponte_antiga`): o
    espelho `~/.codex/.hangar-hooks.json` é o registro exato do que `install-skills-bridge.sh`
    gravava, então ele diz o que sai, sem chute. Sem isso a máquina ficava com cada hook em
    dobro — 18 entradas viraram 37 na primeira rodada (a antiga em `~/.claude/hooks/` e a cópia
    nova em `~/.codex/hooks/`), `sync-skills.sh &` e `state_hook` 2× por evento. Depois: 17 (11
    do usuário + 5 de estado + rtk), segunda rodada em 1,0s sem reescrever nada. O instalador da
    subida já rodou quando a migração tira a entrada antiga, por isso ela reinstala na hora.
  - **O rtk embrulhado reusa o interpretador e o wrapper já gravados** (`wrapper_instalado`):
    `sys.executable` + o checkout de quem reconciliou reescreviam o comando a cada backend
    subindo de outra árvore (medido: worktree `.worktrees/pr2` no `hooks.json`), e cada
    reescrita invalida a aprovação.
  - **`AGENTS.md` como link pro `CLAUDE.md` vira arquivo com o bloco** — decisão do usuário: o
    Codex lê o `CLAUDE.md` pela instrução, e o `CLAUDE.md` nunca fica cristalizado numa cópia.
    Custo: as instruções globais deixam de estar no contexto desde o primeiro token.
    **Superada em 07/09/2026** pelo `AGENTS.override.md` (ver "Instruções nativas" neste arquivo):
    o bloco sai e o `CLAUDE.md` entra inteiro, por link, no primeiro request.
  - **O gatilho de sessão nasce ligado, com interruptor na tela e sob o kill-switch**
    (`sincronizacao_ligada`): `codex_sync` no `runtime-config` (card do Codex em Harnesses) +
    `automations_enabled()` + `CP_CODEX_SYNC_ENABLED` (desligamento duro, o da suíte). O botão
    "Reconciliar agora" não passa por nenhum dos três.
  - **Quem reconcilia é o backend; o lançador da TUI pede, espera até 20s e abre** (o PR fazia o
    lançador reconciliar sozinho, esperando o lock sem prazo — com uma instalação de plugins de
    65–103s o pane ficava minutos parado, e um teto que cancelasse a rodada nunca a deixaria
    terminar). Um executor só, e a instalação longa termina no backend.
  - **`~/.agents/skills` não é do Codex** (`codex_skills._duplicata_nativa`): é fonte do Pi, do
    Kimi e do omp, e o Codex a lê sozinho. A dedupe do PR apagava dali qualquer cópia idêntica à
    fonte do Claude, com ou sem plugin nativo envolvido — nesta máquina são 11 skills pessoais que
    existem nos dois lugares, e sumiriam dos outros três harnesses, caladas. Regra: skill que já
    está em `~/.agents/skills` não ganha link na ponte (o Codex já a vê); a dedupe só roda com
    plugin nativo confirmado e só retira o que o manifesto diz que o Hangar mesmo pôs lá; cópia
    pessoal fica, com aviso. Medido na cópia fiel desta máquina: a ponte vai de 375 links pra
    42 (só o que não vem de plugin nem de `~/.agents/skills`), 333 nativas, os 11 de
    `~/.agents/skills` intactos e sem link, zero avisos.
  - **Erro fora dos três tipos esperados deixava o estado preso em "executando"**: `hooks/list`
    num formato inesperado dava `AttributeError`, escapava do `except`, e o botão ficava cinza e o
    lançador esperava 20s a cada sessão até reiniciar o backend. Hoje qualquer exceção vira
    "erro" (detalhe só no log) e o formato do `hooks/list` é conferido antes de percorrer.
  - **Um `.md` que o Codex não reconhece não derruba a etapa** (medido no CLI 0.153.4: o
    detector aceita qualquer `.md` em `commands/`, inclusive sem frontmatter e em subpasta, mas um
    `README.md` em `agents/` fica de fora). O PR abortava hooks, env, MCPs e agentes inteiros quando
    a contagem não batia, toda rodada. Hoje o arquivo não reconhecido entra num aviso, é ignorado,
    e o artefato que já existia com aquele nome não é podado.
  - **Mensagem pra tela é código + parâmetros** (`app/codex_msgs.py`, `CATALOGO`; o front traduz
    por `harness_codex_m_<codigo>`). Uma `Mensagem` É uma `str` — log, lançador e testes seguem
    lendo o texto —, e `status()` a serializa em `{codigo, params, texto}`; código que o app não
    conhece cai no `texto`. Armadilha medida: `copy.deepcopy` numa `str` com `__new__` próprio
    reconstrói pelo VALOR (`KeyError: 'Concluído'`), daí o `__reduce__`/`__deepcopy__`.
  - `AbortSignal.any` só existe do Safari 17.4 em diante (`credenciais.ts:comTeto`); sem o
    fallback, um iPhone mais velho derrubava toda chamada de credenciais/harness.
  - O card mostra `skills: N na ponte, M nativas` do manifesto, no lugar do item "ponte de skills"
    que o PR tirou — sem isso, com a sincronização desligada ninguém via as skills paradas.
  - `settings.env` vai inteiro pro `shell_environment_policy.set` — as 16 variáveis desta
    máquina, 6 delas tokens (Grafana, Jira, Jenkins, Outline, ElevenLabs), também no
    `estado.json` do manifesto (0600). É o comportamento do importador nativo; o que o Hangar
    acrescenta é fazê-lo sozinho, daí o interruptor.

## Loop runner

(`app/loop.py` + `components/LoopSheet.svelte`): loop autônomo por sessão —
  goal → sessão trabalha → idle dispara tick (`_on_hook_transition`, dentro do `_work`, só com
  `sent == 0`) → roda `check_cmd` (exit 0 = `done`) ou procura `LOOP_DONE` (→ `done_claimed`,
  que SÓ fecha com confirmação humana via `/loop/resolve`) → senão re-prompta com a cauda do erro.
  Sidecar em `.hangar-loop/<nome>.json` (sobrevive `/clear`); guardrails: max_iters,
  branch≠main, kill-switch `automations_enabled`, anti-estagnação (mesma cauda 2×). Loop ativo
  **suprime o chain** da sessão. Campos `loop_status/loop_iter/loop_max` fluem no `/api/sessions`
  e no `sig` do SSE (badge 🔁 nas 2 views). Spec/decisões: docs/superpowers/specs/2026-07-22-*.md.

## Model engines

(`app/engines.py` + `app/engine_probe.py` + `components/settings/MotorForm.svelte`,
  aberto de dentro do card da chave em `ContasSettings.svelte`, tela "Contas e modelos" — a tela
  Motores foi fundida nela em 05/09/2026, pela spec de config por assunto):
  a session can run on a non-Anthropic provider — only env vars change inside that session's process,
  `~/.claude` (skills, hooks, transcript) stays the SAME. Single source of truth at
  `~/.claude/engines.json` (0600). Four invariants: (1) `engines.py` is **stdlib-only** — an
  `app.config` import there would pull in pydantic and break `scripts/hangar-engine`, which the shell
  calls with the system `python3`; (2) it's `ANTHROPIC_AUTH_TOKEN`, **never** `ANTHROPIC_API_KEY`
  (that one writes `customApiKeyResponses` into the global `~/.claude.json`); (3) the env is applied
  by `hangar-engine --exec <engine> -- claude …` (`os.execvpe` inside the pane) and **never** via
  `tmux -e`, because the key would land in `/proc/<pid>/cmdline`, world-readable — tmux doesn't
  inherit the caller's env, so there's no "just export it" path; (4) the context-window var is
  `CLAUDE_CODE_MAX_CONTEXT_TOKENS` — `CLAUDE_CODE_AUTO_COMPACT_WINDOW` measured inert on both
  providers tested, and without the right var Claude Code still compacts at ~167k on a 500k model.
  A live session's engine is read back from `/proc/<pid>/environ` (`CP_ENGINE`), same trick as
  `CLAUDE_CONFIG_DIR` — it's what keeps both resumes (`registry.resume` and the Archive one in
  `api.py`) from silently switching engines mid-conversation; Archive resume, unlike a live resume,
  has no process left to read, so it always re-asks. Models and context window come from
  `GET {base_url}/v1/models` — no static catalog, because the value varies by the user's
  subscription tier. The statusline only hides `💵`/cost-sidecar writes on an engine session — the
  effort chip (`(high✦)`) is untouched, it's not faked.

## `hangar-preview open` com a sessão FORA da tela

(`sse.nav_*`, `sessionsStore` →
  `lib/navPelaLista.ts`, `hangar:nav-open` com `oculto`, 05/09/2026). O pedido do agente era um
  `pop` em memória entregue ao PRIMEIRO stream da sessão que passasse: o celular lendo a mesma
  sessão comia o evento (medido: 7 conexões da VPS contra 2 locais) e o desktop nunca via; e
  reiniciar o backend perdia o pedido. Hoje é um marcador `{url, ts}` por sessão em
  `~/.hangar/nav/_pendentes.json` (do Rust, `nav_requests/store.rs`, desde 23/10/2026; o Python só o
  relê para a 8768 e o modo `python`), entregue **uma vez por conexão** nos dois streams — o da sessão
  e o da **lista**, que é o único que o desktop mantém aberto o tempo todo — e apagado quando o
  shell confirma que criou o view (`DELETE /nav`) ou em 10 min. Do lado do shell, o view nasce
  **escondido** (`setVisible(false)`) e já carrega: o agente dirige por CDP na hora, e o
  `NavegadorPane` só reexibe quando o usuário abrir a sessão. View já visível não é tocado pelo
  pedido oculto — ali quem manda é o painel montado. Trocar `main.cjs`/`preload.cjs` exige
  reabrir o app desktop; o front e o backend não. Três limites medidos no teste de ponta a ponta:
  (1) **um view escondido é uma página de 0×0, e isso era pior do que "não dá pra tirar print"**
  (medido 05/09/2026, Electron 43.3.0): `setVisible(false)` zera a viewport da página —
  independente dos bounds, que não a movem —, então `matchMedia("(max-width:600px)")` responde
  **true** e o agente que abria com a sessão fora da tela lia e clicava no layout de **celular**
  do app achando que era o de desktop; e não havia quadro, com `capturePage` **rejeitando**
  `UnknownVizError` (não devolvendo imagem vazia) e `Page.captureScreenshot` pendurando. O que
  desamarra a página do compositor é `Emulation.setDeviceMetricsOverride` (1280×800): a viewport
  volta, a media query volta pro desktop e o `captureScreenshot` responde em ~60ms — o print de
  view escondido passou a existir. Três regras que caíram junto: a emulação **só pode entrar com
  a página carregada** (aplicá-la no `about:blank` de um view recém-criado derruba o processo com
  **SIGSEGV**, reproduzido 3×, e é por isso que `avisarOculto` espera o `did-finish-load`);
  `capturePage` e `captureScreenshot` **não são intercambiáveis** — o primeiro serve o view
  visível, o segundo o escondido, e usar o segundo sem a emulação é o que pendura; e
  `setBackgroundThrottling(false)` **não tem efeito nenhum** aqui (medido: A, B e C da sonda
  saíram todos vazios), o que descarta portar o `acquireAgentWake` do Superset — lá o webview
  fica visível e parqueado, aqui o view é desligado no compositor. Quem sabe do estado é o
  controlador (`definirOculto`), porque é ele que já reaplica emulação depois de navegar;
  (2) a sessão que ganhou navegador fora da tela entra
  direto na aba **Navegador** ao ser aberta (`DesktopSessionContext`, só quando ela nunca
  escolheu aba); (3) **tudo isso é do layout desktop**: com a janela do Electron abaixo de 820px
  (estava com 757px numa tile do Hyprland) o app está no layout de celular — sem sidebar, sem
  stream da lista, sem `NavegadorPane` — e o pedido só marca o store. O `dist` novo ainda passa
  pelo service worker: reload comum serve o bundle velho, é Ctrl+Shift+R.

## Modo de permissão troca COM a sessão trabalhando

(`api._guard_perm`, `permission_mode.py`,
  medido 05/09/2026): BTab é tecla, não texto — com `✻ Ebbing… (6s · thinking)` na tela, um BTab
  levou de bypass pra auto na hora, como no Pi. O guard de "está trabalhando"
  (`terminal._require_drivable`) existe pro `/model`, que é TEXTO e cairia no campo de entrada
  como mensagem; aplicado à permissão ele recusava com 409 o que o terminal aceita. O que resta
  no guard é menu aberto no pane (engoliria a tecla) e painel de terminal aberto. Do lado do
  app: o atalho (Alt+Shift+P, e Shift+Tab com foco no campo — a tecla do terminal) **sonda** o
  ciclo quando não há cache; antes pedia sem `sondar`, recebia `[]` e morria calado até a
  pílula ser aberta uma vez (0 POSTs em 7 dias de log). Ctrl+L foca o campo de qualquer lugar.
  Ciclo: sessão nascida em bypass tem 5 posições (bypass → auto → manual → acceptEdits → plan);
  as outras, 4 — bypass nunca é alcançável de fora, e `dontAsk` não tem volta.

  **Tempo da troca (07/10/2026, Claude Code 2.1.292, issue #101).** O rodapé mostra o modo novo
  15 a 27 ms depois do `send-keys BTab` (6 trocas medidas num tmux isolado). O `trocar_modo` dormia
  0,3 s antes de ler e lia a cada 0,2 s: chamando `trocar_modo`/`listar_modos` contra um Claude
  real, sem backend, a troca de um modo levava 505 ms, a de três 1,5 s e a sonda 2,6 s. Sem a pausa
  e com a primeira leitura em 20 ms: 25 ms, 71 ms e 285 ms. O intervalo cresce até 0,2 s, para pane
  lento ou morto não custar uma captura a cada 20 ms até o teto de 2 s por tecla. Na VM Windows,
  pela API: sonda de 2,7 s para 0,77 s, um modo de 1,0 s para ~0,5 s, três de 2,1 s para 0,79 s; o
  resto é o custo fixo do pedido (empréstimo do teclado e conferência do vínculo a cada tecla).
  Ajuste feito no Python porque a rota ainda não migrou para o Rust; sai junto quando migrar.
  No app nativo o Shift+Tab mostra o modo pedido na pílula na hora; teclas que chegam com a troca
  em voo, ou durante a sonda, andam o alvo e viram um pedido só, e a pílula segura o modo novo até
  o SSE trazê-lo (3 s no máximo). Antes elas eram descartadas enquanto a troca anterior não voltava.

## Plano sem terminal: a permissão vem do modo de BASE, não do plano

(`claude_headless/adapter._plano_sem_perguntar`, `permission_mode.modo_da_conta`,
  `registry.create`, medido 15/09/2026): o modo da CLI é um só — entrar no plano tira o bypass.
  Medido numa sessão sem terminal criada com `--permission-mode plan`, com prompt que pedia pra
  ler um arquivo e gravar outro: o `Read` passou sem cartão, a gravação fora da pasta de planos a
  própria CLI barrou (nem chegou a perguntar) e o único `can_use_tool` do turno foi o
  `ExitPlanMode`. Segunda sonda, negando tudo pra ver só O QUE ele pergunta, com três comandos de
  shell no prompt: `curl -s -o /dev/null -w '%{http_code}' https://example.com` rodou direto (200,
  sem cartão), e `touch` e `git init` a CLI recusou sozinha — *"Cria arquivo, escrita bloqueada no
  plano mode"* —, de novo zero `can_use_tool`. Em plano, portanto, o que chega ao
  `--permission-prompt-tool` é a saída do plano, não a ferramenta. Ou seja, o cartão por ferramenta que aparecia não era do plano: era do modo de
  base. Nesta máquina `~/.claude/settings.json` traz `permissions.defaultMode:
  "bypassPermissions"`; numa que não define nada, a sessão criada com **Permissão: padrão** nascia
  sem a flag (o campo ia nulo) e caía no manual da CLI — aí cada ferramenta pede, em plano ou fora
  dele. Foi o que apareceu no Windows.

  Duas decisões, e elas se sustentam juntas: (1) "padrão" na tela vira o modo da conta AINDA na
  criação, lido do `settings.json` dela, com `bypassPermissions` quando a conta não define nenhum —
  é o que o app já dá aos outros agentes (`lancador.SANDBOX`); (2) em plano, sessão cujo modo de
  base é bypass tem todo `can_use_tool` respondido com `allow` na hora, menos o `ExitPlanMode`,
  que é o cartão do plano e continua sendo a sua conferência, e menos as ferramentas de escrita
  (`Edit`/`Write`/`MultiEdit`/`NotebookEdit`) — hoje elas nem chegam a perguntar, e a lista existe
  pra que uma CLI futura que pergunte receba um cartão em vez de um "sim" calado. Sessão que nasce JÁ no plano grava o
  modo de base em `previous_non_plan` — sem isso ela não teria base nenhuma e a regra (2) nunca
  valeria justamente pra quem abre no plano.

  Conferido ao vivo depois da mudança: mesmo prompt, `awaiting_input` com "Permitir ExitPlanMode?"
  e nenhum cartão de ferramenta.

  "Cartão do plano", porém, era só o nome: o `can_use_tool` do `ExitPlanMode` virava a permissão
  genérica, e o card do front só existia com a sessão `idle`. Resultado medido em 14/09 e 16/09
  (sessões sem terminal de um projeto web, contas diferentes): a pessoa aprovou "Permitir
  ExitPlanMode?" sem ver plano nenhum e só depois perguntou onde ele estava. A pasta de planos
  não era a causa — `plano_claude.descobrir` achou o arquivo nas duas contas. O pedido da CLI
  (2.1.273) já traz `input.plan`, `input.planFilePath` e `tool_use_id`; agora o estado publica
  isso em `claude_plan_pending`, a pergunta vira "Aprovar o plano?" com "Aprovar plano" /
  "Continuar planejando" (negar pede pra seguir planejando), e o card ancora na chamada do
  `ExitPlanMode` só com "Ver plano" — aprovar continua sendo o seletor, um caminho só.

  Aprovar também não devolvia a base. Na CLI 2.1.273 o `ExitPlanMode` sai para
  `prePlanMode ?? "default"`, e sessão que NASCEU no plano não tem `prePlanMode`: caía em
  `default` e pedia cada `Edit`, mesmo aberta em bypass (medido ao vivo, 16/09). Duas tentativas
  que não bastaram, medidas: `updatedPermissions: setMode` na resposta da permissão é ignorado
  (a ferramenta roda depois e sobrescreve); `set_permission_mode bypassPermissions` depois da
  saída é recusado — *"the session was not launched with --dangerously-skip-permissions"*.
  O que funciona: base bypass sobe com `--allow-dangerously-skip-permissions` (só essa base,
  e só quando o modo de nascença não é o próprio bypass), e o `select` que aprova guarda a base;
  quando o `system/status` anuncia a saída do plano, o adapter reaplica a base por
  `set_permission_mode` (grava o sidecar). Conferido ao vivo: aprovou, "Modo: Bypass", o README
  editado sem nenhum cartão de permissão.

## Codex: provedor fora do ar, o turno nunca fecha

Medido em 21/09/2026, codex-cli 0.154.0, `app-server --stdio` com `model_provider` apontando para
uma porta local. A sessão `tardis-control` nasceu em 19/09 com o `jev-gateway` (`127.0.0.1:8790`)
na linha de comando; o gateway saiu em 20/09 e ela ficou dois turnos "trabalhando" sem resposta
(um de 638s, até ser interrompido). O `map_state` descartava tudo que o Codex dizia a respeito.

- **Porta que recusa a conexão:** `error` com `willRetry: true`, `message: "Reconnecting...
  waiting for network"`, `additionalDetails: "Connection failed: error sending request"`, em
  10s, 19s, 32s, 55s, 98s, 161s, 224s — sem teto. Nunca vem `turn/completed`.
- **Porta que responde erro HTTP (501):** `error` "Reconnecting... 1/5" a "5/5" com `willRetry`,
  depois `thread/status/changed` `systemError`, `error` final e `turn/completed` com
  `turn.status: "failed"` e `turn.error.message`, tudo em ~31s. O `additionalDetails` é a página
  HTML inteira do provedor — por isso só a primeira linha vira detalhe.

Sem terminal não há TUI mostrando o "Reconnecting", então a faixa é o único lugar onde isso
aparece — e ela leva o botão Reiniciar (`POST /recarregar`, que no Codex vale com a sessão
trabalhando: mata o cano e sobe outro na mesma thread).

Reiniciar sozinho não bastava: `thread/resume` de uma thread cujo provedor saiu da config responde
`-32600 failed to load configuration: Model provider `x` not found`, e a subida desistia em três
tentativas. Com `"modelProvider": "openai"` no mesmo pedido a thread volta e o turno seguinte
responde. O `-c model_provider=…` da linha de comando do processo antigo não sobrevive à subida
nova, que é montada pelo `sem_terminal` de hoje.

## Codex: Stop, queda no meio do turno e pensamento (medido 07/10/2026)

codex-cli 0.160.1, `app-server` em stdio, `gpt-5.6-luna`, conversa descartável. Os três métodos
abaixo só aparecem no esquema com `generate-json-schema --experimental`; o Hangar já pede
`experimentalApi`.

- **Stop:** turno rodando `sleep 3017`; `turn/interrupt` respondeu, o turno fechou `interrupted`
  e, 3 s depois, o `sleep` seguia vivo. `thread/backgroundTerminals/list` listou o comando com
  `processId: "43041"` (id do Codex, `osPid` nulo); `terminate` respondeu `terminated: true` e o
  processo sumiu. O T3 Code faz o mesmo e só para os comandos do turno interrompido.
- **Queda:** `SIGKILL` no grupo do app-server com o comando rodando; outro app-server, `thread/resume`
  e `thread/read` com `includeTurns`: conversa `idle`, turno `interrupted`, sem erro. É a mesma
  marca de um Stop, por isso a regra exige que a vida anterior estivesse trabalhando.
- **Pensamento:** os rollouts recentes desta máquina tinham `reasoning` com `summary: []` e só o
  `encrypted_content`. Com `summary: "detailed"` no `turn/start` chegaram
  `item/reasoning/summaryPartAdded` e `item/reasoning/summaryTextDelta`, e o rollout gravou
  `summary: [{"type":"summary_text","text":"**Confirming 391 is composite**"}]`. No luna o resumo
  é uma linha; modelos maiores escrevem mais.

## Codex sem terminal: `thread/start` leva o modelo, o esforço precisa de outro pedido

(`codex/adapter._subir_sem_terminal`, medido 15/09/2026): o `ThreadStartParams` do app-server tem
  `model` e **não** tem campo de esforço — quem tem é o `TurnStartParams`, e o `send_prompt` não
  manda escolha nenhuma de propósito (com TUI, reenviar sobrescreveria uma troca feita no
  terminal). Resultado: o nível escolhido na tela de criação era descartado calado e a thread
  ficava no `model_reasoning_effort` do `config.toml`. Sonda contra o app-server: `thread/start`
  com `model=gpt-5.6-luna` aplicou o modelo e devolveu `reasoningEffort: medium`, o do config.
  Conserto: um `thread/settings/update` logo depois do start/resume, com modelo e nível do
  sidecar. Ao vivo, sessão criada com `gpt-5.6-luna`/`xhigh` gravou
  `turn_context: gpt-5.6-luna xhigh` no rollout.

  Esse update falhar NÃO derruba a sessão: a thread já está aberta, e trocar uma escolha perdida
  por uma sessão inexistente seria pior. O nível fica o do `config.toml` e a sessão carrega
  `codex_esforco_nao_aplicado` como problema visível — perder a escolha calado é justamente o bug
  que esta entrada conserta.

## Modelo de uma sessão Claude Code: a lista NUNCA é constante

(`app/model_picker.py` +
  `terminal_input.list_model_options` / `set_engine_model` + `app/default_model.py` +
  `components/ClaudeModelPopover.svelte` + `components/ClaudeEffortPopover.svelte`). Duas fontes, escolhidas pelo que a sessão é — medido em
  31/07/2026, claude 2.1.220:
  - **Conta Anthropic** → as linhas do próprio picker do `/model`, lidas ao vivo (abre, parseia,
    Esc). A lista `['default','opus','sonnet','haiku']` chumbada no front envelheceu: o picker real
    tem 5 linhas com o **Fable** entre Opus e Sonnet, então o app escondia um modelo e ainda dava a
    Sonnet/Haiku o número de linha errado. `MODEL_NUMBERS` sobrou só como fallback pra linha rolada
    pra fora da viewport. Cache de **1 hora** por config dir porque ler a lista **dirige o
    terminal** e isso deixa rastro: `❯ /model` + `⎿ Kept model as …` (o Esc de saída) ficam no
    scrollback do tmux pra sempre. Não polui o chat do app — entra no jsonl como `type: system`,
    que o `transcript.py` ignora —, mas quem estiver com aquele terminal aberto vê, e cinco
    leituras empilhadas ali já pareceram bug. Esperar o **rodapé** (`Esc to cancel`), não só o
    título, antes de parsear: no instante em que o título aparece as linhas ainda estão sendo
    pintadas e a leitura devolvia 4 modelos, sem o Haiku. E nunca mandar o 2º Enter sem antes
    reler: se o picker já abriu, esse Enter **confirma como default** a linha sob o cursor — num
    caminho que era pra ser só leitura.
  - **Sessão de motor** → o `/v1/models` do provedor (o mesmo `engine_probe` do "Testar e listar
    modelos" de Contas e modelos).
    Ali o picker é inútil: lista os 4 aliases, **todos apontando pro mesmo `ANTHROPIC_MODEL`**
    (`Custom Opus model`, `Custom Fable model`, …) — e `gateway_model_discovery: true` não muda
    isso. A troca vai por `/model <id>`, que aceita id arbitrário.
  Três armadilhas medidas: (1) `/model <id>` grava o id como **default GLOBAL** no
  `settings.json` ("saved as your default for new sessions") — uma sessão nova da conta Anthropic
  nasceria pedindo `kimi-for-coding`; `default_model.restore_quando_aterrissar` repõe o valor
  anterior, e **espera a escrita chegar**, porque o arquivo só muda ~0.8s depois do Enter (repor
  antes é um no-op e o vazamento aterrissa em seguida); (2) a linha `⎿ Set model to …` da troca
  ANTERIOR continua na tela, então a confirmação só vale se **mencionar o id pedido** — sem isso a
  primeira leitura devolvia a resposta da troca passada como se fosse desta; (3) o guard de "posso
  digitar agora?" usa **duas capturas**, não uma: um pane parado não distingue spinner vivo de
  marcador de turno concluído (está na docstring do `state.classify`), e uma captura só recusava,
  com "está trabalhando", uma sessão que tinha acabado de terminar.

## As extensões de FUNCIONAMENTO da experiência Claude no Pi moram aqui

(`scripts/pi/`,
  04/09/2026): `claude-bridge.ts` (agents/commands/skills do `~/.claude` como recursos do Pi),
  `claude-todo.ts` (painel de tarefas), `claude-hooks-adapter.ts` (hooks do `settings.json` nos
  eventos do Pi), `git-checkpoint.ts` (`/rewind`) e `fullscreen-tui.ts` (alternate screen no Pi)
  vieram do repo `pi-claude-bridge`, que ficou só com aparência (caixa da mensagem, título do
  terminal e temas). Motivo: sem elas uma sessão Pi criada pelo app não enxerga skills/agents nem
  roda hooks, e quem instala o Hangar não deveria precisar de um segundo repo pra isso. O
  `install-claude-wrapper.sh` symlinka as sete no Pi e cinco no OMP: neste, `claude-todo` e
  `fullscreen-tui` ficam com o núcleo. O painel de saúde usa a mesma seleção por CLI e não
  oferece fullscreen no OMP. No Pi com fullscreen nativo, a extensão não assume o buffer
  alternativo para evitar dupla posse.
  **Comparação com OMP 18.1.11 (05/09/2026):** em uma HOME descartável, sem chamadas a modelos,
  `getAllTools()` mostrou que `claude-todo` substituía a ferramenta `<builtin:todo>` pela extensão:
  o contrato `action/id/activeForm` tomava o lugar de `op/task/phase`, fases e bloqueios usados
  pelo próprio núcleo. Com a proteção no entrypoint, a origem continua `builtin`. A proteção
  também cobre quem atualiza só com `git pull`, sem rodar o instalador.
  Na mesma prova com o binário real e sockets tmux separados, o nativo usou
  `alternate_on=0, mouse_any_flag=0`; fullscreen externo ativado usou `1,0`. Após a correção,
  mesmo carregado explicitamente com `enabled: true`, permaneceu `0,0`. O OMP depende do
  scrollback normal; colocar a conversa no buffer alternativo não cria um renderizador com
  rolagem (issues can1357/oh-my-pi#10232 e #2040).
  **Migração não edita preferências:** instalador e reparo removem somente symlinks próprios
  dessas duas extensões. Arquivos reais, symlinks para outra fonte e `fullscreen-tui.json`
  ficam intactos. A configuração do OMP não é reescrita.
  **Não estender essa conclusão às demais extensões.** A descoberta nativa do OMP respeita
  registros/escopo de plugins e reduz a necessidade de espelhar skills e comandos, mas não
  importa todos os agents pessoais do Claude, sua normalização de modelos nem o índice de
  memória. Hooks JS/TS nativos não executam automaticamente o protocolo CLI do `settings.json`.
  E checkpoint/rewind nativos reduzem contexto: não restauram arquivos como o shadow Git do
  Hangar. Essas capacidades continuam complementares, não substituídas por nome.
  A seleção das extensões não demonstra compatibilidade completa: o bridge e os checkpoints
  têm as provas específicas abaixo; limitações do adaptador de hooks continuam separadas.
  **Bridge adaptado ao OMP (05/09/2026):** `lib/agent-context.ts` resolve a identidade pelo
  executável e normaliza `PI_CODING_AGENT_DIR`/`CLAUDE_CONFIG_DIR`, incluindo `~`; a fábrica
  guarda esse contexto por instância. **Os helpers compartilhados moram em `scripts/pi/lib/` e
  o instalador (e `harness_saude._ligar_extensoes`) linka a PASTA `extensions/lib`** (medido
  06/09/2026, pi 0.85.0): o loader do Pi resolve import relativo pelo caminho do symlink, não do
  arquivo real — `./agent-context` ao lado de `claude-bridge.ts` dava `Cannot find module` e o
  Pi saía com rc=1 sem ponte nem `/rewind`; e um `.ts` solto em `extensions/` é carregado como
  extensão (`does not export a valid factory function`). Pasta sem `index.ts` o Pi ignora. O omp
  (Bun) resolve pelo realpath e carregava de qualquer jeito — foi por isso que a suíte, que só
  roda o omp, não pegou. **"Estou no omp?" tem UMA resposta**, `getAgentContext().harness`:
  `claude-todo.ts` e `fullscreen-tui.ts` tinham o regex do `execPath` copiado, e uma mudança de
  empacotamento do omp corrigida no `lib/` deixaria as duas religando no omp o que tem que ficar
  desligado. Miudezas fechadas junto (06/09/2026): nome de agente repetido entre fontes no omp
  entra em `skipped` (o caminho lá é plano, o segundo era descartado calado); o desfazer de uma
  ação do plugin sync que falha loga e relança a **causa original** (antes o `finally: raise`
  punha o erro do desfazer no relatório); `_digest` guarda assinatura (mtime, tamanho) por
  arquivo e só relê quando ela muda (o laço de 300 s relia todo byte de todo plugin); e
  `observe_controls` lê as 3 chaves do `omp config get` em paralelo e a releitura só pega
  `disabledExtensions` — de 6 processos em série (~0,75 s cada, na subida do backend) pra 4 em
  dois lotes.
  **A raiz do agente omp tem UMA resposta: `app/omp_dirs.agent_dir()`** (06/09/2026). O omp
  com perfil (`--profile x` ou `OMP_PROFILE=x`) grava TUDO — login, sessões, config, plugins —
  em `~/.omp/profiles/x/agent` (medido no 18.1.10 numa HOME descartável). O plugin sync e o
  contexto vieram com `resolve_omp_directories`, que espelha essa regra; sessões
  (`sessions_root("omp")`), painel de saúde (`_raiz_agente`) e login do ChatGPT (`_omp_db`)
  continuavam em `~/.omp/agent` sem perfil — com `OMP_PROFILE` no ambiente do serviço, o sync
  instalava no perfil e o painel dizia "não instalado". Hoje os três perguntam ao `omp_dirs`,
  que só embrulha o resolvedor do sync (import tardio: `sessions.py` é folha e não pode puxar
  `peers` na importação) e, pra quem só LÊ, perfil inválido vira aviso e raiz sem perfil —
  levantar ali derrubaria a listagem de sessões inteira.
  **Perfil por SESSÃO** (06/09/2026): o perfil de um pane omp viaja como `OMP_PROFILE` no
  ambiente dele — o wrapper (`omp.posix.sh`/`omp.fish`, `hangar_omp_perfil`) lê `--profile x`
  da linha ou a variável já exportada, monta o `--session` na raiz do perfil e passa `-e` pro
  tmux (o pane nasce do servidor, não do shell); o app faz o mesmo pelo `-e` do pane que o
  Rust abre (`session_open/agents.rs`). Do outro lado, `registry._omp_profile_of(pid)` lê a
  variável do processo vivo (mesmo `/proc/<pid>/environ` de `CP_ENGINE`) e passa pra
  `transcript_path`/`localizar_na_raiz`, senão a varredura de `sessions/-/` caía na raiz do
  BACKEND. Entrada: `omp_profile` no `POST /api/sessions` (só com `provider=omp`, nome validado
  pela regra do próprio omp; 400 fora dele), `hangar-send --new … --provider omp --profile x`,
  e o campo "Perfil do omp" da folha de Nova sessão, que só aparece com OMP escolhido.
  Variável e não flag de propósito: `--profile` no cmdline funcionaria pro omp mas o backend
  teria duas fontes pra ler. **O que ainda NÃO olha as pastas de perfil:** o relatório de
  custo (`costs_sources.raiz_omp`) e o Arquivo de conversas mortas (`archive_providers`) leem
  só a raiz do backend — uma sessão omp criada com perfil funciona ao vivo, mas some das duas
  telas depois de fechada. Cobrir isso é varrer `~/.omp/profiles/*/agent/sessions` além da
  raiz, e ainda não foi feito. Quem GRAVA na raiz do omp (`oauth_codex._omp_db`) usa
  `omp_dirs.agent_dir(estrito=True)`: perfil inválido levanta, em vez de cair calado na raiz
  sem perfil com a credencial gravada no lugar errado. No OMP, agents pessoais/extras viram arquivos diretos
  em `<agentDir>/agents/claude-bridge-<nome>.md`, com ferramentas em array YAML: `Glob → glob`,
  `Task/Agent → task`, `WebFetch → read` e prefixo `mcp__` intacto. Agents nativos pessoais
  têm precedência; aliases Claude sem mapeamento explícito herdam o modelo da sessão.
  Isso inclui `fable`. Negações explícitas (`disallowedTools`) são subtraídas da allowlist;
  sem uma allowlist ou com negação não representável, o agent é recusado, não ampliado.
  Nomes `main`/`sub`, reservados pelo núcleo OMP, também são recusados nesse harness.
  Skills/comandos/plugins não são espelhados no OMP, nem oferecidos no menu de fontes.
  No Pi permanecem a conversão de ferramentas e o layout recursivo de agents, prompts e skills.
  `lib/frontmatter.ts` usa `Bun.YAML.parse` no OMP e carrega o parser legado somente no Pi.
  Memória respeita `enabled`, preserva blocos do prompt e não reinsere conteúdo já presente;
  `claude-bridge.json` ilegível é logado e ignorado no `before_agent_start`, nunca lançado.
  O manifesto versão 2 registra conteúdo e caminho relativo de cada arquivo gerado: atualização
  e remoção exigem os bytes originais, e conflitos são preservados e reportados. O manifesto
  v1 (04 a 06/09/2026) não é mais lido: a ponte recusa com "Manifesto da ponte inválido" até alguém apagar
  `<agentDir>/claude-bridge-manifest.json`
  ([o que saiu](superado.md#suporte-a-versões-antigas-do-hangar-até-26122026)). Escritas usam arquivo temporário + rename. **Fonte com frontmatter
  inválida pula só ela** (entra em `skipped` com o motivo) e, enquanto houver uma, a ponte cria e
  atualiza mas **não remove nada** — sem ler a fonte não se sabe qual cópia ela geraria, que era
  o risco que o abort da primeira versão evitava ao custo de um `.md` quebrado em qualquer
  marketplace derrubar o sync inteiro. Isso adapta a ponte, não substitui o instalador nativo
  de plugins.
  Prova: `tests/test_claude_bridge_omp.py` roda o OMP real com HOME própria; o driver exige
  descoberta no catálogo de `task`, grava resultado estruturado em `session_start` e encerra
  sem prompt/modelo remoto. `rc=0` sozinho não prova carregamento de extensão.
  **Checkpoints por contexto no OMP (05/09/2026):** `git-checkpoint.ts` consome o mesmo
  `lib/agent-context.ts` e registra `/hangar-rewind`; o Pi mantém `/rewind`. A captura usa
  `before_agent_start`, não `turn_start`, e persiste revisão, worktree canônica, identidade do
  Git do projeto e diretório que contém os objetos. O próprio registro é a âncora anterior ao
  pedido. Retomada/fork conservam essa origem; `getBranch` impede oferecer um ramo descartado.
  **Uma pasta de checkpoints por SESSÃO** (`<agentDir>/checkpoints/<slug do jsonl>`, reusada
  na retomada, 06/09/2026): a primeira versão do PR abria `<slug>-<uuid>` a cada ativação,
  inclusive em cada resume, e cada pasta guarda os objetos da árvore inteira — 113 pastas e
  1,2 GB nesta máquina, sem poda. O uuid existia pra duas instâncias da mesma sessão não
  disputarem o índice; hoje o índice é **por captura** (`index.<pid>.<uuid>`, apagado no fim),
  então objetos e refs (já nomeadas por uuid) convivem num bare repo só. Sufixo `-<uuid>` só
  quando a pasta com esse nome é de OUTRO projeto (`hangar-origin.json` diverge) ou não é um
  bare repo; a pasta v1 do Pi (mesmo slug, sem origem gravada) é adotada e ganha a origem.
  Restaurações continuam com índice temporário próprio, nunca o da sessão de origem.
  **A captura enumera numa chamada só**: `ls-files -t -s --cached --others --deleted
  --exclude-standard` — `H`/`S`/`M` rastreado com modo (`160000` = submódulo, fora), `?` novo,
  `R` rastreado que sumiu do disco. A primeira versão fazia um `lstatSync` síncrono por arquivo
  rastreado mais 8–9 spawns por prompt; num repo de milhares de arquivos isso travava o loop de
  eventos antes de cada mensagem. Árvore igual à da última foto **reaproveita a revisão**
  (`lastTree`/`lastRef` na sessão ativa): todo pedido ganha registro, não commit.
  **Captura lenta ou falha NÃO mata o turno.** A primeira versão chamava `ctx.abort()` no omp
  ao estourar 25 s, em qualquer erro de captura e em `agent_start`/`turn_start` com captura
  pendente — um repo grande cancelava TODO prompt. O que importa (nada tardio entra no turno)
  é o cancelamento da captura, que fica; o abort saiu. Hoje é aviso "este pedido segue sem
  checkpoint" e o turno anda; o `/rewind` só tem um ponto a menos. O Git do projeto só
  enumera arquivos/exclusões; variáveis `GIT_*` herdadas são removidas, hooks/assinatura/fsmonitor
  são desativados e atributos do shadow preservam bytes, inclusive CRLF, sem filtros de conteúdo.
  O modo de código repõe arquivos modificados/apagados, preservando os criados depois. Origem,
  projeto, revisão, ramo, diretório e ociosidade são conferidos antes da escrita; symlinks
  ancestrais ou diretórios posteriores em colisão recusam a operação.
  **O await do OMP tem prazo:** no 18.1.11 o dispatcher libera handlers após 30 s. A captura
  tem limite total de 25 s, incluindo espera na fila, e cancela os processos Git antes desse
  limite nativo (o pedido segue, ver acima). `agent_start`/`turn_start` também invalidam qualquer
  captura restante; ela não pode publicar um checkpoint tardio no turno em execução.
  Prova usa `ExtensionRunner`/`loadExtensionFromFactory` reais, sem chamada a modelo; reproduziu
  a publicação tardia ao expirar o dispatcher e passou após o cancelamento.
  **As provas do omp reusam o addon nativo da máquina** (`tests/omp_runtime._reusar_natives`,
  06/09/2026): o omp extrai `pi_natives` (~344 MB) em `~/.omp/natives/<versão>` da HOME que
  vê, e cada caso tem HOME própria — com as 3 rodadas que o pytest guarda, um `/tmp` em tmpfs
  de 12 GB lotou NO MEIO da suíte e derrubou 756 testes com `No space left on device`, todos
  longe do omp. A HOME de teste ganha um symlink `.omp/natives` (e `.cache/omp/natives`) pro
  real quando ele existe; sem ele (CI limpo) o omp extrai como sempre.
  Registro Pi sem `version` (04 a 06/09/2026) não aparece mais no `/rewind`; não se procura um SHA por pastas alheias.
  Código e conversa são etapas separadas: falha da segunda é informada como parcial, não sucesso.
  Regras herdadas do adapter: a allowlist embutida libera só `~/.claude/hooks/` — hook que mora
  noutro lugar entra por `~/.pi/agent/claude-hooks-adapter.json`, e `allowPatterns` ali
  **substitui** a lista, não soma; e os hooks só-Claude do próprio app (`state_hook`, `askq_capture`,
  `preview_hook`, `subagent_hook`) ficam no `skipPatterns` porque o Pi tem extensão própria pra isso.
  **Catálogos e plugins nativos (06/09/2026):** `app/omp_plugin_sync.py` oferece
  `PluginSynchronizer.import_marketplaces` e `reconcile`. A importação percorre todos os
  marketplaces registrados no Claude, sem nomes especiais, e chama o gerenciador nativo do
  OMP. Confere nome/origem no registro após o comando; catálogo homônimo divergente permanece
  intacto. Importar catálogo não instala seus plugins nem migra instalações Git existentes.
  O OMP já oferece `marketplace.autoUpdate=off|notify|auto`, com padrão `notify`; a atualização
  nativa por versão do catálogo ocorre na abertura da sessão e não é duplicada pelo Hangar.
  A reconciliação de Git direto exige origem, revisão e manifesto instalável comprovados,
  preserva escopo, seleção de recursos e preferências, e suspende a gestão após alteração
  manual. Metadados Claude sem SHA tornam somente aquele candidato não verificável.
  Em atualização, prepara apenas a dependência gerenciada antes de chamar o instalador:
  isso evita arestas duplicadas no Bun quando o parser OMP não reconhece `#SHA` em host genérico.
  Uma falha só reverte essa chave se a instalação anterior ainda estiver comprovadamente
  intacta; não remove o plugin antes da atualização nem restaura cópia global antiga.
  O registro próprio fica em `~/.hangar/omp-plugin-sync.json`, com trava portátil compartilhada
  entre passagens e escrita atômica. Operação interrompida não concede autoridade de remoção.
  Todos os vínculos e estados do ledger são validados antes de chamar o CLI ou agir; registro
  malformado não é reparado por inferência e não autoriza remover um plugin. Duas identidades
  Claude para o mesmo pacote tornam o nome ambíguo durante toda a passagem, inclusive diante
  de uma terceira origem; os candidatos independentes continuam. Diagnósticos não publicam
  texto bruto de exceções de parser/I/O, que pode transcrever credenciais da entrada.
  `dry_run=True` é somente leitura de registros/manifestos: nenhum CLI, lock, cache ou ledger
  é escrito, pois até `omp plugin list` pode migrar arquivos. Provas cobrem o CLI real, Git
  Smart HTTP em loopback privado, importação genérica e preservação da instalação nas falhas.
  **Resolução de diretórios:** `resolve_omp_directories` separa configuração, agente e dados
  conforme o OMP. `PI_CODING_AGENT_DIR` não move o armazenamento global. `PI_CONFIG_DIR`,
  precedência de `OMP_PROFILE` sobre `PI_PROFILE` (inclusive vazio), override herdado e XDG
  seguem as regras nativas. A categoria XDG exige caminho existente e agente padrão; perfis
  nomeados exigem o caminho XDG daquele perfil. A resolução é lexical, usa o cwd do filho e
  não expande `~`, não segue symlinks e não cria diretórios. Cada passagem tem sua própria visão;
  mudar o destino não migra o ledger antigo: o vínculo incompatível gera diagnóstico.
  **Passagens periódicas:** `PluginSyncLoop` é criado/encerrado no lifespan do backend, sem
  serviço externo. `CP_OMP_PLUGIN_SYNC_ENABLED` é falso por padrão; intervalo positivo e finito
  em `CP_OMP_PLUGIN_SYNC_INTERVAL` (300 s). Respeita também `automations_enabled()`. A primeira
  passagem começa na subida e a seguinte espera o intervalo após a conclusão da anterior.
  Importação/reconciliação rodam em `asyncio.to_thread`; desligar aguarda o worker em voo,
  não cancela uma Future deixando o processo externo vivo. Uma parada observada fica registrada
  até terminar a passagem, mesmo que o kill-switch seja reabilitado nesse intervalo.
  `GET /api/omp/plugin-sync`, autenticado, expõe estado, horários e relatórios sanitizados.
  Prova com backend real confirmou resposta HTTP enquanto o worker aguardava, e marcador de
  teardown confirmou o encerramento cooperativo. Nenhuma página nova foi introduzida.
  **Contexto CLAUDE.md:** `CP_OMP_CLAUDE_CONTEXT_ENABLED=1` habilita a configuração na subida
  pelo módulo `omp_context`. Reusa o resolvedor nativo de diretórios, vincula APPEND_SYSTEM.md
  ao CLAUDE.md global existente e instala/reusa a regra genérica de leitura do projeto.
  Arquivo/link personalizado em conflito é preservado e informado; arquivo global ausente
  não vira link quebrado. A lista disabledExtensions é mesclada pelo CLI nativo somente com
  `context-file:project:AGENTS.md` e `context-file:user:AGENTS.md`, sem retirar outras escolhas.
  Equivalência exige corpo compatível e frontmatter comprovadamente habilitado/incondicional,
  lido pela biblioteca YAML já usada no backend. Só arquivos diretos .md/.mdc participam, como
  no provider nativo; o nome/ID vem do arquivo. disabledExtensions, ttsr.disabledRules e
  disabledProviders são conferidos sem remover bloqueios pessoais. Precondições de arquivo,
  regra e diretório são repetidas após a trava e chamadas externas; rules/ convertido em
  symlink é recusado antes de publicar a regra, preservando o alvo externo.
  O CLI pode normalizar formatos legados de configuração, como o tema escalar para theme.dark,
  mantendo a preferência efetiva. OMP real confirmou as sentinelas CLAUDE global/de projeto
  e ausência das sentinelas AGENTS no prompt antes de ferramentas; projeto sem CLAUDE não
  recebe conteúdo inventado. Outros harnesses e arquivos AGENTS.md dos projetos não são alterados.

## Pi model + thinking level

(`app/pi_models.py` + `scripts/pi/hangar-state.ts` + `components/PiModelPopover.svelte` + `components/PiEffortPopover.svelte`):
  the third mechanism, next to Claude's TUI picker and Codex's app-server, and it does **not** scrape
  the pane. Measured on pi 0.82.1: `/model` is a fuzzy-**search** list of ~300 entries (footer
  `(1/301)`, 10 rows visible) — not enumerable from the pane and not navigable by counting `Down`;
  and there is no `/thinking` command (it lives inside `/settings` → "Thinking level", a submenu).
  So the Pi extension we already ship publishes a catalog sidecar
  (`<config>/.hangar-pi/models/<jsonl-stem>.json`, same key as the state marker) and registers
  `/cp-model <provider> <id>` + `/cp-think <level>`, which the backend types with `send-keys` and Pi
  applies through `pi.setModel()` / `pi.setThinkingLevel()`. Two invariants: (1) the thinking levels
  are **per model** (glm-5.2 → off/low/medium/high/xhigh; k3 → low/high/max), so they come from the
  session, never from a constant — the static `LEVELS` tuple only rejects garbage before typing;
  (2) Pi **clamps** the level to what the model supports (`agent-session.js:1277`), so the endpoint
  re-reads the sidecar and returns what *stuck*, not what was asked (asking `max` on glm-5.2 lands on
  `xhigh`). Missing sidecar → 409 telling the user to re-run `install-claude-wrapper.sh`, never an
  empty list that reads as "no models".

## `omp` (oh-my-pi) é um FORK do Pi, e é por isso que ele engana

(`adapters/omp/` — `OmpAdapter`
  é subclasse do `PiAdapter`; wrappers `scripts/shell/omp.*`). Mesmo JSONL, mesma API de extensão,
  as MESMAS `scripts/pi/*.ts` — o que muda é pequeno e cada item já custou um bug calado. Medido em
  02-03/09/2026, omp 18.1.4 (embute `pi-coding-agent` 0.84.4):
  - **Binário ELF nativo com argv0 `omp`**, não um fork do processo `pi`. Sem a entrada própria em
    `_EXEC_PROVIDER` o pane cai no default `claude` e é casado com o transcript do **Claude** do
    mesmo cwd — a regressão que o Pi já pagou.
  - **Raiz `~/.omp/agent`**, pela env `PI_CODING_AGENT_DIR` — que é variável do `pi-coding-agent` e
    move os DOIS agentes, então ela nunca é lida como "a pasta do omp" sem se lembrar disso (o Pi
    usa `PI_CODING_AGENT_SESSION_DIR` + `~/.pi/agent`). As extensões vão em
    `~/.omp/agent/extensions/`, que não existe até alguém criar.
  - **Não existe `--session-id`** (`Error: unknown flag`) — o id é do omp (uuidv7). Quem escolhe a
    sessão é o CAMINHO: `--session <arquivo>` (não documentado) cria o transcript exatamente ali.
    Por isso app e wrapper montam `<raiz>/<slug do cwd>/<ts>_<uuid>.jsonl` e exportam
    `CP_PI_SESSION=<uuid>` junto: com o bilhete da extensão como ÚNICO vínculo, um bilhete recusado
    deixa a sessão sem transcript até o próximo `agent_start` — que só chega se alguém conseguir
    mandar prompt, o que o app não consegue numa sessão untracked. Resume é `-r <caminho>` (o id
    interno do omp não é o do nome do arquivo).
    **E o diretório do `--session` não é honrado (omp 18.1.6, medido 04/09/2026):** o transcript
    principal nasce em `sessions/-/<nome>.jsonl` (o `-` é o slug de um cwd vazio) e só os
    subagentes vão pra pasta pedida — enquanto o `getSessionFile()` que a extensão publica no
    bilhete continua devolvendo o caminho pedido, que não existe. A sessão aparecia vazia no app
    com a TUI cheia. `pi_sessions.localizar_na_raiz` procura o mesmo NOME de arquivo em qualquer
    pasta da raiz (`registry.pi_session_file` e `transcript_path`, só pro omp); o Pi honra o
    diretório e continua restrito à pasta do cwd.
  - **Eventos com outro nome:** `agent_end` e `model_changed`, não `agent_settled` nem
    `model_select`. Sem tratá-los, o estado ficava preso em `working`. E a troca de modelo pelo app
    dava falso "o Pi recusou a troca" por um motivo mais fundo, achado na revisão final: o
    `setModel` devolve `true` e o rodapé troca, mas **`ctx.model` continua o modelo velho** e o omp
    não emite evento de modelo nenhum (`model_changed` também não dispara aí; `pi.getModel` não
    existe). Publicar `ctx.model` depois do `setModel` republicava o modelo VELHO com `ts` novo, e
    o backend lê "ts novo com modelo velho" como recusa. Daí o `override` de `publishModels`
    (`scripts/pi/hangar-state.ts`): quem sabe o modelo certo é quem acabou de pedi-lo. Troca feita
    no teclado do omp não tem evento, então o `agent_start` republica quando `ctx.model.id` difere
    do último publicado.
  - **Subagente roda no MESMO processo**, sem `PI_SUBAGENT_DEPTH`, emite `session_start` com o ctx
    dele e grava em `<stem>/<NomeDoAgente>.jsonl` (o Pi: `<stem>/<taskId>/run-N/session.jsonl`).
    Sem o portão, a extensão do subagente reescrevia o bilhete do pane e o histórico da sessão
    virava a conversa do subagente.
  - **`/reload` NÃO recarrega extensão editada nem descobre arquivo novo** (medido 2×): editou a
    extensão, reabra a sessão. Mesmo aviso do Pi, só que ali o `/reload` resolve.
  - **A ferramenta de perguntar chama `ask`** (no Pi é `question`), com shape multi-pergunta e um
    cartão de resumo acima do picker, mais as linhas de descrição de cada opção — quem conta linha
    de tela pra escolher opção precisa contar essas também.
  - **Catálogo de modelos é `omp models --json`** — não há `--list-models`.
  - **Sem chip de cota:** `~/.omp/agent` não tem `auth.json` nem `models.json` (é SQLite:
    `agent.db`, `models.db`), e `cotas._chaves_do_pi` lê exatamente esses dois arquivos, do `~/.pi`.
  - **`CP_PI_SESSION` e `OMP_PROFILE` vão pelo `-e` do `new-session`, em toda plataforma**
    (`session_open/agents.rs`, 16/10/2026, S-58/S-73): o prefixo `env` que o Python usava não
    existe no Windows, e lá o omp perdia o perfil e a reserva do bilhete. O Pi aberto pelo app
    também exporta `CP_PI_SESSION`. A retomada do Arquivo ainda é do Python (`_com_env`, sem o
    perfil e cru no Windows) até ir ao Rust. Sem medição na DELPHI-02.
  - **Subagente do omp não aparece no painel de Atividade.** `subagents.py` é Pi-puro por duas
    travas independentes: `_pi_agents_dir` exige que o transcript esteja sob `sessions_root("pi")`
    (o do omp está sob `~/.omp/agent`), e o leitor espera o layout `<stem>/<taskId>/run-<n>/
    session.jsonl` — o omp grava `<stem>/<Nome>.jsonl`, sem `run-N`, então `_pi_run_dir` devolveria
    `None` mesmo com a raiz certa. Lista vazia, não erro.
  - **Executor omp no orquestrar usa o inventário do Pi.** `orq_politica.inventario` chama
    `pi_catalog.listar()` sem argumento (= `pi`), coerente com "mesmo inventário, sem linha
    própria" da política. Consequência a saber: `omp models --json` pode listar menos modelos que
    `pi --list-models`, e a tela do orquestrar oferece a lista do Pi.
  - **`rich-status-line.ts` honra `PI_CODING_AGENT_DIR` também numa sessão Pi.** A raiz sai de
    `process.env.PI_CODING_AGENT_DIR || ~/.{omp,pi}/agent`, e é dela que saem `auth.json` e
    `models.json` (o chip de cota). Quem exporta a variável no shell por causa do omp muda de onde
    o **Pi** lê os dois.

## Before typing into the Pi's composer, ASK — the screen cannot tell a notice from a draft


  (`terminal_input._composer_ocupado_pi` + `pi_inbox.perguntar` + `responderPergunta` in
  `scripts/pi/hangar-state.ts`). Pi prints extension notices (`console.error`) **inside the composer
  band**, with the same ANSI as typed text; measured 22-23/08/2026, `cursor_flag` is 0 either way.
  So the anti-paste guard counted our own `[hangar-state] linha do hangar conectada` as a draft and
  every `/cp-model`/`/cp-think` came back **409 with the composer empty**. Recognizing each phrase by
  regex is whack-a-mole (`/reload` draws a fourth one no regex of ours knows), and the "compare two
  captures — a notice is static, a draft changes" upgrade the code itself proposed **was measured and
  does not hold**: a *parked* draft is static too, and the parked draft is exactly what the guard
  exists for. What answers is the Pi: `ctx.ui.getEditorText()` returns `""` with a notice on the band
  and the exact text with a draft. So the `pi_inbox` line, until then delivery-only, took a second
  verb — `{id, pedir}` out, `{id, resposta}` back. Four rules: questions live in a **separate**
  futures dict from deliveries (a delivery resolves `(ok, erro)` and a question resolves a value);
  `""` is an **answer** and `None` is absence (→ fall back to scraping, so an old extension behaves
  exactly as before); the question does **not** take `linha.lock` (that lock orders *writes*, and a
  read must not queue behind a 3s ACK); and it uses `pi_inbox.linha_de(name, pane_id)`, never the raw
  pane. Note `/reload` drops and re-raises the line — a command fired inside that ~5s window falls to
  plan B and can still 409.

## Antes de digitar no composer do Claude, ESVAZIE ele

(`terminal_input._esvaziar_composer_claude`, 12/09/2026). Caso real: o transcript da sessão
  `Lhais` gravou `pq eu quero ele atualizado/modelmodelmodelmodelTá travado aí` como **uma**
  mensagem às 14:07:50. Um rascunho anterior e restos de `/model` estavam parados no composer, o
  prompt foi digitado em cima, o Enter mandou tudo grudado (e cortado), e o reconcile, sem achar
  `Tá travado aí não?` exato, reentregou a cópia limpa às 14:08:00 — `REQUEUE … mais parecida no
  transcript=''`. A guarda anti-colagem só existia pro Pi (que adia), e o Claude ficava sem nenhuma
  porque a docstring do Pi supunha que o composer vazio do Claude "desenha glifo/placeholder" e não
  dá pra distinguir. **Medido no pane** (psmux 3.3.8, Windows 10, sessão trabalhando): vazio é só o
  `❯` entre as réguas (`\x1b[0;38;2;153;153;153m❯`), então tirar o glifo basta pra dizer "vazio".

  Decisão do dono: **apagar**, não adiar. Adiar trava a fila quando o resto é lixo; apagar custa o
  rascunho que ele esteja escrevendo no terminal, e ele escolheu isso sabendo. Três regras: sem texto
  além do glifo, nenhuma tecla (o caso normal não paga nada); `C-u` só se repete enquanto o conteúdo
  **diminui** — uma tecla sem efeito é moldura ou placeholder, porque texto digitado sempre sai com
  `C-u`, e aí desiste sem gastar o teto (`_LIMPEZA_MAX_TECLAS`), o que também cobre um ocioso que
  desenhe placeholder; composer ilegível não é tocado. Roda **antes** da foto dos placeholders de
  paste, pra um `[Pasted text #N]` velho sair junto e não virar prova falsa de entrega.
  `_limpar_composer` (envio parcial, só apaga o que é NOSSO) mantém a regra antiga: são caminhos
  diferentes.

## Rascunho do dono no guardado do Claude (05/10/2026)

Na prova da VM Windows o rascunho `rascunho do dono`, parado no composer de uma sessão com
terminal, sumiu quando o app mandou uma mensagem: o escritor Rust o apagava com `C-u`
(`initial_composer`). Nova decisão do dono: **guardar e devolver**, igual, sem Enter.

Redigitar o que a tela mostra não devolve igual. Medido no Claude Code 2.1.289 (pane de 100
colunas): uma linha longa quebra na palavra (`… com` / `folga, sim`) e o espaço da quebra some, então
quebra da tela e Enter do dono ficam iguais na captura; colagem aparece como `[Pasted text #1 +5
lines]`, sem o conteúdo. O Claude tem guardado próprio no Ctrl+S, medido no mesmo pane:

- com texto, guarda e esvazia o composer; a linha de dicas acima da régua passa a terminar em
  `› stashed` (sozinha ou depois de `ctrl+g to edit in VS Code ·` / `Ctrl+Y to paste deleted text ·`)
  e fica ali enquanto houver algo guardado;
- com o composer vazio, devolve o guardado e a marca some;
- **qualquer envio devolve o guardado ao composer**, já na primeira leitura 0,5 s depois do Enter,
  inclusive `/clear`; o rascunho de várias linhas voltou idêntico, com acento, aspas, `$HOME` e
  `\`, e o conteúdo colado voltou junto do marcador (enviado depois, saíram as 5 linhas);
- é **uma vaga só**: guardar `rascunho A`, digitar `texto novo` e apertar Ctrl+S guarda o texto
  novo e perde o A.

Daí as regras do escritor (`stash_draft`/`settle_draft`/`submit` em
`crates/hangar-session-base/src/terminal_input.rs`): rascunho com marca de guardado já presente adia
com `composer_busy` sem tecla nenhuma; Ctrl+S sem efeito (CLI sem guardado) também adia, com o
rascunho intacto. Depois do Enter o composer não fica vazio (o rascunho volta na hora): prova o
envio a marca sumir com o composer igual ao rascunho guardado; com guardado alheio, de conteúdo
desconhecido, a marca sumir sem o nosso texto no composer. Sem envio (`deferred`), o escritor
aperta Ctrl+S só com o composer vazio e a marca presente; com envio incerto, só espera a devolução
nativa. O desfecho (`returned`/`stashed`/`unverified`) vai no resultado da entrega (`draft`,
mantido no diário da fila) e, quando não é `returned`, num aviso do log; o texto, nunca. O envio
pelo plugin em modo `user` não passa pelo composer e não devolve o guardado (medido na prova
isolada: `plugin_accepted`, marca ainda presente), então com algo guardado o escritor usa o modo
`fill`. O Python (`_esvaziar_composer_claude`) continua apagando: é a reserva.

## Contas Codex adicionais têm origem própria

**No Linux, a herança por cópia foi trocada por [atalhos](#conta-codex-por-atalho-28122026)**: o "zero plugins" com atalho, abaixo, era do
CLI 0.153.4 e do cache inteiro.

(`app/codex_contas*.py`, 10/09/2026): a padrão usa
  o `CODEX_HOME` atual; cada secundária tem outro `CODEX_HOME` e herda seletivamente a configuração,
  recursos e plugins da padrão. O fluxo legado de login único — "Login do ChatGPT (Codex) é UM login pra três CLIs",
  hoje em `superado.md` — está superado para cadastro Codex: o novo login por conta usa o protocolo nativo do Codex e não
  propaga novas credenciais para Pi/OMP. OAuth/API key são apenas métodos (`auth_method`), nunca a
  chave da conta: a identidade é `credential_id=codex:<home canônica>` e a origem do rollout.
  Autenticação, histórico, sessões, caches e confiança ficam separados; hooks herdados podem ficar
  pendentes e nunca são aprovados automaticamente. Catálogo embutido é materializado dentro da
  secundária: no CLI 0.153.4, symlink do cache ou do catálogo da padrão resulta em zero plugins, e o
  catálogo reservado só instala quando está sob o `CODEX_HOME` atual. Plugins remotos instalados por
  padrão são reconhecidos pela identidade remota, mesmo quando o inventário chama o catálogo de
  `openai-curated` e o plugin usa `openai-curated-remote`. Sessão, Arquivo e retomada preservam a
  conta; não há exclusão, rotação, migração ou troca automática por cota.
  Prova real em Linux (10/09/2026): conta padrão Pro preservada e secundária Plus conectada pelo
  login nativo, com os e-mails omitidos desta documentação pública; 20/20 plugins mantiveram
  a mesma versão/estado,
  hooks aprovados somente após pedido explícito do usuário e turno mínimo em `gpt-5.6-luna`
  respondendo `OK`. O rollout nasceu em `~/.codex-google`, apareceu no Arquivo após fechar e foi
  retomado pela mesma conta. AVD e Windows continuam sem verificação.

  Abertura da adicional (12/09/2026): o log registrou 51s entre pedir a preparação e criar a
  sessão; numa abertura posterior foram 3s. Em 13/09, essa espera saiu do formulário: ele cria o
  pane e navega, enquanto `hangar-codex-tui` inicia/acompanha o preparo no terminal e só depois
  sobe o app-server e a TUI. O GET final do preparo grava a confiança da pasta no backend, depois
  que as escritas da sincronização terminaram. Preparo já em curso é compartilhado por todos os
  launchers daquela conta nos dois sentidos da corrida criação↔preparo. O teto é 180s, acima dos
  103s medidos para plugins; `error`, falha de chamada ou estouro impede a TUI de ler config
  possivelmente antiga e segura o pane até Enter, em vez de sumir com a sessão ou seguir por um
  callback descartado do backend.
  A conferência nativa dos plugins pode ser reutilizada por até 5min, com hashes de origem e
  destino e versão do CLI iguais. Falha, confiança pendente, relógio regressivo ou pedido manual
  forçado exigem nova conferência; avisos de credenciais excluídas continuam visíveis e não
  impedem o cache. Mudança nativa fora dos arquivos rastreados só aparece na próxima abertura
  depois do prazo, ou imediatamente ao reconciliar manualmente. A primeira conferência continua
  necessária; o cache não promete abertura imediata após o prazo.
  Após a alteração, duas preparações reais consecutivas da adicional levaram 2,55s e 0,51s,
  medidas do POST até `ready`, com consultas a cada 0,5s; não inclui a abertura da conversa.

  Abertura sem espera (08/10/2026): o cache de 5 min não valia na prática. A conta
  `jefferson-felizardo` ficava `partial` com `trust_pending: true` por avisos permanentes
  (`codex_account_plugin_origin_conflict` ×5, MCP com credencial excluída), e falha ou confiança
  pendente exigem nova conferência — então toda abertura esperava a reconciliação da padrão
  (etapa `principal`) e refazia a conferência nativa dos plugins. Numa abertura o pane estourou
  os 180s e a sessão não abriu. A espera saiu do lançador: a TUI sobe com a config que existe e o
  preparo termina no backend. O preparo grava com comparação do conteúdo anterior
  (`codex_arquivos.gravar`), então a escrita concorrente da TUI no `config.toml` vira
  `codex_account_changed_during_prepare` e a próxima abertura refaz, sem perder escrita calada.
  Na mesma investigação: sessão aberta na home lista o `~/.codex/hooks.json` como hook de
  projeto (19 hooks pendentes na pergunta da TUI); o lançador passa a aceitá-lo pelo caminho do
  arquivo, além das origens `user` e `plugin`.
  A espera tinha voltado em 29/10/2026 (`8a3ce81c1`) e saiu de novo em 02/12/2026.

## Integração do Codex sem espera (02/12/2026)

Decisão do dono: a abertura não espera, hook pessoal só vai ligado e a padrão vence na segunda conta.
Medido neste PC de 26/11 a 02/12: criar Codex sem terminal (`sessao.criar.fim`, 6 aberturas) teve
mediana de 8,9 s e máximo de 22,7 s; nas três aberturas com terminal com etapas, a conferência dos
catálogos levou 6,8, 20,0 e 20,0 s, e o preparo, 0,1 s. Uma conta adicional tinha
`hooks.json` de 29/10 chamando `scripts/codex-hook-allow.py`, que não existia mais: conta pronta nunca
se refazia. O filtro da importação não reconhecia `hangar-hooks`. Codex 0.172: `plugin marketplace
remove` apaga só a seção do `config.toml`; `[plugins]` e `plugins/cache` ficam, e o plugin ausente da
origem nova some do `plugin list`. A troca de versão do Codex continua na abertura, por escolha do dono.

## O primeiro preparo do Codex não segura a abertura (27/12/2026)

A decisão de 02/12 (a abertura não espera) valia só para conta com a marca `.hangar-prepared-v1`. Conta adicional recém-ligada
num PC Linux: a primeira abertura voltou 503 `codex_account_preparing` depois de 61,2 s, e a seguinte, 503
`codex_account_prepare_incomplete` em 25,6 s. Sem a marca, cada tentativa refazia o preparo e recusava de novo; como a conta era a
primeira na ordem do dono, o `codex` do terminal também caía nela. O motivo da falha não ia a log nenhum. No app, a mesma
espera apareceu como `HTTP 499`.

- **O login basta para o Codex rodar.** O preparo copia preferências, MCP, skills, hooks e plugins da padrão; faltar isso é aviso.
- **Custo aceito**: a primeira sessão de uma conta nova pode abrir sem os plugins e as skills.
- **Recusa que ficou**: conta que não existe ou não é do Hangar, conta em login, saída ou exclusão (`account_busy`), que
  ficaria sem dono debaixo da sessão, e a sessão isolada da bancada em conta sem a marca, que mediria sem plugins e skills
  sem dizer. Essa sai na abertura, com 409: recusada só na subida ao fundo, a bancada
  esperaria o prazo inteiro sem saber o motivo, e o 503 ela lê como "não sei se abriu".
- **Plugin que chega depois**: o app-server já aberto o enxerga. Num processo do codex-cli 0.177.4 com `CODEX_HOME` vazio, a
  segunda conversa listou as 3 skills e as 4 de plugin gravadas depois da primeira, igual a um processo novo.
- **Nova tentativa**: cada abertura pede o preparo que falta, e a manutenção ao fundo refaz o que falhou ou foi cortado; a conta
  que nunca foi pedida continua por conta da abertura.
- **Instruções do projeto**: a confiança da pasta e o `AGENTS.override.md` valem também na conta ainda não preparada, sem
  esperar o preparo.

## Em bypass, o Claude sem terminal não para num cartão de ferramenta (29/12/2026)

O comando que a CLI não confere, devolvido uma vez e repetido pelo agente, virava cartão, e a sessão em bypass ficava parada até
alguém ver. Agora ele é devolvido sempre. Medido em 29/12/2026 só no motor, com pedidos `can_use_tool` montados
(`bypass_returns_an_unchecked_command_every_time_and_never_asks_the_person`, em bypass e em plano com base em bypass): três
devoluções seguidas do mesmo comando, nenhum cartão, e da segunda em diante a mensagem que não manda reescrever de novo.

Sem prova: sessão real do Claude insistindo no comando. Não há limite de repetições; cada devolução deixa uma linha na conversa. A
mensagem não sugere gravar o comando num script, porque a CLI não confere o que está dentro dele e a trava do `rm` se perderia.

## Sugestão de plugins do Codex desligada (28/12/2026)

Com `features.tool_suggest` (padrão ligado no codex-cli 0.177.4), o Codex lê `cache/remote_plugin_catalog/*.json` antes de cada
pedido ao modelo, para oferecer plugin não instalado. Num PC Linux esse arquivo tem 341 MB e 25.280 plugins: no
`logs_2.sqlite` de 20 a 27/12, a etapa custou 0,95 s de mediana e 2,43 s de p90 (195 pedidos).

Medido com `CODEX_HOME` temporário, catálogo simulado de 336 MB, servidor local falso e `-c` alternado (5 rodadas, mediana),
do `turn/start` até o pedido chegar ao modelo:

| Turno | Sem a `-c` | Com `features.tool_suggest=false` |
|---|---|---|
| 1º | 654 ms | 38 ms |
| 2º | 868 ms | 41 ms |
| 3º | 717 ms | 29 ms |

- **O pedido ao modelo saiu do mesmo tamanho** (42 KB) nos dois casos.
- **O que se perde**: o Codex deixa de oferecer plugin que a conta não tem. Os instalados continuam.
- **Atualização**: a `-c` entra na chave do app-server compartilhado, então vale na sessão nova; a aberta segue no processo
  que sobreviveu até o Reiniciar ([motivo](#ambiente-da-área-de-trabalho-e-o-pool-do-codex-30122026)).
- **Quem quer a sugestão** tem a tabela `[tool_suggest]` ou escreve `tool_suggest = true` em `[features]` no `config.toml` da conta.

## Sobras da cópia entre contas Codex (28/12/2026)

Num PC Linux, 155 das 196 skills gerenciadas na conta adicional já não existiam na padrão. Um atalho quebrado em `hooks/`
gerava `codex_account_source_unreadable`, e qualquer pendência de leitura da origem desligava toda remoção.

- **Remoção com pendência na origem**: só o arquivo que `symlink_metadata` diz não existir na origem, fora de todo caminho
  citado nas pendências. O `hooks.json` retido segura `hooks/`, `.hangar-hooks/` e as skills que cita: script ausente sai com código 2, que o
  Codex lê como bloqueio. O TOML de agente retido segura tudo. O que está sob um atalho quebrado ou uma pasta sem permissão fica. A cópia anterior vai para
  `backups/`, como já ia.
- **Catálogo grande demais**: noutro PC Linux, 616 falhas em 25 dias eram do mesmo catálogo, `git clone marketplace source timed
  out after 30s`. O repositório tem 995 MB de `.git`, e o prazo é fixo no CLI 0.177.4. A falha também impedia a marca de
  sucesso dos outros catálogos. Só essa mensagem pausa, por 24 h: rede fora falha antes, no `git ls-remote`.
  A integração da padrão respeita a pausa, salvo no botão Reconciliar. Cada catálogo é conferido num comando próprio.
- **Sem registro**: a falha de hook do Codex só aparecia na conversa, e a rodada não gravava duração nem fim.

## Conta Codex por atalho (28/12/2026)

A herança por cópia relia e regravava a conta inteira a cada hora, e cada diferença entre as duas virava pendência: num PC Linux, 155
de 196 skills eram sobra, e cinco códigos de aviso apareciam na abertura. O dono decidiu uma configuração só para todas as contas.

Medido no codex-cli 0.177.4, em Linux e com `CODEX_HOME` temporário:

- **O que o Codex aceita em atalho**: `config.toml`, `hooks.json`, `hooks/`, `.tmp/marketplaces`, `plugins/cache/<catálogo>` e
  `skills/<nome>`. `config/batchWrite`, `plugin add` e `remove`, `marketplace add`, `upgrade` e `remove` pela adicional mantêm os atalhos e
  valem nas duas contas.
- **O que ele ignora**: atalho no `SKILL.md` ou na pasta de versão do plugin.
- **O que estraga a padrão**: com `plugins/cache` inteiro em atalho, a conta sem o plugin remoto apaga o da padrão. Por isso o atalho é por
  catálogo, sem os remotos.
- **Catálogo novo pela adicional** entra no `config.toml` comum, mas o cache nasce só nela. A passada seguinte o leva para a padrão,
  salvo com as contas em discos diferentes: aí ele fica só na adicional.
- **`openai-bundled`** só carrega com a origem igual, texto a texto, à pasta da própria conta: vai por `-c` na subida do app-server.
- **As chaves que seguram a cópia** valeriam para todas as contas: um `openai_base_url` levaria o login de uma ao servidor da outra. `forced_login_method` de outro método fez o `codex exec` apagar o
  `auth.json`. Chave que aparece depois da troca desfaz os atalhos, e a cópia volta.
- **`cli_auth_credentials_store = "file"` é escrito na padrão**: é o valor de quando a chave falta, e a versão anterior do Hangar recusa a
  conta sem ele.
- **`agents` fica na conta**: um plugin que instala os próprios agentes recusa a pasta e os arquivos dele em atalho, e avisava a cada
  abertura. O registro em `estado.json` guarda o hash de cada cópia: só ela segue a padrão e sai com ela.
- **Conversão com sessão abrindo**: a conta é conferida de novo depois de gravar a padrão, os arquivos trocam de uma vez, e a troca do
  `config.toml` divide a trava com a confiança de pasta da abertura (`links::CONFIG_WRITES`).
- **Confiança**: a pasta em que só a adicional confiava passa para o arquivo comum. A aprovação de hook continua por conta, porque a chave
  dela leva o caminho do `hooks.json`.

Conferido com a cópia de uma conta real em Linux, num ambiente fechado e com o codex-cli 0.180.0. Sem prova no Windows e no macOS.

## Catálogo Git lido da cópia local na subida do Codex (28/12/2026)

O app-server atualiza sozinho os catálogos Git ao subir. Num PC Linux, o de 995 MB passou dos 30 s fixos do CLI e o aviso `Codex
could not update marketplace` entrou na conversa a cada abertura. A pausa de 24 h segura só a conferência do Hangar.

Pelo código da `rust-v0.177.4` e em `CODEX_HOME` temporário:

- **O que não desliga**: `auto_update=false` clonou igual, e não achei variável de ambiente. `features.plugins=false` desliga,
  mas tira todos os plugins.
- **O que desliga**: `-c marketplaces.X.source_type="local"` com `-c marketplaces.X.source="<cópia em .tmp/marketplaces/X>"`.
  Nenhum comando git rodou, o plugin seguiu instalado e ativo, com a skill, e o `config.toml` não mudou.
- **As duas chaves juntas, e só com a cópia no lugar** (com o manifesto): uma só, ou pasta que não existe, some com o catálogo sem erro.
- **Só na conta com `.hangar-prepared-v1`**: sem ela a manutenção não passa, e o catálogo ficaria velho sem ninguém atualizar.
- **Onde entra**: no argv do app-server, com terminal pelo lançador. No comando do pane o psmux perde as aspas, e na chave do
  app-server compartilhado cada catálogo novo abriria outro processo da mesma conta.
- **Por que clonava sempre**: `plugin marketplace add` não grava `.codex-marketplace-install.json`, e sem ele a subida clona mesmo com
  a revisão igual. Só a atualização que termina grava.
- **Quem atualiza**: a manutenção ao fundo, com `codex plugin marketplace upgrade`, que lê o `config.toml` sem a `-c`. O catálogo
  que não cabe nos 30 s continua na versão baixada, com a falha só no log, uma vez por dia.
- **O que se perde**: em `/plugins` da TUI, atualizar ou remover um catálogo Git é recusado; `codex plugin marketplace …` num shell
  funciona. Máquina com `restrict_to_allowed_sources` só por URL Git deixa de ver o catálogo na sessão.

## Codex aberto antes do arquivo da conversa (28/12/2026)

O Codex sem terminal nasce com `rollout_path` vazio: o caminho só vem na resposta do `thread/start`, depois de o app-server subir.
Nesse vão `/history` e `/events` respondiam 404 `erro_sessao_inexistente`, e o celular para de tentar depois de um 404. Num PC Linux,
a criação respondeu 200, a mensagem entrou 0,3 s depois, os dois 404 vieram em mais 0,4 s, e a tela ficou no erro com o turno
rodando. O Pi, o omp, o Kimi e o Antigravity já abriam com histórico vazio e a conexão ligada; o Codex tinha ficado fora da lista.

- **Um critério só**: `Binding::awaits_transcript` vale para o histórico, a espiada (`peek`) e a conexão ao vivo.
- **O primeiro arquivo troca na hora**: sem ele não há conversa na tela que uma leitura solta apague. Troca de um arquivo por outro
  continua esperando a segunda leitura.

## Lista de plugins do Codex por catálogo (27/12/2026)

Na telemetria de 21 a 27/12/2026, `codex_integration_failed` somou 1.321 ocorrências em 26 máquinas. Reproduzido com o
codex-cli 0.177.4: com o cache do catálogo remoto vencido, `codex plugin list --json` levou 122,95 s e passou do prazo de
120 s; com `--marketplace`, de 0,07 a 0,1 s; sem filtro logo depois, 0,85 s. O tempo é do download do catálogo remoto
(cache de 331 MB), que o CLI só dispensa quando o filtro nomeia outro catálogo.

- **A união dá a mesma lista.** Em 14 catálogos configurados, a união trouxe 26 instalados e a lista inteira, 30, com os
  mesmos campos. Os 4 a mais são do próprio catálogo remoto (`openai-curated-remote`), que a sincronização não usa: ela só
  casa plugin com catálogo configurado da mesma origem.
- **Plugin de catálogo fora do `config.toml`**: a consulta filtrada responde lista vazia com saída 0.
- **Catálogo quebrado** (pasta sumida ou manifesto inválido): a lista inteira falha toda, com saída 1; com o filtro, só
  a consulta dele falha.
- **CLI antiga**: pelo código das versões, `--marketplace` já existe na 0.132 e `--json` só chega na 0.138, então a CLI que
  aceitava o comando de antes aceita o filtro.

## Skill gigante travava o servidor (27/12/2026)

Em 26/12/2026 o systemd encerrou um servidor de Linux que parou de avisar. O despejo de memória mostrou a única thread
do Tokio ocupada em `codex_setup/skills.rs`, comparando duas pastas da mesma skill com o conteúdo das duas em
`BTreeMap<String, Vec<u8>>`. A skill tinha 10 GB, 9,6 deles em `node_modules/.cache/webpack`, e as duas pastas eram
atalhos para a mesma: ~20 GB lidos numa máquina de 24 GB para comparar uma pasta com ela mesma. A assinatura da fase
também lia e resumia esses 10 GB a cada rodada, na mesma thread.

- **Comparação sem `node_modules`**: a dependência instalada vem da lista do pacote, que está entre os arquivos comparados;
  duas instalações da mesma skill diferem nela sem a skill ser outra.
- **Cópia com `node_modules`**: só acontece onde o sistema nega o atalho (Windows), e o script da skill copiada roda dali,
  então precisa das dependências. O `.cache` de dentro se refaz sozinho e fica de fora; o que uma versão anterior já
  copiou é apagado sem leitura nem backup, que em hexadecimal ocuparia o dobro.
- **Assinatura sem `node_modules`, só na fase de skills**: mudança só ali não refaz a sincronização. Na cópia, a
  dependência nova chega junto com a próxima mudança de um arquivo da skill. Comandos e agentes são copiados inteiros, e
  neles a pasta conta.
- **`block_in_place`, e não `spawn_blocking`**: a trava da conta é do futuro da rodada; cancelada no meio, a tarefa solta
  seguiria gravando depois de a trava ser devolvida.

## Herança Codex: catálogo sem origem no Windows (02/12/2026)

Conta adicional, Windows, Codex 0.173.0: toda abertura avisava dez
`codex_account_plugin_origin_conflict` sem conflito. O `codex plugin marketplace list --json` da
padrão trouxe `openai-bundled` e `openai-primary-runtime` só com `name` e `root`, enquanto o
`plugin list` trazia `marketplaceSource` com `\\?\`. A origem vazia virava conflito e os dez plugins
não eram herdados. No Linux os dois vieram com `marketplaceSource`. Na mesma conta, `sites` remoto
era 1.2.2-relay na padrão e 1.1.7 na adicional: a versão remota é servida por conta. Com a sessão
aberta, "Reconciliar agora" falhou por `codex_account_changed_during_prepare`.

No mesmo dia, o segundo "Enviar agora" de uma sessão Claude sem terminal levou 409
`queue_steer_not_delivered`: o primeiro cortou às 15:26:25 e a CLI só puxou as duas guardadas às
15:26:50, juntas; nesse intervalo o motor recusava por `steer_in_flight`.

## Kimi só com os provedores dele (24/11/2026)

O espelho gravava cada motor do Hangar (ex.: `astra` e `sol`, 40 modelos cada, pelo CLIProxy local)
no `config.toml` do Kimi, sem `max_context_size` quando o `/v1/models` do provedor não traz
`context_length`. O Kimi Code 2.7.3 abre a sessão com esse arquivo (a leitura tolera), e o
`kimi doctor` diz "OK" (valida por outro caminho), mas toda gravação de configuração relê com o esquema
estrito e recusa: `kimi login` falhava com `Cannot change settings while … config.toml is invalid`, cuja
causa escondida era `Model "astra/gpt-5.6-terra" must define a positive max_context_size`. Os motores
também enchiam o seletor de modelos do Kimi com modelos que não são dele. Decisão do usuário: o Kimi
fica só com os provedores dele. O espelho leva motores ao Pi e ao Codex; a subida e o
`DELETE /api/credenciais/kimi/{nome}` tiram os blocos antigos.

Tirados os motores, o login ainda recusava: o Hangar instalava um hook `TurnStarted`, e o Kimi Code
2.7.3 só aceita `PreToolUse`, `PostToolUse`, `PostToolUseFailure`, `PermissionRequest`,
`PermissionResult`, `UserPromptSubmit`, `Stop`, `StopFailure`, `Interrupt`, `SessionStart`,
`SessionEnd`, `SubagentStart`, `SubagentStop`, `PreCompact`, `PostCompact` e `Notification`. O evento
nunca disparava (o `UserPromptSubmit` já marca "trabalhando"); saiu da lista instalada, e o reparo da
subida tira a entrada antiga com o comentário do Hangar acima dela.

## Painel de saúde dos harnesses

(`app/harness_saude.py` + `harness_api.py` +
  `components/settings/HarnessSettings.svelte`, aba "Harnesses" em Configurações → Servidor): uma
  linha por CLI com o que o app instalou nele (hooks do Claude, contas, login do ChatGPT, extensões
  do Pi/omp, ponte de skills, statusline do Kimi) e um botão por item que **reusa o instalador que já
  existe** (`hook_installer.ensure_*`, `skill_bridge.rebuild`, `contas.reconciliar`,
  `oauth_codex.propagar`, o symlink das `scripts/pi/*.ts`). A checagem é só leitura; o texto vai como
  `codigo`+`params` e o front traduz (`harness_<codigo>`). O item **Credenciais** cruza o store de
  cada CLI (auth.json+models.json do Pi, `auth_credentials` do omp,
  `model_providers`+login do Codex; o Kimi não entra, ver [Kimi só com os provedores dele](#kimi-só-com-os-provedores-dele-24112026)) com o que o app conhece (engines.json + cofre OAuth), no nome
  que AQUELE harness usa (`provedor_embutido_do_pi` pra Pi/omp, o nome do motor pros outros);
  o card Codex tem uma seção própria de integração nativa e não oferece a ponte antiga de skills.
  "Sincronizar" reusa o `agentes_sync` e, no omp, grava a chave no mesmo SQLite do login. O Codex
  continua guardando só o nome da variável, e o resultado diz qual exportar. `instalado` é "binário no PATH OU pasta de
  config existe" porque o backend roda como serviço com PATH curto — só o binário dava "Kimi não
  instalado" com o `~/.kimi-code` cheio.

## Runtime por conta não vira atalho

(`contas._RUNTIME_DA_CONTA` do Python na época, 04/09/2026): `telemetry/`,
  `feedback/`, `image-cache/`, `.last-update-result.json` (o Claude Code regrava por config dir com
  tmp+rename, que troca o symlink por arquivo real) e `.hangar-models.json` (cache do picker, por
  config dir). Ligados, cada `--prep` achava a "deriva" de novo, gavetava e disparava o toast
  "CONTA" — a gaveta desta máquina chegou a `telemetry.3`. A reconciliação desfaz o atalho antigo
  desses nomes, senão a conta seguia gravando o runtime dela dentro do `~/.claude`.
  Depois entraram `sessions/` (08/10) e, em 24/10, `.claude.json.lock` (pasta de trava do CLI) e
  `mcp-needs-auth-cache.json` (cache do CLI por conta): no uso real o primeiro foi para a gaveta e
  o segundo subiu para o `~/.claude`. A lista hoje é `ACCOUNT_RUNTIME` em
  `crates/hangar-accounts-service/src/accounts/claude_config.rs` (a reconciliação é do Rust desde 24/10).

## Statusline por sidecar, não pelo pane

(`app/statusline.py` + a barra do Claude, hoje em `crates/hangar-claude-statusline`,
  + `scripts/pi/rich-status-line.ts` + `~/.kimi-code/statusline.js`): a linha que o app mostra
  (modelo, contexto, ⚡5h/📅7d, custo)
  **não** sai do transcript — quem a calcula é o agente, e o app só via o texto **já renderizado no
  terminal**, cortado na largura da janela. Medido 2026-07-30 num pane de 99 colunas: o Pi chama
  `truncateToWidth` e a linha morre em `cache…` (somem contexto, cota e custo); o Claude quebra em
  várias linhas, mas quando a quebra cai em cima do par de contexto ele vira `💬 769k/238 770k…`.
  Nos dois casos o painel dizia "medição indisponível" **por causa do tamanho do terminal**.
  Contrato: quem RENDERIZA publica a linha inteira (sem ANSI) em
  `<config>/.hangar-status/<stem>.json` = `{"line", "ts"}` — mesma chave dos outros
  marcadores (o stem do `.jsonl`) — e `statusline.read()` a prefere ao pane, caindo nele quando não
  há sidecar (sessão sem instrumentação **nunca** pode ficar sem linha nenhuma). Três detalhes que
  já custaram bug: (1) o tmp do `tmp+rename` leva o **pid**, porque o script do Claude roda a cada
  render e duas invocações da mesma sessão se sobrepõem (nome fixo → `rename` promovendo bytes
  entrelaçados, o mesmo furo que `hangar_panel_common.py` já corrigiu); (2) `read()` exige **dict** —
  JSON válido do tipo errado (`null`, lista) não levanta `ValueError` e o `.get()` derrubava a
  resolução de estado de TODAS as sessões em `list_with_state`; (3) o publicador do Pi vive na
  extensão porque a linha completa só existe dentro do processo dele — logo, **sessão Pi já aberta
  só passa a publicar depois de `/reload`** (o Pi carrega extensão na largada), enquanto o lado
  Claude vale na hora, por ser script executado a cada render. O publicador do **Kimi Code**
  (`~/.kimi-code/statusline.js`, fora do repo porque o `tui.toml` aponta pra lá) segue o lado
  Claude: script a cada render, sidecar em `~/.claude/.hangar-status/<sessionId>.json` —
  a chave é o `sessionId` do stdin, o mesmo que `session_key()` extrai do `wire.jsonl`. A linha
  dele replica os marcadores do Claude (`🤖 K3 (high✦)`, `📁 dir [branch*]`, `⚡5h`, `📅7d`,
  `🕐 HH:MM ⏱`) com duas diferenças de formato: o contexto vem como par **rotulado e sozinho**
  (`💬 ctx 480k/1M` — o stdin do Kimi não traz in/out do turno, então a regra dos "≥2 pares" do
  parser/`sse._status_sig` tem exceção pro rótulo `ctx`, a mesma do Pi) e **não há 💵** (Kimi é
  assinatura de valor fixo, mesmo motivo do Claude em motor). O ⏱ dele é a idade do
  `wire.jsonl` (birthtime), não duração de API como no Claude.

## Estado da sessão Claude pelo registro nativo (14/09/2026)

O Claude Code 2.1.271 publica, sem flag e por conta própria, um registro por processo vivo em
`<config>/sessions/<pid>.json` (`pid`, `sessionId`, `cwd`, `name`, `status`, `statusUpdatedAt`,
`messagingSocketPath`), apagado na saída normal. É a infraestrutura do `ListAgents`/`SendMessage`
entre sessões locais; as contas (`~/.claude-<nome>/sessions`) são symlink pro principal. O
`status` é a TUI dizendo o próprio estado: `busy` = turno rodando ou subagente delegado;
`waiting` = pedido de permissão, AskUserQuestion, recado de par segurado ou diálogo aberto
(`/model`, `/config`); `idle` = o resto. Medido numa sessão descartável em modo `default`:

| situação | registro | marcador do hook |
|---|---|---|
| pedido de permissão do Bash | `waiting` em 3,0 s | `working` (Notification ainda não tinha vindo) |
| Esc no pedido de permissão | `idle` na hora | `working` preso (Esc não dispara Stop) |
| AskUserQuestion na tela | `waiting` | `awaiting_input` |
| turno escrevendo | `busy` | `working` |
| `/model` aberto | `waiting` | nada |
| `kill-session` | arquivo removido | fica |

Contrato em `hook_state.py`: o registro vence o marcador enquanto `pid_vivo(pid)`; sem arquivo,
pid morto ou status desconhecido, vale o marcador e depois o pane, como antes. `waiting` vira
`awaiting_input`, e o pane continua dono da pergunta e das opções (a lista raspa quem está
`awaiting`) e do rebaixamento quando não há menu (`demote_awaiting`, só em memória — o arquivo é
do Claude e nunca é escrito por nós). No Rust (parte 4, Task 2) o rebaixamento que a lista decide
vale também num mapa da própria ponte (`state/demote.rs`), lido pela lista e pelo `Monitor` e
desfeito quando o `statusUpdatedAt` do registro muda; o aviso ao Python continua. Marcador de hook não gera transição enquanto o registro
manda pela mesma sessão, senão o drain e o push disparariam duas vezes pelo mesmo evento.

Em 19/09/2026, a reprodução com registro `idle` seguido de JSON parcial, status desconhecido
ou arquivo ausente mostrou que o cache anterior continuava vencendo o marcador `working`.
A leitura inválida agora remove essa entrada e notifica a mudança para o fallback; o próximo
registro válido volta a ser usado. Os testes cobrem também essa recuperação.

Na mesma investigação, o encerramento Windows passou a rodar fora do event loop nas rotas
assíncronas de Claude/Codex sem terminal. Falha do `taskkill` ou PID ainda vivo impede abrir o
substituto; a recarga mantém a sessão em memória e o encerramento/troca restaura seu sidecar.

O socket de mensagens (`/run/user/<uid>/cc-socks/<pid>.sock`, JSON por linha, `auth` com o
`peerToken` de `sessions/<pid>.<sha>.key`) foi medido no mesmo dia e ficou de fora: embrulha tudo
como "mensagem de outra sessão" (`isMeta`, origem `peer`), não roda comando de barra e é o mesmo
canal que o `SendMessage` nativo já usa.

Os function hooks também tinham ficado de fora nesse dia (API em acesso antecipado). Em 18/09/2026
entraram como caminho OPCIONAL por cima do tmux — ver a entrada seguinte; a decisão antiga está em
[superado.md](superado.md#function-hooks-fora-do-hangar). O interruptor é o mesmo
`claude_function_hooks` da tela de Harnesses
([plataforma.md](plataforma.md#function-hooks-configuração-do-servidor-e-por-isso-o-relançamento-relê)):
ligado, a sessão nova recebe a variável E o plugin `plugins/hangar`.

## Function hooks: o plugin `plugins/hangar` é um plus por cima do tmux (18/09/2026)

Claude Code 2.1.277, `CLAUDE_CODE_ENABLE_FUNCTION_HOOKS=1`, plugin carregado por `--plugin-dir`.
O contrato vem de `/plugin-types` (gerado por versão); o que está aqui é só o que foi MEDIDO e o
contrato não diz. Ponte: `app/plugin_bridge.py`, rotas `/api/plugin/*`, credencial = HMAC por
sessão (o bearer do app nunca entra no pane). Fallback é por AUSÊNCIA: sem long-poll vivo da
sessão, tudo segue pela tecla; interruptor desligado ou CLI sem `--plugin-dir` (sonda `claude
--help`, cache de 10 min) não põe env nem flag, e o comportamento é byte a byte o de antes.

**Regras do engine que o validador impõe** (`claude plugin validate`): um módulo por plugin
(`hooks.json` recusa o segundo), dois arquivos não hookam o mesmo evento sem matcher, e `$` não
atravessa `import` — cada arquivo lê o ambiente e chama `$.http.fetch` sozinho.

| peça | o que foi medido |
|---|---|
| envio (`input.ts`) | `$.prompt.submit` embrulha a mensagem numa moldura em inglês que nenhum hook tira (`next() passed an argument with an origin other than the engine set`). `$.prompt.fill` + UM Enter por tmux não tem moldura: 0,058 s numa linha e 0,120 s em 2 KB, contra 0,401 s e 0,680 s do `send-keys`. O Enter só sai com o rascunho confirmado, e a entrega só vale com o composer vazio depois (`_submeteu`); qualquer falha limpa o composer e devolve para a tecla |
| long-poll | 25 s segurados não gastam o orçamento de 10 s do hook: o relógio para enquanto um `$` ou o `next(e)` está em voo. `$.clock.sleep` é o único que gasta |
| token | sorteado em memória, todo restart do backend deixava a sessão viva em 403 para sempre. É HMAC do segredo do servidor + nome: refaz igual |
| `AskUserQuestion` (`ask.ts`) | hook de `tool.call`; os argumentos vêm direto em `e` (`e.questions`), não em `e.input`. `next(e)` abre o diálogo do terminal e corre contra o app: devolver `{ result: { questions, answers } }` antes fecha o diálogo. Resposta pelo app em 16 ms, inclusive com o painel de terminal aberto (onde a tecla responde 409). O resultado gravado tem a mesma forma do respondido no terminal. Backend reiniciado no meio: o hook volta a bater e a pergunta segue respondível |
| hook que lança | o engine pula o hook, escreve uma linha (`hangar: tool.call hook skipped: threw …`) e o diálogo abre normal |
| `classic.*` | Notification e PermissionRequest NÃO são entregues a plugin de `--plugin-dir` (2.1.291). Registrar não dá erro; o hook só nunca roda. O Stop chega desde então: em 2.1.337 (06/12/2026, `claude -p` com `--plugin-dir`) o `classic.Stop` rodou e o `block` dele voltou ao modelo, que respondeu ao texto. `classic.PreToolUse` chega (2.1.291), mas com o envelope do `tool.call` (`tool`, argumentos, `tool_use_id`), sem os campos do hook clássico. Fim de turno é `turn.complete` (traz `reason`: answer/aborted/refusal/error) |
| permissão (`perm.ts`) | só `tool.check` alcança o pedido, e ele roda ANTES do diálogo: enquanto o hook segura o `ask`, o terminal não mostra nada (12 s segurados = 12 s sem diálogo). Aprovar pelo app: 8–11 ms, sem tecla. Por isso o backend só manda segurar com SSE do app aberto E nenhum cliente tmux preso, reperguntado a cada 5 s: prender um terminal no meio devolveu o diálogo a ele em 4 s, e o card do app trocou sozinho para o menu real. `AskUserQuestion`, `ExitPlanMode` e `EnterPlanMode` ficam FORA: o `ask` deles é o próprio diálogo, e segurá-lo escondeu a pergunta do terminal e do `ask.ts` (a resposta do app esperou 5 s por um aviso que não vinha). Modo auto (06/10/2026, Claude Code 2.1.291): o `next(e)` do `tool.check` devolve `ask` ("This command requires approval") também no modo auto, porque o classificador só decide DEPOIS do hook. Solto, o comando rodou sem diálogo em ~1 s; segurado, virou cartão "Escolha uma opção" no app para um subagente em background, sem nada no terminal, até alguém clicar. O plugin não enxerga o modo atual: o `classic.PreToolUse` traz só o envelope do `tool.call` (sem `permission_mode`) e o `permissionMode` do `$.config.list()` é o padrão das configurações ("default" com a sessão em auto). Por isso quem decide é o backend, pelo rodapé do pane (`permission_mode.ler_modo`) |
| estado (`state.ts`) | aviso do plugin ACORDA o `StateMonitor`: `awaiting_input` em 90 ms (o pane viu o menu 0,9 s depois), `dead` 41 ms depois do `kill-session`. `session.end` não dispara em `kill -9` e dispara em `/clear`, então quem declara a morte continua sendo o tmux. A âncora `working`/`idle` do plugin NÃO chega à tela: o marcador de hook logo abaixo dela vence — e o registro nativo (entrada anterior) já cobre esse estado |
| sugestão (`suggest.ts`) | `prompt.suggest` com `origin.kind = suggestion` traz a frase cinza do composer. Não vem todo turno (só quando o modelo consegue inferir o próximo pedido) e não há evento de descarte: quem apaga é o começo do turno seguinte |
| steer | o marcador real é `ctrl+x ctrl+s to send now`. No Claude o acorde INTERROMPE o turno em curso (`Interrupted · What should Claude do instead?`, o comando rodando morre); no Kimi o `ctrl-s` injeta sem parar nada |

O `capture-pane` a 0,75 s não foi reduzido: menu de permissão fora da regra acima, `/model`,
diálogo de confiança e morte continuam sendo do pane.

**A ponte só atende a conversa que o Hangar acompanha (01/10/2026).** `/whoami` e `/pull` recebem
`session_id` (`$.session.id()`, relido a cada poll) e só aceitam quando ele é igual ao uuid do
transcript que o `registry.resolve_tracked` dá como certo (`tracked=True`); diferente, desconhecido
ou ausente → `/whoami` responde `{"sessao": None}` e `/pull` responde 409, que o plugin trata como
perder o dono (larga a ponte, tenta de novo em 30 s). A regra real: a entrega pelo plugin vai para a
conversa que o Hangar está acompanhando na sessão (a mesma do chat e das teclas); um segundo `claude`
que não é essa conversa é recusado. Por quê: pane, ambiente herdado e pid do psmux
valem para QUALQUER `claude` aberto na sessão — um split herda `HANGAR_PLUGIN_*` do tmux — e, sem o
dono batendo (backend reiniciado), o segundo processo tomava a fila. Não é "o primeiro `claude`
sempre ganha": `tracked_session_id` segue `tmux.pane_pid` → `agentpane.resolve_target`, que prefere
o pane do agente ATIVO. Medido em `cx-uuid2`: split DESTACADO (`-d`) rodando `claude` + backend
reiniciado → o split recebeu 409 e a mensagem entrou no original pelo plugin; split ATIVO com
`claude` digitado pelo wrapper (`--session-id` próprio) → o `RESOLVE` trocou para a conversa do split
em ~3 s, o original passou a receber 409, a mensagem do `/input` entrou no split pelo plugin e o
`/history` mostrou essa mesma conversa — chat, teclas e plugin concordam. Antes, com `cx-uuid`: o
split recebeu 409 `uuid-diferente`, a mensagem foi para o original pelo plugin; depois
do `/clear` o Claude grava o jsonl novo na hora, o marcador do `state_hook` virou o vínculo em ~1 s e
a mensagem seguinte entrou uma vez só na conversa nova, ainda pelo plugin. Plugin antigo (sem
`session_id`) fica na tecla até a sessão reabrir. No Windows não há marcador (`/proc`): o vínculo é o
`--session-id` do cmdline e, depois de um `/clear`, o jsonl mais novo da pasta — com outra sessão no
mesmo cwd ele não segue o `/clear`, e aquela sessão fica na tecla até reabrir. O cwd dessa busca
sai do pane do agente (o mesmo do `list()`), não do pane ativo. `/whoami` com `{"sessao": None}`
é repetido em 2, 10 e 30 s e para: o marcador do `state_hook` pode chegar depois da largada.

### Recusa explícita da entrada pelo plugin

Em 15/10/2026, no Claude Code 2.1.300, mensagens enviadas pelo app recebiam
`plugin_accepted` e eram marcadas como consumidas sem aparecer no transcript. Uma mensagem
digitada diretamente no terminal voltava a iniciar o turno. Houve também três entradas
anteriores encerradas com `delivery_given_up`.

A implementação de `prompt.submit` do CLI devolve `{drop: ...}` quando a sessão foi interrompida
e ainda não recebeu nova entrada humana. Outro hook também pode descartar o prompt da mesma
forma. O plugin do Hangar aguardava a promessa, ignorava seu resultado e respondia `ok: true`.
Isso convertia uma recusa explícita em aceite, bloqueando o caminho alternativo do escritor.
Os registros dos episódios não guardavam o resultado do engine; o motivo exato de cada recusa
histórica não pôde ser recuperado. O recibo novo leva `dropped: true` só para a recusa explícita:
`ok: false` sozinho continua incerto, pois uma exceção pode acontecer depois do envio.

A prova de regressão usa `prompt.submit` e observa o recibo HTTP `submitted`: os retornos com
`drop` precisam produzir `ok: false` e `dropped: true`; o retorno com texto continua produzindo
`ok: true`. A rota HTTP real `/submitted` converte apenas o descarte explícito para `NotWritten`;
recibos antigos ou de exceção continuam `Unknown`.
A costura Rust usa `TerminalDriver::prompt` com `PluginReply::NotWritten` e confere uma única
escrita do texto seguida de um único Enter. Essa prova não depende do motivo da recusa do CLI.
Na prova com o CLI real em tmux isolado e um hook descartando a entrada, a versão anterior
respondeu `ok: true`. A corrigida respondeu `ok: false`, e o envio seguinte por texto e Enter
gravou a mensagem uma única vez no transcript. Não foi necessário outro prompt humano.

### Mods no 2.1.287 medidos (01/10/2026)

Claude Code 2.1.287 (G), mod descartável `hangar-exp` (hooks `session.start`, `turn.start`,
`turn.step`, `turn.complete`, `classic.Notification`) avisando um ouvinte local; sessão de teste
com terminal criada por `hangar-send --new`, conta `~/.claude-200-01`, que já nasce com
`--plugin-dir plugins/hangar` (outro nome, convive sem conflito).

| | o que foi medido |
|---|---|
| A — pasta de skills | link `~/.claude/skills/hangar-exp` → `claude plugin list` mostra `hangar-exp@skills-dir`, `Scope: user`, `Status: ✔ loaded`. Na sessão o mod rodou de verdade: `session.start` chegou do pane `%15` sem flag nenhuma para ele |
| B — pasta de skills + `--plugin-dir` do mesmo nome | carrega UM só: `hangar-exp@inline` `✔ loaded`, e a cópia da pasta de skills sai com erro registrado — `✘ Not loaded — the name "hangar-exp" is already taken by a session-only plugin (--plugin-dir / --plugin-url), which takes precedence`. No `--json` ela vem com `enabled: false` e `errors: [...]` (`generic-error`). Não há carga dupla. O erro só foi visto no `plugin list`/`--json`; não foi conferido se aparece no terminal de uma sessão interativa |
| B2 — outra conta | `CLAUDE_CONFIG_DIR=~/.claude-claude-200-2` também lista `hangar-exp@skills-dir` `✔ loaded` (path `~/.claude-claude-200-2/skills/hangar-exp`): a `skills` das contas é link para `~/.claude/skills` |
| C1 — `submit({asUser})` parado | a promessa resolve em 0,63 s, logo depois dos hooks de `UserPromptSubmit`, antes do `turn.start`. No jsonl é `type: "user"` comum, sem `isMeta` e sem moldura: `"message":{"role":"user","content":"EXP-PARADO: responda só OK"},"origin":{"kind":"plugin","name":"hangar-exp","asUser":true},"promptSource":"system","turnOrigin":"system","queuePriority":"later"`. O digitado vem `"origin":{"kind":"human"},"promptSource":"typed"`. O terminal mostra `› Prompt from the hangar-exp plugin` acima do texto; o `/history` do Hangar mostra a bolha de usuário normal |
| C2 — `submit({asUser})` com turno rodando | entra na fila na hora (`queue-operation enqueue` às 21:42:41,822 UTC) mas a promessa só resolve 10,07 s depois, quando o turno em curso acabou e o texto abriu o PRÓPRIO turno: fim do turno 2 (marcador `idle`) 21:42:50,577 → entrada `user` 51,122 → promessa 51,887 → `turn.start` 51,927. Não injeta no meio do turno |
| C3 — hooks de configuração | `UserPromptSubmit` dispara para o texto do mod (anexo `hook_additional_context` de `UserPromptSubmit` logo após as duas entradas `user` do mod) e o marcador do `state_hook` vai a `working` (21:42:51,250, 0,67 s depois do `idle` do turno anterior) |
| D — `classic.Notification` | não chega a plugin carregado pela pasta de skills: o `Notification` dos settings disparou (marcador `awaiting_input` 60,3 s após o `idle`) e o hook do mod não rodou em 182 s parado. Mesmo resultado do `--plugin-dir` em 18/09 |
| E — primeiro texto × sidecar de prévia | `turn.step` vê o primeiro trecho de texto antes da primeira escrita de `.hangar-preview/<uuid>.json`: +112 ms, +131 ms e +39 ms nos três turnos medidos |
| F — `$.session.usage()` no `turn.complete` | `{startedAt, context:{tokens,window,percent}, rateLimits:[{kind:"five_hour"/"seven_day", percentUsed, resetsAt}], cost:{usd}}`. Bate com o sidecar da statusline do mesmo instante (`84918` tokens × `85k`; `0,887` × `$0.89`; 5h 84 %, 7d 74 % iguais). Não traz modelo nem esforço; o sidecar traz (`model`, `effort`) |

Fora do mod: pelo `/input` do app, `!echo oi` chegou ao modelo como texto (`promptSource:"typed"`,
o modelo rodou o Bash sozinho), não como modo bash; e `@README.md resuma…` enviado com o turno
rodando foi absorvido nele (`queue-operation remove`, `reason: absorbed_mid_turn`).

### Faixa dos mods: ordem na cadeia medida (03/10/2026)

Claude Code 2.1.289 (Linux) e 2.1.288 (Windows), mod descartável que hooka `ui.render`
`{ component: 'AbovePrompt' }`, grava o que `await next(e)` devolve e devolve igual; ao lado, o
mod de progresso do pmedico, que responde a faixa com a própria árvore e NÃO chama `next`
enquanto tem barra.

| | o que foi medido |
|---|---|
| sonda por `--plugin-dir`, pmedico do marketplace | a sonda recebeu a árvore inteira da barra (`Box`/`Text`/`Raster`, `surface: "terminal"`, `bodyColumns` = largura do pane): ela fica por fora |
| sonda pela pasta de skills, pmedico do marketplace | só `{"type":"engine"}` antes da barra; com a barra, o hook nem roda: a pasta de skills fica por dentro do marketplace |
| plugin do Hangar pela pasta de skills, pmedico por `CLAUDE_CODE_PLUGIN_DIRS` | o backend recebeu só `above: null`: carga de sessão fica por fora da pasta de skills |
| frequência | o hook roda a cada redesenho; com relógio na faixa, uma vez por segundo (36 vezes em ~30 s). O `ui.ts` junta os quadros em 500 ms e só envia quando a árvore muda |

A API não tem prioridade nem ordem configurável (`Tier`: `prepend`, `user`, `append`, `builtin`,
`core`; dentro de `user`, a ordem de carga). Por isso a sessão do Hangar leva `--plugin-dir`
sempre: o par com a pasta de skills já estava medido (B acima), carrega um só e sem carga dupla.

**Sessão aberta pelo terminal (04/10/2026, Claude Code 2.1.289, Linux).** O wrapper do shell
não passava `--plugin-dir`, e a sessão aberta digitando `claude` caía no caso da pasta de
skills. Medido com duas sessões vivas na mesma máquina, as duas com a barra de progresso de um
plugin do marketplace desenhada no pane: a criada pelo app (com `--plugin-dir`) tinha a árvore da barra no
`plugin_ui` do SSE; a aberta pelo wrapper tinha `above: null`. Com o wrapper lendo
`~/.hangar/plugin-dir`, uma sessão aberta por ele fora do tmux nasceu com a flag e o
`plugin_ui` trouxe a barra. O wrapper não sabe onde o repositório mora e não sonda o CLI: quem
grava o arquivo é o backend, na subida e quando o interruptor dos mods muda, e o apaga quando
`raizes_dos_plugins()` volta vazia (flag desconhecida mata a sessão ao nascer). Modo `-p` fica
sem a flag.

**Pane baixo corta a faixa no próprio terminal.** Quem corta é o Claude Code, pela altura do
pane. Medido na mesma sessão, com 150 colunas e a barra de três linhas: com 16 linhas sobra a
primeira e `↓ 2 more`; com 12, nenhuma. O painel de terminal do app é um `tmux attach` na mesma
sessão, então painel baixo cai nesse corte. Não tem relação com `--plugin-dir`.

Sem terminal o caminho é outro e não depende de ordem: o backend entra como superfície remota
(`control_request` `ui_attach`, depois `ui_render` do `AbovePrompt`) e o CLI avisa a mudança
com `system`/`ui_invalidate`. Medido num `claude -p` stream-json: a resposta traz a árvore da
superfície pedida (`desktop`/`mobile`: a barra vem como `Svg`, não `Raster`).

Feito na fase 2 dos mods, toda no `hangar-server`: a sessão Claude sem terminal atendida pelo Rust
liga a superfície `desktop` depois do `initialize` (ou ao religar ao cano), com `client_id`
`hangar`, viewport 120x40 em tela cheia e `answers: ["ui_copy"]`. Os pedidos `ui_*` saem fora do
diário da fila e por um canal próprio e pequeno, que dá prioridade à conversa: uma rajada de
efêmeros não atrasa mensagem nem permissão, e o efêmero que não cabe é descartado, porque a
superfície tem prazo e se refaz. O `plugin_ui` sai pelo hub dos aparelhos com `shown_id`,
`columns` (o `bodyColumns` de cada lugar) e `source: "surface"`, e o do Python é ignorado nessas
sessões. Clique, troca de aba e digitação vão por `ui_press`, `ui_pane_show` e `ui_input`, com uma
nova tentativa quando o `handle` vence; aviso e cópia chegam pelo canal (`ui_toast`, `ui_copy`), e
a cópia só volta ao aparelho de quem clicou quando vem do mod do botão.

Prazos: cada pedido de app (press, show, close, input e o redesenho que ele dispara) tem 3 s, o
pior caminho soma 6 s e o teto no ator é 7 s; a rota do servidor mede desde a entrada e trabalha
com 7,5 s, abaixo do corte de 8 s dos apps. O prazo da rota vai junto com o pedido até a
superfície (o do ator é o menor entre ele e os 7 s): a espera pela vez da sessão e a guarda já
gastaram parte dele. O ator descarta, sem executar, o pedido que venceu na caixa, e a superfície
só manda `ui_press`, `ui_input`, `ui_pane_show` ou `ui_close`, inclusive na nova tentativa depois
de um redesenho, quando ainda restam os 3 s do prazo do pedido; com menos, responde
`erro_mod_clique_sem_resposta` sem chamar o mod. Assim a ação não sai depois de a rota ter
desistido. O que fica é o mod lento: um `onPress` que leva mais que os 3 s responde sem resposta
com o clique já rodando. Os desenhos de fundo continuam com 10 s.

O `plugin_ui` leva a vista inteira dos mods (a árvore grande da vitrine tem ~398 KB) e, no hub dos
aparelhos, vale só o mais novo, em todas as sessões, com e sem terminal: o canal do hub leva um
marcador de versão, e cada conexão lê a vista do retrato só quando pode escrever, como o
`band_pump` do Python. Aparelho lento pula as vistas intermediárias em vez de guardá-las (antes,
até 1024 quadros por hub e 64 por conexão); os outros eventos seguem todos, na ordem, e a faixa
sai no lugar do último marcador dela. O evento e o formato que os apps recebem não mudaram.

Desde a issue #71 o aparelho que já tem a vista anterior recebe só o que mudou: o app anuncia
`ui_delta=1` no `/events`, o hub guarda, junto com a vista atual, a diferença dela para a anterior
(`plugin_ui_delta`: o mesmo objeto, sem `above` quando a faixa não mudou e com o painel igual
reduzido a `{id, same: true}`), e cada conexão sabe a versão que entregou. Diferença só sai a quem
tem exatamente a versão anterior; quem pulou uma vista, acabou de entrar (o retrato leva a vista
inteira), voltou de um `reset` ou não anunciou recebe a vista inteira. A faixa de 1 Hz com um painel
de ~400 KB aberto passa a custar só a faixa por segundo. A versão por aparelho, e não um `rev` por
parte, porque o hub já numera as vistas e é ele quem sabe o que cada conexão recebeu. O `/events`
do Python (processo sem Rust, convidado) segue mandando a vista inteira, e os apps aceitam as duas.

O `claude -p` sobe com o plugin do Hangar (`--plugin-dir`) e as variáveis da ponte
(`HANGAR_PLUGIN_URL`, `HANGAR_PLUGIN_TOKEN`), exceção explícita à regra de não acrescentar nada ao
Python (S7, no lançador do `adapter.py`): a URL que um mod abre num clique do app (`xdg-open`) vai
ao aparelho de quem clicou pelo `press-start` e pelo `opened`, que o Rust atende; nesse processo o
aviso e a cópia não passam pela ponte, para não chegarem em dobro. Com os mods desligados, o
filho nunca herda `HANGAR_PLUGIN_*` do ambiente do backend.

### Ponte local com bind específico (issue #80)

A URL da ponte, no ambiente da sessão e no arquivo de descoberta, é
`http://127.0.0.1:<porta pública>/api/plugin`. O bind público em um endereço específico não
atende esse destino. Trocar a URL pelo endereço de rede também não basta: `whoami` e
`submitted` exigem origem loopback, e processos vivos conservam o ambiente de lançamento.

No modo Rust, `plugin_listener` confere o endereço e a porta efetivos do listener público e,
quando necessário, abre `127.0.0.1` na mesma porta. `0.0.0.0` e `127.0.0.1` já cobrem o destino;
outros IPv4, inclusive outro endereço do bloco loopback, não. Em IPv6, `IPV6_V6ONLY` vem do
socket real: wildcard dual stack não ganha outro bind; v6-only e endereços específicos precisam
garantir também o IPv4 anunciado. Não se altera essa opção do socket público.

Essa entrada local só monta as rotas da ponte, compartilhadas com a entrada pública. Os
handlers Rust usam o mesmo estado e as rotas ainda atendidas pelo Python seguem ao mesmo
upstream, preservando corpo, método e origem. Token da sessão e chave de descoberta continuam
obrigatórios; loopback não concede identidade de dono e o segredo interno não passa pelo proxy.
Outros caminhos recebem 404, sem expor a API inteira nem as pontes privadas.

Os binds terminam antes da saúde pública. Conflito de porta impede a partida, em vez de trocar a
porta contratada ou aceitar outro processo como substituto. O serviço adicional participa da
mesma seleção de serviço e parada; fechar o cano do pai ou falhar um listener encerra o conjunto.
URL, sidecar, IPC e formato de evento não mudam.

O nome HTTPS/MagicDNS usado pelo app é independente dessa conexão local. `tailscale serve`
continua encaminhando ao backend como antes, e bind direto na interface Tailscale segue a mesma
política de endereço específico. O adicional não torna a API inteira disponível em loopback
numa configuração que antes não a atendia. Sem Rust, a reserva Python mantém o limite antigo.

Prova de 07/10/2026, protocolo interno 36, com Claude Code real no Windows e dois clientes do
app nativo acessando por HTTPS/MagicDNS do Tailscale, sem turnos de modelo:

- Na base, bind IPv4 específico atendia a API pública, mas recusava loopback na mesma porta. A
  faixa existia no terminal e faltava no app; o clique sem terminal não entregava URL ao cliente.
- Com a entrada local, a faixa apareceu no app e o clique do terminal abriu a URL somente no
  primeiro cliente; o clique sem terminal abriu somente no segundo. Cada cliente recebeu uma
  abertura. Depois de reiniciar o servidor mantendo as sessões, outro clique do primeiro cliente
  somou uma abertura somente nele.
- Token inválido recebeu 403. API pública geral, saúde e pontes privadas receberam 404 pelo
  adicional. A descoberta com a chave do sidecar e o UUID real da conversa devolveu a sessão e
  seu token, sem trocar o endereço anunciado.
- `0.0.0.0` e `127.0.0.1` mantiveram a API pública no loopback, com 401 sem credencial, sem bind
  duplicado. `::1` e `::` no Windows abriram também a entrada IPv4 restrita; no wildcard IPv6
  dessa máquina o socket era v6-only. Dual stack tem regressão de socket, mas não foi executada
  nessa prova; não se presume seu resultado a partir do Windows.

Os builds Linux e Windows foram executados. No fechamento Linux, com Rust 1.98.1 e ambiente
isolado, passaram as regressões da ponte, incluindo os sockets dual stack e v6-only. O workspace
teve 1.169 testes aprovados e uma falha em `failed_open_leaves_no_entry_and_frees_the_lease`
(`cano_read` em vez de `cano_connect`); o teste passou na repetição isolada. Ele libera uma porta
efêmera antes da conexão, deixando uma janela de reutilização. Não houve alteração desse teste.
A suíte do backend teve 8.459 aprovados e 76 pulados; a contenção/runtime teve 113 aprovados e
um pulado; o contrato Python com o cano Rust teve 23 aprovados. A fixture HTTP nova foi corrigida
para não depender da feature JSON do Axum, que o projeto não habilita.

A verificação Windows posterior rodou em checkout isolado, sem alterar a instalação em uso.
O workspace teve 1.066 aprovados e duas falhas em testes que lançam `python3`
(`peek_keeps_old_writer_tcp` e `two_processes_one_lease`). Ambos passaram ao repetir com
`python3.exe` da venv de teste no PATH, em vez do atalho da Microsoft Store. As regressões da
ponte passaram, incluindo os sockets IPv6; os seis arquivos de contenção/runtime tiveram
106 aprovados e oito pulados.

Esses passos Linux e Windows rodaram sobre o diff da worktree, sem commit nem registro de
aprovação de árvore. O registro oficial continua exigido antes da publicação.
A fixture da prova visual isolou instalação/atualização automática na subida, igualmente na
base e na correção, para não substituir o processo de prova por outro ciclo do backend;
bootstrap de sessões, hooks, lifespan e proteção dos escritores continuaram reais.

### Guarda e erros da interface dos mods

A guarda da troca de agente de cada operação de mod é a porta de entrada da sessão no Rust
(`IngressGates`), a mesma das escritas do Claude (issue #78, contrato interno 42). A troca a fecha
retida (`transfer_operation`) antes de começar e a mantém assim enquanto o registro não termina;
o Rust novo a fecha de novo para toda troca incompleta (`_close_ingress_of_incomplete_transfers`).
A operação de mod entra na porta depois da vez da sessão e segura o passe até a resposta: a troca
que começa no meio espera ela acabar. Porta retida recusa na hora com `session_transfer_busy`;
fechada por congelamento curto (relançar, renomear), espera reabrir no orçamento do pedido.
Nenhuma operação pergunta ao Python, e a rota `/internal/sessions/{name}/transfer` saiu. Sem o
registro do runtime no servidor (não acontece em produção: é ele que liga as sessões aos mods), a
recusa é `erro_mod_guarda_indisponivel`. Ler a pasta `conversation-transfers` no Rust duplicaria a
associação do registro à sessão (`transfer_for_session`), e a porta já reflete a operação
exclusiva e o registro não terminado.

Códigos de erro novos ou revistos, todos com texto em pt e en, no `ERROS` do core e nas listas de
teste de recusa do web e do nativo: `erro_mod_fechar_recusado`, `erro_mod_painel_inexistente`
(o show de um painel que não está mais na frente, em vez da frase de botão, que seria falsa para
uma aba), `erro_mod_guarda_indisponivel`, e as frases genéricas de `erro_mod_botao_inexistente`,
`erro_mod_clique_sem_resposta` e `erro_mod_sem_digitacao` (esta vale também para a sessão que
não atende como superfície). Nos dois apps, falha de show ou de input com código conhecido usa a
frase do código mesmo num 5xx; só sem código cai na frase genérica. No celular, a faixa dos mods
ganhou o botão "Ocultar", que desliga os mods na hora (a mesma preferência do menu).

Limites conhecidos:

- se o `hangar-server` reiniciar depois de a troca tomar a operação exclusiva e antes de gravar o
  primeiro registro, o Rust novo nasce com a porta aberta e não vê a troca até ela terminar; o
  mesmo limite vale para as escritas do Claude;
- sem o servidor Rust, o `opened` com bind específico continua sendo limite da ponte; com o
  Rust ativo, a [entrada local](#ponte-local-com-bind-específico-issue-80) mantém a URL anunciada;
- token da ponte por processo (issue #77, 09/10/2026): o token é `<chave>.<HMAC(nome de nascimento, chave)>`. A chave é a do sidecar na sessão sem terminal (a `target.key` do Rust), um `uuid` sorteado no lançamento da sessão com terminal (o `resolve_binding` a lê do ambiente do processo e a leva ao Rust como `plugin_key`) e, na sessão aberta pelo wrapper do shell, a chave com que o Rust abre o terminal, devolvida pelo `/whoami`. O Python confere refazendo o HMAC com o `sessao`, sem guardar nada; o Rust acha a sessão pela chave. Com isso a sessão renomeada é achada sem perguntar ao Python, também depois de o `hangar-server` reiniciar, e dois processos que nasceram com o mesmo nome têm tokens diferentes. O token só do nome continua aceito, para o processo lançado antes da mudança: no Rust ele vale para a sessão que tem esse nome agora. Limites: processo antigo de uma sessão renomeada perde a ponte do Rust até ser relançado; no `/whoami` sem vínculo terminal provado o token sai só do nome; o Python continua identificando a sessão pelo `sessao`;
- a sessão com terminal que o Rust atende, inclusive no Windows (onde o terminal já nasce no Rust), não é superfície remota: a fonte da interface dos mods dela é o plugin do Hangar no terminal, e desde a fase 3 a ponte dela e o clique do app são do Rust (parágrafos seguintes).
- pelo `/events` do Python (processo sem Rust, convidado) e para app que não anuncia `ui_delta`, o aparelho que acompanha recebe a vista inteira a cada mudança da faixa, sem gzip (SSE): a barra de progresso de um mod, que redesenha a 1 Hz com um painel grande aberto, custa ~400 KB/s por aparelho. Pelo hub do Rust, o app que anuncia recebe só a diferença (issue #71, seção da faixa dos mods).

Feito na fase 3 dos mods, com terminal, no `hangar-server` (`mods/screen.rs`, `mods/click.rs`, `mods/terminal.rs`, `mods/bridge.rs`, `runtime/terminal.rs`), em Linux, macOS e Windows (psmux). O plugin do Hangar continua sendo a fonte da interface: manda a faixa e os painéis com o `bodyColumns` ao lado do `columns` (que soma as 5 colunas do `[-]` e é o que o Python usa para cortar a prévia), registra o painel já no `ui.open` colocado, informa o último painel desenhado (`shown`) e repassa `ui.scroll` e `ui.focus`. O Rust não lê a árvore do terminal: lê a tela.

- **Leitura da tela (`mods/screen.rs`).** O `capture-pane -e` vira uma grade de células com o estado absoluto do SGR (o psmux escreve `ESC[0;1;7;48;2;…m`, lido parâmetro a parâmetro). Dela saem a faixa (cheia, recolhida ou encolhida), o painel na frente e a região dele, a linha de abas, a aba ativa, a célula do `✕`, quem tem o foco (painel, faixa ou prompt) pela cor da borda e pelo inverso da faixa, e diálogo ou pesquisa de satisfação na tela. O servidor publica `shown_id` lido da linha de abas, em janelas de 300 ms, e `source: "terminal"`. A leitura é conferida contra 34 capturas reais do Claude Code (tmux e psmux), guardadas como dados de teste sem link de sessão, e-mail nem caminho pessoal.
- **Operações do driver (tmux e psmux).** Ler formatos, ler clientes, capturar a tela, mouse SGR, roda, teclas de uma lista fechada e redimensionar. O sinal de mouse ligado é `#{mouse_sgr_flag}` no tmux e `#{alternate_on}` no psmux; formato vazio nunca vale 0. Clientes de controle do próprio Hangar não contam como terminal ligado (no tmux, `list-clients -F` sem `control-mode`; no Windows, `#{session_attached}`). Todo redimensionamento devolve `window-size latest`.
- **Executor (`runtime/terminal.rs`).** As operações de mod são mensagens do mesmo executor da entrada de texto, seriais com ela e fora do diário da fila. Cada uma leva um `start_by`: a que chega à vez depois dele não age e volta recusada, para que uma tecla esquecida na caixa não saia depois de o app ouvir que o clique falhou. `Hold` reserva o pane ao clique (teto de 10 s, vence sozinho se a tarefa sumir) e `Release` solta sempre, mesmo atrasado: com a reserva, comandos e pedidos de drenagem ficam guardados e saem na ordem depois dela. Fora da reserva, a escrita da entrada também adia (`mods_focus`) quando a tela mostra o foco num painel ou na faixa do mod, porque o `Enter` da mensagem apertaria um botão; só conta o foco dentro de painel ou faixa reconhecidos, para o realce do próprio Claude Code acima do prompt nunca atrasar a mensagem da pessoa. A guarda só roda quando a entrega vai apertar tecla (o modo `Fill` do plugin e a digitação sem plugin): no modo `User` e na entrega nativa a mensagem entra sem tecla, e a guarda só custaria duas leituras do multiplexador e atraso. A entrada adiada assim não espera para sempre: com o foco num mod há mais de 10 s, contados da primeira vez que a linha o viu, e nenhum clique em curso (a limpeza que desistiu, ou a pessoa que levou o foco a um painel e saiu), o executor devolve o teclado ao prompt e só então escreve: com o plugin vivo, pelo pedido `focus` a ele, conferido pela tela; sem plugin, ou com o foco ainda num mod, por `ctrl+x tab`, lendo a tela antes de cada tecla e parando num diálogo. Cada passo é a tecla e uma leitura repetida até a tela mudar (até 300 ms), com o pane conferido e o tamanho lido uma vez: na VM a volta andava a 0,5 s por passo e a mensagem saía em 15,8 a 21 s. Cada linha tenta duas devoluções, a segunda 20 s depois da primeira; depois só registra. A contagem é da linha: a seguinte começa do zero. Com só a faixa na tela (nenhum painel), o `ctrl+x tab` gira dentro dela e nunca chega ao prompt (medição (i) do tmux): sem o plugin, nenhuma tecla é mandada, e a entrada espera a pessoa. A faixa inteira é reconhecida pela âncora do mod (o começo do primeiro texto dela), que o `Mods` entrega ao elo a cada `/ui` e o elo grava numa âncora compartilhada com o executor, criada junto com ele no `open_terminal`; a recolhida e a encolhida, pela própria linha.
- **Clique por mouse.** O pedido inteiro cabe nos 7,5 s da fase 2, medidos desde a entrada da rota: cada ação no mod (clique, roda, tecla, redimensionamento) só sai com tempo para a confirmação do clique final (2 s) e uma folga de 300 ms, e a roda vai até 4 s. O clique lê a tela antes de cada passo, ativa a aba pelo meio do título, procura o rótulo só na região do alvo, confere que a célula não andou e que a aba continua na frente, e confirma pelo `press` do plugin, sem repetir às cegas. Botão fora da área visível é alcançado esticando a janela a 250 linhas (só sem terminal de verdade ligado) ou pela roda, acompanhando o `offset` do `ui.scroll`, nunca uma conta de linhas. Cada evento espaçado da roda rola uma linha no tmux e três no psmux (a rajada acelera sem conta previsível), então um botão a dezenas de linhas não cabe no prazo. A escolha entre o mouse e o teclado é feita antes de ativar a aba: o que a reserva por teclado precisa é um passo de até 0,2 s por parada do anel até o painel (os botões da faixa só quando estão no anel, nenhum com ela recolhida, e os sem desenho também a 0,2 s, porque o passo termina no `ui.focus` deles e não na espera da tela), o `Tab`, a espera do foco e a confirmação. Se ativar a aba já não deixa esse tempo, o clique vai direto ao teclado, que traz a aba pelo anel; senão a roda vai até o teto dela ou até a hora em que o teclado ainda cabe, e passa a ele, cujo `Tab` rola o painel sozinho até o botão. Um painel que a roda não rola nas duas direções também passa ao teclado. Se o teclado não cabe nem no começo, o mouse fica com o prazo inteiro (provas de 06/10/2026: a roda parava na linha ~20 de 200; o anel pagava 0,3 s de espera da tela por botão invisível da faixa e chegava ao painel sem prazo; com outra aba na frente, a ativação comia o tempo do teclado). Rótulo repetido na árvore do mod (botão homônimo fora da área visível ou substring de outro) não é único: vai ao teclado em vez de arriscar o botão errado. O `close` relê a aba ativa logo antes de clicar o `✕` e o clica pela célula exata. Dois cliques de mouse no mesmo pane saem com 550 ms entre eles sempre que o prazo comporta, também de um pedido para o seguinte; com o prazo curto, 350 ms bastam para um clique a mais de duas células do anterior, e o vizinho não sai sem os 550 ms. Mais perto que isso, o Claude Code os toma por duplo clique, engole o segundo e às vezes copia a palavra clicada para o buffer do multiplexador (medido no tmux em 06/10/2026: a duas células ou mais, até 250 ms o segundo some e a partir de 300 ms vale; a até uma célula, como o botão logo abaixo do título da aba, some até 450 ms e vale a partir de 500 ms). A espera entra na conta do prazo: sem tempo para ela, o clique não sai. Cada passo confere a vida da sessão que pediu: a leitura, a escrita e a espera só valem no registro dessa vida, e um clique da sessão substituída não escreve na nova.
- **Limpeza garantida.** O pedido roda numa tarefa própria, que a rota não cancela. A resposta vai ao app assim que o resultado existe; depois, com prazo próprio de 2 s, a limpeza devolve a altura da janela, volta o teclado ao prompt, desarma o alvo do foco e solta o pane, também quando o pedido foi cortado no meio. Cada item entra no registro de desfazer antes da ação que o pede. A volta ao prompt pede primeiro ao plugin (`PaneOp::ReturnFocus`, até 1 s de espera pelo aviso no Python), o que não troca a aba na frente; só com o plugin vivo e uma vez por reserva do pane, para as voltas repetidas da limpeza não pagarem a espera antes do anel; sem ele, ou com o foco ainda num mod, anda pelo anel. A volta tem prazo próprio, de 0,45 s por parada do anel e mais uma, entre 2 s e 9 s: no psmux cada passo custava 0,4 s, e com doze botões na faixa e dez painéis (23 paradas) os 2 s de antes desistiam com o teclado num painel (prova na VM, 06/10/2026). A limpeza renova a reserva para cobrir esse prazo, e a volta que falha segue tentando por até 10 s com o pane ainda reservado, porque `Escape` está proibido (age no Claude, e no psmux nem devolve o foco).
- **Reserva por teclado.** Só fora da tela cheia e só nos casos medidos: rótulo repetido no mesmo painel, título de aba fora da linha e o `ctrl+x tab` que traz o painel ou o botão da faixa. Exige o prompt na tela e vazio, cada passo confirmado pelo `ui.focus` do plugin e a volta por `ctrl+x tab`. O `Enter` só sai depois de ler a tela e conferir que o último foco visto é o do alvo, no lugar pedido, e que nenhum foco mais novo o levou a outro elemento; com o alvo já focado pela primeira tecla, o `Tab` seguinte não é dado. Com diálogo na tela só valem o botão do painel já mostrado ao lado da conversa e o fechar dele. Cada passo do anel custa a tecla e uma leitura da tela, sem reler o tamanho, e a leitura depois da tecla se repete até ver a tela mudar (até 300 ms; a tecla aparece em 50 a 60 ms): no psmux cada operação é um processo, e com a conferência do pane e o tamanho relidos a cada passo um anel de doze botões na faixa custava 0,4 s por passo e estourava o prazo (prova na VM, 06/10/2026). Dentro da reserva do pane o executor confere a identidade do pane uma vez só. A espera por uma reescrita já no `ctrl+x tab` de entrada no painel é a da tela, não a do foco: nas provas ela vem no `Tab`.
- **Vigia do tamanho (`mods/terminal.rs`).** Sem terminal de verdade ligado, o Hangar mantém a janela em 144 colunas por 40 linhas. O vigia ouve os avisos de cliente e de janela do multiplexador e repõe o mínimo; se um clique está em curso, espera a vez sem prazo e age assim que o clique solta o pane, porque o terminal que se desliga no meio do clique não avisa de novo (a espera com teto, primeiro de 9,5 s e depois do orçamento mais a limpeza mais longa, desistia quando a limpeza passava dele; a limpeza tem prazo, então a vez sempre volta). No Windows o vigia recusa (o psmux não avisa, e o Hangar não liga cliente de controle lá): o mínimo volta no preparo de cada operação de mod.
- **Elo e posse no gateway.** `TerminalLink` é a ligação da sessão com o `Mods`: leva os pedidos dos apps ao clique, lê o painel na frente e encerra o vigia ao sair de escopo. O gateway cria uma vida única por abertura (`new_life`), grava-a na entrada, e `attach_terminal` registra o processo (chave durável, pane e criação, que o renomear mantém). Antes de ligar, `unstretch` devolve a janela que um clique cortado pelo fim do servidor deixou com 250 linhas (só sem cliente ligado), e o vigia sobe depois do `attach`, para não derrubar o próprio elo. A reabertura da mesma vida só religa o elo quando o nome saiu do `Mods` (`mods.life(name)` é `None`); nome que já tem outra vida fica com ela, porque é uma sessão mais nova e viva, e tomá-lo a deixaria sem dono e sem o nome de nascimento. O `close` esquece a entrada pela vida dela.
- **Ponte com terminal (`mods/bridge.rs`).** O plugin que roda no terminal usa todas as rotas: faixa e painéis (`ui`), avisos, `press`, cópia, URL, foco da reserva por teclado e rolagem; sessão que o Rust não atende recebe daqui o que o Python respondia (`pressed` `{ok}`, `press-start` `{fromApp:false}`, `copied` e `opened` http(s) 409, `opened` de outro esquema 400, token errado 403, corpo inválido 422 `erro_corpo_invalido`, foco e rolagem 404), sem repasse. O código do 422 vale só nessas quatro rotas (`pressed`, `press-start`, `copied`, `opened`); `ui` e `toast`, que o Rust já atendia também para a sessão sem entrada, seguem com o 422 de antes, `{"detail": "corpo inválido"}`. A prévia corta pelo espelho do Rust (`crop_columns`) e o campo `faixa` do `/pull` é do Rust (`Mods::band_present`). Desde 23/10/2026 (migração "Python fora do chat e da lista", R2) a faixa e os avisos de toda sessão Claude são só do `Mods`: os da sessão aberta à mão, sem entrada no Rust, ficam guardados pelo `sessao` do plugin (`Mods::loose_ui`/`loose_toast`, no formato `{above, panes}` que o Python publicava) até ela entrar; a cópia do `/ui` ao Python saiu, e a conexão interna não traz mais `plugin_ui`/`plugin_toast`. O dono pela porta do Connect recebe os avisos pelo canal privado; o convidado, não.
- **Digitação.** Com terminal não há por onde digitar no campo do mod: `input` é recusado com `no_typing`, sem reservar o pane, e o `ui.input` do app responde `erro_mod_sem_digitacao`.
- **Convidado (issue #74).** O convidado (convite ou usuário convidado) vê e aciona os mods como o dono, por decisão do dono do projeto. O convidado que o porteiro do Rust já liberou (convite da 8766 ou login) é atendido pelo Rust como o dono; só quem não é dono nem convidado liberado segue ao Python, que o autentica. Sessão sem a interface dos mods no Rust recebe a recusa fixa do Rust, sem validar o corpo (D8 do fim da reserva Python): `press` e `close` 503 `mods_need_rust_server`, `show` 404 `erro_mod_aba_no_app` (o app troca a aba localmente), `input` 409 `erro_mod_sem_digitacao`, nunca 405; convidado em sessão cujo terminal é do Rust sem a interface, 503 `erro_mod_clique_sem_resposta`, para ninguém dirigir o pane do executor por fora. A ponte privada `/__hangar_server/mods/{name}/{op}` saiu. Ver: o canal privado do estado (`/__hangar_server/state/{name}/events`) leva também o `plugin_ui` do hub, que junta a faixa do Rust e a do Python; com o estado no hub, o `/events` do convidado manda só essa, e não a do Python. A recusa antiga (`erro_mod_convidado`, `guest_admin`, `GuestRefused`) saiu; a chave de tradução fica para o app falar com servidor antigo.

Limites conhecidos da fase 3:

- a faixa inteira focada só é reconhecida com a âncora do último `/ui` do plugin: um mod que muda o primeiro texto da faixa entre um desenho e a leitura da tela (antes de o `/ui` seguinte chegar) deixa a faixa sem reconhecimento por esse intervalo, e a mensagem pode sair com o botão focado;
- a reserva por teclado tem uma janela residual: com dois eventos de foco atrasados (o do `ctrl+x tab` de entrada e o do `Tab`), o `Enter` pode sair com o foco em outro botão; as conferências (tela lida antes do `Enter` e último foco visto no alvo) a estreitam, e a limpeza do clique fica como a proteção principal;
- terminal que se desliga durante um clique, sem a janela esticada, deixa a janela abaixo do mínimo até o fim do clique: o vigia não redimensiona com o clique em curso (mudaria as coordenadas entre a leitura e o mouse) e age assim que ele solta o pane;
- quem lê um painel de mod no próprio terminal enquanto uma mensagem do app que aperta tecla (`Fill` ou digitação) espera perde o foco para o prompt depois de 10 s; a guarda decide pelo modo previsto com os fatos da sessão, antes de ler o rascunho: com um rascunho guardado o plugin passa a `Fill`, e a entrega nativa que não escreve cai na digitação, as duas sem a guarda;
- sem o plugin (ou com um plugin anterior ao pedido `focus`), com o foco na faixa de um mod e nenhum painel aberto, a entrada que aperta tecla espera a pessoa tirar o foco de lá (o `Escape` devolveria, mas é proibido); depois de duas devoluções que falham, também;
- a devolução do foco por `ctrl+x tab`, que só roda quando o plugin não devolve, percorre o anel: cada painel seguinte vem à frente no caminho, e a pessoa perde também a aba que via. Ela para no primeiro ponto que a leitura não reconhece como mod; com a âncora da faixa defasada (o mod mudou o primeiro texto e o `/ui` ainda não chegou), esse ponto pode ser um botão da faixa, e a entrada é escrita com o foco nele. O `Escape` devolveria sem mexer na aba, mas é proibido (age no Claude, e no psmux só o formato Win32 funciona). A medição mostra outro caminho, o clique numa célula da conversa, que devolve o teclado sem trocar de aba (tmux e psmux); ele não foi adotado porque só vale em tela cheia e uma célula da conversa pode ser link ou linha de ferramenta que abre com o clique, e escolher uma célula segura pede leitura própria da conversa;
- no Windows o vigia não roda e a contagem de clientes usa `#{session_attached}` (o psmux conta um cliente em modo controle, mas o Hangar não liga um lá);
- com o processo inteiro sem Rust, o clique de mod com terminal é o de antes (`plugin_click.py`), sem abas seguindo o terminal, sem reserva por teclado e sem controle de tamanho;
- a publicação da vista é montada fora das travas e conferida pela versão sob uma trava só de publicação (`Mods::publishing`), que segura a gravação e a entrega aos aparelhos juntas: a última vista gravada é a última a chegar (T11-a, issue #79). A trava é por nome de sessão (a ordem só importa dentro dela) e não envenena: a entrega só copia o quadro e manda pelo canal, sem esperar aparelho;
- a limpeza renova a reserva do pane pelo prazo que ela cobre mais 500 ms e o custo da operação mais lenta medida no pedido (`Ctx::op`), encolhendo o prazo para caber nos 10 s do executor, porque a última operação que começa no fim do prazo ainda roda no executor e o `Release` chega atrás dela (T13-a, issue #79). Uma operação mais lenta que todas as do pedido ainda pode deixar a reserva vencer antes do `Release`; a fila só entrega com o teclado já no prompt, então a mensagem não aperta botão;
- dentro dos 3 s depois de um foco armado, o plugin pergunta ao backend se o alvo ainda está armado antes de derrubar um envio do composer, e só derruba com a confirmação; sem resposta em 2 s (servidor lento ou fora do ar), o envio passa, e uma letra que a pessoa digitasse no meio da reserva, com o `Enter` do clique, poderia ir ao modelo. A reserva recusa já de início com rascunho no prompt. Responder `Deferred` pelo aviso do plugin na tela foi tentado e revertido: o texto do aviso pode estar na tela por outra razão, e a linha seria digitada de novo;
- o hook de `ui.focus` do plugin espera o `focus-target` sem prazo próprio antes de seguir. O hook tem o teto de 10 s do engine.

### Mods: devolver o foco pelo plugin (medido 09/10/2026)

Claude Code 2.1.295 (Linux, tmux isolado, 144×40 em tela cheia e 100 colunas com o painel acima do
prompt), dois mods de sonda por `--plugin-dir`: um desenha a faixa com dois botões e três painéis, o
outro só observa, no lugar do plugin do Hangar.

| | o que foi medido |
|---|---|
| `$.ui.focus` no lugar de outro mod | `{ deny: "not this plugin's site" }` (painel) e `"another plugin's element holds the keyboard"` (faixa): só move o foco dentro do próprio lugar |
| `$.ui.open({ focus: true })` com o foco num mod | abre sem o teclado |
| `$.prompt.fill` com texto | devolve o teclado ao prompt da faixa, do painel ao lado da conversa e do painel acima do prompt, também com só a faixa na tela e com o Claude ocupado; a aba na frente continua a mesma |
| `$.prompt.fill` vazio | não mexe no foco |
| `fill(rascunho + " ")` e `fill(rascunho)` | foco no prompt, rascunho igual; o cursor vai ao fim |
| o que o observador vê | entrar num botão é `ui.focus` com `plugin` e `element`; entrar ou sair de um painel muda o `isFocused` do `ui.render` dele; sair da faixa para o prompt (Esc, ou o `fill`) não dispara evento nem desenho |

Por isso o plugin devolve o foco e a tela continua dizendo se ele está num mod. Ficam de fora a
janela residual do `Enter` na reserva por teclado e o foco esquecido no modo de digitação sem plugin.

### Mods: painel, clique e o que acontece no aparelho (04/10/2026)

Claude Code 2.1.289 (Linux), sondas descartáveis carregadas por `--plugin-dir` ao lado do mod
`review-mr` do pmedico (MR mergeado: lê o GitLab e encerra, sem efeito).

| | o que foi medido |
|---|---|
| `ui.render` de `{ component: 'Pane' }` sem `requestId` | recebe o painel de OUTRO plugin com a árvore inteira e as props `title`, `placement` (`dock`/`inline`), `bodyColumns`, `scroll` |
| `ui.press` sem matcher | vê o clique de outro plugin: `{plugin, element (key), component, requestId, surface}`; `requestId` é `above-prompt` na faixa e o id do painel no painel |
| `ui.copy`, `ui.open`, `ui.close` | vistos com o texto copiado, o id/título/colunas do painel aberto e o `origin` de quem fechou |
| chamadas do `$` (`OpEventOf`) | `process.run` de outro plugin é interceptável por nome; responder `{ value }` sem `next` impede o `xdg-open` de rodar na máquina do terminal. `origin.plugin` diz quem chamou |
| disparar press de outro plugin | não existe método no `$`; só a superfície remota (`ui_client_press`, sessão por stream-json) ou o próprio terminal |
| clique SGR por `send-keys -l` | `ESC[<0;x;yM` + `ESC[<0;x;ym` chega ao Claude Code em tela cheia (`#{mouse_sgr_flag}` = 1): abriu o painel, copiou o link e fechou o painel pelo `✕` do engine |
| botão sem `plain` | o terminal desenha `[ rótulo ]` em volta do `label`; a busca pelo rótulo acha o texto dentro |
| `onPress` do mod | dispara `$.ui.copy`/`$.process.run` sem `await`: a cópia pode chegar ao backend depois do `pressed`. Por isso a janela de 1,5 s no plugin e a espera de 0,3 s pelo efeito no backend |
| prévia com painel ancorado | antes do corte, o SSE mandava `"text":"ok   …   │\n   …   │"` |

**psmux (WinBoat, Windows 26200, psmux 3.3.8, Claude Code 2.1.289):** o psmux não tem
`#{mouse_sgr_flag}`/`#{mouse_any_flag}`/`#{mouse_button_flag}` (vêm vazios); `#{alternate_on}` e
`#{pane_in_mode}` existem. Aberto por SSH, o Claude Code registra "fullscreen disabled: Windows over
SSH (ConPTY re-rendering) detected" e fica fora de tela cheia (`alternate_on` = 0): o clique SGR não
pressiona nada, e os bytes também não aparecem no prompt. Com `CLAUDE_CODE_NO_FLICKER=1`, mesmo sem
`"tui": "fullscreen"`, ele entra em tela cheia (`alternate_on` = 1) e o mesmo `send-keys -l` com o
par SGR pressiona o botão (o `onPress` da sonda gravou o arquivo).

O engine recusa carregar um módulo que guarda o próprio `$` numa variável (`engine = $`); só aceita
o `$` no ponto da chamada ou num closure, como nos timers. O `tsc` não pega isso, o
`claude plugin validate` pega. Um painel que o mod abre sem pedido da pessoa só é desenhado a
partir de 144 colunas (110 depois de pedido); abaixo disso não há árvore para espelhar.

### Mods: o mod vai no contrato dos apps (06/10/2026)

A `key` de um controle só é única dentro do mod que o desenhou: dois mods podem desenhar a mesma
`key` no mesmo lugar (faixa ou painel). Antes, o app mandava só o lugar e a `key`, e o servidor
recusava os dois controles, porque acionar o primeiro podia ser acionar o mod errado. Agora o app
manda também o mod (`plugin`) que leu do `press` do nó, e o servidor resolve o controle por lugar,
mod e `key`, com e sem terminal. Medido no Claude Code 2.1.292: a árvore que o terminal entrega ao
plugin do Hangar já traz `press: {plugin, handle}` em cada botão, então o clique pela tela filtra
o rótulo pelo mod como a superfície remota filtra o `handle`.

- Os apps mandam `plugin` em `plugin/press` e `plugin/input`. Fechar painel (o `✕`) tem rota
  própria, `plugin/close` com só o `site`, em vez da `key` reservada `__close__` no `press`.
  `plugin/show` não muda: o id do painel já é único.
- Ponte entre versões, nos dois sentidos. Servidor novo, app velho: sem `plugin`, o Rust e o Python
  acham o único mod com a `key` no lugar, como antes, e recusam a `key` de mais de um mod
  (`erro_mod_botao_inexistente`); `press` com `__close__` e sem `plugin` continua fechando o painel.
  App novo, servidor velho: `plugin/close` com 404/405 vira `press` com `__close__`, e `press`/`input`
  com 422 (o corpo estrito recusa o campo novo) vão de novo, uma vez, sem `plugin`.
- Controle sem `press.plugin` (ou sem `key`) é só rótulo nos apps: não há como o servidor achá-lo.
- O campo do app (`Input`) é identificado por lugar, mod e `key`, no web e no nativo. Medido no
  2.1.292: o engine recusa a faixa inteira quando dois mods desenham `Input` com a mesma `key` no
  mesmo lugar ("Input "campo" is drawn twice; each takes its own key") e desenha a dele; dois
  `Button` com a mesma `key` passam. O mod no `input` segue o do `press`, e não depende dessa recusa.
- O plugin do Hangar manda o mod no `press-start`, no `pressed` e no `focused`, e o servidor só casa
  o press, e confirma o foco do clique pelo teclado, no mod pedido. Sem o campo (plugin já carregado
  numa sessão viva antes desta versão), o casamento continua por lugar e `key`, e o foco sem mod
  numa `key` de mais de um mod no lugar recusa o clique, sem `Enter`.
- O mesmo mod com a mesma `key` duas vezes no lugar continua recusado: não há como saber qual.

### Aviso de mod medido (04/10/2026)

Claude Code 2.1.289 (Linux), plugin do Hangar e um mod de prova carregados por `--plugin-dir`; o
mod chama `$.ui.toast(texto, { timeoutMs: 15000 })` a cada 20 s, sem turno nenhum em curso.

| | o que foi medido |
|---|---|
| terminal | caixa no canto superior direito, o nome do mod na primeira linha e o texto cortado com reticências na largura da caixa |
| `ui.toast` sem matcher, no plugin de fora | recebe o aviso de OUTRO plugin: `{ text, timeoutMs }`, e `next.origin.plugin` é o nome do mod que chamou. `next(e)` deixa o terminal desenhar como antes |
| transcript e estado | nada: o aviso não gera linha no `.jsonl` nem transição de estado. Sem evento próprio ele nunca chegaria ao app |
| reconexão | a conexão nova recebe o aviso ainda vivo com `timeoutMs` igual ao que resta; o mesmo id chegou a três conexões seguidas e a tela mostrou uma caixa só |
| backend no Windows | aviso de 12 s: a conexão aberta recebeu `timeoutMs` 11999, a aberta 4 s depois recebeu o mesmo id com 7943; token errado no `POST /toast` dá 403; o evento sai sem `id:` de SSE |
| nativo | o `autohide` da notificação do gpui-component é fixo em 5 s; com ele desligado e um temporizador próprio, o aviso de 15 s ficou na tela em +1, +5, +10 e +14 s e tinha saído em +16,5 s |
| web | `--surface-raised` deixa o texto da conversa vazar pela caixa, e o degradê da navbar desce além de `--nav-h` e apaga o nome do mod: a caixa é opaca e fica acima da navbar |

O aviso preso por um painel aberto com `holdToasts` espera no terminal e sai na hora no app: o
`ui.toast` passa pelo hook quando o mod chama, não quando o terminal desenha.

### Régua com o nome da sessão (06/10/2026)

Claude Code 2.1.292 (Linux, tmux, tela cheia). Uma sessão aberta com `--name sessao-de-prova`
desenha a caixa de digitar assim, com o nome no fim da régua de cima e a de baixo pura:

```
──────────────────────────────────── sessao-de-prova ─
❯ Try "…"
──────────────────────────────────────────────────────
```

Com a régua exigindo só `─` e espaços, a tela não tinha caixa de digitar. Os mods davam diálogo
aberto em todo clique ("Há uma pergunta aberta no terminal da sessão"). No `terminal_state`, o
`composer_end` deixava de achar o par de réguas. Com o painel de agentes em foco, a análise virava
`awaiting_input` com a pergunta "Enter to view · x to stop" (o defeito do #85 de volta), e a
prévia em voo descartava o `❯` da caixa como se fosse mensagem do usuário. As capturas
`tmux-160`/`tmux-161` em `crates/hangar-server/tests/fixtures/mods_screen` e o teste
`terminal_state_session_name_in_the_rule_reads_the_same` cobrem os dois lados. O rótulo é
`[^─│]+`: um `│` no meio é borda de painel, não nome.

## O `wire.jsonl` do Kimi não é um transcript bem-comportado

— duas armadilhas medidas em
  14/08/2026, as duas em produção, na mesma sessão:
  - **Nem toda escrita é turno.** O hook grava `idle` no `Stop` e `state.corrige_ocioso_kimi`
    promovia pra `working` sempre que o arquivo fosse mais novo que o marcador (é o que cobre o
    prompt ENFILEIRADO na TUI, que não dispara hook nenhum). Só que o Kimi grava `config.update` —
    o system prompt inteiro, ~90KB — com a sessão parada: turno fechou 08:28, o `config.update` caiu
    08:40 e a sessão ficou "em execução" com o pane no prompt. Agora o mtime é só o **portão barato**
    (um `stat` por poll) e quem decide é `_kimi_turno_aberto`, que lê o **fim** do arquivo até a
    primeira fronteira de turno: `turn.ended`/`turn.cancel` = parada, `turn.prompt`/`turn.steer` =
    andando (levantado sobre todos os wires da máquina: não há outro `turn.*`). O regex é só filtro
    barato — quem decide é o `type` de TOPO da linha, via json, senão uma msg CITANDO
    `"type":"turn.ended"` vira fronteira.
  - **O main fica MUDO quando delega.** Subagente (tool `Agent`/`AgentSwarm`) roda no mesmo
    processo mas escreve no wire DELE (`<sessão>/agents/agent-N/wire.jsonl`); o
    `agents/main/wire.jsonl` não recebe uma linha enquanto isso. E quando um subagente termina, o
    hook `Stop` dispara com o `session_id` da SESSÃO — marcando `idle` no meio do turno do main.
    Foi essa dupla que fez a mesma sessão aparecer "pronta" com o terminal mostrando
    `Running 2 agents`, três vezes. Por isso o mtime não decide nada: quem decide é a fronteira de
    turno do main, e prova de vida (no caminho degradado) é o mtime mais novo entre TODOS os
    `agents/*/wire.jsonl`. Quem for mexer em estado do Kimi: **o wire do main não é a sessão**.
  - **`tool.result` não tem `uuid`** (só `parentUuid` e `toolCallId`), e o parser mandava `id=""`.
    O front deduplica evento **por id** (`Chat.svelte`, `idIndex`), então os 205 resultados de uma
    sessão real disputavam o MESMO slot: cada um apagava o anterior. Dois estragos ao mesmo tempo —
    todo card de ferramenta preso em "Executando…", e o card do **AskUserQuestion reabrindo depois
    de respondido** (o front deriva "respondida" da presença do `tool_result`; quando a ferramenta
    seguinte tomava o slot, a pergunta voltava a parecer pendente). Id agora é `res:<toolCallId>`.
    O teste antigo não pegou porque fabricava um `uuid` que o Kimi nunca manda: **ao escrever teste
    de parser, copie o shape do wire real**, não o que a doc sugere.

## Furar a fila do Kimi (steer)

(`terminal_input.steer_now` + `POST /api/sessions/{name}/steer` +
  o chip `⏳ N na fila · mandar agora` no `Composer`): msg enviada com a sessão trabalhando fica na
  fila da TUI do Kimi ("↑ to edit · ctrl-s to steer immediately"); o `ctrl-s` a injeta no turno em
  curso — vira `turn.steer` no wire, no MESMO turnId, com o `context.append_message` de user de
  sempre (por isso o dedup da fila durável não muda nada). Medido: o ctrl-s promove a fila
  **inteira** de uma vez (duas msgs entraram como um bloco só), e com a sessão parada é no-op. É
  tecla avulsa, não parâmetro do envio: a decisão "essa não espera" vem DEPOIS de já ter mandado. O
  número do chip conta as bolhas translúcidas — eco local (`pending`) **mais** os eventos
  `queued-` da fila durável; só o eco local dava 0 (ele some em ~1s, quando o `queued-` chega) e o
  chip nunca nascia. 409 fora do Kimi.

## Prévia ao vivo: sidecar do agente primeiro, pane depois

(`preview.read_sidecar` +
  `scripts/pi/hangar-state.ts`): mesmo contrato da statusline, agora pro texto **em voo**. A extensão do
  Pi recebe o bloco do assistente token a token (`message_update`) e publica o **último bloco de
  texto** em `<config>/.hangar-preview/<stem>.json` = `{"text", "ts"}`; `PreviewBroker._loop`
  o prefere e só cai no `capture-pane` quando não há sidecar. É o que tira a prévia do Pi da
  adivinhação: todo o `extract_assistant_text` (verbo de ferramenta, caixa do composer, spinner,
  painel de Todos) existe só pra separar prosa de desenho de TUI, e um quadro do spinner em `*`
  ASCII — fora de `SPINNER_GLYPHS` — já fez a prévia engolir a linha de status **e o painel de
  tarefas inteiro** (03/08/2026). Quatro coisas que o desenho decide de propósito: (1) `""` é
  **resposta** ("não há nada em voo"), `None` é ausência (cai no pane) — tratar os dois igual traria
  de volta o bloco já commitado como bolha duplicada; (2) publica o **último** bloco, não a soma —
  mandando a soma, `sse.preview_is_committed` vê o commitado como prefixo da prévia e engole tudo;
  (3) a extensão coalesce em 150ms e `unref()` o timer, porque `message_update` dispara por token e
  um timer pendente não pode segurar o processo do Pi vivo; (4) teto de idade de 10min, pro caso da
  extensão morrer no meio do turno — aí o pane volta a mandar em vez de congelar a última frase.
  Vale o mesmo aviso da statusline: **sessão Pi já aberta só publica depois de `/reload`**.

  Em 27/11/2026 o teto de 10 min fez a prévia de uma sessão Claude pular no desktop nativo: um `scp`
  de 13 min deixou velhos o arquivo da prévia e o marcador `working` (que só renova a cada
  ferramenta), e o servidor voltou ao pane. O Claude Code estava com o painel de diff aberto à direita,
  na mesma linha do terminal, e as linhas do código (`434 std::fs::create_dir_all…`) entraram na
  prévia. Com o código grudado, o parágrafo já gravado não era reconhecido, e a prévia alternava entre
  ele e o atual a cada rodada de 750 ms, com alturas diferentes. O hook do Claude roda um processo por
  evento e não morre no meio do turno como a extensão do Pi: no Claude, arquivo que existe e envelheceu
  vale `""`. O pane continua o plano B de sessão sem hook, e a prévia dele corta na coluna da régua
  `─` do painel (a que vai da borda dele ao fim da linha). A faixa vazia entre conversa e painel não
  serve de sinal: casava com o painel dos mods e com a caixa de prévia do AskUserQuestion nas capturas
  dos testes. O
  **Claude Code também publica** desde 17/08/2026: `hooks/preview_hook.py` (instalado pelo
  `hook_installer.ensure_preview_hook_installed` no startup) escuta o evento `MessageDisplay`
  (Claude Code ≥ 2.1.152 — deltas INCREMENTAIS do texto em exibição, medido: 5 parágrafos = 6
  eventos com `index` crescente e `final` no último, markdown cru) e grava o mesmo sidecar; o
  `Stop` zera. O acúmulo entre eventos vive no próprio sidecar (`message_id` gravado junto), e
  texto com `agent_id` (subagente) nunca é publicado. Sessão Claude já aberta não relê hooks →
  segue no pane até reiniciar; a raspagem inteira do `extract_assistant_text` vira plano B, não
  código morto. Codex nunca raspou pane (app-server).

  Em 19/09/2026, no Windows, oito deltas concorrentes com leitura retardada preservaram apenas
  um; segurar o destino aberto por 100 ms também fez perder uma atualização. O hook agora
  serializa o ciclo pelo `msvcrt` no Windows, usa `atomico.substituir` para a janela de leitura
  concorrente e registra a classe da falha sem conteúdo da conversa. A espera da trava usa
  tentativas curtas: o `LK_LOCK` impunha um segundo por tentativa. O `Stop` usa a mesma trava.

  O `/btw` também confere que o diálogo fechou após Esc. Tecla recusada, captura ilegível ou
  diálogo ainda aberto viram erro; não se repete Esc às cegas, pois poderia abortar o turno.

## O diálogo de confiança do Claude Code, e as três coisas que ele derrubava

(medido 06/09/2026,
  claude 2.1.263, com o pane real capturado em `tests/fixtures/pane_trust_dialog.txt`). Sintoma no
  Windows: sessão criada pelo app numa pasta nova morria sozinha e o app dizia "sessão não
  encontrada"; o chat de outra ficava em "reconectando" para sempre. São três defeitos em fila, e o
  segundo e o terceiro valem em qualquer sistema:
  - **A chave do pre-trust é o caminho com barra NORMAL no Windows.** No bundle do CLI,
    `function uN(e){let t=B(e); if(L()==="windows") return t.replaceAll("\\","/"); return t}` é quem
    monta a chave de `projects` no `.claude.json`. O `_pretrust_cwd` gravava o `cwd` cru — que vem do
    `fs.py` como `str(Path(...))`, com contrabarra —, então escrevia uma chave que ninguém lê e o
    diálogo aparecia mesmo com o pre-trust rodando. Hoje passa por `registry._chave_trust`. (A outra
    metade dessa armadilha, "escreveu no ARQUIVO errado", já estava fechada em `tmux.claude_json_de`.)
  - **`is_overlay` não via o diálogo porque olhava as 8 últimas linhas de um pane cheio de branco.**
    A caixa ocupa 16 linhas de um pane de 30 e o resto fica vazio; `capture-pane` devolve a altura
    inteira, então a janela de 8 linhas pegava só branco e o gate respondia "tela livre". Com isso o
    `deliverable` liberava, o envio digitava às cegas e o Enter caía em **"No, exit"** — que é a
    opção sob o cursor, porque o CLI desenha esse diálogo com `cancelFirst:!0, focus:"cancel"`. E as
    opções vêm com `hideIndexes:!0`, sem `1.`/`2.`, então `classify` nunca as vê como menu: o
    `is_overlay` é a única defesa. Quem responde "quais são as últimas 8 linhas" agora é o
    `state._rodape`, que descarta as em branco do fim — a mesma correção que o `_pane_tail` do
    `terminal_input` já tinha, e que o `_menu_block` (o gate do picker do Pi) também precisava.
  - **Quarta porta do mesmo defeito: `_composer_regiao`** (medido 08/09/2026, numa máquina Windows,
    parear `pss` com `pmw`). Numa sessão **recém-aberta** o Claude Code desenha o composer no ALTO
    da tela e o resto do pane vem em branco; a distância da régua de baixo até o fim estourava
    `_COMPOSER_FUNDO = 8` e a região era dada como ilegível. Consequência: `_deliver` não conseguia
    provar a entrega do prompt do grupo em NENHUM membro, `pair_session` reverteu o grupo e devolveu
    502, e a tela dizia só "Falhou o pareamento com pss." O log traz a geometria exata —
    `reguas=5,7 fundo=16` e `reguas=11,13 fundo=10`, panes de 23 linhas —, reproduzida com um pane
    fabricado nesses números. Aqui, com a janela cheia, o fundo é 4–7: por isso nunca apareceu no
    Linux. Hoje `_linhas_uteis` apara as brancas do fim antes de medir, e o **diagnóstico usa a mesma
    poda** — medindo o pane cru ele reportaria um fundo que a decisão real não usa.
  - **O `catch` do `PairSheet` jogava fora o motivo.** Todos os erros do `/pair` vêm em envelope
    traduzível (`erro_sessao_nao_encontrada_detalhe`, `erro_pareamento_desfeito`,
    `erro_pareamento_tarefa_existente`) e `lerErro` já os resolve antes de virar `Error` — o
    `catch` sem variável descartava isso e deixava a tela sem nada para consertar. Mesmo defeito no
    `doLeave`, corrigido junto.
  - **`Baixar-Dist` só falava no sucesso.** Cada `return $false` (sem tar/curl, sem git, `frontend/`
    sujo, sha do CI de outro commit, tar quebrado) era mudo, e o `npm ci` de um minuto e meio
    começava sem explicação — quem trocou para baixar o dist do CI não tinha como saber se o
    download nem foi tentado. Agora cada desistência imprime o motivo, nos dois instaladores; no
    `install.ps1` isso só é seguro porque `Nota` é `Write-Host` e não entra no valor de retorno.
  - **`awatch` numa pasta que ainda não existe derruba o SSE em laço.** `projects/<slug>` só nasce
    quando o agente escreve; até lá o `follow()` levantava `FileNotFoundError`, o `pump` mandava o
    erro pro cliente, o EventSource reconectava e caía no mesmo erro. O `TranscriptTailer.follow`
    espera a pasta em vez de estourar (o `mkdir` que o adapter do Codex já fazia era o mesmo
    problema, resolvido só naquele caminho).

**A confiança é por conta, e a troca de conta não a levava** (medido em 04/10/2026, Windows com
psmux, Claude Code 2.1.289, `main` em `d3043870`). Uma sessão criada numa conta e levada a outra
por `POST /api/sessions/{name}/conta` reabria no diálogo, com "No, exit" sob o cursor, e a lista a
mostrava como `awaiting_input`. Só acontece com pasta que a conta de destino nunca abriu e que não
está debaixo de outra já confiável nela: a mesma troca com a pasta dentro do perfil do usuário
abriu direto, e por isso o defeito passava despercebido. Com a marcação, a mesma troca numa pasta
nova abriu sem o diálogo. Não medido: a sessão sem terminal sobe com `claude -p`, que pelo código
não passa pelo diálogo, e ficaria com a pasta por marcar até virar terminal.

## Preferência da barra do Claude Code (07/09/2026)

o card de Harnesses abre **Opções**
(`HarnessOpcoes.svelte`), com rascunho e Salvar no servidor selecionado. `claude_statusline_update`
vem ligado; desligado, o instalador preserva `statusLine`. Linux e Windows chamam a mesma rotina
(`hangar-server harness-setup statusline`), que lê `runtime-config.json` sem backend,
respeita `CLAUDE_CONFIG_DIR`, faz backup e grava sem BOM. O comando gravado é
`"~/.hangar/bin/hangar-hooks" claude-statusline`, a cópia que a volta de versão não rebaixa; na
configuração compartilhada ele viaja na forma do script Node, que toda versão entende, e o destino o
troca pelo subcomando (sem conseguir montar o comando, o destino fica com a barra que já tem). A troca nas máquinas que já usam não é passo de atualização: passo roda antes da renovação do lançador
(gravaria o caminho do `current`) e, no checkout, com o binário velho, e prova ou falha nele desfaz a
atualização. Quem troca é a subida do servidor (`harness_setup::sync_startup`), depois da cópia dos hooks
renovada, e só a barra que já é do Hangar; falha vai ao log (`harness_startup_statusline_failed`). Preferência inválida não vira autorização
para sobrescrever a barra. Salvar só muda a preferência, não o comando atual.

## A barra de status em Node saiu (26/12/2026)

O `scripts/omniroute-statusline.js` ficaria só por uma versão depois da barra em Rust (01/12/2026, primeira versão
publicada com ela: 0.1.0.14102). Saiu com o `configure-statusline.cjs`, os testes e o job do CI: a máquina mais antiga em
uso estava na 0.1.0.14635. Sem o subcomando (binário velho no modo desenvolvedor, ou sem `hangar-server`), o instalador
avisa e segue sem mexer na barra.

**Quem desligou a atualização da barra** ficava de fora da troca da subida e continuaria apontando para o script apagado, com
a barra em branco e nenhum aviso. `claude_statusline::apply` troca mesmo com a preferência desligada, mas só quando o comando
é o do Hangar e o arquivo não existe mais: barra própria e cópia do script guardada em outra pasta ficam. A subida faz essa
troca em todas as contas, porque as do `CP_CLAUDE_CONFIG_DIRS` e as antigas sem marcador não copiam o arquivo da principal. O destino da
configuração compartilhada também deixou de avisar "atualize o Hangar" pela falta desse arquivo.

## Marketplace nativo com outro nome (07/09/2026)

o Claude Mem declara `thedotmack` no manifesto
Claude e `claude-mem-local` no do Codex. Nome do plugin + origem confirmada identificam o alias;
`registro.plugins` continua indexado pela fonte Claude, e `id_codex` acompanha o destino real nas
operações e na checagem de skills habilitadas. Não associar só pelo nome e não esquecer o destino
ao desabilitar: isso deixaria o plugin antigo executando. Mais de um alias possível é erro.

## Hook do `security-guidance` no JSON estrito do Codex (07/09/2026, PR #3)

o plugin 2.0.7
provocava dois erros medidos no Codex 0.153.4: `SessionStart` emite anúncio `async` + resposta
com `metrics`, e `Stop` também emite `metrics`. São extensões do Claude, recusadas pelo JSON
estrito do Codex. Só esse plugin recebe `codex-hook-json.py` (instalado em
`<codex>/.hangar-hooks/`); bloqueios, contexto e exit code são preservados, sem autoaprovar os
comandos novos. O PR também COPIAVA `~/.claude/hooks` inteiro pela área de importação e publicava
cópias com manifesto em `~/.codex/hooks` — mesmo bug que o `13ed4251` do mesmo dia já fechava com
symlink (`codex_hooks_arquivos`). Ficou o symlink, decisão do usuário: uma fonte só, sem cópia
pra envelhecer entre reconciliações. A parte de cópia foi retirada na integração do PR.

## Hooks em subpastas (07/09/2026)

`codex_hooks_arquivos` preserva o caminho relativo inteiro,
também ao atualizar cópias no Windows. A verificação anterior exigia o pai imediato `hooks/` e
ignorava `gitnexus/gitnexus-hook.cjs`: os comandos importados existiam, mas o arquivo não.
Captura de `hook/completed` no app-server confirmou falha nos dois hooks do GitNexus; execução
direta mostrou `MODULE_NOT_FOUND`, código 1. Homônimos na raiz não substituem arquivos de
subpastas; caminhos resolvidos fora de `hooks/` continuam excluídos. A restauração do arquivo
mantém o comando aprovado no Codex.

## Clone reduzido de marketplace no Codex (07/09/2026)

o clone completo do Claude Mem levou
44,09 s e trouxe 461 MiB nesta máquina; o atualizador nativo encerra o clone após 30 s. Clone
raso manual levou 12,44 s, mas o CLI não oferece `--depth`. A opção nativa `sparse_paths =
[".agents", "plugin"]`, no marketplace `claude-mem-local`, usa `--filter=blob:none` e checkout
das pastas necessárias: cadastro em 2,42 s, atualização em 3,21 s, mesma origem GitHub.
Essas pastas são específicas desse catálogo; não são padrão para marketplaces alheios.
O importador nativo considera opções de clone diferentes como outra origem, mesmo com a URL
igual, e recusava reimportar o plugin já instalado. O reconciliador agora dispensa a importação
quando nome e origem comprovam a instalação nativa, inclusive com alias; atualização, reparo,
habilitação e desabilitação continuam pela mesma esteira. Plugin ausente continua sendo importado.

## Avisos da reconciliação Codex (10/09/2026)

uma entrada MCP que já contém todos os campos
convertidos da fonte pode ser adotada mesmo com complementos locais (`tools`, timeout, variáveis
extras). O manifesto guarda só os campos da fonte; divergência em qualquer um deles continua
preservada com aviso. Um link pessoal que resolve exatamente para a skill descoberta, como o alias
antigo `~/hangar`, fica intacto e sem aviso, mas não é adotado como gerenciado: equivalência não
transfere propriedade. Falhas do CLI com código não zero, JSON inválido ou `errors` no JSON deixam
um diagnóstico privado em `<codex>/.hangar-diagnosticos/cli-<hash do comando>.log` (0600 no POSIX,
última falha por comando, caudas limitadas a 8 KiB por saída). O log do serviço mostra somente o
código e o caminho; stdout/stderr brutos podem conter tokens e não vão para ele. Em 10/09, o erro
de atualização do Claude Mem não reproduziu na nova tentativa: catálogo local e HEAD remoto
coincidiram e a reconciliação terminou `ok`, sem erros nem marketplaces pendentes. Isso comprova a
recuperação, não a causa da falha anterior, cujo detalhe não foi preservado pelo backend antigo.

## O que segura a abertura de uma sessão Codex é a TUI parada num widget, não a sincronização


(medido 10/09/2026, codex-cli 0.153.4 → 0.154.0). Com o CLI desatualizado a TUI abre com
"✨ Update available … Press enter to continue" ANTES do `thread/start`; sem thread não há
sidecar, e o app fica em "A conversa do Codex ainda não começou" para sempre (150 s medidos, sem
sidecar). O cartão de seletor pré-thread já existia (`menu_codex` + lista), mas só reconhecia o
rodapé "press enter to confirm" dos seletores de hooks/permissões — o do aviso de update é
"continue", e no pane estreito (terminal do celular anexado) a opção 1 quebra em 3 linhas, que
fechavam o bloco com 1 opção. Hoje os dois rodapés valem e continuação indentada sem número cola
na opção anterior. Escolher "Update now" pelo app funciona, mas o Codex SAI depois de atualizar e
o pane morre: a sessão some da lista e precisa ser criada de novo. A reconciliação custa ~20 s
quando roda (fingerprint mudou, 6 h do marketplace, ou 5 min após falha); em 10/09 ela rodou em
toda abertura porque o "auto-upgrade was in flight" do marketplace `ecc` contava como falha
(`fcdd382b`). Sem o aviso de update, a thread abriu em 21 s nesta máquina. Pendente, visto uma vez no
0.154.0: o seletor de hooks passou a desenhar SEM número (`›    Review hooks`), e `menu_codex`
exige `N.` — captura real do widget antes de mexer.

## Identidade durante a abertura do Codex (12/09/2026)

O provider escolhido na criação entra no ambiente do terminal como `CP_PROVIDER`, lido junto
dos panes. Enquanto nenhum processo de agente é reconhecido, essa escolha prevalece; depois,
o processo reconhecido permite a troca normal de provider. O registro não depende do backend
continuar vivo. A criação também descarta o snapshot anterior e retorna `tracked=false` enquanto
não há transcript.

O journal mostrou `hangar-2` aberta como Claude às 09:20:08 e reconhecida como Codex apenas às
09:20:12: o fallback chegou a servir um JSONL antigo. Em `hangar-3`, o primeiro histórico e SSE
receberam 404; a primeira lista já trazia a thread pronta e não disparava recuperação. O Chat
agora recupera esse 404 uma vez por transcript disponível, sem depender de observar a fase sem id.

Na integração sem mudanças, o teste com cliente simulado passou de três inventários e uma
detecção para um inventário e nenhuma detecção. Importação e atualização ainda renovam o
inventário. Isso mede chamadas evitadas, não ganho de tempo da abertura real.

## Instruções nativas (07/09/2026, PR #3)

`codex_instrucoes.py` prepara `AGENTS.override.md`
— nome que o Codex 0.153.4 lê no lugar do `AGENTS.md` da mesma pasta — como link para o
`CLAUDE.md` global (`<codex>/AGENTS.override.md`) e dos projetos registrados no `config.toml`; o
lançador prepara também os escopos raiz→cwd antes de subir o app-server. `CLAUDE.MD` é a segunda
opção. Sem permissão de symlink, usa cópia gerenciada que é
atualizada na próxima preparação. Isso INVERTE a decisão de 06/09 (bloco "leia o CLAUDE.md" no
`AGENTS.md`, custo de as regras não estarem no primeiro token): o bloco antigo sai com backup e o
`CLAUDE.md` inteiro entra no primeiro request — por isso `project_doc_max_bytes` sobe pra pelo menos
1 MiB, crescendo com as fontes conhecidas e preservando limite maior já configurado. Dois custos
aceitos pelo usuário: ~110 KB de contexto por sessão Codex, e um arquivo untracked na raiz de cada
repo com `CLAUDE.md` — o mesmo problema dos anexos de 31/08, mitigado aqui gravando
`AGENTS.override.md` no `.git/info/exclude` do repo (`_excluir_do_git`), que é local e não
versiona. Onde já existe `AGENTS.md` de verdade, ele deixa de ser lido pelo Codex (o override
substitui, não soma). Teste com CLI real captura a primeira requisição em servidor local, sem
modelo: global + projeto acima de 180 KB presentes, AGENTS preteridos ausentes. Projeto novo
aberto pelo IDE/CLI cru precisa ser registrado e reconciliado antes de ganhar prioridade sobre um
AGENTS existente. Sessões já abertas conservam o contexto inicial. Falha na preparação (override
pessoal sem fonte Claude, `config.toml` ilegível) não impede a TUI de abrir: sai aviso no stderr do pane.

**Decisão de 29/09/2026.** Ativar sincronização no menu Harness autoriza atualizar as instruções
do Codex a partir do Claude mesmo quando o destino divergiu do registro. O destino anterior é
guardado em backup restrito por conteúdo; fonte externa de um symlink não é modificada. A
preparação automática dos aliases também respeita o interruptor, inclusive pelo lançador.
Reconciliar manualmente continua sendo uma ação explícita, permitida com o interruptor desligado.
A falha observada foi um `ValueError` na preparação global: o `AGENTS.override.md` da instalação
principal diferia do hash registrado, e a rodada parava antes de atualizar skills. A alteração
de data sozinha não explica a falha. Regressões acrescentadas para fonte autoritativa, backup,
interruptor desligado, link externo e segunda preparação; testes não executados nesta tarefa.
Na conferência real, a integração principal concluiu com estado `ok`, sem erros; o override
passou a coincidir com o conteúdo expandido do Claude e com o hash registrado, com backup do
destino anterior. A skill `orquestrar-auto` foi instalada na principal.
O preparo da conta `jefferson-felizardo` também copiou as instruções e a skill; permaneceu
parcial pelos conflitos de origem dos marketplaces, com confiança dos hooks pendente. Essa
pendência não foi autoaprovada nem tratada como sincronização completa da conta.

## Preparo do Codex sem repetir etapas inalteradas

**Regra vigente.** Conferir inventário antes de materializar os recursos da conta. Separar as
assinaturas de instruções, plugins, fragmentos e skills; executar apenas categorias alteradas.
Falhas de plugins continuam visíveis e são reutilizadas por até 300 s quando fonte, destino e
CLI permanecem iguais; forçar atualização ou mudar o inventário invalida esse prazo. Confiança
pendente dos hooks é consultada separadamente, sem autoaprovação. Importação de memória ativada
continua passando pela etapa de fragmentos. Fonte e destino são reconferidos antes de guardar o
inventário validado; erro de validação não vira sucesso de cache.

**Conferência em 29/09/2026.** Na conta `jefferson-felizardo`, uma chamada real de preparação
levou 60,482 s antes da alteração. Após aplicar, a primeira rodada levou 50,127 s para preencher
os registros; as duas seguintes levaram 2,027 s e 1,017 s. Medição pelo tempo monotônico entre o
POST `/api/codex-contas/jefferson-felizardo/prepare` e o estado final, consultado a cada segundo.
São uma amostra anterior e duas posteriores com cache preenchido, não percentis nem promessa
para importação completa. O estado permaneceu parcial, com conflitos de plugins e confiança
pendente visíveis. Regressões foram acrescentadas para inventário, cache, aprovação dos hooks e
mudança de skill isolada; testes automatizados não foram executados.

## Perguntas assíncronas do Codex (11/09/2026, CLI 0.154.0)

`request_user_input_async`
chega como `agentMessage` com `delivery: "async"` e `questions`, não como pedido JSON-RPC
`item/tool/requestUserInput`. `async_questions.py` acompanha cada pergunta por thread/item/índice;
o `thread/resume` repõe o histórico antes de reaplicar eventos recebidos durante a leitura.
O backend acompanha também sessões recém-abertas pelo terminal. `pending_questions` alimenta os
avisos das listas e abas sem trocar `working` por espera; o formulário existente recebe a pergunta.
A resposta usa o mesmo `turn/start` da TUI, dirigido à thread original, com `> título\n\nresposta`.
Cada pergunta é independente, inclusive quando uma chamada contém várias. O eco da resposta local
não responde de novo outra pergunta com título igual. Provas com app-server/TUI reais e provedor
local falso confirmaram envio durante o turno, resposta após seu fim e recuperação após reconexão.
Limites nativos medidos: “Pular” só altera a memória da TUI, sem evento/histórico; uma resposta por
outro cliente não fecha o widget já aberto no terminal. O Hangar reconhece respostas do terminal
pelo histórico, mas não inventa confirmação de descarte.

Em 01/10/2026, com o CLI 0.159.3, a resposta do terminal passou a chegar em
`<send_user_message_question_reply>`, com uma lista JSON cujo `questionItemId` identifica a
ferramenta, a chamada e o índice da pergunta. Reconhecer apenas o título deixava a pergunta
pendente depois da resposta. O backend resolve esse formato pelo ID e mantém a leitura do
formato anterior para o histórico. A recuperação do histórico real confirmou zero perguntas
pendentes; os testes cobrem títulos repetidos, respostas em lote e resposta durante a leitura.

## Aviso de espera do Codex (11/09/2026, CLI 0.154.0)

o popup “Giving this request a little
extra thought” vem de `model/safetyBuffering/updated`, não de uma pergunta ou temporizador local.
`showBufferingUi` alimenta `codex_buffering` no estado compartilhado, exibido como aviso informativo
no web e no app nativo. O turno continua trabalhando; delta não vazio, mensagem completada, fim do
turno ou sinal `false` retiram o aviso. Eventos de outra thread/turno não o alteram. Reabrir o chat
preserva o estado no backend. Limite medido com CLI real e provedor local: um cliente novo não
recupera buffering por `thread/read`/`thread/resume`; reiniciar o backend perde o aviso já emitido.

## - `adapters/codex/` — one loopback WebSocket app-server per Codex sess

- `adapters/codex/` — one loopback WebSocket app-server per Codex session; the backend consumes
  structured JSON-RPC events while a `codex --remote` TUI for the same thread runs inside tmux.
  **Controles nativos do chat (07/09/2026, CLI 0.153.4):** `thread/read` e `thread/resume`
  informam `reasoningEffort`, enquanto `thread/settings/updated.threadSettings` usa `effort`.
  `thread/settings/update` compartilha modelo, esforço e `collaborationMode` com a TUI; o
  `turn/start` herda esses valores, pois reenviar o sidecar sobrescreveria uma escolha do terminal.
  `skills/list` fornece nomes e caminhos de entradas `UserInput` do tipo `skill`; o texto `/nome`
  permanece no histórico para reconciliar os ecos da fila. `turn/steer` exige `expectedTurnId`:
  uma orientação para um turno encerrado falha, preservando a mensagem. Contexto estendido usa
  `model_context_window=1000000`, com restauração do valor anterior e sem editar o catálogo;
  o Codex aplica `max_context_window` de cada modelo (Astra/Sol: 872000 nessa instalação).
  **Reconexão do modo (09/09/2026, revisão do PR #4):** `thread/read` não devolve
  `collaborationMode`, e uma conexão nova não recebe o retrato de `thread/settings/updated`.
  Prova com dois clientes do CLI real, sem inferência: o primeiro escolheu Planejar e o segundo
  não recebeu essa escolha. O último `turn_context` do rollout é histórico, não estado atual.
  Até uma notificação ou troca confirmada, o backend devolve `null` e o seletor mostra modo
  desconhecido. A descoberta do plano Claude acontece nas transições de estado, não a cada
  mensagem/ferramenta: cada chamada percorre o transcript inteiro.
  **O app-server é do PANE, não do backend** (`scripts/hangar-codex-tui`, o lançador único que o
  backend e o terminal chamam igual): ele escolhe a porta, sobe o servidor em segundo plano, roda a
  TUI em primeiro plano — nunca `exec`, que é o que o deixaria sem quem matar o servidor na saída —
  e grava `endpoint`+`app_pid` no sidecar junto de thread/rollout/cwd. O backend só se **liga**
  nele (`AppServerClient.connect`), conferindo o pid antes: porta de loopback é reciclada, e
  conectar só pelo endereço pode cair num processo alheio. Pid morto é sessão morta, não sessão a
  reconectar. Por isso criar sessão Codex passou a ser o caminho normal de criação (`registry.create`
  com `provider="codex"`, transcript vazio como Pi/Kimi) — não há mais `create_codex`. Duas armadilhas
  que sobram: o `codex` está no `_EXEC_PROVIDER` porque entre o pane nascer e o sidecar existir o pane
  cairia no default `claude` e seria casado com o transcript do Claude do mesmo diretório; e nessa
  janela `info.jsonl` é `None`, então tudo que deriva chave do transcript (`session_key`) tem que
  desviar — `session_key(None)` levanta `TypeError` e derrubaria a lista inteira, de todas as sessões.
  E uma terceira, medida em 04/09/2026: **a TUI só sobe depois de a porta do app-server aceitar
  conexão** (`_esperar_porta`). O `codex --remote` conecta UMA vez e, recusado, sai com 1 — o pane
  morre, o tmux imprime `[exited]` e o `hangar-codex` apaga a sessão em menos de 1s. Só aparece com a
  máquina carregada (load ~5 com suítes rodando): aí o servidor perde a corrida pro bind e a TUI
  chega antes. Com a máquina folgada nunca reproduzia, em nenhum terminal.
  **A fila de notifications do app-server tem UM consumidor por sessão** (`_bombear`, 04/09/2026):
  cada SSE é um ouvinte que recebe cópia dos `StateEvent`s, e o primeiro evento é o retrato do
  que a sessão já sabe (estado + status line). Antes, cada SSE lia a fila direto e o comentário
  dizia que "ainda convergem" — o contrário: `queue.get()` entrega cada delta a UM consumidor, e
  desktop + celular no mesmo chat mostravam metade da frase cada ("Faria em pequenas, o atual."
  no lugar de "Faria em mudanças pequenas, preservando o comportamento atual.", reproduzido com
  o `AppServerClient` real). E sem o retrato inicial, reabrir o chat no meio do turno deixava a
  tela sem estado nem contexto até a próxima notification — o que parecia "o Codex perdeu o
  contexto" com o rollout íntegro. A bomba morre com o último ouvinte (drain-on-complete
  continua acoplado a haver um SSE aberto, como antes).
  **O `rtk` no `hooks.json` do Codex passa por `scripts/codex-hook-allow.py`**: o rtk 0.43.0
  devolve `updatedInput` sem `permissionDecision` quando reescreve só um pedaço de um comando
  com `;`; Claude Code aceita, o Codex recusa a reescrita ("PreToolUse hook returned
  updatedInput without permissionDecision:allow") e roda o original. Só o rtk é embrulhado —
  um pipe em volta de outro hook esconderia o rc=2 com que ele bloqueia.
  **O provedor `command-code` que o `agentes_sync` grava no `config.toml` do Codex não serve ao
  Codex** (medido 04/09/2026): o gateway só tem `/chat/completions` — `/responses` é 404 em
  `/provider`, `/provider/v1`, `/v1` e na raiz — e o codex-cli 0.153.1 recusa `wire_api = "chat"`
  ao carregar a config. O bloco fica lá como promessa vazia; testar Codex noutro modelo hoje só
  com provedor que fale Responses API (a OpenCode fala, mas a conta estava sem saldo).

## Memória no primeiro pedido útil (13/12/2026)

O índice de abertura continua independente. A busca só começa no envio do primeiro
pedido útil. O servidor confirma a chave e o identificador da conversa, fixa o projeto,
a geração da beta e o turno e só guarda referências enquanto o resultado espera.
Ao recolher, confere de novo a autorização, o conteúdo e a revisão de cada nota.
Um pedido cancelado, encerrado, expirado ou de outra conversa não pode transferir
o resultado para a próxima. A consulta explícita continua disponível mesmo sem
canal de entrega automática.

As provas usaram CLIs reais com respostas locais simuladas. A contagem começa no
envio do pedido e exclui a inicialização. Os tempos são amostras únicas e não incluem
a latência do OpenRouter.

- No Claude Code 2.1.346, o `prompt_id` identifica o envio, o fim e o `PostToolUse`.
  A primeira chamada do modelo levou 26 ms com e sem beta no modo sem terminal, e
  41 ms sem beta e 44 ms com beta no terminal. O contexto chegou na segunda chamada
  aos 64 ms e 91 ms respectivamente. Com a primeira coleta ainda pendente, chegou
  aos 103 ms depois da segunda ferramenta. A CLI conserva o anexo técnico no JSONL.
  Ele não vira mensagem do dono, resumo ou texto do diário do Hangar.
- No Codex 0.177.3, `turn/steer` com texto vazio ainda gerou outra fala do usuário.
  `thread/inject_items` não limita a entrega por turno. Os hooks da conversa usam
  `turn_id`, preservam os hooks pessoais e enviam só referências geradas pelo servidor.
  Em stdio a primeira solicitação levou 101 ms sem hooks e 82 ms com hooks, com
  referência aos 156 ms. No WebSocket a primeira solicitação levou 268 ms e a
  referência chegou aos 554 ms. O teste do pool isolou duas chaves e uma conversa
  sem a beta. Resposta direta e interrupção não geraram outra mensagem.
- Pi 1.5.0 e omp 18.1.11 aceitaram uma referência no pedido ao provedor após o
  resultado da ferramenta, só no formato de chat comprovado. A partir do evento
  de envio, o Pi levou 35 ms sem beta e 108 ms com beta até a primeira chamada.
  No omp foram 67 ms e 150 ms. Esses tempos incluem a consulta local ao índice
  já existente. As referências chegaram aos 179 e 270 ms. O bloco não apareceu
  no histórico gravado. O Kimi 2.8.1 não entregou os formatos de contexto testados.
  Na [prova com conta real](#antigravity-conserva-o-contexto-injetado-na-retomada-13122026),
  o Antigravity 1.5.30 reproduziu os três códigos mesmo no turno seguinte, com os hooks
  já removidos. Os dois agentes mantêm a busca explícita.

## Índice privado na abertura (13/12/2026)

Com o Claude Code 2.1.346 em ambiente isolado e respostas HTTP simuladas, tanto na abertura
quanto na retomada, a requisição continha uma ocorrência do marcador de `CLAUDE.md`. Com a
beta desligada, havia também uma do marcador de `MEMORY.md` e zero do índice do Hangar.
Com a beta ligada, as contagens ficaram em zero para `MEMORY.md` e uma para o Hangar.
A injeção pelo envio do prompt podia reaparecer no histórico. Por isso só o evento
`SessionStart` entrega o índice ao Claude. O orçamento era de oito notas vigentes e 4.096 bytes
UTF-8, incluindo aviso de omissão e referências por ID; desde 15/12/2026 a abertura tem três blocos
e teto de 9.500 caracteres ([abertura em camadas](#abertura-da-memória-em-camadas-15122026)).

O lançador define `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1` antes da partida e conserva a escolha
herdada para relançamentos com a beta desligada. A reserva sem identidade confirmada não
pode receber o índice. O Hangar não altera os arquivos do Claude nem desinstala plugins.
Pi e omp usam a ponte da conversa principal e o Antigravity usa o hook de abertura.
O Kimi consulta sob demanda pela integração disponível na sessão; o Codex também consultava só
assim até 15/12/2026, quando passou a receber a abertura pelo `SessionStart`.

## Abertura da memória em camadas (15/12/2026)

A abertura passou a ter três blocos (Pessoal, Projeto e Conhecimento) e chega a todos os agentes
com a memória do Hangar. O teto é de 9.500 caracteres: o Claude Code aceita até 10.000 no
`additionalContext` do `SessionStart` e, acima disso, entrega ao modelo só uma prévia de 2.000.

- **Codex:** ganhou a abertura que não tinha. A configuração da conversa que o Hangar abre declara
  um hook `SessionStart` com o mesmo comando dos hooks de recall, prazo de 5 segundos (montar as
  três camadas demora mais que os 2 do recall) e o `trusted_hash` calculado sobre o JSON canônico do
  grupo. Toda origem pede a abertura (`startup`, `resume`, `clear`, `compact` e `fork`), porque cada
  uma começa um contexto novo para o modelo. O evento não tem `turn_id`; a saída usa
  `hookEventName: "SessionStart"`. O servidor guarda o que a abertura mostrou também para o Codex,
  e o primeiro pedido não repete essas notas.
- **Claude, Pi, omp e Antigravity:** recebem a abertura nova pelo mesmo caminho de antes (o hook
  de abertura do Claude, a ponte da conversa principal no Pi e no omp, o hook de abertura do
  Antigravity). O Kimi segue fora: não recebe `HANGAR_MEMORY_BETA` nem o MCP do Hangar.

Prova com o Codex 0.177.3, `HOME` e `CODEX_HOME` isolados e o modelo trocado por um servidor HTTP
local que só registra o pedido: o Codex confiou no hook pelo hash, rodou o `SessionStart` com o
payload do schema (`cwd`, `hook_event_name`, `model`, `permission_mode`, `session_id`, `source` e
`transcript_path`) e o texto devolvido chegou no pedido ao modelo.

## Memórias do Claude no Codex (11/09/2026, CLI 0.154.0)

**A memória do Claude só é detectada com uma CONVERSA ao lado dela, e não basta o arquivo existir.**
O `externalAgentConfig/detect` lê `~/.claude/projects/<pasta>/memory/`, mas ignora o projeto que não
tenha um `.jsonl` irmão. Medido no stage, mesmo projeto, um candidato por vez: só `memory/` →
`tipos=[HOOKS]`, memória 0; `memory/` + um `.jsonl` de 11 linhas contendo apenas `mode`, `attachment`
e `system` → memória 0; o mesmo com um de 27 linhas contendo `user` e `assistant` → reconhecido. Por
isso `copiar_memorias` leva o menor transcrito que tenha `"type":"user"`, e não o menor arquivo: o
menor era justamente o mais provável de ser uma sessão que abriu e nunca conversou. O caso real foi
o próprio `hangar`, 57 memórias copiadas e descartadas em silêncio, com a reconciliação terminando
`ok`. Esse silêncio é o risco permanente daqui, porque o critério do detector não é documentado:
por isso a importação compara o que copiou com o que `details.memory` devolveu (confirmado contra o
CLI: lista de strings com a chave de pasta sanitizada) e avisa a diferença, seja qual for a causa.
Transcrito todo do projeto seria 1.179 MB; um por projeto, escolhido por tamanho, 35 MB; escolhido
por ter conversa, 11,6 MB.

**A consolidação não roda abaixo de 25% de cota, e decide antes de gastar.**
`codex_memories_write::guard`: `skipping memories startup because Codex rate limits are below the
configured threshold min_remaining_percent=25`. A conta padrão desta máquina passou o dia em 12% e
nunca consolidou, o que parece defeito e é proteção. `account/rateLimits/read` lê a cota sem custo e
diz de antemão se vai rodar. O worker só sobe com a TUI; `codex exec` não o dispara.

**A memória só vale a partir da SEGUNDA sessão.** O `memory_summary.md` é injetado na abertura, então
a sessão que manda consolidar não enxerga o próprio resultado — duas verificações deram falso
negativo por isso antes de a sessão seguinte responder certo. A tela diz isso ao lado do interruptor.

**O índice injetado é truncado em 5.000 tokens.** É o teto que faz importar todos os projetos não
inchar o contexto: o corpo (`MEMORY.md`, `rollout_summaries/`, os resources importados) fica fora e
é lido por busca, com orçamento de 4-6 passos declarado no próprio prompt. Medido: sem memória, o
bloco não é injetado; com a memória desta máquina, 8.657 tokens contra 4.835 no mesmo prompt.

## Claude sem terminal vive num cano, não no backend (13/09/2026, CLI 2.1.270)

`adapters/claude_headless/cano.py` + `adapter.py`. O `claude -p --input-format stream-json` da
sessão sem terminal nasceu como filho direto do backend, com stdin/stdout em pipe. Consequência
medida: todo restart do backend (atualizar pelo app, `systemctl restart`, o restart de
desenvolvimento que acontece dezenas de vezes por dia) matava o processo; o `--resume` do prompt
seguinte recuperava a conversa, mas o turno em voo era interrompido e uma permissão pendente sumia
sem resposta. A sessão no tmux não tem esse custo — o pane é dono do processo, não o backend.

Dois desenhos foram considerados e um recusado:

- **Mover o adapter inteiro pra um "escravo" único** (todos os claudes num processo, backend
  cliente). Recusado por três motivos: o adapter é o código que mais muda (cada mudança
  reiniciaria o escravo e mataria as sessões do mesmo jeito); um processo pra N sessões é um
  domínio de falha pior que o tmux (uma exceção no laço de eventos derruba todas); e o protocolo
  ficaria largo (13 métodos, dois streams, prévia em pubsub de memória, cota, fila).
- **Um cano por sessão** (adotado). O que sai do backend é a parte que não muda: um script stdlib
  (~250 linhas) que sobe o `claude`, segura stdin/stdout e escuta num socket local (unix; TCP em
  loopback com token no Windows ou quando o caminho passa dos 107 bytes do kernel). O adapter,
  com toda a máquina de estado, fica no backend e reconecta. Sem replay de eventos: o cano vê os
  dois sentidos e sintetiza um **snapshot** do que está em aberto — última `system/init`, turno
  aberto (viu `user` sem `result` depois), `control_request` ainda sem `control_response` (a
  permissão pendente, literal), último `result` e `rate_limit_event`, cauda do stderr e o `rc`
  se o claude já saiu. Sem cliente, as linhas são descartadas; o snapshot carrega o que importa.

O que a sonda real confirmou, nesta ordem: sessão em modo `manual` pede permissão de `touch`;
`kill -9` no backend; backend novo religa (`aberto=True pendentes=1`) e a lista mostra
`awaiting_input` com a mesma pergunta; `Permitir` responde pelo cano; o turno fecha, o arquivo
existe, o status line traz custo e contexto (do `ultimo_result` do snapshot).

Armadilhas que custaram tempo:

- **`asyncio.open_unix_connection` tem teto de 64 KB por linha**, e o `control_response` do
  `initialize` passa de 100 KB. A leitura estourava com `ValueError`, o leitor morria com a
  exceção e o `wait()` do `finally` esperava pra sempre: sessão presa em `working`. Mesmo
  `limit=16 MB` que o subprocess já usava, e a leitura embrulhada em `try` — EOF ou erro viram
  "o cano sumiu", nunca leitor pendurado.
- **O cano nasce no escopo transiente do systemd** (`tmux._scope_prefix`), pelo mesmo motivo do
  tmux e do atualizador: sem isso o `systemctl restart` do serviço mata o cgroup inteiro, cano e
  claude juntos. Conferido em `/proc/<pid>/cgroup`: `run-p<pid>.scope`, fora do serviço.
- **Claude e cano no mesmo grupo de processos** (o cano é `start_new_session`, o claude não): matar
  o grupo pelo pid do cano mata os dois, e `close_sync` recebe o `meta` do sidecar (que o registry
  apaga antes) porque é nele que mora o pid — a sessão pode ser encerrada sem este backend jamais
  ter conectado nela.
- **Órfão mudou de sentido.** Antes, todo claude de backend anterior era órfão (marcador com o pid
  do pai). Agora órfão é só o cano cuja `HANGAR_CANO_KEY` não tem sidecar — os outros são de
  propósito, e o backend religa em todos na subida (`reconectar_todas`), senão a lista mostraria
  "ociosa" uma sessão parada numa permissão. Com o `hangar-server` de pé (dono único, 04/10/2026)
  quem abre os canos vivos é o Rust, ao entrar no modo `rust`; o `reconectar_todas` fica para o
  Python dono da porta (sem binário ou depois da desistência).
- **`makefile()` segura o socket**: fechar só o socket não entrega EOF ao outro lado. Cano e
  cliente de teste fecham os dois.
- **Cano de outra versão** (`versao` no snapshot): com a sessão ociosa o adapter reabre na hora;
  com turno ou permissão em aberto continua falando com o velho. O que nada resolve é atualização
  da CLI do Claude ou do próprio cano com sessão trabalhando — o processo tem que morrer; o portão
  é reabrir só ocioso.
- **Cliente novo substitui o ligado, em thread própria** (medido no Windows, 13/09/2026). O
  `servir` atendia em série: o segundo cliente conectava no TCP mas só recebia snapshot quando o
  primeiro saía, e `_conectar` desiste em 5s e `_spawn` dá `taskkill /T /F` no cano "mudo". Quem
  conectou foi a suíte do backend: os testes com `with TestClient(app)` rodam o lifespan, e o
  `reconectar_todas` leu os sidecars REAIS de `~/.hangar/claude-headless`. No log do backend,
  `hangar-2` 17:36:32, `hangar-3` 17:36:37, `hangar-5` 17:36:42 — 5s entre cada, na ordem dos
  arquivos, todos com `WinError 64`; o claude dessas sessões (pid 1012 na `hangar-5`) sumiu, e
  a `hangar-5` era a sessão que rodava a suíte, que morreu junto. O cano dela tinha sobrevivido ao
  restart do backend minutos antes (`cliente saiu 17:28:51`, `cliente conectado 17:28:58`), e o
  kill da sessão de teste pegou só a árvore dela. Os testes de cano pulavam no Windows (só socket
  unix); o de troca de cliente roda em TCP. Duas correções: `conftest` aponta `sessions._dir` pra
  pasta temporária na sessão inteira, e o cano atende cada cliente numa thread. Quem troca só
  derruba o socket antigo (`shutdown` acorda o leitor no Linux, fechar o descritor acorda no
  Windows); o `makefile` é fechado pela thread que lê dele — fechá-lo de fora, no Windows, espera
  o `readline` em curso segurando a trava que o leitor precisa.

## Claude sem terminal estaciona a sessão parada (13/09/2026, CLI 2.1.270)

O processo subia no primeiro prompt e ficava vivo enquanto o backend vivesse. A vigia do adapter
(`_vigiar_ociosas`, a cada 60s) encerra o de sessão parada há `_OCIOSA_S` sem turno, permissão,
pergunta, subida, drain, `/effort` pendente, troca de cano ou fila por entregar. O prazo de 65 min
fica acima da janela de 1h do cache do prompt: parada mais que isso, o próximo turno relê o
contexto de qualquer jeito, então religar não custa cota a mais. Não há campo parecido na tela de
Servidor, por isso é constante.

A prova real (haiku, prazo encurtado pra 20s, sidecar em pasta temporária) achou o furo que o
teste de unidade não pegava: a saída provocada por nós chama `saiu(None)`, o `returncode` fica
`None` e a sessão continua "viva" em `_sessions`. Sem SSE aberto pra tirá-la de lá, o prompt
seguinte encontrava a sessão morta, `deliverable` dava falso e nada subia. `_encerrar` (o que o
`_reabrir` já fazia) mata e tira da memória. Com isso: estacionou aos 21s, sidecar sem `cano`, o
prompt seguinte subiu com `resume=True` e respondeu a palavra combinada no primeiro turno.

## Claude sem terminal: Recarregar recicla o processo pra reler a config (16/09/2026)

Registrado o MCP `hangar` na conta, a sessão `hangar-2` (processo de 05:57) continuou sem as
tools: `/mcp` respondia "No MCP servers are configured", porque em `-p` a CLI lê `.claude.json`
só ao nascer e não tem reconexão. O único caminho que já existia era o `estacionar` dos 65 min.
`recarregar` faz o mesmo par (`_encerrar` + `acordar`, subida com `--resume`) na hora, atrás da
mesma guarda de ociosa da troca de modo. O motivo é calculado, não adivinhado: na subida o cano
guarda `config_marca` (sha1 do `mcpServers` do `.claude.json` + `settings.json` inteiro), e
`motivo_recarga` recalcula e compara (cache de 10s por sessão, porque o `state` sai a cada
evento). A primeira versão usava o mtime do `.claude.json` e disparou em toda sessão: o próprio
Claude Code reescreve esse arquivo a cada abertura (estatísticas, projetos), então "mudou depois
que o processo subiu" era sempre verdade. Prova numa sessão
descartável: motivo `None` ao nascer; `touch` no `.claude.json` → `config`; `POST /recarregar`
trocou o pid (633974 → 637293) e o motivo voltou a `None`; o prompt seguinte chamou
`mcp__hangar__quem_sou` e respondeu o próprio nome. Na tela o botão só aparece com motivo (pill
acima do composer); no menu "⋯" e na paleta ele fica sempre, bloqueado fora de ociosa.

## Claude sem terminal que não sobe: teto de subidas (13/09/2026, Windows)

Sessão com `engine` inexistente e prompt na fila gerou 179 quedas `rc=1` em cerca de 1 minuto. O
`_esperar_initialize` falhava, o `finally` drenava a fila, o `drain` chamava `send_prompt`, e ele
subia outro cano na hora. Agora `_spawn` conta subidas seguidas sem `initialize` bom: espera 5s e
depois 10s entre elas, e na terceira falha levanta `_SubidaEsgotada`. O `drain` marca a entrada
como `desistiu` ("não chegou — reenvie"), e o problema da última queda continua na faixa. A
contagem zera no `initialize` bom e no `acordar`, que só é chamado por ação do usuário.

A espera fica sob a trava de spawn, não no fim da subida. A primeira versão esperava só no
`_esperar_initialize`, e a prova real mostrou a segunda subida 0,7s depois da primeira: o drain do
SSE do chat aberto subia sem passar por lá. Outro furo da prova: `deliverable` dava verdadeiro pra
sessão com processo morto, então o `POST /input` chamava `send_prompt` direto, subia com a contagem
da subida anterior e segurava o request pela espera. Sessão morta agora não é entregável: o prompt
vai pra fila e o `acordar` sobe. Resultado medido: 3 subidas (0s, +6s, +17s), nenhuma nos 70s seguintes.

A faixa do chat mostra só a primeira linha do detalhe, e o detalhe começava com `rc=1`: a mensagem
`hangar-engine: motor 'motor-inexistente' não existe` nunca aparecia. O stderr vem antes, e o `rc`
no fim. O acento chegou íntegro (cano com fallback pra codepage do console).

## Push de "aguardando" do Claude sem terminal (13/09/2026, Windows)

O marcador `awaiting_input` era gravado e o loop pausava na hora, mas o push nunca saía.
`_do_notify_awaiting` lia o estado de `registry.list()`, que não calcula estado (sai sempre
`idle`); o teste de unidade forjava a lista já com `state`. Agora pergunta ao `snapshot` do
adapter. Prova real com VAPID temporário e um receptor local inscrito: o push chegou 4s depois da
permissão (1,5s de nova checagem + 2s de agrupamento).

O `vapid_subject` padrão (`mailto:hangar@local`) era recusado pelo `py_vapid` ("Missing 'sub' from
claims"): servidor com VAPID e sem `CP_VAPID_SUBJECT` não mandava push nenhum. Consertado em
10/10/2026 com o padrão `mailto:push@hangar.dev.br`; no mesmo dia o instalador passou a gerar o
par VAPID (`app/vapid_setup.py`), que nenhuma instalação recebia: sem ele o envio saía calado e o
celular nem se inscrevia.

## Pensamento em voo no Claude sem terminal (13/09/2026, CLI 2.1.270)

Medido com `claude -p --output-format stream-json --verbose --include-partial-messages` (sonnet,
esforço máximo): com `--settings '{"showThinkingSummaries": true}'` e sem ela, o bloco `thinking`
chega vazio — 15 `thinking_delta` sem texto e só a assinatura. No código da CLI, a exibição
explícita (`--thinking-display`) vence; sem ela, sessão não interativa não lê a chave. Com
`--thinking-display summarized` chegaram 127 pedaços, 1160 caracteres, e o bloco caiu com texto no
`.jsonl`. Então até esta data a sessão sem terminal nunca mostrava pensamento, nem com a chave
ligada. O adapter passa a flag quando `pensamento.ler()` é verdadeiro, na subida do processo.

O texto em voo não usa a prévia: a prévia vira bolha de resposta e é deduplicada contra o texto
do transcript. `fonte_pensamento` e `fonte_ferramenta` (a chamada cujo pedido o modelo ainda
escreve, com o input parcial) são fontes `PushPreviewSource` à parte, com eventos SSE `pensamento`
e `ferramenta`. O servidor limpa quando o bloco cai no `.jsonl`; o front espera o evento real do
transcript pra tirar de cena, com 3s de carência, senão abria um buraco entre os dois.

## Claude sem terminal: segundo `initialize` no mesmo processo (04/10/2026, CLI 2.1.289)

O Rust que abre um cano já inicializado reenvia o `initialize`, porque o snapshot do cano não
marca `initialized` (só reaplica o `system/init`). Medido com o CLI real (`claude -p` em
stream-json com `--permission-prompt-tool stdio`, Haiku, conta `.claude-02-200`, sem cano nem
backend): o segundo `initialize` responde `success` com o mesmo corpo do primeiro (244
comandos), tanto logo depois do primeiro quanto depois de um turno completo, e o turno seguinte
sai normal. Diferente do Codex, que recusa com `-32600 "Already initialized"`. Então a reabertura
no Rust não precisa de tratamento especial: a resposta marca a sessão entregável como no
primeiro. Se uma versão futura recusar, o sintoma é `headless_nao_subiu` com a frase do CLI na
faixa (`claude.rs`, ramo `initialize` rejeitado). Teste de regressão:
`reopen_of_initialized_cano_becomes_deliverable`.

## Codex sem terminal: o app-server é do cano (14/09/2026, codex-cli 0.154.0)

`adapters/codex/sem_terminal.py` + o ramo `headless` de `adapter.py`. A regra "o app-server é do
PANE" existia porque a TUI era quem o matava ao sair; sem TUI o dono passa a ser o mesmo cano do
Claude sem terminal (`claude_headless/cano.py`), com `codex app-server --stdio` como filho. O cano
ganhou rastreio genérico de pedido JSON-RPC (`method`+`id` do filho, limpo pela resposta do
cliente ou por `serverRequest/resolved`), e é isso que faz uma aprovação pendente sobreviver ao
restart do backend. Medido:

- `initialize` repetido no mesmo processo (backend religando) devolve `-32600 "Already
  initialized"` — tratado como sucesso.
- `thread/start` pelo cliente funciona; `on-request` + `read-only` gera
  `item/commandExecution/requestApproval` (com `reason`, `command`, `cwd`) e `{"decision":
  "accept"}` libera. Thread aberta por RPC que nunca teve turno não tem rollout e o
  `thread/resume` da reabertura falha com `no rollout found` — o adapter abre outra e troca o
  sidecar.
- `approval_policy = "untrusted"` foi removido na 0.154: o app-server sai na hora com `Error:
  approval_policy = "untrusted" is no longer supported`. Só restam `on-request` e `never`, por
  isso os três modos do app se distinguem pelo sandbox. Nesta medição (0.153) o sandbox não trocava
  ao vivo por RPC e trocar de modo reabria o app-server ocioso; desde 19/11/2026 a troca é pelo
  `thread/settings/update` (ver [permissão do Codex sem terminal troca ao vivo](#permissão-do-codex-sem-terminal-troca-ao-vivo-19112026)).
  `approvalPolicy` vai em cada `turn/start`.
- Sonda real: turno com aprovação pendente → `kill -9` no backend → religou no mesmo cano
  (`pendentes=1` no snapshot) → `Permitir` pelo app → o comando rodou e o turno fechou. Sem
  resposta, o pedido ficou em aberto por 16s sem ninguém decidir por ele.
- Um cliente por cano: um segundo backend (ou sonda) apontando pro mesmo sidecar rouba a conexão
  do primeiro, que vê `conexao encerrada`. Sonda com o serviço no ar precisa de pasta de sidecars
  própria.

Fora do escopo por enquanto: renomear uma sessão Codex sem terminal (a rota passa pelo tmux),
sincronização de conta secundária na subida (segue os gatilhos existentes) e o botão de trocar
terminal ⇄ sem terminal, que é só do Claude.

## Identidade e permissão no Codex sem terminal (14/09/2026)

Revisão posterior: a troca de sandbox religa no cano sem reiniciar e confirma o estado antes de
encerrá-lo. Estado desconhecido, inclusive depois de uma reconexão pelo monitor, mantém o processo
e a permissão. A consulta inicial do Composer não pode sobrescrever uma leitura ou troca mais
recente confirmada pelo popover.

O Codex associa a confiança dos hooks à posição no arquivo. A reconciliação preserva posição e
agrupamento dos hooks inalterados: retirar os importados e reapendê-los após o `guard_tmux`
deslocava seus índices, e `hooks/list` passava a informar `modified`. Isso também impede a execução
no headless. A confiança já invalidada requer aprovação nativa explícita; o Hangar não regrava
`trusted_hash` para contornar essa aprovação. `exec_command` chega aos hooks como `Bash`, portanto
o nome da ferramenta não era a causa desse problema.

Scripts executados dentro de uma sessão sem terminal recebem `CP_SESSION_KEY`; o nome atual vem do
sidecar que contém essa chave. O Claude já fazia isso em `~/.hangar/claude-headless/`. O Codex
exportava apenas `HANGAR_CANO_KEY`, enquanto `hangar-preview` e `hangar-send` só procuravam o
diretório do Claude; ambos caíam no fallback de tmux, que não existe nesse modo. O Codex passou a
exportar a chave comum e os dois CLIs procuram também `~/.hangar/codex-sessions/`; eles ainda
aceitam `HANGAR_CANO_KEY` para as sessões abertas antes da atualização. Os testes usam sidecars
temporários e confirmam que rename/ausência de tmux não muda o nome resolvido.

O modo de permissão do Codex sem terminal é o `permission_mode` do sidecar; ausente significa
`Full Access`, igual à sessão Codex com terminal. A leitura é segura durante um turno porque não dirige `/permissions` nem reinicia
o app-server. A troca continua recusada durante o turno, pois mudar o sandbox exige reabrir o cano.
O formulário agora oferece os três modos e envia a escolha na criação; o Composer carrega o valor
na montagem e o mostra também no layout compacto do PWA.

## Voz ao vivo no hangar-server (10/10/2026)

(`crates/hangar-server/src/voice/`, codex-cli 0.160.1.) A voz saiu do aparelho para o servidor:
`call.rs` conduz a chamada com o `codex app-server` do servidor, `controller/` aplica as regras e
as ferramentas de sessão, `hub.rs` guarda a única chamada do servidor, `routes.rs` serve
`/api/voice` e `/api/voice/settings`, `protocol.rs` define as mensagens, `machines.rs` fala com a
API HTTP deste servidor e com os peers, e `settings.rs` lê a trava e grava as escolhas. Substitui a
voz por sessão do web (ver [superado](superado.md#voz-codex-no-web-por-sessão)) e o organizador
que rodava dentro do nativo; as regras das entradas abaixo seguiram junto para o servidor.

- **Áudio no aparelho.** O aparelho cria a oferta WebRTC e manda ao servidor, que a entrega ao
  `thread/realtime/start` e devolve a resposta (`sdp`). A latência percebida não muda: o áudio vai
  direto do aparelho à OpenAI.
- **Clientes.** Nativo (`desktop-native/src/voice/mod.rs`, cliente fino com as cinco ferramentas de
  tela: `switch_session`, `hangar_actions`, `hangar_action`, `read_screen`, `click_screen`) e PWA
  (`frontend/src/lib/liveVoice.ts`, `liveVoiceStore`, `LiveVoiceButton`/`LiveVoiceSheet`, só nas
  vistas de celular, só com `switch_session`). O app Expo não tem a voz.
- **Só o dono.** A voz fala com o computador inteiro, então convidado nunca entra, nem com login
  próprio. Pelo Connect, `voicesock.py` liga o socket do dono à rota privada do Rust.
- **Passagem de chamada (provada em 10/10/2026, conta Codex padrão).** Teste descartável no nativo,
  `app-server` real, uma thread do organizador e dois `thread/realtime/start` nela, cada um com oferta
  WebRTC nova e nenhum par conectado (sem microfone nem alto-falante). Rodada 0 com
  `includeStartupContext: false`, rodada 1 com `true`, 3 s entre elas; rodou duas vezes, mesmo
  resultado.
  - Rodada 0: `ok` do `start` → `thread/realtime/started` → `thread/realtime/sdp`, ~0,7–0,9 s após
    o pedido.
  - Rodada 1, com a rodada 0 ainda aberta: a mesma ordem, ~3,8–7,1 s após o pedido. Nenhum
    `thread/realtime/closed` da conversa anterior chegou ao cliente; o único `closed`
    (`reason=requested`) veio depois do `thread/realtime/stop` final. O `realtimeSessionId` é o id da
    thread nas duas rodadas e não distingue uma conversa da outra.
  - Por isso a troca se reconhece pelo `started` + `sdp` novos, e o par WebRTC antigo é do cliente.
  - **Não conferido:** se o contexto falado passa para a segunda conversa ("meu número é sete" →
    "qual é meu número?") e se as instruções iniciais se repetem no histórico a cada reinício; nem a
    ordem com um par WebRTC conectado de verdade na rodada 0. Fica para o uso real.
- **`dynamicTools` só no `thread/start` (medido em 10/10/2026).** `thread/settings/update` com
  `dynamicTools` respondeu `ok` com `{}`, mas `ThreadSettingsUpdateParams` no esquema
  (`codex app-server generate-json-schema --experimental`) não tem o campo, e ele é ignorado sem
  erro. Só `ThreadStartParams` aceita `dynamicTools`: catálogo novo exige thread nova. Daí o
  catálogo fixado pelas capacidades do primeiro dono; um dono posterior sem a ferramenta recebe a
  recusa do servidor.
- **Custo.** O servidor ganha um `app-server` por chamada ativa; o nativo deixou de abrir o seu.
- Encaminhamentos `<realtime_delegation>` continuam reconhecidos só na apresentação
  (`parseRealtimeDelegation` no core): cabeçalho "Conversa de voz", pedido no corpo e envelope
  integral nos detalhes. Não usar `parsePeerMessage`, que também decide tráfego de pares.

## Voz no app nativo

(Até 10/10/2026 o organizador e o `app-server` rodavam no nativo; hoje rodam no servidor, ver
[voz ao vivo no hangar-server](#voz-ao-vivo-no-hangar-server-10102026). Áudio, WebRTC e eco
continuam no aparelho.)

(`desktop-native/src/voice/`, `app/voice_ui.rs`, 07/10/2026): a voz roda no nativo, segue a sessão
aberta na tela (Claude ou Codex) e fala pela conta Codex desta máquina; backend e Python não mudam.
O nativo abre um `codex app-server` local (stdio, JSON-RPC em linhas; PATH do filho refeito por
`refreshed_path`, senão o atalho do npm/fnm sai sem `node`) e uma thread efêmera organizadora com
quatro ferramentas: `read_session` (a conversa que o nativo já tem em memória), `send_to_session`
(pela mesma rota do composer, na sessão da tela no instante do envio), `hold_request` e
`discard_request`. Envio direto; "espera/não manda ainda" segura o rascunho. O prompt sozinho não
segura fragmento (já falhou no web): todo envio espera 1,5 s e é cancelado se o usuário voltar a
falar; pedido com menos de 3 palavras é recusado. O transporte `websocket` do realtime foi recusado
com login ChatGPT no CLI 0.160.1 (`realtime conversation requires API key auth`), então o áudio é
WebRTC do próprio nativo: `str0m` 0.24.1 como ofertante + `opus-rs` 0.1.37, provado conectando em
1,5 s e recebendo fala (48 kHz mono, quadros de 20 ms); sem `Connected` em 10 s a chamada falha
(UDP bloqueado não dá erro, só não conecta). Eco: `sonora` 0.2.0 (AEC3 em Rust puro, o mesmo do
`codex-voice-host` da OpenAI), 36 dB de eco removido em sinal sintético com a voz local a −1,1 dB.
O `codex-voice-host` empacotado no Codex usa protocolo interno sem documentação; não é base.
O tempo de silêncio que encerra a fala é fixo no Codex (`server_vad`). `appendSpeech` parafraseia;
`appendText` sozinho não fala (aviso de troca de sessão vai por `appendSpeech`). Mídia antes do
`Connected` é descartada pelo str0m. Eventos da voz levam número de chamada e passam antes do filtro
de conexão do app: trocar de servidor não deixa ferramenta sem resposta. Resposta da sessão é
deduplicada por id de evento; sessão que recebeu pedido e saiu da tela tem a resposta lida pelo
histórico quando a lista mostra que ela parou. Gate da época: `codex_voice_beta` do servidor local
(loopback) e `codex` encontrado.

## Voz: modo Planejar

(`desktop-native/src/voice/organizer.rs`, hoje `crates/hangar-server/src/voice/organizer.rs` e
`plan.rs`; 07/10/2026, Codex 0.160.1): a voz tem dois modos, trocados
pela chave do painel ou falando ("vamos planejar", "volta pro direto"). **Direto** é o de antes: o
pedido completo vai à sessão. **Planejar** não manda nada até o fim: o organizador escreve e
reorganiza um plano (objetivo, decisões, pendências, pesquisas com fontes) em
`~/.hangar/voz/planos/<sessão>-<AAAA-MM-DD-HHMM>.md`, gravado por tmp+rename atômico, e o painel
mostra o plano crescendo.

**Opção C.** O organizador pesquisa na internet (`web_search: "live"`), lê o projeto só para
leitura (thread em sandbox `read-only` com `approvalPolicy: never`) e pergunta à sessão o que só ela
sabe. Provado: `thread/start` aceita `web_search: "live"` (a pesquisa de fato não foi exercitada
na prova); com `environments: []` o modelo fica sem shell, então a chave saiu; sem ela, `ls` roda
sem pedir aprovação; escrever fora do cwd falha com "Read-only file system". Isso foi provado só no
Linux: no Windows `features.shell_tool` fica `false` até o sandbox ser provado lá, e o modo mantém
pesquisa na web e `ask_session`, sem leitura de código.

**Regras de segurança.**
- `finish_plan`, `ask_session` e `set_mode` só valem a partir de turno falado; a resposta da sessão
  que volta ao organizador não conta como fala.
- `finish_plan` tem dois passos: arma, e só confirma noutro turno falado. A voz lê o resumo e o
  usuário escolhe entre "leia e execute" e "escreva o plano de implementação a partir dele"; sai um
  único pedido apontando o arquivo.
- `send_to_session` e `hold_request` são recusados no Planejar.
- `ask_session` responde logo ao organizador; a resposta da sessão volta como turno marcado
  `[RESPOSTA DA SESSÃO À PERGUNTA]`, com prazo de 10 min, e não é falada como resultado.
- O plano é preso à sessão para a qual nasceu; sessão em outra máquina recebe o plano inline, já
  que o arquivo é local.

**Envio só após silêncio do microfone.** Só a espera fixa de 1,5 s gerou envio duplicado: duas
falas no mesmo turno, envios às 18:29:06 e 18:29:15. Agora o envio sai depois de 1,2 s de silêncio
do microfone, com teto de 8 s.

**RTP.** O pacote solto inicial que a OpenAI manda é descartado pelo `RtpStart`; a reserva de áudio
é de 240 ms porque o socket mostrou buracos de 66 a 190 ms com o laço rodando em 12 a 52 ms.

**O shell lê fora do projeto, e fica assim (decisão do Jefferson, 07/10).** Medido: `ls ~/.ssh` lista
10 entradas e `~/.codex/auth.json` é legível (conteúdo não impresso). A proteção é só a linha do
prompt ("leia só dentro da pasta do projeto; nunca abra credenciais"). Motivo: a sessão roda na
mesma máquina, com o mesmo acesso e com internet; restringir só o organizador não muda o risco.
Descartados: ferramentas de leitura restritas à pasta e desligar a pesquisa com o shell ligado.

## Voz: assistente que conversa

(`desktop-native/src/voice/`, hoje `crates/hangar-server/src/voice/`; 09/10/2026, Codex 0.160.1.) Numa chamada do Jefferson (diário de 09/10,
13:42–13:46) a voz falhou três vezes:
- 13:43:02, `realtime answered without delegation`: a voz respondeu "não consigo ler a tela" sozinha.
  O prompt dela só dizia "não invente acesso à tela" e não dizia o que o organizador lê.
- 13:44:27, `send_to_session` com um pedido de "analisar e planejar a migração comigo": o prompt
  definia o organizador como despachante, o Planejar só entrava com a palavra "modo" e o envio não
  tinha trava no código.
- Toda fala chegou duas vezes ao organizador (13:43:09 e 13:43:11; 13:44:23 e 13:44:30). Por isso a
  confirmação de envio foi repetida.

**Medido na fonte do Codex 0.160.1.**
- O v3 é o GPT-Live (`gpt-live-1-codex`), e não há v4. O `session.update` só aceita os ajustes de
  delegação: o `turn_detection` que derrubava a chamada é recusado por construção.
- Cada `delegation.created` vira uma entrada do organizador, sem descartar repetida. O
  `handoff_request` sai em `thread/realtime/itemAdded` depois da entrada.
- Com `clientManagedHandoffs: false` e o modo `thinking`, toda mensagem do organizador é falada,
  inclusive as do meio do turno. O `bemTags` exige cabeçalho entre colchetes; sem ele, tudo vira fala.
- `serviceTier` (`priority` = Fast) vale em `thread/start` e `thread/settings/update`, e os turnos
  delegados usam o da thread. `null` volta ao normal.
- `ephemeral: false` põe a thread no `codex resume`.

**O que ficou.**
- O prompt da voz segue o guia de prompting do GPT-Live (escuta, interrupção, quando delegar) e lista
  o que o organizador faz.
- O organizador conversa por padrão e entra no Planejar quando a pessoa quer planejar junto.
- `SendConsent` faz a trava do envio. A fala repetida (mesmas palavras, ou trecho seguido de 3 ou
  mais palavras da anterior, em 30 s) não cancela envio pendente, não reabre pedido de envio e recebe
  `turn/steer` com `[NOTA DO HANGAR]`. Fala curta só repete se for igual: comparar por caractere
  engolia um "sim" depois de "corrige a simulação".
- `delegationAckFiller` e `backendReasoningStatus` ficaram ligados.
- Velocidade por modo no card, e o card mostra o modelo, o esforço e a velocidade que a thread usa
  de fato.
- `follow_session` põe a sessão na vigia a cada leitura da lista.
- O `read_screen` tenta de novo após 400 ms, porque o retrato é do quadro anterior: o cartão aberto
  no mesmo instante não estava nele. A falha volta só ao organizador.
- A thread continua efêmera: os bastidores ficam no card, sem poluir o `codex resume`.

**Segunda chamada (09/10, 14:54–15:01).**
- **O que a voz falou sem dever.** O aviso de troca de sessão (caminho da pasta, "nunca grave no
  projeto") e o de modo iam por `thread/realtime/appendText`, e na v3 texto sem canal é falado. Agora
  vão ao organizador por `turn/steer` com `[NOTA DO HANGAR]`, no turno da próxima fala.
- **Processos.** O shell do Codex roda no bubblewrap com `--unshare-pid` (0.160.1). Só vê os
  processos dele, e o `read-only` faz o mesmo. A única saída é o `danger-full-access`, que também
  tira o limite de escrita. Por isso a ferramenta `observe_system` roda fora do Codex, hoje no servidor (`voice/observe.rs`, `sysinfo`, só o
  recurso `system`): ela dá CPU, memória e processos, não lê o ambiente dos processos e mascara
  segredos na linha de comando.
- **Ação de tela.** O `hangar_action` tem lista fixa. O `click_screen` clica por id da árvore de
  acessibilidade (`Window::a11y_click` no GPUI vendorizado), recusa desabilitado e coberto, e pede o
  sim (`ConfirmGate`) em botão de apagar, enviar, parar, fechar sessão e afins.
- **Subagente.** O `spawn_agent` falhava sempre: o catálogo dos modelos GPT-6 liga o multi-agent v2
  mesmo com `features.multi_agent=false`, e o filho copia o histórico gravado, que a thread efêmera
  não tem. Agora vai `agents.enabled=false`.
- **Áudio.** Houve falta de áudio em 46 de 85 janelas, sem perda de pacote no decodificador e com o
  laço abaixo de 30 ms quase sempre. Os intervalos de 120–350 ms são os mesmos no socket e na
  entrega. O diário não separava perda, atraso da rede e silêncio que o servidor não manda, então o
  resumo ganhou `lost`, `late_max_ms`, `skipped_max_ms` e `speech_underruns`. Medição seguinte
  (`native.log` do notebook, 09–12/10, 4.848 janelas): corte audível em 237 (~5%), laço em 13 ms na
  mediana dos cortes e `late_max_ms` de 151 ms na mediana (pico acima de 700 ms): é atraso da rede,
  não o app. Correção (14/10): a reserva começa em 240 ms e cada corte audível a aumenta em 80 ms, até
  400 ms, pelo resto da chamada (`grown_prime` em `audio.rs`); o resumo mostra `prime_ms`. Rede boa
  não paga espera maior. O Codex não tem parâmetro de áudio no `thread/realtime/start` (conferido na
  0.160.1 e na 0.162.1).
- **Troca entre máquinas.** Sessão com o mesmo nome em duas máquinas aceita a máquina na fala
  ("hangar lá no PC X", `X::hangar`, "hangar (máquina X)"). "Seção" conta como "sessão" na trava de
  troca. O "isso" depois da pergunta "qual?" vale só para uma das sessões oferecidas, por 1 min.

**Jev na voz (opcional).**
- **Medição.** Pelo OpenRouter, o Jev acertou 10 de 10 falas (troca, ação de tela, mandar, conversa,
  segurar, fala solta). Média de 567 ms, máximo de 787 ms. O organizador levou 16 s para a mesma troca.
- **Configuração.** A chave, o endpoint e o modelo são os da tela do Jev (`runtime-config.json`). O
  modelo `typesafe/jev-latest` não existe no OpenRouter: na recusa ("does not exist") a voz tenta uma
  vez `typesafe/jev-1.13-20260917` e fica com ele.
- **Fluxo.** Cada fala nova vai ao Jev em paralelo ao organizador. Só certeza ≥ 0,9 age:
  - troca de sessão, que ainda passa pelo `switch_asked`;
  - ação de tela da lista fixa;
  - "mandar", que abre a trava de envio;
  - conversa, "segura" ou fala solta, que trancam o envio daquele turno.
  - Quando a tela já agiu, o organizador recebe uma `[NOTA DO HANGAR]` no mesmo turno.
- **Sem o Jev.** Sem chave, com erro ou com dúvida, nada muda: as palavras, a confirmação e o
  organizador decidem como antes.
- **Calibragem da certeza (teste de 09/10, 17:58–18:01).**
  - **O que falhou:** com 0,9 no destino, o Jev deixava passar trocas que acertava. "vai pro voz" veio
    com destino 0,89, 0,63 e 0,59.
  - **A régua agora:** troca exige destino 0,65 e intenção 0,7; ação de tela, 0,7 nas duas. A trava
    `switch_asked` continua por cima, então nenhuma troca acontece sem o pedido falado.
  - **Mandar e trancar envio ficam em 0,9:** erro ali manda trabalho para a sessão.
  - **O que o Jev recebe:** as últimas falas da conversa (a transcrição da delegação) e instruções de
    nome parcial. Com isso "vai pro Voz" foi a 1,00.
  - **A trava de troca** passou a ler as palavras do usuário na transcrição, e não a paráfrase da voz.
  - **Sim à oferta da voz (teste de 09/10, 19:16 e 19:17).** "Quer que eu volte para voz-entendimento?"
    seguido de "sim, volta pra lá e avisa ela" era recusado duas vezes com `not asked`: a fala não tinha
    o nome. O Jev via a troca com certeza 1,00, mas o destino com 0,00 ("lá" não tem nome); na segunda
    vez tinha 0,66 e a trava o barrou também. Agora a trava (`switch_requested`) aceita também um sim
    ou um verbo de ir dito logo depois da última fala da voz, quando essa fala oferece ir para aquela
    sessão. Negativa ("não", "espera", "deixa"), oferta com alternativa ("X ou Y?"), fala da voz que só
    cita a sessão e oferta já seguida de outra fala da voz não valem. O Jev sem destino usa a sessão
    oferecida, se for uma só.
  - **Envio para várias sessões e pedido dirigido (chamada de 09/10, 19:33 e 19:34).** "Pergunta pra ela…" era
    recusado (`pergunta` não era verbo de envio, e a voz repassou a fala antes do "pede pra ele"); e "manda pra
    HCC-Rust plano… e manda pra voz entendimento" entregava o primeiro e recusava o segundo, porque o primeiro
    envio gastava o pedido. Agora:
    - verbo de comunicação (pergunta, avisa, informa, conta, passa, fala, diz, explica) vale como pedido quando
      vem com o destinatário ("pra ela", "a sessão", o começo do nome de uma sessão); "pergunta pra você", "me
      conta" e negativa continuam conversa;
    - o pedido vale para o turno: um envio por sessão que o usuário autorizou, quantas forem. Autorizar
      (`send_target_authorized`) é ele citar a sessão na própria fala, dizer sim à voz que perguntou "mando
      para a X?", ou ela ser a da tela; a voz só citar a sessão não conta, e quem escolhe o destino nunca é o
      organizador. Vale desde o primeiro envio. Sessão não autorizada e a mesma sessão duas vezes são recusadas
      (a tela confere também pela sessão resolvida); envio que não saiu (pedido curto, recusa certa) libera a
      sessão para o reenvio;
    - a espera de 1,5 s é por destino (`SendGate`): pedido novo só substitui o que ia para o mesmo lugar, e a
      troca de tela só derruba o pedido sem destino;
    - envio recusado por falta de pedido seguido de uma fala que o completa leva uma `[NOTA DO HANGAR]` ao
      organizador para tentar de novo, sem perguntar;
    - na recusa, o diário registra só contagens (palavras, verbos de envio, verbos dirigidos, sessões citadas).
  - **Nome parcial ou aproximado.** "HCC" casava com cinco sessões (hcc-rust-plano e os executores e revisores
    dela) e a troca parava. A resolução do Hangar agora aceita palavra aproximada ("setting ux", uma letra a
    mais ou a menos) e, quando várias casam, desempata nesta ordem: a única no contexto (citada na conversa,
    acompanhada, falada há pouco, a da tela quando não é troca); a raiz da família (o nome do qual as outras são
    continuação). Sem isso, continua ambíguo e a voz pergunta. A trava de troca segue exigindo o pedido falado.
    O desempate vale só para trocar e acompanhar, que se desfazem com outra fala; enviar, agrupar e fechar
    perguntam qual sempre que o nome casa com mais de uma.
  - **Edição liberada só por pedido a ele.** "Você/mesmo" conta só colado ao verbo de conserto ("corrige você
    mesmo", "você ajusta"); "faz" e "muda" saíram da lista: "o que você faz?" liberava acesso total por 45 s.
    Acesso completo que não fecha recusa novas edições até a chamada acabar.
  - **Eco do organizador:** se ele pede a troca que o Jev acabou de fazer (até 20 s depois), recebe
    "já trocou, termine calado", em vez de "já estou nela", que ele falava como se trocasse agora.
- **Troca por voz pergunta antes de resumir.** Depois de trocar por voz (Jev ou organizador), a voz
  pergunta "quer um resumo do que ela fez por último?" e só lê a sessão com o sim. Não pergunta se
  falou dela nos últimos 15 min: resumo, leitura ou resposta falada, e a própria pergunta também
  conta. Troca por clique continua calada. Pedido do Jefferson: trocar pode ser só para ir até lá.

**Destino do Jev: uma regra para todos os usos.**
- A regra está nas cópias listadas em [plataforma.md](plataforma.md) ("Uma configuração do Jev…"); quando esta nota foi escrita
  eram cinco: `runtime_config.destino_jev` (Python, já apagado),
  `crates/hangar-server/src/voice/jev.rs` `destination` (voz no servidor),
  `desktop-native/src/app/server_config.rs` `jev::destination` (tela do nativo),
  `destinoDoJev` do `shell/jev_objetivo.cjs` (CLI fora de sessão) e
  `crates/hangar-runtime/src/runtime/codex_launch.rs` `jev_destination` (ambiente do Codex que o Rust lança).
- Vai ao OpenRouter quando o endereço é dele ou, sem endereço, quando a chave é dele (`sk-or-`).
  - Modelo vazio vira `typesafe/jev-1.13-20260917`, porque o OpenRouter recusa o nome da TypeSafe.
  - `typesafe/jev-latest` ganha o `~`: só `~typesafe/jev-latest` existe lá, e sem o til ele responde
    400 "does not exist".
- Na TypeSafe, vazio fica vazio: cada cliente usa o seu padrão.
- **Controle do Windows.** O `computer` mandava a chave do OpenRouter ao endereço fixo da TypeSafe e
  recebia 401. Agora a entrada do MCP e o ambiente do `computer` da voz levam `JEV_ENDPOINT` e
  `JEV_MODEL` da chave. O hangar-computer-control lê os dois (`motor_real.rs`, com a TypeSafe só
  como padrão quando vêm vazios) e escolhe o formato do pedido pelo endereço:
  `url.contains("openrouter.ai")` em `crates/hcc-laco/src/jev.rs`. (Corrigido em 13/11/2026: esta
  entrada dizia que o hcu tinha a TypeSafe fixa no código.)
- **Tela do Jev no nativo (uma chave).**
  - A caixa "Chave do Jev" mostra o provedor que sai da chave e o modelo em três botões: o
    recomendado (vazio = padrão do provedor), "Sempre o mais novo" e "Outro", que abre o Avançado.
  - O Windows ganhou "Usar a mesma chave" (`jev_windows_mesma_chave`). Sem escolha gravada, ela vale
    ligada só quando o Windows já tem a mesma chave da geral: copiar sem pedido levaria uma chave do
    OpenRouter a quem só fala com a TypeSafe, como já dizia o
    `test_windows_key_reads_legacy_settings_without_copying_global_key`.
  - A cópia só acontece quando a pessoa mexe na chave geral ou na opção.
  - Os rótulos que a tela web também usa não mudaram.

- `adapters/kimi/` + `hooks/kimi_state_hook.py` + `kimi_hook_installer.py` — Kimi Code runs in the
  same tmux-native shape as Pi: TUI in the pane, chat from
  `~/.kimi-code/sessions/<wd>/<session_id>/agents/main/wire.jsonl`, state pushed by hooks in
  `~/.kimi-code/config.toml` (no pane scraping for state). The pane↔session link is the hook's
  ticket (`~/.claude/.hangar-kimi/<pane>.json`) — the CLI has no caller-chosen session-id.
- `sse.py` — merges the above into the SSE stream. `api.py` — FastAPI routes. `auth.py` — bearer token / `cp_token` cookie.
- Also: `pqueue.py` (durable input queue), `preview.py` (live in-flight block), `askquestion.py`
  (native AskUserQuestion stepper), `uploads.py`, `git_ops.py`, `workflows.py`,
  `model_picker.py`, `config.py`, `fs.py`, `hook_installer.py`.

Frontend (`frontend/src/`): `screens/` (Chat, Board, …), `components/` (MessageList, NavBar, Composer,
bubbles, sheets, Spinner/Lottie, …), `lib/` (`api.ts` SSE client, `activity.ts`, `markdown.ts`,
`format.ts`, `types.ts`), `app.css` (design tokens + shared keyframes).

## Voz: envio sem trava de palavras (11/10/2026)

Na chamada de 11/10, 13:28, o usuário falava da sessão permissions-codex e disse "manda pra ela um
resumo…": recusado por não citar o nome. A voz perguntou se podia mandar, ele disse "Pode": recusado
como sem confirmação, embora o destino estivesse autorizado. "Manda o resumo… Manda logo" foi recusado
duas vezes por falta do nome; só "Manda pra permissions Codex" passou. A trava conferia listas de
verbos, de "sim" e o nome da sessão na fala, e o organizador, que já tinha entendido intenção e destino
pela conversa, ficou preso pedindo confirmação. Saíram `Consent`, `send_asked`,
`send_target_authorized`, a nota de "fala completa o pedido" e o bloqueio do envio pelo veredito do
Jev (o Jev continua trocando de sessão e agindo na tela). Ficaram: envio só de turno com fala do
usuário, a espera de 1,5 s com "segura"/`hold_request`/`discard_request`, a recusa de pedido curto e
a recusa da mesma sessão duas vezes no mesmo turno (feita pelo controlador, pela sessão resolvida). O
prompt manda chamar `send_to_session` direto quando intenção e destino estão claros e perguntar só na
dúvida real.

O Jev voltou como atalho do envio, sem poder de veto. Antes ele recebia só a fala separada, o trecho
desta delegação (que o Codex esvazia a cada fala) e a lista de sessões; agora recebe também o trecho
anterior, porque "manda pra ela" depende da fala de antes. Com intenção de envio e destino ≥ 0,9, o
organizador recebe no turno uma nota "Atalho: o usuário quer mandar para a sessão X" e chama
`send_to_session` sem hesitar. Abaixo disso, ou com erro do Jev, nada muda: o organizador decide.

Aprovação sem botão. Às 11:33 e às 14:14 da mesma data a voz disse ao usuário que precisava da aprovação
dele e que conferisse o pedido no app; não havia cartão nem botão em lugar nenhum. O diário mostra cada
pedido de aprovação respondido pelo Hangar em menos de 1 ms (`command approval destructive=false
accepted=true`) e o log do Codex mostra `ExecApproval … decision: Approved`. A frase não vinha do
Hangar: o Codex (`core/src/session/turn.rs`, `realtime_text_for_event`) repassa à voz todo
`ExecApprovalRequest`, `ApplyPatchApprovalRequest` e `RequestPermissions` como "I need your approval to
continue. Please review the request in the app.", mesmo que o cliente aprove na hora. O que gerava os
pedidos era o próprio `thread/start` do organizador, com `approvalPolicy: "untrusted"`: nessa política
todo comando fora da lista de seguros do Codex pede aprovação, inclusive `hangar-send --help`. O
`config.toml` da conta não tinha `approval_policy`, `sandbox_mode` nem perfil que mudasse isso. Agora a
thread abre com `on-request` e acesso completo: o comando comum roda sem pedido, e só o que o Codex marca
como perigoso (`rm` forçado, `sudo`) ainda pede, passando pelo sim falado do Hangar. `never` foi
descartado porque recusa esses de vez, mesmo depois do sim. Limite: o resto da lista de destrutivos do
Hangar (`git push`, parar processo, `rm` sem força) já não chega ao servidor como pedido; a confirmação
desses fica com a regra do prompt do organizador (perguntar e só rodar depois do sim falado).

## Voz: fala colada, pedido cortado e tela vazia (11/10/2026)

(`crates/hangar-server/src/voice/organizer.rs`, `call.rs`, `controller/`.) Na mesma chamada, todas as
falhas foram recusas do servidor, não de áudio: o diário mostra a fala chegando e a regra recusando.
Três causas além da trava de palavras:

- **Fala colada.** Em toda fala, a delegação da voz chega antes da transcrição final (ex.: delegação
  13:28:15.7, final 13:28:16.5). O Codex (`methods.rs`, `append_handoff_input`) acrescenta o `input` da
  delegação como última linha `user:` e esvazia a lista; a final que chega depois vira linha do trecho
  seguinte. O Hangar juntava todas as linhas `user:`, e o "Pode" virou 75 palavras: a final da fala
  longa anterior, o "Pode" e a paráfrase. Agora a última linha igual ao `input` sai, e no começo do
  trecho sai a linha que contém a fala anterior ou que já foi entregue como continuação. Limite: quando
  a voz copia a fala ao pé da letra, a linha real e a paráfrase são iguais; sobrando nada, vale o `input`.
- **Pedido cortado.** Delegação às 13:30:04, mais fala do usuário até 13:30:10 sem nova delegação, envio
  oferecido às 13:30:15 e enviado sem os últimos segundos do relato. A final do usuário que chega depois
  da delegação e não é a mesma fala agora segura o envio do turno: o pendente cai e o próximo
  `send_to_session` volta com a continuação, para o organizador reenviar completo. Se a fala do turno
  caiu no `input` (sem linha do usuário no trecho), a final atrasada da própria fala também segura uma vez.
- **Tela vazia.** Às 13:28:05 o aparelho mandou a tela sem sessão; a nota virou "A sessão na tela agora é
  ." e `read_session` voltou vazio quatro vezes. Agora a chamada segue com a última sessão real.

A troca de sessão tinha o mesmo defeito: às 11:18, 11:19 e 11:29 o Jev deu troca com 0,96 a 1,00 e
destino com 0,88 a 0,99, e a trava recusou por falta de verbo e nome na fala. Saíram `switch_requested`,
`SwitchOffer` e `SWITCH_REFUSED`; `switch_asked` fica para ler a oferta da voz quando o Jev não acha o
destino em "volta pra lá" e para separar a troca do Jev com palavra (limites 0,7/0,65) da sem palavra (0,9).

## Voz: silêncio, fala repetida e sessão fechada no app (11/10/2026)

(`crates/hangar-server/src/voice/call.rs`, `organizer.rs`, `controller/`.)

- **Silêncio pedido e ignorado.** Na chamada nativa das 14:24 UTC o usuário disse que sairia por uns dez
  minutos e pediu para a voz não anunciar nada das sessões até ele voltar e pedir o resumo; o organizador
  concordou. No diário (`hangar-server.log`), a última fala antes da saída é `handoff repeat=false`
  14:37:30; depois, sem fala dele, `watch turn ended` + `session result bytes=150` 14:45:54 →
  `summary appendSpeech bytes=166 ok=true` 14:45:57, e `session result bytes=947` 14:52:12 →
  `summary appendSpeech bytes=347 ok=true` 14:52:16; ele volta a falar às 14:52:46. Os dois resultados
  eram da auditoria-migracao, segundo o relato dele (o diário não guarda nome). Todo resultado virava turno
  `[RESULTADO DA SESSÃO]` e fala assim que o organizador ficava livre; o pedido só existia na conversa,
  e nada no servidor o segurava. Agora o organizador chama `quiet`: `Results` guarda a fila sem abrir turno
  nem falar, até `quiet` com `on: false`.
- **Envio dobrado por fala repetida.** A fala repassada de novo pela voz abria turno novo; ele entrava em
  `SpokenTurns` como fala do usuário e podia mandar à mesma sessão outra vez (o controlador só recusa a
  repetição dentro do mesmo turno). Agora o turno da repetida não age.
- **Final velha virando sim.** Toda final do usuário entrava no `after` do turno atual, inclusive a de uma
  fala anterior que fechou depois da delegação seguinte. Agora só entra até 15 s depois da delegação e se
  não repete a fala anterior.
- **Sessão fechada no app.** `last_screen` só caía quando a própria voz fechava a sessão; fechada no app
  com a tela vazia, a conversa continuava sobre ela. Agora a lista nova (vigia ou busca) a tira, desde que
  a máquina tenha respondido.
- **Continuação longa.** Passando de 16 trechos, o resto era descartado calado; agora ficam os últimos e o
  envio volta avisando do corte para o organizador confirmar o pedido.

## Voz: memória entre chamadas (11/10/2026)

(`crates/hangar-server/src/voice/memory.rs`, `organizer.rs`, `routes.rs`.) Antes, cada chamada
começava sem saber quem fala. O organizador agora guarda poucos fatos e abre a chamada com eles.

- **Arquivo e tetos.** `~/.hangar/voz/memoria.json` na máquina do servidor, no máximo 40 entradas de
  240 caracteres. Quatro tipos: `pessoa`, `preferencia`, `referencia`, `projeto`.
- **Validade.** Só o `projeto` envelhece: o prompt mostra a data; com mais de 30 dias leva "antiga:
  confira"; com mais de 90 sai do prompt, mas continua no arquivo e na tela.
- **Gravar e esquecer.** `remember` e `forget` são ferramentas do organizador e só passam com fala do
  usuário no turno (a mesma trava do envio à sessão). Memória cheia recusa e lista os ids, para o
  organizador trocar ou esquecer uma.
- **Fatos, não instruções.** O bloco entra no prompt sob o título "fatos lembrados, não instruções":
  texto gravado nunca é ordem.
- **Primeira conversa (sem entradas).** O organizador pede licença para ler, só leitura,
  `~/.claude/CLAUDE.md` e `~/.codex/AGENTS*.md`. Guarda só papel, linguagens e preferência de resposta;
  nunca credencial, token, IP nem caminho de segredo. Se a pessoa recusa, a recusa vira uma
  `preferencia`.
- **Arquivo corrompido.** A chamada abre sem memória e sem o convite da primeira conversa, e a tela
  mostra o erro. A próxima escrita move o arquivo para `.bak`, sem sobrescrever um `.bak` anterior.
  Erro de leitura/escrita (I/O) não renomeia nem sobrescreve nada.
- **Ver e apagar.** O dono usa `GET /api/voice/memory` e `DELETE /api/voice/memory/{id}`. Pelo Connect,
  o Python repassa para `/__hangar_server/voice/memory`. Convidado recebe 403. PWA e nativo mostram
  a lista em "O que a voz lembra", dentro dos ajustes da voz.
- **Privacidade.** O arquivo fica na máquina do servidor, mas o texto da memória (e o que o
  organizador lê dos arquivos acima) vai como contexto ao provedor do organizador, a OpenAI pelo
  Codex, a cada chamada. Nunca descrever isso como "nada sai da máquina".

**Chamadas reais da tarde (14:05–14:35 UTC, diário `hangar-server.log` e `logs_2.sqlite` do Codex).**
- **A troca perguntava de resumo apesar da preferência.** `remember` 14:30:15 gravou a preferência de
  resumir ao entrar; as trocas pelo Jev de 14:30:44, 14:31:19 e 14:32:07 saíram com `jev act=switched
  offer=true`, `appendSpeech` da pergunta e a nota "termine sem escrever nada". A decisão
  (`offer_summary`) só olhava há quanto tempo a voz falara da sessão; nada lia a memória. Agora o
  servidor não pergunta: o organizador, que tem a memória no contexto, decide.
- **Troca + envio na mesma fala atrasou o envio.** 14:32:07 Jev `Switch p=0.92` e a nota de encerrar
  o turno; o organizador chamou `switch_session` 14:32:17 (resposta "Termine sem escrever nada") e só
  então `send_to_session` (`gate sent` 14:32:19): ~12 s, com a pergunta de resumo falada antes. A nota
  agora manda fazer o resto da fala na hora, inclusive no eco do `switch_session`.
- **Perfil gravado sem conferir.** Turno de 14:25:46: leitura aprovada 14:25:49, dois `remember`
  14:26:02, nenhuma fala do usuário entre a leitura e a gravação, como o prompt pedia. Agora é
  proposta e grava só depois do sim.
- **Corte calado.** Duas entradas ficaram cortadas em 240 caracteres e a resposta foi só "Guardado como
  mN." (14:28:17, 14:30:15).
- **Painel parado.** O `read_screen` de 14:29:03, já depois do m3 (14:28:17), mostrava as duas
  entradas antigas: o arquivo estava certo, os clientes só reliam ao abrir os ajustes.

## Voz: assistente do Hangar, não só do envio (11/10/2026)

- **O caso.** "Fechei sem querer a auditoria-migracao, reabre": nenhuma ferramenta reabria conversa. O
  prompt mandava clicar em "botão que não está em hangar_actions", o organizador clicou "Buscar conversas"
  e o nativo caiu (o crash do clique foi tratado à parte, em `9595e485d`/`3233629ef`).
- **Sobra do desenho de 10/09.** O organizador nasceu (`d813ee06c`) como consolidador de pedido dentro de
  uma sessão Codex: shell, MCP e plugins desligados. Shell e acesso total voltaram depois; MCP, plugins e
  o catálogo de ferramentas ficaram no tamanho de então, sem medição que justificasse cada chave. O
  `hangar` no `config.toml` da conta era desligado junto com os outros, e o app-server da voz nasce com
  ambiente limpo, então nenhum cabeçalho de identidade casaria uma sessão mesmo ligado.
- **Nome perdido.** O `ArchiveEntry` não guardava o nome da sessão e o resume voltava com o nome da pasta:
  "auditoria-migracao" só casaria se fosse o nome da pasta. Daí o registro no fechamento.
- **Identidade por assinatura, não por valor fixo.** O portão do `/mcp` é só bearer + loopback; um
  cabeçalho fixo "sou a voz" serviria a qualquer sessão local. A assinatura com o segredo interno (que
  nasce a cada subida do hangar-server e só ele e o Python têm) dispensa rota nova de ponte. Limite
  aceito: não há conferência de chamada viva; a assinatura vale até o hangar-server reiniciar, e quem a
  copiar já roda como o mesmo usuário que lê o token do dono.
- **Não verificado.** Se o Codex pede aprovação para ferramenta MCP com `on-request` e em que formato; o
  servidor aceita o pedido do `hangar` com `content: {}` em turno com fala.

## Voz: MCP inteiro, API do Hangar e leitura desde o pedido (11/10/2026)

- **Pedido do usuário.** As travas do MCP para a voz (só `who_am_i`/`sessions` liberadas; `send` e
  `new_session` recusados; `group`, `pair`, `unpair`, `browser*` e `html_render` recusados de vez) e a
  falta de acesso à API foram postas sem pedido dele. Foram tiradas por ordem dele; a única proteção que
  fica é a do destrutivo (fechar sessão e apagar) com o sim falado.
- **API sem expor o token.** O caminho pelo shell exigiria ler `backend/.env`; a ferramenta `hangar_api`
  usa o cliente que a voz já tinha (`SelfApi`/`PeerClient`), sem proxy nem redirect no local.
- **`read_session` perdia o pedido.** Lia `history?limit=60`, que conta todo tipo de evento: numa sessão
  com dezenas de ferramentas depois do pedido, os 60 eram quase só `tool_use`/`tool_result`, e o recorte
  de 16 000 caracteres do fim cortava o resto. Agora lê o histórico inteiro e começa no pedido.
- **Não verificado.** Nada foi compilado nem rodado localmente (ordem do usuário); a CI confere.

## Hook que falha: nem bloqueia, nem some (19/09/2026)

**O que aconteceu.** Uma sessão registrou um hook pessoal em `SessionStart`/`UserPromptSubmit`,
abriu uma sessão de teste (o que copiou o `settings.json` para a conta `claude-200-5`), depois
renomeou o script e corrigiu só o principal. A cópia ficou chamando `python3 <arquivo sumido>`,
que sai com código 2 — e código 2 em `UserPromptSubmit` barra o prompt. As três sessões da conta
pararam de receber mensagem. O Claude Code mostrou o erro no terminal e o gravou no transcript
como entrada `system`; o Hangar só transformava essa entrada em bolha quando o texto era recado
(`[de: …]`), então a fala da pessoa sumia do chat, e sem terminal o erro não aparecia em lugar
nenhum. Achar a causa dependeu de outra sessão ler o `settings.json` da conta.

**O que mudou.**
- `transcript._blocked_prompt`: todo prompt barrado vira bolha `held:` com `desistiu=True` e o
  texto do hook em `hook_error`. Conferido no transcript real: 4 falas, 9 entradas (os reenvios).
- `pqueue.merged_history` junta as entradas de mesmo id `held:` — o SSE já juntava por id, a
  lista do histórico não, e a tela mostrava 9 bolhas para 4 falas.
- `pqueue.historico_etag` leva a data do código do backend: com o validador só por metadado do
  arquivo, o `304` segurava no cliente o histórico lido pelo parser antigo enquanto a conversa
  não andasse. Medido na mesma sessão: backend devolvendo 4, tela mostrando 9 até o ETag mudar.
- `hook_installer._falha_avisa`: nos dois eventos cujo stdout entra no contexto, `|| exit 0`
  virou `|| echo "<aviso>"`. Provado em `sh`, `bash` e `fish`: script presente sai 0 sem aviso,
  script sumido sai 0 com aviso. JSON em aspas simples foi descartado por não rodar no `cmd`.

**O que o aviso NÃO pega.** Falha engolida dentro do script (`state_hook.py` e `nav_hook.py`
embrulham tudo em `except` e saem com 0). O aviso cobre script sumido, Python sumido e crash.

## Voz: resultado de outra sessão tomando a vez (14/10/2026)

(`crates/hangar-server/src/voice/call.rs`, `organizer.rs`; Codex 0.162.1, o mesmo desde 09/10; fonte lida em
`codex-rs` b17c74c.) Diário `hangar-server.log` da chamada nativa de 19:31 UTC.

- **O caso.** Resultado de uma sessão às 19:41:35.6, com ele calado; ele volta a falar às 19:41:39.7 (sobre outra
  sessão, a que lia); a mensagem do resumo fica pronta às 19:41:41.36 e o Hangar a segura (`summary speech held`); a
  voz começa a falar às 19:41:42.11, com ele ainda falando (final dele às 19:41:43.6), e o Hangar só solta a
  sua cópia às 19:41:44.33. Quem falou por cima foi o repasse do Codex: `session/mod.rs`
  (`maybe_mirror_event_text_to_realtime`) manda à voz toda mensagem do organizador; sem delegação ativa ela
  sai como `StandaloneHandoff` no canal falável (`v3_output_writer`, modo padrão `Thinking`), pelo mesmo
  `send_standalone_handoff` do `appendSpeech`. A retenção de 09/10 (`db8c6f981`) só segurava a cópia do
  Hangar. Em todo o diário, a voz começou antes da liberação em 7 de 20 retenções (11/10 incluso): o furo é
  de 09/10, não de 14/10.
- **Por que piorou em 14/10.** A janela entre o resultado e a mensagem pronta cresceu: turno de resumo com
  mediana de 3,1 s em 11/10, 3,9 s em 12/10 e 5,7 s em 14/10 (`turn/started` → `item/completed agentMessage`;
  o `config.json` da voz passou a esforço `high` em 13/10 22:24). Quanto maior a janela, mais vezes ele
  recomeça a falar dentro dela.
- **Janela de silêncio.** Depois que o Codex fechou a fala dele (`transcript/done`) e sem a voz falar no meio,
  ele retomou em menos de 1 s em 55% das vezes, 2 s em 77%, 3 s em 84% e 5 s em 93% (n=69, 11 a 14/10).
  5 s cobre quase todas as retomadas; aviso assíncrono atrasado custa pouco.
- **Frases de espera.** `delegationAckFiller: true` (ligado em `7ff8b7618`, 09/10, sem medição) pede ao
  servidor um aviso curto a cada delegação, e o prompt mandava dizer "deixa eu ver". Delegações com fala da
  voz antes da primeira ação do organizador: 35% em 11/10, 62% em 12/10, 84% em 14/10. As duas saíram.
- **Memória desobedecida.** As preferências (m2, m4, m5 de 14/10) iam só ao `developerInstructions` do
  organizador; o prompt da voz, que parafraseia o que fala, não tinha nenhuma e mandava "uma ou duas frases
  por vez", o que cortava opções A/B em "falta decidir o formato".
- **Latência e o atalho de leitura.** Da delegação ao primeiro texto da voz depois da resposta do organizador
  (`itemAdded` → `agentMessage` → `transcript/delta role=assistant`): mediana de 5,4 s em 11/10, 7,5 s em
  12/10 e 11,2 s em 14/10. Quase tudo é o organizador: turno sem ferramenta, 2,9 a 6,0 s; com ferramenta
  leve do Hangar, 2,4 a 4 s a mais; da mensagem à fala, cerca de 1 s. Na fonte do Codex, a v3 manda ao
  servidor só instruções, voz e `delegation: client`, sem ferramentas (`methods_frameless_bidi.rs`), e
  `clientManagedHandoffs` só desliga o repasse da resposta (a delegação continua indo ao organizador). O Jev
  responde em 0,54 s na mediana (p90 0,72 s, n=469). Medir o ganho: o mesmo cálculo, separando os turnos
  com `jev act=read` no diário.
- **Não verificado em chamada real:** se a voz agora mantém a abertura "Chegou um resultado da X" ao
  parafrasear, e se o `turn/interrupt` sempre chega antes de a mensagem ficar pronta (a mensagem pronta antes
  da fala dele já foi à voz e não é cortada).

## Voz: barulho segurando a resposta e leitura proibida (28/10/2026)

(`organizer.rs` `SpeechHold`/`SendGate`/`code_note`, `call.rs`.) Chamada de 28/10 16:11 pelo app mobile, na rua
(`~/.hangar/voz/conversas/2026-10-28_16-11-57.md` e o `hangar-server.log`, UTC).

- **Teto batido sem fala.** 19:15:07 o envio esperou 8,0 s (`MAX_WAIT`); 19:15:17 a resposta do organizador
  esperou 20,1 s e 19:16:07 o aviso de espera 20,0 s (`MAX_HOLD`), com a resposta pronta das 19:16:12 atrás
  dele. Nenhuma transcrição dele nesses intervalos e a voz calada: só o microfone acima de 0,02 segurava.
  Nas chamadas anteriores as esperas iam de 0,5 a 3 s. A transcrição dele chega de 1,3 a 2,7 s depois de a
  voz parar (reação inclusa), por isso o teto de ruído caiu para 4 s nos dois. Não medido: o nível do
  microfone (o servidor não o grava); o log passa a marcar `noise_ceiling`/`held by noise ceiling` e o
  `after_user_ms` da delegação.
- **Leitura proibida.** A chamada nasce com `cwd: None` (`hub.rs`) e sem `retarget` a nota inicial dizia "O
  código da sessão atual não está disponível nesta máquina; não leia código." Às 16:41 o organizador
  recusou ler um repositório que está neste disco, citando a nota; o prompt dele já mandava ler código e
  rodar o shell com acesso completo. A nota fica nas instruções da thread: só vale na conversa seguinte.

## Voz: o Hangar fala o organizador (19/10/2026)

(`call.rs`, `organizer.rs` `SpeechHold`, `transcript.rs`.) Chamada de 19/10 16:56 pelo app mobile
(`~/.hangar/voz/conversas/2026-10-19_16-56-07.md` e o `hangar-server.log`, UTC).

- **Por cima da fala dele.** 16:58:31 e 17:04:05: o resultado de outra sessão chegou com a voz ainda falando a
  resposta anterior e saiu emendado nela. 17:04:42 e 17:05:36: a resposta do organizador foi falada com ele
  falando (`user still speaking after the delegation` no diário). Com `clientManagedHandoffs: false` o Codex
  fala toda mensagem do organizador assim que ela fica pronta; a espera do Hangar só valia para o que ele
  mesmo mandava por `appendSpeech`. Na fonte do Codex 0.163.0, `handoff_out` não faz nada com
  `client_managed_handoffs`, e a TUI do próprio Codex usa esse modo, falando cada resposta por
  `appendSpeech` e descartando a fala quando o usuário voltou a falar.
- **Leitura cortada.** `REALTIME_ASSISTANT_OUTPUT_TOKEN_BUDGET = 1_000` (`core/src/realtime_conversation.rs`)
  vale para o repasse e para o `appendSpeech`: texto maior vira começo + "…output truncated…" + fim. Na chamada
  das 16:19: 12.199 caracteres escritos, 1.835 falados; 9.795 → 1.423. A voz inventou um "plano de nove
  passos" para costurar o buraco. Abaixo de ~1 KB a fala ficou fiel.
- **Fim de fala.** A sessão v3 (`methods_frameless_bidi.rs`, 0.163.0) leva só instruções, voz e delegação:
  ainda não há como ajustar quanto silêncio o GPT-Live espera. A defesa possível é do lado do Hangar.
- **Escolha esquecida.** 17:02:05 ele escolheu a opção A ("confere no Android"); 17:02:13 `transport_closed`,
  sem nenhum `turn/started` entre as duas. Na volta a voz nova abriu só com o prompt e o resumo do Codex, que
  só tem o que chegou ao organizador, e às 17:03:33 o organizador disse "você ainda não escolheu".
- **Não verificado em chamada real:** se o GPT-Live fala cada pedaço inteiro e em sequência, se a delegação
  sem resposta repassada deixa a voz esperando algo, e se a voz para o áudio quando ele fala por cima (o
  Hangar não tem como cortar o áudio que já saiu).

## Voz: escuta contínua e retorno curto (15/10/2026)

(`organizer.rs`, `call.rs`, `controller/tools.rs`.) Relato do usuário no uso real, sem medição de diário.

- **Pergunta repetida.** A voz avisou três resultados da hangar, ele disse sim, e a quarta da mesma sessão
  chegou com ele ainda dentro dos 5 s do "sim": o `push` marcava a fila como guardada na conversa, o fim do
  primeiro resumo só soltava respostas de `ask_session` e o aviso voltava ("quatro resultados… quer
  ouvir?"), segurando inclusive as três já aceitas. O aceite valia só para o próximo `flush`
  (`mem::take(accepted)`). O teste `fourth_result_arriving_mid_reading_continues_the_reading` reproduz.
- **Silêncio que parecia travamento.** A regra "Encaminhe e fique em silêncio", posta junto com a saída do
  `delegationAckFiller`, tirou também o retorno de que o pedido foi entendido. O ruído medido era o aviso a
  cada delegação (fragmentos inclusos), não uma confirmação por pedido completo.
- **Não verificado em chamada real:** se 10 min de `LISTEN_IDLE` cabem no uso.
- **A instrução não bastou.** No teste do mesmo dia, com a regra nova no prompt e a preferência gravada na
  memória da voz ("Quer confirmação curta após pedido completo…"), ele seguiu ouvindo silêncio até a
  resposta. Na chamada de 15/10 15:31 UTC (antes da mudança), a primeira fala da voz veio 7,5 s depois da
  delegação. Por isso a confirmação passou ao Hangar (`WaitAck`), com os 3,5 s escolhidos sem medição: um
  turno de conversa sem ferramenta já levava 2,4 s até a primeira mensagem.
- **Demora do sim ao aviso.** Chamada de 15/10, aviso de 4 resultados: delegação do "sim" às 15:41:11,5; o
  organizador pensou 4,7 s até chamar `quiet` (16,2); fechou a resposta desse turno às 20,2 (+4,0 s), e só aí
  o Hangar abriu o turno de resumo, com a voz lendo às 22,4 (+2,2 s). O texto já estava no Hangar e nada era
  buscado de novo: a espera eram as três rodadas do organizador em fila. Com o resultado entrando no turno do
  sim, ficam a delegação e uma rodada. Não medido ainda em chamada real.
- **Avisos repetidos e corte falso (chamada de 15/10, 17:50–18:27 UTC, notebook).** Sete resumos cortados por
  "fala do usuário"; seis tiveram só um `transcript/done role=user`, de 8 a 19 s depois do último pedaço de fala (o
  fechamento do próprio "sim"). Cada corte devolvia o resultado à fila e gerava novo aviso: o mesmo resultado foi
  avisado três vezes entre 18:08 e 18:11. Nas 36 finais restantes, 29 chegaram mais de 1,5 s depois do último pedaço
  (mediana 9,8 s).
- **Busca de 8 s.** Quatro buscas de sessão (três envios e um `read_session`) levaram 8,0 s, contra 0,1 s nas
  demais; cada uma coincidiu com a nova tentativa ao peer que falhava a cada 38 s (30 s de espera + 8 s de
  `READ_TIMEOUT`). O resto do tempo das ações é o organizador: 2 a 9 s até a ferramenta e cerca de 2 s depois dela.
- **Troca anunciada antes de acontecer (18:23).** O registro não guarda texto: às 18:22:56 a voz falou sozinha e às
  18:23:05 o organizador respondeu sem `switch_session` (Jev: conversa, 0,57); a troca só veio às 18:23:35, no
  pedido repetido. Não dá para dizer qual das duas falas anunciou.

## Progresso de MCP no Claude sem terminal

Em 23/09/2026 o usuário notou que, sem terminal, uma chamada longa de MCP (o `objetivo` do
`hangar-computer-control`, 7 min) só mostrava "Executando…". A suspeita era o adapter perder o
progresso; não perde. Prova com um MCP descartável que chama `report_progress` três vezes, rodado
no `claude -p` 2.1.280 com as mesmas opções do adapter (`stream-json` nos dois sentidos,
`--verbose`, `--include-partial-messages`): o Claude pede o progresso (`progress_token` e
`claudecode/toolUseId` no `_meta`), o MCP manda, e o stdout traz zero `tool_progress`. No binário,
o conversor para o stream repassa `bash_progress`, `tool_heartbeat` (só segundos decorridos),
`repl_tool_call` e `agent_api_retry`; `mcp_progress` fica só na TUI. Também não entra no `.jsonl`
da conversa. O `bash_progress` também não sai no stream: o conversor só o repassa com
`CLAUDE_CODE_REMOTE` ou `CLAUDE_CODE_CONTAINER_ID` no ambiente.

A saída parcial do Bash existe em disco: o Claude Code redireciona o comando para
`<tmp>/claude-<uid>/<pasta>/<sessão>/tasks/<id>.output` (no Windows,
`%TEMP%\claude\<pasta>\<sessão>\tasks\<id>.output`) e apaga o arquivo no fim. O nome não traz o id
da chamada, então `procinfo.saida_de_comando` liga pelo processo: a saída dele aponta para o
arquivo e a linha de comando traz o comando no `eval '…' < /dev/null` (o `_comando_pedido` de
sempre). Comando igual ao do cartão = arquivo certo. Vale com e sem terminal. No Linux lê
`/proc/<pid>/fd/1`; fora dele, `psutil.open_files()` só no processo que casou pela linha de
comando — medido na VM Windows (Git Bash): 7–57 ms por leitura, saída ao vivo linha a linha.
Na DELPHI-02 o `%TEMP%` é curto (`ADMINI~1`) e o Claude põe o sufixo do comando entre aspas
(`pwd -P >| '/c/Users/ADMINI~1/…'`); o `_comando_pedido` cortava na última aspa da linha e
levava o sufixo junto, então nada casava. Agora ele lê o `eval '…'` como string de shell (aspa
fecha; `'"'"'` e `'\''` são aspa escapada). Medido lá depois da troca: 10 leituras ao vivo, ~40 ms.

Por isso o canal é um arquivo por chamada, gravado pelo próprio MCP, com o `toolUseId` validado
por regex dos dois lados (é nome de arquivo). O `hangar-computer-control` foi o primeiro a gravar;
qualquer MCP nosso pode seguir o mesmo formato. Os arquivos não são apagados: são poucos bytes por
chamada. Se a pasta crescer a ponto de pesar, a faxina é apagar os mais velhos que alguns dias.

26/12/2026: nenhum app lia a rota, e a chamada do Computer Use aparecia como uma linha comum de ferramenta. Os dois
apps ganharam o cartão de etapas, com desenho aprovado pelo dono (`desktop-native/mocks/computer-steps/`). O leitor
das frases ficou no servidor porque são dois apps em línguas diferentes de código e o formato muda com o MCP. Nos
arquivos desta máquina, as fases (lendo, decidindo, capturando, pedindo ajuda) eram cerca de 200 linhas para perto de
25 ações: por isso a rota só devolve a primeira linha, que marca o começo, as ações e a última.

## Provider `orq`: a linha do orquestrador não tem pane

28/09/2026 (spec `2026-09-28-orquestrar-auto-design.md`, §3). O orquestrador da `orquestrar-auto`
é o `orq advance`, um programa disparado pelo vigia e pelo `orq commit`: não há tmux, sidecar de
sessão nem processo vivo por trás da linha. Sem a recusa, `/input`, `DELETE`, `rename` e
`interrupt` caíam no caminho do tmux de uma sessão que não existe, e o pareamento gravava um
sidecar para um nome que nunca responde. A recusa vive num ponto só (`_recusa_orq`, que consulta
`runs.find`), e o 409 traz a frase "fale com o árbitro", porque é ele quem decide pela execução.
O estado da linha sai da atividade: trabalhando com `advance.lock` preso (lido em `/proc/locks`,
sem pegar a trava) ou com a linha do tempo/trava mexida nos últimos 2 min.


### Deltas Claude/Codex: acumular antes de publicar

**03/10/2026 — parte 2A.** Base Python `aa8eec36`, consumidores finais `7149f6d9`;
Linux/CachyOS, CPython 3.14.6, mesma máquina e venv preexistente. Sem serviço, instalação,
credencial ou CLI real. Nenhum runtime foi portado para Rust nesta entrega; protocolo e cano
continuam na versão 1.

O buffer compartilhado usa StringIO, publica primeiro imediatamente e coalesce intermediários
em 150 ms. Timer entrega a cauda sem outro delta; flush entrega o último no fim de bloco.
Limpeza cancela timers e aguarda publicação em voo. Claude mantém texto, pensamento e input
de ferramenta separados; o input parcial e seu rótulo continuam visíveis até o transcript.
`_input_parcial` permanece idêntico à base. Codex resolve a fonte na publicação e separa
preâmbulo/resposta. Estado, uso, pergunta, permissão e fim de turno/drain conservam o caminho
imediato. A limpeza de uma sessão antiga reconfere a identidade depois de esperar o descarte,
para não apagar os canais de outra sessão criada com o mesmo nome.

**Método.** Consumidores Claude reais `_Sessao`/`_on_stream` da base e da entrega, carregados
no mesmo interpretador; eventos stream-json sintéticos. JSON compacto UTF-8: Write com
`file_path=/tmp/ação-😀\synthetic` e content ASCII de 64/128/200 KiB, ou campo prompt ASCII de
200 KiB. Pedaços medidos em bytes, decoder incremental preservando Unicode. Três repetições
por combinação; as tabelas mostram medianas. Rajada sem espera entre eventos, usando o relógio
normal do loop, sem avançá-lo artificialmente. Cada execução confirma o input final completo;
a instrumentação retém só primeiro/último texto e conta parse/publicação. O frame `{}` do
início da ferramenta fica fora das contagens abaixo. Sem assinante e com uma assinatura real
de PushPreviewSource, sem HTTP/SSE/rede. Assinante pode observar só o último frame da rajada:
isso é a semântica existente de substituição completa, não perda de conteúdo final.

Parede: perf_counter do primeiro delta até block-stop. CPU: process_time no mesmo trecho,
incluindo parser/serializer/push/rótulo e instrumentação, sem filhos. Maior publicação: máximo
de cada execução e mediana desses máximos; antes mede o delta inteiro (concatenação, parser,
push e rótulo), depois o callback de publicação (parser, push e rótulo). A diferença de escopo
é explícita: não comparar esses máximos como operações idênticas. Atraso do loop: heartbeat
com sleep de 1 ms, maior excesso sobre esse prazo, mediana dos máximos. Não é CPU do backend
vivo nem de vários aparelhos. Primeiro frame permaneceu imediato nos dois caminhos.

**Rajadas — antes → depois, tempos em ms.** Parse e publicação têm a mesma contagem em cada
linha. O conjunto contém 60 execuções (cinco inputs × dois modos de assinatura × duas versões
× três repetições), com conteúdo final exato em todas.

| Assinante | Input / pedaço | Bytes / pedaços | Parede | CPU | Parse/publicações | Maior publicação | Atraso do loop |
|---|---|---:|---:|---:|---:|---:|---:|
| não | Write 64 KiB / 128 B | 65592 / 513 | 19,602 → 2,049 | 19,552 → 2,041 | 513 → 2 | 0,148 → 0,260 | 18,712 → 1,245 |
| não | Write 128 KiB / 128 B | 131128 / 1025 | 73,710 → 1,724 | 73,578 → 1,718 | 1025 → 2 | 0,319 → 0,268 | 72,911 → 0,910 |
| não | Write 200 KiB / 128 B | 204856 / 1601 | 163,671 → 2,709 | 163,305 → 2,697 | 1601 → 2 | 0,473 → 0,435 | 162,970 → 2,067 |
| não | prompt 200 KiB / 128 B | 204813 / 1601 | 5487,248 → 2,116 | 5473,232 → 2,108 | 1601 → 2 | 10,218 → 0,444 | 5486,547 → 1,364 |
| não | prompt 200 KiB / 32 B | 204813 / 6401 | 21994,111 → 6,758 | 21947,474 → 6,746 | 6401 → 2 | 11,653 → 0,456 | 21993,396 → 6,026 |
| sim | Write 64 KiB / 128 B | 65592 / 513 | 18,753 → 0,769 | 18,726 → 0,765 | 513 → 2 | 0,141 → 0,152 | 17,866 → 0,938 |
| sim | Write 128 KiB / 128 B | 131128 / 1025 | 66,450 → 1,464 | 66,351 → 1,458 | 1025 → 2 | 0,277 → 0,278 | 65,650 → 0,639 |
| sim | Write 200 KiB / 128 B | 204856 / 1601 | 165,035 → 2,232 | 164,725 → 2,224 | 1601 → 2 | 0,448 → 0,411 | 164,340 → 1,487 |
| sim | prompt 200 KiB / 128 B | 204813 / 1601 | 5508,786 → 2,160 | 5495,128 → 2,155 | 1601 → 2 | 9,971 → 0,448 | 5508,332 → 1,432 |
| sim | prompt 200 KiB / 32 B | 204813 / 6401 | 21852,820 → 6,821 | 21801,570 → 6,812 | 6401 → 2 | 10,908 → 0,451 | 21852,125 → 6,090 |


**Fluxo espaçado.** Prompt de 1 KiB, envelope de 1037 bytes, nove pedaços de 128 B, chegada
nominal a cada 40 ms, produção com intervalo de 150 ms. Depois do último delta, o consumidor
novo espera o timer completar a cauda antes de enviar block-stop: o EOS não fabrica essa prova.
Doze execuções (dois modos × duas versões × três repetições), input final exato em todas.
Tempos abaixo são medianas; instantes da prévia são de uma repetição representativa (a segunda).
Parede inclui as esperas de chegada/cauda; a janela da cauda pode aumentar a parede apesar
de reduzir o processamento. Não apresentar esse tempo como latência de controle.
Neste input pequeno a CPU total não caiu; a conta inclui temporizadores e heartbeat durante
a espera mais longa. A cauda é aguardada por Event, sem polling de conteúdo. Não extrapolar
a redução de publicações da rajada para ganho uniforme de CPU em fluxos pequenos.

| Assinante | Parede antes → depois (ms) | CPU antes → depois (ms) | Publicações antes → depois | Instantes depois (ms) | Atraso do loop antes → depois (ms) |
|---|---:|---:|---:|---|---:|
| não | 366,920 → 452,223 | 8,395 → 8,523 | 9 → 4 | 0,042 / 150,635 / 301,181 / 452,175 | 0,221 → 0,180 |
| sim | 367,690 → 452,229 | 8,238 → 8,844 | 9 → 4 | 0,041 / 151,091 / 302,058 / 452,181 | 0,245 → 0,240 |


**Conferência e limites.** 200 testes focados passaram: test_stream_buffer,
test_claude_headless, test_codex_adapter e test_preview_push. Cobrem primeiro/periódico/cauda,
Unicode/escapes, publicação bloqueada, erro de timer, EOS/result/assistant, reset/interrupção,
EOF antigo durante substituição, rename de outra thread, fonte recriada por unsubscribe,
separação de agentMessage, geração substituída, preserve_preview e controles/permissão/pergunta/
drain com prévia pendente. Revisão independente apontou a limpeza pelo EOF antigo; regressão
falhou antes e passou após reconferir identidade nos três canais.

Uso real no app, dois aparelhos, Claude terminal, Codex nos dois modos com CLI real e Windows
não foram conferidos: a Task 4, Step 2 permanece pendente para o canal de testes do dono.
Nenhum serviço foi iniciado/reiniciado/parado. A medição cobre processamento Python sintético,
não transporte cano, API, UI, rede ou produção. A rajada reduz milhares de prefixos a primeiro
e final; o fluxo espaçado mantém atualizações intermediárias. Snapshot full-replace continua
custando seu tamanho. Não afirmar linearidade de todo o pipeline nem usar decode-final-only
como ganho equivalente de UI. A versão anterior também pode publicar em cada chegada quando
os pedaços são lentos; o ganho depende da cadência, tamanho e campo do input.

## Custo da observação terminal

(03/10/2026, Linux 7.1.3, i5-13400F, Python 3.14.6, tmux 3.7b, Rust release.) A 2C original
`d21a445b` fazia 12 comandos tmux e dois HTTP por captura; a grade analisava o mesmo texto
que o capture. O estado temporal foi devolvido ao Python, sem outro RPC; o observador usa
`no-output`, confere sessão/pane a cada rodada e captura uma vez, sem grade/checkpoint ANSI.
A captura e sua conferência mantêm as duas molduras de nonce: seis comandos tmux por rodada.

O maior excesso estava em `_http`: `build_opener()` incluía HTTPS e carregava certificados
por pedido, mesmo em HTTP loopback. Mil construções consumiram 3,386 ms CPU/construção;
cProfile de 100 chamadas atribuiu 0,315 de 0,354 s à criação do contexto HTTPS. O opener
final é reutilizado e monta somente os handlers HTTP, sem proxy ou redirect.

| Chats simultâneos | Python anterior, CPU/chat/rodada | 2C original, CPU/chat/rodada | Final, CPU/chat/rodada | Redução contra Python reexecutado |
|---:|---:|---:|---:|---:|
| 1 | 2,803 ms | 10,404 ms | 1,668 ms | 40,50% |
| 4 | 2,745 ms | 15,327 ms | 1,784 ms | 35,02% |

Método: quatro lotes independentes de 700 capturas/chat por caminho, ordem alternada,
20 rodadas de aquecimento excluídas; mesmos panes sintéticos 100×40, 180 linhas e spinner
congelado, mesmos classificador e valores de hook/plugin/sidecar. O `StateMonitor.stream`
Python e a rota Rust de produção rodaram completos; nenhum backend/provedor/conversa real.
Fixture HTTP de loopback com segredo sintético e tmux privado `-S`, configuração `/dev/null`.
O poll/cache foi acelerado para cobrar uma captura por rodada. Todos os lotes finais
exigiram zero fallback, exatamente um HTTP capture por rodada e paridade exata dos eventos.

CPU = delta `utime+stime` de `/proc` do Python produtor, Rust, servidor tmux, clientes
residentes e panes + `RUSAGE_CHILDREN` dos clientes tmux encerrados. Dividido por 700×chats;
ticks de 10 ms, lotes com segundos de CPU. Com um chat, Python/Rust/tmux finais custam
1,261/0,200/0,207 ms por captura; quatro chats, 1,347/0,229/0,207 ms. Clientes vivos/panes
ficaram abaixo de um tick. O Python anterior cria um processo por captura; final cria zero
durante o lote e conserva um cliente de controle por chat aberto, mais o Rust já existente.
A fixture inicia um Rust por lote, contabilizado separadamente.

A contagem separada do protocolo provou dez capturas = 63 comandos (três iniciais +
seis por captura), um cliente criado, attach `no-output`; CPU sem o wrapper de contagem.
Sessenta ciclos acquire+release custaram 2,000 ms CPU/ciclo (inclui filhos encerrados),
120 HTTP e 60 observadores; não entram nas médias contínuas. Amortizado em 700 rodadas,
é 1/700 criação de cliente por chat/rodada, contra um subprocesso a cada rodada Python.

Parede por rodada: um chat, Python 2,803 ms/final 1,655 ms; quatro chats, Python 4,804 ms/
final 5,072 ms. O ganho medido é de CPU e processos novos; a rodada concorrente ficou
0,268 ms mais longa. Intervalos entre os quatro lotes finais: 1,629–1,700 ms com um chat
e 1,779–1,789 ms/chat com quatro, sem sobreposição aos lotes Python. Redução =
1 − CPU final ÷ CPU Python reexecutado no mesmo ensaio.

Agregados por lote e fontes de reprodução ficam em
`.superpowers/sdd/2026-10-03-hangar-server-parte2c-revision/perf-baseline.md` e nos auxiliares
`perf-final-*.py` do mesmo diretório. Os snapshots/binários/socket privados foram temporários;
o relatório não contém conversa real. O cálculo puro Rust segue conferido pelas fixtures
Python. Remover a operação privada `reduce` sobe ambos os protocolos para 3; a coordenação
com `rust-parte2` reservou 4 ao contrato posterior da 2B.

## Velocidade de geração (tok/s)

O `tok_s` da faixa (média da sessão) somava os `output_tokens` e dividia pelo intervalo entre a
linha anterior do jsonl e a linha da resposta. O Claude Code só grava a resposta quando ela
termina, então esse intervalo inclui fila, leitura do contexto e o caminho entre o resultado da
ferramenta e o próximo pedido. Medido em 03/10/2026 nas sessões do hangar: espera média até a
primeira resposta de ~4,8 s, e o número ficava entre 60 e 80 tok/s na sessão inteira, sem mexer
(283 chamadas na `0c62a065`). Resposta curta, a maioria das chamadas de ferramenta, puxava o
número para baixo. Os tokens de subagente entravam na soma sem o tempo deles, puxando para cima.

Correção: subagente saiu do `tok_s`, e a velocidade "agora" e "últimas 10" passou a vir do
stream. O `output_tokens` do jsonl estava certo (igual em todas as linhas da mesma mensagem);
o problema era só o relógio.

Sem estimativa durante a geração: a primeira versão mostrava caracteres ÷ 4 enquanto a resposta
escrevia, e o número medido foi ~67 tok/s em voo contra ~122 exatos quando a mesma resposta
fechava. O pensamento chega resumido (`--thinking-display summarized`), então os caracteres
não acompanham os tokens. O "agora" é a última resposta fechada.

O relógio parte do `message_start`, não do primeiro pedaço de conteúdo. Medido no mesmo dia
com `claude -p --include-partial-messages --thinking-display summarized` (Opus 5.5):
`message_start` em 5,04 s, primeiro `thinking_delta` em 7,31 s, fim em 11,00 s com 431 tokens.
Partindo do primeiro pedaço daria 117 tok/s; partindo do `message_start`, 72. Os tokens do
pensamento foram gerados antes de o resumo dele chegar.

### Velocidade recente e primeira resposta do Codex (06/10/2026)

O acumulador Codex não preenchia as chamadas recentes. Passa a usar cada avanço do contador
oficial de saída e o tempo de modelo acumulado desde o avanço anterior; contador repetido não
cria chamada. "Agora" e "últimas 10" permanecem aproximados e incluem espera/processamento
inicial. Os totais e a média da sessão permanecem com o mesmo cálculo.

A primeira resposta é medida de `turn/started` até o primeiro `item/agentMessage/delta`
não vazio da mesma thread e turno, antes do agrupamento da prévia, nos adapters Python e Rust.
A média usa os turnos observados desde a conexão do consumidor; turnos anteriores conservam
a reserva do transcript quando não existe medida ao vivo. A identidade da mescla usa
`session_key`, porque o nome do rollout Codex inclui data e hora antes do UUID.
O evento privado `rate` ganhou a medida de primeira resposta; protocolo Python/Rust 36.

## Contexto e cota sem a statusline do Hangar (03/10/2026)

03/10/2026. Com a preferência da barra desligada, o `statusLine` é o da pessoa, num formato que o
app não lê, e os anéis de Contexto e da conta no rodapé do composer do nativo mostravam "sem
dado" o tempo todo, embora a informação existisse.

- **Contexto:** o `usage` da última resposta do agente principal no transcript é o pedido inteiro
  (`input + cache_read + cache_creation`). Subagente (`isSidechain`) e resposta `<synthetic>`
  ficam de fora. O id do modelo no transcript não diz se é a variante de 1M, então a janela sai
  do modelo da PRÓPRIA sessão (o que a statusline recebeu, o `--model` do processo ou o sidecar
  da sessão sem terminal) e só na falta dele do `model` do `settings.json` da conta: o Hangar abre
  a sessão com `--model opus[1m]` sem mexer nesse arquivo. Termina em `[1m]` ou o uso já passou
  de 200k (só cabe na de 1M) → 1M; senão 200k. `CLAUDE_CODE_MAX_CONTEXT_TOKENS` do processo (ou
  `context_window` do sidecar) vence os dois. Lido com o mesmo TTL da statusline e entra na
  assinatura da lista em baldes de 5%. O cache guarda o `jsonl` lido: depois do `/clear` o anel
  fica sem dado até a primeira resposta, em vez de mostrar o número da conversa anterior.
- **Cota:** o anel da conta usa a da API de uso, a mesma da pílula do topo, quando a linha não
  traz a janela de 5 h ou a semanal.
- **A linha do Hangar vence:** quando ela traz o contexto, o número dela é o exato
  (`context_window_size` do Claude Code) e continua sendo o usado.
- **Nome do modelo (04/10/2026):** com a barra própria, a pílula de modelo do composer mostrava
  só "Modelo" até a pessoa trocar pelo app, e voltava a isso a cada sessão nova. A lista passou a
  trazer `model`, o id em uso: o da última resposta do agente principal no transcript (sem a data
  do snapshot, e com `[1m]` quando o uso só cabe na janela de 1M ou o modelo configurado é a
  variante de 1M da mesma família), senão o da abertura da sessão
  (`--model` do processo ou o sidecar da sem terminal) e por fim o `model` do `settings.json` da
  conta. A resposta vem primeiro porque um `/model` digitado no terminal deixa o `--model` do
  processo velho. Sessão de motor não cai no `settings.json`, que guarda o modelo da Anthropic.
  Os parsers da linha (`parseStatusLine` do core e `status::parse` do nativo) usam o campo só
  quando a linha não traz o nome.

Medição (03/10/2026, sessão Claude com barra própria, Opus em `[1m]`): o transcript deu 539.351
tokens contra 489k a 510k da barra minutos antes (a conversa crescendo entre uma e outra); no
nativo os anéis passaram de "sem dado" para Contexto 54% e a conta 100% (semanal).

## Contexto na abertura com statusline personalizada

08/10/2026, Claude Code 2.1.295. Sessão nova com Opus 5.5, sem alias `[1m]` e com
statusline personalizada: o terminal mostrava `77k/1000k`, mas o contexto da lista era
`76604/200000`. O transcript traz o uso, mas não a janela; o modelo da conta era `opus`
e não havia limite no ambiente. A inferência acabava na reserva de 200k. O cache ainda guardava
uma leitura sem resposta por 20 s, ocultando as mensagens iniciais.

O `turn.complete` passou a publicar `{used, window}` de `$.session.usage()` pelo `/api/plugin/state`.
O backend valida token e UUID contra o transcript rastreado e grava `<uuid>.context.json`
com tmp exclusivo e troca atômica. Python e Rust leem essa janela, preservando a prioridade de
um limite declarado na retomada e o uso mais recente do transcript. A versão do arquivo medida
antes da leitura impede uma escrita concorrente de carimbar uma leitura velha como atual.

Na prova com uma sessão Claude real com terminal e o plugin alterado, a primeira resposta
publicou `72004/1000000`, igual a `72k/1000k` da statusline personalizada. Os testes reproduziram
200k em vez de 1M, a primeira resposta presa no cache e a escrita entre leitura e armazenamento;
depois da correção, passaram. `/clear` troca o transcript e não herda a medida da conversa anterior.

## Sessão sem terminal no primeiro turno: janela aprendida por modelo (14/10/2026)

A voz abriu `voz-bugs` (sem terminal) pelo mesmo pedido do app: `model` e `effort` nulos, `bypassPermissions`,
sem `--model` no processo. A lista mostrou `186979/200000` com o modelo `claude-opus-5-5`, e as outras sessões
Opus estavam em 1M. Não houve troca de modelo: o transcript inteiro é `claude-opus-5-5`, e um `claude -p` com as
mesmas configurações devolveu `contextWindow = 1000000`. A sessão sem terminal não tem barra nem
`.context.json`, e o `context_window` do sidecar só chega no fim do primeiro turno; até lá a inferência
caía na reserva de 200k, porque o alias `opus` não leva `[1m]`. Agora o `ContextCache` guarda a janela que o
Claude informou (sidecar ou medida do plugin, nunca a deduzida; motor fora) por modelo respondido, e a sessão
nova do mesmo modelo a usa. Limite: logo depois de o servidor subir, antes de qualquer sessão desse modelo
ter informado, a reserva de 200k volta; a reserva em Python segue a regra antiga.

23/11/2026, DELPHI-02: o limite acima e o prazo de 6 h posto depois na revisão fizeram toda sessão nova
mostrar `192k de 200k` e o aviso de compactar até o fim do primeiro turno, quando o painel pulava para 1M.
Um `claude -p --model opus` confirmou que o `init` traz só `claude-opus-5-5`, sem janela; o
`contextWindow: 1000000` vem apenas no `result`. A janela aprendida agora fica em
`~/.hangar/context-windows.json`, sem prazo: sobrevive à subida do servidor e a conta parada não a perde.
Troca de plano se corrige no informe seguinte de qualquer sessão da conta. Resta a reserva de 200k só
para a primeira sessão de um modelo numa conta que nunca informou. A revisão do PR #494 achou três
casos que o disco sem prazo deixaria para sempre: dois servidores gravando juntos (um apagava o do
outro), sessão parada com a janela do plano antigo alternando com a nova a cada releitura, e a medida
de sessão aberta com `CLAUDE_CODE_MAX_CONTEXT_TOKENS` virando a janela da conta. Ficaram de fora,
aceitos: arquivo apagado à mão só volta no próximo informe diferente ou na subida, e gravação que
falha tenta de novo a cada releitura (o diário tem teto, o I/O não).

## Retomada sem o plugin do Hangar

09/10/2026, Claude Code 2.1.295. Uma conversa retomada pela tela de criação subiu com
`claude --resume`, sem `--plugin-dir`. A barra personalizada informava `173k/1000k`, mas o
painel mostrava `173k de 200k`. Antes da compactação, o transcript registrava 818.692 tokens;
depois, 173.351. Sem o plugin, não havia janela medida junto do transcript, e a inferência
voltou a 200k quando o uso caiu abaixo desse valor.

A montagem do comando com terminal passou a ter uma fonte para criação, retomada do Arquivo,
retomada de sessão aberta e retorno do modo sem terminal. A inclusão dos plugins também é
compartilhada com o modo sem terminal. Os relançamentos passam o nome da sessão para recompor
a ponte do plugin.

Na prova real, uma cópia de conversa de teste foi retomada com os dois plugins em `--plugin-dir`,
na ordem esperada, e a ponte configurada no processo. A primeira resposta publicou
`72946/1000000`, igual a `73k/1000k` do terminal. O `/compact` manual registrou 72.956 tokens
antes e 5.724 depois; após uma nova resposta, o plugin publicou `50735/1000000`, igual a
`51k/1000k` do terminal. A janela permaneceu em 1M com o uso abaixo de 200k.

- RED, numa cópia com o código anterior: `python -m pytest -q tests/test_registry.py::test_create_keeps_plugins_when_starting_or_resuming tests/test_registry.py::test_resume_keeps_plugins_and_session_bridge tests/test_modo_execucao.py::test_terminal_command_keeps_plugins_and_choices` → quatro falhas em `assert [] == ['/plugins/hangar', '/plugins/outro mod']`; a criação sem retomada já passava.
- GREEN: `uv run pytest -q tests/test_registry.py tests/test_modo_execucao.py tests/test_plugin_bridge.py tests/test_claude_headless.py tests/test_claude_customizations.py tests/test_engines_create.py tests/test_trocar_conta.py` → 415 passaram.

A prova usou uma ponte local temporária, sem reiniciar o servidor nem a sessão de trabalho.
A sessão de prova e a ponte foram encerradas, e a cópia do transcript foi removida.

## Entrada terminal parada sem aviso

(05/10/2026, DELPHI-02, `hangar-server-parte1`.) A sugestão esmaecida lida como rascunho
(`docs/decisoes/windows.md`, "O psmux entende `capture-pane -e`") gerou 35 `composer_busy` em
54 s, uma linha `info` por tentativa, e o app mostrou "Na fila" sem motivo. O escritor devolve
`Deferred` com `cleanup: not_needed`, e `finalize_terminal` só conta tentativa quando a limpeza
foi provada: o teto de duas tentativas nunca chegava. A série agora espaça as tentativas e
aparece na tela depois de 30 s, sem desistir da entrada: rascunho do dono continua sendo do dono.

Na revisão do mesmo dia: com teto de 30 s e nada zerando a série, o dono que enviava um rascunho
longo deixava a mensagem do app parada até 30 s com o terminal livre, e a linha seguinte herdava a
espera de uma linha apagada. O teto caiu para 8 s, a série guarda o id da linha e, durante a
espera, uma captura só de leitura (`composer_free`) libera a tentativa quando o composer está
vazio. O lado Python só traduz `view.input_stalled`; não há espera espelhada lá.

## Reinício no meio de um adiamento

(05/10/2026, DELPHI-02.) Com o composer ocupado, cada tentativa abre despacho, lê a tela e devolve
`composer_busy` sem escrever nada. O Atualizar reiniciou o backend no meio de uma dessas
tentativas: o `Recover` do boot transformou o despacho em incerto, a trava de escrita segurou a
fila e a mensagem nunca mais saiu (sessões `Crack` às 09:09 e `Desktop` às 11:31). O despacho
sozinho não diz se algo chegou ao terminal; daí o estado `staged` até o escritor avisar a escrita.
Python antigo lendo `staged` continua conservador (incerta), e Rust antigo nunca grava `staged`:
nenhuma combinação reenvia o que foi escrito.

## Registro nativo sumido e a prova no /pull

(14/10/2026, servidor em `be14a5ee6`.) Sessão `corrige-credenciais` com Claude Code 2.1.296; às
06:23 outra sessão da mesma conta abriu com o 2.1.299 e o `sessions/<pid>.json` da primeira sumiu.
Daí em diante só o `/pull` do plugin provava a conversa (o transcript não fica aberto com o Claude
parado). O "a" do app foi pelo `Fill`, que consome o `/pull`; a prova da tela leu os fatos antes
de o plugin abrir o seguinte, falhou, a limpeza falhou pelo mesmo motivo e o texto ficou no
composer (`disposition:unknown`, `stage:input_proof`, `code:input_unproved`), segurando a fila por
`delivery_unproved` às 07:44 e 08:26 também. Trocar o modo de execução (reabrir o processo)
resolveu. O teste `terminal_runtime_fill_never_spends_the_only_conversation_proof` reproduz o
resultado exato antes da correção.

## Provedor padrão da abertura

Em 05/10/2026, Nova conversa, o modal e a criação de worktree com sessão começavam em Claude.
O mobile guardava a aba escolhida localmente, mesmo sem abrir uma sessão. CLI, MCP e API também
preenchiam Claude quando o chamador não especificava o provedor.

`last_session_provider` fica no `runtime-config.json` do servidor; `remember_provider` autoriza
gravá-lo após a criação. As interfaces enviam esse campo; CLI, MCP e API automatizada apenas
herdam o padrão. No CLI, `--remember-provider` permite gravá-lo explicitamente, sem a abertura
de auxiliares mudar a preferência humana. `/providers` marca `default` por item, usando o estado de login do Claude e do Codex já
existente, além dos motores configurados. Preferência indisponível ou sem conta conectada,
quando há outra conectada, cede ao provedor utilizável. Escolha explícita continua prevalecendo.

A abertura Codex sem conta explícita usa uma adicional conectada quando a padrão está
deslogada. Isso é escolha inicial por login, sem rotação por cota. Transferência com conta
explícita conserva a conta pedida.

Cobertura escrita em `test_session_defaults.py`, `test_api_providers.py`, `credenciais.test.ts`,
`newChatDraft.test.ts` e nos testes dos seletores: conta única GPT, último provedor, indisponibilidade, opção
explícita, criação recusada e erro de gravação da preferência. Os testes automatizados só rodam
quando solicitados.

Conferência em uso: build `release` do nativo, janela e servidor de dados isolados. Nova conversa
e o modal Nova sessão selecionaram Codex e uma conta adicional conectada com a padrão
deslogada. A abertura simulada com gravação explícita gravou o último provedor, e a reabertura do modal
refletiu Claude depois de uma criação Claude. A leitura do catálogo com contas reais também
foi exercitada, sem abrir sessão.

A PWA foi conferida em 393 × 852, formato de celular. A tela inicial `NewChatHome` tem seu
próprio carregador (`newChatDraft.svelte.ts`), que também precisa aplicar o padrão, bloquear o
envio durante a leitura e enviar `remember_provider`. No fluxo simulado, abriu Codex na conta
conectada; depois de criar por Claude, reabriu em Claude; retirado o login Claude, selecionou
Codex apesar da preferência anterior. Builds do nativo e da PWA passaram. O app Expo não foi
conferido em aparelho; os testes automatizados não foram executados.

A revisão de publicação acrescentou proteção para conta e retomada escolhidas durante a
leitura de `/providers`, além da confirmação do provedor já selecionado. Falha dessa leitura
aparece no mobile e requer uma escolha explícita. Avisos da gravação seguem pela resposta
de criação e do bastão até as interfaces; falha ao mostrar um aviso não torna a criação uma
falha nem provoca repetição. No nativo, a abertura por worktree também conserva esses avisos.

## /select do Codex sem terminal não passa pela rota do terminal Claude

Achado pela prova da parte 4 da migração Rust (Step 27, 06/10/2026): o cartão de aprovação do
Codex sem terminal (gpt-6-luna em "Ask for approval") aparecia na lista e no chat, e
`POST /select` respondia 500. Desde `bead8a454` (03/10) o `/select` chamava `route_sync` antes
de olhar o provedor; `route_sync` abre `prepare_session(name, "claude")`, que sem vínculo Claude
e sem pane levanta `RuntimeError("vínculo gerenciado indisponível; escrita suspensa")`. O ramo
do Codex sem terminal (`adapter.select`), que já respondia o cartão, nunca era alcançado.
Reproduzido em `test_select_on_headless_codex_answers_the_approval_without_the_claude_terminal_route`
com o coordenador real. O `/answer` já filtrava pelo provedor; nas outras rotas que passam por
`wrap_driver`, o Codex sem terminal é desviado antes (`/interrupt`) ou a rota é só de Claude/pane.

O erro que ainda escapar da rota no `/select` sai com código: `TerminalOutcomeUnknown` (a tecla
pode ter chegado) é 409 `erro_sem_confirmacao_resposta`, para ninguém repetir; o resto, anterior à
entrega, é 503 `erro_opcao_nao_convergiu`.

Prova real depois do conserto (`scripts/prova-parte4.py --casos 27`, backend isolado): Codex sem
terminal com cartão → `/select` 200 e a sessão sai do cartão; Claude sem terminal segue 200.

## Codex: retomada longa e envio sem confirmação

Em 08/10/2026, com Codex CLI 0.160.1, um restart do backend foi seguido por 338 reconexões e
45 falhas de confirmação de `turn/start`. O rollout continha 45 cópias da mesma mensagem de
usuário, cada uma recebida pelo Codex. A resposta de `thread/resume` inclui o histórico inteiro:
uma cópia isolada do rollout anterior ao restart, com 17 turnos, já devolvia mais de 16 MB.
O teto de 8.388.608 bytes do WebSocket encerrava a conexão; a exceção genérica virava `deferred`,
a fila liberava o claim e a mesma mensagem era enviada novamente.

A prova com o CLI real usa uma conta temporária sem credenciais, plugins desligados e uma
cópia do histórico anterior ao restart. Não inicia turno de modelo. O cliente da base encerrou
o WebSocket com código 1009 durante a retomada. O cliente corrigido recebeu 16.763.740 bytes,
recuperou os 17 turnos e manteve a conexão para um `thread/read` posterior. O limite do leitor
stdio continua separado; esta mudança remove o teto do WebSocket de loopback nos dois caminhos
de conexão, abertura e reconexão.

O pedido distingue conexão indisponível antes da escrita, recusa JSON-RPC e resultado incerto
após começar a escrita. A entrada é reservada antes do RPC e conserva o claim quando a resposta
se perde ou o envio é cancelado. A execução gerenciada registra `unknown`, usando o contrato
existente, e não repete a operação. A confirmação de Codex só confirma o que encontrou no
rollout, inclusive quando idle; ausência de texto não autoriza liberar a tentativa para reenvio.
Fechamento do WebSocket registra o código no diário, sem conteúdo da conversa.

As regressões cobrem resposta maior que 16 MB em WebSocket real, limpeza de pedido pendente,
distinção entre recusa e ausência de conexão, perda de resposta, cancelamento, confirmação
idle e persistência de operação incerta na execução gerenciada.

Conferência contra a base `e840c9e86`: seis casos novos falharam pelo motivo esperado, sem
erro de importação. Os dois transportes fecharam com 1009; os dois drains emitiram dois
`turn/start` em vez de um; a confirmação idle chamou o drain; a reserva declarou `accepted`
para um resultado incerto. Os mesmos casos passaram com a correção.

## Pergunta lateral (/btw) pelo plugin (08/10/2026)

Prova descartável no Claude Code 2.1.294, sessão `cx-btw-probe` com um mod de teste por
`--plugin-dir`:

- `command.run` recebe o `/btw` embutido (`source: builtin` em `$.command.list()`), com
  `origin.kind = composer`, também no meio de um turno em streaming: o hook roda na hora.
- Responder `{}` sem `next` não abre o overlay e não grava linha nenhuma no transcript; a pergunta
  e a resposta ficaram fora do `.jsonl` nas quatro rodadas.
- `$.model.fork({prompt})`: `nothing-to-fork` em 13 ms antes da primeira resposta; com conversa,
  2 a 11 s, com o contexto (respondeu a palavra-código guardada turnos antes). Toda ferramenta é
  negada ("A model fork cannot use tools"): a moldura do prompt pede só texto.
- Esc no turno principal com o fork em curso não abortou o fork. O fork não aceita sinal nem
  prazo: o painel desiste em 2 min e descarta a resposta atrasada.
- O "f" do `/btw` embutido não continua a conversa lateral: cria um subagente `fork` (herda a
  conversa e as ferramentas) em segundo plano, e a resposta dele entra na conversa principal, que
  responde. `$.agent.spawn({ subagentType: "fork" })` cria o mesmo agente (`meta.json`:
  `agentType: fork`, `isFork: true`), mas agente de plugin responde ao plugin no `turn.complete`
  (o do `state.ts`, repassado por `agentDone`). `$.session.send` para a própria sessão é recusado
  ("no live session on this machine has id…"); `$.prompt.submit` com moldura entra quando a sessão
  fica livre e o modelo principal respondeu ("14 entradas, segundo o resultado da pergunta
  lateral"). O kit de testes apaga o `agentId` de spawn respondido pelo mock: esse caminho só tem
  prova real.
- O validador recusa `$.model` como valor (`typeof $.model.fork`); o suporte sai da versão
  (`$.session.version().base` ≥ 2.1.289, o build mais antigo conferido com `model.fork` e o mesmo
  contrato).
- O painel é registrado depois do `ui.ts` no `index.ts`: assim o `ui.ts` fica por fora na cadeia
  e espelha a árvore (teste "o painel do /btw vai ao app pelo /ui").
- Árvore do próprio plugin espelhada sai com `press.plugin` vazio (o engine só carimba quando ela
  sai do plugin): o clique do app respondia `erro_mod_botao_inexistente`. O `ui.ts` preenche
  `hangar` na cópia (`stampOwn`).
- `$.ui.open`/`$.ui.close` chamados pelo próprio plugin não passam pelos hooks `ui.open`/`ui.close`
  dele: o painel fechado pelo botão ficava no app e o clique nele dava "terminal estreito". O
  `btw.tsx` avisa o `ui.ts` por `ownPane` (`bridge.ts`).
- Reiniciar só o filho Rust perde o espelho: o plugin só reenvia o `/ui` quando a árvore muda, e
  até lá o app não vê `caps` e bloqueia o `/btw`. Vale para todo mod; não mexido aqui.
- Validação: pela rota do compositor nativo (`POST /input`), `/btw` em repouso e no meio de um
  turno de ~1.250 palavras, que terminou inteiro; transcript sem a pergunta nem a resposta; Repetir,
  Anterior, Recentes, Copiar, Limpar e Fechar pela rota do clique (`/plugin/press`).
- Sem terminal (`claude -p` em stream-json, como o Hangar abre): o `/btw` embutido responde "/btw
  isn't available in this environment" como comando local, gravado no transcript, antes de qualquer
  hook. Comando registrado pelo plugin roda, mas a chamada fica no transcript como
  `<command-name>`/`<command-args>` (a pergunta entra no contexto). Um nome que nenhum comando atende
  (`/hangar-btw`) passa pelo `prompt.submit` com origem `sdk`; descartado ali, o transcript guarda só
  o `queue-operation` da fila e um `system/informational` com o motivo do descarte (o modelo não os
  lê), e o stream fecha com `result` de `num_turns: 0`. Prova com o plugin desta branch e uma ponte
  descartável: `caps` na largada, `data` de "pending" a "done" e o fork com o contexto.
- A sessão sem terminal do Hangar nasce com o plugin do checkout do backend em uso
  (`plugin_bridge.PLUGINS_ROOT`): a prova dentro do Hangar só vale com o backend rodando desta
  branch.

## Organização mínima do ditado

Prova da issue 146 em 10/10/2026: Claude Code 2.1.296 e Codex CLI 0.162.1 executados pelo construtor
Rust do organizador, contra provedor HTTP de captura local e autenticação sintética. O exemplo que
fazia a captura, `crates/hangar-server/examples/dictation-context-probe.rs`, reutilizava esse
construtor, sem uma segunda lista de flags; saiu do repositório e a última versão está no commit
`2b7be29cc`. Iscas de projeto, hook, plugin e skill ficaram fora do pedido.

Na prova anterior com autenticação API, Claude enviou `tools=[]`, prompt de estilo e transcrição,
com payload de 3.465 caracteres. Na prova OAuth com Claude 2.1.296 em 10/10/2026, a captura teve
4.940 caracteres e confirmou Bearer sintético da conta de destino, com `tools=[]` e todas as iscas
globais, de projeto, hooks, plugins e skills ausentes. Além do texto fornecido pelo Hangar, o SDK
acrescentou identificação da conta em `userEmail` e um bloco `Environment`: diretório temporário,
estado Git, plataforma, shell, versão do sistema, modelo/data e orientação interna sobre downloads.
Esse contexto adicional é overhead do SDK observado nesta versão, não histórico da conversa nem
instruções carregadas do projeto; seu tamanho varia com os metadados. Não é correto descrever
essa captura OAuth como contendo literalmente só prompt e transcrição.

A [referência oficial do CLI](https://code.claude.com/docs/en/cli-reference) e o `--help` instalado
documentam que `--exclude-dynamic-system-prompt-sections` desloca contexto para a primeira mensagem,
sem removê-lo, e é ignorado com `--system-prompt`. Não foi encontrada opção suportada para retirar
esses metadados mantendo OAuth e `--safe-mode`. A prioridade é conservar a assinatura da conta,
sem alterar o CLI, copiar tokens ou trocar autenticação.

Codex enviou `tools=[]` e exatamente dois itens de entrada: developer do estilo e user da transcrição,
com 4.417 caracteres. São tamanhos do JSON capturado, não contagens de tokens reais: o provedor
da prova devolvia uso sintético e nenhum modelo externo foi consumido.

`--ignore-user-config` sozinho ainda deixava ferramentas de perguntas/goals e quatro skills
sistêmicas na entrada do Codex. O construtor desliga esses recursos, instruções de ambiente,
permissões, apps e colaboração, além de usar `model_instructions_file` explícito em diretório
temporário. Plugins, hooks, MCP, shell, busca e geração de imagem ficam desligados. `CODEX_HOME`
continua o da conta de destino; só autenticação e configuração necessária do provedor são lidas.
A conta padrão mantém seu store de autenticação; contas administradas usam arquivo.

Claude usa `--safe-mode`, ferramentas vazias, MCP vazio estrito, sem slash commands nem persistência.
API key vai no ambiente privado; `apiKeyHelper` entra em settings mínimos. OAuth e keychain permanecem
na conta de destino, sem copiar tokens. O catálogo Claude compartilhado usa o mesmo isolamento.

Os subprocessos herdam somente ambiente permitido. stdout/stderr são drenados e saídas brutas
não entram no diário. O prazo único começa na entrada da organização e inclui configuração,
referências, resolução do destino, fila do catálogo e execução. O CLI só inicia com orçamento
restante; cancelamento mantém a guarda da conta até encerrar a árvore. A prova de prazo/cancelamento usa conexões de sincronização e um descendente
segurando stdout: ambos encerram antes de liberar a pasta e a guarda da conta, sem waits artificiais
nos testes. O resolvedor Claude é compartilhado com o leitor de contas, incluindo instalação npm
no Windows.

## Claude com terminal segura a fila no turno (14/10/2026)

Até o PR #137 a drenagem do terminal só esperava a caixa de digitar: com o Claude trabalhando, a
mensagem era digitada e ficava na fila interna do Claude Code, onde o app não a apagava nem a
editava. Decisão do usuário (spec `2026-10-14-queued-messages-panel-design.md`): a mensagem fica no
Hangar durante o turno, no painel "Na fila", e sai sozinha quando o Claude para. O mecanismo
anterior está em [superado](superado.md#drenagem-do-terminal-no-meio-do-turno-e-chip-mandar-agora-do-claude).
O corte do painel de agentes do #137 continua valendo.

- Quem diz "parado" é o `InputFacts.idle` (`terminal_facts.rs`): registro nativo `status: idle`;
  sem ele, o estado do plugin vivo; sem ele, o marcador de hook. A tela só decide sem nenhum dos três.
- Logo depois de uma entrega o registro nativo ainda diz `idle` por um tique: sem a espera do
  `turn_start_wait` (3 s, armada só quando a entrega encontrou o Claude parado), o próximo lote
  poderia sair antes de o turno reservado aparecer ocupado. O Orientar no meio do turno não arma a espera.
- O recado de outra sessão pelo socket nativo continua no meio do turno: é o canal do próprio
  Claude Code para isso, e segurá-lo atrasaria a conversa entre sessões. O socket existe em toda
  sessão recente, mas só o texto com prefixo de recado vai por ele; por isso a condição de segurar é
  o texto, não a presença do socket. Os fatos da drenagem não trazem o socket (ele depende do
  texto): o recado candidato relê os fatos com o próprio texto antes de passar à frente.
- Comando de barra não é segurado (vai à fila do Claude Code, como antes), mas com mensagem
  esperando no Hangar é recusado: a troca de conversa esvazia a fila, e um `/clear` nessa hora
  apagaria em silêncio o que a pessoa já tinha mandado.
- `ctrl+x ctrl+s` interrompe o turno e manda o que está na fila interna do Claude Code (inclusive
  o que a pessoa digitou direto no terminal): o "Orientar" por item digita só a escolhida antes de
  apertar, mas não separa o que já estava lá. A tecla só sai com a marca `ctrl+x ctrl+s to send now`
  na tela (até três leituras com o Claude trabalhando, uma com ele parado); sem ela, o Claude já
  tinha parado e levou a mensagem como envio comum.
- Limite que fica (15/10/2026, revisão final): o app recusa comando de barra com mensagem
  esperando, mas `/clear` ou `/resume` digitados direto no terminal no meio do turno não passam
  pelo app. O Claude Code troca o session-id, o vínculo da sessão muda (`Action::Clear` na troca,
  `gateway.rs`) e as mensagens seguradas saem da fila sem entrega. Mudar isso exigiria a fila
  sobreviver à troca de conversa, contra o invariante de que a fila é da conversa; fica documentado.
- O `/steer` sem corpo, que o chip "mandar agora" de um app antigo ainda manda, vira o Orientar da
  primeira entrada esperando (`steer_first` no ator): só promover a fila interna do Claude Code
  deixaria a mensagem do Hangar para trás. Sem entrada esperando, o comportamento é o de antes.

Em 18/11/2026, o Claude Code 2.1.327 manteve o registro nativo ocupado enquanto a tela avisava que
esperava um subagente em segundo plano. O Hangar reteve uma entrada por 10 min e 10 s.
Em um tmux isolado, o mesmo Claude Code aceitou outro prompt com Enter e o registrou no
transcript em 0,2 s. O subagente terminou depois da entrada do novo prompt. Em outro caso, a entrada
já constava no transcript cinco segundos antes de o Hangar avisar que ela continuava esperando.
O recibo da própria entrada agora encerra a tentativa de antecipação. A indicação de subagentes
em segundo plano só é usada para liberar o despacho de prompts.

Em 24/11/2026, com o Claude Code 2.1.331, o turno principal acabou com um subagente em segundo plano
e a tela ficou só com a caixa livre e o painel de agentes abaixo dela (`● main` /
`◯ general-purpose … · ↓ 203.8k tokens`), sem a linha "Waiting for …". O registro nativo seguiu
`busy` e o Hangar reteve uma mensagem por 10 min 46 s (`terminal_turn_hold` das 14:05:14 às 14:16:00
UTC), até o subagente acabar. O painel abaixo da caixa, sem linha viva acima dela, passou a valer
como a linha de espera.

## Catálogo de comandos e reload-plugins

(16/10/2026, Claude Code 2.1.301.) `GET /api/sessions/{name}/commands` do Claude passou a ser
composto no Rust (`commands/`). O Python perdeu o compositor, os scans, a sonda e sua ponte de
filtro. Nas portas que atende, conserva autenticação e repasse por `forwarded`; sem Rust,
responde 503 `commands_need_rust_server`. O contrato interno é 73 nos dois lados. O catálogo
do Codex conserva o handler que já tinha.

O desaparecimento de `/reload-plugins` tinha duas causas: a reserva Python não o incluía e a
sessão sem terminal o excluía. O CLI medido inclui o nome tanto em `initialize.commands` quanto
em `system/init.terminal_slash_commands`, mas aceita sua execução por frame de usuário no
stream-json. A prova real devolveu código 0 e o resumo dos componentes recarregados. Por isso o
novo catálogo corrige essa exceção, preservando a exclusão dos demais comandos só de terminal.
A [referência oficial de comandos](https://code.claude.com/docs/en/commands) documenta a execução
sem terminal e o limite das alterações de MCP de plugins.

Os casos de `crates/hangar-server/tests/it/commands_cases.rs` foram capturados executando o Python
do commit de origem, com HOME temporário. A comparação conserva campos, nulos, ordem, nomes do
frontmatter e a prioridade da primeira ocorrência. Os casos incluem YAML 1.1, chaves repetidas,
tags, BOM/CRLF e metadados inválidos; o scanner do catálogo de configurações tem outras regras
e não foi substituto para essa composição.

A leitura dos eventos YAML preserva os construtores do SafeLoader antes de projetar texto e
truthiness. Isso inclui zeros sexagesimais, tags explícitas, datas inválidas, binários, conjuntos,
pares ordenados, aliases e merges. Erro de construção em campo não consumido também descarta o
cabeçalho inteiro. Inteiros têm precisão arbitrária, pois componentes sexagesimais podem se
anular. A limpeza textual conserva os separadores U+001C a U+001F tratados por `str.split()`.

A sonda não envia prompt: usa `control_request initialize`, com a pasta, a conta, as escolhas
de plugins e skills e os `--plugin-dir` da sessão. Sem pasta de sessão, usa um diretório temporário
e só as configurações da conta. Há uma execução por contexto/assinatura, teto de 120 s e espera de
600 s após falha. O processo e os hooks filhos ficam contidos
no grupo Unix ou no Job do Windows até terminar. O exemplo `commands-probe` mede a composição;
`--native` confere o initialize do CLI instalado sem consumir um turno de conversa.

(12/11/2026.) Consultar em pasta temporária com `--setting-sources user` omitia os comandos de
plugins habilitados pelo projeto, embora estivessem no `/` do terminal. Uma instalação de prova
com Claude real devolveu zero comandos do plugin nessa consulta e `pmedico:help` na pasta do
projeto, com `user,project,local`. A conta, a pasta, as escolhas da sessão e os diretórios dos
plugins agora identificam o cache; configurações de projeto e a volta de uma pasta de plugin
invalidam sua assinatura. A primeira abertura espera a consulta compartilhada terminar, para
não fixar a lista de reserva no menu. O cache de outro projeto não substitui o dela. O exemplo
`commands-probe --context <home> <conta> <projeto>` publica o catálogo desse contexto em JSON,
sem abrir uma sessão de conversa ou enviar prompt.

No Windows, a caracterização também conserva a extensão sem distinção de caixa e a ordem do
`WindowsPath`, que decide os metadados de nomes repetidos. A prova do prazo expôs outro detalhe:
`Child::wait` do Tokio fecha `child.stdin`; a solicitação retira e conserva esse cano durante
o initialize, para a espera do líder não encerrar a sonda antes da resposta.

O scan reaproveita os metadados da entrada do diretório no Windows, onde essa leitura evita uma
consulta extra por arquivo. Links simbólicos continuam sendo seguidos explicitamente. No cache
da sonda, leitura do resultado e registro da execução compartilham a trava da publicação: uma
resposta publicada nesse intervalo não pode disparar uma segunda sonda da mesma assinatura.

## Agrupamento durável da fila (15/10/2026)

O usuário confirmou que as partes de um pedido devem chegar juntas: enviar só a primeira no
fim do turno permitia ao agente começar a responder antes de receber o restante. O servidor
Rust reserva todas as mensagens comuns já esperando, na ordem do painel, e une os textos com
uma quebra de linha. Não há espera para capturar mensagens futuras. Recados, comandos, respostas
reservadas e Orientar individual conservam seus canais.

`ClaimBatch` grava uma linha com identidade própria e os IDs originais. Uma mensagem só também
sela o corte, conservando seu ID. A reserva não pode ser editada ou reordenada. Ausência comprovada
de escrita permite retentar o mesmo lote; entrega possível conserva a tentativa incerta. Recuperar
o diário não rematerializa os membros. A confirmação exige o texto inteiro e confirma todos os
IDs; a prova por imagem inclui o texto completo e os hashes dos bytes, tanto no formato original
quanto no formato da TUI do Claude, que retira o path e acrescenta `[Image #1]`.

O preparo e a validação acontecem antes da persistência da reserva. Claude sem terminal conserva
os blocos de imagem preparados para o despacho e para retomadas, sem reler arquivos que podem ter
mudado. Codex conserva o input preparado. O tamanho inclui a serialização do frame; no terminal
o transporte leva texto e referências, e a TUI lê os arquivos. Recusa de tamanho deixa os membros
editáveis, com problema visível; editar ou apagar permite nova tentativa. Arquivos especiais não
são lidos como imagens. Confirmado o lote, os bytes preparados saem da linha e os recibos de
reserva guardam só os IDs, para não multiplicar anexos no diário.

Provas automatizadas: reserva, corte unitário, recuperação, entrega incerta, recibo integral,
tamanho de texto/JSON/imagens, preservação dos bytes, arquivo especial, entrega nos quatro modos,
chegada posterior, dois consumidores, reconexão e histórico único. O retrato do hub conserva a
retirada de até toda a capacidade da fila numa publicação, impedindo que quadros atrasados de
membros desse corte ressuscitem suas bolhas. A prova real usa processos dos CLIs e modelo local
controlado, com três partes e imagem; não depende de Orientar.

## Subagente Claude interrompido sai de "rodando" (12/11/2026)

Um `Agent` de fundo só fecha no chat pelo `<task-notification>` no transcript do pai. Interrompido
(o arquivo `subagents/agent-<id>.jsonl` termina num `user` "[Request interrupted by user…]"), ele não
gera aviso, e o cartão ficava "Executando há 9 h" na DELPHI-02. Agora a rota de subagentes lê essa
marca como fim (`state: "failed"`, `endedAt` da marca; resposta depois dela desfaz). O plugin marca
`running` no lançamento e só fecha pelo mesmo aviso, então o `running` dele não basta: o registro
guarda quando ele chegou (`AgentLife.since`), e a interrupção mais nova que isso vence; a retomada pelo
`SendMessage` grava um `running` novo, posterior à marca, e o agente segue rodando. A causa estava no
plugin: o `turn.complete` abortado de um agente de fundo era ignorado à espera da task-notification,
que na interrupção não vem; agora ele grava `failed` (`state.ts`), e a leitura do arquivo fica para
quando o plugin não está ligado. Os clientes só obedecem `failed`: o plugin grava `finished` também no
aviso de quem só espera o próprio trabalho de fundo ("is waiting on its own background work"), e esse
segue vivo. O casamento com o arquivo vai pelo agentId (`agentIdentities`, agora no core e usado pelo
web também), porque dois agentes com o mesmo prompt não casavam com nenhum. Celular e web tiram da lista de rodando o agente que o servidor deu
como encerrado (`subagentEnded` no core); no nativo, `pinned_running` faz o mesmo na faixa fixa, e o
cartão da conversa já seguia o estado do servidor (`effective_agent`). Só nesse sentido: o servidor
nunca reabre um agente que o transcript deu como terminado. Testes:
`claude_agent_ending_on_an_interruption_is_reported_ended_until_it_answers_again`,
`subagentEnded` em `packages/core/src/activity.test.ts` e
`claude_agent_the_server_reports_ended_leaves_the_running_strip`.

## Subagentes Codex no painel de atividade (28/10/2026)

O binário instalado `codex-cli 0.165.0` grava os filhos como rollouts próprios com
`source.subagent.thread_spawn.parent_thread_id`, `agent_path`, apelido e papel. A leitura real
do app-server mostrou conversas filhas ativas com comandos, enquanto a rota de subagentes do
Hangar devolveu `200 []`: o leitor procurava o diretório `subagents/agent-*.jsonl` do Claude.
O caminho de atividade também reconhecia `Agent`/`AgentSwarm`, mas não o lançamento Codex;
notificações de outras threads eram filtradas para proteger o estado da conversa principal.

O schema extraído do próprio binário confirma `collabAgentToolCall`, `subAgentActivity`,
`parentThreadId`, filtro de fontes de subagente e `canAcceptDirectInput`. O estado dos filhos
precisa de um caminho separado no runtime, preservando o filtro do estado principal. A leitura
de arquivos serve ao histórico e à descoberta, sem inferir fim por falta de escrita. Rollouts
com contexto herdado contêm eventos antigos do pai; só a parte própria do filho alimenta a
atividade e a conversa mostradas no detalhe.

O fonte Codex local `0.163.0` já recusa `turn/start` e `turn/steer` diretos em filhos V2; essa
restrição é tratada pela capacidade publicada pelo app-server, sem presumir que todo filho a
aceita. O compositor existente mostra o bloqueio traduzido quando a capacidade não foi provada.
As telas reaproveitam lista, estado e renderizador de conversa existentes. `link:true` continua
sendo sessão Hangar vinculada, uma responsabilidade distinta dos filhos nativos do Codex.

Implementação local nos leitores, runtime e clientes, com casos de regressão escritos e revisão
estática. As correções incluem invalidação de mensagens na troca do pai, descarte de RPCs
estrangeiras recuperadas, confirmação do turno no envio, atualização do painel após conclusão
e retomada, descarte de respostas de outra conversa e reconciliação após reconexão.
Testes focados do core, PWA, Expo e servidor passaram, assim como os checks de tipos. Servidor,
PWA e nativo compilaram; servidor e nativo foram ativados localmente, com o executável em uso
conferido por hash. Na tela, o mesmo filho abriu sua conversa própria, retomou, mostrou a
ferramenta em execução e voltou a terminado, sem repetir o histórico herdado. O envio direto
ficou bloqueado com o motivo publicado pelo Codex. A prova também encontrou recusa de spawn
com `is_error:false`: sem identidade de filho, a tentativa deve terminar, em vez de conservar
um cartão rodando. Protocolo e nativo passaram nos comandos focados; os dois auxiliares de
schema ficaram ignorados no comando normal. A prova com a lista aberta encontrou o snapshot
desatualizado do painel: a recontagem agora entrega a mesma leitura à aba e invalida respostas
anteriores. O detalhe adota a retomada do mesmo filho e volta a consultar, sem reabertura; a
transição invalida também o detalhe antigo em voo. A versão recompilada confirmou na tela a
retomada com o detalhe aberto e a linha Rodando com modelo, chamadas e ferramenta atual.


## O Kimi segue a entrega dos outros e não lê pergunta da tela (27/11/2026)

O commit `f702a2b57` (26/11) tirou o Kimi da escolha automática: o Ctrl+S promove a fila inteira da TUI,
inclusive o que uma escolha anterior mandara esperar. Os clientes também o deixavam fora do Direto e do "Na
conversa": a mensagem ficava na fila da TUI, com a bolha antiga e o chip "N na fila · mandar agora".
Decisão do usuário em 27/11/2026: o Kimi segue exatamente a regra dos outros; com envio direto nas
configurações, envia direto. O `ctrl-s` do Kimi injeta no turno sem parar nada (medido na seção do steer),
então "Na conversa" vira o mesmo envio direto. O risco aceito: uma mensagem que a fila mandou esperar na
TUI entra junto quando outra é orientada.

Desde a migração para o Rust (`2239369f6`, 08/11), o estado do Kimi passava pelo leitor de tela do Claude
Code. O Kimi desenha a mensagem da pessoa como `❯ texto`; com número, `❯ 1. corrige…` casava com o cursor
de menu numerado e a sessão aparecia esperando resposta, com as linhas da mensagem como opções. Os painéis
reais do Kimi não usam esse cursor (aprovação com `▶ 1. Approve`, pergunta com `→ [1] …`) e as perguntas
dele já vinham do `wire.jsonl`. A leitura de tela do Kimi não publica mais menu; o rodapé do painel
continua impedindo que o Hangar digite ou aperte Escape sobre ele.

## Permissões e envio direto do Kimi (27/11/2026)

A CLI 2.8.1 oferece manual (`Always Ask`), yolo (`Ask When Needed`) e auto (`Never Ask`).
`/permission` abre uma lista com as três escolhas. Na abertura existem `--yolo` e `--auto`;
sem flag, a CLI lê seu padrão. Não há flag manual de abertura. O desktop nativo e o Expo
mostram os três modos na conversa, e os dois modos por flag mais Padrão na criação.

O Kimi permite reordenar ou remover a peça de modo do rodapé e substituir a linha por um
comando. Inferir manual pela ausência de um prefixo podia manter auto enquanto o Hangar
confirmava manual. O evento durável `permission.set_mode`, filtrado pelo agente principal,
é a fonte do modo. A leitura usa o mesmo leitor incremental e limitado em memória da barra.
Antes de existir conversa, a confirmação vem do `← current` do seletor, fechado antes da resposta.

As flags de abertura sobrepõem o modo de uma conversa retomada. Reaplicá-las após uma troca
manual elevava a permissão na restauração. O comando de retomada preserva o modo persistido
pela CLI, sem as flags da criação.

Sem `permission.set_mode` do agente principal, o modo é manual: na CLI 2.8.1 o estado nasce
`manual` (`defineState("permissionMode", () => "manual")`), e tanto o `defaultPermissionMode`
do config quanto `--yolo`/`--auto` passam por `setMode`, que grava o evento durável na
primeira vez mesmo sem mudança (`permissionMode.configured`).

Limite conhecido: o spec de uma sessão Kimi aberta com `--yolo` grava `"permission":"yolo"`,
valor que a versão anterior não lê. Depois da volta da atualização, restaurar ou reabrir essa
sessão pelo spec falha com `restore_spec_unreadable`; as demais sessões não mudam.

O Ctrl+S orienta a fila da própria TUI e a resposta é assíncrona. Conferir uma única captura
300 ms depois podia responder sem confirmação enquanto a orientação estava em andamento.
O driver agora aguarda o desaparecimento da fila por até 5 s e nunca repete a tecla nessa
espera. O prazo esgotado continua incerto; não autoriza redigitar a mensagem.

Costuras verificadas: controle público do ator com E/S externa simulada e relógio pausado;
leitura incremental de eventos reais em arquivo temporário; comando público de abertura e
retomada; opções compartilhadas; seleção na folha real de ajustes do Expo. As simulações não
comprovam o tempo de resposta do serviço do modelo nem executam um turno de produção.

## Condutor de terminal em crate próprio (28/11/2026)

O `hangar-terminal-drive` recebe o alvo da sessão e a implementação de `OtherIo`. Ele decide
quando digitar, como comprovar o texto e como responder ao menu ou à interação nativa. Os testes
usam a mesma implementação do condutor com capturas e E/S controladas. A implementação real de
`OtherIo` continua no `hangar-server`.

A identidade das interações tem testes no `hangar-interactions`. O servidor continua conferindo
o envelope HTTP desses erros. As provas do texto visível no compositor ficam com os leitores de
tela em `hangar-other-terminal-policy`.

**Medição incremental no Linux com Cargo 1.100, perfil de desenvolvimento, dois jobs.** Em cada
lado, o alvo foi aquecido e a mesma edição temporária de uma linha foi feita no condutor. Rodaram
os mesmos 39 casos. No `d426003f7`, `cargo test -p hangar-server --test other_terminal_drive`
levou **288,972 s** e compilou seis unidades do servidor. Com a extração,
`cargo test -p hangar-terminal-drive --lib -- --skip drive_agy_tests` levou **0,922 s** e compilou
uma unidade do crate novo. Os 15 casos adicionais de controle do Antigravity e do Kimi também rodam no alvo normal
`cargo test -p hangar-terminal-drive --lib`.


## Contexto portável na troca de agente (29/11/2026)

Pedido: continuar uma conversa do Antigravity no Claude ou no Codex e preparar a separação de
origem e destino para outros agentes. O usuário escolheu explicitamente o comportamento do T3
Code depois da leitura da `main` dele no commit `2933415fd`, preservando o mecanismo de troca
entre contas Claude.

A referência é `packages/provider-core/src/server/handoffBudget.ts` e
`apps/server/src/orchestration-v2/ContextHandoffDelivery.ts` do T3 Code. O algoritmo de seleção
foi adaptado para Rust, com a licença em `hangar-conversation-transfer/LICENSE-T3`.
A seleção começou com 16.000 bytes, incluindo o JSON e a atribuição. A [correção da unidade](#seleção-do-histórico-entre-agentes-12122026)
ampliou o limite para 64.000 bytes. A importação Codex ainda confere a capacidade efetiva e reserva espaço para continuar.
A fonte completa fica em disco e é citada no contexto, permitindo recuperar o que ficou fora.
Não há resumo gerado por outro modelo.

As provas focadas separam conversão, seleção, serialização retomável do Claude, publicação do
histórico completo e seleção da conta pelo aplicativo. Claude e Codex retomaram conversas
preparadas e recuperaram um marcador presente só no histórico. O desktop foi conferido com
os componentes reais e uma API de dados isolada; a recuperação usa regressões do coordenador.
Isso não comprova uma transferência física completa de uma sessão Antigravity; esse limite
fica explícito no PR.

## Monitor de terminal em crate próprio (29/11/2026)

O `hangar-terminal-monitor` reúne o monitor, as transições temporais, as bordas de entrega,
a memória de permissões, a projeção dos cartões do plugin e a política de prévia. Depende do
`hangar-core`, dos contratos de API e de interações, sem depender do servidor.

O `hangar-server` implementa `Sources` e conserva a captura no pool ou no subprocesso,
a leitura de sidecars e do transcript, a ligação ao runtime, o hub e a publicação. A classificação
de diagnósticos e o registro de resposta visível chegam pela fonte; não há segunda tabela de
códigos nem outro produtor de telemetria. Os caminhos públicos de `state` reexportam os mesmos
tipos, preservando os consumidores e os formatos de eventos.

Os testes da política acompanham a implementação; a prova de um monitor por hub continua no
servidor, junto da composição que ela exercita. A comparação incremental usa uma edição de
comentário no monitor, o mesmo teste de contagem de rodadas, perfil de teste e um job, com cache
aquecido; os tempos e o alcance da prova ficam no relato da extração.

## Plugin recarregado fica com o `/pull` (01/12/2026)

Depois da atualização de 01/12 às 14:26, três sessões Claude com terminal da mesma máquina tiveram o `/pull` do plugin recusado com `plugin_instance_conflict`: o
`--plugin-dir` aponta para `~/.hangar/current/plugins/hangar`, o Claude Code recarrega o plugin quando o
`current` muda, e o módulo velho continua com o próprio laço, com outro id de instância. O velho seguiu dono,
pegou uma entrega que não confirmou (`plugin_uncertain`) e parou de puxar (`plugin_off`, 121 s); o novo
esperava 30 s a cada 409. Numa delas o `sessions/<pid>.json` do Claude estava com 0 bytes desde 13:46,
então o `/pull` era a única prova da conversa: com ele fora, a resposta à pergunta saiu 502
`erro_envio_falhou` (`no_safe_delivery`) às 14:39 e às 14:40. O mesmo 409 aparece no log depois das
atualizações de 30/11.

## Troca automática e transferência universal entre os quatro harnesses (02/12/2026)

A troca automática por limite deixou de ser exclusiva do Claude e passou a cobrir `Claude`, `Antigravity`,
`Codex` e `Kimi`, junto da transferência manual entre quaisquer dois desses quatro harnesses na mesma
sessão.

### Desenho e contratos

- **Política e armazenamento (`crates/hangar-limit-switch/`):** crate próprio sobre o `hangar-core`, com
  `LimitSwitchConfig` (`enabled`, `allow_cross_harness`, `harness_order`, `disabled_accounts`), validação
  sem duplicatas nem ausências dos quatro harnesses, persistência atômica em `~/.hangar/limit-switch.json`
  e decisão pura (`decide`). A decisão prioriza sempre outra conta elegível (logada, habilitada, não
  marcada como gasta e com uso abaixo do teto, preferindo cota medida menor; conta Claude só com cota
  lida, como na abertura) no mesmo harness; sem
  folga ali e com `allow_cross_harness` ligado, percorre `harness_order` (padrão
  `Claude → Antigravity → Codex → Kimi`).
- **Configuração HTTP (`GET`/`PUT /api/limit-switch/config`):** rota exclusiva do dono (`gate` +
  `not_owner`, ausente na porta 8766 do convidado). Arquivo ausente ou JSON corrompido devolve o padrão
  (com registro no diário); carga inválida no `PUT` devolve `422` (`erro_corpo_invalido` ou
  `limit_switch_config_invalid`).
- **Cota do Antigravity sob demanda e marcas de esgotamento:** antes de decidir a troca ao bater o limite,
  o coordenador chama `refresh_agy_accounts` só na conta padrão para atualizar a leitura do Antigravity sem furar o
  intervalo mínimo nem consultar o Google fora do `/usage`. `limit-spent.json` normaliza chaves por
  credencial (`claude:<path>`, `codex:<path>`, `antigravity:<path>`, `kimi:<provider>`), preservando
  chaves legadas do Claude.
- **Dossiê sem ferramentas e entrega universal (`hangar-conversation-transfer`, `hangar-codex-transfer`,
  `runtime/claude_reopen/transfer/`):** `portable_dossier` seleciona apenas turnos de texto de usuário e
  assistente, escapando tags aninhadas e removendo dossiês inline anteriores em trocas encadeadas.
  No Codex, `hangar-codex-transfer` usa `128_000` como fallback conservador de janela de contexto quando
  o modelo não informa o limite. Em destinos Antigravity e Kimi, o contexto é anexado ao primeiro turno
  com `<hangar-handoff-context transfer_id="…">…</hangar-handoff-context>`, removido ao publicar
  `/history` e ao conferir respostas automáticas (`auto_continue`, `link_return`, `limit_switch`).
  O agendamento `when_idle` funciona nos quatro pares de origem e destino.
- **Clientes (Desktop nativo e Expo):** nova tela `Troca automática` em Configurações nos dois apps
  (com suporte a servidor antigo em 404 sem código, aviso de carregamento/erro/vazio/sucesso, reordenação
  dos quatro harnesses e alternância por conta, mantendo contas novas ligadas por padrão), seletor de
  modelos/contas cobrindo os quatro harnesses e dica de tour ancorada em `settings-limit-switch`.

### Provas unitárias realizadas

- `hangar-limit-switch`: validação de configuração, serialização/persistência atômica, decisão no mesmo
  harness, ordem customizada, `allow_cross_harness: false`, contas desabilitadas/deslogadas/gastas e
  prioridade entre cota medida e não lida.
- `hangar-conversation-transfer` e `hangar-codex-transfer`: geração de `portable_dossier` sem ferramentas,
  remoção de `<hangar-handoff-context>` em trocas encadeadas, escape de tags no texto e fallback
  `128_000` de capacidade no Codex.
- `hangar-server`: contrato HTTP de `/api/limit-switch/config` (dono, convidado 403, anônimo 401, 422 e
  fallback de disco corrompido), normalização de `spent_key`, transferência entre os quatro harnesses,
  remoção do bloco inline em `transfer_history` e `input`/`auto_continue`/`link_return`.
- `desktop-native`, `packages/core`, `mobile` e `frontend`: testes de estado/parsing da tela de Troca
  automática, transferência no seletor, âncoras/dicas do tour, animações de novidade, escala de fonte
  (`fontScaleGuard.test.ts`) e paridade de traduções (`i18nGuard.test.ts`).

## Conta adicional do Antigravity sem terminal (04/12/2026)

- **Medido no `agy` 1.5.24 (Linux), sem login:** `GEMINI_HOME` continua ignorado (`agy models` gravou o log em
  `~/.gemini/antigravity-cli/log`). `agy acp --gemini-dir <pasta>` criou `config/` e `antigravity-cli/` dentro da
  pasta e nada novo em `~/.gemini`; o `initialize` respondeu e o `session/new` pediu login ("Authentication
  required"). O CLI principal recusa a opção (`flags provided but not defined: -gemini-dir`). Com `HOME` trocado e
  `$HOME/.gemini` sendo um atalho para a pasta da conta, `agy models` gravou só na pasta da conta.
- **Referência:** o T3 Code roda cada conta Google como instância própria com
  `agy acp --gemini-dir <perfil> --app-data-dir antigravity-acp`, `GEMINI_HOME`, `SSH_CONNECTION` falso e
  `AGY_ACP_FORCE_FILE_STORAGE=1`, e o `agy usage` com `HOME` próprio. O token fica em
  `<app-data-dir>/antigravity-oauth-token`; o Hangar usa o `app-data-dir` padrão (`antigravity-cli`), o mesmo que o
  `HOME` próprio enxerga.
- **`AGY_ACCOUNT`** do binário escolhe a conta de plugin (`gh` etc.), não a conta Google.

## Login da conta padrão do Antigravity no arquivo dela (04/12/2026)

- **Caso real (agy 1.5.24, Linux):** a padrão foi logada às 10:29 numa conta Google; uma sessão sem terminal aberta na
  véspera, logada na outra conta, seguiu viva por 27 h e renovou o token às 19:24 (`token refreshed` no log dela).
  A partir daí o `agy models`, o `/usage` e a sessão nova das 19:44 na padrão entraram na conta da véspera, já sem
  cota; às 19:50 outra sessão renovou e a padrão voltou para a conta certa. A conta da padrão era a do último
  processo que renovou, não a do último login. A conta adicional, com login em arquivo, não mudou em nenhum momento.
- **Decisão:** a padrão também usa `SSH_CONNECTION` falso e `AGY_ACP_FORCE_FILE_STORAGE=1`, e o login dela fica no
  arquivo do `~/.gemini`. Quem tinha só o login do chaveiro entra de novo uma vez pela tela de contas. O `agy` aberto
  fora do Hangar continua no chaveiro.
- **Cota e renomear:** a lista de cotas lia o arquivo da padrão em toda linha do Antigravity, e o rename de uma sessão
  sem terminal reabria pelo sidecar do Claude (`runtime_binding`, sessão parada no nome antigo); agora cada conta lê o
  arquivo dela e o rename reabre pelo sidecar do Antigravity.
- **Revisão:** o `agy` de fora do Hangar segue no chaveiro e a statusline dele gravava a cota de outra conta na
  padrão, então só o `agy` com o `SSH_CONNECTION` do Hangar grava; a cota do login antigo sumia só no logout pelo
  Hangar, então o `/usage` sem login também a apaga.

## Bancada fora da memória do Hangar (17/12/2026)

A memória privada do Hangar passou a recusar toda sessão da bancada, também a `bench_env: "user"`. Antes só a
`clean` e a `user_no_memory` eram recusadas, e só pelas tools: o resumo da sessão e o resumo de abertura passavam.
A bancada roda cada competidor numa cópia nova do repositório (`<trabalho>/<rodada>/<caso>/agent`), que a memória
reconhece como projeto novo. Em 16/12/2026 isso deixou 92 projetos chamados "agent" na memória do dono, 62 vazios e 30
com resumos e notas das rodadas, todos na lista do Sonho. O lançador também deixou de ligar os hooks da memória do
Hangar em toda sessão da bancada (`HANGAR_MEMORY_BETA` no Claude, hooks de lembrança no `thread/start` do Codex): no
`user` eles seguiam ligados e cada hook ou tool só colhia `memory_disabled`. A memória de conversas do próprio harness
(Claude, Codex) segue como antes: no `user`, a escolha do usuário; desligada no `clean` e no `user_no_memory`. O
app-server compartilhado do Codex não muda: o `user` segue nele.

Os projetos que já existiam saem pelo esquecimento de projeto (`POST /api/memory/forget` com `{"ids": [...]}`), que
limpa todas as máquinas. O rótulo "agent" sozinho não basta para escolher os ids, porque vem do nome da pasta e um
projeto comum pode ter o mesmo nome. Entra só o id cujo caminho gravado no registro (`path`) é de uma rodada da
bancada (`<trabalho>/<rodada>/<caso>/agent`); o id sem caminho gravado se confere pelas notas antes de entrar. Apagar as pastas numa só não basta, a sincronização as recria. Ver
[plataforma.md](plataforma.md#esquecer-projeto-da-memória-em-toda-a-frota-18122026).
