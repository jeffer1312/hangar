<!-- Trecho movido sem alteração do SKILL.md da skill rust-workspace (full-stack-skills/rust-skills, Apache-2.0; ver ../LICENSE) em 06/12/2026, para o SKILL.md caber nos 24.000 bytes que o Antigravity lê. -->

## Workspace commands cheat sheet

```bash
cargo build --workspace               # build every member (default in virtual manifest)
cargo build -p my-core                # build one member
cargo test --workspace                # test every member
cargo check --workspace               # fast type-check everything
cargo doc --workspace --no-deps       # docs for every member
cargo publish -p my-core              # publish one member
cargo run -p my-cli                   # run a specific binary

cargo workspaces version minor       # bump all members in lockstep (needs cargo-workspaces)
cargo workspaces publish              # publish all members in topological order
```

For batch version bumps and publishes across all members, install [`cargo-workspaces`](https://crates.io/crates/cargo-workspaces).

---
