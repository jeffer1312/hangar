//! Barra única de status no rodapé da conversa com gaveta sob demanda (Passos ou Agentes).
//! Substitui o empilhamento de cartões de tarefas, linha "Trabalhando", subagentes fixados e faixa
//! do mod por uma linha compacta acima do compositor, abrindo no máximo uma gaveta por vez.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use gpui_kit::component::tooltip::Tooltip;

use crate::conversation::{Task, TaskStatus};

use super::rows::counted;
use super::*;

/// Qual gaveta está aberta acima da barra única de status.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum FooterDrawer {
    #[default]
    None,
    Steps,
    Agents,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StepsSummary {
    done: usize,
    total: usize,
    left: usize,
    has_error: bool,
    label: String,
}

struct FooterTaskList {
    row_key: String,
    title: Option<String>,
    note: Option<(String, bool)>,
    status_error: bool,
    tasks: Vec<Task>,
}

struct RunningAgentEntry {
    event_id: String,
    request: (Option<String>, String),
    name: String,
    description: String,
    model: Option<String>,
    waiting: bool,
    state_note: Option<String>,
    elapsed: Option<Duration>,
    timer_live: bool,
}

struct StatusBarView<'a> {
    task_lists: &'a [FooterTaskList],
    running_agents: &'a [RunningAgentEntry],
    working_live: bool,
    active_drawer: FooterDrawer,
    band_inner: Option<AnyElement>,
    max_height: f32,
}

impl Hangar {
    /// A barra única do rodapé está em cena (passos, subagentes ou faixa do mod): mantém a mesma
    /// moldura e altura tanto trabalhando quanto parado, sem injetar linha de turno na conversa.
    pub(super) fn footer_bar_shown(&self) -> bool {
        let readable = self.selected.as_ref().is_some_and(|s| s.readable());
        should_show_bar(
            self.footer_has_tasks(),
            self.footer_has_running_agents(),
            self.footer_has_visible_band(readable),
        )
    }

    /// A linha de "Trabalhando" da conversa é absorvida pela barra única quando a barra já está em cena.
    pub(super) fn working_in_footer_bar(&self) -> bool {
        self.chat.state.state == "working" && self.footer_bar_shown()
    }

    /// Redesenha `Area::Bottom` sempre que os dados exibidos na barra única ou na gaveta mudam.
    pub(super) fn sync_footer_dock(&mut self, cx: &mut Context<Self>) {
        if self.in_tab_preview {
            return;
        }
        let next_hash = self.footer_dock_hash();
        if next_hash != self.footer_dock_hash {
            self.footer_dock_hash = next_hash;
            self.redraw(panes::Area::Bottom, cx);
        }
    }

    /// Renderiza a gaveta aberta (se houver) e a barra única do rodapé (passos, subagentes ou faixa do mod).
    pub(super) fn render_footer_dock(
        &mut self,
        readable: bool,
        max_height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let promote_tasks = appearance::get().task_list;
        let task_lists = self.collect_footer_task_lists(promote_tasks);
        let running_agents = self.collect_running_agents();
        let working_live = self.chat.state.state == "working";
        let has_band = self.footer_has_visible_band(readable);

        if !should_show_bar(!task_lists.is_empty(), !running_agents.is_empty(), has_band) {
            return Vec::new();
        }

        // Não muta `footer_drawer` durante `render`: no quadro de carregamento ou em prévia de aba
        // as listas ainda podem estar vazias; `effective_drawer` decide o desenho atual sem apagar a escolha.
        let active_drawer = effective_drawer(
            self.footer_drawer_state(),
            !task_lists.is_empty(),
            !running_agents.is_empty(),
        );
        let drawer = match active_drawer {
            FooterDrawer::None => None,
            FooterDrawer::Steps => {
                Some(self.render_steps_drawer(&task_lists, max_height, window, cx))
            }
            FooterDrawer::Agents => {
                Some(self.render_agents_drawer(&running_agents, max_height, cx))
            }
        };

        let band_inner = readable
            .then(|| {
                crate::plugin_ui::band_content(
                    &self.plugin_band,
                    &self.plugin_view(cx),
                    promote_tasks,
                )
            })
            .flatten();

        let bar = self.render_status_bar(
            StatusBarView {
                task_lists: &task_lists,
                running_agents: &running_agents,
                working_live,
                active_drawer,
                band_inner,
                max_height,
            },
            cx,
        );

        let mut out = Vec::with_capacity(2);
        if let Some(drawer) = drawer {
            out.push(in_column_with(drawer, true).into_any_element());
        }
        out.push(
            in_column_with(bar, true)
                .min_h(px(BAND_MIN_HEIGHT))
                .into_any_element(),
        );
        out
    }

    fn footer_has_tasks(&self) -> bool {
        self.trailing_active_tasks().is_some()
            || (appearance::get().task_list && self.plugin_tasks.iter().any(plugin_list_in_bar))
    }

    fn footer_has_running_agents(&self) -> bool {
        self.footer_agents().next().is_some()
    }

