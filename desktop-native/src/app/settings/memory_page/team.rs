//! A Empresa no explorador: os rascunhos de cada projeto (com etiqueta) e as decisões publicadas. "Conferir e publicar"
//! mostra antes quem vai ver; descartar e retirar são de segurar. "Editar", "Revisar" e "Quem vê" abrem o painel da equipe
//! que já existia, agora pelo id do projeto.
use super::*;
use super::super::page_kit::{Look, hold_button, hold_level, s2, svg_icon};
use super::super::private_memory::notes::team::{PageOpen, Panel as TeamPanel};
use super::api::{TeamDraftItem, TeamDrafts, TeamPublished, TeamStatus};
use super::detail::{confirm_box, entering, provider_name, small, what_can, when_short};
use super::explorer::{Busy, PlaceKey};
use super::notes::{Row, kind_chip, note_row, parse_when, ring, tag};
use super::places::ICON_TEAM;
use serde_json::{Value, json};

/// O que está aberto à direita: o rascunho de um projeto ou uma decisão publicada.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum TeamPick { Draft(String), Decision(String, String) }

/// A publicação conferida: o rascunho como o servidor devolveu, a prova e quantas pessoas vão ver.
pub(super) struct Review { project: String, draft: Value, token: String, people: usize }

#[derive(Default)]
pub(super) struct TeamView {
    pub(super) drafts: Remote<TeamDrafts>,
    pub(super) published: Remote<TeamPublished>,
    requested: bool,
    /// Quantas pessoas veem a memória da empresa de cada projeto (id local), pela consulta do vínculo.
    audience: HashMap<String, usize>,
    /// O projeto do cartão de cada vínculo (id local → cartão), que os comandos levam por dentro.
    cards: HashMap<String, String>,
    asked: HashSet<String>,
    pub(super) selected: Option<TeamPick>,
    review: Option<Review>,
    panel: Option<Entity<TeamPanel>>,
}

impl TeamView {
    pub(super) fn reset(&mut self) { *self = Self::default(); }

    /// Rascunhos e decisões, quando as duas listas já chegaram.
    pub(super) fn count(&self) -> Option<u64> {
        let drafts = self.drafts.ok()?.drafts.len();
        let published: usize = self.published.ok().map_or(0, |p| p.items.iter().map(|i| i.decisions.len()).sum());
        Some((drafts + published) as u64)
    }

    fn draft(&self, project: &str) -> Option<&TeamDraftItem> {
        self.drafts.ok()?.drafts.iter().find(|d| d.project == project)
    }

    /// A primeira memória da empresa ligada: o projeto, o nome da equipe e o da empresa.
    fn first_binding(&self, orgs: &[super::api::TeamOrg]) -> Option<(String, String, String)> {
        if let Some(item) = self.published.ok().and_then(|p| p.items.first()) {
            return Some((item.project.clone(), item.name.clone(), item.org_name.clone()));
        }
        let draft = self.drafts.ok()?.drafts.iter().find(|d| d.binding.is_some())?;
        let binding = draft.binding.as_ref()?;
        Some((draft.project.clone(), binding.name.clone(), org_name(orgs, &binding.org)))
    }
}

fn org_name(orgs: &[super::api::TeamOrg], org: &str) -> String {
    orgs.iter().find(|o| o.org == org).map_or_else(|| org.to_owned(), |o| o.org_name.clone())
}

/// "equipe Web na PMédico · 6 pessoas", sem a contagem enquanto ela não chegou.
fn audience_line(team: &str, org: &str, people: Option<usize>) -> String {
    let base = tr("memory_page_team_audience").replace("{equipe}", team).replace("{empresa}", org);
    match people {
        Some(1) => format!("{base} · {}", tr("memory_page_team_people_one")),
        Some(n) => format!("{base} · {}", tr("memory_page_team_people").replace("{n}", &n.to_string())),
        None => base,
    }
}

fn matches_query(query: &str, title: &str, body: &str) -> bool {
    let query = query.to_lowercase();
    query.is_empty() || title.to_lowercase().contains(&query) || body.to_lowercase().contains(&query)
}

