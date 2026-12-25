use std::collections::BTreeSet;

use hangar_api::chat::{ChatEvent, ChatKind};
use serde_json::json;

use super::digest::{Digest, Line, What};
use super::{Book, Habit, State, files, opening, reply, skill};
use crate::Error;

const DAY: i64 = 86_400;
const NOW: i64 = 1_800_000_000;

fn habit(id: &str, trigger: &str, action: &str, count: u32) -> Habit {
    Habit { id: id.into(), trigger: trigger.into(), action: action.into(), count, last_seen: NOW, sessions: conversations(3), ..Default::default() }
}

fn conversations(n: usize) -> BTreeSet<String> { (0..n).map(|i| format!("s{i}")).collect() }

fn tool(id: &str, name: &str, input: serde_json::Value) -> ChatEvent {
    ChatEvent { kind: ChatKind::ToolUse, id: format!("u{id}"), tool_use_id: Some(id.into()), tool_name: Some(name.into()),
        tool_input: input.as_object().cloned(), ..Default::default() }
}

fn result(id: &str, text: &str, failed: bool) -> ChatEvent {
    ChatEvent { kind: ChatKind::ToolResult, id: format!("r{id}"), tool_use_id: Some(id.into()), result: Some(text.into()),
        is_error: Some(failed), ..Default::default() }
}

fn said(text: &str) -> ChatEvent {
    ChatEvent { kind: ChatKind::UserMsg, id: "m".into(), text: Some(text.into()), ..Default::default() }
}

fn lines(n: usize, what: What) -> Vec<Line> {
    (0..n).map(|i| Line { session: format!("c{}", i % 2), what, text: format!("linha {i}") }).collect()
}

#[test]
fn the_cut_keeps_the_command_the_error_and_the_correction() {
    let mut digest = Digest::new("c".into());
    for event in [
        tool("1", "Bash", json!({"command": "npm test"})),
        result("1", &format!("Missing script {}", "x".repeat(4_000)), true),
        said("usa pnpm, não npm"),
        tool("2", "Read", json!({"file_path": "/p/package.json"})),
        result("2", "conteúdo que não pode sair", false),
        tool("3", "Write", json!({"file_path": "/p/a.ts", "content": "código que não pode sair"})),
        tool("4", "Outra", json!({"modo": "x", "corpo": "linha\nlonga"})),
    ] { digest.observe(&event); }
    let sent: Vec<&str> = digest.lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(sent[0], "Bash: npm test");
    assert!(sent[1].starts_with("Bash: Missing script") && sent[1].chars().count() < 220);
    assert_eq!(&sent[2..], ["usa pnpm, não npm", "Read: /p/package.json", "Write: /p/a.ts", "Outra: modo=x"]);
}

#[test]
fn a_secret_is_masked_before_the_cut() {
    let secret = format!("ghp_{}", "abcdefghij".repeat(3));
    let mut digest = Digest::new("c".into());
    digest.observe(&tool("1", "Bash", json!({"command": format!("{} {secret}", "a".repeat(280))})));
    digest.observe(&said(&format!("o token é {secret}")));
    assert!(digest.lines.iter().all(|l| !l.text.contains("abcdefghij")), "{:?}", digest.lines);
}

#[test]
fn a_password_in_a_shell_command_never_leaves() {
    for command in ["PGPASSWORD=hunter2 psql -h db", "export DB_PASSWORD='hunter2 x'", "tool --password hunter2 run", "curl -u ana:hunter2 https://x",
        "mysql -uroot -phunter2 base", "sqlcmd -S db -U sa -P hunter2 -Q x", "sshpass -p hunter2 ssh ana@x", "curl -H 'X-Api-Key: hunter2' x"] {
        let mut digest = Digest::new("c".into());
        digest.observe(&tool("1", "Bash", json!({"command": command})));
        let sent = &digest.lines[0].text;
        assert!(!sent.contains("hunter2") && sent.contains("***"), "{sent}");
    }
    let mut digest = Digest::new("c".into());
    digest.observe(&tool("1", "Bash", json!({"command": "git push -u origin main && pnpm vitest run -p web"})));
    assert_eq!(digest.lines[0].text, "Bash: git push -u origin main && pnpm vitest run -p web");
}

