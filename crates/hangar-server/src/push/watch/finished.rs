//! Fim de trabalho dos provedores de terminal, com a série consumida antes da política de envio.
use futures_util::future::BoxFuture;
use hangar_api::session::SessionRow;
use serde_json::Value;
use super::terminal_notices::Sources;
pub(super) use crate::owner_ask::Hold;

pub(super) trait FinishSources: Sources {
    fn marker(&self, sid: &str) -> Option<(String, f64)>;
    fn same_series(&self, sid: &str, started: f64) -> bool;
    fn consume(&self, sid: &str, started: f64) -> bool;
    fn row<'a>(&'a self, sid: &'a str) -> BoxFuture<'a, Result<Option<SessionRow>, String>>;
    fn kimi_working(&self, row: &SessionRow) -> bool;
    fn settings(&self) -> Result<(Value, Value), String>;
    fn notify_finished(&self, name: &str, started: f64);
    fn failure(&self, sid: &str, code: &str);
    fn coordination_beta(&self) -> bool { false }
    fn mark_coord_suppressed(&self, _sid: &str, _started: f64) {}
    fn take_coord_suppressed(&self, _sid: &str) -> bool { false }
    /// O pedido aberto ao dono e a conferência da parada (`owner_ask`). `choice`: terminou em opções com letras.
    fn settle_ask<'a>(&'a self, _row: &'a SessionRow) -> BoxFuture<'a, bool> { Box::pin(async { false }) }
    fn holds_finish<'a>(&'a self, _row: &'a SessionRow, _started: f64, _choice: bool) -> BoxFuture<'a, Hold> { Box::pin(async { Hold::No }) }
    fn schedule_check<'a>(&'a self, _row: &'a SessionRow, _reply: String, _notice: bool) -> BoxFuture<'a, bool> { Box::pin(async { false }) }
    fn settle_check<'a>(&'a self, _row: &'a SessionRow) -> BoxFuture<'a, bool> { Box::pin(async { false }) }
    fn take_carried<'a>(&'a self, _row: &'a SessionRow) -> BoxFuture<'a, bool> { Box::pin(async { false }) }
}

pub(super) fn permitted(enabled: &Value, threshold: &Value, elapsed: f64) -> Result<bool, &'static str> {
    if !crate::orchestration::truthy(enabled) { return Ok(false); }
    let minimum = match threshold {
        Value::Bool(value) => f64::from(u8::from(*value)),
        Value::Number(value) => value.as_f64().unwrap_or_else(|| if value.to_string().starts_with('-') {f64::NEG_INFINITY} else {f64::INFINITY}),
        Value::String(_) if crate::orchestration::codec::contains_nonfinite(threshold) => {
            match crate::orchestration::codec::dumps(threshold, false).as_str() {
                "NaN" => f64::NAN,
                "Infinity" => f64::INFINITY,
                "-Infinity" => f64::NEG_INFINITY,
                _ => return Err("push_finish_threshold_invalid"),
            }
        }
        _ => return Err("push_finish_threshold_invalid"),
    };
    Ok(!(elapsed < minimum))
}

pub(super) async fn confirm_and_finish(source: &dyn FinishSources, sid: &str, started: f64, mut idle_ts: f64) {
    let initial = match source.row(sid).await {
        Ok(row) => row,
        Err(code) => { source.failure(sid, &code); return; }
    };
    if initial.is_some_and(|row| row.provider == "kimi") {
        let mut waited = false;
        // O Stop pode repetir idle sem transição; só o wire confirma o fim real do Kimi.
        loop {
            if !source.same_series(sid, started) { return; }
            let Some((state, timestamp)) = source.marker(sid) else { return; };
            if state != "idle" { return; }
            let row = match source.row(sid).await {
                Ok(row) => row,
                Err(code) => { source.failure(sid, &code); return; }
            };
            if row.as_ref().is_some_and(|row| source.kimi_working(row)) {
                source.sleep(std::time::Duration::from_secs(5)).await;
                waited = true;
                continue;
            }
            if waited { idle_ts = timestamp; }
            break;
        }
    }
    finished(source, sid, started, idle_ts).await;
}

