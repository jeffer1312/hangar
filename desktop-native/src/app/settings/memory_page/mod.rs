//! Configurações › Memória, no desenho aprovado pelo dono e em largura toda: o topo (estado, "Como funciona", "Sonhar
//! agora" e o interruptor de todas as máquinas), a faixa "Como funciona", os números da semana e, embaixo, a memória e o
//! Sonho da máquina ativa. O interruptor grava pelo `configure` do painel da memória, que vale para todas as máquinas.
mod api;
mod detail;
mod explorer;
mod hero;
mod how;
mod notes;
mod places;
mod stats;
mod team;

use super::*;
use super::super::device::Remote;
use super::memory_dream::DreamPage;
use super::page_kit::{toast, toast_lasts};
use super::private_memory::Panel;
use api::{Runs, Stats};
use std::cell::RefCell;

/// Os cartões que os links dos passos alcançam.
const TARGET_SUMMARY: &str = "memory-summary";
const TARGET_SEARCH: &str = "memory-search";
const TARGET_DREAM: &str = "memory-dream";
const TARGET_HOW: &str = "memory-how";

/// O estado vivo da página; o que ela mostra da memória e do Sonho vem dos painéis deles.
#[derive(Default)]
pub(super) struct PageUi {
    /// Os números da semana e a conexão de onde vieram.
    stats: Remote<Stats>,
    stats_for: Option<u64>,
    /// Cada leitura boa dos números: eles contam de novo a partir dela.
    stats_gen: u64,
    /// As rodadas da semana na máquina que sonha (o gasto por dia) e a máquina de onde vieram.
    runs: Remote<Runs>,
    runs_for: Option<String>,
    toast: Option<(String, Instant)>,
    /// O interruptor esperando a resposta, com o estado pedido.
    switching: Option<bool>,
    was_dreaming: bool,
    /// A faixa "Como funciona" voltando (`true`) ou saindo, desde quando.
    how_motion: Option<(bool, Instant)>,
    /// A rolagem até um cartão: de onde, para onde e desde quando; e o cartão que acende depois.
    scrolling: Option<(f32, f32, Instant)>,
    flash: Option<(&'static str, Instant)>,
    /// Onde cada cartão alvo está na janela, medido no último desenho.
    targets: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
    /// "O que ela guardou": os lugares, as notas e a nota aberta.
    explorer: explorer::Explorer,
}

impl Hangar {
    /// Abrir a página relê os números.
    pub(in crate::app) fn memory_page_opened(&mut self) {
        let page = &mut self.settings_ui.memory_page;
        (page.stats_for, page.runs_for, page.switching, page.how_motion, page.scrolling, page.flash) = (None, None, None, None, None, None);
        self.memory_explorer_opened();
    }

    pub(in crate::app) fn render_memory_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> SettingsPage {
        let panel = self.private_memory_panel(false, window, cx);
        let dream = self.memory_dream_page(window, cx);
        if self.settings_ui.memory_page.stats_for != Some(self.connection) && self.api.is_some() { self.load_memory_stats(cx); }
        if let Some(dream) = &dream { self.watch_memory_dream(dream, cx); }
        let panel_ok = panel.as_ref().ok().cloned();
        self.settle_memory_switch(panel_ok.as_ref(), cx);
        let on = panel_ok.as_ref().and_then(|p| p.read(cx).enabled());
        let reveal = |n: u64, window: &mut Window, cx: &App| motion::enter(SharedString::from(format!("memory-page-reveal-{n}")),
            motion::PAGE_REVEAL.after(n * motion::MEMORY_PAGE_STEP), window, cx);
        let (r0, r1, r2, r3, r4) = (reveal(0, window, cx), reveal(1, window, cx), reveal(2, window, cx), reveal(3, window, cx), reveal(4, window, cx));
        let still = cx.reduce_motion();
        let rise = move |el: Div, t: f32| el.relative().opacity(t).when(!still, |el| el.top(px(8. * (1. - t))));
        // Desligada, o resto da página fica apagado e fora de alcance, como no desenho.
        let dim = |el: Div| if on == Some(false) { el.relative().opacity(0.45).child(div().absolute().inset_0().occlude()) } else { el };
        let head = self.render_memory_hero(panel_ok.as_ref(), dream.as_ref(), on, window, cx);
        let how = self.render_memory_how(window, cx);
        let numbers = self.render_memory_stats(window, cx);
        let explorer = self.render_memory_explorer(window, cx);
        let failure = panel_ok.as_ref().and_then(|p| p.read(cx).failure().map(str::to_owned)).filter(|_| self.settings_ui.memory_page.switching.is_none());
        let body = self.render_memory_body(panel, dream, window, cx);
        self.scroll_memory_page(window, cx);
        let page = div().relative().w_full().flex().flex_col()
            .child(rise(div(), r0).child(head))
            .children(failure.map(|text| div().mt(px(16.)).child(settings_alert_banner(theme::Alert::Danger, text))))
            .children(how.map(|how| rise(div().mt(px(20.)), r1).child(dim(div().child(how)))))
            .child(rise(div().mt(px(24.)), r2).child(dim(div().child(numbers))))
            .child(rise(div().mt(px(30.)), r3).child(dim(explorer)))
            .child(rise(div().mt(px(30.)), r4).child(dim(body)))
            .children(self.settings_ui.memory_page.toast.clone().and_then(|(text, at)| toast(text, at, window, cx)));
        SettingsPage::bare(page)
    }