impl Hangar {
    pub(super) fn load_memory_team(&mut self, cx: &mut Context<Self>) {
        let team = &mut self.settings_ui.memory_page.explorer.team;
        team.requested = true;
        let (drafts, published) = (team.drafts.start(), team.published.start());
        cx.notify();
        self.memory_post(&["memory", "team"], json!({"command": "drafts"}), 30, cx, move |this, result, cx| {
            let result = result.map_err(|e| Hangar::fetch_failure(&e))
                .and_then(|v| serde_json::from_value::<TeamDrafts>(v).map_err(|_| tr("invalid_response")));
            if this.settings_ui.memory_page.explorer.team.drafts.finish(drafts, result) { this.memory_team_loaded(cx); }
            cx.notify();
        });
        self.memory_post(&["memory", "team"], json!({"command": "published"}), 60, cx, move |this, result, cx| {
            let result = result.map_err(|e| Hangar::fetch_failure(&e))
                .and_then(|v| serde_json::from_value::<TeamPublished>(v).map_err(|_| tr("invalid_response")));
            if this.settings_ui.memory_page.explorer.team.published.finish(published, result) { this.memory_team_loaded(cx); }
            cx.notify();
        });
    }

    /// Uma das listas chegou: abre o primeiro item e pergunta quantas pessoas veem cada vínculo.
    fn memory_team_loaded(&mut self, cx: &mut Context<Self>) {
        let team = &mut self.settings_ui.memory_page.explorer.team;
        // Abre o primeiro item só com as duas listas de volta: os rascunhos vêm antes das decisões publicadas.
        if team.selected.is_none() && team.drafts.value.is_some() && team.published.value.is_some() {
            team.selected = team.drafts.ok().and_then(|d| d.drafts.first()).map(|d| TeamPick::Draft(d.project.clone()))
                .or_else(|| team.published.ok().and_then(|p| p.items.iter().find_map(|i| i.decisions.first().map(|d| TeamPick::Decision(i.project.clone(), d.id.clone())))));
        }
        let mut bound: Vec<String> = team.published.ok().map(|p| p.items.iter().map(|i| i.project.clone()).collect()).unwrap_or_default();
        bound.extend(team.drafts.ok().map(|d| d.drafts.iter().filter(|d| d.binding.is_some()).map(|d| d.project.clone()).collect::<Vec<_>>()).unwrap_or_default());
        for project in bound {
            if !self.settings_ui.memory_page.explorer.team.asked.insert(project.clone()) { continue; }
            let id = project.clone();
            self.memory_post(&["memory", "team"], json!({"project": project, "command": {"op": "status"}}), 60, cx, move |this, result, cx| {
                // Sem a consulta, a tela só deixa de dizer quantas pessoas veem; o resto funciona.
                let Ok(status) = result.map_err(|_| ()).and_then(|v| serde_json::from_value::<TeamStatus>(v).map_err(|_| ())) else { return };
                let team = &mut this.settings_ui.memory_page.explorer.team;
                if let Some(binding) = status.binding { team.cards.insert(id.clone(), binding.project); }
                if let Some(registry) = status.registry { team.audience.insert(id, registry.audience.len()); }
                cx.notify();
            });
        }
    }

    /// A linha da empresa no lugar da pasta: o registro, a equipe, quantas pessoas e "Quem vê".
    pub(super) fn render_memory_team_tools(&mut self, cx: &mut Context<Self>) -> Div {
        let ex = &self.settings_ui.memory_page.explorer;
        let orgs = ex.places.ok().map(|p| p.team.orgs.clone()).unwrap_or_default();
        let row = div().mt(px(6.)).flex().flex_wrap().items_center().gap(px(6.)).text_size(px(12.)).text_color(theme::faint());
        let Some((project, team, org)) = ex.team.first_binding(&orgs) else {
            return row.child(tr(if ex.team.drafts.loading || ex.team.published.loading { "loading" } else { "memory_page_team_no_binding" }));
        };
        let people = ex.team.audience.get(&project).copied();
        let mut text = tr("memory_page_team_registry").replace("{empresa}", &org).replace("{equipe}", &team);
        if let Some(n) = people {
            text.push_str(" · ");
            text.push_str(&if n == 1 { tr("memory_page_team_people_one") } else { tr("memory_page_team_people").replace("{n}", &n.to_string()) });
        }
        row.child(text).child(div().id("memory-team-who").px(px(2.)).text_size(px(12.)).text_color(theme::accent_text()).cursor_pointer().hover(|s| s.underline())
            .child(tr("memory_page_team_who")).on_click(cx.listener(move |this, _, window, cx| this.memory_team_panel(project.clone(), PageOpen::Access, window, cx))))
    }

