#!/usr/bin/env bash
# Testa o install.sh no modo --app (assistente do app nativo) sem instalar nada: o install.sh é
# copiado para um repositório falso, o HOME é temporário e o PATH só tem programas falsos e o mínimo
# do sistema. Nunca toca o checkout de verdade nem o HOME de quem roda.
#
#   ./scripts/test-install-app.sh              # roda todos os casos
#   source scripts/test-install-app.sh --lib   # só define as funções e mantém a pasta (uso real)
set -uo pipefail

LIB_ONLY=0
[ "${1:-}" = --lib ] && LIB_ONLY=1
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ROOT="$(mktemp -d)"
[ "$LIB_ONLY" = 1 ] || trap 'rm -rf "$ROOT"' EXIT
BASH_BIN=$(command -v bash)
fail=0

# Ferramentas reais que o install.sh usa. Fora delas não há tmux, git, sudo, gerenciador de pacotes
# nem tailscale: cada caso põe em $B os falsos que quiser.
SYS_TOOLS="bash sh env cat grep sed tr cut tail head date mkdir rm mv cp mktemp tee dirname basename uname id sleep seq awk find timeout setsid openssl od wc sort ls chmod ln touch readlink"

# fake <comando> <corpo sh>: programa falso que registra a chamada em $S/log/calls e roda o corpo.
fake() {
  printf '#!/bin/sh\necho "%s $*" >> "%s/log/calls"\n%s\n' "$1" "$S" "$2" > "$B/$1"
  chmod +x "$B/$1"
}

# new_sandbox <nome>: define S (raiz do caso), R (repositório falso) e B (programas falsos).
new_sandbox() {
  S="$ROOT/$1"; R="$S/repo"; B="$S/bin"
  mkdir -p "$R/backend" "$R/scripts" "$R/frontend" "$S/home" "$B" "$S/sys" "$S/log"
  cp "$REPO/install.sh" "$R/install.sh"
  local t p
  for t in $SYS_TOOLS; do
    p=$(command -v "$t" 2>/dev/null) && [ -x "$p" ] && ln -sf "$p" "$S/sys/$t"
  done
  # Sub-scripts do repositório: só registram que foram chamados.
  for t in install-native.sh install-claude-wrapper.sh services-setup.sh install-hangar-send.sh \
           install-skills-bridge.sh tmux-persist-setup.sh lan-setup.sh install-server-binaries.sh hangar-doctor; do
    printf '#!/bin/sh\necho "$0 $*" >> "%s/log/scripts"\nexit 0\n' "$S" > "$R/scripts/$t"
    chmod +x "$R/scripts/$t"
  done
  # A libmpv: o --comando responde o que estiver em `$S/libmpv-cmd` (sem o arquivo, nada falta).
  cat > "$R/scripts/install-libmpv.sh" <<EOF
#!/bin/sh
echo "\$0 \$* sem_instalar=\${HANGAR_LIBMPV_SEM_INSTALAR:-}" >> "$S/log/scripts"
[ "\${1:-}" = --comando ] && [ -f "$S/libmpv-cmd" ] && cat "$S/libmpv-cmd"
exit 0
EOF
  chmod +x "$R/scripts/install-libmpv.sh"
  # O hangar-server do checkout: registra os argumentos; `$S/server-fails-<subcomando>` o faz falhar.
  cat > "$R/scripts/hangar-server-command" <<EOF
#!/bin/sh
echo "\$*" >> "$S/log/server"
[ ! -e "$S/server-fails-\$1" ] || exit 1
# \`$S/server-old-<subcomando>\`: o binário é anterior a este código e não conhece o subcomando.
if [ -e "$S/server-old-\$1" ]; then echo "hangar-server: subcomando desconhecido: \$1" >&2; exit 2; fi
case "\$1" in
  install-token) echo $(printf 'c%.0s' $(seq 48)) ;;
  tailscale-dns-name) echo maquina.tail.ts.net ;;
esac
exit 0
EOF
  chmod +x "$R/scripts/hangar-server-command"
  fake tmux 'exit 0'
  fake claude 'exit 0'
  # Python e uv não fazem parte da instalação: qualquer chamada fica anotada e falha.
  fake python3 'exit 97'
  fake uv 'exit 97'
  fake hostname 'echo 192.168.0.10'
  fake systemctl 'case "$*" in *is-active*) echo active ;; *list-unit-files*|*" cat "*) exit 1 ;; esac; exit 0'
}

# run_install <saída> [args]: sem terminal (setsid), stdin nulo, teto de tempo; TEST_TOKEN vira
# HANGAR_TOKEN e TEST_ASKPASS vira HANGAR_ASKPASS (vazio = rodado à mão, sem o app). O `| cat` só
# termina quando o tee do log do install.sh fecha a saída.
run_install() {
  local out=$1; shift
  ( cd "$R" && env -i HOME="$S/home" PATH="$B:$S/sys" HANGAR_TOKEN="${TEST_TOKEN-}" \
      HANGAR_ASKPASS="${TEST_ASKPASS-}" HANGAR_ASKPASS_CODE=c0de-do-teste HANGAR_FRESH_PACKAGE="${TEST_FRESH-}" \
      timeout 120 setsid -w "$BASH_BIN" ./install.sh "$@" </dev/null 2>&1 ) | cat > "$out"
  return "${PIPESTATUS[0]}"
}

pass()  { echo "ok   $1"; }
flunk() { echo "FAIL $1"; if [ -n "${2:-}" ] && [ -f "$2" ]; then tail -40 "$2" | sed 's/^/     | /'; fi; fail=1; }
expect_line() { if grep -Eq -- "$3" "$2" 2>/dev/null; then pass "$1"; else flunk "$1 (sem /$3/)" "$2"; fi; }
expect_no()   { if grep -Eq -- "$3" "$2" 2>/dev/null; then flunk "$1 (achou /$3/)" "$2"; else pass "$1"; fi; }
expect_eq()   { if [ "$2" = "$3" ]; then pass "$1"; else flunk "$1 (veio '$2', esperado '$3')"; fi; }
last_line()   { grep -av '^[[:space:]]*$' "$1" | tail -1; }
first_mark()  { grep -a -m1 '^##HANGAR-' "$1"; }
steps()       { grep -a '^##HANGAR-PASSO## ' "$1" | cut -d' ' -f2- | paste -sd'|'; }
# before <arquivo> <regex A> <regex B>: a primeira linha com A vem antes da primeira com B
before() {
  local a b
  a=$(grep -nE -m1 -- "$2" "$1" | cut -d: -f1); b=$(grep -nE -m1 -- "$3" "$1" | cut -d: -f1)
  [ -n "$a" ] && [ -n "$b" ] && [ "$a" -lt "$b" ]
}