#[test]
fn code_inside_a_command_stays_here() {
    for (command, sent) in [
        ("cat > a.rs <<'EOF'\nlet segredo = 1;\nEOF", "Bash: cat > a.rs <<'EOF'"),
        ("python3 -c 'print(segredo)'", "Bash: python3 -c"),
        ("apply_patch <<'EOF'\n*** Begin Patch\n*** Update File: src/a.rs\n+let segredo = 1;\n*** End Patch\nEOF", "Bash: *** Update File: src/a.rs"),
    ] {
        let mut digest = Digest::new("c".into());
        digest.observe(&tool("1", "Bash", json!({"command": command})));
        assert_eq!(digest.lines[0].text, sent);
    }
}

#[test]
fn a_codex_patch_sends_only_the_files() {
    let mut digest = Digest::new("c".into());
    digest.observe(&tool("1", "apply_patch", json!({"input": "*** Begin Patch\n*** Update File: src/a.rs\n+segredo do código\n*** End Patch"})));
    assert_eq!(digest.lines[0].text, "apply_patch: *** Update File: src/a.rs");
}

#[test]
fn repetition_raises_the_confidence_and_time_or_opposition_lowers_it() {
    let state = |count| habit("a", "ao testar", "rodar x", count).state(NOW);
    assert_eq!([state(2), state(3), state(5), state(6), state(11)],
        [State::Candidate, State::Watching, State::Watching, State::Active, State::Active]);
    let mut strong = habit("a", "ao testar", "rodar x", 6);
    assert!(strong.confidence(NOW + 8 * 7 * DAY) < strong.confidence(NOW));
    strong.against = 1;
    assert_eq!(strong.state(NOW), State::Watching);
    strong.approved = true;
    assert_eq!(strong.state(NOW + 365 * DAY), State::Active);
}

#[test]
fn one_long_conversation_is_not_a_habit() {
    let seen_in = |n, said| Habit { sessions: conversations(n), said: conversations(said), ..habit("a", "ao testar", "rodar x", 40) };
    assert_eq!([1, 2, 3].map(|n| seen_in(n, 0).state(NOW)), [State::Watching, State::Watching, State::Active]);
    assert_eq!([1, 2].map(|said| seen_in(2, said).state(NOW)), [State::Watching, State::Active], "a pessoa precisa ter dito nas duas");
    let approved = Habit { approved: true, ..seen_in(1, 0) };
    assert_eq!(approved.state(NOW), State::Active, "o dono mandou valer");
}

#[test]
fn conversations_counted_the_old_way_do_not_add_to_the_new_ones() {
    let old: std::collections::BTreeSet<_> = ["0123456789ab", "ba9876543210", "abcdef012345"].map(String::from).into();
    let mut own = Book { habits: vec![Habit { sessions: old.clone(), said: old, ..habit("a", "ao testar", "rodar x", 6) }] };
    assert_eq!(own.habits[0].state(NOW), State::Watching, "já na abertura, antes da próxima análise");
    let seen = r#"{"seen":[{"id":"a","lines":[1]}]}"#;
    reply::apply(&mut own, &mut Book::default(), reply::parse(seen).unwrap(), &lines(1, What::Tool), NOW);
    assert_eq!(own.get("a").unwrap().state(NOW), State::Watching);
}

