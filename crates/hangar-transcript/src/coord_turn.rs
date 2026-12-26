//! Acerta o marcador de coordenação que veio no fim da resposta. Fica na leitura porque só ela sabe quem abriu o turno,
//! e assim todos os clientes recebem o texto já no formato que conhecem.
use hangar_api::chat::{ChatEvent, ChatKind};
use hangar_delegation::{coord_marker::{is_automatic_message, settle_trailing_marker}, guidance::without_child_prefix};

/// Quem abriu o turno da última mensagem vista: `None` enquanto a leitura não passou por nenhuma.
#[derive(Default)]
pub(crate) struct CoordTurn {
    from_owner: Option<bool>,
    /// O último evento foi fala do agente: mensagem que chega agora abre turno, e não entra no meio do de antes.
    replied: bool,
    /// `replied` já foi visto acontecer ou deixar de acontecer, e não é só o valor de partida.
    reply_known: bool,
    /// Quem abriu o turno sairia igual com a conversa lida do começo.
    certain: bool,
}

/// `true` para mensagem do dono, `false` para automática, inclusive o aviso de tarefa em segundo plano. Não dizem nada o
/// que não é mensagem, a que ainda espera na fila, o "continue" que o Hangar manda depois de uma queda e a resposta do
/// modo noite.
pub(crate) fn opened_by_owner(ev: &ChatEvent) -> Option<bool> {
    if ev.kind == ChatKind::ToolResult && ev.result.as_deref() == Some("task-notification") {
        return Some(false);
    }
    if ev.kind != ChatKind::UserMsg || ev.queued_delivered == Some(false) {
        return None;
    }
    let text = ev.text.as_deref().filter(|text| !hangar_api::auto_continue::is_auto_continue(text) && !hangar_night::is_answer(text))?;
    let from_parent = without_child_prefix(text).len() != text.len();
    Some(!from_parent && !is_automatic_message(text) && !hangar_night::is_rule(text))
}

impl CoordTurn {
    /// Conta quem abriu o turno. A mensagem automática que entra no meio do turno do dono não o tira dele.
    pub(crate) fn see(&mut self, ev: &ChatEvent) {
        let opener = opened_by_owner(ev);
        self.certain |= opener == Some(true) || opener == Some(false) && self.reply_known && self.replied;
        self.reply_known |= opener.is_some() || ev.is_agent_speech() || ev.kind == ChatKind::ToolUse;
        match opener {
            Some(false) if self.from_owner == Some(true) && !self.replied => {}
            Some(owner) => self.from_owner = Some(owner),
            None => {}
        }
        self.replied = ev.is_agent_speech() || (self.replied && opener.is_none() && ev.kind != ChatKind::ToolUse);
    }

    /// O que foi visto até aqui pode não estar na conversa inteira, ou vir depois de algo que não foi lido.
    pub(crate) fn doubt(&mut self) {
        self.certain = false;
        self.reply_known = false;
    }

    /// `earlier` procura quem abriu o turno antes do trecho lido. Só é chamado com marcador no fim e turno
    /// desconhecido. Sem saber quem abriu, o marcador só sai: melhor um boletim à vista que uma resposta escondida.
    /// Devolve `true` quando acertou o marcador sem a certeza de quem abriu o turno.
    pub(crate) fn apply(&mut self, ev: &mut ChatEvent, earlier: impl FnOnce() -> Option<bool>) -> bool {
        self.see(ev);
        if ev.is_agent_speech()
            && let Some(text) = ev.text.as_deref()
            && let Some(settled) = settle_trailing_marker(text, || *self.from_owner.get_or_insert_with(|| earlier().unwrap_or(true)))
        {
            ev.text = Some(settled);
            return !self.certain;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::{LineParser, Provider};

    const BULLETIN: &str = "[coord-update]\nNada mesclado.";
    const ANSWER: &str = "Nada mesclado.";

    fn last_text(provider: Provider, lines: &[serde_json::Value]) -> String {
        let mut parser = LineParser::new(provider);
        let mut texts = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            let mut evs = parser.feed(format!("{line}\n").as_bytes(), i as u64);
            evs.extend(parser.flush());
            texts.extend(evs.into_iter().filter(|ev| ev.is_agent_speech()).filter_map(|ev| ev.text));
        }
        texts.pop().unwrap()
    }

    fn user(text: &str) -> serde_json::Value { json!({"type":"user","uuid":text,"message":{"role":"user","content":text}}) }
    fn agent(id: &str, block: serde_json::Value) -> serde_json::Value {
        json!({"type":"assistant","uuid":id,"message":{"id":id,"role":"assistant","content":[block]}})
    }
    fn reply() -> serde_json::Value { agent("fim", json!({"type":"text","text":"Nada mesclado.\n\n[coord-update]"})) }
    fn tool() -> serde_json::Value { agent("t", json!({"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}})) }

    #[test]
    fn a_child_message_in_the_middle_does_not_take_the_turn_from_the_owner() {
        let child = user("[de: filha] [filha] PRONTO");
        assert_eq!(last_text(Provider::Claude, &[user("como está?"), tool(), child.clone(), reply()]), ANSWER);
        let done = agent("r", json!({"type":"text","text":"Está indo."}));
        assert_eq!(last_text(Provider::Claude, &[user("como está?"), done, child, reply()]), BULLETIN);
    }

    #[test]
    fn a_background_notice_opens_an_automatic_turn() {
        let done = agent("r", json!({"type":"text","text":"Combinado."}));
        let notice = user("<task-notification>\n<task-id>b1</task-id>\n<status>completed</status>\n<summary>fim</summary>\n</task-notification>");
        assert_eq!(last_text(Provider::Claude, &[user("mescle as 50"), done, notice, reply()]), BULLETIN);
    }

    #[test]
    fn a_subagent_report_opens_an_automatic_turn() {
        for report in ["[de: Área de Testes] [subagente] aprovado", "<subagent_notification>{\"agent_path\":\"/root/a\",\"status\":{\"completed\":\"ok\"}}</subagent_notification>"] {
            assert_eq!(last_text(Provider::Claude, &[user(report), reply()]), BULLETIN, "{report}");
        }
    }

    #[test]
    fn unknown_opener_keeps_the_reply_in_sight() {
        assert_eq!(last_text(Provider::Claude, &[reply()]), ANSWER);
    }

    #[test]
    fn pi_message_released_by_the_flush_counts_as_the_opener() {
        let msg = |id: &str, role: &str, text: &str, stop: Option<&str>| json!({"type":"message","id":id,"timestamp":"2026-12-22T23:00:00Z",
            "message":{"role":role,"content":[{"type":"text","text":text}],"stopReason":stop}});
        let end = |opener: &str| last_text(Provider::Pi, &[msg("u", "user", opener, None), msg("a", "assistant", "Nada mesclado.\n\n[coord-update]", Some("stop"))]);
        assert_eq!(end("[de: filha] [filha] PRONTO"), BULLETIN);
        assert_eq!(end("como está?"), ANSWER);
    }
}
