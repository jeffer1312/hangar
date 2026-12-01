---
id: 2026-12-01-statusline-em-rust
titulo: A barra de status do Claude Code passa a ser desenhada pelo Hangar sem Node
comando: scripts/hangar-server-command harness-setup statusline --migrate
comando_windows: if exist bin\hangar-server.exe (bin\hangar-server.exe harness-setup statusline --migrate) else ("%USERPROFILE%\.hangar\bin\hangar-server.exe" harness-setup statusline --migrate)
prova: ~/.claude/settings.json
tipo: maquina
destrutivo: false
---

A barra de status do Hangar no Claude Code continua igual, mas agora é desenhada pelo próprio Hangar,
sem precisar do Node e mais rápido a cada atualização da barra. Quem usa uma barra própria fica com ela.