    /// O que já existia da página (a memória da máquina ativa e o Sonho) fica embaixo dos números.
    fn render_memory_body(&mut self, panel: Result<Entity<Panel>, AnyElement>, dream: Option<Entity<DreamPage>>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let lead = dream.as_ref().map_or("memory_beta_dream_hint", |d| d.read(cx).lead_key());
        let memory = match panel {
            Ok(panel) => panel.into_any_element(),
            Err(instead) => instead,
        };
        // Quem anota e como buscam moram no painel da memória: os dois links levam a ele.
        let memory = self.memory_target(TARGET_SEARCH, div().child(memory), window, cx);
        let memory = self.memory_target(TARGET_SUMMARY, memory, window, cx);
        let dream_head = self.memory_target(TARGET_DREAM, div().child(section_head(IconName::Moon, tr_shared("memory_beta_dream", &[]), Some(tr_shared(lead, &[])), None, px(0.))), window, cx);
        div().flex().flex_col().gap_3().child(memory).child(dream_head).children(dream)
    }

    /// Mede onde o cartão está e, levado por um link, acende o contorno dele.
    fn memory_target(&self, key: &'static str, el: Div, window: &mut Window, cx: &App) -> Div {
        let targets = self.settings_ui.memory_page.targets.clone();
        let flash = self.settings_ui.memory_page.flash.filter(|(k, at)| *k == key && at.elapsed() < motion::MEMORY_JUMP_FLASH.total());
        let ring = flash.map(|(_, at)| {
            let t = motion::MEMORY_JUMP_FLASH.ease(motion::MEMORY_JUMP_FLASH.raw(at));
            motion::request_frame(window, cx);
            div().absolute().inset_0().rounded(px(12.)).border(px(2. - t)).border_color(theme::accent().opacity(1. - t))
        });
        el.relative()
            .child(canvas(move |bounds, _, _| { targets.borrow_mut().insert(key, bounds); }, |_, _, _, _| {}).absolute().inset_0())
            .children(ring)
    }

    /// Rola até o cartão: ao centro da janela (`center`) ou só o bastante para ele aparecer inteiro.
    fn memory_jump(&mut self, key: &'static str, center: bool, flash: bool, cx: &mut Context<Self>) {
        let Some(target) = self.settings_ui.memory_page.targets.borrow().get(key).copied() else { return };
        let scroll = &self.settings_ui.scroll;
        let (view, from, max) = (scroll.bounds(), f32::from(scroll.offset().y), f32::from(scroll.max_offset().y));
        let delta = if center {
            f32::from(target.center().y - view.center().y)
        } else if target.top() < view.top() {
            f32::from(target.top() - view.top())
        } else if target.bottom() > view.bottom() {
            f32::from((target.bottom() - view.bottom()).min(target.top() - view.top()))
        } else { 0. };
        let to = (from - delta).clamp(-max, 0.);
        let page = &mut self.settings_ui.memory_page;
        page.scrolling = (to != from).then(|| (from, to, Instant::now()));
        if flash { page.flash = Some((key, Instant::now())); }
        cx.notify();
    }

    /// Um passo da rolagem até o cartão por quadro; com movimento reduzido, direto.
    fn scroll_memory_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((from, to, at)) = self.settings_ui.memory_page.scrolling else { return };
        let spec = motion::MEMORY_JUMP_SCROLL;
        let t = if cx.reduce_motion() { 1. } else { spec.ease(spec.raw(at)) };
        let x = self.settings_ui.scroll.offset().x;
        self.settings_ui.scroll.set_offset(point(x, px(from + (to - from) * t)));
        if t < 1. { motion::request_frame(window, cx); } else { self.settings_ui.memory_page.scrolling = None; }
    }

