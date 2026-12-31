//! O que o Assistente do Hangar empresta à chamada do dono: o que ele sabe, a Memória do Hangar e as ferramentas dele. A voz é
//! o mesmo Assistente, falado; o servidor monta isto, porque o banco e a memória são dele.
use crate::memory::Kind;
use futures_util::future::BoxFuture;
use serde_json::Value;
use std::sync::Arc;

/// A sessão de que a conversa trata, como a Memória a recebe: a de outra máquina leva o servidor na frente, porque aqui pode haver
/// uma de mesmo nome em outro projeto.
pub(crate) fn memory_session(server: &str, name: &str) -> String {
    if server.is_empty() || name.is_empty() { name.to_owned() } else { format!("{server}::{name}") }
}

/// Pedido do `remember`. `session`: a sessão de que a conversa trata ([`memory_session`]), para o fato de projeto.
#[derive(Clone, Debug, PartialEq)]
pub struct Remember { pub kind: Kind, pub text: String, pub replaces: Option<String>, pub session: String }

/// A nota gravada: o id e onde ela ficou, em frase para o organizador.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved { pub id: String, pub place: String }

/// A Memória do Hangar. `None` em toda resposta = desligada nesta máquina: vale o arquivo da voz.
pub trait SharedMemory: Send + Sync {
    fn remember(&self, note: Remember) -> BoxFuture<'_, Option<Result<Saved, String>>>;
    fn forget(&self, id: String, session: String) -> BoxFuture<'_, Option<Result<(), String>>>;
    /// As notas do momento, uma por linha e sem id: é o que a voz lembra sem o organizador. Vazio com a memória desligada.
    fn notes(&self) -> BoxFuture<'_, Vec<String>>;
}

#[derive(Clone)]
pub struct AssistantKit {
    /// Instruções, notas, pendências e memória do Assistente, ou o que falta e por quê.
    pub context: String,
    /// Preferências sobre como a voz fala, guardadas na Memória do Hangar.
    pub prefs: Vec<String>,
    /// A memória já conhece o dono: sem o convite da primeira conversa.
    pub known: bool,
    pub memory: Arc<dyn SharedMemory>,
    /// Entrada do MCP com as ferramentas do Assistente; `None` com ele desligado ou noutra máquina.
    pub mcp: Option<Value>,
}

/// Id do arquivo da voz (`m12`); o da Memória do Hangar é `camada:nota` ou `categoria/nota`.
pub fn is_voice_file_id(id: &str) -> bool {
    id.strip_prefix('m').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_voice_file_ids_are_told_from_the_memory_notes() {
        for id in ["m1", "m40"] { assert!(super::is_voice_file_id(id), "{id}"); }
        for id in ["", "m", "m1a", "pessoal:notes/m1", "notes/m1", "memoria"] { assert!(!super::is_voice_file_id(id), "{id}"); }
    }
}
