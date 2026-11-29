---
id: 2026-11-29-instrucoes-tarefas-agendadas
titulo: As sessões passam a saber agendar tarefas pela tool scheduled_tasks
comando_posix: ./scripts/install-hangar-send.sh
comando_windows: powershell -ExecutionPolicy Bypass -File install.ps1 -Update
prova: ~/.local/bin/hangar-send
destrutivo: false
---

As instruções que cada sessão recebe do Hangar agora dizem que um pedido numa hora marcada (lembrete,
rodada periódica) vai pela tool `scheduled_tasks`, ou por `hangar-send --tasks` na sessão sem ela.
