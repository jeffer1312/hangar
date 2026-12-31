//! Conversa nativa levada a outra máquina: coletar em A, pôr em B, aposentar em A.
use std::path::{Path, PathBuf};

use hangar_archive_resume::portable::{collect, place, retire, sizes};
use hangar_session_open_policy::AgentProvider;

const SID: &str = "11111111-1111-1111-1111-111111111111";

fn put(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn names(files: &[(String, PathBuf)]) -> Vec<String> {
    let mut out: Vec<String> = files.iter().map(|(name, _)| name.clone()).collect();
    out.sort();
    out
}

/// O que o pacote faz entre as máquinas: cada arquivo copiado para \`dir/<nome>\`.
fn carry(files: &[(String, PathBuf)], dir: &Path) -> Vec<String> {
    for (name, path) in files { put(&dir.join(name), &std::fs::read_to_string(path).unwrap()); }
    names(files)
}

fn claude_a(root: &Path) -> PathBuf {
    let cfg = root.join("a");
    let transcript = cfg.join("projects/-w-p").join(format!("{SID}.jsonl"));
    put(&transcript, "l1\n");
    put(&cfg.join("projects/-w-p").join(SID).join("subagents/agent-1.jsonl"), "s\n");
    put(&cfg.join("projects/-w-p/22222222-2222-2222-2222-222222222222.jsonl"), "outra\n");
    put(&cfg.join("file-history").join(SID).join("v1"), "x");
    transcript
}

#[test]
fn collect_claude_takes_the_transcript_and_its_folder_but_not_the_file_history() {
    let root = tempfile::tempdir().unwrap();
    let transcript = claude_a(root.path());
    let files = collect(AgentProvider::Claude, &transcript, &root.path().join("stage")).unwrap();
    assert_eq!(names(&files), [format!("projects/-w-p/{SID}.jsonl"), format!("projects/-w-p/{SID}/subagents/agent-1.jsonl")]);
}

#[test]
fn collect_codex_files_the_rollout_under_the_date_of_its_name() {
    let root = tempfile::tempdir().unwrap();
    let name = format!("rollout-2026-11-30T10-00-00-{SID}.jsonl");
    let rollout = root.path().join("codex/archived_sessions").join(&name);
    put(&rollout, "{}\n");
    let files = collect(AgentProvider::Codex, &rollout, &root.path().join("stage")).unwrap();
    assert_eq!(names(&files), [format!("sessions/2026/11/30/{name}")]);
}

#[test]
fn collect_pi_takes_the_jsonl_and_the_artifacts_beside_it() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("sessions/--w-p--");
    let transcript = folder.join(format!("2026-12-01T10-00-00_{SID}.jsonl"));
    put(&transcript, "{}\n");
    put(&folder.join(format!("2026-12-01T10-00-00_{SID}/art.txt")), "a");
    put(&folder.join("2026-12-01T09-00-00_33333333-3333-3333-3333-333333333333.jsonl"), "{}\n");
    for provider in [AgentProvider::Pi, AgentProvider::Omp] {
        let files = collect(provider, &transcript, &root.path().join("stage")).unwrap();
        assert_eq!(names(&files), [format!("--w-p--/2026-12-01T10-00-00_{SID}.jsonl"), format!("--w-p--/2026-12-01T10-00-00_{SID}/art.txt")]);
    }
}

const KIMI_SID: &str = "session_11111111-1111-1111-1111-111111111111";

fn kimi_a(home: &Path, cwd: &str) -> PathBuf {
    let dir = home.join("sessions/wd_p_abc").join(KIMI_SID);
    put(&dir.join("agents/main/wire.jsonl"), "w1\n");
    put(&dir.join("state.json"), "{}");
    let line = |sid: &str, dir: &Path| serde_json::json!({"sessionId": sid, "sessionDir": dir, "workDir": cwd, "title": "t"}).to_string();
    put(&home.join("session_index.jsonl"), &format!("{}\n{}\n", line("session_outra", &home.join("x")), line(KIMI_SID, &dir)));
    dir.join("agents/main/wire.jsonl")
}

#[test]
fn collect_kimi_takes_the_session_folder_and_only_its_index_line() {
    let root = tempfile::tempdir().unwrap();
    let wire = kimi_a(&root.path().join("kimi"), "/w/p");
    let files = collect(AgentProvider::Kimi, &wire, &root.path().join("stage")).unwrap();
    assert_eq!(names(&files), ["session_index.jsonl".to_owned(), format!("sessions/wd_p_abc/{KIMI_SID}/agents/main/wire.jsonl"),
        format!("sessions/wd_p_abc/{KIMI_SID}/state.json")]);
    let index = files.iter().find(|(name, _)| name == "session_index.jsonl").unwrap();
    let line: serde_json::Value = serde_json::from_str(std::fs::read_to_string(&index.1).unwrap().trim()).unwrap();
    assert_eq!((line["sessionId"].as_str(), line["title"].as_str()), (Some(KIMI_SID), Some("t")));
    let sent: u64 = files.iter().map(|(_, file)| std::fs::metadata(file).unwrap().len()).sum();
    assert_eq!(sizes(AgentProvider::Kimi, &wire).unwrap().iter().sum::<u64>(), sent, "a prévia mede o que vai");
}

