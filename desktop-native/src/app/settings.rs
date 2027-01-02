//! Configurações do app nativo: página que ocupa a janela, como no Zeron. A barra lateral vira a
//! navegação das seções; o conteúdo fica no centro, em linhas com ícone, título e controle à direita.
//! As páginas de configuração usam a navegação lateral e mostram o conteúdo do servidor conectado.
use super::*;
use std::{cell::Cell, rc::Rc};
use crate::appearance::{self, AnswerButtons, Appearance, AskHighlight, Background, BackgroundScope, CodeFont, DesktopText, Font, Hex, Navigation, Panels, Reading, SidebarHeight, SurfaceMaterial, Swatch,
    ThemeMode, ToolLook, Wallpaper};
use gpui_kit::base::AccordionTrigger;
use gpui_kit::component::{color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState}, slider::{Slider, SliderEvent, SliderState}, tooltip::Tooltip,
    IndexPath, select::{Select, SelectEvent, SelectState}, searchable_list::{SearchableListItem, SearchableVec}};

mod navigation;
pub(crate) use navigation::settings_groups_preview;
mod appearance_page;
pub(crate) use appearance_page::{appearance_preview, window_layout_thumbnail};
mod themes_gallery;
mod row_layout_box;
mod beta_page;
mod private_memory;
pub(crate) mod memory_dream;
pub(super) mod memory_page;
mod bench_page;
// As partes que a animação da novidade `bancada-de-agentes` desenha.
pub(crate) use bench_page::{duel_view as bench_duel_view, pill_view as bench_pill_view, verdict_card_view as bench_verdict_card_view};
pub(crate) mod page_kit;
pub(super) mod page_seal;
mod guide;
pub(super) use guide::markdown_block;
mod manual_page;
mod updates_page;

pub(super) use guide::Guide;
use page_seal::{Glyph, SealArea};
// As partes que a animação da novidade `atualizacoes-e-manual` desenha.
pub(crate) use guide::{group_heading as news_group_heading, kind_icon as news_kind_icon, kind_pill as news_kind_pill, markdown_block as news_markdown_block};

/// A largura do corpo de uma página: a confortável, a larga das grades de cartões, a centrada e a toda (as desenhadas pelo
/// dono, que têm o topo mais folgado).
#[derive(Clone, Copy)]
enum PageWidth { Comfortable, Wide, Full }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PageScope {
    /// Vale só neste computador.
    App,
    /// Vale em todas as máquinas conectadas.
    Fleet,
    /// Vale para o servidor escolhido no cabeçalho da página.
    Server,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    General, Appearance, Sessions, Assistant, Beta, Updates, Manual, Diary, About,
    Servers, HeavyCommands, Guests, Connect, Webhooks, Company, Devices, Accounts, LimitSwitch, Status, Plugins, Scheduled, Memory, ApiKeys, Vault, Integrations, OutsideApps, WhatsApp, ResourceCatalog, Orchestration, Harnesses, Voice, Jev, Windows, Notifications, Shortcuts, Attachments, ProjectFolders, Worktrees, Placement, Advanced, Bench,
}

impl Page {
    // Sessões fica no geral: a configuração vale para todas as máquinas, sem seletor.
    // O Assistente e a Memória também: o interruptor de cada um vale para todas as máquinas.
    // Os apps de fora entram pela principal e, por ela, usam todas.
    const DEVICE: [Page; 10] = [Page::General, Page::Appearance, Page::Sessions, Page::Assistant, Page::Memory, Page::OutsideApps, Page::Beta, Page::Updates, Page::Manual, Page::About];
    // O diário é do servidor escolhido no seletor ("O registro de uso de <servidor>"), não do aparelho.
    const SERVER: [Page; 31] = [Page::Diary, Page::Servers, Page::HeavyCommands, Page::Guests, Page::Connect, Page::Webhooks, Page::Company, Page::Devices, Page::Accounts, Page::LimitSwitch, Page::Status, Page::Plugins, Page::ResourceCatalog, Page::Scheduled, Page::ApiKeys, Page::Vault, Page::Integrations, Page::WhatsApp, Page::Orchestration, Page::Harnesses,
        Page::Voice, Page::Jev, Page::Bench, Page::Windows, Page::Notifications, Page::Shortcuts, Page::ProjectFolders, Page::Attachments, Page::Worktrees, Page::Placement, Page::Advanced];

    /// Onde a configuração faz efeito: só neste computador, em todas as máquinas ou no servidor ativo.
    pub(super) fn scope(self) -> PageScope {
        match self {
            Page::General | Page::Appearance | Page::Beta | Page::Updates | Page::Manual | Page::About => PageScope::App,
            Page::Sessions | Page::Assistant | Page::Memory | Page::OutsideApps => PageScope::Fleet,
            _ => PageScope::Server,
        }
    }

    /// A chave de antes, para quem ainda a tem num link ou de memória: a Configuração compartilhada agora é por máquina, em Servidores.
    pub(super) fn current_key(key: &str) -> &str {
        if key.chars().filter(|c| c.is_alphanumeric()).map(|c| c.to_ascii_lowercase()).eq("sharedconfig".chars()) { Page::Servers.key() } else { key }
    }

    /// A ordem da voz e da busca independe dos grupos abertos.
    pub(super) fn sections() -> impl Iterator<Item = Page> { Self::DEVICE.into_iter().chain(Self::SERVER) }

    pub(super) fn key(self) -> &'static str {
        match self {
            Page::General => "general", Page::Appearance => "appearance", Page::Sessions => "sessions", Page::Assistant => "assistant", Page::Beta => "beta", Page::Updates => "updates", Page::Manual => "manual", Page::Diary => "diary", Page::About => "about",
            Page::Servers => "servers", Page::HeavyCommands => "heavy_commands", Page::Guests => "guests", Page::Connect => "connect", Page::Webhooks => "webhooks", Page::Company => "company", Page::Devices => "devices", Page::Accounts => "accounts", Page::LimitSwitch => "limit_switch", Page::Status => "status", Page::Plugins => "plugins", Page::ResourceCatalog => "resource_catalog", Page::Scheduled => "scheduled", Page::Memory => "memory", Page::ApiKeys => "api_keys", Page::Vault => "vault", Page::Integrations => "integrations", Page::OutsideApps => "outside_apps", Page::WhatsApp => "whatsapp", Page::Orchestration => "orchestration",
            Page::Harnesses => "harnesses", Page::Voice => "voice", Page::Jev => "jev", Page::Windows => "windows", Page::Notifications => "notifications",
            Page::Shortcuts => "shortcuts", Page::Attachments => "attachments", Page::ProjectFolders => "project_folders", Page::Worktrees => "worktrees", Page::Placement => "placement", Page::Advanced => "advanced", Page::Bench => "bench",
        }
    }

    /// Grades de cartões (máquinas, cotas, a tabela dos agentes com o painel ao lado) usam a coluna larga; `roomy` diz se
    /// Contas e Agentes estão no modo de grade.
    fn width(self, roomy: bool) -> PageWidth {
        match self {
            Page::Appearance | Page::Status | Page::Servers | Page::Webhooks => PageWidth::Wide,
            Page::Accounts | Page::Harnesses if roomy => PageWidth::Wide,
            Page::Assistant | Page::Memory | Page::Integrations | Page::Bench => PageWidth::Full,
            _ => PageWidth::Comfortable,
        }
    }

    /// A família de cor da página: a do selo no topo e a do símbolo na lista. A mesma tabela do app Expo.
    pub(super) fn area(self) -> SealArea {
        match self {
            Page::General | Page::Manual | Page::About | Page::Advanced => SealArea::Graphite,
            Page::Assistant | Page::Orchestration | Page::Harnesses | Page::Voice | Page::Jev | Page::Bench => SealArea::Violet,
            Page::Memory | Page::Diary => SealArea::Teal,
            Page::Webhooks | Page::Plugins | Page::ResourceCatalog | Page::Integrations | Page::OutsideApps => SealArea::Amber,
            Page::Updates | Page::Servers | Page::HeavyCommands | Page::Guests | Page::Connect | Page::Company | Page::Devices => SealArea::Blue,
            Page::Appearance | Page::ApiKeys | Page::Vault | Page::Notifications => SealArea::Rose,
            Page::Accounts | Page::LimitSwitch | Page::Status | Page::WhatsApp => SealArea::Green,
            Page::ProjectFolders | Page::Sessions | Page::Scheduled | Page::Windows | Page::Shortcuts | Page::Attachments | Page::Worktrees | Page::Placement => SealArea::Sky,
            Page::Beta => SealArea::Lime,
        }
    }

    pub(super) fn icon(self) -> Glyph {
        match self {
            Page::Assistant => Glyph::Asset(crate::GLYPH_ASSISTANT), Page::Memory => Glyph::Asset(crate::GLYPH_MEMORY),
            Page::Integrations => Glyph::Asset(crate::GLYPH_INTEGRATIONS), Page::About => Glyph::Asset(crate::HANGAR_MARK),
            Page::General => Glyph::Icon(IconName::Settings), Page::Appearance => Glyph::Icon(IconName::Palette), Page::Sessions => Glyph::Icon(IconName::MessagesSquare),
            Page::Beta => Glyph::Icon(IconName::FlaskConical), Page::Updates => Glyph::Icon(IconName::CircleArrowDown), Page::Manual => Glyph::Icon(IconName::BookOpen),
            Page::Diary => Glyph::Icon(IconName::NotebookPen), Page::Servers => Glyph::Icon(IconName::Server), Page::HeavyCommands => Glyph::Icon(IconName::Terminal),
            Page::Guests => Glyph::Icon(IconName::Users), Page::Connect => Glyph::Icon(IconName::RadioTower), Page::Webhooks => Glyph::Icon(IconName::Webhook),
            Page::Company => Glyph::Icon(IconName::Building2), Page::Devices => Glyph::Icon(IconName::Smartphone),
            Page::Accounts => Glyph::Icon(IconName::UserRound), Page::LimitSwitch => Glyph::Icon(IconName::Repeat), Page::Status => Glyph::Icon(IconName::Activity),
            Page::Plugins => Glyph::Icon(IconName::Puzzle), Page::ResourceCatalog => Glyph::Icon(IconName::Boxes), Page::Scheduled => Glyph::Icon(IconName::CalendarClock),
            Page::ApiKeys => Glyph::Icon(IconName::KeyRound), Page::Vault => Glyph::Icon(IconName::LockKeyhole), Page::WhatsApp => Glyph::Icon(IconName::MessageCircle),
            Page::Orchestration => Glyph::Icon(IconName::Workflow), Page::Harnesses => Glyph::Icon(IconName::SquareTerminal), Page::Voice => Glyph::Icon(IconName::Mic),
            Page::Jev => Glyph::Icon(IconName::Zap), Page::Windows | Page::OutsideApps => Glyph::Icon(IconName::AppWindow), Page::Notifications => Glyph::Icon(IconName::Bell),
            Page::Shortcuts => Glyph::Icon(IconName::Keyboard), Page::Attachments => Glyph::Icon(IconName::Paperclip), Page::Worktrees => Glyph::Icon(IconName::GitBranch),
            Page::ProjectFolders => Glyph::Icon(IconName::Folder), Page::Placement => Glyph::Icon(IconName::PanelsTopLeft), Page::Advanced => Glyph::Icon(IconName::SlidersHorizontal),
            Page::Bench => Glyph::Icon(IconName::FlaskConical),
        }
    }

    /// O selo da página no topo dela, com lado `size`.
    pub(super) fn seal(self, size: f32) -> Div { page_seal::seal(self.area(), self.icon(), size) }

    pub(super) fn title(self) -> String {
        match self {
            // O nome é o do web: uma frase, um dicionário.
            Page::Scheduled => tr_shared("scheduled_title", &[]),
            Page::Memory => tr_shared("dream_title", &[]),
            Page::ApiKeys => tr_shared("api_keys_title", &[]),
            Page::Jev => tr_shared("jev_title", &[]),
            Page::Status => tr("status_title"),
            Page::HeavyCommands => tr_shared("heavy_title", &[]),
            Page::Guests => tr_shared("convidados_titulo", &[]),
            Page::Integrations => tr_shared("integrations_title", &[]),
            Page::OutsideApps => tr_shared("outside_apps_title", &[]),
            Page::LimitSwitch => tr_shared("settings_limit_switch", &[]),
            _ => tr(&format!("settings_page_{}", self.key())),
        }
    }
}

/// Linhas da Aparência que a busca acha: título e descrição, como chaves de tradução. O título é também
/// o que a linha desenhada compara para se destacar.
const APPEARANCE_ROWS: [(&str, Option<&str>); 48] = [
    ("settings_live", None), ("settings_reset", Some("settings_reset_hint")),
    ("settings_style", Some("settings_style_hint")), ("settings_theme", None),
    ("settings_panels", Some("settings_panels_floating_desc")), ("settings_window_layout", Some("settings_window_layout_sheet_desc")),
    ("settings_themes_group", Some("settings_themes_desc")),
    ("settings_accent", None), ("settings_tint", Some("settings_tint_desc")), ("settings_tint_strength", None),
    ("settings_text_color", Some("settings_text_color_desc")), ("settings_background", None),
    ("settings_background_scope", None), ("settings_image", Some("settings_image_desc")),
    ("settings_background_effect", None),
    ("settings_transparency", Some("settings_transparency_desc")), ("settings_surface_material", Some("settings_surface_material_desc")), ("settings_solidity", None),
    ("settings_blur", Some("settings_blur_hint")), ("settings_wallpaper", Some("settings_wallpaper_desc")),
    ("settings_reading", Some("settings_reading_desc")), ("settings_sheet_solidity", None), ("settings_contrast", None),
    ("settings_font", Some("settings_font_desc")), ("settings_text_size", None), ("settings_ui_text", Some("settings_ui_text_desc")), ("settings_code_font", Some("settings_code_font_desc")),
    ("settings_code_size", None), ("settings_terminal_font", Some("settings_terminal_font_desc")),
    ("settings_terminal_size", None), ("settings_line_height", None), ("settings_column", None),
    ("settings_tool_calls", None), ("settings_task_list", None), ("settings_thinking_collapsed", Some("settings_thinking_collapsed_hint")), ("settings_table_chart", None),
    ("settings_ask_highlight", Some("settings_ask_highlight_desc")), ("settings_answer_buttons", Some("settings_answer_buttons_desc")),
    ("settings_composer_pills", Some("settings_composer_pills_desc")), ("settings_composer_button", Some("settings_composer_button_desc")),
    ("settings_collapsed_nav", None), ("settings_sidebar_density", Some("settings_sidebar_density_hint")), ("settings_sidebar_height", Some("settings_only_floating")),
    ("settings_sidebar_grouping", Some("settings_sidebar_grouping_desc")), ("settings_row_layout", Some("settings_row_layout_hint")),
    ("settings_session_order", Some("settings_session_order_hint")), ("settings_tab_width", Some("settings_tab_width_hint")),
    ("settings_music_player", Some("settings_music_player_hint")),
];

#[cfg(not(target_os = "macos"))]
const BETA_ROWS: &[(&str, Option<&str>)] = &[
    ("settings_central_beta", Some("settings_central_beta_hint")),
    ("settings_conversation_beta", Some("settings_conversation_beta_hint")),
    ("settings_code_mode", Some("settings_code_mode_hint")),
    ("settings_ardia_beta", Some("settings_ardia_beta_hint")),
    ("settings_ardia_update", Some("settings_ardia_update_hint")),
    ("settings_coordination_beta", Some("settings_coordination_beta_hint")),
    ("settings_auto_browser_login", Some("settings_auto_browser_login_desc")),
];

#[cfg(target_os = "macos")]
const BETA_ROWS: &[(&str, Option<&str>)] = &[
    ("settings_central_beta", Some("settings_central_beta_hint")),
    ("settings_conversation_beta", Some("settings_conversation_beta_hint")),
    ("settings_code_mode", Some("settings_code_mode_hint")),
    ("settings_ardia_beta", Some("settings_ardia_beta_hint")),
    ("settings_ardia_update", Some("settings_ardia_update_hint")),
    ("settings_coordination_beta", Some("settings_coordination_beta_hint")),
];

