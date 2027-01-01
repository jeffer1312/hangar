# Superado — mecanismos que não existem mais

Estes trechos descrevem como algo **funcionava antes**. Ficam registrados porque a
medição continua valendo como história, mas não descrevem o código de hoje: cada um
aponta a decisão que o substituiu. Não leia daqui para decidir implementação.

## Suporte a versões antigas do Hangar (até 26/12/2026)

O dono escolheu apagar só o que nenhuma máquina dele usa. A mais antiga estava na 0.1.0.14635 (as outras, da 0.1.0.15279 à
0.1.0.16956), e a primeira versão com etiqueta que já dispensava cada item é a 0.1.0.14102. O número entre parênteses é a
contagem de commits em que a dependência acabou.

- **Barra de status do Claude em Node** (12885): [a barra em Node saiu](harnesses.md#a-barra-de-status-em-node-saiu-26122026).
- **Volta única das sessões sem spec** (7243): depois de um reinício, o servidor lia o `claude-sessions.tsv` do script do
  tmux-resurrect e reabria pelo Arquivo as sessões abertas antes de 16/10/2026. Quem pular de uma versão anterior as reabre à mão.
- **Padrões da abertura guardados no desktop** (7705): o app lia `harness-defaults.json` e o mandava ao servidor. O nome do arquivo
  continua em `appearance.rs`, onde só diz que a instalação é antiga.
- **Fila gravada antes de 10/10/2026** (5940): ao abrir, confirmava o `/btw` que tinha ficado preso. A confirmação na hora continua.
- **Manifesto v1 da ponte e registro sem versão do `/rewind`, no Pi** (2132): formatos usados de 04 a 06/09/2026.
- **Lista de novidades guardada pelo app do PC** (9989): `novidades-pendentes.json`.
- **Par de fora só em `pair_external`** (6177): o desktop lê a lista `pair_externals`. O servidor ainda manda os dois, porque o
  celular lê o antigo.
- **Oito frases de diagnóstico no celular:** o servidor não manda esses códigos à tela desde 20/10/2026. As mensagens ficam, usadas
  pelo desktop.
- **Codex aberto pelo lançador em Python** (10823): a lista não reconhece mais o `python … hangar-codex-tui`; num terminal desses
  ainda aberto, quem identifica a sessão é o processo `codex` filho.

## O segundo "sim" da voz ao vivo (até 31/12/2026)

(→ [voz do Google, Assistente e fim do "sim"](harnesses.md#voz-ao-vivo-voz-do-google-assistente-e-fim-do-sim-31122026).)
Fechar e interromper sessão, atalho com `confirm` ou do repositório, clique arriscado, escrita em integração e `finish_plan` pediam
o sim falado em dois turnos. No `hangar_api`, pediam DELETE e o POST/PUT/PATCH cuja rota acabava em `close`, `kill`, `delete`, `remove`,
`discard`, `reset`, `stop`, `interrupt`, `push`, `restart`, `reiniciar`, `revert` ou `logout` (`ConfirmGate` sobre máquina, método, rota e
corpo). O sim valia só com a fala separada do turno e as finais ouvidas até 15 s depois da delegação. O parâmetro `confirmed` saiu das
ferramentas. Saiu porque o dono decidiu que o pedido falado já autoriza.

## Conferência automática da sessão parada (22/12/2026)

(Entrou no #1145 e saiu no mesmo dia → [a sessão chama o dono](plataforma.md#a-sessão-chama-o-dono-e-o-hangar-sabe-qual-conversa-está-à-vista-22122026).)
Com a "Nova coordenação" do Beta ligada, o Hangar suspeitava de uma parada (texto que termina perguntando, ou o Jev com `p >= 0,5`),
segurava o "Terminou" e, 2 min depois, mandava `[painel: parada] …` à sessão, que respondia chamando `notify_owner` ou com `[coord-interno] conferido`.

O dono mandou tirar por três motivos: enchia a conversa de mensagens internas; dava um turno novo a sessão que ele deixou parada
de propósito, o que renovava a hora do cache dela; e pedia para procurar "pedidos seus de antes", o que reabriu uma escolha
que ele já tinha deixado para trás ao mandar outra mensagem.

**Medição, em conversas reais que ficaram fora do repositório.** Suspeita, em 215 respostas separadas do ajuste: 19 de 20 pedidos
achados e 3 alarmes falsos em 195, contra 2 de 20 pelas letras. Pergunta à sessão, em 114 casos escolhidos por serem difíceis:
64 de 65 pedidos e 5 alarmes falsos em 49, contra 63 de 65 e 14 em 49 só com o Jev.

## Bloco de pensamento separado na conversa do nativo (26/12/2026)

(Até o agrupamento por turno, 04/12/2026.) O pensamento tinha linha própria (`Item::Thinking`), e a opção "O que entra no
pensamento" (`thinking_tools`: nada, buscas ou tudo) dizia quais chamadas iam dentro dela. Desde o agrupamento, a conversa, a
prévia da aba e o subagente montavam sempre com ele ligado, e o bloco nunca aparecia: saíram o item, os dois desenhos dele e o
interruptor interno. Hoje o pensamento é uma parte do `Item::Group` do turno, em todo visual.

O campo `thinking_tools` continua no arquivo de aparência e na telemetria, sem efeito.

## `StateMonitor` e `PreviewBroker` de Claude com terminal com o Rust de pé

(Até a Task 5 da parte 4 da migração para Rust, 06/10/2026 → [estado ao vivo no `Monitor` do
Rust](plataforma.md#estado-ao-vivo-de-claude-com-terminal-no-monitor-do-rust).) Com o
`hangar-server` de pé, o `state` de Claude com terminal saía do `StateMonitor` do Python: o hub
assinava o `side-events`, o `merged_events(side=True)` rodava o monitor (captura alugada ao pool do
Rust por HTTP privado a 0,75 s) e o `PreviewBroker` (0,15 s trabalhando), seguia o transcript só para
suprimir a prévia já gravada, emitia `suggest` e `ask_question` no tique do estado e disparava o
`drain` na primeira borda entregável de cada conexão. Convidado (8766) e dono pelo Connect (8768)
subiam outro `merged_events` com o mesmo monitor compartilhado pelo `Difusor`. Hoje isso só roda no
modo `python`, e a ponte do observador que ele alugava (`terminal_observer` →
`/__hangar_server/terminal`) ficou sem consumidor: no modo `python` ela está desligada.

## Descoberta e lista do dono produzidas pelo Python com o Rust de pé

(Até a lista-estado, Tasks 13–17, 05/10/2026 → [lista do dono no
hangar-server](plataforma.md#lista-do-dono-no-hangar-server).) Com o `hangar-server` de pé, o
`_ListRefresher` do `sse.py` descobria as sessões e montava a lista a cada 1,5 s, e o
`registry.resolve_tracked` resolvia o transcript de cada uma no Python. Hoje a descoberta, a
resolução e a lista do dono são do `ListHub`; o `resolve_tracked` pergunta à ponte
(`list_bridge.resolve`), o `_ListRefresher` que sobra (lista do convidado) lê o retrato do Rust, e
a produção Python só roda no modo `python` (contador `PYTHON_DISCOVERY`).

## Passagem de sessão e de pedido entre Python e Rust com o Rust vivo

(Partes 2B–2D, PR #30 e 2C da migração para Rust, até 04/10/2026 → dono único,
`docs/migracao-rust/dono-unico/`.) Com o `hangar-server` de pé, uma sessão ou um pedido ainda
podiam trocar de dono no meio da vida:

- **Readoção a cada boot.** O lifespan registrava toda sessão sem terminal no Python e religava o
  cliente Python em todo cano vivo (`religou`); quando o Rust subia, `adopt_registered` adotava
  cada uma (`desligou`). A cada queda 1 ou 2 do Rust, `deactivate_runtime` fazia `recover` de todas
  para o Python e o Rust novo as adotava de volta.
- **Adoção com `quiesce`/`carry`.** O `adopt` passava a sessão por `PreparingRust`: `_peek` no cano,
  `LegacyBridge.quiesce` desligava o cliente Python, cancelava o drain, devolvia a reivindicação da
  fila (`drain_claims`, `runtime.unclaim_*`, `runtime.write_uncertain`) e montava o `carry` (modelo,
  esforço, comandos, uso) que o Rust aplicava por cima. Leitura e escrita da passagem tinham ramos
  próprios (`assert_legacy` `finishing`/`continuing`, `finish_wire(settling=...)`, `_SYNC` e
  `route_queue` lendo a vista Python, `owner_state_stream` esperando o novo dono com o diário
  `runtime.state_owner_stuck`).
- **Administração por `detach` → Python → `adopt`.** Renomear, parar, recarregar, trocar modo ou
  conta, transferir e o `run_admin` do terminal (`/model`, `/effort`, `/btw`, modo) devolviam a
  sessão ao Python, religavam o cliente dele e a adotavam de novo no fim; a parada do backend fazia
  `detach` + `quiesce` de toda sessão.
- **"Três tentativas + uma" e "só aquela sessão vai para o Python".** Uma operação recusada pelo
  Rust era repetida até 4 vezes com pausa de 2 s; esgotadas, `_hand_to_python` marcava a sessão
  `rust_refused` (diário `runtime.parte_para_python`) e ela ficava no Python até reiniciar. A
  entrega incerta do terminal também a passava.
- **Repasse das rotas públicas por falha.** O `Fallback` do Rust (`FALLBACK_AFTER = 4`) mandava
  histórico, eventos e Git/arquivos de uma sessão ao Python depois de 4 falhas, até reiniciar; o
  repasse levava o cabeçalho `x-hangar-workspace-fallback`, e a ponte Python de Git/arquivos rodava o
  próprio corpo quando o Rust devolvia vaga cheia, contexto quebrado ou indisponível
  (`workspace.reserva_python`).
- **Observação do terminal com reserva Python por erro.** Captura do Rust que falhava caía no
  `tmux capture-pane` do Python, com um disjuntor por sessão (3 falhas, pausa de 1 a 30 s).

O código de passagem foi a origem da maioria dos defeitos de 04/10 (primeira mensagem sumindo,
"sessão em transferência", entrega marcada sem chegar, reserva circular de Git). Hoje o dono é
decidido por processo, plataforma, provedor ou tipo de pedido, nunca por uma falha: com o Rust de pé,
falha vira erro com código e motivo, a sessão sem terminal nasce e reabre direto nele, a
administração fecha e reabre no Rust, o terminal empresta o teclado ao Python por uma operação, e o
Python só atende o que migrou quando é dono da porta inteira. Regras em
[plataforma.md](plataforma.md#hangar-server-a-porta-pública-em-rust-o-python-atrás) e o desenho em
`docs/migracao-rust/dono-unico/desenho.md`.

## `termsock` como dono do PTY com o Rust de pé

(Até a parte 4, Task 9, 06/10/2026 → `plataforma.md`, "Porteiro do terminal".) Com o
`hangar-server` de pé, o `termsock` abria o PTY do convidado e do dono pelo Connect no Python
(`_motor_posix`), enquanto o dono na 8765 já tinha o PTY no Rust: dois donos do "um painel por
sessão" (`termsock._ativos` e o `Terms` do Rust), e o 409 e o `terminal_panel` do `/api/config`
só enxergavam o do Python. Os motores do Python ficaram só para o modo `python`.

## Aviso de reinício do atualizador às sessões

(`atualizar._avisar_sessoes`, 25/08/2026 → removido em 24/09/2026). Antes de reiniciar, o botão
Atualizar rodava `hangar-send --group "[hangar] o backend vai reiniciar…"` para "as sessões vivas".
O atualizador não é uma sessão: o `hangar-send` caía na sessão do cliente tmux anexado. Com ela
fora de grupo o log mostrava `404 erro_sessao_sem_grupo`; com ela num grupo, o aviso ia só para
aquele grupo, assinado como se ela tivesse mandado. Nunca chegou a todas as sessões. As sessões
seguem vivas pelo reinício e o app reconecta sozinho, então o aviso saiu em vez de virar um
broadcast que custaria uma resposta de cada sessão por atualização.

## Login do ChatGPT (Codex) é UM login pra três CLIs, e quem faz é o app

(`app/oauth_codex.py` +
  a linha "Conta do ChatGPT (Codex)" do `NovaCredencialSheet` + `app/harness_saude.py`, 04/09/2026).
  Codex CLI, Pi e omp usam o MESMO OAuth — `client_id app_EMoamEEZ73f0CkXaXp7hrann`, mesmo
  `auth.openai.com/oauth/token`, mesmo fluxo de código de dispositivo — e cada um guarda o resultado
  no formato dele: `~/.codex/auth.json` (`tokens.{id_token,access_token,refresh_token,account_id}`),
  `~/.pi/agent/auth.json` (`openai-codex: {type:"oauth", access, refresh, expires em ms, accountId}`)
  e a tabela `auth_credentials` do `~/.omp/agent/agent.db` (`provider`, `credential_type='oauth'`,
  `data` = a credencial do Pi sem o `type`, `identity_key` = accountId; conferido com
  `omp token openai-codex` devolvendo JWT). O app roda o fluxo de dispositivo sozinho (stdlib), guarda
  em `~/.hangar/auth/openai-codex.json` (0600) e escreve nos três — **só onde não há login**; login
  existente é da pessoa. Três medições que decidem o desenho:
  - **Rotação do refresh não invalida a cópia.** Renovando pelo refresh do Codex por fora, a resposta
    trouxe refresh NOVO, o antigo continuou renovando e o Codex seguiu autenticando com o store
    intocado (o 400 seguinte foi de modelo, não de auth). Por isso cada CLI renova sozinho, sem
    renovador central; o custo de um dia isso mudar é a linha "Login" do painel ficar vermelha.
  - **A Cloudflare do `auth.openai.com` devolve 530 (`cf_route_error`) pro User-Agent padrão do
    urllib.** Qualquer outro UA passa; `_http` manda `hangar/1.0`.
  - **`earliest_refresh_at` na resposta do token**: o servidor diz quando o próximo refresh é aceito
    (~9 dias, com o access valendo 10). Não é erro, é o ritmo dele.
  O `codex login` (0.153.1) não tem `--device-auth` visível no `--help`; o app não depende dele.

## Proibição de instalar o Windows como administrador

Em 10/09/2026, o instalador passou a recusar execução elevada: tarefas criadas com dono
Administradores impediam que a atualização comum usasse `Register-ScheduledTask -Force`.
Em 12/09/2026, a proibição foi substituída por níveis coerentes: uma instalação elevada
registra tarefas interativas `Highest` e atalhos elevados; a atualização herda o backend.
O problema medido era misturar permissões, não uma incapacidade do psmux elevado de colar.
Regra atual em [instalacao.md](instalacao.md#instalação-windows-mantém-o-nível-de-permissão).

## Lançador Windows sem acompanhamento e vigia baseada só em porta

O `.vbs` usava `Run(..., 0, False)`: a tarefa terminava enquanto o Python continuava vivo.
A vigia consultava porta TCP e idade dos processos; após dez minutos sem porta, iniciava
outra instância sem encerrar a anterior. Em 12/09/2026, esse fluxo foi substituído por tarefa
que aguarda o filho, recuperação nativa e vigia HTTP com parada seletiva. Evidência e limites
da validação em [instalacao.md](instalacao.md#a-tarefa-windows-acompanha-o-processo-até-ele-terminar).

## O jev-gateway como caminho da conversa

Entre 19 e 20/09/2026 o Hangar sabia pôr uma sessão atrás do `jev-gateway` (projeto externo,
checkout em `~/.local/share/jev-gateway`): `ANTHROPIC_BASE_URL` no Claude, `model_provider` por
`-c` no Codex sem terminal, campo `jev_gateway` na criação, `--jev-gateway` no `hangar-send`,
caixa na folha e padrão por servidor. O gateway perguntava ao Jev qual tool o turno pedia e, com
confiança, forçava `tool_choice` (Codex) ou sugeria (`hint`, no Claude, porque raciocínio ligado e
cache impedem forçar).

Saiu em 20/09/2026 por decisão do Jefferson, e o motivo é de desenho, não de medição: para
escolher UMA tool, a conversa inteira do turno passava por um terceiro. Preço desproporcional ao
que se ganhava — e o que se ganhava, medido, era pouco ou negativo:

- **Codex** (0.154.0, `gpt-5.6-sol` high, criação de tela, uma execução por lado): saída +0,9%,
  entrada −11,8%, tempo +8%. As tools vêm embrulhadas numa `exec` de JavaScript, então o gateway
  via 3 tools de topo e a escolha real acontecia dentro do script, fora do alcance dele.
- **Claude** (Claude Code 2.1, `claude-fable-5-1` high, depuração com 7 bugs plantados e 16 testes,
  uma execução por lado, tokens somados do `usage` por `message.id`): 17 pedidos ao modelo contra
  9, entrada 1.082.854 contra 630.157 (**+72%**), saída 3.671 contra 3.158 (+16%), 2min53 contra
  55s. Os dois lados fecharam 16/16. Uma execução por lado não separa isso de variação entre
  rodadas — era por isso que a opção nascia desligada.

Duas coisas que a remoção também leva embora: a sonda de porta antes de subir a sessão (provedor
apontando para porta fechada é sessão que nasce e nunca fala com o modelo) e a degradação calada
no relançamento, que trocava o regime de custo sem nada na tela dizer em qual regime a sessão
estava. Ficou por conferir, e agora não será: `thread/resume` de uma thread criada com o gateway
numa subida sem ele.

O `jev` da sessão CONTINUA — é outra coisa: só põe a chave da TypeSafe no ambiente, para o
`hangar-preview objetivo` navegar sozinho. Regra atual em
[harnesses.md](harnesses.md#regras-vigentes).

## Function hooks fora do Hangar

Em 14/09/2026 os function hooks do Claude Code foram medidos e deixados de fora: a API é de
acesso antecipado e muda sem aviso, e o interruptor `claude_function_hooks` só punha a variável
no ambiente para o plugin de quem usa o Hangar. Em 18/09/2026 o Hangar passou a carregar um
plugin próprio (`plugins/hangar`) atrás do mesmo interruptor, como caminho opcional por cima do
tmux: o risco da API virou fallback por ausência, não motivo para não usar. Regra atual e
medições em [harnesses.md](harnesses.md#function-hooks-o-plugin-pluginshangar-é-um-plus-por-cima-do-tmux-18092026).

## Codex sem terminal no Python (decisão 2 do dono único)

(Até a parte 5B da migração para Rust → [Codex sem terminal: o cano é do
Rust](harnesses.md#regras-vigentes), `docs/migracao-rust/parte5-codex/spec.md`.) A decisão 2 de
`dono-unico/desenho.md` deixava o Codex sem terminal no Python, como provedor não migrado, até
haver prova real do Codex no Rust: o dono era fixo pelo provedor, o `matar_orfaos` do Python
varria os canos e o `-32601` valia para todo pedido do servidor sem tela. Hoje o Rust sobe, religa
e mata o cano, responde os pedidos (o `-32601` ficou só para os sem tela) e atende as rotas só do Codex; o Python faz isso apenas no modo
`python` (Rust ausente). Codex com terminal continua no Python até a 5C.

## Voz Codex no web, por sessão

(10/09/2026 até 10/10/2026 → [voz ao vivo no
hangar-server](harnesses.md#voz-ao-vivo-no-hangar-server-10102026).) `codex_voice.py`,
`codex_voice_broker.py`, `CodexVoice.svelte` e `lib/codexVoice.ts`: o botão **Voz · Beta** no
compositor de uma sessão Codex usava a conta e o `app-server` daquela sessão, com uma chamada por
sessão. O WebSocket do Hangar só levava sinalização e a posse da chamada (heartbeat com prazo). A
conversa rodava numa thread efêmera organizadora; a thread de trabalho só recebia o pedido
consolidado depois de confirmação noutra interação (rascunho imutável, revisão mudava o ID,
repetição não reenviava, entrega pela fila durável). Shell, apps, hooks e MCPs ficavam desligados
no organizador; modelo da sessão, esforço baixo. A voz escolhida ficava em `cp_codex_voice`, por
navegador.

Medições que continuam valendo como história: no CLI 0.154.0, WebRTC com `version: "v3"` negociou
com login ChatGPT Pro, o transporte WebSocket do Codex exigiu API key e o WebRTC padrão foi
recusado por versão do protocolo; `HandoffRequested` encaminhava a transcrição da última fala antes
de avisar o cliente; só trocar o prompt não resolveu o envio de fragmentos; `appendText` sozinho
adicionava contexto, mas não falava (o organizador passou a usar `appendSpeech`). Verificado com
faixa silenciosa no navegador: ICE/DTLS conectados, silenciar desabilitava a track, desmontar
encerrava track e peer; dois turnos de organização com entrada silenciosa devolveram "A sessão
respondeu: pinguim azul". Saiu porque a voz passou a ser uma só por servidor, seguindo a tela em
vez de presa a uma sessão Codex.

## Porta do convidado no Python

(28/09/2026 até 12/10/2026 → [compartilhar sessão](plataforma.md#compartilhar-sessão-a-porta-do-convidado-é-a-única-na-internet).)
O Python abria a 8766 num segundo `uvicorn.Server` (`main._guest_socket`) e servia o convidado
pelo mesmo app FastAPI: o `ShareGate` (`share_gate.py`) reconhecia o convidado pela porta local,
lia a chave em `shares.json` (`share_store.py`), aplicava as listas de rotas e o vigia de 5 s que
fechava streams com 4410. `share_api.py` tinha as rotas do dono e a varredura, `share_guest_api.py`
a página e o resgate, `share_tunnel.py` o Funnel, e `external_pairs.py`/`external_pair_api.py` o
par externo. Com o Rust na frente, o pedido do convidado ia do Rust ao Python e, para o que o Rust
atende, voltava ao Rust. Saiu quando o `hangar-server` passou a ser dono da porta e dos arquivos
(`crates/hangar-server/src/share/`); os testes do Python foram portados para o Rust antes de
apagar. Ficaram no Python `share_life.py` (vida da sessão para `guest_users`, transferência e
`registry`) e, em `guest_user_gate.py`, as listas de rotas do convidado com login próprio.

## Drenagem do terminal no meio do turno e chip "mandar agora" do Claude

(PR #137, 09/10/2026, até 14/10/2026 → [Claude com terminal segura a fila no
turno](harnesses.md#claude-com-terminal-segura-a-fila-no-turno-14102026).) A drenagem da fila do
Claude com terminal não esperava o `idle`: como a entrada direta, só pedia composer legível e
nenhuma pergunta aberta, e a mensagem mandada durante o turno era digitada e ficava na fila
interna do Claude Code, fora do alcance do app. Para furar essa fila, o chip
"N na fila · mandar agora" (o mesmo do Kimi) era oferecido também ao Claude com terminal no
nativo, no PWA e no app, e apertava `ctrl+x ctrl+s`, levando a fila interna inteira. Hoje a
mensagem espera no Hangar, no painel "Na fila", e o chip ficou só para o Kimi.

## Par entre máquinas só 1:1

(Até 20/10/2026 → [grupo entre máquinas](plataforma.md#grupo-entre-máquinas-do-dono-uma-dona-um-gid-e-fila-em-disco-20102026).)
`--pair servidor::sessao` criava um par de duas sessões: o backend local chamava o
`/pair-remote` da outra máquina (`legacy::pair_cross` no Rust, antes o Python) e cada lado gravava
o outro como `servidor::sessao` no próprio sidecar, sem `gid` comum nem contrato compartilhado.
Juntar um terceiro ou um grupo local ao par era recusado, `--group` só alcançava sessões desta
máquina e o `hangar-send --help`
dizia "--group cross-server ainda não existe". O receptor `/pair-remote`/`/unpair-remote` ficou só
para máquina ainda na versão antiga, e o par antigo vivo vira grupo sozinho.

## Escritas de grupo no Python ao lado do Rust

(08/10/2026 até 20/10/2026 → [grupos: o Rust grava](plataforma.md#grupos-o-rust-grava).)
O `pair.py` ainda tinha as escritas (`PairLink.set/clear`, `_merge_contract`,
`_arquivar_contratos`), que recusavam com `GroupsOwnedByRust` no modo `rust`/`pending` e voltavam
a valer no modo `python`; o texto do protocolo morava em `pair_texto.py` e o hook do
`SessionStart` era o `hooks/pair_hook.py`, que lia o sidecar e montava o texto em Python. Saíram
quando o texto passou a `groups/text.rs` e o hook ao `hangar-server pair-context`; no modo
`python` operação de grupo responde 503 `groups_need_rust_server`.

## Long-poll do plugin e o estado dele no Python

(Até 29/10/2026 → [plugin do Claude no Rust](plataforma.md#perguntas-permissões-e-ciclo-de-vida-no-rust-fronteira-com-o-python).)
O `plugin_bridge.py` atendia `/api/plugin/{whoami,pull,suggest,ask,ask-fim,filled,submitted,state,rate}`
e guardava em memória o long-poll (`_waiters`, `_donos`), o estado anunciado (`_estados`), a
pergunta segurada (`_perguntas`), a sugestão e as publicações do terminal. Dele saíam a entrega
`fill`/`user` sem tecla no `drain` e no `/input`, a resposta de pergunta e permissão sem tecla no
`/answer` e no `/select`, a âncora de estado do `StateMonitor` e o `stop_waits` no sinal de parada.
O diário excluía o sucesso de `POST /api/plugin/pull` (fechava vazio a cada 25 s e enchia o dia).
O Rust nunca repassava essas rotas: com ele de pé tudo isso ficava sem escritor, e saiu.
O stub que respondia 503 `mcp_needs_rust_server` no `/mcp` do modo `python` saiu junto.

## Connect: a porta dele nunca é local (porta 8768 no Python)

(Até 07/11/2026 → [entrada do Connect no Rust](plataforma.md#hangar-connect-a-entrada-é-do-rust-e-cada-aparelho-tem-credencial-própria-07112026).)
O Hangar Connect publica a máquina em `<maquina>.<conta>.hangar.dev.br`: o traefik da VPS repassa
por SNI sem abrir o TLS, o `frpc` traz os bytes até o Caddy local, que abre o TLS e encaminha para
o backend. Medido em 2026-10-02, antes da porta própria: o Caddy fala de `127.0.0.1`, então
`/api/desktop/palette` (só-local) respondia **200** pela internet, inclusive com
`X-Forwarded-For` forjado — todo acesso de fora valia como o dono na máquina, sem limite de
tentativas. Com a porta `127.0.0.1:8768` do Python e o `ConnectPortGate` trocando o cliente por
`192.0.2.1` (RFC 5737) por fora de todos os middlewares, a mesma chamada passou a **403**.

A decisão era pela porta do socket, como a do convidado (8766): o `proxy_headers` do uvicorn vale
para todos os sockets do processo, então cabeçalho nunca serve para decidir. O limite de
tentativas pelo Connect era o bloqueio de sempre (8 erros / 30 s) num contador próprio. O acerto do
dono pelo Connect não zerava esse contador: o app dele acerta a cada poucos segundos e daria ao
atacante 7 palpites novos a cada acerto. Esse Connect do Python (`connect.py`, `connect_port.py`)
nunca foi posto em uso e foi apagado; a regra de nunca decidir "local" por cabeçalho vale
igual na entrada do Rust.

## Recado adiado devolvido ao Python na resposta

Até 10/11/2026, o recado de grupo a uma sessão que só o Python atendia (Pi, omp, Kimi antes dos
atores Rust; depois, sessão sem entrada no Rust) não era entregue dentro do pedido da ponte: voltava
na resposta, em `deliveries` (`group.leave`) ou em `hangar_deliveries` no corpo das rotas entre
máquinas. O Python tirava a chave da resposta e entregava depois dela (`_deliver_deferred`, 3 s por
sessão pela porta do Connect), com a falha no diário como `grupos.entrega_adiada_falhou`. O recado
adiado contava como entregue em `failed`/`pulados`.

Saiu quando o Rust passou a atender sozinho o texto para sessão sem entrada nele: a entrega adiada
passou a rodar em processo ([também superada](#entrega-de-grupo-adiada-para-depois-da-rota-repassada-pelo-python)), e as chaves `deliveries`/`hangar_deliveries` deixaram o
contrato interno (protocolo 107). O que vale hoje está em
[plataforma.md](plataforma.md#o-rust-atende-sozinho-o-que-ainda-repassava-com-trabalho-real-10112026).

## Entrega de grupo adiada para depois da rota repassada pelo Python

Enquanto o Python repassava ao Rust as rotas de grupo da porta do Connect (8768), o recado a uma
sessão sem entrada no Rust não era digitado dentro do pedido: saía depois da rota, em processo
(`deliver_deferred`, em `groups/bridge.rs`), na ordem por sessão e com as sessões em paralelo. Pela
porta do Connect cada sessão tinha 3 s; pela ponte do Python (`group.leave`), o que sobrava de 75 s
desde o começo do pedido. Quem não recebeu entrava em `failed`/`pulados` (como `servidor::sessão`)
ou no `warning`, e no diário como `rust.groups_deferred_failed` ou
`rust.groups_bridge_delivery_failed`. O prazo largava a espera sem cancelar a entrega.

O repasse parou em 16/11/2026, com a saída do Python: as rotas `/api/groups/*` são atendidas direto
pelo roteador do Rust, e o mecanismo ficou sem chamador até ser apagado. O prazo de 3 s por sessão
no `deliver` continua, em `groups/fed_notice.rs` (`session_wait`).

## Configurações do nativo ocupam a largura do painel (27/11/2026)

(Até 29/11/2026 → [painel de vidro unificado](frontend.md#configurações-do-nativo-painel-de-vidro-unificado-29112026).)

Decisão do dono: as páginas de configuração do app nativo usam a largura que o painel ao lado da
navegação tem. Antes, `render_settings` (`desktop-native/src/app/settings.rs`) centralizava uma
coluna fixa de 720 px (1040 em Servidores, 960 no artigo do Manual, largura toda só em Status,
Agentes e Contas), e a mesma largura se repetia na faixa de abas e no rodapé do Salvar
(`server_config.rs`). Numa janela de 1920 px sobravam cerca de 400 px vazios de cada lado.

- A coluna de toda página sai de `page_column` (largura toda, recuo de 20 px, o mesmo que
  Status e Contas já usavam). Página nova não define largura: nasce assim.
- Texto corrido mantém largura de leitura: `READING_WIDTH` (720 px) limita a explicação de
  `page_top`, o subtítulo de `section_head` e a descrição de `setting_row`. Caixas, listas,
  tabelas e controles não têm teto.
- O artigo do Manual é texto do começo ao fim: fica em `READING_WIDTH` (960 com o
  "Nesta página" ao lado).
- Fica de fora, sem teto de leitura: cabeçalhos montados à mão em cada página (título + linha
  de explicação próprios) e textos vindos de fora, como a descrição dos plugins. As quebras de
  Contas e Servidores continuam lendo a largura da janela, não a do painel.

## Folga no fim da lista nativa (`hold_tail`)

Retirada em 02/12/2026: substituída por [Lista da conversa no nativo sem folga no fim](frontend.md#lista-da-conversa-no-nativo-sem-folga-no-fim-02122026).

### Resize não é encolhimento de conteúdo na lista nativa (05/10/2026)

A compensação do fim (`ListState::hold_tail`, teto de 160 px) compara alturas antes e depois de
uma mudança de conteúdo. A régua e a folga só valem na geometria em que foram medidas. Quando a
largura ou a altura muda, `List::prepaint` invalida `tail_ref`, `tail_slack` e `tail_visible`
antes da remedição; a âncora e os handles permanecem. Não se resolve com `reset` da lista nem
com a retirada dos caches de desenho. A próxima medição reconstrói a referência; sem resize,
encolher conteúdo continua criando folga limitada e crescer continua consumindo-a.

Medição em compositor Wayland isolado, pele Terminal e conversa longa sintética: na base,
1200×800 → 820×600 acrescentava 160 px de vão além dos 67 px do aviso de plano. Após uma nova
mensagem e a restauração, sobravam 54 px artificiais. Com a invalidação, fim do conteúdo/composer
ficaram em 594/661 na janela grande, 394/461 na pequena, 394/461 após mensagem enquanto pequena
e 594/661 ao restaurar sem outro evento: só os 67 px do aviso, sem folga artificial. As decisões
puras de geometria e compensação ficam em `elements/list_tail.rs`, fonte usada pela lista e
incluída na suíte do app; isso não equivale a executar a suíte completa do GPUI vendorizado.

### A folga do fim volta quando o fim fica parado (14/10/2026)

A folga do `hold_tail` só era gasta por um crescimento seguinte; sem ele, ficava como um vão de até
160 px entre a última linha e o compositor (raciocínio ao vivo recolhido em "Raciocínio", linha do
comando que some), parecendo um bloco que faltou desenhar. Agora a folga parada por 500 ms desliza
até zero. Durante o streaming ela segue segurando o histórico, porque cada mudança reinicia a espera.

## Quem mescla não muda código (04/12 a 06/12/2026)

(Substituído em 06/12/2026 → [O PR nasce pronto para mesclar](plataforma.md#o-pr-nasce-pronto-para-mesclar-04122026).)
A rodada do dono só conferia, mesclava a `origin/main` na branch quando ela andou e mesclava o PR; achado virava
comentário no PR para o autor corrigir. Saiu porque PRs prontos ficavam parados de madrugada esperando o autor
responder a achado que o revisor podia corrigir.

## OK da pessoa para PR que muda regra (06 a 24/12/2026)

(Retirada em 24/12/2026 → [O PR nasce pronto para mesclar](plataforma.md#o-pr-nasce-pronto-para-mesclar-04122026).)
A `pr-review-auto` não mesclava um PR com regra em `## Regras alteradas` antes de a pessoa aprovar a mudança. Saiu a pedido
do dono: quem pede o acompanhamento espera o PR mesclado, sem mais nada a fazer, e o relato final já diz qual regra mudou.

## Espera pela cota do CodeRabbit (05 a 06/12/2026)

(Retirada em 06/12/2026 → [O PR nasce pronto para mesclar](plataforma.md#o-pr-nasce-pronto-para-mesclar-04122026).)
Com o check do CodeRabbit em NEUTRAL por falta de cota, a vigia do `pr-review-auto` (`pr_watch.py`) segurava o
`ready` mesmo com a revisão local marcada: lia no resumo do CodeRabbit quanto faltava para a cota voltar, pedia
`@coderabbitai review` dois minutos depois e só liberava com a revisão dele no head ou depois de 3 h
(`CODERABBIT_WAIT_MAX`). Saiu porque segurava PR pronto por horas: o revisor passou a corrigir na branch o que
achar, e a revisão local basta para mesclar.

## Ligar é escolha, não padrão (18/10 a 16/12/2026)

(Substituído em 16/12/2026 → [filha por padrão](plataforma.md#sessão-filha-ligada-a-quem-a-abriu).)
Sessão aberta por outra muitas vezes não é "filha": repasse de trabalho noutro repositório, executor
e revisor da `orquestrar` (grupo `orq` próprio), sessões da voz. Entrar no grupo funde grupos e manda
avisos `[grupo: …]` a quem entra, então só com `link`. Saiu porque o dono pediu que a sessão aberta
por outra nasça filha dela; as exceções viraram casos em que o padrão não liga ou abre com
`link: false`.

## Tela web: regras de quando ela existia (até 25/12/2026)

(Substituído em 25/12/2026 → [A tela web foi removida](frontend.md#a-tela-web-foi-removida-25122026).)
As fontes ficam no histórico do git, em `frontend/`.

- **Interface.** Duas vistas com corte em 820 px (`Sidebar` e `SessionList`), quadro (`#/board`) e canvas (`#/canvas`) sem SSE por
  cartão (o navegador limita a ~6 por host: o estado vinha do `sessionsStore`, um por servidor). Configuração em modal, com
  container query. Superfície em painel de vidro transparente. Bloco com overflow próprio em `position: relative`.
  Animação de `transform` só em elemento HTML, nunca em SVG. No iOS, sem `backdrop-filter` nem `transform` no vidro.
  Lista de mensagens janelada em 120. O `svelte-check` precisava de `disableSizeLimit` e do TypeScript 6.
- **Servida pelo Rust quando ligada.** `GET`/`PUT /api/web-ui` gravava `~/.hangar/web-ui.json`; a tela saía de
  `~/.hangar/ui/<dist_key>/` (checkout: `frontend/dist`), com ETag, Range e cache imutável dos assets. Ligar baixava a tela
  antes de gravar a escolha; desligada, a raiz respondia 404 `web_ui_disabled`.
- **Tela pronta pela chave das fontes.** O CI publicava `frontend-dist-<chave>.tar.gz` e `.sha256` na release
  `dist-commits`, com a chave tirada do `git rev-parse` das árvores de entrada (`frontend`, `packages`, `messages`,
  `project.inlang` e os dois `package*.json`); o manifesto do pacote a levava em `dist_key`, e o motor `git` baixava por ela ou
  compilava na máquina.
- **No Windows, `npm ci` na raiz só com o front parado**, e a pasta que o atualizador criava em `frontend/` entrava no
  `.gitignore`, senão virava mudança local.
- **Lista de máquinas da web.** Item ilegível do `cp_servers` virava aviso na página Máquinas, e a lista inteira quebrada ia para
  `cp_servers_unread` antes de a nova ser gravada.

## Imitações do Python e contagens descartadas (até 26/12/2026)

- **Contadores `problem_shown`, `problem_hidden`, `session_fallen`, `server_exit` e `limit_switch`.** Eram somados em memória e um
  filtro os tirava antes de gravar o arquivo do dia, por não provarem dono nem horário. As quedas chegam ao painel pelos registros de
  saúde (`terminal_fallen`, `server_exit`, `server_stopped`), que ficam. Os nomes seguem no painel do receptor por causa do histórico.
- **Preferências da Central fora dos perfis.** O `central-widgets.json` repetia o perfil ativo em campos soltos e convertia o arquivo
  sem `profiles`, formato que durou 2 h 26 min na `main` em 08/12/2026. A primeira versão publicada com a Central
  (v0.1.0.14102) já lê os perfis, então a volta de versão não perde nada.
- **Algarismos de outros alfabetos na conta de custos.** `１２`, `١٢` e `²` valiam como número, como no `int()` do Python. Agora só
  valem os algarismos comuns; espaço nas pontas e `_` entre dígitos continuam aceitos.
- **`projects` do `config.toml` do Codex como lista ou texto.** O Codex recusa os dois ("failed to load bootstrap configuration",
  medido no 0.177.4, inclusive com lista vazia); o Hangar também passou a recusar.
- **`int()` do Python no `--tool-output-token-limit` do `codex-tui`.** Aceitava `1_000` e espaço nas pontas; o servidor sempre manda o
  número simples.

## Porta interna de comandos das sessões (até 26/12/2026)

(Saiu com o que só ela usava; quem comanda sessão chama o `RuntimeRegistry` em processo.) O Python que servia as rotas
públicas mandava ordens ao Rust por uma segunda porta de loopback. O backend em Python acabou em 16/11/2026 e a porta
continuou abrindo a cada subida, sem ninguém do outro lado.

- **Porta e anúncio.** `POST /runtime/op` (abrir, enviar, fila, controle, fechar, travar a entrada) e `GET /runtime/events`,
  com segredo, instância e protocolo conferidos. O servidor imprimia `runtime_ready` com a porta na saída padrão, que o
  supervisor em Python lia. A trava de estacionar só para envio vindo por ela, e a reabertura da sessão estacionada no
  mesmo caminho, saíram juntas: a porta da sessão (`IngressGates`) e o `route_write` já fazem as duas coisas.
- **Memória de fatos empurrados** (`FactsStore`, `state.facts`). Guardava, por sequência, os fatos do plugin que o Python
  mandava. O estado lê o `plugin::Store` direto.
- **Empréstimo do teclado** (`keyboard_loan`, `keyboard_return`). O Python pedia o pane por até 120 s para digitar nele. Quem
  segura o pane hoje é a reserva do clique de mod (`PaneOp::Hold`) e a trava do `/clear`.
- **Comandos internos sem quem mandasse** (`open_terminal`, `reload`, `cwd`, `detach`). Registro antigo com um desses nomes no
  diário da fila continua legível: o pedido não reconhecido é ignorado na recuperação.
- **Vista publicada de novo quando o arquivo da sessão gravava a conversa nova.** Só o Python esperava esse segundo aviso.

## Tabela das rotas em Rust, à parte do roteador (até 26/12/2026)

(Retirada em 26/12/2026 → [o Python fora do servidor](plataforma.md#crates-novos-e-python-fora-do-servidor).) `owned_routes.rs` repetia em `rust_route` as rotas que cada
módulo já atendia, com um `matches` por recurso. Servia para decidir o que ia ao Python e para o aviso de rota que
faltava migrar. Sem o Python, só os testes a liam. Eles passaram a pedir a rota ao roteador de verdade ou a usar o
`matches` que ainda decide algo (porteiro do convidado, contas).

## Conversão completa do histórico Claude para o Codex (até 26/12/2026)

(Retirada em 26/12/2026 → [troca automática e transferência universal](harnesses.md#troca-automática-e-transferência-universal-entre-os-quatro-harnesses-02122026).)
`convert_snapshot` levava cada mensagem, ferramenta, anexo e imagem da conversa inteira, item a item, e recusava o que não
conhecia. A transferência passou a usar a seleção portável (`portable_dossier`), que leva só o texto dentro do orçamento. A
leitura da cadeia (`reconstruct_chain`) e os lotes (`serialized_batches`) continuam. Os códigos de erro que só a conversão
dava ficam em `error.rs`, porque registro antigo de transferência pode trazê-los.

## Login do ChatGPT por código no servidor (até 26/12/2026)

(Retirado em 26/12/2026: só o front web antigo chamava.) `GET /api/credenciais/codex` e `GET`/`POST`/`DELETE
/api/credenciais/codex/login` pediam o código à OpenAI, esperavam a aprovação e gravavam o login no cofre, no Codex, no Pi e no
omp. O login do Codex é o de `/api/codex-contas/{id}/login`, pelo app-server. A cópia do cofre para os outros agentes
(`propagate_device`) continua, usada pelo reparo da integração.

## Restos do modo Python na abertura de sessão (até 26/12/2026)

(Retirados em 26/12/2026: não há servidor Python para responder nem chamar.) `hangar-server open` tratava 421 e
`session_open_needs_rust_server` como servidor fora do ar. `hangar-server provider-info` com `read-only` montava o envelope
`bwrap` para a orquestração em Python; a abertura monta o mesmo envelope em processo, e `orq-info` continua.

## Prints automáticos de antes e depois no turno (até 30/12/2026)

(Retirados em 30/12/2026 → [prints por pedido](plataforma.md#prints-de-antes-e-depois-da-tela-05122026).) O plugin do Claude chamava
`/api/plugin/visual` antes da primeira edição do turno (Edit, Write, MultiEdit, NotebookEdit) e no `classic.Stop`, com página
local aberta no navegador da sessão, e o relatório voltava ao agente como bloqueio do Stop. A edição de qualquer arquivo disparava,
e a página que muda sozinha (dado, relógio) virava par: o cartão aparecia sem ninguém ter mexido na tela. Os dois donos acharam que
só poluía a conversa. Saíram o hook, a rota, a origem `auto`, o descarte de 0% e o interruptor da conversa, que só controlava essa
captura. Plugin antigo numa sessão viva recebe 404 e segue sem print; o interruptor do app antigo recebe 405 e mostra erro. A orientação de mostrar o antes e depois de uma tela por
`html_render` ([decisão](plataforma.md#antes-e-depois-grande-na-conversa-com-qualquer-imagem-28122026)) continua.
