//! A aba Contexto como painel de estado: a pasta, um cartão que diz como o trabalho está, e o que o cerca. O cartão é a
//! revisão aberta da branch; sem ela, o ticket; sem os dois, a pasta.
use super::*;
use super::parts::{self, Mood, Room};
use super::super::agent_group::AgentPhase;
use super::super::reviews::Uncommitted;
use super::super::rows::counted;
use crate::plugin_ui::ContextCardSpec;

const AGENTS_SHOWN: usize = 3;
const LIMITS_SHOWN: usize = 3;
const FOLDERS_HEIGHT: f32 = 252.;

/// "3 min 08 s", "18 s", "1 h 5 min".
fn span(elapsed: Duration) -> String {
    let secs = elapsed.as_secs();
    if (60..3600).contains(&secs) { format!("{} min {:02} s", secs / 60, secs % 60) } else { chrome::format_ago(elapsed) }
}

fn limit_label(window: &str) -> String {
    match window { "5h" => tr("side_limit_5h"), "7d" => tr("side_limit_week"), "30d" => tr("side_limit_month"), other => tr("side_limit_other").replace("{name}", other) }
}

/// O repositório da pasta da sessão: o lido ou, até a leitura chegar, o das contagens da lista. Lista sem ele é pasta sem Git.
fn main_repo(list: Option<&RepoList>, session: &SessionInfo) -> Option<RepoRow> {
    match list {
        Some(list) => list.primary.clone().or_else(|| list.rows.iter().find(|row| row.primary).cloned()),
        None => session.branch.as_ref().and_then(|_| repo_of_session(session)),
    }
}

/// As outras pastas: as que têm o que mostrar e as que já ficaram limpas.
fn other_repos<'a>(list: Option<&'a RepoList>, main: Option<&RepoRow>) -> (Vec<&'a RepoRow>, Vec<&'a RepoRow>) {
    list.map(|list| list.rows.iter().filter(|row| main.is_none_or(|main| main.root != row.root)).partition(|row| row.files > 0 || row.ahead > 0)).unwrap_or_default()
}

/// "4 modificados · 3 novos"; servidor sem a conta dos novos, nada.
fn dirty_parts(row: &RepoRow) -> Option<String> {
    let new = row.untracked?.min(row.files);
    Some([("side_modified", row.files - new), ("side_new", new)].into_iter().filter(|(_, n)| *n > 0)
        .map(|(key, n)| counted(key, n as usize)).collect::<Vec<_>>().join(" · "))
}

fn under(text: String) -> AnyElement {
    div().w_full().min_w_0().truncate().text_size(px(12.)).line_height(px(16.)).text_color(theme::muted()).child(text).into_any_element()
}

/// O estado da pasta: o que falta gravar, o que está à frente da base ou nada. Sem leitura (`known`) ainda não há o que dizer.
fn local_hero(room: Room, repo: Option<&RepoRow>, known: bool) -> Option<Div> {
    if !known { return None; }
    let Some(repo) = repo else { return Some(parts::hero(room, Mood::Quiet, IconName::Folder, tr("side_no_repo"), None, None)) };
    let branch = repo.branch.clone().unwrap_or_else(|| repo.name.clone());
    Some(if repo.files > 0 {
        parts::hero(room, Mood::Calm, IconName::FileDiff, counted("side_dirty_files", repo.files as usize),
            parts::diff(repo.added, repo.removed).map(|el| el.text_size(px(13.))), Some(under(dirty_parts(repo).unwrap_or(branch))))
    } else if repo.ahead > 0 {
        parts::hero(room, Mood::Calm, IconName::GitCommitHorizontal, counted("side_ahead", repo.ahead as usize), None, Some(under(branch)))
    } else {
        parts::hero(room, Mood::Good, IconName::CircleCheck, tr("side_clean"), None, Some(under(branch)))
    })
}

fn state_pill(state: &str) -> Div {
    let (text, mood) = match state {
        "working" => (tr("working"), Mood::Calm),
        "awaiting_input" => (tr_shared("estado_aguardando", &[]), Mood::Calm),
        "dead" => (tr_shared("estado_encerrado", &[]), Mood::Quiet),
        _ => (tr("side_state_idle"), Mood::Quiet),
    };
    parts::pill(text, mood)
}

/// Números de uma pasta na ponta da linha; no painel estreito, só o que muda.
fn repo_tail(row: &RepoRow, narrow: bool) -> Div {
    let clean = row.files == 0 && row.ahead == 0;
    let ahead = (row.ahead > 0).then(|| {
        let text = if narrow && row.files > 0 { row.ahead.to_string() } else { tr("side_repo_ahead").replace("{n}", &row.ahead.to_string()) };
        div().flex().items_center().gap(px(2.)).child(text).child(chrome::small_icon(IconName::ArrowUp, 13., theme::muted()))
    });
    div().when(row.files > 0 && !narrow, |el| el.child(counted("capsule_files", row.files as usize)))
        .children(parts::diff(row.added, row.removed)).children(ahead).when(clean, |el| el.child(tr("side_repo_clean")))
}