# sudo falso que aceita tudo, inclusive -n (credencial já guardada), e executa o comando. Sem
# `exec`: o `true` do `sudo -n true` é o builtin do sh (a sandbox não tem /usr/bin/true no PATH).
SUDO_EXEC='while [ $# -gt 0 ]; do case $1 in -n|-S|-v|-k) shift ;; -p) shift 2 ;; *) break ;; esac; done; [ $# -eq 0 ] && exit 0; "$@"'
# sudo falso do --app: começa sem credencial guardada (-n falha); com -S lê a senha da entrada,
# responde como o sudo clássico quando ela vem errada e, com "s3nha-certa", guarda a credencial
# (o -n passa a valer, como no sudo de verdade logo depois de um -S)
SUDO_APP='n=0; s=0; c="$(dirname "$0")/.sudo-cred"
while [ $# -gt 0 ]; do case $1 in -n) n=1; shift ;; -S) s=1; shift ;; -v) shift ;; -p) shift 2 ;; *) break ;; esac; done
if [ $n = 1 ] && [ ! -f "$c" ]; then echo "sudo: a password is required" >&2; exit 1; fi
if [ $s = 1 ]; then
  IFS= read -r pw || pw=
  if [ "$pw" != s3nha-certa ]; then echo "Sorry, try again." >&2; echo "sudo: 1 incorrect password attempt" >&2; exit 1; fi
  : > "$c"
fi
[ $# -eq 0 ] && exit 0
"$@"'
# apt_installs_tmux: apt-get falso que "instala" o tmux falso
apt_installs_tmux() {
  cat > "$B/apt-get" <<EOF
#!/bin/sh
echo "apt-get \$*" >> "$S/log/calls"
printf '#!/bin/sh\nexit 0\n' > "$B/tmux"; chmod +x "$B/tmux"
EOF
  chmod +x "$B/apt-get"
}
# askpass_says <corpo sh>: auxiliar falso do app em $B/askpass; sem o código desta instalação no
# ambiente ele sai 3, como o app que recusa o pedido
askpass_says() {
  fake askpass "[ \"\$HANGAR_ASKPASS_CODE\" = c0de-do-teste ] || exit 3
$1"
}

# local_bin_box: tira o claude do PATH e o põe em ~/.local/bin, com um tmux quebrado ao lado que não
# pode passar na frente do tmux do sistema.
local_bin_box() {
  rm -f "$B/claude"
  mkdir -p "$S/home/.local/bin"
  printf '#!/bin/sh\nexit 0\n' > "$S/home/.local/bin/claude"
  printf '#!/bin/sh\necho "tmux-do-local-bin $*" >> "%s/log/calls"\nexit 1\n' "$S" > "$S/home/.local/bin/tmux"
  chmod +x "$S/home/.local/bin/claude" "$S/home/.local/bin/tmux"
}

[ "$LIB_ONLY" = 1 ] && return 0

APP_ARGS=(--app --tailscale=nao --sem-nativo --no-frontend)

# --- Caso: caminho feliz do assistente, e rodar de novo ---
new_sandbox feliz
TEST_TOKEN='segredo-do-app-123' run_install "$S/out" "${APP_ARGS[@]}"; rc=$?
expect_eq "feliz: sai 0" "$rc" 0
expect_eq "feliz: PROTOCOLO é a primeira marca" "$(first_mark "$S/out")" '##HANGAR-PROTOCOLO## 2'
expect_eq "feliz: FIM ok é a última linha" "$(last_line "$S/out")" '##HANGAR-FIM## ok'
expect_eq "feliz: etapas na ordem" "$(steps "$S/out")" \
  'preparar fazendo|preparar ok|instalar fazendo|celular fazendo|celular ok|instalar fazendo|instalar ok|final fazendo|final ok'
expect_line "feliz: senha do app gravada" "$R/backend/.env" '^CP_AUTH_TOKEN=segredo-do-app-123$'
expect_eq "feliz: .env só do dono" "$(stat -c %a "$R/backend/.env")" 600
expect_no "feliz: senha fora da saída" "$S/out" 'segredo-do-app-123'
expect_no "feliz: senha fora do log" "$S/home/.hangar/logs/privado/install.log" 'segredo-do-app-123'
expect_no "feliz: nenhuma pergunta ficou sem resposta" "$S/out" 'assumindo NÃO'
expect_line "feliz: ask responde sim (serviços)" "$S/log/scripts" 'services-setup.sh --backend-only'
expect_no "feliz: ask_extra responde não (persistência)" "$S/log/scripts" 'tmux-persist-setup'
expect_no "feliz: --sem-nativo não roda o install-native" "$S/log/scripts" 'install-native'
expect_no "feliz: --tailscale=nao não cria etapa" "$S/out" '^##HANGAR-PASSO## tailscale'
expect_no "feliz: nenhum Python nem uv" "$S/log/calls" '^(python3|uv) '
expect_line "feliz: push pelo hangar-server, com a raiz do checkout" "$S/log/server" "^vapid-setup --root $R$"
before "$S/log/scripts" 'install-server-binaries' 'install-hangar-send' && pass "feliz: binários antes do resto" || flunk "feliz: binários antes do resto" "$S/log/scripts"
expect_line "feliz: passos marcados pela raiz do checkout" "$S/log/server" "^install-package --mark-steps --root $R$"
expect_line "feliz: fumaça pelo hangar-server" "$S/log/server" '^install-token$'
expect_line "feliz: frase da fumaça" "$S/out" 'o hangar-server executa nesta máquina'
before "$S/log/server" '^install-package' '^install-token$' && pass "feliz: marca antes da fumaça" || flunk "feliz: marca antes da fumaça" "$S/log/server"
: > "$S/log/server"
TEST_TOKEN='outra-senha-456' run_install "$S/out2" "${APP_ARGS[@]}" --update
expect_no "de novo: --update não marca passos" "$S/log/server" 'install-package'
TEST_TOKEN='outra-senha-456' run_install "$S/out2" "${APP_ARGS[@]}"
expect_eq "de novo: FIM ok" "$(last_line "$S/out2")" '##HANGAR-FIM## ok'
expect_eq "de novo: uma linha de senha só" "$(grep -c '^CP_AUTH_TOKEN=' "$R/backend/.env")" 1
expect_line "de novo: a senha atual é mantida" "$R/backend/.env" '^CP_AUTH_TOKEN=segredo-do-app-123$'
expect_no "de novo: a senha nova não vaza" "$S/out2" 'outra-senha-456'

# --- Caso: hostname sem o -I (Arch, macOS) não derruba o fim; o endereço vem da rota de rede ---
new_sandbox sem-hostname-i
fake hostname 'case "$*" in *-I*) echo "hostname: invalid option -- I" >&2; exit 64 ;; esac; echo maquina'
fake ip 'echo "8.8.8.8 via 192.168.0.1 dev eth0 src 192.168.0.77 uid 1000"'
run_install "$S/out" "${APP_ARGS[@]}"; rc=$?
expect_eq "sem-hostname-i: sai 0" "$rc" 0
expect_eq "sem-hostname-i: FIM ok" "$(last_line "$S/out")" '##HANGAR-FIM## ok'
expect_line "sem-hostname-i: endereço pela rota" "$S/out" 'http://192\.168\.0\.77:'
new_sandbox sem-endereco
fake hostname 'case "$*" in *-I*) exit 64 ;; esac; echo maquina'
fake ip 'exit 1'
fake ipconfig 'exit 1'
run_install "$S/out" "${APP_ARGS[@]}"; rc=$?
expect_eq "sem-endereco: sai 0" "$rc" 0
expect_line "sem-endereco: diz o que trocar no endereço" "$S/out" 'http://IP-DESTE-PC:'

# --- Caso: máquina migrada para o pacote lê e grava os dados em ~/.hangar/config ---
new_sandbox migrada
mkdir -p "$S/home/.hangar/config"
printf 'CP_AUTH_TOKEN=do-pacote-123\nCP_SERVER_ID=casa\nCP_PORT=8799\nCP_LAN_BIND_IP=127.0.0.1\n' > "$S/home/.hangar/config/.env"
chmod 644 "$S/home/.hangar/config/.env"
TEST_TOKEN='outra-senha-456' run_install "$S/out" "${APP_ARGS[@]}"; rc=$?
expect_eq "migrada: sai 0" "$rc" 0
expect_eq "migrada: .env aberto vira só do dono" "$(stat -c %a "$S/home/.hangar/config/.env")" 600
expect_line "migrada: o bind reescrito" "$S/home/.hangar/config/.env" '^CP_LAN_BIND_IP=0\.0\.0\.0$'
expect_eq "migrada: nenhum token novo no backend/.env" "$(cat "$R/backend/.env" 2>/dev/null | grep -c '^CP_AUTH_TOKEN=')" 0
expect_eq "migrada: uma linha de senha só" "$(grep -c '^CP_AUTH_TOKEN=' "$S/home/.hangar/config/.env")" 1
expect_line "migrada: a senha do pacote fica" "$S/home/.hangar/config/.env" '^CP_AUTH_TOKEN=do-pacote-123$'
expect_eq "migrada: nome da máquina não repete" "$(grep -c '^CP_SERVER_ID=' "$S/home/.hangar/config/.env")" 1

# --- Caso: senha com símbolo comum chega ao backend igual ---
new_sandbox especial
TEST_TOKEN='minha+senha&123' run_install "$S/out" "${APP_ARGS[@]}"
expect_eq "especial: gravada literal" "$(grep '^CP_AUTH_TOKEN=' "$R/backend/.env")" 'CP_AUTH_TOKEN=minha+senha&123'

# --- Caso: senha que o .env não guarda inteira ou que o login recusa é recusada ---
for t in 'abc #def' 'x${HOME}y' '"com-aspas"' ' espaco-inicial' 'minha senha 123' 'minha senha ção'; do
  new_sandbox recusada
  TEST_TOKEN=$t run_install "$S/out" "${APP_ARGS[@]}"; rc=$?
  expect_eq "recusada [$t]: falha" "$rc" 1
  expect_line "recusada [$t]: diz quais caracteres" "$S/out" '^##HANGAR-FALHA## .*ASCII sem acento.*nem espaço$'
  expect_eq "recusada [$t]: FIM falhou" "$(last_line "$S/out")" '##HANGAR-FIM## falhou'
  if grep -qF -- "$t" "$S/out"; then flunk "recusada [$t]: senha na saída" "$S/out"; else pass "recusada [$t]: senha fora da saída"; fi
  rm -rf "$S"
done

# --- Caso: sem senha do app, gera uma aleatória e não mostra ---
new_sandbox aleatoria
TEST_TOKEN='' run_install "$S/out" "${APP_ARGS[@]}"
tok=$(grep '^CP_AUTH_TOKEN=' "$R/backend/.env" | cut -d= -f2-)
expect_eq "aleatória: 48 caracteres" "${#tok}" 48
expect_no "aleatória: fora da saída" "$S/out" "${tok:-nada-gravado}"

# --- Caso: senha curta do app para a instalação ---
new_sandbox curta
TEST_TOKEN='1234' run_install "$S/out" "${APP_ARGS[@]}"; rc=$?
expect_eq "curta: falha" "$rc" 1
expect_eq "curta: FIM falhou" "$(last_line "$S/out")" '##HANGAR-FIM## falhou'

# --- Caso: --tailscale=nao vale mesmo com a Tailscale instalada ---
new_sandbox ts-nao
fake tailscale 'exit 0'
run_install "$S/out" "${APP_ARGS[@]}"
expect_no "ts-nao: tailscale nunca é chamada" "$S/log/calls" '^tailscale '
expect_no "ts-nao: sem etapa tailscale" "$S/out" '^##HANGAR-PASSO## tailscale'

# --- Caso: falha essencial termina com PASSO falhou e FIM falhou ---
new_sandbox fumaca-falha
: > "$S/server-fails-install-token"
run_install "$S/out" "${APP_ARGS[@]}"; rc=$?
expect_eq "fumaça-falha: sai com erro" "$rc" 1
expect_line "fumaça-falha: FALHA diz que o hangar-server não executa" "$S/out" '^##HANGAR-FALHA## o hangar-server não executa nesta máquina'
expect_line "fumaça-falha: etapa final falhou" "$S/out" '^##HANGAR-PASSO## final falhou$'
if before "$S/out" '^##HANGAR-ERRO## inesperado$' '^##HANGAR-FALHA## o hangar-server não executa'; then pass "fumaça-falha: fail sem código sai inesperado, antes da FALHA"; else flunk "fumaça-falha: fail sem código sai inesperado, antes da FALHA" "$S/out"; fi
expect_eq "fumaça-falha: FIM falhou é a última linha" "$(last_line "$S/out")" '##HANGAR-FIM## falhou'

# --- Caso: chaves do push não geradas: pendência com o comando, sem parar a instalação ---
new_sandbox vapid-falha
: > "$S/server-fails-vapid-setup"
run_install "$S/out" "${APP_ARGS[@]}"; rc=$?
expect_line "vapid-falha: pendência push com o comando" "$S/out" "^##HANGAR-PENDENCIA## push .*vapid-setup --root"
expect_line "vapid-falha: a instalação chega à fumaça" "$S/log/server" '^install-token$'
expect_eq "vapid-falha: FIM pendente" "$(last_line "$S/out")" '##HANGAR-FIM## pendente'

# --- Caso: binário anterior ao código no --update do checkout: aviso com o motivo, não falha ---
new_sandbox binario-antigo
run_install "$S/out" "${APP_ARGS[@]}"
: > "$S/server-old-vapid-setup"; : > "$S/server-old-install-token"
run_install "$S/out2" "${APP_ARGS[@]}" --update; rc=$?
expect_eq "binário-antigo: --update sai 0" "$rc" 0
expect_line "binário-antigo: o aviso diz o motivo" "$S/out2" "anterior a este código \\(não tem 'vapid-setup'\\)"
expect_line "binário-antigo: a fumaça avisa" "$S/out2" "anterior a este código \\(não tem 'install-token'\\)"
expect_no "binário-antigo: sem pendência do push" "$S/out2" '^##HANGAR-PENDENCIA## push'
expect_no "binário-antigo: sem FIM falhou" "$S/out2" '^##HANGAR-FIM## falhou'
# Na instalação nova o binário veio com o código: a falta é erro.
new_sandbox binario-antigo-novo
: > "$S/server-old-install-token"
run_install "$S/out" "${APP_ARGS[@]}"; rc=$?
expect_eq "binário-antigo na instalação nova: falha" "$rc" 1
expect_line "binário-antigo na instalação nova: FALHA da fumaça" "$S/out" '^##HANGAR-FALHA## o hangar-server não executa nesta máquina'

# --- Caso: os binários Rust estouram o prazo: pendência download-parado ---
new_sandbox rust-prazo
printf '#!/bin/sh\nexit 124\n' > "$R/scripts/install-server-binaries.sh"
run_install "$S/out" "${APP_ARGS[@]}"
expect_line "rust-prazo: pendência download-parado" "$S/out" '^##HANGAR-PENDENCIA## download-parado binários Rust não baixaram'
expect_line "rust-prazo: item pendente" "$S/out" '^##HANGAR-ITEM## rust pendente '

# --- Caso: a marca dos passos no checkout falhou: pendência com o comando ---
new_sandbox marca-falha
: > "$S/server-fails-install-package"
run_install "$S/out" "${APP_ARGS[@]}"; rc=$?
expect_line "marca-falha: pendência" "$S/out" '^##HANGAR-PENDENCIA## .*passos de atualização.*--mark-steps --root'
expect_eq "marca-falha: FIM pendente" "$(last_line "$S/out")" '##HANGAR-FIM## pendente'

# --- Caso: sem openssl, o token aleatório sai do hangar-server ---
new_sandbox sem-openssl
rm -f "$S/sys/openssl"
TEST_TOKEN='' run_install "$S/out" "${APP_ARGS[@]}"
expect_line "sem-openssl: token do hangar-server" "$R/backend/.env" "^CP_AUTH_TOKEN=$(printf 'c%.0s' $(seq 48))$"
expect_no "sem-openssl: nenhum Python" "$S/log/calls" '^python3 '

# --- Caso: openssl que imprime e falha não deixa meio token ---
new_sandbox openssl-quebrado
rm -f "$S/sys/openssl"; fake openssl 'echo abc; exit 1'
TEST_TOKEN='' run_install "$S/out" "${APP_ARGS[@]}"
expect_eq "openssl-quebrado: uma linha de token, inteira" "$(grep '^CP_AUTH_TOKEN=' "$R/backend/.env")" "CP_AUTH_TOKEN=$(printf 'c%.0s' $(seq 48))"

# --- Caso: sem openssl e sem hangar-server (checkout antes dos binários): /dev/urandom ---
new_sandbox so-urandom
rm -f "$S/sys/openssl"; : > "$S/server-fails-install-token"
TEST_TOKEN='' run_install "$S/out" "${APP_ARGS[@]}"
tok=$(grep '^CP_AUTH_TOKEN=' "$R/backend/.env" | cut -d= -f2-)
if [ "${#tok}" = 48 ] && [ -z "$(printf '%s' "$tok" | tr -d '0-9a-f')" ]; then pass "so-urandom: 48 hex"; else flunk "so-urandom: 48 hex (veio '$tok')" "$S/out"; fi

# --- Caso: nenhum gerador: a instalação para dizendo o que fazer, sem token vazio ---
new_sandbox sem-gerador
rm -f "$S/sys/openssl" "$S/sys/od"; : > "$S/server-fails-install-token"
TEST_TOKEN='' run_install "$S/out" "${APP_ARGS[@]}"; rc=$?
expect_eq "sem-gerador: falha" "$rc" 1
expect_line "sem-gerador: diz o que fazer" "$S/out" '^##HANGAR-FALHA## não consegui gerar um token aleatório'
expect_no "sem-gerador: nenhum token vazio" "$R/backend/.env" '^CP_AUTH_TOKEN=$'

# --- Caso: Tailscale logado: o nome sai do hangar-server, sem Python ---
new_sandbox ts-nome
fake tailscale 'case "$1" in status) echo "{\"Self\":{\"DNSName\":\"maquina.tail.ts.net.\"}}" ;; esac; exit 0'
run_install "$S/out" --app --tailscale=sim --sem-nativo --no-frontend
expect_line "ts-nome: JSON lido pelo hangar-server" "$S/log/server" '^tailscale-dns-name$'
expect_no "ts-nome: sem login não é dito" "$S/out" 'Tailscale sem login'
expect_no "ts-nome: nenhum Python" "$S/log/calls" '^python3 '

# --- Caso: pendência termina com FIM pendente (e sai 1, como hoje) ---
new_sandbox pendente
fake systemctl 'case "$*" in *is-active*) echo inactive ;; *list-unit-files*|*" cat "*) exit 1 ;; esac; exit 0'
run_install "$S/out" "${APP_ARGS[@]}"; rc=$?
expect_eq "pendente: sai 1" "$rc" 1
expect_line "pendente: etapa final pendente" "$S/out" '^##HANGAR-PASSO## final pendente$'
expect_eq "pendente: FIM pendente" "$(last_line "$S/out")" '##HANGAR-FIM## pendente'

# --- Caso: --check --app só confere ---
new_sandbox check
fake git 'echo "git version 2.47.0"'
run_install "$S/out" --check --app --no-frontend; rc=$?
expect_eq "check: sai 0" "$rc" 0
expect_eq "check: PROTOCOLO primeiro" "$(first_mark "$S/out")" '##HANGAR-PROTOCOLO## 2'
expect_eq "check: etapas" "$(steps "$S/out")" 'preparar fazendo|preparar ok'
expect_eq "check: FIM ok" "$(last_line "$S/out")" '##HANGAR-FIM## ok'
if [ ! -e "$R/backend/.env" ] && [ ! -e "$S/home/.hangar" ]; then pass "check: nada escrito"; else flunk "check: nada escrito"; fi

# --- Caso: sem --app a saída não ganha marcas do assistente ---
new_sandbox terminal
run_install "$S/out" --check --no-frontend
expect_no "terminal: sem marcas do assistente" "$S/out" '^##HANGAR-(PROTOCOLO|PASSO|ITEM|LINK|PENDENCIA|VIVO|FIM)'

# --- Caso: --tailscale com valor inválido ---
new_sandbox ts-invalido
run_install "$S/out" --app --tailscale=talvez; rc=$?
expect_eq "ts-inválido: recusa" "$rc" 1
expect_line "ts-inválido: diz o que aceita" "$S/out" '--tailscale aceita sim ou nao'

# --- Caso: --check --app lista os itens ---
new_sandbox itens
rm -f "$B/tmux"; fake apt-get 'exit 0'
run_install "$S/out" --check --app --no-frontend
expect_line "itens: tmux na fila" "$S/out" '^##HANGAR-ITEM## tmux fila tmux$'
expect_line "itens: Claude encontrado" "$S/out" '^##HANGAR-ITEM## claude ok Claude Code$'
expect_no "itens: nem uv nem Python entre as dependências" "$S/out" '^##HANGAR-ITEM## (uv|python3) '
expect_line "itens: git opcional pendente" "$S/out" '^##HANGAR-ITEM## git pendente git$'
expect_eq "itens: preparar pendente" "$(steps "$S/out")" 'preparar fazendo|preparar pendente'
expect_eq "itens: FIM pendente" "$(last_line "$S/out")" '##HANGAR-FIM## pendente'

# --- Caso: itens da instalação no caminho feliz ---
new_sandbox itens-feliz
run_install "$S/out" "${APP_ARGS[@]}"
for i in 'backend ok' 'token ok' 'nativo ok' 'rust ok' 'wrappers ok' 'rede-local ok' 'servicos ok' 'hangar-send ok' 'backend-importa ok' 'multiplexador ok'; do
  expect_line "itens-feliz: $i" "$S/out" "^##HANGAR-ITEM## $i "
done
# A sandbox não tem curl: a espera do servidor não pula calada.
expect_line "itens-feliz: sem curl a espera do servidor avisa" "$S/out" 'sem curl: o registro do hangar-send não espera'

# --- Caso: o servidor ainda prepara os arquivos (503): o registro do hangar-send espera ele ficar pronto ---
new_sandbox send-espera
fake curl "case \"\$*\" in *api/status*) ;; *) exit 7 ;; esac
n=\$(cat '$S/curl-n' 2>/dev/null || echo 0); n=\$((n + 1)); echo \$n > '$S/curl-n'
[ \$n -lt 3 ] && printf 503 || printf 401"
printf '#!/bin/sh\ncat "%s/curl-n" > "%s/send-viu"\nexit 0\n' "$S" "$S" > "$R/scripts/install-hangar-send.sh"
run_install "$S/out" "${APP_ARGS[@]}"
expect_eq "send-espera: o registro roda depois da resposta sem 503" "$(cat "$S/send-viu" 2>/dev/null)" 3
expect_line "send-espera: hangar-send ok" "$S/out" '^##HANGAR-ITEM## hangar-send ok '

# --- Caso: o registro deixa parte pendente: a pendência tem o código hangar-send e as linhas erro: ---
new_sandbox send-pendente
printf '#!/bin/sh\necho "erro: /x/.claude.json: MCP hangar não registrado: trava ocupada" >&2\necho "erro: alguma conta do Claude ficou sem o MCP hangar (veja acima)" >&2\nexit 3\n' > "$R/scripts/install-hangar-send.sh"
run_install "$S/out" "${APP_ARGS[@]}"
expect_line "send-pendente: código hangar-send com as linhas erro:" "$S/out" \
  '^##HANGAR-PENDENCIA## hangar-send hangar-send \+ skills: parte ficou pendente: /x/\.claude\.json: MCP hangar não registrado: trava ocupada; alguma conta do Claude'
expect_line "send-pendente: item pendente" "$S/out" '^##HANGAR-ITEM## hangar-send pendente '

# --- Caso: o servidor segue em 503 até o prazo e o registro sai com 3: a frase junta as duas causas ---
# O date falso anda 100 s por consulta: o prazo de 120 s estoura sem esperar de verdade.
new_sandbox send-estoura
fake curl "case \"\$*\" in *api/status*) printf 503 ;; *) exit 7 ;; esac"
fake date "case \"\$1\" in +%s) ;; *) exec '$S/sys/date' \"\$@\" ;; esac
n=\$(cat '$S/date-n' 2>/dev/null || echo 1000); n=\$((n + 100)); echo \$n > '$S/date-n'; echo \$n"
printf '#!/bin/sh\necho "erro: /x/.claude.json: trava ocupada" >&2\nexit 3\n' > "$R/scripts/install-hangar-send.sh"
run_install "$S/out" "${APP_ARGS[@]}"
expect_line "send-estoura: a espera estourada aparece" "$S/out" 'o servidor não terminou de subir em 120 s; o registro segue'
expect_line "send-estoura: pendência com a espera e as linhas erro:" "$S/out" \
  '^##HANGAR-PENDENCIA## hangar-send hangar-send \+ skills: parte ficou pendente: o servidor não terminou de subir em 120 s; /x/\.claude\.json: trava ocupada$'

# --- Caso: nenhum agente ficou instalado ---
new_sandbox sem-agente
rm -f "$B/claude"
run_install "$S/out" --app --agentes=codex --tailscale=nao --sem-nativo --no-frontend
expect_line "sem-agente: item do agente na fila" "$S/out" '^##HANGAR-ITEM## codex fila Codex$'
expect_line "sem-agente: pendência do agente" "$S/out" '^##HANGAR-PENDENCIA## agente-nao-instalou Codex instalou'
if before "$S/out" '^##HANGAR-ERRO## sem-agente$' '^##HANGAR-FALHA## nenhum agente'; then pass "sem-agente: ERRO antes da FALHA"; else flunk "sem-agente: ERRO antes da FALHA" "$S/out"; fi
expect_eq "sem-agente: FIM falhou" "$(last_line "$S/out")" '##HANGAR-FIM## falhou'

# --- Caso: Claude Code não instalou e era o único agente ---
new_sandbox claude-falhou
rm -f "$B/claude"; fake curl 'exit 22'
run_install "$S/out" "${APP_ARGS[@]}"
expect_line "claude-falhou: item falhou" "$S/out" '^##HANGAR-ITEM## claude falhou Claude Code$'
if before "$S/out" '^##HANGAR-ERRO## agente-nao-instalou$' '^##HANGAR-FALHA## faltam: Claude Code'; then pass "claude-falhou: ERRO antes da FALHA"; else flunk "claude-falhou: ERRO antes da FALHA" "$S/out"; fi

# --- Caso: sem internet o Node não baixa ---
# sem_node: sem node nem npm na máquina; o unzip existe, então o que falha é o download do fnm.
sem_node() { rm -f "$B/node" "$B/npm"; fake unzip 'exit 0'; }
new_sandbox sem-internet
sem_node
fake curl 'exit 7'
run_install "$S/out" --app --tailscale=nao --sem-nativo
if before "$S/out" '^##HANGAR-ERRO## sem-internet$' '^##HANGAR-FALHA## faltam: Node'; then pass "sem-internet: ERRO antes da FALHA"; else flunk "sem-internet: ERRO antes da FALHA" "$S/out"; fi

# --- Caso: o Node não instalou com a internet no ar: nenhum código de rede inventado, só o inesperado ---
new_sandbox node-com-rede
sem_node
fake curl 'exit 0'
run_install "$S/out" --app --tailscale=nao --sem-nativo
expect_eq "node-com-rede: só o código inesperado" "$(grep -a '^##HANGAR-ERRO##' "$S/out" | paste -sd'|')" '##HANGAR-ERRO## inesperado'

# --- Caso: o código de erro também sai no terminal ---
new_sandbox erro-terminal
sem_node
fake curl 'exit 7'
run_install "$S/out" --yes --tailscale=nao
expect_line "erro-terminal: código sem --app" "$S/out" '^##HANGAR-ERRO## sem-internet$'
expect_no "erro-terminal: sem FIM fora do --app" "$S/out" '^##HANGAR-FIM##'

# --- Caso: sem systemd de usuário o assistente não termina ---
new_sandbox sem-systemd
rm -f "$B/systemctl"
run_install "$S/out" "${APP_ARGS[@]}"
expect_line "sem-systemd: código" "$S/out" '^##HANGAR-ERRO## sem-systemd$'
expect_eq "sem-systemd: FIM falhou" "$(last_line "$S/out")" '##HANGAR-FIM## falhou'

# --- Caso: no --app a senha vai do auxiliar do app ao sudo -S ---
new_sandbox sudo-app
rm -f "$B/tmux"; apt_installs_tmux; fake sudo "$SUDO_APP"; askpass_says 'echo s3nha-certa'
printf '#!/bin/sh\nenv | grep "^HANGAR_ASKPASS" >> "%s/log/vazou"\nexit 0\n' "$S" > "$R/scripts/install-server-binaries.sh"
TEST_ASKPASS="$B/askpass" run_install "$S/out" "${APP_ARGS[@]}"
expect_line "sudo-app: tenta a credencial guardada antes" "$S/log/calls" '^sudo -n true$'
expect_line "sudo-app: o auxiliar recebe o motivo" "$S/log/calls" '^askpass instalar o tmux$'
expect_line "sudo-app: a senha só autentica" "$S/log/calls" '^sudo -S -p +-v$'
expect_line "sudo-app: pacote pelo sudo -n, com prazo, sem pergunta e esperando a trava" "$S/log/calls" '^sudo -n timeout -k 10 900 env DEBIAN_FRONTEND=noninteractive apt-get install -y -o DPkg::Lock::Timeout=120 tmux$'
expect_line "sudo-app: tmux instalado" "$S/out" '^##HANGAR-ITEM## tmux ok tmux$'
expect_no "sudo-app: a senha fica fora da saída" "$S/out" 's3nha-certa'
expect_no "sudo-app: auxiliar e código fora do ambiente dos outros programas" "$S/log/vazou" 'HANGAR_ASKPASS'
expect_eq "sudo-app: FIM ok" "$(last_line "$S/out")" '##HANGAR-FIM## ok'

# --- Caso: senha errada → o auxiliar é chamado de novo com --retry ---
new_sandbox senha-errada
rm -f "$B/tmux"; apt_installs_tmux; fake sudo "$SUDO_APP"
askpass_says 'case "$*" in *--retry*) echo s3nha-certa ;; *) echo errada ;; esac'
TEST_ASKPASS="$B/askpass" run_install "$S/out" "${APP_ARGS[@]}"
expect_line "senha-errada: pede de novo marcando a recusa" "$S/log/calls" '^askpass instalar o tmux --retry$'
expect_line "senha-errada: tmux instalado na segunda" "$S/out" '^##HANGAR-ITEM## tmux ok tmux$'

# --- Caso: três senhas erradas ---
new_sandbox tres-erradas
rm -f "$B/tmux"; fake apt-get 'exit 0'; fake sudo "$SUDO_APP"; askpass_says 'echo errada'
TEST_ASKPASS="$B/askpass" run_install "$S/out" "${APP_ARGS[@]}"
expect_eq "tres-erradas: três pedidos" "$(grep -c '^askpass ' "$S/log/calls")" 3
if before "$S/out" '^##HANGAR-ERRO## senha-cancelada$' '^##HANGAR-FALHA## faltam: tmux'; then pass "tres-erradas: ERRO antes da FALHA"; else flunk "tres-erradas: ERRO antes da FALHA" "$S/out"; fi

# --- Caso: a pessoa fechou a janela de senha ---
new_sandbox senha-cancelada
rm -f "$B/tmux"; fake apt-get 'exit 0'; fake sudo "$SUDO_APP"; askpass_says 'exit 1'
TEST_ASKPASS="$B/askpass" run_install "$S/out" "${APP_ARGS[@]}"
expect_eq "senha-cancelada: um pedido só" "$(grep -c '^askpass ' "$S/log/calls")" 1
expect_line "senha-cancelada: código" "$S/out" '^##HANGAR-ERRO## senha-cancelada$'

# --- Caso: usuário sem permissão de sudo ---
new_sandbox sem-sudo
rm -f "$B/tmux"; fake apt-get 'exit 0'; askpass_says 'echo s3nha-certa'
fake sudo '[ "$1" = -n ] && exit 1; echo "maria is not in the sudoers file." >&2; exit 1'
TEST_ASKPASS="$B/askpass" run_install "$S/out" "${APP_ARGS[@]}"
expect_eq "sem-sudo: não pede a senha de novo" "$(grep -c '^askpass ' "$S/log/calls")" 1
if before "$S/out" '^##HANGAR-ERRO## sem-sudo$' '^##HANGAR-FALHA## faltam: tmux'; then pass "sem-sudo: ERRO antes da FALHA"; else flunk "sem-sudo: ERRO antes da FALHA" "$S/out"; fi

# --- Caso: outro programa segura o gerenciador de pacotes ---
new_sandbox pacotes-ocupados
rm -f "$B/tmux"; fake sudo "$SUDO_APP"; askpass_says 'echo s3nha-certa'
fake apt-get 'echo "E: Could not get lock /var/lib/dpkg/lock-frontend. It is held by process 1234 (unattended-upgr)" >&2; exit 100'
TEST_ASKPASS="$B/askpass" run_install "$S/out" "${APP_ARGS[@]}"
if before "$S/out" '^##HANGAR-ERRO## pacotes-ocupados$' '^##HANGAR-FALHA## faltam: tmux'; then pass "pacotes-ocupados: ERRO antes da FALHA"; else flunk "pacotes-ocupados: ERRO antes da FALHA" "$S/out"; fi

# --- Caso: lista de pacotes velha ---
new_sandbox pacotes
rm -f "$B/tmux"; fake sudo "$SUDO_APP"; askpass_says 'echo s3nha-certa'
fake apt-get 'echo "E: Unable to locate package tmux" >&2; exit 100'
TEST_ASKPASS="$B/askpass" run_install "$S/out" "${APP_ARGS[@]}"
expect_line "pacotes: código" "$S/out" '^##HANGAR-ERRO## pacotes-desatualizados$'

# --- Caso: o comando autenticado imprime "Authentication failed": não é senha errada ---
new_sandbox auth-do-comando
rm -f "$B/tmux"; fake sudo "$SUDO_APP"; askpass_says 'echo s3nha-certa'
fake apt-get 'echo "E: Authentication failed for repo mirror" >&2; exit 100'
TEST_ASKPASS="$B/askpass" run_install "$S/out" "${APP_ARGS[@]}"
expect_eq "auth-do-comando: um pedido de senha" "$(grep -c '^askpass ' "$S/log/calls")" 1
expect_eq "auth-do-comando: o comando roda uma vez" "$(grep -c '^apt-get ' "$S/log/calls")" 1
expect_no "auth-do-comando: não vira senha cancelada" "$S/out" '^##HANGAR-ERRO## senha-cancelada$'

# --- Caso: regra NOPASSWD para o comando: a senha não chega à entrada dele ---
new_sandbox nopasswd
rm -f "$B/tmux"; askpass_says 'echo s3nha-certa'
# sudo falso com NOPASSWD para tudo menos o `true`: o comando roda sem ler a senha, mesmo com -S
fake sudo 'v=0; c="$(dirname "$0")/.sudo-cred"
while [ $# -gt 0 ]; do case $1 in -n|-S) shift ;; -v) v=1; shift ;; -p) shift 2 ;; *) break ;; esac; done
if [ $v = 1 ]; then IFS= read -r pw || pw=; [ "$pw" = s3nha-certa ] || { echo "Sorry, try again." >&2; exit 1; }; : > "$c"; exit 0; fi
if [ "$1" = true ] && [ ! -f "$c" ]; then echo "sudo: a password is required" >&2; exit 1; fi
"$@"'
cat > "$B/apt-get" <<EOF
#!/bin/sh
echo "apt-get \$*" >> "$S/log/calls"
cat > "$S/log/stdin"
printf '#!/bin/sh\nexit 0\n' > "$B/tmux"; chmod +x "$B/tmux"
EOF
chmod +x "$B/apt-get"
TEST_ASKPASS="$B/askpass" run_install "$S/out" "${APP_ARGS[@]}"
expect_line "nopasswd: tmux instalado" "$S/out" '^##HANGAR-ITEM## tmux ok tmux$'
if [ -f "$S/log/stdin" ] && [ ! -s "$S/log/stdin" ]; then pass "nopasswd: o comando não recebe a senha"; else flunk "nopasswd: o comando não recebe a senha" "$S/log/stdin"; fi

# --- Caso: libmpv que falta: no --app a senha vem do auxiliar e o pacote vai pelo sudo -n ---
new_sandbox libmpv-app
echo 'apt-get install -y libmpv2' > "$S/libmpv-cmd"
fake sudo "$SUDO_APP"; fake apt-get 'exit 0'; askpass_says 'echo s3nha-certa'
TEST_ASKPASS="$B/askpass" run_install "$S/out" "${APP_ARGS[@]}"
expect_line "libmpv-app: o auxiliar recebe o motivo" "$S/log/calls" '^askpass instalar a libmpv'
expect_line "libmpv-app: pacote pelo sudo -n" "$S/log/calls" '^sudo -n timeout -k 10 900 apt-get install -y libmpv2$'
expect_no "libmpv-app: instalada não vira falta" "$S/out" 'a libmpv não instalou'

# --- Caso: o pacote da libmpv falha: só avisa, com o comando, e a instalação vai até o fim ---
new_sandbox libmpv-falha
echo 'apt-get install -y libmpv2' > "$S/libmpv-cmd"
fake sudo "$SUDO_APP"; fake apt-get 'exit 100'; askpass_says 'echo s3nha-certa'
TEST_ASKPASS="$B/askpass" run_install "$S/out" "${APP_ARGS[@]}"
expect_line "libmpv-falha: falta com o comando" "$S/out" 'a libmpv não instalou .*sudo apt-get install -y libmpv2'
expect_line "libmpv-falha: chega ao fim" "$S/out" '^##HANGAR-FIM## '

# --- Caso: o --update não instala a libmpv, nem pelo sudo nem pelo Homebrew do macOS ---
new_sandbox libmpv-update
run_install "$S/out" "${APP_ARGS[@]}"
echo 'apt-get install -y libmpv2' > "$S/libmpv-cmd"
fake sudo "$SUDO_APP"; fake apt-get 'exit 0'; askpass_says 'echo s3nha-certa'
TEST_ASKPASS="$B/askpass" run_install "$S/out2" "${APP_ARGS[@]}" --update
expect_no "libmpv-update: não pede senha" "$S/log/calls" '^askpass instalar a libmpv'
expect_no "libmpv-update: não roda o pacote" "$S/log/calls" 'libmpv2'
expect_line "libmpv-update: o script recebe a ordem de não instalar" "$S/log/scripts" 'install-libmpv\.sh +sem_instalar=1$'

# --- Caso: sudo que aceita a senha mas não a guarda: não manda a senha ao comando ---
new_sandbox sem-cache
rm -f "$B/tmux"; fake apt-get 'exit 0'; askpass_says 'echo s3nha-certa'
fake sudo 'if [ "$1" = -n ]; then echo "sudo: a password is required" >&2; exit 1; fi
IFS= read -r pw || pw=; [ "$pw" = s3nha-certa ] || exit 1; [ "$4" = -v ] && exit 0; shift 3; "$@"'
TEST_ASKPASS="$B/askpass" run_install "$S/out" "${APP_ARGS[@]}"
expect_no "sem-cache: o comando não roda" "$S/log/calls" '^apt-get '
expect_line "sem-cache: diz a causa" "$S/out" 'não a guarda entre comandos'
if before "$S/out" '^##HANGAR-ERRO## sem-sudo$' '^##HANGAR-FALHA## faltam: tmux'; then pass "sem-cache: ERRO antes da FALHA"; else flunk "sem-cache: ERRO antes da FALHA" "$S/out"; fi

# --- Caso: --app rodado à mão, sem HANGAR_ASKPASS: não é senha cancelada ---
new_sandbox sem-askpass
rm -f "$B/tmux"; fake apt-get 'exit 0'; fake sudo "$SUDO_APP"
run_install "$S/out" "${APP_ARGS[@]}"
expect_no "sem-askpass: o sudo -S nem é chamado" "$S/log/calls" '^sudo -S'
expect_no "sem-askpass: nenhum código de senha" "$S/out" '^##HANGAR-ERRO## (senha-cancelada|sem-sudo)'
expect_eq "sem-askpass: FIM falhou" "$(last_line "$S/out")" '##HANGAR-FIM## falhou'

# --- Caso: credencial já guardada: o auxiliar nem é chamado ---
new_sandbox credencial
rm -f "$B/tmux"; apt_installs_tmux; fake sudo "$SUDO_EXEC"; askpass_says 'echo s3nha-certa'
TEST_ASKPASS="$B/askpass" run_install "$S/out" "${APP_ARGS[@]}"
expect_line "credencial: o pacote vai pelo sudo -n" "$S/log/calls" '^sudo -n timeout -k 10 900 env DEBIAN_FRONTEND=noninteractive apt-get install -y -o DPkg::Lock::Timeout=120 tmux$'
expect_no "credencial: sem pedido de senha" "$S/log/calls" '^askpass '

# --- Caso: fora do --app o sudo é o de sempre ---
new_sandbox sudo-terminal
rm -f "$B/tmux"; apt_installs_tmux; fake sudo "$SUDO_EXEC"; askpass_says 'echo s3nha-certa'
TEST_ASKPASS="$B/askpass" run_install "$S/out" --yes --tailscale=nao --no-frontend
expect_line "sudo-terminal: sudo direto" "$S/log/calls" '^sudo timeout --foreground -k 10 900 env DEBIAN_FRONTEND=noninteractive apt-get install -y -o DPkg::Lock::Timeout=120 tmux$'
expect_no "sudo-terminal: sem auxiliar" "$S/log/calls" '^askpass '

# --- Caso: Tailscale — login pela app_sudo, link do login e HTTPS desligado ---
new_sandbox tailscale
fake sudo "$SUDO_APP"; askpass_says 'echo s3nha-certa'
cat > "$B/tailscale" <<EOF
#!/bin/sh
echo "tailscale \$*" >> "$S/log/calls"
case "\$1" in
  status)
    if [ "\$2" = --json ]; then echo '{"Self":{"DNSName":"pc.tail1.ts.net."}}'; exit 0; fi
    [ -f "$S/ts-logado" ] && exit 0
    exit 1 ;;
  up)
    echo 'To authenticate, visit:' >&2
    printf '\n\thttps://login.tailscale.com/a/abc123\n\n' >&2
    touch "$S/ts-logado"; exit 0 ;;
  serve)
    echo 'Serve is not enabled on your tailnet. HTTPS certificates are disabled.' >&2
    exit 1 ;;
