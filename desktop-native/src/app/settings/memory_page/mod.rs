//! Configurações › Memória, no desenho aprovado pelo dono e em largura toda: o topo (estado, "Como funciona", "Sonhar
//! agora" e o interruptor de todas as máquinas) e seis abas: Notas (os lugares, as notas e a nota aberta), Sonho (as
//! noites e quando sonha), Hábitos (o que se repete e já vale), Projetos (quem sonha e quem paga), Gasto (o mês e os tetos) e Ajustes (quem anota, a busca e as
//! máquinas). O interruptor grava pelo `configure` do painel da memória, que vale para todas as máquinas.
mod activity;
mod api;
pub(in crate::app) mod detail;
mod dream;
mod explorer;
mod folders;
mod habits;
mod hero;
mod how;
mod nights;
pub(in crate::app) mod notes;
mod parts;
mod places;
mod projects;
mod settings;
mod spend;
mod stats;
mod tabs;
mod team;

use super::*;
use super::super::device::Remote;
use super::memory_dream::DreamPage;
use super::page_kit::Toast;
use super::private_memory::Panel;
use api::{Activity, Runs, Stats};
use std::cell::RefCell;
use tabs::MemoryTab;

/// Os cartões que os links dos passos alcançam.
const TARGET_SUMMARY: &str = "memory-summary";
const TARGET_SEARCH: &str = "memory-search";
const TARGET_DREAM: &str = "memory-dream";
const TARGET_SYNC: &str = "memory-sync";
const TARGET_EXPLORER: &str = "memory-explorer";
const TARGET_HABITS: &str = "memory-habits";

/// O cartão da peça que uma novidade aponta (`None` dentro: a peça mora no topo, sem rolar); `None` = âncora de outra página.
fn news_place(anchor: &str) -> Option<Option<&'static str>> {
    use crate::tour::anchors::{MEMORY_EACH_MESSAGE, MEMORY_FIRST_PROMPT, MEMORY_HABITS, MEMORY_SEMANTIC, MEMORY_SYNC, MEMORY_TEAM, PRIVATE_MEMORY};
    Some(match anchor {
        MEMORY_SEMANTIC | MEMORY_FIRST_PROMPT | MEMORY_EACH_MESSAGE => Some(TARGET_SEARCH),
        MEMORY_SYNC => Some(TARGET_SYNC),
        MEMORY_TEAM => Some(TARGET_EXPLORER),
        MEMORY_HABITS => Some(TARGET_HABITS),
        PRIVATE_MEMORY => None,
        _ => return None,
    })
}

