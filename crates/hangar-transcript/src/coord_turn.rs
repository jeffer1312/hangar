//! Acerta o marcador de coordenação que veio no fim da resposta. Fica na leitura porque só ela sabe quem abriu o turno,
//! e assim todos os clientes recebem o texto já no formato que conhecem.
use hangar_api::chat::{ChatEvent, ChatKind};
use hangar_delegation::{coord_marker::{is_automatic_message, settle_trailing_marker}, guidance::without_child_prefix};

/// Quem abriu o turno da última mensagem vista: `None` enquanto a leitura não passou por nenhuma.
#[derive(Default)]
pub(crate) struct CoordTurn {
    from_owner: Option<bool>,
}

/// `true` para mensagem do dono, `false` para automática. O que não é mensagem não diz nada, nem o "continue" que o
/// Hangar manda depois de uma queda: o turno segue sendo o da mensagem de antes.
pub(crate) fn opened_by_owner(ev: &ChatEvent) -> Option<bool> {
    if ev.kind != ChatKind::UserMsg {
        return None;
    }
    let text = ev.text.as_deref().filter(|text| !hangar_api::auto_continue::is_auto_continue(text))?;
    let from_parent = without_child_prefix(text).len() != text.len();
    Some(!from_parent && !is_automatic_message(text) && !hangar_night::is_rule(text))
}

impl CoordTurn {
    /// Mensagem lida que não vai a ninguém: só conta quem abriu o turno.
    pub(crate) fn see(&mut self, ev: &ChatEvent) {
        self.from_owner = opened_by_owner(ev).or(self.from_owner);
    }

    /// `earlier` procura quem abriu o turno antes do trecho lido. Só é chamado com marcador no fim e turno
    /// desconhecido; sem resposta, vale o que o agente marcou.
    pub(crate) fn apply(&mut self, ev: &mut ChatEvent, earlier: impl FnOnce() -> Option<bool>) {
        if let Some(owner) = opened_by_owner(ev) {
            self.from_owner = Some(owner);
        } else if ev.is_agent_speech()
            && let Some(text) = ev.text.as_deref()
            && let Some(settled) = settle_trailing_marker(text, || *self.from_owner.get_or_insert_with(|| earlier().unwrap_or(false)))
        {
            ev.text = Some(settled);
        }
    }
}