esac
exit 0
EOF
chmod +x "$B/tailscale"
TEST_ASKPASS="$B/askpass" run_install "$S/out" --app --tailscale=sim --sem-nativo --no-frontend
expect_line "tailscale: link do login" "$S/out" '^##HANGAR-LINK## tailscale-login https://login\.tailscale\.com/a/abc123$'
expect_line "tailscale: motivo do login" "$S/log/calls" '^askpass entrar na conta Tailscale$'
expect_line "tailscale: login pelo sudo -n" "$S/log/calls" '^sudo -n timeout -k 10 300 (.*/)?tailscale up$'
expect_line "tailscale: conta conectada" "$S/out" '^##HANGAR-ITEM## tailscale-conta ok '
expect_line "tailscale: HTTPS vira pendência" "$S/out" '^##HANGAR-PENDENCIA## tailscale-https '
expect_line "tailscale: etapa pendente" "$S/out" '^##HANGAR-PASSO## tailscale pendente$'
expect_eq "tailscale: FIM pendente" "$(last_line "$S/out")" '##HANGAR-FIM## pendente'

# --- Caso: o script da Tailscale roda inteiro como administrador ---
new_sandbox ts-instala
fake sudo "$SUDO_APP"; askpass_says 'echo s3nha-certa'
fake curl 'echo "echo instalador-da-tailscale"'
TEST_ASKPASS="$B/askpass" run_install "$S/out" --app --tailscale=sim --sem-nativo --no-frontend
expect_line "ts-instala: sh -c pelo sudo -n, com prazo" "$S/log/calls" '^sudo -n timeout -k 10 600 sh -c curl -fsSL --speed-limit 1024 --speed-time 60 https://tailscale\.com/install\.sh \| sh$'
expect_line "ts-instala: o script rodou" "$S/out" '^instalador-da-tailscale$'
expect_line "ts-instala: sem o comando, item falhou" "$S/out" '^##HANGAR-ITEM## tailscale falhou Tailscale$'

