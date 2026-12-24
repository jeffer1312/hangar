//! A aba Hábitos, como o desenho aprovado: o interruptor com o modelo e o gasto, os hábitos que valem, os que podem virar
//! skill e os que ainda estão em observação. Clicar num hábito mostra de onde ele veio e o que dá para fazer com ele.
use super::*;
use super::super::page_kit::{Day, Look, day_label, s3, svg_icon, toggle, usd};
use super::detail::small;
use super::parts::{failed, panel, panel_head, quiet, ruled, stacked};
use super::settings::{ICON_CHEVRON, bar, select};
use chrono::{Local, TimeZone};
use gpui_kit::component::input::{Textarea, TextareaState};
use serde::Deserialize;
use serde_json::{Value, json};

const CAPS: [f64; 5] = [2., 5., 10., 20., 0.];

/// `GET /api/memory/habits`, só com o que a tela lê.
#[derive(Clone, Deserialize)]
pub(super) struct Habits {
    enabled: bool,
    engine: Engine,
    default_model: String,
    month_cap_usd: Option<f64>,
    month_usd: f64,
    capped: bool,
    openrouter_available: bool,
    claude_available: bool,
    writer_available: bool,
    last_at: Option<i64>,
    problem: Option<String>,
    shown_max: u32,
    habits: Vec<Habit>,
    groups: Vec<Group>,
}

#[derive(Clone, Deserialize, PartialEq)]
struct Engine { kind: String, #[serde(default)] model: Option<String> }

#[derive(Clone, Deserialize)]
struct Habit {
    place: String,
    /// `None` = vale em todos os projetos.
    project: Option<String>,
    id: String,
    trigger: String,
    text: String,
    state: String,
    confidence: f64,
    count: u64,
    sessions: u64,
    quote: Option<String>,
    last_seen: i64,
    delivered: u64,
    other_projects: u64,
}

#[derive(Clone, Deserialize)]
struct Group { place: String, project: Option<String>, ids: Vec<String> }

#[derive(Deserialize)]
struct Draft { name: String, content: String }

/// O que está sendo escrito embaixo de uma linha.
pub(super) enum Form {
    Edit { place: String, id: String, trigger: Entity<InputState>, text: Entity<InputState> },
    Model(Entity<InputState>),
    Skill { place: String, ids: Vec<String>, name: Entity<InputState>, content: Entity<TextareaState> },
}

#[derive(Default)]
pub(super) struct HabitsUi {
    pub(super) view: Remote<Habits>,
    pub(super) view_for: Option<u64>,
    open: Option<(String, String)>,
    pub(super) form: Option<Form>,
    busy: bool,
}

impl Habits {
    fn active(&self) -> usize { self.habits.iter().filter(|h| h.state == "active").count() }

    pub(super) fn tab_count(&self) -> Option<String> { self.enabled.then(|| self.active().to_string()) }

    fn engine_name(&self) -> String { engine_name(&self.engine, &self.default_model) }

    fn status(&self, now: chrono::DateTime<Local>) -> String {
        if !self.enabled { return tr("habits_off"); }
        if self.capped { return tr("habits_capped"); }
        match self.problem.as_deref() {
            Some("provider") => return tr("habits_problem_provider").replace("{modelo}", &self.engine_name()),
            Some(_) => return tr("habits_problem_reply").replace("{modelo}", &self.engine_name()),
            None => {}
        }
        let Some(at) = self.last_at.and_then(|at| Local.timestamp_opt(at, 0).single()) else { return tr("habits_waiting") };
        let watching = self.habits.len() - self.active();
        tr("habits_status").replace("{quando}", &day_label(at, now, Day::Ago)).replace("{valendo}", &self.active().to_string())
            .replace("{observacao}", &watching.to_string())
    }
}

fn engine_name(engine: &Engine, default: &str) -> String {
    match (engine.kind.as_str(), engine.model.as_deref()) {
        ("claude", _) => tr("habits_model_claude"),
        ("writer", _) => tr("habits_model_writer"),
        (_, Some(model)) if model != default => model.to_owned(),
        _ => tr("habits_model_deepseek"),
    }
}

fn cap_name(cap: f64) -> String { if cap > 0. { usd(cap) } else { tr("habits_no_cap") } }

fn place_name(project: Option<&str>) -> String { project.map_or_else(|| tr("habits_everywhere"), str::to_owned) }

/// De onde o hábito veio e se está sendo usado.
fn evidence(habit: &Habit, now: chrono::DateTime<Local>) -> Vec<String> {
    let mut lines = vec![tr("habits_count").replace("{n}", &habit.count.to_string()).replace("{sessoes}", &habit.sessions.to_string())];
    if let Some(quote) = &habit.quote { lines.push(tr("habits_quote").replace("{texto}", quote)); }
    if habit.other_projects > 0 { lines.push(tr("habits_other_projects").replace("{n}", &habit.other_projects.to_string())); }
    if habit.state == "active" { lines.push(tr("habits_delivered").replace("{n}", &habit.delivered.to_string())); }
    if let Some(at) = Local.timestamp_opt(habit.last_seen, 0).single() {
        lines.push(tr("habits_last_seen").replace("{quando}", &day_label(at, now, Day::Ago)));
    }
    lines
}

fn field(input: &Entity<InputState>, label: String, disabled: bool) -> Div {
    div().flex().flex_col().gap(px(4.))
        .child(div().text_size(px(12.5)).text_color(theme::muted()).child(label.clone()))
        .child(div().px(px(8.)).py(px(4.)).rounded(px(8.)).bg(theme::page_backdrop()).border_1().border_color(theme::border_strong())
            .text_size(px(13.)).child(Input::new(input).appearance(false).xsmall().disabled(disabled).aria_label(label)))
}

fn line_input(value: &str, window: &mut Window, cx: &mut Context<Hangar>) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx).default_value(value.to_owned()))
}

