use super::*;

/// A marca do convidado só é gravada com a pasta da memória criada.
fn exclude(home: &Path, life: &str) {
    std::fs::create_dir_all(home.join("memory")).unwrap();
    crate::privacy::exclude_guest_session(home, crate::privacy::Identity::life("compartilhada", life)).unwrap();
}

#[test]
fn memory_summary_excludes_a_shared_life_across_restart() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path();
    assert!(!excluded(dir, "k:atual"));
    exclude(dir, "k:atual");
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
    exclude(home.path(), &format!("k:{key}:g:1"));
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
fn memory_summary_saves_the_rest_when_a_decision_note_is_unreadable_or_absent() {
    let reply = r#"{"summary":"Fila","sources":[1],"decisions":[1,2]}"#;
    let conversation = |store: &Store| {
        let mut batch = Capture::begin(store, "key", "tema").unwrap();
        batch.observe("msg1", Role::User, "Decidi usar a fila");
        batch.observe("msg2", Role::User, "Decidi usar SQLite");
        batch
    };
    let of_kind = |store: &Store, kind: Kind| -> Vec<Note> {
        store.current_notes().unwrap().into_iter().filter(|note| note.kind == kind).collect()
    };
    // O ID da decisão sai do evento: a mesma conversa em outro acervo dá o mesmo ID.
    let model = tempfile::tempdir().unwrap();
    let other = Store::new(model.path());
    conversation(&other).commit(&other, "claude", "conv", reply).unwrap();
    let known = of_kind(&other, Kind::Decision)
        .into_iter()
        .find(|note| note.body == "Decidi usar a fila")
        .unwrap();

    for left in [Some("Edição só daqui."), None] {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        store
            .save(Draft {
                id: Some(known.id.clone()),
                title: known.title.clone(),
                body: known.body.clone(),
                kind: Kind::Decision,
                ..Default::default()
            })
            .unwrap();
        let file = dir.path().join(format!("{}.md", known.id));
        match left {
            Some(text) => std::fs::write(&file, text).unwrap(),
            None => std::fs::remove_file(&file).unwrap(),
        }
        let outcome = conversation(&store).commit_outcome(&store, "claude", "conv", reply).unwrap();
        assert_eq!(outcome, CommitOutcome::Saved);
        let decisions = of_kind(&store, Kind::Decision);
        assert_eq!(decisions.len(), 1);
        assert_eq!(decisions[0].body, "Decidi usar SQLite");
        assert_eq!(std::fs::read_to_string(&file).ok().as_deref(), left);
        let summaries = of_kind(&store, Kind::Summary);
        assert_eq!(summaries.len(), 1);
        assert!(!summaries[0].body.contains(&known.id));
    }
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
fn memory_summary_rejection_allows_one_retry_and_survives_restart_until_new_events() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let prepare = || {
        let mut capture = Capture::begin(&store, "life", "tema").unwrap();
        capture.observe("a", Role::User, "Primeiro pedido");
        capture
    };
    let batch = prepare();
    assert!(!batch.rejected(dir.path()).unwrap());
    // A primeira resposta inválida deixa o lote para mais uma tentativa.
    assert_eq!(batch.reject(dir.path()).unwrap(), Rejection::Retry);
    let mut next = prepare();
    assert!(!next.rejected(dir.path()).unwrap());
    assert_eq!(next.reject(dir.path()).unwrap(), Rejection::WaitForEvents);
    assert!(prepare().rejected(dir.path()).unwrap());
    next.observe("b", Role::User, "Novo pedido");
    assert!(!next.rejected(dir.path()).unwrap());
    // Com evento novo o lote é outro, e a contagem recomeça.
    assert_eq!(next.reject(dir.path()).unwrap(), Rejection::Retry);
}

#[test]
fn memory_summary_a_refused_batch_that_fills_up_later_does_not_hold_the_conversation() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(&dir.path().join("store"));
    let long = "texto comum ".repeat(MAX_BYTES / 12 - 1);
    let prepare = |extra: bool| {
        let mut batch = Capture::begin(&store, "life", "tema").unwrap();
        batch.follow_conversation("claude", "conv");
        batch.resume_skipped(dir.path(), 1).unwrap();
        batch.observe("a", Role::User, &long);
        if extra {
            batch.observe("b", Role::User, "pedido que chegou depois");
        }
        batch
    };
    assert_eq!(prepare(false).reject(dir.path()).unwrap(), Rejection::Retry);
    assert_eq!(prepare(false).reject(dir.path()).unwrap(), Rejection::WaitForEvents);
    assert!(!prepare(false).full());
    let grown = prepare(true);
    assert!(grown.rejected(dir.path()).unwrap() && grown.full());
    grown.pass(&store, dir.path(), 1, "claude", "conv").unwrap();
    let next = prepare(true);
    assert!(!next.rejected(dir.path()).unwrap());
    assert!(next.input().contains("chegou depois") && !next.input().contains("texto comum"));
}

