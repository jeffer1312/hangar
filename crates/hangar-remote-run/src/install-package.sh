#!/bin/sh
# Gravado pelo Hangar como root quando a pessoa libera a instalação nesta máquina. É só isto que o Hangar roda com sudo.
set -eu
export PATH=/usr/sbin:/usr/bin:/sbin:/bin LC_ALL=C DEBIAN_FRONTEND=noninteractive NEEDRESTART_SUSPEND=1
verb="${1:-}"
name="${2:-}"
apt() { apt-get -o DPkg::Lock::Timeout=120 -y -qq "$@" </dev/null; }
case "$verb" in
  refresh)
    if command -v apt-get >/dev/null; then apt update; else pacman -Fy --noconfirm </dev/null; fi ;;
  clean)
    if command -v apt-get >/dev/null; then apt clean; else pacman -Sc --noconfirm </dev/null; fi ;;
  install)
    case "$name" in '' | -* | *[!a-z0-9+._-]*) echo "nome de pacote inválido" >&2; exit 2 ;; esac
    if command -v apt-get >/dev/null; then
      apt --no-install-recommends --no-remove install "$name"
    else
      # Sem -y: atualizar a base e instalar um pacote só deixaria o sistema pela metade.
      pacman -S --needed --noconfirm "$name" </dev/null
    fi ;;
  *) echo "uso: $0 refresh | clean | install <pacote>" >&2; exit 2 ;;
esac
