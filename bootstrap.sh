#!/usr/bin/env bash
# hangar — instalar numa linha só, no Linux/macOS.
#
#   curl -fsSL https://raw.githubusercontent.com/jeffer1312/hangar/main/bootstrap.sh | bash
#
# Por padrão instala o PACOTE pronto do canal `latest`, sem git: baixa o `hangar-server` da release
# `server-<canal>`, confere o sha256 pelo `server-latest.json` dela, roda o `install-package` dele
# (que põe o pacote em ~/.hangar/current) e depois o install.sh que vem dentro do pacote.
#
#   --beta   canal de teste (`server-beta`/`package-beta`; no --dev, a branch beta)
#   --dev    instala pelo git como sempre foi (clona e roda o install.sh do checkout); a máquina fica
#            em modo desenvolvedor quando a migração para o pacote chegar
#
# Sistema sem pacote publicado (macOS, hoje) segue pelo git, com o motivo na tela.
#
# Com argumentos: sob `curl | bash` eles vão DEPOIS de `-s --`, senão quem os come é o próprio
# bash, não este script.
#
#   curl -fsSL .../bootstrap.sh | bash -s -- --beta
#   curl -fsSL .../bootstrap.sh | bash -s -- --dev ~/apps/hangar --no-wrapper
#
# Uma pasta como PRIMEIRO argumento (que não comece com '-') é o destino do checkout e vale o git,
# como `--dev` (default do checkout: $HOME/hangar). Tudo o que sobra, menos --dev e --beta, vai
# inteiro pro install.sh.
#
# O assistente do app nativo roda este arquivo com a pasta do Hangar que encontrou (quando há uma)
# e --app; aí as falhas daqui também saem marcadas (##HANGAR-ERRO##, ##HANGAR-FIM##) e o install.sh
# nunca recebe o terminal.
#
# Instale num disco LOCAL. Numa pasta compartilhada por rede (Samba/NFS montado de outra
# máquina) o `backend/.env` e os binários são da máquina de origem: instalar de uma segunda
# quebra a instalação da primeira.
set -euo pipefail

REPO_URL="https://github.com/jeffer1312/hangar.git"
# HANGAR_RELEASE_BASE só existe para o teste servir releases falsas.
RELEASES=${HANGAR_RELEASE_BASE:-https://github.com/jeffer1312/hangar/releases/download}
# Endereço https só baixa por https, nem por redirecionamento; o teste serve as releases por file://.
PROTO=''; case $RELEASES in https://*) PROTO='--proto =https' ;; esac
RAMO="main"
CANAL=latest
APP=0; DEV=0; CHECK=0
ARGS=()
for a in "$@"; do
  case $a in
    --dev)  DEV=1 ;;
    --beta) CANAL=beta; RAMO=beta ;;
    *)      ARGS+=("$a") ;;
  esac
  case $a in --app) APP=1 ;; --check) CHECK=1 ;; esac
done
# O `+` protege o array vazio do `set -u` no bash 3 do macOS.
set -- ${ARGS[@]+"${ARGS[@]}"}
# Senha do celular e auxiliar de administrador do app: só o install.sh as recebe, não o git.
APP_TOKEN=${HANGAR_TOKEN-}; APP_ASKPASS=${HANGAR_ASKPASS-}; APP_ASKPASS_CODE=${HANGAR_ASKPASS_CODE-}
unset HANGAR_TOKEN HANGAR_ASKPASS HANGAR_ASKPASS_CODE
# Só esta execução diz ao install.sh que acabou de criar a instalação: herdada, marcaria passos pendentes.
unset HANGAR_FRESH_PACKAGE

