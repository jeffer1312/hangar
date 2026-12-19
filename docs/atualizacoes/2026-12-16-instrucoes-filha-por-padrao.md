---
id: 2026-12-16-instrucoes-filha-por-padrao
titulo: A sessão aberta por outra sessão passa a nascer filha dela, e as instruções dizem quando não ligar
comando_posix: ./scripts/install-hangar-send.sh
comando_windows: powershell -ExecutionPolicy Bypass -File install.ps1 -Update
prova: ~/.local/bin/hangar-send
destrutivo: false
---

A sessão que outra sessão abre para uma tarefa dela nasce filha ligada sem precisar de `link`: a
resposta final volta sozinha e ela pode ser acompanhada e interrompida. As instruções que cada
sessão recebe do Hangar agora dizem quando abrir solta, com `link: false` (`--no-link`): a sessão
que você pediu para usar, num assunto que a outra não acompanha.