# --- Caso: o serve imprime o link do HTTPS e fica esperando: sai em 60 s com o link e a pendência ---
new_sandbox serve-espera
fake sudo "$SUDO_APP"; askpass_says 'echo s3nha-certa'
cat > "$B/tailscale" <<EOF
#!/bin/sh
echo "tailscale \$*" >> "$S/log/calls"
case "\$1" in
  status) [ "\$2" = --json ] && echo '{"Self":{"DNSName":"pc.tail1.ts.net."}}'; exit 0 ;;
  serve)
    [ "\$2" = status ] && exit 1
    echo 'Serve is not enabled on your tailnet.'
    echo 'To enable, visit:'
    echo '         https://login.tailscale.com/f/serve?node=abc123'
    sleep 300 ;;
esac
exit 0
EOF
chmod +x "$B/tailscale"
inicio=$SECONDS
TEST_ASKPASS="$B/askpass" run_install "$S/out" --app --tailscale=sim --sem-nativo --no-frontend
dur=$((SECONDS - inicio))
expect_line "serve-espera: serve com prazo de 60 s" "$S/log/calls" '^sudo -n timeout -k 10 60 (.*/)?tailscale serve --bg 8765$'
expect_line "serve-espera: link do HTTPS" "$S/out" '^##HANGAR-LINK## tailscale-https https://login\.tailscale\.com/f/serve\?node=abc123$'
expect_line "serve-espera: marca de vida enquanto espera" "$S/out" '^##HANGAR-VIVO## tailscale-https$'
if before "$S/out" '^##HANGAR-LINK## tailscale-https ' '^##HANGAR-VIVO## tailscale-https$'; then pass "serve-espera: link sai na hora"; else flunk "serve-espera: link sai na hora" "$S/out"; fi
expect_line "serve-espera: pendência com o link" "$S/out" '^##HANGAR-PENDENCIA## tailscale-https .*https://login\.tailscale\.com/f/serve\?node=abc123'
expect_line "serve-espera: etapa pendente" "$S/out" '^##HANGAR-PASSO## tailscale pendente$'
expect_eq "serve-espera: FIM pendente" "$(last_line "$S/out")" '##HANGAR-FIM## pendente'
expect_no "serve-espera: nenhum endereço público gravado" "$R/backend/.env" '^CP_PUBLIC_URL='
if [ "$dur" -lt 100 ]; then pass "serve-espera: a etapa sai no prazo ($dur s)"; else flunk "serve-espera: a etapa sai no prazo ($dur s)" "$S/out"; fi