/// Linhas das outras páginas prontas, no mesmo formato.
const PAGE_ROWS: &[(Page, &[(&str, Option<&str>)])] = &[
    // As entradas de Máquinas do web (`BuscaConfig.svelte`); a busca só abre a página, sem abrir o detalhe.
    (Page::Servers, &[("machines_others", None), ("machines_id", Some("machines_id_legend")),
        ("server_term_origins", Some("server_term_origins_help")), ("machines_sign_out_title", None), ("machines_reconnect", None),
        ("machines_search_tailscale", Some("machines_search_tailscale_help"))]),
    (Page::HeavyCommands, &[("heavy_role_help", Some("heavy_role_help_desc")), ("heavy_role_sandbox", Some("heavy_role_sandbox_desc"))]),
    (Page::Guests, &[("convidados_adicionar", Some("guests_connect_description")), ("convidados_ve_minhas", None),
        ("guests_legacy_title", Some("guests_legacy_bring"))]),
    (Page::Connect, &[("connect_computers_title", Some("connect_computers_subtitle")), ("connect_phones_title", Some("connect_phones_help")),
        ("connect_local_title_plain", Some("connect_local_help")), ("connect_site_title", Some("connect_site_tip"))]),
    (Page::Webhooks, &[("webhooks_new", Some("webhooks_subtitle")), ("webhooks_section_machine", None),
        ("webhooks_section_session", None)]),
    (Page::Company, &[("company_create_section", Some("company_subtitle")), ("company_join_section", None),
        ("company_invites_section", Some("company_invites_hint"))]),
    (Page::Appearance, &APPEARANCE_ROWS),
    (Page::General, &[("settings_language", Some("settings_language_desc")), ("settings_currency", Some("settings_currency_search")),
        ("settings_delivery_mode", Some("settings_delivery_mode_search")),
        ("settings_tray", Some("settings_tray_desc")), ("settings_chrome_autofill", Some("settings_chrome_autofill_desc")),
        ("settings_full_chrome", Some("settings_full_chrome_desc"))]),
    (Page::Beta, BETA_ROWS),
    (Page::Assistant, &[("assistant_page_instructions_title", Some("assistant_page_instructions_sub")), ("assistant_page_where_title", Some("assistant_page_where_sub")),
        ("assistant_page_apps_title", None), ("assistant_page_when_title", None), ("assistant_page_model_title", None), ("assistant_engines_title", Some("assistant_engines_sub")), ("assistant_page_activity_title", None)]),
    (Page::Sessions, &[("settings_auto_hide_label", None), ("settings_sleep_title", Some("settings_sleep_hint"))]),
    (Page::Diary, &[("settings_diary_rules", Some("settings_diary_rule_private")), ("settings_diary_download", Some("settings_diary_rule_local")),
        ("settings_diary_recent", None)]),
    (Page::About, &[("settings_about_app", None), ("settings_about_server", None), ("settings_about_update", Some("settings_about_update_desc")),
        ("settings_channel_title", Some("settings_channel_help")), ("settings_about_sponsored_by", None)]),
    (Page::Accounts, &[("accounts_subscriptions", Some("accounts_menu_note")), ("accounts_models", None),
        ("accounts_others", Some("accounts_others_empty")), ("accounts_density", None), ("accounts_refresh", None)]),
    (Page::LimitSwitch, &[("limit_switch_enabled", Some("limit_switch_enabled_desc")),
        ("limit_switch_cross_harness", Some("limit_switch_cross_harness_desc")),
        ("limit_switch_order_title", Some("limit_switch_order_desc")),
        ("limit_switch_accounts_title", Some("limit_switch_accounts_desc"))]),
    (Page::Plugins, &[("plugins_tab_installed", Some("plugins_subtitle")), ("plugins_tab_discover", None),
        ("plugins_tab_marketplaces", None), ("plugins_check", None), ("plugins_marketplace_auto_update", None)]),
    (Page::ApiKeys, &[("api_keys_new", Some("api_keys_subtitle")), ("api_keys_migration_title", Some("api_keys_migration_hint"))]),
    (Page::Vault, &[("vault_entries", Some("vault_entries_hint")), ("vault_add", Some("vault_token_hint")),
        ("vault_backup", Some("vault_backup_hint")), ("vault_recovery", None)]),
    (Page::Integrations, &[("integrations_search_row_catalog", Some("integrations_catalog_hint")),
        ("integrations_search_row_custom", None), ("integrations_search_row_configured", None)]),
    (Page::OutsideApps, &[("outside_apps_intro_title", Some("outside_apps_hint"))]),
    (Page::WhatsApp, &[("whatsapp_intro_title", Some("whatsapp_intro")), ("whatsapp_risk_title", Some("whatsapp_risk_unofficial")),
        ("whatsapp_media_title", Some("whatsapp_media_desc")), ("whatsapp_usage_title", Some("whatsapp_usage_skill_hint")),
        ("whatsapp_remove", Some("whatsapp_remove_body"))]),
    (Page::ResourceCatalog, &[("catalog_intro", None)]),
    (Page::Orchestration, &[
        ("orchestration_intro", None),
        ("orchestration_skills_enabled", Some("orchestration_skills_enabled_help")),
        ("orchestration_unrestricted", None),
    ]),
    (Page::Shortcuts, &[("shortcuts_add", Some("shortcuts_lead")), ("shortcuts_restore", Some("shortcuts_restore_help")),
        ("keyboard_title", Some("keyboard_lead")), ("keyboard_hold_title", Some("keyboard_hold_help"))]),
    (Page::Harnesses, &[("agents_subtitle", None)]),
    (Page::Bench, &[("bench_tab_new", Some("bench_subtitle")), ("bench_tab_runs", None), ("bench_tab_duel", None), ("bench_tab_cases", None)]),
    // Cada bloco da Status: a busca rola até ele, pela mesma marca do pulo da lista de atenção.
    (Page::Status, &[("status_memory", None), ("status_cpu", None), ("status_days_title", Some("status_legend_crash")),
        ("status_machines_title", Some("status_machines_hint")), ("status_sessions_title", None), ("status_slow_title", Some("status_slow_legend")),
        ("status_host_title", Some("status_disk_usage")), ("status_outside_title", Some("status_keyring"))]),
    (Page::Voice, &[("voice_transcribe", Some("voice_transcribe_help")), ("transcription_models_service", Some("voice_groq_help")),
        ("voice_transcription_endpoint", Some("voice_transcription_endpoint_help")), ("voice_transcription_model", Some("voice_transcription_model_help")),
        ("voice_hands_free", Some("voice_hands_free_help")), ("voice_style", Some("voice_style_help")), ("voice_vocabulary", Some("voice_vocabulary_help")),
        ("voice_dictation_max", Some("voice_dictation_max_help")),
        ("voice_cleanup", Some("voice_cleanup_help")), ("voice_llm_endpoint", Some("voice_llm_endpoint_help")), ("voice_llm_key", Some("voice_llm_key_help")),
        ("voice_llm_model", Some("voice_llm_model_help")), ("voice_llm_effort", Some("voice_llm_effort_help")),
        ("voice_briefing_endpoint", Some("voice_briefing_endpoint_help")), ("voice_briefing_key", Some("voice_briefing_key_help")),
        ("voice_briefing_model", Some("voice_briefing_model_help")), ("voice_read", Some("voice_read_help")),
        ("voice_elevenlabs_key", Some("voice_elevenlabs_key_help")), ("voice_voice", Some("voice_voice_help")),
        ("voice_tune_stability", Some("voice_tune_stability_help")), ("voice_tune_similarity", Some("voice_tune_similarity_help")),
        ("voice_tune_style", Some("voice_tune_style_help")), ("voice_tune_speed", Some("voice_tune_speed_help")),
        ("voice_local_cmd", Some("voice_local_cmd_help")), ("voice_max_chars", Some("voice_max_chars_help"))]),
    (Page::Notifications, &[("server_notify_finished", Some("server_notify_finished_help")), ("server_short_turn", Some("server_short_turn_help")),
        ("server_notify_dead", Some("server_notify_dead_help")), ("server_stall", Some("server_stall_help")), ("server_quiet", Some("server_quiet_why"))]),
    (Page::ProjectFolders, &[("project_folders_listed", Some("project_folders_lead")), ("project_folders_found", None), ("project_folders_type", None)]),
    (Page::Worktrees, &[("worktree_settings_location", Some("worktree_settings_location_help")),
        ("worktree_settings_inactive", Some("worktree_settings_inactive_help")), ("worktree_settings_merged", Some("worktree_settings_merged_help")),
        ("worktree_settings_unchanged", Some("worktree_settings_unchanged_help")), ("worktree_settings_keep", Some("worktree_settings_keep_help"))]),
    (Page::Attachments, &[("server_keep_attachments", Some("server_keep_attachments_help"))]),
    (Page::Windows, &[("computer_control_enable", Some("computer_control_enable_hint")),
        ("computer_control_step_program", None), ("computer_control_dir", None), ("computer_control_target", Some("computer_control_target_hint")),
        ("computer_control_step_jev", Some("computer_control_jev_status")), ("computer_control_llm", Some("computer_control_llm_hint"))]),
    (Page::Advanced, &[("server_automations", Some("server_automations_help")), ("server_thinking", Some("server_thinking_help")),
        ("server_compact_limit", Some("server_compact_limit_help")),
        ("server_idle_compaction", Some("server_idle_compaction_help")), ("server_idle_compaction_min", Some("server_idle_compaction_min_help")),
        ("server_editor", Some("server_editor_help")),
        ("server_machine_only", Some("server_machine_only_help")), ("server_env", Some("server_env_help"))]),
    (Page::Jev, &[("server_jev_key", Some("server_jev_key_help")), ("server_jev_default", Some("server_jev_default_help")),
        ("server_jev_endpoint", Some("server_jev_endpoint_help")), ("server_jev_model", Some("server_jev_model_help")),
        ("server_jev_aux_mode", Some("server_jev_aux_mode_session_help")),
        ("server_jev_aux_endpoint", Some("server_jev_aux_endpoint_help")), ("server_jev_aux_key", Some("server_jev_aux_key_help")),
        ("server_jev_aux_model", Some("server_jev_aux_model_help")), ("server_jev_aux_effort", Some("server_jev_aux_effort_help")),
        ("server_jev_provider", Some("server_jev_provider_help"))]),
    (Page::Memory, &[("memory_page_master", Some("memory_page_tagline")), ("memory_page_how", Some("memory_page_how_side")),
        ("memory_page_stats", None), ("memory_beta_title", Some("memory_beta_intro")), ("dream_enabled", Some("dream_enabled_hint")), ("dream_user_memory", Some("dream_user_memory_hint")),("dream_machine", Some("dream_machine_hint")),
        ("dream_key", Some("dream_key_hint")), ("dream_hour", None), ("dream_project_cap", Some("dream_project_cap_hint")),
        ("dream_month_cap", Some("dream_month_cap_hint")), ("dream_month_spent", None), ("dream_projects", None),
        ("dream_suggestions", Some("dream_suggestions_hint")), ("habits_title", Some("habits_off")),
        ("memory_page_sum_title", Some("memory_page_sum_sub")), ("memory_page_search_title", Some("memory_page_search_sub")),
        ("memory_page_machines_title", Some("memory_page_machines_sub")), ("memory_page_transfer_title", Some("memory_page_transfer_sub")),
        ("memory_page_files_title", Some("memory_page_files_sub"))]),
];

/// Texto de uma linha da busca: as chaves sem `native_` são as que o web também usa.
pub(super) fn row_text(key: &str) -> String {
    let text = tr(key);
    if text == key { tr_shared(key, &[]) } else { text }
}

/// Um resultado da busca: a linha de uma página, ou a própria página (`row: None`) quando ela ainda não tem linhas.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Found { page: Page, row: Option<&'static str> }

impl Found {
    fn label(self) -> String {
        match self.row { Some(row) => format!("{} › {}", self.page.title(), row_text(row)), None => self.page.title() }
    }
}

/// Minúsculas e sem acento, para "aparencia" achar "Aparência".
pub(super) fn fold(text: &str) -> String {
    text.chars().flat_map(char::to_lowercase).filter(|c| !('\u{300}'..='\u{36f}').contains(c)).map(|c| match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' => 'a', 'é' | 'è' | 'ê' | 'ë' => 'e', 'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o', 'ú' | 'ù' | 'û' | 'ü' => 'u', 'ç' => 'c', 'ñ' => 'n', c => c,
    }).collect()
}

/// Índices dos textos (título, descrição) que contêm a busca; busca vazia não acha nada.
fn matching(query: &str, texts: &[(String, String)]) -> Vec<usize> {
    let query = fold(query.trim());
    if query.is_empty() { return Vec::new(); }
    texts.iter().enumerate().filter(|(_, (title, desc))| fold(title).contains(&query) || fold(desc).contains(&query)).map(|(n, _)| n).collect()
}

fn find(query: &str) -> Vec<Found> {
    let rows = PAGE_ROWS.iter().flat_map(|&(page, rows)| rows.iter()
        // Sem bandeja no sistema a linha não é desenhada.
        .filter(|(title, _)| crate::tray::SUPPORTED || *title != "settings_tray")
        .filter(|(title, _)| cfg!(target_os = "linux") || !matches!(*title, "settings_chrome_autofill" | "settings_full_chrome"))
        .map(move |&(title, desc)| (Found { page, row: Some(title) }, row_text(title), desc.map(row_text).unwrap_or_default())));
    // Quem já conhecia o Manual e a Configuração compartilhada pode continuar procurando pelo nome antigo.
    let pages = Page::sections().map(|page| {
        let alias = match page { Page::Manual => tr_shared("manual_title", &[]), Page::Servers => tr_shared("shared_config_title", &[]),
            // Quem procura digita o nome do app.
            Page::OutsideApps => crate::api::outside_apps::catalog().iter().map(|app| app.name()).collect::<Vec<_>>().join(" "),
            _ => String::new() };
        (Found { page, row: None }, page.title(), alias)
    });
    let all: Vec<_> = rows.chain(pages).collect();
    let texts: Vec<(String, String)> = all.iter().map(|(_, title, desc)| (title.clone(), desc.clone())).collect();
    matching(query, &texts).into_iter().map(|n| all[n].0).collect()
}

/// Caixa do "Ver ao vivo": largura do web e o quanto dela precisa ficar dentro da janela.
const LIVE_WIDTH: f32 = 360.;
const LIVE_VISIBLE: [f32; 2] = [120., 40.];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Knob { TintStrength, Transparency, Solidity, SheetSolidity, Contrast, Line, Column }

impl Knob {
    const ALL: [Knob; 7] = [Knob::TintStrength, Knob::Transparency, Knob::Solidity, Knob::SheetSolidity, Knob::Contrast, Knob::Line, Knob::Column];

    // A força da tinta é do modo que está na tela (escuro ou claro), como a cor.
    fn read(self, a: &Appearance) -> u16 {
        match self { Knob::TintStrength => a.colors(theme::is_dark()).tint_strength, Knob::Transparency => a.transparency, Knob::Solidity => a.solidity,
            Knob::SheetSolidity => a.sheet_solidity, Knob::Contrast => a.text_contrast, Knob::Line => a.line_height, Knob::Column => a.column }
    }

    fn write(self, a: &mut Appearance, value: u16) {
        match self { Knob::TintStrength => a.colors_mut(theme::is_dark()).tint_strength = value, Knob::Transparency => a.transparency = value,
            Knob::Solidity => a.solidity = value, Knob::SheetSolidity => a.sheet_solidity = value, Knob::Contrast => a.text_contrast = value,
            Knob::Line => a.line_height = value, Knob::Column => a.column = value }
    }

    fn range(self) -> (f32, f32) {
        match self {
            Knob::TintStrength => (5., 100.),
            Knob::Transparency | Knob::Solidity | Knob::SheetSolidity | Knob::Contrast => (0., 100.),
            Knob::Line | Knob::Column => (50., 150.),
        }
    }
}

/// As três áreas com fonte e tamanho escolhidos em listas, como no Zeron.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Area { Text, Code, Terminal }

/// Base do 100% do texto, maior opção e teto do "Personalizado", em px. Antes dos temas o 100% dizia 14 px.
fn text_scale() -> (f32, u16, f32) {
    if theme::before_themes() { return (14., 20, 21.); }
    let base = super::conversation_metrics(false).0;
    (base, (base * 1.5) as u16, base * 1.5)
}

impl Area {
    const ALL: [Area; 3] = [Area::Text, Area::Code, Area::Terminal];

    /// Tamanhos oferecidos, como o arquivo os grava: texto em % da base de `text_scale`, código em meio pixel, terminal em px.
    fn sizes(self) -> Vec<u16> {
        match self {
            Area::Text => { let (base, top, _) = text_scale(); (9..=top).map(|px| (px as f32 * 100. / base).round() as u16).collect() }
            Area::Code => (20..=36).collect(),
            Area::Terminal => (8..=24).collect(),
        }
    }

    fn px(self, stored: u16) -> f32 {
        match self { Area::Text => text_scale().0 * stored as f32 / 100., Area::Code => stored as f32 / 2., Area::Terminal => stored as f32 }
    }

    /// O tamanho digitado em "Personalizado", preso na faixa que o arquivo aceita (`Appearance::clamped`).
    fn stored(self, px: f32) -> u16 {
        match self {
            Area::Text => { let (base, _, max) = text_scale(); (px.clamp(7., max) * 100. / base).round() as u16 }
            Area::Code => (px.clamp(8., 24.) * 2.).round() as u16,
            Area::Terminal => px.clamp(8., 24.).round() as u16,
        }
    }

    fn size(self, a: &Appearance) -> u16 {
        match self { Area::Text => a.text_size, Area::Code => a.code_size, Area::Terminal => a.terminal_size }
    }

    fn set_size(self, a: &mut Appearance, value: u16) {
        match self { Area::Text => a.text_size = value, Area::Code => a.code_size = value, Area::Terminal => a.terminal_size = value }
    }

    fn set_font(self, a: &mut Appearance, family: &str) {
        match self {
            Area::Text => a.font = Font::from_family(family),
            Area::Code => a.code_font = CodeFont::from_family(family),
            Area::Terminal => a.terminal_font = CodeFont::from_family(family),
        }
    }

    /// A família que o desenho usa hoje, com "Sistema" já resolvida.
    fn family(self, a: &Appearance, window: &Window, cx: &App) -> SharedString {
        match self {
            Area::Text => a.font.family().into(),
            Area::Code => match a.code_font {
                CodeFont::JetBrainsMono => theme::CODE_MONO.into(),
                CodeFont::System => theme::original_code_typography(cx).0,
                CodeFont::Named(name) => name.0.into(),
            },
            Area::Terminal => crate::term_view::terminal_font(window).family,
        }
    }

    /// Fontes instaladas com a de agora marcada; a de agora entra no topo se não estiver instalada.
    fn font_items(self, fonts: &[SharedString], window: &Window, cx: &App) -> (SearchableVec<SharedString>, IndexPath) {
        let current = self.family(&appearance::get(), window, cx);
        let mut items = fonts.to_vec();
        let at = items.iter().position(|f| *f == current).unwrap_or_else(|| { items.insert(0, current); 0 });
        (SearchableVec::new(items), IndexPath::new(at))
    }

    /// Lista de tamanhos e, no fim, "Personalizado": marcado quando o gravado não está na lista (aí leva o valor no
    /// rótulo) ou quando a pessoa acabou de escolhê-lo.
    fn size_items(self, custom_open: bool) -> (Vec<SizeChoice>, IndexPath) {
        let (sizes, stored) = (self.sizes(), self.size(&appearance::get()));
        let exact = sizes.iter().position(|s| *s == stored);
        let custom = SizeChoice { label: match exact { Some(_) => tr("settings_size_custom"), None => px_label(self.px(stored)) }.into(), value: CUSTOM_SIZE };
        let at = exact.filter(|_| !custom_open).unwrap_or(sizes.len());
        let mut items: Vec<SizeChoice> = sizes.into_iter().map(|value| SizeChoice { label: px_label(self.px(value)).into(), value }).collect();
        items.push(custom);
        (items, IndexPath::new(at))
    }

    /// O campo de "Personalizado" aparece com ele escolhido ou com um valor gravado fora da lista.
    fn custom_shown(self, custom_open: bool) -> bool {
        custom_open || !self.sizes().contains(&self.size(&appearance::get()))
    }
}

/// "12,5 px": meio pixel é o passo mais fino que as listas oferecem.
fn px_label(px: f32) -> String { format!("{} px", px_number(px)) }

