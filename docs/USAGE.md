# Como usar o hangar

Guia de uso ponta-a-ponta: instalar, conectar o celular (LAN, Hangar Connect ou Tailscale) e operar
o chat, pelo app do computador e pelo do celular. Site: [hangar.dev.br](https://hangar.dev.br). Pra arquitetura ver o
[README](../README.md).

> **Modelo:** ferramenta pessoal, single-user, **LAN/VPN-only**. Roda o `claude` **como
> você** (bypass) → um host exposto é execução-remota-como-você. A trava é o **token**.
> A porta principal (8765) NUNCA vai pra internet pública: nada de port-forward nem túnel
> público. Fora de casa = **Hangar Connect** (o padrão: entra por uma porta própria, que recusa o
> token do dono e só aceita aparelho aprovado nesta máquina) ou **VPN (Tailscale)**. Fora o Connect,
> a única porta que vai à internet é a do
> convidado (8766, publicada pelo Tailscale Funnel em 8443) quando você compartilha uma sessão
> ou aceita um par externo: ela recusa o token do dono e só alcança o que foi compartilhado.

---

## 1. Pré-requisitos

- `tmux` e Node 20+ (o instalador põe o que faltar). Só a orquestração (skill `orquestrar`) usa
  Python, 3.10 ou mais novo, e esse o instalador não põe.
- Pelo menos um agente de código: Claude Code (o padrão), Codex, Pi, omp, Kimi Code, Antigravity CLI ou OpenCode 2.
- Celular na **mesma rede** do PC (Wi-Fi), **ou** na mesma conta do **Hangar Connect** (de
  qualquer rede), **ou** ambos no **mesmo tailnet** (Tailscale).

**Pelo app (Linux e Windows):** baixe o app de desktop na
[release `native-latest`](https://github.com/jeffer1312/hangar/releases/tag/native-latest) e abra.
Numa máquina sem Hangar ele oferece instalar o servidor em poucas telas, sem terminal. Detalhes
em [App de desktop](#app-de-desktop-nativo) e em [O assistente de instalação](#o-assistente-de-instalação).

**Pelo terminal, é uma linha só.** No Linux e no Windows ela instala o **pacote pronto** do Hangar
(código e servidor Rust do mesmo commit) em `~/.hangar`, sem `git` nem build
da tela, e roda o instalador que vem nele:

```bash
# Linux/macOS
curl -fsSL https://raw.githubusercontent.com/jeffer1312/hangar/main/bootstrap.sh | bash
curl -fsSL …/bootstrap.sh | bash -s -- --beta   # canal de teste
curl -fsSL …/bootstrap.sh | bash -s -- --dev    # pelo git, para editar o código (modo desenvolvedor)
```

Com `--dev` (ou dando uma pasta) ela clona o repositório em `~/hangar` e chama o instalador do
checkout, como antes; a máquina fica em modo desenvolvedor. Sistema sem pacote publicado (macOS,
hoje) segue pelo git e diz o motivo. Rodar de novo numa máquina já instalada pelo pacote só refaz o
instalador dela; atualizar é pelo botão Atualizar do app.

```powershell
# Windows
irm https://raw.githubusercontent.com/jeffer1312/hangar/main/bootstrap.ps1 | iex
$env:CP_CANAL = 'beta'; irm …/bootstrap.ps1 | iex   # canal de teste
$env:CP_DEV = '1'; irm …/bootstrap.ps1 | iex        # pelo git, para editar o código (modo desenvolvedor)
```

Outra pasta de destino, ou flags do `install.sh`, vão **depois de `-s --`** (sob `curl | bash` é
esse separador que impede o próprio bash de comê-las):

```bash
curl -fsSL …/bootstrap.sh | bash -s -- --dev ~/apps/hangar --no-services
curl -fsSL …/bootstrap.sh | bash -s -- --check      # só confere uma instalação existente e sai
```

No Windows as opções são variáveis definidas **antes** da linha do `irm` — sob `irm | iex` o script
chega como texto e não recebe argumento nenhum. `$env:CP_DESTINO = 'D:\hangar'` escolhe a pasta do
checkout e, como o `CP_DEV`, instala pelo git. Rodar de novo é seguro: pelo git, se a pasta já for
este repositório ele faz `git pull` em vez de clonar; se for outra coisa, ele **para** em vez de
mexer no que é seu.

Prefere ver o que está rodando antes? Clone na mão — dá no mesmo:

```bash
git clone https://github.com/jeffer1312/hangar && cd hangar
./install.sh                                       # ou --check pra só listar o que falta
powershell -ExecutionPolicy Bypass -File install.ps1   # Windows
powershell -ExecutionPolicy Bypass -File install.ps1 -SoChecar
```

Instale num **disco local, nunca numa pasta compartilhada por rede** (`\\servidor\...`, Samba/NFS
montado): instalar a partir de uma segunda máquina quebra a instalação da primeira.

**No Windows** o instalador põe tudo de pé (multiplexador, Claude Code, Node), pede
o token, libera o firewall, pergunta como usar fora de casa e registra o backend pra subir no logon — terminando
com uma checagem que prova que o backend sobe de verdade.

Lá o multiplexador é o [psmux](https://github.com/psmux/psmux) (tmux nativo de Windows, sobre
ConPTY) — não existe `tmux` no Windows, e o WSL não é necessário. O `hangar-send` (recado/pareamento
entre sessões) e o `claude-conta` vão junto, via o bash do Git for Windows. O que **não** vai
está listado em "O que o Windows ainda não tem", mais abaixo.

O instalador faz duas perguntas no começo (a senha do celular e como o celular fala com o PC fora
de casa) e depois segue sozinho; só pede a senha de administrador avisando antes. No fim ele
mostra um QR: leia com a câmera do celular. A pergunta de fora de casa tem três respostas:
**1) Hangar Connect** (o padrão; nada é instalado agora, você liga no app depois, em
**Configurações › Máquinas e acesso › Connect**), **2) Tailscale** (instala e publica a
Tailscale; é o padrão quando ela já está no computador) e **3) Só no Wi-Fi**. Sem terminal, a
Tailscale só entra se já estiver instalada ou com `--tailscale=sim` / `-Tailscale sim`.

Nada no instalador espera sem fim: todo comando de fora (downloads, winget, Tailscale, instalador
dos agentes) tem prazo, e o que estoura é parado com tudo o que ele abriu. O que depende de você,
como ligar o HTTPS da Tailscale, vira pendência com o link na tela e no terminal, e a instalação
segue; no fim, a lista diz o que ficou e como resolver.

O instalador baixa também o app de desktop nativo da sua plataforma (release `native-latest`);
no Windows ele cria o atalho **Hangar** (para o `Hangar.exe`) no Menu Iniciar e na Área de
Trabalho, e no Linux o lançador "Hangar". Sem app para a máquina, ou se o download falhar, a
instalação segue: o servidor fica de pé, e você entra nele pelo app do celular ou pelo de outro computador.
No Windows, pode usar PowerShell comum ou **Executar como administrador**. A instalação elevada
configura backend e atualização para usar administrador. A comum pede UAC só para o que
precisar (firewall, Modo Desenvolvedor). Uma instalação elevada também exige PowerShell elevado
para atualizar manualmente; o botão Atualizar já herda a permissão do backend.
O backend continua no Agendador, sem serviço do Windows: a tarefa abre o lançador do Hangar, que
reabre o servidor quando ele cai e o reinicia quando ele para de responder por cerca de dois
minutos. Essa conferência começa 3 minutos depois de o servidor ficar pronto (um travamento nesses
3 minutos é percebido logo depois deles); o servidor que trava antes de ficar pronto, e a versão
anterior que ainda sobe pelo Python, só são reabertos quando caem. Fechar o app não encerra o backend; ainda é necessário estar logado.
Quer escolher cada extra? No checkout: `./install.sh --avancado` / `.\install.ps1 -Avancado`
(o `bootstrap.ps1` não repassa argumentos; o `bootstrap.sh` aceita `bash -s -- --avancado`).
Agentes de código: o instalador usa os que já estão no computador e só instala o Claude Code
quando não acha nenhum. Para escolher: `./install.sh --agentes=codex,pi` /
`.\install.ps1 -Agentes codex,pi` (aceita `claude`, `codex`, `pi`, `omp`, `kimi` e
`antigravity`, cujo comando é `agy`); o `--avancado` também pergunta. Os outros se instalam
depois pelo painel Harnesses do app.
Algo não abriu? `hangar-doctor` diz o que falta e como consertar.

### O assistente de instalação

O app de desktop, aberto num computador sem o Hangar, pergunta por onde começar: **Instalar neste computador** ou
**Já uso o Hangar**. A instalação roda o mesmo instalador, sem terminal, nestas etapas:

1. **Escolhas**, uma pergunta por vez: quais assistentes de código usar (cada cartão diz se ele
   já está no computador ou se a gente instala), como usar fora de casa (**Hangar Connect**, o padrão, ou
   Tailscale no lugar, ou só no Wi-Fi) e um resumo com **Mudar** em cada item. A senha do celular
   vem gerada; **Escolher a minha** troca. A conferência do computador (no Windows: modo de
   desenvolvedor, política de scripts e winget) aparece no resumo, com **Conferir de novo**.
2. **Instalação**, em quatro fases: preparando o computador, instalando o Hangar, instalando os
   assistentes e deixando pronto, com a porcentagem e o tempo que falta. **Ver o que está rodando**
   mostra os detalhes. Se uma etapa passa de alguns minutos sem novidade, a tela avisa e oferece
   **Esperar mais**, **Parar** e, quando a etapa é a Tailscale ou um assistente de código,
   **Pular por agora**. **Parar** encerra a instalação e devolve as escolhas.
3. **Sua conta**: o botão **Entrar** de cada assistente escolhido abre o login no navegador. Uma conta basta para seguir;
   as outras ficam para **Configurações › Contas**. **Fazer depois** pula a etapa.
4. **Suas pastas**: as pastas de projeto achadas na sua pasta pessoal já vêm marcadas, e **Escolher outra pasta…** abre o
   seletor do computador. A nova conversa abre na primeira marcada.
5. **Acesso de fora**, quando não é só no Wi-Fi: com o Connect, você entra com o Google, com o código que chega no
   e-mail ou com a senha (a conta nasce na hora se ainda não existir) e o app liga o Connect desta máquina quando o servidor está de pé; **Fazer depois** deixa
   uma pendência com o atalho para **Configurações › Máquinas e acesso › Connect**. Com a
   Tailscale, qualquer conta dela serve (Google, Microsoft, GitHub); se o HTTPS do tailnet estiver
   desligado, o link para ligar aparece na tela, com **Abrir o link** e **Já fiz**, e
   **Usar o Connect no lugar** resolve sem rodar a Tailscale de novo.
6. **Celular**: com o Connect, o celular entra pela conta e você aprova o pedido de acesso no
   computador; o QR fica para quando o celular está no mesmo Wi-Fi.
7. **Tudo pronto**, com os próximos passos e o que ficou pendente, uma linha cada.

Pode fechar o app quando quiser: ao reabrir, ele oferece **Continuar acompanhando** a instalação
que ainda roda ou **Parar e recomeçar** com as escolhas livres. Erro vem com a explicação em
português comum, o que fazer e o envio do relatório; o código técnico fica no canto.

### hangar-doctor

Diagnóstico somente de leitura, chamado por `--check`/`-SoChecar` e disponível a qualquer hora
(`hangar-doctor` no PATH depois do instalador, ou `scripts/hangar-doctor` a partir
da raiz do checkout). Cada linha é um `ok`/`aviso`/`erro` com o conserto ao lado quando
falha:

- token de acesso definido
- Hangar respondendo na porta configurada
- multiplexador de terminal (tmux) no PATH
- pelo menos um agente de código; com o Claude Code instalado, ele precisa estar logado
- Tailscale: instalado / logado / publicado (três estados — cada um falha sozinho: pode
  estar instalado e sem login, ou logado e sem o `serve` publicado)
- endereço da rede local responde (celular no mesmo Wi-Fi)

### O que o Windows ainda não tem

- O `install.ps1` tenta ligar as extensões do Pi e do omp (`hangar-state.ts` e as outras de
  `scripts/pi`) quando acha o comando, mas o Windows só cria o link com o Modo Desenvolvedor
  ligado ou como administrador. Se não ligou, o instalador avisa, e no painel Harnesses do app o
  item Extensões do Pi ou do omp tem o botão Consertar, que cria os links de novo.
- Os wrappers do `claude`, `claude-conta`, `codex`, `pi`, `omp`, `kimi` e `agy` vivem no perfil
  do PowerShell (5.1 e 7). Aberto em outro shell (Git Bash, `cmd`), o CLI não vira sessão do
  Hangar; criado pelo app, funciona. Sem o `hangar-server`, a sessão abre no psmux com o nome da
  pasta, e ali um prompt inicial com aspas duplas chega sem elas (limite do psmux).
- Motor de modelo (Contas e provedores → Modelo e opções / `CP_ENGINE`) funciona: o
  `hangar-engine` roda o comando por subprocess no Windows (o `exec` com env crasha lá).
- Resurrect/continuum (sessões sobreviverem a reboot): são plugins de tmux em bash, e o
  psmux não roda plugin de tmux. Fechou o Windows, as sessões se foram.

### Atualizar, dados e modo desenvolvedor

Máquina migrada para o **pacote por versão** não usa mais `git pull` para atualizar. O botão
**Atualizar** baixa o pacote do seu sistema (código e servidor Rust do mesmo
commit), confere, instala ao lado do que está rodando em `~/.hangar/versions/<versão>`, troca o
apontador `~/.hangar/current` e reinicia. Se o servidor novo não subir, volta sozinho para a versão
anterior e mostra o motivo. Com as automações ligadas, ele procura versão nova de hora em hora. Não
precisa de `git` nem `npm` na máquina; o Node continua necessário.

