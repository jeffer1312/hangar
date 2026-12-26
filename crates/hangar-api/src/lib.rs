//! Formatos da conversa que o backend manda aos aparelhos (`backend/app/models.py`), lidos e escritos
//! como o pydantic: mesmos nomes e ordem de campos, `null` no que falta, e leitura que ignora campo
//! desconhecido.
pub mod agent_models;
pub mod ask;
pub mod assistant;
pub mod auto_continue;
pub mod central;
pub mod chat;
pub mod computer_use;
pub mod current_tool;
pub mod ext_float;
pub mod lettered;
pub mod night;
pub mod preview;
pub mod session;
pub mod state;
pub mod status;
pub mod workspace;

/// Versão da API que o servidor fala; o app nativo compilado exige essa mesma. Suba ao mudar o que o app consome.
pub const CLIENT_API: u32 = 76;