#[test]
fn a_ticket_or_a_temporary_file_never_becomes_a_habit() {
    let learned = |action: &str, what| {
        let mut own = Book::default();
        let reply = json!({"new": [{"id": "a", "trigger": "ao testar", "action": action, "lines": [1]}]}).to_string();
        reply::apply(&mut own, &mut Book::default(), reply::parse(&reply).unwrap(), &lines(1, what), NOW);
        !own.habits.is_empty()
    };
    for action in ["usar bash /mnt/deposito/tmp/pm-21373-helm/ritmo.sh", "gravar o log em `/tmp/vw`", "seguir a PM-21373", "seguir a PM-123", r"executar C:\Users\ana\AppData\Local\Temp\passo.ps1"] { assert!(!learned(action, What::Tool), "{action}"); }
    for action in ["criar a worktree em /mnt/deposito/tmp/<PM>", "gravar a saída em /tmp", "usar datas ISO-8601", "conferir o SHA-256", "seguir ECMA-262 e IEEE-754", "editar /work/loja/tmp/cache.rs", r"gravar em C:\Temp\%USERNAME%", "gravar em /tmp/.", "limpar /tmp/$USER", "salvar em windows-1252",
        "limpar src/tmp/cache"] { assert!(learned(action, What::Tool), "{action}"); }
    assert!(learned("usar a trava /tmp/build.lock", What::User), "a pessoa pediu");
    let mut own = Book { habits: vec![habit("velho", "ao esperar", "rodar /tmp/x/ritmo.sh", 12), habit("bom", "ao testar", "rodar x", 6)] };
    reply::apply(&mut own, &mut Book::default(), reply::Reply::default(), &[], NOW);
    assert!(own.get("velho").is_none() && own.get("bom").is_some(), "o que já estava guardado também sai");
}