/// O estado vivo da página; o que ela mostra da memória e do Sonho vem dos painéis deles.
#[derive(Default)]
pub(super) struct PageUi {
    tab: MemoryTab,
    /// O cartão de outra aba esperando o primeiro desenho dela para a rolagem.
    jump: Option<&'static str>,
    /// Os números da semana e a conexão de onde vieram.
    stats: Remote<Stats>,
    stats_for: Option<u64>,
    /// Cada leitura boa dos números: eles contam de novo a partir dela.
    stats_gen: u64,
    /// As rodadas recentes na máquina que sonha (as noites, o "Último:" e o gasto), a máquina da leitura que vale (`None` =
    /// reler) e a de onde veio o que está na tela.
    runs: Remote<Runs>,
    runs_for: Option<String>,
    runs_from: Option<String>,
    /// O que cada rodada aberta nas noites mudou, projeto a projeto.
    run_changes: HashMap<String, Remote<Vec<nights::Change>>>,
    toast: Toast,
    /// O interruptor esperando a resposta, com o estado pedido.
    switching: Option<bool>,
    was_dreaming: bool,
    /// A faixa "Como funciona" voltando (`true`) ou saindo, desde quando.
    how_motion: Option<(bool, Instant)>,
    /// O vídeo sob o ponteiro e apertado, para a animação deles.
    video_hover: bool,
    video_press: bool,
    /// A rolagem até um cartão: de onde, para onde e desde quando; e o cartão que acende depois.
    scrolling: Option<(f32, f32, Instant)>,
    flash: Option<(&'static str, Instant)>,
    /// Onde cada cartão alvo está na janela, medido no último desenho.
    targets: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
    /// O explorador da aba Notas: os lugares, as notas e a nota aberta.
    explorer: explorer::Explorer,
    /// O que os Ajustes e as abas do Sonho guardam.
    settings: settings::SettingsUi,
    dream: dream::DreamUi,
    habits: habits::HabitsUi,
    /// A linha do tempo, a conexão de onde veio e se mostra todas.
    activity: Remote<Activity>,
    activity_for: Option<u64>,
    activity_all: bool,
    /// Os painéis da memória e do Sonho ficam entre aberturas, pela conexão (e credencial) de onde vieram: a importação
    /// em curso termina neles e o que foi digitado volta.
    pub(in crate::app::settings) panel: Option<(u64, Entity<Panel>)>,
    pub(in crate::app::settings) dream_page: Option<(String, Entity<DreamPage>)>,
    /// Voltou à página: o painel relê a configuração no próximo desenho.
    pub(in crate::app::settings) reread: bool,
    /// A conexão do Markdown colado, da prévia, do lote para desfazer e dos campos do Sonho: outra conexão os descarta.
    ui_for: Option<u64>,
}

impl Hangar {
    /// Abrir a página relê os números e o estado das máquinas; o Markdown colado, o resultado da importação e os campos
    /// do Sonho ficam como estavam.
    pub(in crate::app) fn memory_page_opened(&mut self) {
        let connection = self.connection;
        let page = &mut self.settings_ui.memory_page;
        if page.ui_for != Some(connection) {
            (page.settings, page.dream, page.ui_for) = (Default::default(), Default::default(), Some(connection));
        }
        (page.stats_for, page.runs_for, page.switching, page.how_motion, page.scrolling, page.flash) = (None, None, None, None, None, None);
        (page.activity_for, page.jump) = (None, None);
        // Com um campo aberto a releitura apagaria o que está sendo escrito.
        if page.habits.form.is_none() { page.habits.view_for = None; }
        // As posições medidas eram da visita anterior, com outra rolagem.
        page.targets.borrow_mut().clear();
        page.settings.sync_for = None;
        page.reread = true;
        self.memory_explorer_opened();
    }

    /// Outra conexão: os painéis guardados da memória e do Sonho (e o andamento que ele acompanha) saem junto.
    pub(in crate::app) fn memory_page_connection_dropped(&mut self) {
        let page = &mut self.settings_ui.memory_page;
        (page.panel, page.dream_page) = (None, None);
    }