say()  { printf '\n\033[1m%s\033[0m\n' "$*"; }
ok()   { printf '  \033[32mok\033[0m  %s\n' "$*"; }
nota() { printf '      \033[2m%s\033[0m\n' "$*"; }
FAIL_SHOWN=0
# O código vem logo antes da falha, também no terminal: o app troca o texto pela frase e pelo botão.
# Sem código sai `inesperado`: sem código a tela não tem frase nem botão.
fail_with() { # fail_with <código ou vazio> <mensagem>
  echo "##HANGAR-ERRO## ${1:-inesperado}"
  shift
  printf '  \033[31mX\033[0m   %s\n' "$*" >&2
  # A frase vai para a tela do assistente e do Atualizar, que só leem as marcas.
  echo "##HANGAR-FALHA## $*"
  FAIL_SHOWN=1
  # No --app a última linha diz ao assistente que parou aqui, antes do install.sh.
  [ "$APP" = 1 ] && echo "##HANGAR-FIM## falhou"
  exit 1
}
fail() { fail_with "" "$@"; }
# Vazio quando a internet responde: aí a falha é de outra coisa.
net_code() {
  command -v curl >/dev/null || return 0
  curl --proto '=https' -fsS --max-time 10 -o /dev/null https://github.com 2>/dev/null || echo sem-internet
}

DEST="$HOME/hangar"
PASTA=0
case "${1-}" in
  ''|-*) ;;               # sem argumento, ou o primeiro já é flag do install.sh
  *)     DEST=$1; PASTA=1; shift ;;
esac
PACOTE="$HOME/.hangar/current"
FRESH_MARK="$HOME/.hangar/fresh-package"

# Roda o install.sh de <pasta> com as opções do usuário; não volta.
roda_instalador() {
  local dir=$1; shift
  say "Instalando: $dir/install.sh $*"
  cd "$dir"
  [ -n "$APP_TOKEN" ] && export HANGAR_TOKEN=$APP_TOKEN
  [ -n "$APP_ASKPASS" ] && export HANGAR_ASKPASS=$APP_ASKPASS
  [ -n "$APP_ASKPASS_CODE" ] && export HANGAR_ASKPASS_CODE=$APP_ASKPASS_CODE
  # Sob `curl | bash` o stdin DESTE script é o cano do curl, e o install.sh herdaria isso: os
  # `read` dele leriam EOF na hora. Aqui entregamos o terminal de verdade. (O install.sh também
  # se defende sozinho — isto é o cinto além do suspensório.) Sem terminal, ele cai no default
  # seguro por conta própria. No --app nunca: quem responde é o assistente.
  if [ "$APP" = 0 ] && { : </dev/tty; } 2>/dev/null; then
    exec ./install.sh "$@" </dev/tty
  else
    exec ./install.sh "$@"
  fi
}

# O instalador do pacote; com o marcador presente, a instalação ainda não marcou os passos de atualização
# (a conferência nunca marca, e uma instalação pode ter parado antes). Não volta.
roda_instalador_do_pacote() {
  [ ! -e "$FRESH_MARK" ] || export HANGAR_FRESH_PACKAGE=1
  roda_instalador "$PACOTE" "$@"
}

# Mesma detecção do `detecta_pkg` do install.sh, e duplicada de propósito: aqui o repositório
# ainda NÃO existe, então não há de onde importá-la. Vazio = gerenciador não reconhecido.
sugere_git() {
  for p in pacman apt-get dnf zypper apk brew; do
    command -v "$p" >/dev/null || continue
    case "$p" in
      pacman)  echo "sudo pacman -S --needed git" ;;
      apt-get) echo "sudo apt-get install -y git" ;;
      dnf)     echo "sudo dnf install -y git" ;;
      zypper)  echo "sudo zypper install -y git" ;;
      apk)     echo "sudo apk add git" ;;
      brew)    echo "brew install git" ;;   # brew nunca com sudo, de propósito
    esac
    return
  done
}

# 0 = o remoto desta pasta é o hangar. Checar o REMOTO, não só a existência da pasta:
# "tem um .git aqui" não quer dizer que é este projeto, e dar pull no repo errado é pior que
# parar.
mesma_origem() {
  local url
  url=$(git -C "$1" remote get-url origin 2>/dev/null) || return 1
  url=${url%/}; url=${url%.git}
  case "$url" in
    *github.com[:/]jeffer1312/hangar) return 0 ;;
  esac
  return 1
}

# git sem esperar teclado nem senha (o repositório é público) e sem ficar parado numa conexão que não
# anda: menos de 1 KB/s por 60 s desiste. Pelo ambiente, como o bootstrap.ps1, só nesta chamada.
# O lowSpeed não limita a duração: o prazo total (1 h, um clone lento ainda cabe) mata o git com os filhos.
# Mesmo prazo do install.sh, repetido porque aqui o repositório ainda não existe: no macOS, sem `timeout`,
# o perl roda o comando num grupo próprio e sai 124 no prazo.
# No terminal, --foreground deixa o Ctrl+C chegar ao git (fora do grupo do terminal ele seguiria baixando).
if command -v timeout >/dev/null; then
  if [ -t 0 ]; then PRAZO_GIT='timeout --foreground -k 10 3600'; else PRAZO_GIT='timeout -k 10 3600'; fi
