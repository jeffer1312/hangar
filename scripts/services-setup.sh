#!/usr/bin/env bash
# Run the hangar backend as a persistent systemd *user* service.
#
# It keeps running after you close the terminal (and across logout/reboot if
# `loginctl enable-linger $USER` is set).
#
# Usage:
#   ./scripts/services-setup.sh              # install + start (idempotent)
#   ./scripts/services-setup.sh --status     # show status + recent logs
#   ./scripts/services-setup.sh --logs       # tail the service live
#   ./scripts/services-setup.sh --restart    # restart it
#   ./scripts/services-setup.sh --uninstall  # stop + remove the unit
#
# Backend config comes from backend/.env (CP_AUTH_TOKEN, CP_LAN_BIND_IP, ...), read by the
# hangar-server itself. Safe to re-run.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SD_DIR="$HOME/.config/systemd/user"
BACK="hangar-backend.service"
FRONT="hangar-frontend.service"

# Diretório do node que a unit systemd vai usar. A unit nasce sem o teu PATH de shell, então
# precisa de um caminho ABSOLUTO e ESTÁVEL.
#   1º) o alias `default` do fnm, se existir: sobrevive ao fim do shell, ao contrário do
#       fnm_multishells, que é por-shell e some;
#   2º) senão, o diretório real do node, que cobre node de distro, nvm, asdf e homebrew.
NODE_BIN="$HOME/.local/share/fnm/aliases/default/bin"
if [[ ! -x "$NODE_BIN/node" ]] && command -v node >/dev/null; then
  NODE_BIN="$(dirname "$(readlink -f "$(command -v node)")")"
fi
# Máquina migrada para o pacote (ou modo desenvolvedor): a unit chama o lançador estável, que acha a
# versão em uso pelo ~/.hangar/current, e os dados do usuário moram em ~/.hangar/config.
LAUNCHER="$HOME/.hangar/bin/hangar-launcher"
if [[ ! -e "$HOME/.hangar/current" || ! -x "$LAUNCHER" ]]; then LAUNCHER=""; fi
# Rodando de dentro de um pacote (manifest.json sem .git).
PACOTE=0
[[ -f "$REPO/manifest.json" && ! -e "$REPO/.git" ]] && PACOTE=1
ENV_FILE="$REPO/backend/.env"
if [[ -f "$HOME/.hangar/config/.env" ]]; then ENV_FILE="$HOME/.hangar/config/.env"; fi
BACK_DIR="$REPO/backend"
# Checkout: o hangar-server sobe sozinho, com a escolha de binário do CLI.
BACK_EXEC="\"$REPO/scripts/hangar-server-command\""
if [[ -n "$LAUNCHER" ]]; then BACK_DIR="$HOME/.hangar"; BACK_EXEC="\"$LAUNCHER\" launch backend"; fi

log() { printf '\033[36m==>\033[0m %s\n' "$*"; }

# Aceito sem efeito: só há o backend, e o flag está no histórico de quem já instala assim.
if [[ "${1:-}" == "--backend-only" ]]; then shift; fi

case "${1:-}" in
  --uninstall)
    systemctl --user disable --now "$BACK" 2>/dev/null || true
    systemctl --user disable --now "$FRONT" 2>/dev/null || true
    rm -f "$SD_DIR/$BACK" "$SD_DIR/$FRONT"
    systemctl --user daemon-reload
    log "Removed the service."
    exit 0 ;;
  --status)
    systemctl --user --no-pager status "$BACK" || true
    exit 0 ;;
  --logs)
    exec journalctl --user -u "$BACK" -f ;;
  --restart)
    systemctl --user restart "$BACK"
    log "Restarted."
    exit 0 ;;
esac

[[ "$PACOTE" == 0 || -n "$LAUNCHER" ]] || { echo "pacote sem o lançador em $HOME/.hangar/bin/hangar-launcher (ou sem ~/.hangar/current): rode o hangar-server install-package" >&2; exit 1; }
# O lançador é cópia do hangar-server da versão em uso: renovado aqui, ele sabe subir a versão sem o
# Python. Troca por nome temporário e `mv`, nunca um lançador pela metade.
if [[ -n "$LAUNCHER" && -x "$HOME/.hangar/current/bin/hangar-server" ]] && ! cmp -s "$HOME/.hangar/current/bin/hangar-server" "$LAUNCHER"; then
  if cp "$HOME/.hangar/current/bin/hangar-server" "$LAUNCHER.new" && chmod 755 "$LAUNCHER.new" && mv -f "$LAUNCHER.new" "$LAUNCHER"; then
    log "Lançador renovado com o hangar-server da versão em uso"
  else
    rm -f "$LAUNCHER.new"
    echo "AVISO: o lançador $LAUNCHER não foi renovado; ele segue subindo só versões que usam o Python" >&2
  fi