    pub(super) fn render_memory_team_list(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let ex = &self.settings_ui.memory_page.explorer;
        let team = &ex.team;
        if !team.requested && ex.place == Some(PlaceKey::Team) { self.load_memory_team(cx); return div(); }
        let ex = &self.settings_ui.memory_page.explorer;
        let team = &ex.team;
        if let (Some(Err(error)), _) | (_, Some(Err(error))) = (&team.drafts.value, &team.published.value) {
            let error = error.clone();
            return div().py(px(22.)).flex().flex_col().items_center().gap(px(10.)).text_size(px(13.)).text_color(theme::muted()).whitespace_normal()
                .child(tr("memory_page_list_failed").replace("{erro}", &error))
                .child(small("memory-team-retry", Look::Plain).child(tr("retry")).on_click(cx.listener(|this, _, _, cx| this.load_memory_team(cx))));
        }
        let (Some(drafts), Some(published)) = (team.drafts.ok(), team.published.ok()) else {
            return div().py(px(22.)).flex().justify_center().text_size(px(13.)).text_color(theme::faint()).child(tr("loading"));
        };
        let now = chrono::Local::now();
        let kind_ok = ex.kind.is_none_or(|k| k == "decision");
        let query = ex.query.clone();
        let mut rows = Vec::new();
        for (n, item) in drafts.drafts.iter().enumerate() {
            let title = item.draft["title"].as_str().unwrap_or_default().to_owned();
            let body = item.draft["body"].as_str().unwrap_or_default().to_owned();
            if !kind_ok || !matches_query(&query, &title, &body) { continue; }
            let pick = TeamPick::Draft(item.project.clone());
            let selected = team.selected.as_ref() == Some(&pick);
            rows.push(note_row(Row { id: SharedString::from(format!("memory-team-draft-{n}")), kind: "decision".into(), title, excerpt: body,
                draft: true, pinned: false, uses: None, when: item.label.clone(), selected, shown: 1. })
                .on_click(cx.listener(move |this, _, _, cx| this.memory_team_pick(pick.clone(), cx))));
        }
        for item in &published.items {
            for (n, decision) in item.decisions.iter().enumerate() {
                if !kind_ok || !matches_query(&query, &decision.title, &decision.body) { continue; }
                let pick = TeamPick::Decision(item.project.clone(), decision.id.clone());
                let selected = team.selected.as_ref() == Some(&pick);
                let when = parse_when(&decision.updated_at).map(|at| when_short(at, now)).unwrap_or_default();
                rows.push(note_row(Row { id: SharedString::from(format!("memory-team-{}-{n}", item.project)), kind: "decision".into(),
                    title: decision.title.clone(), excerpt: decision.body.clone(), draft: false, pinned: false, uses: None, when, selected, shown: 1. })
                    .on_click(cx.listener(move |this, _, _, cx| this.memory_team_pick(pick.clone(), cx))));
            }
        }
        if rows.is_empty() {
            let key = if !query.is_empty() || ex.kind.is_some() { "memory_page_empty_filter" } else { "memory_page_team_empty" };
            return div().py(px(22.)).px(px(10.)).flex().justify_center().text_size(px(13.)).text_color(theme::faint()).whitespace_normal().text_center().child(tr(key));
        }
        let offline = published.items.iter().any(|i| !i.online);
        div().flex().flex_col().children(rows)
            .when(offline, |el| el.child(div().px(px(10.)).pt(px(8.)).text_size(px(12.)).text_color(theme::faint()).whitespace_normal().child(tr("memory_page_team_offline"))))
    }

    fn memory_team_pick(&mut self, pick: TeamPick, cx: &mut Context<Self>) {
        let ex = &mut self.settings_ui.memory_page.explorer;
        (ex.team.selected, ex.team.review, ex.team.panel) = (Some(pick), None, None);
        (ex.failure, ex.hold, ex.released) = (None, None, None);
        cx.notify();
    }