    pub(in crate::app) fn render_memory_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> SettingsPage {
        let panel = self.private_memory_panel(window, cx);
        let dream = self.memory_dream_page(window, cx);
        if self.settings_ui.memory_page.stats_for != Some(self.connection) && self.api.is_some() { self.load_memory_stats(cx); }
        let panel_ok = panel.as_ref().ok().cloned();
        // As leituras e as gravações em curso são da página, não da aba: continuam com qualquer uma aberta.
        self.prepare_memory_explorer(window, cx);
        self.settle_memory_switch(panel_ok.as_ref(), cx);
        self.settle_memory_saving(panel_ok.as_ref(), dream.as_ref(), cx);
        if let Some(panel) = &panel_ok { self.save_semantic_draft(panel, window, cx); }
        if let Some(dream) = &dream {
            self.watch_memory_dream(dream, cx);
            self.watch_dream_config(dream, cx);
            self.watch_hidden_field_error(dream, window, cx);
        }
        let on = panel_ok.as_ref().and_then(|p| p.read(cx).enabled());
        let reveal = |n: u64, window: &mut Window, cx: &App| motion::enter(SharedString::from(format!("memory-page-reveal-{n}")),
            motion::PAGE_REVEAL.after(n * motion::MEMORY_PAGE_STEP), window, cx);
        let (r0, r1, r2) = (reveal(0, window, cx), reveal(1, window, cx), reveal(2, window, cx));
        let still = cx.reduce_motion();
        let rise = move |el: Div, t: f32| el.relative().opacity(t).when(!still, |el| el.top(px(8. * (1. - t))));
        // Desligada, o resto da página fica apagado e fora de alcance, como no desenho.
        let dim = |el: Div| if on == Some(false) { el.relative().opacity(0.45).child(div().absolute().inset_0().occlude()) } else { el };
        let head = self.render_memory_hero(panel_ok.as_ref(), dream.as_ref(), on, window, cx);
        let tabs = self.render_memory_tabs(dream.as_ref(), cx);
        let how = self.render_memory_how(window, cx);
        let failure = panel_ok.as_ref().and_then(|p| p.read(cx).failure().map(str::to_owned)).filter(|_| self.settings_ui.memory_page.switching.is_none());
        let instead = panel.err();
        let body = match self.settings_ui.memory_page.tab {
            MemoryTab::Notes => self.render_memory_notes_tab(panel_ok.as_ref(), window, cx),
            MemoryTab::Dream => self.render_memory_dream_tab(dream.as_ref(), window, cx),
            MemoryTab::Habits => {
                let habits = self.render_memory_habits_tab(window, cx);
                self.memory_target(TARGET_HABITS, habits, window, cx)
            }
            MemoryTab::Projects => self.render_memory_projects_tab(dream.as_ref(), window, cx),
            MemoryTab::Spend => self.render_memory_spend_tab(dream.as_ref(), window, cx),
            MemoryTab::Settings => self.render_memory_settings_tab(panel_ok.as_ref(), window, cx),
        };
        self.scroll_memory_page(window, cx);
        self.settle_memory_jump(window, cx);
        self.point_memory_news(panel_ok.as_ref(), window, cx);
        let page = div().relative().w_full().flex().flex_col()
            .child(rise(div(), r0).child(head))
            .children(failure.map(|text| div().mt(px(16.)).child(settings_alert_banner(theme::Alert::Danger, text))))
            .child(rise(div().mt(px(18.)), r1).child(tabs))
            .children(how.map(|how| rise(div().mt(px(16.)), r1).child(dim(div().child(how)))))
            .child(rise(div().mt(px(16.)), r2).child(dim(div().flex().flex_col().gap(px(16.)).children(instead).child(body))))
            .children(self.settings_ui.memory_page.toast.render(window, cx));
        SettingsPage::bare(page)
    }

