# Instruções do Codex

`hangar-codex-instructions` separa do servidor a leitura TOML, a descoberta dos
escopos dos projetos e a composição das instruções com importações. É um crate de
execução sobre `hangar-core`, sem dependência de `hangar-server`.

- `toml::parse`, `toml::read` e `toml::read_typed` preservam inteiros largos. A
  leitura tipada conserva também os tipos temporais por caminho e os números não
  finitos pelo codec compartilhado.
- `projects::scopes` combina os projetos configurados com os registros de autoria,
  ou usa somente a pasta explícita. A leitura dos registros é fornecida pelo
  servidor. Os ancestrais param na raiz Git mais próxima.
- `render` expande importações de forma iterativa, preserva o texto dos ciclos e
  recebe do servidor a resolução de importações e de identidade dos caminhos.

O servidor mantém a política de sincronização, as travas da conta, o ambiente,
a execução do Git e as escritas comparadas dos aliases e seus registros. O tipo
`Error` é reexportado por `codex_setup::files`, preservando os casos e a apresentação
já usados pelos consumidores.

Provas focadas, a partir da raiz do checkout:

```sh
CARGO_BUILD_JOBS=1 scripts/cargo-pinned test --locked -p hangar-codex-instructions --lib --test instructions
```

A prova com dados reais é manual. O exemplo exige os dois caminhos, não consulta
`HOME` e não exibe o conteúdo lido. Ele confere a leitura tipada e a composição da
fonte sem expansão de importações; os testes temporários cobrem a expansão.
O alvo tem `test = false`, para não executar essa prova no `cargo test` do CI.

```sh
CARGO_BUILD_JOBS=1 scripts/cargo-pinned build --locked -p hangar-codex-instructions --example read_inputs
crates/target/debug/examples/read_inputs caminho/config.toml caminho/CLAUDE.md
```