fn px_number(px: f32) -> String { ((px * 2.).round() / 2.).to_string().replace('.', &tr("decimal")) }

/// Valor do item "Personalizado": nenhum tamanho gravado vale 0.
const CUSTOM_SIZE: u16 = 0;

#[derive(Clone)]
struct SizeChoice { label: SharedString, value: u16 }

impl SearchableListItem for SizeChoice {
    type Value = u16;
    fn title(&self) -> SharedString { self.label.clone() }
    fn value(&self) -> &u16 { &self.value }
}

type FontPick = Entity<SelectState<SearchableVec<SharedString>>>;
type SizePick = Entity<SelectState<Vec<SizeChoice>>>;

/// Estado vivo da página: os controles deslizantes guardam posição e arrasto entre desenhos.
pub(super) struct SettingsUi {
    navigation: navigation::Navigation,
    sliders: Vec<(Knob, Entity<SliderState>)>,
    /// Fontes instaladas, lidas uma vez ao abrir o app.
    fonts: Vec<SharedString>,
    type_picks: Vec<(Area, FontPick, SizePick)>,
    /// Campo do tamanho personalizado de cada área e as áreas em que ele foi escolhido na lista.
    custom_sizes: Vec<(Area, Entity<InputState>)>,
    custom_open: Vec<Area>,
    /// Largura digitada da aba, em px.
    tab_width_input: Entity<InputState>,
    /// Cor livre de Destaque e de Tinta.
    accent_picker: Entity<ColorPickerState>,
    tint_picker: Entity<ColorPickerState>,
    /// Campo inline de "Salvar como tema" na galeria de Temas.
    pub(super) theme_save_open: bool,
    pub(super) theme_save_name: Entity<InputState>,
    search: Entity<InputState>,
    /// Resultados da busca, refeitos quando o texto muda; o desenho só lê.
    found: Vec<Found>,
    /// Resultado marcado pelas setas.
    pick: usize,
    /// Linha levada pela busca: fica destacada até outra busca ou até sair da página.
    hit: Option<&'static str>,
    pub(super) scroll: ScrollHandle,
    /// A posição da linha só é conhecida no desenho: este sinal pede a rolagem até ela lá.
    reveal: Rc<Cell<bool>>,
    /// Seção da Aparência levada pelo atalho: rola até ela como a busca, sem o destaque.
    jump: Option<&'static str>,
    appearance_section: appearance_page::SectionSelection,
    /// A Aparência numa caixa sobre a conversa, em vez da página.
    pub live: bool,
    /// Arrasto da caixa: ponto onde começou e o canto que ela tinha.
    drag: Option<(Point<Pixels>, [f32; 2])>,
    /// Onde ligar o desfoque, aberto pelo botão da linha (o tooltip não chega pelo teclado).
    blur_hint: bool,
    /// Peça que o editor das linhas acabou de mudar e quando: ela brilha na barra e nas abas por um instante.
    pub(super) row_flash: Option<(crate::row_layout::Change, Instant)>,
    /// O editor das linhas aberto sobre a conversa, na vista escolhida.
    pub(super) row_editor: Option<crate::row_layout::View>,
    /// Recusa ou aviso do editor das linhas, com a hora em que apareceu.
    row_notice: Option<(String, Instant)>,
    /// Seções abertas do editor das linhas, e se ele mostra as faixas de arrastar.
    row_open: HashSet<&'static str>,
    row_arrange: bool,
    /// O ajuste a que a prévia levou, com a hora do clique, e o pedido de rolar até ele.
    row_hit: Option<(crate::row_layout::ItemKind, Instant)>,
    row_scroll: ScrollHandle,
    row_reveal: Rc<Cell<bool>>,
    /// Code Mode já ligado no settings.json do servidor (`GET /api/claude/code-mode`), por conexão; `None` antes de perguntar.
    code_mode_settings: Option<(u64, bool)>,
    /// Opções da tela Beta no servidor (`/api/session-options`), por conexão; `None` dentro = ainda lendo.
    memory_epoch: u64,
    pub(super) memory_news: Option<crate::tour::Note>,
    pub(super) engines_news: Option<crate::tour::Note>,
    /// O estado vivo da página Memória.
    memory_page: memory_page::PageUi,
    /// O estado vivo da Bancada de agentes, também fora da página: a pílula e o aviso do fim moram nele.
    pub(super) bench: bench_page::PageUi,
    session_options: Option<(u64, Option<crate::api::SessionOptions>)>,
    /// Leitura ou gravação das opções que falhou, mostrada na linha do Code Mode.
    session_options_error: Option<String>,
    /// A conexão com uma gravação das opções ainda sem resposta: as linhas da tela Beta esperam por ela.
    session_options_saving: Option<u64>,
    /// Conversa nova escolhida aqui que o servidor daquela conexão ainda não recebeu.
    conversation_pending: Option<(u64, bool)>,
    /// Flag Beta "Nova coordenação" no servidor (`/api/coordination/beta`), por conexão; `None` dentro = ainda lendo.
    coordination_beta: Option<(u64, Option<bool>)>,
    /// Falha na leitura ou gravação da Nova coordenação, mostrada na linha dela na página Beta.
    pub(super) coordination_beta_error: Option<String>,
    /// Conexão com gravação da Nova coordenação em voo.
    coordination_beta_saving: Option<u64>,
    /// Estado do Ardia (Beta) no servidor (`GET /api/ardia`), por conexão; `None` dentro = carregando.
    ardia_status: Option<(u64, Option<beta_page::ArdiaStatus>)>,
    /// Erro da última consulta, gravação ou instalação do Ardia, mostrado na linha do Beta.
    ardia_error: Option<(u64, String)>,
    /// Gravação ou pedido de instalação do Ardia em voo nesta conexão.
    ardia_saving: Option<u64>,
    /// Polling de 1 s enquanto uma instalação do Ardia está em andamento no servidor.
    ardia_poll: Option<Task<()>>,
    /// Sequência monotônica das consultas/gravações do Ardia para descartar respostas fora de ordem.
    ardia_seq: u64,
    _subscriptions: Vec<Subscription>,
    _disk_watch: Task<()>,
}

/// Aparência gravada por fora com o app aberto (configuração compartilhada): sem reler, o próximo ajuste aqui
/// gravaria por cima o valor antigo da memória.
/// Na mesma volta: a pasta de temas (o agente instala por ela), o pedido de aplicar deixado pelo servidor e a cor de
/// destaque do sistema, que o tema Vidro acompanha.
fn watch_disk(window: &mut Window, cx: &mut Context<Hangar>) -> Task<()> {
    cx.spawn_in(window, async move |this, cx| {
        // Começa sem leitura: a primeira cor do sistema pode chegar entre o `sync_kit` da abertura e este laço.
        let mut accent = None;
        loop {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let (read, themes_changed, request) = cx.background_executor().spawn(async {
                // O pedido vem logo depois da instalação: sem releitura forçada, o tema novo pode ainda não estar na lista.
                let request = crate::themes::take_request();
                let themes_changed = crate::themes::rescan(request.is_some());
                (appearance::changed_on_disk().then(appearance::load), themes_changed, request)
            }).await;
            let accent_changed = std::mem::replace(&mut accent, crate::system_accent::get()) != accent;
            if read.is_none() && !themes_changed && request.is_none() && !accent_changed { continue; }
            let alive = this.update_in(cx, |this, window, cx| {
                if themes_changed { crate::themes::load_fonts(cx); }
                if let Some(read) = read { this.receive_disk_appearance(read, window, cx); }
                match request {
                    Some(id) => this.apply_theme_keeping_look(&id, window, cx),
                    None if themes_changed || accent_changed => {
                        theme::sync_kit(Some(window), cx);
                        this.restyle_conversation(cx);
                        cx.notify();
                    }
                    None => {}
                }
            });
            if alive.is_err() { break; }
        }
    })
}

#[derive(Clone, Copy)]
enum Custom { Accent, Tint }

pub(in crate::app) fn to_hex(color: Hsla) -> u32 {
    let c = color.to_rgb();
    let channel = |v: f32| (v.clamp(0., 1.) * 255.).round() as u32;
    (channel(c.r) << 16) | (channel(c.g) << 8) | channel(c.b)
}

impl SettingsUi {
    pub fn new(window: &mut Window, cx: &mut Context<Hangar>) -> Self {
        let current = appearance::get();
        let mut sliders = Vec::new();
        let mut subscriptions = Vec::new();
        for knob in Knob::ALL {
            let (min, max) = knob.range();
            let state = cx.new(|_| SliderState::new().min(min).max(max).step(1.).default_value(knob.read(&current) as f32));
            subscriptions.push(cx.subscribe_in(&state, window, move |this: &mut Hangar, _, event: &SliderEvent, _, cx| {
                // Mudança aparece enquanto arrasta; o arquivo só é gravado ao soltar.
                let (value, done) = match event { SliderEvent::Change(v) => (v.start(), false), SliderEvent::Release(v) => (v.start(), true) };
                let mut next = appearance::get();
                knob.write(&mut next, value.round().max(0.) as u16);
                this.apply_appearance(next, done, cx);
            }));
            sliders.push((knob, state));
        }
        let fonts: Vec<SharedString> = window.text_system().all_font_names().into_iter().map(SharedString::from).collect();
        let mut type_picks = Vec::new();
        let mut custom_sizes = Vec::new();
        for area in Area::ALL {
            let (items, at) = area.font_items(&fonts, window, cx);
            let font = cx.new(|cx| SelectState::new(items, Some(at), window, cx).searchable(true));
            subscriptions.push(cx.subscribe_in(&font, window, move |this: &mut Hangar, _, event: &SelectEvent<SearchableVec<SharedString>>, _, cx| {
                let SelectEvent::Confirm(Some(family)) = event else { return };
                let mut next = appearance::get();
                area.set_font(&mut next, family);
                this.apply_appearance(next, true, cx);
            }));
            let (items, at) = area.size_items(false);
            let size = cx.new(|cx| SelectState::new(items, Some(at), window, cx));
            let custom = cx.new(|cx| InputState::new(window, cx).placeholder("px")
                .default_value(px_number(area.px(area.size(&appearance::get())))));
            subscriptions.push(cx.subscribe_in(&size, window, move |this: &mut Hangar, _, event: &SelectEvent<Vec<SizeChoice>>, window, cx| {
                let SelectEvent::Confirm(Some(value)) = event else { return };
                this.settings_ui.custom_open.retain(|a| *a != area);
                if *value == CUSTOM_SIZE {
                    this.settings_ui.custom_open.push(area);
                    if let Some((_, input)) = this.settings_ui.custom_sizes.iter().find(|(a, _)| *a == area) {
                        input.update(cx, |input, cx| input.focus(window, cx));
                    }
                    cx.notify();
                    return;
                }
                let mut next = appearance::get();
                area.set_size(&mut next, *value);
                this.apply_appearance(next, true, cx);
                this.sync_type_picks(window, cx);
            }));
            subscriptions.push(cx.subscribe_in(&custom, window, move |this: &mut Hangar, input, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) { return; }
                let typed = input.read(cx).value().trim().replace(',', ".");
                // O gravado é mais fino que o meio pixel à vista: sair do campo sem mudar o número não pode arredondá-lo.
                let shown = (area.px(area.size(&appearance::get())) * 2.).round() / 2.;
                if let Some(px) = typed.trim_end_matches("px").trim().parse::<f32>().ok().filter(|px| px.is_finite() && *px != shown) {
                    let mut next = appearance::get();
                    area.set_size(&mut next, area.stored(px));
                    this.apply_appearance(next, true, cx);
                }
                // Valor que caiu num da lista volta a aparecer como item dela; fora dela o campo continua à vista.
                this.settings_ui.custom_open.retain(|a| *a != area);
                this.sync_type_picks(window, cx);
            }));
            type_picks.push((area, font, size));
            custom_sizes.push((area, custom));
        }
        let tab_width_input = cx.new(|cx| InputState::new(window, cx).placeholder("px").default_value(current.tab_custom_width.to_string()));
        subscriptions.push(cx.subscribe_in(&tab_width_input, window, |this: &mut Hangar, input, event: &InputEvent, window, cx| {
            if !matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) { return; }
            let typed = input.read(cx).value().trim().trim_end_matches("px").trim().replace(',', ".").parse::<f32>();
            let mut next = appearance::get();
            // Fora dos limites, quem corta é a própria aparência ao gravar.
            if let Some(width) = typed.ok().filter(|w| w.is_finite()).map(|w| w.round() as u16).filter(|w| *w != next.tab_custom_width) {
                next.tab_custom_width = width;
                this.apply_appearance(next, true, cx);
            }
            // O campo mostra o valor em vigor, também depois de um texto que não é número.
            this.sync_tab_width(window, cx);
        }));
        let mut picker = |which: Custom, cx: &mut Context<Hangar>| {
            let colors = *current.colors(theme::is_dark());
            let saved = match which { Custom::Accent => colors.accent, Custom::Tint => colors.tint };
            let state = cx.new(|cx| {
                let mut state = ColorPickerState::new(window, cx);
                if let Swatch::Custom(Hex(hex)) = saved { state.set_value(rgb(hex), window, cx); }
                state
            });
            subscriptions.push(cx.subscribe_in(&state, window, move |this: &mut Hangar, _, event: &ColorPickerEvent, _, cx| {
                let ColorPickerEvent::Change(Some(color)) = event else { return };
                let mut next = appearance::get();
                let mode = next.colors_mut(theme::is_dark());
                let swatch = Swatch::Custom(Hex(to_hex(*color)));
                match which { Custom::Accent => mode.accent = swatch, Custom::Tint => mode.tint = swatch }
                this.apply_appearance(next, true, cx);
            }));
            state
        };
        let accent_picker = picker(Custom::Accent, cx);
        let tint_picker = picker(Custom::Tint, cx);
        let theme_save_name = cx.new(|cx| InputState::new(window, cx).placeholder(tr("themes_save_name")));
        subscriptions.push(cx.subscribe_in(&theme_save_name, window, |this: &mut Hangar, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) { this.confirm_save_theme(window, cx); }
        }));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("settings_search")));
        subscriptions.push(cx.subscribe_in(&search, window, |this: &mut Hangar, state, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                // Atualizações e Manual somem para o convidado, e a Bancada no servidor que nunca a usou; a busca também não os acha.
                let shown = this.settings_shown(None);
                let found = find(&state.read(cx).value()).into_iter().filter(|f| shown.keeps(f.page)).collect();
                let ui = &mut this.settings_ui;
                ui.found = found;
                (ui.pick, ui.hit) = (0, None);
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.search_go(None, window, cx),
            _ => {}
        }));
        Self { navigation: Default::default(), sliders, fonts, type_picks, custom_sizes, custom_open: Vec::new(), tab_width_input,
            accent_picker, tint_picker, theme_save_open: false, theme_save_name, search, found: Vec::new(), pick: 0, hit: None, scroll: ScrollHandle::new(),
            reveal: Rc::new(Cell::new(false)), jump: None, appearance_section: Default::default(), live: false, drag: None, blur_hint: false, row_flash: None, row_editor: None, row_notice: None,
            row_open: HashSet::from(["code", "appearance"]), row_arrange: false, row_hit: None, row_scroll: ScrollHandle::new(), row_reveal: Rc::new(Cell::new(false)), code_mode_settings: None, memory_epoch: 0, memory_news: None, engines_news: None, memory_page: Default::default(), bench: Default::default(), session_options: None, session_options_error: None, session_options_saving: None, conversation_pending: None, ardia_status: None, ardia_error: None, ardia_saving: None, ardia_poll: None, ardia_seq: 0, coordination_beta: None, coordination_beta_error: None, coordination_beta_saving: None, _subscriptions: subscriptions,
            _disk_watch: watch_disk(window, cx) }
    }

    fn slider(&self, knob: Knob) -> &Entity<SliderState> {
        &self.sliders.iter().find(|(k, _)| *k == knob).expect("every knob has a slider").1
    }
}

fn swatch_ring(selected: bool) -> Hsla { if selected { theme::text() } else { transparent_black() } }

impl Hangar {
    pub(super) fn open_settings(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_session_numbers(cx);
        self.keyboard.cancel_edit();
        self.costs.view = None;
        (self.worktrees.view, self.worktrees.open) = (None, None);
        self.close_reviews(window, cx);
        self.close_night(window, cx);
        self.mission.open = false;
        self.close_memory_map(window, cx);
        // O ícone de saúde sai da tela com a página: o popover dele fecharia sem desenho e voltaria ao fechar a página.
        if std::mem::take(&mut self.health_open) { self.popup_tip_closed(); }
        self.side.actions_open = false;
        // A navegação entre páginas também passa por aqui; o que é por abertura só roda saindo de fechadas.
        let opening = self.settings.replace(page).is_none();
        self.settings_ui.navigation.select(page);
        self.api_keys.notice = None;
        self.api_keys.error = None;
        self.api_keys.error_feature = None;
        if matches!(page, Page::ApiKeys | Page::Memory | Page::Jev | Page::Voice) {
            self.api_keys.stale = true;
            if matches!(self.api_keys.snapshot, Some(Err(_))) {
                self.api_keys.snapshot = None;
            }
        }
        self.settings_ui.live = false;
        self.settings_ui.memory_news = None;
        self.settings_ui.engines_news = None;
        self.settings_ui.hit = None;
        if page == Page::Appearance { self.settings_ui.appearance_section = Default::default(); }
        // Toda página abre do topo; a rolagem é uma só para todas as páginas.
        self.settings_ui.scroll.set_offset(point(px(0.), px(0.)));
        // Busca de uma abertura anterior não volta no lugar da navegação.
        self.settings_ui.search.update(cx, |input, cx| input.set_value("", window, cx));
        (self.settings_ui.found, self.settings_ui.pick) = (Vec::new(), 0);
        // O campo de mensagem sai da tela com a página aberta; com o foco nele, o Esc não chega à raiz.
        self.root_focus.focus(window, cx);
        self.close_controls();
        self.command_panel = false;
        self.close_recent();
        // Na troca de página, as bolinhas do que chegou ficam até a próxima abertura.
        if opening { self.guide_settings_opened(cx); }
        self.settings_opened(page, window, cx);
        cx.notify();
    }

