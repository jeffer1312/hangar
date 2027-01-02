//! Os tours: a visão geral, que abre sozinha uma vez (uma parada por área da tela), e os tours por área (Lista de
//! sessões, Conversa, Atalhos), abertos só pelo menu do botão de tours. Passo cuja condição não vale agora fica fora da
//! volta; a peça que some no meio dela faz o passo ser pulado (`Tour::stalled`).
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agent { Claude, Codex, Antigravity, Kimi, OpenCode, Other }

impl Agent {
    pub fn of(provider: &str) -> Self {
        match provider {
            "claude" => Agent::Claude, "codex" => Agent::Codex, "antigravity" => Agent::Antigravity, "kimi" => Agent::Kimi,
            "opencode" => Agent::OpenCode,
            _ => Agent::Other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Need { Sessions(usize), Accounts, Nothing, OpenSession, Transcription, ModeKey }

impl Need {
    fn holds(self, s: &Snapshot) -> bool {
        match self {
            Need::Sessions(n) => s.sessions >= n,
            // O anel e o microfone só existem no compositor de uma sessão aberta, não na tela inicial.
            Need::Accounts => s.open.is_some() && (s.accounts.is_some_and(|n| n >= 2) || s.codex),
            Need::Nothing => true,
            Need::OpenSession => s.open.is_some(),
            Need::Transcription => s.open.is_some() && s.transcription == Some(true),
            // Shift+Tab troca o modo nos agentes que o aceitam (`app.rs`, captura do `OutdentInline`).
            Need::ModeKey => s.open.is_some_and(|agent| agent != Agent::Other),
        }
    }
}

/// Id do passo de Shift+Tab: troca o modo (`ctl-mode`).
pub const PERMISSION: &str = "permission";

const fn step(id: &'static str, anchor: &'static str, title_key: &'static str, body_key: &'static str) -> Step {
    Step { id, anchor, title_key, body_key, since: 1 }
}

/// Os tours. Só a visão geral abre sozinha e tem visto; os outros abrem pelo menu e não gravam nada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TourId { Overview, List, Conversation, Shortcuts }

impl TourId {
    pub const AREAS: [TourId; 3] = [TourId::List, TourId::Conversation, TourId::Shortcuts];

    /// A chave do nome no menu, sem o `native_`.
    pub fn title_key(self) -> &'static str {
        match self {
            TourId::Overview => "tours_overview", TourId::List => "tours_list", TourId::Conversation => "tours_conversation",
            TourId::Shortcuts => "tours_shortcuts",
        }
    }
}

/// A versão da visão geral: quem viu uma anterior recebe só os passos com `since` maior (`state::Seen::version`).
pub const OVERVIEW_VERSION: u8 = 2;

/// A visão geral: uma parada por área, sempre em peças que existem com ou sem conversa.
fn overview(s: &Snapshot) -> Vec<Step> {
    // Sem nenhuma conversa a lista está vazia: a parada aponta o botão de nova sessão, que sempre existe.
    let sessions = if s.sessions > 0 { step("sessions", anchors::SESSION_ROW, "tour_sessions_title", "tour_sessions_body") }
        else { step("sessions", anchors::NEW_SESSION, "tour_sessions_title", "tour_sessions_empty_body") };
    vec![
        step("new", anchors::COMPOSER, "tour_start_title", "tour_start_body"),
        sessions,
        step("search", anchors::TOPBAR_SEARCH, "tour_search_title", "tour_search_body"),
        Step { since: 2, ..step("tours", anchors::TOPBAR_TOURS, "tour_tours_title", "tour_tours_body") },
    ]
}

/// Os ids são os de `TourEvent::steps`. `SESSION_ROW` é a família: a linha certa sai na hora de desenhar.
fn area(which: TourId, s: &Snapshot) -> Vec<(Step, Need)> {
    let account = if s.codex { "tour_account_codex_body" } else { "tour_account_body" };
    match which {
        TourId::Overview => Vec::new(),
        TourId::List => vec![
            (step("new", anchors::NEW_SESSION, "tour_new_title", "tour_new_body"), Need::Nothing),
            (step("menu", anchors::SESSION_ROW, "tour_menu_title", "tour_menu_body"), Need::Sessions(1)),
            (step("group", anchors::SESSION_ROW, "tour_group_title", "tour_group_body"), Need::Sessions(2)),
            (step("reorder", anchors::SESSION_ROW, "tour_tip_reorder_title", "tour_tip_reorder_body"), Need::Sessions(2)),
        ],
        TourId::Conversation => vec![
            (step("attach", anchors::COMPOSER, "tour_attach_title", "tour_attach_body"), Need::OpenSession),
            (step("dictation", anchors::DICTATION_TOGGLE, "tour_dictation_title", "tour_dictation_body"), Need::Transcription),
            (step("model", anchors::CTL_MODEL, "tour_tip_model_title", "tour_tip_model_body"), Need::OpenSession),
            (step("account", anchors::COMPOSER_ACCOUNT, "tour_account_title", account), Need::Accounts),
            (step(PERMISSION, anchors::CTL_MODE, "tour_permission_title", "tour_permission_body"), Need::ModeKey),
        ],
        TourId::Shortcuts => vec![
            (step("search", anchors::TOPBAR_SEARCH, "tour_search_title", "tour_search_body"), Need::Nothing),
            (step("number", anchors::SESSION_ROW, "tour_number_title", "tour_number_body"), Need::Sessions(2)),
            (step("history", anchors::COMPOSER, "tour_tip_history_title", "tour_tip_history_body"), Need::OpenSession),
            (step(PERMISSION, anchors::CTL_MODE, "tour_permission_title", "tour_permission_body"), Need::ModeKey),
            (step("git", anchors::COMPOSER_GIT, "tour_tip_git_title", "tour_tip_git_body"), Need::OpenSession),
        ],
    }
}

/// Os passos do tour que cabem agora, na ordem. A visão geral cabe sempre.
pub fn plan(which: TourId, s: &Snapshot) -> Vec<Step> {
    if which == TourId::Overview { return overview(s); }
    area(which, s).into_iter().filter(|(_, need)| need.holds(s)).map(|(step, _)| step).collect()
}

/// Por que o tour de área não abre agora (o item do menu fica desabilitado com este texto); `None` = abre. A lista
/// vazia só teria o botão de nova sessão, que a visão geral já mostra.
pub fn unavailable(which: TourId, s: &Snapshot) -> Option<&'static str> {
    match which {
        TourId::List if s.sessions == 0 => Some("tours_need_session"),
        TourId::Conversation if plan(which, s).is_empty() => Some("tours_need_open"),
        _ => None,
    }
}

/// O "N passos" do menu.
pub fn steps_label(n: usize) -> String {
    if n == 1 { crate::i18n::tr("tours_step") } else { crate::i18n::tr("tours_steps").replace("{n}", &n.to_string()) }
}

/// A dica do celular: aparece com o primeiro celular conectado (`tour::has_phone`).
pub const PRESENCE: &str = "presence";

/// Dica própria. `on_sight`: a condição é a peça estar na tela, e a âncora só é desenhada enquanto ela vale; as outras
/// entram na fila chamadas de onde a condição passa a valer.
#[derive(Clone, Copy, Debug)]
pub struct Tip { pub step: Step, pub on_sight: bool }

const fn sighted(step: Step) -> Tip { Tip { step, on_sight: true } }

const fn called(step: Step) -> Tip { Tip { step, on_sight: false } }

/// As dicas próprias, fora do tour: cada uma aparece uma vez, presa à peça dela. Sem tamanho fixo no tipo: dois PRs que
/// somam uma dica cada juntam sem conflito e deixariam o número errado.
pub const TIPS: &[Tip] = &[
    sighted(step("presentation", anchors::PRESENTATION_OPEN, "tour_tip_presentation_title", "tour_tip_presentation_body")),
    sighted(step("tutorials", anchors::TUTORIAL_FIRST_CHAT, "tour_tip_tutorials_title", "tour_tip_tutorials_body")),
    sighted(step("tutorial-gallery", anchors::TUTORIAL_GALLERY, "tour_tip_gallery_title", "tour_tip_gallery_body")),
    sighted(step("my-messages", anchors::MY_MESSAGES, "tour_tip_my_messages_title", "tour_tip_my_messages_body")),
    sighted(step("resource-catalog", anchors::RESOURCE_CATALOG, "tour_tip_catalog_title", "tour_tip_catalog_body")),
    sighted(step("limit-switch", anchors::LIMIT_SWITCH, "tour_tip_limit_switch_title", "tour_tip_limit_switch_body")),
    sighted(step("assistant-engines", anchors::ASSISTANT_ENGINES, "tour_tip_assistant_engines_title", "tour_tip_assistant_engines_body")),
    sighted(step("memory-habits", anchors::MEMORY_HABITS, "tour_tip_memory_habits_title", "tour_tip_memory_habits_body")),
    sighted(step("memory-team", anchors::MEMORY_TEAM, "tour_tip_memory_team_title", "tour_tip_memory_team_body")),
    sighted(step("memory-first-prompt", anchors::MEMORY_FIRST_PROMPT, "tour_tip_first_prompt_title", "tour_tip_first_prompt_body")),
    sighted(step("memory-each-message", anchors::MEMORY_EACH_MESSAGE, "tour_tip_each_message_title", "tour_tip_each_message_body")),
    sighted(step("memory-sync", anchors::MEMORY_SYNC, "tour_tip_memory_sync_title", "tour_tip_memory_sync_body")),
    sighted(step("memory-semantic", anchors::MEMORY_SEMANTIC, "tour_tip_memory_semantic_title", "tour_tip_memory_semantic_body")),
    sighted(step("private-memory", anchors::PRIVATE_MEMORY, "tour_tip_private_memory_title", "tour_tip_private_memory_body")),
    sighted(step("queue-direct", anchors::QUEUE_PANEL, "tour_tip_queue_title", "tour_tip_queue_body")),
    sighted(step("cite", anchors::CITE, "tour_tip_cite_title", "tour_tip_cite_body")),
    called(step("history", anchors::COMPOSER, "tour_tip_history_title", "tour_tip_history_body")),
    called(step("tab-preview", anchors::SESSION_ROW, "tour_tip_tab_preview_title", "tour_tip_tab_preview_body")),
    called(step("reorder", anchors::SESSION_ROW, "tour_tip_reorder_title", "tour_tip_reorder_body")),
    sighted(step("kids", anchors::TAB_KIDS, "tour_tip_kids_title", "tour_tip_kids_body")),
    sighted(step("rename", anchors::RENAME_APPLY, "tour_tip_rename_title", "tour_tip_rename_body")),
    sighted(step("rail", anchors::RAIL, "tour_tip_rail_title", "tour_tip_rail_body")),
    sighted(step("git", anchors::COMPOSER_GIT, "tour_tip_git_title", "tour_tip_git_body")),
    sighted(step("composer-add", anchors::COMPOSER_ADD, "tour_tip_composer_add_title", "tour_tip_composer_add_body")),
    sighted(step("composer-more", anchors::COMPOSER_MORE, "tour_tip_composer_more_title", "tour_tip_composer_more_body")),
    sighted(step("pick-element", anchors::PICK_ELEMENT, "tour_tip_pick_title", "tour_tip_pick_body")),
    called(step(PRESENCE, anchors::TOPBAR_PRESENCE, "tour_tip_presence_title", "tour_tip_presence_body")),
    called(step("slash", anchors::COMPOSER, "tour_tip_slash_title", "tour_tip_slash_body")),
    sighted(step("model", anchors::CTL_MODEL, "tour_tip_model_title", "tour_tip_model_body")),
    sighted(step("scheduled", anchors::SCHEDULED_TASKS, "tour_tip_scheduled_title", "tour_tip_scheduled_body")),
    sighted(step("scheduled-badge", anchors::SCHEDULED_BADGE, "tour_tip_scheduled_badge_title", "tour_tip_scheduled_badge_body")),
    sighted(step("scheduled-machines", anchors::SCHEDULED_MACHINES, "tour_tip_scheduled_machines_title", "tour_tip_scheduled_machines_body")),
    sighted(step("scheduled-webhook", anchors::SCHEDULED_NEW, "tour_tip_scheduled_webhook_title", "tour_tip_scheduled_webhook_body")),
    sighted(step("reviews", anchors::TOPBAR_REVIEWS, "tour_tip_reviews_title", "tour_tip_reviews_body")),
    sighted(step("company-invites", anchors::TOPBAR_COMPANY_INVITES, "tour_tip_company_invites_title", "tour_tip_company_invites_body")),
    sighted(step("pair-access", anchors::PAIR_ACCESS, "tour_tip_pair_access_title", "tour_tip_pair_access_body")),
    sighted(step("side-review", anchors::SIDE_REVIEW, "tour_tip_side_review_title", "tour_tip_side_review_body")),
    sighted(step("media", anchors::SIDE_MEDIA, "tour_tip_media_title", "tour_tip_media_body")),
    sighted(step("side-questions", anchors::SIDE_QUESTIONS, "tour_tip_side_questions_title", "tour_tip_side_questions_body")),
    sighted(step("side-actions", anchors::SIDE_ACTIONS, "tour_tip_side_actions_title", "tour_tip_side_actions_body")),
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
    sighted(step("costs-week-renewal", anchors::COSTS_WEEK_RENEWAL, "tour_tip_costs_renewal_title", "tour_tip_costs_renewal_body")),
    sighted(step("costs-limit-compare", anchors::COSTS_LIMIT_COMPARE, "tour_tip_costs_limit_title", "tour_tip_costs_limit_body")),
    sighted(step("health-icon", anchors::HEALTH_ICON, "tour_tip_health_icon_title", "tour_tip_health_icon_body")),
    sighted(step("account-order", anchors::ACCOUNT_ORDER, "tour_tip_account_order_title", "tour_tip_account_order_body")),
    sighted(step("compact-limit", anchors::COMPACT_LIMIT, "tour_tip_compact_limit_title", "tour_tip_compact_limit_body")),
    sighted(step("health-machines", anchors::HEALTH_MACHINES, "tour_tip_health_machines_title", "tour_tip_health_machines_body")),
    sighted(step("music", anchors::MUSIC, "tour_tip_music_title", "tour_tip_music_body")),
    sighted(step("status-tabs", anchors::STATUS_TABS, "tour_tip_status_tabs_title", "tour_tip_status_tabs_body")),
    sighted(step("heavy-commands", anchors::HEAVY_COMMANDS, "tour_tip_heavy_commands_title", "tour_tip_heavy_commands_body")),
    sighted(step("company", anchors::COMPANY, "tour_tip_company_title", "tour_tip_company_body")),
    sighted(step("company-photo", anchors::COMPANY_PHOTO, "tour_tip_company_photo_title", "tour_tip_company_photo_body")),
    sighted(step("webhooks", anchors::WEBHOOKS, "tour_tip_webhooks_title", "tour_tip_webhooks_body")),
    sighted(step("outside-apps", anchors::OUTSIDE_APPS, "tour_tip_outside_apps_title", "tour_tip_outside_apps_body")),
    sighted(step("visual", anchors::VISUAL_SCREENS, "tour_tip_visual_title", "tour_tip_visual_body")),
    sighted(step("visual-mark", anchors::VISUAL_MARK, "tour_tip_visual_mark_title", "tour_tip_visual_mark_body")),
    sighted(step("context-card", anchors::CONTEXT_CARD, "tour_tip_context_card_title", "tour_tip_context_card_body")),
    sighted(step("expanded-top-actions", anchors::EXPANDED_TOP_ACTIONS, "tour_tip_expanded_top_actions_title", "tour_tip_expanded_top_actions_body")),
    sighted(step("themes", anchors::THEMES_GALLERY, "tour_tip_themes_title", "tour_tip_themes_body")),
    sighted(step("machine-move", anchors::MACHINE_MOVE, "tour_tip_machine_move_title", "tour_tip_machine_move_body")),
    sighted(step("machine-differences", anchors::MACHINE_DIFFERENCES, "tour_tip_main_machine_title", "tour_tip_main_machine_body")),
    sighted(step("integrations-found", anchors::INTEGRATIONS_FOUND, "tour_tip_integrations_found_title", "tour_tip_integrations_found_body")),
    sighted(step("slack-app", anchors::SLACK_APP, "tour_tip_slack_app_title", "tour_tip_slack_app_body")),
    sighted(step("google-app", anchors::GOOGLE_APP, "tour_tip_google_app_title", "tour_tip_google_app_body")),
    sighted(step("integrations-remote", anchors::INTEGRATIONS_REMOTE, "tour_tip_integrations_remote_title", "tour_tip_integrations_remote_body")),
    sighted(step("central-home", anchors::TOPBAR_CENTRAL, "tour_tip_central_home_title", "tour_tip_central_home_body")),
    sighted(step("assistant", anchors::TOPBAR_ASSISTANT, "tour_tip_assistant_title", "tour_tip_assistant_body")),
    sighted(step("assistant-look", anchors::ASSISTANT_LOOK, "tour_tip_assistant_look_title", "tour_tip_assistant_look_body")),
    sighted(step("own-assistant", anchors::OWN_ASSISTANT, "tour_tip_own_assistant_title", "tour_tip_own_assistant_body")),
    sighted(step("central-composer", anchors::CENTRAL_COMPOSER, "tour_tip_central_composer_title", "tour_tip_central_composer_body")),
    sighted(step("central-memory-map", anchors::CENTRAL_MEMORY_MAP, "tour_tip_central_memory_map_title", "tour_tip_central_memory_map_body")),
    sighted(step("ext-float-mark", anchors::EXT_FLOAT_MARK, "tour_tip_ext_float_mark_title", "tour_tip_ext_float_mark_body")),
    sighted(step("tree-actions", anchors::TREE_ACTIONS, "tour_tip_tree_actions_title", "tour_tip_tree_actions_body")),
    sighted(step("new-folder", anchors::NEW_FOLDER, "tour_tip_new_folder_title", "tour_tip_new_folder_body")),
    sighted(step("add-root", anchors::ADD_ROOT, "tour_tip_add_root_title", "tour_tip_add_root_body")),
    sighted(step("project-folders", anchors::PROJECT_FOLDERS, "tour_tip_project_folders_title", "tour_tip_project_folders_body")),
    sighted(step("settings-groups", anchors::SETTINGS_GROUPS, "tour_tip_settings_groups_title", "tour_tip_settings_groups_body")),
    sighted(step("api-keys", anchors::API_KEYS, "tour_tip_api_keys_title", "tour_tip_api_keys_body")),
    sighted(step("transcription-models", anchors::TRANSCRIPTION_MODELS, "tour_tip_transcription_models_title", "tour_tip_transcription_models_body")),
    sighted(step("voice-providers", anchors::VOICE_PROVIDERS, "tour_tip_voice_providers_title", "tour_tip_voice_providers_body")),
    sighted(step("voice-orb", anchors::VOICE_ORB, "tour_tip_voice_orb_title", "tour_tip_voice_orb_body")),
    sighted(step("whatsapp-numbers", anchors::WHATSAPP_NUMBERS, "tour_tip_whatsapp_numbers_title", "tour_tip_whatsapp_numbers_body")),
    sighted(step("bench", anchors::BENCH, "tour_tip_bench_title", "tour_tip_bench_body")),
    sighted(step("bench-duel", anchors::BENCH_DUEL, "tour_tip_bench_duel_title", "tour_tip_bench_duel_body")),
    sighted(step("bench-request", anchors::BENCH_REQUEST, "tour_tip_bench_request_title", "tour_tip_bench_request_body")),
    sighted(step("topbar-bench", anchors::TOPBAR_BENCH, "tour_tip_topbar_bench_title", "tour_tip_topbar_bench_body")),
    sighted(step("topbar-night", anchors::TOPBAR_NIGHT, "tour_tip_topbar_night_title", "tour_tip_topbar_night_body")),
    sighted(step("coord-float", anchors::COORD_FLOAT, "tour_tip_coord_float_title", "tour_tip_coord_float_body")),
    sighted(step("subagent-group", anchors::SUBAGENT_GROUP, "tour_tip_subagent_title", "tour_tip_subagent_body")),
];

pub fn tip(id: &str) -> Option<Step> { TIPS.iter().find(|tip| tip.step.id == id).map(|tip| tip.step) }

/// Id da dica nascida de um passo, para não se confundir com as dicas próprias no visto.
pub fn tip_id(step: &Step) -> String { format!("tour-{}", step.id) }

/// Planeja a visão geral quando a primeira lista chega (e de novo no "Ver o tour de novo").
#[derive(Default)]
pub struct Planner { list_read: bool, planned: bool }

impl Planner {
    /// Marca que a primeira lista chegou; devolve `true` apenas na primeira vez.
    pub fn list_read(&mut self) -> bool { !std::mem::replace(&mut self.list_read, true) }

