#!/usr/bin/env bash
# No Mac Intel o install-libmpv.sh não chama o brew, que compilaria o mpv inteiro; no Apple Silicon, chama. uname e
# brew falsos; roda em qualquer sistema e não instala nada.
#
#   ./scripts/test-install-libmpv.sh
set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ROOT="$(mktemp -d)"
trap 'rm -rf "$ROOT"' EXIT
fail=0
pass()  { echo "ok   $1"; }
flunk() { echo "FAIL $1"; fail=1; }

# caso <arquitetura> <chama o brew: sim|nao>
caso() {
  local arch=$1 espera=$2 S="$ROOT/$1" chamou=nao
  mkdir -p "$S/bin" "$S/home"
  printf '#!/bin/sh\n[ "$1" = -m ] && echo %s || echo Darwin\n' "$arch" > "$S/bin/uname"
  printf '#!/bin/sh\necho "$*" >> "%s/brew"\n' "$S" > "$S/bin/brew"
  chmod +x "$S/bin/uname" "$S/bin/brew"
  env -u HANGAR_LIBMPV -u HANGAR_LIBMPV_SEM_INSTALAR HOME="$S/home" PATH="$S/bin:$PATH" \
    bash "$REPO/scripts/install-libmpv.sh" > "$S/out" 2>&1 </dev/null \
    && pass "$arch: sai 0" || flunk "$arch: sai 0"
  [ -e "$S/brew" ] && chamou=sim
  if [ "$chamou" = "$espera" ]; then pass "$arch: brew chamado: $espera"
  else flunk "$arch: brew chamado: $chamou, esperado $espera"; sed 's/^/     | /' "$S/out"; fi
  [ -s "$S/home/.hangar/native/libmpv-ok" ] && pass "$arch: marca gravada" || flunk "$arch: marca gravada"
}

caso x86_64 nao
caso arm64 sim

exit $fail
