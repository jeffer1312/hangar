---
id: 2026-12-03-instrucoes-perguntas
titulo: As sessões passam a mostrar o contexto da pergunta e a escrever as opções em letras clicáveis
comando_posix: ./scripts/install-hangar-send.sh
comando_windows: powershell -ExecutionPolicy Bypass -File install.ps1 -Update
prova: ~/.local/bin/hangar-send
destrutivo: false
---

As instruções que cada sessão recebe do Hangar agora pedem que o contexto de uma pergunta apareça na
conversa, não só no pensamento, e que as opções venham em letras (`**A) …**`), que o app desktop
transforma em botões.