#[test]
fn memory_summary_passes_only_the_full_batch_the_model_cannot_answer() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(&dir.path().join("store"));
    let long = "texto comum ".repeat(MAX_BYTES / 12 - 1);
    let prepare = |extra: bool| {
        let mut batch = Capture::begin(&store, "life", "tema").unwrap();
        batch.follow_conversation("claude", "conv");
        batch.resume_skipped(dir.path(), 1).unwrap();
        batch.observe("a", Role::User, &long);
        batch.observe("b", Role::User, "pedido seguinte da conversa");
        if extra {
            batch.observe("c", Role::User, "pedido que chegou depois");
        }
        batch
    };
    let first = prepare(false);
    assert_eq!(first.reject(dir.path()).unwrap(), Rejection::Retry);
    // O que chega depois do lote cheio não abre outra conta de tentativas.
    let second = prepare(true);
    assert_eq!(second.reject(dir.path()).unwrap(), Rejection::PassOver);
    second.pass(&store, dir.path(), 1, "claude", "conv").unwrap();
    let next = prepare(true);
    assert!(next.ready(true).unwrap());
    let input = next.input();
    assert!(!input.contains("texto comum"));
    assert!(input.contains("pedido seguinte") && input.contains("chegou depois"));
    // Com um resumo gravado, pular outro lote conserva o texto dele.
    next.commit(&store, "claude", "conv", r#"{"summary":"Resumo","sources":[1]}"#)
        .unwrap();
    let last = {
        let mut batch = prepare(true);
        batch.observe("d", Role::User, "pedido recusado");
        batch
    };
    last.pass(&store, dir.path(), 1, "claude", "conv").unwrap();
    let mut after = prepare(true);
    after.observe("d", Role::User, "pedido recusado");
    after.observe("e", Role::User, "pedido final");
    assert!(after.input().contains("Resumo") && after.input().contains("pedido final"));
    assert!(!after.input().contains("pedido recusado"));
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

    // 2) A revisão da conversa real gera as notas categorizadas (decision, solution, note) sem
    // precisar de "Decidi ".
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
    let review = review_of(
        &store,
        &real,
        "Ajustado startupProbe do chart e reforçada regra de produção.",
    );
    let reply = r#"```json
{
  "entries": [
    {
      "kind": "solution",
      "topic": "k8s-startup-probe",
      "title": "startupProbe curto derruba pod antes de subir",
      "body": "Aumentar o startupProbe do chart para 60s evita reinício prematuro.",
      "sources": [1],
      "related": ["producao-so-com-pedido"],
      "confidence": 0.9
    },
    {
      "kind": "decision",
      "topic": "producao-so-com-pedido",
      "title": "Nunca alterar cluster de produção sem pedido",
      "body": "Mudanças no cluster de produção exigem pedido explícito antes de aplicar.",
      "sources": [2],
      "confidence": 0.95
    }
  ]
}
```"#;
    assert_eq!(review.commit(&store, "claude", "conv-real", reply).unwrap().saved, 2);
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

    // 3) Outra sessão sobre o mesmo tópico atualiza a nota existente (revisão 2) em vez de duplicar!
    let mut second = Capture::begin(&store, "second-life", "deploy-2").unwrap();
    second.observe("n1", Role::User, "Na verdade 90s ficou ainda melhor pro startupProbe.");
    let review = review_of(&store, &second, "Ajuste fino do startupProbe para 90s.");
    assert!(review.input().contains(&sol_first.id));
    let reply2 = r#"{
      "entries": [
        {
          "kind": "solution",
          "topic": "k8s-startup-probe",
          "title": "startupProbe curto derruba pod antes de subir",
          "body": "Aumentar o startupProbe do chart para 90s evita reinício prematuro.",
          "sources": [1],
          "confidence": 0.9
        }
      ]
    }"#;
    review.commit(&store, "claude", "conv-real-2", reply2).unwrap();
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
    let refused = prepare("b", "Decidi revisar o prazo");
    assert_eq!(refused.reject(dir.path()).unwrap(), Rejection::Retry);
    assert_eq!(refused.reject(dir.path()).unwrap(), Rejection::WaitForEvents);
    assert!(refused.rejected(dir.path()).unwrap());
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
    let review = review_of(&store, &batch, "Resumo do lote");
    let reply = serde_json::json!({
        "entries": [
            {"kind":"solution","topic":"probe","title":"Probe","body":"novo texto","sources":[1],"confidence":0.9},
            {"kind":"note","topic":"antiga","title":"Antiga","body":"reativada","sources":[1],"confidence":0.9},
            {"kind":"note","topic":"sem-fonte","title":"Sem fonte","body":"x","sources":[9],"confidence":0.9},
            {"kind":"note","topic":format!("{long}-um"),"title":"Longa um","body":"um","sources":[1],"confidence":0.9},
            {"kind":"note","topic":format!("{long}-dois"),"title":"Longa dois","body":"dois","sources":[1],"confidence":0.9}
        ]
    });
    review
        .commit(&store, "claude", "conv", &reply.to_string())
        .unwrap();
    let pinned = store.get("solutions/probe").unwrap();
    assert_eq!((pinned.revision, pinned.body.as_str()), (1, "texto revisado"));
    let old = store.get("notes/antiga").unwrap();
    assert_eq!(old.revision, 1);
    assert_eq!(old.validity, Validity::Superseded);
    let notes = store.current_notes().unwrap();
    // O tema da nota superada volta numa nota nova, com ID próprio.
    let revived = notes.iter().find(|n| n.title == "Antiga").unwrap();
    assert!(revived.id.starts_with("notes/antiga-"));
    assert!(revived.body.contains("reativada"));
    assert!(!notes.iter().any(|n| n.title == "Sem fonte"));
    assert!(notes.iter().any(|n| n.title == "Longa um"));
    assert!(notes.iter().any(|n| n.title == "Longa dois"));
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
    // A pausa só resume: as notas do projeto vão para a revisão.
    assert!(!batch.input().contains(&old.id));
    let input = review_of(&store, &batch, "Pgbouncer derrubando conexões longas do worker.").input();
    assert!(input.contains(&old.id));
    assert!(input.contains("usar modo session"));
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
    let review = review_of(&store, &batch, "Ajuste do startupProbe.");
    let reply = json!({
        "entries": [
            {"kind":"note","topic":"solutions/k8s-startup-probe","title":"startupProbe curto derruba pod",
             "body":"Aumentar o startupProbe para 90s.","sources":[1],"confidence":0.9}
        ]
    });
    review
        .commit(&store, "claude", "conv", &reply.to_string())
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
    let long = format!("Regra do índice git. {}", "Detalhe antigo que precisa ficar. ".repeat(40));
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
    let review = review_of(&store, &batch, "Index lock do git.");
    assert!(review.input().contains(r#""cut":true"#));
    // O trecho mostrado vai além dos primeiros 300 bytes.
    assert!(review.input().contains(&long[..1000]));
    let reply = json!({
        "entries": [
            {"kind":"decision","topic":"index-lock","title":"Index lock do git",
             "body":"Avisar o dono em vez de apagar o lock.","sources":[1],"confidence":0.9}
        ]
    });
    review
        .commit(&store, "claude", "conv", &reply.to_string())
        .unwrap();
    let note = store.get("decisions/index-lock").unwrap();
    assert_eq!(note.revision, 2);
    assert!(note.body.starts_with(long.trim_end()));
    assert!(note.body.ends_with("Avisar o dono em vez de apagar o lock."));
}

/// Grava o lote como resumo da sessão e devolve a revisão dele.
fn review_of(store: &Store, batch: &Capture, summary: &str) -> Review {
    let reply = json!({"summary": summary, "sources": [1]}).to_string();
    assert_eq!(
        batch.commit_outcome(store, "claude", "conv", &reply).unwrap(),
        CommitOutcome::Saved
    );
    batch.review(store, true).unwrap().unwrap()
}

/// Lote da pausa com `count` eventos a partir de `e{first}`, um a cada `step` segundos da conversa.
fn paused(store: &Store, life: &str, first: usize, count: usize, step: f64) -> Capture {
    let mut batch = Capture::begin(store, life, "tema").unwrap();
    if first > 0 {
        // A posição já resumida aparece antes dos eventos novos.
        batch.observe_at(&format!("e{}", first - 1), Role::User, "já resumido", 0.0);
    }
    for n in first..first + count {
        let role = if n % 2 == 0 { Role::User } else { Role::Assistant };
        batch.observe_at(&format!("e{n}"), role, &format!("evento {n} do pgbouncer"), step * n as f64);
    }
    review_of(store, &batch, "Pgbouncer em transaction derruba o worker.");
    batch
}

#[test]
fn memory_summary_same_event_id_in_another_conversation_still_counts() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let count = |sid: &str| {
        let mut batch = Capture::begin(&store, "life", "tema").unwrap();
        batch.follow_conversation("antigravity", sid);
        for n in 0..4 {
            batch.observe_at(&format!("agy:{n}"), Role::User, &format!("evento {n} do pgbouncer"), 40.0 * n as f64);
        }
        // O mesmo lote confirmado duas vezes conta uma.
        batch.record_activity(dir.path(), 1_000).unwrap();
        batch.record_activity(dir.path(), 1_000).unwrap();
    };
    let due = || {
        Capture::begin(&store, "life", "tema")
            .unwrap()
            .review_due(dir.path(), 1_000, true)
            .unwrap()
    };
    count("a");
    assert!(!due());
    // Depois do /clear, a conversa nova repete os IDs `agy:N` e ainda assim soma.
    count("b");
    assert!(due());
}

#[test]
fn memory_summary_batch_read_again_after_growing_counts_only_the_new_events() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let count = |events: usize| {
        let mut batch = Capture::begin(&store, "life", "tema").unwrap();
        batch.follow_conversation("claude", "a");
        for n in 0..events {
            batch.observe_at(&format!("e{n}"), Role::User, &format!("evento {n} do pgbouncer"), 50.0 * n as f64);
        }
        batch.record_activity(dir.path(), 1_000).unwrap();
    };
    count(4);
    // O resumo falhou e o lote voltou maior: 4 + 2, não 4 + 6.
    count(6);
    let due = |store: &Store| {
        Capture::begin(store, "life", "tema")
            .unwrap()
            .review_due(dir.path(), 1_000, true)
            .unwrap()
    };
    assert!(!due(&store));
    count(8);
    assert!(due(&store));
}

#[test]
fn memory_summary_pause_batch_only_updates_the_summary() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let mut batch = Capture::begin(&store, "life", "deploy").unwrap();
    batch.observe("m1", Role::User, "No cluster de produção, o startupProbe precisa de 60s.");
    let reply = json!({
        "summary": "Ajuste do startupProbe.",
        "sources": [1],
        "entries": [{"kind":"solution","topic":"k8s-startup-probe","title":"startupProbe curto",
                     "body":"Usar 60s.","sources":[1],"confidence":0.95}]
    });
    assert_eq!(
        batch
            .commit_outcome(&store, "claude", "conv", &reply.to_string())
            .unwrap(),
        CommitOutcome::Saved
    );
    let notes = store.current_notes().unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].kind, Kind::Summary);
}

#[test]
fn memory_summary_review_runs_when_the_conversation_ends() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(&dir.path().join("store"));
    let batch = paused(&store, "life", 0, 8, 20.0);
    batch.record_activity(dir.path(), 1_000).unwrap();
    // Aberta e dentro da hora, só o fim da conversa revisa.
    assert!(!batch.review_due(dir.path(), 1_060, false).unwrap());
    assert!(batch.review_due(dir.path(), 1_060, true).unwrap());
    let review = batch.review(&store, true).unwrap().unwrap();
    let input = review.input();
    assert!(input.contains("Pgbouncer em transaction") && input.contains("evento 7"));
    let reply = json!({"entries": [
        {"kind":"solution","topic":"pgbouncer-transaction","title":"Pgbouncer em transaction corta conexões longas",
         "body":"Usar modo session no worker.","sources":[2],"confidence":0.9},
        {"kind":"decision","topic":"worker-em-session","title":"Worker conecta em modo session",
         "body":"O worker não usa o modo transaction.","sources":[],"confidence":0.8}
    ]});
    assert_eq!(review.commit(&store, "claude", "conv", &reply.to_string()).unwrap().saved, 2);
    let cited = store.get("solutions/pgbouncer-transaction").unwrap();
    assert!(cited.evidence.as_deref().unwrap().contains("e1#0"));
    // Sem evento citado, a entrada leva a evidência do resumo.
    let from_summary = store.get("decisions/worker-em-session").unwrap();
    assert!(from_summary.evidence.as_deref().unwrap().contains("e0#0"));
    review.done(dir.path(), 1_060).unwrap();
    assert!(!batch.review_due(dir.path(), 1_070, true).unwrap());
}

#[test]
fn memory_summary_open_session_gets_a_new_review_only_an_hour_after_the_last() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(&dir.path().join("store"));
    let first = paused(&store, "life", 0, 8, 20.0);
    first.record_activity(dir.path(), 1_000).unwrap();
    // Sem revisão anterior, a hora conta da primeira atividade.
    assert!(!first.review_due(dir.path(), 4_599, false).unwrap());
    assert!(first.review_due(dir.path(), 4_600, false).unwrap());
    first
        .review(&store, true)
        .unwrap()
        .unwrap()
        .done(dir.path(), 4_600)
        .unwrap();
    // Outra captura relê a marca gravada, como depois de um reinício.
    let second = paused(&store, "life", 8, 8, 20.0);
    second.record_activity(dir.path(), 5_000).unwrap();
    assert!(!second.review_due(dir.path(), 8_199, false).unwrap());
    assert!(second.review_due(dir.path(), 8_200, false).unwrap());
}

#[test]
fn memory_summary_review_discards_entries_below_the_confidence_floor() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let review = paused(&store, "life", 0, 8, 20.0)
        .review(&store, true)
        .unwrap()
        .unwrap();
    let entry = |topic: &str, confidence: Option<f64>| {
        let mut value = json!({"kind":"note","topic":topic,"title":topic,
                               "body":"Convenção do projeto.","sources":[1]});
        if let Some(confidence) = confidence {
            value["confidence"] = json!(confidence);
        }
        value
    };
    let reply = json!({"entries": [
        entry("abaixo", Some(0.74)),
        entry("sem-confianca", None),
        entry("acima", Some(1.5)),
        entry("no-limite", Some(0.75))
    ]});
    let written = review.commit(&store, "claude", "conv", &reply.to_string()).unwrap();
    assert_eq!(written.saved, 1);
    assert_eq!(written.skipped.get("confidence"), Some(&3));
    assert!(matches!(store.get("notes/acima"), Err(Error::NotFound)));
    assert!(store.get("notes/no-limite").is_ok());
    assert!(matches!(store.get("notes/abaixo"), Err(Error::NotFound)));
    assert!(matches!(store.get("notes/sem-confianca"), Err(Error::NotFound)));
}

#[test]
fn memory_summary_review_keeps_the_six_most_confident_and_tolerates_loose_fields() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let review = paused(&store, "life", 0, 8, 20.0)
        .review(&store, true)
        .unwrap()
        .unwrap();
    let entry = |topic: &str, confidence: serde_json::Value| {
        json!({"kind":"note","topic":topic,"title":topic,"body":"Convenção do projeto.",
               "sources":[1],"confidence":confidence})
    };
    let mut entries: Vec<_> = (0..6_u8)
        .map(|n| entry(&format!("tema-{n}"), json!(0.9 + f64::from(n) / 100.0)))
        .collect();
    // A de menor confiança vem no meio e é a que sobra.
    entries.insert(3, entry("menos-certa", json!(0.8)));
    // Confiança em texto e campo a mais não derrubam a resposta.
    let mut loose = entry("em-texto", json!("0.99"));
    loose["why"] = json!("campo que o prompt não pede");
    entries.push(loose);
    // Entrada malformada sai sozinha.
    entries.push(json!({"kind":"note","topic":"sem-titulo","body":"x","sources":[1],"confidence":0.95}));
    let written = review
        .commit(&store, "claude", "conv", &json!({"entries": entries}).to_string())
        .unwrap();
    assert_eq!(written.saved, 6);
    assert_eq!(written.skipped.get("limit"), Some(&2));
    assert_eq!(written.skipped.get("format"), Some(&1));
    assert!(store.get("notes/em-texto").is_ok());
    assert!(matches!(store.get("notes/menos-certa"), Err(Error::NotFound)));
    assert!(matches!(store.get("notes/tema-0"), Err(Error::NotFound)));
    for n in 1..6 {
        assert!(store.get(&format!("notes/tema-{n}")).is_ok());
    }
}

#[test]
fn memory_summary_review_retries_a_refused_reply_once_and_then_gives_up() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(&dir.path().join("store"));
    let batch = paused(&store, "life", 0, 8, 20.0);
    batch.record_activity(dir.path(), 1_000).unwrap();
    let review = batch.review(&store, true).unwrap().unwrap();
    assert!(matches!(
        review.commit(&store, "claude", "conv", "não é json"),
        Err(Error::Invalid)
    ));
    // Primeira recusa: a atividade fica para outra tentativa.
    assert!(review.failed(dir.path(), 1_060).unwrap());
    assert!(batch.review_due(dir.path(), 1_060, true).unwrap());
    // Segunda: dá por revista, sem cobrar o modelo outra vez pela mesma conversa.
    assert!(!review.failed(dir.path(), 1_070).unwrap());
    assert!(!batch.review_due(dir.path(), 1_080, true).unwrap());
}

#[test]
fn memory_summary_review_counts_refusals_again_after_new_activity() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(&dir.path().join("store"));
    let first = paused(&store, "life", 0, 8, 20.0);
    first.record_activity(dir.path(), 1_000).unwrap();
    let review = first.review(&store, true).unwrap().unwrap();
    assert!(review.failed(dir.path(), 1_060).unwrap());
    // Muito depois, outro lote da conversa: a recusa nova não herda a anterior.
    let second = paused(&store, "life", 8, 8, 20.0);
    second.record_activity(dir.path(), 9_000).unwrap();
    let review = second.review(&store, true).unwrap().unwrap();
    assert!(review.failed(dir.path(), 9_060).unwrap());
    assert!(second.review_due(dir.path(), 9_060, true).unwrap());
}

#[test]
fn memory_summary_transcripts_stay_until_their_end_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str| Transcript {
        path: format!("/t/{name}.jsonl"),
        sid: Some(name.into()),
        attempts: 0,
    };
    for name in ["a", "b", "c"] {
        follow_transcript(dir.path(), "life", file(name)).unwrap();
    }
    let earlier = || earlier_transcript(dir.path(), "life", "/t/c.jsonl").unwrap();
    // Consultar não tira da lista: só o fim lido tira.
    assert_eq!(earlier(), Some(file("a")));
    assert_eq!(earlier(), Some(file("a")));
    finish_transcript(dir.path(), "life", "/t/a.jsonl").unwrap();
    assert_eq!(earlier(), Some(file("b")));
    finish_transcript(dir.path(), "life", "/t/b.jsonl").unwrap();
    assert_eq!(earlier(), None);
    assert_eq!(earlier_transcript(dir.path(), "outra", "/t/x.jsonl").unwrap(), None);
    // Além do teto, saem os mais antigos.
    for n in 0..TRANSCRIPTS + 2 {
        follow_transcript(dir.path(), "life", file(&format!("f{n}"))).unwrap();
    }
    assert_eq!(
        earlier_transcript(dir.path(), "life", "/t/nada.jsonl").unwrap(),
        Some(file("f2"))
    );
}

#[test]
fn memory_summary_transcript_that_keeps_failing_leaves_the_list() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["a", "b"] {
        let file = Transcript { path: format!("/t/{name}.jsonl"), sid: None, attempts: 0 };
        follow_transcript(dir.path(), "life", file).unwrap();
    }
    let earlier = || earlier_transcript(dir.path(), "life", "/t/b.jsonl").unwrap();
    for _ in 1..TRANSCRIPT_ATTEMPTS {
        assert!(!fail_transcript(dir.path(), "life", "/t/a.jsonl").unwrap());
    }
    assert_eq!(earlier().map(|t| t.attempts), Some(TRANSCRIPT_ATTEMPTS - 1));
    assert!(fail_transcript(dir.path(), "life", "/t/a.jsonl").unwrap());
    assert_eq!(earlier(), None);
    // Lista vazia não deixa arquivo para trás.
    finish_transcript(dir.path(), "life", "/t/b.jsonl").unwrap();
    assert_eq!(std::fs::read_dir(dir.path().join("memory/transcripts")).unwrap().count(), 0);
    // Registro estragado vale como vazio, sem travar a vida.
    std::fs::write(transcripts_path(dir.path(), "life").unwrap(), b"{").unwrap();
    assert_eq!(earlier_transcript(dir.path(), "life", "/t/c.jsonl").unwrap(), None);
}

#[test]
fn memory_summary_review_appends_when_the_shown_note_changed_after_being_shown() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let draft = |revision: u64, title: &str, body: &str| Draft {
        id: Some("notes/deploy".into()),
        expected_revision: revision,
        title: title.into(),
        body: body.into(),
        kind: Kind::Note,
        ..Default::default()
    };
    store.save(draft(0, "Deploy do worker", "Subir com 2 réplicas.")).unwrap();
    let mut batch = Capture::begin(&store, "life", "deploy").unwrap();
    batch.observe("m1", Role::User, "O deploy do worker precisa de 3 réplicas agora.");
    let review = review_of(&store, &batch, "Deploy do worker.");
    assert!(review.input().contains("notes/deploy"));
    // O dono edita a nota enquanto o modelo trabalha.
    store
        .save(draft(1, "Deploy do worker revisado", "Subir com 2 réplicas e conferir o health check."))
        .unwrap();
    let reply = json!({"entries": [
        {"kind":"note","topic":"notes/deploy","title":"Deploy do worker",
         "body":"Subir com 3 réplicas.","sources":[1],"confidence":0.9}
    ]});
    let written = review.commit(&store, "claude", "conv", &reply.to_string()).unwrap();
    assert_eq!(written.saved, 1);
    let note = store.get("notes/deploy").unwrap();
    assert_eq!(note.revision, 3);
    assert!(note.body.starts_with("Subir com 2 réplicas e conferir o health check."));
    assert!(note.body.ends_with("Subir com 3 réplicas."));
    assert_eq!(note.title, "Deploy do worker revisado");
}

#[test]
fn memory_summary_review_appends_when_only_the_file_body_changed_after_being_shown() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store
        .save(Draft {
            id: Some("notes/deploy".into()),
            title: "Deploy do worker".into(),
            body: "Subir com 2 réplicas.".into(),
            kind: Kind::Note,
            ..Default::default()
        })
        .unwrap();
    let mut batch = Capture::begin(&store, "life", "deploy").unwrap();
    batch.observe("m1", Role::User, "O deploy do worker precisa de 3 réplicas agora.");
    let review = review_of(&store, &batch, "Deploy do worker.");
    assert!(review.input().contains("notes/deploy"));
    // O dono edita o arquivo à mão: o corpo muda e a revisão, não.
    let path = dir.path().join("notes/deploy.md");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("Subir com 2 réplicas.", "Subir com 2 réplicas e conferir o health check.")).unwrap();
    let before = store.get("notes/deploy").unwrap();
    assert!(before.body.contains("health check"));
    let reply = json!({"entries": [
        {"kind":"note","topic":"notes/deploy","title":"Deploy do worker",
         "body":"Subir com 3 réplicas.","sources":[1],"confidence":0.9}
    ]});
    assert_eq!(review.commit(&store, "claude", "conv", &reply.to_string()).unwrap().saved, 1);
    let note = store.get("notes/deploy").unwrap();
    assert!(note.body.starts_with("Subir com 2 réplicas e conferir o health check."));
    assert!(note.body.ends_with("Subir com 3 réplicas."));
}

#[test]
fn memory_summary_review_gets_past_a_superseded_suffixed_id() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let superseded = |id: &str| {
        store
            .save(Draft {
                id: Some(id.into()),
                title: "Antiga".into(),
                body: "texto superado".into(),
                kind: Kind::Note,
                validity: Validity::Superseded,
                ..Default::default()
            })
            .unwrap()
    };
    superseded("notes/antiga");
    let first = slug_id(Kind::Note, "antiga", Some(&fingerprint(b"notes/antiga:1")[..8]));
    superseded(&first);
    let mut batch = Capture::begin(&store, "life", "tema").unwrap();
    batch.observe("m1", Role::User, "contexto do lote");
    let review = review_of(&store, &batch, "Resumo do lote");
    let reply = json!({"entries": [
        {"kind":"note","topic":"antiga","title":"Antiga","body":"reativada","sources":[1],"confidence":0.9}
    ]});
    assert_eq!(review.commit(&store, "claude", "conv", &reply.to_string()).unwrap().saved, 1);
    let revived = store
        .current_notes()
        .unwrap()
        .into_iter()
        .find(|n| n.title == "Antiga")
        .unwrap();
    assert!(revived.id.starts_with("notes/antiga-"));
    assert_ne!(revived.id, first);
    assert_eq!(store.get(&first).unwrap().validity, Validity::Superseded);
}

#[test]
fn memory_summary_review_appends_only_the_missing_sentences() {
    // Link novo não torna nova uma frase já escrita.
    assert_eq!(
        missing(
            "Usar 90s no probe do chart.\n\nRelacionado: [A](a.md)",
            "usar 90s no probe do chart!\n\nRelacionado: [B](b.md)"
        ),
        None
    );
    assert_eq!(
        missing(
            "Usar 90s no probe do chart.",
            "Usar 90s no probe do chart. Conferir o log do pod antes."
        ),
        Some("Conferir o log do pod antes.".into())
    );
    assert_eq!(
        missing("A regra vale sempre aqui.", "Nova regra para o deploy.\n\nRelacionado: [B](b.md)"),
        Some("Nova regra para o deploy.\n\nRelacionado: [B](b.md)".into())
    );
    // Fato curto que falta na nota entra, mesmo ao lado de uma frase repetida.
    assert_eq!(
        missing("Usar 90s no probe do chart.", "Usar 90s no probe do chart.\nTimeout: 30s."),
        Some("Timeout: 30s.".into())
    );
    // Versão, caminho e recuo saem como o modelo escreveu.
    assert_eq!(
        missing(
            "Usar 90s no probe do chart.\n\nOutra coisa qualquer aqui.",
            "Resumo do deploy novo.\n  Usar 90s no probe do chart. Subir para v2.0.1 depois do teste.\n\nOutra coisa qualquer aqui.\n\n  - conferir src/a.rs antes"
        ),
        Some("Resumo do deploy novo.\n  Subir para v2.0.1 depois do teste.\n\n  - conferir src/a.rs antes".into())
    );
}

#[test]
fn memory_summary_review_appends_to_an_existing_note_it_did_not_show() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store
        .save(Draft {
            id: Some("notes/index-lock".into()),
            title: "Index lock do git".into(),
            body: "Avisar o dono antes de apagar o lock.".into(),
            kind: Kind::Note,
            ..Default::default()
        })
        .unwrap();
    // Notas mais novas tiram a antiga das recentes.
    for n in 0..RECENT + 2 {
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
    let review = paused(&store, "life", 0, 8, 20.0)
        .review(&store, true)
        .unwrap()
        .unwrap();
    assert!(!review.input().contains("notes/index-lock"));
    let reply = json!({"entries": [
        {"kind":"note","topic":"index-lock","title":"Outro título",
         "body":"Conferir se há processo do git vivo.","sources":[1],"confidence":0.9}
    ]});
    let written = review.commit(&store, "claude", "conv", &reply.to_string()).unwrap();
    assert_eq!(written.saved, 1);
    let note = store.get("notes/index-lock").unwrap();
    assert_eq!(note.revision, 2);
    assert_eq!(note.title, "Index lock do git");
    assert!(note.body.starts_with("Avisar o dono antes de apagar o lock."));
    assert!(note.body.ends_with("Conferir se há processo do git vivo."));
}

#[test]
fn memory_summary_review_leaves_out_only_the_entry_of_an_unreadable_note() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store
        .save(Draft {
            id: Some("notes/quebrada".into()),
            title: "Quebrada".into(),
            body: "Texto publicado.".into(),
            kind: Kind::Note,
            ..Default::default()
        })
        .unwrap();
    let file = dir.path().join("notes/quebrada.md");
    std::fs::write(&file, "Edição só daqui.").unwrap();
    let review = paused(&store, "life", 0, 8, 20.0)
        .review(&store, true)
        .unwrap()
        .unwrap();
    let entry = |topic: &str, body: &str| {
        json!({"kind":"note","topic":topic,"title":topic,"body":body,"sources":[1],"confidence":0.9})
    };
    let reply = json!({"entries": [
        entry("quebrada", "Texto novo da nota quebrada."),
        entry("nova", "Convenção nova do projeto.")
    ]});
    let written = review.commit(&store, "claude", "conv", &reply.to_string()).unwrap();
    assert_eq!(written.saved, 1);
    assert_eq!(written.skipped.get("unreadable"), Some(&1));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "Edição só daqui.");
    assert!(store.get("notes/nova").is_ok());
}

#[test]
fn memory_summary_review_skips_repeated_text_a_full_note_and_a_refused_save() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let save = |id: &str, title: &str, body: String| {
        store
            .save(Draft {
                id: Some(id.into()),
                title: title.into(),
                body,
                kind: Kind::Note,
                ..Default::default()
            })
            .unwrap()
    };
    save(
        "notes/index-lock",
        "Index lock do git",
        format!("O lock do git deve ser avisado ao dono antes de apagar. {}", "Detalhe. ".repeat(200)),
    );
    save("notes/cheia", "Nota cheia", "palavra ".repeat(7_499));
    // Importação desfeita: o histórico fica e o acervo recusa recriar a nota por fora da importação.
    let imported = store
        .import_batch(
            "lote-desfeito",
            vec![Draft {
                id: Some("notes/desfeita".into()),
                title: "Nota desfeita".into(),
                body: "Texto da nota importada.".into(),
                evidence: Some("Importação lote-desfeito".into()),
                ..Default::default()
            }],
        )
        .unwrap();
    let versions: Vec<(String, u64)> = imported.into_iter().map(|n| (n.id, n.revision)).collect();
    store.undo_import("lote-desfeito", &versions).unwrap();
    let review = paused(&store, "life", 0, 8, 20.0)
        .review(&store, true)
        .unwrap()
        .unwrap();
    let entry = |topic: &str, body: &str| {
        json!({"kind":"note","topic":topic,"title":topic,"body":body,"sources":[1],"confidence":0.9})
    };
    let reply = json!({"entries": [
        entry("index-lock", "o LOCK do Git deve ser avisado ao dono, antes de apagar!"),
        entry("cheia", "Texto novo que não cabe mais na nota cheia."),
        entry("desfeita", "Texto novo da nota desfeita."),
        entry("nova", "Convenção nova do projeto.")
    ]});
    let written = review.commit(&store, "claude", "conv", &reply.to_string()).unwrap();
    assert_eq!(written.saved, 1);
    assert_eq!(written.skipped.get("repeated"), Some(&1));
    assert_eq!(written.skipped.get("full"), Some(&1));
    assert_eq!(written.skipped.get("refused"), Some(&1));
    assert_eq!(store.get("notes/index-lock").unwrap().revision, 1);
    assert_eq!(store.get("notes/cheia").unwrap().revision, 1);
    assert!(store.get("notes/nova").is_ok());
}

#[test]
fn memory_summary_review_needs_real_activity_before_calling_the_model() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(&dir.path().join("store"));
    // 7 eventos em 150 s: falta evento.
    let few = paused(&store, "a", 0, 7, 25.0);
    few.record_activity(dir.path(), 1_000).unwrap();
    assert!(!few.review_due(dir.path(), 9_000, true).unwrap());
    // O mesmo lote confirmado de novo não conta duas vezes.
    few.record_activity(dir.path(), 1_000).unwrap();
    assert!(!few.review_due(dir.path(), 9_000, true).unwrap());
    // 8 eventos em 70 s: falta conversa.
    let quick = paused(&store, "b", 0, 8, 10.0);
    quick.record_activity(dir.path(), 1_000).unwrap();
    assert!(!quick.review_due(dir.path(), 9_000, true).unwrap());
    // O lote seguinte soma ao que já havia desde a última revisão.
    let more = paused(&store, "a", 7, 1, 25.0);
    more.record_activity(dir.path(), 1_100).unwrap();
    assert!(more.review_due(dir.path(), 1_100, true).unwrap());
}

#[test]
fn memory_summary_review_compares_new_entries_by_meaning_before_creating_them() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let note = |id: &str, title: &str, body: &str| {
        store.save(Draft { id: Some(id.into()), title: title.into(), body: body.into(), ..Default::default() }).unwrap();
    };
    note("notes/antiga", "Conexões presas no pooler", "O modo transaction derruba o worker.");
    note("notes/outra", "Cor do botão", "O botão é azul.");
    let vector = |x: f32, y: f32| {
        let mut values = vec![0.; crate::semantic::DIMENSIONS];
        values[..2].copy_from_slice(&[x, y]);
        values
    };
    let mut review = paused(&store, "life", 0, 8, 20.0).review(&store, true).unwrap().unwrap();
    let work = crate::semantic::plan(&store).unwrap();
    let vectors = work.batch.iter().map(|unit| if unit.text.contains("pooler") { vector(1., 0.) } else { vector(0., 1.) });
    crate::semantic::apply(&store, &work, vectors.collect()).unwrap();
    assert!(crate::semantic::plan(&store).unwrap().ready);
    // Fora das notas que a busca de texto mostrou, para a comparação ter o que achar.
    review.existing_notes.clear();

    let entry = |topic: &str, body: &str| {
        json!({"entries":[{"kind":"solution","topic":topic,"title":"Worker cai com pgbouncer","body":body,
                           "sources":[1],"confidence":0.9}]}).to_string()
    };
    let first = entry("worker-pgbouncer", "Trocar para session.");
    assert_eq!(review.new_texts(&first), ["# Worker cai com pgbouncer\nTrocar para session."]);
    let similar = |x: f32, y: f32| Review::similar(&store, vec![vector(x, y)]).unwrap();
    assert!(!review.show_similar(&store, &first, &similar(0.75, 0.66)), "abaixo do corte não mostra nada");
    assert!(review.show_similar(&store, &first, &similar(1., 0.1)));
    let input: serde_json::Value = serde_json::from_str(&review.input()).unwrap();
    assert_eq!(input["existing_notes"].as_array().unwrap().len(), 1);
    assert_eq!(input["existing_notes"][0]["id"], "notes/antiga");
    assert_eq!(input["draft_entries"][0]["topic"], "worker-pgbouncer");
    // Já mostrada, a mesma nota não pede uma terceira leitura.
    assert!(!review.show_similar(&store, &first, &similar(1., 0.1)));
    // Sem segunda resposta que sirva, a primeira não alcança a nota que ela não viu.
    assert!(!review.usable("{\"kind\":\"solution\"}") && !review.usable("{\"entries\":[{\"kind\":\"note\"}]}"));
    assert!(review.usable("{\"entries\":[]}") && review.usable(&first));
    // O que a gravação recusaria não vale como resposta nem é comparado, porque sairia da máquina à toa.
    let refused = |field: &str, value: serde_json::Value| {
        let mut reply: serde_json::Value = serde_json::from_str(&first).unwrap();
        reply["entries"][0][field] = value;
        reply.to_string()
    };
    for reply in [refused("kind", json!("desconhecido")), refused("title", json!("x".repeat(22_000))), refused("sources", json!([99]))] {
        assert!(!review.usable(&reply) && review.new_texts(&reply).is_empty());
    }
    review.keep_first();
    assert!(review.existing_notes.is_empty());
    assert!(review.show_similar(&store, &first, &similar(1., 0.1)));

    let second = entry("notes/antiga", "O modo transaction derruba o worker. Trocar para session.");
    assert!(review.new_texts(&second).is_empty());
    assert_eq!(review.commit(&store, "claude", "conv", &second).unwrap().saved, 1);
    assert!(store.get("notes/antiga").unwrap().body.contains("Trocar para session."));
    assert!(matches!(store.get("solutions/worker-pgbouncer"), Err(Error::NotFound)));
}

#[test]
fn memory_summary_review_sends_general_rules_to_the_personal_layer() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(&dir.path().join("projeto"));
    let open = || Store::new(&dir.path().join("pessoal"));
    let personal = open();
    // Mais notas do que as mostradas com o corpo: a mais antiga vai só com o título.
    for n in 0..12 {
        personal
            .save(Draft {
                id: Some(format!("decisions/regra-{n}")),
                title: format!("Regra {n}"),
                body: format!("Texto da regra {n}."),
                kind: Kind::Decision,
                ..Default::default()
            })
            .unwrap();
    }
    let rule = Draft { id: Some("decisions/sem-atalho".into()), title: "Sem atalho".into(), body: "Regra antiga.".into(), kind: Kind::Decision, ..Default::default() };
    store.save(rule).unwrap();
    let mut review = paused(&store, "life", 0, 8, 20.0).review(&store, true).unwrap().unwrap();
    let entry = |layer: &str, kind: &str, topic: &str, title: &str| {
        json!({"kind":kind,"layer":layer,"topic":topic,"title":title,"body":format!("Corpo de {title}."),
               "sources":[1],"confidence":0.9})
    };
    let reply = json!({"entries":[
        entry("pessoal", "decision", "sem-emojis", "Sem emojis"),
        entry("projeto", "decision", "pooler", "Pooler em session"),
        // Só regra do dono sobe para a camada; o resto fica no projeto mesmo pedindo.
        entry("pessoal", "note", "caminho", "Caminho do log"),
        entry("pessoal", "decision", "pessoal:decisions/regra-0", "Título que o modelo não viu"),
        entry("projeto", "note", "pessoal:porta-do-log", "Porta do log"),
        // A regra que o projeto já tem se atualiza nele, sem nascer outra na camada.
        entry("pessoal", "decision", "decisions/sem-atalho", "Sem atalho"),
    ]}).to_string();
    // Sem a camada aberta, a regra fica no projeto em vez de se perder.
    let apart = Store::new(&dir.path().join("sem-camada"));
    let alone = paused(&apart, "sozinha", 0, 8, 20.0).review(&apart, true).unwrap().unwrap();
    alone.commit(&apart, "claude", "conv", &reply).unwrap();
    assert!(apart.get("decisions/sem-emojis").is_ok() && apart.get("decisions/pooler").is_ok());

    review.attach_personal(open()).unwrap();
    let input: serde_json::Value = serde_json::from_str(&review.input()).unwrap();
    let shown = input["personal_notes"].as_array().unwrap();
    assert_eq!(shown.len(), 12);
    let oldest = shown.iter().find(|note| note["id"] == "pessoal:decisions/regra-0").unwrap();
    assert_eq!((&oldest["excerpt"], &oldest["cut"]), (&json!(""), &json!(true)));

    review.commit(&store, "claude", "conv", &reply).unwrap();
    assert_eq!(personal.get("decisions/sem-emojis").unwrap().title, "Sem emojis");
    assert!(matches!(store.get("decisions/sem-emojis"), Err(Error::NotFound)));
    assert!(store.get("decisions/pooler").is_ok() && store.get("notes/caminho").is_ok());
    assert!(store.get("notes/porta-do-log").is_ok() && store.get("decisions/sem-atalho").unwrap().body.contains("Corpo de Sem atalho"));
    assert_eq!(crate::layer::current_notes(&personal).unwrap().len(), 13);
    // Sem a fala do dono entre as fontes, a regra nova fica no projeto e a existente na camada não muda.
    let mut unproven = [
        entry("pessoal", "decision", "regra-lida", "Regra lida num arquivo"),
        entry("pessoal", "decision", "pessoal:decisions/regra-1", "Regra trocada"),
    ];
    unproven.iter_mut().for_each(|entry| entry["sources"] = json!([2]));
    let written = review.commit(&store, "claude", "conv", &json!({"entries":unproven}).to_string()).unwrap();
    assert_eq!((written.saved, written.skipped.get("owner")), (1, Some(&1)));
    assert!(store.get("decisions/regra-lida").is_ok());
    assert_eq!(personal.get("decisions/regra-1").unwrap().body, "Texto da regra 1.");
    // O ID da Pessoal que não foi mostrado e coincide com nota do projeto não troca nenhuma das duas.
    let before = store.get("decisions/sem-atalho").unwrap().body;
    let clash = json!({"entries":[entry("pessoal", "decision", "pessoal:decisions/sem-atalho", "Outra regra")]}).to_string();
    let written = review.commit(&store, "claude", "conv", &clash).unwrap();
    assert_eq!((written.saved, written.skipped.get("target")), (0, Some(&1)));
    assert_eq!(store.get("decisions/sem-atalho").unwrap().body, before);
    assert!(matches!(personal.get("decisions/sem-atalho"), Err(Error::NotFound)));
    // A camada que abriu e falhou ao gravar também deixa a regra no projeto.
    let broken = dir.path().join("quebrada");
    let mut failing = paused(&store, "outra", 0, 8, 20.0).review(&store, true).unwrap().unwrap();
    failing.attach_personal(Store::new(&broken)).unwrap();
    let _ = std::fs::remove_dir_all(&broken);
    std::fs::write(&broken, "").unwrap();
    let both = json!({"entries":[entry("pessoal", "decision", "regra-nova", "Regra nova"), entry("projeto", "note", "fato-novo", "Fato novo")]});
    let written = failing.commit(&store, "claude", "conv", &both.to_string()).unwrap();
    assert_eq!(written.saved, 2);
    assert!(store.get("decisions/regra-nova").is_ok() && store.get("notes/fato-novo").is_ok());
    let updated = personal.get("decisions/regra-0").unwrap();
    assert_eq!(updated.title, "Regra 0");
    assert!(updated.body.starts_with("Texto da regra 0.") && updated.body.contains("Corpo de Título"));
}

#[test]
fn a_resumed_conversation_opens_another_summary_after_the_idle_one_was_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let mut first = Capture::begin(&store, "key-a", "tema").unwrap();
    first.observe("msg1", Role::User, "Decidi usar a fila");
    let output = r#"{"summary":"Primeiro trecho","sources":[1],"decisions":[]}"#;
    first.commit(&store, "claude", "conversa", output).unwrap();
    let mut old = store.current_notes().unwrap().into_iter().find(|n| n.kind == Kind::Summary).unwrap();
    old.revision += 1;
    old.updated_at -= chrono::Duration::days(IDLE_DAYS + 1);
    store.publish_replica(&old, &mut None).unwrap();
    store.delete_batch(&[(old.id.clone(), old.revision)]).unwrap();

    // Segue do ponto em que o apagado parou, noutro ID.
    let mut next = Capture::begin(&store, "key-a", "tema").unwrap();
    assert!(next.waiting());
    next.observe("msg1", Role::User, "Decidi usar a fila");
    next.observe("msg2", Role::User, "Troquei a fila por cron");
    assert!(!next.input().contains("Decidi usar a fila"));
    next.follow_conversation("claude", "conversa");
    next.commit(&store, "claude", "conversa", r#"{"summary":"Segundo trecho","sources":[1],"decisions":[]}"#).unwrap();
    let summaries: Vec<_> = store.current_notes().unwrap().into_iter().filter(|n| n.kind == Kind::Summary).collect();
    assert_eq!(summaries.len(), 1);
    assert!(summaries[0].id != old.id && summaries[0].body.contains("Segundo trecho"));
    // A captura seguinte continua a vigente.
    assert!(Capture::begin(&store, "key-a", "tema").unwrap().waiting());
}

#[test]
fn memory_summary_learns_again_a_topic_the_dream_deleted_but_not_one_the_person_did() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    for topic in ["sonho", "pessoa"] {
        let note = Draft { id: Some(format!("notes/{topic}")), title: "Antiga".into(), body: "Antes.".into(), ..Default::default() };
        store.save(note).unwrap();
    }
    store.archive_batch(&[("notes/sonho".into(), 1)]).unwrap();
    store.delete("notes/pessoa", 1).unwrap();
    let mut batch = Capture::begin(&store, "life", "tema").unwrap();
    batch.observe("m1", Role::User, "contexto do lote");
    let review = review_of(&store, &batch, "Resumo do lote");
    let entry = |topic: &str| json!({"kind":"note","topic":topic,"title":topic,"body":"Fato novo.","sources":[1],"confidence":0.9});
    let reply = json!({"entries": [entry("sonho"), entry("pessoa")]});
    assert_eq!(review.commit(&store, "claude", "conv", &reply.to_string()).unwrap().saved, 1);
    let learned = store.current_notes().unwrap().into_iter().find(|n| n.body.contains("Fato novo.")).unwrap();
    assert!(learned.id.starts_with("notes/sonho-"), "{}", learned.id);
    // Apagada a arquivada, o tema continua na mesma nota.
    store.delete_batch(&[("notes/sonho".into(), 2)]).unwrap();
    let mut batch = Capture::begin(&store, "outra", "tema").unwrap();
    batch.observe("m2", Role::User, "contexto do lote");
    let reply = json!({"entries": [{"kind":"note","topic":"sonho","title":"sonho","body":"Fato mais novo.","sources":[1],"confidence":0.9}]});
    review_of(&store, &batch, "Resumo do lote").commit(&store, "claude", "conv2", &reply.to_string()).unwrap();
    assert_eq!(store.current_notes().unwrap().iter().filter(|n| n.id.starts_with("notes/sonho")).count(), 1);
}

#[test]
fn a_resumed_conversation_writes_again_on_its_archived_summary() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let mut first = Capture::begin(&store, "key-a", "tema").unwrap();
    first.observe("msg1", Role::User, "Decidi usar a fila");
    first.commit(&store, "claude", "conversa", r#"{"summary":"Primeiro trecho","sources":[1],"decisions":[]}"#).unwrap();
    let id = store.current_notes().unwrap()[0].id.clone();
    store.archive_batch(&[(id.clone(), 1)]).unwrap();
    assert!(store.current_notes().unwrap().is_empty());

    let mut next = Capture::begin(&store, "key-a", "tema").unwrap();
    next.observe("msg1", Role::User, "Decidi usar a fila");
    next.observe("msg2", Role::User, "Troquei a fila por cron");
    next.commit(&store, "claude", "conversa", r#"{"summary":"Segundo trecho","sources":[1],"decisions":[]}"#).unwrap();
    let back = store.get(&id).unwrap();
    assert_eq!((back.revision, back.validity), (3, Validity::Current));
}

#[test]
fn a_batch_discarded_after_a_deleted_summary_is_not_read_again() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let mut first = Capture::begin(&store, "key-a", "tema").unwrap();
    first.observe("msg1", Role::User, "Decidi usar a fila");
    first.commit(&store, "claude", "conversa", r#"{"summary":"Trecho","sources":[1],"decisions":[]}"#).unwrap();
    let id = store.current_notes().unwrap()[0].id.clone();
    store.archive_batch(&[(id.clone(), 1)]).unwrap();
    store.delete_batch(&[(id, 2)]).unwrap();
    let read = || {
        let mut batch = Capture::begin(&store, "key-a", "tema").unwrap();
        batch.follow_conversation("claude", "conversa");
        batch.resume_skipped(dir.path(), 1).unwrap();
        for (id, text) in [("msg1", "Decidi usar a fila"), ("msg2", "ok"), ("msg3", "Troquei a fila por cron")] {
            batch.observe(id, Role::User, text);
        }
        batch
    };
    let mut skipped = Capture::begin(&store, "key-a", "tema").unwrap();
    skipped.follow_conversation("claude", "conversa");
    skipped.observe("msg1", Role::User, "Decidi usar a fila");
    skipped.observe("msg2", Role::User, "ok");
    assert_eq!(read().count(), 2);
    skipped.skip(dir.path(), 1, "claude", "conversa").unwrap();
    assert_eq!(read().count(), 1);
}
