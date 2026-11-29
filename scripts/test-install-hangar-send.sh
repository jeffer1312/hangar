#!/usr/bin/env bash
# O install-hangar-send.sh rodado de dentro de um pacote (~/.hangar/current -> versions/<v>): os links
# que ele grava fora do Hangar (atalhos, skills) apontam para o `current`, nunca para a pasta da versão,
# que a poda apaga na atualização seguinte; o registro, os agentes e o bloco do CLAUDE.md vão ao
# `hangar-server` com a raiz pelo `current`. HOME temporário; os scripts são os reais; o `hangar-server`
# é falso (anota os argumentos e a entrada) e nenhum Python é chamado.
#
#   ./scripts/test-install-hangar-send.sh
set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ROOT="$(mktemp -d)"
trap 'rm -rf "$ROOT"' EXIT
fail=0
pass()  { echo "ok   $1"; }
flunk() { echo "FAIL $1"; [ -n "${2:-}" ] && sed 's/^/     | /' "$2" | tail -20; fail=1; }
expect_eq() { if [ "$2" = "$3" ]; then pass "$1"; else flunk "$1 (veio '$2', esperado '$3')" "${4:-}"; fi; }

H="$ROOT/home"; V="$H/.hangar/versions/0.1.0.42"
mkdir -p "$V/scripts" "$V/skills/teste/agents" "$H/.hangar/config" "$H/.local/bin" "$ROOT/stubs"
cp -r "$REPO/scripts/." "$V/scripts/"
printf -- '---\nname: teste\ndescription: x\n---\nskill\n' > "$V/skills/teste/SKILL.md"
printf -- '---\nname: agente-teste\ndescription: x\n---\ncorpo\n' > "$V/skills/teste/agents/agente-teste.md"
echo '{}' > "$V/manifest.json"
printf 'CP_AUTH_TOKEN=abc12345\n' > "$H/.hangar/config/.env"
ln -s "$V" "$H/.hangar/current"

# hangar-server falso: uma linha por chamada com os argumentos; a entrada do claude-md-block vai para um arquivo.
SERVER="$ROOT/fake-hangar-server"
cat > "$SERVER" <<STUB
#!/bin/sh
printf '%s\n' "\$*" >> "$ROOT/calls"
if [ "\$1" = claude-md-block ]; then cat > "$ROOT/block"; fi
exit 0
STUB
chmod +x "$SERVER"
# Sem python3 nem hangar-python no PATH: chamar qualquer um deles fica anotado e falha.
for py in python3 python hangar-python; do
  printf '#!/bin/sh\necho "%s chamado: $*" >> "%s/python-calls"\nexit 97\n' "$py" "$ROOT" > "$ROOT/stubs/$py"
  chmod +x "$ROOT/stubs/$py"
done
run_install() {
  : > "$ROOT/calls"
  ( env -i HOME="$H" CP_RUST_SERVER_BIN="$SERVER" PATH="$ROOT/stubs:/usr/bin:/bin" \
      bash "$1" > "$ROOT/out" 2>&1 )
}

run_install "$H/.hangar/current/scripts/install-hangar-send.sh"; rc=$?
expect_eq "sai 0 sem o install-hooks.sh do checkout" "$rc" 0 "$ROOT/out"
C="$H/.hangar/current"
expect_eq "hangar-send pelo current" "$(readlink "$H/.local/bin/hangar-send")" "$C/scripts/hangar-send" "$ROOT/out"
if [ -e "$H/.local/bin/hangar-python" ] || [ -L "$H/.local/bin/hangar-python" ]; then
  flunk "hangar-python não é mais instalado"
else
  pass "hangar-python não é mais instalado"
fi
expect_eq "skill pelo current" "$(readlink "$H/.claude/skills/teste")" "$C/skills/teste"
expect_eq "registro, agentes e bloco pelo hangar-server, com a raiz pelo current" "$(cat "$ROOT/calls")" \
    "$(printf 'mcp-register --root %s\nagents-install --root %s\nclaude-md-block' "$C" "$C")" "$ROOT/out"
