---
id: 2026-12-25-tela-web-desligada
titulo: O serviço antigo da tela web na porta 5173 sai
comando_posix: { ! test -f ~/.config/systemd/user/hangar-frontend.service || ./scripts/services-setup.sh </dev/null; } && mkdir -p ~/.hangar/passos && touch ~/.hangar/passos/2026-12-25-tela-web-desligada
comando_windows: powershell -NoProfile -ExecutionPolicy Bypass -Command "$ErrorActionPreference = 'Stop'; if (Get-ScheduledTask -TaskName hangar-frontend -ErrorAction SilentlyContinue) { powershell -NoProfile -ExecutionPolicy Bypass -File install.ps1 -Update; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE } }; New-Item -ItemType Directory -Force (Join-Path $HOME '.hangar\passos') | Out-Null; New-Item -ItemType File -Force (Join-Path $HOME '.hangar\passos\2026-12-25-tela-web-desligada') | Out-Null"
prova: ~/.hangar/passos/2026-12-25-tela-web-desligada
destrutivo: true
tipo: maquina
---

A tela do Hangar no navegador passa a vir desligada, e o serviço separado que algumas máquinas antigas
ainda usavam para servi-la na porta 5173 é removido. Quem ligou a tela continua com ele. Quem não tem
esse serviço não é tocado.