    /// Só para fotografar no build de debug: `HANGAR_NATIVE_OPEN=settings:<chave da página>` abre a página quando o servidor
    /// conecta, rolada até a linha de `settings:<página>#<linha>`; `row-editor:<seção>` (ou `:arrange`) abre o editor das linhas nela, e `list-search`, o filtro da lupa.
    #[cfg(debug_assertions)]
    pub(super) fn open_settings_from_env(&mut self, cx: &mut Context<Self>) {
        let Ok(open) = std::env::var("HANGAR_NATIVE_OPEN") else { return };
        if open == "list-search" { self.sidebar.search_open = true; cx.notify(); return; }
        if let Some(part) = open.strip_prefix("row-editor:") {
            static OPENED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if OPENED.swap(true, std::sync::atomic::Ordering::Relaxed) { return; }
            self.settings_ui.row_editor = Some(appearance::get().navigation.row_view());
            self.settings_ui.row_arrange = part == "arrange";
            self.settings_ui.row_open = crate::row_layout::PIECE_GROUPS.iter().map(|(key, _)| *key).chain(["appearance", "list"]).filter(|key| part.split(',').any(|p| p == *key)).collect();
            cx.notify();
            return;
        }
        let Some(target) = open.strip_prefix("settings:") else { return };
        let (key, row) = target.split_once('#').unwrap_or((target, ""));
        let Some(page) = Page::sections().find(|p| p.key() == Page::current_key(key)) else { return };
        // Só na primeira conexão: fechada a página, a reconexão não a reabre. As leituras dela vêm do fluxo da reconexão.
        static OPENED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if self.settings.is_some() || OPENED.swap(true, std::sync::atomic::Ordering::Relaxed) { return; }
        self.settings_ui.navigation.select(page);
        self.settings = Some(page);
        let rows = PAGE_ROWS.iter().find(|(p, _)| *p == page).map_or(&[][..], |(_, rows)| rows);
        if let Some((row, _)) = rows.iter().find(|(name, _)| *name == row) {
            self.settings_ui.hit = Some(row);
            self.settings_ui.reveal.set(true);
            self.server_config.reveal(row);
        }
        cx.notify();
    }

