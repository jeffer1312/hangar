//! A aba Ajustes, como o desenho aprovado: Quem anota, Como os agentes buscam e Máquinas, cada grupo com a explicação à
//! esquerda e os controles à direita. "Trazer e levar" e "Onde ficam os arquivos" ficam aqui no código e aparecem embaixo
//! das notas. Toda troca grava sozinha e avisa no pé da janela; só a pasta tem "Salvar".
use super::*;
use super::super::api_keys::Feature;
use super::super::page_kit::{Look, marked, parse_local, press, s2, s3, svg_icon, toggle};
use super::super::private_memory::{Choices, ClaudeChange, ClaudePick, Config, Mark, skipped_in};
use super::detail::small;
use super::explorer::PlaceKey;
use super::notes::focus_ring;
use super::parts::{field_row, line, panel, panel_head, quiet, ruled, stacked};
use serde::Deserialize;
use serde_json::{Value, json};

pub(super) const ICON_CHEVRON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 6" fill="none" stroke="currentColor" stroke-width="1.5"><path d="M1 1l4 4 4-4"/></svg>"#;

/// O que os Ajustes guardam entre um desenho e outro.
#[derive(Default)]
pub(super) struct SettingsUi {
    /// A lista dos projetos do Claude Code aberta embaixo da linha.
    claude_open: bool,
    markdown: Option<Markdown>,
    /// O Markdown que entrou: a frase da linha e, para desfazer, o lugar e o lote.
    imported: Option<(String, Option<(String, String)>)>,
    exporting: bool,
    copied: Option<Instant>,
    /// "Pelo sentido" escolhido sem chave: a caixa abre e grava quando a chave chegar.
    semantic_draft: bool,
    /// Uma releitura do preparo da busca pelo sentido já marcada.
    semantic_poll: bool,
    pending: Option<Pending>,
    pub(super) sync: Remote<SyncStatus>,
    /// A conexão e o projeto de onde veio o estado das máquinas.
    pub(super) sync_for: Option<(u64, String)>,
    syncing: bool,
    /// "Guardar para quem está desligada" desligado: espera a confirmação.
    stop_hosting: bool,
}

struct Markdown {
    input: Entity<TextareaState>,
    preview: Option<Preview>,
    busy: bool,
    error: Option<String>,
}

struct Preview {
    digest: String,
    entries: Vec<Entry>,
    selected: HashSet<String>,
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    title: String,
}

/// Quem está gravando e o aviso que sai quando terminar.
enum Waiting { Panel, Dream(String) }

struct Pending { on: Waiting, done: String }

/// `op: status` da sincronização: esta máquina, as outras e a entrega para cada uma.
#[derive(Clone, Deserialize)]
pub(super) struct SyncStatus {
    machine: String,
    #[serde(default)]
    peers: Vec<String>,
    #[serde(default)]
    hosting: bool,
    #[serde(default)]
    notes: u64,
    #[serde(default)]
    links: Vec<SyncLink>,
}

#[derive(Clone, Deserialize)]
struct SyncLink {
    peer: String,
    card: String,
    approved: bool,
    blocked: Option<String>,
    relay: Option<String>,
    #[serde(default)]
    pending: u64,
    problem: Option<String>,
    /// Notas daqui que a outra máquina recusou.
    #[serde(default)]
    refused: u64,
}

impl SyncLink {
    fn command(&self, op: &str) -> Value { json!({"op": op, "peer": self.peer, "local_card": self.card}) }

    /// O que impede a entrega, como a pessoa entende; fora do ar e caminho indireto são normais.
    fn problem(&self) -> Option<String> {
        if let Some(blocked) = &self.blocked {
            return Some(tr_shared(if blocked == "capture" { "memory_sync_capture" } else { "memory_sync_peer" }, &[]));
        }
        Some(tr_shared(match self.problem.as_deref()? {
            "offline" | "relay" | "gap" => return None,
            "key" => "memory_sync_key",
            "storage" => "memory_sync_storage",
            "refused" => "memory_sync_refused",
            "apply" => "memory_sync_apply",
            "approval" => "memory_sync_approval",
            _ => "memory_sync_failure",
        }, &[]))
    }

    /// As notas que a outra máquina recusou: a ligação confirmada com elas não está em dia.
    fn left_out(&self) -> Option<String> {
        let key = match self.refused { 0 => return None, 1 => "memory_sync_left_out_one", _ => "memory_sync_left_out_many" };
        Some(tr_shared(key, &[("n", &self.refused.to_string())]))
    }

    fn retryable(&self) -> bool { self.approved && self.blocked.is_none() }
}

/// A falha da sincronização como a pessoa entende.
fn sync_failure(error: &Failure) -> String {
    tr_shared(match error.code.as_deref() {
        Some("memory_invalid") => "memory_sync_invalid",
        Some("memory_unavailable") => "memory_sync_key",
        Some("memory_private") => "memory_sync_private",
        _ => "memory_sync_failure",
    }, &[])
}

// Peças do desenho que as abas usam.

/// O quadradinho da marca: o texto curto ou o logo do agente.
pub(super) fn logo_tile(mark: Mark, side: f32, radius: f32, text: f32) -> Div {
    let tile = div().size(px(side)).flex_shrink_0().rounded(px(radius)).bg(s3()).flex().items_center().justify_center()
        .text_size(px(text)).font_weight(FontWeight::BOLD).text_color(theme::text());
    match mark {
        Mark::Text(glyph) => tile.child(glyph),
        Mark::Provider(provider) => {
            let (color, glyph) = theme::provider(provider);
            match chrome::provider_logo(provider, side * 0.45, color) {
                Some(logo) => tile.child(logo),
                None => tile.text_color(color).child(glyph),
            }
        }
    }
}

/// O círculo da escolha: o contorno e, marcado, o miolo no destaque.
pub(super) fn radio(on: bool) -> Div {
    div().ml_auto().size(px(15.)).flex_shrink_0().rounded_full().border(px(1.5))
        .border_color(if on { theme::accent() } else { theme::border_strong() })
        .flex().items_center().justify_center()
        .when(on, |el| el.child(div().size(px(6.)).rounded_full().bg(theme::accent())))
}

/// Um cartão de escolha (`.mc`): o contorno no destaque quando marcado; desligado, apagado.
pub(super) fn choice(id: impl Into<ElementId>, on: bool, disabled: bool, gap: f32) -> Stateful<Div> {
    let accent = theme::accent();
    div().id(id).flex().flex_col().gap(px(gap)).p(px(12.)).rounded(px(10.)).border_1()
        .border_color(if on { accent } else { theme::settings_card_border() })
        .bg(if on { s2().blend(accent.opacity(0.09)) } else { s2() })
        .when(disabled, |el| el.opacity(0.45))
        .when(!disabled, |el| el.cursor_pointer().when(!on, |el| el.hover(|s| s.border_color(theme::border_strong()))).active(|s| s.opacity(0.85)))
}

/// A linha com a marca de 28 px, o nome, a frase e as ações à direita (`.approw`).
pub(super) fn app_row(mark: Option<Div>, name: String, desc: impl IntoElement, right: Vec<AnyElement>) -> Div {
    div().flex().items_center().gap(px(14.)).py(px(10.))
        .children(mark)
        .child(div().flex_1().min_w_0().flex().flex_col()
            .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(name))
            .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(desc)))
        .children(right)
}

/// Linhas com o traço entre uma e outra (`.rows`).
pub(super) fn rows(items: Vec<AnyElement>) -> Div {
    div().flex().flex_col().children(items.into_iter().enumerate().map(|(n, item)| {
        div().when(n > 0, |el| el.border_t_1().border_color(theme::settings_card_border())).child(item)
    }))
}

/// A dica miúda (`.hint`); os trechos entre crases viram código.
pub(super) fn hint(text: String) -> Div {
    let code = HighlightStyle { color: Some(theme::body_text()), background_color: Some(s2()), ..Default::default() };
    let (plain, ranges) = marked(&text, "`");
    div().mt(px(8.)).text_size(px(12.)).text_color(theme::faint()).whitespace_normal()
        .child(StyledText::new(plain).with_highlights(ranges.into_iter().map(move |r| (r, code))))
}

