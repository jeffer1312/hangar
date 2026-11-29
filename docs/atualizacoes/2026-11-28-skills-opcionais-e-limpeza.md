---
id: 2026-11-28-skills-opcionais-e-limpeza
titulo: Skills opcionais do Hangar acompanham o WhatsApp e o interruptor de orquestração
comando_posix: ./scripts/install-hangar-send.sh
comando_windows: powershell -ExecutionPolicy Bypass -File install.ps1 -Update
prova: ~/.local/bin/hangar-send
destrutivo: false
---

As skills do Hangar ficam mais enxutas, a `migrar-python-rust` foi removida e os links de `whatsapp` e da orquestração passam a entrar apenas quando cada recurso estiver ativo nesta máquina.