/// O nome só entra quando difere do da pasta aberta; a filha de onde a linha veio vai junto.
fn repo_text(row: &RepoRow, main: Option<&RepoRow>) -> String {
    let name = main.is_none_or(|main| main.name != row.name).then_some(row.name.as_str());
    let branch = row.branch.as_deref().or(if name.is_none() { Some(row.name.as_str()) } else { None });
    let place = [name, branch].into_iter().flatten().collect::<Vec<_>>().join(" / ");
    match &row.child { Some(child) => format!("{place} · {child}"), None => place }
}

impl Hangar {
    /// O painel de estado. O visual anterior e a conversa antiga ficam com o painel deles.
    pub(in crate::app) fn state_side(&self) -> bool { appearance::conversation_beta() && !theme::before_themes() }

    pub(in crate::app) fn toggle_side_fold(&mut self, key: &'static str, cx: &mut Context<Self>) {
        if !self.side.unfolded.remove(key) { self.side.unfolded.insert(key); }
        cx.notify();
    }

    pub(super) fn render_state(&mut self, session: &SessionInfo, status: Option<&StatusFields>, shortcuts: &[(String, Shortcut, bool)], width: f32, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let room = Room::new(width);
        // Na sessão da outra pessoa só se lê: git, arquivos e atalhos são recusados pelo servidor dela.
        let own = session.readable() && !session.read_only();
        // Revisões e contas são do dono do servidor: ao convidado elas são recusadas.
        let host = own && session.guest_kind.is_none() && !self.active_invite();
        if host && self.session_accounts().value.is_none() { self.ensure_session_accounts(cx); }
        let key = self.selected_key().filter(|_| own);
        if let Some(key) = &key { self.sync_repos(session, key, cx); }
        let list = key.as_ref().and_then(|key| self.known_repos(key));
        let main = if own { main_repo(list.as_ref(), session) } else { main_repo(None, session).map(|row| RepoRow { primary: false, ..row }) };
        let known = list.is_some() || main.is_some() && session.git_dirty.is_some();
        let (changed, clean) = other_repos(list.as_ref(), main.as_ref());
        // Mesclada ou fechada, a revisão só vale enquanto a pasta não tem trabalho novo.
        let dirty = main.as_ref().is_some_and(|row| row.files > 0);
        let review = if host { self.panel_review(cx) } else { None }.filter(|review| review.open() || !dirty);
        let cards = self.plugin_context_cards.clone();
        let ticket = cards.iter().position(ContextCardSpec::is_ticket);

        let local = main.as_ref().map(|row| Uncommitted { files: row.files, added: row.added, removed: row.removed });
        let state = match (&review, ticket) {
            (Some(review), ticket) => self.render_review_state(review, local, ticket.is_none(), room, cx),
            (None, Some(at)) => self.render_ticket_state(at, &cards[at], local_hero(room, main.as_ref(), known), room, cx),
            (None, None) => self.render_folder_state(session, main.as_ref(), known, list.as_ref(), room, cx),
        };
        let mut sections: Vec<AnyElement> = Vec::new();
        for (at, card) in cards.iter().enumerate().filter(|(at, _)| review.is_some() || Some(*at) != ticket) {
            sections.push(if card.is_ticket() { self.render_ticket_section(at, card, room, cx) } else { self.render_plugin_context_card(at, card, cx) });
        }
        sections.extend(self.render_linked_section(cx));
        sections.extend(self.render_other_repos(&changed, &clean, main.as_ref(), list.as_ref(), room, cx));
        let few = if ticket.is_some() { 4 } else { 3 };
        sections.extend(review.as_ref().and_then(|review| self.render_review_activity(review, few, room, cx)));
        sections.extend(self.render_state_agents(room, cx));
        if own { sections.extend(self.render_visual_section(Some(room.inner()), window, cx).map(IntoElement::into_any_element)); }
        sections.push(self.render_usage(session, status, host, room, cx));
        if own { sections.extend(self.render_shortcut_notes(shortcuts)); }

        div().w_full().min_w_0().flex().flex_col().px(px(room.pad())).pb(px(if room.narrow { 16. } else { 24. }))
            .children(main.as_ref().map(|main| self.render_repo_line(main, &changed, &clean, list.as_ref(), room, cx)))
            .when(main.is_none(), |el| el.pt(px(room.pad())))
            .children(key.as_ref().filter(|_| main.is_some()).and_then(|key| self.render_repos_failure(key, list.is_some(), cx)))
            .children(self.panel_review_failure().filter(|_| host && main.is_some()).map(|reason| div().mb(px(8.)).whitespace_normal().text_size(px(12.)).line_height(px(16.))
                .text_color(theme::warning_text()).child(tr("side_review_unread").replace("{reason}", reason))))
            .children(self.render_reload_notice(session, cx).map(|notice| div().mb(px(8.)).child(notice)))
            .child(state)
            .children(self.render_live_notice(status, room, cx))
            .child(parts::stack(sections))
    }

