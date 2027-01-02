//! Apps que ainda entram por outra máquina da pessoa, de quando a principal era ela. Não dependem de a principal estar no ar:
//! aparecem por cima da página e também dos avisos que entram no lugar dela.
use super::*;
use super::page::{card_title, confirm_disconnect};
use super::settings::settings_box;

struct Stray { machine: String, server: String, api: Option<Api>, app: ConnectedApp }

impl Stray {
    fn key(&self) -> String { format!("{}::{}", self.server, self.app.id) }
}

pub(in crate::app) struct Strays {
    runtime: Arc<Runtime>,
    rows: Vec<Stray>,
    /// As máquinas já lidas desde que a página abriu. Sai daqui a que parou de responder: na volta ela é lida de novo.
    asked: HashSet<String>,
    /// As que não responderam e em qual volta da leitura das máquinas: a volta seguinte tenta de novo.
    unread: HashMap<String, u64>,
    leaving: Option<String>,
    failed: bool,
}

impl Strays {
    pub(super) fn new(runtime: Arc<Runtime>) -> Self { Self { runtime, rows: Vec::new(), asked: HashSet::new(), unread: HashMap::new(), leaving: None, failed: false } }

    /// Um app que ficou na máquina que era a principal, sem servidor por trás.
    #[cfg(any(test, debug_assertions))]
    pub(super) fn sample(runtime: Arc<Runtime>, kind: Kind, machine: &str) -> Self {
        let app = ConnectedApp { id: kind.key().into(), kind, ..Default::default() };
        Self { rows: vec![Stray { machine: machine.into(), server: machine.into(), api: None, app }], ..Self::new(runtime) }
    }

    pub(super) fn is_empty(&self) -> bool { self.rows.is_empty() }

    pub(in crate::app) fn read_again(&mut self) { self.asked.clear(); }

    /// As que falta ler, entre as que estão respondendo (`true`).
    fn due(&mut self, others: &[(ServerEntry, bool)], round: u64) -> Vec<ServerEntry> {
        self.asked.retain(|id| others.iter().any(|(entry, _)| entry.id == *id));
        let asked = &mut self.asked;
        self.unread.retain(|id, failed| *failed == round || { asked.remove(id); false });
        for (entry, _) in others.iter().filter(|(_, answers)| !answers) { self.asked.remove(&entry.id); }
        others.iter().filter(|(entry, answers)| *answers && self.asked.insert(entry.id.clone())).map(|(entry, _)| entry.clone()).collect()
    }

    /// Acompanha as outras máquinas. A que virou a principal ou saiu da lista leva junto as linhas dela; a que falha não muda a tela.
    pub(super) fn follow(&mut self, others: Vec<(ServerEntry, bool)>, round: u64, cx: &mut Context<Self>) {
        self.rows.retain(|stray| others.iter().any(|(entry, _)| entry.id == stray.server));
        for entry in self.due(&others, round) {
            let api = match Api::new(&entry.address, &entry.token) {
                Ok(api) => api,
                Err(error) => { crate::log_line(&format!("outside_apps: {} não foi lida: {}", entry.id, Hangar::fetch_failure(&error))); continue; }
            };
            let reader = api.clone();
            run_no_window(&self.runtime, async move { reader.outside_apps(None).await }, cx, move |this, read, _| match read {
                Ok(view) => {
                    this.rows.retain(|stray| stray.server != entry.id);
                    this.rows.extend(view.apps.into_iter().map(|app| Stray { machine: entry.label.clone(), server: entry.id.clone(), api: Some(api.clone()), app }));
                }
                Err(error) => {
                    crate::log_line(&format!("outside_apps: {} não foi lida: {}", entry.id, Hangar::fetch_failure(&error)));
                    if rules::unanswered(&error) { this.unread.insert(entry.id, round); }
                }
            });
        }
    }

    fn disconnect(&mut self, key: String, cx: &mut Context<Self>) {
        if self.leaving.is_some() { return; }
        let Some((api, id)) = self.rows.iter().find(|stray| stray.key() == key).and_then(|stray| Some((stray.api.clone()?, stray.app.id.clone()))) else { return };
        (self.leaving, self.failed) = (Some(key.clone()), false);
        run_no_window(&self.runtime, async move { api.disconnect_outside_app(&id).await }, cx, move |this, result, _| {
            this.leaving = None;
            match result {
                Ok(()) => this.rows.retain(|stray| stray.key() != key),
                Err(error) => {
                    crate::log_line(&format!("outside_apps: ação falhou: {}", Hangar::fetch_failure(&error)));
                    this.failed = true;
                }
            }
        });
        cx.notify();
    }