    /// Só para fotografar no build de debug: `HANGAR_NATIVE_OPEN=session:<nome>` abre a conversa assim que ela chega na lista;
    /// com `#context` no fim, o cartão do contexto abre em seguida, e com `#actions`, o menu de ações do painel lateral.
    #[cfg(debug_assertions)]
    pub(super) fn open_session_from_env(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = std::env::var("HANGAR_NATIVE_OPEN").ok().and_then(|open| open.strip_prefix("session:").map(str::to_owned)) else { return };
        let (name, extra) = name.split_once('#').map_or((name.clone(), String::new()), |(name, extra)| (name.to_owned(), extra.to_owned()));
        static OPENED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if OPENED.swap(true, std::sync::atomic::Ordering::Relaxed) { return; }
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
            let opened = this.update_in(cx, |this, window, cx| {
                let Some(session) = this.sessions.iter().find(|s| s.name == name && s.readable()).cloned() else { return false };
                this.select(session, window, cx);
                true
            });
            if !matches!(opened, Ok(false)) {
                if !extra.is_empty() {
                    cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
                    let _ = this.update(cx, |this, cx| if extra == "actions" { this.open_side_actions(cx) } else { this.toggle_context_card(cx) });
                }
                return;
            }
        }).detach();
    }

    /// Idioma trocado: o texto guardado no campo de busca acompanha.
    pub(super) fn relabel_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_ui.search.update(cx, |input, cx| input.set_placeholder(tr("settings_search"), window, cx));
        self.sync_type_picks(window, cx);
        self.relabel_worktree_settings(window, cx);
        self.relabel_guide(window, cx);
    }

    pub(super) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.take().is_some() {
            self.tour.dismiss_news_for(crate::tour::anchors::API_KEYS);
            self.tour.dismiss_news_for(crate::tour::anchors::TUTORIAL_GALLERY);
            self.tour.dismiss_news_for(crate::tour::anchors::TRANSCRIPTION_MODELS);
            self.keyboard.cancel_edit();
            self.settings_pages_left(None, window, cx);
            let ui = &mut self.settings_ui;
            (ui.live, ui.hit, ui.drag) = (false, None, None);
            self.root_focus.focus(window, cx);
            cx.notify();
        }
    }

    /// As páginas que a pessoa deixou (todas, com `staying` vazio): o que estava em andamento segue e a volta mostra como
    /// ficou; saem só os segredos digitados, a senha revelada do Cofre e o que é só de tela.
    pub(super) fn settings_pages_left(&mut self, staying: Option<Page>, window: &mut Window, cx: &mut Context<Self>) {
        let left = |page: Page| staying != Some(page);
        if left(Page::Vault) && let Some((_, page)) = self.vault_page.clone() { page.update(cx, |page, cx| page.left(window, cx)); }
        if left(Page::Memory) && let Some((_, page)) = self.settings_ui.memory_page.dream_page.clone() { page.update(cx, |page, cx| page.left(window, cx)); }
        if left(Page::Accounts) { self.accounts_page_left(window, cx); }
        if left(Page::Guests) { self.guests_page_left(window, cx); }
        if left(Page::Connect) { self.connect_page_left(window, cx); }
        if left(Page::Shortcuts) { self.shortcuts_page_left(window, cx); }
        if left(Page::HeavyCommands) { self.heavy_commands_left(); }
        if left(Page::Webhooks) { self.webhooks_page_left(); }
        if left(Page::Status) { self.status_left(); }
        if left(Page::WhatsApp) { self.whatsapp_page_left(); }
        if left(Page::OutsideApps) && let Some((_, page)) = self.outside_apps_page.clone() { page.update(cx, |page, _| page.left()); }
        if left(Page::Bench) { self.bench_page_left(cx); }
    }

    /// A página guardada, se ela é da conexão (ou da chave) atual: sair das Configurações não a descarta, trocar de
    /// servidor sim.
    pub(super) fn kept_page<K: PartialEq, T: Clone>(slot: &Option<(K, T)>, key: &K) -> Option<T> {
        slot.as_ref().filter(|(at, _)| at == key).map(|(_, page)| page.clone())
    }

    /// Volta a uma página que ficou viva: relê do servidor por baixo do que está na tela, sem apagar o resultado da
    /// última ação. Na primeira abertura ela ainda não existe e nasce lendo.
    pub(super) fn kept_page_reopened(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        match page {
            Page::Plugins => if let Some((_, page)) = self.plugins_page.clone() { page.update(cx, |page, cx| page.reopened(window, cx)); },
            Page::Integrations => if let Some((_, page)) = self.integrations_page.clone() { page.update(cx, |page, cx| page.reopened(window, cx)); },
            Page::OutsideApps => if let Some((_, page)) = self.outside_apps_page.clone() { page.update(cx, |page, cx| page.entered(cx)); },
            Page::Vault => if let Some((_, page)) = self.vault_page.clone() { page.update(cx, |page, cx| page.reopened(window, cx)); },
            Page::Memory => self.memory_dream_reopened(window, cx),
            _ => {}
        }
    }

    /// A caixa ao vivo está na tela: a conversa por baixo continua sendo a janela.
    pub(super) fn settings_live(&self) -> bool { self.settings.is_some() && self.settings_ui.live }

    /// Com o foco na busca, o Esc é dela (limpa antes de fechar); a raiz não fecha a página por cima.
    pub(super) fn search_focused(&self, window: &Window, cx: &App) -> bool {
        self.settings_ui.search.read(cx).focus_handle(cx).is_focused(window)
    }

    /// Ctrl+F com a página aberta leva ao campo de busca dela; fora dela, busca na conversa aberta.
    pub(super) fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.connection_dialog || window.has_active_dialog(cx) { return; }
        if self.find_in_file(window, cx) { return; }
        if self.settings.is_none() || self.settings_ui.live { self.open_find(window, cx); return; }
        self.settings_ui.search.update(cx, |input, cx| input.focus(window, cx));
    }

    /// Leva ao resultado escolhido (ou ao marcado pelas setas): abre a página, rola até a linha e a destaca.
    /// O foco fica na busca para as setas continuarem escolhendo.
    fn search_go(&mut self, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let ui = &mut self.settings_ui;
        let Some(&found) = ui.found.get(index.unwrap_or(ui.pick)) else { return };
        if let Some(n) = index { ui.pick = n; }
        let opened = self.settings != Some(found.page);
        ui.navigation.select(found.page);
        ui.hit = found.row;
        match found.row {
            // Linha dentro de seção fechada da Voz: a seção abre, senão não há o que rolar até ela.
            Some(row) => { ui.reveal.set(true); self.server_config.reveal(row); }
            None => { ui.reveal.set(false); ui.scroll.set_offset(point(px(0.), px(0.))); }
        }
        self.settings = Some(found.page);
        if opened {
            if matches!(found.page, Page::ApiKeys | Page::Memory | Page::Jev | Page::Voice) {
                self.api_keys.stale = true;
                if matches!(self.api_keys.snapshot, Some(Err(_))) {
                    self.api_keys.snapshot = None;
                }
            }
            self.settings_opened(found.page, window, cx);
        }
        if found.page == Page::Status && let Some(row) = found.row { self.status_search_result(row); }
        if found.page == Page::Bench && let Some(row) = found.row { self.settings_ui.bench.search_result(row); }
        if found.page == Page::Memory && let Some(row) = found.row { self.memory_search_result(row, cx); }
        cx.notify();
    }

    fn move_pick(&mut self, delta: isize, cx: &mut Context<Self>) {
        let ui = &mut self.settings_ui;
        if ui.found.is_empty() { return; }
        ui.pick = (ui.pick as isize + delta).rem_euclid(ui.found.len() as isize) as usize;
        cx.notify();
    }

    /// Esc na busca: com texto, limpa; vazia, fecha a página como o Esc de fora.
    fn search_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_ui.search.read(cx).value().is_empty() {
            if !self.bench_escape(cx) { self.close_settings(window, cx); }
            return;
        }
        self.settings_ui.search.update(cx, |input, cx| input.set_value("", window, cx));
        let ui = &mut self.settings_ui;
        (ui.found, ui.pick, ui.hit) = (Vec::new(), 0, None);
        cx.notify();
    }

    /// Caixa ao vivo: canto guardado limitado à janela de agora, para ela nunca sumir fora da tela.
    pub(super) fn live_corner(&self, window: &Window) -> [f32; 2] {
        let size = window.viewport_size();
        let [right, bottom] = appearance::get().live_corner;
        [right.min((f32::from(size.width) - LIVE_VISIBLE[0]).max(0.)), bottom.min((f32::from(size.height) - LIVE_VISIBLE[1]).max(0.))]
    }

    /// Arrasto pelo cabeçalho: segue o ponteiro na janela toda; ao soltar, grava onde a caixa ficou.
    pub(super) fn drag_live(&mut self, at: Point<Pixels>, pressed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((start, [right, bottom])) = self.settings_ui.drag else { return };
        let mut next = appearance::get();
        next.live_corner = [right - f32::from(at.x - start.x), bottom - f32::from(at.y - start.y)];
        appearance::set(next);
        let corner = self.live_corner(window);
        next.live_corner = corner;
        if !pressed { self.settings_ui.drag = None; }
        self.apply_appearance(next, !pressed, cx);
    }

    pub(super) fn live_dragging(&self) -> bool { self.settings_ui.drag.is_some() }

    /// Limpa o cache de markdown/código e remede a conversa quando tema, cores ou tipografia mudam.
    pub(super) fn restyle_conversation(&mut self, cx: &mut Context<Self>) {
        self.session_cache.clear();
        self.rich.clear();
        self.chat.invalidate();
        self.sync_rows(cx);
        self.list_state.remeasure();
        self.restyle_subagent(cx);
        self.restyle_tab_preview(cx);
    }

    /// Aplica na hora (o tema lê a cada desenho) e grava fora da thread da janela quando `save`.
    pub(super) fn apply_appearance(&mut self, next: Appearance, save: bool, cx: &mut Context<Self>) {
        let before = appearance::get();
        appearance::set(next);
        theme::sync_kit(None, cx);
        // Quem muda as linhas, o tema ou a tipografia refaz a conversa: a lista guarda a altura e o código destacado de cada linha.
        let rows_changed = (before.tool_look, before.task_list, before.thinking_collapsed,
            before.table_chart, before.code_font, before.code_size, before.conversation_beta)
            != (next.tool_look, next.task_list, next.thinking_collapsed,
                next.table_chart, next.code_font, next.code_size, next.conversation_beta);
        let look_changed = (before.theme_id, before.palette, before.classic_before, before.theme, before.font,
            before.ui_text_offset, before.text_size, before.line_height)
            != (next.theme_id, next.palette, next.classic_before, next.theme, next.font,
                next.ui_text_offset, next.text_size, next.line_height);
        let dark = theme::is_dark();
        let accent_changed = before.colors(dark).accent != next.colors(dark).accent;
        if rows_changed || look_changed || accent_changed {
            self.restyle_conversation(cx);
        }
        if (!next.tab_preview || !next.navigation.tabs()) && !self.subagent_beside() { self.close_tab_preview(cx); }
        if before.keep_in_tray != next.keep_in_tray { self.sync_tray(cx); }
        if before.music_player != next.music_player { self.music_changed(cx); }
        // O editor das linhas acompanha a navegação: mexer na vista que não está na tela não mostra nada.
        if before.navigation != next.navigation && self.settings_ui.row_editor.is_some() {
            self.settings_ui.row_editor = Some(next.navigation.row_view());
        }
        // Compacta/Completa (daqui, da bandeja, do Restaurar ou de outra máquina) manda na faixa sob o nome das abas; a
        // densidade das Conversas, na lista compacta delas.
        let mut layout = crate::row_layout::get();
        if layout.tabs.below_visible() != next.tabs_full || layout.conversations.options.row_compact != next.sidebar_compact {
            layout.align(next.tabs_full, next.sidebar_compact);
            let change = crate::row_layout::set(layout, None);
            if save { self.save_row_layout(change.generation); }
        }
        if save {
            let (connection, tx) = (self.connection, self.tx.clone());
            self.runtime.spawn(async move {
                let result = tokio::task::spawn_blocking(appearance::save).await
                    .map_err(|e| e.to_string()).and_then(|r| r.map_err(|e| e.to_string()));
                let _ = tx.send(Envelope { connection, selection: None, payload: Payload::AppearanceSaved(result) }).await;
            });
        }
        cx.notify();
    }

    /// Aplica o layout das linhas na hora e grava; a Compacta/Completa e a densidade da Aparência acompanham.
    pub(super) fn apply_row_layout(&mut self, next: crate::row_layout::RowLayout, piece: Option<crate::row_layout::ItemKind>, cx: &mut Context<Self>)
        -> crate::row_layout::Change {
        let (below, compact) = (next.tabs.below_visible(), next.conversations.options.row_compact);
        let hide_children = next.tabs.options.hide_child_tags;
        let hide_changed = hide_children != crate::row_layout::shared().tabs.options.hide_child_tags;
        let change = crate::row_layout::set(next, piece);
        self.save_row_layout(change.generation);
        if hide_changed { self.choose_hide_children(hide_children, cx); }
        let appearance = appearance::get();
        if (appearance.tabs_full, appearance.sidebar_compact) != (below, compact) {
            self.apply_appearance(Appearance { tabs_full: below, sidebar_compact: compact, ..appearance }, true, cx);
        } else { cx.notify(); }
        change
    }

    pub(super) fn save_row_layout(&self, generation: u64) {
        let (connection, tx) = (self.connection, self.tx.clone());
        self.runtime.spawn(async move {
            let result = tokio::task::spawn_blocking(move || crate::row_layout::save(generation)).await
                .map_err(|e| e.to_string()).and_then(|r| r.map_err(|e| e.to_string()));
            if result.is_err() { let _ = tx.send(Envelope { connection, selection: None, payload: Payload::RowLayoutSaved(result) }).await; }
        });
    }

    fn receive_disk_appearance(&mut self, read: Result<Appearance, String>, window: &mut Window, cx: &mut Context<Self>) {
        let next = match read {
            Ok(next) => next,
            Err(reason) => return window.push_notification(Notification::warning(tr("appearance_disk_failed").replace("{reason}", &reason)), cx),
        };
        let before = appearance::get();
        self.apply_appearance(next, false, cx);
        if next.language != before.language { self.set_language(next.language, window, cx); }
        self.sync_sliders(window, cx);
        // A imagem pode ter mudado sem mudar a aparência: a configuração compartilhada só toca o arquivo.
        self.refresh_backdrop(window, cx);
    }

    fn reset_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = appearance::get().reset_keeping_choices();
        self.apply_appearance(next, true, cx);
        self.sync_sliders(window, cx);
    }

    /// Traz do app Electron a aparência e o servidor ativo. Das Configurações pergunta antes: tudo o que tem par é trocado.
    pub(super) fn import_electron(&mut self, ask: bool, window: &mut Window, cx: &mut Context<Self>) {
        if ask {
            let weak = cx.entity().downgrade();
            chrome::confirm_alert(window, cx, tr("electron_import_title"), tr("electron_import_desc"), tr("electron_import_ok"),
                ButtonVariant::Primary, move |window, cx| { let _ = weak.update(cx, |this, cx| this.import_electron(false, window, cx)); true });
            return;
        }
        let base = appearance::get();
        let (done, result) = tokio::sync::oneshot::channel();
        self.runtime.spawn_blocking(move || { let _ = done.send(crate::electron::load(base).and_then(crate::electron::save_image)); });
        cx.spawn_in(window, async move |this, cx| {
            let result = result.await.unwrap_or_else(|_| Err(crate::electron::Failure::Read(tr("electron_import_stopped"))));
            let _ = this.update_in(cx, |this, window, cx| this.receive_electron(result, window, cx));
        }).detach();
    }

    fn receive_electron(&mut self, result: Result<crate::electron::Imported, crate::electron::Failure>, window: &mut Window, cx: &mut Context<Self>) {
        let imported = match result {
            Ok(imported) => imported,
            Err(failure) => {
                let note = match failure {
                    crate::electron::Failure::Missing => tr("electron_import_missing"),
                    crate::electron::Failure::Read(reason) => tr("electron_import_failed").replace("{reason}", &reason),
                };
                if self.connection_dialog { self.error = Some(note.clone()); }
                window.push_notification(Notification::warning(note), cx);
                cx.notify();
                return;
            }
        };
        let before = appearance::get();
        let next = imported.appearance;
        let mut what: Vec<String> = crate::electron::changed(&before, &next, imported.image.is_some()).into_iter().map(tr).collect();
        self.apply_appearance(next, true, cx);
        if next.language != before.language { self.set_language(next.language, window, cx); }
        self.sync_sliders(window, cx);
        self.refresh_backdrop(window, cx);
        self.electron_offer = false;
        let before_servers = self.servers.len();
        self.merge_servers(imported.servers, cx);
        if self.servers.len() > before_servers {
            what.push(tr("electron_import_servers").replace("{n}", &(self.servers.len() - before_servers).to_string()));
        }
        if let Some((address, token)) = imported.server {
            let same = self.active_token == token
                && self.api.as_ref().is_some_and(|api| api.identity().trim_end_matches('/') == address.trim_end_matches('/'));
            if !same {
                what.push(tr("electron_import_server").replace("{address}", address.trim_start_matches("http://").trim_start_matches("https://")));
                self.address.update(cx, |input, cx| input.set_value(address, window, cx));
                self.token.update(cx, |input, cx| input.set_value(token, window, cx));
                self.connect(window, cx);
                if !self.connection_dialog { self.forget_question(); window.close_all_dialogs(cx); }
            }
        }
        let note = if what.is_empty() { tr("electron_import_same") } else { tr("electron_import_done").replace("{what}", &what.join(", ")) };
        window.push_notification(Notification::success(note), cx);
        cx.notify();
    }

    /// Recoloca os controles deslizantes no valor salvo: depois do reset ou quando o modo escuro/claro muda
    /// (a força da tinta é de cada modo).
    pub(super) fn sync_sliders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = appearance::get();
        let shown = self.backdrop.as_ref().is_some_and(|(_, image)| crate::effects::shows(image, current.background_effect, !theme::is_dark()));
        if current.background == Background::Image && (!shown || self.backdrop_pending) { self.refresh_backdrop(window, cx); }
        for (knob, state) in self.settings_ui.sliders.clone() {
            state.update(cx, |slider, cx| slider.set_value(knob.read(&current) as f32, window, cx));
        }
        self.sync_type_picks(window, cx);
        self.sync_tab_width(window, cx);
        // Os seletores de cor livre mostram a do modo na tela.
        let colors = *current.colors(theme::is_dark());
        for (state, saved) in [(self.settings_ui.accent_picker.clone(), colors.accent), (self.settings_ui.tint_picker.clone(), colors.tint)] {
            state.update(cx, |picker, cx| match saved {
                Swatch::Custom(Hex(hex)) => picker.set_value(rgb(hex), window, cx),
                Swatch::Preset(_) => picker.clear_value(window, cx),
            });
        }
    }

    fn sync_tab_width(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let width = appearance::get().tab_custom_width.to_string();
        self.settings_ui.tab_width_input.update(cx, |input, cx| if input.value() != width.as_str() { input.set_value(width, window, cx); });
    }

    /// Listas de fonte e tamanho no valor gravado, com o rótulo no idioma da tela ("12,5 px" / "12.5 px").
    fn sync_type_picks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (area, font, size) in self.settings_ui.type_picks.clone() {
            let (items, at) = area.font_items(&self.settings_ui.fonts, window, cx);
            font.update(cx, |select, cx| { select.set_items(items, window, cx); select.set_selected_index(Some(at), window, cx); });
            let (items, at) = area.size_items(self.settings_ui.custom_open.contains(&area));
            size.update(cx, |select, cx| { select.set_items(items, window, cx); select.set_selected_index(Some(at), window, cx); });
        }
        for (area, input) in self.settings_ui.custom_sizes.clone() {
            let text = px_number(area.px(area.size(&appearance::get())));
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
    }

    fn set_theme(&mut self, mode: ThemeMode, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = appearance::get();
        next.theme = mode;
        self.apply_appearance(next, true, cx);
        self.refresh_desktop_palette(cx);
        self.sync_sliders(window, cx);
    }

    /// Clique no fim do trilho: o controle do kit arredonda pela posição e para um passo antes do extremo.
    fn slider_edge(&self, knob: Knob, max: bool, enabled: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let (min, top) = knob.range();
        div().id(SharedString::from(format!("slider-edge-{knob:?}-{max}"))).w(px(10.)).h(px(20.)).flex_shrink_0()
            .when(enabled, |el| el.cursor_pointer().on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                let value = if max { top } else { min };
                let mut next = appearance::get();
                knob.write(&mut next, value as u16);
                this.apply_appearance(next, true, cx);
                this.sync_sliders(window, cx);
            })))
    }

    pub(super) fn settings_server_label(&self, cx: &App) -> String { self.server_scope_context(cx).label }

    /// Resumo do servidor conectado e das máquinas elegíveis para troca nas páginas de servidor.
    fn server_scope_context(&self, cx: &App) -> ServerScopeContext {
        // Deriva o servidor ativo da API conectada para não divergir do campo de conexão editado/cancelado ou desconectado.
        let raw_current = self.api.as_ref().map(|api| api.identity()).unwrap_or_default();
        let current = canonical_server_key(&raw_current);
        let eligible: Vec<ServerEntry> = self.servers.iter().filter(|s| !s.invite && !s.disabled).cloned().collect();
        let active = resolve_active_server(&self.servers, &current);
        let active_id = active.map(|s| s.id.clone());
        let label = if current.is_empty() {
            String::new()
        } else {
            active.map(server_entry_label).unwrap_or_else(|| {
                let host = servers::default_label(&raw_current);
                if host.is_empty() { self.server_label(cx) } else { host }
            })
        };
        let dot = active.map(|s| theme::server_color(&s.id));
        ServerScopeContext { active_id, eligible, label, dot }
    }

    /// Selo de escopo no canto direito do cabeçalho (para páginas do app, da frota ou de servidor único).
    fn render_page_scope_badge(&self, page: Page, scope: &ServerScopeContext) -> Option<AnyElement> {
        match page.scope() {
            PageScope::App => Some(scope_chip_app().into_any_element()),
            PageScope::Fleet => Some(scope_chip_fleet().into_any_element()),
            PageScope::Server => {
                // Com mais de um servidor, a faixa de abas abaixo do título já identifica e alterna a máquina ativa.
                if scope.has_switch_target() || scope.label.is_empty() {
                    return None;
                }
                Some(scope_chip_server(&scope.label, scope.dot).into_any_element())
            }
        }
    }

    /// Faixa arredondada de troca de servidor (`.srv-switcher` do mock) com abas lado a lado para todas as máquinas elegíveis.
    fn render_page_server_bar(&self, scope: &ServerScopeContext, weak: WeakEntity<Self>, cx: &App) -> Option<AnyElement> {
        if !scope.has_switch_target() {
            return None;
        }
        let prefix = div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(theme::muted())
            .child(tr("settings_desktop_scope_in"));
        let active_bg = if theme::is_floating() { theme::accent().alpha(0.24) } else { theme::selected_row() };
        let current_in_eligible = scope.active_id.as_deref().is_some_and(|id| scope.eligible.iter().any(|s| s.id == id));
        let mut tray = div().id("settings-server-tabs").role(Role::TabList).aria_label(tr("settings_switch_server"))
            .flex().flex_wrap().items_center().gap(px(3.)).p(px(3.)).rounded(px(8.))
            .border_1().border_color(theme::border()).bg(theme::inset());
        // Se estiver conectado a um convite fora da lista própria, mostra o destino atual antes das abas elegíveis.
        if !current_in_eligible && !scope.label.is_empty() {
            tray = tray.child(div().h(px(27.)).px(px(11.)).rounded(px(6.))
                .border_1().border_color(theme::border_strong()).bg(active_bg)
                .flex().items_center().gap(px(6.))
                .when_some(scope.dot, |el, color| el.child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(color)))
                .child(div().max_w(px(180.)).truncate().text_size(px(12.2)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(scope.label.clone())));
        }
        tray = tray.children(scope.eligible.iter().cloned().map(|entry| {
            let on = scope.active_id.as_deref() == Some(entry.id.as_str());
            let id = entry.id.clone();
            let label = server_entry_label(&entry);
            let weak = weak.clone();
            Button::new(SharedString::from(format!("settings-server-tab-{id}")))
                .role(Role::Tab).aria_selected(on)
                .custom(ButtonCustomVariant::new(cx)
                    .color(if on { active_bg } else { transparent_black() })
                    .foreground(if on { theme::text() } else { theme::muted() })
                    .hover(theme::hover()).active(theme::hover()))
                .h(px(27.)).px(px(11.)).rounded(px(6.))
                .border_1().border_color(if on { theme::border_strong() } else { transparent_black() })
                .when(on, |el| el.bg(active_bg))
                .child(div().flex().items_center().gap(px(6.))
                    .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(theme::server_color(&id)))
                    .child(div().max_w(px(180.)).truncate().text_size(px(12.2))
                        .when(on, |el| el.font_weight(FontWeight::SEMIBOLD))
                        .child(label)))
                .on_click(move |_, window, cx| {
                    if !on {
                        let _ = weak.update(cx, |this, cx| this.activate_server(entry.clone(), window, cx));
                    }
                })
        }));
        let strip = div().w_full().flex().flex_wrap().items_center().gap(px(10.))
            .pl(px(12.)).pr(px(10.)).py(px(6.)).rounded(px(11.))
            .border_1().border_color(theme::border()).bg(theme::settings_section_head_bg())
            .child(prefix).child(tray);
        Some(strip.into_any_element())
    }

    /// Faixa ou pílula de servidor usada abaixo do topo de páginas sem `PageHeader` (`Integrações`).
    pub(super) fn render_bare_server_scope(&self, weak: WeakEntity<Self>, cx: &App) -> Option<AnyElement> {
        let scope = self.server_scope_context(cx);
        self.render_page_server_bar(&scope, weak, cx)
            .or_else(|| self.render_page_scope_badge(Page::Integrations, &scope).map(|badge| div().flex().child(badge).into_any_element()))
    }

    pub(super) fn render_settings(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // `fade-quick` do kit: a tela ao abrir e o corpo a cada página.
        let shown = motion::enter("settings-screen", motion::FADE_QUICK, window, cx);
        let body_in = motion::enter(SharedString::from(format!("settings-page-{}", page.key())), motion::FADE_QUICK, window, cx);
        let floating = theme::is_floating();
        // Na caixa solta o destaque suave some sobre o vidro; o item da página aberta leva mais cor.
        let selected = if floating { theme::accent().alpha(0.26) } else { theme::selected_row() };
        let new_count = self.guide.new_count();
        let status_dot = self.status_nav_dot();
        let waiting = self.machines_waiting();
        let searching = !self.settings_ui.search.read(cx).value().trim().is_empty();
        let guides = self.guide_visible(Page::Updates);
        let server_scope = self.server_scope_context(cx);
        let nav_scroll = self.settings_ui.navigation.scroll.clone();
        let nav_reveal = self.settings_ui.navigation.reveal.clone();
        let nav_item = |page_item: Page, current: Page, cx: &mut Context<Self>| {
            let on = page_item == current;
            let reveal_here_item = page_item != Page::About && nav_reveal.get() == Some(page_item);
            Button::new(SharedString::from(format!("settings-nav-{}", page_item.key())))
                .role(Role::Tab).aria_selected(on).accessibility_id(format!("settings-tab-{}", page_item.key()))
                .custom(ButtonCustomVariant::new(cx).color(if on { selected } else { transparent_black() })
                    .foreground(if on { theme::text() } else { theme::muted() }).hover(theme::hover()).active(theme::hover()))
                .w_full().h_auto().min_h(px(31.)).pl(px(if page_item == Page::About { 10. } else { navigation::ITEM_INSET })).pr(px(9.)).rounded(px(7.))
                .when(on, |el| el.bg(selected))
                .child(navigation::page_label(page_item, on)
                    // Não vistas desde a última visita; some com a página aberta, que as marca vistas.
                    .when(page_item == Page::Updates && !on && new_count > 0, |el| el.child(div().ml_auto()
                        .child(super::vault::chip(if new_count == 1 { tr("updates_new_one") } else { tr("updates_new_count").replace("{n}", &new_count.to_string()) },
                            theme::on_accent(), theme::accent()).rounded_full())))
                    .when(page_item == Page::WhatsApp && !on && super::whatsapp::show_new_badge(), |el| el.child(div().ml_auto()
                        .child(super::vault::chip(tr("settings_nav_new"), theme::on_accent(), theme::accent()).rounded_full())))
                    .when_some(waiting.clone().filter(|_| page_item == Page::Servers), |el, text| el.child(div().ml_auto()
                        .child(super::vault::chip(text, theme::warning_text(), theme::warning().opacity(0.16)).rounded_full())))
                    // Só o estado do servidor selecionado; de pé, sem ponto.
                    .when_some(status_dot.clone().filter(|_| page_item == Page::Status), |el, (color, _)| el.child(div().ml_auto()
                        .size(px(7.)).flex_shrink_0().rounded_full().bg(color))))
                .when_some(status_dot.clone().filter(|_| page_item == Page::Status), |el, (_, text)| el.tooltip(text))
                .on_click(cx.listener(move |this, _, window, cx| this.open_settings(page_item, window, cx)))
                .map(|button| div().relative().flex_shrink_0().when_some(navigation::nav_anchor(page_item), |el, id| popup::anchor(el, id))
                    .child(button)
                    .when(reveal_here_item, |el| el.child(navigation::reveal_nav_item(nav_scroll.clone(), nav_reveal.clone(), page_item))))
        };
        let menu = if searching {
            self.render_found(&server_scope, cx).into_any_element()
        } else {
            let viewport_height = f32::from(window.viewport_size().height);
            let shown = self.settings_shown(Some(page));
            let blocks = self.settings_ui.navigation.blocks(page, shown, viewport_height);
            let mut list = div().id("settings-nav").h_full().overflow_y_scroll()
                .track_scroll(&nav_scroll).flex().flex_col().pr(px(2.)).gap(px(2.));
            for block in &blocks {
                if block.key == "settings_group_machines" {
                    list = list.child(div().h(px(1.)).mx(px(6.)).my(px(7.)).flex_shrink_0().bg(theme::border()));
                }
                let dot = match block.key {
                    "settings_group_system" if !block.open => status_dot.as_ref().map(|(color, _)| *color)
                        .or_else(|| (guides && new_count > 0).then(theme::accent)),
                    "settings_group_machines" if !block.open && waiting.is_some() => Some(theme::warning()),
                    "settings_group_integrations" if !block.open && super::whatsapp::show_new_badge() => Some(theme::accent()),
                    _ => None,
                };
                list = list.child(navigation::group_container(block, dot, server_scope.dot, &server_scope.label, |item, cx| nav_item(item, page, cx), window, cx));
            }
            // Sobre fica fora da rolagem, mas pertence ao mesmo conjunto de abas.
            div().id("settings-tabs").role(Role::TabList).aria_label(tr("settings")).flex().flex_col().flex_1().min_h_0()
                .child(div().relative().flex_1().min_h_0().child(list)
                    .child(div().absolute().inset_0().child(Scrollbar::vertical(&nav_scroll).mode(ScrollbarMode::Scrolling))))
                .child(div().flex_shrink_0().border_t_1().border_color(theme::border()).py(px(4.))
                    .child(nav_item(Page::About, page, cx)))
                .into_any_element()
        };
        let nav = div().w(px(NAV_WIDTH)).flex_shrink_0().h_full().flex().flex_col().px(px(10.)).bg(theme::settings_nav())
            .map(|el| if floating { el.rounded(px(theme::panel_radius())).border_1().border_color(theme::border()).shadow(theme::panel_shadow()) }
                else { el.border_r_1().border_color(theme::border()) })
            .child(div().h(px(42.)).flex_shrink_0().px(px(6.)).flex().items_center().text_sm().font_weight(FontWeight::SEMIBOLD).child(tr("settings")))
            // Setas escolhem o resultado antes do campo andar o cursor; Esc limpa ou fecha.
            .child(div().flex_shrink_0().mb(px(10.))
                .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.move_pick(-1, cx)))
                .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.move_pick(1, cx)))
                .capture_action(cx.listener(|this, _: &Escape, window, cx| this.search_escape(window, cx)))
                .child(Input::new(&self.settings_ui.search).h(px(32.)).aria_label(tr("settings_search"))
                    .prefix(chrome::small_icon(IconName::Search, 14., theme::faint()))
                    .suffix(chrome::kbd("Ctrl F"))))
            .child(menu)
            .child(div().h(px(48.)).flex_shrink_0().mx(px(-10.)).px(px(10.)).border_t_1().border_color(theme::border()).flex().items_center()
                .child(Button::new("settings-back").ghost().w_full().h(px(32.))
                    .child(div().w_full().flex().items_center().gap_2()
                        .child(chrome::small_icon(IconName::ArrowLeft, 16., theme::muted()))
                        .child(div().flex_1().text_sm().text_color(theme::muted()).child(tr("settings_back")))
                        .child(chrome::kbd("Esc")))
                    .on_click(cx.listener(|this, _, window, cx| this.close_settings(window, cx)))));
        // Com espaço para a coluna da prévia ao lado do conteúdo; a caixa ao vivo nunca tem.
        let wide = page == Page::Appearance && !self.settings_ui.live && window.viewport_size().width >= px(1400.);
        // Contas cabe em colunas (uma por janela de cota) quando sobra largura ao lado da navegação.
        let accounts_wide = page == Page::Accounts && window.viewport_size().width >= px(1320.);
        // O artigo do Manual é texto corrido: fica na largura de leitura, com o "Nesta página" ao lado quando cabe.
        let article = (page == Page::Manual && self.guide.article_open.is_some())
            .then(|| if self.article_wide(window) { 960. } else { READING_WIDTH });
        if matches!(page, Page::ApiKeys | Page::Memory | Page::Jev | Page::Voice) {
            self.ensure_api_keys_loaded(window, cx);
        }
        let view = match page {
            Page::Updates => self.render_updates(window, cx),
            Page::Manual => self.render_manual(window, cx),
            Page::Appearance => {
                let available = panel_width(f32::from(window.viewport_size().width)) - if floating { 2. } else { 0. };
                self.render_appearance(wide, appearance_width(available, wide), cx)
            }
            Page::General => self.render_general(cx),
            Page::Sessions => self.render_sessions_settings(window, cx),
            Page::Assistant => self.render_assistant_page(window, cx),
            Page::Beta => self.render_beta(window, cx),
            Page::Diary => self.render_diary(cx),
            Page::About => self.render_about(cx),
            Page::Status => self.render_status(window, cx),
            Page::Accounts => self.render_accounts(accounts_wide, window, cx),
            Page::LimitSwitch => self.render_limit_switch(cx),
            Page::ApiKeys => self.render_api_keys(window, cx),
            Page::Vault => self.render_vault(window, cx),
            Page::Integrations => self.render_integrations(window, cx),
            Page::OutsideApps => self.render_outside_apps(window, cx),
            Page::WhatsApp => self.render_whatsapp(window, cx),
            Page::Plugins => self.render_plugins(window, cx),
            Page::Scheduled => self.render_scheduled(window, cx),
            Page::Memory => self.render_memory_page(window, cx),
            Page::Bench => self.render_bench_page(window, cx),
            Page::ResourceCatalog => self.render_resource_catalog(window, cx),
            Page::Orchestration => self.render_orchestration(cx),
            Page::Shortcuts => self.render_shortcuts_page(cx),
            Page::ProjectFolders => self.render_project_folders(cx),
            Page::Worktrees => self.render_worktree_settings(window, cx),
            Page::Placement => self.render_placement(window, cx),
            Page::Harnesses => self.render_harness(cx),
            Page::Voice | Page::Jev | Page::Notifications | Page::Attachments | Page::Advanced => self.render_server_page(page, f32::from(window.viewport_size().width), cx),
            Page::Servers => self.render_machines(window.viewport_size().width, cx),
            Page::HeavyCommands => self.render_heavy_commands(window, cx),
            Page::Guests => self.render_guests_page(cx),
            Page::Connect => self.render_connect(window, cx),
            Page::Webhooks => self.render_webhooks(window, cx),
            Page::Company => self.render_company(window, cx),
            Page::Windows => self.render_computer(cx),
            Page::Devices => self.render_devices(window),
        };
        let roomy = match page { Page::Accounts => accounts_wide, Page::Harnesses => self.harness.detail_open(), _ => false };
        let width = page.width(roomy);
        let column = move || match (article, width) {
            (Some(width), _) => reading_column(div(), width),
            (None, PageWidth::Wide) if wide => wide_column(div()).pr(px(PREVIEW_GAP / 2.)),
            (None, PageWidth::Wide) => wide_column(div()),
            (None, PageWidth::Full) => full_column(div()),
            (None, PageWidth::Comfortable) => page_column(div()),
        };
        let open_top = matches!(width, PageWidth::Full);
        let SettingsPage { header, body, footer, sidebar, aside, over } = view;
        // Comandos pesados mostra todas as máquinas juntas: não há servidor a escolher nela.
        let one_server = page != Page::HeavyCommands;
        let scope_badge = self.render_page_scope_badge(page, &server_scope).filter(|_| one_server);
        let server_bar = (one_server && page.scope() == PageScope::Server).then(|| self.render_page_server_bar(&server_scope, cx.entity().downgrade(), cx)).flatten();
        // O cabeçalho tem teto relativo ao painel e rola sozinho: numa janela baixa o corpo nunca fica sem altura.
        // Páginas sem `PageHeader` (`Assistente`, `Memória`, `Integrações`) posicionam o selo/faixa dentro do próprio topo.
        let header = header.map(|header| {
            let header = header.seal(page.seal(HEADER_SEAL))
                .when_some(scope_badge, |header, badge| header.scope_badge(badge))
                .when_some(server_bar, |header, bar| header.scope_bar(bar));
            div().id("settings-header").flex_shrink_0().max_h(relative(0.45)).overflow_y_scroll().border_b_1().border_color(theme::border()).bg(theme::settings_header_bg())
                .when(wide, |el| el.pr(px(PREVIEW_RAIL)))
                .child(motion::fade_quick(column().pt(px(20.)).pb(px(14.)), body_in).child(header))
        });
        let scroll = div().id("settings-content").role(Role::TabPanel).aria_label(page.title())
            .accessibility_id(format!("settings-page-{}", page.key())).flex_1().min_w_0().min_h_0().overflow_y_scroll().track_scroll(&self.settings_ui.scroll)
            .child(motion::fade_quick(column().map(|el| if open_top { el.pt(px(28.)).pb(px(80.)) } else { el.pt(px(20.)).pb(px(36.)) }), body_in).child(body));
        // A prévia fica fora da rolagem, ao lado dentro do mesmo painel: continua à vista enquanto a página desce.
        let middle = div().relative().flex_1().min_h_0().flex().children(sidebar).child(scroll).children(aside)
            .when(wide, |el| el.max_w(px(WIDE_WIDTH + PREVIEW_RAIL))
                .child(div().id("appearance-aside").w(px(PREVIEW_RAIL)).flex_shrink_0().h_full().overflow_y_scroll()
                    .pl(px(PREVIEW_GAP / 2.)).pr(px(20.)).pt(px(20.)).pb(px(36.)).child(self.render_appearance_aside(window, cx))))
            .children(over);
        // Teto do rodapé, como o do cabeçalho: falhas acumuladas (uma por máquina) não tiram a altura do corpo.
        let footer = footer.map(|footer| div().id("settings-footer").flex_shrink_0().max_h(relative(0.3)).overflow_y_scroll().border_t_1().border_color(theme::border())
            .bg(theme::settings_header_bg()).child(column().py(px(12.)).child(footer)));
        // Com o material Vidro, os dois painéis desfocam o que está atrás, como a barra da conversa.
        let radius = px(if floating { theme::panel_radius() } else { 0. });
        // O conteúdo é o painel irmão da navegação: a mesma superfície, e na caixa solta o mesmo canto, borda e sombra.
        let panel = div().flex_1().min_w_0().h_full().flex().flex_col().bg(theme::settings_panel())
            .when(floating, |el| el.rounded(px(theme::panel_radius())).border_1().border_color(theme::border()).shadow(theme::panel_shadow()).overflow_hidden())
            .children(header).child(middle).children(footer);
        div().id("settings-dialog").role(Role::Dialog).aria_label(tr("settings")).size_full().flex().opacity(shown).when(floating, |el| el.p(px(FLOATING_GAP)).gap(px(FLOATING_GAP))).child(chrome::glass_panel(nav, radius)).child(chrome::glass_panel(panel, radius)).into_any_element()
    }

    /// Resultados da busca no lugar da navegação: "Página › Linha" com ícone e rótulo curto de escopo.
    fn render_found(&self, scope: &ServerScopeContext, cx: &mut Context<Self>) -> Stateful<Div> {
        let ui = &self.settings_ui;
        let list = div().id("settings-found").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(2.));
        if ui.found.is_empty() {
            return list.child(div().px(px(10.)).py(px(8.)).text_size(px(13.)).text_color(theme::muted()).child(tr("settings_search_none")));
        }
        list.children(ui.found.iter().enumerate().map(|(n, found)| {
            let on = n == ui.pick;
            let icon_color = if on { found.page.area().list_color() } else { theme::faint() };
            let scope_tag = match found.page.scope() {
                PageScope::App => Some(div().flex_shrink_0().px(px(6.)).py(px(1.)).rounded_full()
                    .bg(theme::inset()).border_1().border_color(theme::border())
                    .text_size(px(10.5)).text_color(theme::faint()).child(tr("settings_desktop_scope_app_short"))),
                PageScope::Fleet => Some(div().flex_shrink_0().px(px(6.)).py(px(1.)).rounded_full()
                    .bg(theme::inset()).border_1().border_color(theme::border())
                    .text_size(px(10.5)).text_color(theme::faint()).child(tr("settings_desktop_scope_fleet_short"))),
                PageScope::Server if !scope.label.is_empty() && found.page != Page::HeavyCommands => Some(div().flex_shrink_0().max_w(px(86.)).flex().items_center().gap(px(4.))
                    .px(px(6.)).py(px(1.)).rounded_full().bg(theme::inset()).border_1().border_color(theme::border())
                    .when_some(scope.dot, |el, color| el.child(div().size(px(5.)).flex_shrink_0().rounded_full().bg(color)))
                    .child(div().min_w_0().truncate().text_size(px(10.5)).text_color(theme::muted()).child(scope.label.clone()))),
                PageScope::Server => None,
            };
            Button::new(SharedString::from(format!("settings-found-{n}")))
                .custom(ButtonCustomVariant::new(cx).color(if on { theme::accent_dim() } else { transparent_black() })
                    .foreground(if on { theme::text() } else { theme::muted() }).hover(theme::hover()).active(theme::hover()))
                .w_full().h_auto().min_h(px(32.)).px(px(8.)).py(px(6.)).rounded(px(7.))
                .child(div().w_full().flex().items_center().gap(px(8.))
                    .child(found.page.icon().render(14., icon_color))
                    .child(div().flex_1().min_w_0().text_size(px(12.5)).whitespace_normal().child(found.label()))
                    .children(scope_tag))
                .on_click(cx.listener(move |this, _, window, cx| this.search_go(Some(n), window, cx)))
        }))
    }

    pub(super) fn search_hit(&self, key: &str) -> bool { self.settings_ui.hit == Some(key) }

    /// As páginas que dependem do servidor ativo; `open`, a aberta agora, fica na barra mesmo sem a bancada (aberta por link).
    fn settings_shown(&self, open: Option<Page>) -> navigation::Shown {
        navigation::Shown { guides: self.guide_visible(Page::Updates), bench: open == Some(Page::Bench) || self.settings_ui.bench.available(&self.active_key()) }
    }

    /// Atalho de seção de outras páginas: rola até a linha marcada com `key`.
    pub(super) fn jump_to(&mut self, key: &'static str) {
        self.settings_ui.hit = None;
        self.settings_ui.jump = Some(key);
        self.settings_ui.reveal.set(true);
    }

    /// Destaque da linha levada pela busca, e a rolagem até ela quando o desenho já sabe onde ela está.
    pub(super) fn mark(&self, el: Div, key: &str) -> Div {
        let hit = self.settings_ui.hit == Some(key);
        // O atalho de seção só vale sem busca: os dois disputariam o mesmo pedido de rolagem.
        let jump = self.settings_ui.hit.is_none() && self.settings_ui.jump == Some(key);
        if !hit && !jump { return el; }
        let target = (self.settings == Some(Page::Appearance)).then(|| self.settings_ui.appearance_section.target.clone());
        el.relative().when(hit, |el| el.bg(theme::accent_dim())).child(reveal_marked(self.settings_ui.scroll.clone(), self.settings_ui.reveal.clone(), target))
    }

    pub(super) fn clear_settings_hit(&mut self) { self.settings_ui.hit = None; }

    /// O destaque da busca para o que mora no cabeçalho fixo: não há o que rolar até ela; o corpo volta ao topo, onde a página
    /// começa logo abaixo dela.
    pub(super) fn mark_fixed(&self, el: Div, key: &str) -> Div {
        let hit = self.settings_ui.hit == Some(key);
        let jump = self.settings_ui.hit.is_none() && self.settings_ui.jump == Some(key);
        if !hit && !jump { return el; }
        if self.settings_ui.reveal.replace(false) { self.settings_ui.scroll.set_offset(point(px(0.), px(0.))); }
        el.when(hit, |el| el.bg(theme::accent_dim()))
    }

    /// A Aparência numa caixa de 360px sobre a conversa, arrastável pelo cabeçalho; a posição fica gravada.
    pub(super) fn render_live(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let [right, bottom] = self.live_corner(window);
        // O `dialog-in` do kit: aparece subindo 2 px até o canto gravado.
        let shown = motion::enter("live-box-in", motion::DIALOG_IN, window, cx);
        // Para abaixo da barra do topo (abas ou cabeçalho), que continua alcançável com a caixa aberta.
        let height = (f32::from(window.viewport_size().height) - bottom - 56.).max(LIVE_VISIBLE[1]);
        let header = div().id("live-header").h(px(40.)).flex_shrink_0().pl(px(14.)).pr(px(6.)).flex().items_center().gap_1()
            .border_b_1().border_color(theme::border()).cursor_move()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, event: &MouseDownEvent, window, cx| {
                this.settings_ui.drag = Some((event.position, this.live_corner(window)));
                cx.stop_propagation();
                cx.notify();
            }))
            .child(div().flex_1().text_sm().font_weight(FontWeight::SEMIBOLD).child(tr("settings_page_appearance")))
            .child(chrome::icon_button("live-page", IconName::Maximize, tr("settings_live_back"), cx)
                .on_click(cx.listener(|this, _, window, cx| this.set_appearance_live(false, window, cx))))
            .child(chrome::icon_button("live-close", IconName::Close, tr("close"), cx)
                .on_click(cx.listener(|this, _, window, cx| this.close_settings(window, cx))));
        let body = self.render_appearance(false, LIVE_WIDTH - 24., cx).into_body();
        div().id("live-box").absolute().right(px(right)).bottom(px(bottom - 2. * (1. - shown))).opacity(shown).w(px(LIVE_WIDTH)).max_h(px(height))
            // Opaca mesmo na caixa solta: a conversa atrás não pode atravessar as linhas.
            .flex().flex_col().rounded(px(14.)).border_1().border_color(theme::border_strong()).bg(theme::raised())
            .shadow(theme::popover_shadow()).overflow_hidden().occlude()
            // O ponteiro fica sobre a própria caixa, que tapa a raiz: o arrasto e o fim dele moram aqui também.
            .when(self.live_dragging(), |el| el.on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                this.drag_live(event.position, event.pressed_button == Some(MouseButton::Left), window, cx);
            })))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, event: &MouseUpEvent, window, cx| this.drag_live(event.position, false, window, cx)))
            .child(header)
            .child(div().flex_shrink_0().px(px(12.)).pt(px(10.)).child(self.section_tabs(cx)))
            .child(div().id("live-scroll").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.settings_ui.scroll)
                .px(px(12.)).pb(px(14.)).child(body))
            .into_any_element()
    }

    /// Linha de configuração: ícone numa caixa, título e descrição, controle à direita. `title` é a chave de
    /// tradução, a mesma que a busca usa para destacar a linha.
    pub(super) fn row(&self, icon: IconName, title: &'static str, description: Option<String>, enabled: bool, control: AnyElement) -> Div {
        self.row_with(icon, title, description.map_or_else(div, |d| div().child(d)), enabled, control)
    }

    /// A linha sem o ícone, para dentro de uma seção com `section_head`.
    pub(super) fn row_plain(&self, title: &'static str, description: Option<String>, enabled: bool, control: AnyElement) -> Div {
        self.mark(setting_row_plain(self.settings_ui.live, tr(title), description.map_or_else(div, |d| div().child(d)), enabled, control), title)
    }

    /// Linha cuja descrição carrega um controle (o "Copiar do claro" do Destaque).
    pub(super) fn row_with(&self, icon: IconName, title: &'static str, description: Div, enabled: bool, control: AnyElement) -> Div {
        self.mark(setting_row(self.settings_ui.live, icon, tr(title), description, enabled, control), title)
    }
}