    /// Os subagentes que a gaveta Agentes lista, com o evento e o pedido de cada um: a pílula, a gaveta e a conta da
    /// conversa aberta saem desta mesma lista.
    fn footer_agents(&self) -> impl Iterator<Item = (&conversation::AgentRun, &ChatEvent, (Option<String>, String))> + '_ {
        self.conversation.running_agents().filter(|agent| self.footer_agent_pinned(agent)).filter_map(|agent| {
            let call = self.chat.events.get(agent.call)?;
            Some((agent, call, super::activity::agent_request(call)?))
        })
    }

    fn footer_agent_pinned(&self, agent: &conversation::AgentRun) -> bool {
        if self.in_tab_preview {
            super::activity::pinned_running(
                self.provider().0 == "codex",
                agent,
                &[],
                self.chat.state.codex_subagents.as_ref(),
                false,
            )
        } else {
            self.subagent_pin_running(agent)
        }
    }

    /// Conta uma vez por desenho (da raiz ou de uma área) os subagentes rodando na conversa aberta e o começo (época) do
    /// mais antigo: os da gaveta Agentes e os do disco sem cartão nela, a mesma conta do servidor e do app. Linhas, abas e
    /// trilho só leem o resultado. `None` enquanto a conversa não carregou.
    pub(super) fn refresh_open_subagents(&mut self) {
        if !self.history_installed { self.open_subagents = None; return; }
        let mut starts: Vec<Option<f64>> = self.footer_agents()
            .map(|(agent, _, _)| if self.in_tab_preview { agent.started_at } else { self.agent_started_at(agent) }).collect();
        // A prévia da aba não tem a lista do disco dela.
        if !self.in_tab_preview { starts.extend(self.subagent_starts_apart(self.footer_agents().map(|(agent, _, _)| agent))); }
        // Sem o começo de algum, o mais antigo é desconhecido: o mesmo corte do servidor no campo da lista.
        let since = starts.iter().copied().collect::<Option<Vec<f64>>>().and_then(|all| all.into_iter().reduce(f64::min));
        self.open_subagents = Some((starts.len(), since));
    }

    /// Reconta fora do desenho e, se mudou, redesenha quem a lê fora da conversa: a linha, as abas e o trilho (Nav), a
    /// pílula do rodapé e a do cabeçalho, da raiz. Guardadas, essas áreas mostrariam a conta anterior.
    pub(super) fn sync_open_subagents(&mut self, cx: &mut Context<Self>) {
        let before = self.open_subagents;
        self.refresh_open_subagents();
        if self.open_subagents != before { self.notify_areas(panes::AreaSet::NAV | panes::AreaSet::BOTTOM, cx); }
    }

    /// Subagentes de uma linha. Na sessão aberta com a conversa carregada vale o que a gaveta lista; nas outras, e na
    /// aberta enquanto a conversa carrega, o campo da lista. Sem misturar as duas: a linha mostraria um agente que a
    /// gaveta não tem. Morta não tem nenhum, mesmo com o fim de algum perdido.
    pub(super) fn subagents_of(&self, target: &super::sidebar::Target, session: &SessionInfo) -> (usize, Option<f64>) {
        if session.state == "dead" { return (0, None); }
        match self.open_subagents.filter(|_| self.selected_target().as_ref() == Some(target)) {
            Some(open) => open,
            None => (session.subagents_running as usize, session.subagents_since),
        }
    }

    /// Subagentes da sessão aberta que a gaveta Agentes lista, para a pílula do cabeçalho e o tempo da do rodapé: o
    /// clique na pílula sempre abre algo.
    pub(super) fn selected_subagents(&self) -> (usize, Option<f64>) {
        if self.selected.as_ref().is_none_or(|session| session.state == "dead") { return (0, None); }
        self.open_subagents.unwrap_or_default()
    }

    /// A gaveta Agentes, quando lista algum; só com subagentes sem cartão na conversa, a aba Atividade, que os lista. A
    /// gaveta vazia não é gravada: a escolha guardada a abriria sozinha quando o próximo aparecesse.
    pub(super) fn open_agents_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.footer_has_running_agents() { self.set_footer_drawer(FooterDrawer::Agents, cx); } else { self.open_activity(window, cx); }
    }

    fn footer_has_visible_band(&self, readable: bool) -> bool {
        readable
            && crate::plugin_ui::shown_band(&self.plugin_band, appearance::get().task_list,
                &crate::plugin_ui::replaced_strips(&self.plugin_context_cards))
                .is_some()
    }

    fn render_steps_drawer(
        &mut self,
        lists: &[FooterTaskList],
        max_height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let drawer_cap = (max_height * 0.65).max(160.).min(max_height);
        let mut sections = Vec::with_capacity(lists.len());
        for (idx, list) in lists.iter().enumerate() {
            let header = self.render_steps_section_header(idx, list);
            let grid = (!list.tasks.is_empty())
                .then(|| self.render_task_steps_grid(&list.row_key, &list.tasks, window, cx));
            sections.push(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .when(idx > 0, |el| {
                        el.pt(px(8.)).border_t_1().border_color(theme::border())
                    })
                    .child(header)
                    .children(grid),
            );
        }
        drawer_frame(drawer_cap)
            .children(sections)
            .into_any_element()
    }

    fn render_steps_section_header(
        &self,
        idx: usize,
        list: &FooterTaskList,
    ) -> AnyElement {
        let done = list
            .tasks
            .iter()
            .filter(|t| matches!(t.status, TaskStatus::Completed | TaskStatus::Skipped))
            .count();
        let left = list.tasks.len().saturating_sub(done);
        let count_label = if left == 0 {
            tr("tasks_all_done")
        } else {
            counted("tasks_left", left)
        };
        let ring_color =
            if list.status_error || list.tasks.iter().any(|t| t.status == TaskStatus::Failed) {
                theme::warning()
            } else if left == 0 {
                theme::success()
            } else {
                theme::accent()
            };
        let heading =
            steps_section_heading(list.title.as_deref(), &count_label, list.note.as_ref());
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(rows::steps_progress_ring(
                format!("footer-drawer-ring-{idx}"),
                15.,
                ring_color,
                done,
                list.tasks.len(),
            ))
            .child(heading)
            .into_any_element()
    }

    fn render_agents_drawer(
        &self,
        agents: &[RunningAgentEntry],
        max_height: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let drawer_cap = (max_height * 0.65).max(160.).min(max_height);
        let header = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(chrome::small_icon(IconName::Bot, 14., theme::muted()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text())
                    .child(counted("footer_agents_running", agents.len())),
            );

        let rows = agents
            .iter()
            .map(|agent| self.render_agent_drawer_row(agent, cx));

        drawer_frame(drawer_cap)
            .child(header)
            .child(div().w_full().flex().flex_col().gap(px(4.)).children(rows))
            .into_any_element()
    }

    /// Texto da linha do subagente: com o brilho enquanto ele roda, parado na `color` nos outros casos.
    fn agent_row_text(&self, live: bool, key: String, text: String, weight: FontWeight, color: Hsla) -> AnyElement {
        if live { return self.styled_shimmer_slot(panes::Area::Bottom, key, text, chrome::ShimmerStyle::plain(12., weight)); }
        div().min_w_0().truncate().text_size(px(12.)).font_weight(weight).text_color(color).child(text).into_any_element()
    }

    fn render_agent_drawer_row(
        &self,
        agent: &RunningAgentEntry,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let preview = self.in_tab_preview;
        let mark = self.agent_row_mark(agent, preview);
        let status = self.agent_row_status(agent, preview);
        // A gaveta só lista quem roda; o de fundo não liga o relógio vivo, então o brilho não depende dele.
        let live = !agent.waiting && !preview;

        let left = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(mark)
            .child(div().flex_shrink_0().child(self.agent_row_text(live, format!("footer-agent-name-{}", agent.event_id),
                agent.name.clone(), FontWeight::SEMIBOLD, theme::text())))
            .when(!agent.description.is_empty(), |el| {
                el.child(div().flex_1().min_w_0().child(self.agent_row_text(live, format!("footer-agent-text-{}", agent.event_id),
                    agent.description.clone(), FontWeight::NORMAL, theme::muted())))
            });

        let right = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .children(status)
            .when_some(agent.model.as_ref(), |el, model| {
                el.child(
                    div()
                        .font_family(theme::MONO)
                        .text_size(px(11.))
                        .text_color(theme::faint())
                        .child(model.clone()),
                )
            })
            .when(!preview, |el| {
                el.child(chrome::small_icon(
                    IconName::ExternalLink,
                    11.,
                    theme::faint(),
                ))
            });

        let base = div()
            .id(SharedString::from(format!(
                "footer-agent-row-{}",
                agent.event_id
            )))
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .px(px(8.))
            .py(px(6.))
            .rounded(px(7.))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .child(left)
            .child(right);

        if preview {
            base.into_any_element()
        } else {
            let request = agent.request.clone();
            let open_tip = tr_shared("tool_abrir_agente", &[]);
            base.cursor_pointer()
                .hover(|el| el.border_color(theme::accent()).bg(theme::hover()))
                .tooltip(move |window, cx| Tooltip::new(open_tip.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| this.open_agent(request.clone(), cx)))
                .into_any_element()
        }
    }

    fn agent_row_mark(&self, agent: &RunningAgentEntry, preview: bool) -> AnyElement {
        if agent.waiting {
            chrome::small_icon(IconName::Hourglass, 12., theme::muted()).into_any_element()
        } else if !agent.timer_live || preview {
            div()
                .size(px(12.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(div().size(px(6.)).rounded_full().bg(theme::accent()))
                .into_any_element()
        } else {
            self.working_mark_slot(
                panes::Area::Bottom,
                format!("footer-agent-mark-{}", agent.event_id),
                12.,
                theme::accent(),
            )
        }
    }

    fn agent_row_status(&self, agent: &RunningAgentEntry, preview: bool) -> Option<AnyElement> {
        if agent.waiting {
            return Some(
                div()
                    .flex_shrink_0()
                    .text_size(px(11.))
                    .text_color(theme::muted())
                    .child(super::activity::web("tool_agente_esperando"))
                    .into_any_element(),
            );
        }
        if let Some(note) = &agent.state_note {
            return Some(
                div()
                    .flex_shrink_0()
                    .text_size(px(11.))
                    .text_color(theme::muted())
                    .child(note.clone())
                    .into_any_element(),
            );
        }
        let elapsed = agent.elapsed?;
        if agent.timer_live && !preview {
            let since = Instant::now().checked_sub(elapsed)?;
            Some(
                div()
                    .h(px(16.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .child(self.elapsed_slot(
                        panes::Area::Bottom,
                        format!("footer-agent-elapsed-{}", agent.event_id),
                        since,
                        None,
                    ))
                    .into_any_element(),
            )
        } else {
            Some(
                div()
                    .flex_shrink_0()
                    .font_family(theme::MONO)
                    .text_size(px(11.))
                    .text_color(theme::muted())
                    .child(chrome::format_elapsed(elapsed))
                    .into_any_element(),
            )
        }
    }

    fn render_status_bar(&self, view: StatusBarView<'_>, cx: &mut Context<Self>) -> AnyElement {
        let working_el = view.working_live.then(|| self.render_bar_working());
        let steps_pill = summarize_steps(view.task_lists)
            .map(|summary| self.render_steps_pill(summary, chip_open(view.active_drawer, FooterDrawer::Steps), cx));
        let agents_pill = (!view.running_agents.is_empty()).then(|| {
            self.render_agents_pill(
                view.running_agents,
                chip_open(view.active_drawer, FooterDrawer::Agents),
                view.working_live,
                cx,
            )
        });
        // Sessão parada com subagente rodando: a linha corre na base da barra, avisando que ainda há trabalho.
        // Pintada fora da view guardada, como os segundos: o brilho correndo não redesenha a faixa de baixo.
        let background = (!view.running_agents.is_empty() && !view.working_live && !self.in_tab_preview).then(|| {
            div().absolute().left(px(12.)).right(px(12.)).bottom_0().h(px(2.))
                .child(self.slide_bar_slot(panes::Area::Bottom, "footer-bar-subagents-line", theme::accent()))
        });
        let band_el = view.band_inner.map(|inner| {
            div()
                .id("plg-band")
                .flex_1()
                .min_w(px(200.))
                .max_w_full()
                .min_h_0()
                .max_h(px(view.max_height))
                .overflow_x_hidden()
                .overflow_y_scroll()
                .child(inner)
        });

        div()
            .id("footer-status-bar")
            .relative()
            .w_full()
            .min_h_0()
            .flex_shrink(1.)
            .max_h(px(view.max_height))
            .overflow_x_hidden()
            .overflow_y_scroll()
            .mb(px(4.))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(12.))
            .border_1()
            .border_color(theme::border())
            .bg(theme::boxed())
            .font_family(theme::ui_font())
            .text_size(px(12.5))
            .line_height(px(18.))
            .text_color(theme::text())
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(6.))
            .gap_y(px(5.))
            // Lugares fixos: tarefas e agentes à esquerda, com largura que não muda com o texto; o tempo encostado à
            // direita, num lugar guardado mesmo vazio. Um chip que aparece, some ou troca de texto não empurra os outros.
            .children(steps_pill)
            .children(agents_pill)
            .children(band_el)
            .child(div().ml_auto().flex_shrink_0().min_w(px(WORKING_SLOT_W)).h(px(24.)).flex().items_center().justify_end().children(working_el))
            .children(background)
            .into_any_element()
    }

    fn render_bar_working(&self) -> AnyElement {
        let preview = self.in_tab_preview;
        let verb = working_verb(self.chat.state.label.as_deref());
        let tokens = working_tokens(self.chat.state.label.as_deref());
        let tip = match tokens {
            Some(tokens) => format!("{verb} · {tokens}"),
            None => verb,
        };
        let mark = if preview {
            div()
                .size(px(13.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(div().size(px(6.5)).rounded_full().bg(theme::accent()))
                .into_any_element()
        } else {
            self.working_mark_slot(
                panes::Area::Bottom,
                "footer-bar-working",
                13.,
                theme::accent(),
            )
        };
        let since = self.turn_start().filter(|_| !preview);
        div()
            .id("footer-bar-working-wrap")
            .h(px(24.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(5.))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .child(mark)
            .when_some(since, |el, since| {
                el.child(
                    div()
                        .h(px(18.))
                        .flex()
                        .items_center()
                        .child(self.elapsed_slot(
                            panes::Area::Bottom,
                            "footer-bar-elapsed",
                            since,
                            None,
                        )),
                )
            })
            .into_any_element()
    }

    fn render_steps_pill(
        &self,
        summary: StepsSummary,
        open: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        let ring_color = if summary.has_error {
            theme::warning()
        } else if summary.left == 0 {
            theme::success()
        } else {
            theme::accent()
        };
        let text = format!("{}/{} · {}", summary.done, summary.total, summary.label);
        let toggle_tip = tr("footer_steps_toggle");
        let chevron_color = if open { theme::accent_text() } else { theme::muted() };
        bar_pill("footer-bar-steps", open, cx)
            .w(px(STEPS_PILL_W))
            .max_w_full()
            .tooltip(toggle_tip.clone())
            .accessibility_label(format!("{text} ({toggle_tip})"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_footer_drawer(FooterDrawer::Steps, cx);
            }))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .min_w_0()
                    .child(rows::steps_progress_ring(
                        "footer-bar-steps-ring",
                        13.,
                        ring_color,
                        summary.done,
                        summary.total,
                    ))
                    .child(div().flex_1().min_w_0().truncate().text_left().child(text))
                    .child(chrome::small_icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 11., chevron_color)),
            )
    }

    /// Parada, a pílula diz que os subagentes seguem em segundo plano; trabalhando, a marca do turno já diz, e ela fica
    /// curta. Ao lado, há quanto tempo roda o mais antigo.
    fn render_agents_pill(&self, agents: &[RunningAgentEntry], open: bool, working: bool, cx: &mut Context<Self>) -> Button {
        let count = agents.len();
        let label = if working { chrome::subagents_label(count) }
            else if count == 1 { tr_shared("subagents_background_one", &[]) }
            else { tr_shared("subagents_background", &[("count", &count.to_string())]) };
        let oldest = (!self.in_tab_preview).then(|| self.selected_subagents().1).flatten().and_then(super::activity::since_wall);
        let toggle_tip = tr("footer_agents_toggle");
        let icon_color = if open {
            theme::accent_text()
        } else {
            theme::muted()
        };
        bar_pill("footer-bar-agents", open, cx)
            .min_w(px(AGENTS_PILL_MIN_W))
            .tooltip(toggle_tip.clone())
            .accessibility_label(format!("{label} ({toggle_tip})"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_footer_drawer(FooterDrawer::Agents, cx);
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    // A pílula só existe com agente rodando: a antena balança enquanto ela está à vista.
                    .child(chrome::BotMark::new("footer-bar-agents-bot", 13., icon_color))
                    .child(label)
                    .when_some(oldest, |el, since| el.child(div().h(px(18.)).flex().items_center()
                        .child(self.elapsed_slot(panes::Area::Bottom, "footer-bar-agents-elapsed", since, None))))
                    .child(chrome::small_icon(
                        if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        },
                        11.,
                        icon_color,
                    )),
            )
    }

    fn collect_footer_task_lists(&self, promote_tasks: bool) -> Vec<FooterTaskList> {
        let mut lists = Vec::new();
        if let Some((task_id, tasks)) = self.trailing_active_tasks() {
            lists.push(FooterTaskList {
                row_key: task_id.to_owned(),
                title: None,
                note: None,
                status_error: false,
                tasks: tasks.to_vec(),
            });
        }
        if promote_tasks {
            for list in self.plugin_tasks.iter().filter(|list| plugin_list_in_bar(list)) {
                lists.push(FooterTaskList {
                    row_key: format!("{PLUGIN_TASKS}{}", list.id),
                    title: (!list.title.is_empty()).then(|| list.title.clone()),
                    note: list
                        .note
                        .as_deref()
                        .map(|n| (n.to_owned(), list.is_alert())),
                    status_error: list.is_error(),
                    tasks: list.tasks.clone(),
                });
            }
        }
        lists
    }

    fn collect_running_agents(&self) -> Vec<RunningAgentEntry> {
        let now = chrono::Utc::now().timestamp_millis() as f64 / 1000.;
        let preview = self.in_tab_preview;
        let mut out = Vec::new();
        for (agent, call, request) in self.footer_agents() {
            let input = |field: &str| {
                call.tool_input
                    .as_ref()
                    .and_then(|v| v.get(field))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            };
            let name = input("subagent_type")
                .or_else(|| input("agent_type"))
                .unwrap_or_else(|| conversation::tool_display_name("Agent"));
            let (model, run, state_note) = if preview {
                (input("model"), None, None)
            } else {
                (
                    self.agent_card_model(agent.call, input("model")),
                    self.effective_agent(agent.call),
                    self.codex_agent_state_note(agent.call),
                )
            };
            let waiting = run.as_ref().is_some_and(|r| r.waiting) || agent.waiting;
            let timer_live = !waiting && run.as_ref().map_or(agent.running, |r| r.running);
            let elapsed = (!waiting && state_note.is_none())
                .then(|| {
                    run.as_ref()
                        .and_then(|r| r.elapsed(now))
                        .or_else(|| agent.elapsed(now))
                })
                .flatten();
            out.push(RunningAgentEntry {
                event_id: call.id.clone(),
                request,
                name,
                description: agent.description.clone(),
                model,
                waiting,
                state_note,
                elapsed,
                timer_live,
            });
        }
        out
    }

    fn footer_dock_hash(&self) -> u64 {
        let readable = self.selected.as_ref().is_some_and(|s| s.readable());
        let promote_tasks = appearance::get().task_list;
        let working_live = self.chat.state.state == "working";
        let has_band = self.footer_has_visible_band(readable);

        let mut h = DefaultHasher::new();
        readable.hash(&mut h);
        working_live.hash(&mut h);
        self.chat.state.label.hash(&mut h);
        has_band.hash(&mut h);
        if let Some((id, tasks)) = self.trailing_active_tasks() {
            id.hash(&mut h);
            tasks.len().hash(&mut h);
            for task in tasks {
                hash_task(task, &mut h);
            }
        }
        if promote_tasks {
            self.plugin_tasks.len().hash(&mut h);
            for list in &self.plugin_tasks {
                list.id.hash(&mut h);
                list.title.hash(&mut h);
                list.note.hash(&mut h);
                list.is_error().hash(&mut h);
                list.is_alert().hash(&mut h);
                for task in &list.tasks {
                    hash_task(task, &mut h);
                }
            }
        }
        for agent in self
            .conversation
            .running_agents()
            .filter(|agent| self.footer_agent_pinned(agent))
        {
            if let Some(call) = self.chat.events.get(agent.call) {
                let asked = call
                    .tool_input
                    .as_ref()
                    .and_then(|v| v.get("model"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let model = self.agent_card_model(agent.call, asked);
                let run = self.effective_agent(agent.call);
                let note = self.codex_agent_state_note(agent.call);
                call.id.hash(&mut h);
                agent.description.hash(&mut h);
                model.hash(&mut h);
                note.hash(&mut h);
                run.as_ref()
                    .map_or(agent.running, |r| r.running)
                    .hash(&mut h);
                (run.as_ref().is_some_and(|r| r.waiting) || agent.waiting).hash(&mut h);
                run.as_ref()
                    .and_then(|r| r.started_at)
                    .or(agent.started_at)
                    .map(f64::to_bits)
                    .hash(&mut h);
                run.as_ref()
                    .and_then(|r| r.finished_at)
                    .or(agent.finished_at)
                    .map(f64::to_bits)
                    .hash(&mut h);
            }
        }
        h.finish()
    }

    fn toggle_footer_drawer(&mut self, target: FooterDrawer, cx: &mut Context<Self>) {
        let next = toggle_drawer(self.footer_drawer_state(), target);
        self.set_footer_drawer(next, cx);
    }

    fn set_footer_drawer(&mut self, next: FooterDrawer, cx: &mut Context<Self>) {
        if self.in_tab_preview {
            self.footer_drawer_preview = next;
            cx.notify();
            return;
        }
        if let Some(key) = self.selected_key() {
            if next == FooterDrawer::None {
                self.footer_drawer.remove(&key);
            } else {
                self.footer_drawer.insert(key, next);
            }
        }
        self.redraw(panes::Area::Bottom, cx);
    }

    fn footer_drawer_state(&self) -> FooterDrawer {
        if self.in_tab_preview {
            return self.footer_drawer_preview;
        }
        self.selected_key()
            .and_then(|key| self.footer_drawer.get(&key).copied())
            .unwrap_or(FooterDrawer::None)
    }
}

fn effective_drawer(wanted: FooterDrawer, has_steps: bool, has_agents: bool) -> FooterDrawer {
    match wanted {
        FooterDrawer::Steps if has_steps => FooterDrawer::Steps,
        FooterDrawer::Agents if has_agents => FooterDrawer::Agents,
        FooterDrawer::None | FooterDrawer::Steps | FooterDrawer::Agents => FooterDrawer::None,
    }
}

fn toggle_drawer(current: FooterDrawer, target: FooterDrawer) -> FooterDrawer {
    if current == target {
        FooterDrawer::None
    } else {
        target
    }
}

#[cfg(test)]
fn working_absorbed(has_steps: bool, has_agents: bool, working_live: bool, has_band: bool) -> bool {
    working_live && should_show_bar(has_steps, has_agents, has_band)
}

/// Largura fixa do chip das tarefas: o texto do passo muda a cada etapa e não pode empurrar o chip vizinho.
const STEPS_PILL_W: f32 = 250.;
/// Largura mínima do chip dos agentes, que cobre "N agentes" até dois dígitos.
const AGENTS_PILL_MIN_W: f32 = 104.;
/// Lugar do tempo do turno na ponta direita, guardado mesmo vazio.
const WORKING_SLOT_W: f32 = 72.;

/// Os chips das tarefas e dos agentes ficam na barra com a gaveta aberta ou fechada, e cada um abre e recolhe a sua:
/// aberto, o chip fica aceso, com a seta para baixo.
fn chip_open(drawer: FooterDrawer, chip: FooterDrawer) -> bool { drawer == chip && chip != FooterDrawer::None }

/// A lista da conversa desce para a barra só durante o turno; parado (fim ou interrupção), ela fica na conversa.
pub(super) fn tasks_ride_the_bar(enabled: bool, state: &str) -> bool { enabled && matches!(state, "working" | "awaiting_input") }

/// Lista do mod na barra só enquanto anda: concluída ou interrompida (erro), a cápsula não ocupa a linha.
fn plugin_list_in_bar(list: &crate::plugin_ui::PluginTaskList) -> bool {
    !list.is_error() && list.tasks.iter().any(|task| matches!(task.status, TaskStatus::Pending | TaskStatus::InProgress))
}

fn should_show_bar(has_steps: bool, has_agents: bool, has_band: bool) -> bool {
    has_steps || has_agents || has_band
}

fn summarize_steps(lists: &[FooterTaskList]) -> Option<StepsSummary> {
    if lists.is_empty() {
        return None;
    }
    let mut done = 0usize;
    let mut total = 0usize;
    let mut has_error = false;
    let mut active_label: Option<String> = None;
    let mut first_title: Option<&str> = None;

    for list in lists {
        // Com várias listas os números são a soma delas: o título de uma só não as descreve.
        if lists.len() == 1 {
            first_title = list.title.as_deref().filter(|t| !t.is_empty());
        }
        has_error |= list.status_error;
        for task in &list.tasks {
            total += 1;
            if matches!(task.status, TaskStatus::Completed | TaskStatus::Skipped) {
                done += 1;
            }
            if task.status == TaskStatus::Failed {
                has_error = true;
            }
            if active_label.is_none() && task.status == TaskStatus::InProgress {
                let text = if !task.active_form.is_empty() {
                    task.active_form.clone()
                } else if !task.subject.is_empty() {
                    task.subject.clone()
                } else {
                    tr("tasks_untitled")
                };
                active_label = Some(text);
            }
        }
    }

    let left = total.saturating_sub(done);
    let label = if let Some(active) = active_label {
        active
    } else if left == 0 {
        first_title
            .map(str::to_owned)
            .unwrap_or_else(|| tr("tasks_all_done"))
    } else {
        first_title
            .map(str::to_owned)
            .unwrap_or_else(|| counted("tasks_left", left))
    };

    Some(StepsSummary {
        done,
        total,
        left,
        has_error,
        label,
    })
}

fn steps_section_heading(
    title: Option<&str>,
    count_label: &str,
    note: Option<&(String, bool)>,
) -> AnyElement {
    let base = div().flex_1().min_w_0().flex().items_center().gap(px(8.));
    let with_title = match title {
        Some(title) => base
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text())
                    .child(title.to_owned()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(12.))
                    .text_color(theme::muted())
                    .child(format!("· {count_label}")),
            ),
        None => base.child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text())
                .child(count_label.to_owned()),
        ),
    };
    with_title
        .when_some(note, |el, (note, alert)| {
            el.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(if *alert {
                        theme::warning()
                    } else {
                        theme::muted()
                    })
                    .child(format!("· {note}")),
            )
        })
        .into_any_element()
}

