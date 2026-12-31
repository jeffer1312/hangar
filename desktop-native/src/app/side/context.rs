//! Uso da janela de contexto, repositórios e ações da sessão.
use super::*;
use crate::app::hangar_live::{Tile, TileState};

pub(super) struct Action {
    state: TileState,
    line: String,
    run: bool,
    project: bool,
    hangar: bool,
}

impl Action {
    pub(super) fn new(shortcut: &Shortcut, running: bool, live: &Tile, project: bool) -> Self {
        let run = *shortcut == Shortcut::Run;
        let (state, line) = match shortcut {
            Shortcut::Run if running => (TileState::Running, tr("side_run_output")),
            Shortcut::Shell { .. } => (live.state, match live.state {
                TileState::Running => tr("beta_chip_working"),
                TileState::Asking => tr_shared("coord_panel_state_question", &[]),
                TileState::Exited => live.line.clone(),
                TileState::Idle => String::new(),
            }),
            _ => (TileState::Idle, String::new()),
        };
        Self { state, line, run, project, hangar: live.mark }
    }

    pub(super) fn state(&self) -> TileState { self.state }
    pub(super) fn line(&self) -> &str { &self.line }
    pub(super) fn hangar(&self) -> bool { self.hangar }

    pub(super) fn ink(&self) -> Hsla {
        match self.state {
            TileState::Running => theme::success_text(),
            TileState::Asking => theme::warning_text(),
            TileState::Exited => theme::danger_text(),
            TileState::Idle => theme::muted(),
        }
    }

    pub(super) fn button(self, button: Button, label: String, icon: AnyElement, width: f32, cx: &App) -> Button {
        let ink = self.ink();
        let (fill, edge) = if matches!(self.state, TileState::Asking | TileState::Exited) {
            (theme::elevated().blend(ink.opacity(0.07)), theme::border().blend(ink.opacity(0.47)))
        } else {
            (theme::elevated(), theme::border())
        };
        let spoken = if self.line.is_empty() { label.clone() } else { format!("{label} · {}", self.line) };
        let line = (!self.line.is_empty()).then(|| div().w_full().min_w_0().flex().items_center().gap(px(5.))
            .text_size(px(11.75)).line_height(px(15.)).text_color(ink)
            .when(!self.run, |el| el.child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(ink)))
            .child(div().min_w_0().whitespace_normal().child(self.line)));
        let tail = |name, color| chrome::small_icon(name, 14., color).flex_shrink_0();
        let marks = div().flex_shrink_0().flex().items_center().gap(px(3.))
            .when(self.project, |el| el.child(tail(IconName::Folder, theme::faint())))
            .when(self.hangar, |el| el.child(tail(IconName::Globe, theme::faint())))
            .when(self.run, |el| el.child(tail(IconName::ChevronRight, if self.state == TileState::Running { ink } else { theme::faint() })))
            .when(self.state == TileState::Asking, |el| el.child(tail(IconName::MessageCircleQuestionMark, ink)));
        button.custom(ButtonCustomVariant::new(cx).color(fill).foreground(theme::text()).hover(theme::selected_row()).active(theme::selected_row()))
            .w(px(width)).flex_shrink_0().h_auto().min_h(px(54.)).p_0().rounded(px(10.)).accessibility_label(spoken)
            .child(div().w_full().h_full().min_h(px(54.)).rounded(px(10.)).border_1().border_color(edge)
                .hover(|el| el.border_color(theme::accent_focus()))
                .px(px(11.)).py(px(7.)).flex().items_center().gap(px(10.)).text_left().font_weight(FontWeight::MEDIUM)
                .child(div().flex_shrink_0().size(px(28.)).rounded(px(7.)).bg(ink.opacity(0.09)).flex().items_center().justify_center().child(icon))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.))
                    .child(div().w_full().whitespace_normal().line_clamp(2).text_ellipsis().text_size(px(13.5)).line_height(px(18.)).child(label))
                    .children(line))
                .when(self.project || self.hangar || self.run || self.state == TileState::Asking, |el| el.child(marks)))
    }
}

