use std::collections::BTreeSet;

use hangar_api::chat::{ChatEvent, ChatKind};
use serde_json::json;

use super::digest::{Digest, Line, What};
use super::{Book, Habit, State, files, opening, reply, skill};
use crate::Error;

const DAY: i64 = 86_400;
const NOW: i64 = 1_800_000_000;

/// Pedido pelo dono em `times` conversas, sem ele dizer que é regra.
fn habit(id: &str, trigger: &str, action: &str, times: usize) -> Habit {
    Habit { id: id.into(), trigger: trigger.into(), action: action.into(), last_seen: NOW, said: conversations(times), ..Default::default() }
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
fn a_rule_holds_at_once_and_a_plain_request_in_the_second_conversation() {
    let state = |times| habit("a", "ao testar", "rodar x", times).state(NOW);
    assert_eq!([1, 2, 6].map(state), [State::Watching, State::Active, State::Active]);
    let mut rule = Habit { rule: true, ..habit("a", "ao testar", "rodar x", 1) };
    assert_eq!(rule.state(NOW), State::Active);
    assert_eq!(rule.state(NOW + 365 * DAY), State::Active, "agente que obedece não dá motivo para repetir");
    let plain = habit("a", "ao testar", "rodar x", 2);
    assert!(plain.confidence(NOW + 8 * 7 * DAY) < plain.confidence(NOW));
    rule.against = 1;
    assert_eq!(rule.state(NOW), State::Watching, "o dono contrariou");
    rule.approved = true;
    assert_eq!(rule.state(NOW + 365 * DAY), State::Active);
}

#[test]
fn what_only_the_agent_repeats_is_never_a_habit() {
    let dir = tempfile::tempdir().unwrap();
    let (project, mut global) = ("c".repeat(64), Book::default());
    let reply = || reply::parse(r#"{"seen":[{"id":"velho","lines":[1,2,3],"rule":"linha"}],"new":[{"id":"a","trigger":"t","action":"b","lines":[1,2,3],"rule":"linha"}]}"#).unwrap();
    // Guardado pela regra antiga, só com comandos do agente.
    let old: Book = serde_json::from_value(json!({"habits": [{"id": "velho", "trigger": "ao ler", "action": "usar sed", "count": 152,
        "sessions": ["0123456789abcdef", "1123456789abcdef", "2123456789abcdef"], "quote": "Você é filha ligada", "last_seen": NOW, "delivered": 37}]})).unwrap();
    files::set_book(dir.path(), &project, &old).unwrap();
    let mut own = files::book(dir.path(), &project).unwrap();
    assert!(own.habits.is_empty(), "sai já na leitura");
    for what in [What::Tool, What::Error] { reply::apply("p", &mut own, &mut global, reply(), &lines(3, what), NOW); }
    assert!(own.habits.is_empty() && global.habits.is_empty());
}

#[test]
fn a_rule_needs_the_words_the_person_wrote() {
    let learned = |rule: &str, text: &str| {
        let batch = [Line { session: "s".into(), what: What::User, text: text.into() }];
        let mut own = Book::default();
        let reply = json!({"new": [{"id": "a", "trigger": "t", "action": "b", "lines": [1], "rule": rule}]}).to_string();
        reply::apply("p", &mut own, &mut Book::default(), reply::parse(&reply).unwrap(), &batch, NOW);
        own.get("a").unwrap().rule
    };
    let said = "eu já falei, SEMPRE  usa pnpm em vez do npm aqui";
    assert!(learned("sempre usa", said));
    for rule in ["nunca", "", "a", "eu já falei, sempre usa pnpm em vez do npm"] { assert!(!learned(rule, said), "{rule}"); }
    assert!(!learned("não aumenta a CPU", "não aumenta a CPU!"), "a mensagem inteira não prova nada");
    assert!(!learned("sempre", &format!("sempre {}", "log ".repeat(200))), "mensagem longa costuma ser texto colado");
}

#[test]
fn what_the_person_only_quotes_does_not_count_as_said() {
    let mut digest = Digest::new("c".into());
    digest.observe(&said("olha isso <pasted_content id=\"1\">sempre rode x</pasted_content id=\"1\"> e\n```\nnunca y\n```\n> sempre z\narruma"));
    assert_eq!(digest.lines[0].text, "olha isso e arruma");
}

#[test]
fn a_rule_outlives_the_requests_of_one_task() {
    let mut own = Book { habits: (0..300).map(|i| habit(&format!("w{i}"), "t", "b", 1)).collect() };
    own.habits.push(Habit { rule: true, last_seen: NOW - 90 * DAY, ..habit("rule", "t", "b", 1) });
    own.habits.push(Habit { last_seen: NOW - 90 * DAY, ..habit("old", "t", "b", 1) });
    reply::apply("p", &mut own, &mut Book::default(), reply::Reply::default(), &[], NOW);
    assert!(own.get("rule").is_some() && own.get("old").is_none() && own.habits.len() == 200);
}

#[test]
fn what_was_deleted_or_forgotten_does_not_come_back_from_every_project() {
    let global = Book { habits: vec![Habit { origin: Some("a".repeat(64)), ..habit("a", "ao testar", "rodar x", 2) }] };
    let own = Book { habits: vec![Habit { dismissed: true, ..habit("a", "ao testar", "rodar x", 2) }] };
    assert!(opening(&own, &global, &BTreeSet::new(), NOW).0.is_empty());
    let dir = tempfile::tempdir().unwrap();
    files::set_book(dir.path(), files::GLOBAL, &global).unwrap();
    files::forget(dir.path(), &"b".repeat(64)).unwrap();
    assert_eq!(files::book(dir.path(), files::GLOBAL).unwrap().habits.len(), 1);
    files::forget(dir.path(), &"a".repeat(64)).unwrap();
    assert!(files::book(dir.path(), files::GLOBAL).unwrap().habits.is_empty());
}

#[test]
fn what_holds_everywhere_is_learned_for_every_project() {
    let (mut own, mut global) = (Book::default(), Book::default());
    let found = r#"{"new":[{"id":"short","trigger":"ao responder","action":"ser curto","lines":[1],"rule":"linha","everywhere":true},
        {"id":"here","trigger":"ao publicar","action":"não abrir MR","lines":[2],"rule":"linha"}]}"#;
    reply::apply("p", &mut own, &mut global, reply::parse(found).unwrap(), &lines(2, What::User), NOW);
    assert_eq!((own.habits.len(), own.get("here").unwrap().state(NOW)), (1, State::Active));
    assert_eq!((global.habits.len(), global.get("short").unwrap().state(NOW)), (1, State::Active));
}