else PRAZO_GIT='perl -e$s=shift;$p=fork;defined($p)||exit(127);if(!$p){setpgrp;exec(@ARGV);exit(127)}$SIG{ALRM}=sub{kill(-15,$p);for(1..10){waitpid($p,1)>0&&last;sleep(1)}kill(-9,$p);exit(124)};$SIG{INT}=$SIG{TERM}=sub{kill(-15,$p);exit(130)};alarm($s);waitpid($p,0);$c=${^CHILD_ERROR_NATIVE};exit(($c&127)&&128+($c&127)||$c>>8) 3600'; fi
git_net() {
  # shellcheck disable=SC2086  # de propósito: o prazo são palavras fixas
  GIT_TERMINAL_PROMPT=0 GIT_CONFIG_COUNT=3 \
    GIT_CONFIG_KEY_0=http.lowSpeedLimit GIT_CONFIG_VALUE_0=1000 \
    GIT_CONFIG_KEY_1=http.lowSpeedTime GIT_CONFIG_VALUE_1=60 \
    GIT_CONFIG_KEY_2=credential.interactive GIT_CONFIG_VALUE_2=never \
    $PRAZO_GIT git "$@"
}
# Código da falha de rede do git: sem internet, ou o prazo total que estourou (124; 137 = o KILL depois do TERM).
git_code() { # git_code <rc do git_net>
  local c; c=$(net_code)
  if [ -z "$c" ]; then case $1 in 124|137) c=download-parado ;; esac; fi
  printf '%s' "$c"
}

clona() {
  say "Clonando em $DEST"
  local rc=0
  git_net clone --branch "$RAMO" "$REPO_URL" "$DEST" || rc=$?
  [ "$rc" = 0 ] || fail_with "$(git_code "$rc")" "git clone falhou"
  ok "clonado"
}

# O caminho pelo git: clona (ou atualiza) o checkout e roda o install.sh dele. Não volta.
pelo_git() {
  if [ -f "$PACOTE/manifest.json" ]; then
    # O serviço segue chamando o pacote: o install.sh de um checkout por cima misturaria as versões.
    fail "esta máquina já roda o Hangar pelo pacote; para usar um checkout: hangar-server dev-mode on <checkout>"
  fi
  if ! command -v git >/dev/null; then
    cmd=$(sugere_git)
    if [ -n "$cmd" ]; then nota "instale com:  $cmd"
    else nota "instale o git pelo gerenciador de pacotes do teu sistema"; fi
    fail "git é obrigatório — sem ele não há como clonar o repositório"
  fi
  ok "git $(git --version | awk '{print $3}')"

  if [ ! -e "$DEST" ]; then
    clona
  elif [ ! -d "$DEST" ]; then
    fail "$DEST existe e não é uma pasta — escolha outro destino"
  elif mesma_origem "$DEST"; then
    ok "$DEST já é este repositório — atualizando em vez de clonar"
    # No --app o merge não roda o hook post-merge: ele faria um --update inteiro, sem marcas, antes do
    # ##HANGAR-PROTOCOLO##; o install.sh --app logo abaixo já faz o mesmo trabalho.
    sem_hooks=''; [ "$APP" = 1 ] && sem_hooks='-c core.hooksPath=/dev/null'
    # O pull em duas partes: só a rede (fetch) tem o prazo do git; o merge é local e o hook dele é o
    # install.sh --update, cujos comandos já têm prazo próprio.
    local rc=0
    git_net -C "$DEST" fetch origin "$RAMO" || rc=$?
    # shellcheck disable=SC2086  # de propósito: vazio some, cheio vira dois argumentos
    if [ "$rc" != 0 ] || ! git $sem_hooks -C "$DEST" merge --ff-only FETCH_HEAD; then
      # Mudança local é o caso comum, e tem frase e botão próprios no app; só quando a rede respondeu.
      if [ "$rc" = 0 ] && [ -n "$(git -C "$DEST" status --porcelain --untracked-files=no 2>/dev/null)" ]; then
        fail_with checkout-sujo "git pull falhou em $DEST: há mudança local — resolva na mão e rode de novo"
      fi
      fail_with "$(git_code "$rc")" "git pull falhou em $DEST — resolva na mão e rode de novo"
    fi
    ok "atualizado"
  elif [ -n "$(ls -A "$DEST" 2>/dev/null)" ]; then
    nota "outro destino: bootstrap.sh ~/apps/hangar"
    fail "$DEST já existe e NÃO é o hangar — não vou mexer no que é seu"
  else
    clona   # pasta existe mas está vazia: o git clona pra dentro dela
  fi
  # A migração para o pacote lê esta marca e deixa a máquina em modo desenvolvedor.
  if [ "$DEV" = 1 ]; then mkdir -p "$HOME/.hangar" && : > "$HOME/.hangar/dev-requested"; fi
  roda_instalador "$DEST" "$@"
}

