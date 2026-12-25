#!/usr/bin/env bash
# Testa o install.sh em modo pacote (a pasta tem manifest.json e não tem .git), sem instalar nada:
# a sandbox do test-install-app.sh, sem uv, sem npm e sem Python; o hangar-server do pacote é um
# falso que registra as chamadas.
#
#   ./scripts/test-install-pacote.sh
set -uo pipefail

# shellcheck source=scripts/test-install-app.sh
source "$(dirname "${BASH_SOURCE[0]}")/test-install-app.sh" --lib
trap 'rm -rf "$ROOT"' EXIT

# pacote_sandbox <nome>: a sandbox vira uma versão extraída do pacote.
KEY=$(printf 'a%.0s' $(seq 64))
pacote_sandbox() {
  new_sandbox "$1"
  printf '{\n  "channel": "latest",\n  "commit": "c",\n  "dist_key": "%s",\n  "version": "0.1.0.42"\n}\n' "$KEY" > "$R/manifest.json"
  rm -rf "$R/frontend"
  # A tela da chave, como o install-package a deixa.
  mkdir -p "$S/home/.hangar/ui/$KEY" && : > "$S/home/.hangar/ui/$KEY/index.html"
  # O hangar-server do pacote: registra os argumentos; a marca dos passos avisa um malformado e falha
  # com $S/mark-fails; `$S/server-fails-<subcomando>` faz os outros falharem.
  mkdir -p "$R/bin"
  cat > "$R/bin/hangar-server" <<EOF
#!/bin/sh
echo "\$*" >> "$S/log/server"
case "\$1" in
  install-package) echo "aviso: passo malformado ignorado: torto.md"; [ ! -e "$S/mark-fails" ] ;;
  install-token) [ ! -e "$S/server-fails-install-token" ] && echo $(printf 'd%.0s' $(seq 48)) ;;
  *) [ ! -e "$S/server-fails-\$1" ] ;;
esac
EOF
  chmod +x "$R/bin/hangar-server"
  cp "$REPO/scripts/hangar-doctor" "$REPO/scripts/hangar-server-command" "$REPO/scripts/hangar-server-lookup" "$R/scripts/"
  mkdir -p "$S/home/.hangar"
  ln -s "$R" "$S/home/.hangar/current"
  fake node 'case "$1" in --version) echo v22.0.0 ;; esac; exit 0'
  fake npm 'exit 0'
}

# --- Caso: instalação nova pelo assistente, sem git, uv, npm nem python3 na máquina ---
pacote_sandbox novo
mkdir -p "$S/home/.hangar" && : > "$S/home/.hangar/fresh-package"
TEST_FRESH=1 TEST_TOKEN='segredo-do-app-123' run_install "$S/out" --app --tailscale=nao --sem-nativo; rc=$?
expect_eq "novo: sai 0" "$rc" 0
expect_eq "novo: FIM ok" "$(last_line "$S/out")" '##HANGAR-FIM## ok'
expect_line "novo: senha em ~/.hangar/config/.env" "$S/home/.hangar/config/.env" '^CP_AUTH_TOKEN=segredo-do-app-123$'
[ -e "$R/backend/.env" ] && flunk "novo: nada gravado no backend/.env da versão" || pass "novo: nada gravado no backend/.env da versão"
expect_eq "novo: config só do usuário" "$(stat -c %a "$S/home/.hangar/config")" 700
expect_no "novo: nenhum uv" "$S/out" 'uv: (command )?not found|uv sync'
expect_no "novo: nenhum npm" "$S/log/calls" '^npm '
expect_no "novo: nenhum git" "$S/log/calls" '^git '
expect_no "novo: nenhum Python" "$S/log/calls" '^(python3|uv) '
expect_line "novo: push pelo hangar-server do pacote" "$S/log/server" '^vapid-setup$'
expect_line "novo: fumaça pelo hangar-server do pacote" "$S/log/server" '^install-token$'
expect_line "novo: frase da fumaça" "$S/out" 'o hangar-server executa nesta máquina'
expect_line "novo: tela web desligada por padrão" "$S/out" 'tela web desligada'
expect_line "novo: binários do pacote" "$S/out" 'hangar-server e hangar-cano: vieram no pacote'
expect_line "novo: serviço sem --backend-only" "$S/log/scripts" 'services-setup.sh $'
expect_line "novo: hangar-send e skills" "$S/log/scripts" '^\./scripts/install-hangar-send\.sh'
expect_eq "novo: passos marcados no fim, pelo hangar-server do pacote" "$(tail -n 1 "$S/log/server" 2>/dev/null)" 'install-package --mark-steps'
expect_line "novo: passo malformado aparece" "$S/out" 'passo malformado ignorado: torto.md'
before "$S/out" 'o hangar-server executa' 'passo malformado' && pass "novo: marca depois da fumaça" || flunk "novo: marca depois da fumaça" "$S/out"
[ -e "$S/home/.hangar/fresh-package" ] && flunk "novo: marcador de instalação nova apagado" "$S/out" || pass "novo: marcador de instalação nova apagado"
expect_no "novo: sem hook de git pull" "$S/out" 'sem .git|hook de atualização'
[ -e "$S/home/.hangar/cache/install-bin/python3" ] && flunk "novo: nenhum atalho python3 criado" || pass "novo: nenhum atalho python3 criado"
expect_eq "novo: .env só do dono" "$(stat -c %a "$S/home/.hangar/config/.env")" 600

