//! Marcadores e textos canônicos da coordenação verificadora (canal `[filha]` e prefixo `[coord-interno]`).
//! Fonte única para servidor, hooks de `Stop` e contratos de teste compartilhados com o frontend/mobile.

/// Etiqueta de canal gravada nos retornos de filha ligada (`[de: <filha>] [filha] ...`).
pub const CHILD_CHANNEL: &str = "filha";

/// Prefixo das respostas internas da coordenadora enquanto confere, corrige ou aguarda irmãs.
pub const INTERNAL_PREFIX: &str = "[coord-interno]";

/// `true` quando o texto do assistente é uma resposta interna da coordenadora.
pub fn is_internal_reply(text: &str) -> bool {
    text.trim_start().starts_with(INTERNAL_PREFIX)
}

/// Remove `[coord-interno]` do começo para exibição limpa dentro do painel de coordenação.
pub fn strip_internal_prefix(text: &str) -> Option<&str> {
    let rest = text.trim_start().strip_prefix(INTERNAL_PREFIX)?;
    Some(rest.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '-' | '—' | '–')))
}

/// Durante streaming ao vivo, segura a decisão só enquanto o texto começa com prefixo incompleto de `[coord-interno]`.
pub fn needs_prefix_buffer(text: &str) -> bool {
    let trimmed = text.trim_start();
    !trimmed.is_empty()
        && trimmed.starts_with('[')
        && trimmed.len() < INTERNAL_PREFIX.len()
        && INTERNAL_PREFIX.starts_with(trimmed)
}

/// `true` quando o canal extraído de uma mensagem `[de: ...]` é o canal de filha ligada.
pub fn is_child_channel(canal: Option<&str>) -> bool {
    canal == Some(CHILD_CHANNEL)
}

/// Monta a mensagem de retorno com o canal `[filha]` logo após `[de: <origem>]`.
pub fn with_child_channel(header: &str, body: &str) -> String {
    format!("{header} [{CHILD_CHANNEL}] {body}")
}

/// Detecta numa linha bruta de transcript se ela é um retorno `[de: <origem>] [filha] ...`.
pub fn is_child_peer_message(text: &str) -> bool {
    let Some(rest) = text.trim_start().strip_prefix("[de: ") else {
        return false;
    };
    let Some((sender, tail)) = rest.split_once(']') else {
        return false;
    };
    if sender.trim().is_empty() {
        return false;
    }
    let after = tail.trim_start();
    let Some(after_tag) = after.strip_prefix(&format!("[{CHILD_CHANNEL}]")) else {
        return false;
    };
    after_tag.is_empty() || after_tag.starts_with(char::is_whitespace)
}

/// Extrai o nome da filha de um retorno `[de: <filha>] [filha] ...`.
pub fn child_sender(text: &str) -> Option<&str> {
    if !is_child_peer_message(text) {
        return None;
    }
    let rest = text.trim_start().strip_prefix("[de: ")?;
    let (sender, _) = rest.split_once(']')?;
    Some(sender.trim())
}

/// Regra curta injetada uma única vez na sessão coordenadora no primeiro retorno `[filha]`.
/// Vale igualmente para Claude, Codex, Antigravity e demais harnesses.
pub fn coordinator_rules_text() -> &'static str {
    "[regras de coordenação]\n\
- Verifique afirmações técnicas da filha em fonte real (Read/Grep/Bash/testes/git) antes de repassar ao dono; não ecoe sem conferir.\n\
- Se a filha errou, faltou evidência ou abriu dúvida que seu contexto resolve, corrija/responda direto a ela (`send` ou `child_answer`, até 2 rodadas). Só abra `AskUserQuestion` ao dono para decisão real de produto, escopo ou segredo.\n\
- Comece respostas internas (enquanto verifica, corrige ou aguarda irmãs) com `[coord-interno]`: elas ficam no painel de coordenação e não disparam push de término. Responda normalmente (sem `[coord-interno]`) só na entrega final verificada ou ao escalar ao dono."
}

/// Remove o bloco injetado pelo servidor (`[regras de coordenação]` e `[coord: ...]`) ao ler o corpo do retorno.
pub fn strip_coord_metadata(body: &str) -> &str {
    let mut out = body;
    for marker in ["\n\n[regras de coordenação]", "\n\n[coord: ", "\n[coord: "] {
        if let Some((head, _)) = out.split_once(marker) {
            out = head;
        }
    }
    out.trim()
}

/// Rodapé calculado na máquina do pai com as filhas ainda ativas localmente (`linked_by == pai`).
/// Nunca afirma contagem global se houver pares remotos sem confirmação.
pub fn siblings_footer(active_local: &[String], has_remote_peers: bool) -> String {
    if !active_local.is_empty() {
        let names = active_local.join(", ");
        return format!("[coord: outras filhas ainda ativas aqui: {names}]");
    }
    if has_remote_peers {
        return "[coord: nenhuma outra filha ativa aqui; confira filhas em outras máquinas se houver]".to_owned();
    }
    "[coord: nenhuma outra filha ativa aqui]".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_internal_prefix_and_strips_cleanly() {
        assert!(is_internal_reply("[coord-interno] aguardando irmãs"));
        assert!(is_internal_reply("  \n[coord-interno]: conferindo diff"));
        assert!(!is_internal_reply("Aqui está o resumo final [coord-interno]"));
        assert_eq!(strip_internal_prefix("[coord-interno] aguardando"), Some("aguardando"));
        assert_eq!(strip_internal_prefix("[coord-interno]: — ok"), Some("ok"));
        assert_eq!(strip_internal_prefix("normal"), None);
    }

    #[test]
    fn buffers_only_incomplete_internal_prefix_during_streaming() {
        assert!(needs_prefix_buffer("["));
        assert!(needs_prefix_buffer("[coord"));
        assert!(needs_prefix_buffer("  [coord-intern"));
        assert!(!needs_prefix_buffer("[coord-interno]"));
        assert!(!needs_prefix_buffer("[de: filha]"));
        assert!(!needs_prefix_buffer("normal"));
        assert!(!needs_prefix_buffer(""));
    }

    #[test]
    fn parses_child_peer_message_and_sender() {
        let msg = with_child_channel("[de: dev-api]", "Concluí a rota.");
        assert_eq!(msg, "[de: dev-api] [filha] Concluí a rota.");
        assert!(is_child_peer_message(&msg));
        assert_eq!(child_sender(&msg), Some("dev-api"));

        let remote = "[de: casa::dev-ui] [filha]\nLinha 2";
        assert!(is_child_peer_message(remote));
        assert_eq!(child_sender(remote), Some("casa::dev-ui"));

        assert!(!is_child_peer_message("[de: par-horizontal] [contrato] oi"));
        assert!(!is_child_peer_message("[de: dev-api] [filhas] não casa"));
        assert!(!is_child_peer_message("[grupo: dev-api] [filha] grupo não é 1:1"));
    }

    #[test]
    fn formats_siblings_footer_honestly_for_local_and_remote() {
        assert_eq!(
            siblings_footer(&["ui".into(), "tests".into()], false),
            "[coord: outras filhas ainda ativas aqui: ui, tests]"
        );
        assert_eq!(
            siblings_footer(&[], false),
            "[coord: nenhuma outra filha ativa aqui]"
        );
        assert_eq!(
            siblings_footer(&[], true),
            "[coord: nenhuma outra filha ativa aqui; confira filhas em outras máquinas se houver]"
        );
    }
}