fn hash_task(task: &Task, h: &mut DefaultHasher) {
    task.key.hash(h);
    task.subject.hash(h);
    task.active_form.hash(h);
    task.description.hash(h);
    std::mem::discriminant(&task.status).hash(h);
}

fn drawer_frame(max_height: f32) -> Stateful<Div> {
    div()
        .id("footer-drawer")
        .w_full()
        .min_h_0()
        .flex_shrink(1.)
        .mb(px(4.))
        .px(px(12.))
        .py(px(10.))
        .rounded(px(12.))
        .border_1()
        .border_color(theme::border())
        .bg(theme::boxed())
        .max_h(px(max_height))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(8.))
}

fn bar_pill(id: &'static str, active: bool, cx: &App) -> Button {
    let (bg, fg, border, hover) = if active {
        (
            theme::accent_dim(),
            theme::accent_text(),
            theme::accent().opacity(0.45),
            theme::accent_dim(),
        )
    } else {
        (
            theme::raised(),
            theme::text(),
            theme::border(),
            theme::hover(),
        )
    };
    Button::new(id)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(bg)
                .foreground(fg)
                .hover(hover)
                .active(hover),
        )
        .h(px(24.))
        .px(px(8.))
        .rounded(px(6.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .selected(active)
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn task(key: &str, subject: &str, active_form: &str, status: TaskStatus) -> Task {
        Task {
            key: key.to_owned(),
            subject: subject.to_owned(),
            description: String::new(),
            active_form: active_form.to_owned(),
            status,
        }
    }

    fn list(title: Option<&str>, tasks: Vec<Task>) -> FooterTaskList {
        FooterTaskList {
            row_key: "t1".to_owned(),
            title: title.map(str::to_owned),
            note: None,
            status_error: false,
            tasks,
        }
    }

    fn plugin_list(status: Option<&str>, tasks: Vec<Task>) -> crate::plugin_ui::PluginTaskList {
        crate::plugin_ui::PluginTaskList { id: "l".into(), title: "Lista".into(), status: status.map(str::to_owned), note: None, tasks }
    }

    #[test]
    fn the_bar_keeps_only_task_lists_that_are_still_running() {
        assert!(tasks_ride_the_bar(true, "working"));
        assert!(!tasks_ride_the_bar(true, "idle"), "turno parado: a lista volta para a conversa");
        assert!(tasks_ride_the_bar(true, "awaiting_input"), "pergunta no meio do turno não faz a lista pular");
        assert!(!tasks_ride_the_bar(false, "working"), "prévia de aba não leva a lista para a barra");

        let going = vec![task("1", "a", "", TaskStatus::Completed), task("2", "b", "", TaskStatus::InProgress)];
        let next = vec![task("1", "a", "", TaskStatus::Completed), task("2", "b", "", TaskStatus::Pending)];
        let done = vec![task("1", "a", "", TaskStatus::Completed), task("2", "b", "", TaskStatus::Skipped)];
        let failed = vec![task("1", "a", "", TaskStatus::Completed), task("2", "b", "", TaskStatus::Failed)];
        assert!(plugin_list_in_bar(&plugin_list(None, going.clone())));
        assert!(plugin_list_in_bar(&plugin_list(Some("waiting"), next)), "esperando alguém ainda é trabalho aberto");
        assert!(!plugin_list_in_bar(&plugin_list(None, done)), "concluída");
        assert!(!plugin_list_in_bar(&plugin_list(None, failed)), "interrompida por um passo que falhou");
        assert!(!plugin_list_in_bar(&plugin_list(Some("error"), going)), "interrompida pelo mod");
    }

    #[test]
    fn toggle_drawer_switches_or_closes_keeping_at_most_one_open() {
        assert_eq!(
            toggle_drawer(FooterDrawer::None, FooterDrawer::Steps),
            FooterDrawer::Steps
        );
        assert_eq!(
            toggle_drawer(FooterDrawer::Steps, FooterDrawer::Steps),
            FooterDrawer::None
        );
        assert_eq!(
            toggle_drawer(FooterDrawer::Steps, FooterDrawer::Agents),
            FooterDrawer::Agents
        );
        assert_eq!(
            toggle_drawer(FooterDrawer::Agents, FooterDrawer::Agents),
            FooterDrawer::None
        );
    }

    #[test]
    fn effective_drawer_collapses_when_its_content_disappears() {
        assert_eq!(
            effective_drawer(FooterDrawer::Steps, true, false),
            FooterDrawer::Steps
        );
        assert_eq!(
            effective_drawer(FooterDrawer::Steps, false, true),
            FooterDrawer::None
        );
        assert_eq!(
            effective_drawer(FooterDrawer::Agents, true, true),
            FooterDrawer::Agents
        );
        assert_eq!(
            effective_drawer(FooterDrawer::Agents, true, false),
            FooterDrawer::None
        );
        assert_eq!(
            effective_drawer(FooterDrawer::None, true, true),
            FooterDrawer::None
        );
    }

    #[test]
    fn the_steps_chip_stays_and_opens_like_the_agents_chip() {
        assert!(chip_open(FooterDrawer::Steps, FooterDrawer::Steps), "lista aberta: o chip continua, aceso");
        assert!(!chip_open(FooterDrawer::Agents, FooterDrawer::Steps), "a gaveta dos agentes não acende o das tarefas");
        assert!(!chip_open(FooterDrawer::None, FooterDrawer::Steps));
        assert!(chip_open(FooterDrawer::Agents, FooterDrawer::Agents));
        assert!(!chip_open(FooterDrawer::None, FooterDrawer::None));
    }

    #[test]
    fn should_show_bar_and_working_absorption_cover_all_combinations() {
        assert!(!should_show_bar(false, false, false));
        assert!(should_show_bar(false, false, true));
        assert!(should_show_bar(true, false, false));
        assert!(should_show_bar(false, true, false));

        assert!(!working_absorbed(false, false, true, false));
        assert!(working_absorbed(false, false, true, true));
        assert!(working_absorbed(true, false, true, false));
        assert!(working_absorbed(false, true, true, false));
        assert!(!working_absorbed(true, true, false, true));
    }

    #[test]
    fn summarize_steps_prefers_active_step_form_and_tracks_counts_across_lists() {
        let lists = vec![
            list(
                Some("Plano principal"),
                vec![
                    task("1", "Ler contrato", "", TaskStatus::Completed),
                    task(
                        "2",
                        "Revisar plano",
                        "Revisando o plano",
                        TaskStatus::InProgress,
                    ),
                    task("3", "Implementar", "", TaskStatus::Pending),
                ],
            ),
            list(
                Some("Mod"),
                vec![
                    task("a", "Validar", "", TaskStatus::Skipped),
                    task("b", "Publicar", "", TaskStatus::Failed),
                ],
            ),
        ];
        let summary = summarize_steps(&lists).expect("non-empty task lists produce summary");
        assert_eq!(summary.done, 2);
        assert_eq!(summary.total, 5);
        assert_eq!(summary.left, 3);
        assert!(summary.has_error);
        assert_eq!(summary.label, "Revisando o plano");
    }

    #[test]
    fn summarize_steps_falls_back_to_list_title_when_nothing_is_in_progress() {
        let lists = vec![list(
            Some("Entrega principal"),
            vec![
                task("1", "Passo A", "", TaskStatus::Completed),
                task("2", "Passo B", "", TaskStatus::Pending),
            ],
        )];
        let summary = summarize_steps(&lists).expect("summary present");
        assert_eq!(summary.done, 1);
        assert_eq!(summary.total, 2);
        assert_eq!(summary.left, 1);
        assert!(!summary.has_error);
        assert_eq!(summary.label, "Entrega principal");
    }

    #[test]
    fn summarize_steps_ignores_a_single_list_title_when_counts_span_several_lists() {
        let lists = vec![
            list(None, vec![task("1", "Passo A", "", TaskStatus::Pending)]),
            list(
                Some("Deploy"),
                vec![task("a", "Publicar", "", TaskStatus::Completed)],
            ),
        ];
        let summary = summarize_steps(&lists).expect("summary present");
        assert_eq!((summary.done, summary.total), (1, 2));
        assert_ne!(summary.label, "Deploy");
    }
}
