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

/// Os 503 do `/input` que o servidor só dá antes de gravar. Lista fechada: a fila da sessão que ainda abre grava e
/// depois pode falhar com o código do ator (`other_terminal_life_changed`, `queue_io`), e isso fica incerto.
pub const INPUT_REFUSED_BEFORE_WRITE: &[&str] = &["runtime_unhealthy", "runtime_unavailable", "runtime_watcher",
    "orq_runs_unavailable", "codex_terminal_unadopted", "codex_sidecar_invalid", "claude_sidecar_invalid",
    "antigravity_sidecar_invalid", "opencode_sidecar_unreadable", "erro_lista_indisponivel", "erro_mux_indisponivel"];

/// Versão da API que o servidor fala; o app nativo compilado exige essa mesma. Suba ao mudar o que o app consome.
pub const CLIENT_API: u32 = 88;
