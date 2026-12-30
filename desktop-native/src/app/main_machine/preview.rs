//! Máquinas de amostra: as telas de `HANGAR_NATIVE_PREVIEW=main-machine-<estado>` e os testes. Nada aqui fala com servidor.
use super::*;

const CHOICE: &str = r#"{"main": "notebook", "stamp": 1, "origin": "notebook"}"#;
/// Identificador e nome de cada uma, na ordem da lista; a última está desligada.
const MACHINES: [(&str, &str); 4] = [("notebook", "Notebook"), ("pc", "PC de casa"), ("vps", "VPS"), ("office", "Escritório")];

pub(super) fn servers() -> Vec<ServerEntry> {
    MACHINES.map(|(id, name)| ServerEntry {
        id: id.into(), label: name.into(), address: format!("http://192.0.2.1/{id}"), token: "sample".into(),
        lan: Some(api::route::Lan { url: String::new(), id: id.into() }), ..Default::default()
    }).to_vec()
}

fn read(id: &str, chosen: bool, extra: Value) -> (String, rules::Read) {
    let done = json!({"settings": "done", "keys": "done", "rules": "done"});
    let mut view = json!({"machine": id, "main_known": true, "steps": done});
    if chosen { view["choice"] = serde_json::from_str(CHOICE).expect("amostra"); }
    if let Value::Object(extra) = extra { for (key, value) in extra { view[key.as_str()] = value; } }
    (id.to_owned(), rules::Read::Ok(Box::new(serde_json::from_value(view).expect("amostra"))))
}

/// As três ligadas, com o que cada uma tem de diferente, e a quarta desligada.
fn reads(chosen: bool, pc: Value, vps: Value) -> Reads { fleet(chosen, json!({}), pc, vps) }

pub(super) fn fleet(chosen: bool, main: Value, pc: Value, vps: Value) -> Reads {
    Reads::from([read("notebook", chosen, main), read("pc", chosen, pc), read("vps", chosen, vps), ("office".to_owned(), rules::Read::Offline)])
}

pub(super) fn unchosen() -> Reads { reads(false, json!({}), json!({})) }

pub(super) fn sent(steps: [&str; 3]) -> Reads {
    let steps = json!({"steps": {"settings": steps[0], "keys": steps[1], "rules": steps[2]}});
    reads(true, steps.clone(), steps)
}

/// O PC falhou nas regras, e o VPS não tem ligação com a principal.
pub(super) fn troubled() -> Reads {
    reads(true, json!({"steps": {"settings": "done", "keys": "done", "rules": "failed"}, "failures": [{"entry": "claude_instructions/CLAUDE.md", "code": "config_sync_io"}]}),
        json!({"main_known": false, "error": "main_machine_not_linked", "steps": {}}))
}

// ---- O que decidir ----

pub(super) const BATCH: &str = "a1b2c3d4";
pub(super) const FALAR: &str = "claude_skills/skills/falar";
const BATCH_AT: i64 = 1_766_836_800_000;
const SKILLS: [(&str, &str); 6] = [("brand", "Voz e identidade de marca"), ("coolify", "Gerencia o Coolify"), ("falar", "Lê texto em voz alta"),
    ("humanizer", "Tira cara de IA do texto"), ("slides", "Cria apresentações"), ("video-analyzer", "Transcreve vídeos")];

fn plugins() -> impl Iterator<Item = String> { (1..=22).map(|index| format!("claude_plugins/plugin:plugin-{index:02}")) }

fn only_here(entry: &str, about: Option<&str>) -> Value { json!({"entry": entry, "kind": "only_here", "can_delete": true, "version": "aaaaaaaaaaaa", "about": about}) }

/// O que a principal não tem, como no mock: 37 skills, 22 plugins e 31 hooks. Uma parte delas também está no VPS.
pub(super) fn pending(can_undo: bool) -> Reads {
    let skills = SKILLS.iter().map(|(name, about)| only_here(&format!("claude_skills/skills/{name}"), Some(*about)))
        .chain((7..=37).map(|index| only_here(&format!("claude_skills/skills/skill-{index:02}"), None)));
    let hooks = (1..=31).map(|index| only_here(&format!("claude_hooks/hooks/hook-{index:02}.sh"), None));
    let vps: Vec<Value> = skills.clone().skip(10).chain(hooks.clone().take(5)).collect();
    let pc: Vec<Value> = skills.chain(plugins().map(|entry| only_here(&entry, None))).chain(hooks).collect();
    fleet(true, json!({"can_undo": true}), json!({"can_undo": true, "differences": pc}), json!({"can_undo": can_undo, "differences": vps}))
}

