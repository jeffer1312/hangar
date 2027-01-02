//! Apps de amostra: as telas de `HANGAR_NATIVE_PREVIEW=outside-apps-<estado>` e os testes. Nada aqui fala com servidor.
use super::*;

pub(super) const ADDRESS: &str = "https://notebook.exemplo.hangar.dev.br/mcp";

/// A máquina principal da amostra.
pub(super) const MACHINE: &str = "notebook";

/// Uma leitura com estes apps conectados e, com `window`, a espera deste app aberta nesta etapa.
pub(super) fn view(kinds: &[Kind], window: Option<(Kind, rules::Stage)>) -> OutsideView {
    let apps = kinds.iter().enumerate().map(|(index, kind)| ConnectedApp {
        id: if *kind == Kind::Other { format!("other-{index}") } else { kind.key().into() }, kind: *kind, last_seen: Some(side::now_seconds() as u64), ..Default::default()
    }).collect();
    OutsideView { rev: 1, address: Some(ADDRESS.into()), window: window.map(|(kind, stage)| rules::OutsideWindow { kind, stage, ..Default::default() }), apps, ..Default::default() }
}

pub(super) fn asks(count: usize) -> Vec<Ask> {
    ["4821", "7730"].into_iter().take(count).enumerate()
        .map(|(index, code)| Ask { id: index.to_string(), code: code.into(), name: "Muse".into(), returns_to: "muse.ai".into() }).collect()
}

/// A página com a leitura pronta, sem servidor.
pub(super) fn page(view: OutsideView, window: &mut Window, cx: &mut App) -> Entity<OutsidePage> {
    let runtime = Arc::new(Runtime::new().expect("runtime da amostra"));
    let page = cx.new(|cx| OutsidePage::new(None, runtime, WeakEntity::new_invalid(), window, cx));
    page.update(cx, |page, _| (page.view, page.machine, page.several) = (Some(Rc::new(view)), MACHINE.into(), true));
    page
}

/// A leitura que responde a esta tela: a espera dela é a que a página pediu.
pub(super) fn hear(page: &Entity<OutsidePage>, mut view: OutsideView, cx: &mut App) {
    page.update(cx, |page, cx| {
        if let (Some(window), Some(id)) = (view.window.as_mut(), &page.window) { window.id.clone_from(id); }
        page.receive(Ok(view), cx);
    });
}

/// O palco parado no ponto que o estado pede, montado pelos mesmos toques e pela mesma leitura da tela de verdade.
#[cfg(debug_assertions)]
fn posed(state: &str, window: &mut Window, cx: &mut App) -> Entity<connector::Connector> {
    use rules::Stage;
    let sample = page(view(&[Kind::Chatgpt], None), window, cx);
    let stage = cx.new(|cx| connector::Connector::new(sample.clone(), window, cx));
    stage.update(cx, |stage, cx| {
        stage.frozen = Some(2.);
        stage.pick(0, cx);
        stage.play(5., cx);
    });
    if state == "choose" { return stage; }
    let hear = |window: Stage, requests: Vec<Ask>, until: f32, cx: &mut App| {
        self::hear(&sample, OutsideView { requests, ..view(&[Kind::Chatgpt], Some((Kind::Muse, window))) }, cx);
        stage.update(cx, |stage, cx| stage.play(until, cx));
    };
    hear(Stage::Waiting, Vec::new(), 5., cx);
    stage.update(cx, |stage, cx| stage.start(cx));
    hear(Stage::Waiting, Vec::new(), 6.5, cx);
    // Direto no roteiro: o botão de verdade trocaria a área de transferência de quem abre a prévia.
    stage.update(cx, |stage, _| stage.flow.copied = Some(6.5));
    hear(Stage::Waiting, Vec::new(), 8., cx);
    if state == "steps" { return stage; }
    hear(Stage::Found, asks(if state == "many" { 2 } else { 1 }), 13., cx);
    if state == "done" {
        hear(Stage::Linking, Vec::new(), 13.5, cx);
        hear(Stage::Linked, Vec::new(), 19., cx);
    }
    stage
}

