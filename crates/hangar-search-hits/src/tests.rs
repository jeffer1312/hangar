use super::*;
use serde_json::Value;

fn capture(name: &str) -> serde_json::Map<String, Value> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("tests/fixtures/{name}.json"));
    let value: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    value["data"].as_object().unwrap().clone()
}

#[test]
fn search_terms_like_the_python() {
    // SRCH-01 e SRCH-02: `termos()` da captura.
    for (q, want) in capture("termos") {
        let want: Vec<String> = serde_json::from_value(want).unwrap();
        assert_eq!(terms(&q), want, "q={q:?}");
    }
}

#[test]
fn search_snippet_like_the_python() {
    // SRCH-14, 15 e 16: `_snippet(texto, ["meio"])` da captura.
    for (text, want) in capture("snippet") {
        assert_eq!(
            snippet(&text, &["meio".to_owned()]),
            want.as_str().unwrap(),
            "texto={text:?}"
        );
    }
    assert_eq!(
        snippet(&"x ".repeat(200), &["ausente".to_owned()])
            .chars()
            .next(),
        Some('x'),
        "termo não achado começa em 0"
    );
}

#[test]
fn snippet_of_text_that_grows_in_lowercase_keeps_the_term() {
    // `İ` vira dois caracteres em minúsculas: a posição achada passa do fim do texto original.
    let text = format!("{} meio {}", "İ".repeat(300), "x".repeat(10));
    assert_eq!(snippet(&text, &["meio".to_owned()]), "…meio xxxxxxxxxx");
}

fn w(text: &str, q: &str) -> bool {
    whole(text, &terms(q).iter().map(|t| fold(t)).collect::<Vec<_>>())
}

#[test]
fn whole_word_rule() {
    // D28: dobra de `fold`; fronteira = começo, fim ou caractere que não é letra nem dígito.
    assert!(!w("estoura", "tour"));
    assert!(w("o tour", "tour"));
    assert!(w("Tour.", "tour"));
    assert!(w("Ação feita", "acao"));
    assert!(w("acao", "AÇÃO"));
    assert!(!w("reação", "ação"));
    assert!(w("o tour estoura", "tour estoura"));
    assert!(
        !w("o tour estourado", "tour estoura"),
        "só um termo inteiro"
    );
    assert!(w("meu-tour_ok", "tour"), "hífen e sublinhado são fronteira");
    assert!(!w("tour2", "tour"), "dígito não é fronteira");
    assert!(!w("2tour", "tour"));
    assert!(
        w("estoura e tour", "tour"),
        "a ocorrência inteira depois de um pedaço"
    );
    assert!(w("aaa a", "a"));
    assert!(!w("ação", "çã"), "dentro da palavra");
}

fn h(sid: &str, mtime: f64, whole: bool, id: &str) -> Hit {
    Hit {
        project: "-p".into(),
        session_id: sid.into(),
        session_name: None,
        cwd: None,
        line: String::new(),
        mtime,
        live: false,
        role: None,
        event_id: Some(id.into()),
        ts: None,
        provider: "claude".into(),
        conta: String::new(),
        config_dir: None,
        codex_account: None,
        whole,
        name: None,
        preview: None,
    }
}

#[test]
fn order_puts_whole_conversations_first_then_recency_and_caps() {
    // D28: conversas com trecho inteiro por recência, depois as de pedaço; dentro, os inteiros antes.
    let hits = vec![
        h("nova", 3.0, false, "n0"),
        h("meio", 2.0, false, "m0"),
        h("meio", 2.0, true, "m1"),
        h("velha", 1.0, true, "v0"),
        h("velha", 1.0, false, "v1"),
    ];
    let ids = |hits: Vec<Hit>| {
        hits.into_iter()
            .map(|h| h.event_id.unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(order(hits.clone(), 50)), ["m1", "m0", "v0", "v1", "n0"]);
    assert_eq!(ids(order(hits, 3)), ["m1", "m0", "v0"]);
}

#[test]
fn rank_keeps_named_conversations_first_and_removes_duplicate_events_before_the_limit() {
    let hits = vec![
        h("recente", 3.0, false, "r"),
        h("inteira", 2.0, true, "i"),
        h("nome", 1.0, false, "n"),
        h("nome", 1.0, false, "n"),
    ];
    let named = HashSet::from(["nome".to_owned()]);
    let ids: Vec<_> = rank(hits, &named, 2)
        .into_iter()
        .map(|hit| hit.event_id.unwrap())
        .collect();
    assert_eq!(ids, ["n", "i"]);
}

#[test]
fn prefilter_preserves_matches_and_defers_rewritten_messages_to_the_parser() {
    let needles = Needles::new(&["acao".to_owned()]);
    let mut buffer = Vec::new();
    assert_eq!(
        needles.prefilter(br#"{"message":{"content":"a\u00e7\u00e3o"}}"#, &mut buffer),
        Some(true)
    );
    assert_eq!(
        needles.prefilter(br#"{"message":{"content":"ausente"}}"#, &mut buffer),
        Some(false)
    );
    assert_eq!(
        needles.prefilter(
            br#"{"message":{"content":"a<system-reminder>x</system-reminder>cao"}}"#,
            &mut buffer
        ),
        None
    );
    assert_eq!(
        needles.prefilter(br#"{"message":{"content":"\ud800"}}"#, &mut buffer),
        None
    );
    assert!(needles.matches(fold("AÇÃO").as_bytes()));
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config {
        rng_seed: proptest::test_runner::RngSeed::Fixed(29),
        ..Default::default()
    })]
        #[test]
        fn snippet_never_panics(text in "\\PC{0,400}", grown in 0usize..300, term in "\\PC{1,8}") {
            let text = format!("{}{text}", "İ".repeat(grown));
            let result = snippet(&text, &[term.to_lowercase()]);
            proptest::prop_assert!(result.chars().count() <= 242);
            proptest::prop_assert!(!result.contains('\n'));
        }
}
