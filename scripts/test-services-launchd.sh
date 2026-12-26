#!/usr/bin/env bash
# A prova `--ativo` do LaunchAgent do macOS bate na porta do mesmo `.env` que o servidor lê:
# ~/.hangar/config/.env numa máquina migrada, backend/.env na que não migrou. launchctl e curl
# falsos; roda em qualquer sistema e nunca toca o launchd. Confere também que o Node gravado no plist é o
# alias estável do fnm, não o atalho do terminal.
#
#   ./scripts/test-services-launchd.sh
set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ROOT="$(mktemp -d)"
trap 'rm -rf "$ROOT"' EXIT
fail=0
pass()  { echo "ok   $1"; }
flunk() { echo "FAIL $1"; fail=1; }

# caso <nome> <migrada 0|1> <porta esperada>
caso() {
  local nome=$1 migrada=$2 esperada=$3
  local S="$ROOT/$nome" R="$ROOT/$nome/repo" B="$ROOT/$nome/bin" H="$ROOT/$nome/home"
  mkdir -p "$R/scripts" "$R/backend" "$B" "$H"
  cp "$REPO/scripts/services-launchd.sh" "$R/scripts/"
  printf 'CP_PORT=7001\n' > "$R/backend/.env"
  if [ "$migrada" = 1 ]; then mkdir -p "$H/.hangar/config"; printf 'CP_PORT=7002\n' > "$H/.hangar/config/.env"; fi
  printf '#!/bin/sh\n[ "$1" = print ] && echo "pid = 42"\nexit 0\n' > "$B/launchctl"
  printf '#!/bin/sh\nfor a; do last=$a; done\necho "$last" >> "%s/curl"\nexit 0\n' "$S" > "$B/curl"
  chmod +x "$B/launchctl" "$B/curl"
  ( cd "$R" && HOME="$H" PATH="$B:$PATH" bash scripts/services-launchd.sh --ativo >"$S/out" 2>&1 ) \
    || { flunk "$nome: --ativo falhou"; sed 's/^/     | /' "$S/out"; return; }
  if grep -Fqx "http://127.0.0.1:$esperada/" "$S/curl"; then pass "$nome: porta $esperada"
  else flunk "$nome: esperava a porta $esperada"; sed 's/^/     | /' "$S/curl"; fi
}

# O `node` do terminal com `fnm env` é um atalho por shell: o plist leva o alias default.
node_do_plist() {
  local S="$ROOT/node" B="$ROOT/node/bin" H="$ROOT/node/home"
  local alias="$H/.local/share/fnm/aliases/default/bin" shell_dir="$H/.local/state/fnm_multishells/1_2/bin" d
  mkdir -p "$S/repo/scripts" "$S/repo/backend" "$B" "$alias" "$shell_dir"
  cp "$REPO/scripts/services-launchd.sh" "$S/repo/scripts/"
  for d in "$alias" "$shell_dir"; do printf '#!/bin/sh\nexit 0\n' > "$d/node"; chmod +x "$d/node"; done
  for d in launchctl plutil lsof; do printf '#!/bin/sh\nexit 0\n' > "$B/$d"; chmod +x "$B/$d"; done
  env -u FNM_DIR HOME="$H" PATH="$shell_dir:$B:$PATH" bash "$S/repo/scripts/services-launchd.sh" > "$S/out" 2>&1 \
    || { flunk "node: instalação falhou"; sed 's/^/     | /' "$S/out"; return; }
  if grep -Fq ":$alias:" "$H/Library/LaunchAgents/br.dev.hangar.backend.plist"; then pass "node: alias do fnm no plist"
  else flunk "node: alias do fnm no plist"; fi
}

node_do_plist
caso nao-migrada 0 7001
caso migrada 1 7002

exit $fail