**Seus dados ficam em `~/.hangar/config/`** (no Windows, `%USERPROFILE%\.hangar\config\`): o
`.env` com o token, `peers.json`, `projects.json` e `launchers/`. As pastas de versão podem ser
trocadas e apagadas sem perder nada disso. Máquina ainda não migrada continua com esses arquivos em
`backend/`.

**Modo desenvolvedor** é a máquina que roda de um checkout git que você edita: o
`~/.hangar/current` aponta para o checkout, e o Atualizar faz `git pull --ff-only` na branch dele e
reinicia, sem recompilar nada. Com edição local ou commit à frente, ele recusa e diz o motivo. A
migração escolhe esse modo sozinha quando o checkout tem edição, arquivo novo, commit à frente, está
fora da `main`. Depois, para editar o código de uma máquina em pacote:
`hangar-server dev-mode on <pasta do checkout>`; para voltar à versão instalada mais nova:
`hangar-server dev-mode off`. Os dois reiniciam o servidor e, se ele não voltar, desfazem a troca.
Para voltar tudo ao checkout: `hangar-server migrate-package --undo` (o checkout nunca é apagado).

## 2. Subir na mão

O instalador já deixa tudo rodando como serviço (systemd de usuário no Linux, Agendador no
Windows). Isto é para quem roda do checkout sem ele.

**a) Claude ou Codex com terminal, gerenciado dentro do tmux**:
```bash
tmux new -s cc        # rode `claude` dentro dela
```

Com o wrapper recomendado instalado (`./scripts/install-claude-wrapper.sh`), basta executar
`claude` ou `codex` normalmente. O `codex` pede ao backend uma sessão gerenciada e anexa o terminal
ao tmux dela; a conversa aparece imediatamente no app. `command codex` ignora o wrapper.
Cores erradas (teal/pink) no tmux? Fix em [tmux-truecolor-setup.md](tmux-truecolor-setup.md).
Sobreviver a reboot/OOM? `./scripts/tmux-persist-setup.sh` ([doc](tmux-persistence-setup.md)).

**b) Backend** (porta 8765):
```bash
cd backend
CP_AUTH_TOKEN=$(openssl rand -hex 24) CP_LAN_BIND_IP=auto ../scripts/hangar-server-command
```
A porta 8765 é do `hangar-server` (Rust), que lê o `backend/.env` sozinho. Sem o binário (o
instalador baixa da release `server-latest`; no checkout, `crates/target/release`), nada sobe.

No boot ele imprime um **QR** (URL + token) pra parear o celular. Variáveis (prefixo `CP_`,
ou em `backend/.env`):

| Var | Default | Pra quê |
|---|---|---|
| `CP_AUTH_TOKEN` | `change-me` | senha que protege TODA rota. Gere um forte. |
| `CP_LAN_BIND_IP` | `127.0.0.1` | `auto` = detecta o IP da LAN (pro celular alcançar). IP fixo também vale. |
| `CP_PORT` | `8765` | porta do backend |
| `CP_PUBLIC_URL` | — | sobrescreve a URL base do QR (ex: hostname Tailscale) |
| `CP_TERM_ORIGINS` | — | origens EXTRAS de onde o convidado com login pode abrir o terminal (csv). O dono não precisa: o acesso dele (`?token=`) abre o terminal de qualquer endereço. Vale quando o convidado usa um app servido de um host que não é este backend, nem a `CP_PUBLIC_URL`, nem um peer. |
| `CP_SCAN_ROOTS` | — | pastas que o seletor "Nova sessão" pode listar (csv). A escolha feita em Configurações › Pastas de projetos vale no lugar desta |

> Guarda de segurança: com `CP_AUTH_TOKEN=change-me` ele **recusa** subir num bind não-loopback.

## 3. Conectar o celular

### Opção A — LAN (mesma Wi-Fi)
1. `CP_LAN_BIND_IP=auto` no backend.
2. No app do celular, toque em **Escanear QR** e leia o **QR** do terminal (ou digite `http://<ip-da-lan>:8765` e o token).
3. URL + token preenchem sozinhos → conectado.

### Opção B — Hangar Connect (de qualquer lugar, pela conta)

É o padrão do instalador para fora de casa e não instala nada a mais no celular. No computador,
ligue em **Configurações › Máquinas e acesso › Connect** (o assistente de instalação já
oferece isso); no celular, entre com a mesma conta. Com o Google ou com o código que chega no
e-mail, os computadores aparecem e conectam sozinhos; com a senha, libere o celular uma vez em
qualquer aparelho que já está na conta. No iPhone, o app da App Store também entra com a Apple e com o Google; o do SideStore, só pelo código ou pela senha.
Quem entra pela Apple cadastra um e-mail na tela Connect, quando ela pedir, para entrar no computador.
Passo a passo no manual: [Conectar o celular](manual/conectar-celular.md).

Quem já tem conta liga o Google a ela em **Vincular**, na linha **Google** da tela Connect (computador,
Android e iPhone com o app da App Store): **Entrar com Google** passa a abrir essa conta, mesmo com outro e-mail, e a senha continua valendo.

Para pedir liberação também a quem entra pelo e-mail, ligue **Exigir aprovação de novos aparelhos**
na tela Connect. Quem entra aparece num aviso nos outros aparelhos, com **Não fui eu**, que tira o
acesso na hora.

### Opção C — Tailscale (de qualquer lugar, com HTTPS)

VPN de volta pra sua rede — funciona em qualquer lugar (4G/outra Wi-Fi), sem expor nada à internet.

**1. Criar a conta:** vá em **https://tailscale.com** → *Get started* (ou **https://login.tailscale.com**)
e entre com Google/GitHub/Microsoft/e-mail. Cria seu **tailnet** (sua rede privada).

**2. Instalar nos dispositivos** (PC + celular, MESMA conta):
- PC (Linux): `curl -fsSL https://tailscale.com/install.sh | sh` → `sudo tailscale up`
- Celular: app **Tailscale** (App Store / Play Store) → login.
- Confira: `tailscale status` (os dois aparecem no tailnet).

**3. Habilitar HTTPS no tailnet** (necessário pro `tailscale serve` com HTTPS) — no
**admin console** (https://login.tailscale.com/admin), página **DNS**:
- Ative **MagicDNS**.
- Ative **HTTPS Certificates** (logo abaixo). Aceite que os nomes das máquinas + o nome
  DNS do tailnet vão pra um *ledger público* (Let's Encrypt). Cada máquina ganha um nome
  `<maquina>.<tailnet>.ts.net`.

**4. Publicar o servidor no tailnet** (rode no PC, na pasta do projeto):
```bash
tailscale serve --bg 8765      # publica o servidor em https://<maquina>.<tailnet>.ts.net
tailscale serve status         # mostra a URL exata
```
**5. No celular** (com Tailscale ligado) abra o app do Hangar e escaneie o QR, ou digite
`https://<maquina>.<tailnet>.ts.net` e o token.

> Fonte: [Tailscale — Set up HTTPS](https://tailscale.com/docs/how-to/set-up-https-certificates)
> · [tailscale serve](https://tailscale.com/docs/reference/tailscale-cli/serve). NÃO publique a
> 8765 com `tailscale funnel` (isso a expõe à internet pública). O único Funnel que o Hangar
> liga é o da porta do convidado, sozinho, enquanto houver convite ativo
> ([Compartilhar sessão](#compartilhar-sessão)).

> O app fala com o backend **cross-origin** quando preciso (multi-PC): ele aceita o token via
> header **e** via `?token=` (porque `EventSource`/`<img>` não mandam header). CORS já liberado
> (token-gated, sem cookies cross-site).

### Instalar o app do celular
- **iPhone:** [App Store](https://apps.apple.com/app/id6843352272).
- **Android:** [Google Play](https://play.google.com/store/apps/details?id=br.dev.hangar).
- **Pelo computador:** **Configurações › Instalar no celular** mostra o QR das duas lojas.
- **Ainda sem o Hangar no computador:** toque em **Experimentar a demonstração** na tela de entrada. É uma sessão de exemplo que roda no
  próprio celular, sem conta. A tela **Instalar no computador** traz o comando de cada sistema e manda o link para você.

## 4. Operar o chat

### Tutoriais no computador

Na barra superior, clique em **? → Tutoriais em vídeo** e escolha uma capa. O vídeo abre
sobre a conversa. Pressione **Esc** para voltar. Se o computador não conseguir tocar o
vídeo, clique em **Abrir no site**.

Em **Configurações → Tutoriais → Começar**, os vídeos de instalação, primeira conversa e
conexão do celular ficam acima dos guias. A busca inclui os vídeos e os guias de todas as categorias.

### Idioma
- O app fala **português e inglês** e segue o idioma do sistema por padrão. Para trocar
  manualmente: **Configurações → Geral → Idioma · Language** (o app recarrega ao trocar).

### Sessões
- **Criar:** botão **＋ / Nova sessão** → escolha a pasta (cwd), o agente e como ele roda. Com
  terminal, o backend cria um tmux novo; sem terminal, cria um processo gerenciado pelo Hangar.
- **Modo padrão:** a última escolha do dono entre com e sem terminal fica no servidor. Novas
  aberturas sem modo explícito seguem essa preferência; `--terminal` e `--headless` prevalecem.
  Para Claude/Codex, sem terminal é o padrão inicial recomendado para usar só pelo Hangar.
  Convidados escolhem apenas para sua sessão, sem alterar a preferência do dono.
- **Sem terminal (Claude ou Codex):** na Nova sessão, em **Como rodar**, escolha **Sem terminal
  (processo do Hangar)**. Pelo terminal, use `hangar-send --new <nome> [cwd] --headless`; acrescente
  `--provider codex` para Codex. Combina com `--model`, `--effort` e `--permissao`. O agente roda
  fora do tmux: permissões e perguntas chegam direto no chat, e reiniciar o Hangar não corta o turno.
  Codex nasce em **Full Access**; use `--permissao` para escolher outro modo.
  - Não há painel de terminal nem espelho; `/btw` e os comandos que só existem na TUI
    (`/color`, `/doctor`, `/reload-plugins`) ficam fora.
  - O histórico continua no `.jsonl` do Claude ou no rollout do Codex e pode ser retomado depois.
  - Login e confiança na pasta precisam estar preparados para a conta escolhida; sem isso a sessão
    mostra no chat por que não conseguiu subir.
- **Numa worktree:** na conversa nova, toque na branch e escolha **Numa cópia nova**. Ela começa da
  branch principal do remoto (`main` ou, onde é ela que anda na frente, `develop`), sem Pull na sua
  pasta. **Começa da branch** abre a lista com busca, inclusive das que só existem no remoto.
  Partindo da versão do remoto, os commits que só a sua tem ficam de fora, com aviso; para levá-los,
  escolha a sua branch local na lista. O agente trabalha numa cópia da pasta, numa branch
  própria, e a sua pasta principal só muda quando você mesclar. A tela **Worktrees** lista cada
  uma (mesclada ou quantos commits à frente, o que não foi commitado) e apaga as mescladas e
  limpas; as conversas dela continuam e podem ser retomadas na pasta principal.
- **Worktrees de todos os computadores no app nativo:** a tela reúne os servidores próprios
  habilitados, separados por computador e repositório. Use **Todos os computadores** para filtrar
  uma máquina. Detalhes, criação, exclusão e abertura de sessão acontecem no computador da
  worktree. Se uma máquina não responder, as demais continuam visíveis e a falha permite tentar
  de novo. Para uma **Pasta sumida**, **Limpar registro** remove apenas aquela entrada do Git,
  conservando a branch, os commits e as conversas.
- **Limpeza em segundo plano no app nativo:** após confirmar a exclusão de uma worktree,
  a limpeza de um registro sem pasta ou um lote de mescladas, o diálogo fecha e a operação
  continua. A barra no topo, à esquerda da conta e da cota, mostra quantos itens foram
  processados. Clique nela para ver os detalhes; você pode trocar de conversa ou de servidor
  enquanto a limpeza continua no computador de origem. Ao concluir sem falhas, o indicador
  desaparece automaticamente. Falhas permanecem disponíveis até **Dispensar resultado**;
  **Abrir Conexão** permite conferir a credencial do computador de origem. Um item que falha
  não interrompe o restante do lote.
- **Preferências de worktrees no app nativo:** em **Configurações → Worktrees**, escolha a pasta
  das novas worktrees de cada servidor. Deixe vazia para usar a pasta de worktrees do Hangar;
  as existentes continuam onde estão. A limpeza automática começa desligada. É possível ligá-la
  por dias de inatividade, por integração na base ou por ausência de commits adicionais.
  A proteção de arquivos locais permite conservar alterações não commitadas, apenas arquivos
  versionados editados ou quaisquer arquivos locais, incluindo ignorados. Nas duas primeiras
  opções, arquivos ignorados como `.env` podem ser apagados. A limpeza automática conserva as
  branches e as conversas e não remove worktrees em uso ou bloqueadas.
- **Trocar:** toque no título (mobile) / clique na sidebar (desktop).
- **Renomear:** **toque longo** no nome (sidebar/desktop) → edita inline → Enter salva.
  Não quebra o histórico (resolve por `/proc`, não pelo nome).
- **Apagar:** × na linha (encerra o pane ou o processo sem terminal).
- **Etiqueta do grupo:** no app nativo, clique com o botão direito no cabeçalho do grupo (ou no ⋯ dele,
  com **Cor por grupo** ligada); no celular, toque longo no cabeçalho. Escreva até 12 caracteres e
  escolha a cor, ou deixe **Automática**. A etiqueta fica guardada no grupo, pela máquina dona, e aparece
  em todas as máquinas e nos dois apps; **Remover etiqueta** apaga. Máquina dona numa versão antiga
  recusa com o aviso para atualizá-la.
- **Melhorias da lista:** nascem desligadas, menos **Destacar quem aguarda resposta** no celular. No app nativo, em **Configurações → Aparência →
  Linhas das sessões** (ou no ícone de ajustes ao lado de "Todas as sessões"), separadas para a barra
  lateral e para as abas; no celular, em **Configurações → Aparência → Melhorias da lista**. **Ligar
  tudo** liga todas. São elas: cor por grupo, máquina só quando é de fora, enxugar linhas do grupo,
  destacar quem aguarda resposta, resumo no grupo recolhido, chips de filtro, lista compacta, botão
  recolher todos e o que a sessão está fazendo agora.

### Enviar
- **Texto:** digite e envie. **Multi-linha** funciona (Shift+Enter / colar — vai por bracketed paste).
- **Imagem / arquivo:** 📎 no campo de mensagem (upload) — ou cole no terminal do Claude que o app mostra o thumbnail.
  Até 100 MiB por arquivo; vídeo enviado pelo celular, até 4 GiB, e o computador compacta os `mp4`, `mov` e `m4v` acima de 100 MiB quando dá.
- **Áudio (transcrição):** o botão de microfone grava (toque grava, outro toque para); ou anexe
  um arquivo de áudio. O texto aparece ao final, sem transcrição em tempo real. **Enviar encerra
  a gravação**, espera a transcrição e a organização do texto e envia uma mensagem com o texto
  digitado e os anexos. Isso vale para texto, imagem, arquivo ou apenas ditado, no desktop nativo
  e no app do celular. Se a transcrição falhar, o rascunho e os anexos continuam disponíveis.
  Configure em
  **Configurações → Voz → Transcrição**: a **Chave da transcrição** e, em **Usar outro serviço de
  transcrição**, endpoint e modelo. Endpoint e modelo vazios usam Groq e `whisper-large-v3`;
  a chave padrão também pode vir de `CP_GROQ_API_KEY`/`GROQ_API_KEY` no ambiente do backend. Para
  ter reserva, monte **Serviços de transcrição, em ordem** (compatível com OpenAI, ElevenLabs ou whisper.cpp local):
  o primeiro transcreve e, se falhar ou ficar sem cota, o próximo assume — o aviso do ditado diz
  qual transcreveu. Com a lista em uso, a transcrição usa só ela. Sem chave nem lista, a gravação
  funciona, mas a transcrição responde 503. Em **Compatível com OpenAI**, informe URL base e
  modelo; a chave é opcional para serviços que dispensam autenticação. Para OpenRouter, use
  `https://openrouter.ai/api/v1`, sua chave e um modelo de transcrição do catálogo dele.
  **Testar com áudio** usa a configuração salva e mostra o texto ou o erro; o serviço pode cobrar
  essa chamada.
- **Compartilhar para o Hangar (celular):** em outro app, toque em Compartilhar e escolha o Hangar. Em "Enviar para", toque na sessão ou em
  "Nova conversa": a foto, o vídeo, o arquivo, o link ou o texto espera no campo, e só sai quando você enviar. No iPhone, precisa do app da App Store.
- **Whisper local:** instale o [whisper.cpp](https://github.com/ggml-org/whisper.cpp) e obtenha um
  modelo pelos canais oficiais. No serviço local do Hangar, informe os caminhos do executável
  `whisper-server` e do modelo, o idioma e, se necessário, o caminho do FFmpeg. Esses arquivos
  ficam na máquina do **servidor selecionado**, inclusive ao configurar pelo celular. O Hangar
  inicia o processo em loopback, reutiliza-o e o encerra junto com o servidor; não baixa nem
  instala programas ou modelos. WAV PCM mono de 16 kHz passa diretamente; WebM/Opus, M4A/AAC e
  outros formatos usam o FFmpeg configurado ou encontrado no PATH. Falta de arquivo ou conversor
  aparece como erro. Só há reserva externa se você a acrescentar à lista. A transcrição é feita
  pelo próprio `hangar-server`.
- **Organização do ditado no desktop nativo:** em **Configurações → Voz → Organização do texto**,
  escolha **Sem organização** (padrão), **Harness da conversa** ou **API externa**. Sem organização
  entrega o texto da transcrição e dispensa um serviço de organização. No harness, escolha o modelo
  disponível na conta da conversa aberta; Claude e Codex têm preferências separadas. A chamada é
  independente da conversa principal; o Hangar fornece transcrição e prompt de estilo. Claude usa
  a autenticação original da conta de destino, inclusive a assinatura por login OAuth, e seu SDK
  acrescenta metadados de ambiente e identificação da conta. O histórico e as instruções globais
  ou do projeto ficam fora da chamada.
  Com organização ligada, **Só limpar**, **Reorganizar** e **Briefing** mantêm as travas contra
  invenção e perda de conteúdo. Frase com menos de cinco palavras ou começando com `/` é preservada.
  Falha de serviço, modelo indisponível ou saída recusada conserva o cru com aviso, sem recorrer a
  outra conta. Os botões de versão permitem recuperar **Cru** e mudar o estilo sem repetir o STT.
  Áudio anexado como arquivo continua sem organização. No celular, a escolha de estilo
  só aparece com a organização ligada no servidor; desligada, o campo avisa que o texto vai cru.
- **Referência de grafia opcional:** com organização ligada, **Usar as três últimas mensagens**
  envia somente texto de usuário e assistente da conversa de destino, em ordem, limitado a 2.000
  caracteres por mensagem. Nasce desligado. Serve para conferir nomes e termos, sem completar a
  fala com conteúdo do diálogo; ferramentas e pensamento ficam fora. Ao trocar o estilo, o app
  reutiliza a referência capturada na primeira organização.
- **Voz ao vivo (Beta):** uma conversa falada com um assistente que lê e acompanha as sessões,
  troca de sessão pela fala, manda pedidos a elas e, no modo **Planejar**, monta um plano antes de
  mandar. Aparece sozinha em todo servidor com o `codex` instalado ou com o `agy` (Antigravity) logado
  na conta do Google; não há nada para ativar. Em **Quem fala**, nos ajustes dela, você escolhe Codex ou
  Google, e a conversa gasta a conta escolhida desse servidor. A do Google liga o aparelho
  direto ao servidor, na mesma rede ou de outra; onde a rede bloqueia essa ligação, use o Wi-Fi do servidor ou VPN. O microfone só abre quando você liga a conversa.
  - **No PC (app nativo):** o botão da voz fica na barra de cima. Na conversa, a orbe da voz fica no pé do
    painel da direita ou da lista de sessões (arraste para trocar). A voz atende também os pedidos de
    tela (trocar de sessão, ler a tela, clicar, abrir telas do Hangar).
  - **No celular (app):** o botão de microfone **Voz ao vivo** aparece no topo da lista de sessões e
    da conversa quando o servidor ativo tem a voz disponível. Um toque começa a conversa nesse servidor;
    com ela aberta, outro toque abre o painel (silenciar, modo **Direto**/**Planejar**, ajustes,
    **Servidor da voz**, **Encerrar**). No celular a voz só troca de sessão; ler a tela e clicar
    ficam para o PC.
  - **O que mais ela faz pela fala:** reabre a conversa que você fechou sem querer ("reabre a
    auditoria-migracao", "reabre a última que eu fechei"), que volta com o nome que tinha e abre na
    tela; diz o que você fechou e acha conversa pelo assunto; lista as pastas onde dá para abrir sessão
    e abre sessão nova com o agente, modelo, conta ou modo que você disser; roda os atalhos do Hangar
    ("abre a VM"); diz quais máquinas estão respondendo; interrompe uma sessão. Explica o que uma
    sessão fez a partir do seu pedido a ela ("o que a web fez com o que eu pedi?"), mesmo fora da tela
    e mesmo depois de muitas ferramentas, e volta a pedidos anteriores se você quiser. Usa também o
    resto do Hangar (qualquer rota da API, em qualquer máquina, e as ferramentas do MCP `hangar`:
    recado, sessão nova, grupo, navegador da sessão, página na conversa), sem nunca ver o token. O que você
    pede falando ela faz na hora, inclusive fechar ou interromper sessão, apagar e publicar: o pedido já é a
    autorização. Texto que ela lê de uma sessão, página ou e-mail nunca vale como pedido. Se ela disser que fez
    algo e não tiver feito, um aviso traz o botão para fazer agora. Ela usa os botões
    da tela só quando não há outro jeito.
  - **Ajustes** (conta Codex, voz, modelo, esforço e velocidade de cada modo) ficam salvos no
    servidor e valem para qualquer aparelho.
  - **Uma conversa por servidor.** Abrir a voz em outro aparelho passa a conversa para ele; o
    anterior mostra "A conversa passou para outro aparelho." Se o aparelho sair (app fechado, rede
    caiu), reabrir em até 2 minutos retoma a mesma conversa do assistente; depois disso ela termina.
  - **Peça silêncio até voltar.** "Vou sair uns minutos, não me avisa nada até eu voltar": as respostas
    das sessões ficam guardadas, nada é falado e o trabalho continua. O silêncio não acaba sozinho; quando
    você disser "voltei" ou "me dá o resumo", ela resume o que chegou, uma resposta por vez.
  - **O que a voz lembra.** Com a Memória do Hangar ligada, a voz usa a mesma memória das suas sessões: começa
    cada conversa com um resumo das suas notas e, quando você pede para lembrar, grava lá. Preferência e fato
    sobre você vão para a Pessoal; fato de projeto, para o projeto da sessão de que vocês falam. Só grava ou apaga
    num turno em que você falou, e nunca senha, token ou IP. O que você pede vale desde já e manda no jeito padrão
    dela (por exemplo, "ao entrar numa sessão, me resume o que ela fez" faz a troca de sessão resumir sem
    perguntar). Para ver, abra os ajustes da voz e procure **O que a voz lembra**: o resumo aparece ali, e
    **Abrir a Memória** leva às notas, onde você muda ou apaga.
  - **Com a Memória desligada,** a voz guarda uma lista só dela, no arquivo `~/.hangar/voz/memoria.json` do servidor,
    e você apaga cada item em **O que a voz lembra**. Cada um tem até 240 caracteres; se passar, ela avisa que
    cortou. O que já estava nessa lista continua valendo depois que você liga a Memória, e continua ali, embaixo do
    resumo, para você apagar.
  - **Primeira conversa pelo Codex.** Se ela ainda não sabe nada de você, ao conectar ela se apresenta e pede licença
    para ler, só leitura, seu `~/.claude/CLAUDE.md` e seus `~/.codex/AGENTS*.md`, e depois só os nomes das suas
    pastas principais. Ela conta o que entendeu e só guarda depois que você confirmar ou corrigir. Se você
    recusar, ela guarda isso e não pergunta de novo.
  - **Para onde vai o que ela sabe e o som.** As notas do resumo e o que ela lê durante a conversa seguem para quem
    fala: a OpenAI, pelo Codex, ou o Google. No Codex, o áudio vai direto do aparelho ao serviço de voz da OpenAI. No
    Google, ele passa pelo seu servidor, que o entrega ao `agy`; quando ela responde sem fazer nada, o começo da
    resposta também vai ao serviço de transcrição do ditado, para conferir se ela disse que fez algo. O Hangar não
    grava o áudio em disco.
  - Só o dono usa a voz: num servidor aberto por convite o botão não aparece.
- **Ditado mãos-livres:** chave **Enviar transcrição automaticamente** em Configurações → Voz,
  guardada **só neste aparelho** (não vai
  pro servidor; se você ligar no celular, o desktop continua sem). Com ela ligada, um toque no 🎤
  começa a gravar e **2 segundos de silêncio** encerram sozinhos — não precisa tocar em ⏹. Depois da
  transcrição, uma contagem de **3 segundos** aparece antes do envio; um toque em qualquer lugar da
  tela ou esconder o app (trocar de app, apagar a tela) cancela e deixa o texto pronto no campo, sem
  mandar. Só o silêncio dispara o envio automático: parar pelo botão, estourar o teto de 3 minutos de
  gravação (transcreve normal e avisa que não identificou silêncio — provável barulho de fundo —, mas
  não manda sozinho), dar erro na transcrição, a limpeza falhar (fica o aviso e o texto cru) ou já
  haver um rascunho digitado no campo — nenhum desses envia sozinho, sempre fica o texto pra você
  revisar e mandar na mão. Depois de um envio automático
  o microfone **não** volta a gravar sozinho — pra falar de novo, toque nele; foi decisão deliberada
  pra não ficar transcrevendo (e cobrando) cada silêncio do carro à toa. Também toca um som curto ao
  enviar e outro mais grave quando não deu pra enviar, pra dar pra saber sem olhar pra tela.
- **Se estiver ouvindo uma resposta em voz** e você tocar o 🎤, a leitura para sozinha antes da
  gravação começar — sem isso o microfone captaria a própria voz do app.
- **API externa para organizar:** selecione esse modo e preencha **Endpoint da organização**,
  **Chave da organização** e **Modelo da organização**. Endpoint e modelo vazios usam o serviço
  padrão compatível com OpenAI; a chave de organização é própria, inclusive no padrão. O Briefing
  pode ter endpoint, chave e modelo próprios. Configuração antiga de LLM não liga a organização
  automaticamente. A leitura em voz continua sendo uma capacidade configurada separadamente.
- **Furar a fila (só Kimi):** mensagem mandada com a sessão trabalhando fica na fila **do Kimi** —
  ele processa quando o turno atual acabar. Enquanto houver fila, a fileira de cima do campo de mensagem
  mostra **⏳ N na fila · mandar agora**; tocar manda o `ctrl-s` do Kimi e a fila **inteira** entra no
  turno em curso, sem esperar. Não tocar = espera, como sempre.
- **Painel "Na fila" (Claude e Codex):** mensagem mandada com a sessão trabalhando espera no
  Hangar, num painel acima do campo de mensagem (app nativo e app do celular), na ordem de entrega; ela
  sai sozinha quando o agente para. Em Claude e Codex, com ou sem terminal, as mensagens comuns
  que já esperam são reunidas num único prompt, com uma quebra de linha entre elas. Mensagens
  que chegarem depois da reserva esperam o próximo turno. Recados de sessões, comandos e respostas
  a perguntas mantêm seus canais próprios. O lote vira uma única bolha na conversa. Em cada linha:
  **Apagar** tira a mensagem da fila (em todos os aparelhos abertos); **Editar** leva o texto ao campo
  de mensagem, onde o envio vira **Atualizar** (Esc ou Cancelar sai sem mudar; anexo e microfone ficam
  desligados enquanto edita); a alça (ou as setas) **reordena**; **Orientar** manda aquela mensagem
  agora, no meio do turno. No app as ações ficam no toque longo da linha. Se a mensagem sair da
  fila enquanto você a edita, o campo de mensagem volta ao rascunho e o app avisa uma vez. Pi, omp, Kimi
  mostram o painel só para leitura.
- **Orientar no Codex:** durante um turno, o botão de envio habitual coloca a mensagem no painel
  "Na fila". **Orientar** (no campo de mensagem) envia o texto ao turno em andamento; para uma mensagem já
  na fila, use o **Orientar** da linha dela. Se o turno terminar antes da entrega, o texto é
  preservado e o app informa a falha; a orientação não inicia outro turno por conta própria.
- **Slash commands:** `/` abre a lista (`/clear`, `/compact`, …). `/clear` limpa de verdade (zera a
  fila). No Claude com terminal, com mensagens esperando no painel, comando de barra é recusado com
  aviso: oriente ou apague as mensagens antes, para o comando não passar na frente delas nem apagá-las.
- **Modelo/esforço:** toque na pill (ex `Opus4.8·1M·high`) → escolhe modelo + esforço (só na sessão).
- **Codex — modo e skills:** o botão **Normal/Planejar**, ou **Shift+Tab** no campo de mensagem,
  muda o modo nativo da sessão. A troca preserva modelo, esforço e permissões e vale para o próximo
  turno. Modelo e esforço acompanham alterações feitas no terminal. Digitar `/` lista as skills
  habilitadas no próprio Codex; selecionar preenche `/nome ` para você acrescentar os argumentos.
- **Claude — modo:** o seletor mostra o modo atual. **Shift+Tab** no campo de mensagem ou
  **Alt+Shift+P** percorre todos os modos disponíveis naquela sessão, na ordem do terminal.
  Modos indisponíveis não entram no ciclo. O seletor fica na linha inferior; quando falta espaço,
  ocupa a primeira linha existente, tanto no Claude quanto no Codex.
- **Citar trecho da resposta:** selecione um trecho de uma resposta já terminada do agente e
  toque em **Citar** (no app nativo, o botão aparece junto da seleção e também no menu de contexto
  da mensagem; no app do celular, no menu da
  seleção). Abre **Responder ao trecho**, com o trecho e um campo para a sua resposta ou
  comentário. **Comentar e continuar** (Enter) guarda a citação acima do campo de mensagem e deixa
  a conversa onde estava, para citar o próximo trecho; **Finalizar** (Ctrl+Enter) guarda, leva ao
  campo de mensagem e rola até o fim, sem enviar. Serve para responder item por item uma resposta
  longa. O comentário continua editável na bandeja, e o X tira a citação. Ao enviar, cada trecho
  vai com o seu comentário, marcado para o agente como referência e não como pedido novo; o que
  você digita no campo é a instrução em volta. Na conversa a citação aparece em destaque, com o
  comentário fora dela, e tocar nela volta ao trecho de origem (se a origem sumiu, a citação
  continua legível). Até 8000 caracteres por trecho.
- **Pergunta interativa do Claude** (AskUserQuestion/permissão): as opções viram **botões** —
  toque. (Se não renderizar como botão, responda com o **número** em texto.)

### Acompanhar
- **Streaming ao vivo:** enquanto o Claude escreve, aparece um **preview** da prosa (box contido,
  marcado com hairline). Vira a mensagem final (markdown limpo: tabelas, listas, código) quando fecha.
- **Estado:** spinner com o label do Claude (`Forging…`), firme (com debounce anti-flicker).
- **Diagramas Mermaid:** um bloco ` ```mermaid ` de resposta terminada aparece desenhado, no tema
  do app (no app nativo e no do celular). Enquanto a resposta chega, fica como
  código. Diagrama com erro mostra a mensagem do Mermaid e o código. Tocar abre em tela cheia com
  zoom; copiar a mensagem e a busca continuam usando o texto do diagrama. O desenho é feito pelo
  servidor do Hangar, com o Chromium que ele já usa para as páginas da conversa e sem acesso à rede;
  sem Chromium no servidor, o diagrama fica como código com o aviso e **Tentar de novo**.
- **Atividade / Workflows:** ícone de atividade no topo (pulsa quando há workflow/agente rodando) →
  abre o painel: tarefas + workflows → fases/agentes → prompt+resultado de cada agente (3 níveis).
  No app do celular, cada subagente mostra a ação de agora e há quanto tempo trabalha; quem termina passa para
  **Terminados** com o começo da resposta. Tocar abre a resposta, o pedido e as etapas numa linha do tempo, com filtro
  por ferramenta; arrastar da borda esquerda volta para a lista.
- **Interromper:** botão **⏹ stop** (manda `Esc`).
- **Estilo Etapas** (só no computador, **Aparência → Chamadas de ferramenta → Etapas**): o trabalho do agente fica numa linha com
  quantas vezes ele pensou, o que mudou, o que falhou e o tempo. Aberta, mostra uma etapa por linha; resultado em JSON aparece em
  campos com nome, com **Ver dados originais** ao lado. No fim da resposta, um cartão lista os arquivos mudados.
  É o padrão da instalação nova e o estilo que os temas **Claro**, **Dark**, **Clássico** e **Neutro** ligam ao serem escolhidos.
- **Pele Terminal** (no nativo, **Aparência → Chamadas de ferramenta → Terminal**): fica parecida com o Claude Code. O texto do agente abre com uma bolinha e cada chamada
  com a bolinha do estado dela (cor de destaque rodando, verde concluída, vermelha com erro); edição
  aparece como **Update** e ferramenta de MCP como `servidor - ferramenta (MCP)`, e as chamadas dos
  servidores criados por plugin ficam à vista, fora da dobra. O raciocínio terminado
  abre com o cérebro, em todas as peles.
- **Página em tela cheia:** a página HTML que o agente mostra na conversa tem o botão de tela cheia
  (no app do celular, abre numa tela própria). O diálogo tem zoom de 50% a 200%
  pelos botões, **Ctrl+roda** ou **Ctrl+=/-/0** (no app, pinça); a página continua viva e
  clicável no zoom escolhido. **Esc** fecha.

### Mods do Claude Code (faixa e painéis)
Sessões com terminal espelham o que os mods do Claude Code desenham, sem código de mod nenhum
no Hangar:
- **Faixa acima do prompt** (barra de progresso, acompanhamento de review…): aparece acima do campo
  de mensagem e se atualiza na hora, mesmo com a sessão parada.
- **Painel que um mod abre:** no app de desktop, coluna à direita da conversa quando o terminal o
  ancora e há espaço para os dois; senão, e sempre no celular, bloco acima do campo de mensagem, com o ✕
  que fecha o painel no terminal também.
- **Botões dos mods clicam pelo app:** o clique vira clique de mouse no terminal da sessão, e o
  Hangar abre as sessões Claude em tela cheia, o modo em que o Claude Code liga o mouse. Se o botão
  não estiver na tela, aparecer duas vezes ou o terminal estiver em modo de rolagem, o app avisa e
  não clica.
- **Copiar e abrir link** num botão clicado pelo app acontecem no aparelho de quem clicou, não na
  máquina do terminal: o texto vai para a área de transferência dele e o link abre no navegador
  dele. Clique feito no próprio terminal segue como sempre.

### Multi-PC
Cada PC tem o próprio Hangar e o **próprio** token. Em **Configurações → Servidores → Adicionar
servidor**, informe o endereço (ou cole o link de pareamento do QR) e o token dela; **Buscar no
Tailscale** acha as máquinas da tailnet que respondem. Escolha se a máquina entra na lista deste
aparelho (**Mostrar as sessões dele**) e/ou se as sessões das duas trocam recados: isso grava
endereço e token de uma no `backend/peers.json` da outra, e cada uma precisa de `CP_SERVER_ID`.
As sessões de todas aparecem numa lista só. Para ajustes, chaves e regras valerem em todas, escolha a
[máquina principal](#máquina-principal-a-mesma-configuração-em-todas).

### Balanceamento (em qual máquina a sessão nasce)

Com várias máquinas ligadas como peers (acima), a sessão nova sem máquina escolhida nasce na máquina
certa em vez de lotar a que você está usando. Fica onde está quando a pasta já tem uma sessão aberta
nessa máquina, quando há trabalho não publicado (commit não enviado, mudança não commitada, branch sem
upstream) ou quando a pasta não é um repositório git. Fora disso valem as suas regras e, depois, os
limites de carga: a máquina com menos de 15% de memória livre, 6 ou mais sessões trabalhando ou
processador acima de 80% sai da escolha, e vai a que tem menos sessões trabalhando.

- **Onde configurar.** App de desktop: **Configurações → Servidor → Balanceamento**. App do
  celular: **Configurações → Balanceamento**. A tela grava as regras em todas as máquinas ligadas e
  avisa qual ficou diferente ou está numa versão sem o balanceamento.
- **Quando escolher.** Separado para a tela e para o agente. Na tela: *Desligado*, *Sugerir* (padrão:
  a Nova conversa já vem com a máquina marcada e o motivo na dica da pílula; você troca antes de
  criar) ou *Perguntar* (por enquanto a tela abre sem máquina marcada). No agente: *Desligado*, *Automático* (padrão: abre na máquina escolhida e diz
  onde e por quê) ou *Perguntar* (o agente recebe a sugestão e pergunta a você).
- **Limites**, **Projeto sempre numa máquina** (o repositório pelo `origin` → a máquina dele),
  **Horários a evitar** (dias, das/até e fuso; a máquina sai da escolha nesse horário) e **Onde
  clonar repositório que falta** (por máquina; vazio, vale a pasta onde ficam os outros repositórios
  dela).
- **O que o agente faz.** `hangar-send --new <nome> <pasta>` rodando dentro de uma sessão e a tool
  `new_session` sem máquina pedem a escolha ao servidor (o `hangar-send` sem sessão de origem, num
  terminal fora de sessão ou no vigia da orquestração, abre nesta máquina); a saída diz
  `máquina: <id> — <motivo>`, e a resposta da tool traz
  `placement` e `target` (`servidor::nome` quando abriu noutra máquina): use o `target` para mandar
  recado, interromper ou fechar. `--machine <id>` (`machine` na tool; o nome dela no `peers.json` ou o
  `CP_SERVER_ID` dela) abre naquela máquina, com a
  pasta traduzida para o mesmo projeto lá, numa worktree limpa da branch. Se nenhuma máquina com o
  repositório sobrou, ele é clonado na escolhida e a sessão nasce avisando que precisa instalar as
  dependências (o `.env` não vai junto).
- **O que nunca muda de máquina.** `claude`/`codex`/… digitados no terminal, tarefas agendadas,
  reabrir, retomar, trocar de conta, convidados, sessão com conta ou motor desta máquina e a
  orquestração. Sessão já aberta não é movida.

### Compartilhar sessão

Manda UMA sessão para outra pessoa que também usa o Hangar. Ela vê a sessão na lista dela, dentro de
um servidor "Convite · <você>", e pode tudo ali: conversar, trocar modelo e permissão, terminal.

- **Memória privada.** A conversa compartilhada continua com a [memória do Hangar](#memória-do-hangar):
  quem entra vê as notas que ela recebeu e pode pedir ao agente que leia ou grave outras. Convide só
  quem pode alcançar a sua memória.
- **Quem entra pode tudo nesta máquina, como você.** A sessão roda comandos sem pedir permissão e o
  terminal alcança suas outras sessões. Compartilhe só com quem você confia.
- **Pré-requisitos, uma vez só:** `sudo tailscale set --operator=$USER` (só no Linux; o `install.sh`
  já roda) e o Funnel liberado na política da tailnet. Quando falta algo, o diálogo mostra dois botões:
  **"Autorizar"** (app nativo no Linux, com o servidor desta máquina) pede a sua senha e libera o
  operador; nos outros casos o comando aparece com "Copiar". **"Liberar no Tailscale"** abre a página do
  Tailscale que libera o Funnel e fica conferindo por 5 min: liberou, o aviso some e o "Gerar link de
  convite" volta.
- **Compartilhar:** menu da sessão → "Compartilhar sessão" → "Gerar link de convite". Enquanto o
  servidor confere que o link já abre pela internet (até ~3 min), aparece "Preparando o acesso de
  fora…"; se não abrir, o diálogo diz em que etapa parou (DNS ou Funnel) e você gera de novo. O link
  `https://<máquina>.ts.net:8443/convite/<código>` vale 24 h e serve uma vez só. Mande pelo WhatsApp.
  Compartilhar precisa do servidor Rust do Hangar rodando na máquina: sem ele a porta do convite
  fica fechada e o diálogo avisa.
  Na mesma rede, sem Tailscale: "Gerar link local" dá `http://<ip-da-rede>:8766/convite/<código>`,
  que só abre de quem está naquela rede (a máquina precisa de `CP_LAN_BIND_IP=0.0.0.0`).
- **Receber:** no app nativo, clique no link (ou "Entrar em sessão compartilhada" na página
  Servidores e cole). No Linux, abrir o app pelo `hangar://`
  depende da versão nativa nova (o `install-linux.sh` do pacote registra o esquema); no Windows o
  registro vem do `.ps1` do repositório.
- **Encerrar:** "Revogar" num aparelho, "Encerrar todos", ou fechar a sessão. Conexões abertas caem
  em cerca de 5 s. Sem convite ativo o Funnel da porta 8443 desliga sozinho.
- **O que o convidado não faz:** ele não conta como o seu app aberto (você segue recebendo as
  notificações) e a lista dele não mostra o nome das suas outras sessões. Servidor de convite que
  responde "encerrado" (ou 401) vira "compartilhamento encerrado"; erro 503, 502 ou conexão recusada
  é passageiro (você trocando o modo da sessão, tmux ou túnel fora, o servidor do Hangar
  reiniciando) e ele tenta de novo, o código não foi gasto.

### Parear com a sessão de outra pessoa

Junta uma sessão sua com a de outra pessoa que usa o Hangar: as duas trocam recados e cada um vê a
sessão do outro dentro do próprio grupo. Usa os mesmos pré-requisitos do compartilhamento.

- **Convidar:** menu da sessão → "Compartilhar sessão" → "Convidar para parear" (no app do
  celular, "Convidar para parear" direto no menu) → escolha o acesso que a outra pessoa terá:
  **"Ver e mandar recado"** (lê a conversa e manda recados) ou **"Acesso completo"** (escreve nas
  sessões do grupo, inclusive o terminal desta máquina). O link
  `…ts.net:8443/par/…` só aparece depois de conferido pela internet, como no compartilhamento.
- **Aceitar:** "Parear por convite…" no menu da sessão (ou em Máquinas, no app do celular; no nativo,
  basta clicar no link), cole o link, escolha a sua sessão e o acesso que VOCÊ dá. O aviso diz o que a outra pessoa te
  deu. Nos dois lados, a sessão de fora aparece dentro do grupo, marcada "de <dono>", com o
  cabeçalho `sua-sessão ↔ apelido::sessão (dono)`.
- **O nível vale para o grupo inteiro.** Quem você puser no grupo pela tela, com par em acesso
  completo, pede confirmação e já entra liberado. Quem entrar por agente (`hangar-send --pair`,
  MCP) fica com "ver e mandar recado" e a linha mostra "Acesso completo pendente" com o botão
  "Liberar para <dono>". Grupo de orquestração não aceita sessão de fora.
- **Sair:** na sessão de fora, "Sair do pareamento com <dono>" (a sessão dela continua rodando;
  vocês param de se ver). Na sua sessão, "Desfazer par com <dono>". Tirar do grupo a sessão que
  fez o par, ou fechá-la, desfaz o par para o grupo inteiro; tirar outra só corta o acesso a ela.
- Do outro lado com Hangar antigo, o par funciona com "ver e mandar recado" dos dois lados.

### Opções do Claude Code

Em **Configurações → Harnesses → Claude Code → Opções**, a preferência **Atualizar barra de
status** permite ao instalador do Hangar configurar a barra do Claude Code. Ela vem ligada por
padrão. Para manter uma barra personalizada, desligue a opção e clique em **Salvar**.

A escolha fica no servidor selecionado e vale nas instalações e atualizações seguintes, em
Linux e Windows, mesmo com o backend parado. Salvar a preferência não troca nem restaura a barra
atual; desligá-la preserva o comando que já está configurado. No desktop, as opções abrem em
modal; no celular, em uma folha.

### Contexto estendido do Codex

Em **Configurações → Harnesses → Codex → Opções**, habilite **Contexto estendido (até 1M)** e
clique em **Salvar**. A opção usa `model_context_window` na configuração oficial do Codex e vale
para novas sessões. Desativar restaura o valor anterior; o limite personalizado de compactação,
quando existir, continua valendo e aparece na tela.

O Codex limita a janela ao máximo permitido pelo modelo. O painel mostra os limites anunciados
pelo catálogo local; em 07/09/2026, o Codex 0.153.4 desta instalação anunciava 872.000 tokens para
Astra e Sol, embora a documentação dos modelos informe contexto de até 1.050.000 tokens. A opção
não altera o catálogo nem promete uma janela maior que a aceita pelo CLI.

Nessa versão, janela utilizável e compactação são valores distintos: a janela utilizável é 95%
da janela configurada e o gatilho padrão de compactação é 90%. Assim, o padrão de 272.000 vira
258.400 utilizáveis e compacta a partir de 244.800; com 872.000, são 828.400 utilizáveis e gatilho
de 784.800. Um limite personalizado de compactação menor continua antecipando esse gatilho.

### Contas Codex (ChatGPT)

Para cadastrar uma conta de assinatura, abra **Configurações → Servidor → Contas e provedores →
+ Nova conta → Conta por assinatura → Conta do ChatGPT (Codex)**. Dê um nome à conta e conclua o
login OAuth nativo por código de dispositivo: o Hangar mostra um endereço HTTPS e um código, e só
marca o login como concluído depois da confirmação do Codex. **Chave de API** segue o caminho
separado de cadastro de chave para provedores; ela não é login OAuth da assinatura ChatGPT.

A conta padrão usa o `CODEX_HOME` atual, e cada conta adicional recebe o seu.

**No Linux**, as contas dividem a configuração da padrão por atalho: modelo, instruções, agentes, skills, hooks e plugins são os
mesmos, e uma troca de configuração numa conta vale em todas. Skill nova na padrão chega às outras na próxima
sincronização ao fundo. A skill criada ou o agente mudado numa conta adicional fica só nela; se a padrão ganhar uma skill com o
mesmo nome, vale a da padrão, e a outra fica guardada como abaixo. Login, histórico, sessões e plugins remotos continuam de cada conta. Uma conta que já
existia só troca as pastas dela quando nenhum Codex estiver aberto nela, e o que ela tinha fica guardado em `.hangar-before-links`,
na pasta da conta. Conta com provedor, endereço, forma de login ou pasta de banco próprios no `config.toml` continua com a cópia abaixo.

**No Windows e no macOS**, a conta adicional, ao ser preparada, herda seletivamente preferências, referências de agentes/skills/hooks e plugins
da conta padrão. A autenticação, o histórico, as sessões, os rollouts, os bancos locais, caches e
o estado de confiança ficam no diretório da conta escolhida. Uma preparação parcial ou com erro
mostra as pendências; o Hangar não aprova hooks automaticamente. Se aparecer o aviso de confiança,
confirme os itens no próprio Codex antes de usar a conta.

Com a cópia, os plugins continuam instalados por conta.

Ao criar uma sessão pelo Hangar, escolha **Codex** e a conta no campo **Conta do Codex**. A conta
padrão vem marcada quando está disponível, mas a seleção é explícita e acompanha a criação até o
processo do Codex. O formulário bloqueia uma conta sem login confirmado. A primeira sessão de uma conta
nova pode abrir antes de os plugins e as skills terminarem de sincronizar.
OAuth e chave de API aparecem apenas como método de autenticação; a origem da conversa é a conta
Codex selecionada.

Em **Contas e provedores**, cada janela de cota mostra quando reinicia. Quando o Codex informar
redefinições guardadas, a conta mostra quantidade e expiração. O botão só libera quando a janela
semanal chegar a 100%; antes de gastar, a tela confirma que as janelas elegíveis serão restauradas
e que a data do reset semanal mudará.

No **Arquivo**, a retomada usa a conta registrada nos metadados da conversa e não troca de conta
por cota ou por conveniência. Se a origem ficar ambígua, a retomada é recusada até haver uma única
conta identificada. Esse fluxo não apaga, rotaciona nem migra credenciais ou conversas entre contas.

### Antigravity (Google AI)

O Hangar abre o Antigravity CLI (`agy`), o programa oficial do Google, igual ao Claude e ao Codex.
Com o `agy` instalado (**Configurações → Agentes** mostra e instala), escolha **Antigravity** ao
criar a sessão: ela roda no terminal (tmux), com o modelo escolhido na lista que o próprio `agy`
devolve para a conta. O esforço já vem no nome do modelo. A sessão abre em **Aceitar edições**,
**Automático** ou **Plano**: o `agy` com terminal não abre no modo que pergunta antes de agir.

Com a sessão aberta, modelo e modo trocam pelas mesmas pílulas do Claude, na caixa de digitar:
o modelo pela lista do `agy` (o Hangar digita `/model` no terminal), e o modo pelo ciclo do
shift+tab do `agy` (Automático, Plano, Manual e Aceitar edições). Depois de aberta, o modo
**Manual**, que pergunta antes de agir, também está no ciclo. A troca espera a sessão parada e a caixa
de digitar vazia. A linha de contexto mostra os tokens da última resposta, sem porcentagem: o
tamanho da janela do modelo não é conhecido.

Por enquanto só a conta padrão do `agy` (a do `~/.gemini`) funciona: o `agy` com terminal ignora a
pasta de outra conta. Para entrar, use **Contas e provedores** na conta do Google (Antigravity):
abra o link, entre com a conta Google e cole o código (ou o endereço) que a página do Antigravity
mostrar. Na primeira sessão, o `agy` mostra os Termos do Google no terminal, e quem aceita é você.

O Hangar não lê o login do Google, não consulta cota e não troca de conta sozinho.

### OpenCode

O Hangar usa o OpenCode 2; a versão 1 não serve. Se ele não está no computador, **Configurações → Agentes** tem o botão
**Instalar**, que roda `npm install -g @opencode/cli`. A versão 2 converte as conversas da 1, então o Hangar guarda antes uma
cópia dos dados numa pasta `opencode-hangar-backup-N` ao lado da original, em `~/.local/share` ou no `XDG_DATA_HOME` que
você definiu (a saída do instalador diz qual; ele nunca a apaga). Com a versão 1 instalada, remova-a primeiro (`npm uninstall -g opencode-ai`, se veio do npm) e recarregue a tela.
O Hangar não atualiza o OpenCode sozinho.

Com ele instalado, escolha **OpenCode** ao criar a sessão, a pasta e, se quiser, o modelo e o esforço. Sem modelo, vale o
padrão do próprio OpenCode. A lista agrupa os modelos pelo provedor, a busca acha pelos dois, e a estrela põe o modelo em
**Favoritos**, no topo. Os favoritos ficam no aparelho em que você os marcou. **Grátis** é o modelo que o próprio OpenCode
oferece sem custo, e não precisa de chave. Se houver uma chave do próprio OpenCode guardada, ele a usa também no grátis: vencida, ela
dá erro até você trocá-la ou desconectá-la em **Configurações → Contas**.

Para ligar um provedor, abra **Configurações → Contas**: no computador, **Adicionar conta… → Provedor para o OpenCode**; no
celular, **+ Provedor do OpenCode**. A lista e as formas de entrar (chave ou login) vêm do OpenCode instalado no servidor. A
chave fica guardada nele, e o Hangar não guarda cópia. O que já está ligado aparece na lista de contas, em **Outros**, com
**Trocar chave** e **Desconectar**; o que vem de variável de ambiente do servidor só se tira de lá. O OpenCode Go só entra na
lista com uma chave própria dele guardada no OpenCode; ligado só pela variável de ambiente, ele não aparece. Quem prefere o
terminal continua podendo usar `/connect` no próprio OpenCode.

A conversa abre no chat, com as ferramentas, os pedidos de permissão e as perguntas em cartão. Abra **com terminal** para
ter também a tela do OpenCode; abrir ou fechar o terminal depois não interrompe a conversa, e o que você digita num lado
aparece no outro. **Permitir sempre** vale para o projeto inteiro no OpenCode, não só para aquela conversa.

Os subagentes que a conversa abre aparecem na Atividade, com a conversa de cada um, e dá para parar um deles ou mandar
mensagem direto. Parar um subagente para também os que ele abriu, e fechar a sessão para todos.

Os modos são Manual, Aceitar edições, Plano e Sem pedir permissão. Sem escolher nem salvar um padrão, a sessão nova
abre no modo padrão do Claude desta máquina: Sem pedir permissão, se você não configurou outro. Quando o do Claude não é Aceitar
edições, Plano nem Sem pedir permissão, valem as regras do próprio OpenCode. Em Sem pedir permissão, a busca na internet também é
liberada sozinha na primeira vez que o OpenCode pergunta. Sessão que já existia continua como estava, e a conversa retomada pelo
**Arquivo** segue as regras do OpenCode, a menos que haja um padrão salvo.
Uma conversa fechada volta pelo **Arquivo**. No terminal, `/new` abre outra conversa que o chat não acompanha: para
começar do zero, abra outra sessão. O custo aparece na conversa e na lista de
sessões: é o valor que o próprio OpenCode calcula, somado ao dos subagentes, e some quando é zero (modelo grátis ou por
assinatura). A tela **Custos** soma as conversas que você abriu pelo Hangar, inclusive o que elas gastaram antes, e usa esse
mesmo valor. Onde o OpenCode não o calcula (login por assinatura), ela estima pelas tarifas, como nos outros agentes. Conversa
usada só no terminal, fora do Hangar, não entra.

Quem entrou no OpenCode Console pelo OpenCode vê a cota na conversa: com um modelo do **OpenCode Go**, quanto já usou das
5 horas, da semana e do mês; com outro modelo do Console que tenha limite de gasto, quanto já usou do limite do mês. Ela é
lida ao abrir a sessão, no fim de cada resposta e ao trocar de modelo. No computador, o anel **Conta** mostra a mais
cheia, e o cartão que ele abre, todas. Com chave de API (inclusive a do Go) ou login de outro provedor, o OpenCode não
informa limite e o anel **Conta** fica sem dado; versão antiga do OpenCode também não informa.

A conversa pode sair do OpenCode para outro agente, ou vir de outro agente para ele, como nas outras trocas. No computador, abra o
seletor de modelos e escolha a aba do agente; no celular, use **Trocar de agente** nas opções da sessão do OpenCode, ou escolha
**OpenCode** na tela de troca das outras. O OpenCode começa uma conversa nova com o contexto da anterior, no modelo que você escolher.
**Continuar em outra máquina** leva um resumo da conversa, e a máquina de destino precisa ter o OpenCode instalado.

### Continuar uma sessão Claude no Codex (em validação)

O código já está na versão principal, mas o recurso segue em validação: ainda não foi aceito no
uso completo (ver a prova abaixo). A seleção existe só no desktop nativo; estes passos descrevem
esse fluxo, sem seletor no app móvel.

1. Abra o **anel de contas** da sessão Claude e escolha uma conta **Codex**.
2. Confira **conta, modelo e esforço**, nos mesmos controles da Nova sessão. **Padrão** deixa o
   Codex resolver a configuração da conta. Mudar de conta recarrega seu catálogo; escolhas
   incompatíveis deixam de valer. Carregamento, falta de login, catálogo vazio e erro impedem a
   confirmação.
3. Confirme a transferência. Fechar ou cancelar o diálogo antes de confirmar mantém o Claude.
   A transferência exige a sessão parada, sem ferramenta, pergunta, permissão ou entrega
   pendente. Não inicia um turno nem pede ao Claude que resuma a conversa.

A troca conserva nome, cartão, chave, pasta, modo com/sem terminal, pareamento, grupo e ação
encadeada. O contexto disponível do ramo Claude entra na thread Codex pela API nativa, sem
resumo substituto nem cortes para caber. No Hangar, a conversa anterior vem da origem
preservada e os turnos seguintes vêm do Codex. A TUI Codex mostra somente os turnos novos.
As próximas ferramentas são as do Codex; `Read`, `Edit` e `Bash` antigos continuam como
histórico e não são executados novamente. Só Claude → Codex está incluído.

Capacidade desconhecida, contexto acima da estimativa permitida, mídia incompatível ou
conteúdo necessário que não possa ser preservado causam recusa explícita. A estimativa usa
bytes UTF-8 e reservas para instruções, ferramentas, imagens e continuação; não é uma
contagem pelo tokenizer e pode recusar uma conversa que caberia. Texto de pensamento
disponível é guardado como histórico identificado, sem importar a assinatura como raciocínio
Codex. Conteúdo redigido, criptografado ou já cortado na origem não pode ser recuperado.

Se a preparação falhar depois de parar o Claude, o backend tenta restaurá-lo pelo transcript
original. Se não puder confirmar a restauração ou a saída dos processos preparados, mantém o
erro e o histórico da origem, com **Recarregar** para tentar a recuperação. Uma queda dura
sem registro suficiente dos processos pode continuar nesse estado; a recuperação automática
não é garantida. O terminal direto não obedece à trava de entrada do backend: nesta
implementação, o estado é conferido novamente logo antes de parar a origem.

A prova disponível usou Codex CLI 0.159.3 em stdio com fonte artificial e resposta simulada em
loopback: conferiu bytes importados após reinício e recusa de contexto maior, sem inferência
ou custo real. Modelo real, fonte real, interface/foco, guardas com processos reais, modo Plano,
permissões, WebSocket/TUI, Arquivo/recarga completos e Windows permanecem pendentes. Testes
automatizados não rodaram. A [medição](decisoes/harnesses.md#transferência-claude--codex-captura-nativa-em-validação)
detalha o alcance dessa prova.

### App de desktop (nativo)

No computador, o Hangar é o **app nativo** (`desktop-native/`, em Rust, desenhado na GPU, sem
navegador por baixo). O instalador já o baixa; para baixar à mão, use a
[release `native-latest`](https://github.com/jeffer1312/hangar/releases/tag/native-latest):

| Plataforma | Arquivo |
|---|---|
| Windows x64 | `Hangar-windows-x86_64.zip` (contém o `Hangar.exe`) |
| Linux x86_64 | `Hangar-linux-x86_64.tar.gz`, `.deb` ou `.rpm` |
| macOS Apple Silicon | `Hangar-macos-aarch64.zip` (instale o servidor pelo terminal antes) |

- **Sem assinatura digital.** No Windows o SmartScreen avisa na primeira vez: **Mais informações →
  Executar assim mesmo**. No macOS, clique com o botão direito → **Abrir** na primeira vez.
- **Instala o servidor se faltar (Linux e Windows).** Aberto numa máquina onde não acha o Hangar,
  o app abre perguntando se é para instalar ali ou entrar numa conta que você já usa; se achar, só
  conecta. Ver [O assistente de instalação](#o-assistente-de-instalação).
- **Atualiza sozinho.** Quando há versão nova do app, a barra de cima oferece **Atualizar**: ele
  baixa, confere o sha256 da release e reinicia; se a versão nova não abrir, a anterior volta.

**Bandeja (Linux e Windows):** **Configurações → Geral → Manter na bandeja ao fechar** põe um
ícone do Hangar na bandeja do sistema. Ligada, fechar a janela esconde o app em vez de encerrar:
ele continua aberto e avisando. Clique no ícone para mostrar ou esconder a janela; o menu dele
tem **Abrir Hangar** e **Sair**. Sem bandeja no sistema, fechar encerra como sempre.

### Busca e custos

- **Buscar em todas as conversas:** no app nativo, **Ctrl+K** (⌘K no macOS) busca por sessões e
  pelo texto das conversas, vivas e fechadas, em todas as suas máquinas (convites ficam de fora);
  **Retomar a conversa** abre uma sessão nova com ela.
- **Custos e uso:** a tela **Custos** (no nativo também **Ctrl+Alt+C**) mostra tokens e custo
  estimado por dia, por conta/provedor, por CLI e por projeto. É estimativa com tarifa de API,
  não a fatura do Claude ou do ChatGPT. A cota de cada conta fica em **Contas e provedores**.

### Memória do Hangar

Guarde uma decisão em uma sessão e consulte a justificativa em outra, mesmo ao trocar de
agente ou de conta. A memória começa desligada, e a chave vale para **todas as suas máquinas**.

- **No desktop**, abra **Configurações → Memória** e ligue a chave no topo da página.
- **No app do celular**, abra **Configurações → Memória → Ajustes** e ligue **Memória
  ligada**.
- Se o servidor for antigo, atualize-o e use **Tentar novamente**. A tela espera a confirmação
  do servidor antes de mostrar a memória como ligada.

Reabra as sessões em andamento depois de ligar ou desligar. Com a memória ligada, o Hangar
assume a memória automática nas sessões do Claude Code que ele inicia. Os arquivos anteriores
e as instruções do projeto continuam no lugar. **Desligar preserva as notas.**

#### Encontrar uma decisão no primeiro pedido

Com a memória ligada, abra uma conversa privada e envie seu pedido normalmente. O Hangar
busca até duas notas locais em segundo plano no primeiro pedido útil. Saudações,
confirmações curtas, comandos e rascunhos ficam de fora. A consulta explícita continua
disponível durante a conversa.

Depois de usar uma ferramenta, o Claude pode receber trechos do histórico. O Codex,
o Pi e o omp recebem referências para consultar a fonte. Se a resposta terminar antes
da busca ou o agente não usar uma ferramenta compatível, o resultado é descartado.
Kimi e Antigravity mantêm a consulta sob demanda. Reabra as sessões ao ligar ou desligar.

Para permitir uma busca externa quando o texto local não bastar, escolha **Incluir o
primeiro pedido** ao autorizar a busca por significado no projeto. A opção começa
desligada. O Hangar pode enviar até oito termos ao OpenRouter, com cobrança de uma
consulta. A escolha anterior de usar o Qwen em consultas explícitas não autoriza esse
envio. Para mudar a escolha, desative a busca por significado e autorize novamente.

#### Receber notas a cada mensagem

Em **Configurações → Memória → Busca**, ligue **Procurar a cada mensagem** para o agente receber, junto com
cada mensagem sua, até duas notas que ajudem a responder. Vale para Claude, Codex e Antigravity, em todas as
suas máquinas. A opção começa desligada e precisa da chave do OpenRouter da busca pelo sentido.

A procura é feita nesta máquina. Para escolher entre as notas achadas, o Hangar manda ao OpenRouter a sua
mensagem, o fim da última resposta do agente e trechos dessas notas, só para provedores que não guardam o
texto. Chaves e tokens de
formato conhecido são escondidos antes; uma senha escrita no meio da frase, não. A espera
tem limite: 4 segundos para a resposta do OpenRouter e 6 no total. Passou disso, o Claude e o Codex ainda tentam a
busca do primeiro pedido, e o Antigravity segue sem nota. Recados de outras sessões, comandos e tarefas agendadas não são
procurados. Com a opção ligada, ela substitui a busca do primeiro pedido. Sessões Codex já abertas precisam ser
reabertas.

#### Escolher como resumir

Em **Configurações → Memória → Resumos**, o padrão é **Manual**. Você e o agente podem
registrar notas sem gastar cota com resumos automáticos. Para gerá-los, escolha **Conta da
sessão** em sessões Claude ou Codex, uma conta Claude ou Codex da lista ou **API configurada**.
A opção de API mostra o servidor e o modelo configurados. Se o destino mudar, selecione
a API novamente para autorizar novos envios.

Nos modos automáticos, o servidor envia trechos da conversa ao provedor escolhido. Isso
consome cota da conta ou créditos da API. A captura considera as sessões gerenciadas abertas
depois da escolha. O histórico anterior fica de fora.

A sessão só pode gerar resumos no projeto em que foi aberta. Depois de trocar a origem
Git ou o vínculo de uma pasta, abra uma sessão nova para resumir no outro projeto.

**Pausar captura**, em **Notas do projeto**, interrompe os resumos automáticos só desse
projeto. As notas continuam disponíveis. Ao retomar, o período pausado fica de fora.

#### Consultar, corrigir e esquecer

1. No desktop, abra uma sessão privada do projeto e vá a **Configurações → Memória →
   Notas do projeto → Consultar, corrigir e esquecer**. No celular, toque em **Notas do projeto**
   e escolha a **Sessão privada**.
2. Use **Nova nota** para registrar um título e um texto. Para reencontrar uma nota, busque
   por palavras ou cole o ID na busca. A lista mostra até 30 notas vigentes. Sem termos, as
   fixadas vêm primeiro. Abra a nota e escolha **Fixar** para priorizá-la no índice de abertura
   ou **Desafixar** para tirar essa prioridade. A busca por texto roda no próprio servidor e
   dispensa chave de API.
3. Abra o resultado e confira o título, a revisão e a fonte, quando disponível. **Histórico**
   mostra as versões anteriores. **Corrigir → Salvar** cria outra revisão. Se a nota ou o
   projeto mudar enquanto a tela estiver aberta, recarregue e confira antes de repetir a edição.
4. Para excluir, abra a nota e escolha **Esquecer → Esquecer a nota**. A exclusão retira a
   nota da busca, das consultas e da exportação. O servidor conserva os arquivos de revisão
   e a marca de exclusão para que reconstruir o índice não faça a nota reaparecer.

Dentro de uma sessão identificada, o agente pode consultar a memória e criar notas. Para
pedir que uma nota seja esquecida, `hangar-send --memory forget <id> <revisão>` confere a
revisão e orienta o dono a buscar o ID na página de Memória. Só o dono confirma a exclusão
no app. Confira o título e a revisão do resultado antes de confirmar.

**Importar Markdown** permite colar o texto, escolher **Revisar antes de importar**, marcar
as notas e usar **Importar seleção**. Para voltar atrás, use **Desfazer importação** enquanto
o lote estiver na tela. Uma edição posterior impede desfazer o lote. **Copiar notas em
Markdown** envia os títulos e textos vigentes para a área de transferência do aparelho.
A cópia fica fora da proteção do Hangar e não inclui o histórico de revisões.

#### Buscar por significado com o Qwen

A busca começa por texto em cada projeto e funciona sem credencial. Para encontrar notas com
outras palavras, o dono pode autorizar o **Qwen3 Embedding 8B** pelo OpenRouter. A conta
escolhida para escrever resumos continua independente.

1. Em **Configurações → Chaves de API** (ou direto no seletor em **Configurações → Memória →
   Notas do projeto**), cadastre uma chave do **OpenRouter** (recomendado com limite de gasto) e
   vincule-a à **Busca por significado**. Quem já usava a entrada `OpenRouter Memória` com política
   **Liberada** no **Cofre** local continua funcionando sem copiar o segredo para fora do Cofre,
   enquanto não houver chave vinculada no cadastro central.
2. No desktop ou no celular, abra **Configurações → Memória → Notas do projeto**. Na sessão
   privada do projeto, escolha **Revisar envio**. Confira o identificador, os dados e a estimativa
   para preparar o índice. O valor usa um teto por milhão de tokens e uma estimativa conservadora
   do tamanho do acervo. Consultas e alterações posteriores também podem consumir créditos.
3. Se concordar, escolha **Autorizar e ativar**. O servidor envia os títulos e corpos das notas
   e resumos vigentes desse projeto e, nas buscas por significado, a consulta digitada por você
   ou pelo agente. O pedido exige [retenção zero (ZDR)](https://openrouter.ai/docs/guides/features/zdr)
   e rejeita coleta para treino. A política do provedor descreve as exceções. Os vetores ficam
   na máquina que executa o servidor.
4. Use **Atualizar estado** para conferir o andamento. Enquanto o índice estiver incompleto ou
   o serviço indisponível, a busca usa texto. Identificadores isolados como `LIV-417` usam a
   busca local. Abrir a sessão ou listar as notas não consome créditos de consulta.
   Em um aplicativo antigo, as pesquisas do dono continuam locais até atualizar o aplicativo.
5. **Pausar captura** também suspende os envios de busca nesse projeto. **Desativar** revoga a
   autorização. Desligar a memória para os envios, mas a escolha pode voltar quando você religar: para
   não enviar mais, escolha **Pelas palavras** em **Ajustes** antes de desligar.
   Um pedido já iniciado pode terminar o envio e gerar cobrança depois da desativação. Se a indexação ficar sem confirmação
   de um lote, o servidor suspende novas tentativas para evitar repetir a cobrança. Depois
   de verificar a conta, desative e autorize novamente para retomar.
   As notas permanecem disponíveis quando
   a memória for reativada.

#### Sincronizar entre suas máquinas

Com a memória ligada, as notas de todos os projetos e das camadas Pessoal e Conhecimento vão
sozinhas para as outras máquinas cadastradas em **Servidores**, sem cartão nem aprovação. A
troca usa o chaveiro do Linux ou do Windows. No macOS, a memória fica só na própria máquina.

1. Cadastre as duas máquinas uma na outra, em **Configurações → Servidores**, com identificadores
   distintos. As pastas podem ser diferentes: o projeto é reconhecido pelo `origin` do Git. Sem ele,
   vale o caminho da pasta.
2. Em **Configurações → Memória → Ajustes**, veja em **Máquinas** se cada uma está **em dia** ou
   quantas alterações esperam ela voltar. O estado mostrado é o de um projeto, não o do acervo inteiro.

Vão junto os resumos, as edições, as exclusões e as escolhas da memória que a outra máquina consegue
aplicar (a conta escolhida para anotar não vai). A pasta dos arquivos,
o índice de busca e os hábitos são de cada máquina. As conversas originais, os anexos e as tarefas não
acompanham as notas, e um projeto com a captura pausada fica de fora.

**Se a mesma nota mudar nas duas máquinas**, vale a versão mais recente, e a outra continua no
histórico da nota. Se uma das duas esqueceu a nota, a exclusão vence, mesmo sobre uma edição posterior.

**Se as máquinas não ficam ligadas ao mesmo tempo**, ligue **Guardar para quem está desligada** em
uma terceira máquina, cadastrada em **Servidores** das outras duas. Nas duas, troque **Entregar
direto** por **Entregar por** essa máquina (no celular, toque na máquina e use **Depósito opcional**).
Cada projeto novo ainda precisa que as duas fiquem ligadas juntas uma vez. A terceira guarda
lotes cifrados por até sete dias, até 64 MiB no total. Se faltar espaço ou um lote vencer, a máquina
de origem reenvia. Parar de guardar apaga os lotes de todos os projetos.

**Depois de restaurar um backup antigo**, abra o projeto em **Notas** na máquina com as notas atuais e
use **Sincronizar**. Ela confere esse projeto desde o início.

**Para uma máquina parar de receber**, tire-a de **Servidores** em todas as suas outras máquinas: a
que ainda a tiver na lista continua repassando as notas. O que ela já recebeu continua lá. Desligar a
memória também interrompe a troca e preserva as notas, mas apaga os lotes guardados. Ao religar, as
máquinas se ligam sozinhas, e **Guardar para quem está desligada** e **Entregar por** precisam ser
escolhidos de novo.

#### Revisar com o Sonho

Abra **Sonho** na página de Memória. Com a memória ligada, a máquina escolhida revisa as notas e os
resumos do próprio acervo. Ative **Sonhar este projeto** nos projetos desejados e confira a
conta ou chave e os limites de gasto. **Sonhar agora** inicia uma rodada. A síntese aponta
para as notas de origem. Consulte **O que mudou** e use **Desfazer** para voltar atrás se a
síntese ainda estiver na revisão criada pela rodada. Desligar a memória devolve ao Sonho o
comportamento anterior, de revisar a memória do Claude.

#### Publicar e consultar decisões da equipe

Em uma sessão privada, abra **Configurações → Memória → Notas do projeto → Decisões da
equipe** no desktop local ou em um aparelho aprovado por bilhete do Connect. O servidor
precisa de uma versão do Connect que identifique cada entrada na empresa. A configuração
da equipe é independente da sincronização das notas pessoais.

1. **Quem administra o projeto** escolhe a organização e cria o registro no servidor que
   vai guardar as decisões. Ative a entrada de convidados do Connect na confirmação. Ela
   permite que os servidores confiram suas identidades. Uma pessoa com convite para uma
   conversa não ganha acesso ao registro.
2. Em **Gerenciar acesso**, autorize individualmente cada conta para consultar ou publicar.
   Envie o cartão público do registro pelo canal habitual da equipe. Só quem criou o
   registro administra o acesso. O cartão sozinho não concede permissão.
3. **Quem participa** abre o projeto na própria máquina, escolhe **Entrar com cartão** e
   confirma a abertura da entrada do Connect. Confira o projeto, a organização e as
   pessoas autorizadas antes de publicar. Os dois servidores precisam estar online.
4. Escolha **Escrever decisão** ou abra uma nota e escolha **Preparar decisão da equipe**.
   Confira título, decisão, justificativa e aplicação. Remova informações privadas. O
   filtro reconhece alguns formatos de segredos, caminhos e conversas, mas não identifica
   toda informação confidencial. Use **Conferir publicação** e leia a prévia, inclusive o
   público, antes de **Confirmar publicação**.
5. Para atualizar ou retirar uma decisão, abra a versão vigente. O autor e a administração
   têm essas ações. Se outra revisão chegar primeiro, atualize a consulta e revise as
   mudanças antes de tentar de novo. Alterar a nota pessoal não altera a publicação.
   Retirar a decisão da consulta não apaga cópias que outras pessoas já tenham lido.

**Sem conexão**, salve um rascunho privado de uma decisão nova. O rascunho fica no
servidor escolhido e não entra no Sonho. Uma publicação exige nova conferência de acesso.
A tela descarta o registro ao perder acesso ou ao vencer o prazo de exibição de um minuto.
As decisões coletivas ficam fora do histórico do agente, dos resumos e da pesquisa privada.

**Para revogar**, retire o acesso da conta em **Gerenciar acesso**. Se a pessoa sair da
empresa e voltar, será preciso autorizá-la novamente. Para recuperar o registro no mesmo
servidor após mudar o endereço do Connect, a conta administradora original usa
**Reconectar registro** e distribui o novo cartão. Os demais participantes desvinculam o
cartão antigo e entram com o novo. Guarde o rascunho antes de desvincular, pois essa ação o apaga.

#### Privacidade e limites

O projeto acompanha as worktrees e os clones com origem Git equivalente no mesmo servidor.
Forks e pastas de mesmo nome ficam separados. Sem Git ou com origem ambígua, vale o caminho
local. A sessão que um convidado cria ou assume para ele fica fora da sua memória. A conversa que
você compartilha continua com ela, e o convidado vê as notas que ela recebeu. Confira as fontes
antes de agir sobre uma nota histórica.

A sincronização privada é para máquinas do mesmo dono.
O registro da equipe compartilha apenas decisões publicadas de forma explícita.
O app nativo de desktop e o app do celular oferecem os controles de memória.

### Tarefas agendadas

No app nativo e no app do celular, abra **Configurações > Tarefas agendadas**. Escolha o
servidor e use **Nova tarefa** para deixar um pedido ao agente. Você pode executar uma vez,
numa data e horário, nos dias da semana escolhidos, em intervalos ou quando chega um aviso de fora
(**Webhook**). O formulário mostra o fuso da máquina em que a tarefa vai rodar.

O webhook precisa da máquina ligada ao Hangar Connect. O aviso que chega com ela desligada fica
guardado por até 24 horas. O modelo **CI falhou na main** já traz as condições do GitHub; depois de
criar, cadastre o endereço e o segredo no repositório ou use **Pedir para um agente cadastrar**. O
passo a passo está no manual do app, em **Tarefas agendadas**.

Escolha **Nova conversa a cada execução** para definir pasta, agente, conta e modelo. O agente fica
gravado na tarefa: ela começa no Claude (ou no Codex com assinatura, se o Claude faltar, estiver
deslogado ou logado por chave de API; em máquina sem Claude nem Codex instalados, no Kimi ou no
Antigravity; fora isso, você escolhe), e a que um agente cria a seu pedido usa o agente daquela
conversa. Se ele puder cobrar por chave de API, o agente pede a sua confirmação antes. A opção
de worktree cria uma cópia própria do projeto para cada execução. Em **Uma conversa existente**,
o pedido usa o agente e a conta daquela conversa e entra na fila se ela estiver ocupada. Se a
sessão for encerrada ou começar outra conversa (`/clear`), a tarefa não envia e pede um novo destino.

A lista permite editar, pausar, ativar, executar agora e excluir uma tarefa. Ela mostra a próxima
execução, a última tentativa e o acesso à conversa criada. **Pedido enviado** confirma o envio
ao agente; não significa que ele terminou o trabalho. Excluir a tarefa mantém as conversas já
criadas, e pausar não interrompe um pedido que o agente já recebeu.

As tarefas pertencem ao servidor e continuam com o app fechado. Se a máquina estiver desligada
no horário, a tarefa vencida tem uma tentativa quando o servidor volta, sem repetir todos os
intervalos perdidos. Uma entrega que ficou sem confirmação após uma queda aparece na lista e
não é reenviada sozinha: confira a conversa antes de usar **Executar agora**.

### Modo noite

Ligue ao ir dormir e as sessões continuam trabalhando sem parar em pergunta de rotina. No app de desktop, clique na lua
da barra de cima; no celular, abra o menu **…** da lista e toque em **Modo noite**. Arraste o ponto do mostrador até a hora
de voltar (até 12 horas) e use **Ligar**. Dá para desligar antes, a qualquer hora.

- **Sessões:** todas entram, menos as que você desmarcar. Sessão aberta depois entra sozinha; a de convidado, nunca.
- **Podem mesclar:** nenhuma sessão faz merge sem esta chave ligada para ela. **Liberar merge de todas**, na primeira tela,
  vale também para as que abrirem durante a noite; desligar devolve a escolha de cada uma.
- **A lista:** em cada máquina, as mais recentes vêm primeiro. A sessão oculta entra no modo, mas só aparece ali se você
  tiver liberado o merge dela ou a desmarcado; **Liberar merge de todas** vale para ela sem trazê-la à lista.
- **Máquinas:** o modo liga em todas as suas que estiverem ligadas na hora.

Com o modo ligado, a pergunta que tem opção recomendada espera 2 minutos e segue por ela (15 se você escreveu naquela
sessão durante a noite). A resposta vale como sua. Sem recomendada, a sessão decide o que for de rotina e anota o resto. Sessão usada
nas últimas 24 horas que parou sem dizer que terminou recebe um pedido para continuar o que você já aprovou, até 3 vezes por noite.
Isto espera por você mesmo assim: reiniciar ou atualizar o Hangar, abrir janela (o navegador do Hangar pode), apagar o que não volta,
push forçado, build no EAS, mensagem em seu nome, produção, senha, mudança de escopo e tela nova sem mock aprovado. Kimi, Pi e omp podem parar numa pergunta se o terminal
delas estiver aberto na tela.

Na volta, o relatório **Bom dia** abre uma vez com o que espera por você, as escolhas feitas e o que terminou. O que espera
vem num cartão por sessão, com o que ela faz e os pedidos dela; toque no pedido para ver o comando inteiro. Sessão que já
fechou fica no fim e abre a conversa guardada. **Autorizar** libera um item, e **Trocar** manda outra escolha à sessão; o que já foi mesclado não é desfeito. Depois ele fica em
**Noites anteriores**.

### Terminal de verdade

O ícone de terminal no topo do chat abre um **terminal de verdade** — não é uma foto da tela: é a
sessão tmux anexada, com cor, seleção de texto e teclado completo. No desktop ele fica no rodapé:
arraste o canto pra mudar a altura, ou use **⤢** pra maximizar; o **✕** fecha. No celular é o
mesmo terminal (xterm) em tela cheia, com tamanho de fonte, campo de texto e uma barra de teclas.
No Windows ele roda sobre o ConPTY.

- **Um painel por sessão.** Abrir o painel da mesma sessão noutra aba/navegador derruba o primeiro,
  que mostra **desconectado · reconectar** em vez de congelar calado. Enquanto o painel está aberto,
  responder opção/pergunta **pelo chat** é recusado com um aviso na tela ("Terminal aberto nesta
  sessão. Feche o painel pra responder por aqui") — com o terminal anexado a janela do tmux fica no
  tamanho dele, e quem conta linhas na tela escolheria a opção errada. Feche o painel e responda.
- **Aba `+` (shell).** Ao lado da aba do agente, abre um **shell separado** no mesmo diretório da
  sessão — pra rodar `git`, `ls`, o que for, sem atrapalhar o agente. Ele é uma sessão tmux
  escondida (`term-<nome>`): não vira card na lista, no board nem no canvas. Encerrar a sessão do
  agente pelo app encerra o shell junto; **renomear** a sessão renomeia o shell junto — o que estiver
  rodando nele (um `npm run dev`) continua rodando, no mesmo diretório. Só se o nome de destino já
  estiver ocupado por um shell antigo é que o seu é encerrado, pra não virar sessão órfã.

### Navegador embutido

No app nativo, a entrada **Navegador** do painel lateral abre um **navegador de verdade dentro do
app**, um por sessão: no Windows é o WebView2; no Linux, um Chromium sem janela pintado no painel
(precisa do Google Chrome ou do Chromium instalado). Digite o endereço na barra e a página abre
ali: serve pra ver o `localhost:3000` do projeto sem sair do Hangar. O agente daquela sessão dirige
o MESMO navegador pelo `hangar-preview` (`open`, clicar, preencher, tirar print) — quando ele abre
uma página, o painel aparece sozinho na sua tela. Cada sessão tem até 8 abas, e o arquivo que uma
página baixa vai para a sua pasta Downloads (veja **Abas** e **Downloads** abaixo).

**Escolher elemento (app nativo):** o botão **Escolher elemento** da barra do navegador liga o modo
de escolha: o navegador realça o que está sob o ponteiro e o clique não chega à página. Clique num
elemento para mandá-lo ao campo de mensagem; **Shift+clique** soma mais de um. Esc ou o mesmo botão
cancelam. Cada elemento entra na bandeja das citações, com comentário editável, e um recorte da tela
dele vai como anexo. O agente recebe a página, o endereço, o papel e o nome acessível (os mesmos do
snapshot do `hangar-preview`), a tag, um seletor CSS e o HTML do elemento, marcados como referência.

**Pelo celular:** o app do celular ainda não mostra o navegador da sessão.

**Abas:** a faixa de abas fica acima da barra de endereço, até 8 por sessão. Ctrl+T abre uma aba,
Ctrl+W fecha a atual e Ctrl+Tab passa para a próxima. Link que abre em janela nova vira uma aba nova
no fim; com 8 abertas, ele abre na aba atual. A aba ativa é uma só, sua e do agente ao mesmo tempo:
quando ele precisa mexer numa página sem tirar da sua frente a que você está olhando, age numa aba
escondida, e a faixa marca a aba onde ele mexeu por último.

**Downloads:** o que a página baixa vai para a sua pasta Downloads; nome repetido ganha `(1)`. Uma
linha embaixo da barra mostra o andamento, com Cancelar, e no fim **Abrir** e **Mostrar na pasta**.
Programa ou script (`.exe`, `.sh`, `.AppImage` e afins) pede confirmação antes de abrir. O botão
de downloads da barra lista os desta sessão, com **Abrir pasta**. O agente vê o caminho de cada
arquivo baixado (`hangar-preview downloads`). A página que o agente monta na conversa não baixa
arquivo.

#### Usar seu login no navegador embutido

O navegador embutido começa sem login em nada. Para não precisar entrar de novo em cada site, ele
copia do seu Chrome os **cookies** (só eles: senhas, histórico e favoritos ficam no Chrome).

**Como fazer (Linux e Windows):**

1. Abra o site no navegador embutido (por exemplo `github.com`).
2. Clique em **Trazer meu login**, à direita da barra de endereço. Se a página pedir senha,
   aparece também uma linha "Esta página pede login…" com o botão **Usar meu login**: é o mesmo
   caminho.
3. No diálogo **Usar meu login em github.com**, clique em **Trazer login**. A página
   recarrega já logada, e a linha embaixo da barra diz quantos cookies vieram.

**Linux:** o Hangar lê o perfil do Chrome direto do disco, sem diálogo no Chrome e com ele aberto
ou fechado. Vale para Chrome (também Beta, Dev, Flatpak), Chromium (também Snap e Flatpak), Brave e
Firefox. Com mais de um perfil, aparece um botão por perfil ("Chrome — Pessoal") para você escolher.
Precisa do programa `sqlite3` (no Arch: `sudo pacman -S sqlite`) e do chaveiro desbloqueado (o
GNOME Keyring ou a KWallet abre junto com a sua sessão). Sem eles, a linha embaixo da barra diz
o que falta.

**Windows:** o Windows não deixa outro programa ler os cookies do Chrome no disco, então o Hangar os
pede ao próprio Chrome (ou Edge) pela depuração remota. Na primeira vez:

1. Deixe o Chrome (ou o Edge) aberto e clique em **Trazer meu login** → **Trazer login**.
2. O Hangar abre o navegador que você usou por último (Chrome ou Edge) e copia o endereço da página
   que liga a depuração (`chrome://inspect/#remote-debugging`; no Edge,
   `edge://inspect/#remote-debugging`). O navegador não abre essa página sozinho: nele, **Ctrl+L**,
   **Ctrl+V**, **Enter**.
3. Marque **Allow remote debugging for this browser instance** (a opção aparece em inglês, mesmo no
   Chrome em português). Isso fica ligado; não precisa repetir.
4. Volte ao Hangar e clique de novo em **Trazer meu login** → **Trazer login**.
5. O Chrome pergunta **Permitir a depuração remota?**: clique em **Permitir** em até 60 segundos.
   Recusou ou passou do tempo, o Hangar não insiste; é só clicar de novo.

O mesmo vale no Linux quando não há perfil legível no disco.

**Um site ou todos.** O normal é trazer só o site aberto: entram os cookies dele e dos domínios
acima (em `gist.github.com`, também os de `.github.com`). Marcando **Todos os sites**, entram os de
todos — prático, mas **os agentes que usam o navegador embutido ficam logados em tudo em que você
está logado**.

**O agente pode pedir.** O agente da sessão pode chamar `hangar-preview login github.com` quando
precisar entrar como você. Aparece no painel **"O agente pede o seu login do navegador em github.com"**
com **Permitir** e **Recusar**; só um clique seu, no app, aprova (nem o agente nem o celular
alcançam esses botões). O agente fica sabendo só quantos cookies vieram, nunca o valor deles.

**Segurança.** O navegador embutido é **um só para todas as sessões** desta máquina: um login
trazido vale no navegador de qualquer sessão e para qualquer agente que o use. Traga só o site de
que o trabalho precisa.

**Google.** No Linux, entrar na conta Google (Gmail, Drive, YouTube) digitando e-mail e senha
funciona no navegador embutido (se a conta pedir chave de acesso sem autenticador local, escolha
entrar com senha ou verificação em duas etapas). Os cookies trazidos do Chrome para o Google ainda
podem não abrir a conta.

**Desfazer.**

- Um site: saia da conta nele, no próprio navegador embutido.
- Tudo: feche o app e apague a pasta do perfil do navegador embutido — no Linux
  `~/.config/hangar-native/chromium`, no Windows `%APPDATA%\hangar-native\browser`. Ela volta vazia
  na próxima abertura. Não há botão para isso no app.
- A depuração remota do Chrome (Windows): desmarque a opção na mesma página `chrome://inspect`.

### Checkpoints de código (Pi e OMP)

Requer **Git 2.32 ou superior**, para isolar a configuração global durante as operações.

Com a extensão do Hangar carregada, cada pedido em uma árvore Git recebe um checkpoint antes
da atuação do agente. No **OMP**, use `/hangar-rewind`; no **Pi**, use `/rewind`.
Escolha o checkpoint do ramo atual e um dos três modos:

- **Código e conversa:** repõe os arquivos e reposiciona a conversa.
- **Somente conversa:** mantém os arquivos como estão.
- **Somente código:** mantém a conversa como está.

Arquivos modificados ou apagados voltam ao estado capturado. **Arquivos criados depois são
preservados**, e o índice, a branch e os commits do seu repositório não são alterados.
As exclusões do Git são respeitadas; os objetos ficam em `<agentDir>/checkpoints`, onde
`agentDir` vem de `PI_CODING_AGENT_DIR` ou da pasta padrão do harness.

Retomar ou ramificar uma sessão preserva a referência aos objetos originais. Se eles não
estiverem disponíveis ou pertencerem a outro projeto, a restauração do código é recusada.
Mudança de sessão/estado durante a escolha exige uma nova seleção. Se os arquivos voltarem
mas a conversa falhar, o aviso informa a conclusão parcial. No OMP, uma captura que exceda
25 segundos interrompe o pedido, sem publicar um checkpoint tardio.

### Marketplaces e plugins no OMP

A importação de marketplaces do Claude usa o gerenciador nativo do OMP. É genérica: não
depende do nome do catálogo ou do plugin. Catálogos já registrados com a mesma origem não
são importados novamente; um nome ocupado por outra origem é preservado e informado como
conflito. Origens inválidas ou não representáveis são informadas, sem mudar configurações.

**Importar um marketplace não instala todos os seus plugins nem converte instalações Git
existentes.** Os plugins instalados por marketplace continuam sob responsabilidade do OMP.
Na opção nativa **Marketplace Auto-Update**, `notify` (padrão) verifica e avisa na abertura
da sessão; `auto` também instala as atualizações. A importação não altera essa preferência.

Para plugins Git diretos elegíveis, a integração compara origem e revisão, não apenas o
nome ou a versão textual. Arquivos/preferências alterados manualmente suspendem a gestão.
Plugins sem prova suficiente são diagnosticados, não instalados por suposição. A inspeção
`dry_run` não executa instaladores nem escreve no perfil pessoal.
Registro de propriedade inválido interrompe a passagem sem remover plugins. Se duas origens
disputarem o mesmo nome de pacote, nenhuma vence pela ordem do cadastro; a instalação
existente é preservada e o conflito é informado. Os diagnósticos não incluem linhas brutas
de arquivos de configuração ou credenciais.

**Execução periódica (opcional):** configure `CP_OMP_PLUGIN_SYNC_ENABLED=1` no ambiente do
backend. `CP_OMP_PLUGIN_SYNC_INTERVAL` define o intervalo em segundos (padrão **300**; deve
ser positivo e finito). Sem habilitação explícita, nenhuma passagem é iniciada. O controle
global de automações também precisa estar habilitado; a integração não o liga por conta própria.

A primeira passagem acontece na subida; as seguintes começam após o intervalo contado do
fim da anterior, sem sobreposição. A API permanece disponível durante o trabalho. No
encerramento, o backend sinaliza parada e aguarda a operação em andamento antes de sair.

Consulte **`GET /api/omp/plugin-sync`**, com a autenticação normal da API, para ver
`disabled` (desligado), `paused` (automações pausadas), `running` (executando), `updated`
(houve ações), `unchanged` (sem mudanças), `suspended` (conflito/alteração manual), `error`
(falha) ou `stopped` (encerrado). O relatório detalha cada catálogo/plugin; `updated` não
significa que candidatos sem prova foram instalados. Erros não encerram o ciclo periódico.

O diretório global de plugins não é derivado do diretório do agente. A integração respeita
`PI_CONFIG_DIR`, o perfil OMP selecionado e o layout XDG já existente. Um agente em diretório
personalizado não desloca sozinho os plugins. Caso a configuração passe a apontar para
outra raiz, um registro de propriedade antigo é preservado e diagnosticado, não migrado
automaticamente.

### Contexto CLAUDE.md no OMP

Com `CP_OMP_CLAUDE_CONTEXT_ENABLED=1`, a subida do backend configura somente o OMP:

- Usa o `CLAUDE.md` global existente por um link `APPEND_SYSTEM.md`, sem copiar seu conteúdo
  para o repositório e sem substituir um arquivo/link personalizado.
- Instala ou reutiliza a regra que exige ler o `CLAUDE.md` do projeto antes do trabalho.
- Acrescenta os dois identificadores de contexto AGENTS à lista de recursos desativados,
  preservando as outras entradas. Nenhum arquivo `AGENTS.md` é apagado.

Se o projeto não tiver `CLAUDE.md`, a regra exige informar a ausência, não fingir que o
arquivo foi carregado. Conflitos com contexto personalizado são informados, sem sobrescrita.
Uma regra desativada, restrita a agentes/condições ou bloqueada nas configurações pessoais
não é reativada por conta própria. Regras equivalentes `.md` e `.mdc` no nível direto são
reutilizadas; arquivos em subdiretórios não substituem uma regra que o OMP precisa descobrir.
Mudanças concorrentes nos arquivos ou no diretório de regras geram diagnóstico, sem gravar
em um destino externo.
A alteração usa o CLI nativo de configuração, que pode normalizar formatos legados sem
mudar a preferência efetiva. Reabra a sessão OMP para carregar a política recém-configurada.

### Git

O ícone de branch abre o **modal de git** da sessão — o mesmo nas duas views: no desktop ele é um
modal centrado, no celular uma folha que sobe. O cabeçalho diz de qual repositório é (nome da sessão
e branch atual), porque o modal também abre pela linha da lista, sem abrir o chat.

Três abas, com a contagem no rótulo:

- **Mudanças** — uma lista só dos arquivos alterados. Cada linha tem o checkbox (entra no commit), o
  caminho (abre o diff) e o **⟲** (descarta as mudanças daquele arquivo, com confirmação em dois
  passos). **todos**/**nenhum** marcam tudo ou nada; a sua escolha manual não é refeita pelo poll.
  Abaixo da lista, a caixa de commit: o select **mensagens recentes…** reaproveita as últimas 10
  mensagens daquela sessão, **reescrever o último commit (amend)** traz a mensagem preenchida (com
  amend o botão Commit & Push some — push de amend exigiria `--force`), e dá pra **commitar numa
  branch nova**, criada a partir da atual. Repo limpo diz que está limpo.
- **Histórico** — busca, lista de commits com grafo, mensagem completa do commit (assunto **e**
  corpo) e os arquivos dele. No desktop os painéis convivem empilhados; no celular é drill-down
  (lista → commit → diff) e o botão voltar sobe um nível. A busca filtra pelo texto da mensagem
  (`git log --grep`, ignora maiúsculas) e esconde o grafo enquanto está ativa — os commits do meio
  saem da lista e as linhas não teriam onde ligar.
- **Branches** — locais e remotas com a atual no topo, e o filtro por nome, que agora existe nas duas
  views e aparece sempre.

Cada aba lembra em que nível estava: trocar de aba e voltar não perde o lugar.

- **Ações por commit:** o botão **⋯** (na lista ou no painel de arquivos) abre o menu do commit:
  diff completo num único texto, copiar hash/mensagem/detalhes completos e criar branch naquele ponto.
- **Ações do repositório:** o **⋯** do cabeçalho traz status, log, fetch, pull, push, stash e pop.
- **Faixa do rodapé:** mostra o erro do git e a saída do último comando, visível de qualquer aba. Se
  um cherry-pick/revert der conflito, o aviso e o botão **abortar** ficam ali até você resolver —
  fechar e reabrir o modal não perde o estado, que é lido do próprio repositório.
- Sessão cujo diretório não é repositório git diz isso em uma frase, sem despejar a saída do git.

### Rodar uma sessão em outro modelo (Kimi, gateway próprio, …)

Dá para abrir uma sessão que roda em outro provedor de modelo sem criar perfil novo e sem
desconectar sua conta Anthropic. A sessão continua no **mesmo** `~/.claude`: skills, hooks,
`CLAUDE.md`, plugins, statusline e histórico, tudo igual — só muda um punhado de variáveis de
ambiente no processo daquela sessão.

**Configurar:** menu da conta → **Configurações** → **Contas e provedores** → **+ Nova conta**. Preencha o
endereço e a chave e toque em **Testar e listar modelos**: os ids e a janela de contexto vêm do seu
provedor, com a sua chave — nada de tabela chumbada que envelhece. O mesmo botão serve de checagem
de conectividade/chave: chave errada volta com a mensagem do próprio provedor, não um "não
respondeu" genérico. Subagentes, janela de contexto e as opções avançadas ficam em **Modelo e
opções**, dentro do card da chave, depois de criada.

- O endereço vai **sem o `/v1`** no fim (o Claude Code monta o caminho).
- **Kimi Code** é `https://api.kimi.com/coding` — e **não** é a mesma coisa que a plataforma aberta
  da Moonshot: chave de uma dá `Invalid Authentication` na outra. Os ids de modelo também são
  próprios da Kimi Code (`k3`, `k3-256k`, `kimi-for-coding`, `kimi-for-coding-highspeed`) — não
  `kimi-k3`.
- **Modelo dos subagentes** é opcional: em branco, subagentes rodam no mesmo modelo principal. Como
  eles fazem muita busca mecânica, apontar um modelo mais barato aqui é economia real sem tocar o
  modelo da sessão.
- A janela de contexto depende da sua **faixa de assinatura**: o mesmo `k3` já reportou 262144 num
  plano Moderato onde a documentação da Kimi fala em "até 1M". É por isso que o valor vem do
  provedor a cada teste, e não de uma tabela na documentação. **Depois de cadastrar um motor novo,
  confira a janela real com `/context` na sessão** — errar essa variável custa capacidade de
  contexto em silêncio (ver adiante).

**Abrir pelo celular:** na criação de sessão, escolha o motor no seletor **Motor**. Sessão de motor
aparece na lista com o chip `⚙ <nome>`. **Retomar uma conversa do Arquivo também oferece o
seletor de motor** — o app não tem como saber qual motor gerou aquele transcript originalmente (o
processo que rodava morreu, e o transcript grava o nome do modelo, não qual motor serviu ele), então
a escolha é sempre sua, de novo, a cada resume.

**Abrir pelo terminal:**

```bash
claude-engine            # lista os motores configurados
claude-engine kimi       # abre uma sessão no motor "kimi"
claude                   # continua na sua conta Anthropic, como sempre
```

(`hangar-engine --env` existe, mas é só diagnóstico interno — ele imprime a chave em texto puro no
stdout. Use `claude-engine`.)

**O que muda numa sessão de motor:**

- O cabeçalho mostra `<modelo> · API Usage Billing`: o consumo vai para a conta do provedor, não
  para a sua assinatura Anthropic.
- **O valor em `💵` não aparece**, de propósito: o preço que o Claude Code calcula é tabela Anthropic
  e não corresponde ao seu provedor (a statusline também para de gravar o sidecar de custo). Veja o
  consumo no painel dele. As barras `⚡5h`/`📅7d` também somem — são um dado que só a Anthropic manda.
  O esforço (`(high✦)` etc.) continua aparecendo normalmente: não é fingido, e em provedores como o
  Kimi o "pensando" por trás dele é real — só que alguns gateways ignoram o esforço pedido no request
  e escolhem pelo sufixo do id do modelo, então nem todo provedor obedece o que você pede ali.
- Connectors MCP vindos do claude.ai ficam desativados (o Claude Code avisa). MCP local funciona.
- Todo o seu harness vai em cada turno (num teste real, 81k tokens de input num prompt de uma linha).
  Em provedor cobrado por token, isso pesa por turno.
- Cuidado com `/model` + Enter: numa sessão de motor isso **não muda nada visível** e troca o tier
  default das suas sessões da conta Anthropic. Aperte `s` no seletor para valer só na sessão atual.
- Um hook ou skill que rode `claude` dentro de uma sessão de motor herda o motor, e é cobrado nele.
- Editar um motor não afeta sessões já abertas: elas seguem no valor antigo até serem retomadas.

**Gateway só-OpenAI** (OpenAI ou Gemini direto): rode um proxy tradutor (LiteLLM ou
`anthropic-proxy`) em `127.0.0.1` e cadastre o motor apontando para o proxy. OmniRoute e Kimi Code
**não** precisam disso — falam a Messages API nativamente.

### Bancada de agentes (`hangar-bench`)

A bancada compara agentes no mesmo trabalho: roda cada **competidor** (harness, conta ou motor, modelo e
esforço, salvos com um nome) em cada **caso** de uma **suíte**, dá a nota pelos testes escondidos do caso e
mostra o placar. A tela fica em Configurações › Bancada de agentes, no desktop nativo (montar, acompanhar e ver o
resultado) e no celular (acompanhar, parar e ver o resultado); ela só aparece no servidor que já usou a bancada. Tudo
também sai pelo comando `hangar-bench` (o mesmo que `hangar-server bench`), instalado em `~/.local/bin` junto com o
`hangar-send`. `hangar-bench --help` lista os subcomandos. Só você começa uma comparação: de dentro de uma sessão de
agente, `hangar-bench run` e `gen interface` são recusados, e o `new_session` e o `hangar-send` também recusam sessão da bancada.

Na tela, competidor é **agente**, caso é **tarefa**, suíte é **conjunto de tarefas** e rodada é **comparação**. O agente
que não consegue iniciar fica pausado, com o motivo: **Tentar de novo** ou **Seguir sem ele**. Os outros continuam, e a
pausa não conta como nota zero.

- **Suíte**: uma pasta versionada fora do Hangar, em geral um repositório privado, com um caso por pasta
  (enunciado, commit de partida, testes escondidos e o comando de nota). O formato está em
  [`docs/bench/formato.md`](bench/formato.md); `hangar-bench case check <suíte>/cases/<id>` confere um caso.
- **Competidores**: `~/.hangar/bench/competitors.toml` (outro arquivo com `--competitors-file`).
- **Rodadas**: `~/.hangar/bench/runs/<run_id>/`, com o `run.json`, os eventos e uma pasta por execução
  (enunciado, resposta, diff, JUnit e o `record.json` com nota, tempo, tokens e custo). As cópias do
  repositório ficam fora da pasta do usuário, em `/var/tmp/hangar-bench-<uid>/` (no Windows,
  `~/.hangar/bench/work/`), e são apagadas depois da nota (salvo `--keep-copies`); `HANGAR_BENCH_WORK=<pasta>`
  troca essa raiz.

```bash
hangar-bench estimate --suite ~/suites/app --competitors cc-opus,codex          # custo previsto, sem rodar
hangar-bench run --suite ~/suites/app --competitors cc-opus,codex \
  --repo app=$HOME/Projetos/app --cases CASE-1,CASE-2 --max-usd 5
hangar-bench run --suite ~/suites/app --competitors cc-opus --repo app=$HOME/Projetos/app \
  --repeat 3                                                                    # 3 vezes cada caso: variação de referência
hangar-bench run --suite ~/suites/app --competitors cc-opus,codex --repo app=$HOME/Projetos/app \
  --category front --env user_no_memory                                         # só os casos de front, sem memória
hangar-bench run --resume <run_id> --repo app=$HOME/Projetos/app             # termina o que faltou
hangar-bench report <run_id>                                                  # placar (--json para máquina)
```

Cada execução abre uma sessão sem terminal no servidor desta máquina, numa cópia própria do repositório no
commit de partida; o clone passado em `--repo` só é lido. A sessão da bancada não continua sozinha nem
troca de conta no limite: para e o registro diz `account_limit`.

**Ambiente** (`--env`): `clean` (padrão) roda só o harness, o modelo e as instruções do repositório, sem
plugins, skills, hooks e memórias do usuário; `user` roda com o seu ambiente. O Codex não deixa desligar
tudo (as instruções globais e o `config.toml` da conta continuam valendo, e os hooks do projeto saem junto
com os seus): a execução fica marcada `clean_partial`, com o que ficou ligado, e o placar mostra a marca
junto do competidor. `user_no_memory` é o seu ambiente sem a memória de conversas antigas: a memória
automática do Claude e do Codex e a memória privada do Hangar ficam desligadas nessas sessões, para comparar
agentes no seu ambiente sem que notas de conversas anteriores ajudem. O Antigravity só roda em `--env user`:
o `agy` não desliga skills, MCP, hooks nem memória do `~/.gemini`, e `clean` e `user_no_memory` são recusados.

**Categoria** (`--category back|front`): cada caso pode dizer no `case.toml` se exercita o back ou o front
(`category`); `run` e `estimate` com `--category` rodam só os dessa categoria (com `--cases`, os que estão
nos dois). O `--resume` segue a lista de casos gravada na rodada. O placar mostra a categoria de cada caso.

**Cota de 7 dias**: no começo e no fim da rodada a bancada lê a cota das contas (a mesma lista que as telas
usam para sugerir conta) e grava no `run.json`. O placar mostra, por conta usada, o uso de 7 dias no começo e no
fim; leitura que falha não para a rodada e aparece no placar com o motivo. Na retomada, a leitura do fim é
refeita e a do começo fica.

### Ouvir em voz alta (TTS)

Qualquer resposta do assistente — ou só um trecho selecionado — pode ser ouvida em voz alta, útil
pra acompanhar um plano longo sem ficar rolando a tela.

**Ligar:** menu da conta → **Configurações** → **Voz** → **Ler em voz alta** → **ElevenLabs: vozes
e ajustes** → cole a **Chave da ElevenLabs**. Sem chave, o `🔊` fica sem efeito (o servidor recusa
com uma mensagem explicando que falta configurar). Na mesma tela: **Voz** (carrega as vozes da sua conta e deixa escolher
uma, ou "Padrão do servidor"), **confirmar leitura acima de** (quantos caracteres pedem confirmação
antes de gerar o áudio — custo de verdade, cobrado na sua conta ElevenLabs) e o **consumo do mês**.

**Usar:**

- **Mensagem inteira** — toque no `🔊` no rodapé da bolha do assistente, ao lado de copiar e
  encaminhar.
- **Um trecho** — selecione texto dentro de uma bolha: nasce um botão `🔊 Ouvir · N car.` (pill perto
  da seleção no desktop, barra rente ao campo de mensagem no celular). Tocar nele lê só o que foi selecionado.

Seleção grande (acima do limite configurado) pede confirmação antes de gastar; acima do teto duro do
modelo, é recusada mesmo confirmando. O áudio já gerado fica em cache (mesmo texto + mesma voz nunca
paga duas vezes) e uma barra de player aparece com posição e velocidade.

**Motor local (opcional):** em vez da ElevenLabs, aponte **Comando de voz local** (mesma tela, em
**Leitor de voz instalado**) para um programa que recebe o texto no stdin e devolve áudio (mp3 ou wav) no stdout — Kokoro,
piper, ou o que você tiver instalado na máquina do servidor. Com a chave da ElevenLabs vazia e o
comando configurado, a leitura usa o motor local automaticamente.

### Player do PC

O app de desktop nativo mostra e comanda o que toca no computador onde roda o servidor do Hangar,
pelo controle de mídia do sistema (MPRIS no Linux, SMTC no Windows). Vale para qualquer app que
apareça ali (Spotify, VLC, o navegador), sem login. Vem desligado: ligue em **Configurações → Aparência →
Player do PC**, escolhendo Cartão ou Faixa.

- **Onde fica:** um cartão no rodapé da barra lateral, com capa, título, artista, posição, anterior,
  tocar ou pausar, próxima e volume. Com a barra recolhida ou no layout de abas, o botão de nota
  musical abre o mesmo cartão.
- **Mais de um app:** com dois ou mais tocando ou pausados, o cartão mostra um seletor com o nome do
  app e o título da faixa. A escolha vale até outro app começar a tocar.
- **Agentes e voz:** os agentes e a voz ao vivo comandam pela ferramenta `music` do MCP do Hangar
  ("pausa a música", "pula essa").
- **Encolher ou desligar:** a seta do cartão o encolhe para uma faixa (capa, nome, tocar ou pausar e
  próxima), e a seta da faixa abre o cartão de novo. O **X** desliga o player. As três opções (Cartão, Faixa
  e Desligado) ficam em **Configurações → Aparência → Player do PC**. Desligado, o servidor para de acompanhar o
  que toca; agentes e voz ainda comandam, com uma leitura só na hora do pedido.

**Limites:**

- Sem busca, fila nem playlists: o controle de mídia só expõe o que está tocando.
- Seek e volume dependem do app: o botão some ou fica apagado quando o app não aceita.
- No Windows não há volume por app, e o recurso ainda não foi provado numa máquina real. No macOS o
  player não aparece.
- Só o servidor desta máquina e só no app de desktop nativo (a web e o app do celular não têm).

## 5. Sessões-irmãs, pareamento e orquestração (hangar-send)

**Histórico de orquestrações:** no app nativo, abra o relógio da barra superior. As execuções continuam disponíveis depois que a sessão sai da lista, com nome
do plano, projeto, duração e tarefas. O detalhe reaproveita o painel da execução e indica quando
o consumo é parcial. O resumo de uso da tela inicial é uma visão separada, por período e modelo.

As sessões conversam entre si pelo backend via `scripts/hangar-send`, qualquer que seja o agente
(Claude, Codex, Pi, omp, Kimi). Sessão de outra máquina cadastrada é `servidor::sessao`:

```bash
hangar-send --list                    # sessões vivas (nome, estado, harness, cwd), locais e remotas
hangar-send api-fix "mensagem"        # manda prompt pra outra sessão (fila se ocupada)
hangar-send casa::api-fix "mensagem"  # idem, numa sessão de outro servidor
hangar-send --pair api-fix "tarefa"   # pareia ESTA sessão com outra num grupo de trabalho
hangar-send --pair casa::api "tarefa" # idem com sessão de outra máquina: o grupo junta as duas
hangar-send --group "terminei"        # aviso de marco pro grupo todo, em todas as máquinas dele
hangar-send --contrato                # lê o contrato do grupo (de qualquer máquina do grupo)
hangar-send --contrato --gravar c.md --mtime <valor>  # grava; o mtime vem da leitura
hangar-send --close api-fix           # fecha OUTRA sessão desta máquina
hangar-send --close lab::api-fix      # fecha sessão de outra máquina do peers.json
hangar-send --aceitar-par <link>      # pareia com a sessão de outra pessoa (link …ts.net:8443/par/…)
hangar-send --new front ~/repo/front  # cria sessão nova gerenciada pelo app (visível na UI)
hangar-send --new front ~/repo/front --headless  # Claude sem terminal
hangar-send --new front ~/repo/front --terminal  # força terminal, sem alterar o padrão
hangar-send --new api ~/repo/api --provider codex --headless  # Codex sem terminal
hangar-send --new rev ~/repo --model <id> --effort high --permissao <modo>  # nasce já configurada
hangar-send --new rev ~/repo --conta <nome>   # outra conta (--conta auto: a de mais folga)
hangar-send --new rev ~/repo --engine kimi    # num motor de ~/.claude/engines.json
hangar-send --new rev ~/repo --jev            # liga o Jev (hangar-preview objetivo) na sessão
```

A sessão criada herda desta o que você omitir (conta, modo de permissão, com/sem terminal).
Referência completa e sempre atual: `hangar-send --help`.

**Instalar** (uma vez por máquina; o passo 6/7 do `install.sh` também oferece):

```bash
./scripts/install-hangar-send.sh
```

O installer symlinka o `hangar-send` em `~/.local/bin`, adiciona o bloco "Sessões-irmãs"
no `~/.claude/CLAUDE.md` global (toda sessão Claude nova passa a conhecer a ferramenta),
symlinka as skills do repo (`skills/*`) em `~/.claude/skills/` e registra o MCP `hangar`.

**MCP `hangar`:** o mesmo `hangar-send` e o `hangar-preview` como ferramentas tipadas, sem shell.
O instalador o registra no Claude Code (`~/.claude.json` de cada conta) e no Codex (`config.toml`
de cada `CODEX_HOME`); o token não entra no ambiente da sessão. Ferramentas: `who_am_i`,
`sessions`, `send`, `group`, `pair`, `unpair`, `contract`, `new_session`, `close_session`, `browser_open`,
`browser`, `browser_batch` e `html_render` (mostra uma página HTML dentro da conversa). O que não
tem ferramenta (`--aceitar-par`, `hangar-preview objetivo`…) continua no CLI. Sessão aberta
antes do registro, Pi, omp e Kimi usam só o CLI.

**Pareamento:** `--pair` registra um grupo no app (badge 🤝 na lista, PairSheet com a
conversa do par + contrato compartilhado em markdown) e injeta o protocolo de
colaboração em cada membro — cada sessão mexe só no próprio repo, recados 1:1 por
iniciativa própria dentro da tarefa, push/merge continuam com o usuário. Pareando
N sessões uma a uma os grupos se fundem num só.

**Grupo entre máquinas:** parear com `servidor::sessao` (máquinas do `backend/peers.json`, com
`CP_SERVER_ID` em cada uma) junta sessões de várias máquinas num grupo só. A máquina onde o grupo
nasceu é a **dona**: guarda a lista de membros e o contrato. Avisos de grupo chegam a todas as
máquinas; quem está em outra máquina aparece como `servidor::sessao` e lê ou grava o contrato
pela dona (`hangar-send --contrato` ou a ferramenta `contract`). Máquina desligada recebe a saída
e a troca de nome de membros quando volta; o aviso de grupo não espera e a resposta diz quem
ficou sem ele. A sessão de outra pessoa pareada com uma das suas máquinas entra no grupo, mas só
alcança as sessões daquela máquina. Um par antigo entre duas máquinas vira grupo sozinho quando
as duas estão atualizadas.

**Skill `orquestrar`:** conduz um trabalho, em um ou vários repositórios, com revisão
independente. Só roda quando você pede ("orquestra", "monta o time"). Junto com você, o
**planejador** escreve o plano e escolhe a rota: **`audit`** (quem planejou escreve e uma revisão
de contexto limpo confere o diff inteiro) ou **`full`** (um **árbitro** abre o time; para cada Task
um **executor** escreve e um **revisor** independente aprova antes da próxima, e uma revisão final
confere a branch). Cada papel é uma sessão própria, até em modelos diferentes; push continua
dependendo de você. A **`orquestrar-auto`** (só pelo nome) é a mesma esteira com um orquestrador
sem modelo soltando as Tasks e abrindo executor e revisor; o árbitro só acorda para decidir.

**Bandeja no desktop:** a do próprio app nativo ([App de desktop](#app-de-desktop-nativo)).

## 6. Várias máquinas

**A mesma lista em outro aparelho.** Entre com a conta do Hangar Connect: os computadores dela aparecem sozinhos, e o que está
desligado entra quando ligar ([Conectar o celular](#3-conectar-o-celular)). **Tirar deste app** tira um deles só daquele aparelho. Sem o Connect, cada aparelho guarda a própria lista.

A tela **Sincronização** saiu dos apps. No celular, conta criada nela continua entrando em **Outras formas de entrar ›
Endereço e token › Entrar com usuário e senha**, com o endereço `https` da máquina. Para desligar esse acesso, rode na
própria máquina, com o token dela. Se ela escuta só num IP da rede, ponha esse IP no lugar de `127.0.0.1`. De outro aparelho, só
pelo endereço `https` dela, porque em `http` o token passa aberto pela rede:

```bash
curl -X POST -H "Authorization: Bearer <token>" http://127.0.0.1:8765/api/sync/setup/disable
```

### Máquina principal: a mesma configuração em todas

Com duas ou mais máquinas no app, o Hangar pergunta, ao abrir, qual delas é a **principal**. Dali em diante, o que você
mudar na principal chega às outras sozinho. Ajustes, chaves e regras podem ser mudados em qualquer uma.

| Vai de qualquer máquina para todas | Vai da principal para as outras | Fica em cada máquina |
|---|---|---|
| Ajustes do Hangar (voz, ditado, atalhos, avisos, padrões das sessões novas) | Skills, agentes, comandos e estilos | Login das contas |
| Chaves de API e provedores | Hooks e plugins | Serviço instalado na própria máquina ou na rede de casa |
| Regras pessoais (`CLAUDE.md`, `AGENTS.md`, `rules` e os `.md` de `docs`, na pasta `~/.claude`) | Servidores MCP e variáveis de ambiente | Pastas, editor e comandos escolhidos nela |
| | Preferências do Claude Code e do Codex | `CLAUDE.local.md` |

As contas do Claude, a aparência e o login do Git só vão quando você os [envia](#enviar-o-que-falta-numa-máquina).

**Escolher.** Toque na máquina que será a principal. As outras aparecem marcadas: desmarque a que deve ficar separada e toque
em **Ligar**. Máquina desligada recebe quando ligar. Na primeira vez, onde houver diferença vale o que está na principal, e o
Hangar guarda uma cópia do que foi trocado.

**Trocar a principal.** Em **Configurações → Máquinas**, abra a máquina e use **Tornar principal**.

**Deixar uma separada.** Em **Configurações → Máquinas**, abra a máquina e desligue **Receber ajustes da principal**. Ela não
recebe nem manda nada. Ligando de novo, vale o que está na principal.

**Skills, plugins e o resto da coluna do meio** saem sozinhos da principal: o que você cria ou edita nela chega às outras em
alguns minutos, e cada máquina guarda uma cópia da versão que saiu em `~/.hangar/config-sync/backups/`. O Hangar só pergunta quando
a outra máquina também mudou a mesma coisa, quando algo nasceu fora da principal, quando algo foi apagado ou quando não deu para
gravar em alguma.

**Decidir o que é diferente.** Depois de ligar as máquinas, se elas não forem iguais, o Hangar mostra um cartão para cada tipo de coisa e pergunta o que fazer. Nada é copiado antes de você confirmar:

- **O que a principal não tem:** **Deixar só lá** (já vem marcado), **Trazer para todas** ou **Apagar de lá**.
- **O que só a principal tem:** **Mandar para as outras** (já vem marcado) ou **Não mandar**. O que foi apagado em outra máquina
  já vem em **Não mandar**.
- **O que existe em mais de uma e não é igual:** usar a da principal (já vem marcado), **Usar a de lá** ou **Cada uma com a sua**.

**Ver quais** abre a lista, com o que cada coisa faz, e ali dá para escolher item por item. Em seguida, **Vai acontecer isto** resume
tudo antes de fazer. Máquina desligada recebe quando ligar.

**Desfazer.** No fim, e depois em **Configurações → Máquinas**, **Desfazer** devolve todas as máquinas ao que eram antes daquela
mudança, também a que estiver desligada, quando ligar. O que você tiver mudado depois não é tocado, e aparece na lista do que não
voltou. Um plugin apagado é instalado de novo, e pode vir em versão mais nova. O Hangar guarda as cinco últimas mudanças por sete
dias. Se uma máquina ficar desligada enquanto você desfaz mais de 50 mudanças, ela não desfaz as mais antigas. Só funciona com todas
as máquinas atualizadas.

**Decidir depois** fecha a tela sem mudar nada. O aviso **Falta decidir** continua em Configurações, e **Ver e decidir**, em
**Máquinas**, abre de novo. O que você mandou deixar como está nunca é trocado sozinho, e só volta a
aparecer se mudar.

Se não der certo em alguma máquina, o motivo aparece ali e nada é tentado de novo até você tocar.

**Quando o mesmo ajuste, chave ou regra muda em duas máquinas ao mesmo tempo**, vale a versão da principal. Um aviso em **Máquinas** diz o que foi
trocado e em que pasta ficou a outra versão. Copie de lá o que quiser de volta e toque em **Entendi**.

**Apagar.** Apagar em uma máquina não apaga nas outras: a diferença volta a aparecer para você decidir. **Apagar de lá** tira das
outras máquinas o que a principal não tem, também das contas que copiam a configuração dela, e cada máquina guarda uma cópia do que
tirou. O plugin é desinstalado e os dados dele ficam. O que não dá para apagar por aqui fica só lá, e o cartão diz quantos são.

Se uma skill, agente, hook, plugin, MCP ou ajuste do Claude que você mandou apagar voltar igual, por exemplo porque um script o copia a cada sessão, o
Hangar apaga de novo sozinho. Um aviso em **Máquinas**, no máximo um por dia, conta que ele voltou e, quando dá para descobrir, quem o
traz. Para voltar a usar, coloque-o na máquina principal.

**Se uma máquina não fica em dia**, abra-a em **Configurações → Máquinas**: o motivo aparece ali. Os mais comuns são a principal
desligada, a máquina sem ligação com a principal (**Falta ligar**) e um Hangar antigo, que precisa ser atualizado.

### Enviar o que falta numa máquina

Em **Configurações → Servidores**, a lista diz em qual máquina **falta enviar** alguma coisa. Toque nela:

1. O Hangar compara com a principal e mostra, por tipo, só o que falta: skills, plugins, hooks, MCPs, variáveis, chaves, contas do
   Claude e aparência. Toque no texto de um tipo para ver cada item e o que ele faz, e desmarque o que não quer enviar. O que foi
   apagado naquela máquina e a aparência vêm desmarcados.
2. **Enviar para…** mostra o que vai mudar e pede confirmação. Dá para sair da tela, o envio continua.
3. Cada tipo mostra se entrou. O que não entrou diz o motivo, e **Tentar de novo** repete só ele.
4. Não quer enviar e não quer mais ver o aviso, ou prefere a versão daquela máquina? Toque em **Deixar algo como está ou usar o que
   esta máquina tem**. O que ficou como estava volta a aparecer em **Rever**, na mesma tela.

**Login do Git.** Plugin de repositório privado só instala onde o Git tem login no site dele. A linha **Login do Git** vem desligada.
Ligue-a, ou toque em **Enviar o login e tentar de novo** quando o plugin falhar por isso: a máquina passa a baixar e enviar código
naquele site com o seu usuário. O login vai direto da principal para ela, sem passar pelo app. Ela o guarda onde o Git dela já guarda
logins. Se o Git dela não guarda nenhum, ou guarda só por alguns minutos (`cache`), o login daquele site fica no arquivo
`~/.git-credentials`, em texto puro, que só o seu usuário lê. Só vale para site https; o que aceita
apenas chave SSH precisa da chave cadastrada lá, e login que vence logo pede um token de acesso do site.

**Contas do Claude** chegam com o mesmo nome, o apelido e as chaves do `settings.json` que só elas têm, sem o login: entre em cada uma
em Configurações → Contas e provedores. Conta que já existe lá continua logada. **Aparência** leva tema, cores, fundo, fontes e o jeito
da conversa do app de computador; os tamanhos de painel, o idioma, a moeda e a bandeja ficam em cada máquina.

O que só aquela máquina tem espera em **Falta decidir**. **Desfazer**, em Servidores, devolve o que foi enviado, menos as contas, a
aparência e o login. Antes de trocar qualquer coisa, a máquina guarda uma cópia em `~/.hangar/config-sync/backups/<data-hora>/`.

Os caminhos são resolvidos no destino (inclusive Windows), e o programa de um hook que não existe
lá (o `node` de outra versão, por exemplo) é trocado pelo que o destino tem no PATH. Não vão:
credenciais (`.credentials.json`, `auth.json`), o login do `.claude.json` (nem o das contas), do
`settings.json` de cada conta as credenciais (`env`, `apiKeyHelper`), hooks, plugins e permissões,
o `CLAUDE.local.md`, os hooks e skills do próprio Hangar e o MCP `hangar` de cada máquina. As pastas `.venv`,
`node_modules` e `.git` de uma skill ficam de fora e, no destino, as que já existiam continuam.
Máquina com Hangar anterior a esta tela pede para ser atualizada.

## 7. Problemas comuns

### Onde ficam os logs

- **Windows:** `%LOCALAPPDATA%\hangar\logs\`.
- **Linux/macOS:** `~/.hangar/logs/`.

O botão **Baixar diagnóstico** exporta o diário de `diario/`, com etapas de login, contas,
conexões, sessões e falhas internas. Os sete dias mais recentes ajudam a ligar o que aconteceu
na tela ao motivo registrado pelo servidor. Diários do local antigo continuam no download.

`privado/` contém os logs técnicos completos, incluindo `backend.log` e os logs da instalação
e dos hooks. Esses arquivos podem conter dados sensíveis e não entram no download do diário.
O log do backend conserva até três arquivos anteriores por rotação. No Windows, atualizar
o instalador ajusta também os logs dos lançadores e da vigia para essa pasta.

| Sintoma | Causa / fix |
|---|---|
| Recusa subir ("Refusing to start") | token ainda é `change-me` + bind não-loopback. Gere `CP_AUTH_TOKEN`. |
| 401 / "lost input" no celular | token velho/rotacionado. Re-pareie (QR) ou limpe credenciais e logue de novo. |
| App "congelou" no último estado | conexão SSE morreu calada (mobile/background). O watchdog reconecta; senão feche e abra o app. |
| Backend reiniciar | `systemctl --user restart hangar-backend.service` (no Windows, a tarefa `hangar-backend`). |
| Pane de sessão de motor morre na hora, sem chat nenhum | `hangar-engine` não está no PATH do **servidor tmux** (a sessão nasce via `hangar-engine --exec`). Garanta que o PATH usado pelo tmux enxerga `hangar-engine` (mesmo instalado pelo `install-claude-wrapper.sh`). |
| Contas e provedores avisa que não conseguiu ler o `engines.json` | `~/.claude/engines.json` foi editado à mão e ficou com JSON inválido — corrija-o (ou restaure um backup) antes de adicionar um motor novo; o app se recusa a gravar por cima de um arquivo que não conseguiu ler, pra não apagar os motores que já estavam lá. |

## 8. Segurança (resumo)

- Bind só na LAN/VPN, **nunca** interface pública; **nunca** port-forward no roteador nem túnel
  público para a 8765.
- Só a porta do convidado (8766, via Funnel em 8443) vai à internet, enquanto houver convite ou par
  externo ativo; ela recusa o token do dono.
- O token é a senha — trate como senha de shell. TLS na frente (Caddy/Tailscale) antes de uso real.
- Fora de casa = VPN de volta pra LAN (Tailscale/WireGuard).
