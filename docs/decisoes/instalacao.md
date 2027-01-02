# Instalação, atualização e serviços

Decisões medidas, com data e número. As regras vigentes ficam na seção abaixo (o `AGENTS.md`
só aponta para cá); a medição que sustenta cada uma mora na entrada de mesmo assunto.

## Regras vigentes

- **Atualização real antes do merge.** PR que muda como o servidor sobe, se instala, se atualiza
  ou volta de versão (lançador, `install.sh`/`install.ps1`, `scripts/windows-tasks.ps1`, unit ou
  tarefa, passo `tipo: maquina`, `crates/hangar-server/src/update/`, `crates/hangar-boot`) só é
  mesclado na `main` depois de, numa máquina de teste de cada sistema afetado, partindo da versão
  publicada: atualizar pelo botão para o pacote do PR (a branch do PR enviada à `beta`, que publica
  o `package-beta`; a máquina de teste fica no canal `beta`), conferir o servidor novo de
  pé, criar uma sessão de cada provedor instalado, voltar para a versão anterior e atualizar de
  novo. O PR lista o que foi feito e o resultado de cada etapa; etapa não feita é item desmarcado
  e impede o merge. [Motivo](#atualização-real-antes-do-merge-17112026).
- **O servidor só atende a API; a interface são os apps do computador e do celular.** Instalador, atualizador e pacote não
  baixam nem compilam tela. O `/` responde 200 com um texto curto, e isso não muda: o Atualizar do checkout, inclusive o de
  versões antigas, só aceita o servidor novo com 2xx ali (`system.rs`, `up`). O instalador, o guia e o site nunca mandam abrir o Hangar no navegador.
  [Motivo](frontend.md#a-tela-web-foi-removida-25122026).
- **O CI continua publicando o `frontend-dist.sha` e movendo a tag `dist-latest` a cada push na `main`, sem compilar tela.** A
  atualização automática do motor `git` só anda quando esse sha é o do topo da `main`, e a tag é a base do `git describe`
  da versão: tirar um dos dois para a atualização de quem está no git. O job tenta de novo quando o GitHub falha e
  desiste quando a `main` já tem commit mais novo ([500 ao publicar o sha](#500-ao-publicar-o-frontend-distsha-31122026)).
  Os arquivos da tela que já estão nas releases ficam, para servidor antigo. [Motivo](frontend.md#a-tela-web-foi-removida-25122026).
- **A porta do front (`CP_FRONT_PORT`) é do `hangar-server`, na máquina migrada e no checkout, só com a API.** Há celular pareado
  por ela. No checkout com o serviço antigo da tela no disco, ou com a cópia dele em `~/.hangar`, a porta é a 5173, seja qual for a
  chave: o `vite` só atendia essa. Chave vazia ou 0 desliga a porta. Só o servidor na `CP_PORT` do `.env` instalado (8765 sem a chave) atende a porta do front, e só quem a
  atende aposenta o serviço `hangar-frontend`, 10 min depois de pronto, fora da prova do Atualizar e do `deploy.sh`; o instalador não cria o serviço, não grava a chave nova
  nem apaga a que existe. O QR e o endereço de pareamento saem pela `CP_PORT` quando a chave é 5173; outro valor é um proxy na frente e continua valendo. A volta da migração
  devolve o serviço só ao checkout que ainda tem `frontend/vite.config.ts`. [Motivo](frontend.md#a-tela-web-foi-removida-25122026),
  [ajuste](#porta-do-front-e-página-antiga-depois-da-retirada-da-tela-26122026).
- **`GET /sw.js` responde um worker que se desfaz, sem senha.** 404 não tira o que o navegador já registrou.
  [Motivo](#porta-do-front-e-página-antiga-depois-da-retirada-da-tela-26122026).
- **Instalador com portão de prova por etapa**: essencial que falha para na hora; extra opcional
  que falha entra na lista e o fim nunca diz "Pronto". Nada é dado como feito sem prova.
- **O backend escuta em `0.0.0.0` por padrão**, gravado pelo instalador e pelo `--update`/
  `-Update` quando o `.env` está sem a chave ou em loopback; IP escolhido à mão fica. É o que
  deixa os clientes usarem a rede local antes do Tailscale (`baseOf`, em
  [plataforma.md](plataforma.md#rede-local-antes-do-tailscale-baseurl-é-identidade-a-rota-é-baseof)).
  Nunca `auto`: tira o loopback de que o `tailscale serve` depende. Firewall do Windows no
  `-Update` só sem UAC (já admin); senão vira pendência com o comando.
- **Firewall do Windows: regra de liberação por porta (8765 e 8766), perfis Private e Public,
  só por `scripts/open-firewall.ps1`.** O `hangar-server` muda de pasta a cada versão, e o "Allow"
  do aviso vale para um caminho só. Regra de bloqueio não cala o aviso. O passo de máquina roda com
  `-NoPrompt`: nunca pede UAC e nunca falha; sem admin, a regra fica pendente, e a marca
  `~/.hangar/firewall-ports` grava o comando de reparo com o caminho absoluto do script. Ver
  [a entrada](#firewall-do-windows-por-porta-07112026).
- **Instalador guiado: duas perguntas, o resto é padrão.** Sem terminal, tudo é NÃO — exceto no
  `--app`/`-App` (assistente do app nativo), que responde pelas telas: `ask` e `ask_senha` sim,
  `ask_extra` não, Tailscale pela opção, nada espera teclado. O log nunca carrega o token, e no
  `--app` nem a saída: a senha chega por `HANGAR_TOKEN`. O portão do 1/7 do `install.ps1` só barra
  pendência sem código; as com código são extras e vão ao portão do fim. A senha do celular recusa
  ASCII não visível (acento), `#`, `$`, aspas, `\` e espaço (o `.env` é lido pelo python-dotenv; o app nativo monta o cabeçalho só com ASCII visível; o login do celular e do desktop recusa token com espaço). Ver
  [a entrada](#modo---app-o-assistente-responde-pelas-telas).
- **Todo comando externo do instalador tem prazo; esperar pela pessoa vira pendência com o link.**
  Download, winget, `git`, `tailscale` (o `serve` com 60 s), instalador dos agentes, o processo
  elevado do Windows (120 s) e qualquer outro comando de fora rodam com prazo, nos dois sistemas e também no
  `--update`/`-Update`; o estouro para o comando com os filhos (no Windows, `taskkill /T`, como em
  [windows.md](windows.md)). Quando o comando espera uma ação da pessoa (ligar o HTTPS ou o Serve do
  tailnet, entrar na conta), o link sai na hora no terminal, no log e no app, e a etapa termina como
  pendência com código (`tailscale-https`, `tailscale-login`, `tailscale-prazo`, `download-parado`…);
  nunca "Enter para tentar de novo" nem espera sem fim. Toda saída de erro leva `##HANGAR-ERRO## <código>`
  e `##HANGAR-FALHA## <frase>`, com os mesmos códigos nos dois sistemas; erro não previsto sai como
  `inesperado`, com a linha na frase. [Motivo](#instalador-que-não-trava-prazo-em-tudo-e-connect-por-padrão-18122026).
- **Fora de casa: Hangar Connect por padrão, Tailscale opcional.** A pergunta tem três respostas
  (Connect, Tailscale, só no Wi-Fi); o Enter é o Connect, ou a Tailscale quando ela já está instalada.
  O instalador não instala nem chama nada do Connect: o app o liga depois, com o servidor de pé
  (`backend-no-ar ok` no Windows, fim do script no Linux), pela rota que o servidor já tem
  (`POST /api/connect/link`), sem rota nova nem `CLIENT_API` novo. O script segue recebendo só
  `--tailscale=sim|nao`/`-Tailscale sim|nao` (Connect e só Wi-Fi passam `nao`). O `state.json` do
  assistente grava `access` e também `outside`, para o app antigo retomar depois de voltar de versão;
  o QR segue a escolha (`rede_local` sem Tailscale). [Motivo](#instalador-que-não-trava-prazo-em-tudo-e-connect-por-padrão-18122026).
- **Contrato app ⇄ script no protocolo 2; o app aceita 1 e 2.** O 2 acrescenta
  `##HANGAR-VIVO## <item>` (a cada 15 s, enquanto um comando longo trabalha calado) e
  `##HANGAR-LINK## tailscale-https <url>`, e o `##HANGAR-PENDENCIA##` sai na hora nos dois sistemas.
  O app aceita os dois porque só o bootstrap é do commit do app: o `install.sh`/`install.ps1` vem do
  pacote publicado. Com o 1, o app não recebe o link nem a marca de vida, e o aviso de "demorando" usa
  a hora da última linha. [Motivo](#instalador-que-não-trava-prazo-em-tudo-e-connect-por-padrão-18122026).
- **O registro do `hangar-send` espera o servidor pronto e usa a trava do servidor.** Com o serviço
  de pé, o 7b do `install.ps1` e o passo equivalente do `install.sh` só começam quando a rota
  protegida para de responder 503 `server_starting` (prazo de 120 s; estourado, o registro segue e
  avisa). O `hangar-registration` troca arquivo por `hangar_core::fs::replace` e o `mcp-register`
  pega a `config_lock` no `.claude.json` e no `settings.json`, a mesma do servidor.
  [Motivo](#instalador-que-não-trava-prazo-em-tudo-e-connect-por-padrão-18122026).
- **O Node que falta vem pelo fnm, na raiz que o fnm da pessoa já usa, e sem Homebrew no Mac.** O `install.sh`
  acha a raiz na ordem do próprio fnm (`FNM_DIR`, `~/.local/share/fnm`, `~/.fnm`, a pasta do Library) e a passa ao
  instalador dele com `--force-install`. O LaunchAgent grava o alias `default`, nunca o atalho `fnm_multishells` do
  terminal. [Motivo](#node-no-mac-sem-homebrew-26122026).
- **O instalador exige UM agente de código, não o Claude Code.** Usa os que já existem; nenhum →
  instala o Claude Code (o padrão). `--agentes=`/`-Agentes` e o `--avancado` escolhem; o comando
  dos que não são o Claude sai de `app/harness_commands.py`, a mesma tabela do painel de
  Harnesses. Ver [a entrada](#o-instalador-exige-um-agente-de-código-não-o-claude-code).
- **Atualizar pelo app faz tudo sozinho, mas nada é irreversível**: resgate antes de qualquer
  passo destrutivo, com a ref conferida. Passo só entra no registro depois da prova passar, e o
  registro é do que JÁ RODOU aqui — não do intervalo de commits.
- **A volta da atualização devolve o binário do Rust junto com o código.** Antes de gravar o
  binário novo, a atualização guarda o anterior em `~/.hangar/bin/<nome>.prev`; a volta o
  devolve antes de reiniciar. Sem isso, código antigo com binário novo é contrato diferente. A cópia de outra rodada é descartada antes de instalar e ao terminar bem.
- **Falha depois do código novo volta tudo, mesmo antes do reinício.** Passo ou instalação que
  falha com o checkout já trocado passa pela mesma volta do reinício (código, binário, tela e
  reinício): o próximo reinício, de qualquer origem, subiria versões que não se entendem.
- **Dentro do Atualizar, só ele baixa o binário do Rust.** Ele marca o ambiente
  (`HANGAR_UPDATE_OWNS_RUST=1`) e o `install-server-binaries` dos instaladores chamados pelos
  passos não baixa; senão vinha o binário do topo da release, sem a cópia que a volta devolve.
  Passo que falha mostra as linhas `##HANGAR-FALHA##` do instalador, não as últimas linhas.
- **O Atualizar segue a main, ou a branch de `CP_UPDATE_BRANCH`.** Só ela e a branch em que a
  própria atualização pôs o checkout (`<config>/.hangar-update/branch`) escapam da recusa de
  branch de trabalho; esvaziar o campo volta para a main com o mesmo resgate. Branch ausente no
  origin falha antes de tocar no disco, e fora da main a tela é compilada aqui (o CI só publica o
  dist da main) e o auto-update fica parado. Passo de `docs/atualizacoes/` aplicado na branch de
  teste continua no registro ao voltar pra main; e, esvaziado o campo, o auto-update não tira o
  checkout da branch de teste: a volta é pelo botão.
- **O Atualizar só avança até o commit cujo binário do Rust foi publicado para este sistema.**
  O binário é o de `platforms.<sistema>` no `server-latest.json` da release da branch (sem a
  chave, o `commit` do topo); o contrato é o `protocol` dele ou o `RUST_SERVER_PROTOCOL` do commit. O checkout vai
  do commit desse binário até o mais novo do primeiro pai com conteúdo idêntico ao publicado nos
  `paths` do push do workflow que compila o sistema (`server-windows.yml` no Windows, `server.yml` nos outros;
  sem o do Windows no commit, o `server.yml`), nunca recua, e o download usa o manifesto lido na
  escolha; sem ler a lista, para no commit do binário. Só binário de commit fora de `origin/<branch>`
  cai no commit mais novo com o mesmo número. A tela conta as mudanças até esse commit e também oferece atualizar quando o binário
  instalado não é o publicado (código em dia, binário que saiu depois). Atrás do topo, a atualização até o último binário publicado é completa e
  normal: build pendente no CI não vira aviso nem "incompleta" em nenhum cliente, só o registro
  `atualizacao.limitada_ao_binario` no diário; o servidor ainda zera `waiting_for_server_build` para
  cliente antigo. Quando o botão de cima do nativo aparece segue o contrato `CLIENT_API` (regra
  abaixo). Checkout já à frente com binário de outro contrato continua
  avisando. Evidência em [Build pendente não é aviso](#build-pendente-no-ci-não-é-aviso-19102026). Sem Rust (`CP_RUST_SERVER=0`) ou sem release própria de branch fora da main (404): topo,
  como antes, calado. Sem como conferir (rede, git, 404 na release da main, sem build deste
  sistema no manifesto, commit ilegível): o checkout só avança no contrato que já tem, com aviso
  na tela (checkout sem contrato vai ao topo), e o auto-update espera; ele só avança com o topo
  inteiro publicado.
  Evidência em [Atualizar para no binário publicado](#atualizar-para-no-binário-publicado-06102026).
- **App e servidor se entendem por um número de contrato, `CLIENT_API`** (`crates/hangar-api`). O
  servidor responde `GET /api/client-api` → `{"api": N}` (pelo Connect, repassado ao Rust); 404
  (servidor antigo) = 1; 503 `client_api_need_rust_server` (modo `python`) = desconhecido, que nunca
  instala app nem acende "desatualizado". O CI grava `api` em `server-<sistema>.json` e no
  `server-latest.json` (entrada sem o campo ganha o valor do commit dela) e `requires_api` no
  `native-latest.json`; manifesto sem o campo = 1. `scripts/check-client-api.sh` (pre-commit e CI)
  recusa mudança em `crates/hangar-api/src/`, `desktop-native/src/api/` ou literal `"/api/` novo no
  nativo sem subir o número acima do da base; escape `HANGAR_SEM_CLIENT_API: <motivo>` na mensagem de
  qualquer commit do PR.
  O servidor só acrescenta API: remover ou quebrar rota que o app consome exige um ciclo de aviso (a
  rota fica até nenhum app publicado precisar dela). Evidência em
  [Atualização com contrato de API](#atualização-com-contrato-de-api-19102026).
- **O botão de cima do nativo só aparece quando um clique conclui.** App novo com `requires_api` ≤ o
  `api` do servidor no ar: só o app, sem aviso. Exige mais e o servidor publicado para esta máquina
  (`api_publicado` do `GET /api/atualizacao`) atende: servidor primeiro, depois o app. Não atende
  (inclusive branch sem release do servidor): o botão some, sem aviso. Sem servidor local vale o
  `api` do servidor ativo. "Servidor desatualizado" só com `CLIENT_API` do app > `api` do servidor
  ativo, nunca por contagem de commits. Oferta republicada exigindo mais no meio do clique é
  descartada calada e o próximo ciclo refaz o plano.
- **Configurações › Sobre tem um botão só, que segue o Atualizar do topo e nunca fica mudo.** O servidor que o topo não
  atualiza (mudanças locais, servidor fora da lista, canal recém-aplicado) vai pela atualização da própria página, que é
  o caminho de forçar. Com app novo que o clique não instala, o cartão diz o que falta (o servidor deste sistema
  sair, ou o servidor em uso ser atualizado), e o clique relê o servidor na rede antes de decidir.
  [Motivo](#o-atualizar-da-página-sobre-não-fica-mudo-24122026) · [Botão único](#um-botão-só-na-página-sobre-02012027).
- **App só instala depois do servidor, e a ordem sobrevive a reabrir o app.** Depois do desfecho
  `Updated`, o app relê `/api/client-api` e só instala se couber; não coube (API desconhecida,
  oferta republicada, instalação manual), o servidor sai como sucesso e o app fica calado para o
  próximo ciclo; o acompanhamento não desiste com o
  motor `rodando` (o teto vale só para leituras seguidas sem resposta) e para em 30 min. Antes do
  `POST /iniciar`, quando há app a instalar depois, grava `update-intent.json` em `appearance::dir()`
  (trava de arquivo contra duas instâncias); a rodada é o desfecho com `estado.ts` posterior à
  intenção, nunca o pid (no Windows o lançador do venv muda o pid). Intenção de outro servidor, com o
  app já igual ou mais novo, ou com desfecho de falha é apagada.
- **Na atualização pelo git, a conferência do Chromium roda no máximo uma vez por dia** (marca `chromium-ok` com menos de
  24 h e sem "falhou" pula).
- **Build do CI: testes ao lado do build, e o push novo cancela o run substituído.** No `server-jobs.yml`
  os testes de cada sistema são um job próprio, em paralelo ao build de release, e o `publish` daquele
  sistema só sobe com os dois artefatos dele (`server-<sistema>` e `testes-ok-<sistema>`). No Linux e no Windows os
  testes rodam em três partes paralelas (`lib`, `it` e `resto`), e o `testes-ok` só sai com as três aprovadas; o
  `resto` é tudo o que as outras não citam, então crate novo entra sozinho. Evidência em
  [Testes do servidor em três partes](#testes-do-servidor-em-três-partes-25122026). Na main e no
  canal, o push novo cancela os jobs de teste e de build do run anterior; o `publish` (Server e Native)
  tem grupo próprio sem cancelamento e nunca é cortado no meio do upload. Cache só a main grava, e quem
  grava apaga as cópias antigas do mesmo prefixo. O `dist` do servidor e o do app nativo usam LTO leve (`thin`): 4 unidades de código no app e no
  servidor do Windows, 1 no resto do servidor, porque 4 não cabem na memória do runner Linux. Evidência em
  [CI paralelo e cancelamento](#ci-testes-em-paralelo-e-cancelamento-do-run-substituído-19102026) e
  [LTO leve no app nativo](#lto-leve-no-app-nativo-22122026) e
  [LTO leve no servidor](#lto-leve-no-servidor-25122026).
- **Cada sistema do servidor tem o próprio run no CI, e nenhum espera o outro.** O `server.yml` compila só o
  Linux e o `server-windows.yml`, com os mesmos gatilhos, só o Windows; o Package escuta os dois e confere cada
  sistema no workflow dele. Num run só, o `publish` e o Package do Linux esperavam os testes do Windows.
  Falha do Windows deixa o `Server Windows` vermelho (`experimental: false`): verde, ninguém sabia que o pacote não saiu.
  [Medição](#servidor-linux-e-windows-em-runs-separados-25112026) e
  [falha visível](#falha-do-servidor-no-windows-deixa-o-run-vermelho-28122026).
- **`tmux` do Mac Intel compilado no CI, sem Homebrew (22/12/2026).** O Homebrew não publica mais pacote pronto para
  Intel, e o `brew install tmux` compilava também cmake e openssl: de 29 a 40 min por rodada, e o job estourava os 90 min.
  O `server-jobs.yml` compila só libevent, jemalloc e tmux, com versão e sha256 fixos, em 3 min 30 s (run 51098991409). O
  Mac Apple Silicon segue no `brew`.
- **macOS no CI roda à parte e nada espera por ele.** O `native.yml` compila só Linux e Windows (o servidor,
  como dito acima); os jobs estão em `server-jobs.yml` e `native-build.yml` (`workflow_call`). O `server-macos.yml`
  e o `native-macos.yml` disparam por `workflow_run` quando o Server ou o Native da main ou do `beta`
  termina, sobre o mesmo commit (`branch`/`ref` passados aos jobs: no `workflow_run` o `github.ref_name`
  e o `github.sha` são os da main). O Server macOS publica as entradas dele no `server-latest.json` pelas
  fontes por sistema; o Native macOS acrescenta os arquivos ao `native-latest.json` só se o manifesto
  ainda é do mesmo commit, e troca a linha dele nas notas, no mesmo grupo de concorrência do publish do
  Native (a release não tem gravação condicional). O topo do `server-latest.json` e a tag ficam no commit
  mais novo entre as fontes, para o Mac atrasado não voltá-los. O Package escuta só Server, Server Windows e CI. Outras
  branches não testam macOS. Antes, o run inteiro esperava o Mac (cerca de 1 h a 1,5 h contra 20 min do
  Linux) e o Package e as publicações de Linux e Windows ficavam presas nele.
- **A rodada do servidor no Mac tem prazo próprio e não é cancelada por merge novo.** Os testes têm 180 min no job e 120
  no passo, o build tem 300 (chegou a 180 min em 24/12/2026, quase tudo no LTO completo que o `hangar-server` usava), e a rodada nova espera a que está em curso (`concurrency` do `server-macos.yml`; só a mais nova da fila fica).
  A fila é da rodada inteira: com uma para o build e outra para os testes, um commit podia testar sem ter binário.
  Entre 30/10 e 23/12/2026 nenhum binário de Mac saiu: a compilação levava 45 min, os testes outros 41, o Intel era
  cortado aos 90 em toda rodada e cada merge cancelava a anterior. Os testes rodam com o `TMPDIR` do runner, porque o do macOS passa por um atalho
  (`/var` → `/private/var`) e o caminho do teste sairia diferente do que o servidor resolve.
- **O app nativo segue o canal do servidor desta máquina.** `pre_voo.alvo` fora da main → release
  `native-<branch>`, que o `native.yml` publica a cada push no canal `beta` (mesma limpeza de nome no
  workflow e no `update.rs`); a `native-latest` continua só da main. Branch sem release, ou sem o
  build da plataforma, mantém o app e avisa na página Sobre, nunca cai na main calada. Trocar de
  canal aceita versão de contagem menor porque o CI embute a branch (`HANGAR_NATIVE_CHANNEL`); build
  local não tem canal e só troca por versão mais nova. Os `install-native.*` seguem na `native-latest`;
  manifesto legível sem o build deste sistema sai 3, sem marca, e o instalador com o app já instalado
  o mantém sem pendência, para a falha de um build do app não segurar a atualização do servidor. Sem
  app instalado, ou com o manifesto ilegível, segue pendência. O motor `git` lê o 3 como aviso; o passo
  de atualização que roda o script com `-Forcar` segue falhando com ele, por falta da prova.
- **O botão Atualizar NÃO roda o instalador.** Sozinho ele faz o `git pull`,
  restart e prova de vida por **pid** (HTTP o processo velho também responde).
  Wrapper/tarefa/statusline só chegam por passo em `docs/atualizacoes/` — o pre-commit e o CI
  recusam commit em `install.*`/`scripts/`/`hooks/` sem passo (`HANGAR_SEM_PASSO=1` é o escape); no
  pre-commit, o merge de uma única branch já num remoto só é cobrado pelo que difere do merge automático
  do git (a resolução), e o CI pula commits de merge.
  Falha do instalador vai pra tela pela marca `##HANGAR-FALHA##`, nunca pela cauda.
  O `install-native` roda na etapa `nativo`, como o `install-chromium`: script estreito, só com a
  marca, na main e com a API que cabe; falha é aviso. Roda depois da prova de vida, inclusive na
  atualização automática e na topologia manual; não desfaz a atualização do servidor.
- **A libmpv do player de vídeo do nativo é extra: nunca para instalação nem atualização.**
  `scripts/install-libmpv.sh` (Linux pelo pacote da distro, só `libmpv.so.2`; macOS pelo Homebrew) e
  `scripts/install-libmpv.ps1` (Windows: build fixo do shinchiro, sha256 do pacote e da dll, `libmpv-2.dll`
  ao lado do `Hangar.exe`) saem sempre 0 e gravam `~/.hangar/native/libmpv-ok`. No Mac Intel o script só confere:
  o Homebrew não tem mais pacote pronto e compilaria o mpv inteiro
  ([medição](#node-no-mac-sem-homebrew-26122026)). Sem terminal, o Linux só
  tenta `sudo -n`; o `install.sh` pede a senha pelo `app_sudo`, e o `--update` não instala. A troca do app
  só renomeia o exe, então a dll fica; trocar o build é trocar URL, os dois sha256 e o
  `resources/THIRD_PARTY_NOTICES.md` juntos.
- **Passo com comando diferente por sistema usa `comando_posix` e `comando_windows`.** `comando`
  continua sendo o fallback comum; qualquer variante que executa algo exige `prova`.
- **Passos seguidos com o mesmo comando rodam o comando uma vez; a prova de cada um continua
  conferida**, e a que faltar faz o comando rodar para aquele passo antes de ele falhar. Só o vizinho
  imediato: comando diferente no meio faz o repetido rodar de novo. Em
  02/10/2026 a DELPHI-02 rodou o `install.ps1 -Update` quatro vezes seguidas (~20 s cada) para
  quatro passos da mesma atualização.
- **Versão é `VERSION` + número de commits** (`0.1.0.2533`): major.minor.patch à mão no
  arquivo da raiz, build calculado — nunca tag de release nem commit do CI.
- **Reiniciar o backend**: sem `--reload`; mate `-9` o pid da porta e suba destacado. No Linux é
  `systemctl --user restart`.
- **Reinício pedido pelo app tem estado próprio antes do lançamento.** Se o lançador morrer antes
  do motor escrever, o pid da trava permite publicar a falha para quem pediu; a saída do lançamento
  fica em `logs/privado/atualizacao-launch.log`. HTTP sozinho não confirma reinício: o pid do serviço
  também precisa mudar quando puder ser lido. A tentativa usa `request_id` no POST e no estado:
  o lançador do venv no Windows pode ter pid diferente do motor. Cliente antigo conserva a comparação
  por pid; cliente novo só usa pid quando o servidor não informou o ID. Resposta sem `ok: true` e
  pid válido não inicia a espera.
- **Criar sessão embrulha o tmux em escopo transiente do systemd, sob sonda** — um gerenciador que
  recusa escopo transiente derrubava toda criação de sessão.
- **Escopo recusado com o `XDG_RUNTIME_DIR` cheio diz que falta espaço**, na atualização e ao abrir sessão: o
  systemd responde só "Unit … not found", que não leva ninguém à causa ([medição](#session-creations-systemd-scope-probe)).
- **Atualização cujo motor morreu no próprio reinício é concluída pelo backend novo.** Sem escopo
  transiente, o motor nasce no cgroup do backend e o `systemctl restart` o mata antes de gravar
  "pronto". Nas etapas `reiniciar` e `nativo`, backend com outro pid e disco no `commit_para` =
  sucesso com aviso de que o app nativo não foi atualizado; fora disso, falha.
- **`scripts/verificar-local` é opcional e só roda com pedido do dono: push e `gh pr create` não o exigem;
  quem trava o PR é o `merge-gate`.** Todo passo fixa o par do porteiro numa cópia própria
  (`target/par-auth`), e com a `main` juntada a base do plano é o `merge-base` com `origin/main`.
  Commit cujo ancestral (até 30 na linha principal) já passou em todo o plano dele roda só o plano do
  que mudou desde esse ancestral, e grava o plano inteiro. O padrão é o rápido: só o ligado aos arquivos mudados
  (de Rust, `cargo check` do workspace com testes e exemplos, e `cargo test` dos crates mudados e dos
  que dependem deles, menos o `hangar-server`, pela conta do `scripts/gate-areas.py`; `vitest related` e typecheck só com `.ts`/mensagens no diff, tudo quando muda
  dependência ou configuração; o nativo inteiro, num target próprio da árvore fixa, porque o custo é
  compilar e o target global da máquina fazia o passo esperar a trava dos builds de quem programa);
  Windows só com `.ps1` ou `crates/hangar-core/src/fs.rs` no diff, e a VM nunca passa de 10 min
  (`HANGAR_VERIFICAR_WINDOWS_MAX`). O passo completo gravado cobre o rápido da mesma área; o rápido
  só vale para base igual ou mais velha que a pedida. Medido no PR da voz (`639c486a79`): 454 s
  (rust 453 s, sendo 297 s de compilação; nativo 356 s, ~150 s esperando a trava; front 246 s),
  contra ~33 min do Linux completo.
  `--completo` roda o que o CI rodaria para o que o commit muda, num clone fixo por máquina (`~/.cache/hangar-verificacao/arvore`), em fila
  única (`flock`) e prioridade baixa, com HOME vazio e o `omp` fixo do CI; Windows por SSH na VM
  de `git config hangar.verificarWindows`, com mutex. O registro é pelo tree sha. Na VM roda só o que o CI roda no Windows (Rust e as provas de
  troca e trava de arquivo do `hangar-core`). O passo `mobile` só entra quando muda `mobile/`; mudança no
  core ou nas mensagens passa pelo `core` aqui e pelo app inteiro no push da main (`gate.yml`) (à mão:
  `--tudo --passos mobile`). Evidência em
  [Verificação local antes do push](#verificação-local-antes-do-push-06102026).
- **O check `merge-gate` (`gate.yml`) roda em todo pull request e barra regra descumprida e o que
  não compila ou quebra teste do que o PR mudou.** Também barra PR sem `## Revisão local` na descrição; no
  Claude Code, o hook do `gh pr create` confere isso e as travas de diff antes, pelo `scripts/check-pr-locally`. As
  regras que saem do diff estão em `scripts/check-*` (linha nova em `backend/app`, crate dependendo do
  `hangar-server`, passo de atualização, `CLIENT_API`); as que são teste, na lista por nome de
  `scripts/rule-tests.py`, que falha se um deles não rodar. Regra nova que a máquina confere entra num
  dos dois, nunca como check à parte. O `scripts/gate-areas.py` decide quais travas o diff aciona;
  mexer no próprio portão aciona todas. No PR rodam os testes dos crates mudados e dos que dependem
  deles, o desktop inteiro e os testes do Expo ligados aos arquivos mudados, com o `check:app`.
  Mudança em arquivo de cliente (`messages/`, `mobile/src/`, `mobile/app/`, `packages/core/src/`,
  `desktop-native/src/`) roda os crates cujo código Rust cita aquele arquivo ou a pasta dele. Citação só em
  teste (`tests/` do crate ou `#[cfg(test)] mod … { }`) não leva os que dependem do crate; em código de
  produção, leva. Arquivo que nenhum crate cita roda todos. **Teste que lê arquivo de cliente fica no crate
  mais baixo que tem o que ele confere, não no `hangar-server`, e escreve o caminho inteiro num texto só**
  (`"../../messages/pt.json"`): caminho montado em pedaços o Portão não acha. Evidência em
  [Mudança só nos clientes não compila o servidor](#mudança-só-nos-clientes-não-compila-o-servidor-24122026).
  O job `server` roda os testes de unidade do `hangar-server`. Ao lado dele, três jobs `server-tests`
  dividem os executáveis de integração (`scripts/rust-pr-tests.py integration`), e cada um compila e roda os
  seus; `[[test]]` novo entra sozinho na divisão. Evidência em
  [Integração do servidor compilada em cada parte](#integração-do-servidor-compilada-em-cada-parte-25122026).
  Os outros crates rodam no `server-crates`, em duas partes quando o PR recompila a base (`hangar-session-base`).
  No Linux o CI roda 8 testes do servidor ao mesmo tempo (`RUST_TEST_THREADS`), e o Vitest do core e do Expo deixa as
  mensagens compiladas do Paraglide por conta do Node (`server.deps.external`): teste novo aguenta outros em volta e não
  depende de porta repetida, socket ou trava soltos no mesmo instante. Evidência em
  [Oito testes ao mesmo tempo e mensagens fora do Vitest](#oito-testes-ao-mesmo-tempo-e-mensagens-fora-do-vitest-26122026).
  As suítes inteiras do servidor (Linux e
  Windows) e do Expo rodam no push da main e do canal. Mudança no próprio Portão também exercita
  na `beta` os jobs usados pelo PR. Evidência em
  [Portão do PR compila e testa o que mudou](#portão-do-pr-compila-e-testa-o-que-mudou-24112026). Linha nova em `backend/app` com autorização do dono leva
  `HANGAR_PYTHON_AUTORIZADO: <motivo>` na mensagem de um commit. Evidência em
  [Portão de merge](#portão-de-merge-22112026).
- **PR e `main` chegam à mesma chave do sccache.** No Linux e no macOS o `RUSTC_WRAPPER` do
  `scripts/setup-sccache.sh` é um intermediário que tira `CARGO_PRIMARY_PACKAGE` e chama o sccache; ele se
  chama `sccache` porque o crate `cc` só aproveita o wrapper por esse nome. Dependência de teste de um
  crate não liga feature que o `-p hangar-server` não liga. Evidência em
  [Chave do sccache igual no PR e na main](#chave-do-sccache-igual-no-pr-e-na-main-24122026).
- **O workflow `CI` cancela o run substituído no PR e seleciona os jobs pelo diff com a base.**
  A seleção mora no `scripts/gate-areas.py --ci`; base ilegível aciona todos os jobs.
  O `ci-gate` confere a conclusão de cada job selecionado e o skip dos outros. Os pushes da
  `main` e da `beta` mantêm todos os jobs, inclusive o `omp` que libera o pacote do commit
  e o `publish-main-sha`, que publica o `frontend-dist.sha` e move a tag `dist-latest`. O Expo divide a suíte inteira do
  Vitest em duas fatias. Os testes relacionados do Expo rodam num job. Evidência em
  [CI seleciona os jobs pelo diff e reaproveita a compilação](#ci-seleciona-os-jobs-pelo-diff-e-reaproveita-a-compilação-29112026).
- **No Linux a verificação prepara uma vez e roda os passos em duas faixas (cargo e o resto); o
  registro é por passo.** Faixa que abre com a memória disponível abaixo de
  `HANGAR_VERIFICAR_MEM_GB` (padrão 6) espera a anterior terminar, com os mesmos passos. O preparo
  é o único que compila e instala; os passos rodam em faixas paralelas (`git config
  hangar.verificarProcessos`, padrão 4; `1` = em fila). Um passo que passou
  fica gravado para a árvore, e a rodada seguinte só repete o que falta. O Node é o do `.node-version`
  da árvore verificada, o mesmo do CI: com o `fnm` instalado, o script troca sozinho; sem
  ele, o aviso diz que core e mobile podem falhar por isso. Evidência em
  [Verificação local em paralelo](#verificação-local-em-paralelo-09102026).
- **A verificação não compila sem memória, nem as duas versões do `hangar_server` juntas.** A
  biblioteca do servidor compila e é conferida duas vezes (normal e de teste): primeiro as de teste
  (`cargo test --workspace --lib --no-run`, ou `cargo check --workspace --lib --profile test`),
  depois o resto, sempre com `--workspace` para não trocar o grafo de features (os testes dos crates
  menores usam `--exclude hangar-server` e guardam uma segunda cópia das dependências que só o
  servidor configura). Antes de conferir (`HANGAR_VERIFY_CHECK_GB`, padrão 7) e antes do build de
  Rust do `--completo` (`HANGAR_VERIFY_BUILD_GB`, padrão 11), o passo espera a memória disponível por
  até `HANGAR_VERIFY_WAIT` segundos (padrão 300) e, sem ela, falha dizendo quanto falta; com outro
  build na trava o prazo não corre. Os planos de backend não esperam: o cargo deles muitas vezes não
  tem o que compilar. Com o systemd do usuário, o cargo que só compila roda num grupo próprio com
  dois limites: o `MemoryHigh` do `cargo-pinned` (disponível menos 2 GB, mínimo 4, lido depois da
  trava), acima do qual o kernel recolhe a memória do build e o desacelera, sem impedir que ele
  passe disso; e o teto de verdade, o `MemoryMax` de 70% da RAM com 8 GB de swap do `memory-scope`,
  que mata o build. Verificação morta por fora encerra o grupo inteiro, build incluído. Quando o
  systemd do usuário existe e não abre o grupo, o cargo roda sem limite e a saída avisa; em máquina
  sem `systemd-run` (macOS, CI) ou sem `XDG_RUNTIME_DIR`, roda sem limite e sem aviso. Quem roda
  testes fica fora desses limites: sob eles, teste de prazo falharia por carga. A
  segunda faixa só abre ao lado da do cargo com a reserva dela sobrando. Evidência em
  [Verificação local leve](#verificação-local-leve-11112026).
- **Build e teste locais: cache compartilhado, binário fixado na worktree, mensagens com carimbo.**
  No Linux e no macOS, `scripts/cargo-pinned` respeita o target configurado. Por padrão, guarda os
  intermediários em `crates/target/.cargo-pinned-shared` do checkout principal e deixa os
  executáveis finais na worktree. O Cargo identifica os artefatos dos
  membros pelo caminho do wrapper na worktree e reaproveita as dependências externas entre elas.
  A cada 24 horas, durante um build, o script poda os intermediários marcados de worktrees que
  saíram do registro do Git e do disco, sob a trava de build, também no target configurado pelo
  usuário. Cada build marca como usadas as unidades da própria worktree. A cada hora, acima de
  `HANGAR_CARGO_CACHE_GB` (padrão 20) nos intermediários marcados, saem primeiro as unidades usadas há
  mais tempo pelas outras worktrees deste clone; ficam as da worktree que compila, as de outro clone e
  as usadas nas últimas 6 horas, que podem estar em teste fora da trava. Dependências externas
  ficam fora dessas podas. Sem a marca da worktree dona (target passado
  por `--target-dir`), o wrapper não entra.
  Com wrapper do usuário, fontes substituídas, dependência local fora do workspace ou Cargo anterior
  à 1.100, continua valendo a invalidação de fingerprints na troca de árvore, que poupa a unidade com a
  marca de uma worktree. `--manifest-path` do próprio `crates/Cargo.toml` usa o cache como se não estivesse ali. O script pega a
  trava `/tmp/hangar-build.lock` e copia os executáveis para o `crates/target` do checkout na mesma
  trava. O `CP_RUST_SERVER_BIN` roda essa cópia. No `test`, que não gera a biblioteca dinâmica do
  `hangar-auth`, o script a compila antes num `build -p hangar-auth --lib` com o mesmo perfil e target. A trava deixa um build por vez na
  máquina. Dentro dele, com o wrapper das worktrees, o cargo usa um job por GB livre além da folga,
  até o número de núcleos, e o wrapper põe o `rustc` do `hangar_server` numa segunda trava
  (`<trava>.server`): a biblioteca normal e a de teste nunca compilam juntas. Subagente só confere
  (`cargo-pinned check -p <crate>`): na worktree dele, build ou teste do servidor recompila o workspace
  inteiro e segura a fila. Na sessão principal, os testes dos arquivos mexidos rodam uma vez, antes do push; o build, com pedido do dono
  ([motivo](#build-e-teste-na-máquina-do-dono-21122026)). Em sessão de agente, o próprio `cargo-pinned` recusa o segundo
  `check` do `hangar-server` da mesma entrega e o `check` dele com os testes; repete se falhou ou depois do push, e
  `HANGAR_CHECK_AUTORIZADO=<motivo>` libera, só com pedido do dono. Sem o wrapper ou sem `flock`, um job por 9 GB livres além de 2 GB
  de folga (`HANGAR_BUILD_GB_POR_JOB`), entre 1 e o número de núcleos; no `check` e no `clippy` do
  `desktop-native` sem `--bin`, `--bins`, `--tests`, `--all-targets` nem `--profile test`, 2 GB por job ([motivo](#jobs-do-nativo-e-cache-do-servidor-preservado-25122026)). O `MemoryHigh` fica num
  escopo do systemd do usuário igual ao livre menos a folga (mínimo 4 GB), preso à unidade de quem chamou (`BindsTo`) para
  não sobreviver a ela segurando a trava. Escopo que não abre compila de novo sem teto.
  `CARGO_BUILD_JOBS` explícito vence; sem `systemd-run --user` o build roda sem teto. No `test`, a
  trava cobre a compilação, os doctests e a publicação; os executáveis de teste rodam depois que ela
  sai, um por vez, com a mesma prioridade baixa, fora do teto de memória e com prazo de
  `HANGAR_TEST_TIMEOUT` cada (padrão 20m, `0` sem prazo). Estourou: o executável morre, a saída diz
  qual e o script sai com 124. Com o target dividido entre worktrees sem o wrapper delas, os testes
  continuam dentro da trava. O par publicado é o que compilou, mesmo com teste falhando. A troca em
  `~/.hangar/bin` usa o release do target aquecido; o perfil dev não é mais rápido na mudança
  incremental. O `i18n:compile` do core e do app passa por `scripts/i18n-compile.mjs` e pula
  quando entrada e saída batem com o carimbo da última compilação. Evidência em
  [Cache Rust entre worktrees](#cache-rust-entre-worktrees-28112026),
  [Build e teste locais rápidos](#build-e-teste-locais-rápidos-23102026) e
  [Todos os núcleos com o servidor em fila](#todos-os-núcleos-com-o-servidor-em-fila-01122026),
  [Teste fora da trava da máquina](#teste-fora-da-trava-da-máquina-15122026).
- **Temporário grande fica fora da RAM.** No Linux com `/tmp` em tmpfs, o `cargo-pinned test` usa `TMPDIR=/var/tmp`; o
  `mobile/metro.config.js` guarda o cache do Metro em `/var/tmp/metro-cache`, menos no CI. `TMPDIR` já definido vence nos
  dois. [Motivo](#temporários-grandes-fora-da-ram-25122026).
- **Nada depende de onde o cargo guarda os intermediários do target.** Script e teste só contam com
  o que o cargo publica na raiz do perfil (`target/<perfil>/<binário>`) e com o `executable` das
  mensagens JSON. Quem precisa dos intermediários (`podar-target`, `cargo-freshness.sh`, a poda por
  teto do `verificar-local`, `cargo_test_binary`) atende os dois layouts, `deps/` e
  `build/<pacote>/<hash>/`, com um caso de cada no teste. Evidência em
  [Layout do target no Cargo 1.100](#layout-do-target-no-cargo-1100-14112026).
- **Build Rust: testes de integração do `hangar-server` num executável só, e o CI publica com LTO
  só na `main`.** Teste novo entra como módulo de `crates/hangar-server/tests/it/`; teste que
  mexe em estado do processo inteiro (PATH, HOME, TZ, logger global, gancho de pânico) vai para um
  `[[test]]` à parte no `Cargo.toml`. Quem reexecuta o próprio executável monta o nome com
  `exact_name(module_path!(), …)` e confere `assert_ran_one`; filho de `fork` sem `exec` chama
  `close_inherited_fds`; porta que deve recusar vem de `refused_address`; porta que deve ter fechado
  passa por `assert_closed`; lease ou porta reaberta logo depois de solta, por `lease_when_free` ou
  espera com prazo; executável de teste, por `write_executable`. A depuração reduzida vem do perfil
  `dev` do `crates/Cargo.toml`, nunca de variável, e o `hangar-server` pede as mesmas features que o
  resto do workspace: `-p` e `--workspace` têm de dar o mesmo hash. O binário publicado pela `main`
  sai do perfil `dist` (`--profile dist`, em `target/dist/`); a branch, do `release`. O cache tem o
  perfil na chave e só guarda dependências de terceiros (`scripts/podar-target --cache`). Evidência em
  [Build Rust e CI menores](#build-rust-e-ci-menores-09102026).
- **CI do Rust: testar em toda branch, compilar release e publicar só na `main` e no canal `beta`.**
  Nas outras branches o `server.yml` roda só os testes e o `native.yml` só o `check` (build e test
  em debug, Linux); push novo cancela a conferência do anterior. `workflow_dispatch` numa branch
  compila sem publicar. O `publish` do nativo espera o `check`. Trocar o canal é trocar `beta` nos
  dois arquivos. Evidência em
  [CI do Rust: publicar só na main e no canal](#ci-do-rust-publicar-só-na-main-e-no-canal-05102026).
- **O app nativo do Linux compila em `ubuntu-24.04` fixo, e o empacotador recusa binário que peça glibc acima da
  2.39.** O `ubuntu-latest` troca de sistema sozinho, e o binário exige a glibc de onde compila. Subir a imagem é
  mudar também o que o README e a release prometem. O `.deb` e o `.rpm` declaram o que o app e o assistente
  precisam e um Linux recém-instalado não tem (`libxkbcommon-x11`, `curl`, `git`).
  [Motivo](#o-app-do-linux-não-abria-no-ubuntu-2404-02012027).
- **O bloco do MCP `hangar` no `config.toml` do Codex é reconhecido pela TABELA, não só pelos
  marcadores.** O app desktop reescreve o arquivo sem comentários; quem só procura `# >>> hangar`
  anexa de novo, e o TOML com chave duplicada derruba o ChatGPT e o Codex juntos. E só as chaves do
  Hangar mudam, no lugar: o que mais estiver entre os marcadores, ou na própria tabela, é da pessoa e fica.
  [Motivo](#o-codex-grava-dentro-do-bloco-do-hangar-26122026).

### Pacote por versão

Máquina migrada roda de um pacote; as regras do motor `git` acima valem só para o modo
desenvolvedor e para a máquina ainda não migrada. Evidência em
[Pacote por versão em vez de `git pull`](#pacote-por-versão-em-vez-de-git-pull-24102026).

- **Uma versão é uma pasta que nunca muda depois de extraída.** `~/.hangar/versions/<versao>/`
  com `manifest.json` (`version`, `commit`, `channel`, `protocol`, `api`, `os`, sha256
  por arquivo); `~/.hangar/current` aponta para a versão em uso. O pacote não leva Python
  (nem `python/`, nem `backend/`, nem `.pyc`); arquivo a mais dentro da versão faz a reextração
  recusar a pasta (`package_existing_differs`).
- **Dados do usuário moram em `~/.hangar/config/`** (`.env`, `peers.json`, `projects.json`,
  `launchers/`). Quem lê procura lá primeiro e só então em `backend/` (máquina não migrada);
  quem grava grava no caminho que leu. Instaladores e `services-setup.sh` seguem a mesma regra.
- **Serviço e processo longo rodam do caminho real da versão; o que é gravado fora do Hangar
  aponta para o `current`.** Unit e tarefa chamam o lançador estável
  (`~/.hangar/bin/hangar-launcher launch backend`), que lê o `current` uma vez e abre o
  `hangar-server` da versão quando o manifesto diz `boot: direct` (versão sem o campo, inclusive na
  volta, sobe pelo Python). O lançador é cópia do `hangar-server` e a atualização o renova a cada
  versão. A unit nunca desiste (`StartLimitIntervalSec=0`; espera crescente até 10 min só no systemd
  254+, nos mais velhos 10 s fixos) e espera 120 s na parada. Ela é `Type=notify` com `WatchdogSec`
  e `TimeoutStartSec=300` só quando o manifesto da versão diz `boot: direct` e o lançador é igual ao
  `hangar-server` dela; o resto fica `Type=simple`. O servidor avisa pronto quando a porta pública
  atende, antes de preparar as sessões; o `WATCHDOG=1` sai sempre nos 180 s seguintes e depois só é
  retido na quarta rodada de provas falha seguida. Quando ele fica 50 s sem sair, uma thread fora do
  runtime grava onde o servidor está preso (`crates/hangar-stall-trace`), sem mudar o aviso nem o prazo
  ([motivo](#onde-o-servidor-trava-no-linux-27122026)). Se a unit de notify cair numa versão que sobe pelo
  Python (volta da atualização), o lançador avisa pronto e desliga o watchdog. A tarefa do Windows
  religa até 999 vezes; o `scripts/hangar-server-lookup` e todo
  `sys.executable` gravado usam o caminho real. Hooks, atalhos, `plugin-dir`, skills e `⟦HANGAR⟧`
  gravam `~/.hangar/current` sem resolver o link, e toleram a pasta ausente por um instante.
- **O servidor de pé sai por `hangar_server::leave`, nunca por `std::process::exit`.** No Unix o `process::exit` roda os
  encerramentos das bibliotecas com as outras threads vivas, e uma conexão TLS em andamento vira `SIGABRT`
  ([motivo](#a-parada-limpa-terminava-em-sigabrt-27122026)).
- **Hooks e atalhos chamam a cópia dos hooks, que a volta de versão não troca.** No pacote, o
  servidor copia a si mesmo para `~/.hangar/bin/hangar-hooks` (`.exe` no Windows) ao gravar os
  hooks, e é ela que os hooks dos agentes e os atalhos `.cmd` do Windows chamam. A versão anterior
  troca o `hangar-launcher` pelo binário dela, mas não conhece a cópia. A cópia nunca desce de
  versão (`hangar-hooks.version` ao lado). [Motivo](#a-cópia-dos-hooks-sobrevive-à-volta-de-versão-18112026).
- **Instaladores sem Python nem `uv`.** `install.sh` e `install.ps1` não instalam nem exigem
  Python, `uv` ou `uv sync`, e não criam atalho de Python (`hangar-python`, `python3`,
  `hangar-python.cmd`); os antigos ficam (a versão anterior, na volta, usa), e o pacote não leva
  mais a `python/`. Token sem `openssl` (`install-token`, senão o
  `/dev/urandom`; nenhum gerador = a instalação para), nome do Tailscale (`tailscale-dns-name`) e a
  fumaça 7/7 (o `hangar-server` executa) são do `hangar-server`, achado por
  `scripts/hangar-server-command`. Instalação do zero pelo checkout marca os passos com
  `install-package --mark-steps --root <checkout>`; `--update` não marca. O pacote não leva Node
  nem pip; Node é dependência da máquina, garantida por passo de máquina. No `--update` do
  checkout, subcomando que o `hangar-server` achado não conhece (binário anterior ao código) vira
  aviso com o motivo; no pacote e na instalação nova é erro. Sem `python3` 3.10 ou mais novo e com
  a skill `orquestrar`, os instaladores avisam que a orquestração não roda até o PR dela.
- **`backend/` continua no pacote por uma versão, e duas coisas ainda dependem dela.** O lançador
  põe o servidor na `backend/` da versão quando ela existe (a versão anterior, na volta, só acha o
  `backend/.env` da máquina não migrada pelo cwd), senão na raiz. A tarefa do Windows instalada por
  pacote abre em `~\.hangar` (`Pasta` em `install.ps1`), nunca numa pasta de versão, que a limpeza
  apaga; o `Start-HangarTask` troca para `~\.hangar` a pasta registrada antes que não existe ou fica
  em `versions`/`current` ([windows.md](windows.md#tarefa-do-backend-com-a-pasta-de-trabalho-apagada-pelo-pacote-sem-o-python-07122026)).
- **O pacote só sai de commit com o `ci.yml` (job `backend`) e os testes do workflow do servidor daquele
  sistema verdes** (`server.yml` no Linux, `server-windows.yml` no Windows). O `package.yml` publica em `package-latest` (main) ou `package-<branch>`, com o
  índice `package-<canal>.json` por último; sistema não pronto fica com a entrada anterior.
  Dependência sem wheel vira wheel no CI, a partir do sdist conferido por hash.
- **A "Mais recente" da página do repositório é a vitrine `v<versao>` do pacote.** As releases fixas
  (`package-latest`, `native-latest`, `server-latest`, `dist-latest`) são reescritas a cada push e o
  GitHub mostra a data da primeira publicação delas, então a página parecia parada havia meses. O job
  `vitrine` do `package.yml`, só na main, cria a release `v<versao>` quando Linux e Windows estão na mesma
  versão no `package-latest.json`, marcada como mais recente e com o "O que mudou" desde a vitrine anterior,
  e apaga a anterior com a tag dela. As fixas nascem com `--latest=false`; atualização e instaladores
  continuam lendo só elas.
- **Tag de release fixa que o GitHub recusa mover (403) vira aviso, não falha.** Vale para `native-*`, `server-*`,
  `package-*` e `mobile-latest`: os arquivos já subiram, ninguém lê o commit dessas tags, e ela anda na próxima publicação.
  Qualquer outra falha ao mover a tag deixa o job vermelho. A `dist-latest` fica de fora e segue vermelha: o `git describe`
  do servidor lê o commit dela. [Motivo](#403-ao-mover-a-tag-de-uma-release-fixa-31122026).
- **Envio à release fixa se repete quando o GitHub falha.** O `--clobber` apaga o arquivo antes de subir o novo, e uma falha no
  meio deixa a release sem ele. Server, Native e Package tentam cada arquivo até 5 vezes antes de ficar vermelhos, um por
  chamada: repetir o lote apagaria os que já subiram. O Native macOS, o iOS e o psmux ainda enviam uma vez só.
  [Motivo](#500-no-meio-do-envio-do-servidor-01012027).
- **Extração conferida.** O extrator (`crates/hangar-package`) extrai em `versions/<versao>.tmp/`,
  confere o sha256 de cada arquivo e só então renomeia para o nome final, com novas tentativas
  enquanto o sistema diz "em uso"; pasta incompleta nunca tem o nome de versão. No Windows, acesso
  negado ou arquivo em uso durante a gravação ou a conferência recomeça a extração do zero, até 5
  tentativas com 2 s entre elas; esgotadas, a falha segura 24 h e relata. O texto do erro leva a
  causa do sistema, que o `tar` guarda por dentro. Manifesto acima de
  4 MiB é recusado. Pasta existente que não confere é refeita, menos a do `current`.
  [Motivo](#extração-conferida-29122026).
- **Na máquina migrada, atualizar é do Rust (`crates/hangar-server/src/update/`).** Índice →
  download com sha → extração → executor destacado →
  troca do `current` → só os passos `tipo: maquina` → reinício → prova de vida → poda. Os passos
  rodam depois da troca porque os scripts que criam links (`install-hangar-send.sh`,
  `instalar-agentes.py`) só apontam para o `current` quando ele já é a pasta deles. Falha antes da
  troca não muda nada; passo que falha devolve o `current` sem reiniciar, menos quando o
  servidor no ar já não é o de antes (o `install.ps1 -Update` reinicia): aí devolve e reinicia,
  como a falha no reinício. A prova
  é o `/__hangar_server/health` com o `protocol` e o `commit` do manifesto novo e pid diferente:
  o Python sozinho na porta reprova. Ficam a versão em uso e a anterior; a poda pula pasta com
  processo vivo e apaga por `rename` para `versions/.trash-*`. A verificação automática roda de hora
  em hora, sem `git`.
- **Reinício do Windows preso depois de o backend subir não desfaz a versão** (`update/restart.rs`).
  O `windows-tasks.ps1` pode não terminar mesmo com a linha `hangar-tarefa: hangar-backend … porta=sim`
  (WMI lento no resto do script ou na saída do PowerShell). Estourado o `STEP_TIMEOUT` com essa linha, o
  reinício conta como feito, o diário ganha `rust.update_restart_stuck` e a prova de vida decide;
  sem ela, segue falha. A rodada ainda espera o prazo inteiro antes de seguir. O motor `git` segue a mesma
  regra no prazo de 180 s dele (`git_engine/system.rs`), com a resposta do servidor conferida depois.
  O `taskkill /T` do prazo estourado continua sem prazo: cortado, o PowerShell preso seguiria dono do
  mutex e a volta seria recusada. Origem: relatório
  `hfzeswsq` (08/12/2026), servidor novo de pé por 16 min e desfeito pela volta.
- **A atualização automática espera a máquina parar** (`update/periodic.rs`, `busy_now`): sessão
  trabalhando, fila com mensagem esperando ou entrega sem prova adiam o tique, que reconfere a cada
  5 min. Depois de 24 h adiada nada mais segura, com aviso no log. A entrega sem prova também solta,
  mas conta as 24 h dela, da primeira vez que apareceu (`uncertain` em `tick_held`), e não do adiamento
  que começou por outro motivo: a desistência de 180 s normalmente a resolve antes, mas não roda com o
  campo ocupado (placeholder de colagem, rascunho), e sem teto a máquina nunca atualizava. O motor `git` usa a mesma regra.
  Origem: relatório uedvxrgb (11/11/2026); o teto da entrega sem prova, decisão de 12/11/2026.
- **Rodada de outra vida do servidor que parou antes da troca é `update_interrupted`, não abandonada.**
  O `for_screen` compara o `ts` gravado com o nascimento do processo do servidor: gravado antes, com
  `passo` 0 ou etapa `baixar`, a máquina ou o servidor parou no meio e nada foi trocado. Esse código
  não segura a atualização automática por 24 h nem sai como relatório automático; a telemetria o conta.
  Desta vida, ou já na troca, segue `update_abandoned`.
- **Índice da release que a rede não entregou (`update_index_unreachable`: 5xx, prazo, conexão caída)
  também não segura nem sai como relatório** (`update::is_harmless`). Nada foi baixado nem trocado, e o
  tique seguinte lê o índice de novo antes de lançar; a telemetria o conta. Índice ausente (4xx) ou fora
  do formato segue `update_index_unavailable`, que segura e sai como relatório: é a publicação quebrada.
  Origem: relatório `hnzvgu7k` (10/12/2026), um 504 do GitHub nas três tentativas segurou a
  atualização automática da máquina por 24 h.
- **Pacote que a rede não entregou (`update_download_unreachable`: 5xx, 408, 429, prazo, conexão caída
  no meio do corpo) tenta de novo duas vezes dentro do mesmo prazo e, se ainda falhar, também não segura nem sai
  como relatório** (`update::is_harmless`). Nada foi extraído nem trocado. Pacote ausente (outro 4xx) segue
  `update_download_failed`, que segura e relata, e a 3ª queda seguida (`quedas_download` no estado) também
  vira `update_download_failed`, para link lento demais para o prazo ou proxy que sempre corta não repetir
  toda hora sem aviso. Origem: relatório `jxfj4bvf` (17/12/2026), `error
  decoding response body` no meio do download segurou a atualização automática de uma máquina Windows por 24 h.
- **Reinício que o WMI do Windows não deixou começar (`update_restart_wmi_unavailable`) também não
  segura nem sai como relatório, e a volta não reinicia nada.** O `windows-tasks.ps1` não lê os
  processos do backend, ou acha ocupada a trava `Local\HangarInstall` (instalação ou recuperação em
  andamento) ou a `Local\HangarRestart-hangar-backend`, imprime `hangar-reinicio: recusado antes de parar` e sai sem parar processo
  algum. Com essa linha, a volta só devolve o `current` e confere que a versão anterior, que nunca
  caiu (o mesmo processo), responde; a rodada seguinte tenta de novo e a telemetria o conta. Se ela
  não responder, a volta reinicia como sempre e a falha é `update_restart_failed`, que segura e
  relata. A 3ª recusa seguida (`recusas_wmi` no estado) também vira `update_restart_failed`, ainda
  sem reiniciar: sem o teto, o WMI parado de vez baixaria e trocaria a versão toda hora sem aviso.
  Origem: relatório `ayg26f6m` (14/12/2026), o WMI parado na máquina segurou a atualização por 24 h;
  a trava ocupada, relatório `3n5hmoju` (18/12/2026), com o instalador ainda rodando uma hora depois
  de o servidor subir.
- **Passo de máquina tem de funcionar com a versão anterior**: a volta não o desfaz. Script,
  skill, hook e atalho chegam com o pacote e deixam de ser passo.
- **Integração de tipo novo não sobrevive à volta de versão.** A versão anterior recusa o
  `integrations/config.json` inteiro quando uma integração usa transporte ou login que ela não
  conhece (`RegistryError::Corrupted`): todas somem da tela até atualizar de novo, sem nada apagado.
  Antes de voltar, apague a integração nova ou tire a entrada dela do `config.json`.
  [Motivo](#integração-de-tipo-novo-e-a-volta-de-versão-15122026).
- **Modo desenvolvedor: o `current` aponta para um checkout sem `manifest.json`.** Atualizar é
  `git pull --ff-only` na branch dele e reiniciar, sem recompilar; árvore editada, sem upstream ou à
  frente recusa com o motivo. O laço automático do Python segue no motor `git` ali, e o executor do
  Rust recusa rodar junto (`OtherEngine`). Depois da migração, `hangar-server dev-mode on <checkout>`
  liga e `off` volta para a versão instalada mais nova deste sistema (sem nenhuma, recusa), com a troca,
  o reinício e a prova do atualizador; servidor que não sobe faz o `current` voltar. O checkout não
  tem `bin/`: o Rust vem do `~/.hangar/bin`, atualizado pelo `app.rust_release` do venv do checkout
  antes da troca no `on` e depois do `git pull` de cada atualização; falha é aviso e não para nada.
- **A migração (`hangar-server migrate-package`) roda uma vez, fora do serviço, e se desfaz.**
  Checkout editado, com arquivo novo, fora da `main` e da `beta`, sem upstream ou à
  frente vira modo desenvolvedor; o resto vira pacote do canal da branch
  (`beta` → `package-beta`, `main` → `package-latest`). Ela para o backend antes de mover os
  dados, registra cada efeito (`~/.hangar/migration.partial.json`, depois `migration.json`), desfaz
  tudo se falhar antes da prova e recusa rodar dentro do cgroup ou do Job do backend. `--undo`
  reaponta tudo para o checkout, que nunca é apagado.
- **Instalação nova no Linux é pelo pacote; `--dev` é pelo git.** O `bootstrap.sh` baixa o
  `hangar-server` da `server-<canal>` (sha256 do `server-latest.json`), roda `hangar-server
  install-package --channel <canal>` e depois o `install.sh` do `current`. O `install-package` reusa o
  download da migração, copia o `bin/hangar-server` do pacote para o lançador e grava a marca
  `migration.json` (pacote, sem checkout) antes do `current`; recusa (4) com `current`, migração,
  checkout anotado ou unit já no lugar, e sai 3 sem pacote para o sistema, quando o bootstrap segue
  pelo git. Antes de baixar o `hangar-server`, o bootstrap lê o `package-<canal>.json`: 404 ou sem
  entrada do sistema segue pelo git com o motivo, outra falha para; o `hangar-server` antigo da
  `server-<canal>` não tem o `install-package`, e o binário recusa subcomando desconhecido (código 2)
  em vez de subir como servidor. O bootstrap também recusa checkout do Hangar na pasta padrão e, com o pacote no lugar,
  qualquer entrada pelo git (o caminho é o `dev-mode on`). O `install.sh` com `manifest.json` e sem
  `.git` pula git e binários Rust, grava o `.env` em `~/.hangar/config` e, só ao chegar ao fim,
  registra os passos como aplicados (`install-package --mark-steps`, malformado vira aviso). Marca
  só com `HANGAR_FRESH_PACKAGE=1`, que o bootstrap põe quando o `install-package` acabou de criar a
  instalação; rodar o bootstrap de novo numa instalação existente não marca nada, e o passo que
  falhou numa atualização continua pendente para o Atualizar. O
  `--dev` grava `~/.hangar/dev-requested`; a migração lê isso como modo desenvolvedor e o apaga.
- **No Windows é o mesmo fluxo, pelo `bootstrap.ps1`, com as opções por variável** (`irm | iex` não
  tem argumento): `$env:CP_CANAL='beta'` é o `--beta`; `$env:CP_DEV='1'`, `$env:CP_DESTINO` e o
  `-Destino` do app são o git. O sha256 do `hangar-server.exe` vem do `server-latest.json` e é
  conferido por `Get-FileHash`; https nunca segue redirecionamento para http. O `install-package`
  recusa (4) também com a tarefa já gravada (`%LOCALAPPDATA%\hangar\hangar-backend.vbs`). O
  `install.ps1` do pacote pula `rust_release` e o hook de `git pull`; marca os passos com `install-package --mark-steps` depois da fumaça, com a mesma
  condição do `HANGAR_FRESH_PACKAGE`. Todo download do `bootstrap.ps1` tem teto total (o
  `--max-time` do curl), não só por leitura. A barra de status do
  Claude chama a cópia dos hooks (`~/.hangar/bin/hangar-hooks`), nos dois sistemas.
- **O `hangar-server` do bootstrap vem compactado e continua de onde parou, nos dois sistemas.** O manifesto da
  `server-<canal>` traz o nome do `.gz` em `gzip`, campo raso (o `bootstrap.sh` lê a entrada por grep até a primeira
  chave que fecha); sem ele, baixa o binário cru. O sha256 é sempre o do binário aberto. Desiste depois de 3 tentativas
  seguidas sem receber nada (60 s sem dados; no Windows, até 5 min pela resposta) ou de 1 h no total, com o código
  `download-parado` e quanto baixou; recusa do servidor não se repete, menos o 404, que a publicação causa ao trocar o
  arquivo. sha256 que não confere espera 20 s, relê o manifesto e baixa de novo uma vez, porque a release é reescrita a
  cada push. O `install-package` tem 1 h para o pacote, mas recomeça do zero a cada queda, em até 3 tentativas. [Motivo](#download-da-instalação-em-conexão-lenta-31122026).
- **No assistente do app nativo, o pacote em `~/.hangar/current` vence a pasta de trabalho do serviço**
  (`setup/local.rs::pick`). A migração no Windows troca só o `.vbs`: a tarefa segue com a pasta do clone, e
  escolher o clone faz o bootstrap recusar toda tentativa. Conferência interrompida procura a instalação de novo
  ao reabrir. Origem: relatórios de instalação de 18 e 21/12/2026, 11 recusas na mesma máquina.
- **Git e ripgrep são opcionais no 1/7 do `install.ps1`: não usam `Instale`**, cuja pendência para a
  instalação no portão, e o `-Update` não os instala. Falha do winget fica como aviso e item pendente.
  Origem: relatório de instalação de 17/12/2026.
- **Máquina no pacote: o que os instaladores gravam fora do Hangar aponta para o `current`.**
  `install-claude-wrapper.sh` e `install-hangar-send.sh` trocam a própria raiz pelo
  `~/.hangar/current` quando ele é a pasta de onde rodam ou quando `~/.hangar/migration.json` diz
  `"mode": "package"`, também rodando de um checkout. No Linux e no macOS o servidor abre o Codex
  pelo `current/scripts/hangar-codex-tui`, e não pelo nome no PATH. Ver
  [a entrada](#links-que-voltaram-ao-checkout-depois-da-migração-31102026).

## A parada limpa terminava em SIGABRT (27/12/2026)

O teste `b25_b26_sigterm_stops_in_order_and_the_next_boot_counts_nothing` falhou uma vez na `main`: o servidor recebeu o
`SIGTERM` e não saiu com sucesso. Repetir subida e parada no CI, 12 servidores ao mesmo tempo, reproduziu: 5 `SIGABRT`
em 29 mil vidas com o binário publicado (e nenhum em outras 39 mil, noutra máquina do CI) e 3 em 27 mil com o de
depuração.

O despejo de memória mostrou a thread principal dentro do `exit` da libc e uma do Tokio no meio de uma negociação TLS,
em `RAND_bytes` → `tree_jitter_initialize` → `abort`. A `aws-lc` 0.45 registra um encerramento que libera o gerador de
números aleatórios do processo; a thread que pede o primeiro número depois disso aborta. A parada já estava gravada, então
a subida seguinte não contava queda, mas o systemd via o serviço cair por sinal.

A saída passou a ser `_exit`, que não roda esses encerramentos. Diário, telemetria e marca de vida são gravados antes, e o
log não tem buffer. No Windows o `process::exit` chama o `ExitProcess`, que não passa pelo `atexit` do programa.

## Onde o servidor trava no Linux (27/12/2026)

Na telemetria de 21 a 27/12/2026, o systemd encerrou o servidor 43 vezes por falta de aviso, em 3 máquinas de Linux, sem
nada que dissesse onde ele estava: a tarefa que avisa mora no runtime que travou, e o diário dela também parava.

O despejo de memória de uma dessas quedas (26/12, versão 16956) mostrou uma thread do Tokio executando e as outras
esperando. Enquanto essa thread não larga a tarefa, ninguém atende relógio nem rede, então nem o aviso sai. Ela estava em
`codex_setup/skills.rs` (`reconcile`), comparando a mesma skill em `~/.claude/skills` e `~/.agents/skills` com as duas
pastas inteiras carregadas na memória; ali a skill tinha 10 GB. Vale para essa queda; as outras não têm despejo.

Daí o registro `server_stalled`: uma thread comum mede o tempo desde o último aviso e, com 50 s dos 60 do prazo, olha as
threads do runtime por 1 s, pede a pilha de cada uma por `SIGURG` e grava a da mais ocupada, só em endereços do próprio
binário. O aviso, a carência e a tolerância não mudaram. Um registro por parada. As threads de `spawn_blocking` têm o mesmo
nome das que atendem o runtime: com ele todo parado e uma leitura longa em andamento, a mais ocupada pode ser a da leitura.
O log local traz as três primeiras, com quanto cada uma executou ou esperou o disco.

**Ler o endereço.** O binário publicado não tem símbolos. Com o `hangar-server` da mesma versão, o lugar sai dos textos
de pânico da função que contém o endereço: `objdump -d` nela, e cada `lea` para `.data.rel.ro` aponta um
`Location` (arquivo e linha). O arquivo da versão some do CI em cerca de um dia; a pasta `~/.hangar/versions` das máquinas
guarda as últimas. Binário de uma versão vizinha serve se um deslocamento único casar as chamadas da pilha.

## Porta do front e página antiga depois da retirada da tela (26/12/2026)

Revisão do código depois da [retirada da tela web](frontend.md#a-tela-web-foi-removida-25122026); nenhuma destas falhas foi
reproduzida numa máquina.

- **Página instalada no navegador.** A tela registrava `/sw.js` no escopo `/` e guardava os arquivos. Com 404 ali o navegador
  mantém o worker registrado, e a página antiga abria para sempre. O worker novo apaga os caches, tira o registro e recarrega as
  páginas abertas, sem a âncora do endereço: as telas eram `#/…`, e navegar para a mesma âncora não recarrega.
- **5173 fixa.** O `vite.config.ts` tinha `port: 5173` com `strictPort`, e o `CP_FRONT_PORT` só montava o QR (`6af6076ff`). Com
  um Caddy na 8080 repassando para a 5173, o servidor tentava a 8080, que é do Caddy, e aposentava o serviço da 5173. O sinal é o
  serviço no disco ou a cópia guardada. A máquina com `~/.hangar/current` fica de fora: nela o servidor já atendia o `CP_FRONT_PORT`.
- **Segundo servidor.** Aberto à mão noutra porta com a mesma HOME, ele abria a porta do front e aposentava o serviço da máquina.
- **QR.** O servidor atende a 5173 e a `CP_PORT`, mas o firewall só libera a segunda: o aparelho novo não conectava.
- **Volta da migração.** O checkout parado antes da retirada tem um servidor que não atende a porta do front sem o `current`:
  sem o serviço, a volta a deixaria sem ninguém.

**Fica de fora:** o checkout com `CP_FRONT_PORT` diferente de 5173 que migra para o pacote passa a atender só a do `.env`; e, no
Windows, o `install.ps1 -Update` tira a tarefa e o `.vbs` sem guardar cópia, então ali só sobra o `.env` como sinal.

## Tela web desligada por padrão (25/12/2026)

Jefferson decidiu que o uso é só pelo app do computador e pelo do celular, e que a tela web (`frontend/`) sai em
duas etapas: primeiro desligada por padrão e fora dos textos, depois removida, quando o app do Android estiver
aprovado na loja.

Telemetria de 27/11 a 25/12/2026, 50 máquinas: 4 tiveram uso claro da web, nenhuma depois de 15/12; o app do computador
apareceu em 42 e o do Android em 18. Só entra quem manda telemetria, e 6 máquinas tiveram cliente não identificado.

Quem nunca escolheu tem a tela desligada ao atualizar; quem gravou `web_ui: true` continua com ela. Com a tela desligada
a atualização não baixa os arquivos: por isso ligar os baixa antes de gravar a escolha, senão a raiz
responderia 404 com o interruptor ligado. No checkout não há o que baixar, e a recusa pede
o build. No checkout, um build antigo já presente é servido como está até a próxima atualização.

O serviço antigo do front na 5173 (`hangar-frontend`) não é removido: ele também repassa a `/api`, e há `tailscale serve` e
celular pareado apontando para ele. Continua no ar com o último build, que nada atualiza com a tela desligada. Isso mudou quando
[a tela foi removida](frontend.md#a-tela-web-foi-removida-25122026).

## Temporários grandes fora da RAM (25/12/2026)

- **O caso.** No notebook de 23 GB com `/tmp` em tmpfs, o `df` mostrou 9,3 GB usados em 24/11, 9,7 em 26/11, 7,1 em
  02/12 e 12 GB (97%) em 22/12, com 15 a 21 GB de swap. Em 22/12, 1,2 GB eram do `metro-cache` e 1,2 GB de uma
  `hangar-it-outside-*` com o binário de teste de 17/12.
- **Cópia do servidor nos testes.** O `install_root.rs` copiava o binário debug (1.100.140.552 bytes) para uma pasta por build
  que nunca saía. De btrfs para tmpfs não há hard link nem reflink, e a cópia ia inteira para a RAM. Agora ela sai com o
  teste, uma por teste (são dois). Em `/var/tmp` no mesmo btrfs o reflink funciona (`cp --reflink=always` a partir de
  `/home`, com um arquivo pequeno), e a cópia divide os blocos com o original. Podar as pastas antigas pela data foi
  descartado: outra worktree podia apagar a cópia na hora em que o teste a reusava.
- **Cache do Metro.** O Expo grava em `os.tmpdir()/metro-cache`. O `metro.config.js` troca o `TMPDIR` do processo antes de
  montar a configuração. Trocar só o `cacheStores` foi descartado: o `@expo/metro-config` 57.0.12 tem formato binário próprio,
  e fora do `os.tmpdir()` o `expo start --clear` apaga na hora, pasta por pasta, um cache que outra worktree pode estar gravando.
  No CI o cache segue no lugar padrão, de onde o workflow pode guardá-lo.
- **Medido.** Os 7 testes de `install_root.rs` pelo `cargo-pinned test`, com `/tmp` em tmpfs: antes, o `/tmp` cresceu 1.101 MB
  e a cópia ficou lá; depois, terminou do mesmo tamanho e nada sobrou em `/var/tmp`. No Metro, foi conferido só que a configuração passa o
  `os.tmpdir()` para `/var/tmp`.
- **Limites.** Só o `cargo-pinned test` troca o temporário: no `cargo` direto a cópia passa pelo `/tmp` enquanto o teste roda.
  As sobras antigas do `/tmp` saem no reinício ou apagadas à mão.

## Espera do CI sem laço de `sleep` (25/12/2026)

- **Medido.** Nas sessões de agente de 23/11 a 25/12/2026, 89 esperas de CI escritas à mão somam 15,1 h. Em 17 delas
  um check falhou no meio e o agente só soube 98 s depois (mediana; máximo de 746 s), porque a espera ia até o último
  check.
- **A regra.** O `--fail-fast` do `gh pr checks --watch` sai na primeira falha, e em segundo plano a sessão não fica
  presa ao comando. O `gh run watch` não tem essa opção: só volta com o run inteiro concluído, e por isso fica para o
  run avulso. A skill `pr-review-auto` continua sendo o caminho do PR acompanhado, porque também traz as conversas do
  CodeRabbit.

## Build e teste na máquina do dono (21/12/2026)

- **O caso.** Os agentes compilavam e testavam o `hangar-server` a cada etapa, também em subagente, e seguravam
  a fila única da máquina enquanto as outras sessões esperavam. O dono pediu mais de uma vez para parar.
- **Por que continuava.** O `AGENTS.md` proibia o teste sem pedido, mas trazia `cargo-pinned build -p hangar-server`
  como comando do dia a dia, punha o `check` entre o proibido e dizia que a verificação da tarefa era o uso real,
  que obriga a compilar. Cada agente seguia um trecho.
- **A regra de 21/12.** Sem pedido na mensagem do turno, só o `check` do que mudou, uma vez, no fim. Build e testes
  ficavam com o CI do PR.
- **Testes focados sem pedido (22/12/2026, pedido do Waldir).** Os testes dos arquivos que a entrega mexeu rodam uma
  vez, antes do push, num comando só; o que falhar se corrige e só ele se repete. O que prendia a fila era repetir a
  cada mudança, e isso continua fora: antes do push, teste só para reproduzir defeito relatado ou a pedido. Suíte
  inteira, de crate ou de pacote, `scripts/verificar-local`, build e subir servidor ou app seguem no CI ou com pedido,
  que vale para aquele turno; o agente não oferece compilar.
- **Autorização vale na conversa (01/01/2027, pedido do dono).** A trava exigia a palavra "compila" em cada mensagem e
  recusava até o "A" numa opção que dizia "compilo o app". Agora contam o pedido, a opção escolhida que fala em
  compilar e o "pode" à pergunta, por 12 h naquela conversa ou até ele recusar. Substitui o "vale para aquele turno"
  acima; subagente continua sem compilar.
- **O check do servidor ganhou trava (22/12/2026).** A regra "uma vez, no fim" só estava escrita: uma sessão fez 14
  checks numa manhã, 8 com o `hangar-server`, e com `--tests`, que compila o servidor duas vezes. A trava fica no
  `cargo-pinned`, e não no hook de um agente, para valer em qualquer agente e na máquina de quem mais trabalha no
  projeto. Entrega é o que há entre dois pushes da branch: o registro guarda a branch e o commit dela no `origin`. O
  terminal de uma pessoa não é limitado, nem o teste filtrado. O `cargo` chamado direto escapa.
- **O que fica descoberto.** O CI do PR não roda Rust nem PowerShell no Windows (só no push da `main` e da `beta`)
  nem os `scripts/test-*` que só o `verificar-local` chama. O autor escreve isso no PR quando o diff toca neles.

## Integração de tipo novo e a volta de versão (15/12/2026)

O Slack pelo app do Hangar grava a integração com `transport: builtin` e `auth: oauth_hangar_app`.
A versão anterior lê o `config.json` com tipos fechados e valida o arquivo inteiro de uma vez
(`crates/hangar-integrations/src/registry.rs`, `read_unlocked`): um valor que ela não conhece vira
`RegistryError::Corrupted` e nenhuma integração carrega. Já era assim para qualquer tipo novo; o
Slack só foi o primeiro a cair nisso numa volta de versão. A escrita lê antes de gravar, então a
versão antiga não sobrescreve o arquivo, e atualizar de novo devolve tudo. Para voltar e manter as
outras integrações: apagar a integração nova antes, ou tirar a entrada dela do `config.json` à mão.

## A cópia dos hooks sobrevive à volta de versão (18/11/2026)

Na DELPHI-02, depois de atualizar para a versão sem Python e voltar para a publicada (0.1.0.10869), a
versão antiga trocou o `~/.hangar/bin/hangar-launcher.exe` pelo binário dela. Os hooks gravados pelo
lançador (`state-hook`, `nav-hook`) passaram a sair 2 ("subcomando desconhecido"), e o do
`UserPromptSubmit` pedia ao modelo que avisasse a pessoa a cada mensagem. Os atalhos
`hangar-send.cmd`, `hangar-conta.cmd` e `hangar-mcp-headers.cmd` chamavam o
`current\scripts\hangar-server-lookup.cmd`, que a versão antiga não tem, e o `hangar-codex-tui.cmd`
chamava um `codex-tui` que o binário antigo não conhece. Atualizar de novo consertava tudo. A cópia
`hangar-hooks` tem nome que versão anterior não conhece, então fica; e só versão igual ou mais nova a
troca, para a volta entre duas versões que já a têm não perder subcomandos.

## Links que voltaram ao checkout depois da migração (31/10/2026)

Motivo: numa máquina migrada em 27/10, o Codex parou de abrir depois da atualização de 31/10 com
`o terminal fechou logo depois de abrir`. Na mesma rodada do motor `git`, o passo
`2026-10-24-pacote-por-versao` apontou os links para o `current` e, 300 ms depois, o
`2026-10-26-instalacao-no-macos` rodou `./scripts/install-claude-wrapper.sh` de dentro do checkout
e devolveu ao checkout os links de `~/.local/bin`, as skills, os agentes e o bloco do shell. O
checkout parou ali, e o servidor novo passou `--config` a um `hangar-codex-tui` que não conhecia o
argumento: o lançador saiu com erro de uso e o pane morreu ao nascer. A causa é o motor `git`
(`backend/app/atualizacoes.py`) continuar a rodada do checkout depois do passo de migração; a
correção dele é no Python e ficou para quando for autorizada. Os instaladores se defendem por
conta própria, e o servidor deixa de depender do PATH. O passo
`2026-10-31-links-do-pacote` repara as máquinas nesse estado. A prova é
`scripts/test-install-hangar-send.sh`, que roda os dois instaladores a partir de um checkout numa
máquina migrada.

## Pacote por versão em vez de `git pull` (24/10/2026)

Motivo: em 24/10 a DELPHI-02 e o PC do Rafael pararam com versão misturada, código Python de um
commit com binário Rust de outro. Com o pacote, código, Python e binários saem juntos do mesmo commit
testado, e a troca é um apontador. Decisões do Jefferson no mesmo dia: Python embutido; Linux e
Windows juntos, macOS depois; tela web opcional; quem desenvolve continua editando (modo
desenvolvedor); atualizador no Rust; versão `VERSION` + número de commits. Plano:
`docs/superpowers/plans/2026-10-24-pacote-por-versao.md`.

Medido nas provas de base (Task 1, Linux e DELPHI-02):

- **Python embutido.** `python-build-standalone` `20261021`, CPython 3.14.9: no Linux exige no
  máximo `GLIBC_2.17`, dentro do alvo 2.28 (`manylinux_2_28`, o mesmo do `hangar-server`). Das 55
  dependências do `backend/uv.lock`, só `http-ece==1.2.1` não tem wheel; é Python puro, e o CI gera o
  `py3-none-any` uma vez. `import app.main, app.api` sobe no Python embutido com `HOME` vazio.
- **Pasta por link.** No Windows um processo vivo carrega pela junction o código da versão nova; no
  Linux o prefixo do Python é resolvido, mas `PYTHONPATH` e filhos lançados por `sys.executable`
  seguem o link. Por isso serviço, lançador e todo `sys.executable` gravado usam o caminho real.
- **`resources/` vai na raiz do pacote**: `transcribe.py` o lê na importação.
- **Node fica na máquina** (`hangar-preview`, `folha`; a statusline do Claude é o subcomando
  `claude-statusline` desde 01/12/2026, sem Node); a aceitação "sem `git`,
  `uv`, `npm` ou `winget`" não inclui o Node. Máquinas em `SERVE=preview` (esta e a VPS) viram modo
  desenvolvedor, sem mudar endereço nem o que o navegador guardou; a VPS segue no `deploy.sh`.

Medido ao montar o pacote (Task 6):

- **Tamanho do pacote de Linux: 123 MB** com o Python `install_only_stripped`, contra 216 MB com
  símbolos. O de Windows também monta no Linux (`uv pip install --python-platform`).
- **Teto do manifesto (4 MiB).** Só a `terminfo` do standalone eram 2871 arquivos e levavam o
  manifesto acima do teto; `include/` e `share/` do Python saem do pacote, porque o backend não os usa.
- **pip fora.** O pacote não instala nada em tempo de execução; o pip do standalone é removido.
- **`.pyc` em `unchecked-hash`.** Rodando o pacote, o Python gravou `__pycache__` dentro de
  `versions/<v>/`, e a reextração caiu em `package_existing_differs`. Com os `.pyc` prontos e
  listados no manifesto, o Python só os lê. O `PYTHONPYCACHEPREFIX` que o lançador punha saiu: com
  ele, o Python ignorava esses `.pyc` e recompilava o backend e a biblioteca padrão no cache.
- O extrator aceita o pacote montado, e `import app.main, app.api, http_ece` sobe com `HOME` vazio.

Atualizador (Task 7): `cargo test -p hangar-server update` com 61 testes da lib, 1 e 9 de integração;
tela web, 11. No Windows o comportamento foi só raciocinado.

**Medição da Task 11 pendente.** Faltam as provas reais: atualizar pelo app esta máquina (modo
desenvolvedor) e uma máquina Linux em pacote; migrar e atualizar a DELPHI-02 em pacote, com falha
forçada no reinício (volta inteira, Rust de pé, sessões com e sem terminal reportando); máquina sem
tela web atualizando sem baixar o `dist`, com Expo e nativo funcionando. Também falta o Step 3 da
Task 6 (`gh workflow run package.yml` publicar os dois sistemas e o pacote de Linux subir num
contêiner sem Python, uv e Node). O passo `docs/atualizacoes/2026-10-24-pacote-por-versao.md` só
entra na `main` depois dessa prova: um passo na `main` roda em toda máquina no próximo Atualizar.

## App nativo na atualização do servidor (21/10/2026)

Atualizar várias máquinas precisa trocar também o arquivo do app nativo em cada uma: o botão do
app aberto só alcançava a própria máquina. O motor agora chama `install-native.sh` ou
`install-native.ps1`, sem o instalador completo, depois da prova de vida do servidor e antes de
concluir a atualização. A marca `~/.hangar/native/release.json` sem `sem_build` evita instalar app
em quem não o usa; só a main entra porque esses scripts leem `native-latest`.

Os scripts não conferem `requires_api`. Por isso o motor lê o manifesto e consulta, com a
credencial do dono, `/api/client-api` no loopback da porta atualizada: API desconhecida ou menor
que a exigida apenas registra o motivo no diário e conserva o app. Manifesto sem `requires_api`
e servidor antigo com 404 valem API 1, pelo contrato existente. Falha do script, inclusive prazo
de 900 s excedido, entra em `estado.avisos` e conserva `ok=True`: o servidor já está atualizado,
e voltar seu código por causa do app quebraria a ordem servidor → app.

Limite desta guarda: o script baixa o manifesto novamente. Se `native-latest` for republicada
entre a conferência do motor e essa leitura, a oferta instalada pode exigir outra API. Fechar
essa janela exige que o script use a mesma oferta conferida; os scripts não mudam nesta Task.

O app aberto continua com a imagem anterior até ser reaberto. Se o motor morrer nas etapas
`reiniciar` ou `nativo`, o backend novo mantém a prova de pid diferente e `commit_para`, conclui o
servidor como atualizado e acrescenta o aviso do app não confirmado. Não tenta instalar de novo
dentro da leitura de estado. A conferência real na DELPHI-02 não pôde ser feita nesta execução:
`ssh delphi-02` respondeu `No route to host`; nem a presença do checkout foi confirmada.

## Restarting the backend.

No `--reload` (it holds SSE + watchfiles). `pkill -f app.main` can match your
  own shell; SIGTERM can hang on an open SSE connection. Kill `-9` the pid bound to the port and relaunch
  detached (`setsid`).

## Instalação seletiva dos workspaces

Registro trazido do `CLAUDE.md` em 11/09/2026. O comando web, no CI e nos instaladores, é
`npm ci --workspace=@hangar/core --workspace=frontend`. O EAS Build detecta o monorepo pelos
`workspaces` da raiz; retirar `mobile` fazia o envio conter só o app, deixando
`@hangar/core` (`file:../packages/core`) como link quebrado. Reproduzido com
`git archive HEAD mobile` e `npm install` em pasta isolada: a instalação saía 0, mas o bundle
falhava com `Cannot find module '@hangar/core'`.

Na medição registrada, a instalação seletiva incluiu 170 pacotes, contra 167 quando o app
estava fora dos workspaces. O lock da raiz passou de 7617 para 14348 linhas porque descreve
todos os workspaces; isso não significa instalar React Native no caminho web. Para desenvolver
o app, `npm install` dentro de `mobile/` usa seu lock próprio. O `metro.config.js` declara
`watchFolders`/`nodeModulesPaths`, e o `react-dom` dos testes acompanha a versão de `react`.

## Quem serve a interface é o BACKEND, e o `frontend/dist` chega pronto do CI.

Duas mudanças de
  25-29/08/2026 que andam juntas, e as duas têm o mesmo antônimo: uma máquina de quem usa não
  compila nem serve nada além do necessário.
  - O backend monta o `frontend/dist` na raiz (`api.py`, `_UIStatic`), então o `vite preview` num
    serviço à parte era um SEGUNDO servidor para o mesmo arquivo. Instalação nova não registra mais
    esse serviço — no Linux o `services-setup.sh` já decidia assim; o `install.ps1` passou a seguir.
    Quem **já** tem o serviço fica com ele: trocar a porta muda a ORIGEM, e origem nova é
    `localStorage` vazio (`cp_servers` com os tokens, tema, layout do canvas). Ninguém perde
    configuração por causa de um `git pull`. O que decide é a existência da unit/tarefa, nunca uma
    pergunta nova.
  - `CP_FRONT_PORT` deixou de ter `5173` cravado como default (`config.porta_do_front`): vazio = a
    porta do próprio backend. Com o serviço do front fora, o QR e o painel de alcance apontavam para
    uma porta onde ninguém escuta — foi o `Rede local … não respondeu` do painel. Quem mantém o
    preview tem o `5173` **gravado** pelos instaladores, e é isso que preserva a origem dele.
    O firewall também segue essa decisão: a 5173 só é liberada quando há serviço de front.
  - O `ci.yml` publica `frontend-dist.tar.gz` + `frontend-dist.sha` na release fixa `dist-latest` a
    cada push na main, e os instaladores baixam de lá **só** quando o `.sha` bate com o `HEAD` e o
    `frontend/` não está editado. Não bateu (CI ainda compilando), sem rede, ou tar quebrado → build
    local, como sempre foi. `tar.gz` e não zip porque o Windows 10+ traz `tar.exe` — um comando só
    nos dois instaladores. O `npm ci` **continua** para quem mantém o preview, que precisa do
    `node_modules`.
  - **Os dois gates dos instaladores perguntam pelo `packages/` junto do `frontend/`, e essa
    palavra é a única coisa que os separa de servir tela velha** (09/09/2026, quando os 46
    arquivos saíram de `frontend/src/lib` para `packages/core`). A tela passou a ser buildada a
    partir de DUAS árvores, e os dois gates ainda perguntavam por uma:
    - *Precisa rebuildar?* (`install.sh`, por mtime) — `find frontend/src …` não olhava o core, e
      um `git pull` que mexesse só em `api.ts`/`format.ts` respondia "já buildado e atualizado",
      servindo o dist velho, calado. Reproduzido em sandbox: com o core alterado, a lista antiga
      diz "já buildado" e a nova diz "precisa rebuildar". Hoje o `find` leva `packages/core/src`.
    - *A pessoa está editando o front?* (`install.sh` e `install.ps1`, por `git status
      --porcelain`) — cego para o core, ele baixava o dist do CI **por cima** de uma edição local
      em `packages/` e apagava da tela o que ela estava escrevendo. Efeito oposto ao de cima, mesma
      causa. Hoje o pathspec é `-- frontend packages`; em repositório descartável, com só o core
      editado, `-- frontend` devolve vazio e `-- frontend packages` devolve a linha do arquivo.
      No `install.ps1` esse mesmo valor (`$sujo`) alimenta os dois gates, porque a `$marca` de
      rebuild é `commit HEAD` + `$sujo`.
    Duas coisas medidas que o conserto NÃO precisou tratar: `find` com um dos caminhos ausente
    (checkout pré-migração) erra em stderr só naquele argumento e segue avaliando os outros, então
    não vira falso "não precisa"; e `packages/core/src/paraglide/` é gerado e gitignored, e
    `git status --porcelain` sem `--ignored` não o lista — ele não dispara rebuild à toa.
    A regra que sobrevive à próxima mudança de layout: **gate que pergunta "o front mudou?" tem
    que conhecer todas as árvores de onde o front é compilado.**

## Session creation's systemd-scope probe.

Creating a session wraps `tmux` in
  `systemd-run --user --scope` so the tmux server doesn't inherit the backend's cgroup, but the wrap
  is now gated on a probe: a systemd user manager that refuses transient scopes was making **every**
  session creation fail (app and terminal both). Failing the probe, sessions are created without the
  scope and the backend logs a warning (commit `23da052`).

**Runtime dir cheio (23/12/2026).** Nos relatórios `zwpyuiff` e `gqu7jdji` a atualização falhou duas vezes com
  "Failed to start transient scope unit: Unit … not found", e nenhuma sessão abria. O tmpfs do usuário (2,4 GB)
  estava em 100%, por um log de 2,45 GB de outro programa; todas as recusas registradas de 15 a 23/12 tinham
  `runtime_dir_livre_mb=0`. Liberado o espaço, a atualização seguinte passou sem outra mudança.

## Atualizar pelo app

(`app/atualizar.py` + `app/atualizacoes.py` + `docs/atualizacoes/`): o
  botão faz tudo sozinho — decisão do usuário em 25/08/2026 —, `reset --hard` e reinstalador
  incluídos, porque quem usa não administra nada e não deve precisar saber que passos existem.
  Quatro coisas que o desenho decide de propósito:
  - **Roda destacado do backend** (`setsid` / `DETACHED_PROCESS`), e o progresso mora em
    `<config>/.hangar-update/estado.json`. A atualização reinicia o backend: dentro do processo ela
    se mataria no meio, e a máquina ficaria com código novo no disco e processo velho no ar — o
    estado que `install.ps1:1242` já registra como o pior. O arquivo é também o que deixa a tela
    dizer "atualizando…" enquanto o servidor volta, em vez de "desconectado".
  - **Automático não é irreversível.** `resguardar()` roda antes de qualquer coisa destrutiva: o
    que estava no disco vai pra `resgate/<data-hora>` + stash, e a função **confere a ref** antes
    de devolver. Falhou o resgate, a atualização para com o disco intacto. O único `reset --hard`
    que não passa por ali é o rollback, cujo alvo é um commit da própria máquina de minutos antes.
  - **O registro é do que JÁ RODOU aqui** (`aplicados.json`), não do intervalo de commits. O
    intervalo fura em instalação nova e em quem reclonou ou resetou. Instalação do zero marca tudo
    como aplicado (os dois installers), senão a primeira atualização roda a história inteira.
  - **Passo só entra no registro depois da PROVA passar** — comando com exit 0 e efeito ausente é
    a falha que o campo `prova` existe pra pegar. Passo novo: um arquivo em `docs/atualizacoes/`
    (formato no README de lá), no mesmo commit que o exige. Os não destrutivos também rodam na
    **subida do backend** (`main.py`), pelo motivo do `migracao_sidecars`: atualizar aqui é
    `git pull` + reiniciar, e ninguém garante que o botão foi usado.
  - **Quem reinicia o serviço é diferente em cada sistema, e no Windows já é o installer.** No
    Linux é `systemctl --user restart`; no Windows o `install.ps1 -Update` — chamado na etapa
    anterior — já derruba a instância velha (`Restart-HangarTask`) e chama `Start-ScheduledTask`, e esse
    bloco NÃO é pulado no modo `-Update` (o que ele pula é firewall/Tailscale e o hook). Há ainda
    a tarefa `hangar-vigia`, que confirma falha HTTP e recupera a instância identificada. Por isso
    `_reiniciar` não faz nada no ramo Windows: marcar "falta reiniciar" ali fazia a tela pedir um
    passo que já tinha sido dado. Medido em 25/08/2026 naquela máquina: três tarefas
    (`hangar-backend`, `hangar-frontend`, `hangar-vigia`), backend como cadeia de três processos,
    e todas em `Ready` mesmo com o servidor vivo — o `.vbs` não esperava. Esse lançador foi
    substituído pelo acompanhamento descrito abaixo.
  - **O installer matava a própria atualização, e a proteção é por COMANDO, não por linhagem.** O
    `Pare-Servico` derruba a "instância anterior" casando o caminho do checkout mais `uv|python`, e
    o motor roda como `<repo>\backend\.venv\Scripts\python.exe -m app.atualizar` — casa nos dois.
    Ou seja, o instalador chamado PELA atualização matava quem o invocou, no meio dela (medido
    25/08/2026: lock e processo morreram no minuto do "instância anterior derrubada"). A proteção
    por linhagem já existia e não bastou; hoje há exclusão explícita de quem tem `app.atualizar` na
    linha de comando. No Linux quem cobre isso é o escopo transiente do systemd, que lá não existe.
    **E a linhagem tinha o furo oposto (09/09/2026):** como a cadeia do app é `backend
    (python -m app.main) → app.atualizar → powershell install.ps1 -Update`, o backend VELHO era
    ancestral do instalador e, protegido por isso, ficava de fora dos alvos — `porta 8765 continua
    ocupada (pid N) apos parar hangar-backend` em toda atualização pelo app, com código novo no
    disco e servidor velho no ar. Hoje a subida da linhagem PARA no motor (cmdline casando
    `app.atualizar`): ele entra na linhagem, os pais dele não.

## O botão Atualizar não roda o instalador; o instalador só roda por passo declarado

(`atualizar._preparar`, `scripts/check-passo-de-atualizacao.sh`, job `passos` do CI, 14/09/2026, hoje o `regras` do `gate.yml`.)
O motor chamava `install.ps1 -Update` / `install.sh --update` em toda atualização — 8 etapas, 24
ramos `if ($Update)` só no `.ps1`, cada um uma chance de falhar sem ninguém ter pedido nada dele.
Foi assim que usuários Windows receberam "NAO terminou: tarefas agendadas, backend no ar" num
`git pull` que não mudava tarefa nenhuma: o commit `41c1a0ff` ("Windows runtime remains
unverified") pôs `throw` de RunLevel/RestartCount no passo 7/8 que estouravam numa tarefa
reaproveitada com a recuperação pausada pelo passo 0 — ANTES do `Restart-HangarTask`, então o
processo velho seguia na porta com o código novo no disco. E o modal mostrava as 12 últimas linhas
(o portão do fim), com o motivo acima do corte.
  - **O caminho padrão é o que o `git pull` não traz**: dist do CI, `uv sync` (sempre — idempotente
    e rápido com o lock igual; comparar `de..para` seria o intervalo de commits, que mente em
    máquina reclonada), `npm ci` só quando o hash do `package-lock.json` gravado no sidecar mudou
    e já há `node_modules`, restart, prova de vida.
  - **Wrapper, tarefa, statusline, hangar-send só chegam por passo em `docs/atualizacoes/`**, com
    o comando cirúrgico da área (tabela no README de lá). O pre-commit e o CI recusam commit que
    toque `install.*`, `scripts/` ou `hooks/` sem passo novo; `HANGAR_SEM_PASSO=1` é o escape.
  - **O `-Update` continua existindo e tendo que funcionar**: é o hook post-merge de quem atualiza
    por `git pull` na mão, e o que um passo chama quando não há script por área (Windows).
  - **Prova de vida por pid**, não só HTTP: o processo velho responde `< 500` igual. No systemd é
    o `MainPID` da unit; no Windows é `psutil.net_connections` na porta. Pid igual = rollback.
  - **O dist anterior fica em `frontend/.dist-velho` até o fim** e volta no rollback junto com o
    código — antes o rollback deixava o backend velho servindo a tela nova.
  - **No Windows quem reinicia é `Restart-HangarTasks` do `windows-tasks.ps1`** (mesmo mutex
    `Local\HangarInstall` do instalador e da vigia), chamado pelo motor. O `.ps1` é lido do disco
    depois do pull, então o conserto chega pela própria atualização quebrada.
  - **Falha do instalador chega à tela pela marca `##HANGAR-FALHA##`** (irmã da `##HANGAR-AVISO##`),
    impressa por `Falha`/`Pare` no `.ps1` e por `fail` no `.sh`; a cauda de 12 linhas é só o
    fallback sem marca.

## No Windows o `npm ci` do botão derruba o front antes, e as sobras do dist são ignoradas pelo git

(`atualizar._stop_windows_front`, `Stop-HangarFrontend` do `windows-tasks.ps1`,
`frontend/.gitignore`, 01/10/2026.) Três defeitos encadeados deixaram uma máquina Windows sem
conseguir atualizar, nem pelo botão nem pelo instalador:
  - **O `_preparar` rodava `npm ci` com a tarefa `hangar-frontend` de pé.** O `vite preview` dela
    mapeia `node_modules\@rolldown\binding-win32-x64-msvc\rolldown-binding.win32-x64-msvc.node`, e
    o `npm ci` morria em `EPERM ... unlink` (errno -4048) depois de apagar o resto — `node_modules`
    sem `.bin`, front vivo só da imagem em memória. Como a marca `package-lock.sha` só é gravada no
    sucesso, toda tentativa repetia o `npm ci` e a mesma falha (12:25, 12:59 e 13:28). O
    `install.ps1` já derrubava o front antes do `npm ci` desde 08/08/2026; o caminho do botão,
    criado depois, não. Hoje o motor para os processos da tarefa antes, o `_reiniciar` a sobe, e
    na falha do `npm ci` a tarefa é iniciada de volta.
  - **`frontend/.dist-velho` não era ignorada pelo git.** Ela só sai no sucesso; a falha acima a
    deixou no disco, e `git status --porcelain -- frontend packages` passou a devolver
    `?? frontend/.dist-velho/`. Os dois gates leram isso como "frontend editado", descartaram o
    dist do CI e foram compilar local. `.dist-velho/` e `.dist-baixado.*` estão no
    `frontend/.gitignore`.
  - **O lock da raiz só tinha o `@rollup/rollup-linux-x64-gnu`** (gerado no Linux, bug 4828 do
    npm). O `vite build` passa — o Vite usa rolldown —, mas a etapa do service worker
    (`workbox-build`, que usa o rollup) morria em `Cannot find module
    @rollup/rollup-win32-x64-msvc`. A entrada do pacote win32 foi acrescentada à mão no lock.
    Quem regenerar o lock no Linux confere se ela continua lá.
  - **O passo desta mudança para o front, e é `destrutivo: true` só para não rodar na subida.**
    O motor carrega o `atualizar.py` antes do `git pull`, então a atualização que ENTREGA este
    conserto ainda roda o `_preparar` antigo — e como ela também muda o lock, cairia no mesmo
    `EPERM`. Os passos rodam depois do pull e antes do `npm ci`: o comando Windows do passo chama
    `Stop-HangarFrontend`, e o `_reiniciar` sobe a tarefa. Na subida do backend ninguém a subiria
    de volta, por isso o passo espera o botão.

## Passo com comando por sistema (14/09/2026)

Um único `comando` não expressava a própria tabela de `docs/atualizacoes/README.md`: reinstalar
`hangar-send`, skills e o bloco global usa `./scripts/install-hangar-send.sh` no POSIX e
`install.ps1 -Update` no Windows. Rodar o primeiro pelo `cmd.exe` falha antes da prova; rodar o
segundo em Linux nem existe. O frontmatter agora aceita `comando_posix` e `comando_windows`, com
fallback em `comando`. A variante da plataforma é escolhida ao ler o passo, e qualquer uma das
três chaves exige `prova`. O teste lê o mesmo passo simulando as duas plataformas e confirma o
comando efetivo.

## Versão é `VERSION` + número de commits (`0.1.0.2533`)

(`VERSION`, `diag.versao_legivel`, `vite.config.ts`, 14/09/2026.) `pyproject` ficou em 0.1.0 e
`package.json` em 0.0.0 para sempre: número que só sobe à mão apodrece. A primeira versão desta
regra era data + hash (`2026.09.14-360978f7`), e o usuário recusou: "isso não é versão". O
formato pedido é `major.minor.patch.build`: os três primeiros vêm do arquivo `VERSION` na raiz
(mexido à mão quando ele quiser marcar algo) e o `build` é `git rev-list --count` — sobe sozinho
a cada commit na `main`, sem tag e sem commit do CI, e é comparável entre disco, processo e
`origin/main` (o `VERSION` é lido do próprio ref, `git show ref:VERSION`, porque o remoto pode
ter um bump que o checkout ainda não puxou). `GET /api/atualizacao` traz as três em
`versao_legivel` (`repo`, `backend`, `remoto`) e `atras`; a barra do desktop e o rodapé do
celular mostram `v0.1.0.2533` com o tooltip dizendo atualizado / N atrás / falta reiniciar.
Sem git, o campo é `null` — palavra fixa virava `vindisponivel` na tela.

## Instalador com portão de prova por etapa

(`install.sh` / `install.ps1`, 02/09/2026). Duas
  gravidades: **essencial falhou → para na hora** com causa e conserto (`fail` / `Pare`): deps,
  backend (`uv sync`), token (releitura do `.env`), frontend (rc + `dist/index.html` existe).
  **Extra opcional que a pessoa pediu falhou → entra na lista** (`PROBLEMAS` / `$pendencias`) e o
  fim diz "terminou com pendências"/"NAO terminou", nunca "Pronto". Motivo: instalações saíram
  "Pronto" com o `tailscale serve` quebrado (HTTPS não habilitado no tailnet) porque a falha só
  imprimia amarelo no meio da tela — o `serve` agora tem **prova** (relê o `serve status` e exige
  a raiz do `:443` na porta do backend; `Get-Proxy443`, reusada da detecção). Parar no meio por um
  extra trancaria a instalação de quem nem consegue habilitar HTTPS no tailnet, então o extra vai
  pro portão do fim, não pro stop. No `--update`/`-Update` os extras seguem moles
  (`##HANGAR-AVISO##`): falhar ali derrubaria a atualização inteira do app por causa de um extra.
  Cara nova: banner, barra `[###-----] N/8` nos títulos numerados (dentro de `say`/`Titulo`, sem
  mexer nas chamadas), spinner nos comandos longos do sh (`gira` — sem TTY ou `--update`, passa
  direto com saída ao vivo), caixa RESUMO no fim (token só com TTY, mesma regra do passo 3/8).

## A tarefa Windows acompanha o processo até ele terminar

(12/09/2026). O `.vbs` usa `Run(..., 0, True)` e devolve o código do filho com `WScript.Quit`.
Backend e frontend legado usam `MultipleInstances=IgnoreNew`, `RestartCount=3` e intervalo de
um minuto; permanecem no logon interativo, com o nível de permissão escolhido na instalação.
A vigia também aguarda seu PowerShell, impede sobreposição e limita cada execução a dois minutos.

`scripts/windows-tasks.ps1` compartilha a recuperação entre instalador e vigia. A vigia faz
duas tentativas HTTP de três segundos, separadas por dois segundos; aceita respostas abaixo de
500, inclusive 404 sem o dist, e respeita dez minutos desde o início da tarefa/processo.
Não é uma verificação funcional de todas as rotas. WMI indisponível, PID não identificado,
porta de outro processo ou processo que não encerra impedem a criação de outra instância.

`Restart-HangarTask` encerra só os processos do serviço identificados pelo checkout/lançador,
confere nascimento do PID (tolerância inferior a um milissegundo entre WMI e GetProcessTimes),
aguarda a tarefa sair de `Running` e a porta ficar livre, e só então inicia novamente. Não usa
`Stop-ScheduledTask` nem mata toda a árvore: psmux e `app.atualizar` não são alvos.

**Não** pausa o reinício automático (12/09/2026): zerar o `RestartCount` por `Set-ScheduledTask`
gera `<RestartOnFailure>` com `<Interval>` e sem `<Count>`, e o Agendador recusa o XML inteiro —
`HRESULT 0x80041319`, "Um elemento ou atributo necessário está faltando no XML da tarefa.
(43,8):Count:". Como as tarefas nascem com `RestartCount=3`, isso falhava em **todas** as
chamadas: o passo 7/8 morria antes de iniciar a tarefa (pendência "nenhuma tarefa chegou a ser
iniciada", instalador em exit 1) e a vigia nunca recuperava travamento nenhum. Além de
impossível, era desnecessário — o reinício por falha só dispara um minuto depois da morte do
processo, e aí a nova instância já está `Running` e o `MultipleInstances=IgnoreNew` a descarta.
Ele não socorre processo morto sem início novo (medido em
[Reinício sem início](windows.md#reinício-sem-início-e-porta-do-front-05112026)): quem garante o
início é o `Start-HangarTask`.

O instalador segura `Local\HangarInstall` e, na janela longa dele, pausa os reinícios automáticos
existentes por **re-registro do XML** (`Suspender-Recuperacao` remove o nó `<RestartOnFailure>`,
`Restaurar-Recuperacao` o repõe no `finally`). `Set-ScheduledTask` não serve nem recebendo um
`-Settings` novo sem recuperação: ele funde com o XML existente e o `<Interval>` sobrevive sozinho.
O re-registro preserva gatilhos, principal, ação, diretório e demais configurações, e **não**
derruba instância em execução (medido com a tarefa `Running` e o processo filho vivo antes e
depois). O restore é cirúrgico — repõe o nó no XML **atual**, porque entre a pausa e o `finally` o
passo 7/8 re-registra a tarefa com caminhos novos e reescrever o XML velho desfaria a instalação
que acabou de rodar; tarefa que já voltou com recuperação própria sai sem toque. A vigia usa a
mesma exclusão e também reconhece processos vivos de instalação/atualização. A exclusão por tarefa
serializa reinícios concorrentes; não há PID ou arquivo de manutenção permanente que possa ficar
preso após um crash.

Verificação no Linux com PowerShell 7: `scripts/test-windows-tasks.ps1` exercita seleção,
identidade, ordem de parada/início, recusa de duplicação, falhas, exclusão entre processos e
restauração após erro. A sonda HTTP foi executada contra servidor local com 200, 404, 500 e
conexão sem resposta.

Verificação no **Windows**, contra o Agendador de verdade: `scripts/test-windows-tasks-reais.ps1`
(pula fora sozinho onde o módulo `ScheduledTasks` não existe). Registra uma tarefa descartável com
a forma das reais, põe para rodar e prova pause/restore: recuperação desligada, definição inteira
preservada, instância viva sobrevivendo ao re-registro, restore cirúrgico depois de um 7/8
simulado e restore idempotente. Existe porque o teste simulado não reprova XML inválido — foi
assim que a pausa por `Set-ScheduledTask`, recusada em 100% das chamadas, chegou a produção. A
prova de UAC e de sobrevivência real do atualizador/psmux no Windows ainda é necessária; os testes
de processo continuam simulados.
Referência: [configurações nativas do Agendador](https://learn.microsoft.com/en-us/powershell/module/scheduledtasks/new-scheduledtasksettingsset?view=windowsserver2025-ps).

## Instalação Windows mantém o nível de permissão

(12/09/2026). `install.ps1` aceita execução comum ou elevada. O processo escolhe `Limited` ou
`Highest` para backend, frontend quando necessário e vigia, sempre com `LogonType Interactive`.
O atualizador é filho do backend e herda sua permissão. O instalador confere nível e logon após
registrar; falha no modo elevado não pode reutilizar silenciosamente uma tarefa comum.

Os atalhos no Menu Iniciar e na Área de Trabalho usam `shell/build/icon.ico`, gerado do
`assets/brand/icon.svg` (com a versão de dois arcos em tamanhos pequenos), e o flag `RunAsUser` acompanha o nível da instalação.
`shell/build/icon.png` usa a mesma imagem na janela Electron e no empacotamento. A Área de
Trabalho vem de `GetFolderPath`, inclusive quando redirecionada. O Electron já aberto precisa
ser fechado pelo usuário para a próxima abertura assumir a elevação.

`Get-InstallRunLevel` consulta a tarefa do backend antes de alterar a instalação: se ela está
em `Highest`, uma chamada comum para com orientação para atualizar pelo app ou usar PowerShell
elevado. Isso preserva a escolha sem configuração adicional. No modo comum, firewall e Modo
Desenvolvedor continuam usando UAC pontual; o reparo de tarefas antigas com dono Administradores
permanece. A antiga proibição está em [superado.md](superado.md).

Verificação: `scripts/test-install-elevation.ps1` exercita os dois níveis, os quatro pontos de
registro com comandos simulados e os bytes de elevação do atalho. Executado com PowerShell 7 no
Linux; UAC, Agendador, atalhos e reinício precisam de validação na máquina Windows.
Referências: [principal das tarefas](https://learn.microsoft.com/en-us/powershell/module/scheduledtasks/new-scheduledtaskprincipal)
e [flags do atalho](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-shllink/ae350202-3ba9-4790-9e9e-98935f4ee5af).

Outras correções medidas em 10/09: com Tailscale publicado o firewall nem é perguntado
(`serve` entrega em localhost, o firewall não vê porta); o HTTPS do tailnet
  desligado abre `login.tailscale.com/admin/dns` e ESPERA Enter pra tentar de novo (um usuário
  ficou parado ali sem saber onde ir); o symlink sem admin é conferido no 1/8 (`Symlink-Funciona`)
  e, faltando, o instalador liga o Modo Desenvolvedor por UAC ou abre `ms-settings:developers` e
  espera — antes a pessoa só descobria ao criar a primeira conta. Medido no 5.1: `Remove-Item`
  num symlink de pasta estoura `NullReferenceException`; apagar link é `[IO.Directory]::Delete`.
  **A sonda é `cmd /c mklink /D`, não `New-Item -ItemType SymbolicLink`** (medido 10/09/2026 na
  VM, PowerShell 5.1.26100, token restrito via `runas /trustlevel:0x20000`): com o Modo
  Desenvolvedor LIGADO o `New-Item` do 5.1 ainda falha com "requer privilégio de administrador",
  porque não pede o flag de criação sem privilégio; `mklink` e o `os.symlink` do Python (quem cria
  os atalhos das contas) funcionam. Com o `New-Item` o instalador dizia "modo desligado" pra quem
  tinha acabado de ligar. A sonda nova dá `False` com o modo desligado e `True` ligado.
  E `(Get-Command npm).Source` é `npm.ps1`: o `.vbs` da tarefa do front chamava
  `cmd /c "...\npm.ps1" run preview`, o cmd abria o `.ps1` no Notepad e a vigia repetia isso a
  cada 5 min — `-CommandType Application` pra resolver lançador.

## Instalador guiado: duas perguntas no passo 0, o resto é padrão

(`install.sh --avancado` /
  `install.ps1 -Avancado` devolvem o wizard; 09/09/2026, spec em
  `docs/superpowers/specs/2026-09-09-instalador-guiado-design.md`). Decisão do usuário para o
  time não técnico: token (continua pergunta — é o que se digita no celular quando o QR não
  dá) e "usar fora de casa?" (Tailscale instalado e logado no 1/8, publicado no 6/8 — o Linux
  passou a rodar `sudo tailscale serve` como o Windows já fazia). Quatro sabores de pergunta:
  `ask` sim por padrão, `ask_senha` sempre pergunta (sudo nunca aparece "do nada"), `ask_extra`
  não por padrão (persistência tmux, painel), e sem terminal tudo é NÃO — o `Pergunte` do
  Windows foi alinhado a isso (antes, sem console, respondia sim). Log em
  `~/.hangar/install.log` / `%LOCALAPPDATA%\hangar\install.log`, nunca no `--update` (o app
  lê `##HANGAR-AVISO##` da saída crua) e SEM o token: a URL de pareamento do `print_pairing`
  carrega o token, então QR e URL vão só pro `/dev/tty` e, no Windows, com o `Start-Transcript`
  pausado (ele captura `Read-Host` e `Write-Host`). O "pull automático" que parecia redundante
  com o Atualizar do app é o hook `post-merge`: complementares (o botão chama o mesmo
  `--update`); ele passou a instalar sem perguntar. `hangar-doctor` é UMA implementação
  (`app/doctor.py`), com cwd em `backend/` porque o `Settings` lê o `.env` pelo diretório
  atual; login do Claude é `EstadoLogin.loggedIn`, não `estado` (que só diz se o CLI
  respondeu); LAN é `estado == "ok"` do `alcance`. `--check`/`-SoChecar` delegam a ele.
  `-Update`/`--update` só baixa o dist do CI (sha diferente → o mais recente publicado, com
  aviso); nunca `npm ci`/build no update; sem download vira pendência `frontend` e o backend
  reinicia mesmo assim. Motivo medido na VM Windows: `.Content` do `.sha` vem como `byte[]` no
  PS 5.1 (`.Trim()` estourava) e o build local morre em `@rollup/rollup-win32-x64-msvc` ausente
  (npm ci com lock gerado no Linux). No Linux, `--check`/`-SoChecar` e `hangar-doctor` chamam
  `uv run --no-sync`; no Windows, `-SoChecar` (`install.ps1`) e o `hangar-doctor.cmd` chamam o
  `python.exe` do venv direto, sem `uv` — o mesmo efeito, nada é sincronizado.

## O bloco do MCP `hangar` no Codex é reconhecido pela tabela, não só pelos marcadores (30/09/2026)

`scripts/registrar-mcp.py` gravava `[mcp_servers.hangar]` entre `# >>> hangar: mcp` e
`# <<< hangar: mcp` e, ao rodar de novo, só procurava os marcadores: sem eles, anexava o bloco no
fim. Medido no Windows com o app desktop do Codex (26.928) logado: ao trocar modelo, ativar
plugin ou logar, o app reescreve o `config.toml` inteiro a partir do modelo interno dele — sem
comentários e com `http_headers` em subtabela (`[mcp_servers.hangar.http_headers]`). O servidor
continua lá, os marcadores não. No `-Update` seguinte o registrador anexou de novo e o arquivo
ficou com `[mcp_servers.hangar]` duas vezes: o Codex loga `Invalid configuration; using defaults
… duplicate key`, descarta o config inteiro, e o app cai em "Não foi possível carregar as
configurações da organização" — parecia rede, era parse. Aconteceu duas vezes no mesmo dia; na
primeira, o bloco em subtabelas foi tomado por "escrito à mão" e apagado, e o ciclo voltou.
Agora o registrador remove o bloco marcado, confere pelo `tomllib` se o app já gravou o servidor
com a mesma URL e o mesmo token (nada a fazer) e, senão, tira toda seção `[mcp_servers.hangar…]`
antes de anexar o bloco marcado — idempotente contra a reescrita do app e autocorretivo num
arquivo já duplicado. Teste em `scripts/test_registrar_mcp.py`. A remoção do bloco inteiro mudou em
[26/12/2026](#o-codex-grava-dentro-do-bloco-do-hangar-26122026).

## O Codex grava dentro do bloco do Hangar (26/12/2026)

O registrador trocava tudo entre `# >>> hangar: mcp` e `# <<< hangar: mcp`. O bloco fica no fim do `config.toml`, e o
Codex grava cada tabela nova antes do comentário final, ou seja, dentro dele. Medido na DELPHI-02, com
`install.ps1 -Update`: mesmo sem token novo o bloco era refeito, e o arquivo caiu de 18.000 para 6.236 bytes. Sumiram o
servidor do Computer Use e as aprovações de hooks; o arquivo foi devolvido da cópia. Num Linux de uso diário o bloco ia
da linha 569 à 783, com MCPs, `features`, `model_providers` e `projects` dentro.

Agora o arquivo é editado como TOML (`toml_edit`): mudam só o endereço, o prazo e os cabeçalhos de `[mcp_servers.hangar]`, no
lugar, e saem as chaves que o Codex recusa ao lado da URL (`command`, `bearer_token_env_var`…). Ficam as tabelas alheias
entre os marcadores e o que a pessoa pôs no próprio servidor (`enabled`, aprovações em `tools`). Arquivo com o servidor já certo não é regravado. Antes de gravar, o resto é comparado com o original; se
mudaria, nada é gravado e a conta sai como erro.

O corte por texto ficou só para o arquivo que já não é TOML válido, como o do servidor duplicado: saem as linhas dos
marcadores e as seções `[mcp_servers.hangar…]`, sem essa comparação, porque não há o que comparar.

## O instalador exige um agente de código, não o Claude Code

(06/10/2026) O `install.sh` e o `install.ps1` tinham o Claude Code como dependência obrigatória
do passo 1/8: sem ele a instalação parava em "faltam: Claude Code", mesmo para quem só usa Codex.
O Codex era só verificado e Pi, omp e Kimi nem isso. O pedido foi: o Claude continua o padrão,
mas não pode ser o único, e tem que haver pelo menos um agente.

Sem a opção, a escolha sai do disco e não vira pergunta nova, porque o guiado mantém as duas
perguntas: os agentes que já existem bastam, e só sem nenhum o Claude Code é instalado.
`--agentes=`/`-Agentes` e o `--avancado` escolhem explicitamente. O Claude segue pelo caminho
próprio (no Windows o `Instale-ClaudeCode` conserta o PATH que o instalador da Anthropic não
põe). Os outros rodam no 2/8, já com o venv, por `python -m app.harness_commands <cli>`: um
módulo só com biblioteca padrão para o instalador não carregar o backend inteiro, e que o painel
de Harnesses também lê, para o comando conferido de cada fornecedor morar num lugar só. Kimi no
Windows não tem comando conferido e vira pendência com o link. A prova do 2/8 é ter algum agente
no PATH; o `hangar-doctor` só dá erro quando não há nenhum.

## O `sudo` sem terminal: `sudo -S`, não `SUDO_ASKPASS`

(06/10/2026, bloco 1 do instalador gráfico.) O assistente do app nativo roda o `install.sh --app`
sem terminal e precisa entregar ao `sudo` a senha de administrador que a pessoa digitou na janela
do app. O caminho óbvio, `SUDO_ASKPASS` + `sudo -A`, não existe no `sudo-rs`, o `sudo` padrão do
Ubuntu 25.10. Medido em contêiner descartável (`docker run --rm`, sem terminal: `setsid`, stdin
nulo), com usuário comum no grupo de administradores e um auxiliar que imprime a senha:

| Medição | Ubuntu 25.10 (`sudo-rs 0.2.8`) | Fedora (`Sudo version 1.9.17p2`) |
|---|---|---|
| `sudo -A id -u`, com `SUDO_ASKPASS` | `invalid option provided`, rc 1 | o `-A` chama o `SUDO_ASKPASS`: `0`, rc 0 |
| `sudo id -u` (sem `-A`), com `SUDO_ASKPASS` | o `SUDO_ASKPASS` é ignorado: `sudo: Authentication failed, try again.` (2×) e `sudo-rs: Maximum 3 incorrect authentication attempts`, rc 1 | o `SUDO_ASKPASS` é ignorado: `sudo: a terminal is required to read the password; either use the -S option to read from standard input or configure an askpass helper` e `sudo: a password is required`, rc 1 |
| `aux \| sudo -S -p '' id -u`, senha certa | `0`, rc 0 | `0`, rc 0 |
| `aux \| sudo -S -p '' sh -c 'sudo id -u'` | o `sudo` de dentro não pede nada: `0` | o `sudo` de dentro não pede nada: `0` |
| `sudo -S`, senha errada | `sudo: Authentication failed, try again.` (2×) e `sudo-rs: Maximum 3 incorrect authentication attempts`, rc 1 | `Sorry, try again.`, `sudo: no password was provided` e `sudo: 1 incorrect password attempt`, rc 1 |
| `sudo -n true` logo depois de um `sudo -S` bem-sucedido, mesmo processo-pai | rc 0 | rc 0 |
| `aux \| sudo -S -p '' -v` e depois `sudo -n true` e `sudo -n <comando>`, sem terminal (direto, segunda chamada, em `$(...)`, em cano) | rc 0 nas quatro | rc 0 nas quatro |
| usuário fora do sudoers, senha certa dele | `sudo-rs: I'm sorry <usuário>. I'm afraid I can't do that`, rc 0 1 | `<usuário> is not in the sudoers file.`, rc 0 1 (antes dele, o aviso "We trust you have received the usual lecture…", que o `sudo` clássico imprime no primeiro uso de cada usuário) |
| auxiliar sai ≠ 0 (a pessoa cancelou) | `sudo: Authentication failed, try again.` (2×) e `sudo-rs: Maximum 3 incorrect authentication attempts`, rc 1 1 | `sudo: no password was provided` e `sudo: a password is required`, rc 1 1 |
| auxiliar ausente (caminho que não existe) | `bash: line 1: /nao/existe/askpass: No such file or directory` e as mesmas linhas da senha errada, rc 127 1 | `bash: line 1: /nao/existe/askpass: No such file or directory`, `sudo: no password was provided` e `sudo: a password is required`, rc 127 1 |
| `sudo -S -k -v -p ''` (conferência do app), senha certa / errada | rc 0 0 / `sudo: Authentication failed, try again.` (2×) e `sudo-rs: Maximum 3 incorrect authentication attempts`, rc 0 1 | rc 0 0 / `Sorry, try again.`, `sudo: no password was provided` e `sudo: 1 incorrect password attempt`, rc 0 1 |
| `apt-get install` de pacote que não existe, pelo `sudo -S` | `E: Unable to locate package pacote-que-nao-existe-hangar`, rc 0 100 | — |

No `sudo-rs`, auxiliar cancelado ou ausente sai com o mesmo texto da senha errada: só o código de
saída do auxiliar separa os casos.

Decisão: no `--app`, todo `sudo` do `install.sh` passa pela função `app_sudo`. Ela tenta `sudo -n`
(a credencial que o sistema já guardou) e, sem ela, só autentica: `"$HANGAR_ASKPASS" "<motivo>" |
sudo -S -p '' -v`. A senha só existe no cano entre os dois, nunca em variável, argv ou saída. Senha
recusada pede de novo com `"$HANGAR_ASKPASS" "<motivo>" --retry`, até 3 vezes. O comando roda
depois com `sudo -n <comando>`, sem a senha no stdin: com `sudo -S <comando>`, uma regra `NOPASSWD`
deixaria a senha na entrada do comando, e a saída dele se confundiria com a do `sudo`. Se o `-v`
passou e o `sudo -n` ainda pede senha (`timestamp_timeout=0`), a `app_sudo` para com a frase
`SUDO_NO_CACHE` e o código `sem-sudo`. O script da
Tailscale, que chama `sudo` por dentro, roda inteiro como administrador
(`sh -c 'curl … | sh'` pela `app_sudo`). A causa da falha sai do texto: fora do sudoers →
`sem-sudo`; auxiliar saiu ≠ 0 ou três senhas erradas → `senha-cancelada`; `apt` sem o pacote →
`pacotes-desatualizados`. Sem `HANGAR_ASKPASS` (o `--app` rodado à mão) a `app_sudo` nem chama o
`sudo -S`, e a falha fica sem código. Nunca `SUDO_ASKPASS`, `sudo -A` nem `pkexec` (pede a cada
comando e, sem agente de polkit rodando, a janela nem aparece).

## Modo `--app`: o assistente responde pelas telas

(06/10/2026, spec `docs/superpowers/specs/2026-10-06-instalador-grafico-design.md`, bloco 1.) O
assistente do app nativo instala pelos mesmos `install.sh`/`install.ps1`, sem terminal, lendo
marcas na saída. A regra "sem terminal, tudo é NÃO" continua valendo para CI, ssh e `curl | bash`;
o `--app`/`-App` é a exceção declarada, porque a pessoa já respondeu nas telas: `ask` sim,
`ask_senha` sim, `ask_extra` não, Tailscale por `--tailscale=sim|nao` (`nao` vale mesmo com ela
instalada). A senha de administrador vem da janela do app: no Linux todo `sudo` passa pela
`app_sudo`, que pede a senha ao auxiliar do app (`HANGAR_ASKPASS`) e a entrega ao `sudo -S` pelo
cano; no Windows o `Eleva-E-Roda` pede o UAC mesmo sem terminal. Nada espera
teclado: o login da Tailscale vira `##HANGAR-LINK## tailscale-login` e o HTTPS desligado vira a
pendência `tailscale-https`, e quem roda de novo é o app. A senha do celular chega por
`HANGAR_TOKEN` (nunca argv nem saída) e sai do ambiente antes de qualquer instalador de terceiro;
token já gravado é mantido. Ela recusa o que não é ASCII visível (acento), `#`, `$`, aspas, `\` e espaço: o backend lê o
`.env` pelo python-dotenv, que corta o valor em ` #`, expande `${VAR}` e tira aspas, e a senha
gravada sem aspas não chegaria inteira; e o login do celular e do desktop recusa token com espaço,
digitado ou pelo QR. O `--app` não abre o app nem o navegador no fim, não
imprime o token, e no Windows escreve em UTF-8. O bootstrap puxa sem hooks (`core.hooksPath`
vazio): o post-merge rodaria um `--update` inteiro antes do `##HANGAR-PROTOCOLO##`. Ele também
tira `HANGAR_TOKEN`/`HANGAR_ASKPASS*` do ambiente e só os devolve na linha do instalador. No `install.ps1`, o portão do 1/8 só barra
pendência sem código: as que levam código (`Add-AppPending`) são extras, e o app as mostra no fim.

Marcas, uma por linha: `##HANGAR-PROTOCOLO## 1` (primeira), `##HANGAR-PASSO## <etapa> <estado>`,
`##HANGAR-ITEM## <id> <estado> <texto>`, `##HANGAR-LINK## tailscale-login <url>`,
`##HANGAR-ERRO## <código>` (logo antes da falha essencial, também fora do `--app`),
`##HANGAR-PENDENCIA## <código> <texto>` e `##HANGAR-FIM## ok|pendente|falhou` (última, de um
`trap EXIT` no bash e do `finally` no PowerShell). `##HANGAR-FALHA##` e `##HANGAR-AVISO##` seguem
como estão (`atualizar.py`). Mudou alguma marca: sobe o número do `##HANGAR-PROTOCOLO##` nos dois
instaladores e no app.

Sudo sem terminal, medido em [O `sudo` sem terminal: `sudo -S`, não `SUDO_ASKPASS`](#o-sudo-sem-terminal-sudo--s-não-sudo_askpass):
a senha entra pelo `sudo -S`, porque o `sudo-rs` do Ubuntu não aceita `-A` nem lê `SUDO_ASKPASS`, e
o script da Tailscale roda inteiro como administrador dentro de `sh -c`.

## Instalador que não trava: prazo em tudo e Connect por padrão (18/12/2026)

**O caso.** Uma instalação nova pelo assistente, no Windows, ficou parada no 5d/8. O
`tailscale serve` esperava que o HTTPS ou o Serve fosse ligado no tailnet: ele imprime o link de
ligar e espera. A saída só era lida no fim (`Out-String`) e o comando não tinha prazo, então o link
nunca apareceu e a etapa ficou em "fazendo". Ligado o HTTPS, passou na hora. O assistente não tinha
como parar, não deixava trocar a escolha da primeira tela, e fechar e reabrir o app voltava ao mesmo
processo travado, que seguia segurando a trava `Local\HangarInstall` (um relatório de diagnóstico do
mesmo dia e da mesma versão, provavelmente da mesma máquina, mostra a atualização automática recusada
por ela uma hora depois). O QR do celular saiu com
o endereço do Tailscale e falhou num celular sem Tailscale, e a pessoa perguntou se a conta da
Tailscale precisava ser da empresa (não precisa).

**A auditoria (18/12, leitura do código, Linux, macOS e Windows)** achou 56 pontos com arquivo e linha.
Os que travam: o `serve` sem prazo (também no `-Update`, pelo hook do `git pull`); o
`Start-Process -Verb RunAs -Wait` do elevado, que espera para sempre um UAC sem resposta; o
`tailscale serve status` sem prazo; o assistente sem prazo por etapa nem botão de parar, e a retomada
pendurada no processo vivo. O Linux já limitava o `serve` a 60 s no `--app`, mas jogava o link fora.
O resto: winget, psmux, o instalador do Claude, downloads e `git` sem prazo; pendências do Windows
emitidas só no fim; saídas de erro sem código.

**Os relatórios de instalação dos 30 dias anteriores** são 8, todos Windows e todos na etapa de
preparo (winget que não instalou, `git pull` com mudança local, a trava de outra instalação). Sete
vieram sem código e caíram em "falha não prevista"; nenhum tem código `tailscale-*`, porque a trava do
`serve` nunca chegava à tela de falha. Daí o código em toda saída de erro e o `inesperado` com a
linha.

**Connect por padrão.** Fora de casa pedia Tailscale no PC e no celular, mais o HTTPS do tailnet, o
passo que travou. O Connect não instala nada na máquina e entra pela conta; o app o liga com o
servidor de pé porque é o servidor que atende o `POST /api/connect/link`. A Tailscale fica como
escolha, e "Usar o Connect no lugar" resolve a pendência `tailscale-*` sem rodar a Tailscale de novo.

**Protocolo 2 e as duas versões.** Quem já tem pacote roda o instalador do pacote publicado, não o do
commit do app (`bootstrap.sh` e `bootstrap.ps1` chamam o `install.*` do `current`); um app que
exigisse o 2 barraria toda máquina até o pacote novo sair.

**O `hangar-send` no fim do Windows.** A pendência aparecia na instalação nova e nunca no `-Update`.
A causa provável, pelo código (a linha exata da falha não foi vista): o 7b começava quando a porta abria,
mas o servidor abre a porta antes de terminar a preparação e, nela, grava `~/.claude.json`,
`~/.claude/settings.json`, `agents/` e `skills/`, os mesmos arquivos do `install-hangar-send.sh`. O
registro trocava o arquivo com `rename` simples, sem a repetição do `hangar_core::fs::replace` (no
Windows a troca falha por um instante com outro processo segurando o arquivo) e sem a `config_lock`.
No `-Update` nada é regravado, por isso passava. Não é alarme falso: com o `set -e`, o
`mcp-register` falhando pula skills, agentes e o bloco do `CLAUDE.md`, e o servidor não refaz o MCP
`hangar` nem o bloco. A prova é a instalação nova no Windows de teste terminar sem a pendência.

## Download da instalação em conexão lenta (31/12/2026)

Relatório de instalação `2026-12-31/a9d381b9` (Windows 11, app 0.1.0.18149): o download do
`hangar-server-windows-x86_64.exe` estourou o tempo, com o `github.com` respondendo logo depois. O binário cru tem
276 MB e o teto era de 10 min, numa tentativa só: abaixo de uns 460 KB/s nunca terminava, e tentar de novo recomeçava do
zero. O código saía `inesperado`, sem dizer quanto tinha baixado, então não se sabe se a conexão era lenta ou parou.

O pacote que vem depois já traz o mesmo binário e tem 96 MB no total: compactado, o download cai para menos disso. O
GitHub aceita continuar do meio (`206` com `Content-Range`, conferido no arquivo publicado). O pacote, com teto de 15 min,
barraria a mesma conexão no passo seguinte, e por isso o teto dele também subiu.

## Atualizar para no binário publicado (06/10/2026)

Na máquina do Waldir (Linux, canal `hangar-server-parte1`) o Atualizar foi ao topo `a810120b0`,
no contrato 36, com o binário mais novo publicado ainda no 35: o Supervisor recusou o
hangar-server e o Python atendeu sozinho ("o binário fala outro contrato interno"). O
`server.yml` publica minutos depois do push, e só quando `crates/` ou os caminhos dele mudam.

O manifesto já traz o `commit` do build, então a escolha não precisa de nada novo no publish:
o protocolo daquele commit é o do binário. A busca percorre só os commits de primeiro pai que
mexeram na linha do `RUST_SERVER_PROTOCOL` (`git log -m --first-parent -G`; `--diff-merges` só
existe do git 2.31 em diante), e o pai de cada um é o último com o número anterior. O aviso não
promete que o build vem: o mesmo estado aparece com o CI quebrado. Prova em clone descartável, 06/10: checkout em `d99d02e9` (34), release
`server-hangar-server-parte1` com o binário de `ce73e54f3` (34), topo `73727328e` (36): parou
em `5b103eede`, o último commit no 34, e baixou os dois binários com o sha256 conferido.

Build de UM sistema que falha: no manifesto antigo ele sai da lista e o asset velho fica sem
commit conhecido, então esse sistema vai ao topo, como antes. O manifesto por sistema
(`platforms.<sistema>` com `commit` e `protocol`) resolve: a escolha usa a entrada do próprio
sistema, e o `commit` do topo só vale quando a chave `platforms` não existe.

15/10/2026: os casos "sem como conferir" iam ao topo. Reproduzido em teste (checkout e binário no
35, topo no 36): com o `server-latest.json` respondendo 404, sem build deste sistema no
manifesto, sem rede ou com o commit do binário ausente, o checkout terminava no 36 com o binário
35. O 404 na main não é "sem release": o `gh release upload --clobber` do `server.yml` apaga o
manifesto antes de subir o novo, e cada sistema que publica regrava. Agora o contrato que vale
nesses casos é o do checkout: trocar dele sem binário conferido é o que deixa o Python sozinho.

**Commit exato, não o mesmo contrato (16/10/2026).** No notebook do Jefferson o Atualizar das 17:41
levou o checkout a `2970723f` enquanto o build do `server.yml` de `cb6daadbb`, que trazia a correção
da fila, ainda rodava (~30 min). Com o contrato igual, o código foi ao topo e o `hangar-server`
ficou o das 16:36: a correção do Rust não chegou, e depois, com o binário publicado às 17:49, a
tela respondia "Não há versão nova" porque contava só commits. Agora o checkout para antes do
primeiro commit que muda o que o `server.yml` compila (commit só de Python chega, porque nele o
workflow nem roda), e a tela compara o sha256 dos binários instalados com o manifesto (resposta
guardada 5 min; "Procurar" relê), oferecendo a troca do binário mesmo com o código em dia.

**Conteúdo do build, não mudanças no histórico (19/10/2026).** A main recebeu uma branch que
havia mesclado a main como segundo pai. O merge trazia o mesmo Rust do binário publicado, mas
o diff contra o primeiro pai parecia um build novo: a atualização parava em `991bb4f1`.
A escolha agora percorre candidatos do primeiro pai do mais novo para o mais antigo e usa
`git diff --quiet <publicado> <candidato> -- <paths>`. Teste com Git real cobre a branch
divergente, o merge da main dentro dela, o push como main, uma mudança Rust pendente e sua
reversão. A pendência também vai em campo explícito do estado, para os clientes não anunciarem
atualização completa quando o checkout ficou abaixo do topo.

**Reinício sem motor não deixa resultado antigo (19/10/2026).** Em reprodução isolada, o
lançador saiu antes de `app.atualizar` escrever: `reiniciar_agora()` devolvia o pid novo com
`ok: true`, mas `estado_para_tela()` conservava `pronto/ok: true` de outro pid. Os clientes
esperavam o pid novo até os dois minutos. O pedido agora publica `rodando` antes de lançar,
e o leitor usa o pid da trava para declarar a falha mesmo sem a primeira escrita do motor.
Um filho real que lança exceção antes do motor prova o desfecho e a preservação do traceback
no log privado. Outro teste prova que HTTP do mesmo pid não confirma um reinício.
O Windows usa o lançador do venv, que cria outro interpretador (`PC/venvlauncher.c` do CPython):
o pid do POST pode diferir do motor mesmo com o serviço reiniciado. A correlação por `request_id`
independe desses processos; teste com pid de lançador diferente comprova o campo compartilhado.
As tentativas relatadas às 07:49–07:57 não têm POST no journal desta máquina; a reprodução
comprova o defeito do lançamento, sem atribuir a ele aqueles cliques sem a resposta capturada.

## Verificação local antes do push (06/10/2026)

**Dois desencontros com o CI (30/10/2026).** Numa branch de login, a rodada falhou em testes que ela
não tocava. (1) O par do porteiro só era fixado com arquivo de autenticação no diff, e teste mudado no
backend puxa a suíte inteira, e outro `cargo` com outros pacotes religava o executável de
`target/debug`, e o par deixava de conferir. (2) Com a main juntada, a base do plano continuava antes
da junção e o diff trazia tudo que veio dela.

**Rápido por padrão (14/10/2026).** A rodada da bateria do CI virou espera de mais de 40 min por push.
Numa rodada real de outra sessão (commit `a2c14ee7a6`): preparo 441 s, rust 327 s, backend 813 s,
nativo 738 s, front 1337 s (vitest do frontend 296 s, do core 54 s), mobile 184 s, com o Linux
terminado em ~33 min; a VM recusou SSH e o processo ficou mais de 1 h no `WaitOne()` sem prazo, com a
fila da máquina parada atrás. O front e o mobile ainda entram no `flock` global dos scripts npm, que
é o das suítes de todas as sessões. O padrão passou a rodar só o ligado aos arquivos mudados, fora
desse `flock`; a bateria inteira fica no CI e no `--completo`.

Cada tarefa levava ~4 h, ~3 delas esperando CI. A trava `pre-push` só rodava os testes ligados aos
arquivos quando conseguia perguntar pelo `/dev/tty`; o comando de push de um agente nunca tem esse
canal, então os testes eram pulados e o primeiro lugar onde rodavam era o CI (Windows: 25–40 min
por rodada).

Medido nesta máquina (16 núcleos, `CARGO_BUILD_JOBS=4`, `nice`/`ionice`), commit `c14dffe8f`:

| Passo | Frio | Quente, sem mudança | CI (mediana do job) |
|---|---|---|---|
| rust: `cargo test --workspace` + contrato do cano | 280 s | 169 s | Server Linux 865 s |
| backend: pytest inteiro (+ contratos Rust) | 711 s | 680 s | backend 848 s |
| front: check, vitest, build | 382 s | 386 s | frontend 791 s + dist 66 s |
| nativo: `cargo test` do `desktop-native` | 475 s | 2 s | (o CI só compila release) |
| Rodada inteira (`--tudo`) | 1874 s | 1263 s | — |

Carga máxima (load 1 min) durante as rodadas: 6,3 a frio, 3,9 quente. Uma rodada de verdade só roda
os passos do que mudou, e árvore que já passou não roda nada.

- **Árvore fixa, não `CARGO_TARGET_DIR` compartilhado.** Target dividido entre checkouts rodou
  binário velho. Aqui o checkout é sempre o mesmo, e o `git checkout` muda a data só do que mudou,
  então o cargo recompila só isso. Prova: dois commits irmãos mudando uma string do
  `hangar-server`, verificados em sequência; o binário que o pytest usa trazia só a string do commit
  da vez (depois de B: `A=0 B=1`; de A de novo: `A=1 B=0`). Essa rodada, mudança de uma linha
  em `crates/`, levou 761 s: Rust 170 s, pytest 585 s.
- **Depuração só de linhas** (`CARGO_PROFILE_DEV_DEBUG=line-tables-only`). Cada arquivo de teste
  vira um binário; com depuração completa o target do `crates/` tinha 27 GB no Linux, e na VM
  encheu os 14 GB livres do C: no meio da compilação. Com só linhas: 11 GB. No Windows também sem
  incremental: o target lá fica em 5,4 GB e mora na VM entre rodadas. Mínimo de 4 GB livres para
  começar e um vigia que interrompe o passo abaixo de 2 GB.
- **Ambiente de runner**: HOME vazio, `TMUX_TMPDIR` e `XDG_RUNTIME_DIR` próprios, `CI=1`, só o PATH
  das ferramentas. O `omp` é o da versão fixada no `ci.yml`, baixado com sha256; sem ele 20 casos
  falham. A pasta temporária do pytest fica em `/var/tmp`, fora do HOME e fora do tmpfs.
- **Windows na VM roda só Rust e os 6 `test_runtime_*`**, como o `server.yml`. O pytest inteiro lá
  nem coleta (`fcntl`, `os.geteuid`), e testes com `tmux -L … kill-server` falariam com o psmux
  real da VM. O `python3` da VM é o atalho da Microsoft Store: o teste do cano lança `python3`, e
  sem um executável de verdade (venv fixo em `C:\hangar-verificacao\py3`) dava `10054`.
- **O que a VM não reproduz**: o relógio dela está em 1 ms (`NtQueryTimerResolution`, algum
  processo o ergue), e o padrão do Windows é 15,625 ms: teste de prazo que passa aqui pode falhar
  no runner; 4 núcleos dedicados contra 4 vCPU compartilhadas, Windows 11 26100
  contra Server 2022, e o cache frio de cada rodada do CI.
- **O que só o CI faz**: build release (LTO leve na `main`; `zigbuild` com glibc 2.28 no Linux), macOS, a
  publicação dos binários e do `dist-latest`, e o `passos` (o pre-commit faz o mesmo por commit).
- **Cache do Rust no Actions: só a `main` grava, toda branch lê o dela.** Em 07/10 o repositório
  estava em 7,3 GB de 10 GB, com cópias de 2 a 3,6 GB gravadas por branches `fix/*`; a parte1
  tinha perdido o cache de Linux e Windows. O Windows do `server.yml` levou 1503 s frio contra
  1144 s quente na mesma árvore (PRs de medição #95/#96).
- **Exigido só onde vira PR ou main (decisão do dono, 07/10).** Exigir em todo push travava quem só
  quer guardar trabalho numa branch. O que importa é o que vai ser revisto e juntado: o PR nasce
  verificado inteiro, e cada push seguinte nele ou na `main` também.
- **`release.yml` saiu.** Empacotava o shell Electron em tag `v*` (última em 25/08); nada no
  instalador, no Atualizar, no app nativo nem no site lê essas releases.

## Jobs do nativo e cache do servidor preservado (25/12/2026)

- **O caso.** O `check` do `desktop-native` pelo `cargo-pinned` caía na regra de 9 GB por job, que existe
  por causa das duas cópias do `hangar_server`, crate que o nativo não compila. Numa máquina de 16 threads e
  32 GB, com 26 GB livres, saía `-j 2`: das 19 rodadas do nativo com `-j` nos transcripts de novembro e
  dezembro, 14 foram `-j 2` e 3 `-j 1`. Dez worktrees novas em 23 e 24/12 levaram de 353 a 395 s cada só nas
  dependências, com a trava da máquina presa (datas dos `.rmeta` nos targets).
- **Medido.** Primeiro `check` do nativo sem target, no mesmo commit, com 28 GB livres e uma rodada de cada: a regra
  de 9 GB deu `-j 2` e 7min07s; a de 2 GB, `-j 13` e 2min56s. São as mesmas 707 unidades. A CPU somada sobe de 12min38s
  para 21min32s.
- **Por que 2 GB e só no `check`.** `gpui`, `gpui-component` e `hangar-native` são conferidos em cadeia, e o
  resto são dependências pequenas. No `build` as dependências saem com `opt-level = 3` e o `gpui-component`
  começa com o `gpui` ainda gerando código, e o pico disso não foi medido: fica nos 9 GB, como os alvos
  escolhidos à mão. `--bins --tests` e `--all-targets` conferem duas cópias do `hangar-native` juntas (até
  7,8 GB, mais 2,2 GB de swap). Sem `MemAvailable` (macOS) vale `-j 2`. O `MemoryHigh` vale igual.
- **Memória do `check`.** Picos dos escopos no journal do systemd, 23 e 24/12, casados com o comando pela hora do
  fim: o `rustc` do `hangar-native` roda sozinho no fim e chega a 4 a 6 GB. Dois primeiros `check --tests` com
  `CARGO_BUILD_JOBS=6` levaram 214 e 215 s, com pico de 5,8 e 6,4 GB. Nas duas rodadas
  medidas acima, o pico do escopo foi de 5,1 GB mais 0,5 de swap com `-j 2` e de 3,6 GB mais 2,3 de swap com `-j 13`.
- **O nativo apagava o cache do servidor.** Num target configurado e dividido (o do notebook), o build do
  nativo passa pelo `cargo-freshness.sh`, que invalidava os crates de `crates/` de todas as worktrees: em
  24/12, 21 de 31 unidades do `hangar-server` e 36 de 50 do `hangar-api` estavam sem fingerprint, e nenhuma
  do `serde`. A unidade com `.hangar-worktree` já tem identidade própria por worktree, então a troca de árvore
  não a confunde. Repetido num target dividido entre duas worktrees, com o `check` do `hangar-costs` pronto numa e um do
  nativo na outra: antes, 12 unidades invalidadas e refeitas; depois, nenhuma.
- **`--manifest-path` do `crates/`.** Agentes passam o caminho do próprio workspace, e qualquer
  `--manifest-path` tirava o build do cache compartilhado. Com o `check` do `hangar-costs` já feito, repetir com o
  argumento refazia 197 unidades em 53,5 s; agora, nenhuma, em 0,7 s.
- **Não entrou:** dividir entre worktrees as dependências do nativo. O GPUI de `vendor/` tem o mesmo hash em
  todas as árvores, e uma com `vendor/` diferente poderia reaproveitar o da outra; exige prova com build.

## Layout do target no Cargo 1.100 (14/11/2026)

O Cargo 1.100 passou a gravar os intermediários em `<perfil>/build/<pacote>/<hash>/{out,fingerprint}`
(`build.build-dir-new-layout is now always enabled`, na lista de recursos do próprio cargo). Visto num
workspace mínimo compilado com a 1.100.0: o perfil novo não tem `deps/` nem `.fingerprint/`; o teste
fica em `out/it-<hash>`, o binário em `out/<nome>` sem hash, e o publicado continua em
`<perfil>/<binário>` (link do `out/`), para onde `CARGO_BIN_EXE_*` aponta; `incremental/` não mudou.

O que dependia do layout antigo e o que cada um fazia com a 1.100 antes do conserto:

- `use_cano_bin` (testes do `hangar-server`) subia dois níveis fixos a partir do executável de teste:
  39 testes do job `server / testes` do Linux falharam com "rode `cargo build -p hangar-cano` antes".
  Passou a procurar o `hangar-cano` nas pastas acima.
- `hangar_core::process::cargo_test_binary` reconhecia o teste pela pasta `deps`: respondia falso, e o
  teste de integração deixava de ser tratado como teste (diário da máquina e aviso ao celular do dono).
- `scripts/cargo-freshness.sh` só apagava `<perfil>/.fingerprint/<pacote>-<hash>`: na troca de árvore
  não invalidava nada.
- `scripts/podar-target` achava o perfil pela pasta `deps/`: não podava nada, nem no cache do CI nem na
  máquina. A poda por teto do `verificar-local` não achava executável e apagava o target inteiro.

## A poda do cache não tirava nada no Windows (25/12/2026)

O `jq` do Windows fecha as linhas com CRLF, e nenhum nome de crate casava: "target de 12315 MB para 12315 MB" no run
51707852804, contra 16.099 para 3.436 MB no Linux. Os três caches do servidor no Windows somavam 5,8 GB dos 10 GB do
repositório, e o GitHub despejava caches em uso: no mesmo run o de testes do Windows não foi achado. Com o CR fora, em
`ci/medir-poda` (run 51720150355), 12.314 MB viram 1.261 MB, e o cache compactado cai de 2.916 para 294 MB.

A poda também tirava crate de terceiros com o nome de um teste nosso: `http`, `notify` e `windows`. No Linux, com o cache
achado, cada push recompilava essas três e quem depende delas (`hyper`, `axum`, `reqwest`), 15 crates no run
51716286561. Agora `build/` e `.fingerprint/` saem só pelo nome do pacote.

## Cache Rust entre worktrees (28/11/2026)

O Cargo calcula a identidade de um membro do workspace com o caminho absoluto do
`RUSTC_WORKSPACE_WRAPPER`. Cada worktree conserva os próprios intermediários dos membros no cache,
com a mesma identidade para as dependências externas. No cache padrão, o wrapper identifica a
worktree dona da unidade e coloca o incremental junto dela antes de passar o comando ao
compilador. O Cargo continua verificando alterações no código e na configuração de cada worktree.
No target configurado pelo usuário vale a mesma marca: sem ela, cada worktree deixava uma cópia dos
membros e do incremental que nenhuma poda alcançava. Como outro clone pode dividir esse target, a
poda só remove a unidade cuja worktree saiu do registro e não existe mais no disco.

No cache criado pelo script, `CARGO_BUILD_BUILD_DIR` aponta para o diretório compartilhado e
`CARGO_TARGET_DIR` para o diretório de compilação da worktree. Os testes que executam o
`hangar-cano` ou o `hangar-fixture-mcp` procuram o auxiliar no diretório do servidor indicado
por `CARGO_BIN_EXE_hangar-server`. O script publica o par servidor e `hangar-auth` na worktree
depois do sucesso, sob a mesma trava.

Os cenários do `scripts/test-cargo-freshness.sh --with-cargo` usam duas árvores com executáveis
distintos. Na sequência A → B → A, o teste verifica o executável de cada árvore, o cache na volta,
o executável auxiliar de integração e a configuração de wrapper do usuário. A prova também remove
uma worktree do Git, executa a poda e verifica que a outra continua voltando sem recompilar.

**Medição no Linux, Cargo 1.100, perfil `dev`, dois jobs.** As duas worktrees tinham o mesmo
código da `main` (`b9b65ccc0`). A sequência usou `cargo-pinned build --locked --timings -p hangar-server`
com o mesmo target compartilhado. Na volta a A, a versão anterior levou **384,622 s** e compilou
**70 unidades de 66 pacotes locais**. Com a identidade por worktree, levou **3,132 s** e compilou
**zero unidades**. A primeira compilação de cada worktree com a identidade nova ainda compilou
as 70 unidades locais e reaproveitou as dependências externas.

Com o cache aquecido e o diretório final separado, o script publicou o par na worktree em
**2,597 s**. Os SHA-256 do servidor e da biblioteca publicados foram conferidos contra o
`hangar-server.auth.json`.

## Teste fora da trava da máquina (15/12/2026)

- **O caso.** Um `cargo-pinned test -p hangar-server --test it queue_panel` travou com 0% de CPU e todas
  as threads em `futex_wait`; a trava `/tmp/hangar-build.lock` ficou presa mais de 10 min e quatro
  sessões pararam na fila. A trava cobria o comando inteiro, execução dos testes incluída.
- **Como sai.** O cargo compila e roda os testes como sempre, mas pelo runner
  `target.'cfg(all())'.runner` (`--config`), que só anota pasta, ambiente e argumentos de cada
  executável. Depois da publicação a trava sai e o script roda as anotações com `env -i`, na pasta e com
  os argumentos que o cargo daria. Rodar os executáveis à mão perderia o ambiente do cargo
  (`CARGO_MANIFEST_DIR`, `LD_LIBRARY_PATH`) e o filtro antes do `--`; um segundo `cargo test` fora da
  trava poderia recompilar sem ela. O executável não é copiado: testes do workspace se acham pelo
  `current_exe()`. Os flags que o script acrescenta (`-j`, `--message-format`) passaram a ir antes do
  `--`: depois dele chegavam ao executável de teste e o `-- <filtro>` quebrava.
- **Prazo.** `timeout --foreground -k 30s`: o Ctrl-C chega ao teste, e o executável preso morre com
  TERM (KILL 30 s depois); processos que ele abriu podem sobrar. Os doctests ficam na trava e sem
  prazo: o rustdoc apaga o executável deles logo depois de rodar. Doctest que falha encerra o comando
  ali, antes dos outros testes e da publicação, mesmo com `--no-fail-fast`: o cargo sai com 101 e o
  script não distingue isso de erro de compilação.
- **Git Bash.** Sem `flock`, o script roda sob o `run-locked.py --release-on <arquivo>`, que solta a
  trava quando o script cria o arquivo e segue vivo até o fim: o Job do Windows ainda mata os testes
  se ele morrer. O `coproc` do `verificar-local` soltaria a trava com o cargo ainda rodando se o bash
  morresse antes.
- **Target dividido.** Sem o wrapper das worktrees (Cargo anterior à 1.100, wrapper do usuário), o
  Cargo dá ao executável de teste o mesmo nome em todas as worktrees: o build de outra trocaria o
  executável antes de ele rodar. Nesse caso os testes ficam dentro da trava, como antes.
- **Publicação.** O par `hangar-server`/`hangar-auth` sai depois de compilar, antes dos testes: teste
  falho não segura mais a cópia, que é a do código atual.
- **Biblioteca que é só dependência (25/12/2026).** O Cargo só leva ao target a `cdylib` pedida na linha de
  comando; com o cache das worktrees, o `hangar-auth` compilado como dependência fica no build-dir. A publicação saía com
  `cargo_artifact_outside_target` e, como passou a vir antes dos testes, eles não rodavam: 109 comandos `test` de 15 a
  17/12 terminaram assim, 74 deles sem `--no-run`. Agora essa biblioteca é ignorada; servidor sem a biblioteca do próprio
  target continua falhando com `auth_library_missing_from_build`.
- **Limites.** A execução lê os executáveis do target da worktree sem cópia (testes do workspace se
  acham pelo `current_exe()`): outro build na MESMA worktree durante os testes os reescreve (no Windows, esse build falha com o executável em uso). O
  `verificar-local` tem trava própria em volta do `cargo` e ainda roda testes dentro dela.

## Todos os núcleos com o servidor em fila (01/12/2026)

A trava da máquina já deixava um build por vez; dentro dele, os 9 GB por job davam `-j 1` no
notebook (12 núcleos, 23 GB, ~11 GB disponíveis com as sessões abertas), e os ~90 crates do
workspace compilavam um por vez. Os 9 GB vinham das duas cópias do `hangar_server` (biblioteca
normal e de teste) juntas; agora o wrapper as põe em fila e o resto usa os núcleos.

Medido em worktree nova a partir de `2ab3ce7c9`, Cargo 1.100, perfil `dev`, target configurado em
`~/.cache/cargo/target` com as dependências aquecidas, um build por vez. Tempo = o `Finished` do
cargo; pico = maior soma de RSS e swap dos `rustc` numa amostra por segundo.

| Caso | Todos os núcleos, servidor em fila | `-j 1` (regra anterior) |
|---|---|---|
| `build -p hangar-server`, crates do workspace do zero | 524 s; pico 10 GB num `rustc`; até 12 `rustc` juntos, nunca dois do servidor; menor disponível 4 GB | não medido; na worktree `feat-telemetry-warn-cause` (30/11), só os crates menores levaram ~10 min antes do servidor |
| `touch` em `hangar-core` (73 dependentes) + build | 62 s, 11 `rustc` juntos | 83 s |
| `touch` em `hangar-update-news` + build | 49 s, pico 5 GB | 48 s |
| `touch` em `hangar-update-news` + `test --no-run` | 338 s; pico 6,7 GB; menor disponível 3,8 GB | 318 s; menor disponível 6,3 GB |
| `test -p hangar-server --no-run` do zero | 24 min 11 s; a biblioteca de teste chegou a 11,8 GB; menor disponível 3,3 GB | não medido |

- **Ganho só quando muitos crates recompilam:** worktree nova e mudança em crate de base. Mudança
  num crate folha recompila ele e o `hangar_server`, um depois do outro, e o tempo é o do
  `rustc` do servidor (dois terços das linhas do workspace) nos dois casos. Esse tempo só cai
  dividindo mais o `hangar-server`.
- **Memória:** com todos os núcleos a disponível desce mais (3,3 a 4 GB contra 6 a 8 GB), sem
  travar a máquina; o `MemoryHigh` recolhe a memória do build primeiro.

## Build e teste locais rápidos (23/10/2026)

Regra: otimizar sem tirar verificação; cada mudança provada com o mesmo resultado. Medido nesta
máquina (12 núcleos, 23 GB, outras sessões abertas), uma compilação ou suíte por vez, `-j 2`; pico =
maior RSS de um processo da medição.

- **Dev não acelera a troca.** `cargo build -p hangar-server`, target comum aquecido, uma linha
  mudada: release 29 s, dev 48 s (pico ~3,2 GB nos dois). Do zero: release 1.124 s, dev 416 s. Os
  10–13 min da troca em `~/.hangar/bin` eram de target frio, por isso o `cargo-pinned` (target comum)
  e não o perfil dev.
- **Target comum sem binário velho.** O cargo separa os crates do workspace por caminho do checkout;
  o que se misturava era o executável final, que todos gravam no mesmo lugar. O `cargo-pinned`
  copia o executável na mesma trava do build (`scripts/test-cargo-pinned.sh` prova que o build de
  outro checkout não muda a cópia).
- **Jobs e teto pela memória livre (06/11/2026).** `cargo test -p hangar-server --lib` com o `-j 2` fixo:
  os dois `rustc` do `hangar_server` (normal e de teste) juntos, um deles medido em 9,3 GB (2,1 GB em
  RAM e 7,2 GB em swap), com ~18 GB já ocupados pelas sessões abertas; o swap passou de 35 GB e a
  máquina parou. Daí os 9 GB por job: é o pior caso medido (o build de teste); o release incremental
  ficava em ~3,2 GB em 23/10, então o `-j` sai conservador para `build`. O `MemoryHigh` faz o kernel
  recolher primeiro a memória do build, mas não limita o swap, que segue comum.
- **Mensagens com carimbo.** `npm run i18n:compile` do front (core junto): 18–22 s e 670–830 MB
  antes; 0,7 s e 72 MB sem mudança em `messages/`. Saída igual à do `paraglide-js compile` direto
  (hash da árvore em `scripts/test-i18n-compile.mjs`).
- **Cache de transformação do Vitest** (`experimental.fsModuleCache`). Suíte do front: 382 s sem,
  348 s na primeira rodada com ele, 310 s com ele quente; os mesmos 2.300 testes passando, um a um.
  Core: 32 s → 25 s, os mesmos 1.531.
- **Seleção do front pelo core.** Arquivos do front escolhidos pelos nomes que o diff mudou: em
  commits recentes, `format.ts` 14 arquivos (76 pelo arquivo inteiro), `activity.ts` 11,
  `updateAll.ts` 12, contra 326 que importam o core. Antes, nenhum teste do front rodava.
- **Memória na verificação.** `verificar-local` rápido de um commit com uma linha no
  `hangar-server` e uma no front: as duas rodadas passaram, com 10 GB livres; a espera não disparou,
  então o ganho sob pouca memória não foi medido.
- **Não entrou, por mudar o resultado ou não render:** tipos das mensagens em `.d.ts` com `.js` sem
  JSDoc (suíte do front 382 s → 242 s, mas o `svelte-check` passa de 0 a 14.257 erros nos `.js`
  gerados, e compilar as mensagens vai de 15 s a 77 s; em 25/12/2026 entrou outro `.d.ts`, com os `.js`
  intactos e fora do projeto:
  [evidência](frontend.md#tipos-das-mensagens-num-arquivo-compacto-25122026)); uma cópia só das mensagens (o runtime do
  front tem outra estratégia de idioma, e 20 testes do app trocam o idioma no runtime dele, que o
  core passaria a seguir); `tsc` incremental no core (7,8 s, 4,1 s, 7,7 s: ganho instável).

## Verificação local em paralelo (09/10/2026)

A rodada inteira levava ~27 min no Linux, com os passos em fila: rust 176–247 s, backend 718–755 s,
front 366–448 s, mobile 97–114 s, nativo até 150 s. Um passo instável custava a rodada inteira, porque
o registro só era gravado quando todos passavam, e com o Node 26 do sistema front e mobile falhavam
em massa (o jsdom fica sem `localStorage`).

Medido nesta máquina (24 núcleos, outras sessões trabalhando, load average até 29), `--tudo`, padrão
de 4 processos: preparo 24 s; rust 177 s, backend 180 s e nativo 12 s em faixas próprias; front 318 s
e mobile 139 s na mesma faixa; shell, statusline e pi 8 s. Caminho crítico ≈ 8 min.

- **pytest-xdist com `--dist loadfile`.** O backend sozinho: 755 s em fila; com xdist, 171 s com 4
  processos, 95–117 s com 8 a 16. Arquivo inteiro por processo porque há testes com nome fixo de
  sessão tmux (`cp-test-termsock`), que colidiam quando o mesmo arquivo se dividia.
- **A suíte dependia da ordem dos arquivos.** Em fila, na ordem alfabética do CI, passava; repartida,
  cada rodada quebrava um arquivo diferente, e cada um passava sozinho. Quatro origens: o Timer de
  confirmação de entrega do `app.api` (~8,5 s) sobrava de um teste e falava com o tmux no meio do
  arquivo seguinte (`test_api.py` → `test_terminal_observer.py`, e por tempo o
  `test_create_modelo_api.py`); e `test_codex_wrapper.py` tirava `app.adapters` do `sys.modules`
  sem devolver, e o pacote reimportado nascia sem o atributo `adapter`; e `test_sync.py` recarregava
  o `app.api` (`importlib.reload`), trocando o `app` global, e o `test_create_modelo_api.py` seguinte
  perdia o serviço de contas Codex que tinha montado; e, na tomada da porta pelo Python, os dois
  `uvicorn.Server` saíam fora de ordem e deixavam o tratador de `SIGTERM` de um servidor encerrado
  instalado, com o que o `sse-starlette` ligava o `should_exit` global e toda resposta SSE seguinte
  saía vazia (`No response returned` no `test_internal_side_events.py`). O conftest restaura os
  sinais e esse estado ao fim de cada teste. Detector usado: um plugin de
  pytest que lista as threads vivas ao fim de cada arquivo; o terceiro, por bissecção da ordem; o
  quarto, imprimindo o tratador de `SIGTERM` ao fim de cada teste.
- **Preparo único.** Com os passos em paralelo, um `cargo build` de uma faixa reescrevia binário que
  outra executava, e o pytest chegava antes das sondas de contas (~30 falhas falsas). Os passos não
  compilam mais nada no Linux.
- **Duas faixas, e seleção por quem importa (22/10/2026).** No notebook (12 núcleos, 23 GB), uma
  rodada rápida que mexia em `backend/app/transcript.py`, `packages/core/src/format.ts`, um crate de
  base e o nativo levou mais de 49 min, com load 21 e 13 GB em swap; a máquina ficou inutilizável.
  Com uma faixa por passo pesado, cargo test (12 threads lançando tmux e servidores), pytest com 4
  processos, svelte-check e vitest rodavam juntos: o `it` do `hangar-server` foi de 148–172 s para
  954 s, com 19 falhas de prazo por carga. A palavra solta `transcript` escolhia 63 arquivos de teste
  (14 o importam). O core é reexportado inteiro pelo `index.ts`, e `vitest related` sobre um arquivo
  dele puxou quase todos os testes do front (mais de 40 min). Agora: os passos de cargo dividem uma
  faixa e o resto outra; `RUST_TEST_THREADS=4`; o front só roda os testes dele com arquivo do front
  mudado (tipos seguem pelo `tsc`/`svelte-check`); o backend casa `app.x`, `from app import ... x` e a
  linha só com o nome num import em várias linhas.
- **Teto de tamanho no `target` da árvore fixa.** Ela reaproveitava a compilação (0 recompilações
  na mesma árvore), mas o `crates/target` só crescia: 52 GB em três dias, 20 GB de sessões
  incrementais e 32 GB de `deps` com hashes que nenhum build seguinte usa. Poda por idade não serve
  (tudo tinha menos de três dias, e o disco é `noatime`). Acima de `HANGAR_VERIFICAR_TARGET_GB`
  (padrão 40), o preparo limpa e a rodada compila do zero.
- **O vitest usa `--maxWorkers`** com os processos configurados: os `vitest.config` limitam a 2 forks
  para várias sessões não encherem a RAM, e aqui a verificação roda sozinha na fila.
- **Dois testes do `hangar-server` liam a configuração de quem roda:** o tmux isolado lia o
  `~/.tmux.conf` (`base-index 1` mudava o alvo `=test:0.0`), e um `core.hooksPath` global fazia o
  remoto do teste de vagas ignorar o `pre-receive`. Agora `-f /dev/null` e o `core.hooksPath` do
  próprio remoto.
- **Cache Rust do CI.** O cache do `server` no Windows tinha 5,5 GB; com o macOS (2,8 GB) e o do
  backend, o repositório chegava ao limite de 10 GB, e o GitHub despejava o do Linux: o PR #118 deu
  `Cache not found` no `server-Linux` e compilou do zero (5 min 25 s de testes, 7 min 46 s de
  release, 1119 s no job). Os jobs que guardam `crates/target` compilam sem incremental e com
  depuração só de linhas, e as chaves ganharam `-v2-`: o `save` só grava quando a chave exata não
  existe, e sem chave nova o cache enxuto nunca seria gravado.

## Verificação local leve (11/11/2026)

A rodada rápida de um commit que mexia em `crates/hangar-server`, `desktop-native` e `mobile` morreu
três vezes no notebook (12 núcleos, 23 GB, ~9 GB disponíveis com as sessões abertas), e uma delas
travou a máquina. O passo Rust do rápido rodava `cargo test -p hangar-server`: os ~6.300 testes do
crate a cada linha mexida.

Medido nos registros de `~/.local/state/hangar-verificacao` (andamento e logs dos passos):

| Rodada | Plano | Compilação | Testes | Passo Rust |
|---|---|---|---|---|
| 10/11 15:48, `09decf7e8d` | só `rust_rapido` | 19 min 17 s | ~15 min (`it` 694 s, lib 138 s) | 2.051 s |
| 10/11 17:34, `816086efcb` | `--workspace`, front ao lado | 140 min 33 s | ~16 min | 9.413 s |
| 11/11, três tentativas | rust, mobile ao lado | não terminou | — | sem linha de fim |

No último dia: 44 rodadas, 26 passaram, 10 falharam, 8 morreram por fora; o `rust_rapido` levou em
média 39 min. No GitHub, em 38 dias: 983 execuções do `CI` em PR, mediana de 12 min, 114 falhas; o
`Server` (testes Rust, a cada push em branch) 289 execuções, mediana de 25 min, 17 falhas. Das
últimas 11 falhas do `CI` em PR, nenhuma era de Rust (9 no `backend`, 4 no `passos`). A verificação
local custava mais que o CI que ela poupava.

- **Por que a memória acaba.** O `cargo test` compila a biblioteca do `hangar-server` duas vezes ao
  mesmo tempo, normal e de teste: 253 mil linhas, 8,5 a 9,3 GB por `rustc` (seção "Build e teste
  locais rápidos"), ~18 GB juntos. O único teto era o do `memory-scope`, 70% da RAM total, que
  deixava a verificação tomar 16,6 GB com 9 disponíveis. A checagem de 6 GB da segunda faixa rodava
  antes de o cargo alocar e sempre passava.
- **A conferência dobra igual.** `cargo check --workspace --all-targets` na árvore fixa, `-j 4`, com
  teto de 5 GB (7 GB disponíveis): as ~400 dependências em 76 s; depois os dois `rustc` do
  `hangar_server` juntos, 3,8 GB o normal e 4,7 GB o de teste (RAM + swap, amostra a cada 2 s de
  `/proc/<pid>/status`), 8,4 GB somados, ainda subindo depois de 8 min 36 s. A medição não
  terminou: o Claude Code encerrou o comando, que rodava em segundo plano com a sessão ociosa,
  porque a memória da máquina ficou crítica. Daí as duas conferências em fila.
- **Em fila: 230 s e 5,2 GB de pico.** O passo novo no commit `30d2c14218` (o que travou a máquina),
  com 13,9 GB disponíveis e as dependências já conferidas: 230 s. A biblioteca em modo de teste
  sozinha, 1 min 41 s e 5,15 GB; depois a normal, 3,89 GB, e o `it`, 2,89 GB, 2 min 07 s. Nunca dois
  `rustc` do servidor ao mesmo tempo, e a de teste não foi conferida de novo na segunda etapa (o
  grafo de features é o mesmo). A memória disponível não desceu de 10,2 GB. Os 7 GB do
  `HANGAR_VERIFY_CHECK_GB` são o pico de um `rustc` mais 2 GB de folga.
- **Testes dos crates menores: 2 min na primeira vez.** No commit `3b19555a38`, que mexe só no
  `hangar-workflows`, o passo levou 342 s: as duas conferências, 1 min 39 s e 2 min 01 s; depois os
  testes sem o servidor, que compilaram 117 crates em 46 s (o outro grafo de features, pela primeira
  vez) e rodaram 37 executáveis em 74 s. O `target` da árvore fixa foi de 33,1 para 36,6 GB,
  somando os artefatos de conferência dessa árvore e a segunda cópia das dependências.
- **Rodada morta sem linha de fim.** Nas três de 11/11 o journal não tem morte por falta de memória
  (nem do kernel, nem do `systemd-oomd`) e o registro de andamento não tem `fim`: quem mata é quem
  chamou, com um sinal que não passa por trap. Cada passo é sessão própria (`setsid`), então o build
  podia seguir vivo com a trava de build; por isso o vigia que encerra o grupo.
- **Compilar em fila usa o comando do CI.** `cargo test --locked --workspace --lib --no-run` antes do
  resto é o que o `server-jobs.yml` faz quando a suíte roda num job só (macOS), pelo mesmo motivo; `--workspace`
  nos dois mantém o grafo de features.
- **`ionice` não age nesta máquina.** O disco usa `kyber`, e classe de E/S só vale no `bfq`. O
  `nice` age entre as sessões: dentro de `app.slice` o controlador de CPU não está ligado.
- **O passo do Windows estava quebrado desde 10/11.** O roteiro vai sozinho para a VM e o
  `exec bash memory-scope` do topo saía com 127 (provado copiando só o arquivo). Sem o
  `memory-scope` ao lado, roda direto.
- **Não entrou:** dividir o alvo com o da pasta de trabalho (o cargo separa os crates do workspace
  pelo caminho do checkout, e a árvore fixa já tem as dependências: uma linha `Compiling` por
  rodada); soltar a trava de build durante os testes (o `it` tem testes de prazo que falham sob
  carga); mais threads no `it` (sem medição).

## Build Rust e CI menores (09/10/2026)

Issue #142. Um executável por arquivo de `crates/hangar-server/tests/` (94), cada um com o servidor
inteiro; perfil `dev` com depuração completa para quem não passava a variável do CI; e o CI ligando
LTO fat com uma unidade de código em todo push.

Medido num Intel Core i7-13700K (16 núcleos, 24 threads), 32 GB de RAM, SSD NVMe PCIe 4.0 com
btrfs, Linux 6.18, Rust 1.98.1 e `CARGO_BUILD_JOBS=12`: `cargo test --workspace --no-run` do zero
em `crates/`, depois tocando `src/lib.rs` e um arquivo de teste e rodando
`cargo test -p hangar-server --no-run`:

| | Antes (perfil padrão) | Antes (`line-tables-only`) | Depois |
|---|---|---|---|
| Compilação do zero | 79 s | 58 s | 55 s |
| `target` | 42,7 GB | 15,6 GB | 4,3 GB |
| `debug/deps` | 35,9 GB | 11,9 GB | 2,0 GB |
| Executáveis acima de 100 MB | 95 | 41 | 4 |
| Tocar `src/lib.rs` | 68 s | 47 s | 7 s |
| Tocar um arquivo de teste | 1 s | 0 s | 3 s |
| `target` depois dos dois | 84 GB | 30 GB | 5,5 GB |

Testes listados: 1651 no `hangar-server` e 1739 no workspace antes; depois da junção os mesmos (os
testes novos das correções abaixo vieram depois da medição).

- **Seis executáveis à parte.** `workspace_unavailable` esvazia o `PATH`; `runtime_diagnostics` e
  `terminal_diagnostics` instalam o logger global e contam avisos exatos; `contract_local_policy`
  troca `HOME`, `USERPROFILE` e `TZ`; `costs_hook` (os três de custos) instala o gancho de pânico do
  servidor, que tirava a mensagem de falha de todo o `it` (duas falhas apareceram sem motivo antes
  da separação).
- **O limite do diário atravessava os arquivos.** `groups_routes` e `groups_legacy` esperavam o
  mesmo `rust.groups_restore_failed` para `s0`; no mesmo processo o segundo nunca chegava
  ("condição não chegou em 5 s"), porque o `warn_limit` é do processo. A chave do diário ganhou o
  destino (o Python do servidor): em produção há um só, e cada servidor de teste tem o seu. Um
  `DiagClient` próprio por limitador mudaria a produção, porque o cliente é criado em vários pontos.
- **Três intermitentes que a junção expôs no Windows**, corrigidos na causa:
  - `costs/origins` dava a pasta por igual quando a skill nova nascia no mesmo degrau do relógio do
    sistema de arquivos (1 a 16 ms no Windows) da mudança anterior. Data com menos de 2 s da
    varredura agora não vale como "não mudou".
  - `accounts/locks` fazia cada tentativa no pool de bloqueio. A tentativa sobrevivia ao
    cancelamento da espera e podia pegar a trava depois dele; agora roda na própria espera, já que
    o `try_lock` não bloqueia.
  - O `terminal_runtime` lia o arquivo de estado no meio da troca atômica do ator. No Windows 11, 286 de
    392 mil leituras feitas durante as trocas deram acesso negado. O leitor Python de
    `runtime_policy.py` (`session.patch_meta`) está exposto ao mesmo e ficou fora deste trabalho.
- **Um processo só para todos os testes exige higiene de processo.** No Linux, em 12 rodadas do `it`
  inteiro, três falharam por recursos de um teste que outro segurava:
  - **Filho de `fork` sem `exec`** (a sonda de `ptrace` do `uploads_store` e o filho parado do
    `accounts_catalog`) carregava cópias de todos os descritores do processo: o socket que outro teste
    fechou continuava aceitando conexão. O filho agora fecha o que herdou (`close_inherited_fds`).
  - **Porta "fechada" tirada de um listener solto** voltava a outro teste, que respondia no lugar. Agora
    é a porta 1 (`refused_address`), que o kernel nunca sorteia; o auxiliar confere uma vez que ela
    recusa e para com o motivo se algo escutar ali. Reservar com
    `bind` sem `listen` não serve: no macOS a conexão fica pendurada em vez de recusar.
  - **Executável gravado e rodado em seguida** podia dar "Text file busy" (ETXTBSY): um filho de outro
    teste, nascido enquanto o arquivo estava aberto para escrita, herdava o descritor. Quem grava agora
    é um `install` à parte (`write_executable` no `it`, `write_test_executable` nos testes de `src/`).
  - **"A porta fechou" logo depois do `stop`** espera a recusa com prazo (`assert_closed`), pela mesma
    janela entre o `fork` e o `exec`.
  - **Lease e portas reabertos logo depois de soltos**: um filho de outro teste, entre o `fork` e o
    `exec`, carrega por instantes a cópia do descritor (a trava do `flock` é da descrição aberta). O
    teste espera até 2 s (`lease_when_free` e o reinício do `plugin_loopback`). A produção tem a
    mesma janela, já que o servidor lança processos o tempo todo; trocar o `flock` pela trava do
    `fcntl`, que não passa ao filho, muda o contrato com o `WriterLease` do Python.
  - Os intermitentes de porta do `cano_v2` e do `plugin_loopback` e o do canal privado do `side`
    vieram do #140, com o mesmo conteúdo.
- **Dois que o pytest em 4 processos expôs no CI:** o `git commit` dispara `maintenance run --auto`
  em segundo plano, e o `maintenance.lock` sumia no meio da cópia do repositório do teste (a suíte
  desliga a manutenção automática); e o Codex deixava filhos em segundo plano (o clone dos plugins
  curados) escrevendo na pasta temporária do escritor de `config.toml`, e salvar as opções falhava
  ao apagá-la. No POSIX o Codex nasce num grupo de processos próprio (`_OwnGroup`), com o mesmo
  contrato do Job do Windows: prazo de saída, grupo encerrado e fim confirmado. Conserto no Python
  por decisão do dono: é defeito do que já existe, não recurso novo.
- **Intermitentes antigos do macOS, já presentes na `main`:** o `state::live` exigia nenhuma
  releitura logo depois de armar o observador, e o FSEvents entrega com atraso a criação das pastas
  do próprio teste; agora o teste espera o observador assentar. O `cargo test` do Server roda com
  `--no-fail-fast`: sem ele, o primeiro executável que falhava escondia os outros, e cada rodada do
  macOS mostrava um intermitente diferente.
- **Reexecução com nome curto passava sem testar nada.** No `it` o nome ganha o módulo; o filho com
  `--exact <nome>` rodava 0 testes e saía 0. Prova: com `assert_ran_one` e o nome antigo, os cinco
  falharam com `running 0 tests`.
- **Features iguais entre `-p` e `--workspace`.** `alloc` no `serde`/`serde_json` (vindo do
  `schemars` de teste do `hangar-codex`) e `signal` no `tokio` (do `hangar-cano`) faziam
  `cargo test -p hangar-server` e `--workspace` compilarem o servidor duas vezes, com uma cópia de
  cada. O `resolver.feature-unification` resolveria, mas no cargo 1.98 ainda pede `-Z`.
- **O Native não era lento por cache despejado.** Na `main` (run 37998405378) o cache foi achado nos
  três sistemas e o release levou 869 s (Linux), 1130 s (Windows) e 1392 s (macOS): o LTO fat com
  uma unidade de código, mais o GPUI vendorizado recompilando a cada checkout, porque o cargo julga
  crate de caminho pela data dos arquivos. Os 74 crates do job Linux do Server eram o
  `cargo install cargo-zigbuild`, não o release.
- **Com LTO as dependências saem em bitcode**, e o cache da `main` (`dist`) não serve ao `release`
  da branch. Por isso a chave leva o perfil, e o job `cache-release` da `main` grava o cache do
  `release` só quando as dependências mudam. O perfil nomeado no `Cargo.toml`, e não variável de
  ambiente, deixa os dois perfis em pastas próprias e sem valor a espelhar entre os jobs.
- **Cache do Actions em 10,98 GB** (limite 10 GB) antes: `server-v2` 2,5/2,2/1,6 GB, `native-*`
  0,8–0,9 GB, `backend-rust` 0,6 GB e 0,8 GB de uma chave sem `v2` que nenhum workflow usava.

## CI do Rust: publicar só na main e no canal (05/10/2026)

Medido em 05/10/2026, duração de cada job no GitHub (`gh run view --json jobs`), duas rodadas verdes
de cada lado. Antes, todo push em qualquer branch compilava release com LTO fat nos três sistemas e
publicava `native-<branch>`/`server-<branch>`:

| Job | Antes (2 rodadas) | Depois, branch comum |
|---|---|---|
| Native Linux | 858 s · 751 s (release) | `check` 868 s frio · 277 s com cache |
| Native Windows | 1077 s · 1357 s | não roda |
| Native macOS | 1197 s · 1410 s | não roda |
| Server Linux | 490 s · 561 s (teste + release) | `test` 262 s · 212 s |
| Server Windows | 857 s · 1029 s | `test` 504 s · 486 s |
| Server macOS | 872 s · 422 s | não roda (Server: só os testes) |

- **A regra saiu sem querer no mesmo dia.** O `cd1e36ca2` (`Revert "Merge ci/faster-builds…"`,
  sem motivo na mensagem) entrou pela branch `hangar-server-parte1` e não foi pedido. A otimização
  de 09/10 (LTO só na `main`, cache enxuto) foi escrita em cima do CI já revertido, e as branches
  voltaram a compilar e publicar pré-release a cada push. Em 10/10 a regra voltou sobre o CI de
  09/10: o build por sistema com publicação no próprio job ficou, e os passos de release, contrato
  do cano e publicação passaram a depender de `COMPILA`/`PUBLICA`. O canal virou `beta`; o
  `hangar-server-parte1` já tinha sido mesclado.
- **O `check` do nativo usa `cargo build`, não `cargo check`.** O perfil dev otimiza as dependências
  (`opt-level = 3`). O `check` as refazia só em metadados, 373 s a frio, além do `test`. O `build`
  confere o mesmo binário e deixa pronto o que o `test` usa: o `test` caiu de 525 s para 28 s.
- **Numa branch comum o job do Server se chama `testes`, não `build`.** Ele só roda o `cargo test` e
  o pytest do runtime; com o nome `build`, quem olhava um PR achava que o build de release tinha
  voltado (11/10/2026). O id do job continua `build`, e o nome segue a mesma condição do `COMPILA`.
- **O contrato do cano só roda onde há binário de release** (main, canal, `workflow_dispatch`).
  Numa branch comum ele não roda; quem mexe no `cano.py` confere com o `workflow_dispatch`.
- **Releases de branch antigas continuam publicadas.** Uma branch que parou de publicar e já tinha
  `native-<branch>`/`server-<branch>` segue servindo a última versão a quem estiver nela, porque o
  `rust_release.py` só recua para a main quando recebe 404.


## CI: testes em paralelo e cancelamento do run substituído (19/10/2026)

Medido nos runs de 19/10 (GitHub Actions, runners comuns de 4 vCPU; macOS de 3): Server levava
25–63 min e Native 5–52 min por push na main. O tempo ia em três lugares. O passo `dist` (LTO
completo, uma unidade de código) leva 11–36 min por sistema mesmo com o cache restaurado, porque só o
crate do app recompila e o link otimizado é sequencial. No `server.yml` os testes (`cargo test
--workspace`, 8–20 min) rodavam antes do build no mesmo job, então o job durava a soma. E o grupo de
concorrência da main não cancelava: cada push esperava o run anterior inteiro, com 20–28 min de fila
medidos. O cache do repositório estava em 9,8–10,6 GB do teto de 10 GB, com duas cópias do
`native-check-Linux` (chave nova não substitui a velha).

Mudou: testes num job paralelo ao build no `server.yml` (o `publish` por sistema exige o artefato dos
testes, então teste vermelho ainda segura a publicação daquele sistema); concorrência por job na main
e no canal, com o `publish` num grupo sem cancelamento; quem grava cache apaga as cópias antigas do
mesmo prefixo; o `check` do Native ganhou o mesmo `touch` do vendor que o `build` já fazia com a chave
exata (a chave inclui o hash do vendor, então a data antiga só é usada com o vendor igual ao
compilado; a data do commit não serve, porque um commit pode ser mais velho que o cache e ainda assim
trazer mudança). O LTO completo ficou: o Jefferson preferiu manter o binário como está.
Consequência: o publish do Linux no Server passa a esperar os builds e testes dos três sistemas
(`needs` de matriz), em vez de sair assim que o Linux terminava.

## Build pendente no CI não é aviso (19/10/2026)

Decisão do Jefferson: quando o commit mais novo ainda não tem o binário do servidor Rust publicado
para o sistema, a atualização vai até o último commit que tem e isso é uma atualização completa. A
pessoa que atualiza não tem como consertar um build pendente ou vermelho no CI; mostrar "Atualização
incompleta: … aguardando o build do servidor Rust" a cada clique era um erro sem saída. Medido no
mesmo dia: a DELPHI-02 ficou em `f086898f` enquanto dois pushes seguidos tiveram testes instáveis de
Windows (`artifacts_truncation…`, `claude_login`) segurando a publicação, e o aviso aparecia nas três
telas. Ao mesmo tempo, o botão de cima do nativo atualizava só o app: a release do `Native` sai antes
do binário do `Server`, o servidor "atualizava" até o commit que já tinha e o app novo instalava
sozinho. Agora o app novo espera o build do servidor desta máquina (`plan()` em
`desktop-native/src/update.rs`), e o aviso, o título "incompleta" e o estado `Pending`/`partial`
saíram do nativo, do PWA e do app; o diário guarda `atualizacao.limitada_ao_binario` como registro
normal.

## Atualização com contrato de API (19/10/2026)

Pedido do Jefferson: o botão Atualizar só aparece quando um clique conclui, atualiza servidor e app na
ordem certa sem perder nada no meio, e não compila a tela na máquina de quem atualiza. Medido no mesmo
dia:

- **O botão de cima nunca levava o servidor.** O app decidia "servidor desatualizado" pela contagem de
  commits, sem saber se o app novo precisava do servidor novo; o `Native` publica antes do `Server`, e o
  clique instalava só o app. A espera pelo build do servidor desta máquina (entrada anterior) segurava
  também o app que não precisava de servidor novo; saiu em favor do `CLIENT_API`.
- **O passo 4 ("Instalando dependências") levava ~2 min 15 s no Windows** só no `vite build` local,
  sempre que a atualização parava antes do topo (DELPHI-02, 15:41). Chegando ao topo, a atualização
  inteira leva 6–17 s (notebook e DELPHI-02). O dist publicado por commit não casava com o commit em
  que a atualização parava (o CI só compila a ponta do push), daí a chave pelas fontes.
- **O app perdia o servidor no meio.** O acompanhamento desistia em 10 min (300 × 2 s) e não era
  retomado depois de reabrir; casar a rodada pelo pid falharia no Windows, onde o lançador do venv
  muda o pid.
- **CI no mesmo período:** `Server` 25–63 min e `Native` 5–52 min por push, com 20–28 min só de fila.
- **Entrada presa no registro do Rust** (fechamento que falhava depois de parar o ator) vinha em laço
  desde 17/10 (`hangar` 1032×, `cx-herda4` 597×) e derrubava a troca de conta no limite com
  `relaunch_initialize`; corrigida no mesmo trabalho.

## Firewall do Windows por porta (07/11/2026)

No Windows 11 de um usuário, cada atualização abria o aviso do firewall para o
`hangar-server.exe`, mesmo depois do "Allow" da versão anterior. O "Allow" cria regra para o
caminho do executável, e o pacote roda cada versão de `~\.hangar\versions\<versão>\bin\`. A
DELPHI-02 (Windows Server 2025) nunca mostrou o aviso porque lá `NotifyOnListen` é `False` nos três
perfis.

Medido na DELPHI-02 com `NotifyOnListen` ligado no Private e um `listener.exe` em pastas novas:
regra de liberação por porta (qualquer programa) cala o aviso; porta sem regra avisa; regra de
**bloqueio** por porta avisa igual. O próprio `hangar-server` 0.1.0.9615 avisou com a regra
`hangar 8765` de pé, porque escuta também a 8766 (convite pela rede local) em `0.0.0.0`, que não
tinha regra. Cancel no aviso cria regra de bloqueio para o caminho da versão, que vence a regra da
porta.

Decisão: `scripts/open-firewall.ps1` cria `hangar 8765` e `hangar 8766` com `-Profile
Private,Public`. Public entra porque só regra de liberação cala o aviso, e o acesso continua exigindo
o token. O instalador usa o mesmo script (e a 5173 quando há tarefa de front). Máquinas já
instaladas recebem pelo passo `2026-11-07-firewall-portas-windows`. Passo de máquina que falha
derruba a atualização inteira, então ele sempre sai com 0 e grava o resultado em
`~/.hangar/firewall-ports`, e o `-Update` como admin completa depois.

O passo roda com `-NoPrompt` (08/11/2026): sem admin, não pede UAC. Antes ele pedia, e a
Jefferson-batis falhou duas vezes (9615→9620 em 07/11, 9615→9717 em 08/11, relatórios `6nfllzka` e
`d34f3uc2`) com a etapa de passos em 600,3 s, o `STEP_TIMEOUT`: a saída parava em "pedindo o UAC".
O `Start-Process -Verb RunAs` fica preso até alguém responder ao UAC, então o `WaitForExit(120000)`
nunca começava a contar; e o pedido vem de um processo escondido, que o Windows mostra só piscando
na barra de tarefas, nem com a pessoa na frente ele aparece.

## Atualização real antes do merge (17/11/2026)

O PR #435 (0.1.0.10824, servidor sem o Python) passou pelos testes do Windows na DELPHI-02 e por uma
tarefa agendada isolada, mas ninguém atualizou uma máquina da versão publicada para ele. Na primeira
atualização real, todas as máquinas Windows falharam (relatórios `7io3oihu`, `pg3xnwua`, `tqeswo2z`,
`mloswr6a`):

- a prova do passo `2026-11-16-servidor-sobe-sem-python-windows` lia o `.vbs` em UTF-16 sem BOM como
  UTF-8 e reprovava toda máquina com a tarefa;
- a volta rodava o `windows-tasks.ps1` da versão anterior, que não reconhece o servidor direto;
- o reinício parava o executor da atualização, filho do servidor direto (item que o próprio PR
  deixou desmarcado);
- aberto direto pelo lançador, o servidor recebia `Path` em vez do `PATH` que o Python lhe passava, e
  nenhuma máquina conseguia criar sessão de Claude ou de Codex.

Os quatro apareceriam na primeira tentativa de atualizar uma máquina de teste e criar uma sessão. Os
testes automáticos do Windows (`verificar-local` roda só o runtime; o `test-windows-tasks.ps1` não
está no CI) não exercitam a atualização nem a criação de sessão.

## Portão do PR compila e testa o que mudou (24/11/2026)

- **Caso.** O dono pediu travas para as regras do `CLAUDE.md` e um portão que não demorasse, não que o
  PR deixasse de compilar Rust. O portão de regras (PR #500) tirou do PR todo teste que não fosse de
  regra, e o único lugar que compilava Rust antes do merge ficou sendo o `scripts/verificar-local`,
  exigido no push e no `gh pr create`. Correção pequena levava 2 h ou mais.
- **Medido na máquina (registros de andamento em `~/.local/state/hangar-verificacao/`, até 24/11).**
  `rust_rapido`: média de 350 s em 61 rodadas, até 908 s; dois `cargo check` do workspace (3 e 3 a
  6 min) e o `cargo test` de 47 crates, ~130 executáveis. Nativo ~113 s, front ~220 s, mobile ~200 s,
  na outra faixa. Fila única: três rodadas de 24/11 esperaram 15, 21 e 33 min. O registro é por árvore
  e o plano é o do PR inteiro: commit de uma linha repetia tudo. Testes intermitentes
  (`hangar-session-tools --test external`, ETXTBSY) obrigavam a repetir o passo inteiro.
- **No CI.** O job das travas do servidor compila as bibliotecas de teste do workspace em ~4,5 min
  com o cache da main. Na main, os testes de unidade do `hangar-server` levam ~13 min num executável
  só, e o passo inteiro de testes 27 min: daí as três fatias.
- **Como fazem projetos Rust grandes** (Ruff/uv, rust-analyzer, Omicron, Zed): na máquina, o editor e o
  teste do crate mexido, nada obrigatório; no PR, o CI compila e testa as áreas que o diff toca; a
  suíte inteira, Windows e release na main. Linker (mold) e debuginfo reduzida já estavam aplicados.
- **Escolha do dono:** CI como portão (regras, compilação e testes do que mudou), `verificar-local`
  opcional e rápido.
- **Medido no PR #505**, com todas as partes acionadas (o PR muda o próprio portão): 17,6 a 18,4 min no
  total; fatias do servidor de 12,6 a 17,2 min; travas e testes dos outros crates de 8,3 a 10 min; desktop
  inteiro 2,5 min; Expo de 1,5 a 2,1 min. Os testes do `it` precisam do `hangar-cano` compilado acima do
  executável, que só a suíte do workspace compilava. A divisão expôs um teste de log que dependia dos
  vizinhos (`connect_account_devices`, interesse do `tracing` em cache; 1 falha em 3 rodadas, 0 em 6
  depois de refazer o cache) e, rodando sobre o merge com a main, um teste que a main quebrou (#503).

## Mudança só nos clientes não compila o servidor (24/12/2026)

- **Caso.** 34 dos últimos 200 PRs mesclados (#1016 a #1239) não tocam `crates/` e mesmo assim compilavam e
  testavam o `hangar-server`. O `gate-areas.py` ligava a pasta inteira do cliente a todo crate que cita algo
  dela e, dali, a todos os que dependem dele: uma linha em `mobile/src/` acionava 8 crates, uma em
  `packages/core/src/`, 104, por causa de testes do `hangar-telemetry` e do `hangar-api`.
- **Escolha.** O teste de um crate não é compilado em quem depende dele, então a leitura feita só por teste
  roda o crate leitor e mais nada. Isso dispensou o crate só de testes com `test-support` que se cogitou: os
  testes ficam ao lado do que conferem e nada privado é exposto. O que o script não reconhece como teste
  (`src/tests.rs`, `cfg(any(test, …))`) conta como produção, o lado seguro.
- **Mensagens.** Dois testes do próprio `hangar-server` liam `messages/`. As conferências das frases foram para
  `crates/hangar-core/tests/messages.rs`, e os códigos de recusa (`CLAUDE_MODE`, `CLAUDE_RELOAD`,
  `CLAUDE_RESUME`) desceram para o `hangar_core::runtime_reply`, a mesma constante que o servidor usa.
- **Medido** passando os arquivos dos 200 PRs pelo `gate-areas.py --null` antes e depois: PRs que acionam o
  `hangar-server`, 185 → 151; entre os que não tocam `crates/`, 34 → 0. Esses 34 rodam agora o
  `hangar-telemetry`, o `hangar-core` ou os dois. As áreas (`server`, `native`, `mobile`) não mudaram em nenhum.
  O tempo de CI poupado não foi medido.
- **Ainda acionam o servidor** `share.ts`, `installCode.fixtures.json` e `app/setup/report.rs` do desktop, lidos
  por testes dele. Nenhum dos 34 PRs os toca.

## CI seleciona os jobs pelo diff e reaproveita a compilação (29/11/2026)

- **Caso.** O Portão compilava os mesmos testes do `hangar-server` nas três fatias, e o `CI` rodava
  backend, web e statusline em todo PR, com o run anterior disputando runners a cada push (PR #603).
- **Medido no GitHub Actions** (referência anterior → beta com a mudança): job de backend 10m55s →
  8m19s; compilação dos contratos Rust do backend 8m20s → 5m16s; caminho Rust do Portão 18m30s →
  14m41s; soma dos runners dos jobs Rust do Portão 58m44s → 41m07s; Vitest web, maior fatia, 4m27s →
  2m07s; Vitest Expo, maior fatia, 4m50s → 4m04s. A fila dos runners varia entre execuções.
- **Por que o push mantém tudo.** O `package.yml` só publica o pacote com o `backend` verde num run de
  push do mesmo commit, e o `dist` alimenta a tela publicada; pular qualquer um deles no push da `main`
  ou da `beta` seguraria a publicação.
- **Custo.** As fatias dependem do arquivo de executáveis da própria execução (~2 GB na beta, expira em
  um dia), baixado antes dos testes.

## Portão de merge (22/11/2026)

- **Medido no PR #500 (24/11/2026).** Com todas as partes acionadas, 6 min 51 s: servidor 6 min 24 s,
  desktop 2 min 35 s, Expo 1 min 11 s, regras do diff 32 s. No PR #501, temporário, tirar o
  `code_mode` do `new_session` deixou o `merge-gate` vermelho em `new_session_says_every_open_field`.
- **Caso.** O PR #460 guardou o Code Mode no `appearance.json` do desktop, contra a regra da abertura
  única, que estava escrita no `CLAUDE.md`. O dono pediu uma trava que bloqueasse isso, porque regra
  escrita não obriga. As travas viraram testes (PR #482), mas a regra da main não exigia check
  nenhum: teste vermelho não impedia o merge.
- **Primeiro portão (PR #488), refeito em 24/11/2026.** Rodava no PR as suítes inteiras do servidor
  (Linux e Windows), do desktop e do Expo para proteger poucas travas. Nos runs verdes em que tudo
  rodou (PRs #497 e #498) levou 37 e 38 min, com o Linux em 22 e 24 min e o Windows em 37: o Windows
  é experimental, não barrava, e mesmo assim o portão o esperava. No PR #499 o passo de testes do
  Windows passou de 54 min, contra 24 e 25 min nesses dois runs.
- **Desenho de 22/11 a 24/11** (refeito em [Portão do PR compila e testa o que mudou](#portão-do-pr-compila-e-testa-o-que-mudou-24112026)). O PR rodava só as regras. As do diff saem em segundos; as travas do servidor e do
  desktop compilam só o alvo de teste delas e filtram por nome. As suítes ficaram no push da main e do
  canal, onde o teste vermelho segura a publicação daquele sistema. O preço é teste quebrado que não seja de regra
  aparecer depois do merge: na rodada anterior do #499 o portão antigo pegou dois.
- **Travas de linha nova (24/11/2026).** O `check-rules.py` olha só o que o diff acrescenta: componente
  `.svelte` novo, `claude-pocket` em código, `KeyboardAvoidingView` do `react-native`, vibração fora do
  `src/ui/haptics.ts`, `baseUrl` cru em chamada e `new-session` fora do `session_open/`. O que já existia
  não conta, por isso não há teto nem lista de exceções: 4 arquivos do Expo com `expo-haptics`, 2 chamadas da
  web com `baseUrl` e 4 usos de `new-session` que não abrem agente por fora (shell separado, runner de projeto,
  janela de login do Claude e atalho) seguem como estão. A saída é `HANGAR_<REGRA>_AUTORIZADO: <motivo>` num
  commit. Rodadas nos 50 merges mais recentes da main, só o #462 ficaria vermelho: criou o `HandoffLine.svelte`
  depois da regra da web.
- **Trava geral do Expo.** O teste recarrega a tela com todo valor guardado no aparelho ligado e exige o mesmo
  pedido. Recarregar importa: os stores leem a preferência ao carregar o módulo, e foi assim que o Code Mode
  entrou no desktop. Fica fora o que o core guarda pelo próprio storage.
- **Leitor do plugin no teste do core.** O kit de teste do plugin só roda dentro do Claude Code; o
  `contextRefs.ts` dele é TypeScript puro, e o core roda os casos compartilhados nele também.
- **Julgamento fica no CodeRabbit, em `warning`.** São 10 checagens no `.coderabbit.yaml` (o plano Advanced
  aceita 20). Em `.coderabbit/pre-merge-checks/` cada uma viraria check do GitHub, e o inconclusivo
  (`action_required`) seguraria o merge da `pr-review-auto`.
- **Nome que não rodou é falha.** O filtro do cargo e o do vitest passam verdes com zero testes:
  renomear a trava a tiraria do portão sem aviso.
- **Nunca o workflow do servidor no PR.** O portão antigo chamava o `server-jobs.yml`, que pede
  permissão de escrita por causa da publicação. O atual não o chama e tem só leitura.
- **Áreas do desktop pela cadeia de dependências.** O filtro do `native.yml` listava
  `hangar-api` e `hangar-workspace`, mas o desktop também depende de `hangar-local-server` e
  `hangar-video`: mudança neles não rodava o `Native`. O `gate-areas.py` segue os `path` dos
  `Cargo.toml` (inclusive os `workspace = true`), e o filtro do `native.yml` ganhou os dois.

## LTO leve no servidor (25/12/2026)

No build publicado, quase todo o tempo é do próprio `hangar-server`, que nenhum cache cobre. As duas versões compiladas do
zero, uma depois da outra, na mesma máquina do GitHub (run 51742401202, uma rodada por sistema):

| | LTO completo, 1 unidade | `thin` (Linux 1 unidade, Windows 4) |
|---|---|---|
| Só o `hangar-server` no Linux | 26 min 27 s | 20 min 18 s |
| Só o `hangar-server` no Windows | 34 min 49 s | 19 min 52 s |
| Build inteiro no Linux | 32 min 00 s | 26 min 27 s |
| Build inteiro no Windows | 42 min 46 s | 26 min 58 s |
| Binário no Linux | 161 MB | 173 MB |
| Binário no Windows | 214 MB | 251 MB |

Só vale comparar builds na mesma máquina: com o LTO completo, o `hangar-server` levou de 15 a 33 min no Linux da `main` no
mesmo dia (runs 51739258900 e 51707852762).

A velocidade do servidor ficou praticamente igual: subir no Linux piorou 2%, abrir conversa melhorou (run 51764591719). Os dois binários e uma cópia do completo, que mostra o ruído, subiram
alternados na mesma máquina, 40 vezes cada, com 311 conversas geradas. Diferença mediana do `thin` contra o completo:

| | Linux | Windows |
|---|---|---|
| Subir | +2,2% | +0,9% |
| Ler os custos do zero | -0,1% | +0,6% |
| Listar pastas do Arquivo | -1,1% | +0,8% |
| Abrir conversa de 30 MB | -4,4% | -6,1% |
| Abrir o fim da conversa | -6,2% | -3,3% |
| Buscar | -0,4% | +1,5% |
| CPU total | -2,7% | -1,7% |
| Memória no pico | +6,1% (a cópia deu +4,4%) | +4,3% |

Com 4 unidades o Linux passa dos 16 GB do runner: duas rodadas caíram no mesmo ponto, e a que teve swap extra usou 15,1 GB
e mais 4,7 GB dele (run 51727012295). Com 1 unidade o pico foi 10,3 GB. Por isso o perfil tem 1 e só o build do Windows
passa `--config profile.dist.codegen-units=4`. A opção vai no comando e não em variável `CARGO_*` porque variável entra na
chave do sccache também do perfil `release`.

O cache do `dist` e o do `release` mudaram de `server-v3` para `server-v4`: a chave leva o nome do perfil e não o
conteúdo dele, e com ela igual o build restauraria as dependências do LTO completo, sem gravar as novas. Não medido: o
macOS, e sessão viva com terminal.

## Chave do sccache igual no PR e na main (24/12/2026)

No Portão o sccache acertava 11% (126 erros em 142), mesmo em PR que não toca `crates/` (run 51668138272); na `main`,
99%. Eram duas causas:

- **`CARGO_PRIMARY_PACKAGE`.** O Cargo a define só para os pacotes escolhidos no comando, e o sccache 0.21.0 põe na
  chave toda variável `CARGO_*` fora da lista de exceções dele. A `main` compila com `--workspace` e o PR com
  `-p hangar-server`. Num workspace de três crates com o sccache 0.21.0, `--workspace` e depois `-p c`: direto, 1 acerto
  e 2 erros; pelo intermediário que o script gera, 3 acertos.
- **Features do `rcgen`.** O `hangar-connect` o pedia nos testes com as features padrão (`pem`, `ring`), e o `dimpl` só
  com `aws_lc_rs`. A dependência de teste vale no `--workspace` e não no `-p hangar-server`, então mudavam o `rcgen` e
  quem depende dele: `dimpl`, `str0m-proto`, `is`, `str0m-aws-lc-rs` e `str0m`. O teste agora pede só `aws_lc_rs`. Pela
  resolução do Cargo no Linux, era a única diferença de features nos comandos dos jobs `server` e `server-prepare`, e
  não sobrou nenhuma.

O intermediário roda em bash. Com `#!/bin/sh`, o dash do Ubuntu descartava as variáveis com hífen no nome, e os testes
que leem `CARGO_BIN_EXE_hangar-cano` ou `CARGO_BIN_EXE_hangar-fixture-mcp` não compilavam no Portão (run 51679478689).

O Windows segue com o sccache direto: o Cargo não executa script de shell como wrapper, e o Portão não compila lá. Se o
intermediário não executar ou perder variáveis, o script avisa e usa o sccache direto. A primeira execução da
`main` depois do merge recompila tudo uma vez, e só depois dela o PR passa a acertar. A taxa no CI ainda não foi
medida.

**Macros no cache e sccache 0.23 (27/12/2026).** Até a 0.21 o sccache não guarda macro (`proc-macro`), e cada job a
recompila mesmo com o resto em cache. A 0.22 a guarda com `SCCACHE_CACHE_PROC_MACROS=1`, que o script exporta; com MSVC e
sem `-C linker` ela segue fora do cache. Medido numa máquina de 24 threads, `check` do `desktop-native` do zero em duas
worktrees, com `-j 8`. A CPU dos `rustc` foi amostrada em uma rodada de cada:

| sccache | Tempo | CPU dos `rustc` |
|---|---:|---:|
| 0.19 sem acerto entre worktrees | 92 s (uma rodada) | não medida |
| 0.19 com acerto nas dependências, sem as macros | 62 a 79 s (quatro rodadas) | 579 s |
| 0.23 com as macros | 50 s (uma rodada) | 322 s |

O acerto entre worktrees também mudou: a 0.19 punha o `CARGO_TARGET_DIR` do `cargo-pinned` na chave, e a segunda pasta de
um projeto mínimo acertava 0 de 9. Na 0.23, 8 de 11. O ganho no CI não foi medido.

## Oito testes ao mesmo tempo e mensagens fora do Vitest (26/12/2026)

Dez rodadas de cada parte no `ubuntu-latest` de 4 núcleos, só a execução, sem compilar. Antes: `main` em 4237e2365 (run
51925767042). Depois: runs 51934854564, 51937774847, 51943601688 e 51948132412.

| Parte | Antes | Depois |
|---|---|---|
| `it` | 235 s | 107 s |
| `it_domain` | 163 s | 85 s |
| `it_surface` | 85 s | 95 s |
| Unidade do servidor | 37 s | 24 s |
| Outros crates | 236 s | 195 s |
| Expo, fatias 1 e 2 | 278 e 258 s | 122 e 75 s |
| `@hangar/core` | 112 s | 24 s |

- **Threads.** O teste do servidor quase sempre espera um processo ou a rede. Com 16 o ganho sobre 8 foi pequeno (130 s
  contra 155 s no `it`). Windows e macOS seguem no padrão: não foram medidos.
- **Divisão.** Os testes do navegador remoto foram do `it`, o mais longo, para o `it_surface`, o mais curto.
- **Mensagens.** O Vitest reescrevia e avaliava os 20 MB compilados pelo Paraglide a cada arquivo de teste.
- **Avisos de terceiros.** A conferência levava 1,7 min dentro do job `native` (4,9 min) sem depender da compilação; virou
  o job `native-notices`, que o `merge-gate` também exige.
- **O que as 8 threads revelaram.** Entre o `fork` e o `exec`, o processo que um teste abre herda os arquivos dos outros:
  script recém-gravado dá ETXTBSY, socket e trava fechados seguem ocupados. Script de teste sai por
  `write_test_executable`/`write_executable`; o resto espera o recurso ou não depende de ele estar solto. Cache por
  endereço também misturava testes, porque a porta se repete.
- **Um teste segurava os outros crates por 46 s**: o pid 101 do cenário existia no runner, e o fechamento esperava aquele
  processo sair.
- **`server-crates` em duas partes.** Era o job mais longo: no run 51969377294, 10 min 39 s, com 286 s compilando e 232 s
  rodando os executáveis um depois do outro. Dividido, deu 5 min 27 s e 5 min 16 s (run 51971136122). A divisão só entra quando o
  PR recompila a base dos crates.
- **O que ainda segura o Portão é compilar.** Sem fila, a mediana de 14 PRs que recompilam quase tudo era 10,1 min. Este PR
  deu 9,6 e 11,1 min antes da divisão e 9,7 depois. A biblioteca do `hangar-server` leva 240 s no runner e compila em
  quatro jobs, agora os mais longos. No perfil do rustc, metade do tempo é descobrir quais versões de cada função
  genérica gerar, espalhado, sem um tipo que domine.
- **Tentado e descartado:** passar as tarefas do Tokio por `Box` tirou 30% das versões geradas (507.748 para 352.885) e
  não encurtou a compilação (143 s antes, 158 s depois, na mesma máquina). O caminho que resta é dividir o crate.

## Integração do servidor compilada em cada parte (25/12/2026)

No Portão, o `server-prepare` compilava os três executáveis de integração e mandava o arquivo para quatro fatias, que
só começavam depois dele. No run 51711603175 foram 536 s de preparo e até 215 s de fatia, 12 min 38 s do começo do
preparo ao fim da última, de um Portão de 13 min 57 s. Nos sete PRs anteriores o preparo levou de 430 a 617 s.

O arquivo servia para compilar uma vez só, quando o PR errava quase todo o sccache. Com a chave igual à da `main`, um PR
que só muda o `hangar-server` acerta 97% (runs 51692660819 e 51689853292), e cada parte pode compilar o que é dela. Medido
com o código da `main` (run 51718197288), compilação e execução: `it` 63 + 220 s, `it_domain` 64 + 152 s e `it_surface`
71 + 111 s, com o job inteiro em 339, 265 e 232 s. Num PR soma-se a compilação da biblioteca do servidor, que o
sccache não tem. PR que mexe em crate de base continua recompilando quase tudo, agora em cada parte.

A biblioteca compila três vezes por PR, então o tempo de máquina sobe, mas ninguém mais espera o preparo.

## LTO leve no app nativo (22/12/2026)

O build publicado do app levava quase todo o tempo no LTO completo com uma unidade de código: na `main`, com 99% de
acerto no sccache, o cargo ainda gastava 24 min 52 s no Linux e 36 min 33 s no Windows (run 51064388131). O
`release` sem LTO, com o cache das dependências, gastava 9 min 05 s e 11 min 08 s (run 51021966904). Medido na branch
`ci/measure-thin-lto` (run 51088315714), uma rodada por sistema e quase sem acerto de cache:

| | LTO completo, 1 unidade | LTO `thin`, 4 unidades |
|---|---|---|
| Cargo no Linux | 24 min 52 s | 14 min 28 s |
| Cargo no Windows | 36 min 33 s | 19 min 50 s |
| Binário no Linux | 186 MB | 208 MB |
| Binário no Windows | 220 MB | 232 MB |

O dono aceitou o binário maior em troca do tempo, revendo para o app a escolha de 19/10. Não medido: a fluidez do app e
o macOS, que não teve runner. O servidor ficou com o LTO completo naquele dia: no Windows o `thin` levou 45 min 51 s, dentro da
faixa do completo. Mudou em [LTO leve no servidor](#lto-leve-no-servidor-25122026).

## Testes do servidor em três partes (25/12/2026)

O job de testes da `main` compilava as bibliotecas de teste, depois o resto, e rodava os 406 executáveis em fila. Nos
runs 51707852762 (Linux) e 51707852804 (Windows) foram 27 min 36 s e 54 min 25 s. Em três partes, runs 51722373272 e
51722376731:

| Parte | Linux | Windows |
|---|---|---|
| `lib` | 6 min 51 s | 12 min 40 s |
| `it` | 11 min 15 s | 12 min 26 s |
| `resto` | 9 min 32 s | 20 min 21 s |

Os 406 executáveis de antes apareceram todos nos logs das partes do Linux, cada um uma vez (14.598 testes aprovados; antes,
14.597). A publicação só sai mais cedo quando os testes demoram mais que o build de release, que hoje quase sempre é o
último: nos quatro últimos runs verdes de cada sistema, 4 de 4 no Linux e 3 de 4 no Windows.

- **`lib` e `it` citam os mesmos três crates.** Com `-p hangar-server` sozinho, o cargo muda as features: no Windows a
  `lib` recompilou 29 dependências, e o `--doc` separado levou 8 min 48 s para zero testes.
- **Temporários no disco de trabalho do Windows.** Os testes que gravam SQLite caíram de 297 para 242 s
  (`hangar-memory-service`) e de 168 para 77 s (`hangar-memory`). O disco D vem sem nomes curtos 8.3, que dois testes do
  `hangar-workspace` exigem, então o passo liga a geração.
- **`rust-lld` no Windows não entrou:** a segunda compilação do `resto` caiu só de 211 para 160 s.
- **Só a `it` grava o cache dos testes.** Ele traz as dependências do `hangar-server`; as que só o `resto` usa vêm do
  sccache. Três cópias por sistema não caberiam nos 10 GB do repositório.
- **macOS segue num job só:** a conta roda poucos Macs ao mesmo tempo, e as partes ficariam na fila.

## Servidor Linux e Windows em runs separados (25/11/2026)

No merge do PR #522 (`4853833ac`), os jobs do run único do `server.yml` terminaram assim (UTC): build Linux 20:45,
testes Linux 20:53, build Windows 21:00, testes Windows 21:18. O `publish` tem `needs: [testes, build]`, que espera
a matriz inteira, então o Linux só publicou às 21:18; e o Package, que dispara por `workflow_run` no fim do run,
só montou às 21:19. O Linux pronto esperou 25 minutos pelo Windows, que é experimental. Antes disso a separação
existia só para o macOS (30/10/2026); a frase "Falha do Windows não segura a release do Linux" valia para falha, não
para demora. O Windows foi para o `server-windows.yml`, run próprio com os mesmos gatilhos, e o Package passou a
escutar os dois e a procurar os artefatos de cada sistema no workflow dele.

## Falha do servidor no Windows deixa o run vermelho (28/12/2026)

O Windows estava marcado como `experimental` (`continue-on-error`), do tempo em que dividia o run com o Linux. Com o run
próprio, a marca só escondia a falha: entre 26 e 28/12/2026, 7 runs do `Server Windows` na main tiveram um job de testes
vermelho e terminaram como `success`. O pacote do Windows não saía desses commits, e a tarefa agendada que recebe o webhook
`workflow_run` do GitHub nunca disparava. O Package dispara no fim do run com qualquer resultado e confere os artefatos,
então o Linux publica igual. O `native.yml` segue com o Windows `experimental`: lá os dois sistemas dividem o run, e o
`publish` espera o `build` inteiro.

## O Atualizar da página Sobre não fica mudo (24/12/2026)

O app `0.1.0.16347` (exige a API 72) saiu às 08:00, e o servidor de Windows com a API 72 só às 08:21; até lá o
publicado era o `16261`, com a 70. O botão do topo some nesse intervalo, mas a página Sobre oferecia o Atualizar só por
haver app novo, e o clique caía no caso vazio do `run_local`. Às 08:28 uma pessoa ainda relatou o botão sem efeito, com o
de baixo funcionando: o de baixo busca o alvo na hora, e o do app decidia pelo estado guardado, relido ao abrir, a cada
6 h ou pelo "Procurar", que a linha esconde quando há app novo. A causa saiu do código e dos horários de publicação; o
caso não foi reproduzido num Windows.

## O app do Linux não abria no Ubuntu 24.04 (02/01/2027)

O `.deb` da `native-latest` (0.1.0.18436) instalava no Ubuntu 24.04 e no Debian 13, e o app morria na abertura com
`version 'GLIBC_2.43' not found`. O `native.yml` compilava em `ubuntu-latest`, que passou a ser a imagem 26.04; das
rodadas conferidas na `main`, a mais antiga já nela é a de 25/12/2026. O pacote continuava declarando `libc6 (>= 2.39)`, então
o sistema aceitava instalar. O `.rpm`, o `.tar.gz` e o binário que o app baixa para se atualizar saem da mesma compilação.

No Ubuntu 26.04 limpo havia mais duas faltas: sem o `libxkbcommon-x11-0` a janela não abre, e sem o `curl` o assistente
trava em "Antes de começar, resolva" com o botão de instalar apagado. O `ubuntu-desktop-minimal` não traz nenhum dos dois.

A imagem do Linux entrou na chave do cache de compilação: com a mesma chave, o 24.04 herdaria os executáveis de build
feitos no 26.04, que não rodam nele. O `.tar.gz` não tem como declarar dependência: nele o aviso do `curl` continua.
O `git` entrou nos pacotes pelo mesmo caminho: a instalação pelo pacote não precisa dele, mas o app recém-aberto mostrava
"Não foi possível ler as branches" a quem nunca usou git.
Compilar para uma glibc mais velha com o `zigbuild`, como o servidor, ficou de fora: o app liga em bibliotecas do sistema
(xcb, xkbcommon, alsa), e a promessa publicada já é o 24.04.

## Um botão só na página Sobre (02/01/2027)

A página tinha um Atualizar do app e outro do servidor, cada um com a própria busca, e um terceiro no canal de testes. O do
app já atualizava o servidor desta máquina antes, igual ao do topo, e o dono achou os dois confusos. O botão único decide em
`action` (`desktop-native/src/app/device/about.rs`): primeiro o servidor da conexão que o topo não cobre ou
pula por mudanças locais (no desta máquina, só sem app novo a trocar antes), depois o plano do topo, depois o canal
recém-aplicado. Assim o caminho de forçar continua existindo sem um segundo botão.

Conferido em 02/01/2027 num app de desenvolvimento no Linux, com servidor falso: clique, confirmação, etapa em andamento e
servidor na versão nova marcado "Em dia"; sem rede, o cartão diz que não conseguiu procurar. Não medidos: servidor de verdade,
troca do app pelo botão novo, Windows e macOS.

## Node no Mac sem Homebrew (26/12/2026)

Num Mac sem Node, o `install.sh` parava em "faltam: Node 20+". O instalador do fnm exige o Homebrew no macOS e, com
ele, põe o fnm na pasta do Homebrew, enquanto o comando seguinte chamava `~/.local/share/fnm/fnm`. Medido num runner
`macos-15-intel` limpo (PATH só do sistema, fnm 1.39.0): a versão da `main` parou na etapa 1 com "Checking
availability of Homebrew (brew)... Missing!"; com `--install-dir` e `--force-install` o Node 22 entrou e o servidor
subiu (runs 52014223368 e 52018639506). O Apple Silicon não foi medido: o runner não ficou disponível.

- **A raiz é a que o fnm já usa.** Ele prefere `~/.local/share/fnm` assim que ela existe: criá-la numa máquina com
  `~/.fnm` esconderia as versões e o default que a pessoa tinha.
- **O plist leva o alias `default`.** O `node` do terminal com `fnm env` é `fnm_multishells/<id>`, que muda a cada
  shell: cada terminal novo mudaria o plist e reiniciaria o servidor.
- **A persistência de sessões não roda no Mac.** O salvamento dela é um timer do systemd e o gancho usa `setsid`; ela
  falhava no fim e toda instalação no Mac terminava "com pendências".
- **O mpv não é instalado no Mac Intel.** No runner com Homebrew, `brew install mpv` listou 57 fórmulas a compilar, do
  `openssl` ao `llvm`, e foi cortado aos 15 min do prazo. Depois disso o servidor ainda respondia 503 passados os 120 s que o
  instalador espera, porque o passo de atualização da subida chama o mesmo script. Sem a compilação, a
  instalação inteira levou 61 s com o Homebrew presente (run 52021795034).

## Extração conferida (29/12/2026)

- **Caso.** Relatório `67klfwbx`: um Windows 11 foi de 0.1.0.17838 a 0.1.0.17855 em duas atualizações no mesmo dia e
  falhou na seguinte, para a 0.1.0.17860, com `package_io: failed to unpack bin/hangar-server.exe`. O servidor
  seguiu no ar na versão antiga e a atualização automática ficou segura por 24 h.
- **Por que faltava o motivo.** O `tar` 0.4.46 guarda o erro do sistema em `source()` e não o põe no próprio texto;
  o `raw_os_error()` do erro embrulhado também vem vazio. Lido no código do `tar`.
- **Hipótese, sem prova:** antivírus segurando o executável recém-criado. O sha256 do pacote já tinha sido conferido.
- **Medido.** Atualização real numa máquina Windows de teste (0.1.0.17911 → 0.1.0.17860), com outro programa segurando o
  `hangar-server.exe` recém-extraído por 4 s: a extração recomeçou, gravou o arquivo de novo e a atualização terminou.
- **Ainda não testado:** a falha do relatório não foi reproduzida; a gravação recusada está só nos testes do crate.

## 403 ao mover a tag de uma release fixa (31/12/2026)

O Native do #1531 publicou Linux, Windows e o manifesto e falhou no último comando, que move a tag `native-latest`:
`Resource not accessible by integration (HTTP 403)` (run 53017695421; a reexecução deu o mesmo). Durante o build, o #1529
tinha sido mesclado mudando `.github/workflows/server-jobs.yml`. O vermelho também seguraria o Native macOS, que só roda com
o Native verde; nesta data ele estava desligado à mão no GitHub desde 24/12. O mesmo 403 já tinha derrubado o Package em 29/11 (run 46216986656) e em 06/12/2026 (47690954799 e
47693972223) e o Native da `beta` em 29/11 (46223857892).

Nos casos conferidos, a pasta de workflows do commit diferia da `main`. A diferença não basta: o Native da `beta` de
31/12 (53008214545) e o da `main` de 28/12 (52288222550) terminaram verdes com a pasta diferente. A regra exata do GitHub
não foi achada, por isso o job se guia pelo texto do erro, e não pela comparação das pastas. Falta de permissão de escrita não
se confunde com isto: o mesmo token acabou de subir os arquivos na release.

## 500 no meio do envio do servidor (01/01/2027)

O Server do merge do #1556 (run 53177439015) passou nos testes do Linux e falhou no primeiro `gh release upload --clobber` com
`HTTP 500` da API de releases, sem relação com o diff. Na `server-latest` faltavam depois o `hangar-server`, o `hangar-cano` e o
`hangar-auth` do Linux, com o manifesto ainda apontando para eles. É a mesma falha do `frontend-dist.sha`, logo abaixo.

O `gh` envia o lote em paralelo e o primeiro erro cancela os outros, por isso sumiram os três juntos. Cada arquivo agora vai numa
chamada própria, repetida com espera de 10, 20, 30 e 40 s. Os laços que regravam o manifesto e o índice releem e tentam de novo;
no Package, a listagem da release passou a contar como leitura que falhou, em vez de derrubar o job.

## 500 ao publicar o frontend-dist.sha (31/12/2026)

O `publish-main-sha` do merge do #1538 (run 53071590531) falhou no `gh release upload --clobber` com `HTTP 500` da API de
releases do GitHub, sem relação com o diff. Depois da falha a release `dist-latest` estava sem o `frontend-dist.sha`, e sem ele a
atualização automática do motor `git` não anda. A reexecução do job publicou o arquivo. O pacote não depende desse job e saiu.

O `--clobber` e o `force=true` tornam as duas chamadas repetíveis, então o passo tenta de novo antes de ficar vermelho. A repetição
atrasada de um push antigo poderia regravar o sha de um mais novo, e a atualização ficaria esperando o CI até o push seguinte: por
isso o job pergunta ao GitHub, antes de cada tentativa, se a `main` já está à frente. Leitura que falha ou diz outra coisa não
impede a publicação. Cada chamada repete sozinha: refazer o envio por causa da tag apagaria um arquivo já publicado.
Fila única (`concurrency`) ficou de fora: ela descarta o job que espera, e a reexecução de um push antigo tiraria o do topo.