# fnm_box <nome> [falha]: pacote sem Node, e o curl falso serve o instalador do fnm, que exige o unzip
# como o de verdade. O fnm põe node e npm só em aliases/default/bin.
fnm_box() {
  pacote_sandbox "$1"
  rm -f "$B/node" "$B/npm"
  cat > "$S/fnm" <<'EOF'
#!/bin/sh
d="$HOME/.local/share/fnm/aliases/default/bin"
mkdir -p "$d"
printf '#!/bin/sh\necho v22.0.0\n' > "$d/node"; printf '#!/bin/sh\nexit 0\n' > "$d/npm"
chmod +x "$d/node" "$d/npm"
EOF
  chmod +x "$S/fnm"
  if [ "${2:-}" = falha ]; then
    echo "echo 'fnm: causa real da falha'; exit 1" > "$S/fnm-install"
  else
    printf '%s\n' "command -v unzip >/dev/null || { echo 'Checking availability of unzip... Missing!'; exit 1; }" \
      "mkdir -p \"\$HOME/.local/share/fnm\" && cp \"$S/fnm\" \"\$HOME/.local/share/fnm/fnm\"" > "$S/fnm-install"
  fi
  fake curl "case \"\$*\" in *fnm.vercel.app*) cat \"$S/fnm-install\" ;; *) exit 22 ;; esac"
}

# --- Caso: o Node que o fnm acabou de instalar é achado sem o .bashrc ---
fnm_box fnm-path
fake unzip 'exit 0'
run_install "$S/out" --app --tailscale=nao --sem-nativo; rc=$?
expect_eq "fnm-path: sai 0" "$rc" 0
expect_line "fnm-path: Node instalado" "$S/out" 'Node 20\+ instalado'
expect_no "fnm-path: não diz que falta" "$S/out" 'Node 20\+ continua faltando'

# --- Caso: sem unzip o instalador do fnm não roda: o unzip entra como dependência do sistema ---
fnm_box sem-unzip
fake sudo "$SUDO_EXEC"
cat > "$B/apt-get" <<EOF
#!/bin/sh
echo "apt-get \$*" >> "$S/log/calls"
printf '#!/bin/sh\nexit 0\n' > "$B/unzip"; chmod +x "$B/unzip"
EOF
chmod +x "$B/apt-get"
run_install "$S/out" --app --tailscale=nao --sem-nativo; rc=$?
expect_line "sem-unzip: pede o unzip ao sistema" "$S/log/calls" '^sudo -n timeout -k 10 900 env DEBIAN_FRONTEND=noninteractive apt-get install -y -o DPkg::Lock::Timeout=120 unzip$'
expect_eq "sem-unzip: sai 0" "$rc" 0
before "$S/log/calls" 'apt-get install -y -o DPkg::Lock::Timeout=120 unzip' 'fnm\.vercel\.app' && pass "sem-unzip: unzip antes do fnm" || flunk "sem-unzip: unzip antes do fnm" "$S/log/calls"

