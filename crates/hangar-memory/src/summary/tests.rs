use super::*;

#[test]
fn memory_summary_excludes_a_shared_life_across_restart() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path();
    assert!(!excluded(dir, "k:atual"));
    exclude(dir, "k:atual").unwrap();
    assert!(excluded(dir, "k:atual"));
    assert!(!excluded(dir, "k:nova"));
    assert!(excluded(dir, ""));
}

#[test]
fn memory_summary_incremental_retries_without_replaying_a_transferred_turn() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let prepare = || {
        let mut capture = Capture::begin(&store, "key-a", "tema").unwrap();
        capture.observe("msg1", Role::User, "Decidi usar a fila");
        capture.observe("msg2", Role::Assistant, "token=sintetico");
        capture.observe(
            "msg3",
            Role::User,
            "Memória privada do projeto no Hangar. Exemplo injetado",
        );
        capture
    };
    let batch = prepare();
    assert!(!batch.ready(false).unwrap());
    assert!(batch.ready(true).unwrap());
    assert!(!batch.input().contains("sintetico"));
    assert!(!batch.input().contains("injetado"));
    assert!(
        batch
            .commit(
                &store,
                "claude",
                "conversa",
                r#"{"summary":"x","sources":[9],"decisions":[]}"#
            )
            .is_err()
    );
    assert!(store.search("", 4).unwrap().is_empty());
    assert_eq!(prepare().input(), batch.input());

    let output = r#"{"summary":"Objetivo inicial","sources":[1],"decisions":[1]}"#;
    batch.commit(&store, "claude", "conversa", output).unwrap();
    batch.commit(&store, "claude", "conversa", output).unwrap();
    let hits = store.search("", 4).unwrap();
    assert_eq!(hits.len(), 2);
    assert!(
        hits.iter()
            .any(|n| n.kind == Kind::Decision && n.body == "Decidi usar a fila")
    );
    let note = hits.iter().find(|n| n.kind == Kind::Summary).unwrap();
    assert_eq!(note.revision, 1);
    assert!(!prepare().ready(true).unwrap());

    let mut next = Capture::begin(&store, "key-a", "novo-nome").unwrap();
    next.observe(
        "transfer:uuid:claude:msg1",
        Role::User,
        "Decidi usar a fila",
    );
    next.observe(
        "transfer:uuid:claude:msg2",
        Role::Assistant,
        "token=sintetico",
    );
    next.observe(
        "transfer:uuid:codex:msg4",
        Role::User,
        "Existe outra opção?",
    );
    assert!(next.ready(true).unwrap());
    let input = next.input();
    assert!(input.contains("Objetivo inicial"));
    assert!(input.contains("outra opção"));
    assert!(!input.contains("Decidi usar a fila"));
    assert!(next.commit(&store, "codex", "nova", output).is_err());
    next.commit(
        &store,
        "codex",
        "nova",
        r#"{"summary":"Em aberto","sources":[1],"decisions":[]}"#,
    )
    .unwrap();
    assert_eq!(store.history(&note.id).unwrap().len(), 2);
    store.delete(&note.id, 2).unwrap();
    assert!(Capture::begin(&store, "key-a", "renomeada").is_err());
    assert!(Capture::begin(&store, "key-b", "tema").is_ok());
}

#[test]
fn memory_summary_excludes_every_generation_of_a_shared_session() {
    let home = tempfile::tempdir().unwrap();
    let key = "abcdef0123456789abcdef0123456789";
    exclude(home.path(), &format!("k:{key}:g:1")).unwrap();
    assert!(excluded(home.path(), &format!("k:{key}:g:2")));
    assert!(excluded(home.path(), &format!("k:{key}")));
    assert!(!excluded(home.path(), "k:outra"));
}