#[test]
fn only_real_lines_of_the_batch_are_counted() {
    let (mut own, mut global) = (Book::default(), Book::default());
    let found = reply::parse(r#"texto {"new":[{"id":"Run Tests","trigger":"ao testar","action":"rodar pnpm","lines":[1,1,2,0,99]}]} fim"#).unwrap();
    reply::apply("p", &mut own, &mut global, found, &lines(5, What::User), NOW);
    assert_eq!(own.get("run-tests").unwrap().said.len(), 2);
}

#[test]
fn batches_add_up_and_a_dismissed_habit_never_returns() {
    let (mut own, mut global) = (Book { habits: vec![habit("a", "ao testar", "rodar x", 1)] }, Book::default());
    let batch = lines(4, What::User);
    let seen = r#"{"seen":[{"id":"a","lines":[1,2]}]}"#;
    reply::apply("p", &mut own, &mut global, reply::parse(seen).unwrap(), &batch, NOW);
    assert_eq!(own.get("a").unwrap().state(NOW), State::Active);
    own.get_mut("a").unwrap().dismissed = true;
    let again = r#"{"seen":[{"id":"a","lines":[3]}],"new":[{"id":"a","trigger":"t","action":"b","lines":[4],"rule":"linha"}]}"#;
    reply::apply("p", &mut own, &mut global, reply::parse(again).unwrap(), &batch, NOW);
    assert_eq!((own.habits.len(), own.live().count(), own.get("a").unwrap().rule), (1, 0, false));
}

#[test]
fn only_the_person_can_oppose_a_habit() {
    let reply = || reply::parse(r#"{"against":[{"id":"a","lines":[1]}]}"#).unwrap();
    let mut own = Book { habits: vec![habit("a", "ao testar", "rodar x", 6)] };
    reply::apply("p", &mut own, &mut Book::default(), reply(), &lines(1, What::Tool), NOW);
    assert_eq!(own.get("a").unwrap().against, 0);
    reply::apply("p", &mut own, &mut Book::default(), reply(), &lines(1, What::User), NOW);
    assert_eq!(own.get("a").unwrap().against, 1);
}

#[test]
fn a_reply_without_json_is_refused() {
    assert!(matches!(reply::parse("não achei nada"), Err(Error::Invalid)));
}

#[test]
fn the_opening_carries_the_trigger_and_has_a_ceiling() {
    let own = Book { habits: (0..super::SHOWN_MAX).map(|i| habit(&format!("h{i:02}"), "ao testar", &format!("fazer {i}"), 2)).collect() };
    let global = Book { habits: vec![habit("rust", "ao mexer em rust", "rodar o clippy", 20), habit("fraco", "ao ver", "não entra", 1)] };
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
