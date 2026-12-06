---
id: 2026-12-06-licencas-das-fontes-no-app
titulo: O app nativo passa a trazer a licença de cada fonte que usa
comando_posix: ./scripts/install-native.sh --licencas
comando_windows: powershell -ExecutionPolicy Bypass -File scripts/install-native.ps1 -Licencas
prova: ~/.hangar/native/font-licenses
destrutivo: false
tipo: maquina
---

O app nativo instalado passa a ter ao lado o texto da SIL Open Font License de cada fonte embutida nele
(Geist, Geist Mono, Inter, JetBrains Mono, Instrument Sans, Source Serif 4, Plus Jakarta Sans, IBM Plex
Mono e Manrope): no Linux em `~/.local/share/doc/hangar/fonts`, no Windows na pasta `licenses` ao lado
do `Hangar.exe` e no macOS dentro do `Hangar.app`. Os textos vêm desta versão do Hangar, sem baixar o app de novo.