if head -1 "$ROOT/block" | grep -qx '<!-- claude-pocket:sessoes-irmas:start -->' \
    && tail -1 "$ROOT/block" | grep -qx '<!-- claude-pocket:sessoes-irmas:end -->'; then
  pass "o bloco chega inteiro pela entrada"
else
  flunk "o bloco chega inteiro pela entrada" "$ROOT/block"
fi
if [ -e "$ROOT/python-calls" ]; then flunk "nenhum Python chamado" "$ROOT/python-calls"; else pass "nenhum Python chamado"; fi
# L-27: o texto que as sessões leem segue citando o hangar-conta pelo nome.
grep -qF 'hangar-conta --list' "$ROOT/block" && pass "o bloco cita hangar-conta --list" || flunk "o bloco cita hangar-conta --list" "$ROOT/block"
# S-55: o nome antigo cp-send não é mais criado.
[ -e "$H/.local/bin/cp-send" ] || [ -L "$H/.local/bin/cp-send" ] && flunk "cp-send não é criado" || pass "cp-send não é criado"

# Máquina já migrada e os instaladores rodando do checkout de antes, como o motor git faz com os
# passos que vêm depois da migração na mesma rodada: os links continuam no `current`.
K="$ROOT/checkout"
mkdir -p "$K"
cp -r "$REPO/scripts" "$K/scripts"
cp -r "$V/skills" "$K/skills"
printf '{\n  "mode": "package",\n  "checkout": "%s"\n}\n' "$K" > "$H/.hangar/migration.json"
run_install "$K/scripts/install-hangar-send.sh"; rc=$?
expect_eq "checkout: sai 0" "$rc" 0 "$ROOT/out"
expect_eq "checkout: hangar-send pelo current" "$(readlink "$H/.local/bin/hangar-send")" "$C/scripts/hangar-send" "$ROOT/out"
expect_eq "checkout: skill pelo current" "$(readlink "$H/.claude/skills/teste")" "$C/skills/teste"
expect_eq "checkout: registro com a raiz pelo current" "$(head -1 "$ROOT/calls")" "mcp-register --root $C" "$ROOT/out"
( env -i HOME="$H" SHELL=/bin/bash CP_RUST_SERVER_BIN="$SERVER" PATH="$ROOT/stubs:/usr/bin:/bin" \
    bash "$K/scripts/install-claude-wrapper.sh" bash --no-tmux --no-statusline > "$ROOT/out" 2>&1 ); rc=$?
expect_eq "checkout: wrapper sai 0" "$rc" 0 "$ROOT/out"
expect_eq "checkout: hangar-codex pelo current" "$(readlink "$H/.local/bin/hangar-codex")" "$C/scripts/hangar-codex" "$ROOT/out"
expect_eq "checkout: hangar-open pelo current" "$(readlink "$H/.local/bin/hangar-open")" "$C/scripts/hangar-open"
# L-26: hangar-conta e o nome antigo permanente cp-conta, que rc antigos chamam.
expect_eq "checkout: hangar-conta pelo current" "$(readlink "$H/.local/bin/hangar-conta")" "$C/scripts/hangar-conta"
expect_eq "checkout: cp-conta pelo current" "$(readlink "$H/.local/bin/cp-conta")" "$C/scripts/hangar-conta"
grep -q "source \"$C/scripts/shell/" "$H/.bashrc" 2>/dev/null && pass "checkout: bloco do shell pelo current" \
    || flunk "checkout: bloco do shell pelo current" "$H/.bashrc"
grep -qx "source \"$C/scripts/shell/claude-conta.posix.sh\"" "$H/.bashrc" 2>/dev/null && pass "checkout: claude-conta no bash" \
    || flunk "checkout: claude-conta no bash" "$H/.bashrc"

# L-102: no fish as funções são cópias; a anterior diferente vai para o .bak, e a cópia chama os
# atalhos pelo nome (hangar-open/hangar-conta), que não mudam.
mkdir -p "$H/.config/fish/functions"
echo "function claude-conta; end" > "$H/.config/fish/functions/claude-conta.fish"
( env -i HOME="$H" SHELL=/usr/bin/fish CP_RUST_SERVER_BIN="$SERVER" PATH="$ROOT/stubs:/usr/bin:/bin" \
    bash "$K/scripts/install-claude-wrapper.sh" fish --no-tmux --no-statusline > "$ROOT/out" 2>&1 ); rc=$?