# Sistema sem pacote: o motivo na tela e o git.
sem_pacote() { # sem_pacote <motivo> [opções]
  local motivo=$1; shift
  say "Sem pacote: $motivo"
  nota "instalando pelo git"
  pelo_git "$@"
}

plataforma() {
  case "$(uname -s)-$(uname -m)" in
    Linux-x86_64|Linux-amd64) echo linux-x86_64 ;;
    Darwin-arm64) echo macos-aarch64 ;;
  esac
}

sha256_de() {
  if command -v sha256sum >/dev/null; then sha256sum "$1" | awk '{print $1}'
  else shasum -a 256 "$1" | awk '{print $1}'; fi
}

file_size() { if [ -f "$1" ]; then wc -c < "$1" | tr -d ' '; else echo 0; fi; }

# Arquivo grande em conexão lenta ou que cai: continua de onde parou, e só desiste depois de 3 tentativas
# seguidas sem receber nada ou no prazo. Falha: DOWNLOAD_WHY tem o motivo e DOWNLOAD_CODE o código.
DOWNLOAD_WHY=''; DOWNLOAD_CODE=''
fetch_large() { # fetch_large <url> <arquivo> <prazo em $SECONDS>
  local stalls=0 before after rc http notifier
  while :; do
    before=$(file_size "$2"); rc=0
    # Sem linha nova o assistente mostra "demorando"; o aviso morre junto com este script.
    ( while sleep 30 >/dev/null 2>&1 && kill -0 $$ 2>/dev/null; do nota "baixados $(($(file_size "$2") / 1048576)) MB"; done ) &
    notifier=$!
    # shellcheck disable=SC2086
    http=$(curl $PROTO -fsSL -C - --connect-timeout 30 --speed-limit 1 --speed-time 60 --max-time $(($3 > SECONDS ? $3 - SECONDS : 1)) \
      -w '%{http_code}' -o "$2" "$1") || rc=$?
    kill "$notifier" 2>/dev/null || true
    wait "$notifier" 2>/dev/null || true
    [ "$rc" != 0 ] || return 0
    DOWNLOAD_WHY="curl $rc, HTTP $http"; DOWNLOAD_CODE=''
    case $rc in
      5|6|7|16|18|28|35|52|55|56|92) DOWNLOAD_CODE=download-parado ;;
      33) rm -f "$2" ;;   # o servidor não continua do meio
      22) case $http in
            408|429|5*) DOWNLOAD_CODE=download-parado ;;
            404) ;;   # a publicação apaga o arquivo antes de subir o novo
            416) rm -f "$2" ;;
            *) return 1 ;;
          esac ;;
      *) return 1 ;;
    esac
    after=$(file_size "$2")
    if [ "$after" -gt "$before" ]; then stalls=0; else stalls=$((stalls + 1)); fi
    DOWNLOAD_WHY="parou em $((after / 1048576)) MB; $DOWNLOAD_WHY"
    if [ "$stalls" -ge 3 ] || [ $((SECONDS + 5)) -ge "$3" ]; then return 1; fi
    nota "o download parou em $((after / 1048576)) MB; tentando continuar"
    sleep 3
  done
}

