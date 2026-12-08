//! Envelope `<hangar-handoff-context …>` que o Hangar põe na frente da primeira mensagem depois de uma troca de
//! agente ou de máquina. O modelo lê; a tela não mostra.

pub const HANDOFF_OPEN_PREFIX: &str = "<hangar-handoff-context";
pub const HANDOFF_CLOSE_TAG: &str = "</hangar-handoff-context>";

/// Monta o envelope com os atributos e o corpo.
pub fn envelope(attributes: &str, body: &str) -> String {
    // Neutraliza marcas literais no corpo para que só o envelope abra e feche o bloco.
    let body = body
        .replace(HANDOFF_OPEN_PREFIX, "&lt;hangar-handoff-context")
        .replace(HANDOFF_CLOSE_TAG, "&lt;/hangar-handoff-context&gt;");
    if body.is_empty() {
        format!("<hangar-handoff-context {attributes}>\n</hangar-handoff-context>")
    } else {
        format!("<hangar-handoff-context {attributes}>\n{body}\n</hangar-handoff-context>")
    }
}

/// Remove o envelope `<hangar-handoff-context ...>...</hangar-handoff-context>` do começo do texto e as linhas em
/// branco seguintes.
///
/// O Hangar só injeta o envelope prefixando o pedido; a tag em qualquer outro ponto é citação da pessoa e fica.
pub fn strip_inline_dossier(text: &str) -> String {
    let start = text.len() - text.trim_start().len();
    let cursor = envelope_end(text, start);
    if cursor == start {
        return text.to_owned();
    }
    format!("{}{}", &text[..start], &text[cursor..])
}

/// O começo do texto até o fim do último envelope e das linhas em branco seguintes; vazio sem envelope.
pub fn leading_envelopes(text: &str) -> &str {
    let start = text.len() - text.trim_start().len();
    let cursor = envelope_end(text, start);
    if cursor == start { "" } else { &text[..cursor] }
}

fn envelope_end(text: &str, start: usize) -> usize {
    let mut cursor = start;
    // Trocas encadeadas podem empilhar envelopes no começo.
    while let Some(end) = leading_envelope_end(&text[cursor..]) {
        cursor = skip_following_blank_lines(text, cursor + end);
    }
    cursor
}

/// Fim do envelope que abre o texto: a tag de abertura numa linha só e a primeira tag de fechamento depois dela,
/// que é a real porque `envelope` neutraliza as do corpo.
fn leading_envelope_end(text: &str) -> Option<usize> {
    let after_prefix = HANDOFF_OPEN_PREFIX.len();
    let rest = text.strip_prefix(HANDOFF_OPEN_PREFIX)?;
    if !rest.chars().next().is_some_and(|ch| ch == '>' || ch.is_whitespace()) {
        return None;
    }
    let line_end = rest.find('\n').unwrap_or(rest.len());
    let content_start = after_prefix + rest[..line_end].find('>')? + 1;
    let close = text[content_start..].find(HANDOFF_CLOSE_TAG)?;
    Some(content_start + close + HANDOFF_CLOSE_TAG.len())
}

fn skip_following_blank_lines(text: &str, mut index: usize) -> usize {
    while index < text.len() {
        let rest = &text[index..];
        if let Some(newline) = rest.find('\n') {
            if rest[..newline].trim().is_empty() {
                index += newline + 1;
            } else {
                break;
            }
        } else if rest.trim().is_empty() {
            index = text.len();
        } else {
            break;
        }
    }
    index
}