# --- Caso: a prova do serve confere a porta do 443, não só que ele existe ---
for caso in outra-porta mesma-porta; do
  new_sandbox "serve-$caso"
  fake sudo "$SUDO_APP"; askpass_says 'echo s3nha-certa'
  porta=9999; [ "$caso" = mesma-porta ] && porta=8765
  cat > "$B/tailscale" <<EOF
#!/bin/sh
echo "tailscale \$*" >> "$S/log/calls"
case "\$1 \$2" in
  "status --json") echo '{"Self":{"DNSName":"pc.tail1.ts.net."}}' ;;
  "serve status") echo '{"TCP":{"443":{"HTTPS":true}},"Web":{"pc.tail1.ts.net:10000":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:8765"}}},"pc.tail1.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:$porta"}}}}}' ;;
esac
exit 0
EOF
  chmod +x "$B/tailscale"
  TEST_ASKPASS="$B/askpass" run_install "$S/out" --app --tailscale=sim --sem-nativo --no-frontend
done
expect_line "serve-mesma-porta: endereço gravado" "$ROOT/serve-mesma-porta/repo/backend/.env" '^CP_PUBLIC_URL=https://maquina\.tail\.ts\.net$'
expect_line "serve-mesma-porta: HTTPS ok" "$ROOT/serve-mesma-porta/out" '^##HANGAR-ITEM## tailscale-https ok '
expect_no "serve-outra-porta: endereço não gravado" "$ROOT/serve-outra-porta/repo/backend/.env" '^CP_PUBLIC_URL='
expect_line "serve-outra-porta: pendência diz a porta" "$ROOT/serve-outra-porta/out" '^##HANGAR-PENDENCIA## outro .*não aponta para a porta 8765'
expect_line "serve-outra-porta: HTTPS pendente" "$ROOT/serve-outra-porta/out" '^##HANGAR-ITEM## tailscale-https pendente '

