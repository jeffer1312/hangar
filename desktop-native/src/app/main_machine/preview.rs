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
fn reads(chosen: bool, pc: Value, vps: Value) -> Reads {
    Reads::from([read("notebook", chosen, json!({})), read("pc", chosen, pc), read("vps", chosen, vps), ("office".to_owned(), rules::Read::Offline)])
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

/// Uma skill só no PC, com "Apagar em todas" embaixo dos dois botões; `sync`: em que pé está o envio dela.
pub(super) fn one(sync: Option<&str>) -> (Vec<ServerEntry>, Reads) {
    let row = json!([{"entry": "claude_skills/skills/hooked-ux", "kind": "only_here", "can_delete": true}]);
    let syncs = sync.map_or(json!([]), |state| json!([{"id": "1", "entry": "claude_skills/skills/hooked-ux", "state": state, "code": "config_sync_io"}]));
    (servers(), reads(true, json!({"differences": if sync == Some("done") { json!([]) } else { row }, "syncs": syncs}), json!({})))
}

/// Skills novas, um plugin com duas versões, um agente apagado e um conflito.
pub(super) fn many() -> (Vec<ServerEntry>, Reads) {
    let pc = json!({"differences": [
        {"entry": "claude_skills/skills/hooked-ux", "kind": "only_here", "can_delete": true},
        {"entry": "claude_skills/skills/impeccable", "kind": "only_here", "can_delete": true},
        {"entry": "claude_plugins/plugin:caveman", "kind": "changed", "version": "aaaaaaaaaaaa"},
        {"entry": "claude_agents/agents/revisor.md", "kind": "gone_here", "can_delete": true},
        {"entry": "claude_mcp/figma", "kind": "only_here"}],
        "conflicts": [{"entry": "claude_instructions/CLAUDE.md", "at": 1, "backup": "~/.hangar/backups/config-sync/1"}]});
    (servers(), reads(true, pc, json!({"differences": [{"entry": "claude_mcp/linear", "kind": "only_main"}]})))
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
    /// `HANGAR_NATIVE_PREVIEW=main-machine-choose|selected|sending|done|failed|live|difference|many` (build de debug).
    pub(in crate::app) fn main_machine_preview(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        (self.main_machine.sample, self.main_machine.poll) = (true, None);
        let state = name.strip_prefix("main-machine-").unwrap_or("choose");
        let (mut servers, reads) = match state {
            "difference" => one(None),
            "many" => many(),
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
        cx.notify();
    }
}