    /// Pasta / branch, que abre o Git, e a lista das outras pastas.
    fn render_repo_line(&self, main: &RepoRow, changed: &[&RepoRow], clean: &[&RepoRow], list: Option<&RepoList>, room: Room, cx: &mut Context<Self>) -> Div {
        let icon = |name| chrome::small_icon(name, 16., theme::faint()).flex_shrink_0();
        let body = div().w_full().min_w_0().flex().items_center().gap(px(if room.narrow { 6. } else { 8. })).text_size(px(13.)).line_height(px(20.)).text_color(theme::muted())
            .child(icon(IconName::FolderGit2))
            .child(parts::strong(main.name.clone()).flex_shrink_0().max_w(relative(0.45)).truncate())
            .when_some(main.branch.clone(), |el, branch| el.child(div().flex_shrink_0().text_color(theme::faint()).child("/"))
                .child(icon(IconName::GitBranch)).child(div().min_w_0().truncate().child(branch)));
        let spoken = format!("{} {}", main.name, main.branch.clone().unwrap_or_default());
        let (slot, open) = parts::open_line("side-repo-open".into(), spoken, body, cx);
        let (row, panel) = (main.clone(), opens_session_git(main, list));
        let others: Vec<(RepoRow, bool)> = changed.iter().chain(clean).map(|&row| (row.clone(), opens_session_git(row, list))).collect();
        let menu = (!others.is_empty()).then(|| {
            let (weak, main) = (cx.weak_entity(), main.clone());
            let label = tr("side_other_folders");
            parts::quiet_button("side-other-folders", theme::muted(), cx)
                .flex_shrink_0().h(px(28.)).px(px(4.)).mr(px(-4.)).rounded(px(6.)).tooltip(label.clone()).accessibility_label(label.clone())
                .child(div().flex().items_center().gap(px(4.)).text_size(px(12.)).font_weight(FontWeight::MEDIUM)
                    .when(!room.narrow, |el| el.child(label)).child(chrome::small_icon(IconName::ChevronDown, 14., theme::muted())))
                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                    others.iter().fold(super::super::sidebar::menu_style(menu), |menu, (row, panel)| {
                        let (weak, target, panel) = (weak.clone(), row.clone(), *panel);
                        let (text, shown) = (repo_text(row, Some(&main)), row.clone());
                        menu.item(PopupMenuItem::element(move |_, _| div().w(px(320.)).child(parts::line(chrome::small_icon(IconName::GitBranch, 16., theme::faint()), text.clone(), Some(repo_tail(&shown, true)))))
                            .disabled(!panel && !row.local)
                            .on_click(move |_, window, cx| { let _ = weak.update(cx, |this, cx| this.open_repo(&target, panel, window, cx)); }))
                    })
                })
        });
        div().w_full().h(px(48.)).flex().items_center().gap(px(8.))
            .child(slot.flex_1().min_w_0().mr(px(0.)).child(open.disabled(!panel && !row.local)
                .on_click(cx.listener(move |this, _, window, cx| this.open_repo(&row, panel, window, cx)))))
            .children(menu)
    }

    /// Lê de novo os repositórios e a revisão da branch.
    pub(super) fn reread_side(&mut self, cx: &mut Context<Self>) {
        self.forget_panel_review();
        self.load_files(cx);
        cx.notify();
    }

    fn render_repos_failure(&self, key: &SessionKey, known: bool, cx: &mut Context<Self>) -> Option<Div> {
        let reason = self.repos_failure(key, known)?;
        Some(div().mb(px(8.)).flex().items_center().gap(px(8.)).text_size(px(12.)).line_height(px(16.)).text_color(theme::warning_text())
            .child(div().flex_1().min_w_0().whitespace_normal().child(reason))
            .child(Button::new("side-files-retry").xsmall().outline().label(tr("beta_retry")).on_click(cx.listener(|this, _, _, cx| this.load_files(cx)))))
    }

    /// Sem revisão nem ticket: o estado da pasta e da sessão.
    fn render_folder_state(&self, session: &SessionInfo, main: Option<&RepoRow>, known: bool, list: Option<&RepoList>, room: Room, cx: &mut Context<Self>) -> Div {
        let state = if self.chat.state.state.is_empty() { &session.state } else { &self.chat.state.state };
        let name = main.map(|row| row.name.clone()).or_else(|| session.git_dir().map(|dir| crate::composer::basename(dir).to_owned()))
            .unwrap_or_else(|| session.name.clone());
        let icon = chrome::small_icon(if main.is_some() { IconName::FolderGit2 } else { IconName::Folder }, 16., theme::faint()).flex_shrink_0();
        let foot = main.filter(|_| known).map(|main| {
            let (row, panel) = (main.clone(), opens_session_git(main, list));
            let note = if main.files == 0 {
                Some(div().flex().items_center().gap(px(6.)).child(chrome::small_icon(IconName::CircleCheck, 14., theme::success_text())).child(tr("side_no_local_changes")))
            } else if main.ahead > 0 { Some(div().child(counted("side_ahead", main.ahead as usize))) } else { None };
            parts::foot(room).child(div().children(note))
                .when(panel || main.local, |el| el.child(parts::link("side-see-git", tr("side_see_git"), Some(IconName::ChevronRight), cx)
                    .on_click(cx.listener(move |this, _, window, cx| this.open_repo(&row, panel, window, cx)))))
        });
        parts::card(false)
            .child(parts::floor(room, true).child(parts::eyebrow(icon.into_any_element(), div().child(name), None, Some(state_pill(state)))).children(local_hero(room, main, known)))
            .children(foot)
    }

    /// Marca, chave, tipo e status do ticket; o clique abre o que o plugin publicou para ele.
    fn render_ticket_head(&self, at: usize, card: &ContextCardSpec, room: Room, cx: &mut Context<Self>) -> AnyElement {
        let status = card.ticket().status.map(|(text, fill, ink)| parts::pill(text, Mood::Quiet).bg(fill).text_color(ink));
        let kind = card.kind_label.clone().filter(|_| !room.narrow);
        let head = parts::eyebrow(parts::brand(card.brand.as_deref().unwrap_or_default()), div().text_color(theme::accent_text()).child(card.title.clone()), kind, status);
        let head = if self.context_card_anchor() == Some(at) { popup::anchor(head.relative(), crate::tour::anchors::CONTEXT_CARD) } else { head };
        if card.expand_panes.is_empty() && card.header_pane().is_none() { return head.into_any_element(); }
        let plugin = card.plugin.clone();
        let (slot, open) = parts::open_line(format!("side-ticket-{at}"), card.title.clone(), head, cx);
        slot.child(open.on_click(cx.listener(move |this, _, window, cx| this.open_context_card(&plugin, None, window, cx)))).into_any_element()
    }

    fn ticket_title(card: &ContextCardSpec) -> Option<Div> {
        card.subtitle.clone().map(|title| div().whitespace_normal().text_size(px(13.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(title))
    }

    /// Os dados curtos e as linhas de etiquetas que o plugin mandou.
    fn ticket_facts(card: &ContextCardSpec, room: Room) -> Vec<AnyElement> {
        let facts = (!card.facts.is_empty()).then(|| parts::facts().mt(px(8.)).children(card.facts.iter().map(|fact| parts::fact(fact.icon, fact.text.clone()))).into_any_element());
        let groups = card.groups.iter().map(|group| div().w_full().min_w_0().mt(px(8.)).flex().items_start().text_size(px(12.)).line_height(px(24.)).text_color(theme::muted())
            .child(parts::fact(group.icon, group.label.clone()).flex_shrink_0().w(px(if room.narrow { 84. } else { 96. })))
            .child(div().flex_1().min_w_0().flex().flex_wrap().gap(px(6.)).children(group.values.iter().map(|value| div().px(px(8.)).py(px(3.)).rounded(px(6.)).border_1()
                .border_color(theme::border()).bg(theme::elevated()).line_height(px(16.)).text_color(theme::text()).child(value.clone())))).into_any_element());
        facts.into_iter().chain(groups).collect()
    }

    /// MR, build e o que mais o plugin pôs no cartão, cada um abrindo o painel dele.
    fn render_ticket_links(&self, at: usize, card: &ContextCardSpec, cx: &mut Context<Self>) -> Vec<AnyElement> {
        card.ticket().links.into_iter().enumerate().map(|(n, link)| {
            let body = div().flex().items_center().gap(px(6.)).text_size(px(12.)).line_height(px(16.)).text_color(theme::muted()).child(link.label.clone())
                .children(link.value.clone().map(|value| div().text_color(link.ink).font_weight(FontWeight::MEDIUM).child(value)));
            let Some(pane) = link.pane else { return body.into_any_element() };
            let (plugin, spoken) = (card.plugin.clone(), [Some(link.label), link.value].into_iter().flatten().collect::<Vec<_>>().join(" "));
            parts::quiet_button(SharedString::from(format!("side-ticket-{at}-link-{n}")), theme::muted(), cx)
                .h(px(24.)).px(px(4.)).mx(px(-4.)).rounded(px(6.)).accessibility_label(spoken).child(body)
                .on_click(cx.listener(move |this, _, window, cx| this.open_context_card(&plugin, Some(pane.clone()), window, cx))).into_any_element()
        }).collect()
    }

    fn render_ticket_state(&self, at: usize, card: &ContextCardSpec, folder: Option<Div>, room: Room, cx: &mut Context<Self>) -> Div {
        let (title, facts, links) = (Self::ticket_title(card), Self::ticket_facts(card, room), self.render_ticket_links(at, card, cx));
        parts::card(false)
            .child(parts::floor(room, true).child(self.render_ticket_head(at, card, room, cx)).children(folder))
            .when(title.is_some() || !facts.is_empty(), |el| el.child(parts::floor(room, false).children(title).children(facts)))
            .when(!links.is_empty() || card.footer.is_some(), |el| el.child(parts::foot(room).children(links)
                .children(card.footer.clone().map(|text| div().whitespace_normal().child(text)))))
    }

    /// Com a revisão no cartão, o ticket desce para uma seção.
    fn render_ticket_section(&self, at: usize, card: &ContextCardSpec, room: Room, cx: &mut Context<Self>) -> AnyElement {
        let links = self.render_ticket_links(at, card, cx);
        div().w_full().min_w_0().flex().flex_col().child(self.render_ticket_head(at, card, room, cx))
            .children(Self::ticket_title(card).map(|title| title.mt(px(12.)))).children(Self::ticket_facts(card, room))
            .when(!links.is_empty(), |el| el.child(div().mt(px(8.)).flex().flex_wrap().gap_x(px(16.)).gap_y(px(4.)).children(links)))
            .children(card.footer.clone().map(|text| div().mt(px(8.)).whitespace_normal().text_size(px(12.)).line_height(px(16.)).text_color(theme::faint()).child(text)))
            .into_any_element()
    }

    /// Uma linha para o que está acontecendo agora: o que o agente faz, a fila e o contexto perto do fim.
    fn render_live_notice(&self, status: Option<&StatusFields>, room: Room, cx: &mut Context<Self>) -> Option<AnyElement> {
        let warning = status.and_then(|status| context::usage_notice(self.provider().0, status));
        let working = self.chat.state.state == "working";
        let queued = self.pending_count();
        if warning.is_none() && !working && queued == 0 { return None; }
        let queue = (queued > 0).then(|| tr("side_queued").replace("{n}", &queued.to_string()));
        let now = if working { Some(super::super::working_verb(self.chat.state.label.as_deref())) } else {
            warning.map(|(key, _)| tr(match key { "side_near_compact" => "side_live_compact", "side_context_full" => "side_live_full", _ => "side_live_high" }))
        };
        let text = [now, queue].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let mark = if working {
            div().size(px(16.)).flex_shrink_0().flex().items_center().justify_center()
                .child(div().size(px(6.)).child(chrome::PulseBar::new("side-live-dot", theme::accent()))).into_any_element()
        } else { chrome::small_icon(IconName::Clock3, 16., theme::faint()).flex_shrink_0().into_any_element() };
        let alert = warning.zip(status).map(|((_, serious), status)| {
            let ink = if serious { theme::danger_text() } else { theme::warning_text() };
            let pct = context::usage_level(status).map(|level| format!("{}%", level.pct.round()));
            let left = status.ctx_compact_at.zip(status.ctx_used).map(|(at, used)| at - used).filter(|left| *left > 0.)
                .map(|left| tr("side_compact_remaining").replace("{left}", &quantity(left)));
            div().flex_shrink_0().flex().items_center().gap(px(6.)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(ink)
                .when(room.narrow, |el| el.ml(px(24.)))
                .child(chrome::small_icon(IconName::TriangleAlert, 14., ink))
                .child([pct, left].into_iter().flatten().collect::<Vec<_>>().join(" · "))
        });
        let first = div().min_w_0().flex_1().flex().items_center().gap(px(8.)).child(mark).child(div().min_w_0().truncate().child(text.clone()));
        let body = div().w_full().min_w_0().flex().gap_x(px(8.)).gap_y(px(4.)).text_left().text_size(px(13.)).line_height(px(20.)).text_color(theme::text())
            .map(|el| if room.narrow { el.flex_col() } else { el.items_center() }).child(first).children(alert);
        let shell = div().mt(px(8.)).w_full().rounded(px(12.)).border_1().border_color(theme::border()).bg(theme::elevated()).overflow_hidden();
        // O clique prepara o /compact na caixa de mensagem; quem envia é a pessoa.
        let Some((tip, _)) = warning.filter(|_| !self.open_read_only()) else {
            return Some(shell.child(body.min_h(px(40.)).px(px(room.pad())).py(px(8.))).into_any_element());
        };
        Some(shell.child(parts::quiet_button("side-compact", theme::text(), cx)
            .w_full().h_auto().min_h(px(40.)).px(px(room.pad())).py(px(8.)).rounded(px(11.)).tooltip(tr(tip)).accessibility_label(format!("{}: {text}", tr("side_compact"))).child(body)
            .on_click(cx.listener(|this, _, window, cx| this.fill_command("compact", true, window, cx)))).into_any_element())
    }

    fn render_other_repos(&self, changed: &[&RepoRow], clean: &[&RepoRow], main: Option<&RepoRow>, list: Option<&RepoList>, room: Room, cx: &mut Context<Self>) -> Option<AnyElement> {
        if changed.is_empty() { return None; }
        let open = self.side.unfolded("clean");
        let more = (!clean.is_empty()).then(|| {
            let label = if open { tr("side_hide_clean") } else { counted("side_clean_folders", clean.len()) };
            parts::link("side-clean-folders", label, Some(if open { IconName::ChevronUp } else { IconName::ChevronDown }), cx)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_side_fold("clean", cx)))
        });
        let title = tr(if room.narrow { "side_other_folders" } else { "side_other_changed" });
        let shown = changed.iter().chain(if open { clean } else { &[] });
        Some(div().flex().flex_col().child(parts::section_head(title, Some(changed.len().to_string()), more))
            .child(div().id("side-repos-list").max_h(px(FOLDERS_HEIGHT)).overflow_y_scroll().mx(px(-8.)).px(px(8.)).children(shown.enumerate().map(|(n, &row)| {
                let (target, panel) = (row.clone(), opens_session_git(row, list));
                let text = repo_text(row, main);
                let body = parts::line(chrome::small_icon(IconName::GitBranch, 16., theme::faint()), text.clone(), Some(repo_tail(row, room.narrow)));
                let (slot, open) = parts::open_line(format!("side-repo-{n}"), text, body, cx);
                slot.child(open.disabled(!panel && !row.local).tooltip(row.root.clone())
                    .on_click(cx.listener(move |this, _, window, cx| this.open_repo(&target, panel, window, cx))))
            }))).into_any_element())
    }

    /// Os subagentes da conversa: os que rodam na frente, depois os mais novos.
    fn render_state_agents(&self, room: Room, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mut agents: Vec<_> = self.conversation.activity.agents.iter().filter_map(|agent| Some((agent.call, self.agent_phase(agent.call)?))).collect();
        if agents.is_empty() { return None; }
        let live = |phase: &AgentPhase| matches!(phase, AgentPhase::Running | AgentPhase::Waiting);
        agents.sort_by_key(|(call, phase)| (!live(phase), std::cmp::Reverse(*call)));
        let count = |test: &dyn Fn(&AgentPhase) -> bool| agents.iter().filter(|(_, phase)| test(phase)).count();
        let calls: u64 = agents.iter().filter_map(|(call, _)| self.agent_work(*call)).map(|(calls, ..)| calls).sum();
        let note = [("side_agents_running", count(&live)), ("agents_done", count(&|phase| *phase == AgentPhase::Done)), ("side_agents_failed", count(&|phase| *phase == AgentPhase::Failed))]
            .into_iter().filter(|(_, n)| *n > 0).map(|(key, n)| counted(key, n))
            .chain((calls > 0 && !room.narrow).then(|| counted("chip_calls", calls as usize))).collect::<Vec<_>>().join(" · ");
        let open = self.side.unfolded("agents");
        let alone = agents.len() == 1;
        let more = (agents.len() > AGENTS_SHOWN).then(|| parts::fold_link("side-agents-all", open, tr("side_show_every"), cx)
            .on_click(cx.listener(|this, _, _, cx| this.toggle_side_fold("agents", cx))));
        let unread = self.subagents_unread().then(|| div().py(px(4.)).text_size(px(12.)).text_color(theme::warning_text()).child(super::super::activity::web("atividade_erro_subagentes")));
        Some(div().flex().flex_col().child(parts::section_head(tr("side_agents"), Some(note), more))
            .children(agents.into_iter().take(if open { usize::MAX } else { AGENTS_SHOWN }).filter_map(|(call, _)| Some((call, self.agent_line("side", call)?))).map(|(call, line)| {
                let icon = match &line.phase {
                    AgentPhase::Running => chrome::hangar_mark(16., theme::accent()).into_any_element(),
                    AgentPhase::Waiting => chrome::small_icon(IconName::Hourglass, 16., theme::muted()).into_any_element(),
                    AgentPhase::Done => chrome::small_icon(IconName::Check, 16., theme::faint()).into_any_element(),
                    AgentPhase::Failed => chrome::small_icon(IconName::CircleX, 16., theme::danger_text()).into_any_element(),
                    AgentPhase::Unsure(_) => chrome::small_icon(IconName::Info, 16., theme::faint()).into_any_element(),
                };
                let tail = div().when(!room.narrow, |el| el.children(line.calls.map(|n| counted("chip_calls", n as usize)))).children(line.elapsed.map(span))
                    .when(!room.narrow, |el| el.children(line.model.as_deref().map(crate::status::model_label)));
                let mute = alone && line.phase == AgentPhase::Done && self.agent_mute(call);
                let body = div().w_full().min_w_0().flex().flex_col().child(parts::line(icon, line.task.clone(), Some(tail)))
                    .when(mute, |el| el.child(div().w_full().pl(px(24.)).pb(px(4.)).text_left().text_size(px(12.)).line_height(px(16.)).text_color(theme::faint()).child(tr("side_agent_mute"))));
                let (slot, open) = parts::open_line(format!("side-agent-{call}"), format!("{}: {}", super::super::activity::web("tool_abrir_agente"), line.task), body, cx);
                let request = line.request.clone();
                slot.child(open.on_click(cx.listener(move |this, _, _, cx| this.open_agent(request.clone(), cx))))
            })).children(unread).into_any_element())
    }

    /// A leitura do contexto e a barra dela; nada antes da primeira medida.
    fn context_reading(status: Option<&StatusFields>, room: Room) -> Option<Div> {
        let level = status.and_then(context::usage_level)?;
        let used = status.and_then(|s| s.ctx_used).filter(|n| *n >= 0.);
        let total = status.and_then(|s| s.ctx_total).filter(|n| *n > 0.);
        let amount = match (used, total) {
            (Some(used), Some(total)) => Some(tr("side_ctx_of").replace("{used}", &quantity(used)).replace("{total}", &quantity(total))),
            (Some(used), None) => Some(tr("side_ctx_used").replace("{used}", &quantity(used))),
            (None, total) => total.map(quantity),
        };
        let compact = status.and_then(|s| s.ctx_compact_at).filter(|at| *at > 0.);
        let warned = level.alert().is_some();
        let right = match (compact, used) {
            // Com o aviso à vista ele já diz quanto falta: aqui fica o ponto.
            (Some(at), Some(used)) if !warned && used < at => Some(tr(if room.narrow { "side_compact_remaining" } else { "side_compact_left" }).replace("{left}", &quantity(at - used))),
            (Some(at), _) => Some(tr("side_compacts_at").replace("{at}", &quantity(at))),
            (None, _) => status.and_then(context_available).map(|left| tr("side_context_available").replace("{tokens}", &quantity(left))),
        };
        let reading = div().w_full().min_w_0().flex().items_baseline().justify_between().gap(px(8.)).text_size(px(13.)).line_height(px(20.))
            .child(div().min_w_0().flex().items_baseline().gap(px(5.)).child(parts::strong(format!("{}%", level.pct.round())).text_color(chrome::level_text(Some(level), theme::text())))
                .children(amount.map(|amount| div().min_w_0().truncate().text_color(theme::faint()).child(format!("· {amount}")))))
            .children(right.map(|right| div().flex_shrink_0().text_size(px(12.)).text_color(theme::muted()).child(right)));
        let meter = div().relative().mt(px(8.)).h(px(6.)).w_full().rounded_full().bg(theme::quiet_fill())
            .child(div().h_full().rounded_full().bg(level.color()).w(relative((level.pct.clamp(0., 100.) / 100.) as f32)))
            .children(level.compact.map(|at| chrome::compact_tick(at).top(px(-3.)).bottom(px(-3.))));
        Some(div().w_full().flex().flex_col().child(reading).child(meter))
    }

    /// Conta, janelas e custo em colunas, e o que falta dizer do custo.
    fn usage_cells(&self, status: Option<&StatusFields>, host: bool) -> (Vec<(String, Div)>, Option<String>) {
        // As contas lidas são as do dono daqui, não as de quem abriu a sessão de fora.
        let account = if host { self.side_account() } else { None };
        let limits = account.as_ref().map(|account| account.limits.clone()).filter(|limits| !limits.is_empty()).unwrap_or_else(|| status.map(|s| [("5h", s.five_hour_pct), ("7d", s.weekly_pct), ("30d", s.monthly_pct)]
            .into_iter().filter_map(|(label, pct)| Some((label.to_owned(), pct?))).collect()).unwrap_or_default());
        let value = |text: String| parts::strong(text).text_size(px(13.)).line_height(px(20.));
        let mut cells: Vec<(String, Div)> = account.map(|account| (tr("side_account"), div().flex().gap(px(4.)).text_size(px(13.)).line_height(px(20.)).text_color(theme::text())
            .child(value(account.name).min_w_0().truncate()).children(account.plan.map(|plan| div().flex_shrink_0().child(format!("({plan})")))))).into_iter().collect();
        cells.extend(limits.into_iter().take(LIMITS_SHOWN).map(|(label, pct)| {
            let ink = if pct >= 90. { theme::danger_text() } else if pct >= 70. { theme::warning_text() } else { theme::text() };
            (limit_label(&label), value(format!("{}%", pct.round())).text_color(ink))
        }));
        let (cost, cost_note) = self.session_cost(status);
        // Com três janelas a linha só cabe com o rótulo curto.
        let long = cells.len() < 4;
        cells.extend(cost.map(|cost| (tr(if long { "side_cost" } else { "side_cost_short" }), value(cost))));
        (cells, cost_note)
    }

    /// Contexto, conta, janelas e custo numa seção só; "Detalhes" abre o cartão do anel.
    fn render_usage(&self, session: &SessionInfo, status: Option<&StatusFields>, host: bool, room: Room, cx: &mut Context<Self>) -> AnyElement {
        let reading = Self::context_reading(status, room);
        let auto = reading.is_some() && status.is_some_and(|status| status.ctx_compact_auto && status.ctx_compact_at.is_none());
        let (cells, cost_note) = self.usage_cells(status, host);
        let table = (!cells.is_empty()).then(|| div().w_full().min_w_0().mt(px(12.)).flex().flex_wrap().gap_y(px(8.)).when(!room.narrow, |el| el.justify_between().gap_x(px(16.)))
            .children(cells.into_iter().map(|(label, value)| div().min_w_0().flex().flex_col().when(room.narrow, |el| el.w(relative(0.5)).pr(px(8.)))
                .child(div().truncate().text_size(px(12.)).line_height(px(16.)).text_color(theme::faint()).child(label)).child(value))));
        let small = |text: String| div().mt(px(8.)).whitespace_normal().text_size(px(12.)).line_height(px(16.)).child(text);
        div().w_full().flex().flex_col()
            // O cartão do anel mora no compositor: sem ele, o link não abriria nada.
            .child(parts::section_head(tr("side_usage"), None, session.takes_messages().then(|| parts::link("side-usage-details", tr("side_details"), Some(IconName::ChevronRight), cx)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_context_card(cx))))))
            .when(reading.is_none(), |el| el.child(small(tr("side_ctx_unknown")).mt_0().text_color(theme::faint())))
            .children(reading)
            .when(auto, |el| el.child(small(tr_shared("ctx_compacts_auto", &[])).text_color(theme::faint())))
            .children(table)
            .children(cost_note.map(|note| small(note).text_color(theme::faint())))
            .children(self.limited_line().map(|line| line.mt(px(8.))))
            .children(self.loop_text().map(|text| small(text).text_color(theme::accent_text())))
            .into_any_element()
    }

    /// O custo da sessão e, no Codex, por que ele falta ou envelheceu.
    fn session_cost(&self, status: Option<&StatusFields>) -> (Option<String>, Option<String>) {
        if self.provider().0 != "codex" { return (status.and_then(|s| s.cost_usd).map(|usd| self.money(usd)), None); }
        let owned = self.selected_key().and_then(|key| self.side.cost.as_ref().filter(|(owner, ..)| *owner == key));
        let Some((_, cost, error)) = owned else { return (None, None) };
        let missing = cost.as_ref().filter(|cost| !cost.missing.is_empty()).map(|cost| tr("side_cost_missing").replace("{models}", &cost.missing.join(", ")));
        (Some(cost.as_ref().and_then(|cost| cost.usd).map_or_else(|| "—".into(), |usd| self.money(usd))),
            error.clone().map(|error| if cost.is_some() { tr("side_cost_stale").replace("{reason}", &error) } else { error }).or(missing))
    }
}