/// O que o PC mandou numa confirmação como a do mock: trazer a skill `falar` e apagar os plugins. Os `done` primeiros
/// terminaram, os `failed` seguintes não foram, e o resto anda.
pub(super) fn decided(done: usize, failed: usize, batch: Option<&str>) -> Reads {
    let sent: Vec<String> = std::iter::once(FALAR.to_owned()).chain(plugins()).collect();
    let syncs: Vec<Value> = sent.iter().enumerate().map(|(index, entry)| {
        let state = if index < done { "done" } else if index < done + failed { "failed" } else { "sending" };
        json!({"id": index.to_string(), "entry": entry, "state": state, "code": "config_sync_io"})
    }).collect();
    let left: Vec<Value> = sent.iter().skip(done).map(|entry| only_here(entry, None)).collect();
    // `unfinished`: em parte, mas pedir de novo ainda resolve.
    let (batch, kept) = match batch {
        Some("partial") => (batch, json!([{"entry": FALAR, "code": "config_sync_item_changed"}])),
        Some("unfinished") => (Some("partial"), json!([{"entry": FALAR, "code": "config_sync_io"}])),
        other => (other, json!([])),
    };
    let batches = |failures: Value| batch.map_or(json!([]), |state| json!([{"id": BATCH, "at": BATCH_AT, "state": state, "failures": failures}]));
    fleet(true, json!({"can_undo": true, "batches": batches(json!([]))}), json!({"can_undo": true, "differences": left, "syncs": syncs, "batches": batches(kept)}),
        json!({"can_undo": true}))
}

/// O PC reiniciou e ainda não comparou: não lista nada.
#[cfg(test)]
pub(super) fn pc_restarted(mut reads: Reads) -> Reads {
    reads.extend([read("pc", true, json!({"can_undo": true, "compared": false}))]);
    reads
}

/// A desligada ligou, com uma skill que ninguém tinha visto.
#[cfg(test)]
pub(super) fn office_on(mut reads: Reads) -> Reads {
    reads.extend([read("office", true, json!({"can_undo": true, "differences": [only_here("claude_skills/skills/nova", None)]}))]);
    reads
}

/// Na página: o que decidir de cada cartão, um conflito e a última mudança.
#[cfg(debug_assertions)]
fn many() -> Reads {
    let pc = json!({"can_undo": true, "differences": [
        only_here("claude_skills/skills/hooked-ux", None), only_here("claude_skills/skills/impeccable", None),
        {"entry": "claude_plugins/plugin:caveman", "kind": "changed", "version": "aaaaaaaaaaaa"}],
        "conflicts": [{"entry": "claude_instructions/CLAUDE.md", "at": 1, "backup": "~/.hangar/backups/config-sync/1"}]});
    let last = json!([{"id": BATCH, "at": BATCH_AT, "state": "applied"}]);
    fleet(true, json!({"can_undo": true, "batches": last}), pc, json!({"can_undo": true, "differences": [{"entry": "claude_mcp/linear", "kind": "only_main"}]}))
}

/// A tela de decidir no ponto que `state` pede.
pub(super) fn decider(state: &str, window: &mut Window, cx: &mut App) -> Entity<decide::Decider> {
    let view = cx.new(|cx| decide::Decider::new(WeakEntity::new_invalid(), window, cx));
    view.update(cx, |decider, cx| { decider.enter(false, cx); decider.pose(state, cx); });
    view
}

const FRAME: f32 = 1. / 60.;

fn opened(window: &mut Window, cx: &mut App) -> Entity<Chooser> {
    let icons = vec![IconName::Laptop, IconName::Monitor, IconName::Server, IconName::Monitor];
    let rows = rules::gate(&servers(), &unchosen(), None).machines;
    cx.new(|cx| Chooser::new(WeakEntity::new_invalid(), rows, icons, window, cx))
}

/// A tela andando sozinha nos tempos do vídeo do mock.
#[cfg(debug_assertions)]
fn live(window: &mut Window, cx: &mut App) -> Entity<Chooser> {
    fn arrive(chooser: &mut Chooser, steps: [&str; 3], cx: &mut Context<Chooser>) {
        chooser.progress = Some(rules::progress(&servers(), &sent(steps), None, &[]));
        cx.notify();
    }
    type Move = fn(&mut Chooser, &mut Context<Chooser>);
    let moves: [(f32, Move); 8] = [
        (3., |chooser, cx| chooser.click_row("notebook", cx)),
        (5.2, |chooser, cx| chooser.click_row("office", cx)),
        (6.7, |chooser, cx| chooser.click_row("office", cx)),
        (8.2, |chooser, cx| chooser.link(cx)),
        (9.6, |chooser, cx| arrive(chooser, ["sending", "waiting", "waiting"], cx)),
        (10.9, |chooser, cx| arrive(chooser, ["done", "sending", "waiting"], cx)),
        (12.2, |chooser, cx| arrive(chooser, ["done", "done", "sending"], cx)),
        (13.6, |chooser, cx| arrive(chooser, ["done"; 3], cx)),
    ];
    // A galeria grava com a janela sem foco, em que nada se mexe.
    chrome::set_window_active(true);
    let view = opened(window, cx);
    view.update(cx, |_, cx| cx.spawn(async move |this, cx| {
        let mut before = 0.;
        for (at, act) in moves {
            cx.background_executor().timer(Duration::from_secs_f32(at - before)).await;
            before = at;
            if this.update(cx, act).is_err() { return; }
        }
    }).detach());
    view
}