    pub(super) fn memory_page_toast(&mut self, text: String, cx: &mut Context<Self>) {
        self.settings_ui.memory_page.toast = Some((text, Instant::now()));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(toast_lasts()).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        }).detach();
    }

    /// Liga ou desliga em todas as máquinas; o aviso sai quando o servidor confirma.
    fn switch_memory(&mut self, on: bool, panel: &Entity<Panel>, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_ui.memory_page.switching = Some(on);
        panel.update(cx, |panel, cx| panel.set_enabled(on, window, cx));
        cx.notify();
    }

    /// A gravação do interruptor respondeu: o aviso diz o estado confirmado; a falha fica no aviso de erro do topo.
    fn settle_memory_switch(&mut self, panel: Option<&Entity<Panel>>, cx: &mut Context<Self>) {
        let Some(wanted) = self.settings_ui.memory_page.switching else { return };
        let Some(panel) = panel else { self.settings_ui.memory_page.switching = None; return };
        let panel = panel.read(cx);
        if panel.busy() { return; }
        let confirmed = panel.enabled() == Some(wanted);
        self.settings_ui.memory_page.switching = None;
        if confirmed {
            self.memory_page_toast(tr(if wanted { "memory_page_on_everywhere" } else { "memory_page_off_everywhere" }), cx);
            // Os números e os lugares de antes contavam com a memória no outro estado.
            self.settings_ui.memory_page.stats_for = None;
            self.memory_explorer_opened();
        }
    }

    /// O Sonho acabou com a página aberta: os números relêem e o aviso conta as notas novas.
    fn watch_memory_dream(&mut self, dream: &Entity<DreamPage>, cx: &mut Context<Self>) {
        let (dreaming, new_notes, dreamer) = {
            let dream = dream.read(cx);
            (dream.dreaming(), dream.finished_new_notes(), dream.ready().then(|| dream.dreamer()))
        };
        let page = &mut self.settings_ui.memory_page;
        if page.was_dreaming && !dreaming {
            let text = match new_notes {
                Some(1) => tr("memory_page_dream_done_one"),
                Some(n) if n > 1 => tr("memory_page_dream_done_many").replace("{n}", &n.to_string()),
                _ => tr("memory_page_dream_done"),
            };
            (page.stats_for, page.runs_for) = (None, None);
            page.was_dreaming = false;
            self.memory_page_toast(text, cx);
            return;
        }
        page.was_dreaming = dreaming;
        if let Some(api) = dreamer && page.runs_for.as_deref() != Some(api.identity().as_str()) {
            self.load_memory_runs(api, cx);
        }
    }

    fn load_memory_stats(&mut self, cx: &mut Context<Self>) {
        let connection = self.connection;
        let page = &mut self.settings_ui.memory_page;
        page.stats_for = Some(connection);
        let seq = page.stats.start();
        self.server_get(vec!["memory".into(), "stats".into()], vec![("days".into(), "7".into())], 15, cx, move |this, result, cx| {
            // 404: o servidor é de uma versão sem a rota; o texto do servidor ("Not Found") não diria isso.
            let result = result.map_err(|e| if e.status == Some(404) { tr("memory_page_stats_old") } else { Hangar::fetch_failure(&e) })
                .and_then(|value| serde_json::from_value::<Stats>(value).map_err(|_| tr("invalid_response")));
            let page = &mut this.settings_ui.memory_page;
            let good = result.is_ok();
            if page.stats.finish(seq, result) && good { page.stats_gen += 1; }
            cx.notify();
        });
    }

    /// As rodadas dos últimos 7 dias na máquina que sonha: o gasto de cada dia no minigráfico do mês.
    fn load_memory_runs(&mut self, api: Api, cx: &mut Context<Self>) {
        let page = &mut self.settings_ui.memory_page;
        page.runs_for = Some(api.identity());
        let seq = page.runs.start();
        let since = (chrono::Local::now() - chrono::Duration::days(7)).timestamp().to_string();
        let task = self.runtime.spawn(async move { api.server_read(&["dream", "runs"], &[("since", since.as_str())], 15).await });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|error| Err(Failure::local(error.to_string())));
            let _ = this.update(cx, |this, cx| {
                let result = result.map_err(|e| Hangar::fetch_failure(&e))
                    .and_then(|value| serde_json::from_value::<Runs>(value).map_err(|_| tr("invalid_response")));
                this.settings_ui.memory_page.runs.finish(seq, result);
                cx.notify();
            });
        }).detach();
    }
}