pub(super) fn usage(status: Option<&StatusFields>) -> Div {
    let level = status.and_then(usage_level);
    let ink = chrome::level_text(level, theme::text());
    let pct = level.map(|l| format!("{}%", l.pct.round())).unwrap_or_else(|| "—".into());
    let meter = level.map(|level| {
        div().relative().mt(px(7.)).h(px(7.)).w_full().rounded_full().bg(theme::border_strong())
            .child(div().h_full().rounded_full().bg(level.color()).w(relative((level.pct.clamp(0., 100.) / 100.) as f32)))
            .children(level.compact.map(|at| chrome::compact_tick(at).top(px(-3.)).bottom(px(-3.)).bg(theme::muted())))
    });
    let count = status.and_then(usage_caption);
    let unknown = level.is_none() && count.is_none();
    let compact = status.and_then(compact_caption).map(|(at, left)| {
        let color = if level.is_some_and(|l| l.compact.is_some() && l.alert().is_some()) { ink } else { theme::muted() };
        div().mt(px(6.)).flex().flex_wrap().items_center().gap_x(px(6.)).text_color(color)
            .child(div().min_w_0().flex().items_center().gap(px(6.))
                .when(status.is_some_and(|s| s.ctx_compact_at.is_some()), |el| el.child(div().w(px(2.)).h(px(11.)).flex_shrink_0().bg(color)))
                .child(div().min_w_0().child(at)))
            .when_some(left, |el, left| el.child(div().text_color(theme::faint()).child(format!("· {left}"))))
    });
    div().flex().flex_col().px(px(16.)).py(px(14.)).rounded(px(13.)).bg(theme::elevated()).border_1().border_color(theme::border())
        .text_size(px(12.5)).line_height(px(18.)).text_color(theme::faint())
        .child(div().flex().items_baseline().justify_between().gap(px(7.))
            .child(section_title(tr("side_context_usage")).mb_0())
            .child(div().flex_shrink_0().text_size(px(23.)).line_height(px(26.)).font_weight(FontWeight::SEMIBOLD).text_color(ink).child(pct)))
        .children(meter).children(count)
        .when(unknown, |el| el.child(div().mt(px(8.)).child(tr("side_ctx_unknown"))))
        .children(compact)
}