expect_eq "fish: wrapper sai 0" "$rc" 0 "$ROOT/out"
for f in claude codex claude-engine claude-conta pi omp kimi; do
  cmp -s "$H/.config/fish/functions/$f.fish" "$C/scripts/shell/$f.fish" && pass "fish: $f copiada do current" \
      || flunk "fish: $f copiada do current" "$ROOT/out"
done
expect_eq "fish: anterior no .bak" "$(cat "$H/.config/fish/functions/claude-conta.fish.bak" 2>/dev/null)" "function claude-conta; end"
grep -q "hangar-conta" "$H/.config/fish/functions/claude-conta.fish" && pass "fish: claude-conta chama o hangar-conta" \
    || flunk "fish: claude-conta chama o hangar-conta"
grep -q "hangar-open" "$H/.config/fish/functions/claude.fish" && pass "fish: claude chama o hangar-open" \
    || flunk "fish: claude chama o hangar-open"

# Um passo que falha para o instalador (set -e): depois do registro que falhou, nada roda calado.
cat > "$SERVER" <<STUB
#!/bin/sh
printf '%s\n' "\$*" >> "$ROOT/calls"
[ "\$1" = mcp-register ] && { echo "erro: falso" >&2; exit 1; }
exit 0
STUB
run_install "$H/.hangar/current/scripts/install-hangar-send.sh"; rc=$?
expect_eq "registro que falha para o instalador" "$rc" 1 "$ROOT/out"
expect_eq "nada depois do registro que falhou" "$(cat "$ROOT/calls")" "mcp-register --root $C" "$ROOT/out"

# Binário anterior ao código no --update do checkout: o resto roda, e a saída 3 diz que algo foi pulado.
cat > "$SERVER" <<STUB
#!/bin/sh
printf '%s\n' "\$*" >> "$ROOT/calls"
[ "\$1" = agents-install ] && { echo "hangar-server: subcomando desconhecido: agents-install" >&2; exit 2; }
if [ "\$1" = claude-md-block ]; then cat > "$ROOT/block"; fi
exit 0
STUB
: > "$ROOT/calls"; rm -f "$ROOT/block"
( env -i HOME="$H" CP_RUST_SERVER_BIN="$SERVER" PATH="$ROOT/stubs:/usr/bin:/bin" HANGAR_SERVER_OLD_WARNS=1 \
    bash "$H/.hangar/current/scripts/install-hangar-send.sh" > "$ROOT/out" 2>&1 ); rc=$?
expect_eq "binário antigo: sai 3, não 0" "$rc" 3 "$ROOT/out"
grep -q '^claude-md-block' "$ROOT/calls" && [ -s "$ROOT/block" ] && pass "binário antigo: o bloco do CLAUDE.md ainda é gravado" \
    || flunk "binário antigo: o bloco do CLAUDE.md ainda é gravado" "$ROOT/out"

# Conta que o registro pulou (sai 0 com `erro:`): o resto roda, e a saída 3 vira pendência.
cat > "$SERVER" <<STUB
#!/bin/sh
printf '%s\n' "\$*" >> "$ROOT/calls"
[ "\$1" = mcp-register ] && echo "erro: /x/.claude.json não é JSON válido — pulado" >&2
if [ "\$1" = claude-md-block ]; then cat > "$ROOT/block"; fi
exit 0
STUB
: > "$ROOT/calls"
( env -i HOME="$H" CP_RUST_SERVER_BIN="$SERVER" PATH="$ROOT/stubs:/usr/bin:/bin" HANGAR_SERVER_OLD_WARNS=0 \
    bash "$H/.hangar/current/scripts/install-hangar-send.sh" > "$ROOT/out" 2>&1 ); rc=$?