# --- Caso: o instalador do fnm falhou: a saída dele fica no log ---
fnm_box fnm-falha falha
fake unzip 'exit 0'
run_install "$S/out" --app --tailscale=nao --sem-nativo; rc=$?
expect_eq "fnm-falha: sai 1" "$rc" 1
expect_line "fnm-falha: causa no log" "$S/home/.hangar/logs/privado/install.log" 'fnm: causa real da falha'

# --- Caso: --yes sem git: a persistência de sessões é pulada com nota, sem pendência ---
pacote_sandbox sem-git
printf '#!/bin/sh\necho "$0 $*" >> "%s/log/scripts"\ncommand -v git >/dev/null || { echo "git not found" >&2; exit 1; }\n' "$S" > "$R/scripts/tmux-persist-setup.sh"
fake sudo "$SUDO_EXEC"
run_install "$S/out" --yes --tailscale=nao --sem-nativo; rc=$?
expect_eq "sem-git: sai 0" "$rc" 0
expect_no "sem-git: persistência não roda" "$S/log/scripts" 'tmux-persist-setup'
expect_line "sem-git: diz que precisa do git" "$S/out" 'persistência de sessões.*precisa do git'
expect_no "sem-git: sem pendência" "$S/out" 'persistência de sessões não instalou'

# --- Caso: --yes com git: a persistência roda como hoje ---
pacote_sandbox com-git
echo '{"web_ui": true}' > "$S/home/.hangar/web-ui.json"
fake git 'exit 0'
fake sudo "$SUDO_EXEC"
run_install "$S/out" --yes --tailscale=nao --sem-nativo
expect_line "com-git: persistência roda" "$S/log/scripts" 'tmux-persist-setup'
expect_line "com-git: tela web ligada vem pronta" "$S/out" 'a tela vem pronta com o pacote'

# --- Caso: rodou de novo numa instalação que já existia: nenhum passo marcado, e diz por quê ---
pacote_sandbox de-novo
run_install "$S/out" --app --tailscale=nao --sem-nativo; rc=$?
expect_eq "de-novo: sai 0" "$rc" 0
expect_no "de-novo: nada marcado" "$S/log/server" '^install-package'
expect_line "de-novo: diz que os pendentes ficam para o Atualizar" "$S/out" 'nenhum passo de atualização marcado.*Atualizar'

# --- Caso: segunda rodada sem terminal acha o Claude que a primeira pôs em ~/.local/bin ---
pacote_sandbox local-bin
local_bin_box
run_install "$S/out" --tailscale=nao --sem-nativo
expect_no "local-bin: acha o claude" "$S/out" 'faltam: Claude Code|Claude Code continua faltando'
expect_no "local-bin: o tmux do sistema vem antes" "$S/log/calls" '^tmux-do-local-bin'

# --- Caso: tela web ligada e a da chave do pacote não veio: pendência, não "vem pronta" ---
pacote_sandbox sem-tela
rm -rf "$S/home/.hangar/ui"; echo '{"web_ui": true}' > "$S/home/.hangar/web-ui.json"
run_install "$S/out" --app --tailscale=nao --sem-nativo; rc=$?
expect_eq "sem-tela: sai 1" "$rc" 1
expect_no "sem-tela: não diz que vem pronta" "$S/out" 'a tela vem pronta'
expect_line "sem-tela: pendência com a chave" "$S/out" "^##HANGAR-PENDENCIA## .*tela web.*$KEY"
expect_eq "sem-tela: FIM pendente" "$(last_line "$S/out")" '##HANGAR-FIM## pendente'

# --- Caso: tela web desligada nesta máquina: a falta da pasta não é problema ---
pacote_sandbox tela-desligada
rm -rf "$S/home/.hangar/ui"; echo '{"web_ui": false}' > "$S/home/.hangar/web-ui.json"
run_install "$S/out" --app --tailscale=nao --sem-nativo; rc=$?
expect_eq "tela-desligada: sai 0" "$rc" 0
expect_line "tela-desligada: diz que está desligada" "$S/out" 'tela web desligada'
expect_no "tela-desligada: sem pendência" "$S/out" '^##HANGAR-PENDENCIA##'