# --- Caso: tailscale status sem resposta: tailscale-prazo uma vez, sem tentar o login ---
new_sandbox ts-status-parado
fake sudo "$SUDO_APP"; askpass_says 'echo s3nha-certa'
fake tailscale 'case "$1" in status) exec sleep 300 ;; esac; exit 0'
TEST_ASKPASS="$B/askpass" run_install "$S/out" --app --tailscale=sim --sem-nativo --no-frontend
expect_eq "ts-status-parado: tailscale-prazo uma vez só" "$(grep -ac '^##HANGAR-PENDENCIA## tailscale-prazo ' "$S/out")" 1
expect_no "ts-status-parado: não vira falta de login" "$S/out" '^##HANGAR-PENDENCIA## tailscale-login '
expect_no "ts-status-parado: não tenta o tailscale up" "$S/log/calls" '^(sudo -n timeout -k 10 300 )?tailscale up'
expect_no "ts-status-parado: publicar não espera o status de novo" "$S/log/calls" '^tailscale status --json'
expect_line "ts-status-parado: item tailscale pendente" "$S/out" '^##HANGAR-ITEM## tailscale pendente Tailscale$'
expect_eq "ts-status-parado: FIM pendente" "$(last_line "$S/out")" '##HANGAR-FIM## pendente'
expect_no "ts-status-parado: não roda o set --operator" "$S/log/calls" 'tailscale set '