    /// A novidade da memória pedida pelo "Mostrar no app": abre a aba, rola até a peça e mostra o balão quando ela está na
    /// tela.
    fn point_memory_news(&mut self, panel: Option<&Entity<Panel>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.settings_ui.memory_news.as_ref() else { return };
        let Some(target) = news_place(&note.anchor) else { self.settings_ui.memory_news = None; return };
        // Espera a configuração e os lugares: antes deles a peça ainda não existe.
        let ready = panel.is_none_or(|p| !p.read(cx).busy()) && self.settings_ui.memory_page.explorer.places.value.is_some();
        if !ready { return; }
        if let Some(tab) = target.map(MemoryTab::of_target) && self.settings_ui.memory_page.tab != tab { self.memory_show_tab(tab, cx); return; }
        let Some(note) = self.settings_ui.memory_news.take() else { return };
        let owner = cx.entity().downgrade();
        // Um quadro para medir a aba recém-aberta e outro para a rolagem começar antes do balão.
        window.on_next_frame(move |window, cx| {
            let _ = owner.update(cx, |app, cx| {
                if let Some(target) = target { app.memory_jump(target, cx); }
                cx.notify();
            });
            window.on_next_frame(move |_, cx| {
                let _ = owner.update(cx, |app, cx| {
                    if app.settings == Some(Page::Memory) && popup::anchor_peek(&note.anchor).is_some() {
                        app.tour.show_news(note);
                        cx.notify();
                    }
                });
            });
        });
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

    /// Rola até o cartão, ao centro da janela, e acende o contorno dele.
    fn memory_jump(&mut self, key: &'static str, cx: &mut Context<Self>) {
        let Some(target) = self.settings_ui.memory_page.targets.borrow().get(key).copied() else { return };
        let scroll = &self.settings_ui.scroll;
        let (view, from, max) = (scroll.bounds(), f32::from(scroll.offset().y), f32::from(scroll.max_offset().y));
        let to = (from - f32::from(target.center().y - view.center().y)).clamp(-max, 0.);
        let page = &mut self.settings_ui.memory_page;
        page.scrolling = (to != from).then(|| (from, to, Instant::now()));
        page.flash = Some((key, Instant::now()));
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
        self.settings_ui.memory_page.toast.show(text, cx);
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
            (dream.dreaming(), dream.finished_new_notes(), dream.dreamer().filter(|_| dream.ready()))
        };
        let page = &mut self.settings_ui.memory_page;
        // Sem o estado nem a rodada terminada, quem mudou foi a máquina que sonha, não o Sonho que acabou.
        if page.was_dreaming && !dreaming && (dreamer.is_some() || new_notes.is_some()) {
            let text = match new_notes {
                Some(1) => tr("memory_page_dream_done_one"),
                Some(n) if n > 1 => tr("memory_page_dream_done_many").replace("{n}", &n.to_string()),
                _ => tr("memory_page_dream_done"),
            };
            (page.stats_for, page.runs_for, page.activity_for) = (None, None, None);
            page.was_dreaming = false;
            self.memory_page_toast(text, cx);
            return;
        }
        page.was_dreaming = dreaming;
        if let Some(api) = dreamer && page.runs_for.as_deref() != Some(api.identity().as_str()) {
            // Trocou a máquina que sonha: a atividade ainda lista as rodadas da anterior.
            if page.runs_for.is_some() { page.activity_for = None; }
            self.load_memory_runs(api, cx);
        }
    }

    /// Trocar de aba grava o campo que estava em foco: a recusa sai em aviso, porque o campo já não está à vista, e ele volta
    /// ao valor gravado.
    fn watch_hidden_field_error(&mut self, dream: &Entity<DreamPage>, window: &mut Window, cx: &mut Context<Self>) {
        use super::memory_dream::Field;
        let Some((field, error)) = dream.read(cx).field_error.clone() else { return };
        let (tab, label) = match field {
            Field::Hour => (MemoryTab::Dream, "memory_page_dream_hour"),
            Field::MonthCap => (MemoryTab::Spend, "memory_page_dream_month_cap"),
            Field::ProjectCap => (MemoryTab::Spend, "memory_page_dream_project_cap"),
            Field::Rounds => (MemoryTab::Spend, "memory_page_dream_rounds_night"),
            Field::Key => (MemoryTab::Spend, "memory_page_dream_key"),
        };
        if self.settings_ui.memory_page.tab == tab { return; }
        dream.update(cx, |d, cx| {
            d.field_error = None;
            d.show_config(window, cx);
        });
        self.memory_page_toast(format!("{}. {}: {error}", tr("memory_page_not_saved_toast"), tr(label)), cx);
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

    /// As rodadas dos últimos 14 dias na máquina que sonha.
    fn load_memory_runs(&mut self, api: Api, cx: &mut Context<Self>) {
        let page = &mut self.settings_ui.memory_page;
        let machine = api.identity();
        // De outra máquina, as noites da anterior não ficam na tela enquanto as dela carregam.
        if page.runs_from.as_ref() != Some(&machine) {
            page.runs.reset();
            page.runs_from = Some(machine.clone());
        }
        page.runs_for = Some(machine);
        page.run_changes.clear();
        let seq = page.runs.start();
        let since = (chrono::Local::now() - chrono::Duration::days(14)).timestamp().to_string();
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