impl Hangar {
    fn load_habits(&mut self, cx: &mut Context<Self>) {
        let ui = &mut self.settings_ui.memory_page.habits;
        ui.view_for = Some(self.connection);
        let seq = ui.view.start();
        self.server_get(vec!["memory".into(), "habits".into()], Vec::new(), 20, cx, move |this, result, cx| {
            let result = result.map_err(|e| if e.status == Some(404) { tr("memory_page_stats_old") } else { Hangar::fetch_failure(&e) })
                .and_then(|value| serde_json::from_value::<Habits>(value).map_err(|_| tr("invalid_response")));
            this.settings_ui.memory_page.habits.view.finish(seq, result);
            cx.notify();
        });
    }

    /// Manda a ação; `done` recebe a resposta boa, e a recusa vira aviso no pé da janela.
    fn habits_post(&mut self, body: Value, cx: &mut Context<Self>, done: impl FnOnce(&mut Self, Value, &mut Context<Self>) + 'static) {
        if std::mem::replace(&mut self.settings_ui.memory_page.habits.busy, true) { return; }
        cx.notify();
        self.memory_post(&["memory", "habits"], body, 30, cx, move |this, result, cx| {
            this.settings_ui.memory_page.habits.busy = false;
            match result {
                Ok(value) => done(this, value, cx),
                Err(error) => {
                    let text = match error.code.as_deref() {
                        Some("memory_conflict") => tr("habits_conflict"),
                        _ => Hangar::fetch_failure(&error),
                    };
                    this.memory_page_toast(text, cx);
                }
            }
            cx.notify();
        });
    }

    /// Ação que devolve a página relida.
    fn habits_act(&mut self, body: Value, toast: Option<&'static str>, cx: &mut Context<Self>) {
        self.habits_post(body, cx, move |this, value, cx| {
            let ui = &mut this.settings_ui.memory_page.habits;
            ui.view.set(serde_json::from_value(value).map_err(|_| tr("invalid_response")));
            ui.form = None;
            if let Some(key) = toast { this.memory_page_toast(tr(key), cx); }
        });
    }

