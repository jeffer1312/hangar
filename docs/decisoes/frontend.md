# Frontend — telas, CSS, i18n, terminal embutido

Decisões medidas, com data e número. As regras vigentes ficam na seção abaixo (o `AGENTS.md` traz só as
que todo trabalho precisa e aponta para cá); a medição que sustenta cada uma mora na entrada de mesmo assunto.


## Regras vigentes

### Todas as interfaces

- **Mudar as cores de um tema pronto não muda quem já o tinha recolorido.** Quem está no padrão recebe as cores novas; quem escolheu destaque ou
  tinta sobre o Clássico fica com as anteriores (`classic_before` no nativo, `classicBefore` no celular) até escolher um tema. Fonte, tamanho e
  posição das barras não contam. [Motivo](#clássico-recolorido-mantém-as-cores-anteriores-30122026).
- **São dois clientes: o desktop nativo (`desktop-native/`) e o app do celular (`mobile/`). A tela web não existe mais.** O
  servidor não serve página do Hangar, e nenhum texto manda abrir o Hangar no navegador. O nativo não importa
  `packages/core`; compartilha a API do servidor e `messages/*.json`. `frontend/package.json`, sem código, fica: não o apague
  nem o tire dos `workspaces`. [Motivo](#a-tela-web-foi-removida-25122026).
- **Mudança numa lista ou barra de sessões é conferida em todas as outras.** Nativo: barra
  lateral (cheia e trilho), abas em cima ou embaixo, que não têm barra lateral, com a bandeja
  "Máquinas e convidados", seletor de sessões e busca. Expo: lista, barra do tablet e seletor. Cada uma recebe a
  mudança ou fica fora com o motivo dito no plano.
  [Motivo](#mudança-numa-lista-de-sessões-vale-para-todas-31102026).
- **Cada vista tem suas opções. As linhas do grupo em árvore e o fundo de espera da lista começam ligados.**
  O nativo guarda as escolhas de Barra lateral, Conversas e Abas em `row_layout::ViewLayout.options`. O Expo usa
  `stores/rowOptions.ts`. Na Barra lateral e em Conversas, “Esperando você” aparece por extenso mesmo na compacta.
  A opção `row_ask_fill` controla o fundo e a faixa. Uma escolha gravada prevalece sobre o padrão.
  [Modelos e espera](#modelos-e-espera-na-lista-de-sessões-30122026). Opção nova entra desligada, salvo mock aprovado que a
  traga ligada, com chave própria e na telemetria. [Decisão](#melhorias-da-lista-de-sessões-nascem-desligadas-30112026) ·
  [Árvore](#barra-lateral-em-árvore-e-conversas-com-vista-própria-23122026).
- **Pergunta com letras aceita mais de uma por pergunta (`1AC`), e a resposta nova entra no fim do que a pessoa já escreveu.**
  A pergunta que já tem resposta no campo a troca no lugar. Casos dos dois apps em
  `packages/core/src/letteredQuestions.fixtures.json`. [Motivo](#letras-marcadas-entram-depois-do-texto-28122026).
- **Markdown NUNCA aparece cru.** Todo `.md` exibido passa pelo renderizador de Markdown do cliente. Texto com
  `**` e `##` à mostra é bug, não estilo.
- **As pastas da nova conversa vêm das mais usadas para as menos, e quem ordena é o servidor.** `GET /api/fs/scan` manda `usage`
  em cada pasta; empate e pasta sem conversa seguem pela data. O convidado não recebe `usage`. Os atalhos "Recentes" continuam
  pela última atividade. [Motivo](#pastas-mais-usadas-primeiro-28122026).
- **Tela ou lista nova trata os quatro estados: carregando, vazio, erro e sucesso.**
- **Recurso de uso específico aparece só para quem usa: a página, a busca, a dica e a novidade seguem um campo de
  disponibilidade do servidor.** Hoje a Bancada de agentes: o `available` do evento `bench` e do overview (alguma
  rodada, o arquivo de competidores ou o rascunho com uma suíte) esconde a página na navegação e na busca dos dois apps,
  e com ela a peça da dica; a novidade com `requer: bancada` sai das listas do servidor. Aberta por link, a página
  abre, no estado vazio. [Motivo](#recurso-de-uso-específico-aparece-só-para-quem-usa-20122026).
- **Sessão que a bancada abriu não entra em lista de sessões: ela aparece na página da bancada, ao lado da comparação, só
  para leitura.** O servidor marca a linha com `bench_env`, e o nativo e o celular a separam ao receber a lista. Na tela, a
  bancada fala em agente, tarefa, conjunto de tarefas e comparação, nunca em harness, caso, suíte ou rodada.
  [Motivo](#sessão-da-bancada-fica-na-página-da-bancada-21122026).
- **No duelo de layout, a página do agente só abre isolada e sem rede, nenhum nome aparece antes da revelação e começar é
  só no desktop.** No nativo ela abre num contexto próprio do motor de páginas, sem as cores do app e sem atender pedido
  dela (abrir link, copiar); no celular, numa WebView anônima que não navega, sem token e sem canal com o app. Onde não há
  motor (macOS) ela é a imagem que o servidor tira, e a tela diz. Votar pede as duas páginas à vista. No celular dá para
  votar, revelar, votar de novo e ver o ranking. [Motivo](#duelo-de-layout-a-página-é-código-de-agente-23122026).
- **No pedido livre, o celular também começa.** A escolha dos agentes é a mesma nos dois, com a última já pronta; a resposta
  em texto passa pelo desenho de texto da conversa e a em página, pelas travas do duelo. Escolher revela os nomes na hora.
  [Motivo](#pedido-livre-começa-também-pelo-celular-23122026).
- **Configurações: começou, continua; saiu e voltou, a tela mostra como está ou como terminou.** Ação em voo,
  resultado, erro e texto digitado moram fora do ciclo de abrir e sair da página: no nativo, num campo do `Hangar` ou
  numa entidade guardada pela conexão (`Hangar::kept_page`); no Expo, num store zustand pela chave do servidor, como
  `features/plugins/store.ts`. Abrir relê do servidor por baixo do que está na tela, sem apagar o resultado da última
  ação; sair apaga só senha, código, chave e cookie digitados e a senha revelada; trocar de servidor zera. Ação que não
  pode seguir sem a tela avisa antes de sair.
  [Decisão](#configurações-começou-continua-saiu-e-voltou-a-tela-mostra-17122026).
- **As linhas de "O que ele conferiu" (`Round.steps`) são texto do servidor em pt-BR e não viram
  chave**, como as mensagens do Assistente: título e detalhe chegam prontos e os clientes só
  desenham. O que é da tela em volta delas (rótulos, "Detalhes técnicos") continua em `m.<chave>()`. O mesmo vale
  para `done`, `doing` e `unfulfilled` da Voz ao vivo: o texto e os rótulos dos botões do aviso (`action`, `dismiss`).
  [Motivo](#o-que-ele-conferiu-é-texto-do-servidor-em-pt-br-17122026).
- **O padrão de criação marcado no desktop é do servidor.** Modelo, esforço e permissão são
  publicados em `/api/session-defaults`, por provedor, motor e conta do motor; o APK lê o mesmo
  registro. Importar o arquivo local antigo nunca sobrepõe um padrão publicado ou removido.
  Falha de leitura bloqueia a criação e mostra o erro. Evidência em
  [frontend.md](#padrões-de-criação-compartilhados-com-o-apk-19102026).
- **O app renderiza `AskUserQuestion` nativamente**; use à vontade. Texto numerado é só fallback.
- **Mensagem esperando na fila do Hangar aparece no painel "Na fila", não como bolha.** A lista e a
  ordem vêm do evento `queue`; o modelo é `packages/core/src/queuePanel.ts` (o nativo repete em
  `desktop-native/src/queue_panel.rs`). Exceção: linha mandada "Na conversa" (`queued_conversation`)
  já entregue ao agente (`queued_delivered`) fica fora do painel e aparece como bolha no fim da conversa, com "Em espera · Enviar agora", até o
  transcript confirmar. [Regra](harnesses.md#mensagem-na-conversa-sem-cortar-o-turno-16112026).
- **Dedup de fila/pending é delicado** — bolhas `pending`/`queued-` reconciliam por texto
  normalizado contra o transcript real.
- **Envio só é incerto quando pode ter chegado; 503 com código anterior à escrita e conexão que
  não abriu voltam o texto como recusa, e o incerto some quando a conversa mostra a mensagem.** As
  cópias são `input_not_sent`/`settle_input_refusal` (nativo), `isInputRefusal` (core) e
  `maybe_written` (repasse da frota, `fleet.rs`), com a mesma lista de códigos. [Medição](#envio-que-não-saiu-e-envio-incerto-27112026).
- **Fechar uma sessão e criar outra com o MESMO nome**: a chave do `Chat` e a marca de exclusão
  não podem ser só o nome — sem a época de recriação, a conversa da morta fica montada; sem o
  `jsonl` na marca, a nova nasce escondida para sempre.
- **Terminal real no rodapé e no celular**: um PTY por WebSocket, backend não interpreta nada.
  Um painel por sessão em todas as portas; xterm com fundo `rgba(0,0,0,0)`, nunca `'transparent'`.
  Com o painel aberto, quem conta linha de pane responde 409 — e o app tem que MOSTRAR esse texto.
  O PTY e a porta de entrada são só do Rust (Windows incluído), em todas as portas: toda recusa
  do aperto de mão (sem token, token errado, Bearer/cookie, origem bloqueada) é 403 vazio do Rust,
  contado uma vez; o 409 do painel aberto é do Rust.
- **WebSocket do dono com `?token=` não confere Origin** (terminal, voz e navegador). A Origin
  (`terminal_origin_allowed`, `CP_TERM_ORIGINS`) só barra credencial que o navegador manda
  sozinho: hoje, o login de convidado no terminal. [Motivo](plataforma.md#websocket-do-dono-com-token-não-confere-origin-17102026).
- **Arrastar sessão sobre sessão abre diálogo, nunca pareia direto**, porque parear funde os grupos
  inteiros e sair avisa quem ficou — sem desfazer. Parear sem arrastar continua possível: é a
  alternativa exigida pela WCAG 2.2 SC 2.5.7.
- **As mensagens geradas ficam fora do `tsconfig` do core (`exclude`) e os tipos delas vêm do `_index.d.ts` do
  `scripts/i18n-compile.mjs`.** [Motivo](#tipos-das-mensagens-num-arquivo-compacto-25122026).

- **A bolinha da linha "trabalhando" é um desenho só nos dois apps.** `desktop-native/src/app/working_orb.rs` e
  `mobile/src/ui/orbFrame.ts` repetem os mesmos números, presos pelos quadros de `packages/core/src/workingOrb.fixtures.json`:
  mudou um, mude o outro e os quadros. A atividade sai da ferramenta em uso, nunca do texto do rótulo.
  [Motivo](#bolinha-da-linha-trabalhando-22122026).
- **Modelo chamado com `@` é etiqueta dentro da frase, no campo e na mensagem: ícone e cor do agente, nome e conta.** A lista
  abre com duas letras, agrupa pelo nome do modelo e mostra agente e conta em cada linha, com "Automática" antes quando o
  agente tem mais de uma conta. A busca e o agrupamento moram em `packages/core/src/agentModels.ts` e se repetem em
  `desktop-native/src/app/model_mention.rs`. No nativo as marcas do campo são derivadas da bandeja a cada mudança, porque
  trocar o texto inteiro as apaga. [Motivo](plataforma.md#modelo-chamado-na-frase-vira-subagente-23122026).
- **Subagente aparece na conversa do pai como linha fechada e abre com um toque, nunca sozinho.** Ao lado no nativo, em tela
  cheia no celular, com campo próprio. Os encerrados ficam na aba Contexto, em "Anteriores".
  [Motivo](plataforma.md#modelo-chamado-na-frase-vira-subagente-23122026).
- **Sessão com filha ativa não parece parada.** Trabalhando ou esperando resposta, a filha ligada e o subagente do Hangar,
  inclusive de outra máquina, põem no selo da marca do pai o logo do agente dela, com o anel tracejado girando quando o pai
  está quieto. O robô fica para os subagentes do próprio agente, para filha do Claude e para agentes diferentes juntos. Não
  depende da Nova coordenação; o estado escrito no fim da linha segue sendo o da própria sessão. A conta mora em `activeChildrenByParent` (core) e `Hangar::active_children` (nativo).
  [Motivo](#logo-do-agente-da-filha-no-selo-24122026).
- **No fim da conversa, uma linha só diz o que acontece agora.** Com um trecho de trabalho no fim, ela é o cabeçalho dele
  (ação, tempo, o que já foi feito, pensamento embaixo) e vira o resumo quando termina; sem esse trecho, fica sozinha no
  rodapé. A ação sai da chamada ainda sem resultado na conversa, não do `current_tool` da lista. A regra que lê a chamada
  mora em `crates/hangar-api/src/current_tool.rs` e `packages/core/src/currentTool.ts`, presas pelos mesmos casos
  (`currentTool.fixtures.json`). [Motivo](#uma-linha-só-no-fim-da-conversa-23122026).

- **Com limite de autocompact configurado, o anel e a barra de contexto mostram o ponto em que o Claude compacta sozinho.**
  O servidor manda `context.compact_at` (limite da conta menos a reserva do Claude); os clientes desenham um risco nele,
  avisam em âmbar a partir de 90% dele e nunca chegam ao vermelho. Sem limite, com motor ou com o autocompact desligado o
  campo não vem, e valem as faixas de 70% e 90% da janela.
  [Medição](#ponto-do-autocompact-no-anel-de-contexto-23122026).
- **O limite do autocompact se muda no cartão do anel, no aviso de compactação e em Configurações › Avançado**, com o mesmo
  slider. É o campo `auto_compact_thousands` do `/api/config` (`null` = o Claude escolhe), só para a sessão Claude do dono sem
  motor. O servidor grava no `settings.json` principal e leva na hora a todas as contas da máquina: as criadas pelo Hangar
  recebem a cópia do principal, e as de `CP_CLAUDE_CONFIG_DIRS` ou sem marcador, só o limite. Conta que não recebeu vira
  erro na resposta. Sem limite escolhido vem `context.compact_auto`, e só então a tela diz que o Claude escolhe. O aviso só traz o tamanho (`compacted_tokens`) na compactação automática: a pedida e a da conversa
  parada não têm a ver com o limite. [Motivo](#escolher-o-limite-do-autocompact-24122026).
- **O Computer Use tem cartão de etapas e linha própria em toda pele**, fora de grupo, dobra, cápsula, pensamento e do
  resumo que o servidor faz do histórico. Rodando ou parado no meio, o cartão fica aberto; terminado, recolhe numa linha,
  salvo escolha da pessoa. Sem etapa separada pelo servidor, vale o desenho comum da ferramenta.
  [Motivo](harnesses.md#progresso-de-mcp-no-claude-sem-terminal) · mock em `desktop-native/mocks/computer-steps/`.

- **Mensagem com `task_card` é cartão, não bolha, no nativo e no Expo.** O aplicativo não mascara nada: `text` já vem sem as chaves. O texto aberto rola dentro da caixa também no Expo, exceção
  aprovada à altura natural. `source` ou `schedule.kind` desconhecido tira só a frequência. Entrada da fila com `task_request` não oferece Editar. [Motivo](#cartão-do-pedido-de-tarefa-29122026).
- **Na Voz ao vivo, "Quem fala" só existe quando o servidor manda `providers`.** Servidor antigo e convidado ficam com a tela
  anterior, e o `PUT` das escolhas só leva `provider` a quem o mandou. Com o Google escolhido, voz, conta e modelos do Codex somem.
  "O que a voz lembra" é o resumo da Memória do Hangar, sem apagar por linha, e embaixo as entradas do arquivo da voz, cada uma com o
  apagar dela: elas seguem valendo na chamada. Com a Memória desligada ou fechada a quem pede (401, 403, 404, 405), só o arquivo. Falha de
  leitura aparece como falha, e a do arquivo não esconde o resumo. O código `network` tem um texto por fornecedor.
  Clique por voz não pede confirmação na tela. [Motivo](harnesses.md#voz-ao-vivo-voz-do-google-assistente-e-fim-do-sim-31122026).
- **Pastas da nova conversa ficam em Configurações › Pastas de projetos**, a primeira página de "Sessões e projetos" nos dois
  apps, e o menu de pastas do nativo leva até ela. Adicionar e tirar valem na hora, por `/api/fs/roots`, sem rascunho nem Salvar;
  a pasta que sumiu do disco aparece avisada, nunca some calada. [Motivo](#pastas-de-projetos-têm-página-própria-27122026).
- **Pasta, máquina, conta e onde o agente trabalha, na conversa nova, abrem um menu com palco:** o desenho de cima mostra a escolha e se
  mexe com ela, com as peças da tela da máquina principal (`mainMachine/Stage.tsx` no Expo, `main_machine/stage.rs` no nativo). No celular é
  folha; onde a tela já é folha, o mesmo conteúdo abre preso à linha. Lista longa (branch de partida, cópias, Git da pasta) é página do
  mesmo menu, com busca. [Motivo](#menus-da-conversa-nova-com-palco-01012027).
- **A cópia nova parte da branch principal do remoto (`main_base`), não da branch aberta na pasta**, e a escolha da pessoa nunca é trocada.
  Sugestões, busca e branches só do remoto saem de `branchChoices` (`packages/core/src/api.ts`), repetida no nativo em `branch_choices`
  (`create.rs`): as duas mudam juntas. [Motivo](#menus-da-conversa-nova-com-palco-01012027).

### Desktop nativo

- **A base do texto da conversa é 13 px, com entrelinha 1,62 na resposta e 1,5 no balão, em todos os temas** (`current_metrics`). Temas e
  preferências guardam porcentagem dela, então mudar a base muda a letra de quem só atualizou. Título e alternativa
  saem dela, o código na linha é 12,2 px para acompanhá-la; o campo de mensagem e o nome da sessão não seguem `text_size`. [Motivo](#base-do-texto-da-conversa-no-nativo-30122026).
- **O recuo do balão acompanha a letra** (`user_bubble_padding`), e a cópia que voa do campo até a conversa usa o mesmo. A caixa
  de mensagem da conversa cresce com o que é digitado, sem altura mínima. [Motivo](#base-do-texto-da-conversa-no-nativo-30122026).
- **Sem Hangar no computador e sem conexão salva, o app abre em "Boas-vindas ao Hangar"**, em tela cheia, com **Instalar neste computador** em destaque e
  **Já uso o Hangar**; endereço e token ficam num link embaixo. Um Hangar achado no computador continua indo ao cartão "já está neste computador".
- **O assistente só termina depois de passar por "Sua conta" e "Suas pastas".** As duas têm **Fazer depois**, que não segura as etapas seguintes. O
  login é o mesmo painel de Contas (`accounts/first_login.rs`), sem tela própria. O que ficou para depois aparece na nova conversa, no cartão "Falta pouco
  para a primeira conversa". [Motivo](#primeira-abertura-conta-e-pastas-no-assistente-27122026).
- **O nativo é o único app de desktop do instalador**, que o baixa da release `native-latest` no pacote da máquina
  (`scripts/install-native.sh`/`.ps1`); sem o nativo, a reserva é o app do celular. O Electron não é mais instalado: os
  passos `2026-10-02-electron-removido-*` o tiram de quem ainda o tem, menos no macOS. O nativo atende o
  `hangar-preview` (um navegador por sessão, até 8 abas, repasse em `/cdp`): no Windows por CDP dentro do WebView2; no
  Linux por um Chromium sem janela com CDP por pipe, pintado no painel pelo screencast.
- **No Clássico, as abas de sessões preenchem a barra quando há mais sessões do que espaço.** Pode entrar mais
  uma aba se as larguras de base encolherem em até 10%. Caso contrário, as visíveis dividem o espaço livre.
  Automático continua medindo o conteúdo e Personalizado conserva a largura digitada.
  [Decisão](#encaixe-das-abas-no-clássico-30122026).
- **Na barra de abas, "Esperando você" fica na placa de cima, antes da conta, e o agendamento na linha de baixo: nada disso
  divide a linha com o nome.** Vale para o estado "Automático" na conversa nova e "Ícone no fim"; aba com menos de 200 px
  mostra só o ícone. No Automático, só o avatar mostra que a sessão trabalha; sem avatar, o ícone fica no fim da linha.
  [Motivo](#o-nome-da-aba-não-divide-a-linha-com-o-estado-23122026).
- **Configurações do nativo: o conteúdo é um painel irmão da navegação, em três faixas.** A página
  devolve `SettingsPage` (cabeçalho fixo `PageHeader`, corpo que rola, rodapé fixo do Salvar) e o
  `render_settings` (`desktop-native/src/app/settings.rs`) monta o painel; página não põe título no
  corpo nem define largura. Coluna encostada à esquerda: 960 px (`page_column`), 1240 px nas grades
  (`wide_column`), `READING_WIDTH` no artigo do Manual. Cartão é `settings_box`, aviso é
  `settings_alert_banner`, linha em seção com `section_head` não repete o ícone (`row_plain`).
  Em Aparência, a grade usa a coluna larga. Com a prévia ao lado, os atalhos e a grade terminam no mesmo ponto,
  a 24 px da prévia. A aba marcada e a prévia acompanham a seção visível. Sem espaço, os ajustes em pares voltam a uma coluna.
  Exceções, no desenho aprovado pelo dono: Configurações › Assistente, › Memória e › Integrações não têm cabeçalho fixo
  (`SettingsPage::bare`, o topo mora no corpo), usam as peças de `settings/page_kit.rs` e ocupam a largura
  toda do painel, com 40 px nas laterais (`full_column`); no Assistente os cartões vão a três colunas quando
  cabem. Painel, navegação e cartões das Configurações ficam quase opacos (`theme::settings_nav`,
  `settings_panel`, `settings_card`) com qualquer Solidez; a conversa e a lista seguem com o vidro.
  [Decisão](#configurações-do-nativo-painel-de-vidro-unificado-29112026),
  [Memória](#configurações-do-nativo-memória-em-largura-toda-16122026),
  [quase opacas](#configurações-quase-opacas-e-assistente-na-largura-toda-16122026).
- **Tema do nativo é dado: o arquivo do tema (`hangar-themes`) é a fonte de cores, fontes, raios e ajustes.**
  `theme.rs` lê a paleta do tema ativo (`appearance.theme_id`; sem ele, Clássico ou Neutro, que viraram temas
  embutidos com as cores de antes). Tema do usuário mora em `<config do nativo>/themes/<id>/`; o agente instala pela
  tool `theme` do MCP (rotas `/api/themes*`, só do dono), e o app aplica pelo `apply-request.json` que o laço da
  Aparência relê. Validação recusa texto abaixo de 4,5:1. Cor nova de interface entra como token do tema, não como
  constante. [Decisão](plataforma.md#temas-do-nativo-como-dado-05122026). Exceção: as nove cores de área dos selos e
  ícones das Configurações (`settings/page_seal.rs`, `mobile/src/features/config/settingsPages.ts`) são da marca, iguais
  em todo tema e nos dois apps; o tema só escolhe o tom da lista (claro no escuro, escuro no claro). Segunda exceção: o
  quadro do Assistente, com as cores que a pessoa escolheu nele (próxima regra).
- **No quadro do Assistente valem as cores de `hangar-assistant-look`, e só nele.** O que se monta dentro de
  `theme::with_page` lê os mesmos tokens (`theme::text()`, `theme::surface()`) já nas cores da página; cabeçalho, folha
  Aparência, compositor (menos o Enviar) e avisos ficam nas do app. Botão do kit lê o tema ao desenhar, depois do
  `with_page`: peça que entra no quadro passa os dela por `page_button`. Cor nova entra em `Colors`, no crate, para os dois
  apps terem a mesma. Botão desligado passa por `page_off`, e campo de texto, por `page_field`. [Motivo](#quadro-do-assistente-31122026).
- **A página do Assistente é uma área guardada (`Area::Assistant`), e o personagem é pintado pela raiz** (`Floating::Character`), no lugar
  que a página deixa. O que abre por cima dele põe `mark_cover` como primeiro filho. [Motivo](#quadro-do-assistente-31122026).
- **O quadro e a gaveta "Esperando você" mostram as mesmas pendências pelo mesmo código** (`inbox_words`, `render_inbox_ends`,
  `render_inbox_under`): ação nova entra lá e vale nos dois. Sessão parada só sai da peça quando
  uma pendência traz a pergunta atual dela, ou quando a pessoa acabou de decidir essa pergunta neste aparelho (`Decisions`), até a pergunta ou a atividade mudar. Cada toque da folha Aparência vale na tela na hora e entra numa fila que guarda a intenção
  ("ligar tal peça", "mover para tal lugar") e a aplica sobre a aparência recém-lida, nunca a lista inteira de antes. Se outro aparelho mudou o mesmo campo depois do toque, vale o dele; a gravação daqui que ficou sem resposta certa não conta como de outro aparelho, e o toque dado antes de a leitura chegar vale sobre ela; a gravação que falha
  continua na tela, com "Tentar de novo", e a releitura automática que falha [não avisa](#peças-do-assistente-no-celular-31122026). Com a dona fora do ar aparece a última aparência guardada no aparelho e o nome da máquina; servidor anterior a `LOOK_API`
  fica na conversa. Peça que a tela ainda não desenha, ou que a dona não serve, não aparece na tela nem na folha (`known_at`, em `assistant_board/model.rs`): a
  Agenda pede `AGENDA_API`. O lugar de uma peça se conta só entre as que aparecem. A Agenda lê quando o quadro é desenhado com ela à vista, ao abrir, ao voltar e a cada 5 min, e não conta no balão.
  [Motivo](#quadro-do-assistente-31122026).
- **O "Criar o meu" do nativo é uma entidade própria (`own::Creator`), uma por máquina dona.** O desenho é dela: o diálogo abre no passo que ela
  responder, menos quando a pessoa já está noutro, e só se pergunta de novo, a cada 2 s, com um desenho em andamento e o diálogo ou a folha
  Aparência abertos. O diálogo e a folha fecham quando a página do Assistente sai. O
  aviso de que a foto vai para a OpenAI vem antes de todo seletor de foto, também no "Escolher outra foto". Os personagens da pessoa
  (`own_characters`) ficam na memória só com a folha aberta. Servidor anterior a `CHARACTER_API` não mostra nada disso. [Motivo](#quadro-do-assistente-31122026).
- **Mods no nativo começam minimizados e têm altura estável entre abas; Minimizar é local.**
  Perguntas ocupam o mesmo espaço do mod e só devolvem o painel quando a interação termina. Minimização manual, aba e
  rolagem pertencem à sessão. Evidência em [frontend.md](#mods-altura-estável-e-pergunta-no-mesmo-espaço-16102026).
- **Tour, dicas e "Mostrar no app" do nativo são balões presos a peças reais, pelo módulo `tour/`.**
  A peça se registra com `popup::anchor` e um id de `tour/anchors.rs`; a posição vale só enquanto a
  área que a desenhou não redesenhou sem ela, e é lida no render da raiz. O balão avança pela ação
  real no ponto do código onde ela acontece, nunca por polling. O que foi visto fica em `tour.json`
  e em `/api/tour-progress` de cada servidor (junção que nunca desfaz). O primeiro acesso de um
  celular chega pelo parâmetro `device` da lista ao vivo do dono, lido só no ramo do dono; o aparelho
  que entra pelo Connect com credencial própria também é registrado. Só a visão geral abre sozinha e grava o visto, com
  a versão dela em `tips` (`tour-version:N`): quem já viu recebe só os passos com `since` maior. Os tours por área
  abrem pelo "?" da barra e não gravam nada; passo sem peça por 4 s é pulado. Evidência em [frontend.md](#tour-de-primeiro-uso-do-nativo-30102026)
  e [tour por área](#tour-por-área-com-visão-geral-versionada-08122026).
- **Página da conversa no nativo do Linux: o quadro do screencast nunca estica.** Ele é pintado no
  tamanho lógico do `metadata` dele, e o screencast para antes de reabrir em todo resize (`stopScreencast`
  antes de `startScreencast`, porque sem parar o Chromium preserva `maxWidth`/`maxHeight` anteriores e
  reduz quadros maiores); ao assentar, reinicia se o quadro na GPU não bater em tamanho lógico e pixels.
  A densidade do quadro é a do processo do Chromium
  (`--force-device-scale-factor`), nunca a emulada por alvo: as páginas têm um Chromium próprio na
  **escala nativa da janela** (1:1 pixel a pixel, fundo opaco atrás do cartão quando a superfície já é
  sólida, altura limitada a ~75% da coluna visível e grace period de 45 s ocioso), e o painel fica no
  de escala 1.
  [Medição](#página-da-conversa-no-linux-escala-nativa-11-fundo-opaco-e-fluidez-09122026).
- **Página da conversa no nativo do Windows: o quadro é desenhado em fator inteiro, `ceil(escala × 2)`.**
  O dobro exato gasta menos pixels e deixa o texto pior em tela a 125%. Textura perdida com o device
  reinicia o screencast; o último quadro não fica guardado.
  [Medição](#quadro-em-fator-inteiro-e-sem-guardar-o-último-quadro-10112026).
- **Bandeja do nativo: fechar ESCONDE a janela, nunca a destrói, e só com bandeja presente.** A tela
  não sobrevive a fechar e reabrir; quem esconde é `Window::set_hidden`, ajuste nosso no GPUI
  vendorizado, chamado de dentro do `should_close` (por isso ele não toca nos callbacks da
  janela). Sem ícone de pé ou sem hospedeiro de bandeja, fechar encerra: o app nunca fica vivo e
  invisível. No Wayland esconder troca os objetos xdg na mesma superfície; só desmapear com
  buffer nulo não volta no Hyprland.
- **Mock de tela nativa é a folha da galeria (`desktop-native/tools/galeria.sh`), não HTML.**
  HTML só entra na primeira rodada de direção visual; a partir da implementação, a referência
  aprovada são os prints reais do app em `desktop-native/mocks/<tela>/<estado>.png`, gerados pela
  galeria com dados falsos, PNG + vídeo curto por estado (em `libx264rgb` lossless → `yuv420p`
  BT.709, num monitor sem foco) e folhas lado a lado. PR que muda uma tela com mock aprovado traz
  a folha mock × app na descrição e atualiza os prints aprovados quando a mudança for intencional.
  [Decisão](#mock-de-tela-nativa-é-a-folha-da-galeria-19122026) · [Como usar e adicionar tela](../../desktop-native/tools/galeria.md).
- **"Perto do topo" na lista da conversa só se pergunta depois do layout do quadro** (`near_top`, chamado por um `canvas` depois da
  lista). Antes dele, linha acima da tela ainda sem medida vale 0 px e o meio da conversa passa por topo. Quando a página
  anterior entra no grupo do topo, o lugar da leitura se conta do fim da linha (`ListState::scroll_to_grown_item`).
  [Medição](#subir-a-conversa-pedia-o-histórico-inteiro-no-nativo-27122026).
- **A conversa do nativo sobe uma página por gesto, e a página é só o que falta** (`/history?before=<id>&limit=400`, `HistoryKind::Older`).
  Ela vem com o evento da emenda no fim. Cai na janela inteira quando o servidor não conhece o cursor, o evento saiu do transcript, a página
  não emenda com a tela ou o pedido cortou outra leitura, que traria o que chegou de novo. Página nova pela rolagem só depois de uma pausa
  (`OlderGesture`); botão, Home e "minhas mensagens" pedem na hora. [Medição](#página-anterior-da-conversa-no-nativo-01012027).
- **As peças de Custos (pílulas, painel, trilho, cores das fatias) moram em `costs/ui.rs`.** `chart`, `card`, `stack_bar` e afins de
  `costs.rs` servem Estatísticas, Status, Worktrees e as miniaturas de novidade: mudar o visual deles muda essas telas.
  [Motivo](#peças-próprias-da-tela-de-custos-no-nativo-22122026).
- **O que anima sem parar numa área guardada do nativo é pintado fora dela, num lugar que ela deixa** (`Floating`/`MarkPlace`, em
  `panes.rs`): view própria não basta, porque avisar uma view redesenha todas as que a contêm. O relógio da animação sai da
  grade comum (`SMOOTH_TICK`, `PULSE_TICK`). Antes de tirar um redesenho constante de uma tela, procure o que dependia dele: na
  Central, o relógio de 1 s fica dentro da área de propósito e mantém em dia as idades e as releituras com prazo.
  [Medição](#central-animava-redesenhando-a-tela-inteira-27122026).
- **No Linux, as fontes do sistema são aquecidas em paralelo antes do `gpui_kit::application()`** (`font_warmup.rs`), com as
  mesmas pastas, extensões e tabelas que o fontdb lê. Ao atualizar o `cosmic-text` ou o `fontdb`, confira se essa lista mudou.
  [Medição](#fontes-do-sistema-aquecidas-antes-da-janela-no-linux-26122026).
- **A moldura da janela é escolha da pessoa, não do tema: `appearance.window_layout`, "Folha única" (padrão) ou "Com divisórias".**
  Linha entre áreas, caixa na Central e fundo de campo da barra perguntam a `theme::sheet_layout()`; tela nova precisa ficar certa nos
  dois. Tema muda cor, nunca liga nem desliga a folha. Na folha, painel solto de tema claro sobre fundo liso é opaco, e a Solidez não
  age nele. [Decisão](#folha-única-como-opção-e-paleta-nova-do-claro-30122026).
- **Na conversa, o trabalho do agente usa um tom só (`theme::work_fill`), e a resposta fica no fundo da página.** Linhas seguidas de
  ferramenta, pensamento, subagente e a linha ao vivo formam um bloco (`work_frame`), sem borda, cartão ou selo com fundo dentro dele; no
  estilo Etapas, os ícones, o estado e o desenho dos subagentes têm fundo na cor deles. A
  altura da linha não pode depender das vizinhas: a lista é virtual e não mede de novo quando elas mudam; só o arredondamento das pontas
  depende. A faixa acima da caixa de mensagem usa o mesmo tom e encaixa atrás dela (`bar_tucked`). Nada disso vale para quem ficou no
  visual anterior (`before_themes`). [Motivo](#trabalho-do-agente-num-tom-só-na-conversa-31122026).
- **No estilo Etapas (`ToolLook::Steps`, `app/steps_look.rs`), cada etapa diz em palavras o que foi feito, e nunca mostra código como nome.**
  Bloco com pensamento mantém "Pensou N×", as abas e o "Copiar raciocínio", iguais aos do Claude e da Árvore. Resultado que é dado vira campos
  (`app/readable.rs`), sempre com o original a um clique. Edição, memória, arquivo, pergunta e permissão abrem nos visualizadores de todos os
  estilos. [Motivo](#estilo-etapas-na-conversa-do-computador-01012027). Cada tipo de trabalho tem uma cor (`theme::work`), e vermelho é só de
  falha. O subagente do agente fica no grupo das chamadas em volta, também enquanto roda (`View::agents_in_run`), num ramo com a cor dele
  (`app/steps_branches.rs`); o que anima ali é pintado pelos lugares de `panes.rs`, nunca redesenhando a conversa.
  [Motivo](#subagentes-em-ramos-e-ícones-coloridos-no-etapas-02012027).
- **O rodapé da conversa é uma linha só: branch, revisão, contexto e conta** (`lean_composer`). Item novo entra no "+" da caixa (o que vai na
  mensagem), no "⋯" (o que abre um painel) ou no cartão do anel de contexto (medida da sessão); na linha, só enquanto pede atenção. Nota, grupo,
  mods, tarefas e agentes dividem a bandeja acima da caixa. Central, conversa nova, prévias e o visual anterior ficam fora.
  [Motivo](#rodapé-de-uma-linha-e-o--na-caixa-de-mensagem-31122026).
- **A orbe da voz tem dois lugares que a pessoa escolhe, o pé da lista e o do painel da direita (`voice_orb`), e a área cede a altura;
  no quadro do Assistente ela fica no lugar do personagem enquanto a chamada dura, recortada pelo quadro; rolado para fora ou coberto
  pela folha Aparência, vale a pílula.** As áreas só deixam
  o lugar vazio (`orb_room`); quem pinta é a `OrbStage`, na raiz, para a animação não redesenhar área nenhuma. O estado sai de
  `orb_state`, função pura do retrato da chamada; ao vivo só com o áudio daqui e a voz do servidor (`phase`) prontos, e a falha de uma
  ação é o último estado. Sem lugar com altura (trilho, abas, outra página, janela baixa, faixa do assistente próprio de pé) vale a pílula da barra de cima.
  A orbe fica embaixo de tudo o que flutua. Retrato, nível e relógio da chamada redesenham só a barra de cima e a raiz (`notify_areas`).
  A luz sai com `doing`, no começo da ação, e a linha fica acesa enquanto ela dura, em vermelho quando a ação é fechar (`action: "close"`);
  servidor antigo não manda `doing`, e a luz sai com o item novo de `done`. Forma parada não pede
  quadro. [Motivo](#orbe-da-voz-31122026).
- **A aba Contexto do painel lateral abre com um cartão só, que diz como o trabalho está** (`side/state.rs`): a revisão da branch; sem ela, o
  ticket; sem os dois, a pasta. "Pronto para mesclar" só com o provedor e os checks de acordo. O que não muda o estado vira seção abaixo. A lista de
  arquivos alterados e o rodapé com agente e servidor não voltam ao painel. Atalho novo entra no menu "Ações", não num bloco do corpo. As abas
  ficam numa linha, com a escolhida sempre à vista e o resto no "⋯". Conversa antiga e visual anterior seguem com o painel deles.
  [Motivo](#painel-lateral-pelo-estado-do-trabalho-31122026).
- **Cartão de ticket de mod** (`context_cards`): `kind: "ticket"`, `kind_label`, `brand`, `facts` (`icon`, `text`) e `groups` (`icon`, `label`,
  `values`) são opcionais. Sem `kind`, título em forma de chave ("ABC-12") já é ticket. Ícone desconhecido sai, o texto fica.

### App Expo

- **O prazo das leituras de atividade (subagentes e workflows) só conta com o app aberto.** Leitura cortada pelo segundo plano sai de
  novo na volta, sem virar erro (`useActivityRequest`). Na linha dos subagentes da conversa, com a lista na tela, a
  primeira falha espera a releitura; a segunda seguida aparece. [Motivo](#erro-falso-nos-subagentes-ao-voltar-ao-app-29122026).
- **Quem espera a pessoa tem cor própria, `status.waiting`, a mesma do desktop; `status.warning` fica para limite e contexto
  cheio.** Na linha da sessão: balão no selo da marca (antes do robô e do logo da filha), "Esperando você" antes da resposta ou
  da pergunta, e fundo e faixa na mesma cor. Ninguém muda de lugar. [Motivo](#quem-espera-você-na-lista-do-celular-26122026).
- **Tour e dicas do Expo seguem o nativo, com o mesmo `/api/tour-progress`.** Visão geral, tours de área e
  dicas em `MOBILE_TOUR`/`mobileAreaSteps`/`MOBILE_TIPS` (`packages/core/src/tour.ts`); a peça se registra
  com `useTourAnchor` e o balão é o `TourHost` (`mobile/src/features/tour/`). Os tours abrem pelo item Tours
  do ⋯ da lista. O visto do celular entra na lista `tips` (`mobile-tour:done|skipped`,
  `mobile-tour-version:N`, `mobile-tip:<id>`), sem campo novo no servidor; passo novo na visão geral sobe
  `MOBILE_OVERVIEW_VERSION` e leva `since`. `tips_off` vale para PC e celular. Recurso novo com peça própria
  no Expo também ganha dica.
  - Página que rola (`usePageScroll`, já dentro da `Pagina`) mostra as dicas dela numa sequência só, com "Pular dicas"; a espera
    de 2 min vale entre páginas. Dicas em mais de uma aba ou tela: a página publica a ordem e a rota de cada uma (`publishTips`).
  - O balão só aparece com a peça à vista; antes disso a tela não escurece. O lugar dele sai de `tour/placement.ts`
    ([motivo](#balão-do-tour-no-expo-só-com-a-peça-à-vista-22122026)).
- **Folha de escolha no Expo é `auto` sem `scrollable`, com `SheetScroll` para lista longa, e nunca abre outra folha por cima.**
  [Motivo](#folhas-de-custos-no-tamanho-do-conteúdo-22122026).
- **Folha `scrollable` no Expo cujo conteúdo pode passar da tela tem uma `ScrollView` (ou lista) dentro.** Com `View` comum ela não
  rola, e o fim fica embaixo da barra do Android. Fica fora a câmera do leitor de QR, que usa `scrollable` só para ter altura. [Motivo](#folha-rolável-sem-rolagem-dentro-01012027).
- **Folha de rota no Android é o `OverlayPanel`, nunca `formSheet`.** O `_layout` põe a moldura (`sheetLayout`) em toda rota com
  `sheetOptions`; a tela não escolhe `presentation` nem põe `contentStyle`, que taparia a tela de baixo. Na folha nativa de lá, rolar de
  volta ao começo fecha a tela. No iPhone segue `formSheet`. [Motivo](#pergunta-longa-presa-no-android-01012027).
- **Escolher modelo no Expo é uma peça só (`ModelPicker`), na conversa nova e na aberta:** agentes ao lado, lista em cartões por
  provedor, raciocínio no pé, favoritos e busca entre todos. Modelo de outro agente leva a conversa, sempre com confirmação. Folha
  com rodapé fixo tem altura calculada (`tallSheetHeight`), nunca `scrollable`; conteúdo que pode passar da tela vai no `SheetBody`
  (`mobile/src/ui/SheetBody.tsx`), que rola e prende o rodapé.
  [Motivo](#seletor-de-modelos-do-celular-igual-ao-do-computador-24122026).
- **Modelo do OpenCode é uma linha só, por família, com os provedores em "Usar por".** Vale nos dois apps; as regras moram em
  `openCodeOffers.ts` (core) e `controls/offers.rs` (nativo) e mudam juntas.
  [Motivo](#modelos-do-opencode-por-família-25122026).
- **Folha do Expo fecha com `open={false}` e só desmonta no `onDismiss`.** `{open && <Sheet open>}` deixa no iPhone uma foto parada
  dela por cima da tela. [Motivo](#folha-do-app-só-desmonta-depois-de-sair-22122026).
- **Menu de ações da sessão no Expo é a `ActionTray` (`mobile/src/features/tray/`), nunca `ActionSheetIOS` nem o `MenuView` nativo.** Quem monta é a
  lista ou a tela, não a linha; o que troca de conteúdo (Parear, Fechar) troca na mesma folha; ação que abre outra tela espera a folha sair;
  mover e ligar não fecham. [Motivo](#menus-da-sessão-no-celular-em-folha-própria-24122026).
- **Aviso ou pedido novo acima da caixa de mensagem da conversa no Expo entra em `notices` do `ComposerDock`**, nunca solto na doca: a altura dele
  sai da conta da caixa. [Motivo](#aviso-acima-da-caixa-empurrava-o-campo-no-celular-31122026).
- **Na linha embaixo da caixa de mensagem do Expo, cada item abre o que ele mostra:** pasta → Arquivos, branch → Git em Branches, linhas
  alteradas → Git em Alterações, modo e conta → Sessão, o resto → Uso. Convidado, que não tem o Git, vai ao Uso.
- **`LayoutAnimation` não entra no app Expo.** Ele anima a próxima mudança do app inteiro e fecha o app no iPhone; o
  `scripts/check-rules.py` barra. O `layout` do Reanimated não se liga e desliga a cada mudança: fica na célula.
  [Motivo](#app-fechava-na-lista-de-sessões-31122026). Animação usa o Reanimated; laço sem fim só de opacidade e transform usa o
  `useNativeLoop`. Na conversa isso é obrigatório: laço
  do Reanimated que sai da tela rodando trava o Android. Fica fora só o que dura pouco (barras de voz na chamada). [Motivo](#animação-de-conversa-fechada-travava-o-android-30122026).
- **O app do celular busca a OTA também ao voltar para a tela**, no máximo a cada 30 min, e reinicia com ela na volta seguinte, depois de 10 min fora,
  só na lista, sem folha aberta, anexo por enviar, gravação ou chamada (`liveUpdate.ts` e `restartHold.ts`, em `mobile/src/net`). [Motivo](#animação-de-conversa-fechada-travava-o-android-30122026).
- **App iOS (`mobile/`)** — interface e desempenho. Medição e exemplos em
  [frontend.md](#app-ios-mobile-interface-e-desempenho-16102026).
  - No chat, o arrasto para a direita é só o voltar do iOS: nenhum gesto do app ocupa a borda nem a faixa ao lado, e a gaveta abre pela tela
    inicial (`SessionsDrawer` `locked`). [Motivo](#voltar-e-anexo-no-iphone-26122026).
  - Alvo de toque mínimo 44×44 pt; visual menor ganha `hitSlop`.
  - Voltar e setas são `Icon` (`ChevronLeft`…), nunca caractere (‹ ▸).
  - Formulário em folha usa o `KeyboardAvoidingView` do `react-native-keyboard-controller` com `automaticOffset`.
    Em página ou rota de folha, campo que nasce focado no fim da rolagem usa o `KeyboardAwareScrollView` no lugar dele: o outro só
    encolhe a tela. O que fica fora da rolagem deixa de subir com o teclado.
    [Motivo](#resposta-escondida-pelo-teclado-02012027).
  - Lista ou formulário com campo de texto na tela leva `keyboardDismissMode="on-drag"` junto do `keyboardShouldPersistTaps="handled"`, menos
    a rolagem de dentro do próprio campo, as faixas coladas nele e o terminal. Coberta por outra tela, a lista de sessões solta o foco da busca.
    [Motivo](#teclado-do-celular-fecha-ao-arrastar-26122026).
  - Vibração só por `src/ui/haptics.ts` (iOS): seleção ao marcar, sucesso/erro no resultado; `toast.ok`/`toast.erro` já vibram.
  - Tela simples usa o cabeçalho nativo da pilha (`useGlassHeader`); chat, rota em `formSheet` e "Enviar para" (`/share-to`), que fecha
    com X porque a pessoa veio de outro app, usam cabeçalho local.
    Se a rolagem é filha direta da folha, o cabeçalho é um único `View collapsable={false}` logo antes dela; senão, no
    iPhone, ela cobre o cabeçalho e fica com o toque dele.
  - Em `/config` toda página tem título na barra (vem do `settingsCatalog`), voltar só com a seta e a ação à direita
    (`SettingsHeaderAction`); o corpo não repete o título. Raiz e grupos levam o servidor embaixo do título (`SettingsHeaderTitle`).
  - Conteúdo que abre e fecha usa altura natural e anima só a opacidade: altura medida pode ficar em zero.
  - Conteúdo sob cabeçalho transparente: ScrollView com `contentInsetAdjustmentBehavior="automatic"` no iOS; o resto recua por `useHeaderHeight`.
  - Tamanho de texto vem de `theme.base.text.*`, mínimo 11 pt; `fontScaleGuard.test.ts` barra número solto.
  - Ícone Lucide novo ganha SF Symbol em `src/ui/sfSymbols.ts` quando houver um de mesmo sentido.
  - Texto ao vivo (prévia) publica no máximo a cada ~50 ms; nunca um render por token.
  - O que chega pelo SSE da conversa é aplicado evento a evento e desenhado em lote (`applyLive`, `stores/chat.ts`): o reenvio do começo da
    conexão sai inteiro no `caught_up` ou no retrato, com prazo de 300 ms; ao vivo, o primeiro evento sai na hora e os seguintes a cada
    50 ms. Pergunta, troca de estado e confirmação de envio não esperam. O hook (`chat.use(…)`) lê o que está na tela; `chat.use.getState()`, para decidir,
    já inclui o que espera o quadro. [Motivo](#conversa-ao-vivo-desenhada-em-lote-no-celular-29122026).
  - Composer e ChatHeader ficam em `memo` com callbacks estáveis; quem lê a prévia é só quem a desenha.
  - Animação contínua para fora da tela e com a gaveta fechada. Na thread de UI, sem trabalho
    por quadro no JS, acompanha a taxa da tela; animação que passa pelo JS fica em no máximo ~20 fps.
    Em linha de lista ela usa `useOnScreen` ou `PauseOffScreen`. Laço do Reanimated não fica na lista de sessões nem na barra dela, menos o
    que dura pouco (barras de voz na chamada, giro do Assistente trabalhando, ponto do tour): um só já faz o app inteiro publicar quadros; ali vale o `useNativeLoop`. [Motivo](#laços-da-lista-do-celular-fora-do-reanimated-29122026). E `boxShadow` não fica
    na view cuja opacidade anima, e sim numa parada dentro dela. [Motivo](#animação-da-lista-do-celular-fora-da-tela-e-sombra-29122026).
  - Lista, folha e vidro escondidos não montam: nascem na primeira abertura.
  - Ao abrir, os 40 eventos mais novos desenham a tela enquanto a cauda de 400 vem. Eles ficam em `opening`, nunca em `events`: fila,
    confirmação de envio e conexão só partem da cauda inteira, que toma o lugar deles. O que a lista tira deles sai de `openingView`.
    O que entra em cima não acende o "Novas mensagens abaixo" nem troca a chave de um trecho de ferramentas.
    [Motivo](#fim-da-conversa-aparece-antes-da-cauda-inteira-29122026).
  - Conversa fechada guarda os 400 eventos mais novos, a mesma conta da leitura da volta: menos que isso refaz a lista na reabertura. No
    iPhone, imagens, miniaturas, diagramas e páginas guardados só saem no aviso de falta de memória; no Android, também ao ir para o segundo plano.
    [Motivo](#conversa-fechada-guarda-a-cauda-inteira-no-celular-29122026).
  - O fim das conversas recentes fica também no aparelho (`stores/chatTails.ts`, na pasta de cache) e desenha antes da resposta. Ele entra em
    `opening`, como os 40; só vira conversa, com o cursor guardado junto, se a mesma leitura responder 304 ao `ETag` dele. Com 200, o servidor
    substitui tudo, e a cópia sem nada em comum com ele é apagada. Lista que não é a da resposta (bolha de fora, evento ao vivo, corte por
    tamanho) vai sem `ETag` nem cursor. Só grava se a chave do cursor for a do transcript da lista. Fila, eco, prévia,
    pergunta, convite, demonstração e bancada não são gravados. Troca de transcript, de vida ou de agente, 404 e nome reaproveitado apagam;
    máquina removida, desligada ou com outro endereço, saída do Connect e o "Limpar" de Anexos também. Cofre ilegível não apaga nada. O que for
    gravado a mais muda a política de privacidade nos dois idiomas. [Motivo](#fim-da-conversa-guardado-no-aparelho-30122026).
  - A lista de sessões, a gaveta, as worktrees, a notificação, a barra do tablet e o seletor dentro da conversa chamam `preopenChat`
    (`net/chatOpen.ts`) antes de navegar, no `onPress` e nunca no `onPressIn`, que dispara ao rolar. Sem tela em 5 s, a conexão é solta.
  - Primeira leitura da conversa que falha por algo que passa (rede, servidor subindo) se repete sozinha, com o carregando na tela; o aviso
    com botão só entra se durar, e a recusa aparece na hora. [Motivo](#conversa-que-abre-com-o-servidor-reiniciando-29122026).
  - A parte antiga da conversa sobe em páginas de 100 (`/history?before=<id>&limit=100`), com "Carregando
    histórico" no topo, nunca o transcript inteiro. Servidor sem o cursor (resposta sem
    `x-hangar-history-page`) ou evento que saiu do transcript (409) caem no histórico inteiro.
    [Medição](#parte-antiga-da-conversa-em-páginas-no-celular-09122026).
  - A conversa do par (`readPairHistory`) lê de cada membro a cauda e o resto numa página resumida só, sem limite; o histórico
    inteiro só nas mesmas duas quedas.
    [Medição](#conversa-do-par-lida-do-fim-no-celular-29122026).
  - A página antiga é pedida com `work=summary`: cada trecho de raciocínios e chamadas chega num evento `work` já contado, e
    o detalhe vem por `work_from`/`work_to`, 40 chamadas por vez, quando a pessoa abre a linha. O que a conversa desenha fora do trecho
    (subagente, página, arquivo enviado, tarefa, pergunta) continua inteiro: ferramenta nova com cartão próprio entra em
    `SHOWN_WHOLE` (`work_summary.rs`) e, se deve sobrar com as ferramentas escondidas, em `toolFilter`.
    [Motivo](#ferramentas-em-resumo-e-marcas-das-próprias-mensagens-no-celular-24122026).
  - A abertura e a volta pedem a cauda com `lite=1`, sem a saída nem os textos grandes das chamadas antigas; abrir a linha ou a folha busca a
    chamada inteira e a troca pelo id. Evento cortado nunca substitui o inteiro que já está na tela. O que a linha fechada passar a ler de
    `result` ou `tool_input` ganha caso em `liteCall.fixtures.json`. [Motivo](#cauda-do-celular-sem-a-saída-das-ferramentas-29122026).
  - "Ferramentas na conversa" (⋯ e Aparência) tira os resumos na hora, sem mexer no ponto de leitura; a linha ao vivo fica.
  - As marcas das mensagens da pessoa aparecem só com a rolagem dela e somem 2 s depois; a conversa que anda sozinha não as mostra.
  - Linha que não mudou mantém o mesmo objeto (store e lista): evento novo não redesenha as outras.
  - Conversa aberta não relê o que a lista ao vivo já traz. No Codex a leitura avulsa da lista fica na abertura, na volta do app, na
    troca de agente e na linha que sumiu; de tempo em tempo, só com a lista em erro, sem resposta ou sem a linha. O Composer assina o
    número da fila, nunca `events`. [Motivo](#trabalho-repetido-com-a-conversa-só-aberta-29122026).
  - Depois de aplicar a cauda do `/history`, a conexão parte do cursor que veio com ela (`x-hangar-history-cursor`), na abertura e
    na volta do fundo; ele nunca recua a posição que o SSE já alcançou. Sem o cabeçalho, fica a posição da conexão anterior ou
    nenhuma. O `ETag` da abertura é guardado, e a primeira volta já pergunta por ele.
    [Medição](#histórico-diz-de-onde-a-conexão-continua-29122026).
  - O `/history` nunca sai do cache HTTP do iOS (`cache: 'no-store'`, que o `httpFetch` troca por um endereço único), e o reenvio de
    um cursor que passa de 40 eventos novos é cortado: a cauda é relida uma vez e a conexão segue sem o cursor dela.
    [Motivo](#conversa-que-voltava-do-começo-e-travava-o-celular-29122026).
  - Conexão sem cursor, ou com o que veio do histórico, só dispensa a releitura da cauda se o primeiro evento do reenvio que marca
    posição já está na tela (fila, nota local e ids que o transcript repete não marcam: `UNANCHORED_ID`) ou se é a linha do próprio
    cursor; sem essa prova, a cauda é relida no `caught_up`. Provado, o cursor do histórico vale como o do SSE, e a reconexão não
    pede a prova de novo. [Motivo](#mensagens-que-sumiam-ao-abrir-a-conversa-no-celular-26122026).
- **Atividade do Expo: a lista fica montada e o detalhe entra por cima dela.** Coberta, a lista sai do leitor de tela
  (`aria-hidden`) e para as animações; o tempo que corre mora num componente próprio (`Elapsed`), para o segundo não
  redesenhar a lista. Na coluna do tablet o detalhe só troca de lugar.
  [Motivo](#atividade-do-celular-diz-o-que-cada-subagente-faz-24122026).
- **App mobile chega por OTA (expo-updates), canal `preview`, iOS e Android.** Mudança só de
  JavaScript/assets em `mobile/`, `packages/core` ou `messages/` vai por OTA, sem build: o workflow
  `Mobile OTA` publica sozinho quando entra na main (`[skip ota]` no commit pula). À mão, de
  `mobile/`: `EXPO_TOKEN=… npx eas-cli@latest update --channel preview --environment preview
  --platform all --message "…"`. Mudança nativa (pacote com código nativo, permissão, plugin,
  versão do Expo) não vai por OTA: sobe `runtimeVersion` (`native-N`) no `mobile/app.json` e gera
  binário novo (iOS: `ios-dev.yml` Release + SideStore; Android: `eas build --profile preview`).
  Nunca publicar OTA de um push que falhou. Passo a passo em `mobile/README.md`. O workflow guarda o cache do Metro
  entre publicações, com os `EXPO_PUBLIC_*` do EAS na chave, porque o valor fica gravado nos módulos transformados. Por
  isso ele empacota num passo próprio e publica com `--skip-bundler`: o `eas update --environment` sozinho apaga o cache.
  [Medição](#cache-do-metro-na-ota-25122026).
- **Push no iOS só existe no build da App Store.** O perfil `production` do `eas.json` define `HANGAR_IOS_PUSH=1`, e o
  `withoutApsEnvironment` tira o `aps-environment` de todo o resto, inclusive do IPA do SideStore. O JS não olha perfil, versão nem
  `extra`: pergunta à Apple antes de pedir permissão, e a recusa que cita `aps-environment` vira "indisponíveis" em Notificações. Por
  isso ligar o entitlement não subiu o `native-N`. [Motivo](#push-no-iphone-só-no-build-da-app-store-25122026).
- **Conexão SSE do Expo nasce só em `createEventSource` (`mobile/src/net/sse.ts`), com `timeoutBeforeConnection: 0`.** O padrão do
  `react-native-sse` segura cada conexão por meio segundo. Freio de reconexão é o backoff de quem consome, nunca esse atraso.
  [Medição](#conexão-sse-do-celular-sem-meio-segundo-de-espera-26122026).
- **O que chega pelo Compartilhar do sistema espera no campo da conversa escolhida, e nunca é enviado sozinho.** A tela `/share-to`
  copia os arquivos para a pasta do app e deixa em `stores/sharedIntake.ts`; quem recolhe é o campo de destino. A
  extensão do iPhone só existe no build da App Store (`HANGAR_IOS_SHARE`), e o JS roda no binário sem ela.
  [Motivo](#compartilhar-para-o-hangar-26122026).
- **No iPhone, Apple e Google aparecem juntos ou nenhum dos dois, e só no build da App Store (`HANGAR_IOS_APPLE`).** Quem decide é
  `connect/appleLogin.ts`, pelo `usesAppleSignIn` gravado no binário, nunca pelo `Constants.expoConfig`, que vem da OTA. O Google abre
  por cima do app (`openAuthSessionAsync`), não no Safari; no Android ele segue no navegador. `expo-apple-authentication` e
  `expo-web-browser` só por `import()` depois dessa conferência. Conta que só a Apple abre cadastra o e-mail com a folha dela, no lugar da senha.
  [Motivo](#entrar-com-a-apple-e-com-o-google-no-iphone-28122026).
- **Demonstração do Expo (`net/demo.ts`) responde dentro do app, sem rede, e some quando entra máquina ou convite.** Só aparece a quem
  não tem servidor. O texto nunca promete uso sem limite: diz para instalar no computador e usar as assinaturas da pessoa. Conta do
  Connect sem computador mostra os passos de instalação, nunca "Esperando liberação": sem outro aparelho, não há quem libere.
  Pergunta digitada na Ajuda tem aceite próprio, e a política de privacidade nomeia os provedores dela: trocou o provedor no
  OmniRoute, muda o texto nos dois idiomas.
  [Motivo](#demonstração-e-instalação-para-quem-só-tem-o-celular-26122026).
- **O app Expo tem o TypeScript 7 instalado; o core fica no 6.** A checagem de tipos dos dois é do `tsrs`, não do `tsc`. No lock da
  raiz, o 6 fica em `node_modules` e o 7 em `mobile/node_modules`: atualizar um não pode subir nem descer o outro.
  [Motivo](#typescript-7-no-app-expo-25122026).
- **O idioma do aparelho no Expo sai de `resolveLocale` (`net/bootstrapLocale.ts`), nunca de `getLocales()` direto.** A consulta é
  nativa e síncrona; o valor fica guardado e é relido quando o app volta ao primeiro plano. Escolha manual vence na hora.
  [Motivo](#idioma-do-aparelho-consultado-uma-vez-no-expo-29122026).
- **A orbe da voz ocupa lugar no layout e nunca cobre nada.** Ela mora no `VoiceOrbSlot` (acima do campo ou, nas peças do Assistente, no lugar
  do personagem, com o balão embaixo dela) ou no `VoiceOrbRootSlot` (pé do app); tela nova com campo embaixo, ou folha nativa nova, entra em `voiceOrbPlace`. Só o `useVoiceOrbDirector` decide estado e
  viagens, e só ele chama o `useVoiceDeed` (`voiceDeed.ts`), que cuida da luz, da linha acesa e do "certo". Linha de sessão nova usa `useVoiceRow` e `VoiceRowMark`, senão a luz não a acha. Forma parada não pede quadro.
  [Motivo](#orbe-da-voz-31122026).
- **Dentro das peças do Assistente a cor vem do `usePalette`, nunca do tema direto.** O `PiecePalette` troca a paleta pela da Aparência
  (`assistantLookColors`), que pode ser clara com o app no escuro: linha nova de peça com `theme.tokens` some no fundo. Peça ou opção que o app
  ainda não desenha, ou que a máquina ainda não enche (a Agenda antes de `ASSISTANT_AGENDA_API`), não aparece, e volta ao servidor como veio. [Motivo](#peças-do-assistente-no-celular-31122026).
- **Visor de imagem e vídeo, e a tela cheia do vídeo, abrem em `RootLayer` (`mobile/src/ui/RootLayer.tsx`), não em `Modal`.** No Android o Modal é outra janela e
  não obedece às barras escondidas do app. Folha `Sheet` fica por cima dessa camada: visor aberto de dentro de uma não apareceria.
  [Motivo](#vídeo-e-antes-e-depois-no-celular-01012027).
- **Arrasto dentro do cartão de página da conversa é reconhecido pelo app, não pela página** (`curtainGesture.ts`): o aviso da página chega
  depois de a rolagem da lista já ter tomado o dedo. Na tela cheia, sem lista em volta, a página cuida dele.
  [Motivo](#vídeo-e-antes-e-depois-no-celular-01012027).

### Navegador embutido

- **O agente usa o navegador embutido; `agent-browser` só com autorização do dono, pedida antes de cada uso.** Vale com o
  app fechado, em subagente e em filha. Nenhum texto entregue ao agente (bloco do `CLAUDE.md`, ajuda do MCP, skill, mensagem de erro) o oferece
  como saída livre. [Decisão](#agent-browser-só-com-autorização-do-dono-28122026).
- **Aba ativa do navegador embutido é UMA só, compartilhada entre painel e CLI**; `--aba` age em
  outra sem trocar o que está na tela. O sidecar do navegador é ADITIVO: `url`/`targetId` no topo
  são os da aba ativa, e é só isso que o backend lê.
- **Navegador do nativo: até 8 abas com o contrato do Electron, e download só no painel.** `_blank` e
  `window.open` sem features abrem aba no fim (cheio, navega na ativa); no Windows uma WebView2 por
  aba, criada pelo `Create` e dormindo escondida; `targetId` do sidecar sempre `null`. O download
  passa pela pasta de preparo `.hangar-baixando/` dentro de Downloads e entra com nome limpo e único;
  abrir executável ou script pede confirmação; página da conversa nunca baixa.
  [Decisão](#navegador-do-nativo-com-abas-e-downloads-01122026).
- **Aba escondida que NAVEGA para de compor quadro, e aí o Chromium engole mousedown e keydown.**
  Reemitir a mesma medida não ressuscita; quem reancora é uma medida DIFERENTE (ou um `shot`). Por
  isso `click`/`press` conferem a entrega com ouvinte em captura, reancoram, tentam UMA vez e só
  então respondem `erro:` — resposta de sucesso sem o evento ter chegado é o que custou uma
  sessão inteira de investigação. A sonda do clique escuta `pointerdown` antes de `mousedown`:
  `preventDefault` no primeiro suprime o segundo (todo combobox do Radix), e sonda só de
  `mousedown` fazia a retentativa alternar o componente de volta. Antes de concluir que a página
  não reage, prove com `document.addEventListener('click', …, true)` que o evento chegou.
- **Aba escondida NÃO pode navegar congelada**: o documento `frozen` é descartado na troca e leva
  junto a sessão do `webContents.debugger` (`Not attached to an active page`, e o navegador só
  volta com `close` + `open`). Quem for navegar abre a janela `navegando(true)` ANTES do
  `loadURL` e fecha no `did-stop-loading`.
- **No Ardia, print sem resposta é pedido de novo, no `Wire::request` do pipe.** Só no Ardia e só no
  `Page.captureScreenshot`: 250 ms, dobrando, até 5 reenvios, e vale a primeira resposta. Print novo passa por
  `Session::call` ou `Port::call`, que já reenviam; não repita a espera em quem chama.
  [Medição](#print-do-ardia-é-reenviado-21122026).
- **Endereço de app da máquina vai ao sistema, sem perguntar e sem exigir clique, e a página não sai do lugar.** Só os
  esquemas de `model::SYSTEM_SCHEMES` (`mailto:`, `tel:`, `slack:`, `zoommtg:`, `msteams:`…) abrem, no máximo uma vez
  a cada 2 s por aba; qualquer outro fora do navegador (`ms-msdt:`, `smb:`, `c:/…`) só é cancelado. Deixado ao
  Chromium sem janela, o esquema externo abre um diálogo invisível que trava tecla e clique da aba. A página não manda
  `hangar://convite/` nem `hangar://par/`; o resto do `hangar://` volta à fila de links do próprio app.
  [Decisão](#navegador-embutido-endereço-de-app-da-máquina-vai-ao-sistema-15122026).
- **No Linux, o que a página copia vai à área de transferência do sistema só até 5 s depois de um clique ou tecla da pessoa
  naquela aba.** Clique do agente e página sozinha não trocam o que a pessoa copiou. No site aberto dentro da conversa o prazo é o de lá, 2 s.
  O texto sai por navegação cancelada (`COPY_JS`), com prefixo sorteado, sem `Runtime.enable` nem binding em página de site.
  [Decisão](#navegador-embutido-no-linux-o-botão-copiar-da-página-chega-ao-sistema-28122026).
- **Arquivo para a página do navegador embutido vai por caminho (`upload`), nunca pelo canal de comandos.**
  O caminho passa antes pela rota `/file` da sessão (citado na conversa); o `/cmd` lê o corpo acima do
  teto antes de recusar. [Medição](#arquivo-para-a-página-do-navegador-embutido-vai-por-caminho-28112026).
- **Aba que NASCE com a sessão fora da tela vem 0×0**, apesar da skill prometer 1280×800
  (`main.cjs:688` assume visível quando não há aba anterior). Saída: `layout 1280 800`;
  `layout desktop` não serve, porque limpa a emulação. Confira com `eval 'innerWidth'`.

- **O verbo do navegador já responde o que o próximo passo precisa.** `open`, `goto`, `back`, `reload` e `wait --ready`
  voltam com a página montada, e não assentar é nota, nunca erro. `click`, `fill`, `type` e `press` dizem o que mudou só a
  quem manda `changes: true` no `/cmd` (o MCP e o `hangar-preview`, em todo verbo: quem escolhe onde vale é o app); sem o campo a resposta é a de sempre. Diferença e `form`
  nunca renumeram as refs, e nenhum leitor mostra valor nem tamanho de senha.
  [Decisão](#navegador-embutido-ação-diz-o-que-mudou-e-abertura-espera-a-página-23122026).
- **Assistente próprio: a página roda num Chromium só dela, e o microfone é só da origem configurada.** No Chrome completo e
  no Ardia vale a permissão por origem do CDP (`Browser.setPermission`). O `chrome-headless-shell` a ignora: ele leva a opção
  que libera o microfone para o processo inteiro, e toda resposta de documento de outra origem sai com
  `Permissions-Policy: microphone=()` (`mic_guard`), com service worker desviado: o documento que ele entrega não passa pela
  trava. O `foreign_guard` tira a API dos documentos sem resposta de rede (`blob:`) e, no macOS, dos quadros de fora. Câmera e
  tela ficam negadas também na origem configurada. Essa opção nunca entra no Chromium do painel. A página fala por
  `window.hangarAssistant` e ouve o evento `hangar-assistant`; página do navegador embutido não abre `hangar://assistant/`.
  [Medição](#assistente-próprio-microfone-e-faixa-no-nativo-28122026).
- **Assistente próprio no Linux: o quadro vem como textura da placa, de um Electron que o app baixa só para quem tem um
  assistente próprio ligado (`fluid.rs`, `desktop-native/assistant-browser/main.cjs`).** O instalador não o leva. Sem ele, com
  `HANGAR_CHROMIUM` definido, numa placa que não recebe textura de outro processo, ou se ele falhar ao abrir ou com a página à
  vista, vale o Chromium de antes até o app reabrir, e a aba volta sozinha nele. A textura é copiada na chegada, confirmada
  logo depois da cópia, não da pintura, e a página só a solta com a confirmação, mesmo parada no meio. O perfil é outro
  (`assistant-browser`), e os logins do `chromium-assistant` vêm uma vez. Trocar a versão troca também o `SHA256`.
  [Medição](#assistente-próprio-no-linux-quadro-pela-placa-de-vídeo-31122026).
- **Assistente próprio: ele desliga o do Hangar, salvo com os dois juntos (`together`): marcado pela pessoa, ou ligado pelo cartão
  de uma sessão, que não desliga nada.** A página só pede ao
  app o que está em `window.hangarAssistant.features`; `session` abre uma sessão, e só com a página à vista.
  [Motivo](#assistente-próprio-junto-com-o-do-hangar-30122026).
- **A conversa por voz é do app também no assistente próprio (`voice` em `features`).** A página pede `start`, `stop`, `mute`, `unmute` e
  `resolve`, e só à vista. `start`, `unmute` e `resolve` exigem um clique, tecla ou atalho da conversa nos 2 s antes, um gesto por pedido, porque
  ligar a chamada é sempre gesto da pessoa. No macOS o app não vê o clique na página, e o pedido sem o atalho abre o cartão da voz para ela clicar.
  Com `orb` e um retângulo ela desenha a orbe, e o app esconde a dele até ela mandar `null` ou sair da tela; a pílula da barra de cima continua. O estado vai só
  à página à vista, na origem configurada, quando muda, com o nível no máximo a 15 por segundo. `talk` continua para a página antiga.
  [Contrato](#orbe-da-voz-31122026).
- **A chave do assistente próprio só vai ao quadro principal da origem ligada, em contexto seguro, quando a página a pede
  (`access`).** O app a guarda em `assistant-access.json` (0600), fora do `assistant.json`, e nunca a põe em URL, log ou diário.
  Trocar a origem, desligar ou "Tirar a chave" a revoga na máquina que a emitiu; máquina fora do ar fica anotada e a revogação se
  repete quando a lista dela volta. Ligar em outro site limpa a faixa e a senha do cofre do anterior.
  [Decisão](plataforma.md#assistente-próprio-ligado-por-um-cartão-31122026).

### Eventos SSE do chat

O que os clientes ouvem em `/events`:

- `message` — transcript events: `user_msg` / `assistant_msg` / `tool_use` / `tool_result`.
- `state` — live state + status line (model / context / cost / rate badges).
- `preview` — live in-flight assistant text (dropped when the real block commits). `pensamento` e `ferramenta` são o mesmo
  para o raciocínio e a ferramenta em voo. Os três levam o texto inteiro a cada quadro; ao app que anuncia `live_delta=1`, a
  conexão manda o primeiro inteiro e depois `<evento>_delta`, `{base, ops: [[from, del, ins]…]}` em UTF-16 sobre o dado cru do
  último quadro que ELA escreveu, sempre que for menor. O app refaz o quadro inteiro (`applyLiveDelta`) antes das regras da
  tela; base que não confere reconecta. Texto `""` continua sendo o sinal de limpar. O formato mora em `live_delta.rs` e
  `liveDelta.ts` e muda nos dois juntos, com `liveDelta.fixtures.json`.
  [Medição](#texto-ao-vivo-da-conversa-vai-como-diferença-29122026).
- `ask_question` — opens the native AskUserQuestion sheet.
- `ping` — liveness heartbeat; resets a 25s watchdog that reconnects on half-open connections.
- `reset` — transcript swapped (e.g. `/clear`) → wipe and reload history. Troca de provider
  também refaz parser, monitor e prévia via `__reprovider__`, sem esperar os polls de troca de
  arquivo. O drain resolve o adapter na hora. Ao mexer nesse fluxo, leia a
  [evidência de troca de provider](harnesses.md#troca-de-provider-durante-o-sse).

## Menus da conversa nova com palco (01/01/2027)

O dono mostrou o menu "Onde o agente vai trabalhar?" do celular e disse que ele confundia quem é novo. Três causas apareceram na tela:

- **A branch de partida não se achava nem se buscava.** "Parte de" era uma lista aberta dentro do painel, sem busca, só com as branches locais
  e cortada pela altura do painel.
- **Cada opção era um texto sem consequência visível.** Nada mostrava que a cópia é outra pasta e que a original fica como está.
- **O Git da pasta vinha antes da escolha**, com Fetch e Pull no topo de um menu que pergunta outra coisa.

O desenho aprovado, em vídeo do celular e do computador, leva para os menus de onde trabalhar, máquina, conta e pasta o palco da tela da máquina
principal: o agente vai da pasta até a cópia, a conversa vai até a máquina, cada conta mostra o uso da semana em volta dela, e abrir uma pasta
acrescenta um quadrado ao caminho. O Git virou uma página, aberta por um botão no pé.

- **Base padrão.** A cópia nova partia da branch aberta na pasta, e um trabalho novo nascia em cima de outro não publicado. O dono escolheu a
  principal. O servidor a informa em `main_base`: a `HEAD` do remoto ou, quando a `develop` do mesmo remoto tem commit que a principal não
  tem, a `develop`, que é de onde se parte nos repositórios que a usam. Comparar só a data falhava com uma correção urgente na principal;
  `develop` parada há mais de 30 dias em relação à principal é abandonada e não vale. Sem remoto ou com servidor antigo, vale a regra anterior (a branch aberta).
- **A tela diz "main", e o pedido leva "origin/main".** O nome com remoto só importa para o git.
- **Commit que só existe no computador fica de fora, com aviso.** Como a base é a do remoto, a `main` local com commits por publicar também
  precisa do aviso. Ela vem em `unpushed`, e não em `upstreams`, que os apps antigos leem como "a remota é mais nova".
- **Branch que dois remotos têm aparece com o remoto no nome.** `remotes` traz só o nome curto, e com ele a criação recusava a base como
  ambígua. O servidor manda os nomes completos em `ambiguous_remotes`, fora de `remotes`, que os apps antigos continuam lendo igual.
- **Falha do Fetch automático não vira aviso.** O menu busca sozinho ao abrir; se falhar, só falta o "atualizada agora". Aviso é para o Fetch
  ou Pull que a pessoa pediu.
- **Folha não abre sobre folha no Expo.** Por isso a máquina mora fora do formulário, que remonta quando ela muda, e no formulário de Nova
  sessão e no aceite de par o menu abre preso à linha.
- **A escolha vale na hora.** O menu só espera o desenho terminar para fechar (até 1 s); com movimento reduzido fecha no toque.

## Base do texto da conversa no nativo (30/12/2026)

O PR #1508 passou a base do Clássico de 13 px para 16,5 px na resposta e 15,5 px no balão, e o #1511 levou os mesmos valores a todos os
temas. As porcentagens gravadas continuaram iguais e passaram a multiplicar a base maior: +27% na resposta e +19% no balão, sem ninguém
ter mudado nada. Quem tinha escolhido 16 px (123% de 13) passou a ler em 20,3 px, e Aparência mostrava 20,5. A altura da linha da resposta
em 100% foi de 21 px para 26 px. O campo de mensagem e o nome da sessão também passaram a crescer com `text_size`.

A base voltou a 13 px, 1,62 e 1,5, sem converter o que está gravado: quem escolheu um tamanho entre as duas
versões guardou a porcentagem da base maior e precisa escolher de novo. A organização das perguntas ficou: o enunciado é 1,21 vez o texto
da resposta (a proporção do desenho, 20 para 16,5), e as alternativas têm o tamanho e a entrelinha da resposta.

Com a letra de volta aos 13 px, os espaços desenhados para a maior sobraram e a tela parecia vazia. O recuo do balão passou a guardar a
proporção do desenho (18 e 14 px para letra de 15,5), e o cabeçalho da conversa foi de 88 para 68 px. A caixa de mensagem perdeu o mínimo de
110 px, e a barra de cima com painéis colados e a busca voltaram a 38 e 26 px, porque o texto delas não tinha crescido. A marca, na lateral
aberta e na recolhida, segue a altura da barra.

## Conversa ao vivo desenhada em lote no celular (29/12/2026)

- **Caso.** Cada mensagem do SSE avisava a tela em separado. O reenvio da reconexão, de até 40 eventos, e a rajada de um turno com muitas
  ferramentas viravam um aviso por evento, e mensagem com efeito extra (a prévia que sai, a fila) dava mais de um.
- **Junta o aviso, não a aplicação.** O evento entra na hora numa cópia do estado, e só o aviso à tela espera. Guardar os eventos crus e
  aplicá-los depois obrigaria a rever ordem, fila, confirmação de envio e cursor; assim eles seguem o caminho de antes. Toda mudança que
  não vem do SSE (toque, resposta HTTP, prazo) publica junto o que esperava, então nada passa à frente.
- **Cursor.** Ele anda com a cópia, que nunca é jogada fora sem ele: abrir conexão, ler o histórico, ir ao fundo e soltar a tela
  publicam antes, e o `reset` zera os dois.
- **`getState()` nunca fica atrás.** Parar, Cancelar, o envio e o contexto do Jev decidem pelo que já chegou: lendo só o que está na tela, uma
  mensagem entregue voltava ao campo e o Jev recebia o pedido anterior. Pedir que cada leitor publicasse antes deixava leitor de fora.
- **Pergunta e troca de estado saem na hora:** a resposta da pessoa é conferida contra o que a tela mostra. A confirmação de um envio incerto
  também: o rascunho já saiu do disco, e o campo que ainda não soube disso o gravaria de volta, com o envio em dobro no toque seguinte.
- **A prévia usa o mesmo quadro.** Ela tinha o próprio ritmo de 50 ms, e os dois em série somavam até 100 ms.
- **300 ms.** O retrato vem logo depois do reenvio, e o prazo só serve à conexão que não o manda. Vencido, ela segue no ritmo de 50 ms.
- **Referência.** O T3 Code junta do mesmo jeito: retém o reenvio até o aviso de que acabou e publica uma vez.
- **Sem prova ainda.** Nada foi medido no aparelho. O React já junta os eventos que chegam no mesmo pedaço da rede, então o ganho em
  desenhos aparece nos que chegam em pedaços separados.

## Clássico recolorido mantém as cores anteriores (30/12/2026)

O #1508 trocou a paleta do Clássico. A escolha gravada guarda só o destaque e a tinta, e o resto vem do tema: quem tinha posto um destaque
verde manteve o verde e recebeu fundo, lateral e textos novos sem pedir. Tema salvo não sofreu, porque leva a paleta inteira no arquivo.

- **Decidido uma vez, na primeira leitura sem a marca.** Olhar só as cores a cada desenho faria o fundo voltar ao antigo para quem está no
  padrão novo e escolhe um destaque hoje. A marca também conserta quem atualizou antes desta versão.
- **Só cor conta** (decisão do dono). Contar qualquer ajuste deixaria quase todo mundo que usa o Clássico na paleta anterior.
- **Sai da paleta anterior** quem escolhe um tema ou paleta, inclusive o próprio Clássico, ou usa Voltar ao padrão. No nativo, "Salvar como
  tema" guarda as cores que estão na tela.
- No nativo as cores estão em `classic-before.json`, fora da galeria. No celular são as de fábrica do core, desenhadas pelo caminho do Neutro.

## Trabalho repetido com a conversa só aberta (29/12/2026)

- **Lista relida no Codex.** O `ChatBody` pedia `GET /api/sessions` a cada 5 s (2 s antes da conversa começar) enquanto a conversa Codex
  estivesse aberta, e a mesma linha já chegava pelo evento `sessions`. Com 24 sessões a resposta tem cerca de 40 KB de JSON: 720 pedidos
  e perto de 29 MB por hora de conversa parada, antes da compressão. Com a lista ao vivo respondendo, passam a zero.
- **Nada chega mais tarde.** Os dois caminhos saem do mesmo produtor, e o evento sai no tique de 1,5 s em que a linha muda. Tudo o que a
  tela lê da linha do Codex está na assinatura da lista (`list/sig.rs`), menos `bench_env`, que não muda depois da abertura.
- **Vale quem escreveu por último:** a linha ao vivo que muda ou a leitura avulsa. Na volta do app a lista ainda guarda a linha de antes da
  pausa, e a leitura nova vence; a que começou antes de uma mudança ao vivo é ignorada.
- **Quando a lista cai,** a última linha escrita continua. Com a máquina fora do ar as linhas saem da lista, e cerca de 2 s depois a tela
  larga essa linha e lê de novo; com erro do servidor elas ficam, e a releitura volta em até 5 s. Conexão que morre sem avisar leva
  até 25 s para ser notada (o prazo do `ping`); nesse intervalo a linha fica parada.
- **Só o Codex.** Os outros agentes já liam uma vez só, e usar a linha ao vivo neles mudaria quando o formulário da pergunta abre.
- **Composer.** Assinava a lista inteira de eventos só para contar a fila da TUI do Kimi, que é 0 em todo outro agente: cada evento o
  redesenhava, apesar do `memo`. Agora assina o número.
- **`/subagents`.** Pedida a cada 5 s com agente rodando, era a única lista sem compressão. No levantamento que abriu esta mudança, 58 KB na
  mediana e 225 KB no p90, com gzip de 4,3 vezes: cerca de 13 KB e 52 KB. O detalhe de um subagente sai pela mesma resposta e também
  comprime. Quem não manda `Accept-Encoding` recebe como antes.
- **Sem prova ainda.** Os totais por hora são conta, não medição; bateria, dados e redesenhos não foram medidos no aparelho.

## Conversa do par lida do fim no celular (29/12/2026)

A tela de parear baixava o histórico inteiro de cada membro para mostrar os 40 recados mais recentes. Agora lê a cauda de 40 eventos e
o resto da conversa numa página com as ferramentas resumidas: dois pedidos por membro.

Calculado em Python sobre transcripts do Claude deste notebook, que imita os eventos e o resumo do servidor (não é o tráfego real).
JSON por membro, mediana e maior:

| Amostra | Histórico inteiro | Cauda e resumo | Ganho mediano |
|---|--:|--:|--:|
| 30 maiores (até 400 MB) | 7,2 MB · 27,8 MB | 0,30 MB · 6,3 MB | 16× |
| 33 com recado de outra sessão e 400 eventos ou mais, 2 a 200 MB | 1,9 MB · 8,4 MB | 0,19 MB · 0,51 MB | 11,8× |

- **Vai sempre até o começo.** Só 1 das 30 maiores, e nenhuma das 33, tinha 40 recados com hora. O Claude entrega sem hora o recado que chega com a sessão
  parada, e a lista põe esses antes de todos: parar neles deixaria de fora um recado mais antigo com hora, que fecha a lista. O ganho vem do resumo.
- **Uma página só, sem limite,** porque o servidor relê o transcript do fim a cada pedido, e quase toda conversa precisa ir até o começo. Em páginas de 100
  as 30 maiores iam a 32 pedidos no pior caso, com os mesmos bytes.
- **A cauda é curta** porque vem com as ferramentas inteiras, que esta tela não mostra: com 400 eventos o ganho mediano cairia para 8,0× e
  4,0×.
- **Servidor de antes das páginas** ignora o cursor e já responde tudo; o app descarta essa resposta e pede o histórico inteiro de novo.
- **A lista só aparece completa**, como antes: a tela não tem estado de "ainda chegando".
- **Sem prova ainda.** Nada foi medido num aparelho. Em rede rápida, dois pedidos em sequência podem não ser mais rápidos que um só.

## Animação da lista do celular fora da tela e sombra (29/12/2026)

- **Laço esquecido.** O robô dos subagentes (`BotMark`) balançava a antena enquanto estivesse montado, e a lista mantém montadas até dez
  telas para cada lado. A linha que corre sob os subagentes em segundo plano, no fim da conversa, fazia o mesmo. Um laço do Reanimated
  basta para o app publicar um quadro por atualização da tela, até 120 por segundo. Agora os dois param fora da vista: cada robô escondido
  passa de uma view animada por quadro para nenhuma, e confere uma vez por segundo se voltou.
- **Sem salto.** Ao parar, a antena volta ao repouso, e é do repouso que ela recomeça. A parada vem com menos de 15% do robô à vista, e só cerca
  de 1 pt da ponta da antena cabe nessa faixa, quando ele sai por baixo.
- **Sombra refeita a cada quadro no iPhone.** No React Native 0.86.2, opacidade nova chama `invalidateLayer`
  (`RCTViewComponentView.mm`), que joga fora e recria a camada da sombra, a máscara e quatro contornos. O brilho de quem trabalha
  (`SessionAvatar`) tinha os três na mesma view: até 120 sombras por segundo por sessão à vista. Com fundo e sombra numa view parada
  dentro da que anima, nenhuma.
- **Mesmo desenho.** No iPhone a opacidade já valia para o grupo, porque a sombra é uma camada de dentro da view. No Android, sem
  `needsOffscreenAlphaCompositing`, ela multiplica cada traço, também os das views de dentro. A sombra não cobre a área do fundo em nenhum
  dos dois, e nada a recorta.
- **Sem medida em aparelho.** Os números saem da leitura do código, na taxa máxima da tela. CPU, bateria e a comparação pixel a pixel não
  foram medidas.

## Idioma do aparelho consultado uma vez no Expo (29/12/2026)

- **Caso.** Com o idioma em "sistema", o padrão, cada `m.chave()` chamava `getLocales()` do `expo-localization` duas vezes: ao pegar a
  mensagem e ao executá-la. No iPhone, cada chamada monta um `MeasurementFormatter` por idioma preferido (`LocalizationModule.swift`).
- **Contagem, lida no código:** 1.364 referências a `m.x` no nível do módulo em `mobile/src`, `mobile/app` e `packages/core/src`, sem os
  testes. As dos módulos carregados na abertura custavam ao menos uma consulta cada.
- **Agora.** Uma consulta por volta ao primeiro plano, qualquer que seja o número de textos. Pegar a mensagem não lê o idioma quando a
  chave está no dicionário já carregado: `pt.json` e `en.json` têm as mesmas chaves, presas pelo `i18nGuard.test.ts`.
- **Troca do idioma do sistema com o app aberto.** Vale na volta ao primeiro plano. Como antes, ela sozinha não redesenha a tela.
- **Não medido.** O tempo ganho na abertura e na lista, em aparelho.

## Assistente próprio: microfone e faixa no nativo (28/12/2026)

Em Configurações › Assistente a pessoa troca o Assistente do Hangar pela página de um assistente dela: a aba, entre as barras
do app, e a faixa, uma página de fundo transparente que `hangar://assistant/talk` mostra por cima de qualquer tela.

**Permissão, medida com Chromium 159 (28/12/2026)**, chamando `getUserMedia` na origem permitida e em outra:

| Motor | Permissão dada pelo CDP | Outra origem |
|---|---|---|
| Chrome completo e Ardia (`--headless`) | abre | `NotAllowedError` |
| `chrome-headless-shell` | `NotSupportedError` | `NotSupportedError` |
| `chrome-headless-shell` com `--use-fake-ui-for-media-stream` | abre | abre, mesmo com a permissão negada |
| O mesmo, com `Permissions-Policy: microphone=()` nas outras origens | abre | `NotAllowedError`, também em iframe com `allow="microphone *"` |

**Service worker**, no mesmo dia: um site de fora que respondia a navegação pelo service worker dele abria o microfone, porque
essa resposta não pausa no `Fetch`. `Network.setBypassServiceWorker` fecha, mas só com `Network.enable` antes. O mesmo valia
para o site que navegava para um `blob:` dele: ali um script que roda antes dos da página retira `getUserMedia`, e resistiu a
iframe vazio, `srcdoc` e `blob:`. A janela de `window.open` escapava, por isso o script também não a devolve.

**`Fetch.continueResponse` sem `responsePhrase`** recusa código fora do padrão (522 de um túnel), e a carga fica presa.

**Som**, com microfone e saída virtuais num PipeWire à parte: os três motores captam o tom tocado no microfone, tocam a saída
e cancelam o eco (de -31 dB para -75 a -84 dB só com o som da própria página no microfone, sem perder o tom de quem fala).

**Foco emulado é obrigatório.** Sem ele, no Ardia, a página nasce `hidden` e o `<audio>` dela nunca começa a tocar; com
`Emulation.setFocusEmulationEnabled`, que o motor já liga, toca. Por isso a página do assistente nunca é congelada fora da tela.

**Login (28/12/2026).** Três travas no primeiro login de um porteiro OAuth, reproduzidas e corrigidas:

- Aba e faixa no login ao mesmo tempo: o porteiro guarda um `state` por perfil, e o pedido da segunda invalida o da primeira
  ("state mismatch"). Só uma página fica no login: a aba manda sair a faixa que ainda não entrou, e a faixa não carrega
  enquanto a aba não estiver pronta.
- Página parada no erro do login, noutra origem ou na mesma: recarregar o repete. Enquanto ela não fica pronta, F5, a barra da
  aba e a volta da faixa vão ao endereço configurado.
- Chave de acesso no Linux: sem janela, o Chrome completo e o Ardia nunca respondem ao `navigator.credentials.get` e ignoram o
  clique do mouse enquanto isso; o `chrome-headless-shell` recusa na hora. O `NO_PASSKEY` tira a API, e a página oferece outra
  forma de entrar. Prova só no `chrome-headless-shell` não mostra esse defeito.

**Um processo à parte**, e não o do painel, porque a opção do `chrome-headless-shell` valeria para todo site aberto nele, e
porque a conversa começa pelo atalho, sem clique na página (`--autoplay-policy`). O preço é um perfil próprio
(`chromium-assistant`): o login do painel não vale nele.

No Windows a página é pintada como a da conversa, numa WebView2 com pasta própria e `PermissionRequested` por origem. No macOS é
janela filha, e o wry não diz qual origem pediu o microfone: vale a página à vista, com o `foreign_guard` nos quadros. O login
fica num armazenamento próprio a partir do macOS 14; antes, é o mesmo do painel.

## Assistente próprio no Linux: quadro pela placa de vídeo (31/12/2026)

Página com animação constante (WebGL e CSS) ficava em 10 a 15 quadros por segundo: cada quadro saía da placa, virava PNG, ia pelo
pipe em base64, era decodificado e voltava à placa.

Medido dentro do app de desenvolvimento num KWin virtual de 1920x1080, a mesma página com o mouse em movimento, 20 s por
motor, Intel UHD 630, processador contado em núcleos (app e página):

| Motor | Quadros/s | Núcleos | Memória da página |
|---|---|---|---|
| `chrome-headless-shell`, PNG pelo pipe | 12,6 | 6,1 | não medida |
| Electron 44, textura | 60 | 0,9 | 506 MB |
| CEF 158, textura | 60 | 1,0 | 584 MB |

- **Confirmar depois da pintura limitava a taxa.** Os mesmos motores davam 28 a 44 quadros por segundo assim. A cópia já libera a
  textura; só espera a pintura o quadro que chega com o anterior ainda não desenhado, para a página parar com a janela parada.
- **Por que não o CEF.** O build pronto vem sem H.264 (`canPlayType` vazio, `NotSupportedError` num MP4), e a página de
  assistente toca vídeo. Ele também pedia `INTEL_DEBUG=noccs` ou `AMD_DEBUG=nodcc` para entregar quadro
  (chromiumembedded/cef#4354) e um pacote montado por nós.
- **Escala.** `deviceScaleFactor` do offscreen e `screen_info` do CEF são ignorados no Linux: o quadro saía em 1x numa tela a
  125%. A janela nasce do tamanho em pixels, e o `Emulation.setDeviceMetricsOverride` dá a densidade à página.
- **Logins.** O Electron abre o `Local Storage` do Chromium, mas descarta os cookies cifrados por ele, e o Chromium não os acha
  mais depois. Por isso o perfil é outro e os cookies são regravados pelo CDP.
- **Cor.** A textura vem multiplicada pela transparência, e a faixa é transparente: a passagem para a textura do app desfaz a
  conta.
- **Custo.** 118 MB de download e 273 MB no disco (Electron 45.8.3), só no Linux x86_64 e só com assistente próprio ligado.
- **Página em branco.** O pedido de pintar feito com o endereço ainda carregando se perde: a página de outra origem vem numa
  superfície nova. Em 63 aberturas forçadas nesse instante, 27 ficaram sem quadro; pedindo de novo no `did-navigate`, nenhuma.
- **Lista de `<select>`.** Vem numa textura à parte, sem a posição dela, e é descartada. O Chromium sem janela também não a mostra.
- **`prompt()`.** O Electron não o tem e lança erro; `alert` e `confirm` passam pela caixa do app.
- **Windows.** Continua com a página pintada por imagem; não medido.

## Assistente próprio junto com o do Hangar (30/12/2026)

- **Caso.** Uma página que só dá outra cara ao Assistente do Hangar, lendo as pendências e respondendo pela API dele, ficava
  vazia: escolher o próprio desligava justamente quem ela mostra.
- **Desligado por padrão.** Quem tem um assistente que lê o Slack sozinho receberia tudo em dobro.
- **Com os dois ligados, a página de Configurações do Assistente do Hangar aparece embaixo do cartão.** Sem ela não haveria
  onde escolher os aplicativos e os horários dele. Desligá-lo ali desfaz a escolha dos dois juntos.
- **O botão da barra é o do próprio e leva o número do que o do Hangar achou.** Só conta como visto com a
  aba pronta (o `ready` da página) e a janela em uso: parada no login, com erro ou minimizada, ninguém viu nada.
- **`{"type":"session","session":"nome"}`** abre a sessão no app, e `máquina::nome` diz de qual máquina. Só o
  nome vale para a dona do Assistente do Hangar ou, sem ela, para a máquina conectada. A sessão recém-criada
  pode chegar à lista depois do pedido, por isso o app espera até 3 s antes de avisar que ela não existe. Não é link
  `hangar://` porque qualquer site o chamaria. Escondida, a página não troca a conversa em que a pessoa está.

## Entrar com a Apple e com o Google no iPhone (28/12/2026)

- **Caso.** O iPhone só entrava pelo código do e-mail. A loja exige a Apple ao lado do Google e recusa login que abre o Safari.
- **`native-9` mantido.** Os dois módulos nativos só são importados quando o binário os tem, e o app já instalado continua só com o
  e-mail. Subir o runtime cortaria a OTA de quem já tem o app, nas duas plataformas.
- **Como a tela sabe em que binário está.** O IPA do SideStore também leva o módulo, e o `isAvailableAsync` dele devolve sempre
  `true` no iOS: sem a permissão, o erro só viria depois do toque. O `app.config` gravado no binário, lido direto do módulo
  `ExponentConstants`, diz se o build saiu com ela.
- **A permissão entra sozinha.** Com o pacote instalado, o Expo põe o `com.apple.developer.applesignin` em todo build, com ou sem
  `usesAppleSignIn`. Por isso o `plugins/withoutAppleSignIn.js` a tira fora do perfil da loja.
- **E-mail que já tem conta.** O serviço não junta a Apple a uma conta existente, porque ela não prova que é a mesma pessoa. A tela
  preenche o e-mail e manda entrar pelo código e vincular depois.
- **Conta sem um e-mail que a pessoa conheça.** Quem esconde o e-mail, ou tem Apple ID com Gmail, ganha uma conta que não abriria no
  computador, onde não há Apple. O passo 3 da tela pede para cadastrar um e-mail antes, com a prova da Apple: só o aparelho
  liberado não basta, porque um celular deixado aberto trocaria o e-mail e, por ele, a senha da conta.
- **Exclusão pela Apple** sempre que a conta não tem senha e o aparelho tem a Apple: o código por e-mail dependeria do repasse dela.
- **Sem prova ainda.** Em aparelho: tudo. Antes do build de loja, Sign in with Apple precisa estar ligado no App ID, e
  `hangar.dev.br` registrado na Apple como remetente, senão os códigos não chegam a quem escondeu o e-mail.

## App fechava na lista de sessões (31/12/2026)

- **Queda.** iPhone, versão 0.1.4 (build 19), `SIGSEGV` na rota `/`, ao fechar uma sessão pela lista (relato do dono).
- **Medido.** Os 13 primeiros quadros do app são os da [queda de 28/12](#app-fechava-na-conversa-com-a-lista-animando-por-baixo-28122026),
  todos deslocados em `0xbda0`.
- **Deduzido.** É o mesmo caminho em outro binário, `UIManager::animationTick` até o `Remove` sem pai: os símbolos do build 19 não foram
  baixados. Fechar uma sessão que trabalha ou espera a pessoa tira a linha e armava a animação no mesmo desenho.
- **O que faltava.** A correção de 28/12 só calava a lista coberta. À vista, ela seguia armando o `LayoutAnimation`.
- **Agora.** O `LayoutAnimation` saiu do app. A célula da lista (`ListCell`) usa o Reanimated, com os mesmos 220 ms: a linha que muda de
  seção, ou de grupo que abre, surge no lugar novo e as outras deslizam. Como a animação é da célula, e não do app, a lista coberta também a usa.
- **Dois cuidados, lidos no código do React Native e do Reanimated 4.6.** A seção leva `key`: sem ela a chave da linha sai da posição da
  seção, e uma seção nova no topo remontava a lista inteira. E o `layout` fica sempre na célula: ligado só na hora, chega depois de o
  Android calcular a mudança; tirado no meio do movimento, a animação em curso leva a linha de volta ao destino antigo.
- **O que muda à vista.** As linhas também deslizam ao digitar na busca e quando uma de cima muda de altura. A linha que sai some na hora, sem esmaecer: animar a saída seguraria a remoção no lado nativo, que é onde a queda acontece.
- **`native-9` mantido.** Só JavaScript, vai na OTA.
- **Não provado.** A queda não foi reproduzida, e o movimento novo não foi visto em aparelho.

## App fechava na conversa com a lista animando por baixo (28/12/2026)

- **Queda.** iPhone, versão 0.1.3 (build 17), `SIGSEGV` na rota da conversa. Com o arquivo `.symbols` que vem no IPA do EAS, a pilha
  virou `UIManager::animationTick` → `TelemetryController::pullTransaction` → `RCTPerformMountInstructions`,
  `RCTMountingManager.mm:98` do React Native 0.86.2: um `Remove` cujo pai já não está no registro de views. Em produção a
  checagem do registro não existe, e a leitura cai em endereço inválido.
- **Quem anima.** `animationTick` nesse caminho só trabalha com `LayoutAnimation` em curso, e o único uso no app é a lista de sessões. Ela
  segue montada atrás da conversa e armava a animação a cada sessão que entrava ou saía de "Trabalhando" ou "Esperando você".
  A configuração é global: a mudança seguinte, inclusive a das mensagens, entrava nos 220 ms de animação, com as remoções adiadas.
- **Não provado.** A queda não foi reproduzida; qual mudança da conversa tirou o pai antes do filho não aparece no relatório.
- **Escolha.** A lista coberta não arma a animação. À vista, nada muda. Fica de fora a janela de 220 ms entre a lista animar e a pessoa
  abrir uma conversa; se a queda voltar em versão com esta correção, a saída é trocar o `LayoutAnimation` da lista pelo Reanimated.
- **Diferente da queda de 15/12**, que era `NSRangeException` no unmount e foi corrigida no `native-9`.

## Mapa da memória na Central (28/12/2026)

Cartão da Central com as notas da memória e as ligações entre elas; o clique abre a página inteira. O dono pediu o grafo do Obsidian, girando
e sem círculo perfeito. No mesmo dia, depois de ver o mapa num plano que só rodava como um disco: "tem que ser 1 objeto 3d".

- **É um objeto em três dimensões.** Cada nota tem x, y e z; arrastar rola o mapa como uma bola sob a mão, para os lados e para cima e para
  baixo. Um ângulo só, com as notas num plano, não atende. A profundidade vem de quatro coisas juntas: perspectiva, frente mais viva que o
  fundo, brilho nas bolinhas e pintura do fundo para a frente, em 8 camadas.
- **Mover e aproximar seguram a nota na profundidade dela.** Pela profundidade do meio, a nota da frente fugia do ponteiro. E o clique segue a
  pintura: com destaque, as acesas cobrem as outras; sem ele, a da frente cobre a de trás.
- **A repulsão cai com o quadrado da distância**, e não com a distância, como no d3: em volume, a do d3 virou uma poeira de raio 1.800 com
  942 notas, em que as bolinhas sumiam; com a nova, o raio é 550.
- **Sem bola perfeita:** com um centro só, os grupos pequenos fecham uma casca em volta do maior. Cada grupo ligado tem o seu centro e a sua força
  (`memory_map/layout.rs`, `anchors`), sempre iguais para as mesmas notas.
- **Notas sem ligação aparecem desde o começo**, com um botão para escondê-las. Nasceram escondidas, porque num projeto real eram 346 de 901;
  o dono pediu o contrário no mesmo dia. Escondidas, a busca conta as que achou entre elas.
- **Arrastar gira**, no cartão e na página, e soltar em movimento dá embalo. Na página, mover o mapa é com o botão direito ou o do meio.
- **As bolinhas são um traço por cor, não `paint_quad`:** ele encaixa cada uma no pixel inteiro, e no giro lento elas tremiam. O custo
  é o número de arcos: com 4 arcos nas bolinhas menores que 6 px, em vez de 8, o mapa em 3D custa o mesmo que o plano. Medido com 950 notas numa
  tela virtual, rodadas alternadas de 10 s: página, 16% de um núcleo antes e 16 a 18% depois; cartão, 11 a 15% antes e 10 a 11% depois. O cartão anda a 30 passos por segundo, como os logos; a página, a 60.
- **Resumo de sessão fica de fora:** é relato de conversa, não conhecimento ligado.
- **A rota lê só o índice** (`Store::outline`), sem abrir os arquivos, para não segurar a trava que a busca dos agentes também usa.
- **Memória desligada ou servidor sem a rota:** o cartão não aparece.

## Central animava redesenhando a tela inteira (27/12/2026)

Os dois logos e o brilho do campo já eram views próprias, a 30 passos por segundo cada. Uma view avisada redesenha as que a contêm, então
cada passo refazia a área inteira da Central; e, com relógios soltos, os passos caíam em momentos diferentes e somavam 60 quadros/s.

Medido no Linux, numa tela virtual com servidor de demonstração, 3 vezes cada, em % de um núcleo:

| Cena | Antes | Depois |
|---|--:|--:|
| Com foco | 37,9 a 39,7% | 14,0 a 14,4% |
| Tema de fábrica | 36,5 a 39,2% | 13,1 a 13,2% |
| 200 sessões | 36,0 a 43,1% | 15,2 a 15,9% |
| Pausada | 0,7 a 1,1% | 0,6 a 0,9% |
| Sem foco | 0,3 a 0,5% | 0,2 a 0,3% |
| Tecla até o quadro, com movimento (mediana) | 12,8 a 14,6 ms | 6,5 a 7,1 ms |

- **Mesmo desenho e mesma cadência:** cada peça continua a 30 passos/s; o que caiu foi o total de quadros, de 60 para cerca de 32.
  Pausada, com o menu "@" aberto e com texto, a tela saiu igual pixel a pixel, fora o relógio e a cor do ícone da máquina, sorteada a
  cada abertura.
- **O relógio de 1 s ficou dentro da área.** Na primeira versão ele também saiu, e a revisão achou cinco coisas que só andavam por
  causa do redesenho constante: o cartão da máquina, a idade dos cartões, a releitura do uso a cada 60 s, o nome das etiquetas e a nova
  tentativa depois de uma falha. Uma vez por segundo é o que a Central já fazia com a animação pausada.
- **O menu do campo não recorta os logos** (`mark_cover`): na Central ele é adiado e já sai por cima de tudo.

## Aviso acima da caixa empurrava o campo no celular (31/12/2026)

Print do dono: teclado aberto, "Recarregar agora" e uma resposta sugerida, e a caixa saía da doca por cima da linha de status, sem os botões.
A `ComposerBox` calculava o piso e o teto do campo com a doca inteira, sem descontar o aviso. No Yoga, com as medidas do print (317 pt de área,
aviso de 72, sugestão de 95 e texto de 136), a caixa passava 34 pt da doca e os botões ficavam 53 pt fora dela; descontado o aviso, zero nos dois.

- A doca cresce até 72 pt pelo aviso, e a conversa fica com ao menos 44 pt; aviso mais alto que a sobra rola, com ao menos um alvo de
  toque à vista. Abaixo de 200 pt de área (celular deitado com teclado) a caixa vem primeiro, e o aviso pode sumir até o teclado fechar.
- **Limite.** No último minuto do ditado, com aviso e teclado aberto, a caixa ainda pode passar da doca.
- No aperto, o campo guarda duas linhas antes de o trecho de cima passar de um alvo de toque.
- A faixa dos mods fica fora de `notices`: ela já encolhe sozinha.

## Teclado do celular fecha ao arrastar (26/12/2026)

Print do dono na lista de sessões: com a busca focada, o teclado cobria meia tela e não havia como fechá-lo. Com
`keyboardShouldPersistTaps="handled"`, tocar numa linha não fecha o teclado, abre a sessão; e quase toda a lista é linha. A conversa, a
busca e a criação de sessão já fechavam ao arrastar; a lista de sessões e cerca de 30 telas, não.

- **Foco solto quando a lista é coberta.** Abrir uma sessão deixava a busca focada atrás da conversa, e o iPhone pode devolver o teclado
  na volta. Lido no código, não medido no aparelho. Sai pelo `WorkingMarkPaused`, que já cobre toda saída da lista, e só do campo dela: um
  `Keyboard.dismiss()` ali fecharia o teclado da tela que abre com o campo em foco.
- **No iPhone, quem fecha é o JavaScript.** Com o modo do sistema (`UIScrollViewKeyboardDismissModeOnDrag`) o teclado sumia de uma vez no
  aparelho do dono, e pela tecla de busca ele descia animado. O `mobile/scripts/patch-scroll-view.cjs` faz o `on-drag` soltar o foco no começo
  do arrasto, como o React Native já faz no Android, e vale para toda rolagem sem mexer nas telas. O campo de uma página HTML fica fora do React Native:
  na conversa, o `KeyboardController.dismiss()` o solta. Tela com `KeyboardAwareScrollView` leva `disableScrollOnKeyboardHide`, senão a volta da
  rolagem durante a descida briga com o dedo. O sumiço sem animação tem relatos no
  iOS 26 fora do React Native ([#53626](https://github.com/facebook/react-native/issues/53626)). Com o ajuste, o dono viu a descida animada no iPhone dele.
- **Sem botão de fechar:** o arrasto resolve sem peça nova na tela.

## Fontes do sistema aquecidas antes da janela no Linux (26/12/2026)

O GPUI chama `cosmic_text::FontSystem::new()` na thread principal, antes da janela. O fontdb 0.23 abre cada fonte por mmap,
em série, e com o cache de disco frio a leitura antecipada do kernel traz cerca de 650 MB para usar poucos KB de cada arquivo.
O `font_warmup.rs` lê antes, em 8 threads, só o cabeçalho e as tabelas `name`, `OS/2` e `post`.

Medidor à parte com `cosmic-text` 0.19 e o próprio `font_warmup.rs`, sete rodadas alternadas, NVMe, 954 arquivos e 1.020 fontes.
O tempo é o do aquecimento somado ao da carga. "Frio" tira do cache só os arquivos de fonte; pastas e XML do fontconfig ficam:

| Cache de disco | Sem aquecer | Aquecendo |
|---|---|---|
| Frio | mediana 708 ms (701 a 729) | 71 ms (71 a 76) |
| Quente | 8,7 ms (8,5 a 9,7) | 11,7 ms (11,0 a 12,9) |

- **As fontes carregadas são as mesmas**, com o mesmo hash de famílias, índice, nome PostScript e peso.
- **Pastas pela configuração do fontconfig**, como no fontdb (a feature `fontconfig` vem ligada pelo `cosmic-text`).
- **Atalho de pasta não é seguido.** O fontdb segue; fonte que só existe atrás de um atalho carrega como antes, sem o ganho.
- **O vendor não mudou.**
- **No app inteiro o ganho é de 2,6x.** `app.pronto` em release, com os outros PRs da mesma série: 978 ms antes e 372 ms depois com
  as fontes fora do cache (cinco rodadas alternadas); quente, 254 e 258 ms (nove).

## Texto ao vivo da conversa vai como diferença (29/12/2026)

Com o agente escrevendo, `preview`, `pensamento` e `ferramenta` reenviavam o texto acumulado inteiro a cada 150 ms, sem compressão.
O app agora anuncia `live_delta=1` e recebe só o que mudou.

Calculado por simulação sobre conversas gravadas nesta máquina (só contagem), com 50 caracteres por quadro, bytes do SSE:

| Amostra | Inteiro | Diferença |
|---|---|---|
| Uma resposta de 10 mil caracteres | 1,06 MB | 24 KB |
| 60 conversas mais recentes de até 20 MB | 271 MB | 8,7 MB |
| 60 conversas mais recentes, de qualquer tamanho | 16,3 GB | 0,32 GB |

- **A ferramenta longa pede duas trocas, não uma.** Acima de 8 mil caracteres ela leva só o fim do texto, e a cada quadro o começo da
  janela anda. Com uma troca só, a amostra de até 20 MB ficava em 222 MB: quase tudo era a janela reenviada. Por isso `ops` é uma
  lista: tira do começo e põe no fim. O quanto a janela andou é procurado posição por posição, porque tabela e régua se repetem. Acima
  de 64 KB não se procura, e vai uma troca só: cabe a janela inteira em chinês ou russo, que sai com cada letra escapada.
- **Diferença medida na saída da conexão** (`device_stream`), sobre o último quadro que ela escreveu. A fila guarda os quadros inteiros
  e não pula nenhum, então aparelho lento, que entrou depois ou que voltou de um `reset` parte sempre do que recebeu.
- **Sobre o dado cru, não sobre o campo `text`.** As marcas `md` e `full` e as aspas que fecham o JSON da ferramenta entram na mesma
  conta. O preço é escapar de novo as aspas e quebras do trecho novo.
- **Compatível.** Servidor antigo ignora o parâmetro e manda inteiro; app antigo e desktop não anunciam e recebem inteiro.
- **Não medido no aparelho.** Os números são de bytes; bateria, memória e CPU do celular não foram medidos.

## Conexão SSE do celular sem meio segundo de espera (26/12/2026)

No diário de uso, 1.790 conexões SSE do iOS tinham mínimo de 508 ms e mediana de cerca de 535 ms, em toda rota; o desktop
abria a conversa em 66 ms de mediana. O `react-native-sse` 1.2.1 espera `timeoutBeforeConnection` (500 ms por padrão) antes da
primeira conexão, e o app não passava a opção. Conversa, lista, Status e toda reconexão que cria uma conexão nova pagavam a espera.

Com zero a lib ainda abre por `setTimeout`, depois do tick em que os ouvintes são registrados, e `close()` cancela o timer.

Medido em Node, com o `createEventSource` do app e a lib real sobre um `XMLHttpRequest` mínimo e um servidor SSE local; antes e
depois alternados: mediana de 21 rodadas nos cenários de abrir e de cair, uma execução nos de troca e de servidor fora. Latência é
o atraso do servidor até responder.

| Cenário | Antes | Depois |
|---|---|---|
| Até o 1º evento, latência 0 | 503,4 ms | 2,9 ms |
| Até o 1º evento, latência 50 ms | 552,9 ms | 52,2 ms |
| Até o 1º evento, latência 300 ms | 803,5 ms | 303,1 ms |
| Conexão cai e volta, com a espera de 3 s da conversa | 3.502 ms | 3.003 ms |
| Servidor fora por 60 s, 5 conexões (porta fechada e 503) | 25 tentativas | 25 tentativas |
| 10 trocas em 1 s, soltura de 1 s da conversa | 10 conexões, 6 ao mesmo tempo | 10 conexões, 10 ao mesmo tempo |
| 10 trocas em 1 s, fechando na hora | 1 conexão | 10 conexões, 1 por vez |

Os eventos recebidos foram idênticos nos cenários de abrir, cair e servidor que encerra a resposta.

- **O atraso não freava a troca de conversas.** A tela solta só fecha o SSE 1 s depois (`releaseGraceMs` em `chat.ts`), mais que os
  500 ms: as 10 conexões já abriam. O que muda é que elas convivem por mais tempo.
- **Custo aceito, só no extremo.** Com teto simulado de 6 conexões por servidor (mediana de 7 rodadas), 10 trocas em 1 s atrasaram o histórico da última
  de 51 para 398 ms, com o primeiro evento igual (650 e 649 ms); com teto de 4, o histórico foi de 348 para 449 ms e o primeiro
  evento, de 900 para 850 ms. Com 4 trocas em 2 s, ou 3 em 1 s, o histórico não mudou e o primeiro evento caiu de 602 para 104 ms.
- **Não medido no aparelho.** Os números são do transporte em Node; o ganho no iPhone sai do diário depois da OTA.

## A tela web foi removida (25/12/2026)

Jefferson decidiu usar só o app do computador e o do celular. A tela no navegador passou a vir desligada
([números de uso](instalacao.md#tela-web-desligada-por-padrão-25122026)) e saiu do repositório quando o app do Android foi
aprovado na loja: as fontes em `frontend/`, a rota `/api/web-ui`, o download da tela, o interruptor nos dois apps e os
testes dela. Quem a tinha ligado a perde ao atualizar; a página guardada no navegador se apaga na próxima abertura
([motivo](instalacao.md#porta-do-front-e-página-antiga-depois-da-retirada-da-tela-26122026)).

O que fica, e por quê:

- **`frontend/package.json`, sem código.** O Atualizar de servidor antigo no git roda `npm ci --workspace=@hangar/core
  --workspace=frontend` já com o checkout novo; sem o workspace o comando falha e a versão volta atrás. O `preview` dele só
  fica vivo: o `deploy.sh` antigo exige a unit `hangar-frontend` de pé para aceitar a versão.
- **O `/` em 200.** O motor `git` prova o servidor novo por `GET /`. Com a tela só desligada ele respondia 404, e o
  Atualizar de todo checkout voltava atrás.
- **O `frontend-dist.sha` e a tag `dist-latest`.** A atualização automática do motor `git` só anda quando esse sha é o do
  topo da `main`, e a tag é a base do número de versão. O CI os publica a cada push, sem compilar tela.
- **A porta do front (`CP_FRONT_PORT`).** O serviço antigo `hangar-frontend` também repassava a `/api`, e há celular
  pareado por ele. O `hangar-server` atende a porta, só com a API, e aposenta o serviço 10 min depois de pronto: antes disso,
  uma volta de versão deixaria a porta sem ninguém.
- **`GET /api/push/vapid`, que responde `{"key":""}`.** O resto do web push saiu em
  [O que só a web usava saiu](#o-que-só-a-web-usava-saiu-do-servidor-e-do-core-26122026).

Nenhuma atualização real foi feita com esta versão até o registro desta entrada.

## A tela Sincronização saiu dos apps (27/12/2026)

O dono abriu a página no celular, não entendeu para que servia e a confundiu com a máquina principal. Ela guardava a lista de
máquinas numa conta com usuário e senha, para recuperá-la em outro aparelho. Quem mantinha a lista em dia era a tela web:
desde a [retirada dela](#a-tela-web-foi-removida-25122026), o cadastro pelo desktop gravava só a máquina ativa, nenhum app
acrescentava as outras e o celular nem criava a conta. O Hangar Connect já traz os computadores da conta para o aparelho novo.

- **Saiu:** a página dos dois apps, a entrada na busca e na voz, os textos e as chamadas de cadastrar, ligar e desligar.
- **Fica no servidor:** `/api/sync/*` e o `sync-vault.json`. O login do convidado e o por endereço usam as mesmas rotas,
  "Contas antigas" em Convidados lê `GET /api/sync/setup`, e app já instalado ainda mostra a página.
- **Limite aceito:** quem ligou a sincronização pela tela só a desliga pela rota (comando no `docs/USAGE.md`), e com ela
  desligada as contas antigas de convidado não aparecem para trazer ao Connect.

## Letras marcadas entram depois do texto (28/12/2026)

(Pedido do dono.) A resposta inteira (`1A 2B`) ficava junta no começo do campo: quem marcava a letra da primeira pergunta,
comentava e marcava a da segunda via o `2B` ir para antes do comentário. Agora cada pergunta tem o seu trecho no texto, e o
agente lê o comentário logo depois da letra a que ele se refere.

O texto não diz se a pergunta aceita uma ou várias opções, então toda pergunta aceita várias: trocar de letra passou a ser
marcar a nova e desmarcar a antiga, em qualquer ordem, sem a resposta sair do lugar. Várias letras saem num trecho só
(`1AC`), em ordem alfabética.

Na pergunta sem número a resposta é só a letra, e "A" e "E" também são palavras do comentário: o app guarda a posição em que
a pôs e troca a mais perto dela, em vez de trocar a primeira que encontrar.

## O que só a web usava saiu do servidor e do core (26/12/2026)

**Web push.** Saíram o envio (`push/webpush.rs`), as inscrições, as chaves VAPID, o `vapid-setup` dos instaladores e a
nota de atualização dele. O aviso do iPhone e do Android nunca passou por ali: o app pede o token do Expo e o entrega em
`POST /api/push/expo/subscribe` (`mobile/src/features/push/expoPush.ts`), e nenhum commit de `mobile/` ou de
`desktop-native/` citou `/api/push/vapid` ou `/api/push/subscribe`. O silêncio por sessão e o horário de silêncio valiam
para os dois canais e ficaram.

**Página antiga ainda aberta no navegador.** Ela lê a chave antes de oferecer o aviso: vazia, trata o push como desligado
(`GET /api/push/vapid` responde `{"key":""}` só por isso). A inscrição devolve 404, que ela pula. As chaves que já estão no
`.env` ficam lá, sem uso.

**Rotas que nenhum app chamava.** Narração guiada (`/api/tts/narrar`), terminal nativo (`open-terminal` e `CP_TERMINAL`),
imagem de conversa do Arquivo, feed do condutor (`/api/orq/{id}/conductor`) e, no git da sessão, arquivos, diff, branches e
comparação por commit, revert, cherry-pick, reset e tag. Abortar um cherry-pick ou revert em conflito continua.

**Armadilha:** o desktop monta caminho por pedaços (`&["credenciais", "kimi", nome]`), e a busca pela rota inteira diz que
ninguém a chama. Antes de apagar uma rota, procure também os pedaços dela em `desktop-native/src`.

**O que ficou, por dúvida:** as rotas de plano (`plan`, `plans`, `plan-pin`, `plan-step`, `plan-archive`), que o app do
celular anterior a 02/10/2026 (`97842b553`) chama. Aparelho com OTA não chama: o `expo-updates` só entrou em 17/10/2026, já
sem o painel. Resta o binário gerado antes disso, que não recebe OTA; falta saber se alguém ainda tem um instalado. Ficou também `tool-progress`, em que o Computer Use grava.

## Duas opções que não mudavam nada saíram (26/12/2026)

O dono mandou apagar as duas, em vez de fazê-las funcionar.

**Traduzir o raciocínio para português.** A opção do Avançado só mudava a rota `POST /api/pensamento/pt`, que nenhum app
chamava desde a saída da web. Saíram a opção, a rota, a tradução (`hangar-speech/src/thought.rs`) e a linha só leitura
"Tradução do raciocínio disponível". O raciocínio aparece como o agente escreveu.

- **App já instalado com servidor novo:** `traduzir_pensamento` mandado em `/api/config` é ignorado sem erro, como toda
  chave que o servidor não conhece; o campo não volta na resposta, e o app mostra a linha desligada.
- **App novo com servidor antigo:** ele ainda manda `somente_leitura.traducao_pensamento`, que os dois apps escondem
  (`READ_HIDDEN`), senão a linha apareceria com o nome cru.

**Vista "Conversas" do celular.** A opção "Organizar sessões" da Aparência só valia na gaveta antiga, a variante `drawer` do
`SessionList`, que nenhuma tela montava desde a gaveta nova (`DrawerMenu`). Saíram a opção, a variante, o
`ConversationList` e o `mergeConversations` do core; o `SessionList` é só a lista da tela inicial. O modo Conversas do PC é
outra peça e continua. O app deixou de mandar `list_organize` na telemetria, e o servidor e o painel continuam aceitando,
porque versão antiga manda.

## Código sem uso nos dois apps (26/12/2026)

**Saiu.** No nativo, o [bloco de pensamento separado](superado.md#bloco-de-pensamento-separado-na-conversa-do-nativo-26122026)
e a posição de aba empilhada nas contas de rolagem: todo grupo tem aba da mãe. No Expo, o `removeEventListener` da conexão ao
vivo (quem encerra chama `close()`), o estilo de ditado sem servidor (com o `patchConfig` do core, que só ele chamava) e o
`expo-status-bar`. Ele tem código nativo só no Android, que só age com a opção do plugin dele, nunca usada aqui: por isso o
`native-N` não subiu, e o pacote some do binário no próximo build que houver. No `shell/`, a receita de empacotar com o
`electron-builder`, que o dono mandou tirar; a janela Electron e o que o `hangar-preview` usa continuam.

**O que ficou, por dúvida:**

- **O desenho de abas empilhadas em `render_tab_groups`.** Ele ainda aparece por um instante ao trocar de servidor, quando a aba
  da mãe não tem foco registrado.
- **A proteção de `PortTunnelView` nulo.** No `npm run web` do Expo, `requireNativeView` lança erro já no import da tela.

## Bolinha da linha "trabalhando" (22/12/2026)

O dono pediu a ideia do Thinking Orbs (github.com/Jakubantalik/thinking-orbs, MIT) com a marca do Hangar. A primeira fusão,
desenhada de memória, foi recusada por não parecer com ele. A aprovada ("A2, giro solto") parte do motor original: os
arcos da marca viram 40 pontos em volume, girando na horizontal e na vertical, com cinco movimentos (pensar, buscar,
editar, rodar, escrever). A mesma luz de 2,6 s atravessa o ícone e a palavra; no celular a palavra ficava parada.

- **Atividade pelo `current_tool`.** O rótulo do terminal é texto livre e muda por agente e idioma. Ferramenta de outra
  família, ou nenhuma, usa o movimento de pensar.
- **Desktop: ponto é `paint_path`, não `paint_quad`.** O quad encaixa no pixel da tela (`snap_bounds` na GPUI
  vendorizada), e um ponto de 1 a 2 px andaria aos saltos. Segue o relógio comum de 15 quadros por segundo.
- **Celular: sem Skia, um `Path` por tom.** São 7 caminhos na thread de UI, a 20 quadros por segundo, no lugar de 40
  círculos animados. Sem pacote nativo novo, sai por OTA.
- **Fora daqui:** listas, abas, agentes e a barra do rodapé do desktop seguem com a marca de arcos; em 12 a 14 px os
  pontos se juntam. O consumo de CPU não foi medido.

## Quem espera você na lista do celular (26/12/2026)

O dono mandou um print com seis sessões num grupo e disse que não sabia qual esperava resposta. A que esperava tinha só o anel
laranja, e outra, já pronta, tinha o anel laranja pelo contexto cheio. O robô dos subagentes ocupava o canto da marca, e o fundo
de destaque existia, mas nascia desligado.

- **Escolha dele, entre dois desenhos feitos sobre o print:** marca, texto e fundo. O outro não tinha o fundo.
- **Recusado:** um atalho "1 esperando você" embaixo da busca, que rolaria até a sessão.
- **O balão vence o robô** porque o canto é um só; a etiqueta "3 subagentes" continua na linha.
- **O fundo deixou de seguir "Destaque das perguntas"**, que agora vale só para a moldura da pergunta na conversa.
- **Pergunta aberta com o turno andando** (`pending_questions`) também ganha o texto e o fundo; a marca segue girando, porque a
  sessão trabalha de fato.
- **Fora daqui:** a linha do subagente dentro da conversa segue em âmbar.

## Logo do agente da filha no selo (24/12/2026)

O robô com o anel tracejado só aparecia para os subagentes do próprio agente. Uma sessão que abriu uma filha no Antigravity
e parou para esperar ficava com o "certo" verde na lista e no cabeçalho, como se tivesse terminado.

- **Logo na cor do agente.** O dono pediu para ver qual agente está rodando e escolheu, entre três desenhos, o logo colorido
  sobre fundo escuro com contorno no destaque; o logo escuro sobre o roxo do robô e o robô para todos ficaram de fora.
- **O anel entrou também na marca das listas do nativo**, que com subagente só trocava o selo.
- **O subtítulo "Aguardando N filhas" passou a contar as de outra máquina**, porque sai da mesma conta do selo.
- **Pendente:** um desenho próprio do Hangar para o robô.

## Uma linha só no fim da conversa (23/12/2026)

O resumo do trabalho em curso dizia "Pensando…" e, logo abaixo, a linha de trabalho dizia o mesmo. O dono recusou o conserto
que só trocava o texto de uma delas ("ainda vai ficar 2 vezes?") e aprovou a linha única.

- **A ação vem da conversa.** O `current_tool` da lista só muda depois de duas leituras iguais seguidas e, no Codex, só
  trazia comando: a linha ficava quase sempre em "Pensando". O Antigravity é a exceção: a conversa dele não traz a chamada
  em curso, e vale a da lista.
- **Fala do agente no meio encerra o trecho.** O resumo do que veio antes fica acima dela e a linha conta só o que veio depois.
- **Fora daqui:** os estilos que têm linha própria por chamada (no nativo, grupo sem pensamento; no celular, tudo que não é
  Árvore) seguem com a linha de trabalho separada embaixo, com a mesma ação.

## Recurso de uso específico aparece só para quem usa (20/12/2026)

O dono não quer a Bancada de agentes para todo mundo: ela compara agentes gastando dinheiro e horas em tarefas
montadas à mão, e quem nunca montou uma suíte só veria mais uma página, uma dica e uma novidade sobre algo que não vai
usar. Ela aparece para quem já usa, e "já usa" é o que fica no disco do servidor: uma rodada, o arquivo de competidores
ou o rascunho apontando uma suíte. A leitura só olha arquivos, sem montar o placar, para caber no evento que a lista
manda na conexão. O campo é do servidor, não do aparelho: a bancada mora no servidor, e o mesmo dono vê o mesmo nos dois
apps. Servidor sem o campo (versão anterior) conta como sem bancada. A novidade sai no servidor, e não no app, para o
app antigo também não mostrar. A página aberta por link ou por `HANGAR_NATIVE_OPEN` continua abrindo, porque quem
chega por lá foi buscá-la; no nativo ela fica na barra enquanto aberta. O servidor relê o uso a cada 30 s, porque a
rodada pelo terminal e o `competitors.toml` escrito à mão não passam por ele. A novidade que chegou quando o servidor
ainda não usava a bancada não volta como chegada depois: quem passa a usar já achou a página, e ela fica no histórico.

## Sessão da bancada fica na página da bancada (21/12/2026)

Uma comparação abre uma sessão por agente e tarefa, e elas enchiam a barra lateral misturadas com as conversas da pessoa;
no meio da lista, ninguém entendia que eram da bancada nem achava a do agente que queria ver. O dono pediu um lugar à
parte. A conversa abre num painel ao lado da comparação, sem caixa de mensagem, porque escrever ali mudaria o resultado.
Terminada a tarefa, a conversa fica no Arquivo, como qualquer outra. O filtro é do cliente, na entrada da lista, e não do servidor: a página da bancada precisa das mesmas linhas para mostrar
o que cada agente está fazendo. Na mesma leitura da tela, os termos do formato (harness, caso, suíte, rodada,
competidor) foram o que mais confundiu: eles ficam no comando e em `docs/bench/formato.md`.

## Duelo de layout: a página é código de agente (23/12/2026)

A página do duelo foi escrita por um agente e ninguém a leu antes de abrir. Ela precisa rodar de verdade, porque botão e campo
que respondem fazem parte do que se julga, mas não pode chegar ao app, à conta nem à rede. O cartão de página da conversa tem
uma ponte (tamanho, link, cópia, tema) que aqui não existe: as cores do app mudariam o que está sendo julgado, e um pedido da
página viraria ação do app.

- **Nome só depois da revelação.** O servidor não manda os nomes antes, e as telas ainda ignoram `results` fora da etapa
  `revealed`: ver o autor muda o voto. Depois de "Votar de novo" a pessoa já viu os nomes, e a tela avisa.
- **As duas páginas à vista para votar.** Uma que não abriu perderia por não ter aparecido.
- **Começar só no desktop**, como nas comparações: escolher quatro agentes com conta, modelo e esforço não cabe bem no celular, e
  é o passo que gasta. O celular fica com o que se faz de qualquer lugar: acompanhar, votar e ver o resultado.
- **A animação da novidade desenha as peças da votação e do resultado** com duas páginas de exemplo de cores próprias.

## Pedido livre começa também pelo celular (23/12/2026)

O duelo só começa no desktop porque pede quatro agentes montados do zero. O pedido livre nasce de uma frase, muitas vezes falada,
e quem está com o celular na mão é quem mais a usa: os agentes da última vez já vêm escolhidos, e trocar um é uma folha.
A escolha revela na hora, sem botão separado, porque é uma só: não há voto seguinte que o nome pudesse mudar.

## Mock de tela nativa é a folha da galeria (19/12/2026)

Na implementação do assistente de instalação (PR #1096), o mock aprovado estava só em HTML
(`mock-autocontido.html`). A primeira entrega compilou e passou nos 175 testes unitários, mas ao
abrir na DELPHI-02 faltavam layout, ícones, linha contínua, botões em pílula e animações — e uma
regra silenciosa do `ButtonCustomVariant` no `gpui-component` diluía botões primários a 20% de
opacidade (e `.hover(...)` duplicado em `Button` só deu panic rodando a tela real).

Por isso o fluxo de tela nativa mudou: HTML serve só para a primeira rodada de direção visual;
a referência viva de toda tela aprovada é a folha da galeria (`desktop-native/tools/galeria.sh`),
com os prints aprovados versionados em `desktop-native/mocks/<tela>/<estado>.png` e vídeo curto
compilado por rodada.

Duas armadilhas da captura medidas na mesma rodada e travadas no script:
- **Foco e mouse:** chamar `focusmonitor`/`focus workspace` puxava o cursor do dono. O script agora
  escolhe um monitor sem foco (preferindo `sdrSaturation == 1`) e abre a janela com
  `silent; noinitialfocus; nodim`.
- **Cor do vídeo:** o `wf-recorder` padrão gravava em `yuvj420p` (`color_range=pc`,
  `color_space=unknown`), deslocando o preto real `srgb(18,16,19)` (medido no PNG e na janela real)
  para cinza lavado `srgb(32,29,32)`. Gravando em `libx264rgb` (`crf=0`) e convertendo uma vez com
  `ffmpeg` (`scale=in_range=full:out_range=tv:out_color_matrix=bt709,format=yuv420p` e tags BT.709),
  o quadro decodificado voltou a medir `srgb(16,13,17)` (diferença de 0 a 2 canais contra o PNG).

Medição da rodada completa com 15 estados (PNG + vídeo + folhas): `1m 45s` editando 1 arquivo de
tela (`54.2s` build incremental + `41.4s` captura + `9.3s` folhas) e `2m 17s` editando vários
arquivos + mensagens (`82.4s` build + `47.0s` captura + `7.3s` folhas).

## Configurações: começou, continua; saiu e voltou, a tela mostra (17/12/2026)

Issue #1076. No nativo, Plugins, Integrações e Cofre eram descartados a cada troca de página e renasciam vazios, e as
outras páginas zeravam o próprio estado ao abrir ou ao sair. Reproduzido num app e num servidor isolados: instalar um
plugin, ir a Geral e voltar trazia "Carregando plugins…", sem sinal da instalação, com a aba e o filtro perdidos. O
servidor terminava o trabalho; a resposta chegava a uma página que não existia mais. No Integrações, o "Conectar" criava
o item e o login não abria, porque o segundo passo dependia da resposta do primeiro na página descartada.

O que mudou: as três páginas ficam vivas pela conexão e, ao voltar, relêem por baixo do que está na tela, sem apagar
resultado e erro; Contas, Convidados, Máquinas, Sessões, Diário, Connect, Sincronização, Atalhos, Orquestração, Computador e Memória
deixaram de zerar ao abrir ou sair. Sair apaga só segredos digitados e a senha revelada do Cofre.

Login do Claude e do Antigravity: sair da página deixou de cancelar, por decisão do dono. O Antigravity já se encerra em
10 min no servidor. O Claude segura uma trava exclusiva da conta e uma janela escondida do CLI, sem prazo; ganhou o mesmo
prazo de 10 min (`LOGIN_ABANDONED` em `claude_login.rs`), que espera a confirmação de um código já enviado. Fecha
pela leitura do passo, quando alguém lê, e por um relógio no servidor, porque o celular para de ler ao sair da tela. O
relógio guarda só referências fracas: a primeira versão guardava uma cópia do serviço e prendia a tentativa (e a trava
da conta) depois de o serviço acabar.
Trocar de servidor continua cancelando.

## O que ele conferiu é texto do servidor em pt-BR (17/12/2026)

As linhas que contam a rodada do Assistente ("Mensagens no Slack para você", "depois de 15/12") são montadas no
servidor a partir das chamadas e chegam aos clientes como frase pronta, fora do Paraglide. O Assistente fala
português: as mensagens dele, o resumo e o fim da rodada já são texto do servidor. Traduzir essas linhas exigiria
mandar dados estruturados (app, tipo de busca, datas, contagens) e escrever as frases e os plurais duas vezes, no
desktop nativo e no Expo, para um texto que fica ao lado de mensagens que não se traduzem. Se o Assistente passar a
falar outro idioma, as linhas acompanham pelo servidor.

**Voz ao vivo (31/12/2026).** O que foi feito (`done`), a ação em curso (`doing`) e o aviso do que ela disse e não fez
(`unfulfilled`) seguem a mesma exceção, inclusive os dois botões do aviso. A frase nasce no servidor, junto da ferramenta que
agiu ("Fechou a sessão teste"), e o botão combina com ela ("Fechar agora", "Deixar aberta"). A voz é o Assistente falando
português, e a frase fica ao lado da fala dele, que também não se traduz. O título do aviso e os rótulos em volta são chaves.

## Configurações do Expo: a regra das listas agrupadas sai (16/12/2026)

No redesenho de Configurações › Memória, o mock do celular trouxe duas versões lado a lado: a que seguia a regra
(ajustes em listas agrupadas e os números numa grade dentro de um cartão só) e a cartão por cartão, igual ao desktop
(quatro números em cartões, "Quem anota" e "Busca" em blocos de escolha). O dono preferiu cartões como no desktop na
página Memória ("ficou muito melhor com cartão") e mandou tirar a regra que pedia listas sem cartões por informação.
Com ela foi a exceção do Assistente, que deixou de ser exceção. A entrada abaixo fica como histórico da direção de
Servidores.

## Configurações do Expo: listas de ajustes agrupados (23/10/2026)

Na revisão de Servidores, Jefferson apontou cartões grandes para uma única informação,
rótulos repetidos e opções sem propósito claro. As referências escolhidas foram as
configurações do PS Remote Play e do Gmail: linhas com valor atual, opções relacionadas no
mesmo grupo e detalhes acessíveis ao tocar. O mock interativo nesse formato foi aprovado;
essa aprovação é de direção visual, não uma conferência da implementação no app.

- A lista de servidores mostra nome e estado em cada linha. Tocar na máquina abre a edição;
  os botões Configurar e Testar conexão deixam de se repetir em todos os itens.
- Nome e endereço são editáveis diretamente. Conexão, teste e opções avançadas ficam em
  linhas agrupadas; Salvar aparece no cabeçalho da edição.
- Identificação, acesso ao terminal, diagnóstico e manutenção têm destinos claros. Campos
  técnicos somente de leitura ficam no diagnóstico; explicações acompanham a opção que
  precisam esclarecer, sem repetir o título do grupo ou do campo.
- Preserve o tema, a navegação e as funções existentes. Use essa direção quando outras
  configurações do Expo forem melhoradas, sem ampliar o trabalho atual para todas as telas.

Em Servidores, a edição usa a pilha de `/config`, com páginas para conexão, identificação,
terminal e diagnóstico. A busca do Tailscale reúne `/api/peers/descobrir` dos servidores
conectados e `/api/alcance` da própria máquina, pois a lista de vizinhos não inclui a dona.
IP e DNS da mesma máquina aparecem uma vez. Escolher um resultado exige a prova de identidade
antes de enviar o token; o endereço remoto entra na entrada existente, preservando nome, ID,
URL principal e credencial. Falha mantém o cadastro e mostra a causa.

## App iOS (mobile/): interface e desempenho (16/10/2026)

Duas rodadas no app Expo, no iPhone. A de desempenho mediu a CPU do app com o chat aberto: de ~68%
para ~39% acima da referência (app parado na tela inicial). A de interface foi uma auditoria contra
as Apple Human Interface Guidelines, com 12 achados, todos aplicados. As regras do `CLAUDE.md` são o
que não pode voltar; abaixo, o porquê de cada uma.

**Desempenho** (commits 2624e1b32, bca5eb54f, 47ccadd6c):

- **Prévia publicada a cada ~50 ms.** Cada token da resposta ao vivo virava um render do chat
  inteiro. O store junta os tokens e publica no máximo uma vez por quadro de 50 ms, o primeiro na
  hora (`mobile/src/stores/chat.ts:220`).
- **`memo` no Composer e no ChatHeader, com callbacks estáveis.** Sem isso, todo `state` do SSE
  redesenhava os dois (`mobile/app/s/[server]/[name]/index.tsx:55`). Quem assina a prévia é o
  invólucro da lista, não a tela.
- **Animação parada fora da tela e a ~20 fps.** A marca de "trabalhando" girava a 60 fps em telas
  escondidas e na gaveta fechada (`mobile/src/ui/WorkingMark.tsx:14`, pausa por
  `WorkingMarkPaused` em `mobile/src/features/sessions/SessionsDrawer.tsx:111`).
- **Escondido não monta.** A lista da gaveta, o seletor de sessões e o vidro da gaveta só nascem
  na primeira abertura (`mobile/src/chat/SessionPickerSheet.tsx:27`); fechados, assinavam a lista
  e pintavam desfoque que ninguém via.
- **Linha igual mantém a identidade.** Cada publicação da lista trazia o JSON inteiro e cada
  evento do chat refazia todas as linhas; o `memo` das células comparava objetos sempre novos.
  O store reaproveita a sessão cujo JSON não mudou (`mobile/src/stores/sessions.ts:129`) e a lista
  devolve a linha anterior quando eventos e resultados são os mesmos
  (`mobile/src/chat/MessageList.tsx:100`).

**Interface** (auditoria de 16/10/2026):

- **Voltar pela borda.** O chat desligava o arrasto de voltar do iOS para a gaveta abrir pela
  borda, e isso quebra memória muscular (HIG, Gestos). A primeira correção deu 0–20 pt ao voltar e a
  faixa seguinte à gaveta; em 26/12/2026 a gaveta saiu do arrasto do chat no iOS
  ([motivo](#voltar-e-anexo-no-iphone-26122026)). No Android nada mudou.
- **44 pt e símbolo, não caractere.** O voltar da atividade tinha 32×32 e um "‹" de texto; o
  LoopChip tinha 28 pt (`mobile/src/chat/LoopChip.tsx:32`).
- **Teclado do formulário do loop.** O `KeyboardAvoidingView` do React Native, sem offset, dentro de
  um formSheet, deixava o Salvar sob o teclado (`mobile/app/s/[server]/[name]/loop.tsx:196`).
- **Vibração no resultado.** Responder permissão ou pergunta é a ação mais comum pelo celular e não
  vibrava. Um módulo só decide plataforma e tipo (`mobile/src/ui/haptics.ts`); o toast cobre o
  resto do app (`mobile/src/ui/Toast.tsx:15`).
- **Cabeçalho nativo.** Compartilhar, página e conversa arquivada tinham cabeçalho feito à mão; o
  da pilha dá o voltar e o título do sistema. O vidro é o mesmo das configurações
  (`mobile/src/ui/glassHeader.tsx`, uso em `mobile/app/s/[server]/[name]/share.tsx:31`). O voltar
  mostra só o chevron: as telas de origem não têm título de navegação e o rótulo seria o nome da
  rota.
- **Exceção: cabeçalho local no formSheet (18/10/2026).** No iPhone, a folha de troca da conta
  abriu só com o título e deixou de responder, exigindo encerrar o app, mesmo após a correção das
  opções instáveis de navegação (`dcfe61afa`). A conta combinava `formSheet`, cabeçalho nativo
  transparente e `ScrollView` com ajuste automático. Na [issue 3660 do react-native-screens](https://github.com/software-mansion/react-native-screens/issues/3660),
  o mantenedor `t0maboro` explicou em 20/03/2026 que o cabeçalho nativo nessa folha não é
  recomendado: a correção nativa do tamanho da rolagem diverge da medida do Yoga e quebra os
  toques. O código da versão instalada (4.26.2) ainda aplica essa correção de tamanho.
  A folha da conta conserva sua apresentação e ganha título local não colapsável, botão Fechar,
  rolagem com `flex: 1` e espaço inferior da área segura, sem ajuste automático sob cabeçalho.
  O fundo vai no `contentStyle` da pilha: o invólucro fica só com layout, para ser removido da
  hierarquia nativa e expor cabeçalho e rolagem como os dois filhos esperados pela biblioteca.
  O cabeçalho nativo fica desligado desde a configuração da pilha. Testes de componente cobrem
  essa configuração, renderizações repetidas com Proxy de tema novo, carregamento, erro, lista
  e fechamento com e sem histórico. Eles não executam UIKit: não houve reprodução nem
  conferência desta correção no iPhone ou emulador, e a ligação entre essa limitação nativa e o
  travamento relatado permanece uma hipótese. As outras folhas não foram alteradas.
- **O mesmo defeito na folha do modo noite (23/12/2026).** Print do dono no iPhone: os horários por cima do título, e o
  botão Ligar/Desligar sem toque. O `RNSScreenContentWrapper` da 4.26.2 só desconta o cabeçalho quando a rolagem é o
  segundo filho nativo. Sem `collapsable={false}`, o cabeçalho e o `GestureHandlerRootView` (uma `View` comum no iOS)
  se desfaziam em botão, título e botão, e a biblioteca esticava a rolagem pela folha inteira. O recuo do topo também saiu
  da raiz para o cabeçalho, que é a altura descontada. A busca de sessões entra no mesmo cabeçalho pelo mesmo motivo.
  O teste confere só a hierarquia; a correção não foi conferida num iPhone.
- **Escala de texto.** Eram ~230 `fontSize` numéricos, três deles abaixo de 11 pt. Todos foram para
  `theme.base.text.*` pelo mais próximo, empate para baixo (14 → 13, 16 → 15), para nenhum layout
  crescer; a trava é `mobile/src/theme/fontScaleGuard.test.ts`.
- **SF Symbols no iOS.** `Icon` desenha o símbolo do sistema quando o mapa tem um de mesmo sentido
  (`mobile/src/ui/Icon.tsx:29`, `mobile/src/ui/sfSymbols.ts`); Android e nome sem símbolo ficam no
  Lucide, que é o do desktop e do PWA.

## Mods: altura estável e pergunta no mesmo espaço (16/10/2026)

O painel nativo dos mods usava apenas um teto de altura: abas curtas encolhiam, mudando a área
visível da conversa. Perguntas eram desenhadas junto do painel, empilhando duas áreas acima do
compositor. O X fechava o painel no plugin, impedindo uma restauração puramente visual.

O espaço expandido usa uma altura única de até 360 px, limitada a 45% da altura da janela.
O teto de 360 px reduz a reserva vazia abaixo de perguntas curtas em janelas maiores.
O corpo rola por dentro e cada aba conserva seu `ScrollHandle`. Minimizar guarda uma escolha
local por identidade da sessão, sem chamar `plugin/close`. A pergunta substitui o painel nesse
mesmo espaço; resolução restaura o painel disponível, respeitando a minimização manual. Falha
de resposta conserva o cartão. O foco acompanha a identidade da pergunta visível, incluindo a
sessão, e não cada redesenho; remover painéis não reinicia o foco da pergunta.

O painel começa minimizado no aplicativo e só expande pelo controle de restauração. O padrão
anterior de `Presentation` iniciava expandido, mesmo sem ação da pessoa. A apresentação inicial
agora usa `minimized: true`; perguntas continuam visíveis e sua resolução preserva o estado do
mod. A escolha de expandir continua local à sessão e ao processo do aplicativo.

Medição no aplicativo Linux real, com compositor isolado e servidor sintético: em 1440×1000,
PM e Jenkins tinham corpos de 323 e 17 px na base. A primeira versão estável reservava 437 px;
após o ajuste de altura, ambas têm corpos de 314 px dentro do mesmo espaço de 360 px, inclusive
durante a pergunta. Abas, pergunta e resolução mantiveram o campo de mensagem em y=845 px.
Em 1024×768, PM e Jenkins mantiveram espaço de 333 px e campo em y=557 px. Uma aba com 80 linhas
conservou deslocamento de 600 px após trocar de aba e após pergunta/resolução. A prova de envio
incluiu falha 503 e nova tentativa com o `interaction_id` do cartão, sem fechamento do mod.

No Windows, em 1600×1052, o teto reduziu a reserva de 473 para 360 px: 113 px voltaram para a
conversa, sem mover o campo de mensagem de y=926 px entre PM, Jenkins e pergunta.

O acabamento usa fonte de interface nos textos, abas e controles; `Code`, `Raster` e linhas
que compartilham sua geometria continuam monoespaçados. Links ganham cor e sublinhado, e botões
mantêm uma superfície reconhecível inclusive quando a árvore envia `plain`. O renderizador
continua genérico: títulos, metadados e ações vêm da árvore do mod. O servidor sintético de
prova fica em `desktop-native/tools/plugin_ui_fixture.py`; ele não abre agentes nem lê contas.

## Paraglide compila um módulo por idioma (11/10/2026)

Regra: toda compilação do Paraglide (`i18n:compile` do core, do front e do mobile, que escreve na
pasta do core, e o plugin do `vite.config.ts`) usa `locale-modules`. As duas formas escrevem na mesma pasta;
misturar faz uma desfazer a outra.

Medido na árvore do `verificar-local`, `vitest --maxWorkers=4`, Node 22:

| Suíte | Um módulo por mensagem | Um por idioma |
|---|---|---|
| `@hangar/core` (59 arquivos) | 101 s (import 374 s somados) | 23 s (import 55 s) |
| `frontend` (188 arquivos) | 833 s (import 3004 s) | 252 s (import 687 s) |
| Arquivos gerados (core + front) | ~15.800 | 27 |
| Bundle principal do `vite build` | 3,77 MiB, gzip 1,06 MiB | 3,77 MiB, gzip 1,03 MiB |

O padrão `message-modules` existe para descartar mensagens não usadas no bundle, mas o app usa quase
todas, e o bundle não mudou. O custo estava nos testes: cada arquivo de teste importa algum módulo com
`m.*()`, e o vitest, que isola cada arquivo, transformava e carregava os ~8 mil módulos de novo.
O build do Expo com o core nesse formato não foi conferido.

**Sem `emitTsDeclarations` (24/12/2026).** Regra: nenhuma compilação do Paraglide liga essa opção. O plugin
do `vite.config.ts` ligava, e o job `dist` do CI gastava 8 min 12 s nele, dentro do `vite build`. O
mesmo `compile()`, isolado: 5,5 s sem a opção; com ela, passou de 3 min 31 s sem terminar, usando
mais de 2 GB, porque roda o TypeScript sobre os `.js` gerados. O tempo do job `dist` sem a opção não foi
medido. O `.d.ts` que existe é outro, escrito sem o TypeScript:
[Tipos das mensagens num arquivo compacto](#tipos-das-mensagens-num-arquivo-compacto-25122026).

## Tipos das mensagens num arquivo compacto (25/12/2026)

O `scripts/i18n-compile.mjs` escreve `messages/_index.d.ts` a partir do `_index.js` já compilado: uma
assinatura por conjunto de parâmetros, dividida por todas as mensagens que a usam. O TypeScript prefere o
`.d.ts` ao `.js` vizinho e deixa de abrir `_index.js`, `en.js` e `pt.js`; Vite, Vitest e Metro seguem no
`.js`. O `exclude` de `src/paraglide/messages` no `tsconfig` do core e no do front tira os três da lista
do projeto, que os puxava mesmo sem import. Perde-se a prévia do texto em inglês ao passar o mouse na mensagem.
O plugin do Vite escreve na mesma pasta sem conhecer o arquivo: `vite dev` e `vite build` o apagam ao abrir, e
chave nova com o `vite dev` aberto só aparece para o editor depois de `npm run i18n:compile`, que o `check` já roda.

- **Tamanho**, na cópia gerada de 16.412 mensagens: 20,98 MB de `.js` contra 0,91 MB de `.d.ts`, com 626
  assinaturas, escrito em 0,2 s. Hoje são 18.837 chaves (~1,05 MB, pela proporção).
- **Custo do JSDoc**, medido em 06 e 07/12: um arquivo que só importa as mensagens criava 287.650 tipos e
  usava 1.220 MB (sem o import, 87 tipos e 107 MB); o `tsc` do app, 3,31 GB e 29 s. O depois sai do CI.
- **O `svelte-check` não conferia nada.** Ele desliga a análise do projeto quando os arquivos que não são
  TypeScript passam de 20 MiB somados (`maxProgramSizeForNonTsFiles`, 4.7.1) e sai com "0 errors", sem aviso.
  No CI, o `check` do front caiu de 58 s em 23/11 para 8 s em 29/11; em 25/12 sobrava 1,2 s para ele depois
  da compilação das mensagens. Com o `exclude` ficam ~4,3 MB (os `.svelte` e o runtime), e o
  `disableSizeLimit` tira o limite: excesso novo aparece como lentidão, não como verde falso.
- **Diferença para o que já foi recusado:** em 23/10 os `.js` perderam o JSDoc e continuaram na lista do
  projeto, daí os 14.257 erros neles; aqui ficam como o Paraglide os escreve e saem da lista. O
  `emitTsDeclarations` roda o TypeScript; aqui é leitura de texto, e formato que ela não conhece derruba a compilação.

## Subir a conversa pedia o histórico inteiro no nativo (27/12/2026)

O app decidia "perto do topo" (menos de 300 px acima da tela) antes do layout. A lista do GPUI só mede o que desenha e mais 300 px,
e linha sem medida vale 0 px: três giros da roda já pediam histórico, e cada página que chegava, ainda sem altura, contava como topo
de novo e pedia a seguinte. Como cada pedido do computador relê tudo desde o fim (`limit` 400 maior), a conta crescia ao quadrado.

Medido no Linux, numa tela virtual com servidor de demonstração e conversa de 12.000 eventos, 3 vezes cada, antes e depois:

| Cena | Pedidos | Baixado | Quadros acima de 100 ms |
|---|--:|--:|--:|
| 10 giros da roda | 6 → 0 | 6,8 MB → 0 | iguais |
| 15 s subindo sem parar | 30 → 4 | 124,2 MB → 3,5 MB | 6 a 9 → 0 |

- **A pergunta passou para depois do layout**, com o mesmo `near_top` da prévia da aba. Roda, trackpad e Page Up chegaram ao começo de uma
  conversa de 3.000 eventos; Home e a volta depois de uma falha do servidor ficaram como eram.
- **A página agora chega com a pessoa no topo de verdade**, e ali o primeiro grupo de ferramentas quase sempre ganha chamadas mais
  antigas e troca de id. A âncora antiga ia para o começo da página nova. Agora ela segue a linha que tem a chamada antiga e conta do
  fim dela, porque o grupo aberto cresce para cima. Com o grupo aberto, a tela ficou no mesmo pixel.
- **Sobra um deslize de 28 px** quando a página corta entre uma chamada e o resultado dela com o grupo fechado: duas linhas viram uma.
- **Ficou de fora:** pedir só o pedaço novo (`before=`), como o celular faz. Entrou em 01/01/2027, na
  [entrada seguinte](#página-anterior-da-conversa-no-nativo-01012027).

## Página anterior da conversa no nativo (01/01/2027)

O dono viu a conversa "carregando o tempo todo", com 5.200 eventos na tela. Cada página pedia de novo a janela inteira, e a mesma subida
emendava a página seguinte, nos estilos Etapas e Clássico.

Medido no Linux, build de desenvolvimento, app isolado e uma conversa real de 565 MB, uma vez cada: 17 s subindo pela roda quase sem parar,
depois cinco subidas separadas por 3,5 s. Os tamanhos são os do corpo já descompactado, pelo `HANGAR_NATIVE_OPEN_TRACE`:

| Cena | Pedidos | Baixado |
|---|--:|--:|
| 17 s subindo | 9 → 3 | 66,7 MB → 4,7 MB |
| Total, com as cinco subidas | 16 → 8 | 160,0 MB → 10,2 MB |

- **A página entra por `Chat::prepend_page`**, sem refazer os eventos que já estão na tela: o `merge_history` clona e reaplica a conversa toda.
- **A pausa se conta entre pedidos de subir, não entre quadros.** O deslize de um giro dura mais que a pausa, e contando quadros quem sobe
  devagar chegava ao topo sem receber mais nada.
- **Fica de fora** a prévia da aba, que ainda pede a janela inteira (`fetch_older_preview`).

## Lista da conversa no nativo sem folga no fim (02/12/2026)

A conversa usa a lista do GPUI sem a folga do fim (`ListState::hold_tail`, retirada do vendor). Com o
fim à vista, o que encolhia no fim virava espaço vazio embaixo, de até 160 px, que só ia embora depois
de 500 ms sem mudança. Durante o turno, cada mudança reiniciava a espera: o vão ficava entre
"Trabalhando" e a faixa de baixo, a conversa subia aos poucos e depois pulava quando a folga voltava a
zero. No vídeo da sessão com o defeito, o vão media cerca de 160 px. Numa sessão real, medindo a
folga pelo nativo instrumentado, ela apareceu com 23 px e 70 px e voltou a zero deslizando em cerca
de 0,8 s. Foi o terceiro defeito do mecanismo (antes: o vão de 160 px no redimensionamento e o vão
que ficava parado). Sem ele, a conversa colada no fim segue o fim, como o terminal do Claude Code:
linha que sai do fim desce o histórico na hora, sem vão nem pulo depois. As entradas antigas estão em
[superado.md](superado.md#folga-no-fim-da-lista-nativa-hold_tail).

## Padrões de criação compartilhados com o APK (19/10/2026)

O desktop guardava o padrão do harness em `harness-defaults.json` no aparelho. O APK não lia esse
arquivo e enviava modelo, esforço e permissão vazios; o servidor então escolhia a permissão da
conta Claude. O padrão marcado no Hangar não chegava à abertura do celular.

`GET` e `PUT /api/session-defaults` leem e guardam o padrão no servidor Rust, separado por provedor,
motor e conta do motor. O arquivo `session-defaults.json` fica na pasta de dados do Hangar, com
escrita atômica sob trava. Remover grava uma entrada nula: desktop anterior a 26/12/2026 ainda importa o
arquivo antigo dele (`if_absent`), e não pode ressuscitar uma escolha removida. O desktop atual não lê mais
esse arquivo ([o que saiu](superado.md#suporte-a-versões-antigas-do-hangar-até-26122026)); a importação das
opções da tela Beta continua. O
Claude sem motor continua espelhando a escolha marcada no `settings.json` principal. O APK lê o
registro antes de habilitar a criação; opções alteradas à mão valem só para aquela abertura. Uma
falha de leitura é exibida e pode ser repetida, sem abrir com outra permissão. O Connect só
transporta a requisição autenticada ao mesmo Rust; convidados não acessam o registro.

O seletor de pastas do APK, completo ou compacto, busca nos filhos de todas as raízes autorizadas
do servidor escolhido. Digitar refiltra os resultados da tentativa, sem novo scan por letra;
selecionar ou abrir um resultado leva sua própria raiz. Homônimos mostram a origem, caminhos
duplicados aparecem uma vez e falhas de uma raiz não ocultam os resultados das outras.

Provas de regressão: a criação do mobile enviava `permission_mode: null` e passou a enviar
`bypassPermissions`, modelo e esforço publicados no servidor; a busca passou a selecionar uma
pasta da outra raiz nas duas apresentações. A API real foi exercitada por HTTP, incluindo
remoção, importação antiga, separação de motor/conta, arquivo ilegível e recusa sem credencial.
Os testes de componente usam a interface de React Native adaptada para DOM: não comprovam a
execução do APK no Android.

## Nova sessão: busca entre raízes e seleção de conta (05/10/2026)

Com texto e “Pesquisar em todas as pastas” marcado, o modal nativo procura nos filhos das
raízes autorizadas do servidor escolhido. Não varre todo o disco nem outros servidores. Sem
texto, permanece a navegação normal; desmarcado, a busca é local. A preferência nasce marcada
e é salva ao alternar, mesmo fechando sem criar. O seletor compacto da tela sem sessão mantém
sua busca local na pasta navegada: não oferece os controles globais do modal. Cada raiz tem
cache e geração: digitar refiltra
sem novo scan; trocar servidor invalida respostas anteriores. Resultados deduplicam por caminho,
mostram a origem, mantêm homônimos e usam sua própria raiz ao selecionar ou abrir. Falhas por
raiz aparecem junto dos resultados válidos; tentar novamente repete só as leituras com erro.

O foco na busca é dado uma vez ao abrir, não a cada resposta. Ctrl+Tab e Ctrl+Shift+Tab percorrem
as raízes circularmente e preservam a busca, somente no modal. Ao trocar o provedor, a conta
ChatGPT compatível é mantida ou a primeira elegível é selecionada; conta sem identificador ou
credencial válida não entra no seletor. O catálogo e o payload usam a conta exibida. No Codex,
a criação nova prefere conta conectada, sem substituir uma conta pedida em transferência.

Medição com fixture sintética: digitação imediata encontrou pasta de outra aba; preferência
falsa sobreviveu ao fechamento sem criar e ao reinício; dois projetos homônimos mostraram suas
origens. Conta ChatGPT 1 foi escolhida sem clique adicional, trocar para a 2 refez o catálogo e
mudar para provedor compatível preservou a 2. O POST de criação levou a conta 2 e o caminho do
resultado de outra raiz. Duas leituras do contador antes/depois de mudar a busca deram 17 scans
em ambas: a digitação não consultou o disco novamente. A fixture não cria sessões reais.

## Reiniciar pela bandeja não é instalar atualização (05/10/2026)

“Reiniciar Hangar” relança somente o app desktop pelo caminho do executável capturado no
startup, preservando argumentos. A confirmação de atualização revalida a exclusão mútua ao
iniciar a procura: um diálogo aberto antes não pode atropelar o reinício. Usa o handshake de
single-instance: o processo antigo só sai depois da prova de vida do filho; falha restaura a
instância anterior, mostra a janela e um erro próprio. Reinício manual não entra no estado de
falha de instalação nem oferece download ao tentar novamente. Backend, terminais e sessões
não são encerrados. Disponível nos menus Linux e Windows; o macOS continua sem bandeja.

Medição no Linux com hospedeiro de bandeja em barramento D-Bus isolado: o menu real expôs
Abrir/Reiniciar/Sair, e dois pedidos de reinício seguidos deixaram um único processo e ícone
novos, com a configuração preservada. No Windows 11 em VM, clique real no item do menu trocou
o processo antigo por um único filho na mesma sessão gráfica, falando com a fixture sintética.
Renomear o executável em execução para `.old` e pôr a cópia no caminho normal também relançou
pelo caminho normal. Remover o caminho de relançamento preservou o processo anterior nos dois
sistemas; no Linux, um filho que saiu sem o handshake também manteve a instância anterior e
mostrou o erro próprio. Os binários da prova eram isolados dos instalados.

## Voltar fecha a imagem ampliada antes de navegar

(04/10/2026.) O visor compartilhado (`frontend/src/lib/visor.ts`) tratava Escape e arrasto,
mas não registrava sua abertura no histórico. No PWA, o Voltar do Android navegava para a
tela anterior enquanto a imagem continuava aberta.

`viewerHistory.ts` cria uma entrada temporária com a mesma URL, preservando os campos do estado
anterior. O primeiro `popstate` fecha o visor; como o fragmento da URL não mudou, o roteador
continua na conversa. Fechar pelo botão, Escape ou arrasto consome essa entrada uma única vez.
Trocar a mídia aberta não empilha outra entrada. Reabrir ou executar uma ação espera a retirada
pendente, para um Voltar atrasado não fechar a nova tela. Os listeners saem ao fechar.

Conferido no navegador Chromium em viewport de celular, com o visor de produção e uma página
de teste de navegação: imagem → Voltar fecha o visor e mantém a conversa → próximo Voltar
navega à lista. Escape e botão de fechar também mantiveram a conversa, e o Voltar seguinte
navegou à lista sem uma parada extra. A verificação simulou o Voltar pelo histórico do navegador;
não foi executada em um aparelho Android físico.

## Planejamento no chat (07/09/2026)

`SessionModeControl` é o controle compartilhado de
  Claude e Codex. Ele ocupa a linha inferior do compositor; quando os controles e seus rótulos
  não cabem, passa para a primeira linha existente, sem acrescentar uma faixa vertical. A medida
  considera o texto cortado pelo flex do celular, para não esconder o modelo só para acomodar o modo.
  Shift+Tab percorre todos os modos disponíveis no Claude, como Alt+Shift+P; no Codex,
  alterna Normal e Planejar. O monitor reaproveita a captura do pane para publicar o modo e lembrar
  o último modo fora do planejamento por identidade de sessão. Sondas e trocas controladas
  não deixam seus modos intermediários contaminarem essa memória.
  Pedidos `item/tool/requestUserInput` do Codex têm identidade própria: JSON-RPC distingue
  pedido de resposta pela presença de `method`, mesmo quando os IDs coincidem. O cliente
  guarda pendências independentemente do SSE; `serverRequest/resolved` e o fim do turno
  retiram a pergunta de todos os clientes. Fechar o formulário não responde ao servidor.
  A confirmação de um `proposed_plan` é uma ação local da TUI, não um pedido JSON-RPC:
  implementar muda para Normal e envia o pedido de implementação. Tags em linhas próprias
  são retiradas da apresentação, preservando exemplos dentro de cercas de código.
  O plano nativo do Claude usa `/plan-preview`, separado de `planprog`: escritas confirmadas
  pela sessão identificam o arquivo. Um `slug` isolado não prova que existe plano, pois o
  Claude também o grava em conversas comuns. A prévia busca o conteúdo atualizado ao abrir;
  visualizar não aprova execução.

## Duas interfaces, não uma: o front web (`frontend/`, Svelte) e o app nativo (`mobile/`, Expo).


  Mudança de comportamento tem que passar pelas DUAS, e a pergunta certa não é "qual arquivo eu
  edito", é "de onde essa lógica vem". Quem responde é `packages/core`: 90 arquivos do app nativo
  importam dele, sempre pelo barrel `@hangar/core`, e o front web também — foi pra lá que os 46
  arquivos de `frontend/src/lib` migraram. Daí a regra prática:
  - **Lógica (chamada de API, formatação, parser de transcript, tipos) entra no `core`** e serve as
    duas de uma vez. É onde o esforço rende, e é onde um teste cobre as duas.
  - **Tela é por interface, sem exceção**: `.svelte` no front web, `.tsx` no app nativo. Não há
    componente compartilhado e não vai haver — Svelte e React Native não renderizam a mesma coisa.
    Feature nova de tela é escrita duas vezes, de propósito.
  - **A verificação é `npm run check` (ou `npm run test`) NA RAIZ, e ela cobre as três** — core,
    front web e app nativo. Não era assim: cada uma tinha o seu comando, nenhum cobria o outro, e
    quem mexesse no core e rodasse só o `check` do frontend levava verde com o app quebrado. O app
    entra por `scripts/verificar-app.mjs` — não por não ser workspace (ele é), e sim porque o
    `npm ci` do CI, do deploy e dos instaladores é **seletivo** e não instala as dependências dele.
    A regra desse script é a que dá sentido a tudo: **dependência do app ausente FALHA com código 1
    e diz o que fazer**, nunca é pulada em silêncio — um check que passa por não ter olhado é pior
    que um que não roda. Complementos: um hook em `.claude/settings.json`
    (versionado, vale para quem clonar) avisa ao editar `packages/core`, e o CI segue compilando só
    front e backend, por decisão — o build do app é no Expo.
  - **Texto de interface é um `project.inlang` só, compilado duas vezes** (`frontend/src/paraglide`
    e `packages/core/src/paraglide`, gerados e gitignored). Chave nova nasce nos dois
    `messages/*.json` da raiz e já vale para as duas interfaces. O app Expo não compila cópia
    própria: importa `@hangar/core/src/paraglide/{messages,runtime}`, e o `i18n:compile` dele gera a
    pasta do core. Com duas cópias o `tsc` do app lia as duas e passava do heap padrão do Node
    (medido em 06/12/2026 com `tsc --extendedDiagnostics`: 4,27 GB e 140 s com as duas, 3,29 GB e
    30 s com uma).
  - **Tipos do core, do app Expo e da configuração do Vite são conferidos pelo `tsrs`** (port do TypeScript 7 em
    Rust, do projeto Oxc), com versão fixa nos três `package.json`. Medido em 25/12/2026, na mesma máquina: app de
    46–48 s e 4,8 GB (`tsc` 6) para 4–6 s e 1,2 GB; core de 8–9 s e 1,65 GB para 1,7 s e 0,43 GB. Com erros plantados nos
    três, as mensagens saíram iguais às do `tsc`. O `typescript` continua instalado: o `svelte-check` usa a API dele, e
    os `.svelte` seguem por ele. Ao subir a versão do `tsrs`, repita a comparação com erros plantados.
    **Não volte a checagem para o `tsc`, nem para o do TypeScript 7 (Go) que o app tem instalado:** medido no mesmo dia, três
    rodadas intercaladas, o 7 levou 5,6–7,1 s e 2,6 GB no app (`tsrs`: 3,8–4,6 s e 1,2 GB) e 2,5–3,2 s e 0,84 GB no core
    (`tsrs`: 1,7–1,8 s e 0,5 GB). Trocar pede uma medição nova que mostre o contrário.
  Dentro do front web, a divisão continua sendo esta:

## Two views: mobile & desktop (820px breakpoint).

`App.svelte` switches on
  `matchMedia('(min-width: 820px)')`: desktop → `DesktopShell` (which uses `Sidebar.svelte`), mobile →
  `SessionList.svelte`. Lots of UI has a per-view path (the session list is the clearest — `Sidebar` vs
  `SessionList`; sheets also re-dock as a right-side panel via `@media (min-width: 820px)`). Whenever you
  touch the front, make the change in BOTH views and verify BOTH — they drift apart easily (e.g. the
  session-list ordering ended up alphabetical only in `SessionList`, not `Sidebar`).
  - **The multi-server SSE aggregation lives in ONE place now** — `lib/sessions.ts` (pure dedup/order/
    classify helpers, unit-tested) + `lib/sessionsStore.svelte.ts` (a refcounted singleton: one
    `openSessionsStream` per *server* for the whole app, `retain`/`release` by consumer). `Sidebar`,
    `SessionList`, `Board` and `Canvas` all subscribe to it — the old `slots`/`recompute`/`connect` trio
    copied in three files is gone (top item of the polish-backlog structural debt, resolved 2026-07-17).
    The **two-views drift warning still stands**, though: `Sidebar` and `SessionList` are still separate
    files, so template/CSS changes to the list must be made and verified in BOTH. See
    [`docs/polish-backlog.md`](docs/polish-backlog.md#structural-debt-in-the-session-list-2026-07-16) —
    unifying the two list views is the remaining "bigger fish", deliberately not done yet.
  - **A LÓGICA da lista também mora num lugar só** — `lib/sessionListModel.svelte.ts`
    (`createSessionListModel({ variant })`): agrupar/colapsar/filtrar, seleção+broadcast+comparar,
    abrir/excluir/renomear/retomar/Git. `Sidebar` e `SessionList` instanciam o modelo com a
    sua variante e só mantêm o chrome próprio (rail/pin/kebab/hover/menu no desktop; drawer/feed/
    scroll no celular). O que diverge entre as views está na tabela `RULES` no topo do arquivo, uma
    regra por linha (como a preferência gravada é lida, modo efetivo de agrupamento, ordem dos
    grupos por servidor, rótulo que o filtro casa, ordem no Comparar, restaurar o servidor ativo
    depois da ação) — convergir é trocar um valor ali, de propósito. Lógica nova da lista entra no modelo, com teste nas DUAS variantes;
    template e CSS continuam por view, e o aviso de "mudar e verificar nas DUAS" vale para eles.
    Loop segue no `SessionList` — só o celular abre pela lista; dar Loop ao desktop seria feature.

## i18n: todo texto de interface vem de `m.<chave>()`

(Paraglide, `frontend/src/paraglide/` gerado;
  `pt.json` + `en.json` em `frontend/messages/`). A trava em `src/lib/i18nGuard.test.ts` falha o teste
  quando um arquivo passa do seu número na linha de base `frontend/i18n-baseline.json` — e a linha de
  base **só desce**: arquivo novo tem limite zero, e texto novo em arquivo existente quebra o CI.
  Falso positivo do extrator (heurística ~89%) vai pro `i18n-allow.json`, nunca pra linha de base.
  Chave nova primeiro procura no `pt.json` (reuso antes de duplicar), e `pt.json`/`en.json` andam
  juntos no mesmo commit — chave que falta num deles aparece como ID cru na tela sem erro nenhum.
  Dado do servidor (nome de sessão, caminho, mensagem do agente, saída de comando) **não** vira chave.
  O idioma segue o sistema por padrão e troca em Configurações → Geral (a tela recarrega — as
  mensagens são funções compiladas, não valores reativos); o seletor guarda em `PARAGLIDE_LOCALE`.
  Texto que o **backend** manda pra tela (erros, descrições de built-ins) chega como chave/código e é
  traduzido no front — exceção: frontmatter de skills e conteúdo de chat são dados, não interface.
  Rótulo de stub/fixture de teste que vive em árvore varrida pela trava é identificador
  (`abrir-term`), nunca frase: numa orquestração de setembro/2026 um stub escrito como frase disparou
  a trava e tentou uma exceção global no `i18n-allow.json`; renomeado pra identificador, o extrator
  voltou vazio e o build real mostrou que ele não vaza pro produto. A regra saiu da skill
  `orquestrar` (é deste repo, não do fluxo) e mora aqui.

## iOS black-rectangle repaint.

Glass on NavBar/Composer lives in a `::before` leaf with a near-opaque
  solid bg and **no** `backdrop-filter` / `transform` / `translateZ` on WebKit — those promote a layer that
  renders pure black during momentum scroll. Don't reintroduce them. Liquid-glass blur is Chromium-only
  (`html[data-liquid]`).

## Transparência é padrão do app, não enfeite de uma tela.

O app tem papel de parede
  (`html[data-bg="image"]`) e um slider **Transparência** que move `--cp-panel-alpha`
  (`lib/background.ts`, `aplicarScrim`). Todo painel de vidro — `BottomSheet`, `ModalDialog`,
  `Sidebar`, `DesktopSessionContext` — já anda com esse slider via `--glass-panel`. Quem quebra é
  **superfície DENTRO do painel**: um `background: var(--bg-elevated)` ou `var(--bg-base)` cru não
  acompanha o véu, e o controle vira retângulo chapado boiando sobre a foto enquanto o painel atrás
  dele é translúcido. Ao escrever CSS de qualquer componente, nesta ordem:
  1. **`transparent`** — o certo por padrão. Quem carrega o material é o contêiner; a textarea do
     `Composer.svelte` é o precedente (`background: transparent` por cima do vidro).
  2. Precisa mesmo de superfície própria (campo de texto, chip, menu flutuante, bloco de saída)?
     Use os tokens de `app.css`: **`--surface-raised`** (chip, botão pequeno, menu) e
     **`--surface-inset`** (campo de texto, área de entrada). Sem papel de parede eles são
     exatamente `--bg-elevated`/`--bg-base`; com papel de parede entram no mesmo véu sozinhos.
  3. `--bg-elevated`/`--bg-base` crus só para **realce de estado** (`:hover`, `.sel`, linha atual),
     que é tinta por cima da linha, não superfície.
  Quanto as caixas ficam mais opacas que o painel **não é constante no CSS**: é o slider *Solidez
  das caixas* (Aparência → Fundo, ao lado de Transparência), que escreve `--cp-surface-alpha`
  (`lib/background.ts`). O ponto certo depende da foto de quem usa — se um valor desses te parecer
  errado no código, o lugar dele é um controle, não um número fixo.
  Verificação: ligue um papel de parede e olhe a tela. Qualquer retângulo que não deixe a foto
  atravessar, enquanto o painel em volta deixa, é bug — não estilo.

## Config e opção moram em MODAL, não em painel docado.

Decisão de desenho de 2026-07-30, vale
  daqui pra frente. No desktop, a **única** coisa que fica docada à direita do chat é o
  `DesktopSessionContext` — o painel de contexto **daquela sessão** (estado, plano, grupo, repo).
  Ele é dado do que está aberto na tela, então acompanha a conversa. Todo o resto — Aparência,
  Configurações do servidor, Motores, Git, e o que for adicionado — abre como **modal centrado**:
  `BottomSheet` com `wide={isDesktop} centered={isDesktop}` (o mesmo par que o próprio
  `SettingsModal.svelte` usa; no celular continua folha subindo de baixo).
  O porquê é medido, não gosto: no dock de ~530px, rótulo + descrição à esquerda e um segmentado à
  direita brigam pela linha, e como o rótulo tem `min-width: 0` ele cede tudo — a descrição quebrava
  em **uma palavra por linha**. Tela de configuração é rótulo-e-controle repetido dezenas de vezes;
  ela precisa de largura, e largura é o que o dock não tem.
  Ao mexer em qualquer tela dessas, use **container query** (`container-type: inline-size` no
  wrapper + `@container`), nunca media query: quem aperta a linha é a largura do PAINEL, não a da
  janela — num monitor de 1440px o dock tem 530px e uma media query de 560px nunca dispara ali.
  **Config e opção num modal único — implementado (2026-08-16).** A direção acordada de juntar as
  configs num só modal (antes marcada "ainda não implementada") existe: `SettingsModal.svelte` abre
  todas as telas num `BottomSheet` de navegação por seções (Aplicativo · Servidor) com as linhas de
  `LINHAS` — hoje Geral, Aparência, Diário, Sobre (aplicativo) e Máquinas, Contas e modelos,
  Harnesses, Voz, Notificações, Anexos, Avançado, Orquestração (servidor). Quem for adicionar aba: registra no `LINHAS` do `SettingsModal.svelte` e no
  `lib/configRoute.ts` (`TelaConfig`/`TELAS_DE_SERVIDOR`), com chave de idioma nos dois
  `messages/*.json` no mesmo commit. O `lib/gitTabs.ts` + `GitTabs.svelte` continuam sendo o
  precedente de navegação por abas DENTRO de uma tela (incluindo nível por aba no celular).
  Servidores e Acesso viraram **Máquinas** (2026-09-04); as rotas antigas seguem por
  `RENOMEADAS`. Dentro de Máquinas as duas listas — a do navegador (`cp_servers`, este aparelho
  acompanha) e a do servidor (`peers.json`, os servidores se falam) — são **uma linha por máquina,
  casada pelo identificador** (`lib/maquinas.ts`, `unirMaquinas`), com duas caixas. O identificador
  da outra máquina vem dela mesma (`GET /api/peers/identificador` com o token que o navegador
  guarda); nada no navegador o persiste. Casar pela URL viraria duas linhas (IP da LAN no celular,
  Tailscale no servidor). O interruptor nunca muda sozinho: `checked` é o dado, o `onchange` repõe
  o dado e chama a ação, e a ação confirmada é quem muda a lista.

## Configurações do nativo: Memória em largura toda (16/12/2026)

No redesenho de Configurações › Memória, o mock aprovado pelo dono ocupa a largura toda do painel (40 px de cada lado):
o explorador de notas tem três painéis lado a lado e os Ajustes, três colunas, o que não cabe nos 960 px da coluna
padrão nem nos 1040 px do Assistente. Até 1280 px de janela os Ajustes vão para 2 colunas e a faixa "Como
funciona" para 2 × 2; até 900 px, 1 coluna (`page_kit::grid_columns`). O topo, os números da semana, o
interruptor, o "Salvo", segurar para apagar e o aviso no pé são as mesmas peças do Assistente, num módulo comum
(`settings/page_kit.rs`), para as duas páginas não se afastarem.

Superado em 22/12/2026 na parte dos Ajustes em três colunas: a página virou cinco abas, no mock aprovado pelo dono, com
Notas em primeiro lugar por ser o que mais se abre: Notas (explorador, trazer e levar, pasta dos arquivos), Sonho
(noites, sugestões, atividade e quando sonha), Projetos (quem sonha e quem paga), Gasto e Ajustes (quem anota, a busca e as
máquinas). Link, novidade e resultado da busca abrem a aba do cartão que pedem (`memory_page/tabs.rs`).

Em Projetos, com pastas escolhidas, a lista principal, a contagem e "Todos os projetos" usam `!outside || enabled`; o resto vai para "Fora destas pastas", e servidor sem `project_folders` não mostra nada disso ([regra](plataforma.md#pastas-de-projetos-no-sonho-22122026)).

## Configurações do nativo: painel de vidro unificado (29/11/2026)

Decisão do dono, sobre o mock comparativo das propostas A, B e C (aprovada a A). Antes, o lado
direito das Configurações era um `div` nu sobre o papel de parede: o título rolava junto com a
página, `settings_box` usava `boxed()` (`panel_alpha() * 0.9`) e sobre imagem ficava mais fraco
que o próprio painel e sumia, e com a coluna na largura toda o controle de uma linha ficava a mais de
1.500 px do rótulo numa janela de 1920 px. Substitui a [decisão de 27/11](superado.md#configurações-do-nativo-ocupam-a-largura-do-painel-27112026).

- O conteúdo é um painel irmão da navegação (`render_settings`, `desktop-native/src/app/settings.rs`):
  na caixa solta, a mesma superfície (`theme::chrome()`), canto de 24 px, borda e sombra; colado, com
  fundo "em tudo", a mesma `chrome()` translúcida; colado e liso, `theme::settings_panel()`, um degrau
  ao lado da barra (escuro `#141117`-ish, claro entre a barra e o fundo, para o cartão branco aparecer).
- Três faixas: cabeçalho fixo fora da rolagem (`PageHeader`: título, explicação na largura de leitura,
  ações à direita, faixa de filtros/abas/busca e avisos da página), corpo que rola e rodapé fixo do
  Salvar quando há rascunho. A página devolve `SettingsPage`; título no corpo e margem de topo do
  primeiro bloco não existem mais.
- Coluna encostada à esquerda com teto: 960 px (`page_column`), 1240 px nas grades de cartões
  (`wide_column`: Status, Servidores, Connect e Contas larga) e `READING_WIDTH` no artigo do Manual
  (960 com o "Nesta página"). O painel em si ocupa toda a largura ao lado da navegação.
- Cartão (`settings_box`): `theme::settings_card()`. Superado em 16/12/2026: sobre o vidro o cartão é o
  `boxed` da paleta a 94 %, como o painel ([quase opacas](#configurações-quase-opacas-e-assistente-na-largura-toda-16122026));
  opaco, o `boxed` da paleta com borda nítida. `section_head` dentro da caixa ganha um tom de
  topo; as linhas ganham realce de passagem.
- Dentro de seção com `section_head` a linha não repete o ícone (`setting_row_plain` /
  `row_plain`). Erro e aviso de página ou de bloco são `settings_alert_banner` (véu da cor do estado
  a 14 %, borda a 30 %, texto clareado), nunca texto vermelho solto, que some sobre imagem.
- Tabelas (Skills / MCP): `settings_table_head`/`settings_table_row`, números em `theme::MONO`.
- A caixa "Ver ao vivo" da Aparência (360 px, opaca, sobre a conversa) não muda: usa só o corpo da
  página (`SettingsPage::into_body`).

## Configurações quase opacas e Assistente na largura toda (16/12/2026)

Pedido do dono junto do cartão de sugestão do Assistente (mock `assistente-sugestao/v3.html`): com papel de parede e
Solidez baixa, os cartões das Configurações (tinta clara a 5 % sobre o vidro) deixavam formulário e texto miúdo
ilegíveis. Navegação, painel e cartões das Configurações passam a 94 % de opacidade com o fundo à mostra
(`SETTINGS_ALPHA` em `theme.rs`), sem depender da Solidez; a conversa e a lista continuam com o vidro. A página
Configurações › Assistente deixa o teto centralizado de 1040 px e ocupa o painel inteiro (`full_column`); a partir de
1240 px úteis a coluna da esquerda se divide em duas.

## Modelos e espera na lista de sessões (30/12/2026)

No modo Automático da barra, uma pergunta podia aparecer só pela cor do texto e pelo ponto na marca. O dono aprovou
uma linha própria para “Esperando você” acima da pergunta. A frase também aparece sem o resumo e quando há uma pergunta
pendente durante o trabalho. O destaque vem ligado na Barra lateral e em Conversas se a vista ainda não tiver uma escolha.
O trilho e as abas mantêm o espaço e os indicadores próprios.

“Do meu jeito” guarda a distribuição personalizada ao entrar num modelo pronto. Trocar entre modelos mantém a cópia.
Restaurar devolve as posições e os espaços sem desfazer ajustes posteriores de aparência. Cada vista guarda a sua cópia
no aparelho. Voltar ao padrão limpa a cópia daquela vista.

## Encaixe das abas no Clássico (30/12/2026)

As capturas mostravam cerca de 210 px livres junto ao contador esquerdo ou direito. Esse espaço era menor que a
largura de uma aba inteira. O dono escolheu aproveitar a sobra para exibir mais uma sessão se bastasse reduzir um
pouco as larguras. O limite é 10%, preservando a proporção entre grupos e abas soltas. Quando a vizinha não cabe,
a sobra se distribui entre as abas visíveis. Se todas já cabem no tamanho de base, os controles continuam logo após a última.

As medidas de base guiam a rolagem. A posição e a largura ajustadas valem para o desenho, o clique e a prévia.
A janela de filhas, a barra lateral, o seletor, a busca e o tablet não usam esse ajuste da faixa horizontal do desktop.

**A página da faixa sai de uma conta só, sem ler a faixa já encolhida pelos contadores.** `TabLine` recebe as larguras de base, o espaço
da barra para as abas e a largura do "+N", e devolve juntos as abas à vista, os contadores e as posições. Antes a conta lia a faixa já
encolhida pelos contadores: cada "+N" que entrava ou saía desenhava um quadro errado, e em algumas larguras a página avançava
e voltava sozinha a cada giro. Por isso o "+N" tem largura fixa (`counter_width`): o tamanho dele precisa ser conhecido antes do
desenho. A roda, os contadores e a aba aberta usam a mesma âncora, a primeira aba da página.

## Melhorias da lista de sessões nascem desligadas (30/11/2026)

> O fundo de espera da lista mudou em [30/12](#modelos-e-espera-na-lista-de-sessões-30122026).
> As linhas do grupo em árvore nascem ligadas, e o modo Conversas ganhou vista própria:
> [barra em árvore](#barra-lateral-em-árvore-e-conversas-com-vista-própria-23122026).

Decisão do dono na conversa de 30/11 (sessão `melhorar-barra-grupos-etiquetas`), sobre os mocks aprovados
da barra com grupos: toda melhoria da lista é opcional e nasce desligada, para a lista não mudar demais de
uma vez para quem já a usa. Quem quer liga uma a uma ou todas pelo "Ligar tudo".

| Chave | O que faz | Barra lateral | Abas | Conversas | Expo |
|---|---|---|---|---|---|
| `waiting_group_on_top` | quem aguarda resposta sobe para "Esperando você" com o grupo inteiro; só na ordem automática | sim | — | sim | sim |
| `group_colors` | cor do grupo (automática pelo `gid` ou a da etiqueta) no ícone, no código e nas linhas do grupo | sim | sim | sim | sim |
| `machine_remote_only` | etiqueta da máquina na linha só quando a sessão roda em outra máquina | sim | — (já é assim) | sim | sim |
| `group_rows_trim` | dentro do bloco: nome sem o código do grupo, branch igual ao código (menos a que a pessoa mudou de lugar ou de jeito), conta padrão e o selo do próprio grupo saem | sim | sim | sim | sim |
| `row_ask_fill` | fundo de quem aguarda resposta: na linha da lista, o azul-petróleo da pergunta (`theme::waiting()`; no Expo, `status.waiting`, também nas abas do tablet); nas abas, no trilho e na bandeja do nativo, `theme::ask_highlight()` | sim | sim | sim | sim, ligada de fábrica |
| `collapsed_summary` | grupo recolhido mostra uma bolinha por membro, com o estado | sim | — | sim | sim |
| `filter_chips` | chips de etiqueta de grupo e de máquina embaixo da busca | sim | — | sim | sim |
| `row_compact` | uma linha por sessão, e a pergunta de quem espera; detalhes só na selecionada | sim | — | sim | sim |
| `collapse_all` | botão que recolhe ou abre todos os grupos | sim | — | sim | sim |
| `current_tool` | "Editando app.rs" (o `current_tool` da linha) no lugar do texto de trabalho | sim | sim | sim | sim |
| `hide_child_tags` | aba do grupo sem os nomes das filhas na borda de baixo | — | sim | — | — |
| `hide_child_count` | aba do grupo sem o contador de filhas; o "+N" da borda também abre a janela delas | — | sim | — | — |

- **Onde mora.** Nativo: `row_layout::ViewLayout.options`, por vista (`View::Sidebar`, `View::Conversations`, `View::Tabs`;
  abas em cima e embaixo dividem a mesma), no `row-layout.json` local, com leitura tolerante: chave ausente vale
  o padrão da opção. A vista oferece só o que `RowOption::offered` lista. Expo: `stores/rowOptions.ts`, uma chave
  `lista.rowOption.<chave>` por opção, em Configurações > Aparência > Melhorias da lista; vale na lista, na
  barra do tablet e no seletor de sessões.
- **Nomes próprios.** As chaves não reaproveitam `sidebar_compact` nem `ask_highlight`, que já existem e a
  telemetria conta. O `row_compact` da vista Conversas e o `sidebar_compact` da Aparência são a mesma
  escolha: mudar um muda o outro (`RowLayout::align`), e na leitura vale a Aparência. Todas entram no retrato de preferências da telemetria (`list_<chave>` no Expo).
- **Esconder não entra no "Ligar tudo"** (22/12/2026, pedido do dono): `hide_child_tags` e `hide_child_count` tiram algo
  da tela e só ligam uma a uma (`RowOption::enabled_together`). Com as duas, as filhas seguem na bandeja "Máquinas e
  convidados" e o "? N" da aba continua contando a que espera resposta.
- **`hide_child_tags` é a única compartilhada** (23/12/2026, pedido do dono): vale em todas as máquinas e aparelhos e é a
  mesma escolha de "Esconder sessões filhas" do Expo. O `row-layout.json` guarda a última conhecida.
  [Decisão](plataforma.md#esconder-filhas-vale-em-todas-as-máquinas-23122026).
- **Filha trabalhando fora da borda aparece na aba do grupo** (23/12/2026, pedido do dono): o contador troca o ícone do
  agente pela marca animada; com o contador também escondido, a marca vai para o fim da aba. Sem isso o grupo parecia
  parado até abrir a janela das filhas.
- **A largura da aba do nativo é escolha** (23/12/2026, pedido do dono; no dia 22 o automático valia para todos e não
  agradou): `Appearance.tab_width`, com `classic` de fábrica (bases de 240 px e 300 px na solta da conversa nova,
  [ajustadas à faixa](#encaixe-das-abas-no-clássico-30122026)), `auto` (mede o
  conteúdo, com a clássica de máximo) e `custom` (`tab_custom_width`, de 140 a 600 px). No automático, a placa e as
  etiquetas da borda contam na largura (`fit_tab`), senão cobririam a aba vizinha; na janela das filhas, em coluna, a largura continua fixa.
- **O que não é opção.** A máquina na linha usa sempre nome, ícone e cor da etiqueta de `/api/tags` (era
  conserto); a etiqueta do grupo gravada aparece sempre no cabeçalho, e o clique direito (toque longo no
  Expo) a edita. "Recolher todos" mexe só em bloco de grupo e grupo de projeto, nunca em "Ocultas", máquina
  nem trilho.
- **Novidade.** Os modais de novidade não aceitam ação: a novidade aponta o editor de linhas
  (`ancora: row-layout`), e o "Ligar tudo" mora no editor do nativo e na Aparência do Expo.
- **Branch escolhida no editor não se enxuga (22/12/2026).** Nas worktrees de ticket a branch é o próprio código
  (`PM-20743`), e com `group_rows_trim` ligada quem punha a Branch na linha 1 não via nada. A peça fora do lugar ou do
  jeito de fábrica (`ViewLayout::picked`, `pickedInList` no core) vence a opção; no lugar de fábrica ela segue saindo.
- **Peça Repositório (22/12/2026).** `repo` na linha da sessão é a pasta do checkout principal (`main_repo_of`), o mesmo
  nome em todas as worktrees; a Pasta, numa worktree, mostra só a pasta dela. Nasce em Ocultos e
  aparece no modelo Completo.
- Opção nova da lista entra do mesmo jeito: desligada, salvo mock aprovado que a traga ligada, com chave própria nas duas
  pontas e na telemetria.

## Barra lateral em árvore e Conversas com vista própria (23/12/2026)

Pedido do dono sobre o mock `barra-abas/lateral-arvore.html`, aprovado em 23/12. A árvore nasce ligada, contra a
regra de 30/11, porque o mock aprovado a traz assim; as opções antigas ficam no padrão delas.

- **Três vistas no editor.** `View::Conversations` guarda faixas, aparência e opções próprias. `row-layout.json` de antes
  dela: as Conversas começam copiando a barra lateral. Sem arquivo, começam no modelo Equilibrado.
- **As duas vistas da barra desenham a mesma linha** (`render_session_row`). O que só as Conversas têm fica por condição:
  estado do envio no anel, chip que abre a worktree, hora da última atividade, renomear no diálogo e a lupa do filtro.
- **Linhas do grupo** (`ViewLayout.group_lines`): árvore, faixa ou nada. Cada linha desenha só o seu trecho
  (`grouping::group_edge`); a cor é translúcida, então os trechos se encontram sem se sobrepor.
- **Quem espera resposta não sai do grupo.** Uma opção que a levava sozinha para o topo entrou no mesmo dia e saiu: o dono não a
  pediu, e ela separava a sessão do grupo dela. A seção "Esperando você" é uma opção da lista (`waiting_group_on_top`),
  desligada de fábrica por pedido dele: ligada, sobe o grupo inteiro, só na ordem automática. A chave é nova para quem tinha
  ligado a anterior (`waiting_on_top`) não a receber ligada. Nas abas ela não vale. Desligada, quem pergunta no meio do turno segue em "Trabalhando" (celular e agrupar
  por máquina), senão a linha desceria; o cabeçalho recolhido da máquina e da seção conta quantas aguardam.
- **O nome tem largura mínima** (`row_pieces::name_box`): ele encolhe primeiro até o mínimo, e daí em diante são as outras
  peças da faixa que encolhem e cortam (`Parts::yield_to_name`).
- **Animação da lista abaixo de 300 ms**: deslize em qualquer agrupamento, linha nova, "certo" ao terminar e troca do texto,
  esta no máximo uma vez por segundo. Movimento reduzido, janela sem foco, filtro digitado e tecla que age na lista não
  animam (`Sidebar::list_hushed`).

## Navegador do nativo com abas e downloads (01/12/2026)

Pedido do dono em 01/12/2026, sobre o mock aprovado
(`docs/superpowers/plans/2026-12-01-navegador-abas-download-mock.html`): o navegador da sessão no
nativo (Linux e Windows) passa a baixar arquivos e ganha as abas que só o Electron tinha.

**Abas**

- **Até 8 por sessão, com o contrato do Electron** (`browser/tabs.rs`, `MAX_TABS`). Ids por sessão a
  partir de 1, nunca repetidos; aba nova entra no fim e vira a ativa. Fechada a ativa, vira ativa a
  anterior (a ativa de antes da última troca) se ainda existe, senão a seguinte na lista, senão a
  primeira. Fechar a última fecha o navegador. Verbos `tab-list`, `tab-new`, `tab-switch`,
  `tab-close` e o campo `aba` com os textos do Electron.
- **A aba ativa continua UMA só**, compartilhada entre painel, agente e tela remota do celular
  (entrada "Aba ativa do navegador embutido é UMA só"). `--aba` age numa escondida sem trocar a
  ativa, e a faixa marca a aba onde o agente mexeu por último.
- **`target=_blank` e `window.open` sem features viram aba nova no fim**; antes navegavam na mesma
  página. Com 8 abertas, o link navega na ativa e a linha de aviso diz que a faixa está cheia. O
  popup de login (`window.open` com features) não muda. No Linux a aba espera o endereço chegar,
  menos a pedida em branco (`Page.windowOpen` com `url` vazia ou `about:blank`): a página escreve
  nela sem navegar, e ela vira aba já no nascimento. O pausado pela pessoa vale para `tab-new`,
  `tab-switch` e `tab-close` do agente; `tab-list` responde.
- **Linux:** cada aba é um alvo no mesmo contexto da sessão, no Chromium compartilhado.
- **Linux: a aba que a página abriu (`_blank`, `window.open`) nasce na janela do Chromium de quem a
  abriu, e a aba de trás não compõe quadro** (sem screencast no painel, `Page.captureScreenshot` sem
  resposta). A ativa do painel vai para a frente ao entrar (`Page.bringToFront` em `show_active`);
  o `shot` traz para a frente a página com `visibilityState` `hidden` e, com `--aba`, a ativa volta
  depois. O título é relido do alvo no `domContentEventFired`/`loadEventFired`: o
  `targetInfoChanged` só vem na troca de documento, antes do `<title>` (Chromium
  `target_handler.cc`, `DevToolsAgentHostNavigated`). Sem prova no uso real ainda.
- **Windows:** uma WebView2 por aba, criada por `NewWindowResponse::Create` no ambiente de quem
  abriu: `window.opener` e o objeto devolvido por `window.open` continuam valendo, o que mantém o
  login em popup. A aba escondida fica estacionada fora da tela e dormindo, e só acorda ao virar
  ativa ou por `--aba`. O pedido de janela nova chega na thread da interface, mas reentrante: avisa
  a App por canal e nunca a toca dali. Ctrl+T, Ctrl+W e Ctrl+Tab dentro da página chegam por IPC,
  porque a GPUI não vê a tecla dentro da WebView. O painel guarda um só iniciador de motor, e o
  limite de 8 é contado nele.
- **Sidecar `~/.hangar/nav/<chave>.json` segue aditivo:** `url` do topo é a da ativa, `ativa` e
  `abas` ao lado, `targetId` sempre `null` no nativo (com valor, o servidor tentaria o Electron).

**Downloads**

- **Só o painel baixa.** A página da conversa (`html_render`, também a aberta por `url` no Chromium
  do painel) e o Chromium das páginas seguem recusando, com `browser_download_denied`.
- **Linux:** `allowAndName` com pasta de preparo oculta dentro da própria pasta Downloads, uma por
  processo (`.hangar-baixando/<pid>/`, mesma partição). Na subida saem só as pastas de pid sem
  processo vivo (e a do próprio pid, de um processo antigo com o mesmo número): uma execução de prova
  ao lado da principal não apaga o download da outra. No fim o arquivo é movido para Downloads; se o
  `rename` falhar mesmo assim, copia e apaga. Cópia que falha não apaga o de preparo, única cópia, e a
  falha diz onde ele ficou. Sem pasta de preparo o download é negado com aviso (`deny` com
  `eventsEnabled`): a aba mostra a falha e a pasta é procurada de novo a cada download. O dono é a aba cuja sessão recebeu o
  `Page.downloadWillBegin`, ou, pelo `Browser.downloadWillBegin`, o alvo do app, o iframe que a aba
  anunciou (`Page.frameAttached` ou `frameNavigated` com pai; o `frameDetached` de `swap` não o
  tira) ou o alvo cujo `openerId` é aba conhecida (link `_blank` que vira download). Download sem
  dono (iframe dentro de iframe de outro site, que a aba não vê) é cancelado e vai ao diário. O
  Chromium fechando no meio vira falha (`o navegador fechou`) em cada download em curso.
- **Windows:** um ouvinte cru `ICoreWebView2_4::add_DownloadStarting` por WebView dá caminho,
  `SetHandled`, andamento e `Cancel`; os handlers de download do wry ficam desligados. O WebView2
  recusando o caminho de preparo cancela o download e mostra a falha; ouvinte que não registra é falha
  de acompanhamento: vai só ao log (`download_unwatched`), sem aviso na tela, e o download segue o caminho
  padrão do WebView2, fora da lista.
- **Quando a pasta de preparo nasce:** no Windows, no primeiro `DownloadStarting`. No Linux, no
  aperto de mão do Chromium do painel: com `allowAndName` o Chromium grava `<pasta>/<guid>` sem
  criar a pasta (`DevToolsDownloadManagerDelegate::DetermineDownloadTarget`), e criá-la só no
  `downloadWillBegin` disputaria a gravação do primeiro download. Ao fechar o app, a pasta do
  processo sai se estiver vazia (e a `.hangar-baixando`, se ficar vazia).
- **Nome limpo e único:** sem separador, sem `..`, sem nome reservado do Windows, até 200 bytes
  mantendo a extensão, vazio vira `download`. Nome repetido ganha ` (1)`, reservado por criação
  exclusiva, para dois downloads nunca ficarem com o mesmo nome. Pasta: a de downloads do sistema
  (`user-dirs.dirs` no Linux, crate `dirs`), com reserva `~/Downloads` e depois a home.
- **Abrir pede confirmação para executável ou script** (`.exe .msi .bat .cmd .ps1 .vbs .js .jar .sh
  .AppImage .run .deb .rpm`, ou arquivo com bit de execução no Linux); o resto abre direto. Mostrar na
  pasta nunca pergunta.
- **O agente acha o arquivo** pela linha do `console` a cada fim (`download concluido`,
  `download falhou`, `download cancelado`) e pelo verbo `downloads`:
  uma linha por download, `{estado} {caminho ou nome}  {tamanho}  {url}`; sem nenhum,
  `nenhum download nesta sessao`. A lista guarda 50; passou disso, saem os mais antigos já
  terminados (também quando um termina), nunca um em andamento nem o que acabou de mudar. Cada um em
  andamento tem Cancelar na lista; a linha abaixo da barra é da aba que baixou e só sai quando ela
  carrega outro documento.
- **Fora:** download iniciado pela tela remota do celular cai no PC sem aviso no celular; lista de
  abas na tela remota; `createTarget`/`getTargets` do `/cdp/browser` mapeando para abas.

Uso real no Linux e na DELPHI-02: a registrar aqui (roteiro na Task 13 do plano).

## Páginas da conversa: diálogos, armazenamento, formulário e copiar (01/12/2026)

Pedido do dono em 01/12/2026 ("botões não funcionam direito, sempre dá erro"; "qualidade da imagem
ruim"), com a triagem da telemetria de 27/11 a 01/12. As correções do script `HOST` que o servidor
injeta valem para todos os clientes.

- **Diálogos:** `alert`, `confirm` e `prompt` aparecem como caixa dentro do cartão e da tela cheia
  do nativo, que respondem pelo `answer_dialog` do motor; no Windows, a página ganha o ouvinte de
  diálogo. Antes o leitor não via a pergunta, e o script da página ficava esperando a resposta.
  Diálogo na carga, antes de o documento assentar (o cartão ainda não existe): `alert` passa,
  `confirm` e `prompt` voltam cancelados, no Linux e no Windows, para nada destrutivo rodar sozinho;
  sem diálogo, a carga não ganha prazo novo. Depois de assentar, vale a caixa do cartão.
- **Armazenamento:** o `HOST` lê `localStorage`, `sessionStorage` e `document.cookie`; se a leitura
  lança `SecurityError` ou volta nula (documento sem origem), troca por um armazenamento em memória,
  que some ao recarregar. Cota cheia não troca. O de memória tem a forma de um `Storage` (Proxy sobre
  um `Map`): `getItem`/`setItem`, propriedade, `delete`, `Object.keys` e `for…in`.
- **Formulário:** sandbox da casca `allow-scripts allow-forms allow-modals allow-popups` e do PWA
  `allow-scripts allow-forms allow-modals`; no PWA o `allow-forms` só entra com a ponte que segura o
  envio (`pageSandbox`, em `packages/core`): com a de servidor anterior o envio trocaria a página da
  moldura. O `HOST` ouve o `submit` em captura na janela e cancela
  o envio no fim da propagação, ou já quando a página a para (a página fica e o `onsubmit` roda sem
  ver `defaultPrevented`, que faria biblioteca de formulário desistir), menos
  `<form method="dialog">`, que fecha o `<dialog>`. `form.submit()`, que não dispara o evento,
  vira nada fora de `method="dialog"`.
- **Copiar:** `navigator.clipboard.writeText` tenta o original; só se faltar ou recusar manda
  `ui/copy`, que nativo, casca, PWA e Expo gravam na área de transferência só dentro do prazo do
  gesto do leitor. No PWA o gesto vale para a janela inteira: a cópia ainda exige o foco na moldura
  da página que pediu (`pageGesture`), que o clique no campo da mensagem tira.
- **Exceções:** o nativo conta as exceções da página (`Runtime.exceptionThrown`) e manda ao diário só
  código e contagem, nunca o texto; o `html_render` publicado devolve também o `console` da medição.
- **Nitidez no Linux: medida em 09/12/2026** no eDP-1 (1,25×) e no HDMI-A-1 (1,0×) com `chrome-headless-shell`
  simulando o filtro bilinear `Rgba8Unorm` do `gpui_wgpu` (ver
  [entrada completa](#página-da-conversa-no-linux-escala-nativa-11-fundo-opaco-e-fluidez-09122026)): 1:1
  nativo na escala da janela com fundo opaco venceu `2×` reduzido pela GPU em 2×–2,6× de variância do
  laplaciano, eliminou o escurecimento do straight alpha no bilinear e reduziu o PNG em 2,3×–3,1×.

## Bloco rolável dentro da conversa é `position: relative`, ou o `.sr-only` dele vaza pra lista


  (`EditDiff.svelte`, 10/09/2026). Sintoma relatado por dois usuários e nunca reproduzido à mão:
  "espaço vazio no fim do chat que rola sem acabar", às vezes, em sessão trabalhando — e, pior, a
  partir daí mensagem nova não entrava (chegava no terminal, não no app); sair e voltar resolvia.
  Causa, medida por CDP na janela do app no momento do bug: o diff de um Write de 68 linhas tem um
  `<pre>` de 2284px dentro do `.ed-split` de 46vh com `overflow: hidden`; cada linha carrega um
  `<span class="sr-only">` (`position: absolute`, `app.css`), e absoluto só é cortado pelo overflow
  do seu **bloco de contenção** — o `.ed-split` era `static`, então o bloco de contenção ficava
  fora dele e os 200 spans das linhas escondidas contavam na área rolável da CONVERSA:
  `scrollHeight` = base do último `sr-only`, 1464px além do fim do `.messages-inner`, com todos
  os filhos visíveis e de altura normal. A segunda metade do sintoma é consequência: com o fim
  nunca alcançável, `atBottom` (folga < 64px) ficava falso, a janela de eventos congelava e o
  chat parava de mostrar o que chegava. Prova: `position: relative` aplicado ao vivo no
  `.ed-split` da janela do usuário zerou a sobra; reverter trouxe de volta. O mesmo vale pra
  qualquer bloco com overflow próprio que abrigue um `.sr-only` (o `.ed-uni` levou junto). A
  sonda `chat.vazio_no_fim` (`MessageList.svelte`) fica: é o que apontou o elemento.

## The message list is windowed.

`MessageList.svelte` mounts only the last `WINDOW=120` events; scroll-to-top
  reveals older pages (in-memory, no backend call). Don't render the whole transcript at once.

## Queue/pending dedup.

Messages sent while Claude is `working` echo as `pending` / `queued-` bubbles and
  reconcile against the real transcript by normalized text/line. Touch `Chat.svelte` dedup carefully.

## The phone app renders `AskUserQuestion` natively.

The `ask_question` SSE event opens the
  `AskQuestionSheet` stepper; since the pending payload isn't in the jsonl, a PreToolUse hook
  (`askq_capture.py`, installed idempotently by `hook_installer.py`) captures it into a sidecar. Verified
  live: use AskUserQuestion freely, it shows as the stepper. Numbered plain text is only a fallback for a
  session where that capture hook isn't installed. Raw TUI option pickers (not the tool) surface separately
  via `OptionButtons` (selection sent by `terminal_input.py`), so free composer text does not answer a picker.

## Vite HMR servindo componente VAZIO (stub de ~800 bytes).

Medido 2× em 2026-08-04 (vite 8.1.0 +
  vite-plugin-svelte 7.1.2 + svelte 5.56.4): depois de editar um `.svelte` com a página aberta, o dev
  server passa a servir o módulo transformado como um stub sem template (`function X(...) { ...; return
  $.pop(...) }` e mais nada) — o componente monta ZERO nós, SEM erro no console e SEM overlay do Vite.
  Sintoma na UI: a tela/componente some (ex: o chat inteiro vira papel de parede; cliques em cards não
  fazem nada porque a rota nunca monta). O `svelte-check` passa — o arquivo está bom, quem corrompeu é o
  cache de transform do dev server, e ele vale pra TODOS os clientes (não é por-browser). Diagnóstico:
  `fetch('/src/<modulo>')` na página — stub tem <1KB e não contém o markup. Remédio: `systemctl --user
  restart hangar-frontend.service` + reload ignorando cache. Verificação pós-edição de front
  SEMPRE inclui abrir a tela afetada e conferir que ela montou (não só o `check`/`vitest`).

## Markdown NUNCA aparece cru.

Todo conteúdo `.md` exibido no app passa por `lib/markdown.ts`
  (`renderMarkdown`) com tipografia própria — contrato do par (`PairSheet`), prompt/transcript de
  subagente (`ActivitySheet`), plano, README, qualquer arquivo lido do disco. Um `<pre>` com
  `**Tarefa:**` e `##` à mostra é sempre bug, não estilo. Vale também pro que vem de fora do
  transcript: se o texto é markdown, renderize.

## CSS animations.

Shared tokens/keyframes live in `app.css` (`--ease-out`, `--spring`, …); a global
  `prefers-reduced-motion` rule neutralizes loops, so new keyframes don't each need their own guard.
  **Animação de `transform` NUNCA em `<svg>`, `<g>` ou `<path>` — só em elemento HTML** (medido
  05/09/2026, `icons/HangarWorking.svelte`, Chrome 150 no Electron 43). O indicador de "trabalhando"
  girava `<path>`s dentro do SVG: o Chromium não compõe isso na GPU, e cada quadro refazia style +
  layout + paint da PÁGINA INTEIRA — 144 layouts e 576 paints em 3 s numa página com 3 sessões
  trabalhando. Custo real: os dois renderers visíveis do app desktop a ~96% de CPU cada e o
  gpu-process a 139%, por horas, com o JS ocioso (o profiler mostrava 85% em `(program)`). Pausar só
  essas animações via CDP levou os renderers a 0–11%. Três armadilhas no conserto, todas medidas:
  (1) mover a animação pra RAIZ do `<svg>` tirou layout e paint, mas o compositor ainda recusou
  (`compositeFailed=1024`, `kTransformRelatedPropertyCannotBeAcceleratedOnTarget`) — num Chrome
  headless avulso a mesma raiz compunha, dentro do app não; quem compõe de verdade é um `<span>` em
  volta do svg; (2) a propriedade `rotate` (individual, usada pra compor com `transform` no mesmo
  elemento) também não compõe — compor é aninhar spans, um por transformação; (3) nome de
  `@keyframes` passado por `var()` a partir do markup não recebe o escopo do Svelte (só o nome
  escrito na folha é reescrito) — a espiral final ficou meses sem rodar por isso, calada; escolher
  por `:nth-child` no CSS. Diagnóstico reutilizável: CDP na 9223 com `Tracing`
  (`disabled-by-default-devtools.timeline`) contando `Layout`/`Paint`/`UpdateLayoutTree` por 3 s —
  composto é ~3 eventos, não-composto é um por quadro; e `blink.animations` traz o
  `compositeFailed` de cada animação ao (re)iniciar. Depois do conserto: 3 eventos em 3 s e os
  renderers a ~9%.

## Real terminal in the desktop footer

**Who owns the PTY.** Every panel is a Rust PTY, Windows included
(`crates/hangar-server/src/term/`), and the front door is the Rust too on every port: owner,
share guest, guest with login and owner via Connect, with every handshake refusal answered there.
One panel per session across ALL ports lives in the Rust `Terms`; the 409 asks it (`Terms::is_active`),
and `terminal_panel` comes from `/api/config`. The Python engines described below no longer exist;
the text stays as the history of the rules.

(`app/termsock.py` + `components/TerminalPanel.svelte`,
  plus `tmux.new_hidden_shell` and the native-terminal launcher in `api.py`): one PTY per WebSocket
  running `tmux attach`, consumed by xterm.js. The backend interprets **nothing** here — no ANSI, no
  state, no scraping; it's a pipe, same choice as `adapters/codex`. Seven invariants, all measured
  on this machine (tmux 3.7b) while replacing the old `capture-pane` mirror:
  - **A tmux target needs the colon, and it fails DIFFERENTLY per command.** `={name}` is exact
    session match; `={name}:` is exact session, active window. Without the `:`, `list-panes -s -t =0`
    for a numeric name with no such session returns rc=0 **and the panes of the attached session**
    (a numeric name reads as a *window index*), `display -p '#{window_width}'` comes back **empty**,
    and `set-option -t "=alvo"` answers **"no such session" with the session alive**. `has-session`
    is the deliberate exception (it resolves sessions only, never a pane/window). Rule: every
    pane/window/option target carries `=` **and** `:`; the same operation never gets two spellings
    (the native-terminal `attach` was aligned to the termsock one in the final review).
  - **`attach` targets the SESSION, never the pane.** `attach -t %N` moves the active window/pane
    for **every** client attached to that session — opening the browser panel would drag the owner's
    native `tmux attach` to the agent's pane. `_pane_target` (send-keys/capture-pane) is the opposite
    case on purpose.
  - **One panel per session** (`termsock._ativos`, keyed by name). Two clients with
    `window-size=latest` fight over the size on every frame; the second connection tears the first
    down and the first one's socket is **closed** (a silently frozen terminal is worse than a
    visible disconnect).
  - **xterm's theme takes `rgba(0, 0, 0, 0)`, never the string `'transparent'`** — xterm 6.0.0's
    color parser only matches hex/`rgb()`/`rgba()`, the keyword throws inside `ThemeService`, which
    **swallows** it and falls back to opaque `#000000` over the panel's `--surface-inset`. Nothing
    in the console; you just lose the wallpaper behind a black rectangle.
  - **The hidden shell is a tmux user option (`@cp_hidden`), not a name convention.** The `+` tab
    creates a SEPARATE session `term-<name>` so the panel and the user's native terminal stop
    fighting over which window is in front; it is filtered out of the three views by the **mark**,
    read straight from tmux (`is_hidden`), because "missing from `registry.list()`" also happens to
    a real Codex session of the same name. The mark rides the shared `list-panes -a -F` as a 6th
    field, and that parse is **defensive** (5 fields or more): a multiplexer that doesn't
    interpolate a user option must cost you the *mark*, never the whole session list, which feeds
    the three views, `list_with_state`, `_pane_info` and `_cwd_has_siblings`. Only the psmux probe
    (`scripts/test-psmux.py`, section 4b) can tell you the command is *refused*, which no parse
    survives — keep it in sync with the format.
  - **`term-<name>` is keyed by NAME, so the name has to be kept in sync by hand.** Two different
    paths, don't mix them up:
    - *Orphan from another repo* — the shell outlives an agent session killed outside the app, and a
      later session that reuses the name would reattach the OLD repo's shell under the new label: a
      command typed in the wrong directory. `new_hidden_shell` compares `#{session_path}` (the birth
      directory — measured that a `cd` inside the pane moves `pane_current_path` and **not** this
      one) and kills+recreates on divergence. If that kill **fails**, it returns `None` (→ 500)
      instead of handing back the old-directory shell.
    - *Rename* — `registry.rename` **renames** `term-<old>` → `term-<new>`. A rename touches neither
      the cwd nor what is running in the pane, so there is no wrong-directory risk here; killing
      would silently take down whatever was running in the Shell tab (a `npm run dev`) with nothing
      but a `_log.debug`. The kill is only the **fallback** for when `term-<new>` is already taken —
      leaving the old one alive brings back the orphan this exists to prevent. Both paths gate on
      the `@cp_hidden` mark (`is_hidden`, exact `={name}:` target), so a third party's `term-<name>`
      is never renamed or killed.
  - **POSIX-only imports (`pty`, `fcntl`, `termios`) live INSIDE the functions.** `termsock` is
    imported by the 409 guard that also runs on Windows; a top-level `import fcntl` there is a
    `ModuleNotFoundError` that breaks a feature which works today. The rule is symmetric now that
    there are two engines: `asyncio.windows_utils` (which pulls `_winapi`/`msvcrt`) is imported
    inside `_pipe_handle` for the same reason, and `app/conpty.py` guards its `ctypes.wintypes`
    import on `sys.platform` — `wintypes` does not import at all on Linux. A gate that turns the
    *panel* off never protects an import — or a format string — on a shared path.
  - **The panel runs on Windows too, and it is TWO ENGINES, not one** (`app/conpty.py` +
    `termsock._motor_windows`, 22/08/2026). `terminal_panel` in `/api/config` is
    `termsock.painel_disponivel()` — a **capability** ("can a panel open here?"), never
    `os.name == "posix"`, which is what it used to say. POSIX is `pty.fork()` + `add_reader`;
    Windows is a ConPTY via ctypes whose pipes are fed to the Proactor's
    `connect_read_pipe`/`connect_write_pipe` — no thread, no queue, because
    `pause_reading()`/`resume_reading()` on `_ProactorReadPipeTransport` is a one-for-one
    replacement for `remove_reader`/`add_reader`. The shared front door (auth, Origin, session
    exists, cols/rows clamp) stays in ONE place; only the engine forks. Four things measured that
    bite whoever touches this:
    (1) **`STARTF_USESTDHANDLES` with all three handles NULL is mandatory** — without it
    `CreateProcess` propagates the *parent's* std handles, so in a service (stdout → log file) the
    child writes to the log and the pseudoconsole renders a **blank screen**, while `mode con`
    inside the child already reports the right size. Clearing `HANDLE_FLAG_INHERIT` does **not**
    fix it. Microsoft's own sample omits the flag and "works" only because its parent is a console
    app whose std handles are already console handles;
    (2) the ConPTY **input** pipe needs `duplex=True` — `_ProactorWritePipeTransport` fires a
    16-byte `ReadFile` on the write end just to detect closure, and `GENERIC_WRITE` alone returns
    WinError 5;
    (3) kill the child **before** `ClosePseudoConsole` (it can hang, microsoft/terminal#17716) —
    which is also the only safe teardown psmux allows;
    (4) there is **no size-restore step** on Windows, deliberately: psmux's window size follows
    whichever client is attached (the next client at 80x24 makes it 80x23 by itself), and
    `resize-window`/`setw window-size latest` both return rc=0 and do nothing there.
    `pywinpty` was tried and **removed**: it ships its own `conpty.dll`/`OpenConsole.exe` instead
    of using the system ConPTY, so it exposes no handle for asyncio; it also returns `str` from
    `read()` and opens a **listening** socket per session.
  While the panel is attached the window is at ITS size (~120x20), so anything that counts lines in
  the pane (option picker, AskUserQuestion stepper, `model_picker`) would read a truncated screen:
  `/select`, `/answer` and friends answer **409**, and the phone UI must **show that text** — the
  refusal explains the way out ("close the panel"), and a `catch` that only logs turns a tap into
  nothing at all.

## O mesmo terminal no CELULAR

(`components/TerminalMobile.svelte`, aberto pelo botão Terminal do
  `Chat` quando `desktop` é falso): mesmo PTY, mesmo socket, mesma montagem do xterm — o que é
  compartilhado mora em `lib/xterm.ts` (`novoTerminal`/`temaDe`, onde vivem o fundo
  `rgba(0, 0, 0, 0)` e a fonte lida por `getComputedStyle`), e não em uma segunda cópia. O
  `TerminalMirror` (capture-pane a cada 450ms, texto cru) **continua existindo**: é o caminho quando
  `somente_leitura.terminal_panel` é falso — hoje isso não é mais "Windows", que ganhou motor de
  ConPTY em 22/08/2026, e sim qualquer máquina sem motor nenhum —, e o Chat escolhe pela config do
  servidor — otimista em `true` enquanto ela não chega, senão o primeiro toque cairia no espelho por
  causa de um fetch em voo. Três decisões medidas em 21/08/2026:
  - **A entrada são BYTES CRUS, não os nomes de tecla do `/term-input`.** Do outro lado está o
    `tmux attach`, que parseia a entrada como um terminal de verdade e reemite pro programa no modo
    que ELE espera (inclusive cursor-keys em modo aplicação): `\x1b[A` é exatamente o que a seta
    física manda. Texto e Enter saem no MESMO `send` (`valor + '\r'`) — dois envios abrem janela pra
    a TUI processar a linha antes do texto inteiro chegar.
  - **A fonte é o controle de COLUNAS, não só de legibilidade**, porque o tmux redimensiona a janela
    pro tamanho deste cliente enquanto ele estiver anexado (medido: 68x53 com o celular aberto,
    200x50 de volta ao fechar). Por isso trocar a fonte **não** remonta o terminal: muda
    `options.fontSize`, refaz o `fit()` e manda `resize` — remontar fecharia o socket e repintaria a
    TUI a cada toque em A+.
  - **O `Origin` do WebSocket precisa ser declarado quando o front vem de OUTRA máquina**
    (`CP_TERM_ORIGINS`, csv). O PWA carregado da VPS manda a Origin da VPS, que não é mesma-origem,
    não é a `public_url` e não está no `peers.json` — o handshake voltava **403** e a tela dizia só
    "desconectado". Vazio (o default) **não** pode virar "aceita qualquer um": o handshake também
    autentica pelo cookie `cp_token`, então origem arbitrária seria qualquer site abrindo um
    terminal na máquina. Desde 17/10/2026 isso vale só para o login de convidado: o dono com
    `?token=` não confere Origin (plataforma.md, "WebSocket do dono com token não confere Origin").

## Fechar `x` e criar outra `x`: a chave do Chat e a marca de exclusão eram só o NOME

(10/09/2026).
No desktop o `Chat` remonta por `{#key serverId::nome}`; com o mesmo nome a chave não muda, o
componente da morta segue montado com a conversa antiga e estado `dead` (sem reconectar), e o que
o usuário via era a conversa do Claude enquanto o Codex de mesmo nome subia — o backend serviu o
transcript certo em todas as aberturas do dia (medido no log). Hoje `sessionsStore.epoca()` sobe
quando um nome some dos `slots` e volta (`epocasDeRecriacao`, no core), e as duas `{#key}` do
`DesktopShell` a incluem. Segundo furo do mesmo nome: `markDeleting` escondia `serverId::nome` até
a lista vir SEM ele; recriada antes disso, a nova ficava escondida pra sempre (a varredura via um
`x` na lista e mantinha a marca). A marca agora guarda o `jsonl` da excluída, e `sweepHidden` só a
mantém pra sessão com o mesmo nome E mesmo jsonl. Vale nas duas interfaces (store do front e
`mobile/src/stores/sessions.ts`). O cache de cauda do chat (`chat-cauda`, TanStack) já era por
jsonl e não entrou nisso. Não reproduzido de ponta a ponta pelo navegador embutido: o item
"Fechar" do menu de contexto não aceitou o clique sintético.

## Aba ativa do navegador embutido é UMA só, compartilhada entre painel e CLI

(14/09/2026).
O navegador da sessão ganhou abas (até 8). A alternativa era cada lado ter o seu foco — a pessoa
numa aba, o agente noutra —, e ela quebra o que o preview existe pra fazer: o print que o agente
lê deixaria de ser a tela que a pessoa está olhando, e "vê como ficou" viraria duas telas
diferentes discutindo a mesma. Então a ativa é única: clicar numa aba no painel muda onde os
próximos comandos do CLI caem. Para o caso legítimo de mexer numa página sem tirar a outra da
frente existe `--aba <id>`, que age na aba escondida sem trocar a ativa — o print dela custa 2-3 s
a mais, porque o Electron precisa render a view que não está composta na tela.

O sidecar `~/.hangar/nav/<chave>.json` é **aditivo** pelo mesmo motivo prático: `url` e `targetId`
no topo continuam sendo os da aba ativa, e `ativa`/`abas` entram ao lado. Três leitores dependem do
topo — `backend/app/navsock.py` (espelho do celular e teclado remoto, que resolve a sessão por
`sc.get("targetId")`), `backend/app/navshell.py` e o `GET /api/sessions/{name}/navegador` que o
front usa pra saber se a sessão tem navegador. Mover qualquer um desses campos para dentro de
`abas` quebraria os três de uma vez, e a suíte do backend passando **sem mudança** é a prova de que
não quebrou.

## O clique do preview some depois que a aba escondida navega

18/09/2026, Linux/Hyprland, painel fora da tela, página local escrita para o caso. Com um ouvinte
de clique em fase de captura no `document`, o gatilho é **navegação de documento**, e não a página
nem a geometria:

- `open clinica.html` do zero, `click @e9` repetido → **15 de 15 entregues**.
- `eval 'location.reload()'` e repetir o mesmo `click` → **0 de 8**, sempre respondendo `ok`.

No estado quebrado, descartados por medição: **coordenada e elemento coberto** (`innerWidth` 1280,
`innerHeight` 800, `scrollY` 0, `getBoundingClientRect` certo e `document.elementFromPoint` no
centro calculado devolvendo o próprio botão); **página congelada** (um `setInterval` seguia
contando); **canal** (`Input.dispatchMouseEvent` por CDP cru em
`ws://127.0.0.1:9223/devtools/page/<id>`, nas mesmas coordenadas, entregou **zero** eventos — o que
desmente a leitura anterior, de que o CDP externo entregava e o `webContents.debugger` não).

O que sobra é o **quadro**. No mesmo estado:

- `press a` → keydown **não** chega; `hover @e9` → mousemove **chega**. Só o evento discreto morre.
- `Runtime.evaluate` esperando dois `requestAnimationFrame` **pendura**. Não há quadro sendo
  produzido — o view escondido não compõe, e depois de navegar não volta a compor sozinho.
- `Page.captureScreenshot` (o `shot`) devolve clique e tecla na hora.
- `Emulation.setDeviceMetricsOverride` com o **mesmo** 1280×800 não muda nada; com **1280×801**,
  devolve. É a mudança de medida — surface nova — que reancora, não a reemissão do comando.

Daí a forma do conserto, em `shell/preview_ctl.cjs`: o gancho `aoNavegar` reaplicava a emulação com
a medida idêntica, que é justo a que não reancora; agora ele pede `medir()` com a altura vizinha
antes da real, e só ali (`definirOculto` e `layout` já trocam a medida por conta própria). E o
`click`/`press` deixou de responder `ok` sem conferir: arma um ouvinte em captura antes de
disparar, lê o marcador depois, reancora e tenta **uma** vez, e só então responde `erro:`. Marcador
sumido conta como entregue — é documento novo, ou seja o evento navegou a página.

**A sonda do clique escuta `pointerdown` E `mousedown`, nessa ordem, e não só o segundo.** Um
`preventDefault()` no `pointerdown` SUPRIME o `mousedown` de compatibilidade, e é exatamente o que
todo combobox do Radix faz. Com a sonda só em `mousedown`, um clique que CHEGOU era lido como não
entregue, e a retentativa disparava um segundo `pointerdown` que alternava o componente de volta ao
estado inicial — resposta `erro:` numa tela que não mudou, a mesma classe de falha que a sonda veio
eliminar. Medido numa página feita para o caso, com contador por tipo em captura: um `click` dava
`pointerdown: 2`, `pointerup: 2`, `click: 2`, **`mousedown` ausente**, `aria-expanded` de volta em
`false`. O `pointerdown` a página não consegue suprimir; por isso ele é o primeiro da lista.

**Por que parecia depender da página:** não dependia. `open` numa aba que já existe é `loadURL`, ou
seja navegação. Abrindo `fluxo.html` e depois `clinica.html` na mesma aba, quem falha é a segunda;
invertendo a ordem, falha a outra. O mesmo no site real: o primeiro clique num link da barra
lateral navega, e da navegação em diante nada mais chega — a URL parece presa.

**Antes de concluir que uma página não reage, confirme com um ouvinte em captura**
(`document.addEventListener('click', …, true)`) que o evento chega. Um teste inteiro já foi
conduzido sobre cliques que nunca chegaram.

Não bate com [a entrada do Windows](windows.md#o-navegador-embutido-funciona-no-windows--com-a-sessão-gráfica-ativa),
que mediu a janela **ocluída**: lá a sessão gráfica é que não existe; aqui a aba tem sessão e só
não tem quadro.

## Navegar uma aba CONGELADA derruba a sessão do depurador

18/09/2026. `a aba escondida nao descongelou; tente de novo` é o `economia()` do `preview_ctl`
falhando, e o `shell.log` diz por quê: `[nav] aba nao foi para active: Not attached to an active
page`, quatro vezes (o laço de retentativa). Depois disso todo verbo é recusado até `close` +
`open`, e o alvo na 9223 fica com `url: ""`.

A causa é o **congelamento**. A aba escondida e ociosa vai para `frozen`, e navegar um documento
congelado o descarta junto com o `DevToolsAgentHost` — o `webContents.debugger` fica sem página.
Medido, com o mesmo par de páginas e o mesmo `open` numa aba que já existe:

- navegações emendadas, sem ociosidade entre elas: **0 falhas em 16** (a aba nem chega a congelar);
- com 6 s de ociosidade antes de cada `open`: **6 falhas em 16**.

Por isso o `preview_ctl` ganhou a janela `navegando(true/false)`: enquanto há carga em voo, a aba
escondida fica acordada, custe o que custar em GPU — é segundo, não minuto. O `main` abre a janela
**antes** do `loadURL` que ele mesmo dispara (aí a aba está congelada desde o último verbo, e o
`did-start-loading` chegaria tarde) e a fecha no `did-stop-loading`, que também cobre a navegação
que um clique causou.

No mesmo caminho havia um segundo jeito de emular em cima da troca de página: `hangar:nav-open`
chamava `trocarAba` → `avisarOculto` → `definirOculto` → `setDeviceMetricsOverride` logo depois do
`loadURL`, e o guarda só recusava `about:blank`/URL vazia — logo depois do `loadURL` o `getURL()`
ainda devolve a URL **antiga**. O guarda agora conta navegação em voo (`isLoadingMainFrame()`) e
espera `did-stop-loading`; `did-finish-load` não serve porque carga que **falha** não o emite, e a
aba escondida ficaria sem medida nenhuma.

## Arrastar sessão sobre sessão pra formar o grupo de trabalho (18/09/2026)

Gesto nas quatro superfícies — Sidebar, Board, Canvas, lista do celular —, regra pura em
`packages/core/src/pairDrop.ts` (`canPair`/`canLeave`), estado compartilhado em
`frontend/src/lib/arrastarGrupo.svelte.ts` e um único `GrupoDropDialog.svelte` montado no
`App.svelte`.

- **Soltar não pareia direto: abre diálogo de confirmação.** `join_group` (`backend/app/pair.py`)
  funde os grupos INTEIROS dos dois lados — não só origem e alvo, os pares de cada um também — e
  escreve o texto do protocolo na conversa de cada membro resultante; não existe desfazer. Sair do
  grupo confirma pelo mesmo motivo: o backend avisa quem saiu e quem ficou (`api.py:4138`). Por
  isso o `GrupoDropDialog` lista todos os afetados, não só os dois nomes arrastados — a lista é a
  união de `origemSessao`/`alvoSessao` com o `pair_peers` de cada um (`afetados`,
  `GrupoDropDialog.svelte`), relida do `sessionsStore` a cada render em vez do objeto capturado no
  clique: um SSE que mude o grupo (ou mate a sessão) enquanto o diálogo está aberto não pode
  confirmar dado velho.
- **No Canvas o alvo válido é só a faixa de cabeçalho do card (`HEADER_HIT_H = 34`, em
  `canvasLayout.ts`), não o corpo inteiro.** Lá arrastar já significa MOVER o tile e tiles se
  sobrepõem livremente — sobrepor corpos continua sendo só mover, senão qualquer reorganização
  visual dispararia um pedido de parear. O hit-test (`findDropTarget`) varre cards e depois grupos
  recolhidos na ordem INVERSA da lista recebida, que é a ordem de renderização: sem inverter, dois
  cabeçalhos sobrepostos pareavam sempre com o card desenhado primeiro (o de BAIXO na tela), nunca
  o que a pessoa está vendo por cima.
- **No celular o arrasto sai de uma alça na trilha do swipe** (`SessionCard.svelte`), porque os
  outros três gestos já estão ocupados: toque longo abre o menu de ações, swipe horizontal abre a
  trilha, arrasto vertical é a rolagem da lista — não sobrava um gesto livre pra "arrastar a
  linha". Duas rodadas de correção depois de escrito (`21b6bf3e`): o hit-test caindo sobre a
  própria origem (dedo ainda dentro da trilha recém-aberta) tem que virar "sem alvo" em vez de
  piscar como recusado antes de qualquer movimento real; e o cabeçalho de um cluster de pareamento
  precisa resolver pra um membro representante (1º da lista), senão soltar ali caía no "fundo" da
  lista e pedia SAÍDA do grupo da origem — nada a ver com o que a pessoa mirou.
- **Limite aceito: em tablet na largura desktop (iPad com a `Sidebar`) o arrasto HTML5 não responde
  ao toque, e não haverá gesto ali** — o caminho é o `PairSheet`. Esse mesmo `PairSheet` é também a
  alternativa SEM arrasto exigida pela WCAG 2.2 SC 2.5.7 (todo atalho de arrastar precisa de um
  caminho equivalente por clique/toque simples): o arrasto é atalho, nunca o único jeito de parear
  ou sair de um grupo.
- **Cross-server não entra pelo arrasto.** `canPair` recusa com `cross_server` quando origem ou
  alvo já tem algum `pair_peers` com `::` (peer remoto) — o backend recusaria a mesma combinação
  com `400 erro_pareamento_mistura_cross` (`pair.py:169`), então o front nem deixa tentar. Parear
  entre máquinas continua só pelo `PairSheet`/`hangar-send`.

## A aba que NASCE com a sessão fora da tela vem 0×0

17/09/2026. A skill promete que a página escondida é medida em 1280×800, e o desenho entrega isso:
`definirOculto(true)` liga `VIEWPORT_OCULTO` em `shell/preview_ctl.cjs`, e o `nav-hide` do
`main.cjs` chama isso quando o view sai da tela. O que falha é o estado INICIAL. Em
`shell/main.cjs:688` (e `:813`):

```js
const escondida = oculto ?? (anterior ? !anterior.view.getVisible() : false);
```

Sem `oculto` explícito e **sem aba anterior** — o caso de um navegador nascendo do zero para uma
sessão que não está na tela — o padrão é `false`. O controlador nunca recebe `definirOculto(true)`,
não liga a emulação, cai no `clearDeviceMetricsOverride` e o agente lê uma página de 0×0: sem
layout, `snapshot` e `shot` de uma tela sem dimensão.

**Saída enquanto não for consertado:** `hangar-preview layout 1280 800` (modo custom, que aplica
`setDeviceMetricsOverride` direto). `layout desktop` NÃO serve — ele cai no ramo que limpa a
emulação e devolve o tamanho real, que é zero. Confira com `eval 'innerWidth'` antes de concluir
que a página está vazia.

## Print do Ardia é reenviado (21/12/2026)

Com o Ardia Beta ligado (0.2.52, Chromium 159), o `shot` do navegador da sessão falhava com "não produziu quadro"
depois de 15 s, em cerca de metade dos prints de uma página parada. O `Page.captureScreenshot` fica sem resposta uma
vez sim, outra não, até com uma página vazia; `chrome-headless-shell` 157 e Google Chrome 159, com as mesmas opções de
abertura e a mesma sequência de comandos, não falharam. A página criada no perfil padrão nasce `hidden` no Ardia e
`visible` nos outros dois, e `Page.bringToFront` não muda isso. Está relatado em ardia-browser/ardia#8219, ainda
aberto, e a 0.2.53-nightly.3 falha igual.

Um segundo pedido solta o primeiro. Reenviando, 120 prints em quatro rodadas não falharam nem trouxeram imagem velha,
com mediana de 0,28 s e pior caso de 2 s. O intervalo que dobra dá o mesmo tempo que o fixo de 250 ms com menos pedidos
no pior caso (3 contra 7).

O que não resolveu: nenhuma das opções de abertura testadas (GPU, oclusão, vsync, `--headless=new`, tirar a
`--disable-background-networking`), criar o alvo sem `newWindow`, com `focus` ou com `background: false`, ativar o
alvo, minimizar e restaurar. Página em contexto próprio
(`Target.createBrowserContext`) nasce visível e não falha, mas fica sem os logins do perfil. Quando o Ardia corrigir, o
reenvio deixa de disparar sozinho, porque a resposta chega antes dos 250 ms.

O `native.log` diz o motor do painel e a versão a cada Chromium que sobe, e cada print que passa do prazo entra nele como
`verb_stuck verb=shot`.

## Navegador embutido com janela estreita

22/09/2026. Em uma janela Electron de 758×366 com outra conversa aberta, `hangar-preview open`
registrava o pedido de uma sessão Codex sem terminal, mas nenhum navegador nascia. A identidade
estava correta: abaixo de 820px o `DesktopShell` não montava, e o chat sozinho não mantinha o SSE
da lista que entrega os pedidos `nav`. O `App` agora retém o `sessionsStore` enquanto a ponte nativa
existe e o login/sync permite entrar. O contador existente compartilha a conexão com as telas.
Conferido no mesmo app e largura: o pedido passou a criar o navegador de uma sessão fora da tela.

## Pares entre servidores e nomes compridos na lista

22/09/2026. `jefferson-2` no notebook e `setup-vm` no Delphi-02 apareciam em dois grupos de um
membro: cada ponta tem seu próprio `pair_gid`, e a lista separava servidores antes de agrupar.
Pares remotos recíprocos agora são reunidos antes da divisão por servidor/projeto. A identidade
vem de `/api/peers/identificador`, consultado uma vez após um quadro válido com par remoto;
nome ou rótulo do servidor não basta. Os IDs originais continuam nas ações e no arrasto.

O grupo mostra a origem de cada sessão. Títulos compridos quebram linha dentro da largura da
barra. Na prova real, o par apareceu uma vez com contador 2, sem exceder a largura do cabeçalho.
Os servidores offline ficam em um resumo recolhido; expandi-lo não dispara consultas.

## Dois clientes desktop: o PWA no Electron e o app nativo em Rust (27/09/2026)

Registro histórico: a exigência de paridade abaixo foi substituída pela decisão
[Desktop no Rust; web para PWA/mobile](#desktop-no-rust-web-para-pwamobile).

Com o app nativo (`desktop-native/`, Rust/GPUI) publicado na release `native-latest`, o desktop
passou a ter dois clientes do mesmo backend: o front web (`frontend/`), que o Electron de `shell/`
carrega, e o nativo. Toda mudança agora tem dois lugares para entrar, e sem regra os dois se
afastam calados: o nativo não importa `packages/core`, então nada do que vai para o core chega
nele sozinho.

- **O que os dois compartilham**: a API do backend e os textos de `messages/*.json` (o nativo lê
  os dois arquivos em `desktop-native/src/i18n.rs`, com as chaves próprias no prefixo `native_`).
  Lógica que puder morar no backend serve os dois clientes de uma vez; lógica no `core` serve só
  o web e o celular.
- **Mudança de tela ou comportamento na visão desktop do `frontend/` entra também no nativo no
  mesmo trabalho.** Se não der, vira uma linha `pendente` com o motivo em
  `desktop-native/docs/chat-parity.md`. Vale no sentido inverso: o que nascer no nativo entra no
  web ou fica registrado ali.
- **Diferença deliberada** entre os dois também vai para `chat-parity.md`, com o motivo, para
  não ser "corrigida" depois como se fosse descuido.

### Feito (28/09/2026): o nativo virou o padrão

Decisão do usuário, depois dos testes de uso do dia. `install.sh`/`install.ps1` chamam
`scripts/install-native.sh`/`.ps1`, que escolhem o pacote pela máquina (Linux x64, macOS Apple
Silicon, Windows x64), conferem o sha256 do `native-latest.json`, instalam o app com o atalho
"Hangar", gravam a conexão inicial com o token (só se o app ainda não tiver uma) e deixam a marca
`~/.hangar/native/release.json`. Máquina sem build na release fica com o Electron. O Electron
continua instalado como "Hangar (Electron)": o navegador embutido do `hangar-preview` mora nele.
As máquinas já instaladas recebem a troca pelo passo `2026-09-28-app-nativo-padrao`. As linhas
`pendente` de `chat-parity.md` seguem abertas; o usuário aceitou trocar com elas.

### Feito (01/10/2026): o Electron saiu do instalador

Pedido do usuário: o nativo passa a ser o único app de desktop baixado. `install.sh`/`install.ps1`
não rodam mais o `npm ci` do `shell/`, não gravam o lançador `hangar.desktop` nem os atalhos
"Hangar (Electron)", e o fim da instalação abre o nativo ou, sem ele, o navegador. Instalação
existente mantém o Electron que já tinha (o botão Atualizar não roda o instalador). No Linux o
navegador embutido com tela remota e abas do `hangar-preview` só existia no Electron, então
instalação nova no Linux ficou sem ele até o nativo do Linux passar a atendê-lo (entrada de
02/10/2026 sobre o Chromium sem janela).

O plano original da troca, mantido como registro:

- `shell/hangar.desktop`: `Name=Hangar (Electron)`. O `install.sh` (linha que grava
  `$APPS_DIR/hangar.desktop`) regrava o lançador a partir desse arquivo, então editar só o
  lançador instalado volta atrás na próxima instalação.
- `install.sh`/`install.ps1`: baixar o nativo da `native-latest`, conferir o `.sha256` e registrar
  o lançador "Hangar" dele (`StartupWMClass=com.hangar.native`, o `app_id` de
  `desktop-native/src/main.rs`).
- `desktop-native/README.md` e `docs/USAGE.md`: trocar "não substitui o Electron" pela instrução
  nova.
- Antes: fechar ou aceitar por escrito as linhas `pendente` de `chat-parity.md` e os módulos
  listados ali como fora do nativo (terminal, navegador, Git completo, voz, Board/Canvas).

## A web fica com o que já tem (30/10/2026)

30/10/2026. Jefferson decidiu que o PWA não recebe mais recurso novo: "mantém só o que ele já tem".
Isso amplia a decisão de 30/09 abaixo, que ainda mandava recursos de celular para a web. Agora
desktop vai ao nativo e celular ao app Expo, e `frontend/` só recebe conserto do que já existe.

Primeiro caso: o login do Claude pelo navegador escolhido chegou a ser escrito no PWA e foi retirado.
Ele entrou só no nativo, e o PWA e o Expo continuam no fluxo de copiar o código.

## Desktop no Rust; web para PWA/mobile

30/09/2026. Jefferson definiu a descontinuação gradual do Electron/desktop web.
Toda alteração voltada ao desktop passa a ser feita no cliente Rust (`desktop-native/`).
A web (`frontend/`) continua recebendo o que precisa funcionar no celular, pelo navegador
ou como PWA, sem exigir tela, layout ou implementação equivalente para desktop web.
O aplicativo móvel Expo (`mobile/`) continua com seu escopo próprio.

Isso substitui a obrigação de alterar `Sidebar` e `SessionList` juntas e a paridade
bidirecional entre desktop web e Rust. Pendências de implementação no desktop web em
`desktop-native/docs/chat-parity.md` passam a ser histórico, não exigência para concluir
trabalhos. Recursos móveis continuam sendo implementados nos clientes móveis pertinentes.

O pedido muda a direção do desenvolvimento; não remove o Electron nem telas existentes.
Código compartilhado deve preservar os usos atuais. API e textos seguem compartilhados
com o Rust; `packages/core` continua servindo web e Expo. Dependências ainda atendidas pelo
Electron permanecem até substituição ou remoção explicitamente autorizada.

## Navegador do app nativo: CDP dentro do processo no Windows (29/09/2026)

29/09/2026. No Windows o app nativo (`desktop-native/`) atende o `hangar-preview` e as tools MCP de
navegador sem o Electron. Cada sessão tem o seu WebView2, e o app o dirige por CDP dentro do
próprio processo, **sem porta de depuração**. O servidor local `/cmd` segue o mesmo contrato do
shell Electron (`~/.hangar/nav/_srv.json`); o sidecar grava o `pid`, o `hangar-preview list`
confere o navegador nativo por esse pid, e o `navshell._chave` do backend acha o sidecar sem
`targetId` de CDP.

- **Nativo e Electron abertos juntos disputam o `_srv.json`, e vale o último que subiu.**
- **Sem abas** até 01/12/2026: `tab ...` e `--aba` respondiam `erro: o app nativo ainda nao tem
  abas: e um navegador por sessao`. Hoje o nativo tem até 8 abas, com o contrato do Electron
  (entrada "Navegador do nativo com abas e downloads (01/12/2026)").
- **`open` só é atendido com o servidor ativo do app nesta máquina por loopback**
  (`127.0.0.1`/`localhost`). Com outra máquina ativa ele não faz nada, e a marca do pedido
  pendente espera o prazo dela.
- **`open` com a sessão na tela cria o navegador, mas não abre a aba Navegador sozinho** (o
  Electron monta o painel). Linha `pendente` em `desktop-native/docs/chat-parity.md`.
- **A tela remota do navegador no celular** (`backend/app/navsock.py`) ficou só no Electron até
  02/10/2026; hoje o nativo a atende pelo repasse `/cdp` (entrada abaixo).
- **macOS não muda**: um navegador por janela, sem controle pelo CLI. O Linux passou a ter o
  mesmo arranjo do Windows em 02/10/2026, sobre um Chromium sem janela (entrada abaixo).

Medição (29/09/2026, build debug, app rodando como Administrator, DevTools desligado):

- **Navegador na tela:** viewport do tamanho do painel (1045×838); `click` chega com
  `isTrusted=true`; `fill` com acento ("ação") ok; `press` ok; `shot` ~0,3 s; `layout mobile`
  390×844 ok; `tema escuro` ok; dois comandos simultâneos entram em fila; console capturado; as
  tools MCP (navshell) leem url e snapshot.
- **Navegador escondido:** com `set_visible(false)` o Chromium parava de compor quadros —
  `click`/`fill`/`press` não chegavam e o `shot` estourava 15 s. Regra: navegador escondido fica
  visível para o Windows, estacionado fora da área do app (x=-3000 lógico, 1280×800). Medido
  depois: `visibilityState=visible`, `click` com `isTrusted=true`, `shot` ~220–240 ms. Custo: cada
  navegador escondido continua desenhando.
- **Foco:** `Engine::focus(true)` passa o foco do teclado à página (WebView2 `MoveFocus`); sem
  isso, digitar logo após o Enter na barra de endereço não chegava à página.
- **App fechado:** `list` mostra MORTO e os verbos respondem "fora do ar"; ao reabrir, sidecars de
  outro pid são apagados.
- **Atalho `hangar-preview.cmd` + PowerShell 5.1** estragam aspas e `||` em `eval` (anterior a
  este trabalho); pelo Git Bash funciona.

## Tela remota do navegador no app nativo do Windows, e o Electron sai dessas máquinas (02/10/2026)

02/10/2026. A tela remota do navegador no celular era a última função que, no Windows, só o
Electron atendia: o `navsock.py` falava CDP direto com a porta 9223 que o `shell/main.cjs` abre, e o
nativo não tem porta de depuração. O pedido do usuário foi tirar o Electron uma plataforma por vez,
um PR para cada, começando pelo Windows.

- **O nativo repassa, não abre porta.** O servidor local dele (`browser/server.rs`, o mesmo do
  `/cmd`, porta efêmera e token no `_srv.json`) ganhou `GET /cdp?chave=<servidor::sessão>`, um
  WebSocket com o mesmo Bearer. Ali passa só a lista fechada que o `navsock` usa
  (`browser/relay.rs`, `RELAYED`): screencast, ack, print e `Input.*`. `Runtime.evaluate` fica de
  fora; a url inicial vem do sidecar, que o nativo regrava a cada navegação.
- **O formato é o do CDP**, então o `_Cdp` do backend só troca URL e cabeçalho (`_conexao`). Sidecar
  com `targetId` é o Electron; com `pid` é o nativo, e só se o `_srv.json` for do mesmo `pid`.
- **Um espectador por navegador; o último assume.** O WebView2 tem uma sessão CDP só. O anterior
  recebe `Inspector.detached` com `reason: replaced_by_another_viewer`, que o celular mostra como
  "a tela remota foi aberta em outro aparelho".
- **Quadro sem entrega é confirmado pelo nativo.** A fila do espectador guarda 4 quadros; o mais
  velho sai quando chega outro (`force_send`), e o ack dele é mandado ali mesmo, senão o Chromium
  para o screencast esperando.
- **Os comandos do celular não passam pelo turno do controlador**, como no Electron, em que o
  celular era outra sessão CDP: um toque não espera o `wait` de 15 s do agente.
- **Remoção do Electron no Windows** pelo passo `2026-10-02-electron-removido-windows`
  (`scripts/remover-electron.ps1`). Ele nunca falha, porque passo que falha derruba o Atualizar
  inteiro: sem o nativo instalado não mexe em nada; com o Electron aberto tira só os atalhos e
  deixa o `shell\node_modules` (binário em uso não se apaga). Ficam o código de `shell/` (o
  `hangar-preview-jev.cjs`, de `objetivo` e `confere`, importa `jev_objetivo.cjs` e `jev_roteiro.cjs`) e o
  `%APPDATA%\Electron` (o nativo importa servidores e aparência de lá, `src/electron.rs`).
- **O aviso "feche e abra o app" do Atualizar** só aparece com `shell/node_modules/electron`
  presente.
- **A tela remota aceita sessão sem terminal.** O `nav_ws` conferia só o tmux e recusava (403 no
  handshake, "Conexão caiu" na tela) a sessão sem terminal que tem navegador; agora usa a mesma
  checagem da rota que abre o navegador (`_session_exists`). Valia também para o Electron.
- **Tecla nomeada do celular leva código virtual** (`_TECLAS` no `navsock`, a tabela do `press`).
  Só com `key`, o evento chegava à página, mas o Chromium não editava: Backspace não apagava e
  Enter não enviava. Valia também para o Electron.
- **Fora do escopo:** Linux e macOS (o motor deles não fala CDP) e o app Expo, que não tem a tela
  remota. O Linux veio no PR seguinte, trocando o motor (entrada abaixo).

Medição (02/10/2026, Windows 11, app nativo compilado da branch com MSVC, backend na mesma
máquina, PWA em 390×844 pelo túnel SSH): quadros chegam com o navegador escondido (WebView2
estacionado fora da tela); com a página parada o screencast não emite e o `navsock` cai no print
em laço, como no Electron. Toque, texto acentuado (`insertText`), Backspace, rolagem por arrasto
(220 px), navegação com a barra acompanhando a url, troca de layout (390×844 no navegador do
nativo), troca de aparelho ("a tela remota foi aberta em outro aparelho") e `hangar-preview close`
("o navegador desta sessão fechou"), todos conferidos lendo o estado da página pelo
`hangar-preview eval`. O script de remoção foi conferido nos cenários sem nativo, Electron aberto,
Electron fechado (com arquivo somente-leitura dentro do `node_modules`) e segunda execução.

## No Linux, o navegador do app nativo é um Chromium sem janela, e o Electron sai (02/10/2026)

02/10/2026. Segundo PR da retirada do Electron, depois do Windows. No Linux o nativo usava a WPE
WebKit (um navegador por processo, sem CDP) e não atendia o `hangar-preview` nem a tela remota;
como o instalador já não instalava o Electron, instalação nova no Linux estava sem os dois.

- **Por que Chromium e não a WPE.** Para o agente, o que importa é o motor em que os sites são
  feitos e testados, a árvore de acessibilidade real (`Accessibility.getFullAXTree`, que dá as
  refs `@eN`), entrada nativa (`Input.*`) e screencast. A WPE não fala CDP: seria um tradutor
  inteiro, com o `snapshot` montado em JavaScript e sem tema nem toque. O inspetor remoto do
  WebKit e o WebDriver do WPE não têm `Input`, screencast nem a árvore. O CEF dentro do processo
  daria o painel mais fluido, a um pacote de ~250 MB e um build com processos auxiliares. Com o
  Chromium, `control.rs`, `relay.rs`, `server.rs` e o `navsock.py` servem aos dois sistemas sem
  mudar.
- **Um Chromium do painel por app, um alvo por sessão.** Nasce no primeiro navegador aberto e termina
  quando o último fecha (e com o app: `PR_SET_PDEATHSIG`). O perfil é persistente
  (`<config do app>/chromium`), compartilhado entre as sessões como no Electron. Desde 15/10/2026 as
  páginas da conversa têm um segundo Chromium, próprio (ver "Página da conversa no Linux: quadro no
  tamanho dele e Chromium próprio em escala 2").
- **CDP por pipe, sem porta** (`--remote-debugging-pipe`, fd 3 e 4, mensagens terminadas em NUL),
  sessões multiplexadas por `sessionId`. Respostas resolvem direto da thread de leitura; eventos
  vão à thread da interface, como no WebView2. `browser::cdp::Cdp` é o mesmo nome nos dois
  sistemas.
- **O painel pinta o screencast.** Cada quadro (PNG) é decodificado na thread de leitura e
  gravado numa textura do device wgpu da GPUI, a mesma a cada quadro (`paint_surface`); o ack sai
  dali mesmo. Painel escondido para o screencast; o controlador mantém a página em 1280×800 para
  o `shot`. O quadro é pintado no tamanho da página que ele mostra, não esticado até o painel
  (ver "Página da conversa no Linux: quadro no tamanho dele e Chromium próprio em escala 2").
- **PNG, não JPEG (05/10/2026).** O JPEG q85 borrava o texto. Medido com Chrome 154 sem janela,
  página de 890×764 com animação e texto: JPEG 59,6 quadros/s e 65 KB por quadro, PNG 59,8
  quadros/s e 84 KB. A tela remota do celular tem screencast próprio e não mudou.
- **Duas sessões por alvo.** A do painel serve o controlador, o screencast do painel e a entrada.
  O espectador da tela remota ganha uma sessão própria no primeiro `Watch`, com screencast do
  tamanho do aparelho, e ela cai no `Unwatch`.
- **Escala inteira, arredondada para cima** (`--force-device-scale-factor`). Com escala
  fracionária o Chromium arredonda o viewport (`layout 800 600` dava 801×600); com inteira o
  tamanho sai exato e o quadro sai no máximo do tamanho físico do painel.
- **Chrome completo e `chrome-headless-shell`.** Ordem de busca: `HANGAR_CHROMIUM`, o shell baixado
  em `~/.hangar/native/chromium`, e Chrome/Chromium do sistema. O do snap é recusado (não lê o
  perfil em pasta oculta da home). No Chrome completo cada alvo pede janela própria
  (`newWindow`), e a barra que ele desconta da altura (`outerHeight - innerHeight`) é medida no
  nascimento.
- **Página do agente se comporta como focada** (`Emulation.setFocusEmulationEnabled`), diálogo de
  JavaScript é aceito sozinho (sem resposta a página trava), `target=_blank` e `window.open`
  abriam na mesma página e download era negado até 01/12/2026 (hoje viram aba nova e o download
  do painel vai para Downloads: entrada "Navegador do nativo com abas e downloads (01/12/2026)"),
  e a regra de endereço do painel (`model::allowed_request`) vale por `Fetch` só para documentos.
- **Limitação conhecida:** a lista aberta de um `<select>` não aparece nos quadros (o Chromium sem
  janela não pinta o popup). O agente escolhe opção por `click`/`fill` na ref ou pelo Jev; no
  painel, as setas do teclado trocam a opção.
- **Instalação.** `scripts/install-chromium.sh` (chamado pelo `install-native.sh` e pelo passo
  `2026-10-02-chromium-navegador-nativo-linux`) usa o Chrome/Chromium da máquina ou baixa o
  `chrome-headless-shell` estável do Chrome for Testing (~100 MB de download, ~260 MB em disco).
  Nunca falha. A WPE deixa de ser necessária.
- **Remoção do Electron no Linux** pelo passo `2026-10-02-electron-removido-linux`
  (`scripts/remover-electron.sh`), com as mesmas regras do Windows e duas guardas a mais: só
  remove com um Chromium disponível e com o app nativo instalado já no motor novo (o binário
  contém `--remote-debugging-pipe`). Electron aberto é reconhecido pelo executável em `/proc`,
  não pela linha de comando, que também aparece em shells. Sai o lançador `hangar.desktop` só se
  ele abre o Electron deste checkout; ficam o código de `shell/` e o `~/.config/Electron`.
- **macOS continua no Electron.**

Medição (02/10/2026, Linux, monitor com escala 1,2, app nativo compilado da branch, Chrome 154 do
sistema e `chrome-headless-shell` 154 baixado): o Chromium responde em ~0,13 s; screencast a
60 quadros/s com animação e dois screencasts simultâneos no mesmo alvo em tamanhos diferentes;
`snapshot`, `fill` com acento, `click`, `type`, `press`, `hover`, `eval`, `console`, `tema`,
`layout` (390×844, 800×600 e 1280×800 exatos), `wait --idle`, `text`, `network` e `shot` pelo
`hangar-preview`; o painel mostra a página nítida. Tela remota por um cliente no papel do
celular: quadros, url, layout celular/desktop, toque e rolagem, troca de aparelho e `close`
("o navegador desta sessão fechou"). Fechar o último navegador e fechar o app encerram o
Chromium. O script de remoção foi conferido sem nativo, com nativo antigo, sem Chromium, com o
Electron aberto, fechado e numa segunda execução.

## Bandeja do nativo: fechar esconde a janela (04/10/2026)

A opção "Manter na bandeja ao fechar" (Configurações → Geral, desligada por padrão) põe um ícone
na bandeja e faz o pedido de fechar esconder a janela em vez de encerrar o app.

- **A janela é escondida, nunca destruída.** A tela (`app::Hangar`) guarda dezenas de assinaturas
  presas à janela e não sobrevive a fechar e reabrir. O pedido de fechar é interceptado com
  `on_window_should_close`; o app esconde ali mesmo e responde `false`. O backend Wayland chama
  esse aviso com os callbacks da janela emprestados, e um `cx.defer` não sai desse empréstimo (o
  efeito adiado roda antes de o aviso voltar): por isso `set_hidden` não toca nos callbacks.
- **`Window::set_hidden` é ajuste nosso no GPUI vendorizado** (`vendor/PATCHES.md`). Windows:
  `SW_HIDE`/`SW_SHOW`. X11: `UnmapWindow`/`MapWindow`. Wayland: esconder destrói o toplevel e o
  `xdg_surface`, tira o buffer da `wl_surface` e cria os dois de novo nela, sem commit; mostrar
  reaplica título, `app_id`, tamanhos e decoração e faz o commit inicial. A superfície e o
  renderer continuam os mesmos. Vale só para a janela principal (sem pai e sem diálogo), e o
  estado de maximizada ou tela cheia não é reaplicado: quem decide o tamanho na volta é o
  compositor.
- **Só desmapear com buffer nulo não serve.** Medido com `WAYLAND_DEBUG=1` no Hyprland 0.56.2: o
  buffer nulo desmapeia a janela, mas o commit sem buffer que viria depois não recebe
  `xdg_surface.configure`, e a janela não volta. Desenhar sem esperar o configure funcionaria
  ali e seria erro de protocolo num compositor estrito; um `xdg_surface` novo recebe o configure
  inicial em qualquer compositor.
- **Fechar só esconde com o ícone de pé e uma bandeja presente** (`hides_on_close`). Sem
  `StatusNotifierWatcher`, ou se o ícone não pôde ser criado, fechar encerra como antes, e a linha
  da opção diz o motivo. Se a bandeja some com a janela escondida, a janela volta.
- **Linux: `ksni` 0.3.6 sem a feature padrão `tokio`.** Ela ligaria `zbus/tokio` para todos os
  usuários do `zbus` (`notify-rust`, `ashpd`, `accesskit`), e o `notify-rust` é chamado fora do
  runtime. Entram as features `async-io` e `blocking`. O ícone vai como pixmap, que não depende
  do tema de ícones instalado, e `assume_sni_available(true)` deixa o serviço esperando a barra
  que sobe depois do app.
- **No Linux, "bandeja presente" é haver um HOSPEDEIRO, não só o serviço.** O serviço
  (`org.kde.StatusNotifierWatcher`) pode sobreviver à barra: com o `kded6` no ar, ele assume o
  nome quando a barra cai e responde `IsStatusNotifierHostRegistered = true` mesmo sem barra
  nenhuma. O app acompanha os nomes que as barras registram no barramento
  (`org.kde.StatusNotifierHost-*`, `org.freedesktop.StatusNotifierHost-*`); com o `kded` de dono
  do serviço só esses nomes valem, e com outro dono vale a resposta do próprio serviço.
- **O registro do ícone é repetido quando o serviço o recusa.** Ao voltar, a barra derruba e
  reinicia o `kded6`, e o registro chega antes de ele atender (`No such object path`). O `ksni`
  não tenta de novo; o app repete em 1, 2, 4, 8 e 16 s, pelo nome que o `ksni` deu ao ícone.
- **Windows: `Shell_NotifyIconW` numa thread própria**, com janela oculta e laço de mensagens
  dela. Não é janela "só de mensagens": essas não recebem o `TaskbarCreated`, usado para pôr o
  ícone de volta quando o Explorer reinicia.

- **Escondida, a janela Wayland ignora os eventos do toplevel e do `xdg_surface`**: o que chega
  nesse intervalo é resto dos objetos trocados, e confirmar um configure antigo no objeto novo
  seria erro de protocolo. O estado de apresentação volta a "sem quadro", para uma falha no
  primeiro desenho repetir por timer.
- **Dois pedidos do ícone em menos de meio segundo contam como um.** O duplo clique chega como
  dois cliques, e sem isso a janela aparecia e sumia.
- **"Sair" solta o ícone antes de encerrar**, e no Windows soltar espera a janela oculta morrer
  (`SendMessageW`): encerrar com o ícone de pé deixa um ícone morto na bandeja.
- **O clique só esconde a janela que está na tela.** Minimizada conta como fora da tela
  (`Window::is_visible`), e o clique a traz de volta.
- **No Windows o ícone tem estado.** O `TaskbarCreated` também chega com o ícone ainda lá (mudança
  de escala): acrescentar falha e atualizar confirma que ele existe. Se o Explorer voltou e ainda
  não aceita ícone, o app tenta de novo a cada 2 s e, enquanto isso, fechar não esconde.

Medição (04/10/2026, Hyprland 0.56.2 com a bandeja do Quickshell 0.2.1, build de
desenvolvimento): três ciclos de esconder e mostrar no Wayland e três no X11 (XWayland), com a
janela redesenhada a cada volta e o processo vivo; fechar pelo compositor esconde com o ícone de
pé; clique no ícone mostra e esconde, e dois pedidos seguidos valem por um; segunda execução e
link `hangar://` mostram a janela escondida, o link com o diálogo de convite preenchido; conversa
em andamento aberta volta atual depois de escondida; troca de idioma muda os textos do menu;
desligar a opção remove o ícone e fechar encerra; "Sair" encerra; numa sessão D-Bus sem bandeja a
linha avisa e fechar encerra.

Medição no Windows (04/10/2026, Windows 11 build 26200 numa VM, build de desenvolvimento, com os
cliques do ícone entregues como a mensagem que o Shell manda): fechar (`WM_CLOSE`) esconde a
janela com o processo vivo e o aviso único aparece; clique esquerdo mostra e esconde; a segunda
execução sai e a janela aparece; depois de reiniciar o Explorer o ícone continua registrado e o
clique volta a mostrar a janela; o clique direito abre o menu com "Abrir Hangar" e "Sair", e
"Sair" encerra o processo e a janela oculta; com a opção desligada não há ícone e fechar
encerra; com a janela minimizada o clique a restaura; um `TaskbarCreated` repetido não derruba
o ícone. Navegador embutido com a janela na bandeja (sessão fora da tela): `eval`, `snapshot`,
`press`, `shot` de uma página repintada depois de escondida e `click` num link que navegou
responderam igual a com a janela à mostra.

Barra caindo com a janela escondida (04/10/2026, Quickshell 0.2.1 como hospedeiro e `kded6` como
serviço): ao derrubar a barra, duas janelas escondidas voltaram sozinhas e fechar sem barra
encerrou; com a barra de volta o ícone foi registrado de novo, fechar escondeu e o clique no
ícone mostrou a janela. Antes do conserto a janela ficava escondida sem ícone em lugar nenhum, e
depois da volta da barra fechar encerrava o app.

Não conferido no uso real: o serviço da bandeja sumindo de vez, sem outro assumir (Linux); no Windows, o
duplo clique físico, o Explorer que demora a aceitar o ícone e o navegador embutido com o
painel dele aberto na tela na hora de esconder; compositores Wayland além do Hyprland.

## CDP de navegador inteiro do nativo: uma página só, a visível

`GET /cdp/browser?chave=<chave>` no servidor local do navegador (mesma porta e mesmo
`Authorization: Bearer` do `/cmd`; só Linux) fala CDP do nível do navegador, o do
`connectOverCDP` do Playwright, com o navegador de UMA sessão. O endereço, sem token, fica no
campo `cdp` do sidecar da sessão em `~/.hangar/nav/`; o token só sai do `_srv.json` para o
cabeçalho, nunca para a URL.

- O Chromium é um só para todas as sessões: o cliente vê apenas a página visível do painel da
  sessão e as sessões CDP que ele mesmo abriu (e as filhas delas). Ids do cliente ganham id novo
  do pipe; nada colide com o app.
- Página nova (`Target.createTarget`) e contexto novo (`Target.createBrowserContext`, fictício)
  ligam o cliente a essa mesma página: a pessoa vê a execução no painel. Contexto novo não isola
  cookies; é o perfil do painel.
- Fechar a página (`Target.closeTarget`, `Page.close`) e desconectar só soltam as sessões do
  cliente; a página continua. O download é do app: `Browser.setDownloadBehavior` do cliente é
  aceito sem efeito, e o arquivo segue a regra do painel (pasta de preparo e Downloads, entrada
  "Navegador do nativo com abas e downloads (01/12/2026)").
- O `/cdp` da tela remota do celular continua com a lista fechada de 8 comandos.

## CDP sem token por nome de sessão: sempre de pé, só loopback, sem Origin

`ws://127.0.0.1:<porta>/cdp/browser/<nome>` (app nativo, Linux) é o mesmo CDP do `/cdp/browser`,
sem token, para quem só recebe uma URL (o `connectOverCDP` do Playwright dentro de um MCP). Vale
enquanto o app roda, sem passo prévio do modelo: se o navegador da sessão não existe, a conexão o
abre em `about:blank` (escondido, como o `hangar-preview open` fora da tela) e espera o motor.
A porta é a do servidor local (`_srv.json`); o app tenta reusar a da execução anterior. O endereço
também sai no campo `cdp_local` do sidecar da sessão.

- Recusa (403) pedido com `Origin` (página web sempre manda, o Playwright não) e `Host` diferente
  de `127.0.0.1:<porta>`/`localhost:<porta>` (rebinding de DNS). Escuta só em 127.0.0.1.
- Só sessões do servidor desta máquina; nome desconhecido é 404 `session_not_found`, navegador que
  não sobe em 20 s é 503 `browser_not_ready`. Nunca aceita o WebSocket e fica parado.
- Risco que fica: qualquer programa local pode dirigir o navegador da sessão enquanto o app roda,
  como uma porta de depuração do Chrome. O `/cdp/browser` com `Authorization` e o `/cdp` do celular
  não mudam.

## Página da conversa no Windows: WebView2 fora da tela (14/10/2026)

Prova da Task 9 de `docs/planos/2026-10-07-paginas-na-conversa.md`, na DELPHI-02
(Windows Server 2025, VM sem GPU, WebView2 155.0.4283.45), pelo navegador da sessão do app nativo
e pelo `/cdp` da tela remota (os mesmos `Page.startScreencast`/`screencastFrameAck` e
`Input.dispatchMouseEvent` que o modo página usaria):

| Estado da WebView2 | Quadros em 10 s | Clique chegou à página |
|---|---|---|
| painel visível | 193 (19/s) | sim (`mousedown` 1, `click` 1) |
| estacionada (aba do painel fechada) | 200 (20/s), 1280×800 | sim |
| app minimizado | 201 (20/s), 1280×800 | sim |

Página animada a cada 50 ms com contador de cliques visível; o clique foi conferido no print do
próprio screencast, sem `Runtime.evaluate`. **Decisão: a Task 10 segue** — o cartão vivo no
Windows usa uma WebView2 estacionada por página, quadros por screencast e entrada por CDP.

- Clique vindo da tela remota com o agente agindo pausa o navegador da sessão como "você
  assumiu" (`user_input` em `app/browser.rs`); a WebView2 do modo página é outra e não passa por
  essa pausa.

### Quadro em fator inteiro, e sem guardar o último quadro (10/11/2026)

Medido numa VM Windows (tela 1024×768, WebView2), app em build de desenvolvimento, com a página de
`desktop-native/tools/page_card_fixture.py` e o rastro de `HANGAR_NATIVE_NAV_TRACE`.

- **O fator do quadro fica `ceil(escala × 2)`.** Foi ensaiado o dobro exato (2,5 numa tela a 125%), que
  gasta 30% menos pixels: para um cartão de 453,6×240, quadro de 1134×599 em vez de 1361×719. O texto
  saiu pior. No mesmo recorte de tela (340×115 px, texto de 13 e de 10 px), a variância do laplaciano
  caiu de 17.540 para 14.038 e a franja de cor nas bordas (média de máx−mín entre R, G e B) subiu de
  5,59 para 6,51; os mesmos números em duas capturas. Em fator inteiro a WebView2 desenha as letras
  alinhadas ao pixel do quadro, e isso pesa mais que a redução em razão quebrada (2,4) feita pela GPU.
  A 100% e 150% os dois dão o mesmo quadro.
- **O último quadro não fica mais guardado em memória.** Ele só servia para refazer a textura depois
  de o device se perder. Agora a textura é solta (`Frames::lost`) e o `place` reinicia o screencast,
  como num resize. Memória privada do processo com a página em tela cheia (quadro de 1816×1120,
  8,1 MB), seis amostras em uma execução de cada: 79,2 a 80,2 MB antes, 69,6 a 70,6 MB depois. No
  cartão pequeno (quadro de 716×480, 1,4 MB) a diferença fica dentro do ruído.
- **O que não foi visto:** a perda do device em si. Nem o atalho que reinicia o driver de vídeo nem
  desconectar e reconectar a sessão a provocaram nessa VM. Foi visto o estado equivalente: sair da
  conversa e voltar solta a textura e reinicia o screencast no mesmo tamanho, e o quadro novo chega
  em 25 ms e é pintado.
- A altura do quadro vem 1 px menor que a pedida em escala quebrada (719 e 599), nas duas versões.
- **Parada e início do screencast saem de uma fila só por página** (`Cast` em `wry_engine/page.rs`),
  cada comando esperando o anterior terminar. A WebView2 despacha os comandos de DevTools na ordem,
  mas a documentação dela avisa que podem ser processados fora dela; uma parada atrasada derrubaria
  o início que veio depois, e sem o último quadro guardado o cartão ficaria em branco. Vale para
  resize, zoom, sair da tela e voltar: pedido mais novo substitui o que ainda espera. Visto na mesma
  VM (tela 1920×1080): resize do cartão, três trocas de largura seguidas, sair da conversa e voltar em
  250 ms e três cliques de zoom na tela cheia (175%) receberam quadro depois do reinício, sem erro
  no log.

## Mensagem esperando mora no painel "Na fila", não na conversa (14/10/2026)

O painel acima do composer (nativo, PWA no celular e app) lista o que espera a vez no Hangar, na
ordem de entrega, pelo evento `queue` do hub; a bolha `queued-` correspondente não é desenhada
enquanto a mensagem está no painel e volta como bolha de usuário quando sai, com as notas de
entrega de sempre. Sem o evento (Pi, omp, Kimi, modo `python`) o painel sai das próprias bolhas e
fica sem ações. O chip "N na fila · mandar agora" ficou só para o Kimi, cuja fila é a da TUI. A
vista desktop do web não ganhou o painel: o desktop evolui no nativo. Comportamento copiado do T3
(`QueuedRunsControl`), com "Orientar" no lugar do "Steer" e Esc saindo da edição.

- A bolha some filtrada antes da janela da lista (web e app) ou com altura zero na linha (nativo):
  um item vazio deixaria o respiro da linha como buraco na conversa.
- Apagar com sucesso também retira a bolha `queued-<id>` dos eventos; sem isso, a mensagem apagada
  voltava como bolha ao sair do painel.
- Edição: o texto vai ao composer e o rascunho de antes é guardado uma vez; "Atualizar" com o
  mesmo texto só sai da edição, sem pedido. Se a entrada sai da fila durante a edição, o composer
  recebe o rascunho guardado (ou o texto editado, com o rascunho vazio) e o aviso "A mensagem já
  saiu da fila".
- No celular o arrasto é por eventos de ponteiro na alça (o arrasto HTML5 não segue o dedo); no
  app, as ações ficam no toque longo e também como ações de acessibilidade da linha.

## Página da conversa no Linux: quadro no tamanho dele e Chromium próprio em escala 2 (15/10/2026)

A página publicada pelo agente saía deformada ao mudar o tamanho da janela ou da coluna, e
continuava deformada: o quadro de antes do resize era esticado até a moldura nova, e com a página
parada nenhum outro chegava. Medido no app nativo com uma página de abas, lista e grade, janela de
1920 para 1400 px de largura: 4 s depois a moldura media 720×487 e mostrava o quadro de 1238×422,
com os círculos virados elipses.

- **O quadro é pintado no tamanho da página que ele mostra**, recortado pela moldura, nunca
  esticado (`browser::frame_rect`). O tamanho lógico vem do `metadata` do próprio quadro
  (`deviceWidth` × `deviceHeight`, vezes o zoom da tela cheia): os pixels não dizem, porque a
  densidade deles é a do processo. Durante um resize sobra área vazia por um instante, como num
  iframe, em vez de texto deformado. Só a tela emulada pelo `layout` do agente no painel continua
  esticada até a moldura encaixada (o tamanho é dele, não do painel).
- **Depois de assentar o resize o screencast reinicia** (`stopScreencast` + `startScreencast`),
  como já fazia o zoom: o quadro que o Chromium manda ao ser pedido pode sair antes do relayout, e
  página parada não manda outro. No Windows a WebView2 já reiniciava a cada resize.
- **Só a escala do processo chega ao screencast.** `Emulation.setDeviceMetricsOverride` com
  `deviceScaleFactor` 2 muda o `devicePixelRatio` da página para 2, mas o quadro sai na escala do
  `--force-device-scale-factor`; o parâmetro `scale` do override também não muda o quadro.
  Medido no `chrome-headless-shell` com viewport de 600×300: processo 1 e densidade emulada 2
  dão quadro de 600×300; processo 2 dá 1200×600. Desde que o processo passou a nascer em escala 1
  (o painel emula a da janela), a página da conversa, pensada para sair no dobro, saía em 1x e era
  ampliada pela GPU: em monitor de escala 1,25 o texto dela ficava borrado ao lado do texto do app.
- **As páginas da conversa têm um Chromium próprio em escala 2** (`pipe::Kind::Pages`, perfil
  `<config do app>/chromium-pages`). Elas já abriam cada uma num contexto próprio, sem os cookies
  do painel, então não perdem nada. A densidade emulada da página é a do processo dela: acima disso
  ela só rasterizaria pixels jogados fora. O custo é um processo a mais enquanto houver conversa com
  página aberta, e ele sobe junto com a conversa (`warm_pages`).
- **Continua em 1x:** o painel do navegador (o processo dele ficou em escala 1 por desempenho, e em
  monitor de escala fracionária o quadro é ampliado pela GPU) e o site da conversa (modo `url`),
  que precisa do login do perfil do painel e por isso abre no Chromium dele.

## Página da conversa no Linux: escala nativa 1:1, fundo opaco e fluidez (09/12/2026)

Medido no Linux (Intel Iris Xe, Hyprland, eDP-1 1920×1080 @ 1,25× e HDMI-A-1/DP-1 1920×1080 @ 1,0×)
com `chrome-headless-shell` e página real de 2000 px de altura (`column: 100`, largura 1450 px):

- **Por que travava em 2× + 2000 px:** `chrome-headless-shell` roda compositing em software
  (`disabled_software`; ligar GPU/EGL até piorou de 136 ms para 177 ms por causa do readback + encode
  PNG). Em `scale=2`, 1450×2000 gerava quadros PNG de 2900×4000 (1,32 MB / 46 MB RGBA crus) a **304–339 ms
  por quadro (~3 fps)**, com mais de 60% da altura fora da tela. Reduzir apenas `maxWidth`/`maxHeight`
  com processo em 2× piorava (205 ms vs 164 ms) por somar downscale em CPU.
- **Nitidez (variância do laplaciano no texto de 13 px e 10 px, filtro bilinear `Rgba8Unorm` do `gpui_wgpu`):**
  - 1,25× escuro: `2×` transp + bilinear = **3.389** (95,7 KB, texto apagado pelo straight alpha + borrado);
    `2×` downscale Chromium = 4.883 (78,8 KB); **1:1 nativo (`1,25×`) opaco = 5.928** (42,0 KB, texto limpo e peso real;
    transp = 6.779, 51,3 KB). Claro: `2×` = 4.536 vs **1:1 nativo = 9.166** (27,1 KB).
  - 1,0× escuro: `2×` transp + bilinear = **3.208** (95,7 KB, contraste 214) vs **1:1 nativo (`1,0×`) opaco = 8.405**
    (30,6 KB, contraste 228). Claro: `2×` = 4.874 vs **1:1 nativo = 12.494** (19,3 KB).
- **Decisões aplicadas:**
  - `Kind::Pages` nasce na escala nativa da janela (`window.scale_factor()`, reciclado ao trocar de monitor
    quando ocioso), mantendo PNG sem perda.
  - Quando há superfície sólida atrás do cartão (`busy_background()` → `page_backdrop()`, `Backdrop::Plain` sem
    Folha → `background()`, e no palco da tela cheia → `page_backdrop()`), o Chromium recebe essa cor opaca em
    `Emulation.setDefaultBackgroundColorOverride`, evitando o artefato de straight alpha e melhorando a fonte.
  - (Só para o site da conversa desde 21/12/2026: ver "Página da conversa faz parte da resposta".)
    A altura do cartão na conversa é limitada a ~75% de `column_height` (quantizada em passos de 16 px; 608 px
    em 800 px de coluna, 752 px em 1000 px), ativando `scrolls_inside` automaticamente — com 1450×800 em
    `1,25×`, o intervalo cai de ~339 ms (3 fps) para ~52 ms (~19 fps) com ~105 MB de RAM.
  - Tema e fontes entram antes do 1º quadro; mudanças discretas de tamanho (`HostMsg::Height`) aplicam na hora
    sem a espera de 240 ms (debounce só para arrasto contínuo; `Fit::apply(true)` envia `Page.stopScreencast`
    antes de `Page.startScreencast` porque, sem parar antes, tanto o Chrome completo quanto o
    `chrome-headless-shell` mantêm `maxWidth`/`maxHeight` antigos — medido em 10/12/2026: `900×800` →
    `1896×880` sem `stop` gerava PNG `900×418` com `metadata` `1896×880`, e `settle` só olhava `metadata`;
    com `stop` antes e conferindo também os pixels da textura no `settle`, o PNG sai `1896×880`);
    `Paint::end` pausa o screencast sem apagar a textura na GPU (evita piscar vazio no scroll);
    `mouseMoved` é coalescido a ~60 Hz; `setup_target` envia os comandos independentes em pipeline; e
    `Kind::Pages` mantém grace period de 45 s ao trocar de conversa (solto na bandeja).


## Tour de primeiro uso do nativo (30/10/2026)

O app nativo mostra os recursos escondidos (arrastar sessão para agrupar, botão direito, Ctrl+K,
mover a conversa de conta) com balões presos às peças reais da tela. O tour tinha 9 passos (desde 08/12/2026 é por área, na entrada abaixo), abre
na primeira conexão (e uma vez para quem já usava) e cada passo avança quando a pessoa faz a ação.
O que não cabe no tour vira dica, que aparece uma vez quando a pessoa chega na peça. As novidades
com `ancora:` ganham "Mostrar no app", com o mesmo balão. Decidido com o usuário sobre um mock
interativo; ele escolheu balões no app real em vez de telas próprias, para servir também às
novidades.

- **Âncora com geração da área, não do quadro.** O registro antigo (`popup::anchor`) guardava a
  última posição para sempre, e as áreas do app são views em cache: uma área que não redesenha
  reaproveita o prepaint e não regrava a âncora. Uma marca por quadro global faria a âncora
  sumir sem a peça ter saído. A posição vale enquanto a geração gravada é a atual da área e a
  área esteve na tela no último quadro.
- **Mais um quadro só para âncora lida que voltou de verdade.** Pedir `refresh` a cada âncora que
  se move redesenharia a janela inteira ao rolar a lista de sessões; contar como "voltou" toda
  área reaproveitada do cache e depois redesenhada redesenharia a janela inteira a cada
  atualização da conversa com um balão aberto.
- **O balão some com painel flutuante aberto e só pulsa por alguns segundos com a janela ativa.**
  Por cima do painel, o balão (que bloqueia o clique na área dele) impedia escolher a conta no
  passo do anel; o pulso sem fim redesenhava a raiz a 20 quadros por segundo com a pessoa longe.
  Exceção: a dica de uma peça de dentro do painel (`tour::anchors::in_popup`, hoje o trilho de máquinas do popover
  de saúde) só aparece com ele aberto, por cima dele, e fechar o painel depois de ela ficar um segundo à vista vale o
  "Entendi" (dado no fechamento, `close_popups`). Bloqueada
  com o painel aberto, ela só aparecia nos quadros da saída dele (a peça ainda desenhada), piscava a cada fechamento
  e nunca podia ser dispensada (07/12/2026).
- **O visto é junção que nunca desfaz** (`feito` > `pulado` > nada; dicas por união; o interruptor
  das dicas vale o de data mais recente), no app (`tour.json`) e em cada servidor
  (`/api/tour-progress`, só o Rust; pelo Connect a rota não existe e vale o local). O tour espera
  o primeiro servidor responder para não abrir antes de o "feito" de outro computador chegar.
- **Celular conectado pelo parâmetro da lista ao vivo, não por cabeçalho.** A lista que abre com
  o app é o SSE `/api/sessions/events`, e o `EventSource` do PWA não manda cabeçalho próprio. O
  Expo e o PWA (só com tela de toque: o navegador do PC não é celular) mandam `device=<tipo>;<id>`;
  o Rust grava o primeiro acesso de cada id em `~/.hangar/devices.json` (no máximo 20) e publica o
  retrato `devices` na lista do dono. Nada além da dica aparece na tela.
- **A dica do celular aparece uma vez, como as outras** (30/11/2026). Ela voltava a cada id novo
  no retrato, mas o app do celular ganha id novo a cada instalação (o armazenamento seguro do
  Android some ao desinstalar): só num dia, cinco reinstalações de teste trouxeram a dica de volta
  cinco vezes ao desktop de quem já a tinha visto.

## Tour por área com visão geral versionada (08/12/2026)

O tour de 9 passos misturava áreas da tela, e sem nenhuma sessão mostrava só 2 passos: os outros 7
viravam dicas e saíam em fila (3 a 5 balões seguidos) quando a primeira sessão abria. Passo cuja peça
sumia (tour montado com sessão Claude e a pessoa abria uma Pi) travava o tour calado e prendia as
dicas atrás dele. Quem já tinha visto nunca recebia passo novo, os atalhos estavam fixos no texto
(Ctrl+K, Ctrl+Espaço, Alt+↑, F2) apesar do teclado configurável, e quatro textos não batiam com o app
(botão direito "avisar quando terminar", arrastar sem confirmação, anel citando o Codex sem conta Codex,
Shift+Tab só no Claude e no Codex). Decidido com o dono sobre um mock em cima do print real.

- **Visão geral de 4 paradas, uma por área, e três tours por área no "?" da barra de cima.** Só a
  visão geral abre sozinha e grava o visto; Lista de sessões, Conversa e Atalhos abrem pelo menu,
  não gravam nada e mostram só os passos cuja condição vale na tela de agora. Tour que não cabe fica
  desabilitado no menu com o motivo ("Abra uma conversa para ver este tour").
- **Sem nenhuma conversa a visão geral não para.** A parada das abas aponta o botão de nova sessão,
  que sempre existe; a espera pela conversa fica no tour "Conversa".
- **Versão em `tips`, sem mudar o servidor.** A visão geral tem `OVERVIEW_VERSION` e cada passo um
  `since`; o fim grava `tour-version:N` na lista de dicas vistas (união que nunca desfaz). Visto sem
  marca é a versão 1. Quem viu uma versão anterior recebe só os passos com `since` maior, com a
  etiqueta "Novo no tour". Reescrever texto não sobe a versão.
- **Passo cuja peça some por 4 s é pulado** (`tour::STALL`, o mesmo prazo do Expo), com um quadro
  marcado para o fim da espera, porque a janela parada não redesenha.
- **Dicas com 2 min entre uma e outra** (`TIP_GAP`) depois de um "Entendi".
- **Voltar no balão e ← → só com o foco fora de campo de texto** (no campo elas movem o cursor); o
  balão passou de 320 para 340 px para caber Pular o tour, Ver depois, Voltar e Próximo. O botão
  principal usa a cor "sobre o destaque" do tema: branco sumia no destaque lavanda.
- **Atalho do texto sai do teclado configurado**: `{key_<comando>}`, `{hold}` e `{secondary}` nas
  mensagens, preenchidos por `Keyboard::tour_keys` na hora de desenhar.
- **No Expo, as mesmas regras, com os tours no ⋯ da lista** (mock sobre o print do celular aprovado
  no mesmo dia). O topo do celular não tem lugar para outro botão: o item Tours do ⋯ abre uma folha
  com Visão geral, Lista de sessões e Conversa (sem Atalhos, que são de teclado) e o "Mostrar dicas";
  sem sessão, os dois de área ficam apagados com o motivo. O tour da Conversa abre a conversa mais
  recente. A visão geral tem 4 paradas (nova conversa, sessões, busca e o ⋯), a versão vai em
  `mobile-tour-version:N`, e quem viu o tour antigo recebe só a parada do ⋯, com "Novo no tour" e um
  "Entendi". O balão ganhou Voltar e perdeu o "Ver depois"; as dicas esperam 2 min depois de um
  "Entendi" (`MOBILE_TIP_GAP_MS`). "Ver o tour de novo", em Configurações › Sobre, abre a mesma folha.

## Mudança numa lista de sessões vale para todas (31/10/2026)

O recurso "Ocultar da lista" (#294) levou a seção "Ocultas (N)" à barra lateral do nativo, à
`SessionList` do PWA e à lista do Expo, mas não à navegação por abas do nativo. Com as abas em cima
ou embaixo não há barra lateral; a faixa de abas e a bandeja "Máquinas e convidados" tiravam as
ocultas, e o atalho "Ver sessões ocultas" só abria a busca. Depois de ocultar, a sessão só voltava
buscando pelo nome. O plano listava os clientes, não as superfícies de cada um, e a revisão
conferiu o que o plano listava. Por isso a regra pede a lista das superfícies no plano: barra
lateral (cheia e trilho), abas com a bandeja, seletor e busca no nativo; `SessionList` no PWA;
lista, barra do tablet e seletor no Expo.

## Nativo: prévia refeita só no fim (10/11/2026)

Com a resposta chegando, cada passo da animação reprocessava o texto inteiro já visível (plano,
fecho de marcação pendente, citações e escape). A `PreviewSource` guarda a saída das linhas prontas e
refaz só o fim; o resultado é o da passada completa, e texto que não continua o guardado recomeça do
zero. Medido em release, com o texto crescendo de 3 em 3 caracteres: resposta de 20 KB de 296 µs
para 16,4 µs por passo em média; de 1 KB, de 16,1 µs para 3,3 µs.

O transcript inteiro que Ctrl+F e a volta a uma citação carregam fica na memória até trocar de
sessão. Um corte dele 10 minutos depois do último uso entrou em 10/11 e saiu em 11/11: apagava
linhas e refazia a conversa na frente da pessoa, sem ganho de memória medido.

## Página da conversa sobre imagem ou desktop: fundo liso e a fonte da conversa (12/11/2026)

(Desde 21/12/2026 `--background` é a cor real da conversa: ver "Página da conversa faz parte da resposta".)
A página do `html_render` é transparente por contrato (`--background: transparent`). Com imagem ou
desktop atrás, o texto dela ficava ilegível no cartão e nítido na tela cheia. Recortes ampliados
4× da mesma frase nos dois lugares, no app nativo em escala 1,25, deram letras praticamente
iguais pixel a pixel: o quadro não vinha borrado. O que mudava era o fundo, preto liso na tela
cheia e a textura do papel de parede no cartão. A Leitura Texto clareia a cor, mas não tira a
textura de trás.

- **Com imagem ou desktop no fundo, a página fica sobre um fundo liso opaco com 12 px de margem**:
  `page_backdrop` (o `inset` opaco) no nativo, `bg.base` no Expo (cartão e tela cheia, que lá
  também desenhava a foto atrás) e `--bg-base` no PWA (só na vista de celular, no cartão e na tela cheia). Com Liso, Textura ou Luz o cartão continua
  transparente. No nativo a margem vale para todo cartão, inclusive tema próprio e site: a largura
  medida (`pages.width`) é uma só para todos, e margem em uns e não em outros a faria alternar a
  cada quadro. Mandar a cor opaca em `--background` resolveria sem envoltório, mas o servidor
  zera a margem do `body` e o texto encostaria na borda do fundo.
- **Vale para o fundo, não para a Leitura escolhida**: o pedido foi fundo liso sempre que houver
  página sobre imagem ou desktop, mesmo com Leitura Nenhuma ou Folha.
- **A página usa a fonte da conversa escolhida em Aparência**, não a Geist fixa. Fonte embutida
  (Geist e Inter com o itálico; JetBrains Mono só a Regular, a mesma que o app embute) vai para a
  página como `@font-face` em base64, uma vez por fonte; instalada, o Chromium acha pelo nome. A
  escolha Mono (a Nerd Font instalada) cai na JetBrains Mono embutida quando falta. A Inter entra no app em TTFs estáticos (o
  GPUI desenha) e na página como `InterVariable.woff2` e `InterVariable-Italic.woff2`, bem menores
  que os TTFs.
- Trocar a Geist pela Inter não mudaria a legibilidade: a 14 px as duas quase não se distinguem.
  A Inter é opção de Aparência, não a fonte padrão.

## Página da conversa faz parte da resposta (21/12/2026)

O dono achava a página do `html_render` um corpo estranho no meio da conversa: faixa cinza em volta, título e barra
em cima, corte com rolagem por dentro e moldura azul ao clicar. No nativo:

- **O fundo da página é o da conversa.** Medido em 21/12: conversa em `rgb(0,0,0)` e página em `rgb(18,18,18)`. Com
  `color-scheme: dark` e a página transparente, o Chromium pinta o cinza dele por cima da cor pedida em
  `setDefaultBackgroundColorOverride`. Com fundo liso, o `PAGE_CONTRAST` pinta o `html` transparente com a cor da conversa.
- **`--background` é sempre a cor real, nunca `transparent`.** A página também a usa em texto: na Textura, os números
  escritos com `color:var(--background)` dentro das barras de um gráfico sumiam. Vale no servidor (padrões e print do
  rascunho), no nativo, no Expo e na PWA; quem deixa a conversa aparecer atrás é o CSS base, que não pinta o `html`. O
  `html`/`body` que se pinta com essa cor é marcado pela ponte (`data-hangar-bare`) e também fica transparente.
- **A folga de 8 px do `html` é só nos lados.** Em cima e embaixo, somava a um `body` de `100vh`: a página pedia mais
  altura a cada resize e a moldura crescia até o teto.
- **Sem título nem barra.** "Abrir no painel" e tela cheia ficam numa linha no fim da página (desde 22/12/2026; antes,
  acima dela) e aparecem com o ponteiro na página ou o foco do teclado neles; sobre a página, tapavam o botão que ela
  tivesse no canto. O site (modo `url`) mostra o endereço nessa linha. Recolher fica no clique direito. A moldura de foco
  só aparece pelo teclado. "Abrir no painel" de página do agente só existe com o servidor nesta máquina.
- **Mesma margem e mesma letra da resposta (22/12/2026).** O cartão passa 9 px da coluna de cada lado, a folga do `html`
  mais a borda, e o texto da página começa na mesma coluna do texto do agente. O nativo manda `--font-size` e
  `--line-height` da resposta no tema; sem eles o CSS base fica em 14 px e 1,5. Página de tema próprio, site e fundo com
  imagem não passam da coluna.
- **A página cresce com o conteúdo, até 20.000 px (22/12/2026; antes, 4000); só o site segue os 75% da coluna.** O motor
  desenha um trecho de até 4000 px em volta do que aparece, e não a página toda: ao rolar, o app muda o `scrollTo` da
  página antes de o visível chegar à borda (`slice_top`), e cada quadro traz a rolagem em que foi tirado, que diz onde
  pintá-lo. A folga é de até 600 px e encolhe com o trecho em escala alta, senão cada passo da roda pediria outro.
  Um salto de milhares de pixels de uma vez mostra a área vazia até chegar o quadro novo.
- **A página não tem rolagem própria: `height` só vale para site.** O servidor ignora o que o agente mandar para uma
  página. Só rola por dentro, sem barra e num cartão de um trecho, a que passa de 20.000 px e a publicada antes disto
  com altura fixa; num cartão mais alto que o trecho, o fim dela ficava fora de alcance.
- **Link para seção, foco e `scrollIntoView` levam a conversa junto.** A página não tem rolagem própria para isso: a
  ponte manda `ui/reveal` com a posição e o quanto a página já rolou por dentro, que o cartão desconta. Só vale até 2 s
  depois de um gesto na página, para `autofocus` não puxar a conversa ao carregar.
- **Diálogo (`confirm`) e "carregando" ficam na parte à vista do cartão**, não no meio de uma página de 20.000 px.
- **No Expo ficam pendentes** a margem e a letra da resposta e o `ui/reveal`: lá a página é um WebView com teto de 4000 px,
  que rola por dentro, então link e foco já funcionam sem a conversa se mexer.
- **Na PWA, a página que cresce a cada altura recebida (`100vh` mais uma sobra) para de crescer** (`frameGrowthGuard`): a
  ponte diz se foi a moldura que mexeu na altura (`viewport`), e conteúdo novo sempre passa.
- **O custo é o do trecho.** Medido no Linux, escala 1, com
  animação contínua ocupando a página: 60 quadros/s até 1200 px de altura, 47 em 2000 e 23 em 4000. Página parada custa
  um quadro. O lado do quadro fica em até 6000 px (`FRAME_MAX`), o que encurta o teto em escala alta; no Windows, em fator
  inteiro, a taxa não foi medida. Na PWA o teto também é 20.000 (`PAGE_MAX_WEB`); no Expo é 4000, e o que passar
  dele rola por dentro. O servidor mede até 20.000 e tira o print até 4000; quando corta, o rascunho diz ao agente a
  altura real e que só o print foi cortado.
- **`--surface` é a caixa da conversa (`theme::boxed`)**, não a cor da barra lateral, que no tema de contraste é preta e
  apagava os cartões da página.
- **Falha seguida da página de mesmo título no mesmo turno não vira aviso**: o agente já corrigiu, e a chamada recusada fica
  como linha comum.
- Com imagem ou área de trabalho no fundo continua o fundo liso com margem da decisão de 12/11/2026.

Conferido no app nativo com propostas, diagrama, gráfico e simulação interativa, nos temas escuro de contraste,
claro e Tokyo Night (Folha sobre Textura), e com imagem no fundo.

## Envio que não saiu e envio incerto (27/11/2026)

O `/input` que falha cai em dois baldes: **recusa** (o texto volta ao campo, reenviar é seguro) e
**incerto** (pode ter chegado; o aviso pede conferir antes de reenviar). Antes, conexão que nem
abriu e 503 com código do servidor caíam no incerto, e o aviso ficava na tela mesmo depois de a
mensagem aparecer na conversa.

Medição nesta máquina: 7 dias de diário de uso, 0 envios incertos em 1.695 mensagens recebidas;
60 dias de transcripts, 0 mensagens duplicadas por falha de envio. O conserto é de correção da
regra, não de volume: por isso a chave de envio (idempotência) ficou de fora.

- **Recusa só com prova de que nada foi gravado.** Conexão que não abriu (nativo:
  `reqwest::Error::is_connect() || is_builder()`, em `input_not_sent`), 4xx exceto 408 (prazo
  vencido no meio do caminho) e 503 com um código da lista abaixo. Todo o resto continua incerto:
  corte depois de conectar, 5xx sem código, 502/504 de proxy, 200 ilegível, 503 com código fora
  da lista. A regra tem três cópias que mudam juntas: `input_not_sent` + `settle_input_refusal`
  (`desktop-native/src/api/mod.rs`), `maybe_written` (`crates/hangar-server/src/fleet.rs`) e
  `isInputRefusal` (`packages/core/src/api.ts`). A lista `INPUT_REFUSED_BEFORE_WRITE` é uma no Rust
  (`crates/hangar-api/src/lib.rs`) e outra no core.
- **Os 503 conferidos em `crates/hangar-server/src/session_write/`**, todos devolvidos antes de
  qualquer escrita na fila ou no agente:

  | Código | De onde sai |
  |---|---|
  | `server_starting` | `startup::guard` (`{"detail":"server_starting"}`, texto no `detail`) |
  | `runtime_unhealthy` | `route_write` com a entrada doente (`mod.rs`) |
  | `runtime_unavailable` | `no_runtime`, servidor sem o registro de sessões (`mod.rs`) |
  | `runtime_watcher` | fila da sessão que abre ou adormecida sem registro (`input.rs`), `bridge.rs` |
  | `orq_runs_unavailable` | `orchestration_guard` sem conseguir ler as execuções (`mod.rs`) |
  | `codex_terminal_unadopted` | Codex com terminal adotado que fechou em seguida (`route_write`) |
  | `codex_sidecar_invalid`, `claude_sidecar_invalid`, `antigravity_sidecar_invalid`, `opencode_sidecar_unreadable` | arquivo de sessão sem dono no Rust (`unowned.rs`) |
  | `erro_lista_indisponivel`, `erro_mux_indisponivel` | lista ou multiplexador fora ao procurar a sessão (`unowned.rs`) |

- **Exceção: `runtime_reply_lost` fica incerto.** As filas da sessão adormecida ou que ainda abre
  (`queue_while_asleep`, `queue_opening` em `input.rs`) devolvem 503 com o código do ator, e esse
  código (`runtime/protocol.rs`) pode vir depois de a linha ter sido gravada. Pelo mesmo motivo a
  lista é fechada: código novo de ator (`other_terminal_life_changed`, `queue_io`) nunca vira
  recusa sem ser conferido aqui.
- **O incerto some sozinho quando a conversa mostra a mensagem.** Vale uma `user_msg` com id fora
  do que estava na tela no Enter, que não começa com `queued-` (a linha da fila não prova entrega),
  com o mesmo texto (`matches_real` no nativo, `sameMessage` no Expo) e `ts >= Enter − 30 s` (folga
  para relógio adiantado). Sem `ts` (fala comum do Claude), só vale quando o histórico já estava
  carregado no Enter e não havia outra mensagem igual a caminho nem no painel "Na fila" (salvo no
  reenvio do próprio incerto). Igual mandado de outro aparelho e ainda sem eco não aparece em nenhum
  dos dois: o primeiro eco sem `ts` dele também prova. Cada prova sem `ts` deixa uma linha no
  `native.log` (sem texto nem nome), para separar esse caso depois. No nativo (`desktop-native/src/delivery.rs`) o texto que voltou ao campo sai
  dele só se ninguém o mexeu, como no Expo (`mobile/src/stores/chat.ts`).
- **Expo: queda de rede continua incerta.** O `fetch` do React Native não separa conexão recusada
  de corte no meio; só o 503 com código passou a ser recusa, e só no `/input`: o 503 do `/steer`
  continua incerto. `sendInputForServer` e o `request` de `mobile/src/chat/queueDelivery.ts` põem
  `code` no erro (`failureWithCode`).
- **`hangar-send` cortado confere na conversa do destino, nunca reenvia.** Lê
  `/history?limit=40` no mesmo servidor e token do envio, por `HANGAR_SEND_CHECK_SECONDS` (padrão
  6 s): prova é a fala do mesmo remetente (com ou sem o `servidor::` de quem recebe) e mesmo texto
  com hora `>= início − 30 s`, a `ts` da fala ou, na linha `queued-…`, a `queued_ts` da entrada
  na fila; o mesmo texto de outro remetente é outro recado, e fala igual sem hora não prova e deixa
  incerto (4). Servidor daqui fora antes de consultar os pares externos sai 2, como os outros
  "nada saiu". Saída 0 "chegou" e 4 em todo o resto (não apareceu na janela, fala igual sem `ts`,
  conversa ilegível, par externo). Não há saída "não chegou": o corte vem depois de o pedido sair, e
  o servidor ocupado (ator, fila que abre, trava da sessão) pode gravar o recado depois da janela.

Fora do conserto, notado: sem terminal, `Disposition::Unknown` ou `runtime_reply_lost` no
`session_write/input.rs` volta 400 `erro_envio_falhou`, que os clientes tratam como recusa (0 casos
nos 7 dias); e o `SEND_TIMEOUT_S = 30` do `skills/orquestrar/scripts/orq.py` mata o `hangar-send`
antes da conferência.

## Novidade barra o portão e peça nova ganha dica (28/11/2026)

O aviso de novidade só avisava (`continue-on-error`) e olhava só as pastas dos apps. Em 27–28/11 entraram
recursos e consertos que a pessoa percebe sem nenhuma novidade nova: o #555 mexeu em 4 arquivos de tela
e passou só com o aviso; o #579 e o #571 (pergunta da filha ligada) eram só de servidor e nem foram
cobrados; #566, #568, #559 e #576 saíram com `HANGAR_SEM_NOVIDADE` escolhido pela sessão. A tela de
Atualizações parou em 27/11 com quatro atualizações chegando depois.

O tour e as dicas do nativo ficaram iguais desde 31/10. Tarefas agendadas, Revisões, aba Revisão, aba
Mídia e o seletor de modelos ganharam âncora para o "Mostrar no app" da novidade, nenhuma ganhou dica:
quem já tinha visto o tour nunca soube delas pela tela.

Escolha do dono: o portão falha (mudança nas pastas dos apps ou commit `feat` em qualquer pasta, sem
arquivo novo), e a dica vira etapa da `hangar-novidade`, travada pelo teste
`every_anchor_has_a_tour_step_or_a_tip`. As cinco dicas que faltavam entraram no mesmo PR.

## Arquivo para a página do navegador embutido vai por caminho (28/11/2026)

Caso: anexar um vídeo num post do LinkedIn pelo navegador da sessão (nativo do Linux). Reproduzido numa
página local com `<input type=file>` escondido e um botão que chama `input.click()`:

- O clique no botão não abria nada. O Chromium do Linux roda sem janela, e sem interceptar o seletor
  (`Page.setInterceptFileChooserDialog`) ele o cancela calado.
- O agente não tinha verbo para campo de arquivo e tentou passar o arquivo em pedaços por `eval`. O
  `/cmd` do app tem teto de 128 KB no corpo e respondia 413 sem ler o resto: a conexão fechava com o
  corpo ainda chegando, e o MCP devolvia "o app desktop não respondeu: error sending request" (medido
  com 1 MB). Com 300 KB a recusa chegava ("corpo grande demais"), sem dizer o caminho certo.

Decisão:

- No Linux o painel intercepta o seletor desde que a página nasce; com o painel à vista, abre o
  seletor do sistema e entrega à página o que a pessoa escolher (`DOM.setFileInputFiles`). No Windows
  o WebView2 já mostra o dele.
- Verbo `upload <alvo> <arquivo...>` (CLI e tool `browser`): `input[type=file]` recebe direto; botão é
  clicado e o seletor que ele abre recebe os arquivos; sem alvo, o seletor que a página acabou de
  abrir. Só o caminho trafega, e o Chromium lê o arquivo do disco.
- O caminho passa antes pela rota `/file` do servidor da sessão (arquivo citado na conversa, fora do
  `.git`), a mesma regra dos arquivos do Hangar: o app não decide sozinho o que vai a um site de
  terceiro. Sessão de outra máquina recebe uma cópia em `~/.hangar/nav/uploads/<pid>/`, com teto de
  25 s, apagada ao fechar o navegador ou na subida seguinte do app.
- Corpo acima do teto é lido (até 64 MiB, só para quem tem o token) antes do 413, e a recusa aponta o `upload`.
- A citação não segura o agente: o próprio comando já cita o caminho, e um site com instrução escondida pode
  pedir uma chave. Por escolha do dono (29/11), o app recusa caminho sensível conhecido mesmo citado. Pastas
  só na pasta da pessoa (desta máquina ou `/home/<nome>`, `C:/Users/<nome>` de outra): `.ssh`, `.aws`,
  `.gnupg`, `.config`, `.hangar` (menos `worktrees`), `.claude*`/`.codex*`; em qualquer lugar, o arquivo
  temporário do cofre, `.env*`, chaves privadas e arquivos de credencial. Confere o caminho pedido e, na sessão
  desta máquina, o real; na de outra, o atalho só é visto pelo nome.

## Parte antiga da conversa em páginas no celular (09/12/2026)

Medido numa conversa Claude com Code Mode em que um pedido rodou cerca de 1.400 comandos: o histórico
inteiro tinha 3.345 itens e 37 MB (36 MB de resultado de Read e Bash; 6,7 MB em gzip). O servidor
entregava em cerca de 1 s, mas o iPhone, ao chegar no topo, pedia o arquivo inteiro e ficava uns 20 s
travado montando a lista, sem aviso. O toque seguinte só foi atendido 22 s depois, e a pessoa via o
topo parado. O desktop não trava: ele pede um `limit` 400 maior a cada vez que chega no topo.

Decisão:

- `/history` aceita `before=<id>`: devolve os `limit` itens logo antes desse evento, sem ETag (o cursor
  não entra na marca), com `x-hangar-history-page: before` (exposto ao navegador); evento ausente responde
  409 `history_cursor_missing`. A página relê o transcript inteiro no servidor, como o histórico completo.
- O Expo pede uma página por vez pelo primeiro evento da tela, mostra "Carregando histórico" no topo e
  para quando a página vem menor que a pedida. A página tem cancelamento próprio: a sincronia da cauda
  não a corta; o fundo corta, e a volta pede de novo, porque a lista só dispara o topo quando o
  conteúdo muda. Começo da tela que mudou no caminho pede de novo pelo primeiro evento de agora; página
  só com o que a tela já tem cai no histórico inteiro; o teto de 45 s vira "tocar pra tentar".
- Cortar o resultado dos comandos foi descartado: o app lê o resultado inteiro para a contagem de
  linhas, o cartão de página HTML e o id do subagente no fim do retorno do Agent.

## Navegador embutido: endereço de app da máquina vai ao sistema (15/12/2026)

- **Caso.** O login do Slack no navegador embutido redirecionou para `slack://…/magic-login/…` e, noutra vez, para
  `hangar://slack/callback`. No Chromium sem janela, o Chrome abriu o "Abrir este app?", modal da aba e invisível: a
  aba passou a descartar todo `Input.dispatchKeyEvent` e `Input.dispatchMouseEvent` (só `Input.insertText` passava)
  até o navegador fechar. Medido num Chrome 158 isolado: `location`, iframe, formulário e redirecionamento travam;
  `Fetch` não pausa o pedido de esquema externo; a flag `--disable-external-intent-requests` não muda nada.
- **Mecanismo.** O script `EXTERNAL_SCHEMES_JS` (engine.rs, com a lista de `model::BROWSER_SCHEMES`) cancela na página a
  navegação externa (link com e sem `target`, clique do meio, `location`, formulário, `window.open`, `iframe`), e o
  `Page.frameScheduledNavigation` entrega o endereço ao app. O redirecionamento do servidor sai da pausa de resposta
  do `Fetch` com `Aborted` (com 204 a aba ainda travava). Sem `Runtime.enable` nem binding: site que detecta
  automação veria o Runtime ligado. Quem abre é o `cx.open_url` da GPUI; `hangar://` entra na fila `AppLinks`, a
  mesma do link aberto pelo sistema. No Windows, o handler de navegação do wry e o `new_window_req_handler`.
- **Medição.** Nos 11 casos (location, replace, iframe criado, iframe que navega, window.open, link `_blank`, link
  comum, clique do meio, formulário, 302 → 302, 302 → `slack://`) a aba segue recebendo tecla e o endereço chega ao
  app. O salto de redirecionamento chega na fase de pedido sem `responseStatusCode` (com `redirectedRequestId`), então
  o `allowed_request` continua valendo para ele.
- **Política (escolha do dono).** Lista de permitidos em vez de lista de recusados: fecha esquema perigoso que ainda não
  conhecemos (`jnlp:`, `afp:`, a letra de disco que o ShellExecute rodaria). Sem exigir clique, porque o retorno de
  login chega por redirecionamento, mas com uma abertura a cada 2 s por aba: página que repete a navegação não abre o
  app sem parar.
- **Fica de fora.** O iframe de outro site que navega sozinho (outro alvo, sem o script) e o iframe com `src` externo
  escrito no HTML. Não testado no Windows. Cada documento de site paga mais uma pausa do `Fetch` (fase de resposta).

## Nova coordenação (Beta): filtro O(1) e pílula flutuante no Desktop e Expo (20/12/2026)

- **Filtro puramente local O(1) por evento:** com o Beta ligado e "Mostrar tudo na conversa" desligado na sessão, oculta `user_msg` de filha ligada (`[de: <filha>] [filha]`, `[de: <filha>] [filha-recado]` e recados diretos sem etiqueta `[de: <filha>]` cujo remetente está no conjunto de filhas conhecidas da sessão) e `assistant_msg` iniciado por `[coord-interno]` ou `[coord-update]` (`conversation.rs`, `packages/core/src/coordination.ts`). A única classificação por turno é a do [texto do meio de um turno automático](#texto-do-meio-de-um-turno-automático-vai-para-o-painel-23122026); a resposta final sem marcador nunca some. Mantém `incremental == build`. Prévia ao vivo segura a exibição apenas enquanto o início coincide com prefixo incompleto de `[coord-interno]` ou `[coord-update]`.
- **`[coord-interno]` some mesmo com o Beta desligado (22/12/2026).** A conferência automática do servidor, que [já saiu](superado.md#conferência-automática-da-sessão-parada-22122026), pedia `[coord-interno] conferido` às sessões, e as conversas gravadas ainda a trazem: com o Beta desligado a linha aparecia para o dono sem painel que a explicasse. Fora do Beta, desktop e Expo ocultam só esse prefixo, na conversa, na prévia ao vivo e no resumo da sessão, que segue com a resposta anterior. "Mostrar tudo na conversa" continua mostrando.
- **Pílula flutuante e painel largo com abas (atualizado em 21/12/2026):** no desktop (`desktop-native/src/app/coordination_float.rs`), pílula no canto inferior esquerdo (`left: 16 px`, `54 px` com `MessageRail`, `bottom: 10 px`) abrindo painel para cima até `860×580 px` (Proposta B aprovada pelo dono, com abas **Atualizações**, **Recados**, **Todas** e cada filha sem truncamento prematuro; boletins `[coord-update]` renderizados em Markdown selecionável e selos `Recado`/`Retorno` na linha do tempo), com reserva para `jump-latest` (`+46 px`) e desvio/minimização do plugin flutuante externo (`ext_float`); no Expo (`mobile/src/chat/CoordinationFloat.tsx`), pílula a `24 pt` da esquerda abrindo folha inferior até `86%` com as mesmas abas e Markdown nativo. Absorve a faixa `linked_children` / `LinkedChildren` para relações pai-filha mantendo pares horizontais e grupos mistos.
- **Avisos automáticos na aba Avisos (22/12/2026, escolha do dono):** com o filtro ligado, todo `[painel: …]` e todo `The X plugin sent a message:` sai da conversa para a aba **Avisos**, também em sessão sem filhas (a pílula conta só os avisos). `[grupo: <filha conhecida>]` vai para **Recados**; de outra sessão, e `[de fora: …]`, ficam na conversa. Aba própria porque os avisos são centenas e esconderiam os boletins. O agente recebe tudo igual.
- **Relato de subagente na aba Avisos (23/12/2026, pedido do Waldir):** o relato de um subagente do próprio agente também sai da conversa,
  com o nome dele no aviso. Antigravity e equipe do Claude chegam do leitor como `[de: <nome>] [subagente] …`; o `<subagent_notification>` do
  Codex é reconhecido no cliente (`coord_message` no desktop, `classifyCoordinationPeer` no core). O pedido do principal, lido dentro do
  subagente, não leva a etiqueta. Com o Beta desligado, continua como bolha ou cartão.
- **Mensagem escondida não parte o grupo de ferramentas:** ela não chega ao `flush_run` nem move a `frontier` do incremental. Antes, chamadas vizinhas na tela viravam uma linha "Rodou 1 comando" cada.
- **Tamanho do painel no desktop:** arrastado pelas bordas de cima e da direita ou pelo canto, gravado em `appearance.coord_panel_size`. A janela menor encolhe o painel sem apagar a escolha, e só a medida puxada é gravada. O arrasto ouve o mouse na janela toda, porque o painel cobre a raiz.
- **Faixa de mod que não desenha nada** (nulo, texto em branco, caixa sem borda nem fundo) não segura a barra do rodapé: `shown_band` devolve `None`.

## Texto do meio de um turno automático vai para o painel (23/12/2026)

- **Caso.** A coordenadora abria a resposta a uma filha com uma frase solta ("A sessão está trabalhando…"), chamava comandos e
  fechava com `[coord-interno]`. Só a última saía da conversa.
- **O que sai.** Com o filtro ligado, a fala seguida de outra chamada e de outra fala, num turno aberto por filha, vigia ou plugin, vai para o
  painel como nota interna (`conversation/mid_turn.rs` no desktop, `midTurn` no core). As linhas de comando continuam na conversa.
- **O que fica.** A última fala do turno, quando sem marcador, mesmo com uma chamada depois dela; e a fala que antecede `notify_owner`,
  pergunta, página ou `request_secret`. São para o dono. Depois de uma pergunta, o turno passa a ser dele.
- **Turno do dono não muda.** O recado que chega sem o agente ter fechado o turno com uma fala entrou no meio dele (`gentle()`, `turn/steer`),
  e o turno segue sendo do dono. Mensagem do dono no meio de um turno automático o torna dele. Começo de conversa cortado conta como do dono.
- **Outro recado no meio do turno automático** (coordenadora com muitas filhas) não o fecha: as falas à espera continuam à espera.
- **Turno em curso.** A última fala e a prévia ao vivo esperam no painel; quando o turno acaba, a fala volta à conversa. O incremental
  refaz só do trecho dela em diante (`turn_over`).

## Balão do tour no Expo só com a peça à vista (22/12/2026)

- **Caso.** Em Custos, o balão aparecia longe da peça ou fora da tela. As abas nativas ficam todas montadas e a tela
  de baixo da pilha também, então peças escondidas se registravam; a peça abaixo da dobra recebia balão assim mesmo; peça
  mais alta que a tela jogava o balão para fora; e só a lista de sessões avisava a rolagem.
- **Regra.** `Pagina` esconde as peças sem foco (`TourHidden`) e leva a página até a peça (`usePageScroll`). `tour/placement.ts` recorta a peça à
  área visível e escolhe embaixo, em cima ou sobre ela, sempre dentro da tela. A medida desconta a origem da camada, que no
  Android não começa no mesmo ponto da janela.

## Folhas de Custos no tamanho do conteúdo (22/12/2026)

- **Caso.** O período tinha seis linhas e abria uma folha quase do tamanho da tela: `scrollable` faz a true-sheet ignorar a
  altura do conteúdo no detent `auto`. O filtro abria um cartão no meio da página e cada linha dele, outra folha grande.
- **Regra.** Folha `auto` com `View` comum e `SheetScroll` (até 60% da altura) na lista; o filtro troca de conteúdo na
  mesma folha. `NativeTabs.Trigger.Badge` com texto aparece mesmo com `hidden`: sem valor, o selo não é montado.

## Pergunta longa presa no Android (01/01/2027)

- **Caso.** Com uma pergunta longa, dava para descer até as opções, e puxar para voltar ao começo fechava a folha; o título ocupava
  quase a tela toda.
- **Causa.** O `BottomSheetBehavior` fica com o arrasto para baixo, porque a `ScrollView` do React Native nasce sem rolagem aninhada no Android.
- **Tentado e insuficiente.** `nestedScrollEnabled` faz o arrasto curto rolar, mas o embalo que chega ao topo ainda fecha a folha
  (visto no emulador, Android 16).
- **Solução.** `mobile/src/ui/OverlayPanel.tsx` sobre a tela de baixo, com alça, voltar e toque fora. Primeiro só na pergunta e na
  Atividade; depois em todas as rotas de folha, que tinham a mesma causa. O painel solta o teclado antes de montar o conteúdo, como a
  folha nativa fazia. O texto da pergunta tem três tamanhos, pelo comprimento (`questionSize`); o menor empata com o nome das opções.

## Resposta escondida pelo teclado (02/01/2027)

- **Caso.** Numa pergunta longa, "Digitar resposta" abria o teclado, e o campo ficava embaixo dele: a pessoa digitava sem ver.
- **Causa.** O `KeyboardAvoidingView` só encolhe a folha. O campo está no fim da rolagem, e nada rolava até ele. Visto no emulador, Android 16.
- **Solução.** `KeyboardAwareScrollView` no `AskStepper`, com folga para o Confirmar. O campo cresce em linhas, sem aceitar quebra: o
  servidor recusa resposta de terminal que a traga (`terminal_input.rs`).

## Folha rolável sem rolagem dentro (01/01/2027)

- **Caso.** No Android com três botões, "Convidar para parear" ficava embaixo da barra do sistema, e a folha não rolava.
- **Causa.** Com `scrollable`, a true-sheet 3.11 procura uma `ScrollView` no conteúdo e põe nela a margem da barra e a do teclado
  (`setupScrollable`, em `TrueSheetContentView.kt`). Sem nenhuma, sai calada. Cinco folhas tinham `View` comum: convite e aceite de par,
  pessoas na sessão, convites da empresa e convite no login.
- **Sem prova ainda.** Em aparelho: a rolagem até o último botão, com e sem o teclado aberto.

## Folha do app só desmonta depois de sair (22/12/2026)

- **Caso.** Em Custos, tocar em "1 dia" mudava o relatório, mas a folha continuava aberta marcando "30 dias" até ser arrastada.
  A folha era escrita `{open && <Sheet open>}`: ao fechar, saía da árvore ainda apresentada, e a true-sheet 3.11 no iOS põe no
  lugar uma foto do conteúdo e não a dispensa. O botão Fechar tinha o mesmo defeito.
- **Regra.** Fechar é `open={false}`; desmontar, só no `onDismiss`. Em Custos e Estatísticas isso é o `ReportSheet`; na Memória,
  o `useSheet`. Folha que abre outra ao escolher espera a primeira sair, porque o iOS não apresenta durante a saída.

## Peças próprias da tela de Custos no nativo (22/12/2026)

- **Caso.** O redesenho aprovado em mock saiu diferente no app: usava os cartões, botões e cores que já existiam em
  `costs.rs`, e o mock pedia pílulas com marcador que desliza, título sem ícone, barras finas e outra paleta. Mudar as peças
  comuns mudaria também Estatísticas, Status, Worktrees, Missão e Reviews.
- **Regra.** O visual de Custos fica em `costs/ui.rs`; as peças de `costs.rs` continuam as das outras telas.
- **Comparação de semanas.** Sem a % guardada da semana comparada, abre em tokens nos dois apps: a linha da % teria um lado só.
- **% do limite por dia.** Sai das leituras da cota, partidas na meia-noite de UTC-3 como os dias do relatório, com a mesma conta nos dois
  apps (`day_shares` em `costs/week_compare.rs` e `weekDayPct` em `packages/core/src/weekLimit.ts`): quem muda uma muda a outra.
  Queda de mais de 3 pontos para menos da metade é reset dado, e o dia soma o antes e o depois; a menor que isso é
  correção do provedor e não conta como gasto; lacuna de mais de 12 h ou leitura parada há mais de 2 h
  deixa o dia sem número. Com filtro ou sem todas as máquinas ela não aparece: é da conta inteira, e o valor ao lado seria de um
  recorte. No desktop o mesmo vale para camada desligada na legenda, menos o cache lido, que nasce desligado em tokens.
- **Reset dado no meio da semana.** A semana continua desde a renovação. Quem reconhece o reset é o servidor (`resets` em
  `/api/costs/week`, regra em `hangar_quota_history::resets`, a mesma queda acima). Barra, anel e curva do limite mostram a % de agora;
  previsão e ritmo contam a partir do reset; valor de cada 1%, comparação de semanas e limite das contas usam a soma de antes e
  depois, que passa de 100%, porque o gasto delas também é o da semana inteira. O reset fica marcado nos dois apps: linha neutra com dia
  e hora na curva da comparação (e na do limite, no celular), "antes + depois" junto da % somada e a data no resumo ou na linha da
  conta. Com mais de um, cada um tem a linha e só o último tem rótulo.

## Navegador embutido: ação diz o que mudou e abertura espera a página (23/12/2026)

- **Caso.** Página montada por JavaScript termina a carga ainda no "Carregando…": o `open` respondia ali, e o agente lia a
  tela vazia. Depois de cada clique ele pedia outro `snapshot` inteiro para achar a diferença. Para ler formulário ou
  tabela, escrevia `eval`. O `ardia browse` já resolvia os três; aqui a mesma ideia mora no controlador do app, igual com o
  Ardia, o Chromium ou o WebView2, sem chamar comando do Ardia.
- **Pronta.** Carregada, sem requisição em voo, rede calada há 500 ms e DOM parado há 500 ms, ou só a rede parada há
  1,5 s (relógio e carrossel mudam o DOM para sempre). Requisição em voo há mais de 5 s é consulta longa: não segura e vira nota
  (no `wait --idle`, isso vale para a que já corria antes dele; a que sai durante a espera segura até 14 s, porque a comparação
  visual espera até 8 s por requisição lenta de verdade). A rede só conta como calada desde o começo da espera, e o
  `about:blank` do navegador recém-aberto não é página pronta.
  Teto de 10 s depois da carga no `goto` e de 12 s no `open`. O `Network` liga no nascimento do navegador, porque a espera só conta a
  requisição que viu sair, e com os tamanhos de buffer em 0, para o Chromium não guardar corpos que ninguém lê.
- **Iframe em outro processo (25/12/2026).** Em 9 aberturas medidas depois do PR #1190, 5 voltaram com a nota da consulta longa, entre elas
  as 3 de `html_render`, cujo HTML vai num iframe isolado. O Chromium anuncia o documento do iframe na sessão da página e o fim
  dele só na sessão do iframe, que o app não ouve (Puppeteer e Playwright tratam o mesmo caso). As requisições do quadro
  deixam de contar no `Page.frameDetached` (`swap` ou `remove`): até ali o iframe segura a espera, e os 500 ms de rede calada
  recomeçam. Depois da troca, o que o iframe ainda carrega não conta: o que a página cria depois da própria carga pode
  sair em branco na resposta, sem nota. Só vale para o Chrome completo e o Ardia: o `chrome-headless-shell` não isola o iframe e
  já respondia em 0,7 s. Nos outros dois, a regra de espera repetida num script contra o navegador real caiu de 5,1 s para 0,6 a 0,8 s.
- **Diferença.** Compara o que se aciona mais títulos e avisos (`alert`, `status`, `dialog`), pelo id do nó na árvore de
  acessibilidade. Avisos vêm primeiro, com teto de 8 por papel e 30 no total. Nó trocado por um igual só é casado
  com a ref antiga quando o par é único: com dois "Excluir" iguais, dizer qual virou qual poderia apagar a linha errada.
- **Por pedido.** São duas leituras da árvore por ação. O Jev, o print de antes e depois e clientes antigos não pagam por elas,
  porque a diferença só sai com `changes: true`. App antigo ignora o campo, e recusa o `wait --ready` sem estragar o `open`.
- **Senha.** `form` e `query` não tiram da página o valor de campo `password`, de campo com `autocomplete` de senha, cartão ou
  código de uso único, nem do que o cofre preencheu. Campo que a árvore já mostrou como senha segue escondido
  nela, no `form` e no `query` quando a página o revela. Cartão em campo de texto sem `autocomplete` é texto comum para a
  página, e sai. O `network` esconde na URL o valor de token, código e senha, porque agora escuta desde o login.
- **Sem prova ainda.** Os prazos são escolha, não medição em páginas reais.

## Player de vídeo do Expo com controles próprios (23/12/2026)

- O visor do celular (`mobile/src/features/attachments/VideoPage.tsx`) desenha os controles dele sobre o `expo-video`, com
  `nativeControls` desligado: os do sistema escondem a velocidade e não deitam a tela.
- **Tela cheia deita o vídeo largo mesmo com a rotação travada.** Enquanto `lockLandscape` vale, `applyOrientationLock`
  não age, porque virar a tela muda as dimensões e o layout reaplicaria o retrato. Vídeo em pé continua em pé; a proporção
  vem do quadro, já que o tamanho da faixa ignora a rotação gravada.
- **Velocidade só se aplica tocando.** No iOS, mudar `playbackRate` de um vídeo parado o põe para tocar. No Android,
  `preservesPitch` vem falso e precisa ser ligado, ou a voz muda de tom.
- **Área tocável sobre o vídeo tem fundo, ainda que quase transparente.** Sem fundo, o RNGH no Android entrega o toque
  também aos gestos do vídeo atrás dela.
- **Os botões centrais ficam durante o carregamento.** Cada pulo carrega por um instante; sem eles, o toque seguinte cai
  no vídeo e esconde os controles.

## Ponto do autocompact no anel de contexto (23/12/2026)

- **O Claude compacta 33 mil tokens antes do limite configurado.** Medido com o limite em 400 mil: a compactação saiu com
  367 mil. Com 550 mil, 25 compactações automáticas de 23 e 24/12 saíram entre 513 e 526 mil, perto dos 517 mil esperados
  (`compactMetadata.preTokens` das linhas `compact_boundary` dos transcripts).
- **De onde sai o limite**, nesta ordem, no `settings.json` da conta com o `.claude/settings.json` e o
  `.claude/settings.local.json` da pasta da sessão por cima: `env.CLAUDE_CODE_AUTO_COMPACT_WINDOW`,
  `modelSettings.<modelo>.autoCompactWindow`, `autoCompactWindow`. Desligam: `autoCompactEnabled: false`,
  `DISABLE_AUTO_COMPACT` e `DISABLE_COMPACT`.
- **Sem limite configurado não há risco.** A documentação do Claude Code só diz que os modelos de 1 milhão compactam perto de
  400 mil ou depois; um risco nesse ponto seria chute.
- **O que o servidor não lê:** a opção `--autocompact` e a variável definida só no shell que abriu a sessão. Limite
  `auto` e `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE` também ficam sem risco. Um `autoCompactWindow` do projeto não vence o
  `modelSettings` da conta, embora no Claude a precedência entre os dois valha só dentro do mesmo arquivo.
- **Janela só presumida não ganha risco:** sem janela declarada, medida ou aprendida o servidor supõe 200 mil, e numa sessão
  de 1 milhão o ponto cairia cedo demais.
- **Por que nunca vermelho:** chegar ao ponto só faz o Claude resumir a conversa. Vermelho dizia que a janela ia acabar.
- A web não mostra o risco: ela só recebe conserto.

## Escolher o limite do autocompact (24/12/2026)

- **Por que três lugares.** O limite só existia no `settings.json`. Num campo de Configurações ninguém o acharia: o cartão do
  anel é onde a pessoa vê o ponto, e o aviso de compactação é a hora em que ela quer mudá-lo. Nada recomenda um valor: não há
  medição que diga qual é melhor.
- **Por que copiar na hora.** O espelho das contas só rodava ao abrir sessão, e uma conta parada ficou com 400 mil depois de o
  principal passar a 550 mil. Ele copia chave presente e não apaga a ausente: por isso o `env` que esvazia fica como `{}`.
- **Por que a variável e não `autoCompactWindow`.** `CLAUDE_CODE_AUTO_COMPACT_WINDOW` vence o limite por modelo; a chave geral
  perde para ele. Sem ela, "o Claude escolhe" devolve a vez ao `modelSettings` e ao automático.
- **Conversa aberta:** a documentação do Claude Code diz que ele relê o `settings.json` com a sessão viva e não lista `env` entre
  as exceções. Não foi medido isoladamente, e a tela não promete nem uma coisa nem outra.
- **"Compactar a partir de" acima do ponto nunca vale:** a conversa é compactada antes de chegar lá. A linha avisa e não muda o
  valor.

## O nome da aba não divide a linha com o estado (23/12/2026)

- "Esperando você" e a data do agendamento ficavam na linha do nome e não encolhiam. Juntos, deixavam o nome em poucas
  letras ou sem nenhuma, no Linux e no Windows.
- A placa de cima já existia para máquina e conta. A espera vai antes delas e não encolhe; quem corta é o nome da conta. A
  placa aparece mesmo na aba sem máquina nem conta.
- O agendamento só desce quando o layout tem linha de baixo e os selos estão na linha do nome. Sem linha de baixo ele fica
  onde estava.
- **Pendente:** as duas posições são fixas no desenho da aba. O editor de layout não mostra nem move o agendamento sozinho,
  porque ele ainda faz parte dos selos.
- No Automático a aba mostrava dois sinais de trabalho, um no avatar e outro no fim da linha. Ficou o do avatar.

## Atividade do celular diz o que cada subagente faz (24/12/2026)

- **O que não se entendia.** As linhas repetiam o começo do pedido, muitas vezes um caminho de pasta, e o detalhe era a
  conversa inteira, sem dizer em que ponto o subagente estava. Agora a linha traz a ação de agora no gerúndio, e o detalhe
  abre pelo estado, pela resposta e pelo pedido, com as etapas embaixo.
- **Título.** É a descrição que o Claude grava no lançamento (`description` no `.meta.json`, que o servidor passou a mandar).
  Sem ela, a primeira linha do pedido que diz o que fazer (`subagentRunTitle`, no core), sem o lugar nem "só leitura"; é
  leitura de texto livre, e pedido fora desse formato cai na primeira linha como está. Irmãos pedidos juntos viram um lote
  com o começo comum (`groupByTitle`).
- **Por cima, e não no lugar.** Trocar uma pela outra perdia a rolagem da lista ao voltar. O arrasto da borda é da própria
  tela: dentro da folha o iOS não tem o voltar dele, e no Android o gesto do sistema chega pelo `hardwareBackPress`.
- **Mensagem de quem.** O transcript do subagente não diz se quem escreveu foi a pessoa ou o agente que o abriu. A mandada
  daquela tela aparece como "Você" enquanto ela está aberta; as outras, como "Mensagem".
- **Sem prova ainda.** Em aparelho: o arrasto, a folha do iPhone com a lista e o detalhe montados juntos e o TalkBack.
- **Pendente:** o nativo segue com o desenho anterior.

## Menus da sessão no celular em folha própria (24/12/2026)

- **Caso.** Segurar uma sessão no iPhone abria a folha padrão do sistema com 11 botões empilhados, sem ícone nem grupo: a
  `ActionSheetIOS` não aceita nenhum dos dois. O "⋯" da conversa era outra lista comprida, sem rolagem: em tela baixa os últimos itens
  ficavam cortados.
- **Por que não o menu nativo.** O `MenuView` no toque longo engolia o toque simples da linha dentro da gaveta.
- **Desenho.** Quatro atalhos no topo, linhas agrupadas, e o que é raro ou pede confirmação numa tela de dentro da mesma folha. Grupo
  com um item só aparece direto. "Só com a sessão parada" é dito uma vez para os itens que dependem disso.
- **Quem monta.** A lista, com a sessão relida a cada rodada. Montada pela linha, a folha saía da árvore quando a sessão mudava de
  seção com o menu aberto. Sessão que sumiu fecha o menu.
- **Leitor de tela.** As ações continuam também na própria linha, pela mesma regra (`useSessionActions`).
- **Sem prova ainda.** Em aparelho: a altura da folha mudando entre as telas, o giro do × e a rolagem com texto ampliado.
- **Só no celular.** O nativo e a web seguem com o menu deles.

## Seletor de modelos do celular igual ao do computador (24/12/2026)

- **Caso.** A conversa nova e a aberta tinham telas diferentes, e as duas piores que a do computador: três modelos "em destaque" e
  um toque a mais para ver o resto, o raciocínio em outra página, modelos repetidos com o id cru do lado e um "Concluir" que não
  concluía nada. Na aberta, o rodapé passava por cima de "Trocar a conta" e "Provedores do Claude".
- **Causa do rodapé.** Com `scrollable`, a true-sheet 3.11 no iOS estica a primeira rolagem que acha até o fim da folha
  (`updateScrollViewHeight`), sem contar o que vem depois dela. Sem `scrollable`, com detent `auto` e altura calculada, a rolagem
  fica entre o cabeçalho e o rodapé.
- **Uma peça.** O dono escolheu, entre duas propostas, a barra de agentes ao lado, como no computador. A lista, os favoritos e a
  busca moram no core (`modelPicker.ts`); o rodapé é de quem abre: raciocínio na aberta, e mais velocidade, padrão e "Mais opções"
  na nova.
- **Outro agente na conversa aberta.** O toque só marca; quem leva é o botão do pé, para a conta com menos uso entre as que têm o
  modelo, e o servidor espera o turno acabar. A escolha manual da conta continua em "Trocar a conta", na aba Sessão.
- **Favoritos.** A chave guardada é a de antes, `models.favorites.opencode`, para não perder os já marcados; os dos outros agentes
  entram nela com o agente na frente.
- **No aceite de par** a tela já é uma folha, então o mesmo conteúdo abre preso à pílula.
- **Conta que não recebe.** Fica de fora a cheia, a que falhou na leitura e a adicional do Antigravity, que a troca recusa. No Kimi, a
  conta é o provedor do `config.toml`, e não o começo do alias: `/api/agent-models` mandava o segundo, e a troca não achava a conta.
- **OpenCode na barra.** Só aparece quando `/api/agent-models` diz que a máquina o tem, e recebe a conversa por `opencode:default`.
  Essa rota é a mesma do `@` e lê o catálogo dele ao abrir o seletor, porque a busca e os favoritos juntam todos os agentes; no
  computador a leitura espera a aba do OpenCode.
- **O pé da conversa nova é curto.** A primeira versão publicada fugiu da proposta aprovada: provedor do Claude e motivo de cada agente
  ausente em cima da lista, raciocínio em duas linhas, duas caixas de padrão e "Mais opções" em linha própria. Sobravam menos de duas
  linhas de modelo. Provedores do Claude têm aba própria; o motivo só aparece na aba do agente ausente; "Em todas as minhas máquinas"
  fica em "Mais opções", mas a falha dela aparece no pé.
- **Raciocínio é uma barra com paradas** (`ui/StopSlider.tsx`), a mesma na conversa nova e na aberta. Os pontos dizem onde ela para, o
  cérebro da bolinha enche com o nível e cada nível tem a sua comemoração, da menor à maior; a força sai da posição, então o último
  nível é sempre o mais forte, com três ou com seis. A escolha só sobe ao soltar, e a bolinha volta se a gravação falhar. Só o arraste de
  lado é da barra: rolar a tela por cima dela não troca nada. Na conversa nova a primeira parada é "Padrão"; no Codex e no OpenCode ela
  mostra os níveis do modelo padrão, e escolher um fixa esse modelo. Os níveis são os do modelo, nunca palpite pelo nome: o servidor repassa
  os `supportedEffortLevels` do CLI do Claude como `efforts` (o Haiku 5.5 tem os cinco e o Opus 4.6 não tem `xhigh`), e o palpite só vale em
  servidor antigo. `ultracode` é do `/effort` do terminal. Na aba de outro agente a barra só aparece depois de escolher um modelo dele. A folha nativa fica fora da raiz de gestos do app: a barra traz a própria `GestureHandlerRootView`.
- **Permissão fora de "Mais opções".** Na conversa nova é um bloco no pé, que abre uma página da mesma folha com o que cada modo faz;
  na aberta os modos ficam direto na aba Sessão. A velocidade foi para "Mais opções" na conversa nova. As frases são só dos modos do Claude: em outro agente o mesmo nome pode agir diferente.
- **Uso.** O contexto vem primeiro, com o que ele quer dizer, e os números raros ficam atrás de "Ver tudo". O limite de compactação usa
  ali uma barra de seis paradas; a de passo fino continua nos ajustes do servidor e no aviso de conversa compactada.
- **Linha da lista.** A `LegendList` só redesenha a linha que muda: sem `extraData`, o toque usava funções de um desenho antigo.
- **Sem prova ainda.** Em aparelho: a altura da folha com o teclado aberto, o TalkBack e o arraste da barra dentro do pé que rola.

## Modelos do OpenCode por família (25/12/2026)

- **Caso.** Com chave de vários provedores a lista passa de 250 linhas, em blocos por provedor, e o mesmo modelo aparece em três ou
  quatro. Numa máquina real, 259 linhas eram 173 modelos.
- **Uma linha por modelo.** O servidor manda em cada um o `offer` (`ModelOffer`): a chave que junta o mesmo modelo, a família, o
  lançamento e o preço. Quem o oferece vem em "Usar por", na ordem grátis, plano Go e menor preço; o provedor em uso continua marcado.
- **Ordem.** Favoritos, os três últimos usados e as famílias, fechadas, com três nomes de amostra. Aberta, a família mostra os seis
  mais novos e o resto atrás de "Mostrar mais". Família de um modelo só vai para "Outros"; até doze modelos a lista é corrida.
- **Filtros.** Todos, Grátis, Go, OpenCode e um por provedor conectado, com a contagem. O grátis do OpenCode sai do filtro OpenCode,
  porque tem o próprio. O filtro fica guardado por aparelho; o de um provedor que saiu volta a "Todos". A busca obedece a ele e, sem
  resultado, oferece procurar em todos, contando também os outros agentes. Na busca que junta agentes, o da conversa vem antes, para
  o Enter não levá-la embora, e a linha diz o provedor.
- **O provedor da pessoa vence o preferido.** Buscar pelo nome dele, a estrela e o recente usam o provedor pedido, marcado ou usado.
- **Preço zerado fora do provedor `opencode` não é grátis:** num login por assinatura ele vem zerado, então a linha fica sem rótulo,
  mas vem antes do que é cobrado por uso.
- **Onde moram as regras.** `packages/core/src/openCodeOffers.ts` e `desktop-native/src/app/controls/offers.rs`, com os mesmos casos de
  teste. Valem na conversa aberta e na nova, nos dois apps, e no celular também no formulário de Nova sessão.
- **Servidor antigo** não manda o `offer`, e a lista por provedor continua.
- **Sem prova ainda.** Em aparelho: a altura do pé com "Usar por" e o raciocínio juntos.

## Cache do Metro na OTA (25/12/2026)

Cada OTA transformava de novo os cerca de 5.400 módulos de cada sistema: no run 51697170209 e no 51699404707, quase
todo o tempo do job (864 s de 913 s no segundo) era o empacotamento. O Metro já guarda cada módulo pronto em
`/tmp/metro-cache`, com o conteúdo do arquivo na chave, e o runner começava sempre vazio.

Guardar a pasta não bastava: com `--environment`, o `eas update` empacota sempre com `--clear`, e o Metro começa apagando o
cache ("Bundler cache is empty" no log da OTA). Ele faz isso porque o valor das `EXPO_PUBLIC_*` fica gravado nos módulos. O
workflow empacota num passo próprio, com o mesmo ambiente e os mesmos argumentos (`eas env:exec` e `expo export`), põe essas
variáveis na chave do cache e publica com `--skip-bundler`.

Medido no run 51739436440, com os passos do workflow menos a publicação: 968 s sem cache, 170 s com ele e 171 s com um
arquivo do core mudado. O cache tem 280 MB, 83 MB compactado. O pacote sem cache saiu com o mesmo sha256 do `expo export`
direto (run 51718679618). Com cache, um sistema por vez, o resultado é byte a byte o mesmo. Com os dois juntos o sha256 pode
variar, com ou sem cache: eles dividem a numeração dos módulos, e ela segue a ordem em que terminam; o conteúdo e as
dependências dos 5.312 módulos do iOS e dos 5.401 do Android saíram iguais.

A chave do Actions leva o que o Metro não vê: lock, `app.json`, configuração do Babel e do Metro e as `EXPO_PUBLIC_*`. O
`restore-keys` exige o mesmo hash: cache de outra versão dos plugins daria módulo velho. A semana no fim da chave regrava o
cache; com ela parada, os cerca de 580 arquivos editados entre 15 e 25/12 seriam refeitos em toda OTA.

## Mensagens que sumiam ao abrir a conversa no celular (26/12/2026)

- **Caso.** A abertura lê os 400 últimos eventos e só depois conecta. A conexão sem cursor recebe as 200 últimas linhas; se o agente
  gravou mais do que isso entre uma coisa e outra, o meio não vinha por nenhum dos dois, e a conversa ficava com o buraco até ser
  reaberta. Medido em Node com o `chat.ts` de antes, em conversas sintéticas do tamanho p50 e p90 das reais: 300 linhas no
  intervalo deixavam um buraco de 25 e 42 eventos; 2.000 linhas, de 441 e 756.
- **Conserto.** A conexão pede `settled=1` e o servidor avisa o fim do reenvio com `caught_up`. Primeiro evento do reenvio já na
  tela prova que não falta nada. Sem a prova, a cauda é relida e entra no lugar certo. A dívida sobrevive à queda da conexão, e a
  releitura que falha se repete com espera de 3 s que dobra até 30 s.
- **Ids que não provam.** `held:`, `delivery:` e `repl-eval:` o transcript repete em linhas novas (`is_dedup_id` do servidor); a bolha
  da fila e a nota local não são dele. São pulados, e decide o evento seguinte.
- **Cauda que nem chega ao que a tela tinha.** A lista é trocada pela do servidor, sem a nota local nem a bolha da fila que ele não
  devolveu: a sobra virava o cursor da parte antiga, e o buraco ficava.
- **Estado ao vivo.** A releitura roda com a conexão aberta: o que entra no meio não apaga a ferramenta, o raciocínio nem a prévia da
  tela; só o que veio depois do último evento já mostrado os substitui.
- **Custo.** A abertura comum não ganha pedido novo; só a que ficou sem prova relê a cauda. Servidor sem `settled` não manda
  `caught_up`, e a conversa fica como era.
- **O reenvio continua em 200 linhas.** Encurtar para 32 e guardar o ETag desde a abertura foi tentado no #1314 e fechado: no
  Android o cache HTTP do sistema já evita baixar de novo, e o ganho medido no aparelho foi nenhum. Desde 29/12/2026 as 200 linhas
  só valem para conexão sem cursor, e o ETag da abertura é guardado:
  [Histórico diz de onde a conexão continua](#histórico-diz-de-onde-a-conexão-continua-29122026).

## Histórico diz de onde a conexão continua (29/12/2026)

- **Caso.** O celular baixava o mesmo trecho duas vezes. Na volta do fundo ele lia os 400 últimos eventos e abria o SSE com a posição
  de antes, e o servidor reenviava, sem compressão, tudo o que o `/history` acabara de trazer. Na abertura, a conexão sem posição
  recebia as 200 últimas linhas, também repetidas. Bytes do reenvio, p50, levantados antes de implementar, sem aparelho nem o código novo:

  | Conexão | Antes | Com o cursor do histórico |
  |---|---|---|
  | volta com 50 / 150 / 350 eventos perdidos | 43 / 155 / 427 KB | cerca de 1,3 KB |
  | abertura | 54 KB | 1,6 KB |

- **Cursor.** A cauda do `/history` leva em `x-hangar-history-cursor` a linha do último evento devolvido, no formato do
  `last_event_id`. Ele sai da própria leitura, que é sequencial: tudo o que vem antes dessa linha já foi lido, e o que foi gravado
  depois chega pela conexão. A linha do cursor volta, e a tela a reconhece pelo id ou pela própria posição (há linha
  que só gera ids que o transcript repete): é ela que prova que nada ficou no meio.
- **Texto que mudou.** O reenvio corrigia o evento que o histórico anterior trouxe incompleto (no Pi e no omp, o pedido lido antes da linha
  de contexto que o acompanha). Com a conexão à frente, a correção é da costura: o que já estava na tela e o servidor devolve
  diferente passa a ser o dele.
- **Quando o cabeçalho não vem.** Página antiga e detalhe de trecho; conversa composta de mais de um agente; troca de agente que o
  servidor não conseguiu conferir; resposta sem evento do transcript; e linha regravada pelo `--resume` depois do último evento,
  porque o leitor que começa ali não tem com o que compará-la e a mostraria de novo. O app segue como antes.
- **`/clear` entre a leitura e a conexão.** A chave do cursor é outra, o servidor manda a cauda da conversa nova, o primeiro quadro não
  está na tela e a cauda é relida. Por isso o cursor do histórico passa pela mesma prova da conexão sem cursor.
- **304.** Não traz cursor: o arquivo não mudou desde a leitura que o trouxe, e vale a posição que a conversa já alcançou.
- **Recusado:** encurtar o reenvio para 32 linhas (#1314). Aqui a economia não depende de quantas linhas entraram no meio.
- **Efeito do ETag guardado.** A conversa solta da memória fica com os 80 últimos eventos; reaberta sem mudança, o 304 a deixa assim e a
  parte de cima vem ao subir, como já acontecia da segunda volta em diante.
- **Sem prova ainda.** Nada foi medido em aparelho: nem o tempo de abertura e de volta, nem o tráfego real. No Android o cache HTTP já
  poupava o corpo do `/history`; o reenvio do SSE não passa por ele.

## Ferramentas em resumo e marcas das próprias mensagens no celular (24/12/2026)

- **Caso.** Na sessão da migração para o Bun, subir a conversa no celular só trazia chamadas de ferramenta. O transcript tinha
  27.903 eventos: 37 mensagens do dono, 428 textos do agente, 1.492 raciocínios e 25.946 chamadas e resultados. Em páginas de
  400 eventos são 70 páginas, 58 delas sem mensagem do dono e 6 sem texto nenhum.
- **Esconder só na tela não resolve.** A página que só tem ferramentas não muda a altura da lista, e a lista não pede a
  seguinte: a pessoa continuaria presa no topo. Por isso o resumo é do servidor, e cada página traz conversa.
- **Cursor.** O evento `work` leva o id do primeiro item do trecho, que é um cursor válido. O resultado de ferramenta mantida que
  cai no meio de um trecho sai depois do resumo, e a página nunca começa por resultado: o corte ali contaria o trecho duas vezes.
  Os resultados são lidos da conversa inteira, porque o de uma chamada pode estar depois do cursor.
- **Resumo, e não sumiço.** Esconder tudo sem deixar rastro foi recusado: a pessoa quer saber que o agente pensou, leu e editou. A
  linha fica sempre, e esconder é opção, para todas as conversas do aparelho. Começa em mostrar.
- **Outros estilos.** Clássico, Chips, Terminal e Claude Desktop desenham as chamadas recentes como antes; a parte antiga vem em
  resumo em todos.
- **Onde ficam as próprias mensagens.** Foram recusadas a pílula com texto, as setas sobre a conversa e uma faixa. As marcas na
  margem não cobrem o texto, porque só existem durante a rolagem.
- **Máquina com Hangar antigo** ignora o parâmetro e manda as chamadas, como antes.
- **Pendente:** o desktop nativo passa a pedir a página resumida, com a mesma aparência de hoje.
- **Sem prova ainda.** Em aparelho: quantas páginas a conversa do Bun pede agora, a posição ao esconder e ao mostrar, o deslizar
  nas marcas dentro da lista e o TalkBack.

## TypeScript 7 no app Expo (25/12/2026)

- **Por quê.** O typecheck do app levava 43 s em média no TypeScript 6.0.3 (62 rodadas desde 07/12/2026). O 7 é o compilador nativo.
  No mesmo dia a checagem passou para o `tsrs` (regra na divisão entre front, core e app); o 7 segue como o pacote `typescript` do
  app, que o Expo e o editor usam.
- **Quem usa a API JS do pacote no app.** Só dois. O `@expo/require-utils` 57.0.7, que lê o `app.config.ts`, já trata a API nova
  (`typescript/sync`, do 7.1 em diante). O Paraglide só a usa com `emitTsDeclarations`, que fica desligado.
- **EAS, OTA e IPA.** Instalam pelo lock da raiz, onde o `@expo/require-utils` fica ao lado do TypeScript 6: a leitura do
  `app.config.ts` não muda ali. Com o lock de `mobile/`, ela passa pelo 7.
- **Saíram** o `ignoreDeprecations` (nenhuma opção antiga em uso) e o `--max-old-space-size` do script, que não vale para o binário nativo.
- **`expo.install.exclude`.** A lista de versões do SDK 57 pede `~6.0.3`.
- **Provado com o lock de `mobile/`.** O `expo config` lê o `app.config.ts` com o 7.1.2, e a suíte do app passa. Sem prova: um build do EAS.

## Push no iPhone só no build da App Store (25/12/2026)

- **Caso.** O app nasceu sem push no iOS porque o IPA também é reassinado pelo SideStore com Apple ID gratuito, que não tem essa
  capacidade. Com o app na App Store, a assinatura paga permite push, e o servidor já manda pela Expo para as duas plataformas.
- **Variável própria, e não `EAS_BUILD_PROFILE`.** A `eas-cli` lê os entitlements na máquina de quem dispara o build, com o `env` do
  perfil, para ligar a capacidade no App ID e gerar o perfil de provisionamento. A variável do worker não existe nessa hora, e a
  capacidade sairia desligada. Conferido no código da `eas-cli` 23.2.0 e com `expo config --type introspect`: com a variável sai
  `aps-environment`; sem ela, nada. Com `--non-interactive` a `eas-cli` não liga capacidade: no App ID ela foi ligada pelo portal. O valor `development` é o do `expo-notifications`; a assinatura de loja o troca por `production`.
- **Quem diz se há push é a Apple.** A OTA é a mesma para a App Store e o SideStore, e o `Constants.expoConfig` vem dela, não do
  binário. O perfil embutido (`expo-application`) também não serve: a App Store o retira, e a 0.1.1, sem push, ficaria igual à 0.1.2.
  O registro na Apple não depende da permissão, então vem primeiro, e quem não pode receber não vê a pergunta do sistema. Outra falha
  (rede) é reportada e tentada de novo na volta ao app. Sem alcançar a Apple o iOS não chama nem o erro, então o pedido tem prazo de
  15 s; sem ele a rodada ficava presa e nada era tentado de novo.
- **Som.** No Android o som é do canal; no iOS o aviso sem `sound` chega mudo. Por isso o servidor manda `sound: default` a todos.
- **Outros perfis desligariam o push da loja.** O App ID é um só, e a `eas-cli` desliga a capacidade que não vê nos entitlements:
  `eas build` e `eas credentials` do iOS em `preview` ou `development` levam `EXPO_NO_CAPABILITY_SYNC=1`.
- **`native-9` mantido.** O JS novo roda no binário antigo e só mostra "indisponíveis". Subir o runtime cortaria a OTA de quem já
  tem o app, nas duas plataformas. A versão visível foi a 0.1.2 porque a 0.1.1 já está publicada e a Apple fecha a versão aprovada.
- **Chave APNs.** `3UAGTDY78J` ("Hangar Push"), só de produção e só para `com.hangar.mobile`, ligada ao projeto no EAS. O time já
  tinha duas chaves de time inteiro, que outros apps da empresa podem estar usando: não revogar para abrir vaga. Chave restrita a um app não
  aceita "Sandbox & Production": push em build de desenvolvimento pediria outra chave.
- **Sem prova ainda.** Em aparelho: o aviso chegando pela App Store, a recusa no SideStore e o texto dela em português.

## Voltar e anexo no iPhone (26/12/2026)

Três relatos do dono no mesmo dia, com vídeo do aparelho (iOS com o gesto de voltar pelo conteúdo) e o diário das máquinas.

- **O arrasto abria a gaveta em vez de voltar.** A borda de 0–20 pt era do voltar e a faixa de 20–40 pt abria a gaveta: o mesmo
  movimento, a milímetros de distância, fazia duas coisas. O `Pan` da gaveta também ganhava do voltar do iOS 26, que começa em
  qualquer ponto da tela. Alargar a faixa do voltar só empurraria a gaveta para dentro do conteúdo, então ela saiu do arrasto do
  chat; na tela inicial o arrasto e o botão continuam. Arrasto torto que a lista entende como rolagem segue a regra do iOS.
- **O anexo caía ao sair do app.** O envio usava a sessão de rede de primeiro plano, que o iOS corta: o app saiu da frente às
  14:06:54 e o envio falhou às 14:06:57. Agora é `sessionType: 'background'`, padrão do `expo-file-system`. A mensagem só parte
  quando o app volta, porque quem a envia é o JS. No Android a opção não muda nada. Três consequências, tratadas no mesmo PR: arquivo
  que não existe fecha o app nessa sessão (conferido antes); sem rede ela espera em vez de falhar, e o prazo corrido venceria na volta
  ao app, então quem desiste são 30 s sem progresso de nenhum envio, com o app na frente; e a espera dos quadros do vídeo ganha mais
  um minuto quando volta com o prazo vencido. Fica de fora: se o iOS encerrar o app no meio, o arquivo sobe de novo ao reabrir a conversa.
- **As conversas abriam escondidas.** O diário registrou `chat.opened` a cada toque, com a lista parada na tela: o JS navegava e a
  pilha nativa não. O `react-native-screens` adia a troca enquanto o UIKit diz que há transição e só tenta de novo quando ela
  avisa que acabou ([#4503](https://github.com/software-mansion/react-native-screens/issues/4503), aberta; o trecho é igual na
  4.31.0). O app tinha ido para o fundo cerca de 1 s depois de um voltar. O `mobile/scripts/patch-react-native-screens.cjs` confere
  a transição a cada 100 ms enquanto há troca adiada e, parada além do prazo com o app na frente e sem dedo na tela, troca as telas
  sem animação. A ideia é a do PR [#5532](https://github.com/software-mansion/react-native-screens/pull/5532), que ainda não entrou:
  sai quando a versão usada trouxer a correção.
- **`native-9` mantido no ajuste da pilha.** Ele não muda o contrato com o JS; quem tem o binário antigo segue recebendo OTA, sem ele.
- **Sem prova ainda.** Em aparelho: os três. A transição presa não foi reproduzida; a causa vem do diário, do vídeo e do código.

## Compartilhar para o Hangar (26/12/2026)

- **Caso.** O dono procurou o Hangar na folha Compartilhar do iPhone e ele não estava: o app não recebia nada de outros apps, em nenhum
  dos dois sistemas. O mock aprovado tem a tela "Enviar para", com o arquivo no alto, "Nova conversa" e as sessões, e a conversa abre com
  o arquivo no campo.
- **`expo-sharing`, que já estava no app.** A versão do SDK 57 traz a extensão do iOS, os filtros do Android e a leitura. Ela ainda é
  marcada como experimental. Fica nossa só a troca do nome mostrado na folha, que saía "expo-sharing-extension"
  (`plugins/withShareExtensionName.js`).
- **Só no perfil da App Store.** A extensão grava num App Group e usa um segundo App ID (`com.hangar.mobile.expo-sharing-extension`). O IPA
  do SideStore sai sem assinatura: o Hangar apareceria na folha e não receberia nada.
- **O campo recolhe, a tela não escreve no rascunho.** A conversa pode já estar montada por baixo, com o rascunho em memória: gravar por
  fora seria desfeito na primeira tecla. Na conversa aberta, a entrada só sai da espera depois de gravada no rascunho; na conversa nova ela
  passa para o campo, que só vive em memória, e antes espera acabar um envio em andamento, que o limparia. A espera fica gravada no
  aparelho: o destino pode não estar aberto.
- **Link não é resolvido.** O `getResolvedSharedPayloadsAsync` abre a página de cada link, sem prazo próprio. No iOS o valor cru já é o
  arquivo, então ele só é chamado no Android, onde o arquivo ainda precisa ser copiado.
- **O Android mente em três pontos.** Arquivo `text/*` (csv, md) vem marcado como texto; a cópia que falhou vem com endereço de arquivo que não
  existe; e o tamanho desconhecido vem zero, o que daria ao envio o prazo mínimo. A leitura confere o endereço, a existência e o tamanho no disco.
- **Recentes do Android.** A tela recriada recebe de novo o pedido que a abriu, e "Enviar para" voltaria com um arquivo já entregue. O
  `plugins/withShareIntents.js` descarta esse pedido antes de o `expo-sharing` ler.
- **HEIC vira JPEG** (`expo-image-manipulator`), como a galeria do próprio app já fazia. Se a conversão falhar, vai a foto original.
- **`native-9` mantido.** Os dois módulos nativos são carregados só quando chega um compartilhamento, o que não acontece no binário
  antigo. Subir o runtime cortaria a OTA de quem já tem o app.
- **Arquivo `.txt` no Android.** O `expo-sharing` só procura texto num pedido `text/plain`, e o arquivo se perdia: no emulador, a nota
  compartilhada pelo app Arquivos dava "não deu para ler". O mesmo plugin troca o tipo do pedido quando ele traz arquivo e nenhum texto, e o
  arquivo passa a ser lido como os outros. Com texto e arquivo juntos em `text/plain`, vale o texto;
  texto formatado, que a biblioteca não lê, conta como nenhum.
- **Prova.** Android, em 26/12/2026, num emulador com o app em modo de produção e um servidor de demonstração: foto pelo Google Fotos; PDF, vídeo,
  duas fotos e `.txt` pelo app Arquivos; link e texto. Com o app fechado e aberto, na conversa que já existe e na nova, e sem repetir pelos
  Recentes. Foto, PDF e `.txt` chegaram iguais ao servidor. No iPhone, só a compilação com a extensão: nada foi testado em aparelho.

## Demonstração e instalação para quem só tem o celular (26/12/2026)

- **Caso.** Quem baixava só o app criava a conta do Connect e parava. Das 6 contas criadas primeiro pelo celular, 1 ligou um
  computador. As outras 5 confirmaram o e-mail e não voltaram depois da primeira hora. Contagem no banco do Connect em 26/12/2026, sem
  as contas de teste; quatro das cinco são de iPhone e podem incluir revisores da Apple.
- **Causa.** Depois do cadastro a tela dizia "Esperando liberação… toque em Liberar em qualquer aparelho", e a conta nova não tem outro
  aparelho. Nada dizia que o Hangar roda no computador.
- **Escolha.** A demonstração roda no próprio app, com respostas prontas: não gasta servidor nem chave de IA, e a pessoa escolhe,
  aprova e vê o teste passar. Ficou fora um chat de IA no celular, porque não mostra o que o Hangar faz.
- **Saiu de "Outras formas de entrar"** e fica à mostra na tela de entrada de quem não tem servidor. Chegou máquina ou convite, ela sai
  sozinha da lista: misturada às sessões de verdade, confunde.
- **Aviso de IA.** O envio por texto na demonstração não pede o consentimento, porque nada sai do aparelho. Ditado e anexo ainda pedem.
- **Pergunta digitada na Ajuda.** Vai pela rota `POST /v1/help` do `hangar-connect`, com conta grátis e e-mail confirmado: o limite é por e-mail e a
  chave do modelo nunca chega ao app. O aceite é próprio (`ai.help.consent.v1`), porque o da conversa descreve o envio ao computador da
  pessoa. As respostas prontas seguem sem conta, sem rede e sem aceite. A política de privacidade nomeia os serviços: trocou o provedor, muda o texto no
  mesmo trabalho.
- **Sem prova ainda.** Em aparelho: o roteiro inteiro, a folha de compartilhar e a passagem de `/create` para Instalar no iPhone.

## Pastas de projetos têm página própria (27/12/2026)

- **Caso.** As pastas que a nova conversa lista só se mudavam no fim de Configurações › Avançado, como lista de caminhos com Salvar. O dono, instalando
  do zero, não achou: "não deveria ficar em avançado", "tinha que ficar mais fácil do usuário saber onde é".
- **Quem varre é o servidor.** `GET /api/fs/project-folders` devolve as gravadas, com o que há dentro e se existem, e as achadas na home que ainda não
  estão na lista. O celular não enxerga o disco da máquina, e o nativo ligado a outra também não. A varredura mora em
  `hangar-workspace::project_folders` e é a mesma do assistente da instalação.
- **Tirar a última grava `,`.** Vazio volta ao `CP_SCAN_ROOTS` e ao padrão, e a pasta que a pessoa tirou reapareceria.
- **Padrão fora do Windows.** Era `~/pessoal,~/sistemas` para todo mundo, e a instalação nova mostrava duas pastas que a pessoa nunca teve. Agora só entra
  a que existe: quem já as usa continua com elas.
- **Adicionar.** No nativo ligado a este computador abre o seletor do sistema; ligado a outra máquina, o campo do endereço, porque o seletor mostraria
  as pastas erradas. No celular, uma folha navega as pastas do servidor a partir da home, por `/api/fs/list`.
- **Sem prova ainda.** As telas abertas, nos dois apps, e o Windows.

## Primeira abertura: conta e pastas no assistente (27/12/2026)

- **Caso.** O dono instalou o app do zero num CachyOS e gravou a tela. A primeira coisa que viu foi o login do Connect; o instalador estava atrás de
  "Outras formas de entrar". Depois de instalar, a conta do Claude só entrava em Configurações › Contas e as pastas só em Avançado, sem nada que levasse
  até lá: a nova conversa dizia "Nenhuma pasta configurada neste servidor" e parava ali.
- **Escolha.** Perguntar por onde começar antes de pedir login, e pôr conta e pastas dentro do assistente, na ordem em que a pessoa precisa delas.
- **Pastas.** A varredura é do app, na pasta pessoal deste computador: um nível, mais as pastas de projeto dentro de Documentos. Vêm marcadas as que têm
  repositório git dentro ou nome de projeto. No macOS, Documentos, Mesa e Downloads ficam fora, porque só listar já abre um pedido de permissão. O padrão do
  servidor mudou no mesmo dia: [Pastas de projetos têm página própria](#pastas-de-projetos-têm-página-própria-27122026).
- **Navegador do login.** No assistente ele é escolhido sozinho quando a máquina oferece o padrão ou um só; em Contas a pergunta continua.
- **Nome da máquina.** O nome automático era o primeiro pedaço do endereço, e `127.0.0.1` virava "127". Agora é o nome do computador no loopback e o IP
  inteiro nos outros; "127" e "192" já gravados se consertam ao ler o arquivo.
- **Sem prova ainda.** A tela aberta num computador de verdade, com o login de cada assistente: a compilação é do CI, e a folha da galeria não foi feita.

## Pastas mais usadas primeiro (28/12/2026)

- **Caso.** A lista vinha pela data de modificação da pasta, que muda com um arquivo criado na raiz e não com o trabalho dentro dela: repositório
  parado ficava na frente do usado todo dia. O dono pediu as mais usadas primeiro, no celular e no desktop.
- **Medida.** As conversas do índice da busca, de todos os agentes: cada uma vale 1 e perde metade do peso a cada 14 dias desde a última atividade.
  Conta na pasta dela, nas de cima e no repositório principal da worktree, viva ou apagada pelo Hangar. Ler 1.384 conversas do índice levou 3 ms.
- **Subagente do Codex não conta.** O rollout dele copia as mensagens de quem o abriu: eram 24 dos 115 com mensagem de usuário numa máquina.
- **Prazo de 2 s, uma ordenação por vez.** O histórico cita pastas de qualquer disco, e uma montagem de rede parada prenderia a lista. Passou do prazo,
  ela sai na ordem da data.
- **O que ficou.** A data ordena quem não tem conversa e desempata; worktrees seguem dentro do repositório; "Recentes" segue pela última atividade;
  a busca em todas as pastas segue a ordem das raízes.
- **Convidado.** Continua na ordem da data: a ordem por uso contaria a ele em que pastas o dono trabalha.

## agent-browser só com autorização do dono (28/12/2026)

- **Caso.** Uma sessão dividiu a conferência de telas entre quatro subagentes e mandou cada um abrir o seu `agent-browser`. Os quatro Chromes
  somavam cerca de 2,3 núcleos e até 7,5 GB (soma dos processos no `ps`, com memória compartilhada contada mais de uma vez), por mais de 20 minutos. O dono: "o
  agente browser mata meu PC", "não pode usar ele sem permissão".
- **Causa.** O bloco do `CLAUDE.md` e a ajuda do MCP liberavam o `agent-browser` para "vários navegadores", e as mensagens de app fechado diziam
  "o agent-browser serve". O aviso contrário do hook vai só na mensagem do dono: o pedido que a sessão escreve ao subagente não o leva.
- **Escolha.** Pedir autorização em todo caso, inclusive com o app fechado. Em paralelo, uma filha para cada, que tem o navegador
  dela; subagentes usam o da sessão um por vez. Uma aba por subagente ficou de fora: `open`, `login`, `folha` e `close` não respeitam `--aba`, e
  um agiria na página do outro.
- **Limite.** É instrução, não trava: nada impede o comando de rodar.

## Navegador embutido no Linux: o botão "Copiar" da página chega ao sistema (28/12/2026)

- **Caso.** O dono tocou em "Copiar" numa página aberta no navegador da sessão e nada foi copiado. O Chromium sem janela tem área de
  transferência própria, e só o Ctrl+C do painel escrevia na do sistema.
- **Mecanismo.** O script `COPY_JS` acompanha `writeText`, `write` e os eventos `copy` e `cut`, e manda o texto numa navegação cancelada para
  `hangar-copy:`, que chega pelo `Page.frameScheduledNavigation`, o caminho que os endereços de app já usavam. O site não vê essa navegação nem o erro dela, e ela espera a troca de tela que ele tenha em curso,
  que seria cancelada. O prefixo é sorteado por processo e o gesto é conferido no próprio quadro: anúncio em `iframe` não copia pelo clique dado
  na página.
  O painel só aceita a cópia até 5 s depois de um gesto da pessoa na aba, o prazo que o Chrome dá à página.
- **Medição.** `chrome-headless-shell` 158 isolado, com o script real: `writeText` com acento e quebra de linha, `write` com `ClipboardItem`,
  `execCommand('copy')` de um campo e com `setData` próprio, Ctrl+C (também com o texto trocado pelo site) e um texto de 600 mil letras chegaram
  inteiros. Campo de senha não saiu, `iframe` de outro site sem clique nele foi recusado, e a cópia no meio de uma troca de tela esperou por ela. A página seguiu no lugar e
  recebendo tecla. Sem gesto, `writeText` continuou recusado. Esse Chromium negou `writeText` mesmo com clique, e por isso o script segue quando a
  recusa é de permissão e houve gesto.
- **Fica de fora.** Imagem copiada, `iframe` de outro site ou de origem opaca, e texto que passe de 2 MB no endereço. Windows e macOS usam a área de
  transferência do próprio sistema. A cópia dentro do app aberto não foi testada.

## Animação de conversa fechada travava o Android (30/12/2026)

- **Caso.** Voltar para a lista e, às vezes, abrir uma conversa parava a tela. No aparelho, em 29 e 30/12: 162 voltas, mediana de 134 ms, 12 acima
  de 600 ms e a pior de 3,8 s; 9 das 12 eram a primeira volta depois de reabrir o app.
- **Causa, medida no logcat do aparelho.** Na volta de 3,8 s, 11.526 erros `synchronouslyUpdateUIProps failed for tag`, dos mesmos 21 elementos: as
  tiras de luz do "Trabalhando" e os arcos da marca, já fora da tela. O Reanimated 4.6.0 guarda a atualização pendente deles; cada `Path` de SVG
  desenhado na lista dispara um evento (`VirtualView.setClientRect`), e cada evento tentava aplicar tudo de novo, com um erro e a pilha inteira no log,
  na thread de UI. Reabrir o app redesenha a lista toda, com todos os ícones, e por isso piorava ali. Ao abrir conversa, o rótulo trocado durante
  a carga fazia o mesmo (2.095 erros, 0,9 s).
- **Agora, por OTA.** Os arcos, a linha dos subagentes, o ponto vivo e o giro do computador usam o `useNativeLoop`, que não passa por essa fila. As tiras
  usam o `useLightPass`: a luz delas e a da bolinha são soltas juntas a cada passada, porque dois laços sem fim se separam (segundos em 10 minutos, por conta).
  A bolinha continua no Reanimated: ela muda o traço (`d`), que não entra na atualização síncrona.
- **Agora, no próximo binário.** `mobile/scripts/patch-reanimated.cjs` traz o PR
  [#10435](https://github.com/software-mansion/react-native-reanimated/pull/10435), publicado na 4.7.1, que pula a view que não existe mais. O `native-9` fica:
  o contrato com o JS é o mesmo. `ANDROID_SYNCHRONOUSLY_UPDATE_UI_PROPS` não se liga sem ele.
- **Correção que não chegava.** O expo-updates só procura atualização na abertura do zero e a usa na seguinte. O aparelho medido, aberto havia
  16 h, rodava a OTA de 29/12 às 00:35, sem nenhuma das correções de desempenho publicadas depois.
- **Sem prova ainda.** A volta no aparelho com a correção: sai do `lista.returned` e da contagem do erro no logcat.

## Voltar para a lista lento no Android (28/12/2026)

- **Caso.** Sair da conversa e voltar para a lista demorava e às vezes congelava, piorando com as horas de app aberto. No aparelho, com
  quase 24 h aberto: 1,9 GB de memória (1,3 GB em swap), 30.737 views alocadas para cerca de 400 na tela e 12 WebViews. Reaberto: 470 MB
  e 1.473 views. No vídeo da volta, 0,65 s de tela cinza entre a conversa sair e a lista aparecer.
- **Conversas fechadas presas.** O retrato da memória aponta o `react-native-enriched-markdown` 1.0.2: ele registra um aviso de layout na
  janela e tenta tirá-lo depois de sair dela, quando o observador já é outro. O aviso fica, segura o texto, e o texto segura a tela. O
  `mobile/scripts/patch-enriched-markdown.cjs` traz a correção do PR
  [#731](https://github.com/software-mansion/enriched-markdown/pull/731), publicada na 1.1.0. Atualizar a biblioteca fica para um
  binário com `runtimeVersion` novo: ela muda o desenho do texto e o JS dela não roda no `native-9`.
- **Memória nativa presa.** As animações do Reanimated deixam na thread de UI objetos pequenos que seguram a árvore nativa da tela
  fechada, e o Hermes demora a coletar ([#11501](https://github.com/software-mansion/react-native-reanimated/issues/11501), aberta). O
  app pede a coleta 3 s depois de qualquer tela sair da pilha, fora da transição e da janela em que a volta é medida. A pausa medida no emulador
  foi de 2 a 6 ms, menos de um quadro.
- **Medido no emulador, na demonstração, 34 visitas.** Views: 356 para 392, contra 2.831 sem o remendo em roteiro parecido. Memória
  nativa: 101 MB, contra 125 MB sem a coleta.
- **Cinza.** Era o fundo padrão da janela. A raiz do app agora tem a cor do tema.
- **Medição.** `lista.returned` a cada volta (tempo, maior congelamento da thread de UI, memória, minutos aberto, conversas fechadas) e
  `app.memory` a cada 5 min na tela e quando o sistema avisa que falta memória. Os números exatos ficam no diário da máquina; a
  telemetria leva faixas (`list_return` e `app_memory`). A memória vem do módulo `mobile/modules/app-memory`: PSS com swap no Android,
  `phys_footprint` no iPhone.
- **iPhone.** O defeito do texto é do Android (`ViewTreeObserver`). O das animações existe lá também, por relato na mesma issue, e a
  coleta vale para os dois. A memória do app no iPhone ainda não foi medida: é o que o `app.memory` passa a dizer.
- **`native-9` mantido.** O remendo não muda o contrato com o JS, e o módulo de memória é opcional. Coleta, cor e tempos chegam por
  OTA; o remendo e a memória, só com binário novo.
- **Sem prova ainda.** O tempo da volta no aparelho depois da correção: sai do `lista.returned`.

## Erro falso nos subagentes ao voltar ao app (29/12/2026)

- **Caso.** Print do dono às 07:36: "O servidor não respondeu a tempo." embaixo de "2 subagentes", com a conversa parada no que
  havia às 07:17. O diário mostra o app escondido às 07:17:47, com a lista de subagentes relida a cada 5 s.
- **Causa.** O prazo de 15 s é um relógio do JS. Com o app suspenso ele não corre, mas vence assim que o app volta, e a leitura
  pendente virava erro. No dia 28/12 uma dessas leituras ficou 1.333 s pendurada antes de falhar. O relógio é de 18/10 e o aviso
  embaixo da linha, de 23/12.
- **Falha isolada.** Na volta das 07:15 as primeiras leituras caíram com erro de TLS por 5 s e as seguintes passaram. Na
  linha da conversa, com a lista já na tela, uma falha só não mostra nada e vai ao diário, inclusive o prazo
  vencido, que antes não ia. A gaveta Agentes segue mostrando a primeira falha.
- **Sem prova ainda.** O estouro do print não ficou no diário: a ligação com o print é pelos horários e pelo código. Nada foi medido no aparelho.

## Fim da conversa aparece antes da cauda inteira (29/12/2026)

- **Caso.** A abertura esperava os 400 eventos inteiros para desenhar alguma coisa. Numa conversa de exemplo, 190 KB até a primeira
  tela; os 40 mais novos são 8,3 KB. Os números são calculados sobre transcripts gravados, não medidos no aparelho.
- **Como.** Dois pedidos juntos, `limit=40` e `limit=400`, o pequeno primeiro. O pequeno só desenha. O custo é uma leitura curta a mais
  por abertura.
- **Descartado: abrir de verdade com 40 e completar por página.** O dono pediu velocidade sem perder nada. Com só 40 eventos na conversa,
  as regras que comparam o que chega com o que a tela tem erravam: mensagem entregue voltava como "não chegou", envio incerto não
  confirmava ou confirmava pela mensagem errada, e a página resumida escondia detalhe das ferramentas.
- **O que a troca não pode mexer.** A cauda inteira entra em cima do que já está na tela. O botão de ir ao fim contava isso como mensagem
  nova, e o trecho de ferramentas cortado no começo mudava de chave e fechava se a pessoa o tinha aberto.
- **Nova coordenação.** Um recado de outra sessão abre turno de falas internas, e sem o que veio antes não dá para saber quais. Com
  recado entre os 40, a lista começa na primeira mensagem do dono, e sem nenhuma espera a cauda inteira. Sem recado, os 40 aparecem todos,
  mesmo que a mensagem do dono tenha ficado para trás. Antes a falta dela também fazia esperar, e isso era quase toda conversa
  trabalhando: 8.939 de 10.514 instantes não tinham mensagem do dono nem recado nos 40, e só em 23 deles o turno era de recado, com fala
  que apareceria para sumir (31 conversas do Claude de três dias, um instante a cada 3 eventos, classificação aproximada). Com a mensagem do
  dono entre os 40, o que vem antes dela também aparece, e esse caso não foi contado. O recado de
  uma filha já encerrada, cujo vínculo só está na parte mais antiga, também pode aparecer e sumir na troca.
- **Descartado: procurar a mensagem do dono numa segunda leitura resumida.** No servidor ela varre o transcript desde o começo, e a prévia
  podia mostrar mensagens de antes dos 400, que sumiam na troca.
- **Medido no iPhone, no Wi-Fi, com a regra antiga.** Conversa parada: mensagens em 778 a 915 ms do toque, com a cauda inteira pronta em
  1.013 a 1.293 ms. Conversa trabalhando, sem ganho: 1.536 a 2.088 ms, sempre depois da cauda. Em 1 de 5 gravações de conversa parada a
  lista deslocou por um quadro (cerca de 50 ms) na troca.
- **Medido no iPhone, no Wi-Fi, com a regra nova.** Conversa trabalhando, quatro aberturas: a tela abre em 724 a 808 ms já com a linha das
  ferramentas, mas as mensagens só aparecem em 983 a 1.190 ms, logo depois da cauda (889 a 1.111 ms). Os 40 eventos eram todos de ferramenta.
  Pelos transcripts de três dias, só 39% dos instantes no meio de um trabalho têm algum texto nos últimos 40 eventos (60% em 80, 78% em 200).
- **Sem prova ainda.** A abertura no 4G.

## Conversa piscava ao abrir no Android (31/12/2026)

- **Caso.** Vídeo do dono, 120 quadros por segundo: por 0,7 s depois de abrir, a conversa saltou 44 pt e voltou três vezes, e num quadro as
  mensagens antigas apareceram sobrepostas. Noutra conversa, quatro quadros mostraram mensagens antigas ou espaço vazio.
- **Salto.** 44 pt é a altura da linha "Carregando histórico", que entrava no topo a cada página e saía depois. O lugar dela agora fica
  enquanto há histórico por carregar.
- **Sobreposição.** As mensagens entram acima sem medida, com a lista no fim. O `@legendapp/list` corrigiu isso para listas presas ao fim na 3.9.2
  (#597), e o cabeçalho que muda de altura na 3.10.0 (#607); o app estava na 3.7.3.
- **Âncora explícita.** A 3.10.0 passou a segurar a última linha à vista nas listas presas ao fim. Lendo longe do fim, um grupo de ferramentas
  aberto subiria e sairia do lugar; por isso a conversa passa `anchor: 'start'`.
- **Sem prova ainda.** A causa da sobreposição vem do vídeo e das notas da biblioteca. O resultado não foi visto em aparelho.

## Conversa que abre com o servidor reiniciando (29/12/2026)

- **Relato.** A conversa abriu com "fetch failed: UnexpectedException: Um erro de TLS…" e "Tentar novamente". O diário mostra o servidor
  fora do ar das 11:06:17 às 11:06:20, na atualização automática, e a leitura do histórico às 11:06:19.
- **Causa.** A lista e a conexão ao vivo se refaziam sozinhas; a primeira leitura da conversa, não. O texto na tela era o do erro cru.
- **Agora.** Falha sem resposta, rota ainda sem prova, 408, 429, 502, 503 e 504 se repetem em 1, 2, 4 s, até 30 s. O carregando fica por 5 s;
  depois entra uma frase simples com o botão (a rota sem prova mantém o texto dela), e as tentativas seguem. O fim da conversa que já apareceu
  não é coberto enquanto a cauda desce; se ela falhar por mais 5 s, é. Prazo de 45 s
  estourado avisa na hora, porque já esperou. 4xx, 500, corpo ilegível e defeito ao montar a conversa aparecem na hora, com o motivo, e não
  se repetem. O motivo escondido pela frase vai ao diário em `chat.sincronia_falhou`.
- **Uma conexão só.** A leitura que falha abre a conexão ao vivo na primeira vez, ou na primeira depois de a rota ser provada; daí em diante
  a conexão segue a própria espera, porque reabri-la a cada leitura cortaria a decisão da rota no meio.
- **Custo aceito.** 503 que não passa (transcript ilegível no servidor) também vira a frase simples: o erro não traz o código até o app.
- **Desktop.** Já se recupera: a primeira página que falha antes de a conexão abrir é pedida de novo quando ela abre.
- **Sem prova ainda.** Um reinício de verdade com a conversa abrindo, no aparelho.

## Laços da lista do celular fora do Reanimated (29/12/2026)

- **Medido no iPhone** (build de release, app em primeiro plano, `sysmon` por 10 a 15 s). Lista de sessões parada: 39,7% de CPU. Rolada até
  não ter linha trabalhando à vista: 31%. Configurações: 1,4%. Conversa parada: 1,1%.
- **Causa, lida no código.** No Reanimated 4.6, com `IOS_SYNCHRONOUSLY_UPDATE_UI_PROPS` desligado, cada quadro de um laço clona o caminho até
  a raiz, passa pelo layout e publica a árvore do app. O custo é por quadro, não por animação: a respiração do botão do Assistente
  sozinha já o cobrava, com a lista vazia.
- **Agora.** Respiração do Assistente, brilho, ponto e anel tracejado da marca da sessão, antena do robô e anel do servidor fora do ar usam o `Animated` do React Native
  com `useNativeDriver`, que escreve direto na view. Mesmos tempos, curvas e amplitudes. A pausa segura o ponto do ciclo e a volta
  segue dele, em vez de voltar ao repouso. O ponto sai do relógio: no iOS, `stopAnimation` com resposta (`getValue`) espera o próximo
  redesenho para responder, e a animação não voltaria numa lista parada. O relógio não conta o quadro a mais que o lado nativo gasta a
  cada volta, então depois de muito tempo à vista a retomada é aproximada.
- **Custo aceito.** No Android o driver anda em passos de 60 por segundo, também em tela de 120 Hz.
- **Alternativa.** Ligar a opção do Reanimated resolve para o app inteiro, mas pede build nativo. Ela segue combinada para o próximo.
- **Medido depois, no mesmo iPhone.** Lista parada: mediana de 10,3% com três linhas trabalhando à vista e 6,9% com uma. Rolada, sem nenhuma: 5,1%.
  O número de linhas à vista na medição de antes não foi anotado.

## Cartão do pedido de tarefa (29/12/2026)

- **Desenho aprovado pelo dono** em cima da tela dele (`desktop-native/mocks/task-card/`): o cartão ocupa o lugar da bolha, na largura máxima dela (78%) no nativo e na linha inteira no
  celular, com o fundo da bolha. O estado aberto não está na pasta porque o print traz o pedido real de uma tarefa.
- **Abrir.** No nativo, o botão "Ver detalhes", que entra na ordem do Tab; no celular, a faixa inteira, com o toque longo para copiar e compartilhar.
- **Seta para cima no campo do nativo** pula o pedido de tarefa: não foi a pessoa que escreveu.
- **Dia da semana** sai minúsculo em português e com maiúscula em inglês.
- **Busca na conversa do nativo.** Lê também o nome, a etapa e o título, abre o cartão quando o achado está só no texto fechado e rola a caixa dos detalhes até ele. O marcador lateral de mensagens mostra o título.
- **De onde vem o cartão:** [plataforma.md](plataforma.md#pedido-de-tarefa-agendada-vira-cartão-na-conversa-29122026).
- **Sem prova ainda.** O cartão no aparelho, a rolagem dele dentro da lista do Android e o realce do achado além da parte à vista.

## Conversa fechada guarda a cauda inteira no celular (29/12/2026)

- **Relato.** "Quando gastava mais memória o app era mais rápido, agora parece meio travado."
- **Causa, lida no código.** Ao sair, toda conversa era cortada em 80 eventos. A volta lê os 400 mais novos: se algo chegou com ela
  fechada, ou enquanto a pessoa a usava, os 320 cortados entravam na frente e a lista inteira era refeita logo depois de abrir. Só escapava
  a que não mudou desde a última leitura, porque o servidor responde que nada mudou. E cada ida ao segundo plano jogava fora as imagens
  decodificadas, as miniaturas de vídeo, os diagramas e as páginas, que se refaziam na volta.
- **Agora.** O corte é de 400, o mesmo número da leitura, e a volta só acrescenta o que chegou. O teto segue em 10 conversas guardadas
  (6 no fundo, 1 no aviso de memória). Miniaturas, páginas e diagramas já tinham teto próprio (40, 20 e 64).
- **Descartado: guardar as três últimas inteiras.** Quem subiu milhares de mensagens ficaria com todas na memória, e cada reabertura
  pagaria pelo tamanho; da quarta conversa em diante a lista continuaria sendo refeita.
- **O que chegou entra num lote.** Evento a evento, pelo caminho da conexão ao vivo, a mensagem da fila parecida com uma antiga ("continua")
  era descartada, e cada um acordava a tela.
- **Android fica como estava.** O aplicativo sem o módulo de memória não recebe aviso nenhum, e do Android 14 em diante o sistema quase
  não avisa: sem a limpeza no segundo plano, os caches não sairiam.
- **Custo aceito.** Mais memória que antes, também com o app no fundo, onde o iOS fecha primeiro quem gasta mais. Numa conversa de exemplo,
  400 eventos são 190 KB de texto.
- **Medido no iPhone, antes da mudança.** Conversa parada, cinco aberturas: 928 a 1.090 ms de CPU nos 3 s depois do toque. A primeira, com
  400 eventos, custou o mesmo que as reaberturas, com 80. Memória do app: 256 MB.
- **Sem prova ainda.** A reabertura de conversa que mudou com ela fechada, a volta do segundo plano (inclusive se o próprio iOS esvazia o
  cache de imagens lá) e a memória com a mudança.

## Conversa que voltava do começo e travava o celular (29/12/2026)

- **Relato, com vídeo.** Uma conversa longa abriu na primeira mensagem e recebeu o resto uma a uma, cerca de 15 por segundo. O app ficou
  uns 30 s sem responder, duas vezes, e as conversas abertas em seguida ficavam em branco.
- **Causa, por eliminação.** O `/events` reenvia tudo o que vem depois do cursor, e a tela era refeita a cada evento. O servidor, lido na hora,
  devolvia a cauda certa, e a conexão sem cursor manda só as últimas linhas: o reenvio inteiro pede um cursor do começo da conversa.
- **De onde veio o cursor velho: suspeita.** O `expo/fetch` usa o cache do iOS e ignora `cache`, e o `/history` não manda
  `Cache-Control`. Uma resposta guardada quando a conversa tinha uma mensagem explica o caso inteiro, mas não foi flagrada.
- **Agora.** O histórico é pedido num endereço que não se repete, só no iOS: o Android revalida pelo `ETag` e manteria o 304. E um reenvio
  de cursor com mais de 40 eventos novos é cortado, venha de onde vier: a cauda entra de uma vez e a conexão seguinte vai sem cursor, para
  não repetir o reenvio se o da releitura também for velho.
- **Custo aceito.** Queda de rede com mais de 40 eventos perdidos relê a cauda em vez de receber só a diferença.
- **Sem prova ainda.** O conserto no aparelho. O gesto de voltar que falha com a conversa parada é outro defeito.

## Cauda do celular sem a saída das ferramentas (29/12/2026)

- **Caso.** A cauda de 400 eventos tem 301 KB na mediana de 60 conversas gravadas, e só 23 KB são fala e raciocínio. O resto é saída de
  comando e texto de chamada que quase ninguém abre, baixado a cada abertura e a cada volta.
- **Como.** Com `lite=1` os eventos continuam um a um, com os mesmos ids, ordem e cursor. A saída acima de 512 bytes vira a contagem de linhas
  dela, e o texto grande da chamada fica só com o começo.
- **O que vai inteiro.** As 8 últimas chamadas, erro, chamada sem resultado, resultado sem a chamada na cauda, ferramenta com cartão
  próprio (`SHOWN_WHOLE`), `memory_save` e `ToolSearch`. Também a diferença da edição (e o texto da chamada, quando o resultado não a traz),
  que o Terminal desenha com a linha fechada, e o comando, que ele lê todo para dizer se foi busca, leitura ou listagem.
- **Medido.** Média de 263 conversas gravadas: cerca de 168 KB a menos por abertura. Resultados, 105 KB; texto de Write, 39 KB; código do
  REPL, 17,5 KB. É conta sobre transcripts, não medição no aparelho.
- **Descartado: cortar também o comando e a diferença.** Pouparia mais 1,65 KB no comando, 0,96 KB na diferença além do começo e 2,9 KB no
  arquivo novo. Em troca, o servidor teria uma cópia da classificação de comandos do core e das contas da diferença.
- **Descartado: o resumo `work` da página antiga também na cauda.** Ele troca os ids, e o que chega ao vivo entraria em dobro.
- **Detalhe.** É o `work_from`/`work_to` que já existia, com as duas pontas no id da chamada.
- **Custo aceito.** Abrir uma linha antiga espera a rede, e cada pedido de detalhe relê a conversa no servidor, um por vez. Se o agente
  regravar com o mesmo id uma chamada que já estava inteira, a tela fica com a anterior até a conversa ser recarregada.
- **Sem prova ainda.** O tempo de abertura no aparelho e a troca do conteúdo com a lista rolando. O desktop nativo não pede `lite`.

## Fim da conversa guardado no aparelho (30/12/2026)

- **Caso.** Com o app fechado, toda abertura começava em branco e esperava a rede, mesmo numa conversa que não mudou. E a carga só começava
  depois de a tela montar.
- **Nada foi medido no aparelho.** O ganho no tempo de abertura, a rolagem durante a gravação e o custo de ler o arquivo são hipótese.
- **O disco desenha, o servidor decide.** O texto guardado passa por `opening`, que fila, confirmação de envio e conexão não leem. O `ETag` é o do
  transcript e o da fila: 304 quer dizer que nada foi gravado desde aquela resposta, e só então os eventos e o cursor dela valem.
- **Cursor.** Um cursor velho já fez o servidor reenviar uma conversa do começo. Por isso ele vai na mesma linha do `ETag`, nunca é usado sem
  o 304, passa pela prova da conexão e, se pedir reenvio longo, a cópia inteira é apagada.
- **O que chegou ao vivo depois da leitura** é gravado sem `ETag` nem cursor: a lista já não é a da resposta que eles validam. Desenha do mesmo
  jeito, e a abertura seguinte recebe 200.
- **Chamada cortada** na resposta nova não é completada com a do aparelho: o servidor pode ter regravado o texto dela.
- **Lista depois do 304.** Com o app frio, transcript e agente vêm do arquivo guardado; senão a chegada da lista releria tudo. Se ela disser
  outra coisa, a conversa reinicia. A vida não vem dele: reabrir a sessão muda a vida e mantém o transcript, e a conversa piscaria.
- **Conversa errada.** O arquivo leva transcript, vida e agente, e é comparado com a lista ao vivo antes de desenhar, ou assim que ela chega;
  a vida só decide quando falta o transcript de um lado.
  Resta um caso: `/clear` feito no computador com o app fechado, aberto antes da lista. A conversa antiga aparece até a primeira resposta.
- **No `/clear` com a conversa aberta** a lista e o `reset` chegam em qualquer ordem. O cursor traz a chave da conversa que o servidor leu
  (`{chave}:{posição}`), e só grava se ela estiver no caminho do transcript da lista: nome do arquivo, fim dele no Codex, pasta no Kimi e no
  Antigravity. Resposta sem esse cursor (servidor antigo, conversa trazida de outra sessão, troca de agente ainda não confirmada) não é guardada.
- **Leitura em partes.** Os 40 últimos eventos são interpretados na hora e desenham; o resto vem em fatias de 2 ms e entra acima. O 304 espera por
  ele; estragado, a conversa é pedida de novo sem `ETag`.
- **Quando grava.** 2 s depois de aplicar a cauda, no fim do turno, ao soltar a tela e ao ir para o fundo. Fora do fundo, em fatias de 2 ms
  e com a rolagem parada; no fundo, de uma vez, porque o sistema suspende o app em seguida.
- **Limites.** 20 conversas, 512 mil caracteres cada, 6 MB no total e 7 dias. Saem as gravadas há mais tempo: abrir sem mudança não regrava.
- **Arquivo, e não MMKV.** O MMKV grava em Documents no iPhone, que vai para o iCloud, e fica inteiro na memória. O arquivo novo é escrito
  ao lado e trocado, porque a gravação direta pode parar no meio.
- **Saída de ferramenta pode ter segredo.** Fica com a proteção padrão do sistema; a mais forte pede build novo. A política de privacidade diz isso.
- **Sair do Connect apaga tudo,** porque as máquinas continuam na lista e nada mais as tiraria. Vale também para a sessão da conta que venceu.
- **Servidor fora do ar.** Passados 5 s, o aviso continua cobrindo o que está na tela. Deixar a conversa guardada à vista muda a tela e
  fica para decisão do dono.
- **Tamanho em Anexos.** As conversas guardadas entram no total, que sem elas dizia não haver nada; ainda não têm linha própria na legenda.
- **O desktop nativo não tem este recurso.**
- **Falha de disco** vai ao diário como `chat.tail_failed`, com a operação e o nome do erro, sem caminho nem texto.

## Painel lateral pelo estado do trabalho (31/12/2026)

- **Caso.** A aba Contexto empilhava cartões de mesmo peso: uso, repositórios, telas, subagente e uma grade de atalhos, com as abas em duas
  linhas. O dono apontou telas vazias, dois repositórios sem motivo aparente e falta de hierarquia.
- **Como se escolheu.** Três tentativas em HTML foram reprovadas por serem chapadas. Dois agentes desenharam versões separadas, com dados reais, e
  ele escolheu peça por peça, sem saber de quem era cada uma. O mock aprovado é a soma das escolhas.
- **O que saiu.** Lista de arquivos alterados (a pedido dele; o Git continua a um clique), seção de telas vazia e o rodapé "Claude · servidor".
- **O que mudou de lugar.** Atalhos, para uma barra fixa de cinco posições e o menu "Ações", agrupado por onde cada um roda. A principal segue o
  trabalho: com ticket, o atalho que cita o projeto dele; sem, Rodar. Limites, conta e custo, para a seção do contexto.
- **Descartado.** Barra de ícones sem nome e barra em duas linhas, mostradas lado a lado.
- **Leitura da revisão.** O detalhe vem de `/api/reviews/branch`, a cada 90 s, a cada 20 s com checks rodando e no fim do turno, só com o painel à
  vista. A resposta também atualiza o chip do rodapé da conversa.
- **"N novos".** `git/repos` passou a mandar `untracked`. Servidor anterior não manda, e a linha mostra a branch no lugar.
- **"N à frente", não "N a enviar".** O `ahead` do servidor conta contra a base, não contra o remoto: branch já publicada também tem.
- **Sem contagem, sem veredito.** Sessão que só manda pasta e branch (par de fora, servidor que ainda não leu) mostra as duas e o estado dela;
  "Sem alterações" e "Pasta sem repositório Git" só depois de uma leitura. Revisão e contas são do dono: convidado não as pede.
- **Botão do kit dilui a cor de repouso** (`ButtonCustomVariant`): fundo cheio num botão personalizado pede `.bg()` por cima.
- **Prints do mock fora do repositório.** Eles têm dados de trabalho reais; `desktop-native/mocks/side-panel/` guarda a galeria, com dados inventados.
- **Sem prova ainda.** Cliques, teclado, chamada de voz com a barra embaixo e Windows.

## Rodapé de uma linha e o "+" na caixa de mensagem (31/12/2026)

- **Caso.** O rodapé juntava até onze itens, em duas linhas na janela estreita, e a marca do alerta de plugin cobria os últimos. O dono pediu
  para rever o que ainda precisava estar ali, e não só o espaçamento.
- **O que ficou na linha.** Branch com as mudanças, revisão quando existe, contexto e conta. A pasta já está no cabeçalho, na lista e no painel.
- **Para onde foi o resto.** Custo e cache, para o cartão do anel de contexto. Grupo, orquestração e artefatos, para o "⋯". O envio para o
  grupo virou botão com nome na caixa. Nenhum dado saiu do app.
- **Cartão do anel de contexto.** O primeiro, com dois blocos cinza e uma tabela de doze números, foi reprovado: nada dominava. O aprovado tem uma
  régua até a compactação, cache e custo lado a lado e barras das partes de tokens e de tempo, com tudo à vista. Descartada a versão com anel
  grande e tempo, tokens e velocidade em abas, que escondia dado atrás de clique.
- **O que volta para a linha.** O prazo do cache no último quinto dele, os artefatos quando há algum e cabe, e a marca do alerta de plugin.
- **Referências lidas na documentação.** Claude Desktop, Cursor, Zed e VS Code: anexos atrás de um "+", contexto num anel com o detalhe no
  clique, e a faixa do que mudou em cima do campo.
- **Descartado.** Só acertar os espaços e manter os onze itens, mostrado ao lado no mock.
- **Sem prova ainda.** Cliques, os menus do "+" e do "⋯" abertos, e a troca de largura com a janela aberta.

## Trabalho do agente num tom só na conversa (31/12/2026)

- **Caso.** No tema Claro a resposta, o "Pensou", o cartão de subagentes, a faixa do job e a caixa de mensagem ficavam todos no mesmo branco,
  separados só por bordas, com caixa dentro de caixa. O dono pediu mais diferença entre as partes e que a regra valesse em todos os temas.
- **O mesmo defeito nos outros temas, medido.** Contraste entre o fundo da conversa e `surface`: 1,00 em Claro, Clássico claro e Neutro
  claro; 1,05 no Claude; 1,08 no Tokyo Night; 1,11 no Dark; 1,13 em Fiorde e Neutro escuro; 1,18 no Vidro; 1,25 no Clássico escuro.
- **O tom é `raised` limitado a um degrau de 1,10 do fundo.** O `raised` inteiro do Clássico escuro quase igualava a caixa de mensagem. Tema em
  que ele não chega a esse degrau anda em direção ao texto; com transparência ou imagem de fundo, entra um véu de 5% do texto.
- **Descartado.** Dar borda a cada parte (mais caixas, o defeito de origem) e uma cor por tipo de trabalho (compete com a resposta).
- **Bloco sem depender das vizinhas na altura.** O respiro interno é constante em todas as linhas; o de fora, depois do bloco, entra na
  assinatura da linha (`after_card`). Medir pela vizinha deixaria a altura velha quando ela chegasse depois.
- **Encaixe da faixa.** Não encaixa com o grupo na mesma linha nem com transparência, em que apareceria através da caixa. O painel "Na fila"
  fica acima da faixa, nunca entre ela e a caixa: aberto no meio, ele a soltava a cada mensagem que esperava a vez. Com os recados das
  filhas agrupados na pílula, eles também não abrem o painel; aparecem com a entrega parada, com um comando recusado por haver fila e na
  prévia da aba, que não tem a pílula.
- **Sem prova ainda.** Clique e ponteiro, fundo com imagem e os visuais Chips, Claude Desktop e Árvore não foram vistos no app.

## Estilo Etapas na conversa do computador (01/01/2027)

- **Pedido.** O dono quer menos estilos de conversa e um padrão mais bonito e legível para quem não programa. O Etapas entrou ao lado dos
  outros, sem mudar quem já escolheu um; a retirada dos demais fica para depois do uso dele. O Terminal não muda.
- **Como se escolheu.** Ele montou a conversa peça por peça num protótipo e aprovou o resultado no app, com vídeo sobre conversas reais.
- **A estrutura é a do Claude e da Árvore.** A primeira versão trocou "Pensou N×" por "Trabalhou por X" e tirou as abas e o "Copiar
  raciocínio". Ele reprovou: a contagem diz quanto o agente pensou. Bloco sem pensamento é que mostra a duração no título.
- **Resultado em campos.** JSON vira campos com nome, também quando o comando escreve texto antes ou depois dele (`exit=0`). O original
  fica em "Ver dados originais", porque a conversão omite campo vazio e corta lista longa.
- **Descartado.** Mostrar a primeira linha do script como nome da etapa: não diz nada a quem não programa.
- **Só no computador.** O celular ficou de fora a pedido dele.
- **Padrão da instalação nova e dos temas Claro, Dark, Clássico e Neutro.** O dono pediu logo depois do merge, sem mexer em quem já tem tema.
  Claro e Dark ligam pelo `settings` do tema; Clássico e Neutro, pelo padrão da Aparência. Vale ao escolher o tema. O estilo gravado fica, e
  arquivo sem o campo ou instalação antiga sem arquivo continua no Clássico (`tool_look_before_steps`). Os outros temas seguem com o deles.
- **Codex.** O servidor só reconhece o comando e o patch escritos entre aspas duplas dentro da chamada. Nos outros formatos chega só o código: o
  Etapas mostra "Rodou um script" e tira dele o nome dos arquivos, mas a contagem de linhas pode faltar.
- **Sem prova ainda.** Cartão da lista de tarefas, pensamento aberto por padrão, o texto copiado e Windows.

## Subagentes em ramos e ícones coloridos no Etapas (02/01/2027)

- **Pedido.** O dono viu uma linha do tempo que se divide por agente num vídeo e quis o mesmo aqui, com cor nos ícones: cinza, leitura, edição e
  comando se confundiam. Aprovou por um mock em vídeo, feito com duas revisões reais. Isto troca a decisão de 31/12 de não dar uma cor por
  tipo de trabalho, só no Etapas; nos outros estilos ela continua.
- **Um bloco só.** Antes o subagente partia o trabalho em blocos separados, e rodando ele só aparecia na gaveta do rodapé. Agora fica no grupo,
  e o bloco segue aberto enquanto algum trabalha, mesmo com o turno parado. A gaveta continua igual.
- **A volta fica logo depois dos ramos.** Com o subagente em segundo plano, o que o agente fez nesse meio tempo aparece abaixo da volta, e não
  ao lado dos ramos: levar os ramos por trás das etapas seguintes apertaria o texto.
- **Chamados por um script.** A chamada feita de dentro de um script só entra na conversa no fim dele. Até lá os ramos saem da lista de
  subagentes: os nascidos depois do script e sem chamada na conversa. O lançado por outro subagente fica fora (`parentAgentId` na rota), e com
  algum de estado desconhecido o desenho não diz que eles voltaram.
- **Ações juntas e título.** Ações seguidas do mesmo tipo viram uma linha ("Rodou 5 comandos"), como no mock; a lista traz só as 12 últimas, e
  a conta que começa no corte leva "+". O bloco com subagentes se chama pelo tempo que levou, e a conta de pensamentos vai para o resumo.
- **Depois do último.** O bloco fica aberto um instante para dar tempo de ver as linhas se juntarem; a animação vale também quando a última
  tecla foi a mensagem enviada (`motion::turn_alone`).
- **Leitura da lista.** As ações vêm da lista de subagentes, pedida a cada 2,5 s enquanto algum roda na conversa aberta, como já era com a
  gaveta aberta.
- **Fora desta entrega.** O celular, a pedido dele. Os subagentes que são sessões do Hangar seguem com a linha própria.

## Folha única como opção, e paleta nova do Claro (30/12/2026)

- **Pedido.** O dono achou o tema Claro sem contraste e amador, e a animação da marca sem cor nele. Trocar só as cores não bastou: ele
  aprovou, num protótipo e depois na galeria, as barras num plano só com o conteúdo numa folha, e a Central sem caixas.
- **Opcional.** Ele não quer a folha em todo computador dele. Ela é o padrão, em todos os temas, e "Com divisórias" devolve as linhas entre
  as áreas e as caixas da Central. O resto da Central nova vale nos dois: letras e logo maiores, botões sem contorno, e a voz, a pausa e
  os widgets na faixa de perfis.
- **Por que a animação era cinza.** O destaque do Claro era grafite, e logo e bolinha pintam com o destaque. Agora ele é índigo, e os tokens
  opcionais `logo_middle` e `logo_inner` dão as cores dos outros arcos. Tema sem eles segue numa cor só.
- **Painel solto manchado.** No Claro, o painel translúcido deixava ver por baixo a própria sombra. Sobre fundo liso não há o que mostrar
  atrás, então na folha ele é opaco.
- **Cantos da folha.** O GPUI só recorta em retângulo: `chrome::sheet_edge` cobre as pontas com a cor da moldura.
- **Fora desta entrega.** O interior da conversa e o app do celular.

## Quadro do Assistente (31/12/2026)

A página do Assistente abria na conversa, e o que esperava a pessoa ficava numa gaveta. O dono aprovou o quadro: personagem com
balão no meio, peças dos lados, cor, fundo e ordem escolhidos por ele. A aparência mora na máquina dona (`look.json`).

**Cor.** O quadro pode ser claro num app escuro, e o contraste do texto é garantido por `Colors::of`, não pelo tema. Copiar linhas,
detalhe e rascunho da gaveta com cores por parâmetro daria duas versões de cada uma; por isso a troca fica nos tokens, presa ao
desenho do quadro (`with_page` desfaz ao sair, também em erro). O limite é o kit: `Button` resolve a cor no desenho, quando a troca
já acabou, e aí entram `page_button` e `page_off`; o campo de texto ganhou `colors` na cópia do kit, usado por `page_field`.

**Personagem.** A respiração, a 15 quadros por segundo, redesenhava a página inteira e, com ela, a janela. A página virou área
guardada e a raiz pinta só o personagem. Fora da vista ele não pede quadro.

**Gravação.** O `PATCH` exige o `rev` lido e leva a lista inteira de peças. Dois toques seguidos com o mesmo `rev` dariam 409 no
segundo; a fila manda um e usa o `rev` da resposta. Ela guarda a intenção, e não a lista: reenviar a lista de antes do 409 apagava o
que outro aparelho tinha acabado de mudar. Em `look_changed` ela relê e tenta a mesma mudança uma vez; na segunda recusa,
avisa.

**Dona fora do ar.** Na abertura do app, a máquina que não responde nunca chega a ser escolhida como dona, e o botão do Assistente
sumia. A última aparência guardada diz qual era ela. Quando essa máquina responde com o Assistente desligado, a cópia é apagada.

**Arraste.** A GPUI não gira nem escala uma `div`: a peça no ar fica 3% mais larga, com sombra e borda na cor escolhida, no lugar da
inclinação do mock.

**Personagem da pessoa.** O desenho leva cerca de um minuto e continua com o diálogo fechado, então o passo não pode morar no diálogo: ele sai do
que a dona responde, e a casa "+" da grade mostra o andamento. O texto da descrição fica na entidade, para não se perder ao fechar. O Desfazer do
personagem recém-criado aparece na folha porque, feito à mão, ele não tem mensagem na conversa que o mostre; vale só o da troca, e uma
mudança mais nova o esconde.

**Orbe da chamada.** A regra anterior mandava usar a pílula em qualquer página. No quadro o personagem dá o lugar, e a orbe encolhe
para as palavras caberem embaixo dela (`Seat::Board`).

## Orbe da voz (31/12/2026)

O dono pediu algo mais bonito que o cartão da voz e aprovou em vídeo a orbe: os três arcos da marca feitos de 104 pontos, com uma forma
por estado. No computador, dois lugares com encaixe no mais perto.

- **Por que o lugar é cedido, e não flutuante.** Por cima da lista ou do painel, ela cobriria a sessão ou o arquivo que a pessoa lê.
  Cada lugar cede 212 px, 256 px com os botões do aviso lado a lado ou 296 px com um embaixo do outro, quando a largura não dá para
  os dois ("Interromper agora" e "Deixar trabalhando" em 300 px). Com menos de 560 px de janela não sobra altura útil, e a pílula fica.
- **Por que na raiz.** As áreas da janela são guardadas entre quadros. Pintada dentro de uma, cada quadro da animação a redesenharia
  inteira, e a viagem não atravessaria a janela.
- **Formas ponto a ponto.** Toda forma tem os mesmos 104 pontos, e a troca liga o ponto N de uma ao N da outra em 380 ms.
- **O brilho é sombra desfocada** no nativo: o GPUI não tem gradiente radial.
- **Ação rápida.** A luz leva 0,55 s até a linha. O "certo" espera por ela, mesmo que a sessão já tenha saído da lista.
- **Movimento reduzido.** A forma troca sem viagem, luz nem ondulação; a linha da sessão ainda acende.
- **Página do assistente próprio.** Recados da página: `{"type":"voice","action":"start"|"stop"|"mute"|"unmute"}`,
  `{"type":"voice","action":"resolve","run":true|false}`, que responde ao último aviso que ela recebeu, e
  `{"type":"voice","action":"orb","rect":[x,y,largura,altura]|null}`, em px da página, com lado de 8 a 1024. O app responde pelo evento
  `hangar-assistant`: `{"type":"voice","state","text","level"}`, com `state` = `off`, `connecting`, `idle`, `listening`, `thinking`,
  `speaking`, `acting`, `done`, `unfulfilled`, `muted`, `paused` ou `error`, `text` ou `null`, e `level` de 0 a 1. Em `unfulfilled` vêm
  também `action`, o rótulo de fazer agora ou `null` quando não dá, e `dismiss`, o de deixar como está.
- **Falha de uma ação.** Ela não encerra a chamada. O servidor limpa a dele na fala seguinte, e o app faz o mesmo com a sua (ajuste
  que não salvou): sem isso a orbe ficava no "!" até o fim.
- **Prova.** No Linux, o app aberto numa chamada de verdade: estados, luz, mudo, arraste entre os dois lugares e encerrar. Sem prova no
  Windows, no macOS e num celular de verdade.

## Peças do Assistente no celular (31/12/2026)

O dono aprovou em vídeo a tela do Assistente montada por peças, com personagem, cor e ordem de cada pessoa. A aparência mora na máquina do
Assistente (`/api/assistant/look`) e vale em todos os aparelhos.

- **A mesma linha em dois lugares.** A folha "Esperando você" e a peça "Precisa de você" usam as mesmas linhas e a mesma leitura
  (`usePendingInbox`). Na folha elas seguem o tema do app; na peça, a cor escolhida. Por isso a cor passa pela paleta, e não por token.
- **Toques em fila.** Cada mudança aparece na hora e grava uma por vez. Com 409 `look_changed`, o app relê e repete a mesma mudança sobre a
  aparência nova, uma vez; a mudança é uma função da aparência, e não a lista pronta, para não desfazer a do outro aparelho. Depois de uma falha, ou com a
  aparência só do disco, a máquina é lida antes de qualquer gravação. O "Tentar de novo" não refaz a escolha que outra do mesmo campo já trocou, e o
  "Voltar ao padrão" ou a peça movida se refazem por baixo do que veio depois. Cada mudança guarda o que a pessoa via no campo: se a máquina traz
  outro valor ali, foi outro aparelho, e a mudança daqui sai da fila com o aviso dela. O que foi enviado sem resposta fica guardado por campo até a
  máquina ser lida, e não conta como de outro aparelho. O lugar se compara pela ordem entre as peças, nunca pelo índice: outra peça movida lá não derruba a mudança desta.
  O que veio depois e se refaz junto passa pela mesma conferência, e a escolha de outro aparelho não volta atrás. O Desfazer sem resposta não diz o que
  deixou: na leitura seguinte vale a escolha mais nova da pessoa. O "Voltar ao padrão" que gravou sem resposta oferece o Desfazer ao ser repetido.
- **Releitura automática que falha não avisa, nos dois apps.** Com a aparência, os itens da peça ou a conversa já na tela, a falha vai só ao diário (o do
  `apiFetch` no celular, o `native.log` no computador), nada sai da tela e a falha de gravação à vista continua. O aviso com "Tentar de novo" é da primeira
  leitura, sem nada para mostrar, e do que a pessoa pediu, inclusive o toque que esperava a leitura. Máquina do Assistente fora do ar continua dita na tela.
- **A Agenda de ontem não passa pela de hoje.** A releitura que falha mantém os compromissos sem aviso, como nas outras peças, mas só enquanto o dia lido
  ainda é hoje na máquina do Assistente: depois a peça volta a "carregando" e, se a leitura falhar, diz o motivo. O `native.log` leva só o status e o
  código da falha, porque o motivo pode trazer o nome dos compromissos. A versão da máquina fica guardada com a aparência, para a
  Agenda não piscar na abertura nem aparecer, com a máquina fora do ar, em quem nunca a teve.
- **Sessão que espera só some pelo que a pessoa fez.** "Precisa de você" esconde a sessão quando a pergunta dela foi respondida, adiada ou tirada
  neste aparelho, e só enquanto a pergunta e a atividade são as do toque. A hora da pendência fechada não serve: a rodada a fecha bem depois.
- **Falha sem linha à vista vira aviso do app.** Peça desligada, grupo fechado e folha fechada contam como fora da vista.
- **Arrastar sem altura guardada.** As peças ficam no fluxo normal da tela, e o arraste só as desloca: o tamanho medido serve para saber onde a
  peça cai, não para desenhar. Medida que não chega não esconde conteúdo. Só o título pega a peça, para dar para segurar e selecionar texto nas
  linhas, e a ordem que muda no meio encerra o arraste inteiro: sem isso a rolagem ficava travada.
- **O balão responde o envio.** Rodada que falhou, ação feita e resposta que é só cartão aparecem nele, e o cartão abre a conversa na mensagem dele.
  A fala não esconde o resumo depois que a conta do que espera muda.
- **Máquina do Assistente fora do ar.** Com outra máquina respondendo, a tela diz que falta a dona e mostra a última aparência, em vez de
  oferecer ligar o Assistente na outra.
- **Voltar é das peças.** A conversa aberta por elas é a mesma rota: o `usePreventRemove` segura o gesto do iOS e o voltar do Android. O toque na
  notificação abre direto na conversa (`?talk=1`).
- **Cor livre em três faixas horizontais.** Um quadro de cor pede arraste na vertical, que dentro da folha briga com rolar e fechar.
- **Por OTA.** Tudo com o que o binário já tem (gesture-handler, Reanimated, SVG e expo-image): nenhuma dependência nova.
- **Cabeçalho de uma linha de botões.** Nas peças, as configurações viram ícone e a linha de baixo diz só a máquina e a rodada: em duas linhas de botões
  o personagem descia para o meio da tela.
- **Máquina sem resposta não é "nada precisa de você".** Com uma delas em erro, a peça vazia diz que não dá para saber.
- **Prova.** Emulador Android, com servidor de teste: troca de personagem e de cor, arraste, menu de mover, imagem de fundo, arquivo quebrado e leitura que
  falhou. **Não visto no iPhone**, nem o teclado com um campo aberto dentro da peça, nem a leitura de tela.

## Vídeo e antes e depois no celular (01/01/2027)

Relatos do dono no mesmo dia, com vídeo do aparelho (Android).

- **A tela apagava com o vídeo tocando.** O `expo-video` 57.0.5 marca "tela acesa" só nas vistas que existem quando o vídeo começa a tocar
  (`VideoManager.applyKeepAwake`). A da tela cheia nasce com ele tocando. `keepScreenOn` desliga e liga a propriedade no primeiro
  quadro de cada vista, e a marca é refeita. Medido num emulador com a tela em 15 s: sem isso apagou antes de 12 s; com isso,
  acesa aos 36 s.
- **As barras do Android ficavam na tela cheia.** O Modal do React Native copia as barras da janela do app só ao abrir, e a ordem de esconder
  vinha depois e só para a de cima. Com o visor já num Modal, nem a ordem antes resolveria: quem manda nas barras é a janela em foco. Visor e
  tela cheia passaram para uma camada da janela do app, e o `react-native-edge-to-edge` esconde as duas. As margens também passam a
  ser as da tela deitada.
- **Zoom.** A pinça corre contra o toque (`Gesture.Race`): uma pinça rápida contava como toque e trazia os controles de volta. O arrasto
  de um dedo só liga com zoom.
- **Cortina do antes e depois.** A página diz onde está cada cortina (`ui/compare-stages`), e o app pega o dedo no primeiro toque na
  linha. Segurar a rolagem por aviso da página foi testado e perdia nos arrastos rápidos e inclinados. Fora da linha, o dedo que desce rola a
  conversa.
- **Lado a lado é o padrão no toque** (`pointer: coarse`) e até 480 px de largura, para a altura que o servidor mede ser a do celular, com um botão por página. A escolha fica no aparelho (`compareMode.ts`) e vale para
  todas as páginas e para a tela cheia; ela vai no documento, porque aplicada depois de carregar mudava a altura do cartão. Página publicada antes desta mudança continua como foi gravada.
- **Prova.** Emulador Android 15 com botões de navegação: pinça, arrasto com zoom, barras, voltar, tela acesa, seis arrastos
  inclinados na cortina e a escolha ao expandir. **Não visto no iPhone.**
