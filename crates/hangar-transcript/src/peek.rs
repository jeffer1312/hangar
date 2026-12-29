//! A espiada numa conversa: as últimas mensagens dentro de um teto de caracteres.
use hangar_api::chat::ChatEvent;

/// Mantém as mais novas que cabem em `max_chars`; `true` = alguma saiu ou foi cortada. Recebe os eventos já passados por
/// `wire::clip_page`.
pub fn clip_peek_events(
    events: Vec<ChatEvent>,
    max_chars: usize,
) -> (Vec<ChatEvent>, bool) {
    let mut kept_rev: Vec<ChatEvent> = Vec::with_capacity(events.len());
    let mut used = 0usize;
    let mut truncated = false;
    for mut ev in events.into_iter().rev() {
        let trimmed = ev.text.as_deref().unwrap_or_default().trim().to_owned();
        let len = trimmed.chars().count();
        if used + len <= max_chars {
            used += len;
            ev.text = Some(trimmed);
            kept_rev.push(ev);
        } else if kept_rev.is_empty() {
            let mut clipped: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
            clipped.push('…');
            ev.text = Some(clipped);
            kept_rev.push(ev);
            truncated = true;
            break;
        } else {
            truncated = true;
            break;
        }
    }
    kept_rev.reverse();
    (kept_rev, truncated)
}