JA_INSTALADO="já há uma instalação do Hangar nesta máquina: para atualizar, use o Atualizar do app; para seguir pelo git, rode com --dev"

TMP=''
limpa_tmp() { [ -z "$TMP" ] || rm -rf "$TMP"; TMP=''; }
# Saída pelo `set -e` não passa pelo fail: o ERR anota o comando e a saída o explica. O `exec` do
# install.sh troca o processo e não passa por aqui.
ERR_LINE=''; ERR_CMD=''
set -E
trap 'ERR_LINE=$LINENO; ERR_CMD=$BASH_COMMAND' ERR
on_exit() {
  local rc=$?
  # Sob o `set -e`, um rm que falha aqui encerraria a saída antes das marcas.
  limpa_tmp || true
  [ "$rc" != 0 ] && [ "$FAIL_SHOWN" = 0 ] || return 0
  echo "##HANGAR-ERRO## inesperado"
  if [ -n "$ERR_LINE" ]; then
    echo "##HANGAR-FALHA## erro inesperado: $(printf '%s' "$ERR_CMD" | tr '\n' ' ' | cut -c1-200) falhou na linha $ERR_LINE do bootstrap (código $rc)"
  else
    echo "##HANGAR-FALHA## erro inesperado: o bootstrap parou sem dizer o motivo (código $rc)"
  fi
  [ "$APP" = 1 ] && echo "##HANGAR-FIM## falhou"
}
trap on_exit EXIT