#[test]
fn memory_summary_pause_skips_the_gap_without_erasing_the_previous_summary() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let mut batch = Capture::begin(&store, "k1", "tema").unwrap();
    batch.observe("1", Role::User, "Objetivo original");
    batch
        .commit(
            &store,
            "claude",
            "sessão",
            r#"{"summary":"Ponto salvo","sources":[1],"decisions":[]}"#,
        )
        .unwrap();

    let mut fresh = Capture::begin(&store, "k1", "tema").unwrap();
    fresh.skip_paused("1");
    fresh.skip_paused("2");
    assert!(!fresh.has_events());
    fresh.observe("3", Role::User, "Ao retomar");
    assert!(matches!(fresh.ready(true), Ok(true)));
    assert!(fresh.input().contains("Ponto salvo"));
    assert!(fresh.input().contains("Ao retomar"));
}

#[test]
fn memory_summary_preserves_the_transferred_source_and_skips_uncertain_decisions() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let mut batch = Capture::begin(&store, "key", "tema").unwrap();
    batch.observe("transfer:abc:claude:msg1", Role::User, "Decidi usar a fila");
    batch.observe("msg2", Role::User, "Vamos usar SQLite");
    batch
        .commit(
            &store,
            "codex",
            "atual",
            r#"{"summary":"Fila","sources":[1],"decisions":[1,2]}"#,
        )
        .unwrap();
    let notes = store.current_notes().unwrap();
    assert_eq!(notes.len(), 2);
    assert!(notes.iter().all(|n| {
        n.evidence
            .as_deref()
            .unwrap()
            .contains("transfer:abc:claude:msg1")
    }));
}

#[test]
fn memory_summary_continues_after_real_codex_normalization() {
    use hangar_conversation_transfer::{SourceProvider, normalize_source};
    use hangar_transcript::{LineParser, Provider};

    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let sid = "00000000-0000-4000-8000-000000000042";
    let line = json!({"type":"response_item","timestamp":"2026-01-01T00:00:00Z",
        "payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Assunto inicial"}]}});
    let raw = format!("{line}\n");
    let original = LineParser::new(Provider::Codex)
        .feed(raw.as_bytes(), 0)
        .remove(0);
    let mut first = Capture::begin(&store, "life", "tema").unwrap();
    first.observe(&original.id, Role::User, original.text.as_deref().unwrap());
    first
        .commit(
            &store,
            "codex",
            sid,
            r#"{"summary":"Conteúdo salvo","sources":[1],"decisions":[]}"#,
        )
        .unwrap();

    let normalized = normalize_source(SourceProvider::Codex, raw.as_bytes(), sid, "/app").unwrap();
    let source = LineParser::new(Provider::Claude)
        .feed(&normalized, 0)
        .remove(0);
    let mut next = Capture::begin(&store, "life", "tema").unwrap();
    next.observe(
        &format!("transfer:abc:codex:{}", source.id),
        Role::User,
        source.text.as_deref().unwrap(),
    );
    next.observe("nova", Role::User, "Continuar no Claude");
    assert!(next.ready(true).unwrap());
    assert!(next.input().contains("Continuar no Claude"));
    assert!(!next.input().contains("Assunto inicial"));
}

#[test]
fn memory_summary_after_clear_starts_new_context_but_a_gap_still_fails() {
    for provider in ["claude", "codex", "antigravity"] {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let mut first = Capture::begin(&store, "life", "tema").unwrap();
        first.observe("old-turn", Role::User, "Primeiro pedido");
        first
            .commit(
                &store,
                provider,
                "before",
                r#"{"summary":"Anterior","sources":[1],"decisions":[]}"#,
            )
            .unwrap();
        let read = |sid: &str| {
            let mut capture = Capture::begin(&store, "life", "tema").unwrap();
            capture.follow_conversation(provider, sid);
            capture.observe("new-turn", Role::User, "Novo pedido");
            capture
        };
        assert!(matches!(read("before").ready(true), Err(Error::Conflict)));
        let cleared = read("after");
        assert!(cleared.ready(true).unwrap());
        assert!(!cleared.input().contains("Anterior"));
        cleared
            .commit(
                &store,
                provider,
                "after",
                r#"{"summary":"Novo","sources":[1],"decisions":[]}"#,
            )
            .unwrap();
        assert_eq!(store.current_notes().unwrap()[0].revision, 2);
    }
}