/// Contexto de servidor calculado uma vez por quadro para os selos e a barra de troca das Configurações.
struct ServerScopeContext {
    active_id: Option<String>,
    eligible: Vec<ServerEntry>,
    label: String,
    dot: Option<Hsla>,
}

impl ServerScopeContext {
    fn has_switch_target(&self) -> bool {
        self.eligible.iter().any(|s| self.active_id.as_deref() != Some(s.id.as_str()))
    }
}

/// Resolve uma única entrada ativa: o endereço principal sempre vence sobre aliases LAN/Connect para evitar seleção duplicada.
fn resolve_active_server<'a>(servers: &'a [ServerEntry], current: &str) -> Option<&'a ServerEntry> {
    if current.is_empty() { return None; }
    servers.iter().find(|s| canonical_server_key(&s.address) == current).or_else(|| {
        servers.iter().find(|s| {
            s.lan.as_ref().is_some_and(|lan| canonical_server_key(&lan.url) == current)
                || s.connect.as_ref().is_some_and(|conn| canonical_server_key(&conn.url) == current)
        })
    })
}

/// Pílulas de escopo suaves usadas no cabeçalho das páginas (app, frota e servidor único).
fn scope_chip_app() -> Div {
    div().flex_shrink_0().flex().items_center().gap(px(6.)).px(px(12.)).py(px(5.)).rounded_full()
        .border_1().border_color(theme::border()).bg(theme::inset())
        .text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(theme::text())
        .child(chrome::small_icon(IconName::Monitor, 13., theme::muted()))
        .child(tr("settings_desktop_scope_app"))
}

pub(in crate::app) fn scope_chip_fleet() -> Div {
    div().flex_shrink_0().flex().items_center().gap(px(6.)).px(px(12.)).py(px(5.)).rounded_full()
        .border_1().border_color(theme::accent().alpha(0.30)).bg(theme::accent_dim())
        .text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(theme::accent_text())
        .child(chrome::small_icon(IconName::Globe, 13., theme::accent_text()))
        .child(tr("settings_desktop_scope_fleet"))
}

fn scope_chip_server(label: &str, dot: Option<Hsla>) -> Div {
    let accent = dot.unwrap_or_else(theme::success);
    div().flex_shrink_0().flex().items_center().gap(px(6.)).px(px(12.)).py(px(5.)).rounded_full()
        .border_1().border_color(accent.alpha(0.28)).bg(accent.alpha(0.12))
        .text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(theme::text())
        .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(accent))
        .child(format!("{} {label}", tr("settings_desktop_scope_in")))
}

/// Canonicaliza URLs como `Api::identity()` (remove `:443`/`:80` e barra final) para comparar com endereços salvos.
fn canonical_server_key(address: &str) -> String {
    let trimmed = address.trim();
    if trimmed.is_empty() { return String::new(); }
    url::Url::parse(trimmed)
        .map(|u| servers::norm(u.as_str()))
        .unwrap_or_else(|_| servers::norm(trimmed))
}

fn server_entry_label(entry: &ServerEntry) -> String {
    if entry.label.trim().is_empty() { servers::default_label(&entry.address) } else { entry.label.clone() }
}

const REVEAL_MARGIN: f32 = 96.;