expect_eq "conta pulada pelo registro, no instalador: sai 3" "$rc" 3 "$ROOT/out"
grep -q '^claude-md-block' "$ROOT/calls" && pass "conta pulada: o resto roda" || flunk "conta pulada: o resto roda" "$ROOT/out"
# No passo de atualização (sem a variável dos instaladores) a mesma conta não derruba o passo.
run_install "$H/.hangar/current/scripts/install-hangar-send.sh"; rc=$?
expect_eq "conta pulada pelo registro, no passo de atualização: sai 0" "$rc" 0 "$ROOT/out"
grep -q '^erro: ' "$ROOT/out" && pass "conta pulada: a linha erro: fica na saída do passo" \
    || flunk "conta pulada: a linha erro: fica na saída do passo" "$ROOT/out"

# Skills opcionais: whatsapp só entra com install.json + binário; orquestração sai com enabled=false;
# symlink órfão de skill removida do repo sai sem tocar em skill pessoal.
mkdir -p "$V/skills/whatsapp" "$V/skills/orquestrar" "$ROOT/pessoal/minha"
printf -- '---\nname: whatsapp\ndescription: x\n---\nwa\n' > "$V/skills/whatsapp/SKILL.md"
printf -- '---\nname: orquestrar\ndescription: x\n---\norq\n' > "$V/skills/orquestrar/SKILL.md"
ln -s "$C/skills/migrar-python-rust" "$H/.claude/skills/migrar-python-rust"
ln -s "$ROOT/pessoal/minha" "$H/.claude/skills/minha"
cat > "$SERVER" <<STUB
#!/bin/sh
printf '%s\n' "\$*" >> "$ROOT/calls"
if [ "\$1" = claude-md-block ]; then cat > "$ROOT/block"; fi
exit 0
STUB
chmod +x "$SERVER"

run_install "$H/.hangar/current/scripts/install-hangar-send.sh"; rc=$?
expect_eq "opcionais padrão: sai 0" "$rc" 0 "$ROOT/out"
[ ! -e "$H/.claude/skills/whatsapp" ] && [ ! -L "$H/.claude/skills/whatsapp" ] \
    && pass "whatsapp omitida sem install.json" || flunk "whatsapp omitida sem install.json" "$ROOT/out"
expect_eq "orquestrar ligada por padrão" "$(readlink "$H/.claude/skills/orquestrar")" "$C/skills/orquestrar" "$ROOT/out"
[ ! -L "$H/.claude/skills/migrar-python-rust" ] && pass "symlink órfão do repo removido" || flunk "symlink órfão do repo removido"
expect_eq "skill pessoal preservada" "$(readlink "$H/.claude/skills/minha")" "$ROOT/pessoal/minha"

mkdir -p "$H/.hangar/whatsapp-service/bin/v1"
printf '#!/bin/sh\n' > "$H/.hangar/whatsapp-service/bin/v1/hangar-whatsapp"
printf '{"tag":"v1","binary":"%s"}\n' "$H/.hangar/whatsapp-service/bin/v1/hangar-whatsapp" > "$H/.hangar/whatsapp-service/install.json"
printf '{"enabled":false}\n' > "$H/.hangar/orchestration-active.json"
run_install "$H/.hangar/current/scripts/install-hangar-send.sh"; rc=$?
expect_eq "opcionais invertidos: sai 0" "$rc" 0 "$ROOT/out"
expect_eq "whatsapp instalada aparece" "$(readlink "$H/.claude/skills/whatsapp")" "$C/skills/whatsapp" "$ROOT/out"
[ ! -L "$H/.claude/skills/orquestrar" ] && pass "orquestrar removida quando desligada" || flunk "orquestrar removida quando desligada"

rm -f "$H/.hangar/whatsapp-service/install.json" "$H/.hangar/orchestration-active.json"
run_install "$H/.hangar/current/scripts/install-hangar-send.sh"; rc=$?
expect_eq "opcionais restaurados: sai 0" "$rc" 0 "$ROOT/out"
[ ! -L "$H/.claude/skills/whatsapp" ] && pass "whatsapp removida ao desinstalar" || flunk "whatsapp removida ao desinstalar"
expect_eq "orquestrar volta ao religar" "$(readlink "$H/.claude/skills/orquestrar")" "$C/skills/orquestrar" "$ROOT/out"

if [ "$fail" = 0 ]; then echo "tudo ok"; else echo "houve falha"; fi
exit "$fail"
