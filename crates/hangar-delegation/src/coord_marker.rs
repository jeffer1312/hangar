//! Marcadores e textos canônicos da coordenação verificadora (canais `[filha]`/`[filha-recado]` e prefixos `[coord-interno]`/`[coord-update]`).
//! Fonte única para servidor, hooks de `Stop` e contratos de teste compartilhados com o frontend/mobile.

use std::sync::LazyLock;

use regex::Regex;

/// Etiqueta de canal gravada nos retornos automáticos de filha ligada (`[de: <filha>] [filha] ...`).
pub const CHILD_CHANNEL: &str = "filha";

/// Etiqueta de canal gravada nos recados diretos enviados via `send` por uma filha ligada ao próprio pai.
pub const CHILD_DIRECT_CHANNEL: &str = "filha-recado";

/// Etiqueta do relato de um subagente do próprio agente (Antigravity, equipe do Claude). O texto da etiqueta é lido pelos clientes.
pub const SUBAGENT_CHANNEL: &str = "subagente";

/// Prefixo das respostas internas da coordenadora enquanto confere, corrige ou aguarda irmãs.
pub const INTERNAL_PREFIX: &str = "[coord-interno]";

/// Prefixo dos boletins periódicos de andamento/status da coordenadora para o dono.
pub const UPDATE_PREFIX: &str = "[coord-update]";

/// `true` quando o texto do assistente é uma resposta interna da coordenadora (`[coord-interno]`).
pub fn is_internal_reply(text: &str) -> bool {
    text.trim_start().starts_with(INTERNAL_PREFIX)
}

/// `true` quando o texto do assistente é um boletim de andamento da coordenadora (`[coord-update]`).
pub fn is_update_reply(text: &str) -> bool {
    text.trim_start().starts_with(UPDATE_PREFIX)
}

/// `true` quando a resposta pertence apenas ao painel de coordenação (`[coord-interno]` ou `[coord-update]`).
pub fn is_coord_only_reply(text: &str) -> bool {
    is_internal_reply(text) || is_update_reply(text)
}

/// Marcador sozinho na última linha, onde o agente às vezes o põe, com o corpo que veio antes dele.
fn trailing_marker(text: &str) -> Option<(&'static str, &str)> {
    if is_coord_only_reply(text) {
        return None;
    }
    let (body, last) = text.trim_end().rsplit_once('\n')?;
    let marker = [INTERNAL_PREFIX, UPDATE_PREFIX].into_iter().find(|marker| last.trim() == *marker)?;
    Some((marker, body.trim_end()))
}

/// Põe no começo o marcador que veio no fim, onde todos os leitores o procuram. Na resposta a uma mensagem do dono ele
/// só sai: esconder a resposta deixaria o dono sem ela. `None`: nada a acertar.
pub fn settle_trailing_marker(text: &str, answers_owner: impl FnOnce() -> bool) -> Option<String> {
    let (marker, body) = trailing_marker(text)?;
    Some(if answers_owner() { body.to_owned() } else { format!("{marker}\n{body}") })
}

/// Recado de outra sessão ou aviso do app (`[de: …]`, `[grupo: …]`, `[de fora: …]`, `[painel: …]`).
pub static RELAY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\[(de|grupo|de fora|painel):\s*([A-Za-z0-9._:-]{1,64})").unwrap());
/// Aviso que um plugin do Claude Code manda à sessão; os clientes o reconhecem pelo mesmo começo.
static PLUGIN_NOTICE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*The \S+ plugin sent a message:").unwrap());

/// Aviso de plugin: abre um turno, mas não é pedido de ninguém. O plugin do Hangar fica fora: ele leva o que uma pessoa pediu.
pub fn is_plugin_notice(text: &str) -> bool { PLUGIN_NOTICE.is_match(text) && !text.trim_start().starts_with("The hangar plugin ") }

/// Relato de subagente: o nome aceita espaço e acento, e o Codex usa envelope próprio.
static SUBAGENT_REPORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)^\s*(?:\[de: [^\]]+\] \[subagente\]|<subagent_notification>.*</subagent_notification>\s*$)").unwrap());

/// Mensagem que abre o turno sem ser do dono.
pub fn is_automatic_message(text: &str) -> bool { RELAY.is_match(text) || PLUGIN_NOTICE.is_match(text) || SUBAGENT_REPORT.is_match(text) }