pub(super) async fn finished(source: &dyn FinishSources, sid: &str, started: f64, idle_ts: f64) {
    source.sleep(super::FINISH_SETTLE).await;
    settled(source, sid, started, idle_ts).await;
}

pub(super) async fn settled(source: &dyn FinishSources, sid: &str, started: f64, idle_ts: f64) {
    let Some((state, timestamp)) = source.marker(sid) else { return; };
    if state != "idle" || timestamp != idle_ts || !source.same_series(sid, started) { return; }
    let mut row = match source.row(sid).await {
        Ok(row) => row,
        Err(code) => { source.failure(sid, &code); return; }
    };
    // Suprime `[coord-interno]` e `[coord-update]` ANTES de consumir a série (evita matar o push final).
    if source.coordination_beta()
        && let Some(row) = row.as_ref().filter(|r| r.last_reply.as_deref().is_some_and(hangar_delegation::coord_marker::is_coord_only_reply))
    {
        // A resposta à conferência encerra a parada que ela segurava: a próxima volta a ter tempo mínimo.
        if source.settle_check(row).await {
            // De volta ao trabalho durante a gravação, a série é da parada seguinte.
            if source.marker(sid).is_some_and(|(state, timestamp)| state == "idle" && timestamp == idle_ts) { source.consume(sid, started); }
            return;
        }
        source.mark_coord_suppressed(sid, started);
        return;
    }
    // Respondido no terminal, o pedido sai da linha, e as letras da resposta nova voltam a contar.
    if let Some(answered) = &row && source.settle_ask(answered).await {
        row = match source.row(sid).await {
            Ok(row) => row,
            Err(code) => { source.failure(sid, &code); return; }
        };
    }
    let choice = row.as_ref().is_some_and(crate::list::reply::awaits_letters);
    let hold = match &row { Some(row) => source.holds_finish(row, started, choice).await, None => Hold::No };
    // A leitura da parada pode levar segundos: se a sessão voltou a trabalhar, a série segue para a parada seguinte.
    if source.marker(sid).is_none_or(|(state, timestamp)| state != "idle" || timestamp != idle_ts) || !source.consume(sid, started) { return; }
    let carried = match &row { Some(row) => source.take_carried(row).await, None => false };
    let bypass_min = source.take_coord_suppressed(sid) || carried;
    // Resposta que termina em opções com letras espera o dono: vai como "aguardando", sem o tempo mínimo do "terminou".
    if hold == Hold::Silent { return; }
    if let Some(row) = row.as_ref().filter(|_| choice) {
        source.awaiting(&row.name, super::summary(row.last_reply.as_deref()));
        return;
    }
    let allowed = source.settings().and_then(|(enabled, minimum)| {
        let result = match permitted(&enabled, &minimum, timestamp - started) {
            Ok(true) => Ok(true),
            Ok(false) if bypass_min => permitted(&enabled, &serde_json::json!(0), timestamp - started),
            other => other,
        }
        .map_err(str::to_owned);
        crate::orchestration::codec::discard(enabled);
        crate::orchestration::codec::discard(minimum);
        result
    });
    if let (Hold::Check(reply), Some(row)) = (hold, &row) && source.schedule_check(row, reply, allowed == Ok(true)).await { return; }
    match allowed {
        Ok(true) => match source.row(sid).await {
            Ok(Some(row)) => source.notify_finished(&row.name, started),
            Ok(None) => {},
            Err(code) => source.failure(sid, &code),
        },
        Ok(false) => {},
        Err(code) => source.failure(sid, &code),
    }
}

