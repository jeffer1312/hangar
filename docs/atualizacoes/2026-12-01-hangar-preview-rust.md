---
id: 2026-12-01-hangar-preview-rust
titulo: No Windows, o hangar-preview e o folha passam a rodar pelo servidor do Hangar
comando_windows: powershell -ExecutionPolicy Bypass -File install.ps1 -Update
prova: ~/.local/bin/hangar-preview.cmd ~/.local/bin/folha.cmd
tipo: maquina
destrutivo: false
---

O `hangar-preview` (navegador da sessão) e o `folha` (grade de prints) deixam de passar pelo Node e
respondem mais rápido; só `objetivo` e `confere`, do Jev, seguem no Node. No Windows os atalhos do
`~/.local/bin` são regravados para chamar o servidor do Hangar; sem esta atualização eles parariam de abrir.