# --- Caso: a marca dos passos falhou: pendência ---
pacote_sandbox marca-falha
: > "$S/mark-fails"
mkdir -p "$S/home/.hangar" && : > "$S/home/.hangar/fresh-package"
TEST_FRESH=1 run_install "$S/out" --app --tailscale=nao --sem-nativo; rc=$?
expect_eq "marca-falha: sai 1" "$rc" 1
[ -e "$S/home/.hangar/fresh-package" ] && pass "marca-falha: marcador fica para a próxima" || flunk "marca-falha: marcador fica para a próxima" "$S/out"
expect_line "marca-falha: pendência" "$S/out" '^##HANGAR-PENDENCIA## .*passos de atualização'

# --- Caso: a instalação parou antes do fim: nenhum passo marcado ---
pacote_sandbox falha-cedo
fake tmux 'exit 1'
TEST_FRESH=1 run_install "$S/out" --app --tailscale=nao --sem-nativo; rc=$?
expect_eq "falha-cedo: sai 1" "$rc" 1
expect_no "falha-cedo: nada marcado" "$S/log/server" '^install-package'

# --- Caso: o hangar-server do pacote não executa: a fumaça para antes de marcar ---
pacote_sandbox fumaca-falha
: > "$S/server-fails-install-token"
mkdir -p "$S/home/.hangar" && : > "$S/home/.hangar/fresh-package"
TEST_FRESH=1 run_install "$S/out" --app --tailscale=nao --sem-nativo; rc=$?
expect_eq "fumaça-falha: sai 1" "$rc" 1
expect_line "fumaça-falha: diz que o hangar-server não executa" "$S/out" '^##HANGAR-FALHA## o hangar-server não executa nesta máquina'
expect_no "fumaça-falha: nada marcado" "$S/log/server" '^install-package'
[ -e "$S/home/.hangar/fresh-package" ] && pass "fumaça-falha: marcador fica" || flunk "fumaça-falha: marcador fica" "$S/out"

# --- Caso: as chaves do push não saíram: pendência com o comando do pacote ---
pacote_sandbox vapid-falha
: > "$S/server-fails-vapid-setup"
run_install "$S/out" --app --tailscale=nao --sem-nativo; rc=$?
expect_line "vapid-falha: pendência push" "$S/out" '^##HANGAR-PENDENCIA## push .*current/bin/hangar-server vapid-setup$'

# --- Caso: passo da atualização, com o `current` ainda na versão anterior sem os subcomandos novos ---
pacote_sandbox atualiza
OLD="$ROOT/atualiza/versao-anterior"
mkdir -p "$OLD/bin"
printf '#!/bin/sh\necho "$*" >> "%s/log/old-server"\necho "hangar-server: subcomando desconhecido: $1" >&2\nexit 2\n' "$S" > "$OLD/bin/hangar-server"
chmod +x "$OLD/bin/hangar-server"
rm "$S/home/.hangar/current" && ln -s "$OLD" "$S/home/.hangar/current"
run_install "$S/out" --update --tailscale=nao --sem-nativo; rc=$?
expect_line "atualiza: push pelo binário da versão nova" "$S/log/server" '^vapid-setup$'
[ -e "$S/log/old-server" ] && flunk "atualiza: o binário da versão anterior não é chamado" "$S/log/old-server" \
  || pass "atualiza: o binário da versão anterior não é chamado"
expect_no "atualiza: sem pendência do push" "$S/out" 'PENDENCIA## push'