    /// O painel da equipe que já existia, para o projeto: o formulário, a lista do registro ou "Quem vê".
    fn memory_team_panel(&mut self, project: String, open: PageOpen, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let runtime = self.runtime.clone();
        let weak = cx.entity().downgrade();
        let close: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |_, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.settings_ui.memory_page.explorer.team.panel = None;
                this.settings_ui.memory_page.explorer.failure = None;
                // O painel pode ter salvo, publicado ou retirado: as listas voltam do servidor.
                this.settings_ui.memory_page.explorer.team.requested = false;
                this.load_memory_places(cx);
                cx.notify();
            });
        });
        let panel = cx.new(|cx| TeamPanel::for_page(api, runtime, project, open, close, window, cx));
        self.settings_ui.memory_page.explorer.team.panel = Some(panel);
        cx.notify();
    }

    pub(super) fn render_memory_team_detail(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let ex = &self.settings_ui.memory_page.explorer;
        if let Some(panel) = ex.team.panel.clone() {
            let failure = ex.failure.clone();
            return div().flex().flex_col().gap(px(10.)).px(px(24.)).py(px(22.)).text_size(px(13.))
                .children(failure.map(|f| div().text_size(px(12.5)).text_color(theme::danger_text()).whitespace_normal().child(f)))
                .child(panel);
        }
        let orgs = ex.places.ok().map(|p| p.team.orgs.clone()).unwrap_or_default();
        let busy = ex.busy;
        let failure = ex.failure.clone();
        let pane = div().flex().flex_col().gap(px(14.)).px(px(24.)).py(px(22.));
        let team = &ex.team;
        let what = what_can(vec![tr("memory_page_team_what")]);
        match team.selected.clone() {
            Some(TeamPick::Draft(project)) => {
                let Some(item) = team.draft(&project).cloned() else { return pane.child(team_empty()) };
                let title = item.draft["title"].as_str().unwrap_or_default().to_owned();
                let body = item.draft["body"].as_str().unwrap_or_default().to_owned();
                let source = match item.source.as_deref() {
                    Some(agent) => tr("memory_page_team_from_agent").replace("{agente}", &provider_name(agent)).replace("{projeto}", &item.label),
                    None => tr("memory_page_team_from_you").replace("{projeto}", &item.label),
                };
                let people = team.audience.get(&project).copied();
                let who = item.binding.as_ref().map(|b| audience_line(&b.name, &org_name(&orgs, &b.org), people))
                    .unwrap_or_else(|| tr("memory_page_team_not_bound"));
                let review = team.review.as_ref().filter(|r| r.project == project).map(|r| (r.people, item.binding.as_ref().map(|b| b.name.clone()).unwrap_or_default()));
                let hold_key = format!("team:draft:{project}");
                let (holding, level) = self.memory_team_hold(&hold_key, window, cx);
                let bound = item.binding.is_some();
                let edit_project = project.clone();
                let edit_draft = item.draft.clone();
                let review_project = project.clone();
                let acts = div().flex().flex_wrap().items_center().gap(px(6.))
                    .child(small("memory-team-review", Look::Primary).disabled(busy.is_some() || !bound).when(!bound, |el| el.opacity(0.45))
                        .child(tr(if busy == Some(Busy::Publish) { "memory_page_team_checking" } else { "memory_page_team_review" }))
                        .on_click(cx.listener(move |this, _, window, cx| this.memory_team_review(review_project.clone(), window, cx))))
                    .child(small("memory-team-edit", Look::Plain).disabled(busy.is_some()).child(tr("memory_page_team_edit"))
                        .on_click(cx.listener(move |this, _, window, cx| this.memory_team_panel(edit_project.clone(), PageOpen::Edit(edit_draft.clone()), window, cx))))
                    .child(hold_button(SharedString::from(format!("memory-team-discard-{project}")), tr("memory_page_team_discard_hold"),
                        tr("memory_page_team_discard_label").replace("{titulo}", &title), level, holding, window, cx,
                        move |this: &mut Hangar, focus, window, cx| this.memory_start_hold(hold_key.clone(), focus, window, cx),
                        |this: &mut Hangar, cx| this.memory_stop_hold(cx)).ml_auto());
                let confirm = review.map(|(people, name)| confirm_box(
                    tr("memory_page_team_publish_title").replace("{equipe}", &name),
                    if people == 1 { tr("memory_page_team_publish_text_one") } else { tr("memory_page_team_publish_text").replace("{n}", &people.to_string()) },
                    small("memory-team-publish-no", Look::Ghost).child(tr("memory_page_cancel"))
                        .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.memory_page.explorer.team.review = None; cx.notify(); })).into_any_element(),
                    small("memory-team-publish-yes", Look::Primary).disabled(busy.is_some()).child(tr("memory_page_team_publish"))
                        .on_click(cx.listener(|this, _, _, cx| this.memory_team_publish(cx))).into_any_element()))
                    .map(|el| entering(SharedString::from(format!("memory-team-review-{project}")), el, window, cx));
                pane.child(div().flex().items_center().gap(px(8.)).child(kind_chip("decision")).child(tag(tr("memory_page_team_draft_only_you"), true)))
                    .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).line_height(relative(1.3)).text_color(theme::text()).whitespace_normal().child(title))
                    .child(div().text_size(px(13.5)).line_height(relative(1.6)).text_color(theme::body_text()).whitespace_normal().child(body))
                    .child(team_facts(source, who))
                    .children(failure.map(|f| div().text_size(px(12.5)).text_color(theme::danger_text()).whitespace_normal().child(f)))
                    .child(acts)
                    .children(confirm)
                    .child(what)
            }
            Some(TeamPick::Decision(project, id)) => {
                let Some((item, decision)) = team.published.ok().and_then(|p| p.items.iter().find(|i| i.project == project))
                    .and_then(|i| i.decisions.iter().find(|d| d.id == id).map(|d| (i.clone(), d.clone()))) else { return pane.child(team_empty()) };
                let date = parse_when(&decision.updated_at).map(|d| d.format("%d/%m").to_string()).unwrap_or_default();
                let source = tr("memory_page_team_published_by").replace("{autor}", &decision.author).replace("{data}", &date);
                let who = audience_line(&item.name, &item.org_name, team.audience.get(&project).copied());
                let hold_key = format!("team:dec:{project}:{id}");
                let (holding, level) = self.memory_team_hold(&hold_key, window, cx);
                let revise_project = project.clone();
                let acts = div().flex().flex_wrap().items_center().gap(px(6.))
                    .child(small("memory-team-revise", Look::Plain).disabled(busy.is_some()).child(tr("memory_page_team_revise"))
                        .on_click(cx.listener(move |this, _, window, cx| this.memory_team_panel(revise_project.clone(), PageOpen::Status, window, cx))))
                    .when(decision.can_revise, |el| el.child(hold_button(SharedString::from(format!("memory-team-withdraw-{id}")), tr("memory_page_team_withdraw_hold"),
                        tr("memory_page_team_withdraw_label").replace("{titulo}", &decision.title), level, holding, window, cx,
                        move |this: &mut Hangar, focus, window, cx| this.memory_start_hold(hold_key.clone(), focus, window, cx),
                        |this: &mut Hangar, cx| this.memory_stop_hold(cx)).ml_auto()));
                pane.child(div().flex().items_center().gap(px(8.)).child(kind_chip("decision")).child(tag(tr("memory_page_team_published_tag"), false)))
                    .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).line_height(relative(1.3)).text_color(theme::text()).whitespace_normal().child(decision.title.clone()))
                    .child(div().text_size(px(13.5)).line_height(relative(1.6)).text_color(theme::body_text()).whitespace_normal().child(decision.body.clone()))
                    .child(team_facts(source, who))
                    .children(failure.map(|f| div().text_size(px(12.5)).text_color(theme::danger_text()).whitespace_normal().child(f)))
                    .child(acts)
                    .child(what)
            }
            None => pane.child(team_empty()),
        }
    }

    fn memory_team_hold(&self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> (bool, f32) {
        let ex = &self.settings_ui.memory_page.explorer;
        let level = hold_level(ex.hold.as_ref().filter(|h| h.key == key).map(|h| h.since),
            ex.released.as_ref().filter(|(k, _, _)| k == key).map(|(_, at, level)| (*at, *level)), window, cx);
        (ex.hold.as_ref().is_some_and(|h| h.key == key), level)
    }

    /// "Conferir e publicar": a prévia do servidor traz a prova e quem vai ver. Sem o porquê, o formulário abre antes.
    fn memory_team_review(&mut self, project: String, window: &mut Window, cx: &mut Context<Self>) {
        let ex = &self.settings_ui.memory_page.explorer;
        let Some(item) = ex.team.draft(&project).cloned() else { return };
        let Some(binding) = item.binding.clone() else { return };
        if item.draft["rationale"].as_str().is_none_or(|r| r.trim().is_empty()) {
            self.settings_ui.memory_page.explorer.failure = Some(tr("memory_page_team_need_reason"));
            self.memory_team_panel(project, PageOpen::Edit(item.draft), window, cx);
            return;
        }
        let ex = &mut self.settings_ui.memory_page.explorer;
        (ex.busy, ex.failure) = (Some(Busy::Publish), None);
        cx.notify();
        let command = json!({"op": "preview", "draft": item.draft, "project": binding.project});
        self.memory_post(&["memory", "team"], json!({"project": project, "command": command}), 90, cx, move |this, result, cx| {
            let ex = &mut this.settings_ui.memory_page.explorer;
            ex.busy = None;
            let status = result.map_err(|e| Hangar::fetch_failure(&e)).and_then(|v| serde_json::from_value::<TeamStatus>(v).map_err(|_| tr("invalid_response")));
            match status.map(|s| s.registry) {
                Ok(Some(registry)) if registry.preview.is_some() => {
                    let people = registry.audience.len();
                    ex.team.audience.insert(project.clone(), people);
                    if let Some(preview) = registry.preview {
                        ex.team.review = Some(Review { project, draft: preview.draft, token: preview.token, people });
                    }
                }
                Ok(_) => ex.failure = Some(tr("memory_page_team_offline")),
                Err(error) => ex.failure = Some(tr("memory_page_team_failed").replace("{erro}", &error)),
            }
            cx.notify();
        });
    }

    fn memory_team_publish(&mut self, cx: &mut Context<Self>) {
        let ex = &self.settings_ui.memory_page.explorer;
        let Some(review) = &ex.team.review else { return };
        let Some(binding) = ex.team.draft(&review.project).and_then(|d| d.binding.clone()) else { return };
        let (project, name) = (review.project.clone(), binding.name.clone());
        let command = json!({"op": "publish", "draft": review.draft, "token": review.token, "project": binding.project});
        let ex = &mut self.settings_ui.memory_page.explorer;
        (ex.busy, ex.failure) = (Some(Busy::Publish), None);
        cx.notify();
        self.memory_post(&["memory", "team"], json!({"project": project, "command": command}), 90, cx, move |this, result, cx| {
            let ex = &mut this.settings_ui.memory_page.explorer;
            ex.busy = None;
            match result {
                Ok(_) => {
                    ex.team.reset();
                    this.memory_page_toast(tr("memory_page_team_published").replace("{equipe}", &name), cx);
                    this.load_memory_places(cx);
                    this.load_memory_team(cx);
                }
                Err(error) => ex.failure = Some(tr("memory_page_team_failed").replace("{erro}", &Hangar::fetch_failure(&error))),
            }
            cx.notify();
        });
    }

    /// Segurou até o fim: descarta o rascunho do projeto ou retira a decisão publicada.
    pub(super) fn memory_team_hold_done(&mut self, key: String, cx: &mut Context<Self>) {
        let ex = &self.settings_ui.memory_page.explorer;
        let (project, command, done) = if let Some(project) = key.strip_prefix("draft:") {
            let card = ex.team.draft(project).and_then(|d| d.binding.as_ref().map(|b| b.project.clone()));
            (project.to_owned(), json!({"op": "draft", "draft": null, "project": card}), "memory_page_team_discarded")
        } else if let Some((project, id)) = key.strip_prefix("dec:").and_then(|rest| rest.split_once(':')) {
            let Some(decision) = ex.team.published.ok().and_then(|p| p.items.iter().find(|i| i.project == project))
                .and_then(|i| i.decisions.iter().find(|d| d.id == id)) else { return };
            let card = self.memory_team_card(project);
            (project.to_owned(), json!({"op": "withdraw", "id": id, "expected_revision": decision.revision, "project": card}), "memory_page_team_withdrawn")
        } else { return };
        let ex = &mut self.settings_ui.memory_page.explorer;
        (ex.busy, ex.failure) = (Some(Busy::Discard), None);
        cx.notify();
        self.memory_post(&["memory", "team"], json!({"project": project, "command": command}), 90, cx, move |this, result, cx| {
            let ex = &mut this.settings_ui.memory_page.explorer;
            ex.busy = None;
            match result {
                Ok(_) => {
                    ex.team.reset();
                    this.memory_page_toast(tr(done), cx);
                    this.load_memory_places(cx);
                    this.load_memory_team(cx);
                }
                Err(error) => ex.failure = Some(tr("memory_page_team_failed").replace("{erro}", &Hangar::fetch_failure(&error))),
            }
            cx.notify();
        });
    }

    /// O projeto do cartão do vínculo, que o comando leva por dentro; vem do rascunho ou da consulta.
    fn memory_team_card(&self, project: &str) -> Option<String> {
        let team = &self.settings_ui.memory_page.explorer.team;
        team.draft(project).and_then(|d| d.binding.as_ref().map(|b| b.project.clone()))
            .or_else(|| team.cards.get(project).cloned())
    }

    /// Escrever uma decisão pela caixa de cima: vira o rascunho do primeiro projeto ligado.
    pub(super) fn memory_team_teach(&mut self, text: String, cx: &mut Context<Self>) {
        let ex = &self.settings_ui.memory_page.explorer;
        let orgs = ex.places.ok().map(|p| p.team.orgs.clone()).unwrap_or_default();
        let Some((project, _, _)) = ex.team.first_binding(&orgs) else {
            self.settings_ui.memory_page.explorer.teach_failure = Some(tr("memory_page_team_no_binding"));
            cx.notify();
            return;
        };
        if let Some(existing) = ex.team.draft(&project) {
            let label = existing.label.clone();
            self.settings_ui.memory_page.explorer.teach_failure = Some(tr("memory_page_team_has_draft").replace("{projeto}", &label));
            cx.notify();
            return;
        }
        let card = self.memory_team_card(&project);
        let draft = json!({"id": null, "expected_revision": 0, "title": super::explorer::teach_title(&text), "body": text, "rationale": "", "applies_to": ""});
        let ex = &mut self.settings_ui.memory_page.explorer;
        (ex.busy, ex.teach_failure) = (Some(Busy::Teach), None);
        cx.notify();
        self.memory_post(&["memory", "team"], json!({"project": project, "command": {"op": "draft", "draft": draft, "project": card}}), 60, cx, move |this, result, cx| {
            let ex = &mut this.settings_ui.memory_page.explorer;
            ex.busy = None;
            match result {
                Ok(_) => {
                    ex.team.reset();
                    ex.team.selected = Some(TeamPick::Draft(project));
                    ex.clear_teach_later();
                    this.memory_page_toast(tr("memory_page_team_drafted"), cx);
                    this.load_memory_places(cx);
                    this.load_memory_team(cx);
                }
                Err(error) => ex.teach_failure = Some(tr("memory_page_team_failed").replace("{erro}", &Hangar::fetch_failure(&error))),
            }
            cx.notify();
        });
    }
}

