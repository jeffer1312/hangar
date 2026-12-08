//! Os 9 passos do tour, na ordem, cada um com a condição de que a ação dele possa acontecer agora. Passo sem condição
//! sai do tour e vira dica, oferecida quando a condição surgir; o primeiro, sem ela, só some.
use std::collections::BTreeSet;
use super::{anchors, Step};

/// O que o app tem agora e decide quais passos cabem.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// Sessões na lista, de todas as máquinas.
    pub sessions: usize,
    /// Contas Claude da máquina da sessão aberta; `None` enquanto a lista não chegou nem falhou.
    pub accounts: Option<usize>,
    /// Uma conta Codex na mesma lista: o anel leva a conversa para ela.
    pub codex: bool,
    /// `None` enquanto a configuração do ditado não foi lida nem falhou.
    pub transcription: Option<bool>,
    /// Agente da sessão aberta e legível.
    pub open: Option<Agent>,
}

impl Snapshot {
    /// Contas e transcrição resolvidas, lidas ou com a leitura falhada. Antes disso os passos delas virariam dica para quem
    /// as tem.
    pub fn known(&self) -> bool { self.accounts.is_some() && self.transcription.is_some() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agent { Claude, Codex, Other }

impl Agent {
    pub fn of(provider: &str) -> Self {
        match provider { "claude" => Agent::Claude, "codex" => Agent::Codex, _ => Agent::Other }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Need { EmptyList, Sessions(usize), Accounts, Nothing, OpenSession, Transcription, ClaudeOrCodex }

impl Need {
    fn holds(self, s: &Snapshot) -> bool {
        match self {
            Need::EmptyList => s.sessions == 0,
            Need::Sessions(n) => s.sessions >= n,
            // O anel e o microfone só existem no compositor de uma sessão aberta, não na tela inicial.
            Need::Accounts => s.open.is_some() && (s.accounts.is_some_and(|n| n >= 2) || s.codex),
            Need::Nothing => true,
            Need::OpenSession => s.open.is_some(),
            Need::Transcription => s.open.is_some() && s.transcription == Some(true),
            Need::ClaudeOrCodex => matches!(s.open, Some(Agent::Claude | Agent::Codex)),
        }
    }
}

/// Id do passo de Shift+Tab: no Claude e no Codex ele troca o modo (`ctl-mode`).
pub const PERMISSION: &str = "permission";

const fn step(id: &'static str, anchor: &'static str, title_key: &'static str, body_key: &'static str) -> Step {
    Step { id, anchor, title_key, body_key }
}

/// Os ids são os de `TourEvent::step`. `SESSION_ROW` é a família: a linha certa sai na hora de desenhar.
const TOUR: [(Step, Need); 9] = [
    (step("new", anchors::NEW_SESSION, "tour_new_title", "tour_new_body"), Need::EmptyList),
    (step("menu", anchors::SESSION_ROW, "tour_menu_title", "tour_menu_body"), Need::Sessions(1)),
    (step("group", anchors::SESSION_ROW, "tour_group_title", "tour_group_body"), Need::Sessions(2)),
    (step("account", anchors::COMPOSER_ACCOUNT, "tour_account_title", "tour_account_body"), Need::Accounts),
    (step("search", anchors::TOPBAR_SEARCH, "tour_search_title", "tour_search_body"), Need::Nothing),
    (step("number", anchors::SESSION_ROW, "tour_number_title", "tour_number_body"), Need::Sessions(2)),
    (step("attach", anchors::COMPOSER, "tour_attach_title", "tour_attach_body"), Need::OpenSession),
    (step("dictation", anchors::DICTATION_TOGGLE, "tour_dictation_title", "tour_dictation_body"), Need::Transcription),
    (step(PERMISSION, anchors::CTL_MODE, "tour_permission_title", "tour_permission_body"), Need::ClaudeOrCodex),
];

/// Os passos que entram no tour e os que viram dica, na ordem.
fn split(s: &Snapshot) -> (Vec<Step>, Vec<(Step, Need)>) {
    let (mut steps, mut tips) = (Vec::new(), Vec::new());
    for (step, need) in TOUR {
        if need.holds(s) { steps.push(step); } else if need != Need::EmptyList { tips.push((step, need)); }
    }
    (steps, tips)
}

/// A dica do celular: aparece com o primeiro celular conectado (`tour::has_phone`).
pub const PRESENCE: &str = "presence";

/// Dica própria. `on_sight`: a condição é a peça estar na tela, e a âncora só é desenhada enquanto ela vale; as outras
/// entram na fila chamadas de onde a condição passa a valer.
#[derive(Clone, Copy, Debug)]
pub struct Tip { pub step: Step, pub on_sight: bool }

const fn sighted(step: Step) -> Tip { Tip { step, on_sight: true } }

const fn called(step: Step) -> Tip { Tip { step, on_sight: false } }

/// As dicas próprias, fora do tour: cada uma aparece uma vez, presa à peça dela.
pub const TIPS: [Tip; 49] = [
    sighted(step("resource-catalog", anchors::RESOURCE_CATALOG, "tour_tip_catalog_title", "tour_tip_catalog_body")),
    sighted(step("limit-switch", anchors::LIMIT_SWITCH, "tour_tip_limit_switch_title", "tour_tip_limit_switch_body")),
    sighted(step("queue-direct", anchors::QUEUE_PANEL, "tour_tip_queue_title", "tour_tip_queue_body")),
    sighted(step("cite", anchors::CITE, "tour_tip_cite_title", "tour_tip_cite_body")),
    called(step("history", anchors::COMPOSER, "tour_tip_history_title", "tour_tip_history_body")),
    called(step("tab-preview", anchors::SESSION_ROW, "tour_tip_tab_preview_title", "tour_tip_tab_preview_body")),
    called(step("reorder", anchors::SESSION_ROW, "tour_tip_reorder_title", "tour_tip_reorder_body")),
    sighted(step("kids", anchors::TAB_KIDS, "tour_tip_kids_title", "tour_tip_kids_body")),
    sighted(step("rename", anchors::RENAME_APPLY, "tour_tip_rename_title", "tour_tip_rename_body")),
    sighted(step("rail", anchors::RAIL, "tour_tip_rail_title", "tour_tip_rail_body")),
    sighted(step("git", anchors::COMPOSER_GIT, "tour_tip_git_title", "tour_tip_git_body")),
    sighted(step("pick-element", anchors::PICK_ELEMENT, "tour_tip_pick_title", "tour_tip_pick_body")),
    called(step(PRESENCE, anchors::TOPBAR_PRESENCE, "tour_tip_presence_title", "tour_tip_presence_body")),
    called(step("slash", anchors::COMPOSER, "tour_tip_slash_title", "tour_tip_slash_body")),
    sighted(step("model", anchors::CTL_MODEL, "tour_tip_model_title", "tour_tip_model_body")),
    sighted(step("scheduled", anchors::SCHEDULED_TASKS, "tour_tip_scheduled_title", "tour_tip_scheduled_body")),
    sighted(step("scheduled-badge", anchors::SCHEDULED_BADGE, "tour_tip_scheduled_badge_title", "tour_tip_scheduled_badge_body")),
    sighted(step("scheduled-machines", anchors::SCHEDULED_MACHINES, "tour_tip_scheduled_machines_title", "tour_tip_scheduled_machines_body")),
    sighted(step("reviews", anchors::TOPBAR_REVIEWS, "tour_tip_reviews_title", "tour_tip_reviews_body")),
    sighted(step("company-invites", anchors::TOPBAR_COMPANY_INVITES, "tour_tip_company_invites_title", "tour_tip_company_invites_body")),
    sighted(step("pair-access", anchors::PAIR_ACCESS, "tour_tip_pair_access_title", "tour_tip_pair_access_body")),
    sighted(step("side-review", anchors::SIDE_REVIEW, "tour_tip_side_review_title", "tour_tip_side_review_body")),
    sighted(step("media", anchors::SIDE_MEDIA, "tour_tip_media_title", "tour_tip_media_body")),
    sighted(step("side-questions", anchors::SIDE_QUESTIONS, "tour_tip_side_questions_title", "tour_tip_side_questions_body")),
    sighted(step("row-layout", anchors::ROW_LAYOUT, "tour_tip_row_layout_title", "tour_tip_row_layout_body")),
    sighted(step("connect-email", anchors::CONNECT_EMAIL, "tour_tip_connect_email_title", "tour_tip_connect_email_body")),
    sighted(step("connect-phones", anchors::CONNECT_PHONES, "tour_tip_connect_phones_title", "tour_tip_connect_phones_body")),
    sighted(step("group-tag", anchors::GROUP_TAG, "tour_tip_group_tag_title", "tour_tip_group_tag_body")),
    sighted(step("filter-chips", anchors::FILTER_CHIPS, "tour_tip_filter_chips_title", "tour_tip_filter_chips_body")),
    sighted(step("session-description", anchors::SESSION_DESCRIPTION, "tour_tip_session_description_title", "tour_tip_session_description_body")),
    sighted(step("browser-tabs", anchors::BROWSER_TABS, "tour_tip_tabs_title", "tour_tip_tabs_body")),
    sighted(step("browser-downloads", anchors::BROWSER_DOWNLOADS, "tour_tip_downloads_title", "tour_tip_downloads_body")),
    sighted(step("browser-use", anchors::BROWSER_USE, "tour_tip_browser_use_title", "tour_tip_browser_use_body")),
    sighted(step("browser-popout", anchors::BROWSER_POPOUT, "tour_tip_browser_popout_title", "tour_tip_browser_popout_body")),
    sighted(step("codex-hooks", anchors::CODEX_HOOKS, "tour_tip_codex_hooks_title", "tour_tip_codex_hooks_body")),
    sighted(step("agy-account", anchors::CREATE_AGY_ACCOUNT, "tour_tip_agy_account_title", "tour_tip_agy_account_body")),
    sighted(step("costs-week", anchors::COSTS_WEEK, "tour_tip_costs_week_title", "tour_tip_costs_week_body")),
    sighted(step("health-icon", anchors::HEALTH_ICON, "tour_tip_health_icon_title", "tour_tip_health_icon_body")),
    sighted(step("health-machines", anchors::HEALTH_MACHINES, "tour_tip_health_machines_title", "tour_tip_health_machines_body")),
    sighted(step("company", anchors::COMPANY, "tour_tip_company_title", "tour_tip_company_body")),
    sighted(step("company-photo", anchors::COMPANY_PHOTO, "tour_tip_company_photo_title", "tour_tip_company_photo_body")),
    sighted(step("webhooks", anchors::WEBHOOKS, "tour_tip_webhooks_title", "tour_tip_webhooks_body")),
    sighted(step("visual", anchors::VISUAL_SCREENS, "tour_tip_visual_title", "tour_tip_visual_body")),
    sighted(step("context-card", anchors::CONTEXT_CARD, "tour_tip_context_card_title", "tour_tip_context_card_body")),
    sighted(step("expanded-top-actions", anchors::EXPANDED_TOP_ACTIONS, "tour_tip_expanded_top_actions_title", "tour_tip_expanded_top_actions_body")),
    sighted(step("themes", anchors::THEMES_GALLERY, "tour_tip_themes_title", "tour_tip_themes_body")),
    sighted(step("machine-move", anchors::MACHINE_MOVE, "tour_tip_machine_move_title", "tour_tip_machine_move_body")),
    sighted(step("integrations-found", anchors::INTEGRATIONS_FOUND, "tour_tip_integrations_found_title", "tour_tip_integrations_found_body")),
    sighted(step("central-home", anchors::TOPBAR_CENTRAL, "tour_tip_central_home_title", "tour_tip_central_home_body")),
];

pub fn tip(id: &str) -> Option<Step> { TIPS.into_iter().find(|tip| tip.step.id == id).map(|tip| tip.step) }

/// Id da dica nascida de um passo, para não se confundir com as dicas próprias no visto.
pub fn tip_id(step: &Step) -> String { format!("tour-{}", step.id) }

/// Planeja o tour com a lista lida e guarda os passos que viraram dica até a condição deles chegar.
#[derive(Default)]
pub struct Planner { list_read: bool, planned: bool, waiting: Vec<(Step, Need)> }

impl Planner {
    /// Marca que a primeira lista chegou; devolve `true` apenas na primeira vez.
    pub fn list_read(&mut self) -> bool { !std::mem::replace(&mut self.list_read, true) }

    /// A lista já chegou e o tour ainda não foi planejado.
    pub fn due(&self) -> bool { self.list_read && !self.planned }

    /// "Ver o tour de novo": planeja outra vez assim que o retrato for conhecido.
    pub fn replan(&mut self) { self.planned = false; }

    /// Os passos do tour. Os que ficaram de fora esperam como dica, salvo a dica já vista (`tips`): com o tour já visto,
    /// é ela que sobrevive a reabrir o app.
    pub fn plan(&mut self, s: &Snapshot, tips: &BTreeSet<String>) -> Vec<Step> {
        let (steps, mut waiting) = split(s);
        waiting.retain(|(step, _)| !tips.contains(&tip_id(step)));
        self.planned = true;
        self.waiting = waiting;
        steps
    }

    pub fn waiting(&self) -> bool { !self.waiting.is_empty() }

    /// Os passos guardados cuja condição chegou; saem da espera.
    pub fn ready(&mut self, s: &Snapshot) -> Vec<Step> {
        let (ready, waiting): (Vec<_>, Vec<_>) = self.waiting.drain(..).partition(|(_, need)| need.holds(s));
        self.waiting = waiting;
        ready.into_iter().map(|(step, _)| step).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tour::{state::Seen, Choice, Tour, TourEvent};

    fn ids(steps: &[Step]) -> Vec<&'static str> { steps.iter().map(|s| s.id).collect() }

    fn tip_ids(s: &Snapshot) -> Vec<&'static str> { split(s).1.iter().map(|(step, _)| step.id).collect() }

    const FULL: Snapshot = Snapshot { sessions: 2, accounts: Some(2), codex: false, transcription: Some(true), open: Some(Agent::Claude) };

    #[test]
    fn unknown_accounts_or_transcription_do_not_plan() {
        assert!(!Snapshot { accounts: None, ..FULL }.known(), "contas ainda não lidas");
        assert!(!Snapshot { transcription: None, ..FULL }.known(), "ditado ainda não lido");
        assert!(FULL.known());
    }

    #[test]
    fn resolved_with_two_accounts_keeps_the_ring_in_the_tour() {
        assert!(ids(&split(&FULL).0).contains(&"account"));
        assert!(ids(&split(&FULL).0).contains(&"dictation"));
    }

    #[test]
    fn failed_read_resolves_and_turns_the_steps_into_tips() {
        // Leitura que falhou chega como lista vazia e transcrição desligada: resolve, e a condição falsa faz a dica.
        let failed = Snapshot { accounts: Some(0), codex: false, transcription: Some(false), ..FULL };
        assert!(failed.known());
        assert_eq!(tip_ids(&failed), ["account", "dictation"]);
    }

    #[test]
    fn ring_and_microphone_wait_for_an_open_session() {
        // Na tela inicial o compositor não tem anel nem microfone: o balão ficaria esperando uma peça que não existe.
        let landing = Snapshot { open: None, ..FULL };
        assert!(tip_ids(&landing).contains(&"account") && tip_ids(&landing).contains(&"dictation"));
    }

    #[test]
    fn one_session_turns_drag_and_number_into_tips() {
        let s = Snapshot { sessions: 1, ..FULL };
        let (steps, _) = split(&s);
        assert!(!ids(&steps).contains(&"group") && !ids(&steps).contains(&"number"));
        assert_eq!(tip_ids(&s), ["group", "number"]);
    }

    #[test]
    fn one_account_without_codex_turns_the_ring_into_a_tip() {
        let s = Snapshot { accounts: Some(1), codex: false, ..FULL };
        assert_eq!(tip_ids(&s), ["account"]);
        assert!(!tip_ids(&Snapshot { accounts: Some(1), codex: true, ..FULL }).contains(&"account"), "o Codex basta");
    }

    #[test]
    fn empty_list_starts_with_the_first_session_and_a_list_with_sessions_drops_it() {
        let empty = Snapshot { sessions: 0, open: None, ..FULL };
        assert_eq!(split(&empty).0.first().map(|s| s.id), Some("new"));
        let (steps, tips) = split(&FULL);
        assert_eq!(ids(&steps), ["menu", "group", "account", "search", "number", "attach", "dictation", "permission"]);
        assert!(tips.is_empty(), "com sessão, o primeiro passo some sem virar dica");
    }

    #[test]
    fn tip_waits_for_its_condition() {
        let mut planner = Planner::default();
        planner.plan(&Snapshot { sessions: 1, ..FULL }, &BTreeSet::new());
        assert!(planner.ready(&Snapshot { sessions: 1, ..FULL }).is_empty());
        assert_eq!(ids(&planner.ready(&FULL)), ["group", "number"]);
        assert!(!planner.waiting());
    }

    #[test]
    fn reopening_keeps_waiting_only_for_missing_and_unseen_tips() {
        // Tour já visto noutra abertura: "number" já foi vista como dica; "menu" tem a condição e não vira dica.
        let mut planner = Planner::default();
        planner.plan(&Snapshot { sessions: 1, ..FULL }, &[tip_id(&TOUR[5].0)].into());
        assert!(planner.waiting());
        assert_eq!(ids(&planner.ready(&FULL)), ["group"]);
        let mut planner = Planner::default();
        planner.plan(&FULL, &BTreeSet::new());
        assert!(!planner.waiting());
    }

    #[test]
    fn shift_tab_points_at_mode_on_any_agent() {
        let (step, _) = TOUR.iter().find(|(step, _)| step.id == PERMISSION).unwrap();
        assert_eq!(step.anchor, anchors::CTL_MODE);
    }

    #[test]
    fn search_advances_only_its_own_step() {
        let mut tour = Tour::with_steps(Seen::default(), split(&FULL).0);
        let current = |tour: &Tour| tour.steps[tour.current.unwrap()].id;
        assert!(!tour.tour_event(TourEvent::SearchOpened));
        assert_eq!(current(&tour), "menu", "outro passo ativo: nada muda");
        while current(&tour) != "search" { crate::tour::tests::pick(&mut tour, Choice::Skip); }
        tour.tour_event(TourEvent::SearchOpened);
        assert_eq!(current(&tour), "number");
    }

    #[test]
    fn every_event_names_a_step() {
        let events = [TourEvent::SessionCreated, TourEvent::MenuOpened, TourEvent::GroupClosed, TourEvent::AccountMoved,
            TourEvent::SearchOpened, TourEvent::NumberedSession, TourEvent::ContextAdded, TourEvent::DictationStarted,
            TourEvent::PermissionCycled];
        let named: Vec<_> = events.iter().map(|e| e.step()).collect();
        assert_eq!(named, TOUR.map(|(step, _)| step.id));
    }

    #[test]
    fn every_step_text_exists_in_both_languages() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../messages");
        for language in ["pt.json", "en.json"] {
            let text = std::fs::read_to_string(dir.join(language)).unwrap();
            let dict: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&text).unwrap();
            let missing: Vec<_> = TOUR.iter().map(|(step, _)| step).chain(TIPS.iter().map(|tip| &tip.step)).flat_map(|step| [step.title_key, step.body_key])
                .filter(|key| !dict.contains_key(&format!("native_{key}"))).collect();
            assert!(missing.is_empty(), "{language} sem native_*: {missing:?}");
        }
    }

    #[test]
    fn tip_ids_are_unique_and_anchored() {
        let ids: BTreeSet<_> = TIPS.iter().map(|tip| tip.step.id).collect();
        assert_eq!(ids.len(), TIPS.len());
        assert!(TIPS.iter().all(|tip| anchors::ALL.contains(&tip.step.anchor)));
        assert_eq!(tip("presence").map(|t| t.anchor), Some(anchors::TOPBAR_PRESENCE));
    }

    /// Peça que ganhou âncora (para o "Mostrar no app" de uma novidade) também ganha um passo do tour ou uma dica.
    #[test]
    fn every_anchor_has_a_tour_step_or_a_tip() {
        let used: BTreeSet<_> = TOUR.iter().map(|(step, _)| step.anchor).chain(TIPS.iter().map(|tip| tip.step.anchor)).collect();
        let missing: Vec<_> = anchors::ALL.iter().filter(|anchor| !used.contains(*anchor)).collect();
        assert!(missing.is_empty(), "âncora sem passo nem dica em tour::steps: {missing:?}");
    }
}