/// O diálogo parado no ponto que o estado pede, montado pelos mesmos cliques e pelo mesmo envio da tela de verdade.
pub(super) fn posed(state: &str, window: &mut Window, cx: &mut App) -> Entity<Chooser> {
    let (servers, view) = (servers(), opened(window, cx));
    view.update(cx, |chooser, cx| {
        chooser.frozen = Some(2.);
        if state == "choose" { chooser.frozen = Some(5.); return; }
        chooser.click_row("notebook", cx);
        chooser.frozen = Some(5.);
        let (reads, until) = match state {
            "sending" => (sent(["done", "sending", "waiting"]), 8.2),
            "done" => (sent(["done"; 3]), 14.),
            "failed" => (troubled(), 14.),
            _ => return,
        };
        chooser.link(cx);
        let progress = rules::progress(&servers, &reads, None, &[]);
        let mut now = 5.;
        while now < until {
            chooser.flow.feed(&progress, Clock { now, still: false });
            now += FRAME;
        }
        (chooser.progress, chooser.frozen) = (Some(progress), Some(now));
    });
    // Com a hora parada, a troca do botão ficaria no primeiro quadro.
    view.update(cx, |chooser, cx| chooser.foot = chooser.current_foot(chooser.clock(cx)));
    view
}

#[cfg(debug_assertions)]
impl Hangar {
    /// `HANGAR_NATIVE_PREVIEW=main-machine-choose|selected|sending|done|failed|live`, a página com `page|last`, o envio para uma máquina com
    /// `send|send-comparing|send-pending|send-sending|send-failed|send-done` (`send`: nenhuma aberta) e a tela de decidir com
    /// `decide|decide-open|decide-item|decide-summary|decide-old|decide-doing|decide-finished|decide-partial|decide-undoing|decide-undone|decide-unreturned|decide-live`
    /// (build de debug).
    pub(in crate::app) fn main_machine_preview(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        (self.main_machine.sample, self.main_machine.poll) = (true, None);
        let state = name.strip_prefix("main-machine-").unwrap_or("choose");
        if state == "decide" || state.starts_with("decide-") {
            // A galeria mostra a janela sem foco, em que nada se mexe.
            chrome::set_window_active(true);
            let view = decider(state.strip_prefix("decide-").unwrap_or_default(), window, cx);
            decide::show(view.clone(), window, cx);
            if state == "decide-live" { decide::live(&view, cx); }
            return;
        }
        let sending = (state == "send" || state.starts_with("send-")).then(|| send::sample(state.strip_prefix("send-").unwrap_or("pending")));
        let (mut servers, reads) = match (state, &sending) {
            (_, Some((reads, _))) => (servers(), reads.clone()),
            ("page", None) => (servers(), many()),
            ("last", None) => (servers(), decided(23, 0, Some("applied"))),
            _ => { let view = if state == "live" { live(window, cx) } else { posed(state, window, cx) }; show_dialog(view, window, cx); return; }
        };
        // As linhas da página são das máquinas daqui: a amostra toma o id delas, na ordem.
        self.main_machine.reads = reads;
        for (entry, real) in servers.iter_mut().zip(&self.servers) {
            if let Some(read) = self.main_machine.reads.remove(&entry.id) { self.main_machine.reads.insert(real.id.clone(), read); }
            entry.id = real.id.clone();
        }
        self.main_machine.derive(&servers);
        self.open_settings(Page::Servers, window, cx);
        // A segunda da lista é a do meio do envio.
        if let Some((_, slot)) = sending.filter(|_| state != "send") && let Some(id) = self.servers.get(1).map(|entry| entry.id.clone()) {
            // A galeria mostra a janela sem foco, em que nada se mexe.
            chrome::set_window_active(true);
            self.open_saved_machine(&id, window, cx);
            self.preview_send(slot, cx);
        }
        cx.notify();
    }
}
