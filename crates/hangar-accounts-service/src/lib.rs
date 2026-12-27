//! As contas e o que se lê e escolhe com elas: login e renovação, cota, travas e uso das contas; motores locais; catálogos
//! e troca de modelo. Nada aqui conhece o estado do servidor: as sessões vivas respondem por `accounts::runtime::AccountRuntime`.
//!
//! Os módulos têm o nome que tinham no `hangar-server`, que os reexporta no mesmo caminho.
pub mod accounts;
pub mod dictation;
pub mod engines;
pub mod provider_accounts;
pub mod provider_discovery;
pub mod provider_models;