#[test]
fn collect_antigravity_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("t.jsonl");
    put(&path, "{}\n");
    let error = collect(AgentProvider::Antigravity, &path, &root.path().join("stage")).unwrap_err();
    assert_eq!(error.code, Some("machine_move_conversation_not_portable"));
}

#[test]
fn place_claude_lands_in_the_project_of_the_new_cwd_and_the_undo_removes_it() {
    let root = tempfile::tempdir().unwrap();
    let files = collect(AgentProvider::Claude, &claude_a(root.path()), &root.path().join("stage")).unwrap();
    let pkg = root.path().join("pkg");
    let carried = carry(&files, &pkg);
    let b = root.path().join("b");
    let placed = place(AgentProvider::Claude, &pkg, &carried, &b, "/x/q").unwrap();
    let dst = b.join("projects/-x-q");
    assert_eq!(placed.session_id, SID);
    assert!(!placed.fork);
    assert_eq!(placed.transcript, dst.join(format!("{SID}.jsonl")));
    assert_eq!(std::fs::read_to_string(&placed.transcript).unwrap(), "l1\n");
    assert!(dst.join(SID).join("subagents/agent-1.jsonl").is_file());
    assert!(!b.join("file-history").exists());
    assert!(placed.undo.run().is_empty());
    assert!(!dst.join(format!("{SID}.jsonl")).exists() && !dst.join(SID).exists());
}

#[test]
fn place_codex_lands_in_the_sessions_of_the_rollout_date() {
    let root = tempfile::tempdir().unwrap();
    let name = format!("rollout-2026-11-30T10-00-00-{SID}.jsonl");
    let rollout = root.path().join("codex-a/sessions/2026/11/30").join(&name);
    put(&rollout, "{}\n");
    let files = collect(AgentProvider::Codex, &rollout, &root.path().join("stage")).unwrap();
    let pkg = root.path().join("pkg");
    let carried = carry(&files, &pkg);
    let home = root.path().join("codex-b");
    let placed = place(AgentProvider::Codex, &pkg, &carried, &home, "/x/q").unwrap();
    assert_eq!(placed.session_id, SID);
    assert_eq!(placed.transcript, home.join("sessions/2026/11/30").join(&name));
    assert!(placed.transcript.is_file());
}

fn pi_a(root: &Path, cwd: &str) -> PathBuf {
    let transcript = root.join("pi-a/--w-p--").join(format!("2026-12-01T10-00-00_{SID}.jsonl"));
    put(&transcript, &format!("{}\n", serde_json::json!({"type": "session", "id": SID, "cwd": cwd})));
    transcript
}

#[test]
fn place_pi_resumes_by_id_on_the_same_path_and_forks_on_another() {
    let root = tempfile::tempdir().unwrap();
    for (cwd, fork) in [("/w/p", false), ("/x/q", true)] {
        let files = collect(AgentProvider::Pi, &pi_a(root.path(), "/w/p"), &root.path().join("stage")).unwrap();
        let pkg = root.path().join(format!("pkg-{fork}"));
        let carried = carry(&files, &pkg);
        let sessions = root.path().join(format!("pi-b-{fork}"));
        let placed = place(AgentProvider::Pi, &pkg, &carried, &sessions, cwd).unwrap();
        assert_eq!((placed.session_id.as_str(), placed.fork), (SID, fork));
        assert!(placed.transcript.is_file() && placed.transcript.starts_with(&sessions));
    }
}

#[test]
fn place_omp_and_kimi_refuse_another_path() {
    let root = tempfile::tempdir().unwrap();
    let files = collect(AgentProvider::Omp, &pi_a(root.path(), "/w/p"), &root.path().join("stage")).unwrap();
    let pkg = root.path().join("pkg");
    let carried = carry(&files, &pkg);
    let error = place(AgentProvider::Omp, &pkg, &carried, &root.path().join("omp-b"), "/x/q").unwrap_err();
    assert_eq!(error.code, Some("machine_move_conversation_other_path"));
    assert!(!root.path().join("omp-b").exists());

    let files = collect(AgentProvider::Kimi, &kimi_a(&root.path().join("kimi-a"), "/w/p"), &root.path().join("stage-k")).unwrap();
    let pkg = root.path().join("pkg-k");
    let carried = carry(&files, &pkg);
    let error = place(AgentProvider::Kimi, &pkg, &carried, &root.path().join("kimi-b"), "/x/q").unwrap_err();
    assert_eq!(error.code, Some("machine_move_conversation_other_path"));
}