/// O Muse em uso, com uma sessão trabalhando e um recado de cada jeito.
#[cfg(debug_assertions)]
fn in_use() -> OutsideView {
    let mut view = view(&[Kind::Muse], None);
    view.apps[0].opened = vec![OpenedSession { session: "pagina-de-precos".into(), state: SessionState::Working, delivered: false }];
    view.apps[0].notes = vec![
        rules::Note { id: "a".into(), text: "Os preços novos valem a partir de segunda".into(), from: None, read_at: None },
        rules::Note { id: "b".into(), text: "A página de preços está no ar em homologação".into(), from: Some("pagina-de-precos".into()), read_at: Some(1) },
    ];
    view
}

/// O que o Muse fez, hoje e ontem, com mais do que cabe no cartão fechado.
#[cfg(debug_assertions)]
fn deeds() -> rules::DeedPage {
    use rules::{Action, Deed};
    let today = chrono::Local::now().date_naive();
    let at = |days: u64, hour: u32, minute: u32| (today - chrono::Days::new(days)).and_hms_opt(hour, minute, 0)
        .and_then(|at| at.and_local_timezone(chrono::Local).earliest()).map_or(0, |at| at.timestamp() as u64);
    let items = [
        (at(0, 14, 5), Action::Sent, Some("pagina-de-precos"), true), (at(0, 14, 2), Action::Opened, Some("pagina-de-precos"), true),
        (at(0, 13, 58), Action::MemoryRead, Some("preços do site"), true), (at(1, 21, 40), Action::Scheduled, Some("Revisar os testes"), true),
        (at(1, 21, 38), Action::Paused, None, false), (at(1, 21, 37), Action::Sent, Some("revisar-testes"), false), (at(1, 21, 30), Action::Listed, None, true),
    ];
    let count = items.len() as u64;
    rules::DeedPage { items: (0..).zip(items).map(|(index, (at, action, target, ok))| Deed { id: count - index, at, action, target: target.map(str::to_owned), ok }).collect(), more: true }
}

/// O aviso que entra no lugar da página quando a principal falta, sem mexer nas máquinas de quem abre a prévia.
#[cfg(debug_assertions)]
pub(super) fn host_notice(hangar: WeakEntity<Hangar>) -> Option<AnyElement> {
    let name = std::env::var("HANGAR_NATIVE_PREVIEW").ok()?;
    match name.strip_prefix("outside-apps-")? {
        "choose-main" => Some(page::choose_host(hangar).into_any_element()),
        "off" => Some(page::host_off(MACHINE).into_any_element()),
        "missing" => Some(page::host_missing().into_any_element()),
        _ => None,
    }
}

#[cfg(debug_assertions)]
impl Hangar {
    /// `HANGAR_NATIVE_PREVIEW=outside-apps-choose|steps|allow|many|done`, e a página com
    /// `intro|page|stray|history|choose-main|off|missing` (build de debug).
    pub(in crate::app) fn outside_apps_preview(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        // A galeria mostra a janela sem foco, em que nada se mexe.
        chrome::set_window_active(true);
        let state = name.strip_prefix("outside-apps-").unwrap_or_default();
        let view = match state {
            "intro" => view(&[], None),
            "page" | "stray" => in_use(),
            // A sessão terminada do mock.
            "history" => {
                let mut view = in_use();
                (view.apps[0].opened[0].state, view.apps[0].opened[0].delivered) = (SessionState::Done, true);
                view
            }
            "choose-main" | "off" | "missing" => { self.open_settings(Page::OutsideApps, window, cx); return; }
            _ => {
                let stage = posed(state, window, cx);
                connector::show(stage, window, cx);
                return;
            }
        };
        let sample = page(view, window, cx);
        if state != "intro" { sample.update(cx, |page, _| { page.histories.insert(Kind::Muse.key().into(), history::History::sample(deeds())); }); }
        if state == "stray" {
            let runtime = self.runtime.clone();
            self.outside_strays = Some(cx.new(|_| Strays::sample(runtime, Kind::Chatgpt, "escritorio")));
        }
        // Chave vazia: a amostra não é de máquina nenhuma.
        self.outside_apps_page = Some((Default::default(), sample));
        self.open_settings(Page::OutsideApps, window, cx);
    }
}