# O caminho pelo pacote. Não volta.
pelo_pacote() {
  local plat url manifesto entrada nome sha gz download code recebido round deadline rc indice
  # Re-rodar continua de onde parou: o pacote já instalado roda o instalador dele de novo.
  if [ -f "$PACOTE/manifest.json" ] && [ ! -e "$PACOTE/.git" ]; then
    ok "o Hangar já está instalado pelo pacote — rodando o instalador dele de novo (atualizar é pelo app)"
    local instalado
    instalado=$(tr -d ' \t\r\n' < "$PACOTE/manifest.json" | sed -n 's/.*"channel":"\([A-Za-z0-9._-]*\)".*/\1/p')
    # Não há troca de canal: o atualizador segue o canal do manifesto instalado.
    [ -z "$instalado" ] || [ "$instalado" = "$CANAL" ] \
      || nota "instalado no canal $instalado (pedido: $CANAL); o canal instalado é mantido"
    roda_instalador_do_pacote "$@"
  fi
  # Checkout instalado e nunca iniciado (--no-services) não deixa unit nem anotação para o install-package ver.
  if [ -d "$DEST" ] && mesma_origem "$DEST"; then fail_with "ja-instalado" "o Hangar está em $DEST, pelo git; $JA_INSTALADO"; fi
  plat=$(plataforma)
  [ -n "$plat" ] || sem_pacote "sem pacote para $(uname -s) $(uname -m)" "$@"
  command -v curl >/dev/null || fail "curl é obrigatório para baixar o pacote"

  # O índice antes do hangar-server: num canal sem pacote, a release server-<canal> pode ter um binário
  # de antes do `install-package`, que subiria como servidor em vez de dizer o motivo.
  url="$RELEASES/package-$CANAL/package-$CANAL.json"
  rc=0
  # shellcheck disable=SC2086
  indice=$(curl $PROTO -fsSL --max-time 60 -w '\n%{http_code}' "$url" 2>/dev/null) || rc=$?
  if [ "$rc" = 22 ] && [ "${indice##*$'\n'}" = 404 ]; then
    sem_pacote "o canal $CANAL ainda não publica pacote ($url não existe)" "$@"
  fi
  [ "$rc" = 0 ] || fail_with "$(net_code)" "não consegui ler $url (curl $rc, HTTP ${indice##*$'\n'})"
  printf '%s' "${indice%$'\n'*}" | tr -d ' \t\r\n' | grep -q "\"$plat\":{" \
    || sem_pacote "o canal $CANAL não tem pacote para $plat" "$@"

  say "Baixando o Hangar (canal $CANAL)"
  url="$RELEASES/server-$CANAL"
  # Em ~/.hangar e não no /tmp: o /tmp montado com noexec não roda o binário.
  mkdir -p "$HOME/.hangar/cache"
  TMP=$(mktemp -d "$HOME/.hangar/cache/bootstrap.XXXXXX")
  deadline=$((SECONDS + 3600))
  for round in 1 2; do
    # shellcheck disable=SC2086  # PROTO vazio some, cheio vira dois argumentos
    manifesto=$(curl $PROTO -fsSL --max-time 60 "$url/server-latest.json") \
      || fail_with "$(net_code)" "não consegui ler $url/server-latest.json"
    # O manifesto é JSON indentado com objetos rasos por arquivo: sem espaço e quebra, cada entrada é `"<sistema>/<nome>":{…}`.
    entrada=$(printf '%s' "$manifesto" | tr -d ' \t\r\n' | grep -o "\"$plat/hangar-server\":{[^}]*}" || true)
    nome=$(printf '%s' "$entrada" | sed -n 's/.*"name":"\([A-Za-z0-9._-]*\)".*/\1/p')
    sha=$(printf '%s' "$entrada" | sed -n 's/.*"sha256":"\([0-9a-fA-F]\{64\}\)".*/\1/p' | tr 'A-F' 'a-f')
    gz=$(printf '%s' "$entrada" | sed -n 's/.*"gzip":"\([A-Za-z0-9._-]*\)".*/\1/p')
    [ -n "$entrada" ] || { limpa_tmp; sem_pacote "a release server-$CANAL não publica o hangar-server para $plat" "$@"; }
    if [ -z "$nome" ] || [ -z "$sha" ]; then
      fail "a release server-$CANAL tem o hangar-server para $plat, mas não consegui ler o nome e o sha256 da entrada: $entrada"
    fi
    download="$TMP/hangar-server"
    if [ -n "$gz" ] && command -v gzip >/dev/null; then nome=$gz; download="$TMP/hangar-server.gz"; else gz=''; fi

    fetch_large "$url/$nome" "$download" "$deadline" || {
      code=$(net_code)
      fail_with "${code:-$DOWNLOAD_CODE}" "o download de $nome falhou ($DOWNLOAD_WHY)"
    }
    # Arquivo misturado não abre, e a conferência do sha256 o recusa; inteiro que não abre é o disco.
    if [ -n "$gz" ] && ! gzip -dc "$download" > "$TMP/hangar-server" && gzip -t "$download" 2>/dev/null; then
      fail "não consegui descompactar o hangar-server em $TMP (confira o espaço em disco)"
    fi
    recebido=$(sha256_de "$TMP/hangar-server")
    [ "$recebido" != "$sha" ] || break
    [ "$round" = 1 ] || fail "o hangar-server baixado não confere com o publicado (sha256 $recebido, esperado $sha)"
    # A release é reescrita a cada push, e o manifesto por último: a espera cobre a troca em andamento.
    nota "o arquivo baixado não confere com o publicado; baixando de novo"
    rm -f "$download" "$TMP/hangar-server"
    sleep 20
  done
  chmod +x "$TMP/hangar-server"
  ok "hangar-server conferido (sha256)"

  nota "baixando e conferindo o pacote (pode levar alguns minutos)"
  set +e
  "$TMP/hangar-server" install-package --channel "$CANAL" --release-base "$RELEASES" 2>&1 | tee "$TMP/saida"
  rc=${PIPESTATUS[0]}
  set -e
  case $rc in
    0) ;;
    # 3 = o índice não tem pacote para este sistema; a última linha é o motivo.
    3) local motivo; motivo=$(tail -n 1 "$TMP/saida"); limpa_tmp; sem_pacote "$motivo" "$@" ;;
    4)
      local motivo; motivo=$(tail -n 1 "$TMP/saida" | tr -d '\r')
      limpa_tmp
      nota "$JA_INSTALADO"
      fail_with "ja-instalado" "${motivo:-$JA_INSTALADO}"
      ;;
    *) fail "a instalação do pacote parou (motivo acima)" ;;
  esac
  limpa_tmp
  # Instalação criada agora: o marcador fica até o install.sh marcar os passos como já aplicados.
  : > "$FRESH_MARK"
  roda_instalador_do_pacote "$@"
}

say "hangar — instalação em uma linha"
if [ "$DEV" = 1 ] || [ "$PASTA" = 1 ]; then
  pelo_git "$@"
else
  pelo_pacote "$@"
fi