#[test]
fn only_real_lines_of_the_batch_are_counted() {
    let (mut own, mut global) = (Book::default(), Book::default());
    let batch = lines(5, What::Tool);
    let found = reply::parse(r#"texto {"new":[{"id":"Run Tests","trigger":"ao testar","action":"rodar pnpm","lines":[1,1,2,0,99]}]} fim"#).unwrap();
    reply::apply(&mut own, &mut global, found, &batch, NOW);
    let habit = own.get("run-tests").unwrap();
    assert_eq!((habit.count, habit.sessions.len()), (2, 2));
}

#[test]
fn an_error_and_its_fix_side_by_side_are_one_occurrence() {
    let batch: Vec<Line> = ["a", "a", "a", "a", "b"].map(|s| Line { session: s.into(), what: What::Tool, text: "x".into() }).into();
    let mut own = Book::default();
    let found = reply::parse(r#"{"new":[{"id":"a","trigger":"t","action":"b","lines":[1,2,4,5]}]}"#).unwrap();
    reply::apply(&mut own, &mut Book::default(), found, &batch, NOW);
    assert_eq!(own.get("a").unwrap().count, 3);
}

#[test]
fn batches_add_up_and_a_dismissed_habit_never_returns() {
    let (mut own, mut global) = (Book { habits: vec![habit("a", "ao testar", "rodar x", 4)] }, Book::default());
    let batch = lines(4, What::Tool);
    let seen = r#"{"seen":[{"id":"a","lines":[1,2]}]}"#;
    reply::apply(&mut own, &mut global, reply::parse(seen).unwrap(), &batch, NOW);
    assert_eq!(own.get("a").unwrap().state(NOW), State::Active);
    own.get_mut("a").unwrap().dismissed = true;
    let again = r#"{"seen":[{"id":"a","lines":[3]}],"new":[{"id":"a","trigger":"t","action":"b","lines":[4]}]}"#;
    reply::apply(&mut own, &mut global, reply::parse(again).unwrap(), &batch, NOW);
    assert_eq!((own.habits.len(), own.live().count(), own.get("a").unwrap().count), (1, 0, 6));
}

#[test]
fn only_the_person_can_oppose_a_habit() {
    let reply = || reply::parse(r#"{"against":[{"id":"a","lines":[1]}]}"#).unwrap();
    let mut own = Book { habits: vec![habit("a", "ao testar", "rodar x", 6)] };
    reply::apply(&mut own, &mut Book::default(), reply(), &lines(1, What::Tool), NOW);
    assert_eq!(own.get("a").unwrap().against, 0);
    reply::apply(&mut own, &mut Book::default(), reply(), &lines(1, What::User), NOW);
    assert_eq!(own.get("a").unwrap().against, 1);
}

#[test]
fn a_reply_without_json_is_refused() {
    assert!(matches!(reply::parse("não achei nada"), Err(Error::Invalid)));
}

#[test]
fn the_opening_carries_the_trigger_and_at_most_six() {
    let own = Book { habits: (0..8).map(|i| habit(&format!("h{i}"), "ao testar", &format!("fazer {i}"), 6)).collect() };
    let mut weak = habit("fraco", "ao ver", "não entra", 3);
    weak.last_seen = NOW;
    let global = Book { habits: vec![habit("rust", "ao mexer em rust", "rodar o clippy", 20), weak] };
    let (text, shown) = opening(&own, &global, &BTreeSet::from(["rust".to_owned()]), NOW);
    assert_eq!(shown.len(), super::SHOWN_MAX);
    assert_eq!(shown[0], (true, "rust".to_owned()));
    assert!(text.contains("- ao testar: fazer 0") && !text.contains("não entra"));
    assert!(opening(&Book::default(), &Book::default(), &BTreeSet::new(), NOW).0.is_empty());
}

#[test]
fn habits_of_the_same_situation_become_one_skill_that_never_replaces_another() {
    let book = Book { habits: vec![
        habit("run-tests", "ao testar", "rodar com pnpm vitest", 8),
        habit("only-changed", "ao testar", "limitar aos arquivos alterados", 7),
        habit("other", "quando publicar", "conferir o changelog", 7),
    ] };
    let groups = skill::groups(&book, NOW);
    assert_eq!(groups, [["run-tests", "only-changed"]]);
    let draft = skill::draft(&book, &groups[0]).unwrap();
    assert!(draft.content.contains("- limitar aos arquivos alterados"));
    let dir = tempfile::tempdir().unwrap();
    let path = skill::save(dir.path(), &draft.name, &draft.content).unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap(), draft.content);
    assert!(matches!(skill::save(dir.path(), &draft.name, &draft.content), Err(Error::Conflict)));
    let renamed = skill::save(dir.path(), "outro-nome", &draft.content).unwrap();
    assert!(std::fs::read_to_string(renamed).unwrap().starts_with("---\nname: outro-nome\ndescription:"));
    assert!(matches!(skill::save(dir.path(), "../fora", &draft.content), Err(Error::Invalid)));
}

#[test]
fn the_queue_gives_back_only_what_was_not_analyzed_and_leaves_with_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let (root, project) = (dir.path(), "a".repeat(64));
    let all = lines(5, What::Tool);
    files::append(root, &project, &all[..3]).unwrap();
    files::append(root, &project, &all[3..]).unwrap();
    files::consume(root, &project, &all[..4]).unwrap();
    assert_eq!(files::queue(root, &project).unwrap(), all[4..]);
    files::set_book(root, &project, &Book { habits: vec![habit("a", "t", "b", 3)] }).unwrap();
    std::fs::write(files::home(root).join("ledger.json"), "{partido").unwrap();
    files::forget(root, &project).unwrap();
    assert!(files::queues(root).unwrap().is_empty() && files::books(root).unwrap().is_empty());
}

#[test]
fn a_damaged_file_is_an_error_and_not_an_empty_book() {
    let dir = tempfile::tempdir().unwrap();
    let project = "b".repeat(64);
    files::set_book(dir.path(), &project, &Book::default()).unwrap();
    std::fs::write(files::home(dir.path()).join("books").join(format!("{project}.json")), "{").unwrap();
    assert!(matches!(files::book(dir.path(), &project), Err(Error::Unavailable)));
}

#[test]
fn the_month_spend_starts_over() {
    let mut ledger = files::Ledger::default();
    ledger.charge("2026-12", 1.5);
    ledger.charge("2026-12", 0.5);
    assert_eq!((ledger.spent("2026-12"), ledger.spent("2027-01")), (2., 0.));
    ledger.charge("2027-01", 0.25);
    assert_eq!(ledger.spent("2027-01"), 0.25);
}