# --- Caso: tailscale set --operator que não volta: prazo de 15 s e tailscale-prazo ---
new_sandbox ts-operador-parado
fake sudo "$SUDO_APP"; askpass_says 'echo s3nha-certa'
fake tailscale 'case "$1 $2" in "status --json") echo "{\"Self\":{\"DNSName\":\"pc.tail1.ts.net.\"}}" ;; "serve status") echo "{\"Web\":{\"pc.tail1.ts.net:443\":{\"Handlers\":{\"/\":{\"Proxy\":\"http://127.0.0.1:8765\"}}}}}" ;; "set "*) exec sleep 300 ;; esac; exit 0'
inicio=$SECONDS
TEST_ASKPASS="$B/askpass" run_install "$S/out" --app --tailscale=sim --sem-nativo --no-frontend
dur=$((SECONDS - inicio))
expect_line "ts-operador-parado: set --operator com prazo de 15 s" "$S/log/calls" '^sudo -n timeout -k 10 15 (.*/)?tailscale set --operator='
expect_line "ts-operador-parado: pendência tailscale-prazo" "$S/out" '^##HANGAR-PENDENCIA## tailscale-prazo .*set --operator'
expect_line "ts-operador-parado: etapa pendente" "$S/out" '^##HANGAR-PASSO## tailscale pendente$'
expect_eq "ts-operador-parado: FIM pendente" "$(last_line "$S/out")" '##HANGAR-FIM## pendente'
if [ "$dur" -lt 100 ]; then pass "ts-operador-parado: a etapa sai no prazo ($dur s)"; else flunk "ts-operador-parado: a etapa sai no prazo ($dur s)" "$S/out"; fi