fn team_facts(source: String, who: String) -> Div {
    let fact = |label: String, value: String| div().flex().gap(px(10.)).text_size(px(12.5))
        .child(div().w(px(110.)).flex_shrink_0().text_color(theme::faint()).child(label))
        .child(div().flex_1().min_w_0().text_color(theme::body_text()).whitespace_normal().child(value));
    div().flex().flex_col().gap(px(8.)).px(px(14.)).py(px(12.)).rounded(px(12.)).bg(s2()).shadow(vec![ring(theme::settings_card_border())])
        .child(fact(tr("memory_page_fact_source"), source))
        .child(fact(tr("memory_page_team_fact_who"), who))
}

fn team_empty() -> Div {
    div().flex_1().min_h(px(240.)).p(px(30.)).flex().items_center().justify_center()
        .child(div().flex().flex_col().items_center().text_size(px(13.)).text_color(theme::faint()).text_center()
            .child(div().size(px(44.)).mb(px(10.)).rounded(px(14.)).bg(super::super::page_kit::s3()).flex().items_center().justify_center().child(svg_icon(ICON_TEAM, 20., theme::muted())))
            .child(div().mb(px(4.)).font_weight(FontWeight::MEDIUM).text_color(theme::body_text()).child(tr("memory_page_team_pick")))
            .child(div().whitespace_normal().child(tr("memory_page_team_pick_text"))))
}

#[cfg(test)]
mod tests {
    use super::{audience_line, matches_query};

    #[test]
    fn who_will_see_counts_people_only_when_known() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!(audience_line("Web", "PMédico", Some(6)), "equipe Web na PMédico · 6 pessoas");
        assert_eq!(audience_line("Web", "PMédico", None), "equipe Web na PMédico");
        assert!(matches_query("ROLLBACK", "Migration sempre com rollback", ""));
        assert!(!matches_query("nginx", "Migration", "banco"));
    }
}
