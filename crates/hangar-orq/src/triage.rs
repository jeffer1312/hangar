//! As regras medidas do condutor, usadas também na leitura da linha do tempo.
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;
static RULES: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("fixtures/triage-rules.json")).unwrap());
static STATUS: LazyLock<Vec<(String, Regex)>> = LazyLock::new(|| {
    super::array(&RULES["status"])
        .iter()
        .map(|v| {
            (
                super::text(&v[0]).to_owned(),
                Regex::new(&format!("(?im){}", super::text(&v[1]))).unwrap(),
            )
        })
        .collect()
});
static VETO: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    super::array(&RULES["veto"])
        .iter()
        .enumerate()
        .filter(|(i, _)| !matches!(i, 2 | 12))
        .map(|(_, v)| Regex::new(&format!("(?im){}", super::text(v))).unwrap())
        .collect()
});
static WAITING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?im)\b(aguardo|espero|aguardando)\b").unwrap());
static ALLOWED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(veredito|parecer|revisor|a revis)").unwrap());
static NOTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?im)\bNOTED\b").unwrap());
static ADDRESSED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?im)para ti\b|\b[ée] teu\b|\b[ée] tua\b").unwrap());
pub fn decide(text: &str) -> (&'static str, Option<String>) {
    if text.chars().count() > 600 || VETO.iter().any(|r| r.is_match(text)) {
        return ("wake", None);
    }
    for m in WAITING.find_iter(text) {
        let tail = text[m.end()..].split(['.', '\n']).next().unwrap_or("");
        let ok = ALLOWED.find_iter(tail).any(|a| {
            tail[..a.start()].chars().count() <= 30
                && !(a.as_str().eq_ignore_ascii_case("revisor")
                    && tail[a.end()..].get(..4).is_some_and(|prefix| prefix.eq_ignore_ascii_case(" que")))
        });
        if !ok {
            return ("wake", None);
        }
    }
    if NOTED.find_iter(text).any(|m| {
        let prefix = &text[..m.start()];
        !prefix.ends_with("0 ")
            || prefix[..prefix.len().saturating_sub(2)]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
    }) || ADDRESSED.is_match(text)
    {
        return ("wake", None);
    }
    for (category, rx) in STATUS.iter() {
        if rx.is_match(text) {
            return ("drop", Some(category.clone()));
        }
    }
    ("wake", None)
}

#[cfg(test)]
mod tests {
    #[test]
    fn or039_waiting_veto_is_case_insensitive() {
        let cases = [
            ("ack; aguardo revisor que analise", "wake", None),
            ("ack; aguardo revisor QUE analise", "wake", None),
            ("ack; aguardo REVISOR Que analise", "wake", None),
            ("ACK; AGUARDO REVISOR QUE analise", "wake", None),
            ("ack; espero Revisor qUe analise", "wake", None),
            ("ack; aguardando revisor Que analise", "wake", None),
            ("ack; aguardo revisor", "drop", Some("ack")),
            ("ack; aguardo REVISOR", "drop", Some("ack")),
            ("ack; aguardo PARECER", "drop", Some("ack")),
            ("ack; aguardo VEREDITO", "drop", Some("ack")),
            ("ack; aguardo revisor. QUE analise", "drop", Some("ack")),
            ("ack; aguardo revisor\nQUE analise", "drop", Some("ack")),
            ("ack; aguardo revisor  QUE analise", "drop", Some("ack")),
            ("ack; aguardo revisor queijo", "wake", None),
        ];
        for (text, verdict, category) in cases {
            let (got, got_category) = super::decide(text);
            assert_eq!((got, got_category.as_deref()), (verdict, category), "{text}");
        }
    }

    #[test]
    fn status_drops_and_veto_size_or_unknown_wake() {
        let long = format!("janela de prova fechada. {}", "x".repeat(700));
        let cases = [
            ("janela de prova fechada", "drop", Some("janela")),
            ("T4 rodada 2 entregue ao revisor", "drop", Some("entrega")),
            ("APROVA T5 r2 enviado ao executor", "drop", Some("veredito")),
            // Cada um abaixo casaria um status; o veto ou o tamanho acorda.
            ("[decisao] janela de prova fechada", "wake", None),
            (long.as_str(), "wake", None),
            ("Peço a tela", "wake", None),
            ("APROVA T5 r2 enviado ao executor. NOTED 1 é teu", "wake", None),
            ("ok", "wake", None),
        ];
        for (text, verdict, category) in cases {
            let (got, got_category) = super::decide(text);
            assert_eq!((got, got_category.as_deref()), (verdict, category), "{text}");
        }
    }

    #[test]
    fn the_size_limit_is_600_characters() {
        let base = "janela de prova fechada";
        let pad = |total: usize| format!("{base}{}", " ".repeat(total - base.chars().count()));
        assert_eq!(super::decide(&pad(600)).0, "drop");
        assert_eq!(super::decide(&pad(601)).0, "wake");
    }

    /// Conversa privada classificada à mão: fica fora do git, e o teste não confere nada onde ela falta.
    #[test]
    fn no_labeled_message_that_needed_the_arbiter_is_dropped() {
        let path = crate::home().join(".hangar/orq/jev-calibracao/regex/labeled.json");
        let Ok(raw) = std::fs::read_to_string(&path) else {
            eprintln!("{} ausente (conversa privada, fora do git)", path.display());
            return;
        };
        let rows: Vec<serde_json::Value> = serde_json::from_str(&raw).expect("labeled.json é uma lista");
        let wrong: Vec<&serde_json::Value> = rows
            .iter()
            .filter(|row| row["label"] == "wake" && super::decide(crate::text(&row["text"])).0 == "drop")
            .map(|row| &row["id"])
            .collect();
        assert!(wrong.is_empty(), "{wrong:?}");
    }
}