impl FinishSources for super::Watch {
    fn marker(&self, sid: &str) -> Option<(String, f64)> { self.state_of(sid).map(|marker| (marker.state, marker.ts)) }
    fn same_series(&self, sid: &str, started: f64) -> bool { self.memory.lock().unwrap_or_else(|e| e.into_inner()).started.get(sid) == Some(&started) }
    fn consume(&self, sid: &str, started: f64) -> bool {
        {
            let mut memory = self.memory.lock().unwrap_or_else(|e| e.into_inner());
            if memory.started.get(sid) != Some(&started) { return false; }
            memory.started.remove(sid);
        }
        self.persist();
        true
    }
    fn row<'a>(&'a self, sid: &'a str) -> BoxFuture<'a, Result<Option<SessionRow>, String>> {
        Box::pin(async move {
            let produced = self.st.list.refresh().await.map_err(|_| "push_list_unavailable".to_owned())?;
            Ok(produced.rows.iter().find(|row| row.jsonl.as_deref().is_some_and(|path| crate::locate::session_key(path) == sid)).cloned())
        })
    }
    fn kimi_working(&self, row: &SessionRow) -> bool {
        let dirs = self.st.list.state_dirs_blocking().map(|(dirs, _)| dirs.to_vec()).unwrap_or_default();
        crate::provider_models::kimi_working(&dirs, row.jsonl.as_deref())
    }
    fn settings(&self) -> Result<(Value, Value), String> {
        Ok((self.config.get("notify_finished"), self.config.get("finish_min_seconds")))
    }
    fn notify_finished(&self, name: &str, started: f64) {
        if self.st.scheduled_tasks.is_silencing_finished(name) || super::take_suppressed_finished(name, started) {
            return;
        }
        self.sender.notify(name, super::Notice::Finished(None));
    }
    fn failure(&self, sid: &str, code: &str) {
        let (code, reason) = if code == "push_list_unavailable" {
            ("push_list_unavailable", "lista indisponível impediu o aviso de trabalho concluído")
        } else { ("push_finish_config_invalid", "configuração inválida impediu o aviso de trabalho concluído") };
        self.st.diag.report("rust.push_finish_failed", sid, code, reason);
    }
    fn coordination_beta(&self) -> bool {
        crate::coordination_beta::enabled(&self.st)
    }
    fn mark_coord_suppressed(&self, sid: &str, started: f64) {
        let marked = {
            let mut memory = self.memory.lock().unwrap_or_else(|e| e.into_inner());
            if memory.started.get(sid) != Some(&started) {
                return;
            }
            memory.coord_suppressed.insert(sid.to_owned());
            true
        };
        if marked {
            self.persist();
        }
    }
    fn settle_ask<'a>(&'a self, row: &'a SessionRow) -> BoxFuture<'a, bool> { Box::pin(crate::owner_ask::settle_ask(&self.st, row)) }
    fn holds_finish<'a>(&'a self, row: &'a SessionRow, started: f64, choice: bool) -> BoxFuture<'a, Hold> {
        // Quem já disse que terminou não é perguntado de novo.
        let choice = choice || super::finish_suppressed(&row.name, started);
        Box::pin(crate::owner_ask::holds_finish(&self.st, row, choice))
    }
    fn schedule_check<'a>(&'a self, row: &'a SessionRow, reply: String, notice: bool) -> BoxFuture<'a, bool> {
        Box::pin(crate::owner_ask::schedule_check(&self.st, row, reply, notice))
    }
    fn settle_check<'a>(&'a self, row: &'a SessionRow) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            let settled = crate::owner_ask::settle_check(&self.st, row).await;
            // A marca do `done` valia para esta parada: a tarefa seguinte tem o "Terminou" dela.
            if settled { super::take_suppressed_finished(&row.name, f64::MAX); }
            settled
        })
    }
    fn take_carried<'a>(&'a self, row: &'a SessionRow) -> BoxFuture<'a, bool> { Box::pin(crate::owner_ask::take_carried(&self.st, row)) }
    fn take_coord_suppressed(&self, sid: &str) -> bool {
        let had = self.memory.lock().unwrap_or_else(|e| e.into_inner()).coord_suppressed.remove(sid);
        if had { self.persist(); }
        had
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use serde_json::json;
    struct Fake { provider: String, extra: Value, scenario: String, reads:Mutex<usize>, failed_read:usize, failures:Mutex<Vec<String>>, rechecks:usize, advance_marker:bool, series: Mutex<std::collections::BTreeMap<String,f64>>, sleeps: Mutex<Vec<f64>>, notices: Mutex<Vec<Value>> }
    impl Sources for Fake {
        fn question(&self, _: &SessionRow) -> Option<String> { None }
        fn pane<'a>(&'a self, _: &'a SessionRow) -> BoxFuture<'a,Result<crate::terminal_state::PaneAnalysis,&'static str>> { Box::pin(async { unreachable!() }) }
        fn sleep(&self, duration: std::time::Duration) -> BoxFuture<'_,()> { Box::pin(async move { self.sleeps.lock().unwrap().push(duration.as_secs_f64()); }) }
        fn awaiting(&self, name: &str, body: Option<String>) { self.notices.lock().unwrap().push(json!({"awaiting": name, "body": body})); }
    }
    impl FinishSources for Fake {
        fn marker(&self, _: &str) -> Option<(String,f64)> { Some((if self.scenario=="working" {"working"} else {"idle"}.into(), if self.scenario=="short" {1010.0} else if self.scenario=="new_idle" {1101.0} else {1100.0 + if self.advance_marker {self.sleeps.lock().unwrap().iter().filter(|duration|**duration==5.0).count() as f64} else {0.0}})) }
        fn same_series(&self, sid: &str, started:f64) -> bool {self.series.lock().unwrap().get(sid)==Some(&started)}
        fn consume(&self,sid:&str,started:f64)->bool {let mut series=self.series.lock().unwrap();if series.get(sid)!=Some(&started){return false;}series.remove(sid);true}
        fn row<'a>(&'a self,_:&'a str)->BoxFuture<'a,Result<Option<SessionRow>,String>> {Box::pin(async move {
            let read={let mut reads=self.reads.lock().unwrap();*reads+=1;*reads};
            if read==self.failed_read {return Err("push_list_unavailable".into());}
            if self.scenario=="new_series_during_list" {self.series.lock().unwrap().insert("sid".into(),999.0);}
            if self.scenario=="gone_before_send"&&read>1 || self.scenario=="appeared_before_send"&&read==1 {return Ok(None);}
            let mut row = json!({"name":"session","provider":self.provider,"jsonl":"fixture.jsonl"});
            if let (Some(row), Some(extra)) = (row.as_object_mut(), self.extra.as_object()) { row.extend(extra.clone()); }
            Ok(Some(serde_json::from_value(row).unwrap()))
        })}
        fn kimi_working(&self,_:&SessionRow)->bool {self.sleeps.lock().unwrap().iter().filter(|duration|**duration==5.0).count()<self.rechecks}
        fn settings(&self)->Result<(Value,Value),String> {Ok((json!(self.scenario!="disabled"),json!(45)))}
        fn notify_finished(&self,name:&str,_started:f64){self.notices.lock().unwrap().push(json!([name]));}
        fn failure(&self,_:&str,code:&str){self.failures.lock().unwrap().push(code.into());}
    }
    #[tokio::test]
    async fn guest_push_watch_finished_discovers_terminal_after_settle() {
        for provider in ["pi", "omp", "kimi", "antigravity"] {
            let home = tempfile::tempdir().unwrap();
            let mut state = crate::routes::AppState::new(crate::config::Config {
                listen: "127.0.0.1:0".parse().unwrap(),
                internal_secret: "fixture-secret".into(), auth_token: "fixture-owner".into(),
                log_path: None, trusted: crate::auth::TrustedHosts::parse("127.0.0.1"),
            });
            state.accounts.env = crate::accounts::environment::AccountEnvironment::from_map([
                ("HOME".into(), home.path().to_string_lossy().into_owned()),
                ("USERPROFILE".into(), home.path().to_string_lossy().into_owned()),
            ].into());
            let state = std::sync::Arc::new(state);
            let source = std::sync::Arc::new(Fake {provider:provider.into(),extra:json!({}),scenario:"appeared_before_send".into(),reads:Mutex::default(),failed_read:0,failures:Mutex::default(),rechecks:0,advance_marker:false,series:Mutex::new([("sid".into(),1000.0)].into()),sleeps:Mutex::default(),notices:Mutex::default()});
            let watch = std::sync::Arc::new(super::super::Watch {
                finish_source: Some(source.clone()), sender: super::super::Sender::new(state.clone(), Default::default()),
                config: crate::config_sync::runtime::RuntimeConfig::from_state(&state).unwrap(),
                frozen: super::super::settings::Frozen::load(&state.settings_snapshot().unwrap()).unwrap(),
                st: state, hooks: Mutex::default(),
                memory: Mutex::new(super::super::Memory {started:[("sid".into(),1000.0)].into(),..Default::default()}),
                memory_path: home.path().join("push.json"), saved: Mutex::default(),
            });
            watch.finished("sid".into(),1000.0,1100.0).await;
            assert_eq!(*source.notices.lock().unwrap(), vec![serde_json::json!(["session"])], "GUE-082 {provider}");
            assert!(source.series.lock().unwrap().is_empty());
            assert_eq!(*source.sleeps.lock().unwrap(), vec![20.0]);
        }
    }

    fn fake(provider: &str, extra: Value, scenario: &str) -> std::sync::Arc<Fake> {
        std::sync::Arc::new(Fake {provider:provider.into(),extra,scenario:scenario.into(),reads:Mutex::default(),failed_read:0,failures:Mutex::default(),rechecks:0,advance_marker:false,series:Mutex::new([("sid".into(),1000.0)].into()),sleeps:Mutex::default(),notices:Mutex::default()})
    }

    fn watch_with(source: std::sync::Arc<Fake>, home: &std::path::Path) -> std::sync::Arc<super::super::Watch> {
        let mut state = crate::routes::AppState::new(crate::config::Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            internal_secret: "fixture-secret".into(), auth_token: "fixture-owner".into(),
            log_path: None, trusted: crate::auth::TrustedHosts::parse("127.0.0.1"),
        });
        state.accounts.env = crate::accounts::environment::AccountEnvironment::from_map([
            ("HOME".into(), home.to_string_lossy().into_owned()),
            ("USERPROFILE".into(), home.to_string_lossy().into_owned()),
        ].into());
        let state = std::sync::Arc::new(state);
        std::sync::Arc::new(super::super::Watch {
            finish_source: Some(source), sender: super::super::Sender::new(state.clone(), Default::default()),
            config: crate::config_sync::runtime::RuntimeConfig::from_state(&state).unwrap(),
            frozen: super::super::settings::Frozen::load(&state.settings_snapshot().unwrap()).unwrap(),
            st: state, hooks: Mutex::default(),
            memory: Mutex::new(super::super::Memory {started:[("sid".into(),1000.0)].into(),..Default::default()}),
            memory_path: home.join("push.json"), saved: Mutex::default(),
        })
    }

    /// Pi, omp, Kimi e Antigravity: a linha que a lista marcou vira "aguardando", também abaixo do tempo mínimo do "terminou".
    #[tokio::test]
    async fn a_row_awaiting_a_lettered_reply_sends_awaiting_instead_of_finished() {
        for provider in ["pi", "omp", "kimi", "antigravity"] {
            let waiting = fake(provider, json!({"awaiting_reply": true, "last_reply": "Como sigo? A) Corrigir B) Abrir tarefa"}), "short");
            finished(&*waiting, "sid", 1000.0, 1010.0).await;
            assert_eq!(*waiting.notices.lock().unwrap(), vec![json!({"awaiting": "session", "body": "Como sigo? A) Corrigir B) Abrir tarefa"})], "{provider}");
            assert!(waiting.series.lock().unwrap().is_empty(), "a série acaba como no terminou: {provider}");
            let plain = fake(provider, json!({}), "short");
            finished(&*plain, "sid", 1000.0, 1010.0).await;
            assert!(plain.notices.lock().unwrap().is_empty(), "sem a marca, a série curta continua sem aviso: {provider}");
        }
    }

    /// A conferência leva se o "Terminou" sairia; a sessão que voltou a trabalhar durante a leitura mantém a série.
    #[tokio::test]
    async fn a_held_finish_carries_the_owner_preferences() {
        struct Held { fake: std::sync::Arc<Fake>, resumed: bool, stored: bool, checks: Mutex<Vec<bool>>, read: Mutex<bool> }
        impl Sources for Held {
            fn question(&self, row: &SessionRow) -> Option<String> { self.fake.question(row) }
            fn pane<'a>(&'a self, row: &'a SessionRow) -> BoxFuture<'a,Result<crate::terminal_state::PaneAnalysis,&'static str>> { self.fake.pane(row) }
            fn sleep(&self, duration: std::time::Duration) -> BoxFuture<'_,()> { self.fake.sleep(duration) }
            fn awaiting(&self, name: &str, body: Option<String>) { self.fake.awaiting(name, body); }
        }
        impl FinishSources for Held {
            fn marker(&self, sid: &str) -> Option<(String, f64)> {
                if self.resumed && *self.read.lock().unwrap() { return Some(("working".into(), 1200.0)); }
                self.fake.marker(sid)
            }
            fn same_series(&self, sid: &str, started: f64) -> bool { self.fake.same_series(sid, started) }
            fn consume(&self, sid: &str, started: f64) -> bool { self.fake.consume(sid, started) }
            fn row<'a>(&'a self, sid: &'a str) -> BoxFuture<'a, Result<Option<SessionRow>, String>> { self.fake.row(sid) }
            fn kimi_working(&self, row: &SessionRow) -> bool { self.fake.kimi_working(row) }
            fn settings(&self) -> Result<(Value, Value), String> { self.fake.settings() }
            fn notify_finished(&self, name: &str, started: f64) { self.fake.notify_finished(name, started); }
            fn failure(&self, sid: &str, code: &str) { self.fake.failure(sid, code); }
            fn holds_finish<'a>(&'a self, _: &'a SessionRow, _: f64, _: bool) -> BoxFuture<'a, Hold> {
                Box::pin(async { *self.read.lock().unwrap() = true; Hold::Check("Posso abrir o PR?".into()) })
            }
            fn schedule_check<'a>(&'a self, _: &'a SessionRow, _: String, notice: bool) -> BoxFuture<'a, bool> {
                Box::pin(async move { self.checks.lock().unwrap().push(notice); self.stored })
            }
        }
        // (cenário, voltou a trabalhar, gravou, conferências, "Terminou" na hora, série segue)
        for (scenario, resumed, stored, checks, notices, open) in [("idle", false, true, vec![true], 0, false), ("disabled", false, true, vec![false], 0, false),
            ("idle", false, false, vec![true], 1, false), ("idle", true, true, vec![], 0, true)] {
            let source = Held { fake: fake("pi", json!({}), scenario), resumed, stored, checks: Mutex::default(), read: Mutex::default() };
            settled(&source, "sid", 1000.0, 1100.0).await;
            assert_eq!(*source.checks.lock().unwrap(), checks, "{scenario}");
            assert_eq!(source.fake.notices.lock().unwrap().len(), notices, "{scenario}");
            assert_eq!(!source.fake.series.lock().unwrap().is_empty(), open, "{scenario}");
        }
    }

    /// Claude: decide a resposta crua do transcript; pedido do dono depois dela ou filha ligada voltam ao "terminou".
    #[tokio::test]
    async fn a_claude_turn_ending_in_letters_sends_awaiting() {
        let reply = "Como sigo?\n\n- **A) Corrigir agora**\n- **B) Abrir tarefa**\n";
        let assistant = json!({"type": "assistant", "timestamp": "2027-01-15T08:00:05.000Z",
            "message": {"role": "assistant", "content": [{"type": "text", "text": reply}]}}).to_string() + "\n";
        let user = json!({"type": "user", "timestamp": "2027-01-15T08:01:00.000Z", "message": {"role": "user", "content": "1A"}}).to_string() + "\n";
        for (lines, extra, awaiting) in [(assistant.clone(), json!({}), true), (assistant.clone() + &user, json!({}), false),
            (assistant.clone(), json!({"linked_by": "pai"}), false)] {
            let home = tempfile::tempdir().unwrap();
            let jsonl = home.path().join("t.jsonl");
            std::fs::write(&jsonl, lines).unwrap();
            let mut extra = extra;
            extra["jsonl"] = json!(jsonl);
            let source = fake("claude", extra, "idle");
            watch_with(source.clone(), home.path()).finished("sid".into(), 1000.0, 1100.0).await;
            let sent = source.notices.lock().unwrap().clone();
            assert_eq!(sent.iter().any(|notice| notice["awaiting"] == "session"), awaiting, "{sent:?}");
        }
    }

    #[tokio::test]
    async fn coord_internal_suppresses_without_consuming_series_and_bypasses_min_on_final() {
        struct CoordFake {
            beta: bool,
            reply: Mutex<Option<String>>,
            series: Mutex<std::collections::BTreeMap<String, f64>>,
            suppressed: Mutex<std::collections::BTreeSet<String>>,
            notices: Mutex<Vec<String>>,
            idle_ts: Mutex<f64>,
        }
        impl Sources for CoordFake {
            fn question(&self, _: &SessionRow) -> Option<String> { None }
            fn pane<'a>(&'a self, _: &'a SessionRow) -> BoxFuture<'a, Result<crate::terminal_state::PaneAnalysis, &'static str>> { Box::pin(async { unreachable!() }) }
            fn sleep(&self, _: std::time::Duration) -> BoxFuture<'_, ()> { Box::pin(async {}) }
            fn awaiting(&self, _: &str, _: Option<String>) {}
        }
        impl FinishSources for CoordFake {
            fn marker(&self, _: &str) -> Option<(String, f64)> { Some(("idle".into(), *self.idle_ts.lock().unwrap())) }
            fn same_series(&self, sid: &str, started: f64) -> bool { self.series.lock().unwrap().get(sid) == Some(&started) }
            fn consume(&self, sid: &str, started: f64) -> bool {
                let mut s = self.series.lock().unwrap();
                if s.get(sid) != Some(&started) { return false; }
                s.remove(sid);
                true
            }
            fn row<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<Option<SessionRow>, String>> {
                let last = self.reply.lock().unwrap().clone();
                Box::pin(async move {
                    Ok(Some(serde_json::from_value(json!({
                        "name": "coord", "provider": "antigravity", "jsonl": "f.jsonl", "last_reply": last
                    })).unwrap()))
                })
            }
            fn kimi_working(&self, _: &SessionRow) -> bool { false }
            fn settings(&self) -> Result<(Value, Value), String> { Ok((json!(true), json!(45))) }
            fn notify_finished(&self, name: &str, _: f64) { self.notices.lock().unwrap().push(name.to_owned()); }
            fn failure(&self, _: &str, _: &str) {}
            fn coordination_beta(&self) -> bool { self.beta }
            fn mark_coord_suppressed(&self, sid: &str, started: f64) {
                if self.series.lock().unwrap().get(sid) == Some(&started) {
                    self.suppressed.lock().unwrap().insert(sid.to_owned());
                }
            }
            fn take_coord_suppressed(&self, sid: &str) -> bool { self.suppressed.lock().unwrap().remove(sid) }
        }

        let fake = CoordFake {
            beta: true,
            reply: Mutex::new(Some("[coord-interno] aguardando filhas".into())),
            series: Mutex::new([("sid".to_owned(), 1000.0)].into()),
            suppressed: Default::default(),
            notices: Default::default(),
            idle_ts: Mutex::new(1060.0),
        };
        settled(&fake, "sid", 1000.0, 1060.0).await;
        assert!(fake.notices.lock().unwrap().is_empty(), "não dispara push em [coord-interno]");
        assert_eq!(fake.series.lock().unwrap().get("sid"), Some(&1000.0), "não consome a série");
        assert!(fake.suppressed.lock().unwrap().contains("sid"), "marca supressão para liberar o tempo mínimo");

        // Série nova e curta, abaixo do tempo mínimo, depois do `SERIES_GAP`, com a resposta final real.
        fake.series.lock().unwrap().insert("sid".into(), 4000.0);
        *fake.idle_ts.lock().unwrap() = 4010.0;
        *fake.reply.lock().unwrap() = Some("Entrega final verificada.".into());
        settled(&fake, "sid", 4000.0, 4010.0).await;
        assert_eq!(*fake.notices.lock().unwrap(), vec!["coord".to_owned()], "push final sai mesmo em série curta");
        assert!(!fake.suppressed.lock().unwrap().contains("sid"), "marca limpa após envio final");
    }

    proptest::proptest! {
        #[test]
        fn guest_push_disabled_never_sends_for_external_threshold(raw in ".{0,2048}", elapsed in proptest::prelude::any::<f64>()) {
            let threshold = crate::orchestration::codec::loads(&raw).unwrap_or(Value::String(raw));
            proptest::prop_assert_eq!(permitted(&Value::Bool(false), &threshold, elapsed), Ok(false));
            crate::orchestration::codec::discard(threshold);
        }
    }

}