# --- install-native.sh: a primeira conexão do app leva a senha de ~/.hangar/config/.env ---
# native_box <nome>: N (cópia do Hangar com o install-native.sh de verdade), H (HOME) e NREL (a release falsa).
native_box() {
  N="$ROOT/$1/hangar"; H="$ROOT/$1/home"; NREL="$ROOT/$1/rel"
  mkdir -p "$N/scripts" "$N/backend" "$H" "$NREL/pkg"
  cp "$REPO/scripts/install-native.sh" "$N/scripts/"
  printf '#!/bin/sh\nexit 0\n' > "$N/scripts/install-chromium.sh"; chmod +x "$N/scripts/install-chromium.sh"
  printf '#!/bin/sh\nexit 0\n' > "$N/scripts/install-libmpv.sh"; chmod +x "$N/scripts/install-libmpv.sh"
  printf '#!/bin/sh\nmkdir -p "$HOME/.local/bin" && printf "#!/bin/sh\\n" > "$HOME/.local/bin/hangar-native" && chmod +x "$HOME/.local/bin/hangar-native"\n' > "$NREL/pkg/install-linux.sh"
  chmod +x "$NREL/pkg/install-linux.sh"
  tar -czf "$NREL/Hangar-linux-x86_64.tar.gz" -C "$NREL/pkg" install-linux.sh
  printf '{"version": "1.2.3", "files": {"Hangar-linux-x86_64.tar.gz": "%s"}}\n' \
    "$(sha256sum "$NREL/Hangar-linux-x86_64.tar.gz" | cut -d' ' -f1)" > "$NREL/native-latest.json"
}
run_native() { env -i HOME="$H" PATH=/usr/bin:/bin HANGAR_NATIVE_UPDATE_URL="file://$NREL" "$N/scripts/install-native.sh" > "$1" 2>&1; }
if [ "$(uname -s)-$(uname -m)" = Linux-x86_64 ]; then
  native_box nativo
  mkdir -p "$H/.hangar/config"; printf 'CP_AUTH_TOKEN=tok-do-pacote\nCP_PORT=9876\n' > "$H/.hangar/config/.env"
  run_native "$ROOT/nativo/out"
  expect_line "nativo: conexão com a senha do config" "$H/.config/hangar-native/connection.json" '"address": "http://127.0.0.1:9876", "token": "tok-do-pacote"'

  native_box nativo-sem-senha
  run_native "$ROOT/nativo-sem-senha/out"
  expect_line "nativo-sem-senha: aviso visível" "$ROOT/nativo-sem-senha/out" 'sem a senha do backend'
  [ -e "$H/.config/hangar-native/connection.json" ] && flunk "nativo-sem-senha: sem conexão gravada" || pass "nativo-sem-senha: sem conexão gravada"

  # Release sem o build deste sistema (falhou no CI ou ainda não saiu): o app fica e a atualização segue.
  native_box nativo-sem-build
  printf '{"version": "1.2.4", "files": {"Hangar-outro-sistema.zip": "%064d"}}\n' 0 > "$NREL/native-latest.json"
  run_native "$ROOT/nativo-sem-build/out"; rc=$?
  expect_eq "nativo-sem-build: sai 3" "$rc" 3
  expect_line "nativo-sem-build: aviso visível" "$ROOT/nativo-sem-build/out" 'a release 1.2.4 ainda não tem'
  [ -e "$H/.hangar/native/release.json" ] && flunk "nativo-sem-build: nada marcado" "$ROOT/nativo-sem-build/out" || pass "nativo-sem-build: nada marcado"
  # Manifesto ilegível (página de proxy, por exemplo) não passa por release sem o build: é falha.
  native_box nativo-manifesto-ilegivel
  printf '<html>login</html>\n' > "$NREL/native-latest.json"
  run_native "$ROOT/nativo-manifesto-ilegivel/out"; rc=$?
  expect_eq "nativo-manifesto-ilegivel: sai 1" "$rc" 1

  # --licenses: o passo copia as licenças de terceiros desta versão para o app instalado, sem baixar a release.
  native_box nativo-licencas
  mkdir -p "$N/desktop-native/assets/fonts/LICENSES" "$N/desktop-native/licenses" "$H/.local/bin"
  printf 'texto da OFL\n' > "$N/desktop-native/assets/fonts/LICENSES/Teste-OFL.txt"
  printf 'avisos dos crates\n' > "$N/desktop-native/licenses/rust-crates.txt"
  : > "$H/.local/bin/hangar-native"
  env -i HOME="$H" PATH=/usr/bin:/bin HANGAR_NATIVE_UPDATE_URL="file://$NREL/nada" "$N/scripts/install-native.sh" --licenses \
    > "$ROOT/nativo-licencas/out" 2>&1; rc=$?
  expect_eq "nativo-licencas: sai 0" "$rc" 0
  expect_line "nativo-licencas: licença ao lado do app" "$H/.local/share/doc/hangar/fonts/Teste-OFL.txt" '^texto da OFL$'
  expect_line "nativo-licencas: avisos dos crates ao lado do app" "$H/.local/share/doc/hangar/rust-crates.txt" '^avisos dos crates$'
  [ -e "$H/.hangar/native/font-licenses" ] && pass "nativo-licencas: marca do passo" || flunk "nativo-licencas: marca do passo" "$ROOT/nativo-licencas/out"
  [ -e "$H/.hangar/native/third-party-licenses" ] && pass "nativo-licencas: marca do passo de terceiros" || flunk "nativo-licencas: marca do passo de terceiros" "$ROOT/nativo-licencas/out"
  [ -e "$H/.hangar/native/release.json" ] && flunk "nativo-licencas: não reinstala o app" || pass "nativo-licencas: não reinstala o app"

  # Sem app instalado: só a marca, para o passo não segurar a atualização.
  native_box nativo-licencas-sem-app
  mkdir -p "$N/desktop-native/assets/fonts/LICENSES" "$N/desktop-native/licenses"
  printf 'texto da OFL\n' > "$N/desktop-native/assets/fonts/LICENSES/Teste-OFL.txt"
  printf 'avisos dos crates\n' > "$N/desktop-native/licenses/rust-crates.txt"
  env -i HOME="$H" PATH=/usr/bin:/bin HANGAR_NATIVE_UPDATE_URL="file://$NREL/nada" "$N/scripts/install-native.sh" --licenses \
    > "$ROOT/nativo-licencas-sem-app/out" 2>&1; rc=$?
  expect_eq "nativo-licencas-sem-app: sai 0" "$rc" 0
  [ -e "$H/.hangar/native/font-licenses" ] && pass "nativo-licencas-sem-app: marca do passo" || flunk "nativo-licencas-sem-app: marca do passo" "$ROOT/nativo-licencas-sem-app/out"
  [ -e "$H/.hangar/native/third-party-licenses" ] && pass "nativo-licencas-sem-app: marca do passo de terceiros" || flunk "nativo-licencas-sem-app: marca do passo de terceiros" "$ROOT/nativo-licencas-sem-app/out"
  [ -e "$H/.local/share/doc/hangar" ] && flunk "nativo-licencas-sem-app: nada copiado" || pass "nativo-licencas-sem-app: nada copiado"