#[test]
fn place_kimi_adds_the_index_line_pointing_here_and_the_undo_takes_it_out() {
    let root = tempfile::tempdir().unwrap();
    let files = collect(AgentProvider::Kimi, &kimi_a(&root.path().join("kimi-a"), "/w/p"), &root.path().join("stage")).unwrap();
    let pkg = root.path().join("pkg");
    let carried = carry(&files, &pkg);
    let home = root.path().join("kimi-b");
    put(&home.join("session_index.jsonl"), "{\"sessionId\":\"session_outra\",\"sessionDir\":\"/k\"}\n");
    let placed = place(AgentProvider::Kimi, &pkg, &carried, &home, "/w/p").unwrap();
    assert_eq!(placed.session_id, KIMI_SID);
    let dir = home.join("sessions/wd_p_abc").join(KIMI_SID);
    assert_eq!(placed.transcript, dir.join("agents/main/wire.jsonl"));
    // O Arquivo de B acha a conversa pelo índice de B.
    assert_eq!(hangar_archive_resume::kimi_jsonl(&home, KIMI_SID).unwrap().0, placed.transcript);
    assert!(placed.undo.run().is_empty());
    assert_eq!(std::fs::read_to_string(home.join("session_index.jsonl")).unwrap(), "{\"sessionId\":\"session_outra\",\"sessionDir\":\"/k\"}\n");
    assert!(!dir.join("agents/main/wire.jsonl").exists());
}

#[test]
fn place_replaces_an_old_copy_only_when_it_is_a_prefix_of_the_new_one() {
    let root = tempfile::tempdir().unwrap();
    let files = collect(AgentProvider::Claude, &claude_a(root.path()), &root.path().join("stage")).unwrap();
    std::fs::write(&files.iter().find(|(n, _)| n.ends_with(".jsonl") && !n.contains("subagents")).unwrap().1, "l1\nl2\n").unwrap();
    let pkg = root.path().join("pkg");
    let carried = carry(&files, &pkg);
    let b = root.path().join("b");
    // Cópia velha noutro projeto da conta: o --resume acharia duas.
    let old = b.join("projects/-velha").join(format!("{SID}.jsonl"));
    put(&old, "l1\n");
    let placed = place(AgentProvider::Claude, &pkg, &carried, &b, "/x/q").unwrap();
    assert!(!old.exists());
    assert_eq!(std::fs::read_to_string(&placed.transcript).unwrap(), "l1\nl2\n");
    assert!(placed.undo.run().is_empty());
    assert_eq!(std::fs::read_to_string(&old).unwrap(), "l1\n", "o desfazer devolve a cópia velha");

    put(&old, "divergiu\n");
    let pkg = root.path().join("pkg-2");
    let carried = carry(&files, &pkg);
    let error = place(AgentProvider::Claude, &pkg, &carried, &b, "/x/q").unwrap_err();
    assert_eq!(error.code, Some("machine_move_conversation_diverged"));
    assert_eq!(std::fs::read_to_string(&old).unwrap(), "divergiu\n");
    assert!(!b.join("projects/-x-q").join(format!("{SID}.jsonl")).exists());
}

#[test]
fn retire_and_round_trip_a_to_b_to_a() {
    let root = tempfile::tempdir().unwrap();
    let transcript = claude_a(root.path());
    let a = root.path().join("a");
    let files = collect(AgentProvider::Claude, &transcript, &root.path().join("stage-1")).unwrap();
    let pkg = root.path().join("pkg-1");
    let carried = carry(&files, &pkg);
    let b = root.path().join("b");
    let there = place(AgentProvider::Claude, &pkg, &carried, &b, "/x/q").unwrap();

    retire(AgentProvider::Claude, &transcript, &root.path().join("trash-a")).unwrap();
    assert!(!transcript.exists() && !a.join("projects/-w-p").join(SID).exists());
    assert!(root.path().join("trash-a/projects/-w-p").join(format!("{SID}.jsonl")).is_file());

    // A conversa anda em B e volta para A, na pasta de antes.
    std::fs::write(&there.transcript, "l1\nl2\n").unwrap();
    let files = collect(AgentProvider::Claude, &there.transcript, &root.path().join("stage-2")).unwrap();
    let pkg = root.path().join("pkg-2");
    let carried = carry(&files, &pkg);
    let back = place(AgentProvider::Claude, &pkg, &carried, &a, "/w/p").unwrap();
    retire(AgentProvider::Claude, &there.transcript, &root.path().join("trash-b")).unwrap();
    assert_eq!(back.transcript, transcript);
    assert_eq!(std::fs::read_to_string(&transcript).unwrap(), "l1\nl2\n");
    assert!(!there.transcript.exists());
}