fn strip_prefix_body<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let mut rest = text.trim_start().strip_prefix(prefix)?;
    // Remove separadores horizontais só na mesma linha após o prefixo; preserva `-` seguido de
    // dígito/hífen (`-5%`, `--foo`) e remove quebras iniciais sem engolir listas Markdown (`\n- item`).
    loop {
        rest = rest.trim_start_matches([' ', '\t']);
        if let Some(after) = rest
            .strip_prefix(':')
            .or_else(|| rest.strip_prefix('—'))
            .or_else(|| rest.strip_prefix('–'))
        {
            rest = after;
            continue;
        }
        if let Some(after) = rest.strip_prefix('-')
            && (after.is_empty() || after.starts_with([' ', '\t', '\r', '\n']))
        {
            rest = after;
            continue;
        }
        break;
    }
    Some(rest.trim_start_matches(['\r', '\n']))
}

/// Remove `[coord-interno]` do começo para exibição limpa dentro do painel de coordenação.
pub fn strip_internal_prefix(text: &str) -> Option<&str> {
    strip_prefix_body(text, INTERNAL_PREFIX)
}

/// Remove `[coord-update]` do começo para exibição limpa na aba Atualizações do painel.
pub fn strip_update_prefix(text: &str) -> Option<&str> {
    strip_prefix_body(text, UPDATE_PREFIX)
}

/// Remove `[coord-interno]` ou `[coord-update]` do começo da resposta.
pub fn strip_coord_prefix(text: &str) -> Option<&str> {
    strip_internal_prefix(text).or_else(|| strip_update_prefix(text))
}

/// Durante streaming ao vivo, segura a decisão só enquanto o texto começa com prefixo incompleto
/// de `[coord-interno]` ou `[coord-update]`.
pub fn needs_prefix_buffer(text: &str) -> bool {
    let trimmed = text.trim_start();
    if trimmed.is_empty() || !trimmed.starts_with('[') {
        return false;
    }
    [INTERNAL_PREFIX, UPDATE_PREFIX]
        .iter()
        .any(|prefix| trimmed.len() < prefix.len() && prefix.starts_with(trimmed))
}

/// `true` quando o canal extraído de uma mensagem `[de: ...]` é de filha ligada (retorno ou recado direto).
pub fn is_child_channel(canal: Option<&str>) -> bool {
    matches!(canal, Some(CHILD_CHANNEL | CHILD_DIRECT_CHANNEL))
}

/// Monta a mensagem de retorno automático com o canal `[filha]` logo após `[de: <origem>]`.
pub fn with_child_channel(header: &str, body: &str) -> String {
    format!("{header} [{CHILD_CHANNEL}] {body}")
}

/// Monta a mensagem de recado direto de filha com o canal `[filha-recado]` logo após `[de: <origem>]`.
pub fn with_child_direct_channel(header: &str, body: &str) -> String {
    format!("{header} [{CHILD_DIRECT_CHANNEL}] {body}")
}

/// Extrai `(remetente, resto)` de uma mensagem 1:1 `[de: <remetente>] <resto>`.
pub fn parse_peer_header(text: &str) -> Option<(&str, &str)> {
    let rest = text.trim_start().strip_prefix("[de: ")?;
    let (sender, tail) = rest.split_once(']')?;
    let sender = sender.trim();
    if sender.is_empty() {
        return None;
    }
    Some((sender, tail.trim_start()))
}

/// O mesmo de um aviso de grupo `[grupo: <remetente>] <resto>`.
pub fn parse_group_header(text: &str) -> Option<(&str, &str)> {
    let (sender, tail) = text.trim_start().strip_prefix("[grupo: ")?.split_once(']')?;
    let sender = sender.trim();
    (!sender.is_empty()).then_some((sender, tail.trim_start()))
}

fn strip_child_channel_tag(after_header: &str) -> Option<(&'static str, &str)> {
    for tag in [CHILD_CHANNEL, CHILD_DIRECT_CHANNEL] {
        if let Some(after_tag) = after_header
            .strip_prefix('[')
            .and_then(|s| s.strip_prefix(tag))
            .and_then(|s| s.strip_prefix(']'))
            && (after_tag.is_empty() || after_tag.starts_with(char::is_whitespace))
        {
            return Some((tag, after_tag.trim_start()));
        }
    }
    None
}