/// Rola a página até o elemento (`relative`) que leva este filho, uma vez por pedido em `reveal`.
pub(super) fn reveal_here(scroll: ScrollHandle, reveal: Rc<Cell<bool>>) -> impl IntoElement {
    reveal_marked(scroll, reveal, None)
}

fn reveal_marked(scroll: ScrollHandle, reveal: Rc<Cell<bool>>, target: Option<Rc<Cell<Option<Pixels>>>>) -> impl IntoElement {
    canvas(move |bounds, window, _| {
        if !reveal.get() { return; }
        let area = scroll.bounds();
        // O contêiner ainda não foi medido neste desenho: tenta de novo no próximo.
        if area.size.height <= px(0.) { window.refresh(); return; }
        let (offset, max) = (scroll.offset(), scroll.max_offset());
        if let Some(target) = &target { target.set(Some(bounds.top())); }
        let y = (offset.y - (bounds.top() - area.top()) + px(REVEAL_MARGIN)).clamp(-max.y, px(0.));
        scroll.set_offset(point(offset.x, y));
        reveal.set(false);
        window.refresh();
    }, |_, _, _, _| {}).absolute().inset_0()
}

/// A vista da linha de configuração, sem o destaque da busca. O título aceita um elemento: a linha de novidade leva
/// a bolinha e o selo nele.
pub(crate) fn setting_row(live: bool, icon: IconName, title: impl IntoElement, description: Div, enabled: bool, control: AnyElement) -> Div {
    row_frame(live, Some(icon), title, description, enabled, control)
}

/// A linha sem a caixinha do ícone: dentro de uma seção cujo cabeçalho já mostra o ícone, ele se repetiria em cada linha.
pub(crate) fn setting_row_plain(live: bool, title: impl IntoElement, description: Div, enabled: bool, control: AnyElement) -> Div {
    row_frame(live, None, title, description, enabled, control)
}

fn row_frame(live: bool, icon: Option<IconName>, title: impl IntoElement, description: Div, enabled: bool, control: AnyElement) -> Div {
    // Na caixa ao vivo (360px) o controle desce para baixo do título, senão espreme o texto.
    let head = div().flex_1().min_w_0().flex().items_center().gap(px(if live { 10. } else { 14. }))
        .children(icon.map(|icon| div().size(px(if live { 28. } else { 36. })).flex_shrink_0().rounded(px(if live { 8. } else { 10. })).border_1()
            .border_color(theme::border()).bg(theme::inset()).flex().items_center().justify_center().child(chrome::small_icon(icon, 16., theme::muted()))))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
            .child(div().font_weight(FontWeight::MEDIUM).text_color(if enabled { theme::text() } else { theme::muted() }).child(title))
            .child(description.max_w(px(READING_WIDTH)).text_size(px(13.)).text_color(theme::muted())));
    // Divisória em cima de toda linha; a da primeira sobe 1px e some sob a borda da caixa. O realce de passagem liga o
    // rótulo, à esquerda, ao controle lá na direita.
    div().mt(px(-1.)).border_t_1().border_color(theme::border()).flex().hover(|el| el.bg(theme::hover()))
        .map(|el| if live { el.flex_col().gap(px(10.)).px_3().py(px(12.)) } else { el.items_center().gap(px(14.)).px_4().py(px(14.)) })
        .child(head)
        // Desligado, quem esmaece é o próprio controle; esmaecer a linha também somava as duas e sumia o texto.
        // `flex` no invólucro: embaixo do título o controle fica do tamanho dele, sem esticar a borda.
        .child(div().flex_shrink_0().when(live, |el| el.flex().when(icon.is_some(), |el| el.pl(px(38.)))).child(control))
}

/// Texto corrido das Configurações tem teto de largura; caixas e controles não.
pub(crate) const READING_WIDTH: f32 = 720.;
/// Teto da coluna das páginas: o rótulo e o controle da mesma linha ficam ao alcance do olho.
pub(crate) const COMFORT_WIDTH: f32 = 960.;
/// Teto das páginas em grade de cartões (máquinas, cotas, Status).
pub(crate) const WIDE_WIDTH: f32 = 1240.;
const COLUMN_INSET: f32 = 28.;
const PREVIEW_GAP: f32 = 24.;
const PREVIEW_RAIL: f32 = 368. + PREVIEW_GAP / 2. + 20.;

/// O corpo e a faixa de atalhos terminam juntos, mesmo quando a prévia fica ao lado.
fn appearance_width(panel: f32, wide: bool) -> f32 {
    let (rail, right) = if wide { (PREVIEW_RAIL, PREVIEW_GAP / 2.) } else { (0., COLUMN_INSET) };
    (panel - rail).min(WIDE_WIDTH) - COLUMN_INSET - right
}

/// Coluna padrão das páginas de Configurações, encostada à esquerda do painel; página nova não define largura própria.
pub(crate) fn page_column(el: Div) -> Div {
    el.w_full().max_w(px(COMFORT_WIDTH)).px(px(COLUMN_INSET))
}

/// Largura da navegação das Configurações.
const NAV_WIDTH: f32 = 284.;
/// Ícone dos subitens dentro das gavetas: menor e mais calmo que o selo dos grupos.
const LIST_GLYPH: f32 = 15.;
/// O selo ao lado do título do cabeçalho fixo.
const HEADER_SEAL: f32 = 44.;
/// O selo do topo grande (Memória e Integrações), no lugar da antiga marca.
pub(super) const HERO_SEAL: f32 = 60.;
/// Na caixa solta: a margem das pontas e o vão entre os dois painéis.
const FLOATING_GAP: f32 = 10.;

/// O painel da página: a janela menos a navegação e, na caixa solta, as duas pontas e o vão entre os painéis.
fn panel_width(window: f32) -> f32 {
    window - NAV_WIDTH - if theme::is_floating() { 3. * FLOATING_GAP } else { 0. }
}

/// Largura útil da coluna de `page_column` para a janela dada.
pub(super) fn page_column_width(window: f32) -> f32 { panel_width(window).min(COMFORT_WIDTH) - 2. * COLUMN_INSET }

/// Largura útil da coluna larga para a janela dada: menos a navegação, as margens da caixa solta (as duas pontas e o vão
/// entre os painéis) e o recuo da coluna. Quem decide colunas pela largura conta com isto, senão a janela grande abre
/// colunas que a coluna larga não comporta.
pub(crate) fn wide_column_width(window: f32) -> f32 {
    panel_width(window).min(WIDE_WIDTH) - 2. * COLUMN_INSET
}

/// A coluna das páginas em grade de cartões.
pub(crate) fn wide_column(el: Div) -> Div {
    el.w_full().max_w(px(WIDE_WIDTH)).px(px(COLUMN_INSET))
}

/// Recuo da página em largura toda (Assistente e Memória, o desenho aprovado delas).
const FULL_INSET: f32 = 40.;

/// A página em largura toda: o painel inteiro, menos o recuo das laterais.
fn full_column(el: Div) -> Div {
    el.w_full().px(px(FULL_INSET))
}

/// Largura útil da coluna em largura toda para a janela dada, a mesma conta de `full_column`.
pub(crate) fn full_column_width(window: f32) -> f32 { panel_width(window) - 2. * FULL_INSET }

/// A coluna do artigo do Manual: texto do começo ao fim, na largura de leitura.
fn reading_column(el: Div, width: f32) -> Div {
    el.w_full().max_w(px(width + 2. * COLUMN_INSET)).px(px(COLUMN_INSET))
}

pub(crate) fn settings_box() -> Div {
    div().flex().flex_col().rounded(px(12.)).border_1().border_color(theme::settings_card_border()).bg(theme::settings_card()).overflow_hidden()
}

/// Cabeçalho de seção das Configurações: ícone no quadradinho de destaque, título e a linha que explica. É ele que faz as
/// páginas parecerem da mesma família; seção nova usa este, não um desenho próprio. Com recuo, mora no topo de uma caixa
/// e ganha o tom que o separa das linhas.
pub(super) fn section_head(icon: IconName, title: impl IntoElement, subtitle: Option<String>, extra: Option<AnyElement>, inset: Pixels) -> Div {
    section_heading(icon, title, subtitle, extra, inset, READING_WIDTH)
}

fn section_heading(icon: IconName, title: impl IntoElement, subtitle: Option<String>, extra: Option<AnyElement>, inset: Pixels, width: f32) -> Div {
    div().flex().items_center().gap(px(12.)).px(inset).py(px(14.))
        .when(inset > px(0.), |el| el.bg(theme::settings_section_head_bg()))
        .child(div().size(px(32.)).flex_shrink_0().rounded(px(9.)).bg(theme::accent_dim()).flex().items_center().justify_center()
            .child(chrome::small_icon(icon, 17., theme::accent_text())))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title))
            .when_some(subtitle, |el, s| el.child(div().max_w(px(width)).text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(s))))
        .children(extra)
}

/// Uma página das Configurações em três faixas: o cabeçalho fixo, o corpo que rola e, com rascunho, o rodapé fixo do
/// Salvar. `render_settings` monta as três no painel; a página só diz o que vai em cada uma.
pub(crate) struct SettingsPage {
    /// Sem cabeçalho fixo, a página abre com o topo dela no corpo (o Assistente).
    header: Option<PageHeader>,
    body: AnyElement,
    footer: Option<AnyElement>,
    sidebar: Option<AnyElement>,
    aside: Option<AnyElement>,
    over: Option<AnyElement>,
}

impl SettingsPage {
    pub(crate) fn new(header: PageHeader, body: impl IntoElement) -> Self {
        Self { header: Some(header), body: body.into_any_element(), footer: None, sidebar: None, aside: None, over: None }
    }

    /// Só o corpo, sem a faixa fixa do título: a página desenha o topo dela, centralizado.
    pub(crate) fn bare(body: impl IntoElement) -> Self {
        Self { header: None, body: body.into_any_element(), footer: None, sidebar: None, aside: None, over: None }
    }

    /// A lista de máquinas do Status rola independente do corpo.
    pub(super) fn sidebar(mut self, rail: AnyElement) -> Self { self.sidebar = Some(rail); self }

    /// O painel à direita do corpo, fora da rolagem dele (o detalhe de um caso da Bancada).
    pub(super) fn aside(mut self, panel: AnyElement) -> Self { self.aside = Some(panel); self }

    /// O que cobre o corpo inteiro da página, fora da rolagem dele (a conversa de um agente da Bancada).
    pub(super) fn over(mut self, panel: AnyElement) -> Self { self.over = Some(panel); self }

    /// O rodapé fixo, fora da rolagem; o conteúdo dele costuma ser um `settings_footer`.
    pub(crate) fn footer(mut self, footer: impl IntoElement) -> Self { self.footer = Some(footer.into_any_element()); self }

    /// Só o corpo: a caixa ao vivo da Aparência desenha cabeçalho próprio.
    pub(crate) fn into_body(self) -> AnyElement { self.body }
}

impl FluentBuilder for SettingsPage {}

/// O cabeçalho fixo de uma página: título, explicação, ações à direita e a faixa de filtros embaixo. Fica fora da
/// rolagem; toda página monta o seu por aqui.
#[derive(IntoElement)]
pub(crate) struct PageHeader {
    back: Option<AnyElement>,
    seal: Option<AnyElement>,
    title: AnyElement,
    badges: Vec<AnyElement>,
    lead: Option<AnyElement>,
    scope_badge: Option<AnyElement>,
    actions: Vec<AnyElement>,
    scope_bar: Option<AnyElement>,
    toolbar: Option<AnyElement>,
    notes: Vec<AnyElement>,
}

impl PageHeader {
    pub(crate) fn new(title: impl IntoElement) -> Self {
        Self { back: None, seal: None, title: title.into_any_element(), badges: Vec::new(), lead: None, scope_badge: None, actions: Vec::new(), scope_bar: None, toolbar: None, notes: Vec::new() }
    }

    /// O selo da página, à esquerda do título; quem põe é o `render_settings`, que sabe a página aberta.
    fn seal(mut self, seal: impl IntoElement) -> Self { self.seal = Some(seal.into_any_element()); self }

    /// A linha que explica a página, na largura de leitura.
    pub(crate) fn lead(mut self, lead: impl IntoElement) -> Self { self.lead = Some(lead.into_any_element()); self }

    /// O voltar de uma página de detalhe, acima do título.
    pub(crate) fn back(mut self, back: impl IntoElement) -> Self { self.back = Some(back.into_any_element()); self }

    /// Selo ao lado do título (tipo da novidade, estado ao vivo, contagem).
    pub(crate) fn badge(mut self, badge: impl IntoElement) -> Self { self.badges.push(badge.into_any_element()); self }

    /// Pílula de escopo alinhada à direita do cabeçalho (`Neste computador`, `Em todas as máquinas`, `Em <servidor>`).
    fn scope_badge(mut self, badge: impl IntoElement) -> Self { self.scope_badge = Some(badge.into_any_element()); self }

    /// Ação da página, à direita do título; várias ficam lado a lado, na ordem em que chegam.
    pub(crate) fn action(mut self, action: impl IntoElement) -> Self { self.actions.push(action.into_any_element()); self }

    /// Faixa de troca de servidor colocada pelo `render_settings` nas páginas ligadas a uma máquina.
    fn scope_bar(mut self, bar: impl IntoElement) -> Self { self.scope_bar = Some(bar.into_any_element()); self }

    /// A faixa de filtros, abas e busca embaixo do título; costuma ser um `settings_toolbar`.
    pub(crate) fn toolbar(mut self, toolbar: impl IntoElement) -> Self { self.toolbar = Some(toolbar.into_any_element()); self }

    /// Aviso que vale para a página toda (rascunho trocado, servidor fora do ar), embaixo da faixa.
    pub(crate) fn note(mut self, note: impl IntoElement) -> Self { self.notes.push(note.into_any_element()); self }
}

impl RenderOnce for PageHeader {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let Self { back, seal, title, badges, lead, scope_badge, actions, scope_bar, toolbar, notes } = self;
        // Quando há ações à direita, a pílula de escopo fica na linha do título para não empurrar os botões para baixo.
        let (inline_scope, right_scope) = if actions.is_empty() { (None, scope_badge) } else { (scope_badge, None) };
        let heading = div().flex().flex_wrap().items_center().gap_x(px(10.)).gap_y(px(4.))
            .child(div().min_w_0().text_xl().font_weight(FontWeight::SEMIBOLD).child(title))
            .children(badges)
            .children(inline_scope);
        let words = div().flex_1().min_w_0().flex().flex_col().child(heading)
            .children(lead.map(|lead| div().mt(px(4.)).max_w(px(READING_WIDTH)).text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(lead)));
        // Com pouca largura as ações descem para baixo do título em vez de espremer a explicação.
        let text = div().flex_1().min_w(px(240.)).flex().items_center().gap(px(14.)).children(seal).child(words);
        let has_right = right_scope.is_some() || !actions.is_empty();
        div().flex().flex_col()
            .children(back.map(|back| div().flex().ml(px(-8.)).mb(px(6.)).child(back)))
            .child(div().flex().flex_wrap().items_center().justify_between().gap(px(16.)).child(text)
                .when(has_right, |el| el.child(div().max_w_full().flex().flex_wrap().items_center().gap(px(8.)).children(right_scope).children(actions))))
            .children(scope_bar.map(|bar| div().mt(px(14.)).child(bar)))
            .children(toolbar.map(|bar| div().mt(px(13.)).child(bar)))
            // Os avisos têm teto e rolagem própria: muitos, ou numa janela baixa, não podem tirar a altura do corpo.
            .when(!notes.is_empty(), |el| el.child(div().id("settings-header-notes").mt(px(10.)).max_h(px(160.)).overflow_y_scroll()
                .flex().flex_col().gap(px(10.)).children(notes.into_iter().map(|note| div().flex_shrink_0().child(note)))))
    }
}

/// Faixa do cabeçalho: filtros (segmentos, abas) à esquerda; busca, ordem e selos à direita.
pub(crate) fn settings_toolbar(left: impl IntoElement, right: impl IntoElement) -> Div {
    div().flex().flex_wrap().items_center().gap(px(10.)).child(left)
        .child(div().ml_auto().flex().flex_wrap().items_center().gap(px(8.)).child(right))
}

/// O conteúdo do rodapé fixo: aviso à esquerda, Descartar e Salvar à direita.
pub(crate) fn settings_footer() -> Div {
    div().w_full().flex().items_center().justify_end().gap(px(12.))
}

/// Aviso no meio da página: erro, alerta ou nota, com a cor do estado em véu. Nunca texto vermelho solto sobre o fundo,
/// que some sobre uma imagem.
pub(crate) fn settings_alert_banner(kind: theme::Alert, text: impl IntoElement) -> Div {
    let (fill, line, ink) = theme::alert_surface(kind);
    let icon = match kind { theme::Alert::Danger => IconName::CircleAlert, theme::Alert::Warning => IconName::TriangleAlert, theme::Alert::Info => IconName::Info };
    div().flex().items_start().gap(px(8.)).px(px(12.)).py(px(9.)).rounded(px(8.)).border_1().border_color(line).bg(fill)
        .text_size(px(12.5)).text_color(ink)
        .child(div().pt(px(1.)).flex_shrink_0().child(chrome::small_icon(icon, 14., ink)))
        .child(div().flex_1().min_w_0().whitespace_normal().child(text))
}

/// Cabeçalho de uma tabela dentro de `settings_box`. Cada coluna é `(rótulo, largura)`: `None` estica, `Some` é fixa
/// e alinhada à direita, para números.
pub(crate) fn settings_table_head(columns: &[(String, Option<f32>)]) -> Div {
    table_line(columns.iter().map(|(_, width)| *width), columns.iter().map(|(label, _)| label.clone().into_any_element()))
        .py(px(10.)).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::faint())
        .bg(theme::inset()).border_b_1().border_color(theme::border())
}

/// Linha da tabela, com as larguras do cabeçalho.
pub(crate) fn settings_table_row(widths: &[Option<f32>], cells: impl IntoIterator<Item = AnyElement>) -> Div {
    table_line(widths.iter().copied(), cells).mt(px(-1.)).border_t_1().border_color(theme::border()).py(px(12.)).hover(|el| el.bg(theme::hover()))
}

