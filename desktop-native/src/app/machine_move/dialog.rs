//! A janela "Continuar em outra máquina": as máquinas com o estado de cada uma, a prévia da escolhida e o pedido.
use super::*;

/// Uma máquina da lista: `id` é o do servidor dela (`None` em servidor sem o evento `tags`, que é versão antiga).
pub(in crate::app) struct Choice {
    pub(in crate::app) key: String,
    pub(in crate::app) id: Option<String>,
    pub(in crate::app) name: String,
    pub(in crate::app) color: Hsla,
    pub(in crate::app) sessions: usize,
    pub(in crate::app) offer: Offer,
}

/// Entidade própria: o diálogo é desenhado com o `Hangar` em atualização. `api` `None` é a prévia de debug, sem pedido.
pub(in crate::app) struct MoveDialog {
    hangar: WeakEntity<Hangar>,
    api: Option<Api>,
    runtime: Arc<Runtime>,
    target: Target,
    machines: Vec<Choice>,
    picked: Option<usize>,
    starting: bool,
    error: Option<String>,
}

impl MoveDialog {
    pub(in crate::app) fn new(hangar: WeakEntity<Hangar>, api: Option<Api>, runtime: Arc<Runtime>, target: Target, machines: Vec<Choice>,
        window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut view = Self { hangar, api, runtime, target, machines, picked: None, starting: false, error: None };
        view.pick_first();
        view.load(window, cx);
        view
    }

    fn pick_first(&mut self) {
        if self.picked.is_none() { self.picked = self.machines.iter().position(|m| m.offer.status(m.sessions).1); }
    }