/// A linha é a pasta que a janela de Git da sessão abre, mesmo quando veio de uma filha.
fn opens_session_git(row: &RepoRow, list: Option<&RepoList>) -> bool {
    row.primary || list.and_then(|list| list.primary.as_ref()).is_some_and(|own| own.primary && own.root == row.root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn row(root: &str, files: u64, ahead: u64) -> RepoRow { RepoRow { root: root.into(), name: "site".into(), branch: Some("main".into()), files, ahead, ..Default::default() } }

    #[test]
    fn the_session_folder_leaves_the_list_and_clean_folders_stay_apart() {
        let list = RepoList { rows: vec![row("/a", 2, 0), row("/b", 0, 1), row("/c", 0, 0)], primary: Some(RepoRow { primary: true, ..row("/a", 2, 0) }) };
        let main = main_repo(Some(&list), &SessionInfo::default()).expect("a pasta da sessão");
        let (changed, clean) = other_repos(Some(&list), Some(&main));
        assert_eq!((changed.iter().map(|r| r.root.as_str()).collect::<Vec<_>>(), clean.len()), (vec!["/b"], 1));
        assert!(opens_session_git(&row("/a", 2, 0), Some(&list)) && !opens_session_git(&row("/b", 0, 1), Some(&list)));
        let elsewhere = RepoList { rows: vec![row("/b", 1, 0)], primary: None };
        assert_eq!(main_repo(Some(&elsewhere), &SessionInfo::default()), None, "repositório de outra pasta não é o da sessão");
    }

    #[test]
    fn before_the_first_read_the_row_of_the_session_fills_the_card() {
        let session = SessionInfo { cwd: Some("/x/site".into()), branch: Some("feat".into()), git_dirty: Some(3), ..Default::default() };
        assert_eq!(main_repo(None, &session).map(|row| (row.name, row.files)), Some(("site".into(), 3)));
        assert_eq!(main_repo(None, &SessionInfo { branch: None, ..session.clone() }), None, "pasta sem Git");
        assert_eq!(main_repo(Some(&RepoList::default()), &session), None, "a leitura disse que não há repositório");
    }

    #[test]
    fn dirty_files_split_only_when_the_server_counts_the_new_ones() {
        i18n_pt();
        assert_eq!(dirty_parts(&RepoRow { untracked: Some(3), ..row("/a", 7, 0) }).as_deref(), Some("4 modificados · 3 novos"));
        assert_eq!(dirty_parts(&RepoRow { untracked: Some(1), ..row("/a", 1, 0) }).as_deref(), Some("1 novo"));
        assert_eq!(dirty_parts(&row("/a", 7, 0)), None);
    }

    #[test]
    fn the_repository_name_shows_only_when_it_differs() {
        let main = row("/a", 0, 0);
        assert_eq!(repo_text(&row("/b", 0, 0), Some(&main)), "main");
        assert_eq!(repo_text(&RepoRow { name: "api".into(), ..row("/c", 0, 0) }, Some(&main)), "api / main");
        assert_eq!(repo_text(&RepoRow { branch: None, child: Some("filha".into()), ..row("/d", 0, 0) }, Some(&main)), "site · filha");
    }

    fn i18n_pt() { crate::i18n::english_in_this_thread(false); }
}
