---
id: 2026-12-05-instrucoes-conta-por-reset
titulo: As sessões passam a saber que a conta Claude omitida vai para a de folga que vira antes
comando_posix: ./scripts/install-hangar-send.sh
comando_windows: powershell -ExecutionPolicy Bypass -File install.ps1 -Update
prova: ~/.local/bin/hangar-send
destrutivo: false
---

As instruções que cada sessão recebe do Hangar agora dizem que a sessão Claude aberta sem conta
escolhida nasce na conta cuja folga da semana vira antes, e não mais sempre na herdada.
