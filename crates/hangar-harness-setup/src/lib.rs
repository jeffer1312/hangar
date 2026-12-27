//! O preparo dos agentes nesta máquina: hooks, skills, instruções e barra de cada harness, a integração do Codex e a
//! configuração compartilhada. Nada aqui conhece o estado do servidor: as sessões vivas respondem pelo `AccountRuntime`
//! das contas, e a configuração lê o servidor por `config_sync::runtime::SettingsSource`.
//!
//! Os módulos têm o nome que tinham no `hangar-server`, que os reexporta no mesmo caminho.
pub mod ardia;
pub mod cliproxy_config;
pub mod codex_setup;
pub mod config_sync;
pub mod harness_setup;