/// Em que projetos a busca pelo sentido está falhando e quando o servidor tenta de novo.
fn semantic_failing(state: &super::api::Semantic) -> Option<String> {
    let names: Vec<&str> = state.failing.iter().take(3).map(String::as_str).collect();
    if names.is_empty() { return None; }
    let mut projects = names.join(", ");
    let more = state.failing.len() - names.len();
    if more > 0 { projects = tr_shared("memory_semantic_failing_more", &[("projects", &projects), ("n", &more.to_string())]); }
    let at = state.retry_at.as_deref().and_then(parse_local).filter(|at| *at > chrono::Local::now());
    Some(match at {
        Some(at) => tr_shared("memory_semantic_failing_at", &[("projects", &projects), ("time", &at.format("%H:%M").to_string())]),
        None => tr_shared("memory_semantic_failing", &[("projects", &projects)]),
    })
}

/// A barra de 6 px (`.bar2`), cheia até `fraction`.
pub(super) fn bar(fraction: f32) -> Div {
    div().h(px(6.)).w_full().rounded_full().bg(s3()).overflow_hidden()
        .child(div().h_full().w(relative(fraction.clamp(0., 1.))).rounded_full().bg(theme::accent()))
}

/// O botão das linhas com um menu embaixo.
fn menu_button(id: impl Into<ElementId>, label: String, disabled: bool) -> Button {
    Button::new(id).ghost().small().disabled(disabled).rounded(px(8.)).px(px(13.)).py(px(6.)).h_auto()
        .bg(s2()).border_1().border_color(theme::border_strong()).text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text())
        .child(label)
}

/// Um grupo da aba: o nome e a explicação à esquerda, com a ação dele, e os controles à direita; em janela estreita, um
/// embaixo do outro.
fn section(title: String, notes: Vec<String>, action: Option<AnyElement>, stacked: bool, body: impl IntoElement) -> Div {
    let side = div().flex().flex_col().items_start().gap(px(8.))
        .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
        .children(notes.into_iter().map(|note| div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(note)))
        .children(action);
    if stacked { return div().flex().flex_col().gap(px(14.)).child(side).child(div().w_full().min_w_0().child(body)); }
    div().flex().items_start().gap(px(32.)).child(side.w(px(270.)).flex_shrink_0()).child(div().flex_1().min_w_0().child(body))
}

/// O "select" do desenho: fundo da página, contorno e a seta à direita.
pub(super) fn select(id: impl Into<ElementId>, label: String, disabled: bool) -> Button {
    Button::new(id).ghost().small().disabled(disabled).h_auto()
        .bg(theme::page_backdrop()).border_1().border_color(theme::border_strong()).rounded(px(8.)).px(px(10.)).py(px(6.))
        .text_size(px(13.)).text_color(theme::text())
        .child(div().flex().items_center().gap(px(14.)).child(div().min_w_0().truncate().child(label)).child(svg_icon(ICON_CHEVRON, 10., theme::muted())))
}

/// Os "selects" do modelo e do esforço do Claude, nessa ordem; `change` recebe só o que mudou.
pub(super) fn claude_selects(id: &'static str, pick: &ClaudePick, disabled: bool, change: Rc<dyn Fn(ClaudeChange, &mut Window, &mut App)>) -> (AnyElement, AnyElement) {
    let (menu_pick, menu_change) = (pick.clone(), change.clone());
    let model = select(SharedString::from(format!("{id}-model")), pick.current.name.clone(), disabled)
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
            let mut menu = sidebar::menu_style(menu).min_w(px(240.));
            for latest in [true, false] {
                let group: Vec<_> = menu_pick.models.iter().filter(|m| m.latest == latest).cloned().collect();
                if group.is_empty() { continue; }
                if !latest { menu = menu.separator(); }
                menu = menu.label(tr(if latest { "memory_page_model_group_newest" } else { "memory_page_model_group_pinned" }));
                for model in group {
                    let on = model.id == menu_pick.current.id;
                    let (pick, change) = (menu_pick.clone(), menu_change.clone());
                    menu = menu.item(PopupMenuItem::new(claude_label(&model.name, latest, model.id == pick.default)).checked(on)
                        .on_click(move |_, window, cx| if !on { change(pick.to_model(&model), window, cx) }));
                }
            }
            menu
        }).into_any_element();
    let levels = pick.current.efforts.clone();
    // O gravado pode ser um nível que este modelo não aceita: escolher o padrão ainda precisa limpá-lo.
    let saved = pick.effort.clone().unwrap_or_default();
    let active = pick.effort.clone().filter(|e| levels.contains(e)).unwrap_or_default();
    let name = |level: &str| if level.is_empty() { tr("memory_page_effort_default") } else { crate::app::controls::effort_label(level) };
    let label = if levels.is_empty() { tr("memory_page_effort_unsupported") } else { name(&active) };
    let effort = select(SharedString::from(format!("{id}-effort")), label, disabled || (levels.is_empty() && saved.is_empty()))
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
            let mut menu = sidebar::menu_style(menu).min_w(px(200.));
            for level in std::iter::once(String::new()).chain(levels.clone()) {
                let (on, stored, change) = (level == active, level == saved, change.clone());
                menu = menu.item(PopupMenuItem::new(name(&level)).checked(on)
                    .on_click(move |_, window, cx| if !stored { change(ClaudeChange { model: None, effort: Some(level.clone()) }, window, cx) }));
            }
            menu
        }).into_any_element();
    (model, effort)
}

/// O apelido mostra a família, a versão que segue e a marca de padrão; a versão fixa, só o nome.
fn claude_label(name: &str, latest: bool, default: bool) -> String {
    if !latest { return name.to_owned(); }
    let mut parts = match name.split_once(' ') {
        Some((family, version)) => vec![family.to_owned(), tr("memory_page_model_today").replace("{versao}", version)],
        None => vec![name.to_owned()],
    };
    if default { parts.push(tr("memory_page_model_is_default")); }
    parts.join(" · ")
}

/// A caixa que abre embaixo de uma linha (`.subbox`), entrando com o destaque do desenho.
pub(super) fn subbox(key: SharedString, window: &mut Window, cx: &App) -> Div {
    let t = motion::enter(key, motion::PAGE_TOGGLE, window, cx);
    let still = cx.reduce_motion();
    div().relative().mt(px(2.)).mb(px(14.)).px(px(14.)).py(px(12.)).rounded(px(12.)).bg(s2()).border_1().border_color(theme::settings_card_border())
        .flex().flex_col().gap(px(10.)).opacity(t).when(!still, |el| el.top(px(-4. * (1. - t))))
}

