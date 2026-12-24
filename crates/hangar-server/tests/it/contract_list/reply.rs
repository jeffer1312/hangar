//! A lista montada no Rust contra as entradas e saídas gravadas do Python (`gen_list.py`).
use crate::common;

use std::path::Path;

use common::golden;
use hangar_api::session::SessionRow;
use hangar_server::list::reply::ReplyCache;
use serde_json::Value;

/// `sanitize_cwd` (registry.py:209) para a pasta do caso, que não termina em separador.
fn sanitize(path: &str) -> String {
    path.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// Troca os marcadores das convenções do golden pela pasta do caso.
fn placed(v: &Value, root: &Path) -> Value {
    // Barra normal: a raiz entra em texto JSON, e a barra invertida do Windows viraria escape.
    let root = &root.to_str().expect("pasta temporária em UTF-8").replace('\\', "/");
    let text = serde_json::to_string(v).unwrap();
    let text = text.replace("⟦ROOT_SAN⟧", &sanitize(root)).replace("⟦ROOT⟧", root);
    serde_json::from_str(&text).unwrap()
}

/// Só o conteúdo dos arquivos importa aqui: o relógio do transcript chega pelo `last_activity`.
fn apply_fs(ops: &[Value]) {
    for op in ops {
        let path = Path::new(op["path"].as_str().unwrap());
        match op["op"].as_str().unwrap() {
            "write" => {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, op["text"].as_str().unwrap()).unwrap();
            }
            "rm" => std::fs::remove_file(path).unwrap(),
            "mkdir" => std::fs::create_dir_all(path).unwrap(),
            "touch" => {}
            other => panic!("op de arquivo desconhecida: {other}"),
        }
    }
}

#[test]
fn last_reply_cases() {
    let g = golden("list_decorate.json");
    let mut seen = std::collections::BTreeSet::new();
    for case in g["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut cache = ReplyCache::default();
        for (i, tick) in case["ticks"].as_array().unwrap().iter().enumerate() {
            let tick = placed(tick, dir.path());
            apply_fs(tick["fs"].as_array().map_or(&[][..], Vec::as_slice));
            let want: Vec<SessionRow> = serde_json::from_value(tick["expected"]["rows"].clone()).unwrap();
            let mut rows = want.clone();
            for row in &mut rows {
                row.last_reply = Some("sobra do tique anterior".into());
                row.last_reply_at = Some(1.0);
            }
            let failures = cache.decorate(&mut rows, |_| None);
            assert!(failures.is_empty(), "{name} tique {i}: {failures:?}");
            for (got, want) in rows.iter().zip(&want) {
                assert_eq!(
                    (&got.last_reply, got.last_reply_at),
                    (&want.last_reply, want.last_reply_at),
                    "{name} tique {i}: {}",
                    want.name
                );
                if want.last_reply.is_some() {
                    seen.insert((want.provider.clone(), want.headless));
                }
            }
        }
    }
    // Claude com e sem terminal e Codex passaram por aqui com resposta de verdade.
    for kind in [("claude".to_string(), false), ("claude".to_string(), true), ("codex".to_string(), false)] {
        assert!(seen.contains(&kind), "golden sem resposta de {kind:?}");
    }
}

#[test]
fn last_reply_plain_text_like_python() {
    use hangar_server::list::reply::plain_text;
    // Saída do `archive._texto_simples` para a mesma entrada.
    let md = "## Título\n\n- **item** com [link](http://x) e `código`\n   > citação\n1. um\n\x1cfim";
    assert_eq!(plain_text(md), "Título item com link e código citação um fim");
}

