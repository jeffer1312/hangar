# Reconhecimento e reconciliação de hooks

`hangar-harness-hooks` reconhece comandos do Hangar e reconcilia suas entradas em
um `serde_json::Value`, preservando hooks pessoais, ordem, filtros e comandos
legados reconhecidos. A plataforma é explícita nas funções que interpretam comandos.

O servidor compõe a instalação: descobre contas, seleciona instaladores, resolve o
programa estável, serializa e grava os arquivos sob sua trava. O crate não descobre
contas, instala programas nem acessa configurações da máquina.

Os consumidores Claude, Codex, Kimi, Antigravity e configuração compartilhada
continuam usando a fachada `harness_setup::hooks` do servidor. Ela reexporta a API
de reconhecimento e reconciliação deste crate.

Prova focada, a partir da raiz do checkout:

```sh
CARGO_BUILD_JOBS=1 scripts/cargo-pinned test -p hangar-harness-hooks --lib tests::
```