# --- Caso: login que não conclui: a pendência tailscale-login sai uma vez, não de novo ao publicar ---
new_sandbox ts-login-uma-vez
fake sudo "$SUDO_APP"; askpass_says 'echo s3nha-certa'
fake tailscale 'case "$1" in status|up) exit 1 ;; esac; exit 0'
: > "$S/server-fails-tailscale-dns-name"
TEST_ASKPASS="$B/askpass" run_install "$S/out" --app --tailscale=sim --sem-nativo --no-frontend
expect_line "ts-login-uma-vez: tentou o login" "$S/log/calls" '^tailscale up'
expect_eq "ts-login-uma-vez: tailscale-login uma vez só" "$(grep -ac '^##HANGAR-PENDENCIA## tailscale-login ' "$S/out")" 1
expect_eq "ts-login-uma-vez: FIM pendente" "$(last_line "$S/out")" '##HANGAR-FIM## pendente'

# --- Caso: serve calado que estoura os 60 s: tailscale-https, como no Windows ---
new_sandbox serve-calado
fake sudo "$SUDO_APP"; askpass_says 'echo s3nha-certa'
fake tailscale 'case "$1 $2" in "status --json") echo "{\"Self\":{\"DNSName\":\"pc.tail1.ts.net.\"}}" ;; "serve --bg") exec sleep 300 ;; "serve status") exit 1 ;; esac; exit 0'
TEST_ASKPASS="$B/askpass" run_install "$S/out" --app --tailscale=sim --sem-nativo --no-frontend
expect_line "serve-calado: pendência tailscale-https" "$S/out" '^##HANGAR-PENDENCIA## tailscale-https .*foi parado em 60 s'
expect_no "serve-calado: sem tailscale-prazo" "$S/out" '^##HANGAR-PENDENCIA## tailscale-prazo '
expect_line "serve-calado: HTTPS pendente" "$S/out" '^##HANGAR-ITEM## tailscale-https pendente '

# --- Caso: falha essencial com a etapa tailscale aberta: ela fecha, não fica em "fazendo" ---
new_sandbox ts-etapa-aberta
rm -f "$B/tmux"; fake tailscale 'exit 0'
run_install "$S/out" --app --tailscale=sim --sem-nativo --no-frontend
expect_line "ts-etapa-aberta: preparar falhou" "$S/out" '^##HANGAR-PASSO## preparar falhou$'
expect_eq "ts-etapa-aberta: tailscale termina pendente" "$(grep -a '^##HANGAR-PASSO## tailscale ' "$S/out" | tail -1)" '##HANGAR-PASSO## tailscale pendente'
expect_eq "ts-etapa-aberta: FIM falhou" "$(last_line "$S/out")" '##HANGAR-FIM## falhou'

# --- Caso: saída pelo set -e, fora de um fail: código inesperado com o comando e a linha ---
new_sandbox inesperado
: > "$S/home/.hangar"
run_install "$S/out" "${APP_ARGS[@]}"; rc=$?
expect_eq "inesperado: falha" "$rc" 1
if before "$S/out" '^##HANGAR-ERRO## inesperado$' '^##HANGAR-FALHA## erro inesperado: mkdir -p .* falhou na linha [0-9]+'; then pass "inesperado: ERRO antes da FALHA com o comando"; else flunk "inesperado: ERRO antes da FALHA com o comando" "$S/out"; fi
expect_eq "inesperado: FIM falhou" "$(last_line "$S/out")" '##HANGAR-FIM## falhou'

# --- Caso: sem terminal e sem --tailscale, o acesso de fora fica pelo Connect, sem instalar nada ---
new_sandbox acesso-padrao
run_install "$S/out" --sem-nativo --no-frontend
expect_line "acesso-padrão: assume o Connect" "$S/out" 'fora de casa: o Hangar Connect se liga no app'
expect_line "acesso-padrão: o fim diz onde ligar o Connect" "$S/out" 'Configurações > Máquinas e acesso > Connect'
expect_no "acesso-padrão: a Tailscale não é chamada" "$S/log/calls" '^(tailscale|sudo) '
# O --yes sem terminal também fica no Connect (com terminal ele pergunta, como o -Sim do Windows).
new_sandbox acesso-yes
run_install "$S/out" --yes --sem-nativo --no-frontend
expect_line "acesso-yes: sem terminal assume o Connect" "$S/out" 'fora de casa: o Hangar Connect se liga no app'
expect_no "acesso-yes: a Tailscale não é chamada" "$S/log/calls" '^(tailscale|sudo) '

# --- Caso: --help lista as flags do parser e não instala nada ---
new_sandbox ajuda
run_install "$S/out" --help; rc=$?
expect_eq "ajuda: sai 0" "$rc" 0
expect_no "ajuda: não é flag desconhecida" "$S/out" 'flag desconhecida'
for f in '--yes\|-y' '--check' '--agentes=' '--tailscale=sim\|--tailscale=nao' '--no-hangar-send\|--no-cp-send' '--no-frontend' '--help\|-h'; do
  expect_line "ajuda: lista $f" "$S/out" "^  $f"
done
expect_no "ajuda: sem o padrão de erro" "$S/out" '--tailscale=\*'
[ -e "$S/home/.hangar" ] && flunk "ajuda: nada escrito" || pass "ajuda: nada escrito"

# --- Caso: segunda rodada sem terminal acha o Claude que a primeira pôs em ~/.local/bin ---
new_sandbox local-bin
local_bin_box
run_install "$S/out" --tailscale=nao --sem-nativo --no-frontend
expect_no "local-bin: acha o claude" "$S/out" 'faltam: Claude Code|Claude Code continua faltando'
expect_no "local-bin: o tmux do sistema vem antes" "$S/log/calls" '^tmux-do-local-bin'

# --- Caso: linger já ligado: nenhuma dica de enable-linger; resumo numerado em sequência ---
new_sandbox linger-sim
fake loginctl 'echo Linger=yes'
run_install "$S/out" "${APP_ARGS[@]}"
expect_no "linger-sim: sem dica de linger" "$S/out" 'enable-linger'
new_sandbox linger-nao
fake loginctl 'echo Linger=no'
run_install "$S/out" "${APP_ARGS[@]}"
expect_line "linger-nao: dica no 7/8" "$S/out" 'Pra sobreviver a logout/reboot também: loginctl enable-linger'
expect_line "linger-nao: dica é o item 3 do resumo" "$S/out" '^   3\. Para o Hangar subir mesmo sem você logar'
expect_no "linger-nao: sem item 4" "$S/out" '^   4\. '

# --- Caso: a release ainda não tem o app deste sistema (install-native.sh sai 3) ---
# Com o app instalado ele continua e não há pendência; sem app a falta segue pendente.
if [ "$(uname -s)-$(uname -m)" = Linux-x86_64 ]; then
  for caso in com-app sem-app; do
    new_sandbox "nativo-sem-build-$caso"
    printf '#!/bin/sh\necho "$0 $*" >> "%s/log/scripts"\nexit 3\n' "$S" > "$R/scripts/install-native.sh"
    [ "$caso" = com-app ] && mkdir -p "$S/home/.local/bin" && : > "$S/home/.local/bin/hangar-native"
    run_install "$S/out" --app --tailscale=nao --no-frontend
    expect_line "nativo-sem-build-$caso: rodou o install-native" "$S/log/scripts" 'install-native'
  done
  expect_line "nativo-sem-build-com-app: app ok" "$ROOT/nativo-sem-build-com-app/out" '^##HANGAR-ITEM## nativo ok '
  expect_no "nativo-sem-build-com-app: sem pendência do app" "$ROOT/nativo-sem-build-com-app/out" '^##HANGAR-ITEM## nativo pendente'
  expect_line "nativo-sem-build-com-app: aviso para o Atualizar" "$ROOT/nativo-sem-build-com-app/out" '^##HANGAR-AVISO## a release ainda nao tem o app nativo'
  expect_line "nativo-sem-build-sem-app: app pendente" "$ROOT/nativo-sem-build-sem-app/out" '^##HANGAR-ITEM## nativo pendente'
fi

# --- fim dos casos ---
if [ "$fail" = 0 ]; then echo "tudo ok"; else echo "houve falha"; fi
exit "$fail"