else
  echo "pulado: install-native.sh só tem pacote de teste para Linux x86_64"
fi

# --- Diagnóstico e pareamento pelo binário do pacote, sem serviço ou Python ---
pacote_sandbox doctor
cp "$REPO/scripts/hangar-doctor" "$REPO/scripts/show-qr.sh" "$R/scripts/"
env -i HOME="$S/home" PATH="$S/sys" "$R/scripts/hangar-doctor" --qr > "$S/out" 2>&1
env -i HOME="$S/home" PATH="$S/sys" "$R/scripts/show-qr.sh" >> "$S/out" 2>&1
expect_line "doctor: pelo binário" "$S/log/server" "^doctor --backend $R/backend --qr$"
expect_line "show-qr: pelo binário e backend explícito" "$S/log/server" "^pairing --backend $R/backend$"
expect_no "diagnóstico e QR não chamam Python" "$S/log/calls" '^python3 '

# --- Caso: --check no pacote confere sem uv e sem gravar, nem marcar passos (mesmo em instalação nova) ---
pacote_sandbox check
mkdir -p "$S/home/.hangar" && : > "$S/home/.hangar/fresh-package"
TEST_FRESH=1 run_install "$S/out" --check --no-frontend; rc=$?
expect_eq "check: sai 0" "$rc" 0
expect_line "check: diagnóstico nativo" "$S/log/server" "^doctor --backend $R/backend$"
[ -e "$S/home/.hangar/config" ] && flunk "check: não grava nada" || pass "check: não grava nada"
expect_no "check: nada marcado" "$S/log/server" "install-package"
[ -e "$S/home/.hangar/fresh-package" ] && pass "check: marcador fica" || flunk "check: marcador fica" "$S/out"

if [ "$fail" = 0 ]; then echo "tudo ok"; else echo "houve falha"; fi
exit "$fail"