    /// A lista já chegou e a visão geral ainda não foi planejada.
    pub fn due(&self) -> bool { self.list_read && !self.planned }

    /// "Ver o tour de novo": planeja outra vez no próximo desenho.
    pub fn replan(&mut self) { self.planned = false; }

    pub fn plan(&mut self, s: &Snapshot) -> Vec<Step> {
        self.planned = true;
        plan(TourId::Overview, s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tour::TourEvent;
    use std::collections::BTreeSet;

    fn ids(steps: &[Step]) -> Vec<&'static str> { steps.iter().map(|s| s.id).collect() }

    const FULL: Snapshot = Snapshot { sessions: 2, accounts: Some(2), codex: false, transcription: Some(true), open: Some(Agent::Claude) };
    const EMPTY: Snapshot = Snapshot { sessions: 0, accounts: Some(1), codex: false, transcription: Some(false), open: None };

    /// Todos os passos de todos os tours que algum retrato monta.
    fn every_step() -> Vec<Step> {
        let codex = Snapshot { codex: true, ..FULL };
        [FULL, EMPTY, codex].iter().flat_map(|s| [TourId::Overview].into_iter().chain(TourId::AREAS).flat_map(move |which| plan(which, s)))
            .collect()
    }

    #[test]
    fn overview_runs_whole_without_any_conversation() {
        let empty = plan(TourId::Overview, &EMPTY);
        assert_eq!(ids(&empty), ["new", "sessions", "search", "tours"], "sem conversa a visão geral não para");
        assert_eq!(empty[1].anchor, anchors::NEW_SESSION, "a parada das abas aponta o botão de nova sessão");
        assert_eq!(plan(TourId::Overview, &FULL)[1].anchor, anchors::SESSION_ROW);
    }

    #[test]
    fn only_the_tours_button_is_new_in_version_two() {
        let new: Vec<_> = plan(TourId::Overview, &FULL).into_iter().filter(|s| s.since > 1).map(|s| s.id).collect();
        assert_eq!(new, ["tours"]);
        assert!(plan(TourId::Overview, &FULL).iter().all(|s| s.since <= OVERVIEW_VERSION));
    }

    #[test]
    fn mode_key_holds_on_the_agents_that_take_shift_tab() {
        for (provider, holds) in [("claude", true), ("codex", true), ("antigravity", true), ("kimi", true), ("opencode", true), ("pi", false)] {
            let s = Snapshot { open: Some(Agent::of(provider)), ..FULL };
            assert_eq!(ids(&plan(TourId::Conversation, &s)).contains(&PERMISSION), holds, "{provider}");
        }
    }

    #[test]
    fn area_tour_without_its_pieces_says_why_it_is_off() {
        assert_eq!(unavailable(TourId::Conversation, &EMPTY), Some("tours_need_open"));
        assert_eq!(unavailable(TourId::Conversation, &FULL), None);
        assert_eq!(unavailable(TourId::Shortcuts, &EMPTY), None, "a busca existe sem conversa");
        assert_eq!(unavailable(TourId::List, &EMPTY), Some("tours_need_session"), "sem conversa a lista só teria o botão de nova");
        assert_eq!(unavailable(TourId::List, &FULL), None);
    }

    #[test]
    fn the_ring_mentions_codex_only_with_a_codex_account() {
        let body = |s: Snapshot| plan(TourId::Conversation, &s).into_iter().find(|step| step.id == "account").map(|step| step.body_key);
        assert_eq!(body(FULL), Some("tour_account_body"));
        assert_eq!(body(Snapshot { codex: true, ..FULL }), Some("tour_account_codex_body"));
    }

    #[test]
    fn every_event_names_a_step() {
        let all = every_step();
        for event in TourEvent::ALL {
            assert!(event.steps().iter().any(|id| all.iter().any(|step| step.id == *id)), "{event:?} sem passo");
        }
    }

    #[test]
    fn every_step_text_exists_in_both_languages() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../messages");
        let keys: Vec<&str> = every_step().iter().chain(TIPS.iter().map(|tip| &tip.step)).flat_map(|step| [step.title_key, step.body_key])
            .chain(TourId::AREAS.iter().chain([&TourId::Overview]).map(|which| which.title_key()))
            .chain(["tours_need_session", "tours_need_open", "tours_step", "tours_steps", "tours_seen"]).collect();
        for language in ["pt.json", "en.json"] {
            let text = std::fs::read_to_string(dir.join(language)).unwrap();
            let dict: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&text).unwrap();
            let missing: Vec<_> = keys.iter().filter(|key| !dict.contains_key(&format!("native_{key}"))).collect();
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
        let used: std::collections::BTreeSet<_> = every_step().iter().map(|step| step.anchor).chain(TIPS.iter().map(|tip| tip.step.anchor)).collect();
        let missing: Vec<_> = anchors::ALL.iter().filter(|anchor| !used.contains(*anchor)).collect();
        assert!(missing.is_empty(), "âncora sem passo nem dica em tour::steps: {missing:?}");
    }
}