fi
# Type=notify + watchdog só para a versão cujo manifesto diz `boot: direct` (o hangar-server dela avisa
# pronto e vivo) e com o lançador igual ao dela. O resto (checkout, modo desenvolvedor, versão que sobe
# pelo Python, renovação que falhou) fica em Type=simple: com notify, ninguém avisaria e a subida
# morreria no prazo.
BACK_TYPE=simple
BACK_WATCHDOG=""
if [[ -n "$LAUNCHER" ]] && grep -Eqs '"boot"[[:space:]]*:[[:space:]]*"direct"' "$HOME/.hangar/current/manifest.json" \
   && cmp -s "$HOME/.hangar/current/bin/hangar-server" "$LAUNCHER"; then
  BACK_TYPE=notify
  # O servidor avisa pronto quando a porta atende, antes de preparar as sessões; o prazo largo cobre a
  # subida numa máquina cheia.
  BACK_WATCHDOG=$'NotifyAccess=main\nWatchdogSec=60\nTimeoutStartSec=300\n'
fi
# A espera crescente (RestartSteps/RestartMaxDelaySec) só existe no systemd 254+; o mais velho ignora as
# chaves e religaria a cada 2 s para sempre. Lá a espera fica fixa em 10 s.
SYSTEMD_VER="$(systemctl --version 2>/dev/null || true)"
SYSTEMD_VER="${SYSTEMD_VER#systemd }"
SYSTEMD_VER="${SYSTEMD_VER%%[!0-9]*}"
if [[ -n "$SYSTEMD_VER" ]] && (( SYSTEMD_VER >= 254 )); then
  BACK_RESTART=$'RestartSec=2\nRestartSteps=8\nRestartMaxDelaySec=10min'
else
  BACK_RESTART='RestartSec=10'
fi
mkdir -p "$SD_DIR"

# Escreve a unit e diz se ela MUDOU. Re-rodar o script e o jeito de aplicar uma atualizacao
# (o caminho do node e o WorkingDirectory ficam cravados dentro da unit, entao `git pull`
# sozinho nao muda nada), mas reiniciar o backend sem necessidade derruba as conexoes SSE do
# celular. Reinicia so o que de fato mudou.
MUDOU=()
escreve_unit() { # escreve_unit <nome> <conteudo>
  local nome=$1 conteudo=$2 destino="$SD_DIR/$1"
  if [[ -f "$destino" ]] && [[ "$(cat "$destino")" == "$conteudo" ]]; then
    log "$nome sem mudanca"
  else
    printf '%s' "$conteudo" > "$destino"
    MUDOU+=("$nome")
    log "Writing $nome"
  fi
}

escreve_unit "$BACK" "$(cat <<EOF
[Unit]
Description=hangar backend
After=network.target
# Nunca desiste de religar.
StartLimitIntervalSec=0

[Service]
Type=$BACK_TYPE
${BACK_WATCHDOG}WorkingDirectory=$BACK_DIR
# Explicit PATH: the backend spawns \`claude\` (~/.local/bin) and \`tmux\` — the user manager's
# PATH may lack ~/.local/bin on a lingering boot with no login session.
Environment=PATH=$NODE_BIN:$HOME/.local/bin:/usr/local/bin:/usr/bin:/bin
# glibc abre uma arena de malloc por thread; com dezenas de threads a fragmentação segura a RSS
# alta por horas. Duas arenas bastam para um processo que passa a maior parte do tempo esperando.
Environment=MALLOC_ARENA_MAX=2
ExecStart=$BACK_EXEC
Restart=on-failure
$BACK_RESTART
# A parada protegida do navegador leva até 120 s; o cgroup inteiro sai junto.
TimeoutStopSec=120
KillMode=control-group

[Install]
WantedBy=default.target
EOF
)"

# O serviço da tela web (vite) não existe mais, e o hangar-server o tira minutos depois de subir e atende a
# porta dele pelo CP_FRONT_PORT, para quem pareou por ela. Aqui só a chave: tirar a unit agora, no gancho do
# git pull, faria o deploy.sh antigo em voo rejeitar a versão e parar o servidor.
if [[ -f "$SD_DIR/$FRONT" ]]; then
  if ! grep -qsE '^[[:space:]]*CP_FRONT_PORT=' "$ENV_FILE"; then
    if [[ -n "$(tail -c1 "$ENV_FILE" 2>/dev/null)" ]]; then echo >> "$ENV_FILE"; fi
    printf 'CP_FRONT_PORT=5173\n' >> "$ENV_FILE"
    MUDOU+=("$BACK")   # o servidor só lê o .env na subida
  fi
  log "$FRONT sai sozinho em alguns minutos (o servidor assume a porta dela)"
fi

systemctl --user daemon-reload
if [[ ${#MUDOU[@]} -gt 0 ]]; then
  systemctl --user restart "${MUDOU[@]}"
  log "Reiniciado (unit mudou): ${MUDOU[*]}"
fi
systemctl --user enable --now "$BACK"
log "Done. Servidor no ar em http://127.0.0.1:8765/"
# No pacote não há checkout: o caminho estável é o do current.
SETUP="./scripts/services-setup.sh"
# shellcheck disable=SC2088  # o ~ é texto para a pessoa digitar
[[ "$PACOTE" == 1 ]] && SETUP="~/.hangar/current/scripts/services-setup.sh"
echo
echo "  • Status:   $SETUP --status"
echo "  • Logs:     $SETUP --logs"
echo "  • Restart:  $SETUP --restart"
echo "  • Stop all: $SETUP --uninstall"
echo
loginctl show-user "$USER" 2>/dev/null | grep -q 'Linger=yes' \
  && echo "Linger=yes → services survive logout/reboot." \
  || echo "Tip: 'sudo loginctl enable-linger $USER' to survive logout/reboot too."