#[test]
fn memory_summary_rejection_survives_restart_until_new_events() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let prepare = || {
        let mut capture = Capture::begin(&store, "life", "tema").unwrap();
        capture.observe("a", Role::User, "Primeiro pedido");
        capture
    };
    let batch = prepare();
    assert!(!batch.rejected(dir.path()).unwrap());
    batch.reject(dir.path()).unwrap();
    let mut next = prepare();
    assert!(next.rejected(dir.path()).unwrap());
    next.observe("b", Role::User, "Novo pedido");
    assert!(!next.rejected(dir.path()).unwrap());
}

#[test]
fn memory_summary_extracts_categorized_entries_deduplicates_topics_and_skips_trivial() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());

    // 1) Conversa trivial não cria nota vazia e devolve Skipped.
    let mut trivial = Capture::begin(&store, "trivial-life", "oi").unwrap();
    trivial.observe("m1", Role::User, "oi, tudo bem?");
    trivial.observe("m2", Role::Assistant, "Tudo certo!");
    let outcome = trivial
        .commit_outcome(
            &store,
            "claude",
            "conv-trivial",
            r#"```json
{"skip":true,"summary":"","sources":[1],"entries":[]}
```"#,
        )
        .unwrap();
    assert_eq!(outcome, CommitOutcome::Skipped);
    assert!(store.current_notes().unwrap().is_empty());

    // 2) Conversa real gera resumo + notas categorizadas (decision, solution, note) sem precisar de "Decidi ".
    let mut real = Capture::begin(&store, "real-life", "deploy").unwrap();
    real.observe(
        "m1",
        Role::User,
        "No cluster de produção, o startupProbe precisa ter 60s senão mata o pod antes de subir.",
    );
    real.observe(
        "m2",
        Role::Assistant,
        "Anotado! Ajustei o chart e confirmei que nunca mexemos em prod sem pedido.",
    );
    let reply = r#"```json
{
  "skip": false,
  "summary": "Ajustado startupProbe do chart e reforçada regra de produção.",
  "sources": [1, 2],
  "entries": [
    {
      "kind": "solution",
      "topic": "k8s-startup-probe",
      "title": "startupProbe curto derruba pod antes de subir",
      "body": "Aumentar o startupProbe do chart para 60s evita reinício prematuro.",
      "sources": [1],
      "related": ["producao-so-com-pedido"]
    },
    {
      "kind": "decision",
      "topic": "producao-so-com-pedido",
      "title": "Nunca alterar cluster de produção sem pedido",
      "body": "Mudanças no cluster de produção exigem pedido explícito antes de aplicar.",
      "sources": [2]
    }
  ]
}
```"#;
    assert_eq!(
        real.commit_outcome(&store, "claude", "conv-real", reply)
            .unwrap(),
        CommitOutcome::Saved
    );
    let notes = store.current_notes().unwrap();
    assert_eq!(notes.len(), 3);
    let sol_first = notes
        .iter()
        .find(|n| n.kind == Kind::Solution && n.title.contains("startupProbe"))
        .unwrap();
    let dec_first = notes
        .iter()
        .find(|n| n.kind == Kind::Decision && n.title.contains("produção"))
        .unwrap();
    assert_eq!(sol_first.revision, 1);
    assert_eq!(dec_first.revision, 1);
    let expected_link = crate::store::relative_link(&sol_first.id, &dec_first.id);
    assert!(sol_first.body.contains(&format!(
        "[Nunca alterar cluster de produção sem pedido]({expected_link})"
    )));
    let dec_hit = store.read_hit(&dec_first.id).unwrap();
    assert!(dec_hit.note.backlinks.contains(&sol_first.id));
    let summary_note = notes.iter().find(|n| n.kind == Kind::Summary).unwrap();
    assert!(summary_note.body.contains("startupProbe curto"));
    assert!(summary_note.body.contains("Nunca alterar cluster"));

    // 3) Outra sessão sobre o mesmo tópico atualiza a nota existente (revisão 2) em vez de duplicar!
    let mut second = Capture::begin(&store, "second-life", "deploy-2").unwrap();
    assert!(second.input().contains("existing_notes"));
    second.observe("n1", Role::User, "Na verdade 90s ficou ainda melhor pro startupProbe.");
    let reply2 = r#"{
      "skip": false,
      "summary": "Ajuste fino do startupProbe para 90s.",
      "sources": [1],
      "entries": [
        {
          "kind": "solution",
          "topic": "k8s-startup-probe",
          "title": "startupProbe curto derruba pod antes de subir",
          "body": "Aumentar o startupProbe do chart para 90s evita reinício prematuro.",
          "sources": [1]
        }
      ]
    }"#;
    second
        .commit_outcome(&store, "claude", "conv-real-2", reply2)
        .unwrap();
    let updated = store.current_notes().unwrap();
    // 2 resumos (real-life e second-life) + 2 notas categorizadas (não 3!).
    assert_eq!(updated.len(), 4);
    let sol = updated
        .iter()
        .find(|n| n.kind == Kind::Solution && n.title.contains("startupProbe"))
        .unwrap();
    assert_eq!(sol.revision, 2);
    assert!(sol.body.contains("90s"));
}

#[test]
fn memory_summary_distinguishes_reused_ids_across_antigravity_conversations() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let prepare = |sid: &str, text: &str| {
        let mut batch = Capture::begin(&store, "life", "tema").unwrap();
        batch.follow_conversation("antigravity", sid);
        batch.observe("agy:0", Role::User, text);
        batch
    };
    let output = r#"{"summary":"Decisão","sources":[1],"decisions":[1]}"#;
    prepare("a", "Decidi manter a fila")
        .commit(&store, "antigravity", "a", output)
        .unwrap();
    prepare("b", "Decidi revisar o prazo")
        .reject(dir.path())
        .unwrap();
    let batch = prepare("c", "Decidi ajustar a busca");
    assert!(!batch.rejected(dir.path()).unwrap());
    batch.commit(&store, "antigravity", "c", output).unwrap();
    let decisions = store
        .current_notes()
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == Kind::Decision)
        .count();
    assert_eq!(decisions, 2);
}

#[test]
fn memory_summary_trivial_first_batch_advances_without_creating_a_note() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(&dir.path().join("store"));
    let mut first = Capture::begin(&store, "life", "tema").unwrap();
    first.observe("a", Role::User, "saudacao-trivial");
    let outcome = first
        .commit_outcome(&store, "claude", "conv", r#"{"skip":true}"#)
        .unwrap();
    assert_eq!(outcome, CommitOutcome::Skipped);
    first.skip(dir.path(), 1, "claude", "conv").unwrap();
    assert!(store.current_notes().unwrap().is_empty());

    let prepare = |since| {
        let mut batch = Capture::begin(&store, "life", "tema").unwrap();
        batch.resume_skipped(dir.path(), since).unwrap();
        batch.observe("a", Role::User, "saudacao-trivial");
        batch.observe("b", Role::User, "pedido-relevante");
        batch
    };
    let next = prepare(1);
    assert!(next.ready(true).unwrap());
    assert!(next.input().contains("pedido-relevante"));
    assert!(!next.input().contains("saudacao-trivial"));
    // Outro início de captura não reaproveita a posição antiga.
    assert!(prepare(2).input().contains("saudacao-trivial"));
}

#[test]
fn memory_summary_trivial_batch_after_clear_is_not_offered_again() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(&dir.path().join("store"));
    let mut first = Capture::begin(&store, "life", "tema").unwrap();
    first.observe("old", Role::User, "Primeiro pedido");
    first
        .commit(
            &store,
            "claude",
            "before",
            r#"{"summary":"Anterior","sources":[1],"decisions":[]}"#,
        )
        .unwrap();

    let prepare = |sid: &str| {
        let mut batch = Capture::begin(&store, "life", "tema").unwrap();
        batch.follow_conversation("claude", sid);
        batch.resume_skipped(dir.path(), 1).unwrap();
        batch.observe("a", Role::User, "saudacao-trivial");
        batch
    };
    let cleared = prepare("after");
    assert!(cleared.ready(true).unwrap());
    let outcome = cleared
        .commit_outcome(&store, "claude", "after", r#"{"skip":true}"#)
        .unwrap();
    assert_eq!(outcome, CommitOutcome::Skipped);
    cleared.skip(dir.path(), 1, "claude", "after").unwrap();

    // O resumo anterior já tem revisão, mas o marcador desta conversa vale depois do /clear.
    let mut next = prepare("after");
    next.observe("b", Role::User, "pedido-relevante");
    assert!(next.ready(true).unwrap());
    assert!(next.input().contains("pedido-relevante"));
    assert!(!next.input().contains("saudacao-trivial"));
    // Depois de outro /clear, o marcador da conversa anterior não vale.
    assert!(prepare("other").input().contains("saudacao-trivial"));
}

#[test]
fn memory_summary_entries_keep_pinned_and_superseded_notes_and_need_a_source() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store
        .save(Draft {
            id: Some("solutions/probe".into()),
            title: "Probe fixada".into(),
            body: "texto revisado".into(),
            kind: Kind::Solution,
            pinned: true,
            ..Default::default()
        })
        .unwrap();
    store
        .save(Draft {
            id: Some("notes/antiga".into()),
            title: "Antiga".into(),
            body: "texto superado".into(),
            kind: Kind::Note,
            validity: Validity::Superseded,
            ..Default::default()
        })
        .unwrap();
    // Além do corte do ID e com os mesmos 80 primeiros caracteres.
    let long = "a".repeat(90);
    let mut batch = Capture::begin(&store, "life", "tema").unwrap();
    batch.observe("m1", Role::User, "contexto do lote");
    let reply = serde_json::json!({
        "summary": "Resumo do lote",
        "sources": [1],
        "entries": [
            {"kind":"solution","topic":"probe","title":"Probe","body":"novo texto","sources":[1]},
            {"kind":"note","topic":"antiga","title":"Antiga","body":"reativada","sources":[1]},
            {"kind":"note","topic":"sem-fonte","title":"Sem fonte","body":"x","sources":[9]},
            {"kind":"note","topic":format!("{long}-um"),"title":"Longa um","body":"um","sources":[1]},
            {"kind":"note","topic":format!("{long}-dois"),"title":"Longa dois","body":"dois","sources":[1]}
        ]
    });
    batch
        .commit_outcome(&store, "claude", "conv", &reply.to_string())
        .unwrap();
    let pinned = store.get("solutions/probe").unwrap();
    assert_eq!((pinned.revision, pinned.body.as_str()), (1, "texto revisado"));
    let old = store.get("notes/antiga").unwrap();
    assert_eq!(old.revision, 1);
    assert_eq!(old.validity, Validity::Superseded);
    let notes = store.current_notes().unwrap();
    assert!(!notes.iter().any(|n| n.title == "Sem fonte"));
    assert!(notes.iter().any(|n| n.title == "Longa um"));
    assert!(notes.iter().any(|n| n.title == "Longa dois"));
    let summary = notes.iter().find(|n| n.kind == Kind::Summary).unwrap();
    assert!(summary.body.contains("solutions/probe"));
}

#[test]
fn memory_summary_candidates_follow_the_batch_subject_not_only_the_newest_notes() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let old = store
        .save(Draft {
            id: Some("solutions/pgbouncer-conexoes-longas".into()),
            title: "Pgbouncer derruba conexões longas".into(),
            body: "Em modo transaction o pgbouncer corta conexões longas; usar modo session no worker.".into(),
            kind: Kind::Solution,
            ..Default::default()
        })
        .unwrap();
    for n in 0..40 {
        store
            .save(Draft {
                id: Some(format!("notes/fila-{n}")),
                title: format!("Fila de mensagens {n}"),
                body: format!("Convenção {n} da fila de mensagens."),
                kind: Kind::Note,
                ..Default::default()
            })
            .unwrap();
    }
    let mut batch = Capture::begin(&store, "life", "tema").unwrap();
    batch.observe("m1", Role::User, "O pgbouncer voltou a derrubar conexões longas do worker.");
    batch.observe("m2", Role::Assistant, "As conexões longas caem porque o pgbouncer está em transaction.");
    // Só as recentes antes de conhecer o assunto do lote.
    assert!(!batch.input().contains(&old.id));
    batch.relate(&store);
    let input = batch.input();
    assert!(input.contains(&old.id));
    assert!(input.contains("usar modo session"));
    assert!(input.contains("existing_notes"));
}

#[test]
fn memory_summary_updates_the_shown_id_with_its_folder_and_keeps_its_kind() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store
        .save(Draft {
            id: Some("solutions/k8s-startup-probe".into()),
            title: "startupProbe curto derruba pod".into(),
            body: "Aumentar o startupProbe para 60s.".into(),
            kind: Kind::Solution,
            ..Default::default()
        })
        .unwrap();
    let mut batch = Capture::begin(&store, "life", "deploy").unwrap();
    batch.observe("m1", Role::User, "O startupProbe de 60s ainda derruba o pod; 90s resolveu.");
    batch.relate(&store);
    let reply = json!({
        "summary": "Ajuste do startupProbe.",
        "sources": [1],
        "entries": [
            {"kind":"note","topic":"solutions/k8s-startup-probe","title":"startupProbe curto derruba pod",
             "body":"Aumentar o startupProbe para 90s.","sources":[1]}
        ]
    });
    batch
        .commit_outcome(&store, "claude", "conv", &reply.to_string())
        .unwrap();
    let note = store.get("solutions/k8s-startup-probe").unwrap();
    assert_eq!((note.revision, note.kind), (2, Kind::Solution));
    assert!(note.body.contains("90s"));
    assert!(store.get("solutions/solutions-k8s-startup-probe").is_err());
    assert!(store.get("notes/k8s-startup-probe").is_err());
    assert!(store.get("notes/solutions-k8s-startup-probe").is_err());
}

#[test]
fn memory_summary_appends_to_a_cut_candidate_instead_of_erasing_its_body() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let long = format!("Regra do índice git. {}", "Detalhe antigo que precisa ficar. ".repeat(20));
    store
        .save(Draft {
            id: Some("decisions/index-lock".into()),
            title: "Index lock do git".into(),
            body: long.clone(),
            kind: Kind::Decision,
            ..Default::default()
        })
        .unwrap();
    let mut batch = Capture::begin(&store, "life", "git").unwrap();
    batch.observe("m1", Role::User, "O index lock do git apareceu de novo; avisar em vez de apagar.");
    batch.relate(&store);
    assert!(batch.input().contains(r#""cut":true"#));
    let reply = json!({
        "summary": "Index lock.",
        "sources": [1],
        "entries": [
            {"kind":"decision","topic":"index-lock","title":"Index lock do git",
             "body":"Avisar o dono em vez de apagar o lock.","sources":[1]}
        ]
    });
    batch
        .commit_outcome(&store, "claude", "conv", &reply.to_string())
        .unwrap();
    let note = store.get("decisions/index-lock").unwrap();
    assert_eq!(note.revision, 2);
    assert!(note.body.starts_with(long.trim_end()));
    assert!(note.body.ends_with("Avisar o dono em vez de apagar o lock."));
}
