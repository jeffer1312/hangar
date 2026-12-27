//! Um `Monitor` por sessão, pelo hub do chat.
use std::sync::atomic::Ordering;

#[tokio::test]
async fn one_monitor_per_session() {
    use crate::side::{Binding, Hubs, SideCtx, fake_monitors, IDLE_PANE};
    use crate::transcript::Provider;
    let dir = tempfile::tempdir().unwrap();
    let (spawn, count) = fake_monitors(IDLE_PANE);
    let ctx = SideCtx {
        watchers: Default::default(), hubs: Hubs::default(), locate: std::sync::Arc::new(crate::locate::Unavailable), monitors: Some(spawn), mods: Default::default(), runtime: Default::default(), queue_dir: None, problem_hold: std::time::Duration::ZERO, shown_problems: Default::default(),
        hub_idle_ttl: std::time::Duration::ZERO, diag: crate::diag::DiagClient::new() };
    let binding = |p| Binding { provider: p, jsonl: dir.path().join("a.jsonl"), key: "a".into(), headless: false, life: None };
    // Dono no celular, dono no desktop e o canal do convidado: um hub, um Monitor.
    let leases: Vec<_> = (0..3).map(|_| ctx.hubs.acquire("s", binding(Provider::Claude), &ctx)).collect();
    assert_eq!(count.load(Ordering::SeqCst), 1);
    let first = leases[0].hub.clone();
    drop(leases);
    assert!(first.monitor.lock().unwrap().is_none(),"o último assinante saiu: o Monitor para com o hub");
    let again = ctx.hubs.acquire("s", binding(Provider::Claude), &ctx);
    assert_eq!(count.load(Ordering::SeqCst), 2, "volta com o próximo assinante");
    // Codex com terminal não tem dono do estado no Rust.
    let _codex = ctx.hubs.acquire("c", binding(Provider::Codex), &ctx);
    assert_eq!(count.load(Ordering::SeqCst), 2);
    // Claude e Codex sem terminal ganham um feed, e só um com vários assinantes.
    let _headless = ctx.hubs.acquire("h", binding(Provider::ClaudeHeadless), &ctx);
    assert_eq!(count.load(Ordering::SeqCst), 3);
    let feeds: Vec<_> = (0..2).map(|_| ctx.hubs.acquire("x", Binding { headless: true, ..binding(Provider::Codex) }, &ctx)).collect();
    assert_eq!(count.load(Ordering::SeqCst), 4);
    drop(feeds);
    drop(again);
}