#[test]
fn last_reply_cache_by_transcript_and_mtime() {
    let dir = tempfile::tempdir().unwrap();
    let jsonl = dir.path().join("s.jsonl");
    let line = |text: &str| {
        serde_json::json!({"type": "assistant", "timestamp": "2027-01-15T08:00:05.000Z",
            "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}})
        .to_string()
            + "\n"
    };
    std::fs::write(&jsonl, line(&"ç".repeat(200))).unwrap();
    let mut row: SessionRow = serde_json::from_value(serde_json::json!({
        "name": "s", "jsonl": jsonl.to_str().unwrap(), "last_activity": 10.0})).unwrap();
    let mut cache = ReplyCache::default();
    assert!(cache.decorate(std::slice::from_mut(&mut row), |_| None).is_empty());
    // O corte de 160 é por caractere, como o fatiamento do Python.
    assert_eq!(row.last_reply.as_deref(), Some("ç".repeat(160).as_str()));

    // Mesmo transcript e mtime: não relê. A classificação devolve o mtime à linha a cada rodada.
    std::fs::write(&jsonl, line("nova")).unwrap();
    row.last_activity = Some(10.0);
    assert!(cache.decorate(std::slice::from_mut(&mut row), |_| None).is_empty());
    assert_eq!(row.last_reply.as_deref(), Some("ç".repeat(160).as_str()));

    // mtime novo: relê.
    row.last_activity = Some(11.0);
    assert!(cache.decorate(std::slice::from_mut(&mut row), |_| None).is_empty());
    assert_eq!(row.last_reply.as_deref(), Some("nova"));

    // Trabalhando: sem resposta.
    row.state = "working".into();
    assert!(cache.decorate(std::slice::from_mut(&mut row), |_| None).is_empty());
    assert_eq!((row.last_reply, row.last_reply_at), (None, None));

    let pi_jsonl = dir.path().join("pi.jsonl");
    let pi_line = |text: &str| serde_json::json!({"type":"message","id":"reply-pi",
        "message":{"role":"assistant","timestamp":1_794_175_452_544u64,
            "content":[{"type":"text","text":text}]}}).to_string() + "\n";
    std::fs::write(&pi_jsonl, pi_line("Resposta do Pi")).unwrap();
    let mut pi: SessionRow = serde_json::from_value(serde_json::json!({
        "name":"p","provider":"pi","jsonl":pi_jsonl,"last_activity":20.0})).unwrap();
    assert!(cache.decorate(std::slice::from_mut(&mut pi), |_| None).is_empty());
    assert_eq!(pi.last_reply.as_deref(), Some("Resposta do Pi"));
    assert_eq!(pi.last_reply_at, Some(1_794_175_452.544));
    std::fs::write(&pi_jsonl, pi_line("Nova resposta do Pi")).unwrap();
    pi.last_activity = Some(20.0);
    assert!(cache.decorate(std::slice::from_mut(&mut pi), |_| None).is_empty());
    assert_eq!(pi.last_reply.as_deref(), Some("Resposta do Pi"));
    pi.last_activity = Some(21.0);
    assert!(cache.decorate(std::slice::from_mut(&mut pi), |_| None).is_empty());
    assert_eq!(pi.last_reply.as_deref(), Some("Nova resposta do Pi"));
}

/// O transcript tocado sem conversa nova, com aviso de sistema no fim: o tempo da sessão parada não anda.
#[test]
fn idle_activity_is_the_last_conversation_event_not_the_mtime() {
    let dir = tempfile::tempdir().unwrap();
    let jsonl = dir.path().join("s.jsonl");
    let lines = [
        serde_json::json!({"type": "assistant", "timestamp": "2027-01-15T08:00:05.000Z",
            "message": {"role": "assistant", "content": [{"type": "text", "text": "pronto"}]}}),
        serde_json::json!({"type": "user", "timestamp": "2027-01-15T09:00:00.000Z",
            "message": {"role": "user", "content": "e agora?"}}),
        serde_json::json!({"type": "system", "subtype": "informational", "timestamp": "2027-01-15T20:00:00.000Z",
            "content": "hangar: hooks.json changed — reloaded"}),
        serde_json::json!({"type": "attachment", "timestamp": "2027-01-15T21:00:00.000Z",
            "attachment": {"type": "hook_additional_context", "hookEvent": "Stop", "content": ["aviso"]}}),
    ];
    std::fs::write(&jsonl, lines.map(|l| l.to_string() + "\n").concat()).unwrap();
    let touched = 1_900_000_000.0;
    let mut row: SessionRow = serde_json::from_value(serde_json::json!({
        "name": "s", "state": "idle", "jsonl": jsonl.to_str().unwrap(), "last_activity": touched})).unwrap();
    let mut cache = ReplyCache::default();
    assert!(cache.decorate(std::slice::from_mut(&mut row), |_| None).is_empty());
    // O pedido depois da resposta conta pela hora da linha; os avisos, não.
    assert_eq!(row.last_activity, row.last_reply_at.map(|at| at + 3595.0));
    assert_ne!(row.last_activity, Some(touched));

    // Trabalhando continua no mtime: é ele que mostra o turno andando.
    row.state = "working".into();
    row.last_activity = Some(touched);
    assert!(cache.decorate(std::slice::from_mut(&mut row), |_| None).is_empty());
    assert_eq!(row.last_activity, Some(touched));
}

/// O adormecer reconfere pelo mesmo tempo: o arquivo recém-tocado não faz a conversa antiga parecer nova.
#[test]
fn conversation_idle_ignores_the_mtime_unless_no_event_is_dated() {
    use hangar_server::list::reply::conversation_idle;
    use hangar_server::transcript::Provider;
    use std::time::Duration;

    let dir = tempfile::tempdir().unwrap();
    let jsonl = dir.path().join("s.jsonl");
    let old = serde_json::json!({"type": "assistant", "timestamp": "2020-01-01T00:00:00.000Z",
        "message": {"role": "assistant", "content": [{"type": "text", "text": "pronto"}]}});
    std::fs::write(&jsonl, old.to_string() + "\n").unwrap();
    assert!(conversation_idle(Provider::Claude, &jsonl).unwrap() > Duration::from_secs(86_400));

    let notice = serde_json::json!({"type": "system", "subtype": "informational", "timestamp": "2020-01-01T00:00:00.000Z", "content": "x"});
    std::fs::write(&jsonl, notice.to_string() + "\n").unwrap();
    assert!(conversation_idle(Provider::Claude, &jsonl).unwrap() < Duration::from_secs(3_600));
}

#[test]
fn last_reply_read_failure_surfaces_without_cache() {
    let dir = tempfile::tempdir().unwrap();
    // Um diretório no lugar do transcript: abrir dá certo, ler não.
    let mut row: SessionRow = serde_json::from_value(serde_json::json!({
        "name": "s", "jsonl": dir.path().to_str().unwrap(), "last_activity": 10.0,
        "last_reply": "velha", "last_reply_at": 1.0})).unwrap();
    let mut cache = ReplyCache::default();
    let failures = cache.decorate(std::slice::from_mut(&mut row), |_| None);
    assert_eq!(failures.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["s"]);
    assert_eq!((row.last_reply.as_deref(), row.last_reply_at), (None, None));
    // Sem cache: o próximo tique tenta de novo.
    assert_eq!(cache.decorate(std::slice::from_mut(&mut row), |_| None).len(), 1);
}

#[test]
fn last_reply_forget_and_rename() {
    let dir = tempfile::tempdir().unwrap();
    let jsonl = dir.path().join("s.jsonl");
    let line = |text: &str| {
        serde_json::json!({"type": "assistant", "message": {"role": "assistant",
            "content": [{"type": "text", "text": text}]}})
        .to_string()
            + "\n"
    };
    std::fs::write(&jsonl, line("antes")).unwrap();
    let row = |name: &str| -> SessionRow {
        serde_json::from_value(serde_json::json!({
            "name": name, "jsonl": jsonl.to_str().unwrap(), "last_activity": 10.0})).unwrap()
    };
    let mut cache = ReplyCache::default();
    let mut a = row("a");
    assert!(cache.decorate(std::slice::from_mut(&mut a), |_| None).is_empty());
    // Sem relógio na linha, `last_reply_at` cai no `last_activity`.
    assert_eq!((a.last_reply.as_deref(), a.last_reply_at), (Some("antes"), Some(10.0)));
    std::fs::write(&jsonl, line("depois")).unwrap();

    cache.rename("a", "b");
    let mut b = row("b");
    assert!(cache.decorate(std::slice::from_mut(&mut b), |_| None).is_empty());
    assert_eq!(b.last_reply.as_deref(), Some("antes"));

    cache.forget("b");
    assert!(cache.decorate(std::slice::from_mut(&mut b), |_| None).is_empty());
    assert_eq!(b.last_reply.as_deref(), Some("depois"));
}

/// A resposta final que termina em letras marca a linha parada; pedido do dono depois dela, resposta sem letras ou a
/// sessão trabalhando desmarcam.
#[test]
fn a_lettered_final_reply_marks_the_row_until_the_owner_answers() {
    let dir = tempfile::tempdir().unwrap();
    let jsonl = dir.path().join("s.jsonl");
    let assistant = |text: &str| serde_json::json!({"type": "assistant", "timestamp": "2027-01-15T08:00:05.000Z",
        "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}}).to_string() + "\n";
    let user = serde_json::json!({"type": "user", "timestamp": "2027-01-15T08:01:00.000Z",
        "message": {"role": "user", "content": "1A"}}).to_string() + "\n";
    let options = "Como sigo?\n\n- **A) Corrigir agora**\n- **B) Abrir tarefa**\n\nRecomendo a A.";
    let mut row: SessionRow = serde_json::from_value(serde_json::json!({
        "name": "s", "state": "idle", "jsonl": jsonl.to_str().unwrap()})).unwrap();
    let mut cache = ReplyCache::default();
    let mut read = |row: &mut SessionRow, content: String, mtime: f64| {
        std::fs::write(&jsonl, content).unwrap();
        row.last_activity = Some(mtime);
        assert!(cache.decorate(std::slice::from_mut(row), |_| None).is_empty());
    };

    read(&mut row, assistant(options), 10.0);
    assert!(row.awaiting_reply);
    assert!(row.last_reply.is_some());

    read(&mut row, assistant(options) + &user, 11.0);
    assert!(!row.awaiting_reply && !row.lettered_options, "o dono já respondeu");
    assert!(row.last_reply.is_some(), "a resposta continua na linha");

    read(&mut row, assistant("Pronto, corrigi o parser."), 12.0);
    assert!(!row.awaiting_reply && !row.lettered_options);

    read(&mut row, assistant(&format!("{options}\nUm.\nDois.\nTrês.")), 12.5);
    assert!(!row.awaiting_reply && row.lettered_options, "os botões continuam na conversa");

    row.state = "working".into();
    read(&mut row, assistant(options), 13.0);
    assert!(!row.awaiting_reply, "trabalhando não tem resposta");
}

/// A marca só fica na sessão livre e do dono: parada, sem fila nem pergunta, fora de filha ligada e de orquestração.
#[test]
fn the_awaiting_mark_stays_only_on_a_free_row() {
    use hangar_server::list::reply::{only_free, orq_groups};
    let mut rows: Vec<SessionRow> = serde_json::from_value(serde_json::json!([
        {"name": "livre", "state": "idle", "awaiting_reply": true},
        {"name": "trabalhando", "state": "working", "awaiting_reply": true},
        {"name": "pergunta", "state": "awaiting_input", "awaiting_reply": true},
        {"name": "fila", "state": "idle", "queue_waiting": 1, "awaiting_reply": true},
        {"name": "pendente", "state": "idle", "pending_questions": 1, "awaiting_reply": true},
        {"name": "filha", "state": "idle", "linked_by": "pai", "awaiting_reply": true},
        {"name": "filha-ocupada", "state": "working", "linked_by": "pai", "awaiting_reply": true},
        {"name": "filha-sem-letras", "state": "idle", "linked_by": "pai"},
        {"name": "arbitro", "state": "idle", "orq_arbiter": "arb", "awaiting_reply": true},
        {"name": "executor", "state": "idle", "pair_gid": "g1", "awaiting_reply": true},
        {"name": "g1-orq", "provider": "orq", "state": "idle", "pair_gid": "g1"},
        {"name": "sem-pai", "state": "idle", "orphaned_from": "pai", "awaiting_reply": true},
        {"name": "grupo", "state": "idle", "pair_gid": "g2", "awaiting_reply": true},
    ])).unwrap();
    let orq = orq_groups(rows.iter());
    only_free(&mut rows, &orq);
    let kept: Vec<&str> = rows.iter().filter(|r| r.awaiting_reply).map(|r| r.name.as_str()).collect();
    assert_eq!(kept, ["livre", "sem-pai", "grupo"]);
    let parented: Vec<&str> = rows.iter().filter(|r| r.awaiting_parent).map(|r| r.name.as_str()).collect();
    assert_eq!(parented, ["filha"], "a escolha da filha parada fica com o pai, e o modo noite a enxerga");
}