pub(super) fn table_line(widths: impl Iterator<Item = Option<f32>>, cells: impl IntoIterator<Item = AnyElement>) -> Div {
    div().flex().items_center().gap(px(14.)).px(px(18.))
        .children(widths.zip(cells).map(|(width, cell)| match width {
            None => div().flex_1().min_w_0().child(cell),
            Some(width) => div().w(px(width)).flex_shrink_0().flex().justify_end().child(cell),
        }))
}

/// Número de tabela, em fonte de largura fixa para as colunas alinharem.
pub(crate) fn table_number(text: impl Into<SharedString>) -> Div {
    div().font_family(theme::MONO).text_size(px(12.5)).text_color(theme::text()).child(text.into())
}

/// Botão que abre e fecha um trecho (seção da Voz, "por quê?"): o `AccordionTrigger` do kit anuncia aberto/fechado, que o
/// `Button` não expõe, e o foco próprio — guardado pelo kit entre desenhos, como o do `Button` — o põe no Tab com Enter e Espaço.
#[derive(IntoElement)]
pub(super) struct Disclosure {
    id: SharedString,
    open: bool,
    label: String,
    /// O "por quê?" (20px, texto miúdo); sem isso, o tamanho do disparador de seção.
    small: bool,
    flush: bool,
    name: Option<String>,
    on_change: Option<Rc<dyn Fn(bool, &mut App)>>,
}

impl Disclosure {
    pub(super) fn new(id: impl Into<SharedString>, open: bool, label: String, small: bool) -> Self {
        Self { id: id.into(), open, label, small, flush: false, name: None, on_change: None }
    }

    /// A seta na borda da coluna e na cor do texto: a continuação da lista de cima.
    pub(super) fn flush(mut self) -> Self { self.flush = true; self }

    /// Nome acessível quando o rótulo sozinho é ambíguo ("Por que: Automações").
    pub(super) fn name(mut self, name: String) -> Self { self.name = Some(name); self }

    /// Recebe o estado pedido: o contrário do atual.
    pub(super) fn on_change(mut self, handler: impl Fn(bool, &mut App) + 'static) -> Self { self.on_change = Some(Rc::new(handler)); self }
}

impl RenderOnce for Disclosure {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { id, open, label, small, flush, name, on_change } = self;
        let focus = window.use_keyed_state(SharedString::from(format!("{id}-focus")), cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone();
        AccordionTrigger::new(id).open(open).track_focus(&focus)
            .when_some(name, |el, name| el.aria_label(name))
            .flex().items_center().rounded(px(6.)).border_1().border_color(transparent_black()).text_color(theme::text()).cursor_pointer()
            .map(|el| if small { el.gap(px(4.)).h(px(20.)).px(px(4.)).text_size(px(12.)) }
                else { el.gap(px(6.)).h(px(28.)).px(px(8.)).text_sm().font_weight(FontWeight::MEDIUM) })
            .when(flush, |el| el.gap(px(8.)).ml(px(-9.)))
            .hover(|el| el.bg(theme::hover())).focus_visible(|el| el.border_color(theme::accent_focus()))
            .child(chrome::small_icon(if open { IconName::ChevronUp } else { IconName::ChevronDown }, if small { 12. } else { 14. },
                if small || flush { theme::text() } else { theme::muted() }))
            .child(label)
            .when_some(on_change, |el, handler| el.on_change(move |open, _, _, cx| handler(open, cx)))
    }
}

/// Faixa de abas em pílula fora da rolagem: as seções da Aparência e as categorias do Manual.
fn tab_strip(id: &'static str) -> Stateful<Div> {
    div().id(id).max_w_full().flex().gap(px(4.)).p(px(3.)).rounded(px(theme::tab_radius(10., 34.))).border_1()
        .border_color(theme::border()).bg(theme::inset()).overflow_x_scroll()
}

fn strip_tab(id: impl Into<ElementId>, label: String, on: bool, cx: &App) -> Button {
    Button::new(id)
        .custom(ButtonCustomVariant::new(cx).color(if on { theme::accent_dim() } else { transparent_black() })
            .foreground(if on { theme::accent_text() } else { theme::muted() }).hover(theme::hover()).active(theme::hover()))
        .small().h(px(28.)).px(px(11.)).rounded(px(theme::tab_radius(7., 28.))).flex_shrink_0().label(label)
        .when(on, |el| el.bg(theme::accent_dim()))
}

/// Controle segmentado: uma silhueta só, segmento escolhido com fundo de destaque suave.
fn segmented(id: &'static str, labels: &[String], selected: usize, enabled: bool,
    pick: impl Fn(&mut Hangar, usize, &mut Window, &mut Context<Hangar>) + Clone + 'static, cx: &mut Context<Hangar>) -> AnyElement {
    segments(id, labels, selected, if enabled { labels.len() } else { 0 }, false, tr("settings_next_version"), pick, cx)
}

/// `locked`: todos desligados por um instante (operação em andamento), mas a escolha atual continua marcada.
/// `off_note`: a dica das opções além de `available`, dizendo por que estão desligadas.
pub(super) fn segments(id: &'static str, labels: &[String], selected: usize, available: usize, locked: bool, off_note: String,
    pick: impl Fn(&mut Hangar, usize, &mut Window, &mut Context<Hangar>) + Clone + 'static, cx: &mut Context<Hangar>) -> AnyElement {
    segments_with_hints(id, labels, &[], selected, available, locked, off_note, pick, cx)
}

/// `hints`: a explicação de cada opção, no tooltip e como nome acessível dela (o `aria` do `SegmentedPicker` do web).
#[allow(clippy::too_many_arguments)]
pub(super) fn segments_with_hints(id: &'static str, labels: &[String], hints: &[String], selected: usize, available: usize, locked: bool,
    off_note: String, pick: impl Fn(&mut Hangar, usize, &mut Window, &mut Context<Hangar>) + Clone + 'static, cx: &mut Context<Hangar>)
    -> AnyElement {
    let enabled: Vec<bool> = (0..labels.len()).map(|n| n < available).collect();
    segments_where(id, labels, hints, selected, &enabled, locked, off_note, pick, cx)
}

/// `enabled`: quais opções valem, uma a uma, quando a desligada não é a do fim (o Jev entre Direto e Na conversa).
#[allow(clippy::too_many_arguments)]
pub(super) fn segments_where<T: 'static>(id: &'static str, labels: &[String], hints: &[String], selected: usize, enabled: &[bool], locked: bool,
    off_note: String, pick: impl Fn(&mut T, usize, &mut Window, &mut Context<T>) + Clone + 'static, cx: &mut Context<T>)
    -> AnyElement {
    let count = labels.len();
    let any = enabled.iter().any(|on| *on);
    segments_row(false).when(locked, |el| el.opacity(0.6))
        .children(labels.iter().enumerate().map(|(n, label)| {
            // Opção que ainda não chegou não mostra escolha nenhuma: o padrão do web pareceria o estado do app.
            let on = n == selected && (any || locked);
            let enabled = !locked && enabled.get(n).copied().unwrap_or(false);
            let pick = pick.clone();
            segment_button(id, n, count, label, on, enabled, false, cx)
                .when(!enabled && any && !locked, |el| el.tooltip(off_note.clone()))
                .when_some(hints.get(n).filter(|_| enabled), |el, hint| el.tooltip(hint.clone()).accessibility_label(hint.clone()))
                .on_click(cx.listener(move |this, _, window, cx| if enabled && !on { pick(this, n, window, cx) }))
        }))
        .into_any_element()
}

/// O seletor só para mostrar (as novidades): mesmas peças, sem clique.
pub(crate) fn segments_preview(id: &'static str, labels: &[String], selected: usize, cx: &App) -> AnyElement {
    let count = labels.len();
    segments_row(true)
        .children(labels.iter().enumerate().map(|(n, label)| segment_button(id, n, count, label, n == selected, true, true, cx).tab_stop(false)))
        .into_any_element()
}

fn segments_row(fill: bool) -> Div {
    div().flex().rounded(px(6.)).border_1().border_color(theme::border_strong()).overflow_hidden().when(fill, |el| el.w_full())
}

#[allow(clippy::too_many_arguments)]
fn segment_button(id: &str, n: usize, count: usize, label: &str, on: bool, enabled: bool, fill: bool, cx: &App) -> Button {
    Button::new(SharedString::from(format!("{id}-{n}")))
        .custom(ButtonCustomVariant::new(cx).color(if on { theme::accent_dim() } else { transparent_black() })
            .foreground(if on { theme::accent_text() } else { theme::muted() }).hover(theme::hover()).active(theme::hover()))
        // `small` dá ao rótulo o tamanho dos outros controles; o kit ignora `text_size` no rótulo.
        .small().h(px(28.)).px(px(11.)).rounded(px(0.)).when(fill, |el| el.flex_1())
        // Cor e fundo no próprio botão: vencem o estilo de desligado do kit, que apagava o texto a 50%.
        .text_color(if on { theme::accent_text() } else if enabled { theme::muted() } else { theme::faint() })
        .when(on, |el| el.bg(theme::accent_dim()))
        .when(n + 1 < count, |el| el.border_r_1().border_color(theme::border_strong()))
        .disabled(!enabled).label(label.to_owned())
}

#[cfg(test)]
mod tests {
    use super::{fold, matching};

    #[test]
    fn the_bench_is_a_full_width_server_page_found_by_search() {
        use super::{Page, PageWidth, find};
        crate::i18n::english_in_this_thread(false);
        assert!(Page::SERVER.contains(&Page::Bench));
        assert_eq!(Page::sections().filter(|p| p.key() == "bench").count(), 1);
        assert!(matches!(Page::Bench.width(false), PageWidth::Full));
        assert_eq!(Page::Bench.title(), "Bancada de agentes");
        assert!(find("bancada").iter().any(|hit| hit.page == Page::Bench && hit.row.is_none()));
        assert!(find("nova comparação").iter().any(|hit| hit.page == Page::Bench && hit.row == Some("bench_tab_new")));
    }

    /// A busca segue a mesma regra da barra: no servidor que nunca usou a bancada, nem a página nem as abas dela.
    #[test]
    fn search_finds_the_bench_only_where_the_server_uses_it() {
        use super::{Page, find, navigation::Shown};
        crate::i18n::english_in_this_thread(false);
        let hits = |bench: bool| find("bancada").into_iter().chain(find("nova comparação")).filter(|f| Shown { guides: true, bench }.keeps(f.page))
            .filter(|f| f.page == Page::Bench).count();
        assert_eq!(hits(false), 0);
        assert!(hits(true) >= 2);
    }

    #[test]
    fn a_kept_page_survives_leaving_and_goes_with_the_connection() {
        let slot = Some((3u64, "plugins"));
        assert_eq!(super::Hangar::kept_page(&slot, &3), Some("plugins"), "sair e voltar acha a mesma página");
        assert_eq!(super::Hangar::kept_page(&slot, &4), None, "outro servidor começa do zero");
        assert_eq!(super::Hangar::kept_page::<u64, &str>(&None, &3), None);
    }

    #[test]
    fn tutorial_search_keeps_the_old_manual_name() {
        use super::{Page, find};
        for query in [Page::Manual.title(), crate::i18n::tr_shared("manual_title", &[])] {
            assert!(find(&query).iter().any(|hit| hit.page == Page::Manual && hit.row.is_none()));
        }
    }

    #[test]
    fn text_sizes_keep_the_old_labels_before_the_themes() {
        use crate::appearance::{Appearance, Palette, with_test_appearance};
        use super::Area;
        let new = Appearance::default();
        with_test_appearance(Appearance { before_themes: true, ..new }, || {
            assert_eq!(Area::Text.sizes().len(), 12, "9 a 20 px");
            assert_eq!(Area::Text.px(100), 14.);
            assert_eq!(Area::Text.stored(15.), 107);
            assert!(Area::Text.sizes().contains(&107));
            assert_eq!(Area::Text.stored(30.), 150, "personalizado até 21 px");
        });
        for palette in [Palette::Classic, Palette::Neutral] {
            with_test_appearance(Appearance { palette, ..new }, || {
                assert_eq!(Area::Text.sizes().len(), 11, "9 a 19 px");
                assert_eq!(Area::Text.px(100), 13.);
                assert_eq!(Area::Text.stored(16.), 123);
                assert_eq!(super::px_number(Area::Text.px(123)), "16", "a lista mostra o tamanho escolhido");
                assert_eq!(Area::Text.stored(30.), 150, "personalizado até 19,5 px");
            });
        }
    }

    #[test]
    fn search_ignores_accents_and_case_and_reads_descriptions() {
        assert_eq!(fold("Transparência ÇÃO"), "transparencia cao");
        let texts = vec![("Transparência".to_owned(), String::new()), ("Desfoque do fundo".to_owned(), "No Hyprland: decoration:blur".to_owned()),
            ("Aparência".to_owned(), String::new())];
        assert_eq!(matching("transparencia", &texts), vec![0]);
        assert_eq!(matching("APARÊNCIA", &texts), vec![2]);
        assert_eq!(matching("hyprland", &texts), vec![1]);
        assert!(matching("  ", &texts).is_empty());
        assert!(matching("nada disso", &texts).is_empty());
    }

    #[test]
    fn general_search_finds_the_tray_option() {
        let (_, rows) = super::PAGE_ROWS.iter().find(|(page, _)| *page == super::Page::General).expect("Geral na busca");
        assert!(rows.iter().any(|(row, _)| *row == "settings_tray"), "settings_tray fora da busca");
    }

    #[test]
    fn guests_is_its_own_page_found_by_the_search() {
        assert!(super::Page::sections().any(|page| page == super::Page::Guests), "Convidados fora da navegação");
        let (_, rows) = super::PAGE_ROWS.iter().find(|(page, _)| *page == super::Page::Guests).expect("Convidados na busca");
        assert!(rows.iter().any(|(row, _)| *row == "convidados_adicionar"));
    }

    #[test]
    fn heavy_commands_is_found_by_the_search() {
        use super::{Page, find};
        crate::i18n::english_in_this_thread(false);
        assert!(find("comandos pesados").iter().any(|hit| hit.page == Page::HeavyCommands && hit.row.is_none()));
        assert!(find("so para executar").iter().any(|hit| hit.page == Page::HeavyCommands && hit.row == Some("heavy_role_sandbox")));
    }

    #[test]
    fn jev_search_finds_every_jev_field() {
        let (_, rows) = super::PAGE_ROWS.iter().find(|(page, _)| *page == super::Page::Jev).expect("Jev na busca");
        for label in ["server_jev_key", "server_jev_default", "server_jev_endpoint", "server_jev_model", "server_jev_aux_endpoint", "server_jev_aux_key", "server_jev_aux_model", "server_jev_aux_effort", "server_jev_provider"] {
            assert!(rows.iter().any(|(row, _)| *row == label), "{label} fora da busca");
        }
    }

    #[test]
    fn connect_search_finds_each_section_of_the_page() {
        let (_, rows) = super::PAGE_ROWS.iter().find(|(page, _)| *page == super::Page::Connect).expect("Connect na busca");
        for label in ["connect_computers_title", "connect_phones_title", "connect_local_title_plain", "connect_site_title"] {
            assert!(rows.iter().any(|(row, _)| *row == label), "{label} fora da busca");
        }
        let subtitle = rows.iter().find(|(row, _)| *row == "connect_computers_title").and_then(|(_, desc)| *desc).expect("subtítulo na busca");
        assert_eq!(super::row_text(subtitle), crate::i18n::tr_shared("connect_computers_subtitle", &[]), "a busca lê o subtítulo que está na tela");
    }

    #[test]
    fn integrations_is_registered_in_navigation_and_search() {
        assert!(super::Page::sections().any(|page| page == super::Page::Integrations));
        let (_, rows) = super::PAGE_ROWS.iter().find(|(page, _)| *page == super::Page::Integrations).expect("Integrações na busca");
        for label in ["integrations_search_row_catalog", "integrations_search_row_custom", "integrations_search_row_configured"] {
            assert!(rows.iter().any(|(row, _)| *row == label), "{label} fora da busca");
        }
    }

    #[test]
    fn each_outside_app_is_found_by_its_name() {
        for app in crate::api::outside_apps::catalog() {
            assert!(super::find(&app.name()).iter().any(|found| found.page == super::Page::OutsideApps), "{} fora da busca", app.name());
        }
    }

    #[test]
    fn page_scopes_match_device_and_server_tables() {
        use super::{Page, PageScope};
        for page in Page::DEVICE {
            assert_ne!(page.scope(), PageScope::Server, "{page:?} deveria ser do app ou da frota");
        }
        for page in Page::SERVER {
            assert_eq!(page.scope(), PageScope::Server, "{page:?} deveria ser do servidor");
        }
    }

    #[test]
    fn canonical_server_key_matches_default_ports_and_trailing_slashes() {
        use super::{ServerEntry, canonical_server_key, resolve_active_server};
        assert_eq!(canonical_server_key("https://notebook.ts.net:443/"), canonical_server_key("https://notebook.ts.net"));
        assert_eq!(canonical_server_key("http://127.0.0.1:80"), canonical_server_key("http://127.0.0.1/"));
        assert_eq!(canonical_server_key("  "), "");
        let remote = ServerEntry {
            id: "a".into(),
            label: "Casa".into(),
            address: "https://casa.ts.net:8443".into(),
            lan: Some(crate::api::route::Lan { url: "http://192.168.1.10:8765".into(), id: "lan1".into() }),
            connect: Some(crate::api::route::ConnectRoute { url: "https://casa.socket.hangar.dev.br".into(), id: "c1".into(), device_id: "d1".into(), token: "t".into() }),
            ..Default::default()
        };
        let direct = ServerEntry {
            id: "b".into(),
            label: "Escritório".into(),
            address: "http://192.168.1.10:8765".into(),
            ..Default::default()
        };
        let list = [remote, direct];
        // Quando o IP coincide com a LAN de A e o endereço principal de B, o endereço principal (B) vence.
        assert_eq!(resolve_active_server(&list, &canonical_server_key("http://192.168.1.10:8765/")).map(|s| s.id.as_str()), Some("b"));
        // Sem endereço principal correspondente, cai no alias Connect de A.
        assert_eq!(resolve_active_server(&list, &canonical_server_key("https://casa.socket.hangar.dev.br:443")).map(|s| s.id.as_str()), Some("a"));
        assert_eq!(resolve_active_server(&list, &canonical_server_key("https://casa.ts.net:8443/")).map(|s| s.id.as_str()), Some("a"));
    }
}