pub(super) fn repo(row: &RepoRow, detail: String, inner: f32) -> Div {
    let narrow = inner < 365.;
    let branch = [row.branch.as_deref(), row.child.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let info = div().min_w_0().flex().flex_col().when(!narrow, |el| el.flex_1())
        .child(div().truncate().text_size(px(14.5)).font_weight(FontWeight::MEDIUM)
            .text_color(if row.dim { theme::muted() } else { theme::text() }).child(row.name.clone()))
        .when(!branch.is_empty(), |el| el.child(div().min_w_0().flex().items_center().gap(px(5.)).text_color(theme::faint())
            .when(row.branch.is_some(), |el| el.child(chrome::small_icon(IconName::GitBranch, 12., theme::faint()).flex_shrink_0()))
            .child(div().min_w_0().truncate().child(branch))));
    let summary = div().min_w_0().flex().flex_col().when(!narrow, |el| el.max_w(relative(0.55)).items_end())
        .child(div().min_w_0().flex().items_center().gap(px(5.)).text_color(theme::muted())
            .when(row.ahead > 0, |el| el.child(chrome::small_icon(IconName::ArrowUp, 14., theme::accent_text()).flex_shrink_0()))
            .when(row.ahead == 0 && row.files == 0 && row.added == 0 && row.removed == 0,
                |el| el.child(chrome::small_icon(IconName::Check, 15., theme::success_text()).flex_shrink_0()))
            .child(div().min_w_0().whitespace_normal().child(detail)))
        .when(row.added > 0 || row.removed > 0, |el| el.child(div().flex().flex_wrap().gap(px(8.)).font_family(theme::MONO)
            .child(div().text_color(theme::success_text()).child(format!("+{}", row.added)))
            .child(div().text_color(theme::danger_text()).child(format!("−{}", row.removed)))));
    div().w_full().min_w_0().flex().items_start().gap(px(12.)).py(px(5.)).text_left().text_size(px(12.5)).line_height(px(20.))
        .child(div().flex_shrink_0().pt(px(2.)).child(chrome::small_icon(IconName::Folder, 18., theme::faint())))
        .child(div().flex_1().min_w_0().flex()
            .map(|el| if narrow { el.flex_col() } else { el.items_center().gap(px(10.)) })
            .child(info).child(summary))
}

/// Tokens por extenso: "367 mil", "1 milhão", "2,5 mi".
pub(in crate::app) fn quantity(n: f64) -> String {
    if n < 1000. { return tokens(n); }
    let thousands = (n / 1000.).round();
    if thousands < 1000. { return compact_limit::tokens_label(thousands as i64); }
    match trim_zero(format!("{:.1}", thousands / 1000.)).as_str() {
        "1" => compact_limit::tokens_label(compact_limit::MAX),
        millions => tr("ctx_card_millions").replace("{n}", &millions.replace('.', &tr("decimal"))),
    }
}

pub(super) fn usage_level(status: &StatusFields) -> Option<chrome::ContextLevel> {
    let pct = status.ctx_pct.or_else(|| {
        let used = status.ctx_used.filter(|n| *n >= 0.)?;
        let total = status.ctx_total.filter(|n| *n > 0.)?;
        Some((used / total * 100.).clamp(0., 100.))
    })?;
    let compact = status.ctx_compact_at.filter(|at| *at > 0.);
    Some(chrome::ContextLevel::new(pct, status.ctx_total, compact))
}

pub(super) fn usage_notice(provider: &str, status: &StatusFields) -> Option<(&'static str, bool)> {
    if !matches!(provider, "claude" | "codex") { return None; }
    let level = usage_level(status)?;
    level.alert()?;
    Some(if level.compact.is_some() { ("side_near_compact", false) }
        else if level.pct >= 90. { ("side_context_full", true) }
        else { ("side_context_high", false) })
}

fn usage_caption(status: &StatusFields) -> Option<Div> {
    let used = status.ctx_used.filter(|n| *n >= 0.).map(quantity);
    let total = status.ctx_total.filter(|n| *n > 0.).map(|n| {
        let key = if (n / 1000.).round() as i64 >= compact_limit::MAX { "custos_limite_tokens_de" } else { "custos_limite_tokens" };
        tr_shared(key, &[("n", &quantity(n))])
    });
    let number = |s: String| div().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(s);
    let caption = match (used, total) {
        (Some(used), Some(total)) => div().flex().flex_wrap().items_baseline().gap_x(px(5.))
            .child(number(used)).child(format!("{} {total}", tr("beta_side_ctx_of"))),
        (Some(used), None) => number(tr("side_ctx_used").replace("{used}", &used)),
        (None, Some(total)) => div().child(total),
        _ => return None,
    };
    Some(div().mt(px(10.)).flex().flex_wrap().items_baseline().justify_between().gap_x(px(6.)).child(caption)
        .when_some(context_available(status), |el, n| el.child(tr("side_context_available").replace("{tokens}", &quantity(n)))))
}

fn compact_caption(status: &StatusFields) -> Option<(String, Option<String>)> {
    let Some(at) = status.ctx_compact_at.filter(|at| *at > 0.) else {
        return status.ctx_compact_auto.then(|| (tr_shared("ctx_compacts_auto", &[]), None));
    };
    let limit = quantity(at);
    let used = status.ctx_used.filter(|used| *used >= 0.);
    if used.is_some_and(|n| n >= at) {
        Some((tr_shared("ctx_compacts_soon", &[("at", &limit)]), None))
    } else {
        let left = used.map(|n| tr("side_compact_remaining").replace("{left}", &quantity(at - n)));
        Some((tr("side_compact_at").replace("{at}", &limit), left))
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, Shortcut, StatusFields, Tile, TileState, compact_caption, quantity, usage_caption, usage_level};
    use crate::app::hangar_live::{running_term, tile_of};
    use crate::app::side::{RepoList, RepoRow, inner_width, parse_shortcuts, tile_width};
    use crate::app::terminal::{LiveTerm, ShortcutTerm, TermQuestion};
    use crate::{i18n, theme};

    #[test]
    fn compact_marker_and_alerts_use_the_same_window_even_with_partial_counts() {
        let mut status = StatusFields::default();
        assert!(usage_level(&status).is_none() && usage_caption(&status).is_none() && compact_caption(&status).is_none());
        status.ctx_compact_at = Some(500_000.);
        assert!(usage_level(&status).is_none());
        assert!(compact_caption(&status).expect("limite conhecido").1.is_none());
        status.ctx_total = Some(1_000_000.);
        for (used, expected) in [(449_999., None), (450_000., Some(theme::warning())), (950_000., Some(theme::warning()))] {
            status.ctx_used = Some(used);
            let level = usage_level(&status).expect("contagens da janela");
            assert_eq!((level.compact, level.alert()), (Some(50.), expected));
            assert_eq!(super::usage_notice("claude", &status), expected.map(|_| ("side_near_compact", false)));
            assert_eq!(compact_caption(&status).expect("limite conhecido").1.is_some(), used < 500_000.);
        }
        status.ctx_compact_at = None;
        assert!(compact_caption(&status).is_none());
        for (pct, expected) in [(69., None), (70., Some(theme::warning())), (90., Some(theme::danger()))] {
            status.ctx_pct = Some(pct);
            let level = usage_level(&status).expect("porcentagem conhecida");
            assert_eq!((level.compact, level.alert()), (None, expected));
            assert_eq!(super::usage_notice("claude", &status).map(|(_, serious)| serious), expected.map(|_| pct >= 90.));
        }
    }

    #[test]
    fn context_warnings_follow_the_compaction_limit_in_every_theme() {
        use crate::appearance::{Appearance, ThemeId, with_test_appearance};
        for palette in hangar_themes::builtin::all() {
            let id = &palette.id;
            with_test_appearance(Appearance { theme_id: Some(ThemeId::intern(id)), ..Default::default() }, || {
                let mut status = StatusFields { ctx_used: Some(450_000.), ctx_total: Some(1_000_000.),
                    ctx_compact_at: Some(500_000.), ..Default::default() };
                assert_eq!(super::usage_notice("claude", &status), Some(("side_near_compact", false)), "{id}");
                status.ctx_used = None;
                status.ctx_pct = Some(95.);
                assert_eq!(super::usage_notice("claude", &status), Some(("side_near_compact", false)), "{id}");
                status.ctx_compact_at = None;
                for (pct, expected) in [(65., None), (85., Some(("side_context_high", false))), (90., Some(("side_context_full", true)))] {
                    status.ctx_pct = Some(pct);
                    assert_eq!(super::usage_notice("codex", &status), expected, "{id}: {pct}%");
                }
                assert_eq!(super::usage_notice("pi", &status), None);
            });
        }
    }

    #[test]
    fn remaining_tokens_stop_at_the_compact_point_in_both_languages() {
        let mut status = StatusFields { ctx_used: Some(360_000.), ctx_compact_at: Some(512_000.), ..Default::default() };
        i18n::english_in_this_thread(false);
        for (tokens, text) in [(367_000., "367 mil"), (999_600., "1 milhão"), (1_000_000., "1 milhão"), (1_048_576., "1 milhão"), (2_500_000., "2,5 mi")] {
            assert_eq!(quantity(tokens), text);
        }
        assert_eq!(compact_caption(&status), Some(("Compactação em 512 mil".into(), Some("faltam 152 mil".into()))));
        i18n::english_in_this_thread(true);
        assert_eq!([quantity(1_048_576.), quantity(2_500_000.)], ["1M", "2.5M"]);
        assert_eq!(compact_caption(&status), Some(("Auto-compact at 512k".into(), Some("152k to go".into()))));
        status.ctx_used = Some(512_000.);
        assert!(compact_caption(&status).expect("atingiu o limite").1.is_none());
    }

    #[test]
    fn repo_count_includes_only_rows_on_screen() {
        let mut list = RepoList::default();
        assert!(list.visible().is_empty());
        list.primary = Some(RepoRow { name: "workspace".into(), ..Default::default() });
        assert_eq!(list.visible()[0].name, "workspace");
        list.rows.push(RepoRow { name: "child".into(), dim: true, ..Default::default() });
        assert_eq!(list.visible(), list.rows.as_slice());
    }

    #[test]
    fn project_output_and_shell_actions_keep_separate_status_and_click_targets() {
        i18n::english_in_this_thread(false);
        let output = Action::new(&Shortcut::Run, true, &Tile::default(), false);
        assert_eq!((output.state, output.line.as_str()), (TileState::Running, "Ver saída"));
        let shell = parse_shortcuts(r#"[{"id":"s","type":"shell","command":"make","label":"Build","runs_in":"hangar","confirm":true}]"#)
            .pop().expect("atalho de terminal");
        assert!(shell.confirm());
        let action = Action::new(&shell, true, &Tile::default(), false);
        assert_eq!(action.state, TileState::Idle);
        let mut live = [LiveTerm {
            term: ShortcutTerm { id: "t".into(), label: "Build".into(), alive: true, exit_code: None },
            owner: String::new(), key: "global:s".into(), origin: "dev".into(), created: 0, question: None,
        }];
        let action = |list: &[LiveTerm]| Action::new(&shell, false, &tile_of(list, "dev", &shell, 100), false);
        assert_eq!(action(&live).line, "Em execução");
        assert!(action(&live).hangar && running_term(&live, "dev", &shell).is_some());
        live[0].question = Some(TermQuestion { text: "Port?".into(), default: String::new(), screen: Vec::new() });
        assert_eq!(action(&live).line, "Aguarda resposta");
        assert!(running_term(&live, "dev", &shell).is_none());
        live[0].term.alive = false;
        live[0].term.exit_code = Some(7);
        assert_eq!(action(&live).state, TileState::Exited);
        assert!(action(&live).line.contains('7'));
    }

    #[test]
    fn narrow_panel_keeps_the_custom_action_and_its_confirmation() {
        let shortcuts = parse_shortcuts(r#"[{"id":"s","type":"send_text","label":"Check the entire project","icon":"glifo:rocket","text":"review","confirm":true},
            {"id":"d","type":"send_text","label":"Draft","text":"draft","send_direct":false}]"#);
        assert!(matches!(&shortcuts[0], Shortcut::Send { label, icon: Some(icon), direct: true, confirm: true, .. }
            if label == "Check the entire project" && icon == "glifo:rocket"));
        assert!(matches!(&shortcuts[1], Shortcut::Send { direct: false, .. }));
        let inner = inner_width(240.);
        assert_eq!(tile_width(inner, shortcuts.len()), inner);
        assert!(shortcuts[0].disabled(false, false, true));
        assert!(shortcuts[1].disabled(true, true, true));
        assert!(Shortcut::Mode.disabled(true, false, false));
        assert!(!shortcuts[0].disabled(true, false, false));
    }
}
