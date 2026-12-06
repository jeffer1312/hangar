---
id: 2026-12-06-licencas-das-fontes-no-app
titulo: O app nativo passa a trazer a licença de cada fonte que usa
comando_posix: ./scripts/install-native.sh --forcar
comando_windows: powershell -ExecutionPolicy Bypass -File scripts/install-native.ps1 -Forcar
prova: ~/.hangar/native/font-licenses
destrutivo: false
tipo: maquina
---

O app nativo é reinstalado para trazer o texto da SIL Open Font License de cada fonte embutida nele
(Geist, Geist Mono, Inter, JetBrains Mono, Instrument Sans, Source Serif 4, Plus Jakarta Sans, IBM Plex
Mono e Manrope): no Linux em `~/.local/share/doc/hangar/fonts`, no Windows na pasta `licenses` ao lado
do `Hangar.exe` e no macOS dentro do `Hangar.app`.

Antes de a release nativa com esta mudança ser publicada, o passo baixa o pacote antigo, não acha as
licenças e volta a tentar na próxima atualização.