/// Uma linha de marcar (`.check`): a caixa, o texto e a contagem à direita.
fn check_row(id: SharedString, on: bool, disabled: bool, label: impl IntoElement, right: String, change: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Div {
    div().flex().items_center().gap(px(10.)).py(px(8.)).text_size(px(13.)).text_color(theme::text())
        .child(Checkbox::new(id).checked(on).disabled(disabled).on_click(change))
        .child(div().flex_1().min_w_0().child(label))
        .child(div().flex_shrink_0().text_size(px(12.)).text_color(theme::faint()).child(right))
}

impl Hangar {
    /// As notas: os números, o explorador e, embaixo, o que entra e sai e a pasta dos arquivos.
    pub(super) fn render_memory_notes_tab(&mut self, panel: Option<&Entity<Panel>>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let numbers = self.render_memory_stats(window, cx);
        let explorer = self.render_memory_explorer(window, cx);
        let explorer = self.memory_target(TARGET_EXPLORER, explorer, window, cx);
        let below = panel.map(|panel| {
            let (transfer, files) = (self.render_transfer(panel, window, cx), self.render_files(panel, window, cx));
            if stacked(window) { div().flex().flex_col().gap(px(16.)).child(transfer).child(files) }
                else { div().flex().items_start().gap(px(16.)).child(transfer.flex_1()).child(files.flex_1()) }
        });
        div().flex().flex_col().gap(px(16.)).child(numbers).child(explorer).children(below)
    }

    pub(super) fn render_memory_settings_tab(&mut self, panel: Option<&Entity<Panel>>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(panel) = panel else { return div() };
        let summary = self.render_memory_summary_card(panel, window, cx);
        let search = self.render_memory_search_card(panel, window, cx);
        let machines = self.render_memory_machines_card(window, cx);
        let mut sections = vec![self.memory_target(TARGET_SUMMARY, summary, window, cx), self.memory_target(TARGET_SEARCH, search, window, cx)];
        sections.extend(machines.map(|machines| self.memory_target(TARGET_SYNC, machines, window, cx)));
        div().flex().flex_col().children(sections.into_iter().enumerate().map(|(n, el)| {
            if n == 0 { el.pt(px(4.)).pb(px(22.)) } else { el.py(px(22.)).border_t_1().border_color(line()) }
        }))
    }

    /// Avisa "Salvando…" e guarda o aviso de quando a gravação terminar.
    fn memory_saving(&mut self, on: Waiting, done: String, cx: &mut Context<Self>) {
        self.settings_ui.memory_page.settings.pending = Some(Pending { on, done });
        self.memory_page_toast(tr("memory_page_saving_toast"), cx);
    }

    /// A gravação respondeu: o aviso troca "Salvando…" pelo que mudou, ou diz que não salvou.
    pub(super) fn settle_memory_saving(&mut self, panel: Option<&Entity<Panel>>, dream: Option<&Entity<DreamPage>>, cx: &mut Context<Self>) {
        let Some(pending) = &self.settings_ui.memory_page.settings.pending else { return };
        let outcome = match &pending.on {
            Waiting::Panel => panel.map(|p| p.read(cx)).and_then(|p| (!p.busy()).then(|| p.failure().is_none() && p.storage_error.is_none() && !p.write_failed)),
            Waiting::Dream(key) => dream.map(|d| d.read(cx)).and_then(|d| (!d.busy.contains(key)).then(|| d.failed.as_ref() != Some(key))),
        };
        let Some(ok) = outcome else {
            if panel.is_none() && dream.is_none() { self.settings_ui.memory_page.settings.pending = None; }
            return;
        };
        let Some(pending) = self.settings_ui.memory_page.settings.pending.take() else { return };
        self.memory_page_toast(if ok { pending.done } else { tr("memory_page_not_saved_toast") }, cx);
    }

    /// Grava no painel da memória com o "Salvando…" e o aviso de depois.
    fn memory_configure(&mut self, panel: &Entity<Panel>, body: Value, done: String, window: &mut Window, cx: &mut Context<Self>) {
        if panel.read(cx).busy() { return; }
        self.memory_saving(Waiting::Panel, done, cx);
        panel.update(cx, |p, cx| p.configure(Some(body), window, cx));
    }

    /// Grava no Sonho; `key` é a marca de ocupado que a gravação põe.
    pub(super) fn memory_dream_change(&mut self, dream: &Entity<DreamPage>, key: &str, done: String, window: &mut Window, cx: &mut Context<Self>,
        act: impl FnOnce(&mut DreamPage, &mut Window, &mut Context<DreamPage>)) {
        if dream.read(cx).busy.contains(key) { return; }
        self.memory_saving(Waiting::Dream(key.to_owned()), done, cx);
        dream.update(cx, |d, cx| act(d, window, cx));
    }

    fn render_memory_summary_card(&mut self, panel: &Entity<Panel>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (title, notes) = (tr("memory_page_sum_title"), vec![tr("memory_page_sum_sub"), tr("memory_page_sum_why")]);
        let stacked = stacked(window);
        let p = panel.read(cx);
        let Some(config) = p.config.as_ref() else {
            return section(title, notes, None, stacked, div().text_size(px(13.)).text_color(theme::muted()).child(tr("loading")));
        };
        let saving = p.busy();
        let choices = config.summarizers(&p.accounts);
        let current = config.summary.clone();
        let chosen = choices.iter().find(|s| s.mode == current).map(|s| s.name.clone());
        let claude = config.claude_pick();
        let models = if claude.is_some() { None } else { config.summary_models() };
        let api = config.uses_api();
        let fallbacks = api.then(|| config.fallbacks());
        let fallback_models = if api { config.fallback_models() } else { None };
        let catalog_error = p.catalog_error;
        let grid = div().grid().grid_cols(if stacked { 2 } else { 3 }).gap(px(8.)).children(choices.into_iter().enumerate().map(|(n, s)| {
            let on = s.mode == current;
            let disabled = !s.available || saving;
            let unavailable = (!s.available).then(|| tr(match s.mode.as_str() {
                Some("dream_api") => "memory_page_sum_anthropic_off",
                Some("openrouter") => "memory_page_sum_openrouter_off",
                _ => "memory_page_sum_local_off",
            }));
            let done = if s.mode == "manual" { tr("memory_page_sum_nobody") } else { tr("memory_page_sum_now").replace("{nome}", &s.name) };
            let (panel, mode) = (panel.clone(), s.mode.clone());
            choice(SharedString::from(format!("memory-sum-{n}")), on, disabled, 8.)
                .child(div().flex().items_center().gap(px(8.))
                    .child(logo_tile(s.mark, 26., 8., 11.5))
                    .child(div().flex_1().min_w_0().whitespace_normal().text_size(px(13.5)).line_height(relative(1.25)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(s.name.clone()))
                    .child(radio(on)))
                .child(div().text_size(px(12.)).line_height(relative(1.45)).text_color(theme::muted()).whitespace_normal().child(s.detail.clone()))
                .when_some(unavailable, |el, tip| el.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)))
                .when(!disabled && !on, |el| el.on_click(cx.listener(move |this, _, window, cx| {
                    let Some(change) = panel.read(cx).config.as_ref().map(|c| c.summary_change(&mode)) else { return };
                    this.memory_configure(&panel, change, done.clone(), window, cx);
                })))
        }));
        // A mudança sai da configuração na hora do clique, não a cada desenho.
        let menu_select = |id: &'static str, choices: &Choices, change: fn(&Config, &str) -> Value, cx: &mut Context<Self>| {
            let (active, items, weak, panel) = (choices.active.clone(), choices.items.clone(), cx.entity().downgrade(), panel.clone());
            select(id, choices.label(), saving).dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                let mut menu = sidebar::menu_style(menu).min_w(px(200.));
                for (id, label) in items.clone() {
                    let (weak, panel, on) = (weak.clone(), panel.clone(), id == active);
                    menu = menu.item(PopupMenuItem::new(label).checked(on).on_click(move |_, window, cx| if !on {
                        let Some(change) = panel.read(cx).config.as_ref().map(|c| change(c, &id)) else { return };
                        let _ = weak.update(cx, |this, cx| this.memory_configure(&panel, change, tr("memory_page_saved_toast"), window, cx));
                    }));
                }
                menu
            })
        };
        let kv = |label: String, control: AnyElement| div().flex().items_center().gap(px(10.)).text_size(px(13.))
            .child(div().flex_shrink_0().text_color(theme::muted()).child(label))
            .child(div().min_w_0().child(control));
        let mut config_box = Vec::new();
        if let Some(pick) = &claude {
            let name = chosen.clone().unwrap_or_default();
            let (weak, panel) = (cx.entity().downgrade(), panel.clone());
            let (model, effort) = claude_selects("memory-sum-claude", pick, saving, Rc::new(move |change, window, cx| {
                let Some(body) = panel.read(cx).config.as_ref().map(|c| c.claude_change(change)) else { return };
                let _ = weak.update(cx, |this, cx| this.memory_configure(&panel, body, tr("memory_page_saved_toast"), window, cx));
            }));
            config_box.push(kv(tr("memory_page_sum_model").replace("{nome}", &name), model));
            config_box.push(kv(tr("memory_page_sum_effort").replace("{nome}", &name), effort));
        }
        if let Some(models) = &models {
            let label = tr("memory_page_sum_model").replace("{nome}", &chosen.clone().unwrap_or_default());
            config_box.push(kv(label, menu_select("memory-sum-model", models, |c, id| c.model_change(id), cx).into_any_element()));
        }
        if let Some(fallbacks) = &fallbacks {
            config_box.push(kv(tr("memory_page_sum_fallback"), menu_select("memory-sum-fallback", fallbacks, |c, id| c.fallback_change(id, None), cx).into_any_element()));
        }
        if let Some(models) = &fallback_models {
            config_box.push(kv(tr("memory_page_sum_fallback_model"), menu_select("memory-sum-fallback-model", models, |c, id| {
                let provider = c.summary_fallback.as_ref().map(|f| f.provider.clone()).unwrap_or_default();
                c.fallback_change(&provider, Some(id))
            }, cx).into_any_element()));
        }
        let body = div().flex().flex_col().child(grid)
            .when(!config_box.is_empty(), |el| el.child(div().mt(px(8.)).px(px(14.)).py(px(12.)).rounded(px(10.)).bg(theme::settings_card())
                .border_1().border_color(theme::settings_card_border()).flex().flex_wrap().gap_x(px(28.)).gap_y(px(10.)).children(config_box)))
            .when(catalog_error, |el| el.child(div().mt(px(6.)).text_size(px(12.)).text_color(theme::danger_text()).whitespace_normal()
                .child(tr_shared("memory_beta_catalog_error", &[]))));
        section(title, notes, None, stacked, body)
    }

    /// O lugar aberto no explorador, como a rota o recebe e como a tela o chama.
    fn memory_open_place(&self) -> Option<(String, String)> {
        let ex = &self.settings_ui.memory_page.explorer;
        let key = ex.place.as_ref()?;
        let wire = key.wire()?;
        let label = match key {
            PlaceKey::Personal => tr("memory_page_place_personal"),
            PlaceKey::Knowledge => tr("memory_page_place_knowledge"),
            PlaceKey::Project(id) => ex.project(id).map(|p| p.label.clone()).unwrap_or_else(|| id.clone()),
            PlaceKey::Team => return None,
        };
        Some((wire, label))
    }

    fn render_transfer(&mut self, panel: &Entity<Panel>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if self.settings_ui.memory_page.settings.copied.is_some_and(|at| at.elapsed() >= super::super::page_kit::SAVED_FOR) {
            self.settings_ui.memory_page.settings.copied = None;
        }
        panel.update(cx, |p, cx| p.ensure_claude_scanned(window, cx));
        let claude = self.render_claude_row(panel, window, cx);
        let markdown = self.render_markdown_row(window, cx);
        let place = self.memory_open_place();
        let ui = &self.settings_ui.memory_page.settings;
        let copied = ui.copied.is_some();
        if copied { motion::request_frame(window, cx); }
        let export_desc = match &place {
            Some((_, label)) => tr("memory_page_export_sub").replace("{lugar}", label),
            None => tr("memory_page_export_pick"),
        };
        let export = press("memory-export", Look::Plain).child(tr(if copied { "memory_page_copied" } else { "memory_page_copy" }))
            .disabled(place.is_none() || ui.exporting)
            .when(place.is_none(), |el| el.opacity(0.45))
            .on_click(cx.listener(|this, _, _, cx| this.memory_export(cx)));
        let export = app_row(Some(logo_tile(Mark::Text("⤓"), 28., 7., 12.)), tr("memory_page_export"), export_desc, vec![export.into_any_element()]);
        super::parts::panel().child(panel_head(tr("memory_page_transfer_title"), Some(tr("memory_page_transfer_sub")), None))
            .child(div().px(px(16.)).pb(px(4.)).children([claude, markdown, export].map(ruled)))
    }

    fn render_claude_row(&mut self, panel: &Entity<Panel>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let open = self.settings_ui.memory_page.settings.claude_open;
        let p = panel.read(cx);
        let busy = p.claude_busy;
        let groups = p.claude_groups.clone();
        let desc = match (&p.claude_status, &groups) {
            (Some(status), _) => status.clone(),
            (None, None) => tr("memory_page_claude_looking"),
            (None, Some(groups)) if groups.is_empty() => tr("memory_page_claude_none"),
            (None, Some(groups)) => {
                let mut accounts: Vec<String> = groups.iter().flat_map(|g| g.accounts()).collect();
                accounts.sort();
                accounts.dedup();
                match (groups.len(), accounts.len()) {
                    (1, _) => tr("memory_page_claude_found_one"),
                    (n, a) if a > 1 => tr("memory_page_claude_found_accounts").replace("{n}", &n.to_string()).replace("{contas}", &a.to_string()),
                    (n, _) => tr("memory_page_claude_found").replace("{n}", &n.to_string()),
                }
            }
        };
        let selected = p.claude_selected.clone();
        let empty = groups.as_ref().is_some_and(Vec::is_empty);
        // Falhou ao procurar: o botão procura de novo.
        let failed = groups.is_none() && !busy && p.claude_status.is_some();
        let action = if failed {
            let panel = panel.clone();
            press("memory-claude-retry", Look::Plain).child(tr("memory_page_claude_retry"))
                .on_click(move |_, window, cx| panel.update(cx, |p, cx| p.rescan_claude(window, cx)))
        } else {
            press("memory-claude-open", Look::Plain).child(tr("memory_page_import")).disabled(groups.is_none() || empty)
                .when(groups.is_none() || empty, |el| el.opacity(0.45))
                .on_click(cx.listener(|this, _, _, cx| {
                    let ui = &mut this.settings_ui.memory_page.settings;
                    ui.claude_open = !ui.claude_open;
                    cx.notify();
                }))
        };
        let row = app_row(Some(logo_tile(Mark::Provider("claude"), 28., 7., 12.)), tr("memory_page_claude_name"), desc, vec![action.into_any_element()]);
        let list = groups.filter(|g| open && !g.is_empty()).map(|groups| {
            let count = groups.iter().filter(|g| selected.contains(&g.project_id)).count();
            let go_label = match count { 0 => tr("memory_page_import_pick"), 1 => tr("memory_page_import_one"), n => tr("memory_page_import_n").replace("{n}", &n.to_string()) };
            let items = groups.iter().map(|g| {
                let accounts = g.accounts();
                let label = div().flex().gap(px(4.)).child(g.project_label.clone())
                    .when(!accounts.is_empty(), |el| el.child(div().text_color(theme::faint()).child(format!("· {}", accounts.join(", ")))));
                let right = if g.existing_notes > 0 {
                    tr("memory_page_claude_item_existing").replace("{n}", &g.total_notes.to_string()).replace("{m}", &g.existing_notes.to_string())
                } else {
                    tr("memory_page_claude_item_notes").replace("{n}", &g.total_notes.to_string())
                };
                let (panel, id) = (panel.clone(), g.project_id.clone());
                check_row(SharedString::from(format!("memory-claude-{}", g.project_id)), selected.contains(&g.project_id), busy, label, right,
                    move |on, _, cx| panel.update(cx, |p, cx| p.toggle_claude(&id, *on, cx)))
            }).collect::<Vec<_>>();
            let go_panel = panel.clone();
            subbox("memory-claude-box".into(), window, cx)
                .child(div().flex().flex_col().children(items))
                .child(div().flex().justify_end().gap(px(8.))
                    .child(small("memory-claude-cancel", Look::Ghost).child(tr("memory_page_cancel"))
                        .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.memory_page.settings.claude_open = false; cx.notify(); })))
                    .child(small("memory-claude-go", Look::Primary).child(go_label).disabled(busy || count == 0).when(count == 0, |el| el.opacity(0.45))
                        .when(busy, |el| el.child(chrome::Spinner::new("memory-claude-spin", IconName::LoaderCircle, px(12.), theme::on_accent())))
                        .on_click(move |_, window, cx| go_panel.update(cx, |p, cx| p.import_claude_global(window, cx)))))
        });
        div().child(row).children(list)
    }

    /// A importação do Claude Code terminou: fecha a lista, relê os números e a lista do lugar.
    pub(in crate::app::settings) fn memory_claude_imported(&mut self, imported: usize, cx: &mut Context<Self>) {
        self.settings_ui.memory_page.settings.claude_open = false;
        if imported > 0 {
            self.memory_page_toast(tr("memory_page_claude_imported").replace("{n}", &imported.to_string()).replace("✓ ", ""), cx);
            self.memory_counts_changed(cx);
            self.load_memory_list(false, cx);
            self.settings_ui.memory_page.activity_for = None;
        }
        cx.notify();
    }

    fn render_markdown_row(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let place = self.memory_open_place();
        let ui = &self.settings_ui.memory_page.settings;
        let desc = match &ui.imported {
            Some((line, _)) => line.clone(),
            None => tr("memory_page_markdown_sub"),
        };
        let undo = ui.imported.as_ref().and_then(|(_, batch)| batch.clone());
        let action = match undo {
            Some((wire, batch)) => press("memory-markdown-undo", Look::Plain).child(tr("memory_page_undo"))
                .on_click(cx.listener(move |this, _, _, cx| this.memory_undo_import(wire.clone(), batch.clone(), cx))),
            None => press("memory-markdown-open", Look::Plain).child(tr("memory_page_paste")).disabled(place.is_none()).when(place.is_none(), |el| el.opacity(0.45))
                .on_click(cx.listener(|this, _, window, cx| {
                    let ui = &mut this.settings_ui.memory_page.settings;
                    if ui.markdown.take().is_none() {
                        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 12).placeholder(tr("memory_page_markdown_placeholder")));
                        this.settings_ui.memory_page.settings.markdown = Some(Markdown { input, preview: None, busy: false, error: None });
                    }
                    cx.notify();
                })),
        };
        let row = app_row(Some(logo_tile(Mark::Text("M↓"), 28., 7., 11.)), tr("memory_page_markdown"), desc, vec![action.into_any_element()]);
        let Some(md) = &self.settings_ui.memory_page.settings.markdown else { return div().child(row) };
        let busy = md.busy;
        let error = md.error.clone();
        let mut bx = subbox("memory-markdown-box".into(), window, cx);
        let cancel = small("memory-markdown-cancel", Look::Ghost).child(tr("memory_page_cancel"))
            .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.memory_page.settings.markdown = None; cx.notify(); }));
        let spin = |id: &'static str| chrome::Spinner::new(id, IconName::LoaderCircle, px(12.), theme::on_accent());
        match &md.preview {
            Some(preview) => {
                let n = preview.entries.len();
                let head = match n {
                    0 => tr("memory_page_markdown_nothing"),
                    1 => tr("memory_page_markdown_found_one"),
                    n => tr("memory_page_markdown_found").replace("{n}", &n.to_string()),
                };
                bx = bx.child(div().text_size(px(12.)).text_color(theme::muted()).child(head));
                let items = preview.entries.iter().map(|entry| {
                    let id = entry.id.clone();
                    let weak = cx.entity().downgrade();
                    check_row(SharedString::from(format!("memory-md-{}", entry.id)), preview.selected.contains(&entry.id), busy,
                        div().truncate().child(entry.title.clone()), String::new(), move |on, _, cx| {
                            let (id, on) = (id.clone(), *on);
                            let _ = weak.update(cx, |this, cx| {
                                if let Some(p) = this.settings_ui.memory_page.settings.markdown.as_mut().and_then(|m| m.preview.as_mut()) {
                                    if on { p.selected.insert(id); } else { p.selected.remove(&id); }
                                }
                                cx.notify();
                            });
                        })
                }).collect::<Vec<_>>();
                let none = preview.selected.is_empty();
                bx = bx.child(div().flex().flex_col().children(items))
                    .child(div().flex().justify_end().gap(px(8.)).child(cancel)
                        .child(small("memory-markdown-import", Look::Primary).child(tr("memory_page_import_selection")).disabled(busy || none)
                            .when(none, |el| el.opacity(0.45)).when(busy, |el| el.child(spin("memory-md-spin")))
                            .on_click(cx.listener(|this, _, _, cx| this.memory_markdown_import(cx)))));
            }
            None => {
                let focused = md.input.read(cx).focus_handle(cx).contains_focused(window, cx);
                bx = bx.child(div().rounded(px(12.)).bg(theme::page_backdrop()).shadow(focus_ring(focused)).px(px(13.)).py(px(12.)).min_h(px(120.))
                        .text_size(px(14.)).line_height(relative(1.55))
                        .child(Textarea::new(&md.input).appearance(false).aria_label(tr("memory_page_markdown"))))
                    .child(div().flex().justify_end().gap(px(8.)).child(cancel)
                        .child(small("memory-markdown-preview", Look::Primary).child(tr("memory_page_review_import")).disabled(busy)
                            .when(busy, |el| el.child(spin("memory-md-spin")))
                            .on_click(cx.listener(|this, _, _, cx| this.memory_markdown_preview(cx)))));
            }
        }
        div().child(row).child(bx.children(error.map(|e| div().text_size(px(12.)).text_color(theme::danger_text()).whitespace_normal().child(e))))
    }

    fn memory_markdown_preview(&mut self, cx: &mut Context<Self>) {
        let Some(md) = self.settings_ui.memory_page.settings.markdown.as_mut() else { return };
        let text = md.input.read(cx).value().to_string();
        if text.trim().is_empty() { self.memory_page_toast(tr("memory_page_markdown_empty"), cx); return; }
        (md.busy, md.error) = (true, None);
        cx.notify();
        self.memory_place_post(json!({"action": "preview", "markdown": text}), cx, |this, result, cx| {
            let Some(md) = this.settings_ui.memory_page.settings.markdown.as_mut() else { return };
            md.busy = false;
            match result {
                Ok(value) => {
                    let digest = value["digest"].as_str().unwrap_or_default().to_owned();
                    let entries: Vec<Entry> = serde_json::from_value(value["entries"].clone()).unwrap_or_default();
                    let selected = entries.iter().map(|e| e.id.clone()).collect();
                    md.preview = Some(Preview { digest, entries, selected });
                }
                Err(error) => md.error = Some(tr("memory_page_transfer_failed").replace("{erro}", &Hangar::fetch_failure(&error))),
            }
            cx.notify();
        });
    }

    fn memory_markdown_import(&mut self, cx: &mut Context<Self>) {
        let Some((wire, label)) = self.memory_open_place() else { return };
        let Some(md) = self.settings_ui.memory_page.settings.markdown.as_mut() else { return };
        let Some(preview) = &md.preview else { return };
        let body = json!({"action": "import", "markdown": md.input.read(cx).value().to_string(), "digest": preview.digest,
            "selected": preview.selected.iter().collect::<Vec<_>>()});
        (md.busy, md.error) = (true, None);
        cx.notify();
        self.memory_place_post(body, cx, move |this, result, cx| {
            let ui = &mut this.settings_ui.memory_page.settings;
            match result {
                Ok(value) => {
                    let n = value["imported"].as_u64().unwrap_or(0);
                    let batch = value["batch"].as_str().filter(|b| !b.is_empty() && n > 0).map(|b| (wire.clone(), b.to_owned()));
                    let mut line = tr("memory_page_markdown_imported_line").replace("{n}", &n.to_string()).replace("{lugar}", &label);
                    // O que ficou de fora fica na linha, porque o aviso some sozinho, e o texto continua aberto embaixo:
                    // pode ser a única cópia dele, e importar de novo não duplica o que já entrou.
                    if let Some(skipped) = skipped_in(&label, &value) {
                        line = format!("{line} · {skipped}");
                        if let Some(md) = ui.markdown.as_mut() { (md.busy, md.preview) = (false, None); }
                    } else {
                        ui.markdown = None;
                    }
                    ui.imported = Some((line, batch));
                    this.memory_page_toast(tr("memory_page_markdown_imported").replace("{n}", &n.to_string()).replace("{lugar}", &label), cx);
                    this.memory_counts_changed(cx);
                    this.load_memory_list(false, cx);
                    this.settings_ui.memory_page.activity_for = None;
                }
                Err(error) => if let Some(md) = ui.markdown.as_mut() {
                    md.busy = false;
                    md.error = Some(tr("memory_page_transfer_failed").replace("{erro}", &Hangar::fetch_failure(&error)));
                },
            }
            cx.notify();
        });
    }

    fn memory_undo_import(&mut self, wire: String, batch: String, cx: &mut Context<Self>) {
        self.memory_post(&["memory", "place"], json!({"place": wire, "action": "undo_import", "batch": batch}), 90, cx, |this, result, cx| {
            match result {
                Ok(_) => {
                    this.settings_ui.memory_page.settings.imported = None;
                    this.memory_page_toast(tr("memory_page_import_undone"), cx);
                    this.memory_counts_changed(cx);
                    this.load_memory_list(false, cx);
                }
                Err(error) => this.memory_page_toast(tr("memory_page_transfer_failed").replace("{erro}", &Hangar::fetch_failure(&error)), cx),
            }
            cx.notify();
        });
    }

    fn memory_export(&mut self, cx: &mut Context<Self>) {
        let Some((_, label)) = self.memory_open_place() else { return };
        let ui = &mut self.settings_ui.memory_page.settings;
        if ui.exporting { return; }
        ui.exporting = true;
        self.memory_place_post(json!({"action": "export"}), cx, move |this, result, cx| {
            this.settings_ui.memory_page.settings.exporting = false;
            match result {
                Ok(value) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(value["markdown"].as_str().unwrap_or_default().to_owned()));
                    this.settings_ui.memory_page.settings.copied = Some(Instant::now());
                    this.memory_page_toast(tr("memory_page_exported").replace("{lugar}", &label), cx);
                }
                Err(error) => this.memory_page_toast(tr("memory_page_transfer_failed").replace("{erro}", &Hangar::fetch_failure(&error)), cx),
            }
            cx.notify();
        });
    }

    /// A chave chegou depois de escolher "Pelo sentido": agora grava, em qualquer aba.
    pub(super) fn save_semantic_draft(&mut self, panel: &Entity<Panel>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings_ui.memory_page.settings.semantic_draft { return; }
        let p = panel.read(cx);
        let Some(config) = p.config.as_ref() else { return };
        let (semantic, enabled) = (config.semantic, config.enabled);
        if !semantic && (!config.semantic_available || p.busy()) { return; }
        self.settings_ui.memory_page.settings.semantic_draft = false;
        if !semantic {
            self.memory_configure(panel, json!({"enabled": enabled, "semantic": true}), tr("memory_page_search_meaning_on"), window, cx);
        }
    }

    fn render_memory_search_card(&mut self, panel: &Entity<Panel>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (title, notes) = (tr("memory_page_search_title"), vec![tr("memory_page_search_sub"), tr("memory_page_search_why")]);
        let stacked = stacked(window);
        let p = panel.read(cx);
        let Some(config) = p.config.as_ref() else {
            return section(title, notes, None, stacked, div().text_size(px(13.)).text_color(theme::muted()).child(tr("loading")));
        };
        let (semantic, available, first_prompt, each_message) = (config.semantic, config.semantic_available, config.first_prompt, config.each_message);
        let (saving, enabled) = (p.busy(), config.enabled);
        let meaning = semantic || self.settings_ui.memory_page.settings.semantic_draft;
        let option = |n: usize, on: bool, name: &str, detail: &str| choice(SharedString::from(format!("memory-search-{n}")), on, saving, 6.)
            .child(div().flex().items_center().gap(px(8.))
                .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr(name)))
                .child(radio(on)))
            .child(div().text_size(px(12.5)).line_height(relative(1.45)).text_color(theme::muted()).whitespace_normal().child(tr(detail)));
        let words_panel = panel.clone();
        let words = option(0, !meaning, "memory_page_search_words", "memory_page_search_words_sub")
            .when(meaning && !saving, |el| el.on_click(cx.listener(move |this, _, window, cx| {
                this.settings_ui.memory_page.settings.semantic_draft = false;
                if semantic {
                    this.memory_configure(&words_panel, json!({"enabled": enabled, "semantic": false}), tr("memory_page_search_words_on"), window, cx);
                }
                cx.notify();
            })));
        let meaning_panel = panel.clone();
        let by_meaning = option(1, meaning, "memory_page_search_meaning", "memory_page_search_meaning_sub")
            .when(!meaning && !saving, |el| el.on_click(cx.listener(move |this, _, window, cx| {
                if available {
                    this.memory_configure(&meaning_panel, json!({"enabled": enabled, "semantic": true}), tr("memory_page_search_meaning_on"), window, cx);
                } else {
                    this.settings_ui.memory_page.settings.semantic_draft = true;
                }
                cx.notify();
            })));
        let opts = popup::anchor(div().grid().grid_cols(2).gap(px(8.)).child(words).child(by_meaning), crate::tour::anchors::MEMORY_SEMANTIC);
        let body = div().flex().flex_col().child(opts)
            .when(meaning || each_message.is_some(), |el| {
                el.child(self.render_semantic_box(panel, semantic, available, first_prompt, each_message, saving, enabled, window, cx))
            });
        section(title, notes, None, stacked, body)
    }

    /// A linha da chave de API de um recurso: a marca, o nome, a chave em uso (`unset` sem nenhuma) e o "Trocar" ou
    /// "Escolher" com o menu das chaves; `connected` põe o "Conectada" antes do botão quando há chave. Devolve também o
    /// erro da chave, que cada cartão mostra no seu lugar.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn memory_key_row(&self, id: &'static str, feature: Feature, mark: Option<Mark>, name: String, none_label: String, unset: String,
        connected: bool, reload: Rc<dyn Fn(&mut Window, &mut App)>, cx: &mut Context<Self>) -> (Div, Option<String>) {
        let key = self.api_key_view(feature);
        let menu = self.api_key_menu(feature, none_label, Some(reload), cx);
        let bound = key.label.is_some();
        let desc = if key.loading { tr("loading") } else { key.short.clone().unwrap_or(unset) };
        let trigger = menu_button(id, tr(if bound { "memory_page_change" } else { "memory_page_choose" }), key.busy || key.loading)
            .dropdown_menu_with_anchor(Anchor::TopRight, menu);
        let mut right = Vec::new();
        if connected && bound {
            right.push(div().flex().items_center().gap(px(5.)).text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::success())
                .whitespace_nowrap().child(tr("memory_page_connected")).into_any_element());
        }
        right.push(trigger.into_any_element());
        (app_row(mark.map(|mark| logo_tile(mark, 28., 7., 12.)), name, desc, right), key.error)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_semantic_box(&mut self, panel: &Entity<Panel>, semantic: bool, available: bool, first_prompt: bool, each_message: Option<bool>,
        saving: bool, enabled: bool,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let reload_panel = panel.clone();
        let weak_owner = cx.entity().downgrade();
        let reload: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |window, cx| {
            reload_panel.update(cx, |p, cx| p.configure(None, window, cx));
            let owner = weak_owner.clone();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |this, cx| if this.settings == Some(Page::Memory) { this.load_memory_places(cx); });
            });
        });
        let (row, error) = self.memory_key_row("memory-semantic-key", Feature::MemorySemantic, Some(Mark::Text("OR")), tr("memory_page_openrouter_key"),
            tr("memory_page_no_key"), tr("memory_page_no_key"), true, reload, cx);
        let key_row = div().flex().flex_col()
            .child(row)
            .children(error.or_else(|| ((semantic || each_message == Some(true)) && !available).then(|| tr("memory_page_key_missing")))
                .map(|e| div().mt(px(-4.)).mb(px(8.)).text_size(px(12.)).text_color(theme::danger_text()).whitespace_normal().child(e)));
        let mut items = vec![key_row.into_any_element()];
        if let Some(progress) = self.render_semantic_progress(window, cx) { items.push(progress.into_any_element()); }
        if let Some(on) = each_message {
            let panel = panel.clone();
            let weak = cx.entity().downgrade();
            // Sem a chave não há quem escolha as notas; ligada, ainda dá para desligar.
            let locked = saving || !on && !available;
            let switch = toggle("memory-each-message".into(), on, locked, tr("memory_page_each_message"), window, cx, move |next, window, cx| {
                let panel = panel.clone();
                let _ = weak.update(cx, |this, cx| this.memory_configure(&panel, json!({"enabled": enabled, "each_message": next}),
                    tr(if next { "memory_page_each_message_on" } else { "memory_page_each_message_off" }), window, cx));
            });
            let row = field_row(tr("memory_page_each_message"), Some(tr("memory_page_each_message_sub")), switch).px(px(0.));
            items.push(popup::anchor(row, crate::tour::anchors::MEMORY_EACH_MESSAGE).into_any_element());
        }
        // A cada mensagem já inclui a primeira.
        if semantic && each_message != Some(true) {
            let panel = panel.clone();
            let weak = cx.entity().downgrade();
            let switch = toggle("memory-first-prompt".into(), first_prompt, saving, tr("memory_page_first_prompt"), window, cx, move |next, window, cx| {
                let panel = panel.clone();
                let _ = weak.update(cx, |this, cx| this.memory_configure(&panel, json!({"enabled": enabled, "first_prompt": next}),
                    tr(if next { "memory_page_first_prompt_on" } else { "memory_page_first_prompt_off" }), window, cx));
            });
            let row = field_row(tr("memory_page_first_prompt"), Some(tr("memory_page_first_prompt_sub")), switch).px(px(0.));
            items.push(popup::anchor(row, crate::tour::anchors::MEMORY_FIRST_PROMPT).into_any_element());
        }
        div().mt(px(8.)).child(rows(items))
    }

    /// O preparo da busca pelo sentido somando os projetos: "N de M" com a barra; pronta, o total. Quem está falhando
    /// só aparece quando não sobra projeto bem: a tentativa é automática e já vai ao diário.
    fn render_semantic_progress(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let state = self.settings_ui.memory_page.explorer.places.ok().and_then(|p| p.semantic.clone())?;
        if (state.indexing || state.state == "indexing") && !self.settings_ui.memory_page.settings.semantic_poll {
            // Enquanto prepara, a contagem anda: relê os lugares de tempos em tempos.
            self.settings_ui.memory_page.settings.semantic_poll = true;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                let _ = this.update(cx, |this, cx| {
                    this.settings_ui.memory_page.settings.semantic_poll = false;
                    if this.settings == Some(Page::Memory) { this.load_memory_places(cx); }
                });
            }).detach();
        }
        let number = |n: u64| super::super::page_kit::thousands(n);
        let failing = semantic_failing(&state);
        let (title, right, fraction, color) = match state.state.as_str() {
            "indexing" => (tr("memory_page_semantic_preparing"),
                tr("memory_page_semantic_of").replace("{n}", &number(state.indexed)).replace("{total}", &number(state.total)),
                if state.total > 0 { state.indexed as f32 / state.total as f32 } else { 0. }, None),
            "ready" => (tr("memory_page_semantic_ready"), tr("memory_page_semantic_notes").replace("{n}", &number(state.indexed)), 1., None),
            "off" => return None,
            "suspended" | "unavailable" if failing.is_some() => (failing.unwrap_or_default(), String::new(), 0., Some(theme::danger_text())),
            other => {
                let key = match other {
                    "no_key" => "memory_semantic_no_key",
                    "paused" => "memory_semantic_paused",
                    "quota" => "memory_semantic_quota",
                    "invalid_key" => "memory_semantic_invalid_key",
                    "suspended" => "memory_semantic_suspended",
                    _ => "memory_beta_local",
                };
                let text = tr_shared(key, &[("indexed", &state.indexed.to_string()), ("total", &state.total.to_string())]);
                (text, String::new(), 0., Some(if other == "paused" { theme::muted() } else { theme::danger_text() }))
            }
        };
        Some(div().py(px(14.)).flex().flex_col()
            .child(div().when(color.is_none(), |el| el.mb(px(8.))).flex().justify_between().gap(px(10.))
                .child(div().flex_1().min_w_0().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(color.unwrap_or_else(theme::text)).whitespace_normal().child(title))
                .when(!right.is_empty(), |el| el.child(div().flex_shrink_0().text_size(px(12.)).text_color(theme::muted()).child(right))))
            .when(color.is_none(), |el| el.child(bar(fraction))))
    }

    /// Máquinas: só no aparelho do dono, pela sincronização do projeto aberto (ou do primeiro).
    fn render_memory_machines_card(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let places = self.settings_ui.memory_page.explorer.places.ok()?;
        if !places.sync_supported { return None; }
        let project = match &self.settings_ui.memory_page.explorer.place {
            Some(PlaceKey::Project(id)) => Some(id.clone()),
            _ => places.projects.first().map(|p| p.id.clone()),
        };
        // O estado é da máquina, não do projeto: o projeto só serve de caminho, e trocar de lugar não relê.
        let ui = &self.settings_ui.memory_page.settings;
        if let Some(project) = &project && ui.sync_for.as_ref().is_none_or(|(conn, _)| *conn != self.connection) && !ui.syncing {
            self.memory_sync(project.clone(), Vec::new(), false, cx);
        }
        let ui = &self.settings_ui.memory_page.settings;
        let syncing = ui.syncing;
        let status = ui.sync.ok().cloned();
        let sync_button = small("memory-sync-now", Look::Plain)
            .disabled(syncing || status.is_none() || project.is_none())
            .when(syncing, |el| el.text_color(theme::body_text())
                .child(chrome::Spinner::new("memory-sync-spin", IconName::LoaderCircle, px(12.), theme::text())))
            .child(tr(if syncing { "memory_page_syncing" } else { "memory_page_sync_now" }))
            .on_click(cx.listener(move |this, _, _, cx| this.memory_sync_all(cx)));
        let anchor = popup::anchor(div().child(sync_button), crate::tour::anchors::MEMORY_SYNC);
        let body = match (&project, &status) {
            (None, _) => div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(tr("memory_page_machines_no_project")),
            (Some(_), None) => {
                let error = ui.sync.value.as_ref().and_then(|v| v.as_ref().err()).cloned();
                div().text_size(px(13.)).text_color(if error.is_some() { theme::danger_text() } else { theme::muted() }).whitespace_normal()
                    .child(error.unwrap_or_else(|| tr("memory_page_machines_loading")))
            }
            (Some(_), Some(status)) => self.render_machine_rows(status, window, cx),
        };
        Some(section(tr("memory_page_machines_title"), vec![tr("memory_page_machines_sub")], Some(anchor.into_any_element()), stacked(window), body))
    }

    fn render_machine_rows(&mut self, status: &SyncStatus, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let ui = &self.settings_ui.memory_page.settings;
        let (syncing, stopping) = (ui.syncing, ui.stop_hosting);
        let row = |dot_on: bool, name: String, me: bool, state: String, ok: bool| div().w_full().flex().flex_wrap().items_center().gap(px(10.)).px(px(16.)).py(px(11.))
            .text_size(px(13.))
            .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(if dot_on { theme::success() } else { theme::faint() }))
            .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(name))
            .when(me, |el| el.child(div().flex_shrink_0().text_size(px(12.)).text_color(theme::faint()).child(tr("memory_page_this_device"))))
            .child(div().ml_auto().text_size(px(12.)).text_color(if ok { theme::success() } else { theme::warning() }).child(state));
        let mut items: Vec<AnyElement> = Vec::new();
        if !status.machine.is_empty() {
            items.push(row(true, status.machine.clone(), true, tr("memory_page_machine_ok_notes").replace("{n}", &status.notes.to_string()), true).into_any_element());
        }
        let others: Vec<String> = status.peers.iter().filter(|p| **p != status.machine).cloned().collect();
        for link in &status.links {
            let (state, ok) = match link.problem() {
                Some(problem) => (problem, false),
                None if !link.approved => (tr("memory_page_machine_unapproved"), false),
                None if link.pending > 0 => (tr("memory_page_machine_waiting").replace("{n}", &link.pending.to_string()), false),
                None => link.left_out().map_or_else(|| (tr("memory_page_machine_ok"), true), |text| (text, false)),
            };
            let state = match &link.relay { Some(relay) if !link.approved => format!("{state}, {}", tr("memory_page_machine_via").replace("{maquina}", relay)), _ => state };
            let el = row(link.problem.as_deref() != Some("offline"), link.peer.clone(), false, state, ok);
            if !link.approved {
                items.push(el.into_any_element());
                continue;
            }
            let retry = (!ok && link.retryable()).then(|| {
                let command = link.command("retry");
                quiet(SharedString::from(format!("memory-machine-retry-{}", link.peer)), tr("memory_page_machine_retry")).disabled(syncing)
                    .on_click(cx.listener(move |this, _, _, cx| this.memory_sync_command(command.clone(), cx)))
            });
            let relays: Vec<Option<String>> = std::iter::once(None).chain(others.iter().filter(|p| **p != link.peer).cloned().map(Some)).collect();
            let route = |relay: &Option<String>| match relay { Some(r) => tr("memory_page_machine_relay").replace("{maquina}", r), None => tr("memory_page_machine_direct") };
            let (label, link, weak) = (route(&link.relay), link.clone(), cx.entity().downgrade());
            let routes = select(SharedString::from(format!("memory-machine-{}", link.peer)), label, syncing).dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let mut menu = sidebar::menu_style(menu).min_w(px(220.));
                for relay in relays.clone() {
                    let mut command = link.command("relay");
                    command["relay"] = json!(relay);
                    let (on, weak) = (relay == link.relay, weak.clone());
                    menu = menu.item(PopupMenuItem::new(route(&relay)).checked(on).on_click(move |_, _, cx| if !on {
                        let _ = weak.update(cx, |this, cx| this.memory_sync_command(command.clone(), cx));
                    }));
                }
                menu
            });
            items.push(el.children(retry).child(routes).into_any_element());
        }
        for peer in others.iter().filter(|p| !status.links.iter().any(|l| l.peer == **p)) {
            items.push(row(false, peer.clone(), false, tr("memory_page_machine_unlinked"), false).text_color(theme::faint()).into_any_element());
        }
        let hosting = status.hosting;
        let weak = cx.entity().downgrade();
        let host = if stopping {
            div().flex().flex_col().gap(px(10.)).px(px(16.)).py(px(14.))
                .child(div().text_size(px(12.5)).text_color(theme::body_text()).whitespace_normal().child(tr_shared("memory_sync_stop_warning", &[])))
                .child(div().flex().justify_end().gap(px(8.))
                    .child(small("memory-host-cancel", Look::Ghost).child(tr("memory_page_cancel"))
                        .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.memory_page.settings.stop_hosting = false; cx.notify(); })))
                    .child(small("memory-host-stop", Look::Plain).child(tr("memory_page_host_stop")).text_color(theme::danger_text())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.settings_ui.memory_page.settings.stop_hosting = false;
                            this.memory_sync_command(json!({"op": "host", "enabled": false}), cx);
                        }))))
        } else {
            field_row(tr("memory_page_host"), Some(tr("memory_page_host_sub")),
                toggle("memory-host".into(), hosting, syncing, tr("memory_page_host"), window, cx, move |next, _, cx| {
                    let _ = weak.update(cx, |this, cx| if next {
                        this.memory_sync_command(json!({"op": "host", "enabled": true}), cx);
                    } else {
                        this.settings_ui.memory_page.settings.stop_hosting = true;
                        cx.notify();
                    });
                }))
        };
        panel().child(rows(items)).child(ruled(host))
    }

    /// O projeto pelo qual a sincronização fala.
    fn memory_sync_project(&self) -> Option<String> { self.settings_ui.memory_page.settings.sync_for.as_ref().map(|(_, p)| p.clone()) }

    /// Um comando da sincronização pela página; a resposta é o estado novo.
    fn memory_sync_command(&mut self, command: Value, cx: &mut Context<Self>) {
        let Some(project) = self.memory_sync_project() else { return };
        let toast = match (command["op"].as_str(), command["enabled"].as_bool()) {
            (Some("host"), Some(true)) => Some(tr("memory_page_host_on")),
            (Some("host"), Some(false)) => Some(tr("memory_page_host_off")),
            _ => None,
        };
        self.memory_sync(project, vec![command], toast.is_some(), cx);
        if let Some(text) = toast { self.memory_page_toast(text, cx); }
    }

    /// "Sincronizar": tenta de novo cada máquina que recebe e lê o estado.
    fn memory_sync_all(&mut self, cx: &mut Context<Self>) {
        let Some(project) = self.memory_sync_project() else { return };
        let commands = self.settings_ui.memory_page.settings.sync.ok()
            .map(|s| s.links.iter().filter(|l| l.retryable()).map(|l| l.command("retry")).collect()).unwrap_or_default();
        self.memory_sync(project, commands, true, cx);
    }

    /// Manda os comandos em ordem e termina com o estado; `report` avisa no pé da janela quem ficou em dia.
    fn memory_sync(&mut self, project: String, commands: Vec<Value>, report: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let connection = self.connection;
        let ui = &mut self.settings_ui.memory_page.settings;
        ui.sync_for = Some((connection, project.clone()));
        ui.syncing = true;
        let seq = ui.sync.start();
        cx.notify();
        let task = self.runtime.spawn(async move {
            let place = format!("projeto:{project}");
            for command in commands {
                let body = json!({"place": place, "action": "sync", "command": command});
                api.server_send(reqwest::Method::POST, &["memory", "place"], Some(body), 30).await?;
            }
            api.server_send(reqwest::Method::POST, &["memory", "place"], Some(json!({"place": place, "action": "sync", "command": {"op": "status"}})), 30).await
        });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|error| Err(Failure::local(error.to_string())));
            let _ = this.update(cx, |this, cx| {
                if this.connection != connection { return; }
                let ui = &mut this.settings_ui.memory_page.settings;
                ui.syncing = false;
                let result = result.map_err(|e| sync_failure(&e))
                    .and_then(|v| serde_json::from_value::<SyncStatus>(v).map_err(|_| tr("invalid_response")));
                let outcome = match &result {
                    Ok(status) => {
                        let mut names: Vec<String> = Vec::new();
                        if !status.machine.is_empty() { names.push(status.machine.clone()); }
                        names.extend(status.links.iter().filter(|l| l.approved && l.pending == 0 && l.refused == 0 && l.problem().is_none()).map(|l| l.peer.clone()));
                        Some(tr("memory_page_synced").replace("{maquinas}", &crate::app::assistant::and_list(&names)))
                    }
                    Err(error) => Some(error.clone()),
                };
                ui.sync.finish(seq, result);
                if report && let Some(text) = outcome { this.memory_page_toast(text, cx); }
                cx.notify();
            });
        }).detach();
    }

    fn render_files(&mut self, panel: &Entity<Panel>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = panel.read(cx);
        let input = p.storage_input.clone();
        let shown = p.config.as_ref().map(|c| c.shown_storage()).unwrap_or_default();
        let active = p.config.as_ref().and_then(|c| c.effective_storage_dir.clone());
        let (saving, error, enabled) = (p.busy(), p.storage_error.clone(), p.config.as_ref().is_some_and(|c| c.enabled));
        let typed = input.read(cx).value().trim().to_owned();
        let changed = typed != shown.trim();
        let focused = input.read(cx).focus_handle(cx).contains_focused(window, cx);
        let local = active.as_deref().and_then(|dir| self.memory_local_path(dir)).is_some();
        let open = small("memory-files-open", Look::Plain).child(tr(if local { "memory_page_open_folder" } else { "memory_page_copy_path" }))
            .disabled(active.is_none())
            .on_click(cx.listener(move |this, _, _, cx| if let Some(dir) = active.clone() { this.memory_open_or_copy(dir, cx) }));
        let save_panel = panel.clone();
        let save = small("memory-files-save", Look::Plain).child(tr("memory_page_files_save")).disabled(!changed || saving)
            .when(!changed, |el| el.opacity(0.45))
            .on_click(cx.listener(move |this, _, window, cx| {
                let raw = save_panel.read(cx).storage_input.read(cx).value().to_string();
                this.memory_configure(&save_panel, json!({"enabled": enabled, "storage_dir": raw}), tr("memory_page_files_saved"), window, cx);
            }));
        let field = div().flex_1().min_w_0().px(px(10.)).py(px(6.)).rounded(px(8.)).bg(theme::page_backdrop()).shadow(focus_ring(focused))
            .font_family(theme::MONO).text_size(px(12.5))
            .child(Input::new(&input).appearance(false).xsmall().disabled(saving).aria_label(tr("memory_page_files_label")));
        let body = div().px(px(16.)).pt(px(4.)).pb(px(14.)).flex().flex_col()
            .child(div().flex().items_center().gap(px(8.)).child(field).child(save).child(open))
            .children(error.map(|e| div().mt(px(6.)).text_size(px(12.)).text_color(theme::danger_text()).child(e)))
            .child(hint(tr("memory_page_files_hint")));
        super::parts::panel().child(panel_head(tr("memory_page_files_title"), Some(tr("memory_page_files_sub")), None)).child(body)
    }
}