    pub(super) fn render_memory_habits_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if self.settings_ui.memory_page.habits.view_for != Some(self.connection) && self.api.is_some() {
            self.settings_ui.memory_page.habits = HabitsUi::default();
            self.load_habits(cx);
        }
        let ui = &self.settings_ui.memory_page.habits;
        let data = match &ui.view.value {
            Some(Ok(data)) => data.clone(),
            Some(Err(error)) => {
                let retry = small("memory-habits-retry", Look::Plain).disabled(ui.view.loading).on_click(cx.listener(|this, _, _, cx| this.load_habits(cx)));
                return div().child(panel().p(px(20.)).child(failed(error.clone(), retry)));
            }
            None => return div().child(panel().p(px(20.)).child(div().text_size(px(13.)).text_color(theme::muted()).child(tr("loading")))),
        };
        let head = self.render_habits_head(&data, window, cx);
        let mut page = div().flex().flex_col().gap(px(16.)).child(head);
        if !data.enabled { return page; }
        let (active, watching): (Vec<&Habit>, Vec<&Habit>) = data.habits.iter().partition(|h| h.state == "active");
        let sub = tr("habits_active_sub").replace("{n}", &data.shown_max.to_string());
        page = page.child(self.render_habit_list(tr("habits_active"), sub, tr("habits_active_empty"), &active, cx));
        page = page.children(self.render_skill_card(&data, cx));
        page.child(self.render_habit_list(tr("habits_watching"), tr("habits_watching_sub"), tr("habits_watching_empty"), &watching, cx))
    }

    fn render_habits_head(&mut self, data: &Habits, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let busy = self.settings_ui.memory_page.habits.busy;
        let weak = cx.entity().downgrade();
        let switch = toggle("memory-habits-switch".into(), data.enabled, busy, tr("habits_title"), window, cx, move |on, _, cx| {
            let _ = weak.update(cx, |this, cx| this.habits_act(json!({"action": "configure", "enabled": on}), None, cx));
        });
        let warn = data.enabled && (data.capped || data.problem.is_some());
        let top = div().flex().items_center().gap(px(16.)).p(px(16.))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr("habits_title")))
                .child(div().text_size(px(12.5)).text_color(if warn { theme::danger_text() } else { theme::muted() }).whitespace_normal()
                    .child(data.status(Local::now()))))
            .child(popup::anchor(div().flex_shrink_0().child(switch), crate::tour::anchors::MEMORY_HABITS));
        // O modelo aparece também desligado: sem chave, é aqui que a pessoa troca antes de ligar.
        let card = panel().child(top).child(ruled(self.render_habits_choices(data, window, cx)));
        if data.enabled { return card; }
        let step = |n: usize, key: &str| div().flex().gap(px(10.)).text_size(px(13.)).text_color(theme::body_text())
            .child(div().w(px(14.)).flex_shrink_0().text_color(theme::faint()).child(n.to_string()))
            .child(div().flex_1().min_w_0().whitespace_normal().child(tr(key)));
        card.child(ruled(div().flex().flex_col().gap(px(6.)).p(px(16.))
            .child(step(1, "habits_how_1")).child(step(2, "habits_how_2")).child(step(3, "habits_how_3")).child(step(4, "habits_how_4"))))
    }

    fn render_habits_choices(&mut self, data: &Habits, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let busy = self.settings_ui.memory_page.habits.busy;
        let weak = cx.entity().downgrade();
        let shown = data.clone();
        let model = select("memory-habits-model", data.engine_name(), busy).dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
            let mut menu = sidebar::menu_style(menu).min_w(px(260.));
            let paid = shown.engine.kind == "openrouter";
            let own = paid && shown.engine.model.as_deref() != Some(shown.default_model.as_str());
            let options = [
                (tr("habits_model_deepseek"), json!({"kind": "openrouter", "model": shown.default_model}), paid && !own, shown.openrouter_available),
                (tr("habits_model_claude"), json!({"kind": "claude"}), shown.engine.kind == "claude", shown.claude_available),
                (tr("habits_model_writer"), json!({"kind": "writer"}), shown.engine.kind == "writer", shown.writer_available),
            ];
            for (label, engine, on, available) in options {
                let weak = weak.clone();
                menu = menu.item(PopupMenuItem::new(label).checked(on).disabled(!available).on_click(move |_, _, cx| if !on {
                    let _ = weak.update(cx, |this, cx| this.habits_act(json!({"action": "configure", "engine": engine}), None, cx));
                }));
            }
            let (weak, current) = (weak.clone(), shown.engine.model.clone().unwrap_or_default());
            menu.separator().item(PopupMenuItem::new(tr("habits_model_other")).checked(own).disabled(!shown.openrouter_available).on_click(move |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    let input = line_input(&current, window, cx);
                    this.settings_ui.memory_page.habits.form = Some(Form::Model(input));
                    cx.notify();
                });
            }))
        });
        let cell = |label: String, control: AnyElement| div().flex_1().min_w_0().flex().flex_col().items_start().gap(px(5.))
            .child(div().text_size(px(12.5)).text_color(theme::muted()).child(label)).child(control);
        let mut cells = vec![cell(tr("habits_model"), model.into_any_element())];
        // Conta de assinatura não gasta em dólar: teto e gasto só existem na OpenRouter.
        if data.engine.kind == "openrouter" {
            let (weak, current) = (cx.entity().downgrade(), data.month_cap_usd.unwrap_or(0.));
            let cap = select("memory-habits-cap", cap_name(current), busy).dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                CAPS.iter().fold(sidebar::menu_style(menu).min_w(px(140.)), |menu, cap| {
                    let (weak, cap) = (weak.clone(), *cap);
                    menu.item(PopupMenuItem::new(cap_name(cap)).checked(cap == current).on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |this, cx| this.habits_act(json!({"action": "configure", "month_cap_usd": cap}), None, cx));
                    }))
                })
            });
            cells.push(cell(tr("habits_cap"), cap.into_any_element()));
            let spent = div().w_full().pt(px(8.)).children(data.month_cap_usd.map(|cap| bar((data.month_usd / cap) as f32)));
            cells.push(cell(tr("habits_spent").replace("{valor}", &usd(data.month_usd)), spent.into_any_element()));
        }
        let row = div().flex().gap(px(16.)).px(px(16.)).py(px(12.)).when(stacked(window), |el| el.flex_col()).children(cells);
        let missing = (data.engine.kind == "openrouter" && !data.openrouter_available).then(|| div().px(px(16.)).pb(px(12.)).text_size(px(12.5))
            .text_color(theme::muted()).whitespace_normal().child(tr("memory_page_sum_openrouter_off")));
        let form = match &self.settings_ui.memory_page.habits.form {
            Some(Form::Model(input)) => {
                let value = input.clone();
                Some(div().flex().flex_col().gap(px(10.)).px(px(16.)).pb(px(14.))
                    .child(field(input, tr("habits_model_id"), busy))
                    .child(self.habit_form_buttons(tr("habits_save"), cx, move |this, cx| {
                        let model = value.read(cx).value().trim().to_owned();
                        if !model.is_empty() { this.habits_act(json!({"action": "configure", "engine": {"kind": "openrouter", "model": model}}), None, cx); }
                    })))
            }
            _ => None,
        };
        div().flex().flex_col().child(row).children(missing).children(form)
    }

    fn habit_form_buttons(&self, save: String, cx: &mut Context<Self>, go: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> Div {
        let busy = self.settings_ui.memory_page.habits.busy;
        div().flex().gap(px(8.))
            .child(small("memory-habits-save", Look::Primary).disabled(busy).child(save).on_click(cx.listener(move |this, _, _, cx| go(this, cx))))
            .child(small("memory-habits-cancel", Look::Plain).disabled(busy).child(tr("cancel")).on_click(cx.listener(|this, _, _, cx| {
                this.settings_ui.memory_page.habits.form = None;
                cx.notify();
            })))
    }

    fn render_habit_list(&self, title: String, sub: String, empty: String, habits: &[&Habit], cx: &mut Context<Self>) -> Div {
        let card = panel().child(panel_head(title, Some(sub), None));
        if habits.is_empty() {
            return card.child(ruled(div().px(px(16.)).py(px(14.)).text_size(px(13.)).text_color(theme::faint()).whitespace_normal().child(empty)));
        }
        card.children(habits.iter().map(|habit| ruled(self.render_habit(habit, cx))))
    }

    fn render_habit(&self, habit: &Habit, cx: &mut Context<Self>) -> Div {
        let key = (habit.place.clone(), habit.id.clone());
        let ui = &self.settings_ui.memory_page.habits;
        let open = ui.open.as_ref() == Some(&key);
        let active = habit.state == "active";
        let percent = format!("{}%", (habit.confidence * 100.).round());
        let color = if active { theme::success() } else { theme::warning() };
        let meter = div().w(px(108.)).flex_shrink_0().flex().items_center().gap(px(9.))
            .child(div().flex_1().h(px(5.)).rounded_full().bg(s3()).overflow_hidden()
                .child(div().h_full().w(relative(habit.confidence.clamp(0., 1.) as f32)).rounded_full().bg(color)))
            .child(div().w(px(32.)).text_size(px(12.)).text_color(theme::muted()).child(percent.clone()));
        let spoken = format!("{}. {}. {}", habit.text, habit.trigger, tr("habits_confidence").replace("{n}", &percent));
        let toggle_key = key.clone();
        let row = Button::new(SharedString::from(format!("memory-habit-{}-{}", habit.place, habit.id)))
            .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
            .w_full().h_auto().rounded(px(0.)).px(px(16.)).py(px(11.)).accessibility_label(spoken).aria_expanded(open)
            .child(div().w_full().flex().items_center().gap(px(16.))
                .child(div().flex_1().min_w_0().flex().flex_col().items_start()
                    .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).whitespace_normal().child(habit.text.clone()))
                    .child(div().text_size(px(12.5)).font_weight(FontWeight::NORMAL).text_color(theme::muted()).whitespace_normal()
                        .child(format!("{} · {}", habit.trigger, place_name(habit.project.as_deref())))))
                .child(meter)
                .child(svg_icon(ICON_CHEVRON, 10., theme::muted())))
            .on_click(cx.listener(move |this, _, _, cx| {
                let ui = &mut this.settings_ui.memory_page.habits;
                ui.open = (ui.open.as_ref() != Some(&toggle_key)).then(|| toggle_key.clone());
                if matches!(ui.form, Some(Form::Edit { .. })) { ui.form = None; }
                cx.notify();
            }));
        let detail = open.then(|| self.render_habit_detail(habit, cx));
        div().flex().flex_col().child(row).children(detail)
    }

    fn render_habit_detail(&self, habit: &Habit, cx: &mut Context<Self>) -> Div {
        let ui = &self.settings_ui.memory_page.habits;
        let busy = ui.busy;
        let base = div().flex().flex_col().gap(px(10.)).px(px(16.)).pb(px(14.));
        if let Some(Form::Edit { place, id, trigger, text }) = &ui.form && (place, id) == (&habit.place, &habit.id) {
            let (when, what, place, id) = (trigger.clone(), text.clone(), place.clone(), id.clone());
            return base.child(field(trigger, tr("habits_field_trigger"), busy)).child(field(text, tr("habits_field_text"), busy))
                .child(self.habit_form_buttons(tr("habits_save"), cx, move |this, cx| {
                    let (trigger, text) = (when.read(cx).value().trim().to_owned(), what.read(cx).value().trim().to_owned());
                    if trigger.is_empty() || text.is_empty() { return; }
                    this.habits_act(json!({"action": "edit", "place": place, "id": id, "trigger": trigger, "text": text}), None, cx);
                }));
        }
        let act = |name: &'static str, label: &'static str, toast: Option<&'static str>, cx: &mut Context<Self>| {
            let body = json!({"action": name, "place": habit.place, "id": habit.id});
            small(SharedString::from(format!("memory-habit-{name}")), Look::Plain).disabled(busy).child(tr(label))
                .on_click(cx.listener(move |this, _, _, cx| this.habits_act(body.clone(), toast, cx)))
        };
        let editing = habit.clone();
        let edit = small("memory-habit-edit", Look::Plain).disabled(busy).child(tr("habits_edit")).on_click(cx.listener(move |this, _, window, cx| {
            let (trigger, text) = (line_input(&editing.trigger, window, cx), line_input(&editing.text, window, cx));
            this.settings_ui.memory_page.habits.form = Some(Form::Edit { place: editing.place.clone(), id: editing.id.clone(), trigger, text });
            cx.notify();
        }));
        let approve = (habit.state != "active").then(|| act("approve", "habits_approve", Some("habits_approved"), cx));
        let everywhere = habit.project.is_some().then(|| act("everywhere", "habits_use_everywhere", Some("habits_used_everywhere"), cx));
        let delete = act("delete", "habits_delete", Some("habits_deleted"), cx).text_color(theme::danger_text());
        base.child(div().flex().flex_col().gap(px(2.)).children(evidence(habit, Local::now()).into_iter()
                .map(|line| div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(line))))
            .child(div().flex().flex_wrap().gap(px(8.)).child(edit).children(approve).children(everywhere).child(delete))
    }

    /// Hábitos parecidos que valem: o rascunho da skill abre no próprio cartão e só é gravado por quem o leu.
    fn render_skill_card(&self, data: &Habits, cx: &mut Context<Self>) -> Option<Div> {
        let ui = &self.settings_ui.memory_page.habits;
        if let Some(Form::Skill { place, ids, name, content }) = &ui.form {
            let (place, ids, skill, body) = (place.clone(), ids.clone(), name.clone(), content.clone());
            return Some(panel().child(panel_head(tr("habits_skill_title"), Some(tr("habits_skill_sub")), None))
                .child(ruled(div().flex().flex_col().gap(px(10.)).p(px(16.))
                    .child(field(name, tr("habits_skill_name"), ui.busy))
                    .child(div().p(px(8.)).rounded(px(8.)).bg(theme::page_backdrop()).border_1().border_color(theme::border_strong()).text_size(px(13.))
                        .child(Textarea::new(content).appearance(false).aria_label(tr("habits_skill_content"))))
                    .child(self.habit_form_buttons(tr("habits_skill_save"), cx, move |this, cx| {
                        let request = json!({"action": "skill_save", "place": place, "ids": ids, "name": skill.read(cx).value().trim(),
                            "content": body.read(cx).value().to_string()});
                        this.habits_post(request, cx, |this, value, cx| {
                            this.settings_ui.memory_page.habits.form = None;
                            this.memory_page_toast(tr("habits_skill_saved").replace("{caminho}", value["path"].as_str().unwrap_or_default()), cx);
                            this.load_habits(cx);
                        });
                    })))));
        }
        let group = data.groups.first()?;
        let request = json!({"action": "skill_draft", "place": group.place, "ids": group.ids});
        let (place, ids) = (group.place.clone(), group.ids.clone());
        let open = quiet("memory-habits-skill", tr("habits_skill_draft")).disabled(ui.busy).on_click(cx.listener(move |this, _, window, cx| {
            let handle = window.window_handle();
            let (place, ids) = (place.clone(), ids.clone());
            this.habits_post(request.clone(), cx, move |_, value, cx| {
                let Ok(draft) = serde_json::from_value::<Draft>(value) else { return };
                let owner = cx.entity().downgrade();
                // O campo precisa da janela, que a resposta do servidor não traz.
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, cx| owner.update(cx, |this, cx| {
                        let name = line_input(&draft.name, window, cx);
                        let content = cx.new(|cx| TextareaState::new(window, cx).auto_grow(8, 20).default_value(draft.content));
                        this.settings_ui.memory_page.habits.form = Some(Form::Skill { place, ids, name, content });
                        cx.notify();
                    }));
                });
            });
        }));
        let text = tr("habits_skill_offer").replace("{n}", &group.ids.len().to_string()).replace("{lugar}", &place_name(group.project.as_deref()));
        Some(panel().child(div().flex().items_center().gap(px(16.)).p(px(16.))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).whitespace_normal().child(text))
                .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(tr("habits_skill_sub"))))
            .child(open)))
    }
}

