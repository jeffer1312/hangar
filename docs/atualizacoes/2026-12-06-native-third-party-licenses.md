---
id: 2026-12-06-native-third-party-licenses
titulo: O app nativo passa a trazer as licenças das bibliotecas e do código de terceiros que usa
comando_posix: ./scripts/install-native.sh --licenses
comando_windows: powershell -ExecutionPolicy Bypass -File scripts/install-native.ps1 -Licenses
prova: ~/.hangar/native/third-party-licenses
destrutivo: false
tipo: maquina
---

O app nativo instalado passa a ter ao lado os avisos de licença do que ele usa de terceiros: `rust-crates.txt`,
com cada biblioteca Rust compilada nele (o GPUI e as demais) e o texto da licença de cada uma, `Zeron-MIT.txt`,
do código adaptado do Zeron, e `material-icon-theme-MIT.txt`, dos ícones de arquivo. No Linux ficam em
`~/.local/share/doc/hangar`, no Windows na pasta `licenses` ao lado do `Hangar.exe` e no macOS dentro do
`Hangar.app`. Os textos vêm desta versão do Hangar, sem baixar o app de novo.
