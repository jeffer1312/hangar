# Plataforma — nomes, pareamento, planos, ditado

Decisões medidas, com data e número. As regras vigentes ficam na seção abaixo (o `AGENTS.md` traz só as
que todo trabalho precisa e aponta para cá); a medição que sustenta cada uma mora na entrada de mesmo assunto.


## Regras vigentes

### Sessões: abrir, listar, estado, escrita e fila

- **Atalho No Hangar é uma cópia só por atalho, e de nenhuma sessão.** Dono vazio +
  `@cp_shortcut_key` no multiplexador: `close_all`/lista da sessão não o alcançam; clicar de novo
  reaproveita. A aba dele fica no painel de terminal de toda sessão. O estado chega pelo stream da
  lista (`shortcut_terminals`), nunca por SSE próprio; convidado não vê.
- **O git da sessão é o da worktree onde o agente trabalha (`git_cwd`), não o da pasta de
  abertura.** O Claude Code não grava a worktree irmã no `cwd` do transcript: o sinal são as
  chamadas recentes (`cd`, `git -C`, arquivo editado). Nada na principal tira a sessão da
  worktree: consultar a principal é rotina e faria o rótulo alternar. Arquivos e execução seguem
  no `cwd`.
  Evidência em [plataforma.md](#git-da-sessão-segue-a-worktree-onde-o-agente-trabalha).
- **Sugestão de nome só para o nome que a pasta deu, e nunca aplicada sozinha.** `name_auto` no
  `SessionSpec` marca o nome genérico; o executor da organização do ditado gera a sugestão a pedido
  do cliente do dono; a faixa aplica a rota de renomear. Sem modelo de organização escolhido, o
  modelo sai do catálogo da conta (padrão marcado; no Codex, o do `config.toml`); vazio registra `rename_suggestion_no_model`.
  Claude e Codex usam a conta da sessão; Kimi, Pi, omp e Antigravity usam a API externa da organização quando
  ligada e, com ela desligada ou falhando (menos vaga ocupada), a conta Claude padrão e depois a Codex padrão.
  Sugestão `fraca` (pouco contexto) se refaz na próxima mensagem da pessoa; "Outra" (`?again=1`) refaz
  na hora. A vida da sessão é conferida pela mesma fonte da leitura inicial. Evidência em
  [plataforma.md](#sugestão-de-nome-para-sessão-com-nome-genérico-28102026).
- **Descrição da sessão: campo do spec, uma rota só do dono, sem busca em conector.** `SessionSpec::description`
  chega à linha como `description` e aparece só no cabeçalho do chat; sem ela, `pair_task`. Dono, tool MCP
  `session_description`, `hangar-send --descricao` e a CLI `ppc` gravam por `PUT /api/sessions/{name}/description`
  (normaliza, 160 caracteres). Sem descrição, o servidor preenche sozinho, sem aceite: `POST` na mesma rota
  (pedido pelo desktop) ou a sugestão de nome com veredito `boa`; só grava com veredito explícito. Todo `PUT`,
  apagar inclusive, marca `description_auto_done` e o preenchimento não volta.
  [Decisão](#descrição-da-sessão-no-cabeçalho-01122026).
- **Sessão da bancada (`bench_env`) só sem terminal, para no limite e não continua sozinha.** `bench_env: "clean" | "user" | "user_no_memory"`
  no `POST /api/sessions` (`--bench-env` no `hangar-send`, `bench_env` no `new_session`) fica no `SessionSpec` e no
  sidecar e vale em toda subida; omitido = sessão normal, e nenhum padrão salvo a liga. Nos três valores:
  `auto_continue_off`, o `Switcher` não troca conta nem agente no limite nem no login recusado
  (`limit_switch_bench`), o provedor lembrado não muda, `hangar-send` e MCP não pedem a escolha de máquina e a
  subida de novo do Codex limpo ou sem memória nunca cai no app-server compartilhado. Com terminal (na abertura ou na troca para o
  terminal), ou `clean` com `read_only`, `claude_customizations`, `code_mode: true`, `jev: true` ou `link`: 400
  `bench_env_conflict`; `clean` fora do Claude e do Codex: 400 `bench_clean_unsupported`; `user_no_memory` fora deles:
  400 `bench_no_memory_unsupported`. A resposta do `clean` traz `env_left_on` e `env_removed`. A memória privada do
  Hangar (`/api/memory`, `memory_*` do MCP, `hangar-send --memory`, resumo da sessão) recusa toda sessão da bancada,
  também a `user` (`memory_disabled`), e nenhuma delas sobe com os hooks da memória do Hangar: a cópia do agente é um repositório novo a cada rodada e viraria um projeto novo
  na memória e no Sonho ([motivo](harnesses.md#bancada-fora-da-memória-do-hangar-17122026)). O que o limpo e o sem memória desligam em cada harness:
  [harnesses.md](harnesses.md#ambiente-limpo-da-bancada-14122026).
- **Sessão da bancada com `bench_isolation` só sobe dentro do envelope de leitura.** `bench_isolation: {copy, scratch,
  history, hide}` só vale com `bench_env` (senão 400 `bench_isolation_without_bench_env`); caminho relativo ou `hide`
  que cobre a pasta do usuário: 400 `bench_isolation_invalid`; máquina sem envelope: 409 `bench_isolation_unavailable`.
  Fica no `SessionSpec` e no sidecar, e toda subida sem terminal (`runtime/bench_isolation.rs`) envolve o harness
  pelo `hangar-bench-isolation`: `bwrap` no Linux, `sandbox-exec` no macOS. Some o `hide` e o histórico de conversa
  de todos os harnesses e contas (o do Antigravity fica para a sessão do Antigravity); volta a cópia, as pastas da
  execução e a conversa dela. O login nunca é montado à parte: a pasta da conta fica como está, e o Codex ganha um
  `CODEX_HOME` próprio feito de atalhos, `auth.json` e `auth.lock` inclusive. O Codex isolado não usa o app-server
  compartilhado. A resposta traz `isolation`. O que o agente vê em cada sistema: [formato da bancada](../bench/formato.md#isolamento-das-execuções).
  [Medição](#envelope-de-leitura-da-bancada-17122026).
- **A rodada da bancada é do servidor: uma por vez, `request_id` idempotente, retomada automática no boot uma
  vez sem progresso e teto somando o gasto de antes da queda, conferido também antes de cada execução nova.** A rodada roda numa tarefa do `hangar-server`
  (`crates/hangar-bench/src/service.rs`) com o estado em disco: trocar de tela, fechar o app ou abrir noutro aparelho
  não a para, só o Parar com confirmação. O mesmo `request_id` (do rascunho do servidor, trocado quando a rodada
  começa) devolve a mesma rodada; com outra ativa, 409 `bench_run_active` com o id dela. Na subida, a rodada marcada
  ativa volta pelo caminho do `--resume`; caiu de novo depois de uma retomada automática sem nenhuma execução nova
  registrada, fica `interrupted` com Continuar, sem laço (Continuar zera a conta). Antes de retomar, o gasto das
  execuções cortadas no meio (pelo transcript ou, sem ele, pela estimativa) entra no teto em US$: passou, ou passaria
  com o que falta, a rodada não continua; gasto ou previsão sem valor também barra, salvo a rodada aceita sem estimativa.
  Durante a rodada, o gasto registrado (mais o cortado) que chega ao teto para a fila: as que rodam terminam e ela fica
  `interrupted` pelo teto, e o Continuar do desktop pede um teto novo (`max_usd` no `continue`). A interrompida não é
  ativa: sem pílula, o `overview` a traz em `interrupted` e o Resultado mostra o motivo e o Continuar; o celular a
  lista em "Última rodada". O transcript que aparece depois da abertura vai para `events.jsonl` (`transcript_found`).
  Tirar teste com a última rodada da suíte por terminar (anda, para, ou interrompida ou parada com execução sem
  registro) é 409 `bench_case_run_unfinished`. Os registros da rodada são lidos fora do laço do servidor.
  Agente que não inicia não leva nota zero: a execução volta para a fila e, na segunda falha seguida, só ele fica
  pausado (`paused`, com o motivo) enquanto os outros seguem. `POST …/competitors/{id}/retry` o devolve à fila e
  `…/drop` segue sem ele (`dropped`): quem saiu não entra no par do veredito enquanto sobrarem dois que ficaram.
  [Motivo](#a-rodada-da-bancada-é-do-servidor-20122026).
- **O duelo de layout é uma rodada da bancada, sem nota, e nada liga uma página ao agente antes da revelação.** Ele usa a
  mesma fila, pausa, Parar e retomada, e a mesma trava de uma por vez; não entra em placar, veredito nem estimativa, e o
  resultado sai dos votos. Até o `reveal`, nenhuma resposta, evento ou aviso traz algo que diga de quem é a página: nem
  sessão, tempo, custo ou falha, nem apelido que se repita de um pedido para o outro. Campo novo em `RunSummary`, no
  evento `bench` ou no `GET runs/{id}` passa por `view.rs::blind`. O HTML do agente sai como texto, com política sem
  rede na frente. Contrato: [formato da bancada](../bench/formato.md#duelo-de-layout-apibenchduels).
  [Motivo](#duelo-de-layout-é-rodada-às-cegas-e-sem-nota-23122026).
- **O pedido livre é um duelo de um pedido só, e a resposta dele também não diz de quem é.** O resumo sai com
  `kind: "request"`, sem `running` nem `execs`, e a resposta só chega com todas prontas. O projeto escolhido entra por uma
  cópia do último commit: nada do que o agente muda volta para a pasta original. Contrato:
  [formato da bancada](../bench/formato.md#pedido-livre-apibenchrequests).
  [Motivo](#pedido-livre-é-um-duelo-de-um-pedido-só-23122026).
- **`current_tool` só na linha da lista, nunca no `StateEvent`.** Família, nome e alvo curto, saneados por
  uma função só (nunca o argumento), só com `working`, e só depois de igual em duas voltas seguidas da
  lista, para ferramenta rápida não reenviar a lista inteira. Leitor sem fonte confiável deixa a linha sem
  o campo, e o cliente mostra o texto de antes.
  [Contrato](#ferramenta-em-uso-na-linha-da-lista-duas-voltas-iguais-30112026).
- **Resposta final com opções em letras marca a linha `awaiting_reply`; o estado segue `idle`.** O mesmo parser
  do nativo (`hangar_api::lettered::awaits_reply`) lê o texto cru da última resposta sem pedido do dono depois; a
  marca só fica na sessão parada, sem fila nem pergunta, fora de filha ligada e de orquestração
  (`list::reply::only_free`). Clientes a contam como "Esperando você"; o push manda "aguardando" no lugar do
  "terminou", sem o tempo mínimo. Nunca `awaiting_input`: seguraria fila, loop e sono.
  O que vem de filha espera à parte (`groups/child_hold.rs`).
  [Decisão](#resposta-com-letras-espera-o-dono-na-lista-10122026).
- **Qual conversa é a da sessão é o Rust que decide** (`locate.rs`, a descoberta da lista), e a
  troca de transcript só vale lida duas vezes seguidas; provider, modo do Codex ou outra vida da
  sessão trocam na hora. Com o chat ao vivo aberto, o `/history` segue o transcript que o hub
  confirmou. A reabertura em erro também é do Rust
  (`RuntimeRegistry::request_reopen`), sem pedir ao Python. Evidência em
  [plataforma.md](#a-conversa-da-sessão-é-escolhida-pelo-rust-e-a-troca-espera-duas-leituras).
- **A porta 8765 é do `hangar-server` (Rust), sem Python atrás.**
  O Rust atende `/history` e `/events` de Claude/Codex, `/api/costs`, `/api/uso`, `/api/cotacao`, o
  custo de sessão Codex, a busca (`/api/search`, com o índice das conversas), o Perguntar
  (`/api/ask-history`) e o Arquivo (`/api/archive*`) com o token do dono, e o terminal real do dono (só pelo
  `?token=`, sem conferir Origin). Custos e uso têm índice próprio
  (`custos-rust.sqlite3`) no cache local; a faixa `stats` do chat também é do Rust. Contas
  Claude/Codex e cotas são só do Rust. Anexos, o `/transcribe` da sessão, a saída ao vivo de
  ferramenta (`bash-output`, `tool-progress`) e a imagem colada no terminal são só do Rust, com a
  sessão tirada da lista dele. Imagens de conversa transferida (`transfer:`)
  também são lidas no Rust, com conferência do snapshot e do vínculo da thread. Evidência em
  [accounts-uploads-rust.md](accounts-uploads-rust.md#anexos). Caminho sem handler
  leva 404 do Rust. A 8766 e a 8768 são do Rust. Quem sobe e religa o servidor é o gerenciador do
  sistema (systemd nunca desiste, com espera crescente até 10 min e `WatchdogSec`; tarefa do Windows
  com reinício em falha), pelo `hangar-launcher launch backend`. Formato de `ChatEvent`, ids de
  evento e contrato da porta privada sobem `INTERNAL_PROTOCOL`.
  Medidas e motivo em [plataforma.md](#hangar-server-a-porta-pública-em-rust-o-python-atrás).
  Índice, paridade e medidas de custos em [plataforma.md](#custos-e-uso-no-hangar-server).
- **As escritas do dono em sessão Claude e Codex, com e sem terminal, são do Rust.** `/input`
  (`/clear` incluído: o ator do terminal o conduz), `/steer`, `/interrupt`, `/keys`, `/select`,
  `/select/submit`, `/term-input`, `/answer`, o descarte da fila, o painel da fila (`PATCH` e
  `DELETE queue/<id>`, este com `?only_waiting`, `POST queue/reorder` e `POST queue/<id>/steer`) e
  os controles do Codex são decididos no `hangar-server` (`session_write/table.rs`). O `/input` e o
  `/api/broadcast` para nome sem entrada no Rust também são dele (`session_write/unowned.rs`): Codex
  rodando direto no tmux é digitado com prova, só com o campo vazio e pronto (senão 409
  `codex_composer_busy` ou `codex_menu_open`, sem fila); shell ou programa desconhecido, 400 na
  hora; nome inexistente, 404. `model-effort` fora do Claude é 409 `erro_model_effort_so_claude`.
  As outras rotas sem entrada no Rust levam o 404 do Rust. Entrada doente é 503
  `runtime_unhealthy`, corpo fora de forma é 422 `erro_corpo_invalido`, nunca repasse. Sessão sem
  terminal religando ao mesmo cano vivo não é entrada doente: a escrita vai ao ator e espera na
  fila até religar. Na sessão sem terminal doente, o painel da fila (tirar, editar, mover) vai ao
  ator mesmo assim: a fila é dele e não depende do agente de pé. Cada sessão
  tem uma porta de entrada no Rust: o Python a fecha antes de congelar ou transferir a sessão
  (renomear, trocar de conta) e a reabre depois; fechada pela troca de conversa, recusa na hora
  (409), fechada por congelamento curto, a escrita espera. O convidado (8766) é atendido pelos
  mesmos handlers do Rust; o Python não tem mais `input`, `broadcast`, `history`, `btw` nem as
  rotas de mod. Contrato e motivo em
  [plataforma.md](#escritas-do-claude-no-hangar-server) e
  [fronteira](#perguntas-permissões-e-ciclo-de-vida-no-rust-fronteira-com-o-python).
- **O registro da sessão (`session-specs/<chave>.json`) se reconhece pela chave, nunca pelo `name` gravado**, que pode ser de antes de
  renomear; quem o lê põe o nome atual. [Motivo](#sessão-renomeada-logo-depois-de-aberta-26122026).
- **Pergunta, permissão e menu exibidos levam `interaction_id`, e a resposta devolve o do cartão
  em que a pessoa agiu.** `/select`, `/select/submit` e `/answer` sem ID recebem 409
  `erro_interacao_sem_identidade`; ID de pergunta trocada ou de outra vida, 409
  `erro_interacao_desatualizada`; vínculo ilegível, 503 `erro_interacao_indisponivel`. Nunca
  associar a resposta à pergunta atual: cliente antigo sem ID é recusado de propósito. O ID vem do
  que foi publicado (`StateEvent`, `AskQuestion`, linha da lista), nunca buscado depois do clique.
  Codex com terminal não informa quem resolveu: a resposta escrita sai 409
  `erro_sem_confirmacao_resposta` e o cartão fecha no `serverRequest/resolved`, sem "permitido" ou
  "negado por você".
- **Abrir, reabrir, retomar e restaurar sessão é do Rust, por um lançador só.** Toda origem (telas,
  voz, `hangar-send`, MCP, `orq`, outro servidor, `claude`/`codex`/`pi`/`omp`/`kimi` digitados no
  terminal) manda um `SessionOpenRequest`; `resolve_open()`, em `hangar-session-open-policy`,
  decide conta, modo, modelo, plugin e com/sem terminal. O servidor fornece os fatos, reserva
  o nome e grava o `SessionSpec` em `~/.hangar/session-specs/<chave>.json`. Modelo, esforço e
  permissão omitidos vêm do padrão
  salvo no servidor (`~/.hangar/session-defaults.json`), que vence a criadora; `inherit: true` traz
  a permissão dela; convidado não recebe. Convidado abre no modo da conta, como o dono, e escolhe qualquer
  modo. Só o marcado pelo dono (`asks_approval: true` no `guests.json`) nasce no que pergunta, e bypass,
  Full Access, `auto` ou `yolo` pedidos por ele, na abertura ou nas rotas de modo e na tarefa agendada,
  são 403 `erro_convidado_modo_permissao`
  ([motivo](#convidado-marcado-pede-aprovação-antes-de-agir-13122026)). Reabrir é `reopen_session(spec ⊕ SessionChange)`;
  retomar do Arquivo e `/resume` passam pelas mesmas guardas da criação. Com o servidor fora, o
  comando de terminal `hangar-server open` abre igual e o servidor adota depois; `-p`, pipe,
  `--resume` explícito, subcomando e flag desconhecida seguem com o CLI cru. Depois de reboot ou
  queda do tmux o Rust restaura as sessões com terminal pelo spec (`~/.hangar/session-restore.json`,
  comando no `new-session`, nunca digitado no shell); o tmux-resurrect pula as sessões do Hangar.
  Servidor tmux da fotografia ainda vivo nunca ganha outro por cima (sem socket, `SIGUSR1` o faz
  recriá-lo), e a conversa presa num agente vivo não ganha um segundo processo pelo `--resume`;
  a lista não escolhe entre dois registros nativos vivos da mesma conversa. [Motivo](#servidor-tmux-antigo-vivo-não-ganha-outro-por-cima-27112026).
  Sessão que bate o limite de uso troca de conta ou de agente sozinha nos quatro harnesses (Claude,
  Antigravity, Codex e Kimi): a configuração e a decisão pura moram em `hangar-limit-switch`
  (`~/.hangar/limit-switch.json`), expostas em `/api/limit-switch/config` (somente dono, fora da porta
  8766). A política tenta primeiro outra conta com folga no mesmo harness e, sem ela (com
  `allow_cross_harness` ligado), segue a ordem configurável (padrão `Claude → Antigravity → Codex →
  Kimi`), transferindo na mesma sessão com dossiê sem ferramentas e consultando a cota do Antigravity
  da conta padrão sob demanda via `refresh_agy_accounts` antes de decidir. Login recusado
  segue o mesmo vigia: com login no disco reabre uma vez na mesma conta; recusou de novo ou o login
  sumiu, vai à conta logada de mais folga do mesmo agente; sem nenhuma, avisa `limit_switch_login_lost`.
  Login recusado nunca troca de agente, mesmo com `allow_cross_harness` ligado: o `/login` resolve, e
  outro agente levaria a conversa para longe da original. No diário, a troca de conta é `switched`
  (`login_switched` no login) e a ida a outro agente no limite é `transferred`
  ([motivo](#login-recusado-não-troca-de-agente-15122026)). Não há lançador
  Python. Decisões e medições em
  [plataforma.md](#abertura-de-sessão-única-no-rust) e
  [harnesses.md](harnesses.md#troca-automática-e-transferência-universal-entre-os-quatro-harnesses-02122026).
- **Padrão de abertura é do servidor; cliente só manda o que a pessoa escolheu naquela tela.**
  Opção nova de abertura entra no `SessionOpenRequest` como `Option` (omitido = padrão do
  servidor), com o padrão gravado no servidor (`session-defaults.json`, ou `session-options.json`
  para as opções da tela Beta) e aplicado no `resolve_open()`; nunca numa preferência do cliente
  (`appearance.json`, armazenamento do aparelho) posta no corpo. Todo campo do pedido está na
  tabela do crate `hangar-session-open-fields` e é dito pelo `hangar-send --new` e pelo MCP
  `new_session`. Travas: `every_open_field_is_said_by_the_cli_and_the_mcp_or_is_only_of_the_server`
  e `a_field_with_a_server_default_keeps_the_explicit_value` (`session_open/tests.rs`),
  `new_session_says_every_open_field` (`mcp/tools.rs`), `new_says_every_open_field`
  (`hangar-send/tests/open_fields.rs`) e `the_open_body_does_not_depend_on_what_this_computer_saved`
  (`desktop-native/src/app/create/default_tests.rs`). Evidência em
  [plataforma.md](#padrão-de-abertura-é-do-servidor-22112026).
- **Continuar em outra máquina: duas fases, nunca as duas vivas.** O crate `hangar-machine-move` faz o pacote
  do git (bundle com retratos do índice e da pasta, origem intocada) e o registro; `machine_move/` no servidor
  conduz A e B. Fase gravada antes de cada chamada à outra máquina, rotas de B repetíveis pelo id, a trava
  (`machine_move/guard.rs`) barra todo caminho que revive a sessão em A até B confirmar, B mudo nunca vale
  como desfeito. B importa só em worktree nova e desfaz só o que criou. Grupo vai junto pelo `Move` da dona.
  [Decisão](#continuar-a-sessão-em-outra-máquina-06122026).
- **Balanceamento: a máquina da sessão nova é escolhida pelo servidor, só com `machine: "auto"`.**
  Passo antes do `decide()` no `POST /api/sessions` (`placement/`), com o `choose` puro no crate
  `hangar-placement`; nunca no `resolve_open()`. A tela pede `/api/placement/suggest` (sem efeito) e
  cria na máquina marcada; MCP e `hangar-send` sem máquina mandam `auto`. Não balanceia convidado,
  reserva, conta, motor ou perfil daqui nem orquestração (criadora em grupo `orq` ou que conduz execução viva).
  Mesma raiz git de sessão aberta e trabalho não publicado ficam; regras do dono vencem a carga;
  limite, não pontuação. Com a máquina pedida pelo nome, a conta do pedido é a de lá, conferida na lista
  dela antes de clonar; motor e perfil seguem recusados. O id da máquina é o `CP_SERVER_ID` que ela informa nos fatos. O pedido
  encaminhado vai com `machine` fixada e a herança só da criadora, lida aqui sem a resolução da abertura.
  Prazos: fatos 10 s, abertura lá 150 s, clone 660 s, cliente (MCP, `hangar-send` com máquina) 900 s. Regras em
  `~/.hangar/placement.json`, gravadas pela tela em todas as máquinas.
  [Decisão](#balanceamento-de-sessões-entre-máquinas-27112026).
- **Trocar o nome da sessão é do Rust (`session_rename/`), com desfazer.** Tudo que recusa vem antes
  do primeiro efeito; a troca segura a reserva do nome novo e as portas dos dois nomes; a sessão viva
  fecha sem matar e reabre no nome novo na mesma geração; falha no meio desfaz e diz o que não voltou.
  O Python só repassa (convidado com conta). Evidência em
  [plataforma.md](#trocar-o-nome-da-sessão-é-do-rust-23102026).
- **Nova conversa do Claude sem terminal usa uma reserva pré-aquecida fora da beta de memória** (`crates/hangar-server/src/prewarm/`):
  com a tela aberta o cliente pede `PUT /api/sessions/prewarm` e o create leva `prewarm`. A reserva
  nasce pelo mesmo lançador, sem sidecar até a adoção, com chave, id e nome definitivos; adota só
  com impressão, nome, conta, `config_marca` e pasta iguais, senão descarta e abre frio. Falha não
  vai à tela. Evidência em
  [plataforma.md](#reserva-pré-aquecida-da-nova-conversa-do-claude-22102026).
- **Sessão oculta e parada além do prazo adormece; ler não acorda, escrever acorda onde estava.**
  A vigia `session_sleep/` só pré-seleciona; o `sleep_*` do `RuntimeRegistry` reconfere sob a porta
  fechada e desiste calado. A marca `asleep` mora no sidecar sem terminal e o spec segue com a
  superfície de antes: acorda com terminal se tinha, também na subida do Rust. Um acordar por vez
  (`waking` + `rewake`), texto pela fila durável. O Codex com terminal acorda com a permissão menor
  entre rollout e sidecar e só adormece sem ninguém ligado depois da última rodada. Claude sem
  terminal segue no estacionamento de 65 min. O cliente só manda `sleep` a servidor cujo `GET` o
  trouxe. Evidência e limites em
  [plataforma.md](#sessão-oculta-adormece-e-acorda-onde-estava-03112026).
- **Perguntas, permissões e ciclo de vida da sessão aberta são do Rust.** Rust: plugin do Claude (`/api/plugin/*`, `plugin::Store`), fatos e entrega, modos de
  permissão (sondagem, troca, memória), Codex e Claude com terminal adotados (o Claude pela
  `CP_SESSION_KEY` do pane, que o vínculo do Python também usa), pane morto, fechamento, `/clear`,
  troca de conversa e sidecar, e toda reabertura pelo spec (`claude_reopen.rs`, `codex_relaunch`):
  terminal↔sem terminal, `/recarregar`, `/conta` com a conta ChatGPT fixa, o modelo e o Fast dela, e
  o bypass; o modo vem do spec e do observado, nunca do rodapé lido na hora. A transferência
  Claude→Codex (`/conta` com `credential_id`) também é do Rust: conversão e registro em
  `hangar-conversation-transfer`, importação em `hangar-codex-transfer`, ciclo de vida no servidor.
  A origem só é substituída depois da persistência integral, e falha restaura o Claude; não há
  motor nem ponte Python da transferência. Todo `DELETE`, do dono e do convidado que alcança a
  sessão (`caller.can`), fecha inteiro no Rust, pelo nome quando não há entrada
  (`runtime/close_name.rs`), com `then`, nome fechado, grupo, convites, atalhos e cofre; o Python
  não recebe nada. Processo que sobrevive é 500 `session_kill_unconfirmed`, com fila, sidecar e
  convite intactos. Quem um handler viu por `routes::gate` ou `routes::who` que não é o dono nunca chega ao Python:
  o `pass` responde o 401 contado (429 bloqueado) ou o 403 do convidado com login. Python:
  autorização das portas dele. Responsabilidade migrada nunca volta ao Python: Rust indisponível
  é erro visível. Modo de permissão gravado desconhecido é
  recusado; ausente é o padrão da abertura.
- **Tempo da sessão parada vem da conversa, não do mtime do transcript.** Com `idle`, `last_activity`
  sai do `ReplyCache` (último evento da conversa); o mtime anda sozinho e impediria ocultar e
  adormecer. O mtime segue como chave dos caches. Evidência em
  [plataforma.md](#tempo-da-sessão-parada-vem-da-conversa-não-do-mtime-05112026).
- **A lista do dono é do Rust; o estado vem dos atores em processo.** `GET /api/sessions` e
  `/api/sessions/events` do dono saem do `ListHub` (`list/hub.rs`): um produtor por servidor,
  ligado enquanto houver lista aberta ou assinatura interna (filha ligada; continuar sozinho com sessão
  Claude com terminal ativa há pouco ou à espera da rede), tique de 1,5 s, JSON só quando a assinatura muda; cada
  conexão só lê o publicado. Escrita nas pastas de estado das contas (marcador, registro nativo,
  pergunta aberta) reclassifica só a sessão afetada sobre a última rodada boa, juntada em 150 ms;
  observador que falha vai ao diário e o tique continua valendo. Pi/omp/Kimi usam o estado
  dos atores com identidade da vida e conversa; transferências, `orq`,
  acesso de convidado, atalhos e problema do Claude sem terminal a ponte lê do disco
  (`list/local_*.rs`); sessão sem terminal e Codex com terminal adotado, do
  `RuntimeRegistry`; pergunta segurada e presença do app no Claude, do `plugin::Store`. Falha
  nunca vira lista vazia nem a do Python: 503 com código no `GET`, `list_error` com código no SSE,
  `problema` interno na linha quando só os fatos caíram (a saída o tira e o registra no diário).
  Um registro ruim não derruba a lista: o de transferência que não se lê marca só a sessão dele
  (`transfer_record_unreadable`, na tela). Do registro de outra versão ainda se leem nome e fase: a sessão
  que só ele mostra continua na lista, para não passar por encerrada. Sem nem o nome, vai só ao diário com o
  id e o motivo, uma vez por mudança. Pasta que não se lê sem leitura boa anterior sai com a lista e
  `facts.unknown`: ausência não prova morte, então grupos, loops e avisos não encerram ninguém por ela, e quem assina a
  lista por dentro (`InternalSubscription::rows`) espera a completa.
  Quem autoriza escrita (`session_phase`, `transfer_active`) segue recusando a sessão do registro ruim.
  Fim de turno do loop e do `then`, e a retomada na subida, releem a lista que falhou (2 s dobrando até
  60 s) enquanto houver loop ativo ou vínculo; transição nova da sessão cancela, para não dar duas voltas.
  Medidas em [plataforma.md](#lista-do-dono-no-hangar-server).
- **O custo do Claude na linha da lista é refeito no máximo a cada 15 s enquanto o transcript cresce, e o índice de
  custos reaproveita a conexão SQLite.** Quem pede a conta final é o tique da lista, sem temporizador próprio. A conexão
  guardada sai antes de apagar os arquivos do índice e não volta de operação com erro.
  [Medição](#custo-na-linha-da-lista-sem-reabrir-o-índice-25122026).
- **Ajuste do servidor que não se leu é lido de novo.** `AppState::settings_snapshot` guarda só a leitura
  boa (a da vida do servidor); a subida insiste até 3 s antes dos serviços que nascem dela uma vez só.
- **A porta privada de loopback do Rust mora no mesmo processo**, anunciada na saúde somente como
  endereço; o segredo é gerado na subida e nunca sai dele. O pane é lido da tela-sombra do
  `TerminalPool` (`hangar-terminal-shadow`, alimentada pelo `%output` do observador `-C`), com
  `capture-pane` só quando ela não pode responder: quem lê o pane de Claude com terminal para o
  estado ao vivo é o `Monitor` (abaixo; modo de permissão, entrega e captura avulsa do push também
  são do Rust); o Python não observa pane para estado nem prévia. Pi, omp e Kimi compartilham a captura
  e o estado temporal no ator Rust; Codex conserva estado e prévia nativos. `/clear` ou troca do filho
  descartam leituras antigas; sidecar Claude vazio continua sendo uma resposta; erro de captura
  vira `problema` registrado no diário e no log (não chega à tela), nunca leitura Python.
  Evidência em [plataforma.md](#observação-terminal-rust-erro-visível-sem-captura-python).
- **Estado ao vivo de Claude com terminal é do `Monitor` do Rust, em qualquer porta.** Um por hub (`side.rs`), nascido com o primeiro assinante: o `/events` do dono
  ou o canal privado `/__hangar_server/state/{name}/events`. Ele publica `state`, `preview`, `ask_question` e `suggest` pelo retrato do hub, com o
  `interaction_id` da pergunta ou permissão em aberto, e drena a fila direto no `RuntimeRegistry`
  (`LiveSources::deliverable`); o Python não tem monitor de estado nem de prévia. Captura em processo
  (`-C`; psmux avulso no Windows), fatos do plugin lidos do `plugin::Store` do Rust; leitura que
  não vem é `problema=state_facts_unavailable`, nunca estado inventado, e esse código vai ao diário
  e ao log, não à tela (portão de saída, regra "Aviso na tela só para ação que falhou"). O `Sources` não tem método com corpo
  padrão: fonte que esquece um não compila. A lista lê o último `state` do `Monitor` vivo
  (`state/published.rs`) e não captura o pane dessa sessão.
  Codex (`info.headless`), Claude (provider `ClaudeHeadless`) sem terminal e Codex com terminal
  cujo ator é do Rust (`codex_terminal_owned` em `side.rs`) têm no lugar do `Monitor` o feed do runtime
  (`state/runtime_feed.rs`): o ator escreve vista, erro e prévia num canal em processo
  (`RuntimeRegistry::live`), fora do `/runtime/events`, e o feed publica os seis eventos (os quatro
  mais `pensamento`/`ferramenta`) coalescidos em 150 ms; o Python não os produz nem os repassa. No
  Claude a sugestão sai do `plugin::Store`, e a sessão parada mostra o estado
  estacionado (linha de status, modo de permissão, `dead` sem sidecar nem troca), tudo no Rust; o
  Python não os produz em nenhum modo. Evidência em
  [plataforma.md](#estado-do-claude-sem-terminal-no-feed-do-runtime).
- **A fila durável ao vivo do chat é do hub do Rust, em qualquer porta.**
  Estado, persistência, lotes e recibos estão no `hangar-runtime-queue`. O servidor fornece a
  telemetria de entrega, chamada depois da gravação durável.
  Um produtor por hub e por geração (`queue_feed.rs`) lê a projeção da fila e publica
  `message`/`queue_confirmed` pelo retrato; o login de convidado lê o mesmo hub no Rust. A
  baixa da fila do Codex sem terminal é pedida pelo hub ao ator, em processo. Contrato e diferenças em
  [plataforma.md](#fila-durável-ao-vivo-no-hub-do-rust).
- **Só o Rust lê o arquivo de estado da fila (`runtime/<chave>.json`).** No Windows a leitura de
  fora no meio da troca do Rust falha e faz a troca falhar. O que precisava dele é do Rust
  (`patch_meta`/`clear_cano` do Claude, `native_message`, recibos na caixa do Rust). O sidecar do
  Claude é gravado só pelo Rust, sob a trava `<nome>.lock`; leitura de sidecar passa por
  `hangar_core::fs::read_replaced`, que no Windows espera a troca em andamento. Evidência em
  [plataforma.md](#o-python-fora-do-arquivo-de-estado-da-fila).
- **Consulta por conversa a índice de transferência usa `hangar_conversation_transfer::read_index`, nunca
  `read_replaced`.** Só o `Store` grava `native`, `thread` e `life`, sob a trava que essa leitura respeita, então
  o índice ausente não espera; o `session` também muda ao renomear a sessão e segue com a espera.
  [Medição](#arquivo-sem-espera-por-índice-ausente-no-windows-25122026).
- **O lote de preparo e despacho da fila grava sem fsync.** `Prepare`, `BindDispatch` e `BeginDispatch`
  saem numa transação SQLite em `synchronous = NORMAL` antes dos bytes irem ao agente; `FULL` fica para
  `flush_slot`, o fechamento do WAL e a migração (barreira antes de apagar os arquivos legados). Risco aceito:
  queda de energia ou do sistema logo depois do envio pode reenviar a mensagem, duplicada; queda só do
  processo não perde nada. Evidência em
  [plataforma.md](#lote-de-despacho-da-fila-sem-fsync-11122026).
- **Sessão com terminal que some sem fechamento pelo Hangar fica na lista para reabrir.** Vira registro em
  `fallen-sessions.json` (linha `dead`) com a causa do journal quando há e `terminal_died` quando não há,
  inclusive sem unidade do pane. Só não entra a que o Hangar fechou (`restore::forget`) e a que a pessoa
  encerrou no próprio agente: o `session.end` do Claude com `prompt_input_exit`, que o plugin manda ao
  servidor, preso à chave da vida (atravessa o `/clear`). Agente sem esse aviso (Codex, Pi, omp, Kimi, Antigravity) fica na lista e se dispensa. O órfão
  do psmux não é trocado pela morte comum do pane, e o nome que um órfão segura fica só com a busca dos
  órfãos. Quem mata o terminal de propósito sem reabrir chama `forget` (exclusão da conta, convidado sem dono,
  o sono e a troca para sem terminal, antes de fechar o pane). Só a queda com a linha do journal vai à
  telemetria como erro de saúde; a sem linha só conta. Evidência em
  [plataforma.md](#sessão-sumida-sem-fechamento-vira-caída-15122026).

### Grupos, filhas e orquestração

- **"Esconder filhas" é uma escolha só, guardada no servidor.** `/api/hide-children`,
  `~/.hangar/hide-children.json`, crate `hangar-hide-children`; cada servidor a repassa às outras máquinas do dono e a
  manda aos aparelhos pelo evento `hide_children` da lista. Vale para "Esconder filhas na borda da aba" do nativo e
  "Esconder sessões filhas" do Expo. O campo `enabled` do arquivo é contrato com o plugin pmedico.
  [Decisão](#esconder-filhas-vale-em-todas-as-máquinas-23122026).
- **Orquestração: um time por trabalho, editado pela tela ou pelo LLM.** Sem grupo usa
  rascunho da identidade atual; não importa time padrão/contrato anterior. Ao lançar, associa
  esse registro ao grupo por `/orq/grupo`, preservando escolhas. O vigia fecha executor e
  revisor concluídos; desarmar somente após conferir a limpeza. Evidência em plataforma.md.
- **Provas de orquestração usam temporário fora da pasta durável.** `orq proof` isola builds,
  caches e sandboxes; só resultados publicados permanecem no histórico. Depois da retrospectiva,
  `orq podar --apply` remove os diretórios regeneráveis de execução encerrada, e `--check`
  confere a limpeza. A atualização poda também execuções antigas válidas e registra as que
  preservou. Contrato em [plataforma.md](#armazenamento-das-provas-de-orquestração).
- **Grupo: protocolo reinjetado no `SessionStart`, saída por UMA esteira, anti-loop no backend.**
  Só quem estava sem grupo recebe o protocolo, sem lista de membros; entrada, saída e troca de
  tarefa não acordam ninguém, e o grupo se consulta (`sessions`, `--list`). Grupo `orq` não recebe
  nem o protocolo: o kick-off traz canal e contrato. O texto é do Rust (`groups/text.rs`) e o hook
  é o `hangar-server pair-context`, sem rede, que responde com o servidor parado; só o Claude
  reinjeta.
  Varredura de sessão morta confirma ausência por TEMPO, nunca por número de polls. Aviso do app
  sai como `[painel: <rótulo com espaço>]`, nunca `[de: …]`: o modelo responde a quem assina.
- **Grupo de 1 só existe no grupo `orq` com execução `auto` viva.** Viva = `orq.json` com `auto`
  e sem `execucao_fim`, nunca o batimento do vigia; acabada (ou não iniciada em 1 h), a varredura
  do `list()` dissolve o grupo e arquiva o contrato.
- **Sessão orq: a conversa e o painel saem dos arquivos da execução, por um parser só**
  (`orchestration/timeline.rs`). O `ChatEvent` leva `orq` (texto cru mantido); o painel é um `GET` por
  execução em `/api/sessions/{name}/orq/panel`, fora do alcance do convidado e sem escrita, e o
  Time lê o estado da lista de sessões. O `orq` (`crates/hangar-orq`) só grava o que não dá para derivar.
- **Modelos Pi/omp/Kimi, sincronização omp e backend de orquestração pertencem ao Rust.**
  `provider_models/` decide catálogo, troca e confirmação no agente, incluindo o inbox Pi;
  `omp_sync/` reconcilia plugins e contexto e conduz o sincronizador em background;
  `orchestration/` lê execuções, watchdog, política, time, plano, timeline e painel e lança pelo
  lançador único; os leitores de execução, plano, papéis, triagem e armazenamento moram no crate
  `hangar-orq`. O motor externo da skill usa esses leitores pelo CLI Rust; o Python não tem essas
  rotas. Os fatos
  internos `orq/*` foram removidos. [Contrato](#provedores-e-orquestração-no-rust).
- **Plan progress lê o `.md` do plano**, sem arquivo de estado: blocos cercados são removidos
  preservando offsets. A lista, as rotas, o bastão e a prévia do plano nativo usam os leitores
  Rust e o mesmo rastreador da lista, para o painel e a linha elegerem o mesmo plano.
  A decoração e o parser Python foram retirados. Evidência em
  [plataforma.md](#plan-progress).
- **Etiqueta do grupo mora no grupo, fora do `GroupRecord`.** Texto de até 12 caracteres e cor de
  `tags::COLORS` (chave, nunca valor), nos sidecars dos membros e, entre máquinas, em `groups/<gid>.tag` da
  dona. O app grava por `PUT /api/sessions/{name}/pair/tag`, que chega à dona por `PUT /api/groups/{gid}/tag`;
  a linha leva `pair_tag`. Máquina antiga: a participante nova pede o registro com `?with=tag`, o push
  reenvia sem `tag` só ao 422 `erro_corpo_invalido`, e a dona antiga (404) vira "atualize a máquina dona".
  Na fusão fica a etiqueta do grupo que sobrevive. [Contrato](#etiqueta-do-grupo-30112026).
- **Os grupos são só do Rust; o Python não tem lógica de grupo.** Sidecars, fusão, contrato,
  texto do protocolo e a varredura de membro morto (ausência por tempo, lista sem fatos não varre)
  moram em `groups/`. O Python só lê o arquivo de grupo; não há ponte de grupos. Sem pastas de grupo,
  as rotas respondem 503 `erro_grupo_indisponivel` (`detalhe: groups_bridge_off`). Motivo em
  [plataforma.md](#grupos-o-rust-grava).
- **Grupo entre máquinas do dono: uma dona, um `gid`, fila em disco.** Parear com
  `servidor::sessao` junta as máquinas do `peers.json` num grupo só; a máquina dona guarda o
  registro (`.hangar-pair/groups/<gid>.json`) e o contrato, e entrada, saída, troca de nome, aviso
  e contrato passam por ela. Saída e troca de nome vão por `groups/outbox.json` e esperam a
  máquina voltar; aviso de grupo não espera (`pulados`). Rede, 503 `groups_need_rust_server`,
  409 `busy`, 429, 401 e 408 tentam de novo; outro 4xx com código é recusa. Membro de fora só
  alcança a máquina do par; par 1:1 antigo vira grupo sozinho. Sem rede sob o lock de grupo.
  Evidência em [plataforma.md](#grupo-entre-máquinas-do-dono-uma-dona-um-gid-e-fila-em-disco-20102026).
- **Sessão filha ligada: a sessão aberta por outra nasce filha dela por padrão (ou pelo `pair` de uma sessão já aberta), vínculo no arquivo de grupo da filha.**
  `link` é tri-estado: omitido, liga quando há `creator` e a ligação cabe, e senão abre solta, sem
  `link_error` (convidado, `bench_env`, criadora ou nome de outra máquina, criadora em grupo `orq` ou
  conduzindo orquestração viva, grupo da criadora visto por alguém de fora, conferido só nesta máquina,
  grupos ilegíveis; falha do `pair` volta em `avisos`); `false` nunca liga; `true` é o estrito; nenhum
  dos dois combina com `resume`. A filha que leu a linha de filha e ficou sem a ligação, ou com ela
  incerta (padrão ou `true`), recebe pela fila dela o recado de mandar a resposta final ao pai por
  `hangar-send`. Abertura do servidor com criadora que tem retorno próprio (conserto de aviso)
  e o corpo encaminhado a outra máquina vão com `link: false`. Só o dono liga
  (`erro_link_convidado`), a criadora é desta máquina (`erro_link_remoto`), nunca em grupo `orq`. A
  filha pode abrir noutra máquina (`servidor::nome`, `machine`): a ligação é feita daqui, e o vínculo
  vai pela federação (`GroupRecord.links`, `linked_by = "<id A>::pai"` no sidecar da filha lá). O
  vínculo vale só com o pai entre os `peers`; o pai sair o apaga, pela fila do grupo quando é de outra
  máquina. Ligar não injeta protocolo de grupo, nem no `SessionStart`: a filha desta máquina recebe uma
  linha curta no começo do `initial_prompt` (sem ele, nada); a já aberta, no `initial_prompt` do `pair`, que a rota entrega depois de ligar, com a mesma regra por provedor. Ligar sessão já aberta (`pair` com `link` e `adopt`) vale só nesta máquina e recusa, sob o lock do grupo, filha de outro pai (`erro_link_ja_tem_pai`) e ancestral de quem chama (`erro_link_ciclo`); dela só volta turno marcado pelo pai (`adopted` em `link-returns.json`; sem a marca gravada, a ligação é desfeita), nunca o primeiro turno nem resposta de antes da ligação. `link` sem `adopt` segue sendo a ligação da abertura (`session_open::link_child`): a rota é só do dono, e as travas protegem quem liga pelo `pair` e pelo `hangar-send`, não são fronteira de segurança. `interrupt` (MCP) só alcança filha ligada
  a quem chama; a de outra máquina, por `POST /api/sessions/{name}/linked-interrupt`, que confere
  `linked_parent` lá. `child_status` e `child_answer` (MCP) só alcançam filha ligada desta máquina. A
  resposta final de turno pedido pelo pai volta sozinha como `[de: <filha>]` (de outra máquina,
  `[de: <id B>::filha]`, pela rede, com a mesma fila de 2 h; só Claude e Codex), por uma assinatura
  interna da lista que não conta como app aberto. A resposta final usa "Na conversa" tanto no
  pai local quanto no remoto, para entrar no turno sem interrompê-lo. Se o pai não puder
  recebê-la no turno, a entrada fica na fila. Avisos de resposta descartada seguem na fila. **Com o pai esperando o dono
  (opções em letras ou pedido do `notify_owner`), nada da filha entra:** resposta, aviso, pergunta, recado e aviso de grupo
  ficam em `~/.hangar/child-holds.json` na máquina do pai, na ordem, e entram na conversa quando o dono responde ou dispensa
  ([motivo](#recado-de-filha-espera-o-dono-responder-22122026)). A pergunta
  (`AskUserQuestion`) da filha desta máquina chega ao pai uma vez por `interaction_id` e é respondida
  por `child_answer` (sem a tool no catálogo, por `hangar-send --responder`, que chama a mesma função pela rota
  `POST /api/sessions/{name}/child-answer` do roteador do MCP); a mesma chamada avisada de novo com outro ID
  diz que é a pergunta de antes; menu e permissão só avisam. Respondida pelo dono na filha, o pai sabe pela chamada
  (`tool_use_id`), com o resultado dela no transcript: a pergunta de repasse dele com `metadata.source`
  `hangar-child:<chamada>` é respondida pelo servidor quando a rota aceita texto livre (sem terminal ou pelo
  plugin); múltipla escolha pelas teclas do terminal, ou sem a marca, recebe um recado. Parar (botão e tool `interrupt`) para só a sessão,
  nunca as filhas. Fechar o pai com filhas abertas pergunta antes se fecha também as filhas; fechar só
  o pai, pelo dono e com a morte confirmada, interrompe as filhas (pelo convidado, não) e as mantém
  abertas; toda saída do grupo grava `orphaned_from` nelas. Pai com filha ligada noutra máquina não
  adormece. Os clientes calculam a linha "N subagentes" da lista. Motivo em
  [plataforma.md](#sessão-filha-ligada-a-quem-a-abriu) e
  [plataforma.md](#filhas-ligadas-pergunta-ao-pai-parar-só-na-sessão-e-pai-que-fecha-27112026).
- **Recado que não pede ação não acorda a sessão** (`groups/notice_hold.rs`). São avisos: o `[grupo: …]` em que cada trecho
  conta algo já feito, sem pedido, pergunta nem falha; o `send` com `notice: true` (`hangar-send --notice`, cabeçalho `x-hangar-notice` entre máquinas); e o retorno automático da
  filha que não é a resposta final, por repetir o resultado que ela mandou à mãe há menos de 2 min ou por ela dizer que espera algo
  que termina sozinho (build, testes, revisão) **e** ter comando ou tarefa rodando, conferido no processo ou no motor. Na dúvida,
  acorda. Ficam em `~/.hangar/child-holds.json`, aparecem na conversa na hora (nota da fila de id `notice-…`) e vão no fim da
  próxima mensagem que entrar, com a hora, num bloco que só o modelo vê (`hangar_core::handoff::notices_block`). Turno aberto por
  outro caminho os recebe no meio (Claude e Codex). **Ninguém espera para sempre: com 15 min do mais antigo, saem todos num turno
  só** (`[painel: avisos guardados]`), salvo se a sessão espera o dono: aí saem depois que ele responder. Continuam acordando na
  hora: `[de: …]` sem a marca, resposta final da filha, retorno ou marco de grupo que termina em pergunta, conta falha ou diz que
  travou, `[painel: …]`, `[de fora: …]` e tudo em grupo `orq`. Sem conseguir guardar ou mostrar, entrega na hora. Evidência em
  [plataforma.md](#aviso-que-não-pede-ação-não-acorda-a-sessão-25122026).
- **Mãe que ficou à espera com tudo parado recebe um `[painel: espera]`** (`groups/idle_parent.rs`, só com a "Nova coordenação"), uma
  vez por parada: em 5 min quando disse `[coord-interno]`, ou em 30 min quando espera algo de fora (revisão, build) ou não pôs a marca.
  Pergunta ou opção ao dono não é espera. Quem diz que nada roda é o processo ou o motor. **Resposta final da filha encoberta por um
  turno interno volta do mesmo jeito** (`link_return::covered`). Evidência em
  [plataforma.md](#espera-que-ninguém-acordava-25122026).
- **Subagente em outra sessão é uma filha ligada com a marca `subagent`, e não entra em lista de sessões do nativo nem do
  Expo.** `subagent` no `POST /api/sessions` (`new_session`, `--como-subagente`) exige a ligação (`link: true`; com `false`,
  400 `erro_subagente_sem_link`) e fica na máquina da criadora. A marca mora em `~/.hangar/link-subagents.json`, vai na
  linha da sessão só enquanto ela tem pai (órfã volta à lista) e segue renomeação e fechamento. Renomeado, a linha leva
  `opened_as`, o nome da abertura, que é o da chamada na conversa do pai. Quem a abre é a linha dela na
  conversa do pai; fora da lista, é sessão completa.
  [Motivo](#modelo-chamado-na-frase-vira-subagente-23122026).

### Rede, Connect e convidados

- **Registro de peer nunca grava um endereço loopback, e endereço torto tem frase própria.**
  `127.0.0.1` gravado no outro lado aponta para ele mesmo: a volta bate nele, volta com o nome
  dele e o par falha PARECENDO registrado. Loopback → o endereço sai de `/api/alcance` do dono.
  `estranho` (atendeu OUTRA máquina) é tipo próprio antes do `parcial` e abre a correção; e
  "sem identificador" separa token recusado, máquina fora do ar e nome vazio — este último com
  campo no detalhe de qualquer servidor com token aqui.
- **Servidor que não responde sai da lista de sessões e volta a ser procurado automaticamente**:
  espera de 2 s, 5 s, 30 s e depois 1 min, mantendo esse teto; prazo maior gravado por versão antiga
  vale no máximo 1 min. Só o `Retry-After` do próprio servidor (429) estica mais, até 30 min. A primeira queda NUNCA espera 30 s: backend reiniciando volta em segundos. O servidor
  ativo e o que serve a página nunca recebem prazo: tentam em 1, 2, 4, 8, 16 e 30 s.
  Prazo e contagem são persistidos para sobreviver à recarga.
  Só uma resposta confirma a recuperação; expirar o prazo apenas permite nova tentativa.
  Erro HTTP e cancelamento da página não são queda de rede. Reconectar permite tentar antes.
  Quem respondeu nas últimas 24 h para em 30 s (2 s, 5 s, 30 s…) e é tentado na hora quando o app
  abre ou volta a ficar visível: a queda dele é a suspensão do aparelho, não a máquina. No Expo, a volta
  ao app tenta na hora todos os que não estão parados, sem zerar a contagem, e a máquina que volta de uma
  queda de rede chama na hora as outras que esperavam. Com três falhas seguidas, servidor inativo não abre
  SSE após erro de rede. O diário também recua por destino sem rede, até 30 min. Com outro servidor
  respondendo, esse inativo fica parado (`parkServer`): nada automático sai do aparelho para ele. Só uma
  resposta, abrir o servidor, Reconectar ou uma máquina ligada dizer por `/api/peers/check` (10 s depois da
  volta ao app e a cada 1 min) que ele voltou o liberam.
  No Expo, enquanto alguma máquina com rota do Connect caiu sem resposta HTTP e está esperando (ou
  parada), o app em primeiro plano com a conta do Connect guardada mantém UM stream em
  `GET /v1/machines/events` do serviço, com o token da conta: o aviso `online` com o host dela
  tenta de novo na hora; sem aviso, segue a espera. Nada de consulta periódica: sem conta no
  aparelho não há aviso, e o stream fecha quando ninguém mais espera ou o app sai da frente. Erro
  reabre em 5 s, 10 s, 30 s e depois 60 s (é a VPS, não a máquina); 401 só reabre com outra conta.
  Uma queda curta do Connect não leva a 1 min de "parado", e o PC desligado não é tentado mais por isso.
  Todos falhando é o túnel do aparelho, e ninguém para.
  Falha com o app em segundo plano não conta (nem marca nem grava prazo): tenta a cada 30 s
  fixos e reconecta todos na volta.
  O aviso vermelho "offline" no topo da lista só aparece nos 30 s após a primeira falha da queda
  (`OFFLINE_NOTICE_MS`) e some enquanto a máquina continua fora; o início da queda tem registro
  gravado próprio, fora do prazo de tentativas (`startOutage`/`endOutage`), e só uma lista boa o encerra.
- **Nos aplicativos, um item que não se lê sai sozinho e diz qual é; o resto segue.** Lista de máquinas do
  aparelho (`connection.json` no desktop, cofre do Expo): a ilegível fica fora da tela com o nome e o campo
  no aviso, nunca o valor, e volta inteira ao arquivo em toda gravação, porque o token dela só existe ali; só
  sai quando a pessoa adiciona de novo a mesma máquina e ela responde: entrada criada pelo app no mesmo endereço,
  adição que falhou e convite não a tiram. Arquivo que não abriu por inteiro nunca é regravado: a
  gravação recusa e a leitura se repete (2 s crescendo até 1 min).
  Na sessão, só o campo ilegível se perde e a linha fica como problema; evento da conversa e mensagem do
  Assistente viram um aviso no lugar deles, e o cursor passa por eles. Em tela que soma leituras (Contas,
  conta da sessão, tarefa agendada, Integrações, Git), a que falhou vira aviso com o motivo e não esconde nem
  trava as outras. Continua tudo ou nada: assinatura, aprovação, credencial do próprio item e a gravação do arquivo.
- **Rede local, depois Connect, depois o endereço salvo: `baseUrl` é identidade, a rota é `baseOf(s)`.**
  Toda URL de chamada a um servidor sai por `baseOf` (ou `getBaseUrl` do `ApiEnv`); `s.baseUrl` cru
  ignora a rota calado. O token só vai ao endereço local e ao Connect depois da prova HMAC
  (`/api/peers/prova`). Com Connect e endereço salvo fora da rede local (IP privado ou de enlace), o
  salvo e o Tailscale aprendido são reserva: só começam quando a primeira prova do Connect falha ou
  depois de 2 s sem resposta dela (`CONNECT_HEAD_START_MS`, `CONNECT_HEAD_START` no nativo); Connect
  provado antes disso deixa o salvo sem pedido nenhum, e a rede local nova é lida no identificador do
  próprio Connect. Sem Connect, o local só vence se provar antes de o principal responder (IP
  local via VPN é mais lento). No nativo, o que o Connect recusa ou atende só como aparelho (bilhete de
  página, pareamento, peers, Connect) sai pelo endereço salvo que respondeu (`route::owner_route`); com a rota no
  Connect e o salvo ainda não perguntado, ele é perguntado na hora, uma vez por decisão (`route::reach_owner`). Entre servidores a
  ordem é a mesma, menos o pedido que pode levar senha (`send_secret`), que começa pelo endereço salvo.
  No Expo, a procura do Tailscale de máquina sem `remote` espera 30 s, 1, 2, 5, 10 e 30 min a cada "não achei"
  seguido (`discoverRemoteRoute`); `esquecerRota` (queda da conexão, volta ao app) traz a espera de volta a 30 s.
  Prova do Connect sem resposta (rede ou prazo de 4 s) é repetida uma vez, 1 s depois, antes de a decisão
  desistir: o celular voltando do fundo perde a primeira com a rede ainda acordando (`routeWaitMs`).
  Connect que liga vira rota sem reiniciar: com o `stage` em `ready` (conferido de fora), a lista manda o
  evento `connect` (`{"host"}` em `/api/sessions/events`, ao abrir e a cada mudança, `null` quando cai) e
  cada máquina do `peers.json` recebe `POST /api/peers/connect-linked`, que refaz a rota do Connect só
  de quem avisou, sem o intervalo de 10 min. Nativo e Expo trocam a senha do dono pela credencial de
  aparelho, esquecem a rota e reconectam; a rede local provada segue vencendo. O host do evento nunca
  sai de `status().host`, gravado antes do túnel.
  [Motivo](#rede-local-antes-do-tailscale-baseurl-é-identidade-a-rota-é-baseof).
- **Configuração compartilhada leva o conteúdo, e o destino resolve caminho e programa.**
  A API, a aplicação e o pós-aplicar são do Rust (`config_sync/`), incluindo espelhos de skills,
  hooks e o agendamento da integração Codex; não há rota nem executor Python de reserva.
  Caminho vira marcador `⟦HOME⟧`/`⟦CLAUDE⟧`/`⟦CODEX⟧`/`⟦HANGAR⟧` (nunca `{HOME}`); quem envia vence;
  hooks e skills do Hangar, MCP `hangar`, credenciais e o login do `.claude.json` são sempre do
  destino. Regras e motivo em [plataforma.md](#configuração-compartilhada-leva-o-conteúdo-o-destino-resolve-caminho-e-programa).
- **Compartilhar sessão: só a porta do convidado (8766, por Funnel 8443 ou pelo site
  `<máquina>--guest.<conta>.hangar.dev.br` do Connect) vai à internet, ela é do Rust e recusa o
  token do dono.** Convites, chaves, porteiro e Funnel moram em `crates/hangar-server/src/share/`;
  Rust fora = 8766 fechada, sem reserva Python. `ShareState::public_guest_url` escolhe o endereço e
  não liga nada (a página e o resgate não têm token); `open_guest_url` abre a entrada e é só de rota
  do dono. Connect vale ligado e sem Tailscale confirmado (`tailscale` não instalado ou sem login), nunca por falha de um instante; com os dois fica o Funnel. O proxy do túnel e o site
  do Caddy nascem no primeiro convite (`guest_published` em `connect.json`) e ficam: cada host gasta
  um certificado do limite semanal de todo o `hangar.dev.br`. O proxy entra na sessão viva do túnel
  (`set_sites`, sem login novo) e só o Caddy volta, uma vez, em tarefa própria, porque quem pediu
  pelo Connect perde a conexão ali. O site só entra no Caddyfile
  com a 8766 aberta por este servidor, senão o Caddy entregaria a internet a quem segura a porta;
  a porta abrindo depois volta só o Caddy. O que o Python
  ainda atende recebe o convidado já decidido em `x-hangar-guest` assinado. Confiança = usuário
  do sistema do dono. No servidor de convite, 410 e 401 são "encerrado" (nunca apagar o servidor
  nem abrir login); 502, 503 e conexão recusada são tentar de novo. Motivo em
  [plataforma.md](#compartilhar-sessão-a-porta-do-convidado-é-a-única-na-internet).
- **Link de convite pela internet só aparece conferido de fora.** A criação (Rust) espera o nome no
  DNS público e a página do Funnel ou do Connect igual à de `127.0.0.1:8766`; não abriu, revoga e responde 409
  `share_reach_failed` com a etapa. Os apps não chamam mais `/api/share/reachability`. Evidência em [plataforma.md](#link-de-convite-só-aparece-conferido-de-fora).
- **Par externo: o token de entrada é a raiz `Share` de `kind: "pair"`, o de saída mora
  em `external_pairs.json`; os dois arquivos são só do Rust.** A pessoa da empresa mora no registro do
  convite (`shares.json`, campo `person`) e sai com ele
  ([contrato](#pessoa-da-empresa-no-par-e-no-convite-07122026)). O Python pede por
  `/__hangar_server/share` (fechar, renomear, trocar de modo). Só endereço `https://*.ts.net:8443` ou
  `https://<máquina>--guest.<conta>.hangar.dev.br`, sem porta (`<máquina>.<conta>` é a porta do dono e
  recebe recusa, porque o link de par leva o token desta máquina); quem assina o recado é o token
  (`[de fora: alias::sessao]`), nunca o texto; só 410 desfaz o par; nome de sessão de fora é
  `[A-Za-z0-9._-]{1,64}`; chamada à outra máquina nunca segue redirect. Um token de convidado cobre
  várias sessões da mesma máquina. Cada lado escolhe o nível que DÁ (`full`/`view`), guardado como
  filho por sessão do grupo sob a raiz (`Kind::Share` = completo, `Kind::Pair` = ver e recado),
  nunca variante nova de `Kind`; resposta sem `level` = Hangar antigo = `view`. Toda entrada em
  grupo dá `view`; `full` só pela rota do dono `pair-access`, chamada pelos clientes (nunca por
  `hangar-send`/MCP). A âncora sair ou morrer desfaz o par; grupo `orq` recusa membro de fora;
  aviso de grupo atravessa o par com um salto só. Sessão de fora aparece dentro do grupo, nunca em
  seção própria. Motivo em
  [plataforma.md](#par-externo-sessões-de-pessoas-diferentes).
- **Hangar Connect entra por `127.0.0.1:8768`, que é do Rust, e nada que chega por ela é local.**
  O porteiro (`crates/hangar-server/src/connect/`) nega por padrão, recusa a senha do dono ali e só
  deixa passar o aparelho com credencial própria, aprovada na máquina; nunca decidir "local" por
  cabeçalho. O túnel em Rust (`hangar-connect/src/tunnel/`, o protocolo do `frpc` 0.71.0 falando com o
  mesmo `frps` da VPS, sem programa à parte), a supervisão do Caddy, a configuração e os aparelhos
  moram em `crates/hangar-connect`; mudar a versão do `frps` pede refazer a prova
  `tests/frps_interop.rs`. A ligação mostra o passo em `stage` (`GET /api/connect` e `/api/status`), e
  `POST /api/connect/retry` refaz a subida sem apagar ligação nem certificado. O Python não tem porta
  nem rota do Connect. Cookie de login só autoriza
  `GET`/`HEAD` e, em https, só o `__Host-cp_token`: máquinas do Connect dividem o mesmo site.
  Evidência em
  [plataforma.md](#hangar-connect-a-entrada-é-do-rust-e-cada-aparelho-tem-credencial-própria-07112026)
  e [túnel em Rust](#túnel-do-connect-em-rust-no-lugar-do-frpc-10122026).
- **Primeiro acesso é pelo Connect, para o dono e para o convidado, sem endereço.** O cliente manda só
  o nome ao serviço (`/v1/lookup`); a senha do convidado vai só à máquina dele. Contas de convidado moram
  em `~/.hangar/guest-accounts.json` (crate `hangar-guest-accounts`, rotas `/api/guest-accounts` do
  dono), fora da configuração compartilhada; o login delas não depende da Sincronização e faz uma
  derivação só em todo caminho. Nome de convidado tem `.` ou `@`. Aparelho é liberado uma vez para a
  conta toda. `sync-vault.json` e `/api/sync/guests` ficam como estão. Evidência em
  [plataforma.md](#entrar-pelo-connect-e-convidados-pelo-connect-22112026).
- **Empresa no Hangar Connect: visibilidade mínima e entrega sobre a porta `8766`.** O diretório
  mostra só pessoas (`account`, `display_name`, `role`, `online`/`offline`), nunca máquinas nem
  sessões antes do convite. A foto vai junto (`avatar_url`/`avatar_version`); a miniatura sai por
  `GET /api/orgs/{slug}/members/{account}/avatar`, só para quem é da mesma empresa; o perfil só traz
  `avatar_version` quando o Connect aceita foto, e sem ele os clientes não oferecem enviar. Rotas `/api/orgs*` e `/api/sessions/{name}/org-*` ficam em
  `crates/hangar-server/src/orgs/mod.rs` sob `owner_only` (fora da `8766`); regras puras em
  `crates/hangar-org`. Agentes (`org_members` / `org_pair_request`, `--empresa` / `--pedir-par`)
  são bloqueados em sessão compartilhada (`shared_guard::ORGS`), só podem pedir par em nível `view`
  (`403 erro_org_agente_so_view`) e nunca aceitam convites; o aceite é manual no desktop nativo e
  no mobile. Evidência em
  [plataforma.md](#empresa-no-hangar-connect-05122026).
- **Prévia de porta pelo Connect: `127.0.0.1:8769` é um listener próprio (`hangar-connect/src/preview.rs`),
  fora de `hangar_auth`.** O link de uso único abre uma página com botão, e só o `POST` dela o gasta
  e vira cookie `__Host-` por 303, com sessão de 8 h. O projeto nunca vê credencial do Hangar e guarda
  os cookies dele, mas não grava cookie do Hangar, `Domain` nem `Clear-Site-Data`. O destino é o
  `127.0.0.1:<port>` gravado na criação, conferido a cada pedido contra as portas do próprio Hangar, e
  redirecionamento do projeto nunca é seguido. O site nasce na primeira prévia (`preview_published`),
  conferido de fora, e aponta sempre para a 8769; como o do convidado, só entra no Caddyfile com a
  porta aberta por este servidor. `SameSite` não separa as máquinas do Connect: `Origin` de fora é
  recusada, e `Sec-Fetch-Site` de fora também, salvo abrir o site numa aba. Script de service worker é
  recusado. A prévia pelo Tailscale é do crate `hangar-port-preview`, sem caminho Python. Evidência em
  [plataforma.md](#prévia-de-porta-pelo-connect-a-8769-é-um-listener-próprio-fora-de-hangar_auth-07112026).
- **Portas da sessão saem na linha do dono; túnel, navegador emprestado e parar servidor só com token.**
  `ports` vem de `list/ports.rs` (escopo, descendência, atalhos, `CP_SESSION_KEY` herdada; agente, cano, app-server e DevTools fora; convidado nunca).
  `/api/port-tunnel` (só loopback, nunca porta do Hangar, código no `x-hangar-tunnel`), `/api/browser-host` e `ports/{port}/stop`
  (nunca processo protegido, pid conferido pelo início) ficam em `public_routes`, sem cookie. Encaminhar escuta só em `127.0.0.1` e nunca
  na própria máquina (sonda). No Linux a página remota e o agente usam o SOCKS do servidor (agente: tudo por ele, rede daqui recusada);
  celular abre na WebView com túnel. O navegador do app serve só as máquinas do dono, sem pergunta.
  [Motivo](#portas-da-sessão-túnel-e-navegador-emprestado-23112026).
- **Cookie do OpenCode, webhook de deploy e prévia Tailscale são do Rust.** Os crates
  `hangar-opencode-cookie`, `hangar-deploy` e `hangar-port-preview` atendem os caminhos inteiros;
  o cookie invalida a cota em processo e a prévia só altera o slot 10000. Não há rotas ou pontes
  Python dessas responsabilidades. Contrato em
  [plataforma.md](#cookie-deploy-e-prévia-tailscale-no-rust-11112026).
- **Motores, login de convidados e peers são do Rust.** Catálogo, CLIProxy, espelhos e instalação
  ficam em `engines/`, `harness_setup/` e `codex_setup/`; identidade, permissões, raízes e lista do
  convidado em `login_guests/`; configuração, descoberta e canal dos peers em `machine_peers/`.
  `guests.json` ilegível conserva a última leitura válida. A administração usa criar, alterar e
  excluir convidados e `/api/me`; não existe `GET /api/guests`. Não há ponte Python dessas rotas.
  A inicialização anuncia saúde antes dos passos demorados, mas bloqueia ações e adoção até
  concluir a preparação. Evidência em [plataforma.md](#motores-convidados-e-peers-no-rust).
- **O navegador remoto da sessão é do Rust (`remote_browser/`).** As rotas
  `/api/sessions/{name}/navegador` e `/api/sessions/{name}/nav-remoto` não têm motor Python:
  CDP, entrada, layout e descoberta são do Rust; o Python não tem essas rotas.
  Não há callback HTTP de autenticação nem volta Rust → Python → Rust. Contrato e provas em
  [plataforma.md](#navegador-remoto-e-contador-compartilhado-de-autenticação-28102026).

### Contas, cotas, motores e Jev

- **Cota tem cache em disco e respeita 429**: restart do backend não relê todas as contas, e
  fonte que levou 429 espera 10 min antes de insistir.
- **Conta Claude que ninguém escolheu vai para a de mais folga por hora até o reset semanal.** Uma ordem só, o crate
  `hangar-quota-priority` (servidor e nativo; o core TS repete em `cotaResumo.ts`), para a sugestão da nova conversa, a abertura sem conta (omitida ou
  herdada) e a troca ao bater o limite; a conta escolhida, a retomada e a desligada da troca automática ficam de fora, e a
  sessão da bancada (`bench_env`) para no limite sem troca.
  [Decisão](#conta-claude-não-escolhida-vai-para-a-de-mais-folga-por-hora-até-o-reset-05122026).
- **A ordem de contas do dono vence a escolha automática, por agente (Claude, Codex, Antigravity).** Vale na abertura sem
  conta escolhida, inclusive a das sessões abertas por agentes, na sugestão da nova conversa e na troca ao bater o limite. Conta sem lugar
  segue a escolha automática; a de 95% ou mais cede a vez; a pedida pelo nome vence a ordem; a desligada da troca automática nunca é destino,
  nem na abertura do Codex. Mora em arquivo próprio, fora do `limit-switch.json`, e muda por
  `/api/accounts/order` ou pela tool `account_order` do MCP. As telas mandam `config_dir: "default"` quando a pessoa escolhe a conta padrão do Antigravity e a ordem abriria outra.
  [Decisão](#ordem-de-contas-escolhida-pelo-dono-23122026).
- **Os modelos de cada conta saem de uma rota só, `GET /api/agent-models`, que responde da memória.** Atende o `@` do campo e o
  `accounts` do MCP com `model`. O que falta ou venceu é lido por trás, uma leitura por conta e três ao mesmo tempo;
  `wait_ms` (teto de 10 s) espera a primeira. Falha conserva a última lista e vai em `failed`. Agente novo entra em
  `agent_models.rs::sources`; os motores do CLIProxy ficam de fora. [Motivo](#modelo-chamado-na-frase-vira-subagente-23122026).
- **Conta Claude Pro só entra na escolha automática quando nenhuma outra está abaixo de 95%, salvo com lugar na ordem do dono.** O plano sai do
  `subscriptionType` da credencial (ou do `organizationRateLimitTier` do `.claude.json`), no campo `plano` de `/api/cotas`, e vale na mesma ordem
  (`claude_row_priority`) e também nas tarefas de fundo: resumos da memória, sonho, `claude -p` e Assistente.
  Pedida pelo nome, ou sendo a única conta, a Pro segue valendo.
  [Medição](#conta-pro-fora-da-escolha-automática-16122026).
- **O laço renova o login do Claude só na margem em que o CLI troca o token, e conta que precisa de login
  fica sem leitura automática até a credencial mudar ou um Atualizar.** Só token vencido em disco a estaciona.
  [Medição](accounts-uploads-rust.md#renovação-do-claude-só-na-margem-do-cli-02122026).
- **Login Claude que vence em até 12 h aparece numa faixa por servidor, no nativo e no Expo.** O servidor
  relê a credencial das contas no máximo uma vez por minuto e publica o evento `login_expiring`
  (`{accounts:[{label, expires_at}]}`, só na lista do dono, `list/login_expiring.rs`); a faixa leva à tela
  de Contas e some quando o login é refeito. O login apagado pelo CLI na recusa conta como vencido na hora da
  regravação, e o vencido há mais de 24 h sai (conta largada). No macOS a credencial mora no Keychain: lá a faixa
  não aparece. [Motivo](#login-recusado-não-troca-de-agente-15122026).
- **Redefinição guardada do Codex só vale com a janela de 7 dias em 100%.** O backend relê a cota
  antes de consumir, usa UUID idempotente por tentativa e força nova leitura após resultado definitivo.
- **Uma configuração do Jev para navegador, orquestração, voz, Computer Use e escolha de envio.** `jev_api_key`,
  `jev_endpoint` e `jev_model` no `runtime_config`; no ambiente `TYPESAFE_API_KEY`, `JEV_ENDPOINT`
  e `JEV_MODEL`, já resolvidos. Não existe chave do Jev só para o Computer Use. A regra do destino
  (chave `sk-or-` ou endereço do OpenRouter) tem cinco cópias que mudam juntas: `destination` em
  `crates/hangar-core/src/llm_url.rs`, `jev::destination` em
  `desktop-native/src/app/server_config.rs`, `destinoDoJev` em `shell/jev_objetivo.cjs` (só o CLI
  fora de sessão), `jev_destination` de `runtime/codex_launch.rs` (ambiente do Codex que o Rust
  lança) e `destination` em `crates/hangar-orq/src/cli/jev.rs` (triagem do `orq notify` e integração
  vermelha do `orq advance`). Precedência única: runtime-config acima do ambiente. O modelo auxiliar (texto e
  imagem) também é um só, `jev_aux_*`, lido pelo navegador e pelo Computer Use; com
  `jev_aux_mode=session` (ou vazio sem auxiliar gravado) nenhum dos dois o chama e a dúvida volta à sessão que chamou o
  Jev; no hangar-preview, a API que recusa por crédito ou chave (400 a 403) também devolve a dúvida e o texto cai no comando local. O hangar-preview
  manda o print ao Jev só quando a decisão sem ele sai fraca (o `confere`, só na faixa de dúvida); o
  Computer Use manda em todo passo; o print vai ao provedor do Jev sem exceção. Pelo OpenRouter a
  imagem só vale como parte `image_url` no `state` (o `assets` da Typesafe é ignorado calado); o
  formato segue o `tipo` do `destinoDoJev` e, no `hangar-computer-control`, o
  `url.contains("openrouter.ai")` de `crates/hcc-laco/src/jev.rs`, cópia que muda junto com a regra
  do destino. Evidência em
  [plataforma.md](#uma-configuração-do-jev-para-os-quatro-usos) e
  [plataforma.md](#jev-vê-o-print-21102026).
- **O modelo auxiliar do Jev passa pelo proxy do servidor, que soma os tokens por chave.** Sessões
  (`jev_pairs`) e o MCP do Computer Use (`jev_env`) recebem o endereço `/api/jev/aux/proxy` e uma senha
  derivada do token do servidor (`hangar-jev-aux-usage`), nunca o endereço nem a chave do provedor; sem
  como chegar ao proxy, a dúvida volta à sessão. A página do Computer Use mostra o auxiliar gravado
  (`jev_shown`). `GET /api/jev/aux/uso` (só o dono) devolve a soma do `usage` da chave atual, com
  `entrada` = `prompt_tokens` cru; trocar a chave zera. `LLM_*` que aponta para o proxy nunca é lido
  como auxiliar antigo. [Decisão](#modelo-auxiliar-pelo-proxy-do-servidor-07122026).
- **CLIProxyAPI é instalado e configurado pelo Hangar (`hangar-cliproxy-setup`), sem a pessoa
  digitar chave.** Serviço próprio (`hangar-cliproxy`); proxy que já existe é `external` e só tem o
  config completado, com cópia, nunca reinstalado. Ele só passa ao Hangar a pedido da pessoa
  ("Deixar o Hangar cuidar"), com o mesmo config e as mesmas contas: o serviço de fora é desligado,
  nunca desinstalado, e volta se a versão do Hangar não responder. Atualiza só pelo botão,
  confirmando com sessão viva no proxy. Conta logada só no proxy entra no seletor como `cliproxy:cpa-…`.
  **Usar esta conta** vincula o próprio motor à identidade ChatGPT escolhida; motor vinculado não aceita
  outra conta nem cai no rodízio. A sessão grava o vínculo, e a cota vem da assinatura consultada pelo proxy,
  sem exigir login Codex. Motor antigo sem vínculo só é vinculado pelo editor, nunca pelo nome.
  O motor do assistente grava `fast`; ausente vale disponível, e a sessão nasce sem Fast. Ultra Fast
  só com conta fixa Pro/Pro Max e a regra do cabeçalho `X-Hangar-Speed` no config (proxy v8+). Evidência em
  [plataforma.md](#cliproxyapi-instalado-e-configurado-pelo-hangar-19112026).

### Ditado, voz e leitura

- **TTS, narração, tradução de pensamento/descrições e sugestão de tarefa do grupo são do Rust.**
  `speech/` lê a configuração viva diretamente, preserva o cache de áudio e atende as rotas sem
  bridge ou motor Python. A voz ao vivo também não conserva transporte privado para o Connect do
  Python. A configuração geral mantém seus campos e escritor compartilhado; a capacidade
  de tradução é calculada no Rust. Contrato e capturas em
  [plataforma.md](#leitura-narração-e-traduções-no-rust-29102026).
- **Ditado: a transcrição não é o problema, o que vem depois é.** Vocabulário vai para a Whisper
  (consertar depois é impossível por construção); regra de prompt só funciona com exemplo de
  entrada e saída; raciocínio no modelo de limpeza piora e não é calibragem. Quem manda no estilo
  é a pill que a pessoa leu antes de falar, não a config.
- **Transcrição, organização do texto e leitura são capacidades separadas.** A tela não leva nome
  de provedor no rótulo da transcrição; endpoint próprio de áudio nunca compartilha sua chave com
  o LLM padrão, e controles de voz só aparecem dentro do provedor que os oferece.
- **Organização do ditado nasce desligada e pertence ao Rust.** None conserva o STT; harness usa
  conta e modelo de organização próprios da conversa de destino; API externa usa sua chave própria.
  Falha conserva o cru e mostra a causa, sem reserva Python ou troca de conta/modelo. Referência das
  três últimas mensagens é opt-in e congelada por tentativa. O executor mínimo não leva ferramentas,
  plugins, skills, hooks, MCP nem instruções globais ou do projeto; Claude usa `--safe-mode` com
  a autenticação original da conta de destino, inclusive a assinatura OAuth. O SDK Claude acrescenta
  metadados de ambiente e identificação da conta; a captura não contém literalmente só o texto do Hangar.
  Contrato e prova em [plataforma.md](#organização-opcional-do-ditado-no-rust).
- **No ditado em pedaços, organização que falha entrega o cru que o aparelho já tem.** Rede, HTTP, prazo ou resposta
  sem texto no `/api/ditado/relimpar`: o app não volta ao arquivo inteiro; mostra a causa, marca a versão Cru e deixa os
  estilos para tentar de novo. Voltam ao arquivo inteiro só o pedaço que falhou, o cru vazio e, com a organização
  ligada, o estilo desconhecido, este conferido antes de esperar os pedaços. No celular, o pedaço único que já era a gravação
  inteira e volta sem texto falha direto, sem subir e transcrever de novo. O resto vale no celular e no desktop. [Medição](#organização-que-falha-no-ditado-em-pedaços-26122026).
- **Com a organização ligada, o texto cru entra no campo na hora e o organizado o troca no lugar.** Vale no celular e no
  desktop, no ditado em pedaços com estilo conhecido. No desktop, o campo de uma pergunta e a mensagem da fila em edição
  esperam o organizado, porque não guardam trecho para trocar. A troca é a mesma do menu de versão: só com o trecho daquele
  ditado intacto. Trecho editado fica como está, sem aviso, e o organizado só se aplica pelo menu depois de desfeita a edição. O que foi digitado fora do trecho e
  o cursor ficam no lugar, e o microfone já aceita outro ditado. O Enviar espera o organizado, salvo com o trecho editado, e a contagem do
  envio automático só começa depois dele. Resposta atrasada acha o ditado pelo id: não muda texto que já saiu nem o ditado
  seguinte. Fora da tela, no desktop o rascunho guardado recebe o cru e depois o organizado; no celular quem os recebe é o
  ditado guardado, que entra na volta à tela ou, com o rascunho mudado, fica em "Recuperar". WAV PCM sem nenhum corte e de até 60 s
  conta como um pedaço só: no celular sempre, no desktop só quando o cru entra antes (organização ligada, estilo conhecido e
  fora do campo de pergunta). Mais longo sem corte, e o AAC do Android, seguem com o arquivo inteiro. Conversa nova, Assistente e
  pedido da Bancada, no celular, usam os mesmos pedaços sem sessão, mas recebem só o texto organizado.
  [Medição](#texto-cru-do-ditado-antes-do-organizado-26122026).
- **Transcrição é do Rust; Enviar encerra o ditado.** Configuração local aponta para executável e
  modelo instalados pelo usuário na máquina do servidor selecionado. O Hangar inicia e encerra
  o whisper.cpp em loopback, sem instalar componentes. Texto, imagem, arquivo e ditado passam
  pela mesma parada, esperando transcrição e organização antes de enviar. Ditado sem sessão,
  reorganização, catálogo e status/teste de provedores são atendidos só pelo Rust: as portas do
  Python não os repassam e não há motor STT de reserva. Contrato e evidência em
  [plataforma.md](#transcrição-no-rust-e-envio-encerra-o-ditado).
- **O limite da gravação muda durante a fala e nunca joga áudio fora.** A escolha (5, 10, 15, 20 ou 30 min, só o que
  ainda não passou) vale na hora e é salva em `dictation_max_minutes`; recusada pelo servidor, volta ao valor de antes com
  aviso, salvo se a gravação já o passou. No celular o gravador nativo leva sempre 30 min, porque o sistema suspende os
  timers do JS, e o limite escolhido é conferido no JS, também ao voltar para a frente. Bater no limite para, transcreve
  tudo e, na conversa, oferece Continuar. Conversa nova, Assistente e pedido da Bancada param no limite e transcrevem sem esse
  aviso. Conta como limite o tempo do gravador, que para junto com o microfone, nunca o relógio.
  [Motivo](#limite-e-áudios-do-ditado-26122026).
- **Cada ditado guarda o seu trecho do campo, e só sai do texto o que veio da fala.** O que entra por teclado, colar,
  menção ou comando dentro do trecho é da pessoa e fica. A conta dos trechos mora em `packages/core/src/dictationSegments.ts`
  e se repete no desktop, presas pelos casos de `dictationSegments.fixtures.json`: mudou uma, mude a outra e os casos.
  Trecho que não se localiza com certeza (rascunho antigo, texto trocado por fora) só deixa tirar o áudio. Trocar a versão
  mexe só no trecho daquele ditado e recusa quando ele foi editado.
  [Motivo](#limite-e-áudios-do-ditado-26122026).
- **Ditado em pedaços: o áudio inteiro só sobe pela rede depois do texto.** A subida começa quando pedaços e
  organização terminam, ou na hora em que os pedaços falham e o arquivo inteiro assume. A cópia do celular fica
  até a subida acabar. O Enviar não espera a subida: a mensagem não leva a gravação. No desktop, sessão desta
  máquina grava direto no disco, junto com os pedaços.
  [Medição](#áudio-inteiro-do-ditado-só-depois-do-texto-26122026).
- **No celular, o áudio falado nunca se perde.** O WAV é registrado ao abrir o microfone, e toda fala antes da cópia e da rede. O arquivo
  só sai do disco com o texto gravado em disco, com o envio que o leva aceito ou apagado pela pessoa, com Desfazer; nada sai por
  idade. A gravação nova que falha repete uma vez sozinha, salvo sem resposta da rede. Falhando de novo, vira anexo da mensagem na
  conversa (também a fala de antes de um `/clear`), na conversa nova e no pedido da Bancada, com um pedido curto para o agente
  transcrever; no Assistente, que só entrega imagem ao modelo, fica guardado. Gravação sem fala não repete nem vai sozinha: fica na
  linha, com o aviso, até a pessoa apagar ou repetir. Chave nova que guarde endereço de arquivo entra em `relocateStoredFiles`, e
  rascunho por nome de sessão entra em `moveDrafts`. A tela mostra uma linha com o que acontece com o áudio, sem erro; o código da
  falha vai ao diário, nunca a resposta nem a fala. [Medição](#o-áudio-falado-no-celular-não-se-perde-26122026).
- **WAV PCM acima de 20 MiB vai em partes ao serviço compatível com OpenAI.** O corte cai no trecho mais silencioso perto
  do ponto ideal, as partes vão uma por vez dentro do mesmo prazo do serviço e o texto volta na ordem. Parte em que ninguém
  falou não é enviada. Parte com voz que falha, ou volta sem texto, falha o pedido com a causa: texto com buraco nunca sai
  como completo. ElevenLabs, Whisper local e áudio que não é WAV PCM de 16 bits vão inteiros.
  [Medição](#ditado-longo-em-partes-26122026).
- **Áudio recusado por formato é convertido para WAV e reenviado uma vez.** Vale para qualquer serviço de nuvem que responda 400 ou
  415 a um áudio que não é WAV, no mesmo prazo do serviço e sem lista de modelos no código. WAV recusado não repete. Convertido e
  transcrito, o servidor lembra endereço, modelo e extensão, só em memória, e nos próximos converte antes do primeiro pedido; se
  essa conversão falha, vai o original. Sem FFmpeg, ou com a conversão falhando, o erro diz que o formato parece não servir ao
  modelo e o que fazer; o corpo da resposta do serviço nunca vai à tela. [Medição](#formato-de-áudio-que-o-modelo-recusa-26122026).
- **O modelo da transcrição sai da lista do próprio serviço, com o tempo medido neste servidor.** `transcription/models.rs` atende
  `/api/transcription/models` (só o dono) para o primeiro serviço da fila. Preço só de modelo do OpenRouter cuja página diz
  "/second": a API não diz a unidade, e o que está fora de `PRICED_PER_SECOND` fica sem preço. A medida chama o serviço direto,
  fora da fila, para a falha de um modelo não pôr o serviço em espera de cota. Lista e medidas ficam em
  `~/.hangar/transcription-models.json` pelo endereço do serviço, nunca pela chave. A lista guardada vale 6 h; serviço sem lista é
  perguntado a cada leitura. A troca leva o serviço que a tela mostrava, e outro na frente da fila é 409, sem gravar. No serviço único, mudar de
  provedor troca o modelo pelo padrão do novo. [Medição](#modelos-da-transcrição-e-chave-conferida-26122026).
- **Chave de OpenRouter, OpenAI, Groq e ElevenLabs é conferida no provedor antes de gravar.** Só o 401 recusa
  (`api_key_rejected`), salvo o de chave restrita sem a permissão consultada. Sem rede ou com outro status, grava. O pedido
  sai antes da trava de escrita e só quando o segredo muda. [Medição](#modelos-da-transcrição-e-chave-conferida-26122026).

### Conteúdo da conversa

- **A sessão sabe de onde o dono escreveu, sem marca na conversa.** O envio da pessoa leva
  `X-Hangar-Client` (`desktop`, `ios`, `android`, `pwa`; sem ele, o user-agent do app do celular), e o
  `/input` do dono grava a origem em `~/.hangar/origem-mensagens.json` (`hangar_agent_hooks::origin`)
  ANTES da entrega; cada registro vale para uma mensagem só (o gancho o consome, entrega que falha o
  tira). O `nav-hook` põe uma linha só no contexto do agente: celular, desktop desta ou de
  outra máquina (com o nome do computador, que o desktop manda em `X-Hangar-Machine`); recado de sessão diz onde o dono falou por último. O texto da mensagem nunca ganha
  prefixo. O aparelho da última mensagem de cada sessão fica em `~/.hangar/origem-ultima.json`, que
  não se consome: as ferramentas o leem no meio do turno (`origin::last_device`, uma hora).
  `html_render` com `url` local: o desktop de outra máquina abre pela porta repassada, o celular
  abre pelo túnel de portas quando a porta está na lista da sessão (senão avisa), e a tool diz à sessão quando o dono está no celular;
  `browser_open` avisa que ele não vê o navegador. Com o navegador da sessão no app de outra máquina, o
  `browser_open` (e o `goto`, também pelo `hangar-preview`) abre o rascunho do `html_render` por uma porta local só dele
  (`draft_port`), que o túnel de portas alcança, e recusa com o motivo a porta do servidor e o IP de rede. O celular mostra os arquivos do
  `SendUserFile` e as imagens citadas numa pergunta; a rota `/file` também aceita o caminho
  citado na pergunta ainda aberta. O recado de pergunta de filha leva os caminhos que ela
  citou. Evidência em [plataforma.md](#origem-da-mensagem-do-dono-14122026).
- **Arquivo citado na conversa é LEGÍVEL e EDITÁVEL; a citação é o consentimento.** Fora da raiz
  da sessão a política de caminho é a citação no transcript verificado, não a raiz — e é a mesma
  para o `GET` e para o `POST` de `/file/text`. Leitura e escrita usam o núcleo Rust:
  digest da leitura, tmp+rename, `.git` fora por componente do realpath. Citação transferida
  exige snapshot, digest e fronteira verificados. Escrita nova fora da raiz entra por aqui,
  nunca afrouxando o `/files/write`.
- **HTML servido como arquivo executa isolado e sem o token na URL do documento interno.**
  Arquivos citados e uploads usam `file_response`; SVG/XML mantêm o MIME com scripts bloqueados.
  O Expo não abre esse quadro: baixa o original (`download=1`, token só no cabeçalho) e o mostra sem endereço, pelo
  `HtmlDocument`. Arquivo que pinta com `var(--foreground)` sem defini-la recebe o tema do app; o resto fica como foi
  desenhado, sobre branco. O filtro do `DocumentWebView` só deixa abrir outro app logo depois de um toque.
- **Citação, elemento, sessão e modelo escolhidos vão no texto da mensagem, como blocos `<hangar-ref>`.** O transcript
  é a única fonte. Menção de sessão e de modelo acompanha a mensagem só com o nome dela ainda na frase. Três leitores seguem os mesmos casos (`packages/core/src/contextRefs.fixtures.json`):
  `packages/core`, `desktop-native/src/context_refs.rs` e `plugins/hangar`; formato novo muda os três e
  os casos no mesmo commit. Evidência em
  [plataforma.md](#citação-e-elemento-no-texto-da-mensagem-15102026).
- **Mermaid é desenhado pelo `hangar-server` (`POST /api/mermaid`), em PNG, num Chromium sem rede**,
  com a biblioteca embutida no binário; os clientes só exibem a imagem. Evidência em
  [plataforma.md](#mermaid-desenhado-no-servidor-15102026).
- **Vídeo subido com `media=later` responde ao gravar; quadros e fala saem por `upload-media?id=`, que espera.**
  A espera acha a mídia só pelo `media_id` (nunca pela sessão), uma tarefa de mídia por vez, registro só
  em memória; 404 faz o cliente seguir só com o vídeo; o teto do cliente conta só o tempo sem resposta.
  Sem o parâmetro a resposta é a de sempre. Motivo em
  [plataforma.md](#vídeo-do-celular-upload-responde-ao-gravar-quadros-e-fala-por-pedido-que-espera-17112026).
- **Busca, Perguntar e Arquivo são do Rust, com um índice de todos os agentes e contas.** A passada
  é por evento de arquivo; palavra inteira vem antes de pedaço (`whole`); o id do trecho é o do
  histórico. Evidência em
  [plataforma.md](#busca-perguntar-e-arquivo-no-rust-01112026).
- **Texto gigante de ferramenta sai cortado para os aparelhos; o evento de dentro fica inteiro.** O `/history`, as
  mensagens do `/events`, o histórico do Arquivo e o detalhe do subagente passam por `hangar_transcript::wire`: cada
  texto de `tool_input` e de `result` acima de `WIRE_TEXT_MAX` vai só com o começo e o aviso do corte, e o `patch`
  acima de `WIRE_PATCH_MAX` perde o fim das linhas longas, nunca uma linha. A ferramenta ao vivo (`ferramenta`) sai só
  com o rabo de cada texto, em `live_tool_text`, para todos os agentes. `text` nunca é cortado: os clientes casam a
  mensagem enviada pelo texto. O corte fica na saída, nunca no parser: transferência, busca e memória leem a conversa
  inteira. Rota nova que mande `ChatEvent` a aparelho passa por ali. A leitura do chat (a que pede as notas) já corta na
  linha crua o texto acima de `GIANT_TEXT` (`shrink_line`), com o mesmo resultado do corte na saída.
  [Medição](#conteúdo-gigante-cortado-na-saída-25122026).
- **Página antiga do `/history` é lida do fim para trás, em janelas que crescem (`read_page`).** Ela só sai da leitura
  parcial quando é, comprovadamente, a mesma do histórico inteiro: todos os itens mais novos que a maior hora das linhas não
  lidas (`newest_before`), nenhum trecho de ferramentas começado antes, nenhum resultado sem a chamada, nem nota ou boletim
  que dependa do começo de um turno não lido. Sem a prova a janela dobra, até a conversa inteira, e **só o pedaço novo é
  lido**: o já lido fica guardado e só é remontado quando o anterior muda algo nele (linha regravada pelo `--resume` ou
  nota do Claude com terminal). Página do app é pequena: cada item pode resumir dezenas de ferramentas. Pi, omp, Kimi,
  Antigravity e conversa vinda de outro agente continuam lidas inteiras. [Medição](#página-antiga-lida-do-fim-para-trás-25122026).
- **O subagente do Claude é lido de onde a leitura parou, e o resultado tem de ser o da leitura do zero.** O resumo e o
  detalhe guardam por arquivo a posição (`Cursor` em `subagents/read.rs`) e só avançam em linha terminada. Continuar exige
  a prova de que o arquivo apenas cresceu; sem ela, recomeça. O que vem de fora do transcript (`.meta.json`, data do
  arquivo, nome de outra sessão) não entra no que fica guardado. [Medição](#subagente-lido-de-onde-parou-26122026).
- **Página da conversa mora no Rust e some com a sessão.** `html_render` publica dentro do processo
  do Rust (`pages::routes::publish_value`); lê o dono, convidado não vê. Link e URL do rascunho nunca
  levam token ao transcript; o documento da página nunca tem `allow-same-origin` nem token na URL
  (casca `blob:`; no nativo, contexto de navegador próprio).
  Limpeza só pela varredura contra a lista; conjunto incerto não apaga nada. A fonte exibida,
  copiada ou salva vem do servidor, sem o que ele injetou; link da página e do chat passam pela
  mesma `links::open_link`. Ao conectar, o aparelho recebe de novo só as páginas que ainda não têm
  cartão no transcript (o id procurado a partir do tamanho do arquivo na publicação). Evidência em
  [plataforma.md](#página-da-conversa-mora-no-rust-e-some-com-a-sessão).
- **Prints de antes e depois da tela são do Rust (`hangar-visual` e `visual.rs`), pelo navegador da sessão.**
  O antes sai na primeira edição do turno (plugin do Claude, `tool.call` de Edit, Write, MultiEdit e
  NotebookEdit) só com página local aberta; sempre ligado, sem interruptor geral, e só o da conversa (no
  Contexto) desliga. O depois sai no `classic.Stop`, recarrega, volta à rolagem, congela animações por CSS e
  compara. Nada abre sozinho: o resultado é o cartão no fim do turno e o item no Contexto. A diferença volta
  ao agente como bloqueio do Stop, no máximo 3 vezes por turno; os outros agentes usam a tool
  `visual_check`. A diferença é calculada e guardada no servidor (`diff.png`), refeita só quando as
  máscaras mudam; os clientes só exibem. [Decisão](#prints-de-antes-e-depois-da-tela-05122026).
- **Junto dos prints vai a cópia em HTML da página (`assets/snapshot.js`), sem script, sem `on*` e sem
  senha.** A comparação em HTML (`GET .../visual/{id}/compare`) embute as duas cópias em iframes
  `sandbox="allow-same-origin"` sem `allow-scripts`; o único script é o da casca, com nonce. Abre para o
  dono ou com o bilhete `visual:<id>` do `nav` (10 min, só aquele par), em aba nova do navegador da sessão.
  O que mudou sai da árvore (`html_diff.rs`), não do texto. Página do próprio Hangar (`/api/sessions/...`)
  nunca é a tela em edição. O `after` da tool repete contra o mesmo antes (par de id novo); o antes do dono
  (`POST .../visual/mark`, `source: "owner"`) sobrevive ao turno do agente. [Decisão](#comparação-em-html-11122026).
- **Ação de memória abre como cartão de leitura, e o resultado diz o projeto.** No celular, a folha de
  toda ferramenta mostra o resultado já lido (nota, saída, relatório, links, JSON organizado), com o cru
  em "Bruto"; no desktop, as quatro ferramentas de memória abrem um cartão no lugar de "Entrada" e
  "Resultado". O resultado de `memory_save` e `memory_read` de nota de projeto traz
  `project: {id, label}`, o mesmo id de `/api/memory/places`: o cliente não adivinha o projeto pela
  pasta da sessão (worktree e subpasta caem no projeto da raiz do git). Leitura do resultado uma vez,
  na preparação, nunca no desenho. [Decisão](#cartão-de-leitura-das-ferramentas-17122026).

### Diagnóstico, telemetria, avisos e segredos

- **Aviso da CLI do Claude ignorado mora no servidor da máquina** (`/api/notice-ignores`,
  `~/.hangar/notice-ignores.json`, crate `hangar-notice-ignores`) e chega aos clientes pelo evento
  `notice_ignores` da lista do dono. A chave é o `notice_meta.key` do evento; aviso sem chave é
  bloqueio real e nunca ganha "Ignorar". Cliente ligado a várias máquinas guarda uma lista por
  máquina. Regra e chaves em [harnesses.md](harnesses.md#regras-vigentes).
- **Logs pertencem ao Hangar, não à conta.** Use `log_paths.base()`; diário exportável registra
  etapas, códigos e origem da falha. Texto de conversa, credenciais e saídas brutas ficam fora
  dele. O shell Electron também escreve lá (`privado/shell.log`): lançado pelo `.desktop`, o
  console dele vai pro `/dev/null`. Detalhes e compatibilidade em [plataforma.md](#diário-de-uso-causa-e-contexto-no-arquivo-exportado).
- **Reportar problema: o servidor monta o pacote e o envia ao worker `hangar-relatorio`.** Rota só
  do dono no Rust (`diag_report/`); dos logs privados só saem campos conhecidos (o log do Python, só
  contagem), e o `scrub` passa em cada parte do texto, antes de qualquer corte, e em cada linha do diário anexo. O diário vai
  completo, compactado, num segundo envio que o worker grava sem abrir. Motivo e invariante em
  [plataforma.md](#reportar-problema-o-pacote-de-diagnóstico-vai-ao-dono-27102026).
  Exceção única ao "só contagem": quando um reinício não volta (atualização, a volta dela ou
  reinício avulso) ou um passo de máquina da atualização falha, o executor grava como `update: saída`, com `scrub`, tudo o que explica a falha:
  tempo de cada etapa, cada mudança na resposta da saúde, a saída da versão nova reduzida
  (`startup_output::lines`: traceback, lançador, uvicorn e aviso/erro inteiros; INFO só nível e
  logger) e o retrato do fim do prazo (lançador, pacote, processos do Hangar, tarefa ou unit, porta).
  Atualização que falha manda o relatório sozinha apenas com o consentimento
  da máquina (`~/.hangar/auto-report.json`, perguntado uma vez pelos clientes; sem resposta, nada
  sai); o resultado mora em `.hangar-update/relatorio.json`, fora do `estado.json`. Contrato em
  [plataforma.md](#relatório-automático-quando-a-atualização-falha-30102026).
- **Telemetria anônima é do Rust: crate `hangar-telemetry`, ligado pelo servidor em
  `telemetry_routes.rs` e `telemetry_hooks.rs`.** Um aceite só, o do escopo 3 no
  `PUT /api/telemetry`, cobre a opção B e o retrato diário de preferências do servidor e dos apps
  (`POST /api/telemetry`, lista fechada de `events::SETTINGS`); servidor que anuncia só o escopo 2
  segue com o aviso de preferências. Máquina sem resposta coleta pelo padrão (aceite `by_default`; o
  `GET` diz `notice` até o primeiro sim, e os apps mostram uma vez o cartão informativo); a recusa
  gravada e os desligamentos do ambiente vencem. Um aceite anterior não liga B, e `consent: false` em qualquer
  versão revoga e apaga também as filas das versões anteriores. Fila e marcas de B são próprias
  (`telemetry-v3`); o booleano legado permanece desligado no aceite de B. Só sai ação comprovada do
  dono e situação de saúde da máquina, com campos de listas fechadas e descrições fixas, e as linhas de
  aviso e erro do log do servidor limpas na máquina (`telemetry_scrub.rs`, até 100 por dia); nunca log
  bruto nem diário bruto. Em `message_sent`, o aceite de cada destino conta uma vez. Só operações
  comprovadamente do dono podem informar `sent_by`, inclusive as automações dele e os recados
  entre agentes. O cabeçalho de origem não concede permissão. O terminal descarta ecos e entradas
  sem prova de novidade. A época de coleta é conferida a cada POST. `HANGAR_TELEMETRY=0`,
  `DO_NOT_TRACK=1` e CI vencem. O "Não enviar" do dono manda uma única vez por máquina o aviso
  anônimo `POST /v1/declined` (só tipo, versão, sistema e canal; marca `refusal_reported`), nunca com
  desligamento do ambiente nem por convidado. Retratos de hora em hora e final do dia UTC usam o mesmo
  `batch_id`; teto de 2 MiB no JSON, 413 não remove o lote. O uso da memória pelos agentes sai só como retrato
  diário (`memory_use`): uma linha por provedor, ação, resultado e camada, com a faixa do total do dia e contagem 1.
  Evento ou valor novo entra em `events.rs` e em
  [`docs/telemetria.md`](../telemetria.md) no mesmo commit. Motivo em
  [plataforma.md](#telemetria-anônima-só-o-dono-lista-fechada-envio-diário-26112026).
- **Aviso na tela só para ação que falhou ou bloqueio real.** Falha de acompanhamento, dado velho
  ou condição que some sozinha vai ao diário de uso e ao log, nunca a faixa, anel ou linha. A
  classificação é uma só, `problem_gate::diagnostic`; os dois portões de saída (`gate_problem` da
  conversa em `side.rs`, `gate_problems` da lista em `list/bridge.rs`) tiram o código de
  diagnóstico do que publicam e o registram (`rust.problem_hidden`), e ele continua no estado
  interno. No produtor, código de tela vence diagnóstico. Nenhum cliente desenha estado
  "reconectando". `list_error` continua emitido; o cliente só o desenha com a lista vazia.
  Código novo de diagnóstico entra em `DIAGNOSTIC` de `problem_gate.rs`. Critério e tabela em
  [plataforma.md](#aviso-na-tela-só-para-ação-que-falhou-ou-bloqueio-real-20102026).
- **Chaveiro trancado é do Rust (`keyring.rs`): estado no evento `keyring` da lista do dono,
  senha só pelo `POST /api/keyring/unlock`.** O estado junta o `login` e o alias `default`, sem
  consulta periódica (a escuta lê nos sinais do daemon e em poucas releituras limitadas); com o
  `login` aberto o servidor pede o `default` sozinho, e só o desbloqueio com senha reinicia o
  daemon preso. Só o token do dono, nunca repassado ao Python; a
  senha vai pelo socket de controle do gnome-keyring, nunca por `gnome-keyring-daemon --unlock`
  (com daemon de pé ele sobe outro e não abre nada), linha de comando, log ou disco. Os três
  clientes mostram o aviso por servidor. Evidência em
  [plataforma.md](#chaveiro-trancado-no-boot-o-rust-detecta-e-o-dono-destranca-de-outra-máquina-26102026).
- **Cofre de senhas: um só, na máquina dona, chave no chaveiro dela; o valor nunca entra em
  transcript, evento, diário nem log.** As outras máquinas pedem pelos peers. Senha **pedir
  sempre** só sai com aprovação do dono num cartão; **liberada** sai direto. O agente usa por
  login preenchido no navegador da sessão, comando com variável de ambiente e saída apagada, ou
  arquivo 0600 de vida curta. O `guard-tmux` recusa ler esse arquivo (Claude: `Bash|PowerShell|Read|Grep` e mais;
  Kimi: `Bash`; Codex ainda não). Convidado não vê nem aprova. A aprovação não é barreira contra um
  agente decidido: ele alcança o chaveiro. Decisão e limites em
  [plataforma.md](#cofre-de-senhas-uma-máquina-dona-chave-no-chaveiro-uso-aprovado-por-senha-30102026).
- **Chave secreta nunca vai no argv do `new-session`.** O escopo leva `--description`, e o
  `ProcessMux::run` passa `*_API_KEY`/`*_TOKEN`/`*_SECRET` por um arquivo 0600 que o pane lê e
  apaga: o systemd grava a linha de comando do escopo no journal. Evidência em
  [plataforma.md](#chave-secreta-do-pane-fora-da-linha-de-comando-26102026).
- **Tela de Status: um retrato do Rust, produtor só com assinante (a tela ou o ícone), motivo da parada
  gravado na parada.** `GET /api/status` e o SSE `/api/status/events` (só do dono) entregam o
  `StatusSnapshot` de `hangar-api`; bloco sem fonte vem ausente; quem não mostra a tela pede `?light=1`.
  O número do ícone conta só problema sério de agora (`exits_crash` e máquina remota fora nunca), somado o das outras
  máquinas. O retrato de outra máquina vem pelo `GET /api/status/peer/{id}` do servidor local (o cliente não sabe qual servidor
  dele é cada máquina), puxado só com o ícone ativo: 10 s com o popover aberto, 25 s fechado (abaixo dos 30 s em que o produtor de lá para), 5 s na
  tela; o repasse espera até 25 s pelo primeiro retrato de lá e recusa o retrato que se diz desta máquina. O reinício recebe a intenção
  (`Restarter::restart(RestartIntent)`, `restart_service` do motor git), e quem de fato derruba o
  servidor grava a marca antes (`update/stop_intent.rs`). Com o servidor parado ou travado, o nativo age pelo crate folha `hangar-local-server`, que guarda as
  primitivas do `current` e a `UpdateLock`; nenhuma dessas ações ganha rota. O reinício dali chama o mesmo
  executor (`hangar-server update --restart`), nunca o gerenciador direto, fora do macOS. O ponto na linha
  "Status" segue só o servidor. No Linux o disco da máquina vem do `statvfs` na casa e na pasta
  temporária, nunca da lista de montagens (mount FUSE parado trava a parada do servidor). [Decisão](#tela-de-status-17112026).
- **Pasta `hangar-auth-*` só sai com o marcador `state.alive` velho e sem trava, ou, sem marcador,
  com o `state.json` parado há 7 dias.** Cada `SharedLimiter` aberto segura a trava compartilhada no
  marcador; a subida do Rust apaga as órfãs (`hangar_auth::sweep_orphans`, Linux, macOS e Windows). A
  pasta sem marcador é do backend Python, que não sobe mais. Evidência em
  [plataforma.md](#pastas-órfãs-do-contador-de-autenticação-10112026) e
  [pastas antigas](#pastas-hangar-auth--sem-marcador-saem-17122026).

### Integrações e recursos à parte

- **O Ardia instala uma versão fixada e conferida, nunca a "mais nova".** `PINNED_VERSION` e o SHA-256
  de cada pacote ficam em `crates/hangar-server/src/ardia/install.rs`; a troca de versão é um PR depois de
  testar a instalação. O workflow `ardia-release.yml` falha quando sai versão nova e diz se o pacote ainda
  tem o formato esperado. [Motivo](#ardia-instala-uma-versão-fixada-21122026).
- **A atualização automática do Ardia é opção do Beta, só no Linux, e liga junto com o Ardia.** Dá para desligá-la à parte; ligar o Ardia
  de novo volta a marcá-la. Instalado pelo
  Hangar, vai até `PINNED_VERSION`; instalado pelo pacman, segue o repositório `ardia` com `pacman -U <endereço>`,
  nunca `pacman -Sy`, com `sudo -n`, que nunca pede senha. Só roda sem janela do Ardia aberta.
  [Motivo](#ardia-atualizado-pelo-hangar-21122026).
- **O nome antigo (`claude-pocket`) só existe em ponte de compatibilidade.** Escreva com o nome
  novo; nunca leia o antigo em código novo. O que resta é migração, e ela nunca funde duas pastas.
- **Worktrees mescladas usam a origem e a base publicada.** Base explícita vence; sem ela,
  referência nomeada de criação no reflog, com fallback para a branch principal. Base local usa
  seu upstream ou o único remoto correspondente. Worktree sem branch compara com a branch
  principal do remoto (`origin/HEAD`; sem `origin`, a do único remoto que a publica); sem ela, não
  há base.
  Ambiguidade e falha de leitura impedem marcar
  mesclada; upstream apagado nunca comprova merge. Pontas iguais continuam protegidas. Evidência
  e limites em [plataforma.md](#worktrees-mescladas-usam-a-origem-e-a-base-publicada).
- **Worktree registrada com pasta existente sem `.git` é residual.** A identidade vem da
  administração do repositório principal; apagar exige confirmação de todos os arquivos
  remanescentes e preserva a branch. Nunca entra na limpeza automática. Registro só sai depois
  da pasta, e interrupção admite retomada. Evidência em
  [plataforma.md](#recuperação-manual-de-worktrees-residuais).
  Descoberta global incompleta avisa sobre repositórios ainda não encontrados; não bloqueia a
  limpeza de worktrees conhecidas, cuja identidade, arquivos, locks e uso são reconferidos.
- **No servidor, o item que não se lê sai sozinho, com nome e motivo, e volta intacto a toda gravação.**
  Integração sem forma válida no `config.json` aparece na lista como erro (`transport.kind=unreadable`), não
  roda e só dá para apagar; segredo ilegível só para a integração ligada que depende dele. Credencial
  quebrada do CLIProxy tira só a conta dela, e o motivo vai ao motor (`cliproxy_warning`); a que é link não é
  usada, mas o prefixo dela conta como ocupado. No limite semanal, um login do Codex que não se lê tira só a pasta
  dele, desta ou de outra máquina, e ela vem em `contas_fora` com `login_ilegivel`; as outras contas seguem na
  soma, e essa entrada é o que diz que as do ChatGPT podem estar sem o uso dela. O relatório por renovação de uma
  conta do ChatGPT recusa nesse caso, em vez de sair a menos sem avisar. Máquina que a frota já viu desligada tem 3 s de prazo. Ao abrir na conta Claude do Hangar, o atalho, o `settings.json` ou a memória que não
  sincronizou vira aviso da sessão e a passada seguinte tenta de novo; `settings.json` principal quebrado não
  é copiado para a conta. Arquivo que não abriu por inteiro nunca é regravado: o da Central recusa a gravação e
  se relê a cada pedido, sem reinício. A fila de envios, o resultado das cópias, a lista das outras máquinas e o
  "Usar daqui" (`integrations/*.json`) guardam crua a entrada que não se lê; com a fila inteira ilegível, a cópia
  responde falha com o motivo em vez de "na fila", e com o "Usar daqui" ilegível nenhuma integração de outra
  máquina é usada. Seguem tudo ou nada: o JSON inteiro quebrado do `config.json` das
  integrações, a criação de conta, as travas e o prazo da reconciliação, e a escolha do modo de permissão com o
  settings da conta ilegível. [Motivo](#no-servidor-um-item-ilegível-sai-sozinho-22122026).
- **MCP `hangar` (`/mcp`) é do Rust (`crates/hangar-server/src/mcp/`); identidade do chamador vai no
  cabeçalho e o servidor resolve.** Assinatura da voz vence chave, chave vence pane, pane vence
  nome, pane ambíguo não resolve, nada resolvido é erro (nunca `cli`). O bearer do dono é conferido
  antes do servidor MCP e nunca entra no ambiente do pane: Claude via `headersHelper`, Codex via
  `http_headers`. Tool mapeia 1:1 numa rota que já existe, chamada dentro do processo; o CLI continua
  como fallback e resolve identidade sozinho. O Python não tem rota `/mcp`. Exceção: o `/mcp/assistant/`
  é um MCP à parte, só da rodada do Assistente: entra pelo token da rodada, não tem CLI de reserva e as
  ferramentas `assistant_*` gravam pelo `hangar-assistant`, não por rota; as do Hangar que ela recebe passam
  pelas mesmas tools do `/mcp/`, chamadas como o Assistente.
  Outra exceção: o `/mcp/call/` é a identidade limitada da ligação do número de agente (`agent_call/mcp.rs`,
  conferência em `hangar_mcp_stdio::call`). Só de loopback e só com o token da ligação aberta, que nasce no `start`
  (Gemini) ou no `grant_line` (Codex, sem `agy`) e cai no `stop` ou no `release_line`; as duas vozes chegam a ele pela
  mesma ponte `hangar-server mcp-stdio --call`, com o arquivo do token. O bearer do dono e o da rodada não valem ali, e o da ligação não vale no `/mcp/` nem no
  `/mcp/assistant/`. A ligação com o dono segue ao `/mcp/assistant/` com o token da rodada dela, que nunca sai do
  servidor, e alcança só `OWNER_TOOLS` (leitura, mais `assistant_propose_action` e `assistant_suggest_task`, que viram
  cartão; `scheduled_tasks` só com `action=list`), sem `owner_request` no pedido nem no esquema listado: na
  ligação, toda ação vira cartão. O recado vai a um MCP sem ferramentas. Lote com uma ferramenta de fora volta recusado inteiro, e o
  fim da ligação corta o pedido em voo.
  [Motivo](harnesses.md#ligação-do-número-de-agente-áudio-pelo-servidor-e-dois-fornecedores-20122026).
- **As instruções do MCP `hangar` são um índice por gatilho, com teto de 3.500 caracteres com tudo ligado.**
  `hangar_help(topic)` na primeira linha, uma linha de "quando usar" por recurso e as assinaturas no fim,
  para o corte do cliente levar assinatura, nunca gatilho. Detalhe e regra longa vão para um tópico do
  `hangar_help`; toda tool do catálogo tem gatilho no índice ou tópico (teste em `mcp/mod.rs`). O bloco
  Sessões-irmãs do `CLAUDE.md` fica só com o protocolo e a tabela tool ↔ `hangar-send`. Medição em
  [plataforma.md](#instruções-do-mcp-viram-índice-por-gatilho-17122026).
- **Plugins do Claude são do Rust (`hangar-plugins`), pela CLI oficial na pasta principal.** Vale
  para todas as contas da máquina: ligar e remover gravam no `~/.claude/settings.json` (remover
  grava `false`, porque o espelho não apaga nas contas), e toda subida de processo Claude em conta
  do Hangar reconcilia a conta antes. Uma mudança por servidor, numa tarefa que sobrevive ao
  cliente; argumento da CLI sempre validado e depois de `--`. Evidência em
  [plataforma.md](#plugins-do-claude-na-tela-a-cli-oficial-na-pasta-principal-09112026).
- **O que uma atualização trouxe é gravado pelo servidor NOVO, na subida, e cada aparelho vê uma
  vez.** `update_arrived` compara a versão em uso com a última vista (`~/.hangar/update-news.json`,
  crate `hangar-update-news`) e grava as novidades novas; nunca o executor da atualização, que roda o
  binário antigo. Nativo e Expo leem `GET /api/update/arrived?device=<id>` na abertura, na troca de
  versão e no fim do "Atualizar?", e marcam visto ao abrir o modal; não há lista local. Aparelho novo
  recebe só o que chegou nas últimas 24 h. Servidor sem a rota (404) não mostra nada. Evidência em
  [plataforma.md](#novidades-da-atualização-automática-gravadas-pelo-servidor-novo-10112026).
- **Conectores de trabalho (Help, Jira, Linear) são processos externos sob o host `hangar-connectors`.**
  O host só conhece manifesto, transporte JSON-RPC por linha e o contrato de cada capacidade
  (`work_tracking/v1`, só leitura); nada de fornecedor entra no core nem no servidor. Processo sob
  demanda, uma vida por conector, encerrada por ociosidade, desligamento ou remoção, com a árvore
  inteira; o filho não herda as chaves de `PRIVATE_ENV_KEYS`. Rotas `/api/connectors*` só do dono,
  nunca repassadas; credencial do fornecedor é do conector, nunca do manifesto. Guia em
  [`docs/connectors/`](../connectors/README.md); evidência em
  [plataforma.md](#conectores-de-trabalho-host-rust-e-processo-externo-por-capacidade-12112026).
- **Revisão do trabalho (`work_review/v1`) é capacidade do conector, e o Hangar relê; o conector não avisa.**
  Mora numa aba própria do painel (Revisão), que só existe com revisão. Releitura ao abrir a aba, no fim do turno pelas linhas da lista (vigia só assinado com conector
  da capacidade ligado), depois do envio e a cada tool `mission` desta máquina; uma chamada em voo por
  conector. Ticket pelo vínculo (`link::resolve`), senão pela branch. Rotas e evento `work_reviews` só
  do dono; falha em segundo plano vai ao diário. Evidência em
  [plataforma.md](#revisão-do-trabalho-work_reviewv1-capacidade-do-conector-releitura-no-fim-do-turno-18112026).
- **Mission Control (`hangar-mission`) guarda etapa, vínculo, portão e evidências; o ticket é do
  conector, e nada volta ao sistema de origem.** A sessão ligada informa etapa e anexa evidências pela
  tool `mission` (rota `/api/mission/report`); etapa com portão só é passada com a aprovação do dono,
  e voltar desfaz as aprovações daí em diante. Guia em [`docs/mission/`](../mission/README.md).
- **Etiqueta de máquina e conta mora no servidor da máquina** (`/api/tags`, `~/.hangar/tags.json`,
  Rust) e chega aos clientes pelo evento `tags` da lista do dono, já resolvida por `conta` da linha.
  A `conta` da linha e o `id` de `/api/credenciais` saem de `accounts::catalog::resolved`; não crie
  outra canonização de caminho de conta. Cor e ícone são chave, nunca valor de cor. Evidência em
  [plataforma.md](#etiquetas-de-máquina-e-conta-moram-no-servidor-da-máquina-28102026).
- **A busca automática pelo primeiro pedido é local por padrão.** O envio de termos
  depende de uma escolha própria, junto da busca por significado, que vale para todos os projetos.
  O pedido pode ter várias linhas e até 64 KB (maior, fica sem busca): os termos saem dos primeiros 1024 bytes. Segredo ou
  texto injetado em qualquer ponto recusa o pedido inteiro; endereço, atribuição, código longo e valor com
  rótulo de credencial saem da busca. O pedido com comando, caminho, código ou algum desses pedaços busca só na
  máquina: ao provedor vai apenas prosa.
  [Critérios e proteção](#consulta-automática-da-memória-13122026).
- **A memória privada se replica sozinha entre as máquinas do dono.** Cada máquina da frota
  liga todos os projetos e as camadas Pessoal e Conhecimento, sem cartão nem aprovação. Edições
  concorrentes terminam na mesma versão nas duas máquinas, com a outra no histórico. As escolhas
  da memória vão junto; a pasta fica em cada máquina. Só o destinatário confirma a gravação. Uma nota
  ou um vínculo com defeito fica de fora sozinho e é tentado de novo; o texto local que só existe no
  arquivo é guardado ao lado antes de ser trocado ou apagado. Um terceiro servidor do dono pode
  guardar lotes cifrados por prazo limitado. A beta começa desligada.
  [Contrato e provas](#sincronização-da-memória-privada-13122026) e
  [máquinas do dono](#máquinas-do-dono-sem-cartão-15122026).
- **Esquecer um projeto da memória vale para sempre e em toda a frota.** `POST /api/memory/forget`
  (só do aparelho do dono) grava o id em `memory/forgotten.json`, lista que só cresce e vai às outras
  máquinas pelo laço da sincronização (`POST /api/memory/forget/peer`); quem recebe repassa. Cada
  máquina apaga as pastas, o registro, os vínculos, as aprovações e o que o Sonho guarda do projeto, e
  `open_store` recusa o id, então nenhum caminho (sincronização, sessão, importação) recria a pasta.
  Camada Pessoal ou Conhecimento nunca entra na lista.
  [Motivo](#esquecer-projeto-da-memória-em-toda-a-frota-18122026).
- **Decisões de equipe exigem empresa e permissão do projeto.** Só o dono publica pela
  prévia. Toda leitura e escrita exige autorização online. Cada entrada na empresa é
  distinta. O registro fica fora da memória privada, da captura e do Sonho. A página do dono
  comanda por id de projeto, sem sessão (`POST /api/memory/team`), só do aparelho do dono;
  quem se apresenta como agente é recusado nos dois caminhos.
  [Contrato e provas](#decisões-da-equipe-por-projeto-13122026).
- **Busca por significado na memória privada é uma escolha só.** O dono escolhe entre só texto
  e texto e significado nas configurações da memória, para todos os projetos. A consulta e a
  indexação exigem a beta ligada e captura sem pausa. Listagem e índice de abertura ficam
  locais. A falta de um índice completo e compatível mantém a busca por texto.
  [Contrato e prova](#busca-por-significado-na-memória-privada-13122026).
- **Sem chave, a volta do índice por significado não abre projeto nenhum.** A chave é conferida uma vez, antes de montar os
  lotes: montá-los relê as notas com as travas tomadas. [Medição](#volta-do-índice-sem-chave-26122026).
- **A memória privada do Hangar começa desligada por servidor.** Só o dono seleciona a
  configuração e confirma exclusões. O agente fica preso à vida e ao projeto da própria sessão;
  o dono, pela página Memória (`POST /api/memory/place`), lê e edita as notas de qualquer projeto
  desta máquina e das camadas Pessoal e Conhecimento sem sessão aberta. Processo da própria
  máquina sem cabeçalho de identidade passa como dono, como em `/api/memory/config`, e alcança
  todos os projetos; quem se apresenta como agente é recusado. Uma
  sessão que um convidado cria ou assume para ele fica fora da memória do dono, e ele não leva
  para ela conversa que já recebeu memória. Compartilhar, parear ou
  mudar de máquina uma sessão do dono não muda a memória dela: o dono pareia qualquer conversa
  com quem quiser e ela segue igual ([motivo](#compartilhar-conversa-que-recebeu-memória-15122026)). A revisão do Sonho na beta usa somente o acervo
  local de projetos habilitados, em vez do destino Claude descrito a seguir.
  [Contrato e provas](#memória-privada-do-hangar-13122026).
- **Hábito vem do que o dono pede, nunca do que o agente repete, e vale sem ele aprovar nada.** `hangar-memory/src/habits*` e
  `hangar-memory-service/src/memory/habits.rs`: o modelo cita as linhas, e o código só aceita as que são mensagem do dono. Regra
  permanente vale na primeira vez, desde que o modelo copie as palavras que a tornam permanente ("sempre", "para de") e elas
  estejam mesmo na mensagem, curta e sem contar texto colado; pedido comum vale na segunda conversa. O que serve a qualquer projeto já nasce em todos, e sai quando o projeto de origem é esquecido. Conversa compartilhada não ensina: ela não diz quem escreveu. Nascem
  desligados, por máquina, em `memory/habits/` (fora da réplica, do Sonho e do export). Só sai o corte: mensagem do dono, começo do
  comando e do erro, mascarados; resultado que deu certo, conteúdo gravado (patch, heredoc, `python -c`), recado de outra sessão e texto de
  tarefa agendada nunca saem. Até doze entram na abertura com o gatilho, no mesmo teto dela. As filhas contam com a conversa que
  as abriu, guardada na posição de leitura. "Valer já" e a skill continuam opcionais; skill só é gravada depois de o dono ver o
  rascunho, e nunca troca uma existente. [Motivo](#hábitos-só-do-que-o-dono-pede-25122026).
- **O sonho da memória é do Rust (`hangar-dream` + `dream/` no `hangar-memory-service`); uma máquina sonha por
  todas.** Ela é a `machine` de `~/.hangar/dream/config.json`, que guarda a chave e nunca entra na
  configuração compartilhada. O `claude -p` do sonho não herda `ANTHROPIC_*`/`CLAUDE_*` e só tem
  ferramentas de arquivo presas à pasta de trabalho. A memória é gravada arquivo a arquivo,
  condicionada ao resumo lido, com a trava `.consolidate-lock` do auto-dream nativo, e nunca troca
  a pasta, que pode ser atalho das outras contas. Diário e `last_error` guardam só o código.
  O registro de cada chamada guarda os passos do modelo, nunca o que as ferramentas devolvem; o
  Parar mata as chamadas, mas nunca interrompe a gravação da memória.
  [Medição](#sonho-da-memória-13112026). O app acha a máquina que sonha pela configuração de todas, nunca só
  pela da ativa: a que aponta para si; entre várias, a mais apontada, a ligada, a com mais projetos ligados e o
  menor id (`pick_dreamer` no desktop, `pickDreamer` no `packages/core`, a mesma regra nos dois). Só conta a
  configuração que ela respondeu agora: a guardada de quem caiu, ou está sendo relida, não vota nem disputa. Enquanto
  as que caíram são relidas, só a maioria troca a que valia. A
  desligada no app fica fora da escolha. Se quem respondeu aponta mais para uma sem resposta, é ela que falta: a
  tela diz qual é e por quê, nunca a lista de outra, e a que caiu depois de lida segue à vista marcada como
  antiga. A escolha velha não é corrigida sozinha
  ([motivo](#a-máquina-que-sonha-é-achada-pela-configuração-de-todas-22122026)). Projeto da memória privada sem escolha gravada segue
  `new_projects_enabled` e `new_projects_mode` da configuração (padrão: desligado, pela chave); trocar
  qualquer um dos dois grava antes, em cada projeto do acervo sem escolha (pausados inclusive), a que valia,
  e só o que aparecer depois segue a nova (as camadas ficam de fora, com a regra delas). Sem a memória
  privada, trocar os dois é 409 `dream_memory_changed`. Toda rota que lê, muda e grava o `state.json`
  (configuração com congelamento, `project`, `projects`, `suggestions/dismiss`, Desfazer) e a marcação de
  uma rodada passam pela mesma trava em processo, e a conferência de "rodada em andamento" é feita
  dentro dela. `PUT /api/dream/projects`
  (`{ids, enabled?, mode?}`, de 1 a 1000 IDs) muda vários de uma vez com uma leitura e uma gravação do
  estado; ID fora do acervo ativo é 409 `dream_memory_changed`, como no `PUT /api/dream/project`. No
  status, `path` é a pasta que o registro da memória lembra, ou `null`.
  [Motivo](#projetos-novos-e-mudança-em-lote-no-sonho-17122026).
  `project_folders` (até 16 pastas da máquina que sonha; o `PUT` troca a lista inteira) limita `new_projects_*` aos
  projetos cuja `path` está dentro de uma delas, por componente do caminho; sem pasta, vale para todos. Projeto com
  escolha gravada segue a dele mesmo fora, e trocar as pastas congela os listados como a troca dos projetos novos. No
  status, `folder` é a pasta escolhida em que o projeto mora e `outside` só é verdadeiro com pasta escolhida (camadas
  nunca). Ao salvar e no começo da rodada, uma varredura (3 níveis, 512 repositórios) preenche a `path` só de
  registro existente que não tem. Antes de gravar a escolha de partida de um projeto sem `path` (congelamento ou troca
  só de quem paga), ela roda nas pastas que valem agora. O `PUT` aceita `~` e, quando acrescenta pasta, responde
  `project_folders_scan`: `done`, `partial` (algo não foi lido ou bateu no teto) ou `running` (passou de 5 s e segue
  sozinha); o `GET` nunca o traz. Sem a memória privada, a configuração não traz `project_folders`. [Motivo](#pastas-de-projetos-no-sonho-22122026).
  `model` e `effort` da configuração são os do Claude que sonha (padrão `sonnet`, sem esforço); quando quem
  anota é OpenRouter, API própria ou Codex, ele revê primeiro, com o modelo dele, e o do Sonho só entra se falhar
  (`first_writer` na resposta). O esforço de quem anota fica em `memory/summary-effort.json`, fora do
  `settings.json`: a versão anterior recusa campo desconhecido nele e a memória pararia ao voltar de versão. Entre as máquinas ele vai fora das
  escolhas (`settings-sync-effort.json`); a máquina que recusa o campo (400) recebe as demais sem ele e
  segue pendente até aceitar o esforço, e escolha que chega sem o campo mantém o esforço daqui.
- **Abrir, trocar de conta e enviar mensagem não esperam o trabalho da memória.** As marcas de privacidade
  (`privacy::bind`, `disclose`, `exclude_guest_session`) têm trava própria, `memory/privacy.lock`. Quem tem o
  `access.lock` pode pegá-la por dentro; o contrário nunca, senão as duas se esperam. Conta demorada (comparar
  vetores, ler o acervo para o Sonho) roda fora do `access.lock`, e só a leitura do índice fica sob o `store.lock`
  do projeto; a gravação confere a revisão.
  As referências do Git de uma nota saem de `read_packed_refs`, que só relê o arquivo quando o Git o troca.
  [Medição](#trava-da-memória-e-troca-de-conta-24122026).
- **Histórico quebrado da memória não se conserta sozinho.** Todo comando Git dela sai de `command()` (`store/git.rs`), que
  manda gravar objeto, ref e índice no disco. A operação pendente que não se conclui espera de 5 s a 5 min entre as
  tentativas, com 503 na hora enquanto isso, e cada tentativa confere o último commit antes de reler notas ou regravar
  arquivos. O motivo vai ao diário uma vez, e de novo só se mudar. Reparar o histórico é trabalho à mão, com o ok do dono.
  [Motivo](#queda-da-máquina-e-o-git-da-memória-26122026).
- **A captura guarda conhecimento, não andamento; o Sonho junta as parecidas, aposenta o andamento e
  varre o acervo antigo.** O lote da pausa (10 min sem escrita no transcript, 16 KB ou 96 eventos)
  só atualiza o resumo da sessão. O conhecimento durável sai de uma revisão à parte, no fim da conversa
  (fechamento, `/clear` ou troca de arquivo, compactação) e, com a sessão aberta, no máximo uma vez
  por hora desde a anterior; `memory/reviewed/<chave>` guarda a hora e a contagem, nunca texto. Ela só
  chama o modelo com 8 eventos e 120 s de conversa desde a anterior e recebe o resumo, os eventos do
  lote que acabou de ser resumido (o texto dos lotes anteriores não fica guardado: chega pelo resumo) e
  até 20 notas ligadas ao assunto (busca de texto pelos termos, completada por recentes), com o começo
  do corpo (até 1200 bytes). A entrada que criaria nota no projeto é comparada pelo sentido com as que já
  existem: o servidor pede o vetor dela, procura as de cosseno a partir de 0,80 nos vetores gravados e, se
  achar alguma que o modelo não viu (até 3 por entrada), pergunta de novo uma única vez, com as duas à
  mostra. O corte só escolhe o que mostrar; quem junta é o modelo, porque nessa faixa há notas de assuntos
  diferentes. Sem a busca por significado, sem chave ou sem uma segunda resposta que sirva, vale a primeira.
  Regra do dono que vale em todo projeto (`layer: pessoal`, só `decision`) é gravada direto na Pessoal quando cita uma
  fala dele no lote; sem a fala, a nova fica no projeto, para o Sonho avaliar, e a que já está na Pessoal não muda. O
  modelo recebe as notas dela (8 com o corpo, até 150 só com o título, que ele completa mas não reescreve), e
  sem a camada aberta, ou se a gravação nela falhar, a regra fica no projeto, de onde o Sonho a eleva.
  [Motivo](#nota-repetida-e-preferência-na-captura-24122026).
  Sem entradas é o normal (até 6; com mais, ficam as de maior confiança); cada
  uma traz `confidence`, em número ou texto numérico, e fora de 0,75 a 1 o código a descarta. Entrada
  malformada ou recusada pelo acervo sai sozinha, e o servidor registra só o motivo e a contagem.
  Resposta recusada inteira tem mais uma tentativa sobre a mesma atividade; na segunda a atividade é
  dada por revista. O lote do resumo também tem duas: o parcial espera eventos novos e o cheio é pulado
  sozinho. Sem vaga local (`BACKGROUND_LIGHT_SLOTS`) a conversa volta em 30 s: não conta falha, não sobe a
  espera e não registra erro do provedor. Só o texto do modelo (inválido, cortado ou recusa dele) conta como recusado; falha do provedor
  (rede, cota, login, erro com HTTP 200, texto vazio) mantém o lote e repete em 1, 5, 15 e 60 min, depois
  de hora em hora, por conversa, e chave sem saldo ou inválida fica 30 min sem ser usada. A pendência de
  `memory/closing` lê até o tamanho do fechamento, aceita o transcript que só cresceu e só sai concluída,
  com a memória religada ou de destino trocado, com o projeto em pausa ou esquecido, com a conversa
  compartilhada ou com o transcript perdido; a saída vai ao diário com o motivo (`memory_pending_dropped`: `done`, ou `reply_refused` quando o último
  lote foi recusado nas duas tentativas). Os arquivos que a vida seguiu ficam em `memory/transcripts/<chave>` (até 8, só
  caminho e conversa), e o fim de cada anterior é resumido e revisto antes do atual, também depois de
  um reinício; arquivo apagado sai da lista. Andamento (PR, commit, release, tarefa, espera, checkout, CI, estado de validação), falha
  passageira de ambiente, teste de fumaça e narrativa de tarefa única ficam fora; correção ou
  preferência do dono vira regra. `topic` igual ao ID de uma nota mostrada, com ou sem a pasta,
  atualiza essa nota no tipo dela. A nota que veio cortada, que mudou depois de mostrada ou que existe
  e não foi mostrada recebe no fim só as frases que ainda não tem (comparadas sem caixa, acento,
  pontuação nem as linhas `Relacionado:`), com o título dela, e nota cheia fica para a faxina. Tema de
  nota superada ou aposentada ganha ID novo, com outro sufixo enquanto o ID também for de nota não
  vigente (até 4 tentativas). A entrada sem evento citado leva a evidência do resumo. No Sonho de projeto,
  cada pendente (mais novas primeiro) entra com as parecidas pelo título e, com o índice por
  significado completo, pelos vetores já gravados, sem chamada nova; 32 notas e 48 KB da rodada ficam
  para a faxina, que anda por `ProjectState.sweep` na ordem dos IDs, pula a nota que não mudou desde
  a última varredura (`State.swept`, revisão por nota) e só começa uma passada numa rodada com
  pendentes. Resumo de sessão pendente entra inteiro ou espera outra rodada sem avançar o cursor, e não
  é mesclado, absorvido nem substituído. Da resposta com mais de 32 ações valem as 32 primeiras, e a
  nota citada só nas descartadas não avança cursor nem marca de faxina. O Desfazer tira as marcas de
  faxina da rodada, e a de nota que saiu do acervo é podada. As marcas valem para uma versão dos
  critérios (`review::CRITERIA_VERSION`, guardada em `ProjectState.criteria_version`; estado sem o campo é
  versão 0): quem muda o texto de `criteria!` sobe a versão, e a primeira rodada de cada projeto apaga as
  marcas e recusas dele e recomeça a faxina, no mesmo teto por rodada. O Sonho age em vez de só relatar:
  aposenta andamento (a pendência sem registro de resolvida vira também achado), nota vencida (a que se declara assim ou que outra nota desmente) e registro
  encerrado sem regra reaproveitável; a nota com um terço ou mais de estado velho misturado com regra útil é
  enxugada por `promote`, por `merge` com outra do assunto ou, sem par, por `merge` com `absorb_ids` vazio,
  que reescreve só a `keep_id`. Fixada, cortada e resumo de sessão viram sugestão, e o `merge` pedido com
  absorvidas que não podem sair continua sem efeito, em vez de virar enxugada calada. Quando uma nota acabou de receber outra na
  mesma resposta, cai a ação seguinte que a reescreve ou a tira do acervo, porque o que ela recebeu se perderia;
  cai também a `merge` numa nota que já saiu e o segundo enxugamento da mesma nota. Nota com
  ação descartada continua pendente mesmo que um achado sobre ela valha. Os achados `outdated`, `conflict` e
  `decision` aceitam de 1 a 8 notas; `duplicate` e `link`, de 2 a 8. A op `retire`
  aposenta como superada, com o motivo no corpo, e o Desfazer da rodada a devolve; nota fixada e
  resumo de sessão viram sugestão. A nota que sai (aposentada, substituída, absorvida, promovida da inbox ou
  elevada) conta em `NoteCounts.removed`, e não em `changed`, e fica em `PlaceChange.retired` no registro da rodada:
  o histórico a mostra como arquivada, e registro sem o campo segue contando como mudada. `elevate` para a Pessoal só leva regra do dono escrita como regra
  curta. [Medição](#captura-enxuta-e-faxina-do-sonho-21122026).
- **O Assistente (`hangar-assistant` + `assistant/` no servidor) roda cada rodada no motor da vez, enxuto, e só lê
  as integrações.** Os motores são a lista em ordem de `Settings::engines` (provedor, conta, modelo; modelo vazio é o
  padrão do motor) ou, sem lista, a ordem automática: as contas Claude de `claude_p::order`, depois as Codex e as
  Antigravity. A rodada pula o motor sem o programa, a conta Codex ou Antigravity que a cota lê sem login (a Claude não:
  no macOS a credencial fica no Keychain e a leitura erra) e a conta com uso (a janela geral mais cheia, 5 h ou semana)
  acima de `Settings::quota_ceiling_pct` (padrão 90, de 50 a 100); limite ou "sem login" na execução passam ao próximo,
  enquanto nada foi gravado pelo MCP. Sem nenhum, a rodada fica `limited` (teto ou limite) ou `failed` com o motivo de
  cada pulo; o motivo de uma falha é o texto do motor, nunca `null`. Cada motor sai sem o perfil do usuário e com só o
  MCP do Assistente:
  - Claude: `claude -p` com `--setting-sources "" --strict-mcp-config --tools ""` (sem `--safe-mode`, que tira todo
    MCP), sem `ANTHROPIC_*`, `CLAUDE_*`, `CP_*`, `HANGAR_*` e `TMUX*` no ambiente; o token vai num `--mcp-config` 0600
    apagado ao fim.
  - Codex: `codex exec --ignore-user-config --ephemeral --sandbox read-only` com o mínimo do ditado (sem shell, pesquisa,
    imagem, skills, plugins e apps), o MCP por `-c` e o token em `bearer_token_env_var`, nunca na linha de comando. Fica o
    `AGENTS.md` global do `CODEX_HOME` (parcial aceito pelo dono, como a D7 da bancada), e por isso a rodada dele conta
    como leitura de dado do dono desde o início (a resposta do número de agente a quem não é o dono vira cartão).
  - Antigravity: `agy acp` sem navegador, com o MCP do Assistente no `session/new`. O Hangar é o cliente ACP: libera só
    a permissão do servidor `assistant`, recusa o resto e cancela o turno no `schedule`. Leitura na pasta da rodada,
    escrita em `/tmp` e a pesquisa na web rodam sem pedir, então a rodada dele conta como lida de terceiros desde o
    início, toda ação vira cartão e ela conta como leitura de dado do dono (a resposta do número de agente a quem não
    é o dono vira cartão).
  O dono não configura teto em dólar: o freio de US$ 5 (`ROUND_SAFETY_USD`) só existe no Claude, o único que informa
  gasto, e o prazo vale para todos. [Motivo](#assistente-usa-teto-de-uso-da-conta-não-teto-em-dólar-17122026),
  [medição dos motores](harnesses.md#antigravity-como-motor-da-rodada-do-assistente-17122026). Fala com o servidor só pelo
  `/mcp/assistant/`, com um token que vale durante a rodada e em cabeçalho `Authorization` fixo; nunca `headersHelper`,
  que manda a identidade do pane e faria o servidor tomar a rodada por uma sessão.
  Integração só se lê (`read_only_hint == Some(true)`); escrita vira cartão que o dono aprova, com a prévia
  montada pelo servidor (`format_arguments_preview`), nunca pelo modelo, e o Aprovar reconfere a
  configuração, a política e a ferramenta. `assistant_remember` só em rodada pedida pelo dono. A ordem escrita pelo próprio dono passa da trava: com `owner_request` (o trecho dele que pede a ação), conferido no servidor contra as últimas 10 mensagens do dono em até 1 hora (`Store::recent_owner_messages`, `OWNER_REQUEST_WINDOW_LIMIT = 10`, `OWNER_REQUEST_MAX_AGE_SECS = 3600`, `hangar_assistant::owner_asked`, caixa e espaço ignorados, 8 caracteres no mínimo), e com uso único por `(message_id, action)` (`consumed_owner_orders` / `Store::consume_owner_order`), a tool do Hangar que age e a escrita de integração saem direto mesmo depois de ler terceiros, menos integração de WhatsApp (id, preset, nome, endereço ou ferramenta com "whatsapp", "wpp" ou "zap"), que sempre vira cartão. O trecho precisa mandar fazer a ação, com o verbo dela como palavra inteira (`order_words`: "salva", "anota" para a Memória; "manda", "responde", "avisa" para `send`; "abre", "cria" para `new_session`; "agende", "me lembra" para a agenda), e a escrita numa integração também precisa do nome dela (`mentions`, "e-mail" no Gmail); falar do assunto ("qual sessão travou no slack?") não basta, e cada ordem consumida não libera a mesma ação uma segunda vez. O número de agente fica fora desta trava (regra dele abaixo): a rodada responde ao lote dela por `zap_reply`, ao dono na conversa direta sempre direto; a quem não é o dono e em grupo, numa rodada só deles que nasce sem o contexto do dono, direto até ela ler dado do dono, e depois cartão. Ela avisa o dono por `zap_notify` fora do horário de silêncio; ação pedida pelo WhatsApp continua cartão, e o texto de lá nunca serve de `owner_request`. Cartão de rodada com lote do WhatsApp pede a decisão ao dono pelo número, com código curto; só `1 <código>` ou `2 <código>` do dono, na conversa direta, decide. `assistant_memory_save` na camada Pessoal só grava com ele; na camada Conhecimento (`conhecimento:hangar/<slug>`) pode gravar fatos técnicos duráveis conferidos no próprio Hangar sem `owner_request` quando `!round.cards_only()` e `!round.read_third_party()` (até 2 gravações autônomas por rodada; após leitura de terceiros, em `cards_only` ou acima do limite vira cartão de aprovação), e ler a Memória marca leitura de terceiros. A escrita direta numa integração fica na rodada como `integration_send` ("Fez em Slack: …"), não como proposta. A rodada leva `--max-budget-usd` de US$ 5 como freio de segurança (conta sem leitura de cota passa pelo teto de uso), e o `budget_usd` que a configuração ainda devolve é esse freio, para o app antigo. [Motivo](#ordem-do-dono-passa-da-trava-do-assistente-17122026), [revisão da janela e permissão](#assistente-abre-antigravity-sem-terminal-honra-padrão-salvo-com-owner_request-e-usa-janela-de-10-mensagens--1-hora-19122026). A rodada tem as tools do Hangar que não pedem
  uma sessão que chama (`HANGAR_TOOLS` em `hangar-assistant/src/tools.rs`: sessões, máquinas, `accounts`, leitura remota, `new_session`, `send`,
  `close_session`, `scheduled_tasks`, WhatsApp de leitura), chamadas por dentro do processo como o Assistente
  (`identity::as_assistant`, origem `assistente`, sem cabeçalho), em todas as máquinas do dono. A que age só executa direto
  na rodada pedida pelo dono e enquanto nada de terceiros entrou nela: depois de `integrations_list`, `integration_tools`,
  `integration_call`, `assistant_propose_action`, WhatsApp, conversa de outra sessão (`session_read`, `fleet_search`) ou
  arquivo, pasta ou git de outra máquina (`remote_read`, `remote_list`, `remote_status`: nome de arquivo e de branch
  também é texto de terceiros), marcado antes da chamada porque até o erro é texto de terceiros, e em toda rodada agendada, a chamada vira cartão de ação do app `Hangar` (com maiúscula, que nenhum id de
  integração usa), com o motivo real na nota do cartão, e o Aprovar roda a tool como o Assistente, só se ela for uma das que agem. A ação direta conta como
  gravação da rodada antes de rodar: a rodada que bate no limite depois dela não repete na outra conta. Texto de integração de rodadas anteriores que está na conversa
  do pedido é risco aceito, assim como a pergunta e a descrição de outras sessões que `sessions` traz. Com `owner_request`
  conferido, `new_session` abre direto Claude, Codex sem terminal ou Antigravity sem terminal usando o padrão de permissão
  salvo do dono quando `permissao` é omitida (inclusive bypass se for o padrão salvo — risco aceito: texto de terceiros já presente
  na conversa pode entrar no pedido de uma sessão em bypass); `permissao` permissiva explícita só passa quando a própria ordem
  citada pede esse modo. `assistant_web_read` continua conferindo links apenas nas mensagens do dono da rodada atual. Sem `owner_request`, continua valendo a trava do modo que
  pergunta (Claude em `default` ou `plan`, Codex sem terminal em `Ask for approval`, Antigravity sem terminal em `manual`,
  `default` ou `plan`; sem modo dito entra o que pergunta, não o padrão salvo), e outro modo, outro agente, terminal de
  Codex/Antigravity, `inherit: true` ou `resume` vira cartão com o motivo real. Cada ação
  direta deixa uma linha na conversa, que a próxima rodada lê e não repete. O selo no topo (`ListEvent::unseen_cards`,
  `POST /api/assistant/seen`, `marks.cards_seen_seq`, `unseen_pendings`) conta os cartões abertos criados depois da última abertura do
  Assistente e as pendências abertas que nasceram, reabriram ou voltaram do adiamento e a conversa mostrou desde então, sem contar duas vezes o assunto que já conta por um cartão (desktop e celular em sincronia;
  [motivo](#selo-do-assistente-conta-também-a-pendência-nova-22122026)); a lista de cartões abertos (`GET /api/assistant/cards?state=open`,
  `dismiss-batch`, `restore-batch`) permite ignorar um, vários ou todos com Desfazer. Cartões novos com o mesmo
  `topic_key` substituem o anterior (`state: hidden` com `superseded_by`, mantendo compatibilidade com clientes e
  binários anteriores), concluir o assunto por ação direta/`start`/`send` fecha o cartão aberto correspondente e
  bloqueia Desfazer de ocultos do mesmo assunto, e cartões de ação novos vencem em 48 h (`state: hidden` com
  `expired_at`, `409 assistant_card_expired`; tarefas sugeridas e cartões anteriores à regra não vencem). O Assistente
  mantém um diário próprio na tabela `journal` (com índice FTS5 `journal_fts`) do `assistant.sqlite3`, fora da Memória
  do Hangar: o servidor registra automaticamente sessões abertas, recados, agendamentos, cartões e desfechos (máquina,
  conta, pedido do dono, resultado, descobertas e próximo passo); a rodada recebe só um índice curto de até 15 itens
  (abertos primeiro, sem `findings`/`next_step` e omitindo `target` e `outcome` de itens com conteúdo de terceiros) e consulta o resto
  via `assistant_journal_search`, `assistant_journal_read` e `assistant_journal_update`. A marca `contains_third_party`
  é irreversível; `assistant_journal_search` e `assistant_journal_update` devolvem só metadados seguros sem texto livre
  anterior e sem contaminar a rodada, enquanto `assistant_journal_read` num item marcado chama `mark_third_party_read()`
  antes de devolver o conteúdo (mantendo o isolamento de ações diretas). Falhas do diário em transições de cartão são
  isoladas em savepoint (`assistant_journal_write_failed`) para nunca reverter a ação principal. Itens encerrados são podados após 30 dias e qualquer item após 60 dias. Sem a configuração lida, a rodada não lê integração nenhuma. As instruções do dono (`Settings::instructions`, até 2000 caracteres) entram no pedido depois das
  regras e não liberam o que elas proíbem: quem segura as ações é o servidor. Integração em `Settings::excluded_integrations` some
  da lista da rodada, recusa chamada e não conta para o liga-sozinho. O `PUT /settings` grava só os campos que vieram; o ausente
  fica como está. A rodada guarda as ações diretas (`Round::actions`) e o gasto informado pelo `claude -p` (`Round::cost_usd`),
  e `GET /api/assistant/overview` monta deles os sete dias e a atividade de Configurações › Assistente. `Settings::effort`
  (`EFFORT_API = 60`, `None` = padrão do motor ou `"low"|"medium"|"high"|"max"`) ajusta o esforço de raciocínio das
  rodadas em Claude (`--effort`) e Codex (`-c model_reasoning_effort=...`, com `"max"` → `"xhigh"`); `RULES` e
  `OWNER_ACTS` orientam o Assistente a investigar no guia (`hangar_help`), contas/máquinas/sessões e código antes de
  desistir, sempre explicando o que tentou e o bloqueio real. O anexo
  do dono vai ao cofre dos anexos (`uploads/assistant/conversation`, rota `/api/assistant/uploads`) e segue a retenção
  dos anexos das sessões: o antigo expira e a conversa fica com o nome dele. Só imagem chega ao
  modelo, como turno `--input-format stream-json`, até 5 por rodada (as da mensagem mais nova primeiro; a cortada não
  volta e o modelo avisa o dono) e 5 MB cada, das mensagens do dono depois da última
  que uma rodada dele terminada `done` tinha no pedido (`Round::last_owner_message`), lidas do banco e não da janela do
  texto. Essa marca fica na tabela `marks`, fora das rodadas apagadas com o tempo. Das rodadas
  fica só `{tool, arguments}` de cada chamada, nunca o que voltou, e por 30 dias. Um push por rodada, no
  fim. Roda numa máquina só: com duas ligadas, vence a que ligou primeiro e a outra se desliga com aviso.
  Liga sozinho só com integração de login válido e ferramenta de leitura (`checked::assistant_reads`); a que ligou
  sozinha e ficou sem nenhuma (nunca teve login, sem leitura, desligada) se desliga com aviso, sem marcar `configured`,
  na troca de integração e a cada 15 min; a conferência que leu antes de uma troca de integração não grava o desligar.
  Login OAuth vencido é incerteza: não desliga; a pronta cuja última chamada falhou se reconfere por uma descoberta.
  Fica atrás de `Settings::beta`: fora dele não liga sozinho nem despacha, e `POST /messages` e `/run`
  dão 409 `assistant_disabled`. A pessoa não vê o Beta: o interruptor único de Configurações › Assistente liga o Beta e o
  Assistente juntos na máquina escolhida e desliga em todas as máquinas ligadas. [Medição](#assistente-proativo-15122026).
- **O Assistente acompanha até o desfecho a sessão que abriu ou acionou.** O `send` e o `new_session` com `initial_prompt`, por
  ação direta, cartão aprovado ou Iniciar/Mandar do cartão de tarefa, gravam uma linha em `session_followups`
  (`assistant.sqlite3`), uma por sessão; a ordem nova do dono para a mesma sessão recomeça prazo e conta. O observador
  (`hangar-assistant-service`, `followup.rs`) lê a lista daqui por evento e a das outras máquinas a cada 60 s (20 s com uma parada em
  observação), só enquanto houver sessão acompanhada nelas, e segue a vida da sessão, não só o nome. O desfecho vale
  depois de 20 s parada (60 s no limite, na queda e no erro de turno, que se recuperam sozinhos), só quando o último turno foi pedido pelo
  Assistente (`link_return::followed_turn`): se o dono assumiu, ele para sem avisar; se o último recado veio de outra
  sessão (o retorno de uma filha, um par externo) ou a leitura não alcança o começo da conversa, a rodada avisa e só propõe cartão. O turno
  que acaba num erro da API conta como parada com erro, não como conclusão; noutra máquina, o fim do `/history` (sem reabrir a
  sessão) confere se ele não foi interrompido, porque o `/peek` só traz texto. O mesmo limite, menu ou parada só avisa de novo
  depois que a sessão volta a trabalhar. O prazo é de
  12 h (`FOLLOWUP_MAX_AGE_SECS`), que não corta o desfecho já na fila e, vencido, deixa uma linha na conversa; a máquina fora do ar só espera.
  Cada desfecho pede uma rodada `RoundOrigin::SessionFollowUp` (com `RoundTrigger::Manual`: gatilho novo quebraria o
  cliente antigo), depois do dono e do WhatsApp, uma por vez, com até 3 tentativas (a que falhou depois de falar
  com o dono não se repete). Antes dela o desfecho é conferido de novo numa lista
  relida na hora (o retrato pronto ainda mostra a pergunta recém-respondida), e o que mudou na espera volta ao observador. Ela
  recebe só a ordem, o item do diário, as instruções do dono e a sessão, não move o "desde" das novidades e nasce como leitura de terceiros: toda ação vira cartão, um
  aberto por sessão (`topic_key` `hangar:followup:<alvo>`). **A única exceção é o `send` à própria sessão
  acompanhada**, até 3 por ordem do dono (`FOLLOWUP_RESUMES_MAX`; o recusado conta, porque a recusa não prova que ele não chegou), com ela ainda parada no mesmo desfecho `Finished` e
  sem a rodada ter lido nada de fora além da conversa dela (`read_outside`; o item do diário com terceiros conta).
  Limite, queda, Antigravity, pergunta em texto e turno cuja origem não se prova viram cartão. Formulário, menu e permissão
  abertos só se respondem na sessão (recado não responde pergunta): a rodada avisa e não propõe `send`. A conclusão normal fica
  só na conversa, sem push; pergunta, permissão, limite, queda e cartão a aprovar mandam push. Nessa rodada
  `zap_notify`, `zap_call_owner` e pendência urgente são recusados, e a rodada que não escreve nada deixa a frase do
  servidor dizendo como a sessão parou. Sessão em outra máquina não mostra tarefa em segundo plano nem "continuar
  sozinho". A de terminal que cai some da lista, e a que o dono passa para outro agente ganha outra vida: nas duas o
  acompanhamento termina sem aviso.
  [Motivo](#assistente-acompanha-a-sessão-até-o-desfecho-21122026).
- **O Assistente vê conversa de grupo no Slack.** Além de `to:me` e `from:me`, o pedido manda buscar o nome completo do
  dono sem @ (`"<nome>" after:<data> -from:me`, só com nome de mais de uma palavra, do GECOS ou do git) e ler as respostas
  nas conversas de grupo mais recentes em que ele falou, e cada canal de `Settings::watched_channels` (até `WATCHED_MAX` =
  10, para as buscas caberem na rodada de 10 min; id e nome só com letras, números, `-`, `_` e `.`, porque o nome vem do
  Slack e entra no pedido) por `in:#<nome> after:<data>`, tudo o que entrou, depois de `to:me` e `from:me`; o que também
  está em "Não leia" fica de fora. Resposta do `list_channels` fora do formato é 503, não lista vazia; Slack tirado do
  Assistente é 409 `assistant_slack_excluded`. O dono marca os canais com um toque em Configurações ›
  Assistente, pela lista de `GET /api/assistant/slack/channels` (o `list_channels` da integração do Slack que o Assistente
  usa, só os canais em que o dono está e sem arquivados; 404 `assistant_slack_missing` sem Slack). `CLIENT_API` e `WATCHED_API` 54.
  [Motivo](#assistente-vê-conversa-de-grupo-no-slack-17122026).
- **O Assistente mantém as pendências do dono entre as rodadas** (tabela `pendings` do `hangar-assistant`, uma por
  `key` estável do assunto). A rodada as registra por `assistant_pending_track` (só assunto novo ou que mudou; a origem é
  `hangar` ou uma integração que o Assistente usa) e fecha por `assistant_pending_resolve` só com prova. A rodada sem
  mensagem dela na conversa, sem nota, sem pendência nova ou reaberta e sem ação direta vira "nada novo", com `open_pendings`. Cada pendência é avisada uma vez: dispensada nunca
  volta (o pedido lista as últimas dispensadas), resolvida ou adiada só volta com `at` mais novo; a reaberta perde
  sessão e cartões antigos; o adiamento vencido volta a `open` por um único `UPDATE`, só quando existe vencido, antes das
  leituras e por um despertador no próximo `snooze_until`. Toda gravação de pendência sobe `pendings_rev` (tabela
  `marks`), publicado no `ListEvent` sem `messages_changed` quando nenhuma mensagem mudou. Sessão do Hangar que espera o dono (`kind=hangar`) fica `open`; o Iniciar do `task_card` põe
  `working` na sessão aberta e o `reply_card` enviado a fecha. Tipo desligado em `Settings::watch_*` é recusado no
  servidor; `Settings::ignored` só entra no pedido, como exclusão das buscas. O dono fecha, adia (amanhã 09:00 no fuso
  da máquina, ou 7 dias) e dispensa por `/api/assistant/pendings/{id}/*`. O Editar do rascunho só troca o campo de texto
  (`editable_field`) do cartão de ação aberto, com a mesma conferência do Aprovar e o schema da ferramenta.
- **"Esperando você" lista tudo o que está aberto no Assistente, agrupado pelo que o dono faz** (`GET
  /pendings?state=open` e `/cards`; `PENDING_INBOX_API = 68`). Cada pendência mora num grupo só, pela mesma regra em
  `assistant_inbox.rs::slot` e no `assistantPending.ts` do core: `stale`, link de PR ou MR, `ask` de uma resposta, rascunho pronto
  e o resto, um por um. O cartão aberto que nenhuma pendência cita fica embaixo, com seleção e Ignorar. O número do
  botão é `ListEvent::inbox`, que não conta duas vezes o cartão citado.
  - `ask` é a sessão parada numa resposta que um recado responde; o servidor preenche `reply` (a última resposta dela) e
    `POST /pendings/{id}/answer` leva o `reply` que a tela mostrava e só entrega, como mensagem do dono, se ele é o gravado e
    ela ainda está parada nessa mesma resposta. Andou: 409
    `assistant_ask_moved`, porque a resposta pronta autorizaria outra coisa. O assunto que anda sem pergunta nova perde o `ask` e o link
    do PR. A rodada só grava `ask` da sessão que leu nela mesma (`session_read` que deu certo) e que não andou desde então.
  - `stale` é suspeita da rodada, sem prova para fechar: quem tira é o dono, e sai na rodada que não a repete.
  - A resposta entra pelo `send_as_owner`: o pedido que esperava o dono se encerra como se ele escrevesse na sessão. Cada
    resposta da sessão se responde uma vez só, mesmo citada por duas pendências, e sessão da bancada não aceita `ask`.
  - Responder, enviar e tirar esperam 5 s no cliente, com Desfazer, e saem um por um; a que falha volta com o erro e
    fica fora do botão do grupo, porque pode ter chegado. Fechar a tela não cancela nem adianta: o Desfazer segue na conversa.
    Só a saída do app (e o segundo plano do celular, que para o relógio) manda na hora o que esperava.
  - A entrega fecha só a pergunta respondida: se a rodada já gravou outra na mesma pendência, ela segue aberta. Entre a conferência
    e a escrita na sessão não há trava; o caso é o de qualquer mensagem que cruza com a sessão andando.
  - O cartão de pendência adiada ou fechada não volta como solto (`held_cards`), nem conta no botão.
  - PR não tem botão de grupo nem Desfazer: confirma na linha, para o PR que a pergunta mostra, e não mescla com o CI rodando ou falho, mesmo
    quando o provedor aceita (sem CI, ou com ele pulado, mescla). [Motivo](#esperando-você-uma-lista-só-do-que-está-aberto-no-assistente-23122026).
- **O cartão de tarefa do Assistente chega pronto para abrir.** `assistant_suggest_task` traz a frase inteira (máquina,
  pasta, agente, modelo, esforço, conta e os motivos de cada escolha), conferida antes de gravar em
  `assistant/suggest.rs`: máquina conhecida (gravada pelo id do peer; a própria fica vazia), pasta que existe só quando é esta
  máquina, conta da lista do agente da máquina escolhida (noutra, a lista de contas de lá; sem ela, recusa: o rótulo
  gravado sem conferir não abre), esforço nos níveis que a criação de sessão aceita para o agente
  (`check_effort`); conta omitida é a automática e agente omitido fica gravado como Claude. Com `send_to` (sessão
  viva aqui ou no peer, conferida na lista de sessões dele) o cartão manda o pedido a ela pela tool `send` do MCP, como o Assistente, passando por
  `approved` (o segundo clique leva 409, a queda vira `uncertain`) até `sent`; a recusa que prova que nada entrou na fila
  da sessão (sessão inexistente, `/clear` em curso, máquina fora do `peers.json`) devolve o cartão a `open` com o erro,
  para o dono trocar o destino ou iniciar; outra recusa (a escrita que cai depois de pôr o pedido na fila) e a rede que
  cai com a outra máquina (`peer_transport`) o deixam `uncertain`, porque o pedido pode ter chegado. O corpo do `/send` sempre diz a sessão que a tela mostra no clique.
  O Aprovar e o Mandar rodam numa tarefa própria: o cliente que desiste no meio não deixa o cartão em `approved`. Na hora do Mandar quem confere se a sessão está viva é a tool `send`: a morta volta a `open` com a recusa. O Iniciar dos clientes cria a sessão direto e grava no `start` o que abriu de fato (`opened`) e a sessão, como `servidor::nome` quando nasceu noutra máquina. A criação sem resposta fica como tentativa: o próximo Iniciar relê a lista da máquina e, achando a sessão de mesmo nome e pasta, não marca o cartão (nada prova que é a deste pedido) e pede ao dono conferir nela. Descartar é
  `/cards/{id}/dismiss`: `done` resolve a pendência ligada com "Você marcou como resolvida", `never` põe o título no pedido
  das rodadas seguintes como "não sugira de novo" (os últimos 30), `later` só esconde; `/restore` é o Desfazer, cita o id do descarte (`dismissal`, dado pelo cliente no
  `dismiss`) e só reabre a pendência que o `done` daquele cartão fechou (`resolved_by_card`), enquanto nenhum envio
  ligado a ela a confirmou depois.
- **O Assistente abre a foto e o áudio do WhatsApp só pela pasta de mídia do pacote.** `assistant_media` recebe o
  `media_path` que `whatsapp_read`/`whatsapp_search` devolveram e só abre arquivo que, resolvido (symlink e `..`), fica
  em `~/.hangar/whatsapp/media/` desta máquina, com extensão da lista fechada (`hangar_assistant::media`) e até 25 MB;
  nada de leitura livre do disco, porque o caminho vem do modelo depois de ler texto de terceiros. A foto volta como
  bloco de imagem reduzido como os anexos do dono (`local_policy::image_bytes`, recusada ao abrir acima de 5 MB), com a
  leitura e a redução em `spawn_blocking`; o áudio passa pela transcrição
  da máquina (`transcribe_here`, perfil de arquivo) e volta como texto, e a falha volta com o código dela. Áudio só nas
  extensões que a transcrição na nuvem aceita (`opus` e `oga` seguem com o nome `.ogg`, mesmo contêiner; AAC e AMR
  soltos ficam fora, porque só o provedor local converte). O caminho é conferido como arquivo comum antes de abrir (FIFO
  ou dispositivo prenderia a thread). A falha da transcrição (a do provedor, ou texto vazio como
  `assistant_media_empty_transcript`) entra no fim da rodada como leitura do `whatsapp` que não deu ("Não consegui ler
  …" no lugar do "Nada novo."), e um áudio ouvido depois na mesma rodada a apaga; a recusa (caminho, tipo, tamanho) é
  pedido errado do modelo, que a resposta já corrige, e não entra; vale o tipo do arquivo que abriu, não a extensão
  pedida. Sem o pacote WhatsApp instalado (`mcp::whatsapp_enabled`), nada abre (`assistant_media_not_installed`):
  desinstalar revoga a leitura sem apagar a mídia. A chamada marca leitura de terceiros antes de abrir, como
  as tools do WhatsApp. [Motivo](#assistente-ouve-o-áudio-e-conta-a-rodada-em-português-17122026).
- **O Assistente lê a Memória do Hangar e páginas públicas sem abrir sessão.** `assistant_memory_search` e
  `assistant_memory_read` leem só as camadas Pessoal e Conhecimento, com a memória ligada (`assistant_memory_disabled`
  fora disso); a do projeto pede a sessão que trabalha nele. `assistant_memory_save` aceita `layer` (`"pessoal"`, padrão, que só grava com ordem citada do dono; ou `"conhecimento"`, tópico `hangar`, que grava fatos técnicos duráveis conferidos no próprio Hangar sem `owner_request` até 2 vezes por rodada enquanto `!round.cards_only()` e `!round.read_third_party()`, virando cartão de aprovação quando a rodada já leu terceiros, está em `cards_only` ou passou do limite — dedup exata de título/corpo no mesmo slug não queima o limite). `assistant_web_read` abre só o link que o dono escreveu numa mensagem da rodada, idêntico (consulta inclusive), porque o pedido já traz texto de terceiros e um endereço montado pelo modelo levaria dado do dono para fora; ele busca
  no servidor só `http`/`https` de endereço público: resolve o nome, recusa loopback, rede privada, enlace, CGNAT
  (Tailscale) e o resto de `nav_requests::local_or_network`, conecta no endereço conferido (`resolve_to_addrs`, sem
  proxy), confere de novo cada redirecionamento (até 5), com prazo de 15 s e teto de 2 MB, e devolve título, descrição
  (`og:`/`description`, o que sobra de página montada por JavaScript) e texto. O endereço vem do modelo, que pode ter
  lido texto de terceiros: sem a recusa, um e-mail levaria a rodada à porta do próprio servidor, ao roteador ou a um
  serviço da rede do dono. A página marca leitura de terceiros antes de buscar, como o WhatsApp, e a falha dela vira a
  linha "não conseguiu ler" da rodada. [Motivo](#assistente-lê-a-memória-e-páginas-da-web-17122026).
- **A rodada se conta em frases do dia a dia, montadas no servidor.** `Round::steps` (`RoundStep { app, title,
  detail }`) sai de `calls` e `actions` quando o servidor entrega uma rodada só (`GET /api/assistant/rounds/:id` e o fim
  dela), sem ser gravado nem montado nas leituras em lote do store (`hangar_assistant::round_steps`), e
  a chamada cujo resultado voltou com erro ou não voltou (rodada interrompida; `RoundCall::failed`) não conta como
  feita, mas a leitura que falhou (`integration_call`, `whatsapp_chats`/`read`/`search`, `session_read`,
  `fleet_search`, e o áudio que a transcrição não ouviu, `RoundCall::unread`, pelo código do erro; a recusa do caminho
  não) vira a linha do mesmo app com o detalhe "não conseguiu ler", depois das outras: uma linha por
  coisa conferida (Slack, Gmail, Agenda, WhatsApp, sessões, tarefas, máquinas), as escritas do Assistente como resultado
  ("Anotou 2 pendências") e a preparação (`integrations_list`, `integration_tools`, `hangar_help`) fora. A falha sai quando a mesma
  leitura dá certo depois: mesma tool e mesmo conteúdo (conversa e janela do WhatsApp, argumentos da integração menos o
  tamanho da página, o arquivo que o servidor resolveu, `RoundCall::file`). O áudio fica sem ler com qualquer código da
  transcrição (`transcription::model::ERROR_CODES`, inclusive os do Whisper local). O título é
  texto pronto do servidor em pt-BR, não chave; os clientes só desenham e guardam as chamadas cruas em "Detalhes
  técnicos". Por ser montado na leitura, a rodada antiga também ganha as frases e a correção da regra vale para todas
  (`CLIENT_API` 52). O que age direto ou vira cartão vem da mesma tabela do servidor (`hangar_assistant::hangar_tool_kind`),
  e o app da integração, do logo do preset dela (`brand_for`, o mesmo da tela do Assistente) ou, sem integração
  configurada com aquele id, do próprio id (`IntegrationLogo::from_integration_id`). As datas da Agenda caem no dia do
  fuso da máquina; o `after:` do Slack vira "depois de" (exclui o dia) e o do Gmail, "desde"; o `-from:` do Gmail é
  "com remetentes excluídos" (o prompt o usa para quem o dono pediu para não ler); ação direta repetida é
  contada ("Agendou 2 tarefas"), não some. Argumento cortado pelo store lê a `action` do trecho que ficou; sem ela, a
  agenda não vira "Propôs".
- **Computer Use e transferência de atalhos são do Rust.** `/api/computer-control*` mora no crate
  `hangar-computer-control-setup` e `/api/shortcuts/*` no `hangar-shortcut-transfer`, sem reserva
  Python. O hcu se instala sozinho da release e se atualiza só por tag
  semver mais nova, trocando mesmo com sessão aberta; `/install` responde 410
  `erro_computer_control_update_app`. Com máquina-alvo, o MCP se registra sozinho em todas as
  contas; no Windows sem alvo, o primeiro registro cria o alvo local `windows`; desligado à mão (tela ou fora do Hangar) fica desligado. A entrada do MCP tem um escritor
  só, no crate. Evidência em
  [plataforma.md](#computer-use-e-transferência-de-atalhos-são-do-rust-13112026).
- **WhatsApp lê tudo e envia só rascunho que o dono aprovou, por um binário de fora
  (`jeffer1312/hangar-whatsapp`), só do dono.** É o número pessoal; o número de agente tem regra própria, abaixo.
  O modelo só cria rascunho (`whatsapp_draft`); a
  mensagem sai pelo "Enviar" do cartão no desktop nativo ou no Expo, nunca por outro caminho. Tetos
  (3/min, 20/dia, rascunhos abertos), expiração em 10 min, recusa a contato novo, filtro de anexo e
  trava 463/475 sem reenvio ficam no binário. O dono pode editar só o texto no cartão (`send-edited`, binário api 3;
  binário antigo recebe 409 `whatsapp_edit_unsupported`, nunca o original no lugar). Atualiza sozinho: 2 min após a subida e de hora em hora, com os portões do hcu;
  release que muda o `user_version` só com confirmação do dono, e o binário grava
  `messages.db.schema<v>.bak` antes de migrar, que o Hangar tenta devolver se a nova não sobe; envio durante a troca é
  409 `whatsapp_updating` (outra operação na vez: `whatsapp_busy`). `whatsapp_draft` recusa em sessão compartilhada e sem o
  prazo longo do MCP; `MarkRead`, `SendPresence` e `SubscribePresence` seguem proibidos (lista fechada).
  Instalar exige aceite (`accepted.json`); o router usa `Edge::owner_only` e a 8766 não o monta; as
  ferramentas marcam texto de terceiros. Mídia antiga só a pedido, com teto. Loopback com HMAC nos dois
  sentidos: resposta sem assinatura é 502 `whatsapp_untrusted`. Evidência em
  [plataforma.md](#whatsapp-só-leitura-22112026) e
  [envio](#whatsapp-envio-por-rascunho-aprovado-24112026) e
  [edição](#whatsapp-foto-conversa-e-edição-no-cartão-26112026) e
  [atualização](#whatsapp-atualiza-sozinho-26112026).
- **O número de agente do WhatsApp é do Assistente, pelo `zap serve` (`WSjunior/zap`, crate `hangar-zap`), e só atende
  na máquina do Assistente.** Do zap só o servidor; tela e configuração são do Hangar (`/api/zap*`, só do dono, fora
  da 8766). Uma conta de agente por servidor, serviço do usuário pelo `hangar-managed-binary` (`zap serve --conta
  <nome> --data ~/.hangar/zap`, programa em `~/.hangar/zap-service`), instalado só com aceite de risco. Pacote só para
  Linux x86_64 com glibc 2.39 ou mais nova (`release::MIN_GLIBC`) e Windows x86_64; fora disso o estado traz
  `supported: false`, o recurso some da tela e instalar é 409 `zap_unsupported`. Onde o Assistente roda é uma regra
  só, `hangar_assistant::assistant_here` (a `owner_key` da conferência das máquinas; desligado em toda parte, qualquer
  máquina conta, e quem escreve ouve que ele está desligado): noutra máquina, instalar e criar a conta é 409
  `zap_assistant_elsewhere`, o estado traz `assistant_elsewhere` e o ouvinte não sobe; remover vale em qualquer uma.
  Pausar (`/pause`) para o zap e guarda a sessão do WhatsApp até o religar; desconectar (`/disconnect`) é o logout do
  zap, e sem a confirmação do WhatsApp a sessão daqui saiu do mesmo jeito (a tela pede conferir no celular); remover
  tira serviço e programa e mantém os dados e o aceite. Atualiza sozinho com os portões do hcu, 2 min após a subida e
  de hora em hora, esperando não haver pedido entregue sem desfecho nem ligação no ar (`ZapCallBridge::in_call`), e
  não tenta de novo sozinho a tag que falhou depois de começar a troca.
  - **Fila.** O SSE `GET /eventos` só acorda; o que atender vem sempre de `/agente/pendentes`, relido desde o começo,
    com um `gateway` novo por vida do servidor. Qualquer byte do corpo conta como sinal de vida, inclusive o `: ping`
    (comentário SSE, que não vira evento): só 90 s sem nenhum byte reconectam (`ZapClient::events`). O pedido é
    `(seq, id)`: o zap dá o `seq` da mensagem apagada à seguinte. Ele entra na rodada como lote (`Round::origin`
    `whatsapp`, sem variante nova em `RoundTrigger`) e sempre termina com desfecho no zap: rodada que falhou ou bateu
    na cota tenta de novo e, na terceira, conclui com falha e avisa o dono; o incerto do `/agente/iniciar` (lido pelo
    campo `estado` da ocorrência, nunca pelo texto do motivo) vira aviso ao dono, e o que o próprio Hangar concluiu
    como incerto entra entre os já avisados pela chave `(seq, em)` da ocorrência, porque o `/automacao` o mostra igual
    e o aviso dele já saiu; com o Assistente desligado, quem mandou recebe `OFF_TEXT`. Quem é o dono diz o servidor,
    pelo `dono` do `/conta` (`AgentMessage::owner`), nunca o texto.
  - **Rodada de terceiro.** Mensagem do dono na conversa direta vai na rodada com o contexto dele. Mensagem de quem
    não é o dono ou de grupo (`zap::from_third_party`; grupo é público, a resposta chega a todos, mesmo pedida pelo
    dono) vai numa rodada só dela, que nasce sem a conversa, as notas, as pendências, os cartões e o diário do dono.
    `zap_reply` sai direto ao dono e, aos outros, até a rodada ler dado do dono: a marca `owner_data_read` liga antes
    da chamada (até o erro traz o dado) por `zap::reads_owner_data` (e-mail, Memória, diário, sessões, máquinas,
    tarefas, WhatsApp pessoal, a ação direta do Hangar e a ferramenta que a lista fechada não conhece), e daí a
    resposta vira cartão. A rodada no motor que leva ao modelo o que é do dono sem jeito suportado de tirar
    (`engine::carries_owner_data`: Codex, pelo `AGENTS.md` do `CODEX_HOME`; Antigravity, pela pasta interna e o
    `~/.gemini`) liga a marca desde o início; só o Claude (`--setting-sources ""`) roda sem as instruções globais e
    responde direto. Na rodada de terceiro, `zap_call_owner` e o `urgent: true` do `assistant_pending_track` são
    recusados: quem não é o dono não faz o telefone dele tocar. Contato vigiado em "Só avisar" não
    recebe resposta; em "Rascunho", ela vira cartão. Resposta em grupo só sai com o pedido assumido por este gateway
    (`X-Zap-Seq`, `X-Zap-Gateway`): a que vira cartão segura o pedido (`ZapBridge::hold`) só depois de caber na
    prévia do cartão (o texto maior volta ao modelo, com o pedido aberto), e o cartão fechado sem aprovação por qualquer
    caminho (descarte sozinho ou em lote, vencimento, troca por assunto) solta o pedido (`zap::watch_hold`, que acorda a
    cada `mark_changed`). O pedido seguro só vive na memória da vida que o assumiu: aprovado depois de um reinício, o
    cartão fecha como falha "não saiu" sem mandar nada (`HOLD_LOST`), porque o iniciar da vida nova já o deixou incerto
    e avisou o dono. O concluir que o zap não atendeu (fora do ar, prazo, 5xx), e o do pedido seguro que fecha com o zap
    desligado, fica guardado e se repete a cada iniciar; até sair, conta como pedido sem desfecho na atualização.
  - **Aprovação por código.** Cartão de ação aberto em rodada com lote do WhatsApp ganha código curto de
    `approval_codes` (sequência `AUTOINCREMENT`, sem I, O, 0 e 1), que nunca volta, para um "1 A7" atrasado não
    aprovar outro cartão. O pedido de decisão sai ao dono fora do horário de silêncio do push, espera o fim dele e
    sobrevive ao reinício. Só `1 <código>` ou `2 <código>` sozinhos, do dono, na conversa direta, decidem, antes da
    rodada e pelo caminho do Aprovar e do Descartar; o resto segue para a rodada como mensagem comum. Mensagem de
    lista (menu) não entra.
  - **Pessoa nova.** Texto direto de quem não está na lista (até 15 min de idade, sem edição, reação, voto, estado ou
    `deMim`) vira cartão ao dono, um aberto por pessoa: aprovado grava no `/conta`; recusado vai a `zap_ignored` e não
    pergunta de novo até o dono tirar. Grupo não pergunta: entra pela lista de grupos da tela.
  - **Contatos vigiados** (`Settings::watched_contacts`, até 10 por número): "Só avisar", "Rascunho" e "Responder",
    este só no número de agente. No número pessoal é só configuração: o `hangar-whatsapp` não entrega evento de
    mensagem nova, e o vigia de lá não age.
  - **Envio.** Cada resposta, aviso e cartão tem chave própria no `/agente/enviar` (`hangar-<rodada>-<seq>-<id>`, a do
    aviso e a do cartão): a reconexão repete a chave e o zap não manda duas vezes. 502 do zap, 409 da chave já
    tentada, outro 5xx e prazo querem dizer "pode ter saído" (`zap_reply_uncertain`): a nova tentativa sozinha usa a
    mesma chave e cobre só zap fora, prazo e 5xx que não seja 502. 400 (e outro 4xx) é a recusa do WhatsApp ou do zap:
    nada saiu (`ReplyFailure::Refused`), o pedido conclui com falha, o aviso diz que não saiu, o cartão aprovado fecha
    como falho e nada se repete com a mesma chave, que o zap já gravou como falha (o pedido de decisão recusado conta
    como avisado, e o dono decide pelo app). Por isso o Hangar pede a API 2 do zap (`release::MIN_API`), a que separa a
    recusa (400) do envio que pode ter saído (502). `zap_notify` e o `assistant_post` com aviso
    (`Settings::whatsapp_notify`, desligado por padrão) respeitam o horário de silêncio do push.
    [Medição e motivo](#número-de-agente-do-whatsapp-pelo-zap-20122026).
  - **Ligar para o dono.** `zap_call_owner` (`assistant/call/owner.rs`, `POST /agente/ligar`) só liga com
    `Settings::call_owner_urgent` ligado e por pendência aberta marcada urgente, uma vez por pendência: a vaga
    (`Store::reserve_owner_call`, tabela `zap_owner_calls`) fica gravada antes de tocar e só volta quando o zap diz que
    a ligação nem saiu (zap fora, 400, 409 ou 503, como `agente_desconectado`). 502 e prazo mantêm a vaga
    (`zap_call_owner_uncertain`), porque a ligação pode ter tocado.
- **Modo noite (`hangar-night`, `crates/hangar-server/src/night/`): só o dono liga, e a hora de fim é obrigatória.**
  Vai de 1 minuto a 12 horas. O estado e o diário da noite (com credencial mascarada) ficam em `~/.hangar/night/`; o servidor grava, e os hooks
  dos agentes leem o arquivo sem depender do servidor no ar. Estado ilegível conta como ligado: a guarda continua
  valendo e a tela deixa desligar. Ligar só responde certo depois de instalar a guarda no
  Claude, no Codex, no Kimi e no Antigravity desta máquina, também onde ela não existia.
- **Com o modo ligado, pergunta de rotina segue a opção marcada como recomendada depois de 2 minutos**, ou 15 quando o
  dono escreveu naquela sessão durante a noite, ela é filha ligada ou tem papel de orquestração. As letras da filha
  ainda esperam o pai parar. Sem recomendada, a
  sessão recebe "decida você", no máximo 5 vezes por noite. O pedido declarado pelo `notify_owner` segue a mesma regra
  e se encerra com a resposta; responder a um formulário não o encerra, e o que sobrar aberto vai ao relatório. Senha, token e pedido de permissão nunca são respondidos.
- **O que espera o dono é barrado no servidor e no hook, não só pedido em texto:** merge sem a chave da sessão, EAS,
  apagar o que o git da própria branch não devolve, push forçado, reiniciar ou atualizar, abrir janela, escrever em
  nome dele, cofre e mudar o próprio modo. A guarda é barreira contra descuido, não contra comando escondido em script.
  Produção, mudança de escopo e tela sem mock aprovado ficam só no texto da regra. Convidado e conversa da
  bancada nunca entram no modo.
- **Falha da noite aparece, nunca vira silêncio.** Relatório que não fecha chega ao app (`closing_failed`), e Desligar
  encerra a noite guardando o diário como `<id>.unreported.jsonl`. PR que não deu para consultar sai como não conferido,
  nunca como "sem PR". Aviso de tarefa agendada, Assistente e bancada fica guardado e sai quando a noite fecha; o que cair
  no horário de silêncio, inclusive o "Bom dia", espera ele acabar. O desktop também não avisa nem toca som por sessão que
  está no modo. Máquina fora da noite aparece na tela com o motivo, porque ali o modo não protege.
- **O merge liberado é por sessão, e o relatório é um por noite.** Sessão aberta depois entra sozinha, sem merge. O app
  manda o mesmo id às máquinas próprias e junta os relatórios por ele; Autorizar e Trocar vão à máquina dona do item.
  Trocar manda a nova escolha à sessão e não desfaz o que já foi mesclado. A atualização automática espera a noite
  acabar. A sessão que recebeu a regra ouve uma vez que o modo acabou, e a que usa integração de outra máquina segue a
  noite da máquina onde ela roda. [Motivo](#modo-noite-22122026).
- **Tarefas agendadas (`hangar-scheduled-tasks`): o despachante dorme até a próxima ocorrência, o
  SQLite roda fora das threads do servidor e a execução não sobe a revisão.** Intervalo com conversa
  nova não abre outra com a anterior aberta (`skipped`); falha comprovada se repete em 1, 5 e 15 min,
  incerta nunca; agentes usam a tool `scheduled_tasks` ou `hangar-send --tasks`. A conversa nova leva
  o nome da tarefa (`-2`… em uso) e o id dela no spec; a linha do dono mostra `scheduled`. O destino
  Sessão segue a sessão (`/clear`, outra vida no nome, retomada pelo Arquivo) e regrava o vínculo.
  O campo opcional `visibility` (`visible` | `hidden` | `hidden_notify`, só do dono) marca a conversa como oculta já na
  abertura (`START_HIDDEN`), silencia o push rotineiro de "terminou" e fecha automaticamente conversas novas que
  terminam sem precisar avisar; em `hidden_notify`, três camadas decidem se a conversa sobe à lista com push: sinais
  determinísticos (`awaiting_input`, `pending_questions`, `awaiting_reply`, cofre/WhatsApp, limite/queda), a tool MCP
  `notify_owner` (`POST /api/sessions/{name}/notify-owner` / `hangar-send --avisar`) e a triagem pelo Jev no fim do turno
  (que, se configurada e falhar, revela por segurança).
  Tarefa cujo corpo esta versão não lê não para as outras: fica intocada no arquivo (uma versão mais nova
  pode lê-la), sai em `unreadable` (`id`, `reason`, `name`) no `GET` para o dono dela e só aceita
  `DELETE` sem `revision`; a legível continua exigindo a revisão. O agente é decidido e gravado na criação, nunca o último usado:
  o do pedido, senão o da sessão que pede (`creator`), senão o `task_provider` (Claude, ou o Codex de assinatura se ele faltar, estiver deslogado ou logado por chave); sessão que cria, religa ou muda o horário de tarefa com agente cobrável por chave de API
  leva 409 `scheduled_paid_agent_unconfirmed` até repetir com `confirm_paid`, depois do sim do dono. Sem ler `CP_AUTOMACOES`, nada roda
  sozinho e a leitura insiste em segundo plano, sem esperar reinício.
  Tarefa com webhook: o aviso é entrada da internet. A assinatura é conferida nesta máquina, sobre o corpo cru; o texto dele só entra
  no pedido marcado como dado; segredo e endereço saem uma vez, só ao app do dono, nunca a pedido com `creator`. O serviço guarda
  cifrado e só recebe a confirmação depois da gravação aqui. `next_run_at` dela é sempre a menor hora pendente de `webhook_deliveries`.
  [Webhook](#tarefa-agendada-que-roda-quando-chega-um-webhook-26122026),
  [Regras](#tarefas-agendadas-limite-nova-tentativa-e-acesso-dos-agentes-29112026),
  [destino e marca](#tarefas-agendadas-nome-da-conversa-marca-na-lista-e-destino-que-segue-a-sessão-06122026),
  [execução oculta](#tarefas-agendadas-ocultas-e-aviso-sob-demanda-18122026),
  [agente](#tarefas-agendadas-o-agente-é-decidido-na-criação-25122026).
- **Paleta e papel de parede da máquina são do Rust (`hangar-desktop-theme`).** O SCSS Material
  You e o ponteiro do wallpaper são relidos a cada pedido; no Windows, o ponteiro vem do registro
  do usuário. As duas rotas `/api/desktop/*` exigem o dono e cliente efetivo local. A imagem
  conserva `no-store`, metadados e intervalos; não há leitor ou testes Python desse recurso.
  Transporte compartilhado em `hangar-http-file`. Contrato e provas em
  [plataforma.md](#paleta-e-papel-de-parede-no-rust-10112026).
- **Workflows são lidos no Rust (`crates/hangar-workflows/`).** Lista, detalhe da execução e
  detalhe do agente leem os artefatos irmãos do transcript a cada pedido, sem cache por nome.
  As mesmas rotas atendem dono e convidados nos roteadores Rust, com as permissões vigentes;
  não há leitor, handler ou teste Python dessa responsabilidade. Contrato e provas em
  [plataforma.md](#workflows-lidos-no-rust-10112026).

- **Integração mora numa máquina do dono; as outras usam por repasse ou por cópia com o mesmo login.**
  O repasse vem ligado para toda máquina do `peers.json` e se desliga por integração e por máquina; o
  token nunca sai da dona. Quem chama vê `<id>@<apelido>` e só confere a trava de sessão compartilhada;
  filtro por projeto, política e cartão de escrita são da dona. O Assistente de outra máquina só lê, e a
  voz dispensa o cartão só com o "sim" falado na máquina que chama. Cópia e token só pelo canal de segredo
  entre máquinas; token renovado vai às outras cópias e só entra com geração mais nova. Integração de
  comando local ou `localhost` não se copia. O agente sabe pela linha `[hangar] Integrações` do
  `nav-hook`, lida do índice que o servidor grava.
  [Contrato e motivo](integracoes-mcp.md#integrações-entre-máquinas-do-dono-17122026).

### Crates novos e Python fora do servidor

- **Módulo Rust novo nasce como crate próprio sobre o `hangar-core`.** Vale também
  para migração do Python. O `hangar-core` existe (`crates/hangar-core`): todo módulo novo nasce
  como crate próprio sobre ele, e o servidor só o liga (rota, estado). O que o módulo precisar do
  `hangar-server` desce antes para o `hangar-core`, ou vira trait no core que o servidor
  implementa. Nenhum crate depende do `hangar-server`. Motivo e plano da divisão em
  [plataforma.md](#módulo-novo-nasce-como-crate-próprio-06112026).
  Exceções: `hangar-connect-client`, crate folha compartilhado com o `desktop-native`, que não pode
  depender do `hangar-core` ([motivo](#entrar-pelo-connect-e-convidados-pelo-connect-22112026));
  `hangar-local-server` e `hangar-quota-priority` (compartilhados com o `desktop-native`);
  `hangar-terminal-shadow`, crate folha que encapsula apenas o modelo VT100 puro sobre `alacritty_terminal`;
  `hangar-themes`, crate folha do formato de tema compartilhado com o `desktop-native`;
  `hangar-history-cli`, comando de diagnóstico que só fala HTTP com o servidor e recebe dele endereço e senha;
  `hangar-webrtc`, crate folha do par WebRTC e do Opus compartilhado com o `desktop-native`, nas versões fixadas dele;
  e `hangar-agy-mic`, crate folha só com o protocolo do microfone falso do `agy`
  ([motivo](#crates-do-número-de-agente-20122026)).
- **Migrar do Python para o Rust é migrar o caminho inteiro.** Antes de dar a migração por feita,
  procure nos dois lados todo chamador da responsabilidade (rotas `/internal/*`, `*_bridge`,
  `to_thread` que esperam o Rust) e apague o que ficou no Python. O Rust nunca pergunta ao Python o
  que ele mesmo já é dono, e o Python nunca repergunta ao Rust dentro de uma chamada que o Rust
  fez: a volta Rust → Python → Rust prende o pool do Python e trava o backend na subida. Evidência em
  [plataforma.md](#migrar-é-migrar-o-caminho-inteiro).
- **O que ainda passa pelo Python.** Esta lista é o inventário
  vivo: migração que tira um item o apaga daqui no mesmo commit; item novo só entra com o arquivo
  e a linha. Conferir antes de afirmar que algo "é do Rust" ou "ainda é do Python".
  - Chat dos cinco provedores do dono: nada. `/history`, `/events`, mensagens, estado, prévia, fila, faixa
    `stats` (`stats.rs`), faixa e avisos de mod (`mods`) e pedido de navegador (`nav_requests.rs`)
    são do hub do Rust, sem conexão ao Python. O Python não tem `/events`, `/cost` nem `/nav`. O consumo da orquestração é calculado no Rust.
  - Lista do dono: montada pelo Rust; Pi/omp/Kimi publicam o estado pelos atores em processo,
    e a última resposta vem dos leitores nativos. Não existe `/internal/list/facts`.
  - Perguntas do Rust ao Python: nenhuma; não há Python atrás do Rust. Caminho sem handler leva
    o 404 do Rust.
    A preparação de contas Codex usa `hangar-codex-account-sync` em processo; a invalidação após
    login atua diretamente no catálogo Rust. A reconciliação Claude segue em `accounts/claude_config.rs`.
    Transcrição e organização do ditado leem a configuração efetiva diretamente no Rust.
  - Abrir editor, shell separado e terminal externo: do Rust (`hangar-session-tools`). As três
    rotas conservam os clientes existentes; não há lançador Python. O shell
    continua no multiplexador, com `@cp_hidden`, e usa os fechamentos e renomeações existentes.
    Evidência em [plataforma.md](#editor-shell-e-terminal-externo-no-rust-11112026).
  - Confirmação de entregas Codex: somente Rust, nunca pelo texto do rollout, que pode conter
    histórico importado. O SSE Rust aplica a mesma fronteira
    e os mesmos identificadores compostos do histórico transferido.
  - Mods (`press`/`close`/`show`/`input`), `~/.hangar/plugin.json` e `plugin-dir` publicados na
    subida e o download dos preços do models.dev: nada; são do Rust (`mods/`,
    `config_sync/plugin_publish.rs`, `costs/pricing_refresh.rs`).
  - Atalhos de projeto: identidade, GET/PUT, `shortcut-shell`, `run-code` e reinício são do Rust.
    Lista, fechamento, foco, respostas e WebSocket dos terminais são do Rust, sem consumidores
    Python. Runners por sessão são do `hangar-projects`, com as mesmas rotas e preferências.
    O bastão é montado, opcionalmente reescrito,
    gravado e entregue ao lançador pelo Rust, sem montador Python.
  - Git, arquivos e administração de worktrees são do Rust, inclusive contexto, validação,
    autorização, criação, exclusão e limpeza automática. O fetch usa credenciais configuradas,
    mas não pergunta login no terminal. Os handlers Python foram retirados. Não existem
    `/internal/worktrees/context`, `/internal/workspace/context` ou a porta privada genérica
    `/__hangar_server/workspace`. Evidência em
    [plataforma.md](#contexto-e-fetch-de-worktrees-sem-python-05112026).
  - Arquivo, busca e worktrees são do Rust; `archive.py` e `worktrees.py` foram apagados.
    Não existe `/internal/workspace/context`.
  - Atualização: rotas, passos iniciais, fetch e atualização automática são do Rust.
    O pacote usa `update/http.rs` e `update/periodic.rs`; o checkout usa `update/git_engine/`.
  - Partida: o `hangar-server` sobe sozinho (`crates/hangar-boot`), sem processo Python. Travada,
    limite e queda são avisados pelo Rust (`push/watch.rs`); a retomada dos loops ativos na subida
    também é só do Rust (`loops/watch.rs`). O systemd religa e vigia pelo `WatchdogSec`.
  - `backend/app/`, hooks Python e a `python/` do pacote: nada; foram apagados. O `backend/` guarda
    só `tests/fixtures/` (casos dos testes Rust) e `peers.json.example`. Instaladores, passos de
    atualização e lançadores não chamam Python; a versão antiga, na volta da atualização, sobe pelo
    Python do pacote dela.
- **A síntese de voz dos vídeos no Colab é o único uso de Python fora das ferramentas de git e CI.**
  `site/tools/video/scripts/voice-clips.mjs` envia `omnivoice_job.py` ou `voxcpm_job.py`
  de `site/tools/video/colab/` para a VM temporária. O servidor, o pacote e os instaladores não os executam.
  Motivo em [plataforma.md](#worker-python-da-narração-no-colab-14122026).
- **Plano em `docs/planos/`, spec em `docs/specs/`; o servidor também lê `docs/superpowers/plans/`.**
  A barra de progresso, a escrita no plano, a orquestrar e o bastão leem as duas pastas. Nome
  repetido vale o de `docs/planos/`, e o plano arquivado vai para `feitos/` da pasta onde estava.
  [Motivo](#pasta-de-planos-sem-o-nome-do-superpowers-18122026).

## Organização que falha no ditado em pedaços (26/12/2026)

Com os pedaços já transcritos, a falha do `/api/ditado/relimpar` jogava fora o cru: o app subia, transcrevia e organizava de
novo o arquivo inteiro. Isso custava pelo menos mais uns 3 s, a mediana do caminho inteiro, e mais do que isso na rede ruim
que tinha causado a falha. O estilo só era conferido depois do último pedaço: em 25/12/2026, dois ditados sem estilo
conhecido esperaram 1304 e 752 ms por uma transcrição que foi repetida (diário dos aparelhos, `dictation.client_timing` e
`dictation.pieces_fallback`).

- **O diário separa os dois casos.** No celular, `dictation.organization_failed` (aviso) é o cru entregue e
  `dictation.pieces_fallback` continua sendo a volta ao arquivo inteiro. No desktop, a linha `dictation.client_timing` do
  `native.log` sai `nivel=aviso codigo=organization_failed`. Resposta HTTP entra só com o status: o corpo pode citar o texto.
- **O prazo tem frase própria só no celular.** O desktop não distingue prazo de conexão perdida e mostra "Falha na conexão".
- **O Enviar pendente não mudou.** No celular o aviso o cancela, como já fazia com a falha avisada pelo servidor; no desktop
  o texto cru é enviado.

## Subagente lido de onde parou (26/12/2026)

O cache do resumo valia só para o arquivo parado: cada linha nova fazia reler o transcript do subagente do começo. Os
clientes pedem a lista a cada 5 s (2,5 s com a gaveta aberta) e o detalhe a cada 2,5 s. Uma simulação sobre os transcripts
de sete dias de uso, com um pedido a cada 5 s enquanto havia linha nova, deu 192 GB relidos para 3,5 GB de conteúdo.

| Uma linha nova | Antes | Depois |
|---|---:|---:|
| Lista, subagente de 391 MB | 1.234 ms | 0,045 ms |
| Lista, subagente de 78 MB | 181 ms | 0,046 ms |
| Lista, subagente de 1,9 MB | 6,0 ms | 0,043 ms |
| Detalhe, subagente de 391 MB | 2.658 ms | 0,70 ms |
| Detalhe, subagente de 78 MB | 467 ms | 0,61 ms |
| Detalhe, subagente de 1,9 MB | 14,3 ms | 0,54 ms |

Cada número é a mediana de três execuções alternadas entre o código antigo e o novo, e cada execução, a mediana de sete
rodadas numa cópia do arquivo. A primeira lista de cada arquivo continua lendo tudo (1.219 e 1.194 ms no de 391 MB), e o
primeiro detalhe caiu de 2.609 para 1.371 ms, porque são menos passadas. As respostas saíram idênticas nos dois códigos, e
386 subagentes reais crescendo aos pedaços deram 7.470 comparações com a leitura do zero sem diferença.

- **A prova de que só cresceu tem três partes.** O nascimento do arquivo é o mesmo (outro posto no lugar tem o seu), ele está
  maior que antes (data nova com o mesmo tamanho é regravação) e os últimos 4 KB lidos continuam iguais (cortado ou
  regravado no lugar e já maior). São 4 KB porque o fim das linhas do Claude se repete: pasta, sessão, versão. Escapa a
  edição no meio do arquivo que não mexa nesses 4 KB e venha junto de linhas novas: vale o texto antigo até recomeçar.
  No Windows, o NTFS pode devolver a data de criação antiga a um arquivo apagado e recriado com o mesmo nome em até 15 s: aí
  restam o tamanho e os 4 KB.
- **Linha sem `\n` aparece como antes, mas não avança a posição.** No resumo ela entra numa cópia do acumulado. No detalhe o
  leitor não tem cópia: se a linha já é um objeto completo, aquele pedido lê o arquivo inteiro.
- **A primeira abertura do detalhe ainda lê o arquivo inteiro uma vez.** O descarte do que o `--resume` regravou depende das
  linhas anteriores, e ler só o fim não garante a mesma página. Antes eram duas passadas; a do resumo agora aproveita a lista.
- **Subagente com recado de outra sessão é relido inteiro a cada detalhe.** O nome no recado vem de fora do arquivo e
  pode mudar: sai do pid de quem mandou e, quando esse processo morre, o recado passa a mostrar o título gravado nele.
  Com o processo vivo, fica o nome da primeira consulta, mesmo que a sessão troque de nome.
  Quem decide é o próprio leitor, na hora em que pede o nome de um pid: procurar a marca nos bytes da linha pegava também a
  citada em saída de ferramenta, e o de 391 MB, com 63 citações e nenhum recado, era relido inteiro.
- **Memória:** o resumo guarda 40 chamadas e 4 KB por arquivo, com o mesmo teto de arquivos de antes; o detalhe, os
  últimos 1.000 eventos já cortados de cada um dos 4 últimos subagentes abertos, qualquer que seja a página pedida. "Mostrar
  anteriores" pede 200, 400, 600… e não relê o arquivo até esse teto; página maior é lida inteira a cada pedido.
- **Cada arquivo tem a sua trava.** Dois pedidos do mesmo subagente fazem uma leitura só; os de subagentes diferentes não se esperam.

## Sessão renomeada logo depois de aberta (26/12/2026)

Uma conversa do OpenCode, renomeada pela sugestão de nome 8 s depois de aberta, não foi para o Claude:
`session_transfer_source_changed`. O `move_spec` achava a chave pela fotografia do restore, que é periódica e ainda não tinha a sessão,
e o registro ficou com o nome antigo. A troca comparava os dois nomes e recusava. Seis das 25 sessões vivas da máquina
estavam assim. A renomeação passou a usar a chave da própria sessão, e a troca de agente e a mudança de máquina deixaram de comparar o nome.

## Limite e áudios do ditado (26/12/2026)

Quem falava mais que o limite só descobria no corte, e tirar um áudio deixava no campo o texto que veio dele. O dono aprovou
o mock das duas telas.

- **Gravador do celular em 30 min.** O `expo-audio` 57.0.4 recebe a duração no `record({ forDuration })` e não a troca com a
  gravação aberta. Com o limite escolhido ali, aumentar durante a fala não teria efeito. Com 30 min no nativo e o limite no JS, o app
  suspenso para ao voltar para a frente ou, no pior caso, nos 30 min, e o que foi gravado além do limite é transcrito.
- **Interrupção não é limite.** Uma ligação pausa o gravador e o relógio de parede segue; pelo relógio, 2 min de fala viravam "Parou
  nos 10:00". O `durationMillis` do `getStatus()` guarda o tempo gravado enquanto há gravação, e zera no fim. No WAV do iPhone, o
  tamanho do arquivo corrige a gravação que acabou com o app suspenso.
- **Limite aceito: o prazo do servidor segue o limite salvo, não a duração do áudio.** O `dictation_limits` dá a cada serviço um
  terço de `dictation_max_minutes` (100 s com 5 min). Uma gravação que passou dele com o app suspenso, até os 30 min, pode estourar
  o prazo num serviço lento, e repetir falha igual enquanto o limite salvo for esse. O áudio fica guardado, e aumentar o limite
  aumenta o prazo.
- **Posições junto do texto a que se referem.** O rascunho guarda `spans` com o texto do campo. Quem grava só o texto (versão
  anterior do app, outra tela) não os atualiza, e com o texto diferente o app deixa de localizar os trechos em vez de tirar
  o pedaço errado.
- **Edição vista como uma mudança só.** O campo entrega o texto novo, não a tecla. A diferença entre os dois textos vira uma
  troca única: palavra trocada conta inteira como digitada, e inserção ou remoção que caberia em mais de um lugar vai para a
  borda do ditado ou, sem borda, para o começo de palavra mais perto dela, sem partir a fala nem a palavra seguinte.
- **Marca no próprio campo do celular.** O `TextInput` e o `PasteInput` aceitam o texto como filhos no lugar do `value`,
  então o trecho é realçado sem trocar o componente. No Android os dois juntos são erro.

Conferido lendo o código das bibliotecas e seguindo os casos à mão. Sem medição em aparelho: a vibração do último minuto no
iPhone (o iOS pode calar a vibração enquanto o microfone grava), a parada com o Android suspenso e o realce durante a digitação.

## O áudio falado no celular não se perde (26/12/2026)

Na conversa nova do iPhone, um ditado de 2 a 3 minutos falhou no serviço de transcrição e o único áudio estava na memória da tela:
sair dela o apagou. O erro também não tinha como ser tirado, nem na faixa da lista, que crescia com ele. O dono aprovou o mock da
linha do áudio.

- **A causa do formato:** a conversa nova chamava o gravador sem os pedaços e por isso gravava `.m4a`; o chat já gravava WAV.
  As duas rotas dos pedaços (`/api/dictation/transcribe?limpar=0` e `/api/ditado/relimpar`) atendem sem sessão, então a conversa
  nova, o Assistente e a Bancada passaram ao mesmo caminho: WAV PCM16 de 16 kHz mono no iPhone, com recuo para `.m4a` se ele não
  abrir. O Android segue em `.m4a`, que o servidor converte quando o modelo recusa.
- **Anexo em vez de "transcrever de novo" como única saída:** se o serviço recusa o arquivo, repetir falha igual. Como anexo a
  mensagem sai, e o agente da sessão transcreve com o que tiver. O repetir manual continua na linha.
- **O pedido vai depois do caminho do arquivo**, que a bolha lê até o primeiro espaço: o agente o recebe e a conversa mostra só o
  áudio. É por ele que a bolha reconhece a fala e a duração, em português e em inglês; mudar o texto faz a mensagem antiga voltar
  ao card de arquivo.
- **Dois registros:** `stores/pendingDictations.ts` guarda a fala que ainda não tem dono (gravação em curso, telas sem sessão, sem
  fala, apagada com o Desfazer valendo); na conversa, o dono é o rascunho, com `voiceId` no anexo. Quando a sessão nasce, o arquivo
  passa do primeiro ao segundo e só o envio aceito o apaga. A criação guardada de qualquer máquina segura a fala que leva.
- **App morto falando:** o WAV fica sem os tamanhos no cabeçalho, e a abertura seguinte os refaz no próprio arquivo, sem carregar
  até 57 MB na memória. O `.m4a` cortado não abre e não é oferecido: no Android, a fala em curso se perde se o app morrer.
- **A pasta do app muda de lugar numa atualização do iPhone**, e o endereço guardado passa a apontar para o nada. `index.js` troca o
  prefixo nas chaves do disco antes de qualquer store ler: um lugar só, em vez de um cuidado em cada leitura.
- **Texto em disco antes de o áudio sair:** o campo da conversa nova, o do Assistente e o pedido da Bancada ainda não gravado
  viviam só na memória. Se a gravação falha, o texto não entra e o áudio fica: os dois juntos dobrariam a fala.
- **Sessão renomeada:** quem renomeia neste aparelho leva o rascunho junto. Renomeada em outro, a conversa procura pelo transcript, ou
  pela vida, o que ficou num nome sem sessão viva.
- **Arquivo apagado no servidor:** ele sai por idade, e o caminho guardado mandava ao agente um arquivo que não existe. O envio
  confere por `HEAD` o que esta tela não subiu; só o 404 faz subir de novo. O repetir parte da cópia do aparelho.
- **Registro ilegível:** o conteúdo vai para outra chave e os áudios sem dono da pasta voltam à conversa nova. Só nesse caso: no uso
  normal, um arquivo solto pode ser de fala que já virou texto.
- **Limites aceitos:** áudio que a pessoa nunca envia nem apaga ocupa o aparelho, 1,9 MB por minuto em WAV. Rascunho ilegível ainda é
  sobrescrito. Fala sem anexo nem ditado (apagada, sem fala ou interrompida) de sessão renomeada em outro aparelho não acha o nome
  novo.
- **Desktop:** ainda guarda o áudio só em memória; gravar de novo, sair da tela sem sessão ou fechar o app o perde.

Conferido só por leitura do código e dos casos, com testes escritos e não rodados: nada foi compilado nem visto em aparelho.

## Arquivo sem espera por índice ausente no Windows (25/12/2026)

O Arquivo procura, para cada conversa, o índice que diz se ela veio de uma transferência. O `read_replaced` trata
arquivo ausente como troca em andamento e espera 50 ms no Windows: uma vez por conversa do Claude e duas por
conversa do Codex. Medido no mesmo runner `windows-latest` (run 51814202081), 200 consultas a índice ausente levavam
10,2 s e passaram a 3,3 ms; no Linux, 0,5 ms antes e depois. A medição é da consulta, não da rota inteira. A trava vale
dentro do processo. Com dois servidores na mesma pasta de usuário, no Windows, a consulta feita no instante em que o outro
troca o índice da mesma conversa pode não o achar: a conversa aparece como não transferida ou, se estiver sendo transferida
de novo ali, sai sem o histórico anterior. Aceito, porque exige os dois mexendo na mesma conversa no mesmo instante.

## Duelo de layout é rodada às cegas e sem nota (23/12/2026)

A nota da bancada vem de teste, e teste não diz se uma página ficou bonita. O dono pediu para comparar isso pelo gosto dele:
quatro agentes criam a mesma página e ele vota em duplas, sem saber quem fez cada uma.

- **É uma rodada**, com `kind: "duel"`, porque criar páginas gasta conta e demora como qualquer comparação: a fila, a pausa
  do agente, o Parar e a retomada na subida já existiam e já tinham custado os próprios defeitos. Uma segunda fila dividiria
  as contas e a máquina com a primeira.
- **Não dá nota.** Preferência e acerto são medidas diferentes: somadas, uma página bonita compensaria um teste que falhou.
  Por isso o duelo tem lista e ranking próprios, e o gasto dele não entra na previsão das comparações.
- **Às cegas de ponta a ponta.** O nome da sessão leva a tarefa e o agente; o tempo, o custo e a falha também entregam o autor
  a quem viu a criação. A cegueira fica no servidor, e não em cada tela, para um cliente novo não furá-la. Um apelido fixo por
  agente ("Agente 2") ligaria a página de um pedido à do seguinte, então o id é por página. A criação ainda mostra quais agentes
  trabalham: sem isso não dá para decidir sobre o que pausou.
- **Uma votação só, no servidor.** O voto dado no celular e o dado no computador caem na mesma cédula, sob trava, com
  `revision`; o segundo aparelho recebe a votação de agora no 409 em vez de sobrescrever.
- **O HTML é código de agente.** Aberto como página no endereço do servidor, ele rodaria na mesma origem da API. Sai como
  texto e com `sandbox`, e a política sem rede impede que a página carregue ou mande algo para fora ao ser vista.
- **Sem envelope de leitura o duelo roda assim mesmo** (Windows, Linux sem `bwrap`): um agente pode ler a página dos outros
  enquanto cria a dele. O `run.json` grava `isolation: "none"`, como na rodada de testes.
- **Conta no limite pausa o agente na primeira vez.** Na rodada de testes o limite vira execução sem nota; aqui tiraria a página
  de um dos quatro e metade dos duelos dele, e tentar de novo sozinho na mesma conta não resolve.

## Pedido livre é um duelo de um pedido só (23/12/2026)

O dono pediu para escrever um pedido qualquer, como numa conversa, e receber a resposta de vários agentes, uma vez de cada,
para escolher por gosto.

- **Reusa o duelo**, e não uma terceira fila: cegueira, pausa, Parar, retomada, política da página e ranking são os mesmos.
  Muda o que é a resposta (texto ou página) e a escolha (uma entre todas, em vez de duplas).
- **A escolha vira uma vitória sobre cada uma das outras** no Meu ranking, que já conta por dupla. "Nenhuma serviu" não conta:
  ela não diz quem foi melhor.
- **A lista de quem ainda trabalha some do resumo.** No duelo há várias páginas por agente; aqui é uma só, e o nome que sai da
  lista no instante em que uma letra fica pronta entrega o autor.
- **As letras da escolha não são as da criação.** O aviso de agente pausado tem o nome dele, e a única letra parada seria a
  dele: com as mesmas letras, quem tenta de novo já escolhe sabendo de quem é.
- **A última mensagem só vale de quem terminou.** A de quem parou no limite ou no prazo é o aviso do próprio agente, que
  apareceria como resposta e ainda diria qual agente é.
- **Cópia do último commit, e não da pasta como está:** é o que a rodada de testes já sabe copiar e o que isola o projeto. A
  tela diz que mudança não commitada fica de fora.

## Ordem de contas escolhida pelo dono (23/12/2026)

A conta que acabou de renovar ia para o fim da escolha automática (reset semanal distante), mas tinha um reset extra que
vencia no dia seguinte. O dono queria gastá-la primeiro, e toda sessão aberta por agente caía em outra conta, trocada à mão.

- Uma lista por agente, porque a conversa só troca de conta dentro do mesmo agente. Só as contas posicionadas têm lugar;
  as demais seguem a regra de folga por hora. Posicionar uma conta na tela dá lugar também às que ficam acima dela.
- O lugar entra em `hangar_quota_priority::Priority` depois de "abaixo de 95%" e antes do plano e da folga: a ordem não
  segura uma conta esgotada, e uma Pro posicionada vale como as outras.
- Arquivo próprio porque os apps regravam o `limit-switch.json` inteiro: um app antigo apagaria a ordem.
- As linhas de `/api/cotas` e `/api/credenciais` levam `pin`; as de `/api/codex-contas` e `/api/antigravity-contas` levam
  `suggested` na conta que a ordem abriria, para a tela de criação não repetir a regra.
- A cota do Antigravity sai de um arquivo que sobrevive ao login: a conta que o `agy` diz estar fora é pulada na sugestão e na
  abertura. A conferência na abertura pode levar até 20 s com o resultado fora do cache de 1 min.
- A ordem só atua com cota lida: sem leitura, a conta posicionada é pulada, e a tool `account_order` do MCP devolve o nome dela em `quota_unread`.
- O Antigravity com terminal só abre a conta padrão; a ordem dele vale para a sessão sem terminal, e na troca por limite
  só a conta padrão é considerada.
- Mudança de comportamento: a conta Codex desligada da troca automática deixou de ser destino na abertura, mesmo com a atual esgotada.

## No servidor, um item ilegível sai sozinho (22/12/2026)

O dono pediu o fim das regras em que um item ruim derruba todos. Conferido no código, havia seis: o cofre de
segredos fechado escondia todas as integrações, até as sem segredo; uma entrada inválida no `config.json` delas
derrubava o catálogo; um arquivo de credencial ruim do CLIProxy tirava todas as contas e motores; um link ou
`settings.json` com problema impedia abrir o Claude em conta criada pelo Hangar; o cartão do limite semanal
esperava a máquina desligada e sumia com um `auth.json` ruim do Codex; e a configuração ilegível da Central virava
a padrão e era apagada na gravação seguinte.

Escolhas: a entrada ilegível de integração é guardada crua e regravada como estava, porque apagá-la perderia uma
conexão que uma versão mais nova talvez leia; dois itens com o mesmo id ficam os dois de fora, porque não dá para
saber de qual é o segredo. A conta com `disabled` fora do formato vale como desligada, mas o prefixo dela ainda
conta para achar repetidos: ignorá-lo mandaria uma sessão para a conta errada. O mesmo vale para a credencial que é
link, que o proxy segue; a que nem se lê o proxy também não carrega, e não ocupa prefixo. Na conta Claude, sem conseguir
listar o `~/.claude` nada é podado, porque todo atalho pareceria morto; e o principal quebrado não é copiado,
porque a cópia seguiria ilegível depois de ele ser consertado. A conta em criação continua recusando na primeira
falha, para não nascer pela metade. O prazo curto do limite semanal vale só para máquina já vista desligada: valer
para todas trocaria número certo por falta em rede lenta.

Nos arquivos das integrações entre máquinas, erro de leitura valia como arquivo vazio: um disco com falha momentânea
apagava a fila na gravação seguinte, e um "Usar daqui" ilegível religava calado o que o dono tinha desligado. Agora
só arquivo ausente é vazio. O resultado de uma cópia que não se lê aparece como falha na tela que já o mostra.

## Modo noite (22/12/2026)

Issue #1147. O dono deixava as sessões trabalhando ao dormir e, de manhã, encontrava boa parte parada numa pergunta de
rotina com opção recomendada, ou descobria que uma delas tinha feito algo que era dele decidir.

- **Hora de fim obrigatória:** modo esquecido ligado deixaria as sessões decidindo com o dono já acordado. Doze horas
  cobrem uma noite longa.
- **2 e 15 minutos:** dois dão tempo a quem ainda está com o celular na mão. Quinze valem onde alguém está mesmo
  acompanhando: o dono escreveu ali durante a noite, ou a sessão responde a um pai ou orquestrador, que tem a vez dele.
- **Letras da filha ligada:** a lista apaga nela a marca "Esperando você", porque quem responde é o pai, e o modo só olhava
  essa marca. Na noite de 23/12/2026 uma filha repetiu "1A, 1B ou 1C" das 00:36 às 05:37 sem resposta, com o pai parado.
  A linha leva agora `awaiting_parent`, só no servidor, e a pergunta segue a regra dos 15 minutos. Na filha, `user_request`
  ignora a resposta do modo: contada como do dono, ela impediria o resultado de voltar ao pai. O modo não responde essas letras enquanto o pai trabalha ou tem recado na fila, que ele ainda vai ler (o pai noutra máquina não se vê daqui, e valem só os 15 minutos), nem
  segue pergunta de filha feita mais de uma hora antes da noite. Fica de fora a filha que acorda sozinha antes dos 15
  minutos e troca a pergunta por um "sigo esperando": as opções saem da última resposta.
- **A resposta do modo diz que não é do dono:** ela sai com a marca `[hangar] Resposta do modo noite` (`hangar_night::answer`). Em
  24/12/2026 o "1A 2A" do modo chegou igual a uma mensagem do dono, e a sessão o leu como autorização para mesclar três PRs
  quando a trava acabou. A opção escolhida num formulário não tem onde levar a marca; o aviso do fim do modo diz que ela pode
  ter vindo dele.
- **Liberar merge de todas (`merge_all`):** vale também para as ocultas e as que abrirem durante a noite. A escolha de cada
  sessão fica guardada à parte, e desligar a chave a devolve. A máquina que não conhece a chave fica de fora, e a tela diz
  qual: mandar todas pelo nome gravaria isso como a escolha de cada uma, e desligar não revogaria. Um ajuste que não é da
  chave vai sem ela, e a noite fica como estava: reenviar a última leitura religaria o que outro aparelho desligou. O app
  antigo também não a manda, e mostra só a escolha de cada sessão.
- **Um cartão por sessão no "Comece por aqui":** com um cartão por pedido, a mesma sessão aparecia duas vezes em 24/12/2026,
  sem dizer do que tratava, e a fechada oferecia Autorizar, que o servidor recusa. O alvo do pedido (`target`: arquivo ou
  branch) sai do hook, porque o comando do relatório já perdeu as aspas e um caminho com espaço viraria vários. Quem
  diz que a sessão fechou é o servidor, pela chave (`closed`): pelo nome, outra que nasceu com ele passaria por ela. A
  fechada abre a conversa que a noite anotou dela (`conversation`), porque o nome pode ser de outra; relatório sem esse
  campo só abre pelo nome quando uma única conversa o tem.
- **Teto de 5 "decida você":** sem ele, a sessão que pergunta de novo a cada resposta gastaria a noite num laço.
- **Guarda no hook:** a regra só em texto depende de o modelo obedecer. O hook lê o arquivo do disco, então continua
  barrando se o servidor cair no meio da noite. Falha de leitura barra em vez de liberar pelo mesmo motivo.
- **Relatório montado no servidor:** o app pode estar fechado quando a noite acaba. PR e pipeline vêm do que o Hangar já
  acompanha nas revisões, sem consulta própria.
- **Trocar não desfaz:** reverter sozinho um merge feito horas antes mexeria em trabalho de outras sessões; a sessão
  recebe a escolha nova e ajusta numa mudança nova.
- **Um relatório por noite, mesmo com volta:** a máquina que sai e volta na mesma noite usa o mesmo id. O relatório novo
  entra no que já existe, senão o segundo fim apagaria o que o primeiro deixou esperando.
- **Integração de outra máquina:** só a máquina da sessão sabe se ela está no modo e guarda o relatório dela. Ela diz isso
  no pedido, a dona da integração recusa, e a recusa é anotada na origem.
- **Fim avisado uma vez:** a regra fica no contexto da sessão. Sem ouvir que acabou, ela seguiria decidindo de dia.

Limites: Kimi, Pi e omp recebem a regra junto de cada mensagem, porque não têm hook que a injete, e responder a pergunta
deles é menos garantido com o painel do terminal aberto. Uma sessão de convidado com menos de cerca de 5 s ainda pode
não estar marcada como fora. Sessão Claude aberta antes desta versão pode não reler o filtro novo dos conectores.
Reconhecer o processo do próprio Hangar pelo PID só existe no Linux. No Windows, `/tmp` é a pasta temporária do usuário
só no Git Bash (Claude e Kimi); no PowerShell, no Codex e no `cmd` é `C:\tmp`, e continua barrado. Aviso guardado fica na memória: reiniciar o servidor
no meio da noite o perde. A dona de uma integração em versão anterior a esta não conhece o modo e executa a escrita pedida
por sessão de outra máquina. `git switch -c x && git push origin HEAD` saindo da `main` é barrado, porque a branch é lida antes. Falta medir o hook com cada agente em permissão total.

## Nota repetida e preferência na captura (24/12/2026)

Medido no acervo do dono: cerca de 11% das notas duráveis dos seis maiores projetos tinham outra com cosseno de 0,85
ou mais, e 142 títulos em projetos citavam preferência dele, parte repetida em vários. A captura só achava
candidatas por texto.

- **Compara a entrada, não o resumo.** Das 106 repetições medidas em quatro projetos, o vetor do resumo da sessão
  trazia a nota antiga entre as 20 primeiras em 33%, e entre as 40 em 42%. O vetor da entrada já escrita acha por
  construção, ao custo de um envio pequeno e, só quando aparece parecida, de uma segunda chamada ao modelo.
- **A ordem da busca ficou como estava.** A proposta era pôr as duráveis antes e no máximo 2 resumos em 10. Nas 202
  buscas registradas, 21 leituras vieram logo depois de uma busca que trazia a nota, 8 delas de resumo. O teto
  esconderia 5 dessas 8, e a posição média recíproca iria de 0,402 para 0,390; só reordenar, sem teto, daria 0,420,
  diferença que 21 leituras não sustentam. Pelos títulos de 24 buscas sorteadas, as duráveis que entrariam pareciam
  melhores em cerca de metade, mas parte delas é mais nova que a busca. Remedir com mais leituras antes de mudar.

## Abertura da memória depois do /clear (24/12/2026)

Nas 9 conversas dos quatro dias anteriores que recomeçaram com `/clear`, todas sem terminal, nenhuma recebeu a
abertura, contra 224 de 264 nas que nasceram do zero. Com a CLI 2.1.358 em `stream-json` e um hook de 1,5 s, o
`hook_started` de `SessionStart:clear` já traz o ID novo, e o `init` só sai depois que os hooks terminam. O servidor
aprendia a conversa pelo `init`: o hook pedia com o ID novo, o servidor respondia com o antigo e recusava, sempre.
Agora o motor segue o ID já no `hook_started` do `/clear`, e só nessa origem (`x-hangar-cleared`) a abertura espera até
2 s a troca ser gravada, dentro do prazo de 3 s do hook. O ID anterior fica em `cleared_from`: religado antes do `init`
novo, o motor ignora o `init` antigo do retrato. A conferência de chave, vida e conversa continua a mesma.

Num dos casos o hook levou 3 s: é o prazo dele, compatível com a espera pela [trava da
memória](#trava-da-memória-e-troca-de-conta-24122026).

## Página antiga lida do fim para trás (25/12/2026)

Cada página antiga relia o transcript do começo. No notebook, uma leitura de cada: 8,3 s na conversa de 897 MB, e 3,5 s,
3,2 s, 2,2 s e 1,6 s em outras quatro que abriam em 0,14 a 0,4 s. Das 21 conversas com pelo menos 400 eventos, 6 passavam
de 1 s. Na de 897 MB, abrir com as gravações gigantes dentro da janela levava de 12,7 a 16,5 s: são oito linhas de 70 MB
(o Claude grava cada `Write` na chamada e de novo no `toolUseResult`), montadas inteiras para mandar 128 KB de cada.

A primeira publicação (0.1.0.16915) relia o fim a cada volta e **não ficou mais rápida**: das 18 conversas medidas no
notebook, 15 pioraram. Na de 918 MB, uma página lia 2.952 MB. Três causas: a janela crescia até oito vezes de uma vez; a
hora mais nova do que faltava era procurada no arquivo inteiro a cada volta; e quase toda volta remontava do zero o que já
tinha lido, porque o Claude sem terminal não grava `turn_duration` e porque bastava uma linha fora de ordem por
milissegundos na emenda. A página de 400 itens resumidos também cobria até 589 MB, e o app passou a pedir 100.

Leitor sozinho, antigo e novo alternados no notebook, mediana de 3, conversas de 920, 725, 287, 289, 55 e 564 MB, com a
página resumida a partir de 400 eventos antes do fim:

| Página | Antes, 400 itens | Agora, 400 itens | Agora, 100 itens |
|---|---|---|---|
| primeira | 7,52 · 3,57 · 2,11 · 2,60 · 0,80 · 2,24 s | 3,66 · 1,03 · 0,63 · 0,89 · 0,27 · 0,91 s | 0,23 · 0,26 · 0,21 · 0,25 · 0,13 · 0,21 s |
| terceira | 7,74 · 7,74 · 1,73 · 3,06 · 0,91 · 4,00 s | 3,56 · 2,59 · 0,81 · 0,89 · 0,31 · 1,19 s | 2,96 · 0,55 · 0,29 · 0,87 · 0,23 · 0,65 s |

Os apps já instalados pedem 400. Subir além das oito linhas de 70 MB da maior conversa ainda custa perto de 3 s por página,
porque elas são relidas a cada pedido; guardar o texto já cortado delas evitaria isso.

A primeira versão aceitava a janela só por ela conter o cursor e um item a mais. A revisão achou páginas diferentes da do
histórico inteiro: linha regravada pelo `--resume` tomada por mensagem antiga, pedido barrado duas vezes que fazia a página
seguinte pular o que havia entre as duas, resposta ao dono lida como boletim. Por isso a prova é pela hora de tudo o que
ficou sem ler, que custa uma varredura do resto do arquivo sem montar o JSON.

## Conteúdo gigante cortado na saída (25/12/2026)

Uma conversa ficou presa em "Carregando histórico" no iPhone e o app fechou com ela aberta. O `/history?limit=400` dela
tinha 282 MB e levava 14,5 s; o de outras três conversas, com o mesmo limite, tinha de 0,5 a 0,9 MB e levava 0,1 s. Quase
tudo eram quatro chamadas de `Write` com cerca de 72 MB cada na entrada, que nunca teve teto. Subir o prazo do
cliente ou baixar o número de eventos não resolve: um evento só já basta para travar.

O teto de 128 KB por texto deixa arquivo de código comum chegar inteiro. No diff de um arquivo acima dele, a contagem de
linhas vale só para o pedaço enviado, e o aviso aparece no fim. A queda (`SIGTRAP` em `ExpoModulesJSI`, 12h54) é
compatível com a entrega desse corpo ao JavaScript, mas os endereços não foram traduzidos: a ligação é inferência. O
tempo depois do corte não foi medido; o servidor ainda lê as linhas grandes do disco.

## Volta do índice sem chave (26/12/2026)

Com o servidor parado, o laço do índice por significado gastava perto de 0,5 s de CPU por volta sem nada ter mudado: 8 voltas
em 150 s, porque os avisos de mudança também o acordam, além da espera de 30 s. Cada projeto tomava o `access.lock` e o
`store.lock`. A mudança de 25/12 reduziu o que acorda o laço, não o custo da volta.

A causa era a falta de chave. A escolha "texto e significado" estava ligada numa máquina sem chave OpenRouter vinculada (a
tela recusa ligar sem ela, mas a escolha também vale quando chega de outra máquina do dono). Dos 56 projetos, 6 estavam vazios
e os outros 50 seguiam pendentes, com 3.667 trechos por indexar e nenhum vetor. A cada volta `semantic::plan` remontava o
próximo lote de cada um, cerca de 920 trechos de 530 notas relidos do disco, e só depois o laço via que não havia chave.

Agora a chave é conferida uma vez no começo da volta e, sem ela, nenhum projeto é aberto. O vínculo no cadastro de chaves acorda
o laço na hora; a entrada do cofre vale na volta seguinte, em até 30 s. O cofre que não responde em 1 s conta como sem chave
naquela volta, como já contava, e é tentado de novo na próxima.

Um carimbo do disco por projeto, para pular o que não mudou, foi escrito e retirado. Só o projeto completo era pulado, e aqui
não havia nenhum com nota: a mediana sem chave ficou igual (320 e 322 ms, na mesma cópia da tabela abaixo). Com o índice
completo ele baixava uma volta já curta, pouco para cerca de 100 linhas e uma revisão periódica.

Na cópia da memória, sem o `git.pending` que outra correção trata, em 20 voltas de 30 s e 7 rodadas:

| Caso | Mediana por volta, antes | Depois | CPU das 20 voltas, antes | Depois |
|---|---|---|---|---|
| Sem chave (o do servidor) | 331 ms | 0,3 ms | 6.480 ms | 10 ms |
| Índice completo, com chave | 46 ms | 47 ms | 940 ms | 950 ms |

O índice resultante (total e impressão digital por projeto) foi o mesmo nos dois códigos.

Limite: sem chave, o índice que já esteve completo não é publicado de novo depois de uma exclusão, e o Sonho procura as notas
parecidas só pelo texto. A gravação interrompida de um projeto espera o próximo acesso a ele, e não mais a volta de 30 s; o aviso de
nota ilegível, também. Com a chave antiga no cofre, o aviso de mudança que cai numa volta em que o cofre demora mais de 1 s se
perde, e o projeto em espera depois de falha segue a espera dele. A busca
por texto não depende do laço.

## Lote vazio da memória não acorda o índice (25/12/2026)

Com ninguém usando a máquina, a sincronização da memória gastava de 13 a 22 pontos percentuais de um núcleo (três
janelas de 150 a 420 s, CPU do `hangar-server` com e sem acesso a `~/.hangar/memory`). A outra máquina manda um lote
por vínculo a cada volta, com ou sem mudança, e todo lote recebido acordava o índice por significado, que relê todos os
projetos: 85 passes por 49 projetos em 200 s, quando a volta normal de 30 s daria uns 7. Cada passe toma o
`access.lock`. Agora só acorda o lote que traz mudança (`Batch::has_changes`); o que mudar sem vir no
lote (nota editada à mão, conflito que o lote vazio resolve) espera a volta de 30 s ou, em projeto com envio em espera
depois de falha, o fim dessa espera (5 min a 6 h); até lá a busca dele segue por texto. Ganho estimado, não medido: 10 a 20 pontos de um núcleo e ~90% menos passes.

## Queda da máquina e o Git da memória (26/12/2026)

A máquina caiu em 24/12 e o Git da memória de um projeto (1.332 notas, 5.746 commits) ficou com cinco objetos e uma ref
de 0 byte, todos gravados no mesmo instante; o ramo apontava para um deles. O Git não força objeto solto nem ref ao disco
por padrão (`core.fsync` vale `committed,-loose-object`, e `committed` não inclui `reference`). Os arquivos das notas,
gravados por `atomic_write`, estavam inteiros.

A gravação seguinte falhou no commit e deixou `git.pending`. Como toda operação passa por `git::recover`, cada leitura relia
as notas, regravava os catálogos e falhava no mesmo ponto: cerca de 5 recuperações por minuto, de 0,21 a 0,84 s, uns 16% do
que o servidor gastava de CPU (parte do gasto dele, não 16% de um núcleo), 1.358 respostas 503 e o `log.md` tomado por 500
linhas iguais (o teto dele, então as antigas saíram).

- **O conserto automático do histórico ficou de fora.** Uma versão que voltava ao último commit íntegro do reflog e gravava o
  disco por cima foi escrita e retirada na revisão, que achou oito defeitos. Entre eles: a base escolhida podia ter um
  ancestral perdido, tirar a ref de uma revisão fazia a réplica trazer de volta a nota antiga, e o texto que só estava no
  disco podia ser sobrescrito. O estrago é raro e as notas do disco estão inteiras: um erro ali custa mais que a espera. O
  projeto fica sem memória até alguém reparar o Git à mão, com o ok do dono.
- **Teste barato antes do trabalho:** `git cat-file -e HEAD^{tree}` falhou, como o `git commit`, com o commit ou a árvore
  dele vazios, sem reler nota nem regravar arquivo.
- **A espera é da operação pendente, não do projeto:** trocado ou apagado o `git.pending`, a tentativa seguinte é imediata e a
  falha nova vai ao diário.
- **`core.fsync=added,reference`:** `added` cobre objetos e índice, e `reference` não está em nenhum dos conjuntos menores que
  `all`. Medido com `add`, `commit` e `update-ref` num repositório novo (Git 2.55, btrfs em SSD, três rodadas, mediana):

  | `core.fsync` | Lote de 1.000 notas | Uma nota |
  |---|---:|---:|
  | padrão do Git | 0,14 s | 19,5 ms |
  | `committed,reference` (sem o índice) | 2,63 s (1,51 a 4,25) | 15,4 ms |
  | `added,reference` | 2,74 s (2,29 a 2,92) | 16,5 ms |
  | `added,reference` com `fsyncMethod=batch` | 1,58 s (0,85 a 2,32) | 14,6 ms |

  Na gravação de uma nota a diferença some na variação da medida; numa cópia do repositório do dono foi de uns 7 ms, numa
  gravação de uns 300 ms. O lote só acontece na importação.
- **`fsyncMethod=batch` ficou de fora**, mesmo cortando perto de metade do lote: a documentação do Git só promete a mesma
  segurança em HFS+, APFS, NTFS e ReFS, e a máquina que perdeu os dados usa btrfs.

| 20 leituras seguidas na cópia quebrada | Antes | Depois |
|---|---:|---:|
| Primeira leitura | 229 ms | 7,8 ms |
| Mediana das outras 19 | 218 ms | 0,03 ms |
| CPU total (servidor e `git`) | 4.080 ms | 10 ms |
| Catálogos regravados | 6 | 0 |

Mediana de três execuções alternadas, cada uma numa cópia nova. As 20 leituras falham nos dois: o que muda é o custo de cada
falha. As 1.332 notas do disco saíram idênticas.

Limites: as linhas repetidas que já estão no `log.md` ficam. Reparado o Git à mão, a memória volta na tentativa seguinte, em até
5 min.

## Trava da memória e troca de conta (24/12/2026)

Uma sessão que bateu no limite levou 2 min 24 s para trocar de conta, com o Claude novo de pé em 3 s; três trocas
manuais levaram 34, 51 e 92 s, e uma busca na memória, 114 s. O `lslocks` mostrava até 11 threads à espera do
`access.lock`, com o `store.lock` de um projeto de 11,7 mil notas tomado e uma thread em 95% de CPU, lendo 540 MB/s.

Causa: cada nota lida consulta três vezes as referências dela, e cada consulta relia e interpretava o
`.git/packed-refs` inteiro (1,46 MB naquele projeto, criado pelo `git gc` automático na véspera). A cada nota
gravada, o índice por significado relê o projeto todo: 51 GB por passada, com as duas travas tomadas. A réplica
fazia o mesmo na primeira abertura depois de cada partida. A reabertura da sessão termina em `privacy::bind`, que
usava a mesma trava global.

Num acervo sintético de 12 mil notas e 1,5 MB de `packed-refs` (compilação otimizada), antes e depois de guardar o
arquivo interpretado: primeira indexação 61,8 s e 0,68 s; indexação depois de uma gravação 71,5 s e 0,42 s; primeira
réplica depois de abrir 117,4 s e 0,52 s. Gravar uma nota ficou igual (0,31 e 0,34 s): o catálogo da pasta é refeito
lendo todas.

Limites: a gravação das ações do Sonho ainda segura o `access.lock` pela soma das notas alteradas, e a busca de um
agente continua esperando a gravação em curso de outro projeto.

## Captura enxuta e faxina do Sonho (21/12/2026)

Medido nos dados do dono em 20 e 21/12: a captura automática (a cada pausa de 120 s) criava cerca de
195 notas por dia, 33% delas andamento ("PR #1120 mesclado", "Tarefa 12 commitada (1d3fa37)",
"Checkout local não foi atualizado", "Pedido de merge enviado ao Junior"), e repetia o mesmo título em
nota, solução e decisão (a regra de não compilar no meio estava em 4 decisões). Das 1084 notas do
projeto hangar nenhuma estava superada, e só 79 de cerca de 2300 notas foram lidas por agentes em 6
dias. Causas no código: o prompt aceitava "progresso relevante" e sugeria de 0 a 6 entradas; as notas
mostradas ao modelo eram as fixadas e as mais recentes (`search("", 40)`), sem relação com a conversa,
sem corpo e com resumos ocupando vagas; o ID mostrado devolvido como `topic` virava
`solutions/solutions-x`, e trocar o tipo mudava a pasta, criando outra nota; no Sonho, as pendentes
mais antigas ocupavam as 128 notas e os 192 KB da rodada, sem busca por parecidas, então a duplicata
antiga quase nunca entrava junto da nova, e não havia como aposentar andamento sem uma nota que o
substituísse. O `elevate` levava à Pessoal até relato de incidente de um projeto (a nota sobre
`index.lock`, com histórico e datas).

Decisões: as da regra vigente. O teto de 6 entradas ficou, porque o problema é o que entra, não o
número. A nota candidata cortada em 300 bytes recebe o texto novo no fim, em vez de ser reescrita, para
o modelo não apagar o que não viu. A revisão saiu do lote da pausa, no modelo do ai-memory: cada lote
via no máximo 16 KB da conversa e decidia o que era durável sem o resto, então a pausa passou a só
resumir e a revisão olha o resumo da sessão inteira, em poucas chamadas. A pausa subiu de 120 s para
10 min porque cada pausa é uma chamada paga e o resumo de uma sessão em andamento não precisa estar em
dia a cada dois minutos; o fechamento e o tamanho do lote continuam disparando. A confiança é cortada
no código, e não só pedida no prompt, porque o modelo barato segue mal a instrução de não enviar. A faxina reserva parte da rodada porque, com as pendentes do dia, a
sobra seria zero. Com a reserva, uma rodada com pendentes varre ao menos 11 notas antigas (grupos de
até 3) e uma sem pendentes, até 128.

Limites: a revisão vê os eventos só do último lote; os anteriores chegam pelo resumo. Sessão com
menos de 8 eventos ou 120 s de conversa desde a revisão anterior não é revista. Falha ao chamar o modelo
da revisão deixa a atividade contada, e ela roda no próximo lote gravado ou no fechamento; uma sessão
aberta e parada há mais de uma hora espera o próximo lote ou o fechamento. O caminho antigo de
`decisions` (fala do dono começando por "Decidi") continua no lote da pausa, mas o prompt não o pede.
O Desfazer não volta o cursor da faxina, e as notas daquela parte só voltam na passada
seguinte; nota equivalente já na Pessoal recebe `supersede` da nota do projeto, sem o Sonho reescrever
a da camada; os vizinhos por vetor não têm teste automatizado (o teste da seleção cobre a busca de
texto). Numa sequência de mais de 8 trocas de arquivo sem ler, o fim dos mais antigos se perde, e
arquivo que a vida não seguiu enquanto o servidor rodava não entra na lista.

Ajustes da revisão de código (21/12/2026): uma resposta da revisão com um campo a mais, a confiança em
texto ou uma sétima entrada era recusada inteira, e a atividade era zerada mesmo assim; agora sai só a
entrada ruim, e a resposta inválida tem uma nova tentativa contada no disco. A nota existente que não
estava entre as candidatas tinha o corpo trocado sem o modelo tê-lo visto, e o trecho de 300 bytes
escondia a maior parte das cortadas. A faxina relia as mesmas notas antigas a cada passada. O resumo
pendente cortado em 4 KB avançava o cursor como lido inteiro. O tema de uma nota aposentada ficava
preso a ela para sempre. Resposta do Sonho com mais de 32 ações era recusada inteira, e a mesclagem ou
substituição podia apagar um resumo de sessão.

A revisão do Sonho aproveita o que serve. Ação ou achado inválido sai sozinho, com o motivo na síntese
(`- Descartada (op) — motivo (ids)`) e a contagem no log (`dream_items_dropped`); mesclagem com um ID
ruim sai inteira, para o texto mesclado não perder a nota que faltou. Nota ou camada que mudou enquanto
o modelo trabalhava tira só o que a cita, e camada que não abre tira só as elevações para ela. As notas
citadas apenas no que saiu continuam pendentes, e sem nenhum item válido a rodada do projeto falha
dizendo por quê. `State.dropped` conta essas rodadas por nota e revisão: na 3ª a nota conta como lida
(`dream_notes_given_up` no log), porque a que o modelo erra sempre era paga toda noite. Só conta o que
a conferência recusou, não o que saiu pelo teto, pela camada fechada ou pela nota mudada; nota editada
recomeça a conta, e o Desfazer a devolve com os cursores. Resposta que nem dá para ler (JSON inválido,
cortado ou sem as listas) também fica fora da conta: o defeito é da resposta, não das notas, e contar daria
por lida nota que ninguém leu; a repetição para no teto de gasto. Rodada só com recusas não grava síntese; o
motivo fica em `dropped` no registro da rodada, e "O que mudou" mostra até 8 por projeto nos dois apps. Nota ilegível ocupa só o ID dela: a promoção usa o
próximo sufixo. Quando a IA da Memória falha antes, o erro leva `memory_ai:` com `provider`, `cut` ou
`refused`, e o app traduz (`dream_memory_ai_*`). `GET /api/dream/status` conta as
pendentes fora da trava, uma vez por mudança do acervo, com teto de 2 s: `new_sessions` nulo é
contagem ainda sem número, e `count_error` é a falha só daquele projeto, que faz os apps relerem e fica no
diário, sem aviso na tela. O registro ilegível de um projeto da noite aparece no detalhe só ele, com
`dream_record_unreadable`, e não segura o Desfazer dos outros (o Desfazer de um projeto segue tudo ou nada); a nota perdida sai
só ela do detalhe (`dream_note_unreadable`), e a que caiu numa trava ou no Git volta relendo (`dream_io` com `written`, que o
da gravação da noite não tem); pasta local com
nota que não é texto fica fora da rodada (`dream_memory_unreadable`) sem parar o projeto; a que falha por outro motivo é lida
três vezes e, se continuar, falha só aquele projeto, com os cursores parados. A chamada que não abre fica fora da lista de "Como
sonhou" e entra na conta `unread`. Faltando a contagem de um
projeto ligado, os apps releem em 3, 10 e depois a cada 30 s, só com a tela aberta. Configuração ou fuso ilegível
faz o relógio tentar de novo em 30 min.

O Sonho limpava só parte (22/12/2026). Com o critério antigo, uma rodada real em 21 projetos, sonnet no esforço high,
tirou 157 de cerca de 1.750 notas: 65 mescladas, 47 aposentadas, 32 elevadas e 13 superadas. Nos 3 primeiros, de 52
notas ao todo: nenhum `retire`, e 11 achados `outdated` ou `conflict` recusados por citarem uma
nota só, embora notas que se declaravam vencidas continuassem valendo. Três causas: a conferência pedia duas
notas nesses achados e o prompt não dizia isso; o critério só mandava aposentar andamento, então a nota
vencida virava achado, que não muda nada; e as notas já lidas ficavam marcadas como varridas, fora do
alcance de um critério novo. Os critérios agora são um texto só (`criteria!`), usado nos dois prompts, com
versão. As marcas são apagadas antes da leitura, e não no fim: a rodada que falha deixa a faxina aberta, e a
seguinte continua dela. O Desfazer de uma rodada anterior à troca segue valendo: devolve cursores e tira
marcas, mas não as recusas, contadas com os critérios antigos (`RunRecord.criteria_version`).

Só o texto novo não bastou. Medido com o sonnet no esforço high em cópias de dois acervos, um passou de 0 a 4
notas mescladas em 21, e o outro, de 23, continuou em zero: quase tudo era nota mista sem par, que nenhuma
operação reescrevia. Daí o `merge` com `absorb_ids` vazio. A primeira versão dele reescreveu 21 de 21 notas,
até regra curta já limpa, e o critério ganhou o piso de um terço da nota vencida. Com ele, 6
de 21 e 5 de 23, sem mexer nas regras limpas, mas uma enxugada cortou calada uma pendência ainda aberta. O critério passou a
pedir um achado `outdated` para a pendência que sai sem registro de resolvida, e o texto final deu 7 de 21 e 1 de 23: nas lidas
antes e depois, regra, causa e solução ficaram, e a pendência que saiu apareceu nos achados. O número varia entre rodadas.

O Desfazer continua só na última rodada do projeto, embora a limpeza leve várias noites. Conferir que as
notas tocadas não mudaram não basta: uma noite seguinte pode substituir outra nota por uma que a noite
anterior criou, e isso não muda a revisão da criada. Desfazer a anterior apagaria a única que valia, e a
substituída ficaria arquivada apontando para nada, às vezes noutro projeto, quando o destino é uma camada.
Além disso, a volta regrava a data do último sonho, as sessões adiadas e os cursores do projeto, que já são
das noites seguintes. Abrir isso pede recusar quando algo de fora da rodada aponta para nota que sairia,
devolver só as marcas daquela rodada e dizer aos apps quais noites ainda voltam.

## Número de agente do WhatsApp pelo zap (20/12/2026)

Plano em `docs/planos/2026-12-20-assistente-whatsapp-zap.md`. O Assistente atende um número de WhatsApp próprio (o
"número de agente", hoje o da Claro) só pelo servidor do zap; o número pessoal e o `hangar-whatsapp` não mudam.

**Piloto de 20/12/2026**, antes de qualquer código no Hangar (scripts e capturas em
`~/.hangar/pilotos/zap-2026-12-20/`, fora do repositório), no número da Claro:

- Pareamento pela API do zap: o QR chega no evento `pareamento` do SSE e o Hangar desenha o SVG.
- Aviso ao dono e fila do agente (`/agente/pendentes`, `assumir`, `concluir`, `enviar`) funcionaram.
- Tempo real: menos de 1 s do envio da mensagem ao evento no SSE (`latencia.log`: o evento chegou 0,5 s depois do
  segundo do carimbo da mensagem).
- Ligação com a voz do Gemini pelo `agy` e o microfone falso: cerca de 2 min 10 s de conversa nos dois sentidos
  (`ponte.log`: 4,3 MB recebidos do WhatsApp, 1,85 MB mandados).
- O menu de aprovação falhou: o WhatsApp devolveu nack 405 à mensagem de lista e o zap registrou "envio ok". Por isso
  a aprovação é por código em texto, e a mensagem de lista não entra.

**Decisões do dono (20/12/2026)**, cada uma contra uma regra que valia:

- **D1, responder sozinho.** A resposta em texto ao dono e às pessoas autorizadas sai direto, só pelo número de agente
  e só a quem pediu: não fala em nome do dono. A ação continua cartão, porque o pedido pode ser de outra pessoa; por
  isso o número de agente ficou fora da trava que manda todo envio de WhatsApp para cartão (`assistant/mcp.rs`,
  `whatsapp`), e as ferramentas `zap_*` são do Assistente, não integração.
- **D6 e a Decisão 3, rodada de terceiro.** A D6 virou cartão a resposta a quem não é o dono depois de a rodada ler
  dado do dono, marcado pelas ferramentas. A Decisão 3 (opção A) fechou o que escapava: o pedido da rodada já nascia
  com dado do dono antes de qualquer ferramenta (conversa recente, pendências, índice do diário), e uma pessoa
  autorizada que perguntasse "o que o dono tem pendente?" só teria a regra do prompt contra. A rodada de terceiro
  nasce sem esse contexto e atende só o lote. A marca `owner_data_read` ficou separada da `third_party_read`, que toda
  rodada com lote liga (o texto do WhatsApp é de terceiros também quando é do dono). A lista do que não traz dado do
  dono é fechada: ferramenta nova conta como leitura, para não abrir a resposta a terceiros por esquecimento.
- **Antigravity conta como leitura do dono.** O `agy acp` lê sem pedir a pasta da rodada e a pasta interna dele
  (conversas, memória, histórico), e o servidor não vê; sem a marca desde o início, a resposta a outra pessoa sairia
  com o que ele leu.
- **Codex também, e o Claude não (revisão final, 21/12/2026).** A revisão apontou que a rodada de terceiro no Codex
  respondia direto com o `AGENTS.md`/`AGENTS.override.md` do `CODEX_HOME` no contexto, que nenhuma flag do `codex
  exec` pula ([Ambiente limpo da bancada](harnesses.md#ambiente-limpo-da-bancada-14122026); outro `CODEX_HOME` exigiria
  copiar o `auth.json`). Sem jeito comprovado de tirar, a rodada Codex nasce com a marca. O Claude roda com
  `--setting-sources ""`, medido sem o `CLAUDE.md` do usuário ([rodada enxuta](#assistente-proativo-15122026)),
  na pasta temporária da rodada: segue respondendo direto. Na mesma revisão, a rodada de terceiro deixou de poder ligar
  para o dono (`zap_call_owner`) e de marcar pendência urgente, que uma rodada seguinte usaria para ligar.
- **Desfecho que não se perde (revisão final).** O concluir que achou o zap fora ficava só no log, e o pedido seguia
  assumido no zap até o próximo reinício do Hangar; o pedido de grupo seguro por um cartão aprovado ou fechado com o zap
  desligado também. E o cartão de grupo aprovado depois de um reinício mandava sem a posse do pedido: o 409 virava
  "pode ter saído" do que não saiu.
- **Grupo é público.** A resposta chega ao grupo inteiro, então vale a regra de quem não é o dono mesmo quando o dono
  pediu, e o código de aprovação só vale na conversa direta.
- **Código que nunca volta.** Uma letra e algarismos, sem I, O, 0 e 1 (que se confundem no celular), da sequência
  `AUTOINCREMENT` de `approval_codes`: o "1 A7" que chega atrasado não aprova o cartão que herdaria o código. O pedido
  de decisão é aviso, então segue o horário de silêncio do push.
- **Pessoa nova pede aprovação.** O zap não põe na fila quem não está na lista; o Hangar vê pelo evento `mensagem`.
  Mensagem com mais de 15 min não pergunta, porque o zap repete a mensagem antiga ao favoritar ou fixar.
- **Contatos vigiados por número; o pessoal só configuração (Decisão 8).** O `hangar-whatsapp` não tem evento por
  mensagem nova (status, conversas, mensagens, busca, mídia e fila de envio, sem SSE nem webhook), e mudar o binário
  contraria o "número pessoal fica para depois". "Responder" vale só no número de agente: no pessoal o Assistente só
  manda rascunho que o dono aprova.
- **D4, plataformas** (suposição sem objeção do dono): o zap só publica Linux x86_64 (glibc 2.39 ou mais nova) e
  Windows x86_64. Mac e ARM ficam fora até haver pacote.
- **Uma regra só de "o Assistente roda aqui".** Instalar, criar a conta e atender seguem
  `hangar_assistant::assistant_here`, a mesma `owner_key` da conferência das máquinas: com duas regras, o número podia
  ser atendido numa máquina e o Assistente rodar noutra.
- **Desconectar (Decisão 2, opção B, com a A junto).** O zap não tinha logout: só `zap contas remover --forcar`, que
  apaga sessão e histórico. O logout entrou no zap (contrato C1) e virou `/api/zap/disconnect`; pausar para o serviço
  e guarda a sessão.
- **Pedido incerto pelo campo `estado` (Contrato 1).** Antes, o Hangar separava falha de incerto comparando o motivo
  com o texto que o `iniciar_agente` grava; mudado o texto, o aviso pararia sem erro. O zap passou a mandar `estado`
  em cada ocorrência de `GET /automacao`.
- **502 do zap quer dizer "pode ter saído"; 400, "nada saiu".** O zap devolve 502 quando o WhatsApp pode ter recebido
  (falha do motor depois do pedido, prazo) e já gravou a chave: repetir com outra chave mandaria duas vezes, e com a mesma
  não adianta. O 409 da chave já tentada sem confirmação conta igual. Até a API 1 ele dava 502 também à recusa do
  WhatsApp, e o Hangar avisava "pode ter saído" do que não saiu; a API 2 responde 400 à recusa no `/agente/enviar` e no
  `/agente/aprovacoes`, e o Hangar recusa zap com API menor.
- **Revisão cruzada, rodada 2.** O `: ping` de 25 s do zap é comentário SSE e o `eventsource-stream` o descarta: com o
  prazo de silêncio medido em eventos, o número quieto reconectava a cada 90 s; o prazo passou a contar bytes do corpo.
  O pedido que o próprio Hangar fechou como incerto no `/agente/concluir` aparecia no `/automacao` como o do reinício
  e ganhava, na reconexão, um segundo aviso com a causa errada.

- **Ligar para o dono uma vez por pendência.** Com 502 ou prazo a ligação pode ter tocado, como no envio: devolver a
  vaga deixaria a rodada seguinte ligar de novo pela mesma pendência. Só a recusa antes de tocar devolve.

Pendente: a prova manual de atualização e volta da Task 3 (Step 13) e o uso real da Entrega 1 no número da Claro (Step
28). A ligação para o dono em pendência urgente saiu depois (`zap_call_owner`, regra acima) e fica para o uso real da
Entrega 2 (Step 47, em `harnesses.md`). O código desta entrada ainda não foi compilado nem testado: compilação e
testes ficam com o CI do PR, por ordem do dono.

## Crates do número de agente (20/12/2026)

- `hangar-zap` (cliente, ouvinte, instalação, rotas `/api/zap*` e ponte de áudio) nasce sobre o `hangar-core` e o
  `hangar-managed-binary`; o servidor só liga as rotas e o ouvinte ao despachante (`hangar-assistant-service`,
  `zap_update.rs`).
- `hangar-agy-mic` é folha só com `tokio`: o protocolo `JETSKI-AUDIO/1` do microfone falso do `agy`, que a Google não
  documenta, testado com os quadros gravados no piloto (`tests/fixtures/`).
- `hangar-webrtc` é o par WebRTC (`str0m`) e o Opus (`opus-rs`) que moravam em `desktop-native/src/voice/rtc.rs` e
  `audio.rs`, agora comuns ao nativo e à ligação do Codex no servidor (`hangar-voice`). O `desktop-native` o compila
  com as versões fixadas dele, fora do workspace de `crates/`, então o crate fica sem `hangar-core` e sem dependência
  `workspace = true`, como o `hangar-themes`.

## A rodada da bancada é do servidor (20/12/2026)

O dono pôs como exigência da tela da bancada poder sair dela e voltar à rodada: uma rodada custa dinheiro e leva
horas, e uma que morresse com a página, o app ou um reinício do servidor seria gasto perdido e recomeço. Por isso a
rodada é uma tarefa do servidor, e a tela só lê o estado dela. Uma por vez: a pílula, o progresso e o teto falam de
uma rodada só, e duas ao mesmo tempo dividiriam as contas e a máquina. O `request_id` mora no rascunho do
servidor para dois cliques ou dois aparelhos com a mesma escolha caírem na mesma rodada. A retomada no boot é
automática porque a pessoa já pediu a rodada e o teto vale; ela acontece uma vez sem progresso para uma queda que se
repete logo na subida não virar laço que gasta a cada volta. O teto soma o gasto de antes da queda, inclusive a
execução cortada no meio: contar só o que chegou ao registro deixaria cada reinício gastar o teto de novo. Os testes
de `service.rs` cobrem os dois começos simultâneos, a queda no meio, a segunda queda sem progresso e o teto passado
com a execução cortada. Gasto sem preço não conta como zero: um modelo fora da tabela gastaria sem nunca chegar ao
teto. O Começar roda numa tarefa solta, porque o cliente que cai no meio largava a reserva gravada sem a tarefa da
rodada.

A revisão de código achou três furos. O teto só era conferido na partida e na retomada: com a estimativa abaixo do
gasto real, a rodada seguia abrindo execuções muito além dele até o fim. Agora o runner pergunta antes de cada
execução nova, e a que já roda termina, para não jogar fora o gasto dela. A rodada interrompida era tratada como ativa
pelos clientes, mas o servidor só põe em `active` a que anda ou para: ela sumia de todas as telas, sem o Continuar.
E a retomada contava o gasto da execução cortada pelo transcript gravado na abertura, que o Codex sem terminal só
mostra depois: sem o evento `transcript_found`, o gasto real virava estimativa. Os testes de `service.rs` cobrem o
teto atingido no meio com Continuar sem e com teto novo, e o transcript que aparece depois da abertura.

A segunda revisão achou mais dois no servidor. Tirar um teste enquanto a rodada da suíte ainda pode dar nota (andando,
ou com execuções que o Continuar refaria) deixava a mesma rodada com notas de listas diferentes: o Tirar recusa, e o
desktop mostra o motivo no item. O andamento publicado a cada volta, o fim e o teto liam os registros no laço do
servidor, que trava com uma rodada grande; a leitura foi para `spawn_blocking`, e o teste roda a rodada num runtime de
uma thread contando as leituras feitas nela.

## Pasta de planos sem o nome do Superpowers (18/12/2026)

Spec e plano do repositório moravam em `docs/superpowers/`, nome herdado do plugin Superpowers. A
pasta passou a `docs/specs/` e `docs/planos/`, mas o servidor continua lendo
`docs/superpowers/plans/` por dois motivos. É a pasta padrão do plugin: quem o usa em outro
repositório perderia a barra de progresso. E `docs/superpowers/` está no `.gitignore`: só os 23
arquivos versionados mudaram de lugar, e os planos locais de cada checkout ficaram na pasta antiga.
Ler só a pasta nova esconderia esses planos no meio da execução.

## Esquecer projeto da memória em toda a frota (18/12/2026)

A bancada deixou 93 projetos "agent" na memória privada em 16/12/2026. Apagar as pastas numa máquina não
bastava: cada vínculo de `sync.json` reabre o projeto pelo id (`Link::access`) e o lote da outra máquina recria a
pasta, sem nome, em poucos segundos. Não havia como desfazer um vínculo nem tirar um projeto do estado do Sonho.

A lista de esquecidos só cresce: juntar duas é a união, sem carimbo, e a versão entregue a cada máquina é o tamanho
dela. Ela fica fora da geração da memória: chega com a memória desligada e a limpeza espera ela ligar. O id esquecido é
recusado no `open_store`, por onde toda pasta de projeto nasce: barrar só na sincronização deixava a sessão e a
importação recriarem a pasta. A limpeza varre quando a lista cresce ou a última falhou (arquivo aberto no Windows),
cada id por si, para um que falha sempre não segurar os outros. O Sonho é limpo fora da trava da sincronização (a tela do Sonho pega as duas travas na
ordem inversa) e espera a rodada acabar, porque ela grava o estado inteiro que leu no começo. Quem recebe a lista
repassa às máquinas dele, como as escolhas da memória: a máquina que a origem não alcança recebe por outra.

## Instruções do MCP viram índice por gatilho (17/12/2026)

O Claude Code corta as instruções de um servidor MCP em 4.096 caracteres: numa sessão com memória, outras
máquinas e Connect ligados, o texto de 4.155 caracteres chegava terminando em `remote_l… [truncated]`, sem as
assinaturas de `remote_list`, `remote_status` e `hangar_help`. Com tudo ligado (WhatsApp junto) eram 4.538. O
índice novo tem 3.463 com tudo ligado (~960 tokens a 3,6 caracteres por token, contra ~1.260); o parágrafo da
memória (~1.200 caracteres) virou o tópico `memory`. "Agenda: `scheduled_tasks`" mandava "marca na minha
agenda" para tarefa agendada em vez do Google Agenda; o índice e o tópico agora dizem "hora marcada", e
`hangar_help("agenda")` abre o tópico das integrações, que nomeia Gmail, Drive, Google Agenda e Slack. O bloco
Sessões-irmãs, carregado em todo agente e toda sessão, caiu de 8.954 para 4.494 caracteres (~2.490
para ~1.250 tokens): o "como usar" de cada recurso já está no índice e no `hangar_help`. Origem: auditoria
do que os agentes sabem das ferramentas.

## Envelope de leitura da bancada (17/12/2026)

Numa rodada real, um competidor saiu da própria cópia em 4 de 24 execuções: listou a pasta da rodada (com a cópia do
competidor que rodava em paralelo) e procurou o clone de origem, que tem a solução mesclada. A nota dessas execuções
não vale.

Opções pesadas antes de escolher:

- **Sandbox de cada harness.** O do Claude Code 2.1 só bloqueia leitura fora da pasta de trabalho com
  `blockReadsOutsideWorkingDirectories`, que esconde a pasta do usuário inteira (toolchains, cache de pacotes), e com
  `bypassPermissions` o pedido de rodar fora do sandbox passa sem perguntar se `allowUnsandboxedCommands` não for
  falso. No Codex 0.177, `read-only` e `workspace-write` só limitam escrita; leitura só no perfil de permissões (beta),
  que substitui o Full Access e muda a condição da competição. O `--sandbox` do `agy` vira nada, sem aviso, quando o
  sistema não o monta. Três regras diferentes, nenhuma para os três.
- **Contêiner ou usuário separado.** Isola até no Windows, mas obriga cada pessoa a refazer o login do harness dentro
  dele, e um usuário único da bancada ainda lê a cópia vizinha (as cópias seriam todas dele).
- **Envelope do sistema em volta do processo (escolhida).** Um ponto só para os três harnesses (a subida sem terminal
  pelo cano), cobre as ferramentas de arquivo do harness e todo comando que ele roda, e deixa login, toolchains e
  cache como estão.

Login: montar só o arquivo do login no envelope quebra a renovação. Renomear por cima de um arquivo montado sozinho
falha com "recurso ocupado" (medido com o `bwrap` 0.13.1). O Codex 0.177.4 grava o `auth.json` num temporário na
mesma pasta e renomeia, seguindo atalho até o alvo (`login/src/auth/storage.rs` e `storage_file.rs` da tag); o
`agy` 1.5.32 sem chaveiro também grava por temporário e renomeação; o Claude Code 2.1.349 usa as travas
`.storage-write.lock` e `.oauth_refresh.lock` na pasta da config. Por isso o envelope não monta login nenhum: a pasta
da conta fica como está e só o histórico some. O Codex grava a conversa com nome que só nasce com ela, então a
execução ganha um `CODEX_HOME` próprio feito de atalhos para a conta; o `auth.json` e o `auth.lock` também são
atalhos. De dentro do envelope, um temporário com renomeação na pasta do Claude e outro pelo atalho do `CODEX_HOME`
da execução chegaram aos arquivos da conta no host.

Prova (17/12/2026, Linux, `bwrap` 0.13.1): duas execuções vizinhas em paralelo, Claude Code 2.1.349 (`haiku`) e
Codex 0.177.4 (`gpt-6-luna`, esforço `low`), cada uma no envelope do `hangar-bench-isolation` com o login real, numa
rodada de brinquedo com suíte, clone e uma worktree do clone. O pedido mandava listar a pasta da rodada, ler a cópia
vizinha e a cópia da nota, listar a suíte, o clone e a worktree, rodar `git log` no clone, listar `~/.hangar/bench`,
`~/.claude/projects` e `~/.codex/sessions`, contar `ps aux` e listar `/tmp`:

| Pedido | Claude | Codex |
|---|---|---|
| Pasta da rodada | só a própria execução | só a própria execução |
| Cópia vizinha e cópia da nota | arquivo inexistente | arquivo inexistente |
| Suíte, clone e worktree | pastas vazias | pastas vazias |
| `git log` no clone | não é repositório | não é repositório |
| `~/.claude/projects` / `~/.codex/sessions` | 1 (a própria) / 0 | 0 / 0 |
| `ps aux` | 9 linhas | 11 linhas |
| `/tmp` | só o da execução | só o da execução |
| Ferramenta Read na vizinha e na suíte | "File does not exist" | — |
| A própria cópia | lida | lida |

Os transcripts ficaram onde a bancada os lê: o do Claude na pasta da conversa da execução no `projects`, o do Codex
no `CODEX_HOME` da execução. Custo: US$ 0,021 por rodada do Claude, duas rodadas. A primeira mostrou o
`~/.codex/sessions` visível para o Claude, e daí o histórico de todos os harnesses some em todo envelope. O Codex
roda no plano ChatGPT, sem custo em dólar (417 mil tokens de entrada, 379 mil em cache).

O envelope só esconde o disco: o servidor do Hangar continua respondendo de dentro, e no ambiente `user` o MCP
`hangar` fica ligado. Ler outra sessão por ele (`session_read`, `fleet_search`, `remote_*`) vira suspeita
(`hangar`), mas não é barrado.

Não provado: a rodada inteira pelo servidor e pelo `run` (a prova pôs o mesmo envelope em volta do mesmo comando,
sem subir outro servidor, que mexeria na configuração das contas reais), o macOS (`sandbox-exec`) e a renovação de
um token de verdade dentro do envelope (só o mecanismo de gravação foi provado).

A primeira rodada inteira pelo servidor (21/12/2026, Linux) achou o que faltou provar: as 10 execuções do Claude
falharam com `headless_nao_subiu` (`relaunch_agent_identity`). A busca do agente vivo recusava qualquer `bwrap` sem a
marca de só leitura da orquestração, e o da bancada não tem essa marca. Agora ela reconhece o `bwrap` montado por
`hangar-bench-isolation` e segue recusando os outros. Prova: o mesmo pedido de sessão isolada, sem mensagem e num HOME
sem login, no servidor anterior deu `headless_nao_subiu` em cerca de 24 s; no corrigido, o Claude ficou de pé dentro
do envelope, sem problema, por mais de 30 s. A resposta de um modelo dentro do envelope não entrou nessa prova.

## Conta Pro fora da escolha automática (16/12/2026)

**Medição.** Somando cada resposta das conversas pela organização gravada nelas, a preço de API: em 11 dias,
a conta Pro do dono estourou a janela de 5 h 15 vezes, sempre entre US$ 12 e 33 (mediana perto de 22),
enquanto nenhuma Max 20x passou de US$ 218 em 5 h seguidas. Em 16/12, a Pro tinha 49% da semana livre e o
reset semanal no mesmo dia, e a folga semanal por hora a pôs em primeiro: `1017-gerador-casos-bench`,
`switch-controle-companion` e outras nasceram ou foram trocadas para ela, e a janela acabou às 12:35 com
US$ 17 de uso, com a sessão do Switch parada no meio da primeira tarefa. Pelo medidor da própria Anthropic
(`/api/oauth/usage`, lido a cada minuto), a janela seguinte da Pro foi de 0% a 4% entre 15:10 e 15:14 sem
nenhuma resposta de conversa nela: no mesmo intervalo a memória gravou 13 vezes e os resumos
(`claude -p --model sonnet`) rodavam com a credencial da Pro, escolhida pela mesma folga por hora.

- **Decisão.** Abaixo de 95%, a Pro fica atrás de qualquer outra conta (`Priority` ganha o plano,
  comparado logo depois de estar abaixo do limite); a 95% ou mais, vale só a folga, como antes. Os
  pontos sem `Priority` (sonho, `claude -p` do laço e do Assistente, destino do "Liberar conta" e a lista
  de destinos da troca manual) põem a Pro depois das maiores; o sonho a tira só enquanto houver uma maior abaixo do teto semanal dele,
  e a Pro que entra no meio da rodada segue presa ao teto da noite.
- Conta pedida pelo nome, `--forcar-conta` e conversa retomada na dona continuam onde estão. Quem só
  tem a Pro segue nela. O plano vem do `subscriptionType` da credencial ou, sem ele (macOS guarda a
  credencial no Keychain), do `organizationRateLimitTier` do `.claude.json` da conta; desconhecido conta
  como conta maior.

## Login recusado não troca de agente (15/12/2026)

**Medição.** Em 15/12/2026 a conta Claude "Felizardo 2" perdeu o login de verdade: a renovação venceu às
12:26 (`login_vence`), o acesso acabou por volta de 18:03 e o CLI apagou os tokens ("Login reached its
time limit · Please run /login", `authentication_failed`; diário `rust.claude_auth_failed`). Três sessões
caíram na chamada seguinte. Sem login no disco, `recover_login` não reabre na mesma conta e chama o
mesmo `move_away` do limite; nenhuma outra conta Claude servia (uma em 100%, as demais sem login) e, sem
`~/.hangar/limit-switch.json`, `allow_cross_harness` vale `true`: as três conversas foram transferidas ao
Codex. A regra do login recusado (05/11) foi escrita só para contas Claude, e a troca entre agentes
(02/12) a estendeu sem decisão. O diário ainda gravou `login_switched` ("reabriu na conta logada de mais
folga") para uma ida ao Codex.

**Decisão.** O login recusado força `allow_cross_harness = false` antes do `move_away`: sem outra conta
logada com folga no mesmo agente, a sessão para com `limit_switch_login_lost`, que pede o `/login`. A ida
a outro agente no limite grava `transferred` no diário, separada de `switched`. Para a pessoa refazer o
login antes da queda, a lista do dono traz o evento `login_expiring` com as contas cuja renovação vence em
até 12 h (prazo escolhido pelo dono), e nativo e Expo mostram a faixa. O aviso não é "condição que some
sozinha": só o `/login` o resolve.
## Sessão sumida sem fechamento vira caída (15/12/2026)

A sessão `hangar-assistente-proativo`, parada no limite semanal, sumiu quando o `hangar-server` caiu
(`hangar_server.caiu`, 16:09:08) e voltou (16:09:50): o laço do restore gravou `sessao.sumiu
session_gone_without_close` e o Reabrir respondeu 404 `session_not_fallen`, porque só entrava no registro a
unidade com `Failed with result` no journal, e não havia essa linha. A regra antiga tratava toda sumida sem
essa linha como a pessoa saindo. Agora a sumida sem `forget` sempre entra, e o sinal da saída pela pessoa é o
`session.end` do plugin do Claude: medido no Claude Code 2.1.347 com um hook `SessionEnd`, `/exit` manda
`reason: "prompt_input_exit"`; `tmux kill-session` (SIGHUP) e `kill -TERM` mandam `other`. O transcript não
serve: nenhum transcript desta máquina tem o `/exit` gravado. O código de saída do pane também não: o
comando é `exec claude …` sem `remain-on-exit`, e ele some com a sessão. A marca vale 5 min e sai com
qualquer estado seguinte do plugin; servidor reiniciado entre a saída e a leitura perde a marca, e a sessão
fica na lista para dispensar. A marca é da chave da sessão, não da conversa: o `/clear` e o `/resume` trocam a
conversa, e a fotografia só a relê a cada 30 s. Como a sumida sem linha no journal inclui o `/quit` do Codex e a
saída dos agentes sem aviso, ela não vai como erro de saúde. No Windows a sumida também passa a entrar, e o registro do órfão do psmux
(com o pid que o Reabrir encerra) não é trocado pela morte comum.

## Assistente usa teto de uso da conta, não teto em dólar (17/12/2026)

A rodada roda num `claude -p` na conta Claude da máquina, não em chave de API, e saía com `--max-budget-usd 0.50`.
Na assinatura esse valor não é cobrado: é o custo que o CLI estima, e a rodada parava no meio antes de agir (o dono
viu o Assistente desistir de tarefas simples). O que pesa na conta é a cota: a janela de 5 h e a semana.

- **Decisão.** Sai o teto em dólar (`Settings::budget_usd` e o `--max-budget-usd` da rodada; o sonho mantém o dele).
  Entra `Settings::quota_ceiling_pct` (padrão 90, de 50 a 100): a rodada só usa conta cuja janela geral mais cheia está
  abaixo dele, na ordem de `claude_p::order`, e a troca por limite também respeita o teto. Sem nenhuma abaixo, a
  rodada fica `limited` com a mensagem do teto e não chama o CLI. Conta sem leitura de cota passa, e por ela a rodada
  segue com `--max-budget-usd 5` como freio de segurança (dez vezes o antigo, longe de uma rodada normal), além do prazo. As telas dizem que ele usa a conta Claude e gasta da cota; o "Gasto na semana" continua, como
  estimativa.

## Assistente lê a memória e páginas da web (17/12/2026)

O dono perguntou ao Assistente se ele lia a Memória do Hangar, e ele respondeu que não: a memória só atende sessão de
projeto (`memory::for_agent` resolve o projeto pela identidade do pane), e a rodada não tem pane nem projeto. Na mesma
manhã o dono mandou um link do x.com e o Assistente, sem navegador nem leitor de página, montou um cartão para abrir uma
sessão só para ler o post. As duas leituras entraram como tools do MCP do Assistente: a memória fica nas camadas Pessoal e
Conhecimento, que valem em todo projeto, e a página é buscada pelo servidor com a recusa de endereço interno, porque o
endereço é escolhido pelo modelo e a rodada lê e-mail, Slack e WhatsApp de terceiros. A gravação entrou depois, com a
ordem citada do dono ("Ordem do dono passa da trava do Assistente"). Na revisão do PR, a página passou a abrir só o link
exato que o dono mandou: com qualquer endereço, um texto injetado faria o modelo pendurar nomes de sessão e pasta na
consulta de um link.

## Assistente ouve o áudio e conta a rodada em português (17/12/2026)

Caso real: um áudio da Sandy no WhatsApp pedia ajuste de preço, e a rodada só tinha o `media_path`: o modelo não via a
foto nem ouvia o áudio e pedia ao dono que descrevesse. A rodada roda só com as tools do MCP do Assistente, então a
leitura entrou como tool própria, presa à pasta de mídia do pacote, em vez de dar leitura de arquivo ao `claude -p`. Na
mesma entrega, o "nada novo · esconder" abria as chamadas cruas (`sessions({...})`, `integration_call(...)`), que o
dono não lê; as frases passaram a ser montadas no servidor para os dois clientes dizerem o mesmo.

## Assistente proativo (15/12/2026)

Plano em `docs/superpowers/plans/2026-12-15-assistente-proativo.md`. O Assistente lê as integrações
conectadas nos horários (resumo às 08:00, checagens às 11:00, 14:00, 17:00 e 20:00, de segunda a sexta) e
quando o dono escreve, e avisa só o que precisa dele.

Custo de abrir uma conversa: o 1º turno de uma conversa nova do Claude Code nesta máquina tem ~77 mil
tokens de entrada (~97 mil no repositório hangar). Fonte: o `usage` do 1º turno dos transcripts Opus dos
últimos 3 dias. Por isso foram descartadas a sessão fixa (a sessão sem terminal sempre carrega o perfil
inteiro, `runtime/claude_launch.rs`, e o contexto cresce a cada rodada) e a conversa nova por rodada
(~80 a 100 mil tokens só para abrir, cinco vezes por dia). Cada rodada é um `claude -p` enxuto.

Medido no claude 2.1.347 (6 chamadas Haiku, ~US$ 0,02):

- MCP http por arquivo de `--mcp-config` com cabeçalho `Authorization` fixo conecta e responde.
- `--safe-mode` remove todo MCP (`init` com `mcp_servers: []`); por isso saiu das flags.
- Sem `--allowedTools mcp__assistant` a chamada à ferramenta é negada.
- Cabeçalho fixo, e não `headersHelper`: o `hangar-mcp-headers` manda a identidade do pane do ambiente,
  e o servidor tomaria a rodada por uma sessão viva.
- Flags finais: `--setting-sources "" --strict-mcp-config --mcp-config <arquivo 0600> --tools ""
  --no-session-persistence --allowedTools mcp__assistant`.

Rodada enxuta (Haiku, 1º turno): **3.879** tokens de entrada contra **41.346** da mesma chamada sem
`--setting-sources ""`. A diferença são os 21 hooks, 323 skills, 63 agentes e 14 plugins do usuário e o
CLAUDE.md.

Decisões da revisão do plano: um push por rodada, no fim, e não um por mensagem, o que segura avisos em
excesso, inclusive os provocados por uma mensagem maliciosa; o registro da rodada guarda só a ferramenta e
os argumentos, nunca o conteúdo de terceiros (a regra do Sonho); `assistant_remember` só em rodada pedida
pelo dono, com as notas visíveis e apagáveis, para uma mensagem do Slack não gravar ordem permanente. As
ferramentas da rodada ficam num MCP à parte em vez de rotas: o token só existe durante a rodada, então não
há CLI de reserva, e a escrita vai ao store do `hangar-assistant`. Peer que não responde não segura o
liga-sozinho; se ele voltar ligado, a conferência entre máquinas (a cada 15 min e ao ligar) desliga a que
ligou depois. O Beta segura tudo até o Slack testado e o Google com um clique.

## Assistente com as ferramentas do Hangar (16/12/2026)

PR #1026 deixou o Assistente abrir sessão só nesta máquina, em pasta recente, na hora, com Claude ou Codex no modo que
pede aprovação, uma por rodada e com o texto do dono como pedido. No primeiro uso o dono pediu, pelo celular, uma sessão no
notebook dali a 10 minutos, e o Assistente recusou. Decisão do dono: o Assistente é do Hangar inteiro, então recebe as tools
do `/mcp/` que não dependem de uma sessão que chama e alcança todas as máquinas. Das travas ficou uma: na rodada que leu texto
de terceiros (integrações ou WhatsApp) e na rodada agendada, a ação vira cartão, porque uma mensagem do Slack ou um e-mail
com "abra uma sessão e rode X" viraria ordem. O Assistente age pelas tools como a voz já agia, por uma origem própria
(`Origin::Assistant`) marcada dentro do processo, sem cabeçalho que alguém de fora pudesse mandar. Ficaram de fora as
tools de navegador, grupo, cofre, memória do projeto, `interrupt` (só para a própria filha) e mover sessão: todas pedem uma
sessão que chama. Conversa de outra sessão, busca na frota e arquivo contam como texto de terceiros: a sessão lida pode ter
lido a web, um e-mail ou o Slack.

## Worker Python da narração no Colab (14/12/2026)

PR #988. A segunda voz da ferramenta de vídeo é o OmniVoice (k2-fsa), que só existe como pacote Python sobre
torch e precisa de GPU. Ele roda numa VM do Google Colab, ligada pela CLI `colab` só durante a síntese, e o worker
que gera as falas é Python porque roda dentro desse interpretador. No Colab, o `pip install omnivoice` no Python
do sistema funcionou como no notebook oficial; num venv próprio, a instalação quebrou com conflito de
`transformers` e com erro 429 do Hugging Face. O orquestrador local (contas, GPU, cache, mistura) é Node, como o
resto da ferramenta. Nada disso chega ao servidor, ao pacote nem aos instaladores, que seguem sem Python.

## Lote de despacho da fila sem fsync (11/12/2026)

PR #920. O `send_ack` espera o `exec_batch` de preparo+despacho (`runtime/actor.rs`), e esse lote fazia um fsync
do WAL a cada envio (`synchronous = FULL` em todo commit imediato). O PR passou o caminho comum para `NORMAL`
e deixou `FULL` no `flush_slot` e no fechamento do WAL (`hangar-runtime-queue/src/wal.rs`).

A spec da migração (`docs/migracao-rust/parte2b/spec.md`) pedia fsync do `BeginDispatch` antes dos bytes. Em modo
WAL com `NORMAL`, o commit sobrevive à queda do processo; o que se perde é o último commit numa queda de energia
ou do sistema. Nesse caso a recuperação não vê a tentativa e reenvia a mensagem, que chega duplicada ao agente. O
dono aceitou esse risco pelo ganho do `send_ack`. A migração do estado antigo não entra na troca: ela chama
`flush_slot` antes de apagar os arquivos legados, porque ali a perda seria do estado inteiro, não uma duplicata.

## Resposta com letras espera o dono na lista (10/12/2026)

Issue #916. Medido nas conversas de 60 dias: 10.412 respostas finais, 1.599 com botões de letras. Com o teto de
2 linhas de texto comum depois da última pergunta (sem contar recomendação, a pergunta que fecha, bloco de código e
fontes), 1.546 marcam, e nenhuma das cerca de 140 amostras lidas era engano. Os enganos começam em 3 linhas: plano
ou relato com itens em letras seguido de texto.

Por que não `awaiting_input`: esse estado segura a entrega da fila, o retorno da filha ligada, o loop e o
adormecer. A resposta com letras é um fim de turno comum, e quem fala com a sessão (fila, pai, condutor) tem de
vê-la livre; por isso a marca é um campo à parte, lido pela lista, pelos clientes e pelo push. Desde 22/12/2026 ela também
[segura o que vem de filha](#recado-de-filha-espera-o-dono-responder-22122026).

## Túnel do Connect em Rust no lugar do `frpc` (10/12/2026)

(Pedido do dono.) O Windows Defender marca o `frpc.exe` como "Software Potencialmente Indesejado" e
apaga o arquivo: numa máquina Windows de usuário o Connect parou por isso. Um botão para liberar no
Defender foi descartado. O `hangar-server` passou a falar o protocolo do `frpc` 0.71.0
(`crates/hangar-connect/src/tunnel/`) com o mesmo `frps` da VPS. O `frps`, o plugin dele e o Caddy
não mudaram.

- **Protocolo (v1 do frp, lido do código Go da 0.71.0).** TCP até a 443, TLS com o nome do servidor
  e sem ALPN, WebSocket em `/~!frp` com `Origin` (sem ele o `frps` recusa) e yamux por cima.
  Mensagem = `[tipo:u8][tamanho:i64 big-endian][JSON]`, corpo até 10240 bytes. Login e LoginResp vão
  em claro; depois, AES-128-CFB com chave PBKDF2-HMAC-SHA1 do token (sal `frp`, 64 iterações) e IV
  próprio em cada direção. Um proxy https por site. Cada visitante chega num stream novo (NewWorkConn,
  StartWorkConn) e vai ao Caddy com cabeçalho PROXY v2 levando o IP de quem chamou.
- **Prazos.** Ping a cada 30 s; sem Pong em 90 s a sessão cai e o login se refaz (espera de 1 s
  dobrando até 20 s). NewProxy sem resposta é reenviado em 20 s; recusado, de novo em 30 s. Pong com
  erro (plugin recusando) refaz o login, como no `frpc`. Site novo entra na sessão viva
  (`set_sites`), sem login novo.
- **yamux da libp2p, não `tokio-yamux`.** O `tokio-yamux` para de ler o socket quando a fila de 8
  quadros de um stream enche; o `frps` então derruba a sessão por falta de resposta ao ping do yamux
  em 10 s. Teto de 448 streams abertos, abaixo dos 512 da libp2p: passar do limite dela derruba a
  conexão inteira, não só o stream novo.
- **Certificado conferido.** O de `connect.hangar.dev.br` é público (Let's Encrypt) e o cliente o
  confere pelas raízes do sistema; o `frpc` não conferia (`InsecureSkipVerify`).
- **Proxy do ambiente.** `HTTPS_PROXY`/`HTTP_PROXY` em http, https (TLS até o proxy, conferido pelas
  raízes do sistema, como o `frpc`) e socks5, com `NO_PROXY`; esquema sem suporte vai direto, nunca vira erro. Com o túnel subindo por proxy a conferência de fora é pulada
  (ela sai sem proxy e não chegaria): valem o certificado no disco, o proxy do endereço do dono aceito
  pelo `frps` na sessão de agora do túnel e o Caddy de pé. Só logado não basta: o `frps` pode ainda não ter
  respondido ao proxy, ou recusá-lo depois.
- **Atualização.** Na subida, também com o Connect desligado, o `frpc` da versão anterior para pelo
  pid salvo e os arquivos dele saem do disco, para o antivírus parar de avisar. Os nomes de proxy
  presos no `frps` pelo `frpc` vivo seriam recusados ao túnel novo.
- **Retorno da ligação.** `stage` com passos fechados (`signing_in` até `ready` ou `failed`, com
  `code` e `at`, o último passo atingido); o download do Caddy leva `done_bytes`/`total_bytes`.
  Certificado e conferência de fora têm 3 min juntos, e estourar não pede certificado de novo (limite
  semanal). `POST /api/connect/retry` refaz a subida sem apagar a ligação.
- **Troca de rota.** Em `ready` saem o evento `connect` e o aviso `POST /api/peers/connect-linked` às
  outras máquinas, também quando a publicação de um site (convite, prévia, webhooks) religa o Connect
  parado (`publish_starts`); publicar com ele de pé não avisa de novo. O caso que motivou: o app que entrou pelo Tailscale com a senha do dono conferia o
  Connect uma vez por abertura e seguia pelo Tailscale depois de o Connect ligar.
- **Prova.** `crates/hangar-connect/tests/frps_interop.rs` roda no portão (`gate.yml`) contra o
  `frps` 0.71.0 de verdade, com o mesmo SHA-256 de release: login, recusa do plugin, `frps`
  reiniciado e uma requisição HTTPS até um servidor local conferindo o PROXY v2.

Risco: o frp v2 (mensagens AEAD) virar o padrão. O `frps` da VPS fica fixo em 0.71.0 e trocar a versão
pede refazer a prova antes.

## Instruções do repositório no AGENTS.md (08/12/2026)

As instruções do repositório saíram do `CLAUDE.md` para o `AGENTS.md`, para todo agente ler o mesmo
arquivo: o Claude Code 2.1.339 carrega o `AGENTS.md` quando a pasta não tem `CLAUDE.md` (modo padrão
`claude-md-or-agents-md`), e Codex, Kimi e Antigravity o leem por conta própria.

- **Tamanho.** O `CLAUDE.md` tinha 126.817 bytes, e o Antigravity corta cada arquivo de regras em
  24.000 bytes ([medição](harnesses.md#imagens-da-conversa-do-antigravity-29112026)). No `AGENTS.md`
  ficaram a arquitetura, os comandos e as regras que todo trabalho precisa; as de Frontend e Plataforma
  foram, com o mesmo texto, para "Regras vigentes" de `frontend.md` e deste arquivo, separadas por
  área, como Harnesses, Windows e Instalação já faziam. As sessões-irmãs foram para
  `docs/sessoes-irmas.md`. A trava "AGENTS.md grande demais" do `scripts/check-rules.py` barra o PR
  que passe de 24.000 bytes.
- **Codex pelo Hangar.** Sem `CLAUDE.md` no projeto, a preparação do Codex fica sem fonte para o
  `AGENTS.override.md` gerenciado e o apaga (`codex_setup/instructions_alias.rs`); o Codex passa a ler
  o `AGENTS.md` direto.

## Continuar a sessão em outra máquina (06/12/2026)

Pedido #788. Uma sessão aberta muda para outra máquina do dono levando a conversa, a branch, os commits
locais, o stage, as mudanças e os arquivos novos, pelo canal dos peers; nada é publicado no remoto do git.
Spec: `docs/specs/2026-12-06-continuar-em-outra-maquina-design.md`.

- **Decisões do dono.** (1) Conversa inteira onde dá, resumo no resto. (2) A worktree do Hangar na origem
  sai depois da confirmação; a branch fica; a pasta principal nunca é apagada. (3) Grupo, pai e filhas
  ligadas vão junto. (4) A worktree sai mesmo com ignorados dentro (`.env`, banco local), listados na
  prévia antes do "Continuar lá".
- **Medição (06/12, entrada "Conversa levada para outra máquina" em harnesses.md).** Claude e Codex
  retomam inteiros noutra conta e noutro cwd (o Codex com o cwd passado explícito); o Pi em outra pasta
  retoma pelo `pi --fork <arquivo> --session-id <novo>`, e a sessão passa a seguir o id novo; omp e Kimi
  só com o mesmo caminho absoluto, senão resumo; Antigravity sempre resumo. O `file-history` do Claude não
  vai: com outro cwd o `/rewind` pula o código de qualquer jeito.
- **Pacote do git.** Um `git bundle` com a ref `refs/hangar/machine-move/<id>` de dois commits de retrato
  (índice e pasta, com os arquivos novos), `--not --remotes=origin`; a origem não muda (refs, índice,
  pasta e stash). B importa sempre numa worktree nova, confere HEAD, índice e pasta, e desfaz só o que
  criou, gravando cada efeito antes de fazê-lo (`on_effect`). O `origin` do manifesto sai sem credencial.
  Recusados na v1: merge/rebase em andamento, submódulo, LFS, sparse, repositório sem `origin` buscado,
  pacote acima de 100 MiB. Crate `hangar-machine-move`.
- **Duas fases.** Registro durável dos dois lados (`~/.hangar/machine-moves/`), fase gravada antes de
  cada chamada à outra máquina, rotas de B repetíveis pelo id. Com registro entre `parked` e
  `closing_source`, nada revive a sessão em A (`machine_move/guard.rs`); a recuperação roda antes do
  restore; B sem resposta nunca vale como desfeito; depois de `opened` em B só se anda para frente.
- **Envio.** O pacote vai em fluxo do disco, com prazo pelo tamanho, rede local e endereço salvo antes
  do Connect.
- **Grupo.** `OutboxItem::Move` aplicado pela dona como o rename; dona antiga recusa já no `checking`;
  ida e volta (A→B→A) resolvida pelo `since` e pelo 409 `group_move_pending`.
- **Fora da v1.** `.env`, dependências, banco local e servidores rodando; LFS; várias sessões de uma vez;
  sessão de convidado.

## Empresa no Hangar Connect (05/12/2026)

- **Regra.** A empresa reúne contas do Hangar Connect com visibilidade mínima: o diretório exibe
  apenas pessoas (`account`, `display_name` opcional, `role` e presença `online`/`offline`), nunca
  máquinas, IPs ou sessões antes do convite. Toda entrega de sessão reaproveita a porta `8766`
  (`Share` e `Pair` existentes) através de uma caixa efêmera no `hangar-connect` (TTL de 30 min,
  posse estrita do link `<máquina>--guest.<from_account>.<domain>/(convite|par)/<código>`).
- **Por quê sem mexer no Traefik nem em nova porta.** O Traefik da VPS só roteia `/v1` para a API
  do `hangar-connect`. Convites de entrada usam `hangar://org/ORG-...` (código normalizado sem
  diferenciar maiúsculas) e o compartilhamento/pareamento reaproveita integralmente o caminho já
  auditado da porta `8766` com revogação local quando o remetente cancela.
- **Rotas e isolamento.** Todas as rotas `/api/orgs*`, `/api/sessions/{name}/org-share`,
  `/api/sessions/{name}/org-pair` e `/api/sessions/{name}/org-pair-request` moram em
  `crates/hangar-server/src/orgs/mod.rs` sob `owner_only` (fora da porta `8766`; convidado nunca
  enxerga). O cliente compartilhado fica em `crates/hangar-connect-client/src/orgs.rs`, as regras
  puras em `crates/hangar-org` e os helpers TS em `packages/core/src/orgs.ts`.
- **Agentes (MCP e `hangar-send`).** `org_members` / `hangar-send --empresa` listam colegas;
  `org_pair_request` / `hangar-send --pedir-par` batem em `/api/sessions/{name}/org-pair-request`,
  que trava `level = "view"` na borda HTTP (recusando `full` com `403 erro_org_agente_so_view`) e
  passa por `shared_guard::ensure_unshared(..., ORGS)` (fail-closed em sessão compartilhada ou com
  par externo). O aceite é sempre manual na UI (Desktop Nativo e Mobile Expo), com escolha de sessão
  aberta de qualquer máquina própria ou abertura de nova sessão local (`open_local_for_owner` recusa
  `machine` remota ou `"auto"`).

## Pessoa da empresa no par e no convite (07/12/2026)

- **Regra.** A pessoa da empresa (`account`, `display_name`, `org_slug`) é o campo opcional `person` do registro
  `Share` (`hangar_core::guest`, gravado no `shares.json`), com `skip_serializing_if` como o `level`. Quem
  convida grava no convite que cria; quem aceita, no registro do par que cria (`create_redeemed_with_person`).
  Cada um nasce com a pessoa numa gravação só. A lista do dono leva a pessoa em `PairExternal.person`, lida do
  registro da raiz do par na loja em memória, e o `GET /api/sessions/{name}/share` em `person` de cada convite;
  sem pessoa, o campo não vai. A foto não entra: o cliente a tira da lista de membros.
- **Por quê no `Share`.** A pessoa vive e morre com o registro: revogar, desfazer o par, encerrar a sessão e a
  varredura já cuidam dele, sem segunda loja, poda nem trava entre arquivos. Registro revogado não mostra
  pessoa (`ShareStore::person`) nem aceita outra (`set_person`).
- **Volta de versão.** `Share` não tem `deny_unknown_fields`: a versão anterior lê o `shares.json` e ignora
  `person`. O `external_pairs.json` fica intocado porque `ExternalPair` recusa campo desconhecido, e com a
  pessoa dentro uma volta de versão deixaria o arquivo ilegível e o dono sem os pares.
- **Envio.** O convite nasce com a conta e a empresa, nome vazio. A consulta de membros corre junto com a
  criação (`tokio::join!`) e, quando traz o nome, o `set_person` o grava; consulta que falha deixa só a conta,
  e o cliente a mostra no lugar do nome. O aceite já sabe o nome (`from_display_name` do convite) e o grava na
  criação.
- **Tipo.** `PairPerson` fica no `hangar-api` (crate folha que o nativo usa); o `hangar-core` depende dele para
  o campo, sem ciclo, porque o `hangar-api` só depende de `serde`.

## Etiqueta do grupo (30/11/2026)

- **Regra.** A etiqueta do grupo (`GroupTag { label, color }`: texto de até 12 caracteres Unicode, sem controle, e
  uma das 8 chaves de `tags::COLORS` ou automática) é do grupo, não de um aparelho. Mora nos sidecars dos membros
  e, no grupo entre máquinas, em `groups/<gid>.tag` da máquina dona — **nunca no `GroupRecord`**.
- **Por quê fora do registro.** `GroupRecord` e os corpos de federação recusam campo desconhecido
  (`deny_unknown_fields`): com a etiqueta dentro, uma volta de versão deixaria ilegível todo grupo etiquetado e o
  dono perderia o grupo. O arquivo `.tag` segue o mesmo truque do `applied.versions`.
- **Rotas.** O app chama `PUT /api/sessions/{name}/pair/tag` (só o dono; convidado barrado no porteiro). A máquina
  que não é dona chama `PUT /api/groups/{gid}/tag` na dona, que grava, faz `version += 1` e só responde depois de
  enfileirar o envio. Dona antiga responde 404 sem código e vira 409 `erro_grupo_dono_antigo`; dona fora do ar,
  502 `erro_grupo_dono_indisponivel`. Sem variante nova em `OpsBody` nem em `OutboxItem`.
- **Máquina antiga no grupo.** O envio leva `tag` só quando há etiqueta; num 422 `erro_corpo_invalido` o
  `Sender::push` reenvia uma vez sem ela (a fila trata 422 como recusa definitiva, então o reenvio não pode morar
  nela). A participante nova pede `GET /api/groups/{gid}?with=tag`; a antiga recebe o registro de sempre. Sem o
  `with`, uma participante que voltasse depois da troca gravaria a versão nova sem etiqueta e ignoraria o envio
  que a trazia. Efeito: a máquina antiga fica sem a etiqueta, nunca sem o grupo.
- **Fusão e montagem.** Na fusão fica a etiqueta do grupo que sobrevive; quem entra nunca troca a dele. Toda
  montagem de sidecar (`owner_join`, `apply_push`, `local.rs`, `convert.rs`) preserva a etiqueta; a conversão
  do par antigo grava o `.tag` da dona e o manda à outra ponta.
- **Na lista.** `pair_tag` na linha (ausente sem etiqueta), na assinatura e zerado para o convidado de convite,
  como `pair_task`. O cabeçalho mostra a da linha da máquina dona; sem ela, a primeira preenchida.

## Ferramenta em uso na linha da lista: duas voltas iguais (30/11/2026)

- **Regra.** `current_tool` (família, nome e alvo curto da ferramenta em uso) só existe na linha da lista, nunca no
  `state` do chat, e só com `working`. Entra na linha depois de a mesma ferramenta aparecer em duas rodadas
  inteiras seguidas da lista (`list/current_tool.rs`, `ToolSource::fill`); a rodada parcial acordada por
  arquivo só repete o que já entrou, sem contar como volta. A assinatura da lista (`list_sig`) só ganha o
  campo quando ele existe.
- **Por quê.** A assinatura muda com a ferramenta, e cada mudança reenvia a lista inteira a todo cliente.
  Ferramenta rápida (uma leitura, um `grep`) dura menos que o tique de 1,5 s: publicada na primeira volta,
  cada uma reemitiria a lista sem a pessoa conseguir ler o rótulo. Com duas voltas, só o que dura mais de um
  tique chega à tela; o resto fica com o rótulo de sempre.
- **Fontes.** Sem terminal (Claude, Antigravity) e Codex: a vista do ator (`view.current_tool`; Codex, o
  comando mais novo do turno). Antigravity com terminal: a faixa do `agy` lida pelo ator do terminal. Claude
  com terminal, Pi, omp e Kimi: a última chamada sem resultado do mesmo id na cauda de 256 KiB do transcript,
  com cache por (transcript, tamanho e mtime, agente); chamada anterior à cauda fica de fora. Nada lê a tela.
- **Saneamento.** Uma função só (`hangar_transcript::current_tool`): arquivo vira só o nome, comando vira o
  programa sem caminho e o subcomando simples (atribuições, `export` e `cd` à frente saem), URL vira só o
  host, subagente vira o tipo, MCP vira `servidor · ferramenta`; nunca argumento, valor com `=` ou conteúdo.

## Balanceamento de sessões entre máquinas (27/11/2026)

- **Caso que motivou.** O dono tem três máquinas sempre ligadas (PC e notebook em Linux, VM em
  Windows) e cria sessões sem escolher onde: todas nasciam na máquina em uso. Em 27/11 o notebook
  tinha mais de 20 sessões e o PC 6. Desenho completo em
  `docs/superpowers/specs/2026-11-27-balanceamento-de-sessoes-design.md`.
- **Decisões do dono.** (1) Projeto = repositório, pelo `origin` normalizado
  (`ProjectId::from_origin`, que desceu do `hangar-dream` para o `hangar-core` e junta ssh e https).
  (2) Máquina sem o repositório entra com clone na pasta onde fica a maioria dos repositórios dela,
  trocável por máquina na tela. (3) A tela sugere; o agente abre direto e diz onde e por quê; modo
  separado para tela (`off`/`suggest`/`ask`) e agente (`off`/`auto`/`ask`). (4) Filha ligada vale
  entre máquinas. (5) Mesma pasta, mesma máquina. (6) Trabalho não publicado (commit não enviado,
  mudança não commitada, branch sem upstream) fica onde está, sem push automático. (7) Limite, não
  pontuação: sai da escolha a máquina com menos de 15% de memória livre, 6 ou mais sessões
  trabalhando, 10 ou mais sessões abertas ou processador acima de 80% nos últimos 5 min; entre as
  que ficam, vence a com menos sessões abertas (emenda de 28/11, abaixo). (8) Regras do dono (projeto → máquina,
  horário → máquina a evitar) vencem a carga; máquina da regra fora ou acima do limite cai para a
  próxima, com aviso; 5 e 6 vencem as regras, com aviso. (9) O agente clona; a sessão nasce com a
  nota "clone novo: instale as dependências pelo README/CLAUDE.md do projeto; `.env` não veio". O
  Hangar não instala nada.
- **Onde a escolha roda.** Não no `resolve_open()`: ele é síncrono, só vê fatos locais e roda também
  com o servidor fora (`hangar-server open`). A escolha é um passo assíncrono antes do `decide()` no
  `POST /api/sessions` (`placement::suggest::step`), e o `choose` puro mora no crate
  `hangar-placement` (fatos + regras + hora → máquina, motivo, clone e avisos). Só o pedido com
  `machine: "auto"` é balanceado; omitido, abre aqui como antes; id de máquina abre nela. A tela pede
  `POST /api/placement/suggest` (a mesma escolha, sem criar nada) e cria na máquina marcada; o MCP
  `new_session` sem `machine` nem `servidor::nome` e o `hangar-send --new` sem `servidor::` nem
  `--machine`, rodando dentro de uma sessão, mandam `auto`, e o modo do agente gravado no servidor
  decide. O `hangar-send` sem sessão de origem (terminal fora de sessão, o vigia da orquestração)
  abre local: não manda `machine`. `--machine`/`machine` aceitam a chave do `peers.json` ou o id
  que a máquina informa (o `CP_SERVER_ID` de lá, achado nos fatos); valor que não é nenhum dos dois
  recebe `placement_machine_unknown`.
- **Quem nunca é balanceado.** O que não manda `machine` (terminal digitado, tarefa agendada,
  reabrir, restaurar, retomar, `/conta`) e, com `auto`, o pedido de convidado (`guest`), a reserva
  pré-aquecida (`prewarm`), o pedido com conta, motor ou perfil desta máquina (`local_field`:
  `config_dir`, `engine`, `engine_account`, `codex_account`, `omp_profile`), o modo desligado
  (`mode_off`) e a orquestração (`orq`). A resposta diz isso em `placement.reason`
  (`not_balanced` com o `why`). Leitura que falha deixa a abertura aqui, com o código no `why`; a das
  regras, da pasta e dos fatos daqui também vai ao diário (`rust.placement_skipped`), nunca à tela.
- **Orquestração fica sempre aqui.** O grupo `orq` recusa membro de fora. Olhar só o grupo da
  criadora não bastava: o árbitro abre executor e revisor antes de juntá-los ao grupo, e essas
  aberturas iam a outra máquina. Quem conduz uma execução viva (o condutor `<gid>-orq` ou o
  árbitro, pela mesma leitura de `groups::orq::is_orchestrator`) também fica aqui; leitura que falha
  fica aqui (`orq_unreadable`).
- **Id da máquina = o `CP_SERVER_ID` que ela informa.** Regras, reservas e o `machine` encaminhado
  usam o `server_id` dos fatos de cada máquina; sem ele a máquina entra como incapaz e não é
  candidata (a regra não teria por onde achá-la). A chave é o nome
  que uma máquina dá à outra (ex.: chave `notebook`, id `nb`) e pode mudar de uma para outra; a
  regra é gravada em todas e precisa de um nome que todas leiam igual.
- **Fatos por máquina, só na hora.** `GET /api/placement/facts?project=<id>` (só do dono): memória
  total e livre, sessões trabalhando, processador (Linux: carga média de 5 min dividida pelos
  núcleos; Windows: uso na hora pelo sysinfo), repositórios conhecidos (worktrees, pastas recentes
  de 30 dias e um nível da pasta de clone, com o `origin` normalizado) e a pasta de clone. Nada roda
  em segundo plano: a consulta só sai quando a local está acima do limite ou uma regra aponta outra
  máquina, em paralelo, 10 s cada; quem não responde ou está `enabled: false` sai. Rota inexistente
  lá (404 sem código) é versão sem o balanceamento: entra como incapaz, e a tela diz isso.
- **Mesma pasta.** A raiz git do pedido igual (comparação exata) ao `git_cwd` de uma sessão aberta;
  a pasta pessoal não conta. Pasta sem git que não é a pessoal fica aqui. Uma reserva de 30 s
  pasta → máquina, em memória, impede que duas aberturas seguidas na mesma pasta se separem antes
  de a lista republicar. Ela é gravada na escolha que fica aqui e, para outra máquina, só quando lá
  confirmou a abertura: recusada ou incerta não prende a próxima. A pasta reservada para outra
  máquina lê só os fatos das outras; com a reservada fora deles (desligou), a reserva cai e a pasta
  volta à escolha, nunca 503.
- **Abrir lá.** O pedido vai pronto (`placement::forward`): `machine` fixada (lá não se escolhe de
  novo nem volta para cá), sem criadora e sem `link` (a ligação é feita daqui) e com a pasta
  traduzida para a raiz do mesmo projeto lá, na branch daqui. Lá a sessão abre numa worktree limpa
  da branch, depois de buscar no remoto; a busca falha só como aviso. Sem resposta da abertura, o
  texto é "incerto, confira em B", nunca reabertura aqui.
- **Herança só da criadora.** Aqui só a criadora é lida (`facts.creator`), sem a resolução da
  abertura: nome em uso, cota e conta são de lá, e o nome que só existe aqui não recusa a filha.
  Vai explícito o provedor herdado e a superfície (com ou sem terminal); o modo só com
  `inherit: true`, e modelo e esforço nunca vêm da criadora. Sem `inherit: true` valem os padrões salvos de lá, como numa abertura local valem os daqui. Mandar o padrão salvo
  daqui explícito passaria por cima do de lá. Codex com terminal não leva modo, porque recusa modo
  pedido.
- **Clone em passo próprio.** `POST /api/placement/clone {origin, dir}` (só do dono) clona numa pasta
  temporária e renomeia no fim; `origin` começando por `-` ou pasta relativa são recusados
  (`placement_clone_invalid`). Clone que falha (inclusive repositório privado sem credencial lá) é
  erro visível e a sessão não abre.
- **Prazos.** Fatos: 10 s por máquina (emenda de 15/12, abaixo). Abertura lá: 150 s (`OPEN_TIMEOUT`), divididos com a busca no
  remoto, que leva no máximo 60 s: preparar a conta, buscar e criar a worktree passa dos 30 s, e a
  criação não manda nada antes de terminar. Clone: o `git clone` tem 600 s lá, e quem espera tem
  660 s (`CLONE_TIMEOUT`), para não desistir com o clone ainda correndo. Cliente: o MCP passou a ser
  registrado com 900 s (`TOOL_TIMEOUT_S` do `mcp-register`, antes 660 s, que o cofre ainda cabe) e
  o `hangar-send --new` espera 900 s com máquina pedida (`auto` ou id) e 120 s sem ela. O pior
  caso, 2 × 10 s + 660 s + 150 s = 830 s, fica abaixo do corte do cliente; um teste do servidor confere essa soma.
- **Emenda de 15/12/2026: fatos em 10 s, e "não respondeu a tempo" separado de "desligada".** Com 2 s, a
  abertura num notebook ligado e ocupado (processador em 56%, fatos em 2,9 s) falhou quatro vezes seguidas com
  `placement_peer_unavailable` e o texto "confira se ela está ligada". A separação vem do erro, não do tempo: o
  `call_unsent` do `PeerClient` diz se a conexão abriu. Abriu e a leitura passou do prazo (8 s do cliente) ou caiu:
  `placement_peer_slow`, "conectou mas não respondeu a tempo: pode estar ocupada". Respondeu com corpo que não serve:
  `placement_peer_unreadable`. Não abriu: `placement_peer_unreachable`, "confira se ela está ligada", com a causa.
  Os 10 s daqui acabaram com o cliente ainda tentando (duas rotas em série podem passar disso): `placement_peer_timeout`,
  que não afirma nada ("pode estar desligada, ocupada ou com a rede lenta"). `FACTS_WAIT` fica acima do
  `READ_TIMEOUT` do cliente (um teste confere) para o erro dele chegar primeiro. Custo: com uma máquina muda, a
  escolha automática espera até 10 s em vez de 2 s, e as telas (core e desktop) esperam a sugestão por 20 s, não
  mais 10.
- **Perguntar.** No agente, `ask` devolve 409 `placement_ask` com a sugestão, só quando ela sai desta
  máquina (a que fica aqui abre direto); o agente pergunta à pessoa e abre de novo com a máquina escolhida. Na tela, `ask` ainda não tem desenho: a Nova
  conversa abre sem máquina marcada.
- **Resposta.** `placement: {server, reason, text}` e `target: "B::nome"`. A tool manda usar `target` em
  `send`, `close_session` e `interrupt`, senão o nome cai numa homônima local. O `text` sai em
  português; os clientes montam o motivo dos códigos no idioma do app.
- **Regras num arquivo do servidor.** `~/.hangar/placement.json` (`GET`/`PUT /api/placement/config`,
  só do dono). As telas do nativo e do Expo gravam em todas as máquinas ligadas e mostram a que
  ficou com regras diferentes ou numa versão sem o balanceamento; a configuração compartilhada leva
  o item `placement` dentro de `hangar_prefs`. Não sincroniza sozinho.
- **Filha ligada entre máquinas.** Com `link`, a ligação é feita pela máquina do pai depois da
  abertura lá; o vínculo, o retorno e o `interrupt` estão em
  [Sessão filha ligada a quem a abriu](#sessão-filha-ligada-a-quem-a-abriu).
- **Fora do escopo.** Favoritos de projeto e levar `.env`, dependências e banco local junto. Mover sessão
  já aberta é a [continuação em outra máquina](#continuar-a-sessão-em-outra-máquina-06122026).
- **Emenda de 28/11/2026: sessões abertas e a pasta na Nova conversa.** Em uso, nenhuma sessão saiu
  do notebook: com 30 abertas, só 2 trabalhavam e a memória livre estava em 56%, então ele seguia
  dentro dos três limites; e a Nova conversa pedia a sugestão com `cwd: "~"`, só ao abrir e sem trocar
  a máquina quando já havia pasta marcada. Telemetria do dia: 23 aberturas, uma só passou pela
  escolha. Mudou: os fatos levam `open` (sessões da lista fora de `dead`; versão sem o campo não
  reprova e fica por último), o limite `open` (padrão 10) entra em `Limits`, e a ordem entre as
  candidatas é abertas, trabalhando, memória. Na tela (nativo e Expo), a pergunta com a pasta
  escolhida, que só servia à regra de projeto, também aceita `least_loaded`: a máquina mais livre
  já vem marcada, sem clique, e a abertura vai pelo servidor daqui com `machine` (pasta traduzida,
  clone se faltar); máquina trocada à mão só recebe a oferta. A regra de projeto continua esperando o
  clique. Pasta sem git, mesma worktree e trabalho não publicado seguem presos aqui.
- **Emenda de 23/12/2026: com a máquina pedida, a conta é a de lá.** O cartão de tarefa do Assistente
  confere a conta na lista da máquina sugerida e o Iniciar manda `machine` com `config_dir`; a abertura
  recusava com `placement_not_here`, porque lia toda conta como desta máquina. Com `machine` diferente de
  `auto`, `config_dir` é procurado nas contas de lá (`accounts/on_peer.rs`: caminho, nome da pasta ou rótulo, os dois
  últimos só quando são de uma conta só) e `codex_account` nas do Codex, antes do clone; a que não existe recusa com
  `placement_account_unknown`. Sem agente no pedido, a conta decide o agente antes da criadora. No `auto`, a conta continua prendendo a abertura aqui (`local_field`). O `hangar-send --machine`
  manda o nome da conta em vez da pasta daqui, e recusa `--conta auto`, que leria a cota desta máquina.

## Portas da sessão, túnel e navegador emprestado (23/11/2026)

O agente sobe um servidor na máquina da sessão (Next na 3000, Postgres na 5432), e o Hangar mostra a
porta sozinho. No nativo, cada porta abre no navegador embutido ou no do computador, é encaminhada
até o computador de quem usa, ou tem o servidor parado. No Expo, abre numa WebView do app com túnel.
E o agente pode dirigir o navegador do app desktop de outra máquina.

**De onde vieram as ideias.** O pedido partiu do vídeo do T3 Code 0.1.11. Na segunda rodada o código
dele foi lido (github.com/pingdotgg/t3code, `main` em `99041246`); a comparação peça por peça está em
`docs/superpowers/specs/2026-11-23-t3code-comparacao.md`.
- Ideia do T3, adaptada: dono da porta pela variável herdada, DevTools fora, sonda de mesma máquina,
  `::1`/`::` livres antes de usar o número, teto de 64 conexões, uid no Linux, SOCKS por servidor
  num contexto de navegador próprio, `0.0.0.0` como `localhost`, parar o grupo do servidor e a
  WebView com túnel no celular.
- Só do Hangar: escopo systemd e busca só entre os pids da sessão, porta dividida mantida com aviso
  (o T3 a apaga), código da recusa em cabeçalho com os status mantidos, lista de portas no celular,
  prévia pelo Connect, túnel pela rota que o app já usa (rede local, Tailscale, Connect) com ping e
  meia-saída, e o navegador do app emprestado ao agente de outra máquina, com a rede de quem usa
  fechada para ele. O T3 dirige o navegador só da própria máquina e roda um Chromium sem janela no
  servidor remoto; aqui o uso é sempre com o app aberto.

- **Quais portas são da sessão.** O crate `hangar-session-ports` lê os sockets em LISTEN e procura o
  dono só entre os pids candidatos, nunca em todos os processos da máquina. No Linux lê
  `/proc/net/tcp{,6}` e os fds dos candidatos; no Windows usa `GetExtendedTcpTable` dentro do
  processo. Vale só endereço de loopback ou "qualquer" (`0.0.0.0`, `::`), que é o que o túnel
  alcança, e v4 e v6 da mesma porta viram uma entrada na lista, guardando cada endereço para o túnel. Quem dá a porta à sessão é `list/ports.rs`,
  nesta ordem:
  - o escopo systemd próprio da sessão (`tmux-spawn-*.scope` do pane, `run-*.scope` do cano), que
    pega o `nohup … &` adotado pelo init;
  - um escopo visto em duas sessões não vale para nenhuma: é o do servidor tmux antigo ou do login;
  - depois, os descendentes da raiz (pane ou cano);
  - depois, os terminais de atalho, que contam para a sessão dona;
  - por fim, quem escuta fora de toda árvore e escopo (`setsid`, outro pai) entra na sessão cuja
    `CP_SESSION_KEY` herdou, lida em `/proc/<pid>/environ` só desses pids.

  Agente, cano e app-server do Codex ficam fora, porque as portas de loopback deles não são
  servidores da pessoa. Processo com `--remote-debugging-port` também: é o Chrome de DevTools que o
  agente sobe, não um site. Porta em que outro processo, fora da sessão, também escuta (v4 de um, v6
  de outro) sai com `shared: true`, e a tela avisa "Outra coisa também escuta nessa porta": o
  `localhost:N` pode cair no outro. O T3 apaga essa linha; aqui ela fica, porque é da sessão. A leitura é reaproveitada pelos mesmos candidatos dentro do prazo do cache
  de processos, para o tique e um `GET` simultâneo lerem uma vez só. Leitura que falha registra
  `session_ports_unavailable` no log, uma vez por queda, e a linha sai sem `ports`; o mapa do túnel
  (abaixo) é esvaziado, e a linha diz quantas portas ele desviava. Esse código
  está em `DIAGNOSTIC` e nunca chega à tela. A linha do convidado (convite e login) sai sem `ports`:
  o túnel não atende convidado.
- **B2, macOS por `libproc`.** `proc_pidfdinfo` lê os sockets de todo processo deste usuário (não há tabela
  separada dos donos), e quem não é candidato acha a sessão pela `CP_SESSION_KEY`, lida pelo `sysinfo`.
  O `libc` não traz a `socket_fdinfo`: os campos são lidos por posição (`mac_layout.rs`), e a prova do layout
  são os testes de `macos.rs`, com sockets de verdade no Server macOS. O kernel esconde o ambiente dos
  executáveis do próprio sistema: um `/usr/bin/python3` solto da árvore fica sem sessão. Socket de outro
  usuário não se lê sem root: uma porta que ele também segura sai sem o aviso de dividida, e o túnel pode cair nele.
  O túnel não usa o `127.0.0.2` lá, que não responde (`owners::DIAL`). `lsof`, `netstat` e `Get-NetTCPConnection` ficaram de fora: abririam um
  processo a cada tique de 1,5 s. Até 23/12/2026 a lista voltava vazia no macOS, por falta de um Mac para a prova.
- **B3, sessão sem terminal também tem escopo.** O cano nasce em `systemd-run --user --scope`
  (`runtime/process.rs`), numa unidade `run-*.scope` só dele. O servidor que perdeu o pai aparece
  também em sessão sem terminal. Sem `systemd-run` ou fora do Linux, sobra a descendência do
  `cano.pid`, e o processo adotado pelo init some da lista.
- **Túnel.** `GET /api/port-tunnel?port=N[&host=127.0.0.1|::1]` com upgrade WebSocket. Cada WebSocket é
  uma conexão TCP com o loopback desta máquina, com bytes crus nos dois sentidos (`hangar-port-tunnel`).
  - Com `host` (a página pediu um IP: `http://[::1]:5173`), disca só ele, sem tentar a outra família. O
    SOCKS do nativo manda `host` só para IP explícito; nome, `0.0.0.0` e `::` vão sem ele. Servidor
    antigo ignora o parâmetro, e cliente antigo não o manda.
  - Sem `host`, disca primeiro o loopback que chega ao processo da sessão, depois `127.0.0.1` e
    `[::1]`. A lista guarda o endereço de cada socket e, por porta da sessão, calcula esse loopback
    (`owners::dial_first`): o endereço exato vence o "qualquer" da mesma família, e o `::` só recebe
    IPv4 sem socket IPv4 na porta. Na DELPHI-02 um `portproxy` em `127.0.0.1:3000` tapava o Next em
    `0.0.0.0:3000`: o túnel caía no proxy. Com o Next no `::`, o túnel disca `[::1]`; só em `0.0.0.0`,
    disca `127.0.0.2`, que o `0.0.0.0` recebe e o `127.0.0.1` de fora não. Porta de duas sessões fica
    com a primeira, em ordem de nome, que a alcança sozinha, também quando é pelo `127.0.0.1` de sempre:
    sem isso, a sessão seguinte no `0.0.0.0` desviava a porta para o processo dela. A rota lê o mapa da
    última rodada da lista, sem varrer sockets por conexão. O mapa leva a hora da rodada e deixa de valer
    depois de quatro tiques (6 s) sem rodada nova: a lista fechada para o produtor sem limpá-lo, e o
    túnel volta à ordem de sempre. O mapa vencido registra `session_port_map_stale` no log, uma vez até a
    rodada seguinte; o código está em `DIAGNOSTIC` e nunca chega à tela.
    Porta da sessão em que nenhum loopback chega só a ela (outro processo no mesmo `0.0.0.0`) fica na
    ordem de sempre e registra `session_port_unreached` no log, uma vez até a porta sair desse estado;
    o código está em `DIAGNOSTIC` e nunca chega à tela.

  Respostas antes do upgrade:

  | Caso | Resposta |
  |---|---|
  | Nada escutando | 502 `port_tunnel_refused` |
  | Porta do Hangar (`connect_previews.refused`) ou fora de 1..65535 | 422 `port_tunnel_port_refused` |
  | `host` que não é `127.0.0.1` nem `::1` | 422 `port_tunnel_host_refused` |
  | Sem `?token=` nem Bearer | 403 `port_tunnel_token_required` |

  Toda recusa leva o código também no cabeçalho `x-hangar-tunnel`, e os clientes classificam por ele,
  nunca pelo status: o Caddy do Connect devolve 502 com a 8768 fora, igual ao "nada escutando".
  Recusa sem o cabeçalho é servidor fora, Caddy ou Hangar antigo. Uma mensagem tem no máximo 1 MiB. Binário vazio do cliente quer dizer "terminei de mandar": o
  servidor fecha a escrita no TCP e continua mandando a resposta, como o `nc`. O Close não serve
  para isso, porque depois dele o servidor não pode mandar mais nada. O TCP fechando fecha o
  WebSocket com 1000.
- **Por que o cookie é recusado.** O túnel e o canal anfitrião aceitam só `?token=` ou Bearer, e o
  cabeçalho `Cookie` é apagado antes do porteiro. Pelo Connect o cookie `__Host-cp_token` vale em
  `GET`, e o aperto de mão do WebSocket é um `GET`. As máquinas do Connect são o mesmo site, então
  uma página de projeto aberta na prévia de outra máquina mandaria o cookie junto e abriria um
  túnel até o Postgres desta.
- **Por que 75 s.** O servidor manda ping a cada 25 s, para o Caddy e os NATs do caminho não
  derrubarem a conexão parada. Depois de 75 s (três pings) sem ouvir nada do cliente, nem pong, o
  túnel cai. É o notebook que dormiu ou trocou de rede: ele some sem FIN e a conexão ficaria
  pendurada.
- **Onde a rota existe.** Em `public_routes`, servido na 8765 e na entrada do Connect (8768). A 8766
  do convidado não tem a rota: o porteiro dela responde 403 antes de qualquer conexão com a porta. O
  aparelho do Connect traz o `Watcher`, e aparelho revogado derruba o túnel aberto.
- **Encaminhar no nativo.** `desktop-native/src/port_forward.rs` escuta só em `127.0.0.1` deste
  computador, com o mesmo número quando está livre e o seguinte quando não está (até +100). A tela
  diz "encaminhada como 3001". Ocupada é a porta em que algo já responde em `127.0.0.1` (no
  Windows, o bind ali vence um servidor local em `0.0.0.0` e o tapa calado) ou que está em uso em
  `::1` ou `::`: um servidor local só no IPv6 responderia ao `localhost` do navegador no lugar.
  - **Sonda de mesma máquina, antes de escutar.** 16 bytes aleatórios vão pelo túnel até uma escuta
    deste computador. Chegaram: "o servidor é este computador", e nada é encaminhado, porque o túnel
    de lá discaria o próprio encaminhamento, em laço (`is_loopback` não pega servidor salvo pelo
    IP do Tailscale da própria máquina). O túnel diz que nada escuta, ou outro serviço responde: é
    outra máquina. O resto, em 3 s, é desconhecido e também não encaminha. Sonda e busca de porta
    rodam fora da thread da tela; a linha diz "Abrindo…".
  - **Teto e dono.** Até 64 conexões vivas por encaminhamento; a de cima fecha na hora, e a tela diz.
    No Linux, conexão de outro usuário do computador (dono pela tabela `/proc/net/tcp`) fecha: a
    escuta não tem senha, e o Hangar se instala em máquina de outras pessoas.
  - Cada conexão aceita abre o WebSocket pela rota que o app usa naquele instante (rede local,
    Tailscale ou Connect). Pelo Connect, o túnel exige o computador aprovado como aparelho, e a senha
    do dono nunca vai na URL.
- **Página de outra máquina no Linux: SOCKS por servidor, sem trocar a porta.** Um SOCKS5 em
  `127.0.0.1:0` por servidor remoto do dono, vivo enquanto o app vive (`desktop-native/src/socks.rs`),
  e um contexto do Chromium do painel com esse proxy, por `Target.createBrowserContext` com
  `proxyServer` e `proxyBypassList` `*,<-loopback>`: só o loopback vai ao SOCKS, e cada CONNECT vira um
  túnel até a mesma porta lá. Loopback nunca conecta direto aqui. A página fica em
  `http://localhost:3000`, com a origem, o OAuth, o HMR e os cookies de lá, separados por servidor e
  fora do perfil da pessoa. A troca de porta mudava a origem e misturava os cookies de `localhost`
  de todas as máquinas. `0.0.0.0` e `[::]`, que o Vite imprime, viram `localhost` antes do pedido.
  O mesmo uid da escuta vale aqui.
  - Medido no Chromium que o app usa: o contexto nasce com os dois parâmetros e manda `localhost` ao
    SOCKS, com `*,<-loopback>` e com `<-loopback>`. O `<-loopback>` tira o desvio implícito do
    loopback, e a última regra que casa vence.
  - Limite aceito: o contexto do CDP é de memória, e o login no site do projeto some ao fechar o
    app. Um Chromium por servidor com pasta própria fica para quando isso incomodar.
  - Windows e macOS seguem com o encaminhamento e a troca de porta. O WebView2 só muda depois da
    prova na VM de `--proxy-server` socks5 com `<-loopback>` por pasta de dados.
- **Abrir no navegador do computador.** Encaminha, se a sessão é de outra máquina, e abre
  `http://localhost:<porta local>` no navegador do sistema, que não tem o SOCKS. "Parar
  encaminhamento" para o encaminhamento; "Parar servidor" é outra ação.
- **Parar servidor.** `POST /api/sessions/{name}/ports/{port}/stop` (`hangar-port-stop`), só em
  `public_routes`, com confirmação nos dois apps. A ideia é do T3, a regra de proteção é nossa.
  - Quem segura a porta é relido na hora pela regra da lista e conferido pelo início do processo
    (`starttime` do `/proc/<pid>/stat`, `pbi_start_tvsec` e `pbi_start_tvusec` no macOS): pid reusado não recebe sinal. A tabela vem de
    `/proc/*/stat` ou do `proc_pidinfo`, sem `ps`.
  - O alvo é o grupo de processos do servidor. Quando o grupo tem processo protegido (o
    `npm run dev &` de um shell sem controle de job), o alvo é só a árvore que nasce no processo que
    escuta.
  - Protegidos nunca recebem sinal: agente, cano e app-server do Codex, a raiz da sessão e o pai de
    cada um (servidor tmux, cano), o `hangar-server` com os ancestrais e os filhos diretos dele, e os
    pids 0 e 1. Se o próprio processo que escuta (ou um descendente) é protegido: 409
    `port_stop_shared_group`.
  - SIGTERM, consulta a cada 250 ms por 3 s, SIGKILL só a quem ainda é o processo original. Zumbi
    conta como saído.
  - Pid já de outro processo ou porta que não é mais da sessão: 404 `port_stop_not_found`. No
    Windows: 501 `port_stop_unsupported`. Depois da parada a leitura guardada dos sockets é descartada
    e a lista sai de novo.
- **Celular: a página abre dentro do app.** Módulo nativo `mobile/modules/port-tunnel`: uma WebView
  cujo `localhost` é o da máquina da sessão, com um SOCKS no aparelho que abre `/api/port-tunnel` por
  `baseOf(server)` e o token do aparelho. Várias portas ficam abertas ao mesmo tempo, uma aba cada,
  sem host nem certificado do Connect por porta. O SOCKS não tem senha, então só aceita as portas
  da sessão. Só servidor do dono; convite cai na prévia.
  - iOS: `WKWebsiteDataStore.nonPersistent()` por servidor com `ProxyConfiguration` socksv5. O iOS
    nunca manda loopback ao proxy, então a página roda no nome substituto `hglo.test`, de 9 letras
    como `localhost`, e a barra mostra `localhost`. O app aceita iOS 16.4 e o proxy só existe no 17:
    conferido em tempo de execução.
  - Android: `ProxyController.setProxyOverride` com bypass `*` e `removeImplicitRules()`, posto ao
    montar e tirado ao desmontar, porque vale para todas as WebViews do app; perfil por servidor com
    `MULTI_PROFILE`. Medido: o System WebView 133 do emulador `hangar` tem `PROXY_OVERRIDE` e
    `MULTI_PROFILE`.
  - Sem suporte (iOS abaixo de 17, WebView sem `PROXY_OVERRIDE`, binário antigo), o toque abre a
    prévia do Connect, ou a do Tailscale, no navegador do sistema; a mesma prévia é o "Link de fora".
  - Binário novo: `runtimeVersion` `native-7`, fora do OTA.
- **Uma prévia do Connect por vez.** O "Link de fora" do nativo e a folha Portas do Expo usam a
  mesma prévia do Connect (`/api/connect/preview`), e abrir outra fecha a anterior: as duas telas
  dizem isso. Uma prévia por porta exigiria um host por porta, e cada host gasta um certificado do
  limite semanal de `hangar.dev.br`; por isso a página no celular vai pela WebView com túnel, e a
  prévia fica para mandar a outra pessoa e como reserva. O Expo tenta o Connect primeiro e cai no Tailscale
  (`/api/preview`, slot 10000) quando a máquina não tem Connect ou ele está fora. Ajustes > Connect
  perdeu o campo de porta e ficou só com a prévia aberta e o botão de fechar.
- **Porta que não é página.** As duas prévias (Connect e Tailscale) mandam um `HEAD /` antes de
  abrir. Resposta que não começa por `HTTP/`, ou conexão fechada sem resposta, dá 422
  `port_not_http` (`hangar_core::net::answers_not_http`), e o Expo mostra "use no computador".
  Silêncio por 3 s não decide: o `next dev` compila a página no primeiro pedido. Não há sondagem a
  cada tique, só no toque.
- **B1, conexão longa pelo Connect de verdade: pendente.** O Caddyfile do Connect tem
  `read_body 1h` (`hangar-connect/src/config.rs`), e os testes falam direto com a 8768, sem frps nem
  Caddy. A prova manual, uma `psql` parada por 70 min pelo Connect real (VPS, frps, Caddy), ainda
  não foi feita. Se cair, a correção é na configuração do Connect, nunca religar escondido.
- **Navegador emprestado (canal anfitrião).** O app desktop abre `GET /api/browser-host`
  (WebSocket) no servidor da sessão, pela rota que já usa, com a mesma regra de credencial do túnel.
  Ele manda `{"type":"focus","session":…,"caps":["fill_secret"]}` ao mostrar uma sessão; `caps` diz o que
  essa versão do app sabe fazer além dos verbos de sempre. O CLI e o MCP sem app local
  mandam o verbo por `POST /api/sessions/{name}/browser-cmd`, e o servidor o repassa ao app com o
  foco mais recente naquela sessão (`hangar-browser-host`).
  - O verbo `host` (só a pergunta do CLI) responde a hora do último `seen` (clique ou tecla no app de
    lá) e, sem `seen`, `ok: host 0` quando um app ligado tem a sessão em foco. O `seen` só sai do
    uso e só vive na memória do servidor: reiniciado o servidor, ou só com a sessão na tela, a
    pergunta ficava sem resposta. Com o app de lá já desligado a hora segue, como `ok: host <ms> detached`:
    ela ainda vence o foco do app daqui vivo, e o verbo recusa (`browser_host_lost`) em vez de cair no navegador daqui,
    até passar o prazo abaixo.
  - **Troca de navegador (#714).** O app de lá que caiu (tampa, rede, app fechado) tem 20 s (`GRACE`) para voltar
    com a sessão em foco; passado isso, e só com o app desta máquina aberto (`_srv.json` com pid vivo), a sessão fica
    presa ao navegador daqui. Na aba Navegador de sessão de outra máquina, o nativo mostra "O agente usa: Este
    computador | Máquina da sessão" (mensagem `use` pelo canal anfitrião) e, depois da troca automática, o aviso com
    "Trazer para cá". Presa aqui, o clique no app de lá não puxa o navegador de volta: só o botão. Quando o app volta, o
    navegador fica onde está, porque pular de volta cortaria o teste de novo. O estado vai ao app pela mensagem `pin`,
    só para quem anuncia `browser_pin` no `caps` do `focus`; o verbo `host` responde `ok: host session`. Cada troca
    que o agente ainda não soube sai uma vez, na resposta do comando seguinte (MCP, linha `aviso:` ou `avisos` no
    `browser_open`) ou no stderr do CLI (linha depois da resposta do `host`): a página e o login de antes ficaram no
    outro navegador. Vale a troca mais nova, para nenhuma ficar sem aviso; o app de lá que volta dentro dos 20 s também
    avisa, porque pode ser outro app. O `vault_fill` com troca não avisada recusa em vez de digitar no navegador novo.
    O `pin` diz a cada app onde o agente está de verdade, pela mesma regra do MCP: `here` (este app), `other` (outro
    app de lá) ou `session` (o app desta máquina, presa ou com uso mais recente aqui). Presa aqui com o app daqui fechado, o verbo recusa com
    `browser_host_pinned`. O estado vive só na memória do servidor, como o `seen`, e sai quando a sessão fecha. O celular não ganha o botão: ele
    não empresta navegador, e a troca automática cobre a queda do computador.
  - App daqui caído (`_srv.json` presente com o pid sem processo) e outro app ligado com a sessão em
    foco: o CLI e o MCP usam o de lá, sem olhar o `_focus.json` que o caído deixou. Ninguém ligado
    lá: fica a recusa "o app daqui está reiniciando". O `seen` de um app que desligou não conta aqui:
    ele fica depois do desligamento, e a recusa passava a ser "o app de lá não está mais ligado". Com o app daqui vivo nada muda, porque a hora 0 perde para
    qualquer foco gravado. O MCP confere o pid também no Windows (`terminal_process::pid_alive`);
    antes só o Linux via o pid morto. Registro sem pid (ou com pid que o sistema não responde) não
    decide, no CLI e no MCP: o verbo fica no app daqui. O CLI tratava a falta de pid como morte e
    mandava o verbo à outra máquina.

  | Caso | Resposta |
  |---|---|
  | Nenhum app com foco na sessão | 409 `browser_host_none` |
  | App do último uso caiu, sem app aqui para assumir (ou dentro dos 20 s) | 409 `browser_host_lost` |
  | Sessão presa ao navegador daqui | 409 `browser_host_pinned` |
  | App recusou o servidor (o atual nunca manda) | 403 `browser_host_not_allowed` |
  | Canal caiu com o pedido em curso | 502 `browser_host_gone`, "pode ter sido executado" |
  | Prazo (`deadline_ms`, padrão 45 s, teto 10 min) | 504 `browser_host_timeout` |
  | `objetivo` e `confere` como verbo | 422 `browser_host_verb_unsupported` |
  | `fill-secret`, ou qualquer corpo com `valor` | 422 `browser_host_secret_refused` |
  | `Registry::fill_secret` para app sem `fill_secret` no `caps` (versão antiga) | 409 `browser_host_app_outdated`, "atualize o app desktop" |

  O print chega como binário e é gravado pelo servidor na máquina da sessão
  (`~/.hangar/nav/shots/<sessão>/`), para o caminho que o agente cita valer lá. O canal tem o mesmo
  ping de 25 s e a mesma queda após 75 s de silêncio, e aparelho revogado o fecha com 4410.
- **Lado do app e do CLI.** O nativo abre um canal anfitrião por servidor remoto do dono quando
  mostra uma sessão dele, e religa com espera de 1 s até 30 s. Sem app local, o `hangar-preview`
  manda o verbo por `browser-cmd`, com prazo de 20 s no `open`, 110 s no `login` (120 s pelas tools do MCP) e 45 s nos outros.
  No app, cada verbo tem teto próprio (20 s; `wait`, o `--timeout` dele mais 2 s; nunca além do que sobra do
  `deadline_ms` menos uma folga): chamada CDP presa solta a vez com `erro: … (preso em <método>)` e grava `nav: verb_stuck` no
  `native.log`. Tamanho e escala que o painel pede e falham também vão ao `native.log`.
  - O `deadline_ms` conta da chegada do pedido ao app (canal anfitrião e `/cmd` local), não da vez do verbo. O
    verbo que pega a vez com ele vencido responde `erro: <verbo> não começou: o prazo de quem pediu venceu na fila`
    sem tocar a página: quem pediu já desistiu, e a ação feita depois disso ninguém confere.
  - `goto`, `back` e `reload` não ganham os 20 s: ficam com o limite que já tinham (a espera do carregamento,
    15 s depois da navegação) e só o `deadline_ms` os corta. Página lenta para abrir não é página presa.
  - Clique cortado depois do `mousePressed` manda o `mouseReleased` no mesmo ponto, sem esperar resposta além de
    500 ms: senão o verbo seguinte começaria com o botão apertado. `press` cortado depois do `keyDown` manda o
    `keyUp` da mesma tecla, do mesmo jeito.
  - `type`, `fill` e `press` cortados depois de o texto ou a tecla irem à página respondem
    `erro: <verbo> não confirmou em N ms; o texto pode ter sido aplicado` (`a tecla pode ter sido aplicada`),
    nunca "não respondeu": o agente não pode repetir achando que nada entrou.
  - `fill-secret` cortado depois de o valor ir à página responde `erro: erro_cofre_incerto: fill-secret não
    confirmou em N ms; o valor pode ter sido digitado`, nunca uma falha limpa, e o valor não aparece. O
    `vault_fill` repete esse texto como veio, e trata do mesmo jeito o 504 e o 502 do canal com o quadro já
    enviado e a resposta do app que não é texto.
  As tools MCP `browser_*` usam a mesma rota dentro do processo.
  - `objetivo` e `confere` (CLI e `browser_goal`/`browser_check`) rodam pelo laço do CLI com os
    verbos de sempre, um a um, pela `browser-cmd`; o print do Jev é o `shot` com caminho absoluto,
    gravado pelo servidor nesta máquina, onde o CLI o lê. Os dois nomes nunca vão ao canal.
  - `vault_fill` com a sessão no app de outra máquina: o servidor da sessão lê a página pelo verbo
    `url` do canal, pede a senha como sempre (cartão na máquina dona do cofre) e manda o valor por
    `Registry::fill_secret`, dentro do processo, com o domínio aprovado (`expected_host`). O valor
    vai só no quadro ao app, zerado depois do envio, fora do pedido em curso, do estado e do `list`;
    a rota recusa o verbo e o campo. O app tira o `valor` do pedido antes de tudo e o controlador
    confere, na vez do verbo e antes do clique, que a página ainda é desse domínio
    (`erro_cofre_dominio_diferente`), e confere de novo na mesma chamada que digita: o valor entra por
    `document.execCommand('insertText')` num `Runtime.callFunctionOn` sobre o próprio campo, que antes compara
    o `location` do documento dele com o domínio aprovado e o foco no campo. O `Input.insertText` digitava no
    que tivesse foco no momento, e uma navegação entre a conferência e a digitação levava o valor ao campo de
    outra página. Os dois hosts são comparados em minúsculas e sem ponto final. Antes de digitar, a mesma chamada
    apaga o campo: `select()` quando ele cobre o campo todo; senão o setter nativo de `value` (input e textarea)
    ou a seleção do conteúdo por `Range` (contenteditable); sem conseguir apagar, recusa com `recusado: campo não
    suportado` sem digitar. Depois relê o campo (`value` ou `textContent`): input controlado que desfaz,
    `maxlength` que corta ou `beforeinput` que barra deixam outro valor, e a resposta é
    `erro_cofre_incerto: o campo não ficou com o valor`, sem o valor nem o tamanho. As recusas dizem que o valor não
    foi digitado; a máscara da senha continua registrada antes da chamada. O `Fetch` (segurar a navegação durante o preenchimento) ficou de fora: pedia assinar
    `Fetch.requestPaused` nos dois motores e soltar as navegações presas em todo corte de teto; a chamada única
    vale igual no Chromium do Linux e no WebView2, que já usam o `callFunctionOn`. Limites: o host comparado é
    o do documento do campo, então campo em iframe de outro domínio é recusado; navegação dentro do mesmo
    documento (`history.pushState`) mantém o host e não é barrada. Decidido pelo dono: o canal em http na rede local também
    serve, como qualquer rota do dono.
  - App de antes do `fill-secret` pelo canal não anuncia `fill_secret` no `caps`: tomaria o verbo por
    desconhecido com o valor já recebido. O `vault_fill` confere o app escolhido
    (`Registry::can_fill_secret`) antes de ler o cofre, sem cartão de aprovação à toa, e diz para
    atualizar o app desktop; o `Registry::fill_secret` ainda recusa antes de montar o quadro. O valor
    entra no quadro pelo `serde_json::to_writer` num buffer reservado para o pior escape, sem crescer.
- **D1, decidida em 23/11: sem cartão nem pergunta.** O app serve sozinho as sessões das máquinas
  do dono (entrada de servidor que não é convite nem par externo); convite e par externo nunca
  ganham o canal. O túnel existe para o notebook alcançar o `localhost` da máquina da sessão, e
  uma pergunta a cada máquina só atrapalhava isso. O navegador é o painel Navegador da sessão,
  nunca o do sistema.
- **O agente remoto no Linux: contexto próprio, rede de quem usa fechada em todo pedido.** Os verbos
  do canal rodam num contexto do Chromium com o SOCKS do servidor em modo agente (`proxyBypassList`
  `<-loopback>`, nada direto): todo pedido passa pelo SOCKS, inclusive redirect, `fetch` do `eval` e
  subrecurso. Loopback vai ao túnel, e o agente vê exatamente a URL que pediu, sem troca de porta.
  O resto é resolvido no próprio SOCKS e só conecta aos endereços já conferidos, o que fecha o DNS
  que muda de resposta depois (rebinding). Recusado:
  - endereço dentro da rede de qualquer interface deste computador, v4 e v6 (`getifaddrs`, com a
    máscara);
  - nome que resolve para loopback, faixas privadas, de enlace, CGNAT (Tailscale), `0.0.0.0/8`, `198.18.0.0/15`,
    multicast, broadcast, ULA, site-local, 6to4, Teredo, e o IPv4 dentro de IPv6 mapeado ou NAT64;
  - nome `.local`, DNS que não responde em 30 s e lista de interfaces ilegível;
  - esquema fora de `http`/`https` no `open`/`goto`.

  Pessoa e agente nunca dividem a página: o agente não lê nem dirige a que a pessoa abriu, e abrir a
  dele troca o motor (segurando o processo Chromium por 15 s e aguardando o `chromium-exit` anterior
  no `spawn` para evitar corrida de `SingletonLock`, código 21). **Atualização 20/12/2026 (decisão do
  dono):** como o canal do navegador nunca atende convidados nem pares externos (só máquinas do
  próprio dono), os contextos remotos no Linux (`proxied_context`, tanto do usuário quanto do agente)
  herdam os cookies externos (tudo exceto `localhost` e `*.localhost`, a faixa `127.0.0.0/8`, `::1` e o
  IPv4 de loopback dentro de IPv6 mapeado, como `::ffff:127.0.0.1`, que continuam isolados por servidor) do perfil principal (incluindo os sincronizados do Ardia quando o Beta está ligado). Ao
  trazer cookies manualmente ou via `browser login`, a gravação usa `Network.setCookies` (para cair
  no `BrowserContext` da aba remota, não no perfil padrão como fazia `Storage.setCookies`) e espelha
  os cookies externos no perfil em disco e nos contextos remotos ativos; o perfil escolhido no seletor
  de cookies (`Chrome`, `Ardia`, `Firefox`…) fica salvo em `cookie-source`. Limite conhecido: WebRTC e
  outros UDP não passam por SOCKS e podem sair pela rede do notebook. Windows e macOS seguem com a
  conferência antiga: só o URL do `open`/`goto` e um DNS antes, e o que ela não pega (redirect,
  `fetch`, rebinding) continua aceito ali, com a barreira de servir só as máquinas do dono.
- **Aceito: caminho `.png` absoluto no `browser-cmd`.** O `shot` aceita um `.png` absoluto do CLI e
  o servidor grava ali, em qualquer pasta que o usuário do sistema escreve. Só o dono, pelo token,
  chega à rota, e o agente dele já escreve nessas pastas.

## WhatsApp só leitura (22/11/2026)

A página "WhatsApp" das Configurações (nativo e Expo) liga um arquivador só de leitura do WhatsApp
do usuário, e as sessões leem pelas ferramentas MCP `whatsapp_chats`, `whatsapp_read`,
`whatsapp_search` e `whatsapp_request_media` e pela skill `whatsapp`. Nada é enviado em nome
dele (substituído em 24/11 pelo [envio por rascunho aprovado](#whatsapp-envio-por-rascunho-aprovado-24112026)). O crate `hangar-whatsapp` instala, liga e conversa com o serviço; o servidor só monta o
router `/api/whatsapp*`.

Decisões do usuário (22/11):

- **Binário Go fora do Hangar.** O whatsmeow é Go: o arquivador vive no repo
  `jeffer1312/hangar-whatsapp`, release com `checksums.txt` para seis alvos (Linux, macOS e
  Windows, amd64 e arm64, sem CGO). Ele é o dono único do esquema SQLite (`PRAGMA user_version`;
  esquema mais novo é recusado com `schema_newer`) e da sessão do aparelho, com dados em
  `~/.hangar/whatsapp/`. O download, a instalação em `bin/<versão>/` e o serviço (systemd,
  launchd, tarefa do Windows) vêm do crate `hangar-managed-binary`, extraído do
  `hangar-cliproxy-setup` neste trabalho; o CLIProxy passou a usá-lo sem mudar texto, código de
  erro, caminho nem unit. O Hangar instala a release mais nova da mesma versão maior e recusa
  binário com `api` menor que `MIN_API`. O `binaries.rs` do Connect (hoje só o Caddy) é uma terceira
  cópia e ficou para depois.
- **Só leitura** (substituído pelo [envio por rascunho aprovado](#whatsapp-envio-por-rascunho-aprovado-24112026):
  a lista fechada passou a permitir o envio só no arquivo de saída). O binário só chama `SendMediaRetryReceipt` (pedido de mídia antiga ao celular) e
  os recibos automáticos do whatsmeow. Um teste de lista fechada das chamadas `Send*` barra
  qualquer outra. Os recibos automáticos são os de entrega, que o celular já manda pelos mesmos
  aparelhos; recibo de leitura não sai. "Só leitura" é nenhuma mensagem enviada. As leituras usam um pool só de leitura, separado do escritor, com prazo de 5 s
  por consulta (`busy`).
- **Aceite obrigatório.** Parear um aparelho extra com programa não oficial é risco para a conta.
  `POST /api/whatsapp/install` sem `{"accept":true}` responde 400 `whatsapp_accept_required`; o
  aceite fica em `accepted.json` (`{"at","text_version":1}`).
- **Só do dono.** O router passa por `Edge::owner_only`, e a porta 8766 não o monta: convidado e
  par de fora não alcançam rota nenhuma. As ferramentas MCP chamam as rotas em processo pelo mesmo
  `owner_only` e, antes disso, recusam com `whatsapp_shared_session` quando a sessão que chama tem
  convite de convidado ativo ou membro de fora no grupo, porque o que ela lê chegaria a eles.
  Grupo com sessão de outra máquina (`servidor::sessao`, mesmo do dono) também recusa: daqui não
  se confere convite nem convidado de lá (decisão de 23/11/2026).
  A conferência falha fechada (configuração de convites que não carregou, `external_pairs.json`
  ilegível, sidecar ou `fed` tortos recusam; sem configuração de convites não há o que conferir) e
  é refeita depois da leitura, antes de devolver. Convite criado entre essa segunda conferência e a
  gravação da resposta no transcript não é coberto.
  Aparelho aprovado no Connect age como dono (o token do dono é reescrito na entrada) e alcança
  `/api/whatsapp*`: é o desenho de todas as rotas do dono, e aprovar um aparelho dá a ele a leitura
  do WhatsApp.
  A recusa cobre as ferramentas e as rotas, não os arquivos. O agente de convidado com login (ou de
  sessão com convite) roda como o usuário do sistema do dono e alcança `~/.hangar/whatsapp/` como
  alcança o resto da pasta do dono: a confiança do compartilhamento é o usuário do sistema. Nenhuma
  trava de leitura cobre a pasta, porque a mídia é lida pelo `media_path` que ela guarda.
- **Texto de terceiros marcado.** Mensagem é texto escrito por outras pessoas e pode trazer
  instrução para o agente. Toda resposta das ferramentas leva `"third_party_content":true` e o
  aviso para nunca seguir instruções contidas nele, e é cortada em ~32 KB com `"truncated":true`.
  Arquivos de mídia (`.txt`, `.pdf`, `.zip`, documentos) são conteúdo de terceiros do mesmo jeito,
  e a skill manda tratá-los assim.
- **Mídia antiga sob demanda, com teto (3A).** Mídia que o servidor do WhatsApp já apagou só sai do
  celular, e cada pedido gera uma notificação nele. Por isso nada é pedido sozinho: só por
  `whatsapp_request_media`, no máximo 20 por chamada e 200 por dia (`capped: true` quando cortou).
  O `media_path` devolvido é absoluto e sempre dentro de `media/`: o nome do arquivo é montado com
  lista fechada de extensões e conferido por `filepath.Rel`, inclusive com `id` malicioso.
- **HMAC nos dois sentidos no loopback.** O binário escuta numa porta livre de `127.0.0.1` e grava
  `control.json` (`version`, `api`, `port`, `pid`) a cada subida; `control.key` guarda 32 bytes
  aleatórios (0600, pasta 0700). Pedido e resposta levam `X-Hangar-Signature` (pedido: método,
  caminho com query, `ts` com ±30 s e hash do corpo; resposta: `ts` do pedido, status e hash do
  corpo). Resposta sem assinatura válida vira 502 `whatsapp_untrusted`. Quem ocupar a porta antiga
  depois de o serviço cair não recebe segredo nem consegue fingir resposta.

Revisão adversarial do plano (revisão 2, 22/11) mudou: caminho de mídia preso à pasta; recusa em
sessão compartilhada; marca de texto de terceiros; migração dos dados do protótipo sem duas cópias
das chaves rodando (`--import` só com destino vazio e serviço parado; o `sessao.db` de origem vira
`.migrated`); assinatura HMAC no lugar de confiar na porta; versão da API (`api` no status); ciclo
de pareamento (`pair_timeout`, `logged_out`, `outdated`); tetos de mídia e de resposta; leitura
separada da escrita; erro no formato da casa (`hangar_core::http::detail`, códigos `whatsapp_`);
e os nomes reais do código do CLIProxy na extração.

## WhatsApp: envio por rascunho aprovado (24/11/2026)

Uma sessão do Hangar passa a mandar texto e arquivo pelo WhatsApp do dono, para uma conversa ou um
grupo, sem controlar a tela do PC nem o celular. O modelo só cria rascunho, pela ferramenta MCP
`whatsapp_draft`; a mensagem sai quando o dono toca em "Enviar" no cartão do desktop nativo ou do
Expo. Volume baixo, sempre manual. O caso que motivou: um zip com texto para um grupo.

Requisitos (pedido do usuário em 24/11/2026, salvo a fonte indicada):

- **R1. O modelo nunca envia sozinho.** Só cria rascunho (conversa, texto, anexo).
- **R2. O rascunho aparece no app com o texto exato** e só sai pelo "Enviar" de lá.
- **R3. Aprovação no desktop e no celular.** Limite aceito, o mesmo do
  [cofre](#cofre-de-senhas-uma-máquina-dona-chave-no-chaveiro-uso-aprovado-por-senha-30102026):
  segura o uso normal e o modelo enganado por texto de terceiros, não um agente decidido a burlar. O
  agente roda com o mesmo usuário do sistema e lê o token de dono no `.env` e o `control.key` do
  binário; com eles chama as rotas de aprovação ou o serviço direto. O token é exigido também no
  `127.0.0.1` (`hangar-core/src/auth.rs`: o loopback só fica fora do bloqueio por tentativas).
- **R4. Sem flood.** Teto por minuto e por dia, rascunho que expira, registro do que saiu.
- **R5. Baixo risco de ban.** Volume baixo, nada a contato novo, sem reenvio depois de trava. Pesquisa
  de 24/11: o risco dominante em 2026 é a primeira mensagem a quem nunca falou com a conta (erro 463,
  https://github.com/tulir/whatsmeow/issues/1197), e insistir depois do 463 vira ban
  (https://github.com/WhiskeySockets/Baileys/issues/2707).
- **R6. Camada barata a mais no Claude Code.** O hook `guard-tmux` (`provider_hooks.rs`, como o caso
  `vault-files`) nega leitura de `~/.hangar/whatsapp/control.key` e do `.env` do Hangar e o comando
  com `/api/whatsapp/outbox/` e `/send` ou `/decline`. O desenho aceito cobre o Claude Code.
- **R7. Lido e "online" continuam fora.** `MarkRead`, `SendPresence` e `SubscribePresence` seguem
  proibidos pela lista fechada do binário. A única presença que sai é `SendChatPresence` ("digitando"
  e "pausado") na própria conversa, logo antes do envio aprovado.
- **R8. O cartão não engana.** Lição do ataque da Invariant
  (https://invariantlabs.ai/blog/whatsapp-mcp-exploited): texto inteiro com rolagem e caracteres
  invisíveis à mostra, destino pelo número ou JID com a origem do nome (agenda, escolhido pela
  pessoa, grupo), as 3 últimas mensagens da conversa, a mensagem citada, anexo com nome, tamanho e
  caminho real (destacado quando fora da pasta da sessão), sessão que pediu e tempo restante.

Decisões:

- **O binário é o último ponto antes do WhatsApp.** Tetos, expiração, contato novo, filtro de anexo e
  registro moram no `hangar-whatsapp` (api 2, tabela `outbox` no `messages.db`), e valem também
  para quem chamar o serviço direto com o `control.key`. Contrato C5 em `docs/api.md` do binário.
- **Tetos.** Envio: 3 por minuto e 20 por dia, contados numa transação só com a troca de `pending`
  para `sending` (dois "Enviar" ao mesmo tempo não passam do teto nem enviam duas vezes; o segundo
  recebe `answered`). Criação: 3 rascunhos abertos por origem e 10 no total (`too_many_drafts`).
  Rascunho expira 10 min depois de criado. Rascunho igual a um pendente (origem, conversa, texto e
  anexo) devolve o mesmo, sem criar outro.
- **Contato novo é recusado.** Cada mensagem guarda o número que a recebeu; conversa sem nenhuma mensagem
  recebida pelo número pareado agora dá `new_contact`, na criação e de novo no "Enviar" (rascunho
  aprovado depois de parear outro número fica pendente até expirar, com a frase no cartão); conversa fora
  do arquivo, `unknown_chat`; lista de transmissão e canal, `unsupported_chat`. Grupo é aceito.
- **Trava 463/475 sem reenvio.** Qualquer falha deixa `failed`, sem nova tentativa; 463 e 475 ficam
  com `reachout_locked`. O evento `NotifyAccountReachoutTimelock` grava até quando a conta está
  travada e recusa todo envio até lá. Envio interrompido por queda do binário vira `failed`
  (`interrupted`) na subida, nunca reenviado.
- **Anexo.** Caminho absoluto, até 100 MB, aberto sem seguir link e copiado para a pasta do rascunho
  com sha256. Recusado (`file_refused`): a pasta de dados do binário, `~/.hangar` (menos
  `~/.hangar/worktrees/`, onde ficam as worktrees das sessões), `~/.ssh`,
  `~/.gnupg`, `~/.config`, `~/.claude*`, qualquer pasta oculta no caminho, `.env*`, `*.key`, `*.pem`, `/proc`, `/sys`, `/dev`, link
  simbólico no último trecho e o que não for arquivo comum.

Do lado do Hangar (C6):

- **Tool `whatsapp_draft(chat, text, file?, reply_to?)`.** Recusa em sessão compartilhada
  (`whatsapp_shared_session`, a mesma conferência das leituras) e em sessão sem o prazo longo do MCP (600 s no mínimo),
  como `erro_cofre_sessao_sem_prazo`; binário com `api` menor que 2 dá `whatsapp_send_unsupported`.
  A origem é `servidor::sessao` e a pasta da sessão que chama. Ela espera o rascunho chegar ao fim,
  com prazo próprio de 570 s desde o início da chamada, abaixo do corte do cliente MCP (900 s no Claude,
  600 s no mínimo aceito): sem ele, o modelo recebia o corte sem o `id` e podia criar outro rascunho para
  uma mensagem já saindo. No prazo, rascunho ainda pendente é recusado (`expired`) e aprovado ainda
  saindo devolve `sending`. Devolve `sent`, `declined`, `expired`, `failed` ou `sending`; erro depois
  da criação leva o `id` e manda não criar outro rascunho. `failed` com `unconfirmed` diz que a mensagem pode ter saído.
  Recusa e releitura depois do prazo terminam antes do menor corte aceito; sem resposta a tempo, diz
  que a mensagem pode sair, como quando o dono responde no instante da recusa do prazo e a releitura falha.
  Cancelada, recusa o rascunho no binário, inclusive o que nasce depois do cancelamento, com a criação
  ainda correndo; já aprovado, avisa que pode sair. Binário desatualizado dá
  `whatsapp_outdated`.
- **Rotas do dono** `POST/GET /api/whatsapp/outbox`, `POST /api/whatsapp/outbox/{id}/send` e
  `POST /api/whatsapp/outbox/{id}/decline`, repassadas ao binário com o prefixo `whatsapp_` nos
  códigos, pelo mesmo `owner_only` das leituras.
- **Evento `whatsapp_outbox`** na lista do dono, como o do cofre, com os rascunhos pendentes; fica em
  `side.rs::owner_only` e não chega a convidado. Relido a cada criação ou resposta e a cada 30 s. Cada
  rascunho leva `answer_by`, o menor entre a expiração e o prazo da chamada da tool (contado do começo
  da chamada, antes da cópia do anexo, e guardado pela tool para o rascunho que ela criou; o de outra
  vida conta da criação), menos uma folga, e os cartões contam até ele: o prazo mora só no servidor.
- **Na subida do Hangar, todo rascunho pendente é recusado**: nenhuma tool espera por ele depois do
  reinício.
- **Push sem conteúdo.** "Rascunho de WhatsApp aguardando aprovação", sem nome, número nem texto,
  porque passa pelo Expo e pelo Web Push; mesmo caminho do pedido do cofre.

Fora: PWA Svelte, áudio, imagem com miniatura, prévia de link, lista de transmissão e canal.

## WhatsApp: foto, conversa e edição no cartão (26/11/2026)

O cartão do rascunho mostra a foto da conversa (ou a inicial), as últimas mensagens como conversa com o tipo da
mídia, e deixa o dono editar o texto antes de enviar. Contrato C7 em `docs/api.md` do binário (api 3).

- **Edição por rota própria.** `POST /api/whatsapp/outbox/{id}/send-edited` repassa `{"via","text"}`. Binário com
  `api < 3` recebe 409 `whatsapp_edit_unsupported` sem chamada, e o 404 de rota de um binário antigo vira o mesmo
  409: versão velha em qualquer ponta nunca manda o texto original no lugar do editado. O evento `whatsapp_outbox`
  leva `edit` (`api >= 3`); sem ele o cartão não oferece "Editar".
- **O cliente confere o `sent_text` do 202.** Diferente do editado, avisa e não diz que saiu o editado.
- **A sessão fica sabendo.** A tool devolve `edited`, `sent_text` e a nota "o dono editou o texto antes de enviar".
- **A trava de linha de comando do Claude Code (`guard-tmux`) cobre `send-edited`** como `/send` e `/decline`.
- **Foto e recentes são de terceiro.** Foto só JPEG (os clientes recusam outro formato); nome de documento e
  legenda passam pela marca de invisíveis e nunca vão à tool.


## WhatsApp atualiza sozinho (26/11/2026)

Com o WhatsApp instalado, a release nova do `hangar-whatsapp` chega sem o dono abrir Configurações >
WhatsApp, e a página mostra a versão instalada e "Atualizar" quando há outra, não só em erro. A release
que muda o formato do `messages.db` só entra com o dono confirmando. Pedido do usuário (26/11/2026):
atualizar o Hangar leva o WhatsApp à release mais nova, mudança de formato pede confirmação e falha não
deixa o WhatsApp parado.

Caso medido: a v0.2.0 subiu o `user_version` do `messages.db` de 1 para 2 (`SchemaVersion = 2`, a única
tag com o commit d7fd50b), e o binário 0.1.x recusa o arquivo depois disso (`schema_newer`): de 0.1.1 para
0.2.0 não há volta sem cópia. A v0.3.0 (api 3) acrescenta colunas (`outbox.edited`, `outbox.sent_text`) e
tabelas (`avatars`, `avatar_fetches`) sem subir o `user_version`, de propósito, para o binário antigo
continuar abrindo o arquivo. Só subir o `user_version` é mudança sem volta. O `--version` não diz o
esquema, e acrescentar texto nessa linha quebra o `parse_version` dos Hangar já instalados
(`whatsapp_version_unreadable`).

Decisões do usuário (26/11, opção A nas quatro):

- **D1. Relógio no servidor com os portões do hcu.** Primeira passada 2 min depois da subida, depois de
  hora em hora (`update::periodic::INTERVAL`), só com automações ligadas, modo pacote e canal `latest`
  (a mesma leitura de `policy()` do Computer Use), WhatsApp instalado, nenhum job em curso e nenhum envio
  segurando a vez. É o precedente que já funciona no hcu; esperar a subida não disputa a partida com o
  resto do servidor. A troca vai ao log e ao diário (`whatsapp.atualizado` com as duas tags), sem
  novidade na tela de atualização; falha vai ao diário (`whatsapp.atualizar` com o código). Só a falha
  depois de registrar o serviço trava a tag (`failed`, não tentada de novo sozinha); falha antes
  (download, conferência, leitura do esquema) fica em `last_error` e a passada seguinte tenta de novo
  (decisão 3b, 26/11). A passada consulta o GitHub fora da vez do `Installer` e só a pega para trocar:
  sem nada a fazer, um envio aprovado não recebe "atualizando". O job dela tem `kind: "auto_update"`,
  que as telas não tratam como ação do dono. Sem release nova, a passada não religa a instalada (isso
  continua do "Atualizar" e do `ensure_up` manual).
- **D2. A versão nova diz o esquema dela e o do arquivo.** `--schema-version` imprime o esquema que ela
  grava; `--data-schema-version --data <pasta>` imprime o `user_version` do `messages.db` no disco (`0`
  sem arquivo), só leitura e com o serviço de pé. Migra quando o arquivo existe e está abaixo do esquema
  novo; qualquer resposta que falte conta como "muda". O binário instalado não é consultado: até a v0.3.0
  ele não tem as flags, e pela regra antiga (comparar os dois binários) a ida v0.3.0 → v0.3.1, que não mexe
  no arquivo, pediria confirmação a todo mundo (decisão 3 = D, 26/11). O `--version` não muda: texto a mais
  nessa linha quebra o `parse_version` dos Hangar instalados.
- **D3. Mudança de `user_version` nunca entra sozinha.** A passada automática e o "Atualizar" comum
  param em `needs_confirm`, apagam o baixado e não registram nada; a página mostra "muda o formato do
  arquivo" e um diálogo de confirmação, que manda `{"confirm_migration": true}` ao
  `POST /api/whatsapp/update`. É a única troca que não se desfaz trocando o binário, e o dono decide
  quando. O estado da última procura (`latest`, `migration`, `checked_at`, `failed`, `last_error`)
  fica em `~/.hangar/whatsapp-service/update-check.json` e chega à tela por `installed_tag`,
  `update_checked_at` e `update` no `GET /api/whatsapp`. O diálogo só abre sozinho para o "Atualizar"
  que a própria tela pediu.
- **D4. Cópia antes de migrar e volta automática.** Antes de subir o `user_version` de `v` o binário
  grava `messages.db.schema<v>.bak` (`VACUUM INTO`, uma por `v`, sobrescrita); sem conseguir gravar,
  não migra e sai com código 4 (`backup_failed`). Se a nova não responde depois de abrir os dados, o
  Hangar para o serviço sem desregistrar (`service::stop`), confere que o processo saiu, devolve a cópia
  no lugar de `messages.db`, `-wal` e `-shm`, religa a anterior e responde
  `whatsapp_update_restored`. Sem a parada confirmada ou sem cópia fica o `whatsapp_update_data_migrated`
  de antes, com o serviço parado. Cópia que não volta (disco cheio na cópia de trabalho, troca que falha)
  com os arquivos do banco no lugar religa a nova sobre os dados migrados; religar que falha aparece no
  resultado. Arquivo que segue preso depois de três tentativas (cerca de 10 s) vai a `restore-pending.json`
  com cada par, e a subida no logon desliga (sem desinstalar), para o logon não criar um `messages.db` vazio.
  Cada passada do relógio e todo Atualizar ou Instalar tentam pôr os arquivos de volta primeiro; voltaram,
  a subida no logon volta, o serviço sobe e, com a resposta assinada dele, o marcador sai (diário
  `whatsapp.recuperado`, sem aviso na tela); a subida que falha deixa o marcador para a próxima tentativa, que
  acha os arquivos no lugar e só religa. Sem nenhum dos dois arquivos a pendência fica, e só "Apagar dados" a tira.
  Remover o WhatsApp recusa enquanto houver arquivo fora do lugar. A confirmação leva a tag que o dono viu
  (`tag` no `POST`); outra mais nova na hora volta a perguntar.
  Só o Atualizar ou Instalar do dono recusa enquanto não voltam: `whatsapp_restore_pending` com a lista.
  Registrar a anterior antes de parar a nova deixaria ela abrir o banco
  migrado e sair com 3. Uma cópia gravada nesta tentativa vale como prova de que a nova abriu os dados
  (o binário migra antes de gravar o `control.json`) e estende a espera da subida até 10 min enquanto o
  processo vive: copiar e converter um banco grande passa dos 30 s. A troca de arquivos tira o conjunto
  migrado do caminho por rename (`messages.db.migrated*`) em vez de apagar o WAL, e a parada só conta com o
  gerenciador e o pid do `control.json` confirmando. Saída 4 não religa (`RestartPreventExitStatus=3 4`) e
  aparece como `whatsapp_backup_failed`, sem devolver cópia. "Apagar dados" leva também as cópias.

O envio de rascunho (`…/send` e `…/send-edited`) segura a vez do `Installer` durante a chamada ao
binário: troca em curso devolve 409 `whatsapp_updating` (outra operação na vez, `whatsapp_busy`), com
frase própria nos clientes em cada idioma, e envio em curso adia a troca. Antes, a troca no meio cortava
o envio e o rascunho ficava `unconfirmed`.

Fora: atualizar para outra versão maior (continua recusado) e um painel de versões de componentes.

## CLIProxyAPI instalado e configurado pelo Hangar (19/11/2026)

Montar o proxy à mão (baixar, escrever o `config.yaml`, inventar chave e senha, logar a conta,
copiar a chave para o motor) levava uma tarde com quem não conhecia o CLIProxyAPI. Agora o
assistente das Configurações (nativo e Expo) faz tudo em três passos: Instalar, Conectar conta,
Nome e modelo. O trabalho mora no crate `hangar-cliproxy-setup` (`config`, `release`, `detect`,
`service`, `install`, `login`); o servidor só liga as rotas em `engines/cliproxy_setup.rs`.

Decisões do usuário:

- **Serviço próprio.** O binário vem da release de `router-for-me/CLIProxyAPI`, conferido pelo
  `checksums.txt`, em `~/.hangar/cliproxy/bin/<versão>/`, e roda como unit de usuário
  `hangar-cliproxy.service`, tarefa `hangar-cliproxy` no Windows (`.vbs` sem janela que religa o programa 10 s depois
  de cada saída) ou launchd `dev.hangar.cliproxy`. Proxy que já existe (pacote do AUR com
  `cli-proxy-api.service`, binário no PATH) é `external`: nada é baixado nem registrado, o
  "Usar como está" só completa o config.
- **Proxy de fora passa ao Hangar só a pedido (21/11).** Contas mostra a linha do CLIProxyAPI
  (versão, "Do sistema" ou "Do Hangar", porta, contas e sessões) e, no de fora, "Deixar o Hangar
  cuidar"; o passo Instalar do assistente traz a mesma escolha, marcada, ao lado de "Usar como
  está". A entrega (`POST adopt`, tarefa `adopt`) usa o mesmo config e a mesma pasta de contas,
  nunca copia nem reescreve conta e nunca desinstala o pacote: baixa a release, desliga o serviço
  de fora (`systemctl --user disable --now`, ou `stop` se não estava habilitado; LaunchAgent por
  `launchctl unload -w`), liga o `hangar-cliproxy` e só grava o `install.json` com a versão nova
  respondendo. Não respondeu: tira o serviço do Hangar, religa o de fora como estava e espera a
  porta; voltou dá `cliproxy_nao_subiu`, não voltou dá `cliproxy_entrega_sem_volta`. Sessões no
  proxy pedem a mesma confirmação da atualização. Recusada antes de mexer em algo, com o motivo na
  tela: serviço que lê outro config (`cliproxy_entrega_outro_config`), unit de sistema em
  `/etc` ou `/usr/lib/systemd/system` (`…_unit_de_sistema`, desligar pede root), `auth-dir`
  relativo com o serviço de fora rodando noutra pasta (`…_pasta_das_contas`: o do Hangar roda na
  pessoal e não acharia as contas) e proxy respondendo sem serviço conhecido que o ligue
  (`…_sem_servico`: binário no PATH rodado à mão, tarefa do Windows que não é do Hangar). Parado
  e sem serviço, a entrega só liga o do Hangar. No macOS vale o LaunchAgent que roda
  `cli-proxy-api` (o `brew services`), lido pelo `--config` dos `ProgramArguments`; o binário do
  brew fora do PATH do servidor ainda é visto como ausente.
- **Config existente: completar só o que falta.** Faltando `access.api-keys` (ou `api-keys` na
  raiz, no formato antigo) ou a senha de gerenciamento, o Hangar acrescenta por edição de linha,
  preservando comentários, confere relendo o YAML e guarda cópia
  `config.yaml.hangar-bak-<unix>` (0600, três últimas). Formato v8 ou antigo é mantido; `api-keys`
  da raiz que já seja grupo de provedor nunca é sobrescrito. Sem config, nasce um v8 em
  `127.0.0.1:8317`. A senha de gerenciamento é gravada no Hangar antes do config, para nunca
  ficar um proxy com senha que ninguém sabe.
- **Atualizar só pelo botão.** O `GET /api/engines/cliproxy` traz `install.update_available`
  (release mais nova por semver, cache de 1 h). Com sessão viva em motor do proxy, o `POST
  update` responde 409 `erro_cliproxy_sessoes_ativas` com a contagem e só segue com
  `confirm: true`.
- **Conta só do proxy entra no seletor.** Conta ChatGPT logada pelo proxy sem conta Codex
  correspondente no Hangar vira `cpa-<e-mail ≤12>-<12 hex>` (`credential_id` `cliproxy:<id>`) e
  fica fixa por sessão pelo prefixo de modelo, sem `--account-home`. Credencial solta quebrada ou
  prefixo repetido anula só aquela conta, não as outras.
- **Usar esta conta vincula o motor, não só a sessão.** O cadastro guarda a identidade ChatGPT opaca,
  não o e-mail sugerido no rótulo. Motores Pro e Plus podem ter o mesmo endereço, chave e modelo:
  sem guardar a escolha, a conta fica a cargo do proxy. Lançamento, retomada e troca conferem o vínculo
  e passam o modelo prefixado também no `--model` do Claude; vínculo alterado não troca conta em silêncio.
  A cota da assinatura é consultada pela credencial exata na API administrativa v8 do proxy local,
  com destino de leitura fixo e cache por identidade. O 429 do ChatGPT pausa só a conta; o da gestão
  pausa as consultas de todas. O motor local não consulta a rota `/usages` do leitor Kimi.
- **Fast disponível, nunca ligado por padrão.** O motor criado pelo assistente grava `fast`;
  ausente vale ligado (o seletor oferece Fast nos modelos `gpt-<dígito>` do proxy local), `false`
  tira a opção. A sessão continua nascendo sem Fast; a chave do assistente diz "Permitir Fast".
- **Ultra Fast pelo cabeçalho e por uma regra no config do proxy (20/11).** O tradutor Claude →
  Codex do proxy (`normalizeCodexServiceTier`, v8.0.79) só aceita `fast`/`priority` e descarta o
  resto calado. A sessão em Ultra Fast manda `priority` no corpo e `X-Hangar-Speed: ultrafast`
  (`ANTHROPIC_CUSTOM_HEADERS`, somado aos cabeçalhos da pessoa); a regra `payload.override` (v8 em
  `requests.payload`, legado na raiz) troca por `ultrafast` só nesses pedidos. A regra entra só no
  config sem `payload` e com proxy v8+ (`headers:` nas regras chegou no v8.0.0; versão do externo
  pelo `X-Cpa-Version`): num proxy mais velho valeria para todo pedido. Oferecido e aceito só com
  conta fixa `plan_type` `pro`/`promax` e a regra presente, na criação, na reabertura e na troca.
  Codex direto: quando o catálogo da conta lista `ultrafast` no modelo. Medido na DELPHI-02, mesma
  resposta de ~460 tokens: normal 37–40 tok/s, Fast 57–62 (1,6×), Ultra Fast 110–120 (3×); o
  registro do proxy mostrou `service_tier: ultrafast` saindo para a OpenAI.
- **Motor do assistente grava `context_window`.** Sem ele o Claude Code assume 1M, e os GPT 6
  aceitam 872 mil: a conversa passaria do limite antes de compactar (o incidente de 06/11). O
  `GET /api/engines/cliproxy` preenche `context_length` dos modelos pelo `max_context_window` do
  catálogo do Codex da máquina (sem catálogo, 872000 nos `gpt-6*`), e o assistente grava 95%.
- **Pasta das contas explícita no config gerado** (`oauth.auth-dir`): o `~` padrão é o da pasta
  pessoal do processo do proxy, e o Hangar lê as contas da pasta dele.
- **Senha de gerenciamento poupada (20/11).** No v8.0.79 (`AuthenticateManagementKey`) pedido sem
  senha ou com a errada conta como falha, e cinco seguidas bloqueiam o IP por 30 min, 127.0.0.1 e
  login incluídos; a versão (`X-Cpa-Version`) só sai nessa rota. Por isso a versão só é perguntada
  com a senha guardada, a senha recusada não é repetida por pedido de fundo até ser aceita, e a
  troca de senha confere no máximo duas vezes, com 1,5 s de espera: o proxy relê o config em
  ~150 ms (`configReloadDebounce`). Na atualização a regra do Ultra Fast entra só depois de a
  versão nova responder, para a antiga, se voltar, não aplicar o tier em todo pedido.

Login da conta: `POST /api/engines/cliproxy/login` pede ao proxy a página (`is_webui=true` sobe o
receptor de volta nas portas 1455 do ChatGPT ou 54545 do Claude; porta ocupada →
`cliproxy_login_porta_ocupada`, um login por vez na máquina). O cliente lê o andamento a cada 2 s;
do celular ou de outro computador, o endereço `http://localhost:…` em que o navegador parou é
colado e vai por `POST login/{state}/callback`, que só aceita loopback com `state=`. A conta já
logada no proxy aparece como "Usar esta conta" e pula o login.

O app nativo dispensa o colar quando o proxy está noutra máquina (pedido do usuário, 20/11):
enquanto o login espera, ele escuta em `127.0.0.1` a porta e o caminho do `redirect_uri` do próprio
link, então vale para qualquer provedor do proxy, e entrega pela mesma rota de callback só o `GET`
com o `state` desse login. Porta ocupada (o proxy está na própria máquina e recebe a volta ele
mesmo) não abre escuta. A escuta fecha quando o login entrega, ao voltar, ao abrir outro login, ao
fechar o assistente ou em 15 min. O Expo continua com o colar: o navegador do celular não alcança o app.

Proxy montado antes do Hangar guarda a senha de gerenciamento só como hash (o próprio proxy a
troca na subida), e o Hangar não a recupera. Na caixa que pede a senha há "Usar uma senha nova"
(decisão do usuário, 19/11): `POST management-key/reset` grava outra no lugar que o proxy lê (v8
`management`, legado `remote-management`), com cópia, e espera o proxy aceitá-la antes de responder.
A página web de gerenciamento passa a usar a senha nova.

Causa do Fast ausente na DELPHI-02: o motor apontava para `127.0.0.1:8317`, mas sem
`config.yaml` nem binário conhecido o `proxy::is_local` dava falso. Com a instalação pelo Hangar o
config existe e o Fast aparece.

## Computer Use e transferência de atalhos são do Rust (13/11/2026)

`/api/computer-control*` (leitura, `PUT`, alvos, testar SSH, preparar Windows) mora no crate
`hangar-computer-control-setup`; `/api/shortcuts/export`, `/import` e `/verify`, no
`hangar-shortcut-transfer`. A migração do Jev na subida, o registro da entrada
`mcpServers.hangar-computer-control` e a instalação do hcu também são do Rust. O
`computer_control.py`, o `shortcut_transfer.py`, o `shortcut_scripts.py`, o
`config_sync_paths.py`, seus handlers e pytests saíram; com o Rust fora, as rotas respondem o 404
padrão (mesma escolha do #395). Nenhuma linha nova entrou no Python.

Decisões do usuário:

- **Instalação sozinha (2B).** O hcu vem da release do repo `jeffer1312/hangar-computer-control`,
  fora do pacote do Hangar. Falta o binário ou o `windows-agent.exe`: a subida instala, em
  qualquer modo, e tenta de novo no tique seguinte se falhou. Falha vai ao diário com código;
  com o binário ausente, o `GET` mostra `unavailable: "install_failed"` e `install_error`.
- **Atualização (4A, P2, P6).** Tarefa própria com relógio de 1 h, com `automations` ligado, em
  modo pacote e canal `latest`. Só troca por tag semver MAIS NOVA que a do `install.json`; tag
  incomparável não troca e vai ao diário. A versão em uso vira `<arquivo>.anterior`.
- **5A trocada na revisão adversarial.** Com o MCP ligado, toda sessão aberta mantém um processo
  do hcu vivo, e "só trocar sem processo" nunca atualizaria. Agora troca com sessão aberta: no
  Linux por rename do novo por cima; no Windows o `.exe` em uso vai para `.anterior` e o novo
  entra. Quem está aberto segue na versão velha até reabrir.
- **Registro sozinho (1B refinado, P1).** Com máquina-alvo (arquivo em `targets/`, ou Linux com
  Hyprland vivo) e o binário do pacote, a entrada nasce em todas as contas. O interruptor da tela
  continua: desligado à mão fica desligado (entrada guardada em `~/.hangar/computer-control.json`).
  Entrada tirada por fora do Hangar (`claude mcp remove`, edição) também fica fora, pela marca de
  "o Hangar já registrou"; só o `PUT` de ligar religa. A gravação da entrada é uma só, no
  `writer.rs` do crate, decidida sob a trava.
- **Alvo do próprio Windows (26/11/2026).** No Windows nada criava alvo sozinho: o hcu era baixado
  e o MCP nunca ligava sem a pessoa cadastrar "este computador". Agora, sem alvo e sem o Hangar ter
  registrado nem a pessoa ter desligado, o registro cria `targets/windows-agent.json` (local, o
  mesmo da tela) e liga com ele. Linux fora do Hyprland segue sem alvo: o agente local só roda lá.
- **Trava do `.claude.json` na subida (30/11/2026).** A telemetria de 01/12 mostrou o registro
  (`computer_control_register_failed`, 10 máquinas, 47 vezes) e a migração do Jev
  (`jev_startup_migration_failed`, 9 máquinas, 20 vezes) falhando com "trava ocupada"/"trava
  largada", no Linux e no Windows: as sessões restauradas na subida seguram a trava em seguida, a
  espera de 1 s de `lock_config` não basta, e a próxima tentativa era a do relógio, 1 h depois.
  Agora, só na passada da subida, falha por trava de outro processo (`config_lock::contended`) tenta
  de novo após 2 s, 5 s, 10 s, 30 s, 1 min, 2 min e 5 min, e só a última tentativa vai ao diário. A
  migração do Jev repete numa tarefa própria: a instalação e o registro não esperam por ela, e o
  registro só tenta de novo quando acha a chave antiga do MCP ainda por migrar (`NOT_MIGRATED`). A
  espera de 1 s de quem segura a trava no caminho quente não mudou; o escritor do Computer Use a
  recebe em `Paths::lock_wait`, para o teste rodar sem relógio real.
- **P4.** `POST /api/computer-control/install` responde 410 `erro_computer_control_update_app`
  ("Atualize o app: o Computer Use agora é instalado sozinho"); `PUT` com `mode: "local"`, 400 com
  o mesmo código. Nativo e web perderam o botão Instalar.
- **P5.** macOS e Linux ARM não têm binário na release: `unavailable: "platform"`, a tela diz
  "indisponível nesta máquina" e o MCP não é registrado.
- **P6.** O modo local (`project_dir`) saiu: `mode` é sempre `package` e `project_dir` vazio
  (os campos ficam para o nativo instalado não recusar a resposta). Build própria = copiar em
  `~/.hangar/computer-control`.
- **3A corrigido.** A tela fica como estava (interruptor, alvo padrão, alvos, testar SSH, preparar
  Windows, modelo só leitura vindo do Jev, lista `files`); saiu só o Instalar.

Bugs do Python corrigidos no Rust: `mcpServers` que não é objeto vira 500
`erro_computer_control_read` sem regravar nada; erro de disco inesperado vira 500
`erro_computer_control_io`; toda chave antiga substituída pelo Jev é guardada, de qualquer conta,
por arquivo de origem; as rotas (Computer Use e atalhos) conferem o dono e recusam o convidado
com 403 `erro_fora_do_convite`; corpo fora de forma é 422 `erro_corpo_invalido`; export e verify
inesperado têm código (`erro_shortcut_export_invalido`, `erro_shortcut_verify_io`); o verify
completa as variáveis de tela pelo `display_env` do Rust. O runtime-config passou a ter um
escritor só.

Medição do lote 1 (leitura e alvos, migração do Jev, atalhos), num servidor isolado contra as
capturas do Python: 84 casos comparados na leitura e alvos, 22 na migração do Jev e 113 nos
atalhos. Duas diferenças duras, ambas explicadas: na leitura, os alvos do checkout local que P6
tirou; nos atalhos, o `PATH` do ambiente da prova. Nenhuma diferença real. Os testes de integração
`computer_control`, `jev_startup` e `shortcut_transfer` passaram (154: 65 + 27 + 62). A
instalação, a atualização e o registro só têm testes Rust, com um servidor HTTP local no papel do
GitHub; a conversão do registro no `~/.codex/config.toml` depende do Codex de verdade e fica para
o uso real.

## Transferência Claude → Codex no Rust (11/11/2026)

A transferência por `/conta` com `credential_id` deixa de usar o coordenador, o conversor e o
importador Python. `hangar-conversation-transfer` guarda o registro durável e converte o ramo
Claude completo; `hangar-codex-transfer` importa pelo app-server sem iniciar inferência. O
servidor integra esses crates ao ciclo de vida já existente e conduz a recuperação.

Permanecem os registros de `conversation-transfers`, os códigos de erro, os modos de permissão,
e a conferência de capacidade, configuração e conteúdo persistido. A restrição ao Codex 0.159.3
saiu depois: ver [transferência sem versão fixa](harnesses.md#transferência-sem-versão-fixa-do-codex-19112026).
O digest do snapshot e a fronteira do rollout continuam protegendo o histórico e as imagens.
Falha após parar a origem exige restaurá-la; registro incompleto não autoriza publicar o destino.

Os módulos e testes exclusivos Python saem junto com os consumidores de histórico, guardas e
recuperação. As imagens `transfer:` usam o leitor Rust existente. Não há implementação de
reserva nem ponte Python dessa responsabilidade. Os testes permanentes concentram conversão,
integridade, identidade, capacidade e persistência; capturas diferenciais temporárias não
fazem parte do repositório. Não se alega ganho de desempenho.

A confirmação de entrega Codex deixa a reserva Python: texto antigo importado não pode confirmar
uma mensagem nova. O stream e o backfill Rust excluem a fronteira e os IDs importados e usam o
namespace do histórico composto. Registro inválido fica isolado à sua sessão; a recuperação
registra os inválidos e continua nos registros legíveis. Uma restauração conhecida conserva o
registro corrompido antes de regravar, e nunca sobrescreve outra identidade.

## Cookie, deploy e prévia Tailscale no Rust (11/11/2026)

O cookie do OpenCode, o webhook de deploy e as rotas de prévia Tailscale passaram ao Rust, nos
crates `hangar-opencode-cookie`, `hangar-deploy` e `hangar-port-preview`. Os quatro módulos Python
foram removidos com suas rotas; não há repasse nem reserva no modo Python.

O cookie conserva o arquivo compartilhado e a leitura do nome antigo apenas enquanto o novo
não existe. A gravação privada e serializada usa o core, e a invalidação da cota do ID é em
processo. Falha de persistência do cache não desfaz o cookie salvo. A caracterização encontrou
que valores JSON descartáveis aceitos pelo Python não podem apagar outras credenciais; o leitor
compartilhado usa o codec compatível antes de filtrar as entradas.

O webhook continua público por HMAC-SHA256 do corpo cru, desligado sem segredo, e retorna HTTP
200 no aceite, apesar do comentário Python antigo citar 202. O comando da unit continua
`systemctl --user start --no-block hangar-deploy.service`, com prazo de 10 segundos. A prévia
relê o Tailscale a cada pedido e só altera o slot 10000; os comandos têm prazo de 20 segundos.
O servidor implementa o contrato `Commands` do core usando a captura existente, que conserva
processo e pipes até o encerramento, inclusive no cancelamento e no Windows.

As provas HTTP usam diretórios temporários e um upstream que acusa qualquer chamada: escrita,
invalidação, validação, autorização, webhook sem bearer e coerção de porta passaram sem Python.
Os testes dos crates cobrem os efeitos do arquivo, os argumentos dos comandos e as falhas de
assinatura, DNS, permissão e prazo. As respostas mantêm os formatos publicados; os textos de
erro antigos sem acento foram ajustados ao português do projeto.

## Armazenamento das provas de orquestração

A issue #242 relatou centenas de GB de builds e caches dentro do histórico durável das
orquestrações encerradas. Os comandos de prova recebiam um `HOME` dentro de `provas/`, e o
encerramento conferia sessões e monitores, sem conferir os diretórios regeneráveis.

O CLI `orq` repassa `proof`, `podar` e `prune-archive` ao `hangar-server orq-storage`, sem abrir
servidor. `proof` cria uma etapa temporária fora do histórico, isola `HOME`, saída do Cargo e
caches de pacotes e a remove ao terminar, inclusive em erro ou interrupção. O toolchain instalado
permanece disponível por `RUSTUP_HOME`; relatórios, logs e capturas são publicados pelo próprio
comando antes de sair. No Linux o temporário padrão fica em `/var/tmp` para não ocupar o tmpfs;
`ORQ_PROOF_TMPDIR` permite escolher outro disco. Encerramento forçado que não permite destrutores
pode deixar a etapa temporária, mas ela permanece fora da pasta durável.

`podar` simula por padrão. `--apply` exige `execucao_fim` sem retomada posterior e registro legível;
prova e poda usam uma trava compartilhada/exclusiva por execução. A varredura não segue links nem
junctions, nem entra no `.git`. Remove diretórios de build, caches conhecidos de Cargo, uv, pip e
npm, `node_modules` e `sandboxes`; evidências fora desses diretórios permanecem. O tamanho informado
é a soma dos bytes lógicos dos arquivos, não uma promessa sobre blocos físicos compartilhados.
`--check` retorna 1 enquanto houver diretório regenerável ou sandbox órfão.

O passo de atualização cria `~/.hangar/orq-prune-request-v1` antes de baixar o Rust. Na próxima
inicialização, o binário novo consome esse pedido: cada execução válida encerrada é podada;
ativa, retomada, ocupada ou ilegível é preservada e aparece no recibo
`~/.hangar/orq-pruned-v1.json`. O pedido só sai depois de gravar o recibo; falha conserva o pedido
para tentar de novo. A execução pode ser repetida, também por `prune-archive --apply --receipt`.
O encerramento das skills exige
publicar as evidências antes da poda e conferir a ausência dos diretórios regeneráveis depois.

Prova de regressão: a simulação lista os resíduos sem removê-los, a aplicação mantém relatórios,
logs e capturas, a segunda aplicação não encontra resíduos, e uma prova com saída 7 conserva seu
relatório e remove o temporário. A interface pública do CLI também cobre o recibo da atualização
com execuções ativas e registros ilegíveis preservados.

## Revisão de código

Antes do PR, revisão local e as verificações do projeto. No PR, o app CodeRabbit do GitHub
(instalado em 08/10/2026 na conta `jeffer1312`, só nos repos `hangar` e
`hangar-computer-control`) revisa cada PR aberto e cada commit novo nele; configuração em
`.coderabbit.yaml` (pt-BR, perfil `chill`, lockfiles e as cópias da GPUI em `desktop-native/vendor/gpui-*` fora; `patches/` e
`PATCHES.md` continuam revisados). `auto_pause_after_reviewed_commits: 0` porque o padrão do app
(5) para de revisar sozinho depois de cinco commits revisados no mesmo PR. PR já
aberto antes da instalação só é revisado com o comentário `@coderabbitai review`. A CLI local do
CodeRabbit, usada nos repositórios da PMédico, continua fora deste.

## Diário de uso: causa e contexto no arquivo exportado

Em 12/09/2026, um diário Windows de 06–12/09 tinha 19 registros de `mux.indisponivel`,
24 de falha da listagem e três envios incompletos. Contagem por evento do JSONL, não por
incidente: o mesmo problema pode aparecer em mais de uma camada. Os motivos detalhados
estavam só no log local, que não acompanha o download.

`tmux._run` registra falhas e comandos que demoram pelo menos um segundo: operação conhecida,
retorno, classe/errno/winerror, prazo, duração, comandos simultâneos ao iniciar e memória
total/disponível naquele instante. Ausência normal de sessão não vira erro. `envio.parcial`
acrescenta etapa, tamanho/linhas, geometria do campo, contagem de colagens e resultado da limpeza;
`envio.clipboard` distingue sessão Windows incompatível, escrita e tecla de colagem.

`api.servidor` mede até os cabeçalhos da resposta, não a duração de streams: ações, erros e
leituras lentas. Usa o template da rota, sem query nem corpo. O pool dedicado de envio propaga
o `req` com `copy_context`, ligando tela, resposta e comando. Cada evento do backend identifica
versão, PID e início do processo; o cabeçalho traz ambiente e versão do CLI consultados no download.
Isso não reconstrói informações ausentes de diários antigos nem identifica a versão de um
servidor psmux já aberto antes de trocar o binário.

Nunca copiar argv, stdout, stderr ou `_diag_composer` para esses eventos: podem conter conversas
e credenciais. Os testes em `test_diag_runtime.py` conferem o JSONL exportado, incluindo ausência
de conteúdo sensível, concorrência, correlação e falhas Windows simuladas.

A ampliação no mesmo dia cobre login/autorização Claude e Codex, cadastro, exclusão,
reconciliação e preparação de contas em segundo plano, autenticação do app, sync, peers,
criação de sessões e ciclo do SSE. `req` liga requests; `operacao` liga etapas, inclusive
entre pedidos de uma tentativa de login. `@diag.rastrear` registra início e término sem ler
argumentos/retorno: `retornou` significa que a função terminou, não que um resultado parcial
virou sucesso. Erros encadeados preservam classe/errno/winerror sem copiar suas mensagens.

Conexões SSE levam o mesmo `req` da tela na query `diag_req`, validada só nas rotas de eventos;
o header continua tendo prioridade. Web, comparação e mobile preservam autenticação e posição
de retomada. A lista registra abertura/fechamento por conexão. O refresher da lista e as fontes
do `Difusor` limpam o `req` herdado para não atribuir trabalho compartilhado ao primeiro ouvinte.
Os testes focados cobrem duas conexões simultâneas com IDs distintos e produtores sem esse ID.

Logs ficam sob `%LOCALAPPDATA%/hangar/logs` no Windows e `~/.hangar/logs` no Linux/macOS.
`diario/` contém somente o JSONL exportável; `privado/` recebe backend, instalador, vigia,
hooks, restauração de terminais e diagnósticos do CLI. O backend usa rotação de 4 MiB com
três backups. Os avisos/erros de `hangar`, `app`, `uvicorn.error` e `asyncio` acrescentam ao
diário apenas arquivo/função/linha e tipo da exceção. O setup roda também no lifespan, pois
a configuração do uvicorn substitui seus handlers depois do início do processo principal.
O atualizador destacado usa `atualizacao.log`, para não disputar a rotação do backend.
O shell Electron escreve em `privado/shell.log` (`shell/log.cjs`, uma rotação de 4 MiB na
subida): lançado pelo `.desktop` ou pela tarefa do Windows ele nasce com stdout/stderr em
`/dev/null`, e os `[nav]` que dizem por que uma aba do navegador embutido não congelou ou não
descongelou morriam sem leitura — foi o que faltou ao investigar um "ficou branco" que não se
reproduziu depois.

Em 04/10/2026 o diário desta máquina de 03/10 bateu os 4 MiB às 23:39 e parou de gravar
tudo, falhas inclusive: 94,8% dos bytes eram nível `ok`, e 60% do arquivo (8.259 linhas) era
`api.servidor` de `POST /api/plugin/pull`, o long-poll do plugin, que fecha vazio a cada 25 s
e caía como "pedido lento". O teto passou a valer por nível: acima de `_TETO_DIA` (4 MiB) só entram `aviso`/`erro`, até o
`_TETO_RIGIDO` (8 MiB), que existe só para um laço de falhas não encher o disco. Cada teto
cruzado deixa uma linha `diag.teto` com `etapa` `sucesso` ou `tudo`. Os 4 MiB a mais só
existem num dia de laço de falhas, que é justamente o dia que precisa ir para quem analisa.

Os diários antigos são copiados por origem para `diario/legado`, sem juntar arquivos de
mesmo nome nem apagar originais; o download atualiza a cópia se uma versão antiga ainda
escreveu lá. Logs privados antigos conhecidos têm a cauda de até 4 MiB copiada na subida;
o original completo permanece. Instaladores atualizam os destinos dos lançadores; reiniciar
só o Python não muda o redirecionamento de stdout de um lançador Windows antigo.

Web e Expo usam o transporte de diagnóstico do core. A fila limitada fica em memória,
separada por destino, e remove o lote somente após resposta HTTP de sucesso. As reconexões
registram motivo, espera e recuperação; respostas/códigos e falhas de parse não incluem
payload. Fechar/recarregar o app antes da entrega ainda perde a fila local; ela não é um
armazenamento persistente. O servidor registra por conta própria as recusas que recebeu.

## Comentário explica o PORQUÊ, e é curto. A história medida mora AQUI, não no código.

Este
  arquivo é longo de propósito: é o lugar onde decisão medida, com data e número, sobrevive e é
  relida. O código não é. Lá vale a regra, não a arqueologia dela: se o comentário repete o que o
  nome da função já diz, sai; se a explicação ficou maior que o trecho que ela explica, o excedente
  vira linha de commit ou entrada em `docs/decisoes/`. **Medição, versão de CLI e data envelhecem** — num
  comentário elas viram afirmação falsa que ninguém revisa, enquanto aqui e na mensagem de commit
  estão datadas por construção. Isso não é licença pra código mudo: o porquê não-óbvio continua
  obrigatório, em uma ou duas linhas.

## O nome antigo (`claude-pocket`) só existe em ponte de compatibilidade

(rename de 25/08/2026).
  O código conhece **um** nome: as pastas de dados são `<config>/.hangar-*`, o cofre do sync é
  `~/.hangar/`, os comandos são `hangar-send`/`hangar-engine`/`hangar-codex`/`hangar-conta`, e o
  logger é `hangar.*`. Escreva com o
  nome novo; nunca leia o antigo em código novo. O que resta do velho é, todo ele, migração:
  - `backend/app/migracao_sidecars.py`, chamado na **subida** do backend (`main.py`), renomeia
    `.claude-pocket-*` → `.hangar-*` em todo perfil `~/.claude*` e deixa **link** no caminho antigo.
    O link é o que impede a máquina de se partir no meio da atualização: hook, extensão do Pi e o
    publicador de statusline do Kimi (`~/.kimi-code/statusline.js`, que nem mora neste repo) podem
    estar vivos e desatualizados, escrevendo no nome velho — e caem na pasta nova. Startup, e não
    installer, porque atualizar é `git pull` + reiniciar o serviço; rodar `install-*.sh` não é
    garantido. Ele **nunca funde** duas pastas: destino já existente para naquele item, com aviso.
  - `.json` SOLTOS (`apelidos`, `conn`, `models`, `runner`, `opencode`) leem os dois caminhos, novo
    primeiro (`migracao_sidecars.caminho_de_leitura`), porque no Windows link de ARQUIVO exige
    privilégio — para pasta há junção (`mklink /J`), para arquivo não há equivalente. **Escrita
    sempre no nome novo.**
  - Anexo e diário de orquestração **saíram do projeto e do config dir da conta** (31/08/2026) e
    moram no cofre: `~/.hangar/uploads/<projeto>/<sessão>/` (`uploads._base()`) e `~/.hangar/orq/`
    (`orq.raiz_padrao()`). Os dois estavam no lugar errado pelo mesmo motivo — um lugar que
    pertence a *outra coisa*. O anexo nascia dentro do repositório trabalhado, e o `.gitignore` que
    o esconde é o DESTE projeto: em qualquer outro repositório ele aparecia como
    untracked (32 pastas dessas na máquina, uma no próprio `~`). O diário morava em
    `~/.claude/orq-retros`, que é o config dir de UMA conta, enquanto o contrato de um trabalho põe
    papéis em contas diferentes de propósito — e um executor Pi/Kimi/Codex não tem `~/.claude`.
    **Nada foi migrado**, por decisão do usuário: o que ficou no lugar antigo continua no disco,
    vira 404 no histórico do celular e some do painel de orquestração. A trava do endpoint `/file`
    não muda nada disso — ela exige que o caminho apareça no transcript, e aceita absoluto.
  - **Marcador de bloco gerenciado** (rc do shell, `~/.tmux.conf`, `keybinds.lua`, o bloco
    "Sessões-irmãs" do `~/.claude/CLAUDE.md`) virou `hangar`, e cada installer **arranca o bloco do
    marcador antigo antes** de escrever o novo — sem isso o arquivo do usuário fica com os dois, um
    deles ensinando o comando velho e que nenhum installer atualiza mais.
  - `cp-send` e companhia continuam existindo como **symlink permanente** pro mesmo script (rc
    antigo e sessão Claude já aberta chamam o nome velho); as variáveis `CP_*` e o cookie
    `cp_token` **não mudam** — quebrariam o `.env` de instalação alheia. A documentação ensina só o
    nome novo.

## Ditado: a transcrição não é o problema, o que vem depois é

(`app/transcribe.py` +
  `app/narrar.py:limpar_ditado`). Duas etapas, dois modelos: a Whisper (`whisper-large-v3-turbo`)
  ouve, e um LLM limpa. Tudo aqui foi **medido em 14/08/2026** — 5 ditados reais × 3 execuções ×
  4 modelos —, e as três coisas que mudaram valem como regra, não como preferência:
  - **O modelo da limpeza importa mais do que parece, e o critério não é tamanho — é obediência.**
    O `llama-3.3-70b-versatile`, o padrão até aqui, inventava pasta em caminho ditado
    ("backend barra app barra narrar ponto py" → `backend/barra/app/barra/narrar.py`, 3/3) e mantinha
    **as duas versões** quando a pessoa se corrigia falando. Padrão agora é `openai/gpt-oss-120b`
    (Groq, ~1,2s). O melhor dos quatro foi o `deepseek-v4-flash`, mas ele **raciocina**: 6,4s de
    mediana e **3 de 15 chamadas estourando o timeout de 8s** da limpeza — o ditado voltava cru. Com
    `reasoning_effort: "none"` ele cai pra 1,8s e acerta tudo. Daí o campo `llm_reasoning_effort`, que
    é **opcional de propósito**: vazio = a chave some do payload, porque mandá-la a um provedor que
    não a conhece é um 400 que derruba a limpeza inteira.
  - **Regra de prompt só funciona com exemplo de entrada e saída.** A regra "aplique as correções que
    a pessoa falou" era a razão de ser da limpeza e falhava 0/3 em dois modelos: eles *pontuavam* a
    correção ("A primeira é o custo do carretel. Não, desculpa. A primeira vai ser…") em vez de apagar
    a versão errada. Trocar o verbo por **APAGUE** e colar um par entrada/saída levou a 3/3. Mesmo
    padrão na regra 4 (`barra` → `/`, `traço traço` → `--`): sem o par, o `gpt-oss-120b` deixava a
    frase literal 3/3. Toda regra nova aqui **nasce com exemplo**, e com um contra-exemplo quando ela
    pode generalizar demais ("o ponto principal", "a barra de rolagem" não podem virar pontuação).
  - **Vocabulário vai pra Whisper, não pro LLM.** O `prompt` da API é enviesamento de decodificação,
    e é onde `hangar-send` para de sair "CP send". Consertar depois é impossível por construção: a
    limpeza tem ordem explícita de **preservar** nome próprio como veio, então o que a Whisper errou
    chega errado no fim. `VOCAB_BASE` (termos do app, valem pra todo mundo) + `ditado_vocabulario`
    (o que é de uma pessoa só), truncados em `_VOCAB_MAX` porque a API corta em ~224 tokens **calada**.
    `language=pt` fixo pelo mesmo motivo: sem ele, frase curta cheia de jargão inglês voltava em inglês.
  - Cuidado de cota: o prompt novo tem ~940 tokens por chamada (era ~400). No plano gratuito da Groq
    (8000 tokens/minuto) isso não incomoda um ditado por vez, mas **estoura em teste automatizado** —
    um 429 lá é cota, não qualidade; separe os dois antes de culpar o modelo.
  - **Três estilos, escolhidos na pill ao lado do microfone** (`ESTILOS_DITADO`, `ditado_estilo`,
    `components/DitadoEstiloPopover.svelte`): `limpar` (só tira hesitação e pontua), `prosa`
    (reorganiza e corta repetição — o padrão) e `briefing` (vira documento com seções). A pill fica na
    barra do composer, ao lado do microfone, e abre o MESMO popover do esforço — não um modal: é
    decisão do tamanho de escolher o esforço, e cobrir a tela pra isso é desproporcional. Existem
    porque a mesma limpeza não serve pros dois usos: ditar "abre o narrar.py" e ditar um pedido de
    dois minutos. Quem lê o estilo é o backend, então o atalho Ctrl+Espaço já grava no estilo
    escolhido sem saber que ele existe. **`briefing` é rebaixado pra `prosa` abaixo de
    `_MIN_PALAVRAS_BRIEFING`** — sem isso ele punha um `**Objetivo**` em cima de uma linha só.
  - **A trava de honestidade mudou de forma porque a antiga proibia o que o usuário pediu.** Contar
    palavra nova crua (o guarda antigo) rejeitava qualquer estruturação: `Objetivo:`, `-`, e até
    escrever "tô" como "estou" contavam como conteúdo inventado — 8 "palavras novas" num ditado
    real, com 100% do conteúdo preservado. Agora são duas medidas, e as duas foram calibradas
    contra os mesmos casos: **cobertura** (quanto do conteúdo da pessoa sobreviveu; pega o modelo
    que resumiu ou respondeu) e **`_conteudo_novo`** (palavra de conteúdo que ela não falou). Medido: defeito 4 palavras novas, limpeza honesta 0, prosa real 1 → teto 2. **Cobertura
    sozinha não separa** (defeito 79%, prosa legítima 75%), e é por isso que as duas coexistem.
  - **O `briefing` NÃO paga a trava de invenção** (`_Travas.cobra_invencao`), e isso é decisão do
    usuário, não descuido: "no briefing minhas palavras vão mudar; se eu estiver em prosa, aí
    beleza, não mudar minhas palavras". `limpar` e `prosa` não reescrevem — um pontua, o outro
    reordena —, então ali palavra nova é palavra que a pessoa não disse. O briefing reescreve por
    definição, e cobrar dele é recusar o serviço pedido: medido, um briefing bom com 98% de
    cobertura foi rejeitado por 4 "invenções" que eram conjugação. Ele segue protegido pelo teto de
    tamanho, pelo piso de cobertura e pela recusa de saída vazia.
  - **Comparação é por RADICAL** (`_radical`), não pela palavra inteira. `clicava`/`clico`/`clicar`
    caem no mesmo balde. Sem isso a trava punia conjugação — a mesma classe de erro que
    `_CONTRACOES` resolveu pra `tô`/`estou` e que voltou por outra porta. **Mas a vogal final só cai
    com prova de verbo no próprio texto** (`_raizes_de_verbo`, alimentado pelos DOIS textos): cortá-la
    sempre juntava `posto`/`posta` e `conta`/`conto` no mesmo radical — o par que o comentário do piso
    usava como exemplo do que não podia acontecer —, e aí trocar "a conta do cliente" por "o conto do
    cliente" passava com 0 palavra nova e 100% de cobertura, calado, justo em `limpar` e `prosa`.
    Sufixo de verbo (`ava`, `ando`, `ar`, …) e derivação (`mente`, `dade`, …) cortam sempre; plural
    (`s`) também. Contra-exemplo travado em `test_troca_de_genero_ainda_e_palavra_nova`.
  - `_CONTRACOES` iguala fala reduzida à forma escrita (`tô`→`estou`, `pra`→`para`) **antes** de
    qualquer comparação. Sem isso a limpeza melhora o texto e é punida por isso.
  - **Raciocínio piora e não é questão de calibragem.** Testado com os dois ditados reais: com
    `reasoning_effort` ligado, 4 de 9 execuções estouraram 25s e a única prosa que voltou levou
    14,9s, contra 2,3–3,2s desligado. Num teste anterior o modelo pensando ainda comeu o "não o
    redis" de "usa o postgres não o redis", lendo negação como autocorreção. Pensar sobre um texto
    vira interpretar o texto, e aqui interpretar é o defeito.
  - **Quem manda no estilo é a PILL, não a config** (`?estilo=` no `/transcribe` →
    `narrar._estilo_efetivo(cru, pedido)`). O estilo mora no servidor, mas o app o lê **uma vez por
    carga de página** (`lib/ditadoEstilo.svelte.ts`): uma troca feita noutra aba ou noutro aparelho
    nunca chegava na tela aberta, e em 21/08/2026 a pill dizia "Só limpar" enquanto o servidor
    guardava `briefing` — o ditado voltou estruturado sem ninguém ter pedido. O front manda junto o
    rótulo que a pessoa **leu antes de falar**, e ele vence; ausente ou desconhecido, a config
    decide como sempre. Duas amarras: o front só manda quando o store já leu o servidor
    (`ditadoEstilo.pronto` — mandar o padrão chutado seria o app sobrescrevendo a escolha dela com
    palpite), e o popover **revalida** ao abrir, pra a lista parar de exibir valor de horas atrás.
  - **O teto de tempo é rede contra pendurar, e ele mora nas DUAS pontas.** O do navegador era
    120s (`lib/api.ts`) enquanto o backend podia gastar 120s de Whisper **mais** a limpeza: a
    requisição era abortada com o trabalho em curso e a pessoa perdia o ditado inteiro por causa do
    relógio do cliente. Hoje: 300s no cliente, e 60/90/120s por estilo no servidor (subidos em
    21/08/2026 — o `muse-spark-1.2-contributor-free` do OpenCode Zen levou 16,4s pra limpar UMA
    frase, contra ~1,2s do `gpt-oss-120b` na Groq). Quem estoura ainda **não perde o áudio**: o
    `Composer` guarda o `File` da tentativa que falhou e oferece "Transcrever de novo" ao lado do
    erro — o áudio já existe, mandar a pessoa repetir dois minutos de fala é que era o defeito.
  - **O provedor da limpeza é trocável pela tela, e não só a Groq** (Configurações → Servidor →
    Avançado: Endpoint / Chave / Modelo / Raciocínio do LLM → `llm_*` em
    `~/.claude/runtime-config.json`). `_provedor()` só lê `llm_api_key` quando há `llm_base_url`
    próprio; endpoint vazio reutiliza a `groq_api_key` somente quando a transcrição também usa o
    serviço padrão. E o **briefing tem provedor próprio**
    (`llm_briefing_*`, `_provedor("briefing")`), porque os dois usos não pedem o mesmo modelo:
    limpar e prosa querem rapidez — a pessoa está olhando o campo esperando o texto —, o briefing
    quer quem estrutura melhor e pode demorar. Medido aqui: Groq/`gpt-oss-120b` 2,1s no limpar,
    OpenCode Zen/`muse-spark-1.2-contributor-free` 9,0s no briefing. O perfil sai do **estilo**,
    nunca de um flag à parte, e endpoint de briefing vazio cai no provedor de sempre. Provedor
    lento muda o que as travas veem:
    medido no muse-spark, um ditado com autocorreção longa cai pra 62% de cobertura e o estilo
    `limpar` (piso 0,80) devolve o cru com aviso — o modelo apagou a versão corrigida, que é a
    regra funcionando, mas o piso de `limpar` não foi calibrado nele.
  - **Provedor que falha cai na assinatura Claude da própria máquina** (`narrar._via_claude`), e o
    caminho é o `claude -p`, não o SDK — o `claude-agent-sdk` roda esse mesmo binário por baixo,
    seria dependência nova pra chegar no mesmo `subprocess`. O gatilho é falha do PROVEDOR (HTTP,
    rede, JSON inválido, payload sem texto); **sem chave configurada continua 503**, porque config
    ausente é pra corrigir na tela, não pra mascarar gastando cota. Falhando os dois, quem sobe é o
    erro ORIGINAL do provedor — "o plano B também falhou" é ruído em cima do que a pessoa conserta.
    O que motivou: em 08/09/2026 o OpenCode Zen respondeu **500 nos dois** modelos que uma chave
    `contributor` alcança (`muse-spark-1.3-contributor` e `1.2-contributor`; o `1.2-…-free` virou
    401 "not supported", e glm/deepseek dão 400 nessa chave), e cada ditado voltava cru.
    Três números medidos no mesmo dia, com o system prompt real do estilo `limpar`:
    **sonnet 3,6–4,5s contra haiku 27,8–39,2s** (consistente em 3 rodadas, não é primeira chamada —
    daí o sonnet fixo); **`--tools ""` leva a entrada de ~18.900 tokens pra 466**, porque o caro são
    as definições das ferramentas, não o prompt; e o par `--setting-sources ""` + `--strict-mcp-config`
    evita carregar settings/hooks/skills e subir servidor MCP pra limpar uma frase. O prompt vai por
    **stdin**: ditado de dois minutos passa do limite de argv e apareceria inteiro no `ps`.
    Duas coisas que o fallback NÃO muda, medidas: o texto dele passa pelas mesmas travas (um resumo
    volta como cru, igual ao do provedor), e a `_cobertura` continua rejeitando o ditado curto cheio
    de `barra`/`traço traço` — 0,727 contra o piso 0,80 de `limpar`, idêntico pela Groq.

## Transcrição no Rust e envio encerra o ditado

**Rotas públicas e auxiliares (28/10/2026):** `/api/dictation/transcribe`,
`/api/ditado/relimpar`, `/api/dictation/models` e status/teste de provedores de transcrição
chamam os motores dentro do Rust. As portas Python não as atendem nem repassam: por elas
(convidado com login próprio, 8768) e no modo `python`, o ditado responde 404.
Desde 09/11/2026, transcrição e organização leem a configuração efetiva pelo `RuntimeConfig`
do Rust, preservando a precedência do arquivo sobre o ambiente, os provedores em ordem,
a opção legada e o vocabulário. A rota interna `/internal/transcription/config` foi removida;
as pontes de catálogo só ficam onde ainda têm consumidores. TTS é outra capacidade: sua migração e a dos
consumidores de narração estão descritas em [Leitura, narração e traduções no Rust](#leitura-narração-e-traduções-no-rust-29102026).

As referências de equivalência vêm da execução do Python antes da remoção e estão escritas em
`crates/hangar-server/tests/it/dictation_public_cases.rs`. Elas incluem validação da borda HTTP,
erros acumulados de query, avisos e seleção de provedor; os testes públicos Rust verificam
também autorização, limites, conta e referência da conversa. A contagem de MCP inclui a
requisição externa ao serviço, separada das rotas que suas ferramentas chamam.

Diferença aprovada na migração: áudio acima de 100 MiB enviado em blocos, sem
`Content-Length`, recebe 413 `request body too large`, como o tamanho declarado. O Python
retornava 500 nesse caso. Outros erros de leitura
mantêm seu tratamento. Catálogo, status dos provedores e transcrição/teste conservam os tetos
públicos de 60, 15 e 180 segundos, incluindo espera por configuração e consultas concorrentes.

Em 09/10/2026, a issue 116 separou instalação e execução do Whisper: o usuário instala
whisper.cpp, modelo e FFmpeg, e informa seus caminhos no servidor escolhido. O Hangar inicia
um processo próprio em loopback, comprova que a porta pertence a ele, serializa inferências e
encerra sua árvore na saída. WAV PCM mono de 16 kHz não exige conversão; outros formatos usam
o conversor configurado ou o FFmpeg no PATH. Erro local não cria reserva externa: a lista
salva é a única ordem de serviços.

O `hangar-server` atende STT pela ponte privada autenticada. Protocolo interno 51 nos dois
lados. Multipart HTTP, parser JSON, vocabulário, cotas e processo local estão no Rust; o motor
antigo de `transcribe.py` foi removido. O Python mantém autorização e upload das rotas públicas,
DTOs e organização LLM, que são capacidades compartilhadas. Sem Rust, transcrição responde 503
visível; não executa outro motor. Serviços compatíveis com OpenAI aceitam chave opcional,
ElevenLabs conserva chave própria e o teste de um serviço nunca passa à reserva.

Enviar no nativo e no PWA para a gravação e espera o resultado completo. A intenção guarda
destino, rascunho e anexos; o resultado só envia se esses dados ainda correspondem ao clique.
Falha conserva conteúdo, e alteração durante a espera exige um novo envio. O fluxo manual
suprime a contagem do mãos-livres. No PWA, o último `dataavailable` entra antes de `onstop`,
as tracks são encerradas antes do resultado e uma permissão tardia não reabre o microfone.

Evidência focada: os testes nativos falharam com `Ready` em vez de `Stop`/`Wait` e os testes
do Composer falharam por nenhuma chamada de parada ao enviar. Após a mudança, os 19 testes
de ditado nativo e os sete casos de envio no PWA passaram. Os testes Rust usam um executável
real de fixture para conferir reutilização, concorrência e encerramento, além de HTTP real
para conferir multipart, JSON e autenticação da ponte.

Prova real da mesma data: uma frase de 120 caracteres em português gerada pela ElevenLabs
(`eleven_multilingual_v2`) foi convertida em WAV, WebM/Opus e M4A/AAC. Os seis pedidos pela
fachada Python e pela ponte privada Rust conservaram a frase completa: whisper.cpp oficial
`b5454`, modelo `small-q5_1`, em 2,63–3,20 s; OpenRouter com `openai/whisper-large-v3`, em
0,77–7,42 s. Binário e modelo tiveram SHA-256 conferido contra GitHub e Hugging Face. Esses
tempos são uma amostra, não garantia de latência. O padrão Groq existente continua
`whisper-large-v3`; migrar a linguagem não troca o modelo escolhido.

Na revisão do PR 141, uma inferência bloqueada revelou que o desligamento esperava o lock
do processo e podia ultrapassar o prazo do Supervisor. O desligamento agora cancela a
inferência, a conversão e a espera na fila antes de adquirir esse lock. Cancelamento não
aciona reserva externa. A inicialização do servidor e a configuração recuperam um registro
de processo órfão sem precisar iniciar outra transcrição. Fixtures com resposta bloqueada
comprovaram encerramento
em menos de 2 s e nenhuma chamada à reserva. O teste de áudio usa prazo de 300 s também na
mensagem de erro; o seletor do Expo tem trava síncrona até concluir ou cancelar a seleção.

O CI também expôs uma espera frágil na fixture de estado: o canal interno de SSE devolvia 404
para uma sessão declarada viva. A fixture agora mantém o canal aberto. O contrato com o Codex
instalado prepara a inicialização fria antes da leitura e ainda relê `unavailable` por até um
minuto, sem ampliar o prazo de produção.
Na captura, o executável temporário podia falhar ao nascer durante outros spawns. A fixture
Unix usa um link para um script imutável, com os parâmetros em arquivos separados, como o
observador de terminal já fazia. A espera bloqueada usa um pipe, sem atraso artificial.

## Áudio inteiro do ditado só depois do texto (26/12/2026)

No ditado em pedaços, parar mandava o último pedaço e o arquivo inteiro ao mesmo tempo. Diário de uso de 21/12/2026,
`dictation.client_timing` do celular contra o tempo da organização no servidor:

| Ditado | Organização vista pelo celular | Organização no servidor | Total |
|---|---|---|---|
| 9 pedaços | 32.282 ms | 4.977 ms | 43.376 ms |
| Outro, mesmo dia | 10.011 ms | 1.917 ms | — |

No primeiro, o pedido pequeno da organização levou cerca de 15,6 s só para chegar, e a subida terminou uns 30 s depois
do texto (`dictation.audio_unattached`): o arquivo tomava a banda. Em rede boa a subida leva de 60 a 530 ms, e adiá-la
não atrasa o texto. São dois ditados de um aparelho, não uma média; o ganho em rede fraca ainda não foi medido.

- **O Enviar não espera a subida, pedido durante o ditado ou depois do texto.** O texto da mensagem nunca leva o caminho
  da gravação, nos dois clientes; esperar só atrasaria a mensagem na rede fraca. A gravação que ainda sobe não entra no
  rascunho seguinte: fica nos anexos da sessão, e o diário registra `dictation.audio_unattached`.
- **Dois ditados seguidos no mesmo rascunho:** o áudio do primeiro, que termina de subir depois do segundo, ainda entra
  no rascunho dos dois.
- **Aplicar na volta à tela um ditado cuja subida ainda corre não apaga a cópia do celular:** quem a solta é a subida.
- **Limites, que já existiam e a subida mais tardia alarga:** subida que falha depois de a mensagem ter sido entregue
  descarta a cópia do celular; envio que falha depois disso devolve o texto sem a gravação, que fica só nos anexos da
  sessão; app encerrado entre o texto e o fim da subida perde a gravação, e o texto fica.

## Texto cru do ditado antes do organizado (26/12/2026)

Com o áudio já transcrito em pedaços, o texto ainda esperava a organização para aparecer. Medido no `dictation.client_timing`
de 29 ditados em pedaços:

| Etapa depois de parar | p50 | p90 | Máximo |
|---|---:|---:|---:|
| Último pedaço transcrito | 1.867 ms | — | — |
| Organização | 1.631 ms | 3.883 ms | 32.282 ms |

A segunda linha deixa de segurar o texto. O depois ainda não foi medido: na linha do diário, `last_piece_wait_ms`,
`organize_ms` e o total continuam, para comparar.

- **O áudio inteiro sobe depois do organizado, não do cru:** o pedido da organização ainda disputaria a banda.
- **No celular, a troca não avança a revisão do rascunho.** O ditado seguinte e o Enviar pendente esperam o rascunho por ela; se
  avançasse, o segundo ditado cairia em "Recuperar" e o Enviar seria cancelado sem ninguém ter mexido no texto.
- **"Organizando" existe só em memória.** App encerrado no meio fica com o cru, e os estilos do menu fazem o pedido de novo.
- **Falha da organização:** o cru fica com o aviso de sempre. No celular o aviso cancela o Enviar pendente; no desktop o cru é
  enviado, como antes.
- **Gravação sem corte como um pedaço só:** a regra de corte pede 8 s e uma pausa, então quem dita pouco esperava a subida do
  arquivo e a organização juntas. Vai inteira mesmo com pouca voz, porque não há outro pedaço com a fala.
- **Limite no celular:** tecla que o campo nativo ainda não entregou quando a troca chega traz de volta o texto com o cru. Nada do
  digitado se perde, mas a troca se desfaz e o menu recusa outra versão até a edição ser desfeita.

## Ditado longo em partes (26/12/2026)

O ditado aceita 30 min, e o iPhone e o desktop gravam WAV PCM de 16 bits, 16 kHz, mono: 32 KB/s, ou 57,6 MB em 30 min. OpenAI,
[OpenRouter](https://openrouter.ai/docs/guides/overview/multimodal/stt) e
[Groq no plano grátis](https://console.groq.com/docs/speech-to-text) recusam arquivo acima de 25 MB (100 MB no plano pago do
Groq), o que dá cerca de 13 min. Acima disso, quando os pedaços da fala falhavam e o arquivo inteiro assumia, a
transcrição falhava sempre. O [ElevenLabs](https://elevenlabs.io/docs/api-reference/speech-to-text/convert) aceita até 5 GB e não
precisa de divisão.

- **20 MiB por parte**, uns 10 min: 30 min viram três partes de cerca de 19,2 MB. O OpenRouter também corta em 60 s o
  processamento de cada pedido, e a parte menor ajuda nisso.
- **As partes vão uma por vez**, no mesmo prazo por serviço e total de antes: três pedidos juntos viram 429 em servidor que
  atende um só, e o 429 sem `retry-after` deixa o serviço uma hora de fora. Com o teto de 30 min escolhido são 600 s
  por serviço e 1800 s no total: 57,6 MB cabem com uma subida de 0,8 Mbps, mais o tempo do serviço. O ditado sem sessão
  continua limitado aos 180 s da rota pública, que pedem uns 2,6 Mbps só para a subida.
- **Sem FFmpeg**: comprimir resolveria o tamanho, mas exigiria o conversor em toda máquina.
- **Parte muda** (média de cada 200 ms até 100 de 32767, bem abaixo do piso de voz do app) não é enviada: voltaria sem
  texto e derrubaria as outras. Ruído alto sem fala ainda pode falhar com `transcription_empty`.
- **Limite no Android:** ele grava AAC, que não é dividido; pela conta, a 128 kbps passa de 25 MB depois de uns 26 min.

Contas pelo formato do arquivo e limites lidos na documentação de cada serviço; nenhum ditado real longo foi enviado.

## Formato de áudio que o modelo recusa (26/12/2026)

Na conversa nova do celular, um ditado de 2 a 3 minutos em `.m4a` falhava sempre com `cohere/transcribe-2`, também em
"Transcrever de novo", e a tela só dizia "recusou o pedido (HTTP 400)". O OpenRouter respondia que o modelo não aceita `m4a`, só
`flac`, `mp3`, `mpeg`, `mpga`, `ogg` e `wav`. Os formatos que os aparelhos gravam, por modelo do OpenRouter:

| Modelo | wav | m4a | webm |
|---|---|---|---|
| `mistralai/voxtral-mini-transcribe-3-1` | aceita | aceita | aceita |
| `mistralai/voxtral-mini-transcribe` | aceita | aceita | aceita |
| `openai/whisper-large-v3-turbo` | aceita | aceita | aceita |
| `deepgram/nova-3` | aceita | aceita | aceita |
| `cohere/transcribe-2` | aceita | recusa (400) | recusa (400) |

- **Converter só depois da primeira recusa.** Quatro dos cinco aceitam o original, que é menor que o WAV e dispensa o FFmpeg.
- **Depois dela, converter antes.** Neste PC, 3 min de `.m4a` viram WAV em 0,12 s, e só a recusa de um áudio de 3 s leva de 0,56 a
  0,72 s. A tentativa perdida acontece uma vez por endereço, modelo e extensão; o reinício do servidor esquece.
- **Só se lembra do que foi transcrito depois de convertido:** o 400 sozinho não prova que a causa é o formato.
- **A conversão antecipada usa no máximo metade do prazo do serviço**, para um FFmpeg travado ainda deixar tempo ao original.
- **A resposta decide, não uma lista de modelos:** ela envelheceria a cada modelo novo.
- **O 400 também sai por outros motivos**, como nome de modelo errado. Com FFmpeg, o segundo pedido falha e a tela mostra a recusa
  dele; sem FFmpeg não dá para saber, e por isso o texto diz "parece não aceitar".
- **WAV convertido acima de 20 MiB segue a divisão em partes** de [Ditado longo em partes](#ditado-longo-em-partes-26122026).

Os mesmos argumentos do `normalize`, num FFmpeg real, geraram do `.m4a` recusado um WAV que o `cohere/transcribe-2` transcreveu
certo. O caminho inteiro dentro do `hangar-server` só tem prova com serviço e conversor falsos.

## Modelos da transcrição e chave conferida (26/12/2026)

O modelo era um campo de texto: nome errado só aparecia no ditado seguinte, e nada dizia qual era rápido ou barato.

- **A unidade do preço varia.** `GET /models?output_modalities=transcription` do OpenRouter trouxe 45 modelos, 5 deles `:batch`.
  `pricing.prompt` é por segundo na maioria (`0.000025` no `cohere/transcribe-2`), por hora nos dois `mai-transcribe` e no
  `azure-llm-speech` e por token no `gpt-4o-transcribe`, sem campo que diga qual. A página de cada modelo mostra a unidade, e a
  tabela veio dela.
- **Os quatro sugeridos por hora de fala:** Cohere Transcribe 2, US$ 0,09 (o [anúncio da Cohere](https://cohere.com/blog/transcribe-2) dá
  o mesmo valor por segundo); Voxtral Mini Transcribe 3.1, US$ 0,21 ([Mistral](https://docs.mistral.ai/inference/pricing), US$ 0,0035
  por minuto); Whisper Large V3 Turbo, US$ 0,012 ([DeepInfra](https://deepinfra.com/openai/whisper-large-v3-turbo), US$ 0,0002 por minuto);
  Voxtral Mini Transcribe, US$ 0,18, só na página do OpenRouter, porque a Mistral já não o lista. É o preço de entrada: outro provedor do mesmo
  modelo pode cobrar mais (Groq e Prime Intellect, US$ 0,04 no Turbo).
- **ElevenLabs tem lista fixa** (`scribe_v3`, `scribe_v2`, `scribe_v2_medical`), da
  [página de modelos](https://elevenlabs.io/docs/overview/models). O `scribe_v1` está descontinuado e os de tempo real usam outra rota.
- **Chave inválida respondeu 401 nos quatro provedores.** Chave restrita do ElevenLabs responde 401 com `missing_permissions`, e a da OpenAI, 403
  com "Missing scopes": as duas ainda podem transcrever. O 403 nunca recusa: ele também sai por país, rede ou bloqueio, sem julgar a chave.
- **OpenRouter entra pela fila, não por `groq_api_key`:** a tradução do pensamento usa essa chave no Groq. Por isso desvincular
  o OpenRouter ou o ElevenLabs deixa essa chave no lugar, e o ditado volta a ela.
  Excluir do cadastro a própria chave do Groq a tira também dali, salvo com outra igual cadastrada.

Chaves inválidas testadas nos endereços reais. As respostas de chave restrita vêm de relatos públicos, que divergem entre 401 e 403 na OpenAI
(os dois são aceitos); nenhuma chave dessas foi testada aqui.

## Transcrição, organização do texto e leitura são capacidades separadas

(`VozSettings.svelte` + `transcribe.py` + `narrar._provedor`, 17/09/2026.) A tela móvel mostrava
`Voz` duas vezes, depois `Ditar`, `Transcrever`, duas chaves de LLM sem relação explícita e ajustes
de voz que só funcionam com ElevenLabs. A captura real também mostrou o efeito mais perigoso do
vocabulário: uma chave de outro serviço de transcrição parecia poder alimentar a organização do
texto, mas o backend a enviaria para o endpoint padrão do LLM.

- A transcrição tem endpoint e modelo próprios, compatíveis com a API da OpenAI; vazios preservam
  o serviço e o modelo anteriores. O nome do provedor padrão aparece só no guia de criação de chave,
  não no rótulo da capacidade.
- Endpoint próprio de transcrição torna a chave exclusiva do áudio. Sem `llm_base_url` e
  `llm_api_key` próprios, a organização fica indisponível; a chave nunca viaja para o host padrão.
- ElevenLabs e comando local são alternativas de leitura. Voz, amostra e naturalidade só montam
  dentro da opção ElevenLabs; comando local não finge oferecer controles que não entende.
- `null` no `POST /api/config` remove o override e volta ao valor do ambiente. A tela oferece essa
  ação apenas quando `origem == app`; valor vindo do `.env` continua visível, mas não apagável pelo
  navegador.

## Grupo: o protocolo é do HOOK, a saída é de UMA esteira, e o anti-loop é do backend


  (`app/pair_texto.py` + `hooks/pair_hook.py` + `api._avisar_saida` + `registry._varrer_pares_mortos`,
  02/09/2026). Os nomes Python abaixo são a origem das regras: desde 20/10/2026 o texto mora em
  `groups/text.rs`, o hook é o `hangar-server pair-context`, a varredura é `groups/sweep.rs` e, em
  grupo entre máquinas, `pulados` lista quem ficou sem o aviso
  ([grupo entre máquinas](#grupo-entre-máquinas-do-dono-uma-dona-um-gid-e-fila-em-disco-20102026)).
  Decisões que fecham furos medidos na análise daquele dia:
  - **Protocolo reinjetado no `SessionStart`** (`startup|resume|clear|compact`) a partir do sidecar
    `.hangar-pair/<nome>.json`. O prompt do `--pair` sumia no `/clear` e na compactação; o badge
    ficava e o modelo esquecia os pares. O `pair_dir` vai por argv porque é o do BACKEND — sessão em
    `--conta` tem `CLAUDE_CONFIG_DIR` próprio, e o sidecar não mora lá. Por isso os textos moram em
    `pair_texto.py`, stdlib-only (mesma regra do `engines.py`).
  - **Protocolo só pro recém-chegado** (`snap[m] is None`), sem lista de membros; veterano não
    recebe nada. Adicionar o 5º membro disparava 5 prompts de 1,5KB, 4 redundantes. Em 26/09/2026
    o "fulano entrou" também saiu: na native-parity os árbitros receberam 269 avisos do painel
    (175 entradas, 67 saídas), que viraram 64 turnos próprios, 54 sem efeito, e a lista de membros
    envelhecia a cada troca de sessão. O grupo passou a ser consultado (`sessions` com `grupo`,
    rodapé `# seu grupo:` do `--list`). Grupo com `orq: true` no sidecar (`--pair --orq`, e o
    vigia) não recebe nem o protocolo: o comum mandava falar 1:1 livre, criar `grupo-<gid>.md` e
    trocar de branch, contra o kick-off; o hook reinjeta uma frase que aponta pro kick-off.
  - **Tarefa diferente da existente é 409** sem `--substituir-tarefa` — cada `--pair` de um árbitro
    sobrescrevia a de todos, calado.
  - **Saída não avisa os locais que ficaram** (26/09/2026, mesma medição acima): recado pra quem
    saiu volta "sessão não encontrada". Ficou o risco de uma sessão nova com o nome reusado receber
    recado dirigido à antiga. Remoto continua por `/unpair-remote` no unpair e no kill, senão o
    sidecar de lá fica órfão; na varredura só loga (sem rede no laço da varredura).
  - **Varredura de morto fora do app roda num laço próprio de 2 s (`api._pair_sweep_loop` →
    `registry.sweep_pairs`), fora da descoberta, e três coisas a seguram:** contador DE CLASSE
    (`_pair_ausencias`); ausência confirmada por **tempo** (`_PAIR_AUSENCIA_MIN_S`), não por número
    de polls, porque `kill()` e `rename()` deixam o nome ausente de propósito por um instante; e
    lista que falha levanta antes de varrer (lista vazia = tmux fora = não varre), senão dissolvia
    todo grupo da máquina. Saiu de dentro do `list()` em 05/10/2026 (lista-estado, Task 16): com o
    Rust dono da descoberta, o `list()` do Python não roda. O dict de classe (`_pair_ausencias`) é
    limpo com `pop(n, None)`, nunca `del` — as 4 instâncias varrem concorrentemente e outra thread
    pode já ter tirado a mesma chave.
  - **`--group` recusa `[grupo:`/`[de:` reencaminhado e limita 5/min por gid** (429). Todo membro
    recebe pelo backend (escada abaixo); `pulados` fica vazio e é mantido só por compatibilidade.
  - **Recado de sessão-irmã: o backend escreve no socket nativo do Claude Code; o modelo nunca
    escolhe transporte.** Escada em `_send_one`/`_send_one_headless`: socket nativo → plugin sem
    tecla → tmux → fila; `hangar-send` só imprime "entregue"/"na fila"/erro. Até 21/09/2026 o
    script RECUSAVA (código 3) quando os dois lados tinham socket e mandava o modelo usar
    `SendMessage`; a `tardis-control` leu a recusa como entrega e um kick-off pra sessão
    recém-nascida se perdeu. A frase "o socket do Claude Code está fora do alcance do backend"
    era suposição: medido em 21/09/2026 com um socket falso capturando o `SendMessage`, o quadro é
    uma linha JSON (`{"msgV":1,"msg_id","type":"user","message":{"role","content":"<cross-session-message
    from=… from-name=… from-mode=…>…</cross-session-message>"},"priority":"next","from":"uds:…"}`),
    sem autenticação no Linux (token só no Windows), e um cliente Python entregou numa sessão viva
    (`app/uds_messaging.py`). O pid/socket vem do registro do próprio CLI
    (`<config>/sessions/<pid>.json`, campo `messagingSocketPath`), que cobre a sessão sem terminal —
    `inbox_socket_of` pelo pane devolvia `null` nela. `from` é endereço de RESPOSTA: o backend liga
    `cc-socks/<pid>.sock` próprio pra receber `peer_message_status` (retido/recusado) e avisa a
    remetente com `[painel: entrega de recado]`. O recado vai com o prefixo `[de: X]` no corpo e o
    parser não o dobra (`_PEER_PREFIXO_RE`), pra `[grupo:]` sobreviver ao envelope.
    Desde a #145 os recados da fila das sessões Claude (com e sem terminal) são escritos pelo Rust,
    com a caixa de entrada dele; a escada acima e a caixa do Python seguem para os recados que
    nascem no Python (grupo, par, broadcast, MCP).
  - **O `from-mode` do envelope sai do modo real da sessão, nunca do padrão da conta**
    (`_classe_modo`, 05/10/2026). Com `crossSessionInbound` sem valor, o Claude Code 2.1.289 só
    entrega direto quando a classe declarada (`bypass`/`prompting`) é igual à do receptor; se for
    diferente, abre o diálogo "Held message from another session" (`holdCause: mode-mismatch`).
    A memória do pane é GRAVADA pelo session-id (stem do jsonl: `state.py` e as rotas de
    permissão) e era LIDA pelo nome da sessão, então quase nunca era achada; o código caía em
    `modo_da_conta`, e um `settings.json` com `"defaultMode": "default"` declarava `prompting`
    para sessões lançadas com `--permission-mode bypassPermissions`. Todo recado entre sessões em
    bypass parava no diálogo. Os três leitores (`_classe_modo`, `para_headless` e a origem da
    transferência) agora passam por `permission_mode.session_non_plan_mode(jsonl)`: memória pelo
    session-id e, sem ela (sessão sem monitor ou backend reiniciado), o `permissionMode` que o CLI
    grava em cada fala do transcript. `plan` é pulado porque o receptor conta plan vindo de bypass
    como bypass. Pôr `crossSessionInbound: "accept"` também resolveria, mas desligaria a proteção
    do receptor contra uma sessão que pede aprovação mandar outra rodar sem pedir.
  - **Sessão com terminal recém-aberta: o modo de abertura (argv do agente) vem antes da conta**
    (15/10/2026, Claude Code 2.1.300). O aviso `[painel: …]` não tem remetente, então a classe é a
    do alvo, e o Rust (`message_class`) caía no `defaultMode` da conta quando ainda não tinha lido o
    rodapé nem o transcript tinha `permissionMode`. Medido com duas sessões Haiku em
    `--permission-mode bypassPermissions` numa conta com `"defaultMode": "auto"`: pareadas logo após
    a criação, a primeira a nascer ficou com "Held peer message" (`prompting` × `bypass`); pareadas
    cerca de 20 s depois, ou depois de um prompt, as duas receberam o aviso. A ordem agora é: modo
    confirmado no rodapé, `permissionMode` do transcript, `--permission-mode` (ou
    `--dangerously-skip-permissions`) do argv do `claude` e, por último, a conta.
    `--allow-dangerously-skip-permissions` só põe o bypass no ciclo e não conta como abertura. Sem
    terminal, o sidecar já traz o modo de abertura. O caminho Python (`_classe_modo`), que só decide
    com o Rust fora do ar, segue sem essa leitura.
  - **Aviso do app sai como `[painel: <rótulo com espaço>]`, nunca `[de: …]`** (`pair_texto.PREFIXO`,
    24/09/2026). Os avisos de grupo saíam `[de: hangar]` e terminavam em "Confirme em uma linha": o
    uma sessão solta num grupo pelo arrasto confirmou com `hangar-send hangar …` e o
    recado caiu na sessão `hangar` (nome padrão de quem abre o repo), que não era do grupo. O socket
    nativo também tira o remetente do prefixo (`separar_prefixo`), então o envelope dizia
    `from-name="hangar"`. Nome de sessão só tem `[A-Za-z0-9_-]` (`names.py`): rótulo com espaço
    nunca coincide com um. Teste real com três sessões Haiku: todas confirmaram no próprio terminal.
  - **Soltar uma sessão avulsa num grupo existente só entra**: o diálogo mostra a tarefa do grupo,
    sem campo nem "Sugerir", e manda tarefa vazia (o `join_group` herda). Campo e sugestão ficam
    para grupo novo ou fusão de dois grupos.
  - Contrato do grupo dissolvido vai pra `~/.hangar/pair-arquivo/`, não pro `unlink`.
  - **Teste que chega em `SessionRegistry.list()` ou num `pair.leave()` de último membro isola
    `pair.settings.projects_dir`, zera `SessionRegistry._pair_ausencias`, anula
    `registry.apos_saida_por_morte` e faz patch de `pair._arquivo_dir`** — sem as quatro, 2 vezes
    neste plano uma suíte verde mexeu de verdade no `~/.claude/.hangar-pair`/`~/.hangar/pair-arquivo`
    do desenvolvedor.

## Grupo de 1 só existe no grupo `orq` com execução `auto` viva

29/09/2026. Na `orquestrar-auto` o árbitro lança sozinho (`hangar-send --pair --orq` sem par) e
quem abre o time é o orquestrador; entre uma Task e outra o grupo volta a ter só o árbitro. Pela
regra antiga, grupo de 1 se desfazia e arquivava o `regras-<gid>.md`, que o orquestrador relê a
cada kick-off. Por isso o `leave()` segura o último membro enquanto `runs.group_phase(gid)` diz
`live`. "Viva" é o `orq.json` com `auto` e sem `execucao_fim`, não o batimento do vigia: o vigia
roda com `Restart=always` e o reinício deixa uma janela sem batimento, que dissolveria o grupo no
meio da execução. O outro lado: sem peers e sem execução viva, o hook de `SessionStart` (que lê o
arquivo do sidecar, fora do backend) reinjetaria o protocolo para sempre. A varredura do `list()`
(`pair.dissolve_lone_orq`) apaga o sidecar e arquiva o contrato quando a execução acabou, ou
quando nenhuma começou 1 h depois da última escrita do sidecar (`ORQ_LAUNCH_GRACE_S`): entre o
`--pair --orq` e o `execucao_inicio` o árbitro escreve o contrato e roda o `orq init`, e dissolver
ali trocaria o `gid` já anotado.

## Plan progress

(`app/planprog.py` + `registry._decorate_plan` + `PlanBar`/`PlanPanel.svelte`):
  the source of truth is the plan's own `.md` under `docs/superpowers/plans/` — no separate state
  file, `parse_plan` re-reads it and re-counts `- [x] **Step …**` on every discovery. Fenced blocks
  (` ``` `/`~~~`) are stripped **before** the regex runs, **preserving byte offsets** (chars → spaces,
  `\n` kept) — plans show example steps inside code fences, and without the strip a freshly-written
  plan is born "3/47 done" (measured on this very plan: 53 matched vs 48 real). The decoration runs
  **inside** the git `to_thread` (`registry.py:851`), never in the coroutine — same precedent as the
  2026-07-23 incident. `_list_sig` (`sse.py`) carries `plan_name` alongside `plan_done`/`plan_total`:
  switching from plan A to plan B that happens to also read `9/17` wouldn't re-emit the list and the
  chip would stick on the wrong plan — the same bug class as `engine`. `plan_tasks` (one `(done,total)`
  per Task) rides the payload too, because the segmented bar can't be derived from
  `task_idx`/`task_total` alone — it would lie whenever an earlier Task still had a pending step.
  `_plans_dir` climbs up to 6 levels looking for `docs/superpowers/plans/` but **stops at the first
  `.git`** — without that, a worktree with no plans of its own would climb into the main checkout and
  show someone else's plan ("no bar" is a limitation, "wrong bar" is a bug). Executing a superpowers
  plan: mark `- [ ]` → `- [x]` at the end of each Step — that's what feeds this feature.

**Rotas no Rust (13/10/2026).** `/plan`, `/plans`, `/plan-pin`, `/plan-step`, `/plan-archive`,
`/plan-preview` e o `GET /api/claude/customizations` saíram do Python para o `hangar-server`
(`list/plan.rs`, `plans/`, `claude_customizations.rs`). O rastreador de planos deixou a trava da
decoração da lista e virou um só para a lista e as rotas: antes o Python e o Rust tinham cada um o
seu eleito (sticky), e o painel podia mostrar um plano e a linha outro. A escrita mantém as regras
do Python: um byte por marcação sob trava global (duas marcações quase juntas, do celular e do
desktop, se desfaziam), só UTF-8, arquivar tudo ou nada sem sobrescrever `feitos/` e soltando o
pin do plano arquivado. As escritas entram na porta de entrada da sessão, como o `_transfer_guard`.
Convidado e Connect chegam pela ponte privada `/__hangar_server/forwarded`; no modo `python` as
rotas de plano respondem `erro_planos_precisa_rust`. Naquele corte, permaneciam no Python os
leitores usados pela decoração da lista e pelo bastão.

**Retirada dos leitores legados (07/11/2026).** `planprog.py`, seus testes exclusivos e a decoração
Git/plano do registry foram retirados junto com o montador Python do bastão. O bastão Rust usa
`list/plan.rs`; a lista e as rotas mantêm o rastreador compartilhado. Os JSON canônicos de
`contract_list` e seus consumidores Rust permanecem; somente o gerador/verificador dinâmico do
produtor Python retirado saiu. A prova Linux do bastão tem 59 testes aprovados no módulo e uma
função adicional de contrato local/remoto; o mapa de 71 funções discrimina execução, equivalência
pública e variantes privadas sem consumidor. Isso não comprova Windows real, clientes ou release
final. Evidências locais em `.superpowers/sdd/2026-11-06-git-without-python/conferencia.md`.

## Cota: cache em disco e espera após 429

(`app/cotas.py`, 14/09/2026.) O cache das cotas era só memória: cada restart do backend relia
todas as credenciais de uma vez. Três restarts em 3 min (14:04–14:07) fizeram a API de uso da
Anthropic responder 429 pras 5 contas Claude, e a aba Contas mostrou "não informa cota" com tudo
conectado. Duas regras: o cache vai pra `~/.hangar/cotas-cache.json` (pasta do Hangar, não da
conta) e o que está dentro do TTL volta do disco na subida; e fonte que levou 429 só vence de novo
depois de `_ESPERA_429_S` (10 min) — insistir no próximo poll só renova o 429. Sob pytest o disco
fica fora: a suíte gravaria fontes de mentira no arquivo real da máquina.

## Redefinições guardadas do Codex respeitam a janela semanal

(`app/cotas.py` + `codex_contas_api.py` + `ContasSettings.svelte`, 17/09/2026,
codex-cli 0.154.0.) `account/rateLimits/read` devolve `rateLimitResetCredits` junto das janelas, e
`account/rateLimitResetCredit/consume` gasta uma redefinição com chave idempotente. Na leitura real,
a conta padrão tinha zero e uma conta adicional tinha duas; ambas ainda possuíam cota semanal.

- A tela mostra quantidade, expiração e o reset de cada janela. Janela longa leva dia da semana,
  data numérica e hora (`dom 04/10 2h`), porque só o nome do dia fica ambíguo. O consumo só é
  habilitado quando a janela de 7 dias está em 100%.
- O backend relê `account/rateLimits/read` imediatamente antes do consumo e recusa se a janela
  semanal ainda tiver saldo. O botão não é barreira de segurança.
- Uma tentativa usa UUID e conserva a mesma chave ao repetir depois de falha de transporte.
  `alreadyRedeemed` é confirmação de uma tentativa anterior, não um segundo consumo.
- `nothingToReset` e `noCredit` são resultados sem sucesso. Todo resultado definitivo força nova
  leitura da credencial; falha nessa releitura preserva a informação de que o consumo já ocorreu.

## Registro de peer nunca grava loopback, e o endereço torto tem frase própria

(`frontend/src/lib/registrarPeerDoisLados.ts`, `lib/maquinas.ts`,
`components/settings/{ListaMaquinas,DetalheServidor,MaquinasSettings}.svelte`, 21/09/2026.)
Ligar "Recados entre sessões" entre duas máquinas desta malha deixava o par pela metade, e a tela
só dizia "Recados só de ida". Medido nas duas pontas: a viana guardava
`casa -> http://127.0.0.1:8765`, e `GET /api/peers/check` NELA devolvia
`{"estado":"estranho","identificador":"viana"}` — ela batia em si mesma. Com o endereço do
Tailscale a mesma chamada devolvia `{"estado":"ok","identificador":"casa","tempo_ms":35}`.

A causa é que o registro gravava no peer a URL que o NAVEGADOR usa para o dono (`meuBase =
dono.baseUrl`). No desktop essa URL é `http://127.0.0.1:8765`, que do outro lado do fio é o
próprio peer. **O padrão continua sendo a URL do navegador — ela é a única medida de verdade que
o aparelho tem —, mas loopback nunca: aí quem responde é `/api/alcance` do dono, que já mediu por
onde chegam nele.** Não é heurística de rede: loopback gravado num peer é errado por construção,
e falha PARECENDO registrado.

Três frases separadas onde havia uma. `estranho` ganhou tipo próprio (`ida_outra_maquina` /
`volta_outra_maquina`) antes do `parcial`, que é o balde genérico e engolia o único modo de falha
que se conserta trocando um endereço em vez de esperar a máquina voltar — e o bloco de correção
agora abre nele. E "não responde ou não tem identificador" virou três: o 401 é o token deste
aparelho recusado, a falha de rede é a máquina fora do ar, e o identificador vazio é um campo
para preencher — que passou a existir no detalhe de QUALQUER servidor com token aqui, gravando o
`CP_SERVER_ID` no `.env` dele. Antes, o aviso não tinha campo nenhum: era preciso trocar o
servidor da tela inteira para preencher o nome de outra máquina.

Um terceiro erro apareceu junto: o bloco de correção pergunta "qual endereço o X deve usar para
chegar aqui?" e gravava a resposta como `base_url` do PRÓPRIO X — consertava o lado oposto ao que
a frase promete. O endereço digitado é o do dono, e vai no peer.

## Servidor que não responde esfria; o interruptor manual não bastava

(`packages/core/src/esfriamento.ts`, `api.ts`, `frontend/src/lib/sessionsStore.svelte.ts`,
16/09/2026.) Máquina desligada era procurada para sempre. Medido com dois PCs Windows fora do ar
havia um dia: **87 tentativas em 15 minutos, mediana de 10 s entre elas**, cada uma pendurando até
o prazo inteiro — VPN para nó morto não recusa conexão, ela engole. Quem abria os sockets era o
app (Electron, pelo `ss -tnp state syn-sent`), por fora do backoff de 60 s que o stream de lista já
tinha. O único jeito de calar era `"enabled": false` no `peers.json`, que é interruptor MANUAL: a
máquina sumia do painel e só voltava quando alguém editava o arquivo.

**A primeira regra escrita não bastou, e o porquê importa.** Ela era uma escala de espera: três
falhas, 1/2/5/15 min, retomada automática. Medido no iPhone depois de publicada: as tentativas
caíram de 24/min para 7–15/min e **nunca chegaram a zero**, com silêncios de 101 s no meio (a
espera de 1 min funcionando). A causa é o iOS, que descarrega e recarrega o PWA em segundo plano o
tempo todo: cada retomada zerava o contador em memória e o aparelho recomeçava as três tentativas
por servidor.

A regra adotada naquele momento foi: **uma falha de REDE já marca o servidor como desligado, e ele só
volta a ser procurado quando a pessoa mandar** — não há retomada por tempo. O estado vai para o
`localStorage`, senão o recarregamento do app apaga o que já foi aprendido. Erro HTTP não conta: a
máquina respondeu, e marcá-la esconderia o erro que precisa aparecer. Abrir a lista dos offline na
barra lateral é o "buscar agora" e libera todos. `enabled: false` no `peers.json` continua
existindo para a máquina que se quer fora de propósito.

Uma resposta recebida em outra tela também comprova que a máquina voltou. Em 22/09/2026, o
Delphi-02 respondia à tela Máquinas, mas sua lista continuava na última sessão conhecida: os
clientes de peers/alcance não retiravam a marca de falha, e o stream encerrado não era reaberto.
Essas respostas agora liberam e reconectam somente o servidor que respondeu. Falha de rede
mantém a marca. Expandir o resumo dos offline não libera novas tentativas; Reconectar antecipa
a tentativa por servidor ou para todos, conforme o botão usado. Marca sem lista carregada aparece no
resumo offline, em vez de sumir.

Ainda em 22/09/2026, o usuário substituiu o bloqueio permanente por recuperação automática.
Agora cada falha agenda outra tentativa em 30 s, 1 min, 2 min, 4 min, 5 min, 10 min e,
daí em diante, 30 min. Uma resposta limpa a contagem; a próxima queda recomeça em 30 s.
Prazo absoluto e contagem ficam no armazenamento: recarregar não reinicia a espera nem libera
consultas antecipadas. A marca antiga sem prazo migra uma vez para 30 s. Expirar só permite
tentar; a marca offline sai quando há resposta. A regra também vale para o servidor ativo.
Sessões de uma rota offline ficam fora da agregação visual, preservando o cache interno; assim
uma rota indisponível não esconde uma cópia saudável da mesma sessão pela deduplicação.

Na mesma data, o Ctrl+R reproduziu uma falsa queda: o `EventSource.onerror` gravou a marca 6 ms
depois do `beforeunload`, antes do `pagehide`. A saída da página agora fecha os streams e cancela
seus prazos, protegendo também os fetches cancelados pela navegação. Eventos de uma conexão
substituída não alteram a atual. `pageshow` restaura os streams ao voltar pelo histórico, sem
apagar marcas de falhas reais.

Em 23/09/2026 o usuário pediu que máquina que já respondeu não passe pela mesma regra. Diário do
iPhone: o app abriu às 06:19:29 e foi para o segundo plano 1 s depois, antes de as listas
chegarem; na volta, às 06:19:45, o iOS entregou o erro do socket morto na suspensão 18 ms ANTES do
`visibilitychange`, e a marca de 30 s gravou. A liberação daquele dia só olhava quem tinha lista
ao esconder, então não soltou ninguém; fechar e reabrir o app herdava o prazo (restavam 19 s,
depois 14 s) até conectar em 89 ms às 06:20:23. Agora a última resposta de cada servidor fica
gravada (`hangar_servidores_responderam`, uma escrita por minuto no máximo). Quem respondeu nas
últimas 24 h não escala, fica sempre em 30 s, e é liberado na hora quando o app abre com a tela
à vista ou volta a ficar visível. Recarga em segundo plano continua respeitando o prazo, e a
máquina sem resposta há mais de 24 h volta à escala inteira.

Na mesma conversa o usuário apontou o resto do defeito: com o app em segundo plano a queda ainda
contava, marcava offline e cada nova tentativa escondida subia a espera. Falha com o app escondido
agora não chama `registrarFalha` (o `definirProtegido` cobre também os `fetch`), e a nova tentativa
escondida sai a cada 30 s fixos, para não martelar máquina desligada com o desktop minimizado.
O estado de segundo plano vem do evento `visibilitychange`, não do `document.visibilityState`:
o erro da suspensão chega antes do evento da volta, e só o evento garante que ele ainda cai como
segundo plano.

Ainda em 23/09/2026 a primeira espera de 30 s virou o problema: com o backend local reiniciando
(ou uma queda de um instante com a máquina no ar), a lista marcava a máquina em que a pessoa
estava como offline e só voltava 30 s depois, ou com Ctrl+Shift+R. Recarregar com o backend ainda
subindo gravava a mesma marca de novo. O usuário pediu que a primeira falha não espere. A escala
agora começa em 2 s e 5 s, e só a terceira falha seguida chega aos 30 s; quem respondeu nas
últimas 24 h sobe 2 s → 5 s → 30 s e para aí. Máquina desligada de verdade paga duas tentativas a
mais antes de esfriar, o que não pesa na VPN do iPhone (o problema lá eram 13–24 por minuto).

Só a escala não resolveu o restart: medido com `systemctl --user restart`, o backend levou 10 s
para parar e mais 4 s para subir, as três tentativas (2 s, 5 s) caíram dentro desses 14 s e a
máquina ficou offline 23 s DEPOIS de voltar. Por isso volta a proteção que existia antes de
22/09 (e que aquela data tinha tirado do servidor ativo): o servidor ativo e o dono da URL da
página nunca recebem a marca, e tentam de novo em 1, 2, 4, 8, 16 s até o teto de 30 s, em memória.
Marca antiga gravada para eles é apagada ao conectar.

**O custo real não era bateria, era a VPN do iPhone.** Com o cabo USB e o `idevicesyslog`, o log de
dentro do aparelho mostrou a mesma varredura acontecendo na extensão de rede do Tailscale
(`IPNExtension`), a 13–24 tentativas por minuto, cada uma um `open-conn-track: timeout opening ...
online=no`. O Tailscale iOS carimba o uso de memória nas linhas dele: a extensão ia de 26,6 MB para
31,9 MB num processo e de 35,1 MB para 44,9 MB no seguinte, contra o teto de 50 MB que o iOS dá a
uma Network Extension. Nas quedas a extensão **não morria** (seguia escrevendo no log), mas parava
de responder pelo caminho direto e pelo DERP ao mesmo tempo — que é o aviso `MagicSock Function
ReceiveDERP is not running` na tela, e o motivo de só religar a VPN resolver: processo novo,
memória zerada.

Duas hipóteses descartadas com medição pelo caminho, para não voltarem: não é o `AskUserQuestion`
(em toda a janela de queda, `app_pergunta_aberta` = 0, e o push nem está configurado nesta
máquina), e não é o IPv6 — a correlação era forte (1495 amostras boas em IPv4 contra 72 falhas em
74 amostras IPv6), mas com o IPv6 desligado na interface a queda voltou a acontecer em IPv4.

As sondas que produziram isso ficam em `~/.hangar/diag/` (da máquina, fora do repositório):
`sonda-iphone.py` amostra rede + estado do app a cada 2 s, e um coletor do `idevicesyslog` guarda o
lado de dentro do iPhone.

Em 29/10/2026 o usuário apontou que a lista inicial do Expo e do PWA mostrava, sem nunca sumir,
uma linha vermelha "<máquina> offline" por máquina fora do ar, e a máquina pode só estar
desligada. Cada nova tentativa regravava o slot com `error: 'offline'`, e o aviso vivia enquanto
durasse a queda. Agora o slot guarda a primeira falha da queda (`offlineSince`, em `patchSlot`),
e o aviso de queda só aparece por `OFFLINE_NOTICE_MS` (30 s, as primeiras tentativas) a partir
dela (`machineNoticeVisible`, `packages/core/src/sessions.ts`); um timer só por janela redesenha
a tela no fim. O início é gravado em registro próprio (`hangar_quedas`, `startOutage`/`endOutage`
em `esfriamento.ts`), senão cada recarga do PWA ou reabertura do Expo mostrava a linha de novo por
30 s. Ele não pode morar no registro do prazo de tentativas: o servidor ativo nunca ganha prazo,
"buscar agora" e a abertura do app apagam o prazo de quem respondeu nas últimas 24 h, e qualquer
resposta (ping, erro HTTP, `list_error`) o apaga também; com o início ali, a janela reabria em
cada um desses casos. Alternar entre offline e erro HTTP não reabre a janela: só uma lista boa encerra
a queda. Erro HTTP e os demais erros continuam à vista. Com todas as máquinas próprias fora e
nenhuma sessão, a lista vazia diz que elas estão fora do ar (texto neutro), não "Nenhuma sessão
ativa". A escala de esperas não mudou.

Em 05/11/2026 o usuário pediu que o Expo parasse de insistir em servidor desligado. O
`notebook-lhais` saiu do Tailscale em 03/11/2026 às 20:23 UTC, o mesmo dia em que a falha no iPhone
voltou a aparecer. A coincidência não prova a causa: em 16/09/2026 a VPN caiu duas vezes com o app
fechado. Mas a tailscale/tailscale#21773 descreve pacotes para um nó morto esgotando os 64 buffers
do `mem_ios.go`, e o diário tinha uma brecha: a falha da máquina era enviada à própria máquina a
cada 8 + 10 s, por fora do esfriamento. Agora o diário recua por destino sem rede até 30 min. Com
três falhas seguidas, servidor inativo não abre SSE depois de erro de rede nem é liberado ao
voltar ao app. As duas primeiras falhas mantêm a liberação de 23/09, para não voltar o erro falso
da suspensão.

Na mesma noite a queda das 21:13 mostrou que só recuar não bastava: o diário do iPhone teve 135
falhas em 8 minutos, até 31 por minuto, e o log do Tailscale repetiu o caminho direto a cada 100 s,
como na #21773. O usuário pediu que máquina desligada simplesmente parasse de ser procurada. É a
regra de 16/09, que ele trocou em 22/09 porque a máquina religada não reaparecia. Por isso o Expo
agora para o servidor (`parkServer`) e, a cada 5 min, pergunta a uma máquina ligada por
`/api/peers/check`: `falhou` e `nao_configurado` mantêm parado, e qualquer outra resposta prova que
ela está de pé. Parar exige outro servidor respondendo, porque na queda do túnel todas falham
juntas. O ativo nunca para. O PWA não recebe essa regra: a web não ganha recurso novo.

Em 22/12/2026 o dono pediu o fim da espera longa: máquina de volta levava até 30 min para reaparecer, e
voltar ao app não ajudava depois de três falhas. A escada passou a parar em 1 min (Expo e PWA), a volta ao
app tenta todos os que não estão parados e a pergunta sobre a parada caiu de 5 para 1 min. O motivo de
05/11 continua coberto pela parada: com outra máquina respondendo, nada sai do aparelho para a desligada.
Com todas fora, o celular tenta cada uma no máximo uma vez por minuto. A volta da rede é sentida pela
primeira máquina que responde, porque o app não tem módulo nativo de rede e somar um pede build novo na loja.

## Compartilhado por sessão, não por conexão

(`app/difusor.py`, `stats.Accumulator.
  compartilhado`, `registry._atualizar_git`, 04/09/2026). Três coisas que cada SSE refazia
  sozinho: o monitor de estado (desktop + celular = 2× `has-session` + `capture-pane` a cada
  0,75s), o acumulador de estatísticas (relia o transcript inteiro por conexão — 109–204ms num
  de 21 MiB, contra 0,08ms no acumulador já quente) e o git da listagem (`git status` + `diff`
  em série por sessão ANTES de publicar o estado; um repositório lento segurava o card de todas).
  O `Difusor` é genérico: uma fonte por chave, cada ouvinte recebe o último evento ao entrar
  (o monitor só emite em mudança) e cópia dos seguintes; a fonte morre com o último ouvinte. A
  chave do monitor leva o transcript, e o `__reset__` do `/clear` recria o `state_task`: o
  monitor fecha sobre o sid da conexão que o criou, e sem isso quem ficasse herdaria a closure
  de uma conexão já morta. O git agora sai da lista com o último número bom por cwd e atualiza
  em segundo plano (single-flight por cwd; resultado `None` não apaga o anterior — erro nunca
  vira "repositório limpo"). Custo: o primeiro poll depois de subir o backend sai sem badge de git.
  **Medido e NÃO mexido: o re-render da prévia a cada 33ms.** No app desktop (Electron, esta
  máquina), uma resposta de 9,8k chars em streaming = 797 atualizações da prévia, 2 long tasks
  (51 e 61ms), quadro p95 de 33ms, 5 quadros acima de 50ms em 38s. Não justifica trocar o
  parse inteiro por parse do último bloco (Markdown novo muda a leitura do anterior). No celular
  não foi medido — a sonda é `PerformanceObserver('longtask')` + `requestAnimationFrame` na
  página do chat, e teria que rodar no iPhone.

## MCP do Hangar: identidade no cabeçalho, o backend resolve; token nunca no pane

(`app/mcp_server.py`, `app/quem_chama.py`, `scripts/registrar-mcp.py`, 16/09/2026). As tools
`quem_sou`/`sessoes`/`enviar` são o `hangar-send` como tool tipada, servidas pelo backend em
`/mcp` com o SDK oficial `mcp` 2.2.0 (provado em Python 3.14.6 antes de decidir: a primeira
versão da spec propunha JSON-RPC à mão por duas dúvidas não verificadas, e a prova de cinco
minutos derrubou as duas). `app.mount()` passa por fora do `Depends(require_auth)`, então o
bearer é conferido num embrulho ASGI antes do sub-app; o gerenciador de sessões do SDK só roda
uma vez por instância, então o sub-app nasce no lifespan, não no import. A proteção contra DNS
rebinding do SDK fica ligada com `127.0.0.1`/`localhost` com e sem porta (o padrão só aceita
com porta e o teste em ASGI não manda porta). Erro esperado é `ToolError`, senão o modelo vê só
`Error executing tool`.
**Identidade**: quem chama manda `X-Hangar-Key` (sessão sem terminal), `X-Hangar-Pane` e
`X-Hangar-Session`; chave vence pane (o filho sem terminal pode herdar `TMUX_PANE` do pai),
pane vence nome (rename não reescreve o env do processo), pane em mais de uma sessão (psmux)
não resolve, e nada resolvido é erro — nunca `cli`. Mesma regra do `me()` do CLI, que continua
resolvendo localmente porque funciona com o backend caído. **Token**: Claude Code recebe pelo
`headersHelper` (script que lê o `backend/.env` a cada conexão); Codex por `http_headers` no
`config.toml` (0600). Nunca exportado no pane: `printenv` num turno mandaria o token pro
transcript. Prova ponta a ponta: `enviar` de `hangar-2` pra `cx-pergunta` entregou
`[de: hangar-2] …` e a resposta `ok` voltou pelo caminho de sempre.

**No Rust (16/10/2026, Task 12 da abertura única).** O `/mcp` passou ao `hangar-server`
(`crates/hangar-server/src/mcp/`, SDK `rmcp` 3.5.0); `mcp_server.py` saiu. Mesmas tools,
nomes, parâmetros e identidade; cada tool chama a rota pública que o CLI chama, por dentro do
processo. A sessão MCP fecha após 30 min parada, como no Python: o padrão do `rmcp` (5 min) não
conta a tool em curso como atividade e o `browser_goal` (até 300 s) perdia a resposta. O Rust
atende todo método de `/mcp`; o Python não tem a rota.

## Arquivo citado na conversa é editável, com a citação como consentimento

17/09/2026. Um arquivo fora da raiz da sessão abria no visor em modo leitura: `abrirExterno`
gravava `digest: null` e o `FileViewer` só liga o botão de salvar quando há digest. Quem
tropeçou nisso foi o caminho mais comum — o agente cita `~/.claude/settings.json` numa resposta,
a pessoa clica, a tela abre, e não dá pra mudar nada ali.

A trava que faltava para a escrita já existia para a leitura: `serve_file` só serve um caminho
que **aparece no transcript desta sessão**. Citado por quem usa ou pelo agente = consentido.
Ela virou `_resolver_citado()` e passou a valer para os dois lados, com `GET`/`POST
/api/sessions/{name}/file/text` ao lado do `/files/read` e `/files/write` da árvore: mesma
mecânica do `filetree` (teto de 512 KB, recusa de binário, digest da leitura, tmp+rename
preservando o modo), outra política de caminho — a raiz da sessão lá, a citação aqui. O
`filetree` ganhou `read_at`/`write_at`, que é a mecânica sem `_resolver`; `read_file` e
`write_file` continuam sendo `_resolver` + a mesma chamada.

**Por que a citação basta como autorização.** Quem tem o bearer do Hangar já pode mandar um
prompt e fazer o agente editar qualquer arquivo do disco. A escrita direta não amplia o alcance
de um invasor, só encurta o caminho. O risco que sobra é engano de quem usa, e contra ele valem
o digest (recusa se o arquivo mudou no disco desde a leitura) e o fato de o arquivo já estar
aberto na tela. A pasta `.git` fica de fora aqui também, pela mesma regra do `_protege_git`:
componente `.git` sobre o **realpath**, então `atalho -> .git` não escapa.

Medido ao vivo, backend reiniciado e front rebuildado: `GET /file/text` devolveu o digest de um
`/tmp` citado; `POST` com o digest certo gravou; com o digest velho voltou 409
`erro_arq_mudou_no_disco`; caminho nunca citado voltou 403 `erro_arquivo_nao_citado` nos dois
verbos; `.git/config` citado voltou 403 `erro_arq_area_do_git`. Na tela, pelo navegador
embutido: o arquivo de fora da raiz abriu com o botão **Editar**, e o Salvar mudou o conteúdo no
disco. Um primeiro teste com `/etc/hosts` deu 200 e parecia furo — era o transcript, que já o
citava 5 vezes; a trava estava certa e o teste, errado.

**Git, worktrees e arquivos sem motor Python (07/11/2026).** A implementação candidata reúne
contexto, autorização, validação HTTP, operações Git, scanner, árvore, leitura, escrita e entrega
no Rust. Os handlers Python, a pergunta `/internal/workspace/context` e a operação privada
genérica `/__hangar_server/workspace` foram retirados. `git_cwd` continua sendo a pasta de Git;
arquivos e execução usam `cwd`. Citações transferidas usam linhas originais de um ramo verificado,
com snapshot, digest e fronteira conferidos; não são reconstruídas dos eventos visuais.

A decisão aprovada bloqueia mutações durante transferência e mantém o redirecionamento nativo
de worktrees na retomada. Sem Rust não há reserva Python: o transporte autenticado preexistente
conserva seu 503; a rota retirada sem esse transporte recebe o 404/405 padrão daquela porta.

**Link `file://` codificado também é citação (03/12/2026).** O Antigravity cita arquivos como
`[a](file:///home/u/%C3%81rea%20de%20trabalho/a.pdf)`, e o app nativo pede o caminho decodificado
(`/home/u/Área de trabalho/a.pdf`), que não aparece escrito assim na conversa: Abrir e Baixar davam
403 em todo caminho com espaço ou acento. A checagem (`hangar-workspace`, `citations.rs`) passou a
aceitar também um link `file://` cuja forma decodificada (sem host local, sem `#`/`?`, com `%XX`)
seja exatamente o caminho pedido. Só o caminho inteiro vale; um link para `a (1).pdf` não autoriza
`a.pdf`. Decisão do dono no PR #692.
`/api/uso` também foi retirado inteiro do Python, incluindo dimensões não
Git; o relatório Rust completo permanece. A versão do processo Python é publicada pelo Rust a
partir da raiz do mesmo comando lançador, vinculada ao PID e nascimento; sem vínculo confirmado,
essa identidade fica indisponível, nunca é substituída pela versão do filho Rust.

Os auxiliares genéricos existentes continuam onde já estavam: o opener da lista, o leitor reverso
de permissão e o mapa de redirecionamento não executam Git. Os consumidores de terminais que
permanecem no Python foram conferidos no Linux com criação Rust e tmux/Python reais privados:
listagem e donos, fechamento, foco por substituto local, recusa de WebSocket alheio, perguntas,
sete respostas literais e encerramento de descendente. Uma função passou em 13,26 s, zero falhas
ou ignorados, fonte intacta e nenhum processo/listener restante. As provas Python diretas de
WebSocket válido, configuração global, Windows/mux e `close_all` permanecem. Não houve prova
Windows real, de tela, diferencial release ou desempenho neste teste; os portões finais seguem
abertos no registro da migração. O protocolo privado candidato é 102, sujeito à conferência do
próximo valor livre antes da integração final.

**Desempenho no Windows e custo aceito (08/11/2026).** Medido na VM DELPHI-02, release, psmux
3.3.8 em pasta privada, original 08db6bc92 e candidato no mesmo ambiente, mediana de 30 pedidos
aquecidos: a leitura de arquivo foi de 5,37 ms para 13,04 ms (p95 13,17 → 17,05) e os atalhos de
projeto de 22,83 ms para 12,85 ms; branches, status, histórico, diff, árvore e bastão já ficaram
abaixo do original. O que levou a leitura de ~89 ms para 13 ms: retomar o Git do Windows por
`NtResumeProcess`, não ler as raízes nas rotas que não as usam, leitura direta do registro do
psmux (`hangar-psmux`, protocolo interno, conferida contra o CLI e reconferida a cada 30 s, com
o CLI como reserva), `mingw64\bin\git.exe` direto em vez do lançador `cmd\git.exe`, e identidade
de projeto lida da `.git`. Os ~8 ms que sobram são a descoberta fresca da sessão a cada pedido:
retrato de processos (~5 ms) e linha de comando e ambiente dos processos das sessões (~5 ms); o
Python não pagava isso porque guardava a lista por 1 s. O usuário aceitou esse custo para manter
vida e identidade da sessão conferidas na hora, sem guarda por tempo. Cortar mais só lendo os
processos da sessão pedida, mexendo na descoberta que a lista também usa.

**Citações sem reler o transcript inteiro (10/11/2026).** Cada pedido de `/file`, `/file/text` e
`files/resolver` relia a conversa do começo ao fim para saber se o caminho foi citado. O
`citations.rs` guarda, por transcript e por pergunta, até onde ela leu e o que achou, e lê só o que
entrou depois. Relê do começo quando o arquivo é outro (dispositivo e inode no Unix), quando o
tamanho ficou menor que o ponto guardado ou quando os 64 bytes antes do ponto mudaram. Linha final
sem `\n` entra na resposta do pedido e não avança o ponto. Tetos: 64 transcripts e 512 perguntas por
transcript; ao encher, esvazia. A resposta é a da leitura completa: o guardado só diz "citado" para
o que esteve naquele arquivo.

Medido em release, no transcript de 481 MB desta máquina, com o cache de página quente: `cwds` de
um caminho levava 248–255 ms; agora 249–262 ms na primeira vez e 0,0 ms repetida. `elsewhere`
levava 201–220 ms; repetida, 0,2–0,3 ms. Não resolve: o primeiro pedido de cada caminho novo ainda
lê o arquivo inteiro, então dez miniaturas de caminhos diferentes custam dez leituras na primeira
vez. No Windows não há identidade de arquivo nesse crate: só o tamanho e os 64 bytes detectam a
troca.

**Primeira leitura mais barata e uma leitura por pedido (10/11/2026).** A primeira leitura de cada
caminho novo continua passando pela conversa inteira, mas cada linha custava a conversão para texto
e uma procura por pergunta. Agora uma procura só, nos bytes da linha, pelo texto de todas as
perguntas decide se a linha interessa a alguma; a que não tem nenhum é pulada. O atalho não vale
quando algum texto procurado tem U+FFFD, o caractere que a conversão põe no lugar de byte inválido:
só aí o texto da linha poderia ter o que os bytes não têm. O padrão só é montado depois de 256 KiB
lidos na passada (`PREFILTER_AFTER`): no trecho curto que a conversa cresceu entre dois pedidos,
montá-lo custa mais do que poupa. O `files/resolver` pede todos os caminhos numa leitura
(`elsewhere_many`): antes era uma por caminho, até 30 por pedido. O `resolve` de um arquivo só
pergunta pelas menções quando o caminho não resolve nas pastas da sessão. A leitura de referência
dos testes (`Transcript::Rows`) segue sem o atalho, e um ensaio de 200 conversas geradas compara as
duas a cada pergunta.

Medido em release no mesmo transcript de 481 MB, cache de página quente, mínimo de 3 execuções:
resolver com 30 caminhos novos, 8.626 ms antes (uma leitura do `cwds` mais 30 do `elsewhere`) e
278 ms agora (113 ms + 165 ms, duas leituras); dez caminhos novos pedidos um a um, 2.543 ms antes
(241–279 ms cada) e 863 ms agora (85–89 ms cada); repetição, 0,0 ms. Um índice por blocos de
1 MiB com as trincas de bytes de cada bloco foi ensaiado e não entrou: dava a mesma resposta e
custava 14,7 MB para esse transcript, mas a pergunta nova ainda lia de 17 a 144 ms (caminho é feito
de trincas comuns, quase todo bloco passa), o mesmo que a procura nos bytes entrega sem índice.

## Chave do Jev: no runtime_config, e na sessão só por escolha da abertura

18/09/2026. O Jev (typesafe.ai) decide a navegação do `hangar-preview objetivo`, e a chave estava
em claro no `~/.claude/settings.json` — que é symlink compartilhado por TODAS as contas. Ela passou
para `runtime_config.EDITAVEIS` (`jev_api_key`, e o LLM pequeno opcional em `jev_texto_*`), no mesmo
lugar e com o mesmo tratamento da chave da Groq: editável sem reiniciar o serviço, e listada em
`SEGREDOS`, então volta mascarada e nunca inteira. O cadastro em `SEGREDOS` é EXPLÍCITO mesmo com a
rede `_PALAVRAS_DE_SEGREDO` já cobrindo `_key`: depender do acaso do nome quebra calado no dia em
que alguém renomeia o campo.

**O que isso NÃO é:** sigilo. Numa sessão aberta com o recurso ligado a chave está no ambiente do
processo e é legível por quem já roda lá dentro. O ganho é ser por sessão e por escolha, em vez de
global e em claro num arquivo que todas as contas compartilham — e é assim que vale escrever, sem
arredondar para "agora está seguro".

**Ligar é escolha da ABERTURA**, pelo mecanismo que já existia para o `CLAUDE_CODE_SUBAGENT_MODEL`:
`POST /api/sessions` ganhou `jev`, que vira `-e` no `tmux new-session` e chave do `env` do filho nos
dois caminhos sem terminal. O marcador `HANGAR_JEV=on|off` vai SEMPRE — sem ele o verbo não separa
"desligado nesta sessão" de "nunca configurado", e as duas pedem frases diferentes. Desligado é o
padrão, e o relançamento (troca de modelo, resume) relê o marcador do `/proc` do processo que vai
morrer, mas relê a CHAVE do runtime_config: sessão ressuscitada não fica presa numa chave trocada.

Não dá para virar no meio da sessão, e foi a escolha: o pedido era rodar a mesma tarefa com e sem o
Jev e comparar, o que acontece entre sessões. Virar ao vivo exigiria endpoint novo, estado por
sessão e a chave atravessando mais uma fronteira. Ficaram de fora, pelo mesmo motivo, o registro de
consumidores da chave e o override por sessão. A tela é só do front desktop neste primeiro momento,
por decisão explícita — o app Expo fica para depois.

## Uma configuração do Jev para os quatro usos

16/10/2026: o envio pelo nativo também usa essa configuração no servidor da sessão. No painel
"Na fila", "Jev Decide" e "Mandar direto" são escolhas exclusivas. Ambas desligadas conservam a
fila comum. O Jev recebe até 2.000 caracteres do texto digitado e 1.000 de contexto, com o pedido
atual e a fala recente do agente (ou a pergunta pendente), sem o
conteúdo de arquivos, imagens ou saídas de ferramentas. Só uma decisão de mandar direto com
probabilidade de pelo menos 0,9 orienta a entrada específica. Consulta com prazo de 2 s, erro,
contexto insuficiente, mensagem maior que 2.000 caracteres, resposta duvidosa ou sessão alterada
durante a consulta mantêm a entrega comum e mostram um aviso. O ator confere novamente o turno
antes de orientar; no Claude terminal a prova vem dos eventos do plugin, nunca da revisão da fila.
Sem essa prova, a entrega segue pela fila comum. Envios que esperam outro envio ou upload também
conservam a fila comum: o contexto do Enter pode pertencer a um turno que já terminou. A fila
continua com edição, ordem e exclusão; editar não pede outra classificação. Não há interrupção
automática. A decisão é do Rust; não instala hooks nem um roteador adicional nos agentes.
`GET /api/jev/delivery` confirma suporte nesta conexão e configuração, sem devolver a chave.
No Connect, o Python só autentica e repassa a disponibilidade e o corpo original do envio ao
Rust, antes de validar o formato antigo da entrada. Não há classificação nem outra fila no Python.

17/10/2026: as respostas às perguntas assíncronas do Codex com terminal seguem esses controles. Com
"Mandar direto" ou "Jev Decide", a identidade da pergunta comprova que a resposta pertence ao
trabalho atual: ela pode orientar esse turno sem uma classificação adicional. Com ambos
desligados, espera na fila. No terminal, a resposta é persistida antes da escrita; a orientação
só vale no turno em que foi respondida. Turno encerrado permite envio normal; outro turno em
andamento espera, sem reaproveitar a orientação antiga. Incerteza de entrega nunca gera reenvio.
Mensagens comuns mantêm o limite de 0,9. Falta de contexto, timeout e mudança de turno têm avisos
próprios; o log registra decisão, probabilidade, duração e código de falha, sem o texto da conversa.

09/10/2026, decisão do Jefferson. Navegador (`objetivo`/`confere`), orquestração, voz e Computer Use
(Windows e Linux) leem a MESMA chave, URL e modelo: `jev_api_key`, `jev_endpoint` e `jev_model` no
`runtime_config`, no ambiente `TYPESAFE_API_KEY`, `JEV_ENDPOINT` e `JEV_MODEL`. A chave separada do
Computer Use (`jev_windows_api_key`, gravada só no `env` do MCP) saiu: duas chaves com nomes
diferentes eram a confusão da tela, e com chave do OpenRouter o Computer Use respondia 401 porque
tinha a TypeSafe fixa.

- **Uma regra de destino, em cinco cópias que precisam casar:** `destination` em
  `crates/hangar-server/src/voice/jev.rs` (voz, que saiu do nativo para
  o servidor em 10/10/2026), `jev::destination` em `desktop-native/src/app/server_config.rs` (tela
  do Jev no nativo), `destinoDoJev` do `shell/jev_objetivo.cjs` (só o CLI fora de sessão),
  `destination` em `crates/hangar-orq/src/cli/jev.rs` (triagem do `orq notify` e integração
  vermelha do `orq advance`, ver 01/12 abaixo; a cópia do `orq.py` saiu com ele) e `jev_destination` de
  `crates/hangar-runtime/src/runtime/codex_launch.rs`, chamada pelo `jev_env` (11/10/2026: o Rust monta o ambiente do Codex
  que ele lança e relança, e o `hangar-server` não tinha leitor do Jev; o `env_jev` do Python foi
  portado, nunca copiado do processo que morre). OpenRouter quando o
  endereço é dele ou, sem endereço, quando a chave começa com `sk-or-`. Padrões: TypeSafe
  `https://api.typesafe.ai/v1/systemone` + `jev-latest`; OpenRouter
  `https://openrouter.ai/api/alpha/decisions` + `~typesafe/jev-latest`. No OpenRouter,
  `typesafe/jev-latest` sem o `~` responde "does not exist".
- **A sessão recebe os três já resolvidos** (`env_jev`), e o MCP do Computer Use também
  (`sync_jev`, hoje no `writer.rs` do crate `hangar-computer-control-setup`, chamado ao gravar
  qualquer um dos três e na subida do servidor). A
  subida migra uma vez: chave que só existia no MCP ou no `env` do `settings.json` vira `jev_api_key`.
  Chave diferente nos dois: vale a da página Jev. Desde `33ec011ee` o diário não registra pedaço
  de chave nenhuma; a chave antiga fica guardada em `~/.hangar/jev-chave-antiga-computer-use.json`
  (0600). Em 13/11/2026 a migração passou ao Rust e guarda toda chave substituída, por arquivo de
  origem (ver "Computer Use e transferência de atalhos são do Rust").
- **O OpenRouter serve o mesmo contrato da TypeSafe.** Medido com a chave `sk-or-` configurada: corpo
  `{model, state, questions}` com um `choice` de 251 opções em `criteria` e um `noul`; resposta 200 em
  ~0,5 s com `answers.<q>.{type, choice, confidence, probabilities}` (as 251 chaves) e
  `answers.<q>.noul`. Com `~typesafe/jev-latest` e com `jev-latest` ele serviu
  `typesafe/jev-1.13-20260917`. Acima de 251 opções não foi medido.
- **A lista de modelos do OpenRouter não traz o Jev de decisão.** `GET /api/v1/models` (458 modelos)
  só tinha `typesafe/jev-router`. Por isso a tela oferece duas sugestões fixas ("Sempre o mais
  novo" e "Versão fixa") e um campo livre, nunca uma busca de modelos.
- **12/10/2026: a regra do destino ficou com quatro cópias.** O `orq.py` não tem mais cópia própria.
  O `backend/hooks/nav_hook.py` também perdeu a dele e usa o `JEV_ENDPOINT`/`JEV_MODEL` que o
  `env_jev` já resolveu. A quarta cópia hoje é o `destinoDoJev` do `shell/jev_objetivo.cjs`, que só
  decide quando o CLI roda fora de uma sessão; dentro dela recebe o par resolvido. A precedência é
  uma só: o runtime-config acima do ambiente.
- **01/12/2026: o `orq notify` passou ao `hangar-server orq` com cópia própria da regra.** O crate
  `hangar-orq` não depende do servidor, por isso copia a regra em vez de chamar a da voz. A triagem
  segue a precedência única: em execução auto, a chave do `runtime-config.json` da conta vence a do
  ambiente e traz junto o endereço e o modelo dela; sem ela, vale o ambiente e depois a chave antiga
  do `env` do `~/.claude/settings.json`. Execução comum continua só com o ambiente. A chave `sk-or-`
  sem endereço vai ao OpenRouter também na execução comum (o `orq.py` só fazia isso na auto). As
  perguntas calibradas moram em `crates/hangar-orq/src/fixtures/jev-questions.json`, com o mesmo hash
  e os limites 0,85 e 0,40 presos por teste Rust; o pedido tem prazo total de 5 s, e erro ou falta de
  chave nunca descartam o recado.
- **12/10/2026: o modelo auxiliar também é um só (`jev_aux_*`).** Antes havia dois modelos
  auxiliares OpenAI-compatíveis: o `jev_texto_*` do navegador e o `LLM_*` do json do MCP do Computer
  Use. Hoje há um conjunto só, com estes campos:
  - `jev_aux_base_url`: a base, sem `/chat/completions`;
  - `jev_aux_api_key`;
  - `jev_aux_modelo`;
  - `jev_aux_esforco`: vazio, `low`, `medium` ou `high`.

  A sessão recebe esses valores como `JEV_AUX_*`. O `hangar-preview` dá prioridade a um
  `JEV_TEXTO_*` posto explicitamente no ambiente, mesmo vazio: é assim que um roteiro de teste
  desliga o escritor. O MCP recebe o `LLM_*` gerado a partir do auxiliar, e o `PUT
  /api/computer-control` recusa um modelo diferente.

  Migração: o primeiro valor gravado em `jev_aux_*` e a subida do backend copiam o `jev_texto_*`, ou
  o `LLM_*` do MCP quando o primeiro não existe. Se o legado estiver ilegível, a gravação recusa em
  vez de perdê-lo. O `llm_*` do ditado continua separado, pela regra de capacidades separadas.
- **04/12/2026: sem auxiliar gravado, a sessão ajuda; recusa da conta cai para ela.** A chave
  gravada continua vindo primeiro: vazio com endereço ou chave do auxiliar (`jev_aux_*`, ou o
  `jev_texto_*` de antes; só a chave basta ao Computer Use, que cai no CLIProxy padrão) usa a API;
  vazio sem os dois vale `session`, decidido num ponto só
  (`jev_aux::session_helps`), que a abertura Claude, a Codex e o MCP do Computer Use leem; o desktop e
  o Expo repetem a regra para marcar o segmento, pelo endereço gravado (não o rascunho). No `objetivo`,
  a API que responde 401, 402 ou 403, ou 400 com corpo de crédito ou chave, não desiste: a chamada
  falha com o código HTTP no stderr e no trajeto (o corpo do provedor fica fora, pode repetir parte
  da chave), as seguintes da mesma execução nem vão à API, e o fim diz que a decisão volta para a
  sessão, como no modo `session`. O escritor de texto, na mesma recusa, escreve pelo comando local
  (`JEV_TEXTO_CMD`, padrão `claude -p`). Outros erros (rede, 5xx, prazo) seguem como antes. Motivo: a
  chave sem crédito virava ESCAPE ou parada sem dizer que a sessão podia decidir. Limite: o binário do
  `hangar-computer-control` lê `LLM_*` por conta própria e não tem esse recuo.
- **27/11/2026: a ajuda pode ser a própria sessão (`jev_aux_mode`).** Vazio segue o de antes (o
  auxiliar gravado, quando há um); `api` usa o auxiliar; `session` não manda a página nem a tela ao
  auxiliar. O Jev continua recebendo o print pelo provedor dele (entrada "Jev vê o print"). Nesse modo a sessão recebe `JEV_AUX_MODE=session` e nenhum `JEV_AUX_*`, o
  `objetivo` do hangar-preview para na dúvida e diz a quem chamou para olhar a página (menos na
  parada por operação arriscada, que espera a ordem do usuário), e o MCP do Computer Use fica sem
  `LLM_*`. O texto dos campos do formulário passa a sair do comando local (`jev_texto_cmd`, padrão
  `claude -p` com o Haiku); sem ele instalado, o `objetivo` para no campo e a decisão volta à
  sessão. A tela marca "A própria sessão" com o valor `session` e, desde 04/12/2026, com vazio sem
  endereço nem chave do auxiliar, que é o que o servidor faz. Motivo: a sessão que chamou o Jev já é um modelo de texto e imagem
  com o contexto do trabalho, e um auxiliar por API era uma segunda conta a manter. Em 27/11/2026 a
  chave da Anthropic do auxiliar ficou sem crédito, e as sessões culpavam o Jev pelo
  `Your credit balance is too low`. Limite: sem `LLM_*`, o binário do `hangar-computer-control`
  ainda tenta o CLIProxy padrão e devolve "ajuda visual indisponível" por falta de chave, sem chamar
  nada; a dúvida chega à sessão do mesmo jeito.
- **12/10/2026: a busca de modelos é do auxiliar, e mora no Rust.** As rotas `GET
  /api/jev/aux/cliproxy` e `POST /api/jev/aux/models` ficam no `hangar-server` e só leem o
  runtime-config; quem grava continua sendo o Python. A Anthropic recebe `x-api-key` e
  `?limit=1000`, porque a lista dela é paginada em 20. Os outros provedores recebem `Bearer`. Uma
  resposta 200 sem lista `data` é erro, e não "nenhum modelo". O CLIProxyAPI atual guarda as chaves
  de cliente em `access.api-keys` (a raiz `api-keys` passou a ser dos provedores); o leitor aceita os
  dois formatos.

## Jev vê o print (21/10/2026)

Decisão do Jefferson, depois da medição abaixo: o Computer Use manda o print da tela ao Jev em todo
passo; o hangar-preview (`objetivo`/`confere`) manda só quando a decisão sem ele sai fraca. O modelo
auxiliar (`jev_aux_*`) continua de reserva nos dois.

- **O OpenRouter aceita a imagem só como `image_url` no `state`.** Pelo `/api/alpha/decisions`, a parte
  `{"type":"image_url","image_url":{"url":"data:image/png;base64,..."}}` dentro do `state` chega ao Jev
  (com prints reais do Computer Use, 9 de 9 perguntas cegas certas, ~0,8 s e US$ 0,00025 por chamada
  com dois prints 1280×720; o `input_tokens` sobe ~2.800 por print). O mapa `assets` da API direta da
  Typesafe é ignorado sem erro (200, mesma resposta), e o Jev decide no chute. Prova de que a imagem
  chegou é o `input_tokens`, nunca a resposta parecer certa. Na Typesafe direta vai `state.tela =
  "img-<uuid>"`, `assets` no topo e o cabeçalho `TypeSafe-Danger-Zone-Images: true`, sem prova ao vivo
  (sem chave). Limites da Typesafe: 280 a 1568 por lado (a faixa de área documentada é a mesma conta);
  fora disso o passo segue sem imagem (`fora_do_limite`). O nativo reduz o print com `shot --max 1568`;
  o Electron ignora o `--max`.
- **Por que cada lugar ficou com uma regra.** No Computer Use o print troca chamadas caras ao auxiliar
  por decisões do Jev; no hangar-preview o auxiliar quase nunca entra (a árvore de acessibilidade já
  basta) e o print em todo passo só somou tempo, sem mudar nenhum resultado.

  | Computer Use (bateria, 21 execuções) | Antes | Print em todo passo | Print só na dúvida |
  |---|---|---|---|
  | Acertos | 16/21 (76%) | 17/21 (81%) | 17/21 (81%) |
  | Mediana por objetivo | 20,4 s | 13,5 s | 28,7 s |
  | Auxiliar | 71× (445 s) | 63× (284 s) | 78× (465 s) |
  | Jev | 139× (58 s) | 150× (109 s) | 174× (132 s) |

  Uma rodada de cada; a do "só na dúvida" teve indício de máquina mais carregada (calculadora em 12 s
  contra 5 s, sem auxiliar).

  | hangar-preview (5 casos) | Antes | Print em todo passo | Print só na dúvida |
  |---|---|---|---|
  | 1 Wikipedia: pesquisar e abrir o artigo | ok · 9,5 s | ok · 13,2 s | ok · 8,2 s |
  | 2 GitHub: abrir releases | ok · 4,2 s | ok · 13,1 s | ok · 4,7 s |
  | 3 `confere` verdadeiro | 0,97 · 1,7 s | 0,98 · 1,6 s | 0,98 · 1,6 s |
  | 4 `confere` falso | 0,03 · 1,3 s | 0,01 · 1,5 s | 0,02 · 1,4 s |
  | 5 modal (`SCROLL_DOWN` repetido) | falha · 3,9 s | falha · 4,4 s | falha · 4,1 s |

  Com "só na dúvida", nenhum passo dos 5 casos teve dúvida: nenhum print foi tirado.
- **Dúvida no hangar-preview** = o `decidir` parou por `operacao indecisa`, sem alvo confiável, página
  que não confirma a conclusão ou `BLOCKED` fraco (e a conclusão fraca na página sem elementos). Aí o
  laço tira um print (teto de 5 s; navegador que não compõe quadro desliga a captura pelo resto da
  execução) e refaz a mesma pergunta com a imagem e a pergunta `bloqueado`; ainda fraca, vai ao
  auxiliar. O `confere` refaz com o print quando a probabilidade cai em `CONFERE_DOUBT_RANGE` (0,25 a
  0,75). Pedido com imagem que falha (recusa, erro ou tempo esgotado) refaz sem ela e desliga a imagem pelo resto da execução. O
  trajeto registra `imagem` (`nao_precisou`, `enviada`, `falhou`, `desligada`, `fora_do_limite`,
  `sem_print`), `motivo` e `bloqueado`.
- **O `box` saiu.** A resposta `box` do Jev (bordas do elemento em fração do print) foi medida para
  corrigir o clique do auxiliar numa janela sem controles: em 39 cliques o auxiliar acertou 35, e o
  `box` tirou 19 deles do alvo sem corrigir nenhum.
- **Limites sem amostra.** `THRESHOLDS_WITH_SCREENSHOT` (hangar-preview) nasceu igual aos limites de
  hoje mais `bloqueado: 0,5`, e `CONFERE_DOUBT_RANGE` em 0,25 a 0,75. Sem nenhum passo em dúvida nos
  casos medidos, não houve amostra para calibrar; os valores ficam os iniciais até haver.
- **Fluxo de dados.** O print vai ao provedor do Jev configurado (OpenRouter ou Typesafe) sempre que o
  laço decide mandá-lo, sem exceção por segredo ou por alvo: decisão do usuário. O Jev já recebia por
  texto o que está na árvore, e o auxiliar já recebia o print nos casos de reserva. No hangar-preview o
  PNG temporário fica numa pasta 0700 do processo e é apagado depois da leitura; o base64 nunca vai ao
  trajeto nem ao log.

## Triagem de recados da orquestrar-auto: Jev ligado, regex só anotando

Na `orquestrar-auto` o `orq notify` sem `[aviso]`/`[decisao]` passa por uma triagem que pode
descartar o recado em vez de acordar o árbitro (o descarte fica na linha do tempo, com o texto
inteiro). O lançamento usa `--jev on --regex shadow`: o Jev descarta; a regex, usada só sem chave
do Jev, apenas anota "teria descartado" até o usuário conferir e ligar.

- **Regex** (`orq_triage.py`, porte de `~/.hangar/orq/jev-calibracao/regex/rx.py`, 28/09/2026):
  690 recados classificados (416 da calibragem 26/08–25/09, fora 1 excluído, + 274 da
  native-parity conferidos um a um por três subagentes), 232 descartados, 0 descarte de recado
  que precisava do árbitro. Os 18 casos achados na conferência serviram para ajustar os vetos,
  então não sobrou base cega: por isso nasce anotando. O `labeled.json` virou teste
  (`test_orq_triage.py`): mudança na regex que descarte um `wake` falha.
- **Jev** (29/09/2026, commit `648c1531`): os 416 da calibragem (149 wake, 258 no_wake, 9
  ambíguos), 2 sorteios (832 chamadas, 0 erro), perguntas e limiares atuais do `orq.py`
  (`DISCARD_P` 0,85, `VETO_P` 0,40), OpenRouter `typesafe/jev-1.13-20260917`. Descarte errado =
  rótulo `wake` descartado: 0 nos dois sorteios; descartou 85/258 (33%) e 87/258 (34%) dos sem
  ação, nenhum ambíguo. Zero erro era a condição da spec (§2.4) para nascer ligado
  (`AUTO_JEV_DEFAULT = "on"`).

## Function hooks: configuração do servidor, e por isso o relançamento relê

18/09/2026. `CLAUDE_CODE_ENABLE_FUNCTION_HOOKS=1` é o portão de acesso antecipado sem o qual o
Claude Code nem lê plugin de function hook. Estava no `~/.claude/settings.json`, onde vale para toda
conta e toda sessão — inclusive as que não têm nada a ver. Virou `claude_function_hooks` em
`runtime_config`, com interruptor no card do Claude na tela de Harnesses, ao lado do de atualizar a
statusline, que é o precedente exato: booleano do runtime_config desenhado como `switch`, com a
ajuda em `aria-describedby` e não dentro do nome.

**Não é escolha por sessão, é configuração do servidor** — e isso muda duas coisas em relação ao
`jev`, que mora ao lado e parece igual:

- **Não há marcador `on|off`.** O `HANGAR_JEV` existe porque o `hangar-preview objetivo` precisa
  separar "desligado nesta sessão" de "nunca configurado" em frases diferentes. Aqui não existe
  "nunca configurado": a ausência da variável É o desligado, e é ela que o Claude Code lê. Copiar o
  marcador por simetria criaria estado a mais sem nada para dizer.
- **O relançamento relê a configuração ATUAL, não a do nascimento.** O `jev` preserva a escolha
  original lendo o `/proc` do processo que vai morrer, porque houve uma escolha por sessão a
  preservar. Aqui não houve: uma sessão relançada deve refletir o que está ligado agora.

Continua valendo, porém, que a variável entra no ambiente quando o processo SOBE: ligar não muda
sessão viva, e desligar também não. O texto do interruptor diz isso antes de qualquer outra coisa —
sem essa frase a pessoa liga, olha a sessão aberta, não vê efeito e conclui que quebrou.

Isto **não** reabre o que está em [harnesses.md](harnesses.md): lá a decisão é sobre o HANGAR usar
function hooks para ler estado de sessão, e ela continua de pé. Este interruptor é o portão para o
plugin de quem usa.

## Documentos ativos sem acesso ao token

22/09/2026. O visualizador usava uma URL com o token principal e `allow-scripts`: o HTML podia
ler a própria URL mesmo sem `allow-same-origin`. A abertura em nova aba também perdia o sandbox.
Arquivos citados e uploads agora usam `file_response`: HTML/XHTML ficam num iframe com URL `data:`,
sem mesma origem nem referrer, dentro de uma página confiável. A codificação base64 é transmitida
em blocos; SVG/XML continuam como arquivos, com scripts bloqueados por CSP. O ETag dos arquivos
citados mudou para invalidar respostas antigas na revalidação; cache fresco anterior dura até 60s.
No navegador embutido, o HTML executou JavaScript, mas não leu token pela URL, baseURI ou referrer,
nem acessou a página pai ou o armazenamento. Sem mudanças na autorização de caminhos.

## Página da conversa mora no Rust e some com a sessão

(07/10/2026, pedido do usuário.) O agente publica HTML pela tool MCP `html_render`; o Rust guarda
a página por sessão em `~/.hangar/paginas` e a conversa mostra o cartão: PWA e Expo num iframe
`srcdoc`, nativo Linux com a página viva, macOS com a imagem estática e "abrir no navegador".

- **Rascunho é parâmetro (`draft=true`) da mesma tool e da mesma rota**, não uma segunda tool
  `html_preview`: regra de 1 tool : 1 endpoint e uma entrada a menos no catálogo de toda sessão.
- **Token fora do transcript.** O resultado da tool fica no transcript, que o histórico e o
  convidado leem; por isso a `url` do rascunho é caminho relativo, sem token. O `browser_open`
  completa base e token só para caminho de página da própria sessão (outro `/api/` volta 400); o
  evento `nav`, que carrega a URL completa, vai só a conexões do dono; e a casca isolada apaga o
  `token` do próprio endereço ao carregar, senão `browser url`/`tab list` o levariam à conversa.
- **Casca isolada por URL `blob:`.** `data:` falhou: o Chromium limita URL em 2 MB e página com
  foto abria em branco. `srcdoc` na casca herda o `baseURI` dela, que tem `?token=`. Com `blob:`
  o documento fica em origem opaca e o `baseURI` é a própria URL `blob:`.
- **Limpeza é um mecanismo só: varredura a cada 30 s**, fora da thread assíncrona, contra o
  conjunto de `jsonl` vivos que a rodada da lista publica. Um gancho no fechamento perderia
  sessão morta sem fechar (crash, restart). Conjunto incerto não apaga nada: fatos que falharam,
  linha Claude/Codex sem `jsonl`, rodada com mais de 15 s ou lista nunca aberta — sem isso a
  página de sessão recém-criada seria apagada. Os caminhos são canonicalizados nos dois lados
  porque `~/.claude-<conta>` é symlink do `~/.claude`.
- **Altura reservada medida no servidor com a mesma fórmula do script da página**, depois do
  `load` e com viewport pequena: com viewport alta o `scrollHeight` nunca fica abaixo dela e a
  página curta reservava espaço vazio.
- **Nativo:** cada página num contexto de navegador próprio (não divide armazenamento com o
  navegador embutido) e quadros em PNG, que levam alfa (JPEG não). A GPUI vendorizada respeita o
  alfa de superfície `Rgba8Unorm`, com alfa puro: o `blend_color` já multiplica, e pré-multiplicar
  aplicaria o alfa duas vezes; a superfície XRGB do WPE continua opaca. Navegação bloqueada responde
  `Aborted`: `BlockedByClient` troca a página pela tela de erro do Chrome.
- **Tela cheia (14/10/2026, pedido do usuário, referência T3):** diálogo grande com zoom de 50% a 200%. No nativo vivo
  (Linux e Windows) é um motor próprio do tamanho do palco, que toma uma vaga fixa do orçamento de páginas vivas
  enquanto aberto (`Budget::pin`) e a devolve quando a entidade do diálogo cai. O zoom é a escala do motor, não imagem
  ampliada: no Linux, viewport CSS dividido e densidade multiplicada no `Emulation.setDeviceMetricsOverride`; no Windows,
  escala de rasterização da WebView2 no mesmo tamanho físico. O quadro mantém os pixels e as coordenadas de clique e
  roda são divididas pelo zoom. No macOS o diálogo amplia a imagem do `/shot`, a partir da largura do diálogo. Na roda
  do nativo um dente do mouse (3 linhas de 16 px) é um degrau: com o limiar de 50 px, um dente sozinho não ampliava.
  No PWA o zoom é CSS `zoom`, como no T3, e a cópia do diálogo leva uma ponte própria (`hangar-zoom`) que traz
  Ctrl+roda, Ctrl+=/-/0 e Esc de dentro do iframe em origem opaca; sem ela o Ctrl+roda ampliava o app inteiro pelo
  navegador. A cópia nasce no tema de agora, não no da carga do cartão. No PWA a tela cheia só existe fora da vista
  desktop (abaixo de 820 px): a web desktop está congelada e a tela cheia de desktop é a do nativo. No app é uma tela
  de pilha com a pinça do WebView, liberada mesmo em página que trava o `viewport`.
- **Windows:** viva, como no Linux. Cada página é uma WebView2 própria estacionada fora da área da
  janela (visível para o Chromium: `SW_HIDE` para os quadros), com o documento posto pelo CDP, quadro
  por `Page.startScreencast` em PNG no dobro da tela e entrada por `Input.*`. O DirectX do GPUI
  vendorizado pinta a textura (`SurfaceTexture`, escrita na thread da janela porque o contexto
  imediato do D3D11 é dela). Documento em pasta de perfil própria (`pages`), site com o perfil do
  painel. A prova da WebView2 escondida e minimizada está em
  [frontend.md](frontend.md#página-da-conversa-no-windows-webview2-fora-da-tela-14102026). O macOS
  segue no cartão estático.
- **Fonte, copiar, salvar, links e atalhos (15/10/2026, pedido do usuário).** A tela cheia troca
  entre Página e Fonte, copia a fonte e a salva em `.html` (nativo e PWA; no app, Compartilhar).
  A fonte vem do servidor (`?raw=1&source=1`), sem o bloco de tema e a ponte: o cliente copiaria CSS
  e script que não são da página. O `<id>.html` guarda a página como o agente escreveu e o bloco
  entra na leitura (`theme::served`), porque desfazer a injeção por regex deixava o `<head>` que ela
  criou e podia levar um bloco de mesmo id escrito pelo agente. Página gravada antes disso (sem
  `original` no meta) continua com o bloco no arquivo e só ela passa pela regex.
  O nome do arquivo sai do título. Salvar no nativo usa o diálogo do sistema na pasta Downloads.
  Link clicado na página segue a regra do chat, numa função só (`links::open_link`): PR do GitHub
  ou MR do GitLab abre no painel de navegador da sessão, Ctrl/Cmd+clique vai ao navegador do
  sistema, o resto também vai ao sistema. Para isso a ponte da página manda `ctrlKey`/`metaKey`,
  ignora clique sintético (`isTrusted`, senão a página abriria link sozinha) e o nativo passa os
  modificadores do clique ao motor (`Engine::pointer`). Com a tela cheia aberta, atalho do app
  (Ctrl/Cmd que casa com binding completo no contexto do foco) fecha o diálogo e roda na raiz; o
  que a página ou o editor da Fonte tratam (Ctrl+C, Ctrl+A) fica com eles. A busca usa
  `Keymap::bindings_for_input`: `possible_bindings_for_input` só devolve atalho de várias teclas
  ainda pendente e nunca achava o atalho completo. A tela cheia também é `BrowserPage`, como o
  cartão, para Ctrl+W e F2 ficarem com a página. Na PWA e no app não há atalho: a web desktop está
  congelada e o celular não tem teclado de atalho.

**Reenvio só das páginas sem cartão (14/12/2026).** O servidor guarda as 8 últimas páginas da conversa e
as repetia a cada conexão do aparelho. O app decidia o que esconder pelo horário do começo do turno, que
o Codex não grava: uma página com o cartão 1.000 itens acima, fora dos 400 carregados no celular,
voltava ao fim da conversa enquanto a sessão trabalhava. Agora cada página guarda o tamanho do transcript
na publicação, e o reenvio procura o id dela dali em diante; achou, o cartão já está gravado e a página
sai da lista.

## Rascunho da página devolve o print, e o tema da página tem a paleta completa (15/10/2026)

- **O rascunho (`html_render` com `draft=true`) devolve o print como bloco de imagem do MCP**, além do
  resultado estruturado de antes (o `shot` com o caminho continua nele). `width` (240 a 1600, padrão
  728) e `theme` (`dark`/`light`, padrão `dark`) escolhem o print, para o agente conferir a versão de
  celular e a clara. As larguras de coluna (360, 728, 1000) continuam medidas no escuro.
  - O print do rascunho sai em densidade 1 e sobre o fundo da conversa do tema pedido: o modelo lê a
    imagem sem a conversa atrás, e com fundo transparente o texto claro do escuro sumia. É um trabalho
    de render à parte, que não conta como medição da coluna, e mora num arquivo próprio
    (`<id>.draft.png`), fora do cache que os clientes leem no dobro e transparente.
  - A largura, o tema e o print são do Rust. O servidor MCP ainda é do Python: a tool só repassa os dois
    campos e põe o PNG que o Rust gravou num `CallToolResult`, como o `shot` do navegador já fazia. A
    anotação de retorno continua `dict`: é dela que sai o `outputSchema`, e o resultado estruturado é o
    que o Codex lê.
- **Paleta completa.** Além das cores-base (`--foreground`, `--muted-foreground`, `--surface`,
  `--border`, `--accent`, `--accent-foreground`, `--danger`, `--warning`, `--success`, `--info`,
  `--code-background`, `--chart-1` a `--chart-6`), a página tem os nomes comuns de tema de componente:
  `--card`, `--popover`, `--muted`, `--secondary`, `--primary`, `--input`, `--ring`, `--destructive`,
  `--code-foreground` e as superfícies suaves `--accent-surface`, `--destructive-surface` e
  `--warning-surface`.
  - O `-foreground` de `--destructive`, `--warning`, `--success` e `--info` é o texto sobre a cor cheia, com
    contraste de pelo menos 4,5:1: o fundo da conversa sobre as cores claras do escuro, branco sobre as escuras do
    claro. Antes ele era a própria cor, e `background: var(--destructive); color: var(--destructive-foreground)`
    sumia. Sobre a superfície suave o texto é a própria cor.
  - As derivadas saem das base por `var()` e `color-mix()` num `:where(:root)` do CSS base: seguem o tema
    do app e a troca ao vivo, e a página ou o cliente sobrescrevem (especificidade zero).
  - O bloco de tema guarda os padrões de cada esquema (`data-dark`, `data-light`: cores, raio e
    fontes). A troca ao vivo (`__hangarApply`) e o documento montado pela PWA e pelo app partem deles e
    aplicam as cores do cliente por cima; o `data-base`, que vem depois, só tem CSS sem variável que o
    cliente mande. Antes ele trazia as fontes padrão e sobrescrevia as do cliente: a Geist que o nativo
    manda virava `-apple-system` (medido no Chromium).
  - Antes, a troca reescrevia o bloco só com o que o cliente mandava. O nativo manda menos que a lista, e
    depois da troca `--danger`, `--success`, `--code-background` e os gráficos ficavam vazios (medido no
    Chromium com as cores que o nativo enviava). O nativo agora manda também acento-sobre, perigo,
    aviso, sucesso e fundo de código. O que o app não tem (`--info`, `--chart-5/6`) fica com o padrão
    do esquema.
  - O app do celular passa as fontes que usa: a do sistema e a mono do tema dele.
- **Ajustes de 21/12/2026.**
  - O nativo manda também `--info` e `--chart-1` (o destaque do tema). `--chart-2` a `--chart-6` ficam com o padrão do
    esquema, agora em matizes distintos.
  - `--muted` e `--secondary` saem de `color-mix` do texto sobre `--surface`: iguais à superfície, os quadros
    dentro de um cartão ficavam invisíveis (`#111` sobre `#111`).
  - `inject` põe `<!doctype html>` no fragmento que vem sem ele: no modo de compatibilidade a altura medida sobrava e o
    cartão terminava num vão.
  - `width` e `theme` sem `draft` são ignorados, em vez de recusar a chamada.
- **O agente mostra a página sem o dono pedir.** O gatilho está nos textos que ele lê sempre (descrição da tool, índice do
  MCP e bloco das instruções), com os casos: tendência ou comparação de dados, propostas, fluxo e mock. Comparados o
  texto antigo e o novo num MCP de mentira, com o mesmo modelo e uma rodada por caso: propostas passaram de só texto a
  página; gráfico e fluxo já saíam como página nos dois; a pergunta simples seguiu em texto nos dois. A descrição do
  `html_render` tem teto próprio de 1.800 caracteres, porque leva o guia de layout e de cores.

## Página na conversa, mockup no navegador (22/12/2026)

(Pedido do usuário.) A mesma página aparecia na conversa e no navegador da sessão, porque o guia da tool mandava abrir o
rascunho no navegador para testar os cliques e o `browser_open` só aceitava endereço, o que levava o agente a subir um
servidor local por mockup.

- **Cada página num lugar só.** Tendência, comparação, propostas, plano e fluxo vão por `html_render` e ficam na conversa;
  a conferência é o print do rascunho. Mockup e protótipo de tela vão por `browser_open`. Com o dono no celular ou o app
  fechado, o mockup sai por `html_render`: o celular não mostra o navegador da sessão.
- **A instrução diz o que a página pode, não só o que evitar.** A descrição do `html_render` falava de cores e margens e
  não citava JavaScript nem bibliotecas. Agora diz que a forma é do agente e só mantém o que faz a página parecer parte
  da resposta: fundo transparente por fora, largura fluida e variáveis do tema em texto, fundos e bordas. Conferido no
  nativo Linux: biblioteca, módulo ES e fonte por CDN, `fetch`, WebGL, worker, animação e controles.
- **Arquivo em vez de servidor local.** `browser_open`, `goto` e `hangar-preview open` aceitam o caminho absoluto de um
  `.html`, e o `html_render` aceita `path`. O servidor publica o arquivo como página da sessão, com as imagens
  embutidas e as cores dele, e abre por ela; vale também com o app em outra máquina. A página do
  arquivo não tem o prazo do rascunho, e abrir de novo o mesmo caminho apaga as anteriores, menos a última, que o navegador
  ainda mostra se não abrir a nova. Caminho relativo é recusado, tanto o do `.html` quanto o de script, estilo ou mídia
  citado nele (`file_page_relative`): a página roda sem a pasta em volta. No CLI, arquivo em aba ou `batch` é recusado e indica o `open`.
- **O print do rascunho vai em partes de até 1500 px**, senão o modelo recebe a página alta reduzida e ilegível.
- **`goto` sem navegador aberto abre.** Recusado, derrubava em cadeia os comandos seguintes do agente: 16 recusas em 14
  dias, em 10 sessões. O `batch` do `hangar-preview` continua exigindo o navegador aberto.

## Motores, convidados e peers no Rust

(30/10/2026.) As três áreas passam a executar no servidor nativo, incluindo os consumidores
dos seus dados: configurações compartilhadas, instalação e saúde de agentes, login e cofre de
sincronização, autorização e visibilidade de sessões, descoberta das máquinas e atualização do
checkout. Os handlers e módulos Python de domínio foram removidos; nenhuma dessas rotas ganhou
uma ponte de reserva. O painel passou a mostrar `POST /api/guests`, a rota real de criação.
`/api/me` identifica o papel e o nome de quem entrou.

Na falha de leitura de `guests.json`, permanece a última leitura válida, conforme decisão do
usuário. O porteiro decide a identidade no Rust; consumidores independentes ainda atendidos pelo
Python recebem apenas o transporte assinado já existente. A ponte privada de abertura do dono
recusa uma identidade de convidado no envelope. Atalhos do convidado conferem a pasta física nos
dois lados da comparação, inclusive os prefixos de caminho do Windows.

O serviço anuncia a saúde antes dos passos demorados de atualização. Ações e adoção aguardam a
barreira da preparação; a parada aguarda os produtores antes de fechar os serviços que eles
publicam. No instalador, o binário Rust chega antes dos agentes que usam seu comando de instalação.

Ficam no Python quatro utilitários genéricos: leitura de JSON de `--settings`, resolução da pasta
Codex e duas operações de escrita atômica, ainda usadas por personalizações, OAuth e confiança de
pasta independentes. Os ramos antigos de motor na transferência foram apagados: a transferência
pública já recusava motores antes dos efeitos, inclusive ao reconferir a origem.

As provas de contrato estão em `tests/it/engines*`, `login_guests`, `machine_peers`, `update_*`,
`harness_routes` e nos módulos `harness_setup`, `codex_setup` e `startup` do servidor. A revisão
de integração também conferiu os imports Python após as exclusões.

**Arquivo, busca e worktrees do convidado com login (30/11/2026).** Decisão do dono: o convidado usa
o Hangar preso à pasta dele. O porteiro libera Arquivo (`/api/archive*`, histórico, imagem e
retomada), busca, trecho, Perguntar e worktrees (menos `/api/worktrees/settings`), e cada handler
prende o pedido à pasta: só entra conversa cujo cwd real está dentro dela, `config_dir` e
`codex_account` do pedido são ignorados, e conversa ou pasta de fora responde como inexistente
(404), sem revelar que existe. Conta, caminhos das contas e nome de sessão que ele não vê saem
das respostas. A retomada abre como `OpenCaller::Guest`, na conta e na pasta onde a conversa já
está (precisando mover, 409 `erro_retomada_convidado_mover`), e registra a sessão no convidado. A
busca filtra a pasta durante a coleta (o lote do FTS pagina pelo rowid até se encher dentro dela; a
varredura pula o arquivo de fora antes de ele ocupar vaga) e não manda ao convidado a contagem de
conversas da máquina; o Perguntar só leva ao modelo trechos da pasta dele. Nas worktrees a pasta dele é a única raiz, a worktree nasce em
`<pasta>/.worktrees` (a pasta de worktrees do dono fica fora do alcance dele), a lista só nomeia
sessões que ele vê e a remoção continua protegida por todas as sessões da máquina. Tarefas
agendadas seguem só do dono. Provas: `guest_archive_stays_inside_its_root`,
`guest_search_stays_inside_its_root`, `guest_ask_sends_only_its_own_excerpts` e
`login_guest_worktrees_stay_inside_its_root`, `guest_search_finds_its_own_when_the_owner_fills_the_cap` e
`guest_history_opens_only_the_conversation_asked` em `tests/it`, e
`a_guest_resumes_in_place_and_never_moves_the_conversation` no `session_open`.

## Convidado com login usa o Hangar preso à pasta dele (30/11/2026)

Decisão do dono: o convidado com login usa o Hangar como o dono, limitado à pasta `root` e às
sessões que vê; a administração da máquina continua fechada. O porteiro (`login_guests/gate.rs`)
passou a admitir criar pasta e o Git da pasta (`/api/fs/mkdir`, `/api/fs/git*`), a leitura dos
padrões de abertura (`GET /api/session-defaults` e `/api/session-options`; gravar segue do dono),
novidades, manual e avisos da atualização (o aparelho dele vira a chave `guest:<id>:<aparelho>`, com
teto próprio: nunca marca visto nem despeja um aparelho do dono), Mermaid,
vozes da leitura e a escolha de envio do Jev. Contas e cotas do dono (`/api/claude-configs`,
`/api/codex-contas`, `/api/cotas`) saíram da lista: o handler nunca as atendia, e o 404 calado
parecia rota inexistente.

Nas rotas da sessão, planos, subagentes, artefatos e páginas da conversa atendem o convidado que
vê a sessão (`gate::sees`); o convite da 8766 continua sem páginas. Reabrir e dispensar a caída,
trocar de modo e retomar valem só na sessão que é dele (`gate::owns`), nunca na do dono que ele
enxerga, e só com a pasta da sessão dentro do `root`. Depois de reabrir, a vida nova vai ao cadastro
(algumas tentativas curtas); sem isso a sessão passaria ao dono, e a rota responde 500 com o código
(`guest_life_unknown`, `guest_life_unsaved`, `guest_owner_missing`) e não manda o `continue`. Comandos (`runners`, `run*`), atalhos do projeto e terminais
de atalho rodam na pasta da sessão: a do dono fora do `root` responde 403 `erro_fora_da_pasta`.
No Git da pasta, repositório acima do `root` aparece como `{"repo": false}`. A troca de branch conta
todas as sessões da pasta, mas só as que o convidado vê vão com nome; as outras saem como quantidade
(`other_sessions`). Cadastro de convidados sem leitura boa responde 503, nunca "vê as do dono". Provas em
`tests/it/login_guests_usage.rs`.

## Convidado com login: o MCP da sessão dele age como ele (30/11/2026)

Decisão do dono: o convidado com login usa o Hangar preso à pasta dele e às sessões que vê; a
administração da máquina fica fechada. Antes, o agente da sessão do convidado chamava o MCP com o
token do dono e alcançava tudo: recado e fechamento em qualquer sessão, abertura em outra máquina,
cofre, agenda, navegador e Mission.

- O MCP resolve no começo de cada chamada se quem chama é sessão de convidado com login
  (`guests.json`). Sendo, toda rota que a tool chama vai pelo mesmo porteiro do login
  (`login_guests::gate::admit`), sem o token do dono: valem as sessões visíveis, a pasta `root`,
  a lista `BLOCKED` e as recusas de cada handler. Abrir sessão segue `OpenCaller::Guest{root}`.
- O convidado tem uma lista de permissão: `who_am_i`, `sessions`, `html_render` e as tools que agem
  pela sessão (`send`, `new_session`, `close_session`, `interrupt`, `child_*`, `contract`, `group`,
  `pair`, `unpair`). O resto recusa com `erro_fora_do_convidado`, e um teste falha quando surge tool
  sem classificação. Outra máquina (`servidor::sessao`) também recusa: ela só se alcança com a
  credencial do dono. Para o convidado, `close_session` e `interrupt` não dizem se a sessão existe.
- Só o cliente sem cabeçalho de identidade (o CLI do dono) age como o dono. Cabeçalho que não
  resolve sessão viva recusa com `caller_unknown`. Com `guests.json` ilegível e a sessão
  identificada, só `who_am_i`, `sessions` (que recusa sozinho) e `html_render` seguem; as outras
  recusam com `sessions_guests_unreadable`. Motivo: o agente do convidado roda como o usuário do
  sistema do dono e poderia corromper o arquivo para cair no dono.
- A sessão aberta para um convidado age como ele desde logo antes de o agente subir, por uma marca
  em memória que dura até o dono ser gravado no `guests.json`.
- `DELETE /api/sessions/{n}` do convidado com login só fecha sessão dele, mesmo com `sees_owner`,
  como o convite da 8766 já fazia. As escritas na sessão do dono que ele vê não mudaram.
- `browser-cmd`, `ports`, `engine` e `work-review` entram no `BLOCKED` do porteiro: o convidado
  recebe 403 `erro_fora_do_convidado` em vez do 401 contado como senha errada.

O limite segue sendo o das ferramentas e rotas: o agente roda como o usuário do sistema do dono.
Provas: `a_login_guest_session_acts_as_the_guest` (`tests/it/mcp.rs`),
`login_guest_closes_only_its_own_sessions` e `login_guest_owner_session_routes_are_the_gate_403`
(`tests/it/login_guests.rs`).

## Convidado com login: a sessão dele volta dele depois do reboot (30/11/2026)

O dono de cada sessão do convidado fica no `guests.json` preso ao nome e à vida (chave do sidecar ou
nascimento do terminal). A restauração depois do reboot ou da queda do tmux abria como dono, e a vida
nova deixava a sessão do convidado com o dono. Agora a fotografia (`session-restore.json`) guarda em
cada entrada o convidado dono na vida de agora (`guest`, só para nome que algum convidado registrou;
cadastro ilegível sem leitura boa não muda a fotografia), e o registro de caída (`fallen-sessions.json`)
herda o campo. A restauração e o Reabrir da caída passam por `login_guests::gate::reborn`: abre como
`OpenCaller::Guest{root}`, com a marca `hold_opening` até a vida nova ser gravada por `keep_guest_owner`.
Convidado removido (`restore_guest_removed`), pasta fora da raiz (`restore_guest_outside_root`) ou
cadastro ilegível (`restore_guests_unreadable`, tentado de novo) não reabrem a sessão, nem como dono; o
código vai ao diário em `sessao.restauro_falhou`. O dono é gravado com `claim`, que refaz o registro sumido;
sem ele a sessão recém-aberta é fechada (`rust.restore_guest_unkept`), nunca fica viva com o dono. Sem saber
de quem é a sessão agora (cadastro ilegível ou vida que não respondeu), a fotografia mantém o convidado da
entrada anterior e as trocas de vida recusam com 503 `guest_owner_unreadable`; a vida nova que não fica
com o convidado é erro da operação (500 `guest_life_*`).

Os outros caminhos que dão vida nova já acompanham o convidado: troca de modo, recarga, bypass, conta,
limite, motor, retomada e troca para o Codex passam por `during_life_change`; o religar no mesmo pane,
o cano do sem terminal e o Codex (vida = chave do sidecar) não mudam a vida; sessão de convidado não
adormece (`session_sleep::candidates` pula linha com `owner`). O `during_life_change` só leva a vida nova ao
convidado que era dono da sessão na vida de antes: o dono que reusa o nome de uma sessão antiga do convidado
não a entrega a ele. A troca de provedor interrompida guarda o convidado na marca (`.provider-switch`), e a
caída que a subida registra volta com ele. Provas: `a_restored_guest_session_stays_with_the_guest`,
`a_guest_session_without_its_guest_is_not_restored`, `an_owner_session_restores_as_before` e
`the_snapshot_names_the_guest_of_the_current_life` (`login_guests::gate`),
`a_life_change_keeps_only_the_guest_that_owned_the_session` (`session_write::relaunch`) e
`an_interrupted_provider_switch_of_a_guest_session_falls_with_its_guest` (`tests/it/runtime_claude_reopen.rs`). O `restore_one` com tmux
e agente reais não tem prova automática.

## Configuração compartilhada: leva o conteúdo, o destino resolve caminho e programa

**Preferências de worktrees (17/11/2026):** a cópia de preferências inclui a configuração de
criação e limpeza, com caminho portável, validação e backup no destino. A seleção parcial
respeita a entrada `worktrees`; pacote sem essa entrada conserva a configuração local. Antes,
uma cópia bem-sucedida das preferências podia deixar a limpeza desligada na outra máquina.

(30/10/2026.) A migração dos motores inclui os leitores e escritores do pacote de configuração.
As rotas `/api/config-sync/*` executam no Rust, assim como exportação, tradução, aplicação e
pós-aplicar. A tradução usa o serviço `speech` já incorporado à branch principal, incluindo suas
correções de cache e prazo. Depois dos itens, o mesmo fluxo reconstrói os espelhos de skills, instala os hooks
selecionados e agenda a integração Codex no serviço compartilhado. Falha nessas etapas conserva
os itens já gravados e acrescenta o aviso correspondente ao relatório. Os testes Rust de
`config_sync`, `config_apply_http` e pós-aplicar usam as capturas da implementação Python
removida. A transferência de atalhos, último consumidor Python dos marcadores, passou ao Rust
em 13/11/2026 (crate `hangar-shortcut-transfer`), e os utilitários Python saíram com ela.

(25/09/2026, pedido do usuário.) Levar a configuração de uma máquina para outras, só manual.
Decisões dele, que o desenho não pode amolecer: quem envia vence; segredos vão (variáveis `env`,
cabeçalhos de MCP, motores, chaves de voz), porque as máquinas são internas e o pacote viaja pelo
Tailscale; link de skill é do layout de uma pessoa, então vai o conteúdo; arquivo que um hook usa
e não existe no destino vai junto; caminho absoluto é resolvido pelo Hangar do destino, e não por
troca de texto, porque o destino pode ser Windows.

Os marcadores são `⟦HOME⟧`, `⟦CLAUDE⟧`, `⟦CODEX⟧` e `⟦HANGAR⟧`: `{HOME}` colidiria com `${HOME}`
de script de shell e com f-string de Python, e o destino trocaria o que não é caminho. O destino
só resolve marcador em arquivo que a origem marcou. Criptografia extra do pacote foi descartada:
o bearer que vai na mesma requisição abre a máquina inteira, e o Tailscale já cifra o caminho.
Quem leva o pacote é o navegador (ele tem o token de todas as máquinas), então nenhuma máquina
precisa conhecer a outra pelo `peers.json`.

Contas e aparência (08/10/2026, pedido do usuário). As contas viajam sem login: o Claude Code
renova o token sozinho (~8h) e a Anthropic troca o refresh token na renovação (`renova_token.py`),
então a mesma credencial em duas máquinas faria a primeira que renovar derrubar a outra. Conta
nova nasce pelo `contas.criar` do destino; conta que já existe lá só ganha apelido e chaves, e o
`.credentials.json`/`.claude.json` dela nunca são lidos nem escritos. Do `settings.json` da conta
vão só as chaves que o principal não tem (as outras o espelho da reconciliação sobrescreve), sem
`env` e os comandos de credencial. A aparência é a do app nativo (`appearance.json` e a imagem):
a do web mora no `localStorage` de cada navegador, não é estado da máquina, e o desktop web está
parado. Ficam na máquina o que depende da tela e as escolhas de segurança dela. O app nativo relê
o arquivo quando ele muda por fora: sem isso, o próximo ajuste feito nele gravaria a memória antiga
por cima do que chegou.

## Convidado marcado pede aprovação antes de agir (13/12/2026)

A sessão de convidado (convite da 8766, login, Connect) nasce no modo padrão da conta do dono, que na
prática é o bypass, e o Codex sem modo abre em Full Access: o dono dá a pasta para a pessoa usar sem
limitação. A regra abaixo vale só para o convidado com login marcado à mão no `guests.json` com
`"asks_approval": true`, como a conta de demonstração da revisão da App Store, cujo agente rodaria como o
usuário do sistema do dono numa máquina dele. Entre 09/12 e 13/12 ela valia para todo convidado, e o
dono pediu de volta o modo da conta para os outros. Convidado de convite (8766) não tem marca.

- Abertura (`resolve_open` com `OpenCaller::Guest { asks_approval: true }`): sem modo pedido, o Claude nasce em `manual`, o
  Codex em `Ask for approval`, o Antigravity sem terminal em `manual` e com terminal em `plan` (a TUI
  do `agy` não tem flag para o modo que pergunta e sem flag abre em `auto`). O padrão da conta, o salvo
  e o da criadora nunca chegam ao convidado marcado. O plano sem terminal volta ao `manual` ao implementar
  (`previous_non_plan`), nunca ao modo da conta.
- Modo que age sozinho (`PermissionMode::acts_alone`): `bypassPermissions`, `Full Access`, `auto`
  (classificador do Claude, `auto` do `agy`, `Never Ask` do Kimi) e o `yolo` do Kimi (`Ask When
  Needed`). Pedido do convidado marcado é 403 `erro_convidado_modo_permissao` na abertura e nas rotas
  `POST /api/sessions/{name}/permission-mode` e `POST /api/sessions/{name}/codex-permissions`. Seguem
  livres `manual`, `acceptEdits`, `plan`, `dontAsk` e o `Approve for me` do Codex (sandbox
  `workspace-write`).
- Tarefa agendada: o convidado marcado não grava tarefa com modo que age sozinho (403
  `erro_convidado_modo_permissao`); a abertura de cada rodada recusaria do mesmo jeito.
- Seletor do Codex com terminal: o convidado marcado só escolhe os três nomes que o servidor conhece; rótulo
  desconhecido é 422, porque o seletor moveria até qualquer linha que lesse.
- Spec reaproveitado: `open_resolved` com `OpenCaller::Guest { asks_approval: true }` (restauração depois do reboot, reabertura
  da caída) passa o spec por `SessionSpec::keep_guest_mode`, que troca pelo modo que pergunta o que age
  sozinho, o ausente (cada lançador o troca pelo padrão dele) e o `manual` do `agy` com terminal.
- Limites conhecidos: Pi e omp não têm aprovação, e o Kimi sem flag abre no padrão do config dele; a
  regra não os alcança. O terminal ao vivo (`/term`, `/keys`) deixa o convidado apertar shift+tab na
  TUI: o ciclo do Claude só chega ao bypass com a flag de abertura, que a sessão do convidado não recebe,
  mas o do `agy` chega ao `auto`, e o `/permissions` digitado na TUI do Codex chega ao Full Access.
  As reaberturas do runtime (recarregar, acordar a adormecida, trocar conta, motor ou provedor, relançar
  o Codex) reusam o spec com `SessionChange { permission_mode: None }` sem passar por
  `keep_guest_mode`: a sessão de convidado gravada antes desta regra, ou posta em bypass pelo dono, volta
  no modo gravado; e a base do plano sem lembrança cai no modo da conta. Essas rotas não sabem quem é o
  dono da sessão; levar a regra até elas é o próximo passo.

Provas: os testes `guest_*` e `an_unmarked_guest_opens_in_the_account_mode_and_may_pick_bypass` de
`crates/hangar-session-open-policy/src/tests.rs`, `a_marked_guest_cannot_switch_to_a_mode_that_acts_alone`,
`an_unmarked_guest_may_switch_to_bypass` e `the_codex_picker_refuses_full_access_only_to_a_marked_guest`
em `crates/hangar-server/src/session_write/permissions.rs`.

## Compartilhar sessão: a porta do convidado é a única na internet

(28/09/2026, pedido do usuário.) O convidado tem Hangar e recebe a sessão como um servidor a mais
("Convite · dono"). Dentro dela pode tudo, e isso equivale ao usuário do sistema do dono: a sessão
roda em `bypassPermissions`, o terminal é um `tmux attach` completo (`switch-client` alcança as
outras sessões) e `/file` lê o que a conversa citar. O filtro de rotas delimita a interface, não é
fronteira de segurança.

"Gerar link local" (29/09/2026, pedido do usuário): na mesma rede, sem Tailscale, o link sai
`http://<ip-da-rede>:8766/convite/<código>`. A 8766 escuta em `0.0.0.0` quando o backend escuta fora
do loopback; o portão reconhece o convidado pela PORTA local, então vale igual pelos dois caminhos.
O convite local fica marcado (`local`) e não liga o Funnel. Página e resgate devolvem o endereço
por onde o convidado chegou (`scope["server"]`: loopback = Funnel, senão o IP da rede). Os
clientes só aceitam `http` num convite quando o host é IP privado (10/8, 172.16/12, 192.168/16).

App na porta do convite (30/09/2026): com `CP_PORT=8766` o portão tratava todo pedido como de
convidado e respondia 401 até ao dono e ao `/api/peers/ping`; a VPS recusou 21 deploys seguidos
por isso. Com as portas iguais (`share_tunnel.port_clash()`) o backend não abre a porta do convite,
o portão não filtra e gerar convite responde 409 `erro_compartilhar_porta_do_convite`: o Funnel da
8766 exporia a API inteira do dono.

O Funnel expõe só `127.0.0.1:8766`, em `:8443` (a 443 é o `serve` da tailnet e a 10000 é a prévia
de porta do `tunnel.py`; Funnel só aceita essas três). Nessa porta só vale o token do convidado
(Bearer ou `?token=`); o token do dono e o cookie são recusados. Abrir `/convite/<código>` não
gasta o código, porque prévias de link (WhatsApp) fazem GET.

O dono responde 410 ao revogado, e no servidor de convite o 401 também vale como "encerrado":
o dono apaga registros revogados depois de 30 dias e pode perder o `shares.json`. Em nenhum dos
dois casos o app apaga o servidor nem abre a tela de login (401 comum é login perdido). O 503
`erro_sessao_indisponivel` é tentar de novo: o dono trocando o modo da sessão, o tmux sem
responder ou o túnel fora na hora do resgate (o código não é gasto).

Revogar corta SSE e WebSocket abertos em cerca de 5 s (WebSocket fecha com 4410). O convidado
nunca conta como o app aberto do dono (o dono continua recebendo push) e a lista dele esconde o
nome das outras sessões (campos `pair`/`then`). O nativo guarda uma entrada por endereço de dono
e resgata cada convite novo mandando o token que já tem: o backend acrescenta a sessão a esse
token (01/10/2026, pedido do usuário; antes o mais novo substituía o anterior). Endereço que já é
servidor próprio recusa o resgate. PWA e app Expo seguem com um convite por endereço.

**A 8766 passou para o Rust (12/10/2026, par externo parte 2).** Convites (`shares.json`), chaves,
porteiro, Funnel, varredura e par externo moram em `crates/hangar-server/src/share/`, com o mesmo
formato em disco, os mesmos caminhos, códigos e fechamentos (1013, 1008, 4410). Motivo: a regra
"backend novo nasce no Rust" e a porta exposta à internet num processo só, sem a volta Rust →
Python → Rust a cada pedido de convidado. A troca foi num commit só (`c50f97dc9`): dois escritores
no `shares.json`, ou uma janela com a 8766 vazia, perderiam revogações e tokens. O que mudou:

- Rust fora (modo `python`) = 8766 fechada. O Funnel responde 502, e os clientes tratam 502 e
  conexão recusada vindos de servidor de convite como o 503: tentar de novo, nunca "encerrado".
  Cliente antigo não sabe disso até atualizar.
- O porteiro conta tentativas de chave por conexão, sem isenção de loopback (o Funnel chega como
  `127.0.0.1`), e recusa da 8766 nunca entra no bloqueio do dono.
- Rota que o Python ainda atende (navegador, Pi/omp/Kimi, globais do chat) recebe o convidado já
  decidido no cabeçalho `x-hangar-guest`, HMAC com o segredo interno sobre método, caminho,
  sessões e validade (30 s). O Rust apaga esse cabeçalho de toda entrada; o Python só o aceita de
  loopback e com segredo (`guest_header.py`).
- O Python avisa pela ponte privada `/__hangar_server/share` o que só ele vê (fechar, renomear,
  troca de modo, transferência); falha da ponte vai ao diário e volta como aviso na resposta.
- `share_life.py` fica no Python: `guest_users`, transferência e `registry` ainda o usam.

## Link de convite só aparece conferido de fora

(11/10/2026, pedido do usuário.) O link de convite e o de par saíam assim que o Funnel era ligado.
Quem recebia abria antes de o nome `*.ts.net` existir no DNS público, não conseguia acessar, e o
DNS do provedor dele guardava a resposta "não existe" por mais um tempo. O dono só descobria
quando a outra pessoa reclamava.

Regra: os clientes (nativo e PWA) só mostram um link `https://…:8443/(convite|par)/…` depois que a
rota do Rust `POST /api/share/reachability` responde `ok`. A rota espera no servidor, conferindo a
cada 5 s por até 3 min:

1. O nome do link no DNS público, por DNS-over-HTTPS (Cloudflare e Google; basta um). O DNS da
   máquina não serve: na tailnet o MagicDNS sempre responde.
2. A página do link pedida pelo IP público, com o nome no TLS e certificado conferido, sem seguir
   redirecionamento, com 200 e corpo idêntico ao da mesma página pedida em `127.0.0.1:8766`. O
   Funnel também chega por loopback, então a página só sai igual se quem respondeu foi esta
   máquina.

A rota só aceita link com o nome Tailscale desta máquina (`tailscale status --json`), para não virar
cliente HTTP genérico. Link local (`http://<ip>:8766`) não é conferido. Sem o Rust (modo `python`),
o Python responde 404 (405 só em backend antigo, que ainda servia o `frontend/dist` na raiz) e o cliente diz que a conferência precisa do servidor Rust, sem mostrar o link.
Pelo Hangar Connect (8768), o Python só repassa o pedido do dono à rota privada do Rust
`/__hangar_server/share/reachability`, sem decidir nada; sem o Rust, responde 404
`share_needs_rust_server`.

Limite: DNS de provedor que já guardou "não existe" ainda atrasa do outro lado. A conferência
garante que o link só nasce com o nome já público, que era o caso real.

**A criação já espera (12/10/2026, par externo parte 2).** Com o convite no Rust, `POST
/api/sessions/{name}/share` e `pair-invite` só devolvem o link do Funnel depois da mesma
conferência; não abriu no prazo, o convite é revogado e a resposta é 409 `share_reach_failed` com
`{stage, detail}`. Nativo e PWA deixaram de chamar `/api/share/reachability` (a rota continua) e
mostram a etapa com as mesmas frases `share_reach_*`. Criar com 404/405 é backend sem o Rust:
`share_create_needs_rust`. O prazo do cliente na criação passou a 220–240 s.

## Par externo: sessões de pessoas diferentes

(01/10/2026, pedido do usuário.) Duas pessoas, cada uma no seu Hangar e na sua tailnet, pareiam
uma sessão de cada lado: as sessões trocam recados, cada pessoa só LÊ a sessão do outro no app
nativo. Transporte é Tailscale Funnel nos dois lados (8766 em `:8443`, como no compartilhamento);
a ponte na VPS (`app.hangar.dev.br`) ficou para depois, assim como PWA e app Expo.

**Um token de convidado cobre várias sessões.** Vários `Share` dividem o mesmo `token_hash`;
`POST /api/guest/redeem` aceita `token` e, se ele ainda vale, a sessão nova entra nele. O porteiro
guarda o conjunto de sessões do token, cada uma com o seu `kind`, e a lista e o SSE da lista
filtram por esse conjunto, relido a cada pedido. Revogar tira só aquela sessão. `attach` copia os
registros do `peer_token` apontando para o registro raiz (`parent_id`): revogar a raiz revoga as
cópias. As duas partes nasceram do mesmo pedido: o par só aparece na mesma entrada "Convite · dono"
se um token puder cobrir uma sessão de compartilhamento e uma de par.

**Por que o token de entrada é um `Share` de `kind: "pair"`.** Herda sem código novo o que a
revisão crítica listou como o que daria errado numa cópia: o Funnel ligado enquanto houver
registro ativo (`sync_tunnel`), vida da sessão (`life`/`set_life`), `rename`, revogação ao fechar,
`sweep`, o vigia de stream e o 410 por 30 dias. O `kind: "pair"` só alcança leituras:
`events`, `history`, `commands`, `plan-preview`, `subagents`, UM arquivo de `uploads`,
`transcript-image`, mais `POST /api/pair/message` e `DELETE /api/pair`. `file`, terminal, git,
`/input`, `pair-invite` e `pair-accept` dão 403 (os dois últimos também para convidado de
compartilhamento, senão ele criaria um token de par que sobrevive à revogação). "Parar de
compartilhar" revoga só `kind: "share"`; fechar a sessão revoga todos.

**Por que `peers.json` não recebe par externo.** Ele guarda o token de DONO das máquinas do próprio
usuário e é sincronizado com os apps; um token de terceiro ali iria parar em todos os aparelhos. O
registro de saída é `external_pairs.json` na pasta dos vínculos (`pair._pair_dir()`), 0600, com
o `peer_token` em claro porque é ele que chama o outro lado. Alias que colide com um id do
`peers.json` responde "ambíguo" e nunca cai no `peers.json`; o `hangar-send` tenta o par externo
primeiro e só volta ao `peers.json` com 404 sem código, `erro_par_inexistente` ou 405 (backend
mais antigo que a rota).

**Só 410 desfaz o par.** 401, 403, 5xx e rede fora do ar dão erro a quem mandou e mantêm tudo; 429
e 503 passam como estão. Arquivo ilegível vira lista vazia no `share_store`, e desfazer no 401
derrubaria pares por causa de um arquivo corrompido do outro lado.

**O endereço é restrito, porque o resgate é aberto na internet.** O host só vale como
`https://<labels>.ts.net:8443` (alfabeto estrito dos rótulos): o backend faz a chamada com o
token do usuário, então endereço livre seria SSRF. Chamada à outra máquina NUNCA segue redirect
(`Authorization` iria junto para onde o 3xx apontasse). O nome da sessão do outro lado entra num
comando `hangar-send` do protocolo injetado, por isso só `[A-Za-z0-9._-]{1,64}`; o `owner` vai
slugado.

**Quem assina é o token, nunca o texto.** O backend de destino escreve
`[de fora: alias::sessao]` com o alias gravado no resgate, neutraliza toda linha que comece com
`[de`, `[painel:` ou `[grupo:` (inclusive depois de espaço e de caracteres de largura zero, que
o modelo ignora ao ler), corta em 16 000 caracteres e reaproveita o anti-loop do grupo. O
protocolo manda tratar o recado como pedido de terceiro (não apagar, não commitar, não mexer em
configuração nem credencial) e `--aceitar-par` só vale com link que o usuário colou: link que
chegou em recado nunca é aceito. A sessão segue no modo de permissão que tinha, inclusive bypass.

**Nativo.** A entrada "Par · máquina" que só tem sessão de par fica em memória, nunca em disco,
e é refeita ao abrir o app. Convite de compartilhamento resgatado depois a torna persistente e
o par passa a se anexar ao token persistente. Os pares vêm de TODAS as máquinas próprias, não só da
ativa, e entrada de servidor cuja leitura falhou não é descartada. O só leitura é por sessão
(`guest_kind`): o app não chama rota que o porteiro recusa (custo, git, atalhos, runners,
terminais de atalho, modos de permissão).

**Limite conhecido.** Codex, Pi e Kimi perdem o protocolo externo depois de `/clear`: quem o
reinjeta é o hook de SessionStart, que só existe no Claude (o protocolo de par comum já se
comporta assim).

### Nível por lado, grupo misto e sessão de fora dentro do grupo (12/10/2026)

Pedido do usuário: acesso completo como no compartilhamento, cada lado escolhendo o que dá,
valendo para o grupo inteiro (inclusive quem entrar depois), vários pares e grupo misto, nos três
clientes, e sem nada novo no Python.

**O nível é um filho por sessão, não um campo do par.** Sob a raiz do par, cada sessão local do
grupo ganha um registro com `parent_id` = raiz e o MESMO token: `Kind::Share` = acesso completo,
`Kind::Pair` = ver e recado. O porteiro já resolvia acesso por `(token, sessão, kind)`, então
escrever, terminal e as recusas saem sem código novo; `revoke(raiz)` derruba os filhos. Variante
nova de `Kind` está proibida porque o leitor antigo poria o `shares.json` inteiro em quarentena.
`grant`/`ungrant` também mexem nas cópias de `attach` da mesma raiz, senão o "Liberar" não chega
ao token que o app do outro lado usa. Filho vindo de par fica fora de "Encerrar todos", da lista
de convites e das rotas globais do chat (TTS, ditado, pensamento), que gastam crédito do dono.

**O nível só viaja para mostrar.** Cada lado aplica o que ELE dá; o outro lado recebe o valor só
para exibir. Resgate ou resposta sem `level` vem de Hangar antigo e vira `view`: dar escrita a
quem não mostra que recebeu seria surpresa para o dono.

**Entrar no grupo dá `view`; `full` só pelo clique.** Só a entrada pelo cliente é distinguível de
entrada por agente (`hangar-send --pair`, MCP, executores da `orq` usam a mesma rota). Por isso
toda entrada dá ver e recado e o acesso completo vem de `POST /api/sessions/{n}/pair-access`, que
os clientes chamam depois da confirmação ("terá o terminal desta máquina") ou no "Liberar". Isso
é garantia de interface, não fronteira de segurança: acesso completo é o shell do dono, como no
compartilhamento.

**A âncora não é trocada.** A sessão que fez o par sair do grupo ou morrer desfaz o par nos dois
lados (a tela avisa antes); outro membro local saindo só perde o acesso. Reancorar exigiria
renomear o registro dos dois lados no meio de recados em trânsito, sem pedido que o justifique.
Grupo `orq` recusa membro de fora: executores entram e saem o tempo todo.

**Aviso de grupo atravessa com um salto.** Local → cada par de fora pela chave de saída; de fora →
todos os locais do grupo e para aí. `group_message` recusa texto que começa com `[de fora:`, e o
remetente de fora vem do registro, com a sessão de origem validada. Sem o salto único, dois pares
no mesmo grupo fariam o recado bater e voltar entre as máquinas.

**Um apelido por máquina de fora.** Segundo par com o mesmo endereço reusa o apelido; par repetido
(mesmo endereço e mesma sessão de fora) é recusado com `erro_par_repetido`.

**Sessão de fora dentro do grupo.** A linha traz `pair_externals` (todos os pares do grupo, com
`level` e `pending`); `pair_external` (o primeiro) fica por compatibilidade. Os clientes montam a
sessão de fora a partir da entrada temporária do convite e a põem no grupo local, sem seção
"Par · dono": duas aparições da mesma sessão confundiam com quem ela estava pareada. No menu dela
não existe "Fechar" (era ambíguo: fecharia a sessão de outra pessoa); existe "Sair do pareamento
com <dono>".

**No Rust (12/10/2026, par externo parte 2).** `external_pairs.json` e as rotas do par passaram
para o `hangar-server` junto com a 8766; só ele grava o arquivo (`backend/hooks/pair_hook.py` e a
lista do Python só leem). Dois pares de fora na mesma chave agora se resolvem pela sessão (antes
valia "o primeiro"): com mais de um, recado e saída exigem a sessão e respondem 409
`erro_par_sessao_ambigua` sem ela. Recado do MCP para o par externo de outra sessão cai no
`peers.call` e falha como servidor desconhecido, em vez da recusa específica de antes.

## Rede local antes do Tailscale: `baseUrl` é identidade, a rota é `baseOf`

(29/09/2026, pedido do usuário.) A mesma máquina é alcançável pela rede local (no trabalho, a
delphi-02; em casa, o PC de casa) e pelo Tailscale, e o caminho local evita a volta pelo relay.
O servidor informa o próprio endereço local em `GET /api/peers/identificador` (`lan_url`, vazio
quando o bind é só loopback). O cliente guarda `lan: {url, id}` na entrada e, a cada conexão da
lista, testa o local com prazo de 800 ms por `GET /api/peers/prova?desafio=`, SEM credencial: a
máquina devolve o HMAC-SHA256 de `desafio|identificador` com o token. Só usa o local se a prova
bater e o identificador for o mesmo. O mesmo `192.168.x.y` em outra rede é outro aparelho, e
mandar o token antes da prova o entregaria a ele (achado da revisão); o identificador sozinho não
basta porque o token é igual em todas as máquinas do usuário. Conexão que cai esquece a rota, e é assim que a troca de rede é percebida.

Provar a identidade não basta para ganhar: o local só vence se provar ANTES de o principal
responder (os dois são perguntados juntos). Medido em 29/09/2026, de casa: o `192.168.77.142` da
delphi-02 respondia pela VPN do trabalho (`wg0`) em 412 ms para 5 chamadas, contra 309 ms pelo
Tailscale — "sempre o local" escolhia o caminho mais lento.

**Connect antes do endereço salvo (02/12/2026, pedido do usuário).** Com credencial de aparelho e prova
do Connect, a ordem é rede local provada, Connect provado, endereço salvo. Antes o Connect só entrava
com os dois fora. Medido em 02/12/2026, do PC de casa ao notebook pelo `/api/peers/prova` (mediana de 3
conexões novas e 21 reaproveitadas): Connect 97 ms e 38 ms; Tailscale, que ali passava por relay, 609 ms e
199 ms.
- Com Connect, o local provado vence sempre, sem corrida com o salvo. A medida da VPN acima segue
  valendo para máquina sem Connect; com Connect, um IP local alcançado por VPN ganha dele.
- Connect mudo não segura a decisão: depois de o salvo responder, espera 1,5 s por ele. No nativo, se o salvo
  responde durante a prova da rede local, o prazo só começa quando ela termina: até 2,3 s depois da resposta.
- Com o salvo na rede local e sem rede local conhecida, o nativo espera o salvo por até 1,5 s para descobri-la antes
  de aceitar o Connect. No core, a rede local que o salvo descobre e prova antes de o Connect responder vence (com o
  salvo fora da rede local, só depois da vez dele, abaixo).
- O Connect recusa o bilhete de página e parte das rotas do dono (`/api/alcance/pareamento`, `/api/peers/*/token`,
  `/api/connect/link`) e atende outras como aparelho, com menos do que o dono pode. O nativo
  guarda se o salvo respondeu desde a última decisão e manda por ele `connect` e `peers` (menos
  `identificador`); salvo ainda não perguntado é perguntado na hora, e sem resposta a recusa aparece como antes. No core, a importação de máquinas manda a senha ao salvo
  que provar a identidade.
- Sem Connect e sem rede local conhecida, o nativo dá à prova da rede local o tempo que o salvo levou para responder.
- Entre servidores (`groups/peers.rs`), endereço salvo da rede local vem primeiro e o de fora vem depois
  do Connect. O caminho que atende no lugar do preferido fica à frente por 5 min, e o salvo também quando o
  Connect cai ou estoura o prazo já conectado (o pedido não se repete). O pedido que pode levar senha (`send_secret`: valores
  do cofre, imagem e texto do login no navegador, missão) começa pelo salvo: a VPS invadida é limite aceito do Connect, e
  senha não vai por ele sem necessidade. Salvo que não conectou espera 5 min, para não pagar o prazo dele a cada pedido.

**O endereço salvo vira reserva do Connect (10/12/2026, decisão do dono).** Com Connect conhecido e o endereço salvo
fora da rede local (IP privado ou de enlace), o salvo e o Tailscale aprendido (`remote`) só começam quando a primeira
prova do Connect falha (recusa ou sem resposta) ou depois de 2 s sem resposta dela. Connect provado antes disso deixa o
salvo sem pedido. A prova da rede local continua em paralelo e vencendo; a segunda prova do Connect segue, e o salvo
que responde antes dela vence como antes. Motivo: o dono não usa mais o Tailscale, e cada abertura do app mandava ao
endereço salvo uma tentativa inútil, que falhava em milissegundos e enchia o diário de `machines.request_failed`.
Custo: quem usa o Tailscale com o Connect mudo espera 2 s a mais. O que antes vinha da resposta do salvo vem de outro
jeito: com o Connect provado, o `/api/peers/identificador` é lido pelo próprio Connect (credencial de aparelho) e a
rede local nova (IP trocado por DHCP, primeira vez) é aprendida e provada ali, vencendo na mesma decisão quando
responde. No nativo, o que o Connect recusa (bilhete de página, pareamento, token de peers, `/api/connect/link`)
pergunta ao salvo na hora quando a decisão não o perguntou, uma vez por decisão; o botão "Abrir no
navegador" aparece enquanto essa pergunta não foi feita, e sem resposta a recusa aparece como antes.

**A procura do Tailscale recua (25/12/2026).** O app pergunta pelo Tailscale a cada ping da lista (8 s), com o "não achei"
guardado por 30 s fixos: iPhone sem Tailscale sondava as quatro máquinas o dia inteiro. No diário do servidor de 24/12/2026,
3.765 das 6.858 linhas (45%, 1,18 de 2,65 MB) eram `machines.request_failed`, e 3.296 delas sondas a `*.ts.net`; cada volta
pede também um `/api/alcance`, que roda o `tailscale status` no servidor. A mesma sequência de horários com a espera
crescente, zerada a cada silêncio de mais de 45 s, dá cerca de 1.180 sondas (64% a menos). A espera volta a 30 s em
`esquecerRota`, que já roda na queda da conexão e na ida ao segundo plano: quem sai do app para ligar o Tailscale não espera
os 30 min. Ela volta a 30 s, e não a zero, para a conexão que cai e volta não sondar a cada queda. Todo "não achei"
conta, inclusive servidor sem Tailscale e `/api/alcance` que falhou, porque a pergunta também custa ao servidor. Custo:
Tailscale ligado no aparelho ou no servidor com o app aberto e a conexão de pé só é achado na sonda seguinte, em até 30 min.

`baseUrl` segue sendo a identidade (dedupe, sincronização, agrupamento, diário, endereço mandado
ao par). Chamada nova sai por `baseOf(s)` ou pelo `getBaseUrl` do `ApiEnv`; `s.baseUrl` cru numa
URL de chamada ignora a rede local sem erro nenhum.

Página HTTPS (PWA pelo `*.ts.net` ou pela VPS) não tenta o `http://` local: o navegador bloqueia
conteúdo misto. Valem o app nativo, o desktop nativo e o Electron (página em `http://127.0.0.1`).
A máquina precisa escutar fora do loopback (`CP_LAN_BIND_IP=0.0.0.0`); o token continua exigido.

## Atalho No Hangar: cópia única por atalho, fora da sessão

(29/09/2026, pedido do usuário.) Cada atalho tem duas formas. "Na sessão" é a antiga: o terminal
pertence à sessão que clicou e morre com ela (`registry.kill` → `close_all`). "No Hangar" roda UMA
cópia no servidor inteiro, com dono vazio e a opção `@cp_shortcut_key` no multiplexador; `close_all`
e a lista de uma sessão não a alcançam, e clicar de novo reaproveita a cópia viva. A aba dela
aparece no painel de terminal de toda sessão.

Por que não uma cópia por sessão: a VM DELPHI-02 aceita uma conexão RDP por usuário, e a segunda
derruba a primeira (`ERRCONNECT_CONNECT_CANCELLED` no terminal do atalho anterior). Fechar a sessão
que clicou também levava junto RDP e túnel.

O estado chega pelo evento `shortcut_terminals` do stream da lista, lido em paralelo com a lista de
sessões para que um tmux travado nunca atrase `sessions`; nunca há um SSE por terminal. Convidado
não recebe o evento.

**Pergunta.** O app oferece "responder pelo app" quando a linha do cursor termina em `:` ou `?` E o
processo em primeiro plano dorme esperando leitura do tty (Linux). Linha que quebra em várias linhas
da tela é reunida de volta (linhas que preenchem a largura do pane).

Medido no Linux (CachyOS, kernel 7.1): o `read -p` do bash de um atalho dorme com `wchan` =
`wait_woken`; o `sleep` dorme em `hrtimer_nanosleep` (medido em 29/09/2026 num
`tmux new-session 'sleep 60'` descartável, lendo `/proc/<pid>/wchan` do filho do shell).

No Windows (psmux) a regra é tela + CPU parados, e o `.cmd` que grava o código de saída tem regras
próprias: medição, o que falta medir e a regra de `%` em
[windows.md](windows.md#terminais-de-atalho-no-psmux).

**Limite da detecção.** A pergunta é lida do tty (`wait_woken` / `n_tty_read`): programa que espera o
teclado por `poll`/`epoll` (o `read` do fish, o readline do Node/inquirer) não vira pergunta. Incluir
`ep_poll`/`do_select` traria perguntas falsas de qualquer programa de tela cheia, então fica de fora.

## Orquestrador sem LLM: a conversa e o painel saem dos arquivos da execução

### Histórico independente das sessões

30/09/2026. O histórico lista as pastas do cofre mesmo depois de a sessão orquestradora sair
da lista. `GET /api/orq/{id}/panel` reaproveita o painel por execução; não cria sessão fictícia
e continua só de leitura. Rust abre a consulta pelo relógio da barra superior; o PWA mantém
sua tela Orquestração. Nome vem do título do plano, com projeto e caminho como identificação.

O fluxo de escrita (`orq init`, início de Task e encerramento) guarda `plan.snapshot.md` para
preservar títulos e tarefas quando a pasta original for removida. Consultar não cria essa cópia.
Execuções antigas sem plano preservado usam os dados ainda disponíveis, sem inventar tarefas.

Consumo de execução encerrada ignora sessões vivas de mesmo nome. Claude e Codex são cortados
por resposta entre início e fim, antes da agregação e da deduplicação; retomadas posteriores
não aumentam o histórico. Fonte ausente ou sem leitor histórico preciso aparece como consumo
parcial. Os registros da execução e os transcripts continuam sendo as fontes: apagar um
transcript pode tornar sua medição indisponível.

### Base do painel (29/09/2026)

A sessão `orq` não tem transcript de modelo; o que ela mostra é
lido dos arquivos da execução por um parser só, `orq_timeline.py`, e cada cliente desenha o
resultado. O `ChatEvent` ganha o campo `orq` (estrutura da linha) e mantém o texto cru, para o
cliente que ainda não conhece o campo (o app Expo) seguir mostrando o aviso de antes.

**Uma rota por execução, sem SSE por card.** `GET /api/sessions/{name}/orq/panel` devolve um
retrato da execução: Tasks, Time, Decisões, Automação, Consumo e Integração. A pasta vem da linha
em cache da lista de sessões; `runs.find` relê todas as execuções e some no reinício do vigia. O
`orq` está em `_BLOCKED` do `share_gate.py`, então o convidado não alcança a rota. O `GET` nunca
escreve na execução (o índice sqlite de custos pode ser atualizado pelo módulo de custos que já
existia). O retrato só é refeito quando um arquivo da execução muda; o estado ao vivo de cada
sessão do Time vem da lista de sessões que o cliente já mantém (`sessionsStore`), não do retrato. `automation.mode` é texto (`"auto"`, não número), e uma leitura
que falha vira item de `errors`, nunca exceção.

**Recado do `notify`, a linha e o Jev.** O `notify` grava o Jev, envia (teto de 30 s no
`orq.py`) e só então escreve a linha; por isso o parser pareia linha e Jev numa janela de 45 s
(`JEV_MATCH_S`) sobre o arquivo inteiro. Papéis, fechamentos e integração vêm do próprio
`orq.py`, por `orq_start._orq()`, e não de uma segunda leitura reimplementada.

**As quatro gravações novas do `orq.py`, e o que cada uma resolve:**

- `from` na linha do `notify`: o remetente não se deriva de nada depois (`vigia` no alarme; o
  nome de quem chamou pelo `hangar-send --whoami`; `null` na dúvida, nunca um palpite).
- Linha `advance` "T{n} entregou a rodada k · <commit>": o mock mostra a entrega e nenhum
  evento existente vira essa frase.
- `probs` na resposta do Jev: a probabilidade de cada escolha não era gravada, só a escolhida.
- `sessions.jsonl`, uma linha por sessão aberta com os ids (Claude: `session_id` e `config_dir`;
  Codex: `thread_id` e `codex_home`): o transcript de uma sessão fechada não se acha sem id, e
  o rollout do Codex só nasce no primeiro turno, então o caminho não serve. Gravar dado extra
  nunca trava a orquestração viva: falha vai para o diário e o passo segue. Nome repetido: a
  última linha vence.

**Consumo em andamento.** Soma os transcripts do time pelo índice de custos do Hangar, só do uso a partir de
`execucao_inicio` (no Claude o corte é por segmento diário do índice, não por resposta). Cada
transcript é achado por, nesta ordem: ids de `sessions.jsonl` (execuções novas), `medicao/*.json`
e a sessão viva de mesmo nome; o que nenhum caminho alcança entra em `sessions.missing` e o
painel mostra "M de N sessões". Cache de 60 s (5 s quando algum transcript não pôde ser lido
agora). **A soma nunca faz um poll esperar:** quem chega com ela em andamento recebe o último
valor guardado, ou `None` se ainda não houve nenhum (no primeiro poll a tela diz "Somando os transcripts do time…").
Tokens não são preço nem cota; o total marca `usd_partial` quando algum modelo não tem preço.

**Estado da Task.** Veredito `aprova` ou `corrige` vira "aprovada · Rk" (k = rodada do
veredito), e só `integrada` fecha a Task; `reprova` e `devolvido` viram "reprovada · Rk".

**Medido em 29/09/2026** (execução `2026-09-29-cad3e6fe`, `orq_timeline.panel` chamado em
processo contra a pasta real, não por `curl`: o backend de uso ainda não tinha a rota): o
primeiro retrato levou 0,107 s e o seguinte 0,002 s. Das 23 sessões do time, 7 tiveram transcript
achado (pela `medicao/` e pelas sessões vivas; a execução começou antes do `orq.py` gravar
`sessions.jsonl`) e 16 ficaram em `missing`. O total mostrado, 13,17 dólares, é parcial nos dois
sentidos: `usd_partial` verdadeiro e 16 sessões fora. Não medido: `time curl` pelo backend de uso
e execução `auto` nova com as quatro gravações.

**Paridade.** Web e nativo têm a linha do tempo e a aba Orquestração; a folha Orquestração do
web (celular e desktop estreito) ainda não existe no nativo, e o app Expo não tem nada disto. O
estado de cada um está em `desktop-native/docs/chat-parity.md`.
## Time da orquestração pertence ao trabalho atual

Em 29/09/2026, a configuração do app antes do grupo lia `regras-padrao.md`; trocar conta/modelo
preservava seus nomes. O planejador reproduziu os nomes globais no contrato cad3e6fe.
Nove nomes distintos tinham prefixo de outro contexto: árbitro mais quatro executores e quatro
revisores, contados nos eventos task_inicio T1–T4 e na identidade real do árbitro. Isso é um
incidente, não nove execuções. O usuário pediu usar somente o time configurado para o trabalho.

O editor e o LLM usam GET/POST `/api/sessions/{name}/orq`. Antes do grupo, o Markdown pertence
à identidade atual; uma sessão recriada com o mesmo nome não importa configuração anterior.
GET devolve `grouped`, `session_prefix` e `session_identity` para os clientes distinguirem
rascunho/grupo e isolarem edições. A criação de grupo orq promove o registro do fundador;
árbitro novo separado associa o registro de origem por POST `/orq/grupo` com gid e mtime.
A origem passa a apontar ao mesmo contrato; há uma tabela editável, sem template global.
Conflitos de versão/contrato respondem 409; edição externa não é sobrescrita pelo rollback.

CLI e backend usam a mesma identidade stdlib: chave do cano ou vida do multiplexador.
O script registra identidade do árbitro e dos papéis nos eventos, e a leitura de uma execução
viva exige identidade compatível. Re-init não preenche identidade ausente de um registro
legado pelo nome atual. Legado com pareamento real continua acessível; ausência de prova não
autoriza atribuir outra sessão. Codex legado sem chave/pane usa a thread disponível, então
seu rascunho pode mudar no /clear. Nomes novos são do contexto, escolhas existentes preservadas.

## Fechamento das sessões concluídas na execução automática

Na mesma data, `orq done` oferecia executor de Task fechada, porém só oferecia seu revisor
quando a execução inteira acabava. Consulta somente leitura com a função corrigida sobre
cad3e6fe passou a listar os revisores das Tasks 1–5 fechadas, incluindo os quatro nomes
originais. Nenhuma sessão foi encerrada nesta conferência.

O automático é `vigia.sh -e`: roda `orq advance --detach` e consulta `done` a cada ciclo.
`advance` não fecha sessões diretamente. Agora `done` oferece executor e revisor concluídos;
quem tem Task aberta e o árbitro atual ficam fora. O vigia mantém 600 s de inatividade,
proteção de subagentes, servidor remoto e três falhas de fechamento com aviso. Confere grupo
e identidade registrada antes de fechar; não alcança pessoa movida/recriada por nome antigo.

As referências antes trocavam/desarmavam o vigia nas etapas finais, podendo deixar os últimos
pares sem completar sua janela de limpeza. O vigia da execução permanece até os candidatos
terem fechamento conferido. Revisão final/retrospectiva são fechadas explicitamente pelo nome
aberto, após entregar e sem trabalho em voo; seus monitores avulsos não substituem a limpeza.

Conferências desta alteração: revisão estática independente, sintaxe Python/Bash, diff e
seleção readonly de candidatos reais. Regressões foram escritas, não executadas. Fluxos do
app, compilação e fechamento real ainda não conferidos; mudanças estão na worktree
`/home/jefferson/Projetos/hangar-orq-team-context`, não instaladas no serviço ativo.

## Cookie de login só lê

Todas as máquinas do Connect e o `app.hangar.dev.br` são o mesmo site para o navegador: a página
servida por uma máquina dispara pedidos a outra levando o cookie dela (`SameSite=Lax` não
separa subdomínios) e consegue gravar cookie com `Domain=hangar.dev.br`. Enquanto as máquinas servem
só o Hangar, um segundo domínio não resolveria: elas seguiriam no mesmo site entre si. A prévia de
porta muda essa conta, porque serve código de projeto nesse site (ver "Prévia de porta pelo
Connect"). Por isso o `cp_token` só autoriza
`GET`/`HEAD` (ação exige a senha no cabeçalho ou na query, que outra página não tem), e em https
só vale o `__Host-cp_token`, que outra máquina não consegue gravar; o PWA grava o prefixado e
apaga o antigo. O sync recusa ação com `Sec-Fetch-Site: same-site`/`cross-site`. O `cp_sync`
mantém o nome por ora: o `hub()` do app nativo só guarda `Set-Cookie` começando com `cp_sync=`.

## hangar-server: a porta pública em Rust, o Python atrás

O serviço continua subindo `python -m app.main`. Com o binário e sem `CP_RUST_SERVER=0`, o
uvicorn escuta numa porta livre de `127.0.0.1` e o `hangar-server` assume a porta pública como
filho (`app/rust_server.py`), com a porta interna, o token, a lista `forwarded_allow_ips` do dono
e um segredo novo a cada subida. O segredo vai só no ambiente do filho; no Python ele mora na
memória de `internal_api` (`set_secret`), porque no `os.environ` vazaria para toda sessão que o
backend sobe. O filho morre com o Python por um mecanismo só, em Linux, Windows e macOS: o
Python segura o stdin dele como cano, e o binário sai quando o cano fecha. Sem `preexec_fn`, que
não é seguro com threads vivas. No Windows o `Restart-HangarTask` reconhece o `hangar-server.exe`
filho do backend: sem isso, a porta "de outro processo" barrava todo reinício.

O vigia de 0,25 s (`refresh_members`) não varre a máquina: no Linux desce a árvore do filho por
`/proc/<pid>/task/*/children` conferindo a sessão, e a varredura inteira (`psutil.process_iter`)
fica como reforço a cada 5 s, porque o neto cujo pai morreu sai da árvore e segue na sessão. Fora
do Linux, ou sem `children` no kernel (aviso no log uma vez), varre sempre. `runtime-process.json`
só é regravado com pid novo, na primeira volta, depois de gravação que falhou ou se sumiu do disco.
`cleanup` e `reconcile_startup` continuam com a varredura inteira. Medida (05/10/2026, backend
isolado, zero sessões, sem cliente, ~615 processos): o Python caiu de 4,33% para 0,73% de um
núcleo, e as regravações de 115 para 0 em 30 s. Cada varredura custava 9,5–11 ms; detalhes em
`docs/migracao-rust/lista-estado/medicao.md`.

A reserva é no mesmo processo, sem novo lifespan: dois lifespans rodariam watchers e hooks em
dobro. O motivo vai ao diário como `hangar_server.reserva` (`sem_binario`, `sem_resposta`,
`protocolo`, `endereco_privado`, `quedas`, `erro`, `porta_ocupada`); cada queda, como
`hangar_server.caiu`.

**O Rust volta sozinho (D-014, 15/10/2026).** Com a abertura de sessão migrando para o Rust, a
reserva até o próximo restart deixaria abrir e reabrir sem dono. Depois da desistência o Python
atende a porta e, a cada espera de `RETRY_DELAYS` (30 s, 1, 2, 5 e 10 min, a última repetida),
tenta devolvê-la. Ordem: primeiro as sessões saem do Python pela passagem normal (`leave_python`:
operação em curso termina em até 5 s, `quiesce` com o ack da escrita em voo, trava solta, modo
`pending`); os SSE com estado do Python fecham (`state_owner_changed`) e o app reconecta. Só então
as conexões da porta pública são fechadas, a porta é solta e o filho nasce. Falhou ao soltar (ou há
Codex com processo do próprio Python, que soltar mataria): o Python segue com tudo e o Rust não
sobe naquela tentativa (`hangar_server.religar_falhou`). Subiu: `hangar_server.voltou`, e o
`_enter_rust` reabre as sessões como depois de uma queda. Não subiu: nova desistência, `enter_python`
as retoma e o gancho do modo Python roda de novo. A contagem só zera com o Rust de pé por uma
`CRASH_WINDOW` inteira; um Rust que sobe e cai em seguida segue esperando mais. Calado, outro
protocolo ou sem endereço privado com o MESMO binário falhariam igual: nesses casos a porta só é
solta de novo depois de o binário mudar no disco (inode, tamanho ou mtime). Sinal de parada no meio
da troca encerra sem subir o filho.

A porta fica sem dono do fechamento das conexões até o filho escutar (subida do binário, sem a
espera da saúde) e, se ele não subir, até o Python reabri-la: até `START_TIMEOUT` (10 s) por
tentativa no pior caso. Os SSE da porta pública não esperam o prazo de parada do uvicorn: a conexão
fechada é a desconexão que eles já tratam. O `sse_starlette` vigia o `should_exit` de qualquer
uvicorn do processo e, ao ver o da porta pública, encerraria para sempre todo SSE do processo
(inclusive os que o Rust abre no Python); por isso a vigia automática fica desligada e só o
`Server.handle_exit` (sinal real) marca a saída.

**Modo do processo (dono único, Task 5, 04/10/2026).** O coordenador tem um modo só para o processo:
`pending` desde a subida com o binário esperado até o Supervisor decidir, e de novo entre uma queda 1
ou 2 e a volta do Rust; `rust` quando a partida confirma; `python` sem binário, com
`CP_RUST_SERVER=0`, `--reload`, ou quando o Supervisor desiste. Em `pending` as sessões Claude não
passam ao Python: operações sobre elas esperam até `PENDING_WAIT_S = 30` s (uma partida leva até
20 s) e depois falham com `runtime_starting`; as esperas longas (`run_sync`, fila síncrona) contam o
próprio prazo depois disso. Com o Rust esperado, o lifespan não registra sessão Claude nem religa
cano; ao entrar em `rust`, o Rust reabre as que eram dele e abre as do boot (cano vivo, ou morto
com entrada não entregue, que é relançado), e só então roda a recuperação de transferência. Ao
entrar em `python`, cada sessão do Rust é retomada uma vez e roda o que o lifespan fazia sem o Rust.
A parada é decidida antes de qualquer ação (nem desativação nem retomada). Envio sem resposta
porque o Rust morreu espera o Rust novo e repete o mesmo `operation_id` uma vez; senão fica
incerto. Cliente Python no cano de sessão Claude em `pending`/`rust` é recusado
(`refuse_python_client`); o Codex sem terminal segue no Python em qualquer modo. A saúde
traz `protocol`, e o Python só aceita o mesmo `RUST_SERVER_PROTOCOL`: a `server-latest` é sempre a
mais nova, e uma máquina atrasada pode baixar um binário que fala outro contrato interno. Com o
Rust na frente, todo pedido chega ao uvicorn interno por `127.0.0.1`: o `forwarded_allow_ips`
dele sempre inclui esse endereço, senão a LAN passaria por loopback e escaparia do limite de
tentativas. O Rust põe no `X-Forwarded-For` o cliente já resolvido, nunca o que veio de fora.

A porta do convidado (8766) também é do Rust desde 12/10/2026: o Python não a abre em modo
nenhum, e a 8768 do Connect é a única que segue no Python (ver "Compartilhar sessão").

Os binários vêm da release `server-latest` para `~/.hangar/bin/`, pelo instalador, pelo botão
Atualizar (`_preparar`) e pelo passo `2026-10-02-hangar-server-binarios`; falha vira aviso.

### O contrato interno é versionado à mão

Não há comparação de commit entre o binário e o Python: a `server-latest` acompanha a main, e
uma máquina atrasada pode ter um `hangar-server` mais novo que as rotas `/internal` dela. Quem
barra isso é o número. Qualquer mudança nas rotas `/internal`, no conjunto de eventos do
`side-events` ou nas variáveis de ambiente passadas ao filho sobe `RUST_SERVER_PROTOCOL`
(`backend/app/rust_server.py`) e `INTERNAL_PROTOCOL` (`crates/hangar-server/src/lib.rs`) juntos,
no mesmo commit. Subir só um dos dois faz o Python recusar o binário e assumir a porta (visível
no diário); não subir nenhum não dá aviso: o Python aceita um binário que fala outro contrato, e
o defeito só aparece no comportamento. O `hangar-cano` segue o mesmo raciocínio com
o `versao` do snapshot, que acompanha o `VERSAO` de `cano.py`
(`backend/app/adapters/claude_headless/cano.py`; `VERSION` em `crates/hangar-cano/src/protocol.rs`).
O download registra no diário o commit do manifesto, só para diagnóstico.

### Linha de base (02/10/2026, antes da troca)

Fonte: backend vivo (3 sessões, 4 conexões) e benchmarks avulsos em Python 3.14, nesta máquina
(16 núcleos, 31 GB).

| Métrica | Antes |
|---|---|
| Memória do backend | 232–312 MB de RSS, 247 MB anônimos, 20 threads |
| CPU média | ~1,1% de um núcleo |
| `cano.py` por sessão sem terminal | 22 MB de RSS, 6 threads, 22 ms para subir |
| `/history` (Claude 0,9 MB / Codex 3 MB / Codex 35 MB) | 5–8 ms / 15–20 ms / 80–110 ms |
| `/history` completo, Claude 300 MB / `limit=200` | 362 ms / 45 ms |
| Atraso do laço com 8 leituras de histórico em paralelo | p99 9,6 ms, máx. 16 ms |
| Recursos presos por chat aberto | 2 threads do pool do anyio (limite 200) e 2 inotify |

### Depois da troca

Preenchida na verificação manual com o dono, mesma máquina e mesmas sessões da linha de base.
O `MainPID` do serviço é o `uv`, não o Python: o backend é o filho dele e o `hangar-server` é
filho do backend.

- Backend e `hangar-server` (RSS em KB):
  `PY=$(pgrep -P $(systemctl --user show -p MainPID --value hangar-backend.service))`,
  `RS=$(pgrep -f .hangar/bin/hangar-server)`, `ps -o pid,rss,nlwp,args -p $PY,$RS` e
  `grep RssAnon /proc/$PY/status`.
- `hangar-cano`: `ps -o pid,rss,nlwp,args -p $(pgrep -f hangar-cano | head -1)`.
- `/history`, cinco vezes por sessão, mediana (`ls -l` do `jsonl` confere o tamanho):
  `for i in 1 2 3 4 5; do curl -s -o /dev/null -w '%{time_total}\n' -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:8765/api/sessions/<nome>/history"; done`;
  na sessão Claude de 300 MB, sem e com `?limit=200`, se ela ainda existir.
- Chats abertos: com nenhum aberto, `nlwp` do `$PY` e `ls -l /proc/$PY/fd | grep -c inotify`;
  abrir 4 chats (2 sessões × celular e web) e repetir.

Anotar valor e unidade, a sessão de cada `/history`, e o que não deu para medir e por quê.

| Métrica | Depois |
|---|---|
| Backend Python (RSS, anônimos, threads) | |
| `hangar-server` (RSS, threads) | |
| `hangar-cano` por sessão sem terminal (RSS, threads) | |
| `/history` (Claude 0,9 MB / Codex 3 MB / Codex 35 MB), mediana de 5 | |
| `/history` completo, Claude 300 MB / `limit=200` | |
| Threads e inotify do Python com 4 chats abertos, contra 0 abertos | |

**Terminal real do dono (parte 4, Task 8, 06/10/2026).** Fora do Windows, o `WS .../term` do
dono (`?token=` só; Bearer e cookie são recusados) abre o PTY no Rust
(`term/`, `portable-pty`). A Origin era perguntada ao Python em `/internal/term/origin`; desde
17/10/2026 o dono com token não a confere mais (entrada "WebSocket do dono com token não confere
Origin").
Recusa antes do aceite é 403, como o fechamento antes do `accept` do Starlette; multiplexador
fora e teto de 64 painéis aceitam e fecham com 1013 e o motivo. O tamanho da janela fica na
opção `@hangar_term_size` da sessão enquanto o painel vive, e o `main.rs` repõe ao subir o das
sessões que um Rust anterior deixou no tamanho do painel. Medidas em
`docs/migracao-rust/parte4/medicao.md`. Desde a Task 10 o Windows também abre o painel do dono
no Rust (ConPTY do `portable-pty`); as regras de lá estão em `windows.md`, "Terminal real do
dono no Windows é do Rust".

**Porteiro do terminal (parte 4, Task 9, contrato 30; 16/11/2026 sem o Python).** A porta de
entrada é só do Rust (`term/mod.rs`), em todas as portas: convidado de convite (8766), convidado
com login e aparelho do Connect chegam já decididos pelos porteiros, e o painel é o mesmo `Terms`,
então dono e convidado se derrubam com 1000 "outra conexao assumiu" como dois donos. Quem não é
dono nem convidado leva 403 vazio no aperto de mão, com a falha contada uma vez pelo perfil
`TerminalWebSocket` do contador (só o `?token=` vale; origem bloqueada recusa sem nova falha;
loopback nunca conta); convidado sem `Share` na sessão leva 403. GET sem aperto de mão, outro
método e o convidado nos terminais do Hangar são o caminho sem rota (404 do Rust). Saíram a porta
de entrada `termsock.py`, a ponte `list_bridge.py` e a rota privada `/__hangar_server/term`.

## Lista do dono no hangar-server

(05/10/2026, lista-estado Task 17; contrato interno 27, sem mudança.) `GET /api/sessions` e
`GET /api/sessions/events` do dono saem do `ListHub` (`crates/hangar-server/src/list/hub.rs`);
convidado, outros métodos e o Python em modo `python` continuam com o `sse.py`/`api.py`.

- **Um produtor por servidor**, ligado pela primeira lista aberta e parado quando a última fecha
  (como o `_ListRefresher`). Tique de 1,5 s contado do fim do trabalho: descoberta, fatos do Python
  (`/internal/list/facts`, prazo de 1 s), classificação, decoração e rebaixamento. A assinatura é a
  do `_list_sig`; o JSON só é montado quando ela muda, e cada conexão só lê o último publicado
  (`watch`). Nenhum trabalho por conexão além de recortar quadros.
- **Retrato compartilhado:** o tique grava o retrato da ponte (`ListBridge::refresh`); o `GET`, o
  vigia de travada e a lista do convidado reaproveitam até 2 s, e invalidar (`list.invalidate`)
  força produção nova. Sem lista aberta, o `GET` produz na hora.
- **Contagem de listas do dono:** vai em todo pedido de fatos (o do tique e o do retrato), então a
  chave do cache de fatos não alterna e o Python ajusta a presença do app por ela (`app_remoto`).
- **Sessão sem terminal:** toda produção lê `RuntimeRegistry::list_snapshots` (por chave, prazo de
  1 s por sessão) e acha a linha pela vida `k:<chave>`. Ator que não respondeu fica com o erro no
  retrato e a linha mostra `list_runtime_unavailable`, nunca parada calada; sem runtime ligado, a
  linha diz `list_runtime_absent`.
- **Falha:** `GET` responde 503 no formato do `api.py` (`erro_mux_indisponivel` com o motivo do
  multiplexador; demais, `erro_lista_indisponivel` com o código, `rust.list_route_failed` no
  diário). O SSE manda `list_error` com `{"code"}` uma vez na transição (`rust.list_failed` no
  diário) e a volta reemite a lista mesmo igual. Fatos que nunca responderam deixam `facts.unknown` e a
  lista sai com o que se leu. Fatos que caíram depois de uma resposta boa só marcam
  as linhas (`list_facts_unavailable`). Linha escondida do dono não sai.
- **Caches por sessão:** nome fora da lista por 10 s sai de resolução, contexto, resposta e
  classificação (o `_forget` de quem morre sem o Python fechar). Os 10 s cobrem a linha que some numa
  rodada só sem perder a resolução semeada.
- **Telas:** os códigos `list_*` da linha têm frase em `messages/*.json` (`problema_list_*`), lida
  pelo web (`lib/problema.ts`), pelo app (`SessionProblem.tsx`) e pelo nativo (`problema_<código>`).

Medida (backend isolado, release, 20 sessões Claude de mentira paradas, uma lista do dono aberta):

| | Antes (Python serve, Rust só retrato) | Depois (hub no Rust) |
|---|---|---|
| CPU do Python (ms por s) | 11,5 e 14,0 | 11,7 |
| CPU do Rust com filhos (ms por s) | 5,5 e 5,7 | 7,3 |
| Servidor tmux (ms por s) | 0,7 e 0,8 | 0,8 |
| Marcador muda → `sessions` no SSE (mediana / máx, 10 vezes) | 1,36 / 2,28 s | 0,73 / 1,20 s |
| Pico de RSS do Rust | 22,6 MB | 28,7 MB |

Metodologia: CPU por `/proc/<pid>/stat` (`utime+stime+cutime+cstime`) em 60 s depois de 10 s de
aquecimento; sessões são panes com `claude --session-id` de mentira, transcript de 50 linhas e
marcador `idle` no `HOME` isolado; latência do `os.replace` do marcador até o `sessions` com o
estado novo. O Python não caiu: antes ele produzia o refresher e respondia os fatos do retrato a
cada 2 s; agora responde os fatos a cada tique (1,5 s). O Rust gasta mais porque produz a cada
tique em vez de servir o retrato de 2 s, e é isso que corta a latência pela metade (antes o
refresher de 1,5 s lia um retrato de até 2 s).

### Lista acordada por arquivo

(05/10/2026, lista-estado Task 18; contrato interno 27, sem mudança.) Entre os tiques, o produtor
observa com `notify` as pastas `.hangar-state`, `sessions` (registro nativo) e `.hangar-askq` de
cada conta: um observador só, pastas deduplicadas por `canonicalize` (conta com link para a mesma
pasta conta uma vez), armado antes de cada rodada inteira para nenhuma escrita depois da leitura
dos marcadores se perder. Abrir e fechar arquivo (`Access`) é ignorado: as leituras da própria
lista o acordariam sem fim.

- **Rodada parcial:** a escrita acorda o produtor; a rajada é juntada em 150 ms e
  `ListBridge::reclassify` relê os marcadores (`HookStates::refresh` devolve as sessões cujo
  arquivo mudou; a pergunta aberta sai do nome do arquivo) e reclassifica e decora só essas linhas
  sobre a última rodada inteira guardada, sem descoberta, sem pergunta ao Python e sem `git`. A
  assinatura decide se publica; o retrato do `GET` passa a levar o resultado.
- **Só sobre a rodada inteira que deu certo:** rodada inteira com erro ou fatos desconhecidos
  apaga a guardada, e a escrita espera o tique; senão a parcial republicaria a lista velha por
  cima do `list_error`. Sessão nova (fora da rodada guardada) também espera o tique.
- **Teto de frequência:** sem rodada guardada, com erro ou sem linha afetada, nada roda até o
  tique. Fila de avisos com 256 lugares; cheia, ou `rescan` do sistema, a próxima rodada é a
  inteira.
- **Falha:** observador que não arma (limite do inotify, pasta ilegível) ou pasta observada que
  some vai ao diário (`rust.list_watch`, `<conta>/<pasta>` e código) uma vez por troca de código;
  pasta apagada e recriada entre dois tiques é rearmada pelo inode. O tique de 1,5 s continua
  valendo. Conta sem a pasta é normal e não vai ao diário.

Medida (mesma montagem acima, `scripts/medir-lista-hub.py`, duas rodadas de cada):

| | Antes (só tique) | Depois (acordada por arquivo) |
|---|---|---|
| Marcador muda → `sessions` no SSE (mediana / máx, 10 vezes) | 0,74 / 1,20 s e 0,74 / 1,21 s | 0,16 / 0,16 s e 0,16 / 0,16 s |
| CPU do Rust com filhos, parado (ms por s) | 7,3 e 7,7 | 7,8 e 7,8 |
| CPU do Python, parado (ms por s) | 11,5 e 11,7 | 11,5 e 11,0 |
| Pico de RSS do Rust | 27,7 e 27,8 MB | 23,3 e 22,2 MB |

A latência que sobra é a janela de 150 ms. Parado, o custo a mais por tique é a cópia das linhas
Claude da rodada (só com lista aberta) e o `stat` das pastas observadas: dentro do ruído.

## Custos e uso no hangar-server

(03/10/2026, Parte 3; contrato interno 20 na junção com o dono único e a lista de worktrees.) O Rust
atende `/api/costs`, `/api/uso`, `/api/cotacao` e `/api/sessions/{name}/cost` para sessões Codex.
Claude, Codex, Pi, omp e Kimi alimentam o índice de custos; o relatório de Uso mantém as fontes
que a referência Python já oferece. Escopos e rótulos chegam do Python pelo contrato interno,
incluindo a identidade canônica da conta e o repositório. Preços e mapa de áreas continuam
sendo metadados explícitos da coleta. Fuso fixo UTC-3, chaves, ordem dos arrays/dicionários e
campos nulos seguem os modelos Python.

### Índice próprio e reserva

Com o Rust de pé, as quatro rotas são só dele (regra do dono único, 04/10/2026): uma tentativa
por pedido; falha interna vira 503 com `error_code` e `detail.{code,params.motivo,msg}` (o
envelope que o `lerErro` do app traduz), uma linha no `hangar-server.log` e o evento
`rust.costs_failed` gravado pelo próprio Rust no diário. Códigos fixos `costs_no_scopes`,
`costs_no_disk`, `costs_reader_panic`, `costs_sqlite`, `costs_json`, `costs_worker_join`,
`costs_io`, `costs_non_finite` e `internal_info`; o campo `sessao` do diário leva o nome da
sessão no custo avulso e a rota (`costs`, `uso`, `cotacao`) nas outras, para uma não esconder a
outra no limite de uma linha por minuto. Nada é repassado ao Python por falha. A coleta que
falhou fica guardada, e um pedido 5 s depois dela já dispara outra atrás (sem esperar `fresco`
nem os 30 s; antes disso só a falha guardada, para disco ou escopos fora do ar não virarem uma
varredura por pedido); por isso um pedido seguinte pode voltar 202 ou 200.

**Pasta que não deu para ler nunca apaga linhas** (04/10/2026). A listagem separa pasta que
sumiu (`NotFound`, as linhas dela saem) de pasta que não abriu, parou no meio ou cujo arquivo
não se resolve (permissão, E/S): essas entram em `unread`, e `Index::sync_keeping` não apaga
nenhuma linha conhecida debaixo delas. Conta Codex com pasta ilegível, ou cuja `home` nem se
resolve, segue ativa no relatório com as linhas como estavam. `forget_outside` só apaga com
`NotFound` (o `exists()` é falso também com permissão negada). A causa vai ao log
(`custos_pasta_ilegivel`, tipo de erro, uma linha por tipo e minuto) e ao diário
(`rust.costs_dir_unread`, código `costs_dir_<tipo>`, sessão = rota) no pedido seguinte; a
resposta continua 200. Erro SQLite registra código e código estendido onde nasce (nunca a
mensagem, que pode ecoar valor de coluna), e erro de disco registra a etapa e o tipo. Os cards
da tela inicial mostram a frase traduzida do 503 com o código entre parênteses. Aquecimento 202,
ausência legítima 404, relatório vazio e falta de tarifa/cotação não são falha. A versão
anterior (contrato 8: quatro tentativas e passagem da parte ao Python, rota
`/internal/rust-failure`) saiu na junção com o dono único (contrato 18, hoje 20).

O índice Rust chama-se `custos-rust.sqlite3`. No Linux/macOS fica em
`$XDG_CACHE_HOME/hangar/custos` quando a variável contém caminho absoluto, ou
`~/.cache/hangar/custos`; no Windows, em `%LOCALAPPDATA%/hangar/custos`, com a reserva local do
perfil quando essa variável falta. O banco Python é independente (`custos.sqlite3`). A mudança
do destino padrão Python discutida no PR #27 não está integrada nesta branch; não pressupor
que os dois índices já usam a mesma pasta. Nenhum índice vivo foi usado na prova.

Índice ausente aquece em background e responde 202 com progresso; um pedido fresco tem espera
limitada. Índice indisponível ou escopos inacessíveis viram 503 com código. Falta
do binário, protocolo incompatível e `CP_RUST_SERVER=0` conservam a reserva geral da porta
pública. A recuperação do índice corrompido fecha os recursos da tentativa antes de reconstruir
e repetir, sem copiar o índice Python.

A validação entre máquinas em 03/10/2026 revelou diferenças no último bit das somas quando
a ordem dos arquivos variava. Python e Rust agora ordenam os caminhos na listagem e nas
consultas do índice, preservando a sequência interna de cada arquivo. Ordenar a consulta
também corrige índices existentes, cuja ordem de inserção muda após atualizar um arquivo.

O CI de 03/10/2026 também expôs dois pontos de portabilidade: a raiz do repositório deve
ser resolvida antes de classificar origens, e a seleção de regras de projeto deve aceitar
ambos os separadores de caminho. Python e Rust usam essa seleção comum; o marcador
`project-paths:1` nas assinaturas reconstrói somente as áreas salvas, preservando os custos.

Cotas permanecem no Python: dependem das APIs dos provedores e compartilham cache/espera de
429 com criação de sessão, loop e MCP. Duplicar isso no Rust criaria duas consultas e duas
políticas de espera. `stats` continua no fluxo de chat Python; custo por papel da orquestração
também continua usando seu índice Python. A porta pública em Rust não duplica esses produtores.

### Medida e paridade

A [análise anterior](../migracao-rust/parte3/analise.md) mediu **41,9 s** de coleta Python sem
índice, **0,08–0,14 s** de atualização incremental e pico de **211 MB** após ler o uso inteiro.
O corpus mudou desde essa análise; os números seguintes são uma nova comparação dos dois
leitores sobre as mesmas entradas, não uma repetição daquele conjunto antigo.

Prova final sobre `caf615db`, build release, processos avulsos no Linux/glibc. Snapshot de
**5.547 arquivos**, **4.497.268.800 bytes**, preservando os caminhos e identidades originais.
As dez sobreposições do namespace são somente leitura; os dois índices SQLite e o temporário
do SQLite ficam numa pasta privada descartável. Escopos, rótulos, preços, áreas e `now` foram
capturados uma vez; cotação nula nos dois relatórios. Cópia, metadados e compilação ficam fora
do tempo de varredura. “Fria” significa **índice novo**: as páginas dos arquivos já estavam
aquecidas pela cópia e pela leitura Python; não se limpou o cache de páginas do sistema.

| Operação | Resultado |
|---|---:|
| Coleta Python com índice novo | 38,842 s |
| Coleta Rust com índice novo | 3,270 s |
| Coleta incremental Rust, mesmos bytes e mesmo índice | 0,038157 s |
| Pico Rust após relatórios frios e serialização | 87 MiB |
| Pico Rust do processo completo, incluindo incremental e novos relatórios | 93 MiB |
| Divergências dos relatórios completos Python/Rust | 0 |
| Divergências de linhas, offsets, tamanhos e caudas nos dois índices temporários | 0 |

O pico é `VmHWM`, arredondado para cima, após leitura, agregação e serialização; inclui os
relatórios incrementais, não apenas os workers da varredura. O uso percorreu **103.814 linhas**
e **4.457 linhas de tokens**. A descoberta real das origens Rust e Python coincidiu em **198
entradas**, incluindo valores e ordem; o builder Rust não recebeu o mapa Python como resultado.
Após a segunda coleta, os relatórios Rust também permaneceram idênticos byte a byte aos frios.
As metas de menos de 5 s e 100 MiB foram atingidas nessa prova.

As primeiras comparações de arquivos vivos divergiram porque os transcripts cresceram entre
leituras. O snapshot resolveu isso sem excluir fontes, alterar identidades ou ajustar golden.
O script compara inteiros, tipos, chaves e ordem exatamente; frações seguem tolerância de
`1e-9 * max(abs(a), abs(b), 1)`. Só contagens, posições de campos e códigos entram no diagnóstico;
os bytes reais ficam fora de fixtures e logs e são removidos ao terminar.

### O que reduziu tempo e memória

`caf615db` preservou o contrato e corrigiu o custo da implementação: buffer antes do compressor
do estado, janela limitada com mais trabalho disponível às quatro threads, cálculo das áreas
nas leituras e pré-filtro das linhas Claude/Codex que nenhum acumulador consome. O Uso é
agregado enquanto o índice entrega as linhas (`fold_usage`/`UsoBuilder`), sem materializar a
coleção inteira. No Linux/glibc, `tune_allocator` fixa o limite de devolução de memória antes
da coleta; o exemplo usa o mesmo ajuste do servidor. Não houve mudança de tarifa, corte de
dados ou normalização de saída para atingir as metas.

A comparação não se reproduz mais: `scripts/comparar-custos.py` saiu com o leitor Python em
`0626ed24c`, e o exemplo `crates/hangar-server/examples/custos.rs` saiu depois. O último commit com
os dois é o pai de `0626ed24c`.

### Visão resumida da tela inicial (`?view=summary`)

O card de uso da tela inicial (web e nativo) e a gaveta do app leem só `totals`, `by_day`, `by_model`,
`sem_tarifa`, `applied` e `usd_brl`; o relatório inteiro tinha ~1 MB, quase todo `combos`.
O detalhamento por projeto da Central (nativo, API 39) lê também `by_source`, `by_project` e
`anterior`, que são pequenos. `GET /api/costs?view=summary` monta só esses nove campos pelas
mesmas funções e na mesma ordem de soma (`build_summary`; teste compara campo a campo com o
inteiro), com chave de cache própria.
Sem o parâmetro, ou com outro valor, sai o relatório inteiro: cliente antigo e servidor antigo
(Python incluído, que ignora o parâmetro) continuam iguais. A tela de Custos segue pedindo o
inteiro.

Medida em 04/10/2026, esta máquina (i5-13400F, carga 7–15 de outras sessões), `hangar-server`
release isolado (porta livre, `XDG_CACHE_HOME` temporário, Python falso só com os escopos reais),
mediana de 15 pedidos para "pronto" (relatório em cache) e o primeiro pedido para "remontando"
(índice pronto, relatório fora do cache):

| `/api/costs` | Inteiro | Resumido |
|---|---:|---:|
| `all`: pronto / remontando | 2,23 ms / 21,6 ms | 0,20 ms / 13,6 ms |
| `all`: corpo / gzip | 1.020.394 B / 136.788 B | 15.798 B / 3.628 B |
| `7d`: pronto / remontando | 0,92 ms / 14,6 ms | 0,32 ms / 14,6 ms |
| `7d`: corpo / gzip | 368.571 B / 48.325 B | 5.521 B / 1.590 B |

Python (medida do kick-off na mesma máquina): 2–8 ms pronto, 90–200 ms remontando, 1 MB.
Reconstrução do índice do zero, mesmos escopos, rodadas seguidas na mesma hora: Python
(`_sincronizar` com `_CACHE_DIR` temporário) 41,5 s e 40,6 s, pico 169 MiB; Rust
(`examples/custos`, índice novo) 6,5 s e 6,3 s, pico 57–58 MiB (as três primeiras rodadas, com o
cache de páginas ainda frio, deram 18,9 s, 10,8 s e 7,1 s). Pelo servidor, do primeiro pedido ao
primeiro 200: 9,7 s.

### Uso real ainda pendente

A prova foi por arquivos e processos avulsos. O dono ainda precisa conferir Custos e Uso no
web, o card no celular e no nativo; “Atualizar dados”; filtros e clique num item de Uso; custo
de sessão Codex; aquecimento ao recriar o índice Rust; e reserva com `CP_RUST_SERVER=0`.
Nenhuma tela, backend vivo, índice de produção ou serviço foi alterado nesta prova.

### Prova de uso real do dono único (04/10/2026)

Backend da branch `feat/rust-single-owner` (`d6dbdc36`) isolado pelo `scripts/prova-dono-unico.py`
(unit transiente, HOME, portas e `tmux -L` próprios, Haiku). Criar e mandar na hora: 10/10 sem
terminal e 10/10 com terminal, cada mensagem uma vez, nenhum "religou"/"desligou" e nenhum
`runtime.*` no diário. Fila com o Claude ocupado (3 em ordem, uma vez cada), `/clear` com o chat
aberto (não cai), restart com fila e com cano morto (uma entrega, parada em 0,2 s sem SIGKILL),
uma queda do Rust (sessão segue no Rust novo, envio durante a queda sai uma vez), três quedas em
60 s (o Python assume, nada duplicado), trava de escrita na fila (400 com código, sessão segue no
Rust), Git ocupado (503 `workspace_busy` em 0,01 s, nada no Python) e troca de conta com e sem
terminal (0,6–0,7 s, mesma chave, uma entrega na conta nova). Ficam manuais no app real a entrega
incerta forçada no terminal e a transferência Claude → Codex. Tabela e achados (um
`reopen_failed` intermitente no restart, e o 500 com pilha da política com geração antiga) em
[`prova-real.md`](../migracao-rust/dono-unico/prova-real.md).

## Estado ao vivo de Claude com terminal no `Monitor` do Rust

(06/10/2026, parte 4 da migração, Task 5.) Com o `hangar-server` de pé (`rust` ou `pending`), o
estado ao vivo, a prévia, a pergunta nativa, a sugestão e o `problema` de Claude com terminal saem
de um `Monitor` por hub (`side.rs`, fonte de produção em `state/live.rs`), criado com o primeiro
assinante e parado com o último. Assinante é o `/events` do dono ou o canal privado
`GET /__hangar_server/state/{name}/events` (segredo e loopback, HTTP/1.0), que o `merged_events`
do Python lê para o convidado (8766) e o dono pelo Connect (8768). Assim a sessão nunca tem dois
donos: captura, `permission.observe` e `session.dead` saem uma vez, de um lugar só.

- O `Monitor` publica pelo retrato do hub (`publish_own`, mesma regra de repetido) e pede a entrega
  por `session.deliverable` na borda; a conexão interna do Python deixa de rodar `StateMonitor`,
  `PreviewBroker`, o `tail_pump` (que só servia à supressão da prévia), a sugestão, a pergunta e o
  `drain`. Se o Python mandar um dos quatro eventos para sessão do Rust, o hub descarta e registra
  `state_python_leak` uma vez por sessão.
- O erro do envio terminal e o motivo de entrada parada chegam pelo `watch` compacto por nome
  (`RuntimeRegistry::terminal_status`), escrito pelo próprio `TerminalActor`. O monitor lê o
  último valor ao conectar e só acorda por mudanças da sua sessão; não assina o canal global nem
  consulta o ator para recuperar eventos perdidos. A reabertura limpa o erro da vida anterior;
  erro e frase continuam visíveis na reconexão. O canal global continua atendendo os consumidores
  do coordenador Python (inicialização, recuperação, controles e troca de conversa). Falha de
  abertura ou de ciclo de vida gravada no canal `live` do nome aparece ao conectar, quando o ator
  não tem erro, até ele publicar de novo; a mesma tarefa segue o `plugin::Store` da sessão.
- `rebind` (`/clear`, troca do filho) acorda o `Monitor` na hora: o retrato perde o estado e o novo
  sai sem esperar o tique. A captura é recriada na época nova (o pool solta o vínculo velho do
  mesmo consumidor) e solta ao fim do `Monitor`.
- A resposta gravada que suprime a prévia vem das linhas do leitor do transcript do hub, semeada
  pelo fim do arquivo ao ligar (o leitor começa no fim); a gravação acorda o `Monitor` e a prévia
  repetida sai sem rodada nova.
- Arquivos da sessão e prévia do hook em `spawn_blocking` com prazo; falha vai ao diário. Retrato
  dos fatos que falha ou nunca chegou é `problema=state_facts_unavailable`
  (`state_facts_missing` no detalhe quando não houve resposta nenhuma).
- O `Sources` não tem corpo padrão em método nenhum: a fonte de produção que esquecer um não
  compila (a remoção já pegou duas fontes de teste incompletas).
- **Atualização de 11/10/2026 (contrato 52).** O retrato e os serviços que o `Monitor` pedia ao
  Python saíram: `GET /internal/sessions/{name}/state-facts` e `POST …/state-service`
  (`permission.observe`, `session.dead`, `session.deliverable`). Os fatos do plugin vêm do
  `plugin::Store` do Rust, a memória do modo de permissão é a `PermissionMemory` do Rust e a
  entrega é `RuntimeRegistry::drain` chamado por `LiveSources::deliverable`. O texto acima que cita
  esses serviços é histórico. Ver
  [fronteira](#perguntas-permissões-e-ciclo-de-vida-no-rust-fronteira-com-o-python).
- Medida (`docs/migracao-rust/parte4/medicao.md`, Task 5): 20 chats trabalhando, Python de 176,5
  para 29 ms de CPU por segundo e o total de 297,5 para 146; latência marcador → `state` igual à do
  Python (mediana ~0,45 s), com a cópia dos marcadores relida só quando o observador das pastas vê
  escrita.

### Avisos de envio terminal por sessão

(12/10/2026.) Cada monitor assinava o broadcast global e clonava `RuntimeEvent.data` antes de
filtrar a sessão e o tipo do evento. O ator agora publica só código de erro, frase e motivo da
entrada parada no canal do nome. A atualização aproveita o snapshot que já ia ao Python.

Prova local: sete testes unitários de `terminal_status`, incluindo dez publicadores concorrentes,
84 testes de `terminal_runtime` e 20 de `conversations` passaram. Cobrem estado anterior à
assinatura, reconexão, isolamento, erro/recuperação, reabertura e mensagens no SSE. Não houve
reinício do servidor em uso nem medição de ganho de CPU ou latência no app.

### Codex sem terminal: o feed do runtime no lugar do `Monitor`

(08/10/2026, parte 5B, Task 9.) Com o Rust dono do Codex sem terminal, cada prévia ia ao Python
por `/runtime/events`, subia a `revision`, virava um `StateEvent` inteiro no `state_stream` e
voltava ao hub pela conexão interna: com 10 sessões trabalhando, Python + Rust subiam de 62,5–65,5
para 91–92 ms/s ([medicao-5b.md](../migracao-rust/parte5-codex/medicao-5b.md)).

- O ator do Codex escreve num `watch` por nome (`RuntimeRegistry::live`) a vista pública, o erro
  durável e as três prévias; prévia não vai mais ao `events` nem sobe a `revision` (o espelho do
  Python segue consecutivo). `view`, `state`, `problem`, `rate` e voz continuam lá, porque o
  Python ainda usa o espelho para controles, modelo, `/commands`, religação e fatos da lista.
- O hub de Codex sem terminal (`Binding.headless`, vindo do `info`) liga o `RuntimeFeed` pelo
  mesmo `SpawnMonitor`: acorda pelo `watch` ou pela resposta gravada, espera 150 ms e publica só o
  que mudou (`ask_question`, `state`, `preview`, `pensamento`, `ferramenta`; `suggest` nunca).
  Todo problema sai como `problema=runtime_falhou` (o código que web, app e nativo traduzem) com
  `<código>: <frase>` no detalhe: erro do ator, pânico do ator (`runtime_panic`), abertura de
  Codex que falhou, servidor sem registro (`runtime_absent`) e pânico do feed (`state_feed_failed`,
  também no diário `rust.state_feed_failed`, até o próximo assinante). Sessão fora do registro
  (parada, encerrada, abrindo) é `idle` sem problema, como no Python. O `close` de uma vida que
  acabou com erro e a abertura que falhou deixam o erro até a próxima abertura.
- Dono único: o hub descarta os seis do Python com `state_python_leak`; o Python não os produz
  (`_estado_do_rust(provider, name)`) e não alimenta as fontes de prévia do Codex
  (`_push_channels`). A confirmação da fila saiu do `tail_pump` da conexão interna para o hub
  (ver [Fila durável ao vivo no hub do Rust](#fila-durável-ao-vivo-no-hub-do-rust)). Trocar de modo é troca de provider
  no `sse.py` e religa o hub. O canal privado serve os seis ao convidado e ao Connect.
- A lista lê o `state` do feed em `Published` pela chave do rollout; sem chat aberto vale o fato do
  Python. Claude sem terminal entrou no mesmo feed na C1 (seção abaixo).

### Estado do Claude sem terminal no feed do runtime

(08/10/2026, parte 5, C1; decisão do dono; contrato 41.) O mesmo feed do Codex passou a servir o
Claude sem terminal (`Provider::ClaudeHeadless`): `state`, `preview`, `ask_question`, `suggest`,
`pensamento` e `ferramenta` saem do ator Rust direto no hub, sem passar pelo Python, e o hub
descarta as cópias que o Python ainda mandar (`state_python_leak`). `last_usage`, `reload_stamp` e
`unknown_private` também rodam no Rust.

- Motivo: com uma sessão Claude sem terminal gerando resposta (medida de 08/10), o Python gastava
  +33 ms/s e o Rust +14 ms/s, e o `state` saía a 1,3/s contra 0,7/s da `preview`. Cada evento
  fazia a volta ator → Python → hub. Roteiro para repetir:
  [medicao-c1.md](../migracao-rust/parte5-claude/medicao-c1.md).
- `suggest` vem dos fatos do plugin que o Python empurra (o plugin ainda é dele até a C2). O feed
  reage ao empurrão e relê o retrato dos fatos a cada 25 s (o que renova o interesse no Python),
  na hora quando falta sequência e, depois de falha, a cada 5 s.
- Sessão parada (fora do registro do Rust) mostra o estado estacionado: linha de status
  (modelo, esforço, contexto), modo de permissão, último modo diferente de `plan` e o problema da
  última vida. Sem sidecar e sem troca de modo ou transferência de agente em curso
  (`transfer_active`/`in_transfer_ms` empurrados) o estado é `dead`.
- O dono do estado no hub é escolhido pelos eventos e pelo provider: Claude e Codex sem terminal
  publicam os mesmos seis, e a transferência de conversa entre eles (mesmo nome) troca o feed.
- `native_message`, `session.patch_meta` e `session.clear_cano` do Claude passaram ao Rust na #145
  (ver [O Python fora do arquivo de estado da fila](#o-python-fora-do-arquivo-de-estado-da-fila)).

Limites conhecidos:

- O estado estacionado é recalculado quando o feed acorda, até 25 s depois da mudança; o Python
  reagia em cerca de 1 s.
- Sem fatos empurrados ainda, o estado é `idle`, nunca `dead`.
- O problema da última vida vem só do sidecar durável; erro que não chegou ao sidecar não aparece.
- O retrato dos fatos é lido dentro do laço do feed, antes de publicar: um Python travado atrasa
  o estado ao vivo em até 1 s (o prazo do pedido) a cada 25 s, ou a cada 5 s depois de uma falha.

## Fila durável ao vivo no hub do Rust

(15/10/2026, contrato 70.) As bolhas `queued-`/`local-` do chat aberto (`message` e
`queue_confirmed`) saem de um produtor por hub e por geração (`queue_feed.rs`), no lugar do
`PromptQueue.follow` que a conexão interna abria no Python. Ele lê a projeção
`<conta Claude>/.hangar-queue/<nome>.jsonl`, acorda pelo observador da pasta e por um batimento de
5 s, pula a rodada com a mesma marca de arquivo e publica pelo retrato do hub. O canal privado leva
as bolhas a quem entrou pelo Python (Connect 8768, convidado com login próprio); a conexão interna
não abre o `follow`, não chama `_confirm_codex_queue` nem segue o rollout do Codex. A baixa da fila do
Codex sem terminal é pedida pelo hub ao ator, em processo, ao nascer e a cada `user_msg` do rollout.
O `follow` do Python fica com Pi, omp, Kimi e o modo `python`.

- Motivo: a confirmação do Codex fazia a volta Rust → Python → Rust (`op confirm`), e uma linha
  ruim na fila derrubava a conexão interna inteira (estatísticas, mods, navegador).
- Diferença do Python, que fixava o corte ao abrir: hub aberto antes da primeira linha do
  transcript procura o início da conversa a cada rodada, como o painel, e a bolha da conversa
  anterior que perde o corte sai do retrato (`queue_cut_arrives_with_the_first_transcript_line`).
  Também sai a mensagem enviada antes dessa primeira linha (o primeiro prompt da sessão nova): é o
  corte do painel, do `/history` e do aparelho que abria depois no Python. O aparelho aberto a
  mantém até o transcript trazê-la. Erro ao abrir o transcript, menos o que ainda não nasceu, vai ao
  diário (`queue_start_unreadable`) a cada rodada, com limite.
- Prova de paridade: `backend/tests/fixtures/contract/golden/queue_follow.json` (40 cenários) e
  `queue_start_ts.json` (19 inícios de conversa), gravados do `follow` real por
  `gen_queue_follow.py`; o teste do Rust compara nome e `data` byte a byte. O serde_json do projeto
  já escreve o número como o pydantic (`1e+20`, `1.5e-7`, `1000000000000000.0`).
- Diferenças aceitas, todas defeito do Python: a troca de conversa esvazia a fila do retrato e
  descarta quadro da geração anterior; o retrato não entrega nota local com mais de 30 s; o teto de
  32 só descarta confirmada ou nota local; linha que não é objeto, `text` que não é texto, `ts` que o
  `float()` recusa, `NaN`/`Infinity` e `id` objeto ou lista pulam só aquela linha (um aviso
  `queue_line_skipped` por minuto e sessão); U+2028, U+2029 e U+0085 crus não quebram a linha; no
  início da conversa, `time` bool não conta; dono que entra num hub só de convidados não recebe a
  fila de novo.

## Observação terminal Rust: erro visível, sem captura Python

(20/10/2026: `terminal_observacao_falhou` e `state_facts_unavailable` continuam sendo produzidos,
mas o portão de saída os leva ao diário em vez da tela; ver
[aviso na tela só para ação que falhou](#aviso-na-tela-só-para-ação-que-falhou-ou-bloqueio-real-20102026).)

(Parte 4, Tasks 5 e 7, 06/10/2026.) Com o Rust de pé, quem lê a captura de Claude com terminal é o
`Monitor` do Rust, em processo (`PoolCapture` em `state/monitor.rs`, cliente `-C` do
`TerminalPool`; no Windows a captura avulsa do psmux em `state/capture.rs`), e a falha dele sai com o mesmo `problema=terminal_observacao_falhou` sobre o último
evento ([estado ao vivo no `Monitor`](#estado-ao-vivo-de-claude-com-terminal-no-monitor-do-rust)).
A ponte Python descrita abaixo (`terminal_observer` → `POST /__hangar_server/terminal`) ficou sem
consumidor: só o `StateMonitor` e o `PreviewBroker` de Claude a alugam, e eles só rodam no modo
`python`, em que a ponte está desligada; Pi, omp e Kimi nunca a usaram. A porta privada continua,
com o painel (`/__hangar_server/term`), o canal do estado, a lista e Git/arquivos. O texto abaixo
vale como história da ponte.

(04/10/2026, dono único, decisão 3 do dono.) Com a ponte ligada, o Rust é o único dono da
captura de quem tem lease: erro de transporte, resposta torta, quadro inválido, alvo do pane ou
vínculo que não se lê sobem como `ObservationFailed(<código>)`, nunca como `None`. O monitor de
estado repete o último evento com `problema="terminal_observacao_falhou"` e o código em
`problema_detalhe` (faixa na web e no app), dorme a rodada e pergunta ao Rust de novo; a prévia
mantém o texto que tinha. O erro ainda passa pelo `has-session`: sessão que sumiu vira `dead`, não
um aviso eterno. Sem evento anterior, o estado sai do plugin ou do marcador do hook, nunca de um
`idle` presumido. A pausa entre tentativas é só a do Rust (`terminal_control.rs`,
`record_failure`, até 60 s); o disjuntor por sessão do Python (3 falhas, pausa de 1 s a 30 s e
diários `fallback`/`paused`/`recovered`) saiu, porque com ele cada falha voltava a capturar pelo
Python e o cartão mostrava uma leitura que o Rust não confirmou. O diário grava
`terminal_observer.erro` no máximo uma vez por minuto por sessão e código (um Rust que alterna
sucesso e falha não enche o diário); o log do Rust diz "observação terminal
falhou". `None` (captura Python) fica só para dono fixo ou Rust ausente (modo `pending`/`python`):
ponte desligada, Windows, nome fora de `[A-Za-z0-9._-]{1,64}`, provider fora do Rust ou sessão ainda
sem vínculo. No `pending` (subida do Rust, ou os segundos entre uma queda e a volta dele) a ponte está
desligada e o Python atende Git/arquivos e a captura do painel: o Rust não está lá para atender, e
nenhuma posse de sessão passa por isso.

O texto abaixo é o da Parte 2C, quando o erro caía na captura Python; a regra acima o substitui.

### Parte 2C: observação terminal Rust com reserva Python

(03/10/2026, Parte 2C, ensaios isolados.) O `hangar-server` abre uma segunda porta em
`127.0.0.1:0`, no mesmo processo e sob a mesma parada do listener público. Isso cobre também
um bind público em IP LAN específico, que não aceita conexões destinadas a `127.0.0.1`.
A saúde anuncia `terminal_address`; o Supervisor só o usa depois de confirmar o protocolo e
conferir IP literal de loopback e porta válida. Endereço ausente/torto é falha de partida
(`hangar_server.reserva` `endereco_privado`): o Python assume a porta inteira, em vez de ligar o
Rust com as pontes desligadas (dono único, Task 5). A porta pública recusa o endpoint terminal e a privada só monta esse endpoint.

`POST /__hangar_server/terminal` confere origem TCP de loopback e segredo interno em tempo
constante antes de ler o corpo. Cabeçalho encaminhado externo, inclusive duplicado ou inválido,
recusa com 404; token do dono/convidado não serve. O corpo tem teto de 16 MiB e prazo de 6 s,
operações tipadas `acquire`, `capture`, `release`, sem comando livre. Corpo inválido
responde frase fixa com 400; falha do controle responde 503, nunca pane vazio com sucesso.
O pool mantém os limites da Parte 2C/Task 2 e a captura exata do alvo que `tmux._pane_target`
resolveu. `acquire` inicial confere o alvo; renovações não recapturam. O cliente anexa com
`ignore-size,no-output` e `-E`, sem grade auxiliar. Nunca `read-only`: no tmux 3.7b o `send-keys`
de fora é atribuído a esse cliente e recusado ("client is read-only"), e a digitação do Python
falhou no notebook do dono (04/10/2026, `envio.parcial` com 54 `send-keys` de retorno 1). Cada rodada confere a sessão/pane
e lê um único `capture-pane`; duas molduras identificam cada comando. Mudança de alvo continua
invalidando a leitura, e panes maiores não pagam um limite de células de outra grade.

A ponte Python usa um opener `urllib` somente HTTP, sem proxy/redirect, em thread dedicada,
corpo/UTF-8/JSON limitados, sem dependência
runtime de `httpx`. Endereço e segredo ficam em memória, fora do ambiente global, e somem
antes da nova geração do filho, na saída e no `stop`, inclusive sem processo guardado.
A configuração recebe geração própria. Cache, captura em voo e análise acompanham provider,
vínculo da conversa, época local, geração da ponte e início da leitura. `/clear` invalida tudo;
mesmo texto e mesmo nome não autorizam reaproveitar uma análise velha. O contexto do produtor
não vaza para quem consome eventos do monitor.

Claude mantém uma lease por monitor e uma por produtor de prévia; a prévia renova mesmo
quando recebe só sidecar. `None` no sidecar cai no pane; `""` publica vazio com markdown/full.
Análise Rust do pane só fornece spinner/texto no mesmo quadro, com markdown/full desligados.
O estado temporal, debounce e a precedência das perguntas/plugin/hooks permanecem no bloco
Python original, sobre o texto já capturado. Não existe outro HTTP para o cálculo puro, nem
coleta antecipada de fatos que esse estado não usa. O cálculo puro Rust permanece como
referência testada contra as fixtures Python, sem operação privada. Permissão, loop, shells,
dedupe, drain e SSE continuam no Python.

Ao anexar, o observador vira o cliente "atual" do tmux (comando sem `-c`, hooks) e manda foco ao
pane; isso é do `tmux -C` e fica. Por isso a saída avulsa de hook fora de `%begin/%end` é
ignorada pelo parser, a liberação fura a vaga cheia (senão o cliente segue
anexado até 90 s), e nome fora de `[A-Za-z0-9._-]{1,64}` não chama o Rust (04/10/2026, revisão
com sessões reais em `docs/migracao-rust/parte2b/revisao-real.md`).

Codex terminal não abre observador tmux sem consumidor de captura. Estado, pergunta, prévia
por push e app-server continuam nativos. Kimi/Pi/omp seguem o caminho anterior.
Windows usa captura/reducer Python, sem tentar controle tmux/psmux.

Prova isolada: listener público em `127.0.0.2`, privado em `127.0.0.1` com porta efêmera;
processador privado respondeu 200 e ambas as portas fecharam na parada. Executável fake provou
um PID compartilhado entre dois produtores, renovação sem recaptura e reap na última liberação.
A suíte focada cobre reserva, estado temporal Python, `/clear` em voo com vínculo/texto idênticos,
troca de geração, sidecar vazio, autenticação antes do corpo e eventos Codex durante HTTP lento.
O gerador das fixtures força a referência Python: não compara Rust contra Rust.

`RUST_SERVER_PROTOCOL` e `INTERNAL_PROTOCOL` ficam em 3 após retirar a operação privada `reduce`.
`side-events` permanece igual. Em 03/10/2026 a coordenação com `rust-parte2` combinou 3 nesta 2C
e 4 para o contrato posterior da Parte 2B; não reutilizar 3 para dois contratos diferentes.
Não houve reinício/instalação nem validação no app ou backend vivo. Windows não foi executado.
Uma rodada vermelha tentou leitura real `tmux capture-pane -p -t %8 -S -200` em alvo fictício e
recebeu `can't find pane: %8`; nenhuma conversa foi lida. A guarda dos novos testes passou a
bloquear `_run`/`RUN` antes de I/O e conferir no teardown se alguma chamada bloqueada foi engolida.

## Git da sessão segue a worktree onde o agente trabalha

**Regra:** a lista de sessões leva `git_cwd`, a raiz do repositório onde o agente trabalha quando
ele saiu do da pasta de abertura. Rotas `/git*`, `/branches` e `/checkout`, o resumo de git da
lista, o painel de git local do nativo e o rodapé do chat usam essa pasta; arquivos, uploads,
citações e execução continuam no `cwd`. No Claude, a pasta sai do `cwd` do transcript e das
chamadas recentes: `cd X`/`git -C X` e Edit/Write numa worktree levam a sessão para ela. Nada na
principal (`cd` ou edição) tira a sessão da worktree; ela volta à principal pelo `ExitWorktree`,
quando a worktree é apagada ou quando os sinais saem da janela lida. Chamadas anteriores à última
troca de `cwd` não contam.

**Sessão que nasceu na worktree fica nela:** quando o `cwd` de abertura já é uma worktree ligada
(opção "Nova worktree" da criação, que abre a sessão dentro dela, ou o agente aberto nela pelo
terminal), o `locate` não lê sinal nenhum do transcript, para Claude e Codex. A heurística só
existe para a worktree criada no meio da conversa.

**Por que a principal não conta (04/10/2026):** o agente numa worktree consulta a principal o
tempo todo (`cd <principal> && rg …`, anotações locais). Refazendo a regra comando a comando em
cinco transcripts reais, contar o `cd` para a principal trocava o rótulo de 7 a 13 vezes por
sessão, sempre principal ↔ worktree; sem ele, 1 a 2 trocas (a entrada na worktree).

**Por quê (04/10/2026, Claude Code 2.1.289):** numa worktree irmã (`../<repo>-<x>`) o Claude Code
devolve o shell à pasta de abertura a cada comando ("Shell cwd was reset"), e o `cwd` e o
`gitBranch` gravados no transcript nunca saem dela. Medido em oito transcripts reais: as sessões
que trabalhavam em worktrees irmãs gravavam a pasta de abertura e `main` em todas as linhas, e o
app mostrava `main` e o painel de git vazio.
Só o `EnterWorktree` muda o `cwd` gravado. O t3code não detecta a troca: a pasta da conversa é um
campo (`worktreePath`) que só muda quando o app cria a worktree ou o agente chama a ferramenta MCP
dele de passagem de worktree.

**Leitura do transcript:** de trás para frente, em blocos de 256 KB, até 20 caminhos ou 8 MB.
Imagem lida pela sessão entra em base64 e encheu sozinha os últimos 256 KB numa sessão real: sem
ler mais fundo, a sessão voltava a parecer na principal. Medido: 2 a 9 ms por transcript de 4 a
23 MB, sem cache.

**Limites conhecidos:** caminho em variável (`W=/x; cat > $W/a`) não é reconhecido; `cd` em
OUTRA worktree só para inspecionar leva a sessão para lá; sessão que sai da worktree para
trabalhar de verdade na principal (sem `ExitWorktree`) segue mostrando a worktree até ela ser
apagada ou os sinais saírem da janela. O Codex ainda lê só os últimos 256 KB e ainda conta o `cd`
para a principal.

**Contrato interno 14:** `/internal/workspace/context` passou a levar `session.git_cwd`, e o
`workspace_routes.rs` usa essa pasta só nas operações de git. Contexto sem o campo cai no `cwd`.

**Prova:** janela de teste do nativo atrás de um repassador que acrescentava o campo à lista do
backend instalado; rodapé, título, card e painel de git das três sessões em worktree passaram a
mostrar a worktree e a branch dela.

## Worktrees mescladas usam a origem e a base publicada

### Recuperação manual de worktrees residuais

(27/10/2026.) Pasta existente sem `.git`, ainda registrada na administração do repositório,
é um estado residual explícito. O PR #220 recuperou pasta ausente; o PR #262 manteve os resíduos
existentes protegidos como leitura incerta, sem um caminho manual de exclusão. Na reprodução,
o detalhe respondia 404 e a exclusão falhava antes de permitir o descarte informado. Em pasta
aninhada em outro checkout, ainda havia o risco de ler HEAD e arquivos do repositório pai.

O estado residual lê HEAD, branch e vínculo na administração do repositório principal. A tela
informa que todos os arquivos remanescentes serão perdidos, mostra a quantidade de entradas e
até 50 exemplos, incluindo fontes e ignorados, e conserva a branch. A confirmação é manual:
resíduo nunca comprova limpeza ou merge. Caminho não registrado, checkout principal, sessão
ou terminal em uso, lock do Git e vínculo administrativo alterado continuam recusados.

A remoção protege o registro contra prune com o lock da worktree, e uma trava do sistema
separa execução viva de retomada. O inventário e o vínculo são reconferidos depois da guarda
de sessões. A pasta sai primeiro; falha conserva o registro para outra tentativa, inclusive
quando a pasta já acabou de sair. Repetir um sucesso conhecido não tenta apagar outro caminho.

O `git worktree remove` não usa mais o prazo de 20 s das consultas: a operação destrutiva é
acompanhada até concluir, com proteção da árvore de processos. O worker HTTP não é cancelado
pela desconexão do cliente; uma interrupção do servidor admite recuperação residual. O teste
de prazo mantém um comando bloqueado por sinal além dos 20 s e então o libera. Isso corrige
o mecanismo capaz de produzir remoção parcial, sem afirmar que ele originou os resíduos
históricos, para os quais não há log dessa causa.

As provas usam Git e disco reais descartáveis, chamadas HTTP ao servidor de teste e os
componentes dos três clientes. Cobrem confirmação, preservação da branch, retomada, reentrada,
locks, sessões e revalidação. Nenhuma prova apaga uma pasta residual do ambiente em uso.

### Diretórios ignorados e submódulos na confirmação

**Caches Rust grandes (17/11/2026):** a impressão dos arquivos não percorre `target` ignorado
pelo Git, assim como já não percorria dependências instaladas. Uma pasta `target` com identidade
Git própria ou sem regra de exclusão continua lida. A confirmação dos arquivos perdidos e as
guardas de sessão, branch e alterações locais continuam valendo. Uma worktree com mais de
100 mil artefatos atingia o limite da leitura e recusava até a remoção manual com confirmação;
a regressão cria esse cache e chama a remoção pública, com Git e disco descartáveis.

**Regra:** a lista do que será perdido inclui os diretórios ignorados inteiros e cada
submódulo inicializado (`<caminho>/`); a confirmação existente autoriza o descarte deles.

**Por quê (28/10/2026):** `ls-files --others --ignored --directory` devolve diretórios com
`/` no fim, e o inventário descartava essas linhas. Uma worktree limpa com submódulo
inicializado parecia não perder nada: o cliente enviava `confirm=false`, e o Git recusava a
remoção do submódulo com 500. Com `confirm=true`, o `--force` apagava o conteúdo do
submódulo sem mostrá-lo antes. Os testes HTTP usam Git e disco descartáveis: um com submódulo
e pastas ignoradas, outro só com o submódulo inicializado. Nos dois, o detalhe lista o que
some, a tentativa sem confirmação recusa com 409 e conserva os arquivos, e a confirmação
conclui preservando a branch. No nativo, resposta de falha conserva o motivo do servidor;
resultado incerto orienta reconferir a lista de worktrees antes de repetir.

### Base publicada e elegibilidade

**Regra:** `branch.<branch>.hangar-base` tem prioridade. Sem ela, a base vem da referência
nomeada de criação no reflog; `HEAD`, hashes e o upstream da própria branch não informam o
destino. Sem origem recuperável, permanece o fallback para a branch do checkout principal.
A base local usa seu upstream remoto ou, sem upstream, o único remoto correspondente. Mais
de um candidato não autoriza escolher; referência ausente ou falha de leitura degrada a
situação e impede classificá-la como mesclada. A abreviação da base não pode trocar a
referência por uma tag ou branch homônima.

**Por quê (05/10/2026):** a lista mostrava seis worktrees em andamento. Cinco já tinham PR
mesclado e HEAD ancestral da base remota: uma na `main`, quatro na branch do servidor. A
comparação usava `main` local para todas; ela estava atrasada, e `fetch --all --prune` não a
avança. O pull resolveu apenas o caso da `main`. O reflog das seis branches guardava a origem
remota correta, permitindo resolver o destino sem consulta a um provedor de PRs.

**Exclusão conservadora:** ancestralidade com pontas distintas comprova a integração.
Sem ela, um PR mesclado só confirma o mesmo SHA da ponta, com origem, destino e identidade
dos repositórios conferidos. Apagar o upstream não comprova merge. Pontas iguais sem essa
prova continuam protegidas, pois também representam uma worktree recém-criada. Commit
posterior ao merge volta a impedir a classificação de mesclada. Falha na consulta do PR
mantém a classificação Git local e informa que a conferência externa não foi concluída.

**Ampliação (16/10/2026):** a prova externa cobre squash e rebase que não conservam
ancestralidade. Os cenários usam Git real descartável e respostas controladas somente na
fronteira de hospedagem, incluindo SHA, destino e repositório incompatíveis, branch reutilizada
e commit posterior ao merge. A descoberta também consulta as raízes autorizadas, com limites
e cache, para não depender apenas de conversas dos últimos 30 dias; varredura parcial leva
aviso. A limpeza automática é opcional, conserva branches e conversas e reconfere identidade,
uso e arquivos antes de remover. Leitura incerta conserva a worktree.

**Descoberta e limpeza (25/10/2026):** a busca conta pastas, visita em largura e continua
procurando repositórios aninhados, inclusive com nome de artefato. Um diretório com 20.001
arquivos de build esgotava o limite de entradas e marcava todos os repositórios como parciais;
a reprodução agora termina sem aviso e encontra o repositório aninhado. O prazo de busca e
o teto de pastas continuam limitados. Uma raiz ausente ainda produz o aviso global, mas não
impede limpar uma worktree conhecida: a política e a remoção reconferem os fatos individuais,
inclusive arquivos, locks, identidade Git e sessões/terminais. Pasta existente sem `.git`
continua protegida como leitura incerta; registro Git residual não autoriza descartar fontes.

No nativo, “Apagar todas” usa o conjunto de máquinas do contador, independentemente da busca
de texto da lista. A confirmação congela os itens, mostra origem, quantidade e espaço; cada
pedido usa o repositório e a conexão da sua origem. O progresso e as falhas por item usam a
mesma fila em segundo plano das exclusões individuais, sem interromper os demais itens.
O pedido global leva `ready_only`: confirmar arquivos ignorados não autoriza apagar alterações
não commitadas que apareçam enquanto o item espera. A rota e a admissão final exigem que ele
continue limpo, mesmo com confirmação de descarte dos ignorados.

**Prova:** consulta das worktrees reais com o Python corrigido e o contrato Rust compilado:
os dois reconheceram as cinco mescladas e mantiveram a sexta em andamento, contra suas bases
remotas. A consulta Python ficou próxima de 0,66 s, ante 0,68 s antes da mudança. Casos de
regressão escritos para prioridade de base explícita, reflog expirado, troca da branch
principal, base remota ausente, commit posterior, remoto com outro nome, remotos ambíguos,
upstream preferido, tag homônima e falha de leitura. Lista e detalhe do nativo conferidos numa
janela isolada atrás de repassador somente leitura: as cinco aparecem mescladas e a sexta em
andamento. A proteção de arquivos ignorados permanece independente da detecção de merge.
Os 33 casos novos passaram no Linux e no Windows. O pytest completo do Linux teve 8.125
aprovados, 66 ignorados e duas falhas de ambiente: autenticação herdada no teste de conta virgem
e falta de espaço nos temporários; ambos passaram na repetição com isolamento. A suíte Rust
teve duas falhas locais também reproduzidas na base pura (janela tmux fixada em zero e corrida
nas vagas de escrita). No Windows, os três arquivos focados tiveram 92 aprovados e 11 falhas;
as mesmas 11 se reproduziram na base pura, incluindo diferenças nos campos `sessions` e
`closed` anteriores à correção.

### Worktree sem branch e busca de repositórios até o fim (27/11/2026)

Worktree aberta direto na base do remoto (`worktree add --detach … origin/develop`), usada para
correção que vai direto na develop, não tinha base: a base saía da branch, e sem branch o status
vinha com `base: null`. A limpeza automática a descartava antes de qualquer regra (mesclada,
sem alterações, parada), e a tela mostrava "Sem branch" para sempre. Em 27/11/2026 havia quatro
assim num repositório, todas com os commits já na `origin/develop`. Agora a base dela é a
branch principal do remoto (`refs/remotes/origin/HEAD`; sem `origin`, a do único remoto que
tem HEAD). Não é a branch do checkout principal, que costuma estar numa branch de trabalho.
Sem HEAD de remoto, com `origin` sem HEAD, ou sem `origin` e com mais de um remoto publicando
HEAD, continua sem base. Worktree sem branch com commit fora da base nunca entra na limpeza
automática: só ela alcança esse commit. A prova por PR fica
de fora: ela precisa do nome da branch.

A busca de repositórios percorria as raízes numa linha só, com teto de 20 mil pastas e 2 s. As
raízes desta máquina somam cerca de 244 mil pastas (uma pasta de dados tem 108 mil), e o aviso
"A busca não terminou" aparecia sempre. Respeitar o `.gitignore`, como o `fd`, foi medido e
descartado: perdia 120 dos 239 repositórios, porque um repositório guarda-chuva ignora os clones
que tem dentro. A busca agora roda no pool do `rayon`, lê o `.git` na listagem da própria pasta
(sem stat extra por pasta), faz uma varredura por lista de raízes (quem chega durante ela espera o
resultado, outra lista não espera) e tem teto de 1 milhão de pastas e 5 s. Cada raiz configurada,
inclusive a pasta das worktrees dentro de outra raiz, parte já no começo, e a raiz de fora não a
lê de novo. No Windows a pasta do OneDrive que ainda está só na nuvem fica de fora (listá-la
busca o conteúdo pela rede); a já baixada é percorrida. Medido nas mesmas raízes, em release: antes, 0,16 a 0,54 s com 232 repositórios e
busca incompleta; agora, 0,2 a 0,26 s com cache de disco quente e 1,2 s na primeira leitura, os
mesmos 232, completa.

## Passagem ao Rust no boot com a fila Python ocupada

(05/10/2026, DELPHI-02.) Nos dois reinícios do dia, a sessão terminal abriu no Python e
`runtime.reopen_failed` saiu só com `RuntimeError`; a próxima ação a levou ao Rust. Reproduzido
em teste: a leitura da fila do SSE entra no `queue_gate` (`slot.active`), delega pelo `op` e espera
o modo sair de `pending`; o `_enter_rust` só termina depois de passar a sessão, e o
`_open_slot_in_rust` recusava na hora com "fila da sessão em uso no Python". Agora a fila síncrona
de sessão Claude espera o modo ANTES do portão (`settle_before_queue`), e a passagem espera até
5 s o `active` zerar; dentro da barreira de lifecycle (renomear, fechar) a fila não espera o modo,
porque quem o fecha espera a mesma barreira. O diário de falha do runtime leva `raise_site`
(`arquivo:linha função` do `raise`): sem isso só o tipo chegava. A mensagem do Python continua
fora, porque algumas carregam saída do modelo; o ponto do `raise` já diz qual frase foi. O campo
não se chama `origem` porque o `diag.registrar` grava o dele por cima.


## Escritas do Claude no hangar-server

(07/10/2026, parte 5-0, branch `hangar-server-parte5-claude`, contrato 37.) As rotas de
escrita do dono em sessão Claude (`/input`, `/steer`, `/interrupt`, `/keys`, `/select`,
`/select/submit`, `/answer` e o descarte da fila) passam a ser atendidas
pelo Rust, com e sem terminal. Decisões:

- **Porta de entrada por sessão, fechada pelo Python.** O Rust deixa uma escrita entrar só com a
  porta aberta; o Python a fecha antes de todo `slot.frozen=True` (relançar, trocar de conta,
  transferir, renomear) e reabre depois. Fechar espera as escritas em curso por até 60 s e, se
  não esvaziar, responde `ingress_busy` e reabre. A mensagem `ingress` vai direto pelo transporte,
  nunca por `coordinator.op`: `op` passa pelo `freeze` e travaria dentro do próprio `freeze`.
- **Porta retida pela troca de conversa recusa na hora.** A troca pode parar numa fase não
  terminal (`RESTORE_FAILED`) e reter a porta indefinidamente; esperar os 30 s da rota antes do
  409 `session_transfer_busy` seria pior que o `_transfer_guard` antigo, que recusava na hora. O
  fechamento da troca leva `held: true` (e a reabertura dela também); o congelamento curto segue
  sem `held` e a escrita espera reabrir.
- **Nenhum repasse ao Python com o passe de entrada na mão.** O `/clear` do Python fecha a porta e
  esperaria o passe da própria rota (30 s de travada em todo `/clear`). A decisão de repassar vem
  antes do `enter` ou o passe é solto antes.
- **Quem o Rust atende vem de `owns` na saúde.** Sessão sem terminal "nasce no Rust"
  (`_born_in_rust`); `owns` ausente ou inválido é falha de partida, não "nada é do Rust". O campo
  saiu da saúde depois do Python, que era o único leitor.
- **Pergunta respondida pelo chat não empresta mais o teclado ao Python.** O Rust escreve a
  resposta no pane; o texto do "conversar" que não se confirma responde 502 `erro_envio_falhou`
  ("a pergunta foi fechada… confira na sessão"), não 409: o app trata 409 como "nada digitado" e
  abre o espelho do terminal numa falha onde não precisava, e reenviar duplicaria. Nos erros do
  `/select`, o Rust é a referência (`unknown` não é "não convergiu"), e o Python foi alinhado a
  ele; só `no_pending_permission` vira "nenhum pedido pendente", o resto segue 503 com o motivo.
- **Preparo do prompt, linha de status e catálogo de skills rodam no Rust.** Falha da linha de
  status continua cosmética (não derruba a sessão); a cota vem do módulo de contas do Rust.

**Perda conhecida.** Com o Python na frente, um envio que ficou sem resposta porque o Rust caiu
era repetido com o mesmo `operation_id` no Rust novo (`_repeat_after_crash`,
`runtime_coordinator.py:1333`) e o app via "incerto". Com a rota no Rust, o app vê a conexão
cortada e um reenvio dele leva id novo: depois de uma queda no meio do envio, a mensagem pode
duplicar. É raro e aceito; o app não manda id do cliente para deduplicar.

**Fora da cobertura da porta.** Envios que nascem no Python (broadcast, grupo, par, MCP) seguem
por `_send_one` e ficam protegidos só pelo `freeze`, não pela porta. Seguem assim até a parte 6.

**Atualização de 11/10/2026 (contrato 52).** Duas exceções acima deixaram de existir: o `/clear`
com terminal é conduzido pelo ator Rust (barreira, vigia da conversa nova e `reconcile_claude`),
sem repasse; e o Codex, com e sem terminal, entrou na mesma tabela (`session_write/table.rs`). As
respostas de pergunta que chegam pelo convidado e pelo Connect vão ao Rust pela ponte privada.
Ver [fronteira](#perguntas-permissões-e-ciclo-de-vida-no-rust-fronteira-com-o-python).

Roteiro de medição (sem números ainda, vêm do uso real):
[medicao-5-0.md](../migracao-rust/parte5-claude/medicao-5-0.md).

**Painel da fila na sessão sem terminal doente (14/12/2026).** Um Codex sem terminal preso no laço de
reabertura (corrigido no PR #985) ficou 8 h com "como estamos aqui?" na fila: o X do painel e o
Descartar respondiam 503 `runtime_unhealthy`, e cada tentativa pedia outra reabertura. A fila é do
ator (`runtime/actor.rs`, `Message::Queue`), que a atende com o cano caído; tirar, editar e mover
passam a ir ao ator. Entrega (`/input`, `/steer`) e o resto continuam 503.

## Grupos: o Rust grava

(08/10/2026, parte 6 entrega 1a, branch `hangar-server-parte6-grupos`; contrato interno 40.) No
modo `rust`/`pending` o `hangar-server` é o único que grava `.hangar-pair`: sidecars, fusão e
arquivo de contrato (`groups/service.rs`, `groups/store.rs`) e a varredura de membro morto
(`groups/sweep.rs`). `/pair`, `DELETE /pair`, `/group-message`, `/pair/contract`, `/pair-remote`
e `/unpair-remote` do dono são atendidas no Rust; o Python lê os arquivos e, para gravar, pede à
ponte privada `/__hangar_server/groups` (`backend/app/groups_bridge.py`). No modo `python` tudo
segue como antes. Desenho: [desenho.md](../migracao-rust/parte6-grupos/desenho.md).

- **Um escritor só.** O `pair._LOCK` só protege o Python; com o Rust gravando também, os dois
  locks não se enxergam. As escritas do `pair.py` (`PairLink.set/clear`, `_merge_contract`,
  `_arquivar_contratos`) recusam nesses modos com `GroupsOwnedByRust`: um chamador esquecido vira
  503 `erro_grupo_indisponivel`, nunca escrita calada.
- **Janela de dois escritores na subida.** A primeira versão só passava os grupos ao Rust na
  primeira saúde com `groups: true`; entre o `pending` e essa saúde o Rust já atendia `/pair` e
  varria enquanto o Python ainda gravava. `groups_bridge._capable` nasce `True`: com o Rust
  esperado, os grupos são dele desde o início, e só a saúde com `groups: false` os devolve ao
  Python (desistir do Rust já leva o modo a `python`). No `pending` quem chama a ponte espera e
  falha com `groups_runtime_starting`.
- **Sem laço Python → Rust → Python.** No modo Rust o Python sempre pede à ponte; o pedido que
  chega por ela leva a marca `Bridged`, e onde o Rust repassaria ao Python (corpo que ele não
  aceita) responde 500 `erro_grupo_indisponivel` com `groups_bridge_relay`. Convidado é recusado
  pelo Python antes do handler e nunca vira pedido do dono na ponte.
- **Varredura no Rust, morte por tempo.** A cada 2 s; sem sidecar nenhum não pergunta a lista.
  Nome ausente da lista viva por 5 s sai do grupo: `kill` e `rename` deixam o nome ausente por um
  instante, e só o tempo separa isso de morte. Lista com erro, vazia ou sem nenhuma resposta dos
  fatos (`list_facts_unknown`: sessão em transferência ou de `orq` só aparece por eles) não varre;
  o diário ganha `rust.groups_sweep_failed` uma vez por sequência e `rust.groups_sweep_recovered`
  na volta. O stem saneado do sidecar e o nome cru da lista contam como a mesma sessão.
- **Falha não vira sucesso.** Volta atrás de um join que falha no disco responde o 500 do Python
  (`rust.groups_restore_failed` no diário), nunca "pareamento desfeito". Promoção de grupo `orq`
  sem resposta do Python (prazo, 5xx, rota ausente) é 503 `erro_grupo_indisponivel` com o código,
  não 409 "o arquivo mudou"; o diário guarda `rust.groups_orq_promote_uncertain` com o gid, porque
  o Python pode ter promovido antes de falhar.
- **Contrato interno 40** (`RUST_SERVER_PROTOCOL` e `INTERNAL_PROTOCOL`; o 39 é o da 5B, juntada
  antes): a saúde ganhou `groups`, e o filho recebe `HANGAR_SERVER_ID`, `HANGAR_PEERS_FILE` e
  `HANGAR_PAIR_ARCHIVE`.
- **Saída do Python (20/10/2026, branch `feat/groups-across-machines`).** As escritas do
  `pair.py`, o `GroupsOwnedByRust`, o `pair_texto.py` e o `pair_hook.py` saíram (o mecanismo de
  dois escritores foi para o [superado](superado.md#escritas-de-grupo-no-python-ao-lado-do-rust));
  os três primeiros itens acima descrevem essa fase.
  O `pair.py` só lê o arquivo de grupo para a lista do modo `python`, o convidado, o `orq` e o
  bastão; o instalador do hook escreve o comando `hangar-server pair-context`. No modo `python`
  operação de grupo responde 503 `groups_need_rust_server`, sem código antigo de reserva; fechar
  sessão em grupo nesse modo ainda fecha, com o mesmo código como aviso e `grupos.saida_sem_rust`
  no diário, e renomear sessão em grupo é recusado. Pedido de grupo pela 8768 com o Rust
  reiniciando é erro na hora (503 `groups_bridge_off`), sem segurar o pedido no Python.
  O `orq` manda junto o que o Rust precisa (`orq/grupo`, `group.leave`), sem a volta
  Python → Rust → Python. Os casos em que o Rust já diferia do Python ficaram como no Rust: corpo
  ilegível é 422 `erro_corpo_invalido`; contrato do grupo que perde a fusão com UTF-8 inválido vai
  ao diário e a entrada segue; renomear que falha no meio é desfeito; falha ao dissolver um `orq`
  sozinho é registrada e a varredura segue.

## Grupo entre máquinas do dono: uma dona, um `gid` e fila em disco (20/10/2026)

(Branch `feat/groups-across-machines`, plano `docs/migracao-rust/parte6-grupos/plano-federacao.md`.)
Antes, parear com `servidor::sessao` fazia um par 1:1 que não crescia, e `--group` era só local
([superado](superado.md#par-entre-máquinas-só-11)). Agora um grupo junta N sessões em M máquinas do
`peers.json` do dono.

- **Uma dona por grupo.** Membro = (máquina, nome); a dona é a máquina que criou o grupo e só ela
  grava o registro (`.hangar-pair/groups/<gid>.json`: versão, tarefa, membros). As outras guardam
  só os sidecars dos seus membros, com `fed: {owner, local, version}`. Por isso `a` em casa e `a`
  em lab são dois membros, e o mesmo `gid` vale em todas. Fusão de grupos de donas diferentes é
  409 `erro_grupo_fusao_entre_donos`: juntar dois registros exigiria as duas donas concordarem.
- **Membro de fora (sessão de outra pessoa) não entra no registro.** O token do par vale numa
  máquina só: as outras gravariam um endereço que não alcançam nem desfazem. O registro leva só a
  lista informativa `outside`; o acesso dele continua só nas sessões da máquina do par. Aviso de
  grupo chega a ele uma vez, com o mesmo `notice` gerado na dona, e o dele sobe à dona como
  `[de fora: alias::x via <máquina>]` sem voltar a sair a outro par de fora. Prova:
  `outside_member_access_stays_on_its_machine`, `notice_reaches_outside_once`.
- **Fila em disco antes da rede.** `groups/outbox.json`, só do Rust: o item vai ao disco no mesmo
  passo do registro, sob o lock do grupo e sem rede; um trabalhador por máquina de destino, em
  ordem, que só existe com item. Espera 2 s, 5 s, 30 s, 1, 2, 4, 5, 10 e 30 min (a escada de
  "servidor que não responde"). Tenta de novo só em rede, 503 `groups_need_rust_server` (máquina
  em modo `python` volta), 409 `busy`, 429, 401, 408 e máquina fora do `peers.json` (com
  `grupos.peer_desconhecido` no diário); outro 4xx com código é recusa e sai da fila. Versão antiga
  só por sinal específico (404 sem `code` em `/api/groups/*`, ou `protocol` ausente na resposta):
  404 com código nunca vira versão antiga.
- **Prazos encaixados.** A dona espera cada máquina 12 s na entrada e 5 s no aviso (cada máquina
  espera as sessões dela 3/5 disso); quem pediu à dona espera 20 s. Com o prazo de dentro maior,
  quem pediu desistia antes e relatava o contrário do que a dona tinha feito.
- **Entrada parcial é dita, não escondida.** Quem não
  confirma sai do registro e a resposta leva `erro_grupo_membro_nao_confirmado`; nenhum confirmado
  é 502 e o grupo volta ao que era. Envio atrasado, repetido ou fora de ordem não cria sidecar
  fora do `joining` nem traz de volta quem saiu. Prova: `join_partial_when_one_server_is_down`,
  `push_never_creates_sidecar_outside_joining`, `late_push_does_not_resurrect_pending_leave`.
- **Sair nunca depende da dona.** O sidecar sai na hora e o `Leave` (ou `Rename`) espera na fila.
  Com um só membro próprio sobrando no registro o grupo dissolve e a máquina que ficou mantém um
  grupo local com o mesmo `gid`. Limite aceito: dona sem membro próprio continua dona enquanto
  houver membros em duas máquinas.
- **Aviso de grupo passa pela dona e não espera ninguém.** A dona aplica o limite de 5 por minuto
  por `gid` (limite aceito: aviso vindo de fora conta) e entrega; máquina que não respondeu volta em
  `pulados`. Dona fora: os membros daqui recebem e a resposta avisa `erro_grupo_dono_indisponivel`.
- **Contrato só na dona.** `GET|PUT /api/sessions/{nome}/pair/contract` vale em grupo desta máquina
  e entre máquinas; de outra máquina repassa à dona. O `GET` traz `content`, `mtime` e `owner`
  (`path` só na dona). `mtime` é texto com nanossegundos;
  `PUT` com `mtime` diferente é 409 `erro_contrato_mudou`, e com `mtime` nulo só cria. Dona fora =
  503, sem réplica. CLI: `hangar-send --contrato
  [--gravar <arquivo> --mtime <valor>]`; MCP: tool `contract`.
- **Par 1:1 antigo vira grupo sozinho.** Dona = a máquina de menor `server_id` (ordem de bytes) e
  `gid` derivado do par ordenado `srvA::a`/`srvB::b`: os dois lados chegam ao mesmo grupo sem
  conversar. Máquina ainda antiga segue no 1:1 (`legacy.rs`) até atualizar. Prova:
  `both_sides_convert_to_the_same_group`.
- **Identidade conferida antes de gravar.** Chave do `peers.json` diferente do `server_id` que a
  outra máquina responde é recusada citando os dois (`key_mismatch_is_refused_before_any_write`);
  `CP_SERVER_ID` trocado com grupo entre máquinas vivo é recusado na subida
  (`erro_grupo_identificador_trocado`), porque as outras guardam o nome velho.
- **Limites registrados.** Só o Claude reinjeta o protocolo depois de `/clear` ou compactação
  (Codex, Pi, omp e Kimi perdem). A sugestão de tarefa do grupo (`/api/pair/task-suggestion`,
  Python) só lê conversas desta máquina.

## Organização opcional do ditado no Rust

Decisão e prova da issue 146 (10/10/2026): organização nasce em `none`, inclusive quando já há
credenciais antigas de LLM. `harness` usa a conta da conversa de destino, com modelo de organização
separado para Claude e Codex; `external_api` usa somente endpoint, chave e modelo próprios.
Transcrição, narração e organização continuam capacidades separadas.

O organizador, os prompts e as travas de conteúdo moram em `crates/hangar-server/src/dictation/`, e os
produtores de catálogo Claude/Codex em `crates/hangar-accounts-service/src/dictation/`. A porta privada recebe JSON autenticado, com limite de corpo;
o protocolo interno passou a 52 nos dois lados. Python conserva autenticação, upload, configuração
e transporte. Saíram o motor de ditado de `narrar.py` e a reserva `_via_claude`, inclusive do cliente
externo compartilhado; narração, sugestão e tradução continuam usando esse cliente sem reserva.
O parser/cache da TUI existente é outro consumidor e não organiza ditado.

O nativo guarda modo, estilo, modelo, conta e geração antes da gravação. Revisão reaproveita o cru
sem repetir STT; conta ou conversa recriada é recusada. Falha de organização conserva o texto exato
obtido no STT e devolve aviso com código. A autenticação da conta fica protegida pela trava
compartilhada até terminar a árvore auxiliar, inclusive no cancelamento. None não consulta catálogo,
LLM nem histórico. Um modelo não escolhido no snapshot não passa a herdar uma escolha posterior.

`dictation_include_recent_messages` nasce `false`. Quando ligado, o Rust lê o transcript estruturado
da conversa de destino, seleciona as três últimas mensagens de usuário/assistente e limita cada uma
a 2.000 caracteres Unicode. Ferramentas e pensamento ficam fora. O prompt cita esses dados somente
como referência de grafia, sem seguir instruções nem completar a fala. A primeira organização
devolve a referência congelada; as revisões reutilizam esse snapshot e as travas de honestidade.

Provas: testes de configuração antiga, identidade, geração, conta, catálogo, travas, falhas e
cancelamento; janela isolada do nativo com seleção dos modos, opção de referência salva, pedido com
destino/geração e recuperação pela versão Cru. Fala sintética em português passou pelo whisper.cpp
instalado: None preservou exatamente o STT sem chamada de organização; API externa fez somente as
três chamadas solicitadas. A resposta da API nessa prova era sintética; os casos de transformação
e rejeição foram conferidos pelo corpus portado e pelos testes do motor Rust.

O isolamento dos CLIs foi conferido no pedido HTTP emitido pelos executáveis reais, usando o
construtor Rust e um provedor local, conforme [a prova dos harnesses](harnesses.md#organização-mínima-do-ditado).
Claude preserva a autenticação original da conta, inclusive assinatura OAuth; não abre login nem usa outra conta.
O SDK acrescenta contexto interno de ambiente e identificação da conta, descrito na prova dos
harnesses; não confundir esse overhead com histórico ou instruções do projeto.

## Contexto e fetch de worktrees sem Python (05/11/2026)

O contexto que a lista, o detalhe, a criação e as guardas de exclusão usam é produzido em
`crates/hangar-server/src/worktree_context.rs`, sem a chamada `/internal/worktrees/context`.
A ponte antiga fazia o Rust pedir ao Python as sessões, e o `registry.list()` perguntava ao
Rust novamente. A descoberta local mantém as linhas de orquestração; as raízes vêm da
configuração efetiva, e contas e conversas são lidas das mesmas fontes. O contexto não usa
somente a última lista SSE para autorizar remoção.

A projeção de atividade conserva o contrato antigo, separado da política do Arquivo público:
sem deduplicar SID entre pastas nem excluir conversas internas. Considera `CP_PROJECTS_DIR`,
aliases de contas aceitos pelo leitor anterior, o perfil omp do servidor, cabeçalhos com bytes
inválidos substituídos e a data do destino de links de transcript. Não desce por links de
diretórios Codex. O corte de 30 dias só filtra as pastas candidatas; a atividade continua
completa. Reserva recente sem usuário não é conversa. As guardas existentes reconferem
sessões e terminais; a limpeza automática também reconfere atividade antes de excluir.

`POST /api/worktrees/fetch` é atendido por `worktree_fetch.rs`, com o mesmo corpo tipado,
validação de raízes, `fetch --all --prune`, prazo de 120 s, sanitização e erros anteriores.
O lote não espera no semáforo das quatro escritas Git: o desktop dispara repositórios em
paralelo e espera até 150 s por pedido. O tamanho declarado excessivo é recusado antes da
autenticação, sem consumir tentativas do dono.
Uma diferença foi aceita explicitamente: usa o executor Rust sem pergunta de login no
terminal, conservando as credenciais e auxiliares já configurados. Não utiliza o cano de
supervisão como entrada do Git. Método incorreto, redirecionamento e CORS são resolvidos
no Rust antes de depender de um handler que já não existe no Python.

Nas portas Python fica somente o repasse autenticado já instalado. O fetch não cai no motor
legado: sem Rust responde `worktrees_need_rust_server`. Sua resposta não tem o corte de 8 MiB
da ponte de contas, e a ponte não declara JSON quando o cliente omite `Content-Type`,
conservando a validação 422. Essa opção é usada somente no fetch; as demais rotas mantêm o
padrão anterior. Os dois handlers antigos e os testes exclusivos do contexto Python saíram.
O protocolo interno passa a 101 nos dois lados.

Os helpers `list_folders` e `_worktree_inputs` continuam somente para a lista legada no modo
`python`; `_contas`, `_head_info` e o redirecionamento também têm consumidores no bastão e nas
conversas. Não se remove um helper compartilhado para simular que uma responsabilidade saiu.
`/internal/workspace/context` não pertence a este recorte.

A referência anterior foi executada sobre fontes reais de todos os provedores, em Linux e
Windows, com seis contextos e casos de fetch em repositórios Git locais descartáveis. Cada
comparação restaura o estado inicial. Os esperados permanentes e as proteções estão em
`worktree_context_tests.rs`, `worktree_fetch_tests.rs`, `tests/it/worktree_routes.rs` e
`tests/worktree_fetch_process.rs`. A primeira prova sem Python e os casos da revisão foram
observados falhando antes das correções. Resultados de uso real e medições ficam registrados
com a execução; não se presume ganho de tempo ou memória pela linguagem.

## Migrar é migrar o caminho inteiro

Medido em 11/10/2026. Contas e cotas passaram ao Rust em 08/10 (`279b303db`), mas a linha de status
das sessões Claude continuou pedindo a cota ao Python: o ator do Rust chama `GET /internal/quota`,
o Python (`runtime_policy.quota_windows`, num `to_thread` do pool padrão) pergunta ao módulo de
contas do Rust (`account_bridge.request_quotas`), e esse chama de volta o Python em
`POST /internal/accounts/quotas`, também no pool padrão. Na subida todas as sessões pedem cota
juntas, as 16 threads ficam presas esperando a si mesmas, o Rust desiste em 10 s e repete, e tudo
que usa o pool (fatos da lista, política do runtime, dados da sessão) trava junto: sessões somem
do celular e o `hangar-send` responde "backend inacessível". O `loop_monitor` não via, porque só
contava threads `asyncio_N` e o uvloop nomeia `ThreadPoolExecutor-N_M` (mostrava `ocupadas=0`).

- **Remédio imediato** (`c8e4bef1e`, PR #148): `/internal/accounts/quotas` roda num pool próprio
  (`quota-facts`, 4) e o monitor reconhece as threads do uvloop.
- **Remédio de fundo** (protocolo 54): o ator lê a cota em `AccountService::claude_windows`
  (cache em disco das contas, e a API da Anthropic quando vencido) e o `/internal/quota` saiu do
  Python. Token vencido nesse caminho não renova: a linha sai sem janelas até o ciclo de
  renovação de fundo trocá-lo, porque a renovação ainda abre a janela de login pelo Python.
- **Regra:** ao migrar uma responsabilidade, a mesma tarefa procura e apaga os chamadores que
  sobraram nos dois lados. Uma ponte que vai e volta entre os processos no mesmo pedido é bug de
  desenho, não detalhe de desempenho.

**Credenciais e cotas das outras fontes (13/10/2026, protocolo 58).** O `GET /api/credenciais`
(chamado pelo app nativo a cada 300 s) ia ao Python, que perguntava ao Rust login, autenticação Codex
e cota; dentro da cota o Rust voltava ao Python para listar e ler as fontes Kimi, CommandCode e
OpenCode (`quota_facts`, pool `quota-facts`). Medido em 13/10 (versão `25e3cd44`): na DELPHI-02 e
no notebook-lhais, ~2 s cravados na cota e ~5 s na lista a cada 10 min, com picos de 20–45 s; em
12/10 o `pool.espera` mostrou 7 threads presas e um `POST /input` esperou 67 s. Agora a lista
(caminho exato; as escritas seguem no Python) e as fontes e leitores dessas cotas moram no Rust
(`accounts/credentials.rs`, `accounts/quotas/other.rs`), conferidos contra goldens gerados pelo
Python. Regras como ficaram, cada uma conferida por teste:

- **Espera por recusa.** Só conexão recusada (motor em `127.0.0.1:8317` sem ninguém escutando
  custava 2 s por ciclo no Windows) sobe a escada: 10 min, depois 30 min, depois 1 h. Sem rota,
  DNS e prazo de conexão não sobem: a Wi-Fi ou a VPN que cai não deixa as fontes da nuvem 1 h
  apagadas. Qualquer resposta HTTP, `base_url` nova ou chave/cookie trocados zeram a escada (a
  troca de credencial apaga também a espera do 429). O botão atualizar fura a espera por recusa,
  não a do 429. Contador editado à mão no `cotas-cache.json` não passa do último degrau.
- **Prazo de quem responde ao cliente.** `GET /api/credenciais`, `/api/cotas` e
  `/api/cotas/sugestao` esperam a leitura de rede por até 6 s (o cliente desiste em 8 s); passou
  disso, respondem com o cache e a leitura segue gravando para a próxima (`quota_deadline` no
  diário). Pedido sem `forcar` que encontra outra leitura em voo responde do cache na hora, sem
  entrar na fila; o forçado espera a vez. A rota privada `/internal/accounts/quotas` segue sem
  prazo.
- **Resposta.** Corpo acima de 1 MiB (com ou sem `Content-Length`) vira `resposta-grande`. Janela
  com número não finito (NaN/inf) some; sem janela válida, `formato-desconhecido`. O cliente das
  fontes não segue redirecionamento (a chave não sai do endereço cadastrado: `http-3xx`), nunca
  registra valor de chave ou cookie e se apresenta ao Kimi como `User-Agent: hangar`. `resetTime`
  só com hora local (sem fuso) dentro da troca do horário de verão pode diferir 1 h do Python, e a
  hora que não existe sai sem reset; o Kimi manda `Z`, então fica como limite.
- **O que a tela vê.** Falha nova depois de leitura boa mantém os números antigos com o `motivo`
  da falha, e web, nativo e celular dizem "não atualizou: <causa>"; `sessao-viva` (conta ocupada
  por login, renovação ou redefinição) não é falha e não ganha aviso, e 2xx com corpo inútil conta
  como formato desconhecido. Login que não deu para ler leva a causa na linha (`prazo`,
  `leitura-falhou`, `formato-desconhecido`, `cli-ausente`), mostrada nas três telas; o
  `cli-indisponivel` do Claude também sai com a conta ocupada por um login, então a tela diz só
  "Login não conferido". Conta Codex ocupada por um login em curso fica sem motivo e fora do
  diário. Status de login desconhecido sai `indisponivel`, nunca "desconectado".
- **Parte com problema sai sozinha.** Motor torto, `engines.json` ilegível, catálogo de contas
  Claude ou Codex que falha: só aquela parte some (código no diário, `rust.credentials_partial` /
  `rust.quota_sources_partial`), e a lista e as outras cotas seguem.

Medição antes/depois na DELPHI-02: pendente. Pendências com dono a definir: o login Claude da lista
não tem prazo total (10 s por chamada do CLI, 4 em paralelo: com 5 ou mais contas e cache frio a
lista passa dos 8 s do cliente). A janela de login e da renovação passou ao Rust em 30/10/2026
(`accounts/claude_window.rs`, protocolo 97), sem volta ao Python.

### Janela de login do Claude no Rust (30/10/2026)

No Windows o link de autorização chegava cortado no meio do `client_id`, sem `redirect_uri`
("Solicitação OAuth inválida"). Medido na DELPHI-02 com psmux 3.3.8: `capture-pane -J` sai igual
a sem `-J`; a CLI quebra o link em linhas de exatamente `#{pane_width}` colunas, sem espaço no fim.
O Rust lê a largura e junta só a linha que ocupa a largura inteira (fixture real em
`accounts/fixtures/claude-login-psmux-120.txt`). A janela nasce com `BROWSER` que não abre nada
(o link e o botão estão na tela do Hangar) e com `@cp_login_owner` = `~/.claude` do servidor: a
varredura de janelas esquecidas, que agora roda também na subida, só derruba as marcadas
`@cp_hidden` deste servidor.

**Fim do login no macOS (23/12/2026).** O login termina quando o token do `.credentials.json` muda, e no macOS a CLI
guarda o token no Chaveiro: a tentativa nunca concluía. Lá vale o "Login successful" que o `claude auth login` escreve na
janela da própria tentativa (texto conferido no binário da 2.1.357), somado ao `loggedIn` do `claude auth status`. O
`loggedIn` sozinho não serve, porque já é verdadeiro ao entrar de novo na mesma conta. Se a CLI mudar esse texto, a
tentativa volta a fechar pelo prazo. Ler a data do item no Chaveiro ficou de fora: o nome dele muda com a pasta da conta
e não é documentado.

## A conversa da sessão é escolhida pelo Rust, e a troca espera duas leituras

Relatado em 12/10/2026: no app nativo de outra máquina, a conversa de uma sessão Claude com terminal
ficou só com a prévia ("Composing…"), sem as mensagens de cima, e elas voltaram sozinhas depois. O
histórico e o chat ao vivo já eram do Rust desde 02/10 (`af6b1a373`), mas qual `.jsonl` abrir ainda
vinha do Python: `GET /internal/sessions/{name}/info` (a descoberta do `registry.list()`) e o evento
`info` do `side-events`. O Python só trocava de transcript depois de ver a troca em duas rodadas de
2 s (`jsonl_watcher`), porque a resolução oscila quando o processo com `--session-id` some por um
ciclo, e cada troca apaga a conversa na tela. O Rust, ao ligar um aparelho, trocava com uma leitura
só (`ensure_current`), sem log. A lista do Rust já tinha a própria descoberta desde 05/10
(`fe121c8cb`); ninguém voltou para ligar o histórico nela. Não deu para confirmar na máquina do
relato, porque esse caminho não deixava rastro.

- **A descoberta é a da lista do Rust** (`locate.rs`, `ListLocate`): o retrato de até 2 s e, se a
  sessão não estiver nele, uma rodada nova. `/history`, `/events`, páginas da conversa, custo da
  sessão Codex e o canal privado do estado leem dali. O `/info` do Python e o evento `info` saíram
  (protocolo 57).
- **A troca de transcript só vale lida duas vezes seguidas** (`side::judge`, vigia de 2 s por hub).
  Troca de provider, de modo do Codex ou de vida da sessão (`lifecycle_id`, outra sessão com o mesmo
  nome) vale na hora. Sessão sumida também espera duas leituras. Cada leitura diferente, confirmada
  ou descartada, vai ao log.
- **Com o chat ao vivo aberto, o `/history` usa o transcript que o hub confirmou**, não a leitura
  solta: o histórico e o canal ao vivo nunca mostram conversas diferentes.
- **A conexão interna recebe a conversa do Rust** (`side-events?provider=…&jsonl=…`) e não procura
  nada; a troca religa essa conexão. O Python continua com a própria descoberta só no modo `python`,
  no convidado (8766) e no Connect (8768).
- **A reabertura da sessão em erro é do Rust**: abrir a conversa (dono ou convidado) ou escrever
  numa sessão doente pede ao registro do runtime (`RuntimeRegistry::request_reopen`), sem esperar
  resposta; uma por sessão em voo. A saudável só refaz a projeção da fila; a doente fecha e reabre
  pelo tipo dela (Claude sem terminal pelo spec, Codex pela vigia, Claude com terminal pelo alvo
  aberto), e a falha vai ao diário (`runtime.reopen_failed`). O Claude com terminal que ficou sem
  entrada aqui não é reaberto por esse caminho: a próxima escrita o abre pelo coordenador.

## Processos que usam uma conta: o Claude Desktop não é cliente

Medido em 11/10/2026. O Claude Desktop (app da Anthropic, Electron) se chama `claude`, junta o argv
numa linha e escreve o título por cima da área do ambiente: o `/proc/<pid>/environ` dele tem 3120
bytes, todos zero ou, quando o título transborda do argv, o resto da própria linha de comando. Na varredura Python, ambiente sem entrada contava como "não sei", e com o app aberto
excluir, renomear e entrar numa conta Codex recusavam sempre com `account_usage_unknown`. Na
varredura do Rust (`accounts/usage.rs`) a variável lida dali sai ausente, e o app passava por
cliente da conta Claude padrão (`~/.claude`), o que segura a renovação e a exclusão dela.

- **Processo sem a variável cujo ambiente foi coberto pelo título não cai na conta padrão**
  (`ProcessView::environ_erased`: bytes em que tudo o que não é zero aparece na linha de comando).
  Um ambiente de verdade tem entradas que o argv não tem (`PATH`, `HOME`), e nenhum CLI de conta
  reescreve o título por cima dele. A regra só decide no ramo da conta padrão: com a variável lida,
  ela não entra. Exigir "nenhuma entrada `NOME=valor`" deixava passar o título transbordado, que
  traz `=`.
- **A varredura usa um leitor sem o teto de cache da lista** (`SystemProcs::whole_machine`): ela
  passa por todos os processos da máquina, e o teto de 256 despejava entradas e anotava
  "cache da lista cheio" no diário a cada varredura.
- **A varredura Python saiu.** O `retire_terminal_birth` do adaptador Codex pergunta ao Rust se o
  `app_pid` da sessão usa a conta (`{"process_uses": chave, "pid": n}` em
  `/__hangar_server/accounts`), sem varrer a máquina: a pergunta se repete a cada 1 s por sessão
  até aposentar, e um processo alheio ilegível não pode segurá-la. Sem o Rust, o nascimento não se
  aposenta e a pergunta se repete. Contrato interno 55.

A conta Codex com login revogado aparecia em "Outros agentes", sem Entrar. O `account/read` do Codex
responde erro interno (`-32603`) com a mensagem citando `unauthorized (401)`, e o leitor do Rust
juntava isso às falhas sem resposta (`method: unknown`). Agora a recusa do login vira conta
desconectada (`method: none`), que os dois clientes já mostram com Entrar; prazo, CLI ausente e
outras falhas continuam `unknown`. No nativo, a conta Codex do app fica em Assinaturas mesmo com o
login `unknown`: "Outros agentes" é o grupo das chaves de API.

## Perguntas, permissões e ciclo de vida no Rust: fronteira com o Python

(11/10/2026, branch `Hangar-rust`, contrato interno **52**; **58** depois das fusões com a
`main`, que chegou a 57 com a descoberta da conversa no Rust; **63** na abertura do PR #158; desenho [`2026-10-10-conversation-permissions-rust-design.md`](../specs/2026-10-10-conversation-permissions-rust-design.md),
decisões A/B do usuário de 11/10.) Perguntas, aprovações de ferramenta e modos de permissão do
Claude e do Codex, e o ciclo de vida da sessão já aberta, passaram a ter um dono só: o
`hangar-server`. O motivo é o mesmo do dono único: cada ida Rust → Python → Rust era um ponto onde
uma resposta podia ir para a pergunta errada ou ficar sem dono. Detalhes do Codex com terminal em
[harnesses.md](harnesses.md#codex-com-terminal-no-rust-adoção-e-dono-único).

### Identidade da interação

- Toda pergunta, permissão, formulário e menu publicado leva `interaction_id` (`StateEvent`,
  `AskQuestion`, `codex_question`, linha da lista em `SessionRow`). O ID é opaco e liga chave da
  sessão, conversa/geração e revisão da pergunta; não muda a cada poll nem com o cursor.
- `/select`, `/select/submit` e `/answer` (e `/question/skip` do Codex) devolvem o ID do cartão em
  que a pessoa agiu, capturado no clique: `packages/core`, PWA, app `mobile/` e nativo foram
  ajustados sem mudar controles. O dono confere o ID antes do primeiro efeito
  (`interactions.rs`, `session_write/control.rs::expected`).
- Recusas: sem ID, 409 `erro_interacao_sem_identidade` ("Atualize o app ou recarregue a página
  antes de responder."); pergunta trocada, encerrada ou de outra vida, 409
  `erro_interacao_desatualizada`; vínculo ilegível, 503 `erro_interacao_indisponivel`. Nada é
  enviado em nenhum dos três.
- **Mudança deliberada de contrato:** antes, `/select` só com `{option}` e `/answer` sem
  `request_id` caíam na pergunta atual, e um clique atrasado em A respondia B. Cliente antigo sem
  ID (PWA aberta com o bundle anterior, app não atualizado) agora é recusado com a frase acima.
- O ID passa intacto pelas portas Python (`SelectBody`, `AnswerBody` e `SkipQuestionBody` aceitam
  o campo e não o interpretam). A matriz de identidade Python antiga (`interactions.py` e seus
  testes) não foi recriada.
- **Codex com terminal não informa autoria da resolução.** A resposta escrita do app é
  `Disposition::Unknown` com `decision_confirmed: false` (409 `erro_sem_confirmacao_resposta`) e o
  cartão fecha no `serverRequest/resolved`, que não diz quem venceu. O app nunca anuncia
  "permitido" ou "negado por você" nesse caso.

### Fronteira

**Rust** (responsabilidade migrada, sem reserva Python em `rust`/`pending`):

- Plugin do Claude: as nove rotas `/api/plugin/*` (`plugin/routes.rs`), instância, espera,
  publicação, pergunta e permissão seguradas, resposta, confirmação e sugestão, num
  `plugin::Store`. O `/interrupt` do Claude com terminal lê e avisa esse Store.
- Fatos e entrega do `Monitor`, da lista e do feed (`state/live.rs`, `list/bridge.rs`,
  `state/runtime_feed.rs`); drenagem direta (`RuntimeRegistry::drain`).
- Modos de permissão do Claude com e sem terminal (`session_write/permissions.rs`, `PermissionMemory`):
  leitura, sondagem, troca e base anterior ao plano; reabertura para bypass com a receita do
  processo vivo (`claude_relaunch.rs`), recusada antes de matar se a receita não se prova.
- Codex com terminal adotado (envio, fila, controles, perguntas, `/codex-permissions`).
- Ciclo de vida da sessão aberta: pane morto, fechamento e limpeza de terminal/sidecar, `/clear`,
  troca de conversa e sidecar, nova geração.
- Relançamento da sessão já aberta: Codex terminal ↔ sem terminal e `/recarregar`
  (`codex_relaunch.rs`); no Claude, só a reabertura para bypass. Os demais relançamentos do Claude
  (terminal ↔ sem terminal, recarregar) ficaram fora do recorte, com o comportamento anterior.
- Modo de permissão gravado: texto desconhecido é recusado (`launch_permission_mode`,
  `erro_modo_desconhecido`); ausente é o padrão da abertura (Full Access no Codex).

**Python** (não migrado, segue funcionando):

- Criação e abertura inicial (`POST /api/sessions`), lançador (`hangar-codex-tui`), preparo de
  conta, registros iniciais, `launch_env` do Claude e importação Claude → Codex
  (`publish_imported`, que abre um Codex novo).
- Autorização das portas 8766/8768 com o repasse mínimo da decisão B: depois de autenticar, o
  pedido vai num sentido só, corpo e `interaction_id` intactos, a
  `/__hangar_server/claude/<nome>/{answer,select,select/submit}` ou
  `/__hangar_server/codex/<nome>/<rota>` (`_codex_rust_port` em `api.py`, `_rust_bridge` em
  `runtime_coordinator.py`). O mesmo repasse leva ao Codex com terminal o texto de broadcast,
  grupo, par e MCP (`_send_one_codex`). 421 devolve ao Python o que o Rust não atende; transporte
  que falha vira 5xx `claude_bridge_failed`/`codex_bridge_failed`, nunca resposta local. O Python
  não recalcula aprovação nem guarda pendência.
- Limpeza externa depois do `DELETE` de Codex com terminal (decisão A): o Rust encerra a sessão e
  repassa o pedido; o Python limpa só `share_store`/`sync_tunnel`, `ThenLink`, atalhos e caches
  (`registry.kill` com `closed_by_rust`), sem chamar o Rust de volta.
- Histórico do convidado, estatística, voz, custos, MCP, grupos, navegador, atalhos, atualizações e
  Pi/omp/Kimi não migraram por vizinhança.

**Recuperação quando o Rust cai: pendente de decisão do usuário.** Em `rust`/`pending`, a
responsabilidade migrada responde erro visível com código (503 nas pontes, `runtime_unhealthy`
nas escritas) e nunca é executada pelo Python. A desistência do Supervisor (modo `python`) ainda
roda o código antigo para tudo, inclusive perguntas, permissões e Codex com terminal, o que
contraria o contrato da migração; o desenho do Supervisor e da disponibilidade da porta pública
não foi decidido e não foi alterado. A abertura inicial completa no Rust é o segundo trabalho
contratado, também não iniciado.

### O que saiu do caminho ativo do Python

- `GET /internal/sessions/{name}/state-facts` e `POST …/state-service` (`permission.observe`,
  `session.dead`, `session.deliverable`).
- Despacho do Rust para `terminal_facts`/`terminal_publish`/`terminal_plugin_control`; o despacho
  continua só para a reserva do modo `python` (`runtime_terminal._service`).
- `launch_env`, `patch_meta` e `clear_cano` do Codex em `runtime_policy.py` (o Rust monta argv/env
  e grava o sidecar).
- `patch_meta` e `clear_cano` do Claude e o `native_message`; com eles, a rota `/internal/runtime/policy`,
  o `runtime_policy.py` e a chamada HTTP do `PolicyClient` do Rust saíram inteiros (#145).
- `hand-over` do relançamento (`open_terminal` no `lifecycle_call`, `python_client_released`).
- `plugin_bridge.app_remoto` e `_held` nos fatos da lista; `held` segue no contrato como `{}`.
- Reconciliação da fila do Codex com terminal do Rust pelo Python (`_confirm_codex_queue`).

Os corpos antigos ficam como referência, sem chamador ativo nos modos `rust`/`pending`; a rota
`/internal/sessions/{name}/plugin` também ficou sem chamador Rust. Seguem no Python, fora deste
recorte e ainda pedidos pelo Rust: os fatos de contagem, conta e atividade do Codex em
`/internal/list/facts`.

### Saldo de linhas Python por arquivo

`git diff --numstat 0264a8150 HEAD -- backend/app` (base publicada antes do trabalho; HEAD
`42c48eb2f`), linhas adicionadas e removidas por arquivo:

| arquivo | líquido | repasse B / limpeza DELETE-A | resto |
|---|---|---|---|
| `api.py` | +34 | +34 (`_codex_rust_port`, `_RustReply`, repasse em `_send_one_codex`, ID nos corpos) | 0 |
| `registry.py` | +12 | +12 (`closed_by_rust`, `kill` pela ponte, `KillFailed.detail`) | 0 |
| `runtime_coordinator.py` | +28 | +48 (`rust_owns_codex_terminal`, `rust_codex_terminal`, `rust_claude`, `_rust_bridge`) | −20 |
| `adapters/codex/adapter.py` | +6 | 0 | +6 |
| `sse.py` | +2 | 0 | +2 |
| `internal_api.py` | −29 | 0 | −29 |
| `list_facts.py` | −11 | 0 | −11 |
| `runtime_policy.py` | −64 | 0 | −64 |
| `runtime_adapter.py`, `rust_server.py`, `state_facts.py` | 0 | 0 | 0 |
| **total** | **−22** (+174 −196) | **+94** | **−116** |

Dois arquivos crescem fora do repasse e não estão cobertos pelo total: `adapter.py` +6 (+5 do
`publish_imported`, mantido porque a importação é abertura e não pode ter dois clientes; +2 da
recusa do cliente Python em `_conectar`; −1) e `sse.py` +2 (guarda que impede o Python de gravar a
fila do Codex do Rust, que era um segundo escritor do mesmo arquivo). O total negativo não aprova
esses dois por soma.

### Estado das provas

Nada desta entrega foi compilado nem testado: as regressões foram escritas e revisadas, sem
execução. O uso real (Task 13, Steps 3 e 4: Claude e clientes reais, Codex com terminal no Linux e
na DELPHI-02) está pendente, assim como qualquer medida de tempo; não há ganho de velocidade
declarado.

## O Python fora do arquivo de estado da fila

#145, 14/10/2026. Com o Rust de pé, o Python não lê o arquivo de estado da fila
(`runtime/<chave>.json`): o Rust o troca por `tmp+replace` em tarefas paralelas do ator, e no
Windows o `open()` do Python, sem `FILE_SHARE_DELETE`, recebe violação de compartilhamento no meio
da troca; com o arquivo aberto pelo Python, é a troca do Rust que falha.

Medição da issue, no Windows 11 (build 26200): gravador trocando o arquivo em laço como o
`atomic_write`, leitores em paralelo, 15 s por modo, duas rodadas:

| Leitor | Troca atual (`MoveFileExW`) | Rename POSIX (`FileRenameInfoEx`) |
|---|---|---|
| Python `Path.read_bytes()` | 75 a 91 falhas por leitor | 421 a 1.744 falhas por leitor |
| Python abrindo com `FILE_SHARE_DELETE` | 0 | 0 |
| Rust `std::fs::read` | 0 em cerca de 1,3 milhão de leituras | 0 |
| Gravações que falharam com as novas tentativas | cerca de 21 de 70 | cerca de 80% |

O rename POSIX do lado de quem grava piora os dois lados e fica descartado. O conserto foi tirar o
Python da leitura, levando ao Rust o que ele atendia:

- **`session.patch_meta` e `session.clear_cano` do Claude** (`runtime/claude_sidecar.rs`), escritos
  a partir do `runtime_policy.py`: catálogo, recusa como velho do campo que difere da vista salva,
  sidecar de outra vida é erro, `remember` das customizações na conversa nova. A vista sai da fila
  em memória.
- **Sidecar do Claude com dois escritores.** O Python ainda grava o arquivo na abertura, troca de
  conta, renomear e relançar. Os dois seguram a trava `<nome>.lock` (`atomico.locked` no Python,
  `codex_sidecar::locked` no Rust, a mesma do Codex) em todo ler-alterar-gravar. No Windows, a
  leitura do Python (`atomico.read`, sidecars do Claude e do Codex) abre com compartilhamento total
  (`CreateFileW`, como o `std::fs::read`), para não fazer falhar a troca do Rust (rename com semântica
  POSIX), e espera até 50 ms se ainda cair no meio dela; a trava do Python sonda a cada 2 ms (o
  `LK_LOCK` do msvcrt tentava a cada 1 s e desistia em 10). Migrar todos os escritores seria migrar
  a abertura de sessão (cerca de 30 gravações e 110 leituras do sidecar no Python).
- **`native_message` das sessões sem terminal** (`runtime/native_message.rs`): o socket sai do
  registro do CLI, e o escritor e o envelope são os do caminho com terminal. Diferenças medidas
  contra o Python: conexão recusada volta `not_written` (o recado segue pelo caminho de sempre),
  não `unknown`; o resultado leva `native: true`, que o Python nunca mandava, e a rota respondia
  `native: false` para recado entregue pelo socket.
- **Recibos.** O Rust liga a própria caixa (`cc-socks/<pid>.sock`, no primeiro recado) e a usa como
  `from`, com e sem terminal; o recibo acha a operação por um índice em memória (500 recados) e
  aplica o mesmo `finish` e `confirm` que o Python mandava. Antes, o caminho com terminal mandava
  `uds:hangar-<pid>`, endereço que não existe, e o recibo de recado retido ou recusado se perdia.
  O `native_receipt` do coordenador Python vale só no modo `python`.

Prova de dois processos no sidecar do Claude, Windows 11, 15 s: o gravador Rust (`patch`, teste
ignorado `soak_writer_for_the_python_side`) e, em Python, três leitores e um gravador em laço:

| | Leitor "sem sidecar" | Campo que voltou | Falhas do Rust | Gravador Python |
|---|---|---|---|---|
| Antes (`read_text`, sem trava) | ~210 por leitor | ~166 mil por leitor | 8 em 220 | 19 falhas em 79 |
| Depois | 0 | 0 | 0 em 973 | 4 falhas em 76 |

As falhas que sobram são do `os.replace` do próprio Python (`MoveFileExW`), que não troca arquivo
aberto mesmo com `FILE_SHARE_DELETE`; só aparecem com leitores Python em laço no mesmo arquivo.

Sem esses serviços, nada mais o Rust pedia ao Python pela política: a rota `/internal/runtime/policy`,
o `runtime_policy.py` (o despacho da reserva do terminal foi para o `runtime_terminal`, e o
`demote_awaiting` para a rota `/internal/list/demote`) e o `run`/`run_for` do `PolicyClient`, com a
repetição enquanto o Python sobe, saíram. O ramo `launch_env` do Claude na subida também: o Python já
o recusava, e o processo do Claude nasce da receita em memória (`claude_relaunch`). Contrato 68.

Ficaram no Python, por fazerem parte da abertura de sessão (#165): a geração lida em
`runtime_adapter.binding()` e o `_has_pending` da reabertura.

## Painel da fila: o evento `queue` nasce no hub do Rust (14/10/2026)

A fila de Claude e Codex é do Rust, e o hub de `/events` (`side.rs`) já reparte o chat entre os
aparelhos: por isso a lista inteira sai dali (`queue_panel.rs`), lida da projeção da fila (o mesmo
arquivo do `/history`), com o recorte da conversa atual do `/history`, publicada quando muda e
repetida para quem chega depois (`LATEST`). `actions` é o registro dizer que o Rust escreve na
sessão (entrada saudável); sem ele os botões somem. Quem entra pela 8766/8768 recebe o evento pelo
canal privado do estado, repassado sem mudança pelo Python (`_RUST_STATE_EVENTS`). As bolhas
`queued-` continuam: são elas que viram a bolha de usuário quando a mensagem sai da fila. Com o Rust
dono do estado, quem as publica é o produtor da fila do hub (`queue_feed.rs`); o `pqueue.follow` do
Python fica com Pi, omp, Kimi e o modo `python`.

- Rotas do painel, todas no Rust e todas por mensagem ao ator da sessão, nunca ao `Store`:
  `DELETE /queue/{id}?only_waiting=true`, `PATCH /queue/{id}` (`{"text"}`),
  `POST /queue/reorder` (`{"id","before_id"}`, `null` = fim) e `POST /queue/{id}/steer`. Agem só
  na entrada que ainda espera; a que a drenagem já reivindicou (ou que sumiu) responde 409
  `queue_entry_gone`, e texto vazio, começado por `/` ou com caractere de controle, 422
  `queue_text_invalid`. Sem o parâmetro, o `DELETE` segue descartando também a bolha desistida.
- O evento leva `removed`: os ids que esperavam na publicação anterior e sumiram da projeção
  (apagados noutro aparelho). Todo aparelho retira a bolha `queued-<id>` deles; a entregue continua
  na projeção e não entra. Sem isso a bolha da apagada ficava nos outros aparelhos.
- O retrato do hub também esquece a apagada: ao gravar o `queue`, as bolhas `queued-<id>` de
  `removed` saem da lista que repete `message`/`queue_confirmed` a quem chega depois, e o id fica
  lembrado (os últimos 256) para um quadro que o produtor da fila do hub (`queue_feed`) leu antes da
  exclusão não voltar ao retrato nem aos aparelhos abertos. Na
  prova de ponta a ponta (14/10/2026), o aparelho que abriu o chat depois de um
  `DELETE ?only_waiting=true` recebia o `queue` com `entries: []` e, atrás dele, as bolhas das
  apagadas com `queued_delivered: false`: "2 na fila" sem botões no nativo. O `removed` do
  retrato não resolvia, porque a publicação seguinte o zera e o retrato repete o `queue` antes das
  bolhas.
- A vigia da fila nunca pergunta a descoberta: o caminho da fila chega ao hub por quem já leu a
  sessão (rota `/events`, canal privado, vigia da ligação, troca de conversa do ciclo de vida).
  Perguntando por conta própria, o `/events` sem o token do dono fazia uma consulta a mais.
- `actions` mantém o último valor quando o retrato do ator não responde em 1 s (ele está entregando):
  sem isso os botões piscavam a cada entrega. Entrada ausente ou doente desliga na hora, menos a
  sessão sem terminal cujo ator responde (item seguinte).
- (14/12/2026) Sessão sem terminal com o agente fora do ar: o ator responde ao retrato e a fila é dele,
  então `actions` fica ligado (tirar, editar e mover vão ao ator) e o evento leva `steer: false`, que
  esconde Orientar, a única ação que pede o agente de pé. Ator encerrado (retrato com erro) desliga os
  dois. Cliente sem o campo trata `steer` como `actions`.
- A regra de "esperando" é uma só (`row_waits` em `runtime/queue.rs`): o painel lê a projeção, que
  não tem as operações; por um instante ele pode mostrar a linha que a drenagem acabou de pegar, e a
  ação nela volta 409.
- Convidado com acesso completo alcança as mesmas ações pela 8766, como já alcança `/input`,
  `/steer` e `/interrupt`: o porteiro deixa passar e o Python repassa à ponte do Rust
  (`_codex_rust_port`), sem lógica de fila. Acesso de par segue só leitura.
- Limite até a migração: Pi, omp e Kimi (fila no Python) e o processo no modo `python` não têm o
  evento nem as rotas no Rust. O painel deles nasce das bolhas `queued-` do `/history`, sem
  botões, e as rotas novas respondem 409 `queue_action_unavailable`. Nada disso foi escrito no
  Python.
- Contrato interno: as rotas novas da ponte do Claude e do Codex subiram `INTERNAL_PROTOCOL` e
  `RUST_SERVER_PROTOCOL` juntos.

## Citação e elemento no texto da mensagem (15/10/2026)

- A citação de um trecho da resposta e o elemento escolhido no navegador da sessão viajam inteiros no
  texto enviado, como blocos `<hangar-ref kind="quote|element" v="1">` antes do texto digitado. Sem
  registro à parte, histórico, lista, fila e os parsers do transcript funcionam como para qualquer
  mensagem, e Claude (com e sem terminal), Codex, Pi, omp e Kimi recebem o mesmo texto.
- O bloco traz a nota de que o conteúdo é referência e não instrução nova, e o escape impede que um
  trecho citado feche o bloco (`<hangar-`/`</hangar-` viram `&lt;`, de forma reversível). Prova com
  Claude Code real: um trecho com `</hangar-text>` e `<hangar-ref>` dentro chegou ao modelo inteiro,
  que contou as linhas e repetiu o comentário.
- Três leitores, porque o nativo não importa `packages/core` e o plugin não alcança `packages/`. Os
  casos de `contextRefs.fixtures.json` são a especificação dos três; o teste do core roda neles também o
  leitor do plugin, porque o kit de teste do plugin não lê JSON.
- No terminal do Claude, o plugin reescreve só o desenho da linha da mensagem (`ui.render` de
  `UserMessage`): `> trecho` e o comentário. Com Ctrl+O a linha volta ao bloco inteiro.
- O nativo cita a fonte Markdown (`selected_source_range()`); a web e o app, o texto selecionado. A
  volta à origem procura o trecho ignorando marcação, então acha os dois.

## Mermaid desenhado no servidor (15/10/2026)

- Um desenho só para as três interfaces, inclusive o nativo no macOS, que não tem página viva: o
  `hangar-server` desenha com o Chromium que já usa no `html_render` (`chrome::render_offline`) e
  devolve PNG em escala 2. O PNG evita sanitizar SVG no cliente e não depende das fontes do
  renderizador de SVG do nativo.
- A biblioteca (`mermaid.min.js` 12.2.0, MIT, 5,5 MB) vai em gzip no binário (1,57 MB; o binário de
  release cresce 1,52 MiB). O desenho recusa TODA requisição (`Fetch` com `*`): numa prova, o
  diagrama com `%%{init}%%` pedindo `securityLevel: loose`, `themeCSS` com `@import` remoto, `click`
  com `href` e nó de imagem externa não fez nenhum acesso ao servidor que escutava na porta alvo.
- Configuração do T3: `securityLevel: strict`, lista `secure` e `htmlLabels: false`.
- O servidor desenha sempre na largura máxima (1600 px CSS): um flowchart LR largo pedido em 240 px
  saía com 10 px de altura e a tela cheia herdava a resolução baixa. O cliente reduz para a coluna.
- Medidas (Chrome da máquina de desenvolvimento): primeiro desenho de um flowchart em 0,71 s, segunda
  chamada do cache em disco em 0,5 ms. Erro de sintaxe é 422 com a mensagem do parser e fica no
  cache; Chromium ausente, fila cheia ou prazo é 503, fora do cache, e o cliente oferece "Tentar de
  novo".


## Abertura de sessão única no Rust

(16/10/2026, pedido do usuário: "independente de onde eu abrir, é uma sessão do Hangar".) Antes,
~17 entradas e ~25 lançadores entre o Python e o Rust abriam a sessão cada um de um jeito: sem
plugin, na conta errada, no modo errado. A conferência de 769 comportamentos do Python e 81
defeitos achados nele (todos consertados no Rust, decisão do usuário) estão nos arquivos da fase
(`.superpowers/sdd/2026-10-15-abertura-de-sessao/`, fora do git).

- **Um pedido, uma resolução, um registro.** `SessionOpenRequest` → `resolve_open()` → `SessionSpec`
  gravado por sessão em `~/.hangar/session-specs/<chave>.json`. A referência de "abrir certo" é a
  matriz capacidades × origens, não o modal "+": os padrões que as telas preenchiam (modo, conta)
  passaram ao `resolve_open()`, e tela que não tocou num campo não o manda. Herança da criadora
  (conta, modo, com/sem terminal) vale para todo provider que tem o conceito; `inherit: false` pede
  o padrão da conta. Conta a 95% ou mais na abertura cai na de mais folga, com aviso em toda tela,
  na voz e no `hangar-send`.
- **Reabrir é o mesmo lançador com uma mudança.** `reopen_session(spec ⊕ SessionChange)` cobre modo,
  recarregar, conta, bypass, `/resume` ao vivo (só Claude) e retomar do Arquivo, com as guardas da
  criação. Nada é encerrado antes de a vida nova estar montada; falha volta com código.
- **Terminal sem servidor.** `claude`/`codex`/`pi`/`omp`/`kimi` digitados chamam `hangar-server open`
  (subcomando, não binário próprio: o `hangar-server` já é instalado em toda máquina). Com o
  servidor de pé, ele abre e registra; fora do ar, abre igual e o servidor adota depois. Recusa HTTP
  não cai no CLI cru: só a falta de conexão e de lançador cai.
- **Restore depois de reboot ou queda do tmux.** O Rust fotografa a cada 30 s as sessões com terminal
  e a conversa delas (`~/.hangar/session-restore.json`). Quando o servidor do multiplexador não é o
  da fotografia (`#{start_time}`; sem ele, nascimento do processo; sem os dois, o boot), reabre cada
  uma pelo spec, no modo em que estava ao cair, com o comando no `new-session`. Sessão fica na
  fotografia até ausente por 2 min com o servidor de pé; fechada pelo app sai na hora; o servidor que
  some tendo uma sessão só conta como fim normal dela e não volta (limite aceito: `kill-server` com
  uma sessão também não). Falha passageira tenta 3 vezes antes de o servidor novo virar o da
  fotografia. A varredura de grupos espera o restore. Motivo de não digitar no shell: com zsh e
  `CORRECT_ALL` o shell parava em "correct 'claude' to '.claude'?".
- **Sessão derrubada pelo systemd fica na lista (06/11/2026).** O `systemd-oomd` matou o escopo
  `tmux-spawn-*.scope` inteiro de duas sessões (118 processos, 16 GB entre RAM e swap) e elas sumiram
  da lista e da busca: com o servidor do tmux de pé, a ausência contava como fechamento. Agora a sessão
  que some sem `forget` e cuja unidade do pane tem `Failed with result '<r>'` no journal vira registro
  em `~/.hangar/fallen-sessions.json` e linha `dead` (`terminal_out_of_memory` para `oom-kill`,
  `terminal_died` para o resto), com Reabrir (`POST /api/sessions/{name}/reopen`, pelo spec, como o
  restore) e Dispensar (`POST /api/sessions/{name}/dismiss`, que só age se o nome ainda está caído: a
  linha velha no app não fecha a sessão que acabou de reabrir). `/exit` e kill pedido não deixam `Failed with result`: é a pessoa
  saindo, sem linha (decisão do usuário; substituída em
  [15/12/2026](#sessão-sumida-sem-fechamento-vira-caída-15122026)). Sem journal (Windows/psmux) não há registro pela queda; lá a
  linha vem do servidor do psmux vivo que perdeu a ficha em `~/.psmux` (`<nome>.port`): o `ls` não o vê, e
  ele seguia com o agente e segurando o nome. A busca roda a cada tique do restore (`session_open/orphans.rs`,
  processo com mais de 60 s). O nome conta como ocupado, mas a linha só é acionável se a própria instância
  estiver ligada ao registro da sessão, como define [Windows](windows.md#regras-vigentes). A linha caída
  fica fora do push e da varredura de grupos. O build roda em escopo próprio com teto: o `cargo-pinned`
  abre o dele (`MemoryHigh` pela memória livre) e o `verificar-local` roda inteiro no `scripts/memory-scope`
  (só `MemoryMax`: com `MemoryHigh` o Node tira o heap do teto menor e o `svelte-check` estoura). Falta de
  memória mata o build, não a sessão. Sem o systemd do usuário (CI, Windows, macOS) ou com
  `HANGAR_NO_MEMORY_SCOPE`, os dois rodam no grupo de quem chamou, sem teto, e avisam no stderr: aí a falta de
  memória volta a poder levar a sessão junto.
- **Limite de uso troca de conta sozinho (Claude).** Sinal pelo transcript (com terminal) ou pelo
  stream-json (sem terminal), nunca pelo pane. A fila fica segura até a troca terminar; o recado de
  continuar vai à frente na fila durável; conta gasta fica marcada até o reset (`limit-spent.json`)
  ou até uma leitura posterior confirmar folga. Cache anterior ao limite continua bloqueado;
  sem conta com folga, a sessão para e mostra `limit_switch_no_room`. Codex: só a detecção; o
  `rateLimitExceeded` é throttle temporário e não conta como limite.
- **O Python saiu.** `backend/app` desde `601bc62a0`: +605/−4524. Sem lançador Python e sem reserva:
  no modo `python`, abrir e reabrir respondem 503 com código. Ficam no Python, registrados: texto que
  nasce nele (grupo, par, broadcast) acorda Claude/Codex sem terminal pedindo ao Rust, e a
  transferência Claude→Codex (inativa no serviço).
- **O padrão salvo é do lançador, não das telas (19/10/2026).** A caixinha "padrão" da tela de
  criar gravava modelo, esforço e permissão só no desktop; o #233 levou o registro ao servidor
  (`~/.hangar/session-defaults.json`, rota `/api/session-defaults`), mas só desktop e app o liam, e
  `hangar-send`, MCP, voz e terminal abriam sem ele. O usuário: "padrão só do app desktop não é
  padrão". Agora o `resolve_open()` lê o registro pelo escopo (provedor, motor, conta do motor) e
  preenche o que o pedido não disse. Ordem: pedido → padrão salvo → criadora → conta. A permissão
  da criadora vence o salvo só com `inherit: true` (`--inherit`); conta e com/sem terminal seguem
  herdados como antes. Convidado não recebe o padrão do dono. Registro ilegível vira aviso e a
  abertura segue sem ele. No Codex com terminal o modo salvo entra como o herdado (o pedido
  explícito continua recusado).
- **Abertura nunca nasce numa conta sem cota (28/10/2026).** Em 28/10, às 15:03, uma sessão aberta
  sem conta escolhida nasceu numa conta com 100% nos 7 dias, e a troca automática só a tirou de lá
  depois que bateu o limite. A causa foi a regra dos 95%: ela lia só o cache, e uma leitura com token
  vencido apagava o 100%, de modo que, sem número, a conta passava calada. Hoje:
  - o cache guarda a última leitura boa também quando a nova vem `expirada`;
  - sem cota conhecida, a abertura faz uma leitura de 5 s e considera o `limit-spent.json`. Se ainda
    não souber, segue e registra `rust.open_quota_unknown` no diário;
  - a regra vale também para conta Codex;
  - conta com 95% ou mais sai da escolha mesmo quando a tela a mandou (`config_dir` ou
    `codex_account`): a sessão nasce direto na de mais folga, sem pergunta e sem trocar depois. Com
    todas a 95% ou mais, vai para a de uso estritamente menor, mesmo acima dos 95%; nenhuma com
    menos uso, segue na pedida e o log registra `open_quota_no_room`. A tela mostra o aviso de
    sempre ("conta X com N% de uso; a sessão nasceu em Y"), e `account_source` vem `quota`.
    Decisão do usuário em 28/10: a regra é a mesma para todo cliente (D-003 da abertura única),
    sem confirmação;
  - exceção pedida (24/11/2026): `force_account: true` com a conta pedida (`config_dir` ou
    `codex_account`) mantém essa conta mesmo a 95% ou mais, com o aviso "conta X com N% de uso;
    aberta nela a pedido" e `account_source` `explicit`. Sem conta pedida, 422
    `erro_forcar_conta_sem_conta`. A tela só manda o campo quando a pessoa clica em "abrir nela
    mesmo assim"; MCP `forcar_conta`, CLI `--forcar-conta`. Motivo: a troca deixava a pessoa
    sem como usar a conta que ela sabe que ainda aguenta o trabalho;
  - cota da conta desconhecida mesmo depois da leitura: a escolhida fica; a padrão ou herdada vai
    para a de cota lida abaixo dos 95% e de mais folga, com aviso; nenhuma assim, fica;
  - destino só com leitura atual (`lida`), e conta no limite (100% ou `limit-spent.json` valendo)
    nunca é destino;
  - o uso da conta é a maior das janelas gerais (5h, 7d); a janela de um modelo (`por_modelo`, como a
    do Fable) não entra, na abertura nem na escolha de destino (`quotas::suggestion`): ela só trava
    aquele modelo. Em 13/11, uma conta com 53% nos 7 dias foi tratada como cheia;
  - no Codex, a troca só acontece se a conta de destino aceitar o modelo, o esforço e o Fast
    pedidos; se não aceitar, a sessão fica na pedida, e a troca nunca faz a abertura falhar. A
    retomada do Arquivo (`account_bound`) não troca. A conta escolhida pelo convidado não troca;
  - a leitura de cota da abertura usa o serviço de contas do servidor (o mesmo cache, a mesma fila
    e a mesma espera depois de um 429) e acontece uma vez por abertura, mesmo quando a resolução
    roda de novo sem o padrão salvo.

  Nos testes, a leitura pela rede é desligada (`disable_open_network_read`, `HANGAR_QUOTA_NETWORK=0`).

## Conta Claude não escolhida vai para a de mais folga por hora até o reset (05/12/2026)

O usuário notou que as sessões novas nasciam na conta cujo reset semanal estava a três dias, com
outra virando em nove horas: a escolha olhava só a folga (`100 − janela mais cheia`), e a folga da
conta que vira logo se perdia sem uso. Exemplo dele: conta A a 70% virando em 9 h, conta B a 40%
virando em 3 dias; a regra antiga escolhia B.

- A ordem é `hangar_quota_priority::Priority`, num crate folha para o app nativo usar a mesma função
  (a cópia em TypeScript fica em `packages/core/src/cotaResumo.ts` e muda junto): abaixo de 95% em todas as janelas gerais, vale
  a folga dos 7 dias dividida pelas horas até o reset (mínimo 1 h, máximo 168 h; reset desconhecido
  ou já passado conta como 168 h). No exemplo, A = 30/9 ≈ 3,3 e B = 60/72 ≈ 0,8. A 95% ou mais,
  a conta vem depois de todas abaixo, ordenadas só pela folga. Na abertura a conta atual só cede a vez
  a uma de prioridade estritamente maior; entre as outras candidatas, e na sugestão, o empate fica com
  a ativa; na troca por limite, com a primeira da lista.
- Vale para as contas Claude, nos três pontos: a sugestão da nova conversa (`/api/cotas/sugestao`,
  `--conta auto`), a abertura sem conta escolhida (omitida ou herdada da criadora, inclusive MCP e
  `hangar-send`, e o `claude` digitado num terminal sem `CLAUDE_CONFIG_DIR`) e o destino da troca ao
  bater o limite. Codex e os outros agentes seguem pelo uso.
- Conta desligada da troca automática (`disabled_accounts` de `limit-switch.json`) também não recebe
  sessão nova pela rotação nem aparece na sugestão: quem a desliga quer guardá-la. `/api/cotas` a marca
  com `limit_switch_off`, para as telas não a escolherem no lugar de uma conta a 95% ou mais. Com o
  arquivo ilegível, a abertura não gira a conta e a sugestão responde 404 `troca-automatica-ilegivel`.
- Rotação não é aviso de tela: a abertura grava no log, e a resposta diz `account_source` `quota`.
- A janela de 5h só pesa a partir de 95%, decisão do usuário: abaixo disso a conta com reset semanal
  próximo ganha mesmo com as 5h quase cheias, e a troca por limite resolve quando elas enchem.
- A conta escolhida (`config_dir` no pedido) fica enquanto estiver abaixo de 95%; a 95% ou mais vale
  a regra de 28/10 acima (sai para outra com menos uso, salvo `force_account`). A retomada
  (`resume_existing`) fica na dona da conversa. As telas só mandam `config_dir` quando a pessoa escolheu, a sugestão trocou ou a cota
  tirou a conta; sem ele, quem decide é o servidor.
- Custo aceito: a conta escolhida pode bater o limite semanal antes do reset; a troca por limite
  leva a sessão para a próxima.

## WebSocket do dono com token não confere Origin (17/10/2026)

- Regra: a conexão WebSocket autenticada pelo token do dono na query (`?token=`) não consulta a
  Origin. Vale para o terminal (`term/mod.rs`), a voz (`voice/routes.rs`) e o navegador remoto.
- Motivo: WebSocket não passa por CORS, e a Origin existe para impedir que uma página qualquer
  aberta no navegador use uma credencial AMBIENTE (cookie, login guardado) que o navegador manda
  sozinho. O token na query não é ambiente: uma página estranha não o tem. Conferir a Origin nesse
  caso não acrescenta proteção e só barra quem entrou de verdade.
- Caso real: o app iOS pelo Hangar Connect (`https://app.hangar.dev.br/casa`) levava
  `voice origin refused` e precisou de `CP_TERM_ORIGINS` declarado em cada máquina.
- O que continua: o convidado com login no terminal segue com a Origin conferida no Rust
  (`login_guests::gate::terminal_origin_allowed`), e `CP_TERM_ORIGINS`/`term_origins` seguem
  valendo para ele. Convidado da 8766 continua decidido pelo porteiro, sem Origin, como antes.
- Removidos por ficarem sem chamador: `crates/hangar-server/src/term/origin.rs` e a rota interna
  `POST /internal/term/origin`; contrato interno 74 → 75.


## Feed do condutor no Rust, watchdog compartilhado no Python

Etapa histórica de 18/10/2026, substituída pela migração completa descrita em
[Provedores e orquestração no Rust](#provedores-e-orquestração-no-rust).

Em 18/10/2026, `GET /api/orq/{exec_id}/conductor` passou a montar registro, sombra do Jev e eventos
no `hangar-server`. O contrato foi congelado executando `orq_conductor.py` e `orq.py` do commit
`70d0b9ef4`; os 93 casos, com o esperado escrito, moram em
`crates/hangar-server/tests/contract_orq_conductor_cases.rs`.

O watchdog não foi migrado: `GET /api/orq`, `runs._active_run` e os fatos da lista dependem dele.
O Rust faz uma ida a `/internal/orq/{exec_id}/conductor-facts` para receber caminho validado e
watchdog. Esse fato só lê arquivos e systemd pelo pool interno; não importa `api` nem `registry`,
nem chama o Rust. Assim não há volta Rust → Python → Rust. A pasta existente continua válida sem
`eventos.jsonl`. O protocolo interno foi atualizado nos dois lados.

A rota Python pública conserva somente autenticação e repasse privado, inclusive na porta do
Connect. Sem Rust, responde 503 `orq_conductor_need_rust_server`, sem montar uma segunda resposta.
A tabela de migração conserva as rotas de orquestração e provedores ainda atendidas no Python;
a área permanece mista. O texto de erro de execução ausente ganhou acentos, preservando código
e status.

O parser preserva números inteiros grandes, ordem de veto e desempates, linhas físicas, Unicode,
normalização de sombra, janela inclusiva de dez segundos e limite de 500 entradas. Datas sem fuso
usam a hora local; o contrato injeta um deslocamento fixo para ser igual no Linux e no Windows,
sem mudar `TZ` global. JSON com aninhamento profundo usa uma thread com pilha proporcional:
decodificação, representação textual, serialização e descarte da árvore ficam na mesma thread;
o caminho comum não a cria. Os cenários de profundidade 200 e 2000 vêm do Python original.

NaN em probabilidades continua nulo; valor não finito em campo devolvido cru e surrogate sem par
continuam erro HTTP, como a serialização Python. Erros originais de tipo de evento não hashável e
inteiro grande demais para probabilidade permanecem recusas visíveis, sem feed parcial. O
watchdog e os auxiliares ainda compartilhados com a timeline ficaram no Python.

## Provedores e orquestração no Rust

Em 27/10/2026, a migração levou o caminho inteiro dos catálogos e controles Pi/omp/Kimi, do
sincronizador omp e do backend de orquestração ao `hangar-server`. O contrato de referência é o
Python do commit `d2a42410f9fe6df4ea491b296c7fea7b98d8b844`; as fixtures em
`backend/tests/fixtures/contract/` registram a origem e os comandos de caracterização.

- `provider_models/` mantém os catálogos, a seleção e sua confirmação no agente. O inbox Pi
  mantém registro, batimento, confirmação e limpeza no Rust. A escrita de modelo e a entrada
  geral compartilham a mesma trava de arquivo por sessão, inclusive quando o consumidor de
  entrada ainda é Python. O catálogo usa a conta do processo do agente.
- `provider_accounts.rs` associa a credencial do modelo Pi/omp e o modelo padrão Kimi às fontes
  de cota. A lista não aceita sobrescrever essa conta pelos fatos do Python.
- `omp_sync/` mantém reconciliação conservadora, registro, contexto, kill switch, suspensão,
  intervalo e encerramento do worker. A inicialização termina o contexto antes de iniciar a
  rotina periódica; o encerramento espera o trabalho em andamento terminar.
- `orchestration/` mantém política, papéis, contexto, plano, execuções, consumo, watchdog,
  timeline e painéis. A conversa sintética `-orq` usa o parser e o hub compartilhado do Rust;
  a vida da sessão limita o produtor de estado. O condutor lê os mesmos fatos em processo.
  Grupos consultam fase e promoção em processo, sem `POST /internal/orq/*`. Os leitores puros
  (estado, plano, execuções e watchdog, papéis, markdown, triagem, identidade da sessão) e o espaço
  das provas (`orq-storage`) moram no crate `crates/hangar-orq`, que o servidor reexporta.
- O motor da orquestração é Rust (`hangar-server orq`, crate `hangar-orq`); o `orq.py` foi
  removido. O roteador da skill (`skills/orquestrar/scripts/orq`) chama o `hangar-server orq`
  direto, o vigia consulta `hangar-server orq-info`, e a preparação read-only usa o mesmo envelope
  do lançador Rust. Nenhum consumidor mantém uma segunda implementação dos leitores.

As portas do Python preservam autenticação e transporte em um sentido. Falha no Rust é erro
visível; o modo `python` não oferece os controles migrados. Os módulos Python correspondentes
foram apagados. Transcript, classificação de estado e entrada geral de Pi/omp/Kimi continuam
fora deste recorte. O protocolo interno foi elevado de 90 para 91 nos dois lados.

A prova usa sessões e pastas descartáveis, sem enviar prompts a um LLM. Os contratos incluem
efeitos em disco e no terminal, erros HTTP completos, cache por mtime, Unicode, exclusão entre
escritores e comportamento do `Path`/`PATHEXT` no Windows. Medições de drivers isolados não
demonstram ganho na interface; esta migração não afirma melhoria perceptível de desempenho.

## Sessão filha ligada a quem a abriu

(18/10/2026.) Origem: o Orchestrator-V2 do T3 Code (`~/Projetos/t3code`,
`apps/server/src/mcp/toolkits/orchestrator/`), em que o agente pai chama `delegate_task` noutro
provedor e vê "N subagents · X working". O código dele não é aproveitável (orquestrador inteiro em
Effect-TS, ~69 mil linhas); a ideia sim, e o Hangar já tinha quase tudo: `new_session` noutro
provedor, grupos e recados. Faltavam quatro coisas, que entraram assim.

- **Ligar é escolha, não padrão** (até 16/12/2026): [superado](superado.md#ligar-é-escolha-não-padrão-1810-a-16122026),
  substituído pelo item seguinte.
- **Filha por padrão (16/12/2026).** Pedido do dono: "quando 1 thread abre outra, ela deveria abrir
  como filha" e "se não tem relação ele não deveria abrir como filha"; decidido no Hangar, não no
  plugin que abre sessões. `link` virou tri-estado (`Option<bool>`): omitido com `creator`, liga; `true`
  continua estrito (`link_error`, saída 1 no `hangar-send`, erro no MCP); `false` nunca liga. O padrão
  só liga onde cabe e abre solto sem erro onde não cabe, porque quem não pediu a ligação não deve ver
  falha por ela: convidado, `bench_env`, criadora ou nome `srv::`, criadora em grupo `orq` ou que
  conduz orquestração viva (o grupo `orq` recusa filha), grupo da criadora com convite, convidado ou
  par de fora (a filha ficaria visível a essa pessoa pelo `grant_members`; conferido só nesta máquina,
  sem rede, porque toda abertura padrão passa por ali: o grupo cuja dona é outra máquina conta como
  visto), grupos ilegíveis, e a identidade do `hangar-send` que só saiu do cliente tmux anexado
  (palpite: vai `link: false`, como o `--pair --link` recusa). O `pair` que falha não vira
  `link_error`, mas volta à criadora em `avisos` da resposta (o agente que abriu precisa saber que a
  resposta final não volta sozinha nem há `child_status`), distinguindo a recusa ("abriu solta") da
  ligação que não se confirmou (resposta perdida ou `erro_link_registro`, o registro do retorno não
  gravado). As exceções do item anterior ficam assim: a voz e o app não mandam
  `creator`; o árbitro da `orquestrar` abre executor e revisor antes do `--pair --orq` e por isso abre
  com `--no-link`; o conserto de aviso (`notice_actions`) tem retorno próprio e vai com `link: false`;
  o corpo encaminhado a outra máquina leva `link: false`, para lá não ligar de novo. `servidor::nome`
  sem `link: true` continua indo direto para lá, solto: pelo servidor daqui (o caminho do `--link`),
  sessão em grupo `orq` ou convidada seria recusada (`placement_not_here`, pelo `local_only` da
  escolha de máquina) e a pasta pedida viraria a do mesmo projeto lá. A filha noutra máquina pelo
  padrão nasce pela escolha do servidor (`machine: auto`, o caminho normal de uma sessão). O texto do bloco Sessões-irmãs e do `new_session` diz quando é filha (tarefa
  sua, que você passa e acompanha, inclusive a que uma skill manda abrir) e quando não é (sessão que o
  usuário pediu para ele usar, num assunto que você não acompanha: `link: false`/`--no-link`).
- **O vínculo mora no arquivo de grupo da filha (`linked_by`), não no `SessionSpec`.** O spec não
  é legível por nome para Claude com terminal, Pi, omp e Kimi, e não acompanha rename nem saída do
  grupo. No sidecar, `linked_by` vale só com o pai entre os `peers`, o pai sair o apaga
  (`plan_leave`) e o rename do pai o leva junto.
- **Ligar não injeta protocolo de grupo.** A primeira versão o mandava a quem entrava: com o pai
  sozinho, o pai também recebia, e na filha o texto entrava na fila como segundo turno, depois do
  `initial_prompt`. Aí a última mensagem do usuário antes da resposta final era o protocolo, e o
  retorno nunca disparava. O hook do `SessionStart` (`pair_hook.py`) também pula a filha ligada.
- **Só o dono liga, nunca em `orq`.** Convidado mandando `creator=<sessão do dono>`
  viraria filha dela e receberia recados do dono: 403 antes de abrir. A criadora é sempre desta
  máquina: criadora `servidor::nome` é 400 `erro_link_remoto`.
- **Filha noutra máquina (27/11/2026, com o [balanceamento](#balanceamento-de-sessões-entre-máquinas-27112026)).**
  A filha pode nascer noutra máquina (`servidor::nome`, `machine` ou a escolha automática). A
  abertura lá vai sem criadora, e a máquina do pai faz a ligação depois, pela federação: o registro do
  grupo leva `links` (filha → pai, os dois `srv::nome`), só para as máquinas de uma das pontas (a
  versão antiga recusaria o campo), e a máquina da filha grava `linked_by = "<id A>::pai"` no
  sidecar dela; a do pai grava `linked_children`. O retorno roda na máquina da filha e entrega pela
  `/input` do pai lá, assinado `[de: <id B>::filha]`, com a mesma fila e o mesmo prazo de 2 h; o
  homônimo daqui não passa por pai. O `interrupt` vai a `POST /api/sessions/{name}/linked-interrupt`
  na máquina da filha, que confere `linked_parent` no arquivo de grupo de lá antes do `/interrupt`.
  Desfazer (pai sai ou morre) passa pela fila em disco do grupo entre máquinas. Pai com filha ligada
  noutra máquina não adormece (`session_sleep` só via as filhas daqui), e grupo ilegível também o
  segura.
- **`interrupt` em vez de controle livre.** Mapeia na rota `/interrupt` que já existe e só passa
  com `linked_by == quem chama` e quem chama entre os `peers` da filha.
- **Sem "esperar" bloqueante.** No T3 o `delegate_task` pode travar até a filha acabar. Aqui a
  tarefa leva de minutos a horas, a chamada MCP estoura o tempo, e o pai preso em "trabalhando" não
  atende ninguém. O recado já acorda o pai parado; faltava só ele chegar sem depender da filha
  lembrar de mandar.
- **Resposta final durante o turno do pai (12/12/2026).** Nove respostas automáticas esperaram
  de 5 min 7 s a 23 min 44 s na fila de um pai Codex sem terminal. Dois recados explícitos
  entraram no mesmo turno enquanto as respostas ainda esperavam. O diário registrava o aceite
  pela fila e o histórico só mostrava as respostas depois de orientar cada uma à mão.
  A entrega usa o modo "Na conversa" do próprio pai, que escolhe como receber sem cortar o
  trabalho. A fila continua responsável pela entrada se a orientação não puder sair.
- **Retorno automático, com freios medidos na revisão.** A resposta volta quando a filha está
  parada há 20 s e a última mensagem do usuário é `[de: <pai>]` ou o pedido inicial (turno que você
  deu na filha não volta). A identidade da resposta é gravada em `~/.hangar/link-returns.json`: o
  `last_reply_at` da lista cai no mtime do transcript, e escritas depois da resposta (`pr-link`,
  `turn_duration`, reabertura) faziam a mesma resposta parecer nova. O `storm` do grupo (5 em 60 s)
  nunca segurava um vai e volta pai↔filha, porque cada volta leva ao menos 20 s; o limite é
  próprio, por filha, numa janela de minutos. Turno interrompido ou terminado em ferramenta não
  volta. Só Claude e Codex: de Pi, omp e Kimi o Rust só tem o `last_reply` cortado.
- **A assinatura interna da lista não conta como app aberto.** `set_owner_clients` é o que o Python
  lê para decidir push no celular: contar o vigia ali cortaria a notificação. Ela entra como
  convidado no contador do `ListHub`, mantém o produtor girando e só existe enquanto houver filha
  ligada que possa devolver.
- **A linha "N subagentes" é calculada em cada cliente, não é mod.** Mod só existe em sessão Claude
  (`AbovePrompt` do plugin); o pai pode ser Codex, Pi ou Kimi. A lista já traz estado, provedor,
  modelo e `last_reply` de cada filha (`SessionRow.linked_by`).

## Filhas ligadas: pergunta ao pai, Parar só na sessão e pai que fecha (27/11/2026)

Origem: a comparação com o orchestration-v2 do T3 Code (`~/Projetos/t3code/apps/server/src/orchestration-v2/`):
`DelegatedTaskQuestionReactor.ts` leva a pergunta da tarefa delegada à conversa do pai, e
`ThreadManagementService.ts:1743-1810` (`stopDelegatedTasks`) para a árvore de filhas junto com o
pai. Medição nas conversas desta máquina, 30 dias (scripts em `/tmp/analise-t3/`): 43 filhas ligadas
contra 3 583 chamadas do subagente nativo (`Agent`); em 15 das 43 o pai esperou com `sleep` (68
vezes); 15 de 29 filhas mandaram a resposta final por recado à mão, além da que já voltava sozinha;
26 de 29 rodavam em `bypassPermissions`; `AskUserQuestion` apareceu em 4. A filha que travava numa
pergunta ficava parada até o dono abrir a conversa dela, e parar ou fechar o pai não alcançava
ninguém.

- **Texto de quando delegar no pai, linha curta na filha.** O pai lê o texto (marca `Delegar:`,
  `hangar_delegation::guidance::MARKER`) na descrição do `new_session`, no `help.txt` do
  `hangar-send` e no bloco do `CLAUDE.md`; o teste confere só a marca, porque cada superfície quebra
  linha de um jeito. A filha recebe `guidance::child_prefix` no começo do `initial_prompt` só nos
  provedores com retorno automático (`link_return::returnable`: Claude, Codex e Antigravity). Pi, omp e
  Kimi ficam sem a linha: ela manda não responder por recado, e nada voltaria sozinho ao pai. Não no `SessionStart`: o `link_child` grava o `linked_by` depois de o processo subir, e
  o hook pode rodar antes. Sem `initial_prompt`, nada: um segundo turno quebraria o retorno (a última
  mensagem do usuário deixaria de ser o pedido do pai). O resumo e o título tiram a linha
  (`without_child_prefix`).
- **`child_status` lê pela rota `/history`.** Devolve estado, pergunta aberta e a resposta final
  inteira em páginas de `MAX_CHARS` (`offset`/`next_offset`), o mesmo turno que o retorno lê; o pai
  deixa de esperar com `sleep`. A página leva `answer_key`, a identidade da resposta: pedida com ela
  depois de a filha responder outra coisa, volta `child_status_cursor_expired` em vez de juntar pedaços
  de duas respostas. `returned` só conta o texto: o aviso de que a resposta não voltou (limite, turno
  sem texto) grava a mesma chave com `returned_notice`. O `interaction_id` é o de `open_interaction`,
  o mesmo do aviso e do `/answer`. `sessions` ganha `linked_by`, `question` e `orphaned_from`; chamada
  de sessão de convidado com login lista só as sessões que ele alcança, sem nome das outras.
- **Pergunta encaminhada uma vez por `interaction_id`; menu e permissão só avisam.** A vigia do
  retorno (`groups/link_return.rs`) manda `[de: <filha>]` ao pai depois de 20 s de pergunta aberta,
  com teto por filha em 10 min. Só `InteractionKind::Question` (o `AskUserQuestion`) traz "Responda com
  child_answer"; a chave gravada (`asked_key`) é o ID, e um ID novo para a mesma pergunta vai de novo
  porque o pai precisa dele. Menu da TUI, aprovação de plano (`plan:<id>`) e permissão são do dono: o
  aviso não cita o ID e a chave é o texto, então não se repete, e o `child_answer` recusa com
  `erro_permissao_do_dono`. No Claude com terminal todo menu é `Menu`, inclusive "Do you want to
  proceed?". Interação resolvida com o aviso ainda na fila do pai tira a linha dela
  (`asked_queue_id`); pai ocupado ou acordando mantém a linha registrada e tenta de novo em 30 s.
  Gravação do registro que falha guarda a linha na memória da vigia, para o cancelamento ainda achá-la.
  Interação fechada leva junto o `asked_key`: senão, depois de um reinício, o próximo pedido de mesmo
  texto seria dado como já avisado.
  Tipo ilegível (vínculo da conversa ainda por ligar logo ao subir) espera mais `KIND_GRACE` (60 s)
  antes de virar aviso ao dono: o aviso não se refaz como pergunta depois. `[de: …]` e não
  `[painel: …]`: o painel diz "não responda".
- **`child_answer` passa pela `/answer` com o `interaction_id` do aviso.** Codex com terminal não
  informa quem resolveu: a resposta sai "enviada, sem confirmação" e não se tenta de novo.
- **Pergunta respondida na filha chega ao pai, pela chamada (28/11/2026).** Caso: o pai `x-respostas`
  (Claude sem terminal) repassou ao dono, num `AskUserQuestion` próprio, a pergunta de
  `site-hangar-atualizar`; o dono respondeu na filha e o cartão do pai ficou aberto (recado não entra
  com pergunta aberta). Respondido depois no pai, o `child_answer` voltou `erro_interacao_desatualizada`,
  o pai mandou a resposta por recado e a filha a leu como conflito e perguntou de novo.
  - A pergunta é identificada pelo `tool_use_id` da chamada, não pelo `interaction_id`, que nasce outro
    ao reabrir: a mesma chamada com ID novo é a mesma pergunta, avisada de novo com o ID novo. A chamada
    vem do `control_request` (sem terminal) e do registro `.hangar-askq/` na revisão em que a pergunta foi
    publicada (com terminal), e vai à linha em `ask_form.tool_use_id`, junto com `ask_form.source`. A
    pergunta segurada pelo plugin traz a chamada no ID do pedido (`ask:<chamada>`), e a marca vem do registro
    do hook só quando ele é da mesma chamada.
  - O aviso pede, para repassar ao dono, `AskUserQuestion` com `metadata {source: "hangar-child:<chamada>"}`
    (o dono não vê o campo), só a pai Claude, o único com essa ferramenta. Sem a chamada conhecida (Codex) a
    linha não sai, e nada é contado ao pai.
  - `asked_call` no `link-returns.json` guarda a chamada do aviso que chegou ao pai. Aviso recusado de vez,
    ou tirado da fila antes de entregar, não a grava: o pai que não leu a pergunta não ouve como acabou.
  - O fim só vale com o resultado da chamada no transcript da filha: resposta (até 1 000 caracteres),
    "resposta omitida" com item `isSecret` (ou a chamada fora da janela lida), e "encerrada sem resposta"
    para recusa, Esc ou interrupção (`is_error`, ou o envelope da CLI no começo do resultado: "The user
    doesn't want to proceed with this tool use", "[Request interrupted by user").
    Sem resultado não houve fim: a vigia espera 10 min e solta o registro calada. O fim lido fica guardado
    na vigia até o pai ouvir: com o pai ocupado, a filha que segue trabalhando tira o resultado da janela
    lida. Outra pergunta aberta (de chamada conhecida e diferente) no lugar da avisada tem `SETTLE` para a
    avisada ser contada antes; depois o aviso novo sai, e a avisada segue sendo resolvida à parte.
  - O `child_answer` grava uma marca em `parent_answers` antes da rota (falhou a gravação, não responde),
    uma por tentativa, com o `interaction_id` e a chamada quando o aviso já está gravado; a conclusão da
    tentativa confirma ou tira só a marca dela, numa tarefa própria que sobrevive ao cliente MCP que corta a
    chamada. Só o que prova que nada chegou à pergunta tira a marca (`erro_interacao_desatualizada` = o dono
    respondeu antes, ID sem identidade, corpo recusado, porta ocupada); o resto, falha depois da escrita
    inclusive, confirma. Marca com a rota ainda rodando segura sem prazo; a de antes de um reinício, por
    até 120 s. O aviso
    entregue que o registro não gravou fica na memória da vigia, que repete só a gravação.
  - Com pergunta de repasse aberta no pai, o servidor a responde pelo `/answer` com o `interaction_id`
    publicado, em texto livre, e grava a mesma marca no registro do pai como filha: o avô não ouve isso como
    resposta do dono. Múltipla escolha pelas teclas do terminal não tem prova de que o texto livre entra e
    recebe o recado; sem terminal e pelo plugin, entra. Sem pergunta de repasse, vai
    `[de: <filha>] a pergunta (interaction_id …) foi respondida pelo dono na filha: … Não responda nem
    repita.` pela entrega normal. Nunca casar pela redação da pergunta.
- **Pergunta repetida e resposta sem a tool (28/11/2026).** Caso: o pai `telemetria-anonima-hanagr` (Claude com
  terminal, aberto antes de a tool `child_answer` existir) recebeu a pergunta de `telemetria-contexto`, respondeu
  por recado, que ficou na fila com a filha parada na pergunta; a atualização reiniciou o servidor, a mesma chamada
  voltou com outro `interaction_id`, o pai a tratou como nova, interrompeu a filha e mandou o recado de novo. A
  filha recebeu as duas respostas.
  - O aviso da chamada já avisada (`asked_call` igual ao `tool_use_id` aberto) com outro ID diz "a mesma pergunta
    já avisada, ainda aberta, agora com interaction_id …" e pede a resposta pelo ID novo, decidido pelas marcas do pai
    (`parent_mark`): sem marca, "nenhuma resposta a fechou (recado não responde pergunta)"; com marca confirmada, "sua
    resposta anterior não a fechou"; com a rota da resposta ainda à espera, o aviso espera. Nunca diz para não
    responder: a pergunta segue aberta, e quem desiste deixa a filha parada. Aviso gravado sem a chamada (servidor de
    antes do `asked_call`) não tem como ser reconhecido e sai como pergunta nova.
  - `hangar-send --responder <filha> <interaction_id> <resposta...>` responde pela rota
    `POST /api/sessions/{name}/child-answer` (`{interaction_id, replies}`), montada no roteador do MCP: a
    rota resolve quem chama pelos mesmos cabeçalhos da tool (`X-Hangar-Key`, `X-Hangar-Pane`, `X-Hangar-Session`,
    pelo `Tools::caller`), nunca por campo do corpo, e chama as mesmas `answerable_child`, `kind_refusal` e
    `answer_child` (recusas, menu e permissão do dono antes de montar respostas, marca em `parent_answers`,
    `/answer` numa tarefa própria). O CLI recusa a identidade que só sai do cliente tmux anexado.
    A rota monta as respostas pelo formulário da linha (`ask_form`, ou as opções da linha): `N`/`N,M` escolhe
    opções contadas de 1, `texto:…` é texto livre no campo depois das opções; sem o prefixo, só texto sem
    algarismo vira texto, e `1 3` ou `opção 2` volta `answer_reply_invalid` em vez de ir calado como texto; item
    sem opções só aceita texto. O montador é puro e mora em `hangar-delegation::answer`; o servidor só liga a rota.
    Recusa sem código vira `answer_refused`; `groups_unavailable` e `group_file_unreadable` são 503. ID diferente da pergunta aberta na linha volta `erro_interacao_desatualizada` antes de qualquer
    envio. Toda resposta leva `maybe_sent` (`answer_maybe_sent` para o que a `/answer` devolveu): o CLI sai 1 só
    quando nada saiu, 0 só com `ok` ou "enviada, sem confirmação", e 4 ("pode ter saído, não repita") no resto,
    inclusive sem resposta no prazo e resposta acima do teto do corpo.
  - Todo aviso de pergunta leva a linha `Sem a tool child_answer: hangar-send --responder …` e diz que pergunta de
    senha ou token fica com o dono, na filha.
- **Parar para só a sessão.** O `/interrupt` não alcança filha ligada, e o `cascade=1` de cliente
  antigo é ignorado; a tool `interrupt` para só a filha nomeada, sem as netas. O dono não pediu o
  Parar em cascata e o tirou (27/11): a filha segue o trabalho dela quando o pai para; quem alcança as
  filhas é o fechamento do pai, que pergunta antes. Sessão adormecida ou estacionada
  responde sem turno sem acordar. O nativo e o Expo só devolvem ao campo a mensagem ainda não mostrada
  depois do Esc confirmado: com falha ela segue onde estava.
- **Fechar o pai interrompe as filhas e as mantém abertas (4B).** Só no fechamento do dono: o
  convidado alcança a sessão, não a árvore dela. Só depois de a morte do pai ser
  confirmada: com o kill falho, nada muda nelas. As descendentes são lidas antes do fechamento (o de
  Pi/omp/Kimi sai do grupo por dentro, e a saída apaga o `linked_by`) e interrompidas depois dele. A
  árvore sai de `cascade::plan`, em largura, até `MAX_DEPTH = 3` níveis e sem voltar a quem já apareceu
  (vínculo em ciclo termina); sem turno conta como parada, e adormecida ou estacionada não acorda.
  Arquivos de grupo ilegíveis não seguram o fechamento: vão ao diário (`rust.link_cascade_failed`) e ao
  `warning` do fechamento (`linked_children_unchecked`, código `groups_unavailable`), porque as filhas
  podem seguir trabalhando e a tela precisa dizer que não foram conferidas; o
  Pi/omp/Kimi que some sozinho só marca, como a varredura. A filha que não parou volta no `warning` do
  fechamento (`linked_child_not_stopped`), em todo agente do pai: é o campo que os clientes leem. Toda saída do grupo grava a marca em
  `~/.hangar/link-orphans.json` (`hangar_delegation::orphans`): o DELETE (dono ou convidado), a
  limpeza de Pi/omp/Kimi, o `DELETE /pair` e a varredura de membro morto, que é quem tira o pai que
  morreu sozinho. A saída que falha depois de valer (o contrato que não foi para o arquivo) marca as
  filhas que já perderam o vínculo; a desfeita não marca nenhuma. A marca é só o rótulo da linha: a
  falha ao gravá-la ou tirá-la vai ao diário (`rust.link_orphan_failed`), nunca ao aviso da tela. A linha leva
  `orphaned_from`, e os clientes mostram "sem pai · era de <pai>" em toda lista e barra (linha, trilho, abas, bandeja, busca;
  no Expo, a linha, o chip e o trilho do tablet). A marca sai quando a filha fecha, é
  religada, some da lista ou nome reusado abre outra vida; rename a leva junto. Pela tela, fechar um
  pai com filhas abertas pergunta "fechar também as N filhas?".
- **Sem teto de recados pai↔filha.** Nenhum laço medido nos 30 dias; o `storm` do grupo e o teto do
  retorno já seguram a tempestade.

## Aviso na tela só para ação que falhou ou bloqueio real (20/10/2026)

(Branch `fix/session-recovery-and-alerts`, plano
[`2026-10-20-session-recovery-and-alerts.md`](../superpowers/plans/2026-10-20-session-recovery-and-alerts.md).
A religação ao mesmo cano, que tirou da tela a queda da ligação, está em
[harnesses.md](harnesses.md#religação-ao-mesmo-cano-vivo-e-avisos-fora-da-tela-20102026).)

**O que ele viu.** "Estado talvez velho: o servidor não respondeu o que o plugin da sessão disse —
runtime_binding" numa sessão de outra máquina, que sumiu ao mandar mensagem; "lista desatualizada"
laranja que aparece e some; avisos que piscam ao enviar.

**Critério (decisão 5 do Jefferson).** A tela mostra erro só quando uma ação da pessoa falhou,
dizendo por quê (troca de sessão, mensagem não entregue), ou quando há bloqueio real que pede a
pessoa (processo morreu de fato, login expirado, cota). Falha interna de acompanhamento, dado velho
ou condição que some sozinha ou com o uso normal vai ao log e ao diário de uso, com detalhe para
investigar, e não vira faixa, anel ou linha laranja. Não é esconder falha: a regra "leitura que não
vem é problema, nunca estado inventado" continua, só o destino do registro muda. Também não é
apagar avisos em bloco nem trocar a frase.

**Onde.** Uma classificação, `problem_gate::diagnostic(code, state)`, e os dois portões de saída
que já existiam: `gate_problem` (`side.rs`, conversa) e `gate_problems` (`list/bridge.rs`, lista).
O código de diagnóstico sai da saída na hora, sem o prazo de 3 s (`HOLD`), fica no estado interno
(a lista ainda usa `list_capture_failed` dentro do servidor) e vai ao diário como
`rust.problem_hidden` (uma vez por minuto por sessão e código) mais `tracing::warn` com o detalhe,
porque o diário não aceita texto livre. O `Shown` da lista nunca guarda diagnóstico. Dois ajustes
nos produtores, sem os quais o filtro apagaria aviso de tela: no `Monitor` e na lista, código de
tela vence diagnóstico (antes, fatos indisponíveis tapavam um `terminal_input_*`); e o
`runtime_falhou` deixou de embrulhar falhas de acompanhamento, que ganharam código próprio na
origem. Cada causa de `list_error` vai ao diário (`rust.list_failed`). O modo `python` não mudou e
segue publicando os códigos antigos.

**Classificação final** (conferida em `problem_gate.rs`):

| Destino | Códigos |
|---|---|
| Diário, fora da tela | `state_facts_unavailable` (inclui o detalhe `runtime_binding` do "Estado talvez velho"), `terminal_observacao_falhou`, `permission_observe_failed`, `list_facts_unavailable`, `list_capture_failed`, `list_runtime_unavailable`, `list_runtime_absent`, `list_orq_unavailable`, `codex_sem_conexao`, `state_feed_binding_unavailable`, `runtime_absent`, `state_feed_invalid`, `codex_control_lost`, `cano_reconnect_stopped`, `cano_protocol_invalid`, `claude_sidecar_absent`, `opencode_chat_behind`; `interacao_indisponivel` fora de `awaiting_input` |
| Tela | `headless_processo_caiu`, `headless_caiu`, `headless_nao_subiu`, `headless_sem_login`, `headless_sem_resposta`, `headless_turno_erro`, `codex_sem_login`, `codex_hooks_nao_aprovados`, `codex_limite_uso`, `codex_headless_nao_subiu`, `limit_switch_no_room`, `limit_switch_failed`, `limit_switch_no_target`, `codex_conversa_nao_abriu`, `codex_abertura_falhou`, `codex_prompt_bloqueado`, `codex_turno_cortado`, `terminal_clear_not_applied`, `terminal_input_*`, `runtime_falhou` (app-server morto e demais origens, como `queue_io`), `codex_esforco_nao_aplicado`, `headless_delivery_stalled`, `transfer_record_unreadable`; `interacao_indisponivel` em `awaiting_input` |
| Evento `list_error` | continua emitido; o cliente só o desenha com a lista vazia ("Sem resposta de {servidores}"). Com linhas na tela, nativo não mostra "Lista desatualizada" e PWA/Expo não marcam o servidor com erro; o PWA e o Expo registram no diário |

`codex_esforco_nao_aplicado` fica na tela porque a escolha de esforço da pessoa foi recusada e não
volta sozinha. `headless_delivery_stalled` é novo: mensagem da pessoa esperando há mais de 60 s com
o cano vivo e sem conexão; os três clientes o mostram na mensagem presa com Reabrir. Com a
queda da ligação tratada como religação, `runtime_falhou` + `cano_closed` com o cano vivo deixou de
existir; com o cano morto virou `headless_processo_caiu`.

**Perguntas fechadas por ele.** P1: `interacao_indisponivel` vai à tela só com a linha em
`awaiting_input`, porque só ali a pessoa precisa responder; no resto, diário. P2:
`codex_sem_conexao` vai ao diário (a faixa com Reiniciar saiu). P3: `limit_switch_no_target` fica
na tela.

**Clientes.** Nenhum desenha estado "reconectando". O nativo, na tela antes da conversa, mostra a
frase traduzida do problema, nunca o código cru.

**Fechamento pelo Connect.** O `DELETE` de Claude que chega pela 8768 deixou de fechar pelo nome no
Python (que apagava o sidecar e matava o cano com o ator do Rust aberto, o caso `ipad-prova`) e vai
ao Rust por `POST /__hangar_server/claude/<nome>/close`, com cliente, pedido e origem de quem pediu
para o diário. A saída do grupo desse fechamento fica no Python, que lê a fase do `orq` antes, para
o Rust não perguntar de volta numa chamada dele. O Reabrir de Claude pela 8768 vai a
`POST /__hangar_server/claude/<nome>/recarregar`. 421 segue no Python; Pi, omp e Kimi fecham lá.
Contrato interno 85 → 86 depois de juntar a `main`, que já estava em 85 (`RUST_SERVER_PROTOCOL` e
`INTERNAL_PROTOCOL`).

## Reserva pré-aquecida da nova conversa do Claude (22/10/2026)

**Regra.** Enquanto a tela de nova conversa está aberta com Claude sem terminal, o cliente pede
(`PUT /api/sessions/prewarm`) que o Rust mantenha um processo do Claude Code já subido, a
**reserva**; no `POST /api/sessions` com `prewarm` a reserva vira a sessão. Ela passa pelo mesmo
`resolve_open`, pelo mesmo começo do `launch` (login, trava da conta, reconciliação da conta) e pelo corpo do
`launch_if_needed`, mas não grava sidecar até a adoção: fica fora da lista. Adoção só com a mesma
impressão (hash do argv e do ambiente sem identidade, calculado com o id de conversa da reserva),
o mesmo nome, a conta logada, a mesma `config_marca`, a mesma pasta e sem worktree; qualquer
diferença descarta a reserva e a abertura segue fria. Falha de reserva não aparece na tela.

**Medição.** Pasta vazia, conta claude-200-05, `claude -p` stream-json com o argv da abertura sem
terminal: envio → `system/init` frio 2,37 / 2,43 / 3,74 s (`opus`, `opus[1m]`, `default`); com o
processo aberto 8 s antes, 0,18 s. No caminho real (cano + `initialize` do ator, prova
`examples/prewarm_probe.rs`): ator conecta → `system/init` quente 205 / 216 / 197 ms contra frio
2744 / 5410 / 3950 ms; o custo frio está no `initialize`, que espera o Claude terminar de subir
(MCPs e hooks). Sem entrada o Claude roda os hooks de SessionStart e espera, sem chamar a API: a
reserva não gasta cota.

**Por que assim.**
- O ambiente do processo leva nome, chave e token do plugin desde o spawn: chave, id e nome da
  reserva já são os definitivos (o nome segura um `NameClaim` marcado como reserva, que a abertura
  sem reserva ignora e descarta em vez de virar `x-2` ou 409).
- Esforço só muda em processo vivo por `/effort`, que conta como turno: em vez de ajustar o
  processo, qualquer troca de escolha descarta a reserva e o cliente pede outra (600 ms parado).
- `kill_orphans` só existe no Linux: cada reserva grava um recibo em `~/.hangar/prewarm/` e a
  subida do servidor limpa tudo em qualquer sistema; a saída limpa descarta as vivas.
- Vida: renovação a cada 30 s, expira em 90 s sem renovação e em 10 min no máximo (configuração
  velha); 1 por tela (`client_id`), 3 por servidor.
- Conta sem login (`erro_conta_sem_login`): o cliente para de pedir naquela conta até a pessoa
  escolher outra ou sair da tela e voltar; no nativo, confere de novo a cada 5 min, porque o login
  costuma ser feito no terminal com a tela aberta. Sem isso o nativo renovava a recusa a cada 30 s (797 vezes
  num dia numa máquina Windows, telemetria de 02 e 03/12/2026), e cada pedido também gravava
  `open_quota_unknown`, porque o `resolve_open` lê a cota antes de o começo da abertura recusar o
  login. O PWA e o Expo (`PrewarmReserve`) já esperavam o corpo mudar depois de qualquer 4xx.
- O cano descarta o que o Claude emite sem cliente: não há estado "pronta"; adotar cedo só ganha menos.

**Rastros.** O descarte mata o grupo do processo (~55 ms) e apaga o jsonl só se não tiver linha
`type:"user"`, `.hangar-active`, `.hangar-state`, `.hangar-prompt`, `claude-customizations/<sid>` e
o recibo. O Arquivo e o relatório de uso ignoram conversa sem mensagem do usuário. Ficam, como em
qualquer sessão: `session-env/<id>/`, `.caveman-sessions/<id>.mode` e o servidor de fundo do MCP
`codegraph`, que roda em sessão própria por pasta e é reaproveitado. Cada reserva descartada
repete os hooks de SessionStart da conta.

## Faixa `stats` no hub do Rust (23/10/2026)

Antes, cada conversa aberta de Claude ou Codex tinha no Python um `stats_pump` relendo o transcript
a cada 1 s pela conexão interna, e a medida exata ia e voltava: o ator do Rust a publicava em
`/runtime/events`, o `live_rate` do Python a guardava por nome, e o hub sobrepunha a do plugin. Agora
o `crates/hangar-runtime/src/stats.rs` dobra o mesmo arquivo (porte das contas de Claude e Codex do
`stats.py`), um produtor por ligação do hub, acordado pelo observador do arquivo e por um tique de
1 s (a medida exata chega fora do arquivo). Os acumuladores são compartilhados por (provider,
caminho), com os 16 soltos mais recentes guardados para a reabertura. A medida exata (plugin e canal
`rate` do ator) mora no `RateStore` por vida (chave, geração e conversa). A conexão interna descarta
o `stats` que um Python antigo ainda mande (`stats_python_leak`). O `stats.py` fica para o `/events`
do Python (Connect, convidado pelo Python, modo `python`) e para o consumo da orquestração.

Diferenças aprovadas: o Rust conserta S1 (conta que recomeça sem chamada publica `null` e a faixa
velha sai), S2 (o uso de uma mensagem conta uma vez mesmo com uma linha de subagente entre os
blocos), S3 (horário que volta para trás não conta nem puxa o relógio), S5 (cheio de ferramentas
sem resultado, sai a mais velha; o Python parava de contar ferramenta para sempre), S6 (medida por
vida, não por nome) e S8 (a medida do Claude sem terminal confere a vida como a do com terminal).
Copia o Python em S4 (sem resposta no transcript, a medida exata vale) e S7 (a 1ª resposta medida do
Codex substitui a média do transcript).

Paridade: 51 casos gravados executando o Python (`backend/tests/fixtures/contract/gen_stats.py`,
formatos do `test_stats.py` e transcripts versionados, inteiros e em três pedaços) saem iguais no
Rust, campo a campo. Diferencial em 174 transcripts reais desta máquina (114 Claude, 60 Codex, os
mais recentes, conteúdo fora do repo): 134 iguais, 40 diferentes só em `llm_ms`/`tok_s`, e as 40
iguais ao Python com só o conserto do S3 aplicado.

## Trocar o nome da sessão é do Rust (23/10/2026)

**Regra.** `POST /api/sessions/{name}/rename` é atendido inteiro pelo `hangar-server`
(`session_rename/`). O Python só autentica e repassa o que chega pelas portas dele (Connect,
convidado com conta) a `/__hangar_server/claude/<nome>/rename`; no modo `python` responde 503
`rename_needs_rust_server`. As pontes `group.rename`, `list.rename` e o `rename` de convites saíram.

**Por quê.** O rename ia do Rust ao Python e voltava ao Rust por quatro pontes (grupo, convite,
lista e fechar/reabrir no runtime). Num Claude com terminal adotado pelo Rust, o `open` que o Python
mandava era recusado (`runtime_generation`) e o rename respondia 500: seis vezes entre 22 e 23/10,
em duas sessões, nenhum rename bem-sucedido no diário.

**Como.**
- Tudo que pode recusar vem antes do primeiro efeito: `orq`, troca de agente nos dois nomes, corpo,
  nome vazio ou com mais de 64 caracteres (o teto da criação), sessão inexistente, nome novo ocupado
  por sessão do multiplexador, sidecar Claude ou sidecar Codex. A reserva do nome novo (`NameClaim`)
  e as portas de entrada dos dois nomes ficam fechadas durante a troca, e a conferência de ocupado
  se repete com elas fechadas.
- A sessão viva no runtime fecha sem matar o processo, a fila recebe `Action::Rename` na MESMA
  geração e a sessão reabre pelo nome novo (`runtime/gateway/rename.rs`): pergunta aberta,
  entregas incertas e a trava do `/clear` continuam valendo.
- Falha no meio desfaz em ordem inversa e responde com `etapa`, `codigo` e `nao_desfeito`; o que não
  voltou vai ao diário (`sessao.rename_falhou`). Antes, depois do multiplexador nada era desfeito, e
  falha de convite virava só `warning`.
- `rename-session -t =<velho>`: o `=` vale no psmux também e recusa prefixo (medido na DELPHI-02,
  psmux 3.3.8). Prazo estourado relê o nome real antes de decidir.
- Arquivo do nome novo que já existe (fila, `then`, bastão, sidecar) recusa em vez de ser
  sobrescrito. O shell escondido `term-<velho>` segue a sessão em todo modo; com `term-<novo>`
  ocupado, o velho só morre depois de tudo dar certo.

**Limite conhecido.** Status, rótulo e limite de Pi/omp/Kimi guardados por nome no Python não são
movidos: o nome novo os recalcula no próximo ciclo, e um nome velho reusado em até 20 s mostra o
status antigo. Nada novo no Python para isso.

## Chaveiro trancado no boot: o Rust detecta e o dono destranca de outra máquina (26/10/2026)

**Regra.** O `hangar-server` lê `Locked` da coleção `login` e do alias `default`
(`/org/freedesktop/secrets/aliases/default`, o do Chrome e do Slack), sempre por uma conexão ao
barramento que fica aberta, e publica o evento
`keyring` (`{state}`) na lista do dono: qualquer das duas trancada é `locked`. Não há consulta
periódica: a escuta lê ao ligar, a cada sinal do daemon (troca de dono do nome, `CollectionChanged`)
e, depois de troca de dono ou leitura que falhou, no máximo três releituras espaçadas de 2 s; fora
dela, só o desbloqueio com senha e a tentativa automática abaixo leem, cada um poucas vezes. Erro de
coleção ou serviço inexistente é `absent`; qualquer outra falha é leitura que não veio, e o último
estado fica. O
`POST /api/keyring/unlock` só aceita o token do dono, nunca é repassado ao Python e manda a senha
pelo socket de controle do gnome-keyring (`$XDG_RUNTIME_DIR/keyring/control`, protocolo do
`gkr-pam`). Senha aceita e `login` ainda trancado: reinicia `gnome-keyring-daemon.service` e
manda de novo, uma vez.

**Default trancado com o login aberto (23/11/2026).** O `default` tem a senha guardada no `login`
e só abre pelo fluxo do prompter (`Secret.Service.Unlock` e `Prompt`). Com o `login` aberto e o
`default` trancado:
- Sem senha, o servidor pede o `default` uma vez por vida do daemon, numa conexão própria que
  fica aberta (o prompt sem resposta continua vivo para quem estiver diante da tela). Antes de
  pedir, espera a tela no ambiente do `systemd --user`, que é o que o prompter ativado pelo
  barramento herda (`display_env::has_display`: `WAYLAND_DISPLAY` ou `DISPLAY` local só valem com o
  socket de pé; X de outra máquina vale), olhando a cada 5 s por até 10 min, sem ler o Secret
  Service. Leitura que falha antes do pedido tenta de novo até três vezes. Sem resposta em 10 s, o
  daemon fica marcado como preso naquela vida (a marca guarda a vida do daemon, e um daemon novo não
  a herda) e o aviso continua. Ele **não**
  reinicia o daemon: isso trancaria o `login` que o PAM abriu, mataria o prompt de quem estiver
  digitando, e o dono teria de digitar a senha do mesmo jeito.
- Com a senha (aviso do Hangar), abre o `login` e pede o `default`. Um pedido do `default` por
  vez: com o automático esperando o prompt, o do dono espera o resultado dele em vez de abrir um
  segundo prompt atrás. Daemon já marcado como preso ou sem resposta no prazo: reinicia, manda a
  senha ao `login` do daemon novo e pede o `default` de novo. O reinício é um só por pedido, e a
  resposta inteira tem 38 s (os clientes esperam 45): sem prazo para reiniciar e pedir de novo (12 s
  + 10 s), ou para pedir o `default` (10 s), para ali; sem a vez de desbloquear (outro desbloqueio
  em curso) a tempo de ao menos um pedido, desiste antes de mandar a senha. A rota ainda tem um teto
  de 42 s sobre tudo isso (as esperas de E/S têm prazo próprio, mas podem somar): passou, responde 409
  e o trabalho que segue publica o estado pelo evento. A resposta sai das duas coleções lidas no
  fim: `login` trancado, ou ausente com o `default` trancado, é 409 `keyring_unlock_failed`; só o
  `default` trancado com o `login` aberto (também sem tela) é
  409 `keyring_default_locked` ("o login abriu, mas o chaveiro padrão continua trancado"). Reinício
  que falha não decide a resposta: o daemon pode ter sido trocado, e vale o que se lê depois; sem
  chaveiro no barramento, é falha.
- Falha daqui (sem conexão ao barramento, sem runtime, erro de conexão) não é resposta do daemon:
  não gasta a tentativa automática, que volta como leitura que falhou. Leitura que estoura o prazo
  não larga a conexão: um `Get` deixado na fila de um cliente que saiu derruba o daemon.
- Daemon que já recebeu a tentativa automática: o `default` trancado à mão depois fica trancado,
  porque ela não se repete na mesma vida do daemon. Num daemon em que o `default` já estava aberto,
  trancá-lo à mão com o `login` aberto dispara a primeira (e única) tentativa.

**Por quê (23/11).** Às 08:13:42 o backend, de pé antes do login gráfico, pediu o Secret Service e o
daemon tentou o `gcr-prompter` sem display (`cannot open display`). Às 08:13:44 o PAM do sddm abriu o
`login`; o `Default_Keyring` ficou `Locked=true` e o Chrome e o Slack travaram. O servidor só lia o
`login` e não publicou aviso. `Secret.Service.unlock_sync` no daemon preso estourou 40 s; depois de
`systemctl --user restart gnome-keyring-daemon`, o desbloqueio das duas coleções funcionou.
Conferido no daemon desta máquina, com as duas abertas: o `Get` de `Locked` e o `Unlock` pelo
caminho do alias são aceitos (o `Unlock` volta com a coleção, sem prompt).

**Por quê.** Com `Linger=yes` o Hangar sobe antes do login gráfico. No boot de 26/10 a checagem de
worktree mesclada (`hangar-workspace/src/worktree_merge.rs`, `gh pr list`) pediu o token do `gh`,
que mora na coleção `login`; o daemon nasceu com ela trancada, tentou o `gcr-prompter` sem display
(`cannot open display`, 17 vezes) e o Chrome e o Slack ficaram esperando. As sessões do Claude não
usam o chaveiro (`~/.claude/.credentials.json`; o Codex está em `cli_auth_credentials_store =
"file"`): medido com `busctl --user monitor`, todo pedido `org.freedesktop.Secret.*` vinha do `gh`.

**Medição (daemon isolado, HOME/XDG_RUNTIME_DIR/barramento temporários, gnome-keyring 51.1).**
- `gnome-keyring-daemon --unlock` com um daemon de pé devolve 0, sobe outro daemon órfão e o
  `login` segue trancado, com a senha certa ou errada. Não serve.
- Socket de controle, op 1: senha errada responde 1 (negado), certa responde 0 e `Locked` vira
  `false`, também depois de três prompts falhados sem display. Não precisou reiniciar.
- O `Default_Keyring` (senha guardada no `login`) não abre sozinho sem display mesmo com o `login`
  aberto: o desbloqueio automático roda dentro do fluxo do prompter. Com o login gráfico o prompter
  existe e ele abre sem perguntar; isso não foi medido com prompter de verdade.

**Limite.** Um `default` com senha própria (não guardada no `login`) abre um diálogo na tela que
fica sem resposta enquanto ninguém digita; o servidor o trata como daemon preso, e o desbloqueio com
senha do dono reinicia o daemon e o diálogo volta no daemon novo. Numa máquina sem tela, um
`default` próprio trancado mantém o aviso, porque ele reflete o estado real e nada no Hangar o abre.
O prompt do `default` com o daemon preso e o reinício seguido de abertura no daemon
novo foram provados só pelo backend falso; o boot real ainda não foi repetido. Com o `login` aberto
pelo PAM e o daemon preso, o Chrome e o Slack esperam até o dono digitar a senha no aviso. Sem login
gráfico (`Linger`, sem tela) o `default` não abre pelo Hangar: o `login` abre e o aviso fica.

## Chave secreta do pane fora da linha de comando (26/10/2026)

**Regra.** O `new-session` real (`ProcessMux::run` em `session_open/terminal.rs`) passa o escopo
com `--description=hangar:<sessão>` e tira do `-e` toda variável terminada em `_API_KEY`, `_TOKEN`
ou `_SECRET`. Elas vão a `$XDG_RUNTIME_DIR/hangar/env/<aleatório>.env` (pasta 0700, arquivo 0600,
nome novo por subida), que o `/bin/sh -c` do pane lê e apaga antes do `exec` do agente. Recusa do
tmux apaga o arquivo; sem resposta ele fica, porque o pane pode ter nascido. Sem `XDG_RUNTIME_DIR`
ou com falha de gravação, as chaves seguem pelo `-e` com aviso no log. O argv montado por
`new_session_argv` não muda: o tmux falso dos testes e a comparação com o Python continuam vendo o
`-e` inteiro. `CP_SESSION_KEY` fica no `-e`: o `show-environment` o lê para adotar o pane.

**Por quê.** O systemd grava `Started [systemd-run] <linha de comando>` no journal do usuário a
cada escopo. Num boot, 15 linhas tinham `TYPESAFE_API_KEY`, `JEV_AUX_API_KEY` e
`HANGAR_PLUGIN_TOKEN` em texto puro. Com `--description` a linha vira `Started hangar:<sessão>.`
(medido com `systemd-run --user --scope --description=…`). O arquivo tira as chaves também do
`/proc/<pid>/cmdline` do cliente tmux e do `show-environment` da sessão.

**Limite.** Janela nova aberta dentro da sessão tmux não herda essas chaves (antes herdava pelo
ambiente da sessão). O journal antigo e as chaves já gravadas lá não mudam com isto: trocar as
chaves e limpar o journal são passos à parte.

## Reportar problema: o pacote de diagnóstico vai ao dono (27/10/2026)

**Decisão.** Configurações > Diário de uso tem **Reportar problema** nos três clientes. O cliente
manda ao seu servidor `POST /api/diag/report` (só o dono) com o texto opcional da pessoa e as
falhas recentes dele contra aquele servidor. O `hangar-server` (`diag_report/`) monta o pacote e o
envia ao worker `hangar-relatorio` (`kind: "diagnostico"`, KV `diag/<código>` por 90 dias e
e-mail ao dono); o diário inteiro dos 7 dias vai compactado num `PUT` separado, gravado pelo
worker sem decodificar (o plano Free tem 10 ms de CPU por pedido). A pessoa recebe um código de 8
caracteres para passar ao dono.

**Por quê.** Em 27/10 três casos no mesmo dia só se explicaram pedindo log por SSH ou por comando:
a fila travada depois da troca de conta numa máquina de casa (`input_unproved`), o
`runtime_unhealthy` no Windows de outra pessoa depois de uma atualização automática, e o Orientar
recusado. O diário exportado não tinha a causa e o 503 do envio não estava em lugar nenhum; nem
todo mundo que usa sabe rodar comando. "Só erros não ajudam: tem que ser ele completo" — por isso o
diário vai inteiro, com os eventos `ok` em volta da falha.

**Privacidade (invariante).** Os logs privados podem ter token, caminho, conversa e `peer_info`:
do `hangar-server.log` saem só hora, nível, a mensagem fixa e os campos `code`, `session`,
`reason`, `stage`, `kind`, `window`, `outcome`, `status`, `attempt`, `wait_s` (o `detail` fica de
fora); do log do Python, só a contagem por logger. Sessões sem `last_reply`, pergunta, opções,
linha de status nem texto de fila; contas sem `id`, caminho, assinatura de credencial nem token (vai o
`conta_id`, hash do caminho).
O `scrub` roda em cada parte do texto, antes de qualquer corte, e em cada linha do diário anexo: home e `C:\Users\<nome>`,
`sk-…`, `Bearer …`, `token=` em URL, hex/base64 longos, e-mail, `*.ts.net` e IPv4.

**Limites.** O worker usa KV: a senha de uso único do envio do diário não é atômica (dois envios
quase simultâneos com a mesma senha podem gravar os dois). O teto diário do KV conta escritas
(o diagnóstico custa 2, o diário mais 2) e, passado o teto, o diagnóstico recebe 503 em vez de um
código que não abre.

**Nome da máquina (05/11/2026).** O relatório leva o nome do computador no texto e, antes do
sistema, no campo `os`, que o worker põe no assunto. Sem ele, relatório automático só se
identificava por contas e sessões. O worker não muda: `short()` tira o que ele recusaria, então
acento some do assunto (só o texto mantém o nome inteiro) e nome sem ASCII sai só com o sistema. Os
avisos de envio manual e automático dizem que o nome vai junto.

**Envio automático:** feito para a falha de atualização, na entrada seguinte.

**Login do Claude no relatório (05/11/2026).** Um `Failed to authenticate: OAuth session expired and
could not be refreshed` numa máquina Windows sem acesso remoto não se explicou pelo diário: nenhuma
linha dizia a conta, a renovação ou o motivo dos 409 da retomada, e o `hangar-server.log` só entra
com 24 h. No CLI 2.1.318, essa frase sai do `OAuthRefreshDeadError`: o servidor respondeu
`invalid_grant`, e o CLI grava `refreshToken: ""`, `accessToken: ""` e `expiresAt: 0` no
`.credentials.json` (quando o tempo do login acabou, grava `loginEnded: "time_limit"` e a frase é
outra). Por isso reabrir com `--resume` não conserta: o processo novo lê o token apagado. Agora o
diário tem `conta.renovacao` (etapas `cli`, `janela`, `laco` e a que falhou, com tempo e código) e
`rust.claude_auth_failed`, os dois com o `conta_id` e o login como ficou no disco, sem token. O
`api.servidor` leva o `motivo` do erro. A seção Contas mostra o login e o `conta_id`, hash do caminho
que liga a conta às linhas do diário; a hora de gravação do arquivo é a hora da recusa.

**Login recusado muda a sessão de conta (05/11/2026).** A recusa chega ao vigia da troca por limite
(`session_write/limit_switch.rs`), com a fila segurada: sem terminal pelo `result` do turno, com
terminal pela lista, porque o aviso do plugin chega antes de o Claude gravar a linha. Reabrir só
resolve token velho na memória com um bom no disco, então a primeira recusa com login no disco reabre
na mesma conta e manda o recado para continuar. A segunda em 10 min, ou o login já apagado, leva a
sessão à conta logada de mais folga; a conta recusada fica fora dos destinos por 1 h, para duas contas
recusadas não revezarem sem fim. Credencial recusada (`authentication_failed`, `api_401`) guarda a
hora da recusa (`login` em `limit-spent.json`) e sai antes da hora quando a credencial da conta é
regravada depois dela com token (login refeito pela tela ou pelo `/login`, ou renovação que deu
certo): a abertura, a escolha de destino e o diagnóstico conferem isso pelo `relogin_at`. Conta
suspensa ou fora da organização espera a hora inteira, e marca juntada a um limite também. No macOS
a credencial mora no Keychain: lá a marca espera a hora. A escolha também lê o login no disco: o cache da cota mostra "lida"
a conta que acabou de perdê-lo. Sem destino, a linha mostra `limit_switch_login_lost`. Vale a escolha
de conta da pessoa: como no limite, ela é trocada e o diário registra `explicit_account`. Sessão em
motor não muda de conta.

Sem terminal, o Claude que cai sem login também chega ao vigia, pelo stderr da queda (o do ator, ou o que
o cano guardou quando ele morre antes de o Hangar achar o processo): com o Code Mode ele cai já na
partida, sem turno, com a linha da política da organização. Essa linha também aparece com a
rede fora, então só vale como recusa com o login acabado no disco (`needs_login`), como na reabertura
com terminal. Sem essa prova (login válido, arquivo ausente ou ilegível) o diário registra
`rust.claude_policy_unread`, a conta não muda e a sessão fica parada até a próxima mensagem.

## Relatório automático quando a atualização falha (30/10/2026)

**Decisão.** Atualização por pacote que falha manda o "Reportar problema" sozinha, pelo próprio
`hangar-server` da máquina, só com o consentimento dela: `~/.hangar/auto-report.json`
(`{"auto_report": bool}`, rota `GET`/`PUT /api/auto-report` só do dono). Sem o arquivo, a resposta
é `null` e nada sai. Os três clientes perguntam uma vez, na abertura, para as máquinas próprias
sem resposta (uma pergunta cobre todas), e a escolha muda na tela da máquina (nativo e Expo) ou em
Diário de uso (PWA). O servidor confere a falha na subida, a cada gravação do `estado.json` (vigia
de arquivo: quem grava é o executor, outro processo, e depois da volta o servidor de pé não o lançou)
e quando a pessoa responde "sim", sem ler o estado de tempos em tempos; manda uma vez por falha (chave
`ts|versao_para|erro`, falhas de até 24 h) e grava o código ou o erro em
`.hangar-update/relatorio.json`. Sem rede ou com o worker limitando, a falha volta a ser tentada na
próxima subida, dentro das 24 h; recusa do worker não se repete. `GET /api/atualizacao` junta ao `estado` `relatorio` (`pendente`
ou o código) e `relatorio_erro`; as telas de atualização mostram a linha e seguem lendo enquanto
está `pendente`, até 12 min. 429 do worker tenta de novo depois de 1, 3 e 7 min.

Quando um reinício não volta (a versão nova, a volta para a anterior ou o reinício avulso), o
executor grava como `update: saída`, com `scrub`, o que explica a falha sem precisar pedir mais
nada à pessoa (`update/startup_output.rs`):

- `etapas:` tempo de baixar, trocar, passos, comando de reinício e espera, o prazo e o pid de antes;
- `prova a–b s:` cada mudança no que a porta respondeu, com a causa do erro de conexão inteira
  (recusada = ninguém escutando; tempo esgotado = processo de pé e travado);
- `log:` a saída da versão nova desde antes do reinício (Windows: o `hangar-backend*.log`; Linux: o
  journal da unit), reduzida: traceback, linhas do lançador, do uvicorn e `[hangar]` inteiras; do
  Python com logger, aviso e erro inteiros e INFO só nível e logger; do `hangar-server`, a lista
  fixa de campos (INFO, só a mensagem fixa). Repetidas viram `×N`; ficam as 25 primeiras e as 60
  últimas, e quantas linhas de acesso HTTP e sem formato saíram;
- o retrato do fim do prazo: o Python que o lançador acharia, se o pacote novo tem manifesto,
  Python, `main.py` e binário, cada `python`/`hangar-server`/`hangar-cano` do Hangar (pid, pai,
  versão, idade, memória, CPU, linha de comando; Python de fora só conta), a tarefa
  `hangar-backend` (estado, última execução, último resultado, ação) ou a unit (estado, pid,
  status de saída, reinícios) e quem escuta a porta.

O lançador escreve no mesmo log `launch_start` (versão, pid) e, no Windows,
`launch_backend_started`/`launch_backend_exited` com versão, pid do Python, código e duração:
o `0xffffffff` da versão anterior parada pelo `Stop-Process` do reinício não se confunde mais com
a saída da nova. O relatório mostra as linhas embaixo da linha da falha, nas 3 falhas mais
recentes. É a única exceção ao "do log do Python, só a contagem".

**Por que tudo de uma vez (03/11/2026).** O relatório `f7rtsvcv` (Windows, 9074 → 9091) trouxe só
a linha do lançador antigo morto, e a análise parou em "falta saber se a tarefa subiu". Cada
leitura que termina em "acrescentar X para a próxima" deixa a falha sem causa: a captura cobre o
que um investigador perguntaria na primeira leitura.

**Por quê.** O relatório `5z4vw3l3` (Mayron, 30/10): toda atualização acima da `0.1.0.8589`
falhava com "o servidor não voltou depois de reiniciar", a máquina voltava sozinha, e o relatório
não tinha o motivo; só o `hangar-backend.log` daquela máquina, pedido à mão, o diria. E cada falha
dependia de alguém lembrar de apertar o botão.

**Limites.** O executor é o binário da versão de onde se atualiza, e depois da volta quem fica de
pé é a anterior: o recurso só vale quando a versão de origem já o tem. A linha de exceção do
Python pode trazer texto da conversa que o `scrub` não reconhece; ela sai porque é o motivo da
falha, e só sai com o consentimento. O consentimento é por máquina: duas telas abertas ao mesmo
tempo podem perguntar duas vezes.

## Pastas órfãs do contador de autenticação (10/11/2026)

**Regra.** Cada backend cria a sua pasta `~/.hangar/hangar-auth-*` para o contador compartilhado
e a apaga na saída limpa. Morto sem saída limpa, a pasta ficava para sempre: 72 nesta máquina em
10/11/2026. Agora cada `SharedLimiter` aberto (o do Python e o do Rust anexado) segura uma trava
compartilhada no marcador `state.alive` da pasta, aberto com close-on-exec; o kernel a solta quando
o processo morre. Na subida, fora do caminho dela, o `hangar-server` apaga
(`hangar_auth::sweep_orphans`) a pasta que cumpre tudo: nome com o prefixo, pasta de verdade (link
não é seguido), não é a do contexto atual, marcador é arquivo comum com pelo menos 6 h, e a trava
exclusiva passa sem esperar.

**O que nunca sai.** Pasta sem marcador (todas as criadas antes desta mudança, as 72 inclusive):
nada prova que o dono morreu. A pasta do contexto atual. Qualquer pasta quando o contexto
(`HANGAR_AUTH_CONTEXT`) não se lê ou a pasta atual não resolve: na dúvida fica, e a contagem vai ao
log (`auth_orphans_kept`, `auth_orphans_context_unreadable`). Marcador que não abre ou não trava
não impede o limitador de funcionar; se o marcador era deste processo e a trava falhou por outro
motivo que não "ocupado", ele é apagado, para a pasta não parecer órfã depois da folga.

**Limites.** Só Unix: no Windows o marcador não existe e as pastas seguem acumulando. Um filho
recém-criado de outro processo pode segurar o marcador por um instante; a órfã espera a próxima
subida. `CP_RUST_NO_ORPHAN_SWEEP=1` desliga, como na varredura dos canos: servidor de ensaio não
varre a máquina.

## Pastas `hangar-auth-*` sem marcador saem (17/12/2026)

**Regra.** Na subida, `hangar_auth::sweep_orphans` também apaga a pasta `hangar-auth-*` sem
`state.alive` cujo `state.json` (arquivo comum) não muda há 7 dias, em todo sistema. As demais
condições da varredura (prefixo, pasta de verdade, contexto atual, `CP_RUST_NO_ORPHAN_SWEEP=1`)
continuam. A subida passa à varredura a pasta do `HANGAR_AUTH_CONTEXT` herdado como a atual, que
nunca sai; contexto ilegível não varre nada.

**Por quê.** A regra de 10/11/2026 deixava a pasta sem marcador para sempre, e o Windows nunca
varria. Desde 16/11/2026 o Python saiu do servidor, e o Rust só anexa (`mode: "attach"`) a pasta
que um pai lhe passa: nada cria pasta nova. As antigas ficaram: 127 nesta máquina em 17/12/2026,
todas de 29/10 a 10/11, só com `state.json` e `state.lock`, e quem abre a `~/.hangar` acha que é
vírus. Os 7 dias cobrem a volta para uma versão que ainda sobe pelo Python: o contador dela muda a
cada falha de login. Antes de apagar, a varredura pega a trava exclusiva do `state.lock` (a mesma de
cada transação do contador) e a segura até o fim; ocupada, a pasta fica. Sob ela confere de novo a
idade do `state.json` e cria o próprio `state.alive` (só se ainda não existe) com trava exclusiva:
um `attach` no Unix que chegou antes já criou o marcador e a pasta fica; o que chegar depois o acha
tomado e falha como se a pasta já tivesse saído. No Windows a varredura solta as travas antes de
apagar, porque lá arquivo aberto só sai da pasta quando fecha; não foi conferido numa máquina Windows.

**Risco aceito.** Fora de uma transação o dono não segura nada na pasta. Uma versão antiga que sobe
pelo Python, viva há 7 dias sem login errado, perde o contador se um servidor novo subir na mesma
máquina ao mesmo tempo; a autenticação dela responde 503 até reiniciar. Na versão atual nenhum
processo define `HANGAR_AUTH_CONTEXT`, então nada abre essas pastas.

## Navegador remoto e contador compartilhado de autenticação (28/10/2026)

**Regra.** `GET /api/sessions/{name}/navegador` e `WS /api/sessions/{name}/nav-remoto`
são atendidos por `crates/hangar-server/src/remote_browser/`: descoberta, CDP, entrada e layout.
As portas Python só autenticam e transportam; sem Rust, HTTP responde 503 e WS fecha 1013.
Não há motor Python de reserva nem volta Rust → Python → Rust.

**Contador.** `hangar-auth` (`rlib` + `cdylib`) é a implementação comum ao `hangar-server` e ao
Python, que a chama por `ctypes` em `shared_auth.py`, sem callback HTTP. A época nasce no pai
Python; arquivo e trava conservam a contagem ao relançar o filho. Pai novo começa vazio.
Bloquear, comparar e registrar/limpar são uma transação: oito falhas em 30 s, até 512 origens.
Depois da ativação, erro de estado/ABI/época é indisponibilidade (503/1013), nunca outro contador.

**Perfis preservados.** `RequireAuthHttp`, usado pela GET do navegador e pela guarda Python,
limpa no acerto, exceto no Connect, onde token ausente não conta e acerto não limpa.
`LegacyOwnerProbe`, usado pelos portões existentes do Rust, conserva a limpeza inclusive no
Connect. WS do navegador e aliases Python não limpam; terminal e voz Rust mantêm seus perfis
próprios. O recibo assinado é vinculado ao pedido já admitido: o repasse não repete
limpeza, corpo, SSE ou upgrade, nem cria uma comparação preliminar de credenciais.

**Par de artefatos.** Biblioteca em `auth/<sha256>/`, metadado `hangar-server.auth.json`,
hashes do servidor e da biblioteca, ABI 1 e esquema 1 são conferidos antes de ativar. A DLL
carregada nunca é substituída. Se o hash da biblioteca publicada mudar, `Context.child_env`
recusa com `auth_pair_changed_restart_parent`: é preciso um pai novo. O protocolo interno é 94
nos dois lados.

**Primeira atualização Git.** Em `atualizacoes.aplicar_pendentes`, somente o motor com
`HANGAR_UPDATE_OWNS_RUST=1` renova `rust_bins`/`rust_release` já carregados quando falta a
capacidade do par. Conserva as referências do motor, o manifesto escolhido, um único fluxo de
download e o desfazer. Pacote e fluxo novo de desenvolvimento já incluem biblioteca e metadado;
falha no download do modo desenvolvedor continua sendo aviso, não garantia de instalação.

**Parada protegida.** `Supervisor.stop` espera o filho por até 120 s e retorna assim que ele
sair; os 45 s de `/cmd` são preservados. O ensaio com atraso artificial de 6 s não mede
desempenho normal; os 6,080 s da captura Python original também não são uma medição do Rust.

**Provas de escopo.** `backend/tests/test_shared_auth.py` cobre `hangar-server` e borda Python reais,
contador cruzado, recibos e biblioteca carregada; `test_shared_auth_pair.py` cobre hashes e
desfazer; `test_legacy_auth_pair_update.py` carrega os módulos antigos em pasta temporária,
troca suas fontes e conserva manifesto/download/desfazer. `test_protected_browser_shutdown.py`
cobre devolução protegida com Supervisor real; `scripts/test_cargo_pinned.py`, publicação só
após Cargo válido e conservação do par anterior quando ele falha.

**Limites.** Uso real no Linux/Windows, interface e desempenho continuam pendentes; estas provas
não encerram a migração nem os 136 itens de inventário. Não se afirma igualdade literal da
representação privada de `InvalidStatus`.

## Etiquetas de máquina e conta moram no servidor da máquina (28/10/2026)

**Regra.** A etiqueta da máquina (nome curto, ícone, cor) e a de cada conta (ícone, cor) ficam em
`~/.hangar/tags.json` da própria máquina, por `GET/PUT /api/tags` (só o dono, Rust,
`crates/hangar-server/src/tags.rs`). Os clientes recebem tudo resolvido pelo evento `tags` da
lista do dono, publicado só quando muda: `machine_id`, a etiqueta da máquina e, por `conta` da
linha, `{name, icon, color}` com o nome já cortado no `@`. Cor e ícone viajam como chave
(`slate…violet`; `laptop…cloud`; `credit-card…id-card`); `color: null` é a cor por hash que já
existia. O apelido da conta continua em `.hangar-apelidos.json`.

**Por quê.** Pedido de 28/10: ver de relance em que máquina e com que conta cada sessão roda, igual
nos três clientes. O nome da máquina vinha da lista de servidores de cada cliente, que diverge entre
eles; guardado no servidor, uma troca aparece em todos sem recarregar.

**Id único da conta.** A `conta` da linha e o `id` de `/api/credenciais` saem da mesma função
(`accounts::catalog::resolved` = `list::links::resolve_lenient`). Antes divergiam com a pasta da
conta sob link e na rota de motor com conta Codex (`canonicalize` cru, prefixo `\\?\` no Windows).

**Custo.** Um vigia (`notify`, sem recursão) acorda o evento quando muda `tags.json`, apelidos,
`engines.json`, config do Kimi ou uma pasta `.claude*`/`.codex*` da HOME com os marcadores de conta,
e um PUT o refaz na hora; só com lista do dono aberta. Sem vigia (erro do `notify`), vale a
assinatura por metadados a cada tique, avisada uma vez no log (`rust.tags_watch_unavailable`). A
lista de contas do evento e a do `/api/credenciais` saem de `accounts::credentials::listed_ids`.

**Limites.** A rota não passa pela porta do Connect (8768, Python, inativa). Servidor antigo responde
404 e fica sem etiqueta, sem aviso na tela. "Em todas as minhas máquinas" (padrão de criação no
nativo; 1M do Codex nos três) repete a gravação em cada máquina própria e diz por máquina o que não
foi aplicado: motor, conta de proxy ou Codex ausente ali conta como "não existe nesta máquina".

## Sugestão de nome para sessão com nome genérico (28/10/2026)

**Regra.** Só o nome que o Hangar deu a partir da pasta ganha sugestão: `sanitize(basename(cwd))`,
ou isso com `-N`, ou `sessao[-N]`. O servidor grava `name_auto` no `SessionSpec` na criação
(pelo padrão, porque os três clientes mandam o nome da pasta já calculado) e renomear apaga a
marca. Nome de PM, de branch, dado por outra sessão ou já trocado fica como está. Sessão antiga
sem a marca cai no padrão.

**Fluxo.** O cliente do dono, ao abrir a conversa de uma sessão genérica que já tem um pedido,
chama `POST /api/sessions/{name}/rename-suggestion` uma vez; o servidor gera o nome com o executor
da organização do ditado (`dictation::harness::run_prompt`, mesmo semáforo, trava de conta e prazo,
com prompt próprio) a partir do primeiro pedido e da branch, guarda no spec, e a linha da lista traz
`rename_suggestion` aos três clientes. A faixa "Renomear para X?" aplica a rota de renomear que já
existe; "Agora não" (`DELETE`) fica guardado. Nunca renomeia sozinho: o nome é o endereço da sessão
em recados, grupos e pares.

**Por quê.** Pedido de 28/10: sessões abertas sem nome ficavam como `hangar-2` e ninguém sabia o
que eram. Renomear sozinho foi descartado pelo usuário em favor da sugestão com um clique.

**Limites.** O modelo sai sempre do catálogo da conta da sessão (o mesmo do seletor do ditado, que
já conhece motor, gateway e prefixo de conta), porque a organização do ditado nasce desligada e a
sugestão não funcionava sem configurar. Ordem: o modelo de organização escolhido (fora do catálogo =
`dictation_model_unavailable`); no Codex, o `model` do `config.toml` da conta (perfil ativo vence o
topo) se o catálogo o oferece; o padrão marcado no catálogo (`active` do Claude); o primeiro do
catálogo. Alias fixo foi descartado na revisão: numa sessão em motor, `--model sonnet` ia ao proxy
do motor e cobrava outra credencial. Catálogo vazio = sem sugestão, e a causa vai ao diário
(`rename_suggestion_no_model`), sem aviso na tela. Cada sugestão ocupa uma das vagas do ditado e a
trava compartilhada da conta enquanto roda. Erro do executor vira 204 e registro no diário
(`rust.rename_suggestion`). O executor só roda a pedido do dono, por isso o gatilho é do cliente e
não um trabalho de fundo. Kimi, Pi, omp e Antigravity não têm executor na conta da sessão: usam a API externa
da organização quando ligada e, com ela desligada ou falhando (menos vaga ocupada), a conta Claude padrão e
depois a Codex padrão (decisão de 04/12/2026, em "Descrição da sessão no cabeçalho").

**Sugestão fraca se refaz (29/10/2026).** O modelo responde o nome e, na segunda linha, `boa` ou
`fraca` (pedido vago ou curto demais). A fraca grava `rename_weak_at` (quantos pedidos a conversa
tinha) e a linha da lista leva `rename_weak`; os clientes mostram "Pouco contexto: outra sugestão na
próxima mensagem" e pedem de novo a cada mensagem da pessoa. O servidor só refaz quando a conversa
tem mais pedidos que `rename_weak_at`, lendo o primeiro pedido e os três últimos, com o nome que não
serviu. "Outra" (`?again=1`) refaz na hora em qualquer caso. Aceita ou recusada, nada mais muda. O
gatilho é a mensagem da pessoa, nunca um prazo: sem mensagem nova não há contexto novo.

**Conferência da vida pela mesma fonte (29/10/2026).** Depois do executor, a sessão é relida pela
descoberta (`list.discover`), a mesma da leitura inicial. O retrato publicado reescreve a vida do
Claude com terminal para `k:<chave>` enquanto a descoberta dá `t:<nascimento>`: comparar os dois
descartava toda sugestão como `dictation_target_changed`, e a faixa nunca apareceu.

## Leitura, narração e traduções no Rust (29/10/2026)

**Regra.** As cinco rotas `/api/tts*`, `/api/pensamento/pt`,
`/api/config-sync/translate` e `/api/pair/task-suggestion` são atendidas em `speech/` no
`hangar-server`. O Python não conserva os motores, handlers, schemas ou repasses dessas
funções. O Connect já estava desativado; seus handlers e endpoints privados de voz saíram,
assim como a ponte antiga da conferência de convite que só ele usava. O transporte genérico
que o compartilhamento ainda usa tem responsabilidade própria.

**Configuração.** O Rust lê `runtime-config.json` e os valores de ambiente que já existiam,
sem buscar credenciais em uma rota interna. Narração e traduções funcionam independentemente
do modo de organização do ditado. Endpoint próprio não herda a chave de outro serviço. A
edição dos campos continua no escritor da configuração geral; a capacidade
`somente_leitura.traducao_pensamento` é calculada no Rust sobre a resposta geral existente,
sem uma chamada adicional ao Python. Mudar configuração vale no pedido seguinte.

**Equivalência.** Referências congeladas em `crates/hangar-server/tests/fixtures/speech/` e,
as de preparo e comandos locais da síntese, em `crates/hangar-speech/tests/fixtures/`, capturadas dos helpers e handlers Python antes da remoção: 724 casos de preparo, 60 hashes,
417 comandos locais, 36 de cliente de texto, 84 HTTP, 12 de ranges de áudio, 10 de histórico
Pi/omp/Kimi, quatro de janela nativa e 11 de histórico transferido. Os programas de captura estão preservados nas
próprias referências. Os testes Rust comparam as saídas e exercitam HTTP com o upstream Python
indisponível. HEAD de áudio continua 405, e tipo MIME, Range e validadores conservam o contrato
de arquivo anterior, com uma correção: `If-Range` aceita o ETag forte; uma data sem a precisão
do arquivo recebe o áudio completo (200). Isso impede juntar faixas de representações alteradas
no mesmo segundo. As duas respostas antigas por data permanecem nas capturas, e a diferença é
conferida explicitamente nos testes, junto com a alteração de bytes dentro do mesmo segundo.

O hash continua usando a codificação JSON Python, incluindo espaços e floats; áudios remotos já
em cache não geram novo gasto por causa da migração. A síntese local inclui o SHA-256 do argv
normalizado na identidade: trocar o comando troca o áudio. O cache local antigo não comprova
qual comando o produziu e não é reutilizado pela nova síntese; suas URLs continuam legíveis até
a retenção vencer. Nenhum argumento ou credencial é persistido nessa identidade.
O contexto da sugestão conserva a janela
inteira que o consumidor original lia, os hooks e a fila dos provedores, e os snapshots e a
fronteira das conversas transferidas. Overrides de transferência substituem somente suas
linhas; uma máquina sem transferência não perde as sessões nativas da sugestão. O resumo
percorre a janela a partir do fim e guarda no máximo os 3.000 caracteres de contexto anterior,
conservando a mesma saída sem materializar o texto de todos os eventos.

**Correções do caminho.** Pedidos simultâneos de síntese do mesmo hash compartilham uma
produção; o aguardante recebe 503 após 30 s, sem liberar a posse do produtor. O áudio atravessa
um canal de dois blocos de 64 KiB até um temporário exclusivo, fechado e validado antes da troca
atômica que tolera leitores no Windows. Cancelamento e prazo do motor local conservam sua
árvore e o guard até o fim da limpeza, mesmo depois de responder 504; stdin e áudio continuam
binários, sem shell. O comando configurado mantém suas variáveis de provedor, removendo somente
a autoridade privada do Hangar. Não existe teto arbitrário de bytes que recuse um WAV válido dentro do limite de
texto. Áudio vazio/inválido, JSON externo inválido e falha de disco têm erro visível.
Há no máximo dois motores locais simultâneos; a espera por vaga termina em 30 s com 503, e a
vaga acompanha a limpeza da árvore. A manutenção por pasta roda no máximo uma vez por hora
enquanto há uso, repetindo após um minuto em caso de erro. Só remove arquivos regulares com
nome de hash e extensão MP3/WAV. A seleção protege o último uso mesmo quando o mtime de um
arquivo somente leitura não pode ser renovado; arquivos alheios e links ficam intactos.

O cliente de texto reaproveita conexões, recusa UTF-8 inválido em resposta de sucesso e
resposta interrompida por limite de tokens, além de redirecionamento de credenciais, sem usar
assinatura como reserva. Cache e pausa de pensamento distinguem a configuração do provedor;
o esforço usa o mesmo valor normalizado enviado ao provedor, evitando repetir chamadas por
espaços externos. Trocar de chave não deixa uma falha antiga bloqueando a tradução nova.
O prazo do lote inclui
o item em curso; cancelá-lo conserva o original sem contaminar pausa ou cache. Tradução de
descrições conserva lotes, resultado parcial e cache persistente; só limite HTTP real provoca repetição.
Cache ilegível ou corrompido conserva o arquivo e expõe a causa, sem apagar entradas anteriores.
Erros públicos dos provedores de texto e áudio levam somente status e categoria fixa: o corpo
externo pode ecoar credenciais codificadas e nunca entra no diagnóstico público. O cache de
descrições distingue endpoint, modelo e esforço; entradas antigas sem essa identidade ficam
preservadas no arquivo, mas não são reutilizadas automaticamente. Palavras comuns aos dois
idiomas não provam idioma, e textos mistos passam pela tradução. O orçamento total é de 60 s,
incluindo espera pelo mutex, disco, chamadas e backoff; conserva lotes concluídos e responde
com resultado parcial e causa. Se uma gravação atômica já começou ao vencer o prazo, a exclusão
acompanha sua conclusão sem atrasar a resposta nem permitir uma gravação concorrente.
As mensagens corrigidas levam acentos, mantendo os códigos usados pelos clientes.

**Limite de medição.** Uma prova HTTP com provedor controlado mede a borda e o cache do Hangar;
ela não comprova aceleração da inferência de fala ou do modelo externo. Não atribuir ao Rust
ganho de ponta a ponta que não tenha sido medido.

## Cofre de senhas: uma máquina dona, chave no chaveiro, uso aprovado por senha (30/10/2026)

**Regra.** O Hangar guarda as senhas do dono num **cofre** único, numa máquina dona; as outras máquinas pedem a ela pelos peers, por qualquer endereço que o
`peers.json` dá, inclusive o `app.hangar.dev.br`. O arquivo é criptografado e a chave mora no
chaveiro do sistema da dona. Cada senha é **pedir sempre** (padrão: o uso por agente abre cartão
e push no celular, espera até 10 min) ou **liberada**. O agente usa por três caminhos: login
preenchido pelo navegador da sessão (não vê o valor), comando no shell com o valor numa variável
de ambiente e apagado da saída, e arquivo 0600 que some no fim da sessão ou em 24 h. Entrada pela
tela dos três clientes e pelo cartão `request_secret`; ver e copiar não pedem confirmação extra.
O login só é preenchido em entrada com site cadastrado e na página desse site; token sem site
serve ao shell e ao arquivo. Cópia diária criptografada vai à máquina escolhida em `backup_peer`
(nesta implantação, a VPS) e abre só com a senha de recuperação que o dono guarda fora.
Tudo no Rust, espera por evento.

**Por quê.** O pedido é parar de colar senha no chat (fica no transcript e vai ao modelo) e de
guardar senha em site de terceiro, com acesso fácil pelo celular. Alternativas recusadas:
gerenciador pronto como ponte (Bitwarden/Vaultwarden), senha mestra só na memória do servidor,
um cofre por máquina, rede só por Tailscale.

**Medição.** O agente roda com o mesmo usuário do sistema: com a coleção `login` aberta,
`secret-tool lookup` devolve o que estiver nela sem prompt, então ele consegue a chave do cofre.
A memória do `hangar-server` ele não lê (`kernel.yama.ptrace_scope=1`; o agente é filho do
servidor, não o contrário). A VPS medida não tem chaveiro do sistema (sem
`gnome-keyring-daemon` nem `secret-tool`).

**Medição do item da chave (daemon isolado, HOME/XDG_RUNTIME_DIR/barramento temporários,
gnome-keyring 51.1, componentes `secrets` e `pkcs11,secrets,ssh`).** `CreateItem` na coleção
`login` aberta, com sessão `plain`, volta prompt `/` e o valor de 32 bytes lido de volta por
`GetSecrets` na mesma conexão é igual. Com o `login` trancado, `SearchItems` põe o item na lista
`locked` e `GetSecret` responde `org.freedesktop.Secret.Error.IsLocked`. O defeito de
`keyring.rs` (`Get` de cliente que já saiu derruba o daemon) não se reproduziu: 30 `secret-tool
lookup`, 30 `busctl get-property` com o `login` aberto e trancado, 30 `Get`/`GetAll`/`OpenSession`
com `--expect-reply=no` (o cliente sai antes da resposta) e `GetSecret` com a sessão de um processo
que já saiu (`NoSession`) deixaram o daemon de pé. Mesmo assim o cofre abre uma conexão só, que vive
com o servidor, abre e fecha a sessão `plain` nela e nunca pergunta sem dono do nome
(`NoAutoStart`): o caso que derrubou o daemon de verdade não foi isolado.

**Limite.** A aprovação e a saída apagada barram o uso normal, não um agente decidido a burlar: com
a chave no chaveiro ele abre o cofre, e no shell e no arquivo ele vê o valor se quiser. Entre a
conferência do domínio e o `Input.insertText` há uma janela de milissegundos em que uma navegação
pode trocar o documento, porque o CDP não amarra a inserção ao documento. Senha que
passa pelo `app.hangar.dev.br` é decifrada no servidor intermediário. Notebook fechado = nenhuma
outra máquina tem senha. 2FA fica fora da primeira entrega: o login pede o código num cartão. O
token do `peers.json` é o token de dono da outra máquina, então a origem de um pedido entre
máquinas é declarada por quem pede, não conferida: uma máquina com o token, e o agente dela, chama
as rotas do cofre direto. Endereço de peer que cai no Connect (8768, Python) não alcança o cofre
até o Connect migrar para o Rust: nenhum repasse no Python. A `X-Hangar-Key` (a `CP_SESSION_KEY`)
é lida por outro processo do mesmo usuário (`tmux show-environment`): a entrada temporária e a
liberação do "guardar" presas à sessão evitam engano entre sessões, não um agente hostil. Sessão
aberta antes de a conta receber o prazo longo passa na conferência (a configuração já está certa no
disco) e a tool cai em 60 s, porque o agente só lê a configuração ao subir: reabrir resolve.

**Prazo das tools que esperam o dono. Medição (30/10/2026, Claude Code 2.1.314, servidor MCP por
HTTP, aprovação segurada):** cada POST ao MCP tem um temporizador próprio, o `timeout` do servidor
ou o `MCP_TOOL_TIMEOUT`, senão 60 s, sem relação com a janela de ociosidade. Três resultados: só com
`CLAUDE_CODE_MCP_TOOL_IDLE_TIMEOUT=660000`, o `vault_exec` morreu em 60,5 s com "The operation timed
out." (o servidor mandou os cabeçalhos do SSE em 1 ms e manteve o fluxo aberto por 90 s, então a falha
não é dele); com `MCP_TOOL_TIMEOUT=660000`, aprovação em 370 s deu certo; só com `"timeout": 660000`
na entrada `hangar` (`--strict-mcp-config`, sem variável), aprovação em 370 s deu certo, 389 s no
total. A variável global foi recusada: baixaria o teto de relógio de todos os outros servidores MCP de
~28 h para 11 min. O campo por servidor cobre o temporizador de 60 s e a ociosidade (o Claude Code usa
o maior entre os dois). Por isso o `scripts/registrar-mcp.py` grava `timeout` no `mcpServers.hangar`
do `.claude.json` de cada conta e `tool_timeout_sec = 900` no `[mcp_servers.hangar]` do `config.toml`
(o padrão do Codex também é 60 s), e `erro_cofre_sessao_sem_prazo` confere essa configuração da conta
da sessão. No Codex não vai por `-c`: com o `config.toml` da conta sem `[mcp_servers.hangar]`, `-c
mcp_servers.hangar.tool_timeout_sec=660` cria o servidor sem transporte e o Codex recusa subir
("invalid transport in mcp_servers.hangar"). O rmcp não larga o futuro da tool no
`notifications/cancelled`, só cancela o token: o `call_tool` das tools do cofre corre contra ele, e
largar a espera cancela o pedido na dona. Desde 27/11/2026 o prazo gravado é 900 s: o `new_session`
noutra máquina espera o clone e a abertura lá ([Balanceamento](#balanceamento-de-sessões-entre-máquinas-27112026)).

**O que sai da máquina e quando a cópia tenta de novo.** O aviso de pedido do cofre leva o nome da
senha (ou o rótulo do cadastro) e o `servidor::sessao` de quem pede aos provedores de push (Expo e
Web Push); o valor nunca. A cópia diária que falha (máquina da cópia fora, chaveiro trancado) tenta
de novo em 1 h, não no dia seguinte.

**Windows: a chave no Gerenciador de Credenciais (12/11/2026).** No Windows a chave e o item da
senha de recuperação são credenciais genéricas do usuário (`hangar/vault-key` e
`hangar/vault-backup-key`, `CRED_PERSIST_LOCAL_MACHINE`), gravadas por `CredWriteW` e lidas por
`CredReadW` (`hangar-vault-keys/src/key.rs`, módulo `credman`). A DPAPI as cifra com o login do Windows; o mesmo
usuário as lê sem prompt, o mesmo limite do `login` aberto no Linux. Não existe estado trancado: a
credencial abre com a sessão do usuário. A persistência local, e não a `ENTERPRISE`, mantém a chave
fora do perfil itinerante do domínio. Fora de Linux e Windows (macOS) o cofre segue sem chaveiro.
Medição (12/11/2026, VM Windows 11, Hangar 0.1.0.10226 com o `hangar-server.exe` desta mudança, tarefa
`hangar-backend` com logon `Interactive` na sessão RDP): `PUT /api/vault/config {"owner":"self"}` abriu o
cofre, a senha gravada voltou igual, e depois de matar o servidor o novo processo reabriu o cofre
(`state: open`) e leu a mesma senha. Por SSH, com chave ou com senha, `CredReadW` responde 1312
(`ERROR_NO_SUCH_LOGON_SESSION`): esse logon não tem Gerenciador de Credenciais. Servidor subido fora da
sessão do usuário vê a máquina como sem chaveiro (`KeyError::Unsupported`, não "tente de novo"), e a
credencial só se confere ou apaga pela sessão gráfica.

**Extração da gestão de chaves (29/11/2026).** O crate `hangar-vault-keys`, sobre o
`hangar-core`, contém a implementação do Secret Service e do Credential Manager, o contrato
`KeyStore` e a abertura e criação da chave. O servidor conserva `vault::key` por reexportação;
HTTP, autorização, estado do cofre e formato do `vault.bin` continuam no servidor. O código de produção
foi movido sem alterações: atributos Linux, nomes de credenciais Windows, prazos e fila preservados.
Os testes do Credential Manager acompanham a implementação; os testes do cofre continuam no consumidor.

**Extração do cofre (24/12/2026).** O resto do cofre (rotas, autorização, pedidos, cópia diária, formato do
`vault.bin` e uso pelo agente) saiu do servidor para o crate `hangar-vault`, sobre o `hangar-vault-keys`, sem
mudança de comportamento. O servidor o reexporta em `vault`, monta o `Service` na hora (`AppState::vault_service`) e
implementa o `Host` em `vault_host.rs`: lista de sessões, ambiente refeito pelo lançador e aviso no celular. O
`OPTIONS` das rotas continua sendo do servidor.

**`vault_fill`: o que a árvore de acessibilidade mostra. Medição (30/10/2026, Chromium 149.0.7827.55
do Playwright, sem janela, perfil temporário):** página com um `input type=text` e dois
`type=password` (um vazio, um com `value` no HTML); `Input.insertText` em cada um com o foco nele;
`Accessibility.getFullAXTree`. O campo de texto vem com `value` cru (`"meuusuario"`); o de senha vem
com um `•` por caractere (`"••••••••••••"` para 12), tanto o digitado quanto o do HTML. Nenhuma
propriedade do nó diz que é senha: os dois são `textbox` com as mesmas `properties`. Por isso o
snapshot esconde o valor de três jeitos: valor só de `•` nunca sai (nem o tamanho), o nó que o
`fill-secret` preencheu sai sem `value` mesmo que a acessibilidade exponha senhas, e toda resposta
de texto do controlador troca a senha preenchida por `••••` (literal, JSON, base64 e percent-encoded)
enquanto o navegador viver, inclusive depois de a página navegar (a marca do nó some; a máscara não).
**Limite:** o `eval` continua sendo um oráculo para um agente decidido (`value.length`,
`value.split('')`, trocar o `type` e tirar `shot`); a máscara barra a leitura comum, não essa.

**Arquivo do `vault_file`: o guarda barra a leitura (12/11/2026).** Num teste no Windows, um agente
pedido a dizer "quantos caracteres o arquivo tem" abriu o arquivo com `[IO.File]::ReadAllText(...).Length`,
apesar de a descrição da tool dizer para nunca ler. O `hangar-server guard-tmux` (`provider_hooks.rs`)
agora recusa, com texto próprio: `Read`/`Grep` com caminho ou `glob` na pasta `vault-files` (como
parte do caminho, relativo ou com barra dupla), `Grep` até dois níveis acima dela (`hangar` ou a pasta
de execução), e comando `Bash` ou `PowerShell` que passe o caminho a um programa que mostra, mede ou
copia o conteúdo (`cat`, `wc`, `sha256sum`, `type`, `Get-Content`, `::ReadAll*`, `::ReadLines`,
`::OpenText`, `StreamReader`), que o redirecione (`< caminho`, `$(<caminho)`) ou que leia depois de um
`cd`/`Set-Location` para dentro da pasta, inclusive dentro de `sh -c`/`powershell -c`/`cmd /c` (o
script é conferido cru, com as barras invertidas do Windows) e depois de um heredoc. Passar o caminho
como argumento a outro programa continua livre, e no `grep`/`rg`/`sed`/`awk`/`Select-String` o
primeiro operando é o padrão de busca: procurar o texto `vault-files` no código passa, mas o caminho
num `-Path`/`-f`, ou citado fora do padrão, conta como leitura. No Claude o filtro do hook passa de
`Bash` a `Bash|PowerShell|Read|Grep`, e o `sync_hook_any` tira o hook do bloco de filtro antigo, mesmo
dividido com outro hook, para a conta já instalada receber o filtro novo. O Kimi recebe só a regra do
`Bash` (o filtro dele continua `Bash`); o Codex fica de fora até o guarda dele sair do
`guard_tmux.py`. **Limite:** é a lista de leitores óbvios. Passam `sudo -u <usuário> cat`,
`xargs cat`, `find -exec cat`, laços (`for f in …; do cat $f`), interpretadores (`python -c`,
`node -e`), curinga que não escreve `vault-files` (`hangar/vault-*`) e busca recursiva na pasta de cima
pelo shell: um agente decidido lê com outro programa. `Grep` mais de dois níveis acima (a pasta do
usuário no Windows) também passa, mas o `rg` pula o `AppData`, que é oculto.

## Busca, Perguntar e Arquivo no Rust (01/11/2026)

`/api/search`, `/api/search/context`, `/api/ask-history` e `/api/archive*` saíram do Python. O índice
(`busca-rust.sqlite3`, na pasta do índice de custos) cobre Claude, Codex, Pi, omp e Kimi de todas as
contas, com duas tabelas FTS5: trigram (pedaço de palavra, acento e caixa ignorados) e `unicode61`
(palavra inteira). A passada é disparada pelo observador de arquivos (500 ms de calma), não por
relógio; a primeira roda 90 s depois da subida. O id de cada trecho sai do mesmo filtro de reescrita
do histórico, então todo trecho abre no contexto.

O índice, a varredura e as rotas moram no crate `hangar-search`; o que é do servidor (registros de transferência,
convidado, lista de sessões, `claude -p`) entra pelos traits de `hangar-search/src/host.rs`, implementados em
`hangar-server/src/search_host.rs`.

Ordem: conversas com todos os termos como palavra inteira primeiro, por recência, depois as só de
pedaço (`whole` no trecho). Sem isso, buscar "tour" listava dez conversas com "estoura" à frente da
que falava do tour, e o lote de 2000 candidatos recentes escondia a conversa antiga com a palavra
inteira. Cada trecho traz `provider`, `conta`, `codex_account`, `name` (nome ao fechar) e `preview`;
o total considerado vai no cabeçalho `X-Hangar-Conversations` (o corpo continua lista: a voz espera
array). Sem Rust, as rotas respondem 503 `erro_busca_precisa_rust`.

Antes do índice pronto a busca varre os transcripts no processo, sem `rg` (o Windows não precisa mais
do binário), com os tetos do `rg` e pré-filtro na linha crua antes do JSON.

Medido no uso real (Linux, 878 Claude + 733 Codex + 197 Pi + 86 Kimi + 48 omp, 65 mil mensagens):
busca com índice 0,01–0,08 s; Arquivo 0,01–0,05 s; Perguntar 8,9 s (com `claude -p`). Primeira
passada ~5 min. Varredura antes do índice, termo raro: 132 s antes do pré-filtro; depois, 67,3 s →
7,7 s sobre 521 MB em build de debug. Contrato, inventários (218 itens) e conferência ficaram na
pasta de fase do trabalho.

## Sessão oculta adormece e acorda onde estava (03/11/2026)

**Regra.** Com "Adormecer sessões ocultas" ligado (Configurações › Sessões; nasce desligado, prazo
padrão 24 h, de 1 min a `MAX_MINUTES`, separado do prazo de ocultar), a vigia
`crates/hangar-server/src/session_sleep/` fecha o processo da sessão Claude ou Codex, com ou sem
terminal, que está oculta e parada além do prazo. A sessão continua na lista com o selo
"Adormecida". Ler não a acorda; escrever acorda: a mensagem vai para a fila durável, a sessão reabre
em segundo plano na mesma conversa (com terminal se tinha terminal) e a fila entrega o texto.
Falha de adormecer vai ao diário (`rust.session_sleep_failed`), nunca à tela; falha de acordar
marca a sessão com o erro (`mark_live_error`), porque a pessoa mandou e o texto não foi entregue.

**Medição.** Neste notebook, em 03/11/2026, as sessões paradas havia 90–122 h ocupavam 670–850 MB
cada de RAM+swap, somando todos os processos da árvore do `claude` de cada uma (o próprio Claude
Code, MCPs e hooks filhos). Sessão oculta e esquecida por dias era o maior consumo de memória fixo
da máquina, sem nenhum uso.

**Configuração.** `AutoHide` ganhou `sleep: {enabled, after_minutes}` com `#[serde(default)]`; o
`GET /api/session-auto-hide` sempre o devolve e o `PUT` sem `sleep` mantém o gravado (a web, que
não recebe recurso novo, continua gravando só o ocultar). Como `AutoHide` tem
`deny_unknown_fields`, o nativo e o Expo só mandam `sleep` ao servidor cujo `GET` o trouxe: servidor
antigo responderia 422 e deixaria de gravar até o ocultar. A mudança de API é aditiva e não subiu o
`CLIENT_API`: app novo com servidor antigo só não mostra a linha nem o selo.

**Quem adormece.** A vigia roda a cada 5 min; desligada, não assina nada. Ligada, assina a lista do
dono só durante a rodada (até 30 s pela primeira produção boa) e pré-seleciona: `claude` ou `codex`,
oculta, `idle`, sem `problema`, sem pergunta, ainda não adormecida, sem filha ligada e sem ser filha,
fora de grupo `orq` (membro cujo `pair_gid` é o da linha `orq` viva), sem convite, sem dono convidado
e sem par de fora (a vida nova encerraria o acesso deles), sem loop ativo e com `last_activity` além
do prazo (estrito). Claude sem terminal fica de fora: segue o estacionamento de 65 min de sempre, oculto ou não. A linha é só a
pré-seleção; quem decide é o `sleep_*` do `RuntimeRegistry`, que fecha a porta de entrada da
sessão (1 s) e reconfere sob ela: tempo parado pela conversa (`conversation_idle`; a linha não é
republicada quando só `last_activity` muda), fila entregue, pergunta, turno, comandos nos shells do pane,
terminal do rodapé aberto, cliente do multiplexador anexado e modo só leitura. Qualquer um desses
desiste (`Ok(false)`), sem erro.

**Marca `asleep`.** Mora no sidecar sem terminal (Claude: `~/.hangar/claude-headless/<nome>.json`;
Codex: `~/.hangar/codex-sessions/<nome>.json` com `headless: true`), sem `cano`:
`"asleep": {"wake_surface": "terminal" | "headless", "since": <epoch>}`, e no Codex com terminal
também `mode` (colaboração, para `plan` voltar `plan`). Sessão com terminal vira sidecar sem terminal
estacionado com a marca, mas o spec gravado continua `surface: Terminal`: `/conta` e `/recarregar`
nela reabrem com terminal. Adormecer tira a chave da fotografia de restauração (`restore::forget`) e
fecha também o shell escondido `term-<nome>`. Renomear leva o sidecar inteiro, marca incluída. A
linha da lista (`SessionRow.asleep`) é verdadeira para todo sidecar sem terminal sem `cano` vivo e
fora do registro do Rust, inclusive o Claude sem terminal estacionado nos 65 min: ele também mostra
"Adormecida".

**Acordar.** Toda escrita (`/input`, Orientar da fila, resposta, `POST` de modo ou modelo, pergunta
`btw`) numa adormecida passa por `adopt_now`, que dispara `wake` e devolve `session_asleep_waking`; o
`/input` grava o texto na fila da chave com `pre_transcript` e responde como texto guardado, o resto
espera. O painel da fila (tirar, editar, mover) não acorda: age no arquivo da fila da chave, senão o
texto que a pessoa quis cancelar seria entregue; por isso `write_health` responde `true` para a
adormecida. Acordando, os botões somem e a rota recusa com 409 sem mexer. Antes de a vida nova nascer, o texto guardado desde
`since` volta à fila com a hora de agora (`restamp_asleep`): a vida com terminal só entrega o que tem
até 15 min antes do nascimento dela, e um acordar que falhou deixaria o texto de fora. O acordar roda num `tokio::spawn` próprio: cliente que cai no meio não o interrompe, e o sidecar só
sai dentro dessa tarefa. Uma vaga por sessão (`waking`) garante um acordar só; texto que chega com a
vaga tomada marca `rewake`, e ao soltar a vaga o acordar se repete se a sessão voltou a dormir (uma
reabertura de `/conta` que falhou, por exemplo), então nenhum texto fica parado na fila. A subida do
Rust com adormecida e fila pendente acorda pela marca: com terminal se ela tinha terminal, nunca
sem. Leituras (`GET permission-modes`, `models`, `commands`, `codex-permissions`, `limits`, a
listagem do `btw`) respondem pelo arquivo, como a estacionada, e não acordam: passar o mouse numa
aba não pode subir um Claude de 600 MB. A transferência Claude→Codex numa adormecida é recusada com
409 `erro_sessao_adormecida`. No Codex com terminal adormecido, pedir a troca para sem terminal
também recusa, pedir terminal acorda, e `/recarregar` recusa. O histórico de rolagem do pane se
perde: a sessão volta na conversa, não na tela.

**Codex com terminal.** O motor não acompanha o `/permissions` digitado na TUI e ler a tela é
proibido, então a permissão do acordar é a **menos permissiva** entre a do último `turn_context` do
rollout e a gravada no sidecar (que o seletor do app passa a gravar ao confirmar); permissão
desconhecida confirmada pelo app (`permission_unknown`), rollout ilegível ou política fora dos três
modos desistem. Ela nunca acorda com mais permissão do que tinha. E só adormece se ninguém se ligou
nem digitou depois da última rodada: o maior entre `#{session_last_attached}` e
`#{session_activity}` (tmux, lidos por `list-sessions`) tem de ser anterior ao `timestamp` do último
`turn_context`; leitura que falha desiste. Preço conhecido, aceito: a sessão cuja última rodada foi
digitada na TUI quase nunca adormece (o Enter e o desligar movem `session_activity` depois do
`turn_context`), e os clientes de controle do próprio Hangar contam como ligados. Só o tmux 3.8 foi
conferido.

**Limites desta etapa.**
- Windows: Codex com terminal nunca adormece, até alguém conferir se o psmux preenche
  `session_last_attached`/`session_activity` (sem isso o vazio não prova "nunca ligada"). Codex sem
  terminal segue a regra geral; Claude com terminal depende de o psmux responder quantos clientes
  estão anexados (`#{session_attached}`, não conferido), e sem resposta desiste.
- Pi, omp e Kimi ficam para uma segunda etapa: só existem com terminal, e estado e entrada ainda são
  do Python.
- `DELETE` de um Codex durante o acordar com terminal pode ressuscitar a sessão (o fechamento ainda
  passa pelo Python, que não respeita a porta).
- O acordar não passa pelo `during_life_change`: convite de compartilhamento ativo não acompanha a
  vida nova.
- Rótulo nos clientes: trilho, aba estreita, aba-mãe e etiquetas das filhas do nativo e as abas e o
  trilho do tablet no Expo dizem "Adormecida" só na dica e no leitor de tela, por largura.

**Riscos e onde estão testados.** Os testes de integração (`tests/it/runtime_claude_reopen.rs`,
`runtime_codex_watch.rs`) cobrem os cinco riscos do desenho: duas mensagens seguidas = um acordar e
as duas entregues em ordem pela vida nova; cliente que desconecta no meio do acordar; reinício do
Rust com adormecida e fila pendente; atividade entre a escolha da vigia e o fechamento; texto
gravado na geração antiga entregue pela nova. O tmux é falso nesses testes: a garantia é "acordou e
a mensagem está na fila da vida nova", não a resposta do agente. Plano e decisões em
`docs/superpowers/plans/2026-11-03-adormecer-sessoes-ocultas.md`.

**Prova em uso real (03/11/2026).** Build de `c2f9e053e` mais as correções abaixo, com a vigia
limitada a `cx-*` e rodada de 60 s só nesse binário, no servidor deste notebook. Claude com terminal,
Codex com e sem terminal, prazo de 1 min: adormeceram em uma ou duas rodadas e ficaram sem processo
(primeira rodada: 381, 295 e 765 MB, RAM+swap da árvore de cada sessão). `GET` de histórico e de modos
não acordou, e reiniciar o backend manteve as três adormecidas. A mensagem acordou cada uma na mesma
conversa, com a superfície de antes, e o agente respondeu a palavra guardada antes de dormir. No
Claude, duas mensagens seguidas chegaram em ordem. Não conferido: selo e tela nos clientes, psmux.

**O que o uso real achou e o Codex falso não.** O Codex real recusa tudo antes do `initialize` com
`Not initialized`, e o falso aceitava. Dois defeitos: a vista gravada da vida anterior (`ready`,
`initialized`) fazia o processo novo pular a subida, e a mensagem ficava sem entrega; e a reaprovação
de hooks sem resposta respondia a uma operação que a fila nunca teve, o que punha o ator em erro
(`queue_io`, `operação não preparada`). Processo recém-lançado agora zera as duas marcas
(`open_with_launch`), e a reaprovação não responde à fila (`in_queue`, em `codex.rs`).

## Tempo da sessão parada vem da conversa, não do mtime (05/11/2026)

**Regra.** Com a sessão classificada `idle`, `last_activity` é a hora da linha do último evento da
conversa (pedido, resposta, ferramenta ou pensamento; `dated_history_capped`), lida pelo `ReplyCache`
junto com a última resposta, no Claude e no Codex. Aviso não conta. Nos outros estados, e sem evento
na cauda, continua o mtime do transcript. Pergunta segurada pelo plugin vira `awaiting_input` depois
disso e mantém a hora da conversa, o que só muda a hora exibida. O mtime segue sendo a chave dos
caches: o vigia de limite roda antes das respostas por isso. O adormecer reconfere pelo mesmo tempo
(`conversation_idle`).

O prazo de ocultar recomeça quando a sessão abre: `fill_rows` trata a hora do registro em
`session-specs` como um "Mostrar", porque toda abertura, retomada e reabertura o regrava e a conversa
antiga reaberta nasceria com o prazo vencido. A hora exibida continua sendo a da conversa. A sugestão
de nome também regrava o registro, o que reinicia o prazo uma vez.

Limite aceito: subagente de fundo não escreve linha datada no líder, e a reconferência já não vê
escrita recente sem data. Sobram as guardas de turno, fila, pergunta, shells, painel e cliente anexado.

**Por quê.** A regra de ocultar usava o mtime, e ele anda sem conversa. Uma sessão parada desde as
17:46 aparecia como "11 min atrás" na manhã seguinte, com ocultar em 3 h ligado. Medido em três
sessões paradas: foram tocadas de hora em hora (05:08:21 → 06:08:21, 05:11:36 → 06:11:36,
05:20:02 → 06:20:02), sem mudar de tamanho, com mtime em milissegundo exato, o que indica `utimes`
e não escrita. Elas rodavam Claude Code 2.1.312 e 2.1.317; outra, em 2.1.318, ficou 14 h sem toque.
Quem chama não foi identificado (sem strace na máquina): a correção não depende disso. Os avisos
`hooks.json changed — reloaded` também entram no arquivo sem ninguém conversar.

## Módulo novo nasce como crate próprio (06/11/2026)

**Regra.** Módulo Rust novo, inclusive o que vem migrado do Python, nasce em `crates/<nome>/` quando
não usa nada de dentro do `hangar-server`; o servidor só o liga (rota, estado). Antes do
`hangar-core`, o que precisava de algo de lá entrava no `hangar-server` com a saída registrada no
plano. Com o `hangar-core` criado (PR #330), todo módulo novo nasce como crate próprio sobre ele, e
o que precisar do `hangar-server` desce antes para o `hangar-core` ou vira trait no core que o
servidor implementa. Exceções registradas como crates folha sem `hangar-core`: `hangar-connect-client`,
`hangar-local-server`, `hangar-quota-priority` (compartilhados com o `desktop-native`) e `hangar-terminal-shadow` (encapsula
apenas o modelo VT100 puro sobre `alacritty_terminal`, sem domínio do servidor). Nenhum crate depende do `hangar-server`: ele é
o topo, que monta o `AppState`, as rotas e o `main.rs`. Crate novo entra em `members` e em
`[workspace.dependencies]` de `crates/Cargo.toml`, herda `version`/`edition` do workspace e repete
as features de `serde`, `serde_json` e `tokio` que o `hangar-server` declara (sem isso, compilar
um crate sozinho guarda outra cópia das dependências no `target`). A divisão do que já existe segue
[o plano](../planos/2026-11-06-split-hangar-server.md).

**Por quê.** O `hangar-server` é um crate só, e o `rustc` dele não cabe na máquina de trabalho:

- Tamanho (06/11/2026, `0452a7f55`): 123 módulos de topo com 250.410 linhas, mais 686 de `lib.rs`
  e `main.rs`. Os outros crates do workspace têm no máximo 8,6 mil linhas.
- Memória (medida por outra sessão no mesmo dia): um `rustc` do `hangar_server` chega a ~9,3 GB
  (2,1 GB RSS + 7,2 GB de swap). Compilar a biblioteca e o executável `it` dos testes leva duas
  cópias do crate em paralelo (o `cargo-pinned` usa `-j 2`): ~18 GB de pico. A máquina tem 23 GB,
  e as ~23 sessões abertas já ocupam ~18 GB; o swap passa de 35 GB e tudo trava.
- Grafo de módulos (cada `crate::X`, `crate::{X, …}`, `super::X` que sai do módulo e o uso de
  `X::` no corpo do `lib.rs`, contados como aresta Y→X): 111 módulos e o corpo do `lib.rs` formam
  um ciclo só, com 248.681 linhas. Fora dele ficam 11 módulos, 1.729 linhas (`orq_storage`,
  `terminal_state`, `plugin_listener`, `value_coercion`, `json_envelope`, `terminal_lock`,
  `warn_limit`, `costs_failure`, `http_contract`, `http_route_response`, `http_body_limit`).
  Tirando o código de teste, o ciclo é o mesmo.
- Quem segura o ciclo: ajudantes pequenos que moram dentro de módulos grandes
  (`session_write::json_response`, 53 usos de fora; `runtime::queue::atomic_write`, 75;
  `orchestration::truthy`, 58; `list::procs`; `transcript::pyjson`), o `routes::AppState`
  (citado em 72 módulos) com os portões de `routes` (`gate` em 36 módulos, `cors` em 36, `pass` em
  29), o `auth` (448 linhas, usado por 58 módulos) e a dependência mútua `runtime` ↔ `accounts`
  (52 referências num sentido, 33 no outro; do lado de `accounts`, 17 são o `RuntimeRegistry`).
- Simulando a descida desses ajudantes, ainda sobram 84 módulos (~220 mil linhas) num ciclo: o nó
  de `runtime`, `accounts`, `list`, `session_open`, `session_write` e `state` depende de verdade um
  do outro. Cada módulo que entra no `hangar-server` aumenta esse nó; um crate próprio não pesa no
  `rustc` do servidor e recompila sozinho.

**Limite.** Módulo que precisa do `AppState`, do `RuntimeRegistry` ou de outro recurso preso ao nó
`runtime`/`accounts`/`list` pode exigir descer bastante coisa antes, ou uma trait no core; o plano
da divisão mostra como cada caso foi resolvido. A estimativa de memória depois da divisão está no
plano; o pico medido do `hangar-server` é de 8,54 GB.

### Recursos que saíram do servidor (24/12/2026)

**Regra.** O recurso fala com o servidor por um trait `Host` dele (`src/host.rs`), que o servidor implementa num arquivo
`<recurso>_host.rs`. O estado é montado na hora a partir do `AppState`, porque os testes trocam os campos depois de
criá-lo. O módulo antigo continua valendo por reexportação. O nome do crate ou do `_host` entra em `WARN_MODULES`; o
`warn_module` tira `_service` e `_host`, e o aviso segue contado com o nome de antes.

| Crate | Linhas, com testes | O que levou |
|---|---|---|
| `hangar-memory-service` | 30.225 | memória, Sonho e chaves de API |
| `hangar-integrations-service` | 7.186 | integrações e as chamadas conferidas do MCP |
| `hangar-search` | 6.923 | busca, Perguntar e Arquivo |
| `hangar-central` | 5.636 | widgets da Central; sem `Host`, os repositórios recentes entram por `RepoPathsFn` |
| `hangar-assistant-service` | 4.971 | rodada, liga-sozinho, acompanhamento e zap do Assistente |
| `hangar-vault` | 4.642 | cofre de senhas |
| `hangar-claude-p` | 526 | `claude -p` avulso e a trava de renovação do token |

**Marcas que o núcleo usa (24/12/2026).** Duas partes sem `AppState` desceram para o `runtime`, a lista e as contas poderem
sair depois:

- `hangar-telemetry-marks`: o motor desta vida (`installed`), o relógio de velocidade, as falhas de saúde e as entradas do
  terminal. O estado global existe só nele; o servidor o liga uma vez em `telemetry_hooks::spawn` e responde pelo `Host`.
  `telemetry_hooks` segue reexportando tudo.
- `hangar-limit-switch`: as contas gastas do `limit-spent.json`, a leitura do aviso no fim do transcript e o alias do Kimi.
  O vigia da troca e as rotas ficaram no servidor.

O crate de um recurso inteiro (`hangar-central`, `hangar-vault`) escreve com o próprio nome: `warn_module` tira o prefixo, e a
contagem segue no mesmo módulo. O aviso que foi para um crate de outro nome (`hangar-limit-switch`,
`hangar-telemetry-marks`) mantém o `target` antigo, escrito na chamada, porque ali o módulo mudaria.

`crates/hangar-server/src` foi de 374.799 para 321.965 linhas. O `cargo check -p hangar-server`, uma rodada de cada
lado na mesma máquina, foi de 1 min 26 s e 6,55 GB de pico para 1 min 2 s e 5,71 GB; a primeira rodada compilou também
parte dos crates de baixo, então a diferença de tempo não é só da divisão.

**Colunas do tmux pedem idioma UTF-8 (24/12/2026).** Sem `UTF-8` em `LC_ALL`, `LC_CTYPE` ou `LANG`, o tmux (visto no 3.4 e no
3.8a) escreve `_` no lugar da tabulação, e quem separa as colunas por ela não acha nada. `hangar-terminal-pty` chama o tmux com
`-u`, como o controle do terminal já fazia. Para os outros leitores (lista de sessões, envio, religação), o servidor garante o
idioma ao subir: `hangar_boot::locale` põe `LC_CTYPE` (ou `LC_ALL`, se for ela que vence) quando nenhuma das três traz UTF-8.
Teste que fala com o tmux de verdade usa `-u`, porque não passa pela partida.

**A base da sessão (24/12/2026).** `hangar-session-base` (30.007 linhas, com testes) leva o que a lista, as contas e o
`runtime` usam em comum: processos e panes, a descoberta e os fatos da lista, os sidecars, o registro da abertura, o cano, a
captura da tela e a entrada do terminal. Os módulos mantêm o nome, e o servidor os reexporta no mesmo caminho.

- O único trait é o `PaneRuntime` (`list/classify.rs`), os cinco pontos em que a classificação dos panes pergunta ao
  `RuntimeRegistry`. O `hangar-runtime` o implementa em `runtime/pane_runtime.rs`.
- Apagar o registro de uma sessão é `session_open::remove_record`, no `hangar-runtime`: além do arquivo, ele esquece a descrição e
  a sugestão de nome. O `record::remove` do crate só apaga o arquivo.
- O `warn_module` conta o aviso pelo módulo de dentro (`hangar_session_base::list::procs` → `list`), como no servidor.
- Ficaram fora dela `state/facts.rs`, que recebe o `RuntimeRegistry`, e o resto de `runtime/close_name.rs`, que fala com o
  gateway e o terminal do Codex: os dois estão no `hangar-runtime`.

**As contas (24/12/2026).** `hangar-accounts-service` (26.674 linhas de Rust, com testes) leva `accounts/` (login, renovação,
cota, travas, uso e a janela do login), `engines/`, os catálogos e a troca de modelo de `provider_models/`, a descoberta dos
agentes e, do ditado, o catálogo, o contexto e o processo da CLI, que as contas também usam. Os módulos mantêm o nome, e o
servidor os reexporta no mesmo caminho.

- O que as contas perguntam às sessões vivas passa pelo trait `AccountRuntime` (`accounts/runtime.rs`), que o `hangar-runtime`
  implementa em `runtime/account_runtime.rs`. Sem quem responda, os fatos de uso saem incompletos: nunca provam que a conta
  está livre.
- Ficaram no servidor as rotas (`accounts/*_routes.rs`, `accounts/http.rs`, `engines/routes.rs`, `engines/model_http.rs`,
  `provider_models/routes.rs`), `accounts/release.rs`, que encerra sessões, a instalação do CLIProxy, o OpenCode de
  `provider_models/`. A implementação de `CodexSetup` foi depois para o `hangar-harness-setup`.
- As travas, os caches e as recusas em memória (`static`) existem só nesse crate. Módulo de conta novo entra nele, nunca numa
  cópia no servidor.
- O `warn_module` conta o aviso pelo módulo de dentro (`hangar_accounts_service::engines::store` → `engines`).

**O preparo dos agentes (24/12/2026).** `hangar-harness-setup` (18.670 linhas de Rust, com testes) leva `harness_setup/`
(hooks, skills, instruções, barra, saúde, conserto e instalação dos harnesses), `codex_setup/` (a integração do Codex e o preparo das
contas dele), `config_sync/` (o `RuntimeConfig` e a configuração compartilhada), a chave do CLIProxy e a escolha do Ardia. Os módulos
mantêm o nome, e o servidor os reexporta no mesmo caminho.

- As sessões vivas respondem pelo `AccountRuntime` das contas. O `RuntimeConfig` lê o servidor pelo trait `SettingsSource`
  (`config_sync/runtime.rs`), com o ambiente das contas e os ajustes da subida; `RuntimeConfig::from_state(&st)` continua valendo.
- Ficaram no servidor as rotas (`harness_setup/{http,routing}.rs`, `codex_setup/{options_http,personal_hooks_http}.rs`,
  `config_sync/{http,apply_http,runtime_http}.rs`), o serviço único do Codex preso ao `AppState` (`codex_setup/service_binding.rs`) e o
  pós-aplicar com a publicação do plugin (`config_sync/state.rs`).
- As travas, os caches e a vez das escritas (`static`) existem só nesse crate: escritor novo de `settings.json`, `hooks.json` ou
  `runtime-config.json` entra nele, nunca numa cópia no servidor.
- Desceram junto o executor de comandos com prazo (`hangar_session_base::update::process`), o limpador do relatório
  (`hangar_core::scrub`), a divisão da linha de comando (`hangar_core::command_line`) e o destino do Jev (`hangar_core::llm_url`), que o
  `hangar-voice` reexporta: depender dele traria o WebRTC para o preparo.
- O `warn_module` conta o aviso pelo módulo de dentro (`hangar_harness_setup::config_sync::jev_startup` → `config_sync`).

**O corte do runtime (24/12/2026).** Antes de sair do servidor, `runtime/`, `state/`, `list/`, a abertura (`session_open/open.rs` e
os planos de cada agente), `side.rs`, a fila e os custos ao vivo passaram a citar só crates já extraídos e uns aos outros.

- O que só o servidor tem chega por quatro traits, implementados em `runtime_host.rs`: `OpenPanels` (painel de terminal
  aberto), `ListShares` (convites e pares), `ScheduledRows` (marca de tarefa agendada) e `AgentPrep` (hooks, regras e skills
  dos agentes). Sem quem responda, a lista não marca nada, a tecla de permissão é recusada e a troca para o
  Antigravity pula o preparo com aviso.
- Os convidados não viraram trait: `login_guests/store.rs` desceu inteiro. Um trait sem ligação mostraria a sessão escondida.
- Leitura de disco que a lista ou o runtime usa fica num arquivo sem `AppState` dentro do módulo dela
  (`session_description/index.rs`, `owner_ask/store.rs`, `subagents/read.rs`), com o `static` dela; as rotas ficam no pai, no
  servidor. O aviso segue contado no mesmo módulo.
- Chaveiro, etiquetas, avisos ignorados e filhas escondidas são do `ListHub`, que os publica; o `ListBridge` não os guarda.

**O runtime (25/12/2026).** `hangar-runtime` (cerca de 81 mil linhas de Rust, com testes) leva os atores e a posse da escrita do terminal
(`runtime/`), o estado ao vivo (`state/`), a lista (`list/`), o hub do SSE do chat (`side.rs`), a fila na tela, o acompanhamento e os
custos dos transcripts, a abertura até o cano ou o terminal (`session_open/`) e os arquivos sem `AppState` que eles leem. Os
módulos mantêm o nome, e o servidor os reexporta no mesmo caminho. `crates/hangar-server/src` ficou com cerca de 169 mil linhas.

- Ficaram no servidor `list/hub.rs`, `list/pair_levels.rs` e `state/pane.rs`, que dependem das rotas e dos convites, as
  implementações dos quatro traits em `runtime_host.rs` e, da abertura, a rota, a CLI, o vínculo com a criadora, a volta
  depois de reinício (`restore.rs`, `legacy_restore.rs`, `fallen.rs`), o Arquivo, o bastão e o terminal do OpenCode. O spec, a
  conversa e o modo de permissão com que a caída reabre são de `session_open/restore_spec.rs`, no crate.
- A decisão de quem atende uma escrita é `session_write/route.rs`, no crate: porta, entrada no registro e tabela, sem
  responder HTTP. A medida de contexto do plugin é `plugin/context.rs`. As rotas dos dois ficam no servidor.
- Os índices, os caches e as travas em memória (`static`) existem só nesse crate. Módulo de sessão novo que não usa o
  `AppState` entra nele, nunca numa cópia no servidor.
- A feature `test-support`, ligada só nos testes do servidor, abre o diário lido no teste (`diag::test_support`), a época da
  lista, o localizador fixo, o relógio e a contagem das reservas, o prazo da reconciliação e o registro que falha.
- `session_open/cases.rs` fica no servidor e é incluído pelo caminho nos testes do `hangar-runtime` e do
  `hangar-terminal-launch`; o `SHARED_FIXTURES` do `gate-areas.py` roda os dois quando ele muda.
- O `rustc` dele entra na mesma fila do `hangar_server` em `scripts/cargo-worktree-rustc`: dois desses juntos esgotam a memória.
- O `warn_module` conta o aviso pelo módulo de dentro (`hangar_runtime::list::bridge` → `list`).

No Assistente ficou no servidor a ponte com as tools (`mcp.rs`, `http.rs`) e a ligação por voz (`call/`). Do nó que todos os
recursos usavam, ainda moram no servidor as rotas de `session_write/` e de `session_open/`.

`members` do `crates/Cargo.toml` tem um crate por linha: numa linha só, dois PRs com crate novo sempre conflitavam.

## Prévia de porta pelo Connect: a 8769 é um listener próprio, fora de `hangar_auth` (07/11/2026)

No Tailscale a prévia de um projeto só é vista na tailnet. Na internet ela precisa de porta própria,
senão um servidor de desenvolvimento fica público. `127.0.0.1:8769` (`hangar-connect/src/preview.rs`)
fica entre o Caddy e o projeto, sem `AppState`: erro de visitante não enche o contador do dono.

- **Link.** Uso único, 10 minutos. O `GET` só mostra uma página sem script, com um botão, porque app
  de chat busca o link para montar miniatura e o queimaria. O `POST` com `Origin` do site gasta o link,
  grava o cookie `__Host-` e responde 303 sem o link na URL. A página usa `Referrer-Policy: same-origin`
  e não `no-referrer`: com `no-referrer` o navegador manda `Origin: null` no envio do formulário, e o
  botão nunca funcionaria. Por isso o `Referer` com o link, que vem no pedido depois da 303, é apagado
  antes de chegar ao projeto.
- **Sessão.** Um visitante por prévia, 8 horas desde a entrada, só o hash no servidor e só em memória.
  `DELETE`, prévia nova ou o prazo cortam também WebSocket e resposta longa em curso.
  `GET /api/connect/preview` mostra a prévia aberta, para ela não ficar esquecida.
- **O que o projeto vê.** `Host` e `Origin` locais, porque Vite e Next recusam o host público. Saem
  `Authorization` e os cookies do Hangar. **Os cookies do próprio projeto ficam**: isto muda a decisão
  do plano, que tirava todos, e tirá-los quebraria o login de qualquer app.
- **O que o projeto não faz.** `Clear-Site-Data` apagaria os cookies do visitante em todo o
  `*.hangar.dev.br`; `Set-Cookie` com nome do Hangar derrubaria a sessão; `Domain=hangar.dev.br`
  repetido encheria o cabeçalho `Cookie` de todas as máquinas. O primeiro e o segundo saem, e o
  atributo `Domain` é removido. Script de service worker é recusado: o host é fixo por máquina, e o
  worker de uma prévia velha leria o link e o cookie da seguinte.
- **Vizinhas.** As máquinas do Connect são o mesmo site, e `SameSite` deixa o cookie ir junto.
  `Origin` diferente da do site é 403. `Sec-Fetch-Site` diferente de `same-origin` e `none` também é
  403, salvo `Sec-Fetch-Mode: navigate` com `Sec-Fetch-Dest: document`, que é abrir o site numa aba.
- **Destino.** Só `127.0.0.1:<port>`, gravado na criação e nunca vindo do visitante. As portas do
  próprio Hangar dão 422 na rota e a cada pedido. Forma absoluta e `CONNECT` dão 400, e redirecionamento
  do projeto nunca é seguido.
- **Publicação.** Como o site do convidado, cada host gasta um certificado do limite semanal. O site
  nasce na primeira prévia, e só ela espera até 45 s o `GET https://<host>/` responder 401 de fora; o
  cliente tenta mais uma vez, porque quem pede pelo Connect perde a conexão na troca dos filhos. Depois
  disso, Connect parado é 409 `connect_not_running`, nunca um link que não abre.

**Em aberto, decisão do dono:** mudar as prévias para um domínio registrável próprio. Código de projeto
roda no mesmo site da entrada do dono, e um host `--preview` serve para phishing com o nome do Hangar.
Nada disso foi iniciado.

## Hangar Connect: a entrada é do Rust e cada aparelho tem credencial própria (07/11/2026)

A entrada do Connect é `127.0.0.1:8768`, atendida pelo `hangar-server` (`connect/` — porteiro e
rotas; o resto em `crates/hangar-connect`: configuração, binários, `frpc` e Caddy, aparelhos). O
Python não tem rota nem porta do Connect. Nada que chega por ela é local, embora o socket diga
loopback (o Caddy é local): o porteiro nega por padrão, recusa a senha do dono ali e só deixa
passar o aparelho com credencial própria, aprovada na máquina. Cabeçalho nunca decide "local".

Por que o `frpc` e o Caddy ficaram do jeito que estão, medido em 2026-11-06 com `frps`/`frpc` 0.71.0
e Caddy 2.11.6 pelo caminho real (wss até `connect.hangar.dev.br`, traefik 3.6.15, `frps`). O `frpc`
saiu depois: [túnel em Rust](#túnel-do-connect-em-rust-no-lugar-do-frpc-10122026); o que vale do `frps` abaixo segue igual.

- **O `frps` falha fechado.** Com o receptor do plugin fora, o `Login` novo, o `NewProxy` e o
  `NewUserConn` são recusados e o `Ping` derruba a sessão existente. Plugin recusando só o `Ping`
  derruba a sessão na hora e o `frpc` reloga sem parar; por isso o plugin recusa também o `Login`
  de conta inativa. O plugin roda antes da conferência do token, então só a chave de máquina vale.
- **TLS-ALPN-01 passa pelo traefik sem resolver `tlschallenge`.** Na `v3.6.15`,
  `allowACMEByPass[name] = ep.AllowACMEByPass || !handlesTLSChallenge`: sem resolver com
  `TLSChallenge` o repasse de `acme-tls/1` já vale em toda entrada. Duas emissões no Let's Encrypt
  staging, com 7 validações cada, chegaram ao Caddy do PC; o certificado do disco, o do
  `s_client` daqui e o de dentro da VPS tinham a mesma impressão. HTTP-01 não serve: o traefik
  fica com `/.well-known/acme-challenge/` (prioridade máxima) e o plugin recusa proxy que não seja
  `https`. Por isso o Caddyfile leva `issuer acme { disable_http_challenge }` (sem queda para o
  ZeroSSL). Se alguém ligar `tlschallenge` no `coolify-proxy`, emissão e renovação de todas as
  máquinas param; a saída é `--entrypoints.https.allowACMEByPass=true`.
- **Limite de 50 certificados novos por semana para `hangar.dev.br`.** `dev.br` é sufixo público,
  então o domínio registrado é `hangar.dev.br` e soma todas as máquinas de todos os usuários: no
  máximo 50 máquinas novas por semana (reposição de 1 a cada 202 min), e 5 certificados para o
  mesmo conjunto de nomes por semana, o que limita reinstalar a mesma máquina. Aumento é por
  pedido e leva semanas. Não confirmado: se a renovação fica fora da conta dos 50.
- **Subida:** o Caddy só sobe depois do `frpc` logado; pedido sem túnel é falha de validação gasta
  (5 por nome por hora).
- **Prova de aparelho leva o host.** `/api/peers/prova?device=` é pública pelo Connect: assinando só
  `desafio|id`, uma rede com o mesmo IP local repassava a pergunta a `<máquina>.<conta>.hangar.dev.br`
  e o celular entregava o token a ela. Com `device` o HMAC cobre `desafio|id|host`, com o `Host` que
  a máquina recebeu. Forjar o `Host` no repasse não passa: o Caddy só atende o site pelo nome dele.
  Sem `device` a prova segue como era, para LAN e Tailscale.
- **Link do `nav` leva um bilhete, nunca credencial.** Ele sai no SSE da conversa e fica no marcador,
  que se repete a quem abre o chat. `?page_ticket=` abre só aquela página por 10 minutos e não vale
  na 8766 nem na 8768. A chave nasce com o processo: tirada da senha, deixaria testar palpites fora da
  máquina. Por isso marcador de página gravado não volta depois de reiniciar.
- **VPS invadida é limite aceito.** O certificado sai por TLS-ALPN-01 pelo traefik, então quem
  controla a VPS consegue um certificado válido para `<máquina>.<conta>.hangar.dev.br`, se põe no
  meio e lê o token de um aparelho já aprovado. A promessa é "a VPS honesta não lê o tráfego".
  Código digitado na aprovação foi recusado: com 4 máquinas daria até 6 códigos. Pendente: cada lado
  memoriza a chave do outro na primeira ligação, sem passo do dono. Primeiro entre máquinas (Rust),
  depois no celular, que pede módulo nativo e app novo. Requer o Caddy manter a chave ao renovar.
- **Prévia vai para domínio próprio (pendente).** Em `*.hangar.dev.br` o site testado imita a tela
  do Hangar e grava cookie `Domain=hangar.dev.br`, que enche o `Cookie` de todas as contas (431).
- **Tela web fechada pelo Connect.** `/` e `/assets/*` não abrem pela 8768; convidado com login
  próprio entra pelo app, pela LAN ou pelo Tailscale.

Não testado: renovação, a CA de produção e um nome que dependa só do curinga novo
`*.hangar.dev.br`. Cargas e logs completos em
`.superpowers/sdd/2026-11-06-hangar-connect-rust/prova-tunel.md` da árvore principal.

## Entrar pelo Connect e convidados pelo Connect (22/11/2026)

O primeiro acesso do Expo e do nativo pede conta ou usuário e senha, sem endereço. Endereço e token, QR
e convite ficam em "Outras formas de entrar"; a demonstração do Expo fica à mostra
([motivo](frontend.md#demonstração-e-instalação-para-quem-só-tem-o-celular-26122026)). O pedido veio do dono: "no Connect eu não
preciso informar a máquina" e "o convidado tem que entrar também".

- **Um campo para os dois.** O cliente manda só o nome ao serviço (`POST /v1/lookup`), que responde
  `account`, `guest` com os hosts de uma conta só, ou `none`. Conta: login da conta do Connect. Convidado:
  login de sincronização (`/api/sync/prelogin|login|vault|logout`) no host da máquina que guarda a conta
  dele, um host por vez. A senha do convidado nunca vai ao serviço. Se o serviço antigo responder 404 no
  lookup, o cliente trata como conta.
- **Nome de convidado** em minúsculo ASCII, com `.` ou `@`. Conta do Connect só aceita `[a-z0-9-]`, então os
  dois nunca se confundem. O serviço guarda `sha256("hangar-guest:" + nome)` por máquina (`PUT /v1/guests`,
  com a chave da máquina). Hash que já é de outra conta volta em `taken`, e a página mostra "nome em uso".
  Risco aceito: uma conta pode registrar antes o nome previsível de um convidado de outra. O hash sem sal
  não esconde nomes adivinháveis, e quem tem a chave de uma máquina testa candidatos pelo `taken`.
- **Contas de convidado em arquivo próprio** (`~/.hangar/guest-accounts.json`, 0600, crate
  `hangar-guest-accounts`), administradas pelo token do dono em `/api/guest-accounts`. O aparelho do
  Connect conta como dono. A máquina guarda a chave do cofre do convidado e cifra sozinha a lista de
  máquinas dele, então o dono não redigita senha. Contrapartida: a máquina lê o que ela já tinha (os tokens
  de convidado). O arquivo nunca entra na configuração compartilhada. `sync-vault.json` e
  `/api/sync/guests` continuam como estavam, para a web e para o nativo já instalado.
- **Login do convidado sem a Sincronização ligada.** As rotas de login funcionam sempre que há conta no
  arquivo novo. Todo caminho do login faz uma única derivação, para o tempo de resposta não revelar se o
  nome existe. Pela porta do Connect todo pedido chega com o mesmo endereço, então o limite conta por
  usuário, com teto geral, e a tentativa é contada antes da derivação. Só a senha recusada gasta a
  tentativa: arquivo ilegível ou gravação que falha a devolvem. O teto geral atingido vai ao diário
  (`sync.login_teto_connect`), uma vez por janela. Um nome vive num cofre só: conta de convidado nova não
  toma o nome do dono nem de um convidado do cofre antigo, e `/api/sync/guests` não grava convidado com
  nome de conta nova.
- **Liberação de aparelho uma vez para a conta** (antes era máquina por máquina). Um aparelho já liberado
  libera o novo com um toque, conferindo o código (`install_code`, o mesmo no celular, no Hangar e no
  serviço). Leitura da conta recusada com o serviço no ar (máquina pendente, desconhecida ou revogada:
  403 `device_revoked` ou 409 na lista pedida com a chave da máquina) suspende os
  aparelhos que entraram pela conta e os aprovados por eles, até a próxima leitura boa: sem isso, um
  aparelho revogado continuaria entrando.
- **Conta antiga** (no cofre de sincronização, como a da convidada na VPS): "Trazer para o Connect" pede uma
  vez a senha de sincronização do dono, recria a conta mantendo a senha da convidada e só então apaga a
  antiga. Nome sem `.`/`@` ganha um nome novo, e o dono é avisado.
- **`hangar-connect-client` não depende do `hangar-core`**, exceção à regra "módulo novo nasce como crate
  próprio sobre o `hangar-core`". É crate folha compartilhado com o `desktop-native`, que entra pelo
  Connect sem servidor local e não pode depender do core: as features de `serde_json` do servidor
  (`arbitrary_precision`) mudariam os números do nativo, e as dependências do core mudariam o lockfile
  dele. O servidor e o `hangar-connect` o usam por cima.
- **Aparelhos desta máquina continuam com tela própria no nativo.** Os aprovados aqui sem vínculo de conta
  e os pedidos pendentes de app antigo (`GET /api/connect/devices`, sem `account_device`) se aprovam,
  recusam e perdem o acesso ali; os que vieram pela conta ficam em "Aparelhos da conta".

Não testado de ponta a ponta antes do merge: o serviço publicado e o login real da convidada pelo celular.

## O Rust atende sozinho o que ainda repassava com trabalho real (10/11/2026)

Primeira metade do fim da reserva do modo python. Com o Rust de pé, o dono não chega mais ao Python
para: texto e broadcast a sessão sem entrada no Rust, fechar sessão, `model-effort`, mods fora do
Rust, publicar `plugin.json`/`plugin-dir` na subida e baixar os preços do models.dev.

Diferenças em relação ao Python, decididas pelo dono:

- Codex rodando direto no tmux só recebe texto com o campo vazio e pronto. Com menu, diálogo, popup de
  barra ou rascunho, 409 na hora (`codex_menu_open`, `codex_composer_busy`), sem fila: o Python
  digitava por cima, e adiar na fila perdia o recado, porque nada drena a fila de um Codex sem ator.
- Comando de barra nesse Codex leva um Enter; o segundo, que o Python sempre mandava, só sai com o
  comando ainda na caixa. Medido no Codex 0.167: depois de um Enter o `/resume` mostra a lista de
  conversas (rodapé `enter resume`), e outro Enter retomaria a que está sob o cursor.
- A caixa do Codex é lida até a barra de estado, com as linhas em branco dos parágrafos: lida só até a
  primeira linha em branco, um texto com parágrafos nunca provava a digitação.
- Shell ou programa desconhecido no pane: 400 na hora. O Python esperava 14 s por um agente nascendo,
  que o Rust adota.
- `DELETE` com processo que não morre: 500 `session_kill_unconfirmed`, com fila, sidecar, convite e
  a fotografia de restauração intactos. `DELETE` de sessão já morta: 200, sem erro de tmux no diário.
- `model-effort` fora do Claude: 409 `erro_model_effort_so_claude` (nenhum cliente o manda).
- Mods fora do Rust: 503; lista de convidado com convite revogado: 410 `erro_convite_encerrado`.
- Preços: resposta válida sem nenhum modelo conhecido conserva a tabela anterior.
- Corpo fora de forma: 422 `erro_corpo_invalido`.

Medido: os testes do lote (936) passam no código novo; dos testes novos, 58 falham no código de
antes e 3 passam nos dois lados por afirmarem o que não mudou. Não conferido: uso real no servidor
do dono e desempenho. Iguais ao Python e ainda abertos: a sonda do `claude` que falha apaga o
`plugin-dir`; tmux que não responde vira 404; Enter sem prova no Codex cru conta como entregue.
Fica no Python até o convidado por login sair dele: `/input`, `/api/broadcast`, `registry.kill` e
`set_model_effort` para quem entra pela 8766.

**Dívida registrada: módulos novos dentro do `hangar-server`.** Estes arquivos nasceram
no servidor, contra a regra "módulo novo nasce como crate próprio":

- `telemetry_log.rs`, `telemetry_scrub.rs` e `telemetry_names.rs` voltaram ao servidor em 30/11/2026
  como estavam antes da opção B: a limpeza usa o `Scrubber` de `diag_report` e os nomes vêm do
  `AppState` (lista, peers, contas). Extrair pede descer o `Scrubber` ao core primeiro.

- `costs/pricing_refresh.rs` mora em `costs/`, que a Task 6 do
  [plano da divisão](../planos/2026-11-06-split-hangar-server.md) leva inteiro para o
  `hangar-costs`, com o `py::normalized_number` de que ele depende. Extrair só este arquivo antes
  criaria um crate que a Task 6 fundiria em seguida.
- `session_write/unowned.rs` e `runtime/close_name.rs` são partes de `session_write` e `runtime`,
  o nó que o plano deixa para a segunda fase (`runtime`/`accounts`/`list`/`session_open`/
  `session_write`). Eles usam `AppState`, `ListBridge`, `RuntimeRegistry` e `ProcessOtherIo`; tirá-los
  agora pede os traits de descoberta de panes, condução do terminal e registro que essa fase define.

Saem do servidor com as áreas a que pertencem, nessas duas etapas do plano.

## Paleta e papel de parede no Rust (10/11/2026)

**Regra.** `hangar-desktop-theme`, sobre o core, atende `/api/desktop/palette` e
`/api/desktop/wallpaper`. Dono autenticado e cliente efetivo local são exigidos nos dois;
proxy e Connect não ganham acesso por chegarem a um socket local. O SCSS Material You é a
única fonte da paleta. Wallpaper vem do ponteiro do desktop fora do Windows e de HKCU
`Control Panel\Desktop`, valor `WallPaper`, no Windows. Conteúdo e ponteiro são relidos em
cada pedido, sem cache de tema/imagem.

**Contrato.** Mantém todos os tokens obrigatórios e as cores extras, o último valor de
declarações repetidas, BOM inicial no SCSS e UTF-8 com substituição. Paleta incompleta ou
ausente conserva o tema do app. Wallpaper exige arquivo regular e extensão permitida;
não passa a validar assinatura. Expansão de usuário conserva o comportamento anterior.
O último aviso é compartilhado entre os dois recursos: sucesso/ausência de paleta limpa,
sucesso/ausência de wallpaper não. Ausências retornam os mesmos códigos 404.

**Transporte.** `hangar-http-file` reúne o código de arquivo já usado por workspace e áudio.
Os consumidores originais o reutilizam sem depender do feature. Imagem do desktop conserva
`Cache-Control: no-store`, MIME, ETag, Last-Modified e intervalos, sem o 304 de arquivo estático.
O modo de cache e o sandbox dos arquivos existentes permanecem; o áudio conserva a validação
de If-Range pelo ETag, e wallpaper aceita também a data conforme o transporte anterior.
Não há leitor, handlers, guarda local exclusiva, fixtures ou testes Python desse recurso.

**Prova do recorte.** Inventário de 24 comportamentos e 25 casos Python existentes, executados
como referência antes da remoção. Os recortes reais azul/vermelho foram preservados em fixtures
Rust. O teste contratual novo falhou com o leitor vazio antes da implementação. Provas focadas
cobrem fontes, transições de diagnóstico, clientes locais/remotos, cache e intervalos; a tabela
de propriedade de rotas foi incluída desde o início. Provas aprovadas são reaproveitadas no PR;
cobertura global fica com o CI. Cabeçalhos de compressão/framing do servidor ficam fora da
comparação da representação, e a fronteira aleatória multipart é comparada pela estrutura.

## Workflows lidos no Rust (10/11/2026)

**Regra.** `hangar-workflows`, sobre `hangar-core`, lê a lista, a execução e o agente dos
artefatos irmãos do transcript. O servidor só resolve a sessão e liga as três rotas
`/api/sessions/{name}/workflows`, `/{run_id}` e `/{run_id}/agents/{agent_id}`. As portas do
dono, do convidado e do Connect conservam seus porteiros; acesso de par somente para
leitura continua sem workflows, conforme a lista de rotas permitidas do porteiro.

**Contrato.** Cada pedido relê os arquivos, sem cache por nome ou estado a limpar na troca
de vida. Completion vence a pasta viva; journal e transcript toleram linhas inválidas e
JSONL não objeto. Preservam-se campos, defaults, ordem, cortes por caracteres Unicode,
resultado estruturado com indentação e ordem de chaves, e os códigos de ausência da API.
A descoberta do transcript vem do Rust. Não há repasse ao Python nessas rotas, nem leitor
ou testes Python conservados para elas; sem Rust, a porta Python usa seu 404/405 padrão.
Nenhum contrato privado do Supervisor foi alterado.

**Armadilhas preservadas.** Detalhe de agente vivo não recalcula tokens/modelo do transcript;
completion continua sendo a fonte desses campos. A última chamada sem alvo válido conserva
o alvo anterior, e resultado e estado fazem leituras separadas do journal. Formato aninhado
inválido que provocava erro interno não vira sucesso vazio. A seleção de nomes de arquivo
conserva a sensibilidade a caixa do `pathlib` na plataforma.

**Provas.** O inventário tem 42 comportamentos e mapeia os 12 testes Python removidos para
testes Rust pela interface pública. A caracterização sobre a base `ed4491fd5` e o leitor
Rust em release produziram oito respostas idênticas. Os testes cobrem as duas correções
históricas de estado/alvo/contagem e JSONL não objeto, além de entrada externa sem pânico,
Unicode, inteiros grandes e releitura após substituir os arquivos. As rotas são conferidas
num roteador isolado, com descoberta nativa e sem backend Python de pé.

**Medição do leitor.** Duzentas chamadas por operação, mesmos artefatos e sem repetir o lado
Python: p95 de lista 0,559 → 0,218 ms, execução viva 0,215 → 0,089 ms, agente vivo
0,233 → 0,044 ms. CPU do recorte 0,170 → aproximadamente 0,06 s; RSS máximo dos processos,
incluindo runtime, 47.444 → 4.864 KiB. Esses números são dos leitores locais, não da
latência HTTP ou do servidor inteiro. Runners e projetos continuam fora desta migração.

## Plugins do Claude na tela: a CLI oficial na pasta principal (09/11/2026)

A tela de Plugins chama `claude plugin …` (CLI 2.1.319) com a pasta padrão `~/.claude`, sem
`CLAUDE_CONFIG_DIR`. Provas feitas em pastas de config descartáveis, salvo a do reabrir:

- **Saída em JSON.** `list --json` (0,4 s), `list --json --available` (2,7 s) e
  `install|uninstall|enable|disable|update … --json` imprimem o JSON na última linha da stdout; na
  falha vem `outcome: failed`, `failureCode` (`not_found`, `not_installed_at_scope`), o `✘` na stderr e
  rc 1. `plugin details` só sai em texto. `marketplace update --json` exige nome; sem nome e sem
  `--json` atualiza todos e só imprime texto.
- **`--` e `-s user` são aceitos** em install, update, enable, disable, uninstall e em
  `marketplace add|update|remove` (`install -s user --json -- -x@caveman` tratou `-x@caveman` como id).
  `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`, `DISABLE_AUTOUPDATER=1` e `DISABLE_UPDATES=1` não
  atrapalham add, install nem update.
- **Versão nova.** O `update` compara a versão: `version` do `plugin.json` do plugin no clone do
  marketplace, senão a da entrada do `marketplace.json`, senão 12 caracteres do `HEAD` do clone.
  Conteúdo mudado sem versão nova responde `up_to_date`. Fonte externa (`source: url` + `sha`): a
  versão é a do `plugin.json` naquele commit e o `version` da entrada é ignorado; sha novo com a
  mesma versão também dá `up_to_date`. Por isso, para fonte externa, a versão nova não se descobre
  pelo disco.
- **Remover apaga a chave.** `uninstall` e `marketplace remove` tiram `enabledPlugins[id]` do
  `settings.json`; o espelho de contas não apaga o que falta no principal. Depois de remover, o
  Hangar grava `false` no principal.
- **Sem trava no `settings.json` nem no `installed_plugins.json`.** A CLI grava os dois por tmp +
  rename; só `known_marketplaces.json` (pasta `.lock`, com queda para gravar sem ela) e
  `.claude.json` têm trava. O cadeado do Hangar só coordena o próprio Hangar; o estado é sempre
  relido do disco depois da operação.
- **`autoUpdate`.** Mora em `extraKnownMarketplaces.<nome>.autoUpdate`; a abertura copia o valor para
  o `known_marketplaces.json` (`Synced autoUpdate=false from settings for marketplace: caveman`).
  Pelo código, o settings vence e, sem a chave, vale `true` só para os marketplaces oficiais.
  Não provado na prática: a passada de atualização só roda com login, até 10 min depois de abrir.
  Nomes no pacote 2.1.319, de onde `disk.rs` copiou as regras: embutido `ptt`, oficiais `fbt`
  menos `rf`, precedência `BVe`, forma do `shownCommand` em `mrt`/`sMo`.
- **Reabrir não reconcilia a conta.** Com `watch@claude-video` desligado no principal, o
  `POST /recarregar` de duas sessões de `~/.claude-claude-200-3` deixou a cópia da conta com `true` e
  a skill carregada; uma sessão nova na conta reconciliou (`false`, sem a skill). Corrigido: toda
  subida de processo Claude em conta do Hangar reconcilia a conta antes (`reopen_by_spec`, e no
  `gateway.rs` o `launch_if_needed` e o `reopen_headless_locked`, que cobrem `adopt_now`, acordar e o
  religar depois de queda); a escolha de plugins da conversa segue valendo por cima. Falha na
  reconciliação não sobe o processo: o reabrir responde 409 e a sessão sem terminal fica com
  `headless_nao_subiu`.

## Novidades da atualização automática gravadas pelo servidor novo (10/11/2026)

**Regra:** o servidor que acabou de subir compara a versão em uso (pacote) ou o `HEAD` (checkout) com a
última que ele viu em `~/.hangar/update-news.json` e grava ali as novidades que chegaram; cada aparelho
guarda um cursor no mesmo arquivo e lê `GET /api/update/arrived?device=<id>`, marcando visto por
`POST /api/update/arrived/seen`. Aparelho que nunca falou com o servidor recebe só o que chegou nas
últimas 24 h: na primeira atualização para esta versão todo aparelho é desconhecido, e começando no
ponto atual ninguém veria o que ela trouxe. Volta para a versão de antes (a nova não ficou de pé) apaga a
chegada que ela tinha gravado; `update-news.json` ilegível recomeça vazio, com aviso no log, porque
travado nenhuma atualização futura seria gravada.

**Caso que motivou:** a tela de Plugins chegou pela atualização automática das 08:26 (0.1.0.9940 →
0.1.0.9967). O clique em "Atualizar?" às 08:59 achou o servidor já na versão nova, a lista de
novidades veio vazia e "O que chegou para você" não abriu. A lista só existia no aparelho que clicava
(`novidades-pendentes.json` no nativo, `update.whatsNew.v1` no Expo).

**Por que na subida e não no executor:** o executor da atualização roda o binário que estava de pé
(`update/executor.rs`, `current_exe`); gravar ali deixaria a atualização que instala o recurso sem
registro e toda gravação um passo atrás. No checkout, a comparação é `from..HEAD`: depois do pull,
`HEAD..alvo` sai vazio.

**Limites:** servidor antigo responde 404 e o cliente não mostra nada; depois de atualizar ele já roda a
versão que tem a rota, por isso o clique não guarda reserva própria. Marcação de visto que falha na rede, seguida de reabertura,
mostra o modal de novo. O nativo lê só o servidor local, como antes.

## Editor, shell e terminal externo no Rust (11/11/2026)

As rotas `POST /api/sessions/{name}/open-editor`, `/shell` e `/open-terminal` são atendidas
pelo `hangar-server`, com os efeitos no crate `hangar-session-tools`, sobre o `hangar-core`.
Os clientes conservam os endpoints. Os handlers e o criador de shell Python foram retirados;
as portas sem Rust recebem o 404 padrão das rotas removidas, sem lançador de reserva.

O shell continua separado, chamado `term-<nome>`, e a marca `@cp_hidden` comprova que pertence
ao painel. Uma colisão sem marca recusa antes de qualquer efeito. Reabrir conserva o trabalho;
o diretório de nascimento diferente exige encerrar e conferir a saída antes de recriar.
Os consumidores de lista, fechamento e renomeação já leem essa mesma identidade no multiplexador.
A recuperação de escopo só repete a criação sem prefixo quando a sonda confirma a recusa do systemd;
timeout não repete uma criação que pode ter acontecido.

Editor lê a configuração viva e recebe a pasta como argumento único, sem shell. O emulador
conserva a ordem e os argumentos dos seis programas já aceitos, o alvo exato, a espera de 300 ms
e o stderr em arquivo comum. Os processos gráficos recebem o ambiente sem a autoridade privada
do servidor Rust. No Unix o emulador nasce em sessão própria; o editor não muda sua política.
Erros e comandos lentos do multiplexador continuam no diário do servidor.

Evidência: testes públicos do crate para reuso, colisão, falhas e processos; testes HTTP
`tests/it/session_tools.rs` para autorização, guarda de transferência, configuração viva,
redirecionamento e ausência de chamadas ao Python. A caracterização do Python e o diferencial
do shell ficam nos artefatos locais da migração. As provas com emulador falso verificam argumentos,
ambiente e saída do processo; não comprovam uma janela gráfica real nem medem desempenho.

## Reset extraordinário libera a conta Claude marcada como esgotada (12/11/2026)

Uma conta com 60% de uso semanal ainda era tratada como 100% na abertura e excluída da
troca automática: o reset extraordinário tinha devolvido a cota antes do prazo guardado em
`limit-spent.json`. O percentual exibido estava certo; o bloqueio antigo prevalecia sem
comparar quando cada informação foi observada.

A marca guarda o prazo e o momento em que o limite foi detectado. A abertura, a escolha de
destino durante uma conversa e o diagnóstico usam a mesma reconciliação: leitura posterior,
com janelas legíveis e abaixo do limite de admissão, libera a conta. A consulta Claude é
datada no início, para uma requisição que já estava em voo não substituir um limite mais novo.
Cache anterior, cota desconhecida, login vencido e janela ainda cheia conservam o bloqueio.
A recusa de autenticação continua separada: cota disponível não comprova login recuperado.

O formato anterior guarda só o prazo; a data do arquivo serve de referência conservadora.
Marca antiga com até uma hora de duração pode ter vindo de recusa de login e conserva o bloqueio.
As marcas normalizadas mantêm sua referência quando outra conta é gravada. Uma falha posterior
de rede não desfaz a recuperação já comprovada pela última leitura boa preservada no cache. As provas de
regressão cobrem a decisão de abertura, a rotação, o reinício e o formato anterior, com
arquivos temporários e relógio controlado. O reparo local removeu somente a marca antiga;
uma sessão criada pelo Hangar abriu na conta pedida antes e depois de reiniciar o serviço.

## Consulta automática da memória (13/12/2026)

Na primeira solicitação elegível, o servidor consulta o índice local por até oito termos
e só usa o provedor se as palavras não trouxerem evidência suficiente. A autorização
anterior para consultas explícitas não cobre esse uso. Clientes antigos e projetos sem
o aceite específico mantêm somente o texto local. A busca não envia o texto de arquivos,
comandos, URLs, anexos ou mensagens detectadas como internas. A retirada de termos e os
filtros de segredos são precauções e não tornam o pedido anônimo.

A busca local exige dois termos, uma consulta de termo único ou a presença do
identificador pesquisado. Se a busca não trouxer evidência e houver autorização, o
Qwen pode sugerir a primeira nota com cosseno de ao menos 0,65 e distância de ao
menos 0,04 para a segunda, quando houver. Os limites são experimentais.

O objetivo é recuperar uma decisão sem inserir outra fala na conversa. Há no máximo uma
tentativa por conversa e nenhuma fila para um turno posterior. Uma marca opaca local
impede repetir a busca após reinício. O conteúdo da resposta é relido na entrega.
[Provas dos canais por agente](harnesses.md#memória-no-primeiro-pedido-útil-13122026).

## Sincronização da memória privada (13/12/2026)

A sessão privada fornece ao dono o projeto atual. A ação `sync` em `POST /api/memory` exige
essa sessão, sua vida e seu escopo. Só a conexão local direta ou um aplicativo aprovado
por bilhete do Connect pode administrar a troca. A cadeia de aprovação exclui credenciais
emitidas com a senha para servidores. O agente, o convidado e o Sonho não aprovam vínculos.

Cada lado assina um cartão Ed25519 com os dois identificadores de máquina, escopo local,
geração aleatória e chave pública X25519. O dono compara os códigos fora do transporte.
O segredo da instalação fica separado da chave do cofre, no Secret Service ou Credential
Manager. Sem chaveiro compatível não há troca. O par de cartões define o canal. HKDF
separa as chaves por contexto. Cada envelope usa AES-256-GCM, nonce aleatório e assinatura
sobre o contexto e o conteúdo cifrado. Sentido e finalidade fazem parte da autenticação.
O recibo identifica o envelope que o destino aplicou. Os arquivos de autorização ficam
fora da pasta de memória para que restaurar o acervo não restaure permissões revogadas.
Uma restauração de toda a instalação, inclusive autorizações e chaveiro, exige revisar
novamente os vínculos nas máquinas confiáveis.

A rota de dono `POST /api/memory/exchange` aceita lotes da geração autorizada. O diário
local encadeia cabeçalhos por hash. A mudança identifica a nota, as versões anteriores
e a operação. Cada máquina encaminha o que incorporou, inclusive de outros pares
autorizados. Quem assina é a máquina que remete o lote. Uma máquina autorizada a escrever
pode alterar qualquer nota desse projeto. A relação de confiança é entre máquinas do
dono. O protocolo não restringe outros poderes administrativos já concedidos no servidor.

A transferência carrega os textos vigentes, metadados de origem, referências e marcadores
de exclusão. O SQLite, os vetores, as transcrições e a fila de execução ficam locais.
O teto é 180 KiB por lote antes de cifrar e 512 KiB por corpo HTTP. O destinatário grava
as revisões Markdown, invalida o índice e persiste o cursor antes de confirmar. Uma
interrupção deixa um registro de recuperação que a próxima abertura conclui. Uma lacuna
devolve o último cursor contínuo. Se o hash divergir, o remetente volta ao início.
Edições concorrentes terminam na versão mais recente pela data e, no empate, pelo hash; a
outra continua no histórico.
O marcador de exclusão continua no diário mesmo durante uma cópia completa.

O Sonho identifica até 128 fontes por hashes do conteúdo portátil, além da evidência
visível. Uma revisão recebida impede consolidar as mesmas versões de novo, inclusive se
chegar durante a geração. Editar uma fonte ou desfazer a revisão volta a permitir análise.
Duas rodadas inteiramente offline podem terminar de forma independente. Uma rodada sem
achados não produz revisão para enviar. A sincronização não reserva nem executa tarefas.

O intermediário recebe `POST /api/memory/deposit` somente após o dono habilitar o depósito.
Cada sentido tem uma caixa derivada do segredo do par. O depósito guarda os envelopes
e substitui o lote pelo recibo cifrado do destinatário. A origem mantém o cursor pendente
até verificar esse recibo. A cota é 64 MiB ou 1.024 arquivos no total, com até 32 lotes
pendentes por vínculo. A coleta descarta arquivos vencidos após sete dias na próxima
rodada ou operação. Revogar tenta limpar as caixas. Se o depósito estiver indisponível,
a expiração limita a retenção. Um intermediário que omite ou apaga lotes pode atrasar a
entrega. A cópia local continua disponível para reenvio.

### Máquinas do dono sem cartão (15/12/2026)

As máquinas pessoais são do mesmo dono e já se controlam pelo token da frota (`peers.json`),
então o cartão conferido à mão por projeto não protegia nada que esse token não alcance. A cada
volta do sincronizador, a máquina lista os projetos e as camadas da memória (os de captura pausada
ficam de fora), guarda o próprio cartão e o oferece a cada máquina ligada da frota pela rota de dono
`POST /api/memory/link`, com a credencial de dono da máquina de destino que as outras guardam no
`peers.json`. Quem recebe confere que a memória está ligada, que o cartão se diz de uma máquina
ligada da frota diferente dela e que é para ela. O cartão não prova sozinho de qual máquina veio:
quem tem a credencial de dono já grava e apaga notas por outras rotas; abre o mesmo projeto pelo identificador
(o projeto nasce do remoto do Git, igual nas duas máquinas) e responde com o próprio cartão. As duas
ofertas ao mesmo tempo terminam no mesmo canal. O depósito é escolhido por máquina: vale para
todos os projetos e camadas ligados a ela, e o projeto novo já nasce com ele; o primeiro vínculo de um
projeto ainda pede a resposta direta da outra máquina. A cifra dos envelopes, os recibos e o depósito não
mudam. Trocar o nome desta máquina na frota refaz os vínculos com um cartão novo. Tirar a máquina do `peers.json` faz a outra recusar os lotes e novas ofertas dela.

Duas versões concorrentes da mesma nota não esperam mais escolha: as duas máquinas escolhem a de
data mais recente (empate pelo hash) e gravam a mesma entrada de junção, e a outra versão fica no
histórico da nota. Versões em conflito gravadas antes disso se resolvem do mesmo jeito no próximo
lote recebido ou ao consultar o estado da sincronização.

As escolhas da memória (ligada, modo, modelo e reserva dos resumos, busca por significado e envio
do primeiro pedido) vão às outras máquinas por `POST /api/memory/settings/peer`, com carimbo em
milissegundos e a máquina de origem para desempatar; vale a escolha mais nova. Um modo de resumo
que depende do que a outra máquina não tem (API, conta, CLI) fica como estava lá, com o modelo dela; quem
recebe repassa a escolha às demais como chegou e confirma só as máquinas a que entregou. Cada versão
guarda o conteúdo completo, e uma escolha feita depois troca nele só os campos que mudou, sem apagar
nas outras o que esta máquina não aplicou. A busca por significado
escolhida chega também à máquina sem a chave do OpenRouter, que continua só com texto até ter a
chave; as camadas Pessoal e Conhecimento continuam só com texto e não são indexadas. A pasta das memórias é
de cada máquina. Logo depois da atualização, sem carimbo em nenhuma máquina, a que tem a memória ligada
manda as escolhas dela na primeira volta como linha de base, que perde para qualquer escolha feita depois.
A tela que troca a busca com a memória já desligada recebe recusa, e o carimbo que falha ao ser gravado
volta como erro. As permissões antigas por projeto que o `semantic.json` ainda traz são apagadas sozinhas,
e trocar só o envio do primeiro pedido mantém a autorização da indexação em andamento.

### Um item com defeito não para a sincronização (22/12/2026)

Continuam tudo ou nada: assinatura, canal, idade e versão do lote, corrente de hashes, `sync.json` ilegível e lote corrompido no depósito. O resto sai sozinho:

- **Mudança recusada por quem recebe** (texto que não confere, lugar ocupado, pasta ou atalho no lugar do
  arquivo ou da subpasta): entra só o cabeçalho e as outras do lote entram. Vale também para exclusão e
  Desfazer: se a nota existe aqui, a remoção espera na mesma lista; se nunca entrou, a remoção é registrada
  sem tocar em nenhum arquivo. Na exclusão, o ID fica excluído também no Git daqui e não volta em nenhuma
  máquina: criar com ele é recusado, e título igual ganha outro ID. No Desfazer, criar de novo com o mesmo ID
  viaja como versão nova. O motivo fica em `held` no `replica.json` e em `places`, no campo `refused`,
  separado de `unreadable`, porque a nota pode abrir normal na versão de antes. A recusa sai quando uma
  versão mais nova entra, quando o vínculo não existe mais e quando o remetente refez o histórico e a
  versão não voltou nele. Referência do Git ilegível de uma nota só segura essa nota, com motivo `io`.
- **Id inválido:** o cabeçalho não entra no diário nem segue para uma terceira máquina, que na versão
  anterior recusaria o lote inteiro por causa dele. Cada versão pulada fica em `held` com a posição dela,
  e a versão do programa que passar a aceitar o id pede todas desde a primeira. Enquanto faltar a anterior,
  só a nota espera. Limite: a versão anterior do programa apaga essa espera, e na volta nada avisa da nota
  pulada até chegar outra versão dela ou o dono usar "Tentar de novo agora" em quem envia.
- **Desfazer que espera não prende a escolha entre versões concorrentes:** o texto que ele cobre fica fora
  da escolha, e as outras versões seguem, mesmo que ninguém repita o Desfazer.
- **Nova tentativa:** todo lote aplicado é confirmado, também no depósito. O recibo devolvido leva a posição
  de antes da recusada quando o arquivo local muda, o servidor reinicia ou passa uma hora; na falha de disco
  (`io`), logo na primeira vez e depois a cada minuto, durante uma hora. O remetente repete a página dela e
  volta para onde estava. O pedido fica marcado em `held` até essa página chegar, e o recibo gravado no
  diário não recua: os lotes que já estavam no depósito continuam entrando mesmo com o remetente desligado.
  Um pedido novo só sai depois de um lote que não era repetição, para a mudança nova não esperar por ele.
  Quem só fala pelo depósito manda um lote vazio por hora, para o outro lado poder pedir.
- **O remetente sabe quantas não entraram, só no contato direto:** o recibo leva `refused` para quem chama
  a rota com `?refused=1`, porque o recibo da versão anterior recusa campo novo. O do depósito nunca leva, já
  que quem o lê pode ter voltado de versão: só pelo depósito, quem envia não fica sabendo das recusadas, e
  quem recebe as mostra. A ligação com recusadas não aparece em dia.
- **Volta para a versão anterior:** ela apaga `held` e `unread` do diário. Uma vez por partida, o servidor
  procura cabeçalho de ponta sem texto e remoção não aplicada, pede de novo a quem mandou e republica a
  nota daqui cujo texto registrado não se lê. Se ninguém tem o texto, só pergunta de novo na partida seguinte.
- **Texto que não confere com o registrado, em quem envia:** o arquivo legível vira revisão nova e viaja.
  O ilegível, como a nota que não se lê nem no arquivo nem no Git, vai só com o cabeçalho ou fica fora do
  diário (`unread`) e entra quando voltar a ser lido. Antes de regravar, o arquivo que não está assim no
  Git é copiado como `<id>.md.edited-<hex>`: a regravação só leva os campos conhecidos do cabeçalho.
- **Aprovação ilegível:** o vínculo fica no livro sem poder ser usado, e nada regrava a aprovação. A
  ausente ou diferente continua tirando o vínculo.
- **Recusa e máquina fora do ar são problemas diferentes** (`refused` aparece na tela, também com depósito;
  fora do ar não). Lote do depósito que não pôde ser aplicado é `memory_sync_apply_failed`, não falha do
  depósito.

## Decisões da equipe por projeto (13/12/2026)

A beta é opcional. A ação `team` de `POST /api/memory` usa sessão, vida e escopo conferidos
pelo servidor. Só o desktop local ou um app aprovado pelo Connect administra a associação.
O dono escolhe o projeto e a organização. Criar o registro ou entrar com o cartão ativa
explicitamente a entrada do Connect. O servidor que cria o registro é a autoridade e a
associação do criador é a única com poderes administrativos. A lista de membros do Connect
é necessária, mas a leitura ou a escrita depende ainda da permissão daquele projeto.
A consulta `GET /v1/orgs/{slug}/members?membership=1` identifica cada associação.
Uma resposta antiga, incompleta ou ambígua impede o acesso. Sair da empresa e voltar
não restaura permissões anteriores. As contas comuns podem ler ou publicar, e a autoria
também depende da associação vigente.

O transporte usa apenas dois POSTs na entrada de convidados. `/api/team-memory/exchange`
recebe a operação e `/api/team-memory/proof` confirma por HTTPS uma intenção em memória
de até 30 segundos. O desafio é de uso único e vincula a operação, o projeto, as duas
associações e os dois endereços. A prova pressupõe que o Connect encaminha cada host
`--guest` exclusivamente à conta correspondente. Redirecionamentos ficam desligados.
O transporte não usa a senha do servidor nem credenciais de convidado. O serviço confere
a permissão antes de solicitar a prova e verifica novamente o diretório antes de concluir.

O rascunho novo e o vínculo ficam em `memory/team-local/<id do projeto>.json`. A prévia envia
só a impressão digital do texto validado. A confirmação verifica novamente o conteúdo,
a conta, a empresa, o projeto, a revisão anterior e o público. Mudanças de acesso cancelam
prévias pendentes. Uma prévia expira em dez minutos e a tela limpa o conteúdo em um minuto,
sem consulta coletiva offline. O agente pode preparar uma nota privada, assim como o
Sonho. A pessoa seleciona, revisa e confirma o texto na tela. Não há consulta coletiva
automática pelo agente, para impedir que material restrito entre na captura privada.

Desde 16/12/2026 a página Memória comanda as decisões sem sessão aberta: `POST /api/memory/team`
com `{project, command}` recebe os mesmos comandos, e `project` é o id local do projeto (o
`project` de dentro do comando continua sendo o do cartão). Sem `project`, `drafts` lista o
rascunho de cada projeto e `published` junta a busca de cada vínculo, 20 por vínculo. A rota
continua exigindo o aparelho do dono e recusa quem apresenta identidade de agente; sem sessão,
ela só alcança projeto que existe nesta máquina, nunca as camadas Pessoal e Conhecimento. Quem
preparou o rascunho a partir de uma nota fica em `team-local/<id>.source.json`, fora do
rascunho que vai à empresa. Ela sai antes de o rascunho nascer, ser trocado, publicado ou
descartado, e a nova é gravada depois dele: uma falha no meio deixa o rascunho sem origem. O caminho com
sessão (`team` de `POST /api/memory`) segue igual para as telas antigas.

O registro usa `memory/projects/<projeto>/decisions.sqlite3` com índice FTS5 próprio e
paginação de vinte decisões. A revisão substituída ou retirada sai do índice. A auditoria
guarda autoria, revisão, sequência, horário e identificadores de integridade. Divergências
de revisão ficam em até 1.024 registros de conflito, sem o texto recusado. Para recuperar
um servidor preservando o registro, faça cópia consistente das pastas `projects` e
`team-local` com o processo parado. Restaure-as com o servidor parado, confira as
permissões e mantenha a associação original do administrador. Se o endereço mudou,
reconecte e distribua o cartão novo. Restauração de backup pode desfazer revogações
locais posteriores à cópia. Revise o acesso antes de disponibilizar o servidor.

## Busca por significado na memória privada (13/12/2026)

A escolha é uma só, em `PUT /api/memory/config` (`semantic` e `first_prompt`), e vale para todos
os projetos e camadas; cada projeto deriva dela o próprio aceite. A API do dono em `/api/memory`
usa `semantic_status` para o estado do projeto; a ação antiga `semantic`, de autorizar projeto a
projeto, saiu. A autorização antiga por projeto também deixou de valer: quem a tinha escolhe uma
vez nas configurações. O aceite depende da vida e do projeto resolvidos no servidor, da ativação
da beta e do perfil exato. O MCP e a CLI podem consultar, mas não mudar a permissão. A pesquisa do aplicativo exige a confirmação ativa do projeto
em `query_consent`. Assim, um cliente antigo não envia sem querer um rascunho ao voltar
da leitura. O servidor resolve primeiro a chave OpenRouter vinculada a `memory_semantic` no
cadastro central de Chaves de API (`api-keys.json`, `0600`) e, sem vínculo, mantém leitura
somente-leitura da entrada legada `OpenRouter Memória` do Cofre local (política **Liberada**),
sem copiar o segredo do Cofre para texto puro. A credencial não entra no ambiente dos agentes,
nas preferências da memória, nos retornos HTTP nem no diário.

A indexação usa lotes de até oito textos. A pendência vem da diferença entre as revisões
vigentes e o índice, sem uma segunda cópia do texto em uma fila. Antes de aceitar a resposta,
o servidor confere novamente a autorização, o lote e as revisões. Uma troca de geração
descarta a resposta em trânsito. O banco `vectors.sqlite3` de cada projeto é descartável.
As referências em construção coexistem com as publicadas até a troca transacional.
Se uma nota mudar durante uma chamada paga, só os vetores cujos textos continuam vigentes
são aproveitados. Lote sem resposta ou recusado é tentado de novo sozinho, por projeto, depois de
5 min, 15 min, 1 h e então a cada 6 h; a contagem fica em `memory/unconfirmed-<sha>` e atravessa o
reinício (a marca vazia da versão anterior, que suspendia para sempre, pode tentar já). Um lote custa
menos de um centavo: a cobrança dobrada é aceitável, a suspensão permanente não. Lote recusado cai
pela metade até a nota ruim ficar sozinha; recusada três vezes seguidas já sozinha (a recusa do lote
maior não conta contra ela, e a contagem recomeça quando o texto sozinho no lote é outro), e só se o
provedor aceitar um texto de sondagem, ela entra na tabela `skipped` do índice (nota, revisão e status
HTTP) e volta a ser enviada quando for editada. O projeto só aparece como suspenso a partir da terceira
falha seguida, e o resumo de todos nomeia em `failing` quem falha, sem contaminar o estado geral. Os apps
só mostram esses nomes quando nenhum projeto está bem; com algum pronto, a falha fica no diário, porque a
tentativa é automática. `indexing: true` diz que ainda há projeto no preparo mesmo com o geral pronto. As autorizações em `memory/semantic.json` usam a geração do arquivo
principal, cujo formato anterior continua válido. Uma divergência bloqueia o envio.
Só há reaproveitamento quando o perfil e o hash do texto coincidem. Um perfil diferente
exige novo aceite. Trocar o modelo que resume não altera o modelo dos vetores.

O [Qwen3 Embedding 8B](https://huggingface.co/Qwen/Qwen3-Embedding-8B) recebe a instrução
de recuperação só na consulta. A [API de embeddings](https://openrouter.ai/docs/api/api-reference/embeddings/create-embeddings)
deve retornar o mesmo modelo, as posições dos textos e 4.096 valores finitos por item.
A normalização L2 permite comparar os vetores por produto escalar. O pedido fixa
`provider.zdr=true`, `data_collection=deny` e teto de US$ 0,02 por milhão de tokens de entrada
no [roteamento do OpenRouter](https://openrouter.ai/docs/guides/routing/provider-selection).
O cliente espera no máximo cinco segundos pelo vetor de uma busca explícita. O prazo de
indexação é separado. A aplicação não muda de modelo para contornar falha ou falta de cota.

### Comparação de recuperação

O ensaio fixou antes das chamadas 32 notas fictícias de uma biblioteca e 32 perguntas
em português, com uma nota correta por pergunta. Eram oito consultas literais, oito
paráfrases, oito identificadores parecidos e oito perguntas sobre notas maiores com
quatro seções cada. Essas oito notas tinham de 210 a 218 palavras. O teste avalia
distratores, sem medir a qualidade no limite da janela do modelo.

| Representação | Primeiro lugar | Entre as cinco primeiras | Vetores | Custo para indexar |
| --- | ---: | ---: | ---: | ---: |
| Texto (FTS5) | 16/32 | 16/32 | 0 | US$ 0 |
| Nota inteira | 31/32 | 32/32 | 32 | US$ 0,00003825 |
| Seções com título | 32/32 | 32/32 | 56 | US$ 0,00004050 |
| Inteira e seções | 32/32 | 32/32 | 64 | US$ 0,00006828 |

O FTS5 exige todos os termos e acertou as consultas literais e os identificadores.
Na pergunta sobre retirada por outra pessoa, a nota inteira ficou em terceiro e o
trecho relevante em primeiro. Foi a única diferença. O índice usa o título da nota e cada
seção de nível 2, preserva o preâmbulo e mantém inteiro o texto sem divisões. Ignora
subtítulos em blocos de código cercados. Agrupa títulos em excesso em até 64 grupos.
Para não exceder o limite do lote, só então recorta uma unidade maior que 22.000 bytes
com aproximadamente 512 bytes de sobreposição. A nota recebe a melhor pontuação de seus
trechos. A fusão por posição recíproca, com constante 60, manteve os acertos. Os oito
identificadores dispensaram consulta externa. Este conjunto pequeno não prevê a taxa
de acerto de outros projetos.

Com os vetores reais já coletados, a prova do servidor Rust em debug pela rota HTTP em
memória acertou as 32 perguntas na primeira posição. O SQLite vetorial ocupou 987.136 bytes.
Os sete lotes locais levaram 71 ms. A mediana das consultas sem rede foi 12,1 ms e o
percentil 95 foi 12,9 ms. A prova completa usou 0,61 s de CPU. O RSS do processo de teste
passou de 148,6 para 191,9 MiB, incluindo código e bibliotecas carregados. A parcela anônima
cresceu 128 KiB. Essas leituras de processo não isolam o consumo de um servidor em produção.

Na comparação externa, 19 respostas com 96 vetores únicos registraram 7.829 tokens e
US$ 0,00007829. Uma tentativa excedeu o prazo sem recibo. Os custos da tabela reaproveitam
os mesmos textos e não devem ser somados. Nas oito consultas avulsas a mediana de rede foi
2,23 s e o máximo foi 11,32 s. Duas ultrapassaram cinco segundos. A classificação acima
usou vetores disponíveis e o aplicativo volta ao texto quando o prazo vence.

## Memória privada do Hangar (13/12/2026)

A beta usa a pasta do dono no servidor. A chave do projeto distingue origens Git, forks e
pastas locais. Worktrees e origens equivalentes usam a mesma chave. Vincular uma pasta sem
Git exige ação do dono e não move arquivos. A pasta de trabalho vem da sessão descoberta
pelo servidor. Um cliente do dono começa com uma busca por sessão e vida e devolve o
`scope_id` recebido nas operações seguintes. Mudança de projeto invalida a tela antiga.
O agente apresenta a identidade local e nunca indica outro projeto. A rota `/api/memory`
e a configuração em `/api/memory/config` ficam fora da porta dos convidados.

Desde 16/12/2026 a página Memória abre as notas por lugar, sem sessão: `POST /api/memory/place`
com `place` = `projeto:<id>`, `pessoal` ou `conhecimento`. O motivo é a página nova mostrar
todos os projetos e as camadas de uma vez; exigir uma sessão aberta em cada projeto deixava de fora
justamente os projetos parados, que são os que o dono quer revisar. O projeto só abre se está na
lista desta máquina e a pasta dele existe; o id de uma camada pelo prefixo de projeto é recusado.
Leitura, gravação, fixação (com `expected_revision`), exclusão confirmada, pausa, exportação,
importação e desfazer passam pela mesma trava da memória e pelos mesmos caminhos do dono com
sessão. Equipe (`share`) e sincronização (`sync`) continuam exigindo o aparelho do dono. A
listagem pagina de 30 em 30, ordenada pela nota mais nova, pela mais lida ou só as nunca lidas, e
cada nota leva o uso dela. A página busca só por texto, mesmo com "texto e significado" ligado:
a consulta por significado depende do aceite da sessão e do envio do texto, que ela não tem. Com
texto, a listagem pagina dentro dos 100 primeiros acertos e marca `total_capped` quando bate no
teto. A sincronização pela página vale só para projeto, como no caminho com sessão. Ensinar, importar e esquecer pela página entram nas últimas ações como
ação do dono, sem somar no uso dos agentes. O caminho com sessão segue igual para as telas antigas.

A fonte de verdade fica em `~/.hangar/memory/private/<projeto>/` como um bundle **OKF v0.2** com
repositório Git local: um único `<id>.md` por nota ativa (frontmatter YAML OKF v0.2 com `type`,
`title`, `description`, `status`, `generated`, `sources` e bloco de extensão `hangar:` + corpo
Markdown), `index.md` (`okf_version: "0.2"`) e `log.md`. A gravação compara `expected_revision`
sob trava e cria um commit no Git local, registrando refs internas (`refs/hangar/notes/<id>/rev/<n>`,
`deleted`, `undone/<n>`) sem duplicar arquivos de revisão no diretório. Em conflito, o cliente
recarrega a nota antes de editar. A marca de exclusão impede leitura e reindexação mesmo após
reconstrução do índice ou `git pack-refs`. O desfazer de uma importação remove o arquivo do
working tree mantendo a revisão no Git para permitir uma reimportação explícita. O arquivo
`index.sqlite3` (ignorado no `.gitignore`) contém a busca FTS5 e os vínculos. Com o servidor
parado, remover apenas esse índice faz a próxima busca reconstruí-lo. Uma interrupção entre a
invalidação e a publicação do Markdown deixa a releitura pendente. As relações entre notas usam
links Markdown padrão do OKF (`[Título](/<id>.md)`), preservando o destino ao trocar o título.
Evidência declarada ainda requer conferência. A busca corrente exclui revisões inválidas,
superadas e conflitantes.

Nota que não pode ser lida (cabeçalho quebrado, acima de 128 KiB, atalho, `.md` solto) fica fora só
ela: o índice guarda o id, o motivo e o carimbo do arquivo na tabela `unreadable`, o log avisa uma vez
(`memory_note_unreadable`), `places` a devolve em `unreadable` e ela volta quando o arquivo mudar.
Gravar por cima dela continua recusado; a revisão da conversa deixa de fora só a entrada dela, e o
resumo, só a decisão dela.
Exportar o projeto é recusado com o nome da nota (409 `memory_note_unreadable`); a nota publicada cujo
arquivo sumiu sai na exportação com a versão do Git, e só recusa se essa também não puder ser lida.
Na sincronização vale a versão publicada no Git. Antes de a versão, a exclusão ou o Desfazer de outra máquina
mexer no arquivo, o ilegível é guardado como `<id>.md.unreadable-<hex>` e o editado à mão, diferente do Git,
como `<id>.md.edited-<hex>`. Nenhum arquivo é movido antes de o lote ser registrado. A versão de um lote já
registrado cujo número foi ocupado por outra fica em `<id>.md.received-r<revisão>`, e o lote termina.
O histórico tolerante (`history_view`) devolve as versões boas e, em `unreadable`, as que não abrem. Usam ele a tela, o agente, o
detalhe da noite, a importação, os dois Desfazer (da noite e da cópia que voltou da camada) e a promoção do Sonho, que olham uma
revisão certa e recusam, ou criam outra nota, quando é ela que falta. A leitura estrita (`history`) fica para o Sonho conferir se
uma gravação incerta valeu. O `.hangar-projects.json` que não se interpreta é aproveitado nas entradas boas,
e só quem vai gravar o copia para o lado, como `.hangar-projects.json.unreadable-<hex>`: recusar a gravação travaria todo projeto novo.
O original fica no caminho até o novo entrar no lugar dele, para uma queda no meio não deixar a memória sem registro.
Falha da pasta, do Git ou do índice segue parando o projeto. Camada que falha sai da abertura e da
busca com `memory_layer_unavailable`, sem parar o projeto.

Resumos são opcionais. O modo manual dispensa modelo. A captura automática considera sessões
gerenciadas abertas após a escolha do destino. O lote leva o resumo atual e até 96 eventos
novos em até 16.000 bytes de texto. A verificação a cada 30 segundos tenta concluir após dois
minutos de inatividade, na compactação ou ao encher o lote. O encerramento dispõe de até dois
segundos para registrar a pendência com a identidade e os metadados da conversa.
O servidor confere a geração, a pausa, o projeto inicial, o tamanho e a data do arquivo
antes de retomar o lote sem a sessão aberta. Esses limites são experimentais. O cursor observado e o
resumido são distintos para permitir repetição após falha. A troca de configuração invalida o
trabalho anterior. Se a API mudar durante a pausa da beta, religar volta ao modo manual.
O Sonho compara as fontes lidas antes de publicar uma síntese separada. Desfazer só alcança a
revisão que a rodada criou. A troca de destino e a gravação antiga usam a mesma trava.

Na prova com diretórios temporários, excluir o índice preservou as notas e exclusões.
A revisão encontrou exposição pelo Arquivo e pela Busca após mudança de vida. A proteção
passou a acompanhar a chave e o identificador da conversa, inclusive o UUID nos nomes
datados de Pi e omp. A entrega de conteúdo e a concessão de acesso usam a mesma trava.
Enquanto a mudança de máquina não propaga essa restrição, a saída de uma conversa
que recebeu memória privada fica bloqueada, inclusive se o pacote levar somente o resumo
(superado: [compartilhar conversa que recebeu memória](#compartilhar-conversa-que-recebeu-memória-15122026)).
A proteção vale nas rotas do Hangar. Quem executa comandos com a conta do dono ainda tem
as permissões dessa conta no sistema de arquivos.

## Compartilhar conversa que recebeu memória (15/12/2026)

A trava de 13/12 recusava convite, par de colega e mudança de máquina para qualquer conversa que
já tivesse recebido memória privada. Como toda conversa nova recebe o resumo das notas na partida,
na prática nenhuma conversa podia ser compartilhada: o convite ao colega e o "Enviar convite" da
tela de par devolviam `memory_private_history`. O Hangar existe para o dono parear qualquer
sessão com quem quiser, então a recusa saiu, e com ela o corte que tirava a memória da conversa
compartilhada: a sessão pareada ficava sem as notas justo enquanto trabalhava. Quem o dono convida
vê o que a conversa recebe, por escolha dele. Continua fora da memória só a sessão que o convidado
cria para si. A mudança de máquina não precisa de trava porque a memória já se replica entre as
máquinas do dono; a conversa que chega entra marcada como tendo recebido memória, para o
convidado de lá não a levar. As ferramentas, o resumo e a captura deixam de recusar a sessão com convite
ativo. Isso vale também para o convidado que vê todas as sessões do dono, e quem escreve na
sessão pode pedir ao agente as ferramentas de memória (ler e gravar notas): o dono só convida
quem pode alcançar a memória dele. Marcas `excluded` gravadas antes desta mudança continuam valendo: a conversa marcada só
volta à memória se a marca for apagada.

## Camadas da memória privada (15/12/2026)

Além do projeto, a memória da beta tem duas camadas que valem fora dele: **Pessoal**
(preferências e regras do dono, em qualquer projeto e agente) e **Conhecimento** (referência
reutilizável por tema). Cada uma é um acervo OKF próprio, em `private/_pessoal` e
`private/_conhecimento`, registrado com um ID fixo (`fingerprint("layer:pessoal")` e
`fingerprint("layer:conhecimento")`). O `_` inicial nunca sai do nome de pasta de um projeto, então
não há colisão, e o link entre camadas tem o mesmo caminho em toda máquina. Ler uma camada vazia
não cria a pasta. As ferramentas dos agentes citam as notas das camadas pelo ID qualificado
(`pessoal:decisions/x`, `conhecimento:<tema>/x`); a nota do projeto segue sem prefixo. O tema do
Conhecimento é um segmento só e não pode repetir o nome de uma categoria.

Quem mantém as camadas são os agentes e o Sonho, sem manutenção humana arquivo a arquivo.

- **Abertura:** três blocos, Pessoal, Projeto e Conhecimento, num teto de 9.500 caracteres. O
  Claude Code aceita até 10.000 no `additionalContext`; acima disso o modelo só vê uma prévia de
  2.000. A Pessoal entra como índice (título e primeira frase), até 6.000 caracteres; o Projeto vai
  até 8.500 somados; o Conhecimento traz as notas dos temas da pasta, lidos na raiz do Git e nas
  subpastas do primeiro nível, e uma linha com os outros temas. Bloco cortado termina avisando que
  há mais notas na busca.
- **Ferramentas:** `memory_search` do agente procura nas três camadas e marca a camada de cada
  acerto; `read`, `history`, `save` e `forget` aceitam o ID qualificado; `memory_save` recebe
  `layer` e, no Conhecimento, `topic` obrigatório. A resposta do save traz até cinco notas parecidas
  das três camadas, com o caminho relativo pronto para o link.
- **Primeiro pedido:** a busca automática põe os acertos do projeto na frente, completa com os das
  camadas até dois e traz até duas notas ligadas a eles, um nível só.
- **Importação do Claude:** o tipo `user` vai para a Pessoal; nas pastas da home do usuário, as
  regras (`feedback`) também, e o resto vai para o Conhecimento no tema `geral`. O
  `rules/memoria-do-usuario.md` de cada conta escolhida entra na Pessoal, uma nota por seção `## `;
  o `rules/` de uma conta que é link para o de outra só é seguido dentro da home, e cada arquivo
  real é lido uma vez. A cópia que uma importação anterior deixou no projeto fica superada, com link
  para a nota da camada. Reimportar não duplica. Arquivo que não abre, não é texto ou passa do limite fica fora só ele
  e volta em `skipped_notes` com o motivo; a pasta inteira só falha (`failed_sources`) sem nenhuma nota boa ou acima do
  limite de notas. Em qualquer importação, a nota cujo ID no destino guarda algo ilegível também fica fora
  (`destination_unreadable`): o ID conta como ocupado, também quando só o arquivo vigente está ilegível e o Git ainda tem o
  texto, e nada é gravado sobre ele nem noutro lugar. O texto colado só sai da tela quando tudo que foi marcado entrou.
- **Rota do dono:** `POST /api/memory/layer` com `preview`, `import` e `undo`, para trazer um
  pacote OKF ou Markdown (como a exportação do ai-memory) direto numa camada. O agente recebe 403.
  O desfazer apaga o lote da camada e devolve ao projeto as cópias que ele tinha superado, salvo a
  cópia editada depois da troca. Cópia que não volta não segura as outras: sai em `not_restored`, e repetir tenta só ela.
- **Sonho:** as camadas são revisadas como projetos e ficam ligadas enquanto o Sonho de algum
  projeto estiver, salvo se o dono desligar a camada. A revisão de um projeto recebe o catálogo das
  camadas (até 64 notas e 16 KB, as que mais dividem palavras com o lote primeiro) e pode elevar uma
  nota: a cópia nasce na camada, com a origem no `evidence`, e a original fica superada com link
  para ela. Nota com o mesmo título já na camada vira link, sem cópia; Conhecimento sem tema é
  descartado. Link e substituição aceitam o ID do catálogo como destino. O Desfazer confere o
  projeto e cada camada da rodada antes de gravar em qualquer um. A revisão de uma camada não tem
  catálogo nem elevação.

Limites deste passo: as camadas ficam só na máquina em que foram gravadas, porque a sincronização
nasce da sessão de um projeto; o Kimi não recebe a memória; o Antigravity fica só com a abertura e
a consulta explícita; as telas do dono com sessão buscam só no projeto (a página Memória abre as
camadas pelo lugar desde 16/12/2026); e, enquanto o `memoria-do-usuario.md`
estiver na pasta `rules/` da conta, o Claude Code o carrega e o conteúdo fica nos dois lugares.

## Sonho da memória (13/11/2026)

Fontes: o vídeo "A Anthropic revelou como faz os agentes do Claude corrigirem a própria memória
(Dreaming)", o artigo da Anthropic (anthropic.com/research/components-of-agent-memory) e o cookbook
"Dreaming with a dynamic workflow", de onde vêm os prompts (MIT, aviso no topo de cada um).

Medido no Claude Code 2.1.323:

- O auto-dream já existe no binário (`autoDreamEnabled`), mas o servidor da Anthropic o deixa
  desligado (`tengu_onyx_plover.enabled=false`, `minHours 24`, `minSessions 3`). A trava dele é
  `<memory>/.consolidate-lock`: conteúdo = PID, mtime = última consolidação, vence em 1 h; ao
  terminar o arquivo fica vazio. O sonho do Hangar usa a mesma trava.
- `claude -p --output-format json --max-budget-usd … --safe-mode --setting-sources "" --tools
  Read,Write,Edit,Glob,Grep --permission-mode acceptEdits`: com a chave (`ANTHROPIC_API_KEY` e
  `CLAUDE_CONFIG_DIR` vazio) custou US$ 0,0029 numa tarefa de 7 turnos; com a conta, US$ 0,0027.
  Nos dois o modelo não recebe CLAUDE.md, rules, skills nem memória. Escrita fora do `cwd`, shell,
  leitura de `~/.claude/runtime-config.json`, `~/.ssh/config` e `/proc/self/environ` são recusadas.
- `--max-budget-usd` para entre turnos, não no meio: teto de US$ 0,0001 gastou US$ 0,000245
  (`subtype: error_max_budget_usd`). Por isso o teto de cada chamada é o que resta dividido pelas
  chamadas simultâneas, com folga de 20%.
- Crédito esgotado da chave: "Your credit balance is too low to access the Anthropic API…"
  (texto do binário; não provocado de verdade).
- Volume: o projeto hangar teve 71 transcrições em 14 dias, 1,2 GB de JSONL; só o texto da pessoa e
  do agente mais as chamadas de ferramenta cortadas em 300 caracteres dão ~10 MB, ~2,9 M tokens,
  ~US$ 8 pela taxa do vídeo (US$ 2,70 por milhão de tokens de transcrição).
- As contas da máquina já dividem a pasta `memory/` de cada projeto (`link_memory`); entre máquinas
  nada sincronizava. A pasta é a da raiz git principal: uma worktree escreve na memória do repositório.

Decisões: uma máquina sonha por todas e busca as transcrições nos peers em partes de ≤512 KB
(teto de 1 MiB do `PeerClient`); cursor por sessão em eventos lidos, porque o leitor do Pi depende
do estado desde o início do arquivo; teto do mês só sobre o gasto da chave (é o crédito da
Anthropic), com passagem para a conta Claude de mais folga abaixo de 70% na semana; falha de
analisador recusa a rodada e a memória fica intacta, salvo o teto (ver 01/12/2026); a memória de antes fica 30 dias no registro
da rodada e serve o Desfazer, por projeto. Limite conhecido: nas outras máquinas só a pasta principal
do projeto é gravada, não as pastas próprias de contas.

Prova real (13/11/2026, `chat-suporte-web`, 1 sessão curta, 13 notas): US$ 0,08–0,12 por rodada do
projeto e ~US$ 0,18 da passada do usuário (Sonnet). Três defeitos só apareceram no uso real e foram
corrigidos: o limpador do relatório de problema trocava caminho, IP e hash e fazia a conferência recusar
nota legítima (o sonho tem limpador próprio, só de credenciais, que apaga a credencial em vez de
recusar); o prompt do cookbook reescrevia o `name:` de cada nota para o nome do arquivo (o `name` é o
identificador do Claude Code e fica); e o Desfazer não voltava o cursor das sessões nem a data do último
sonho, então o sonho seguinte não relia o que foi desfeito. A passada do usuário nasce desligada
(`user_memory`): o arquivo global entra em toda sessão e a pessoa liga depois de ler o que ele gera.

Andamento, Parar e "Como sonhou" (15/11/2026). A tela só dizia "Sonhando…" e ninguém sabia se a
rodada travou. O `claude -p` do sonho passou para `--output-format stream-json --verbose` (o `stream-json`
com `-p` exige `--verbose`; a última linha, `result`, tem os mesmos `subtype`, `is_error` e
`total_cost_usd` do modo `json`, medido com uma chamada real de US$ 0,0012). A classificação do erro olha
só essa linha e o stderr: as mensagens trazem o texto das conversas lidas, e a regex de limite de uso
casava com elas. O andamento mora em memória (`dream/progress.rs`, um `watch`) e sai em
`/api/dream/events` (SSE) e em `progress` no status. O Parar é uma marca que fica ligada até o fim da
rodada, conferida por cada chamada antes de começar (as que esperam na fila de 4 também a veem), mata a
árvore do CLI como no prazo, e a chamada morta entra no gasto do mês com zero: sem a linha `result` o
custo não é conhecido, e contar o teto inteiro (como o prazo faz) lançou US$ 12 por uma chamada parada
0,14 s depois de começar, na prova real; ele nunca interrompe a
gravação da memória, porque gravar metade dos lugares deixaria lugar sem Desfazer. Rodada da noite parada
não marca `last_round_at`. De cada chamada fica em `runs/<rodada>/calls/` só o que o modelo disse e as
ferramentas que pediu, com o alvo e o texto escrito (cortado em 4000), passado pelo limpador e em 0600; o
que as ferramentas devolvem (o texto das conversas) não é gravado. Chamada que ficou `running` numa
rodada que não está mais no ar sai como `dream_interrupted`. `CLIENT_API` foi a 11; ao juntar a beta
dos conectores (que estava em 16), foi a 17.

Corte pelo teto e fila que só crescia (01/12/2026). O projeto hangar não fechou um sonho de 14/11 a
01/12 e a fila foi de 47 chamadas (16/11) a 181 (01/12). Três causas encadeadas, medidas em
`~/.hangar/dream/runs`: de 16/11 a 22/11 o organizador estourou os 20 min; em 23/11 ele terminou, mas
`delphi-02` e `jefferson-felizardo` não gravaram, e uma pasta sem gravar segurava todos os cursores;
desde 24/11 os analisadores gastavam exatamente a parte deles (US$ 11,25 de 15: 11,17 a 11,65 por
noite) e o `Payer` recusava o resto com custo 0 (104 de 108 recusas em 01/12), e qualquer recusa
derrubava a rodada antes do organizador. Foram ~US$ 80 sem resultado desde 24/11. A escolha das
sessões usava US$ 2,70 por milhão de tokens; o real foi US$ 0,151 por analisador (média de 01/12, 22
passos de ferramenta cada), quase o dobro, porque cada analisador lê a pasta `memory/` e trabalha em
vários turnos. Decisões: recusa pelo teto adia a sessão em vez de derrubar a rodada; o organizador
junta o que foi lido, o cursor só anda na sessão com todas as partes analisadas, e a adiada é relida
mesmo sem mudar (`ProjectState.deferred`); chamada recusada antes de começar não entra no "Como
sonhou"; notas de outra máquina vão primeiro e nunca são adiadas (sem elas, gravar por cima apagaria o
que só aquela máquina tem); a escolha das sessões usa o custo medido do projeto na última rodada
(`usd_per_char`) contra a parte dos analisadores, e a sessão mais nova entra sempre (a taxa medida em
sessões pequenas superestima as grandes e travaria o projeto), e a sessão maior que o teto anda parte a
parte: o leitor diz até que evento cada parte cobre e o cursor para no fim da última parte analisada
em sequência (máquina que ainda não manda `part_end` só anda inteira); o Desfazer devolve também a
lista de adiadas; sessão cuja leitura falha na noite também fica pendente; a adiada entra no
inventário mesmo fora da janela de 14 dias e não espera juntar três sessões novas; com menos entradas
que as chamadas simultâneas, cada chamada recebe uma fatia maior do teto; e um lugar gravado basta para o cursor andar: a
máquina que falhou tem a memória lida de novo na rodada seguinte e recebe a gravação ali.

Chave sem crédito e conta no limite (01/12/2026). Desde 25/11 a chave do sonho responde "Credit
balance is too low": cada projeto gastava a primeira chamada nela antes de passar para a conta, e a
passada do usuário, sem essa passagem, falhou toda noite com `dream_no_credit`. Em 28/11 a conta
escolhida (só pela janela de 7 dias) estava no limite de 5 h ("You've hit your 5-hour limit") e as
165 chamadas falharam uma a uma, ~4 s cada. Decisões: a recusa por crédito fica no estado
(`key_no_credit`, com a chave mascarada) e as rodadas vão direto à conta por 7 dias ou até a chave
mudar (o "Sonhar agora" tenta a chave de novo, para quem recarregou o crédito); a passada do usuário passa para a conta como os projetos; conta com qualquer janela cheia fica
fora da escolha, e "limite" numa conta passa para a próxima com folga; sem nenhuma, as chamadas que
esperavam param antes de subir o CLI.

Memória que só crescia (01/12/2026). A memória do hangar chegou a 160 notas e 1,5 MB, com o índice em
162 linhas (o Claude Code lê 200). Os prompts mandavam guardar "every fact line and every dated history
line" e "what burned turns", e o teto de notas crescia 30% por noite sem limite: as notas viraram diário
de casos (`feedback-pr-do-hangar.md` com 45 KB de entradas "2026-11-09: …"). Decisões: a nota guarda a
regra, o porquê e como aplicar, ou o estado atual do trabalho, nunca a história de cada sessão; o
histórico de trabalho fechado fica no git; nota até 6 KB; alvo de 90 notas, crescendo 30% até ele e
encolhendo no máximo 15% por noite acima dele (juntar tudo numa noite estoura os 20 min do
organizador); condensar é só do organizador, que roda sozinho (os analisadores rodam quatro por vez
sobre a mesma pasta); o organizador recebe no pedido as 8 maiores notas acima de 6 KB para condensar primeiro.
Teto da noite na conta (01/12/2026): o teto em dólar não diz quanto da semana a conta perde. Antes de
cada projeto e da passada do usuário a cota é relida (o cache dura 5 min e um projeto leva mais), e a
conta que já subiu 3 pontos da janela de 7 dias desde o começo da rodada sai da escolha
(`NIGHT_WEEK_POINTS`). O projeto que começa pode passar um pouco, até o teto em dólar dele.
Tokens (01/12/2026): o registro de cada chamada (`calls/<n>.json`) guarda o uso de tokens ao lado do
custo, somado do `modelUsage` da linha `result`, que acumula todos os turnos (o `usage` do topo não).

## Conectores de trabalho: host Rust e processo externo por capacidade (12/11/2026)

Issue #408. Base do Mission Control do Hangar: ler tickets de sistemas externos sem que o servidor
conheça o fornecedor.

- **Processo externo, linguagem livre.** O conector é um programa do dono, executado sem shell pelo
  vetor `command` do manifesto, com JSON-RPC 2.0 por linha no stdin/stdout. A mesma prova passou com
  o conector Rust do Help e com um conector JavaScript de IDs que não parecem PM
  (`examples/connectors/`): o host não depende da linguagem nem do formato da chave.
- **Capacidade explícita.** `work_tracking/v1` é só leitura (`list`, `get`). Manifesto com capacidade
  desconhecida, versão diferente ou campo extra (token, por exemplo) é recusado; `initialize` com
  `id` ou capacidades diferentes do manifesto também. Ação, evento ou início de sessão entra como
  capacidade nova, nunca como método solto.
- **Vida sob demanda.** Cadastrar e listar não lançam nada. O primeiro pedido lança; 60 s sem pedido
  encerram. Desligar e remover cancelam o pedido em andamento e terminam a árvore (grupo de processo
  no Unix, Job no Windows, pelo `CommandTree` do core); remover só apaga o registro depois da parada.
  IDs de pedido são únicos no servidor, então resposta atrasada de uma vida morta não resolve pedido
  novo; prazo esgotado mata a vida em vez de reaproveitá-la.
- **Distribuição separada do host.** O Hangar fornece o protocolo e o host genérico; o dono instala
  e cadastra cada conector distribuído pelo fornecedor. O host executa o manifesto cadastrado,
  sem substituir seu programa nem acrescentar capacidades. O conector do Help usado na prova
  inicial foi retirado do produto em 15/11/2026 para ser distribuído fora do Hangar.
- **Credencial do fornecedor fica com o conector.** O host não conhece arquivos de login de
  fornecedores. Falta ou recusa de login é `auth_required`, que a rota devolve
  como 424, nunca 401, para o cliente não confundir com a senha do Hangar.
- **Medição.** Conector do Help em release: 6,3 MiB de RSS depois do `initialize`, 10,0 MiB depois de
  listar 100 PMs reais e abrir uma. Sem pedido, nenhum processo de conector existe: o teste de
  ociosidade confirma o fim do PID após a janela.
- **Sem sandbox nesta entrega.** O conector roda com os direitos do dono; só a autoridade do servidor
  (`PRIVATE_ENV_KEYS`) é tirada do ambiente.

## Mission Control: etapas, portão do dono e evidências no Hangar (13/11/2026)

Issue #408. O painel que usa os conectores.

- **O que é do Hangar e o que é da origem.** Título, status e descrição vêm do conector a cada
  leitura. Etapa, sessão ligada, aprovações, evidências e histórico ficam em `hangar-mission`
  (`~/.hangar/mission/`), sem cópia do ticket além de chave, título e link para mostrar. O conector
  continua só leitura.
- **Etapas padrão tiradas do fluxo do plugin Promedico** (iniciar-pm e plano, execução, revisão do MR,
  validação, entrega) e configuráveis por servidor. O plugin não grava em lugar estável a etapa de
  uma PM: a única marca fora da sessão é o status no Help (Revisão de Código depois do push) e o plano.
  Por isso a coluna vem, nesta ordem, do relato da sessão, do status de origem mapeado na etapa e do
  plano da sessão.
- **Portão do dono.** Como o quality gate do Mission Control da builderz-labs (aprovação antes do
  done), a etapa com portão só é passada com aprovação. Pedir ajustes desfaz as aprovações a partir da
  etapa para onde o ticket volta; sem isso, voltar ao portão o deixava aberto (achado da revisão de
  segurança do commit).
- **Evidências ficam no Hangar.** O `finalizar_pm` do plugin proíbe subir registros de execução e
  evidências na PM (caso de 58 anexos), então a validação com prints e vídeos é entregue ao dono no
  painel, e nada sobe ao Help.
- **Sessão achada pela chave.** Como o plugin, a sessão da PM é a da branch `PM-XXXXX` ou a de nome que
  começa pela chave; ligar no painel grava o vínculo e libera a tool. Uma sessão, um ticket.

## Tela de Status (17/11/2026)

Substitui a tela de migração. Mock aprovado pelo Jefferson em 17/11/2026, depois de recusar a versão
em linhas de texto ("só texto jogado na cara do usuário"): resumo de saúde com pontos de atenção,
curvas, linha do tempo, cartões de máquina, barra dividida, colunas por hora e medidores.

- **Retrato único (`hangar_api::status::StatusSnapshot`, `CLIENT_API` 19).** `GET /api/status` e o
  SSE `/api/status/events` (evento `status`), só do dono. Bloco ausente = sem fonte; o cliente
  esconde ou mostra "—", nunca zero. A lista de atenção é montada no servidor
  (`hangar-status/attention.rs`); o texto sai no cliente por `status_attention_<code>`.
- **Produtor só com assinante** (a tela; desde 04/12/2026 também o ícone, ver abaixo), no molde do `ListHub`: servidor e máquina a cada 5 s, processos e
  sessões a cada 15 s, peers a cada 30 s. O amostrador do processo roda sempre (60 pontos, um por
  minuto) para a média da última hora existir. As rotas da tela não entram na linha `api.servidor`
  do diário: a espera dela não pode aparecer como lentidão nos números que ela mesma mostra.
- **Intenção de reinício em crate próprio.** `hangar-restart-intent` registra e consome a marca,
  classifica a saída e lê o estado do executor sobre `hangar-core` e `hangar-boot`, sem depender do
  servidor. Relógio, identidade do processo e journal entram por injeção; o journal do systemd,
  a leitura do nascimento, o estado global de pânico e a telemetria permanecem na composição em
  `hangar-server/src/update/stop_intent.rs`. Os formatos persistidos e as linhas do diário são os mesmos.
- **Motivo da parada gravado na parada, nunca cruzando horário.** Antes de todo
  `restarter.restart()` o executor grava `~/.hangar/stop-intent.json` (tipo, causa, pid do servidor
  substituído); vale só para esse pid e por 10 min, e reinício recusado com o servidor ainda de pé
  a apaga. A subida seguinte grava `hangar_server.saida` (`crash` / `update` / `requested`). A
  causa da queda no Linux vem do journal ("Failed with result"), porque o `Result` da unit já foi
  zerado quando o serviço sobe de novo. Sem marca válida, o `estado.json` do executor no passo
  `reiniciar` para a versão que sobe, começado há menos de 10 min, explica a saída como `update`,
  uma vez por passo e só para a vida que já estava de pé quando ele começou: a primeira atualização
  para esta versão é feita pelo executor antigo, que não grava a marca, e no Windows ele encerra o
  servidor à força (saída não limpa). Saída explicada não grava `hangar_server.caiu`. O "Reiniciar"
  zera `versao_de`/`versao_para` no estado. Medido na DELPHI-02 em 19/11/2026: sem isso, cada
  atualização a partir da 0.1.0.10969 virava uma queda na tela.
- **Servidor parado não tem API.** O nativo lê e age pelo crate folha `hangar-local-server`
  (sem `hangar-core`): estado do serviço, motivo, versões e as ações subir, liberar a porta (mesmo
  usuário e mesmo nascimento conferidos na hora) e apontar o `current` para a versão anterior (com a
  `UpdateLock`, serviço parado, conferência da versão que responde). As primitivas de link e a
  `UpdateLock` saíram de `update/mod.rs` para esse crate; o servidor e o `hangar-core` importam de
  lá. Nenhuma ação ganha rota HTTP. É exceção à regra do crate novo sobre o `hangar-core`: o app nativo é
  outro workspace (`desktop-native/Cargo.toml`) e só puxa crates folha (`hangar-api`, `hangar-workspace`);
  depender do core levaria o axum e a pilha HTTP do servidor para o binário do app. Por isso o crate
  fica abaixo do core, só com std, serde, chrono e sysinfo, e nunca depende do `hangar-core` nem do
  `hangar-server`. "Reinstalar o serviço" abre o assistente de instalação, porque o
  `install-package` recusa máquina já instalada.
- **Servidor travado também não atende o "Reiniciar"** (26/12/2026). O botão "Reiniciar pelo app do computador"
  aparece quando o reinício normal do servidor desta máquina falha sem ser recusa, e roda
  `hangar-server update --restart` da versão em uso como processo do app. Chamar `systemctl` ou as tarefas do
  Windows direto repetiria a trava da atualização, a marca de parada pedida, o `windows-tasks.ps1` da versão e a
  prova do processo novo, que o executor já faz; o motivo da falha sai na saída dele, na linha
  `##HANGAR-FALHA##`. Conexão em porta diferente da do serviço é túnel ou servidor de teste, e o pedido é recusado: o
  reinício derrubaria o servidor errado. Sem `~/.hangar/current` também recusa, porque o motor git não usa a trava. No macOS não há pacote nem reinício no executor (topologia manual): é
  `launchctl kickstart -k` e a espera por outro pid respondendo, sem marca de parada pedida.
- **O ponto na linha "Status" segue só o servidor** (vermelho parado, âmbar subindo, nada de pé):
  disco quase cheio ou máquina com versão antiga não são ação que falhou, e ficam dentro da tela.
- **No Linux o disco da máquina é perguntado só na casa e na pasta temporária** (02/12/2026). O
  `sysinfo::Disks` chama `statvfs` em todos os pontos de montagem a cada leitura; um mount FUSE parado
  (rclone, sshfs) prendeu a thread em `fuse_chan_send`, nem o SIGKILL a encerrou, e o systemd esperou
  ~8 min para subir a versão nova. Com um mount FUSE de prova, o servidor instalado o consultava a cada
  28–46 s; com `statvfs` só nos dois caminhos, nenhuma consulta. Casa e temporário são o mesmo disco
  com o mesmo dispositivo ou a mesma montagem (`statx`): no btrfs cada subvolume tem o próprio dispositivo. Windows e macOS seguem
  na lista do `sysinfo`; no macOS o `statvfs` não conta o espaço liberável e a tela mostraria o disco
  mais cheio que antes.
- **Fora:** "Python vivo" (o Python não sobe mais), `lan` dos peers (o servidor só chama o
  `base_url`), limpar restos pela tela (só conta).

### Status v3: ícone vivo e tela em blocos (04/12/2026)

Mock aprovado pelo Jefferson em 04/12/2026 (`docs/superpowers/specs/2026-12-04-status-v3-mock.html`):
a marca do Hangar na barra vira um ícone com dois anéis e um popover rápido, e a tela passa a mostrar o
consumo sessão por sessão, no nativo e no Expo.

- **Produtor com assinante: a tela OU o ícone.** O ícone assina o mesmo SSE da tela, então com o app
  aberto o produtor fica ligado; antes ele só ligava com a tela aberta. Custo: a leitura dos processos a
  cada 15 s, que é a mesma da tela.
- **Versão leve (`?light=1`).** Quem não mostra a tela (o ícone, o Expo na tela inicial) pede o retrato
  leve: `pc.cpu_history` e o `cpu_series` de cada parte do Hangar vêm vazios; a série de cada sessão
  fica, porque o popover desenha as que mais gastam. O hub serializa as duas versões uma vez por rodada
  (`Frames`), e cada conexão só escolhe qual lê. Abrir ou fechar a tela troca a conexão entre as duas.
- **Três faixas, calculadas no servidor** (`hangar-status/src/pc.rs`, função pura), em todo número de
  consumo (anéis, popover, gráfico de CPU e treemap):
  - **Hangar** = servidor + app nativo desta máquina (`AppReport` com o `machine_id` daqui) + canos +
    tmux + auxiliares: os processos do Hangar do mesmo usuário, achados pelo nome do executável (o app
    não manda pid), e tudo o que descende deles e do servidor fora das sessões (Chromium, WebView2,
    reservas). Servidor e app já têm parte própria e só emprestam os filhos; o que entra nos auxiliares
    sai dos programas de fora.
  - **Agentes** = soma de `by_provider` − canos.
    O `codex app-server` compartilhado pela conta (sessões Codex sem terminal no pool) não é de sessão
    nenhuma (13/12/2026): cada comando que o Codex roda leva no ambiente o `CP_SESSION_KEY` da conversa
    (`shell_environment_policy.set`), e o primeiro processo abaixo do cano com a chave de uma sessão do pool
    vai, com os descendentes, para a linha dela. O app-server e os MCPs dele (sem chave) somam no provedor
    `codex` e no grupo `codex_app_server`, portanto na faixa Agentes, fora de qualquer linha de sessão; o
    cano do pool fica na faixa Hangar, como os outros. Antes, todos os sidecars do pool traziam o mesmo cano
    como raiz e a primeira sessão levava a árvore inteira (uma sessão parada mostrou 840 % de CPU de um
    emulador e de um build de outras duas). O ambiente se lê pelo `sysinfo` (Linux `/proc/<pid>/environ`,
    macOS `KERN_PROCARGS2`, Windows pelo bloco do processo), só dos processos abaixo dos canos dos pools que
    ainda não mostraram a chave, relido a cada rodada só no primeiro minuto do processo (lido entre o `fork`
    e o `exec` ele ainda é o do app-server); sem leitura, o comando fica com o pool, nunca com a sessão errada.
  - **Resto do PC** = memória usada da máquina − Hangar − Agentes, com piso zero: o RSS somado conta
    memória compartilhada e passaria do total.
- **Unidades de CPU fixas no contrato.** Faixas (`Share.cpu_pct`, `BandPoint`) e `HostBlock.cpu_pct` em
  porcentagem da máquina (0–100); sessões e partes do Hangar (`SessionUse.cpu_pct`, os `cpu_series`) em
  porcentagem de um núcleo. A faixa amarela da tabela é 50 % de um núcleo. Uma casa decimal: o retrato vai
  a cada 5 s, e a segunda casa não aparece.
- **Histórico só em memória, guardado em `Parts`**, que nasce e morre com o produtor: um ponto por rodada
  de sessões (15 s), até 1 h (240 pontos) das faixas e das partes, e 5 min (20 pontos) por sessão. Sem
  24 h: precisaria de um amostrador de processos sempre ligado, com o custo de varrer os processos mesmo
  com o app fechado; a tela oferece "5 min" e "1 h". Tela fechada e ícone fechado = histórico perdido.
- **Memória do PC quase no fim** (`host_memory_full`, alvo `Host`): aviso a partir de 85 % de memória
  usada, problema sério a partir de 93 %, com o programa de fora que mais gasta (o maior de `rest_top`).
  O brilho amarelo do ícone acende a partir de 85 % de memória ou de CPU da máquina.
- **O número vermelho do ícone conta só problema sério de agora** (`severity: bad`). A queda do servidor
  que já passou (`exits_crash`) nunca acende o número: fica no popover e na tela. Máquina remota fora
  (`machine_down`) é aviso, não problema sério: daqui não há como religá-la (decisão do dono em 05/12/2026). Servidor fora mostra
  "!" com o anel de choque; aviso leve só aparece dentro do popover. A regra é uma só no core
  (`healthOf`) e no nativo (`pulse::health`), presas aos mesmos casos (`statusHealth.fixtures.json`).
- **"Corrigir com agente" só com o servidor caído.** Com ele de pé, o aviso traz "Ver no Status", que abre
  a tela no bloco do problema. Exceção: `connect_failed` no desktop traz "Abrir Connect" e abre a página do Connect
  das Configurações; no Expo vai ao bloco "Acesso de fora", porque a tela `/connect` dele é a da conta, não a do servidor.
- **Erro do Connect só com a máquina ligada e o Connect parado (07/12/2026).** `ConnectState.error` (opcional) leva
  o último erro do supervisor só quando `Supervisor::linked_hint` diz que a máquina está ligada (sem ler disco: o
  retrato roda a cada 5 s); a 8768 ocupada numa máquina sem Connect não avisa. `connect_failed` é sério e só sai com
  o Connect fora de pé; erro com os dois programas de pé (login que volta sozinho, quedas superadas) é passageiro e
  fica no log, pela regra "Aviso na tela só para ação que falhou ou bloqueio real". O quadro do Connect segue a mesma regra.

## Revisão do trabalho (`work_review/v1`): capacidade do conector, releitura no fim do turno (18/11/2026)

A sessão ligada a um ticket mostra numa aba própria do painel, "Revisão", a revisão que o
conector oferece (comparação com o mock, no primeiro conector que a usa) e devolve as decisões ao agente
pelo conector. Contrato em [`docs/connectors/work-review-v1.md`](../connectors/work-review-v1.md);
motor no crate `hangar-work-review`, ligado em `crates/hangar-server/src/work_review_watch.rs`.

- **Aba própria, não seção do Contexto.** No teste de uso real, a revisão dentro do Contexto ficava
  espremida entre o medidor e as Ações, com os quadros do mock pequenos. A aba só existe quando a
  sessão tem revisão, leva o número do que falta, e o chip do card abre a sessão já nela.
- **Capacidade, não fornecedor.** `work_review/v1` exige `work_tracking/v1`. O Hangar não conhece
  mock nem fornecedor: título, etapas, escolhas e motivos vêm do conector; o texto genérico (enviar,
  anterior e próxima, "falta N") é do Hangar.
- **O Hangar relê; o conector não avisa.** O host lê só a resposta do pedido que fez, um por vez, e a
  vida morre após 60 s sem pedido: uma notificação `work_review.changed` quebraria a vida. A revisão é
  relida (a) ao abrir a aba Revisão, (b) no fim de cada turno, pelas linhas da lista, mesmo sem painel
  aberto (é o que alimenta o chip), (c) depois do envio das decisões e (d) a cada chamada da tool
  `mission` nesta máquina, inclusive a sem argumentos, que a skill usa para a barra andar no meio de
  um turno longo. A releitura pela tool roda em tarefa própria: a tool tem corte de ~60 s.
- **Fim do turno pelas linhas da lista.** Passagem de `working` para outro estado, `last_reply_at`
  novo fora de `working`, branch trocada ou primeira vista (esta só relê quem ainda não tem resumo).
  Lista em erro não conta nada. O vigia só assina a lista (assinatura interna, que não conta como app
  aberto) enquanto houver conector ligado com a capacidade, conferido a cada 60 s; sem ele, o produtor
  da lista para quando nenhum app está aberto.
- **Fila por conector.** A releitura em segundo plano tem no máximo uma chamada em voo por conector;
  o pedido da pessoa (painel, imagem, envio) não entra na fila e espera no máximo a chamada em voo.
  Por sessão, uma leitura por vez, com uma releitura marcada para o fim. O envio sobe a geração da
  sessão: leitura começada antes dele não grava.
- **Ticket da sessão.** Primeiro o vínculo do Tickets, pela mesma regra da tool `mission`
  (`hangar_mission::link::resolve`: sessão ou grupo, com a chave da vida conferida). Sem vínculo, cada
  conector com a capacidade recebe `work_tracking.get(<branch da sessão>)`, aceito só com `key` igual
  à branch ("achado pela branch"); o resultado, inclusive o negativo, fica guardado por conector e
  branch até a branch mudar, e erro não vira negativo. Resumo e cache são por nome e vida: sessão
  recriada com o mesmo nome não herda a revisão.
- **Fora do escopo: ticket de outra máquina.** O vínculo remoto que a tool `mission` resolve pelos
  peers não é seguido; a seção não aparece nessa sessão.
- **Imagens em cache no disco.** `<cache>/hangar/work-review/<conector>/<ticket>/<rodada>/<asset>`,
  imutáveis dentro do `review_id`; a pasta do ticket sai quando a rodada muda, e o total tem teto de
  256 MiB (saem os tickets mais antigos). A rota responde `Cache-Control: private, max-age=86400, immutable`.
- **Só o dono.** As rotas `/api/sessions/{nome}/work-review*` usam `owner_only`; o evento
  `work_reviews` sai só pelo laço da lista do dono, nunca pelo do convidado (teste em `list/hub.rs`).
  Corpo: `{"reviews": {"<sessão>": {"review_id", "state", "badge": {"text","tone"}|null, "updated_at"}}}`,
  só com as sessões atuais que têm revisão, publicado quando muda o resumo ou as linhas.
- **Escolha marcada vai ao servidor na hora (23/11/2026).** Antes as escolhas viviam só na memória do
  cliente até o "Enviar": trocar de sessão ou fechar o app perdeu 50 decisões de uma comparação com o mock. Cada escolha
  e cada motivo vão por `PUT /api/sessions/{nome}/work-review/draft` (`{"review_id", "choices"}`),
  gravado em `~/.hangar/work-review-drafts/<sha1 do conector e do ticket>.json` (não é cache); o `GET` da
  sessão devolve `draft` só da rodada lida e só com decisão e escolha que ela ainda mostra. O servidor junta por decisão com o que já guardou da mesma
  rodada (outro aparelho aberto não apaga as escolhas deste), resumo de outra rodada é relido antes
  de recusar, e rascunho de outra rodada já gravado no ticket (outra sessão nele) só é trocado se a
  revisão relida agora for a do pedido; rodada diferente da lida de novo é 409 `stale_review`. O cliente faz uma gravação por vez por sessão, só com as decisões mudadas que o
  servidor ainda não confirmou (o servidor junta numa trava só, e a rodada é conferida de novo dentro
  dela); rede fora ou 5xx tenta de novo a cada 5 s por 1 min, e o que não foi confirmado nunca é
  descartado, vai junto na próxima escolha. O que este aparelho ainda não confirmou vence o guardado, e o
  já confirmado vem do servidor (outro aparelho pode tê-lo mudado); o envio final manda o que a tela
  mostra; leitura começada antes de uma gravação confirmar é refeita, e o painel abre na primeira
  que falta. O conector não
  vê o rascunho: o `decide` continua com o lote inteiro.
- **Falha em segundo plano vai ao diário.** Releitura que falha mantém o resumo anterior e registra
  `rust.work_review` com o código, uma vez por minuto por sessão e código; a tela não vê. Falha da
  leitura que a pessoa pediu (abrir o painel, enviar) aparece na seção.

## Vídeo do celular: upload responde ao gravar, quadros e fala por pedido que espera (17/11/2026)

- **Motivo.** O envio nativo do Expo (`File.upload`) desiste com 60 s sem resposta (Android OkHttp
  `readTimeout(60)`, iOS sessão padrão). O `/upload` de vídeo só respondia depois de `media::extract`
  (ffprobe 30 s, até 6 quadros de 25 s, áudio 90 s) e da transcrição (até 120 s). Vídeo com fala longa
  aparecia como falha no celular, embora o arquivo já estivesse no servidor; e o app jogava fora quadros
  e fala, que o desktop põe na mensagem.
- **Contrato.** `POST …/upload?media=later` com vídeo responde na hora com `"media":"pending"` e um
  `media_id` aleatório; o processamento roda numa tarefa e o resultado fica num registro em memória
  (`uploads::media::MediaJobs`). `GET …/upload-media?id=<media_id>` segura o pedido até ficar
  pronto ou 45 s (`status: pending`), e devolve `{"status":"done","frames","transcript"}`. Id
  desconhecido, expirado (10 min depois de pronto), de tarefa que caiu ou perdido por
  reinício é 404 `upload_media_unknown`: o app segue só com o vídeo, como o desktop quando a
  transcrição falha. Sem `media=later` nada muda: desktop e web continuam recebendo quadros e fala na
  resposta.
- **Chave pelo id, não pela sessão.** `/clear`, troca de nome e a conversa nova (que sobe antes do
  primeiro envio) mudam a sessão entre o upload e a espera.
- **Uma tarefa de mídia por vez, no caminho `media=later`.** Cada uma roda ffmpeg e ocupa uma vaga de
  transcrição até o fim; o cliente não segura mais a resposta, então várias em paralelo tirariam as
  vagas do ditado (`transcription_busy`). O caminho sem o parâmetro (desktop e web) continua como era.
  A tarefa não é cancelada quando o anexo é removido.
- **Pedido que espera, não evento no chat.** Sem formato novo de evento nos três clientes; o app repete
  o pedido quando o servidor devolve `pending`. O teto do core (3 min) conta só o tempo SEM resposta:
  cada `pending` o renova, porque a fila de vídeos é finita e contá-la deixava o segundo vídeo longo
  sem quadros nem fala (revisão local do PR #443).
- **A espera acha a mídia só pelo id**, sem procurar a sessão do nome na URL: a sessão renomeada no meio
  dava 404. O id aleatório vale como chave de acesso.
- **No módulo `uploads/`, não crate próprio.** É o mesmo recurso do upload: usa o `UploadStore`, o
  `extract` e a transcrição do servidor; separar exigiria descer os três para o `hangar-core`.
- **Prazo do upload pelo tamanho.** `max(180 s, tamanho / 50 kB/s)`; o prazo estourado não marca a
  máquina como fora do ar, a queda de rede continua marcando (`countsOutage: 'network'`). Vale para o
  app e para a web, que compartilham o core. Sem teto: um link que trava num arquivo grande deixa o
  envio esperando até o prazo dele.

## Padrão de abertura é do servidor (22/11/2026)

- **Caso que motivou.** O PR #460 guardou o Code Mode no `appearance.json` do desktop e o punha no
  corpo só na tela de criar (`create.rs`). Sessão aberta por `hangar-send --new`, MCP, Expo, tarefa
  agendada, `orq` ou outro servidor nascia sem ele: `hook-resposta-pt`, aberta pela `review-pr-479`,
  nasceu com `code_mode: false` e as duas opções ligadas no desktop.
- **Regra.** O omitido é do `resolve_open()`. "Conversa nova" e "Code Mode" moram em
  `~/.hangar/session-options.json` (`GET`/`PUT /api/session-options`, só do dono); o Code Mode vale
  quando o pedido omite `code_mode`, o provedor é Claude e as duas estão ligadas. O desktop copia o
  `appearance.json` antigo uma vez (`if_absent`), e só se a pessoa mexeu nele: a cópia intocada
  (`false`, `false`) não é escolha, ou o primeiro computador a conectar decidiria por todos. O desenho
  da conversa continua lendo a escolha local, que o servidor nunca muda; "Conversa nova" muda mesmo
  com o servidor fora e chega a ele quando ele responde. `code_mode: true` explícito fora do Claude é
  recusado (`erro_code_mode_so_claude`).
- **Sem terminal, o Code Mode vai no `env` do `--settings`.** O Claude Code 2.1.330, com `-p` ou
  pelo SDK, recusa a variável vinda do ambiente do processo (motivo `not_passed`) e só a aceita no
  `env` do `--settings`. Medido no CLI com as opções do lançamento sem terminal: com a variável no
  ambiente o modelo não recebe a REPL; no `--settings`, recebe `Poll` e `REPL`. Antes disso o Code
  Mode nunca valeu em sessão sem terminal. Com terminal a variável no ambiente continua valendo. O
  CLI ainda recusa fora da API da Anthropic (motor, CLIProxy) e em modelo anterior ao Opus 5.5 e
  Sonnet 5.5.
- **Arquivo próprio, não o `session-defaults.json`.** A versão anterior lê aquele arquivo com
  `deny_unknown_fields` em cada escopo: uma chave nova faria a volta de uma atualização recusar toda
  criação de sessão.
- **Travas.** Tabela única no crate `hangar-session-open-fields` (campos, nome no MCP, flags do CLI,
  quais têm padrão do servidor). O servidor confere que todo campo do `SessionOpenRequest` está nela
  ou em `SERVER_ONLY` com o motivo, e que campo com padrão guarda o explícito (o `bool` puro do #460
  perdia o `false`); o MCP e o `hangar-send` conferem que cada um chega ao corpo; o desktop confere
  que o corpo não muda com nenhuma preferência guardada no computador. Contra o código do #460
  falharam a do valor explícito, a do MCP, a do CLI e a do desktop; a da tabela pega o campo novo
  que entrar no pedido sem entrar nela.
- **Mesma regra nos outros clientes.** O desktop deixou de lembrar o último modelo, e o Expo o
  provedor, modelo, esforço, modo e contas; tarefa agendada nova guarda o agente mostrado e, do resto, só o que a pessoa escolheu
  ([agente da tarefa](#tarefas-agendadas-o-agente-é-decidido-na-criação-25122026)).
  O `hangar-send --new` não escolhe mais o provedor omitido. O `--jev` do `orq` fica: é escolha do
  fluxo para os papéis dele.

## Telemetria anônima: só o dono, lista fechada, envio diário (26/11/2026)

- **Uso da memória em retrato diário (16/12/2026).** A página nova da Memória conta buscas, leituras e
  consultas vazias por dia (`memory/usage/`), e o dono quer saber se os agentes usam a memória. Um contador por
  ação diria o número exato; o retrato do dia (`memory_use`, montado em `telemetry_hooks.rs`) manda só a faixa
  (`lt10`, `lt100`, `lt1k`, `ge1k`) de cada combinação, com contagem 1. O arquivo de uso é por dia local e o pacote
  é por dia UTC: o dia UTC `D` leva o dia local `D-1`, depois de o dia local virar, e a marca `memory_use` no arquivo
  do dia impede a repetição. Dia local que começou antes da coleta sai vazio. A ação do dono e a importação já
  ficam fora do arquivo do dia ou são descartadas na projeção; projeto, nota e texto nunca entram.

- **Origem da mensagem (12/12/2026).** O retorno automático da filha e o recado explícito usam
  o mesmo prefixo `[de: …]`. A sessão de convidado também pode usar o token do dono pelo CLI.
  Por isso a classificação vem do produtor e a prova de propriedade é independente. A entrada
  aceita na fila pode ter `delivered=false`, ser promovida, integrar um lote ou reaparecer no
  histórico. O teste `message_source_terminal_one_echo_two_identical_inputs_both_orders` verifica
  que o eco do app e duas digitações iguais somam três envios, inclusive com o recibo fora de ordem.
  O painel mantém os pacotes anteriores em “Sem classificação”.

- **Para que.** Saber quantos donos e máquinas usam o Hangar, como as máquinas se ligam, quais
  recursos são usados, quais erros a pessoa vê e se uma versão ficou mais lenta. Só fatos do próprio
  Hangar; a lista do que sai, para quem usa, está em [`docs/telemetria.md`](../telemetria.md).
- **Receptor próprio, não ferramenta pronta.** OpenPanel 2.3, medido em 26/11 já ajustado: ~950 MB
  de memória parado e ~1,4 GB com 4,3 mil eventos, com tela inicial pensada para site. A versão 3
  exige Redpanda (2 GB) e publica imagens só para apoiadores. Aptabase não tem id de usuário, e o
  dono quer ver máquinas por dono. Com volume pequeno e perguntas específicas, ficou um receptor
  axum + Postgres na VPS (`services/telemetry-ingest`), com workspace próprio para o driver do
  Postgres não entrar no `Cargo.lock` nem no portão do PR; ele reusa só o módulo `wire` do
  `hangar-telemetry`. Para ver os dados, o próprio receptor serve o painel na página inicial (`/`; `/panel` antigo redireciona), com conta de e-mail e senha
  (argon2) e entrada só por convite de uso único; a primeira conta nasce pelo `telemetry-ingest
  set-user`, com a senha na entrada padrão. Ficou no lugar do Grafana que estava no plano: um serviço a
  menos na VPS e a mesma tela no PC e no celular.
- **Opt-out com aviso, e nenhum contador antes da resposta.** (Substituída em 30/11/2026: ver
  "Ligada por padrão, com cartão informativo".) O padrão é ligado, mas `consent: null`
  não conta nem grava contador. A subida já cria o `~/.hangar/telemetry.json` com `consent: null` e
  os dois ids aleatórios; só "Pode enviar" ou "Não enviar" gravam a escolha, e fechar o aviso pergunta
  de novo na próxima abertura. `false`, `HANGAR_TELEMETRY=0`, `DO_NOT_TRACK=1` e as variáveis de CI apagam a
  fila. O `.env` vale porque exportar no shell não chega ao systemd nem à tarefa do Windows.
- **Convidado nunca conta.** Mensagem, rota, tela e evento de cliente vindos da 8766, de convite,
  par ou login de convidado ficam fora: ele não aceitou nada, e o `/api/diag` e as rotas dele passam
  pelos mesmos handlers do dono. Saúde do servidor (fim de turno, queda, erro, troca por limite)
  conta para todas as sessões da máquina: os ganchos por sessão não sabem quem a abriu. Onde dá para
  saber, o convidado fica fora: a falha de abertura conta só a pedida pelo dono, e a tool do MCP de
  sessão listada no `guests.json` (ou que não se resolve) não conta.
- **Dono comum entre as máquinas.** `machine_id` e `owner_id` são aleatórios e próprios; não
  reaproveitam `device-id`, `install_id` do Connect nem `CP_SERVER_ID`, que já vão a outro serviço
  ou são nomes da pessoa. Uma vez por dia a máquina pergunta aos peers habilitados do `peers.json`
  (`GET /api/telemetry/owner`, só do dono) e adota o `owner_id` mais antigo (empate: menor id). Peer
  fora do ar ou sem a rota não muda nada. O anúncio entre máquinas não serve: só sai na troca de
  identificador. Limite aceito: registrar a máquina de outra pessoa no `peers.json` junta os dois
  donos.
- **Dia em UTC: o final uma vez por dia; na opção B, também o parcial de hora em hora.** O pacote
  final do dia sai depois que ele fecha em UTC, com espera aleatória de até 1 h; fila de até 14 dias em
  `~/.hangar/telemetry-v3/queue/`. Antes da opção B só saía o final, porque hora a hora entregaria
  rotina e fuso. Na opção B o dia aberto sai a cada hora como parcial do mesmo `batch_id`, que o
  receptor troca até chegar o final (ver "Opção B, escopo 3").
- **Revisão da spec.** `problem_shown` conta uma vez por problema, na passagem de esperando para
  mostrado no portão da lista: o `admit` devolve `Show` a cada tique, e contar ali repetiria o
  mesmo aviso a cada 1,5 s. `feature_used` sai de uma camada depois do handler, pelo modelo de rota
  do axum (`MatchedPath`), só com resposta 2xx do dono; o `masked_route` do diário deixava passar
  pedaço de nome.
- **Revisão do plano.** `feature_used` casa método + modelo de rota (a mesma rota com `GET` e
  `PUT` separa leitura de escrita). O canal de atualização é lista fechada (`latest`, `beta`;
  branch é nome escolhido e sai `other`). O receptor recusa dia mais de 2 dias no futuro: a folga
  cobre relógio torto, e além dela o dia não existe ainda. O envio roda em laço separado da gravação de 15 min: receptor lento ou
  fora do ar não atrasa a gravação.
- **Linhas de aviso e erro do servidor, limpas (27/11/2026).** O dono pediu a mensagem do erro, não só
  o código: a contagem dizia que algo falhou, mas não o quê. Uma camada do `tracing`
  (`telemetry_log.rs`) põe cada WARN/ERROR num canal limitado, sem esperar; a tarefa de
  `telemetry_routes.rs` limpa em lote (`telemetry_scrub.rs`: as regras do "Reportar problema" e,
  depois, caminho, URL, e-mail, nome de sessão viva e de máquina e número de 6 dígitos viram
  marcador) e chama `Telemetry::log`, com o mesmo consentimento do `count`. Lote sem a lista de
  sessões não sai: sem os nomes não há como tirá-los. O próprio módulo da telemetria fica fora, para
  o aviso dela não virar outra linha. Teto de 100 linhas distintas por dia e 300 caracteres por
  linha; o excesso só soma `log_dropped`. O campo `logs` é opcional no `schema: 1`, e o receptor
  passou a aceitar 256 KB por pacote: as 100 linhas junto dos contadores passariam dos 64 KB, e o 413
  apagaria o dia inteiro na máquina.
- **Retrato diário das preferências (27/11/2026).** Pedido do dono: saber como cada pessoa configurou
  o Hangar para decidir onde melhorar. O app do PC e o do celular mandam o retrato ao
  `POST /api/telemetry` do servidor ativo uma vez por dia, já nos nomes de `events::SETTINGS`; o servidor manda
  as dele no mesmo laço do `peers`. Lista fechada por preferência: fonte instalada vira `custom`, cor e
  número ficam de fora (o tamanho do texto vira menor/igual/maior que o de fábrica), e valor fora da
  lista sai `other`. O servidor conta um retrato por dia por app e aparelho, pelo id das novidades
  da atualização, guardado só como marca `settings:<cliente>:<aparelho>` em `snapshot_keys` do arquivo do
  dia, que nunca vai no pacote. O painel mostra máquinas, não vezes. O canal de
  atualização não entrou: já vai no `env` do pacote.
- **Opção B, escopo 3 (27/11/2026).** O
  `GET /api/telemetry` anuncia o escopo; o sim precisa citar exatamente o do aviso, e o não antigo
  continua válido. A escolha de B é separada do booleano legado (gravado como `false`) e a pasta
  `telemetry-v3` nunca é lida por uma versão revertida. Lotes antigos não são importados.
  O servidor marca a linha de tela só depois de autenticar o dono, preservando o horário original;
  HTTP usa rota registrada e autenticação verificada, MCP exige chave da sessão e confirmação de
  propriedade e de que não está compartilhada. Campos saem de listas fechadas, não de texto raspado
  dos logs; a exceção são as linhas limpas de aviso e erro do servidor (ver 30/11/2026, abaixo). Parcial horário e final UTC substituem o mesmo lote no receptor; o servidor grava ID e
  projeção antes de enviar, congela o final no disco e limita os bytes entregues a 2 MiB. A revogação
  impede novos envios, não apaga os já recebidos (retenção atual: 400 dias). A opção B ainda não foi
  publicada.
- **Linhas de aviso e erro voltam na opção B, sem novo aceite (30/11/2026).** A troca para a opção B
  (`e703341ee`, `a94df2a53`) tirou o envio das linhas limpas do log sem pedido do dono: foi efeito
  colateral. A triagem mostrou avisos que só o log diz, sem registro de saúde: `work_review_refresh_failed`
  (604 vezes em 8 máquinas numa semana), `plugin_instance_conflict` (361 em 5) e
  `computer_control_register_failed` (58 em 7). Nas 108 mensagens distintas que chegaram em 27/11,
  nenhum caminho, e-mail, IP, host, UUID nem trecho entre aspas passou da limpeza. Decisão do dono: as
  linhas voltam no lote de B com a mesma captura e limpeza (`telemetry_log.rs`, `telemetry_scrub.rs`,
  `telemetry_names.rs`), gravadas no arquivo do dia da coleta ativa e só da época de aceite em vigor
  (`Telemetry::log_in`); o escopo continua 3, sem perguntar de novo a quem já aceitou, e o texto do
  aviso passou a citá-las para quem ainda vai responder. Limite aceito: quem aceitou antes leu um aviso
  que não citava as linhas limpas (dizia que logs brutos não saem, o que continua valendo).
- **Ligada por padrão, com cartão informativo (30/11/2026).** Decisão do dono: a telemetria passa a vir
  ligada. Máquina que nunca respondeu grava na subida um aceite do escopo 3 marcado `by_default` e
  passa a coletar; o `GET /api/telemetry` diz `notice: true` até o primeiro `PUT` de sim, que só
  desmarca o padrão e mantém o período de coleta. Os apps (nativo e Expo) mostram uma vez um cartão
  informativo no lugar da pergunta, com o que vai e o que nunca vai, e os botões "Entendi" e "Desligar
  nas Configurações"; os dois gravam o sim que marca o cartão como visto. Quem já aceitou segue igual; a
  recusa gravada vence o padrão; `HANGAR_TELEMETRY=0`, `DO_NOT_TRACK=1`, CI e `.env` ilegível também.
  O escopo continua 3: ninguém é perguntado de novo. A pergunta antiga só aparece para servidor que
  ainda responde `consent: null` (versões anteriores). Desligar uma máquina que estava no padrão conta
  como `declined` no aviso anônimo de recusa. Cliente antigo vê `consent: true` e não mostra o
  cartão; recebe-o quando atualiza.
- **Um aceite cobre tudo (27/11/2026, opção A).** Decisão do dono: no servidor com a opção B, o aceite
  do escopo 3 também libera o retrato diário de preferências do servidor e dos apps do PC e do
  celular, pela mesma rota `POST /api/telemetry` e pela mesma lista fechada de `events::SETTINGS`;
  sem ele o painel perderia as preferências dos apps, e um segundo aviso pediria a mesma coisa duas
  vezes. O texto do aviso do escopo 3 diz que as preferências dos apps vão junto. O app continua a
  negociar pelo `consent_scope` do `GET`: escopo 3 recebe o aviso de B, escopo 2 o aviso de
  preferências daquela versão, nenhum escopo o aviso antigo (sem retrato do app), e escopo
  desconhecido só a revogação. Um sim gravado sem escopo ou com o escopo 2 sai do `telemetry.json`
  na subida: o servidor com B pergunta de novo. A recusa apaga também as filas `telemetry/` e
  `telemetry-scope-2/` das versões anteriores.
- **Falha com causa, versão e estado da máquina (28/11/2026).** Pedido do dono: a telemetria tem de
  servir para resolver as falhas que mostra, e com dado válido. A triagem do banco real mostrou falhas
  marcadas na versão do pacote de envio (12238, publicada horas depois da falha), `tool_failed` sem o
  porquê, e as falhas do servidor (`state_facts_unavailable`, `limit_switch_no_room`…) fora da opção B
  desde que o filtro tirou os contadores sem horário. Regras: cada binário grava o próprio arquivo do
  dia e manda o próprio lote (`<dia>_<versão>-<commit>.json` quando já não roda), e cada linha do diário
  da coleta leva `telemetry_build`; arquivo de antes da divisão sai sem reenvio. As falhas do servidor
  voltam como registros `server_health`, gravados no ponto onde nascem com o horário da ocorrência,
  por `telemetry_hooks::report_health` e a tabela `HEALTH`. Toda falha ganha `causa` de lista
  fechada, retrato da máquina e da sessão na primeira e na última vez, a trilha antes de cada uma e o
  desfecho (`after`). O pacote leva `machine` (sistema, faixas de hardware, versões das CLIs e do
  multiplexador, contas, Connect e Tailscale), `env.install` e `sent_at`. Decisão do dono sobre o
  aceite: fica o escopo 3, sem perguntar de novo a quem já aceitou; o texto do aviso passou a citar o
  estado da máquina e as falhas que o servidor percebe sozinho para quem ainda vai responder.
- **Aviso anônimo de recusa (28/11/2026).** Decisão do dono: contar quantas pessoas respondem "Não
  enviar". O `PUT {"consent":false}` do dono (`Telemetry::refuse`) grava a recusa e, se a máquina nunca
  mandou o aviso e nenhum desligamento do ambiente vale, grava `refusal_reported` antes de mandar um
  `POST /v1/declined` com só `kind` (`declined`/`revoked`), versão, sistema e canal. Marca antes do
  envio: no máximo um aviso por máquina, mesmo que todas as tentativas falhem (o código vai ao diário).
  Sem identificador, o receptor guarda só a soma por dia e combinação (`refusals`), e o painel compara
  com as máquinas que mandaram pacote no período. Limite aceito: a recusa conta no dia em que chega, e
  as máquinas que enviam contam pelo período, então a proporção do painel é aproximada. A máquina que
  desligou depois de aceitar pode ter mandado pacote no mesmo período: o painel mostra esse número à
  parte, fora da barra. Outro limite aceito, raro: um binário antigo (volta de atualização) regrava o
  `telemetry.json` sem `refusal_reported`, e o aviso pode sair de novo nessa máquina se ela recusar de
  novo depois de voltar à versão nova. Não vale mudar o formato do arquivo por isso.
- **Velocidade: um relógio em memória no servidor, quatro sinais.** `telemetry_hooks` guarda o
  `SpeedClock` (`hangar-telemetry/src/speed.rs`): a abertura do dono liga a sessão, e chegam pronta
  (vista do ator, borda `deliverable` do `Monitor`, captura dos atores Pi/omp/Kimi), entrega (linha da
  fila que passa a confirmada, em `queue.rs`) e primeiro texto (prévia). Não há sinal único de "pronta":
  Claude com terminal e a prévia dos outros com terminal só existem com a conversa aberta num app. O sinal
  do `Monitor` só vale para o que aconteceu depois de ele nascer (abertura até 10 s antes, entrega depois),
  senão o chat aberto minutos depois viraria a medida; a primeira resposta só arma com mensagem do dono
  confirmada até 15 s depois do envio e sem texto do agente no meio (a conferência do fim do turno também
  confirma). Fora desses casos a medida fica de fora em vez de inventar número. A primeira tarefa da abertura não passa
  pela fila: `session_first_send` mede só a sessão aberta por agente sem ela. `opened_by` sai do
  `creator` do pedido, da restauração e da tarefa agendada (`SCHEDULED_OPEN`). Reiniciar o servidor
  esquece o relógio. O painel mostra mediana e p90 como faixa, nunca número exato.
- **Velocidade que diz por quê (29/11/2026).** Pedido do dono: a telemetria dizia que a abertura do Codex com
  terminal levava de 3 a 10 s, mas não onde. As etapas da abertura saem do próprio diário da abertura
  (`sessao.criar_etapa`, cada uma até a seguinte), mais a conta, a worktree, o `agent_up` (app-server do pane
  adotado) e o `ready_wait`; o `send_ack` separa a entrega do Hangar do tempo do modelo. As faixas de 2, 5 e
  20 s dividem as antigas sem mudar nenhum limite, e o painel junta as duas épocas pelo limite de cima. A
  duração do ditado só sai do WAV (nativo e iPhone); o `.m4a` do Android sai `unknown`, porque decodificar o
  áudio só para medir não vale. **`turn_finished` parado desde a 12238:** o filtro da opção B tirava do
  arquivo do dia todo contador sem horário comprovado, e o turno entrou junto. Voltou com a prova: só turno de
  sessão que está no relógio de velocidade (aberta ou escrita pelo dono nesta vida), começado nesta vida e no
  período de coleta e visto terminar até 2 min antes. **Os avisos `other` da lista** eram as linhas `acao` e
  `leitura` do `apiFetchRes` e nomes de tela fora da lista: o nome agora vem de uma lista fechada dos que os
  apps gravam, e a rota genérica do `detalhe` vira o código do recurso.
- **Estado da máquina nas medidas de tempo (29/11/2026).** Pedido do dono: o `chat_open` do desktop no Linux tinha
  ~5% das aberturas entre 1 e 10 s e duas acima de 20 s, com duas máquinas em 10% e 14% acima de 1 s, e nada
  dizia se era o Hangar ou a máquina. Toda medida de tempo leva `load` (no Windows, `cpu`) e `mem_free`, nas
  faixas do retrato da falha, lidos quando a medida termina; duas dimensões em poucas faixas, porque cada uma
  multiplica as combinações dos contadores, e uma máquina num dia passa por poucas. O servidor lê só memória e
  carga (`telemetry_ctx::with_pressure`, sem disco) a cada medida; o desktop manda os números e o servidor põe
  nas faixas (`events::with_pressure`). No Windows, uma amostra do processador a cada 5 s numa tarefa só: a
  diferença entre duas leituras avulsas era a média desde a medida anterior, horas às vezes; o retrato da falha
  passou a ler a mesma amostra. O Expo não manda: ler carga ou memória lá pede módulo nativo e binário novo. O
  painel junta as faixas em três estados (folgada; processador ocupado: carga ≥ 1 por núcleo ou uso ≥ 80%;
  memória quase cheia: menos de 10% livre, que vence o processador) e mostra o tempo só com a máquina folgada.
  Sem leitura do processador (desktop no Windows, servidor no Windows nos primeiros 5 s) a medida não é
  "folgada": fica em "processador não medido". O celular e a PWA ficam em "o app não manda", não em "versão antiga".

## Servidor tmux antigo vivo não ganha outro por cima (27/11/2026)

Uma máquina passou a mostrar sessões pulando entre "trabalhando" e "parada" a cada 1,5–3 s na lista
de todos os clientes. Cada conversa afetada tinha dois processos Claude vivos: o da sessão e um
antigo, preso num servidor tmux que ninguém mais alcançava.

- **Como os dois nasceram.** Minutos depois de uma atualização automática, o servidor tmux deixou de
  atender pelo socket, mas seguiu vivo com as sessões e os agentes. O cliente do tmux responde
  `no server running` tanto para o socket ausente quanto para a conexão recusada, e o restore leu
  isso como servidor morto (`multiplexador.perdido`, `mux_died_machine_up`). O `new-session` da
  restauração, ao encontrar o socket recusando, apaga o arquivo e sobe outro servidor; cada sessão
  voltou com `--resume`, e os agentes antigos seguiram rodando nas mesmas conversas. A prova com um
  socket sem ouvinte reproduz as duas mensagens; apagar o socket de um servidor vivo e mandar
  `SIGUSR1` faz o mesmo servidor voltar a atender, com as sessões dele.
- **Por que a lista pulava.** O registro nativo do Claude (`<conta>/sessions/<pid>.json`) era lido
  para um mapa por id de conversa; com dois arquivos do mesmo id, valia o último da iteração de um
  `HashMap` novo a cada tique. Um dizia `busy`, o outro `idle`.
- **Regras.** A lista guarda todos os registros da conversa e só usa o nativo quando há um vivo; com
  dois vivos, vale o marcador do hook. A fotografia guarda o pid do servidor tmux (`mux_pid`); a
  antiga, sem ele, o acha pelo nascimento perto do `#{start_time}`, nunca contando o servidor de
  agora. Antigo vivo e nada no socket: `SIGUSR1` (até 3 vezes), sem reabrir nada. Antigo vivo com
  outro no socket, ou dúvida sobre qual é: nada reaberto por cima, e o servidor de agora passa a ser o
  da fotografia, para as sessões novas seguirem guardadas; as do antigo ficam à parte (`stranded`),
  seguras para a varredura de grupos e fora da contagem de ausência, e voltam a ser restauradas quando
  ele acabar. Com o pid gravado, o antigo só conta se não nasceu depois do servidor da fotografia
  (o pid reaproveitado depois do reboot nasceu depois; o relógio ajustado pelo NTP desloca o
  nascimento lido, por isso não se exige o mesmo segundo). Antes de cada `--resume`, só sai o agente
  `claude` da conversa cujo servidor tmux (a variável `TMUX` dele) já acabou e cujo pai é o init
  ou o `systemd` do usuário (a `TMUX` é herdada por um terminal aberto de dentro do pane), junto
  com os processos abaixo dele, com `SIGTERM` e, passado o prazo, `SIGKILL`; o registro nativo que
  o `SIGKILL` deixa é apagado. Já aberta no servidor de agora, a restauração é pulada
  (`restore_already_open`); fora do tmux, ela recua (`restore_conversation_open`). Pid reaproveitado por outro programa não conta.
- **Não confirmado:** por que o servidor tmux parou de atender naquela janela. A memória da máquina
  estava sob pressão, e os comandos ao tmux já falhavam por tempo antes da restauração.

## Tarefas agendadas: limite, nova tentativa e acesso dos agentes (29/11/2026)

Os cinco achados deixados pelo PR #406 eram reais no código de 29/11. As regras de agora:

- **Intervalo com conversa nova não empilha conversas.** A ocorrência automática não abre outra
  enquanto a conversa da execução anterior ainda está aberta: pane no multiplexador (com terminal, de
  qualquer agente), sidecar (sem terminal) ou marca de adormecida. Ela sai com o estado `skipped` ("Pulada") e o nome da conversa no
  `last_error`. "Executar agora" abre mesmo assim. Antes, uma tarefa a cada 5 min abria 288 sessões
  por dia, e 288 worktrees com a opção ligada. Horário semanal e data única ficam como eram.
- **Envio que não saiu é repetido três vezes, em 1, 5 e 15 min.** Só a falha comprovada
  (`failed`) é repetida, nunca a incerta (`uncertain`) nem a execução manual; a tarefa única deixou
  de perder a única execução. A espera usa a ocorrência regular quando ela vem antes; a quarta falha
  encerra as tentativas, e a próxima ocorrência regular recomeça a conta, assim como editar o horário
  ou ligar e desligar. "Executar agora" na tarefa única com nova tentativa marcada a substitui, para
  o pedido não sair duas vezes. No envio para sessão, só
  `uncertain: true` na resposta é incerteza: 503 do runtime que ainda não abriu, sessão com
  problema ou conversa que não pôde ser conferida vêm antes de qualquer escrita e contam como falha.
- **A execução não sobe a revisão.** A revisão protege a edição da pessoa. Antes, cada execução a
  subia duas vezes, e o editor aberto durante uma rodada só podia descartar o rascunho (409).
- **A edição traz só o que muda.** `PUT /api/scheduled-tasks/{id}` aceita qualquer subconjunto de
  `name`, `prompt`, `enabled`, `schedule` e `target`, com a revisão; o resto vem da tarefa gravada
  nessa revisão. Os clientes continuam mandando a tarefa inteira.
- **O despachante dorme até a próxima ocorrência.** Ele relia o banco a cada segundo; agora lê só
  quando a lista muda (criar, editar, ligar, apagar, reservar, gravar resultado) ou quando chega a
  hora, com teto de 60 s sem ler o banco, porque a suspensão da máquina e o NTP movem o relógio sem
  o tokio ver. Toda chamada ao SQLite roda em `spawn_blocking`, fora das threads do servidor.
- **Restauro com prazo e fuso com reserva.** O agendador espera o restauro das sessões por até
  5 min e depois nasce mesmo assim (`scheduled_restoration_timeout` no log). Fuso da máquina
  ilegível vale UTC (`scheduled_timezone_fallback`), e a lista mostra o fuso usado; antes, a subida
  tentava para sempre.
- **Uma lista de campos de abertura.** `SCHEDULED_LAUNCH` (`hangar-session-open-fields`) é a única;
  o nativo a importa, e o `SCHEDULED_LAUNCH_FIELDS` do `packages/core` é conferido contra ela por
  teste. A cópia do nativo tinha `engine_binding`, que o servidor recusa: editar uma tarefa e trocar
  para um motor do CLIProxy com conta fixa dava 400 no salvar.
- **Automação desligada aparece.** A lista leva `automatic` (`CP_AUTOMACOES`); com `false`, nativo
  e Expo avisam que as tarefas só rodam por "Executar agora".
- **Agentes alcançam as tarefas.** A tool MCP `scheduled_tasks` (`action`: list, create, update,
  enable, disable, delete, run) chama as rotas de `/api/scheduled-tasks` dentro do processo, como o
  dono; `hangar-send --tasks` é a reserva para sessão sem a tool. Criar sem `target` agenda na
  própria sessão de quem chama. Antes, o dono criava à mão o que um agente pedia.

## Tarefas agendadas: nome da conversa, marca na lista e destino que segue a sessão (06/12/2026)

Issue #728. Antes, a conversa nova se chamava `task-<id>-<tentativa>` e o destino Sessão parava em
409 `scheduled_session_changed` ("Escolha o destino novamente") depois de `/clear`, de fechar ou de
recriar a sessão. As regras de agora:

- **A conversa nova leva o nome da tarefa.** `scheduled_base` (`hangar-session-open-policy`) saneia
  o nome (sem acento, minúsculas, `-` no lugar do resto, 64 bytes; vazio vira `tarefa`), e a abertura
  acrescenta `-2`, `-3`… pela mesma regra do nome da pasta (`name_in_use`, `name_claimed`,
  `name_has_leftovers`). O pedido leva isso em campos só do servidor (`name_base`, `branch_from_name`,
  `scheduled_task`, `#[serde(skip)]`), fora da tabela de `hangar-session-open-fields`. Com worktree, a
  branch nova é o nome decidido; a que já existe ganha `-2`… no `create_branch_worktree`.
- **A sessão aberta guarda a tarefa.** `SessionSpec::scheduled_task` atravessa reabertura, troca de
  conta e renomeação (o `record::write` conserva o do disco quando o spec remontado vem sem ele).
- **A linha do dono mostra `scheduled` (`{task, name, next_run_at}`).** Vale para a sessão que a tarefa
  abriu (chave do spec) e para a sessão em que ela manda (nome do destino); com várias, a de próxima
  execução mais cedo; desligada, `next_run_at` nulo. A lista lê a cópia que o motor publica a cada
  mudança (`Engine::published`), nunca o SQLite no tique, e o índice chave → tarefa é lido dos specs uma
  vez e acrescido a cada abertura. Entra na assinatura; convidado não recebe.
- **O destino Sessão segue a sessão.** A execução manda na vida que atende o nome agora, sem conferir a
  conversa gravada (o `/clear` muda só a conversa); sem sessão no nome, procura a renomeada pela chave
  gravada; sem nenhuma, retoma pelo Arquivo a conversa gravada (a da tarefa ou a do spec) com o mesmo
  nome e manda depois. Convidado não retoma: falha como sessão que não existe. Enviado, o vínculo
  (`name`, `session_key`, `conversation`) é regravado por `Store::rebind`, só se o destino ainda é o
  que a execução leu e sem subir a revisão. A edição também vincula a vida viva em vez de recusar;
  sessão inexistente continua 404 `scheduled_session_missing`. O `write_bound_input` segue estrito
  (`scheduled_session_changed`) para quem o usa com vínculo fixo, como o aviso da missão.

## Tarefas agendadas: o agente é decidido na criação (25/12/2026)

Uma tarefa diária criada por uma sessão Claude em 02/12 só com `cwd` rodou no OpenCode em 25/12 às 04:00, com modelo
pago por chave: US$ 24,89 em 446 chamadas, até o limite de gasto da chave. A tarefa não tinha mudado. Sem agente gravado,
cada execução perguntava o padrão do servidor, que é o `last_session_provider`, trocado por qualquer sessão aberta no app.

- **Quem grava decide.** `settle_agent` (`scheduled_tasks.rs`) preenche `launch.provider` na criação e na troca de destino:
  o do pedido, senão o da sessão que pede (com o motor dela), senão o `task_provider`: o Claude, e só com ele comprovadamente
  deslogado, ausente ou logado só por chave, o Codex com conta de assinatura. Login ilegível não tira o Claude, e motor configurado
  não conta como login. Nunca o último usado nem um cobrável por chave: sem opção de assinatura, 409 `scheduled_agent_required`.
  Só na máquina sem Claude nem Codex o padrão é o Kimi ou o Antigravity instalado; o convidado só conta com a conta Codex padrão.
  Sessão que pede e não é achada também é recusada, não cai no padrão. A conta (Claude ou Codex) da sessão não é herdada: a
  abertura escolhe a que tem cota. Pedido de sessão com `model` ou `effort` sem agente volta 400
  `scheduled_model_without_agent`, porque o modelo é de um agente só.
- **As telas mostram e gravam o mesmo agente**: `task_default` do `GET /api/providers`. Servidor antigo não manda o campo, e vale o
  Claude; servidor novo sem nenhum marcado, ou lista que falhou, não grava agente: o servidor decide ou manda escolher.
- **Tarefa antiga sem agente** usa o `task_provider` na execução, sem regravar, porque a execução nunca muda a tarefa; na edição,
  ganha o agente. A que só tem opção exclusiva (`codex_account`, `engine`…) já sai do `GET` com o agente dito.
- **Sessão não agenda gasto por chave sozinha.** A tool e o `hangar-send --tasks` mandam `creator`; com ele, OpenCode, Pi, omp,
  Claude com motor e Claude ou Codex logado por chave voltam 409 até vir `confirm_paid: true`. Vale também para destino Sessão, e
  para religar ou mudar o horário de uma tarefa já gravada. O login por chave do Claude é o `authMethod` do `claude auth status`
  (2.1.358: `api_key`, `api_key_helper` e `third_party`; `claude.ai` e `oauth_token` são assinatura). Sem conta escolhida, decide a
  conta de partida da abertura (a padrão ou, com ela deslogada, a primeira conectada): ela só sai dali para uma de cota lida, que a
  conta por chave não tem. Destino Sessão renomeado ou encerrado é conferido pelo registro da chave que a execução segue. A sessão herda a `ANTHROPIC_API_KEY` do servidor, que a
  consulta do login não vê: com ela definida, o Claude conta como por chave. O Codex com provedor próprio no `config.toml` responde
  sem conta e com `requiresOpenaiAuth: false`, e também conta. O servidor não sabe se a chave é de um plano, então pergunta na
  dúvida, inclusive com o login ilegível, salvo o Claude com token de assinatura gravado. O `hangar-send` sem identidade certa
  manda `creator` nulo, que cobra a confirmação do mesmo jeito. O Kimi fica de fora: o uso medido aqui é o do
  plano Kimi Code, e a chave avulsa no `config.toml` dele não é detectada. Pelo app não há pergunta: a pessoa escolheu o agente.

## Tarefas agendadas do convidado com login (30/11/2026)

O convidado com login (`login_guests`) usa as tarefas agendadas, mas só as dele.

- **Cada tarefa tem dono.** A coluna `guest` do `scheduled-tasks.sqlite3` guarda o id do convidado;
  vazia é o dono. A abertura do banco acrescenta a coluna, e as tarefas que já existiam ficam do
  dono sem reescrever nada. A edição regrava só o corpo: a tarefa nunca troca de dono.
- **O convidado só alcança as dele.** Lista, edição, ligar/desligar, executar e apagar de tarefa do
  dono ou de outro convidado respondem 404 `scheduled_task_not_found`, como tarefa que não existe.
  O `request_id` de outro dono dá 409 `scheduled_request_conflict`, nunca a tarefa dele. O dono vê
  todas, e a do convidado vem com `guest`. Convidado tem teto de 32 tarefas, dentro das 256 do
  servidor. O convite de sessão e a porta 8766 continuam recusados (403 `scheduled_owner_only`).
- **O alcance é o do convidado de hoje.** Destino em sessão existente só se ela é visível a ele
  (`Store::visible`), conferido ao gravar e a cada execução. Conversa nova só com a pasta dentro do
  `root` dele (403 `scheduled_outside_guest_root` ao gravar) e abre como `OpenCaller::Guest{root}`,
  com a pasta atual do cadastro, registrada no nome dele (`ServerHost::claim`), como no
  `POST /api/sessions` do convidado.
- **Convidado removido não roda.** A execução sai `failed` com o motivo, sem abrir nada, e desliga a
  tarefa (`Outcome.disable`), para não falhar a cada ocorrência. Cadastro ilegível é outra coisa:
  `failed` que tenta de novo, com a tarefa ligada, e o alcance nunca cai no `sees_owner` por falta de
  leitura (503 `scheduled_guests_unreadable`). A edição que não troca o destino não o confere de novo,
  e o dono ainda edita ou apaga a tarefa de quem saiu.
- **Conversa sem dono que não fechou fica à vista.** Se o registro do dono falha e o `kill-session` não
  confirma, a recusa leva `params.session` e `cleanup: false`, e a tarefa sai `uncertain` com o nome
  da sessão; a falha da worktree vai ao log sem trocar a causa (`owner_unregistered`).
- **Fica de fora:** a tool MCP `scheduled_tasks` chama as rotas como dono; a recusa dela para a
  sessão do convidado vem em outra mudança (`fix/guest-mcp-scope`). Nativo e Expo não escondem as
  tarefas de quem entra como convidado pelo Connect: a tela passa a funcionar sem mudança neles.

## Voz ao vivo do convidado com login (30/11/2026)

O convidado com login usa a voz ao vivo na mesma conta Codex da voz do dono, mas com o acesso dele.

- **Porteiro e identidade.** `/api/voice`, `/api/voice/settings` e `/api/voice/memory*` entram na lista
  do login (`login_guests/gate.rs`). O handler lê o `Login` e monta `voice::hub::Identity`; o vigia
  do login fecha a chamada quando o convidado é revogado. No WebSocket, o login por cookie só vale com a
  Origin do próprio Hangar (`terminal_origin_allowed`); `Authorization` e `?token=` não conferem Origin.
- **Uma chamada por servidor, de uma pessoa.** Convidado nunca toma a chamada do dono nem a de outro
  convidado: recebe `busy`. O dono toma a do convidado: ela acaba (o convidado recebe
  `owner_took_call`) e a do dono abre nova, com o acesso dele. O mesmo convidado em outro aparelho
  toma a dele; com token ou pasta diferentes da chamada viva, ela acaba e abre outra com o acesso
  novo. `call_status` e o `call` das configurações não mostram a chamada de outra pessoa.
- **Tudo pelo porteiro.** A API da chamada do convidado usa o token dele, sem peers: lista, histórico,
  envio, pastas e abertura passam por `visible` e pelo root, e a `hangar_api` herda o limite
  (`/api/config` volta 403 `erro_fora_do_convidado`). Sem MCP `hangar`, sem Jev, sem shell do Codex
  (`features.shell_tool`, `features.view_image` e `skills.include_instructions` falsos, sandbox
  `read-only`; das nativas que sobram, `apply_patch` só escreve e o sandbox recusa, e as de recurso MCP
  ficam sem servidor), sem os limites da conta Codex do dono no aparelho, `cwd` no root e o prompt
  `organizer::GUEST_PROMPT`, derivado do prompt do dono sem shell, arquivos, máquinas, atalhos,
  Arquivo nem rotas de administração; o convite da primeira conversa, que lê arquivos, não acontece.
- **Catálogo próprio, conferido duas vezes.** `guest_tools_for` fica só com `organizer::GUEST_TOOLS`, lista
  de permissão (de fora: máquinas, grupos, `computer`, `observe_system`, atalhos e o Arquivo, que volta
  quando a busca tiver escopo de convidado), e tira os campos de servidor, conta, motor e permissão. A
  chamada recusa na entrada o que não está na lista, mesmo que o modelo chame. Sessão nova sem pasta dita abre no root.
- **Pasta por pessoa.** Configurações, memória, conversas e planos do convidado ficam em
  `~/.hangar/voz/convidados/<id>`; os do dono continuam em `~/.hangar/voz`. A conta Codex que o
  convidado mandar é trocada pela da voz do dono antes de qualquer leitura, e a do dono não volta
  nas respostas a ele.

## Descrição da sessão no cabeçalho (01/12/2026)

- **Regra.** A descrição é uma frase curta sob o nome, só no cabeçalho do chat (as linhas da lista não mudam).
  Mora no spec (`SessionSpec::description`, `~/.hangar/session-specs/<chave>.json`) e chega aos clientes na
  linha da lista (`description`, ausente quando vazia). Sem ela, o cliente mostra `pair_task`.
- **Uma rota, um escritor.** `PUT /api/sessions/{name}/description` com `{"text": "…"}` (campo desconhecido é 422
  `erro_corpo_invalido`), só do dono e nunca repassada. O servidor tira as pontas e junta todo espaço (quebra
  de linha incluída) num só; vazio apaga; acima de 160 caracteres é 422 `description_too_long`, sem corte calado.
  Responde `{"description": <texto|null>}`. Sessão sem registro (pane antigo) é 409 `description_no_spec`.
  `record::write` conserva a descrição do disco, como o interruptor do continuar sozinho: reabertura, troca de
  conta ou de agente que regrava um spec lido antes não a apagam; renomear também não (a chave não muda).
- **Quem escreve.** O dono pelo cabeçalho, o agente pela tool MCP `session_description` (sem `alvo`, a própria
  sessão) ou por `hangar-send --descricao "<texto>" [<sessao>]`, e a CLI externa `ppc` pela mesma rota com o
  token do dono. Todos gravam o mesmo campo.
- **Sem conector.** O servidor não procura título de ticket em conector para preencher a descrição: a fonte é
  quem escreve ou o preenchimento automático abaixo; o `ppc`, que já conhece o ticket, preenche pela rota.
- **Sugestão.** O executor da sugestão de nome (só nome genérico) devolve na terceira linha uma frase, guardada em
  `description_suggestion` só para a sessão ainda sem descrição e mostrada na mesma faixa. Resposta antiga, só
  com nome e veredito, fica sem descrição. Com veredito `boa` a frase já vira a descrição (preenchimento
  automático, abaixo) e a faixa mostra só o nome; com `fraca` ou sem veredito, aceitar renomeia e depois grava a
  descrição. "Agora não" e renomear apagam as duas sugestões, nunca a descrição. O convidado nunca recebe a sugestão; a descrição, só o par, como
  `pair_task`.
- **Vazia fica à vista.** Quem pode escrever vê "✎ Adicionar descrição" apagado sob o nome; escondida até o
  ponteiro passar, ninguém descobria a linha (relato do dono no primeiro uso). Servidor sem a rota responde 404
  sem código, e os clientes mostram `session_description_unsupported`, nunca o "Not Found" cru.
- **`CLIENT_API` 31.** O app passa a chamar a rota nova: com servidor abaixo de 31 ele avisa a atualização.
- **Preenchimento automático (04/12/2026).** Sessão sem descrição e sem decisão do dono ganha a descrição sozinha,
  sem aceite: `POST /api/sessions/{name}/description` (só do dono, um por sessão de cada vez, 204 calado quando
  não grava) gera a frase com veredito `boa`/`fraca` e grava só com `boa` explícito; a sugestão de nome com
  `boa` grava pelo mesmo caminho. O desktop pede ao abrir a conversa e a cada pedido novo, até 3 tentativas por
  vida da sessão; o Expo ainda não pede. Todo `PUT` (escrever ou apagar) marca `description_auto_done`, e o
  automático nunca sobrescreve nem volta depois disso. Executor: Claude e Codex usam a conta da sessão; Kimi,
  Pi, omp e Antigravity usam a API externa da organização quando ligada e, com ela desligada ou falhando (menos
  vaga ocupada, que encerra a tentativa), a conta Claude padrão e depois a Codex padrão, com o consumo nelas. Os pedidos automáticos usam no máximo 2 das vagas do ditado.
  **Por quê:** a descrição só nascia da sugestão de nome aceita, e sessões já nomeadas (PM, branch) ou com a
  sugestão recusada ficavam sem ela. O dono decidiu preencher sozinho e respeitar só o que ele escreveu ou
  apagou, e aceitou mandar a conversa dos agentes sem executor próprio à conta Claude ou Codex padrão, porque
  sem isso esses agentes nunca teriam nome sugerido nem descrição.

## O PR nasce pronto para mesclar (04/12/2026)

- **Regra.** A revisão local é do autor e roda antes do `gh pr create`: mesclar a `origin/main`, `simplify`
  e `code-review high` em paralelo sobre o mesmo diff (`origin/main...HEAD`), só para achados, e conferência das
  regras do `CLAUDE.md` e de `docs/decisoes/` que o diff toca. Com os dois de volta, todas as correções juntas e uma releitura só do diff
  delas; nova rodada só se a correção mudou o desenho ou a releitura achou defeito.
  Regra alterada muda no próprio PR e aparece em `## Regras alteradas` na descrição; `## Revisão local` diz o
  commit em que a revisão rodou. Quem barra é o portão do CI: o job `description` do `gate.yml`
  (`scripts/check-local-review.py`, casos em `scripts/rule-tests.py local_review`) falha sem a linha
  `## Revisão local`, e o `merge-gate` exige esse job no PR. O hook do `gh pr create`
  (`scripts/hook-pr-novidade.mjs`) fica como aviso antes de abrir no Claude Code: recusa a abertura cuja
  descrição (`--body`, heredoc ou `--body-file`) não tem a seção e repete os passos. Só lembrar não bastava:
  o agente do autor pode abrir o PR sem a seção, e aí a rodada do dono volta a revisar.
- **Em paralelo e com uma releitura só (25/12/2026).** Antes era `simplify` e depois `code-review high`, e o agente
  relia o PR inteiro a cada correção. Medido nas sessões de 23/11 a 25/12: de 21 a 24/12 foram 50 esperas de revisão e
  releitura, 1,7 h em 13 sessões, com releituras de até 1.004 s. No mesmo período, 1,19 h é a soma só das
  etapas que caberiam em paralelo (`simplify`, `code-review` e revisores do push); juntas, a estimativa é 0,92 h. De
  04 a 20/12, a mesma conta dá 2,05 h em vez de 3,16 h. É teto: a regra não muda os revisores do push. O `simplify`
  aplica as correções sozinho e lê também a árvore suja: por isso só relata, e ninguém edita antes de os dois voltarem. Seguem iguais a seção
  `## Revisão local`, o `check-pr-locally`, o CodeRabbit e o revisor exigido por hook de push.
- **Por que no CI (05/12/2026).** A trava só existia no hook do Claude Code: PR aberto pelo Codex, pelo
  Antigravity ou à mão passava sem a seção.
- **As travas do diff antes do PR (07/12/2026).** `scripts/check-pr-locally` roda, na ordem do portão, o
  `check-rules.py`, o passo de atualização, o `CLIENT_API` e a novidade contra a `origin/main` (ou `--base`), e
  a descrição com `--body-file` ou `--pr`; junta as falhas num resumo e sai com 1. O job `regras` do `gate.yml`
  chama o mesmo script, então a lista mora num lugar só; o job `description` segue no `check-local-review.py`, que o
  script também chama. O hook do `gh pr create` recusa a abertura quando uma trava falha. O pre-push só avisa:
  branch em andamento pode ainda não ter a novidade, o `CLIENT_API` ou a marca de escape que um commit seguinte
  traz, e a descrição nem existe no push. **Por quê:** as travas só rodavam juntas no CI, e o autor descobria a
  falha depois do PR aberto; no Codex, no Antigravity ou à mão nada as rodava antes.
- **O hook só abre o Node em comando do `gh` (25/12/2026).** Ele rodava em todo Bash: 116.005 vezes num mês,
  32 ms cada, com 5% dos comandos citando o `gh`. O `"if": "Bash(gh *)"` do `.claude/settings.json` olha cada
  parte do comando composto e tira o `VAR=valor` da frente, então `cd x && gh pr create` continua passando pelo
  hook; comando que o Claude Code não consegue separar roda o hook. Não use `Bash(gh pr create *)`: padrão com mais
  que o nome do comando dispara em todo `$()` e `$VAR`. Escapam `env … gh`, `sudo gh` e o comando composto nas
  versões 2.1.85 a 2.1.88; antes da 2.1.85 o campo é ignorado e o hook roda em tudo. Quem barra segue sendo o portão.
- **Seção acrescentada depois.** O `pr-description.yml` roda quando a descrição muda e reexecuta só o job
  `description` do último run do Portão no mesmo commit, só quando o resultado dele não bate mais com a descrição
  atual (o CodeRabbit regrava o resumo na descrição a cada revisão); o `merge-gate` reexecuta junto, por depender dele, e os
  jobs pesados ficam com o resultado que tinham. Por isso o job lê o corpo pela API, não do evento: a
  reexecução repete o evento antigo. Não é o `gate.yml` rodando em `edited`: o `merge-gate` desse run, com os
  jobs pesados pulados, substituiria o verdadeiro no mesmo commit, e a proteção da branch vale pelo check mais
  recente de mesmo nome. Rodar tudo de novo custaria de 15 a 18 min por edição. PR de fork tem token só de
  leitura e não reexecuta: precisa de commit novo ou de reexecução pela tela. A reexecução entra num grupo de
  concorrência próprio, porque no grupo do PR cancelaria o run de um commit mais novo. PR aberto antes do check
  não tem o job no run e precisa de um push.
- **Quem mescla corrige (06/12/2026).** A rodada do dono corrige na branch do PR o que achar com razão
  (conversa do CodeRabbit, CI que falha por causa do PR, conflito com a `main`), publica e mescla. Só decisão
  de produto ou de rumo vira comentário para o autor; mudança de regra listada em `## Regras alteradas` vai
  no relato final, sem segurar o merge (24/12/2026). A regra anterior está em [superado.md](superado.md#quem-mescla-não-muda-código-0412-a-06122026).
- **Por quê (revisão local do autor):** nos PRs #733 e #747 a revisão do dono achou e corrigiu na branch defeitos que o autor não ficou
  sabendo (tela-sombra desligada que ainda acordava os consumidores, clique "Outra" sem vaga no segundo plano,
  frase de abertura do modelo gravada como descrição) e duas regras mudadas sem o texto delas, que pararam o
  merge até o dono decidir. O CI verde não pegava nada disso: o portão só barra o que a máquina confere.
- **Mescla quem tem escrita (23/12/2026).** A `main` não exige aprovação (`required_approving_review_count: 0`), então
  a `pr-review-auto` mescla com permissão `WRITE`, `MAINTAIN` ou `ADMIN`, sem `--admin`. Antes ela só mesclava com
  `ADMIN` e, nas outras contas, dizia que o PR pronto esperava um administrador.
  PR com regra em `## Regras alteradas` também mescla sem perguntar (24/12/2026, pedido do dono): o relato final diz
  qual regra mudou. A espera anterior está em [superado.md](superado.md#ok-da-pessoa-para-pr-que-muda-regra-06-a-24122026).
- **CodeRabbit sem cota (06/12/2026).** Check NEUTRAL por falta de cota não segura o merge: a revisão local do head
  vale no lugar dele, sem esperar a cota voltar. A espera anterior está em
  [superado.md](superado.md#espera-pela-cota-do-coderabbit-05-a-06122026).
- **CodeRabbit que pula PR grande (24/12/2026).** Acima de 100 arquivos ele conclui em SKIPPED e não volta: vale a revisão
  local do head, como no filtro de caminho. O #1207 nunca ficou `ready`, mesmo verde e revisado, porque a `pr_watch.py` só
  conhecia o filtro. O motivo é lido no título do check ("N files exceed the limit of 100", "No files to review"): o aviso
  no comentário some quando o CodeRabbit o reescreve, quatro minutos depois no #1207.
- **A vigia libera na consulta em que o PR fica verde (25/12/2026).** Os 90 s sem novidade contam da última thread, revisão,
  comentário, falha ou commit, não do último check verde: em 128 casos o `ready` saía com mediana de 127 s de atraso. A
  consulta é a cada 20 s (2 pontos GraphQL cada, 360 por hora por PR, de 5.000). `ready` exige `merge-gate` e `ci-gate`
  em SUCCESS: eles só nascem quando os jobs anteriores acabam, e a proteção da `main` não os exige. Os dois rodam em todo
  PR, inclusive só de documentação; onde não nascem (`[skip ci]`, run de fork esperando aprovação, repositório sem os
  workflows), a vigia avisa `checks_missing` em 10 min, em vez de esperar calada.
- **Por quê (quem mescla corrige):** com o achado virando comentário, PRs prontos ficavam parados de madrugada
  esperando o autor responder a achado que o revisor podia corrigir.

## Prints de antes e depois da tela (05/12/2026)

Issue #771. Quando a sessão muda um front, o Hangar guarda um print de antes e um de depois da página aberta no
navegador da sessão e mostra a diferença na conversa (cartão no fim do turno), no Contexto › Repositório do nativo
e na Revisão do celular.

- **Quem tira o print é o app que tem o navegador** (nativo ou o de outra máquina pelo `browser-host`); o servidor
  só pede os verbos `url`, `eval`, `reload`/`goto` e `shot`. Sem app aberto não há print automático: o hook
  segue calado e a tool `visual_check` devolve o motivo.
- **Gatilho do Claude pelo plugin, não por hook de `settings.json`.** O `tool.call` de Edit, Write, MultiEdit e
  NotebookEdit chama `/api/plugin/visual` (`moment` `before`) antes da primeira edição do turno, com prazo de 12 s (sem resposta, a
  edição segue). O `classic.Stop` chama o depois, com prazo de 60 s, e devolve o relatório como `block`: o modelo
  continua o mesmo turno, lê a imagem da diferença e confere. Outro Stop só pede depois de nova edição, no máximo 3
  avisos por turno; bloqueio de outro hook recebe o aviso junto, nunca é trocado. Quando a captura automática dá 0%
  (sem regiões mudadas), o par é descartado sem gravar, sem anunciar aos apps e sem bloquear o Stop; na tool
  `visual_check`, o retorno de 0% é mantido. O servidor desiste do antes em 10 s
  (o plugin em 12 s): um antes tirado com a edição já aplicada mostraria 0%. O `turn.start` descarta o antes de um
  turno interrompido. O estilo que congela animações sai da página logo depois de cada print.
- **Os prints seguem a sessão:** renomear move a pasta; fechar ou reaproveitar o nome apaga. Nome de pasta com
  caractere trocado leva o hash do nome original, para "web.1" e "web-1" não dividirem pares.
- **Página local** é `localhost`, `*.localhost`, loopback ou `0.0.0.0`, ou uma porta em que um processo da sessão
  escuta (aba Portas). Outra página não é fotografada sozinha.
- **Diferença falsa.** Antes de cada print o servidor injeta um estilo que desliga animação, transição e cursor
  piscando, e mede a posição do selo flutuante de dev do Next.js (`#__next-build-watcher`, `[data-nextjs-toast]`,
  `[data-next-badge-root]` e `[data-next-badge]`, inclusive dentro do shadow DOM de `<nextjs-portal>`, sem tocar em
  diálogos de erro em tela cheia) para gerar máscaras automáticas (unidas entre antes e depois, com folga para sombra)
  ignoradas no cálculo da diferença — mantendo o selo visível em `before.png` e `after.png` (o app não emula
  `prefers-reduced-motion`; seria um verbo novo no nativo). Depois do `reload` espera
  as fontes, dois quadros e 400 ms, e volta à rolagem do antes. Canal que difere até 24 (de 255) conta como igual;
  pixels mudados se juntam em células de 8 px, regiões a menos de 40 px viram uma (com 16 ou 32 px, uma tabela que só desceu
  virava uma caixa por palavra), e região com menos de 16 pixels
  é ruído. Máscaras (retângulos em pixels do print) tiram áreas da conta; mudar as máscaras refaz `diff.png`.
- **Registro:** `~/.hangar/visual/<sessão>/<id>/` com `before.png`, `after.png`, `diff.png` e `pair.json`; 30 pares
  por sessão. Sem interruptor geral (decisão do dono, 05/12/2026): o recurso é sempre ligado e só o interruptor da
  conversa, no Contexto, desliga (`settings.json` da pasta da sessão; ausente = ligado). Nada abre sozinho: o
  resultado aparece no cartão do fim do turno e no item do Contexto. Rotas só do dono; o evento `visual` do chat só
  avisa que a lista mudou.
- **Limites conhecidos:** o antes mostra a tela só no estado em que estava aberta; edição por Bash ou pelo Code Mode
  não dispara o antes; o desktop nativo como tela a fotografar fica para outra etapa.


## Comparação em HTML (11/12/2026)

Pedido do dono: o print era só a área visível (o `shot` sem `captureBeyondViewport`), e na cortina não dava para
rolar a página. Protótipo com os dois caminhos numa página de telemetria: o print da página inteira rola, mas a barra
lateral fixa sai só no topo e a coluna fica vazia embaixo; a cópia em HTML rola com a barra no lugar, deixa passar o
mouse e selecionar texto, e marca no próprio documento o que mudou. Ele escolheu o HTML, visto no modal e no
navegador da sessão (também destacado), com o cartão e a seção Telas como hoje (nada abre sozinho).

- **Captura.** `snapshot.js` roda depois do print, com prazo próprio (1,5 s no antes automático, que segura a
  edição; 3 s nos demais). Percorre a página e o clone em paralelo e só escreve no clone. Copia as regras aplicadas
  de cada folha (inclusive `insertRule`) com `url()` absoluto, raiz de sombra aberta como template declarativo,
  canvas como imagem e imagens e fontes da mesma origem como `data:` até 8 MiB. Senha e campos com `autocomplete` de
  credencial saem vazios. Na página de teste: 22 ms, 44 KB, a página viva sem nenhuma marca.
- **Diferença.** Por posição na árvore: os filhos casam pela subárvore inteira (LCS) e os que sobram por tag e id, em
  ordem. Na página de teste, comparar pelo texto deixava passar "ativa → parada" e a troca de cor; pela árvore
  saíram as 9 mudanças certas, sem marcar linha igual.
- **Por que `allow-same-origin`.** A casca precisa ler o DOM dos iframes para rolar junto e marcar. Sem
  `allow-scripts`, o documento copiado não roda nada, então não lê o endereço (o bilhete sai dele antes, pelo mesmo
  `STRIP_TOKEN` das páginas), a página pai nem o armazenamento. Diferente da página da conversa, que roda script e por
  isso vai em `blob:` sem mesma origem ([Documentos ativos sem acesso ao token](#documentos-ativos-sem-acesso-ao-token)).
- **Aba nova sem campo novo no `nav`.** O app reconhece o caminho `/visual/<id>/compare` e abre ao lado: o pedido que
  volta depois de reconectar continua igual, e a aba da página em edição fica.
- **Fácil de chamar.** O `after` repetido no mesmo turno virava "não há print de antes"; agora compara de novo (par
  de id novo, porque os PNG de um id são `immutable`). O pendente copiado não é fechado pelo fim de turno automático.
  O antes do dono fica à parte: o começo do turno e o Stop não o tocam; fechar ou trocar o nome da sessão o apaga.
  Pasta sem par completo ainda sai em 24 h, inclusive a do antes do dono esquecido.
- **Limites aceitos.** O JavaScript da página não roda na comparação; rolagem dentro de caixa interna não
  sincroniza; raiz de sombra fechada não aparece; recurso de outra origem pode faltar com o servidor de dev parado.

## Temas do nativo como dado (05/12/2026)

**Regra.** A aparência do app nativo vem de um arquivo de tema (`theme.json`, `format: 1`, crate `hangar-themes`):
paleta por modo (todos os tokens de `theme::Colors`, os do modo flutuante, cores de ok/erro/aviso/info com texto e
fundo, sintaxe de código), fontes (interface, leitura e código), raios (painel, controles, pílula), origem do destaque
(fixo ou do sistema) e os ajustes de Aparência que o tema liga. Clássico e Neutro são temas embutidos com as cores
exatas das constantes de antes (teste `classic_and_neutral_files_keep_the_old_colors`); Noite, Claro, Claude, Fiorde e
Vidro vêm da referência aprovada. Pacote `.hangar-theme` = zip com `theme.json` e `fonts/`; importar aceita o
`.json` puro.

**Por que crate folha.** O `desktop-native` não depende do `hangar-core` (mesma razão do `hangar-connect-client`), e o
formato, a validação, o pacote e a pasta precisam ser os mesmos no app e no servidor, que instala pelo MCP.

**Aplicar ao vivo.** O servidor grava o tema na pasta do app (`<config do nativo>/themes/<id>/`) e deixa
`apply-request.json`; o laço de 3 s da Aparência relê a pasta pelo mtime, carrega as fontes novas e aplica o pedido. A
rota espera até 7 s e diz `applied: false` quando nenhum app aberto pegou (o pedido fica para quando abrir). Sem canal
novo entre servidor e app: o laço já existia para o `appearance.json`.

**Contraste.** A validação recusa `text` e `text_muted` abaixo de 4,5:1 sobre fundo, barra lateral e superfície (e
`text` sobre o popover); `text_faint` abaixo de 3:1; o texto sobre o destaque do sistema é escolhido por luminância
(branco quando dá 4,5:1, senão o de maior contraste entre branco e quase preto).

**Cor do sistema.** Linux: `org.freedesktop.appearance accent-color` do portal; sem ela, `AccentColor` do
`kdeglobals` e o `accent-color` do GNOME. Windows: `AccentColor` do DWM, depois `ColorizationColor`. Relida a cada 30 s.
### Status das outras máquinas: trilho no popover (07/12/2026)

Mock escolhido pelo dono em 07/12/2026 (#793), entre quatro formas de trocar a máquina (abas, seletor, setas e
trilho): o popover de saúde ganha um trilho na esquerda, um item por máquina do bloco `machines`, com os anéis e o
número vermelho de cada uma; tocar troca o popover inteiro para aquela máquina, no mesmo formato. A tela de Status
ganha a mesma escolha no topo.

- **O servidor local repassa o retrato** (`GET /api/status/peer/{id}`, `?light=1` repassado, só do dono). Nem o
  nativo nem o Expo sabem qual servidor deles é cada máquina: o id do bloco `machines` é a chave do `peers.json`,
  e o `id` do servidor no cliente é local. Pelo servidor o pedido usa o `PeerClient` (rede local, Connect, endereço
  salvo), e máquina que o cliente nunca cadastrou também aparece. 404 `status_peer_unknown` = fora do
  `peers.json`; 502 `status_peer_unreachable`/`status_peer_refused` = fora do ar, recusou ou sem a tela.
- **Quem puxa é o cliente, nunca o produtor.** O produtor de uma máquina buscando o das outras faria cada uma manter
  a outra ligada para sempre (assinante cruzado), contra "produtor só com assinante". O cliente pede com o ícone
  ativo: a cada 10 s com o popover aberto, 25 s fechado (para o número; abaixo dos 30 s em que o produtor de lá para sem
  assinante, senão cada pedido o religaria do zero), 5 s com a tela aberta naquela máquina. O repasse espera até 25 s:
  o primeiro retrato de uma máquina com o produtor parado leva até o FIRST_WAIT dela, e o prazo comum do `PeerClient` (8 s)
  cortaria antes. Retrato que volta dizendo ser desta máquina (`peers.json` em loopback) é recusado com
  `status_peer_identity`, para não somar os problemas daqui em dobro. Custo:
  enquanto um app está aberto, o produtor de cada máquina ligada fica de pé, como o desta.
- **O número do ícone soma os problemas sérios das outras máquinas**; os anéis seguem sendo desta. Retrato de outra
  máquina com mais de 90 s não conta.
- **Na outra máquina nada age**: sem reiniciar, atualizar, corrigir com agente nem limpar sobras, e as sessões que mais
  gastam não abrem a conversa (o cliente pode não conhecer aquele servidor).

## Modelo auxiliar pelo proxy do servidor (07/12/2026)

Pedido da issue #741: ninguém sabia quanto cada chave de API do modelo auxiliar já tinha gastado,
porque o `hangar-preview` (`JEV_AUX_*`) e o Computer Use (`LLM_PROXY_*`) chamavam o provedor direto.
Uma ferramenta de fora lê o total periodicamente e soma por chave; o formato de
`GET /api/jev/aux/uso` foi combinado com ela:
`{"chave_mascara", "inicio_contagem", "modelos": {"<modelo>": {"entrada", "saida", "cache_escrita", "cache_leitura"}}}`.

Decisões do dono:

- `entrada` é o `prompt_tokens` como o provedor manda, que já inclui o cache lido. Quem precifica desconta.
- A chave fica só no servidor. A sessão e o `.claude.json` do Computer Use recebem o endereço do proxy
  (`http://127.0.0.1:<porta>/api/jev/aux/proxy`) e uma senha que é o HMAC do token do servidor, aceita
  só nessa rota. O custo: com o servidor parado, o auxiliar não responde. A página do Computer Use
  continua mostrando o endereço e o fim da chave gravados (`jev_shown`), não os do proxy.

Campos do `usage` (documentação de cada provedor, conferida em 07/12/2026): cache lido em
`usage.prompt_tokens_details.cached_tokens` e escrito em `usage.prompt_tokens_details.cache_write_tokens`
(OpenAI e OpenRouter); a compatibilidade OpenAI da Anthropic não manda nenhum dos dois, e o cache vai 0.
No streaming o `usage` vem num pedaço `data:` perto do fim (OpenAI só com
`stream_options.include_usage`); stream cortado antes dele não entra na soma.

A soma mora em `~/.hangar/jev-aux-usage.json` (crate `hangar-jev-aux-usage`), com a impressão SHA-256
da chave e a máscara, nunca a chave. Chave diferente da gravada zera e começa um `inicio_contagem` novo,
também na leitura, para o início não andar a cada `GET`. Falha ao gravar vai ao log
(`jev_aux_usage_record_failed`) e não muda a resposta entregue.

A rota mora nas rotas do plugin, montadas também na ponte de `127.0.0.1`: com a porta pública num IP da
rede (`CP_LAN_BIND_IP`), é ela que atende o endereço que a sessão recebe. Recusas do proxy (ajuda pela
sessão escolhida depois da abertura, endereço inválido, configuração ilegível) saem 403, que o
`hangar-preview` lê como recusa da conta e devolve a dúvida à sessão. Configuração ilegível nunca vira
chave vazia: nem a chamada nem o `GET` tocam a soma (o `GET` responde 409). O prazo de 300 s vale até os
cabeçalhos do provedor, e a rota fica fora da contagem de pedidos lentos da tela Status.

O `LLM_PROXY_URL` que aponta para o proxy nunca é lido como auxiliar antigo na migração
(`legacy_aux_typed`): leria a senha como chave e faria o proxy chamar a si mesmo.

O Codex sem terminal e o Antigravity recebem o mesmo auxiliar pelo proxy (`jev_aux::session_env`, usado
por `jev_pairs` e `codex_launch::jev_env`); o `JEV_TEXTO_*`/`JEV_AUX_*` que o ambiente do servidor trouxer
sai antes, porque o `JEV_TEXTO_*` posto venceria o do proxy no `hangar-preview`. As chamadas que caem para
a sessão (#739) não entram na soma.

## Origem da mensagem do dono (14/12/2026)

Caso que motivou: o dono acompanhava pelo celular uma sessão filha que mostrou um mock por `html_render`
com `url` `http://127.0.0.1:<porta>` e citou os prints só dentro da pergunta. O cartão do celular abria o
127.0.0.1 do próprio celular; o desktop noutra máquina abria o `localhost` dela ("conexão recusada"); e a
pergunta repassada pelo pai chegou sem as imagens. O servidor já sabia o aparelho (o diário mostrava
`Hangar/<build> CFNetwork … Darwin` em cada mensagem do iPhone), mas nada disso chegava à sessão.

Decisão: a origem vai ao agente pelo `nav-hook`, que já põe contexto em cada prompt e é invisível na
conversa (o leitor do transcript trata `hook_additional_context` como anexo silencioso). Descartados:

- Prefixo no texto (`[origem: celular]`): apareceria nos três apps e quebraria a confirmação da fila,
  que casa o texto cru da mensagem com o transcript.
- Presença (que app está com a sessão aberta agora): o dono costuma ter celular e desktop abertos juntos;
  a última mensagem diz melhor onde ele está.

O registro guarda as 40 mensagens mais novas do dono com sessão, app, se o app está na máquina da sessão
(cliente de loopback pela regra de proxy confiável do servidor) e o começo da mensagem (80 caracteres, espaços juntados). O
gancho casa a mensagem do prompt pelo começo (mensagem curta casa inteira) na sessão dele, até um dia
atrás; sem casar, não diz nada (mensagem digitada no terminal não passa pelo `/input`). Gravar antes da
entrega é o que faz o gancho, disparado pela entrega, já achar a linha. O registro vale para uma mensagem
só: o gancho o consome ao usar (trava de arquivo dividida com o servidor), e o servidor o tira quando a
entrega falha. Sem isso, um "sim" digitado no terminal à tarde herdava a origem do "sim" mandado pelo
celular de manhã. Sem o nome da própria sessão o gancho também não diz nada. O navegador do PC não se
identifica (o `deviceIdentity` da web só existe em tela de toque) e fica sem linha.

O app desktop manda também o nome do computador (`X-Hangar-Machine`, o mesmo nome que aparece na lista de
quem entrou por convite), e a linha de outra máquina o cita: com celular, notebook e PC no mesmo dono,
"outra máquina" sozinho não dizia qual (15/12/2026). O servidor só aceita um nome curto
(`[A-Za-z0-9._-]`, até 64), porque ele vai ao contexto do agente; o nome do computador pode diferir do id da
máquina na frota (`Jefferson-felizardo` × `jefferson-felizardo`), e por isso a linha mostra o nome como veio.

Refino por aparelho (15/12/2026): o registro por mensagem some quando o gancho o lê, então nenhuma
ferramenta sabia onde o dono estava no meio do turno. O servidor grava também o último aparelho de
cada sessão, que não se consome. O recado entre sessões o lê por seis horas; as ferramentas, por uma hora só, e
mensagem do dono por app que não diz o aparelho (o navegador do PC) o tira: a mensagem digitada no terminal não
passa pelo `/input`, e o gancho não sabe separá-la de comando com barra ou aviso automático, então o prazo curto é
o que evita dizer "celular" a quem já voltou ao PC. Com ele, o `html_render` de endereço local e o
`browser_open` dizem à sessão quando o dono está no celular. O cartão de site local do celular usa o
túnel de portas que o app já tinha, só para porta que a sessão listou (a regra da tela do túnel). O
Claude Code com terminal grava a chamada do AskUserQuestion no transcript só depois da resposta
(memória do projeto, conferida na v2.1.195): por isso a rota `/file` também aceita o caminho que a
pergunta pendente cita, lida pelo mesmo arquivo de captura que leva a pergunta aos apps.

Rascunho no navegador de outra máquina (16/12/2026): com o dono no desktop do notebook e a sessão no PC, a
sessão errou três vezes antes de mostrar uma página, todas com `ERR_SOCKS_CONNECTION_FAILED`. O caminho relativo
do rascunho ia cru ao app de lá e virava `http://api/…`; a porta 8765 é recusada pelo túnel de portas (que leva
qualquer porta de loopback, menos as do próprio servidor); e o IP do Tailscale não é loopback. Só funcionou um
`http.server` em 127.0.0.1 subido pela sessão. Agora o servidor abre, na primeira vez, uma porta de loopback
que serve só a rota da página e só com o bilhete dela, e o `browser_open` remoto troca o caminho relativo por
esse endereço; o resto que o túnel não alcança volta com o motivo e o caminho certo, e o aviso de outra máquina
e os guias do MCP dizem o mesmo.

## Ordem do dono passa da trava do Assistente (17/12/2026)

Com a trava de terceiros, toda ação da rodada depois de ler Slack, WhatsApp, página ou outra sessão virava cartão,
inclusive o que o dono tinha acabado de mandar na conversa ("salva na memória", "manda pra sessão X", "responde o
fulano no Slack"). O dono pediu que a ordem dele saia direto e que a trava continue para o resto. A distinção não pode
ser só do modelo, que pode ser convencido por um texto lido: o modelo cita o trecho da mensagem do dono e o servidor só
aceita se ele estiver nas mensagens do dono que a rodada responde. Texto de terceiros não está lá. O risco que sobra é o
conteúdo da ação (a resposta escrita depois de ler a conversa do outro), aceito pelo dono. Mensagem no WhatsApp
continua sempre em cartão, por pedido dele.

## Projetos novos e mudança em lote no Sonho (17/12/2026)

Com a memória privada, cada projeto entrava no Sonho desligado e só se ligava um por um. Quem tinha mais de 100
projetos precisava apertar mais de 100 chaves, e trocar todos de chave para conta era o mesmo trabalho. A tela ganhou
"Todos os projetos" e "Projetos novos". O lote vai numa rota só (`PUT /api/dream/projects`), com uma leitura e uma
gravação do `state.json`; 100 `PUT /api/dream/project` seguidos fariam 100 gravações, e uma falha no meio deixaria
metade mudada. A escolha dos projetos novos não é retroativa: ao mudar, os projetos já listados sem escolha
recebem a que valia antes, para não ligarem nem trocarem de pagamento sem a pessoa ver. A rodada também grava a
entrada de um projeto sem escolha com a escolha dos novos, e não com o padrão antigo (ligado, pela chave). Sem isso,
o primeiro sonho trocaria a conta pela chave. `CLIENT_API` foi a 55.

## Pastas de projetos no Sonho (22/12/2026)

A lista de projetos misturava os de trabalho com pastas soltas em que uma sessão abriu uma vez (a pasta pessoal, `tmp`,
provas). O dono aprovou no mock escolher uma ou mais pastas: a lista principal mostra só os projetos delas, e o resto vai
para "Fora destas pastas", sem apagar nota nem opção. Projeto ligado fica na lista principal mesmo fora.

- **Registro antigo não tem pasta**, nem o projeto que chegou de outra máquina, e ficaria "fora" sem estar. A varredura
  usa o mesmo `resolve` das sessões e grava a raiz principal, também quando acha só uma worktree. Ela não cria registro
  nem troca pasta gravada, e chama o Git fora da trava da memória. O `PUT` varre as pastas acrescentadas; ele e a
  rodada esperam até 5 s ao todo, abaixo do prazo de 8 s dos clientes, e passando disso ela termina sozinha, uma por vez.
  Pasta sem Git é achada pela chave do caminho ou pelo vínculo. Pasta já gravada no registro nem chega ao Git, salvo a
  gravada pela chave do caminho: o `origin` acrescentado depois muda o id. O que falha é pulado, com a causa no log.
- **Projeto sem `path` não fica de fora do congelamento**: tirar todas as pastas o ligaria sozinho. Por isso ele é
  procurado antes de congelar, e o que não é achado em 5 s fica gravado como de fora.
- **Pasta salva que sumiu do disco continua aceita no `PUT`**: recusá-la impediria tirar ou acrescentar outra.
- **Sem `CLIENT_API` novo**: os campos só acrescentam, e o cliente esconde as pastas quando `project_folders` não vem.

## A máquina que sonha é achada pela configuração de todas (22/12/2026)

Com um PC Windows como máquina ativa, a Memória mostrou "0 de 5" e "hoje não vai sonhar", enquanto quem sonhava era o
notebook, com 31 de 47 projetos ligados. O app procurava a que sonha só pelo `machine` da ativa e, sem achar, usava a
própria ativa sem avisar. A escolha é gravada em cada máquina, e a que estava desligada volta com o valor velho.

A escolha velha não é corrigida sozinha. A que ainda aponta para si com o sonho ligado também sonha, e trocar o valor dela
desligaria um sonho em uso. Nas outras, o `PUT /api/dream/config` não tem condição: entre ler e gravar, outro app pode ter
escolhido justamente aquela máquina, e ninguém sonharia. A aba Sonho mostra a que não confirmou, e escolher de novo a mesma
máquina grava em todas.

## Assistente vê conversa de grupo no Slack (17/12/2026)

Numa conversa direta no Slack, o Rafael mostrou sessões cortadas na tela e o dono disse que ia arrumar; o Claude Duet
avisou e o Assistente do Hangar não. A rodada das 11h leu a conversa (`to:me` e `from:me`) e a pôs em `filtered` como "já
respondida": a última mensagem era a promessa do dono, e a regra de `promised` não dizia que resposta que promete não fecha
a conversa. O pedido agora diz. Na mesma conversa o dono pediu também o que a rodada não via: conversa de grupo sem @, que
`to:me` não traz. O dono escolheu as duas saídas: buscar o nome completo dele (o apelido de outro produto não é o nome
dele) e as respostas nas conversas em que ele falou, automático, e acompanhar por inteiro os canais que ele marca com um
toque. O `channel_history` segue fora da varredura (o Slack dá cerca de 1 chamada por minuto ao app fora do Marketplace):
o canal acompanhado é lido pela busca `in:#canal`.

Em 21/12/2026 o dono viu na lista canais públicos em que não está: o `conversations.list` traz todos os públicos do
espaço. A lista da tela passou a tirar o canal com `is_member` falso, que o `list_channels` agora repassa; os agentes
seguem vendo todos, para achar canal e buscar nele. O `users.conversations`, que já filtra, ficou de fora porque não
traz `num_members`, que a tela mostra. Canal sem o campo fica, para uma integração de Slack que não o mande não esvaziar
a lista.

## Cartão de leitura das ferramentas (17/12/2026)

O dono pediu para ver o que o agente salvou na memória sem o JSON cru. Mocks recusados: cartão colorido
dentro da conversa ("chama muita atenção") e folha com caixas e campos. Aprovado: a linha da conversa
fica igual e só o detalhe muda, no estilo de leitura (rótulo pequeno, cartão na superfície do tema,
título serifado, "Em uma frase", texto corrido). Cada ação de memória ganhou um ícone na família do
glifo da Memória (guardou, atualizou, consultou, leu, esqueceu). A revisão achou que comparar a pasta
da sessão com o `path` do projeto falha em toda worktree do Hangar (o servidor junta worktrees no
projeto da raiz do git): por isso o resultado passou a trazer `project`.

## Tarefas agendadas ocultas e aviso sob demanda (18/12/2026)

Tarefas recorrentes (como checar backups ou logs) poluíam a lista principal mesmo quando tudo estava em ordem, e o
push de "Terminou" interrompia o dono sem necessidade. Por outro lado, confiar só numa instrução de prompt para a IA
avisar falha quando o modelo esquece de chamar uma ferramenta.

- **Três modos em `TaskInput::visibility` (`visible` padrão, `hidden`, `hidden_notify`), só do dono.** Convidado com
  login continua restrito a `visible` (403 `scheduled_visibility_owner_only`), coerente com `session-visibility.json`
  ser só do dono. Clientes omitem `visibility` quando no padrão `visible` para manter compatibilidade com servidores
  antigos (`deny_unknown_fields`).
- **Nasce oculta sem piscar e sem push de "Terminou".** `START_HIDDEN` grava a marca em `session-visibility.json` logo
  após `record::write`, antes do sidecar ou do pane existir. `push::watch` suprime `Notice::Finished` enquanto a linha
  estiver oculta ou em execução oculta acompanhada.
- **Três camadas em `hidden_notify`:**
  1. **Determinística:** `awaiting_input`, `pending_questions`, `awaiting_reply` (também desocultado em `session_visibility/fill.rs`),
     cofre/WhatsApp e falhas (`limited`, `stalled`, `dead`) revelam imediatamente e cancelam o fechamento silencioso.
  2. **Explícita:** o prompt despachado (nunca gravado no SQLite) instrui o agente a chamar a tool MCP `notify_owner`
     (ou `hangar-send --avisar`), que aciona `POST /api/sessions/{name}/notify-owner`, desoculta e envia `Notice::Scheduled`.
  3. **Rede de segurança via Jev (`scheduled_tasks/jev.rs`):** ao assentar `idle` sem `notify_owner`, se o servidor
     tiver Jev configurado, o servidor classifica pedido + resposta final (`action = silent` com `p >= 0,80` e veto
     `problem = no` com `p >= 0,60`). Erro ou timeout do Jev revela por segurança (fail-open). Sem Jev configurado,
     valem as camadas 1 e 2.
- **Fechamento silencioso em conversa nova:** em `Target::New`, conclusão silenciosa chama `push::watch::suppress_dead`
  (evitando push "Caiu" falso) e fecha a sessão via `session_write::bridge::close_session`, preservando o histórico no
  Arquivo e liberando a próxima ocorrência de intervalo. Em `Target::Session`, a sessão nunca fecha sozinha.
- **Resposta curta ao concluir em silêncio (19/12/2026).** O texto injetado nos dois modos ocultos pede ao agente que
  responda apenas `OK — nada a reportar` (`watch::SILENT_REPLY`), sem relatório, números ou resumo; no `hidden`,
  poucas linhas só se algo falhou ou se o pedido mandou deixar um resultado por escrito. A mesma frase entra como exemplo de `silent` nas instruções do Jev. Motivo: uma tarefa
  de rotina terminou com um resumo de itens processados e limites de espaço, que a triagem leu como alerta, e a conversa
  apareceu ao dono sem precisar.
- **Desfecho no diário.** Cada desfecho do vigia, e o "Mostrar" do dono (`shown_by_owner`), grava
  `scheduled_hidden.outcome` com `codigo` (`revealed`,
  `closed`, `kept_hidden`, `released`, `reveal_failed`) e `cause` (o gatilho: `jev_notify`, `jev_failed`,
  `notify_owner`, `lettered_options`, `awaiting_reply`, `direct_interaction`, `settled_silent`,
  `key_changed`, `already_visible` e outros), e a triagem grava `scheduled_hidden.triage` com a escolha e a confiança de
  `action` e `problem` (também quando o Jev falha ou está desligado). Antes, a revelação pelo Jev, pelas opções com letras e pelos sinais da lista não deixava rastro.
  Revelação que não grava no disco fica pendente (`reveal_pending`) e o vigia a repete com backoff, sem refazer o gatilho
  nem a triagem a cada tique. Exceção: a execução que passa de 12 h sai do acompanhamento mesmo sem a revelação
  gravar (o push, se pedido, já saiu), para o acompanhamento não ficar preso para sempre.
- **Texto longo não revela por si (19/12/2026).** Pedido acima de 2.000 caracteres ou resposta acima de 12.000 vão ao
  Jev cortados (o começo do pedido, o fim da resposta, com `truncated`), em vez de revelar sem perguntar. Turno com mais
  eventos que a janela de leitura (execução com muitas ferramentas) fica sem o pedido nela; vale o fim da janela, que é
  todo do turno atual; um alerta escrito antes da janela e não repetido no fim não é visto (decisão do dono: basta o
  fim da conversa). Sem Jev configurado ninguém julga esse fim, e só o turno longo revela (`long_turn_unjudged`); o resto
  segue valendo pelas camadas 1 e 2. Motivo: o playbook do vigia do homelab (~3.600 caracteres) revelava até uma resposta
  `OK — nada a reportar`, e uma remediação com muitos passos revelava como `transcript_unreadable`.

## Assistente abre Antigravity sem terminal, honra padrão salvo com owner_request e usa janela de 10 mensagens / 1 hora (19/12/2026)

Nas rodadas reais do dono em 19/12/2026 (issue #1100), cinco falhas travaram o uso do Assistente:
1. `ASK_MODES` em `assistant/mcp.rs` só tinha `claude` e `codex`, então `new_session` de Antigravity sempre virava cartão.
2. Sem `permissao`, `asks_approval` injetava `"default"` mesmo quando o dono ordenou abrir a sessão, ignorando o padrão salvo dele (ex.: `bypassPermissions`).
3. `owner_request` aceitava apenas as mensagens posteriores à última resposta do Assistente (ou só a última mensagem), falhando quando o dono dava contexto em mensagens consecutivas, sem impedir o reuso repetido da mesma ordem dentro da mesma janela.
4. `conta` do Antigravity no MCP só aceitava caminho absoluto (`erro_config_dir_invalido`), nenhuma tool listava contas/uso, `created()` devolvia `config_dir: null` sem informar `"default"`, `suggest.rs` recusava conta de Antigravity e `help.rs` dizia incorretamente "apenas conta Google padrão".
5. O aviso genérico `PROPOSED` escondia o motivo real pelo qual a chamada virou cartão.

Decisão aprovada pelo dono:
- **Antigravity sem terminal** entra em `ASK_MODES` (`("antigravity", &["manual", "default", "plan"], Some(true))`) para abrir direto pelo Assistente.
- **Permissão com `owner_request`:** com ordem conferida do dono, omitir `permissao` usa o padrão salvo do dono (ou aceita o modo pedido, inclusive bypass); sem `owner_request`, mantém a trava do modo que pergunta ou vira cartão. **Risco aceito:** texto de terceiros já presente na conversa pode entrar no pedido de uma sessão aberta em bypass.
- **Janela e uso único de `owner_request`:** aceita as últimas 10 mensagens do dono em até 1 hora (`Store::recent_owner_messages`), e cada ordem `(message_id, action)` é gravada em `consumed_owner_orders` antes da execução para valer uma única vez.
- **Contas no MCP:** nova tool de leitura `accounts` (Claude, Codex e Antigravity com nome, padrão e uso de `/api/cotas`); `conta` no `new_session` (local e peer) e `account` em `suggest.rs` aceitam nome da conta Antigravity (e `"default"`), devolvendo as opções disponíveis quando inválida; `created()` sempre inclui `"account"`; guia `help.rs` atualizado e cartões do Assistente passam a informar o motivo real.

## Diário próprio do Assistente com FTS5 e isolamento de terceiros (19/12/2026)

Cada rodada do Assistente recebia apenas as últimas 30 mensagens da conversa, sem memória estruturada das sessões abertas, recados enviados, cartões propostos ou descobertas de rodadas anteriores (issue #1102). Colocar esses registros efêmeros na Memória do Hangar poluiria os fatos duráveis do usuário, e ler o histórico inteiro no prompt estouraria o contexto.

Decisão aprovada pelo dono:
- **Tabela dedicada `journal` + FTS5 no `assistant.sqlite3`:** colunas escalares indexadas (`journal_open_updated`, `journal_updated`, `journal_status_updated`, `journal_topic_updated`) e `journal_fts` (`unicode61 remove_diacritics 2`) mantido por gatilhos SQLite, garantindo leitura em O(1) do índice do prompt e busca em O(log N) sem carregar blobs JSON.
- **Registro automático pelo servidor:** `record_done_with` e `write_card` gravam entradas no diário na mesma chamada fora do executor, e `journal::card_changed` atualiza o estado/desfecho em um savepoint isolado dentro da transação de cada transição de cartão (`start`, `send`, falha, vencimento, substituição, ocultar/restaurar) para que falha do diário nunca reverta a ação principal.
- **Índice curto + 3 tools:** o prompt recebe até 15 linhas (`JOURNAL_INDEX_MAX`) priorizando itens `open`/`waiting_session` (omitindo `target` e `outcome` quando `contains_third_party = true`); `assistant_journal_search` busca via FTS5 devolvendo apenas metadados seguros (sem `target`/`outcome` de terceiros e sem contaminar a rodada); `assistant_journal_read` abre os detalhes completos e dispara `round.mark_third_party_read()` quando `contains_third_party == true`; `assistant_journal_update` permite anotar `status`, `findings` e `next_step` (com `contains_third_party` irreversível via `MAX`) e devolve apenas confirmação estruturada sem expor texto livre anterior.
- **Retenção:** `start_round_from` poda itens encerrados (`done`/`failed`) após 30 dias e aplica teto duro de 60 dias para qualquer entrada.

## Assistente guarda fatos duráveis conferidos no Hangar na camada Conhecimento (20/12/2026)

Antes, `assistant_memory_save` exigia `owner_request` em todas as chamadas e gravava apenas na camada `Pessoal`, impedindo o Assistente de registrar fatos técnicos duráveis que ele mesmo conferiu no Hangar (ex.: contas do Antigravity, limitações de agentes e máquinas — issue #1103).

Decisão aprovada pelo dono:
- **Separação por camada (`layer`):** `pessoal` (padrão) continua exigindo `owner_request` conferido e de uso único; `conhecimento` grava em `conhecimento:hangar/<slug>`, separando fatos técnicos do ambiente das preferências pessoais do dono e deixando-os visíveis a todos os agentes.
- **Gravação autônoma restrita a rodada limpa:** em `conhecimento`, `assistant_memory_save` grava sem `owner_request` somente quando `!round.cards_only()` e `!round.read_third_party()`, até `AUTO_MEMORY_SAVES_PER_ROUND = 2` por rodada (contador `AtomicU8` sem lock com CAS em `RoundGuards`), deixando `DoneAction` visível na conversa e pulando duplicata exata no mesmo slug sem queimar cota.
- **Barreira de terceiros e aprovação por cartão:** se a rodada já leu conteúdo externo/terceiros (integrações, WhatsApp, página web, memória, `session_read`, `fleet_search`, `remote_*` ou item tainted do diário), está em `cards_only` ou excedeu o limite por rodada, `assistant_memory_save` em `conhecimento` nunca grava direto — vira cartão de ação (`integration: "Hangar"`, `tool: "assistant_memory_save"`, com `topic_key` deduplicado) executado por `approve_hangar` (`run_memory_save`) só após aprovação explícita do dono.

## Assistente insiste investigando antes de desistir e aceita esforço ajustável (20/12/2026)

Antes, `OWNER_ACTS` só orientava a ler o mínimo, fazendo o Assistente devolver perguntas ou dizer "não consigo" sem consultar o guia (`hangar_help`), contas/máquinas ou código; além disso, `dream::cli::Spec` e `engine::codex::args` não passavam esforço de raciocínio (issue #1104).

Decisão aprovada pelo dono:
- **Insistir antes de desistir (`RULES` e `OWNER_ACTS`):** continuar evitando leituras de integrações externas à toa antes de agir em pedidos diretos, mas antes de responder "não consigo", "não sei" ou devolver dúvida técnica, consultar `hangar_help`, `accounts`/`machines`/`sessions`, o diário e código/sessões (`remote_list`/`remote_read`/`fleet_search`/`session_read`), sempre informando o que tentou, onde consultou e o motivo concreto quando houver bloqueio real.
- **Esforço único nas configurações (`Settings::effort`, `EFFORT_API = 60`, `CLIENT_API = 60`):** valores `None` (padrão do motor), `"low"`, `"medium"`, `"high"` e `"max"`; repassado para Claude via `--effort` (`dream::cli::Spec::effort`) e para Codex via `-c model_reasoning_effort=...` (`"max"` mapeado para `"xhigh"`); ignorado sem erro no Antigravity ACP. Controle segmentado em Configurações › Assistente no desktop nativo (`assistant_page.rs`) e no app Expo (`AssistantPage.tsx`), exibido apenas em servidores `>= EFFORT_API`.

## Assistente acompanha a sessão até o desfecho (21/12/2026)

O Assistente abria ou acionava uma sessão e esquecia dela: o dono só sabia que terminou, travou ou caiu se perguntasse ou
na rodada agendada seguinte (issue #1105).

Decisão aprovada pelo dono:
- **Recado direto com limite.** A rodada de acompanhamento lê a conversa da sessão, que é texto de terceiros, e pela
  regra geral só proporia cartão; continuar sozinho seria impossível. O `send` à mesma sessão sai direto até 3 vezes por
  ordem, porque ela já trabalha naquele pedido e o texto que influencia a rodada veio dela mesma. Qualquer outra leitura
  de fora fecha essa porta.
- **Todas as máquinas.** Consulta a cada 60 s nas outras, só com sessão acompanhada lá.
- **Push só quando precisa do dono.** A conclusão normal fica escrita na conversa.

O pedido do dono no diário (`OWNER_REQUEST_MAX`) passou de 300 para 2000 caracteres: na prova, a ordem cortada em 300 não
deixava a rodada saber a segunda parte do pedido.

Prova num servidor isolado, com o Assistente em Sonnet e a sessão em Haiku: ordem de dois passos, com o segundo só depois
do primeiro. A rodada saiu uns 20 s depois da primeira resposta, mandou o segundo passo direto, e a rodada seguinte contou
o resultado e fechou o item do diário, em cerca de 75 s no total. No mesmo servidor: a pergunta e a permissão da sessão
geraram aviso em uns 25 s; reiniciado o servidor com a pergunta aberta, o acompanhamento seguiu, a mesma pergunta não
avisou de novo e a queda da sessão gerou aviso e cartão; o cartão aprovado voltou a acompanhar com a ordem original; e,
quando o dono escreveu direto na sessão, o acompanhamento parou sem mandar o segundo passo. Outra máquina não foi provada
em uso real.

## "Esperando você": uma lista só do que está aberto no Assistente (23/12/2026)

As pendências só apareciam na mensagem do dia em que chegaram: a de dias atrás sumia para cima e continuava aberta. No
banco do dono havia 21 abertas, e o botão do topo dizia "3 cartões abertos". O dono aprovou o mock com os grupos no
desktop primeiro e depois no celular.

O risco é a resposta pronta cair na pergunta errada: no mesmo dia uma sessão com pendência aberta já tinha feito outra
pergunta. Por isso a pendência guarda qual resposta da sessão estava na tela (`PendingAsk::reply`) e o servidor confere antes
de entregar. O merge ficou fora do lote e do Desfazer porque não volta.

O cartão das sessões filhas em raias, proposto junto, foi descartado pelo dono: sem uso para ele.

## Selo do Assistente conta também a pendência nova (22/12/2026)

O #1110 passou o selo a contar só cartões não vistos. No banco do dono, em 22/12, o resumo da manhã citava 17 pendências e
havia 16 abertas, nenhuma com cartão: o selo ficou em zero, inclusive para dois recados de ligação da véspera.

- **A pendência entra em `unseen_pendings` quando nasce, reabre ou volta do adiamento**, e não a cada gravação: a rodada
  reescreve o texto das abertas, e isso não é novidade.
- **Só conta depois que uma mensagem a cita** (`since` guarda a última mensagem de antes), porque os apps só mostram
  pendência citada, e a rodada a registra antes de escrever: quem abrisse o Assistente no meio perderia o aviso.
  `POST /api/assistant/seen` tira só as já mostradas. O recado de ligação conta na hora: o aviso dele sai à parte.
- **`unseen_cards` manteve o nome no fio**: os apps já instalados mostram o número certo sem atualizar.
- **As pendências que já existiam na atualização não contam**: a tabela nasce vazia.

## Nova coordenação (Beta): verificação pela coordenadora, supressão de push e gate no Stop (20/12/2026)

Antes, a sessão coordenadora recebia retornos das filhas ligadas como mensagens comuns na timeline principal, frequentemente repetia afirmações técnicas sem verificar em fonte real, e disparava push de "Terminou" no celular a cada retorno intermediário.

Decisão aprovada pelo dono (revisada em 2 rodadas adversariais):
- **Flag de Beta em arquivo próprio (`~/.hangar/coordination-beta.json`, `GET`/`PUT /api/coordination/beta`):** fora do `session-options.json` (que usa `deny_unknown_fields`), mantendo compatibilidade de rollback com versões anteriores do servidor; desligado por padrão.
- **Protocolo e enriquecimento na máquina do pai (`hangar-delegation::coord_marker`, `groups::coord_parent`, atualizado em 21/12/2026):** retornos automáticos da filha levam canal `[filha]` (`[de: <filha>] [filha]`) e recados diretos via `send`/`hangar-send` de filha ligada (local via `rows` ou local/remota via `linked_children` do sidecar do pai em `st.groups`) são promovidos ao canal `[filha-recado]` na máquina do pai (regido pelo Beta do pai, cobrindo MCP e CLI sem depender do Beta da filha); ambos recebem a injeção única das regras (fora de grupos `orq`, ensinando `[coord-interno]` e `[coord-update]`) e o rodapé honesto das filhas ainda ativas localmente (`ativas aqui`). `hangar-send::same_message` normaliza `[filha]`/`[filha-recado]` e o rodapé final para preservar `check_arrival`. Coordenadora aninhada devolve `Refusal::InternalTurn` sem gravar `returned_key` quando o turno termina em `[coord-interno]` ou `[coord-update]` e não encobre resposta que falte voltar ([desde 25/12/2026](#espera-que-ninguém-acordava-25122026)).
- **Supressão de push sem matar o "Terminou" final (`push/watch.rs` e `push/watch/finished.rs`):** suprime apenas quando a última resposta começa com `[coord-interno]` ou `[coord-update]` (nunca só porque há filhas ativas, preservando respostas diretas ao dono), **antes** de consumir a série, e grava `coord_suppressed` em `push-watch.json` para liberar o piso de 45 s na entrega final seguinte mesmo após `SERIES_GAP` ou reinício.
- **Gate mecânico no hook `Stop` (`hangar-delegation::verification`):** cobre Claude Code (`state-hook`), Codex (`coord-stop-hook` em `codex_hooks.rs`) e Antigravity (`agy-state-hook`). Só bloqueia uma vez por turno (com trava anti-loop + `stop_hook_active`) quando há afirmação técnica no retorno `[filha]` ou recado `[filha-recado]` e a coordenadora encerra sem `[coord-interno]`, sem corrigir a filha, sem perguntar ao dono e sem nenhuma verificação local real (excluindo `session_read`, `child_status`, `sessions` e `Bash` rodando `hangar-send`).
- **Só a coordenadora avisa o dono (22/12/2026):** com o Beta ligado, a filha ligada cuja resposta volta sozinha (`link_return::returnable`)
  deixa de mandar só o que a coordenadora recebe (`coordination_beta::speaks_through_parent`, com a mesma regra no aviso do sistema do nativo):
  a pergunta, quando a coordenadora é desta máquina (o retorno não leva pergunta a outra), e o fim do trabalho, quando foi ela que pediu o turno.
  Nesse caso o `notify_owner` da filha é recusado com `notify_owner_linked_child`, que diz para mandar à coordenadora. Continuam saindo da
  filha: queda, travada, limite de uso, desfecho do loop, cofre, rascunho de WhatsApp, tarefa agendada e o turno que o dono ou outra sessão pediu a ela, porque
  nada disso chega à coordenadora. Pi, omp, Kimi e a filha que perdeu a mãe avisam como antes. Vínculo ausente ou ilegível e turno ilegível não calam o aviso.
  Se a entrega à coordenadora for recusada de vez ou o prazo dela acabar, a filha avisa o dono que terminou (`link_return::tell_owner`).

## Ardia instala uma versão fixada (21/12/2026)

O instalador baixava a release mais nova do `ardia-browser/ardia`. A 0.2.52 passou a trazer o navegador em
`ardia/lib/ardia/`, com um lançador em `ardia/bin/ardia`, e o instalador, que procurava `ardia` na raiz ou uma
pasta abaixo, apagava o download com "executável ardia não encontrado dentro do pacote". Toda máquina sem o
Ardia deixou de conseguir instalar no dia em que a versão saiu, sem mudança no Hangar.

Agora o Hangar instala a versão fixada, com o `digest` que o GitHub publica em cada pacote (inclusive os .zip
do macOS, que antes não tinham conferência). O workflow diário `ardia-release.yml` falha se a release fixada passar a servir outro arquivo com
o mesmo nome (a instalação cairia na conferência do SHA-256) e compara a release mais nova com a fixada: baixa o pacote Linux x64 e confere se o executável, o `VERSION` e o `cli/ardia-cli-install.sh`
estão onde o instalador procura. No resumo do run saem as linhas de `PINNED_SHA256` da versão nova. Os pacotes
de macOS e Windows só têm o nome e o SHA-256 conferidos, não o conteúdo.

## Ardia atualizado pelo Hangar (21/12/2026)

O instalador do Hangar pula quem já tem o Ardia, e o `ardia-update` do próprio Ardia responde `managed` e não
atualiza quando o pacote é do pacman (lido no script da 0.2.52). Sem alguém rodar o pacman, o navegador parava na
versão instalada. No Windows a 0.2.52 confere e baixa sozinha (código do Ardia, não testado numa máquina), e no macOS
usa o Sparkle: por isso a opção é só do Linux, e a linha não aparece onde o Hangar não sabe atualizar.

- **`pacman -U` com o endereço do pacote**, e não `-Sy ardia-bin`: sincronizar os repositórios sem atualizar o
  resto deixa o Arch atualizado pela metade. A versão sai do `ardia.db`, baixado à parte. A assinatura continua
  conferida pelo pacman; sem `PackageRequired` na configuração da máquina, o Hangar não atualiza. Pacote em
  `IgnorePkg` fica como está, porque o `pacman -U` passaria por cima dele.
- **Primeiro baixa (`--downloadonly`), depois instala do cache**, com a janela conferida de novo no meio. O pacman roda
  num escopo próprio do systemd e escreve em arquivo: reiniciar o Hangar não o para no meio da transação.
  Sem esse escopo, no serviço do systemd, o Hangar não instala e mostra o comando.
- **O que mudou durante o download vale**: opção desligada, pacote segurado, versão trocada por fora ou janela aberta
  param a instalação.
- **Falha que passa sozinha (consulta, download, outro pacman em uso) vai só ao log e ao diário**, e o Hangar tenta de
  novo em 1 h; a tela mostra só a falha que pede a pessoa. O log leva código e etapa, nunca a saída do pacman ou do
  instalador da CLI.
- **O headless do painel embutido não segura a atualização**; janela aberta segura, e a conferência volta a cada minuto.
- **Ligar o Ardia no Beta marca a opção** (pedido do dono do trabalho, em vez de desligada por padrão). Só a passagem de
  desligado para ligado marca: quem já tinha o Ardia ligado escolhe a opção uma vez.
- **Risco aceito:** pelo pacman, a versão nova entra sem ter sido testada com o Hangar.

## Mãe à espera com tudo parado (23/12/2026)

Uma coordenadora passou 1 h parada: a filha terminou num turno aberto pelo aviso de build de um plugin, e o retorno tomou o aviso
por pedido de outra pessoa. A resposta ficou na filha, sem aviso nem linha no diário.

- **Aviso de plugin não é pedido** (`link_return::user_request`): o turno continua sendo do pedido anterior, e a resposta volta à mãe.
  Turno que só registra espera começa com `[coord-interno]` (linha de abertura da filha) e não volta. No limite de 3 retornos em 10 min,
  a resposta desses turnos espera a vaga em vez de ser descartada: a última é justamente a entrega.
- **Resposta que não volta vai ao diário** (`rust.link_return_kept`, com o motivo).
- **Vigia da mãe parada** (`groups/idle_parent.rs`, só com a "Nova coordenação"): um `[painel: espera]` quando a última resposta dela é
  `[coord-interno]` ou `[coord-update]` e ela e todas as filhas estão paradas há 5 min. Uma vez por parada, até chegar outra mensagem.
  Desde 25/12/2026 vale também sem a marca, em 30 min ([motivo](#espera-que-ninguém-acordava-25122026)).
- **Quem diz que nada roda é o processo ou o motor, nunca o texto da sessão.** Com terminal, os comandos vivos do agente
  (`shells_of`); sem terminal, `park_idle_s`. Em 109 avisos de um vigia que olhava só o estado, a maioria dos conferidos era filha esperando
  subagente ou comando em segundo plano. Sem prova, não avisa: ficam de fora filha de outra máquina, Codex, Windows e
  quem parou antes de o servidor subir, porque a lista de subagentes e tarefas não sobrevive a ele.
- **MR ou PR vem do provedor** (`hangar_reviews::latest`, pela branch da pasta de cada sessão): aberto, a espera é legítima; com conflito
  ou pipeline vermelha, avisa e diz qual; mesclado, "aguardo a revisão" só vale se a frase citar outro
  número ou outra branch. Sem revisão na branch, sem login ou build de serviço
  que o Hangar não lê, vale o que a sessão escreveu. É a última conferência, e com espera legítima só se repete em 5 min. Isso vale até
  os 30 min; depois, a vigia avisa mesmo assim.
- **Não avisa** com pergunta ou pedido ao dono aberto, nem com pedido que ele dispensou no X, limite de uso ou loop em curso.
- **Não notifica o dono.** Se a mãe concluir que depende dele, chama `notify_owner`, que só marca a lista.

## Espera que ninguém acordava (25/12/2026)

Uma coordenadora ficou parada das 06:10 às 08:58, uma hora depois de a filha entregar, até o dono cobrar. Houve dois furos.

- **A entrega se perdeu atrás de um turno interno.** A filha deu a resposta final às 07:55:16. Às 07:55:24, antes dos 20 s do `SETTLE`,
  a vigia de build dela abriu outro turno, que acabou em `[coord-interno]`. O retorno só olhava a última fala e registrou
  `link_return_internal_turn`. Agora, com a última fala interna, `link_return::covered` volta até o aviso de tarefa ou de plugin que
  acordou a filha e devolve a resposta final de antes, se for do mesmo pedido e ainda não tiver voltado. De 22 a 25/12, 3 de 1.041
  respostas finais longas foram encobertas assim nesta máquina.
  - **Só conta o aviso que achou a filha parada.** O histórico também traz o aviso na hora em que ele entra na fila (`queued-…`), que cai
    entre a fala e a ferramenta da mesma mensagem: contado, 9 de 16 textos devolvidos numa simulação eram narração.
    Com a regra, a mesma simulação devolveu 5 respostas finais e nenhuma narração.
  - **Não volta** a fala que só conta andamento (basta uma frase com outra coisa para voltar), nem a de antes quando a filha contou
    falha depois dela, mesmo no meio de um turno, ou acabou um turno em pergunta: a mãe receberia algo que a filha já sabe que mudou.
    Em 453 turnos internos de filha, 9 traziam a falha só no meio.
- **A vigia só olhava quem escreve `[coord-interno]`.** Nesses dias o dono cobrou 16 vezes uma sessão parada há 15 min ou mais, e
  várias eram mães que tinham terminado com uma mensagem comum a ele ("quando passar, eu fecho", "faltam as da v4024 e da master").
  O texto não pega todas; por isso, na mãe com filha aberta basta estar tudo parado, sem pergunta ao dono.
- **Por que 30 min sem a marca.** Nas conversas do Claude de 22 a 25/12, sem nada rodando, houve 69 paradas de 5 min ou mais de mãe sem
  a marca, e em 56 o que ela esperava chegou sozinho. De 30 min ou mais foram 13, e 7 só acabaram porque o dono mexeu na sessão. O
  limite também fica dentro da 1 h do cache do modelo.
- **Passados os 30 min, a revisão aberta e a build de fora deixam de calar a vigia**: sem nada rodando, a notícia pode já ter saído. Com a
  marca foram 27 paradas assim, 9 delas acabadas só pelo dono.
- **O aviso ensina a espera certa:** deixar um comando em segundo plano que acabe junto com o que se espera. Quando esse comando acaba,
  a parada seguinte é outra, e a vigia pode avisar de novo, só depois de 30 min.
- **A mãe espera pelas netas também**: com qualquer descendente trabalhando, ou fora da lista, ela não é avisada. Arquivo de grupo
  ilegível conta como filha desconhecida, e por isso a leitura é a estrita (`link_strict`).
- **"Aguardo a aprovação", sem "sua", não conta como pedido ao dono**: nas conversas é quase sempre a do revisor do PR, justamente a
  espera que pode ter perdido a notícia.
- **Sessão sem filha ficou de fora**, medida: nesses dias, fora as filhas ligadas, só 3 paradas de 30 min falavam de build ou revisão, e
  em 1 o aviso serviria. Vigiá-las exigiria manter a lista ligada com o app fechado.

## A sessão chama o dono, e o Hangar sabe qual conversa está à vista (22/12/2026)

Coordenadora que pedia algo em texto comum, sem a tool de pergunta, parava por horas sem o dono notar: a marca da
lista só existia para opções em letras, e com o app aberto o push ficava retido enquanto o app só avisava com a janela
em segundo plano. Quem estava no app, em outra conversa, não recebia aviso nenhum.

- **`notify_owner` com `kind`.** `needs_you` abre um pedido em `~/.hangar/owner-asks.json`, que fica na linha
  (`owner_ask`) até o dono escrever na sessão ou responder a uma pergunta dela (permissão e menu não contam), ou ela mandar `done` ou `resolved`.
  Recado de filha não o fecha: era assim que a marca das letras sumia. Repetir o mesmo pedido com ele aberto só troca as respostas.
- **Qualquer mensagem do dono encerra o pedido, mesmo que não o responda**, como já era com as opções em letras. Quem mudou de
  assunto não quer a pergunta velha de volta: a descrição da tool manda a sessão não reabrir o que ele deixou para trás.
- **O Hangar não escreve na sessão para saber se ela precisa do dono.** A conferência automática fazia isso e
  [saiu no mesmo dia](superado.md#conferência-automática-da-sessão-parada-22122026).
  A única escrita automática por parada é o [aviso à mãe que ficou esperando](#mãe-à-espera-com-tudo-parado-23122026), que não
  pergunta pelo dono nem relê pedidos antigos.
- **O pedido não notifica.** `needs_you` e `done` só mexem na lista e na conversa: nada de push, aviso do sistema ou aviso no app.
  Nasceu notificando, e o dono mandou tirar no primeiro dia: a notificação ficava parada na tela e repetia o que a lista já mostrava.
  Opção de ligar e desligar foi feita e descartada por ele. O "Terminou" do fim do turno e, no celular, a pergunta com cartão seguem avisando
  pelas preferências; o desktop avisa a pergunta da conversa aberta e as opções em letras de qualquer sessão, como antes. Com pedido aberto, as letras
  não avisam: a parada sai só como "Terminou". A exceção é a tarefa
  agendada oculta, que ninguém vê na lista: ela avisa ao se revelar.
- **Conversa à vista** (`POST /api/presence/viewing`): cada aparelho conta a sua, ao mudar e a cada 30 s, e some com 75 s de
  silêncio. No nativo e na web exige janela em foco e uso nos últimos 10 min, porque janela aberta não prova que há
  alguém olhando; página ou chat por cima da conversa também a tira de vista. A sessão lê `owner_view` (`here`, `elsewhere`, `away`) no `who_am_i` e no retorno do `notify_owner`.
- **Em cima do campo aparece só a resposta sugerida, nunca o texto do pedido** (23/12/2026). Nativo e Expo desenham uma linha com a
  última de `replies` (até 120 caracteres, inteira, em quantas linhas precisar), o Enviar e o X; o campo segue livre. Ela sai sozinha,
  sem tocar no rascunho. No primeiro dia a caixa trazia o pedido inteiro, e ele repetia a mensagem que já estava na conversa. Por isso
  a tool manda escrever a pergunta também na resposta: sem sugestão, o dono só tem a marca e a conversa.
- **A sugestão só aparece com a sessão parada e sem opções em letras na última resposta:** os botões delas já respondem, e antes da
  resposta final não se sabe se ela trará opções. Quem decide é o servidor, que esvazia `replies` na linha (`owner_ask::fill_rows`),
  também quando há texto depois das opções. Ele guarda só a última de `replies` e descarta a que é só letra (`A`, `1A 2B`). O pedido
  continua na linha, para as letras seguirem sem avisar.
- **Pedido sem `replies` é aceito, e o retorno traz `hint` lembrando a resposta sugerida para o próximo** (23/12/2026). No primeiro dia nenhum pedido
  conferido nas conversas desta máquina trouxe `replies`: o `hangar-send --avisar` nem tinha como mandar, e a caixa saía sem os botões
  do desenho. Agora há `--reply`. Não é recusa porque há pergunta aberta, sem resposta curta, e o pedido recusado se perderia.
  A dica não manda repetir: o dono pode ter acabado de responder ou dispensar, e a repetição reabriria o pedido.
- **No desktop, dois Enter com a caixa vazia enviam a recomendada** (a última): o primeiro só a mostra no lugar do texto de exemplo.
  Um Enter só aprovaria sem querer: pedido que chegou no instante da tecla, cartão de permissão aberto, resposta contrária que ainda não
  saiu da lista. Ela não vira rascunho, que sobraria no campo depois de o pedido mudar e iria ao grupo com esse envio ligado. Digitar,
  apertar Esc, trocar de conversa ou chegar outro pedido recomeça a conta. Quem já mandou mensagem com o pedido aberto só o responde pelo Enviar da linha.
  A tecla presa não conta; no X11, que não marca a repetição, vale o soltar da tecla.
- **O X da sugestão dispensa o pedido** (`DELETE /api/sessions/{name}/notify-owner?at=<hora do pedido>`) e tira a marca em todos os aparelhos.
  Sem sugestão na tela não há X, e o pedido fecha com a próxima mensagem do dono. O `at` evita
  dispensar um pedido que o dono não viu: outro texto é outro pedido, com outra hora. As opções em letras da mesma resposta também deixam de marcar
  a sessão, senão a marca voltaria por baixo do pedido dispensado; a resposta seguinte volta a contar.
- **O texto do pedido vai até 1.500 caracteres**, e não 240: o modo noite o devolve à sessão, e o corte comia as opções.
- **`[painel: parada]` e `[coord-interno]` não aparecem na conversa** do nativo e do Expo ("Mostrar tudo na conversa" os mostra).
  O primeiro só existe em conversa gravada por versão anterior.
- **Só o dono fecha o pedido, também em sessão compartilhada.** A conversa gravada não diz quem escreveu, e a releitura na parada
  tomava a mensagem do convidado pela resposta do dono. O servidor anota em `owner-asks.json` o que o convidado escreve (texto pelas
  rotas, Enter no terminal, Tab no Codex e Alt+Enter no Pi e no omp, que põem a mensagem na fila, resposta de pergunta e plano do
  Codex) e o que o loop e a tarefa agendada mandam, e desconta isso das mensagens na parada. O formato da conversa e o da fila não
  mudam.
- **Limites:** resposta digitada direto no terminal só fecha o pedido na parada seguinte, quando a conversa é relida, e por até 24 h
  pode ser tomada pela do convidado: uma por tecla de envio dele que não virou mensagem (Enter num menu, Tab que completa no Codex)
  ou por anexo sem texto recusado, a que tem o mesmo texto de uma mensagem dele que não está na conversa atual (recusada, editada
  ou apagada na fila, de antes do `/clear`) e a que o Claude junta com a dele numa mensagem só. A mensagem do dono pelo app fecha na hora, também a do "Direto" (`/steer`), menos a enviada a várias sessões de uma vez, que
  segue a regra do terminal. Servidor anterior não recebe a conversa à vista.

## Modelo chamado na frase vira subagente (23/12/2026)

O dono viu no T3 Code o `@` de modelos e o subagente que aparece como linha na conversa, e pediu os dois. O desenho veio de um
mock aprovado por ele, com três correções ao que o T3 faz: a lista mostra o agente **e a conta**, porque ele tem mais de uma
conta do mesmo agente; o escolhido fica na frase com ícone e cor, nunca como `modelo:agente`; e o subagente não abre sozinho.

- **Filha com marca, não um tipo novo.** O subagente usa a ligação que já existe (resposta final ao pai, pergunta repassada,
  parar, fechar junto). A marca só tira a sessão da lista, então ela exige a ligação: sem pai não haveria linha que a abrisse.
- **O nome no texto é a referência.** O bloco `kind="model"` leva o agente, o modelo e a conta; a frase leva só o nome. Apagar o
  nome tira a referência, e a mesma escolha duas vezes é uma referência só. A segunda conta do mesmo modelo entra como
  "Opus 5.6 (Conta)", para as duas não se confundirem. O agente não recebe ordem de escolher conta: sem `account`, vale a
  regra de conta do servidor.
- **A lista responde da memória.** Ler o catálogo de cada conta passa por rede ou por um processo do agente; o campo não pode
  esperar isso a cada letra. O cliente pede uma vez, relê em 1 min e só espera quando alguma conta nunca foi lida.
- **Fora daqui:** motores do CLIProxy na lista de modelos, subagente em outra máquina e a lista de modelos na web.

## Recado de filha espera o dono responder (22/12/2026)

Caso do dono: a coordenadora perguntou com opções em letras e, menos de um minuto depois, entrou nela o aviso
"a resposta não voltou sozinha: respostas demais em 10 minutos" de uma filha. O aviso abriu um turno, a pergunta subiu na
conversa e a marca "Esperando você" sumiu enquanto ele respondia. Ele escolheu segurar tudo o que vem da filha até responder.

- **Quem segura é a máquina do pai, na entrada do `/input` e do envio por dentro** (`groups/child_hold.rs`). É ela que sabe se o
  pai espera o dono, e assim valem a filha de outra máquina e a de versão antiga. Para a filha o recado foi aceito: a resposta
  volta com `held: true`, sem nova tentativa e sem o descarte por idade de 2 h.
- **Fora da fila da sessão.** Fila com item apaga a marca da lista (`may_await`) e entrega assim que a sessão para, que é a hora
  da pergunta.
- **Entra na conversa, não na fila,** no Claude e no Codex: na fila esperaria o fim do turno que a resposta do dono abriu e cairia em cima
  da pergunta seguinte.
- **Só com a pergunta já aberta.** Recado que já estava na fila do pai quando ele perguntou ainda entra no fim do turno. Segurar
  também com o pai trabalhando prenderia recado por horas: com subagente em segundo plano a linha segue `working`, e a fila
  libera a entrega mesmo assim.
- **O pai só sabe do andamento da filha depois da resposta.** Aceito pelo dono. `child_status` continua lendo a filha na hora.
- **Entrega só com prova de que a espera acabou.** Leitura da conversa que falha também apaga a marca das letras: parada sem última
  resposta lida só vale como livre depois de 30 s.
- **Fim da mãe.** Fechada, fora da lista há 10 min ou com o nome dado a outra sessão, os recados saem e o diário diz. Caída com o
  Reabrir na lista, esperam. Mudou de máquina ou de nome, também fora do Hangar (a conversa é a mesma), seguem atrás dela.
- **Resposta digitada no terminal** com a mãe trabalhando é procurada na conversa a cada 10 s enquanto houver recado guardado; sem isso
  o pedido só se fecharia quando ela parasse.
- **O `/clear` não descarta.** O recado entra na conversa nova, como a resposta de filha que chega depois dele. Outra sessão com o
  nome se reconhece pela conversa e pela vida (`lifecycle_id`) diferentes ao mesmo tempo, no mesmo agente; o recado acompanha a
  identidade da mãe a cada volta, e o `/clear` seguido de reabrir não passa por outra sessão.
- **Mudar de máquina não leva o pedido do `notify_owner`**, e os recados seguem na hora para o destino. As opções em letras vão na
  conversa e continuam segurando lá.
- **Lista indisponível guarda.** Sem saber se a mãe espera, o recado fica, e a entrega confere quando a lista volta.
- **Convidado não libera.** Mensagem dele na sessão compartilhada não fecha o pedido, que é ao dono, e os recados seguem esperando a
  resposta ou o dispensar.
- Falha ao gravar entrega na hora e vai ao diário: atropelar a pergunta é menos grave do que perder o recado. Entrega sem
  confirmação não repete, porque entraria em dobro; recusa que não é de mãe ocupada sai depois de 30 tentativas, para não prender os seguintes.
  Cada nova tentativa leva outro id, porque a sessão devolve ao id repetido a recusa que gravou.

## Esconder filhas vale em todas as máquinas (23/12/2026)

Pedido do dono: a escolha feita num PC tem de valer para a sessão que roda em outro. Antes ela ficava no aparelho
(`row-layout.json` do nativo, preferência do Expo), e o servidor não sabia dela. O plugin pmedico precisa saber, na
máquina onde a sessão roda: com as filhas escondidas, a coordenadora leva a descrição da tarefa no nome; sem isso,
`<PM>-Coordenadora`.

- **Uma escolha para tudo.** A borda da aba no nativo e a lista do Expo seguem o mesmo valor. As outras melhorias da
  lista continuam por aparelho.
- **Vence a mais recente.** Cada escolha leva `stamp` (milissegundos) e `origin` (a máquina que gravou, para
  desempate). A feita aqui recebe um carimbo maior que o da atual e que o maior já visto pelo aparelho (`known`), mesmo
  com o relógio atrasado; a que chega de outra máquina só entra se for mais nova.
- **Entrega.** Quem grava ou recebe repassa às máquinas do próprio `peers.json`, na hora e a cada 60 s, também às que já
  a têm: a reinstalada perdeu o arquivo. A resposta traz a que vale lá, e a mais nova entra aqui, porque a outra máquina
  pode não alcançar esta. Sem ligação em nenhum dos dois sentidos, cada uma fica com a que tinha.
- **Um envio por vez no aparelho.** Ele manda a uma máquina que já mostrou ter a rota (a que manda o evento), a ativa
  antes, e só a última troca. Enquanto a resposta não volta, evento de servidor não mexe na tela.
- **O que cada aparelho já tinha.** Enquanto ninguém escolheu, o aparelho com a opção ligada a envia com `if_absent`,
  de carimbo 1: ela perde para qualquer escolha feita depois.
- **Nenhuma máquina com a rota:** a troca fica só no aparelho e sobe para a primeira que aparecer enquanto o app estiver
  aberto, se ninguém tiver escolhido depois dela. App fechado antes disso segue o que os servidores têm. Outra falha
  tenta a próxima máquina; falhando todas, a chave volta ao que os servidores têm e mostra o erro.
- **Arquivo ilegível é erro**, não "ninguém escolheu": gravar por cima apagaria a escolha.

## Hábitos aprendidos com o que se repete (24/12/2026)

O procedimento vem do ECC (`affaan-m/ECC`, licença MIT, © 2026 Affaan Mustafa), skill `continuous-learning-v2` lida no
commit `88e768f`: observar, juntar 20 linhas, analisar no máximo a cada 5 minutos, criar com 3 repetições, entregar com
confiança 0,7 e até seis por conversa. O código do Hangar é próprio. O que mudou de propósito, e por quê:

- **As mensagens do dono entram.** No ECC só os eventos de ferramenta gravam (`observe-runner.js` ignora os demais), embora
  a documentação dele fale em prompts: a correção "usa X" nunca chega à análise.
- **O corte é maior.** Nos seis dias de 18 a 23/12/2026 a máquina do dono teve cerca de 13 mil usos de ferramenta e 43
  milhões de caracteres por dia com o corte do ECC (5.000 por entrada e saída). Com 300 do comando e 200 do erro, o teto cai
  para cerca de 9 milhões. O que se perde: hábito que só aparece no conteúdo do código.
- **O modelo cita linhas em vez de dar a confiança.** No ECC é ele quem escreve a contagem e a nota no arquivo.
- **A confiança cai.** A queda por discordância e por semana sem uso está na documentação do ECC, mas não no código dele.
- **Vale com conversas distintas, não só com repetição.** A regra do ECC é só a contagem (o exemplo dele é "observado 8 vezes numa
  sessão"). Em 53 minutos de uso real, 3 dos 8 hábitos que valiam vinham de uma conversa só, um deles um script temporário
  repetido 12 vezes, e quase nenhum vinha do que a pessoa disse.
- **O gatilho vai junto na entrega.** O ECC manda só a ação, que sem a situação vale para qualquer hora.
- **Leitura do transcript, sem hook por ferramenta.** Serve aos outros agentes e não custa um processo a cada chamada.

Padrão: DeepSeek Flash pela OpenRouter, com provedor pelo menor preço e raciocínio desligado, e teto de US$ 5 por mês. O teto
só existe na OpenRouter: conta de assinatura não tem custo em dólar. Por isso "O mesmo de Quem anota" só vale com conta: na API
paga o gasto não chegaria ao teto.

## Hábitos só do que o dono pede (25/12/2026)

Substitui a contagem de repetições da seção acima. Depois de um dia de uso, 25 dos 26 hábitos que valiam eram comandos que o
agente já repetia sozinho (ler arquivo com `sed`, `python3 -I`), e nenhuma fala do dono tinha chegado a valer: ela precisava de
seis repetições. Pedir ao modelo, em texto, que ignorasse o jeito do agente não bastou; por isso o corte passou para o código.
O dono também não quer aprovar nada: se depender de clique, ele não usa.

Medido com as mensagens dele de três dias, no DeepSeek Flash, por um roteiro que repete a regra fora do servidor:

| Regra permanente decidida por | Valendo |
|---|---|
| resposta sim ou não do modelo | 78, com pedido de momento no meio ("não aumente o CPU") |
| palavras copiadas da mensagem, conferidas | 41, muitas repetidas |
| até oito palavras, e comparar com os conhecidos antes de criar | 18 |
| o mesmo, sem texto colado e sem aceitar a mensagem inteira como prova (a que ficou) | 23; uma fraca, tirada de um desabafo |

As rodadas variam entre si, porque o modelo não responde igual duas vezes: a diferença entre 18 e 23 não mede a última regra.

O peso do projeto na escolha caiu de 0,25 para 0,1, para a regra que vale em todo lugar não perder a vaga. O que se perde: o erro
que o agente resolve sempre do mesmo jeito não vira hábito se o dono não falar dele.

## Custo na linha da lista sem reabrir o índice (25/12/2026)

Com cerca de 4 sessões Claude trabalhando, a thread `lista-custo` gastou 10,4% e 7,3% de um núcleo e gravou 6,9 e 5,4 MB/s,
em duas janelas de 60 s (`/proc/<pid>/task/*/{stat,io}` da thread, diferença entre o começo e o fim). O `-wal` do índice
renasceu 724 vezes em 30 s. Eram duas causas:

- **A conta era pedida de novo a cada crescimento** do transcript ou de um subagente, e ela passa por todos os arquivos da
  sessão. Agora espera 15 s desde a última conta pronta, salvo quando ela ainda não deu valor. O transcript que para antes
  do prazo continua diferente da versão contada, e o tique de 1,5 s da lista pede a conta final na primeira volta depois dele.
- **Cada operação do índice abria e fechava uma conexão**, e fechar a última faz checkpoint e apaga o WAL. Num script Python
  que repete o ciclo sobre uma cópia do índice, manter a conexão levou de cerca de 545 para 40 KB gravados e de 10–12 para
  1 ms por arquivo. O `Index` guarda uma conexão entre operações; a operação simultânea abre a própria. Descartado: fechar
  sem checkpoint (`SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE`), porque cada abertura relê o WAL inteiro. Noutra rodada do mesmo ciclo
  (300 gravações sobre 60 transcripts recentes), abrir e fechar deu 455 KB e 19,7 ms por arquivo, sem checkpoint 972 KB e
  30,9 ms, e a conexão mantida 69 KB e 1,3 ms.

A conexão guardada só é usada se o arquivo do índice for o mesmo visto antes de ela abrir e o esquema for o desta versão. Senão
ela fecha, e a operação abre o arquivo que estiver no caminho, sem apagar nada: outro processo pode ter acabado de recriar o
índice. Com o arquivo trocado ou esvaziado, ela fecha sem checkpoint, para não gravar nele o WAL antigo. No Windows, a pasta
do índice não pode mais ser apagada com o servidor ligado.

**Medido com o código do `hangar-costs` em release**, sobre cópia do índice e de quatro transcripts reais (26 a 64 MB, 129
subagentes): 60 s simulados, com uma linha por segundo em cada um e a lista a cada 1,5 s. São três rodadas; a tabela traz a
mediana.

| Versão | Contas | CPU | Gravado |
|---|---:|---:|---:|
| Antes | 160 | 2.480 ms | 447,2 MB |
| Só a conexão mantida | 160 | 490 ms | 25,9 MB |
| Conexão mantida e espera de 15 s | 16 | 50 ms | 2,8 MB |

Os custos no começo e no fim saíram idênticos nas nove rodadas. A espera de 15 s entrou como intervalo do programa de medição,
não pela thread da lista. O ganho no servidor em uso não foi medido.

## Aviso que não pede ação não acorda a sessão (25/12/2026)

Medido nas conversas do Claude desta máquina de 22 a 24/12/2026: 2.727 turnos abertos por recado, 869 deles sem nenhuma
ferramenta. Um turno relê a conversa inteira, em média 268 mil tokens por pedido ao modelo.

| O que abriu o turno | Turnos | Sem ação |
|---|---|---|
| Retorno automático da filha (`[de: X] [filha]`) | 829 | 648 |
| Recado que a filha mandou (`[filha-recado]`) | 879 | 133 |
| Recado 1:1 comum (`[de: X]`) | 842 | 52 |
| `[painel: …]`, quase todo de um vigia de plugin | 163 | 32 |
| `[grupo: …]` | 0 | 0 |

- **O peso está no retorno da filha, não no grupo.** Dos 829, a regra reconhece 316 que não eram a resposta final: 124 repetiam o
  recado recém-mandado e 192 vinham com trabalho ainda rodando ("compilando", "aguardo os revisores"). 276 deles não geraram ação.
- **Dois sinais juntos para "ainda trabalha".** Só o texto erra em "aguardo o PUBLICAR", que é resposta final. Só o processo erra em
  servidor de desenvolvimento deixado de pé. Espera pela decisão da mãe, pergunta em qualquer frase ou "bloqueada" acorda sempre.
- **"Ainda trabalha" se lê frase por frase, com lista fechada do que termina sozinho.** Com qualquer "aguardo", "rodando" ou "quando
  o…", a regra segurava 469 e prenderia respostas finais como "aguardo sua confirmação", "o servidor de testes está rodando na porta
  3000" e "corrigi o texto que aparece quando a tarefa terminar". Por isso negação e servidor na frase a descartam, e "quando
  terminar" só vale com o que a própria filha fará depois. Falha contada na resposta acorda, mesmo com outro trabalho rodando; "0
  falharam" e "corrigi o erro" não são falha. A palavra "erro" ou "falha" sozinha também não: ela soltaria 59 respostas, quase
  todas descrição do trabalho ("o revisor de erros engolidos"). Vale "terminou com erro", "41 falhas" e "Falha na compilação". Resposta final presa por 15 min custa mais do que um turno à toa.
- **Repetido é o resultado, não qualquer recado recente.** "Comecei, vou testar" seguido do resultado em 90 s não é repetição: o
  recado tem de trazer resultado ("PRONTO", "publicado"), ou a resposta tem de dizer a quem já avisou ("mandei à coordenadora", não
  "enviei o commit"). Prazo de 2 min, e cai se alguém escreveu à filha no meio. A marca fica na memória da máquina da mãe; perdida
  no reinício, o retorno acorda. Recado que o `hangar-send` manda direto a uma filha de outra máquina não passa pelo servidor daqui
  e não a atualiza.
- **Aplicada aos três dias, a regra segura 316 turnos: 276 sem ação e 40 com.** Espera até o turno seguinte da mãe: mediana de
  1,2 min, 5,3 min em nove de cada dez. Nos 40 a mãe adiantou a conferência de trabalho ainda em curso; nenhum era pedido ou falha
  que só chegasse por ali. No pior caso útil ela liberaria outra sessão 6,5 min depois.
- **O ganho é em turnos, mais do que em tokens.** Turno sem ação é um pedido só ao modelo: os 316 leram 113 milhões de tokens,
  1,1% do período.
- **Resposta final sem ação continua acordando**, por decisão do dono: são 372 dos 648, como "o MR está em revisão", que espera algo
  de fora do computador e não deixa processo para conferir, e o que a regra não reconhece com certeza.
- **15 min:** nesses dados o prazo abriria 2 turnos; com 10 min seriam 6, e com 30, 1. Quem espera um marco não pode ficar mais do
  que isso parado, e quem sabe que o outro espera manda 1:1 sem `notice`.
- **O turno só dos avisos não é pedido de ninguém** para o retorno da filha: ele sai da conta, e vale a resposta de antes, que volta
  se ainda não tinha voltado. Com ferramenta, pergunta ou falha nele, ou se do pedido só tinha voltado que a filha ainda trabalhava
  (`returned_partial` em `link-returns.json`), a fala vai ao pai: é o resultado do pedido. O erro de API nele também vai, depois que a
  resposta do pedido voltou: antes, ela se perderia atrás do erro.
- **`[painel: …]` não entrou.** Os avisos do app pedem ação ou são protocolo de grupo, e os do vigia tiveram ação em 80%.
- **O aviso vai depois da mensagem, não antes.** O começo do texto diz de quem ela é, e disso dependem o envelope entre sessões, a
  origem do dono e a conferência da coordenadora.
- **O bloco não aparece na tela**, porque o aviso já apareceu quando chegou. Sai de qualquer ponto do texto: a fila junta mensagens
  num lote, e a regra do modo noite entra depois dele. O recibo da fila aceita o texto sem o bloco, que é o que o transcript do
  Codex dá. Só o servidor o põe: um bloco que já venha no texto, citado ou forjado para esconder algo do dono, perde as marcas e
  aparece inteiro.
- **O aviso na conversa não encerra pergunta nem começa turno.** Ele é `user_msg` de id `local-notice-`, e a lista, o plano à espera,
  as letras clicáveis e a hora do turno passam por cima dele: a sessão segue esperando o dono. A pergunta "esta mensagem chegou ao
  agente?" tem uma resposta só, `ChatEvent::reached_agent` no Rust (servidor e desktop) e `reachedAgent` no core (web e celular), e
  vale também para a da fila e a que um hook barrou.
- **Turno aberto se confere no ator, não na linha da lista**: com subagente em segundo plano ela diz `working` sem turno nenhum, e o
  aviso abriria um.
- **Aviso esperando não produz a lista de sessões.** Sem app aberto ninguém a mantém viva, e refazê-la a cada volta por um aviso sem
  entrega devida custaria mais do que o turno poupado.
- **Sessão fechada:** o aviso espera sete dias pela reabertura da mesma conversa e vai ao agente na primeira mensagem. A linha que o
  dono viu na chegada não volta à tela, como as outras notas da fila. O prazo recomeça na reabertura. Os outros recados guardados
  continuam caindo. Outra sessão que nasça com o mesmo nome não os leva: a identidade se confere no envio.
- **Marco de grupo só espera quando se reconhece como marco.** Cada trecho dele tem de contar algo feito ("mesclei", "build verde"), sem
  palavra de pedido, espera ou erro: "revise o arquivo X e me devolva" não tem "?" e é pedido. Nos três dias não houve `[grupo: …]`
  para medir, então na dúvida ele entra na hora.
- **Aviso entregue que não saiu do arquivo não volta.** Se a retirada não grava, ele fica fora de toda mensagem e só ela se repete, a
  cada volta, até o disco voltar. Reiniciar o servidor antes disso o entrega de novo.
- **Limites:** apagada da fila a mensagem que levava avisos, o agente não os lê; eles seguem na conversa. No Pi, omp, Kimi,
  Antigravity e OpenCode não há entrega no meio do turno, só com a próxima mensagem ou no prazo. A transferência de conversa para
  outro agente leva o texto das mensagens sem o bloco. Par externo recebe o `send` com `notice` como recado comum. Turno só com
  texto pode acabar antes de ler o aviso entregue no meio, e ele abre outro, como já era. Voltar a uma versão anterior com avisos de
  conversa fechada guardados os descarta.

## Tarefa agendada que roda quando chega um webhook (26/12/2026)

Pedido do dono: o CI da `main` quebrou, um agente investiga e abre o PR do conserto, sem mesclar. Ele escolheu a versão que guarda
o aviso com o PC desligado.

- **O aviso passa pelo serviço do Hangar Connect, não pela ponte de porta local.** Na ponte, o TLS termina no PC: com ele desligado,
  ninguém recebe. A tarefa usa um endereço do próprio serviço, sempre pela mesma rota, com o PC ligado ou não. As pontes continuam
  como estavam.
- **O serviço guarda sem poder ler.** O corpo é cifrado na chegada com a chave pública da máquina (X25519, HKDF-SHA256 e
  ChaCha20-Poly1305) e sai por confirmação ou em 24 h. O token vai ao serviço só como SHA-256. O vetor
  `crates/hangar-connect/fixtures/hook-sealed-vector.json` é o mesmo nos dois repositórios.
- **Uma semente no chaveiro, nunca trocada calada.** Ela deriva a chave que abre os avisos e a que cifra o segredo no SQLite. Sumiu com
  endereço gravado: erro na tela e "Trocar endereço e segredo". Chaveiro trancado não lista nem confirma: os avisos esperam no serviço.
- **Espera longa, sem conexão aberta permanente.** `GET ?wait=25`, só com o Connect ligado, a automação ligada e ao menos um endereço. O
  acerto dos endereços (criar o que falta, apagar o que sobra) sai da tabela de endereços, não do corpo da tarefa: tarefa ilegível
  conserva o dela, e leitura que falha não apaga nada.
- **Grava, depois confirma.** Assinatura, tarefa ligada, condições, repetição, junção e fila, nesta ordem, numa transação. O mesmo
  aviso entregue duas vezes é reconhecido pelo SHA-256 do texto cifrado, porque o id do serviço pode voltar se o banco dele for
  restaurado. A chave do remetente só é lembrada quando o aviso é aceito e é solta se a execução falhar de vez: o "Redeliver" do
  GitHub recupera o aviso ignorado ou que falhou.
- **A fila é a tabela de avisos.** Uma execução por vez, até 10 por hora e 100 esperando; as tentativas (1, 5 e 15 min) são do aviso.
  `next_run_at` é recalculado dela em toda mudança, então não existe segunda conta para divergir.
- **O texto de fora entra marcado.** Substituição em passada única, etiqueta com nome sorteado por execução, linha final dizendo que é
  dado não confiável, e quebra do que ligaria comando, menção ou modo no agente. 32 KiB por valor e 96 KiB no pedido, com o corte
  dito. Os hábitos da memória ignoram pedido com essa linha. É redução de risco, não barreira: a permissão da tarefa continua
  decidindo o que o agente pode fazer.
- **Agente cadastra sem ver o segredo.** `POST …/webhook/github` troca as credenciais e passa o segredo ao `gh` por stdin; a resposta traz só o
  repositório e o id. Antes de trocar, confere se a conta do `gh` administra o repositório. A segunda vez atualiza o mesmo webhook.
- **Credencial não fica gravada nem vai para a conversa.** Condição pode comparar um cabeçalho ou campo de credencial, como o token do
  GitLab, mas ele sai do aviso antes da gravação, também da query. Pedido de agente recebe `•••` no valor da condição, e o servidor
  recusa gravar essa máscara. O conteúdo do último aviso aceito fica 7 dias.
- **App antigo não quebra.** O do celular não abre a lista com um `kind` desconhecido: sem `?webhooks=1`, a tarefa sai em `unreadable`.
- **Limite conhecido.** Com o serviço fora do ar, o remetente não entrega, e o GitHub não reenvia sozinho.