    /// Pede a prévia de cada máquina que ainda não tem; cada resposta chega sozinha.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        for (index, machine) in self.machines.iter_mut().enumerate() {
            if !matches!(machine.offer, Offer::Loading | Offer::Failed(_)) { continue; }
            let Some(id) = machine.id.clone() else { continue };
            machine.offer = Offer::Loading;
            let (api, name, (done, result)) = (api.clone(), self.target.name.clone(), tokio::sync::oneshot::channel());
            self.runtime.spawn(async move { let _ = done.send(api.read(&name, &["move", "preview"], &[("machine", id.as_str())], 60).await); });
            cx.spawn_in(window, async move |this, cx| {
                let result = result.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
                let _ = this.update(cx, |this, cx| {
                    if let Some(machine) = this.machines.get_mut(index) { machine.offer = offer_of(result); }
                    this.pick_first();
                    cx.notify();
                });
            }).detach();
        }
        cx.notify();
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(machine) = self.picked.and_then(|i| self.machines.get(i)) else { return };
        let (Some(id), Offer::Ready(preview)) = (machine.id.clone(), &machine.offer) else { return };
        let Some(api) = self.api.clone() else { window.close_dialog(cx); return };
        if self.starting { return; }
        (self.starting, self.error) = (true, None);
        let (key, bytes, target) = (machine.key.clone(), preview.bytes, self.target.clone());
        let (done, result) = tokio::sync::oneshot::channel();
        let name = target.name.clone();
        self.runtime.spawn(async move { let _ = done.send(api.request(&name, reqwest::Method::POST, &["move"], None, Some(json!({"machine": id})), 30).await); });
        cx.spawn_in(window, async move |this, cx| {
            let result = result.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let _ = this.update_in(cx, |this, window, cx| {
                this.starting = false;
                match result {
                    Ok(value) => {
                        let id = value.get("id").and_then(Value::as_str).map(str::to_owned);
                        let _ = this.hangar.update(cx, |hangar, cx| { hangar.machine_move_started(target, key, id, bytes); cx.notify(); });
                        window.close_dialog(cx);
                    }
                    Err(error) => this.error = Some(Hangar::fetch_failure(&error)),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn preview_lines(preview: &Preview) -> Div {
        let muted = |text: String| div().text_color(theme::muted()).whitespace_normal().child(text);
        let branch = match &preview.branch {
            Some(branch) => div().font_family(theme::MONO).child(branch.clone()).into_any_element(),
            None => div().child(tr_shared("machine_move_detached", &[])).into_any_element(),
        };
        div().flex().flex_col().gap(px(4.))
            .child(div().flex().flex_wrap().items_center().gap(px(4.)).text_color(theme::muted()).child(branch)
                .child(format!("· {}", tr("machine_move_local_commits").replace("{n}", &preview.local_commits.to_string()))))
            .child(muted(preview.files_line()))
            .child(muted(preview.conversation_line()))
            .children(preview.route_line().map(muted))
            .children(preview.deleted_line().map(|text| div().id("machine-move-deleted").role(Role::Alert).text_color(theme::danger())
                .whitespace_normal().child(text)))
            .children(preview.left_line().map(muted))
            .children(preview.warnings.iter().map(|w| muted(w.text())))
    }
}

impl Render for MoveDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = |key: &str| div().font_weight(FontWeight::SEMIBOLD).child(tr_shared(key, &[]));
        let body = div().id("machine-move").flex().flex_col().gap(px(8.)).text_size(px(13.));
        let cancel = Button::new("machine-move-cancel").outline().small().label(tr("cancel"))
            .on_click(cx.listener(|_, _, window, cx| window.close_dialog(cx)));
        if self.machines.is_empty() {
            return body.child(div().id("machine-move-empty").role(Role::Status).text_color(theme::muted()).whitespace_normal().child(tr_shared("machine_move_empty", &[])))
                .child(div().flex().justify_end().child(cancel));
        }
        let rows = self.machines.iter().enumerate().map(|(index, machine)| {
            let (status, usable) = machine.offer.status(machine.sessions);
            let on = self.picked == Some(index);
            div().id(SharedString::from(format!("machine-move-machine-{index}"))).flex().items_center().gap(px(10.)).px(px(12.)).py(px(8.))
                .rounded(px(8.)).border_1().bg(theme::inset())
                .border_color(if on { theme::accent() } else { transparent_black() })
                .when(on, |el| el.bg(theme::accent().opacity(0.10)))
                .when(!usable, |el| el.opacity(0.45))
                .role(Role::Button).aria_selected(on).aria_label(format!("{} · {status}", machine.name))
                .child(div().flex_shrink_0().size(px(9.)).rounded_full().bg(machine.color))
                .child(div().flex_1().min_w_0().truncate().child(machine.name.clone()))
                .child(div().flex_shrink_1().min_w_0().truncate().text_size(px(12.)).text_color(theme::muted()).child(status))
                .when(usable && !self.starting, |el| el.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                    (this.picked, this.error) = (Some(index), None);
                    cx.notify();
                })))
                .into_any_element()
        }).collect::<Vec<_>>();
        let preview = self.picked.and_then(|i| self.machines.get(i)).and_then(|m| match &m.offer { Offer::Ready(p) => Some(p.clone()), _ => None });
        let retry = self.machines.iter().any(|m| matches!(m.offer, Offer::Failed(_))) && self.api.is_some();
        body.child(title("machine_move_machines"))
            .child(div().id("machine-move-machines").role(Role::Group).aria_label(tr_shared("machine_move_machines", &[])).flex().flex_col().gap(px(6.)).children(rows))
            .when_some(preview, |el, preview| el.child(div().pt(px(6.)).child(title("machine_move_goes"))).child(Self::preview_lines(&preview)))
            .children(self.error.clone().map(|error| div().id("machine-move-error").role(Role::Alert).text_color(theme::danger()).whitespace_normal().child(error)))
            .child(div().pt(px(8.)).flex().items_center().justify_end().gap(px(10.))
                .when(retry, |el| el.child(Button::new("machine-move-retry").ghost().small().label(tr("retry"))
                    .on_click(cx.listener(|this, _, window, cx| this.load(window, cx)))))
                .child(div().flex_1())
                .child(cancel)
                .child(Button::new("machine-move-go").primary().small().label(if self.starting { tr("machine_move_starting") } else { tr_shared("machine_move_go", &[]) })
                    .loading(self.starting).disabled(self.starting || self.picked.is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.start(window, cx)))))
    }
}

/// Mesma moldura da "Etiqueta do grupo".
pub(in crate::app) fn show(view: Entity<MoveDialog>, window: &mut Window, cx: &mut App) {
    let title = tr_shared("machine_move_title", &[]);
    window.open_dialog(cx, move |dialog, _, _| popup::dialog(dialog).w(px(520.)).title(title.clone()).child(view.clone()));
}