#[cfg(test)]
mod tests {
    use super::{Habits, evidence};
    use chrono::{DateTime, Local, TimeZone};
    use serde_json::{Value, json};

    fn noon() -> DateTime<Local> { Local.with_ymd_and_hms(2026, 12, 24, 12, 0, 0).unwrap() }

    fn page(change: Value) -> Habits {
        let mut base = json!({
            "enabled": true, "engine": {"kind": "openrouter", "model": "m/flash"}, "default_model": "m/flash", "month_cap_usd": 5.0, "month_usd": 1.1,
            "capped": false, "openrouter_available": true, "claude_available": true, "writer_available": false, "last_at": null, "problem": null,
            "shown_max": 6, "groups": [], "habits": [{"place": "global", "project": null, "id": "a", "trigger": "ao testar", "text": "rodar pnpm",
                "state": "active", "confidence": 0.85, "count": 12, "sessions": 5, "quote": "usa pnpm", "last_seen": 0, "delivered": 3, "other_projects": 0}]
        });
        for (key, value) in change.as_object().unwrap() { base[key] = value.clone(); }
        serde_json::from_value(base).unwrap()
    }

    #[test]
    fn the_status_says_first_what_stopped_the_learning() {
        crate::i18n::english_in_this_thread(false);
        let texts = [json!({"enabled": false}), json!({"capped": true, "problem": "provider"}), json!({"problem": "provider"}), json!({}), json!({"last_at": 1})]
            .map(|change| page(change).status(noon()));
        assert_eq!(texts.iter().collect::<std::collections::HashSet<_>>().len(), texts.len(), "{texts:?}");
        assert_eq!(page(json!({"enabled": false})).tab_count(), None);
        assert_eq!(page(json!({})).tab_count().as_deref(), Some("1"));
    }

    #[test]
    fn the_evidence_shows_what_the_person_said_and_the_use() {
        crate::i18n::english_in_this_thread(false);
        let lines = evidence(&page(json!({})).habits[0], noon()).join("\n");
        assert!(lines.contains("12") && lines.contains("usa pnpm") && lines.contains('3'), "{lines}");
    }
}