/// Detecta numa linha bruta de transcript se ela é uma mensagem de filha ligada
/// (`[de: <origem>] [filha] ...` ou `[de: <origem>] [filha-recado] ...`).
pub fn is_child_peer_message(text: &str) -> bool {
    parse_peer_header(text).is_some_and(|(_, after)| strip_child_channel_tag(after).is_some())
}

/// Extrai o nome da filha de uma mensagem `[de: <filha>] [filha|filha-recado] ...`.
pub fn child_sender(text: &str) -> Option<&str> {
    let (sender, after) = parse_peer_header(text)?;
    strip_child_channel_tag(after)?;
    Some(sender)
}

/// Extrai o corpo após `[de: <filha>] [filha|filha-recado]` para análise de conteúdo.
pub fn child_peer_body(text: &str) -> Option<&str> {
    let (_, after) = parse_peer_header(text)?;
    let (_, body) = strip_child_channel_tag(after)?;
    Some(body)
}

fn promote_with_channel<'a>(text: &'a str, channel: &str) -> Option<(String, &'a str)> {
    let (sender, after) = parse_peer_header(text)?;
    if strip_child_channel_tag(after).is_some() {
        return None;
    }
    let promoted = if after.is_empty() {
        format!("[de: {sender}] [{channel}]")
    } else {
        format!("[de: {sender}] [{channel}] {after}")
    };
    Some((promoted, sender))
}

/// Promove uma mensagem 1:1 sem canal de filha (`[de: <filha>] <corpo>`) para `[de: <filha>] [filha-recado] <corpo>`.
/// Retorna `None` se não for `[de: ...]` ou se já tiver `[filha]`/`[filha-recado]`.
pub fn promote_to_child_direct(text: &str) -> Option<(String, &str)> {
    promote_with_channel(text, CHILD_DIRECT_CHANNEL)
}

/// Promove um retorno automático sem canal de filha (`[de: <filha>] <corpo>`, vindo de filha remota
/// com Beta desligado) para `[de: <filha>] [filha] <corpo>`, preservando a origem automática.
pub fn promote_to_child_return(text: &str) -> Option<(String, &str)> {
    promote_with_channel(text, CHILD_CHANNEL)
}

