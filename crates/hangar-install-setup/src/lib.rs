//! O que a instalação e os passos de atualização pediam ao Python: o token de quem não tem `openssl`
//! (`install-token`) e o nome do Tailscale lido do `tailscale status --json` (`tailscale-dns-name`).
//! Cada comando tem um `run` sobre escritores, para os testes, e um `cli` que o `hangar-server` chama.
pub mod tailscale;
pub mod token;