    fn row(&self, stray: &Stray, cx: &mut Context<Self>) -> Stateful<Div> {
        let (name, key) = (stray.app.name(), stray.key());
        let (strays, leaving) = (cx.entity(), self.leaving.as_deref() == Some(key.as_str()));
        let (title, hint) = (tr_shared("outside_apps_stray", &[("app", &name), ("machine", &stray.machine)]), tr_shared("outside_apps_stray_hint", &[("machine", &stray.machine)]));
        let id = SharedString::from(format!("outside-apps-stray-{key}"));
        // O botão só tem o próprio rótulo: é a linha que diz ao leitor de tela de qual app ele é.
        settings_box().id(SharedString::from(format!("outside-apps-stray-line-{key}"))).role(Role::Group).aria_label(title.clone()).debug_selector(|| "outside-apps-stray".into()).px(px(14.)).py(px(12.)).flex().flex_row().items_center().gap(px(13.))
            .child(div().size(px(42.)).flex_shrink_0().rounded(px(11.)).bg(theme::inset()).flex().items_center().justify_center().child(logo(stray.app.kind, 42., 11., theme::body_text())))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(card_title(title, 15.))
                .child(div().text_size(px(13.5)).line_height(px(19.)).text_color(theme::muted()).whitespace_normal().child(hint)))
            .child(Button::new(id).outline().small().label(tr_shared("outside_apps_disconnect", &[])).loading(leaving).disabled(self.leaving.is_some())
                .on_click(move |_, window, cx| {
                    let (strays, key) = (strays.clone(), key.clone());
                    confirm_disconnect(&name, window, cx, move |cx| strays.update(cx, |strays, cx| strays.disconnect(key.clone(), cx)));
                }))
    }
}

impl Render for Strays {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().w_full().flex().flex_col().gap(px(14.)).text_color(theme::text())
            .when(self.failed, |el| el.child(vault::alert_banner("outside-apps-stray-error", tr_shared("outside_apps_action_failed", &[]))))
            .children(self.rows.iter().map(|stray| self.row(stray, cx)).collect::<Vec<_>>())
    }
}

impl Hangar {
    /// `host`: a principal, quando ela está neste app.
    pub(super) fn follow_strays(&mut self, host: Option<&ServerEntry>, cx: &mut Context<Self>) {
        let (Some(others), round) = (self.main_machine_others(host), self.main_machine_round()) else { return };
        let strays = self.outside_strays.clone().unwrap_or_else(|| {
            let runtime = self.runtime.clone();
            let strays = cx.new(|_| Strays::new(runtime));
            // Sem linha nenhuma ela nem é desenhada: é daqui que a primeira aparece.
            cx.observe(&strays, |_, _, cx| cx.notify()).detach();
            strays
        });
        strays.update(cx, |strays, cx| strays.follow(others, round, cx));
        self.outside_strays = Some(strays);
    }

    /// O que a página mostra, com os apps presos noutra máquina por cima.
    pub(super) fn under_strays(&self, body: Option<AnyElement>, cx: &App) -> Div {
        div().w_full().flex().flex_col().gap(px(14.)).children(self.outside_strays.clone().filter(|strays| !strays.read(cx).is_empty())).children(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::page::tests::draw;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;
    use ::gpui::TestAppContext;

    fn runtime() -> Arc<Runtime> { Arc::new(Runtime::new().unwrap()) }

    fn machine(id: &str, answers: bool) -> (ServerEntry, bool) { (ServerEntry { id: id.into(), ..Default::default() }, answers) }

    #[test]
    fn each_machine_is_read_once_and_again_when_it_comes_back() {
        let mut strays = Strays::new(runtime());
        let mut due = |vps: bool| strays.due(&[machine("casa", true), machine("vps", vps)], 1).into_iter().map(|entry| entry.id).collect::<Vec<_>>();
        assert_eq!(due(false), ["casa"]);
        assert_eq!(due(true), ["vps"], "voltou a responder");
        assert!(due(true).is_empty());
        assert!(due(false).is_empty());
        assert_eq!(due(true), ["vps"]);
    }

    #[test]
    fn a_failed_reading_waits_for_the_next_round_and_a_former_main_is_read_again() {
        let mut strays = Strays::new(runtime());
        let both = [machine("casa", true), machine("vps", true)];
        assert_eq!(strays.due(&both, 1).len(), 2);
        strays.unread.insert("vps".into(), 1);
        assert!(strays.due(&both, 1).is_empty(), "redesenhar não repete o pedido");
        assert_eq!(strays.due(&both, 2).into_iter().map(|entry| entry.id).collect::<Vec<_>>(), ["vps"]);
        assert!(strays.due(&both[1..], 3).is_empty(), "casa virou a principal");
        assert_eq!(strays.due(&both, 4).into_iter().map(|entry| entry.id).collect::<Vec<_>>(), ["casa"]);
    }

    #[::gpui::test]
    fn the_line_leaves_with_the_machine(cx: &mut TestAppContext) {
        cx.update(|cx| gpui_kit::init(cx));
        let mut shown = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let strays = cx.new(|_| Strays::sample(runtime(), Kind::Muse, "escritorio"));
            shown = Some(strays.clone());
            gpui_kit::component::Root::new(strays, window, cx)
        });
        let strays = shown.unwrap();
        draw(cx);
        assert!(cx.debug_bounds("outside-apps-stray").is_some());
        strays.update(cx, |strays, cx| { strays.follow(vec![machine("escritorio", false)], 1, cx); cx.notify(); });
        draw(cx);
        assert!(cx.debug_bounds("outside-apps-stray").is_some(), "parou de responder, mas o app continua ligado nela");
        strays.update(cx, |strays, cx| { strays.follow(Vec::new(), 1, cx); cx.notify(); });
        draw(cx);
        assert!(cx.debug_bounds("outside-apps-stray").is_none(), "virou a principal ou saiu da lista");
    }
}