/// Regra curta injetada uma única vez na sessão coordenadora no primeiro retorno/recado de filha.
/// Vale igualmente para Claude, Codex, Antigravity e demais harnesses.
pub fn coordinator_rules_text() -> &'static str {
    "[regras de coordenação]\n\
- Verifique afirmações técnicas da filha em fonte real (Read/Grep/Bash/testes/git) antes de repassar ao dono; não ecoe sem conferir.\n\
- Se a filha errou, faltou evidência ou abriu dúvida que seu contexto resolve, corrija/responda direto a ela (`send` ou `child_answer`, até 2 rodadas). Só abra `AskUserQuestion` ao dono para decisão real de produto, escopo ou segredo.\n\
- Comece respostas internas (enquanto verifica, corrige ou aguarda irmãs) com `[coord-interno]` e boletins periódicos de andamento/status para o dono com `[coord-update]`: ambos ficam no painel de coordenação e não disparam push de término. O marcador é a primeira coisa da mensagem, nunca a última, e não entra na resposta a uma mensagem do dono. Responda normalmente (sem prefixo) só na entrega final verificada ou ao escalar decisão/dúvida ao dono."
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
    fn trailing_marker_moves_to_the_start_unless_it_answers_the_owner() {
        let text = "Ainda 0 de 50.\n\n[coord-update]\n";
        let moved = settle_trailing_marker(text, || false).unwrap();
        assert!(is_update_reply(&moved));
        assert_eq!(strip_update_prefix(&moved), Some("Ainda 0 de 50."));
        assert_eq!(settle_trailing_marker(text, || true).as_deref(), Some("Ainda 0 de 50."));
        assert!(is_internal_reply(&settle_trailing_marker("Conferido.\n[coord-interno]", || false).unwrap()));
        for kept in ["[coord-update] pronto", "O marcador é [coord-update]", "[coord-update]", "Resposta comum"] {
            assert_eq!(settle_trailing_marker(kept, || false), None, "{kept}");
        }
    }

    #[test]
    fn detects_internal_and_update_prefixes_and_strips_cleanly() {
        assert!(is_internal_reply("[coord-interno] aguardando irmãs"));
        assert!(is_internal_reply("  \n[coord-interno]: conferindo diff"));
        assert!(!is_internal_reply("Aqui está o resumo final [coord-interno]"));
        assert_eq!(strip_internal_prefix("[coord-interno] aguardando"), Some("aguardando"));
        assert_eq!(strip_internal_prefix("[coord-interno]: — ok"), Some("ok"));
        assert_eq!(strip_internal_prefix("normal"), None);

        assert!(is_update_reply("[coord-update] C5 conferido no código"));
        assert!(is_update_reply(" \n[coord-update]: resumo"));
        assert!(!is_update_reply("[coord-interno] nota"));
        assert!(is_coord_only_reply("[coord-update] boletim"));
        assert!(is_coord_only_reply("[coord-interno] nota"));
        assert!(!is_coord_only_reply("Entrega final verificada."));
        assert_eq!(strip_update_prefix("[coord-update] — C5 pronto"), Some("C5 pronto"));
        assert_eq!(strip_update_prefix("[coord-update] - conferindo"), Some("conferindo"));
        assert_eq!(strip_update_prefix("[coord-update] -5% de memória"), Some("-5% de memória"));
        assert_eq!(strip_update_prefix("[coord-update] --foo bar"), Some("--foo bar"));
        assert_eq!(strip_update_prefix("[coord-update]\n- C5 conferido\n- C6 rodando"), Some("- C5 conferido\n- C6 rodando"));
        assert_eq!(strip_coord_prefix("[coord-update] ok"), Some("ok"));
        assert_eq!(strip_coord_prefix("[coord-interno] ok"), Some("ok"));
    }

    #[test]
    fn buffers_only_incomplete_coord_prefixes_during_streaming() {
        assert!(needs_prefix_buffer("["));
        assert!(needs_prefix_buffer("[coord"));
        assert!(needs_prefix_buffer("  [coord-intern"));
        assert!(needs_prefix_buffer("[coord-updat"));
        assert!(!needs_prefix_buffer("[coord-interno]"));
        assert!(!needs_prefix_buffer("[coord-update]"));
        assert!(!needs_prefix_buffer("[de: filha]"));
        assert!(!needs_prefix_buffer("normal"));
        assert!(!needs_prefix_buffer(""));
    }

    #[test]
    fn parses_child_peer_message_direct_channel_and_promotion() {
        let msg = with_child_channel("[de: dev-api]", "Concluí a rota.");
        assert_eq!(msg, "[de: dev-api] [filha] Concluí a rota.");
        assert!(is_child_peer_message(&msg));
        assert_eq!(child_sender(&msg), Some("dev-api"));
        assert_eq!(child_peer_body(&msg), Some("Concluí a rota."));

        let direct = with_child_direct_channel("[de: dev-web]", "ANDAMENTO W1 pronto");
        assert_eq!(direct, "[de: dev-web] [filha-recado] ANDAMENTO W1 pronto");
        assert!(is_child_peer_message(&direct));
        assert_eq!(child_sender(&direct), Some("dev-web"));
        assert_eq!(child_peer_body(&direct), Some("ANDAMENTO W1 pronto"));
        assert!(is_child_channel(Some(CHILD_DIRECT_CHANNEL)));

        let promoted = promote_to_child_direct("[de: dev-web] ANDAMENTO W1");
        assert_eq!(promoted, Some(("[de: dev-web] [filha-recado] ANDAMENTO W1".into(), "dev-web")));
        let promoted_return = promote_to_child_return("[de: casa::dev-web] Concluído.");
        assert_eq!(promoted_return, Some(("[de: casa::dev-web] [filha] Concluído.".into(), "casa::dev-web")));
        assert_eq!(promote_to_child_direct(&msg), None);
        assert_eq!(promote_to_child_direct(&direct), None);
        assert_eq!(promote_to_child_return(&msg), None);
        assert_eq!(promote_to_child_direct("[grupo: dev-web] oi"), None);

        let remote = "[de: casa::dev-ui] [filha]\nLinha 2";
        assert!(is_child_peer_message(remote));
        assert_eq!(child_sender(remote), Some("casa::dev-ui"));
        assert_eq!(child_peer_body(remote), Some("Linha 2"));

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
