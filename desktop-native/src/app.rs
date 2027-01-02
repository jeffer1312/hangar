use std::{collections::{HashMap, HashSet}, path::PathBuf, sync::Arc, time::{Duration, Instant}};
use gpui_kit::{component::{button::*, checkbox::Checkbox, radio::Radio, tab::{Tab, TabBar}, scroll::{Scrollbar, ScrollbarMode}, menu::{ContextMenuExt, DropdownMenu, PopupMenuItem},
    input::{AnyInputState, Escape, IndentInline, Input, InputEvent, InputState, MoveDown, MoveUp, Rope, RopeExt, Textarea, TextareaState}, text::{TextView, TextViewState}, *}, *};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::assets::IconName;
use tokio::{runtime::Runtime, task::JoinHandle};
use crate::{api::{self, Api, Failure, Source, dto::*, sse::Update}, cards, chat::Chat, composer,
    conversation::{self, Item, Tool}, delivery::{DeliveryTracker, SendOutcome, SendTiming, SessionKey}, i18n::{tr, tr_shared}, theme,
    interaction::{self, Action, Ask, InFlight, Pick}, media::{self, MediaCache, MediaState}, appearance, motion, source_map};
use gpui_kit::component::notification::Notification;
use serde_json::{Value, json};

mod activity;
mod agent_group;
mod session_cache;
mod session_tabs;
mod manual_order;
mod machine_order;
pub(crate) mod main_machine;
mod row_pieces;
mod row_motion;
pub(crate) use row_pieces::{flash_look, scheduled_mark};
pub(crate) use grouping::group_edge;
pub(crate) use rail::{RAIL_BUTTON, RAIL_BUTTON_GAP, RAIL_TICK_GAP, RAIL_SLOT, RAIL_TICK, rail_button, rail_tick};
mod tab_preview;
mod backdrop;
mod baton;
mod links;
mod browser;
mod remote_browser;
mod accounts;
pub(crate) use accounts::{now as wall_now, reset_text};
pub(crate) mod chrome;
pub(crate) mod working_orb;
mod computer;
mod whatsapp;
mod controls;
pub(crate) use controls::control_option;
mod plan_review;
mod create;
mod folder_dialog;
mod folder_picker;
pub(crate) use folder_picker::{FolderLine, add_root_trigger, folder_button, folder_content, new_folder_button, new_folder_row, root_tab, roots_track};
mod device;
mod follow;
mod row_patch;
mod send_flight;
mod landing;
mod edits;
mod terminal_look;
mod desktop_look;
mod steps_look;
mod steps_branches;
mod readable;
mod capsule_look;
mod nested_scroll;
mod memory_card;
pub(crate) mod memory_map;
mod own_assistant;
pub(crate) use own_assistant::{mode_option, opening_pill, topbar_button as own_topbar_button};
pub(crate) use settings::page_kit::seg as settings_seg;
mod footer_bar;
mod git;
mod grouping;
mod group_sheet;
mod group_tag;
mod machine_move;
mod hangar_live;
mod harness;
mod keyring;
mod login_expiring;
pub(crate) mod ext_float;
pub(crate) mod outside_apps;
mod plugins;
mod integrations;
mod integration_requests;
mod oauth_callback;
mod vault;
mod api_keys;
mod vault_requests;
mod whatsapp_outbox;
mod rename_suggest;
mod session_description;
mod session_header;
mod owner_ask;
mod tags;
mod task_card;
mod notice_line;
mod hide_children;
mod viewer;
mod gallery;
mod media_panel;
mod window_tray;
mod night;
mod presence;
mod disk;
mod player;
mod music;
pub(crate) use music::{Action as MusicAction, Bar as MusicBar, CardView as MusicCardView, CardWire as MusicCardWire, Choice as MusicChoice,
    card_view as music_card_view, choices_of as music_choices};
mod machines;
pub(crate) use machines::enter_to_focused;
mod status;
pub(crate) mod resource_catalog;
mod orchestration;
mod orq_roles;
mod orq_panel;
mod orq_history;
mod central;
mod home_usage;
mod recent;
mod resume_folder;
mod orq_timeline;
mod panes;
pub(crate) mod page_card;
mod page_fullscreen;
pub(crate) mod presentation;
mod queue;
mod linked_children;
mod linked_subagents;
mod coordination_float;
pub(crate) mod computer_run;
mod compact_limit;
pub(crate) use compact_limit::{MAX as COMPACT_LIMIT_MAX, MIN as COMPACT_LIMIT_MIN, STEP as COMPACT_LIMIT_STEP, change_button as compact_change_button, compacted_line,
    compacted_text, limit_face as compact_limit_face, point as compact_point};
pub(crate) mod popup;
mod rail;
mod rows;
pub(crate) use rows::{counted, steps_progress_ring, task_columns, task_glyph, task_grid, task_state_label, task_title_color};
mod run;
mod share;
mod files;
mod plugin_expanded;
mod settings;
mod mention;
mod model_mention;
pub(crate) use model_mention::{render_group_title as mention_model_title, row_face as mention_model_row, tag as model_tag};
mod server_config;
mod scheduled;
mod project_folders_page;
mod worktree_settings;
mod limit_switch;
mod company;
mod company_inbox;
mod org_photo;
mod webhooks;
pub(crate) use webhooks::{webhook_bridge_card_view, webhook_inspector_row_view};
pub(crate) use integrations::{FoundServer, FoundSource, FoundTransport, FoundValue, form_field, format_command_for_input,
    found_add_button, found_agents, found_filter_face, found_head, found_name_cell, found_note_view, found_row_view,
    found_summary, found_table_view, found_value_row, Brand, CatalogPreset, GMAIL_APP_PRESET, SLACK_APP_PRESET, demo_card_view,
    CopyStatus, IntegrationStatus, RemoteIntegration, RemoteMachine, copy_here_feedback, remote_copy_button, remote_machine_view,
    remote_row_view, remote_section_view, remote_use_switch};
mod chime;
mod pair_access;
mod new_look;
mod placement;
mod heavy_commands;
mod auto_hide;
mod invite;
mod pair_accept;
mod external;
mod servers;
pub(crate) use servers::{ServerEntry, new_id as new_server_id, norm as server_norm};
pub(crate) use invite::computer_name;
// Partes de vista que a miniatura das novidades (`crate::news`) também desenha.
pub(crate) use linked_subagents::{linked_group_frame, linked_row_face};
pub(crate) use machine_move::{MOVE_STAGE_HEIGHT, MoveOrb, MovePlace, MoveSpot, MoveStage, MoveStep, MoveStepKind, move_rider_card, move_size, move_stage, move_step_row};
pub(crate) use rows::{agent_card, agent_clock, lettered_button, lettered_line};
pub(crate) use files::comment_card;
pub(crate) use org_photo::person_photo;
pub(crate) use costs::{limit_news, renewal_button, renewal_strip, week_news, week_overview};
pub(crate) use assistant::{and_list, card_view as assistant_card_view, engine_chip as assistant_engine_chip, engine_row as assistant_engine_row,
    topbar_button as assistant_topbar_button};
pub(crate) use assistant::{BoardWeight, CharacterFace, board_item, mix_colors as mix_board_colors, page_button as board_button, piece_card as board_piece, speech as board_speech};
pub(crate) use quotes::ref_chip;
pub(crate) use steps_look::sample_block as steps_sample_block;
pub(crate) use steps_branches::{SampleAgent, sample as steps_sample_branches};
pub(crate) use desktop_look::{call_button as desktop_call_button, desktop_summary, group_block as desktop_group_block, summary_button as desktop_summary_button};
pub(crate) use session_tabs::{PlateMark, PlateSegment, plate, tab_frame, tab_title, with_context_ring};
pub(crate) use tags::{account_icon, machine_icon};
pub(crate) use login_expiring::{login_expiring_banner, login_expiring_button, login_expiring_line};
pub(crate) use night::{Dial, dial_view, pill_face};
pub(crate) use notice_line::{api_error_box, auto_continue_row, fix_open_button, fix_result_row, ignore_button, ignored_text, notice_action_button, notice_body,
    notice_fixed, notice_fixing, notice_head, notice_head_marked, notice_reinstalled, notice_rule_line, notice_spin, undo_button};
pub(crate) use voice_ui::{OrbPose, OrbState, VoiceDoneItem, call_actions, call_footer, call_header, call_status, done_card as voice_done_card, done_rows as voice_done_rows,
    equalizer as voice_equalizer, mute_button, orb_face, provider_card as voice_provider_card, provider_track as voice_provider_track, speech_pause_button, stop_button};
pub(crate) use rename_suggest::{Strip as RenameStrip, beta_rename_strip, rename_strip};
pub(crate) use session_description::{LINE_HEIGHT as DESCRIPTION_LINE_HEIGHT, description_button, description_edit_line, description_line};
pub(crate) use controls::{SPEED_TIERS, speed_label, speed_texts};
pub(crate) use settings::{appearance_preview, segments_preview, settings_groups_preview, window_layout_thumbnail};
pub(crate) use server_config::{ModelFace as TranscriptionModelFace, ModelTime as TranscriptionModelTime, measure_button as transcription_measure_button,
    model_button as transcription_model_button, model_row as transcription_model_row, models_bar as transcription_models_bar,
    models_controls as transcription_models_controls, models_head as transcription_models_head, models_narrow as transcription_models_narrow, models_table as transcription_models_table};
pub(crate) use settings::{bench_duel_view, bench_pill_view, bench_verdict_card_view};
pub(crate) use whatsapp::{ConnectedFacts as WhatsAppConnected, connected_summary as whatsapp_connected_summary, pair_card as whatsapp_pair_card,
    qr_row as whatsapp_qr_row, risk_box as whatsapp_risk_box, usage_box as whatsapp_usage_box, agent_stat_tiles as whatsapp_agent_stat_tiles,
    agent_status_card as whatsapp_agent_status_card, call_account_button as whatsapp_call_account_button, call_card as whatsapp_call_card,
    call_gemini_note as whatsapp_call_gemini_note, number_picker as whatsapp_number_picker};
pub(crate) use vault_requests::{approve_body, approve_title, request_button, request_card, request_command, request_heading, request_pair};
pub(crate) use whatsapp_outbox::{Draft as WhatsAppDraft, TextBlock as WhatsAppTextBlock, avatar_image as whatsapp_avatar_image,
    countdown_label as whatsapp_countdown_label, draft_card as whatsapp_draft_card, edit_button as whatsapp_edit_button,
    mark_invisibles as whatsapp_mark_invisibles};
pub(crate) use create::{StageSample, base_button, base_row, line_button, menu_row_marked, mode_menu, mode_row, provider_segment, provider_track, quiet_button, worktree_field_label, worktree_warning};
pub(crate) use placement::reason_text as placement_reason_text;
pub(crate) use heavy_commands::{Face as HeavyFace, FaceRun as HeavyFaceRun, HeavyRole, elapsed as heavy_elapsed, headline as heavy_headline, machine_card as heavy_machine_card,
    machine_head as heavy_machine_head};
pub(crate) use reviews::{Comment as ReviewComment, Summary as ReviewSummary, Thread as ReviewThread,
    row_view as review_row_view, thread_actions as review_thread_actions, thread_box as review_thread_box, thread_buttons as review_thread_buttons};
pub(crate) use scheduled::{machine_filter_button as scheduled_machine_filter, machine_label as scheduled_machine_label, row_frame as scheduled_row_frame, row_text as scheduled_row_text};
pub(crate) use central::parts as central_parts;
pub(crate) use status::parts as status_parts;
pub(crate) use company_inbox::company_invites_icon;
pub(crate) use pair_access::{level_chip as pair_level_chip, level_popover as pair_level_popover, request_band as pair_request_band};
pub(crate) use connect::{email_banner as connect_email_banner, email_code_step as connect_email_code_step,
    email_form_step as connect_email_form_step, email_section as connect_email_section, email_section_ready as connect_email_section_ready};
pub(crate) use chrome::labeled_field;
pub(crate) use sign_in::{account_top as sign_in_account_top, enter_button as sign_in_enter_button,
    form_field as sign_in_form_field, form_heading as sign_in_form_heading, machine_subtitle as sign_in_machine_subtitle,
    pick_checkbox as sign_in_pick_checkbox, pick_row as sign_in_pick_row, section_heading as sign_in_section_heading, sign_in_card,
    sign_out_button as sign_in_sign_out_button, submit_button as sign_in_submit_button};
pub(crate) use viewer::{STRIP_THUMB, play_badge, show_in_chat_button, strip_day, strip_frame, strip_row, strip_thumb, strip_window, viewer_counter,
    viewer_stage, viewer_title};
pub(crate) use media_panel::{media_cell, media_cell_side, media_day_title, media_filter_chip, media_filter_row, media_grid_row, media_section_tabs};
pub(crate) use machines::{Consent, ConsentChoice, TELEMETRY_B_SCOPE, consent_row, telemetry_doc_row};
pub(crate) use settings::{memory_dream, news_group_heading, news_kind_icon, news_kind_pill, news_markdown_block, setting_row, setting_row_plain, settings_alert_banner, settings_box};
pub(crate) use plugins::{plugin_meta, plugin_name, plugin_switch, plugin_update_button, reopen_notice as plugins_reopen_notice,
    row_box as plugin_row_box, text_block as plugin_text_block};
pub(crate) use accounts::{AgyTermsAction, AgyTermsStage, agy_terms_buttons, agy_terms_panel, CLIPROXY_INSTALL_ITEMS, CliproxyBrand, CliproxyItem, cliproxy_account_row, cliproxy_default_name, cliproxy_fast_field,
    UsageBarView, UsageQuotaView, UsageRowView, context_gauge, usage_account_row_view, usage_filter_chip, usage_footer_summary, usage_group_header, usage_order_auto_button,
    cliproxy_install_item, cliproxy_name_preview, cliproxy_steps, cliproxy_update_available_banner, cliproxy_update_button,
    cliproxy_update_done_banner, cliproxy_update_running_banner, CliproxyCardView, cliproxy_adopt_button, cliproxy_adopt_done_banner,
    cliproxy_adopt_running_banner, cliproxy_card_note, cliproxy_card_view, cliproxy_connect_button, login_heading, target_row};
/// As peças do seletor de modelos e da troca de agente, para a animação da novidade.
pub(crate) use controls::{picker as model_picker, providers as provider_picker};
pub(crate) use search::{ScopeFound, highlighted as search_highlighted, search_agent_label, search_chat_header, search_chat_sub, search_field, search_filter_chip, search_found_frame,
    search_group_frame, search_group_header, search_group_sub, search_hit_line, search_live_label, search_open_look, search_scope_block,
    search_scope_summary, search_status_line, search_who};
pub(crate) use connect::{COMPUTER_MENU_WIDTH, Bit as ConnectBit, RowLook as ConnectRow, account_row as connect_row, computer_menu_button,
    computer_remove_item, computers_head, this_badge as connect_this_badge, phones_head as connect_phones_head,
    revoke_button as connect_revoke_button, tests_badge as connect_tests_badge, tests_revoke_label as connect_tests_revoke_label,
    device_legend as connect_device_legend, computer_legend as connect_computer_legend};
pub(crate) use sidebar::{Sub as RowSub, close_children_buttons, close_children_footer, close_children_text, group_header_look, menu_item_height,
    menu_item_look, menu_label, menu_list_look, menu_surface_look};
mod shortcuts;
mod shortcut_transfer;
mod keyboard;
mod session_numbers;
mod session_picker;
mod side;
mod ports_panel;
#[cfg(not(target_os = "macos"))]
mod browser_host;
mod browser_use_view;
mod browser_window;
pub(crate) use browser_window::detached_placeholder_view;
mod terminal;
mod sidebar;
mod machines_tray;
mod subagent;
pub(crate) mod dictation;
mod dictation_pieces;
mod connect;
mod devices;
mod guests;
mod sign_in;
mod google_login;
mod account_machines;
pub(crate) mod tree;
mod find;
mod costs;
mod mission;
pub(crate) use mission::ticket_card_view;
pub(crate) use ports_panel::{port_actions, port_buttons, port_row_view};
pub(crate) use browser_use_view::{browser_use_labels, browser_use_moved, browser_use_row, browser_use_take};
pub(crate) use activity::{side_tab_button, side_tab_slot};
pub(crate) use work_review::{choice_button as review_choice_button, decision_card as review_decision_card, decision_frame_width as review_frame_width,
    decision_nav as review_decision_nav, decision_nav_row as review_decision_nav_row, frames_row as review_frames_row, render_band as review_band,
    side_frame as review_side_frame, tab_pill as review_tab_pill};
pub(crate) use work_review::compare::{diff_summary as compare_diff_summary, fit_layout as compare_fit_layout, footer as compare_footer,
    heading as compare_heading, onion_after as compare_onion_after, picture_of as compare_picture,
    side_row as compare_side_row, swipe_after as compare_swipe_after, swipe_line as compare_swipe_line, tag as compare_tag,
    visual_mode_labels as compare_mode_labels};
pub(crate) use visual::{card_frame as visual_card_frame, card_row as visual_card_row, card_title as visual_card_title,
    changed_label as visual_changed_label, short_address as visual_short_address, size_labels as visual_size_labels, thumb_view as visual_thumb};
mod work_review;
mod visual;
mod worktrees;
mod reviews;
mod assistant;
mod artifacts;
mod stats;
mod search;
mod topbar;
pub(crate) mod tutorials;
mod voice_ui;
mod quotes;
mod questions;
pub(crate) use questions::{AskParts, linked_text, arrive as ask_arrive, card_toggle as ask_card_toggle, card_with_toggle as ask_card_with_toggle,
    docked_back_button as question_docked_back, panel as ask_panel, reopen_pill as ask_reopen_pill};
mod mermaid;
pub(crate) mod setup;
/// Variável do ambiente do script com o código de uso único do askpass (`setup::askpass`).
pub(crate) const ASKPASS_CODE_ENV: &str = "HANGAR_ASKPASS_CODE";

actions!(hangar, [FocusComposer, OpenSettings, CopyLastReply, FocusSettingsSearch, FindProjectFile, FindProjectText, NextSession, PreviousSession, MoveSessionUp, MoveSessionDown, ToggleDictation, NewChat, NewChatNoProject, OpenNewSession, CloseSession, RenameSession, OpenCosts, OpenMission, OpenSearch,
    ToggleSidebar, CyclePermission, OpenWorktrees, OpenReviews, CycleToolLook, CycleNavigation]);

const LIVE_THINKING: &str = "__thinking__";
const PREVIEW: &str = "__preview__";
/// Linha da página publicada que o transcript ainda não trouxe (evento `page`), seguida do id da página.
const PENDING_PAGE: &str = "pending-page:";
/// Prefixo de chave de lista de tarefas publicada por um mod via contrato genérico `hangar:tasks:v1:`, seguido do id.
/// Sem `:`, para `ConversationSlot::owns` e `expanded` casarem o prefixo antes de `#`.
const PLUGIN_TASKS: &str = "plg-tasks-";
const WORKING: &str = "__working__";
/// Entrada da linha "trabalhando"; a marca, desenhada fora da conversa, entra no mesmo tempo.
const WORKING_FADE: Duration = motion::WORKING.duration();
/// Quanto a nota do Jev sobre o caminho do envio fica na tela.
const JEV_NOTE_TTL: Duration = Duration::from_secs(6);
// A miniatura citada chegando: abre do centro, borrada, e fica nítida no fim.
const REVEAL: Duration = Duration::from_millis(1400);
/// Mensagem mais velha que isto (segundos) é histórico: a imagem dela aparece sem a revelação.
const LIVE_REVEAL_WINDOW: f64 = 30.;
// Uma passada do brilho sobre a caixa da miniatura que ainda carrega.
const LOADING_SWEEP: Duration = Duration::from_millis(1400);
/// Quanto "Enviando…" espera o turno começar depois da entrega; passou disso, a sessão não vai trabalhar.
const SENT_BRIDGE: Duration = Duration::from_secs(5);
/// Prazo máximo para segurar `queued-…` após `queue_confirmed` esperando o `user_msg` real do transcript.
const QUEUE_CONFIRM_HOLD: Duration = Duration::from_millis(1200);
const COLUMN: f32 = 780.;
/// Abrir a sessão pede só a cauda que enche a tela: o backend lê o transcript de trás para a frente, e a janela
/// inteira (`HISTORY_PAGE`) custa muito mais em transcript grande. Ela vem logo depois, por baixo.
const FIRST_PAGE: usize = 60;
/// Stream que nunca assenta não segura a conversa além disto (reserva para servidor sem `caught_up`).
const HISTORY_HOLD_MAX: Duration = Duration::from_millis(120);
const HISTORY_PAGE: usize = 400;

/// Conexão, máquina e nome da sessão aberta (`session_owner`).
pub(crate) type SessionOwner = (u64, String, String);

/// Largura da tela sem sessão: a do mock vezes o ajuste de Aparência.
fn column_width() -> f32 { COLUMN * crate::appearance::get().column as f32 / 100. }

/// Tela sem sessão: faixas na largura de `column_width`.
fn landing_column(el: impl IntoElement) -> Div {
    div().w_full().flex_shrink_0().px(px(36.)).flex().justify_center().child(div().w_full().max_w(px(column_width())).child(el))
}

thread_local! {
    /// Largura da janela no quadro atual: os degraus da coluna do web são media queries da janela.
    static COLUMN_FRAME: std::cell::Cell<f32> = const { std::cell::Cell::new(1280.) };
    static SMALL_WINDOW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Janela de notebook (1366x768 e menores), pela medida do quadro atual: painel, fila, compositor e cabeçalho apertam as
/// folgas. Pede as duas medidas: estreita e alta, a conversa tem altura de sobra.
fn is_small_window(width: f32, height: f32) -> bool { width <= 1400. && height <= 780. }

pub(super) fn small_window() -> bool { SMALL_WINDOW.get() }

/// Caixa da coluna da conversa, como o `max-width` da `.messages-inner` e do `.composer-card` do web (MessageList.svelte,
/// Chat.svelte, Composer.svelte): teto por degrau da janela, maior com o painel direito aberto, e a escala da Aparência
/// sobre o menor entre o teto e o espaço, sem passar do espaço.
/// O cartão do compositor (borda que acende com o foco, fundo e sombra), o mesmo na conversa e no subagente.
pub(crate) fn composer_card(focused: bool) -> Div {
    div().relative().flex().flex_col().gap(px(10.)).pt(px(12.)).pr(px(12.)).pb(px(10.)).pl(px(16.)).rounded(px(18.)).border_1()
        .border_color(theme::composer_border(focused)).bg(theme::composer_bg()).shadow(theme::card_shadow())
}

/// Botão na cor do Enviar, e a cor do conteúdo dele. Colado: botão claro com a tinta na cor do fundo; caixa solta:
/// destaque, como nos mocks.
fn send_colored(id: &'static str, enabled: bool, cx: &App) -> (Button, Hsla) {
    let (fill, ink) = match enabled {
        false => theme::send_idle(),
        true if theme::is_floating() || theme::in_page() => (theme::accent(), theme::on_accent()),
        true => (theme::text(), theme::background()),
    };
    let button = Button::new(id)
        .custom(ButtonCustomVariant::new(cx).color(fill).foreground(ink).hover(fill.opacity(0.88)).active(fill.opacity(0.8)))
        .bg(fill)
        .text_color(ink)
        .disabled(!enabled);
    (button, ink)
}

/// O Enviar redondo do compositor.
pub(crate) fn send_button(id: &'static str, enabled: bool, label: String, cx: &App) -> Button {
    let (button, ink) = send_colored(id, enabled, cx);
    button.icon(chrome::small_icon(IconName::ArrowUp, 16., ink)).size(px(30.)).rounded_full().tooltip(tr("send_hint")).accessibility_label(label)
}

// Partes do compositor desenhadas por dado simples, sem estado nem clique: o compositor ao vivo põe os dois, e a
// miniatura das novidades (`crate::news`) usa as mesmas sem nenhum.

/// Botões de ícone da esquerda do compositor: comandos, anexar e recentes.
pub(crate) fn composer_icons(cx: &App) -> [Button; 3] {
    [chrome::icon_button("commands", IconName::SquareSlash, tr("commands"), cx),
        chrome::icon_button("attach", IconName::Paperclip, tr("attach"), cx),
        chrome::icon_button("attach-recent", IconName::RotateCcwClock, tr("attach_recent"), cx)]
}

/// Ícone dos menus do "+" e do "⋯".
fn composer_menu_icon(icon: IconName) -> impl Fn() -> AnyElement { move || chrome::small_icon(icon, 15., theme::muted()).into_any_element() }

/// O microfone parado do compositor.
pub(crate) fn composer_mic(label: String, cx: &App) -> Button { chrome::icon_button("dictation-toggle", IconName::Mic, label, cx) }

/// Pílula do modelo com o símbolo do agente antes do nome (como no T3 Code) e o esforço e o Fast ao lado.
pub(crate) fn model_pill(id: impl Into<ElementId>, provider: &str, text: String, effort: Option<String>, fast: Option<String>, cx: &App) -> Button {
    chrome::pill_button(id, cx).gap(px(6.))
        .when(!provider.is_empty(), |el| el.child(chrome::provider_glyph(provider, 14.)))
        .child(div().max_w(px(150.)).truncate().text_xs().font_weight(FontWeight::SEMIBOLD).child(text))
        .when_some(effort, |el, effort| el.child(div().flex_shrink_0().text_xs().text_color(theme::muted()).child(effort)))
        .when_some(fast, |el, fast| el.child(div().id("ctl-fast-active").flex_shrink_0().text_xs().text_color(theme::muted()).child(fast)))
}

/// Pílula de um seletor da sessão sem esforço ao lado, com o símbolo do agente na do modelo (`provider`), como a do
/// Antigravity e a do Haiku.
pub(crate) fn ctl_pill(id: impl Into<ElementId>, text: String, provider: Option<&str>, cx: &App) -> Button {
    chrome::pill_button(id, cx).gap(px(4.))
        .when_some(provider, |el, provider| el.child(chrome::provider_glyph(provider, 14.)))
        .child(div().max_w(px(130.)).truncate().text_xs().font_weight(FontWeight::SEMIBOLD).child(text))
}

/// Pílula com seta de menu (modo de permissão, estilo do ditado); `accent` realça o valor (modo plano).
pub(crate) fn menu_pill(id: impl Into<ElementId>, text: String, accent: bool, cx: &App) -> Button {
    chrome::pill_button(id, cx).pl(px(10.)).gap(px(6.))
        .child(div().max_w(px(160.)).truncate().text_xs().text_color(if accent { theme::accent() } else { theme::muted() })
            .when(accent, |el| el.font_weight(FontWeight::SEMIBOLD)).child(text))
        .child(chrome::small_icon(IconName::ChevronDown, 12., theme::faint()))
}

/// Linha de baixo do cartão: ícones à esquerda; seletores e a ação à direita. Coluna estreita (painel direito aberto):
/// os seletores e o Enviar descem para a linha de baixo, e entre si quebram de novo se ainda não couberem, em vez de
/// passar da borda do cartão por cima do painel.
/// Parar o turno: o quadrado vermelho no botão redondo, o mesmo com o campo vazio e ao lado do Enviar.
fn turn_stop_button(stopping: bool, cx: &App) -> Button {
    let solid_circle = appearance::get().composer_button == appearance::ComposerButton::Circle;
    let (fill, hover, square) = if theme::classic() {
        (theme::danger_text(), theme::danger_text().opacity(0.86), theme::background())
    } else if solid_circle {
        (theme::danger(), theme::danger().opacity(0.86), theme::on_accent())
    } else {
        (theme::elevated(), theme::raised(), theme::danger())
    };
    Button::new("stop").custom(ButtonCustomVariant::new(cx).color(fill).foreground(square).hover(hover).active(hover))
        .bg(fill).child(div().size(px(10.)).rounded(px(2.)).bg(square)).size(px(30.)).rounded_full()
        .tooltip(tr("stop_hint")).accessibility_label(tr("stop")).disabled(stopping)
}

/// Botão "Carregar anteriores" acima da conversa e dos subagentes: segue a superfície do tema em vez do branco do kit.
pub(crate) fn older_button(id: &'static str, disabled: bool) -> Button {
    Button::new(id).ghost().small().text_size(px(12.5)).text_color(theme::body_text())
        .icon(chrome::small_icon(IconName::ArrowUp, 13., theme::body_text())).label(tr("older")).disabled(disabled)
}

/// Tecla mostrada dentro de um botão da conversa nova, na cor do texto dele.
fn beta_button_key(keys: &'static str, ink: Hsla) -> Div {
    div().flex_shrink_0().px(px(5.)).rounded(px(4.)).border_1().border_color(ink.alpha(0.7)).text_color(ink.alpha(0.75))
        .font_family(theme::MONO).text_size(px(11.)).line_height(px(15.)).child(keys)
}

/// Conversa nova: Parar com o nome e a tecla, no tom de perigo, sempre à vista enquanto o turno roda.
fn beta_stop_button(stopping: bool, cx: &App) -> Button {
    let ink = theme::danger_text();
    let fill = theme::danger().alpha(0.12);
    Button::new("stop").custom(ButtonCustomVariant::new(cx).color(fill).foreground(ink).hover(theme::danger().alpha(0.2)).active(theme::danger().alpha(0.2)))
        .bg(fill).h(px(32.)).p_0().rounded(px(8.))
        .child(div().h_full().px(px(10.)).rounded(px(8.)).border_1().border_color(theme::danger().alpha(0.4)).flex().items_center().gap(px(8.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(ink)
            .child(div().size(px(10.)).rounded(px(2.)).bg(ink)).child(tr("beta_stop")).child(beta_button_key("Esc", ink)))
        .tooltip(tr("stop_hint")).accessibility_label(tr("stop")).disabled(stopping)
}

/// Conversa nova: Enviar com ícone, nome e a tecla, em destaque quando há o que mandar.
fn beta_send_button(enabled: bool, label: String, cx: &App) -> Button {
    let (fill, ink) = if enabled { (theme::accent(), theme::on_accent()) } else { theme::send_idle() };
    Button::new("send").custom(ButtonCustomVariant::new(cx).color(fill).foreground(ink).hover(fill.opacity(0.88)).active(fill.opacity(0.8)))
        .bg(fill).text_color(ink).h(px(32.)).p_0().rounded(px(8.)).disabled(!enabled)
        .child(div().h_full().px(px(12.)).rounded(px(8.))
            .when(!enabled && !theme::before_themes(), |el| el.border_1().border_color(theme::control_border().opacity(0.65)))
            .flex().items_center().gap(px(6.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(ink)
            .child(chrome::small_icon(IconName::ArrowUp, 14., ink)).child(label.clone()).child(beta_button_key("↵", ink)))
        .tooltip(tr("send_hint")).accessibility_label(label)
}

/// Seletor da conversa nova: caixa de 30 px com borda (ou fantasma sem borda quando `composer_pills` é `ghost`),
/// rótulo apagado, o valor em negrito e a seta do menu. `provider` vazio deixa a pílula sem o símbolo do agente.
pub(crate) fn beta_pill(id: impl Into<ElementId>, provider: &str, prefix: Option<String>, value: String, rest: Option<String>, cx: &App) -> Button {
    let ghost = appearance::get().composer_pills == appearance::ComposerPills::Ghost;
    Button::new(id).custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted()).hover(theme::hover()).active(theme::hover()))
        .h(px(30.)).p_0().rounded(px(8.))
        .child(div().h_full().px(px(if ghost { 8. } else { 10. })).rounded(px(8.))
            .when(!ghost, |el| el.border_1().border_color(theme::border_strong()))
            .flex().items_center().gap(px(5.)).text_size(px(if provider.is_empty() { 13. } else { 13.5 }))
            .text_color(theme::body_text()).whitespace_nowrap()
            .when(!provider.is_empty(), |el| el.child(chrome::provider_glyph(provider, 14.)))
            .when_some(prefix, |el, prefix| el.child(prefix))
            .child(div().max_w(px(170.)).truncate().font_weight(FontWeight::MEDIUM)
                .text_color(theme::text()).child(value))
            .when_some(rest, |el, rest| el.child(rest))
            .child(chrome::small_icon(IconName::ChevronDown, 14., theme::muted())))
}

/// Conversa nova: o modo de permissão sem destaque nenhum, nem no bypass; o valor no tom dos outros rótulos.
pub(crate) fn beta_mode_pill(id: impl Into<ElementId>, text: String, cx: &App) -> Button {
    let ghost = appearance::get().composer_pills == appearance::ComposerPills::Ghost;
    Button::new(id).custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted()).hover(theme::hover()).active(theme::hover()))
        .h(px(30.)).p_0().rounded(px(8.))
        .child(div().h_full().px(px(if ghost { 8. } else { 10. })).rounded(px(8.))
            .when(!ghost, |el| el.border_1().border_color(theme::border_strong()))
            .flex().items_center().gap(px(5.)).text_size(px(13.)).text_color(theme::body_text()).whitespace_nowrap()
            .child(div().max_w(px(170.)).truncate().child(text)).child(chrome::small_icon(IconName::ChevronDown, 14., theme::muted())))
}

/// "Opus 5.5 1M" em negrito no nome e normal no tamanho do contexto, como a pílula da conversa nova mostra.
pub(crate) fn split_model_label(text: &str) -> (String, Option<String>) {
    match text.rsplit_once(' ') {
        Some((head, tail)) if tail.len() <= 5 && tail.ends_with(['M', 'K', 'k']) && tail[..tail.len() - 1].chars().all(|c| c.is_ascii_digit()) && !tail[..tail.len() - 1].is_empty() =>
            (head.to_owned(), Some(tail.to_owned())),
        _ => (text.to_owned(), None),
    }
}

/// A linha de baixo do compositor (pasta, branch, anéis), que quebra em duas na coluna estreita.
fn composer_footer() -> Div {
    div().pt(px(7.)).px(px(6.)).flex().flex_wrap().items_center().gap(px(6.)).gap_y(px(2.)).text_xs().text_color(theme::faint())
}

pub(crate) fn composer_control_row(left: impl IntoIterator<Item = AnyElement>, right: impl IntoIterator<Item = AnyElement>, action: impl IntoElement) -> Div {
    control_groups(left, right, action, false)
}

fn control_groups(left: impl IntoIterator<Item = AnyElement>, right: impl IntoIterator<Item = AnyElement>, action: impl IntoElement, roomy: bool) -> Div {
    let gap = 6.;
    div().w_full().flex().flex_wrap().items_center().gap(px(gap)).gap_y(px(4.))
        .child(div().max_w_full().min_w_0().flex().flex_wrap().items_center().gap(px(gap)).children(left))
        .child(div().ml_auto().max_w_full().min_w_0().flex().flex_wrap().justify_end().items_center().gap(px(gap)).gap_y(px(4.))
            .children(right)
            .child(div().flex_shrink_0().when(roomy, |el| el.ml(px(6.))).child(action)))
}

/// Texto e compositor com a mesma largura, com ou sem painel: um teto só deixa as bordas dos dois alinhadas.
fn column_box() -> Div {
    let scale = crate::appearance::get().column as f32 / 100.;
    div().w(relative(scale.min(1.))).max_w(px(column_ceiling(COLUMN_FRAME.get()) * scale))
}

/// Recuo do texto dentro da coluna (`padding-inline` da `.messages-inner`); a margem de fora é o `padding` da lista.
fn column_padding() -> f32 { if COLUMN_FRAME.get() >= 1280. { 32. } else { 24. } }

fn column_ceiling(window: f32) -> f32 {
    if window >= 1900. { 1440. } else if window >= 1600. { 1320. } else { 1200. }
}

/// A conversa pode ocupar só uma faixa de uma janela grande.
#[derive(Clone, Copy)]
struct ChatColumn { width: f32, inset: f32, inner: f32 }

impl ChatColumn {
    fn new(window: f32, nav: f32, side: f32, floating: bool, scale: f32) -> Self {
        let gaps = if floating { 20. + if nav > 0. { 10. } else { 0. } + if side > 0. { 10. } else { 0. } } else { 0. };
        let width = (window - nav - side - gaps).max(0.);
        let inset = ((width - 400.) / 15. + 16.).clamp(16., 40.).round();
        let inner = ((width - 2. * inset).max(0.) * scale.min(1.)).min(column_ceiling(window) * scale);
        Self { width, inset, inner }
    }

    /// Três degraus de aperto: some o que é apoio, somem os nomes dos membros do grupo, e os vãos encolhem.
    fn narrow(self) -> bool { self.inner < 720. }
    fn slim(self) -> bool { self.inner < 560. }
    fn tight(self) -> bool { self.inner < 440. }

    /// As duas bordas do grupo, da faixa dos mods e da caixa de mensagem.
    fn band(self, el: impl IntoElement) -> Div {
        div().w_full().min_h_0().px(px(self.inset)).flex().justify_center()
            .child(column_box().flex().flex_col().min_h_0().child(el))
    }
}

/// Põe uma faixa na coluna da conversa: mesma margem e mesma largura das mensagens.
fn in_column(el: impl IntoElement) -> Div { in_column_with(el, false) }

/// O cartão de pedido que espera você (plano, opções, cartões do Assistente): título, conteúdo e as ações embaixo.
pub(crate) fn interaction_card_view(title: String, body: AnyElement, footer: AnyElement) -> AnyElement {
    if theme::before_themes() {
        // Pedido que espera você: mesmo material do compositor (legível sobre papel de parede e vidro), com a
        // moldura na cor escolhida em Aparência (destaque ou âmbar).
        return in_column(div().p(px(14.)).rounded(px(14.)).border_1().border_color(theme::ask_highlight().opacity(0.55))
                .bg(theme::boxed()).shadow(theme::card_shadow()).flex().flex_col().gap(px(10.))
                .child(div().font_weight(FontWeight::MEDIUM).child(title))
                .child(body).child(footer)).py_2()
            .into_any_element();
    }
    // Pedido que espera você: superfície elevada com faixa e borda na cor escolhida em Aparência (destaque ou âmbar).
    let header = div().flex().items_center().gap_2().px(px(14.)).py(px(10.)).bg(theme::ask_card_header_bg())
        .border_b_1().border_color(theme::ask_highlight().opacity(0.28))
        .child(div().w(px(8.)).h(px(8.)).rounded_full().bg(theme::ask_highlight()).flex_shrink_0())
        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme::ask_highlight_text()).child(title));
    in_column(div().rounded(px(14.)).overflow_hidden().border_1().border_color(theme::ask_card_border())
            .bg(theme::ask_card_bg()).shadow(theme::card_shadow()).flex().flex_col()
            .child(div().h(px(3.)).w_full().flex_shrink_0().bg(theme::ask_highlight()))
            .child(header)
            .child(div().p(px(14.)).flex().flex_col().gap(px(10.)).child(body).child(footer))).py_2()
        .into_any_element()
}

/// O material das pílulas sobre a conversa ("Ir para o fim", a pergunta minimizada), sem ícone nem rótulo. O hover usa
/// o mesmo material; o `hover()` do tema é translúcido na caixa solta.
pub(crate) fn floating_pill(id: &'static str, border: Hsla, cx: &App) -> Button {
    // `elevated`, um degrau acima da conversa: com `raised` a pílula sumia no fundo.
    let fill = theme::popup_fill(theme::elevated());
    let hover = fill.blend(theme::text().alpha(0.06));
    Button::new(id).custom(ButtonCustomVariant::new(cx).color(fill).foreground(theme::text()).hover(hover).active(hover))
        .bg(fill).h(px(30.)).pr(px(13.)).rounded(px(15.)).border_1().border_color(border).shadow(theme::popover_shadow()).text_size(px(13.))
}

/// A pílula com vidro desfocado atrás quando a aparência pede vidro; `radius` é o canto dela.
pub(crate) fn floating_material(pill: Button, radius: f32) -> AnyElement {
    if appearance::get().surface_material == appearance::SurfaceMaterial::Glass {
        chrome::Glass::new(pill, px(radius)).into_any_element()
    } else { pill.into_any_element() }
}

/// Entrada dos botões de navegação da conversa, na pílula ou no marcador.
fn jump_fade(el: Div, id: &'static str, cx: &App) -> AnyElement {
    if cx.reduce_motion() { return el.into_any_element(); }
    el.with_animation(id, Animation::new(WORKING_FADE).with_easing(motion::ease_out), |el, t| el.opacity(t)).into_any_element()
}

/// Quais botões de navegação aparecem.
pub(super) struct JumpButtons { own: bool, own_disabled: bool, latest: bool }

/// `in_column` que cede altura quando falta espaço: o conteúdo precisa encolher ou rolar por conta própria.
fn in_column_with(el: impl IntoElement, shrink: bool) -> Div {
    div().w_full().when(shrink, |row| row.flex_shrink(1.).min_h_0()).when(!shrink, |row| row.flex_shrink_0())
        .px(px(16.)).flex().justify_center()
        .child(column_box().px(px(column_padding())).when(shrink, |column| column.flex().flex_col().min_h_0()).child(el))
}

/// Faixa de problema da sessão: a frase do web pelo código, como no web; código sem frase mostra o detalhe cru.
fn problem_banner(state: &SessionState, panel_stalled: bool) -> Option<String> {
    // O painel "Na fila" já mostra a entrega parada, com o Reabrir.
    if panel_stalled && state.problema.as_deref() == Some(STALLED) { return None; }
    let code = state.problema.as_deref().filter(|code| !code.trim().is_empty());
    if code == Some("limit_switch_failed") && let Some(text) = state.problema_detalhe.as_deref().and_then(auto_continue_capped_text) {
        return Some(text);
    }
    match code.and_then(problem_text) {
        Some(text) => Some(match state.problema_detalhe.as_deref().and_then(|d| d.lines().next()).filter(|d| !d.trim().is_empty()) {
            Some(detail) => format!("{text} — {detail}"),
            None => text,
        }),
        None => state.problema_detalhe.clone().or_else(|| code.map(str::to_owned)),
    }
}

/// O problema que só a linha da lista traz: a conversa em tempo real não lê o registro da troca de conversa.
fn list_only_problem(selected: Option<&SessionInfo>) -> Option<String> {
    selected?.problema.as_deref().filter(|code| *code == "transfer_record_unreadable").and_then(problem_text)
}

/// A frase do web para o código de problema, se houver. Os do OpenCode são os mesmos códigos das recusas dele.
fn problem_text(code: &str) -> Option<String> {
    let key = if code.starts_with("opencode_") { code.to_owned() } else { format!("problema_{code}") };
    crate::i18n::tr_web(&key, &HashMap::new())
}

/// Um teto do continuar sozinho barrou (`auto_continue_capped`, ou com `:<teto>`): a frase do teto, nunca o código cru.
/// Teto sem frase própria fica com a geral.
fn auto_continue_capped_text(detail: &str) -> Option<String> {
    let cap = detail.trim().strip_prefix("auto_continue_capped").filter(|cap| cap.is_empty() || cap.starts_with(':'))?;
    problem_text(&format!("auto_continue_capped{}", cap.replace(':', "_"))).or_else(|| problem_text("auto_continue_capped"))
}

/// O `list_error` da lista sobre o erro mostrado: aviso só sem linha nenhuma na tela. Com a lista anterior de pé,
/// uma rodada que falhou é diagnóstico (a próxima costuma voltar) e vai ao log (o `native.log`: lançado pelo
/// `.desktop`, o stderr vai pro nada), sem aviso que aparece e some. Devolve se a tela muda.
fn apply_list_error(rows_on_screen: bool, shown: &mut Option<String>, data: &serde_json::Value, log: impl FnOnce(&str)) -> bool {
    if !rows_on_screen { *shown = Some(tr("list_stale")); return true; }
    log(&format!("lista: rodada sem lista nova ({}); a anterior continua na tela", data.get("code").and_then(|c| c.as_str()).unwrap_or("?")));
    // A lista na tela é boa: o erro anterior do servidor (um "Sem resposta" velho) sai junto.
    shown.take().is_some()
}

/// A prévia da troca de visual também precisa da tipografia nova enquanto a antiga está ativa.
fn current_metrics(user: bool) -> (f32, f32) {
    // Tema e pessoa guardam porcentagem desta base: mudá-la aumenta ou diminui a letra de quem só atualizou.
    (13., if user { 1.5 } else { 1.62 })
}

pub(crate) fn conversation_metrics(user: bool) -> (f32, f32) {
    // Antes dos temas, os tamanhos do web no desktop: resposta 17 px/1,7 e bolha do usuário 16 px/1,55.
    if theme::before_themes() { return if user { (16., 1.55) } else { (17., 1.7) }; }
    current_metrics(user)
}

/// Tamanho em px e entrelinha com a escala escolhida em Aparência. A página do agente recebe os da resposta.
pub(crate) fn scaled_metrics(user: bool) -> (f32, f32) {
    let a = crate::appearance::get();
    let (size, line) = conversation_metrics(user);
    (size * a.text_size as f32 / 100., line * a.line_height as f32 / 100.)
}

/// Texto da conversa com a fonte, o tamanho e a entrelinha escolhidos em Aparência.
pub(crate) fn conversation_text(el: Div, user: bool) -> Div {
    let (size, line) = scaled_metrics(user);
    el.font_family(if user { crate::appearance::get().font.family() } else { theme::answer_font() })
        .text_size(px(size)).line_height(relative(line))
}

/// Altura da primeira linha do texto da conversa, em px: o ponto da pele Terminal se centra nela.
fn conversation_line(user: bool) -> f32 {
    let (size, line) = scaled_metrics(user);
    size * line
}

/// Pedido no runtime do tokio; a volta cai na entidade, se ela ainda existir.
fn run<V: 'static, T: Send + 'static, F>(runtime: &Runtime, request: F, window: &mut Window, cx: &mut Context<V>,
    then: impl FnOnce(&mut V, Result<T, Failure>, &mut Window, &mut Context<V>) + 'static)
where F: Future<Output = Result<T, Failure>> + Send + 'static {
    let result = spawn_request(runtime, request);
    cx.spawn_in(window, async move |this, cx| {
        let result = result.await;
        let _ = this.update_in(cx, |this, window, cx| { then(this, result, window, cx); cx.notify(); });
    }).detach();
}

/// Como `run`, para a volta que não mexe na janela (e pode partir de onde não há uma).
fn run_no_window<V: 'static, T: Send + 'static, F>(runtime: &Runtime, request: F, cx: &mut Context<V>,
    then: impl FnOnce(&mut V, Result<T, Failure>, &mut Context<V>) + 'static)
where F: Future<Output = Result<T, Failure>> + Send + 'static {
    let result = spawn_request(runtime, request);
    cx.spawn(async move |this, cx| {
        let result = result.await;
        let _ = this.update(cx, |this, cx| { then(this, result, cx); cx.notify(); });
    }).detach();
}

/// Põe o pedido no runtime já; a resposta vem pelo futuro devolvido, ou `network_error` se o runtime o largar.
fn spawn_request<T: Send + 'static, F>(runtime: &Runtime, request: F) -> impl Future<Output = Result<T, Failure>> + use<T, F>
where F: Future<Output = Result<T, Failure>> + Send + 'static {
    let (done, result) = tokio::sync::oneshot::channel();
    runtime.spawn(async move { let _ = done.send(request.await); });
    async move { result.await.unwrap_or_else(|_| Err(Failure::local("network_error"))) }
}
const DETAIL_MAX: usize = 20_000;
const LIVE_THINKING_TAIL: usize = 1_500;

#[derive(Clone, Copy, PartialEq, Eq)]
enum HistoryKind {
    Initial, Revalidate, Expand, Manual,
    /// Só os eventos antes dos da tela, com o evento da emenda no fim.
    Older,
}

enum Payload {
    Sessions(Result<Vec<SessionInfo>, Failure>),
    LocalTokenRecovered { address: String, token: String, sessions: Vec<SessionInfo> },
    Stream(Update),
    History(u64, u64, usize, HistoryKind, Result<api::History, Failure>),
    // Mensagem entregue e o texto do campo que a originou (com anexo os dois diferem).
    Sent(SessionKey, String, String, Result<Delivery, Failure>),
    /// `bool`: o pedido levou `clear` (havia texto a devolver ao campo).
    Interrupted(SessionKey, bool, Result<(), Failure>),
    Acted(SessionKey, Action, String, Result<serde_json::Value, Failure>),
    Files(SessionKey, Option<SessionOwner>, u64, Vec<Result<Picked, String>>),
    // `None` marca o início do envio daquele anexo.
    UploadStep(SessionKey, u64, Option<Result<Uploaded, Failure>>),
    /// A legenda e as referências do Enter vão com os uploads até a mensagem sair.
    UploadsDone(SessionKey, String, String, Vec<crate::context_refs::ContextRef>, SendTiming, HashSet<String>, Option<Vec<String>>),
    /// O lote do compositor do Assistente fechou: a máquina dona, o texto e as menções do Enter vão com ele até a mensagem sair.
    AssistantUploadsDone(Api, String, Vec<(hangar_api::assistant::SessionMention, Option<String>)>, bool, Option<String>),
    QueueJev(String, u64, Result<bool, String>),
    Commands(String, u64, Result<Vec<CommandInfo>, Failure>),
    Recent(SessionKey, Result<Vec<UploadFile>, Failure>),
    // Miniatura já decodificada fora da thread da janela; `None` = bytes que não são imagem legível.
    // A miniatura e os quadros da revelação dela.
    Media(SessionKey, Source, u32, Result<Option<(Arc<RenderImage>, Vec<Arc<RenderImage>>)>, Failure>),
    /// Resultado de Abrir/Salvar: o arquivo gravado e se veio vazio, ou a falha e se ele não existe no servidor.
    Saved(SessionKey, Source, SaveStart, bool, Result<(PathBuf, bool), (String, bool)>),
    /// Quanto do Abrir/Salvar da geração `u64` já chegou e o tamanho, se o servidor disse.
    SaveProgress(SessionKey, Source, u64, u64, Option<u64>),
    /// Quanto do anexo `id` já saiu, do total.
    UploadProgress(SessionKey, u64, u64, u64),
    /// "Abrir no navegador" do HTML citado: o endereço da página com o bilhete dela, ou a falha já em frase.
    PageOpened(SessionKey, Source, Result<String, String>),
    ConnectionNotSaved(String),
    // Rede local ou Connect aprendidos para a máquina deste endereço salvo.
    Route(String, api::route::Learned),
    AppearanceSaved(Result<(), String>),
    /// Gravação do layout das linhas: falha vira aviso próprio, sem tocar na nota da Aparência.
    RowLayoutSaved(Result<(), String>),
    // Paleta do papel de parede pedida à conexão atual (`GET /api/desktop/palette`), com o número do pedido.
    DesktopPalette(u64, Result<Value, Failure>),
    // Imagem do fundo já decodificada, com o número do pedido; `None` = a mesma foto que já está na tela.
    Backdrop(u64, Result<Option<(u64, Arc<RenderImage>)>, Failure>),
    // Arquivo escolhido para o fundo Imagem, já validado e copiado.
    BackdropPicked(Result<Arc<RenderImage>, Failure>),
    // Cópia da imagem de fundo apagada (ou o erro do disco).
    BackdropRemoved(Result<(), String>),
    // Resposta amarrada à sessão e ao pedido capturados no gesto, não ao que está na tela na volta.
    Reply(SessionKey, Reply, Result<Value, Failure>),
    Config(u64, Result<Value, Failure>),
    PushSettings(u64, Result<Value, Failure>),
    // Cotação, diário e atualização da conexão atual (páginas Geral, Diário de uso e Sobre).
    Device(device::DeviceReply),
    // Contas e modelos da conexão atual.
    Accounts(accounts::AccountsReply),
    ResourceCatalog(u64, Result<Value, Failure>),
    Orchestration(orchestration::OrchestrationReply),
    // Página Atalhos da conexão atual.
    Shortcuts(shortcuts::ShortcutsReply),
    // Harnesses: saúde dos CLIs e consertos do servidor conectado.
    Harness(harness::HarnessReply),
    // Notificações e Anexos: rascunho do servidor e horas silenciosas da conexão atual.
    ServerConfig(server_config::ServerConfigReply),
    Scheduled(scheduled::Reply),
    Tickets(mission::Reply),
    ProjectFolders(project_folders_page::FoldersReply),
    WorktreeSettings(worktree_settings::WorktreeSettingsReply),
    Guests(guests::GuestsReply),
    Connect(connect::ConnectReply),
    // Máquinas: identificador, alcance e reinício do servidor conectado.
    Machines(machines::MachinesReply),
    Computer(computer::ComputerReply),
    WhatsApp(whatsapp::WhatsAppReply),
    // Diálogo Nova sessão: a resposta vai ao diálogo que a pediu, se ele ainda for o aberto.
    Create(EntityId, create::CreateReply),
    Transfer(EntityId, create::TransferReply),
    // Clique num botão de mod: o que o mod copiou ou mandou abrir vem na resposta.
    PluginPressed(Result<Value, Failure>),
    // Troca de aba de mod: só a falha interessa; a aba nova chega pelo `shown_id`.
    PluginShown(Result<Value, Failure>),
    // Digitação num campo de mod: o lugar, a `key` e a identidade do campo que mandou; a volta libera o próximo pedido
    // da fila dele, e só a falha aparece.
    PluginInput(String, crate::plugin_ui::Control, EntityId, Result<Value, Failure>),
    // Destrancar o chaveiro de uma máquina (chave `servers::norm`): a resposta é dela, não da conexão ativa.
    Keyring(String, Result<Value, Failure>),
    // Lista de outra máquina: a geração dos SSE de lista, a chave do servidor e o que chegou.
    Remote(u64, String, servers::RemoteUpdate),
    HeadlessPlan(SessionKey, controls::PlanOutcome),
    // Barra lateral: prévia, leitura do silenciar e as gravações do menu da sessão.
    Sidebar(sidebar::SidebarReply),
    Terminal(terminal::Reply),
    // O caminho do áudio que este pedido guardou nos anexos, também quando a transcrição falhou.
    Dictation(u64, Option<String>, Result<Value, Failure>),
    // O cru do ditado, que entra sem esperar a organização, e depois o organizado dele (id da gravação).
    DictationRaw(u64, Value),
    DictationOrganized(u64, Value),
    // Ditado em pedaços: a subida do arquivo inteiro terminou depois do texto (id da gravação).
    DictationSaved(u64, Result<String, Failure>),
    // Aba Atividade: a conta de subagentes no disco e a lista da aba.
    Activity(activity::ActivityReply),
    TabPreview(tab_preview::TabPreviewReply),
    FileView(files::FileReply),
    Artifacts(artifacts::ArtifactRequest, Result<Vec<artifacts::ArtifactItem>, Failure>),
    Mentions(u64, Result<Vec<String>, Failure>),
    // Modelos de um servidor (`GET /api/agent-models`) e se foi a última resposta do pedido.
    AgentModels(String, Result<Option<hangar_api::agent_models::AgentModels>, Failure>, bool),
    // Resumo do bastão (`GET …/bastao/dossie`), amarrado ao estado da tela que o pediu e ao número do pedido.
    Dossier(EntityId, u64, Result<String, Failure>),
    // Evento da chamada de voz com o número dela: o da chamada parada é descartado.
    Voice(u64, crate::voice::VoiceEvent),
    // `GET /api/voice/settings` do servidor ativo (a chave dele; `None` = leitura falhou) e as contas Codex de lá.
    VoiceGate(String, Option<Value>, Option<Vec<voice_ui::CodexAccount>>),
    VoiceMemory(String, u64, Result<voice_ui::VoiceMemory, String>),
    // Catálogo de modelos do organizador para a conta escolhida, com o número do pedido.
    VoiceModels(u64, Result<Vec<voice_ui::OrganizerModel>, String>),
    // "No PC" / "Fora" de uma máquina do dono: a chave dela, se foi a troca pedida no botão e a resposta.
    Presence(String, bool, Result<Value, Failure>),
    // Diagrama pedido ao servidor da sessão; vale mesmo com a seleção trocada (o cache é por servidor).
    Mermaid(mermaid::Job, api::MermaidReply),
    // O visto do tour lido do servidor e já juntado lá; `None` = servidor sem a rota.
    TourProgress(Result<Option<crate::tour::state::Seen>, Failure>),
    // Pré-busca da primeira página no hover: fica pronta para a próxima abertura fria sem redesenhar.
    PrefetchHistory(u64, session_cache::SessionCacheKey, usize, Result<api::History, Failure>),
}

#[derive(Clone, Debug, PartialEq)]
enum Reply {
    Catalog(controls::Ctl),
    /// Catálogo do Codex que recebe a conversa na troca de agente, com o número da leitura: só a da abertura atual vale.
    HandoffCatalog(u64),
    /// Os agentes instalados na máquina da sessão, para o seletor oferecer o OpenCode.
    HandoffAgents,
    /// Resposta ao pedido de troca de agente pelo seletor de modelos.
    Handoff,
    /// Cancelamento da troca que esperava.
    HandoffCancel,
    // Valor aplicado e o que a fonte ao vivo mostrava no gesto.
    Applied(controls::Ctl, String, Option<String>),
    Cost(u64),
    /// Leitura do painel da orquestração, com o número do pedido.
    OrqPanel(u64),
    /// A geração da leitura (`Side::files_gen`).
    GitFiles(u64),
    /// Rótulo do atalho e se o pedido foi No Hangar.
    Shell(String, bool),
    /// Rótulo e id do terminal de atalho que o clique no bloco aceso fechou.
    ShellStopped(String, String),
    RunCode(String),
    Reload,
    PlanPreview(bool),
    PlanReview(u64),
    PreSelect(String),
    RunState,
    /// Leitura e gravação dos atalhos do projeto, com o número do pedido.
    ProjectShortcuts(u64),
    ProjectSaved(u64),
}

pub struct Picked { name: String, bytes: Vec<u8> }

/// Os bytes de um arquivo escolhido, ou por que ele não vai; o tamanho é conferido antes de ler.
fn read_file(path: &std::path::Path, name: &str) -> Result<Vec<u8>, String> {
    let failed = || tr("attach_read_failed").replace("{name}", name);
    let size = std::fs::metadata(path).ok().filter(|file| file.is_file()).map(|file| file.len()).ok_or_else(failed)?;
    if size > api::MAX_BYTES { return Err(tr("attach_too_big_named").replace("{name}", name)); }
    std::fs::read(path).map_err(|_| failed())
}

type NewChatSnapshot = (u64, String, Vec<u64>);

#[derive(Clone)]
/// `sent`: quanto já saiu do envio em curso (enviado, total).
struct Attachment { id: u64, name: String, bytes: Arc<Vec<u8>>, image: Option<Arc<Image>>, state: AttachState, upload: Option<Background>, sent: Option<(u64, u64)>,
    /// A fala que não virou texto: vai com o pedido de transcrevê-la, e volta à linha dela se a mensagem não sair.
    voice: Option<dictation::Clip> }

/// O caminho do anexo na mensagem; o da fala leva o pedido junto, que a bolha não mostra.
fn sent_upload(mut uploaded: Uploaded, request: Option<String>) -> Uploaded {
    if let Some(request) = request { uploaded.path = format!("{} {request}", uploaded.path); }
    uploaded
}

/// O progresso do envio do anexo `id` para a tela, sem esperar vaga na fila: o próximo aviso cobre o que se perder.
fn upload_reporter(tx: async_channel::Sender<Envelope>, connection: u64, key: SessionKey, id: u64) -> impl FnMut(u64, u64) + Send + 'static {
    move |sent, total| { let _ = tx.try_send(Envelope { connection, selection: None, payload: Payload::UploadProgress(key.clone(), id, sent, total) }); }
}

/// O upload que começou ao anexar: o envio espera este em vez de subir o mesmo arquivo de novo.
#[derive(Clone)]
struct Background { task: tokio::task::AbortHandle, result: tokio::sync::watch::Receiver<Option<Result<Uploaded, Failure>>> }

#[derive(Clone, PartialEq)]
enum AttachState { Waiting, Uploading, Uploaded(Uploaded), Failed(String) }

#[derive(Clone, PartialEq)]
enum Confirm { Stop, Destructive(String), Replace(String), Prefill(String), Shortcut(String, side::Shortcut), Reload }

#[derive(Clone)]
struct Recent { key: SessionKey, files: Option<Result<Vec<UploadFile>, String>> }

struct Envelope { connection: u64, selection: Option<u64>, payload: Payload }

fn delivery_is_current(connection: u64, selection: Option<u64>, current_connection: u64, current_selection: u64) -> bool {
    connection == current_connection && selection.is_none_or(|selection| selection == current_selection)
}
/// `offset`: onde a fonte deste pedaço começa na fonte inteira da resposta desenhada em pedaços (`{id}#s0`…).
struct RichText { source: String, view: Entity<TextViewState>, _observer: Subscription, touched: u64, row: String, offset: Option<usize>,
    /// A rolagem da caixa que mostra este texto; só o cartão de tarefa tem uma.
    scroll: ScrollHandle }
enum ChatUpdate { Message(ChatEvent), NoticeUpdate(ChatEvent), Preview(Preview), State(SessionState), Question(Option<Ask>), Thinking(String), CommandOutput(HashMap<String, String>), Page(page_card::PageRef, f64), Reset }

/// Coordena tarefas secundárias de `connect()` para rodarem só após a primeira lista da conexão assentar.
#[derive(Debug, Default, PartialEq, Eq)]
struct PostConnectGate {
    pending_connection: Option<u64>,
    scheduled_connection: Option<u64>,
}

impl PostConnectGate {
    fn arm(&mut self, connection: u64) {
        self.pending_connection = Some(connection);
        self.scheduled_connection = None;
    }

    fn cancel(&mut self) {
        self.pending_connection = None;
        self.scheduled_connection = None;
    }

    /// Marca o agendamento para o próximo quadro uma única vez por conexão.
    fn try_schedule(&mut self, connection: u64) -> bool {
        if self.pending_connection != Some(connection) || self.scheduled_connection == Some(connection) {
            return false;
        }
        self.scheduled_connection = Some(connection);
        true
    }

    /// Consome a vez no próximo quadro: conexões anteriores ou já consumidas não rodam.
    fn consume(&mut self, connection: u64) -> bool {
        if self.pending_connection != Some(connection) {
            return false;
        }
        self.pending_connection = None;
        self.scheduled_connection = None;
        true
    }
}

/// Coordena RPCs secundários da sessão aberta (`sync_visual`, `load_run_state`, `load_project_shortcuts`) para
/// rodarem após o primeiro quadro da conversa e só carregarem os do painel lateral quando ele estiver aberto.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct DeferredSessionWork {
    selection: Option<u64>,
    visual_pending: bool,
    side_pending: bool,
    scheduled: bool,
}

impl DeferredSessionWork {
    fn arm(&mut self, selection: u64) {
        self.selection = Some(selection);
        self.visual_pending = true;
        self.side_pending = true;
        self.scheduled = false;
    }

    fn cancel(&mut self) {
        self.selection = None;
        self.visual_pending = false;
        self.side_pending = false;
        self.scheduled = false;
    }

    fn try_schedule(&mut self, selection: u64, side_open: bool) -> bool {
        if self.selection != Some(selection) || self.scheduled {
            return false;
        }
        if !(self.visual_pending || (side_open && self.side_pending)) {
            return false;
        }
        self.scheduled = true;
        true
    }

    /// Devolve `(sync_visual, load_side)` no próximo quadro; com o painel lateral fechado, `side_pending` fica guardado.
    fn take_frame_work(&mut self, selection: u64, side_open: bool) -> (bool, bool) {
        if self.selection != Some(selection) {
            return (false, false);
        }
        self.scheduled = false;
        let run_visual = std::mem::take(&mut self.visual_pending);
        let run_side = if side_open { std::mem::take(&mut self.side_pending) } else { false };
        (run_visual, run_side)
    }

    /// Painel lateral aberto depois da conversa: dispara os RPCs do painel se ainda estiverem pendentes.
    fn take_side_work(&mut self, selection: u64) -> bool {
        if self.selection != Some(selection) {
            return false;
        }
        std::mem::take(&mut self.side_pending)
    }

    pub(super) fn visual_deferred(&self, selection: u64) -> bool {
        self.selection == Some(selection) && self.visual_pending
    }
}

fn rope_is_blank(rope: &Rope) -> bool {
    rope.chunks().all(|chunk| chunk.trim().is_empty())
}

fn rope_eq_str(rope: &Rope, expected: &str) -> bool {
    if rope.len() != expected.len() { return false; }
    let mut rest = expected;
    for chunk in rope.chunks() {
        let Some(next) = rest.strip_prefix(chunk) else { return false };
        rest = next;
    }
    rest.is_empty()
}

/// Detecta `/nome` sob o cursor diretamente no `Rope`, evitando clonar o texto inteiro na digitação comum.
fn slash_token_open_in_rope(rope: &Rope, selected: std::ops::Range<usize>, dismissed: Option<&str>) -> bool {
    if !selected.is_empty() || selected.end == 0 || selected.end > rope.len() {
        return false;
    }
    let point = rope.offset_to_point(selected.end);
    let line = rope.slice_line(point.row);
    if !line.chunks().any(|chunk| chunk.contains('/')) {
        return false;
    }
    let line_text = line.to_string();
    let cursor = point.column.min(line_text.len());
    if composer::slash_token(&line_text, cursor).is_none() {
        return false;
    }
    dismissed.is_none_or(|dismissed_text| !rope_eq_str(rope, dismissed_text))
}

/// Evita redesenhar toda a área `Bottom` a cada tecla quando nem o popup `/` nem o estado vazio/não-vazio mudaram.
fn should_redraw_bottom_on_change(
    prev_slash_open: bool,
    slash_open: bool,
    prev_empty: bool,
    empty: bool,
    queue_edit_active: bool,
    central_glow_active: bool,
    in_tab_preview: bool,
) -> bool {
    in_tab_preview
        || central_glow_active
        || queue_edit_active
        || prev_slash_open
        || slash_open
        || prev_empty != empty
}

/// Wrapper leve que aborta o `JoinHandle` ao ser substituído ou descartado, preservando `..Default::default()` nos donos.
struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) { self.0.abort(); }
}

#[derive(Default)]
struct SystemNotifications {
    seq: u64,
    prefs: Option<PushPreferences>,
    finished: Option<(bool, u64)>,
    state: Option<String>,
    started: Option<Instant>,
    task: Option<AbortOnDrop>,
    loaded_for: Option<(u64, String)>,
    /// Por máquina, as sessões paradas com opções em letras na lista anterior: o aviso sai só quando uma entra nelas.
    replies: HashMap<String, HashSet<String>>,
}

struct PushPreferences { muted: Vec<String>, quiet: Option<(chrono::NaiveTime, chrono::NaiveTime)> }

impl PushPreferences {
    fn parse(value: Value) -> Option<Self> {
        let muted = value.get("muted")?.as_array()?.iter().map(|v| v.as_str().map(str::to_owned)).collect::<Option<_>>()?;
        let quiet = match value.get("quiet_hours")? {
            Value::Null => None,
            q => {
                let time = |key| {
                    let text = q.get(key)?.as_str()?;
                    chrono::NaiveTime::parse_from_str(text, "%H:%M:%S%.f")
                        .or_else(|_| chrono::NaiveTime::parse_from_str(text, "%H:%M")).ok()
                };
                Some((time("start")?, time("end")?))
            }
        };
        Some(Self { muted, quiet })
    }

    fn suppressed(&self, name: &str, now: chrono::NaiveTime) -> bool {
        self.muted.iter().any(|muted| muted == name) || self.quiet.is_some_and(|(start, end)| {
            if start <= end { start <= now && now < end } else { now >= start || now < end }
        })
    }
}

/// A resposta que terminou com opções em letras avisa "Esperando você" pela lista (`notify_replies`): o "terminou" do
/// mesmo turno sairia junto.
fn finished_unless_replied(notice: Option<&'static str>, replied: bool) -> Option<&'static str> {
    notice.filter(|n| !(replied && *n == "notify_finished"))
}

impl SystemNotifications {
    fn reset_stream(&mut self) { self.state = None; self.started = None; }

    /// As sessões de `server` que acabaram de parar com opções em letras, uma vez por subida da marca. A primeira lista
    /// de cada máquina só registra: ela não prova quando a resposta chegou.
    fn replies_risen(&mut self, server: &str, sessions: &[SessionInfo]) -> Vec<String> {
        // O pedido aberto conta como marca de pé: ao ser dispensado, as letras antigas não viram aviso.
        let now: HashSet<String> = sessions.iter().filter(|s| s.replied_with_options()).map(|s| s.name.clone()).collect();
        let mut risen: Vec<String> = match self.replies.get(server) {
            Some(before) => sessions.iter().filter(|s| s.replied_with_letters() && !before.contains(&s.name)).map(|s| s.name.clone()).collect(),
            None => Vec::new(),
        };
        risen.sort();
        self.replies.insert(server.to_owned(), now);
        risen
    }

    fn advance(&mut self, state: &str, now: Instant) -> Option<&'static str> {
        let previous = self.state.replace(state.to_owned());
        if previous.as_deref() == Some(state) { return None; }
        // O primeiro retrato não prova quando o turno começou, nem uma transição ao vivo.
        previous?;
        match state {
            "working" => { self.started = Some(now); None }
            "awaiting_input" => Some("notify_awaiting"),
            "idle" => {
                let started = self.started.take();
                let (enabled, minimum) = self.finished?;
                (enabled && started.is_some_and(|start| now.duration_since(start).as_secs() >= minimum)).then_some("notify_finished")
            }
            _ => { self.started = None; None }
        }
    }
}

/// Conferência dos arquivos citados de uma sessão: mensagens já lidas, caminhos já perguntados e os que não abrem.
/// `scanned` guarda o conteúdo conferido de cada mensagem: a mesma mensagem reescrita no lugar é conferida de novo.
#[derive(Default)]
struct CiteCheck {
    owner: Option<SessionKey>,
    scanned: HashMap<String, u64>,
    checked: HashSet<String>,
    pending: HashSet<String>,
    dead: HashSet<String>,
    /// Verdadeiro quando o snapshot saiu do cache com verificações ainda pendentes, para reagendá-las ao voltar.
    had_pending: bool,
}

impl CiteCheck {
    fn take_confirmed(&mut self) -> Self {
        let mut taken = std::mem::take(self);
        taken.had_pending = !taken.pending.is_empty();
        taken.pending.clear();
        taken
    }
}

/// Cartão de um arquivo citado depois de Abrir ou Baixar: preparando a página, baixando (quanto chegou e o tamanho, se
/// o servidor disse), baixado (onde), vazio, inexistente ou a falha.
#[derive(Clone, Debug, PartialEq)]
enum FileCard { Busy, Downloading { done: u64, total: Option<u64> }, Saved(PathBuf), Empty, Missing, Failed(String), PageFailed(String) }

impl FileCard {
    const STARTED: FileCard = FileCard::Downloading { done: 0, total: None };
    /// Os botões param enquanto há um pedido em voo.
    fn busy(state: Option<&FileCard>) -> bool { matches!(state, Some(FileCard::Busy | FileCard::Downloading { .. })) }
    /// O cartão que volta se o download que começa agora for cancelado: o que estava à mostra (baixado, falhou…) ou,
    /// trocando um download por outro, o de antes do primeiro.
    fn before_download(shown: Option<FileCard>, replaced: Option<FileCard>) -> Option<FileCard> {
        match shown {
            Some(state) if !FileCard::busy(Some(&state)) => Some(state),
            _ => replaced,
        }
    }
}

/// Texto preparado de uma linha: a mensagem pronta para o `TextView`, as linhas do resultado de uma chamada ou o
/// detalhe aberto (entrada/saída) de uma chamada.
#[derive(Clone)]
enum Prepared {
    /// `card`: o cartão já lido, para o desenho não reler o texto a cada quadro.
    /// `map`: onde cada trecho do desenhado está na fonte (`display_body`), para a citação levar a fonte.
    /// `refs`: a mensagem do usuário com citação ou elemento, já em pedaços.
    Message { markdown: String, blank: bool, card: Option<cards::Card>, map: std::rc::Rc<source_map::SourceMap>, refs: Option<std::rc::Rc<quotes::RefMessage>>, letters: crate::lettered_questions::InlineCache },
    Lines(usize),
    Detail { fenced: String, total: usize, clipped: bool, full: SharedString },
    /// O cartão de uma ferramenta de memória aberta; `None` quando o resultado não se lê e fica a vista crua.
    Memory(Option<std::rc::Rc<memory_card::MemoryCard>>),
    /// A revisão que o `memory_save` gravou (`None`: não gravou): o resumo do grupo conta e a linha mostra atualizar
    /// sem reler o resultado.
    Saved(Option<u64>),
}
/// O que um quadro do SSE mudou: nada (ping), só a tela (estatísticas, aviso), as linhas da conversa, ou só as linhas
/// do fim dela (prévia, pensamento e ferramenta ao vivo), que ninguém fora da conversa lê.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Changed { Nothing, Screen, Rows, Tail, Bottom }

/// Combina os efeitos visuais de um lote SSE sem deixar `Tail` (que retorna cedo após redesenhar só
/// a conversa) suprimir `cx.notify()` quando outro quadro do mesmo lote pediu `Screen` ou `Rows`.
fn merge_batch_changes(changes: &[Changed]) -> (bool, bool, bool, bool) {
    let (mut any_rows, mut any_screen, mut any_tail, mut any_bottom) = (false, false, false, false);
    for changed in changes {
        match changed {
            Changed::Rows => any_rows = true,
            Changed::Screen => any_screen = true,
            Changed::Tail => any_tail = true,
            Changed::Bottom => any_bottom = true,
            Changed::Nothing => {}
        }
    }
    let only_tail = any_tail && !any_rows && !any_screen;
    let visible = any_rows || any_screen || only_tail;
    (any_rows, visible, only_tail, any_bottom)
}

/// Tipo das notificações que espelham aviso de mod; a chave de cada uma é o id do aviso.
struct PluginToast;

/// Tipo fixo do aviso de falha na digitação ou na troca de aba de um mod: um aviso novo substitui o anterior, e uma
/// sequência de teclas que falham não empilha um aviso por tecla.
struct PluginFailure;

// Formulário da pergunta atual; refeito quando a pergunta (identidade + conteúdo) muda.
#[derive(Default)]
struct AskForm { fingerprint: String, picks: Vec<Pick>, typing: Vec<bool>, inputs: Vec<AnyInputState>, _changes: Vec<Subscription>, tab: usize, minimized: bool, body_scroll: ScrollHandle }

// O que já foi escolhido ou escrito numa pergunta aberta: sobrevive à troca de sessão e à recarga do chat até o envio.
#[derive(Clone)]
struct AskDraft { picks: Vec<Pick>, typing: Vec<bool>, texts: Vec<String>, tab: usize }

fn draft_key(ask: &Ask) -> String { ask.payload.interaction_id.clone().unwrap_or_else(|| ask.fingerprint.clone()) }

impl AskForm {
    fn finish_answer(&mut self, ask: &mut Option<Ask>, snapshot: &str) {
        // Envio com identidade não prova resolução; só a publicação do servidor encerra o cartão.
        if ask.as_ref().is_some_and(|ask| ask.fingerprint == snapshot && ask.payload.interaction_id.is_none()) {
            *ask = None;
            *self = Self::default();
        }
    }
}

pub struct Hangar {
    runtime: Arc<Runtime>,
    tx: async_channel::Sender<Envelope>,
    api: Option<Api>,
    server: Option<String>,
    connection: u64,
    selection: u64,
    revision: u64,
    sessions: Vec<SessionInfo>,
    /// Pasta real (canonicalize) de cada `cwd` de sessão nesta máquina, resolvida fora da thread da tela: pasta de rede
    /// travada não congela a janela. Ausente ou `None` = segue pelo backend.
    local_dirs: HashMap<String, Option<std::path::PathBuf>>,
    selected: Option<SessionInfo>,
    /// Máquina da sessão aberta quando não é a ativa: abrir uma sessão não troca o servidor das configurações.
    open_api: Option<Api>,
    chat: Chat,
    list_task: Option<JoinHandle<()>>,
    session_task: Option<JoinHandle<()>>,
    history_task: Option<JoinHandle<()>>,
    address: Entity<InputState>,
    token: Entity<InputState>,
    // Endereço e token desta conexão, gravados só quando o servidor aceitar.
    /// Endereço, token e se a pessoa os digitou no cartão de conexão; vira entrada da lista quando a máquina responde.
    unsaved_connection: Option<(String, String, bool)>,
    connection_focus: FocusHandle,
    root_focus: FocusHandle,
    composer: Entity<TextareaState>,
    composer_placeholder: String,
    _input_subscription: Subscription,
    _keyboard_subscription: Subscription,
    connection_dialog: bool,
    list_online: bool,
    chat_online: bool,
    loading: bool,
    history_started: bool,
    history_installed: bool,
    /// Próximo `/history` substitui os eventos no lugar (reset ou troca de harness), sem esvaziar a tela antes.
    replace_on_history: bool,
    replace_retry: u8,
    stream_caught_up: bool,
    /// O stream contou como assentado pelo prazo `HISTORY_HOLD_MAX` ou pela queda, não pelo `CaughtUp`: o hub pode ainda
    /// não ter assinado.
    hold_expired: bool,
    /// Retido até o stream assentar, para o estado, o mod e a fila não empurrarem a conversa depois.
    held_history: Option<Envelope>,
    pending_chat: Vec<(ChatUpdate, Instant)>,
    history_limit: usize,
    has_older: bool,
    /// Janela `(history_limit, has_older)` instalada antes de uma expansão ou carga manual, para restaurar se o GET falhar.
    history_fallback: Option<(usize, bool)>,
    /// Verdadeiro quando a abertura fria iniciou `/history` antes da assinatura do SSE (`backfill=16`), pedindo uma revalidação pós-`Online`.
    revalidate_after_online: bool,
    etag: Option<String>,
    /// ETag da cauda (`HISTORY_PAGE`), usado para revalidar conversas com `limit = 0` ou `> HISTORY_PAGE` sem rebaixar o transcript inteiro.
    tail_etag: Option<String>,
    /// Identificador monotônico do pedido `/history` em voo para descartar respostas obsoletas.
    history_req_id: u64,
    /// Estimativa de bytes em cache indexada por `chat.version()` para `stash_current_session` ser O(1).
    cached_bytes: Option<(u64, usize)>,
    /// Último cursor `id:` recebido no SSE da conversa aberta, para retomar sem backfill completo ao voltar do cache.
    sse_cursor: Option<String>,
    /// Cache LRU em memória das conversas recentes e pré-busca no hover.
    session_cache: session_cache::SessionCache,
    error: Option<String>,
    list_error: Option<String>,
    /// Quando a lista do servidor selecionado deixou de responder: a página Status mostra "há N min".
    list_down_since: Option<Instant>,
    delivery: DeliveryTracker,
    /// Pedido já respondido pelo botão, pela hora dele: só sai da tela na lista seguinte.
    owner_ask_answered: HashMap<SessionKey, f64>,
    /// A resposta que o próximo Enter vazio envia e o pedido dela, pela hora.
    owner_ask_armed: Option<(SessionKey, f64, String)>,
    /// O pedido aberto quando o dono mandou mensagem digitada: a lista ainda o traz, e o Enter não pode responder por cima.
    owner_ask_typed: HashMap<SessionKey, f64>,
    /// O último Enter veio da tecla presa: o `PressEnter` do campo não diz, e o X11 não marca a repetição.
    enter_repeat: bool,
    enter_down: bool,
    stopping: HashSet<SessionKey>,
    stop_feedback: HashMap<SessionKey, (String, bool)>,
    drafts: HashMap<SessionKey, String>,
    input_history: HashMap<sidebar::Target, composer::InputHistory>,
    flight: InFlight,
    action_feedback: HashMap<SessionKey, (String, bool)>,
    /// Quando a nota do Jev de cada conversa entrou: o prazo de uma nota não apaga a seguinte, de mesmo texto.
    jev_note_at: HashMap<SessionKey, Instant>,
    file_cards: HashMap<(SessionKey, Source), FileCard>,
    /// O Abrir/Salvar em voo de cada cartão, com a geração dele, para o Cancelar; mensagem de outra geração é de tarefa
    /// cancelada ou trocada. Junto da tarefa, o cartão que volta se ela for cancelada.
    downloads: api::download::Running<(SessionKey, Source), (tokio::task::AbortHandle, Option<FileCard>)>,
    /// Painel "Na fila": edição em curso, recolhido e arrasto.
    queue: queue::QueueUi,
    /// A mensagem enviada em viagem até o lugar dela, e onde as pontas da viagem foram desenhadas.
    send_flight: Option<send_flight::Flight>,
    /// O destino local do envio, antes de o servidor responder: a bolha no fim da conversa e a linha no painel.
    local_send: Option<send_flight::Local>,
    local_queue: Option<send_flight::Local>,
    /// Enviadas com a sessão parada e ainda por entregar: ficam na conversa, fora do painel "Na fila".
    idle_sends: Vec<send_flight::IdleSend>,
    /// Textos das mensagens que já pousaram: nenhuma voa duas vezes.
    send_landed: Vec<String>,
    /// A nota de ação da faixa de baixo entrando e saindo pela altura, e a última mostrada (a que sai).
    note_slide: send_flight::Slide,
    note_last: Option<(String, bool)>,
    flight_places: std::rc::Rc<send_flight::Places>,
    /// Terminais de atalho vivos da máquina ativa (evento `shortcut_terminals`); as outras máquinas guardam no `RemoteList`.
    live_terms: Vec<terminal::LiveTerm>,
    /// Máquinas (chave `servers::norm`, ativa e outras) com o chaveiro trancado, pelo evento `keyring` da lista de cada uma.
    /// Só a queda do stream dela limpa: o servidor reenvia o estado ao reconectar.
    keyring: HashMap<String, keyring::Prompt>,
    /// Contas Claude com o login vencendo, por máquina (evento `login_expiring` da lista de cada uma); a queda do stream limpa.
    login_expiring: HashMap<String, Vec<login_expiring::Expiring>>,
    /// Redesenho de minuto em minuto da lista enquanto `login_expiring` tem aviso.
    login_expiring_redraw: Option<Task<()>>,
    /// Pedidos do cofre esperando resposta, pelo evento `vault` da lista de cada máquina dona (chave `servers::norm`).
    vault: HashMap<String, Entity<vault_requests::VaultRequests>>,
    /// Pedidos de aprovação de escrita das integrações MCP esperando resposta (evento `integrations_approvals`).
    integrations: HashMap<String, Entity<integration_requests::IntegrationRequests>>,
    /// Janelas flutuantes dos plugins externos (evento `floats`), por máquina, e o estado local da janela à vista.
    ext_floats: HashMap<String, ext_float::Board>,
    ext_float_ui: ext_float::FloatUi,
    /// Rascunhos de WhatsApp esperando Enviar ou Recusar, pelo evento `whatsapp_outbox` da lista de cada máquina (chave `servers::norm`).
    whatsapp_outbox: HashMap<String, Entity<whatsapp_outbox::WhatsAppOutbox>>,
    /// Página Cofre aberta, com a conexão em que nasceu.
    vault_page: Option<(u64, Entity<vault::VaultPage>)>,
    api_keys: api_keys::ApiKeysState,
    /// Página Integrações aberta, com a conexão em que nasceu.
    integrations_page: Option<(u64, Entity<integrations::IntegrationsPage>)>,
    /// Página Plugins aberta, com a conexão em que nasceu.
    plugins_page: Option<(u64, Entity<plugins::PluginsPage>)>,
    /// Página Hangar em outros apps aberta, com o endereço e o token da máquina principal em que nasceu.
    outside_apps_page: Option<((String, String), Entity<outside_apps::OutsidePage>)>,
    /// Os apps de fora que ainda entram por outra máquina: não dependem da principal nem da página.
    outside_strays: Option<Entity<outside_apps::Strays>>,
    /// Atualizações e Manual das Configurações: o que foi lido e onde a pessoa está nas duas páginas.
    guide: settings::Guide,
    rename_suggest: rename_suggest::RenameSuggest,
    /// A descrição sob o nome no cabeçalho: o campo aberto e o texto recém-gravado.
    session_description: session_description::SessionDescription,
    /// Último evento `tags` da lista de cada máquina (chave `servers::norm`); máquina sem ele é servidor antigo.
    /// Fica na queda do stream: a etiqueta não muda por a máquina estar fora.
    tags: HashMap<String, tags::Event>,
    /// Avisos da CLI ignorados em cada máquina (chave `servers::norm`), do evento `notice_ignores` da lista.
    notice_ignores: HashMap<String, std::collections::BTreeSet<String>>,
    /// Escolha de esconder as filhas, a mesma em todas as máquinas.
    hide_children: hide_children::HideChildren,
    /// Revisão do trabalho de cada sessão por máquina (chave `servers::norm`, depois o nome), do evento `work_reviews`.
    work_reviews: HashMap<String, HashMap<String, WorkReviewSummary>>,
    /// Seção da revisão do trabalho da sessão aberta, na aba Contexto.
    work_review: work_review::Panel,
    /// Prints de antes e depois da sessão aberta: a seção Telas do Contexto e o cartão do turno.
    visual: visual::Panel,
    /// Avisos em que a pessoa agiu nesta janela (id do evento): seguem na tela com Desfazer ou com o erro.
    notice_acted: HashMap<String, notice_line::Acted>,
    /// Cartão da pergunta aberto: (máquina, dono — vazio = No Hangar, terminal) e o diálogo que o mostra.
    question_open: Option<(String, String, String)>,
    question_card: Option<Entity<hangar_live::QuestionCard>>,
    /// Popover do chip "N no Hangar" aberto, e a falha da última ação dele.
    hangar_open: bool,
    /// Popover de saúde do ícone vivo da marca aberto.
    health_open: bool,
    /// Primeira ação da lista do chip: recebe o foco quando ela abre.
    hangar_focus: FocusHandle,
    hangar_error: Option<String>,
    /// Relógio do "rodando · N min": redesenha a cada 30 s enquanto há um No Hangar vivo.
    live_clock: Option<Task<()>>,
    ask_form: AskForm,
    /// Pergunta levada ao painel por sessão, enquanto a conversa está rolada para cima.
    question_dock: HashMap<SessionKey, questions::Dock>,
    /// Pergunta que a pessoa trouxe de volta do painel: não encaixa de novo antes de a conversa passar pelo fim.
    question_dock_declined: HashMap<SessionKey, String>,
    /// Perguntas dos outros membros do grupo respondidas pela aba Perguntas, por `servidor::nome`.
    member_asks: HashMap<String, questions::MemberAsk>,
    /// Contexto da pergunta desta sessão no painel, pela impressão da pergunta.
    own_question_context: Option<(String, Entity<TextViewState>)>,
    ask_drafts: HashMap<String, AskDraft>,
    plans_dismissed: HashSet<String>,
    // Pergunta do transcript aceita pelo backend, por sessão: vale até o `tool_result`, mesmo trocando de seleção.
    answered_tools: HashSet<(SessionKey, String)>,
    // Id da ferramenta capturado no clique; a resposta HTTP usa este, não a pergunta aberta na volta.
    answering: HashMap<SessionKey, String>,
    // Rolagem por identidade: pergunta ou plano novo volta ao topo; retrato idêntico mantém a posição.
    ask_scroll: (String, ScrollHandle),
    plan_scroll: (String, ScrollHandle),
    plan_view: Option<(String, Entity<TextViewState>)>,
    plan_review: plan_review::ReviewState,
    list_state: ListState,
    /// Risca do marcador de mensagens sob o mouse: abre o cartão com a pergunta e o começo da resposta.
    rail_hover: Option<usize>,
    /// Linhas `(row, event_index)` de perguntas do usuário para o marcador, atualizadas apenas quando as linhas mudam.
    rail_rows: Vec<(usize, usize)>,
    follow: follow::Follow,
    row_ids: Vec<String>,
    row_signatures: Vec<String>,
    conversation: conversation::incremental::Incremental,
    /// Agentes da gaveta na conversa aberta e o começo do mais antigo (`refresh_open_subagents`); `None` com a conversa
    /// ainda carregando.
    open_subagents: Option<(usize, Option<f64>)>,
    row_assets: Vec<row_patch::RowAssets>,
    expanded: HashSet<String>,
    capsule_filters: HashMap<String, capsule_look::CapsuleFilter>,
    /// Rolagem persistida dos blocos roláveis da cápsula (lista e raciocínio) e a assinatura do conteúdo visto.
    capsule_scrolls: HashMap<String, capsule_look::CapsuleScroll>,
    /// Etapas do Computer Use já lidas, pelo id da chamada; valem para qualquer conversa.
    computer_runs: HashMap<String, computer_run::Run>,
    // O `expanded`, os filtros de cápsula e as âncoras de grupos das conversas que saíram da tela: tudo volta igual.
    kept_expanded: HashMap<SessionKey, HashSet<String>>,
    kept_capsule_filters: HashMap<SessionKey, HashMap<String, capsule_look::CapsuleFilter>>,
    kept_group_anchors: HashMap<SessionKey, HashMap<String, String>>,
    /// Mapeia o último `event.id` de um grupo com estado salvo para o `row` atual dele, preservando o estado quando
    /// a primeira página (`FIRST_PAGE`) corta o começo do grupo antes da janela completa (`HISTORY_PAGE`) chegar.
    group_anchors: HashMap<String, String>,
    // Sessão orq: ids dos eventos que abrem um dia novo, para o separador sair antes deles.
    orq_days: HashSet<String>,
    // Coluna que o gráfico de cada tabela mostra, pela chave "<linha>#t<n>".
    table_column: HashMap<String, usize>,
    // Tabelas que dão gráfico em cada resposta, com a fonte de onde saíram: refeitas só quando a fonte muda.
    tables: HashMap<String, (String, std::rc::Rc<[crate::tables::Table]>)>,
    last_message: Option<usize>,
    // Letras escolhidas na última resposta com perguntas, por sessão.
    lettered_picks: HashMap<SessionKey, crate::lettered_questions::Picks>,
    /// Letras do último envio com resposta de letras e o texto do campo que saiu com elas: voltam com ele se o envio
    /// falhar, e só a entrega dele as apaga (outro texto esperando a vez atrás não as leva).
    sent_picks: HashMap<SessionKey, (String, crate::lettered_questions::Picks)>,
    /// Composer vazio na última vez que a conversa decidiu mostrar o "Enviar respostas".
    lettered_send_empty: bool,
    /// Estado vazio/não-vazio do compositor na última mudança: evita redesenhar `Bottom` a cada caractere.
    composer_empty: bool,
    post_connect: PostConnectGate,
    deferred_session: DeferredSessionWork,
    live_clear_epoch: u64,
    rich: HashMap<String, RichText>,
    // Texto das linhas já preparado, pela chave da linha ou da parte: esvaziado quando o chat muda, e o desenho
    // só prepara o que falta. Assim contar linhas, formatar JSON e limpar o markdown não roda a cada quadro.
    prepared: HashMap<String, Prepared>,
    /// Arquivos citados na conversa conferidos no servidor: os que não abrem ficam sem chip.
    cites: CiteCheck,
    render_tick: u64,
    /// `render_tick` no começo do desenho da conversa: o `rich` tocado depois dele está neste quadro.
    rich_frame: u64,
    preview_drop_epoch: u64,
    preview_drop_scheduled: bool,
    visible_preview: Preview,
    preview_cache: PreviewSource,
    preview_tick_epoch: u64,
    preview_tick_scheduled: bool,
    preview_last_tick: Option<Instant>,
    preview_carry: f64,
    preview_deadline: Option<Instant>,
    // Anexos e rascunho têm a mesma identidade (servidor + sessão + transcript): trocar de sessão não mistura.
    attachments: HashMap<SessionKey, Vec<Attachment>>,
    /// Citar trecho e a bandeja de referências acima do campo de mensagem.
    quotes: quotes::Quotes,
    /// Diagramas Mermaid desenhados pelo servidor, divididos com o plugin do Markdown.
    mermaid: mermaid::Shared,
    attach_seq: u64,
    uploading: HashMap<SessionKey, Vec<u64>>,
    commands: HashMap<String, Result<Vec<CommandInfo>, String>>,
    /// Última busca de cada lista: a resposta de uma busca anterior que chega depois é descartada.
    commands_latest: HashMap<String, u64>,
    commands_seq: u64,
    suggest_pick: usize,
    /// Origem da lista do `/` da tela sem sessão buscada por último; outra (ou a volta a uma já vista) busca de novo.
    new_chat_commands_seen: Option<String>,
    /// O campo já mostrava sugestões do `/`: a lista é revalidada só quando elas abrem.
    slash_open: bool,
    suggest_dismissed: Option<String>,
    mention: mention::Mention,
    /// Modelos que cada servidor oferece, para o `@`.
    agent_models: HashMap<String, model_mention::ServerModels>,
    /// Etiqueta de modelo do campo com o mouse em cima.
    tag_hover: Option<model_mention::TagHover>,
    mention_peek: Option<mention::MentionPeek>,
    command_panel: bool,
    /// Cartão aberto pelo anel de contexto do compositor.
    context_card: bool,
    command_search: Entity<InputState>,
    confirm: Option<Confirm>,
    confirm_no_ask: bool,
    terminal_suggestion: String,
    /// Faixa acima do prompt que os mods do Claude Code desenham, como veio do SSE `plugin_ui`.
    plugin_band: Value,
    /// A faixa acima da caixa de mensagem encosta nela neste quadro.
    bar_tucked: bool,
    /// Listas de tarefas extraídas da faixa via contrato genérico `hangar:tasks:v1:`.
    plugin_tasks: Vec<crate::plugin_ui::PluginTaskList>,
    plugin_context_cards: Vec<crate::plugin_ui::ContextCardSpec>,
    /// Tela grande do cartão de contexto aberta (`plugin_expanded.rs`).
    plugin_expanded: Option<plugin_expanded::PluginExpanded>,
    /// Última árvore desenhada dos painéis que a tela grande do cartão mostra (`expand_panes`), por id do painel.
    plugin_pane_trees: HashMap<String, Value>,
    /// Painéis que os mods abriram e o terminal desenhou, do mesmo SSE.
    plugin_panes: Vec<Value>,
    /// Painel na frente segundo o servidor (`shown_id`); `None` quando o servidor não manda.
    plugin_shown: Option<Option<String>>,
    /// Largura, em colunas, para a qual a faixa foi desenhada; `None` num servidor antigo.
    plugin_columns: Option<f64>,
    /// De onde vem a interface dos mods; `None` vale como terminal (sem digitação).
    plugin_source: Option<crate::plugin_ui::UiSource>,
    /// O que o plugin da sessão anuncia que atende (`btw`); vazio sem plugin ou num servidor antigo.
    plugin_caps: Vec<String>,
    /// Escolha local da aba: começa no último painel aberto e sobrevive aos redesenhos.
    plugin_local_tab: Option<String>,
    /// Seleção local de painel externo (canal IPC), separada do `plugin_shown` nativo do servidor.
    plugin_external_tab: Option<String>,
    /// Escolhas locais por sessão, sem alterar o estado do mod no terminal.
    plugin_presentations: HashMap<SessionKey, crate::plugin_ui::presentation::Presentation>,
    /// Gaveta aberta na barra única do rodapé por sessão (Passos, Agentes ou fechada).
    footer_drawer: HashMap<SessionKey, footer_bar::FooterDrawer>,
    /// Gaveta isolada da prévia de aba ou conversa incorporada (trocada pelo `ConversationSlot`).
    footer_drawer_preview: footer_bar::FooterDrawer,
    /// Último retrato desenhado na barra única do rodapé, para invalidar `Area::Bottom` só quando muda.
    footer_dock_hash: u64,
    /// A lista de tarefas aberta do fim sai da conversa para a barra do rodapé; a prévia da busca não tem rodapé e a mantém na conversa.
    tasks_in_footer: bool,
    /// Conversas com a linha "N subagentes" aberta; fora daqui ela fica fechada.
    linked_children_open: HashSet<sidebar::Target>,
    linked: linked_subagents::LinkedSubagents,
    coord_float: coordination_float::CoordinationFloatUi,
    plugin_body_scrolls: HashMap<SessionKey, HashMap<String, ScrollHandle>>,
    plugin_question_focus: FocusHandle,
    plugin_question_seen: Option<(Option<SessionKey>, String)>,
    /// Rolagem da fileira de abas dos mods e a aba ativa para a qual ela já rolou.
    plugin_tabs_scroll: ScrollHandle,
    plugin_tabs_seen: Option<String>,
    plugin_tabs_waits: u8,
    /// Trechos dos mods (escopo de hover ou cartão absoluto) com o ponteiro em cima: lugar e caminho na árvore.
    plugin_hovered: HashSet<String>,
    plugin_open_steps: HashSet<String>,
    /// Campos (`Input`) dos mods, por `plugin_ui::field_id`: nascem quando a árvore os traz e saem com ela.
    plugin_fields: HashMap<String, crate::plugin_ui::Field>,
    /// Quantos eventos `plugin_ui` chegaram: separa o desenho novo do mod do redesenho do app, para os campos.
    plugin_draws: u64,
    /// Últimos ids de aviso de mod (SSE `plugin_toast`) já mostrados; só os recentes voltam na reconexão.
    plugin_toasts_seen: std::collections::VecDeque<String>,
    /// Avisos de mod na tela, do mais antigo ao mais novo.
    plugin_toasts_shown: std::collections::VecDeque<SharedString>,
    recent: Option<Recent>,
    media: MediaCache<(SessionKey, Source)>,
    /// Miniaturas buscadas e decodificadas ao mesmo tempo: a grade da aba Mídia pede dezenas de uma vez, e a sessão
    /// desta máquina leria todos os arquivos inteiros juntos.
    media_fetches: Arc<tokio::sync::Semaphore>,
    /// Escala da janela no último desenho: a miniatura de outra máquina é pedida no tamanho da caixa em pixels da tela.
    display_scale: f32,
    // Miniatura que acabou de chegar: quando chegou e os quadros da revelação, até ela terminar.
    media_reveal: HashMap<(SessionKey, Source), (Instant, Option<Instant>, Vec<Arc<RenderImage>>)>,
    /// Páginas publicadas na conversa, pelo id da página.
    pages: page_card::Pages,
    full_images: viewer::FullImages,
    stats: Option<Stats>,
    side: side::Side,
    ports: ports_panel::Ports,
    #[cfg(not(target_os = "macos"))]
    browser_hosts: browser_host::Hosts,
    controls: controls::Controls,
    // Página de configurações aberta por cima da janela inteira; `None` é a janela da conversa.
    settings: Option<settings::Page>,
    settings_ui: settings::SettingsUi,
    // Abas: foco de cada aba pelo nome da sessão (setas andam entre elas) e a rolagem da faixa,
    // que traz a aba ativa para a vista quando a seleção muda.
    tab_focus: HashMap<String, FocusHandle>,
    tabs_scroll: ScrollHandle,
    tab_group_scroll: ScrollHandle,
    pending_tab_reveal: Option<sidebar::Target>,
    /// Aba-mãe com a janela das filhas aberta.
    tab_group_open: Option<sidebar::Target>,
    tab_reveal_scheduled: bool,
    tab_preview: Option<tab_preview::TabPreview>,
    /// Aba sob o mouse; a época descarta o abrir e o fechar adiados que o mouse já desfez.
    tab_hover: Option<sidebar::Target>,
    tab_hover_epoch: u64,
    /// Último movimento do mouse sobre a aba: a prévia só abre com ele parado.
    tab_hover_moved: Instant,
    tab_preview_seq: u64,
    /// A conversa principal guardada enquanto um clique ou tecla da prévia roda com a conversa dela no lugar.
    tab_preview_parked: Option<tab_preview::ConversationSlot>,
    /// A conversa no lugar é a da prévia (desenho ou evento dela).
    in_tab_preview: bool,
    /// Foto do papel de parede para o fundo da prévia no modo Janela, lida na primeira prévia.
    tab_preview_wallpaper: Option<Arc<RenderImage>>,
    tab_preview_wallpaper_loading: bool,
    appearance_note: Option<String>,
    // Por que o tema Desktop não está pintando com o papel de parede; `None` quando pinta ou não foi escolhido.
    desktop_note: Option<String>,
    // Pedidos numerados: resposta de pedido anterior ao último é descartada.
    palette_seq: u64,
    backdrop_seq: u64,
    backdrop_pending: bool,
    // Imagem do fundo na tela (arquivo escolhido ou papel de parede) e a assinatura dos bytes dela.
    backdrop: Option<(u64, Arc<RenderImage>)>,
    // Por que o fundo não desenha a imagem escolhida.
    backdrop_note: Option<String>,
    backdrop_busy: Option<backdrop::BackdropBusy>,
    grain: Arc<RenderImage>,
    device: device::Device,
    status_feed: status::StatusFeed,
    accounts: accounts::Accounts,
    resource_catalog: resource_catalog::CatalogPage,
    orchestration: orchestration::Orchestration,
    orq_history: Option<orq_history::History>,
    orq_history_serial: u64,
    central: central::Central,
    home_usage: home_usage::HomeUsage,
    // Conversas fechadas do modo Conversas; `reopen` é a aberta na área principal, que só vira sessão no Enviar.
    recents: recent::Recents,
    reopen: Option<recent::ArchiveEntry>,
    shortcuts: shortcuts::Shortcuts,
    keyboard: keyboard::Keyboard,
    session_picker: session_picker::SessionPicker,
    harness: harness::Harnesses,
    server_config: server_config::ServerConfig,
    compact_limit: compact_limit::CompactLimit,
    scheduled: scheduled::Scheduled,
    folders_page: project_folders_page::FoldersPage,
    worktree_settings: worktree_settings::WorktreeSettings,
    /// O player do PC desta máquina: cartão da barra cheia e popover do trilho e das abas.
    music: music::Music,
    limit_switch: limit_switch::LimitSwitchSettings,
    placement: placement::PlacementSettings,
    heavy_commands: heavy_commands::HeavyCommands,
    auto_hide: auto_hide::AutoHidePage,
    guests: guests::Guests,
    /// A entrada pela conta do Connect no cartão de conexão: conta, convidado e a liberação deste computador.
    sign_in: sign_in::SignIn,
    account: account_machines::AccountWatch,
    connect: connect::Connect,
    company: company::CompanySettings,
    webhooks: webhooks::WebhooksSettings,
    company_inbox: company_inbox::CompanyInbox,
    pair_access: pair_access::PairAccess,
    machines: machines::Machines,
    main_machine: main_machine::MainMachine,
    // Custos e Estatísticas de uso: página própria por cima da janela, fora das Configurações.
    costs: costs::Costs,
    worktrees: worktrees::Worktrees,
    reviews: reviews::Reviews,
    assistant: assistant::Assistant,
    own_assistant: own_assistant::OwnAssistant,
    mission: mission::Mission,
    memory_map: memory_map::MemoryMap,
    artifacts: artifacts::Artifacts,
    usage_stats: stats::UsageStats,
    // Paleta "Buscar conversas" (Ctrl+K).
    search: search::Search,
    topbar: topbar::TopBar,
    window_tray: window_tray::WindowTray,
    presence: presence::Presence,
    night: night::Night,
    client_telemetry: device::ClientTelemetry,
    system_notifications: SystemNotifications,
    computer: computer::Computer,
    whatsapp: whatsapp::WhatsApp,
    new_session: Option<Entity<create::NewSession>>,
    sidebar: sidebar::Sidebar,
    machine_moves: machine_move::Moves,
    machines_tray: machines_tray::Tray,
    terminal: Option<terminal::Panel>,
    terminal_serial: u64,
    // Busca do seletor de modelo quando a lista é longa.
    ctl_search: Entity<InputState>,
    act: activity::ActivityState,
    panes: panes::Panes,
    files: files::Files,
    tree: tree::Tree,
    find: find::Find,
    dossier: Option<Entity<baton::Dossier>>,
    /// Quando vimos o turno começar ao vivo; a sessão aberta já trabalhando conta do último envio.
    turn_seen: Option<Instant>,
    /// Envio entregue que o turno ainda não pegou: "Enviando…" segue até o estado virar trabalhando ou o prazo passar.
    sent_until: Option<(SessionKey, Instant)>,
    new_chat: Option<Entity<create::NewSession>>,
    /// A linha "Nova conversa" do topo da barra lateral, alcançável pelo Tab.
    new_chat_focus: FocusHandle,
    /// O menu aberto da tela sem sessão (máquina, pasta, modelo, conta, branch): a tela escreve; a camada da raiz lê.
    new_chat_folders: std::rc::Rc<std::cell::Cell<Option<create::Menu>>>,
    /// As escolhas da sessão nova do aceite de par aberto: as leituras dela voltam por `receive_create`.
    pair_new_chat: Option<WeakEntity<create::NewSession>>,
    /// A chegada da primeira mensagem da tela sem sessão (`landing.rs`).
    landing: Option<landing::Landing>,
    /// A mensagem mandada da tela sem sessão, mostrada como enviada até o transcript trazer a real (`landing.rs`).
    opening: Option<landing::Opening>,
    /// O que estava no campo da tela sem sessão no Enviar guardado, à espera da conta do Antigravity ou das opções.
    held_send: Option<NewChatSnapshot>,
    /// O painel direito do último quadro (conversa e largura), para ver quando ele abre ou fecha.
    side_seen: Option<(Option<SessionKey>, Option<f32>)>,
    /// O painel entrando ou saindo: quando começou, se está abrindo e a largura dele.
    side_slide: Option<(Instant, bool, f32)>,
    /// Linhas que chegaram com a conversa aberta, e quando: entram com o `fade-in` do kit, uma vez.
    arrived: HashMap<String, Instant>,
    /// Partes dos grupos da Árvore já vistas, e as que chegaram com o grupo na tela (quando começam a entrar).
    tree_parts: HashSet<String>,
    part_arrived: HashMap<String, Instant>,
    /// Grupo da Árvore: aberto no último quadro e quando isso mudou, para dobrar em vez de pular.
    tree_folds: HashMap<String, (bool, Option<Instant>)>,
    /// Alguma parte da Árvore animando no desenho da linha atual: a linha pede o próximo quadro.
    tree_motion: bool,
    active_token: String,
    ready_sessions: Option<Vec<SessionInfo>>,
    /// Todas as máquinas conhecidas, a ativa inclusive, e a lista ao vivo de cada outra.
    servers: Vec<servers::ServerEntry>,
    /// Por que o arquivo das máquinas não foi lido; enquanto houver motivo, nada é gravado por cima dele.
    saved_unread: Option<String>,
    /// Endereços que a pessoa adicionou e que responderam: só eles tiram do arquivo a entrada que não se leu.
    readded: HashSet<String>,
    remote: HashMap<String, servers::RemoteList>,
    remote_tasks: Vec<(bool, JoinHandle<()>)>,
    remote_gen: u64,
    /// Sobe quando a lista de máquinas muda: a tela sem sessão refaz o seletor dela.
    servers_rev: u64,
    /// Servidores de convite cujo compartilhamento acabou (chave `servers::norm`).
    invite_ended: HashSet<String>,
    /// Sessão aberta antes da troca do servidor ativo para a máquina dela: reabre quando a lista nova chegar.
    pending_open: Option<String>,
    /// Sessão de outra máquina clicada antes da lista dela chegar (chave `servers::norm`, nome).
    pending_remote: Option<(String, String)>,
    /// Pares externos lidos de cada servidor próprio (chave dele, par).
    external_pairs: Vec<(String, api::ExternalPairDto)>,
    /// Sessões de fora por máquina (`servers::norm`), refeito no `apply_external_pairs`: a barra o lê a cada quadro.
    outside_names: HashMap<String, HashSet<String>>,
    /// Sessões com par externo na última lista vista: a releitura dos pares só sai quando isto muda ou com `external_reread`.
    external_seen: Vec<(String, String, Vec<api::dto::PairExternalEntry>)>,
    /// Nada lido ainda, ou a última leitura falhou: a próxima lista relê mesmo igual.
    external_reread: bool,
    /// Attach já feitos ou em voo (endereço, token da entrada, token do par).
    attached: HashSet<(String, String, String)>,
    external_seq: u64,
    dictation: dictation::Dictation,
    voice: voice_ui::VoiceUi,
    player: player::Player,
    media_panel: media_panel::MediaPanel,
    connection_origin: Option<WeakFocusHandle>,
    /// Primeira abertura com o app Electron neste computador: a tela de conexão oferece trazer as configurações dele.
    electron_offer: bool,
    /// O assistente de instalação aberto: ocupa a janela inteira (`setup/`).
    setup: Option<Entity<setup::SetupWizard>>,
    /// O assistente fechado com o script ainda rodando: fica vivo (canal da senha, atualização suspensa), sem desenhar nem
    /// pegar teclado. Reabrir pelo menu o reaproveita.
    setup_hidden: Option<Entity<setup::SetupWizard>>,
    /// O cartão da entrada sem conexão salva: procurando ou o que achou neste computador.
    entry: Option<setup::Entry>,
    /// Por onde a pessoa saiu da primeira tela; o cartão aberto oferece voltar.
    welcome_door: Option<setup::Door>,
    /// O tour de primeiro uso, as dicas e o que já foi visto (`tour.json`).
    tour: crate::tour::Tour,
    tour_planner: crate::tour::steps::Planner,
    /// Lista, contas, ditado ou sessão aberta mudaram: o retrato do tour é refeito no próximo desenho, não a cada quadro.
    tour_dirty: bool,
    /// Rolagem da lista de sessões (barra e trilho): o passo do tour só aponta linha que está dentro dela.
    rows_scroll: ScrollHandle,
}

impl Drop for Hangar {
    fn drop(&mut self) {
        for task in [&self.list_task, &self.session_task, &self.history_task].into_iter().flatten().chain(self.remote_tasks.iter().map(|(_, task)| task)) { task.abort(); }
    }
}

/// Bloqueante: o daemon de notificação pode demorar. Chamar fora da thread da janela.
fn show_system_notification(title: &str, body: &str) {
    let mut notification = notify_rust::Notification::new();
    notification.appname("Hangar").icon("com.hangar.native").summary(title).body(body);
    // O servidor de notificação acha o ícone e o app pela entrada .desktop; Windows e macOS não têm a dica.
    #[cfg(all(unix, not(target_os = "macos")))]
    notification.hint(notify_rust::Hint::DesktopEntry("com.hangar.native".into()));
    if let Err(error) = notification.show() {
        eprintln!("notification: {error}");
    }
}

impl Hangar {
    pub fn new(runtime: Arc<Runtime>, appearance_error: Option<String>, crash: Option<crate::Crash>, links: async_channel::Receiver<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.set_global(links::Owner(cx.entity().downgrade()));
        let mut client_telemetry = device::ClientTelemetry::new(crash.as_ref());
        if let Some(crate::Crash { error, .. }) = crash {
            cx.defer_in(window, move |_, window, cx| {
                let desc = tr("crash_desc").replace("{error}", &error);
                chrome::confirm_alert(window, cx, tr("crash_title"), desc, tr("crash_copy"), ButtonVariant::Primary,
                    move |_, cx| { cx.write_to_clipboard(ClipboardItem::new_string(error.clone())); true });
            });
        }
        Self::watch_system(window, cx);
        Self::watch_dictation(window, cx);
        Self::watch_installed_update(window, cx);
        std::thread::spawn(|| sweep_private_copies(&private_copies_dir(), std::time::SystemTime::now()));
        let (tray_tx, tray_rx) = async_channel::unbounded::<crate::tray::TrayEvent>();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = tray_rx.recv().await {
                if this.update_in(cx, |this, window, cx| this.on_tray_event(event, window, cx)).is_err() { break; }
            }
        }).detach();
        cx.defer_in(window, |this, _, cx| this.sync_tray(cx));
        cx.defer_in(window, |this, _, cx| this.start_presence(cx));
        cx.defer_in(window, |this, window, cx| this.start_night(window, cx));
        cx.defer_in(window, |this, window, cx| this.start_own_assistant(window, cx));
        cx.defer_in(window, |this, window, cx| this.start_account_watch(window, cx));
        cx.defer_in(window, |this, _, cx| this.start_client_telemetry(cx));
        let tray_owner = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let Some(this) = tray_owner.upgrade() else { return true };
            if !this.read(cx).closes_to_tray() {
                this.update(cx, |this, cx| this.close_all_detached_browsers(cx));
                return true;
            }
            this.update(cx, |this, cx| this.hide_to_tray(window, cx));
            false
        });
        // Link `hangar://` desta ou de outra execução: o retorno do login vai ao servidor dele, o resto abre o diálogo
        // preenchido; a janela vem para a frente. Cada link entra por um update novo, nunca de dentro de outro update do
        // Hangar (reentrar dá pânico no GPUI).
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(link) = links.recv().await {
                let alive = this.update_in(cx, |this, window, cx| {
                    // Link sem destino conhecido fica no log, sem o resto da URL, e não tira o app da bandeja (uma página poderia
                    // mandá-lo a cada segundo).
                    if link.is_empty() {
                        this.show_from_tray(window, cx);
                    } else if oauth_callback::is_callback(&link) {
                        this.show_from_tray(window, cx);
                        this.finish_oauth_link(&link, window, cx);
                    } else if invite::opens_invite_dialog(&link) {
                        this.show_from_tray(window, cx);
                        this.open_invite_dialog(Some(link), window, cx);
                    } else if own_assistant::is_talk_link(&link) && this.own_assistant_active() {
                        this.show_from_tray(window, cx);
                        this.assistant_talk(window, cx);
                    } else {
                        crate::log_line(&format!("links: {} sem destino no app", link.split(['?', '#']).next().unwrap_or("")));
                    }
                });
                if alive.is_err() { break; }
            }
        }).detach();
        // Prazo do cache de prompt no compositor: mostra minutos, então 20 s bastam; só a faixa de baixo redesenha.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(20)).await;
            let alive = this.update(cx, |this, cx| {
                if !this.window_tray.hidden && this.selected.is_some() && crate::chat::last_cache(&this.chat.events).is_some() { this.redraw(panes::Area::Bottom, cx); }
            });
            if alive.is_err() { break; }
        }).detach();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(connect::POLL_EVERY).await;
            if this.update(cx, |this, cx| this.connect_tick(cx)).is_err() { break; }
        }).detach();
        // O aviso de servidor desatualizado mora na barra desta view e vem do estado do atualizador.
        if let Some(updater) = cx.try_global::<crate::update::Handle>().map(|handle| handle.0.clone()) {
            cx.observe(&updater, |this, updater, cx| {
                let (busy, step) = { let updater = updater.read(cx); (updater.is_busy(), updater.page_step()) };
                this.updater_moved(busy, step, cx);
                cx.notify();
            }).detach();
        }
        let (stored, saved_unread) = match servers::read_saved() {
            Ok(stored) => (stored, None),
            Err(reason) => (servers::SavedMachines { servers: Some(Vec::new()), ..Default::default() }, Some(reason)),
        };
        if let Some(reason) = &saved_unread {
            crate::log_line(&format!("máquinas salvas não lidas; nada é gravado por cima: {reason}"));
            cx.defer_in(window, |this: &mut Self, window, cx| this.retry_saved_machines(window, cx));
        }
        let unread = servers::unread_notes(&stored.unread);
        cx.defer_in(window, move |_: &mut Self, window, cx| servers::show_unread(unread, window, cx));
        let saved = stored.active;
        // Entrada (spec "Entrada"): sem conexão salva, procura um Hangar neste computador antes do cartão; o assistente que
        // estava rodando reabre onde parou.
        let resume = setup::saved_run();
        let probe = saved.is_none() && resume.is_none() && !setup::demo() && setup::supported();
        // O assistente aberto cobre a lista: a primeira lista que chegar não é a tela que a pessoa vê.
        if resume.is_some() || setup::demo() || setup::interrupted_fix() { client_telemetry.take_app_ready(false); }
        match resume {
            Some(state) => cx.defer_in(window, move |this: &mut Self, window, cx| {
                setup::opening_at_launch();
                this.open_setup(setup::Origin::Resume(state), window, cx)
            }),
            None if setup::demo() => cx.defer_in(window, |this: &mut Self, window, cx| this.open_setup(setup::Origin::Menu, window, cx)),
            // Conserto do agente sem desfazer: o assistente abre e a recuperação dele devolve a pasta, com aviso.
            None if setup::interrupted_fix() => cx.defer_in(window, |this: &mut Self, window, cx| {
                setup::opening_at_launch();
                this.open_setup(setup::Origin::Menu, window, cx)
            }),
            None if probe => cx.defer_in(window, |this: &mut Self, window, cx| this.start_entry(window, cx)),
            None => {}
        }
        // Primeira abertura com a lista: as máquinas do app Electron entram sozinhas, como a conexão dele já entrava.
        let (mut known_servers, adopt) = match stored.servers { Some(list) => (list, false), None => (Vec::new(), true) };
        if adopt { cx.defer_in(window, |this: &mut Self, window, cx| this.adopt_electron_servers(window, cx)); }
        if let Some(active) = &saved { servers::include_active(&mut known_servers, active); }
        let (saved_address, saved_token) = saved.clone().unwrap_or_else(|| ("http://127.0.0.1:8765".into(), String::new()));
        let address = cx.new(|cx| InputState::new(window, cx).default_value(saved_address).placeholder(tr("server")));
        let token = cx.new(|cx| InputState::new(window, cx).masked(true).default_value(saved_token).placeholder(tr("token")));
        if saved.is_some() { cx.defer_in(window, |this: &mut Self, window, cx| this.connect(window, cx)); }
        // Sem conexão salva, a primeira lista espera a pessoa digitar: não é tempo do app.
        else { client_telemetry.take_app_ready(false); }
        // A imagem escolhida abre sem depender de conexão; o papel de parede em Vidro vem ao conectar.
        cx.defer_in(window, |this: &mut Self, window, cx| this.refresh_backdrop(window, cx));
        let connection_focus = cx.focus_handle();
        // O cursor do campo só para de piscar ao perder o foco: foco num campo que nunca aparece o deixa piscando para sempre.
        // Com conexão salva o diálogo não abre; o `connect` que falhar põe o foco aqui.
        if saved.is_none() && !probe { address.update(cx, |input, cx| input.focus(window, cx)); }
        let composer = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 10).submit_on_enter(true));
        let input_subscription = cx.subscribe_in(&composer, window, |this, _, event, window, cx| this.composer_event(event, window, cx));
        cx.observe(&composer, |this, _, cx| this.refresh_mention(cx)).detach();
        cx.bind_keys([KeyBinding::new("tab", NoAction, Some("Terminal")),
            KeyBinding::new("shift-tab", NoAction, Some("Terminal")),
            KeyBinding::new("ctrl-c", NoAction, Some("Terminal")),
            // Tab dentro da página navega os campos dela, não o foco do app.
            KeyBinding::new("tab", NoAction, Some("BrowserPage")),
            KeyBinding::new("shift-tab", NoAction, Some("BrowserPage")),
            KeyBinding::new("tab", NoAction, Some("PageFullscreen")),
            KeyBinding::new("shift-tab", NoAction, Some("PageFullscreen")),
            // Num campo de texto o Ctrl+W apaga a palavra, como no readline; fechar sessão fica fora dele.
            KeyBinding::new("ctrl-w", gpui_kit::base::input::DeleteToPreviousWordStart, Some("Input"))]);
        let settings_ui = settings::SettingsUi::new(window, cx);
        let root_focus = cx.focus_handle();
        cx.on_focus_lost(window, |this: &mut Self, window, cx| this.machines_focus_lost(window, cx)).detach();
        let command_search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("commands_search")));
        // A busca mora no painel de comandos, sobre o compositor.
        cx.subscribe(&command_search, |this, _, _: &InputEvent, cx| this.redraw(panes::Area::Bottom, cx)).detach();
        let (tx, rx) = async_channel::bounded::<Envelope>(256);
        let learned = tx.clone();
        api::route::on_learned(format!("Hangar desktop {}", invite::device_label()), move |address, learned_route| {
            let envelope = Envelope { connection: 0, selection: None, payload: Payload::Route(address, learned_route) };
            // Direto mantém a ordem com o 401 que vem atrás; com a fila cheia, espera vaga: a recusa do Connect não pode
            // se perder, senão a próxima abertura manda a credencial revogada de novo.
            if let Err(async_channel::TrySendError::Full(envelope)) = learned.try_send(envelope) {
                let learned = learned.clone();
                match tokio::runtime::Handle::try_current() {
                    Ok(runtime) => { runtime.spawn(async move { let _ = learned.send(envelope).await; }); }
                    // Fora do runtime pode ser a própria thread que esvazia a fila: espera em outra.
                    Err(_) => { std::thread::spawn(move || { let _ = learned.send_blocking(envelope); }); }
                }
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(envelope) = rx.recv().await {
                if this.update_in(cx, |this, window, cx| this.receive(envelope, window, cx)).is_err() { break; }
            }
        }).detach();
        #[cfg(debug_assertions)]
        if let Ok(name) = std::env::var("HANGAR_NATIVE_PREVIEW") {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    // O cartão de conexão é pintado por cima dos diálogos, mesmo quando abre antes da prévia.
                    this.connection_dialog = false;
                    cx.notify();
                    match name.as_str() {
                        "update-confirm" => crate::update::confirm::open_preview(false, window, cx),
                        "whats-new" => crate::update::confirm::open_preview(true, window, cx),
                        "telemetry-notice" => machines::telemetry_notice::open_preview(window, cx),
                        "machine-move" => this.machine_move_preview(window, cx),
                        n if n.starts_with("main-machine-") => this.main_machine_preview(n, window, cx),
                        n if n.starts_with("outside-apps-") => this.outside_apps_preview(n, window, cx),
                        "company-pair" => this.company_pair_preview(None, window, cx),
                        "company-pair-folder" => this.company_pair_preview(Some(create::Menu::Folder), window, cx),
                        "company-pair-model" => this.company_pair_preview(Some(create::Menu::Model), window, cx),
                        n if n.starts_with("status-page") || n.starts_with("health-popover") => this.status_preview(n, window, cx),
                        "tour" | "tour-new" => this.tour_preview(&name, cx),
                        "assistant-suggestion" => this.assistant_suggestion_preview(window, cx),
                        n if n.starts_with("assistant-cards") => this.assistant_cards_preview(n, window, cx),
                        "assistant-done" => this.assistant_done_preview(window, cx),
                        n if n.starts_with("computer-run") => computer_run::open_preview(n, window, cx),
                        "assistant-mention-popup" => this.assistant_mention_preview(false, window, cx),
                        "assistant-mention-chips" => this.assistant_mention_preview(true, window, cx),
                        "assistant-mention-peek" => this.assistant_mention_peek_preview(window, cx),
                        "assistant-mention-demo" => this.assistant_mention_demo_preview(window, cx),
                        "session-mention-popup" => this.session_mention_preview(window, cx),
                        _ => crate::news::open_preview(name, window, cx),
                    }
                });
            }).detach();
        }
        #[cfg(not(target_os = "macos"))]
        {
            // A pasta de preparo dos downloads deste processo não fica vazia na Downloads da pessoa.
            App::on_app_quit(cx, |_| { crate::browser::downloads::remove_own_staging(); async {} }).detach();
            #[cfg(target_os = "linux")]
            App::on_app_quit(cx, |_| { crate::browser::Engine::drop_pages_idle(); async {} }).detach();
            let (requests, received) = async_channel::unbounded::<crate::browser::server::Request>();
            match crate::browser::server::start(&runtime, requests) {
                Ok(_) => {
                    // Registro que sobra de app fechado parece app reiniciando, e o agente nunca vai ao de outra máquina.
                    App::on_app_quit(cx, |_| { crate::browser::server::forget_own(); async {} }).detach();
                    cx.spawn_in(window, async move |this, cx| {
                        while let Ok(request) = received.recv().await {
                            if this.update_in(cx, |this, window, cx| this.dispatch_preview(request, window, cx)).is_err() { break; }
                        }
                    }).detach()
                }
                Err(e) => eprintln!("[nav] servidor do hangar-preview nao subiu: {e}"),
            }
        }
        let list_state = ListState::new(0, ListAlignment::Bottom, px(300.));
        Self::watch_user_scroll(&list_state, cx);
        let sidebar = sidebar::Sidebar::new(window, cx);
        let machines_tray = machines_tray::Tray::new(cx);
        let panes = panes::Panes::new(cx);
        let owner = window.window_handle();
        let weak = cx.weak_entity();
        let keyboard_subscription = cx.intercept_keystrokes(move |stroke, window, cx| {
            if window.window_handle().window_id() != owner.window_id() { return; }
            let Some(event) = window.current_key_down_event().cloned() else { return; };
            if event.keystroke != stroke.keystroke { return; }
            let _ = weak.update(cx, |this, cx| {
                let enter = event.keystroke.key == "enter";
                // Só o Enter do compositor conta: o soltar da tecla num diálogo não chega aqui, e a marca ficaria presa.
                let down = enter && cx.compositor_name() == "X11" && this.composer.focus_handle(cx).is_focused(window);
                let was_down = std::mem::replace(&mut this.enter_down, down);
                if enter { this.enter_repeat = event.is_held || down && was_down; }
                // Com o assistente aberto, os atalhos da conversa (Ctrl+número, Esc da sessão) não valem.
                if this.setup.is_some() { return; }
                let root_key = this.new_session.clone().is_some_and(|dialog| dialog.update(cx, |dialog, cx| dialog.root_key_down(&event, window, cx)));
                if root_key || (event.keystroke.key == "escape" && (this.close_plan_review(window, cx) || this.keyboard_escape(window, cx)))
                    || this.keyboard_key_down(&event, window, cx) || this.session_number_key(&event, window, cx) {
                    cx.stop_propagation();
                }
            });
        });
        Self {
            runtime, tx, api: None, server: None, connection: 0, selection: 0, revision: 0, sessions: Vec::new(), local_dirs: HashMap::new(), selected: None, open_api: None,
            chat: Chat::default(), list_task: None, session_task: None, history_task: None,
            address, token, unsaved_connection: None, connection_focus, root_focus, composer, composer_placeholder: String::new(), _input_subscription: input_subscription, _keyboard_subscription: keyboard_subscription,
            connection_dialog: true, list_online: false, chat_online: false, loading: false, history_started: false,
            history_installed: false, replace_on_history: false, replace_retry: 0, stream_caught_up: false, hold_expired: false, held_history: None, pending_chat: Vec::new(),
            history_limit: 400, has_older: false, history_fallback: None, revalidate_after_online: false, etag: None, tail_etag: None, history_req_id: 0, cached_bytes: None, sse_cursor: None, session_cache: session_cache::SessionCache::default(), error: None, list_error: None, list_down_since: None,
            delivery: DeliveryTracker::default(), owner_ask_answered: HashMap::new(), owner_ask_armed: None, owner_ask_typed: HashMap::new(), enter_repeat: false, enter_down: false, stopping: HashSet::new(), stop_feedback: HashMap::new(), drafts: HashMap::new(), input_history: HashMap::new(),
            flight: InFlight::default(), action_feedback: HashMap::new(), jev_note_at: HashMap::new(), file_cards: HashMap::new(), downloads: Default::default(), queue: Default::default(), send_flight: None, local_send: None, local_queue: None, idle_sends: Vec::new(), send_landed: Vec::new(),
            note_slide: Default::default(), note_last: None, flight_places: Default::default(), live_terms: Vec::new(), keyring: HashMap::new(), login_expiring: HashMap::new(), login_expiring_redraw: None, vault: HashMap::new(), integrations: HashMap::new(), ext_floats: HashMap::new(), ext_float_ui: Default::default(), whatsapp_outbox: HashMap::new(), vault_page: None, api_keys: Default::default(), integrations_page: None, plugins_page: None, outside_apps_page: None, outside_strays: None, guide: Default::default(), rename_suggest: Default::default(), session_description: Default::default(), tags: HashMap::new(), notice_ignores: HashMap::new(), hide_children: Default::default(), work_reviews: HashMap::new(), work_review: Default::default(), visual: Default::default(), notice_acted: HashMap::new(), question_open: None, question_card: None,
            hangar_open: false, health_open: false, hangar_focus: cx.focus_handle(), hangar_error: None, live_clock: None, ask_form: AskForm::default(), ask_drafts: HashMap::new(), plans_dismissed: HashSet::new(), answered_tools: HashSet::new(), answering: HashMap::new(), ask_scroll: Default::default(), question_dock: HashMap::new(), question_dock_declined: HashMap::new(), member_asks: HashMap::new(), own_question_context: None, plan_scroll: Default::default(), plan_view: None,
            plan_review: Default::default(),
            list_state, rail_hover: None, rail_rows: Vec::new(), follow: Default::default(), row_ids: Vec::new(), row_signatures: Vec::new(), conversation: Default::default(), open_subagents: None, row_assets: Vec::new(), expanded: HashSet::new(), capsule_filters: HashMap::new(), capsule_scrolls: HashMap::new(), computer_runs: HashMap::new(), kept_expanded: HashMap::new(), kept_capsule_filters: HashMap::new(), kept_group_anchors: HashMap::new(), group_anchors: HashMap::new(), orq_days: HashSet::new(),
            table_column: HashMap::new(), tables: HashMap::new(), last_message: None, lettered_picks: HashMap::new(), sent_picks: HashMap::new(), lettered_send_empty: true, composer_empty: true, post_connect: PostConnectGate::default(), deferred_session: DeferredSessionWork::default(), live_clear_epoch: 0, rich: HashMap::new(), prepared: HashMap::new(), cites: CiteCheck::default(), render_tick: 0, rich_frame: 0,
            preview_drop_epoch: 0, preview_drop_scheduled: false,
            visible_preview: Preview::default(), preview_cache: PreviewSource::default(), preview_tick_epoch: 0, preview_tick_scheduled: false,
            preview_last_tick: None, preview_carry: 0., preview_deadline: None,
            attachments: HashMap::new(), quotes: Default::default(), mermaid: Default::default(), attach_seq: 0, uploading: HashMap::new(), commands: HashMap::new(), commands_latest: HashMap::new(), commands_seq: 0,
            plugin_question_seen: None,
            suggest_pick: 0, new_chat_commands_seen: None, slash_open: false, suggest_dismissed: None, command_panel: false, context_card: false, command_search, confirm: None, confirm_no_ask: false,
            mention: Default::default(),
            agent_models: HashMap::new(),
            tag_hover: None,
            mention_peek: None,
            terminal_suggestion: String::new(), plugin_band: Value::Null, bar_tucked: false, plugin_tasks: Vec::new(), plugin_context_cards: Vec::new(), plugin_expanded: None, plugin_pane_trees: HashMap::new(), plugin_panes: Vec::new(), plugin_shown: None, plugin_columns: None, plugin_source: None, plugin_caps: Vec::new(), plugin_local_tab: None, plugin_external_tab: None, plugin_presentations: HashMap::new(), footer_drawer: HashMap::new(), footer_drawer_preview: footer_bar::FooterDrawer::None, footer_dock_hash: 0, tasks_in_footer: true, linked_children_open: HashSet::new(), linked: Default::default(), coord_float: Default::default(), plugin_body_scrolls: HashMap::new(), plugin_question_focus: cx.focus_handle(), plugin_tabs_scroll: ScrollHandle::new(), plugin_tabs_seen: None, plugin_tabs_waits: 0, plugin_hovered: HashSet::new(), plugin_open_steps: HashSet::new(), plugin_fields: HashMap::new(), plugin_draws: 0, plugin_toasts_seen: Default::default(), plugin_toasts_shown: Default::default(), recent: None, media: MediaCache::new(), media_fetches: Arc::new(tokio::sync::Semaphore::new(6)), display_scale: 1., media_reveal: HashMap::new(), pages: page_card::Pages::new(window.window_handle()), full_images: viewer::full_images(), stats: None,
            side: side::Side::default(), ports: Default::default(),
            #[cfg(not(target_os = "macos"))]
            browser_hosts: Default::default(),
            controls: controls::Controls::default(),
            settings: None, settings_ui, tab_focus: HashMap::new(), tabs_scroll: ScrollHandle::new(), tab_group_scroll: ScrollHandle::new(), pending_tab_reveal: None, tab_group_open: None, tab_reveal_scheduled: false,
            tab_preview: None, tab_hover: None, tab_hover_epoch: 0, tab_hover_moved: Instant::now(), tab_preview_seq: 0, tab_preview_parked: None, in_tab_preview: false,
            tab_preview_wallpaper: None, tab_preview_wallpaper_loading: false,
            appearance_note: appearance_error.map(|error| tr("settings_not_loaded").replace("{error}", &error)),
            desktop_note: None,
            palette_seq: 0, backdrop_seq: 0, backdrop_pending: false, backdrop: None, backdrop_note: None, backdrop_busy: None, grain: crate::media::grain(),
            device: device::Device::new(window, cx), status_feed: Default::default(), accounts: accounts::Accounts::default(), resource_catalog: Default::default(), orchestration: orchestration::Orchestration::default(), orq_history: None, orq_history_serial: 0, central: Default::default(), home_usage: Default::default(), recents: Default::default(), reopen: None, shortcuts: shortcuts::Shortcuts::default(),
            folders_page: project_folders_page::FoldersPage::default(), worktree_settings: worktree_settings::WorktreeSettings::default(), music: Default::default(), limit_switch: Default::default(), company: Default::default(), company_inbox: Default::default(), webhooks: Default::default(), pair_access: Default::default(), placement: Default::default(), heavy_commands: Default::default(), auto_hide: Default::default(),
            server_config: server_config::ServerConfig::default(), compact_limit: Default::default(), scheduled: scheduled::Scheduled::default(), harness: harness::Harnesses::default(), guests: guests::Guests::default(), sign_in: sign_in::SignIn::default(), account: Default::default(), connect: connect::Connect::default(), machines: machines::Machines::default(), main_machine: Default::default(),
            costs: Default::default(), worktrees: Default::default(), reviews: Default::default(), assistant: Default::default(), own_assistant: Default::default(), mission: Default::default(), memory_map: Default::default(), artifacts: Default::default(), usage_stats: Default::default(), search: Default::default(), topbar: Default::default(), computer: computer::Computer::default(), whatsapp: whatsapp::WhatsApp::default(), new_session: None, sidebar, machines_tray,
            terminal: None, terminal_serial: 0,
            system_notifications: SystemNotifications::default(),
            window_tray: window_tray::WindowTray::new(tray_tx), presence: Default::default(), night: Default::default(), client_telemetry,
            act: activity::ActivityState::new(cx), files: files::Files::new(window, cx), keyboard: keyboard::Keyboard::new(window, cx), session_picker: Default::default(),
            tree: tree::Tree::new(window, cx), find: find::Find::new(window, cx), ctl_search: controls::search_field(window, cx), panes, dossier: None, turn_seen: None, sent_until: None,
            new_chat: None, new_chat_focus: cx.focus_handle().tab_stop(true),
            new_chat_folders: Default::default(), pair_new_chat: None, landing: None, opening: None, held_send: None, side_seen: None, side_slide: None, arrived: HashMap::new(), tree_parts: HashSet::new(), part_arrived: HashMap::new(), tree_folds: HashMap::new(), tree_motion: false, active_token: String::new(), ready_sessions: None,
            machine_moves: Default::default(), servers: known_servers, saved_unread, readded: HashSet::new(), remote: HashMap::new(), remote_tasks: Vec::new(), remote_gen: 0, servers_rev: 0, invite_ended: HashSet::new(), pending_open: None, pending_remote: None,
            external_pairs: Vec::new(), outside_names: HashMap::new(), external_seen: Vec::new(), external_reread: true, attached: HashSet::new(), external_seq: 0,
            dictation: Default::default(),
            voice: voice_ui::VoiceUi { a11y_dump: Self::watch_a11y_dump(window, cx), ..Default::default() },
            player: Default::default(),
            media_panel: Default::default(),
            connection_origin: None,
            electron_offer: saved.is_none() && crate::electron::exists(),
            setup: None,
            setup_hidden: None,
            entry: probe.then_some(setup::Entry::Probing), welcome_door: None,
            tour: Self::load_tour(),
            tour_planner: Default::default(),
            tour_dirty: true,
            rows_scroll: ScrollHandle::new(),
        }
    }

    /// Automático acompanha a preferência do sistema; o Desktop relê a paleta quando a janela volta ao foco.
    fn watch_system(window: &mut Window, cx: &mut Context<Self>) {
        theme::set_system_dark(matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark));
        theme::sync_kit(Some(window), cx);
        popup::install_kit_surface(cx);
        cx.observe_window_appearance(window, |this, window, cx| {
            let was_dark = theme::is_dark();
            theme::set_system_dark(matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark));
            theme::sync_kit(Some(window), cx);
            if theme::is_dark() != was_dark { this.restyle_conversation(cx); }
            this.sync_sliders(window, cx);
            cx.notify();
        }).detach();
        chrome::set_window_active(window.is_window_active() || gallery_motion());
        let software_gpu = window.gpu_specs().is_some_and(|gpu| gpu.is_software_emulated);
        chrome::set_software_gpu(software_gpu);
        // VM Windows com renderizador por software (WARP) costuma herdar ClientAreaAnimation=0 de sessões RDP anteriores.
        #[cfg(target_os = "windows")]
        if software_gpu && cx.reduce_motion() && std::env::var_os("HANGAR_NATIVE_REDUCE_MOTION").is_none() {
            crate::log_line("windows: VM/WARP com reduce_motion do sistema; animações reativadas");
            gpui_kit::base::set_reduce_motion_preference(gpui_kit::base::ReduceMotionPreference::Allow, cx);
        }
        cx.observe_window_activation(window, |this, window, cx| {
            let active = window.is_window_active();
            chrome::set_window_active(active || gallery_motion());
            // Redesenha áreas em cache para pausar/retomar animações `.repeat()` na troca de foco.
            if !cx.reduce_motion() {
                this.redraw(panes::Area::Side, cx);
                this.redraw(panes::Area::Conversation, cx);
                if this.settings.is_some() { cx.notify(); }
            }
            if !active {
                this.enter_down = false;
                this.cancel_session_numbers(cx);
                let editing = this.keyboard.is_editing();
                this.keyboard.cancel_edit();
                if editing { cx.notify(); }
                return;
            }
            this.refresh_desktop_palette(cx);
            this.assistant_back_in_sight(cx);
            this.recheck_new_chat_agy(false, cx);
            // Página do navegador escondida por um diálogo que levou outra janela à frente: sem foco não há quadro, e é
            // no quadro que ela volta ao lugar. A volta do foco pede esse quadro.
            if !this.side.browsers.is_empty() { cx.notify(); }
            // O papel de parede muda fora da janela; a volta do foco é quando repintar importa.
            let a = appearance::get();
            if a.background == appearance::Background::Desktop && a.wallpaper == appearance::Wallpaper::Glass { this.refresh_backdrop(window, cx); }
        }).detach();
    }

    /// Pede a paleta do papel de parede quando o tema é Desktop. Sem conexão, diz isso e desenha como Automático.
    pub(super) fn refresh_desktop_palette(&mut self, cx: &mut Context<Self>) {
        if appearance::get().theme != appearance::ThemeMode::Desktop { self.desktop_note = None; return; }
        let Some(api) = self.desktop_api() else {
            self.desktop_note = Some(tr("settings_desktop_offline"));
            cx.notify();
            return;
        };
        self.palette_seq += 1;
        let (tx, connection, seq) = (self.tx.clone(), self.connection, self.palette_seq);
        self.runtime.spawn(async move {
            let result = api.desktop_palette().await;
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::DesktopPalette(seq, result) }).await;
        });
    }

    fn receive_desktop_palette(&mut self, seq: u64, result: Result<Value, Failure>, window: &mut Window, cx: &mut Context<Self>) {
        // Um pedido mais novo já saiu (outro foco, outro clique): esta resposta pintaria a paleta anterior.
        if seq != self.palette_seq { return; }
        let parsed = result.map_err(|error| match error.status {
            Some(403) => tr("settings_desktop_remote"),
            Some(404) => tr("settings_desktop_missing"),
            _ => Self::failure(&error),
        }).and_then(|value| {
            let dark = value.get("escuro").and_then(Value::as_bool).unwrap_or(true);
            let colors = value.get("cores");
            theme::from_desktop(dark, |name| colors?.get(name)?.as_str()?.strip_prefix('#')
                .and_then(|h| u32::from_str_radix(h, 16).ok()))
                .ok_or_else(|| tr("invalid_response"))
        });
        // Tema trocado enquanto a resposta vinha: ela não vale mais.
        if appearance::get().theme != appearance::ThemeMode::Desktop { return; }
        let note = parsed.as_ref().err().cloned();
        // Aviso fora das configurações só quando o motivo muda: a releitura a cada foco não repete a notificação.
        if let Some(reason) = note.as_ref().filter(|reason| self.desktop_note.as_ref() != Some(*reason)) {
            window.push_notification(Notification::warning(tr("settings_desktop_failed").replace("{reason}", reason)), cx);
        }
        self.desktop_note = note;
        let changed = theme::set_desktop(parsed.ok());
        theme::sync_kit(Some(window), cx);
        if changed { self.restyle_conversation(cx); }
        self.sync_sliders(window, cx);
        cx.notify();
    }

    /// Nome curto do servidor conectado (endereço sem o esquema), para a lista e as configurações.
    fn server_label(&self, cx: &App) -> String {
        let address = self.address.read(cx).value().to_string();
        if let Some(entry) = self.server_entry(&servers::norm(&address))
            && !entry.label.is_empty() && (servers::is_this_computer(&address) || entry.label != servers::default_label(&address)) { return entry.label.clone(); }
        let host = address.trim_start_matches("http://").trim_start_matches("https://").trim_end_matches('/');
        if host.is_empty() { tr("connection") } else { host.to_owned() }
    }

    /// Máquina da sessão aberta: a de outra máquina pelo nome da entrada dela, ou o host.
    fn session_label(&self, cx: &App) -> String {
        let Some(key) = self.open_key() else { return self.server_label(cx) };
        match self.server_entry(&key) {
            Some(entry) if !entry.label.is_empty() => entry.label.clone(),
            _ => key.trim_start_matches("http://").trim_start_matches("https://").to_owned(),
        }
    }

    /// Texto da última resposta do agente na conversa aberta, para o atalho de copiar.
    fn last_reply(&self) -> Option<String> {
        self.chat.events.iter().rev().find(|e| e.kind == "assistant_msg").map(|e| e.body())
    }

    pub(crate) fn failure(error: &Failure) -> String {
        match error.status {
            // Rota fora da sessão do convite não é login perdido: o convidado segue autenticado.
            Some(403) if error.detail == "erro_fora_do_convite" => tr_shared("erro_fora_do_convite", &[]),
            Some(409) if error.detail == "erro_sessao_orq" => tr_shared("erro_sessao_orq", &[]),
            Some(401 | 403) => tr("auth_error"), Some(410) => tr_shared("convite_encerrado", &[]), Some(429) => tr("rate_limited"),
            _ if error.uncertain => tr("delivery_uncertain"),
            _ => tr(&error.detail),
        }
    }

    // Leitura de arquivo: 403/404 é a política de caminho do backend, e o motivo dele é o que se mostra.
    fn fetch_failure(error: &Failure) -> String {
        if error.detail.starts_with("erro_arq_") {
            if let Some(message) = crate::i18n::tr_web(&error.detail, &HashMap::new()) { return message; }
        }
        match error.status { Some(401) => tr("auth_error"), Some(_) => tr(&error.detail), None => Self::setting_failure(error) }
    }

    /// Gravação de configuração que ficou sem resposta (tempo esgotado, conexão recusada): a frase do web para queda de rede. O texto de
    /// entrega incerta é do envio de mensagens.
    fn setting_failure(error: &Failure) -> String {
        if error.status.is_none() && error.uncertain { tr("connection_failed") } else { Self::failure(error) }
    }

    /// Falha numa rota de mod. Recusa com código `erro_mod_*` que o app traduz (o mesmo critério do `failure_detail`) vale
    /// em qualquer status, inclusive o 503 do dono único (`erro_mod_guarda_indisponivel`): o `detail` já é a frase dela.
    /// Sem esse código, sem resposta ou 5xx é a frase `generic` do app, e a recusa (4xx) diz o motivo dela.
    fn plugin_failure(error: &Failure, generic: impl FnOnce() -> String) -> String {
        let known = error.code.as_deref()
            .is_some_and(|code| code.starts_with("erro_mod_") && crate::i18n::tr_web(code, &HashMap::new()).is_some());
        if known { error.detail.clone() }
        else if error.status.is_none_or(|status| status >= 500) { generic() }
        else { Self::failure(error) }
    }

    /// Clique num botão de mod: sem resposta ou 5xx não é entrega de mensagem, e a frase de reenviar enganaria.
    fn press_failure(error: &Failure) -> String {
        Self::plugin_failure(error, || tr_shared("plugin_clique_falhou", &[]))
    }

    /// Aviso de falha de uma ação de mod; um novo substitui o anterior (`PluginFailure`).
    fn notify_plugin_failure(text: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = text { window.push_notification(Notification::warning(text).id::<PluginFailure>(), cx); }
    }

    /// Digitação num campo de mod que não chegou: a frase genérica é a mesma do web.
    fn input_failure(error: &Failure) -> String {
        Self::plugin_failure(error, || tr_shared("plugin_input_falhou", &[]))
    }

    /// Troca de aba recusada. Servidor sem a rota (404 ou 405) é servidor antigo, não erro: a troca local já valeu. A frase
    /// genérica é a da troca de aba do web.
    fn show_failure(error: &Failure) -> Option<String> {
        if matches!(error.status, Some(404 | 405)) { return None; }
        Some(Self::plugin_failure(error, || tr_shared("plugin_aba_falhou", &[])))
    }

    fn selected_key(&self) -> Option<SessionKey> {
        SessionKey::for_open_chat(&self.session_server()?, self.selected.as_ref()?)
    }

    /// Conexão da máquina da sessão aberta; sem sessão de outra máquina, a do servidor ativo.
    /// Alguma página ocupa a janela (Configurações fora do modo ao vivo, Custos, Worktrees, Revisões, Mission Control, modo noite).
    pub(super) fn page_open(&self) -> bool {
        self.settings.is_some() && !self.settings_live() || self.work_page_open() || self.mission.open || self.assistant.open
    }

    /// Custos, Worktrees, Revisões, modo noite ou o mapa da memória no lugar da conversa.
    pub(super) fn work_page_open(&self) -> bool {
        self.other_work_page_open() || self.own_assistant.open
    }

    /// As de cima menos a aba do assistente próprio, que sai quando uma delas entra.
    pub(super) fn other_work_page_open(&self) -> bool {
        self.costs.view.is_some() || self.worktrees.view.is_some() || self.reviews.view.is_some() || self.night_page_open() || self.memory_map.open
    }

    pub(super) fn session_api(&self) -> Option<Api> { self.open_api.clone().or_else(|| self.api.clone()) }

    pub(super) fn session_server(&self) -> Option<String> { self.open_api.as_ref().map(Api::identity).or_else(|| self.server.clone()) }

    /// Conexão de quem guarda `key`. Os anexos da tela sem sessão e da Central ficam numa chave sem máquina: usam a
    /// conexão ativa.
    pub(super) fn attachment_api(&self, key: &SessionKey) -> Option<Api> {
        if *key == assistant::assistant_key() { return self.assistant_api(); }
        if *key == create::new_chat_key() { self.api.clone() } else { self.api_for(&key.server) }
    }

    /// Conexão de `server` se ela ainda está aberta; `None` quando a sessão trocou de máquina no meio.
    pub(super) fn api_for(&self, server: &str) -> Option<Api> {
        if self.server.as_deref() == Some(server) { return self.api.clone(); }
        self.open_api.clone().filter(|api| api.identity() == server)
    }

    /// Dono do que sobrevive a reabrir a mesma sessão (terminal, arquivos, ditado): `selection` muda até no clique na própria aba.
    /// A máquina entra porque `connection` não muda ao abrir sessão de outra, e o nome pode se repetir entre elas.
    pub(super) fn session_owner(&self) -> Option<SessionOwner> {
        Some((self.connection, self.session_server()?, self.selected.as_ref()?.name.clone()))
    }

    /// Lista da máquina `server`: a ativa ou a de outra máquina já lida.
    /// `server` pode vir como identidade da conexão ou já normalizado (chave das listas e das linhas).
    pub(super) fn sessions_of(&self, server: &str) -> &[SessionInfo] {
        if self.is_active_key(&servers::norm(server)) { return &self.sessions; }
        self.remote.get(&servers::norm(server)).map_or(&[], |list| &list.sessions)
    }

    /// A sessão `name` da máquina `server`, na lista ou, sendo subagente, fora dela.
    pub(super) fn session_named(&self, server: &str, name: &str) -> Option<&SessionInfo> {
        self.sessions_of(server).iter().chain(self.linked.of(server)).find(|s| s.name == name)
    }

    /// A lista da máquina `server` (chave) já foi lida: antes disso, quem falta nela pode estar vivo.
    pub(super) fn list_arrived(&self, server: &str) -> bool {
        if self.is_active_key(server) { !self.sessions.is_empty() } else { self.remote.get(server).is_some_and(|list| list.loaded) }
    }

    /// A lista de `server` (chave) está em dia. Parada ou com erro, ela não prova que fechou quem falta nela.
    pub(super) fn list_fresh(&self, server: &str) -> bool {
        self.list_arrived(server) && if self.is_active_key(server) { self.list_error.is_none() && self.list_down_since.is_none() }
            else { self.remote.get(server).is_some_and(|list| list.error.is_none()) }
    }

    fn open_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.connection_dialog { self.connection_origin = window.focused(cx).map(|focus| focus.downgrade()); }
        self.connection_dialog = true;
        if !self.sign_in_takes_focus(window, cx) { self.address.update(cx, |input, cx| input.focus(window, cx)); }
        cx.notify();
    }

    pub(super) fn set_loading(&mut self, loading: bool) {
        self.loading = loading;
        api::diary::set_chat_loading(loading);
    }

    fn schedule_post_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let connection = self.connection;
        if !self.post_connect.try_schedule(connection) { return; }
        cx.on_next_frame(window, move |this, window, cx| this.run_post_connect(connection, window, cx));
    }

    /// Tarefas secundárias de `connect()`: rodam logo após a primeira lista da conexão assentar, sem disputar rede
    /// com `/api/sessions` nem travar o `app_ready`.
    fn run_post_connect(&mut self, connection: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.connection != connection || !self.post_connect.consume(connection) { return; }
        self.sync_tour_progress();
        if self.active_invite() { return; }
        self.ask_main_machine(window, cx);
        self.send_crash_telemetry();
        self.send_settings_snapshot(false, cx);
        // Importa na conexão, sem depender de abrir novamente a tela onde a opção foi marcada.
        if let Some(options_api) = self.api.clone() {
            self.runtime.spawn(async move {
                if let Err(error) = options_api.import_session_options().await {
                    eprintln!("não foi possível importar as opções da abertura: {}", Hangar::fetch_failure(&error));
                }
            });
        }
        self.ask_coordination_beta(cx);
        self.costs_reconnected(cx);
        self.worktrees_reconnected(cx);
        self.reviews_reconnected(cx);
        self.search_reconnected(cx);
        self.ask_ardia_status(cx);
        let open_server = self.open_server();
        if self.system_notifications.loaded_for.as_ref() != Some(&(connection, open_server)) {
            self.load_notification_preferences();
        }
    }

    fn schedule_deferred_session_work(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading || self.selected.is_none() || self.in_tab_preview { return; }
        let selection = self.selection;
        if !self.deferred_session.try_schedule(selection, self.side.open) { return; }
        cx.on_next_frame(window, move |this, window, cx| this.run_deferred_session_work(selection, window, cx));
    }

    fn run_deferred_session_work(&mut self, selection: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection != selection || self.selected.is_none() { return; }
        let (run_visual, run_side) = self.deferred_session.take_frame_work(selection, self.side.open);
        if run_side {
            self.load_run_state();
            self.load_project_shortcuts();
        }
        if run_visual {
            self.sync_visual(window, cx);
        }
    }

    /// Chamado quando o painel lateral é aberto depois da conversa: dispara os RPCs do painel adiados.
    pub(super) fn flush_deferred_side_loads(&mut self) {
        if !self.side.open || self.selected.is_none() { return; }
        if self.deferred_session.take_side_work(self.selection) {
            self.load_run_state();
            self.load_project_shortcuts();
        }
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.worktrees.cleanup_connection = None;
        let (address, token) = (self.address.read(cx).value().to_string(), self.token.read(cx).value().to_string());
        let api = match Api::new(&address, &token) {
            Ok(api) => api,
            Err(error) => {
                // A sessão de outra máquina que pediu esta troca não abre mais tarde no servidor que ficou.
                self.pending_open = None;
                self.error = Some(Self::failure(&error));
                self.address.update(cx, |input, cx| input.focus(window, cx));
                cx.notify();
                return;
            }
        };
        // Como o `cp_active` do web: a máquina que abriu vira a da próxima abertura.
        self.unsaved_connection = Some((address.clone(), token.clone(), false));
        self.keep_draft(cx);
        let reopen = self.selected.clone().zip(self.session_server().map(|s| servers::norm(&s)));
        // A lista da máquina que sai fica na barra até o SSE dela chegar, sem piscar vazia.
        let previous = self.server.as_deref().map(servers::norm).filter(|key| *key != servers::norm(&api.identity()))
            .map(|key| (key, std::mem::take(&mut self.sessions), self.list_online, self.list_error.clone(), std::mem::take(&mut self.live_terms)));
        // Religar ao mesmo servidor não apaga a página do Connect nem o que foi digitado nela; trocar de servidor apaga.
        let same_server = self.server.as_deref().map(servers::norm) == Some(servers::norm(&api.identity()));
        let connect = same_server.then(|| std::mem::take(&mut self.connect).carry_over());
        self.drop_connection(window, cx);
        if !same_server {
            integration_requests::drop_requests(&mut self.integrations, &servers::norm(&api.identity()), cx);
            // A conta em andamento na página do Connect ligaria o servidor novo.
            self.sign_in_leave(sign_in::LinkPlace::Page, window, cx);
        }
        if let Some(connect) = connect { self.connect = connect; }
        self.active_token = token.clone();
        self.api = Some(api.clone());
        self.server = Some(api.identity());
        if let Some((key, sessions, online, error, live_terms)) = previous {
            self.remote.insert(key, servers::RemoteList { loaded: true, online, sessions, error, api: None, live_terms, ..Default::default() });
        }
        api::diary::set_connecting(true);
        // Prioriza o fetch de `/api/sessions` e das listas remotas antes de qualquer tarefa secundária.
        let tx = self.tx.clone();
        let connection = self.connection;
        let ready_sessions = self.ready_sessions.take();
        let invite = self.active_invite();
        self.list_task = Some(self.runtime.spawn(async move {
            api::route::ensure(&api).await;
            let result = match ready_sessions { Some(sessions) => Ok(sessions), None => api.sessions().await };
            if let Err(error) = &result
                && let Some((fresh_token, sessions)) = try_local_token_recovery(&api, &address, &token, invite, error, setup::local_install_token).await
            {
                let _ = tx.send(Envelope {
                    connection,
                    selection: None,
                    payload: Payload::LocalTokenRecovered { address, token: fresh_token, sessions },
                }).await;
                return;
            }
            let fatal = result.as_ref().err().is_some_and(|e| matches!(e.status, Some(401 | 403 | 410)));
            if tx.send(Envelope { connection, selection: None, payload: Payload::Sessions(result) }).await.is_err() || fatal { return; }
            forward_stream(api, None, connection, None, tx).await;
        }));
        self.start_remote_lists(cx);
        self.sync_updater(cx);
        if !self.active_invite() {
            // Depois do clique em Conectar, que fecha os diálogos abertos ao voltar.
            cx.defer_in(window, |this, window, cx| this.offer_new_look(window, cx));
        } else {
            // Convite não consulta `/api/tour-progress`: o progresso local já vale imediatamente.
            self.tour.server_read = true;
        }
        self.connection_dialog = false;
        // Conectado por qualquer caminho: reabrir o cartão mostra endereço + token, não a entrada da primeira abertura.
        (self.entry, self.welcome_door) = (None, None);
        self.root_focus.focus(window, cx);
        self.reset_device(window, cx);
        // Convite só enxerga a própria sessão: custos, contas, busca, configuração e avisos do servidor responderiam 403.
        if !self.active_invite() {
            #[cfg(debug_assertions)]
            self.open_settings_from_env(cx);
            #[cfg(debug_assertions)]
            self.open_session_from_env(window, cx);
            #[cfg(debug_assertions)]
            self.open_assistant_from_env(window, cx);
            #[cfg(debug_assertions)]
            self.dictation_from_env(window, cx);
            self.refresh_default_account(cx);
            self.schedule_account_refresh(cx);
            self.sync_own_work(cx);
            // O rascunho é deste servidor: na troca ele morre, no "Reconectar" ao mesmo ele fica.
            self.server_config.reconnected(format!("{}\n{}", self.server.as_deref().unwrap_or(""), self.token.read(cx).value()));
            // Página do servidor aberta na troca: relê do servidor novo.
            if let Some(page) = self.settings { self.settings_opened(page, window, cx); }
        }
        self.post_connect.arm(connection);
        self.refresh_desktop_palette(cx);
        let a = appearance::get();
        if a.background == appearance::Background::Desktop && a.wallpaper == appearance::Wallpaper::Glass { self.refresh_backdrop(window, cx); }
        // A sessão aberta continua aberta, na máquina dela; a do servidor que acabou de conectar abre quando a lista chegar.
        match reopen {
            Some((session, key)) if Some(key.as_str()) == self.server.as_deref().map(servers::norm).as_deref() => self.pending_open = Some(session.name),
            Some((session, key)) => { self.select_on(&key, session, window, cx); }
            None => {}
        }
        cx.notify();
    }

    /// A lista do servidor voltou: o que foi lido uma vez só e falhou na queda (atalhos, nova conversa) é lido de novo.
    fn server_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.active_invite() && self.side.shortcuts_failed() { self.load_notification_preferences(); }
        if !self.active_invite() { self.refresh_ardia_status(cx); }
        for view in self.new_session_views() {
            view.update(cx, |view, cx| view.server_back(window, cx));
        }
        // A atualização automática reinicia o servidor sem passar pelo app: a versão relida abre "O que chegou".
        if let Some(updater) = cx.try_global::<crate::update::Handle>().map(|handle| handle.0.clone()) {
            updater.update(cx, |updater, cx| updater.refresh(cx));
        }
    }

    /// Silenciar, horas quietas e atalhos globais da máquina da conversa aberta: são deles que o aviso e o painel falam.
    /// Convite não alcança essas rotas do servidor do dono: nada é lido, e nenhum aviso usa as preferências de outra máquina.
    fn load_notification_preferences(&mut self) {
        let server = self.open_server();
        let api = self.machine_api(&server).filter(|_| !self.server_entry(&server).is_some_and(|s| s.invite));
        let n = &mut self.system_notifications;
        n.task = None;
        n.seq += 1;
        n.prefs = None;
        n.finished = None;
        n.loaded_for = Some((self.connection, server));
        let Some(api) = api else { return };
        let (seq, connection, tx) = (n.seq, self.connection, self.tx.clone());
        n.task = Some(AbortOnDrop(self.runtime.spawn(async move {
            let (config, prefs) = tokio::join!(api.config(), api.server_read(&["push", "settings"], &[], 15));
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Config(seq, config) }).await;
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::PushSettings(seq, prefs) }).await;
        })));
    }

    /// O que é da conexão atual sai da tela e os pedidos em voo passam a ser descartados. Serve à troca de servidor e ao Sair.
    fn drop_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // O cartão responde pela conexão que guarda; a lista nova traz os pedidos de volta.
        self.vault.remove(&self.active_key());
        // O diálogo aberto pelo botão segura a entidade: esvaziada, ele não segue com o cartão e a Api antigos.
        let key = self.active_key();
        integration_requests::drop_requests(&mut self.integrations, &key, cx);
        (self.integrations_page, self.plugins_page, self.vault_page) = (None, None, None);
        self.memory_page_connection_dropped();
        whatsapp_outbox::drop_outbox(&mut self.whatsapp_outbox, &key, cx);
        self.set_own_requests(&key, None, cx);
        self.close_terminal(false, window, cx);
        // As respostas da conexão velha são descartadas: a prévia ficaria esperando para sempre.
        self.close_tab_preview(cx);
        self.tab_preview_wallpaper_loading = false;
        self.coord_float.reset_view();
        self.settings_ui.coordination_beta_error = None;
        self.mention.close();
        self.active_token.clear();
        self.connection += 1;
        // A resposta em voo da conexão anterior é descartada: com o `/` aberto, a próxima pintura busca de novo.
        self.new_chat_commands_seen = None;
        self.files_connection_dropped(cx);
        self.selection += 1;
        self.revision += 1;
        self.media_panel.release();
        self.window_tray.clear_paused();
        for slot in [&mut self.list_task, &mut self.session_task, &mut self.history_task] { if let Some(t) = slot.take() { t.abort(); } }
        self.leave_accounts();
        (self.selected, self.open_api, self.pending_remote) = (None, None, None);
        self.artifacts.set_owner(None);
        (self.recents, self.reopen) = (Default::default(), None);
        self.sessions.clear();
        self.chat = Chat::default();
        self.turn_seen = None;
        self.stats = None;
        self.reset_details();
        self.cancel_preview_drop();
        self.clear_visible_preview();
        self.rich.clear();
        self.cites = CiteCheck::default();
        self.sse_cursor = None;
        self.session_cache.clear();
        // Resposta de imagem da conexão anterior é descartada no filtro; sem limpar, a prévia ficava em "Carregando".
        for image in self.media.clear() { cx.drop_image(image, Some(window)); }
        for image in self.full_images.borrow_mut().clear() { cx.drop_image(image, Some(window)); }
        for (_, (_, _, frames)) in self.media_reveal.drain() { for frame in frames { cx.drop_image(frame, Some(window)); } }
        self.error = None;
        self.list_error = None;
        self.list_down_since = None;
        self.post_connect.cancel();
        self.deferred_session.cancel();
        self.visual_closed(window, cx);
        self.tour.server_read = false;
        self.reset_costs_connection();
        self.reset_worktrees_connection();
        self.reset_reviews_connection();
        self.reset_memory_map_connection();
        api::diary::set_connecting(false);
        self.list_online = false;
        self.chat_online = false;
        self.set_loading(false);
        self.history_started = false;
        self.history_installed = false;
        self.replace_on_history = false;
        self.replace_retry = 0;
        (self.stream_caught_up, self.held_history) = (false, None);
        self.history_fallback = None;
        self.revalidate_after_online = false;
        self.tail_etag = None;
        self.cached_bytes = None;
        self.rail_rows.clear();
        self.pending_chat.clear();
        self.composer.update(cx, |input, cx| input.set_value("", window, cx));
        self.sync_rows(cx);
        self.side.reset_server();
        self.sidebar.reset_server();
        // A lista viva da nova conexão chega pelo stream dela; o cartão da pergunta segue, com a conexão que ele guarda.
        (self.live_terms, self.hangar_open, self.hangar_error) = (Vec::new(), false, None);
        self.connect_reset();
        self.controls = controls::Controls::default();
        self.accounts = accounts::Accounts::default();
        self.resource_catalog = Default::default();
        self.orchestration = orchestration::Orchestration::default();
        self.shortcuts = shortcuts::Shortcuts::default();
        self.harness = harness::Harnesses::default();
        self.machines = machines::Machines::default();
        self.system_notifications = SystemNotifications::default();
        self.computer = computer::Computer::default();
        self.whatsapp = whatsapp::WhatsApp::default();
        self.webhooks.reset();
        self.ports.webhook_pop = None;
    }

    /// Sessão da lista do servidor ativo.
    fn select(&mut self, session: SessionInfo, window: &mut Window, cx: &mut Context<Self>) {
        // Escolher outra conversa desiste da de outra máquina que esperava a lista chegar.
        self.pending_remote = None;
        self.open_session(None, session, window, cx);
    }

    /// A mesma sessão de novo (Tentar de novo), na máquina em que ela já estava.
    fn reselect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // No campo da conversa ao lado, quem tenta de novo é ela.
        if self.in_tab_preview { self.error = None; return self.retry_preview_history(cx); }
        if let Some(cache_key) = self.current_cache_key() { self.session_cache.evict(&cache_key); }
        if let Some(session) = self.selected.clone() {
            // Descarta a cópia atual em memória para não re-entrar no cache logo antes de recarregar.
            self.history_installed = false;
            self.open_session(self.open_api.clone(), session, window, cx);
        }
    }

    /// Sessão de qualquer máquina da lista, sem trocar o servidor ativo. Sem a conexão da máquina, avisa o motivo e devolve
    /// `false`: quem chamou não segue como se tivesse aberto.
    pub(super) fn select_on(&mut self, key: &str, session: SessionInfo, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.is_active_key(key) { self.select(session, window, cx); return true; }
        let Some(api) = self.machine_api(key) else {
            let text = tr("remote_open_failed").replace("{name}", &session.name).replace("{erro}", &self.machine_error(key));
            window.push_notification(Notification::warning(text), cx);
            return false;
        };
        self.pending_remote = None;
        self.open_session(Some(api), session, window, cx);
        true
    }

    fn open_session(&mut self, open_api: Option<Api>, session: SessionInfo, window: &mut Window, cx: &mut Context<Self>) {
        // Clique de dentro da conversa ao lado: quem sai da tela é a principal.
        self.leave_tab_preview_event();
        api::open_trace_start(&session.name);
        self.mention_peek = None;
        self.tag_hover = None;
        // O limite aberto foi lido do servidor da conversa que sai: salvar depois gravaria no da que entra.
        self.context_card = false;
        self.compact_limit.close();
        self.coord_float.reset_view();
        self.forget_notice_actions();
        // Outra conversa escolhida no meio da criação: a mensagem segue sendo enviada, mas a bolha é da tela que ficou.
        self.opening = None;
        // Vindo da tela sem sessão (nova conversa ou conversa fechada), o texto dela fica guardado com ela.
        self.stash_view_draft(cx);
        self.reopen = None;
        let same_server = self.open_api.as_ref().map(Api::identity) == open_api.as_ref().map(Api::identity);
        if !same_server || self.selected.as_ref().is_none_or(|selected| selected.name != session.name) {
            self.close_terminal(false, window, cx);
        }
        self.keep_draft(cx);
        self.keep_expanded();
        // Guarda a conversa que sai da tela no cache LRU antes de trocar `open_api`/`selected`.
        self.stash_current_session(window, cx);
        self.open_api = open_api;
        // Avisos, atalhos globais e contas passam a ser os da máquina desta conversa.
        if !same_server { self.load_notification_preferences(); }
        let target = sidebar::Target::new(&self.open_server(), &session.name);
        // A que estava ao lado passa à principal: fechar grava o texto do campo dela antes de ele ser lido aqui.
        if self.beside_target() == Some(&target) { self.close_tab_preview(cx); }
        self.scroll_target_tab(&target);
        self.selection += 1;
        self.revision += 1;
        self.media_panel.release();
        self.window_tray.session_paused = false;
        if let Some(t) = self.session_task.take() { t.abort(); }
        if let Some(t) = self.history_task.take() { t.abort(); }
        self.system_notifications.reset_stream();
        self.turn_seen = None;
        self.reset_details();
        self.cancel_preview_drop();
        self.clear_visible_preview();
        self.error = None;
        let opens_chat = session.readable() || session.waiting_for_first_input();
        self.replace_on_history = false;
        self.replace_retry = 0;
        self.pending_chat.clear();
        self.chat_online = false;
        self.pages.clear(cx);
        // A busca era da conversa anterior.
        self.find.reset();
        self.arrived.clear();
        self.tree_folds.clear();
        self.part_arrived.clear();
        let key = self.session_server().and_then(|server| SessionKey::for_open_chat(&server, &session));
        let cache_key = self.session_server().and_then(|server| session_cache::SessionCacheKey::of(&server, &session));
        if let Some(key) = &key { self.adopt_renamed_field(key); }
        // Libera miniaturas e imagens em tela cheia das sessões anteriores, mantendo a sessão atual fluida.
        self.prune_session_media(key.as_ref(), window, cx);
        let draft = key.as_ref().and_then(|key| self.drafts.get(key).cloned()).unwrap_or_default();
        self.expanded = key.as_ref().and_then(|key| self.kept_expanded.get(key).cloned()).unwrap_or_default();
        self.capsule_filters = key.as_ref().and_then(|key| self.kept_capsule_filters.get(key).cloned()).unwrap_or_default();
        self.group_anchors = key.as_ref().and_then(|key| self.kept_group_anchors.get(key).cloned()).unwrap_or_default();
        self.composer.update(cx, |input, cx| input.set_value(draft, window, cx));
        self.confirm = None;
        self.owner_ask_armed = None;
        self.terminal_suggestion.clear();
        self.plugin_expanded = None;
        self.plugin_pane_trees.clear();
        self.footer_dock_hash = 0;
        self.plugin_local_tab = None;
        self.plugin_external_tab = None;
        self.plugin_tabs_seen = None;
        self.plugin_hovered.clear();
        self.plugin_open_steps.clear();
        self.plugin_fields.clear();
        self.close_recent();
        self.command_panel = false;
        // Os menus são da tela sem sessão: sem isto, o Esc seguinte seria gasto num deles, já fora da tela.
        self.new_chat_folders.set(None);
        self.suggest_dismissed = None;
        self.side.on_select();
        self.queue.on_select();
        if self.send_flight.is_some() { send_flight::trace(|| "abort why=session switch".into()); }
        // Os destinos locais e os pousos são da conversa que saiu da tela; os envios por entregar levam a conversa deles.
        (self.send_flight, self.local_send, self.local_queue) = (None, None, None);
        self.send_landed.clear();
        self.note_slide.reset();
        self.dossier = None;
        self.controls.on_select();
        self.reset_subagent_count();
        self.selected = Some(session.clone());
        self.tour_dirty = true;
        self.sync_artifacts_owner(cx);
        self.voice_session_opened();
        if !same_server || session.engine.as_deref().is_some_and(|e| !e.is_empty()) || session.uses_engine_account() {
            self.load_session_accounts(cx);
        }
        self.refresh_shortcut_terms(&session.name);

        let cached = if opens_chat { cache_key.as_ref().and_then(|k| self.session_cache.take(k)) } else { None };
        let prefetched = if opens_chat && cached.is_none() {
            cache_key.as_ref().and_then(|k| self.session_cache.take_prefetch(k))
        } else {
            None
        };

        if let Some(cached) = cached {
            let now_appearance = session_cache::AppearanceStamp::current();
            let viewport_width = f32::from(window.viewport_size().width);
            let needs_resync = cached.force_resync || cached.appearance.needs_resync(&now_appearance);
            let needs_remeasure = cached.appearance.needs_remeasure(&now_appearance)
                || (cached.viewport_width - viewport_width).abs() > 1.0;
            self.chat = cached.chat;
            let had_queue_panel = !self.chat.queue_panel().entries.is_empty();
            self.chat.clear_transient();
            self.chat.state.state = session.state.clone();
            self.chat.state.question = session.question.clone();
            if let Some(ask) = list_form(&session) { self.chat.update_ask(Some(ask)); }
            self.conversation = cached.conversation;
            self.row_ids = cached.row_ids;
            self.row_signatures = cached.row_signatures;
            self.row_assets = cached.row_assets;
            self.rail_rows = cached.rail_rows;
            self.prepared = cached.prepared;
            let recheck_cites = cached.cites.had_pending;
            self.cites = cached.cites;
            self.cites.had_pending = false;
            self.tree_parts = cached.tree_parts;
            self.tables = cached.tables;
            self.orq_days = cached.orq_days;
            self.last_message = cached.last_message;
            self.rich = cached.rich;
            self.list_state = cached.list_state;
            self.follow = cached.follow;
            self.etag = cached.etag;
            self.tail_etag = cached.tail_etag;
            self.cached_bytes = (!needs_resync).then_some((self.chat.version(), cached.chat_bytes));
            self.history_limit = cached.history_limit;
            self.has_older = cached.has_older;
            self.history_fallback = None;
            self.revalidate_after_online = false;
            self.sse_cursor = cached.sse_cursor;
            self.stats = cached.stats;
            self.plugin_band = cached.plugin_band;
            self.plugin_tasks = cached.plugin_tasks;
            self.plugin_context_cards = cached.plugin_context_cards;
            self.plugin_panes = cached.plugin_panes;
            self.plugin_shown = cached.plugin_shown;
            self.plugin_columns = cached.plugin_columns;
            self.plugin_source = cached.plugin_source;
            self.plugin_caps = cached.plugin_caps;
            self.set_loading(false);
            self.history_started = true;
            self.history_installed = true;
            // Mantém o snapshot em tela, mas aguarda o replay do SSE antes de mesclar uma página sem sobreposição.
            (self.stream_caught_up, self.held_history) = (false, None);
            if needs_resync {
                if cached.appearance.theme_id != now_appearance.theme_id {
                    self.rich.clear();
                }
                self.chat.invalidate();
                self.sync_rows(cx);
                if needs_remeasure { self.list_state.remeasure(); }
            } else {
                // `clear_transient()` pode ter removido bolhas `pending_confirmed`, mudado linhas sintéticas da cauda ou soltado fila oculta.
                if had_queue_panel { self.sync_rail_rows(0); }
                self.sync_tail_rows(cx);
                if recheck_cites { self.check_cites(0, cx); }
                if needs_remeasure { self.list_state.remeasure(); }
            }
            self.follow_settle_restored();
            api::open_trace(|| format!("cache hit rows={} limit={} rich={}", self.row_ids.len(), self.history_limit, self.rich.len()));
            self.chat_open_started(true, true);
            if self.window_tray.hidden {
                self.window_tray.session_paused = true;
            } else {
                if let Some(api) = self.session_api() {
                    let tx = self.tx.clone();
                    let connection = self.connection;
                    let selection = self.selection;
                    let cursor = self.sse_cursor.clone();
                    self.session_task = Some(self.runtime.spawn(forward_stream_from(api, Some(session.name.clone()), cursor, connection, Some(selection), tx)));
                }
                // Revalida com ETag em segundo plano sem esconder a conversa nem mostrar esqueleto.
                self.load_history_kind(HistoryKind::Revalidate, cx);
                self.ensure_commands(false, cx);
                self.discover_plan();
                self.restart_subagent_count(cx);
            }
        } else {
            self.chat = Chat::default();
            self.stats = None;
            self.chat.state.state = session.state.clone();
            self.chat.state.question = session.question.clone();
            // O app responde: o formulário que a lista trouxe já abre o passo a passo (`/answer`), antes do stream.
            if let Some(ask) = list_form(&session) { self.chat.update_ask(Some(ask)); }
            self.history_limit = FIRST_PAGE;
            self.etag = None;
            self.tail_etag = None;
            self.cached_bytes = None;
            self.sse_cursor = None;
            self.has_older = false;
            self.history_fallback = None;
            self.revalidate_after_online = false;
            self.rich.clear();
            row_patch::reset_rows(&mut self.row_ids, &mut self.arrived, &mut self.tree_folds);
            self.row_signatures.clear();
            self.row_assets.clear();
            self.rail_rows.clear();
            self.prepared.clear();
            self.cites = CiteCheck::default();
            self.tree_parts.clear();
            self.tables.clear();
            self.orq_days.clear();
            self.last_message = None;
            self.list_state.reset(0);
            self.follow_reset();
            self.plugin_band = Value::Null;
            self.plugin_tasks.clear();
            self.plugin_context_cards.clear();
            self.plugin_panes.clear();
            self.plugin_shown = None;
            self.plugin_columns = None;
            self.plugin_source = None;
            self.plugin_caps.clear();
            self.conversation = Default::default();

            if let Some(prefetched) = prefetched
                && let Some(events) = prefetched.history.events
            {
                self.etag = prefetched.history.etag;
                self.history_limit = prefetched.limit;
                self.has_older = prefetched.limit > 0 && events.len() >= prefetched.limit;
                if let Some(key) = self.selected_key()
                    && let Some(arrived) = self.delivery.confirm_history(&key, &events)
                {
                    self.uncertain_arrived(&key, arrived, window, cx);
                }
                self.seed_input_history(&events, !self.has_older);
                self.chat.merge_history(events);
                self.set_loading(false);
                self.history_started = true;
                self.history_installed = true;
                (self.stream_caught_up, self.held_history) = (false, None);
                self.revalidate_after_online = true;
                self.sync_rows(cx);
                api::open_trace(|| format!("prefetch hit rows={} limit={}", self.row_ids.len(), self.history_limit));
                self.chat_open_started(true, true);
                if self.window_tray.hidden {
                    self.window_tray.session_paused = true;
                } else {
                    if let Some(api) = self.session_api() {
                        let tx = self.tx.clone();
                        let connection = self.connection;
                        let selection = self.selection;
                        self.session_task = Some(self.runtime.spawn(forward_stream(api, Some(session.name.clone()), connection, Some(selection), tx)));
                    }
                    self.ensure_commands(false, cx);
                    self.discover_plan();
                    self.restart_subagent_count(cx);
                    self.request_name_and_description(true);
                    if self.history_limit < HISTORY_PAGE && self.has_older {
                        self.history_fallback = Some((self.history_limit, self.has_older));
                        self.history_limit = HISTORY_PAGE;
                        self.etag = None;
                        self.load_history_kind(HistoryKind::Expand, cx);
                        self.has_older = false;
                    } else {
                        // Mesmo com < FIRST_PAGE eventos, revalida com ETag para fechar eventual lacuna no TTL do prefetch.
                        self.load_history_kind(HistoryKind::Revalidate, cx);
                    }
                }
            } else {
                self.set_loading(opens_chat);
                self.chat_open_started(opens_chat, false);
                self.history_started = false;
                self.history_installed = false;
                (self.stream_caught_up, self.held_history) = (false, None);
                self.revalidate_after_online = opens_chat;
                if opens_chat {
                    if self.window_tray.hidden {
                        self.window_tray.session_paused = true;
                    } else {
                        if let Some(api) = self.session_api() {
                            let tx = self.tx.clone();
                            let connection = self.connection;
                            let selection = self.selection;
                            self.session_task = Some(self.runtime.spawn(forward_stream(api, Some(session.name), connection, Some(selection), tx)));
                        }
                        // Junto com o stream, não depois dele: esperar o stream conectar somava uma ida e volta à abertura.
                        self.load_history(cx);
                    }
                }
            }
        }
        self.sync_activity(cx);
        api::diary::bump_upload_grace();
        // Aborta e limpa prints da sessão anterior; RPCs secundários da sessão rodam após o primeiro quadro do chat.
        self.prepare_visual(window, cx);
        self.deferred_session.arm(self.selection);
        self.notify_all(cx);
    }

    /// Nova conversa e Nova sessão não abrem sem servidor nem por cima de um diálogo.
    fn create_blocked(&self, window: &mut Window, cx: &mut App) -> bool {
        self.api.is_none() || window.has_active_dialog(cx) || self.connection_dialog
    }

    /// Volta à tela sem sessão, a da nova conversa. O rascunho da sessão fica guardado como na troca de sessão.
    pub(super) fn go_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.create_blocked(window, cx) { return; }
        self.own_assistant_leave(cx);
        if self.settings.is_some() && !self.settings_live() { self.close_settings(window, cx); }
        self.pending_remote = None;
        // Cada tela tem o próprio texto: o da conversa fechada fica com ela, e a nova conversa volta com o dela.
        let home = self.selected.is_none() && self.reopen.is_none();
        self.stash_view_draft(cx);
        self.close_open_session(window, cx);
        self.reopen = None;
        if !home {
            self.load_view_draft(window, cx);
            // Voltar à nova conversa é abri-la de novo: a máquina volta a ser a sugerida.
            if let (Some(view), Some(api)) = (self.new_chat.clone(), self.api.clone()) { view.update(cx, |view, cx| view.ask_placement(api, cx)); }
        }
        self.composer.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    /// A tela de conversa nova já sem projeto: a mesma do `Ctrl N`, com a pasta tirada do caminho.
    pub(super) fn new_chat_no_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.go_home(window, cx);
        if !self.new_chat_screen() { return; }
        let Some(api) = self.api.clone() else { return };
        let view = self.ensure_new_chat(api, window, cx);
        view.update(cx, |view, cx| view.choose_no_project(window, cx));
    }

    /// Guarda o campo da sessão aberta; campo vazio não deixa entrada.
    fn keep_draft(&mut self, cx: &App) {
        let Some(key) = self.selected_key() else { return };
        let draft = self.composer_draft(cx);
        if draft.is_empty() { self.drafts.remove(&key); } else { self.drafts.insert(key, draft); }
    }

    /// Fecha a sessão aberta, guardando o rascunho dela.
    pub(super) fn close_open_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_tab_preview_event();
        if self.selected.is_none() { return; }
        self.close_terminal(false, window, cx);
        self.keep_draft(cx);
        self.keep_expanded();
        self.stash_current_session(window, cx);
        self.sse_cursor = None;
        self.tail_etag = None;
        self.cached_bytes = None;
        self.rail_rows.clear();
        self.history_fallback = None;
        self.revalidate_after_online = false;
        self.selection += 1;
        self.media_panel.release();
        self.window_tray.session_paused = false;
        if let Some(task) = self.session_task.take() { task.abort(); }
        if let Some(task) = self.history_task.take() { task.abort(); }
        let remote = self.open_api.is_some();
        (self.selected, self.open_api) = (None, None);
        self.tour_dirty = true;
        self.artifacts.set_owner(None);
        if remote { self.load_notification_preferences(); }
        self.opening = None;
        self.chat = Chat::default();
        self.turn_seen = None;
        self.reset_details();
        self.cancel_preview_drop();
        self.clear_visible_preview();
        // Sem sessão aberta, nada da conversa anterior fica de pé: textos preparados, páginas, mídias e o Chromium delas.
        self.rich.clear();
        self.cites = CiteCheck::default();
        self.pages.clear(cx);
        self.prune_session_media(None, window, cx);
        self.deferred_session.cancel();
        self.side.abort_session_tasks();
        self.visual_closed(window, cx);
        self.sync_rows(cx);
        self.error = None;
        self.set_loading(false);
        self.chat_online = false;
        self.close_popups();
        self.composer.update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    /// Mais 400 eventos para trás: pelo botão ou pela rolagem que chega ao topo.
    pub(crate) fn load_older(&mut self, cx: &mut Context<Self>) {
        // Zero é o histórico inteiro, já carregado pela busca; substituição pendente primeiro instala o histórico novo.
        if self.history_limit == 0 || self.replace_on_history { return; }
        // O pedido em voo, o ETag e a reserva abaixo são da principal, mesmo com a prévia no lugar dela.
        if self.in_tab_preview { return self.fetch_older_preview(cx); }
        // A leitura cortada ou retida trazia o que chegou de novo, e a página anterior não traz: aí a janela inteira é relida.
        let interrupted = self.held_history.is_some() || self.history_task.is_some();
        // Ação explícita substitui eventual revalidação ou pedido em voo/retido do limite antigo (como `load_all`).
        if let Some(task) = self.history_task.take() { task.abort(); }
        self.held_history = None;
        self.history_fallback.get_or_insert((self.history_limit, self.has_older));
        self.history_limit = self.history_limit.saturating_add(HISTORY_PAGE);
        self.etag = None;
        let page = !interrupted && self.history_installed && self.chat.page_seam().is_some();
        self.load_history_kind(if page { HistoryKind::Older } else { HistoryKind::Manual }, cx);
    }

    /// O transcript inteiro (`limit=0`): a busca na conversa vale também para o que não foi carregado.
    pub(super) fn load_all(&mut self, cx: &mut Context<Self>) {
        if self.history_limit == 0 { return; }
        // Pedido em voo/retido com o limite velho seria descartado na chegada: cancela e pede de novo.
        if let Some(task) = self.history_task.take() { task.abort(); }
        self.held_history = None;
        self.history_fallback.get_or_insert((self.history_limit, self.has_older));
        (self.history_limit, self.etag) = (0, None);
        self.load_history_kind(HistoryKind::Manual, cx);
    }

    fn load_history(&mut self, cx: &mut Context<Self>) {
        self.load_history_kind(HistoryKind::Initial, cx);
    }

    fn load_history_kind(&mut self, kind: HistoryKind, cx: &mut Context<Self>) {
        let (Some(api), Some(name)) = (self.session_api(), self.selected.as_ref().map(|s| s.name.clone())) else { return; };
        if self.history_task.as_ref().is_some_and(|task| !task.is_finished()) { return; }
        let show_loading = matches!(kind, HistoryKind::Initial | HistoryKind::Manual | HistoryKind::Older);
        self.history_started = true;
        self.held_history = None;
        self.history_req_id = self.history_req_id.wrapping_add(1);
        let req_id = self.history_req_id;
        if kind != HistoryKind::Older && self.stream_replayed() { self.revalidate_after_online = false; }
        if show_loading { self.set_loading(true); }
        // Conversas já carregadas além de `HISTORY_PAGE` (ex.: `Ctrl+F` com `limit=0`) revalidam só a cauda
        // para não rebaixar dezenas de milhares de eventos quando chegou 1 mensagem nova.
        let tail_revalidate = kind == HistoryKind::Revalidate
            && (self.history_limit == 0 || self.history_limit > HISTORY_PAGE);
        let limit = if tail_revalidate { HISTORY_PAGE } else { self.history_limit };
        let etag = if tail_revalidate { self.tail_etag.clone() } else { self.etag.clone() };
        let seam = if kind == HistoryKind::Older { self.chat.page_seam().cloned() } else { None };
        api::open_trace(|| format!("history request limit={} silent={} page={}", limit, !show_loading, seam.is_some()));
        let (connection, selection, revision) = (self.connection, self.selection, self.revision);
        let tx = self.tx.clone();
        self.history_task = Some(self.runtime.spawn(async move {
            api::route::ensure(&api).await;
            let page = match &seam { Some(seam) => api.history_before(&name, &seam.id, HISTORY_PAGE).await.transpose(), None => None };
            let (kind, result) = match (page, seam) {
                (Some(page), Some(seam)) => (kind, page.map(|mut events| { events.push(seam); api::History { events: Some(events), etag: None } })),
                (_, seam) => (if seam.is_some() { HistoryKind::Manual } else { kind }, api.history(&name, limit, etag.as_deref()).await),
            };
            let _ = tx.send(Envelope { connection, selection: Some(selection), payload: Payload::History(revision, req_id, limit, kind, result) }).await;
        }));
        if show_loading { cx.notify(); }
    }

    /// Instala o histórico que esperava o stream assentar; sem nada guardado, não faz nada. Na abertura sem conversa na
    /// tela, depois do prazo ou da queda a espera acabou: o stream conta como assentado, senão a mesma guarda reteria o
    /// histórico de novo.
    fn arm_history_hold(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (selection, revision) = (self.selection, self.revision);
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(HISTORY_HOLD_MAX).await;
            // Com a conversa já na tela, a página sem sobreposição espera o replay (`CaughtUp` ou queda): soltá-la antes
            // instalaria os eventos novos à frente dos que o replay ainda vai entregar.
            let _ = this.update_in(cx, |this, window, cx| if this.selection == selection && this.revision == revision && !this.history_installed {
                this.hold_expired = true;
                this.release_held_history(window, cx)
            });
        }).detach();
    }

    /// O replay do SSE terminou de verdade (`CaughtUp`), com o stream no ar: uma leitura de `/history` agora sobrepõe o
    /// que o hub entregou.
    fn stream_replayed(&self) -> bool { self.chat_online && self.stream_caught_up && !self.hold_expired }

    fn release_held_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stream_caught_up = true;
        if let Some(envelope) = self.held_history.take() {
            api::open_trace(|| "history released".into());
            self.receive(envelope, window, cx);
        }
    }

    fn receive(&mut self, envelope: Envelope, window: &mut Window, cx: &mut Context<Self>) {
        // Resposta nunca cai na conversa da prévia: a principal volta ao lugar antes.
        self.leave_tab_preview_event();
        // Resultados amarrados à identidade da sessão valem mesmo depois de trocar a seleção.
        let payload = match envelope.payload {
            Payload::QueueJev(server, seq, result) => { self.receive_queue_jev(server, seq, result); cx.notify(); return; }
            Payload::Sent(key, text, draft, result) => {
                let owner=key.clone();
                self.with_bound_conversation(&owner,cx,move |this,cx|this.receive_sent(key,text,draft,result,window,cx));
                cx.notify();
                return;
            }
            Payload::Mermaid(job, reply) => { self.receive_mermaid(job, reply, window, cx); return; }
            // A chamada é deste computador: a troca de servidor não a derruba, só a geração dela decide.
            Payload::Voice(generation, event) => { self.receive_voice(generation, event, window, cx); return; }
            Payload::VoiceGate(server, body, accounts) => { self.receive_voice_gate(server, body, accounts, window, cx); return; }
            Payload::VoiceMemory(server, seq, memory) => { self.receive_voice_memory(server, seq, memory, cx); return; }
            Payload::VoiceModels(seq, result) => { self.receive_organizer_models(seq, result, window, cx); return; }
            // O cru já está no rascunho: trocar de servidor não pode deixá-lo esperando para sempre.
            Payload::DictationOrganized(id, value) => { self.receive_organized(id, value, window, cx); return; }
            // A junção só soma: a resposta de um servidor que já saiu também vale.
            Payload::TourProgress(result) => { self.receive_tour_progress(envelope.connection, result, cx); return; }
            Payload::PrefetchHistory(req_id, key, limit, result) => {
                if envelope.connection != self.connection { return; }
                match result {
                    Ok(history) => self.session_cache.store_prefetch(req_id, key, limit, history),
                    Err(_) => self.session_cache.clear_prefetch_flight(req_id),
                }
                return;
            }
            Payload::Files(key, owner, generation, files) => { self.receive_files(key, owner, generation, files, cx); cx.notify(); return; }
            Payload::UploadStep(key, id, result) => { let key = self.delivery.current(key); self.receive_upload(key, id, result); cx.notify(); return; }
            Payload::UploadsDone(key, draft, field, refs, steer, known, group) => {
                let key = self.delivery.current(key);
                self.finish_uploads(key, draft, field, refs, steer, known, group, window, cx);
                cx.notify();
                return;
            }
            Payload::AssistantUploadsDone(api, text, mentions, supports_mentions, origin_owner) => { self.finish_assistant_uploads(api, text, mentions, supports_mentions, origin_owner, window, cx); cx.notify(); return; }
            Payload::UploadProgress(key, id, sent, total) => {
                let key = self.delivery.current(key);
                if let Some(attachment) = self.attachments.get_mut(&key).and_then(|list| list.iter_mut().find(|a| a.id == id))
                    && attachment.state == AttachState::Uploading {
                    attachment.sent = Some((sent, total));
                    cx.notify();
                }
                return;
            }
            Payload::SaveProgress(key, source, generation, done, total) => {
                let card = (key, source);
                // Só a tarefa atual do cartão: a cancelada ou trocada não mexe no anel da nova.
                if self.downloads.is_current(&card, generation) && let Some(state) = self.file_cards.get_mut(&card)
                    && matches!(state, FileCard::Downloading { .. }) {
                    *state = FileCard::Downloading { done, total };
                    cx.notify();
                }
                return;
            }
            Payload::Saved(key, source, start, open, result) => {
                // Reabrir o que já foi salvo mantém o cartão "baixado" (Abrir e Mostrar na pasta), abrindo ou não.
                let kept = self.file_cards.get(&(key.clone(), source.clone())).filter(|card| matches!(card, FileCard::Saved(_))).cloned();
                // Cancelado ou trocado enquanto o resultado vinha: nada abre nem aparece, e a tarefa nova do cartão
                // continua. A cópia privada que este pedido criou sai com `copy`, se ninguém a abrir; o arquivo da
                // sessão e o destino escolhido no Salvar ficam. Reabrir não é download: vale só enquanto o cartão
                // segue "baixado" no mesmo arquivo que o pedido leu, e esse arquivo nunca sai.
                let (current, copy) = match start {
                    SaveStart::Reopen(saved) => (reopen_is_current(kept.as_ref(), &saved), None),
                    SaveStart::Download(generation, copy) => (self.downloads.finish(&(key.clone(), source.clone()), generation), copy),
                };
                if !current { return; }
                let (card, note) = match result {
                    Ok((_, true)) => (Some(FileCard::Empty), None),
                    Ok((path, _)) if open && composer::openable_path(&path) => {
                        cx.open_with_system(&path);
                        // Aberta, a cópia fica para o programa do sistema; a varredura das antigas a leva depois.
                        if let Some(copy) = copy { copy.keep(); }
                        (kept, None)
                    }
                    Ok((path, _)) if open => {
                        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        (kept, Some((tr("open_refused").replace("{name}", &name), true)))
                    }
                    Ok((path, _)) => {
                        let note = tr("saved").replace("{path}", &path.display().to_string());
                        (Some(FileCard::Saved(path)), Some((note, false)))
                    }
                    // O card já diz "não encontrado"; a frase do servidor vinha sem tradução.
                    Err((_, true)) => (Some(FileCard::Missing), None),
                    Err((error, false)) => (Some(FileCard::Failed(error.clone())), Some((error, true))),
                };
                match card {
                    Some(card) => { self.file_cards.insert((key.clone(), source), card); }
                    None => { self.file_cards.remove(&(key.clone(), source)); }
                }
                if let Some(note) = note { self.action_feedback.insert(key, note); }
                cx.notify();
                return;
            }
            Payload::PageOpened(key, source, result) => {
                match result {
                    Ok(url) => {
                        self.file_cards.remove(&(key.clone(), source));
                        #[cfg(any(target_os = "linux", target_os = "windows"))]
                        self.open_page_for(&key, url, window, cx);
                        #[cfg(target_os = "macos")]
                        let _ = url;
                    }
                    Err(error) => {
                        self.file_cards.insert((key.clone(), source), FileCard::PageFailed(error.clone()));
                        self.action_feedback.insert(key, (error, true));
                    }
                }
                cx.notify();
                return;
            }
            Payload::RowLayoutSaved(result) => {
                if let Err(error) = result { window.push_notification(Notification::warning(tr("settings_not_saved").replace("{error}", &error)), cx); }
                return;
            }
            Payload::AppearanceSaved(result) => {
                // O arquivo é deste computador, não da conexão: vale mesmo depois de trocar de servidor.
                self.appearance_note = result.err().map(|error| tr("settings_not_saved").replace("{error}", &error));
                cx.notify();
                return;
            }
            Payload::ConnectionNotSaved(error) => {
                eprintln!("conexão não gravada: {error}");
                self.list_error = Some(tr("connection_not_saved").replace("{error}", &error));
                cx.notify();
                return;
            }
            Payload::Interrupted(key, clear, result) => {
                self.receive_interrupted(key, clear, result, window, cx);
                cx.notify();
                return;
            }
            Payload::Acted(key, action, snapshot, result) => {
                let owner=key.clone();
                self.with_bound_conversation(&owner,cx,move |this,cx| {this.receive_acted(key,action,snapshot,result,window,cx);this.sync_rows(cx);});
                cx.notify();
                return;
            }
            Payload::Reply(key, reply, result) => {
                // Leitura do catálogo do Codex já trocada não abre o diálogo de conexão: ela é descartada logo adiante.
                let current = !matches!(reply, Reply::HandoffCatalog(read) if !self.handoff_read_current(&key, read));
                let lost = current && self.selected_key().as_ref() == Some(&key) && result.as_ref().err().is_some_and(|e| self.chat_auth_lost(e));
                if lost { self.open_connection(window, cx); }
                let owner=key.clone();
                self.with_bound_conversation(&owner,cx,move |this,cx|this.receive_reply(key,reply,result,window,cx));
                cx.notify();
                return;
            }
            Payload::HeadlessPlan(key, outcome) => {
                let owner=key.clone();self.with_bound_conversation(&owner,cx,move |this,_|this.receive_headless_plan(key,outcome));
                cx.notify();return;
            }
            // O fundo é deste computador: o número do pedido decide, não a conexão.
            Payload::Backdrop(seq, result) => { self.receive_backdrop(seq, result, window, cx); return; }
            Payload::BackdropPicked(result) => { self.receive_picked_backdrop(result, window, cx); return; }
            Payload::BackdropRemoved(result) => { self.receive_removed_backdrop(result, window, cx); return; }
            Payload::Route(address, learned) => {
                match learned {
                    api::route::Learned::Lan(lan) => self.remember_lan(&address, lan),
                    api::route::Learned::Connect(connect) => self.remember_connect(&address, connect),
                    api::route::Learned::ConnectRefused => self.connect_refused(&address, window, cx),
                    // A página Servidores diz o caminho em uso.
                    api::route::Learned::Route => cx.notify(),
                }
                return;
            }
            Payload::Keyring(key, result) => { self.receive_keyring(key, result, cx); return; }
            // Cada máquina responde por si: a troca do ativo não descarta a resposta.
            Payload::Presence(key, switched, result) => { self.receive_presence(key, switched, result, window, cx); return; }
            // Cada máquina tem a própria geração: a troca do ativo não derruba as listas das outras.
            Payload::Remote(generation, key, update) => {
                if generation == self.remote_gen {
                    // Os terminais vivos dela (evento novo ou stream caído) acertam o chip, os blocos e o painel.
                    let live = matches!(&update, servers::RemoteUpdate::Stream(Update::Offline(_)))
                        || matches!(&update, servers::RemoteUpdate::Stream(Update::Frame(frame)) if frame.event == "shortcut_terminals");
                    // Chaveiro dela: o evento próprio ou a queda do stream (o estado volta reenviado na reconexão).
                    let keyring = match &update {
                        servers::RemoteUpdate::Stream(Update::Offline(_)) => Some(false),
                        servers::RemoteUpdate::Stream(Update::Frame(frame)) if frame.event == "keyring" => keyring::locked(&frame.data),
                        _ => None,
                    };
                    // Recusada (401/403/410), a conexão termina sem stream e sem queda: o aviso velho sai aqui.
                    let login = match &update {
                        servers::RemoteUpdate::Stream(Update::Offline(_)) => Some(Vec::new()),
                        servers::RemoteUpdate::Sessions(Err(error)) if matches!(error.status, Some(401 | 403 | 410)) => Some(Vec::new()),
                        servers::RemoteUpdate::Stream(Update::Frame(frame)) if frame.event == "login_expiring" => login_expiring::parse(&frame.data),
                        _ => None,
                    };
                    // Pedidos do cofre e rascunhos de WhatsApp dela, com a mesma regra da queda: o stream caído apaga os dois.
                    let (vault, whatsapp) = match &update {
                        servers::RemoteUpdate::Stream(Update::Offline(_)) => (Some(None), Some(None)),
                        servers::RemoteUpdate::Stream(Update::Frame(frame)) => match frame.event.as_str() {
                            "vault" => (Some(Some(frame.data.clone())), None),
                            "whatsapp_outbox" => (None, Some(Some(frame.data.clone()))),
                            _ => (None, None),
                        },
                        _ => (None, None),
                    };
                    // Pedidos para ligar o assistente próprio, com a mesma regra da queda.
                    let own_requests = match &update {
                        servers::RemoteUpdate::Stream(Update::Offline(_)) => Some(None),
                        servers::RemoteUpdate::Sessions(Err(error)) if matches!(error.status, Some(401 | 403 | 410)) => Some(None),
                        servers::RemoteUpdate::Stream(Update::Frame(frame)) if frame.event == "own_assistant" => Some(Some(frame.data.clone())),
                        _ => None,
                    };
                    // Pedidos de aprovação das integrações MCP dela (quedas e 401/403/410; o frame `integrations_approvals` é validado e aplicado em `receive_remote`).
                    let integrations = match &update {
                        servers::RemoteUpdate::Stream(Update::Offline(_)) => Some(None),
                        servers::RemoteUpdate::Sessions(Err(error))
                            if matches!(error.status, Some(401 | 403 | 410)) =>
                        {
                            Some(None)
                        }
                        _ => None,
                    };
                    // Janelas flutuantes dela; o stream caído as tira (voltam reenviadas na reconexão).
                    let floats = match &update {
                        servers::RemoteUpdate::Stream(Update::Offline(_)) => Some(None),
                        servers::RemoteUpdate::Sessions(Err(error)) if matches!(error.status, Some(401 | 403 | 410)) => Some(None),
                        servers::RemoteUpdate::Stream(Update::Frame(frame)) if frame.event == "floats" => Some(Some(&frame.data)),
                        _ => None,
                    };
                    if let Some(data) = floats { self.set_ext_floats(&key, data, cx); }
                    // Pedido de navegador de uma sessão desta máquina chega pela lista dela, seja ela a ativa ou não.
                    let nav = match &update {
                        servers::RemoteUpdate::Stream(Update::Frame(frame)) if frame.event == "nav" => Some(frame.data.clone()),
                        _ => None,
                    };
                    // Menu, renomear, fechar e grupo das linhas desta máquina acompanham a lista dela como os da ativa.
                    let fresh = self.list_fresh(&key);
                    let (changed, gone, parents) = self.receive_remote(generation, key.clone(), update, cx);
                    if changed { self.notify_replies(&key, window); }
                    if self.window_tray.hidden {
                        if changed { self.window_tray.list_dirty = true; }
                        self.window_tray.remote_dirty.insert(key.clone());
                        if !gone.is_empty() {
                            self.window_tray.remote_closed.entry(key.clone()).or_default().extend(gone);
                        }
                        if live { self.window_tray.live_dirty.insert(key.clone()); }
                        if let Some(locked) = keyring { let _ = self.set_keyring(&key, locked, window, cx); }
                        if let Some(accounts) = login { let _ = self.set_login_expiring(&key, accounts, cx); }
                        if let Some(data) = vault { let _ = self.set_vault_requests(&key, data.as_ref(), window, cx); }
                        if let Some(data) = integrations { let _ = self.set_integration_requests(&key, data.as_ref(), cx); }
                        if let Some(data) = whatsapp { let _ = self.set_whatsapp_outbox(&key, data.as_ref(), cx); }
                        if let Some(data) = own_requests { let _ = self.set_own_requests(&key, data.as_ref(), cx); }
                        if let Some(data) = nav { self.receive_nav(&key, data, window, cx); }
                        return;
                    }
                    // Sem `changed`: a mesma frase de erro pode trocar de "sem resposta" para "recusado".
                    self.sync_updater_offline(cx);
                    if changed {
                        self.tour_dirty = true;
                        self.sidebar_sessions_changed(window, cx);
                        // Servidor desta máquina fora do ativo: as pastas das sessões dele também vão direto ao disco.
                        self.resolve_local_dirs(cx);
                    }
                    self.remote_changed(&key, window, cx);
                    if changed {
                        let mut areas = if self.new_chat_screen() && self.central_enabled() {
                            panes::AreaSet::NAV | panes::AreaSet::BOTTOM
                        } else {
                            panes::AreaSet::NAV
                        };
                        if self.subagents_shown(&key, &parents, fresh) { areas |= panes::AreaSet::CONVERSATION | panes::AreaSet::SIDE; }
                        if self.should_filter_child_chatter()
                            && self.coord_known_children() != *self.conversation.known_children()
                        {
                            self.sync_rows(cx);
                            areas |= panes::AreaSet::CONVERSATION;
                        }
                        self.notify_areas(areas, cx);
                    }
                    // Depois do `follow_open`: a aberta que fechou de vez já saiu da seleção.
                    self.forget_closed(&key, &gone, cx);
                    if live { self.live_changed(&key, window, cx); }
                    if let Some(locked) = keyring && self.set_keyring(&key, locked, window, cx) {
                        self.notify_areas(panes::AreaSet::NAV, cx);
                    }
                    if let Some(accounts) = login && self.set_login_expiring(&key, accounts, cx) {
                        self.notify_areas(panes::AreaSet::NAV, cx);
                    }
                    if let Some(data) = vault && self.set_vault_requests(&key, data.as_ref(), window, cx) {
                        self.notify_areas(panes::AreaSet::NAV, cx);
                    }
                    if let Some(data) = integrations && self.set_integration_requests(&key, data.as_ref(), cx) {
                        self.notify_areas(panes::AreaSet::NAV, cx);
                    }
                    if let Some(data) = whatsapp && self.set_whatsapp_outbox(&key, data.as_ref(), cx) == Some(true) {
                        self.notify_areas(panes::AreaSet::NAV, cx);
                    }
                    if let Some(data) = own_requests && self.set_own_requests(&key, data.as_ref(), cx) {
                        self.notify_areas(panes::AreaSet::NAV, cx);
                    }
                    if let Some(data) = nav { self.receive_nav(&key, data, window, cx); }
                }
                return;
            }
            payload => payload,
        };
        if !delivery_is_current(envelope.connection, envelope.selection, self.connection, self.selection) { return; }
        let is_chat = envelope.selection.is_some();
        // A conversa só é refeita quando o chat mudou, e a janela só redesenha quando algo visível mudou:
        // ping, lista e estatísticas chegam o tempo todo e não mexem nas linhas.
        let selection = self.selection;
        let (mut rows, mut visible, mut tail, mut keep_end) = (false, true, false, false);
        let mut resume_message_jump = false;
        let mut notify_areas: Option<panes::AreaSet> = None;
        match payload {
            Payload::Terminal(reply) => {
                // Bytes do terminal repintam por conta própria (`receive_terminal`), sem acordar as áreas guardadas.
                visible = !matches!(reply, terminal::Reply::Socket(_, _, _, Ok(crate::ws::Event::Data(_))));
                notify_areas = match &reply {
                    terminal::Reply::Probe(..)
                    | terminal::Reply::Shell(..)
                    | terminal::Reply::Socket(..)
                    | terminal::Reply::HangarClosed(..) => Some(panes::AreaSet::NONE),
                    terminal::Reply::List(..)
                    | terminal::Reply::CodeList(..)
                    | terminal::Reply::Closed(..) => Some(panes::AreaSet::SIDE | panes::AreaSet::BOTTOM),
                    terminal::Reply::Hangar(..) => None,
                };
                let open_server = self.open_server();
                let shows_pane_before = self.selected.as_ref()
                    .is_some_and(|s| self.terminal.as_ref().is_some_and(|p| p.shows_pane_of(&open_server, &s.name)));
                self.receive_terminal(reply, window, cx);
                let open_server = self.open_server();
                let shows_pane_after = self.selected.as_ref()
                    .is_some_and(|s| self.terminal.as_ref().is_some_and(|p| p.shows_pane_of(&open_server, &s.name)));
                if shows_pane_before != shows_pane_after {
                    visible = true;
                    if let Some(areas) = &mut notify_areas {
                        *areas |= panes::AreaSet::BOTTOM;
                    }
                }
            }
            Payload::Mentions(seq, result) => {
                notify_areas = Some(panes::AreaSet::BOTTOM);
                self.receive_mentions(seq, result, cx);
            }
            Payload::AgentModels(server, result, last) => {
                notify_areas = Some(panes::AreaSet::BOTTOM);
                self.receive_agent_models(server, result, last, cx);
            }
            Payload::Sessions(Ok(sessions)) => {
                // A Central (Beta) desenha a caixa de atenção na área de baixo com esta mesma lista.
                notify_areas = Some(if self.new_chat_screen() && self.central_enabled() {
                    panes::AreaSet::NAV | panes::AreaSet::TOP | panes::AreaSet::BOTTOM
                } else {
                    panes::AreaSet::NAV | panes::AreaSet::TOP
                });
                let selected_before = self.selected.clone();
                let fresh = self.list_fresh(&self.active_key());
                self.account.credential_answered(self.active_key(), false);
                self.list_error = None;
                self.list_down_since = None;
                self.first_list_arrived(true, window);
                if let Some((address, token, typed)) = self.unsaved_connection.take() {
                    if typed { self.readded.insert(servers::norm(&address)); }
                    let known = self.servers.iter().any(|s| servers::norm(&s.address) == servers::norm(&address));
                    let label = if known { String::new() } else { servers::default_label(&address) };
                    // O Connect aprendido antes de a entrada existir não passou por `remember_connect`.
                    let (connect, connect_refused) = api::route::connect_known(&address);
                    servers::upsert(&mut self.servers, servers::ServerEntry { id: servers::new_id(), label, address, token, disabled: false, invite: false, lan: None, ephemeral: false,
                        connect, connect_refused, ..Default::default() });
                    // Disco fora da thread da janela; só a falha volta.
                    self.persist_servers();
                    self.sync_updater(cx);
                }
                let sessions = self.settings_ui.bench.split_sessions(&self.active_key(), sessions).0;
                let list = self.linked.split(&self.active_key(), &self.sessions, sessions);
                self.replace_sessions(list.sessions, list.gone, window, cx);
                if self.subagents_shown(&self.active_key(), &list.parents, fresh) && let Some(areas) = &mut notify_areas { *areas |= panes::AreaSet::CONVERSATION | panes::AreaSet::SIDE; }
                if self.should_filter_child_chatter()
                    && self.coord_known_children() != *self.conversation.known_children()
                {
                    self.sync_rows(cx);
                    if let Some(areas) = &mut notify_areas {
                        *areas |= panes::AreaSet::CONVERSATION;
                    }
                }
                let active = self.active_key();
                self.notify_replies(&active, window);
                if self.selected != selected_before {
                    notify_areas = None;
                }
                self.schedule_post_connect(window, cx);
                // Primeira lista desta conexão: liga a troca de servidor e a abertura do app.
                self.refresh_voice_gate(cx);
                if self.voice.open && self.voice.settings_open { self.refresh_voice_memory(); }
                if let Some(name) = self.pending_open.take()
                    && let Some(session) = self.target_session(&sidebar::Target::new(&self.active_key(), &name)).cloned() {
                    self.select(session, window, cx);
                }
            }
            Payload::LocalTokenRecovered { address, token, sessions } => {
                crate::log_line("token salvo recusado no servidor local; reconectando com o token da instalação local");
                self.address.update(cx, |input, cx| input.set_value(address, window, cx));
                self.token.update(cx, |input, cx| input.set_value(token, window, cx));
                self.ready_sessions = Some(sessions);
                self.connect(window, cx);
                notify_areas = None;
            }
            Payload::Sessions(Err(error)) => {
                notify_areas = Some(panes::AreaSet::NAV | panes::AreaSet::TOP);
                // Recusada, a conexão termina sem stream (nem a queda que limparia): o aviso velho ficaria sem quem o atualize.
                if matches!(error.status, Some(401 | 403 | 410)) {
                    let key = self.active_key();
                    self.set_login_expiring(&key, Vec::new(), cx);
                    self.clear_music(&key, cx);
                }
                if error.status == Some(401) { self.account.credential_answered(self.active_key(), true); }
                self.pending_open = None;
                self.first_list_arrived(false, window);
                if self.auth_lost(&error) {
                    let key = self.active_key();
                    if self.set_own_requests(&key, None, cx) { self.redraw(panes::Area::Nav, cx); }
                    if self.set_integration_requests(&key, None, cx) {
                        self.redraw(panes::Area::Nav, cx);
                    }
                    self.set_ext_floats(&key, None, cx);
                    self.open_connection(window, cx);
                    self.error = Some(Self::failure(&error));
                } else {
                    self.schedule_post_connect(window, cx);
                }
                self.list_error = Some(self.active_failure(&error));
                self.list_down_since.get_or_insert_with(Instant::now);
            }
            Payload::Stream(Update::Online) => {
                notify_areas = Some(if is_chat { panes::AreaSet::CONVERSATION | panes::AreaSet::BOTTOM | panes::AreaSet::SIDE } else { panes::AreaSet::NAV | panes::AreaSet::TOP });
                if is_chat {
                    api::open_trace(|| "sse online".into());
                    self.system_notifications.reset_stream();
                    self.pending_chat.retain(|(update, _)| !matches!(update, ChatUpdate::State(_)));
                    self.chat_online = true;
                    self.chat.new_connection();
                    self.error = None;
                    if !self.history_started {
                        let keep_hidden = self.replace_on_history && (!self.chat.events.is_empty() || !self.row_ids.is_empty());
                        self.load_history(cx);
                        if keep_hidden { self.set_loading(false); }
                    }
                    if self.held_history.is_some() { self.arm_history_hold(window, cx); }
                    // O evento `visual` não volta no retrato: o par feito com o stream fora só aparece relendo a lista,
                    // mas sem furar o adiamento inicial da sessão enquanto o histórico ou o primeiro quadro não assentaram.
                    if !self.in_tab_preview && !self.loading && !self.deferred_session.visual_deferred(self.selection) {
                        self.visual_event(window, cx);
                    }
                } else {
                    let back = !self.list_online;
                    self.list_online = true;
                    self.list_down_since = None;
                    if back { self.server_back(window, cx); }
                    // A lista pode chegar só pelo stream (a primeira leitura falhou com o backend subindo): sem esta leitura
                    // o botão da voz nasce escondido e nenhuma reconexão o traz de volta.
                    self.refresh_voice_gate(cx);
                }
            }
            Payload::Stream(Update::CaughtUp) => {
                if is_chat {
                    api::open_trace(|| "sse caught up".into());
                    self.stream_caught_up = true;
                    self.hold_expired = false;
                    self.release_held_history(window, cx);
                    if self.revalidate_after_online
                        && self.history_installed
                        && self.chat_online
                        && !self.history_task.as_ref().is_some_and(|task| !task.is_finished())
                    {
                        // O `Online` chega com o ping, antes de o hub assinar; só depois do replay a releitura
                        // sobrepõe com certeza o que o `backfill=16` cobriu.
                        self.revalidate_after_online = false;
                        self.load_history_kind(HistoryKind::Revalidate, cx);
                    }
                }
                visible = false;
            }
            Payload::Stream(Update::Offline(error)) => {
                notify_areas = Some(if is_chat { panes::AreaSet::CONVERSATION | panes::AreaSet::BOTTOM | panes::AreaSet::SIDE } else { panes::AreaSet::NAV | panes::AreaSet::TOP });
                // Sem stream, nada mais vem assentar a conversa: o histórico guardado entra já.
                if is_chat {
                    self.hold_expired = true;
                    self.release_held_history(window, cx);
                }
                if if is_chat { self.chat_auth_lost(&error) } else { self.auth_lost(&error) } {
                    self.open_connection(window, cx);
                    self.error = Some(Self::failure(&error));
                }
                if is_chat { self.chat_online = false; self.error = Some(self.chat_failure(&error)); }
                else {
                    self.list_online = false;
                    self.list_error = Some(self.active_failure(&error));
                    self.list_down_since.get_or_insert_with(Instant::now);
                    let server = self.active_key();
                    if self.set_keyring(&server, false, window, cx) { self.redraw(panes::Area::Nav, cx); }
                    if self.set_login_expiring(&server, Vec::new(), cx) { self.redraw(panes::Area::Nav, cx); }
                    if self.set_vault_requests(&server, None, window, cx) { self.redraw(panes::Area::Nav, cx); }
                    if self.set_integration_requests(&server, None, cx) { self.redraw(panes::Area::Nav, cx); }
                    if self.set_whatsapp_outbox(&server, None, cx) == Some(true) { self.redraw(panes::Area::Nav, cx); }
                    if self.set_own_requests(&server, None, cx) { self.redraw(panes::Area::Nav, cx); }
                    self.set_ext_floats(&server, None, cx);
                    if self.clear_music(&server, cx) { self.redraw(panes::Area::Nav, cx); }
                    // Stream da lista caído: o chip e os blocos não mostram terminal velho dele.
                    if !std::mem::take(&mut self.live_terms).is_empty() {
                        let server = self.active_key();
                        self.live_changed(&server, window, cx);
                    }
                }
            }
            Payload::Stream(Update::Frames(batch)) => {
                let mut all_applied = true;
                if is_chat {
                    let mut changes = Vec::with_capacity(batch.frames.len());
                    for crate::api::sse::Wire { event, data, id } in batch.frames {
                        let (applied, changed) = self.accept_chat_frame(&event, data, &id, window, cx);
                        changes.push(changed);
                        // Como no quadro avulso: o que vem depois do quadro recusado volta na reconexão.
                        if !applied { all_applied = false; break; }
                    }
                    let (any_rows, any_visible, only_tail, any_bottom) = merge_batch_changes(&changes);
                    (rows, visible, tail) = (any_rows, any_visible, only_tail);
                    if any_bottom { self.redraw(panes::Area::Bottom, cx); }
                    // Lote com prévia ao vivo e outra mudança de tela: as linhas do fim também se refazem.
                    if changes.contains(&Changed::Tail) && !any_rows && !only_tail {
                        self.sync_tail_rows(cx);
                        self.redraw(panes::Area::Conversation, cx);
                    }
                } else {
                    visible = false;
                }
                let _ = batch.applied.send(all_applied);
            }
            Payload::Stream(Update::Frame(frame)) => {
                let applied = if is_chat {
                    let queue_before = self.pending_count();
                    let (applied, changed) = self.accept_chat_frame(&frame.event, frame.data, &frame.id, window, cx);
                    (rows, visible, tail) = (changed == Changed::Rows, !matches!(changed, Changed::Nothing | Changed::Bottom), changed == Changed::Tail);
                    if changed == Changed::Bottom { self.redraw(panes::Area::Bottom, cx); }
                    notify_areas = Some(if changed == Changed::Rows {
                        let mut areas = panes::AreaSet::CONVERSATION | panes::AreaSet::BOTTOM;
                        if self.pending_count() != queue_before {
                            areas |= panes::AreaSet::SIDE;
                        }
                        areas
                    } else {
                        panes::AreaSet::CONVERSATION | panes::AreaSet::BOTTOM | panes::AreaSet::SIDE
                    });
                    applied
                } else if frame.event == "sessions" {
                    notify_areas = Some(panes::AreaSet::NAV);
                    match read_sessions(&frame.data) {
                        Some(sessions) => {
                            let (sessions, bench_moved) = self.settings_ui.bench.split_sessions(&self.active_key(), sessions);
                            if bench_moved && self.bench_page_open() { cx.notify(); }
                            let fresh = self.list_fresh(&self.active_key());
                            let linked_subagents::ListSplit { sessions, gone, parents } = self.linked.split(&self.active_key(), &self.sessions, sessions);
                            let changed = !parents.is_empty() || self.sessions != sessions;
                            if self.window_tray.hidden {
                                if changed {
                                    if self.window_tray.hidden_focused_tab.is_none() {
                                        self.window_tray.hidden_focused_tab = self.visible_order(cx).into_iter().enumerate()
                                            .find_map(|(ix, target)| {
                                                if !self.is_active_key(&target.server) { return None; }
                                                let focus = self.row_focus(&target)?;
                                                focus.is_focused(window).then(|| (ix, target.name, focus.downgrade()))
                                            });
                                    }
                                    self.window_tray.closed_sessions.extend(gone);
                                    self.sessions = sessions;
        self.pair_access.dirty = true;
        self.pair_access.active_read = Some(self.connection);
                                    self.migrate_opening_sessions();
                                    self.window_tray.list_dirty = true;
                                    // Janela escondida é justamente quando o aviso importa.
                                    let active = self.active_key();
                                    self.notify_replies(&active, window);
                                }
                                self.list_error = None;
                                visible = false;
                                true
                            } else {
                                // Lista igual à que está na tela não redesenha a janela nem refaz sidebar/visibilidade/tour.
                                visible = self.list_error.is_some() || changed;
                                self.list_error = None;
                                let selected_before = self.selected.clone();
                                if changed {
                                    self.replace_sessions(sessions, gone, window, cx);
                                    let active = self.active_key();
                                    self.notify_replies(&active, window);
                                } else {
                                    // A sessão aberta que sumiu numa troca de conta só se resolve no prazo: lista igual também conta.
                                    if self.open_api.is_none() && self.selected_target().is_some_and(|t| self.sidebar.moving.contains_key(&t)) {
                                        let list = self.sessions.clone();
                                        self.follow_open(&list, window, cx);
                                    }
                                    if self.tour_planner.list_read() { self.tour_dirty = true; }
                                }
                                // Se a sessão aberta mudou (pré-thread, estado/problema, contadores Git, conta, rótulo), invalida todas as áreas.
                                if self.selected != selected_before {
                                    notify_areas = None;
                                } else if changed && self.new_chat_screen() && self.central_enabled() {
                                    notify_areas = Some(panes::AreaSet::NAV | panes::AreaSet::BOTTOM);
                                }
                                if self.subagents_shown(&self.active_key(), &parents, fresh) && let Some(areas) = &mut notify_areas { *areas |= panes::AreaSet::CONVERSATION | panes::AreaSet::SIDE; }
                                true
                            }
                        }
                        None => { self.list_error = Some(tr("invalid_response")); false }
                    }
                } else if frame.event == "list_error" {
                    notify_areas = Some(panes::AreaSet::NAV);
                    visible = apply_list_error(!self.sessions.is_empty(), &mut self.list_error, &frame.data, crate::log_line);
                    true
                }
                else if frame.event == "nav" { let server = self.active_key(); self.receive_nav(&server, frame.data, window, cx); visible = false; true }
                else if frame.event == "keyring" {
                    notify_areas = Some(panes::AreaSet::NAV);
                    let server = self.active_key();
                    let state = keyring::locked(&frame.data);
                    visible = state.is_some_and(|locked| self.set_keyring(&server, locked, window, cx));
                    state.is_some()
                }
                else if frame.event == "login_expiring" {
                    notify_areas = Some(panes::AreaSet::NAV);
                    let server = self.active_key();
                    let read = login_expiring::parse(&frame.data);
                    let known = read.is_some();
                    visible = read.is_some_and(|accounts| self.set_login_expiring(&server, accounts, cx));
                    known
                }
                else if frame.event == "vault" {
                    notify_areas = Some(panes::AreaSet::NAV);
                    let server = self.active_key();
                    visible = self.set_vault_requests(&server, Some(&frame.data), window, cx);
                    vault_requests::parse(&frame.data).is_some()
                }
                else if frame.event == "own_assistant" {
                    notify_areas = Some(panes::AreaSet::NAV);
                    let server = self.active_key();
                    visible = self.set_own_requests(&server, Some(&frame.data), cx);
                    own_assistant::requests::parse(&frame.data).is_some()
                }
                else if frame.event == "integrations_approvals" {
                    notify_areas = Some(panes::AreaSet::NAV);
                    let server = self.active_key();
                    visible = self.set_integration_requests(&server, Some(&frame.data), cx);
                    integration_requests::parse(&frame.data).is_some()
                }
                else if frame.event == "whatsapp_outbox" {
                    notify_areas = Some(panes::AreaSet::NAV);
                    let server = self.active_key();
                    let read = self.set_whatsapp_outbox(&server, Some(&frame.data), cx);
                    visible = read == Some(true);
                    read.is_some()
                }
                else if frame.event == "assistant" {
                    notify_areas = Some(panes::AreaSet::TOP);
                    let server = self.active_key();
                    let read = self.assistant_event(&server, &frame.data, cx);
                    visible = read == Some(true);
                    read.is_some()
                }
                // O player toca neste computador: só o quadro do servidor de loopback vale.
                else if frame.event == "music" {
                    notify_areas = Some(panes::AreaSet::NAV);
                    visible = self.receive_music(&self.active_key(), Self::is_this_machine(self.api.as_ref()), &frame.data, cx);
                    true
                }
                else if frame.event == "tags" {
                    notify_areas = Some(panes::AreaSet::NAV);
                    let server = self.active_key();
                    let stored = tags::store(&mut self.tags, &server, &frame.data);
                    visible = stored == Some(true);
                    stored.is_some()
                }
                // Janela flutuante dos plugins externos: desenhada na raiz, sem área guardada.
                else if frame.event == "floats" {
                    notify_areas = Some(panes::AreaSet::NONE);
                    let server = self.active_key();
                    let read = self.set_ext_floats(&server, Some(&frame.data), cx);
                    visible = read == Some(true);
                    read.is_some()
                }
                else if frame.event == "notice_ignores" {
                    notify_areas = Some(panes::AreaSet::CONVERSATION | panes::AreaSet::BOTTOM);
                    let server = self.active_key();
                    let stored = notice_line::store(&mut self.notice_ignores, &server, &frame.data);
                    visible = stored == Some(true);
                    if visible { self.notice_ignores_changed(&server, cx); }
                    stored.is_some()
                }
                else if frame.event == "hide_children" {
                    notify_areas = Some(panes::AreaSet::NAV);
                    let server = self.active_key();
                    let read = self.hide_children_event(&server, &frame.data, cx);
                    visible = read == Some(true);
                    read.is_some()
                }
                // A pílula da Bancada na barra de cima, a página dela aberta e o aviso do fim da rodada.
                else if frame.event == "bench" {
                    notify_areas = Some(panes::AreaSet::TOP);
                    let server = self.active_key();
                    let read = self.bench_event(&server, &frame.data, cx);
                    visible = read == Some(true);
                    read.is_some()
                }
                // Chip das linhas e releitura da revisão da sessão aberta (no desenho do painel lateral, pedido aqui).
                else if frame.event == "work_reviews" {
                    notify_areas = Some(panes::AreaSet::NAV | panes::AreaSet::SIDE);
                    let server = self.active_key();
                    let stored = work_review::store(&mut self.work_reviews, &server, &frame.data);
                    visible = stored == Some(true);
                    if visible { self.work_reviews_changed(&server, cx); }
                    stored.is_some()
                }
                // Com celular conectado, a dica do "No PC / Fora".
                else if frame.event == "devices" {
                    notify_areas = Some(panes::AreaSet::NONE);
                    visible = crate::tour::has_phone(&frame.data) && self.offer_tip(crate::tour::steps::PRESENCE);
                    true
                }
                else if frame.event == "shortcut_terminals" {
                    notify_areas = Some(panes::AreaSet::NAV | panes::AreaSet::SIDE);
                    let list = terminal::parse_live_terms(&frame.data);
                    // Lista igual à de antes não redesenha; o tempo de "rodando" anda pelo relógio próprio.
                    if list != self.live_terms {
                        self.live_terms = list;
                        let server = self.active_key();
                        if self.window_tray.hidden {
                            self.window_tray.live_dirty.insert(server);
                            visible = false;
                        } else {
                            self.live_changed(&server, window, cx);
                        }
                    } else { visible = false; }
                    true
                }
                else { visible = false; true };
                let _ = frame.applied.send(applied);
            }
            // Página que a tela não sabe emendar (o evento saiu dela, ou a ordem diverge): só a janela inteira resolve.
            Payload::History(revision, req_id, _, HistoryKind::Older, Ok(history)) if revision == self.revision && req_id == self.history_req_id
                && (self.replace_on_history || !self.chat.older_page_fits(history.events.as_deref().unwrap_or_default())) => {
                self.history_task = None;
                self.load_history_kind(HistoryKind::Manual, cx);
                visible = false;
            }
            Payload::History(revision, req_id, limit, kind, result) if revision == self.revision
                && req_id == self.history_req_id
                && (limit == self.history_limit
                    || (kind == HistoryKind::Revalidate && limit == HISTORY_PAGE && (self.history_limit == 0 || self.history_limit > HISTORY_PAGE)))
                && !self.stream_caught_up && self.held_history.is_none()
                && match &result {
                    Ok(_) if !self.history_installed => true,
                    Ok(history) => !self.replace_on_history
                        && history.events.as_ref().is_some_and(|events| {
                            !events.is_empty() && !self.chat.events.is_empty() && !self.chat.overlaps_history(events)
                        }),
                    Err(_) => false,
                } => {
                api::open_trace(|| "history held".into());
                self.held_history = Some(Envelope { connection: envelope.connection, selection: envelope.selection,
                    payload: Payload::History(revision, req_id, limit, kind, result) });
                // Antes do stream conectar o prazo não corre: ele mede a entrega inicial, que ainda não começou.
                if self.chat_online { self.arm_history_hold(window, cx); }
                visible = false;
            }
            Payload::History(revision, req_id, limit, kind, result) if revision == self.revision
                && req_id == self.history_req_id
                && (limit == self.history_limit
                    || (kind == HistoryKind::Revalidate && limit == HISTORY_PAGE && (self.history_limit == 0 || self.history_limit > HISTORY_PAGE))) => {
                let tail_revalidate = kind == HistoryKind::Revalidate && limit != self.history_limit;
                let was_installed = self.history_installed;
                let was_loading = self.loading;
                let prev_has_older = self.has_older;
                // Só a resposta aceita da janela atual pode continuar o salto, depois da projeção das linhas.
                resume_message_jump = std::mem::take(&mut self.follow.waiting_for_message) && result.is_ok();
                let had_error = self.error.is_some();
                self.history_task = None;
                self.set_loading(false);
                api::open_trace(|| "history on ui thread".into());
                match result {
                    Ok(history) => {
                        self.history_fallback = None;
                        if limit == HISTORY_PAGE { self.tail_etag = history.etag.clone(); }
                        if !tail_revalidate { self.etag = history.etag; }
                        // 304 Not Modified em conversa já restaurada do cache: nada mudou, zero retrabalho de UI.
                        if history.events.is_none() && was_installed && !self.replace_on_history && self.pending_chat.is_empty() {
                            if self.chat_online { self.error = None; }
                            let cleared_error = had_error && self.error.is_none();
                            if !tail_revalidate && limit < HISTORY_PAGE && self.has_older {
                                self.history_fallback = Some((limit, self.has_older));
                                self.history_limit = HISTORY_PAGE;
                                self.etag = None;
                                self.load_history_kind(HistoryKind::Expand, cx);
                                self.has_older = false;
                            } else if self.revalidate_after_online && self.stream_replayed() {
                                self.revalidate_after_online = false;
                                self.load_history_kind(HistoryKind::Revalidate, cx);
                            }
                            let mut areas = panes::AreaSet::NONE;
                            if prev_has_older != self.has_older { areas |= panes::AreaSet::CONVERSATION; }
                            if cleared_error { areas |= panes::AreaSet::BOTTOM; }
                            if self.history_settled() && self.media_waiting_history() { areas |= panes::AreaSet::SIDE; }
                            if areas == panes::AreaSet::NONE { visible = false; } else { notify_areas = Some(areas); }
                        } else {
                            let mut replaced = false;
                            let mut merge_result = crate::chat::MergeResult::Unchanged;
                            let mut retry_expanded = false;
                            let delivery_before = self.selected_key().map(|key| (
                                self.delivery.footer_outcome(&key).cloned(),
                                self.delivery.outcome(&key).cloned(),
                                self.delivery.awaiting_echo_count(&key),
                                self.delivery.note_suppressed(&key),
                            ));
                            if let Some(events) = history.events {
                                if !tail_revalidate {
                                    // A emenda conta a mais na página anterior.
                                    let full = if kind == HistoryKind::Older { HISTORY_PAGE + 1 } else { limit };
                                    self.has_older = limit > 0 && events.len() >= full;
                                }
                                if let Some(key) = self.selected_key() && let Some(arrived) = self.delivery.confirm_history(&key, &events) {
                                    self.uncertain_arrived(&key, arrived, window, cx);
                                }
                                // Troca de harness em curso ainda pode devolver lista vazia por um instante: mantém o que está na tela.
                                let mid_handoff = self.replace_on_history && events.is_empty()
                                    && self.selected.as_ref().is_some_and(in_active_handoff);
                                if !mid_handoff && kind != HistoryKind::Older { self.seed_input_history(&events, !tail_revalidate && !self.has_older); }
                                if self.replace_on_history {
                                    if mid_handoff {
                                        self.history_started = false;
                                        self.schedule_replace_retry(window, cx);
                                    } else {
                                        self.replace_on_history = false;
                                        self.replace_retry = 0;
                                        replaced = true;
                                        merge_result = crate::chat::MergeResult::Events;
                                        let cleared = events.is_empty();
                                        self.chat.replace_history(events);
                                        if cleared {
                                            self.rich.clear();
                                            self.pages.clear(cx);
                                            self.follow_reset();
                                        }
                                    }
                                } else if was_installed
                                    && !self.chat.events.is_empty()
                                    && !events.is_empty()
                                    && !self.chat.overlaps_history(&events)
                                {
                                    if self.revalidate_after_online {
                                        // Página lida antes de o hub assinar não prova que o que o stream entregou é velho,
                                        // nem com o stream caído: fica de fora, e a releitura depois do `CaughtUp` (sem ETag,
                                        // também o da reconexão) traz a janela certa.
                                        if tail_revalidate { self.tail_etag = None; } else { self.etag = None; }
                                        api::open_trace(|| "history skipped".into());
                                    } else if tail_revalidate {
                                        // A janela expandida (`limit=0` ou `>400`) ficou sem sobreposição com a cauda de 400
                                        // (ex.: >400 eventos novos enquanto fechada e SSE caiu antes de ligar): preserva a janela
                                        // instalada e pede releitura com o limite original sem truncar para 400.
                                        self.etag = None;
                                        self.tail_etag = None;
                                        retry_expanded = true;
                                        api::open_trace(|| "history tail gap -> expand".into());
                                    } else {
                                        // Mesmo após o replay do SSE, o snapshot do cache ficou atrás da janela nova: substitui sem inverter a ordem.
                                        replaced = true;
                                        merge_result = crate::chat::MergeResult::Events;
                                        self.chat.replace_stale_history(events);
                                    }
                                } else {
                                    merge_result = if kind == HistoryKind::Older { self.chat.prepend_page(events) } else { self.chat.merge_history(events) };
                                }
                                // O histórico do campo se emenda pelas mensagens mais novas, que a página anterior sozinha não tem.
                                if kind == HistoryKind::Older {
                                    let events = std::mem::take(&mut self.chat.events);
                                    self.seed_input_history(&events, !self.has_older);
                                    self.chat.events = events;
                                }
                                api::open_trace(|| "history merged".into());
                                if self.chat.preview.text.is_empty() {
                                    self.cancel_preview_drop();
                                    self.clear_visible_preview();
                                }
                            }
                            let events_changed = merge_result == crate::chat::MergeResult::Events;
                            let live_changed = merge_result == crate::chat::MergeResult::LiveOnly;
                            if was_installed && !replaced && !events_changed && !self.replace_on_history && self.pending_chat.is_empty() {
                                // Revalidação devolveu 200 OK com os mesmos eventos já na tela: evita `sync_rows`, mas
                                // sincroniza linhas ao vivo se necessário e redesenha áreas afetadas.
                                if self.chat_online { self.error = None; }
                                if live_changed { self.sync_tail_rows(cx); }
                                if retry_expanded {
                                    self.load_history_kind(HistoryKind::Expand, cx);
                                } else if !tail_revalidate && limit < HISTORY_PAGE && self.has_older {
                                    self.history_fallback = Some((limit, self.has_older));
                                    self.history_limit = HISTORY_PAGE;
                                    self.etag = None;
                                    self.load_history_kind(HistoryKind::Expand, cx);
                                    self.has_older = false;
                                } else if self.revalidate_after_online && self.stream_replayed() {
                                    self.revalidate_after_online = false;
                                    self.load_history_kind(HistoryKind::Revalidate, cx);
                                }
                                let cleared_error = had_error && self.error.is_none();
                                let delivery_changed = delivery_before
                                    != self.selected_key().map(|key| (
                                        self.delivery.footer_outcome(&key).cloned(),
                                        self.delivery.outcome(&key).cloned(),
                                        self.delivery.awaiting_echo_count(&key),
                                        self.delivery.note_suppressed(&key),
                                    ));
                                let media_wake = (kind == HistoryKind::Manual && limit == 0)
                                    || (self.history_settled() && self.media_waiting_history());
                                let conv_changed = live_changed
                                    || was_loading != self.loading
                                    || prev_has_older != self.has_older
                                    || matches!(kind, HistoryKind::Manual | HistoryKind::Older);
                                let mut areas = panes::AreaSet::NONE;
                                if conv_changed { areas |= panes::AreaSet::CONVERSATION; }
                                if cleared_error || delivery_changed { areas |= panes::AreaSet::BOTTOM; }
                                if media_wake { areas |= panes::AreaSet::SIDE; }
                                if areas == panes::AreaSet::NONE { visible = false; } else { notify_areas = Some(areas); }
                            } else {
                                rows = true;
                                notify_areas = Some(panes::AreaSet::CONVERSATION | panes::AreaSet::BOTTOM | panes::AreaSet::SIDE);
                                let first = !self.history_installed;
                                // A janela inteira que veio por baixo da primeira página.
                                keep_end = !first && limit == HISTORY_PAGE && !tail_revalidate;
                                self.history_installed = true;
                                // Reconstrói a projeção após troca de histórico antes de drenar `pending_chat`, para que
                                // `sync_tail_rows` nunca leia índices antigos sobre a nova lista de eventos.
                                if replaced { self.sync_rows(cx); }
                                if !self.replace_on_history {
                                    for (update, received_at) in std::mem::take(&mut self.pending_chat) {
                                        self.apply_chat_update(update, received_at, window, cx);
                                    }
                                }
                                api::open_trace(|| "pending applied".into());
                                // Stream que caiu enquanto a página vinha: o aviso dele fica.
                                if self.chat_online { self.error = None; }
                                self.ensure_commands(false, cx);
                                self.discover_plan();
                                // A primeira conta de subagentes espera a conversa chegar, como o `aoAquecer` do web.
                                if first || replaced { self.restart_subagent_count(cx); }
                                if first || replaced { self.request_name_and_description(first); }
                                // Primeira página cheia: a janela inteira vem por baixo, sem aviso de carregando e sem o
                                // "Carregar anteriores" de uma janela que já está crescendo.
                                if retry_expanded {
                                    self.load_history_kind(HistoryKind::Expand, cx);
                                } else if first && limit < HISTORY_PAGE && self.has_older {
                                    self.history_fallback = Some((limit, self.has_older));
                                    self.history_limit = HISTORY_PAGE;
                                    self.etag = None;
                                    self.load_history_kind(HistoryKind::Expand, cx);
                                    self.has_older = false;
                                } else if self.revalidate_after_online && self.stream_replayed() {
                                    // Página curta lida antes do `Online` do SSE: revalida com ETag após a assinatura para fechar qualquer lacuna.
                                    self.revalidate_after_online = false;
                                    self.load_history_kind(HistoryKind::Revalidate, cx);
                                }
                            }
                        }
                    }
                    Err(error) => {
                        let restored_window = if let Some((prev_limit, prev_has_older)) = self.history_fallback.take() {
                            (self.history_limit, self.has_older) = (prev_limit, prev_has_older);
                            true
                        } else if limit == 0 {
                            (self.history_limit, self.has_older) = (HISTORY_PAGE, true);
                            true
                        } else {
                            false
                        };
                        if limit == 0 {
                            let owner = self.selected_key().map(|key| (key, self.revision));
                            self.media_panel.full_history_failed(owner, Self::failure(&error));
                        }
                        if error.status == Some(404) {
                            if let Some(api) = self.session_api() {
                                let tx = self.tx.clone();
                                let connection = self.connection;
                                // Sessão de outra máquina: a lista relida é a dela, e a aberta a acompanha por `remote_changed`.
                                let remote = self.open_key().map(|key| (self.remote_gen, key));
                                self.runtime.spawn(async move {
                                    let result = api.sessions().await;
                                    let payload = match remote {
                                        Some((generation, key)) => Payload::Remote(generation, key, servers::RemoteUpdate::Sessions(result)),
                                        None => Payload::Sessions(result),
                                    };
                                    let _ = tx.send(Envelope { connection, selection: None, payload }).await;
                                });
                            }
                        }
                        // Falha transitória de revalidação/expansão em segundo plano com a conversa já visível e SSE ativo
                        // vai só para o log (não exibe faixa de erro bloqueante na tela).
                        let quiet_bg = matches!(kind, HistoryKind::Revalidate | HistoryKind::Expand)
                            && was_installed
                            && self.chat_online
                            && !self.replace_on_history;
                        if quiet_bg {
                            crate::log_line(&format!("history em segundo plano (limit={limit}) falhou: {}", Self::failure(&error)));
                            if let Some(api) = self.session_api() {
                                let _runtime = self.runtime.enter();
                                let code = match error.status {
                                    Some(status) => status.to_string(),
                                    None if error.detail == "invalid_response" => "json_invalido".into(),
                                    None => "conexao".into(),
                                };
                                crate::api::diary::screen_line(&api, serde_json::json!({"evento": "chat.sincronia_falhou", "nivel": "erro",
                                    "tela": "chat", "codigo": code}));
                            }
                            let mut areas = panes::AreaSet::NONE;
                            if restored_window {
                                rows = true;
                                areas |= panes::AreaSet::CONVERSATION;
                            }
                            if self.history_settled() && self.media_waiting_history() {
                                areas |= panes::AreaSet::SIDE;
                            }
                            if areas == panes::AreaSet::NONE { visible = false; } else { notify_areas = Some(areas); }
                        } else {
                            rows = true;
                            notify_areas = Some(panes::AreaSet::CONVERSATION | panes::AreaSet::BOTTOM | panes::AreaSet::SIDE);
                            // Substituição de histórico que falhou: mantém `replace_on_history` e `pending_chat` retidos
                            // (para nunca aplicar quadros do novo harness sobre as mensagens antigas) e lê de novo.
                            if self.replace_on_history {
                                self.history_started = false;
                                self.schedule_replace_retry(window, cx);
                            } else if !self.chat_online && !self.history_installed {
                                // Primeira página que falhou antes do stream conectar: o `Online` pede de novo.
                                self.history_started = false;
                            } else {
                                self.history_installed = true;
                                for (update, received_at) in std::mem::take(&mut self.pending_chat) {
                                    self.apply_chat_update(update, received_at, window, cx);
                                }
                            }
                            self.error = Some(Self::failure(&error));
                        }
                    }
                }
            }
            Payload::History(..) => return,
            Payload::Commands(cache, seq, result) => {
                // Revalidação que falha não troca a lista boa que já está na tela pelo erro.
                if self.commands_latest.get(&cache) == Some(&seq)
                    && (result.is_ok() || !self.commands.get(&cache).is_some_and(Result::is_ok)) {
                    self.commands.insert(cache, result.map_err(|error| Self::failure(&error)));
                }
            }
            Payload::Recent(key, result) => {
                if let Some(recent) = self.recent.as_mut().filter(|recent| recent.key == key) {
                    recent.files = Some(result.map(|mut files| {
                        files.sort_by(|a, b| b.mtime.total_cmp(&a.mtime));
                        files.truncate(20);
                        files
                    }).map_err(|error| Self::failure(&error)));
                }
            }
            // Chegou com a janela na bandeja, que já soltou as miniaturas: esta também sai, e a volta busca de novo.
            Payload::Media(key, source, _, result) if self.window_tray.hidden => {
                if let Ok(Some((image, frames))) = result {
                    cx.drop_image(image, Some(window));
                    for frame in frames { cx.drop_image(frame, Some(window)); }
                }
                if let Some(image) = self.media.remove(&(key, source)) { cx.drop_image(image, Some(window)); }
            }
            Payload::Media(key, source, width, result) => {
                // Revelação que ninguém desenhou até o fim (a conversa saiu da tela) é solta aqui. Sem desenho, espera o
                // prazo de mensagem ao vivo: quem volta à conversa nesse tempo ainda vê a imagem abrir.
                let now = Instant::now();
                let stale: Vec<_> = self.media_reveal.iter()
                    .filter(|(_, (arrived, drawn, _))| drawn.map_or(now - *arrived > Duration::from_secs_f64(LIVE_REVEAL_WINDOW), |at| now - at > REVEAL * 2))
                    .map(|(slot, _)| slot.clone()).collect();
                for slot in stale {
                    for frame in self.media_reveal.remove(&slot).map(|(_, _, frames)| frames).unwrap_or_default() { cx.drop_image(frame, Some(window)); }
                }
                let state = match result {
                    Ok(Some((image, frames))) => {
                        if !frames.is_empty() && !cx.reduce_motion()
                            && let Some((_, _, old)) = self.media_reveal.insert((key.clone(), source.clone()), (now, None, frames)) {
                            for frame in old { cx.drop_image(frame, Some(window)); }
                        }
                        MediaState::Image(image)
                    }
                    Ok(None) => MediaState::Failed(tr("media_unreadable")),
                    Err(error) => MediaState::Failed(Self::fetch_failure(&error)),
                };
                let started = std::time::Instant::now();
                media::trace(format_args!("thumb installed {source:?}"));
                let slot = (key, source);
                // A busca maior que falhou não apaga a miniatura que já estava na tela.
                if matches!(state, MediaState::Image(_)) || !self.media.has_image(&slot) {
                    for image in self.media.insert_sized(slot, state, width) { cx.drop_image(image, Some(window)); }
                }
                let rows = self.row_ids.len();
                if rows > 0 { self.follow_content_changed(cx); self.list_state.remeasure_items(0..rows); }
                notify_areas = Some(panes::AreaSet::CONVERSATION | panes::AreaSet::BOTTOM);
                media::trace(format_args!("thumb install took {:.2} ms, remeasured {rows} rows", started.elapsed().as_secs_f64() * 1000.));
            }
            Payload::Config(seq, result) => {
                if seq != self.system_notifications.seq { return; }
                notify_areas = Some(panes::AreaSet::SIDE);
                self.system_notifications.finished = result.as_ref().ok().and_then(|v| Some((
                    v.pointer("/campos/notify_finished/valor")?.as_bool()?,
                    v.pointer("/campos/finish_min_seconds/valor")?.as_u64()?,
                )));
                self.side.receive_config(result.map_err(|error| Self::failure(&error)));
            }
            Payload::PushSettings(seq, result) => {
                if seq != self.system_notifications.seq { return; }
                notify_areas = Some(panes::AreaSet::NONE);
                self.system_notifications.prefs = result.ok().and_then(PushPreferences::parse);
                if self.system_notifications.prefs.is_none() || self.system_notifications.finished.is_none() {
                    window.push_notification(Notification::warning(tr("notify_settings_failed")), cx);
                }
            }
            Payload::Device(reply) => { self.receive_device(reply, window, cx); return; }
            Payload::Accounts(reply) => { self.receive_accounts(reply, window, cx); return; }
            Payload::ResourceCatalog(seq, result) => {
                self.receive_resource_catalog(seq, result, cx);
                return;
            }
            Payload::Orchestration(reply) => { self.receive_orchestration(reply, cx); return; }
            Payload::Shortcuts(reply) => { self.receive_shortcuts(reply, window, cx); return; }
            Payload::Harness(reply) => { self.receive_harness(reply, cx); return; }
            Payload::ProjectFolders(reply) => { self.receive_project_folders(reply, window, cx); return; }
            Payload::WorktreeSettings(reply) => { self.receive_worktree_settings(reply, window, cx); return; }
            Payload::Scheduled(reply) => { self.receive_scheduled(reply, window, cx); return; }
            Payload::Tickets(reply) => { self.receive_tickets(reply, window, cx); return; }
            Payload::ServerConfig(reply) => {
                // A configuração gravada é da ativa: só vale para os avisos quando a conversa aberta é dela.
                if matches!(&reply, server_config::ServerConfigReply::QuietSaved(..) | server_config::ServerConfigReply::Saved(..))
                    && self.open_api.is_none() {
                    self.load_notification_preferences();
                }
                self.receive_server_config(reply, window, cx); return;
            }
            Payload::Guests(reply) => { self.receive_guests(reply, window, cx); return; }
            Payload::Connect(reply) => { self.receive_connect(reply, window, cx); return; }
            Payload::Machines(reply) => { self.receive_machines(reply, window, cx); return; }
            Payload::Computer(reply) => { self.receive_computer(reply, window, cx); return; }
            Payload::WhatsApp(reply) => { self.receive_whatsapp(reply, cx); return; }
            Payload::Create(dialog, reply) => { self.receive_create(dialog, reply, window, cx); return; }
            Payload::Transfer(dialog, reply) => { self.receive_agent_transfer(dialog, reply, window, cx); return; }
            Payload::PluginPressed(result) => { self.receive_plugin_press(result, window, cx); return; }
            Payload::PluginShown(result) => {
                Self::notify_plugin_failure(result.err().and_then(|error| Self::show_failure(&error)), window, cx);
                return;
            }
            Payload::PluginInput(site, control, field, result) => {
                Self::notify_plugin_failure(result.err().map(|error| Self::input_failure(&error)), window, cx);
                // O próximo da fila só sai pelo mesmo campo: um campo recriado com a mesma `key` tem fila própria.
                let next = self.plugin_fields.get_mut(&crate::plugin_ui::field_id(&site, &control))
                    .filter(|f| f.state.entity_id() == field).and_then(|f| f.outbox.done());
                if let Some(next) = next { self.send_plugin_input(&site, &control, next); }
                return;
            }
            Payload::Sidebar(reply) => {
                // Só o silenciar da máquina da conversa aberta muda as preferências que os avisos desta janela leem.
                if matches!(&reply, sidebar::SidebarReply::Wrote(t, sidebar::Write::Mute(_), _) if t.server == self.open_server()) { self.load_notification_preferences(); }
                self.receive_sidebar(reply, window, cx); return;
            }
            Payload::Activity(reply) => { self.receive_activity(reply, cx); return; }
            Payload::TabPreview(reply) => { self.receive_tab_preview(reply, window, cx); return; }
            Payload::Dictation(seq, path, result) => {
                self.in_dictation_slot(cx, |this, cx| this.receive_dictation(seq, path, result, false, window, cx));
                return;
            }
            Payload::DictationRaw(seq, value) => {
                self.in_dictation_slot(cx, |this, cx| this.receive_raw(seq, value, window, cx));
                return;
            }
            Payload::DictationSaved(id, saved) => {
                self.dictation.saved(id, saved);
                self.release_audio();
                self.notify_areas(panes::AreaSet::BOTTOM, cx);
                return;
            }
            Payload::FileView(reply) => { self.receive_file_view(reply, window, cx); return; }
            Payload::Artifacts(request, result) => { self.receive_artifacts(request, result, cx); return; }
            Payload::Dossier(key, seq, result) => { self.receive_dossier(key, seq, result, cx); return; }
            Payload::DesktopPalette(seq, result) => { self.receive_desktop_palette(seq, result, window, cx); return; }
            Payload::Sent(..) | Payload::Interrupted(..) | Payload::Acted(..) | Payload::Files(..) | Payload::UploadStep(..)
                | Payload::UploadsDone(..) | Payload::AssistantUploadsDone(..) | Payload::Saved(..) | Payload::SaveProgress(..) | Payload::UploadProgress(..) | Payload::PageOpened(..) | Payload::ConnectionNotSaved(..) | Payload::Reply(..) | Payload::HeadlessPlan(..)
                | Payload::AppearanceSaved(..) | Payload::RowLayoutSaved(..) | Payload::Backdrop(..) | Payload::BackdropPicked(..) | Payload::BackdropRemoved(..)
                | Payload::Remote(..) | Payload::Route(..) | Payload::Keyring(..) | Payload::Presence(..) | Payload::Voice(..) | Payload::VoiceGate(..) | Payload::VoiceMemory(..) | Payload::VoiceModels(..) | Payload::QueueJev(..)
                | Payload::Mermaid(..) | Payload::DictationOrganized(..) | Payload::TourProgress(..) | Payload::PrefetchHistory(..) => unreachable!(),
        }
        // A queda vale para o ícone com as configurações fechadas: a lista é quem a mostra primeiro.
        if !is_chat && !self.window_tray.hidden && self.status_down_sync() {
            self.notify_areas(panes::AreaSet::NAV | panes::AreaSet::TOP, cx);
        }
        // Lista que trocou ou tirou a sessão aberta refaz a conversa.
        let selection_changed = self.selection != selection;
        if rows || selection_changed { self.sync_rows(cx); }
        if resume_message_jump && !selection_changed { self.jump_to_previous_message(cx); }
        if keep_end { self.follow_keep_end(); }
        else if tail {
            self.sync_tail_rows(cx);
            self.redraw(panes::Area::Conversation, cx);
            return;
        }
        if visible && !self.window_tray.hidden {
            if selection_changed {
                self.notify_all(cx);
            } else if let Some(areas) = notify_areas {
                self.notify_areas(areas, cx);
            } else {
                self.notify_all(cx);
            }
        }
    }

    fn receive_sent(&mut self, key: SessionKey, text: String, draft: String, result: Result<Delivery, Failure>, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.delivery.current(key);
        let outcome = match &result {
            Ok(delivery) if delivery.delivered => SendOutcome::Delivered,
            Ok(_) => SendOutcome::Queued,
            Err(error) if error.uncertain => SendOutcome::Uncertain,
            Err(error) => SendOutcome::Rejected(Self::failure(error)),
        };
        let typed = self.delivery.typed(&key, &text);
        let history = self.delivery.history(&key, &text);
        // Envio recusado ou incerto: o destino local que o mostrava sai, e o texto volta ao campo mais abaixo.
        if result.is_err() { self.send_failed(&key, &text, cx); }
        // O aviso manda orientar ou apagar o que espera: as agrupadas precisam estar à vista.
        if result.as_ref().is_err_and(|error| error.code.as_deref() == Some("erro_comando_nao_executado")) && self.selected_key().as_ref() == Some(&key) {
            self.queue.show_grouped = true;
        }
        // Respondido: o destino local passa a ter prazo para a linha do servidor; mandada ao turno, não passa pela fila.
        if let Ok(delivery) = &result {
            // Entregue sem fila pelo que o servidor diz, com ou sem o Jev: a nota dele só existe quando ele decidiu.
            let delivered = delivery.delivered || matches!(delivery.timing_note.as_deref(), Some("direct" | "delivered"));
            // "Na conversa" que o servidor pôs na fila comum: o destino local passa do fim da conversa ao painel.
            if delivery.consumed { self.send_consumed(&key, &text, cx); }
            else {
                if delivery.conversation == Some(false) { self.send_queued_instead(&key, &text); }
                self.send_settled(&key, &text, delivered, cx);
            }
        }
        let consumed = result.as_ref().is_ok_and(|delivery| delivery.consumed);
        let completed = if consumed { self.delivery.complete_control(&key, &text) }
            else { self.delivery.complete(&key, &text, outcome) };
        if !completed { return; }
        self.log_untimed_proofs();
        if let Some(note) = result.as_ref().ok().and_then(|d| d.timing_note.as_deref()) {
            let (message, warning) = match note {
                "direct" => ("queue_jev_direct", false),
                "queue" => ("queue_jev_queued", false),
                "delivered" => ("queue_jev_delivered", false),
                "uncertain" => ("queue_jev_uncertain", true),
                "no_context" => ("queue_jev_no_context", true),
                "timeout" => ("queue_jev_timeout", true),
                "work_changed" => ("queue_jev_work_changed", true),
                "refused" => ("queue_jev_refused", true),
                _ => ("queue_jev_unavailable", true),
            };
            let shown = tr(message);
            self.action_feedback.insert(key.clone(), (shown.clone(), warning));
            let born = Instant::now();
            self.jev_note_at.insert(key.clone(), born);
            // A nota do Jev só conta por onde o envio foi: some sozinha. Envio que falhou fica até a pessoa agir.
            let session = key.clone();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(JEV_NOTE_TTL).await;
                if let Some(this) = this.upgrade() {
                    this.update(cx, |this, cx| {
                        // Só a nota deste envio: outra de mesmo texto, mais nova, tem o prazo dela.
                        if this.jev_note_at.get(&session) != Some(&born) { return; }
                        this.jev_note_at.remove(&session);
                        if this.action_feedback.get(&session).is_some_and(|(text, _)| *text == shown) {
                            this.action_feedback.remove(&session);
                            cx.notify();
                        }
                    });
                }
            }).detach();
        }
        if result.is_ok() {
            if !consumed {
                self.bridge_sending(key.clone(), cx);
                if let Some(token) = self.delivery.echo_bridge_token(&key) {
                    self.bridge_echo(key.clone(), token, cx);
                }
                if matches!(self.delivery.outcome(&key), Some(SendOutcome::Delivered)) {
                    self.expire_delivered_later(key.clone(), cx);
                }
            }
            self.offer_tip("history");
        }
        self.sync_working_row(cx);
        let current = self.selected_key().as_ref() == Some(&key);
        let confirmed = self.delivery.outcome(&key).is_none();
        if result.is_ok() || confirmed {
            // Entregue: as letras deste texto não voltam mais; as de outro, ainda esperando a vez, ficam.
            if self.sent_picks.get(&key).is_some_and(|(field, _)| *field == draft) { self.sent_picks.remove(&key); }
            self.dictation.settle_clips(&key, &draft);
            // O que saiu do campo no Enter já não está nele: o que estiver lá agora é texto novo, mesmo que igual.
            self.clear_sent(&key, history, typed.is_none().then_some(&draft), &text, window, cx);
            // Quem esperava este envio sai agora, na ordem em que foi mandado.
            if let Some((next, field, steer, group)) = self.delivery.next_held(&key) {
                let known = if current { self.known_event_ids() } else { HashSet::new() };
                if self.post(key.clone(), next, field.clone(), steer, known, group, cx) {
                    self.delivery.mark_typed(&key, field);
                    self.sync_working_row(cx);
                } else {
                    let mut back = self.delivery.take_held(&key);
                    back.insert(0, field);
                    self.return_to_field(&key, back, current, window, cx);
                }
            }
        } else {
            let mut back = self.delivery.take_held(&key);
            let left_field = typed.is_some();
            // Volta o que saiu do campo (com anexo, a legenda), não o prompt com os caminhos.
            if let Some(field) = typed.filter(|field| !field.is_empty()) { back.insert(0, field); }
            if !back.is_empty() { self.return_to_field(&key, back, current, window, cx); }
            if !left_field && !current && !draft.is_empty() { self.drafts.entry(key.clone()).or_insert(draft); }
            if current && result.as_ref().err().is_some_and(|e| self.chat_auth_lost(e)) {
                self.open_connection(window, cx);
            }
        }
    }

    fn receive_interrupted(&mut self, key: SessionKey, clear: bool, result: Result<(), Failure>, window: &mut Window, cx: &mut Context<Self>) {
        self.stopping.remove(&key);
        let note = match result {
            Ok(()) => {
                // Só com o Esc confirmado a mensagem sai do registro e volta ao campo: com falha ela fica onde estava,
                // e no campo iria em dobro.
                if clear && let Some(text) = self.delivery.take_unconfirmed(&key) {
                    let current = self.selected_key().as_ref() == Some(&key);
                    self.return_to_field(&key, vec![text], current, window, cx);
                    if current { self.composer.update(cx, |input, cx| input.focus(window, cx)); }
                    self.action_feedback.insert(key.clone(), (tr("stop_returned"), false));
                }
                (tr("stop_requested"), false)
            }
            Err(error) => (Self::failure(&error), true),
        };
        self.stop_feedback.insert(key, note);
    }

    /// Rascunho e anexos adicionados antes do histórico existir vão à chave do transcript também fora da seleção.
    fn migrate_opening_sessions(&mut self) {
        let Some(server) = self.server.clone() else { return };
        let moved: Vec<_> = self.sessions.iter().chain(self.linked.of(&server)).filter_map(|session| SessionKey::opening_to_transcript(&server, session)).collect();
        for (from, to) in moved { self.move_field_state(&from, &to); }
    }

    /// O que o campo de uma sessão fora da tela guarda passa da chave `from` à `to`. Destino com texto ou anexos (mesma vida
    /// religada) fica como está, e o de antes não se perde.
    pub(super) fn move_field_state(&mut self, from: &SessionKey, to: &SessionKey) {
        let mut moved_uploads = false;
        self.dictation.move_sent(from, to);
        self.dictation.move_voices(from, to);
        if !self.drafts.contains_key(to) {
            if let Some(draft) = self.drafts.remove(from) { self.drafts.insert(to.clone(), draft); }
            self.dictation.move_clips(from, to);
            self.rekey_context_refs(from, to);
        }
        if !self.attachments.contains_key(to) {
            if let Some(list) = self.attachments.remove(from) {
                self.attachments.insert(to.clone(), list);
                moved_uploads = true;
            }
            if !self.uploading.contains_key(to)
                && let Some(batch) = self.uploading.remove(from) {
                self.uploading.insert(to.clone(), batch);
                moved_uploads = true;
            }
        }
        // Redireciona respostas de upload ou envio em voo chegadas com a chave de antes.
        if moved_uploads || self.delivery.pending(from) || self.delivery.has_awaiting_echo(from) {
            self.delivery.rekey(from, to);
        }
    }

    /// O campo da mesma conversa com o nome de antes: renomeada, o rascunho e os áudios dela vêm para o nome de agora.
    pub(super) fn adopt_renamed_field(&mut self, to: &SessionKey) {
        let alive: HashSet<&str> = self.sessions_of(&to.server).iter().filter(|s| s.jsonl.as_deref() == Some(to.jsonl.as_str())).map(|s| s.name.as_str()).collect();
        let old: HashSet<SessionKey> = self.drafts.keys().chain(self.attachments.keys()).chain(self.dictation.field_keys())
            .filter(|key| key.server == to.server && key.jsonl == to.jsonl && key.name != to.name && !alive.contains(key.name.as_str())).cloned().collect();
        for from in old { self.move_field_state(&from, to); }
    }

    /// Sincroniza alças de foco das abas/linhas da lista ativa com `self.sessions`.
    pub(super) fn sync_tab_focus(&mut self, cx: &mut Context<Self>) {
        self.tab_focus.retain(|name, _| self.sessions.iter().any(|s| &s.name == name));
        for session in &self.sessions {
            if !self.tab_focus.contains_key(&session.name) {
                self.tab_focus.insert(session.name.clone(), cx.focus_handle().tab_stop(true));
            }
        }
    }

    /// `gone`: quem estava aberto na máquina ativa e não veio na lista nova.
    fn replace_sessions(&mut self, sessions: Vec<SessionInfo>, gone: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.mission_sessions_changed(&sessions,window,cx);
        let old = self.selected.clone();
        // Aba com o foco, pela posição na lista antiga: se a sessão dela sumir, o foco não pode ficar numa alça morta.
        let focused_tab = self.visible_order(cx).into_iter().enumerate().find(|(_, target)| self.is_active_key(&target.server)
            && self.row_focus(target).is_some_and(|focus| focus.is_focused(window)));
        // Sessão que sumiu da lista acabou de fechar: a conversa dela passa a ser recente.
        let closed = !gone.is_empty();
        self.sessions = sessions;
        self.pair_access.dirty = true;
        self.pair_access.active_read = Some(self.connection);
        self.migrate_opening_sessions();
        self.recents_sessions_changed(closed, cx);
        self.resolve_local_dirs(cx);
        self.sync_tab_focus(cx);
        // O foco passa para a aba que ficou naquela posição; sem abas, volta à raiz para os atalhos seguirem valendo.
        if let Some((ix, _)) = focused_tab.filter(|(_, target)| !self.tab_focus.contains_key(&target.name)) {
            let targets = self.visible_order(cx);
            match targets.len().checked_sub(1).map(|last| ix.min(last)) {
                Some(next) => {
                    if let Some(focus) = self.row_focus(&targets[next]) { focus.focus(window, cx); }
                    self.scroll_target_tab(&targets[next]);
                }
                None => self.root_focus.focus(window, cx),
            }
        }
        if old.is_some() && self.open_api.is_none() {
            let list = self.sessions.clone();
            self.follow_open(&list, window, cx);
        }
        // Depois do `follow_open`: a aberta que fechou de vez já saiu da seleção; a que troca de conta segue nela.
        let server = self.active_key();
        self.forget_closed(&server, &gone, cx);
        self.forget_closed_questions(&server, &gone);
        self.sidebar_sessions_changed(window, cx);
        self.machine_move_follow(window, cx);
        self.tour_planner.list_read();
        self.tour_dirty = true;
    }

    /// O histórico nasceu ou mudou na mesma sessão: envio em voo, rascunho e anexos passam à chave nova.
    /// Devolve a antiga, que a abertura ainda preenche com o campo e deve sair depois.
    fn follow_transcript(&mut self, old: &SessionInfo, new: &SessionInfo, cx: &mut Context<Self>) -> Option<SessionKey> {
        if new.jsonl == old.jsonl || new.lifecycle_id != old.lifecycle_id { return None; }
        self.rekey_session_state(old, new, cx)
    }

    fn rekey_session_state(&mut self, old: &SessionInfo, new: &SessionInfo, cx: &mut Context<Self>) -> Option<SessionKey> {
        let server = self.session_server()?;
        let (from, to) = (SessionKey::for_open_chat(&server, old)?, SessionKey::for_open_chat(&server, new)?);
        if from == to { return None; }
        self.delivery.rekey(&from, &to);
        // O destino pode já ter o lote que a lista moveu ao nascer o transcript: junta, sem perder nenhum.
        if let Some(list) = self.attachments.remove(&from) { self.attachments.entry(to.clone()).or_default().extend(list); }
        self.rekey_context_refs(&from, &to);
        if let Some(batch) = self.uploading.remove(&from) { self.uploading.entry(to.clone()).or_default().extend(batch); }
        if let Some((on, _)) = self.sidebar.grouping.send_to_group.as_mut().filter(|(on, _)| *on == from) { *on = to.clone(); }
        if let Some(drawer) = self.footer_drawer.remove(&from) { self.footer_drawer.insert(to.clone(), drawer); }
        self.drafts.remove(&from);
        self.dictation.move_clips(&from, &to);
        self.dictation.move_voices(&from, &to);
        self.dictation.move_sent(&from, &to);
        let draft = self.composer_draft(cx);
        self.drafts.insert(to, draft);
        Some(from)
    }

    /// Substituição de histórico pendente (GET falhou ou veio vazio no meio da troca): lê de novo com espera crescente,
    /// sem desistir, para os quadros retidos em `pending_chat` não ficarem presos. Stream fora: o `Online` lê de novo.
    fn schedule_replace_retry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.chat_online { return; }
        let delay = Duration::from_secs(2u64 << self.replace_retry.min(4));
        self.replace_retry = self.replace_retry.saturating_add(1);
        let (selection, revision) = (self.selection, self.revision);
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update_in(cx, |this, _window, cx| {
                if this.selection == selection && this.revision == revision
                    && this.chat_online && this.replace_on_history && !this.history_started
                {
                    let has_rows = !this.chat.events.is_empty() || !this.row_ids.is_empty();
                    this.load_history(cx);
                    if has_rows { this.set_loading(false); }
                }
            });
        }).detach();
    }

    /// Troca de harness ou nascimento do primeiro transcript na mesma conversa: mantém as mensagens na tela,
    /// reconecta o stream e substitui o histórico no lugar quando a resposta chegar (só entra o aviso da troca).
    pub(super) fn rebind_open_session(&mut self, session: SessionInfo, window: &mut Window, cx: &mut Context<Self>) {
        let old = self.selected.clone();
        let moved = old.as_ref().and_then(|old| self.rekey_session_state(old, &session, cx));
        if let Some(key) = self.selected_key() {
            self.answered_tools.retain(|(owner, _)| owner != &key);
            self.answering.remove(&key);
            self.plugin_presentations.remove(&key);
            self.plugin_body_scrolls.remove(&key);
            self.footer_drawer.remove(&key);
        }
        self.selection += 1;
        self.revision += 1;
        self.held_history = None;
        self.close_recent();
        self.queue.on_select();
        self.find.reset();
        self.reset_subagent_count();
        self.dossier = None;
        self.media_panel.release();
        self.window_tray.session_paused = false;
        if let Some(t) = self.session_task.take() { t.abort(); }
        if let Some(t) = self.history_task.take() { t.abort(); }
        self.system_notifications.reset_stream();
        self.turn_seen = None;
        self.stats = None;
        self.confirm = None;
        self.terminal_suggestion.clear();
        self.plugin_band = Value::Null;
        self.plugin_tasks.clear();
        self.plugin_context_cards.clear();
        self.plugin_expanded = None;
        self.plugin_pane_trees.clear();
        self.footer_dock_hash = 0;
        self.plugin_panes.clear();
        self.plugin_shown = None;
        self.plugin_columns = None;
        self.plugin_source = None;
        self.plugin_caps.clear();
        self.plugin_local_tab = None;
        self.plugin_external_tab = None;
        self.plugin_tabs_seen = None;
        self.plugin_hovered.clear();
        self.plugin_open_steps.clear();
        self.plugin_fields.clear();
        self.controls.on_select();
        self.reset_details();
        self.cancel_preview_drop();
        self.clear_visible_preview();
        self.chat.clear_transient();
        self.chat.state.state = session.state.clone();
        self.chat.state.question = session.question.clone();
        if let Some(ask) = list_form(&session) { self.chat.update_ask(Some(ask)); }
        self.queue_panel_changed(window, cx);
        self.pending_chat.clear();
        self.error = None;
        let has_rows = !self.chat.events.is_empty() || !self.row_ids.is_empty();
        self.replace_on_history = has_rows;
        self.replace_retry = 0;
        self.history_started = false;
        self.history_installed = has_rows;
        self.stream_caught_up = has_rows;
        self.chat_online = false;
        self.etag = None;
        self.tail_etag = None;
        self.cached_bytes = None;
        self.sse_cursor = None;
        if let Some(server) = self.session_server() {
            if let Some(old) = &old { self.session_cache.evict_session(&server, &old.name); }
            self.session_cache.evict_session(&server, &session.name);
        }
        if has_rows { self.history_limit = self.history_limit.max(HISTORY_PAGE); }
        self.selected = Some(session.clone());
        self.sync_artifacts_owner(cx);
        if old.as_ref().is_some_and(|o| o.provider != session.provider)
            || session.engine.as_deref().is_some_and(|e| !e.is_empty())
            || session.uses_engine_account()
        {
            self.load_session_accounts(cx);
        }
        self.refresh_shortcut_terms(&session.name);
        if session.readable() || session.waiting_for_first_input() {
            if self.window_tray.hidden {
                self.window_tray.session_paused = true;
            } else {
                if let Some(api) = self.session_api() {
                    let tx = self.tx.clone();
                    let connection = self.connection;
                    let selection = self.selection;
                    self.session_task = Some(self.runtime.spawn(forward_stream(api, Some(session.name), connection, Some(selection), tx)));
                }
                self.load_history(cx);
                if has_rows { self.set_loading(false); }
            }
        }
        if let Some(from) = moved { self.drafts.remove(&from); }
        self.sync_activity(cx);
        api::diary::bump_upload_grace();
        self.prepare_visual(window, cx);
        self.deferred_session.arm(self.selection);
        self.notify_all(cx);
    }

    /// A sessão aberta acompanha a lista da máquina dela: dados novos, transcript trocado ou sumiço.
    pub(super) fn follow_open(&mut self, list: &[SessionInfo], window: &mut Window, cx: &mut Context<Self>) {
        self.follow_linked_tab(window, cx);
        // Antes de soltar a conexão aberta: o renomear em voo é da máquina dela.
        let target = self.selected_target();
        if self.new_session.as_ref().is_some_and(|d| d.read(cx).transfer_busy_for(target.as_ref())) { return; }
        // Subagente aberto na tela principal: ele não está em `list`.
        let linked = target.as_ref().and_then(|t| self.linked.of(&t.server).iter().find(|s| s.name == t.name).cloned());
        // Trocando de conta, a sessão some e volta noutro transcript: a conversa fica na tela até a resposta e até a lista
        // trazê-la de volta; sumida por mais que o prazo depois da resposta, vale o "sessão encerrada" de sempre.
        // Resposta perdida (conexão trocada no meio) não segura a tela além do prazo do próprio pedido.
        let mut moving_timed_out = false;
        if let Some(t) = target.as_ref() && let Some((sent, answered)) = self.sidebar.moving.get(t).copied() {
            let back = list.iter().chain(&linked).any(|s| s.name == t.name);
            let settled = match answered {
                Some(at) => back || at.elapsed() > Duration::from_secs(15),
                None => sent.elapsed() > Duration::from_secs(crate::api::REOPEN_SECONDS),
            };
            if !settled { return; }
            moving_timed_out = !back;
            self.sidebar.moving.remove(t);
        }
        if let Some(old) = self.selected.clone() {
            match list.iter().chain(&linked).find(|s| s.name == old.name).cloned() {
                // Troca de harness em execução (seletor ou automático): atualiza só o progresso da troca e preserva
                // a identidade vinculada para que, ao concluir, `rebind_open_session` sempre dispare com o `old` real.
                Some(mut new) if in_active_handoff(&new) => {
                    new.provider = old.provider;
                    new.jsonl = old.jsonl;
                    new.tracked = old.tracked;
                    new.transfer_id = old.transfer_id;
                    new.lifecycle_id = old.lifecycle_id;
                    self.selected = Some(new);
                }
                Some(new) if new.jsonl != old.jsonl || new.tracked != old.tracked
                    || new.provider != old.provider || new.transfer_id != old.transfer_id
                    || new.waiting_for_first_input() != old.waiting_for_first_input()
                    || new.waiting_for_first_input() && new.lifecycle_id != old.lifecycle_id => {
                    if is_seamless_rebind(&old, &new) {
                        self.rebind_open_session(new, window, cx);
                    } else {
                        let moved = self.follow_transcript(&old, &new, cx);
                        if let Some(cache_key) = self.current_cache_key() { self.session_cache.evict(&cache_key); }
                        self.history_installed = false;
                        self.open_session(self.open_api.clone(), new, window, cx);
                        if let Some(from) = moved { self.drafts.remove(&from); }
                    }
                }
                Some(new) => {
                    let before = self.selected_key();
                    // Outro conjunto de servidores de plugin muda quais chamadas dobram: as linhas mudam de altura.
                    let refold = new.plugin_tool_servers != old.plugin_tool_servers;
                    if let Some(key) = &before { self.controls.on_session_update(key, &new); }
                    self.selected = Some(new);
                    if refold { self.list_state.remeasure(); self.sync_activity(cx); }
                    self.sync_artifacts_owner(cx);
                    // Renomeada: a lista dos prints é pelo nome da sessão.
                    self.sync_visual(window, cx);
                    // Recentes listados para a chave de antes: com outra chave, a lista some da tela mas seguiria aberta.
                    if self.selected_key() != before { self.close_recent(); }
                }
                None if in_active_handoff(&old) && !moving_timed_out => {
                    if let Some(t) = target.as_ref() {
                        let now = Instant::now();
                        self.sidebar.moving.entry(t.clone()).or_insert((now, Some(now)));
                    }
                }
                None => {
                    self.close_terminal(false, window, cx);
                    if self.work_review.close_full() { self.root_focus.focus(window, cx); }
                    self.deferred_session.cancel();
                    self.side.abort_session_tasks();
                    self.visual_closed(window, cx);
                    self.selection += 1;
                    self.window_tray.session_paused = false;
        if let Some(task) = self.session_task.take() { task.abort(); }
                    if let Some(task) = self.history_task.take() { task.abort(); }
                    let remote = self.open_api.is_some();
                    (self.selected, self.open_api) = (None, None);
                    self.artifacts.set_owner(None);
                    if remote { self.load_notification_preferences(); }
                    self.chat = Chat::default();
                    self.turn_seen = None;
                    self.reset_details();
                    self.cancel_preview_drop();
                    self.clear_visible_preview();
                    self.rich.clear();
                    self.pages.clear(cx);
                    self.prune_session_media(None, window, cx);
                    self.set_loading(false);
                    self.chat_online = false;
                    if !target.is_some_and(|t| self.lost_while_renaming(&t)) { self.error = Some(tr("session_gone")); }
                }
            }
        }
    }

    /// Aplica um quadro do SSE da conversa. Devolve se ele valeu e o que mudou na tela.
    fn accept_chat_frame(&mut self, event: &str, data: serde_json::Value, id: &str, window: &mut Window, cx: &mut Context<Self>) -> (bool, Changed) {
        if matches!(event, "state" | "queue" | "stats") { self.chat.caught_up(); }
        let update = match event {
            "message" => match serde_json::from_value::<ChatEvent>(data) {
                Ok(message) if !self.chat.admit(&message, id) => {
                    if let Some(applied) = self.chat.first_drop() && let Some(api) = self.session_api() {
                        let _runtime = self.runtime.enter();
                        crate::api::diary::screen_line(&api, serde_json::json!({"evento": "chat.replay_dropped", "nivel": "aviso",
                            "tela": "chat", "detalhe": format!("{id} < {applied}")}));
                    }
                    return (true, Changed::Nothing);
                }
                message => message.map(ChatUpdate::Message),
            },
            "queue_confirmed" => serde_json::from_value(data).map(ChatUpdate::Message),
            "notice_update" => serde_json::from_value(data).map(ChatUpdate::NoticeUpdate),
            "preview" => serde_json::from_value(data).map(ChatUpdate::Preview),
            "state" => serde_json::from_value(data).map(ChatUpdate::State),
            "saida" => serde_json::from_value(data).map(ChatUpdate::CommandOutput),
            "ask_question" if data.is_null() => Ok(ChatUpdate::Question(None)),
            "ask_question" => serde_json::from_value(data.clone()).map(|payload| ChatUpdate::Question(Some(Ask::new(payload, &data)))),
            "reset" => Ok(ChatUpdate::Reset),
            "page" => match page_card::page_from_event(data) {
                Some((page, ts)) => Ok(ChatUpdate::Page(page, ts)),
                // Falha de acompanhamento, não da pessoa: o transcript ainda traz a página. Vai ao diário, sem aviso.
                None => {
                    if let Some(api) = self.session_api() {
                        let _runtime = self.runtime.enter();
                        crate::api::diary::screen_line(&api, page_card::invalid_event_line());
                    }
                    // Valeu: `false` derrubaria o fluxo da conversa por um cartão que o transcript ainda traz.
                    return (true, Changed::Nothing);
                }
            },
            "suggest" => {
                self.terminal_suggestion = data.get("text").and_then(Value::as_str).unwrap_or("").to_owned();
                return (true, Changed::Screen);
            }
            // Os prints de antes e depois da sessão mudaram: relê a lista.
            "visual" => {
                if !self.in_tab_preview { self.visual_event(window, cx); }
                return (true, Changed::Nothing);
            }
            "plugin_ui" | "plugin_ui_delta" => {
                // A árvore chega por valor: `surfaces` move em vez de copiar centenas de KB por evento. A diferença
                // (`plugin_ui_delta`) junta-se à vista anterior, também movida.
                let old_ids = crate::plugin_ui::pane_ids(&self.plugin_panes);
                let data = if event == "plugin_ui_delta" {
                    match crate::plugin_ui::apply_delta(&mut self.plugin_band, &mut self.plugin_panes, data) {
                        Ok(data) => data,
                        Err(_) => { self.error = Some(tr("invalid_response")); return (false, Changed::Screen); }
                    }
                } else { data };
                let s = crate::plugin_ui::surfaces(data);
                let next_ids = crate::plugin_ui::pane_ids(&s.panes);
                self.plugin_local_tab = crate::plugin_ui::follow_local(&old_ids, &next_ids,
                    self.plugin_local_tab.as_deref());
                // Mantém a seleção local externa apenas enquanto o painel existir e o servidor não trocar de aba nativa.
                if self.plugin_shown != s.shown_id || self.plugin_external_tab.as_deref().is_some_and(|id| !next_ids.iter().any(|n| n == id)) {
                    self.plugin_external_tab = None;
                }
                self.plugin_band = s.above;
                self.plugin_tasks = crate::plugin_ui::extract_task_lists(&self.plugin_band);
                let cards_changed = self.plugin_context_cards != s.context_cards;
                self.plugin_context_cards = s.context_cards;
                self.plugin_panes = s.panes;
                let expand_ids: Vec<String> = self.plugin_context_cards.iter().flat_map(|card| card.expand_panes.iter().cloned()).collect();
                crate::plugin_ui::keep_drawn_trees(&mut self.plugin_pane_trees, &self.plugin_panes, &expand_ids);
                if let Some(key) = self.selected_key() {
                    let ids = crate::plugin_ui::pane_ids(&self.plugin_panes);
                    let scrolls = self.plugin_body_scrolls.entry(key.clone()).or_default();
                    scrolls.retain(|id, _| ids.contains(id));
                    for id in ids.iter() { scrolls.entry(id.clone()).or_insert_with(ScrollHandle::new); }
                    if ids.is_empty() { self.plugin_presentations.remove(&key); }
                }
                self.plugin_shown = s.shown_id;
                self.plugin_columns = s.columns;
                self.plugin_source = s.source;
                self.plugin_caps = s.caps;
                self.keep_expanded_tab();
                self.plugin_draws += 1;
                self.keep_plugin_hovered();
                self.sync_working_row(cx);
                if cards_changed && !self.in_tab_preview {
                    self.redraw(panes::Area::Side, cx);
                }
                return (true, Changed::Screen);
            }
            "queue" => {
                // A fila inteira do Hangar, na ordem de entrega; quadro sem `entries` em lista não vale.
                let Some(panel) = crate::queue_panel::parse(&data) else { return self.skip_chat_frame(event) };
                let feedback_removed = panel.entries.is_empty() && self.selected_key().is_some_and(|key| {
                    let remove = self.action_feedback.get(&key).is_some_and(|(text, _)| *text == tr("queue_jev_refused") || *text == tr("queue_jev_queued"));
                    if remove { self.action_feedback.remove(&key); }
                    remove
                });
                let before_panel = self.chat.queue_panel().into_owned();
                let before_ver = self.chat.version();
                self.chat.set_queue_panel(Some(panel));
                for id in crate::queue_panel::removed(&data) { self.chat.retire(&id); }
                let panel_changed = self.chat.queue_panel().as_ref() != &before_panel;
                let events_changed = self.chat.version() != before_ver;
                if panel_changed {
                    self.queue_panel_changed(window, cx);
                }
                if panel_changed || feedback_removed {
                    // O painel "Na fila" e o aviso do Jev moram na faixa de baixo, que é uma cópia guardada.
                    self.redraw(panes::Area::Bottom, cx);
                }
                if !panel_changed && !events_changed {
                    return (true, if feedback_removed { Changed::Bottom } else { Changed::Nothing });
                }
                return (true, Changed::Rows);
            }
            "plugin_toast" => {
                self.show_plugin_toast(&data, window, cx);
                return (true, Changed::Nothing);
            }
            "stats" => {
                return match serde_json::from_value::<Option<Stats>>(data) {
                    // Só o rodapé do compositor lê as estatísticas; valor igual não redesenha.
                    Ok(stats) if self.stats == stats => (true, Changed::Nothing),
                    Ok(stats) => { self.stats = stats; (true, Changed::Bottom) }
                    Err(_) => self.skip_chat_frame(event),
                };
            }
            "pensamento" => {
                let Some(text) = data.get("text").and_then(|v| v.as_str()) else { return self.skip_chat_frame(event) };
                Ok::<_, serde_json::Error>(ChatUpdate::Thinking(text.to_owned()))
            }
            // A ferramenta em uso já aparece na linha de trabalho e no grupo de ferramentas; o quadro ao vivo dela não
            // tem onde aparecer e só redesenharia a conversa.
            _ => return (true, Changed::Nothing),
        };
        let update = match update {
            Ok(update) => update,
            Err(_) => return self.skip_chat_frame(event),
        };
        if !self.in_tab_preview
            && event == "message"
            && !id.is_empty()
            && matches!(&update, ChatUpdate::Message(msg) if !msg.queued() && !msg.id.starts_with("local-"))
            && api::sse::cursor_position(id).is_some()
            && self.sse_cursor.as_deref().is_none_or(|cur| api::sse::advances(cur, id))
        {
            self.sse_cursor = Some(id.to_owned());
        }
        if (!self.history_installed || self.replace_on_history) && !matches!(update, ChatUpdate::Reset) {
            self.hold_chat_update(update);
            return (true, Changed::Nothing);
        }
        if self.in_tab_preview {
            self.apply_preview_update(update,window,cx);
            return (true,Changed::Rows);
        }
        // Estado não mexe nos eventos: redesenha (chip, "em execução") sem refazer a conversa.
        let mut changed = match &update {
            // O mesmo estado repetido não redesenha: a conversa guardada sairia do cache à toa.
            ChatUpdate::State(state) if *state == self.chat.state && self.chat.ask.is_none() => Changed::Nothing,
            ChatUpdate::State(_) => Changed::Screen,
            ChatUpdate::CommandOutput(_) => Changed::Nothing,
            ChatUpdate::Preview(_) | ChatUpdate::Thinking(_) => Changed::Tail,
            _ => Changed::Rows,
        };
        let track_version = matches!(update, ChatUpdate::Message(_) | ChatUpdate::NoticeUpdate(_));
        let version_before = track_version.then(|| self.chat.version());
        self.apply_chat_update(update, Instant::now(), window, cx);
        if let Some(before) = version_before && self.chat.version() == before {
            changed = Changed::Nothing;
        }
        (true, changed)
    }

    /// Quadro que este app não lê: fica de fora, com aviso, e o fluxo segue. Recusá-lo reabriria o fluxo, que o traria de novo.
    fn skip_chat_frame(&mut self, event: &str) -> (bool, Changed) {
        if let Some(api) = self.session_api() {
            let _runtime = self.runtime.enter();
            crate::api::diary::screen_line(&api, serde_json::json!({"evento": "sse.quadro_falhou", "nivel": "aviso", "tela": "chat"}));
        }
        self.error = Some(tr("frame_unreadable").replace("{tipo}", event));
        (true, Changed::Screen)
    }

    /// Retido até o histórico: quadro que substitui o anterior por inteiro toma o lugar dele, sem atravessar mensagem nem
    /// quadro vazio, para a fila não crescer com a prévia ao vivo enquanto o `/history` falha. Estado repetido fica com a
    /// primeira chegada, que conta para o aviso de fim de turno.
    fn hold_chat_update(&mut self, update: ChatUpdate) {
        let kind = |update: &ChatUpdate| match update {
            ChatUpdate::Preview(preview) if !preview.text.is_empty() => Some(0),
            ChatUpdate::Thinking(text) if !text.is_empty() => Some(1),
            ChatUpdate::CommandOutput(_) => Some(3),
            ChatUpdate::State(_) => Some(4),
            _ => None,
        };
        if let Some(new) = kind(&update) {
            for index in (0..self.pending_chat.len()).rev() {
                let held = &self.pending_chat[index].0;
                let Some(old) = kind(held) else { break };
                if old != new { continue; }
                let replaced = match (held, &update) {
                    (ChatUpdate::State(before), ChatUpdate::State(after)) => {
                        if before == after { return; }
                        false
                    }
                    // Prévia mais curta que é começo da anterior é ignorada na aplicação: a anterior fica.
                    (ChatUpdate::Preview(before), ChatUpdate::Preview(after)) =>
                        !(after.text.len() < before.text.len() && before.text.starts_with(&after.text)),
                    _ => true,
                };
                if replaced { self.pending_chat.remove(index); }
                break;
            }
        }
        self.pending_chat.push((update, Instant::now()));
    }

    fn apply_chat_update(&mut self, update: ChatUpdate, received_at: Instant, window: &mut Window, cx: &mut Context<Self>) {
        match update {
            // Nota que já existia com o total novo: sem ela na tela, entraria como nota nova no fim da conversa. Aplicada
            // depois do histórico (fica em `pending_chat` enquanto ele carrega).
            ChatUpdate::NoticeUpdate(event) => {
                if self.chat.events.iter().any(|known| known.id == event.id) { self.chat.apply(event); }
            }
            ChatUpdate::Message(event) => {
                // `queue_confirmed` sem bolha `queued-…` prévia na tela não deve encerrar `awaiting_echo`
                // antes de o `user_msg` real do transcript chegar.
                if event.queued_confirmed != Some(true) || self.chat.position(&event.id).is_some() {
                    self.confirm_chat_message(&event, window, cx);
                }
                // O primeiro pedido feito com a conversa aberta também vale para a sugestão de nome.
                let asked = event.reached_agent();
                if event.queued_confirmed == Some(true) {
                    let id = event.id.clone();
                    if self.chat.defer_confirmed(event) {
                        self.defer_queue_confirm(id, cx);
                    }
                } else {
                    self.chat.apply(event);
                }
                if asked && self.history_installed {
                    self.request_name_and_description(true);
                }
                if self.chat.preview.text.is_empty() {
                    self.cancel_preview_drop();
                    self.clear_visible_preview();
                }
            }
            ChatUpdate::Preview(preview) => {
                if self.chat.update_preview(preview) {
                    self.cancel_preview_drop();
                    self.update_visible_preview(window, cx);
                }
                if self.chat.state.state != "working" { self.defer_preview_drop(cx); }
            }
            ChatUpdate::State(state) => {
                let replied = self.selected.as_ref().is_some_and(SessionInfo::replied_with_letters);
                let notice = finished_unless_replied(self.system_notifications.advance(&state.state, received_at), replied);
                if self.history_installed && self.chat_online && self.system_notifications.finished.is_some() && !window.is_window_active() {
                    if let (Some(message), Some(session), Some(prefs)) = (notice, &self.selected, &self.system_notifications.prefs) {
                        if !prefs.suppressed(&session.name, chrono::Local::now().time()) && !self.night_quiet(&self.open_server(), &session.name) && !self.speaks_through_parent(session, message) {
                            let (title, body) = (format!("Hangar · {}", session.name), tr(message));
                            self.runtime.spawn_blocking(move || show_system_notification(&title, &body));
                        }
                    }
                }
                // Turno terminou: o plano do Claude com terminal pode ter mudado de arquivo.
                let finished = self.chat.state.state == "working" && state.state != "working";
                let resumed = self.chat.state.state == "awaiting_input" && state.state == "working";
                let turned = (self.chat.state.state == "working") != (state.state == "working");
                // A duração sai do começo antes de ele ser zerado; a decisão de exibir ou omitir o resumo é fixada
                // logo após `update_state`, já com a visibilidade real da barra de rodapé no estado encerrado.
                let finished_text = finished.then(|| turn_done_text(self.turn_start(), received_at));
                let live_label_changed = live_activity_label(self.chat.state.label.as_deref())
                    != live_activity_label(state.label.as_deref());
                // Estado vazio é a conversa recém-aberta: o turno já corria, e quem conta é o último envio.
                if turned { self.turn_seen = (state.state == "working" && !self.chat.state.state.is_empty()).then_some(received_at); }
                if state.state == "working" { self.sent_until = None; }
                // A escolha enviada já teve efeito quando a sessão sai da pergunta ou passa a outra.
                if (state.state != "awaiting_input" || state.interaction_id != self.chat.state.interaction_id)
                    && let Some(key) = self.selected_key()
                    && self.action_feedback.get(&key).is_some_and(|(text, _)| *text == tr("option_sent")) {
                    self.action_feedback.remove(&key);
                }
                let native_changed = self.chat.state.codex_subagents != state.codex_subagents;
                // Com a entrega parada a mensagem espera no painel, não na conversa: a linha dela muda sem evento novo.
                let stalled_changed = (self.chat.state.problema.as_deref() == Some(STALLED)) != (state.problema.as_deref() == Some(STALLED));
                let had_ask = self.chat.ask.is_some();
                // Página pendente só aparece num turno: entrar ou sair dele refaz as linhas.
                let pages_turned = !self.chat.pending_pages.is_empty() && self.chat.in_turn() != matches!(state.state.as_str(), "working" | "awaiting_input");
                // O bloco das Etapas fica aberto até o turno acabar, e da pergunta ele pode acabar sem passar por "working".
                let steps_turned = steps_look::on() && self.chat.in_turn() != matches!(state.state.as_str(), "working" | "awaiting_input");
                let tasks_on_bar = self.trailing_active_tasks().is_some();
                self.chat.update_state(state);
                let tasks_moved = tasks_on_bar != self.trailing_active_tasks().is_some();
                // A resposta final de um turno automático sai do painel de coordenação para a conversa.
                let pages_turned = self.conversation.set_turn_running(self.chat.state.state == "working") || pages_turned;
                let rebuilt_rows = pages_turned || native_changed || stalled_changed;
                if let Some(text) = finished_text {
                    self.chat.turn_done = Some(text);
                    let events_pending = self.chat.peek_unsynced() < self.chat.events.len()
                        || self.chat.events.len() != self.conversation.cursor();
                    if native_changed || pages_turned || stalled_changed || events_pending {
                        self.chat.turn_done_pending_latch = true;
                    } else {
                        self.chat.turn_done_suppressed = self.footer_bar_shown();
                        self.chat.turn_done_pending_latch = false;
                    }
                } else if self.chat.state.state == "working" {
                    self.chat.turn_done = None;
                    self.chat.turn_done_suppressed = false;
                    self.chat.turn_done_pending_latch = false;
                }
                if pages_turned && !native_changed && !stalled_changed { self.sync_rows(cx); self.redraw(panes::Area::Conversation, cx); }
                if native_changed { self.sync_codex_subagents(cx); self.sync_rows(cx); }
                if stalled_changed {
                    self.chat.invalidate();
                    self.sync_rows(cx);
                    self.redraw(panes::Area::Conversation, cx);
                    self.redraw(panes::Area::Bottom, cx);
                }
                if turned || steps_turned || (tasks_moved && !rebuilt_rows) {
                    self.sync_tail_rows(cx);
                    self.redraw(panes::Area::Conversation, cx);
                    if turned { self.restart_subagent_count(cx); }
                } else {
                    self.sync_working_row(cx);
                    if live_label_changed && self.chat.state.state == "working" {
                        self.redraw(panes::Area::Conversation, cx);
                    }
                }
                self.sync_activity(cx);
                if finished { self.discover_plan(); }
                if resumed { self.controls.clear_plan_preview(); }
                if self.chat.ask.is_none() { self.ask_form = AskForm::default(); }
                if had_ask && self.chat.ask.is_none() { self.question_changed(cx); }
                if self.chat.state.state == "working" { self.cancel_preview_drop(); }
                else {
                    self.defer_preview_drop(cx);
                    self.defer_live_clear(cx);
                }
            }
            ChatUpdate::CommandOutput(output) => {
                self.chat.command_output = output;
                self.sync_activity(cx);
            }
            ChatUpdate::Page(page, ts) => {
                self.chat.add_pending_page(page, ts);
            }
            ChatUpdate::Question(ask) => if self.chat.update_ask(ask) {
                self.ask_form = AskForm::default();
                self.question_changed(cx);
            },
            ChatUpdate::Thinking(text) => {
                if self.chat.update_live_thinking(text) { self.live_clear_epoch += 1; }
                // Quadro que chega depois da parada não tem outro estado para tirá-lo.
                if self.chat.state.state != "working" { self.defer_live_clear(cx); }
            }
            ChatUpdate::Reset => {
                self.reset_artifacts(cx);
                self.system_notifications.reset_stream();
                // Transcript trocado: as perguntas respondidas desta sessão não valem mais.
                if let Some(key) = self.selected_key() {
                    self.answered_tools.retain(|(owner, _)| owner != &key);
                    self.answering.remove(&key);
                    self.plugin_presentations.remove(&key);
                    self.plugin_body_scrolls.remove(&key);
                    self.footer_drawer.remove(&key);
                }
                self.revision += 1;
                self.held_history = None;
                self.media_panel.release();
                self.terminal_suggestion.clear();
                self.plugin_band = Value::Null;
                self.plugin_tasks.clear();
                self.footer_dock_hash = 0;
                let had_cards = !self.plugin_context_cards.is_empty();
                self.plugin_context_cards.clear();
                self.plugin_expanded = None;
                self.plugin_pane_trees.clear();
                if had_cards && !self.in_tab_preview {
                    self.redraw(panes::Area::Side, cx);
                }
                self.plugin_panes.clear();
                self.plugin_shown = None;
                self.plugin_columns = None;
                self.plugin_source = None;
                self.plugin_caps.clear();
                self.plugin_local_tab = None;
                self.plugin_tabs_seen = None;
                self.plugin_hovered.clear();
                self.plugin_open_steps.clear();
                self.plugin_fields.clear();
                if let Some(task) = self.history_task.take() { task.abort(); }
                let had_rows = !self.chat.events.is_empty() || !self.row_ids.is_empty();
                // Mantém a conversa visível enquanto o histórico novo vem: na troca de harness só entra o aviso,
                // e no /clear a lista esvazia de uma vez quando o histórico vazio chega.
                self.chat.clear_transient();
                self.chat.forget_wire();
                self.queue_panel_changed(window, cx);
                self.turn_seen = None;
                self.stats = None;
                self.controls.clear_plan_preview();
                self.reset_details();
                self.cancel_preview_drop();
                self.clear_visible_preview();
                self.pending_chat.clear();
                self.replace_on_history = had_rows;
                self.replace_retry = 0;
                self.history_started = false;
                self.history_installed = had_rows;
                self.etag = None;
                self.tail_etag = None;
                self.cached_bytes = None;
                self.sse_cursor = None;
                if let Some(cache_key) = self.current_cache_key() { self.session_cache.evict(&cache_key); }
                self.load_history(cx);
                if had_rows { self.set_loading(false); }
            }
        }
    }

    /// Guarda o que está aberto, os filtros de cápsula e as âncoras de grupos na conversa que sai da tela; a chave
    /// leva o transcript, e um `/clear` não herda nada.
    fn keep_expanded(&mut self) {
        let Some(key) = self.selected_key() else { return; };
        self.refresh_group_anchors();
        if self.expanded.is_empty() { self.kept_expanded.remove(&key); }
        else { self.kept_expanded.insert(key.clone(), self.expanded.clone()); }
        if self.capsule_filters.is_empty() { self.kept_capsule_filters.remove(&key); }
        else { self.kept_capsule_filters.insert(key.clone(), self.capsule_filters.clone()); }
        if self.group_anchors.is_empty() { self.kept_group_anchors.remove(&key); }
        else { self.kept_group_anchors.insert(key, self.group_anchors.clone()); }
    }

    pub(super) fn refresh_group_anchors(&mut self) {
        capture_group_anchors(&self.conversation.items, &self.chat.events, &self.expanded, &self.capsule_filters, &mut self.group_anchors);
    }

    fn reset_details(&mut self) {
        self.expanded.clear();
        self.capsule_filters.clear();
        self.capsule_scrolls.clear();
        self.group_anchors.clear();
        self.table_column.clear();
        self.tables.clear();
        self.ask_form = AskForm::default();
        self.live_clear_epoch += 1;
    }

    // Quadro vazio encerra o item em voo; a espera evita piscar entre dois passos seguidos.
    fn defer_live_clear(&mut self, cx: &mut Context<Self>) {
        if self.chat.live_thinking.is_empty() { return; }
        let (connection, selection, epoch) = (self.connection, self.selection, self.live_clear_epoch);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            if let Some(this) = this.upgrade() {
                this.update(cx, |this, cx| {
                    if this.connection != connection || this.selection != selection || this.live_clear_epoch != epoch { return; }
                    this.chat.live_thinking.clear();
                    this.sync_rows(cx);
                    cx.notify();
                });
            }
        }).detach();
    }

    /// Enter e mudança do texto no compositor; o da prévia da aba chega aqui com a conversa dela no lugar.
    fn composer_event(&mut self, event: &InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            InputEvent::PressEnter { secondary: false, shift: false } if !self.connection_dialog => {
                if self.accept_mention(window, cx) { return; }
                // Lista do `/` aberta: o Enter é o clique no item marcado, como no Claude Desktop.
                let suggestions = self.visible_suggestions(cx);
                if let Some(command) = suggestions.get(self.suggest_pick.min(suggestions.len().saturating_sub(1))) {
                    self.pick_command(command.clone(), false, window, cx);
                    return;
                }
                if self.enter_on_ask(window, cx) { return; }
                self.submit(false, false, window, cx);
            }
            // Com "Na conversa" escolhido, o Ctrl+Enter é a saída para a Fila; nos outros modos ele segue sem ação.
            InputEvent::PressEnter { secondary: true, shift: false } if !self.connection_dialog
                && appearance::get().delivery_mode() == appearance::DeliveryMode::Conversation => {
                self.submit_as(false, false, true, window, cx);
            }
            // A lista de comandos acompanha o que se digita.
            // Texto e sugestões só aparecem na faixa de baixo; fora de `/`, edição de fila ou troca vazio/não-vazio,
            // o próprio `TextareaState` se redesenha sem reconstruir toda a área `Bottom`.
            InputEvent::Change => {
                self.suggest_pick = 0;
                self.owner_ask_armed = None;
                let (open, empty) = {
                    let input = self.composer.read(cx);
                    let rope = input.text();
                    let open = slash_token_open_in_rope(rope, input.selected_range(), self.suggest_dismissed.as_deref());
                    let empty = rope_is_blank(rope);
                    (open, empty)
                };
                let prev_slash_open = self.slash_open;
                if open && !prev_slash_open { self.ensure_commands(true, cx); }
                self.slash_open = open;
                let prev_empty = self.composer_empty;
                if !self.in_tab_preview { self.composer_empty = empty; }
                // "Enviar respostas" só aparece com texto no composer: a conversa redesenha quando ele esvazia ou volta a
                // ter texto, não a cada tecla.
                if empty != self.lettered_send_empty
                    && let Some(message) = self.selected_key().and_then(|key| self.lettered_picks.get(&key)).map(|p| p.message.clone()) {
                    self.lettered_send_empty = empty;
                    if let Some(row) = self.row_of(&message) { self.list_state.remeasure_items(row..row + 1); }
                    self.redraw(panes::Area::Conversation, cx);
                }
                let central_glow = self.new_chat_screen() && self.central_enabled();
                if should_redraw_bottom_on_change(prev_slash_open, open, prev_empty, empty, self.queue_edit_active(), central_glow, self.in_tab_preview) {
                    // A prévia é desenhada na raiz, fora da área de baixo.
                    if self.in_tab_preview { cx.notify(); } else { self.redraw(panes::Area::Bottom, cx); }
                }
            }
            InputEvent::Focus if !self.in_tab_preview && self.provider().0 == "claude" => {
                if self.offer_tip("slash") { cx.notify(); }
            }
            _ => {}
        }
    }

    fn toggle(&mut self, key: String, cx: &mut Context<Self>) {
        // Linha da prévia da busca ou da aba: o clique chega aqui com a conversa principal no lugar. A busca
        // vem antes, por cima da prévia da aba: a mesma chave pode estar nas duas.
        if self.toggle_in_search_preview(key.clone(), cx) { return; }
        if self.toggle_in_tab_preview(key.clone(), cx) { return; }
        self.toggle_here(key, cx);
    }

    fn toggle_here(&mut self, key: String, cx: &mut Context<Self>) {
        let batches = self.drawer_agent_groups(&key);
        if !agent_group::toggle_row(&mut self.expanded, &key, &batches) { toggle_detail(&mut self.expanded, &mut self.prepared, &key); }
        self.refresh_group_anchors();
        self.prepare_tools();
        if let Some(row) = self.row_of(&key) { self.list_state.remeasure_items(row..row + 1); }
        cx.notify();
    }

    /// A linha da conversa que mostra a chave: a dela, a do grupo que a contém, ou a linha
    /// de que ela é uma parte.
    fn row_of(&self, key: &str) -> Option<usize> {
        self.row_ids.iter().position(|id| id == key).or_else(|| {
            let events = &self.chat.events;
            self.conversation.items.iter().position(|item| match item {
                Item::Group { tools, .. } | Item::Agents { tools, .. } => tools.iter().any(|t| events[t.call].id == key),
                _ => false,
            })
        // Chave de uma parte da linha ("<linha>#…"): passo da lista de tarefas, tabela da resposta.
        }).or_else(|| self.row_ids.iter().position(|id| key.strip_prefix(id.as_str()).is_some_and(|rest| rest.starts_with('#'))))
    }

    fn cancel_preview_drop(&mut self) {
        self.preview_drop_epoch = self.preview_drop_epoch.wrapping_add(1);
        self.preview_drop_scheduled = false;
    }

    fn defer_preview_drop(&mut self, cx: &mut Context<Self>) {
        if self.preview_drop_scheduled || self.chat.preview.text.is_empty() { return; }
        self.preview_drop_scheduled = true;
        let (connection, selection, epoch) = (self.connection, self.selection, self.preview_drop_epoch);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            if let Some(this) = this.upgrade() {
                this.update(cx, |this, cx| {
                    if this.connection != connection || this.selection != selection || this.preview_drop_epoch != epoch { return; }
                    this.preview_drop_scheduled = false;
                    if this.chat.state.state == "working" { return; }
                    this.chat.clear_preview();
                    this.clear_visible_preview();
                    this.sync_rows(cx);
                    cx.notify();
                });
            }
        }).detach();
    }

    fn defer_queue_confirm(&mut self, id: String, cx: &mut Context<Self>) {
        let (connection, selection) = (self.connection, self.selection);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(QUEUE_CONFIRM_HOLD).await;
            if let Some(this) = this.upgrade() {
                this.update(cx, |this, cx| {
                    if this.connection != connection || this.selection != selection { return; }
                    if this.chat.finish_confirmed(&id) {
                        this.sync_rows(cx);
                        this.redraw(panes::Area::Conversation, cx);
                    }
                });
            }
        }).detach();
    }

    fn bridge_echo(&mut self, key: SessionKey, token: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SENT_BRIDGE).await;
            if let Some(this) = this.upgrade() {
                this.update(cx, |this, cx| {
                    let key = this.delivery.current(key);
                    if this.delivery.end_echo_bridge(&key, token) {
                        this.redraw(panes::Area::Bottom, cx);
                    }
                });
            }
        }).detach();
    }

    fn expire_delivered_later(&mut self, key: SessionKey, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(crate::delivery::DELIVERED_TTL).await;
            if let Some(this) = this.upgrade() {
                this.update(cx, |this, cx| {
                    let key = this.delivery.current(key);
                    if this.delivery.expire_delivered(&key) {
                        this.redraw(panes::Area::Bottom, cx);
                    }
                });
            }
        }).detach();
    }

    fn clear_visible_preview(&mut self) {
        self.preview_tick_epoch = self.preview_tick_epoch.wrapping_add(1);
        self.preview_tick_scheduled = false;
        self.preview_last_tick = None;
        self.preview_carry = 0.;
        self.preview_deadline = None;
        self.visible_preview = Preview::default();
        self.preview_cache = PreviewSource::default();
    }

    fn update_visible_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = &self.chat.preview;
        let extends = self.visible_preview.md == next.md && self.visible_preview.full == next.full
            && self.visible_preview.vivo == next.vivo && next.text.starts_with(&self.visible_preview.text);
        if self.visible_preview.text.is_empty() || next.vivo || cx.reduce_motion() || !extends {
            let next = next.clone();
            // A prévia trocada inteira quase sempre só cresceu: o começo já pronto continua valendo.
            let cache = std::mem::take(&mut self.preview_cache);
            self.clear_visible_preview();
            (self.visible_preview, self.preview_cache) = (next, cache);
            return;
        }
        self.preview_deadline = Some(Instant::now() + Duration::from_millis(1200));
        self.schedule_preview_tick(window, cx);
    }

    /// Um passo por quadro da tela: o texto anda no ritmo da mola da rolagem, não num relógio próprio.
    fn schedule_preview_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview_tick_scheduled || self.visible_preview.text == self.chat.preview.text { return; }
        self.preview_tick_scheduled = true;
        let (connection, selection, epoch) = (self.connection, self.selection, self.preview_tick_epoch);
        cx.on_next_frame(window, move |this, window, cx| {
            if this.connection != connection || this.selection != selection || this.preview_tick_epoch != epoch { return; }
            this.preview_tick_scheduled = false;
            this.advance_visible_preview(window, cx);
        });
    }

    fn advance_visible_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rest) = self.chat.preview.text.strip_prefix(&self.visible_preview.text) else {
            self.update_visible_preview(window, cx);
            self.sync_rows(cx);
            cx.notify();
            return;
        };
        let remaining_chars = rest.chars().count();
        if remaining_chars == 0 { (self.preview_last_tick, self.preview_carry) = (None, 0.); return; }
        let now = Instant::now();
        let elapsed = self.preview_last_tick.replace(now).map(|last| now.duration_since(last).as_secs_f64()).unwrap_or(1. / 60.);
        let remaining_time = self.preview_deadline.unwrap_or(now).saturating_duration_since(now).as_secs_f64().max(0.05);
        let pace = 160.0_f64.max(remaining_chars as f64 / remaining_time);
        let count;
        (count, self.preview_carry) = preview_step(self.preview_carry, pace, elapsed, remaining_chars);
        // Quadro sem caractere novo não muda a tela: só espera o próximo.
        if count == 0 { self.schedule_preview_tick(window, cx); return; }
        self.visible_preview.text.extend(rest.chars().take(count));
        // O texto que anda só existe nas linhas da conversa: as outras áreas ficam como estão.
        if !self.sync_preview_row(cx) { self.sync_tail_rows(cx); }
        self.redraw(panes::Area::Conversation, cx);
        if count < remaining_chars { self.schedule_preview_tick(window, cx); }
        else { (self.preview_last_tick, self.preview_carry) = (None, 0.); }
    }

    fn known_event_ids(&self) -> HashSet<String> {
        self.chat.events.iter().map(|event| event.id.clone()).collect()
    }

    fn confirm_chat_message(&mut self, event: &ChatEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.selected_key() else { return; };
        if event.kind == "user_msg" && let Some(text) = event.text.as_deref() {
            if let Some(arrived) = self.delivery.confirm_real(&key, &event.id, event.ts, text) {
                self.uncertain_arrived(&key, arrived, window, cx);
            }
        } else if self.delivery.observe_turn_progress(&key, &event.id, event.kind.as_str(), event.ts) {
            self.redraw(panes::Area::Bottom, cx);
        }
    }

    fn history_target(server: &str, name: &str) -> sidebar::Target {
        sidebar::Target::new(&servers::norm(server), name)
    }

    pub(super) fn record_input_history(&mut self, server: &str, name: &str, text: &str) {
        self.input_history.entry(Self::history_target(server, name)).or_default().record(text);
    }

    pub(super) fn reset_input_history_nav(&mut self, server: &str, name: &str) {
        if let Some(history) = self.input_history.get_mut(&Self::history_target(server, name)) {
            history.reset_navigation();
        }
    }

    pub(super) fn clear_input_history(&mut self, server: &str, name: &str) {
        self.input_history.remove(&Self::history_target(server, name));
    }

    pub(super) fn seed_input_history(&mut self, events: &[ChatEvent], complete: bool) {
        let Some(session) = self.selected.as_ref().filter(|s| !s.orq() && !s.read_only()) else { return; };
        let Some(source) = session.jsonl.as_deref().filter(|jsonl| !jsonl.is_empty()) else { return; };
        let Some(target) = self.selected_target() else { return; };
        let history = self.input_history.entry(target).or_default();
        if history.seed_complete(source) { return; }
        let prior: Vec<String> = events.iter().filter_map(composer::history_entry_from_event).collect();
        history.seed(source, &prior, complete);
    }

    /// O envio saiu: o histórico ganha o texto, e o rascunho, o campo, as citações e os anexos que ainda o guardam
    /// (iguais) saem.
    fn clear_sent(&mut self, key: &SessionKey, history: Option<String>, draft: Option<&String>, text: &str, window: &mut Window,
        cx: &mut Context<Self>) {
        if let Some(field) = history { self.record_input_history(&key.server, &key.name, &field); }
        if let Some(draft) = draft {
            if self.drafts.get(key).is_some_and(|saved| saved == draft) { self.drafts.remove(key); }
            let current = self.selected_key().as_ref() == Some(key);
            if current && !draft.is_empty() && self.composer.read(cx).value().as_ref() == draft {
                self.dictation.drop_clips(key);
                self.composer.update(cx, |input, cx| input.set_value("", window, cx));
            }
        }
        self.sent_context_refs(key, text);
        // Só os anexos que subiram nesta mensagem saem; um anexado depois continua no campo.
        if let Some(list) = self.attachments.get_mut(key) {
            let mut gone = Vec::new();
            list.retain(|a| {
                let keep = !matches!(&a.state, AttachState::Uploaded(up) if text.contains(&up.path));
                if !keep { gone.extend(a.image.clone()); }
                if let Some(voice) = a.voice.as_ref().filter(|_| !keep) { voice.forget(); }
                keep
            });
            if list.is_empty() { self.attachments.remove(key); }
            for image in gone { release_image(image, window, cx); }
        }
    }

    /// O envio incerto apareceu na conversa: o aviso já saiu do registro, e o texto que voltou ao campo sai se
    /// ninguém o mexeu.
    fn uncertain_arrived(&mut self, key: &SessionKey, arrived: crate::delivery::Arrived, window: &mut Window, cx: &mut Context<Self>) {
        self.log_untimed_proofs();
        self.clear_sent(key, arrived.history, Some(&arrived.field), &arrived.text, window, cx);
        self.sync_working_row(cx);
        self.redraw(panes::Area::Bottom, cx);
        cx.notify();
    }

    /// Sem texto nem nome: só o rastro de que a prova foi uma linha sem horário, que outro aparelho também daria.
    fn log_untimed_proofs(&mut self) {
        for _ in 0..self.delivery.take_untimed_proofs() {
            crate::log_line("envio: incerto dado por chegado por uma linha sem horário na conversa");
        }
    }

    fn commands_key(&self, cx: &App) -> Option<String> {
        if self.selected.is_none() { return self.new_chat_commands(cx).map(|source| source.key); }
        let (server, session) = (self.session_server()?, self.selected.as_ref()?);
        Some(format!("{server}|{}|{}", session.provider, session.name))
    }

    /// A tela sem sessão (nem conversa fechada aberta, nem criação em voo) busca a lista da conversa que vai nascer.
    fn new_chat_commands(&self, cx: &App) -> Option<create::NewChatCommands> {
        if !self.new_chat_screen() || self.reopen.is_some() || self.opening.is_some() { return None; }
        self.new_chat.as_ref()?.read(cx).command_source()
    }

    fn command_list(&self, cx: &App) -> &[CommandInfo] {
        self.commands_key(cx).and_then(|key| self.commands.get(&key)).and_then(|r| r.as_ref().ok()).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Comando digitado (`/compact`, `/btw …`) vai sem os blocos das referências, que o desfariam.
    fn sends_alone(&self, text: &str, cx: &App) -> bool {
        composer::typed_command(self.command_list(cx), text).is_some() || composer::side_question(text)
    }

    // Codex muda a lista conforme o modo: sempre relê. Os demais usam a lista já buscada, salvo `force`
    // (abrir o `/` ou o painel), que mantém a guardada na tela enquanto a nova chega.
    fn ensure_commands(&mut self, force: bool, cx: &App) {
        if self.selected.is_none() {
            let Some(source) = self.new_chat_commands(cx) else { return; };
            if !force && self.commands.get(&source.key).is_some_and(|r| r.is_ok()) { return; }
            self.new_chat_commands_seen = Some(source.key.clone());
            self.commands_seq += 1;
            let seq = self.commands_seq;
            self.commands_latest.insert(source.key.clone(), seq);
            let (connection, tx) = (self.connection, self.tx.clone());
            self.runtime.spawn(async move {
                let result = source.api.new_chat_commands(source.cwd.as_deref(), source.config.as_deref(), source.headless).await;
                let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Commands(source.key, seq, result) }).await;
            });
            return;
        }
        let (Some(api), Some(session), Some(cache)) = (self.session_api(), self.selected.clone(), self.commands_key(cx)) else { return; };
        if !force && session.provider != "codex" && self.commands.get(&cache).is_some_and(|r| r.is_ok()) { return; }
        self.commands_seq += 1;
        let seq = self.commands_seq;
        self.commands_latest.insert(cache.clone(), seq);
        let (connection, tx) = (self.connection, self.tx.clone());
        self.runtime.spawn(async move {
            let result = api.commands(&session.name).await;
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Commands(cache, seq, result) }).await;
        });
    }

    fn can_send(&self) -> bool {
        !self.connection_dialog && self.chat_online && self.history_installed
            && self.selected.as_ref().is_some_and(SessionInfo::takes_messages)
    }

    /// O plugin desta sessão, com ou sem terminal, responde o `/btw` num painel (`caps` do `plugin_ui`).
    fn btw_ready(&self) -> bool {
        self.plugin_caps.iter().any(|cap| cap == "btw")
    }

    /// Conversa escolhida, texto e anexos da tela sem sessão: o reenvio só sai com tudo igual ao do Enviar.
    fn new_chat_snapshot(&self, cx: &App) -> NewChatSnapshot {
        // As falas à espera entram na lista só no Enviar.
        let attached = self.attachments.get(&create::new_chat_key()).map(|list| list.iter().filter(|a| a.voice.is_none()).map(|a| a.id).collect()).unwrap_or_default();
        (self.selection, self.composer.read(cx).value().to_string(), attached)
    }

    /// Manda o Enviar guardado, se o texto, os anexos e a conversa ainda são os dele.
    fn resend_held(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.held_send.take().is_some_and(|sent| sent == self.new_chat_snapshot(cx)) { self.submit(false, false, window, cx); }
    }

    // `confirmed` = a pessoa já aceitou o aviso de comando destrutivo para este mesmo texto.
    fn submit(&mut self, steer: bool, confirmed: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.submit_as(steer, confirmed, false, window, cx);
    }

    /// `queue_only`: o Ctrl+Enter com "Na conversa" escolhido deixa a mensagem no painel "Na fila".
    fn submit_as(&mut self, steer: bool, confirmed: bool, queue_only: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.defer_dictation_send(steer, queue_only, window, cx) { return; }
        // Em edição, o Enter e o Enviar atualizam a mensagem da fila em vez de mandar outra.
        if self.selected.is_some() && self.queue_edit_active() { self.submit_queue_edit(window, cx); return; }
        if self.selected.is_none() && self.reopen.is_some() { self.send_reopen(window, cx); return; }
        if self.selected.is_none() {
            let text = self.composer.read(cx).value().to_string();
            // O Enter chega aqui com a conversa anterior ainda nascendo: o que ela limpar ao nascer não pode incluir isto.
            if self.new_chat.as_ref().is_some_and(|view| view.read(cx).creating) {
                window.push_notification(Notification::info(tr_shared("nova_conversa_criando", &[])), cx);
                return;
            }
            self.attach_voices(&create::new_chat_key());
            let attached = self.attachments.get(&create::new_chat_key()).map(|list| list.iter()
                .map(|a| (a.name.clone(), a.bytes.clone(), a.image.is_some() || composer::image_format(&a.name).is_some(), a.voice.as_ref().map(|voice| dictation::voice_request(voice.seconds())))).collect::<Vec<_>>())
                .unwrap_or_default();
            if text.trim().is_empty() && attached.is_empty() { return; }
            if let Some(view) = self.new_chat.clone() {
                // Barrado pelo "sem login" do Antigravity ou com opções carregando: o Enviar espera a leitura (`receive_create`).
                if view.update(cx, |view, cx| view.recheck_agy_before_send(cx) || view.hold_send(cx)) {
                    self.held_send = Some(self.new_chat_snapshot(cx));
                    cx.notify();
                    return;
                }
                let selection = self.selection;
                let names = attached.iter().map(|(name, ..)| name.clone()).collect();
                let refs = if self.sends_alone(&text, cx) { Vec::new() } else { self.context_refs_snapshot(&create::new_chat_key(), &text) };
                let first = create::FirstMessage { selection, text: text.clone(), refs, ids: self.identities(), files: attached };
                view.update(cx, |view, cx| view.create(Some(first), cx));
                if view.read(cx).creating {
                    self.hold_first_refs();
                    self.begin_opening(view, text, names, window, cx);
                }
                cx.notify();
            }
            return;
        }
        if !self.can_send() { return; }
        let Some(key) = self.selected_key() else { return; };
        let text = self.composer.read(cx).value().to_string();
        if !self.sends_alone(&text, cx) { self.attach_voices(&key); }
        let attached = self.attachments.get(&key).is_some_and(|list| !list.is_empty());
        // Comando digitado (`/compact`, `/btw …`) vai sozinho: blocos na frente o desfariam, e a bandeja fica para a
        // próxima mensagem.
        let command = self.sends_alone(&text, cx);
        // As referências do Enter: a mensagem pode sair só depois dos anexos subirem, com a bandeja já mudada.
        let refs = if command { Vec::new() } else { self.context_refs_snapshot(&key, &text) };
        let referenced = !refs.is_empty();
        if text.trim().is_empty() && !attached && !referenced { return; }
        let flying = self.delivery.pending(&key);
        // Anexo e referência saem só depois do envio em voo: ficam no lugar até a resposta dele, como o que já está subindo.
        if self.uploading.contains_key(&key) || flying && (attached || referenced) {
            self.action_feedback.insert(key, (tr("refs_wait_sending"), true));
            cx.notify();
            return;
        }
        // Com anexo a legenda vai na frente do prompt: o comando do campo continua sendo o da mensagem.
        let provider = self.provider().0.to_owned();
        if let Some(command) = composer::typed_command(self.command_list(cx), &text).cloned() {
            if let Some(warning) = composer::blocked_command(&provider, &command, self.btw_ready()) {
                self.action_feedback.insert(key, (tr(warning).replace("{cmd}", &format!("/{}", command.name)), true));
                cx.notify();
                return;
            }
            if command.destructive && !confirmed && !appearance::get().skip_chat_confirmations {
                self.confirm = Some(Confirm::Destructive(text));
                self.confirm_no_ask = false;
                cx.notify();
                return;
            }
        }
        self.confirm = None;
        if let Some(at) = self.owner_ask_here().map(|ask| ask.at) { self.owner_ask_typed.insert(key.clone(), at); }
        self.action_feedback.remove(&key);
        // O grupo é o da hora do Enter: o texto pode sair depois, com outra conversa aberta ou o grupo mudado.
        let group = if steer { None } else { self.group_targets(&key, &text) };
        let steer = if queue_only { SendTiming::Queued } else {
            let steer = steer || group.is_none() && !command && self.queue_sends_direct();
            self.queue_timing(steer, group.is_none() && !command, &text)
        };
        let steer = if flying || attached { steer.after_wait() } else { steer };
        // Sem terminal, o `/btw` só sai traduzido e com o plugin anunciando que o atende; mesmo com a lista de
        // comandos ainda vazia (sem `blocked_command`), nunca vai cru ao Claude Code.
        let surface_btw = group.is_none() && self.plugin_source == Some(crate::plugin_ui::UiSource::Surface) && composer::side_question(&text);
        if surface_btw && !self.btw_ready() {
            self.action_feedback.insert(key, (tr("command_btw_unavailable").replace("{cmd}", "/btw"), true));
            cx.notify();
            return;
        }
        self.reveal_on_send(&key.server, &key.name, window, cx);
        let field = text.clone();
        let text = if surface_btw { composer::surface_side_question(&text) } else { text };
        // Enter com um envio em voo não se perde: o texto sai do campo e vai na vez dele.
        if flying {
            self.delivery.hold(key.clone(), text, field, steer, group);
            self.clear_sent_field(&key, window, cx);
            return;
        }
        let known = self.known_event_ids();
        // O campo esvazia no Enter, sem esperar o backend: o que for digitado depois é outra mensagem. Com anexo também;
        // a legenda viaja com os uploads e volta ao campo se o envio não sair.
        if attached {
            self.start_uploads(key.clone(), text, field, refs, steer, known, group, cx);
            if self.uploading.contains_key(&key) { self.clear_sent_field(&key, window, cx); }
            return;
        }
        // As referências da bandeja vão antes do digitado; o que volta ao campo numa falha é só o digitado.
        let message = quotes::compose_refs(&refs, &text);
        // Só o texto digitado, sozinho, ganha o destino local e viaja até ele; o resto entra como sempre. Com a sessão
        // trabalhando e sem "mandar direto" nem "Na conversa", o destino é o painel "Na fila"; senão, o fim da conversa.
        // Texto longo fica no caminho de sempre: a bolha local o mostraria inteiro, sem o corte da mensagem gravada.
        let flies = refs.is_empty() && !command && group.is_none() && send_flight::flies(&field);
        let idle = self.chat.state.state != "working";
        // Com a entrega parada a mensagem fica no painel mesmo com a sessão parada: é para lá que ela viaja.
        let stalled = self.chat.state.problema.as_deref() == Some(STALLED);
        let to_queue = (!idle || stalled) && !matches!(steer, SendTiming::Direct | SendTiming::Conversation);
        let known_before = if flies { known.clone() } else { HashSet::new() };
        if self.deliver(key.clone(), message, field.clone(), steer, known, group, cx) {
            if flies { self.send_takeoff(&field, idle, to_queue, known_before, window, cx); }
            self.delivery.mark_typed(&key, field);
            self.clear_sent_field(&key, window, cx);
        }
    }

    /// Texto que saiu do campo no Enter não fica nele nem no rascunho guardado da conversa.
    fn clear_sent_field(&mut self, key: &SessionKey, window: &mut Window, cx: &mut Context<Self>) {
        self.reset_input_history_nav(&key.server, &key.name);
        self.drafts.remove(key);
        self.stop_audio("dictation");
        self.dictation.send_clips(key);
        // A resposta das letras saiu com o texto: o destaque some e o que for digitado depois não é tomado por ela.
        if let Some(picks) = self.lettered_picks.remove(key) {
            let field = self.composer.read(cx).value().to_string();
            self.sent_picks.insert(key.clone(), (field, picks));
            self.redraw(panes::Area::Conversation, cx);
        }
        self.composer.update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    /// Envio que falhou devolve ao campo o que saiu dele, na ordem, antes do que foi digitado depois.
    fn return_to_field(&mut self, key: &SessionKey, mut texts: Vec<String>, current: bool, window: &mut Window, cx: &mut Context<Self>) {
        let rest = if current { self.composer.read(cx).value().to_string() } else { self.drafts.get(key).cloned().unwrap_or_default() };
        if !rest.trim().is_empty() { texts.push(rest); }
        let merged = texts.join("\n");
        self.dictation.return_clips(key, key, &merged);
        if current { self.composer.update(cx, |input, cx| input.set_value(merged, window, cx)); }
        else { self.drafts.insert(key.clone(), merged); }
        // Sem as letras de volta, o próximo toque poria a resposta de novo depois da que voltou.
        if let Some((_, picks)) = self.sent_picks.remove(key) {
            self.lettered_picks.insert(key.clone(), picks);
            self.redraw(panes::Area::Conversation, cx);
        }
    }

    /// `group`: com o "mandar pro grupo" ligado no Enter, os nomes que recebem (ela e os membros).
    fn deliver(&mut self, key: SessionKey, text: String, draft: String, steer: impl Into<SendTiming>, known: HashSet<String>, group: Option<Vec<String>>, cx: &mut Context<Self>) -> bool {
        if !self.post(key.clone(), text, draft, steer.into(), known, group, cx) { return false; }
        self.sync_working_row(cx);
        self.error = None;
        self.stop_feedback.remove(&key);
        self.follow_engage(cx);
        // O envio muda o aviso, o botão e o erro da faixa de baixo, que é guardada entre quadros.
        cx.notify();
        true
    }

    /// O envio em si, sem mexer na conversa aberta: serve também ao texto que esperava a vez noutra sessão.
    fn post(&mut self, key: SessionKey, text: String, draft: String, steer: SendTiming, known: HashSet<String>, group: Option<Vec<String>>, cx: &mut Context<Self>) -> bool {
        // Sessão fora da tela (envio nomeado pela voz, fila de outra sessão) usa a conexão guardada da máquina dela.
        let Some(api) = self.api_for(&key.server).or_else(|| self.machine_api(&servers::norm(&key.server))) else {
            self.action_feedback.insert(key, (tr("server_changed"), true));
            cx.notify();
            return false;
        };
        let selected = self.selected_key().as_ref() == Some(&key);
        // Só a conversa aberta tem o painel "Na fila" à vista; a de fora vai sem histórico conhecido.
        let (queued, panel_ids): (Vec<String>, HashSet<String>) = if selected {
            let panel = self.chat.queue_panel();
            (
                panel.entries.iter().map(|e| e.text.clone()).collect(),
                panel.entries.iter().map(|e| e.id.clone()).collect(),
            )
        } else {
            (Vec::new(), HashSet::new())
        };
        if !self.delivery.begin_beside(key.clone(), text.clone(), known, &queued) { cx.notify(); return false; }
        self.delivery.note_panel_ids(&key, panel_ids);
        // O `/steer` do Claude com terminal ignora o texto, e o do Kimi e do Antigravity com terminal só aperta a tecla
        // da fila da TUI; `/input` orienta somente a entrada deste envio.
        let typed = |provider: &str| matches!(provider, "claude" | "kimi" | "antigravity");
        let kind = self.session_named(&key.server, &key.name).map(|s| (typed(&s.provider), s.headless))
            .or_else(|| selected.then(|| { let (provider, headless) = self.provider(); (typed(provider), headless) }));
        let terminal_claude = steer == SendTiming::Direct && kind == Some((true, false));
        let (connection, tx) = (self.connection, self.tx.clone());
        self.runtime.spawn(async move {
            let result = match group {
                Some(names) => api.broadcast(&names, &text).await.and_then(|results| group_sheet::group_delivery(&key.name, results)),
                None if terminal_claude => api.send_direct(&key.name, &text).await,
                None if steer == SendTiming::Direct => api.steer_text(&key.name, &text).await,
                None if steer == SendTiming::Conversation => api.send_conversation(&key.name, &text).await,
                None if matches!(steer, SendTiming::Jev { .. }) => {
                    let SendTiming::Jev { task, message } = steer else { unreachable!() };
                    api.send_decided(&key.name, &text, &task, &message).await
                }
                None => api.send(&key.name, &text).await,
            };
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Sent(key, text, draft, result) }).await;
        });
        true
    }

    fn start_uploads(&mut self, key: SessionKey, draft: String, field: String, refs: Vec<crate::context_refs::ContextRef>, steer: SendTiming, known: HashSet<String>, group: Option<Vec<String>>, cx: &mut Context<Self>) {
        let Some(api) = self.api_for(&key.server) else { return; };
        let done = Payload::UploadsDone(key.clone(), draft, field, refs, steer, known, group);
        self.upload_batch(key, api, done, cx);
    }

    /// Os anexos de `key` sobem por `api` um por vez: o que já subiu não sobe de novo numa nova tentativa, e falha para a
    /// fila sem repetir. `done` chega à tela no fim; o compositor do Assistente fecha o lote dele com outro.
    fn upload_batch(&mut self, key: SessionKey, api: Api, done: Payload, cx: &mut Context<Self>) {
        let Some(list) = self.attachments.get_mut(&key) else { return; };
        let mut jobs = Vec::new();
        for attachment in list.iter_mut() {
            if matches!(attachment.state, AttachState::Uploaded(_)) { continue; }
            // O que ainda sobe desde o anexo é esperado; o que já falhou sobe de novo aqui, uma vez.
            let background = attachment.upload.as_ref().filter(|_| attachment.state == AttachState::Uploading).map(|b| b.result.clone());
            if background.is_none() { attachment.state = AttachState::Waiting; }
            jobs.push((attachment.id, attachment.name.clone(), attachment.bytes.clone(), background));
        }
        self.uploading.insert(key.clone(), list.iter().map(|a| a.id).collect());
        let (connection, tx, uploads) = (self.connection, self.tx.clone(), self.uploads_for(&key));
        self.runtime.spawn(async move {
            let retention = if matches!(uploads, disk::Uploads::Local { .. }) { disk::retention(&api).await } else { None };
            for (id, name, bytes, background) in jobs {
                if let Some(mut background) = background {
                    let done = background.wait_for(Option::is_some).await.ok().and_then(|done| (*done).clone()).and_then(Result::ok);
                    // Repete o resultado: o aviso do upload de fundo pode ter sido descartado com a conexão.
                    if let Some(uploaded) = done {
                        if tx.send(Envelope { connection, selection: None, payload: Payload::UploadStep(key.clone(), id, Some(Ok(uploaded))) }).await.is_err() { return; }
                        continue;
                    }
                }
                let _ = tx.send(Envelope { connection, selection: None, payload: Payload::UploadStep(key.clone(), id, None) }).await;
                let report = upload_reporter(tx.clone(), connection, key.clone(), id);
                let result = uploads.upload(&api, &key.name, &name, bytes.to_vec(), retention, report).await;
                let failed = result.is_err();
                if tx.send(Envelope { connection, selection: None, payload: Payload::UploadStep(key.clone(), id, Some(result)) }).await.is_err() { return; }
                if failed { break; }
            }
            let _ = tx.send(Envelope { connection, selection: None, payload: done }).await;
        });
        cx.notify();
    }

    fn receive_upload(&mut self, key: SessionKey, id: u64, result: Option<Result<Uploaded, Failure>>) {
        let Some(attachment) = self.attachments.get_mut(&key).and_then(|list| list.iter_mut().find(|a| a.id == id)) else { return; };
        // Envio novo (ou tentativa de novo) começa do zero.
        if result.is_none() { attachment.sent = None; }
        attachment.state = match result {
            None => AttachState::Uploading,
            Some(Ok(uploaded)) => AttachState::Uploaded(uploaded),
            Some(Err(error)) if error.uncertain => AttachState::Failed(tr("attach_uncertain")),
            Some(Err(error)) if error.status == Some(413) => AttachState::Failed(tr("attach_too_big")),
            Some(Err(error)) => AttachState::Failed(Self::failure(&error)),
        };
    }

    fn finish_uploads(&mut self, key: SessionKey, draft: String, field: String, refs: Vec<crate::context_refs::ContextRef>, steer: SendTiming, known: HashSet<String>, group: Option<Vec<String>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(batch) = self.uploading.remove(&key) else { return; };
        let uploads: Option<Vec<_>> = self.attachments.get(&key).and_then(|list| list.iter().filter(|a| batch.contains(&a.id))
            .map(|attachment| match &attachment.state {
                AttachState::Uploaded(up) => Some((attachment.image.is_some() || composer::image_format(&attachment.name).is_some(),
                    sent_upload(up.clone(), attachment.voice.as_ref().map(|voice| dictation::voice_request(voice.seconds()))))),
                _ => None,
            }).collect());
        let current = self.selected_key().as_ref() == Some(&key);
        let Some(uploads) = uploads else {
            self.action_feedback.insert(key.clone(), (tr("attach_not_sent"), true));
            // A legenda saiu do campo no Enter: sem envio, ela volta.
            if !field.is_empty() { self.return_to_field(&key, vec![field], current, window, cx); }
            return;
        };
        let caption = quotes::compose_refs(&refs, &draft);
        let message = composer::compose_prompt(&caption, &uploads, |speech| tr("attach_video_speech").replace("{texto}", speech));
        // A faixa do anexo some com o envio: o vídeo que foi sem quadros nem fala fica dito no aviso de baixo.
        let gaps: Vec<String> = self.attachments.get(&key).map(|list| list.iter().filter(|a| batch.contains(&a.id))
            .filter_map(|a| match &a.state { AttachState::Uploaded(up) => up.note.map(|gap| format!("{}: {}", a.name, gap.shown())), _ => None })
            .collect()).unwrap_or_default();
        if self.deliver(key.clone(), message, field.clone(), steer, known, group, cx) {
            self.delivery.mark_typed(&key, field);
            if !gaps.is_empty() { self.action_feedback.insert(key.clone(), (gaps.join(" "), true)); }
        }
        else if !field.is_empty() { self.return_to_field(&key, vec![field], current, window, cx); }
    }

    fn add_attachment(&mut self, key: &SessionKey, name: String, bytes: Vec<u8>) -> Result<(), String> {
        if composer::is_audio(&name) { return Err(tr("attach_audio").replace("{name}", &name)); }
        if bytes.len() as u64 > api::MAX_BYTES { return Err(tr("attach_too_big_named").replace("{name}", &name)); }
        let image = composer::image_format(&name).map(|format| Arc::new(Image::from_bytes(format, bytes.clone())));
        self.attach_seq += 1;
        let bytes = Arc::new(bytes);
        let upload = self.background_upload(key, self.attach_seq, &name, &bytes);
        let state = if upload.is_some() { AttachState::Uploading } else { AttachState::Waiting };
        let attachment = Attachment { id: self.attach_seq, name, bytes, image, state, upload, sent: None, voice: None };
        self.attachments.entry(key.clone()).or_default().push(attachment);
        Ok(())
    }

    // Na sessão que já existe o anexo sobe ao entrar; a conversa por nascer só sobe depois de criada.
    fn background_upload(&self, key: &SessionKey, id: u64, name: &str, bytes: &Arc<Vec<u8>>) -> Option<Background> {
        if *key == create::new_chat_key() { return None; }
        let api = self.attachment_api(key)?;
        let (connection, tx, uploads) = (self.connection, self.tx.clone(), self.uploads_for(key));
        let (key, name, bytes) = (key.clone(), name.to_owned(), bytes.clone());
        let (done, result) = tokio::sync::watch::channel(None);
        let task = self.runtime.spawn(async move {
            let retention = if matches!(uploads, disk::Uploads::Local { .. }) { disk::retention(&api).await } else { None };
            let report = upload_reporter(tx.clone(), connection, key.clone(), id);
            let outcome = uploads.upload(&api, &key.name, &name, bytes.to_vec(), retention, report).await;
            // A tela recebe antes do envio que espera: quando ele fecha o lote, o estado já está no anexo.
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::UploadStep(key, id, Some(outcome.clone())) }).await;
            let _ = done.send(Some(outcome));
        }).abort_handle();
        Some(Background { task, result })
    }

    fn receive_files(&mut self, key: SessionKey, owner: Option<SessionOwner>, generation: u64, files: Vec<Result<Picked, String>>, cx: &mut Context<Self>) {
        let current_generation = self.check_dictation_owner(cx);
        let attachment_key = self.delivery.current(key.clone());
        let mut problems = Vec::new();
        let mut audio_problems = Vec::new();
        let mut attached = false;
        for file in files {
            match file {
                // O Assistente não transcreve arquivo: o áudio cai no anexo, que o recusa com o motivo.
                Ok(picked) if composer::is_audio(&picked.name) && key != assistant::assistant_key() => {
                    let result = if generation != current_generation || owner.is_none() || owner != self.dictation_owner(cx)
                        || self.composer_key().as_ref() != Some(&key) {
                        Err(tr("attach_audio_session_changed"))
                    } else { self.transcribe_file(&key, picked.name, picked.bytes, cx) };
                    if let Err(problem) = result { audio_problems.push(problem); }
                }
                file => match file.and_then(|picked| self.add_attachment(&attachment_key, picked.name, picked.bytes)) {
                    Ok(_) => attached = true,
                    Err(problem) => problems.push(problem),
                },
            }
        }
        if attached { self.tour_event(crate::tour::TourEvent::ContextAdded, cx); }
        if key == attachment_key { problems.extend(audio_problems); }
        else if !audio_problems.is_empty() { self.action_feedback.insert(key, (audio_problems.join(" "), true)); }
        if problems.is_empty() { self.action_feedback.remove(&attachment_key); }
        else { self.action_feedback.insert(attachment_key, (problems.join(" "), true)); }
    }

    /// O compositor que recebe anexos agora: o do Assistente com a conversa dele à vista, senão o da sessão.
    fn attach_key(&self) -> Option<SessionKey> {
        if self.assistant_composing() { Some(assistant::assistant_key()) } else { self.composer_key() }
    }

    // Leitura do disco fora da janela.
    fn read_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(key) = self.attach_key() else { return; };
        if paths.is_empty() || self.uploading.contains_key(&key) { return; }
        let generation = self.check_dictation_owner(cx);
        let owner = self.dictation_owner(cx);
        let (connection, tx) = (self.connection, self.tx.clone());
        self.runtime.spawn(async move {
            let files = tokio::task::spawn_blocking(move || paths.into_iter().map(|path| {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "arquivo".into());
                read_file(&path, &name).map(|bytes| Picked { name, bytes })
            }).collect()).await.unwrap_or_default();
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Files(key, owner, generation, files) }).await;
        });
        cx.notify();
    }

    fn pick_files(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.attach_key() else { return; };
        let prompt = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: None });
        cx.spawn(async move |this, cx| {
            let chosen = prompt.await;
            let Some(this) = this.upgrade() else { return; };
            this.update(cx, |this, cx| match chosen {
                // A escolha volta depois: só vale se o compositor à vista ainda é o mesmo.
                Ok(Ok(Some(paths))) if this.attach_key().as_ref() == Some(&key) => this.read_paths(paths, cx),
                Ok(Ok(_)) => {}
                _ => { this.action_feedback.insert(key, (tr("picker_failed"), true)); cx.notify(); }
            });
        }).detach();
    }

    // Colar: imagem vira anexo e arquivo copiado vira anexo; texto segue para o campo.
    fn paste(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let Some(key) = self.attach_key() else { return false; };
        let mut paths = Vec::new();
        let mut took = false;
        let mut attached = false;
        let mut problems = Vec::new();
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => {
                    took = true;
                    let ext = image.format.mime_type().rsplit('/').next().unwrap_or("png").replace("svg+xml", "svg").replace("jpeg", "jpg");
                    let name = format!("colado-{}.{ext}", self.attach_seq + 1);
                    match self.add_attachment(&key, name, image.bytes.clone()) {
                        Ok(()) => attached = true,
                        Err(problem) => problems.push(problem),
                    }
                }
                ClipboardEntry::ExternalPaths(list) => { took = true; paths.extend(list.paths().iter().cloned()); }
                _ => {}
            }
        }
        if !problems.is_empty() { self.action_feedback.insert(key, (problems.join(" "), true)); }
        if !paths.is_empty() { self.read_paths(paths, cx); }
        // A imagem colada não passa pelo `receive_files`.
        if attached { self.tour_event(crate::tour::TourEvent::ContextAdded, cx); }
        took
    }

    fn remove_attachment(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.attach_key() else { return; };
        if self.uploading.contains_key(&key) { return; }
        if let Some(list) = self.attachments.get_mut(&key) {
            let gone = list.iter().position(|a| a.id == id).map(|n| list.remove(n));
            if list.is_empty() { self.attachments.remove(&key); }
            if let Some(gone) = gone {
                if let Some(upload) = gone.upload { upload.task.abort(); }
                if let Some(image) = gone.image { release_image(image, window, cx); }
                if let Some(voice) = gone.voice { self.discard_voice(key, voice, cx); }
            }
        }
        cx.notify();
    }

    fn open_recent(&mut self, cx: &mut Context<Self>) {
        let (Some(api), Some(key)) = (self.session_api(), self.selected_key()) else { return; };
        if self.recent.as_ref().is_some_and(|recent| recent.key == key) { self.close_recent(); cx.notify(); return; }
        self.command_panel = false;
        self.close_controls();
        self.recent = Some(Recent { key: key.clone(), files: None });
        let (connection, tx, uploads) = (self.connection, self.tx.clone(), self.uploads_for(&key));
        self.runtime.spawn(async move {
            let result = uploads.list(&api, &key.name).await;
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Recent(key, result) }).await;
        });
        cx.notify();
    }

    // Baixa de volta um anexo do cofre e o põe no campo como qualquer outro, sem citar caminho por presunção.
    fn reattach(&mut self, filename: String, cx: &mut Context<Self>) {
        let (Some(api), Some(key)) = (self.session_api(), self.selected_key()) else { return; };
        let generation = self.check_dictation_owner(cx);
        let owner = self.dictation_owner(cx);
        self.close_recent();
        let (connection, tx, uploads) = (self.connection, self.tx.clone(), self.uploads_for(&key));
        self.runtime.spawn(async move {
            let result = uploads.fetch(&api, &key.name, &Source::Upload(filename.clone())).await
                .map(|bytes| Picked { name: filename.clone(), bytes })
                .map_err(|error| format!("{}: {}", filename, Self::fetch_failure(&error)));
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Files(key, owner, generation, vec![result]) }).await;
        });
        cx.notify();
    }

    /// Áudio da lista de recentes volta ao ditado lido do arquivo que o servidor já tem.
    fn dictate_recent(&mut self, filename: String, cx: &mut Context<Self>) {
        let Some(key) = self.selected_key() else { return; };
        self.close_recent();
        match self.dictate_upload(filename, cx) {
            Ok(()) => { self.action_feedback.remove(&key); }
            Err(problem) => { self.action_feedback.insert(key, (problem, true)); }
        }
        cx.notify();
    }

    /// Toca um áudio da lista de recentes, lido de onde estão os anexos da sessão (disco desta máquina ou backend).
    fn play_recent(&mut self, filename: String, cx: &mut Context<Self>) {
        let (Some(api), Some(key)) = (self.session_api(), self.selected_key()) else { return; };
        let (uploads, source) = (self.uploads_for(&key), Source::Upload(filename.clone()));
        self.toggle_audio(format!("recent:{filename}"), &filename, async move {
            uploads.fetch(&api, &key.name, &source).await.map_err(|error| Self::saved_audio_failure(&error))
        }, cx);
    }

    fn ensure_media(&mut self, source: &Source, reveal: bool) {
        let (Some(api), Some(key)) = (self.session_api(), self.selected_key()) else { return; };
        self.ensure_media_for(&api, &key, source, reveal);
    }

    /// O mesmo para os anexos de `key`, lidos por `api`: o Assistente guarda os dele fora de qualquer sessão.
    fn ensure_media_for(&mut self, api: &Api, key: &SessionKey, source: &Source, reveal: bool) {
        let slot = (key.clone(), source.clone());
        let width = media::thumb_width(media::THUMB_BOX_SIDE, self.display_scale);
        // Roda a cada quadro: a pasta da sessão só é olhada quando há o que buscar.
        let fresh = !self.media.contains(&slot);
        if fresh { self.media.start_at(slot, width); } else if !self.media.grow(&slot, width) { return; }
        let uploads = self.uploads_for(key);
        // Miniatura de outra máquina vem reduzida ao `w` pedido: numa tela mais densa ela é pedida de novo, maior. A
        // daqui é o arquivo inteiro, reduzido na decodificação a um tamanho fixo.
        if !fresh && matches!(uploads, disk::Uploads::Local { .. }) { return; }
        let reveal = reveal && fresh;
        media::trace(format_args!("thumb start {source:?}"));
        let (connection, tx, source, fetches) = (self.connection, self.tx.clone(), source.clone(), self.media_fetches.clone());
        let (api, key) = (api.clone(), key.clone());
        self.runtime.spawn(async move {
            // A vaga vale até decodificar: o que pesa é ler e decodificar, não só baixar.
            let _slot = fetches.acquire_owned().await.ok();
            let started = std::time::Instant::now();
            let result = match uploads.fetch_preview(&api, &key.name, &source, width).await {
                Ok(bytes) => {
                    media::trace(format_args!("thumb fetched {source:?} {} B in {:.1} ms", bytes.len(), started.elapsed().as_secs_f64() * 1000.));
                    Ok(tokio::task::spawn_blocking(move || media::thumbnail(&bytes).map(|thumb| { let frames = if reveal { media::reveal(&thumb) } else { Vec::new() }; (thumb, frames) }))
                        .await.ok().flatten())
                }
                Err(error) => Err(error),
            };
            media::trace(format_args!("thumb ready {source:?} in {:.1} ms", started.elapsed().as_secs_f64() * 1000.));
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Media(key, source, width, result) }).await;
        });
    }

    /// Miniatura que falhou: sai do cache e o próximo desenho busca de novo, pelo mesmo caminho da primeira vez.
    fn retry_media(&mut self, key: SessionKey, source: Source, cx: &mut Context<Self>) {
        if self.media.retry(&(key, source)) { cx.notify(); }
    }

    /// "Abrir no navegador" aparece no HTML citado de sessão com conexão aberta, desta máquina ou de outra: o servidor
    /// devolve o endereço dele com o bilhete da página, refeito sobre a rota até ele. Só o navegador da sessão (Linux e
    /// Windows) o abre, e só quando há caminho até a porta do dono: o Connect e a porta do convidado recusam o bilhete.
    fn page_openable(&self, key: Option<&SessionKey>, source: &Source, name: &str) -> bool {
        cfg!(any(target_os = "linux", target_os = "windows"))
            && matches!(source, Source::Cited(_))
            && matches!(composer::extension(name).as_str(), "html" | "htm")
            && key.and_then(|key| self.api_for(&key.server)).is_some_and(|api| api::route::may_reach_owner_port(&api.identity()))
    }

    /// O servidor guarda o HTML citado como página isolada da conversa (`file/page`, mesma autorização do `/file`) e
    /// devolve o endereço com o bilhete dela, que só abre essa página; o token do dono nunca entra na URL.
    // A sessão é a do cartão: na prévia de outra aba ela não é a selecionada.
    fn open_html_page(&mut self, key: SessionKey, source: Source, cx: &mut Context<Self>) {
        let Source::Cited(path) = &source else { return };
        // A rota pode ter mudado depois do desenho do botão.
        let Some(api) = self.api_for(&key.server).filter(|api| api::route::may_reach_owner_port(&api.identity())) else { return };
        let (connection, tx, path) = (self.connection, self.tx.clone(), path.clone());
        self.file_cards.insert((key.clone(), source.clone()), FileCard::Busy);
        self.runtime.spawn(async move {
            let result = api.request_page(&key.name, &path).await.map_err(|error| Self::fetch_failure(&error));
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::PageOpened(key, source, result) }).await;
        });
        cx.notify();
    }

    /// Conexão que lê os arquivos de `key`: a da conversa aberta, ou a de quem guarda a chave.
    fn files_api(&self, key: &SessionKey) -> Option<Api> {
        if self.selected_key().as_ref() == Some(key) { self.session_api() } else { self.attachment_api(key) }
    }

    // Abrir entrega ao programa do sistema o próprio arquivo, quando a sessão é desta máquina, ou uma cópia privada;
    // salvar pergunta o destino. Nunca há token em URL.
    fn keep_file(&mut self, source: Source, name: String, open: bool, cx: &mut Context<Self>) {
        let Some(key) = self.selected_key() else { return; };
        self.keep_file_for(key, source, name, open, cx);
    }

    /// O mesmo para a sessão `key`: o visor guarda a dele, que pode já não ser a aberta.
    pub(super) fn keep_file_for(&mut self, key: SessionKey, source: Source, name: String, open: bool, cx: &mut Context<Self>) {
        let Some(api) = self.files_api(&key) else { return; };
        let safe = composer::safe_name(&name);
        // Único ponto por onde os botões passam: não abre o que o sistema executaria.
        if open && !composer::openable(&safe) {
            self.action_feedback.insert(key, (tr("open_refused").replace("{name}", &safe), true));
            cx.notify();
            return;
        }
        let card = (key.clone(), source.clone());
        // Já baixado: Abrir é o arquivo salvo, sem baixar de novo. O destino real é resolvido fora da janela
        // (volume de rede parado travaria a tela) e é ele que passa pela regra de abrir, em `Payload::Saved`.
        if open && let Some(FileCard::Saved(saved)) = self.file_cards.get(&card) {
            let (saved, tx, connection) = (saved.clone(), self.tx.clone(), self.connection);
            self.runtime.spawn(async move {
                let read = saved.clone();
                let real = tokio::task::spawn_blocking(move || std::fs::canonicalize(&read).ok().filter(|real| real.is_file())
                    .map(|real| real.to_str().map_or_else(|| real.clone(), |text| PathBuf::from(disk::plain_path(text)))))
                    .await.ok().flatten();
                let result = real.map(|real| (real, false)).ok_or_else(|| (String::new(), true));
                let payload = Payload::Saved(key, source, SaveStart::Reopen(saved), true, result);
                let _ = tx.send(Envelope { connection, selection: None, payload }).await;
            });
            return;
        }
        let (connection, tx, runtime, uploads) = (self.connection, self.tx.clone(), self.runtime.clone(), self.uploads_for(&key));
        let fail_key = key.clone();
        let write = move |target: Option<PathBuf>, generation: u64| -> tokio::task::AbortHandle {
            runtime.spawn(async move {
                // A cópia privada criada aqui tem dono desde já: cancelado antes de `receive` a assumir (até com o
                // envio do resultado esperando vaga na fila), o arquivo sai junto.
                let mut copy = None;
                let result = async {
                    let target = match target {
                        Some(path) => path,
                        None => {
                            let (local, wanted) = (uploads.clone(), source.clone());
                            if let Ok(Some(real)) = tokio::task::spawn_blocking(move || local.local_path(&wanted)).await { return Ok((real, false)); }
                            let name = safe.clone();
                            match tokio::task::spawn_blocking(move || private_copy(&name)).await {
                                Ok(Ok(path)) => { copy = Some(PrivateCopy(Some(path.clone()))); path }
                                Ok(Err(error)) => return Err(Self::download_failure(&safe, api::download::DownloadError::Disk(error))),
                                Err(error) => return Err(Self::download_failure(&safe, api::download::DownloadError::Task(error))),
                            }
                        }
                    };
                    let (progress, progress_key, progress_source) = (tx.clone(), key.clone(), source.clone());
                    // Sem esperar vaga na fila: o aviso seguinte cobre o que se perder.
                    let report = move |done, total| { let _ = progress.try_send(Envelope { connection, selection: None,
                        payload: Payload::SaveProgress(progress_key.clone(), progress_source.clone(), generation, done, total) }); };
                    match uploads.download(&api, &key.name, &source, target, report).await {
                        Ok(Some(path)) => Ok((path, false)),
                        // Vazio não vira arquivo no disco: o card avisa e não há o que abrir.
                        Ok(None) => Ok((PathBuf::new(), true)),
                        Err(error) => Err(Self::download_failure(&safe, error)),
                    }
                }.await;
                let payload = Payload::Saved(key, source, SaveStart::Download(generation, copy), open, result);
                let _ = tx.send(Envelope { connection, selection: None, payload }).await;
            }).abort_handle()
        };
        if open { self.start_download(card, |generation| write(None, generation)); cx.notify(); return; }
        let prompt = cx.prompt_for_new_path(&downloads_folder(), Some(&composer::safe_name(&name)));
        cx.spawn(async move |this, cx| {
            match prompt.await {
                Ok(Ok(Some(path))) => {
                    let _ = this.update(cx, |this, cx| { this.start_download(card, |generation| write(Some(path), generation)); cx.notify(); });
                }
                Ok(Ok(None)) => {}
                // O diálogo do sistema falhou: dizer, não parecer que Salvar não fez nada.
                _ => { let _ = this.update(cx, |this, cx| {
                    this.action_feedback.insert(fail_key, (tr("save_failed"), true));
                    cx.notify();
                }); }
            }
        }).detach();
    }

    /// O texto do cartão e se o arquivo não existe (404, que o cartão já diz sem frase). A causa vai ao log; a do disco
    /// também ao cartão. Cancelar não passa aqui: a tarefa abortada não chega a devolver resultado.
    fn download_failure(shown: &str, error: api::download::DownloadError) -> (String, bool) {
        match error {
            api::download::DownloadError::Fetch(error) => {
                let missing = error.status == Some(404);
                if !missing { crate::log_line(&format!("arquivo: baixar {shown} falhou: {error:?}")); }
                (format!("{shown}: {}", Self::fetch_failure(&error)), missing)
            }
            api::download::DownloadError::Disk(error) => {
                crate::log_line(&format!("arquivo: gravar {shown} falhou: {error}"));
                (format!("{shown}: {error}"), false)
            }
            api::download::DownloadError::Task(error) => {
                crate::log_line(&format!("arquivo: a tarefa que gravava {shown} não terminou: {error}"));
                (format!("{shown}: {}", tr("save_failed")), false)
            }
        }
    }

    /// O cartão passa a baixar numa geração nova, que `spawn` leva nas mensagens; um pedido anterior do mesmo cartão é
    /// cancelado, para só um gravar. O cartão de antes (já baixado, por exemplo) fica guardado para o Cancelar.
    fn start_download(&mut self, card: (SessionKey, Source), spawn: impl FnOnce(u64) -> tokio::task::AbortHandle) {
        let generation = self.downloads.next_generation();
        let shown = self.file_cards.insert(card.clone(), FileCard::STARTED);
        let replaced = self.downloads.cancel(&card);
        let before = FileCard::before_download(shown, replaced.as_ref().and_then(|(_, before)| before.clone()));
        if let Some((old, _)) = replaced { old.abort(); }
        self.downloads.insert(card, generation, (spawn(generation), before));
    }

    /// Cancelar do cartão: a tarefa para, o `.part` sai com ela e o cartão volta ao que era antes do download (já
    /// baixado continua baixado; sem nada antes, volta a oferecer Abrir e Baixar).
    fn cancel_download(&mut self, card: (SessionKey, Source), cx: &mut Context<Self>) {
        let before = self.downloads.cancel(&card).and_then(|(task, before)| { task.abort(); before });
        if matches!(self.file_cards.get(&card), Some(FileCard::Downloading { .. })) {
            match before {
                Some(state) => { self.file_cards.insert(card, state); }
                None => { self.file_cards.remove(&card); }
            }
        }
        cx.notify();
    }

    fn can_interrupt(&self) -> bool {
        let (provider, headless) = self.provider();
        // O orquestrador não tem turno para parar: o Esc e o botão de parar não se oferecem.
        // Pergunta aberta tem turno esperando: interromper a cancela, como o Esc na TUI.
        provider != "orq" && self.chat_online
            && (self.chat.state.state == "working" || headless && self.chat.state.state == "awaiting_input" || self.chat.ask.is_some())
    }

    fn request_stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.connection_dialog || !self.can_interrupt() { return; }
        if appearance::get().skip_chat_confirmations { self.interrupt(window, cx); return; }
        self.confirm = Some(Confirm::Stop);
        self.confirm_no_ask = false;
        cx.notify();
    }

    // Com mensagem aceita que a conversa ainda não mostrou, o backend limpa a entrada do terminal; ela volta ao campo
    // na resposta, só com o Esc confirmado.
    fn interrupt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm = None;
        if self.connection_dialog || !self.can_interrupt() { cx.notify(); return; }
        let (Some(api), Some(session)) = (self.session_api(), self.selected.as_ref()) else { return; };
        let Some(key) = self.selected_key() else { return; };
        if self.stopping.contains(&key) { return; }
        let clear = self.delivery.has_unconfirmed(&key);
        self.stopping.insert(key.clone());
        self.error = None;
        self.stop_feedback.remove(&key);
        let name = session.name.clone();
        let (connection, selection) = (self.connection, self.selection);
        let tx = self.tx.clone();
        self.runtime.spawn(async move {
            let result = api.interrupt(&name, clear).await;
            let _ = tx.send(Envelope { connection, selection: Some(selection), payload: Payload::Interrupted(key, clear, result) }).await;
        });
        cx.notify();
    }

    // Preencher o campo com um comando; texto que não é comando pede confirmação antes de ser trocado.
    fn fill_command(&mut self, name: &str, protect: bool, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.composer.read(cx).value().to_string();
        if protect && !current.trim().is_empty() && !composer::only_command(&current) {
            self.confirm = Some(Confirm::Replace(name.to_owned()));
            cx.notify();
            return;
        }
        self.confirm = None;
        self.composer.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.insert(format!("/{name} "), window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    // Mesmo roteamento do web: argumento, destrutivo ou Codex preenchem; o resto envia na hora.
    fn pick_command(&mut self, command: CommandInfo, from_panel: bool, window: &mut Window, cx: &mut Context<Self>) {
        let provider = self.provider().0.to_owned();
        self.command_panel = false;
        // Da lista em linha, só o `/nome` que é a mensagem toda roteia; no meio do texto a escolha só completa o nome.
        if !from_panel {
            let whole = self.composer_cursor(cx).and_then(|(text, cursor)| composer::slash_token(&text, cursor).map(|t| t.whole));
            if whole == Some(false) { self.complete_slash(&command.name, window, cx); return; }
        }
        // Sem sessão ainda não há para onde enviar: a escolha vira o texto do campo, e o Enviar cria a conversa com ele.
        if self.selected.is_none() { self.fill_command(&command.name, from_panel, window, cx); return; }
        if let Some(warning) = composer::blocked_command(&provider, &command, self.btw_ready()) {
            if let Some(key) = self.selected_key() {
                self.action_feedback.insert(key, (tr(warning).replace("{cmd}", &format!("/{}", command.name)), true));
            }
            cx.notify();
            return;
        }
        if provider == "codex" || command.argument_hint.as_deref().is_some_and(|h| !h.is_empty()) || command.destructive {
            self.fill_command(&command.name, from_panel, window, cx);
            return;
        }
        let Some(key) = self.selected_key() else { return; };
        if !self.can_send() || self.delivery.pending(&key) || self.uploading.contains_key(&key) { return; }
        let draft = if from_panel { String::new() } else { self.composer.read(cx).value().to_string() };
        let known = self.known_event_ids();
        let text = format!("/{}", command.name);
        if self.deliver(key.clone(), text.clone(), draft, false, known, None, cx) {
            self.delivery.mark_history(&key, text);
            self.reset_input_history_nav(&key.server, &key.name);
        }
    }

    fn visible_suggestions(&self, cx: &App) -> Vec<CommandInfo> {
        let Some((text, cursor)) = self.composer_cursor(cx) else { return Vec::new(); };
        if self.suggest_dismissed.as_deref() == Some(text.as_str()) { return Vec::new(); }
        let Some(token) = composer::slash_token(&text, cursor) else { return Vec::new(); };
        composer::suggestions(self.command_list(cx), token.query).into_iter().cloned().collect()
    }

    /// Texto do campo e posição do cursor; com trecho selecionado não há cursor.
    fn composer_cursor(&self, cx: &App) -> Option<(String, usize)> {
        let input = self.composer.read(cx);
        let selected = input.selected_range();
        selected.is_empty().then(|| (input.value().to_string(), selected.end))
    }

    /// Troca o `/nome` sob o cursor pelo comando escolhido: o resto da mensagem fica, e nada é enviado.
    fn complete_slash(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((text, cursor)) = self.composer_cursor(cx) else { return; };
        let Some(token) = composer::slash_token(&text, cursor) else { return; };
        let (range, insert) = composer::slash_replacement(&text, &token, name);
        self.replace_composer(range, insert, window, cx);
        cx.notify();
    }

    /// Troca um trecho do campo e devolve o foco a ele.
    pub(super) fn replace_composer(&mut self, range: std::ops::Range<usize>, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |input, cx| {
            input.set_selected_range(range, cx);
            input.replace(text, window, cx);
            input.focus(window, cx);
        });
    }

    fn tool_answered(&self, id: &str) -> bool {
        self.selected_key().is_some_and(|key| self.answered_tools.contains(&(key, id.to_owned())))
    }

    /// O agente da sessão aberta e se o chat dela conversa sem terminal (`SessionInfo::direct_chat`).
    fn provider(&self) -> (&str, bool) {
        self.selected.as_ref().map(|s| (s.provider.as_str(), s.direct_chat())).unwrap_or(("", false))
    }

    // Linha ao vivo do stream da sessão; enquanto ela não chega, a da lista (cache do backend).
    fn status(&self) -> Option<crate::status::StatusFields> {
        let session = self.selected.as_ref()?;
        let raw = self.chat.state.status_line.as_deref().or(session.status_line.as_deref());
        crate::status::parse(raw, Some(session))
    }

    /// As bolhas da fila que esperam: no Kimi, a fila da TUI que o chip promove inteira.
    fn queued_count(&self) -> usize {
        let (provider, headless) = self.provider();
        self.chat.waiting(provider, headless)
    }

    /// O que ainda vai entrar na conversa: o painel, ou as bolhas da fila quando são mais (mensagem reservada que
    /// o Claude ainda não consumiu fica fora do painel). Segura o "implementar plano" e marca a linha.
    fn pending_count(&self) -> usize { self.chat.queue_len().max(self.queued_count()) }

    /// O chip "N na fila · mandar agora" ficou só para o Kimi: nos outros, o painel orienta por mensagem.
    fn steer_offered(&self) -> bool {
        self.chat.state.state == "working" && self.provider().0 == "kimi" && self.queued_count() > 0
    }

    // Implementar pelo menu da TUI: só Codex com terminal, e só o plano da última resposta.
    fn codex_plan(&self) -> Option<(String, String)> {
        if self.provider() != ("codex", false) { return None; }
        for event in self.chat.events.iter().rev() {
            if event.reached_agent() { return None; }
            if event.kind == "assistant_msg" {
                if let Some(plan) = event.text.as_deref().and_then(interaction::proposed_plan) { return Some((event.id.clone(), plan)); }
            }
        }
        None
    }

    fn current_snapshot(&self, action: &Action) -> Option<String> {
        match action {
            Action::Answer | Action::Skip => self.chat.ask.as_ref().map(|ask| ask.fingerprint.clone()),
            Action::Select(_) | Action::SelectText(..) | Action::Submit => Some(select_snapshot(&self.chat.state)),
            Action::Implement => self.codex_plan().map(|(_, plan)| plan),
            Action::Discard(id) => self.chat.events.iter().any(|e| e.id == format!("queued-{id}")
                && (e.desistiu == Some(true) || discardable(e, self.chat.state.problema.as_deref()))).then(|| id.clone()),
            Action::Cancel | Action::Steer => Some(String::new()),
            // O "Enviar agora" da bolha "Em espera" orienta uma entrada que nunca está no painel.
            Action::QueueSteer(id) if self.chat.events.iter().any(|e| e.id == format!("queued-{id}") && crate::queue_panel::conversation_waiting(e)) =>
                Some(id.clone()),
            // O instantâneo é o id: a entrada ainda tem de estar no painel.
            Action::QueueCancel(id) | Action::QueueEdit(id, _) | Action::QueueSteer(id) | Action::QueueReorder(id, _) =>
                self.chat.queue_panel().entries.iter().any(|e| &e.id == id).then(|| id.clone()),
        }
    }

    fn answer_body(&self, cx: &Context<Self>) -> Option<Value> {
        let ask = self.chat.ask.as_ref()?;
        if self.ask_form.fingerprint != ask.fingerprint { return None; }
        let mut body = interaction::answer_body(ask, &self.ask_picks(&questions::FormRef::Selected, cx))?;
        // A identidade da pergunta já comprova a relação com o trabalho: o Jev não precisa inferi-la. No Codex o
        // `turn/steer` não corta o turno, então "Na conversa" também orienta.
        let steers = match appearance::get().delivery_mode() {
            appearance::DeliveryMode::Direct | appearance::DeliveryMode::Conversation => true,
            appearance::DeliveryMode::Jev => self.queue_jev_ready(),
            appearance::DeliveryMode::Queue => false,
        };
        if ask.payload.is_async && ask.payload.provider.as_deref() == Some("codex") && steers {
            body["steer"] = json!(true);
        }
        Some(body)
    }

    /// Escolhas do formulário com o texto digitado no lugar de quem está digitando.
    fn ask_picks(&self, form: &questions::FormRef, cx: &Context<Self>) -> Vec<Pick> {
        let state = self.form(form);
        state.picks.iter().enumerate().map(|(i, pick)| {
            if state.typing.get(i) == Some(&true) {
                Pick::Text(state.inputs.get(i).map(|input| input.value(cx).to_string()).unwrap_or_default())
            } else { pick.clone() }
        }).collect()
    }

    // O instantâneo é o pedido que a pessoa viu ao clicar; se o atual difere, nada sai.
    fn act(&mut self, action: Action, snapshot: String, cx: &mut Context<Self>) {
        if self.connection_dialog || !self.chat_online || !self.history_installed { return; }
        let (Some(api), Some(session), Some(key)) = (self.session_api(), self.selected.clone(), self.selected_key()) else { return; };
        if self.current_snapshot(&action).as_deref() != Some(snapshot.as_str()) {
            let note = if action.queue_entry().is_some() { tr_shared("queue_entry_gone", &[]) } else { tr("request_changed") };
            self.action_feedback.insert(key, (note, true));
            cx.notify();
            return;
        }
        let body = match &action {
            Action::Answer => match self.answer_body(cx) { Some(body) => Some(body), None => return },
            Action::Skip => match self.chat.ask.as_ref().and_then(interaction::skip_body) { Some(body) => Some(body), None => return },
            Action::Select(option) => match select_body(&snapshot, Some(*option)) { Some(body) => Some(body), None => return },
            Action::SelectText(option, text) => match select_text_body(&snapshot, *option, text) { Some(body) => Some(body), None => return },
            Action::Submit => match select_body(&snapshot, None) { Some(body) => Some(body), None => return },
            _ => action.queue_body(),
        };
        let tool = (action == Action::Answer).then(|| self.chat.ask.as_ref().and_then(|ask| ask.tool_use_id.clone())).flatten();
        if !self.flight.begin(key.clone(), action.clone(), snapshot.clone()) { return; }
        if let Some(tool) = tool { self.answering.insert(key.clone(), tool); }
        self.action_feedback.remove(&key);
        let (connection, selection, tx) = (self.connection, self.selection, self.tx.clone());
        self.runtime.spawn(async move {
            let result = match &action {
                Action::Cancel => api.interrupt(&session.name, false).await.map(|_| Value::Null),
                _ => api.request(&session.name, action.method(), &action.path(), action.query(), body, action.seconds()).await,
            };
            let _ = tx.send(Envelope { connection, selection: Some(selection), payload: Payload::Acted(key, action, snapshot, result) }).await;
        });
        cx.notify();
    }

    fn receive_acted(&mut self, key: SessionKey, action: Action, snapshot: String, result: Result<Value, Failure>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snapshot) = self.flight.finish(&key, &action, &snapshot) else { return; };
        let answering = if action == Action::Answer { self.answering.remove(&key) } else { None };
        let current = self.selected_key().as_ref() == Some(&key);
        let note = match result {
            Err(error) => {
                if current && self.chat_auth_lost(&error) { self.open_connection(window, cx); }
                // Recusa do painel da fila: a frase do app pelo código (o `detail` é a do servidor, só em português).
                let queue_refusal = action.queue_entry().and(error.code.as_deref()).filter(|code| code.starts_with("queue_"))
                    .and_then(|code| crate::i18n::tr_web(code, &HashMap::new()));
                // 5xx pode ter agido lá: mostra o motivo do servidor e a incerteza juntos.
                let text = match (queue_refusal, error.uncertain, error.status) {
                    (Some(text), ..) => text,
                    (None, true, Some(_)) => format!("{} {}", tr(&error.detail), tr("action_uncertain")),
                    (None, true, None) => tr("action_uncertain"),
                    _ => Self::failure(&error),
                };
                (text, true)
            }
            Ok(value) => match &action {
                Action::Answer => {
                    // O `tool_result` chega depois; sem a marca a pergunta do transcript reabriria nesse meio-tempo.
                    if let Some(tool) = answering { self.answered_tools.insert((key.clone(), tool)); }
                    if let Some(ask) = self.chat.ask.as_ref().filter(|ask| current && ask.fingerprint == snapshot) { self.ask_drafts.remove(&draft_key(ask)); }
                    if current { self.ask_form.finish_answer(&mut self.chat.ask, &snapshot); }
                    // Com identidade a pergunta fica até o servidor publicar a saída, e o encaixe sai junto com ela. Trocada
                    // por outra antes desta resposta, o encaixe já é da nova e fica.
                    if self.question_dock.get(&key).is_some_and(|dock| dock.fingerprint == snapshot)
                        && (!current || self.chat.ask.as_ref().is_none_or(|ask| ask.fingerprint != snapshot)) { self.undock_question(&key, cx); }
                    (tr(if value.get("fallback").and_then(Value::as_bool) == Some(true) { "ask_fallback" } else { "ask_sent" }), false)
                }
                Action::Skip => {
                    if current && let Some(ask) = self.chat.ask.as_ref().filter(|ask| ask.fingerprint == snapshot) {
                        self.ask_drafts.remove(&draft_key(ask));
                        self.chat.ask = None;
                        self.ask_form = AskForm::default();
                        self.question_changed(cx);
                    }
                    (tr("ask_skipped"), false)
                }
                Action::Select(_) | Action::SelectText(..) | Action::Submit => (tr("option_sent"), false),
                Action::Cancel => (tr("stop_requested"), false),
                Action::Implement => (tr("plan_implement_sent"), false),
                Action::Discard(id) => {
                    if current { self.chat.retire(&format!("queued-{id}")); }
                    (tr("queue_discarded"), false)
                }
                Action::Steer => {
                    let steered: Steered = serde_json::from_value(value).unwrap_or_default();
                    if current { self.chat.steered(steered.promoted, &steered.queued_ids); }
                    if steered.promoted { (tr("queue_promoted"), false) }
                    else if steered.confirmed > 0 { (tr("queue_confirmed").replace("{n}", &steered.confirmed.to_string()), false) }
                    else { (tr("queue_not_promoted"), true) }
                }
                Action::QueueEdit(id, _) => {
                    if current { self.queue_edit_done(id, window, cx); }
                    return;
                }
                // Sem turno em curso a mensagem foi entregue como envio comum: a conversa já mostra.
                Action::QueueSteer(_) if value["steered"] == true => (tr("queue_panel_steered"), false),
                // Entregue, mas o Claude não a puxou para o turno: ela espera a próxima pausa dele, e isso aparece.
                Action::QueueSteer(_) if value["code"] == "queue_steer_hint_missing" => (tr("queue_steer_hint_missing"), true),
                // Apagada não vira bolha ao sair do painel; a lista nova chega pelo evento `queue`.
                Action::QueueCancel(id) => {
                    if current { self.chat.retire(&format!("queued-{id}")); }
                    return;
                }
                Action::QueueSteer(_) | Action::QueueReorder(..) => return,
            },
        };
        // Uma recusa atrasada do plano anterior não pertence à faixa geral da conversa.
        let plan_choice = matches!(action, Action::SelectText(..))
            || (current && matches!(action, Action::Select(_)) && self.plan_review_available());
        if note.1 && plan_choice {
            if current && snapshot == select_snapshot(&self.chat.state) {
                self.plan_review.selection_error = Some(note.0);
            }
            return;
        }
        self.action_feedback.insert(key, note);
    }

    fn sync_rows(&mut self, cx: &mut Context<Self>) {
        if self.in_tab_preview {self.sync_tab_preview_rows(cx);return;}
        self.chat.settle_pending_pages();
        // Pendente que saiu sem o cartão do transcript (turno acabou, script interrompido): a vista não tem mais linha.
        // A que o cartão do transcript já desenhou aponta para a linha dele e fica.
        let orphans: HashSet<String> = std::mem::take(&mut self.chat.orphan_pages).into_iter().map(|id| format!("{PENDING_PAGE}{id}")).collect();
        if !orphans.is_empty() { self.pages.retain_rows(|row| !orphans.contains(row), cx); }
        let a = appearance::get();
        let stable = self.chat.take_unsynced();
        self.conversation.require_agent_states(self.provider().0 == "codex");
        self.conversation.set_agent_states(self.codex_agent_states());
        let known_children = if self.should_filter_child_chatter() {
            self.coord_known_children()
        } else {
            HashSet::new()
        };
        self.conversation.set_known_children(known_children);
        self.conversation.set_turn_running(self.chat.state.state == "working");
        let had_activity = self.has_activity();
        let delta = self.conversation.update(
            &self.chat.events,
            stable,
            conversation::View::for_look(a.tool_look, a.task_list)
                .with_child_filter(self.should_filter_child_chatter())
                .with_internal_replies(self.shows_internal_replies()),
        );
        reconcile_group_keys(&self.conversation.items, &self.chat.events, &mut self.expanded, &mut self.capsule_filters, &mut self.group_anchors);
        if delta.activity_changed {
            self.sync_activity(cx);
            self.redraw(panes::Area::Side, cx);
        } else if had_activity != self.has_activity() {
            self.redraw(panes::Area::Side, cx);
        }
        if self.chat.turn_done_pending_latch {
            self.chat.turn_done_suppressed = self.footer_bar_shown();
            self.chat.turn_done_pending_latch = false;
        }
        self.orq_days = if self.selected.as_ref().is_some_and(SessionInfo::orq) { orq_timeline::day_starts(self.chat.events.iter().filter(|event| event.orq.is_some())) } else { HashSet::new() };
        api::open_trace(|| format!("sync_rows built {} items, {} rows unchanged", self.conversation.items.len(), delta.from));
        self.sync_row_ids(Some(delta), cx);
        api::open_trace(|| format!("sync_rows prepared {} rows", self.row_ids.len()));
        self.check_cites(delta.stable_events, cx);
        if self.sync_transcript_question() { self.question_changed(cx); }
        self.sync_open_subagents(cx);
    }

    /// Devolve se a pergunta mudou.
    fn sync_transcript_question(&mut self) -> bool {
        // Os eventos na tela são da conversa que está sendo substituída: a pergunta deles já não vale.
        if self.replace_on_history { return false; }
        let provider = self.provider().0.to_owned();
        if matches!(provider.as_str(), "pi" | "omp" | "kimi") {
            let derived = interaction::ask_from_events(&self.chat.events, &provider)
                .filter(|ask| !ask.tool_use_id.as_deref().is_some_and(|id| self.tool_answered(id)));
            if self.chat.update_ask(derived) { self.ask_form = AskForm::default(); return true; }
        }
        false
    }

    /// Último item da conversa é a lista de tarefas em aberto: ela é movida para a barra única do rodapé,
    /// de modo que prévias, pensamentos e ferramentas ao vivo sigam acima dela sem poluir o fim da conversa.
    fn trailing_active_tasks(&self) -> Option<(&str, &[conversation::Task])> {
        // Com o turno parado a lista assenta na conversa: a barra de baixo não guarda cápsula de trabalho que acabou.
        if !footer_bar::tasks_ride_the_bar(self.tasks_in_footer, &self.chat.state.state) { return None; }
        match self.conversation.items.last() {
            Some(Item::Tasks { id, tasks }) if conversation::has_open_tasks(tasks) => Some((id.as_str(), tasks.as_slice())),
            _ => None,
        }
    }

    /// Prefixo de `conversation.items` que corresponde 1-a-1 às linhas antes da cauda (exclui o `Item::Tasks` aberto movido).
    fn prefix_items(&self) -> &[Item] {
        let len = self.conversation.items.len() - usize::from(self.trailing_active_tasks().is_some());
        &self.conversation.items[..len]
    }

    /// Só as linhas do fim (pensamento, ferramenta e prévia ao vivo, trabalhando) mudaram:
    /// os eventos são os mesmos, e os itens, o texto preparado e as assinaturas da última reconstrução continuam valendo.
    fn sync_tail_rows(&mut self, cx: &mut Context<Self>) {
        let prefix_items = self.prefix_items().len();
        // Lista zerada (troca de sessão, reset), eventos pendentes de projeção (ex.: lote SSE) ou prefixo deslocado
        // (ex.: `Item::Tasks` entrando ou saindo da barra de rodapé): só `sync_rows` mantém projeção e caches alinhados.
        let full = row_patch::tail_needs_full_sync(
            prefix_items,
            self.row_ids.len(),
            self.row_signatures.len(),
            self.row_assets.len(),
            self.chat.peek_unsynced(),
            self.chat.events.len(),
            self.conversation.cursor(),
        );
        if full { self.sync_rows(cx) } else { self.sync_row_ids(None, cx) }
    }

    /// Reconstrói somente o sufixo invalidado; as linhas anteriores conservam vetores e caches.
    fn sync_row_ids(&mut self, rebuilt: Option<conversation::incremental::Delta>, cx: &mut Context<Self>) {
        let items = self.prefix_items().len();
        let cap_live = self.live_group_at();
        let waiting = self.steps_group_in_turn().filter(|at| cap_live != Some(*at));
        let has_live_thinking = !self.chat.live_thinking.trim().is_empty();
        let absorbs_live = cap_live.is_some() && has_live_thinking;
        // Depois dele só cabe a lista de tarefas.
        let had_cap_live = (items.saturating_sub(2)..items).find(|&i| self.row_signatures.get(i).is_some_and(|s| s.contains("|cap-live")));
        let base_from = row_patch::suffix_from(
            rebuilt.map(|delta| delta.from),
            items,
            self.row_ids.len(),
            self.row_signatures.len(),
            self.row_assets.len(),
        );
        let turned = self.turn_end_moved(items);
        let from = [cap_live, had_cap_live, waiting, turned].into_iter().flatten().fold(base_from, usize::min);
        let stable = rebuilt.map_or(self.chat.events.len(), |delta| delta.stable_events);
        let opening = self.opening_row_shown();
        self.idle_tick(cx);
        let local_send = self.local_send_shown();
        let queue = self.chat.queue_panel();
        let events = &self.chat.events;
        let prefix = &self.conversation.items[..items];
        let (mut ids, mut signatures): (Vec<String>, Vec<String>) = prefix[from..].iter().enumerate().map(|(n, item)| {
            let id = item.id(events);
            let day = matches!(item, Item::Event(_)) && self.orq_days.contains(&id);
            let signature = if day { format!("day{}", signature(item, events)) } else { signature(item, events) };
            let signature = if after_card(prefix, events, from + n, |event| self.event_collapsed(event)) { format!("card{signature}") } else { signature };
            let signature = if cap_live == Some(from + n) {
                if absorbs_live { format!("{signature}|cap-live:{}", self.chat.live_thinking.len()) }
                else { format!("{signature}|cap-live") }
            } else if waiting == Some(from + n) { format!("{signature}|cap-live:waiting") } else { signature };
            // O subagente que termina muda a altura do bloco sem mudar as chamadas dele.
            let signature = match self.branches_open(item) { 0 => signature, open => format!("{signature}|branches:{open}") };
            let signature = match self.turn_end_size(from + n) { Some(files) => format!("{signature}{}:{files}", steps_look::TURN_END), None => signature };
            // Entrar ou sair do painel muda a altura da linha sem mudar o evento. A enviada com a sessão parada e a que é
            // destino de uma viagem ficam na conversa mesmo listadas na fila.
            let signature = match self.queue_hidden(&id, &queue) {
                Some(send_flight::Hidden::Listed) => format!("queued{signature}"),
                // Enviada com a sessão trabalhando e ainda fora da lista do servidor: a linha local do painel a mostra.
                Some(send_flight::Hidden::Local) => {
                    if !self.row_ids[from..].iter().zip(&self.row_signatures[from..]).any(|(old, was)| *old == id && was.starts_with("queued-local")) {
                        send_flight::trace(|| format!("queued row kept hidden: destination is the queue ({})", id.chars().take(22).collect::<String>()));
                    }
                    format!("queued-local{signature}")
                }
                None => signature,
            };
            (id, signature)
        }).unzip();
        // Publicada dentro de um script que ainda roda: fica depois da última mensagem até o resultado chegar ao transcript.
        // Só num turno: com a sessão parada o transcript manda.
        if self.chat.in_turn() { for (page, _) in &self.chat.pending_pages { ids.push(format!("{PENDING_PAGE}{}", page.id)); signatures.push(String::new()); } }
        // O respiro depois do bloco também vale para a mensagem ao vivo: a gravada toma o lugar dela sem pular.
        let ends_in_work = prefix.iter().rev().find(|item| !collapsed(item, events, |event| self.event_collapsed(event)))
            .is_some_and(|item| work_item(item, events));
        let room = |ids: &[String]| {
            let below_work = if ids.last().is_some_and(|id| id == LIVE_THINKING) { !theme::before_themes() }
                else { ends_in_work && ids.len() == items - from };
            if below_work { "card".to_owned() } else { String::new() }
        };
        // Prints de um turno sem mensagem do agente: o cartão fica no fim, depois das mensagens.
        let visual_moved = if self.in_tab_preview { Vec::new() } else { self.visual.place(events, prefix, self.chat.version()) };
        if !self.in_tab_preview && let Some(tail) = self.visual.tail() { ids.push(visual::VISUAL_TAIL.into()); signatures.push(tail); }
        // A bolha local de quem acabou de enviar fica onde a linha do servidor vai entrar: logo depois das mensagens.
        if local_send { signatures.push(room(&ids)); ids.push(send_flight::LOCAL_SEND.into()); }
        let keep_live_thinking = self.chat.state.state == "working"
            || self.row_ids.iter().any(|id| id == LIVE_THINKING);
        if has_live_thinking && !absorbs_live && keep_live_thinking {
            ids.push(LIVE_THINKING.into());
            signatures.push(format!("cap:{}", self.chat.live_thinking.len()));
        }
        if !self.visible_preview.text.is_empty() && !self.preview_hidden_by_coord() { signatures.push(room(&ids)); ids.push(PREVIEW.into()); }
        if opening { ids.push(landing::OPENING.into()); signatures.push(String::new()); }
        // A linha entrar ou sair do trecho muda a altura dele.
        let work_at = (0..ids.len()).rev().find(|&i| !self.is_tasks_row(from + i)).filter(|&i| self.hosts_work_line(from + i, &ids[i]));
        let work_host = work_at.map(|i| ids[i].clone());
        if let Some(i) = work_at { signatures[i].push_str("|work-line"); }
        else if self.working_row_shown() { ids.push(WORKING.into()); signatures.push(String::new()); }
        let patch = row_patch::RowPatch::between(from, &self.row_ids[from..], &self.row_signatures[from..],
            &ids, &signatures, if rebuilt.is_some() { items - from } else { 0 });
        let prefix = patch.remove.start;
        let added = patch.insert.len();
        let spliced = !patch.remove.is_empty() || added > 0;
        // Linha ao vivo que sai (prévia, ferramenta ou pensamento em andamento) dá lugar à gravada: ainda é chegada.
        // A linha da mensagem que esperava no painel "Na fila" não tinha altura: sair dela não é troca à vista.
        let replaced: Vec<&str> = patch.remove.clone().filter(|&i| !self.row_signatures[i].starts_with("queued"))
            .map(|i| self.row_ids[i].as_str()).collect();
        let entering = row_patch::arriving(prefix, &replaced, added, &[PREVIEW, LIVE_THINKING]);
        let taken = replaced.len();
        // A resposta que toma o lugar da prévia continua o mesmo texto: herda a visão já montada e não entra de novo.
        let heir = self.row_ids[patch.remove.clone()].iter().any(|id| id == PREVIEW).then(|| {
            patch.insert.clone().rev().find(|&i| kind_of(&self.conversation.items, from + i, events) == Some("assistant_msg")).map(|i| ids[i].clone())
        }).flatten().filter(|id| !self.rich.contains_key(id));
        // O pensamento gravado toma o lugar do ao vivo: aparece direto, sem entrar de novo. No bloco do turno ele chega
        // dentro de um grupo.
        let thought = self.row_ids[patch.remove.clone()].iter().any(|id| id == LIVE_THINKING).then(|| {
            patch.insert.clone().find(|&i| match self.conversation.items.get(from + i) {
                Some(Item::Group { tools, .. }) => tools.iter().any(|t| self.chat.events[t.call].kind == "thinking"),
                _ => false,
            }).map(|i| ids[i].clone())
        }).flatten();
        let mut old_parts = HashSet::new();
        if rebuilt.is_some() {
            for assets in self.row_assets.drain(from..) {
                for key in assets.prepared { self.prepared.remove(&key); }
                for id in assets.parts { self.tree_parts.remove(&id); old_parts.insert(id); }
            }
            for item in &self.conversation.items[from..items] {
                if let Item::Event(i) = item {
                    self.prepared.insert(events[*i].id.clone(), prepare_message(&events[*i], &self.cites.dead));
                }
                self.row_assets.push(row_patch::RowAssets::of(item, events));
            }
            if rebuilt.is_some_and(|delta| delta.full) { self.last_message = None; }
            if let Some(i) = (stable..events.len()).rfind(|&i| !self.conversation.is_hidden(i)
                && (events[i].kind == "assistant_msg" || events[i].reached_agent())) {
                self.last_message = Some(i);
            }
        }
        let rewritten: Vec<(usize, String)> = ids.iter().enumerate().filter_map(|(i, id)| {
            let cached = self.rich.get(id)?;
            if id == PREVIEW {
                let body = self.preview_cache.source(&self.visible_preview);
                return (cached.source != body).then_some((from + i, body));
            }
            let Prepared::Message { markdown, .. } = self.prepared.get(id)? else { return None };
            (cached.source != *markdown).then(|| (from + i, markdown.clone()))
        }).collect();
        if rebuilt.is_some() {
            self.prepare_tools_from(from);
            self.sync_tables(appearance::get().table_chart, from);
        }
        // Só linha que muda de altura puxa a mola: um quadro sem mudança não pode desgrudar a lista do fim.
        if spliced || !patch.resized.is_empty() || !rewritten.is_empty() { self.follow_content_changed(cx); }
        if spliced { self.splice_rows(patch.remove.clone(), &ids[patch.insert.clone()]); }
        // Só o bloco novo entra animado: um acréscimo pequeno no meio ou no fim de uma conversa já aberta. A resposta que
        // herda a prévia, o envio virando a mensagem real, histórico carregando ou páginas antigas chegando em cima
        // aparecem direto.
        // Só herda quem continua o que já estava na tela: prévia curta diante da resposta inteira é chegada, e entra animada.
        let heir = heir.filter(|id| matches!((self.rich.get(PREVIEW), self.prepared.get(id)),
            (Some(rich), Some(Prepared::Message { markdown, .. })) if row_patch::continues(&rich.source, markdown)));
        if entering {
            let now = Instant::now();
            for (n, id) in ids[patch.insert.clone()].iter().enumerate() {
                if id == WORKING || Some(id) == work_host.as_ref() || Some(id) == heir.as_ref() || Some(id) == thought.as_ref() { continue; }
                self.arrived.insert(id.clone(), now);
                // A que toma o lugar de uma linha que saiu já tem o espaço; as demais abrem a altura junto com o fade.
                if n >= taken { self.row_opens(id, cx); }
            }
        }
        if let Some(id) = heir {
            if let Some(mut rich) = self.rich.remove(PREVIEW) {
                rich._observer = self.observe_text(&rich.view, id.clone(), cx);
                rich.row = id.clone();
                self.rich.insert(id, rich);
            }
        }
        // Bolha do usuário que passa a aparecer: linha nova, ou a que esperava escondida no painel "Na fila".
        let shown: Vec<(String, String, bool)> = {
            let events = &self.chat.events;
            (0..ids.len()).filter(|&i| !signatures[i].starts_with("queued") && kind_of(&self.conversation.items, from + i, events) == Some("user_msg"))
                .filter_map(|i| {
                    // Só a que o painel do servidor listou e deixou de listar saiu do painel; a que a linha local segurava não.
                    let unhidden = self.row_ids[from..].iter().position(|old| *old == ids[i]).map(|old| &self.row_signatures[from + old])
                        .is_some_and(|was| was.starts_with("queued") && !was.starts_with("queued-local"));
                    let Some(Item::Event(e)) = self.conversation.items.get(from + i) else { return None };
                    (unhidden || patch.insert.contains(&i)).then(|| (ids[i].clone(), events[*e].text.clone().unwrap_or_default(), unhidden))
                }).collect()
        };
        // O destino da viagem trocou de id (o envio virou a mensagem gravada): ela segue para a mesma bolha.
        let lost = self.send_bubble_target().is_some_and(|row| self.row_ids[from..].iter().any(|id| id == row) && !ids.iter().any(|id| id == row));
        // Só registro: o que esta troca de linhas fez com a linha da fila e com a bolha que a viagem espera.
        send_flight::trace(|| {
            let cut = |id: &String| id.chars().take(22).collect::<String>();
            let (removed, inserted): (Vec<String>, Vec<String>) = (self.row_ids[patch.remove.clone()].iter().map(cut).collect(),
                ids[patch.insert.clone()].iter().map(cut).collect());
            let queued = removed.iter().chain(&inserted).any(|id| id.starts_with("queued-"));
            if self.send_flight.is_none() && shown.is_empty() && !queued { return String::new(); }
            format!("rows changed: removed={removed:?} inserted={inserted:?} entering={entering} target={} target_row_gone={lost} user_bubbles_now_shown={:?}",
                self.send_bubble_target().map_or("none".into(), |row| row.chars().take(22).collect::<String>()),
                shown.iter().map(|(id, text, unhidden)| format!("{} {} chars={} awaited={}", cut(id), if *unhidden { "left the queue panel" } else { "new row" },
                    text.trim().chars().count(), self.send_expects(text))).collect::<Vec<_>>())
        });
        for (id, text, unhidden) in shown {
            if lost { if self.send_follows_bubble(&id, &text) { break; } continue; }
            // A viagem que já saiu (do campo ou do Orientar) fica com a bolha em qualquer troca de linhas.
            if !(unhidden || entering || self.send_expects(&text)) {
                send_flight::trace(|| format!("bubble {} skipped: row swap of something on screen, and no flight awaits it", id.chars().take(22).collect::<String>()));
                continue;
            }
            // A que saiu agora do campo ou do painel é o destino da viagem; outra que só deixou o painel entra com o fade.
            if self.send_lands_on_bubble(&id, &text, unhidden, cx) { self.arrived.remove(&id); break; }
            if unhidden && prefix > 0 {
                send_flight::trace(|| format!("bubble {} enters with the fade", id.chars().take(22).collect::<String>()));
                self.arrived.insert(id.clone(), Instant::now());
                self.row_opens(&id, cx);
            }
        }
        // Parte nova num grupo da Árvore entra animada pela mesma regra: conversa já na tela e poucas de uma vez, uma
        // depois da outra.
        if rebuilt.is_some() {
            let parts: Vec<&String> = self.row_assets[from..].iter().flat_map(|assets| assets.parts.iter()).collect();
            let fresh: Vec<&String> = parts.iter().copied().filter(|id| !old_parts.contains(*id) && !self.tree_parts.contains(*id)).collect();
            if prefix > 0 && (1..=4).contains(&fresh.len()) {
                let now = Instant::now();
                for (n, id) in fresh.into_iter().enumerate() { self.part_arrived.insert(id.clone(), now + motion::TOOL_STAGGER * n as u32); }
            }
            self.tree_parts.extend(parts.into_iter().cloned());
            for id in old_parts { if !self.tree_parts.contains(&id) { self.part_arrived.remove(&id); } }
        }
        for index in patch.resized { self.list_state.remeasure_items(index..index + 1); }
        self.sync_rail_rows(from);
        for (index, body) in rewritten {
            let id = &ids[index - from];
            let Some(cached) = self.rich.get_mut(id) else { continue };
            cached.source = body.clone();
            if id == PREVIEW {
                cached.view.update(cx, |view, cx| view.set_streaming_text(&body, cx));
            } else {
                cached.view.update(cx, |view, cx| view.set_text(&body, cx));
            }
            self.list_state.remeasure_items(index..index+1);
        }
        let kept: HashSet<_> = ids.iter().collect();
        let removed: HashSet<_> = self.row_ids[from..].iter().filter(|id| !kept.contains(id)).cloned().collect();
        // Visões fora da lista (plano, diff do painel) usam linha "__…__" e saem só pelo limite do cache.
        self.rich.retain(|_, rich| !removed.contains(&rich.row) || rich.row.starts_with("__"));
        // A página da linha pendente segue viva: o cartão do transcript a assume sem recarregar.
        self.pages.retain_rows(|row| !removed.contains(row) || row.starts_with(PENDING_PAGE), cx);
        for id in removed {
            self.arrived.remove(&id);
            self.tree_folds.remove(&id);
            self.tables.remove(&id);
        }
        self.row_ids.truncate(from);
        self.row_ids.extend(ids);
        self.row_signatures.truncate(from);
        self.row_signatures.extend(signatures);
        // O cartão dos prints mudou de mensagem: a linha de antes e a de agora mudam de altura.
        for at in visual_moved {
            let row = self.prefix_items().iter().position(|item| matches!(item, Item::Event(i) if *i == at));
            if let Some(row) = row { self.list_state.remeasure_items(row..row + 1); }
        }
        self.sync_footer_dock(cx);
    }

    /// Passo do streaming com a linha da prévia já na lista: só ela muda, e o resto da conversa não é refeito
    /// a cada quadro. Devolve falso quando a linha ainda não existe e é preciso o `sync_rows` inteiro.
    fn sync_preview_row(&mut self, cx: &mut Context<Self>) -> bool {
        if self.preview_hidden_by_coord() { return false; }
        let Some(index) = self.row_ids.iter().rposition(|id| id == PREVIEW) else { return false };
        let body = self.preview_cache.source(&self.visible_preview);
        let Some(cached) = self.rich.get(PREVIEW) else { return true };
        if cached.source == body { return true; }
        self.follow_content_changed(cx);
        let Some(cached) = self.rich.get_mut(PREVIEW) else { return true };
        cached.source = body.clone();
        // `set_streaming_text` preserva o prefixo estável mesmo quando `close_hanging` ou
        // citações reescrevem a cauda do último bloco.
        cached.view.update(cx, |view, cx| view.set_streaming_text(&body, cx));
        self.list_state.remeasure_items(index..index + 1);
        true
    }

    /// Tabelas das respostas gravadas que dão gráfico. Lidas aqui, quando as linhas mudam, e só para a
    /// resposta cuja fonte mudou; o desenho só consulta. Sem a opção, nada é lido nem guardado.
    /// Confere no servidor, em lote, os arquivos citados nas mensagens ainda não conferidos; os que não abrem perdem o
    /// chip, e as mensagens são preparadas de novo. Falha na conferência deixa os chips como estão.
    fn check_cites(&mut self, mut stable: usize, cx: &mut Context<Self>) {
        let owner = self.selected_key();
        if self.cites.owner != owner { self.cites = CiteCheck { owner: owner.clone(), ..Default::default() }; stable = 0; }
        let (Some(owner), Some(api)) = (owner, self.session_api()) else { return };
        let mut fresh = Vec::new();
        let mut pending_events = Vec::new();
        let mut revived = false;
        for event in &self.chat.events[stable..] {
            if !(event.is_agent_speech() || peer_of(event).is_some()) { continue; }
            let body = display_body(event);
            let digest = {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                body.hash(&mut h);
                h.finish()
            };
            if self.cites.scanned.get(&event.id) == Some(&digest) { continue; }
            let mut event_paths = Vec::new();
            let mut waits_response = false;
            for path in composer::citation_paths(&composer::citation_markdown(&body)) {
                // Mensagem nova citando um que não abria ("vou criar x.rs" e depois "criei x.rs"): confere de novo.
                if self.cites.dead.remove(&path) {
                    self.cites.checked.remove(&path);
                    revived = true;
                    if self.cites.pending.insert(path.clone()) { fresh.push(path.clone()); }
                    event_paths.push(path);
                    waits_response = true;
                } else if self.cites.checked.contains(&path) {
                    continue;
                } else if self.cites.pending.contains(&path) {
                    event_paths.push(path);
                    waits_response = true;
                } else {
                    self.cites.pending.insert(path.clone());
                    fresh.push(path.clone());
                    event_paths.push(path);
                    waits_response = true;
                }
            }
            if !waits_response {
                self.cites.scanned.insert(event.id.clone(), digest);
            } else if !event_paths.is_empty() {
                pending_events.push((event.id.clone(), digest, event_paths));
            }
        }
        if revived { self.refresh_cites(cx); }
        if fresh.is_empty() { return; }
        let sent_paths = fresh.clone();
        let job = self.runtime.spawn(async move {
            // Cada lote vale sozinho: a falha de um não joga fora o que os outros já responderam.
            let (mut dead, mut failed, mut error) = (Vec::new(), Vec::new(), None);
            // ponytail: lotes de 50; o backend procura fora da pasta no máximo 30 por pedido, relendo o transcript.
            for batch in fresh.chunks(50) {
                let answer = api.act(&owner.name, &["files", "resolver"], Some(json!({"caminhos": batch})), false, 30).await
                    .and_then(|value| value.get("faltam").and_then(Value::as_array).cloned().ok_or_else(|| Failure::local("invalid_response")));
                match answer {
                    Ok(missing) => dead.extend(missing.iter().filter_map(Value::as_str).map(str::to_owned)),
                    Err(e) => { failed.extend_from_slice(batch); error = Some(e); }
                }
            }
            (owner, sent_paths, dead, failed, error)
        });
        cx.spawn(async move |this, cx| {
            let Ok((owner, sent_paths, dead, failed, error)) = job.await else { return };
            let _ = this.update(cx, |this, cx| {
                if this.selected_key().as_ref() != Some(&owner) || this.cites.owner.as_ref() != Some(&owner) { return; }
                let failed_set: HashSet<&str> = failed.iter().map(String::as_str).collect();
                for path in &sent_paths {
                    this.cites.pending.remove(path);
                    if !failed_set.contains(path.as_str()) {
                        this.cites.checked.insert(path.clone());
                    }
                }
                for (event_id, digest, paths) in pending_events {
                    if paths.iter().all(|p| this.cites.checked.contains(p)) {
                        this.cites.scanned.insert(event_id, digest);
                    }
                }
                // Falhou: permanece fora de `checked` e entra no próximo `sync_rows`. O chip fica clicável até lá.
                if let Some(error) = error {
                    eprintln!("conferir {} arquivos citados falhou: {}", failed.len(), Self::fetch_failure(&error));
                }
                if !dead.is_empty() {
                    this.cites.dead.extend(dead);
                    // A conversa pode ter sido zerada enquanto a conferência rodava: os itens só valem refeitos agora,
                    // e o texto já preparado tem os chips antigos.
                    this.chat.invalidate();
                    this.sync_rows(cx);
                    cx.notify();
                }
            });
        }).detach();
    }

    /// Mensagens preparadas de novo depois que o conjunto de chips mortos mudou.
    fn refresh_cites(&mut self, cx: &mut Context<Self>) {
        self.sync_row_ids(Some(conversation::incremental::Delta {
            from: 0, stable_events: 0, full: true, activity_changed: false,
        }), cx);
        cx.notify();
    }

    fn sync_tables(&mut self, enabled: bool, from: usize) {
        if !enabled { self.tables.clear(); return; }
        let decimal = tr("decimal").chars().next().unwrap_or(',');
        let events = &self.chat.events;
        for item in &self.conversation.items[from..] {
            let Item::Event(i) = item else { self.tables.remove(&item.id(events)); continue };
            let event = &events[*i];
            if !event.is_agent_speech() || event.is_error == Some(true) { self.tables.remove(&event.id); continue; }
            // Reutiliza o markdown já preparado em `self.prepared`; sem `|` é impossível existir tabela GFM.
            if let Some(Prepared::Message { markdown, .. }) = self.prepared.get(&event.id) {
                if !markdown.contains('|') {
                    self.tables.remove(&event.id);
                    continue;
                }
                if self.tables.get(&event.id).is_some_and(|(seen, _)| seen == markdown) { continue; }
                let tables = crate::tables::read(markdown, decimal).into();
                self.tables.insert(event.id.clone(), (markdown.clone(), tables));
                continue;
            }
            let source = safe_markdown(&composer::citation_markdown_with(&display_body(event), &|p| self.cites.dead.contains(p)));
            if self.tables.get(&event.id).is_some_and(|(seen, _)| seen == &source) { continue; }
            let tables = crate::tables::read(&source, decimal).into();
            self.tables.insert(event.id.clone(), (source, tables));
        }
    }

    /// Retém em `media`, `media_reveal` e `full_images` só o que pertence à sessão `keep` (`None` limpa tudo).
    pub(super) fn prune_session_media(&mut self, keep: Option<&SessionKey>, window: &mut Window, cx: &mut Context<Self>) {
        let kept = |owner: &SessionKey| keep.is_some_and(|key| owner == key);
        for image in self.media.retain(|(owner, _)| kept(owner)) { cx.drop_image(image, Some(window)); }
        let full_evicted = self.full_images.borrow_mut().retain(|(owner, _)| kept(owner));
        for image in full_evicted { cx.drop_image(image, Some(window)); }
        let mut reveal_drop = Vec::new();
        self.media_reveal.retain(|(owner, _), (_, _, frames)| {
            if kept(owner) { return true; }
            reveal_drop.extend(frames.drain(..));
            false
        });
        for frame in reveal_drop { cx.drop_image(frame, Some(window)); }
    }

    fn text_view(&mut self, key: &str, row: &str, source: String, cx: &mut Context<Self>) -> Entity<TextViewState> {
        self.text_view_inner(key, row, source, None, cx)
    }

    /// Cria o `TextViewState` já com as extensões de Markdown para evitar o parse inicial sem
    /// extensões seguido de re-parse no primeiro prepaint.
    fn text_view_with_extensions(&mut self, key: &str, row: &str, source: String, extensions: gpui_kit::base::text::MarkdownExtensions, cx: &mut Context<Self>) -> Entity<TextViewState> {
        self.text_view_inner(key, row, source, Some(extensions), cx)
    }

    fn text_view_inner(&mut self, key: &str, row: &str, source: String, extensions: Option<gpui_kit::base::text::MarkdownExtensions>, cx: &mut Context<Self>) -> Entity<TextViewState> {
        /// Teto de `TextViewState` simultâneos (cada um mantém tasks async e canais): cobre a janela visível com folga.
        const RICH_MAX: usize = 48;
        self.render_tick += 1;
        if let Some(rich) = self.rich.get_mut(key) {
            rich.touched = self.render_tick;
            if rich.source != source {
                rich.view.update(cx, |view, cx| view.set_text(&source, cx));
                rich.source = source;
            }
            return rich.view.clone();
        }
        // Só sai quem não foi pedido neste desenho: expulsar um que o mesmo quadro ainda pede refaria o markdown a cada quadro.
        if self.rich.len() >= RICH_MAX {
            let frame = self.rich_frame;
            if let Some(old) = self.rich.iter().filter(|(_, v)| v.touched <= frame).min_by_key(|(_, v)| v.touched).map(|(id, _)| id.clone()) {
                self.rich.remove(&old);
            }
        }
        let view = cx.new(|cx| match extensions {
            Some(extensions) => TextViewState::markdown_with_extensions(&source, extensions, cx),
            None => TextViewState::markdown(&source, cx),
        });
        api::open_trace(|| format!("markdown start {row} {} bytes", source.len()));
        let observer = self.observe_text(&view, row.to_owned(), cx);
        self.rich.insert(key.to_owned(), RichText { source, view: view.clone(), _observer: observer, touched: self.render_tick, row: row.to_owned(), offset: None, scroll: ScrollHandle::new() });
        view
    }

    /// O parse que termina já redesenha quem mostra o texto (o estado é lido no desenho); aqui só a
    /// altura da linha `owner` é refeita, sem um segundo quadro para a janela inteira.
    fn observe_text(&self, view: &Entity<TextViewState>, owner: String, cx: &mut Context<Self>) -> Subscription {
        let session_key = self.selected_key();
        cx.observe(view, move |this, _, cx| {
            if this.selected_key() != session_key {
                this.session_cache.remeasure_row(session_key.as_ref(), &owner);
                return;
            }
            api::open_trace(|| format!("markdown parsed {owner}"));
            if let Some(i) = this.row_ids.iter().position(|id| id == &owner) { this.follow_content_changed(cx); this.list_state.remeasure_items(i..i+1); }
        })
    }

    fn chat_column(&self, window: &Window) -> ChatColumn {
        let viewport = f32::from(window.viewport_size().width);
        let scale = appearance::get().column as f32 / 100.;
        if self.in_tab_preview { return ChatColumn::new(400., 0., 0., false, scale); }
        let (nav, side) = if self.main_expanded() { (0., 0.) } else {
            let panel = self.side_slide.map(|(_, _, width)| width).or_else(|| self.side_width(window))
                .or_else(|| self.opening_side_width(window));
            (self.nav_width(), panel.unwrap_or(0.))
        };
        ChatColumn::new(viewport, nav, side, theme::is_floating(), scale)
    }

    /// Largura interna disponível para a lista de tarefas dentro da coluna da conversa.
    pub(super) fn task_list_width(&self, window: &Window) -> f32 {
        if self.in_tab_preview { return 360.; }
        let area = (self.chat_column(window).width - 32.).max(0.);
        let scale = appearance::get().column as f32 / 100.;
        let col = (area * scale.min(1.)).min(column_ceiling(f32::from(window.viewport_size().width)) * scale);
        (col - 2. * column_padding() - 24.).max(0.)
    }

    fn render_row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(id) = self.row_ids.get(index).cloned() else { return div().into_any_element(); };
        // A mensagem que espera no painel "Na fila" não é bolha da conversa: a linha fica sem altura.
        // Só a linha da fila consulta o painel: montá-lo para cada linha da conversa custa a cada quadro.
        if id.starts_with("queued-") && self.queue_hides(&id, &self.chat.queue_panel()) {
            return div().id(SharedString::from(id)).into_any_element();
        }
        // Aviso da CLI: linha própria; o que o dono mandou ignorar nesta máquina fica sem altura.
        let notice = match self.conversation.items.get(index) {
            Some(Item::Event(i)) => self.chat.events.get(*i).filter(|event| notice_line::is_notice_line(event)).map(|event| (*i, self.notice_row_hidden(event))),
            _ => None,
        };
        // Divisor da troca de agente: a conversa seguiu noutro modelo a partir daqui.
        if let Some(Item::Event(i)) = self.conversation.items.get(index) && self.chat.events.get(*i).is_some_and(|event| event.kind == "handoff") {
            let line = self.render_handoff_line(*i);
            return row_frame(line, false, None).id(SharedString::from(id)).into_any_element();
        }
        if matches!(notice, Some((_, true))) {
            return div().id(SharedString::from(id)).into_any_element();
        }
        // Compactação automática: a linha diz o tamanho e abre o limite; a pedida (`/compact`) segue como aviso comum.
        let compacted = match self.conversation.items.get(index) { Some(Item::Event(i)) => self.chat.events.get(*i).and_then(|event| event.compacted_tokens), _ => None };
        self.tree_motion = false;
        let inner = match (id.as_str(), self.prefix_items().get(index).cloned()) {
            (PREVIEW, _) => self.render_message(index, &id, cx),
            (LIVE_THINKING, _) => self.render_live_thinking(cx),
            (WORKING, _) => self.render_working(cx),
            (landing::OPENING, _) => self.render_opening_bubble(cx),
            (send_flight::LOCAL_SEND, _) => self.render_local_send(cx),
            (visual::VISUAL_TAIL, _) => self.render_visual_tail(window, cx),
            (pending, _) if pending.starts_with(PENDING_PAGE) => {
                let page = self.chat.pending_pages.iter().find(|(page, _)| page.id == pending[PENDING_PAGE.len()..]).map(|(page, _)| page.clone());
                match page { Some(page) => self.render_page_card(id.clone(), page, cx), None => div().into_any_element() }
            }
            (_, Some(Item::Event(at))) => match (notice, compacted) {
                (Some((event, _)), _) => self.render_notice_line(event, &id, cx),
                (None, Some(tokens)) => self.render_compacted_line(&id, tokens, cx),
                (None, None) => {
                    let message = self.render_message(index, &id, cx);
                    let files = (steps_look::on() && self.ends_turn(index)).then(|| self.render_changed_files(&id, at, window, cx)).flatten();
                    let message = match files { Some(files) => div().w_full().flex().flex_col().child(message).child(files).into_any_element(), None => message };
                    // Último recado do agente num turno com prints: o cartão de antes e depois logo abaixo.
                    match self.render_visual_card(at, window, cx) {
                        Some(card) => div().w_full().flex().flex_col().child(message).child(card).into_any_element(),
                        None => message,
                    }
                }
            },
            // Um lugar só para o cartão do Computer Use: em toda pele a chamada é uma linha própria (`conversation::opens_card`).
            (_, Some(Item::Tool(tool))) => self.render_linked_group(&id, &[tool], cx).or_else(|| self.render_computer_run(tool, window, cx))
                .unwrap_or_else(|| self.render_tool(tool, &id, window, cx)),
            (_, Some(Item::Orphan(result))) => self.render_orphan(result, &id, cx),
            (_, Some(Item::Group { tools, .. })) => self.render_group(&id, &tools, window, cx),
            (_, Some(Item::Agents { tools, .. })) => self.render_linked_group(&id, &tools, cx).unwrap_or_else(|| self.render_agent_group(&id, &tools, window, cx)),
            (_, Some(Item::Tasks { tasks, .. })) if steps_look::on() => self.render_steps_tasks(&id, &tasks, window, cx),
            (_, Some(Item::Tasks { tasks, .. })) => self.render_tasks(&id, &tasks, window, cx),
            (_, None) => div().into_any_element(),
        };
        if self.tree_motion { motion::request_frame(window, cx); }
        // A linha de aviso tem o ritmo das linhas de ferramenta, não o de uma mensagem.
        let message = id == PREVIEW || id == landing::OPENING || id == send_flight::LOCAL_SEND || notice.is_none() && compacted.is_none() && matches!(self.prefix_items().get(index), Some(Item::Event(_)));
        let in_work = self.work_row(index);
        let above_work = self.work_beside((0..index).rev());
        let card_gap = after_card(self.prefix_items(), &self.chat.events, index, |event| self.event_collapsed(event))
            || tail_message(&id) && above_work;
        let work = in_work.then(|| WorkEdges { first: !above_work, last: !self.work_beside(index + 1..self.row_ids.len()) });
        // Conversa nova (pele Terminal): o trilho que liga os passos, interrompido em volta do ponto de cada linha.
        let rail = self.rail_dot(index).map(|dot| Rail {
            top: index > 0 && self.rail_dot(index - 1).is_some(),
            bottom: self.rail_dot(index + 1).is_some() || self.row_ids.get(index + 1).is_some_and(|id| id == WORKING) && !self.work_row(index + 1),
            dot,
            above: if card_gap { 8. } else { 0. },
        });
        // A linha parada do turno tem a altura da que roda, que fica no bloco.
        let pad = if theme::before_themes() { None } else if compacted.is_some() { Some(8.) } else if id == WORKING && work.is_none() { Some(WORK_PAD) } else { None };
        let row = match work { Some(edges) => work_frame(inner, edges), None => row_frame(inner, message, rail) }.when_some(pad, |el, pad| el.py(px(pad))).when(card_gap, |el| el.pt(px(if message && !theme::before_themes() { 16. } else { 8. })));
        // Pede quadro só para a área da conversa, e só enquanto a linha entra; rolar até ela depois não a anima de novo.
        let entering = self.arrived.get(&id).map(|at| motion::FADE_IN.raw(*at)).filter(|raw| *raw < 1. && !cx.reduce_motion());
        let row = match entering {
            Some(raw) => { motion::request_frame(window, cx); motion::fade_in(row, motion::FADE_IN.ease(raw)) }
            None => { self.arrived.remove(&id); row }
        };
        // Colada no fim, a linha nova entraria inteira num quadro: ela abre a altura no começo do fade.
        let row = self.open_arriving_row(&id, row, cx);
        // A cópia em viagem ainda não chegou: a linha abre o lugar aos poucos, com a bolha invisível dentro. A altura
        // inteira é medida com a linha ainda fechada, então o primeiro quadro não depende de medida anterior.
        let row = match self.send_row_growth(&id) {
            Some(open) => {
                let places = self.flight_places.clone();
                div().relative().overflow_hidden().h(px(places.row.get() * open))
                    .child(div().absolute().top_0().left_0().right_0().opacity(0.).child(row)
                        .child(canvas(move |bounds, _, _| places.row.set(f32::from(bounds.size.height)), |_, _, _, _| {}).absolute().inset_0()))
            }
            None => row,
        };
        // "Mostrar na conversa" do visor: a linha acende e apaga.
        let row = match self.media_flash_alpha(&id) {
            Some(alpha) => { motion::request_frame(window, cx); div().rounded(px(10.)).bg(theme::accent().opacity(alpha)).child(row) }
            None => row,
        };
        row.id(SharedString::from(id)).into_any_element()
    }

    /// Se a linha `index` faz parte do bloco de trabalho do agente. Linhas seguidas formam um bloco só.
    fn work_row(&self, index: usize) -> bool {
        if theme::before_themes() { return false; }
        match self.row_ids.get(index).map(String::as_str) {
            None => false,
            Some(LIVE_THINKING) => true,
            Some(WORKING) => self.chat.turn_done.is_none() || self.sending_shown(),
            Some(_) => self.prefix_items().get(index).is_some_and(|item| work_item(item, &self.chat.events)),
        }
    }

    /// Se a primeira linha à vista em `rows` é trabalho: a mensagem na fila e o aviso ignorado não têm altura e não partem o bloco.
    fn work_beside(&self, mut rows: impl Iterator<Item = usize>) -> bool {
        let hidden = |at: usize| self.prefix_items().get(at).is_some_and(|item| collapsed(item, &self.chat.events, |event| self.event_collapsed(event)));
        rows.find(|&at| !hidden(at)).is_some_and(|at| self.work_row(at))
    }

    /// Linha sem altura: a mensagem que está no painel "Na fila" e o aviso que o dono mandou ignorar. O painel só é montado
    /// para linha da fila: por linha da conversa custaria a cada quadro.
    fn event_collapsed(&self, event: &ChatEvent) -> bool {
        event.id.starts_with("queued-") && self.queue_hides(&event.id, &self.chat.queue_panel()) || self.notice_row_hidden(event)
    }

    /// Se a linha `index` entra no trilho da conversa nova e onde fica o centro do ponto dela, medido do topo da linha:
    /// `None` fica fora (bolha, cartão, aviso, grupo com raciocínio).
    fn rail_dot(&self, index: usize) -> Option<f32> {
        if !appearance::conversation_beta() || appearance::get().tool_look != appearance::ToolLook::Terminal { return None; }
        let id = self.row_ids.get(index)?;
        if id.starts_with("queued-")
            || [PREVIEW, LIVE_THINKING, WORKING, landing::OPENING, send_flight::LOCAL_SEND].contains(&id.as_str()) {
            return None;
        }
        if self.work_row(index) { return None; }
        // Medido dentro da coluna, sem o respiro da linha: o meio da linha de 19 px do cabeçalho.
        const TOOL_DOT: f32 = 19. / 2.;
        match self.conversation.items.get(index)? {
            Item::Tool(tool) if self.computer_run_card(*tool) => Some(computer_run::HEAD / 2.),
            Item::Tool(tool) => (self.chat.events.get(tool.call).is_some_and(conversation::is_computer_call)
                || !conversation::opens_card(&self.chat.events, *tool)).then_some(TOOL_DOT),
            Item::Group { tools, .. } => {
                if conversation::has_visible_thinking(&self.chat.events, tools) {
                    None
                } else { Some(TOOL_DOT) }
            }
            Item::Event(i) => {
                let event = self.chat.events.get(*i)?;
                (event.is_agent_speech() && !notice_line::is_notice_line(event)).then(|| conversation_line(false) / 2.)
            }
            _ => None,
        }
    }

    fn disclosure(&self, key: &str, open: bool) -> Button {
        Button::new(SharedString::from(format!("toggle-{key}"))).ghost().small().w_full().toggled(open)
            .icon(if open { IconName::ChevronDown } else { IconName::ChevronRight })
    }

    fn tool_status(&self, tool: Tool) -> (String, Hsla) {
        let events = &self.chat.events;
        match tool.result.map(|i| &events[i]) {
            Some(result) if result.is_error == Some(true) => {
                let line = result.result.as_deref().and_then(|r| r.lines().map(str::trim).find(|l| !l.is_empty()));
                (line.map(|l| conversation::one_line(l, 72)).unwrap_or_else(|| tr("tool_failed")), theme::warning())
            }
            // O subagente acabou num erro de API: o resultado do Agent no pai não vem marcado como erro.
            _ if self.agent_failed(tool.call) => (tr("tool_failed"), theme::warning()),
            Some(result) => {
                let label = match self.result_lines(result) {
                    0 => tr("tool_done"), 1 => tr("tool_line"), lines => tr("tool_lines").replace("{n}", &lines.to_string()),
                };
                (label, theme::muted())
            }
            None if self.running(tool.call) => (tr("tool_running"), theme::accent()),
            None => (tr("tool_no_result"), theme::muted()),
        }
    }

    // Sem resultado só é "em execução" enquanto a sessão trabalha e nenhuma mensagem veio depois. Agente rodando é
    // "em execução" até o fim real, mesmo com a sessão ociosa.
    fn running(&self, call: usize) -> bool {
        self.conversation.pinned.contains(&call) || self.chat.state.state == "working" && self.conversation.nothing_said_after(call)
    }

    /// A linha de trabalhando fica sob a última linha quando não absorvida pela barra única do rodapé,
    /// durante o envio e no resumo de turno encerrado (omitido quando o rodapé já absorveu o fim daquele turno,
    /// salvo se houver aviso excepcional em `turn_note`).
    fn working_row_shown(&self) -> bool {
        let has_turn_note = self.chat.state.turn_note.as_deref().is_some_and(|n| !n.is_empty());
        (self.chat.state.state == "working" && !self.working_in_footer_bar())
            || self.sending_shown()
            || (self.chat.turn_done.is_some()
                && (!(self.chat.turn_done_suppressed || self.chat.turn_done_pending_latch) || has_turn_note))
    }

    /// Envio pendente, ou entregue há pouco e ainda sem o turno: sem esta ponte a linha sairia e voltaria no meio.
    fn sending_shown(&self) -> bool {
        let Some(key) = self.selected_key() else { return false };
        self.chat.state.state != "working" && (self.delivery.pending(&key)
            || self.sent_until.as_ref().is_some_and(|(sent, until)| *sent == key && Instant::now() < *until))
    }

    /// O relógio só confere a linha no fim do prazo; um envio mais novo que troque o prazo não é desfeito por ele.
    fn bridge_sending(&mut self, key: SessionKey, cx: &mut Context<Self>) {
        self.sent_until = Some((key, Instant::now() + SENT_BRIDGE));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SENT_BRIDGE).await;
            this.update(cx, |this, cx| { this.sync_working_row(cx); cx.notify(); }).ok();
        }).detach();
    }

    /// A lista de `server` chegou: a sessão que acabou de parar com opções em letras avisa como a pergunta aberta
    /// ("Esperando você"), de qualquer máquina, também com a conversa dela fechada. O stream do chat só vê `idle`.
    fn notify_replies(&mut self, server: &str, window: &Window) {
        let active = self.is_active_key(server);
        let sessions: &[SessionInfo] = if active { &self.sessions } else { self.remote.get(server).map_or(&[][..], |l| &l.sessions[..]) };
        let sessions = self.linked.join(server, sessions.to_vec());
        let risen = self.system_notifications.replies_risen(server, &sessions);
        // Mesmas condições do aviso da pergunta: janela em segundo plano e preferências do push já lidas.
        // Sessão de convite: quem ela espera é o dono dela.
        if risen.is_empty() || window.is_window_active() || self.system_notifications.finished.is_none() || self.server_entry(server).is_some_and(|s| s.invite) { return; }
        let Some(prefs) = &self.system_notifications.prefs else { return };
        let now = chrono::Local::now().time();
        for name in risen.into_iter().filter(|name| !prefs.suppressed(name, now) && !self.night_quiet(server, name)) {
            let (title, body) = (format!("Hangar · {name}"), tr("notify_awaiting"));
            self.runtime.spawn_blocking(move || show_system_notification(&title, &body));
        }
    }

    /// Começo do turno: o que vier por último entre o último envio gravado e a virada vista ao vivo. Sem nenhum dos
    /// dois (conversa aberta no meio de um turno sem envio), não há o que contar.
    fn turn_start(&self) -> Option<Instant> {
        let sent = self.chat.events.iter().rev().find(|event| event.reached_agent()).and_then(|event| event.ts)
            .and_then(activity::since_wall);
        match (sent, self.turn_seen) { (Some(sent), Some(seen)) => Some(sent.max(seen)), (sent, seen) => sent.or(seen) }
    }

    /// Estado que chega pelo SSE não refaz a conversa: a linha de trabalhando entra ou sai por um splice, e o rodapé acompanha.
    fn sync_working_row(&mut self, cx: &mut Context<Self>) {
        self.sync_footer_dock(cx);
        let at = self.row_ids.iter().position(|id| id == WORKING);
        if at.is_some() == (self.working_row_shown() && self.work_line_host().is_none()) { return; }
        self.follow_content_changed(cx);
        match at {
            Some(at) => {
                self.splice_rows(at..at + 1, &[]);
                self.row_ids.remove(at);
                self.row_signatures.remove(at);
            }
            None => {
                let at = self.row_ids.len();
                self.splice_rows(at..at, &[WORKING.into()]);
                self.row_ids.insert(at, WORKING.into());
                self.row_signatures.insert(at, String::new());
            }
        }
    }

    /// A chamada que a conversa ainda espera: diz a ação na hora, também a rápida. O Antigravity só a mostra na faixa do
    /// terminal, que chega pela lista.
    fn doing_tool(&self) -> Option<hangar_api::session::CurrentTool> {
        hangar_api::current_tool::pending(&self.chat.events)
            .or_else(|| self.selected.as_ref().filter(|s| s.provider == "antigravity").and_then(|s| s.current_tool.clone()))
    }

    /// O que acontece agora numa linha só, de altura fixa: marca, ação, tempo, o que o trecho já fez (`done`) e tokens. O
    /// texto que muda não remede a lista. Marca e segundos animam fora da conversa guardada (`working_mark_float`); aqui
    /// ficam só os lugares deles.
    fn work_line(&self, done: &[String]) -> (Div, String, bool) {
        let tool = self.doing_tool();
        let label = self.chat.state.label.as_deref();
        let live_label = doing_label(tool.as_ref(), label);
        let verb = live_label.clone().unwrap_or_else(|| tr("working_line"));
        let action = verb.clone();
        // O que anima é pintado pela área da conversa, por baixo da prévia da aba: lá fica parado. Com a barra única do
        // rodapé, o tempo já está nela.
        let since = self.turn_start().filter(|_| !self.in_tab_preview && !self.working_in_footer_bar());
        let tokens = working_tokens(label);
        let thinking = !self.chat.live_thinking.trim().is_empty();
        let activity = working_orb::OrbActivity::of(tool.as_ref().map(|tool| tool.family), thinking, !self.visible_preview.text.is_empty());
        // Conversa nova: o que acontece agora vem primeiro, em texto cinza com onda de destaque; o texto inteiro fica na dica.
        if appearance::conversation_beta() {
            let act = live_label.unwrap_or_else(|| if thinking { tr("beta_thinking") } else { tr("beta_working") });
            let done = if done.is_empty() { String::new() } else { format!("· {}", done.join(" · ")) };
            let tokens = tokens.map(|t| turn_tokens_text(&t)).unwrap_or_default();
            let size = 13.5;
            let act_el = self.orb_label_slot(panes::Area::Conversation, "working-orb", activity, act,
                working_orb::OrbLabelStyle { gap: 10., size, weight: FontWeight::SEMIBOLD });
            let line = working_line_box().gap(px(12.))
                .child(div().id("working-beta").flex_none().min_w_0().max_w(px(350.))
                    .child(act_el).tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(verb.clone()).build(window, cx)));
            // O resto da linha no mesmo lugar pintado fora da conversa: o tempo cresce sem invadir o vizinho.
            let line = match since {
                Some(since) => line.child(self.ago_slot(panes::Area::Conversation, "working-ago", since, Some(format!("{done}{tokens}").into()),
                    chrome::ElapsedLook::Work { size, done: done.len() })),
                None => line.child(chrome::work_details(&done, &tokens)),
            };
            return (line, action, since.is_some());
        }
        let rest: Vec<String> = done.iter().cloned().chain(tokens).collect();
        let rest = (!rest.is_empty()).then(|| SharedString::from(rest.join(" · ")));
        let style = working_orb::OrbLabelStyle { gap: 9., size: 13.5, weight: FontWeight::SEMIBOLD };
        let line = working_line_box().child(self.orb_label_slot(panes::Area::Conversation, "working-orb", activity, verb, style)).map(|el| match since {
            Some(since) => el.child(self.elapsed_slot(panes::Area::Conversation, "working-elapsed", since, rest)),
            // Sem começo conhecido não há segundos, mas o resto vale sozinho.
            None => el.when_some(rest, |el, rest| el.child(div().min_w_0().truncate().pt(px(1.))
                .text_size(px(12.75)).text_color(theme::muted()).child(rest))),
        });
        (line, action, since.is_some())
    }

    fn is_tasks_row(&self, index: usize) -> bool { matches!(self.prefix_items().get(index), Some(Item::Tasks { .. })) }

    /// O bloco do turno em curso: o último item, sem contar a lista de tarefas aberta, que fica sempre no fim.
    fn live_group_at(&self) -> Option<usize> {
        let items = self.prefix_items();
        let at = items.iter().rposition(|item| !matches!(item, Item::Tasks { .. }))?;
        matches!(&items[at], Item::Group { tools, .. } if tools.last().is_some_and(|t| self.running(t.call))
            && (steps_look::on() || conversation::has_visible_thinking(&self.chat.events, tools))).then_some(at)
    }

    /// Se a linha ao vivo mora nesta linha, a última da conversa: o bloco do turno em curso ou o pensamento chegando. Uma
    /// linha só diz o que acontece; a de baixo (`WORKING`) entra quando não há essa.
    fn hosts_work_line(&self, index: usize, id: &str) -> bool {
        self.chat.state.state == "working" && (id == LIVE_THINKING || self.live_group_at() == Some(index))
    }

    fn work_line_host(&self) -> Option<&str> {
        let index = (0..self.row_ids.len()).rev().find(|&i| self.row_ids[i] != WORKING && !self.is_tasks_row(i))?;
        let id = self.row_ids[index].as_str();
        self.hosts_work_line(index, id).then_some(id)
    }

    fn render_working(&self, cx: &mut Context<Self>) -> AnyElement {
        let sending = self.sending_shown();
        // Turno acabado: a mesma linha, parada, com quanto durou e quando terminou, como o "Worked for" do Claude Code.
        if let Some(text) = self.chat.turn_done.clone().filter(|_| !sending) {
            return working_line_box()
                .child(div().w(px(14.)).flex_none().flex().justify_center().text_size(px(13.)).text_color(theme::faint()).child("✻"))
                .child(div().min_w_0().truncate().text_size(px(12.)).text_color(theme::faint()).child(text))
                // Nota do servidor sobre o turno que acabou ("Um hook parou o turno"); some sozinha.
                .when_some(self.chat.state.turn_note.clone().filter(|note| !note.is_empty()), |el, note|
                    el.child(div().flex_shrink_0().text_size(px(12.)).text_color(theme::warning_text()).child(format!("· {note}"))))
                .into_any_element();
        }
        let row = if sending {
            working_line_box().child(self.orb_label_slot(panes::Area::Conversation, "working-orb", working_orb::OrbActivity::Think, tr("sending"),
                working_orb::OrbLabelStyle { gap: 8., size: 12., weight: FontWeight::NORMAL }))
        } else {
            self.work_line(&[]).0.when(theme::before_themes() && appearance::conversation_beta(), |el| el.border_t_1().border_color(theme::border()))
        };
        let row = row.when(!theme::before_themes(), |el| el.px(px(WORK_LINE_INSET)));
        if cx.reduce_motion() { return row.into_any_element(); }
        row.with_animation("working-line-in", Animation::new(WORKING_FADE).with_easing(motion::ease_out),
            |el, t| el.opacity(t).top(px(6. * (1. - t)))).into_any_element()
    }

    pub(super) fn jump_buttons(&self) -> JumpButtons {
        let active = self.follow.own_message.is_some() || self.follow.waiting_for_message;
        let target = self.previous_own_message().is_some();
        JumpButtons {
            own: active || target || self.has_older,
            own_disabled: self.follow.waiting_for_message || !target && (!self.has_older || self.loading || self.replace_on_history),
            latest: active || self.follow_detached(),
        }
    }

    fn render_jump_pill(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Com o marcador de mensagens na tela, os dois botões ficam nele; sem ele, Minhas mensagens não aparece.
        if self.rail_shown() || !self.jump_buttons().latest { return None; }
        let wrap = div().flex_shrink_0().w_full().py_2().flex().flex_wrap().gap_2().justify_center()
            .child(floating_material(floating_pill("jump-latest", theme::border_strong(), cx).pl(px(11.))
                .icon(Icon::new(IconName::ArrowDown).size(px(13.)).text_color(theme::faint())).label(tr("latest"))
                .on_click(cx.listener(|this, _, _, cx| this.follow_engage(cx))), 15.));
        Some(jump_fade(wrap, "jump-latest-in", cx))
    }

    fn render_tool(&mut self, tool: Tool, row: &str, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(card) = self.render_agent_card(tool, cx) { return card; }
        match appearance::get().tool_look {
            appearance::ToolLook::Chips => return self.render_single_chip(tool, row, cx),
            appearance::ToolLook::Terminal => return self.render_terminal_tool(tool, row, cx),
            appearance::ToolLook::ClaudeDesktop => return self.render_desktop_tool(tool, row, cx),
            appearance::ToolLook::Steps => return self.render_steps_group(row, &[tool], window, cx),
            appearance::ToolLook::Classic | appearance::ToolLook::Tree => {}
        }
        let call = &self.chat.events[tool.call];
        let key = call.id.clone();
        let name = call.tool_name.clone().unwrap_or_else(|| tr("tool"));
        let summary = conversation::summarize_input(call.tool_name.as_deref(), call.tool_input.as_ref());
        let (status, status_color) = self.tool_status(tool);
        let error = tool.result.is_some_and(|i| self.chat.events[i].is_error == Some(true));
        let open = self.expanded.contains(&key);
        // Edição pronta mostra "+5 −2" no lugar do "pronto"; rodando ou com erro, o estado vale mais.
        let edit_totals = (!error && tool.result.is_some()).then(|| edits::totals(call)).flatten();
        let toggle_key = key.clone();
        let header = self.disclosure(&key, open)
            .accessibility_label(format!("{name}: {summary}. {status}"))
            .child(div().flex_shrink_0().font_weight(FontWeight::SEMIBOLD).text_color(if error { theme::warning() } else { theme::text() }).child(name))
            .child(div().flex_1().min_w_0().truncate().text_color(theme::muted()).child(summary))
            .map(|el| match edit_totals {
                Some(totals) => el.child(totals),
                None => el.child(div().flex_shrink_0().max_w(px(320.)).truncate().text_color(status_color).child(status)),
            })
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(toggle_key.clone(), cx)));
        let body = open.then(|| self.tool_body(tool, row, cx).pl_6());
        div().flex().flex_col().child(header).children(body).into_any_element()
    }

    /// Entrada e resultado da chamada aberta; o mesmo conteúdo no Clássico e nos Chips.
    fn tool_body(&mut self, tool: Tool, row: &str, cx: &mut Context<Self>) -> Div {
        let call = &self.chat.events[tool.call];
        let shown_outside = appearance::get().tool_look == appearance::ToolLook::Terminal && sends_files(call);
        self.tool_body_inner(tool, row, shown_outside, cx)
    }

    pub(super) fn tool_body_inner(&mut self, tool: Tool, row: &str, refs_shown_outside: bool, cx: &mut Context<Self>) -> Div {
        let key = self.chat.events[tool.call].id.clone();
        // Ferramenta de memória que se lê vira cartão; a vista crua fica a um clique, com a volta para o cartão.
        let back_to_card = match self.memory_reading(tool) {
            Some(card) if !self.expanded.contains(&memory_card::raw_key(row, &key)) => return self.render_memory_card(tool, row, card, cx),
            Some(_) => Some(self.memory_card_link(row, &key, cx)),
            None => None,
        };
        let call = &self.chat.events[tool.call];
        let error = tool.result.is_some_and(|i| self.chat.events[i].is_error == Some(true));
        let input_key = format!("{key}:input");
        let input = self.prepared_detail(&input_key, || conversation::pretty_input(call.tool_input.as_ref()));
        // Edição de arquivo mostra o diff no lugar da entrada crua; o resultado só aparece se falhou.
        let result = tool.result.map(|i| &self.chat.events[i]);
        let diff = edits::card(call, result, cx);
        let has_diff = diff.is_some();
        let mut body = div().flex().flex_col().gap_2().pt_1().pb_2().children(back_to_card);
        // O arquivo que a ferramenta leu ou mandou: omite aqui quando o bloco pai já o mostrou fora do corpo.
        let refs = if refs_shown_outside { Vec::new() } else { tool_file_refs(call) };
        let look = appearance::get().tool_look;
        if !refs.is_empty() {
            let ts = result.and_then(|result| result.ts).or(call.ts);
            let refs = self.render_refs(&format!("{row}-read"), refs, ts, cx);
            body = body.child(terminal_look::tool_body_control(look, &format!("{key}:files"), refs));
        }
        if let Some(diff) = diff { body = body.child(terminal_look::tool_body_control(look, &format!("{key}:diff"), diff)); }
        else if matches!(input, Prepared::Detail { total, .. } if total > 0) {
            body = body.child(self.detail(row, &input_key, input, tr("tool_input"), tr("copy_input"), false, cx));
        }
        match tool.result {
            Some(_) if has_diff && !error => body,
            Some(i) => {
                let result_key = format!("{key}:result");
                let code = self.chat.events[i].result.as_deref().and_then(desktop_look::exit_code_line);
                let result = self.prepared_detail(&result_key, || self.chat.events[i].result.clone().unwrap_or_default());
                body.children(code)
                    .child(self.detail(row, &result_key, result, tr("tool_output"), tr("copy_result"), error, cx))
            }
            None => body.child(div().text_sm().text_color(theme::muted()).child(self.tool_status(tool).0)),
        }
    }

    /// Linhas do resultado aparado, contadas no `prepare_tools`; faltando, conta aqui sem guardar.
    fn result_lines(&self, result: &ChatEvent) -> usize {
        match self.prepared.get(&format!("{}:lines", result.id)) {
            Some(Prepared::Lines(lines)) => *lines,
            _ => count_lines(result),
        }
    }

    /// Detalhe aberto preparado no `prepare_tools`; faltando, monta aqui sem guardar.
    fn prepared_detail(&self, key: &str, full: impl FnOnce() -> String) -> Prepared {
        match self.prepared.get(key) {
            Some(detail @ Prepared::Detail { .. }) => detail.clone(),
            _ => prepare_detail(full()),
        }
    }

    /// Contar, cortar e cercar uma saída grande pesa: faz uma vez por mudança do chat ou abertura de detalhe,
    /// nunca no desenho. Só insere o que falta.
    fn prepare_tools(&mut self) { self.prepare_tools_from(0); }

    fn prepare_tools_from(&mut self, from: usize) {
        let (events, prepared, expanded) = (&self.chat.events, &mut self.prepared, &self.expanded);
        let mut tools = Vec::new();
        let mut orphans = Vec::new();
        for item in &self.conversation.items[from..] {
            match item {
                Item::Tool(tool) => tools.push(*tool),
                Item::Agents { tools: batch, .. } => tools.extend(batch),
                // O raciocínio que a Árvore põe no grupo não tem entrada nem resultado a preparar.
                Item::Group { tools: group, .. } => tools.extend(group.iter().copied().filter(|t| events[t.call].kind != "thinking")),
                Item::Orphan(i) => orphans.push(*i),
                Item::Event(_) | Item::Tasks { .. } => {}
            }
        }
        for tool in tools {
            let call = &events[tool.call];
            let memory = memory_card::memory_action(call.tool_name.as_deref());
            if let Some(result) = tool.result.map(|i| &events[i]) {
                prepared.entry(format!("{}:lines", result.id)).or_insert_with(|| Prepared::Lines(count_lines(result)));
                if memory == Some(memory_card::MemoryAction::Save) {
                    prepared.entry(memory_card::saved_key(&result.id)).or_insert_with(|| Prepared::Saved(memory_card::saved_revision(call, Some(result))));
                }
            }
            if !expanded.contains(&call.id) { continue; }
            prepared.entry(format!("{}:input", call.id)).or_insert_with(|| prepare_detail(conversation::pretty_input(call.tool_input.as_ref())));
            if let Some(result) = tool.result.map(|i| &events[i]) {
                prepared.entry(format!("{}:result", call.id)).or_insert_with(|| prepare_detail(result.result.clone().unwrap_or_default()));
                if memory.is_some() {
                    prepared.entry(memory_card::memory_key(&call.id))
                        .or_insert_with(|| Prepared::Memory(memory_card::MemoryCard::read(call, result).map(std::rc::Rc::new)));
                }
            }
        }
        for i in orphans {
            let event = &events[i];
            if expanded.contains(&event.id) {
                prepared.entry(format!("{}:result", event.id)).or_insert_with(|| prepare_detail(event.result.clone().unwrap_or_default()));
            }
        }
    }

    fn detail(&mut self, row: &str, key: &str, detail: Prepared, label: String, copy_label: String, error: bool, cx: &mut Context<Self>) -> AnyElement {
        let Prepared::Detail { fenced, total, clipped, full } = detail else { return div().into_any_element() };
        let view = self.text_view(key, row, fenced, cx);
        let note = clipped.then(|| tr("clipped").replace("{shown}", &DETAIL_MAX.to_string()).replace("{total}", &total.to_string()));
        div().flex().flex_col().gap_1()
            .child(div().flex().items_center().justify_between()
                .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(if error { theme::warning() } else { theme::muted() }).child(label))
                .child(terminal_look::tool_body_control(appearance::get().tool_look, &format!("copy-{key}"),
                    Button::new(SharedString::from(format!("copy-{key}"))).ghost().xsmall().icon(IconName::Copy).label(copy_label)
                        .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(full.to_string()))))))
            .child(TextView::new(&view).selectable(true).scrollable(false))
            .when_some(note, |el, note| el.child(div().text_xs().text_color(theme::muted()).child(note)))
            .into_any_element()
    }

    fn render_orphan(&mut self, index: usize, row: &str, cx: &mut Context<Self>) -> AnyElement {
        let event = &self.chat.events[index];
        let key = event.id.clone();
        let error = event.is_error == Some(true);
        let first = event.result.as_deref().unwrap_or("").lines().map(str::trim).find(|l| !l.is_empty()).map(|l| conversation::one_line(l, 96)).unwrap_or_default();
        let open = self.expanded.contains(&key);
        let toggle_key = key.clone();
        let header = self.disclosure(&key, open)
            .child(div().flex_shrink_0().font_weight(FontWeight::SEMIBOLD).text_color(if error { theme::warning() } else { theme::text() }).child(tr("tool_orphan")))
            .child(div().flex_1().min_w_0().truncate().text_color(theme::muted()).child(first))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(toggle_key.clone(), cx)));
        let result_key = format!("{key}:result");
        let detail = open.then(|| {
            let detail = self.prepared_detail(&result_key, || self.chat.events[index].result.clone().unwrap_or_default());
            self.detail(row, &result_key, detail, tr("tool_output"), tr("copy_result"), error, cx)
        });
        div().flex().flex_col().child(header)
            .when_some(detail, |el, detail| el.child(div().pl_6().pt_1().pb_2().child(detail)))
            .into_any_element()
    }

    fn render_group(&mut self, row: &str, tools: &[Tool], window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if steps_look::on() { return self.render_steps_group(row, tools, window, cx); }
        if conversation::has_visible_thinking(&self.chat.events, tools) {
            return self.render_capsule_group(row, tools, cx);
        }
        match appearance::get().tool_look {
            appearance::ToolLook::Chips => return self.render_chip_group(row, tools, cx),
            appearance::ToolLook::Tree => return self.render_tree_group(row, tools, cx),
            appearance::ToolLook::Terminal => return self.render_terminal_group(row, tools, cx),
            appearance::ToolLook::ClaudeDesktop => return self.render_desktop_group(row, tools, cx),
            appearance::ToolLook::Classic | appearance::ToolLook::Steps => {}
        }
        let events = &self.chat.events;
        let names: Vec<String> = tools.iter().map(|t| events[t.call].tool_name.clone().unwrap_or_else(|| tr("tool"))).collect();
        let mut distinct = names.clone();
        distinct.dedup();
        let label = if distinct.len() == 1 { format!("{} · {}", names[0], tools.len()) } else { tr("tools_count").replace("{n}", &tools.len().to_string()) };
        let summary = if distinct.len() == 1 {
            tools.last().map(|t| conversation::summarize_input(events[t.call].tool_name.as_deref(), events[t.call].tool_input.as_ref())).unwrap_or_default()
        } else { conversation::one_line(&distinct.join(", "), 96) };
        // O Agent cujo subagente falhou conta como erro, como no cartão dele.
        let errors = tools.iter().filter(|t| t.result.is_some_and(|i| events[i].is_error == Some(true)) || self.agent_failed(t.call)).count();
        let running = tools.iter().any(|t| t.result.is_none() && self.running(t.call));
        let (status, color) = if errors > 0 { (tr("tools_errors").replace("{n}", &errors.to_string()), theme::warning()) }
            else if running { (tr("tool_running"), theme::accent()) }
            else { (String::new(), theme::muted()) };
        let open = self.expanded.contains(row);
        let toggle_key = row.to_owned();
        let header = self.disclosure(row, open)
            .accessibility_label(format!("{label}: {summary}. {status}"))
            .child(div().flex_shrink_0().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(label))
            .child(div().flex_1().min_w_0().truncate().text_color(theme::muted()).child(summary))
            .child(div().flex_shrink_0().text_color(color).child(status))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(toggle_key.clone(), cx)));
        let children: Vec<AnyElement> = if open { tools.iter().map(|&tool| self.render_tool(tool, row, window, cx)).collect() } else { Vec::new() };
        div().flex().flex_col().child(header)
            .when(open, |el| el.child(div().flex().flex_col().pl_5().children(children)))
            .into_any_element()
    }

    fn render_live_thinking(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let start = self.chat.live_thinking.char_indices().rev().nth(LIVE_THINKING_TAIL).map(|(i, _)| i).unwrap_or(0);
        let tail = self.chat.live_thinking[start..].to_owned();
        self.render_live_capsule(&tail, cx)
    }

    fn sync_ask_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fingerprint = self.chat.ask.as_ref().map(|ask| ask.fingerprint.clone()).unwrap_or_default();
        if fingerprint == self.ask_form.fingerprint { return; }
        let mut form = AskForm { fingerprint, ..Default::default() };
        if let Some(ask) = &self.chat.ask {
            let draft = self.ask_drafts.get(&draft_key(ask)).filter(|d| d.picks.len() == ask.payload.questions.len()).cloned();
            for item in &ask.payload.questions {
                form.picks.push(Pick::Empty);
                form.typing.push(item.options.is_empty());
                let secret = item.is_secret;
                let input = questions::new_input(secret, window, cx);
                let (index, fp) = (form.inputs.len(), form.fingerprint.clone());
                // `set_value` não emite mudança: o texto volta sem marcar a pergunta como escrita.
                if let Some(text) = draft.as_ref().map(|d| d.texts[index].clone()).filter(|t| !t.is_empty()) {
                    match &input {
                        AnyInputState::Input(input) => input.update(cx, |input, cx| input.set_value(text, window, cx)),
                        AnyInputState::Textarea(input) => input.update(cx, |input, cx| input.set_value(text, window, cx)),
                        _ => unreachable!("a resposta é um campo simples ou multilinha"),
                    }
                }
                // O botão Enviar depende do texto: cada edição redesenha o cartão.
                let changed = match &input {
                    AnyInputState::Input(input) => cx.subscribe(input, move |this, _, event: &InputEvent, cx| this.edit_ask_input(&fp, index, event, cx)),
                    AnyInputState::Textarea(input) => cx.subscribe(input, move |this, _, event: &InputEvent, cx| this.edit_ask_input(&fp, index, event, cx)),
                    _ => unreachable!("a resposta é um campo simples ou multilinha"),
                };
                form._changes.push(changed);
                form.inputs.push(input);
            }
            if let Some(draft) = draft { (form.picks, form.typing, form.tab) = (draft.picks, draft.typing, draft.tab); }
        }
        self.ask_form = form;
    }

    fn save_ask_draft(&mut self, cx: &Context<Self>) {
        let Some(ask) = self.chat.ask.as_ref().filter(|ask| ask.fingerprint == self.ask_form.fingerprint) else { return };
        // Segredo não fica guardado: volta vazio e a pessoa digita de novo.
        let texts = ask.payload.questions.iter().zip(&self.ask_form.inputs)
            .map(|(item, input)| if item.is_secret { String::new() } else { input.value(cx).to_string() }).collect();
        let draft = AskDraft { picks: self.ask_form.picks.clone(), typing: self.ask_form.typing.clone(), texts, tab: self.ask_form.tab };
        self.ask_drafts.insert(draft_key(ask), draft);
    }

    fn set_ask_tab(&mut self, form: &questions::FormRef, fingerprint: &str, tab: usize, cx: &mut Context<Self>) {
        let state = self.form_mut(form);
        if state.fingerprint != fingerprint { return; }
        state.tab = tab;
        if *form == questions::FormRef::Selected { self.save_ask_draft(cx); }
        cx.notify();
    }

    fn edit_ask_input(&mut self, fingerprint: &str, index: usize, event: &InputEvent, cx: &mut Context<Self>) {
        if self.ask_form.fingerprint != fingerprint { return; }
        if matches!(event, InputEvent::Change) && let Some(typing) = self.ask_form.typing.get_mut(index) {
            *typing = true;
            self.save_ask_draft(cx);
        }
        cx.notify();
    }

    /// O campo livre com o nome da opção escolhida e o foco: o resto da resposta é o que a opção pediu para escrever.
    /// O que já estava escrito fica depois do nome.
    #[allow(clippy::too_many_arguments)]
    fn ask_write_from_option(&mut self, form: &questions::FormRef, fingerprint: &str, index: usize, prefix: String, others: &[String], window: &mut Window, cx: &mut Context<Self>) {
        let state = self.form(form);
        if state.fingerprint != fingerprint { return; }
        let Some(input) = state.inputs.get(index).cloned() else { return };
        match &input {
            AnyInputState::Input(state) => state.update(cx, |s, cx| {
                if let Some(text) = interaction::text_from_option(&s.value(), &prefix, others) { s.set_value(text, window, cx); }
                s.focus(window, cx);
            }),
            AnyInputState::Textarea(state) => state.update(cx, |s, cx| {
                if let Some(text) = interaction::text_from_option(&s.value(), &prefix, others) { s.set_value(text, window, cx); }
                s.focus(window, cx);
            }),
            _ => {}
        }
        self.set_pick(form, fingerprint, index, None, true, cx);
    }

    /// Texto que entrou no campo sem digitação (ditado): conta como resposta escrita, como `edit_ask_input`.
    fn mark_ask_input_written(&mut self, field: &AnyInputState, cx: &mut Context<Self>) {
        let Some(index) = self.ask_form.inputs.iter().position(|input| input == field) else { return; };
        if let Some(typing) = self.ask_form.typing.get_mut(index) { *typing = true; }
        self.save_ask_draft(cx);
        cx.notify();
    }

    fn set_pick(&mut self, form: &questions::FormRef, fingerprint: &str, index: usize, pick: Option<Pick>, typing: bool, cx: &mut Context<Self>) {
        let state = self.form_mut(form);
        if state.fingerprint != fingerprint || index >= state.picks.len() { return; }
        if let Some(pick) = pick { state.picks[index] = pick; }
        state.typing[index] = typing;
        if *form == questions::FormRef::Selected { self.save_ask_draft(cx); }
        cx.notify();
    }

    /// O cartão de cima do compositor; encaixada no painel, a pergunta é desenhada por `ask_form_view`.
    fn render_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.sync_ask_form(window, cx);
        let ask = self.chat.ask.clone()?;
        // Minimizada, a pergunta vira a pílula logo acima do compositor: a conversa fica livre para reler o contexto, e
        // o clique a traz de volta na mesma aba, com as escolhas feitas.
        if self.ask_form.minimized {
            let total = ask.payload.questions.len();
            let pill = questions::reopen_pill(self.ask_form.tab, total, cx).on_click(cx.listener(|this, _, _, cx| {
                this.ask_form.minimized = false;
                this.redraw(panes::Area::Conversation, cx);
                cx.notify();
            }));
            return Some(in_column_with(div().flex().justify_center().child(pill).into_any_element(), true).py_2().into_any_element());
        }
        // A lista cede espaço para o campo e as ações quando a janela é baixa.
        let options_max = (f32::from(window.viewport_size().height) - 680.).clamp(64., 190.);
        let parts = self.ask_parts(&ask, &questions::FormRef::Selected, &questions::AnswerTarget::Selected, options_max, window, cx);
        Some(in_column_with(questions::card(parts.progress, parts.tabs, parts.body, parts.footer,
            // O `py_2` do `in_column` abaixo fica fora do cartão, dentro da área.
            &self.ask_form.body_scroll, self.question_space_height(true, window) - 16.,
            cx.listener(|this, _, window, cx| {
                this.ask_form.minimized = true;
                // O campo sai da árvore ao recolher: o foco volta para um controle que continua visível.
                this.composer.update(cx, |input, cx| input.focus(window, cx));
                // Reaberta com a conversa rolada, a pergunta pode ir ao painel: quem decide é o desenho da conversa.
                this.redraw(panes::Area::Conversation, cx);
                cx.notify();
            })), true).py_2().into_any_element())
    }

    /// Abas, corpo e ações de uma pergunta, com o estado em `form` e a resposta indo para `target`.
    fn ask_parts(&mut self, ask: &Ask, form: &questions::FormRef, target: &questions::AnswerTarget, options_max: f32, window: &mut Window, cx: &mut Context<Self>) -> questions::AskParts {
        use questions::{AnswerTarget, FormRef};
        let busy = match target {
            AnswerTarget::Selected => self.selected_key().is_some_and(|key| self.flight.busy(&key)),
            AnswerTarget::Member { .. } => self.member_ask(form).is_none_or(questions::MemberAsk::busy),
        };
        let fingerprint = ask.fingerprint.clone();
        let total = ask.payload.questions.len();
        // Várias perguntas: uma por aba, com marca nas respondidas; uma só dispensa a faixa.
        let tab = self.form(form).tab.min(total.saturating_sub(1));
        let picks = self.ask_picks(form, cx);
        let tabs = (total > 1).then(|| {
            let tabs = ask.payload.questions.iter().enumerate().map(|(qi, item)| {
                let done = picks.get(qi).is_some_and(|pick| interaction::answer(ask, item, pick).is_some());
                let label = if item.header.is_empty() { tr("ask_tab").replace("{n}", &(qi + 1).to_string()) } else { item.header.clone() };
                let tab = if label.contains("://") {
                    Tab::new().aria_label(label.clone()).child(questions::linked_text(&label, &format!("tab-{qi}")))
                } else { Tab::new().label(label) };
                tab.when(done, |tab| tab.prefix(chrome::small_icon(IconName::Check, 12., theme::success())))
            }).collect::<Vec<_>>();
            let (fp, form) = (fingerprint.clone(), form.clone());
            TabBar::new("ask-tabs").underline().small().selected_index(tab).children(tabs)
                .on_click(cx.listener(move |this, index: &usize, _, cx| {
                    this.set_ask_tab(&form, &fp, *index, cx);
                }))
        });
        let scroll_key = format!("{fingerprint}#{tab}");
        let scroll = match form {
            FormRef::Selected => &mut self.ask_scroll,
            FormRef::Member(key) => &mut self.member_asks.entry(key.clone()).or_default().options_scroll,
        };
        let reset = scroll.0 != scroll_key;
        if reset { *scroll = (scroll_key, ScrollHandle::new()); }
        let options_scroll = scroll.1.clone();
        if reset { self.form_mut(form).body_scroll = ScrollHandle::new(); }
        // No modo noite a pergunta segue sozinha: quanto falta vem antes dela.
        let member = match target {
            AnswerTarget::Selected => self.selected.as_ref().map(|s| (self.open_server(), s.name.clone())),
            AnswerTarget::Member { server, name, .. } => Some((server.clone(), name.clone())),
        };
        let area = if matches!(target, AnswerTarget::Member { .. }) || self.question_docked(window) { panes::Area::Side } else { panes::Area::Bottom };
        let countdown = member.and_then(|(server, name)| self.night_countdown(&server, &name, &fingerprint, area, window, cx));
        let mut body = div().flex().flex_col().gap_3().children(countdown);
        for (qi, item) in ask.payload.questions.iter().enumerate().filter(|(qi, _)| *qi == tab) {
            let state = self.form(form);
            let pick = state.picks.get(qi).cloned().unwrap_or(Pick::Empty);
            let typing = state.typing.get(qi) == Some(&true);
            let input = ask.allows_text(item).then(|| state.inputs.get(qi).cloned()).flatten();
            let chosen = |i: usize| !typing && matches!(&pick, Pick::Options(list) if list.contains(&i));
            let others: std::rc::Rc<[String]> = item.options.iter().filter(|o| interaction::asks_for_text(o)).map(interaction::text_prefix).collect();
            let mut options = div().flex().flex_col().gap_0p5();
            for (oi, option) in item.options.iter().enumerate() {
                let (fp, current, entry, form, others) = (fingerprint.clone(), pick.clone(), item.clone(), form.clone(), others.clone());
                // Opção que pede o complemento escrito ("Canal (digite qual)"): o campo livre recebe o nome dela e o foco.
                let write = (!item.multi_select && ask.allows_text(item) && interaction::asks_for_text(option)).then(|| interaction::text_prefix(option));
                let key = match &form { FormRef::Selected => "selected", FormRef::Member(key) => key.as_str() };
                let press = questions::OptionPress::new(&format!("form-{key}-{qi}-{oi}"), window, cx);
                let on_pick = cx.listener(move |this, _: &bool, window, cx| {
                    let next = interaction::toggle(&entry, &current, oi);
                    this.set_pick(&form, &fp, qi, Some(next), false, cx);
                    if let Some(prefix) = write.clone() { this.ask_write_from_option(&form, &fp, qi, prefix, &others, window, cx); }
                });
                let id = SharedString::from(format!("ask-{qi}-{oi}"));
                options = options.child(if item.multi_select {
                    ask_option(press.track(Checkbox::new(id)).accessibility_label(option.label.clone()).checked(chosen(oi)).disabled(busy).on_click(press.guard(on_pick)), option, chosen(oi), busy).into_any_element()
                } else {
                    ask_option(press.track(Radio::new(id)).accessibility_label(option.label.clone()).checked(chosen(oi)).disabled(busy).on_click(press.guard(on_pick)), option, chosen(oi), busy).into_any_element()
                });
            }
            let mut escapes = div().flex().flex_wrap().gap_2();
            if ask.allows_chat() {
                let (fp, form) = (fingerprint.clone(), form.clone());
                escapes = escapes.child(Button::new(SharedString::from(format!("ask-chat-{qi}"))).xsmall().ghost().toggled(!typing && pick == Pick::Chat).disabled(busy)
                    .label(tr("ask_chat")).on_click(cx.listener(move |this, _, _, cx| this.set_pick(&form, &fp, qi, Some(Pick::Chat), false, cx))));
            }
            // O ditado do compositor só escreve no formulário da sessão aberta.
            let dictation = *form == FormRef::Selected;
            body = body.child(div().flex().flex_col().gap_2()
                .when(total == 1 && !item.header.is_empty(), |el| el.child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme::muted())
                    .child(questions::question_text(&item.header, &format!("header-{qi}")))))
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(questions::color_text(&item.question, &format!("q-{qi}"))))
                .when(item.multi_select, |el| el.child(div().text_xs().text_color(theme::muted()).child(tr("ask_multi"))))
                .when(!item.options.is_empty(), |el| el.child(scrolled("ask-scroll", &options_scroll, options_max, options)))
                .when_some(input, |el, input| el.child(div().flex().flex_col().flex_shrink_0().gap_2().mt_1()
                    .child(div().text_xs().text_color(if typing { theme::accent() } else { theme::muted() })
                        .child(tr(if typing { "ask_written" } else { "ask_write" })))
                    // Microfone ao lado do campo: o ditado do compositor, com o texto caindo aqui.
                    .child(div().flex().items_start().gap_2()
                        .child(div().flex_1().min_w_0().child(questions::field(&input, busy)))
                        .when(dictation && !item.is_secret, |el| {
                            let (field, recording) = (input.clone(), self.dictating_into(&input));
                            el.child(Button::new(SharedString::from(format!("ask-mic-{qi}"))).small().ghost().disabled(busy)
                                .icon(if recording { IconName::Square } else { IconName::Mic }).toggled(recording)
                                .tooltip(tr(if recording { "ask_dictate_stop" } else { "ask_dictate" }))
                                .on_click(cx.listener(move |this, _, window, cx| this.toggle_field_dictation(field.clone(), window, cx))))
                        }))
                    .child(div().text_xs().text_color(theme::muted()).child(tr("ask_draft_kept")))))
                .when(item.is_secret, |el| el.child(div().text_xs().text_color(theme::muted()).child(tr("ask_secret"))))
                .child(escapes));
        }
        let ready = match target {
            AnswerTarget::Selected => self.answer_body(cx).is_some(),
            AnswerTarget::Member { .. } => interaction::answer_body(ask, &picks).is_some(),
        };
        type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
        let (cancel, send, sending): (Option<OnClick>, OnClick, bool) = match target {
            AnswerTarget::Selected => {
                // Cancelar sempre existe: pergunta assíncrona do Codex só se dispensa (Skip); as demais interrompem o turno.
                let (action, fp) = if ask.payload.is_async { (Action::Skip, fingerprint.clone()) } else { (Action::Cancel, String::new()) };
                let cancel = cx.listener(move |this, _: &ClickEvent, _, cx| this.act(action.clone(), fp.clone(), cx));
                let fp = fingerprint.clone();
                let send = cx.listener(move |this, _: &ClickEvent, _, cx| this.act(Action::Answer, fp.clone(), cx));
                let sending = busy && self.selected_key().and_then(|key| self.flight.running(&key).cloned()) == Some(Action::Answer);
                (Some(Box::new(cancel)), Box::new(send), sending)
            }
            // Interromper o turno de outra sessão não é da aba: ela só responde.
            AnswerTarget::Member { .. } => {
                let sending = self.member_ask(form).is_some_and(|m| m.sending);
                let (form, ask, target) = (form.clone(), ask.clone(), target.clone());
                let send = cx.listener(move |this, _: &ClickEvent, _, cx| this.answer_member(&form, &ask, &target, cx));
                (None, Box::new(send), sending)
            }
        };
        let completed = picks.iter().zip(&ask.payload.questions)
            .filter(|(pick, item)| interaction::answer(ask, item, pick).is_some()).count();
        let mut progress = tr("ask_progress").replace("{done}", &completed.to_string()).replace("{total}", &total.to_string());
        if ask.payload.more_after > 0 {
            progress = format!("{progress} · {}", tr_shared("askq_more_after", &[("n", &ask.payload.more_after.to_string())]));
        }
        let footer = ask_footer(ready)
            .when(tab > 0, |el| {
                let (fp, form) = (fingerprint.clone(), form.clone());
                el.child(Button::new("ask-previous").small().ghost().label(tr("ask_previous")).disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_ask_tab(&form, &fp, tab - 1, cx);
                    })))
            })
            .when_some(cancel, |el, cancel| el.child(Button::new("ask-cancel").small().ghost().label(tr("cancel")).disabled(busy).on_click(cancel)))
            .child(if tab + 1 < total {
                // Troca de aba só pelo botão ou pela faixa: pular sozinho no clique desorienta.
                let (fp, form) = (fingerprint.clone(), form.clone());
                Button::new("ask-next").small().primary().label(tr("ask_next")).disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_ask_tab(&form, &fp, tab + 1, cx)))
            } else {
                Button::new("ask-send").small().primary().label(tr(if sending { "sending" } else { "ask_send" })).disabled(busy || !ready)
                    .on_click(send)
            })
            .into_any_element();
        questions::AskParts { progress, tabs: tabs.map(IntoElement::into_any_element), body: body.into_any_element(), footer }
    }

    fn render_options(&mut self, busy: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.sync_plan_review(window, cx);
        self.ensure_company_inbox_poll(cx);
        if self.plan_review_available() { return self.render_plan_review_card(false, busy, window, cx); }
        let state = &self.chat.state;
        if state.claude_plan_pending.is_some() { return None; }
        if self.chat.ask.is_some() || state.state != "awaiting_input" { return None; }
        let (question, options) = (state.question.clone()?, state.options.clone().filter(|o| !o.is_empty())?);
        // Menu do AskUserQuestion no pane: quem responde é o card nativo (depois de enviar, este seletor piscava por cima).
        if self.chat.ask_pane() { return None; }
        let snapshot = select_snapshot(state);
        let multi = options.iter().any(|o| interaction::checkbox(o).is_some());
        let marked = options.iter().filter(|o| interaction::checkbox(o).is_some_and(|(on, _)| on)).count();
        let mut body = div().flex().flex_col().gap_2();
        body = body.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(questions::question_text(&question, "menu-question")));
        for (i, option) in options.iter().enumerate() {
            let label = match interaction::checkbox(option) { Some((_, rest)) if multi => rest.to_owned(), _ => option.clone() };
            let on = multi && interaction::checkbox(option).is_some_and(|(on, _)| on);
            let snap = snapshot.clone();
            let id = SharedString::from(format!("option-{i}"));
            let label = format!("{}. {label}", i + 1);
            // Marcar no terminal é um /select por toque; o envio das marcadas é outro botão.
            let press = questions::OptionPress::new(&id, window, cx);
            body = body.child(if multi {
                press.track(Checkbox::new(id)).accessibility_label(label.clone()).checked(on).disabled(busy)
                    .child(questions::question_text(&label, &format!("menu-option-{i}")))
                    .on_click(press.guard(cx.listener(move |this, _: &bool, _, cx| this.act(Action::Select(i + 1), snap.clone(), cx)))).into_any_element()
            } else {
                press.track(questions::menu_option(id, label, busy))
                    .on_click(press.guard(cx.listener(move |this, _, _, cx| this.act(Action::Select(i + 1), snap.clone(), cx)))).into_any_element()
            });
        }
        let snap = snapshot.clone();
        let footer = div().flex().items_center().gap_2().child(div().flex_1())
            .child(Button::new("option-cancel").ghost().label(tr("cancel")).disabled(busy)
                .on_click(cx.listener(|this, _, _, cx| this.act(Action::Cancel, String::new(), cx))))
            .when(multi, |el| el.child(Button::new("option-submit").primary().disabled(busy || marked == 0)
                .label(tr("options_submit").replace("{n}", &marked.to_string()))
                .on_click(cx.listener(move |this, _, _, cx| this.act(Action::Submit, snap.clone(), cx)))));
        Some(self.interaction_card(tr("options_title"), body.into_any_element(), footer.into_any_element()))
    }

    fn render_plan_bar(&mut self, busy: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, plan) = self.codex_plan()?;
        if self.plans_dismissed.contains(&id) || self.chat.ask.is_some() { return None; }
        let ready = self.chat.state.state == "idle" && self.pending_count() == 0;
        let dismiss = id.clone();
        Some(div().py_2().flex().items_center().gap_2().border_t_1().border_color(theme::border())
            .child(div().flex_1().min_w_0().text_sm().child(tr(if ready { "codex_plan_title" } else { "codex_plan_wait" })))
            .child(Button::new("plan-dismiss").small().ghost().label(tr("codex_plan_dismiss"))
                .on_click(cx.listener(move |this, _, _, cx| { this.plans_dismissed.insert(dismiss.clone()); cx.notify(); })))
            .child(Button::new("plan-implement").small().primary().label(tr("codex_plan_implement")).disabled(busy || !ready)
                .on_click(cx.listener(move |this, _, _, cx| this.act(Action::Implement, plan.clone(), cx))))
            .into_any_element())
    }

    fn interaction_card(&self, title: String, body: AnyElement, footer: AnyElement) -> AnyElement { interaction_card_view(title, body, footer) }

    /// `ts` é a hora da mensagem: só a que acabou de chegar abre a imagem com a revelação; a do histórico aparece direto.
    fn render_refs(&mut self, row: &str, refs: Vec<(Source, String, bool)>, ts: Option<f64>, cx: &mut Context<Self>) -> AnyElement {
        let key = self.selected_key();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.);
        let live = ts.is_some_and(|ts| now - ts < LIVE_REVEAL_WINDOW);
        let images: Vec<Source> = refs.iter().filter(|(_, _, image)| *image).map(|(source, _, _)| source.clone()).collect();
        let mut list = div().flex().flex_col().gap_2();
        let mut shown = 0;
        for (n, (source, name, image)) in refs.into_iter().enumerate() {
            let preview = if image {
                self.ensure_media(&source, live && !cx.reduce_motion());
                let slot = key.as_ref().map(|key| (key.clone(), source.clone()));
                // A animação da GPUI começa no primeiro desenho; o fim conta do mesmo ponto, não da chegada.
                let drawn = slot.as_ref().and_then(|slot| self.media_reveal.get_mut(slot)).map(|(_, drawn, _)| *drawn.get_or_insert_with(Instant::now));
                if drawn.is_some_and(|at| at.elapsed() >= REVEAL) && let Some((_, _, frames)) = slot.as_ref().and_then(|slot| self.media_reveal.remove(slot)) {
                    // A janela que está desenhando sai da lista do App durante o render: soltar depois, quando ela voltou.
                    cx.defer(move |cx| for frame in frames { cx.drop_image(frame, None); });
                }
                let revealing = slot.as_ref().and_then(|slot| self.media_reveal.get(slot)).map(|(_, _, frames)| frames.clone());
                let state = slot.as_ref().and_then(|slot| self.media.get(slot));
                let failed = matches!(state, Some(MediaState::Failed(_)));
                let thumb = match (state, revealing) {
                    (Some(MediaState::Image(picture)), Some(frames)) => {
                        let picture = picture.clone();
                        reveal_box().with_animation(SharedString::from(format!("thumb-reveal-{row}-{n}")), Animation::new(REVEAL).with_easing(ease_in_out),
                            move |el, t| reveal_layers(el, &picture, &frames, t)).into_any_element()
                    }
                    (Some(MediaState::Image(picture)), None) => div().max_w(px(320.)).max_h(px(240.)).rounded_md().overflow_hidden()
                        // O id guarda o quadro corrente: sem ele a GPUI não anima o GIF. Fora da tela não é desenhado e para.
                        .child(img(picture.clone()).max_w(px(320.)).max_h(px(240.)).object_fit(ObjectFit::Contain)
                            .id(SharedString::from(format!("thumb-image-{row}-{n}")))).into_any_element(),
                    // A falha não fica para sempre: o clique (ou Enter) busca de novo.
                    (Some(MediaState::Failed(reason)), _) => div().flex().items_center().gap_2().text_xs().text_color(theme::warning())
                        .child(tr("media_failed").replace("{name}", &name).replace("{reason}", reason))
                        .child(div().flex_shrink_0().text_color(theme::accent()).child(activity::web("file_card_retry"))).into_any_element(),
                    _ => loading_thumb(&format!("{row}-{n}"), cx.reduce_motion()),
                };
                // Focável para o Esc do visor devolver o foco aqui; Enter abre como o clique.
                let (open_key, sources, index, retry_source) = (key.clone(), images.clone(), shown, source.clone());
                shown += 1;
                Some(div().id(SharedString::from(format!("thumb-{row}-{n}"))).focusable().tab_stop(true).cursor_pointer()
                    .self_start().rounded_md().border_1().border_color(transparent_black())
                    .focus_visible(|el| el.border_color(theme::accent_focus()))
                    .when(failed, |el| el.role(Role::Button).aria_label(activity::web("file_card_retry")))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let Some(key) = open_key.clone() else { return };
                        if failed { this.retry_media(key, retry_source.clone(), cx); } else { this.open_gallery(key, retry_source.clone(), sources.clone(), index, window, cx); }
                    }))
                    .child(thumb))
            } else { None };
            let (open_source, open_name) = (source.clone(), name.clone());
            let player = crate::audio::is_audio(&name).then(|| {
                let (audio_key, play_source, play_name) = (format!("ref:{row}:{n}"), source.clone(), name.clone());
                self.audio_controls(&audio_key.clone(), move |this, cx| {
                    let (Some(api), Some(key)) = (this.session_api(), this.selected_key()) else { return };
                    let (uploads, source) = (this.uploads_for(&key), play_source.clone());
                    this.toggle_audio(audio_key.clone(), &play_name, async move {
                        uploads.fetch(&api, &key.name, &source).await.map_err(|error| Self::fetch_failure(&error))
                    }, cx);
                }, cx)
            });
            let (save_source, save_name) = (source.clone(), name.clone());
            let openable = composer::openable(&composer::safe_name(&name));
            if !image && player.is_none() {
                list = list.child(self.session_file_card(row, n, key.as_ref(), source, name, cx));
                continue;
            }
            let saved = key.as_ref().and_then(|key| match self.file_cards.get(&(key.clone(), source.clone())) {
                Some(FileCard::Saved(path)) => Some(path.clone()), _ => None });
            // Baixando: o progresso e o anel que cancela ficam no lugar de Abrir e Salvar, como no cartão de arquivo.
            let progress = key.as_ref().and_then(|key| match self.file_cards.get(&(key.clone(), source.clone())) {
                Some(FileCard::Downloading { done, total }) => Some((key.clone(), *done, *total)), _ => None })
                .map(|(card_key, done, total)| {
                    let card = (card_key, source.clone());
                    (downloading_label(done, total), cancel_ring(&format!("{row}-{n}"), done, total, cx.reduce_motion(),
                        cx.listener(move |this, _, _, cx| this.cancel_download(card.clone(), cx))))
                });
            list = list.child(div().flex().flex_col().gap_1()
                .when_some(preview, |el, preview| el.child(preview))
                .when_some(player, |el, player| el.child(player))
                .child(div().flex().items_center().gap_2().text_sm()
                    .child(div().flex_1().min_w_0().truncate().text_color(theme::muted()).child(name))
                    .map(|el| match progress {
                        Some((label, ring)) => el.child(div().id(SharedString::from(format!("download-state-{row}-{n}"))).flex_shrink_0()
                            .text_xs().text_color(theme::muted()).role(Role::Status).child(label)).child(ring),
                        None => el
                            .when(openable, |el| el.child(Button::new(SharedString::from(format!("open-{row}-{n}"))).ghost().xsmall().label(tr("open"))
                                .on_click(cx.listener(move |this, _, _, cx| this.keep_file(open_source.clone(), open_name.clone(), true, cx)))))
                            .when_some(saved, |el, path| el.child(reveal_button(&format!("{row}-{n}"), path)))
                            .child(Button::new(SharedString::from(format!("save-{row}-{n}"))).ghost().xsmall().label(tr("save"))
                                .on_click(cx.listener(move |this, _, _, cx| this.keep_file(save_source.clone(), save_name.clone(), false, cx)))),
                    })));
        }
        list.into_any_element()
    }

    /// Cartão de arquivo sem prévia, com Abrir, Baixar (e, baixado, Mostrar na pasta) e o estado do último pedido. O
    /// mesmo na conversa e no painel de arquivos: os dois leem o estado pela sessão e pela origem do arquivo.
    pub(super) fn session_file_card(&self, row: &str, n: usize, key: Option<&SessionKey>, source: Source, name: String, cx: &mut Context<Self>) -> AnyElement {
        let state = key.and_then(|key| self.file_cards.get(&(key.clone(), source.clone()))).cloned();
        let openable = composer::openable(&composer::safe_name(&name));
        let page = key.cloned().filter(|key| self.page_openable(Some(key), &source, &name)).map(|page_key| {
            let page_source = source.clone();
            Box::new(cx.listener(move |this, _, _, cx| this.open_html_page(page_key.clone(), page_source.clone(), cx))) as Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>
        });
        // Vídeo toca no app, no visor da conversa aberto nele; Abrir segue entregando ao player do sistema.
        let play = key.cloned().filter(|_| crate::audio::is_video(&name)).map(|play_key| {
            let play_source = source.clone();
            Box::new(cx.listener(move |this, _, window, cx| this.open_gallery(play_key.clone(), play_source.clone(), vec![play_source.clone()], 0, window, cx))) as Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>
        });
        let (open_source, open_name) = (source.clone(), name.clone());
        let save_name = name.clone();
        let cancel_card = key.map(|key| (key.clone(), source.clone()));
        // O anexo do Assistente não é da conversa aberta: Abrir e Baixar vão pela chave dele; o resto, pela conversa aberta
        // na hora do clique.
        let target = key.filter(|key| **key == assistant::assistant_key()).cloned();
        let save_target = target.clone();
        let still = cx.reduce_motion();
        file_card(row, n, &name, state, openable, page, play,
            cx.listener(move |this, _, _, cx| if let Some(key) = target.clone().or_else(|| this.selected_key()) {
                this.keep_file_for(key, open_source.clone(), open_name.clone(), true, cx);
            }),
            cx.listener(move |this, _, _, cx| if let Some(key) = save_target.clone().or_else(|| this.selected_key()) {
                this.keep_file_for(key, source.clone(), save_name.clone(), false, cx);
            }),
            cx.listener(move |this, _, _, cx| if let Some(card) = cancel_card.clone() { this.cancel_download(card, cx); }),
            still)
    }

    /// Miniaturas da bolha do usuário (`.thumb-row` do `UserBubble` web): 96 px, 80 quando há várias. Abrir e salvar
    /// ficam no visor, que o clique abre.
    /// `key`: de quem são os anexos, a conversa aberta ou o Assistente.
    fn render_thumbs(&mut self, row: &str, key: Option<SessionKey>, images: Vec<Source>, cx: &mut Context<Self>) -> Option<AnyElement> {
        if images.is_empty() { return None; }
        let api = key.as_ref().and_then(|key| self.files_api(key));
        let side = px(if images.len() > 1 { 80. } else { 96. });
        let label = activity::web("anexos_ver_original");
        let mut tiles = Vec::new();
        for (n, source) in images.iter().enumerate() {
            if let (Some(api), Some(key)) = (&api, &key) { self.ensure_media_for(api, key, source, false); }
            let state = key.as_ref().and_then(|key| self.media.get(&(key.clone(), source.clone())));
            let failed = matches!(state, Some(MediaState::Failed(_)));
            let inner = match state {
                // O id guarda o quadro corrente: sem ele a GPUI não anima o GIF.
                Some(MediaState::Image(picture)) => img(picture.clone()).size_full().object_fit(ObjectFit::Cover)
                    .id(SharedString::from(format!("thumb-image-{row}-{n}"))).into_any_element(),
                // O clique na falha busca de novo, em vez de abrir o visor sem imagem.
                Some(MediaState::Failed(reason)) => div().size_full().p_1().overflow_hidden().flex().flex_col().gap_1().text_size(px(10.))
                    .child(div().text_color(theme::warning()).child(reason.clone()))
                    .child(div().text_color(theme::accent()).child(activity::web("file_card_retry"))).into_any_element(),
                _ => div().into_any_element(),
            };
            let (open_key, sources, retry_source) = (key.clone(), images.clone(), source.clone());
            let label = if failed { activity::web("file_card_retry") } else { label.clone() };
            tiles.push(div().id(SharedString::from(format!("thumb-{row}-{n}"))).focusable().tab_stop(true).cursor_pointer()
                .role(Role::Button).aria_label(label)
                .size(side).flex_shrink_0().rounded_md().overflow_hidden().bg(theme::raised()).border_1().border_color(theme::border())
                .focus_visible(|el| el.border_color(theme::accent_focus()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let Some(key) = open_key.clone() else { return };
                    if failed { this.retry_media(key, retry_source.clone(), cx); } else { this.open_gallery(key, retry_source.clone(), sources.clone(), n, window, cx); }
                }))
                .child(inner));
        }
        Some(div().flex().flex_wrap().gap_1().children(tiles).into_any_element())
    }

    /// Chip "de: X" do recado (`.peer-head` do `UserBubble` web): leva ao chat do remetente quando ele está na lista;
    /// recado do painel não tem sessão para abrir.
    fn peer_head(&self, row: &str, peer: cards::PeerMessage, cx: &mut Context<Self>) -> AnyElement {
        let name = HashMap::from([("n".to_owned(), peer.from.clone())]);
        let key = match peer.scope { cards::PeerScope::Peer => "board_peer_de", cards::PeerScope::Group => "board_peer_grupo", cards::PeerScope::Panel => "board_peer_painel", cards::PeerScope::External => "board_peer_fora" };
        let label = crate::i18n::tr_web(key, &name).unwrap_or_else(|| peer.from.clone());
        // O remetente é da máquina da conversa aberta, não da ativa.
        let server = self.open_server();
        let target = Some(sidebar::Target::new(&server, &peer.from)).filter(|target| peer.scope != cards::PeerScope::Panel && self.target_session(target).is_some());
        let subagent = target.as_ref().and_then(|target| self.target_session(target)).is_some_and(SessionInfo::is_subagent);
        let chip = div().id(SharedString::from(format!("peer-{row}"))).text_xs().font_weight(FontWeight::SEMIBOLD).text_color(peer_tint(peer.scope));
        let chip = match target {
            Some(target) => {
                let open = crate::i18n::tr_web("user_abrir_chat_de", &name).unwrap_or_default();
                chip.child(format!("{label} ›")).cursor_pointer().focusable().tab_stop(true).role(Role::Button).aria_label(open.clone())
                    .hover(|el| el.underline()).focus_visible(|el| el.underline())
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(open.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, _, window, cx| if subagent { this.open_subagent(&target, window, cx); } else { this.select_target(&target, window, cx); }))
            }
            None => chip.child(label),
        };
        div().flex().flex_wrap().items_center().gap(px(6.)).child(chip)
            .when_some(peer.canal, |el, canal| el.child(div().px(px(7.)).py(px(1.)).rounded_full().bg(theme::raised())
                .text_size(px(9.5)).font_weight(FontWeight::BOLD).text_color(theme::muted()).child(canal.to_uppercase())))
            .into_any_element()
    }

    /// O envio em voo de `key` já aparece na fila ou na conversa com o arquivo `path`.
    fn sending_shows(&self, key: &SessionKey, path: &str) -> bool {
        self.delivery.pending(key) && self.selected_key().as_ref() == Some(key)
            && (self.chat.queue_panel().entries.iter().any(|entry| entry.text.contains(path))
                || self.chat.events.iter().rev().take(20).any(|e| e.kind == "user_msg" && e.text.as_deref().is_some_and(|text| text.contains(path))))
    }

    fn render_attachments(&self, key: &SessionKey, cx: &mut Context<Self>) -> Option<AnyElement> {
        // O que a fila ou a conversa já mostra sai daqui antes da resposta do envio; se ele falhar, volta.
        let list: Vec<_> = self.attachments.get(key)?.iter()
            .filter(|a| !matches!(&a.state, AttachState::Uploaded(up) if self.sending_shows(key, &up.path))).collect();
        if list.is_empty() { return None; }
        let busy = self.uploading.contains_key(key);
        // O visor recebe só as imagens, na ordem da faixa: as setas dele passam de uma para a outra.
        let images: Vec<(u64, Source)> = list.iter().filter(|a| a.image.is_some())
            .map(|a| (a.id, Source::Memory(a.name.clone(), crate::api::Shared(a.bytes.clone())))).collect();
        let tiles = list.iter().map(|attachment| {
            let id = attachment.id;
            let (status, color) = match &attachment.state {
                AttachState::Waiting => (if busy { tr("attach_waiting") } else { String::new() }, theme::muted()),
                AttachState::Uploading => (match attachment.sent.and_then(|(sent, total)| api::download::percent(sent, Some(total))) {
                    Some(pct) => tr("attach_uploading_pct").replace("{pct}", &pct.to_string()),
                    None => tr("attach_uploading"),
                }, theme::accent()),
                AttachState::Uploaded(up) => match up.note {
                    Some(gap) => (gap.shown(), theme::warning()),
                    None => (tr("attach_uploaded"), theme::muted()),
                },
                AttachState::Failed(reason) => (reason.clone(), theme::warning()),
            };
            let gap = matches!(&attachment.state, AttachState::Uploaded(up) if up.note.is_some());
            // Miniatura de 56 como no web; o nome e o estado ficam na dica e na linha de baixo.
            let waiting = matches!(attachment.state, AttachState::Waiting) && busy;
            let failed = matches!(attachment.state, AttachState::Failed(_));
            let tile = div().relative().flex_shrink_0().size(px(56.)).rounded(px(12.)).bg(theme::inset()).border_1()
                .border_color(match &attachment.state { AttachState::Uploading => theme::accent(), AttachState::Failed(_) => theme::danger(), _ => theme::border() })
                .when(waiting, |el| el.opacity(0.45))
                .child(match attachment.image.clone() {
                    Some(picture) => {
                        let (key, sources) = (key.clone(), images.iter().map(|(_, s)| s.clone()).collect::<Vec<_>>());
                        let index = images.iter().position(|(n, _)| *n == id).unwrap_or(0);
                        div().id(SharedString::from(format!("attachment-view-{id}"))).size_full().rounded(px(11.)).overflow_hidden().cursor_pointer()
                            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tr("attach_view")).build(window, cx))
                            .on_click(cx.listener(move |this, _, window, cx| this.open_image(key.clone(), sources.clone(), index, window, cx)))
                            .child(img(picture).size_full().object_fit(ObjectFit::Cover)).into_any_element()
                    }
                    None => div().size_full().flex().flex_col().items_center().justify_center().gap_1().px_1()
                        .child(chrome::small_icon(IconName::File, 18., theme::muted()))
                        .child(div().w_full().text_center().truncate().font_family(crate::theme::MONO).text_size(px(9.)).text_color(theme::faint()).child(attachment.name.clone()))
                        .into_any_element(),
                })
                .child(div().absolute().top(px(-7.)).right(px(-7.)).child(Button::new(SharedString::from(format!("remove-attachment-{id}")))
                    .custom(ButtonCustomVariant::new(cx).color(theme::inset()).foreground(theme::muted()).hover(theme::raised()).active(theme::raised())).bg(theme::inset())
                    .icon(chrome::small_icon(IconName::Close, 12., theme::muted())).size(px(20.)).rounded_full().border_1().border_color(theme::border_strong())
                    .accessibility_label(tr("attach_remove").replace("{name}", &attachment.name)).tooltip(tr("attach_remove").replace("{name}", &attachment.name)).disabled(busy)
                    .on_click(cx.listener(move |this, _, window, cx| this.remove_attachment(id, window, cx)))));
            (tile, (!status.is_empty() && (failed || gap || matches!(attachment.state, AttachState::Uploading))).then(|| (attachment.name.clone(), status, color)))
        });
        let (tiles, notes): (Vec<_>, Vec<_>) = tiles.unzip();
        Some(div().flex().flex_col().gap_1()
            .child(div().flex().flex_wrap().gap(px(14.)).pt(px(7.)).px(px(2.)).pb(px(2.)).children(tiles))
            .children(notes.into_iter().flatten().map(|(name, status, color)| div().text_xs().text_color(color).truncate().child(format!("{name}: {status}"))))
            .into_any_element())
    }

    fn render_recent(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let recent = self.recent.as_ref().filter(|recent| Some(&recent.key) == self.selected_key().as_ref())?;
        let body = match &recent.files {
            None => popup::skeleton("recent-loading", 3).into_any_element(),
            Some(Err(reason)) => div().px(px(8.)).text_sm().text_color(theme::warning()).child(reason.clone()).into_any_element(),
            Some(Ok(files)) if files.is_empty() => div().px(px(8.)).text_sm().text_color(theme::muted()).child(tr("recent_empty")).into_any_element(),
            Some(Ok(files)) => div().flex().flex_col().children(files.iter().enumerate().map(|(n, file)| {
                let name = file.filename.clone();
                if composer::is_audio(&name) {
                    // Áudio não volta ao campo como anexo: toca aqui ou volta ao ditado, lido do que o servidor já tem.
                    // O player fica fora do `popup::row`: a linha é um botão e o play também a dispararia.
                    let (play, dictate) = (name.clone(), name.clone());
                    return div().id(SharedString::from(format!("recent-{n}"))).px(px(8.)).py(px(4.)).flex().flex_col().gap_1()
                        .child(div().flex().items_center().gap_2()
                            .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                            .child(div().flex_shrink_0().text_xs().text_color(theme::muted()).child(human_size(file.size)))
                            .child(Button::new(SharedString::from(format!("recent-dictate-{n}"))).ghost().xsmall()
                                .label(tr("dictation_again")).accessibility_label(format!("{}: {name}", tr("dictation_again")))
                                .on_click(cx.listener(move |this, _, _, cx| this.dictate_recent(dictate.clone(), cx)))))
                        .child(self.audio_controls(&format!("recent:{name}"), move |this, cx| this.play_recent(play.clone(), cx), cx))
                        .into_any_element();
                }
                popup::row(SharedString::from(format!("recent-{n}")), false)
                    .child(div().flex_1().min_w_0().truncate().child(file.filename.clone()))
                    .child(div().flex_shrink_0().text_xs().text_color(theme::muted()).child(human_size(file.size)))
                    .on_click(cx.listener(move |this, _, _, cx| this.reattach(name.clone(), cx)))
                    .into_any_element()
            })).into_any_element(),
        };
        Some(div().p(px(popup::INSET)).rounded_md().bg(theme::popup_content_fill()).flex().flex_col().gap(px(2.))
            .child(popup::title(tr("recent_title"), Some("esc")))
            .child(div().id("recent-list").max_h(px(220.)).overflow_y_scroll().child(body))
            .into_any_element())
    }

    fn render_command_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.command_search.read(cx).value().to_lowercase();
        let cache = self.commands_key(cx).and_then(|key| self.commands.get(&key));
        let body = match cache {
            None => popup::skeleton("commands-loading", 4).into_any_element(),
            Some(Err(reason)) => div().px(px(8.)).flex().items_center().gap_2().text_sm().text_color(theme::warning())
                .child(div().flex_1().min_w_0().child(tr("commands_failed").replace("{reason}", reason)))
                .child(Button::new("commands-retry").ghost().xsmall().flex_shrink_0().label(tr("retry")).on_click(cx.listener(|this, _, _, cx| { this.ensure_commands(true, cx); cx.notify(); })))
                .into_any_element(),
            Some(Ok(list)) => {
                let matches: Vec<&CommandInfo> = list.iter().filter(|c| query.is_empty() || c.name.to_lowercase().contains(&query)
                    || composer::command_description(c).is_some_and(|d| d.to_lowercase().contains(&query))).collect();
                if matches.is_empty() { div().px(px(8.)).text_sm().text_color(theme::muted()).child(tr("commands_empty")).into_any_element() }
                else {
                    let mut groups = div().flex().flex_col().gap(px(2.));
                    for source in ["builtin", "skill", "plugin"] {
                        let items: Vec<&&CommandInfo> = matches.iter().filter(|c| c.source == source || source == "plugin" && !matches!(c.source.as_str(), "builtin" | "skill")).collect();
                        if items.is_empty() { continue; }
                        let group = tr(&format!("commands_{source}"));
                        groups = groups.child(popup::title(group.clone(), None));
                        // Linha do web: nome em mono e descrição embaixo; argumentos e selo da origem à direita.
                        for command in items {
                            let picked = (*command).clone();
                            let description = composer::command_description(command).unwrap_or_default();
                            groups = groups.child(popup::row(SharedString::from(format!("command-{}", command.name)), false)
                                .child(div().w_full().flex().items_center().gap_3()
                                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                                        .child(div().truncate().font_family(crate::theme::MONO).text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme::text())
                                            .child(format!("/{}", command.name)))
                                        .when(!description.is_empty(), |el| el.child(div().truncate().text_xs().text_color(theme::faint()).child(description))))
                                    .when_some(command.argument_hint.clone(), |el, hint| el.child(div().flex_shrink_0().max_w(px(220.)).truncate()
                                        .font_family(crate::theme::MONO).text_xs().text_color(theme::faint()).child(hint)))
                                    .when(command.destructive, |el| el.child(div().flex_shrink_0().text_xs().text_color(theme::warning()).child(tr("command_destructive"))))
                                    .child(div().flex_shrink_0().px(px(6.)).py(px(1.)).rounded(px(6.)).bg(theme::inset()).border_1().border_color(theme::border())
                                        .text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::faint()).child(group.to_uppercase())))
                                .on_click(cx.listener(move |this, _, window, cx| this.pick_command(picked.clone(), true, window, cx))));
                        }
                    }
                    groups.into_any_element()
                }
            }
        };
        div().p(px(popup::INSET)).rounded_md().bg(theme::popup_content_fill()).flex().flex_col().gap(px(2.))
            .child(popup::title(tr("commands"), Some("esc")))
            .child(div().px(px(4.)).pb(px(4.)).child(Input::new(&self.command_search)))
            .child(div().id("command-list").max_h(px(360.)).overflow_y_scroll().child(body))
            .into_any_element()
    }

    fn render_confirm(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let confirm = self.confirm.clone()?;
        let (text, action) = match &confirm {
            // Só o Claude com terminal é interrompido por Esc; Codex e sessão sem terminal param pelo backend.
            Confirm::Stop => {
                let (provider, headless) = self.provider();
                (tr(if provider == "codex" || headless { "stop_confirm_direct" } else { "stop_confirm" }), tr("stop"))
            }
            Confirm::Shortcut(label, _) => (tr("shortcut_confirm").replace("{label}", label), tr("shortcut_run")),
            Confirm::Reload => (tr("reload_confirm"), tr("reload")),
            Confirm::Destructive(text) => (tr("command_confirm").replace("{cmd}", text.split_whitespace().next().unwrap_or(text)), tr("send")),
            Confirm::Replace(name) => (tr("command_replace").replace("{cmd}", &format!("/{name}")), tr("command_replace_ok")),
            Confirm::Prefill(text) => (tr("prefill_replace").replace("{text}", &conversation::one_line(text, 60)), tr("command_replace_ok")),
        };
        let can_skip = matches!(&confirm, Confirm::Stop | Confirm::Destructive(_));
        Some(div().p_3().rounded_md().border_1().border_color(theme::warning()).flex().flex_col().gap_2()
            .child(div().flex().items_center().gap_2()
                .child(div().flex_1().min_w_0().text_sm().child(text))
                .child(Button::new("confirm-cancel").small().ghost().label(tr("cancel")).on_click(cx.listener(|this, _, window, cx| {
                    this.confirm = None;
                    this.confirm_no_ask = false;
                    this.composer.update(cx, |input, cx| input.focus(window, cx));
                    cx.notify();
                })))
                .child(Button::new("confirm-ok").small().primary().label(action).on_click(cx.listener(move |this, _, window, cx| match &confirm {
                Confirm::Stop => { if this.can_interrupt() { this.remember_skip_chat_confirmations(cx); this.interrupt(window, cx); } },
                Confirm::Destructive(text) => {
                    // Só vale para o texto que a pessoa viu no aviso.
                    if this.composer.read(cx).value().as_ref() == text { this.remember_skip_chat_confirmations(cx); this.submit(false, true, window, cx); }
                    else { this.confirm = None; cx.notify(); }
                }
                Confirm::Replace(name) => { this.confirm = None; this.fill_command(&name.clone(), false, window, cx); }
                Confirm::Prefill(text) => { this.confirm = None; this.prefill(&text.clone(), false, window, cx); }
                Confirm::Shortcut(_, shortcut) => { this.confirm = None; this.run_shortcut(shortcut.clone(), true, window, cx); }
                Confirm::Reload => { this.confirm = None; this.reload(cx); }
                }))))
            .when(can_skip, |el| el.child(Checkbox::new("confirm-no-ask").small().label(tr("confirm_no_ask_actions"))
                .checked(self.confirm_no_ask).on_click(cx.listener(|this, checked: &bool, _, cx| { this.confirm_no_ask = *checked; cx.notify(); }))))
            .into_any_element())
    }

    fn remember_skip_chat_confirmations(&mut self, cx: &mut Context<Self>) {
        if !self.confirm_no_ask { return; }
        let mut next = appearance::get();
        next.skip_chat_confirmations = true;
        self.apply_appearance(next, true, cx);
        self.confirm_no_ask = false;
    }

    fn render_suggestions(&self, suggestions: &[CommandInfo], cx: &mut Context<Self>) -> AnyElement {
        let active = self.suggest_pick.min(suggestions.len().saturating_sub(1));
        div().flex().flex_col().rounded_md().bg(theme::popup_content_fill()).p_1()
            .children(suggestions.iter().enumerate().map(|(n, command)| {
                let picked = command.clone();
                let marked = n == active;
                // O "selecionado" do botão fantasma some no vidro: o marcado leva o tom de destaque e o traço.
                div().relative().w_full().rounded_md().when(marked, |el| el.bg(theme::accent_dim()))
                    .child(Button::new(SharedString::from(format!("suggest-{}", command.name))).ghost().small().w_full()
                        .child(div().flex_shrink_0().font_family(crate::theme::MONO).child(format!("/{}", command.name)))
                        .when_some(command.argument_hint.clone(), |el, hint| el.child(div().flex_shrink_0().text_xs().text_color(theme::muted()).child(hint)))
                        .child(div().flex_1().min_w_0().truncate().text_xs().text_color(theme::muted()).child(composer::command_description(&command).unwrap_or_default()))
                        .on_click(cx.listener(move |this, _, window, cx| this.pick_command(picked.clone(), false, window, cx))))
                    .when(marked, |el| el.child(div().absolute().left_0().top(px(4.)).bottom(px(4.)).w(px(3.)).rounded(px(2.)).bg(theme::accent())))
            }))
            .into_any_element()
    }

    /// Rodapé de uma linha, "+" na caixa e bandeja única: só a conversa aberta. A Central, a conversa nova e as prévias
    /// (aba, ticket e subagente) ficam no desenho anterior.
    pub(super) fn lean_composer(&self) -> bool { !theme::before_themes() && !self.in_tab_preview && !self.new_chat_screen() }

    fn toggle_command_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.command_panel = !self.command_panel;
        if self.command_panel {
            self.close_controls();
            self.close_recent();
            self.ensure_commands(true, cx);
            self.command_search.update(cx, |input, cx| { input.set_value("", window, cx); input.focus(window, cx); });
        }
        cx.notify();
    }

    /// O "+" da caixa. Os anexos recentes se prendem a ele, daí a segunda âncora.
    fn render_composer_add(&self, files: bool, recent: bool, commands: bool, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity().downgrade();
        let button = chrome::icon_button("composer-add", IconName::Plus, tr("composer_add"), cx).icon(Icon::new(IconName::Plus).size(px(18.)))
            .w(px(30.)).h(px(30.)).rounded(px(8.)).disabled(!(files || recent || commands))
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| sidebar::menu_style(menu).min_w(px(210.))
                .item(tree::menu_item(&entity, tr("composer_add_file"), composer_menu_icon(IconName::Paperclip), None,
                    |this, _, cx| this.pick_files(cx)).disabled(!files))
                .item(tree::menu_item(&entity, tr("composer_add_recent"), composer_menu_icon(IconName::RotateCcwClock), None,
                    |this, _, cx| this.open_recent(cx)).disabled(!recent))
                .item(tree::menu_item(&entity, tr("commands"), composer_menu_icon(IconName::SquareSlash), Some("/".into()),
                    |this, window, cx| this.toggle_command_panel(window, cx)).disabled(!commands)));
        popup::anchor(popup::anchor(div().flex_shrink_0(), "attach-recent"), crate::tour::anchors::COMPOSER_ADD).child(button).into_any_element()
    }

    /// O "⋯" do rodapé: o que abre um painel e não tem o que dizer na linha a toda hora.
    fn render_footer_more(&self, session: &SessionInfo, artifacts: Option<Option<usize>>, cx: &mut Context<Self>) -> AnyElement {
        let peers = self.live(&session.name).map_or(0, |s| s.peers().len());
        let group = (peers > 0).then(|| (peers + 1).to_string());
        let entity = cx.entity().downgrade();
        let button = chrome::icon_button("composer-more", IconName::Ellipsis, tr("composer_more"), cx).w(px(26.)).h(px(22.))
            .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
                let menu = sidebar::menu_style(menu).min_w(px(210.))
                    .item(tree::menu_item(&entity, tr("composer_more_group"), || grouping::glyph(15., theme::muted()).into_any_element(), group.clone(),
                        |this, window, cx| this.open_group_sheet(window, cx)))
                    .item(tree::menu_item(&entity, tr_shared("orqcfg_titulo", &[]), composer_menu_icon(IconName::Workflow), None,
                        |this, window, cx| this.open_orq_roles(window, cx)));
                match artifacts {
                    Some(count) => menu.item(tree::menu_item(&entity, tr("beta_artifacts"), composer_menu_icon(IconName::ExternalLink),
                        Some(count.map_or_else(|| "…".into(), |n| n.to_string())), |this, _, cx| this.toggle_artifacts(cx))),
                    None => menu,
                }
            });
        popup::anchor(div().flex_shrink_0().mx(px(-5.)), crate::tour::anchors::COMPOSER_MORE).child(button).into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_composer(&mut self, readable: bool, busy: bool, sending: bool, stopping: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // Conversa fechada aberta: o campo escreve para ela, e o Enviar a retoma (`send_reopen`).
        let reopen = self.selected.is_none() && self.reopen.is_some();
        let resuming = reopen && self.reopen_sending();
        let new_chat = !reopen && self.selected.is_none() && self.new_chat.is_some();
        let creating = new_chat && self.new_chat.as_ref().is_some_and(|view| view.read(cx).creating);
        let can_create = new_chat && self.new_chat.as_ref().is_some_and(|view| view.read(cx).takes_send(cx));
        let key = self.composer_key();
        let waiting_first = self.selected.as_ref().is_some_and(SessionInfo::waiting_for_first_input);
        // A tela sem sessão e sessões aguardando o primeiro envio anexam e ditam antes de o transcript existir.
        let attachable = (readable || waiting_first || new_chat) && key.is_some();
        let (composer_empty, central_chars) = {
            let rope = self.composer.read(cx).text();
            (rope_is_blank(rope), if self.new_chat_screen() && self.central_enabled() { rope.chars().take(121).count() } else { 0 })
        };
        if !self.in_tab_preview { self.composer_empty = composer_empty; }
        let uploading = key.as_ref().and_then(|key| self.uploading.get(key)).map(|batch| {
            let done = key.as_ref().and_then(|key| self.attachments.get(key)).map(|list| list.iter()
                .filter(|a| batch.contains(&a.id) && matches!(a.state, AttachState::Uploaded(_))).count()).unwrap_or(0);
            (done, batch.len())
        });
        let attached = key.as_ref().is_some_and(|key| self.attachments.get(key).is_some_and(|list| !list.is_empty()));
        let referenced = key.as_ref().is_some_and(|key| self.has_context_refs(key));
        let dictated = self.dictation_here(cx) && (self.dictation.recording() || self.dictation.processing());
        let spoken = !reopen && key.as_ref().is_some_and(|key| self.dictation.sendable(key));
        let has_input = !composer_empty || attached || referenced || dictated || spoken;
        // Pasta ou conta trocada com o `/` aberto: busca a origem nova, e a guardada fica na tela até a resposta.
        if new_chat && self.slash_open && self.commands_key(cx).is_some_and(|key| self.new_chat_commands_seen.as_deref() != Some(key.as_str())) {
            self.ensure_commands(true, cx);
        }
        let suggestions = if readable || new_chat { self.visible_suggestions(cx) } else { Vec::new() };
        if self.suggest_pick >= suggestions.len() { self.suggest_pick = 0; }
        let tray = key.as_ref().and_then(|key| self.render_attachments(key, cx));
        let refs_tray = key.as_ref().and_then(|key| self.render_context_tray(key, cx));
        let confirm = self.render_confirm(cx);
        let (pills, mode) = self.render_ctl_pills(readable, cx);
        let pills = if new_chat { self.new_chat_pills(cx) } else { pills };
        let (provider, headless) = self.provider();
        let provider = match self.reopen.as_ref().filter(|_| reopen) {
            Some(entry) if !entry.provider.is_empty() => entry.provider.clone(),
            Some(_) => "claude".to_owned(),
            None => if new_chat { self.new_chat_provider(cx) } else { provider }.to_owned(),
        };
        let provider = provider.as_str();
        // Na Central o mesmo compositor fica em duas faixas, com o logo do túnel antes do texto.
        let central = self.new_chat_screen() && self.central_enabled();
        // A dica do terminal e o destinatário moram no placeholder, como no web.
        let placeholder = if let Some(reply) = self.owner_ask_armed_reply(cx).filter(|_| readable) {
            tr_shared("owner_ask_enter_again", &[("text", &reply)])
        } else if readable && !self.terminal_suggestion.is_empty() {
            tr("terminal_suggestion").replace("{text}", &conversation::one_line(&self.terminal_suggestion, 120))
        } else if let Some(folder) = central.then(|| self.new_chat.as_ref().and_then(|view| view.read(cx).folder_name())).flatten() {
            tr("composer_in_folder").replace("{agent}", agent_name(provider)).replace("{folder}", &folder)
        } else if self.selected.as_ref().is_some_and(SessionInfo::is_subagent) {
            tr_shared("subagent_composer", &[])
        } else { tr("composer").replace("{agent}", agent_name(provider)) };
        // Com a mensagem enviada ainda por cima do campo, o texto de exemplo apareceria por baixo dela.
        let placeholder = if self.send_over_field() { String::new() } else { placeholder };
        if self.composer_placeholder != placeholder {
            self.composer_placeholder = placeholder.clone();
            self.composer.update(cx, |input, cx| input.set_placeholder(placeholder, window, cx));
        }
        self.mark_dictation(cx);
        let editing = readable && self.queue_edit_active();
        let steer_text = readable && has_input && !editing && (provider == "codex" || provider == "antigravity" || headless) && self.chat.state.state == "working"
            && self.selected_key().is_none_or(|key| self.group_targets(&key, "").is_none());
        // Só o anexo espera o envio em voo; texto sai do campo e vai na vez dele.
        let blocked = self.send_waits_here(cx) || if reopen { resuming || self.reopen_blocked(cx) } else if new_chat { !can_create } else { sending && attached || uploading.is_some() || !self.can_send() };
        let can_stop = self.can_interrupt();
        let focused = self.composer.read(cx).focus_handle(cx).is_focused(window);
        let paste_target = cx.entity().downgrade();
        // Desenhado na prévia da aba, o campo é o dela: ações e colar chegam antes dos ouvintes de tecla da prévia, que
        // trocam a conversa, e trocam aqui mesmo para não agirem na sessão principal.
        let preview = self.in_tab_preview;
        let editable = readable || waiting_first || new_chat || reopen;
        let in_conversation = !self.new_chat_screen();
        let lean = self.lean_composer();
        let textarea = Textarea::new(&self.composer).accessibility_id("composer-input").appearance(false)
            .disabled(!editable || creating || resuming).on_paste(move |item, window, cx| {
                paste_target.update(cx, |this, cx| { if preview { this.enter_tab_preview_event(window, cx); } this.paste(item, cx) }).unwrap_or(false)
            });
        let models = key.as_ref().map(|key| self.held_models(key).into_iter().cloned().collect()).unwrap_or_default();
        let textarea = model_mention::with_tags(textarea, models, preview, cx.entity().downgrade());
        let roomy = self.new_chat_screen() && !central;
        let field = div().id("composer-field").text_base()
            // Na tela inicial a caixa nasce com três linhas: o campo cresce de uma, e a área vazia abaixo dele também foca.
            .when(roomy, |el| el.min_h(px(78.)).text_size(px(15.)).cursor_text()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.composer.update(cx, |input, cx| input.focus(window, cx)))))
            // Teclas do campo que o compositor intercepta; sem uso aqui, seguem para o editor.
            .capture_action(cx.listener(move |this, _: &MoveUp, window, cx| { if preview { this.enter_tab_preview_event(window, cx); } this.move_composer(-1, window, cx) }))
            .capture_action(cx.listener(move |this, _: &MoveDown, window, cx| { if preview { this.enter_tab_preview_event(window, cx); } this.move_composer(1, window, cx) }))
            .capture_action(cx.listener(move |this, _: &IndentInline, window, cx| { if preview { this.enter_tab_preview_event(window, cx); } this.tab(window, cx) }))
                .capture_action(cx.listener(move |this, _: &Escape, window, cx| {
                    if !preview { return this.escape(window, cx); }
                    this.enter_tab_preview_event(window, cx);
                    if this.close_clip_ask(cx) { cx.stop_propagation(); return; }
                    // Na prévia o Esc fecha o que é do campo dela (confirmação, menção, sugestões, edição da fila) e, sem
                    // nada disso, a própria prévia: nunca interrompe sessão nem fecha painel da principal.
                    if this.confirm.is_some() || this.mention_is_open(cx) || !this.visible_suggestions(cx).is_empty() || this.queue_edit_active() {
                        this.escape(window, cx);
                    } else {
                        if !this.leave_subagent_field(window, cx) { this.close_tab_preview(cx); }
                        cx.stop_propagation();
                    }
                }))
            .child(textarea)
            // De onde o texto enviado sai em viagem até a conversa ou a fila.
            .when(!preview && !roomy && !central, |el| el.relative().child(send_flight::record(&self.flight_places, |p| &p.input)));

        // Aviso e sugestões seguem o que se digita: ficam presos à borda de cima, sem cortina. Os painéis abertos por
        // botão moram na camada da raiz (`popup.rs`), presos ao botão.
        let floating: Vec<AnyElement> = confirm.map(|el| chrome::popover(el, false)).into_iter()
            .chain((!suggestions.is_empty()).then(|| chrome::popover(self.render_suggestions(&suggestions, cx), false)))
            .chain(self.render_mentions(window, cx))
            // Os tempos e avatares animados da barra acima do campo são pintados depois da área, por cima do cartão. Na Central
            // estes cartões são adiados e já saem por cima.
            .map(|el| div().relative().max_w_full().when(!central, |el| el.child(self.mark_cover(panes::Area::Bottom))).child(el).into_any_element())
            .collect();
        let tag_card = self.render_tag_card(window, cx);
        let status = self.status();
        let repo = status.as_ref().and_then(|s| s.repo.clone()).filter(|_| readable);
        let ctx_level = status.as_ref().and_then(chrome::ContextLevel::of).filter(|_| readable);
        let session = self.selected.clone().filter(|_| readable);
        let cache = crate::chat::last_cache(&self.chat.events).filter(|_| readable);
        let beta = in_conversation && appearance::conversation_beta();
        let column = self.chat_column(window);
        let narrow = in_conversation && column.narrow();
        let tight = narrow && column.tight();
        // A revisão da branch (PR ou MR), quando o servidor acha uma: o chip abre a aba dela no git.
        let review_chip = if session.is_some() { self.review_chip(lean && narrow, cx) } else { None };
        let footer = (repo.is_some() || ctx_level.is_some() || session.is_some() || cache.is_some()).then(|| {
            let branch = status.as_ref().and_then(|s| s.branch.clone()).or_else(|| session.as_ref().and_then(|s| s.branch.clone())).unwrap_or_default();
            let dirty = status.as_ref().and_then(|s| s.dirty) == Some(true);
            let (added, removed) = session.as_ref().map(|s| (s.git_added.filter(|n| *n > 0), s.git_removed.filter(|n| *n > 0))).unwrap_or((None, None));
            // Commits para enviar e para puxar, os mesmos ↑↓ da linha da barra lateral.
            let (ahead, behind) = session.as_ref().map(|s| (s.git_ahead.filter(|n| *n > 0), s.git_behind.filter(|n| *n > 0))).unwrap_or((None, None));
            let folder = repo.clone().or_else(|| session.as_ref().and_then(folder_name));
            // Anéis de contexto e de uso da conta; sem dado dizem isso, nunca 0%.
            let percent = |level: Option<chrome::ContextLevel>| level.map(|l| format!("{}%", l.pct.round())).unwrap_or_else(|| tr("no_data"));
            // O anel mostra a janela de 5 h; conta que só publica a semanal (Codex, alguns planos) mostra a semanal.
            let account = if self.has_proxy_session() {
                self.focused_proxy_pct()
            } else {
                // As janelas ditas pela sessão (OpenCode) valem pela mais cheia: o cartão do anel traz as três.
                // Sem cota na linha, vale a leitura da mesma conta pela API.
                session.as_ref().and_then(|s| s.usage_windows.iter().map(|w| w.pct).max_by(f64::total_cmp))
                    .or_else(|| status.as_ref().filter(|_| readable).and_then(|s| s.five_hour_pct.or(s.weekly_pct).or(s.monthly_pct)))
                    .or_else(|| self.focused_account().filter(|_| readable).and_then(|(_, _, window)| window.map(|(_, pct)| pct)))
            };
            let marks = if lean { self.render_footer_marks(narrow, cx) } else { None };
            let artifact_count = self.artifact_count();
            // Vencido, o prazo fica só no cartão de contexto.
            let cache = cache.filter(|cache| !lean || crate::chat::cache_left(*cache, side::now_seconds()).1);
            // Anel, nome curto e número com a mesma geometria nos dois; o detalhe de cada um abre num cartão, não numa dica.
            let ring = |id: &'static str, name: String, word: bool, level: Option<chrome::ContextLevel>, open: bool| Button::new(id)
                .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::faint()).hover(theme::hover()).active(theme::hover()))
                .when(open, |el| el.bg(theme::hover())).flex_shrink_0().h(px(22.)).px(px(6.)).rounded(px(6.))
                .accessibility_label(format!("{name}: {}", percent(level)))
                .child(div().flex().items_center().gap(px(5.)).text_xs()
                    .child(chrome::ring(level))
                    .when(word, |el| el.child(div().max_w(px(if lean && tight { 56. } else if lean && narrow { 96. } else { 160. })).truncate()
                        .text_color(if in_conversation { theme::muted() } else { theme::faint() }).child(name)))
                    .child(div().font_weight(FontWeight::MEDIUM)
                        .text_color(chrome::level_text(level, if in_conversation { theme::text() } else { theme::muted() })).child(percent(level))));
            let context_word = !lean || !narrow || !tight && cache.is_none() && marks.is_none() && review_chip.is_none();
            let context = ring("composer-ctx", tr("ring_context"), context_word, ctx_level, self.context_card)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_context_card(cx)));
            let account = ring("composer-account", self.focused_account().map(|(_, name, _)| name).unwrap_or_else(|| tr("ring_account")), true,
                account.map(chrome::ContextLevel::plain), self.accounts.card)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_usage_card(cx)));
            let has_git = !branch.is_empty();
            let ink = if in_conversation { theme::muted() } else { theme::faint() };
            if lean {
                let mono = || div().flex_shrink_0().font_family(theme::MONO).text_size(px(12.));
                let icon = |icon: IconName| div().flex_shrink_0().child(chrome::small_icon(icon, 14., ink));
                let tip = format!("{branch} · {}", tr("git_open"));
                // Sem git, a pasta ocupa o lugar da branch.
                let place = div().min_w_0().h(px(22.)).flex().items_center().gap(px(6.)).text_color(ink)
                    .map(|el| if has_git {
                        el.child(icon(IconName::GitBranch)).child(div().min_w_0().truncate().font_family(theme::MONO).text_size(px(12.)).child(branch))
                            .when(dirty, |el| el.child(div().flex_shrink_0().text_color(theme::warning()).child("*")))
                    } else {
                        el.when_some(folder, |el, folder| el.child(icon(IconName::Folder)).child(div().min_w_0().truncate().child(folder)))
                    })
                    .when_some(added, |el, n| el.child(mono().text_color(theme::success()).child(format!("+{n}"))))
                    .when_some(removed, |el, n| el.child(mono().text_color(theme::removed()).child(format!("−{n}"))))
                    .when_some(ahead, |el, n| el.child(mono().text_color(theme::accent_text()).child(format!("↑{n}"))))
                    .when_some(behind, |el, n| el.child(mono().text_color(theme::warning()).child(format!("↓{n}"))));
                // O botão do kit não encolhe: com ele, a branch comprida empurraria a linha.
                let place = if has_git {
                    popup::anchor(div().min_w_0().mx(px(-5.)), crate::tour::anchors::COMPOSER_GIT).child(place.id("composer-git").px(px(5.)).rounded(px(6.))
                        .cursor_pointer().hover(|el| el.bg(theme::hover())).focusable().tab_stop(true).role(Role::Button).aria_label(tip.clone())
                        .focus_visible(|el| el.bg(theme::hover()))
                        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                        .on_click(cx.listener(|this, _, window, cx| this.open_git_panel(window, cx)))).into_any_element()
                } else { place.into_any_element() };
                // O recuo negativo desfaz o do botão: o vão entre os itens é o do que se vê.
                let context = popup::anchor(div().flex_shrink_0().mx(px(-6.)), "composer-ctx").child(context);
                let account = popup::anchor(div().flex_shrink_0().mx(px(-6.)), crate::tour::anchors::COMPOSER_ACCOUNT).child(account);
                let more = session.as_ref().map(|session| self.render_footer_more(session, artifact_count, cx));
                let artifacts = if !narrow && artifact_count.flatten().is_some_and(|n| n > 0) { self.render_artifacts_button(artifact_count, cx) } else { None };
                let gap = px(if tight { 10. } else if narrow { 12. } else { 18. });
                // O menor lugar do lado esquerdo; sem ele, os anéis descem em vez de passar da borda.
                let least = 90. + if review_chip.is_none() { 0. } else if narrow { 60. } else { 90. } + if artifacts.is_some() { 110. } else { 0. };
                // À esquerda, a borda do texto e dos ícones da caixa; à direita, a do Enviar.
                return div().pt(px(10.)).pl(px(21.)).pr(px(11.)).flex().flex_wrap().items_center().gap_x(gap).gap_y(px(2.)).text_size(px(12.5)).text_color(theme::muted())
                    .child(div().flex_1().min_w(px(least)).flex().items_center().gap(gap).child(place)
                        .children(review_chip.map(|chip| div().flex_shrink_0().mx(px(-6.)).child(chip)))
                        .children(artifacts.map(|chip| div().flex_shrink_0().mx(px(-6.)).child(chip))))
                    .child(div().ml_auto().max_w_full().min_w_0().flex().flex_wrap().justify_end().items_center().gap_x(gap).gap_y(px(2.))
                        .children(marks)
                        .when_some(cache, |el, cache| el.child(div().flex_shrink_0().mx(px(-6.)).child(cache_chip(cache))))
                        .child(context).child(account).children(more));
            }
            let count = |el: Div| if beta { el.font_family(theme::MONO).text_size(px(12.)) } else { el };
            let place = div().min_w_0().flex().items_center().text_color(ink)
                .map(|el| if in_conversation { el.text_size(px(12.)).gap(px(5.)) } else { el.text_xs().gap(px(6.)) })
                .when_some(folder, |el, f| el.child(chrome::small_icon(IconName::Folder, 14., ink)).child(div().max_w(px(200.)).truncate().child(f)))
                .when(has_git, |el| el.child(div().ml(px(if beta { 10. } else { 4. })).flex().items_center().gap(px(if beta { 6. } else { 4. })).min_w_0()
                    .child(chrome::small_icon(IconName::GitBranch, 14., ink))
                    .child(div().max_w(px(160.)).truncate().when(beta, |el| el.font_family(theme::MONO)).child(branch))
                    .when(dirty, |el| el.child(div().text_color(theme::warning()).child("*")))))
                .when_some(added, |el, a| el.child(count(div()).text_color(theme::success()).child(format!("+{a}"))))
                .when_some(removed, |el, r| el.child(count(div()).text_color(theme::removed()).child(format!("−{r}"))))
                .when_some(ahead, |el, n| el.child(div().text_color(if theme::before_themes() { theme::accent() } else { theme::accent_text() }).child(format!("↑{n}"))))
                .when_some(behind, |el, n| el.child(div().text_color(theme::warning()).child(format!("↓{n}"))));
            // Com repositório, a faixa abre o git da sessão (o `repo-chip` do web); o recuo negativo mantém o texto no lugar.
            let place = if has_git {
                popup::anchor(div().min_w_0(), crate::tour::anchors::COMPOSER_GIT).child(Button::new("composer-git")
                    .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::faint())
                    .hover(theme::hover()).active(theme::hover())).h(px(22.)).ml(px(-4.)).px(px(4.)).rounded(px(6.))
                    .tooltip(tr("git_open")).accessibility_label(tr("git_open")).child(place)
                    .on_click(cx.listener(|this, _, window, cx| this.open_git_panel(window, cx)))).into_any_element()
            } else { place.into_any_element() };
            let cost = status.as_ref().and_then(|s| s.cost_usd).map(|usd| self.money(usd));
            // O recuo negativo põe o texto do último item na mesma borda da faixa da pasta, do outro lado.
            let usage = div().max_w_full().min_w_0().ml_auto().mr(px(-6.)).flex().flex_wrap().justify_end().items_center()
                .gap(px(if beta && !tight { 8. } else { 2. })).gap_y(px(2.))
                .when_some(cache, |el, cache| el.child(cache_chip(cache)))
                .child(popup::anchor(div(), "composer-ctx").child(context))
                .child(popup::anchor(div(), crate::tour::anchors::COMPOSER_ACCOUNT).child(account))
                .when_some(cost, |el, cost| el.child(div().flex_shrink_0().flex().items_center()
                    .when(!in_conversation, |el| el.child(div().text_color(theme::faint()).opacity(0.6).child("·")))
                    .child(div().h(px(22.)).px(px(6.)).flex().items_center().text_color(theme::muted()).child(cost))));
            // O par recebe o espaço até os próprios botões. Os anéis podem descer juntos e, se preciso, quebrar entre si.
            let peer_width = if narrow { (column.inner - 120.).max(80.) }
                else if beta { (column.inner - 820.).clamp(160., 300.) } else { 160. };
            let group = session.as_ref().map(|s| self.render_group_chips(s, peer_width, cx));
            let artifacts = self.render_artifacts_button(artifact_count, cx);
            let footer = composer_footer().when(in_conversation, |el| el.gap(px(if tight { 4. } else { 10. })).gap_y(px(4.))
                .px(px(10.)).pt(px(9.)).text_size(px(12.)).text_color(theme::muted()));
            if narrow && session.as_ref().is_some_and(|s| !s.peers().is_empty()) {
                footer.children(group)
                    .child(div().w_full().min_w_0().flex().flex_wrap().items_center().gap(px(if tight { 4. } else { 10. }))
                        .child(place).children(review_chip).children(artifacts))
                    .child(usage)
            } else {
                footer.children(group).child(place).children(review_chip).children(artifacts).child(div().flex_1()).child(usage)
            }
        });

        let send_label = tr(if creating { "create_creating" } else if sending && attached || uploading.is_some() || resuming { "sending" } else { "send" });
        let use_pill_button = match appearance::get().composer_button {
            appearance::ComposerButton::Auto => beta,
            appearance::ComposerButton::Pill => true,
            appearance::ComposerButton::Circle => false,
        };
        // Conversa nova (ou tema com `composer_button: "pill"`): Parar e Enviar com nome e tecla; em `"circle"`,
        // botão redondo de 30 px unificando Parar (campo vazio) e Enviar.
        let action = if editing {
            let text = self.composer.read(cx).value().to_string();
            let payload = key.as_ref().map(|key| self.compose_with_refs(key, &text)).unwrap_or(text);
            let enabled = crate::queue_panel::can_update(&payload) && !busy && self.chat_online && self.history_installed;
            self.queue_update_button(enabled, cx).into_any_element()
        } else if use_pill_button && can_stop {
            let stop = beta_stop_button(stopping, cx).on_click(cx.listener(|this, _, window, cx| this.request_stop(window, cx)));
            div().flex().items_center().gap(px(12.)).child(stop)
                .when(has_input, |el| el.child(beta_send_button(!blocked, send_label.clone(), cx)
                    .on_click(cx.listener(|this, _, window, cx| this.submit(false, false, window, cx)))))
                .into_any_element()
        } else if use_pill_button {
            beta_send_button(!blocked && has_input, send_label, cx)
                .on_click(cx.listener(|this, _, window, cx| this.submit(false, false, window, cx))).into_any_element()
        } else if can_stop && !has_input {
            turn_stop_button(stopping, cx).on_click(cx.listener(|this, _, window, cx| this.request_stop(window, cx))).into_any_element()
        } else {
            send_button("send", !blocked && has_input, send_label, cx)
                .on_click(cx.listener(|this, _, window, cx| this.submit(false, false, window, cx))).into_any_element()
        };
        let beta_draft = beta && can_stop && has_input && !editing;
        let draft_hint = beta_draft.then(|| {
            // O mesmo critério do `queue_timing`: sem como entrar no turno, Na conversa e Jev caem na fila.
            let joins = queue::sends_direct(true, &self.chat.state.state, self.provider().0);
            let key = match self.queue_mode() {
                appearance::DeliveryMode::Direct => "beta_draft_direct",
                appearance::DeliveryMode::Conversation if joins => "beta_draft_conversation",
                appearance::DeliveryMode::Jev if joins && self.queue_jev_ready() => "beta_draft_jev",
                _ => "beta_draft_queue",
            };
            // O recuo do campo de texto: a dica começa na mesma borda do rascunho.
            div().mt(px(-4.)).mb(px(-2.)).pl(px(10.)).text_size(px(12.5)).text_color(theme::faint())
                .child(format!("{} · {}", tr(key), tr("beta_enter_sends")))
        });
        // Na conversa aberta, os três moram no menu do "+".
        let icons = (!lean).then(|| {
            let [commands, attach, recent] = composer_icons(cx);
            let commands = commands.disabled(!readable).selected(self.command_panel)
                .on_click(cx.listener(|this, _, window, cx| this.toggle_command_panel(window, cx)));
            let attach = attach.disabled(!attachable || uploading.is_some())
                .on_click(cx.listener(|this, _, _, cx| this.pick_files(cx)));
            let recent = popup::anchor(div(), "attach-recent").child(recent
                .disabled(!(readable || waiting_first) || uploading.is_some()).selected(self.recent.is_some()).on_click(cx.listener(|this, _, _, cx| this.open_recent(cx))));
            [commands.into_any_element(), attach.into_any_element(), recent.into_any_element()]
        });
        let (microphone, dictation_style, dictation_strip) = self.render_dictation(attachable, lean && narrow, cx);
        let microphone = if lean { microphone.w(px(30.)).h(px(30.)).rounded(px(8.)) } else { microphone };
        // Âncora aqui, não no `composer_mic`: a miniatura das novidades usa o mesmo botão e não é a peça da tela.
        let microphone = popup::anchor(div(), crate::tour::anchors::DICTATION_TOGGLE).child(microphone);
        let steer_pill = steer_text.then(|| chrome::pill_button("steer-text", cx).label(tr("steer_text")).disabled(blocked)
            .on_click(cx.listener(|this, _, window, cx| this.submit(true, false, window, cx))).into_any_element());
        let (body, controls) = if central {
            // Central: a mesma caixa em duas faixas. Em cima o logo, o texto e as ações; no meio, o que impede o envio; embaixo,
            // separadas por um fio, pasta, branch, máquina, conta e terminal, com o ditado e o modelo à direita.
            // A conversa fechada usa esta mesma caixa: o aviso e os botões são só da conversa nova.
            let block = self.new_chat.clone().filter(|_| self.reopen.is_none()).and_then(|view| self.render_new_chat_block("central-new-chat-note", &view, cx));
            let choices = self.new_chat.clone().map(|view| view.update(cx, |view, cx| div().min_w_0().flex().flex_wrap().items_center().gap(px(2.))
                .child(view.render_folder_pill(cx))
                .children(view.render_branch_pill(cx))
                .child(div().w(px(1.)).h(px(14.)).mx(px(4.)).bg(theme::border()))
                .child(view.render_bottom_pills(true, cx))));
            let actions = div().flex_shrink_0().flex().items_center().gap(px(2.))
                .children(icons.map(|[_, attach, _]| attach)).child(microphone);
            // Coluna estreita: os botões descem para a linha de baixo em vez de espremer o texto.
            let top = div().flex().flex_wrap().items_center().gap(px(10.)).gap_y(px(4.))
                .children(self.central_composer_logo())
                .child(div().flex_1().min_w(px(160.)).child(field))
                .child(actions)
                .child(action);
            let bottom = div().flex().flex_wrap().items_center().gap(px(6.)).gap_y(px(4.)).pt(px(6.)).border_t_1().border_color(theme::border())
                .children(choices)
                .child(div().flex_1())
                .children(dictation_style)
                .children(steer_pill)
                .children(pills)
                .children(mode);
            (div().flex().flex_col().gap(px(8.)).child(top).children(block).into_any_element(), bottom)
        } else if lean {
            let add = self.render_composer_add(attachable && uploading.is_none(), (readable || waiting_first) && uploading.is_none(), readable, cx);
            let target = session.as_ref().and_then(|session| self.render_send_target(session, narrow, cx));
            let ghost = appearance::get().composer_pills == appearance::ComposerPills::Ghost;
            let row = div().w_full().flex().flex_wrap().items_center().gap_x(px(if narrow { 8. } else { 14. })).gap_y(px(4.))
                .child(add)
                .child(div().min_w_0().flex().items_center().gap(px(2.)).child(microphone).children(dictation_style))
                .child(div().ml_auto().max_w_full().min_w_0().flex().flex_wrap().justify_end().items_center().gap(px(if ghost { 2. } else if narrow { 4. } else { 6. })).gap_y(px(4.))
                    .children(steer_pill).children(target).children(pills).children(mode)
                    .child(div().flex_shrink_0().ml(px(if narrow { 2. } else { 6. })).child(action)));
            // O campo já traz 8 px dele em cima e embaixo: o vão da caixa conta do texto.
            (div().my(px(-8.)).child(field).into_any_element(), row)
        } else {
            let control_row = control_groups(
                icons.into_iter().flatten().chain([microphone.into_any_element()]).chain(dictation_style),
                steer_pill.into_iter().chain(pills).chain(mode), action, in_conversation && !narrow)
                .when(narrow, |el| el.flex_col().items_start());
            (field.into_any_element(), control_row)
        };
        let owner_ask = self.render_owner_ask(readable, blocked || stopping, cx);
        // Anexos e contexto citado começam na borda do texto, que tem o recuo do próprio campo.
        let refs_tray = refs_tray.map(|el| if lean { div().px(px(10.)).child(el).into_any_element() } else { el });
        let tray = tray.map(|el| if lean { div().px(px(10.)).mb(px(-2.)).child(el).into_any_element() } else { el });
        let card = composer_card(focused || owner_ask.is_some())
            .when(in_conversation, |el| el.rounded(px(17.)).pl(px(12.)).pr(px(14.)).shadow(theme::composer_shadow()))
            .when(narrow, |el| el.px(px(if tight { 5. } else { 10. })))
            .when(central, |el| el.gap(px(4.)).pt(px(6.)).pb(px(6.)))
            .when(beta && narrow && !central && !new_chat, |el| el.gap(px(14.)).pt(px(14.)).pb(px(12.)))
            .when(in_conversation && !narrow, |el| el.gap(px(16.)).pt(px(11.)).pb(px(13.)))
            .when(small_window() && !central && !new_chat, |el| el.gap(px(4.)).pt(px(8.)).pb(px(6.)))
            .when(lean, |el| el.px(px(10.)).map(|el| if small_window() { el.gap(px(10.)).pt(px(10.)).pb(px(6.)) } else { el.gap(px(14.)).pt(px(14.)).pb(px(10.)) }))
            .children(owner_ask)
            .children(refs_tray)
            .when_some(tray, |el, tray| el.child(tray))
            .when_some(uploading, |el, (done, total)| el.child(div().when(lean, |el| el.px(px(10.))).text_xs().text_color(theme::accent())
                .child(tr("attach_progress").replace("{done}", &done.to_string()).replace("{total}", &total.to_string()))))
            .children(self.queue_editing_note())
            .child(body)
            .children(draft_hint)
            .children(dictation_strip)
            .child(controls);
        let landing = !in_conversation;
        let inset = if central { 0. } else if landing { 36. } else { column.inset };
        let frame = if central { div().w_full() } else if landing { div().w_full().max_w(px(column_width())) } else { column_box() };
        let panel = chrome::glass_panel(card, px(if in_conversation { 17. } else { 18. }));
        // Na Central, os pontinhos da borda acendem a partir do logo conforme o texto cresce.
        let panel = if central {
            div().relative().child(panel).children(self.central_composer_glow(central_chars, focused)).into_any_element()
        } else if in_conversation && self.bar_tucked {
            // O fundo da faixa de cima continua atrás dos cantos da caixa.
            div().relative().child(div().absolute().top_0().left_0().right_0().h(px(18.)).bg(theme::work_fill())).child(panel).into_any_element()
        } else { panel };
        div().id("composer").relative().flex_shrink_0().w_full().px(px(inset))
            .pb(px(if central { 0. } else { 10. })).flex().justify_center()
            .when(attachable, |el| el.drag_over::<ExternalPaths>(|style, _, _, _| style.bg(theme::accent_dim()))
                .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| this.read_paths(paths.paths().to_vec(), cx))))
            .child(popup::anchor(frame.relative().flex().flex_col(), crate::tour::anchors::COMPOSER)
                .when(!floating.is_empty(), |el| {
                    let layer = div().absolute().left_0().right_0().flex().flex_col().items_start().gap_2().occlude().children(floating);
                    // Na Central a caixa fica no topo da tela: as sugestões descem, por cima das faixas de baixo.
                    el.child(if central { deferred(layer.top(relative(1.)).pt_2()).into_any_element() }
                        else { layer.bottom(relative(1.)).pb_2().into_any_element() })
                })
                .children(tag_card)
                .child(panel)
                .children(footer))
            .into_any_element()
    }

    fn move_composer(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.move_mention(step, cx) { cx.stop_propagation(); return; }
        let count = self.visible_suggestions(cx).len();
        if count > 0 {
            self.suggest_pick = (self.suggest_pick as isize + step).rem_euclid(count as isize) as usize;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.queue_edit_active() || self.connection_dialog { return; }
        let Some(target) = self.selected_target() else { return; };
        let input = self.composer.read(cx);
        if !input.selected_range().is_empty() { return; }
        let text = input.value().to_string();
        let edge = if step < 0 { 0 } else { text.len() };
        let cursor = input.cursor();
        // O início fora do viewport pode ser mapeado para a primeira linha visível pelo editor.
        if (if step < 0 { &text[..cursor] } else { &text[cursor..] }).contains('\n') { return; }
        // A posição desenhada preserva também a navegação nas linhas quebradas pela largura do campo.
        let boundary = match (input.cursor_layout(), input.range_to_bounds(&(edge..edge))) {
            (Some((caret, line_height)), Some(bounds)) => {
                let caret_center = caret.origin.y + caret.size.height / 2.;
                let line_center = bounds.origin.y + line_height / 2.;
                (caret_center - line_center).abs() < px(1.)
            }
            _ => cursor == edge,
        };
        if !boundary { return; }
        let Some(text) = self.input_history.get_mut(&target).and_then(|history| history.navigate(step < 0, &text)) else { return; };
        self.composer.update(cx, |input, cx| {
            let end = text.len();
            input.set_value(text, window, cx);
            input.set_selected_range(end..end, cx);
        });
        cx.stop_propagation();
        cx.notify();
    }

    // Tab completa o comando destacado; com o campo vazio aceita a sugestão do terminal; senão segue a navegação.
    // Na captura, só `stop_propagation` impede o Tab de chegar também à troca de foco.
    fn tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.accept_mention(window, cx) { cx.stop_propagation(); return; }
        let suggestions = self.visible_suggestions(cx);
        if let Some(command) = suggestions.get(self.suggest_pick.min(suggestions.len().saturating_sub(1))) {
            let name = command.name.clone();
            self.complete_slash(&name, window, cx);
        } else if self.composer.read(cx).value().is_empty() && !self.terminal_suggestion.is_empty() {
            let text = self.terminal_suggestion.clone();
            self.composer.update(cx, |input, cx| { input.insert(text, window, cx); });
            cx.notify();
        } else { return; }
        cx.stop_propagation();
    }

    // Esc fecha o que está aberto sobre o campo; sem nada aberto e com a sessão trabalhando, pede para interromper.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_plan_review(window, cx) { return; }
        if self.confirm.is_some() { self.confirm = None; self.confirm_no_ask = false; }
        else if self.cancel_machine_rename() {}
        else if self.mention_is_open(cx) { self.mention.close(); }
        else if !self.visible_suggestions(cx).is_empty() {
            self.suggest_dismissed = Some(self.composer.read(cx).value().to_string());
            // Fechadas pelo Esc: reaparecer ao digitar conta como nova abertura e revalida a lista.
            self.slash_open = false;
        }
        // Esc sai da edição da mensagem da fila sem mudar nada.
        else if self.queue_edit_active() { self.finish_queue_edit(window, cx); }
        else if self.close_popups() {}
        else if self.side_menu_escape(cx) {}
        else if self.close_clip_ask(cx) {}
        else if self.escape_dictation(cx) {}
        else if self.owner_ask_armed_reply(cx).is_some() { self.owner_ask_armed = None; }
        else if self.can_interrupt() {
            if appearance::get().skip_chat_confirmations { self.interrupt(window, cx); }
            else { self.confirm = Some(Confirm::Stop); self.confirm_no_ask = false; }
        }
        else { return; }
        cx.stop_propagation();
        cx.notify();
    }

    /// Texto que "Copiar" leva de uma linha de mensagem: o corpo gravado, ou a prévia como está na tela.
    fn copy_text(&self, id: &str) -> Option<String> {
        if id == PREVIEW { return Some(self.visible_preview.text.clone()); }
        if let Some(text) = self.tab_preview_copy_text(id) { return Some(text); }
        self.chat.events.iter().find(|event| event.id == id).map(ChatEvent::body)
    }

    /// Notificação de subagente do Codex: o desfecho no cabeçalho, o relatório em markdown e a notificação crua num
    /// bloco fechado, porque o cartão pode ler errado e o texto original não.
    fn render_codex_card(&mut self, id: &str, event: usize, card: cards::CodexSubagent, markdown: String, cx: &mut Context<Self>) -> AnyElement {
        let failed = card.failed();
        let title = match card.status.as_str() {
            "completed" => activity::web("subagente_card_concluido"),
            _ if failed => activity::web("subagente_card_falhou"),
            status => crate::i18n::tr_web("subagente_card_status", &HashMap::from([("s".to_owned(), status.to_owned())]))
                .unwrap_or_else(|| status.to_owned()),
        };
        // Só os 8 primeiros: o agent_path é um uuid inteiro e come a linha do cabeçalho.
        let short: String = card.agent_path.chars().take(8).collect();
        let raw_key = format!("{id}#raw");
        let open = self.expanded.contains(&raw_key);
        let event = &self.chat.events[event];
        // O cru só aberto, e com o mesmo teto dos detalhes das chamadas.
        let raw = open.then(|| {
            let body = event.body();
            let (shown, clipped) = conversation::clip(body.trim(), DETAIL_MAX);
            let note = clipped.then(|| tr("clipped").replace("{shown}", &DETAIL_MAX.to_string())
                .replace("{total}", &body.trim().chars().count().to_string()));
            (shown.to_owned(), note)
        });
        let time = clock(event.ts);
        let extensions = citation_extensions(id, cx.weak_entity());
        let view = self.text_view_with_extensions(id, id, markdown, extensions.clone(), cx);
        let tint = if failed { theme::danger() } else { theme::muted() };
        let header = div().flex().items_center().gap_2().px_3().py_2().bg(theme::inset())
            .child(Icon::new(IconName::Bot).size_4().flex_shrink_0().text_color(tint))
            .child(div().min_w_0().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(if failed { theme::danger() } else { theme::text() }).child(title))
            .when(!short.is_empty(), |el| el.child(div().flex_shrink_0().px(px(6.)).py(px(1.)).rounded_full().bg(theme::raised())
                .font_family(theme::MONO).text_size(px(10.5)).text_color(theme::muted()).child(short)))
            .when_some(time, |el, time| el.child(div().ml_auto().flex_shrink_0().text_size(px(10.5)).text_color(theme::muted()).child(time)));
        let toggle_key = raw_key.clone();
        let original = self.disclosure(&raw_key, open)
            .child(div().flex_1().text_xs().text_color(theme::muted()).child(activity::web("subagente_card_original")))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(toggle_key.clone(), cx)));
        // Relatório de outra ferramenta num bloco estreito: letra pequena e títulos no tamanho do texto, como no web.
        let report_style = gpui_kit::component::text::TextViewStyle::default().heading_font_size(|level, _| px(if level <= 1 { 13. } else { 12. }));
        let body = div().flex().flex_col().gap_2().px_3().pt_2().pb_3()
            .child(TextView::new(&view).selectable(true).scrollable(false).text_xs().text_color(theme::muted()).style(report_style)
                .code_block_actions(copy_code).on_link_click(open_web_link)
                .markdown_extensions(extensions))
            .child(div().flex().flex_col().pt_1().border_t_1().border_color(theme::border()).child(original)
                .when_some(raw, |el, (raw, note)| el.child(div().px_2().pt_1().font_family(theme::MONO).text_xs().text_color(theme::muted()).child(raw))
                    .when_some(note, |el, note| el.child(div().px_2().pt_1().text_xs().text_color(theme::muted()).child(note)))));
        let row = div().id(SharedString::from(format!("message-{id}"))).w_full().flex()
            .child(div().max_w(relative(0.8)).min_w(px(280.)).flex().flex_col().overflow_hidden().rounded_md().bg(theme::raised())
                .border_1().border_color(if failed { theme::danger().opacity(0.45) } else { theme::border() })
                .child(header).child(body));
        with_copy_menu(row, id.to_owned(), cx.weak_entity())
    }

    fn render_message(&mut self, index: usize, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let id = id.to_owned();
        let mut discard = None;
        let mut baton = None;
        let mut segments = None;
        // "Na conversa" ainda não lida pela CLI: a entrada, se o "Enviar agora" vale (o Codex não corta o turno) e o
        // trecho que identifica a mensagem no rótulo de acessibilidade.
        let mut waiting: Option<(String, bool, String)> = None;
        // Sessão orq: linha do tempo do orquestrador já interpretada pelo backend, desenhada à parte.
        if let Some(&Item::Event(event_index)) = self.conversation.items.get(index).filter(|_| id != PREVIEW) {
            if self.chat.events.get(event_index).is_some_and(|event| event.orq.is_some()) { return self.render_orq_event(&id, event_index, cx); }
        }
        // Texto preparado quando o chat mudou; a prévia usa a fonte que o passo do streaming já montou.
        let (markdown, blank) = if id == PREVIEW {
            let markdown = self.rich.get(&id).map(|rich| rich.source.clone()).unwrap_or_else(|| preview_source(&self.visible_preview));
            (markdown, self.visible_preview.text.trim().is_empty())
        } else {
            let Some(Item::Event(event_index)) = self.conversation.items.get(index) else { return div().into_any_element(); };
            let local;
            let message = match self.prepared.get(&id) {
                Some(message) => message,
                None => { local = prepare_message(&self.chat.events[*event_index], &self.cites.dead); &local }
            };
            let Prepared::Message { markdown, blank, card, refs, .. } = message else { return div().into_any_element(); };
            segments = refs.clone();
            match card.clone() {
                Some(cards::Card::Codex(card)) => return self.render_codex_card(&id, *event_index, card, markdown.clone(), cx),
                Some(cards::Card::Baton(card)) => baton = Some((*event_index, card)),
                None => {}
            }
            (markdown.clone(), *blank)
        };
        let (label, note, note_warning, user, error) = if id == PREVIEW {
            // "Trabalhando" é da linha de baixo, que segue sob o texto chegando.
            (tr("assistant"), None, false, false, false)
        } else {
            let Some(Item::Event(event_index)) = self.conversation.items.get(index) else { return div().into_any_element(); };
            let event = &self.chat.events[*event_index];
            let label = match event.kind.as_str() {
                "user_msg" => tr("you"), _ if event.is_agent_speech() => tr("assistant"), "thinking" => tr("thinking"),
                "tool_use" | "tool_result" => event.tool_name.clone().unwrap_or_else(|| tr("tool")),
                "notice" => event.loaded_skill()
                    .and_then(|skill| crate::i18n::tr_web("notice_skill_loaded", &HashMap::from([("name".to_owned(), skill.name)])))
                    .unwrap_or_else(|| tr("notice")),
                _ => tr("unknown"),
            };
            let problem = self.chat.state.problema.as_deref();
            // Só entrada desistida sai da fila; o backend recusa descartar o que ainda está por entregar.
            if event.desistiu == Some(true) { discard = event.id.strip_prefix("queued-").map(str::to_owned); }
            else if holds_queue(event, problem) {
                if discardable(event, problem) { discard = event.id.strip_prefix("queued-").map(str::to_owned); }
            }
            else if stuck_note(event, problem).is_none() && crate::queue_panel::conversation_waiting(event) {
                waiting = event.id.strip_prefix("queued-").map(|entry| (entry.to_owned(), self.provider().0 != "codex",
                    crate::queue_panel::label_excerpt(event.text.as_deref().unwrap_or(""))));
            }
            let (note, note_warning) = message_delivery_note(event, problem, self.provider().1);
            (label, note, note_warning, event.kind == "user_msg", event.is_error == Some(true))
        };
        // O pedido que abriu o subagente vem de quem o abriu, sem as instruções da filha. Chave de texto própria: a da
        // linha é comparada com o texto inteiro a cada troca de linhas.
        let request = (user && segments.is_none()).then(|| self.subagent_request(&markdown)).flatten();
        let (markdown, text_key) = match &request { Some((_, request)) => (request.clone(), format!("{id}#request")), None => (markdown, id.clone()) };
        let note_color = if note_warning { theme::warning() } else { theme::muted() };
        let busy = self.selected_key().is_some_and(|key| self.flight.busy(&key));
        let discard = discard.map(|entry| Button::new(format!("discard-{id}")).small().ghost().label(tr("queue_discard")).disabled(busy)
            .on_click(cx.listener(move |this, _, _, cx| this.act(Action::Discard(entry.clone()), entry.clone(), cx))));
        let waiting = waiting.map(|(entry, send_now, excerpt)| div().flex().items_center().justify_end().gap_1().min_h(px(24.))
            .text_sm().text_color(theme::muted()).child(tr_shared("queued_conversation_waiting", &[]))
            .when(send_now, |el| el.child("·").child(Button::new(format!("send-now-{id}")).ghost().xsmall()
                .label(tr_shared("queued_conversation_send_now", &[]))
                .accessibility_label(tr_shared("queued_conversation_send_now_message", &[("text", &excerpt)]))
                .text_color(theme::muted()).disabled(busy)
                .on_click(cx.listener(move |this, _, _, cx| this.act(Action::QueueSteer(entry.clone()), entry.clone(), cx))))));
        let task_card = match self.conversation.items.get(index) {
            Some(Item::Event(i)) if user => self.chat.events.get(*i).and_then(|event| event.task_card.clone()),
            _ => None,
        };
        if let Some(card) = task_card {
            let card = self.render_task_card(&id, &card, markdown, cx);
            let row = div().id(SharedString::from(format!("message-{id}"))).w_full().flex().flex_col().items_end().gap_2().child(card)
                .when_some(note, |el, note| el.child(div().flex().items_center().justify_end().gap_2()
                    .child(div().min_w_0().text_sm().text_color(note_color).child(note))
                    .when_some(discard, |el, button| el.child(button))))
                .when_some(waiting, |el, waiting| el.child(waiting));
            return with_copy_menu(row, id, cx.weak_entity());
        }
        // O bastão chega pela fila: o cartão fica no lugar da bolha, e a nota de entrega (com o Descartar) embaixo dele.
        if let Some((event, card)) = baton {
            let card = self.render_baton_card(&id, event, card, cx);
            let row = div().id(SharedString::from(format!("message-{id}"))).w_full().flex().flex_col().gap_2().child(card)
                .when_some(note, |el, note| el.child(div().flex().items_center().gap_2()
                    .child(div().min_w_0().text_sm().text_color(note_color).child(note))
                    .when_some(discard, |el, button| el.child(button))));
            return with_copy_menu(row, id, cx.weak_entity());
        }
        // Conversa sem cartões: usuário em bolha à direita, agente em texto corrido. Só o que não é nenhum dos
        // dois (erro, aviso, formato desconhecido) mantém o rótulo, porque ali o rótulo é informação.
        let plain = id == PREVIEW || (kind_of(&self.conversation.items, index, &self.chat.events) == Some("assistant_msg") && !error);
        // Pele Terminal: o texto do agente (gravado ou chegando) começa com o ponto branco, como no Claude Code.
        let dotted = plain && appearance::get().tool_look == appearance::ToolLook::Terminal;
        let dot_gap = if appearance::conversation_beta() { 16. } else { 8. };
        // Resposta gravada com tabela numérica: o texto vai em trechos, e cada tabela ganha o botão Gráfico.
        // Só o retrato do `sync_tables`, e só com a mesma fonte que está sendo desenhada; a prévia nunca tem gráfico.
        let charted = (plain && id != PREVIEW && appearance::get().table_chart).then(|| self.tables.get(&id)).flatten()
            .filter(|(source, tables)| *source == markdown && !tables.is_empty()).map(|(_, tables)| tables.clone());
        // A dica de citar aponta para a última mensagem quando ela é uma resposta longa: uma linha só leva a âncora.
        let cite_anchor = plain && id != PREVIEW && !self.in_tab_preview && self.tour.tip_pending("cite")
            && matches!(self.conversation.items.get(index), Some(Item::Event(i)) if Some(*i) == self.last_message)
            && markdown.chars().count() >= 400;
        let refs = match self.conversation.items.get(index) {
            Some(Item::Event(i)) if id != PREVIEW => self.chat.events.get(*i).map(attachment_refs).unwrap_or_default(),
            _ => Vec::new(),
        };
        // Na bolha do usuário as imagens saem em miniatura, lado a lado e acima do texto, como no web.
        let peer = match self.conversation.items.get(index) { Some(Item::Event(i)) if user => self.chat.events.get(*i).and_then(peer_of), _ => None };
        let peer_scope = peer.as_ref().map(|peer| peer.scope);
        let peer_head = peer.map(|peer| self.peer_head(&id, peer, cx));
        let (images, refs): (Vec<_>, Vec<_>) = refs.into_iter().partition(|(_, _, image)| user && *image);
        let thumbs = self.render_thumbs(&id, self.selected_key(), images.into_iter().map(|(source, _, _)| source).collect(), cx);
        let ts = match self.conversation.items.get(index) { Some(Item::Event(i)) => self.chat.events.get(*i).and_then(|event| event.ts), _ => None };
        let files = (!refs.is_empty()).then(|| self.render_refs(&id, refs, ts, cx));
        let more_key = format!("{id}#more");
        // Skill injetada: só o rótulo, e o SKILL.md inteiro no "mostrar mais" (como a linha recolhida do web).
        let skill = match self.conversation.items.get(index) {
            Some(Item::Event(i)) if id != PREVIEW => self.chat.events.get(*i).is_some_and(|e| e.skill.is_some()),
            _ => false,
        };
        let long = skill || (user && segments.as_ref().map_or_else(|| long_message(&markdown), |message| message.long));
        let open = self.expanded.contains(&more_key);
        // Letras clicáveis só na última resposta, com o turno encerrado: é ela que espera a escolha.
        let lettered_text = match self.conversation.items.get(index) {
            Some(Item::Event(i)) if plain && id != PREVIEW && !self.in_tab_preview && Some(*i) == self.last_message
                && self.chat.state.state != "working" => self.chat.events.get(*i).and_then(|e| e.text.clone()),
            _ => None,
        };
        let mut inline_letters = false;
        let text: Vec<AnyElement> = match charted {
            None if skill && !open => Vec::new(),
            _ if segments.is_some() => segments.map(|message| self.render_ref_segments(&id, &message, long && !open, cx)).unwrap_or_default(),
            Some(tables) => self.render_charted(&id, &markdown, &tables, cx),
            // Cada pergunta com as letras logo abaixo dela, para responder lendo, sem descer até o fim da resposta.
            None if plain && id != PREVIEW && (!long || open)
                && let Some(pieces) = self.render_lettered_inline(&id, &markdown, lettered_text.is_some(), cx) => {
                inline_letters = true;
                pieces
            }
            None if !blank || (files.is_none() && thumbs.is_none()) => {
                // Os trechos de quando a resposta tinha letras não ficam de sobra: a citação procuraria neles.
                if plain && !self.rich.contains_key(&id) {
                    let prefix = format!("{id}#q");
                    self.rich.retain(|key, rich| rich.row != id || !key.starts_with(&prefix));
                }
                let runner = (plain && id != PREVIEW).then(|| cx.weak_entity());
                // A resposta assentada desenha o Mermaid; a prévia e as outras linhas deixam o bloco como código.
                let extensions = if runner.is_some() { self.answer_extensions(&id, cx) } else { citation_extensions(&id, cx.weak_entity()) };
                let view = self.text_view_with_extensions(&text_key, &id, markdown, extensions.clone(), cx);
                let text = chat_text_runnable(&view, cx, runner.clone(), &id).motion(stream_motion(id == PREVIEW))
                    .markdown_extensions(extensions);
                vec![collapse(text, long, open).into_any_element()]
            }
            None => Vec::new(),
        };
        let lettered = lettered_text.filter(|_| !inline_letters).and_then(|text| self.render_lettered(&id, &text, cx));
        let more = long.then(|| more_button(format!("more-{id}"), open)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(more_key.clone(), cx))));
        // No estilo Etapas, a resposta que fechou o turno deixa a hora e o copiar à vista.
        let closing = plain && id != PREVIEW && steps_look::on() && self.ends_turn(index);
        // Hora e copiar sob a mensagem, só ao passar o mouse; a faixa é reservada para a lista não remedir.
        let actions = (id != PREVIEW && (user || plain)).then(|| {
            let ts = match self.conversation.items.get(index) { Some(Item::Event(i)) => self.chat.events.get(*i).and_then(|e| e.ts), _ => None };
            let (view, copy_id) = (cx.weak_entity(), id.clone());
            // Com o ponto da pele Terminal, a hora alinha com o texto, como na PWA.
            div().h(px(24.)).flex().items_center().gap_1().when(dotted, |el| el.pl(px(7. + dot_gap)))
                .map(|el| if closing { el.justify_between() } else { el.opacity(0.).group_hover(ROW_GROUP, |s| s.opacity(1.)) })
                .when(cite_anchor, |el| popup::anchor(el, crate::tour::anchors::CITE))
                .when_some(stamp(ts), |el, at| el.child(div().text_xs().text_color(theme::faint()).child(at)))
                .child(CopyButton {
                    id: SharedString::from(format!("copy-{id}")).into(),
                    value: std::rc::Rc::new(move |cx| view.upgrade().and_then(|view| view.read(cx).copy_text(&copy_id)).unwrap_or_default()),
                    labeled: closing,
                })
        });
        let content = conversation_text(div().flex().flex_col().gap_2(), user)
            .when(!user && !plain, |el| el.child(message_label(label, error)))
            .when_some(peer_head, |el, head| el.child(head))
            .when_some(thumbs, |el, thumbs| el.child(thumbs))
            .children(text)
            .when_some(more, |el, more| el.child(more))
            .when_some(files, |el, files| el.child(files))
            .when_some(lettered, |el, lettered| el.child(lettered));
        let landing = self.send_targets_bubble(&id).then(|| self.flight_places.clone());
        // Na linha do usuário o aviso ocupa a faixa de ações: a bolha local, a da fila e a gravada têm a mesma altura,
        // e a troca de uma pela outra não mexe a conversa.
        let note_in_strip = user && (note.is_some() || waiting.is_some());
        let row = div().id(SharedString::from(format!("message-{id}"))).group(ROW_GROUP).w_full().flex().flex_col().gap_2()
            .when(!user && plain && appearance::conversation_beta(), |el| el.gap(px(4.)))
            .map(|el| if user { el.items_end().child(match peer_scope {
                    Some(scope) => peer_bubble(content, scope),
                    None if let Some((parent, _)) = &request => linked_subagents::request_bubble(parent, content),
                    // A bolha em que a mensagem enviada pousa diz onde está.
                    None => user_bubble(content).when_some(landing, |el, places| el.relative().child(send_flight::record(&places, |p| &p.bubble))),
                }) }
                else if dotted { el.child(terminal_look::assistant_text_row(content, conversation_line(false)).gap(px(dot_gap))) }
                else { el.child(content) })
            .when_some(note, |el, note| el.child(div().flex().items_center().gap_2().when(user, |el| el.justify_end().min_h(px(24.)))
                .child(div().min_w_0().text_sm().text_color(note_color).child(note))
                .when_some(discard, |el, button| el.child(button))))
            .when_some(waiting, |el, waiting| el.child(waiting))
            .when_some(actions.filter(|_| !note_in_strip), |el, actions| el.child(actions))
            // A prévia guarda o lugar da faixa de ações: virar a resposta gravada não muda a altura da linha.
            .when(id == PREVIEW, |el| el.child(div().h(px(24.))));
        with_copy_menu(row, id, cx.weak_entity())
    }
}

// Copiar sai da vista e mora no menu de contexto (e no Ctrl+Shift+C para a última resposta). O texto é lido no
// clique, não copiado a cada quadro.
fn with_copy_menu(row: Stateful<Div>, id: String, view: WeakEntity<Hangar>) -> AnyElement {
    let copy_label = tr("copy_message");
    row.context_menu(move |menu, window, cx| {
        // Com a seleção dentro desta resposta, o menu também cita.
        let cite = quotes::cite_menu_item(&view, &id, window, cx);
        let (view, id) = (view.clone(), id.clone());
        sidebar::menu_style(menu).item(PopupMenuItem::new(copy_label.clone()).icon(IconName::Copy)
            .on_click(move |_, _, cx| {
                let text = view.upgrade().and_then(|view| view.read(cx).copy_text(&id));
                if let Some(text) = text { cx.write_to_clipboard(ClipboardItem::new_string(text)); }
            }))
            .when_some(cite, |menu, item| menu.item(item))
    }).into_any_element()
}

pub(crate) fn open_web_link(url: &SharedString, event: &ClickEvent, window: &mut Window, cx: &mut App) {
    let modifiers = event.modifiers();
    links::open_link(url, modifiers.control || modifiers.platform, window, cx);
}

fn citation_extensions(row: &str, owner: WeakEntity<Hangar>) -> gpui_kit::base::text::MarkdownExtensions {
    use gpui_kit::base::text::{markdown_ast, MarkdownExtensions, MarkdownNode, MarkdownParseContext, MarkdownPlugin};
    struct Citations { row: String, owner: WeakEntity<Hangar> }
    impl MarkdownPlugin for Citations {
        fn name(&self) -> &str { "file-citation" }
        fn parse(&self, node: &markdown_ast::Node, context: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
            let markdown_ast::Node::Link(link) = node else { return None; };
            let (path, line) = composer::citation_target(&link.url)?;
            let text = composer::citation_text(&path, line);
            Some(MarkdownNode::new(self.name(), (path, line)).text(text).markdown(context.node_source(node).unwrap_or_default().to_owned()))
        }
        fn render(&self, node: &MarkdownNode, _: &mut Window, cx: &mut App) -> impl IntoElement {
            let (path, line) = node.data::<(String, Option<u32>)>().unwrap().clone();
            let owner = self.owner.clone();
            let label = format!("{}{}", composer::basename(&path), line.map(|n| format!(":{n}")).unwrap_or_default());
            let title = tr("citation_open").replace("{path}", node.as_text());
            let chip = Button::new(format!("citation-{}-{}", self.row, node.source_range().map_or(0, |range| range.start)));
            let chip = if theme::before_themes() { chip.small().outline() } else {
                chip.custom(ButtonCustomVariant::new(cx).color(theme::inline_code().1).foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
                    .h(px(20.)).px(px(6.)).rounded(px(5.)).border_1().border_color(theme::border_strong())
                    .font_family(theme::ui_font()).text_size(px(12.))
            };
            chip.tooltip(title.clone()).accessibility_label(title)
                .child(crate::fileicons::citation_icon(composer::basename(&path)))
                .child(div().min_w_0().whitespace_nowrap().text_ellipsis().child(label))
                .on_click(move |_, window, cx| {
                    let _ = owner.update(cx, |this, cx| this.open_file(path.clone(), line, window, cx));
                })
        }
    }
    MarkdownExtensions::default().plugin(Citations { row: row.to_owned(), owner }).plugin(model_mention::ModelTags { row: row.to_owned() })
}

fn shell_code_language(lang: Option<&str>) -> bool {
    lang.is_some_and(|lang| matches!(lang.to_ascii_lowercase().as_str(), "bash" | "sh" | "zsh" | "fish" | "shell" | "powershell" | "ps1" | "pwsh"))
}

/// Markdown da conversa. É o `TextView` do gpui-base porque o do componente não repassa os campos que só a
/// conversa liga (marcador em coluna, faixa de linguagem).
fn chat_text(view: &Entity<TextViewState>, cx: &App) -> gpui_kit::base::TextView {
    gpui_kit::base::TextView::new(view).selectable(true).scrollable(false).style(theme::conversation_markdown(cx))
        .code_block_actions(copy_code).on_link_click(open_web_link)
}

fn chat_text_runnable(view: &Entity<TextViewState>, cx: &App, runner: Option<WeakEntity<Hangar>>, row: &str) -> gpui_kit::base::TextView {
    let text = chat_text(view, cx);
    let Some(owner) = runner else { return text };
    let row = row.to_owned();
    text.code_block_actions(move |block, window, cx| {
        let code = block.code().to_string();
        let language = block.lang().map(|lang| lang.to_string());
        let can_run = shell_code_language(language.as_deref()) && !code.trim().is_empty() && code.len() <= 4096;
        let owner = owner.clone();
        div().flex().items_center().gap(px(4.))
            .when(can_run, |el| el.child(Button::new(format!("run-block-{row}-{}", block.span.as_ref().map_or(0, |span| span.start)))
                .ghost().xsmall().label(tr("code_run")).accessibility_label(tr("code_run_aria"))
                .on_click(move |_, _, cx| { let _ = owner.update(cx, |this, cx| this.run_code_command(code.clone(), language.clone(), cx)); })))
            .child(copy_code(block, window, cx))
    })
}

/// Grupo de hover da linha da mensagem: a faixa de hora e copiar acende com ele.
const ROW_GROUP: &str = "message-row";

/// Recuo e coluna de uma linha da conversa; mensagem tem mais ar em cima e embaixo.
/// Linha logo depois de um cartão que não é outro cartão, ou do bloco de trabalho: sem respiro ela encosta no fundo dele.
/// Entra na assinatura da linha, para a altura medida acompanhar quando o cartão chega antes dela.
/// `hidden` diz quais eventos não têm altura: a linha à vista antes deles é a que conta.
fn after_card(items: &[Item], events: &[ChatEvent], index: usize, hidden: impl Fn(&ChatEvent) -> bool) -> bool {
    let card = |item: &Item| match item {
        Item::Agents { .. } => true,
        Item::Tool(t) => conversation::opens_card(events, *t),
        _ => false,
    };
    let Some(now) = items.get(index) else { return false };
    let Some(before) = items[..index].iter().rev().find(|item| !collapsed(item, events, &hidden)) else { return false };
    if work_item(before, events) { !work_item(now, events) } else { card(before) && (work_item(now, events) || !card(now)) }
}

fn collapsed(item: &Item, events: &[ChatEvent], hidden: impl Fn(&ChatEvent) -> bool) -> bool {
    matches!(item, Item::Event(i) if events.get(*i).is_some_and(hidden))
}

/// Mensagem que ainda não está no transcript: a gravada entra no lugar dela com a mesma altura.
fn tail_message(id: &str) -> bool { id == PREVIEW || id == send_flight::LOCAL_SEND }

/// O trabalho do agente: ferramentas, pensamento e subagentes. Página, Computer Use e sessão ligada têm cartão próprio, e
/// no visual Chips as chamadas já vêm na tabela delas.
fn work_item(item: &Item, events: &[ChatEvent]) -> bool {
    if theme::before_themes() { return false; }
    let chips = || appearance::get().tool_look == appearance::ToolLook::Chips;
    let linked = |t: &Tool| conversation::linked_call(events, *t).is_some();
    match item {
        Item::Tool(t) if events.get(t.call).is_some_and(|call| conversation::is_agent_call(call.tool_name.as_deref())) => !linked(t),
        Item::Tool(t) => !conversation::opens_card(events, *t) && !chips(),
        Item::Group { tools, .. } => !chips() || conversation::has_visible_thinking(events, tools),
        Item::Agents { tools, .. } => !tools.iter().any(linked),
        _ => false,
    }
}

/// As pontas do bloco de trabalho, onde ele arredonda. A altura da linha não depende das vizinhas: elas mudam sem que
/// esta seja medida de novo.
#[derive(Clone, Copy)]
struct WorkEdges { first: bool, last: bool }

const WORK_PAD: f32 = 4.;

/// Recuo da linha ao vivo no bloco: a bolinha fica na coluna dos ícones das outras linhas.
pub(super) const WORK_LINE_INSET: f32 = 7.;

fn work_frame(inner: AnyElement, WorkEdges { first, last }: WorkEdges) -> Div {
    let block = div().w_full().px(px(6.)).py(px(WORK_PAD)).bg(theme::work_fill())
        .when(first, |el| el.rounded_t(px(12.))).when(last, |el| el.rounded_b(px(12.))).child(inner);
    div().w_full().px(px(16.)).flex().justify_center().child(column_box().px(px(column_padding())).child(block))
}

/// O trilho da linha na conversa nova: `top` liga à linha de cima e `bottom` à de baixo (ou à linha do turno); `dot` é a altura do centro do ponto dentro da coluna
/// (sem o respiro da linha), em volta do qual o traço se interrompe. `above` é o respiro
/// extra em cima da linha depois de um cartão.
#[derive(Clone, Copy)]
struct Rail { top: bool, bottom: bool, dot: f32, above: f32 }

/// Vão do traço em volta do ponto, de cada lado do centro.
const RAIL_GAP: f32 = 7.;

fn row_frame(inner: AnyElement, message: bool, rail: Option<Rail>) -> Div {
    let pad = if message { 8. } else { 2. };
    // O traço mora na coluna, mas cobre também o respiro de cima e de baixo da linha, que fica fora dela: assim o ponto
    // e o traço usam a mesma origem e duas linhas seguidas se encontram.
    let line = || div().absolute().left(px(column_padding() + 3.)).w(px(1.)).bg(theme::text().alpha(0.10));
    let rail = rail.map(|rail| {
        let top = if rail.top { -(pad + rail.above) } else { 0. };
        [
            rail.top.then(|| line().top(px(top)).h(px((rail.dot - RAIL_GAP - top).max(0.)))),
            rail.bottom.then(|| line().top(px(rail.dot + RAIL_GAP)).bottom(px(-pad))),
        ].into_iter().flatten().collect::<Vec<_>>()
    }).unwrap_or_default();
    div().w_full().px(px(16.)).py(px(pad))
        .flex().justify_center()
        .child(column_box().relative().px(px(column_padding())).children(rail).child(inner))
}

/// A conversa ainda sem histórico: turnos fantasmas no formato das linhas (pergunta em bolha à direita, resposta em
/// linhas à esquerda), colados no fim como a lista. Cada peça só aparece depois da espera do `Skeleton`, então sessão
/// rápida não pisca.
fn render_history_skeleton() -> Div {
    const TURNS: [(f32, [f32; 3]); 3] = [(180., [0.94, 0.88, 0.52]), (260., [0.9, 0.97, 0.7]), (140., [0.86, 0.62, 0.0])];
    let mut row = 0;
    let turns = TURNS.iter().enumerate().map(|(turn, (bubble, lines))| {
        let user = chrome::Skeleton::new(("history-skeleton-user", turn)).row(row).w(px(*bubble)).h(px(38.)).rounded(px(18.));
        row += 1;
        let answer = lines.iter().enumerate().filter(|(_, width)| **width > 0.).map(|(line, width)| {
            row += 1;
            chrome::Skeleton::new(("history-skeleton-line", turn * 3 + line)).row(row).w(relative(*width)).h(px(12.)).rounded(px(4.))
        }).collect::<Vec<_>>();
        div().flex().flex_col().gap(px(14.)).child(div().flex().justify_end().child(user))
            .child(div().flex().flex_col().gap(px(9.)).children(answer))
    }).collect::<Vec<_>>();
    div().flex_1().min_h_0().flex().flex_col().justify_end().pb(px(20.)).overflow_hidden()
        .child(in_column(div().flex().flex_col().gap(px(28.)).children(turns)))
}

/// Recuo da bolha do usuário (lados, em cima), na proporção do desenho: 18 e 14 px para letra de 15,5.
fn user_bubble_padding() -> (f32, f32) {
    let scale = scaled_metrics(true).0 / 15.5;
    ((18. * scale).round(), (14. * scale).round())
}

/// Bolha do usuário, na conversa, no subagente e na miniatura das novidades.
pub(crate) fn user_bubble(content: impl IntoElement) -> Div {
    let (pad_x, pad_y) = user_bubble_padding();
    div().max_w(relative(0.78)).px(px(pad_x)).py(px(pad_y)).rounded(px(18.)).rounded_br(px(5.)).bg(theme::user_bubble())
        .child(content)
}

/// Recado de outra sessão com a cor de quem manda: accent (1:1), âmbar (grupo), neutro (app), como no web.
fn peer_bubble(content: impl IntoElement, scope: cards::PeerScope) -> Div {
    let tint = peer_tint(scope);
    let fill = if scope == cards::PeerScope::Peer { theme::accent_dim() } else { tint.opacity(0.12) };
    user_bubble(content).bg(fill).border_1().border_color(tint)
}

fn peer_tint(scope: cards::PeerScope) -> Hsla {
    match scope { cards::PeerScope::Peer => theme::accent(), cards::PeerScope::Group => theme::warning(), cards::PeerScope::Panel => theme::muted(), cards::PeerScope::External => theme::danger() }
}

/// Recado de outra sessão numa mensagem do usuário, lido da legenda (os anexos ficam de fora).
fn peer_of(event: &ChatEvent) -> Option<cards::PeerMessage> {
    let body = event.body();
    cards::peer_message(&composer::parse_marked(&body).map(|m| m.caption).unwrap_or(body))
}

/// Mensagem longa do usuário (mais de 5 linhas ou 400 caracteres) recolhe, para um log colado não virar bloco sem fim.
fn long_message(source: &str) -> bool { source.lines().count() > 5 || source.chars().count() > 400 }

/// Texto recolhido em 5 linhas enquanto a mensagem longa está fechada.
fn collapse(text: gpui_kit::base::TextView, long: bool, open: bool) -> gpui_kit::base::TextView {
    if long && !open { text.max_lines(5) } else { text }
}

fn more_button(id: impl Into<ElementId>, open: bool) -> Button {
    Button::new(id).ghost().xsmall().label(tr(if open { "show_less" } else { "show_more" }))
        .icon(if open { IconName::ChevronUp } else { IconName::ChevronDown })
}

/// Copiar da faixa de hover: o comportamento do `Clipboard` do kit (✓ por 2 s), mas fora da ordem do Tab, porque a faixa só aparece com o mouse (pelo
/// teclado, copiar segue no menu de contexto e no Ctrl+Shift+C). O texto é lido no clique.
#[derive(IntoElement)]
struct CopyButton { id: ElementId, value: std::rc::Rc<dyn Fn(&App) -> String>, labeled: bool }

impl RenderOnce for CopyButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let copied = window.use_keyed_state(self.id.clone(), cx, |_, _| false);
        let done = *copied.read(cx);
        let value = self.value;
        Button::new(self.id).ghost().xsmall().tab_stop(false).tooltip(tr("copy_message"))
            .icon(if done { IconName::Check } else { IconName::Copy })
            .when(self.labeled, |el| el.label(tr(if done { "capsule_copied" } else { "copy" })))
            .when(!done, |el| el.on_click(move |_, _, cx| {
                cx.stop_propagation();
                cx.write_to_clipboard(ClipboardItem::new_string(value(cx)));
                copied.update(cx, |copied, cx| { *copied = true; cx.notify(); });
                let copied = copied.clone();
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(Duration::from_secs(2)).await;
                    _ = copied.update(cx, |copied, cx| { *copied = false; cx.notify(); });
                }).detach();
            }))
    }
}

/// Hora da mensagem: só "HH:MM" se for de hoje, com o dia antes se não for.
fn stamp(ts: Option<f64>) -> Option<String> { stamp_on(ts, chrono::Local::now().date_naive()) }

/// O dia de hoje vem de fora: o teste fixa o dia em vez de ler o relógio.
fn stamp_on(ts: Option<f64>, today: chrono::NaiveDate) -> Option<String> {
    use chrono::{Datelike, Local, TimeZone, Timelike};
    let at = Local.timestamp_opt(ts.filter(|ts| ts.is_finite() && *ts > 0.)? as i64, 0).single()?;
    let time = format!("{:02}:{:02}", at.hour(), at.minute());
    if at.date_naive() == today { return Some(time); }
    let day = tr("message_date").replace("{d}", &format!("{:02}", at.day())).replace("{m}", &format!("{:02}", at.month()));
    Some(format!("{day} {time}"))
}

fn copy_code(block: &gpui_kit::base::text::CodeBlock, _: &mut Window, _: &mut App) -> gpui_kit::component::clipboard::Clipboard {
    gpui_kit::component::clipboard::Clipboard::new("copy").xsmall().value(block.code()).tooltip(activity::web("comum_copiar_codigo"))
}

/// Resposta chegando: cada pedaço esmaece por palavra em 250 ms, e a resposta assentada não anima.
fn stream_motion(live: bool) -> gpui_kit::base::TextViewMotion {
    let motion = gpui_kit::base::TextViewMotion::default();
    if !live { return motion; }
    motion.with_stream_fade(Duration::from_millis(250)).with_stream_fade_stagger(Duration::from_millis(20))
        .with_stream_fade_easing(gpui_kit::base::Easing::EaseOut)
}

/// O começo do rodapé da pergunta, com o aviso de pronto; quem chama põe os botões.
pub(crate) fn ask_footer(ready: bool) -> Div {
    div().flex().flex_wrap().items_center().gap_2()
        // Largura mínima faz o aviso descer para uma linha própria no painel estreito, em vez de virar uma letra por linha.
        .child(div().flex_1().min_w(px(120.)).text_xs().text_color(theme::muted()).child(tr(if ready { "ask_ready" } else { "ask_incomplete" })))
}

// A barra fica no recuo à direita do conteúdo, sem cobrir controles; o modo Always mostra que há mais abaixo.
/// A linha inteira da opção é o controle: rótulo, descrição e prévia recebem o clique e o foco do teclado dele.
pub(crate) fn ask_option<E: Styled + InteractiveElement + ParentElement + IntoElement>(control: E, option: &AskOption, selected: bool, busy: bool) -> E {
    // Linha sem caixa em volta: só a escolhida ganha fundo e borda, o que a separa das outras de relance.
    control.w_full().px_2().py_1p5().rounded_lg().border_1()
        .border_color(if selected { theme::accent().opacity(0.6) } else { transparent_black() })
        .when(selected, |el| el.bg(theme::accent_dim()))
        .when(!busy, |el| el.cursor_pointer())
        .when(!busy && !selected, |el| el.hover(|style| style.bg(theme::hover())))
        .child(div().text_size(rems(0.8125)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(questions::color_text(&option.label, "opt")))
        .when(!option.description.is_empty(), |el| el.child(div().text_xs().text_color(theme::text().opacity(0.78)).child(questions::color_text(&option.description, "desc"))))
        .when_some(option.preview.clone().filter(|p| !p.is_empty()), |el, preview| el.child(div().mt_1().p_2().rounded_md().bg(theme::raised())
            .font_family(crate::theme::MONO).text_xs().whitespace_nowrap().overflow_x_hidden().child(questions::question_text(&preview, "preview"))))
}

/// Quadros seguidos que a fileira de abas dos mods espera pela geometria antes de desistir.
const TAB_SCROLL_WAITS: u8 = 3;

fn scrolled(id: &'static str, handle: &ScrollHandle, max: f32, content: impl IntoElement) -> AnyElement {
    div().relative()
        .child(div().id(id).max_h(px(max)).overflow_y_scroll().track_scroll(handle).pr_4().child(content))
        .child(div().absolute().inset_0().child(Scrollbar::vertical(handle).mode(ScrollbarMode::Always)))
        .into_any_element()
}

// Anexos da mensagem: marcadores do compositor e imagens do transcript (usuário) ou caminhos citados (assistente).
fn attachment_refs(event: &ChatEvent) -> Vec<(Source, String, bool)> {
    let body = event.body();
    let mut refs = Vec::new();
    match event.kind.as_str() {
        "user_msg" => {
            let pasted = event.image_count.unwrap_or(0) as usize;
            if let Some(marked) = composer::parse_marked(&body) {
                let images = marked.files.iter().filter(|(image, _)| *image).count();
                // Caminho escrito e foto no transcript: a mesma imagem sairia duas vezes.
                let mut skip = if marked.image_marks == images { pasted.min(images) } else { 0 };
                let mut kept: Vec<_> = marked.files.into_iter().rev().filter(|(image, _)| {
                    if *image && skip > 0 { skip -= 1; false } else { true }
                }).collect();
                kept.reverse();
                for (image, name) in kept {
                    // SVG sobe marcado como arquivo, mas tem prévia como as fotos.
                    let image = (image && composer::image_format(&name).is_some()) || composer::extension(&name) == "svg";
                    refs.push((Source::Upload(name.clone()), name, image));
                }
            }
            for i in 0..pasted { refs.push((Source::Transcript(event.id.clone(), i), format!("imagem-{}.png", i + 1), true)); }
        }
        _ if event.is_agent_speech() => {
            refs.extend(composer::cited_paths(&body).into_iter().map(cited_ref));
            for url in composer::image_urls(&body) { refs.push((Source::Remote(url.clone()), composer::url_name(&url).to_owned(), true)); }
        }
        _ => {}
    }
    refs
}

/// SendUserFile é como o agente põe um arquivo diante da pessoa: o caminho vai em `files`.
pub(super) fn sends_files(call: &ChatEvent) -> bool {
    call.tool_name.as_deref().is_some_and(|name| name.eq_ignore_ascii_case("senduserfile"))
}

/// Arquivos citados na entrada da ferramenta: o que o Read leu e o que o SendUserFile mandou. O transcript não traz os
/// bytes; o caminho citado vem pelo `/file` (regra do web).
pub(super) fn tool_file_refs(call: &ChatEvent) -> Vec<(Source, String, bool)> {
    let input = call.tool_input.as_ref();
    let read = call.tool_name.as_deref().is_some_and(|name| name.eq_ignore_ascii_case("read"));
    let paths: Vec<&str> = match call.tool_name.as_deref() {
        _ if read => vec![crate::editdiff::input_path(input)],
        _ if sends_files(call) => input.and_then(|i| i.get("files")).and_then(|f| f.as_array())
            .map(|files| files.iter().filter_map(|f| f.as_str()).collect()).unwrap_or_default(),
        _ => Vec::new(),
    };
    // csv/txt lidos são texto: o cartão da ferramenta já mostra o conteúdo.
    paths.into_iter().flat_map(composer::cited_paths).filter(|path| !(read && composer::is_text_data(path))).map(cited_ref).collect()
}

pub(crate) fn reveal_box() -> Div { div().relative().max_w(px(320.)).max_h(px(240.)).rounded_md().overflow_hidden() }

/// A miniatura no ponto `t` da abertura: a máscara abre até 70% do tempo; o resto troca o quadro reduzido pelo nítido.
pub(crate) fn reveal_layers(el: Div, picture: &Arc<RenderImage>, frames: &[Arc<RenderImage>], t: f32) -> Div {
    let k = ((t / 0.7 * frames.len() as f32) as usize).min(frames.len() - 1);
    let sharp = ((t - 0.7) / 0.3).clamp(0., 1.);
    el.child(img(picture.clone()).max_w(px(320.)).max_h(px(240.)).object_fit(ObjectFit::Contain).opacity(sharp))
        .child(img(frames[k].clone()).absolute().inset_0().size_full().object_fit(ObjectFit::Contain).opacity(1. - sharp))
}

/// Caixa da miniatura citada que ainda carrega: duas faixas de brilho de larguras e fases diferentes cruzam a caixa,
/// e o cruzamento delas ondula. Com movimento reduzido, fica parada.
pub(crate) fn loading_thumb(id: &str, still: bool) -> AnyElement {
    const W: f32 = 160.;
    let boxed = div().relative().overflow_hidden().w(px(W)).h(px(96.)).rounded_md().bg(theme::raised())
        .flex().items_center().justify_center().text_xs().text_color(theme::muted()).child(tr("media_loading"));
    if still || !chrome::window_active() { return boxed.into_any_element(); }
    let band = |key: &str, width: f32, glow: f32, phase: f32| {
        let (clear, lit) = (theme::text().alpha(0.), theme::text().alpha(glow));
        div().absolute().top_0().bottom_0().w(px(width)).flex()
            .child(div().flex_1().bg(linear_gradient(90., linear_color_stop(clear, 0.), linear_color_stop(lit, 1.))))
            .child(div().flex_1().bg(linear_gradient(90., linear_color_stop(lit, 0.), linear_color_stop(clear, 1.))))
            .with_animation(SharedString::from(format!("thumb-loading-{key}-{id}")), Animation::new(LOADING_SWEEP).repeat(),
                move |el, t| el.left(px(-width + (t + phase).fract() * (W + width))))
    };
    boxed.child(band("wide", 120., 0.05, 0.)).child(band("narrow", 56., 0.07, 0.45)).into_any_element()
}

/// Cartão de um arquivo que não tem prévia (pdf, planilha, zip, texto): ícone, nome, extensão ou o estado do último
/// Abrir/Baixar, e os dois botões. Enquanto baixa, os botões dão lugar ao anel do progresso, que cancela no clique; na
/// falha, Baixar vira Tentar de novo. `page`: o "Abrir no navegador" do HTML citado, que vai ao navegador da sessão,
/// nunca ao do sistema. `play`: o "Tocar" do vídeo, no player do app. `still`: movimento reduzido, o anel sem tamanho
/// conhecido não gira.
#[allow(clippy::too_many_arguments)]
fn file_card(row: &str, n: usize, name: &str, state: Option<FileCard>, openable: bool,
    page: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>>, play: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static, save: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cancel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static, still: bool) -> AnyElement {
    let web = activity::web;
    let busy = FileCard::busy(state.as_ref());
    let failed = matches!(state, Some(FileCard::Missing | FileCard::Failed(_)));
    let ext = composer::extension(&name).to_uppercase();
    let progress = match &state { Some(FileCard::Downloading { done, total }) => Some((*done, *total)), _ => None };
    let (detail, color, role) = match &state {
        None => (ext, theme::faint(), None),
        Some(FileCard::Downloading { done, total }) => (downloading_label(*done, *total), theme::muted(), Some(Role::Status)),
        Some(FileCard::Busy) => (web("file_card_downloading"), theme::muted(), Some(Role::Status)),
        Some(FileCard::Saved(_)) => (web("file_card_saved"), theme::success_text(), Some(Role::Status)),
        Some(FileCard::Empty) => (web("file_card_empty"), theme::warning_text(), Some(Role::Status)),
        Some(FileCard::Missing) => (web("file_card_missing"), theme::warning_text(), Some(Role::Alert)),
        Some(FileCard::Failed(error)) => (format!("{} · {error}", web("file_card_failed")), theme::warning_text(), Some(Role::Alert)),
        Some(FileCard::PageFailed(error)) => (format!("{} · {error}", tr("file_card_page_failed")), theme::warning_text(), Some(Role::Alert)),
    };
    let save_label = web(if failed { "file_card_retry" } else { "file_card_download" });
    let saved = match &state { Some(FileCard::Saved(path)) => Some(path.clone()), _ => None };
    // Largura do pai, com teto: na bolha do usuário o nome trunca em vez de empurrar o botão para fora.
    div().id(SharedString::from(format!("file-card-{row}-{n}"))).w_full().max_w(px(420.)).flex().items_center().gap_3()
        .px_3().py_2().rounded_lg().border_1().border_color(theme::control_border())
        .when(!theme::before_themes(), |el| el.bg(theme::boxed()).font_family(theme::ui_font()))
        .child(crate::fileicons::citation_icon(name).size_6())
        .child(div().flex_1().min_w_0().flex().flex_col()
            .child(div().truncate().text_sm().text_color(theme::text()).child(name.to_owned()))
            .child(div().id(SharedString::from(format!("file-card-state-{row}-{n}"))).truncate().text_xs().text_color(color)
                .when_some(role, |el, role| el.role(role)).child(detail)))
        .when_some(progress, |el, (done, total)| el.child(cancel_ring(&format!("{row}-{n}"), done, total, still, cancel)))
        .when(progress.is_none(), |el| el
            .when_some(play, |el, play| el.child(Button::new(SharedString::from(format!("play-{row}-{n}"))).ghost().xsmall()
                .icon(IconName::Play).label(tr("video_play")).disabled(busy).on_click(play)))
            .when(openable, |el| el.child(Button::new(SharedString::from(format!("open-{row}-{n}"))).ghost().xsmall()
                .label(web("file_card_open")).disabled(busy).on_click(open)))
            .when_some(page, |el, page| el.child(Button::new(SharedString::from(format!("page-{row}-{n}"))).ghost().xsmall()
                .label(tr("file_card_open_browser")).disabled(busy).on_click(page)))
            .when_some(saved, |el, path| el.child(reveal_button(&format!("{row}-{n}"), path)))
            .child(Button::new(SharedString::from(format!("save-{row}-{n}"))).outline().xsmall().icon(IconName::Download)
                .label(save_label).disabled(busy).on_click(save)))
        .into_any_element()
}

/// "baixando 42% de 24,6 MB · toque para cancelar"; sem tamanho do servidor, só o que já chegou.
fn downloading_label(done: u64, total: Option<u64>) -> String {
    let english = crate::i18n::english();
    match (api::download::percent(done, total), total) {
        (Some(pct), Some(total)) => tr("file_card_downloading_pct").replace("{pct}", &pct.to_string())
            .replace("{size}", &api::download::size_label(total, english)),
        _ => tr("file_card_downloading_amount").replace("{done}", &api::download::size_label(done, english)),
    }
}

/// O anel do progresso com o ✕ no meio: o clique cancela a transferência.
fn cancel_ring(id: &str, done: u64, total: Option<u64>, still: bool, cancel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyElement {
    let label = tr("file_card_cancel");
    div().id(SharedString::from(format!("cancel-download-{id}"))).relative().flex_shrink_0().size(px(30.)).rounded_full()
        .cursor_pointer().focusable().tab_stop(true).role(Role::Button).aria_label(label.clone())
        .border_1().border_color(transparent_black()).focus_visible(|el| el.border_color(theme::accent_focus()))
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(window, cx))
        .on_click(cancel)
        .child(chrome::progress_ring(SharedString::from(format!("download-ring-{id}")), api::download::share(done, total), 30., 3., still))
        .child(div().absolute().top_0().left_0().size_full().flex().items_center().justify_center()
            .child(chrome::small_icon(IconName::Close, 12., theme::text())))
        .into_any_element()
}

/// "Mostrar na pasta" do arquivo baixado: o gerenciador de arquivos do sistema com ele marcado (a GPUI faz isso nos
/// três sistemas).
fn reveal_button(id: &str, path: PathBuf) -> Button {
    Button::new(SharedString::from(format!("reveal-{id}"))).ghost().xsmall().icon(IconName::FolderOpen)
        .label(tr("file_card_show_in_folder")).on_click(move |_, _, cx| cx.reveal_path(&path))
}

/// Caminho citado como anexo: o nome que aparece embaixo e se ele abre como imagem.
fn cited_ref(path: String) -> (Source, String, bool) {
    let name = composer::basename(&path).to_owned();
    let image = composer::previewable(&name);
    (Source::Cited(path), name, image)
}

// Anexo que saiu do campo: tira a imagem inteira do cache de assets e do atlas da GPU, que não a soltam sozinhos.
fn release_image(image: Arc<Image>, window: &mut Window, cx: &mut App) {
    if let Some(render) = image.clone().get_render_image(window, cx) { cx.drop_image(render, Some(window)); }
    image.remove_asset(cx);
}

impl Hangar {
    /// Barra lateral na caixa dela: a lista cheia, o trilho, ou os dois se trocando enquanto a largura anda.
    fn render_sidebar(&self, selected_name: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let full = appearance::get().full_sidebar_width();
        match self.rail_progress() {
            None if self.rail() => self.nav_frame(sidebar::RAIL_WIDTH, false, self.render_nav_rail(selected_name, cx), None),
            None => self.nav_frame(full, true, self.render_sidebar_full(selected_name, window, cx), Some(self.nav_resize_handle(full, cx))),
            Some(p) => {
                // A lista cheia sai nos primeiros 60% e o trilho entra nos últimos 60%, os dois presos à esquerda e cortados
                // pela caixa que anda: a lista parece deslizar para baixo da borda, e o trilho, sair dela.
                let (out, into) = (1. - (p / 0.6).min(1.), ((p - 0.4) / 0.6).clamp(0., 1.));
                let layer = |width: f32, opacity: f32, content: AnyElement| div().absolute().top_0().left_0().h_full().w(px(width))
                    .flex().flex_col().opacity(opacity).child(content);
                let both = div().size_full().relative().overflow_hidden()
                    .child(layer(full, out, self.render_sidebar_full(selected_name, window, cx)))
                    .child(layer(sidebar::RAIL_WIDTH, into, self.render_nav_rail(selected_name, cx)));
                self.nav_frame(self.nav_width(), p < 0.5, both.into_any_element(), None)
            }
        }
    }

    /// A caixa da barra: fundo, borda, cantos e sombra do painel solto, na largura dada. `full` é a lista cheia, que no
    /// modo Conversas tem fundo e borda próprios.
    fn nav_frame(&self, width: f32, full: bool, content: AnyElement, handle: Option<AnyElement>) -> AnyElement {
        let a = appearance::get();
        let conversations = full && a.navigation == appearance::Navigation::Conversations;
        let (surface, _, _, border) = theme::conversation_sidebar();
        let floating = a.panels == appearance::Panels::Floating;
        // Durante a troca as duas formas são camadas soltas, que não dão altura: a caixa ocupa a coluna inteira.
        let fit_content = floating && a.sidebar_height == appearance::SidebarHeight::Content && self.rail_progress().is_none();
        let panel = chrome::glass_panel(div().w(px(width)).flex_shrink_0().flex().flex_col().bg(if conversations { surface } else { theme::chrome() })
            // A linha da janela estica os filhos; "Só o conteúdo" solta a barra do fundo.
            .map(|el| if fit_content { el.max_h_full() } else { el.h_full() })
            .map(|el| if floating { el.rounded(px(theme::panel_radius())).border_1().border_color(theme::border()).shadow(theme::panel_shadow()) }
                else if theme::sheet_layout() { el } else { el.border_r_1().border_color(theme::border()) })
            .when(conversations && (floating || !theme::sheet_layout()), |el| el.border_color(border))
            .relative()
            .child(content)
            .children(handle),
            px(if floating { theme::panel_radius() } else { 0. }));
        // A view guardada não é flex: quem centra a barra "só o conteúdo" na altura é esta coluna, como o `align-self: center` do web.
        if fit_content { div().size_full().flex().flex_col().justify_center().child(panel).into_any_element() } else { panel }
    }
}

/// A galeria grava a janela sem foco, e sem foco as animações param: no build de debug `HANGAR_NATIVE_KEEP_MOTION` as mantém.
fn gallery_motion() -> bool { cfg!(debug_assertions) && std::env::var_os("HANGAR_NATIVE_KEEP_MOTION").is_some() }

/// Item leve da lista virtualizada da barra lateral (`gpui::list`): só o que está na janela de visão vira `AnyElement`.
enum SidebarItem {
    Empty(&'static str),
    ChipsEmpty,
    TopHead { label: String, state: &'static str, count: usize },
    Section { label: String, count: Option<usize> },
    ServerHead { id: String, key: String, label: String, count: usize, awaiting: usize, invite: bool, error: Option<String> },
    KeyringNotice { key: String },
    /// `named`: sem o cabeçalho da máquina antes (lista mesclada), o aviso diz de qual máquina é.
    LoginExpiringNotice { key: String, named: bool },
    /// A falha de uma máquina no topo da lista sem agrupar, que não tem o cabeçalho dela.
    MachineError { id: String, label: String, error: String },
    GroupHead { key: String, label: String, count: usize, awaiting: usize },
    PairHead { key: String, gid: String, label: String, members: Vec<(String, SessionInfo, bool)> },
    Session { session: SessionInfo, selected: bool, remote: Option<String>, show_server: bool, seal: Option<(String, String)>, place: grouping::RowPlace },
    ExternalPair { gid: String, owner: String, session: String, alias: String, remote: Option<String>, last: bool, color: Option<Hsla> },
    HiddenHead { count: usize },
    Recent(recent::RecentItem),
}

/// Calcula o menor intervalo alterado (`old_range`, `new_count`) entre chaves consecutivas da barra lateral para `ListState::splice`.
fn diff_list_keys<S: AsRef<str>>(old: &[S], new: &[S]) -> Option<(std::ops::Range<usize>, usize)> {
    let min_len = old.len().min(new.len());
    let prefix = (0..min_len).take_while(|&i| old[i].as_ref() == new[i].as_ref()).count();
    if prefix == old.len() && prefix == new.len() {
        return None;
    }
    let rem_old = old.len() - prefix;
    let rem_new = new.len() - prefix;
    let max_suffix = rem_old.min(rem_new);
    let suffix = (0..max_suffix)
        .take_while(|&i| old[old.len() - 1 - i].as_ref() == new[new.len() - 1 - i].as_ref())
        .count();
    Some((prefix..(old.len() - suffix), new.len() - prefix - suffix))
}

/// Agrupa índices ordenados contíguos em intervalos fechados-abertos para minimizar chamadas a `remeasure_items`.
fn coalesce_indices(indices: &[usize]) -> Vec<std::ops::Range<usize>> {
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    for &ix in indices {
        if let Some(last) = ranges.last_mut() && last.end == ix {
            last.end = ix + 1;
        } else {
            ranges.push(ix..ix + 1);
        }
    }
    ranges
}

impl Hangar {
    /// Assinatura leve dos campos que podem alterar a altura do item na barra lateral (evita `remeasure_items` durante rolagem pura).
    fn sidebar_item_height_sig(&self, item: &SidebarItem, active: &str, conversations: bool, sidebar_width_px: i32,
        wrap_worktree: bool, machine_label: Option<&str>) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        conversations.hash(&mut h);
        // As faixas, as peças e as opções de cada vista.
        crate::row_layout::generation().hash(&mut h);
        sidebar_width_px.hash(&mut h);
        small_window().hash(&mut h);
        match item {
            SidebarItem::Empty(msg) => { 0u8.hash(&mut h); msg.hash(&mut h); }
            SidebarItem::ChipsEmpty => { 1u8.hash(&mut h); }
            SidebarItem::TopHead { .. } => { 2u8.hash(&mut h); }
            SidebarItem::Section { .. } => { 3u8.hash(&mut h); }
            SidebarItem::ServerHead { label, invite, error, .. } => {
                4u8.hash(&mut h);
                label.hash(&mut h);
                invite.hash(&mut h);
                error.hash(&mut h);
            }
            SidebarItem::KeyringNotice { key } => { 5u8.hash(&mut h); key.hash(&mut h); }
            SidebarItem::LoginExpiringNotice { key, named } => { 13u8.hash(&mut h); key.hash(&mut h); named.hash(&mut h); self.login_expiring_lines(key).hash(&mut h); }
            SidebarItem::MachineError { label, error, .. } => { 12u8.hash(&mut h); label.hash(&mut h); error.hash(&mut h); }
            SidebarItem::GroupHead { .. } => { 6u8.hash(&mut h); }
            SidebarItem::PairHead { label, .. } => { 7u8.hash(&mut h); label.hash(&mut h); }
            SidebarItem::Session { session, selected, remote, show_server, seal, place } => {
                8u8.hash(&mut h);
                let server_key = remote.as_deref().unwrap_or(active);
                let target = sidebar::Target::new(server_key, &session.name);
                let editing = self.sidebar.editing.as_ref().is_some_and(|e| e.target == target);
                editing.hash(&mut h);
                selected.hash(&mut h);
                show_server.hash(&mut h);
                machine_label.hash(&mut h);
                seal.as_ref().map(|(label, _)| label).hash(&mut h);
                self.subagents_of(&target, session).0.hash(&mut h);
                self.work_review_badge(server_key, &session.name).map(|(label, _)| label).hash(&mut h);
                std::mem::discriminant(place).hash(&mut h);
                self.sidebar.moving.contains_key(&target).hash(&mut h);
                self.sidebar.renaming.contains(&target).hash(&mut h);
                self.sidebar.reopening.contains(&target).hash(&mut h);
                session.state.hash(&mut h);
                session.problema.hash(&mut h);
                session.unread.hash(&mut h);
                session.label.hash(&mut h);
                session.name.hash(&mut h);
                session.branch.hash(&mut h);
                session.repo.hash(&mut h);
                session.pair_task.hash(&mut h);
                session.cwd.hash(&mut h);
                session.orphaned_from.hash(&mut h);
                session.question.hash(&mut h);
                session.last_reply.hash(&mut h);
                session.worktree_gone.hash(&mut h);
                session.worktree.hash(&mut h);
                session.worktree_path.hash(&mut h);
                if wrap_worktree && !session.worktree_gone && (session.worktree == Some(true) || session.worktree_path.is_some()) {
                    let dir = session.worktree_path.as_deref().or(session.cwd.as_deref()).unwrap_or_default();
                    self.worktrees.status(server_key, dir).is_some_and(|w| w.merged).hash(&mut h);
                }
                session.git_ahead.hash(&mut h);
                session.git_behind.hash(&mut h);
                session.git_added.hash(&mut h);
                session.git_removed.hash(&mut h);
                session.git_dirty.hash(&mut h);
                session.engine.hash(&mut h);
                session.pending_questions.hash(&mut h);
                session.awaiting_reply.hash(&mut h);
                session.read_only().hash(&mut h);
                session.queue_waiting.hash(&mut h);
                self.move_phase(session).map(|p| p.text).hash(&mut h);
            }
            SidebarItem::ExternalPair { alias, session, .. } => {
                9u8.hash(&mut h);
                alias.hash(&mut h);
                session.hash(&mut h);
            }
            SidebarItem::HiddenHead { .. } => { 10u8.hash(&mut h); }
            SidebarItem::Recent(recent_item) => {
                11u8.hash(&mut h);
                match recent_item {
                    recent::RecentItem::Header => 0u8.hash(&mut h),
                    recent::RecentItem::Loading => 1u8.hash(&mut h),
                    recent::RecentItem::Error(err) => { 2u8.hash(&mut h); err.hash(&mut h); }
                    recent::RecentItem::Entry(_) => 3u8.hash(&mut h),
                }
            }
        }
        h.finish()
    }

    /// Move o foco por `Tab`/`Shift+Tab` pela ordem lógica completa da barra lateral virtualizada, revelando itens ainda
    /// desmontados na fronteira e preservando a saída normal no primeiro e último itens.
    fn step_sidebar_tab(&self, fit_content: bool, shift: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let entries = self.sidebar.list_keys(fit_content).borrow();
        let list_state = self.sidebar.list_state(fit_content);
        let Some((cur, current)) = entries.iter().enumerate().find(|(_, e)| {
            e.focus.as_ref().is_some_and(|f| f.contains_focused(window, cx))
        }) else {
            return false;
        };
        let on_row = current.focus.as_ref().is_some_and(|f| f.is_focused(window));
        if shift {
            if !on_row { return false; }
            let Some((prev, prev_focus)) = entries[..cur].iter().enumerate().rev()
                .find_map(|(ix, e)| e.focus.as_ref().map(|f| (ix, f.clone())))
            else {
                return false;
            };
            list_state.scroll_to_reveal_item(prev);
            prev_focus.focus(window, cx);
            return true;
        }
        if on_row && current.has_inner_tab_stop { return false; }
        let Some((next, next_focus)) = entries[cur + 1..].iter().enumerate()
            .find_map(|(offset, e)| e.focus.as_ref().map(|f| (cur + 1 + offset, f.clone())))
        else {
            return false;
        };
        list_state.scroll_to_reveal_item(next);
        next_focus.focus(window, cx);
        true
    }

    /// Alça de foco do item para `ListState::splice_focusable`: mantém a linha focada montada mesmo fora da faixa visível.
    fn sidebar_item_focus(&self, item: &SidebarItem, active: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<FocusHandle> {
        match item {
            SidebarItem::Session { session, remote, .. } => {
                let target = sidebar::Target::new(remote.as_deref().unwrap_or(active), &session.name);
                self.row_focus(&target).cloned()
            }
            SidebarItem::GroupHead { key, .. } => Some(Self::group_focus_handle(key, window, cx)),
            SidebarItem::HiddenHead { .. } => Some(Self::group_focus_handle(&format!("{}/sidebar", sidebar::HIDDEN_GROUP), window, cx)),
            SidebarItem::Recent(recent::RecentItem::Entry(entry)) => self.recents.focus.get(&entry.session_id).cloned(),
            SidebarItem::LoginExpiringNotice { key, .. } => Some(Self::login_expiring_focus(key, window, cx)),
            _ => None,
        }
    }

    /// A lista cheia: marca, nova conversa, escopo, seções "Aguardando você" e "Sessões", rodapé com a conexão.
    /// Virtualizada por `gpui::list` para montar apenas as linhas visíveis (mais a margem de overdraw).
    fn render_sidebar_full(&self, selected_name: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let a = crate::appearance::get();
        let conversations = a.navigation == appearance::Navigation::Conversations;
        let floating = a.panels == crate::appearance::Panels::Floating;
        let fit_content = floating && a.sidebar_height == crate::appearance::SidebarHeight::Content;
        let host = self.server_label(cx);
        let layout = self.sidebar_layout(cx);
        // Lidos uma vez por desenho: o visual dos grupos, as opções da vista, quem é esta máquina e as listas com o chip
        // aplicado; os cabeçalhos e as linhas leem daqui.
        let sidebar::SidebarLists { frame, chips, chip, machines, hidden: hidden_rows } = self.sidebar_lists(cx);
        let options = frame.options;
        let frame = std::rc::Rc::new(frame);
        // Cada item carrega a chave do FLIP (vazia: a mesma da lista), a chave de identidade do `splice` e o descritor leve.
        let mut items: Vec<(String, String, SidebarItem)> = Vec::new();
        let (by_machine, now) = (Self::by_machine(), Instant::now());
        let query = self.sidebar.filter.read(cx).value().to_string();
        let still = cx.reduce_motion() || !window.is_window_active() || self.sidebar.list_hushed(&query, now);
        // Membros de um grupo vêm juntos, sob o cabeçalho do bloco, como o `clusterByPair` do web.
        let seals = self.group_seals(cx);
        let active = self.active_key();
        // A máquina da linha como a lista a trata: `None` é a ativa.
        let remote_of = |server: &str| (server != active).then(|| server.to_owned());
        // `home`: a máquina do bloco da seção (`None` a ativa); membro de outra máquina dentro do grupo mostra a dele.
        let push_rows = |list: &[grouping::ListRow], home: Option<&str>, at: &'static str, items: &mut Vec<(String, String, SidebarItem)>| {
            let mut color = None;
            for (row_at, row) in list.iter().enumerate() {
                let last = list.get(row_at + 1).and_then(grouping::ListRow::block) != row.block();
                let (session, remote, place) = match row {
                    grouping::ListRow::Header { key, gid, label, members } => {
                        color = options.group_colors.then(|| self.header_look(gid, members, &frame).hsla());
                        let flip_key = format!("{at}/{key}");
                        let owned_members = members.iter().map(|m| (m.server.to_owned(), m.session.clone(), m.invite)).collect();
                        items.push((flip_key.clone(), flip_key, SidebarItem::PairHead {
                            key: key.clone(), gid: gid.clone(), label: label.clone(), members: owned_members,
                        }));
                        continue;
                    }
                    grouping::ListRow::Session { block: Some(b), .. } | grouping::ListRow::External { block: b, .. } if self.sidebar.is_collapsed(b) => continue,
                    // A sessão de fora é a linha de verdade, lida da entrada de convite da máquina dela; antes da lista dela chegar,
                    // fica a linha simples que abre por lá.
                    grouping::ListRow::External { gid, own, pair, .. } => {
                        let remote = remote_of(own);
                        match self.outside_row(gid, pair, remote.as_deref()) {
                            Some((session, at_server)) => {
                                let selected = selected_name == Some(session.name.as_str()) && self.open_key() == at_server;
                                let key = format!("{at}/row:{}::{}", at_server.as_deref().unwrap_or(""), session.name);
                                let show_server = sidebar::row_server_visible(conversations, by_machine, at == "machine" && at_server.as_deref() == home);
                                items.push((key.clone(), key, SidebarItem::Session {
                                    session, selected, remote: at_server, show_server, seal: None, place: grouping::RowPlace::Member { last, color },
                                }));
                            }
                            None => {
                                let key = format!("{at}/ext:{}:{gid}", remote.as_deref().unwrap_or(""));
                                items.push((key.clone(), key, SidebarItem::ExternalPair {
                                    gid: gid.clone(), owner: pair.owner.clone(), session: pair.session.clone(),
                                    alias: pair.alias.clone(), remote, last, color,
                                }));
                            }
                        }
                        continue;
                    }
                    grouping::ListRow::Session { row, block } => {
                        let place = if block.is_some() { grouping::RowPlace::Member { last, color } }
                            else { grouping::RowPlace::Loose };
                        (row.session.clone(), remote_of(row.server), place)
                    }
                };
                let selected = selected_name == Some(session.name.as_str()) && self.open_key() == remote;
                let flip_key = format!("row:{}::{}", remote.as_deref().unwrap_or(""), session.name);
                let list_key = format!("{at}/{flip_key}");
                let show_server = sidebar::row_server_visible(conversations, by_machine, at == "machine" && remote.as_deref() == home);
                // O selo vai em qualquer seção: também na linha que o agrupar por máquina puxou para "Aguardando" ou "Trabalhando".
                let seal = seals.get(&sidebar::Target::new(&remote.clone().unwrap_or_else(|| self.active_key()), &session.name)).cloned();
                items.push((flip_key, list_key, SidebarItem::Session {
                    session, selected, remote, show_server, seal, place,
                }));
            }
        };
        // Por máquina, como o app do celular: "Aguardando você" e "Trabalhando" de todas as máquinas no topo, e um bloco por
        // máquina com o resto; quem começa a trabalhar sobe, quem para volta. Por projeto, com mais de uma máquina, um bloco
        // por servidor na ordem escolhida (entrada só de par não vira seção: a sessão de fora mora dentro do grupo). Sem
        // agrupar, uma lista só com as sessões de todas as máquinas. Em todos, cada grupo é um bloco só, com os membros de
        // todas as máquinas, onde o primeiro deles estaria.
        let multi = self.multi_server();
        let parts = sidebar::sections(&machines, by_machine, multi, self.order_ranks().as_ref());
        let merged = parts.iter().any(|p| matches!(p.head, sidebar::Head::Sessions));
        let clustered = sidebar::clustered(&parts, &self.identities());
        let fold_keys = if options.collapse_all { sidebar::collapse_all_keys(&parts, &clustered, Self::by_project()) } else { Vec::new() };
        // Recolhe com algum bloco à vista aberto; com todos fechados, abre.
        let fold_collapse = !fold_keys.is_empty()
            && sidebar::collapse_all_collapses(&machines, &parts, &clustered, Self::by_project(), |key| self.sidebar.is_collapsed(key));
        let counts = sidebar::section_counts(&parts, &clustered).into_iter().zip(sidebar::section_awaiting(&parts, &clustered));
        let total: usize = machines.iter().map(|m| m.layout.total).sum();
        let remote_rows: usize = machines.iter().filter(|m| m.remote.is_some()).map(|m| m.layout.total).sum();
        let at_of = |head: &sidebar::Head| match head { sidebar::Head::Top(at) if by_machine => *at, sidebar::Head::Machine(_) if by_machine => "machine", sidebar::Head::Waiting => "waiting", _ => "" };
        let sections: Vec<(String, String)> = parts.iter().zip(&clustered).flat_map(|(part, list)| {
            let at = at_of(&part.head);
            list.iter().filter_map(move |r| match r {
                grouping::ListRow::Session { row, .. } => Some((format!("row:{}::{}", remote_of(row.server).unwrap_or_default(), row.session.name), at.to_owned())),
                _ => None,
            })
        }).collect();
        self.sidebar.flip.borrow_mut().sections(&sections, now, still);
        let empty = remote_rows == 0 && self.sessions.iter().all(|s| self.sidebar.is_hidden(&active, &s.name));
        let chip_empty = chip.is_some() && hidden_rows.is_empty() && machines.iter().all(|m| m.layout.is_empty());
        if empty && self.list_error.is_none() {
            let msg = if self.list_online { "empty_sessions" } else { "connecting" };
            items.push((String::new(), format!("empty/{msg}"), SidebarItem::Empty(msg)));
        }
        if layout.filter_empty() {
            items.push((String::new(), "empty/filter".into(), SidebarItem::Empty("sidebar_filter_empty")));
        }
        if chip_empty && !layout.filter_empty() {
            items.push((String::new(), "empty/chips".into(), SidebarItem::ChipsEmpty));
        }
        // Sem os blocos das máquinas, a falha e o aviso do chaveiro de cada uma vão no topo da lista.
        if merged {
            for (id, label, error) in sidebar::machine_error_rows(&machines, &host, |m| self.machine_head_error(m, multi)) {
                items.push((String::new(), format!("machine-error/{id}"), SidebarItem::MachineError { id, label, error }));
            }
            for m in machines.iter().filter(|m| self.keyring.contains_key(&m.key)) {
                items.push((String::new(), format!("keyring/{}", m.key), SidebarItem::KeyringNotice { key: m.key.clone() }));
            }
            for m in machines.iter().filter(|m| self.login_expiring.contains_key(&m.key)) {
                items.push((String::new(), format!("login-expiring/{}", m.key), SidebarItem::LoginExpiringNotice { key: m.key.clone(), named: multi }));
            }
        }
        // "Sessões" só separa o resto de "Esperando você": sozinha, a lista já está sob o título da barra.
        let (mut hidden, mut waiting_shown, mut machine) = (false, false, "");
        for ((part, list), (count, awaiting)) in parts.iter().zip(&clustered).zip(counts) {
            let at = at_of(&part.head);
            match part.head {
                sidebar::Head::Top(which) => {
                    hidden = false;
                    if count == 0 { continue; }
                    let (label, state) = if which == "waiting" { ("sidebar_awaiting", "awaiting_input") } else { ("sidebar_state_working", "working") };
                    let key = format!("{which}/head");
                    items.push((key.clone(), key, SidebarItem::TopHead { label: tr(label), state, count }));
                    push_rows(list, None, at, &mut items);
                }
                sidebar::Head::Machine(i) => {
                    let m = &machines[i];
                    machine = &m.key;
                    let (id, label, invite) = sidebar::machine_head(m, &host);
                    let error = self.machine_head_error(m, multi);
                    let flip_key = if by_machine { format!("machine/{}", m.key) } else { String::new() };
                    hidden = self.sidebar.is_collapsed(&format!("server:{}", m.key));
                    let awaiting = if hidden { awaiting } else { 0 };
                    items.push((flip_key, format!("machine/{}", m.key), SidebarItem::ServerHead {
                        id, key: m.key.clone(), label, count, awaiting, invite, error,
                    }));
                    // Num servidor só, o aviso do chaveiro aparece embaixo da lista, junto da falha dela.
                    if multi && self.keyring.contains_key(&m.key) {
                        items.push((String::new(), format!("keyring/{}", m.key), SidebarItem::KeyringNotice { key: m.key.clone() }));
                    }
                    if multi && self.login_expiring.contains_key(&m.key) {
                        items.push((String::new(), format!("login-expiring/{}", m.key), SidebarItem::LoginExpiringNotice { key: m.key.clone(), named: false }));
                    }
                    if !hidden { push_rows(list, m.remote.as_deref(), at, &mut items); }
                }
                _ if hidden || list.is_empty() => {}
                sidebar::Head::Waiting => {
                    // Por projeto há um título destes por máquina: com a mesma chave, o deslize de um partiria do lugar do outro.
                    items.push((String::new(), format!("section/waiting/{machine}"), SidebarItem::Section { label: tr("sidebar_awaiting"), count: Some(count) }));
                    push_rows(list, None, at, &mut items);
                    waiting_shown = true;
                }
                sidebar::Head::Group(i, group) => {
                    if machines[i].layout.by_project {
                        items.push((String::new(), format!("group/{}", group.key), SidebarItem::GroupHead {
                            key: group.key.clone(), label: group.label.clone(), count, awaiting,
                        }));
                        if self.sidebar.is_collapsed(&group.key) { continue; }
                    } else if !multi && waiting_shown {
                        items.push((String::new(), format!("section/{}", group.key), SidebarItem::Section { label: group.label.clone(), count: None }));
                    }
                    push_rows(list, None, "", &mut items);
                }
                sidebar::Head::Sessions => {
                    if waiting_shown { items.push((String::new(), "section/*".into(), SidebarItem::Section { label: tr("sessions"), count: None })); }
                    push_rows(list, None, "", &mut items);
                }
            }
        }
        // As ocultas de todas as máquinas no fim, recolhidas por padrão; cada linha diz de qual máquina é.
        if !hidden_rows.is_empty() {
            items.push(("hidden/head".into(), "hidden/head".into(), SidebarItem::HiddenHead { count: hidden_rows.len() }));
            if self.hidden_open() {
                for (key, session) in hidden_rows {
                    let remote = remote_of(&key);
                    let selected = selected_name == Some(session.name.as_str()) && self.open_key() == remote;
                    let row_key = format!("hidden/row:{}::{}", remote.as_deref().unwrap_or(""), session.name);
                    items.push((row_key.clone(), row_key, SidebarItem::Session {
                        session: session.clone(), selected, remote, show_server: multi, seal: None, place: grouping::RowPlace::Loose,
                    }));
                }
            }
        }
        let recent_query = sidebar::filter_query(layout.total, &query);
        for (i, recent_item) in self.recent_items(&recent_query).into_iter().enumerate() {
            let key = match &recent_item { recent::RecentItem::Entry(entry) => format!("recent/{}", entry.session_id), _ => format!("recent/{i}") };
            items.push((key.clone(), key, SidebarItem::Recent(recent_item)));
        }
        for (flip_key, list_key, _) in &mut items { if flip_key.is_empty() { flip_key.clone_from(list_key); } }
        let flip_order: Vec<String> = items.iter().map(|(flip_key, _, _)| flip_key.clone()).collect();
        self.sidebar.flip.borrow_mut().order(&flip_order);
        let clock = self.sidebar.motion_clock(now);
        {
            let mut rows = self.sidebar.row_motion.borrow_mut();
            // Antes de as sessões chegarem não há lista: elas não contam como novas quando vierem.
            if empty { rows.clear(); } else { rows.pass(flip_order.iter().map(String::as_str), clock, still); }
            let live: HashSet<String> = items.iter().filter_map(|(_, _, item)| match item {
                SidebarItem::Session { session, remote, .. } => Some(sidebar::Target::new(remote.as_deref().unwrap_or(&active), &session.name).id()),
                _ => None,
            }).collect();
            rows.retain(|key| live.contains(key));
        }
        let sidebar_width_px = a.full_sidebar_width().round() as i32;
        let view = frame.view_layout();
        let wraps = |kind| view.shown_in(kind).is_some_and(|slot| row_pieces::wraps_details(view, slot));
        let wrap_worktree = conversations && wraps(crate::row_layout::ItemKind::Branch);
        let wrap_machine = wraps(crate::row_layout::ItemKind::Machine);
        // O nome de uma máquina pode mudar a quebra de várias sessões da mesma lista.
        let mut machine_labels = HashMap::new();
        let new_entries: Vec<sidebar::SidebarListKey> = items.iter().map(|(_, list_key, item)| {
            let details = !options.row_compact || matches!(item, SidebarItem::Session { selected: true, .. });
            let machine = match item {
                SidebarItem::Session { remote, show_server: true, .. } if details && wrap_machine => {
                    let key = remote.as_deref().unwrap_or(&active);
                    machine_labels.entry(key).or_insert_with(|| self.row_machine(key, frame.here.as_ref()).map(|m| m.name)).as_deref()
                }
                _ => None,
            };
            sidebar::SidebarListKey {
                key: list_key.clone(),
                height_sig: self.sidebar_item_height_sig(item, &active, conversations, sidebar_width_px, details && wrap_worktree, machine),
                focus: self.sidebar_item_focus(item, &active, window, cx),
                has_inner_tab_stop: conversations && matches!(item, SidebarItem::Session { .. }),
            }
        }).collect();
        let list_state = self.sidebar.list_state(fit_content);
        {
            let mut old_entries = self.sidebar.list_keys(fit_content).borrow_mut();
            if list_state.item_count() != old_entries.len() {
                list_state.splice_focusable(
                    0..list_state.item_count(),
                    new_entries.iter().map(|e| e.focus.clone()),
                );
                *old_entries = new_entries;
            } else {
                let old_keys: Vec<&str> = old_entries.iter().map(|e| e.key.as_str()).collect();
                let new_keys: Vec<&str> = new_entries.iter().map(|e| e.key.as_str()).collect();
                if let Some((old_range, new_count)) = diff_list_keys(&old_keys, &new_keys) {
                    let prefix = old_range.start;
                    let old_suffix_start = old_range.end;
                    let new_suffix_start = prefix + new_count;
                    // Re-mede apenas itens mantidos fora do trecho do `splice` cuja altura ou foco mudou.
                    let mut changed_height = Vec::new();
                    let mut changed_focus = Vec::new();
                    for ix in 0..prefix {
                        if old_entries[ix].focus != new_entries[ix].focus {
                            changed_focus.push(ix);
                        } else if old_entries[ix].height_sig != new_entries[ix].height_sig {
                            changed_height.push(ix);
                        }
                    }
                    let suffix_len = old_entries.len() - old_suffix_start;
                    for offset in 0..suffix_len {
                        let old_ix = old_suffix_start + offset;
                        let new_ix = new_suffix_start + offset;
                        if old_entries[old_ix].focus != new_entries[new_ix].focus {
                            changed_focus.push(new_ix);
                        } else if old_entries[old_ix].height_sig != new_entries[new_ix].height_sig {
                            changed_height.push(new_ix);
                        }
                    }
                    list_state.splice_focusable(
                        old_range,
                        new_entries[prefix..new_suffix_start].iter().map(|e| e.focus.clone()),
                    );
                    for ix in changed_focus {
                        list_state.splice_focusable(ix..ix + 1, std::iter::once(new_entries[ix].focus.clone()));
                    }
                    for range in coalesce_indices(&changed_height) {
                        list_state.remeasure_items(range);
                    }
                    *old_entries = new_entries;
                } else {
                    // Mesmas chaves (ex.: rolagem pura): só toca nos itens cuja assinatura de altura ou foco mudou.
                    let mut changed_height = Vec::new();
                    for (ix, (old_e, new_e)) in old_entries.iter().zip(&new_entries).enumerate() {
                        if old_e.focus != new_e.focus {
                            list_state.splice_focusable(ix..ix + 1, std::iter::once(new_e.focus.clone()));
                        } else if old_e.height_sig != new_e.height_sig {
                            changed_height.push(ix);
                        }
                    }
                    for range in coalesce_indices(&changed_height) {
                        list_state.remeasure_items(range);
                    }
                    *old_entries = new_entries;
                }
            }
        }
        let items = std::rc::Rc::new(items);
        let view = cx.entity().downgrade();
        let render_item = move |ix: usize, window: &mut Window, cx: &mut App| -> AnyElement {
            let Some((flip_key, _, item)) = items.get(ix) else { return div().into_any_element() };
            let Some(hangar) = view.upgrade() else { return div().into_any_element() };
            let frame = frame.clone();
            // Quem troca de seção é pintado depois das outras, e quem entra ainda está transparente: fora da ordem e da opacidade
            // que a camada dos avatares animados lê. No trajeto a linha leva o avatar parado.
            let entering = hangar.read(cx).sidebar.row_motion.borrow().entering(flip_key, clock);
            let still_avatar = entering.is_some() || hangar.read(cx).sidebar.flip.borrow().lifting(flip_key, now);
            let el = hangar.update(cx, |this, cx| match item {
                SidebarItem::Empty(msg) => div().p_2().text_xs().text_color(theme::faint()).child(tr(msg)).into_any_element(),
                SidebarItem::ChipsEmpty => div().p_2().flex().items_center().gap_2().text_xs().text_color(theme::faint())
                    .child(div().flex_1().min_w_0().child(tr_shared("chips_empty", &[])))
                    .child(Button::new("chips-clear").xsmall().ghost().label(tr_shared("chips_clear", &[]))
                        .on_click(cx.listener(|this, _, _, cx| { this.sidebar.chip = None; this.notify_areas(panes::AreaSet::NAV, cx); })))
                    .into_any_element(),
                SidebarItem::TopHead { label, state, count } => div().flex().items_center().gap(px(8.)).px(px(8.)).pt(px(12.)).pb(px(6.))
                    .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(theme::pill(state).1))
                    .child(div().flex_1().min_w_0().child(chrome::section_label(label.clone())))
                    .child(div().font_family(theme::MONO).text_size(px(11.)).text_color(theme::faint()).child(count.to_string()))
                    .into_any_element(),
                SidebarItem::Section { label, count } => div().flex().items_center().justify_between().px(px(8.)).pt(px(12.)).pb(px(6.))
                    .child(chrome::section_label(label.clone()))
                    .when_some(*count, |el, n| el.child(div().font_family(theme::MONO).text_size(px(11.)).text_color(theme::faint()).child(n.to_string())))
                    .into_any_element(),
                SidebarItem::ServerHead { id, key, label, count, awaiting, invite, error } => {
                    this.render_server_header(id, key, label, *count, *awaiting, *invite, error.clone(), cx)
                }
                SidebarItem::KeyringNotice { key } => this.render_keyring_notice(key, false, cx).unwrap_or_else(|| div().into_any_element()),
                SidebarItem::LoginExpiringNotice { key, named } => {
                    let focus = Self::login_expiring_focus(key, window, cx);
                    this.render_login_expiring_notice(key, false, *named, Some(focus), cx).unwrap_or_else(|| div().into_any_element())
                }
                // As peças do cabeçalho da máquina: o ponto na cor dela, o nome em caixa alta e a falha em aviso.
                SidebarItem::MachineError { id, label, error } => div().id(SharedString::from(format!("machine-error-{id}"))).flex_shrink_0().mt(px(4.)).px(px(8.)).py(px(4.)).flex().items_center().gap(px(8.))
                    .role(Role::Group).aria_label(format!("{label} · {error}"))
                    .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(theme::server_color(id)))
                    .child(div().flex_shrink_0().max_w(px(120.)).truncate().text_size(px(11.)).font_weight(FontWeight::BOLD).text_color(theme::faint()).child(label.to_uppercase()))
                    .child(div().flex_1().min_w_0().text_xs().text_color(theme::warning()).truncate().child(error.clone()))
                    .into_any_element(),
                SidebarItem::GroupHead { key, label, count, awaiting } => {
                    this.render_group_header(key, label.clone(), *count, *awaiting, window, cx)
                }
                SidebarItem::PairHead { key, gid, label, members } => {
                    let borrowed: Vec<grouping::Row<'_>> = members.iter()
                        .map(|(server, session, invite)| grouping::Row { server: server.as_str(), session, invite: *invite })
                        .collect();
                    this.render_pair_header(key, gid, label, &borrowed, &frame, window, cx)
                }
                SidebarItem::Session { session, selected, remote, show_server, seal, place } => {
                    this.sidebar.still_avatar.set(still_avatar);
                    let row = this.render_session_row(session.clone(), *selected, remote.clone(), *show_server, seal.clone(), *place, &frame, window, cx);
                    this.sidebar.still_avatar.set(false);
                    row
                }
                SidebarItem::ExternalPair { gid, owner, session, alias, remote, last, color } => {
                    let edge = (frame.view_layout().group_lines, *last, *color);
                    this.render_external_pair_row(gid, owner, session, alias, remote.as_deref(), edge, window, cx)
                }
                SidebarItem::HiddenHead { count } => this.render_hidden_header("sidebar", *count, window, cx),
                SidebarItem::Recent(recent_item) => this.render_recent_item(recent_item, window, cx),
            });
            let arrival = hangar.read(cx).sidebar.flip.borrow_mut().arrival(flip_key, now);
            let el = match arrival {
                Some(t) => {
                    motion::request_frame(window, cx);
                    div().flex_shrink_0().flex().flex_col().rounded(px(8.)).bg(theme::elevated().opacity(1. - t))
                        .opacity(0.6 + 0.4 * t).child(el).into_any_element()
                }
                None => el,
            };
            let el = match entering {
                Some(t) => {
                    motion::request_frame(window, cx);
                    div().flex_shrink_0().flex().flex_col().opacity(t).child(el).into_any_element()
                }
                None => el,
            };
            let flip_book = hangar.read(cx).sidebar.flip.clone();
            let el = motion::Flip::new(flip_key.clone(), el, flip_book).into_any_element();
            // 1 px em cima e 1 px embaixo preservam o vão de 2 px entre linhas e a emenda da faixa contínua de grupo.
            div().w_full().py(px(1.)).child(el).into_any_element()
        };
        let list_view = list(list_state.clone(), render_item)
            .w_full()
            .map(|el| if fit_content { el.with_sizing_behavior(ListSizingBehavior::Infer) } else { el.flex_1().min_h_0() });
        let list = div().id("session-list").min_h_0().px(px(8.)).flex().flex_col()
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, _| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") { this.sidebar.hush_list(); }
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key != "tab"
                    || event.keystroke.modifiers.control
                    || event.keystroke.modifiers.alt
                    || event.keystroke.modifiers.platform
                    || event.keystroke.modifiers.function
                {
                    return;
                }
                if this.step_sidebar_tab(fit_content, event.keystroke.modifiers.shift, window, cx) {
                    cx.stop_propagation();
                }
            }))
            // A borda do painel já ocupa parte do recuo externo de oito pixels.
            .when(conversations, |el| el.pl(px(if floating { 7. } else { 8. })).pr(px(7.)))
            .when(!fit_content, |el| el.flex_1())
            .child(list_view)
            .map(|el| self.drop_background(el, cx));
        // No modo Conversas o filtro mora atrás da lupa; texto que ficou no campo o deixa à vista.
        let searchable = layout.show_filter();
        let search_open = self.sidebar.search_open || !query.trim().is_empty();
        let filter = (searchable && (!conversations || search_open)).then(|| div().flex_shrink_0().px(px(8.)).pb(px(4.))
            .child(Input::new(&self.sidebar.filter).small().cleanable(true).prefix(chrome::small_icon(IconName::Search, 14., theme::faint()))
                .when(theme::sheet_layout(), |el| el.bg(theme::quiet_fill()).border_color(transparent_black()))
                .aria_label(tr("sidebar_filter")).accessibility_id("sidebar-filter")));
        let chips_row = self.render_list_chips(&chips, chip.as_deref(), cx);
        let fold = (!fold_keys.is_empty()).then(|| {
            let collapse = fold_collapse;
            let label = tr_shared(if collapse { "groups_collapse_all" } else { "groups_expand_all" }, &[]);
            Button::new("sidebar-collapse-all").ghost().xsmall().icon(if collapse { IconName::ChevronsDownUp } else { IconName::ChevronsUpDown })
                .tooltip(label.clone()).accessibility_label(label)
                .on_click(cx.listener(move |this, _, _, cx| this.collapse_all(fold_keys.clone(), collapse, cx)))
        });
        // Com divisórias, a linha de baixo da marca continua a da barra de cima.
        let brand_height = topbar::first_height();
        div().w_full().min_h_0().flex().flex_col().when(!fit_content, |el| el.h_full())
            .child(div().h(px(brand_height)).flex_shrink_0().px(px(14.)).flex().items_center().gap_2()
                .when(!theme::sheet_layout(), |el| el.border_b_1().border_color(theme::border()))
                .child(self.render_health_icon(brand_height - 8., self.rail_progress().is_none_or(|p| p < 0.5), cx))
                .child(div().flex_1().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).child(tr("brand")))
                .children(self.render_hangar_chip(hangar_live::Chip::Label, cx))
                .when(conversations && searchable, |el| el.child(chrome::icon_button("sidebar-search", IconName::Search, tr("sidebar_filter"), cx).flex_shrink_0()
                    .selected(search_open).on_click(cx.listener(move |this, _, window, cx| this.toggle_list_search(!search_open, window, cx)))))
                .when(conversations, |el| {
                    let button = Button::new("sidebar-new-chat-round").icon(Icon::new(IconName::SquarePen).size(px(16.)))
                        .custom(ButtonCustomVariant::new(cx).color(theme::raised()).foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
                        .size(px(30.)).rounded(px(15.)).flex_shrink_0()
                        .selected(self.new_chat_screen() && self.reopen.is_none()).disabled(self.api.is_none())
                        .accessibility_label(tr("new_chat_title")).tooltip_with_action(tr("new_chat_title"), &NewChat, None);
                    el.child(button.on_click(cx.listener(|this, _, window, cx| this.go_home(window, cx))))
                }))
            // A tela sem sessão, como o "New session" do topo da barra do Zeron; o "Nova sessão" do rodapé segue abrindo o diálogo.
            // Mesma coluna, recuo e altura da linha "Todas as sessões" logo abaixo; o destaque é o translúcido das linhas da
            // lista, e o atalho aparece apagado só com o ponteiro em cima.
            .children((!conversations).then(|| {
                let (on, enabled) = (self.new_chat_screen() && self.reopen.is_none(), self.api.is_some());
                div().id("sidebar-new-chat").group("sidebar-new-chat").flex_shrink_0().mx(px(8.)).mt(px(4.)).h(px(32.)).px(px(8.))
                    .flex().items_center().gap_2().rounded(px(8.)).font_weight(FontWeight::MEDIUM)
                    .track_focus(&self.new_chat_focus)
                    .when(self.new_chat_focus.is_focused(window), |el| el.focus_ring_style(window, cx))
                    .role(Role::Button).aria_selected(on).aria_label(tr("new_chat_title"))
                    .when(on, |el| match theme::lifted() {
                        Some((fill, shadow)) => el.bg(fill).shadow(shadow),
                        None => el.bg(theme::selected_row()),
                    })
                    .when(!enabled, |el| el.opacity(0.5))
                    .when(enabled && !on, |el| el.cursor_pointer().hover(|el| el.bg(theme::hover())))
                    .child(chrome::small_icon(IconName::SquarePen, 16., theme::muted()))
                    .child(div().flex_1().min_w_0().truncate().child(tr("new_chat_title")))
                    .children(gpui_kit::component::kbd::Kbd::global_binding_for_action(&NewChat, window).map(|key| div().flex_shrink_0()
                        .font_family(theme::MONO).text_size(px(11.)).font_weight(FontWeight::NORMAL).text_color(theme::faint())
                        .opacity(0.).group_hover("sidebar-new-chat", |s| s.opacity(1.)).child(key.appearance(false))))
                    .when(enabled, |el| el.on_click(cx.listener(|this, _, window, cx| this.go_home(window, cx)))
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                            if !matches!(event.keystroke.key.as_str(), "enter" | "space") { return; }
                            this.go_home(window, cx);
                            cx.stop_propagation();
                        })))
            }))
            .child(div().flex_shrink_0().mx(px(8.)).h(px(32.)).px(px(8.)).flex().items_center()
                .gap(px(if sidebar_width_px >= 320 { 10. } else { 4. }))
                .when(conversations, |el| el.mt(px(2.)).pr(px(2.)).text_size(px(12.5)).text_color(theme::muted()))
                .when(!conversations, |el| el.mt(px(4.)).mb(px(8.)).font_weight(FontWeight::MEDIUM)
                    .child(chrome::small_icon(IconName::Server, 16., theme::muted())))
                .child(div().min_w_0().truncate().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text())
                    .child(tr("sidebar_all_sessions")))
                .child(div().flex_shrink_0().mr_auto().font_family(theme::MONO).text_size(px(12.)).text_color(theme::muted())
                    .child(total.to_string()))
                .children(fold)
                .child(self.render_group_picker(cx))
                .child(self.row_editor_button("sidebar-row-layout", cx)))
            .children(filter)
            .children(chips_row)
            .child(list)
            .when_some(self.list_error.clone(), |el, text| el.child(div().px_4().py_1().flex().items_center().gap_2().text_xs().text_color(theme::warning())
                .child(div().flex_1().min_w_0().child(text))
                .child(Button::new("reconnect").xsmall().ghost().label(tr("retry")).on_click(cx.listener(|this, _, window, cx| this.connect(window, cx))))))
            .children((!multi).then(|| self.render_keyring_notice(&self.active_key(), false, cx)).flatten())
            .children((!multi).then(|| self.render_login_expiring_notice(&self.active_key(), false, false, None, cx)).flatten())
            .children(self.render_music_sidebar(cx))
            .children(self.orb_room(appearance::OrbPlace::List))
            .child(div().flex_shrink_0().px(px(16.)).py(px(8.)).flex().items_center().justify_between().gap_2()
                // Na troca de forma, só enquanto esta camada está à vista (o par do trilho em `render_nav_rail`).
                .child(div().flex_shrink_0().map(|el| if self.rail_progress().is_none_or(|p| p < 0.5) { popup::anchor(el, crate::tour::anchors::NEW_SESSION) } else { el })
                    .child(self.new_session_button(false, cx)))
                .child(self.fold_button("sidebar-fold", cx)))
            // A engrenagem mora na barra do app, acima de tudo; o rodapé fica com a conexão.
            .child(div().h(px(44.)).flex_shrink_0().px(px(14.)).flex().items_center().gap_1().border_t_1().border_color(theme::border())
                .child(Button::new("connection").ghost().flex_1().min_w_0().h(px(32.)).px(px(6.))
                    .tooltip(tr("connection_tip")).accessibility_label(tr("connection"))
                    .child(div().w_full().min_w_0().flex().items_center().gap_2()
                        .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(if self.list_online { theme::success() } else { theme::warning() }))
                        .child(div().min_w_0().truncate().text_size(px(13.)).text_color(theme::muted()).child(host)))
                    .on_click(cx.listener(|this, _, window, cx| this.open_connection(window, cx)))))
            .into_any_element()
    }

    /// Abas no topo (como o web) ou embaixo: todas as sessões numa faixa, e o servidor e a conexão que moravam
    /// no rodapé da barra lateral. ←/→ andam o foco entre as abas; Enter ou Espaço abrem a sessão.
    fn render_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.schedule_tab_reveal(window, cx);
        let floating = theme::is_floating();
        let groups = self.tab_groups();
        let page = self.tab_page(groups.len());
        // O giro além das pontas não se acumula: o próximo, na volta, já anda.
        self.scroll_tabs_to(page.offset);
        let (hidden_left, hidden_right) = page.hidden;
        let tabs = self.render_tab_groups(page, &groups, window, cx);
        let empty = tabs.is_empty();
        let strip = session_tabs::tab_strip(&self.tabs_scroll, page.tail)
            .role(Role::TabList).aria_label(tr("sessions"))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let step = match event.keystroke.key.as_str() { "left" => -1, "right" => 1, _ => return };
                let targets = this.tab_stops();
                let Some(current) = targets.iter().position(|target| this.row_focus(target).is_some_and(|f| f.is_focused(window))) else { return };
                let next = (current as isize + step).rem_euclid(targets.len() as isize) as usize;
                if let Some(focus) = this.row_focus(&targets[next]) { focus.focus(window, cx); }
                this.scroll_target_tab(&targets[next]);
                cx.stop_propagation();
                cx.notify();
            }))
            .children(tabs)
            .when(empty && self.list_error.is_none(), |el| el.child(div().px_2().text_xs().text_color(theme::faint())
                .child(tr(if self.list_online { "empty_sessions" } else { "connecting" }))));
        chrome::glass_panel(div().id("session-tabs-bar").h(px(session_tabs::bar_height())).w_full().flex_shrink_0().px(px(8.)).flex().items_center().gap(px(6.))
            .bg(theme::chrome()).border_color(theme::border())
            .map(|el| if floating { el.rounded(px(theme::panel_radius())).border_1().shadow(theme::panel_shadow()) }
                else if theme::sheet_layout() { el }
                else if appearance::get().navigation == appearance::Navigation::BottomTabs { el.border_t_1() } else { el.border_b_1() })
            // A prévia da aba segue a aba sob o mouse, pela posição. Ouvinte da janela, fora da faixa (lá ele contaria
            // como aba na rolagem): as abas da faixa de grupo bloqueiam o mouse para trás, e um ouvinte da faixa não as veria.
            .child({
                let view = cx.entity().downgrade();
                let groups = groups.clone();
                canvas(|_, _, _| (), move |_, _, window, _| {
                    let (moved, wheeled, clicked) = (view.clone(), view.clone(), view.clone());
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble { return; }
                        let _ = moved.update(cx, |this, cx| {
                            let inside = this.tabs_scroll.bounds().contains(&event.position);
                            let target = inside.then(|| this.tab_at(event.position.x, page, &groups)).flatten();
                            this.tab_pointer(target, window, cx);
                        });
                    });
                    window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble { return; }
                        let _ = wheeled.update(cx, |this, cx| {
                            if this.tabs_scroll.bounds().contains(&event.position) { this.cancel_tab_hover(window, cx); }
                        });
                    });
                    // Clique numa aba é para abrir a sessão, não para ver a prévia dela.
                    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                        if phase != DispatchPhase::Capture { return; }
                        let _ = clicked.update(cx, |this, cx| {
                            if this.tabs_scroll.bounds().contains(&event.position) { this.cancel_tab_hover(window, cx); }
                        });
                    });
                }).absolute().size(px(0.))
            })
            .child(div().w(px(4.)))
            .child(self.render_machines_tray_button(cx))
            .children(self.render_music_button(false, cx))
            .children(self.render_hangar_chip(hangar_live::Chip::Count, cx))
            .child(div().flex_1().min_w_0().h_full().flex().items_center().gap(px(6.))
                .child(session_tabs::tab_track()
                    // Abas fora da faixa não somem caladas: o canto diz quantas e rola até elas.
                    .when(hidden_left > 0, |el| el.child(session_tabs::counter_button("tabs-more-left")
                        .icon(IconName::ChevronLeft).label(format!("+{hidden_left}")).tooltip(tr("tabs_more_left"))
                        .on_click(cx.listener(|this, _, _, cx| this.scroll_tabs(false, cx)))))
                    .child(strip)
                    .when(hidden_right > 0, |el| el.child(session_tabs::counter_button("tabs-more-right")
                        .label(format!("+{hidden_right}")).icon(IconName::ChevronRight).tooltip(tr("tabs_more_right"))
                        .on_click(cx.listener(|this, _, _, cx| this.scroll_tabs(true, cx))))))
                .child(self.row_editor_button("tabs-row-layout", cx))
                .child(chrome::icon_button("tabs-new-chat", IconName::SquarePen, tr("new_chat_title"), cx).flex_shrink_0().selected(self.new_chat_screen() && self.reopen.is_none())
                    .disabled(self.api.is_none()).on_click(cx.listener(|this, _, window, cx| this.go_home(window, cx))))
                .child(popup::anchor(div().flex_shrink_0(), crate::tour::anchors::NEW_SESSION).child(self.new_session_button(true, cx)))
                .child(self.check_tab_page(page, &groups, cx)))
            .when_some(self.list_error.clone(), |el, text| el.child(div().flex_shrink_0().max_w(px(260.)).flex().items_center().gap_1()
                .child(div().min_w_0().truncate().text_xs().text_color(theme::warning()).child(text))
                .child(Button::new("reconnect").xsmall().ghost().label(tr("retry")).on_click(cx.listener(|this, _, window, cx| this.connect(window, cx))))))
            .children(self.keyring_keys().iter().filter_map(|key| self.render_keyring_notice(key, true, cx)).collect::<Vec<_>>())
            .children(self.login_expiring_keys().iter().filter_map(|key| self.render_login_expiring_notice(key, true, self.multi_server(), None, cx)).collect::<Vec<_>>())
            .children(self.render_vault_chips(false, cx))
            .children(self.render_integration_chips(false, cx))
            .children(self.render_whatsapp_chips(false, cx)),
            px(if floating { theme::panel_radius() } else { 0. }))
    }

    /// A linha da sessão nas duas vistas da barra: a marca do agente com o estado e as peças da pessoa, nas faixas dela. O
    /// nome orienta a leitura, com o resumo e os dados técnicos em tons secundários.
    /// O modo Conversas conta também o que o envio daqui sabe (recusado, na fila), abre a worktree pelo chip e renomeia no
    /// diálogo. Mais, como o web: "? N" das perguntas, o ⋯ e o clique direito com o menu da sessão, pressionar 500 ms para renomear
    /// na própria linha e a prévia da última resposta ao parar o mouse. A linha entra no Tab (Enter abre) e o ⋯ vem depois dela.
    #[allow(clippy::too_many_arguments)]
    fn render_session_row(&self, session: SessionInfo, selected: bool, remote: Option<String>, show_server: bool, seal: Option<(String, String)>,
        place: grouping::RowPlace, frame: &grouping::ListFrame, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let conversations = frame.view == crate::row_layout::View::Conversations;
        let (surface, selection, hover_fill, _) = theme::conversation_sidebar();
        let classic = theme::classic();
        let (surface, selection, hover_fill) = if conversations || classic { (surface, selection, hover_fill) } else { (theme::chrome(), theme::selected_row(), theme::hover()) };
        let lifted = selected.then(theme::lifted).flatten();
        let selection = lifted.as_ref().map_or(selection, |(fill, _)| *fill);
        // O logo já identifica o agente; o nome do motor ainda distingue a configuração usada.
        let engine = session.engine.clone().filter(|e| !e.is_empty() && session.provider == "claude" && !session.orq());
        let agent_label = (!session.orq()).then(|| match &engine {
            Some(engine) => format!("{} · ⚙ {engine}", agent_name(&session.provider)),
            None => agent_name(&session.provider).to_owned(),
        });
        let target = sidebar::Target::new(&remote.clone().unwrap_or_else(|| self.active_key()), &session.name);
        // Ids com a máquina: a de mesmo nome em outra máquina não divide marca, menu nem selos.
        let row_key = if remote.is_some() { target.id() } else { session.name.clone() };
        let state = session.state.as_str();
        let limited = session.limited == Some(true);
        let untracked = session.tracked == Some(false);
        let working = state == "working" && !limited;
        // Trabalhando, a animação é pintada fora da lista guardada: a batida não redesenha a lista.
        use crate::row_layout::{Item as RowItem, ItemKind, StateShow, SummaryLook, TimeLook};
        let layout = frame.view_layout();
        let options = frame.options;
        // Só dentro do bloco do grupo, sob o cabeçalho que já diz o código, é que o "Enxugar linhas do grupo" vale.
        let look = frame.member_look(&target, &session);
        let in_block = matches!(place, grouping::RowPlace::Member { .. });
        let trim = row_pieces::GroupTrim::of(options.group_rows_trim, in_block, look.as_deref());
        let mut server = show_server.then(|| self.row_machine(&target.server, frame.here.as_ref())).flatten();
        let move_line = self.move_phase(&session).map(|p| self.move_phase_line(&target, p, 11., cx));
        let (subagents, _) = self.subagents_of(&target, &session);
        let helper = self.helper_of(&target, &session);
        // O que só o envio daqui sabe: recusado, incerto ou na fila.
        let sent = conversations.then(|| {
            let outcome = selected.then(|| self.selected_key()).flatten().and_then(|key| self.delivery.outcome(&key));
            conversation_row_state(&session, outcome, selected && self.history_installed && self.pending_count() > 0)
        });
        let waiting_for_me = row_pieces::waiting_for_me(&session);
        let waiting_state = sent.map_or(!limited && session.shown_state() == "awaiting_input", |label| label == "input");
        let mut state_label = match sent {
            _ if waiting_for_me && waiting_state => tr("sidebar_awaiting"),
            Some(sent) => tr(&format!("sidebar_state_{sent}")),
            None => tr(&format!("chip_{}", if limited { "limited" } else { session.shown_state() })),
        };
        if let Some(note) = session.unread_note().filter(|_| conversations) { state_label.push_str(&format!(" · {note}")); }
        // Parada com opções em letras: a segunda linha segue sendo a resposta, que traz as opções.
        // Com a Nova coordenação (Beta) ligada, coordenadora parada com filhas ativas mostra "Aguardando N filhas".
        let coord_waiting = self.coord_waiting_subtitle(&target.server, &session.name, state);
        let reply = session.last_reply.as_deref().filter(|r| state == "idle" && !r.trim().is_empty() && !self.hides_session_reply(r));
        let asking = session.waits_for_user();
        let waiting_fill = row_pieces::row_ask_fill(options.row_ask_fill, &session);
        let fresh = if let Some(label) = coord_waiting {
            Some((label, sidebar::Sub::Working))
        } else {
            match reply {
                Some(r) => Some((self.clean_session_reply(r, 120), sidebar::Sub::Reply)),
                None if asking => session.question.clone().map(|q| (conversation::one_line(&q, 80), sidebar::Sub::Question)),
                None if state == "working" => match row_pieces::doing(&session, options) {
                    Some(text) => Some((text, sidebar::Sub::Working)),
                    None => session.label.clone().filter(|l| !l.trim().is_empty())
                        .map(|l| (conversation::one_line(l.split(" (").next().unwrap_or(&l), 80), sidebar::Sub::Working)),
                },
                None => None,
            }
        };
        let sub = self.sidebar.keep_sub(&target, session.jsonl.as_deref(), fresh);
        // Em destaque só com a pergunta aberta agora: a guardada de antes, já respondida, fica na cor de sempre.
        let asked = asking && matches!(sub, Some((_, sidebar::Sub::Question)));
        let sub_color = if asked { theme::waiting() } else if classic { theme::body_text() } else { theme::muted() };
        let clock_now = self.sidebar.motion_clock(Instant::now());
        let step = self.sidebar.row_motion.borrow_mut().step(&target.id(), if limited { "limited" } else { session.shown_state() },
            sub.as_ref().map_or("", |(text, _)| text.as_str()), clock_now);
        let avatar = layout.mark.side(20., 14.).map(|size| {
            let mut mark_look = row_pieces::look_for(layout.state, &session).helper(helper.clone())
                .calm(if selected { selection } else { surface }, step.check, layout.state == StateShow::BadgeOnMark);
            if let Some(sent) = sent.filter(|s| !matches!(*s, "working" | "input" | "idle" | "limited" | "dead" | "unknown")) { mark_look = mark_look.ring(theme::conversation_status(sent)); }
            let mark = self.nav_avatar(format!("row-mark-{row_key}"), mark_look, size);
            // O arco de quem trabalha ocupa a volta da marca: o anel de contexto vai por fora dele, com a marca no centro.
            if layout.ring { session_tabs::with_context_ring(ring_seat(mark, size + 4.), session_tabs::context_level(&session), size + 4.) } else { mark }
        });
        let when = if conversations { session.last_activity } else { session.last_reply_at.filter(|_| state == "idle") };
        let account = account_chip(session.conta.as_deref()).filter(|_| trim.is_none_or(|t| t.keeps_account(session.conta.as_deref())));
        let compact = options.row_compact && !selected;
        let columns = account.is_some() && crate::appearance::get().full_sidebar_width() >= 360.
            && matches!(layout.items(crate::row_layout::Slot::Line1), [.., RowItem::Spacer, RowItem::Account(crate::row_layout::AccountLook::DotAndName), RowItem::Time(_)]);
        // Como o web: a pasta só com a lista por servidor (por projeto o cabeçalho já a diz), e sempre na worktree.
        let folder = folder_name(&session).filter(|_| session.worktree == Some(true) || (self.multi_server() && !Self::by_project()));
        let branch = shown_branch(&session)
            .filter(|b| trim.is_none_or(|t| t.keeps_branch(b)) || layout.picked(frame.view, ItemKind::Branch));
        // A marca de sem pai leva o nome do pai: não cabe na linha do nome.
        let orphan = session.orphaned_from.as_deref().map(orphan_label);
        let (added, removed) = (session.git_added.filter(|n| *n > 0), session.git_removed.filter(|n| *n > 0));
        let (ahead, behind) = (session.git_ahead.filter(|n| *n > 0), session.git_behind.filter(|n| *n > 0));
        let sync_title = tr("git_sync_title").replace("{ahead}", &ahead.unwrap_or(0).to_string()).replace("{behind}", &behind.unwrap_or(0).to_string());
        let name = session.name.clone();
        let questions = session.pending_questions;
        let editing = self.sidebar.editing.as_ref().filter(|e| e.target == target).map(|e| e.input.clone());
        let focus = self.row_focus(&target).cloned();
        let focused = focus.as_ref().is_some_and(|f| f.contains_focused(window, cx));
        let hovered = self.sidebar.hover.as_ref() == Some(&target);
        let weak = cx.entity().downgrade();
        let menu_open = self.sidebar.button_menu.as_ref() == Some(&target);
        let show_menu = selected || hovered || focused || menu_open;
        // O ⋯ mora no lugar do tempo: com ele à vista, o tempo sai (senão sobra um pedaço do "12m" atrás dele).
        let when = when.filter(|_| !show_menu);
        let menu_button = show_menu.then(|| {
            let (weak, target) = (weak.clone(), target.clone());
            div().absolute().top(px(5.)).right(px(6.)).rounded(px(6.)).bg(if selected { selection } else { hover_fill })
                .child(Button::new(SharedString::from(format!("row-menu-{row_key}"))).ghost().xsmall().icon(IconName::Ellipsis)
                    // No modo Conversas o botão só entra no Tab com o foco na linha.
                    .when(conversations, |el| el.tab_stop(focused))
                    .accessibility_label(tr("sidebar_options").replace("{n}", &name)).tooltip(tr("sidebar_options_tip"))
                    .dropdown_menu_with_anchor(Anchor::TopRight, sidebar::session_menu(weak.clone(), target.server.clone(), session.clone()))
                    .on_open_change(move |open, _, cx| { let _ = weak.update(cx, |this, cx| {
                        this.keep_hover(conversations, |this| this.button_menu(target.clone(), *open, cx));
                    }); }))
        });
        let mut parts = row_pieces::Parts::default();
        parts.put(ItemKind::Number, self.session_number_badge(&target));
        let name_el = match editing {
            // O campo não deixa o clique nele virar clique na linha.
            Some(input) => div().flex_1().min_w(px(80.)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_action(cx.listener(|this, _: &Escape, window, cx| this.cancel_session_rename(window, cx)))
                .child(Input::new(&input).xsmall().aria_label(tr("sidebar_new_name"))).into_any_element(),
            None => {
                let shown = trim.map_or_else(|| name.clone(), |t| t.name(&name).to_owned());
                row_pieces::name_box(&shown).when(untracked, |el| el.opacity(0.45))
                    .child(list_session_name(shown).when(selected, |el| el.font_weight(FontWeight::SEMIBOLD))
                        .when(classic && selected, |el| el.text_color(theme::accent_text())))
                    .when(untracked, |el| el.child(badge(tr("untracked_badge"), theme::faint()))).into_any_element()
            }
        };
        parts.put(ItemKind::Name, Some(name_el));
        parts.put(ItemKind::NoTerminal, session.headless.then(|| div().id(SharedString::from(format!("row-headless-{row_key}"))).flex_shrink_0().flex()
            .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new(tr("create_mode_headless")).build(window, cx))
            .child(chrome::no_terminal_mark(11., theme::faint()))));
        let mut badges: Vec<AnyElement> = Vec::new();
        if session.asleep { badges.push(badge(tr_shared("session_asleep_badge", &[]), theme::muted()).into_any_element()); }
        let outside_night = self.night_outside(&target.server, &name);
        if outside_night { badges.push(night::outside_tag().into_any_element()); }
        if let Some(mark) = &session.scheduled {
            badges.push(popup::anchor(row_pieces::scheduled_mark(format!("row-scheduled-{row_key}"), mark, 11.), crate::tour::anchors::SCHEDULED_BADGE).into_any_element());
        }
        if session.orq() { badges.push(badge(tr_shared("orq_row_badge", &[]), theme::muted()).into_any_element()); }
        if session.shared {
            badges.push(div().id(SharedString::from(format!("row-shared-{row_key}"))).flex_shrink_0().flex()
                .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new(tr_shared("sessao_compartilhada", &[])).build(window, cx))
                .child(chrome::small_icon(IconName::Link, 12., theme::accent())).into_any_element());
        }
        if let Some(owner) = session.owner.clone() { badges.push(badge(format!("👤 {owner}"), theme::muted()).into_any_element()); }
        // De quem é a sessão de fora e o acesso esperando liberação ficam à vista mesmo com a peça Grupo oculta.
        let group_shown = frame.view_layout().shown_in(ItemKind::Group).is_some();
        // Na janela pequena o dono desce para a última linha: ao lado do nome, cortava os dois.
        let owner_below = session.outside.as_ref().filter(|_| small_window() && !compact)
            .map(|o| tr_shared("pair_from_owner", &[("dono", &o.owner)]));
        let beside_name = owner_below.is_none();
        if !group_shown { badges.extend(pair_badges(&session, beside_name).map(IntoElement::into_any_element)); }
        parts.put(ItemKind::Badges, (!badges.is_empty()).then(|| div().flex_shrink_0().flex().items_center().gap(px(6.)).children(badges)));
        let group: Vec<AnyElement> = pair_badges(&session, beside_name).filter(|_| group_shown).map(IntoElement::into_any_element)
            .chain(seal.filter(|_| trim.is_none()).map(|seal| self.render_seal(&target, seal, cx).into_any_element())).collect();
        let review = chrome::subagents_and_review(subagents, false,
            self.work_review_chip_button(&target, false, cx).map(|chip| chip.p_0().bg(transparent_black()).text_size(px(12.))));
        let has_group = !group.is_empty() && group_shown;
        // Quando ambos descem, só o primeiro precisa consumir o espaço livre até a margem.
        let shifted = if move_line.is_none() && (has_group || subagents > 0) {
            row_pieces::list_layout(layout, frame.view, compact)
        } else { None };
        parts.put(ItemKind::Group, (!group.is_empty()).then(|| div().flex_shrink_0().flex().items_center().gap(px(6.))
            .when(shifted.is_some(), |el| el.ml_auto().max_w_full().flex_wrap()).children(group)));
        parts.put(ItemKind::Review, review.map(|el| el.when(shifted.is_some(), |el| el.max_w_full().flex_wrap()
            .when(!has_group, |el| el.ml_auto()))));
        parts.put(ItemKind::Questions, (questions > 0).then(|| div().flex_shrink_0().child(row_pieces::questions_text(questions))));
        parts.put(ItemKind::Orphan, orphan.map(|text| div().min_w_0().truncate().child(text)));
        parts.put(ItemKind::Engine, engine.map(|engine| div().flex_shrink_0().child(engine)));
        // Zero não desenha: a ausência da seta é "em dia".
        parts.put(ItemKind::Sync, (ahead.is_some() || behind.is_some()).then(|| div().id(SharedString::from(format!("row-sync-{row_key}")))
            .flex_shrink_0().flex().gap(px(4.))
            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(sync_title.clone()).build(window, cx))
            .children(ahead.map(|n| format!("↑{n}"))).children(behind.map(|n| format!("↓{n}")))));
        parts.put(ItemKind::Diff, (added.is_some() || removed.is_some()).then(|| div().flex_shrink_0().flex().gap(px(4.))
            .when_some(added, |el, a| el.child(div().text_color(theme::success()).child(format!("+{a}"))))
            .when_some(removed, |el, r| el.child(div().text_color(theme::removed()).child(format!("−{r}"))))));
        parts.put(ItemKind::ContextPercent, session_tabs::context_pct(&session)
            .map(|p| div().flex_shrink_0().child(format!("{}%", p.round()))));
        self.put_more_parts(&mut parts, layout, &target, &session, &row_key);
        for item in layout.slots.iter().filter(|(slot, _)| *slot != crate::row_layout::Slot::Hidden).flat_map(|(_, items)| items.iter().copied()) {
            match item {
                RowItem::Account(look) => parts.put(ItemKind::Account, account.clone().map(|(label, color)| {
                    let part = row_account(format!("row-account-{row_key}"), label, color, look);
                    if columns { div().min_w(px(60.)).flex().child(part).into_any_element() } else { part }
                })),
                RowItem::Time(look) => parts.put(ItemKind::Time, when.map(|at| div().flex_shrink_0()
                    .when(columns, |el| el.min_w(px(39.)).flex().justify_end())
                    .child(match look { TimeLook::Short => side::since(at), TimeLook::Clock => clock(Some(at)).unwrap_or_default() }))),
                RowItem::Summary(look) => parts.put(ItemKind::Summary, sub.clone().map(|(text, kind)| {
                    // A pergunta quebra em duas linhas: é ela que a pessoa precisa ler para responder.
                    let lines = if look == SummaryLook::TwoLines || (asked && kind == sidebar::Sub::Question) { 2 } else { 1 };
                    session_row_summary(text, sub_color, lines)
                        .when(step.text < 1., |el| el.relative().top(px(4. * (1. - step.text))).opacity(step.text))
                })),
                RowItem::Machine(look) => parts.put(ItemKind::Machine, server.take().map(|m| div().flex_shrink_0().max_w(px(112.)).flex()
                    .child(row_pieces::label(SharedString::from(format!("row-machine-{row_key}")), m.icon, m.name, look, 12., m.color.unwrap_or_else(theme::faint))))),
                RowItem::Folder(look) => parts.put(ItemKind::Folder, folder.clone()
                    .map(|f| row_pieces::label(SharedString::from(format!("row-folder-{row_key}")), IconName::Folder, f, look, 12., theme::faint()))),
                RowItem::Branch(look) => {
                    let label = branch.clone().map(|b| row_pieces::label(SharedString::from(format!("row-branch-{row_key}")), IconName::GitBranch, b, look, 12., theme::faint()));
                    let mut worktree = conversations.then(|| self.row_worktree(&target.server, &session, &row_key, cx)).flatten();
                    if !compact && label.is_some() && layout.shown_in(ItemKind::Branch).is_some_and(|slot| row_pieces::wraps_details(layout, slot)) {
                        parts.worktree = worktree.take();
                    }
                    parts.put(ItemKind::Branch, match (label, worktree) {
                        (None, None) => None,
                        (Some(label), None) => Some(label),
                        (label, worktree) => Some(div().min_w_0().flex().items_center().gap(px(6.)).children(label).children(worktree).into_any_element()),
                    });
                }
                RowItem::Repo(look) => parts.put(ItemKind::Repo, session.repo.clone()
                    .map(|r| row_pieces::label(SharedString::from(format!("row-repo-{row_key}")), IconName::BookMarked, r, look, 12., theme::faint()))),
                _ => {}
            }
        }
        let state_mark = (layout.state == StateShow::IconAtEnd && working)
            .then(|| self.working_mark_slot(panes::Area::Nav, format!("row-state-{row_key}"), 14., theme::accent()));
        // A linha de espera já traz o estado por extenso. Mantém o ícone escolhido e qualquer outro estado.
        let state_end = if waiting_for_me && layout.state == StateShow::Text && !limited && session.shown_state() == "awaiting_input" { None }
            else { row_pieces::state_end(layout.state, &session, asking && layout.state == StateShow::IconAtEnd, state_mark) };
        let display = shifted.as_ref().unwrap_or(layout);
        parts.yield_to_name(display);
        let mut lines = row_pieces::assemble(display, parts, self.row_flash());
        // Lista compacta: a linha do nome só, e a pergunta de quem espera; os detalhes ficam na selecionada.
        if compact {
            let question = layout.find(ItemKind::Summary).map(|(slot, _)| slot).filter(|_| asked);
            let first = lines.first().map(|l| l.slot);
            lines.retain(|l| Some(l.slot) == first || Some(l.slot) == question);
        }
        // Só o que está à vista pede quadro: na compacta o texto troca escondido.
        let text_shown = layout.shown_in(ItemKind::Summary).is_some_and(|slot| lines.iter().any(|l| l.slot == slot));
        if (step.text < 1. && text_shown) || (step.check < 1. && avatar.is_some() && helper.is_none()) { motion::request_frame(window, cx); }
        // A fase da mudança de máquina toma a linha inteira da máquina; sem ela à vista (layout ou compacta), entra sob o nome.
        if let Some(line) = move_line {
            let slot = layout.find(ItemKind::Machine).map(|(slot, _)| slot);
            match lines.iter().position(|l| Some(l.slot) == slot).filter(|at| *at > 0) {
                Some(at) => lines[at].elements = vec![line],
                None => lines.insert(1.min(lines.len()), row_pieces::Line { slot: crate::row_layout::Slot::Line2, elements: vec![line], name_at: None }),
            }
        }
        if let Some(text) = owner_below {
            let part = div().min_w_0().truncate().child(text).into_any_element();
            match lines.last_mut().filter(|line| line.slot != crate::row_layout::Slot::Line1) {
                Some(line) => line.elements.push(part),
                None => lines.push(row_pieces::Line { slot: crate::row_layout::Slot::Line2, elements: vec![part], name_at: None }),
            }
        }
        if let Some((end, first)) = state_end.zip(lines.first_mut()) { first.elements.push(end); }
        let waiting_at = waiting_for_me.then(|| row_pieces::waiting_position(layout, &lines));
        let waiting_label = || div().min_w_0().text_size(px(13.)).line_height(px(21.)).text_color(theme::waiting())
            .font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(tr("sidebar_awaiting"));
        let mut text = session_row_text();
        let count = lines.len();
        for (at, line) in lines.into_iter().enumerate() {
            if waiting_at == Some(at) { text = text.child(waiting_label()); }
            // O ⋯ ocupa o fim da primeira linha, mesmo quando o resumo vem antes do nome.
            let first = at == 0 && waiting_at != Some(0);
            text = text.child(sidebar_line(line.slot, first && show_menu)
                .when(columns && first && when.is_none(), |el| el.pr(px(46.)))
                .when(!compact && row_pieces::wraps_details(layout, line.slot), |el| el.flex_wrap().gap_y(px(2.)))
                .children(line.elements));
        }
        if waiting_at == Some(count) { text = text.child(waiting_label()); }
        let (hover_target, press_target, menu_target, key_open, click_target) = (target.clone(), target.clone(), target.clone(), target.clone(), target.clone());
        let row_id = row_key.clone();
        let mut spoken = vec![name.clone()];
        if let Some(label) = &agent_label { spoken.push(label.clone()); }
        if waiting_for_me && !waiting_state { spoken.push(tr("sidebar_awaiting")); }
        spoken.push(state_label);
        if session.asleep { spoken.push(tr_shared("session_asleep_badge", &[])); }
        if outside_night { spoken.push(tr_shared("night_outside_short", &[])); }
        if let Some(mark) = &session.scheduled { spoken.push(row_pieces::scheduled_text(mark)); }
        if let Some(parent) = &session.orphaned_from { spoken.push(orphan_label(parent)); }
        if session.headless { spoken.push(tr("create_mode_headless")); }
        if let Some((text, _)) = self.work_review_badge(&target.server, &session.name) { spoken.push(text); }
        if subagents > 0 { spoken.push(chrome::subagents_label(subagents)); }
        spoken.extend(self.waiting_children_label(&target));
        if conversations && let Some(folder) = folder_name(&session) { spoken.insert(1, folder); }
        // As mesmas notas do leitor de tela: a compacta e as peças ocultas não as mostram na linha.
        let folder_tip = conversations.then(|| spoken.join(" · "));
        let spoken = self.session_number_label(&target, spoken.join(" · "));
        session_row_frame(SharedString::from(row_id), selected).items_start().pl(px(7.)).pr(px(9.)).rounded(px(8.))
            .when(selected, |el| el.bg(selection))
            .when_some(lifted.as_ref(), |el, (_, shadow)| el.shadow(shadow.clone()))
            .when_some(waiting_fill, |el, fill| el.bg(if selected { selection.blend(fill) } else { fill }))
            .when(classic && selected, |el| el.child(div().absolute().inset_0().rounded(px(8.)).border_1().border_color(theme::accent_text().alpha(0.29))))
            .when(selected && !classic && lifted.is_none() || waiting_fill.is_some(), |el| el.child(div().absolute().left(px(1.)).top(px(8.)).bottom(px(8.)).w(px(3.))
                .rounded_full().bg(if selected && !classic && lifted.is_none() { theme::accent() } else { theme::waiting() })))
            .when_some(focus.as_ref(), |el, focus| el.track_focus(focus))
            .when(focus.as_ref().is_some_and(|f| f.is_focused(window)), |el| el.focus_ring_style(window, cx))
            .when(!selected, |el| el.hover(move |el| el.bg(waiting_fill.map_or(hover_fill, |fill| hover_fill.blend(fill)))))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| this.row_hover(hover_target.clone(), *hovered, cx)))
            .when_some(folder_tip, |el, tip| el.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)))
            .when(!conversations, |el| el
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.row_press(press_target.clone(), window, cx)))
                .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.row_release())))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, _, cx| {
                this.keep_hover(conversations, |this| this.start_menu(menu_target.clone(), cx));
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                // Só a própria linha: Enter no ⋯ ou no campo do nome é deles.
                if !matches!(event.keystroke.key.as_str(), "enter" | "space") || !this.row_focus(&key_open).is_some_and(|f| f.is_focused(window)) { return; }
                this.select_target(&key_open, window, cx);
                cx.stop_propagation();
            }))
            .role(Role::Button).aria_selected(selected)
            .aria_label(spoken)
            .when_some(avatar, |el, avatar| el.child(div().id(SharedString::from(format!("row-agent-{row_key}"))).flex().child(avatar)
                .when_some(agent_label, |el, label| el.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(window, cx)))))
            .child(text)
            .children(menu_button)
            .map(|el| self.list_row(el, &session, remote.as_deref(), 10., place, frame, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                if !conversations { this.clear_hover(); }
                if this.take_long_press() { return; }
                // Foco só no gesto sobre a lista; troca automática de transcript não tira o foco de ninguém.
                this.keep_hover(conversations, |this| this.open_target(&click_target, window, cx));
            }))
            .map(|el| popup::anchor(el, crate::tour::anchors::session_row(&target.server, &target.name)))
            .context_menu(sidebar::session_menu(weak, target.server, session))
            .into_any_element()
    }

    /// Faz `act` sem apagar o realce da linha sob o ponteiro (`keep`).
    fn keep_hover(&mut self, keep: bool, act: impl FnOnce(&mut Self)) {
        let hover = self.sidebar.hover.clone().filter(|_| keep);
        act(self);
        if hover.is_some() { self.sidebar.hover = hover; }
    }

    /// O chip que abre a worktree da sessão, com ✓ na já mesclada; apagada, só o aviso.
    fn row_worktree(&self, server: &str, session: &SessionInfo, row_key: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        if session.worktree_gone { return Some(div().flex_shrink_0().child(tr_shared("worktree_apagada", &[])).into_any_element()); }
        let label = worktree_label(session)?;
        let path = session.worktree_path.clone().or_else(|| session.cwd.clone()).unwrap_or_default();
        let merged = self.worktrees.status(server, &path).is_some_and(|s| s.merged);
        let server = server.to_owned();
        Some(div().id(SharedString::from(format!("wt-chip-{row_key}"))).min_w_0().cursor_pointer().flex().items_center().gap(px(4.)).hover(|el| el.text_color(theme::text()))
            .child(chrome::small_icon(IconName::GitBranch, 12., theme::faint()))
            .child(div().min_w_0().truncate().child(if merged { format!("{label} ✓") } else { label }))
            .on_click(cx.listener(move |this, _, window, cx| { cx.stop_propagation(); this.open_worktree_on(server.clone(), path.clone(), window, cx); }))
            .into_any_element())
    }
}

fn conversation_row_state(session: &SessionInfo, outcome: Option<&SendOutcome>, queued: bool) -> &'static str {
    if matches!(outcome, Some(SendOutcome::Rejected(_))) { "failed" }
    else if session.unread.is_some() || session.problema.as_ref().is_some_and(|problem| !problem.trim().is_empty()) { "problem" }
    else if session.limited == Some(true) { "limited" }
    else if matches!(outcome, Some(SendOutcome::Uncertain)) { "uncertain" }
    else if queued { "queued" }
    else { match session.shown_state() {
        "working" => "working", "awaiting_input" => "input", "idle" => "idle", "dead" => "dead", _ => "unknown",
    } }
}

fn kind_of<'a>(items: &[Item], index: usize, events: &'a [ChatEvent]) -> Option<&'a str> {
    match items.get(index) {
        // A frase de andamento é desenhada como fala do agente.
        Some(Item::Event(i)) => events.get(*i).map(|e| if e.is_progress_update() { "assistant_msg" } else { e.kind.as_str() }),
        _ => None,
    }
}

/// A pasta onde o agente trabalha: a worktree para onde ele foi, ou a de abertura.
fn folder_name(session: &SessionInfo) -> Option<String> {
    session.git_dir().map(composer::basename).filter(|f| !f.is_empty() && *f != "/").map(str::to_owned)
}

/// A branch que a linha mostra: main e master são o normal e ficam de fora, como no web.
fn shown_branch(session: &SessionInfo) -> Option<String> {
    session.branch.clone().filter(|b| !b.is_empty() && b != "main" && b != "master")
}

/// Nome curto do chip: a pasta da worktree onde o agente está.
fn worktree_label(session: &SessionInfo) -> Option<String> {
    let path = session.worktree_path.clone()
        .or_else(|| session.worktree.unwrap_or(false).then(|| session.cwd.clone()).flatten())?;
    std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned())
}

/// Selo da conta do `chipDaConta` do web (lib/conta.ts): o nome é o sufixo da pasta, a pasta sem sufixo é a padrão,
/// e a cor sai do nome da pasta, com as mesmas seis tintas. Motor (`chave:`) não tem selo.
pub(crate) fn account_chip(conta: Option<&str>) -> Option<(String, Hsla)> {
    const TINTS: [u32; 6] = [0x80bbc3, 0xd3a781, 0x97c69d, 0xcd99b9, 0x9ba9d9, 0xccbf87];
    let (base, label) = account_own(conta?)?;
    let label = if label.is_empty() { crate::i18n::tr_web("conta_padrao", &HashMap::new()).unwrap_or_default() } else { label.to_owned() };
    let hash = base.chars().fold(0u32, |h, c| h.wrapping_mul(31).wrapping_add(c.encode_utf16(&mut [0; 2])[0] as u32));
    Some((label, rgb(TINTS[hash as usize % TINTS.len()]).into()))
}

/// A pasta da conta e o nome próprio dela, vazio na pasta sem sufixo (a padrão); motor (`chave:`) não tem.
fn account_own(conta: &str) -> Option<(&str, &str)> {
    let harness = ["claude", "codex"].into_iter().find(|h| conta.starts_with(&format!("{h}:")))?;
    let base = conta[harness.len() + 1..].trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("");
    let own = if base == format!(".{harness}") { "" } else { base.strip_prefix(&format!(".{harness}-")).unwrap_or(base) };
    Some((base, own.strip_prefix(&format!("{harness}-")).filter(|rest| !rest.is_empty()).unwrap_or(own)))
}

/// A conta padrão do agente, a que o selo chama de "padrão".
pub(crate) fn default_account(conta: Option<&str>) -> bool { conta.and_then(account_own).is_some_and(|(_, label)| label.is_empty()) }

/// "pasta @ servidor"; sem pasta legível, só o servidor.
fn place(session: &SessionInfo, host: &str) -> String {
    folder_name(session).map(|folder| format!("{folder} @ {host}")).unwrap_or_else(|| host.to_owned())
}

/// Caixa da linha da sessão na barra; a miniatura da novidade "ocultar da lista" desenha a mesma.
pub(crate) fn session_row_frame(id: impl Into<ElementId>, selected: bool) -> Stateful<Div> {
    div().id(id).relative().flex_shrink_0().flex().items_center().gap(px(10.)).px(px(8.)).py(px(7.)).rounded(px(9.))
        .when(selected, |el| el.bg(theme::selected_row()))
}

/// A coluna de texto da linha, ao lado da marca do agente.
pub(crate) fn session_row_text() -> Div {
    div().flex_1().min_w_0().flex().flex_col()
}

pub(crate) fn session_row_name(name: String) -> Div {
    div().min_w_0().truncate().text_size(px(14.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM).child(name)
}

pub(crate) fn list_session_name(name: String) -> Div {
    session_row_name(name).text_color(theme::text()).text_size(px(14.5))
}

/// A marca no centro do espaço do anel de contexto, que fica reservado mesmo sem porcentagem.
fn ring_seat(mark: AnyElement, side: f32) -> AnyElement {
    div().size(px(side)).flex_shrink_0().flex().items_center().justify_center().child(mark).into_any_element()
}

/// O Resumo como a lista o desenha.
pub(crate) fn session_row_summary(text: String, color: Hsla, lines: usize) -> Div {
    div().min_w_0().text_size(px(13.)).line_height(px(18.)).text_color(color)
        .map(|el| if lines == 2 { el.flex_1().whitespace_normal().line_clamp(2) } else { el.truncate() }).child(text)
}

/// A segunda linha: a resposta com ◆, a pergunta ou o que está fazendo (em itálico enquanto trabalha).
pub(crate) fn session_row_sub(text: String, kind: sidebar::Sub, color: Hsla, italic: bool) -> Div {
    div().flex().items_center()
        .child(div().flex_1().min_w_0().flex().items_center().gap(px(4.)).text_size(px(12.5)).line_height(px(18.)).text_color(color)
            .when(kind == sidebar::Sub::Reply, |el| el.child(div().flex_shrink_0().text_size(px(8.)).text_color(theme::faint()).child("◆")))
            .child(div().min_w_0().truncate().when(italic, |el| el.italic()).child(text)))
}

/// Uma faixa da linha da barra: na primeira, o nome no tamanho dele e as peças menores ao lado; as outras, miúdas e apagadas.
fn sidebar_line(slot: crate::row_layout::Slot, menu_room: bool) -> Div {
    use crate::row_layout::Slot;
    let classic = theme::classic();
    let line = div().min_w_0().overflow_hidden().whitespace_nowrap().flex().items_center()
        .text_color(if classic { theme::muted() } else { theme::faint() }).when(menu_room, |el| el.pr(px(22.)));
    match slot {
        Slot::Line2 | Slot::Line3 | Slot::Line4 | Slot::Line5 => line.gap(px(8.))
            .min_h(px(18.)).text_size(px(12.25)).line_height(px(18.)),
        // A altura da marca do agente, para o nome ficar no meio dela.
        _ => line.gap(px(7.)).min_h(px(20.)).text_size(px(12.)).line_height(px(20.)),
    }
}

/// A conta na linha da lista: o ponto da cor e o nome soltos, sem selo.
fn row_account(id: String, label: String, color: Hsla, look: crate::row_layout::AccountLook) -> AnyElement {
    if look == crate::row_layout::AccountLook::DotOnly { return account_part(id, label, color, look); }
    div().min_w_0().flex().items_center().gap(px(4.)).child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(color))
        .child(div().min_w_0().truncate().child(label)).into_any_element()
}

/// A conta da linha: o selo com o nome ou só o ponto da cor, com o nome na dica.
fn account_part(id: String, label: String, color: Hsla, look: crate::row_layout::AccountLook) -> AnyElement {
    match look {
        crate::row_layout::AccountLook::DotOnly => div().id(SharedString::from(id)).flex_shrink_0().size(px(7.)).rounded_full().bg(color)
            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(window, cx)).into_any_element(),
        crate::row_layout::AccountLook::DotAndName => div().flex_shrink_1().min_w_0().max_w(px(96.)).h(px(16.)).px(px(6.))
            .flex().items_center().gap(px(4.)).rounded_full().bg(theme::hover())
            .text_size(px(10.)).font_weight(FontWeight::MEDIUM).text_color(theme::muted())
            .child(div().size(px(5.)).flex_shrink_0().rounded_full().bg(color))
            .child(div().min_w_0().truncate().child(label)).into_any_element(),
    }
}

/// Selo curto da linha da sessão ("Adormecida", "orq"…); a miniatura da novidade "adormecer ocultas" desenha o mesmo.
pub(crate) fn badge(text: String, color: Hsla) -> Div {
    div().flex_shrink_0().px(px(5.)).py(px(1.)).rounded(px(6.)).bg(theme::raised()).border_1().border_color(theme::border())
        .text_size(px(10.)).text_color(color).child(text)
}

/// Selos do par externo na linha: "de <dono>" na sessão de fora (`owner`) e o acesso completo que espera o "Liberar".
fn pair_badges(session: &SessionInfo, owner: bool) -> impl Iterator<Item = Div> {
    let outside = session.outside.as_ref().filter(|_| owner).map(|o| badge(tr_shared("pair_from_owner", &[("dono", &o.owner)]), theme::accent()));
    // O acesso que eu tenho na sessão de outra pessoa, como no selo do celular.
    let level = session.outside.as_ref().and(session.guest_kind.as_deref())
        .map(|kind| badge(tr_shared(if kind == "share" { "pair_level_full_short" } else { "pair_level_view_short" }, &[]), theme::muted()));
    let pending = session.outside_pairs().iter().any(|p| p.pending).then(|| badge(tr_shared("pair_full_pending", &[]), theme::warning()));
    outside.into_iter().chain(level).chain(pending)
}

fn agent_name(provider: &str) -> &'static str {
    match provider { "codex" => "Codex", "kimi" => "Kimi", "pi" => "Pi", "omp" => "OMP", "antigravity" => "Antigravity", "opencode" => "OpenCode",
        _ => "Claude" }
}

fn human_size(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 20 => format!("{:.1} MiB", b as f64 / (1u64 << 20) as f64),
        b if b >= 1 << 10 => format!("{} KiB", b >> 10),
        b => format!("{b} B"),
    }
}

/// Onde ficam as cópias para abrir: a pasta de sessão do usuário no Linux, a temporária dele no Windows e no macOS.
fn private_copies_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("hangar-native-files")
}

// Cópia para abrir fica numa pasta só do usuário, com nome único; o programa do sistema recebe o caminho.
// Bloqueante: varre as cópias antigas antes de criar a nova.
fn private_copy(name: &str) -> std::io::Result<PathBuf> {
    let base = private_copies_dir();
    std::fs::create_dir_all(&base)?;
    #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o700))?; }
    let now = std::time::SystemTime::now();
    sweep_private_copies(&base, now);
    let stamp = now.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    Ok(base.join(format!("{stamp}-{name}")))
}

/// Quem pediu o `Payload::Saved`.
enum SaveStart {
    /// O download da geração `u64`, com a cópia privada que ele criou para o Abrir, quando criou.
    Download(u64, Option<PrivateCopy>),
    /// Abrir de novo o arquivo de um cartão "baixado", sem baixar nada; o caminho é o que o cartão tinha no clique.
    Reopen(PathBuf),
}

/// A cópia privada que um pedido criou: solta sem `keep`, sai do disco numa thread própria. Só a cópia nasce com dono;
/// o arquivo da sessão e o destino do Salvar nunca passam por aqui.
struct PrivateCopy(Option<PathBuf>);

impl PrivateCopy {
    fn keep(mut self) { self.0 = None; }
}

impl Drop for PrivateCopy {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() { drop(remove_in_background(path)); }
    }
}

fn remove_in_background(path: PathBuf) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || { let _ = std::fs::remove_file(path); })
}

/// O Reabrir só vale se o cartão continua "baixado" no arquivo que ele leu: um Salvar mais novo trocou o arquivo.
fn reopen_is_current(card: Option<&FileCard>, started: &std::path::Path) -> bool {
    matches!(card, Some(FileCard::Saved(saved)) if saved == started)
}

/// Cópia mais nova que isto nunca sai: o programa do sistema pode ainda estar abrindo o arquivo.
const COPY_FRESH: Duration = Duration::from_secs(10 * 60);
const COPY_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
const COPY_MAX_FILES: usize = 100;
const COPY_MAX_BYTES: u64 = 1 << 30;

/// As cópias a apagar: as de mais de um dia e, das restantes, as mais antigas além de 100 arquivos ou 1 GiB. As dos
/// últimos 10 minutos ficam sempre. Data no futuro (relógio mudou) conta como recente.
fn stale_copies(mut copies: Vec<(PathBuf, std::time::SystemTime, u64)>, now: std::time::SystemTime) -> Vec<PathBuf> {
    let age = |at: std::time::SystemTime| now.duration_since(at).unwrap_or_default();
    copies.sort_by(|a, b| b.1.cmp(&a.1));
    let (mut kept, mut bytes, mut stale) = (0usize, 0u64, Vec::new());
    for (path, at, size) in copies {
        let age = age(at);
        let fresh = age < COPY_FRESH;
        if !fresh && (age > COPY_MAX_AGE || kept >= COPY_MAX_FILES || bytes.saturating_add(size) > COPY_MAX_BYTES) {
            stale.push(path);
            continue;
        }
        kept += 1;
        bytes = bytes.saturating_add(size);
    }
    stale
}

/// Bloqueante. Só arquivos comuns da pasta das cópias; erro de um não para os outros.
/// Falha vai ao diário numa linha por varredura, nunca à tela: as cópias são só cache.
fn sweep_private_copies(base: &std::path::Path, now: std::time::SystemTime) {
    let entries = match std::fs::read_dir(base) {
        Ok(entries) => entries,
        // Antes da primeira cópia a pasta não existe: nada a varrer.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => { crate::log_line(&format!("cópias privadas: a pasta não foi lida: {error}")); return; }
    };
    let copies = entries.flatten().filter_map(|entry| {
        let meta = entry.metadata().ok().filter(std::fs::Metadata::is_file)?;
        Some((entry.path(), meta.modified().ok()?, meta.len()))
    }).collect();
    let (mut failed, mut last) = (0usize, None);
    for path in stale_copies(copies, now) {
        if let Err(error) = std::fs::remove_file(path) { failed += 1; last = Some(error); }
    }
    if let Some(error) = last { crate::log_line(&format!("cópias privadas: {failed} não saíram; última: {error}")); }
}

// A conexão que funcionou volta na próxima abertura, como o login do app web; só o dono lê o arquivo.
fn saved_connection_path() -> Option<PathBuf> {
    Some(appearance::dir()?.join("connection.json"))
}

/// Depois de trocar a instalação local, o token salvo pode ficar velho: antes de mostrar "Token recusado",
/// tenta uma vez o token do `.env` local quando o destino bate com a porta loopback da instalação descoberta e não é convite.
async fn try_local_token_recovery(
    api: &Api,
    address: &str,
    refused_token: &str,
    invite: bool,
    error: &Failure,
    read_local_install: impl FnOnce() -> Option<(u16, String)> + Send + 'static,
) -> Option<(String, Vec<SessionInfo>)> {
    let port = api.loopback_port()?;
    if invite || !matches!(error.status, Some(401 | 403)) {
        return None;
    }
    let (install_port, fresh) = match tokio::task::spawn_blocking(read_local_install).await {
        Ok(found) => found?,
        Err(e) => {
            crate::log_line(&format!("token local: a leitura da instalação local falhou: {e}"));
            return None;
        }
    };
    if install_port != port {
        crate::log_line(&format!("token local: servidor recusado na porta {port}, instalação local na {install_port}; sem troca"));
        return None;
    }
    if fresh.trim().is_empty() || fresh.trim() == refused_token.trim() {
        return None;
    }
    let candidate = Api::new(address, &fresh).ok()?;
    match candidate.sessions().await {
        Ok(sessions) => Some((fresh, sessions)),
        Err(e) => {
            crate::log_line(&format!("token local: o token da instalação local também foi recusado ({:?})", e.status));
            None
        }
    }
}

use crate::browser::downloads::downloads_dir as downloads_folder;

fn load_connection() -> Option<(String, String)> { servers::read_saved().ok()?.active }

/// A vez de uma gravação do `connection.json`, tirada na thread da janela: é a ordem em que os pedidos foram feitos.
fn save_ticket() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Uma gravação por vez; a que ficou para trás não roda, senão devolveria ao arquivo a máquina removida depois dela.
static LAST_SAVE: std::sync::Mutex<u64> = std::sync::Mutex::new(0);

fn save_in_order<E>(last: &std::sync::Mutex<u64>, ticket: u64, write: impl FnOnce() -> Result<(), E>) -> Result<(), E> {
    let mut last = last.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if ticket < *last { return Ok(()); }
    write()?;
    *last = ticket;
    Ok(())
}

/// Grava a conexão ativa e as máquinas (o `cp_servers` do web). Arquivo que não se lê recusa a gravação; a máquina que
/// não se lê volta igual, porque o token dela só existe ali.
fn save_connection(path: &std::path::Path, address: &str, token: &str, servers: &[servers::ServerEntry], readded: &HashSet<String>) -> std::io::Result<()> {
    let unread = servers::read_saved_at(path).map_err(std::io::Error::other)?.unread;
    let dir = path.parent().ok_or_else(|| std::io::Error::other("caminho sem pasta"))?;
    std::fs::create_dir_all(dir)?;
    let tmp = path.with_extension("tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)] {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        options.mode(0o600);
    }
    std::io::Write::write_all(&mut options.open(&tmp)?, servers::saved_body(address, token, servers, unread, readded).to_string().as_bytes())?;
    std::fs::rename(&tmp, path)
}

/// Fração da altura da janela que um painel de mod acima da faixa pode ocupar.
const PLUGIN_PANE_MAX_SHARE: f32 = 0.45;
const PLUGIN_PANE_MAX_HEIGHT: f32 = 360.;
/// Menor teto da faixa de baixo: cabe o compositor com a linha de baixo, mesmo com o terminal puxado até o alto.
const BOTTOM_MIN_HEIGHT: f32 = 200.;
/// Cabeçalho da sessão, acima da conversa.
const SESSION_HEADER_HEIGHT: f32 = 44.;
/// Uma linha da faixa do mod, com a margem de baixo dela.
const BAND_MIN_HEIGHT: f32 = 24.;

/// Altura da área entre a conversa e o compositor, onde mod e pergunta se revezam.
fn plugin_space_height(window: &Window) -> f32 { (f32::from(window.viewport_size().height) * PLUGIN_PANE_MAX_SHARE).min(PLUGIN_PANE_MAX_HEIGHT) }

impl Hangar {
    /// Com um mod aberto a pergunta herda a altura dele, para a troca não pular; sem mod, cresce com a janela sem o teto do mod.
    fn question_space_height(&self, readable: bool, window: &Window) -> f32 {
        let ids = if readable { crate::plugin_ui::pane_ids(&self.plugin_panes) } else { Vec::new() };
        let open = self.active_plugin_pane(&ids).is_some();
        let reserve = match self.selected_key().and_then(|key| self.plugin_presentations.get(&key)) {
            Some(presentation) => presentation.reserves_panel(open),
            None => crate::plugin_ui::presentation::Presentation::default().reserves_panel(open),
        };
        if reserve { plugin_space_height(window) } else { f32::from(window.viewport_size().height) * PLUGIN_PANE_MAX_SHARE }
    }
}

/// O formulário da linha da lista, no mesmo formato do `ask_question` do stream.
fn list_form(session: &crate::api::dto::SessionInfo) -> Option<Ask> {
    let raw = session.ask_form.clone()?;
    let payload: crate::api::dto::AskPayload = serde_json::from_value(raw.clone()).ok()?;
    (!payload.questions.is_empty() && payload.interaction_id.is_some()).then(|| Ask::new(payload, &raw))
}

fn select_snapshot(state: &SessionState) -> String { json!([state.question, state.options, state.interaction_id]).to_string() }

fn question_focus_snapshot(ask: Option<&Ask>, state: &SessionState) -> String {
    match ask {
        Some(ask) => format!("ask:{}", ask.payload.interaction_id.as_ref().unwrap_or(&ask.fingerprint)),
        None => format!("select:{}", state.interaction_id.clone().unwrap_or_else(|| select_snapshot(state))),
    }
}

fn select_body(snapshot: &str, option: Option<usize>) -> Option<Value> {
    let (_, _, interaction_id): (Option<String>, Option<Vec<String>>, Option<String>) = serde_json::from_str(snapshot).ok()?;
    let mut body = json!({});
    if let Some(option) = option { body["option"] = json!(option); }
    if let Some(id) = interaction_id { body["interaction_id"] = json!(id); }
    Some(body)
}

/// Texto vazio não sai: a TUI trataria como "mudar nada".
fn select_text_body(snapshot: &str, option: usize, text: &str) -> Option<Value> {
    let text = text.trim();
    if text.is_empty() { return None; }
    let mut body = select_body(snapshot, Some(option))?;
    let line = text.split(['\r', '\n', '\t']).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ");
    body["text"] = Value::String(line);
    Some(body)
}

fn display_body(event: &ChatEvent) -> String {
    match event.kind.as_str() {
        // Skill injetada: o corpo é o SKILL.md, que a linha recolhida só mostra ao abrir.
        "notice" if matches!(event.text.as_deref(), Some("hook_prompt" | "hook_failed")) => {
            let title = activity::web(if event.text.as_deref() == Some("hook_failed") { "notice_hook_failed" } else { "notice_hook_prompt" });
            match event.hook_error.as_deref().filter(|detail| !detail.is_empty()) {
                Some(detail) => format!("{title}\n\n{}", conversation::fenced(detail)),
                None => title,
            }
        }
        "notice" => event.loaded_skill().map(|skill| skill.body).unwrap_or_else(|| tr(&event.body())),
        "assistant_msg" => interaction::plan_display(&event.body()),
        // Anexos viram cartões próprios; o texto mostra só a legenda.
        "user_msg" => {
            let body = event.body();
            if let Some(cards::Card::Codex(card)) = message_card(event) { return card.report; }
            let caption = composer::parse_marked(&body).map(|m| m.caption).unwrap_or(body);
            // Recado de outra sessão: remetente e etiqueta vão para o chip da bolha.
            cards::peer_message(&caption).map(|peer| peer.body).unwrap_or(caption)
        }
        _ => event.body(),
    }
}

/// Mensagem de usuário sem imagem que vira cartão, como no web: o bastão também na fila (é por ela que ele chega); o
/// subagente do Codex só gravado.
fn message_card(event: &ChatEvent) -> Option<cards::Card> {
    if event.kind != "user_msg" || event.image_count.unwrap_or(0) > 0 { return None; }
    let text = event.text.as_deref()?;
    if let Some(baton) = cards::baton(text) { return Some(cards::Card::Baton(baton)); }
    if event.queued() || event.id.starts_with("held:") { return None; }
    cards::codex_subagent(text).map(cards::Card::Codex)
}

/// Hora local "HH:MM" de um instante do transcript.
/// Prazo do cache de prompt (o `cache-chip` do web): ponto verde e minutos em mono; âmbar no fim do prazo, ponto apagado
/// ao expirar. Não é botão: não há o que fazer com ele além de saber.
fn cache_chip(cache: crate::chat::LastCache) -> impl IntoElement {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.);
    cache_chip_at(cache, now)
}

/// O chip num instante dado: a miniatura das novidades (`crate::news`) conta o prazo sem relógio de verdade.
pub(crate) fn cache_chip_at(cache: crate::chat::LastCache, now: f64) -> Stateful<Div> {
    let (_, ending, label) = crate::chat::cache_left(cache, now);
    let web = |key: &str, params: &[(&str, String)]| crate::i18n::tr_web(key, &params.iter().map(|(k, v)| (k.to_string(), v.clone())).collect())
        .unwrap_or_else(|| key.to_owned());
    let tip = match &label {
        Some(label) => web("composer_cache_vale", &[("label", label.clone()),
            ("janela", web(if cache.ttl >= 3600 { "composer_cache_1_hora" } else { "composer_cache_5_min" }, &[]))]),
        None => web("composer_cache_expirou", &[]),
    };
    let (ink, dot) = match (&label, ending) {
        (None, _) => (theme::muted(), theme::muted().opacity(0.5)),
        (Some(_), true) => (theme::warning(), theme::warning()),
        (Some(_), false) => (theme::muted(), theme::success()),
    };
    div().id("composer-cache").flex_shrink_0().h(px(22.)).px(px(6.)).flex().items_center().gap(px(4.))
        .font_family(theme::MONO).text_xs().text_color(ink)
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        .child(div().size(px(6.)).rounded_full().bg(dot))
        .child(label.unwrap_or_else(|| web("composer_expirou", &[])))
}

/// "Trabalhou por 7s · 14:59"; conversa aberta no meio do turno não sabe quando ele começou, e fica só a hora.
/// `end`: quando o fim do turno chegou, que vem antes de ser aplicado se ficou retido esperando o histórico.
fn turn_done_text(start: Option<Instant>, end: Instant) -> String {
    let now = chrono::Local::now() - chrono::Duration::from_std(end.elapsed()).unwrap_or_default();
    let clock = clock(Some(now.timestamp() as f64)).unwrap_or_default();
    match start {
        Some(start) => tr("turn_done").replace("{time}", &chrome::format_elapsed(end.saturating_duration_since(start))).replace("{clock}", &clock),
        None => tr("turn_done_clock").replace("{clock}", &clock),
    }
}

fn clock(ts: Option<f64>) -> Option<String> {
    use chrono::{Local, TimeZone, Timelike};
    let at = Local.timestamp_opt(ts.filter(|ts| ts.is_finite() && *ts > 0.)? as i64, 0).single()?;
    Some(format!("{:02}:{:02}", at.hour(), at.minute()))
}

fn render_source(event: &ChatEvent) -> String { safe_markdown(&display_body(event)) }

/// Caracteres da prévia neste quadro. O resto fracionário passa ao próximo: em `t` segundos entram `floor(pace·t)`,
/// seja qual for a taxa da tela.
fn preview_step(carry: f64, pace: f64, elapsed: f64, remaining: usize) -> (usize, f64) {
    let carry = carry + pace * elapsed;
    let count = (carry.floor() as usize).min(remaining);
    (count, carry - count as f64)
}

fn count_lines(result: &ChatEvent) -> usize {
    result.result.as_deref().unwrap_or("").trim().lines().count()
}

fn toggle_detail(expanded: &mut HashSet<String>, prepared: &mut HashMap<String, Prepared>, key: &str) {
    if expanded.remove(key) {
        prepared.remove(&format!("{key}:input"));
        prepared.remove(&format!("{key}:result"));
        prepared.remove(&memory_card::memory_key(key));
    } else { expanded.insert(key.to_owned()); }
}

fn group_has_state(id: &str, expanded: &HashSet<String>, filters: &HashMap<String, capsule_look::CapsuleFilter>) -> bool {
    expanded.contains(id)
        || filters.contains_key(id)
        || expanded.iter().any(|k| k.strip_prefix(id).is_some_and(|rest| rest.starts_with('#')))
}

/// Registra o último `event.id` de cada grupo que possui estado de abertura/filtro, para que o estado sobreviva
/// quando `FIRST_PAGE` corta o início do grupo e muda o prefixo `g-{primeiro}` antes de `HISTORY_PAGE` chegar.
fn capture_group_anchors(
    items: &[Item],
    events: &[ChatEvent],
    expanded: &HashSet<String>,
    filters: &HashMap<String, capsule_look::CapsuleFilter>,
    anchors: &mut HashMap<String, String>,
) {
    for item in items {
        let (Item::Group { id, tools } | Item::Agents { id, tools }) = item else { continue };
        let Some(last) = tools.last().and_then(|t| events.get(t.call)) else { continue };
        if group_has_state(id, expanded, filters) {
            anchors.insert(last.id.clone(), id.clone());
        } else if anchors.get(&last.id).is_some_and(|mapped| mapped == id) {
            anchors.remove(&last.id);
        }
    }
}

/// Reconcilia chaves de `expanded` e `capsule_filters` quando um grupo troca de `id` entre `FIRST_PAGE` (truncado à
/// esquerda) e `HISTORY_PAGE` (completo) ou `Carregar anteriores`, evitando piscar aberto e fechar depois.
fn reconcile_group_keys(
    items: &[Item],
    events: &[ChatEvent],
    expanded: &mut HashSet<String>,
    filters: &mut HashMap<String, capsule_look::CapsuleFilter>,
    anchors: &mut HashMap<String, String>,
) {
    for item in items {
        let (Item::Group { id, tools } | Item::Agents { id, tools }) = item else { continue };
        let Some(last_ev) = tools.last().and_then(|t| events.get(t.call)) else { continue };
        let matched = tools.iter().rev().find_map(|t| {
            let ev = events.get(t.call)?;
            let mapped = anchors.get(&ev.id)?;
            Some((ev.id.clone(), mapped.clone()))
        });
        if let Some((anchor_ev, old_id)) = matched && old_id != *id {
            if expanded.remove(&old_id) { expanded.insert(id.clone()); }
            let prefix = format!("{old_id}#");
            let children: Vec<String> = expanded.iter().filter(|k| k.starts_with(&prefix)).cloned().collect();
            for child in children {
                expanded.remove(&child);
                expanded.insert(format!("{id}{}", &child[old_id.len()..]));
            }
            if let Some(filter) = filters.remove(&old_id) {
                filters.insert(id.clone(), filter);
            }
            if anchor_ev != last_ev.id { anchors.remove(&anchor_ev); }
            anchors.insert(last_ev.id.clone(), id.clone());
        } else if group_has_state(id, expanded, filters) {
            anchors.insert(last_ev.id.clone(), id.clone());
        }
    }
}

fn prepare_detail(full: String) -> Prepared {
    let total = full.chars().count();
    let (shown, clipped) = conversation::clip(&full, DETAIL_MAX);
    let fenced = conversation::fenced(shown);
    Prepared::Detail { fenced, total, clipped, full: full.into() }
}

/// A bolha entregue sem prova que segura a fila: o servidor aceita descartá-la (desiste e tira).
fn holds_queue(event: &ChatEvent, problem: Option<&str>) -> bool {
    matches!(problem, Some("terminal_input_delivery_unproved" | "terminal_input_delivery_composer_busy"))
        && event.queued() && event.queued_consumed != Some(true) && event.queued_confirmed != Some(true)
        && event.queued_delivered == Some(true) && event.desistiu != Some(true)
}

/// Descartar tira a entrada, não o texto do campo do terminal: com texto lá, um Enter depois o mandaria como
/// mensagem nova. A pessoa apaga ou envia no terminal, e o Descartar volta.
fn discardable(event: &ChatEvent, problem: Option<&str>) -> bool {
    holds_queue(event, problem) && problem != Some("terminal_input_delivery_composer_busy")
}

/// Mensagem sem entrega com o processo vivo e surdo: só a pessoa reabre, pelo painel "Na fila", onde ela espera.
const STALLED: &str = "headless_delivery_stalled";

/// A bolha ainda na fila, parada pelo problema da sessão: o motivo vai nela, não só na faixa do fim.
fn stuck_note(event: &ChatEvent, problem: Option<&str>) -> Option<&'static str> {
    if !event.queued() || event.queued_delivered == Some(true) || event.desistiu == Some(true) { return None; }
    match problem {
        Some("terminal_input_delivery_unproved" | "terminal_input_delivery_composer_busy") => Some("queue_held"),
        Some("terminal_input_no_safe_delivery") => Some("no_safe_delivery"),
        _ => None,
    }
}

/// Texto da nota sob uma mensagem e se ela é aviso real (`true` = amarelo) ou apenas estado normal
/// em trânsito (`false` = cinza discreto, como `delivering` e `queued` sem travamento).
fn message_delivery_note(event: &ChatEvent, problem: Option<&str>, headless: bool) -> (Option<String>, bool) {
    let mut notes = Vec::new();
    let mut warning = false;
    if (event.desistiu == Some(true) || event.id.starts_with("held:") || event.hook_error.is_some())
        && !(event.kind == "notice" && matches!(event.text.as_deref(), Some("hook_prompt" | "hook_failed"))) {
        notes.push(event.hook_error.clone().unwrap_or_else(|| tr("delivery_failed")));
        warning = true;
    }
    if event.desistiu == Some(true) {
        // Já marcado acima com `delivery_failed`.
    } else if holds_queue(event, problem) {
        notes.push(tr("delivery_unproved"));
        warning = true;
    } else if let Some(note) = stuck_note(event, problem) {
        notes.push(tr(note));
        warning = true;
    } else if crate::queue_panel::conversation_waiting(event) {
        // Mostrado no bloco `waiting` dedicado ("Na conversa · Enviar agora").
    } else if event.queued() && event.queued_consumed != Some(true) && event.queued_confirmed != Some(true) {
        if event.queued_delivered != Some(true) {
            notes.push(tr("queued"));
        } else if !headless {
            // Sessão sem terminal entrega direto no cano do processo: sem erro, a bolha fica limpa.
            notes.push(tr("delivering"));
        }
    }
    if event.is_error == Some(true) {
        notes.push(tr("tool_error"));
        warning = true;
    }
    ((!notes.is_empty()).then(|| notes.join(" · ")), warning)
}

/// Nota de rodapé do resultado imediato do envio; sem terminal, `Delivered` fica limpo.
fn delivery_outcome_note(outcome: &SendOutcome, headless: bool) -> Option<(String, bool)> {
    match outcome {
        SendOutcome::Delivered if headless => None,
        SendOutcome::Delivered => Some((tr("delivered"), false)),
        SendOutcome::Queued => Some((tr("queued"), false)),
        SendOutcome::Uncertain => Some((tr("delivery_uncertain"), true)),
        SendOutcome::Rejected(reason) => Some((reason.clone(), true)),
    }
}

fn prepare_message(event: &ChatEvent, dead: &HashSet<String>) -> Prepared {
    let card = message_card(event);
    let body = display_body(event);
    // Recado de outra sessão também é escrito por agente: cita arquivo do mesmo jeito que a resposta.
    let cites = event.is_agent_speech() || peer_of(event).is_some();
    let mut map = source_map::SourceMap { source_len: body.len(), ..Default::default() };
    // Caminho que vira anexo embaixo (só na resposta, a única com anexo citado) não aparece de novo no texto.
    let hidden = if event.is_agent_speech() { composer::attachment_paths(&body) } else { Vec::new() };
    let source = if cites { composer::citation_markdown_mapped(&body, &|p| dead.contains(p), &hidden, &mut map.cite) } else { body.clone() };
    let markdown = safe_markdown_mapped(&source, &mut map.safe);
    // Mensagem do usuário com citação ou elemento: os blocos saem formatados, nunca crus.
    let refs = (event.kind == "user_msg" && peer_of(event).is_none()).then(|| quotes::ref_message(&body)).flatten().map(std::rc::Rc::new);
    Prepared::Message { markdown, blank: body.trim().is_empty(), card, map: std::rc::Rc::new(map), refs, letters: Default::default() }
}

// Identidade do conteúdo de uma linha que não é mensagem: muda quando chega resultado ou o grupo cresce.
fn signature(item: &Item, events: &[ChatEvent]) -> String {
    // O raciocínio dentro do grupo da Árvore conta pelo tamanho do texto, como no bloco de pensamento.
    let tool = |t: &Tool| format!("{}>{}:{}", events[t.call].id, t.result.map(|i| events[i].id.as_str()).unwrap_or(""),
        events[t.call].text.as_deref().filter(|_| events[t.call].kind == "thinking").map_or(0, str::len));
    match item {
        Item::Event(_) => String::new(),
        Item::Orphan(i) => events[*i].result.as_deref().map(str::len).unwrap_or(0).to_string(),
        Item::Tool(t) => tool(t),
        Item::Group { tools, .. } | Item::Agents { tools, .. } => tools.iter().map(tool).collect::<Vec<_>>().join(","),
        Item::Tasks { tasks, .. } => format!("{tasks:?}"),
    }
}

/// Caixa da linha de trabalho. Mesma altura rodando ou parada: trocar de uma para a outra não remede a lista.
pub(crate) fn working_line_box() -> Div { div().relative().h(px(38.)).flex().items_center().gap(px(8.)) }

/// Marca e verbo da linha de trabalho; os segundos, quando há, entram depois. A miniatura das novidades usa a mesma.
pub(crate) fn working_line(mark: AnyElement, verb: String) -> Div {
    working_line_box().child(mark).child(div().min_w_0().truncate().text_size(px(12.)).text_color(theme::muted()).child(verb))
}

/// Rótulo de cima da linha que não é bolha nem resposta (aviso, erro), onde ele é informação.
pub(crate) fn message_label(label: String, error: bool) -> Div {
    div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(if error { theme::warning() } else { theme::muted() }).child(label)
}

/// A marca da filha cujo pai fechou ou morreu: ela segue aberta, sem pai.
fn orphan_label(parent: &str) -> String { tr_shared("session_orphaned_from", &[("name", parent)]) }

/// O verbo do spinner do terminal ("Sketching… (6s · esc to interrupt)" → "Sketching…"); rótulo sem ele, "Trabalhando…".
/// Os segundos são contados por nós, então os do terminal saem junto com o resto dos parênteses.
/// Extrai o rótulo vivo do spinner (aceita `…` do Claude/Codex e `...` do Antigravity CLI, normalizando para `…`).
pub(super) fn live_activity_label(label: Option<&str>) -> Option<String> {
    let head = label?.split(" (").next()?.trim();
    if let Some(stem) = head.strip_suffix("...") {
        let stem = stem.trim_end();
        return (!stem.is_empty()).then(|| format!("{stem}…"));
    }
    (head.ends_with('…') && head.chars().count() > 1).then(|| head.to_owned())
}

/// O que acontece agora: a ferramenta em uso, que diz mais que o verbo do terminal, e sem ela o verbo.
fn doing_label(tool: Option<&hangar_api::session::CurrentTool>, label: Option<&str>) -> Option<String> {
    tool.map(row_pieces::current_tool_text).or_else(|| live_activity_label(label))
}

fn working_verb(label: Option<&str>) -> String {
    live_activity_label(label).unwrap_or_else(|| tr("working_line"))
}

/// "↓ 28.9k tokens" do terminal como a conversa nova diz: "↓ 28,9k tokens neste turno", com a vírgula do português.
fn turn_tokens_text(tokens: &str) -> String {
    let count = tokens.trim_end_matches("tokens").trim();
    let count = if crate::i18n::english() { count.to_owned() } else { count.replace('.', ",") };
    tr("beta_turn_tokens").replace("{count}", &count)
}

/// A contagem de tokens dos parênteses do spinner ("… (37s · ↓ 1.4k tokens · thought for 5s)" → "↓ 1.4k tokens").
fn working_tokens(label: Option<&str>) -> Option<String> {
    let inside = label?.split_once(" (")?.1.trim_end_matches(')');
    inside.split(" · ").map(str::trim).find(|part| part.starts_with(['↑', '↓']) && part.ends_with("tokens")).map(str::to_owned)
}

fn preview_source(preview: &Preview) -> String {
    if preview.md { return safe_markdown(&composer::citation_markdown(&crate::mend::close_hanging(&interaction::plan_display(&preview.text)))); }
    let line_count = preview.text.lines().count();
    let source = if preview.full || line_count <= 10 { preview.text.as_str() }
        else { &preview.text[preview.text.match_indices('\n').nth(line_count - 11).map(|(index, _)| index + 1).unwrap_or(0)..] };
    let mut output = String::with_capacity(source.len());
    for ch in source.chars() {
        match ch {
            '\n' => output.push_str("  \n"),
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '\\' | '`' | '*' | '_' | '[' | ']' | '(' | ')' | '#' | '+' | '-' | '!' | '>' | '~' | '|' => {
                output.push('\\');
                output.push(ch);
            }
            _ => output.push(ch),
        }
    }
    output
}

/// A fonte da prévia em markdown guardada entre os passos do streaming: o começo que já não muda fica pronto, e
/// cada passo refaz só o fim do texto. O resultado é o de `preview_source`.
#[derive(Default)]
struct PreviewSource {
    /// Começo do texto já sem as marcas do protocolo, sempre em fim de linha.
    stable: String,
    /// `stable` com as citações e o escape aplicados.
    output: String,
    fence: composer::CitationFence,
    safe: SafeState,
    mend_tail: crate::mend::TailScanState,
}

impl PreviewSource {
    fn source(&mut self, preview: &Preview) -> String {
        if !preview.md { return preview_source(preview); }
        let plain = interaction::plan_display_cow(&preview.text);
        // Texto que não continua o guardado (outra resposta, marcação refeita mais atrás): começa de novo.
        if !plain.starts_with(&self.stable) { *self = Self::default(); }
        let mended = crate::mend::close_hanging_from(&plain, self.stable.len(), self.mend_tail);
        if !mended.starts_with(&self.stable) { *self = Self::default(); }
        let kept = self.stable.len();
        // O `close_hanging` só mexe no fim: linha inteira que ele deixou como chegou não muda mais.
        let same = plain.as_bytes().get(kept..).map_or(0, |rest| rest.iter().zip(&mended.as_bytes()[kept..]).take_while(|(a, b)| a == b).count());
        let end = mended.as_bytes()[kept..kept + same].iter().rposition(|byte| *byte == b'\n').map_or(kept, |at| kept + at + 1);
        let alive = |_: &str| false;
        if end > kept {
            let mut fence = self.fence;
            let cited = composer::citation_markdown_resumed(&mended[kept..end], &alive, &[], &mut source_map::Edits::default(), &mut fence);
            // A emenda com o resto só vale em fim de linha, também depois das citações.
            if cited.ends_with('\n') {
                self.output.push_str(&safe_markdown_resumed(&cited, &mut source_map::Edits::default(), &mut self.safe));
                self.mend_tail.advance(&mended[kept..end], kept);
                self.stable.push_str(&mended[kept..end]);
                self.fence = fence;
            }
        }
        let (mut fence, mut safe) = (self.fence, self.safe);
        let cited = composer::citation_markdown_resumed(&mended[self.stable.len()..], &alive, &[], &mut source_map::Edits::default(), &mut fence);
        let mut output = String::with_capacity(self.output.len() + cited.len() + 8);
        output.push_str(&self.output);
        output.push_str(&safe_markdown_resumed(&cited, &mut source_map::Edits::default(), &mut safe));
        output
    }
}

fn safe_markdown(source: &str) -> String { safe_markdown_mapped(source, &mut source_map::Edits::default()) }

/// Como `safe_markdown`, anotando em `edits` cada trecho trocado (escape, imagem).
fn safe_markdown_mapped(source: &str, edits: &mut source_map::Edits) -> String {
    if !source.contains('<') && !source.contains("![") { return source.to_owned(); }
    safe_markdown_resumed(source, edits, &mut SafeState::default())
}

/// Cerca e código em linha abertos no fim de um texto.
type SafeState = (Option<char>, Option<usize>);

/// Como `safe_markdown_mapped`, para um texto que continua outro em fim de linha: parte de `state` e deixa nele o
/// estado do fim deste.
fn safe_markdown_resumed(source: &str, edits: &mut source_map::Edits, state: &mut SafeState) -> String {
    let mut output = String::with_capacity(source.len());
    let (mut fence, mut inline) = *state;
    let mut line_start = 0;
    for line in source.split_inclusive('\n') {
        let line_at = line_start;
        line_start += line.len();
        let trimmed = line.trim_start();
        let marker = if trimmed.starts_with("```") { Some('`') }
            else if trimmed.starts_with("~~~") { Some('~') } else { None };
        if let Some(marker) = marker {
            if fence.is_none() { fence = Some(marker); }
            else if fence == Some(marker) { fence = None; }
            output.push_str(line);
            continue;
        }
        if fence.is_some() { output.push_str(line); continue; }
        let mut chars = line.char_indices().peekable();
        while let Some((at, ch)) = chars.next() {
            if ch == '`' {
                let mut run = 1;
                while chars.peek().is_some_and(|&(_, next)| next == '`') { chars.next(); run += 1; }
                inline = match inline { Some(open) if open == run => None, None => Some(run), other => other };
                for _ in 0..run { output.push('`'); }
            } else if inline.is_none() && ch == '<' && chars.peek().is_some_and(|&(_, next)| next.is_ascii_alphabetic() || matches!(next, '/' | '!')) {
                let from = output.len();
                output.push_str("&lt;");
                edits.push(line_at + at..line_at + at + 1, from..output.len());
            } else if inline.is_none() && ch == '!' && chars.peek().is_some_and(|&(_, next)| next == '[') {
                let from = output.len();
                let consumed = match image_markdown(&line[at + 1..]) {
                    Some((text, used)) => {
                        output.push_str(&text);
                        while chars.peek().is_some_and(|&(next, _)| next <= at + used) { chars.next(); }
                        used + 1
                    }
                    None => { output.push_str("\\!"); 1 }
                };
                edits.push(line_at + at..line_at + at + consumed, from..output.len());
            } else { output.push(ch); }
        }
    }
    *state = (fence, inline);
    output
}

/// `[alt](alvo)` depois do `!`: a miniatura sai como anexo da bolha, e no texto fica o link (remoto) ou só o rótulo
/// (local, como no web). Devolve o texto e quantos bytes consumiu; `None` = não é imagem em markdown.
fn image_markdown(rest: &str) -> Option<(String, usize)> {
    let close = rest.find("](")?;
    let alt = &rest[1..close];
    let len = rest[close + 2..].find(')')?;
    let target = &rest[close + 2..close + 2 + len];
    if alt.contains(['[', ']', '\n']) || target.is_empty() || target.contains(|c: char| c.is_whitespace() || c == '<' || c == '>') { return None; }
    let alt = alt.trim().replace('<', "&lt;");
    let remote = target.starts_with("http://") || target.starts_with("https://");
    let text = match (remote, alt.is_empty()) {
        (true, true) => format!("[{target}]({target})"),
        (true, false) => format!("[{alt}]({target})"),
        (false, true) => composer::basename(target).replace('<', "&lt;"),
        (false, false) => alt,
    };
    Some((text, close + 3 + len))
}

async fn forward_stream(api: Api, name: Option<String>, connection: u64, selection: Option<u64>, target: async_channel::Sender<Envelope>) {
    forward_stream_to_from(api, name, None, connection, selection, target, Payload::Stream).await;
}

async fn forward_stream_from(api: Api, name: Option<String>, initial_cursor: Option<String>, connection: u64, selection: Option<u64>, target: async_channel::Sender<Envelope>) {
    forward_stream_to_from(api, name, initial_cursor, connection, selection, target, Payload::Stream).await;
}

async fn forward_stream_to(api: Api, name: Option<String>, connection: u64, selection: Option<u64>, target: async_channel::Sender<Envelope>, payload: impl Fn(Update) -> Payload + Send + Sync) {
    forward_stream_to_from(api, name, None, connection, selection, target, payload).await;
}

async fn forward_stream_to_from(api: Api, name: Option<String>, initial_cursor: Option<String>, connection: u64, selection: Option<u64>, target: async_channel::Sender<Envelope>, payload: impl Fn(Update) -> Payload + Send + Sync) {
    let (tx, rx) = async_channel::bounded(128);
    let producer = async {
        api::sse::run_from(api, name, initial_cursor, tx.clone()).await;
        tx.close();
    };
    let consumer = async {
        while let Ok(update) = rx.recv().await {
            if target.send(Envelope { connection, selection, payload: payload(update) }).await.is_err() { break; }
        }
    };
    tokio::pin!(producer, consumer);
    tokio::select! {
        _ = &mut producer => { consumer.await; }
        _ = &mut consumer => {}
    }
}

impl Hangar {
    /// Barra lateral ou faixa de abas (em cima ou embaixo), conforme Aparência.
    fn render_nav(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let selected_name = self.selected.as_ref().map(|s| s.name.clone());
        if appearance::get().navigation.tabs() { self.render_tabs(window, cx) }
            else { self.render_sidebar(selected_name.as_deref(), window, cx) }
    }

    /// Conversa sem mensagens (ou aguardando a primeira mensagem / iniciando): a marca do harness,
    /// pílulas de contexto (modelo e pasta) e o convite, centralizados para todos os providers.
    fn render_empty_chat(&self) -> Div {
        let provider = self.provider().0;
        let hint = if self.selected.as_ref().is_some_and(SessionInfo::orq) { tr_shared("erro_sessao_orq", &[]) }
            else { tr("empty_chat_hint").replace("{agent}", agent_name(provider)) };
        self.render_empty_chat_with(tr("empty_chat"), hint)
    }

    fn render_empty_chat_with(&self, title: String, hint: String) -> Div {
        let provider = self.provider().0;
        let (color, glyph) = theme::provider(provider);
        // Superfície dos menus por baixo da marca com contorno sutil na cor do harness.
        let mark = div().size(px(56.)).rounded(px(16.)).bg(theme::popup_fill(theme::raised()))
            .border_1().border_color(color.opacity(0.35))
            .shadow(theme::popover_shadow()).flex().items_center().justify_center().text_color(color)
            .map(|el| match chrome::provider_logo(provider, 32., color) {
                Some(logo) => el.child(logo),
                None => el.text_size(px(24.)).font_weight(FontWeight::BOLD).child(glyph),
            });
        let pill = |text: String, accent: bool| {
            div().px(px(8.)).py(px(2.)).rounded(px(999.)).border_1()
                .border_color(if accent { color.opacity(0.30) } else { theme::border() })
                .bg(if accent { color.opacity(0.10) } else { theme::boxed() })
                .text_xs().text_color(if accent { color } else { theme::muted() })
                .child(text)
        };
        let mut meta: Vec<AnyElement> = vec![pill(agent_name(provider).to_owned(), true).into_any_element()];
        if let Some(selected) = self.selected.as_ref() {
            if let Some(model) = selected.model.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
                meta.push(pill(model.to_owned(), false).into_any_element());
            }
            if let Some(cwd) = selected.cwd.as_deref().and_then(|c| c.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next()).filter(|d| !d.is_empty()) {
                meta.push(pill(cwd.to_owned(), false).into_any_element());
            }
        }
        div().flex_1().px_6().pb_6().flex().flex_col().items_center().justify_center().gap_3()
            .child(mark)
            .child(div().flex().flex_wrap().items_center().justify_center().gap(px(6.)).children(meta))
            .child(div().flex().flex_col().items_center().gap_1()
                .child(div().text_base().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
                .child(div().max_w(px(380.)).text_sm().text_center().text_color(theme::muted())
                    .child(hint)))
    }

    /// Rodapé da linha `orq`, como o do web: sem campo de digitar, o selo e o botão que abre o árbitro da orquestração.
    fn render_orq_footer(&self, orq: &str, cx: &mut Context<Self>) -> Div {
        // A linha `orq` aberta é da máquina da sessão aberta, e o árbitro também.
        let target = sidebar::Target::new(&self.open_server(), orq);
        div().w_full().py_3().flex().flex_col().items_center().gap_2()
            .child(div().text_sm().text_color(theme::muted()).child(tr_shared("orq_row_badge", &[])))
            .child(Button::new("orq-talk-to-arbiter").small().label(tr_shared("orq_talk_to_arbiter", &[]))
                .disabled(self.arbiter_of(&target).is_none())
                .on_click(cx.listener(move |this, _, window, cx| this.open_arbiter(&target, window, cx))))
    }

    /// Lido da lista atual da máquina dela, não da linha guardada ao abrir: a sucessão troca o árbitro sem trocar a linha `orq`.
    fn arbiter_of(&self, orq: &sidebar::Target) -> Option<&SessionInfo> {
        let list = self.sessions_of(&orq.server);
        list.iter().find(|s| s.name == orq.name).and_then(|s| s.arbiter(list))
    }

    /// Abre o árbitro com o campo focado, como o clique na linha dele.
    fn open_arbiter(&mut self, orq: &sidebar::Target, window: &mut Window, cx: &mut Context<Self>) {
        let Some(arbiter) = self.arbiter_of(orq) else { return };
        let target = sidebar::Target::new(&orq.server, &arbiter.name);
        self.open_target(&target, window, cx);
    }

    /// Foco no campo depois de escolher uma conversa, só se ela tem compositor desenhado.
    fn focus_composer_for(&mut self, session: &SessionInfo, window: &mut Window, cx: &mut Context<Self>) {
        if !self.connection_dialog && session.takes_messages() { self.composer.update(cx, |input, cx| input.focus(window, cx)); }
    }

    fn history_controls(&self, cx: &Context<Self>) -> Div {
        let rule = || div().flex_1().min_w_0().h(px(1.)).bg(theme::border());
        div().flex().items_center().gap(px(8.)).min_w_0()
            .child(rule())
            .when(self.has_older, |el| el.child(older_button("older", self.loading || self.replace_on_history)
                .on_click(cx.listener(|this, _, _, cx| this.load_older(cx)))))
            .when(self.has_older, |el| el.child(div().min_w_0().truncate().text_xs().text_color(theme::muted())
                .child(format!("{} {}", tr("history_window"), self.history_limit))))
            .when(self.loading, |el| el.child(div().text_sm().text_color(theme::muted()).child(tr("loading"))))
            .child(rule())
    }

    /// Entre o cabeçalho e a faixa de baixo: o cartão de antes da conversa, a lista ou o aviso de vazio.
    fn render_conversation_area(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // A miniatura só conta como vista quando a conversa é desenhada: guardada entre quadros, ela segue na tela.
        self.media.next_frame();
        self.rich_frame = self.render_tick;
        api::open_trace(|| format!("conversation render rows={} loading={}", self.row_ids.len(), self.loading));
        if api::open_trace_on() { window.on_next_frame(|_, _| api::open_trace(|| "next frame".into())); }
        self.chat_open_rendered(window);
        self.schedule_deferred_session_work(window, cx);
        let mut content = div().size_full().flex().flex_col();
        let prethread = self.render_prethread(cx);
        if let Some(selected) = &self.selected {
            if sidebar::fallen(selected) {
                // Sem transcript não há stream nem faixa de problema: a frase vem da linha da lista, com o Reabrir.
                let target = sidebar::Target::new(&self.open_server(), &selected.name);
                let busy = self.sidebar.reopening.contains(&target);
                let buttons: Vec<Button> = sidebar::reopen_choices(selected).iter().map(|choice| {
                    let (target, continue_turn, life) = (target.clone(), choice.continues(), selected.lifecycle_id.clone());
                    let label = if busy { format!("{}…", choice.label()) } else { choice.label() };
                    Button::new(if continue_turn { "fallen-reopen-continue" } else { "fallen-reopen" }).small().when(continue_turn, |b| b.outline())
                        .label(label).disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| this.reopen_with(target.clone(), continue_turn, life.clone(), cx)))
                }).collect();
                content = content.child(div().flex_1().p_6().flex().flex_col().items_start().gap_3().text_sm().text_color(theme::warning())
                    .child(selected.problema.as_deref().and_then(problem_text).unwrap_or_default())
                    .child(div().flex().items_center().gap_2().children(buttons)));
            } else if self.row_ids.is_empty() && let Some(card) = prethread {
                content = content.child(card);
            } else if self.row_ids.is_empty() && selected.waiting_for_first_input() {
                let sent = self.selected_key().is_some_and(|key| {
                    matches!(self.delivery.outcome(&key), Some(SendOutcome::Delivered | SendOutcome::Queued))
                });
                let hint = if sent { tr_shared("chat_mensagem_enviada_kimi", &[]) }
                    else if selected.provider == "antigravity" { tr("chat_send_first_antigravity") }
                    else { tr_shared("chat_envie_primeira_kimi", &[]) };
                content = content.child(self.render_empty_chat_with(tr("empty_chat"), hint));
            } else if self.row_ids.is_empty() && !selected.readable() {
                let hint = tr(if selected.tracked == Some(false) { "untracked" } else { "starting" });
                content = content.child(self.render_empty_chat_with(agent_name(&selected.provider).to_owned(), hint));
            } else {
                if self.row_ids.is_empty() && self.loading {
                    content = content.child(render_history_skeleton());
                } else if self.has_older || self.loading {
                    let history = self.history_controls(cx).py_2();
                    content = content.child(if appearance::conversation_beta() { self.chat_column(window).band(history).flex_shrink_0() }
                        else { in_column(history) });
                }
                if self.row_ids.is_empty() && !self.loading && self.error.is_none() {
                    content = content.child(self.render_empty_chat());
                } else if !self.row_ids.is_empty() || !self.loading {
                    let view = cx.entity().downgrade();
                    // Leitura Folha: uma folha da largura da coluna atrás das mensagens, com o fundo nas margens.
                    let sheet = (appearance::get().effective_reading() == appearance::Reading::Sheet).then(|| div().absolute().inset_0()
                        .px(px(16.)).pt(px(4.)).pb(px(8.)).flex().justify_center()
                        .child(column_box().h_full().rounded(px(14.)).border_1().border_color(theme::border())
                            .bg(theme::sheet()).shadow(theme::sheet_shadow())));
                    self.paint_quote_flash(cx);
                    self.paint_media_flash(cx);
                    let cite_offer = self.render_cite_offer(window, cx);
                    let coord_float = self.render_coordination_float(window, cx);
                    let has_coord_float = coord_float.is_some();
                    // A pílula surgiu com a conversa parada no fim: sem isto a última linha ficava atrás dela até outro redesenho.
                    if has_coord_float && !self.coord_float.reserved { self.follow_bottom_grew(coordination_float::PILL_RESERVE); }
                    self.coord_float.reserved = has_coord_float;
                    content = content.child(div().relative().flex_1().min_h_0().flex().flex_col()
                        // A seleção numa resposta oferece "Citar" ao soltar o mouse.
                        .capture_any_mouse_up(cx.listener(|this, event: &MouseUpEvent, window, cx| this.selection_released(event, window, cx)))
                        .children(cite_offer)
                        .children(sheet)
                        .child(page_card::Paint::edge(&self.pages.paint, true))
                        .child(list(self.list_state.clone(), move |i, window, cx| {
                            view.update(cx, |this, cx| this.render_row(i, window, cx)).unwrap_or_else(|_| div().into_any_element())
                        }).flex_1().min_h_0().when(has_coord_float, |el| el.pb(px(coordination_float::PILL_RESERVE))))
                        .child(page_card::Paint::edge(&self.pages.paint, false))
                        .child(self.wheel_layer(cx))
                        .children(self.render_rail(cx))
                        .children(self.render_jump_pill(cx))
                        .children(coord_float)
                        .child(self.rail_watch())
                        .child(self.older_watch(cx))
                        .children(self.render_find(cx)));
                    self.schedule_scroll(window, cx);
                    self.sync_question_dock(window, cx);
                }
            }
        } else { content = content.child(self.render_new_chat(window, cx)); }
        content.into_any_element()
    }

    /// Quem atende o clique num botão de mod; sessão só leitura deixa os botões como rótulo.
    fn plugin_press(&self, cx: &mut Context<Self>) -> Option<crate::plugin_ui::Press> {
        if self.selected.as_ref().is_some_and(|s| s.read_only()) { return None; }
        let view = cx.entity().downgrade();
        Some(std::rc::Rc::new(move |site: &str, button: &crate::plugin_ui::Control, _: &mut Window, cx: &mut App| {
            let (site, button) = (site.to_owned(), button.clone());
            let _ = view.update(cx, |this, cx| this.press_plugin(site, button, cx));
        }))
    }

    /// Minimizar só muda a apresentação local, inclusive em uma sessão de leitura.
    fn plugin_minimize(&self, cx: &mut Context<Self>) -> Option<crate::plugin_ui::Minimize> {
        let view = cx.entity().downgrade();
        Some(std::rc::Rc::new(move |site: &str, window: &mut Window, cx: &mut App| {
            let site = site.to_owned();
            let _ = view.update(cx, |this, cx| this.minimize_plugin(site, window, cx));
        }))
    }

    /// Chama uma rota `plugin/<ação>` da sessão aberta; a resposta volta como o `Payload` que `wrap` monta.
    fn spawn_plugin(&self, action: &'static str, body: Value, wrap: impl FnOnce(Result<Value, Failure>) -> Payload + Send + 'static) {
        let (Some(api), Some(session)) = (self.session_api(), self.selected.clone()) else { return };
        let (connection, selection, tx) = (self.connection, self.selection, self.tx.clone());
        self.runtime.spawn(async move {
            let mut result = api.act(&session.name, &["plugin", action], Some(body.clone()), false, 10).await;
            if let Err(error) = &result
                && let Some((retry, older)) = crate::plugin_ui::older_server_retry(action, &body, error.status) {
                result = api.act(&session.name, &["plugin", retry], Some(older), false, 10).await;
            }
            let _ = tx.send(Envelope { connection, selection: Some(selection), payload: wrap(result) }).await;
        });
    }

    fn press_plugin(&mut self, site: String, button: crate::plugin_ui::Control, cx: &mut Context<Self>) {
        self.spawn_plugin("press", json!({"site": site, "plugin": button.plugin, "key": button.key}), Payload::PluginPressed);
        cx.notify();
    }

    fn minimize_plugin(&mut self, site: String, window: &mut Window, cx: &mut Context<Self>) {
        // Não fecha no terminal: assim o conteúdo e a aba continuam disponíveis para restaurar.
        self.keep_plugin_hovered_without(Some(&site));
        if let Some(key) = self.selected_key() { self.plugin_presentations.entry(key).or_default().minimize(); }
        if self.selected.as_ref().is_some_and(|session| session.takes_messages()) {
            self.composer.update(cx, |input, cx| input.focus(window, cx));
        } else { self.root_focus.focus(window, cx); }
        cx.notify();
    }

    fn open_plugin(&mut self, site: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(site) = site {
            let ids = crate::plugin_ui::pane_ids(&self.plugin_panes);
            if !ids.iter().any(|id| id == site) { return; }
            if self.active_plugin_pane(&ids).as_deref() != Some(site) {
                self.show_plugin(site.to_owned(), cx);
            }
        }
        if let Some(key) = self.selected_key() { self.plugin_presentations.entry(key).or_default().restore(); }
        if self.selected.as_ref().is_some_and(|session| session.takes_messages()) {
            self.composer.update(cx, |input, cx| input.focus(window, cx));
        } else { self.root_focus.focus(window, cx); }
        cx.notify();
    }

    fn toggle_plugin(&mut self, site: &str, window: &mut Window, cx: &mut Context<Self>) {
        let ids = crate::plugin_ui::pane_ids(&self.plugin_panes);
        let active = self.active_plugin_pane(&ids);
        let expanded = self.selected_key().and_then(|key| self.plugin_presentations.get(&key))
            .is_some_and(|view| view.reserves_panel(!ids.is_empty()));
        if expanded && active.as_deref() == Some(site) {
            self.minimize_plugin(site.to_owned(), window, cx);
        } else {
            self.open_plugin(Some(site), window, cx);
        }
    }

    /// Hover dos mods depois de um evento novo ou de uma troca de aba: fica só o trecho ainda desenhado na faixa ou no
    /// painel da frente.
    fn keep_plugin_hovered(&mut self) { self.keep_plugin_hovered_without(None); }

    /// Como `keep_plugin_hovered`, tirando o painel oculto dos lugares à vista.
    fn keep_plugin_hovered_without(&mut self, gone: Option<&str>) {
        if self.plugin_hovered.is_empty() { return; }
        let ids = crate::plugin_ui::pane_ids(&self.plugin_panes);
        let active = self.active_plugin_pane(&ids).filter(|id| Some(id.as_str()) != gone);
        let pane = active.as_deref()
            .and_then(|id| self.plugin_panes.iter().find(|p| p["id"].as_str() == Some(id)).map(|p| (id, &p["tree"])));
        // A mesma faixa do desenho: sem as linhas que um cartão substitui, os caminhos batem com os desenhados.
        let band = crate::plugin_ui::shown_band(&self.plugin_band, appearance::get().task_list,
            &crate::plugin_ui::replaced_strips(&self.plugin_context_cards));
        let places: Vec<(&str, &Value)> = band.as_deref().map(|tree| (crate::plugin_ui::BAND_SITE, tree)).into_iter().chain(pane).collect();
        crate::plugin_ui::keep_hovered(&mut self.plugin_hovered, &places);
    }

    /// Trilha de etapas aberta ou fechada pela pessoa, por painel; troca de sessão a fecha.
    fn plugin_toggle_steps(&self, cx: &mut Context<Self>) -> crate::plugin_ui::Hover {
        let view = cx.entity().downgrade();
        std::rc::Rc::new(move |id: &str, open: bool, _: &mut Window, cx: &mut App| {
            let id = id.to_owned();
            let _ = view.update(cx, |this, cx| {
                if open { this.plugin_open_steps.insert(id); } else { this.plugin_open_steps.remove(&id); }
                // A trilha mora no painel de baixo e na tela grande, que é da raiz.
                this.redraw(panes::Area::Bottom, cx);
                // A prévia da aba também desenha a faixa na raiz, fora da área de baixo.
                if this.plugin_expanded_shown() || this.tab_preview.is_some() { this.notify_areas(panes::AreaSet::NONE, cx); }
            });
        })
    }

    /// Hover dos mods: o app guarda os trechos com o ponteiro e redesenha a área de baixo quando muda (e a raiz, que
    /// desenha a tela grande do cartão).
    fn plugin_hover(&self, cx: &mut Context<Self>) -> crate::plugin_ui::Hover {
        let view = cx.entity().downgrade();
        std::rc::Rc::new(move |id: &str, on: bool, _: &mut Window, cx: &mut App| {
            let id = id.to_owned();
            let _ = view.update(cx, |this, cx| {
                let changed = if on { this.plugin_hovered.insert(id) } else { this.plugin_hovered.remove(&id) };
                if changed {
                    this.redraw(panes::Area::Bottom, cx);
                    if this.plugin_expanded_shown() { this.notify_areas(panes::AreaSet::NONE, cx); }
                }
            });
        })
    }

    /// Os campos dos mods acompanham a árvore. O valor desenhado entra conforme o `FieldSync`: com a pessoa no campo ele
    /// fica pendente (um redesenho atrasado não apaga o que se digita) e entra quando o campo perde o foco; logo depois
    /// do envio, entra mesmo com foco.
    fn sync_plugin_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let band = crate::plugin_ui::visible_band(&self.plugin_band, appearance::get().task_list);
        let wanted: Vec<(String, String, crate::plugin_ui::FieldSpec)> =
            band.as_deref().map(|tree| (crate::plugin_ui::BAND_SITE.to_owned(), tree)).into_iter()
                .chain(self.plugin_panes.iter().map(|p| (p["id"].as_str().unwrap_or("").to_owned(), &p["tree"])))
                .flat_map(|(site, tree)| crate::plugin_ui::fields(tree).into_iter()
                    .map(move |f| (crate::plugin_ui::field_id(&site, &f.control), site.clone(), f)))
                .collect();
        self.plugin_fields.retain(|id, _| wanted.iter().any(|(w, _, _)| w == id));
        for (id, site, spec) in wanted {
            if let Some(field) = self.plugin_fields.get_mut(&id) {
                // Este desenho só é novo para o campo uma vez por evento `plugin_ui`; os outros são redesenhos do app.
                let fresh = (field.seen != self.plugin_draws).then_some(spec.value.as_str());
                field.seen = self.plugin_draws;
                let (shown, focused) = {
                    let input = field.state.read(cx);
                    (input.value().to_string(), input.focus_handle(cx).is_focused(window))
                };
                // O texto de ajuda segue o mod; só é reposto quando mudou, porque o `set_placeholder` redesenha o campo.
                if field.placeholder != spec.placeholder {
                    field.placeholder = spec.placeholder.clone();
                    field.state.update(cx, |input, cx| input.set_placeholder(spec.placeholder, window, cx));
                }
                if let Some(value) = field.sync.draw(fresh, &shown, focused) {
                    field.state.update(cx, |input, cx| input.set_value(value, window, cx));
                }
                continue;
            }
            let state = cx.new(|cx| InputState::new(window, cx).placeholder(spec.placeholder.clone()).default_value(spec.value.clone()));
            let control = spec.control.clone();
            let changes = cx.subscribe_in(&state, window, move |this, input, event: &InputEvent, _, cx| {
                // A faixa de baixo é uma área guardada: sem redesenho, o valor pendente só entraria no próximo evento.
                if matches!(event, InputEvent::Blur) { this.redraw(panes::Area::Bottom, cx); return; }
                let Some(kind) = crate::plugin_ui::input_kind(event) else { return };
                let value = input.read(cx).value().to_string();
                this.input_plugin(&site, &control, kind, value);
            });
            let field = crate::plugin_ui::Field { state, sync: crate::plugin_ui::FieldSync::new(&spec.value), outbox: Default::default(),
                placeholder: spec.placeholder, seen: self.plugin_draws, _changes: changes };
            self.plugin_fields.insert(id, field);
        }
    }

    /// Digitação num `Input` de mod, só na sessão sem terminal e fora do só leitura. Todo `change` vai: o `set_value`
    /// que repõe o valor desenhado não emite `Change`, então o que chega aqui é a pessoa digitando. Sai pela fila do
    /// campo (`Outbox`): um pedido em voo por vez, para as teclas chegarem ao mod na ordem. Sem `notify`: nada do app
    /// muda, e cada tecla redesenharia a janela inteira; o campo se redesenha sozinho e o mod responde por evento.
    fn input_plugin(&mut self, site: &str, control: &crate::plugin_ui::Control, kind: &'static str, value: String) {
        let read_only = self.selected.as_ref().is_some_and(|s| s.read_only());
        if !crate::plugin_ui::accepts_typing(self.plugin_source, read_only) { return; }
        let Some(field) = self.plugin_fields.get_mut(&crate::plugin_ui::field_id(site, control)) else { return };
        if kind == "submit" { field.sync.submitted() } else { field.sync.typed(&value) }
        if let Some(request) = field.outbox.push(kind, value) { self.send_plugin_input(site, control, request); }
    }

    /// Manda à rota o pedido que a fila do campo liberou. Se a sessão deixou de aceitar digitação no meio, a fila acaba.
    fn send_plugin_input(&mut self, site: &str, control: &crate::plugin_ui::Control, (kind, value): crate::plugin_ui::InputRequest) {
        let read_only = self.selected.as_ref().is_some_and(|s| s.read_only());
        let Some(field) = self.plugin_fields.get_mut(&crate::plugin_ui::field_id(site, control)) else { return };
        let Some(body) = crate::plugin_ui::input_request(self.plugin_source, read_only, site, control, kind, &value) else {
            field.outbox = Default::default();
            return;
        };
        let (site, control, id) = (site.to_owned(), control.clone(), field.state.entity_id());
        self.spawn_plugin("input", body, move |result| Payload::PluginInput(site, control, id, result));
    }

    /// O rótulo de envio do `Input`: manda o que está no campo.
    fn submit_plugin_field(&mut self, site: &str, control: &crate::plugin_ui::Control, cx: &mut Context<Self>) {
        let Some(value) = self.plugin_fields.get(&crate::plugin_ui::field_id(site, control)).map(|f| f.state.read(cx).value().to_string()) else { return };
        self.input_plugin(site, control, "submit", value);
    }

    /// O que a faixa e os painéis dos mods precisam do app. A digitação só existe na sessão sem terminal e fora do só
    /// leitura; nas outras o campo aparece desabilitado.
    fn plugin_view(&self, cx: &mut Context<Self>) -> crate::plugin_ui::View<'_> {
        let entity = cx.entity().downgrade();
        let shown = entity.clone();
        let toggled = entity.clone();
        let toggle: crate::plugin_ui::Show = std::rc::Rc::new(move |site: &str, window: &mut Window, cx: &mut App| {
            let _ = toggled.update(cx, |this, cx| this.toggle_plugin(site, window, cx));
        });
        let show: crate::plugin_ui::Show = std::rc::Rc::new(move |site: &str, _: &mut Window, cx: &mut App| {
            let site = site.to_owned();
            let _ = shown.update(cx, |this, cx| this.show_plugin(site, cx));
        });
        let typing = crate::plugin_ui::accepts_typing(self.plugin_source, self.selected.as_ref().is_some_and(|s| s.read_only()));
        let submit = typing.then(|| -> crate::plugin_ui::Submit {
            std::rc::Rc::new(move |site: &str, control: &crate::plugin_ui::Control, _: &mut Window, cx: &mut App| {
                let (site, control) = (site.to_owned(), control.clone());
                let _ = entity.update(cx, |this, cx| this.submit_plugin_field(&site, &control, cx));
            })
        });
        let ids = crate::plugin_ui::pane_ids(&self.plugin_panes);
        let active = self.active_plugin_pane(&ids);
        let expanded = self.selected_key().and_then(|key| self.plugin_presentations.get(&key))
            .is_some_and(|view| view.reserves_panel(!ids.is_empty()));
        crate::plugin_ui::View { press: self.plugin_press(cx), panes: &self.plugin_panes, minimize: (!self.plugin_panes.is_empty()).then(|| self.plugin_minimize(cx)).flatten(), show, toggle, active, expanded, tabs_scroll: &self.plugin_tabs_scroll, columns: self.plugin_columns,
            body_scrolls: self.selected_key().as_ref().and_then(|key| self.plugin_body_scrolls.get(key)),
            hover: Some(self.plugin_hover(cx)), hovered: &self.plugin_hovered, fields: &self.plugin_fields, submit,
            replaced_strips: crate::plugin_ui::replaced_strips(&self.plugin_context_cards),
            still: !chrome::motion_allowed(cx), open_steps: &self.plugin_open_steps,
            toggle_steps: Some(self.plugin_toggle_steps(cx)) }
    }

    fn active_plugin_pane(&self, ids: &[String]) -> Option<String> {
        if let Some(ext) = self.plugin_external_tab.as_deref()
            && ids.iter().any(|id| id == ext)
        {
            return Some(ext.to_owned());
        }
        crate::plugin_ui::active_pane(ids, &self.plugin_shown, self.plugin_local_tab.as_deref())
    }

    /// Rola a fileira de abas até a ativa quando ela mudou. No primeiro quadro o handle ainda não tem geometria (ela só
    /// é gravada no prepaint): a aba fica pendente e o quadro seguinte tenta de novo, no máximo `TAB_SCROLL_WAITS` vezes.
    fn follow_plugin_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids = crate::plugin_ui::pane_ids(&self.plugin_panes);
        let active = self.active_plugin_pane(&ids);
        let laid_out = self.plugin_tabs_scroll.bounds().size.width > px(0.);
        match crate::plugin_ui::tab_scroll_target(self.plugin_tabs_seen.as_deref(), &ids, active.as_deref(), laid_out) {
            crate::plugin_ui::TabScroll::To(ix) => {
                self.plugin_tabs_scroll.scroll_to_item(ix);
                self.plugin_tabs_seen = active;
                self.plugin_tabs_waits = 0;
            }
            crate::plugin_ui::TabScroll::Wait if self.plugin_tabs_waits < TAB_SCROLL_WAITS => {
                self.plugin_tabs_waits += 1;
                cx.on_next_frame(window, |_, _, cx| cx.notify());
            }
            _ => self.plugin_tabs_waits = 0,
        }
    }

    /// Troca de aba: seguindo o `shown_id`, a aba nativa só muda quando o novo chega; sem ele (servidor antigo) ou em
    /// painéis externos do canal IPC, a troca é local em `plugin_external_tab`, sem sobrescrever o `shown_id` do servidor.
    fn show_plugin(&mut self, site: String, cx: &mut Context<Self>) {
        let is_external_pane = self.plugin_panes.iter()
            .any(|p| p["id"].as_str() == Some(site.as_str()) && p["external"].as_bool() == Some(true));
        if self.plugin_source == Some(crate::plugin_ui::UiSource::External) || is_external_pane {
            self.plugin_external_tab = Some(site.clone());
            self.plugin_local_tab = Some(site);
            self.keep_plugin_hovered();
            cx.notify();
            self.redraw(panes::Area::Bottom, cx);
            return;
        }
        let left_external = self.plugin_external_tab.take().is_some();
        let ids = crate::plugin_ui::pane_ids(&self.plugin_panes);
        if left_external || !crate::plugin_ui::follows_server(&ids, &self.plugin_shown) {
            self.plugin_local_tab = Some(site.clone());
            self.keep_plugin_hovered();
            cx.notify();
            self.redraw(panes::Area::Bottom, cx);
        }
        if self.selected.as_ref().is_some_and(|s| s.read_only()) { return; }
        self.spawn_plugin("show", json!({"site": site}), Payload::PluginShown);
    }

    // O que o mod copiou ou mandou abrir acontece aqui, na máquina de quem clicou, e não na do terminal.
    fn receive_plugin_press(&mut self, result: Result<Value, Failure>, window: &mut Window, cx: &mut Context<Self>) {
        match result {
            Ok(reply) => {
                if let Some(text) = reply.get("copied").and_then(Value::as_str) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
                    window.push_notification(Notification::info(tr_shared("plugin_copiado", &[])), cx);
                }
                if let Some(url) = crate::plugin_ui::safe_href(&reply["opened"]) { cx.open_url(&url); }
            }
            Err(error) => window.push_notification(Notification::warning(Self::press_failure(&error)), cx),
        }
    }

    /// Aviso (`$.ui.toast`) de um mod: o terminal o desenha por alguns segundos e ele não entra na conversa.
    fn show_plugin_toast(&mut self, data: &Value, window: &mut Window, cx: &mut Context<Self>) {
        let Some(toast) = crate::plugin_ui::toast(data) else { return };
        // A reconexão do SSE repõe os avisos ainda vivos: o id diz quais já passaram por aqui.
        if self.plugin_toasts_seen.contains(&toast.id) { return; }
        if self.plugin_toasts_seen.len() >= 200 { self.plugin_toasts_seen.pop_front(); }
        self.plugin_toasts_seen.push_back(toast.id.clone());
        let key = SharedString::from(toast.id);
        // No máximo 4 na tela: um mod insistente não cobre a conversa.
        while self.plugin_toasts_shown.len() >= 4 {
            if let Some(old) = self.plugin_toasts_shown.pop_front() { window.remove_notification1::<PluginToast>(old, cx); }
        }
        self.plugin_toasts_shown.push_back(key.clone());
        // Sem o autohide: ele é fixo em 5 s, e o prazo do aviso é o que o mod pediu.
        let note = Notification::info(toast.text).id1::<PluginToast>(key.clone()).autohide(false);
        window.push_notification(if toast.plugin.is_empty() { note } else { note.title(toast.plugin) }, cx);
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(toast.timeout).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.plugin_toasts_shown.retain(|k| *k != key);
                window.remove_notification1::<PluginToast>(key, cx);
            });
        }).detach();
    }

    /// Cartões, faixas e avisos entre a conversa e o compositor, e o compositor.
    fn render_bottom_area(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.new_chat_screen() { self.plugin_question_seen = None; }
        if self.new_chat_screen() && self.reopen.is_some() { return self.render_reopen(window, cx); }
        if self.new_chat_screen() && self.central_enabled() { return self.render_central(window, cx); }
        self.central_left();
        if self.new_chat_screen() { return self.render_new_chat(window, cx); }
        let content = self.render_bottom_content(window, cx);
        // A faixa fica com a coluna menos o cabeçalho, o piso da conversa, a faixa do cofre e o terminal inteiro; sem medida
        // ainda, sem teto.
        let term = self.docked_terminal_height(window).unwrap_or(0.);
        let column = self.panes.column_height.get();
        let fixed = self.panes.header_height.get() + terminal::CONVERSATION_MIN_HEIGHT + self.panes.vault_height.get() + term;
        let cap = if column > 0. { (column - fixed).max(BOTTOM_MIN_HEIGHT) }
            else { f32::from(window.viewport_size().height) };
        self.measured_bottom(content, cap)
    }

    /// A faixa de baixo da sessão aberta sem a medida da área: a prévia da aba desenha a dela com isto.
    pub(super) fn render_bottom_content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.sync_plugin_fields(window, cx);
        let selected_key = self.selected_key();
        let sending = selected_key.as_ref().is_some_and(|key| self.delivery.pending(key));
        let stopping = selected_key.as_ref().is_some_and(|key| self.stopping.contains(key));
        let headless = self.provider().1;
        let delivery_note = selected_key.as_ref().and_then(|key| {
            // "Enviando…" é da linha de trabalhando, sob a conversa.
            if self.delivery.pending(key) { return None; }
            self.delivery.footer_outcome(key).and_then(|outcome| delivery_outcome_note(outcome, headless))
        });
        let stop_note = selected_key.as_ref().and_then(|key| self.stop_feedback.get(key)).cloned();
        // O que saiu do campo e o backend ainda não respondeu (ou respondeu antes do primeiro SSE) fica à vista até virar mensagem da conversa.
        let outgoing: Vec<(SharedString, bool)> = selected_key.as_ref().map(|key| {
            let panel = self.chat.queue_panel();
            let panel_entries: Vec<(&str, &str)> = panel.entries.iter().map(|e| (e.id.as_str(), e.text.as_str())).collect();
            let bridged = self.delivery.awaiting_echoes(key, &panel_entries).into_iter()
                .map(|text| (text, false));
            let in_flight = self.delivery.outgoing(key).into_iter().map(|text| (text, true));
            // O envio que a cópia em viagem já mostra não ganha a bolha apagada: ela empurraria a conversa por um quadro.
            bridged.chain(in_flight)
                .filter(|(text, _)| !self.send_carries(text))
                .map(|(text, is_sending)| (SharedString::from(text.to_owned()), is_sending)).collect()
        }).unwrap_or_default();
        let prethread_open = self.prethread_key().is_some();
        // Passando do teto, o que não encolhe sai por cima: o compositor, embaixo, fica sempre à vista.
        let mut content = div().w_full().min_h_0().flex().flex_col().justify_end();
        let busy = selected_key.as_ref().is_some_and(|key| self.flight.busy(key));
        let action_note = selected_key.as_ref().and_then(|key| self.action_feedback.get(key)).cloned();
        send_flight::trace_note(&self.flight_places, action_note.as_ref().map(|(note, _)| note.as_str()));
        let readable = self.selected.as_ref().is_some_and(|s| s.readable());
        if readable { self.follow_plugin_tab(window, cx); }
        let orq = self.selected.as_ref().filter(|s| s.orq()).map(|s| s.name.clone());
        // A sessão da outra pessoa não recebe resposta nem plano daqui: o servidor dela recusa.
        let read_only = self.selected.as_ref().is_some_and(|s| s.read_only());
        // O compositor (e com ele o painel "Na fila") só aparece fora da orquestração e com a conversa legível.
        let panel_stalled = orq.is_none() && readable
            && queue::stalled_notice(&self.chat.queue_panel(), self.chat.state.problema.as_deref(), read_only);
        // Com o pane da sessão à vista, o menu se responde nele: o cartão encolheria o terminal, o menu
        // redesenhado sumiria do classificador e o cartão iria e voltaria sem parar.
        let server = self.open_server();
        let pane_shown = self.selected.as_ref()
            .is_some_and(|s| self.terminal.as_ref().is_some_and(|panel| panel.shows_pane_of(&server, &s.name)));
        // Pergunta encaixada no painel: aqui fica só o aviso, e o mod não volta antes de ela terminar.
        let docked = readable && !read_only && self.question_docked(window);
        let card = if readable && !read_only && !docked {
            let plan_pending = !pane_shown && interaction::plan_review(&self.chat.events, &self.chat.state, self.provider().0).is_some();
            if plan_pending {
                self.render_options(busy, window, cx).or_else(|| self.render_ask(window, cx))
            } else {
                self.render_ask(window, cx).or_else(|| if pane_shown { None } else { self.render_options(busy, window, cx) })
            }
        } else { None };
        // A faixa da troca não cede ao cartão nem ao plano: o Cancelar segue à vista com a pergunta aberta, e a falha
        // aparece acima das ações do plano.
        let waiting_first = self.selected.as_ref().is_some_and(SessionInfo::waiting_for_first_input);
        let handoff_band = if (readable || waiting_first || !self.row_ids.is_empty()) && !read_only { self.render_handoff_band(cx) } else { None };
        let plan_bar = if readable && !read_only && card.is_none() && !docked {
            self.render_plan_bar(busy, cx).or_else(|| self.render_headless_plan(cx)).or_else(|| self.render_plan_preview(cx))
                .or_else(|| self.render_rename_suggestion(cx))
        } else { None };
        let steer = readable && self.steer_offered();
        let queued = self.queued_count();
        // Sem cartão, o pedido depende do terminal (overlay, login ou seletor sem opções legíveis).
        // Pergunta do transcript já respondida espera só o `tool_result`: não é pedido sem resposta.
        let answered = interaction::ask_from_events(&self.chat.events, self.provider().0)
            .and_then(|ask| ask.tool_use_id).is_some_and(|id| self.tool_answered(&id));
        // Menu de uma pergunta nativa aberta ou recém-respondida: o card é quem responde, sem aviso de terminal.
        let ask_pane = self.chat.ask_pane();
        let pending = card.is_none() && !docked && !pane_shown && !answered && !ask_pane && !prethread_open && (self.chat.state.state == "awaiting_input" || self.chat.state.login);
        // As opções em letras não têm cartão: a contagem delas vem acima do compositor.
        let lettered = self.selected.as_ref().filter(|s| card.is_none() && !docked && !read_only && s.replied_with_options()).map(|s| s.name.clone());
        let countdown = lettered.and_then(|name| {
            let ask = format!("letters:{}", self.chat.events.last().map_or("", |event| event.id.as_str()));
            self.night_countdown(&server, &name, &ask, panes::Area::Bottom, window, cx)
        });
        let interaction = card.or_else(|| pending.then(|| in_column(div().py_2().text_sm().text_color(theme::warning())
            .child(tr("pending_question"))
            .when_some(self.chat.state.question.clone(), |el, question| el.child(div().text_color(theme::text()).child(questions::linked_text(&question, "pending-question")))))
            .into_any_element()));
        // Sem a caixa logo abaixo (só leitura, orquestração), a faixa não tem onde encaixar.
        let meets_composer = orq.is_none() && !read_only;
        // Faixas e avisos entre a conversa e o compositor ficam na mesma coluna das mensagens. Sem espaço, encolhem e
        // rolam por dentro (a faixa do mod cede primeiro): o erro com o "tentar de novo" continua alcançável.
        // A nota de ação entra e sai pela altura, que é fixa (uma linha; o texto inteiro fica na dica): a raiz conta a
        // mudança de cada quadro, e a conversa não leva o empurrão de uma vez só.
        if let Some(note) = &action_note { self.note_last = Some(note.clone()); }
        let note_height = self.note_slide.height(action_note.is_some(), send_flight::NOTE_HEIGHT, !cx.reduce_motion());
        if note_height.is_some() { motion::request_frame(window, cx); }
        let action_note = action_note.or_else(|| self.note_last.clone().filter(|_| note_height.is_some()));
        // Na conversa aberta quem a desenha é a bandeja acima da caixa.
        let (action_note, dock_note) = if self.lean_composer() {
            (None, action_note.map(|(text, warning)| footer_bar::NoteLine { text, warning, height: note_height }))
        } else { (action_note, None) };
        let (plugin_space, collapsed) = self.render_plugin_space(interaction, readable, docked, window, cx);
        let dock = self.render_footer_dock(readable, plugin_space_height(window), collapsed, meets_composer, dock_note, window, cx);
        let action_note = action_note.map(|(note, warning)| {
            let full = note.clone();
            let line = in_column(div().id("action-note").h(px(send_flight::NOTE_HEIGHT)).flex().items_center().text_xs()
                .text_color(if warning { theme::warning() } else { theme::muted() })
                .child(div().min_w_0().truncate().child(note))
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(full.clone()).build(window, cx)));
            footer_bar::sliding_note(line, note_height)
        });
        let unread_note = self.selected.as_ref().and_then(SessionInfo::unread_note);
        let notes = div().id("bottom-notes").w_full().min_h_0().flex_shrink(1.).flex().flex_col().overflow_y_scroll()
            .children(outgoing.into_iter().map(|(text, is_sending)| in_column(div().w_full().flex().flex_col().items_end().gap_1().py_1()
                .child(user_bubble(conversation_text(div().whitespace_normal().line_clamp(6).text_ellipsis(), true).child(text)).opacity(0.6))
                .when(is_sending, |el| el.child(div().text_xs().text_color(theme::muted()).child(tr("sending")))))))
            .when_some(unread_note, |el, note| el.child(in_column(div().text_sm().text_color(theme::warning()).child(note))))
            .when_some(countdown, |el, countdown| el.child(in_column(div().py_2().child(countdown))))
            .when_some(handoff_band, |el, band| el.child(in_column(band)))
            .when_some(plan_bar, |el, bar| el.child(in_column(bar)))
            .when_some(action_note, |el, note| el.child(note))
            .when_some(problem_banner(&self.chat.state, panel_stalled).or_else(|| list_only_problem(self.selected.as_ref())), |el, problem| el.child(in_column(div().text_sm().text_color(theme::warning()).child(problem))))
            .when_some(self.error.clone(), |el, error| el.child(in_column(div().py_2().text_sm().text_color(theme::warning()).child(error)
                .child(Button::new("retry").small().ghost().label(tr("retry")).on_click(cx.listener(|this, _, window, cx| {
                    this.reselect(window, cx);
                }))))))
            .when_some(delivery_note, |el, (note, warning)| el.child(in_column(div().py_1().text_xs().text_color(if warning { theme::warning() } else { theme::muted() }).child(note))))
            .when_some(stop_note, |el, (note, warning)| el.child(in_column(div().py_1().text_xs().text_color(if warning { theme::warning() } else { theme::muted() }).child(note))))
            .when_some(self.render_codex_commands_chip(cx), |el, chip| el.child(in_column(chip)))
            .children(plugin_space);
        // A fila fica acima da faixa, que não se solta da caixa de mensagem.
        let queue = if meets_composer { self.render_queue_area(readable, busy, if steer { queued } else { 0 }, window, cx) } else { None };
        // A prévia da aba e a conversa ao lado também passam por aqui: o lugar é só o da conversa principal.
        let main = !self.in_tab_preview;
        if main && dock.is_empty() { self.flight_places.dock.set(None); }
        // Sem espaço ela encolhe até uma linha com o respiro de cima; o resto sai do cartão. A nota sozinha entra pela altura dela.
        let floor = if self.bar_tucked || self.footer_bar_shown() { BAND_MIN_HEIGHT + 8. } else { 0. };
        let dock = (!dock.is_empty()).then(|| div().id("bottom-dock").relative().w_full().min_h(px(floor)).flex_shrink(1.).flex().flex_col().overflow_y_scroll()
            .children(dock).when(main, |el| el.child(send_flight::record(&self.flight_places, |p| &p.dock))));
        content = content.child(notes).children(queue).children(dock)
            .map(|el| match orq {
                Some(orq) => el.child(in_column(self.render_orq_footer(&orq, cx))),
                None if read_only => el.child(in_column(div().py_2().text_sm().text_color(theme::muted()).whitespace_normal().child(tr("par_so_leitura")))),
                None => el.when(self.selected.is_some() || self.api.is_some(),
                    |el| el.child(self.render_composer(readable, busy, sending, stopping, window, cx))),
            });
        content.into_any_element()
    }

    /// Uma área só: pergunta e mod nunca são empilhados, e a troca mantém a altura do painel aberto. Diz também
    /// se não há painel aberto, e a faixa pode dividir a linha com o grupo.
    fn render_plugin_space(&mut self, question: Option<AnyElement>, readable: bool, docked: bool, window: &mut Window, cx: &mut Context<Self>) -> (Vec<AnyElement>, bool) {
        use crate::plugin_ui::presentation::{Display, Presentation};
        let ids = if readable { crate::plugin_ui::pane_ids(&self.plugin_panes) } else { Vec::new() };
        let active = self.active_plugin_pane(&ids);
        let key = self.selected_key();
        // O cartão só substitui a linha minimizada com ele à vista: painel direito aberto na aba Contexto.
        let card_shown = self.side_shown(window) && !self.side_menu_shown() && !self.subagent_tab_open()
            && self.side_tab() == crate::appearance::SideTab::Context;
        let mut default = Presentation::default();
        let presentation = key.map(|key| self.plugin_presentations.entry(key).or_default()).unwrap_or(&mut default);
        let display = match presentation.display(active.is_some(), question.is_some()) {
            Display::Panel if docked => Display::Minimized,
            // O cartão da aba Contexto já abre esses painéis na tela grande: a linha minimizada só o repetiria.
            Display::Minimized if card_shown && crate::plugin_ui::cards_cover_panes(&self.plugin_context_cards, &ids) => Display::None,
            display => display,
        };
        let reserve = presentation.reserves_panel(active.is_some());
        let next_question = question.as_ref().map(|_| (self.selected_key(), question_focus_snapshot(self.chat.ask.as_ref(), &self.chat.state)));
        let changed = self.plugin_question_seen != next_question;
        self.plugin_question_seen = next_question;
        if changed {
            if question.is_some() {
                // A tela grande do cartão cobriria a pergunta: ela fecha, e a pessoa a reabre pelo cartão depois.
                if self.plugin_expanded.is_some() {
                    cx.defer_in(window, |this, _, cx| if this.plugin_expanded.take().is_some() { this.notify_areas(panes::AreaSet::NONE, cx); });
                }
                self.plugin_question_focus.focus(window, cx);
            }
            // Indo ao painel, o campo da pergunta é o mesmo e segue com o foco: mandá-lo ao compositor tiraria o cursor.
            else if !docked && self.plugin_question_focus.contains_focused(window, cx) {
                if self.selected.as_ref().is_some_and(|session| session.takes_messages()) {
                    self.composer.update(cx, |input, cx| input.focus(window, cx));
                } else { self.root_focus.focus(window, cx); }
            }
        }
        // A tela grande desenha o painel ativo na raiz: o hover dele continua valendo.
        if display != Display::Panel && !self.plugin_expanded_shown() { self.keep_plugin_hovered_without(active.as_deref()); }
        let height = plugin_space_height(window);
        let space = match display {
            Display::Question => question.map(|question| {
                let height = self.question_space_height(readable, window);
                div().id("plugin-interaction-space").track_focus(&self.plugin_question_focus)
                    // Cede junto com a faixa do mod quando falta espaço: o cartão rola aqui dentro, ao lado do compositor.
                    // Coluna flex: sem ela o cartão não encolhe e a área o corta, com as ações fora da vista.
                    .relative().w_full().flex().flex_col().max_h(px(height)).when(reserve, |el| el.h(px(height))).flex_shrink(1.).min_h_0().overflow_y_scroll()
                    .child(question).into_any_element()
            }),
            Display::Panel => {
                let view = self.plugin_view(cx);
                crate::plugin_ui::panes(&self.plugin_panes, active.as_deref(), &view, height)
                    .map(|pane| in_column(pane).id("plugin-interaction-space").into_any_element())
            }
            // Conversa nova: a linha do mod minimizado diz qual é ("Mod pmedico › PM-20108"), com abrir e configurar à direita.
            Display::Minimized if appearance::conversation_beta() => {
                let pane = active.as_deref().and_then(|id| self.plugin_panes.iter().find(|p| p["id"].as_str() == Some(id)));
                let id = pane.and_then(|p| p["id"].as_str()).unwrap_or_default();
                let title = pane.and_then(|p| p["title"].as_str()).filter(|t| !t.is_empty()).unwrap_or(id).to_owned();
                let plugin = pane.and_then(|p| p["plugin"].as_str()).filter(|p| !p.is_empty())
                    .or_else(|| id.split_once(':').map(|(plugin, _)| plugin)).map(str::to_owned);
                let name = plugin.map_or_else(|| tr("beta_mod"), |plugin| format!("{} {plugin}", tr("beta_mod")));
                Some(in_column(div().id("plugin-minimized").h(px(30.)).my(px(6.)).pl(px(20.)).pr(px(4.)).flex().items_center().gap(px(8.))
                    .text_size(px(13.)).text_color(theme::muted())
                    .child(chrome::small_icon(IconName::Puzzle, 14., theme::muted())).child(name)
                    .when(!title.is_empty(), |el| el.child(chrome::small_icon(IconName::ChevronRight, 12., theme::faint()))
                        .child(div().min_w_0().truncate().font_family(theme::MONO).text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(title)))
                    .child(div().flex_1())
                    // Com a pergunta no painel o mod só volta quando ela termina: restaurar agora não teria efeito na tela.
                    .when(!docked, |el| el.child(chrome::icon_button("plugin-restore", IconName::ChevronDown, tr("plugin_restore"), cx)
                        .on_click(cx.listener(|this, _, window, cx| this.open_plugin(None, window, cx)))))
                    .child(chrome::icon_button("plugin-settings", IconName::Settings, tr("beta_mod_settings"), cx)
                        .on_click(cx.listener(|this, _, window, cx| this.open_settings(settings::Page::Plugins, window, cx)))))
                    .into_any_element())
            }
            Display::Minimized => Some(in_column(div().id("plugin-minimized").flex().items_center().gap_2().py_2()
                .child(div().flex_1().text_xs().text_color(theme::muted()).child(tr("plugin_minimized")))
                .when(!docked, |el| el.child(Button::new("plugin-restore").small().outline().label(tr("plugin_restore"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_plugin(None, window, cx);
                    }))))).into_any_element()),
            Display::None => None,
        };
        let collapsed = !docked && !self.plugin_expanded_shown() && matches!(display, Display::None | Display::Minimized);
        let back = docked.then(|| self.render_question_docked(cx));
        (space.into_iter().chain(back).collect(), collapsed)
    }

    /// O painel direito abrindo ou fechando na mesma conversa: a largura dele e quanto está à vista (0 a 1), pedindo
    /// quadros até acabar. Trocar de conversa, a chegada da primeira mensagem e o movimento reduzido não deslizam.
    fn side_slide_frame(&mut self, window: &mut Window, cx: &App) -> Option<(f32, f32)> {
        let now = (self.selected_key(), self.side_width(window));
        if let Some((key, width)) = self.side_seen.replace(now.clone())
            && key == now.0 && width.is_some() != now.1.is_some() && !cx.reduce_motion() && !self.landing_active() {
            self.side_slide = now.1.or(width).map(|w| (Instant::now(), now.1.is_some(), w));
        }
        let (start, opening, width) = self.side_slide?;
        if start.elapsed() >= motion::RESIZE.total() { self.side_slide = None; return None; }
        motion::request_frame(window, cx);
        let t = motion::RESIZE.ease(motion::RESIZE.raw(start));
        Some((width, if opening { t } else { 1. - t }))
    }

    /// Saindo, o painel ainda desenha o que mostrava enquanto desliza para fora.
    pub(super) fn side_closing(&self) -> bool { self.side_slide.is_some_and(|(_, opening, _)| !opening) }
}

impl Hangar {
    /// Bloqueante, mas o arquivo é pequeno e lido uma vez na abertura. Ilegível vale como nada visto, fica no log, e esta
    /// execução não grava por cima: a falha pode ser passageira (antivírus segurando o arquivo).
    fn load_tour() -> crate::tour::Tour {
        let (seen, read_failed) = match crate::tour::state::load() {
            Ok(seen) => (seen, false),
            Err(reason) => {
                crate::log_line(&format!("tour: o que já foi visto não foi lido, nada será gravado até reabrir: {reason}"));
                (Default::default(), true)
            }
        };
        // `server_read` espera a primeira resposta do servidor (`receive_tour_progress`); sem conexão o tour já não abre.
        let mut tour = crate::tour::Tour::new(seen);
        tour.read_failed = read_failed;
        tour
    }

    /// A cada conexão: lê o visto do servidor, junta com o local e devolve a união a ele.
    fn sync_tour_progress(&mut self) {
        // O convidado não alcança a rota (só o dono): vale o local.
        let Some(api) = self.api.clone().filter(|_| !self.active_invite()) else { self.tour.server_read = true; return };
        // A leitura da conexão anterior não vale por esta: o tour espera a resposta deste servidor.
        self.tour.server_read = false;
        let (local, tx, connection) =(self.tour.seen.clone(), self.tx.clone(), self.connection);
        self.runtime.spawn(async move {
            let result = api.sync_tour_progress(local).await;
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::TourProgress(result) }).await;
        });
    }

    /// Servidor sem a rota, fora do ar ou ilegível: vale o local, a falha só vai ao diário.
    fn receive_tour_progress(&mut self, connection: u64, result: Result<Option<crate::tour::state::Seen>, Failure>, cx: &mut Context<Self>) {
        if connection == self.connection { self.tour.server_read = true; }
        match result {
            Ok(Some(server)) => {
                let changed = self.tour.absorb(server.clone());
                // O que mudou aqui durante a leitura não estava na união que subiu: vai agora. Sem isso, a união já subiu
                // e basta o arquivo local.
                if self.tour.seen != server { self.save_tour(); }
                else if changed { self.save_tour_local(); }
            }
            Ok(None) => crate::log_line("tour: servidor sem /api/tour-progress, vale o local"),
            Err(error) => crate::log_line(&format!("tour: o visto do servidor não foi lido: {} {}", error.status.unwrap_or(0), error.detail)),
        }
        cx.notify();
    }

    /// Grava só `tour.json` e devolve o que gravou; nada com a leitura falha.
    fn save_tour_local(&mut self) -> Option<crate::tour::state::Seen> {
        let (seen, generation) = self.tour.to_save()?;
        let saved = seen.clone();
        self.runtime.spawn_blocking(move || if let Err(error) = crate::tour::state::save(&saved, generation) {
            crate::log_line(&format!("tour: o que já foi visto não gravou: {error}"));
        });
        Some(seen)
    }

    /// O painel suspenso vai fechar: a dica de dentro dele que já foi lida conta como vista.
    pub(super) fn popup_tip_closed(&mut self) {
        if self.tour.popup_closed(tour_clock()) { self.save_tour(); }
    }

    fn save_tour(&mut self) {
        let Some(seen) = self.save_tour_local() else { return };
        // Na hora, não só na próxima conexão: outro computador do mesmo servidor aberto antes repetiria o tour.
        if let Some(api) = self.api.clone().filter(|_| !self.active_invite() && self.tour.server_read) {
            self.runtime.spawn(async move {
                // Servidor antigo (404) ou fora do ar: a próxima conexão junta de novo.
                if let Err(error) = api.save_tour_progress(&seen).await {
                    crate::log_line(&format!("tour: o visto não subiu ao servidor: {} {}", error.status.unwrap_or(0), error.detail));
                }
            });
        }
    }

    /// A ação real de um passo aconteceu (chamado de onde ela acontece).
    pub(super) fn tour_event(&mut self, event: crate::tour::TourEvent, cx: &mut Context<Self>) {
        // Ação comum (mandar mensagem, abrir menu) sem tour na tela não redesenha a janela.
        let before = self.tour.visible_state();
        let changed = self.tour.tour_event(event);
        if changed { self.save_tour(); }
        if changed || self.tour.visible_state() != before { cx.notify(); }
    }

    /// A entidade do app para quem não a tem no contexto (o `Updater`, ao terminar uma atualização).
    pub(crate) fn weak(cx: &App) -> Option<WeakEntity<Hangar>> { cx.try_global::<links::Owner>().map(|owner| owner.0.clone()) }

    /// "Mostrar no app" do modal de novidades: fecha o diálogo e aponta a peça com o balão do tour.
    /// Quando falta pré-condição (ex.: conversa legível para `TREE_ACTIONS`), avisa e mantém o modal aberto.
    pub(crate) fn show_news(&mut self, note: crate::tour::Note, window: &mut Window, cx: &mut Context<Self>) {
        if note.anchor == crate::tour::anchors::ACCOUNT_ORDER && self.selected.is_none() {
            window.push_notification(Notification::info(tr("tours_need_open")), cx);
            return;
        }
        if note.anchor == crate::tour::anchors::TREE_ACTIONS
            && (self.open_read_only() || !self.selected.as_ref().is_some_and(|s| s.readable()))
        {
            window.push_notification(Notification::info(tr("tours_need_open")), cx);
            return;
        }
        // Fecha o modal antes de navegar: `open_central` e focos recusam rodar com diálogo ativo.
        window.close_dialog(cx);
        if [crate::tour::anchors::MEMORY_SEMANTIC, crate::tour::anchors::MEMORY_SYNC, crate::tour::anchors::MEMORY_TEAM,
            crate::tour::anchors::MEMORY_FIRST_PROMPT, crate::tour::anchors::MEMORY_EACH_MESSAGE, crate::tour::anchors::MEMORY_HABITS,
            crate::tour::anchors::PRIVATE_MEMORY].contains(&note.anchor.as_str()) {
            self.open_settings(settings::Page::Memory, window, cx);
            // A página rola até a peça quando ela aparece e então mostra o balão.
            self.settings_ui.memory_news = Some(note);
            return;
        }
        if note.anchor == crate::tour::anchors::SETTINGS_GROUPS { self.show_settings_groups(window, cx); }
        // O cartão dos motores só existe com a máquina dona na API dele: a página mostra a novidade quando ele aparece.
        if note.anchor == crate::tour::anchors::ASSISTANT_ENGINES {
            self.open_settings(settings::Page::Assistant, window, cx);
            self.settings_ui.engines_news = Some(note);
            return;
        }
        // O botão Aparência mora na página do Assistente; desligado ou num servidor sem a aparência, abre onde ele se liga.
        if note.anchor == crate::tour::anchors::ASSISTANT_LOOK {
            if !self.assistant_supports_look() {
                self.open_settings(settings::Page::Assistant, window, cx);
                return;
            }
            self.open_assistant(window, cx);
        }
        if note.anchor == crate::tour::anchors::OWN_ASSISTANT { self.open_settings(settings::Page::Assistant, window, cx); }
        if note.anchor == crate::tour::anchors::PROJECT_FOLDERS { self.open_settings(settings::Page::ProjectFolders, window, cx); }
        if note.anchor == crate::tour::anchors::SCHEDULED_TASKS { self.open_settings(settings::Page::Scheduled, window, cx); }
        if note.anchor == crate::tour::anchors::RESOURCE_CATALOG { self.open_settings(settings::Page::ResourceCatalog, window, cx); }
        if note.anchor == crate::tour::anchors::LIMIT_SWITCH { self.open_settings(settings::Page::LimitSwitch, window, cx); }
        if note.anchor == crate::tour::anchors::THEMES_GALLERY { self.open_settings(settings::Page::Appearance, window, cx); }
        if note.anchor == crate::tour::anchors::TUTORIAL_GALLERY { self.show_tutorial_gallery(window, cx); }
        if note.anchor == crate::tour::anchors::STATUS_TABS { self.open_settings(settings::Page::Status, window, cx); }
        if note.anchor == crate::tour::anchors::COMPANY { self.open_settings(settings::Page::Company, window, cx); }
        if note.anchor == crate::tour::anchors::WEBHOOKS { self.open_settings(settings::Page::Webhooks, window, cx); }
        if note.anchor == crate::tour::anchors::OUTSIDE_APPS { self.open_settings(settings::Page::OutsideApps, window, cx); }
        if note.anchor == crate::tour::anchors::API_KEYS { self.open_settings(settings::Page::ApiKeys, window, cx); }
        if note.anchor == crate::tour::anchors::TRANSCRIPTION_MODELS { self.open_settings(settings::Page::Voice, window, cx); }
        if note.anchor == crate::tour::anchors::VOICE_PROVIDERS && !self.show_voice_providers(window, cx) { return; }
        if note.anchor == crate::tour::anchors::WHATSAPP_NUMBERS { self.open_settings(settings::Page::WhatsApp, window, cx); }
        if note.anchor == crate::tour::anchors::BENCH { self.open_settings(settings::Page::Bench, window, cx); }
        if note.anchor == crate::tour::anchors::BENCH_DUEL { self.show_bench_duel(window, cx); }
        if note.anchor == crate::tour::anchors::BENCH_REQUEST { self.show_bench_request(window, cx); }
        if note.anchor == crate::tour::anchors::INTEGRATIONS_FOUND { self.open_settings(settings::Page::Integrations, window, cx); }
        if note.anchor == crate::tour::anchors::SLACK_APP || note.anchor == crate::tour::anchors::GOOGLE_APP {
            self.open_settings(settings::Page::Integrations, window, cx);
        }
        // Desligado (é como ele vem) ou sem nada tocando, não há cartão para apontar: abre onde o player se liga.
        if note.anchor == crate::tour::anchors::MUSIC && self.music_shown().is_none() {
            self.open_settings(settings::Page::Appearance, window, cx);
            self.jump_to("settings_music_player");
            cx.notify();
            return;
        }
        if note.anchor == crate::tour::anchors::COSTS_WEEK || note.anchor == crate::tour::anchors::COSTS_WEEK_RENEWAL { self.open_costs(window, cx); }
        if note.anchor == crate::tour::anchors::COSTS_LIMIT_COMPARE { self.open_costs(window, cx); }
        // O cartão abre de todo jeito; com uma conta só de cada agente não há ordem para apontar.
        if note.anchor == crate::tour::anchors::ACCOUNT_ORDER {
            if !self.accounts.card || self.accounts.card_top { self.toggle_usage_card(cx); }
            if !self.session_accounts().loading && !self.can_order_accounts() { return; }
        }
        // "Nova pasta" mora no diálogo da Nova sessão.
        if note.anchor == crate::tour::anchors::NEW_FOLDER && self.new_session.is_none() { self.open_new_session(None, window, cx); }
        // O botão "Central" só aparece na barra do topo quando a Central (Beta) está ligada e fora de convite.
        // Com ela desligada, abrir Configurações › Beta evita travar o tour numa âncora invisível.
        if note.anchor == crate::tour::anchors::TOPBAR_CENTRAL && !self.central_enabled() {
            self.open_settings(settings::Page::Beta, window, cx);
            return;
        }
        // A caixa da Central só existe na tela da Central: desligada, o mesmo caminho do botão; ligada, abre a Central.
        if note.anchor == crate::tour::anchors::CENTRAL_COMPOSER {
            if !self.central_enabled() {
                self.open_settings(settings::Page::Beta, window, cx);
                return;
            }
            self.open_central(window, cx);
        }
        // As Telas moram no Contexto da sessão aberta: o painel abre nele.
        if note.anchor == crate::tour::anchors::VISUAL_SCREENS && self.selected.is_some() {
            if !self.side.open { self.toggle_side(cx); }
            self.choose_side_tab(crate::appearance::SideTab::Context, window, cx);
        }
        // As ações da pasta moram na aba Arquivos da sessão aberta.
        if note.anchor == crate::tour::anchors::TREE_ACTIONS {
            if !self.side.open { self.toggle_side(cx); }
            self.choose_side_tab(crate::appearance::SideTab::Files, window, cx);
            if !(self.side.open && self.side_tab() == crate::appearance::SideTab::Files) { return; }
        }
        // O destaque mora na barra do navegador (local no Linux, remoto em qualquer sistema). Sem sessão selecionada
        // ou quando a aba não abre com o botão disponível, não registra a novidade invisível (evita travar o tour).
        if note.anchor == crate::tour::anchors::BROWSER_POPOUT {
            let Some(key) = self.side_key() else { return };
            if !(cfg!(target_os = "linux") || self.session_is_remote()) { return; }
            self.open_browser(window, cx);
            let shown = self.side.open
                && self.side_tab() == crate::appearance::SideTab::Browser
                && (self.side.remote_browsers.contains_key(&key)
                    || (cfg!(target_os = "linux") && self.side.browsers.contains_key(&key)));
            if !shown { return; }
        }
        self.tour.show_news(note);
        cx.notify();
    }

    /// "Ver o tour de novo": zera só o tour, as dicas ficam. Os passos saem da tela de agora.
    pub(super) fn restart_tour(&mut self, cx: &mut Context<Self>) {
        self.tour.restart();
        self.tour_planner.replan();
        self.tour_dirty = true;
        self.plan_tour(cx);
        cx.notify();
    }

    /// O que decide os passos: lista, contas, transcrição e a sessão aberta.
    fn tour_snapshot(&self, cx: &App) -> crate::tour::steps::Snapshot {
        let kinds = self.account_kinds();
        crate::tour::steps::Snapshot {
            sessions: self.session_count(),
            accounts: kinds.map(|(claude, _)| claude), codex: kinds.is_some_and(|(_, codex)| codex),
            transcription: self.transcription_known(cx),
            open: self.selected.as_ref().filter(|s| s.readable()).map(|s| crate::tour::steps::Agent::of(&s.provider)),
        }
    }

    /// Sessões na lista, de todas as máquinas.
    fn session_count(&self) -> usize { self.sessions.len() + self.remote.values().map(|list| list.sessions.len()).sum::<usize>() }

    /// `HANGAR_NATIVE_PREVIEW=tour` (build de debug): a visão geral desde o começo, sem servidor e sem gravar nada;
    /// `=tour-new`, a de quem já viu a versão anterior (só o passo novo).
    #[cfg(debug_assertions)]
    fn tour_preview(&mut self, name: &str, cx: &mut Context<Self>) {
        use crate::tour::{state::{Outcome, Seen}, steps};
        let seen = if name == "tour-new" { Seen { tour: Some(Outcome::Skipped), ..Default::default() } } else { Seen::default() };
        self.tour = crate::tour::Tour::new(seen);
        // Como a leitura falha do `tour.json`: nada é gravado, nem no arquivo nem no servidor.
        (self.tour.server_read, self.tour.read_failed) = (true, true);
        self.tour.set_steps(steps::plan(steps::TourId::Overview, &self.tour_snapshot(cx)));
        cx.notify();
    }

    /// A visão geral entra quando a primeira lista é lida (o passo das abas depende de haver sessão), e de novo no "Ver o
    /// tour de novo". Só quando algo do retrato mudou (`tour_dirty`).
    fn plan_tour(&mut self, cx: &App) {
        if !std::mem::take(&mut self.tour_dirty) || !self.tour_planner.due() { return; }
        let steps = self.tour_planner.plan(&self.tour_snapshot(cx));
        self.tour.set_steps(steps);
    }

    /// Um tour do menu de tours. A visão geral é o "Ver o tour de novo"; os de área mostram o que cabe na tela de agora.
    pub(super) fn start_tour(&mut self, which: crate::tour::steps::TourId, cx: &mut Context<Self>) {
        if which == crate::tour::steps::TourId::Overview { self.restart_tour(cx); return; }
        let steps = crate::tour::steps::plan(which, &self.tour_snapshot(cx));
        self.tour.start(which, steps);
        cx.notify();
    }
    /// Dica própria (`steps::TIPS`) na fila, chamada de onde a condição dela passa a valer. Diz se entrou.
    pub(super) fn offer_tip(&mut self, id: &str) -> bool {
        crate::tour::steps::tip(id).is_some_and(|tip| self.offer_step_tip(tip))
    }

    fn offer_step_tip(&mut self, tip: crate::tour::Step) -> bool {
        if !self.tour.may_offer(tip.id) { return false; }
        self.tour.offer_tip(crate::tour::Note { id: tip.id.to_owned(), anchor: tip.anchor.to_owned(), title: tr(tip.title_key),
            body: tr(tip.body_key) });
        true
    }

    /// As dicas conferidas no desenho da raiz: as que valem quando a peça aparece (a âncora só existe com a condição) e a da
    /// prévia da aba, que depende de uma opção desligada.
    fn offer_root_tips(&mut self) {
        for tip in crate::tour::steps::TIPS.iter().filter(|tip| tip.on_sight).map(|tip| tip.step) {
            // Com o envio Direto escolhido não há o que ensinar no painel.
            if tip.id == "queue-direct" && (self.queue_mode() == appearance::DeliveryMode::Direct
                || !queue::steers_by_message(self.provider().0)) { continue; }
            // Antes da âncora: lida, ela pediria outro quadro a cada movimento, mesmo de dica já vista.
            if self.tour.may_offer(tip.id) && popup::anchor_bounds(tip.anchor).is_some() { self.offer_step_tip(tip); }
        }
        let a = appearance::get();
        if a.navigation.tabs() && !a.tab_preview && self.session_count() >= 2 { self.offer_tip("tab-preview"); }
    }

    /// O "Mostrar dicas" das Configurações.
    pub(super) fn set_tips_shown(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.tour.set_tips(on) { self.save_tour(); }
        cx.notify();
    }

    /// A faixa rolável das linhas de sessão, na navegação de agora: linha rolada para fora ainda tem posição.
    fn rows_viewport(&self) -> Bounds<Pixels> {
        let a = appearance::get();
        let fit_content = a.panels == appearance::Panels::Floating && a.sidebar_height == appearance::SidebarHeight::Content;
        if a.navigation.tabs() { self.tabs_scroll.bounds() }
        else if self.rail() { self.rows_scroll.bounds() }
        else { self.sidebar.list_state(fit_content).viewport_bounds() }
    }

    /// A peça que depende da tela: a linha de sessão.
    fn tour_anchor(&self, anchor: &str, celebrating: bool) -> Option<String> {
        use crate::tour::anchors;
        // O contador de filhas mora numa aba: rolada para fora da faixa, ainda tem posição.
        if anchor == anchors::TAB_KIDS {
            let view = self.tabs_scroll.bounds();
            return popup::anchor_bounds(anchor).filter(|b| view.contains(&b.center())).map(|_| anchor.to_owned());
        }
        // O cartão do mapa mora na rolagem da Central.
        if anchor == anchors::CENTRAL_MEMORY_MAP {
            let view = self.central.scroll.bounds();
            return popup::anchor_bounds(anchor).filter(|b| view.contains(&b.center())).map(|_| anchor.to_owned());
        }
        if anchor != anchors::SESSION_ROW { return Some(anchor.to_owned()); }
        // À vista = desenhada e com o meio dentro da faixa rolável da lista.
        let view = self.rows_viewport();
        // Sem virar leitor: rolar a lista não redesenha a janela por linha; a escolhida é lida no `render_tour`.
        let shown = |row: &str| popup::anchor_peek(row).filter(|b| view.contains(&b.center()));
        // Fica na mesma linha enquanto ela seguir à vista; senão a aberta; senão a de cima. Na comemoração, a última
        // vale mesmo sumida: ela continua onde o balão estava.
        let last = self.tour.last_target.as_ref().map(|(row, _)| row).filter(|row| row.starts_with(anchors::SESSION_ROW));
        if let Some(row) = last && shown(row).is_some() { return Some(row.clone()); }
        if let Some(target) = self.selected_target() {
            let row = anchors::session_row(&target.server, &target.name);
            if shown(&row).is_some() { return Some(row); }
        }
        let active = self.active_key();
        let local = self.sessions.iter().map(|s| anchors::session_row(&active, &s.name));
        let remote = self.remote.iter().flat_map(|(server, list)| list.sessions.iter().map(move |s| anchors::session_row(server, &s.name)));
        local.chain(remote).filter_map(|row| shown(&row).map(|b| (row, b)))
            .min_by(|(_, a), (_, b)| (a.top(), a.left()).partial_cmp(&(b.top(), b.left())).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(row, _)| row)
            .or_else(|| last.filter(|_| celebrating).cloned())
    }

    fn tour_choice(&mut self, id: &str, choice: crate::tour::Choice, window: &mut Window, cx: &mut Context<Self>) {
        // O botão não toma o foco; sem foco nenhum, o atalho do próximo passo (Ctrl+K) não chegaria.
        if window.focused(cx).is_none() { self.root_focus.focus(window, cx); }
        if self.tour.choose(id, choice) {
            if choice == crate::tour::Choice::TipOk { self.tour.rest_tips(tour_clock()); }
            self.save_tour();
        }
        cx.notify();
    }

    /// O balão da vez, preso à peça. Lido aqui, no desenho da raiz, a cada quadro: a âncora lida pede outro quadro quando
    /// a peça se move. Peça fora da tela: o balão espera, salvo a comemoração, que fica onde o balão estava.
    fn render_tour(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.tour.shown = None;
        // A Nova sessão é um diálogo: com ela na frente, só as dicas das peças dela, desenhadas por cima do diálogo.
        let in_create = self.new_session.is_some() && window.has_active_dialog(cx);
        let gate = crate::tour::Gate {
            dialogs_open: self.connection_dialog || self.setup.is_some() || !in_create && window.has_active_dialog(cx) || self.search.open,
            // O painel do compositor fica abaixo do balão: com ele aberto, o balão o cobriria e roubaria o clique; só a dica de
            // uma peça de dentro dele aparece.
            popup: if in_create { Some(crate::tour::anchors::CREATE_DIALOG) } else { self.popup_tip_anchors() },
            window_visible: !self.window_tray.hidden,
            server_read: self.tour.server_read && self.api.is_some(),
            now: tour_clock(),
        };
        self.plan_tour(cx);
        self.offer_root_tips();
        // Dica cuja peça não está na tela vai para o fim da fila: uma volta por quadro, no máximo.
        let mut tries = self.tour.queued_tips();
        let (mut surface, target) = loop {
            let mut surface = self.tour.next_surface(&gate)?;
            let celebrating = surface.celebrating.is_some();
            let placed = self.tour_anchor(&surface.anchor, celebrating).and_then(|anchor| {
                let bounds = popup::anchor_bounds(&anchor).or_else(|| celebrating.then(|| self.tour.last_target.as_ref()
                    .filter(|(id, _)| *id == anchor).map(|(_, bounds)| *bounds)).flatten())?;
                Some((anchor, bounds))
            });
            match placed {
                Some((anchor, bounds)) => {
                    if surface.kind == crate::tour::Kind::Tour { self.tour.stalled(None, gate.now); }
                    surface.anchor = anchor;
                    break (surface, bounds);
                }
                None if surface.kind == crate::tour::Kind::News && crate::tour::anchors::dismiss_missing_news(
                    &surface.anchor, self.settings == Some(settings::Page::Status) && self.api.is_some()
                        && !self.active_invite() && self.device.status.has_tabs(),
                    self.integrations_page.as_ref().is_some_and(|(_, page)| page.read(cx).catalog_lacks(GMAIL_APP_PRESET)),
                ) => {
                    self.tour.choose(&surface.id, crate::tour::Choice::Close);
                    return None;
                }
                // A peça do passo sumiu (outra sessão aberta, linha rolada para fora): depois de `STALL` o passo é pulado.
                None if surface.kind == crate::tour::Kind::Tour && !celebrating => {
                    let fresh = !self.tour.is_missing(&surface.id);
                    if !self.tour.stalled(Some(&surface.id), gate.now) {
                        // Ninguém redesenha a janela parada: um quadro no fim da espera confere de novo.
                        if fresh { cx.spawn(async |this, cx| {
                            cx.background_executor().timer(crate::tour::STALL).await;
                            let _ = this.update(cx, |_, cx| cx.notify());
                        }).detach(); }
                        return None;
                    }
                    if self.tour.choose(&surface.id, crate::tour::Choice::Skip) { self.save_tour(); }
                }
                // Com o painel aberto só a dica de dentro dele concorre: adiar não traria outra.
                None if surface.kind == crate::tour::Kind::Tip && tries > 1 && gate.popup.is_none() => {
                    self.tour.defer_tip(&surface.id);
                    tries -= 1;
                }
                None => return None,
            }
        };
        let keys = |text: &str| self.keyboard.tour_keys(text, cx);
        (surface.title, surface.body) = (keys(&surface.title), keys(&surface.body));
        self.tour.last_target = Some((surface.anchor.clone(), target));
        self.tour.showing(&surface, tour_clock());
        self.tour.shown = surface.celebrating.is_none().then(|| (surface.id.clone(), surface.kind));
        let id = surface.id.clone();
        let choose = cx.listener(move |this, choice: &crate::tour::Choice, window, cx| this.tour_choice(&id, *choice, window, cx));
        let on_choice: crate::tour::balloon::OnChoice = std::rc::Rc::new(move |choice, window, cx| choose(&choice, window, cx));
        let balloon = crate::tour::balloon::render(&surface, target, on_choice, window, cx);
        Some(if in_create { deferred(balloon).with_priority(gpui_kit::base::POPUP_PRIORITY + 1).into_any_element() } else { balloon })
    }
}

impl Render for Hangar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Vive até o fim do desenho: as âncoras da raiz deste quadro valem a partir dele (`popup::RootFrame`).
        let _anchors = popup::root_frame();
        // O cabeçalho e a lista precisam decidir juntos onde fica o histórico neste quadro.
        let viewport = window.viewport_size();
        COLUMN_FRAME.set(f32::from(viewport.width));
        SMALL_WINDOW.set(is_small_window(f32::from(viewport.width), f32::from(viewport.height)));
        self.display_scale = window.scale_factor();
        self.leave_tab_preview_event();
        self.sync_a11y_retain(window, cx);
        // Selos e visuais dos grupos refazem a chave uma vez neste quadro (`group_key`).
        self.group_key_stale();
        self.refresh_open_subagents();
        // O assistente ocupa a janela: nada da conversa por baixo recebe tecla nem clique.
        if let Some(setup) = self.setup.clone() {
            // Sem a camada de fundo, Imagem e Desktop deixavam a raiz transparente e o texto ficava sobre o papel de parede cru.
            return div().id("hangar-root").relative().size_full().overflow_hidden().bg(theme::window_fill()).text_color(theme::text()).text_base()
                .font_family(theme::ui_font()).children(self.render_backdrop(window)).child(setup).into_any_element();
        }
        if self.welcome_shown() {
            return div().id("hangar-root").track_focus(&self.root_focus).relative().size_full().overflow_hidden().bg(theme::window_fill()).text_color(theme::text())
                .text_base().font_family(theme::ui_font()).children(self.render_backdrop(window)).child(self.render_welcome(window, cx)).into_any_element();
        }
        // A cortina em tela cheia cobre a janela inteira; Esc ou recolher a devolvem ao diálogo. O cartão de conexão
        // vence: pedido de login por baixo dela não teria onde aparecer.
        // Antes da cortina da revisão: convite e pedido de acesso avisam mesmo com ela aberta.
        self.announce_company_invites(window, cx);
        self.announce_pair_access(window, cx);
        if !self.connection_dialog && let Some(curtain) = self.work_review.full_curtain() {
            return div().id("hangar-root").relative().size_full().bg(theme::window_fill()).text_color(theme::text()).text_base()
                .font_family(theme::ui_font()).children(self.render_backdrop(window)).child(curtain).children(self.render_own_strip(window, cx)).into_any_element();
        }
        self.sync_plan_review(window, cx);
        self.ensure_company_inbox_poll(cx);
        self.rail_frame(window);
        let floating = theme::is_floating();
        let chat_background = appearance::get().background_scope == appearance::BackgroundScope::Chat;
        let desktop_window = appearance::get().background == appearance::Background::Desktop
            && appearance::get().wallpaper == appearance::Wallpaper::Window;
        // Página de Configurações ocupa a janela; a caixa ao vivo deixa a janela da conversa por baixo.
        let page = self.settings.filter(|_| !self.settings_ui.live);
        let costs_page = self.costs.view.is_some();
        // Worktrees, Revisões, Mission Control e o mapa da memória: páginas por cima da conversa, sem a lista ao lado.
        self.assistant_yield(cx);
        self.own_assistant_yield(cx);
        let tool_page = self.worktrees.view.is_some() || self.reviews.view.is_some() || self.mission.open || self.assistant.open || self.night_page_open() || self.memory_map.open || self.own_assistant.open;
        let navigation = appearance::get().navigation;
        let (tabs, bottom_tabs) = (navigation.tabs(), navigation == appearance::Navigation::BottomTabs);
        let cutout = chat_background && page.is_none() && !costs_page && !tool_page && (desktop_window || floating);
        let chat_bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
        // Colados com barra lateral, ela sobe até o topo e a barra do app começa na borda dela. Na folha única as duas têm a
        // mesma cor e nenhuma linha entre si; com divisórias, o fundo do chat é da coluna que junta a barra do app e ele.
        let sheet = theme::sheet_layout();
        let beside_sidebar = !floating && !tabs && page.is_none() && !costs_page && !tool_page;
        let chat_fill = |el: Div, this: &Self, window: &Window| el
            .when(chat_background, |el| el.bg(theme::window_fill()))
            .when(cutout, |el| {
                let bounds = chat_bounds.clone();
                el.child(canvas(move |area, _, _| bounds.set(area), |_, _, _, _| {}).absolute().inset_0())
            })
            .when(chat_background, |el| el.children(this.render_backdrop(window)));

        let landing::Frame { drop, shown, rise } = self.landing_frame(window, cx);
        // A faixa de baixo tem a altura medida no quadro anterior; o painel "Na fila" deslizando muda de altura por uma
        // conta conhecida, que entra já neste quadro: a faixa e a conversa mudam juntas, e a conversa segura o fim.
        self.unstall();
        self.open_arriving_rows(cx);
        let queue_step = self.queue_slide_step() + self.note_slide.step(send_flight::NOTE_HEIGHT);
        self.follow_bottom_grew(queue_step);
        let slide = self.side_slide_frame(window, cx);
        // Terminal e faixa do cofre mudam o teto da faixa de baixo sem mudar a coluna: só ela, guardada, refaz.
        let term = self.docked_terminal_height(window).unwrap_or(0.);
        if (self.panes.docked_term.replace(term) - term).abs() > 0.5 { self.redraw(panes::Area::Bottom, cx); }
        let vault = self.render_vault_session(cx);
        let integration = self.render_integration_session(cx);
        let pair_band = self.render_pair_access_band(cx);
        let session_requests = (vault.is_some() || integration.is_some() || pair_band.is_some()).then(|| {
            let column = self.panes.column_height.get();
            let reserved = self.panes.header_height.get() + self.panes.bottom_height.get() + queue_step + term;
            let band = div()
                .id("session-requests-band")
                .flex_shrink_1()
                .min_h_0()
                .w_full()
                .when(column > 0., |el| el.max_h(px((column - reserved).max(120.))))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .children(pair_band)
                .children(vault)
                .children(integration);
            div().relative().flex_shrink_1().min_h_0().w_full().flex().flex_col().child(band).child(self.cap_measure(&self.panes.vault_height))
        });
        if session_requests.is_none() && self.panes.vault_height.replace(0.) > 0. { self.redraw(panes::Area::Bottom, cx); }
        let page_open = self.page_open();
        let vault_float = self.render_vault_float(cx);
        let integration_float = (!page_open)
            .then(|| self.render_integration_float_from(52., if vault_float.is_some() { 392. } else { 0. }, window, cx))
            .flatten();
        // Quando outra página cobre a conversa, mantém um ponto flutuante na raiz para aprovações pendentes.
        let root_integration_float = (!self.connection_dialog && page_open)
            .then(|| self.render_integration_float_from(topbar::height() + 12., 0., window, cx))
            .flatten();
        let header = self.session_header(window, cx);
        // Soltos sobre imagem, área de trabalho, Textura ou Luz, a conversa segue sem folha: ela taparia o fundo.
        let sheet_filled = theme::sheet_filled();
        let content = div().relative().flex_1().min_w_0().h_full().flex().flex_col()
            .when(sheet || !beside_sidebar, |el| chat_fill(el, self, window))
            .when(sheet_filled, |el| el.bg(theme::page_sheet()).shadow(theme::page_shadow()))
            .when(floating && sheet_filled, |el| el.rounded(px(theme::page_radius())))
            .child(self.column_measure(cx))
            .when_some(header, |el, header| el.child(header.opacity(shown).top(px(rise))))
            // Cada área é uma view própria, guardada entre quadros quando pode (`panes.rs`).
            // Sem sessão, a faixa de baixo ocupa a área toda: o compositor fica no meio da tela.
            .when(!self.new_chat_screen(), |el| el.child(self.pane_element(panes::Area::Conversation,
                terminal::conversation_pane_style(self.terminal_docked()).opacity(shown).top(px(rise)))))
            // Entre a conversa e a faixa de baixo: o que a faixa abre por cima (comandos, sugestões) cobre a marca. Sem a
            // conversa na tela, os lugares dela são do último desenho, de outra sessão.
            .when(page.is_none() && !self.new_chat_screen(), |el| el.child(self.working_mark_float(panes::Area::Conversation, WORKING_FADE, cx.reduce_motion())))
            .children(session_requests)
            .child(self.pane_element(panes::Area::Bottom, if self.new_chat_screen() { StyleRefinement::default().w_full().flex_1().min_h_0() }
                else { StyleRefinement::default().w_full().flex_shrink_0().h(px(self.panes.bottom_height.get() + queue_step)).top(px(-drop)) }))
            // O que anima na faixa de baixo (avatares; na Central, os logos e a borda), pintado fora da cópia guardada dela.
            .when(page.is_none(), |el| el.child(self.working_mark_float(panes::Area::Bottom, WORKING_FADE, cx.reduce_motion())))
            .children(self.render_terminal(window, cx))
            .children(self.render_file_view(window, cx))
            .children(self.render_plugin_expanded(window, cx))
            .children(vault_float)
            .children(integration_float)
            // Depois das áreas: lê onde elas desenharam o campo, a linha da fila e a bolha.
            .children(self.render_send_flight(window, cx));
        // Visor de arquivos ou cartão de contexto expandido: sem a lista de sessões e sem o painel direito.
        let files_expanded = self.main_expanded();
        // A aba do assistente próprio fica entre as duas barras: a de abas continua no lugar.
        let list_hidden = page.is_some() || costs_page || tool_page && !(self.own_assistant.open && tabs) || files_expanded;
        // Lista fora da tela (página, abas, trilho): as posições guardadas envelhecem, e na volta ela
        // deslizaria do lugar antigo. Esquecidas, ela volta parada.
        if list_hidden || tabs || (self.rail() && self.rail_progress().is_none()) {
            self.sidebar.flip.borrow_mut().clear();
            self.sidebar.row_motion.borrow_mut().clear();
        }
        self.frame_orb(!list_hidden, slide.is_none() && !page_open && !files_expanded && self.side_width(window).is_some(), window, cx);
        let nav = if list_hidden { None }
            else if tabs { Some(self.pane_element(panes::Area::Nav, StyleRefinement::default().w_full().h(px(session_tabs::bar_height())).flex_shrink_0()
                .bg(if chat_background { theme::background().alpha(1.) } else { transparent_black() }))) }
            else { Some(self.pane_element(panes::Area::Nav, StyleRefinement::default().w(px(self.nav_width())).h_full().flex_shrink_0()
                .bg(if chat_background { theme::background().alpha(1.) } else { transparent_black() }))) };
        self.sync_side_cost(window);
        self.sync_browser(window, cx);
        // A marca da aba Atividade anima fora das duas views guardadas (painel e aba), depois delas na árvore.
        let beside = beside_sidebar.then(|| self.side_width(window).filter(|_| !files_expanded)
            .or(slide.map(|(width, _)| width)).or_else(|| self.opening_side_width(window)).unwrap_or(0.));
        // A barra é guardada entre quadros; `beside` muda sem aviso (painel deslizando), e aí ela sai deste desenho e
        // redesenha a cópia para o próximo. No Windows sempre sai do desenho: a área de arrastar e os botões da janela
        // não sobrevivem à cópia guardada.
        let beside_moved = self.panes.top_beside.replace(beside) != beside;
        if beside_moved { self.redraw(panes::Area::Top, cx); }
        let topbar = self.pane_element_live(panes::Area::Top, StyleRefinement::default().w_full().h(px(topbar::height())).flex_shrink_0(),
            beside_moved || cfg!(target_os = "windows"));
        let (topbar, topbar_beside) = if beside_sidebar { (None, Some(div().when(!sheet, |el| chat_fill(el, self, window)).relative().flex_1().min_w_0().h_full().flex().flex_col().child(topbar))) }
            else { (Some(topbar), None) };
        let side = self.side_width(window).or(slide.map(|(width, _)| width)).map(|width| div().h_full().flex_shrink_0().relative().opacity(shown).top(px(rise))
            .when(chat_background, |el| el.bg(theme::background().alpha(1.)))
            .child(self.pane_element(panes::Area::Side, StyleRefinement::default().w(px(width)).h_full().flex_shrink_0()))
            // Só com a aba à vista: fora dela a view não redesenha e não limpa os próprios lugares.
            .when(self.activity_tab(), |el| el.child(self.activity_mark_float(cx)))
            .child(self.subagent_mark_float(cx)).into_any_element())
            // Entrando ou saindo, o painel desliza da borda com a largura final: a conversa muda de largura uma vez só.
            .map(|side| match slide {
                Some((width, shown)) => div().w(px(width)).h_full().flex_shrink_0().overflow_hidden()
                    .child(div().relative().left(px(width * (1. - shown))).h_full().child(side)).into_any_element(),
                None => side,
            })
            .or_else(|| self.opening_side_width(window).map(|width| div().h_full().flex_shrink_0().relative().opacity(shown).top(px(rise))
                .when(chat_background, |el| el.bg(theme::background().alpha(1.))).child(self.render_opening_side(width)).into_any_element()));
        let side = side.filter(|_| !files_expanded);
        let content = if !sheet { content } else if floating {
            let all = chrome::SheetSides { top: true, right: true, bottom: true, left: true };
            // Só o que tem fundo próprio e encosta no canto precisa da tampa.
            let covered = self.terminal.is_some() || self.files_visible() || files_expanded;
            content.when(sheet_filled, |el| el.child(chrome::sheet_edge(all, covered.then(|| theme::background().alpha(1.)))))
        } else {
            let sides = chrome::SheetSides { top: true, right: side.is_some(), bottom: bottom_tabs, left: nav.is_some() && !tabs };
            let frame = if navigation == appearance::Navigation::Conversations { theme::conversation_sidebar().0 } else { theme::chrome() };
            content.child(chrome::sheet_edge(sides, Some(frame)))
        };
        let dialog_top = window.viewport_size().height / 10.;
        let dialog_width = (window.viewport_size().width - px(32.)).min(px(480.));
        let entry = self.render_entry(cx);
        let entry_shown = entry.is_some();
        // Primeiro acesso: a conta do Connect no alto, e o cartão de sempre (endereço e token, o Hangar deste computador)
        // recolhido em "Outras formas de entrar".
        let by_address = self.welcome_door == Some(setup::Door::Address);
        let sign_in = (self.connection_dialog && self.sign_in_shown() && !by_address).then(|| self.render_first_sign_in(window, cx));
        let sign_in_others = sign_in.as_ref().filter(|_| self.sign_in_has_others()).map(|_| self.render_sign_in_others(cx));
        let classic = sign_in.is_none() || self.sign_in_others_open();
        // Só montado com a conexão aberta: a raiz redesenha a cada batida das animações.
        let dialog = self.connection_dialog.then(|| div().id("connection-card").w(dialog_width).max_h(window.viewport_size().height - dialog_top - px(16.))
            .p(px(20.)).bg(theme::popup_fill(theme::raised())).border_1().border_color(theme::glass_border()).rounded(px(16.))
            .shadow_xl().overflow_y_scroll().occlude().flex().flex_col().gap_4()
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && this.api.is_some() {
                    this.connection_dialog = false;
                    this.restore_cleanup_connection(window, cx);
                    this.connection_origin.take().and_then(|origin| origin.upgrade()).unwrap_or_else(|| this.root_focus.clone()).focus(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .children(self.render_welcome_back(cx))
            .children(sign_in)
            .children(sign_in_others)
            .when(classic, |el| el.map(|el| match entry {
                Some(card) => el.child(card),
                None => el.child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(tr("connection")))
                    .child(div().text_sm().text_color(theme::muted()).child(tr("connection_hint")))
                    .child(div().text_sm().child(tr("server"))).child(Input::new(&self.address).aria_label(tr("server")))
                    .child(div().text_sm().child(tr("token"))).child(Input::new(&self.token).aria_label(tr("token"))),
            }))
            .when(classic && self.electron_offer, |el| el.child(div().flex().flex_col().gap_2().pt_3().border_t_1().border_color(theme::glass_border())
                .child(div().text_sm().text_color(theme::muted()).child(tr("electron_import_offer_hint")))
                .child(Button::new("electron-import").outline().label(tr("electron_import_offer"))
                    .on_click(cx.listener(|this, _, window, cx| this.import_electron(false, window, cx))))))
            .when_some(self.error.clone().filter(|_| classic), |el, error| el.child(div().text_sm().text_color(theme::warning()).child(error)))
            .when(classic && !entry_shown, |el| el.child(div().flex().justify_end().gap_2()
                .when(self.api.is_some(), |el| el.child(Button::new("cancel").label(tr("cancel")).on_click(cx.listener(|this, _, window, cx| {
                    this.connection_dialog = false;
                    this.restore_cleanup_connection(window, cx);
                    this.connection_origin.take().and_then(|origin| origin.upgrade()).unwrap_or_else(|| this.root_focus.clone()).focus(window, cx);
                    cx.notify();
                }))))
                .child(Button::new("connect").primary().label(tr("connect")).on_click(cx.listener(|this, _, window, cx| {
                    this.connect(window, cx);
                    if !this.connection_dialog {
                        if let Some((_, _, typed)) = &mut this.unsaved_connection { *typed = true; }
                        window.close_all_dialogs(cx);
                        this.root_focus.focus(window, cx);
                    }
                }))))));
        self.finish_landing(window);

        let ticker = motion::ticker(window, cx);
        let dialog_in = self.connection_dialog.then(|| motion::enter("connection-dialog-in", motion::DIALOG_IN, window, cx)).unwrap_or(1.);
        let live = self.settings_live().then(|| self.render_live(window, cx));
        let row_editor = self.settings_ui.row_editor.map(|view| self.render_row_editor(view, window, cx));
        let preview_popup = self.tab_preview_owns_popup(cx);
        let ext_float_marks = self.render_ext_float_marks(cx);
        let ext_float = self.render_ext_float(window, cx);
        div().id("hangar-root").track_focus(&self.root_focus).relative().size_full().flex()
            .capture_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.presence_used();
                for browser in this.side.browsers.values() { browser.read(cx).release_focus() }
                this.note_session_seen(cx);
            }))
            .capture_key_down(cx.listener(|this, _: &KeyDownEvent, _, cx| { this.presence_used(); this.note_session_seen(cx); }))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.plugin_expanded_key(event, window, cx) { cx.stop_propagation(); }
            }))
            // Sessão ou cartão da Central soltos fora da lista: nada acontece, só termina o arrasto.
            .on_drop(cx.listener(|this, _: &grouping::SessionDrag, _, cx| this.end_session_drag(cx)))
            .on_drop(cx.listener(|this, _: &central::CentralCardDrag, _, cx| this.end_central_drag(cx)))
            .bg(if !chat_background { theme::window_fill() }
                else if cutout { transparent_black().into() }
                else { theme::background().alpha(1.).into() })
            .text_color(theme::text()).text_base()
            // O recorte medido deixa o desktop aparecer só no chat, inclusive entre as caixas soltas.
            .when(cutout, |el| el.child(canvas(|_, _, _| {}, move |bounds, _, window, _| {
                let chat = chat_bounds.get();
                for (start, end) in [
                    (bounds.origin, point(bounds.right(), chat.top())),
                    (point(bounds.left(), chat.bottom()), bounds.bottom_right()),
                    (point(bounds.left(), chat.top()), point(chat.left(), chat.bottom())),
                    (point(chat.right(), chat.top()), point(bounds.right(), chat.bottom())),
                ] {
                    window.paint_quad(fill(Bounds::from_corners(start, end), theme::background().alpha(1.)));
                }
            }).absolute().inset_0()))
            .when(!chat_background, |el| el.children(self.render_backdrop(window)))
            .font_family(theme::ui_font())
            .on_modifiers_changed(cx.listener(|this, event: &ModifiersChangedEvent, window, cx| {
                this.keyboard_modifiers_changed(event, window, cx);
                this.session_number_modifiers(event.modifiers, window, cx);
            }))
            .capture_key_up(cx.listener(|this, event: &KeyUpEvent, window, cx| {
                if event.keystroke.key == "enter" { this.enter_down = false; }
                this.session_number_modifiers(window.modifiers(), window, cx);
            }))
            .on_action(cx.listener(|this, action: &keyboard::RunShortcut, window, cx| this.run_keyboard_shortcut(action, window, cx)))
            .on_action(cx.listener(|this, _: &FocusComposer, window, cx| {
                let page_open = this.page_open();
                if !this.connection_dialog && !page_open && (this.selected.as_ref().is_some_and(SessionInfo::takes_messages)
                    || this.selected.is_none() && this.api.is_some()) {
                    // A tela grande cobre o campo: sem fechá-la, o texto iria para um campo escondido.
                    if this.plugin_expanded.take().is_some() { cx.notify(); }
                    this.composer.update(cx, |input, cx| input.focus(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                if !this.connection_dialog { this.open_settings(settings::Page::Appearance, window, cx); }
            }))
            .on_action(cx.listener(|this, _: &OpenCosts, window, cx| this.toggle_costs(window, cx)))
            .on_action(cx.listener(|this, _: &OpenMission, window, cx| this.toggle_mission(window, cx)))
            .on_action(cx.listener(|this, _: &OpenWorktrees, window, cx| this.toggle_worktrees(window, cx)))
            .on_action(cx.listener(|this, _: &OpenReviews, window, cx| this.toggle_reviews(window, cx)))
            .on_action(cx.listener(|this, _: &OpenSearch, window, cx| this.toggle_search(window, cx)))
            .on_action(cx.listener(|this, _: &FocusSettingsSearch, window, cx| this.focus_search(window, cx)))
            .on_action(cx.listener(|this, _: &FindProjectFile, window, cx| this.find_project_files(false, window, cx)))
            .on_action(cx.listener(|this, _: &FindProjectText, window, cx| this.find_project_files(true, window, cx)))
            .on_action(cx.listener(|this, _: &NextSession, window, cx| this.step_session(1, window, cx)))
            .on_action(cx.listener(|this, _: &PreviousSession, window, cx| this.step_session(-1, window, cx)))
            .on_action(cx.listener(|this, _: &MoveSessionUp, window, cx| this.move_session(-1, window, cx)))
            .on_action(cx.listener(|this, _: &MoveSessionDown, window, cx| this.move_session(1, window, cx)))
            .on_action(cx.listener(|this, _: &NewChat, window, cx| this.go_home(window, cx)))
            .on_action(cx.listener(|this, _: &NewChatNoProject, window, cx| this.new_chat_no_project(window, cx)))
            .on_action(cx.listener(|this, _: &OpenNewSession, window, cx| {
                if !this.create_blocked(window, cx) { this.open_new_session(None, window, cx); }
            }))
            .on_action(cx.listener(|this, _: &CloseSession, window, cx| this.close_selected(window, cx)))
            .on_action(cx.listener(|this, _: &RenameSession, window, cx| this.rename_selected(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| if !this.connection_dialog { this.toggle_rail(cx) }))
            .on_action(cx.listener(|this, _: &CycleToolLook, _, cx| {
                use appearance::ToolLook::*;
                let mut next = appearance::get();
                next.tool_look = match next.tool_look { Classic => Chips, Chips => Tree, Tree => Terminal, Terminal => ClaudeDesktop, ClaudeDesktop => Steps, Steps => Classic };
                this.apply_appearance(next, true, cx);
            }))
            .on_action(cx.listener(|this, _: &CycleNavigation, _, cx| {
                use appearance::Navigation::*;
                let mut next = appearance::get();
                next.navigation = match next.navigation { Sidebar => Tabs, Tabs => BottomTabs, BottomTabs => Conversations, Conversations => Sidebar };
                this.apply_appearance(next, true, cx);
                this.recents_sessions_changed(false, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleDictation, window, cx| match this.assistant_dictation_field().or_else(|| this.bench_ask_field()) {
                Some(field) => this.toggle_field_dictation(field, window, cx),
                None => this.toggle_dictation(window, cx),
            }))
            .on_action(cx.listener(|this, _: &CopyLastReply, _, cx| {
                let page_open = this.settings.is_some() && !this.settings_live();
                if let Some(text) = this.last_reply().filter(|_| !page_open) { cx.write_to_clipboard(ClipboardItem::new_string(text)); }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| if this.costs_page_key(event, window) { cx.stop_propagation() }))
            // Fora de campo de texto a tecla chega aqui; dentro dele o atalho do campo a troca pela ação, pega na captura.
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let m = &event.keystroke.modifiers;
                // "/" fora de campo de texto leva ao campo de mensagem, sem digitar a barra, como o web.
                if event.keystroke.key_char.as_deref() == Some("/") && !m.control && !m.alt && !m.platform && !window.text_input_focused()
                    && !this.connection_dialog && !window.has_active_dialog(cx) {
                    window.dispatch_action(Box::new(FocusComposer), cx);
                    cx.stop_propagation();
                    return;
                }
                if m.control || m.alt || m.platform || m.shift || !this.chat_keys_apply(window, cx) { return; }
                if this.chat_page_key(&event.keystroke.key, window, cx) { cx.stop_propagation(); }
            }))
            .capture_action(cx.listener(|this, _: &gpui_kit::base::input::MovePageUp, window, cx| {
                this.enter_typed_preview(window, cx);
                if this.chat_keys_apply(window, cx) && this.chat_page_key("pageup", window, cx) { cx.stop_propagation(); }
            }))
            .capture_action(cx.listener(|this, _: &gpui_kit::base::input::MovePageDown, window, cx| {
                this.enter_typed_preview(window, cx);
                if this.chat_keys_apply(window, cx) && this.chat_page_key("pagedown", window, cx) { cx.stop_propagation(); }
            }))
            // Shift+Tab no campo de mensagem troca o modo de quem tem um; nos outros campos segue recuando.
            .capture_action(cx.listener(|this, _: &gpui_kit::base::input::OutdentInline, window, cx| {
                if this.connection_dialog || !this.composer.read(cx).focus_handle(cx).is_focused(window) { return; }
                match this.provider().0 {
                    "claude" | "antigravity" | "kimi" | "opencode" => this.cycle_permission(cx),
                    "codex" => this.toggle_codex_mode(cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &CyclePermission, window, cx| {
                if !this.connection_dialog && !window.has_active_dialog(cx) { this.cycle_permission(cx); }
            }))
            // ← e → passam os passos do tour só com o foco fora de campo de texto: no campo elas movem o cursor.
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let choice = match event.keystroke.key.as_str() {
                    "right" => crate::tour::Choice::Skip,
                    "left" => crate::tour::Choice::Back,
                    _ => return,
                };
                if event.keystroke.modifiers.modified() || window.focused(cx).is_some_and(|focus| focus != this.root_focus) { return; }
                let Some((id, crate::tour::Kind::Tour)) = this.tour.shown.clone() else { return };
                this.tour_choice(&id, choice, window, cx);
                cx.stop_propagation();
            }))
            // Esc fora do campo fecha o painel aberto sobre o compositor (o clique no botão tira o foco do campo).
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                // Com a confirmação aberta, o Esc é dela: fecha só o diálogo.
                if event.keystroke.key != "escape" || this.connection_dialog || this.search_focused(window, cx) || window.has_active_dialog(cx) { return; }
                if this.search.open { this.close_search(window, cx); cx.stop_propagation(); return; }
                if this.night_popover_escape(window, cx) { cx.stop_propagation(); return; }
                if this.shortcuts_escape(window, cx) { cx.stop_propagation(); return; }
                if this.costs_escape(window, cx) { cx.stop_propagation(); return; }
                if this.worktrees.view.is_some() { this.close_worktrees(window, cx); cx.stop_propagation(); return; }
                if this.reviews.view.is_some() { this.close_reviews(window, cx); cx.stop_propagation(); return; }
                if this.night_page_open() { this.night_back(window, cx); cx.stop_propagation(); return; }
                if this.memory_map_escape(window, cx) { cx.stop_propagation(); return; }
                if this.own_assistant.open { this.close_own_assistant(window, cx); cx.stop_propagation(); return; }
                if this.mission.open { this.close_mission(window, cx); cx.stop_propagation(); return; }
                if this.assistant.open {
                    // O Peek de menção e o menu da frase de um cartão fecham antes da página.
                    if this.mention_peek.take().is_some() { cx.notify(); }
                    else if !this.close_suggestion_menu(window, cx) && !this.board_escape(window, cx) { this.close_assistant(window, cx); }
                    cx.stop_propagation();
                    return;
                }
                // O painel preso a um botão é a camada de cima: fecha antes de arquivos e terminal, e o foco volta ao campo.
                // Com a página de configurações aberta nenhum painel está na tela; a flag das pastas fica para quando ela fechar.
                if (this.settings.is_none() || this.settings_live()) && this.close_popups() {
                    this.composer.update(cx, |input, cx| input.focus(window, cx));
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.side_menu_escape(cx) { cx.stop_propagation(); return; }
                if this.plugin_expanded_escape(window, cx) { cx.stop_propagation(); return; }
                if this.bench_escape(cx) { cx.stop_propagation(); return; }
                if this.files_escape(window, cx) { cx.stop_propagation(); return; }
                if this.terminal.is_some() && (this.settings.is_none() || this.settings_live()) {
                    this.close_terminal(true, window, cx);
                    cx.stop_propagation();
                    return;
                }
                if this.settings.is_some() {
                    this.close_settings(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if this.escape_dictation(cx) { cx.stop_propagation(); cx.notify(); return; }
                // Foco na resposta digitada, na raiz (clique numa opção ou no vazio devolve o foco a ela) ou em lugar nenhum:
                // o Esc cancela a pergunta como no campo. Outros campos (renomear, endereço) têm o Esc deles.
                let in_ask = window.focused(cx).is_none_or(|focus| focus == this.root_focus
                    || this.ask_form.inputs.iter().any(|input| input.focus_handle(cx) == focus));
                if this.chat.ask.is_some() && in_ask {
                    if this.confirm.take().is_some() { this.confirm_no_ask = false; cx.notify(); } else { this.request_stop(window, cx); }
                    cx.stop_propagation();
                    return;
                }
                // Os botões do balão não têm tab stop (o foco fica no campo, onde Enter e Espaço são do texto): o Esc,
                // depois de tudo que ele já fecha, é o caminho do teclado.
                if let Some((id, choice)) = this.tour.escape_choice() { this.tour_choice(&id, choice, window, cx); cx.stop_propagation(); }
            }))
            // Clique em área sem foco próprio devolve o foco à raiz, para os atalhos continuarem chegando.
            .capture_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                if window.focused(cx).is_none() { this.root_focus.focus(window, cx); }
            }))
            // Arrasto da borda do painel: segue o ponteiro na janela toda e termina ao soltar.
            .when(self.side_dragging(), |el| el.cursor_col_resize()
                .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                    this.drag_side(f32::from(event.position.x), event.pressed_button == Some(MouseButton::Left), cx);
                })))
            // Um arrasto curto pode terminar antes do primeiro redesenho após o clique.
            .capture_any_mouse_up(cx.listener(|this, event: &MouseUpEvent, _, cx| {
                if event.button == MouseButton::Left { this.finish_side_drag(f32::from(event.position.x), cx); }
            }))
            .when(self.nav_resizing(), |el| el.cursor_col_resize()
                .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                    this.drag_nav(f32::from(event.position.x), event.pressed_button == Some(MouseButton::Left), cx);
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(|this, event: &MouseUpEvent, _, cx| this.drag_nav(f32::from(event.position.x), false, cx))))
            .when(self.ticket_detail_resizing(),|el|el.cursor_col_resize()
                .on_mouse_move(cx.listener(|this,event: &MouseMoveEvent,window,cx|this.drag_ticket_detail(f32::from(event.position.x),event.pressed_button==Some(MouseButton::Left),window,cx)))
                .on_mouse_up(MouseButton::Left,cx.listener(|this,event: &MouseUpEvent,window,cx|this.drag_ticket_detail(f32::from(event.position.x),false,window,cx))))
            .when(self.ticket_drag_scrolling(),|el|el.on_mouse_up(MouseButton::Left,cx.listener(|this,_,_,_|this.end_ticket_drag())))
            .when(self.terminal_dragging(), |el| el.cursor_row_resize()
                .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                    this.drag_terminal(f32::from(event.position.y), event.pressed_button == Some(MouseButton::Left), window, cx);
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, window, cx| {
                    this.drag_terminal(0., false, window, cx);
                })))
            // Arrasto da caixa ao vivo pelo cabeçalho: mesmo esquema, gravando a posição ao soltar.
            .when(self.live_dragging(), |el| el.cursor_move()
                .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                    this.drag_live(event.position, event.pressed_button == Some(MouseButton::Left), window, cx);
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(|this, event: &MouseUpEvent, window, cx| this.drag_live(event.position, false, window, cx))))
            // A barra do app fica acima de tudo, inclusive das páginas, de ponta a ponta; soltos, a margem é só dos painéis.
            .flex_col()
            .children(topbar)
            .child(div().w_full().flex_1().min_h_0().flex().when(floating && page.is_none() && !costs_page && !tool_page, |el| el.p(px(10.)).gap(px(10.)))
                .map(|el| match (page, nav) {
                _ if self.reviews.view.is_some() => el.child(self.render_reviews(cx)),
                _ if self.worktrees.view.is_some() => el.child(self.render_worktrees(window, cx)),
                _ if costs_page => el.child(self.render_costs(window, cx)),
                _ if self.mission.open => el.child(self.render_mission(window, cx)),
                // O personagem do quadro é pintado depois da página guardada, no lugar que ela deixa.
                _ if self.assistant.open => el.child(self.pane_element(panes::Area::Assistant, StyleRefinement::default().w_full().h_full()))
                    .child(self.working_mark_float(panes::Area::Assistant, WORKING_FADE, cx.reduce_motion())),
                _ if self.night_page_open() => el.child(self.render_night(window, cx)),
                _ if self.memory_map.open => el.child(self.render_memory_map(cx)),
                (Some(page), _) => el.child(self.render_settings(page, window, cx)),
                // Abas: a faixa em cima (ou embaixo), a conversa e o painel do outro lado, sem barra lateral.
                (None, Some(bar)) if tabs && self.own_assistant.open => {
                    let body = self.render_own_assistant(window, cx);
                    el.flex_col().map(|el| if bottom_tabs { el.child(body).child(bar) } else { el.child(bar).child(body) })
                        .child(self.working_mark_float(panes::Area::Nav, WORKING_FADE, cx.reduce_motion()))
                }
                (None, _) if self.own_assistant.open => el.child(self.render_own_assistant(window, cx)),
                (None, Some(bar)) if tabs => {
                    let body = div().flex_1().min_h_0().flex().when(floating, |el| el.gap(px(10.))).child(content).when_some(side, |el, side| el.child(side));
                    el.flex_col().map(|el| if bottom_tabs { el.child(body).child(bar) } else { el.child(bar).child(body) })
                        .child(self.working_mark_float(panes::Area::Nav, WORKING_FADE, cx.reduce_motion()))
                }
                (None, sidebar) => el.children(sidebar)
                    .when(page.is_none(), |el| el.child(self.working_mark_float(panes::Area::Nav, WORKING_FADE, cx.reduce_motion())))
                    .map(|el| match topbar_beside {
                        Some(column) => el.child(column
                            .child(div().w_full().flex_1().min_h_0().flex().child(content).when_some(side, |el, side| el.child(side)))),
                        None => el.child(content).when_some(side, |el, side| el.child(side)),
                    }),
            }))
            // Embaixo de tudo o que flutua: ela só enfeita o lugar que a lista ou o painel cedeu.
            .children(self.render_orb(cx))
            .children(live)
            .children(row_editor)
            .children(root_integration_float)
            // Janela dos plugins externos: por cima de qualquer tela, abaixo dos menus e diálogos.
            .children(ext_float_marks)
            .children(ext_float)
            .children(self.render_new_look_trial(cx))
            .children(self.render_landing_ghost(cx))
            // O painel aberto pelo compositor da prévia (modelo, histórico, comandos) é desenhado com a conversa dela.
            .children(if preview_popup { None } else { self.render_popup(window, cx) })
            // Na raiz, fora da área guardada da barra: dentro dela, fechar a prévia derrubava o reaproveitamento do GPUI.
            .children(self.render_tab_preview(window, cx))
            .children(if preview_popup { self.render_tab_preview_popup(window, cx) } else { None })
            .children(self.render_own_strip(window, cx))
            .children(self.render_dictation_overlay(cx))
            .children(self.render_search(window, cx))
            .children(self.render_owned_plan_review_overlay(window, cx))
            .children(self.render_tour(window, cx))
            .child(ticker)
            // Uma autenticação recusada pode abrir a conexão sobre um formulário já aberto: adiada, fica acima dos diálogos do kit.
            .when_some(dialog, |el, dialog| el.child(deferred(div().absolute().inset_0().bg(cx.theme().overlay).occlude().opacity(dialog_in)
                .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                    if this.api.is_some() {
                        this.connection_dialog = false;
                        this.restore_cleanup_connection(window, cx);
                        this.connection_origin.take().and_then(|origin| origin.upgrade()).unwrap_or_else(|| this.root_focus.clone()).focus(window, cx);
                        cx.notify();
                    }
                    cx.stop_propagation();
                }))
                .flex().items_start().justify_center().pt(dialog_top)
                .child(div().relative().top(px(2. * (1. - dialog_in))).child(if appearance::get().surface_material == appearance::SurfaceMaterial::Glass {
                    chrome::Glass::new(dialog.focus_trap("connection-dialog", &self.connection_focus), px(16.)).into_any_element()
                } else { dialog.focus_trap("connection-dialog", &self.connection_focus).into_any_element() })))
                .with_priority(gpui_kit::base::POPUP_PRIORITY + 1)))
            .into_any_element()
    }
}

/// O relógio do tour: o tempo desde a primeira leitura.
fn tour_clock() -> Duration {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed()
}

/// Troca de agente em andamento (seletor, modal ou limite): mantém a conversa na tela até ela concluir.
fn in_active_handoff(session: &SessionInfo) -> bool {
    // A mudança de máquina não troca a conversa de agente: não é a troca que este vigia.
    session.handoff.as_ref().is_some_and(|h| h.machine.is_none() && h.state == hangar_api::session::HandoffState::Running)
        || matches!(session.transfer_phase.as_deref(), Some("preparing" | "source_stopped" | "imported" | "publishing"))
}

/// Mesma conversa trocando de harness ou recebendo o primeiro transcript: atualiza no lugar sem piscar.
fn is_seamless_rebind(old: &SessionInfo, new: &SessionInfo) -> bool {
    if old.name != new.name || new.state == "dead" || !(new.readable() || new.waiting_for_first_input()) {
        return false;
    }
    let same_transfer = new.transfer_id.is_some() && new.transfer_id != old.transfer_id;
    let harness_or_transfer = same_transfer
        || in_active_handoff(old)
        || (new.provider != old.provider && new.lifecycle_id == old.lifecycle_id);
    let first_transcript = old.waiting_for_first_input() && new.readable() && old.lifecycle_id == new.lifecycle_id;
    harness_or_transfer || first_transcript
}

#[cfg(test)]
mod tests {
    #[test]
    fn split_chat_uses_the_space_left_by_the_visible_panels() {
        use super::ChatColumn;
        let tabs = ChatColumn::new(1920., 0., 1357., true, 1.);
        let sidebar = ChatColumn::new(1366., 284., 642., true, 1.);
        let wide = ChatColumn::new(1920., 284., 762., false, 1.);
        for (column, width, inner) in [(tabs, 533., 483.), (sidebar, 400., 368.), (wide, 874., 794.)] {
            assert!((column.width - width).abs() < 0.5);
            assert!((column.inner - inner).abs() < 0.5);
        }
        let scaled = ChatColumn::new(1920., 0., 1357., true, 0.8);
        assert!((scaled.inner - 386.4).abs() < 0.5);
        assert!((ChatColumn::new(1920., 0., 0., false, 1.).inner - 1440.).abs() < 0.5);
    }

    #[test]
    fn cancelled_download_brings_back_the_card_it_replaced() {
        use super::FileCard;
        let saved = FileCard::Saved(std::path::PathBuf::from("/tmp/relatorio.pdf"));
        // Baixar de novo o que já estava baixado: cancelar volta a "baixado", com o mesmo caminho.
        assert_eq!(FileCard::before_download(Some(saved.clone()), None), Some(saved.clone()));
        assert_eq!(FileCard::before_download(Some(FileCard::Failed("x".into())), None), Some(FileCard::Failed("x".into())));
        // Nada antes: cancelar limpa o cartão.
        assert_eq!(FileCard::before_download(None, None), None);
        // Um download trocado por outro: o cartão à mostra é o anel do primeiro, e o que volta é o de antes dele.
        assert_eq!(FileCard::before_download(Some(FileCard::STARTED), Some(saved.clone())), Some(saved.clone()));
        assert_eq!(FileCard::before_download(Some(FileCard::Downloading { done: 5, total: Some(10) }), None), None);
        // O caminho inteiro pelo registro de downloads: começar guarda, cancelar devolve.
        let mut running: crate::api::download::Running<&str, (u8, Option<FileCard>)> = Default::default();
        let generation = running.next_generation();
        running.insert("card", generation, (1, FileCard::before_download(Some(saved.clone()), None)));
        assert_eq!(running.cancel(&"card"), Some((1, Some(saved))));
    }

    #[test]
    fn private_copies_leave_by_age_and_count_but_never_while_fresh() {
        use std::time::{Duration, SystemTime};
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000_000);
        let ago = |secs: u64| now - Duration::from_secs(secs);
        let copy = |name: &str, secs: u64, size: u64| (std::path::PathBuf::from(name), ago(secs), size);
        let stale = super::stale_copies(vec![copy("novo", 60, 10), copy("ontem", 25 * 3600, 10), copy("hora", 3600, 10)], now);
        assert_eq!(stale, [std::path::PathBuf::from("ontem")], "mais de um dia sai");
        // 120 cópias de uma hora: as 100 mais novas ficam.
        let many: Vec<_> = (0..120).map(|n| copy(&format!("c{n}"), 3600 + n, 1)).collect();
        let stale = super::stale_copies(many, now);
        assert_eq!(stale.len(), 20);
        assert!(stale.iter().all(|path| path.to_str().unwrap()[1..].parse::<u64>().unwrap() >= 100), "saem as mais antigas");
        // Passou do teto de bytes: a mais antiga sai; a recém-entregue ao sistema fica mesmo sendo enorme.
        let big = super::stale_copies(vec![copy("agora", 5, 2u64 << 30), copy("velha", 7200, 1u64 << 29), copy("antes", 3600, 1u64 << 29)], now);
        assert_eq!(big, [std::path::PathBuf::from("antes"), std::path::PathBuf::from("velha")]);
        let future = super::stale_copies(vec![(std::path::PathBuf::from("futuro"), now + Duration::from_secs(3600), 1)], now);
        assert!(future.is_empty(), "relógio que voltou não apaga");
    }

    #[test]
    fn reopen_counts_only_while_the_card_keeps_the_file_it_read() {
        use super::FileCard;
        let (a, b) = (std::path::PathBuf::from("/tmp/a.pdf"), std::path::PathBuf::from("/tmp/b.pdf"));
        assert!(super::reopen_is_current(Some(&FileCard::Saved(a.clone())), &a));
        // Um Salvar mais novo trocou o arquivo do cartão: a resposta do Reabrir de A não abre nem mexe no cartão de B.
        assert!(!super::reopen_is_current(Some(&FileCard::Saved(b)), &a));
        assert!(!super::reopen_is_current(Some(&FileCard::Downloading { done: 0, total: None }), &a));
        assert!(!super::reopen_is_current(None, &a));
    }

    #[test]
    fn a_private_copy_leaves_unless_kept() {
        let dir = tempfile::tempdir().unwrap();
        let (dropped, kept) = (dir.path().join("dropped.pdf"), dir.path().join("kept.pdf"));
        std::fs::write(&dropped, b"x").unwrap();
        std::fs::write(&kept, b"x").unwrap();
        // A remoção do `Drop` roda numa thread própria: o teste espera por ela, não pelo relógio.
        super::remove_in_background(dropped.clone()).join().unwrap();
        super::PrivateCopy(Some(kept.clone())).keep();
        assert!(!dropped.exists());
        assert!(kept.exists());
    }

    #[test]
    fn hook_notice_title_comes_from_text_and_keeps_the_cause_visible() {
        for (text, label, detail) in [
            ("hook_prompt", "notice_hook_prompt", "Continue reviewing the result"),
            ("hook_failed", "notice_hook_failed", "hook exited with code 127 (falhou 3× seguidas)"),
        ] {
            let event = serde_json::from_value(serde_json::json!({
                "id": "local-1", "kind": "notice", "text": text, "hook_error": detail
            })).unwrap();
            let body = super::display_body(&event);
            assert!(body.starts_with(&super::activity::web(label)));
            assert!(body.contains(detail));
            assert_eq!(body.matches(detail).count(), 1);
        }
    }
    use super::{doing_label, message_card, preview_step, safe_markdown, stream_motion, working_tokens, working_verb};
    use crate::{api::dto::ChatEvent, cards::Card, i18n::tr};
    use std::{collections::HashSet, time::Duration};

    #[test]
    fn closing_historical_tool_releases_full_details_without_another_event() {
        use super::{Prepared, prepare_detail, toggle_detail};
        use std::collections::HashMap;
        let mut expanded = HashSet::from(["old".to_owned(), "other".to_owned()]);
        let mut prepared = HashMap::from([
            ("old:input".into(), prepare_detail("Entrada".repeat(10000))),
            ("old:result".into(), prepare_detail("Saída".repeat(100000))),
            ("result:lines".into(), Prepared::Lines(100)),
            ("other:result".into(), prepare_detail("Outro detalhe".into())),
        ]);
        toggle_detail(&mut expanded, &mut prepared, "old");
        assert!(!expanded.contains("old"));
        assert!(!prepared.contains_key("old:input"));
        assert!(!prepared.contains_key("old:result"));
        assert!(prepared.contains_key("result:lines"));
        assert!(prepared.contains_key("other:result"));
        toggle_detail(&mut expanded, &mut prepared, "old");
        assert!(expanded.contains("old"));
    }

    #[test]
    fn plugin_show_404_is_an_older_server_not_an_error() {
        use super::{Failure, Hangar};
        let failure = |status| Failure { status, detail: "x".into(), retry_after: None, uncertain: false, code: None };
        assert_eq!(Hangar::show_failure(&failure(Some(404))), None);
        assert_eq!(Hangar::show_failure(&failure(Some(405))), None);
        assert_eq!(Hangar::show_failure(&failure(Some(409))), Some(Hangar::failure(&failure(Some(409)))));
        // Sem resposta ou 5xx, a frase da troca de aba (a mesma do web), não a do clique.
        assert_eq!(Hangar::show_failure(&failure(None)), Some(crate::i18n::tr_shared("plugin_aba_falhou", &[])));
        assert_eq!(Hangar::show_failure(&failure(Some(503))), Some(crate::i18n::tr_shared("plugin_aba_falhou", &[])));
        assert_ne!(crate::i18n::tr_shared("plugin_aba_falhou", &[]), "plugin_aba_falhou");
    }

    #[test]
    fn mod_field_failure_without_an_answer_or_with_5xx_is_the_app_phrase() {
        use super::{Failure, Hangar};
        use crate::i18n::tr_shared;
        let failure = |status| Failure { status, detail: "x".into(), retry_after: None, uncertain: true, code: None };
        assert_eq!(Hangar::input_failure(&failure(None)), tr_shared("plugin_input_falhou", &[]));
        assert_eq!(Hangar::input_failure(&failure(Some(502))), tr_shared("plugin_input_falhou", &[]));
        // A recusa traz o motivo, como no clique.
        assert_eq!(Hangar::input_failure(&failure(Some(409))), Hangar::failure(&failure(Some(409))));
        assert_ne!(tr_shared("plugin_input_falhou", &[]), "plugin_input_falhou");
    }

    #[test]
    fn mod_refusal_with_a_known_code_uses_its_sentence_at_any_status() {
        use super::{Failure, Hangar};
        use crate::i18n::{tr_shared, tr_web};
        use std::collections::HashMap;
        // 503 do dono único com `erro_mod_guarda_indisponivel`: o `detail` já é a frase dele, nos três pedidos de mod.
        let sentence = tr_web("erro_mod_guarda_indisponivel", &HashMap::new()).unwrap();
        let guard = Failure { status: Some(503), detail: sentence.clone(), retry_after: None, uncertain: true,
            code: Some("erro_mod_guarda_indisponivel".into()) };
        assert_eq!(Hangar::show_failure(&guard), Some(sentence.clone()));
        assert_eq!(Hangar::input_failure(&guard), sentence);
        assert_eq!(Hangar::press_failure(&guard), sentence);
        // 500 sem código: a frase genérica de cada um.
        let bare = Failure { status: Some(500), detail: "HTTP 500".into(), retry_after: None, uncertain: true, code: None };
        assert_eq!(Hangar::show_failure(&bare), Some(tr_shared("plugin_aba_falhou", &[])));
        assert_eq!(Hangar::input_failure(&bare), tr_shared("plugin_input_falhou", &[]));
        assert_eq!(Hangar::press_failure(&bare), tr_shared("plugin_clique_falhou", &[]));
        assert_ne!(tr_shared("plugin_fechar_falhou", &[]), "plugin_fechar_falhou");
        // Código que o app não conhece não vale como frase: 5xx com ele segue a genérica.
        let unknown = Failure { code: Some("internal_info".into()), ..bare };
        assert_eq!(Hangar::show_failure(&unknown), Some(tr_shared("plugin_aba_falhou", &[])));
    }

    #[test]
    fn mod_request_during_an_agent_switch_shows_the_translated_refusal() {
        use super::{Failure, Hangar};
        use std::collections::HashMap;
        // O 409 `session_transfer_busy` do Python, repassado pelo Rust: o `failure_detail` já o traduziu, e os três
        // pedidos de mod mostram a frase, não o texto cru do servidor.
        let sentence = crate::i18n::tr_web("session_transfer_busy", &HashMap::new()).unwrap();
        let busy = Failure { status: Some(409), detail: sentence.clone(), retry_after: None, uncertain: false,
            code: Some("session_transfer_busy".into()) };
        assert_eq!(Hangar::show_failure(&busy), Some(sentence.clone()));
        assert_eq!(Hangar::input_failure(&busy), sentence);
        assert_eq!(Hangar::press_failure(&busy), sentence);
    }

    #[test]
    fn mod_click_failure_is_not_a_message_delivery() {
        use super::{Failure, Hangar};
        let failure = |status| Failure { status, detail: "x".into(), retry_after: None, uncertain: true, code: None };
        // A frase do clique é a mesma do web (`plugin_clique_falhou`), não uma `native_*`.
        let generic = crate::i18n::tr_shared("plugin_clique_falhou", &[]);
        assert_ne!(generic, "plugin_clique_falhou");
        assert_eq!(Hangar::press_failure(&failure(Some(500))), generic);
        assert_eq!(Hangar::press_failure(&failure(None)), generic);
        assert_eq!(Hangar::press_failure(&failure(Some(409))), Hangar::failure(&failure(Some(409))));
    }

    #[test]
    fn worktree_label_prefers_real_location() {
        use super::SessionInfo;
        let s = SessionInfo { name: "a".into(), cwd: Some("/r/hangar".into()), worktree: Some(true),
                              worktree_path: Some("/r/hangar-x".into()), ..Default::default() };
        assert_eq!(super::worktree_label(&s).as_deref(), Some("hangar-x"));
        assert_eq!(super::worktree_label(&SessionInfo { name: "a".into(), ..Default::default() }), None);
    }

    #[test]
    fn question_focus_keeps_checked_options_and_detects_the_next_interaction() {
        use super::{question_focus_snapshot, Ask, SessionState};
        let mut state = SessionState { question: Some("Quais?".into()), options: Some(vec!["[ ] A".into()]),
            interaction_id: Some("interaction-a".into()), ..Default::default() };
        let before = question_focus_snapshot(None, &state);
        state.options = Some(vec!["[x] A".into()]);
        assert_eq!(question_focus_snapshot(None, &state), before);
        state.interaction_id = Some("interaction-b".into());
        assert_ne!(question_focus_snapshot(None, &state), before);
        let raw = serde_json::json!({"interaction_id":"interaction-b", "questions":[{"question":"Qual?"}]});
        let ask = Ask::new(serde_json::from_value(raw.clone()).unwrap(), &raw);
        assert_ne!(question_focus_snapshot(Some(&ask), &state), question_focus_snapshot(None, &state));
        let raw_next = serde_json::json!({"interaction_id":"interaction-c", "questions":[{"question":"Qual?"}]});
        let next = Ask::new(serde_json::from_value(raw_next.clone()).unwrap(), &raw_next);
        assert_ne!(question_focus_snapshot(Some(&ask), &state), question_focus_snapshot(Some(&next), &state));
    }

    #[test]
    fn conversation_select_snapshot_and_envelopes_keep_the_displayed_id() {
        use super::{select_body, select_snapshot, SessionState};
        let a = SessionState { question: Some("Qual?".into()), options: Some(vec!["[ ] A".into()]),
            interaction_id: Some("interaction-a".into()), ..Default::default() };
        let mut b = a.clone();
        b.interaction_id = Some("interaction-b".into());
        let displayed = select_snapshot(&a);
        assert_ne!(displayed, select_snapshot(&b));
        assert_eq!(select_body(&displayed, Some(1)), Some(serde_json::json!({"option":1, "interaction_id":"interaction-a"})));
        assert_eq!(select_body(&displayed, None), Some(serde_json::json!({"interaction_id":"interaction-a"})));
        b.options = Some(vec!["[✔] A".into()]);
        assert_eq!(select_body(&select_snapshot(&b), None).unwrap()["interaction_id"], "interaction-b");
        b.interaction_id = None;
        assert_eq!(select_body(&select_snapshot(&b), Some(1)), Some(serde_json::json!({"option":1})));
        assert_eq!(select_body(&select_snapshot(&b), None), Some(serde_json::json!({})));
        assert!(select_body("invalid", Some(1)).is_none());
    }

    #[test]
    fn conversation_plan_feedback_goes_with_its_option_and_the_displayed_id() {
        use super::{select_text_body, select_snapshot, SessionState};
        let state = SessionState { question: Some("Proceed?".into()), options: Some(vec!["A".into(), "B".into(), "Tell Claude what to change".into()]),
            interaction_id: Some("i1".into()), ..Default::default() };
        let snapshot = select_snapshot(&state);
        assert_eq!(select_text_body(&snapshot, 3, "  Use Postgres  "), Some(serde_json::json!({"option":3, "interaction_id":"i1", "text":"Use Postgres"})));
        assert_eq!(select_text_body(&snapshot, 3, "Conferir a fila.\tManter o rascunho.").unwrap()["text"], "Conferir a fila. Manter o rascunho.");
        assert_eq!(select_text_body(&snapshot, 3, "  usar  SQLite\r\n\tmanter migrações\nrevisar  ").unwrap()["text"], "usar  SQLite manter migrações revisar");
        assert!(select_text_body(&snapshot, 3, "   ").is_none());
        assert!(select_text_body("invalid", 3, "x").is_none());
    }

    #[test]
    fn list_form_opens_the_stepper_with_its_interaction_id() {
        // Decisão M11: a pergunta da lista (também a segurada pelo plugin) abre o passo a passo e responde
        // pelo `/answer` com o ID do formulário; sem ID ou sem perguntas, nada abre.
        let raw = serde_json::json!({"name":"n", "ask_form": {"request_id":"ask:t1", "interaction_id":"form-a", "provider":"claude",
            "questions":[{"header":"H", "question":"Qual?", "multiSelect":false, "options":[{"label":"A"}]}]}});
        let session: crate::api::dto::SessionInfo = serde_json::from_value(raw).unwrap();
        use super::list_form;
        let ask = list_form(&session).expect("passo a passo da lista");
        assert_eq!(ask.payload.interaction_id.as_deref(), Some("form-a"));
        assert_eq!(ask.payload.request_id, Some(serde_json::json!("ask:t1")));
        let bare: crate::api::dto::SessionInfo = serde_json::from_value(serde_json::json!({"name":"n", "ask_form": {"questions": []}})).unwrap();
        assert!(list_form(&bare).is_none());
    }

    #[test]
    fn conversation_form_and_options_use_independent_interaction_ids() {
        use super::{interaction, select_body, select_snapshot, Ask, Pick, SessionInfo, SessionState};
        let raw = serde_json::json!({"name":"n", "question":"Qual?", "options":["A"], "interaction_id":"options-id"});
        let session: SessionInfo = serde_json::from_value(raw.clone()).unwrap();
        let state: SessionState = serde_json::from_value(raw).unwrap();
        assert_eq!(session.interaction_id, state.interaction_id);
        let raw = serde_json::json!({"request_id":9, "interaction_id":"form-id",
            "questions":[{"question":"Qual?", "options":[{"label":"A"}]}]});
        let ask = Ask::new(serde_json::from_value(raw.clone()).unwrap(), &raw);
        let form_body = interaction::answer_body(&ask, &[Pick::Options(vec![0])]).unwrap();
        assert_eq!(form_body["interaction_id"], "form-id");
        assert_eq!(form_body["request_id"], 9);
        assert_eq!(select_body(&select_snapshot(&state), Some(1)).unwrap()["interaction_id"], "options-id");
        let legacy: SessionInfo = serde_json::from_value(serde_json::json!({"name":"n"})).unwrap();
        assert!(legacy.interaction_id.is_none());
    }

    #[test]
    fn conversation_late_answer_keeps_the_new_form_and_waits_for_resolution() {
        use super::{Ask, AskForm, Pick};
        let raw = serde_json::json!({"interaction_id":"interaction-a", "questions":[{"question":"Qual?"}]});
        let a = Ask::new(serde_json::from_value(raw.clone()).unwrap(), &raw);
        let mut raw_b = raw.clone();
        raw_b["interaction_id"] = serde_json::json!("interaction-b");
        let b = Ask::new(serde_json::from_value(raw_b.clone()).unwrap(), &raw_b);
        let mut ask = Some(b.clone());
        let mut form = AskForm { fingerprint: b.fingerprint.clone(), picks: vec![Pick::Text("B".into())], ..Default::default() };
        form.finish_answer(&mut ask, &a.fingerprint);
        assert_eq!(ask, Some(b.clone()));
        assert_eq!(form.fingerprint, b.fingerprint);
        assert_eq!(form.picks, vec![Pick::Text("B".into())]);
        form.finish_answer(&mut ask, &b.fingerprint);
        assert_eq!(ask, Some(b));
        assert_eq!(form.picks, vec![Pick::Text("B".into())]);
        let legacy = serde_json::json!({"questions":[{"question":"Qual?"}]});
        let legacy = Ask::new(serde_json::from_value(legacy.clone()).unwrap(), &legacy);
        ask = Some(legacy.clone());
        form.finish_answer(&mut ask, &legacy.fingerprint);
        assert!(ask.is_none());
        assert!(form.picks.is_empty());
    }

    #[test]
    fn conversation_corner_preserves_delivery_truth_and_session_warnings() {
        use super::{conversation_row_state, SendOutcome, SessionInfo};
        let mut session = SessionInfo { state: "working".into(), ..Default::default() };
        assert_eq!(conversation_row_state(&session, None, false), "working");
        assert_eq!(conversation_row_state(&session, None, true), "queued");
        assert_eq!(conversation_row_state(&session, Some(&SendOutcome::Queued), false), "working");
        assert_eq!(conversation_row_state(&session, Some(&SendOutcome::Uncertain), true), "uncertain");
        assert_eq!(conversation_row_state(&session, Some(&SendOutcome::Rejected("no".into())), true), "failed");
        session.limited = Some(true);
        assert_eq!(conversation_row_state(&session, None, true), "limited");
        session.problema = Some("broken config".into());
        assert_eq!(conversation_row_state(&session, None, true), "problem");
        let options = SessionInfo { state: "idle".into(), awaiting_reply: true, ..Default::default() };
        assert_eq!(conversation_row_state(&options, None, false), "input");
        let partial = SessionInfo { unread: Some("ports".into()), ..Default::default() };
        assert_eq!(conversation_row_state(&partial, None, false), "problem");
        session.problema = Some(" ".into());
        session.limited = None;
        for (state, expected) in [("idle", "idle"), ("awaiting_input", "input"), ("dead", "dead"), ("other", "unknown")] {
            session.state = state.into();
            assert_eq!(conversation_row_state(&session, None, false), expected);
        }
    }

    #[test]
    fn problem_banner_translates_known_codes_and_keeps_raw_detail_otherwise() {
        use super::{problem_banner, SessionState};
        crate::i18n::set_language(crate::appearance::Language::Pt);
        let mut state = SessionState { problema: Some("terminal_input_composer_busy".into()), problema_detalhe: Some("composer_busy".into()), ..Default::default() };
        assert_eq!(problem_banner(&state, false).unwrap(), "A mensagem está esperando: o campo de digitação do terminal tem texto — composer_busy");
        state.problema = Some("codigo_sem_frase".into());
        assert_eq!(problem_banner(&state, false).unwrap(), "composer_busy");
        state.problema_detalhe = None;
        assert_eq!(problem_banner(&state, false).unwrap(), "codigo_sem_frase");
        state.problema = None;
        assert!(problem_banner(&state, false).is_none());
    }

    #[test]
    fn list_only_problem_speaks_of_the_transfer_record_and_of_nothing_else() {
        use super::{SessionInfo, list_only_problem};
        crate::i18n::english_in_this_thread(false);
        let session = |code: Option<&str>| SessionInfo { problema: code.map(Into::into), ..Default::default() };
        assert!(list_only_problem(Some(&session(Some("transfer_record_unreadable")))).unwrap().starts_with("Não deu para ler o registro da troca de conversa"));
        // O resto a conversa em tempo real já traz: a linha não o repete.
        assert!(list_only_problem(Some(&session(Some("runtime_falhou")))).is_none());
        assert!(list_only_problem(Some(&session(None))).is_none() && list_only_problem(None).is_none());
    }

    #[test]
    fn problem_banner_auto_continue_capped_uses_the_text_of_the_cap() {
        use super::{problem_banner, SessionState};
        crate::i18n::english_in_this_thread(false);
        let capped = |detail: &str| SessionState { problema: Some("limit_switch_failed".into()), problema_detalhe: Some(detail.into()), ..Default::default() };
        assert_eq!(problem_banner(&capped("auto_continue_capped"), false).unwrap(),
            "Continuei sozinho 2 vezes seguidas sem resposta e parei para não virar laço. Mande uma mensagem para seguir.");
        assert_eq!(problem_banner(&capped("auto_continue_capped:hourly"), false).unwrap(),
            "Já continuei sozinho 3 vezes na última hora e parei para não virar laço. Mande uma mensagem para seguir.");
        assert_eq!(problem_banner(&capped("auto_continue_capped:server_5xx"), false), problem_banner(&capped("auto_continue_capped"), false),
            "teto sem frase própria fica com a geral");
        let other = problem_banner(&capped("reopen_failed"), false).unwrap();
        assert!(other.ends_with(" — reopen_failed"), "outra falha da troca segue com o detalhe: {other}");
    }

    #[test]
    fn problem_banner_leaves_the_stalled_delivery_to_the_queue_panel() {
        use super::{problem_banner, SessionState, STALLED};
        crate::i18n::set_language(crate::appearance::Language::Pt);
        let state = SessionState { problema: Some(STALLED.into()), ..Default::default() };
        assert!(problem_banner(&state, true).is_none(), "o painel \"Na fila\" já mostra o aviso, com o Reabrir");
        assert!(problem_banner(&state, false).is_some(), "sem o painel, a faixa mostra");
    }

    #[test]
    fn normal_in_transit_delivery_notes_are_muted_while_problems_remain_warnings() {
        use super::{delivery_outcome_note, message_delivery_note};
        use crate::delivery::SendOutcome;
        let queued = |delivered: Option<bool>, consumed: Option<bool>, desistiu: Option<bool>| ChatEvent {
            id: "queued-e1".into(),
            kind: "user_msg".into(),
            queued_delivered: delivered,
            queued_consumed: consumed,
            desistiu,
            ..Default::default()
        };
        let (delivering, warn) = message_delivery_note(&queued(Some(true), None, None), None, false);
        assert!(delivering.is_some());
        assert!(!warn, "entrega normal em trânsito no terminal não deve ficar amarela");

        let (headless_delivered, warn) = message_delivery_note(&queued(Some(true), None, None), None, true);
        assert!(headless_delivered.is_none(), "sem terminal já entregue sem erro não exibe aguardando confirmação");
        assert!(!warn);

        let (waiting, warn) = message_delivery_note(&queued(Some(false), None, None), None, false);
        assert!(waiting.is_some());
        assert!(!warn, "entrada na fila sem problema não deve ficar amarela");

        let (headless_waiting, warn) = message_delivery_note(&queued(Some(false), None, None), None, true);
        assert!(headless_waiting.is_some(), "sem terminal ainda na fila mantém nota de fila");
        assert!(!warn);

        let (consumed, warn) = message_delivery_note(&queued(Some(true), Some(true), None), None, false);
        assert!(consumed.is_none());
        assert!(!warn);

        let (unproved, warn) = message_delivery_note(&queued(Some(true), None, None), Some("terminal_input_delivery_unproved"), false);
        assert!(unproved.is_some());
        assert!(warn, "entrega sem prova que trava a fila continua amarela");

        let (failed, warn) = message_delivery_note(&queued(Some(true), None, Some(true)), None, true);
        assert!(failed.is_some());
        assert!(warn, "entrada desistida continua amarela mesmo sem terminal");

        // Nota do rodapé: sem terminal suprime `Delivered`, mantém `Queued`/`Uncertain`/`Rejected`.
        assert!(delivery_outcome_note(&SendOutcome::Delivered, true).is_none());
        assert!(matches!(delivery_outcome_note(&SendOutcome::Delivered, false), Some((_, false))));
        assert!(matches!(delivery_outcome_note(&SendOutcome::Queued, true), Some((_, false))));
        assert!(matches!(delivery_outcome_note(&SendOutcome::Uncertain, true), Some((_, true))));
        assert!(matches!(delivery_outcome_note(&SendOutcome::Rejected("falha".into()), true), Some((_, true))));
    }

    #[test]
    fn batch_changes_with_screen_or_rows_never_collapse_to_tail_only() {
        use super::{Changed, merge_batch_changes};
        assert_eq!(merge_batch_changes(&[Changed::Tail, Changed::Tail]), (false, true, true, false));
        assert_eq!(merge_batch_changes(&[Changed::Tail, Changed::Screen]), (false, true, false, false));
        assert_eq!(merge_batch_changes(&[Changed::Tail, Changed::Rows]), (true, true, false, false));
        assert_eq!(merge_batch_changes(&[Changed::Bottom, Changed::Nothing]), (false, false, false, true));
        assert_eq!(merge_batch_changes(&[Changed::Bottom, Changed::Screen]), (false, true, false, true));
    }

    #[test]
    fn list_stale_never_shows_over_rows_on_screen() {
        use super::apply_list_error;
        crate::i18n::set_language(crate::appearance::Language::Pt);
        let data = serde_json::json!({"code": "list_facts_unavailable"});
        let mut logged = Vec::new();
        let mut shown = Some("Sem resposta".to_owned());
        assert!(apply_list_error(true, &mut shown, &data, |line| logged.push(line.to_owned())), "o aviso velho sai da tela");
        assert_eq!(shown, None, "a lista boa continua sem o erro anterior do servidor");
        assert!(logged.iter().any(|line| line.contains("list_facts_unavailable")), "a falha vai ao log: {logged:?}");
        assert!(!apply_list_error(true, &mut shown, &data, |_| {}), "sem aviso na tela, nada a redesenhar");
        // Sem linha nenhuma, a lista vazia seria lida como "nenhuma sessão": o aviso fica.
        assert!(apply_list_error(false, &mut shown, &data, |_| {}));
        assert_eq!(shown, Some(tr("list_stale")));
    }

    #[test]
    fn queued_bubble_shows_why_the_queue_stopped() {
        use super::stuck_note;
        crate::i18n::set_language(crate::appearance::Language::Pt);
        let queued = |delivered: Option<bool>| ChatEvent { kind: "user_msg".into(), id: "queued-a".into(), queued_delivered: delivered, ..Default::default() };
        assert_eq!(stuck_note(&queued(Some(false)), Some("terminal_input_delivery_unproved")), Some("queue_held"));
        assert_eq!(stuck_note(&queued(None), Some("terminal_input_no_safe_delivery")), Some("no_safe_delivery"));
        assert_eq!(stuck_note(&queued(Some(true)), Some("terminal_input_no_safe_delivery")), None, "a entregue tem nota própria");
        assert_eq!(stuck_note(&queued(Some(false)), None), None);
        assert_eq!(tr("no_safe_delivery"), "Esperando: o Hangar não consegue confirmar a conversa do terminal e não digita nada. Ele reabre o Claude quando a sessão parar.");
    }

    #[test]
    fn orq_texts_come_from_the_web_keys() {
        use crate::{api::Failure, i18n::tr_shared};
        let refused = Failure { status: Some(409), detail: "erro_sessao_orq".into(), retry_after: None, uncertain: false, code: None };
        assert_eq!(super::Hangar::failure(&refused), "O orquestrador não recebe mensagens; fale com o árbitro.");
        assert_eq!(tr_shared("orq_row_badge", &[]), "Orquestrador · sem LLM");
        assert_eq!(tr_shared("orq_talk_to_arbiter", &[]), "Falar com o árbitro");
    }

    #[tokio::test(start_paused = true)]
    async fn system_notifications_require_live_transitions_and_confirmed_preferences() {
        use super::{PushPreferences, SystemNotifications};
        use chrono::NaiveTime;
        use serde_json::json;
        let time = |h, m| NaiveTime::from_hms_opt(h, m, 0).unwrap();
        let prefs = PushPreferences::parse(json!({"muted": ["muted"], "quiet_hours": {"start": "22:00", "end": "07:00"}})).unwrap();
        assert!(prefs.suppressed("muted", time(12, 0)));
        for now in [time(22, 0), time(23, 59), time(0, 0), time(6, 59)] { assert!(prefs.suppressed("open", now)); }
        assert!(!prefs.suppressed("open", time(7, 0)));
        let equal = PushPreferences::parse(json!({"muted": [], "quiet_hours": {"start": "12:00", "end": "12:00"}})).unwrap();
        assert!(!equal.suppressed("open", time(12, 0)));
        assert!(PushPreferences::parse(json!({"muted": [], "quiet_hours": {"start": "bad", "end": "07:00"}})).is_none());
        assert!(PushPreferences::parse(json!({})).is_none());
        // Relógio pausado: o instante só serve de origem, e o teste avança somando a ele.
        let now = tokio::time::Instant::now().into_std();
        let mut n = SystemNotifications { finished: Some((true, 45)), ..Default::default() };
        assert_eq!(n.advance("working", now), None);
        assert_eq!(n.advance("idle", now + Duration::from_secs(90)), None);
        assert_eq!(n.advance("working", now), None);
        assert_eq!(n.advance("idle", now + Duration::from_secs(44)), None);
        assert_eq!(n.advance("working", now), None);
        assert_eq!(n.advance("idle", now + Duration::from_secs(45)), Some("notify_finished"));
        assert_eq!(n.advance("idle", now + Duration::from_secs(46)), None);
        assert_eq!(n.advance("awaiting_input", now), Some("notify_awaiting"));
        assert_eq!(n.advance("awaiting_input", now), None);
        assert_eq!(n.advance("working", now), None);
        assert_eq!(n.advance("awaiting_input", now), Some("notify_awaiting"));
        assert_eq!(n.advance("idle", now + Duration::from_secs(45)), Some("notify_finished"));
        assert_eq!(n.advance("working", now), None);
        assert_eq!(n.advance("awaiting_input", now), Some("notify_awaiting"));
        assert_eq!(n.advance("working", now + Duration::from_secs(100)), None);
        assert_eq!(n.advance("idle", now + Duration::from_secs(110)), None);
        n.finished = Some((false, 0));
        assert_eq!(n.advance("working", now), None);
        assert_eq!(n.advance("idle", now), None);
        n.reset_stream();
        assert_eq!(n.advance("awaiting_input", now), None);
    }

    #[test]
    fn lettered_reply_drops_only_the_finished_notice() {
        use super::finished_unless_replied;
        assert_eq!(finished_unless_replied(Some("notify_finished"), true), None, "o Esperando você vem pela lista");
        assert_eq!(finished_unless_replied(Some("notify_finished"), false), Some("notify_finished"));
        assert_eq!(finished_unless_replied(Some("notify_awaiting"), true), Some("notify_awaiting"));
        assert_eq!(finished_unless_replied(None, true), None);
    }

    #[test]
    fn lettered_reply_notifies_once_per_rise_on_any_machine() {
        use super::SystemNotifications;
        use crate::api::dto::SessionInfo;
        let row = |name: &str, state: &str, replied: bool| SessionInfo { name: name.into(), state: state.into(), awaiting_reply: replied, ..Default::default() };
        let mut n = SystemNotifications::default();
        assert!(n.replies_risen("nb", &[row("a", "idle", true)]).is_empty(), "a primeira lista da máquina só registra");
        assert!(n.replies_risen("nb", &[row("a", "idle", true)]).is_empty(), "a marca que segue de pé não repete");
        assert_eq!(n.replies_risen("nb", &[row("a", "idle", true), row("b", "idle", true)]), ["b"]);
        assert!(n.replies_risen("nb", &[row("a", "working", true), row("b", "idle", true)]).is_empty(), "trabalhando, a marca não vale");
        assert_eq!(n.replies_risen("nb", &[row("a", "idle", true), row("b", "idle", true)]), ["a"], "subiu de novo depois do turno");
        assert!(n.replies_risen("dp", &[row("a", "idle", true)]).is_empty(), "cada máquina começa registrando");
        assert_eq!(n.replies_risen("dp", &[row("a", "idle", true), row("c", "idle", true), row("d", "idle", false)]), ["c"]);
        let ask = SessionInfo { owner_ask: Some(crate::api::dto::OwnerAsk { reason: "A) Sim B) Não".into(), at: 1., replies: Vec::new() }), ..row("e", "idle", true) };
        assert!(n.replies_risen("nb", &[ask]).is_empty(), "o pedido aberto só marca a lista, sem aviso");
        assert!(n.replies_risen("nb", &[row("e", "idle", true)]).is_empty(), "dispensado o pedido, as letras antigas não avisam");
    }

    #[test]
    fn working_line_takes_the_terminal_verb_and_counts_its_own_seconds() {
        assert_eq!(working_verb(Some("Sketching… (6s · esc to interrupt)")), "Sketching…");
        assert_eq!(working_verb(Some("Writing tests…")), "Writing tests…");
        assert_eq!(working_verb(Some("Reading file...")), "Reading file…");
        assert_eq!(working_verb(Some("Running command...")), "Running command…");
        assert_eq!(working_verb(Some("...")), tr("working_line"));
        // Rótulo sem verbo (outro harness) ou ausente: a palavra nossa.
        assert_eq!(working_verb(Some("Running")), tr("working_line"));
        assert_eq!(working_verb(None), tr("working_line"));
        // A linha acompanha a ferramenta em uso; entre uma e outra, vale o verbo do terminal.
        let edit = hangar_api::session::CurrentTool { family: hangar_api::session::ToolFamily::Edit, name: "Edit".into(), target: Some("app.rs".into()) };
        assert_eq!(doing_label(Some(&edit), Some("Pensando…")).as_deref(), Some("Editando app.rs"));
        assert_eq!(doing_label(None, Some("Compactando…")).as_deref(), Some("Compactando…"));
        assert_eq!(doing_label(None, None), None);
        assert_eq!(working_tokens(Some("Gitifying… (37s · ↓ 1.4k tokens · thought for 5s)")).as_deref(), Some("↓ 1.4k tokens"));
        assert_eq!(working_tokens(Some("Gitifying… (2m 3s · ↑ 812 tokens)")).as_deref(), Some("↑ 812 tokens"));
        assert_eq!((working_tokens(Some("Sketching… (6s · esc to interrupt)")), working_tokens(Some("Writing tests…")), working_tokens(None)), (None, None, None));
        let at = |s| super::chrome::format_elapsed(Duration::from_secs(s));
        assert_eq!((at(6), at(65), at(3725)), ("6s".into(), "1m 5s".into(), "1h 2m".into()));
    }

    #[test]
    fn long_user_message_collapses_past_five_lines_or_400_chars_and_time_skips_unknown() {
        assert!(!super::long_message("1\n2\n3\n4\n5"));
        assert!(super::long_message("1\n2\n3\n4\n5\n6"));
        assert!(!super::long_message(&"a".repeat(400)));
        assert!(super::long_message(&"á".repeat(401)));
        let body = format!("{} /home/x/app.rs:12 e `app.rs:12`.", "a".repeat(345));
        let event = |kind: &str| ChatEvent { kind: kind.into(), text: Some(body.clone()), ..Default::default() };
        let super::Prepared::Message { markdown, .. } = super::prepare_message(&event("user_msg"), &HashSet::new()) else { panic!() };
        assert_eq!(markdown, body);
        assert!(!super::long_message(&markdown));
        let super::Prepared::Message { markdown, .. } = super::prepare_message(&event("assistant_msg"), &HashSet::new()) else { panic!() };
        assert_eq!(markdown.matches("hangar-file:").count(), 2);
        let at = 1_764_158_400.;
        let today = chrono::TimeZone::timestamp_opt(&chrono::Local, at as i64, 0).single().unwrap().date_naive();
        assert_eq!(super::stamp_on(None, today), None);
        assert_eq!(super::stamp_on(Some(at), today), super::clock(Some(at)));
        assert!(super::stamp_on(Some(at - 3. * 86_400.), today).is_some_and(|s| s.len() > 5));
    }

    #[test]
    fn sent_and_read_files_become_cited_refs() {
        use crate::api::Source;
        let call = |name: &str, input: serde_json::Value| ChatEvent { kind: "tool_use".into(), tool_name: Some(name.into()),
            tool_input: input.as_object().cloned(), ..Default::default() };
        let sent = call("SendUserFile", serde_json::json!({"files": ["/tmp/a/print.png", "/tmp/a/video.mp4"], "caption": "x"}));
        assert!(super::sends_files(&sent));
        assert_eq!(super::tool_file_refs(&sent), vec![
            (Source::Cited("/tmp/a/print.png".into()), "print.png".into(), true),
            (Source::Cited("/tmp/a/video.mp4".into()), "video.mp4".into(), false)]);
        let read = call("Read", serde_json::json!({"file_path": "/tmp/a/print.png"}));
        assert!(!super::sends_files(&read));
        assert_eq!(super::tool_file_refs(&read), vec![(Source::Cited("/tmp/a/print.png".into()), "print.png".into(), true)]);
        assert!(super::tool_file_refs(&call("Bash", serde_json::json!({"command": "ls /tmp/a/print.png"}))).is_empty());
    }

    #[test]
    fn row_after_a_card_gets_room_but_the_next_card_does_not() {
        let call = |name: &str| ChatEvent { kind: "tool_use".into(), tool_name: Some(name.into()), ..Default::default() };
        const PAGE: &str = "mcp__hangar__html_render";
        let events = vec![call("Agent"), call("Agent"), ChatEvent { kind: "thinking".into(), ..Default::default() }, call("Bash"), call(PAGE), call(PAGE),
            ChatEvent { kind: "queued".into(), ..Default::default() }];
        use crate::conversation::{Item, Tool};
        let tool = |call| Item::Tool(Tool { call, result: None });
        assert!(super::work_item(&tool(0), &events) && super::work_item(&tool(3), &events) && !super::work_item(&tool(4), &events));
        let items = vec![tool(4), tool(5), Item::Group { id: "g".into(), tools: vec![Tool { call: 2, result: None }] }, tool(3)];
        let room = |items: &[Item]| (0..5).map(|i| super::after_card(items, &events, i, |event| event.kind == "queued")).collect::<Vec<bool>>();
        assert_eq!(room(&items), [false, false, true, false, false]);
        let batch = vec![Item::Agents { id: "a".into(), tools: vec![Tool { call: 0, result: None }, Tool { call: 1, result: None }] }, tool(3)];
        assert_eq!(room(&batch), [false; 5], "o lote e o comando seguem no mesmo bloco de trabalho");
        assert_eq!(room(&[tool(3), Item::Event(2)]), [false, true, false, false, false], "o que vem depois do bloco respira");
        assert_eq!(room(&[tool(4), tool(0)]), [false, true, false, false, false], "o bloco respira depois de um cartão");
        assert_eq!(room(&[tool(3), Item::Event(6), Item::Event(2)]), [false, true, true, false, false], "a linha sem altura não tira o respiro da seguinte");
    }

    #[test]
    fn markdown_image_becomes_label_or_remote_link() {
        assert_eq!(safe_markdown("veja ![gráfico](/tmp/g.png) e ![](out/b.gif)\n"), "veja gráfico e b.gif\n");
        assert_eq!(safe_markdown("![logo](https://h.io/l.png). ![](http://h.io/a.png)"), "[logo](https://h.io/l.png). [http://h.io/a.png](http://h.io/a.png)");
        // Sem forma de imagem, alvo com `<` ou dentro de código: o `!` continua escapado ou intocado.
        assert_eq!(safe_markdown("![só texto] e ![x](https://h/<b>)"), "\\![só texto] e \\![x](https://h/&lt;b>)");
        assert_eq!(safe_markdown("`![a](/t/a.png)`"), "`![a](/t/a.png)`");
    }

    #[test]
    fn memory_footer_is_filtered_only_from_assistant_display_and_markdown_preview() {
        let text = "Resposta\n<oai-mem-citation>MEMORY.md:1";
        for kind in ["user_msg", "assistant_msg"] {
            let event = ChatEvent { kind: kind.into(), text: Some(text.into()), ..Default::default() };
            assert_eq!(super::display_body(&event), if kind == "assistant_msg" { "Resposta\n" } else { text });
        }
        let preview = super::Preview { text: text.into(), md: true, ..Default::default() };
        assert_eq!(super::preview_source(&preview), "Resposta\n");
    }

    #[test]
    fn streamed_preview_source_equals_the_full_pass_and_keeps_finished_lines() {
        use super::{preview_source, Preview, PreviewSource};
        let text = concat!(
            "Resumo com **negrito aberto\ne `código` em src/app.rs:12 e <b>tag</b>.\n\n",
            "- item um com [link](https://a.b/c)\n- item dois ![img](/tmp/g.png) e `a < b`\n\n",
            "```rust\nlet x = \"<div>\"; // src/main.rs:3\n```\n\n",
            "````md\n```\ndentro <i>\n````\n\n",
            "~~~\ntil <p>\n~~~\n",
            "<proposed_plan>\nplano com `crase aberta\ne <span> depois\n</proposed_plan>\n\n",
            "| Conta | Uso |\n|---|---|\n| Kimi | <62%> |\n\n",
            "<hangar-ref kind=\"quote\" v=\"1\" source=\"s:1\">\n<hangar-text>\ntrecho **citado**\n</hangar-text>\n</hangar-ref>\n\n",
            "Título\n-\n\ntexto final com [link pendente](https://x.y/z e ~~risco",
        );
        let cuts: Vec<usize> = text.char_indices().map(|(at, _)| at).chain([text.len()]).collect();
        for step in [1, 7, 41] {
            let mut cache = PreviewSource::default();
            for &end in cuts.iter().step_by(step).chain([&text.len()]) {
                let preview = Preview { text: text[..end].to_owned(), md: true, ..Default::default() };
                assert_eq!(cache.source(&preview), preview_source(&preview), "passo {step}, corte em {end}");
            }
            let kept = crate::interaction::plan_display(text).rfind("\n\n").unwrap();
            assert!(cache.stable.len() > kept, "passo {step}: as linhas prontas ficam guardadas ({} de {kept})", cache.stable.len());
            // Outra resposta, que não continua a guardada: nada do que ficou vale.
            for other in ["Outra <b>resposta</b>\n\ncom `código", &text[..40]] {
                let preview = Preview { text: other.to_owned(), md: true, ..Default::default() };
                assert_eq!(cache.source(&preview), preview_source(&preview), "passo {step}, troca para {other:?}");
            }
        }
        // Rodapé de memória some até o fim do texto e volta quando fecha: o guardado não pode esconder o resto.
        let mut cache = PreviewSource::default();
        for text in ["Resposta\n\nmais\n", "Resposta\n\nmais\n<oai-mem-citation>M.md:1\nx\n", "Resposta\n\nmais\n<oai-mem-citation>M.md:1\nx\n</oai-mem-citation>\nfim <b>\n"] {
            let preview = Preview { text: text.to_owned(), md: true, ..Default::default() };
            assert_eq!(cache.source(&preview), preview_source(&preview), "{text:?}");
        }
        // Prévia que não é markdown não passa pelo guardado.
        let plain = Preview { text: "a < b\n".into(), md: false, ..Default::default() };
        assert_eq!(PreviewSource::default().source(&plain), preview_source(&plain));
    }

    #[test]
    fn only_the_live_reply_fades_word_by_word() {
        let live = stream_motion(true);
        assert_eq!((live.stream_fade(), live.stream_fade_stagger()), (Duration::from_millis(250), Duration::from_millis(20)));
        // A resposta assentada volta ao padrão sem esmaecer, desligando o que o quadro anterior ligou.
        let settled = stream_motion(false);
        assert_eq!((settled.stream_fade(), settled.stream_fade_stagger()), (Duration::ZERO, Duration::ZERO));
    }

    #[test]
    fn baton_card_also_in_the_queue_codex_card_only_recorded() {
        let baton = "[hangar: passagem de bastão] Você continua o trabalho da sessão `origem-x` — é a mesma.\n\
            Comece lendo o resumo do trabalho em `/srv/r.md`.\nLeia o plano antes.\nA sessão `origem-x` continua VIVA.\n\
            A continuação NÃO move esses vínculos.";
        let codex = "<subagent_notification>\n{\"status\": {\"completed\": \"ok\"}}\n</subagent_notification>";
        let event = |id: &str, text: &str, images: u32| ChatEvent { kind: "user_msg".into(), id: id.into(), text: Some(text.into()),
            image_count: Some(images), ..ChatEvent::default() };
        for id in ["b1", "queued-b1", "held:b1"] { assert!(matches!(message_card(&event(id, baton, 0)), Some(Card::Baton(_))), "{id}"); }
        assert!(matches!(message_card(&event("k1", codex, 0)), Some(Card::Codex(_))));
        for id in ["queued-k1", "held:k1"] { assert_eq!(message_card(&event(id, codex, 0)), None, "{id}"); }
        // Com imagem, a imagem vence, como no web.
        assert_eq!(message_card(&event("b2", baton, 1)), None);
        assert_eq!(message_card(&ChatEvent { kind: "assistant_msg".into(), ..event("b3", baton, 0) }), None);
    }

    #[test]
    fn preview_pace_does_not_depend_on_the_refresh_rate() {
        for hz in [60., 144.] {
            let (mut shown, mut carry) = (0, 0.);
            for _ in 0..hz as usize {
                let count;
                (count, carry) = preview_step(carry, 160., 1. / hz, usize::MAX);
                shown += count;
            }
            // A soma de 1/hz em ponto flutuante pode ficar um fio abaixo de 160.
            assert!((159..=160).contains(&shown), "{hz} Hz: {shown} caracteres em 1 s");
        }
    }

    #[test]
    fn harness_switch_and_first_transcript_rebind_without_clearing_the_screen() {
        use super::{SessionInfo, in_active_handoff, is_seamless_rebind};
        let base = |provider: &str, jsonl: Option<&str>| SessionInfo {
            name: "PMedico".into(),
            provider: provider.into(),
            state: "idle".into(),
            tracked: Some(jsonl.is_some()),
            jsonl: jsonl.map(str::to_owned),
            lifecycle_id: Some("k:life-1".into()),
            ..Default::default()
        };
        let claude = base("claude", Some("/p/a.jsonl"));
        let mut codex = base("codex", Some("/p/rollout.jsonl"));
        codex.transfer_id = Some("tr-1".into());
        assert!(is_seamless_rebind(&claude, &codex), "troca de harness deve rebindar no lugar");

        let mut agy_after_transfer = base("antigravity", None);
        agy_after_transfer.transfer_id = Some("tr-2".into());
        assert!(is_seamless_rebind(&claude, &agy_after_transfer), "troca para Antigravity sem jsonl ainda deve rebindar no lugar");

        let agy_first_msg = base("antigravity", Some("/brain/id/transcript_full.jsonl"));
        assert!(is_seamless_rebind(&agy_after_transfer, &agy_first_msg), "primeiro transcript na mesma vida deve rebindar no lugar");

        let cleared_claude = base("claude", Some("/p/b.jsonl"));
        assert!(!is_seamless_rebind(&claude, &cleared_claude), "/clear no mesmo harness não entra como troca de harness");

        let mut failed_handoff = claude.clone();
        failed_handoff.handoff = Some(hangar_api::session::Handoff {
            state: hangar_api::session::HandoffState::Failed,
            provider: "codex".into(),
            model: None,
            effort: None,
            account: "codex:/home/u/.codex".into(),
            code: Some("session_transfer_context_budget_exceeded".into()),
            ..Default::default()
        });
        assert!(!is_seamless_rebind(&failed_handoff, &cleared_claude), "handoff falhado não transforma /clear em rebind");

        let mut recreated_other = base("codex", Some("/p/other.jsonl"));
        recreated_other.lifecycle_id = Some("k:life-2".into());
        assert!(!is_seamless_rebind(&claude, &recreated_other), "sessão recriada com outro harness sem transfer_id não faz rebind");

        let mut running = claude.clone();
        running.handoff = Some(hangar_api::session::Handoff {
            state: hangar_api::session::HandoffState::Running,
            provider: "codex".into(),
            model: Some("gpt-6.2-sol".into()),
            effort: Some("high".into()),
            account: "codex:/home/u/.codex".into(),
            code: None,
            ..Default::default()
        });
        assert!(in_active_handoff(&running));
        assert!(!in_active_handoff(&claude));
    }

    #[test]
    fn diff_list_keys_computes_minimal_splice_range() {
        let s = |list: &[&str]| list.iter().map(|v| (*v).to_owned()).collect::<Vec<_>>();
        assert_eq!(super::diff_list_keys(&s(&["a", "b"]), &s(&["a", "b"])), None);
        assert_eq!(super::diff_list_keys(&s(&[]), &s(&["a", "b"])), Some((0..0, 2)));
        assert_eq!(super::diff_list_keys(&s(&["a", "b"]), &s(&[])), Some((0..2, 0)));
        assert_eq!(super::diff_list_keys(&s(&["a", "b", "c"]), &s(&["a", "x", "c"])), Some((1..2, 1)));
        assert_eq!(super::diff_list_keys(&s(&["a", "b"]), &s(&["a", "b", "c"])), Some((2..2, 1)));
        assert_eq!(super::diff_list_keys(&s(&["a", "b", "c"]), &s(&["b", "c"])), Some((0..1, 0)));
        assert_eq!(super::coalesce_indices(&[]), Vec::<std::ops::Range<usize>>::new());
        assert_eq!(super::coalesce_indices(&[1, 2, 3, 7, 9, 10]), vec![1..4, 7..8, 9..11]);
    }

    #[test]
    fn conversation_text_keeps_the_old_sizes_before_the_themes() {
        use crate::appearance::{Appearance, with_test_appearance};
        let new = Appearance::default();
        with_test_appearance(Appearance { before_themes: true, ..new }, || {
            assert_eq!(super::conversation_metrics(false), (17., 1.7));
            assert_eq!(super::conversation_metrics(true), (16., 1.55));
        });
    }

    #[test]
    fn conversation_keeps_its_base_size_and_line_under_themes_and_saved_choices() {
        use crate::appearance::{Appearance, with_test_appearance};
        let close = |got: f32, want: f32, who: &str| assert!((got - want).abs() < 0.001, "{who}: {got} em vez de {want}");
        for theme in hangar_themes::builtin::all() {
            let look = crate::themes::applied(theme, Appearance::default());
            let size = look.text_size as f32 / 100.;
            let line = look.line_height as f32 / 100.;
            for conversation_beta in [false, true] {
                with_test_appearance(Appearance { conversation_beta, ..look }, || {
                    for (user, base_line) in [(false, 1.62), (true, 1.5)] {
                        close(super::scaled_metrics(user).0, 13. * size, &theme.id);
                        close(super::scaled_metrics(user).1, base_line * line, &theme.id);
                    }
                });
            }
        }
        // Quem escolheu 16 px e entrelinha 105% continua com eles depois de atualizar.
        with_test_appearance(Appearance { text_size: 123, line_height: 105, ..Appearance::default() }, || {
            close(super::scaled_metrics(false).0, 15.99, "resposta");
            close(super::scaled_metrics(false).1, 1.701, "resposta");
            close(super::scaled_metrics(true).0, 15.99, "balão");
            close(super::scaled_metrics(true).1, 1.575, "balão");
        });
    }

    #[test]
    fn user_bubble_padding_follows_the_text_size() {
        use crate::appearance::{Appearance, with_test_appearance};
        for (text_size, padding) in [(100, (15., 12.)), (123, (19., 14.))] {
            with_test_appearance(Appearance { text_size, ..Appearance::default() }, || {
                assert_eq!(super::user_bubble_padding(), padding, "texto em {text_size}%");
            });
        }
    }

    #[test]
    fn reconcile_group_keys_keeps_capsule_state_across_first_and_full_history_pages() {
        use super::{capsule_look::CapsuleFilter, capture_group_anchors, reconcile_group_keys};
        use crate::conversation::{self, Item};
        use std::collections::{HashMap, HashSet};
        let ev = |id: &str| ChatEvent { kind: "thinking".into(), id: id.into(), text: Some("ok".into()), ..Default::default() };
        let full_events = vec![ev("e1"), ev("e2"), ev("e3"), ev("e4")];
        let full_items = vec![Item::Group {
            id: "g-e1".into(),
            tools: (0..4).map(|call| conversation::Tool { call, result: None }).collect(),
        }];
        let mut expanded: HashSet<String> = ["g-e1".into(), "g-e1#thought-e3".into()].into_iter().collect();
        let mut filters: HashMap<String, CapsuleFilter> = [("g-e1".into(), CapsuleFilter::Actions)].into_iter().collect();
        let mut anchors = HashMap::new();
        capture_group_anchors(&full_items, &full_events, &expanded, &filters, &mut anchors);
        assert_eq!(anchors.get("e4").map(String::as_str), Some("g-e1"));

        // Ao voltar para a conversa, FIRST_PAGE corta o início do grupo (começa em e3, termina em e4).
        let first_events = vec![ev("e3"), ev("e4")];
        let first_items = vec![Item::Group {
            id: "g-e3".into(),
            tools: (0..2).map(|call| conversation::Tool { call, result: None }).collect(),
        }];
        reconcile_group_keys(&first_items, &first_events, &mut expanded, &mut filters, &mut anchors);
        assert!(expanded.contains("g-e3"), "grupo já nasce fechado na primeira página");
        assert!(expanded.contains("g-e3#thought-e3"), "estado individual do pensamento segue migrado");
        assert_eq!(filters.get("g-e3"), Some(&CapsuleFilter::Actions), "aba escolhida volta preservada");

        // Logo depois chega HISTORY_PAGE inteira: volta para g-e1 sem piscar nem perder estado.
        reconcile_group_keys(&full_items, &full_events, &mut expanded, &mut filters, &mut anchors);
        assert!(expanded.contains("g-e1"));
        assert!(expanded.contains("g-e1#thought-e3"));
        assert_eq!(filters.get("g-e1"), Some(&CapsuleFilter::Actions));
    }

    #[test]
    fn post_connect_gate_schedules_once_per_connection_and_cancels_stale_ones() {
        let mut gate = super::PostConnectGate::default();
        assert!(!gate.try_schedule(1));
        gate.arm(1);
        assert!(gate.try_schedule(1));
        assert!(!gate.try_schedule(1), "não agenda duas vezes a mesma conexão");
        assert!(!gate.consume(2), "outra conexão não consome");
        assert!(gate.consume(1));
        assert!(!gate.consume(1), "consome só uma vez");

        // Reconexão rápida cancela o agendamento pendente da conexão anterior.
        gate.arm(2);
        assert!(gate.try_schedule(2));
        gate.arm(3);
        assert!(!gate.consume(2));
        assert!(gate.try_schedule(3));
        gate.cancel();
        assert!(!gate.consume(3));
    }

    #[test]
    fn deferred_session_work_waits_for_side_panel_and_cancels_on_switch() {
        let mut work = super::DeferredSessionWork::default();
        work.arm(10);
        assert!(work.visual_deferred(10));
        // Com painel lateral fechado, o primeiro quadro dispara apenas `sync_visual` e preserva o trabalho do painel.
        assert!(work.try_schedule(10, false));
        assert!(!work.try_schedule(10, false));
        assert_eq!(work.take_frame_work(10, false), (true, false));
        assert!(!work.visual_deferred(10));
        assert!(!work.try_schedule(10, false), "nada mais a rodar enquanto o painel segue fechado");
        // Abrir o painel lateral depois dispara `load_run_state` e `load_project_shortcuts` uma única vez.
        assert!(work.take_side_work(10));
        assert!(!work.take_side_work(10));

        // Com painel lateral aberto, o primeiro quadro dispara visual e painel juntos.
        work.arm(11);
        assert!(work.try_schedule(11, true));
        assert_eq!(work.take_frame_work(11, true), (true, true));
        assert!(!work.take_side_work(11));

        // Troca rápida de sessão descarta o quadro agendado da seleção anterior.
        work.arm(12);
        assert!(work.try_schedule(12, true));
        work.arm(13);
        assert_eq!(work.take_frame_work(12, true), (false, false));
        assert!(work.try_schedule(13, true));
        work.cancel();
        assert_eq!(work.take_frame_work(13, true), (false, false));
    }

    #[test]
    fn typing_fast_path_checks_rope_without_redrawing_unchanged_bottom_state() {
        use gpui_kit::component::input::Rope;
        use super::{rope_is_blank, should_redraw_bottom_on_change, slash_token_open_in_rope};

        assert!(rope_is_blank(&Rope::from("  \n\t ")));
        assert!(!rope_is_blank(&Rope::from("  olá")));

        let plain = Rope::from("digitando uma mensagem comum");
        assert!(!slash_token_open_in_rope(&plain, plain.len()..plain.len(), None));

        let slash = Rope::from("linha 1\n/comp");
        assert!(slash_token_open_in_rope(&slash, slash.len()..slash.len(), None));
        assert!(!slash_token_open_in_rope(&slash, slash.len()..slash.len(), Some("linha 1\n/comp")));
        assert!(slash_token_open_in_rope(&slash, slash.len()..slash.len(), Some("outro")));
        assert!(!slash_token_open_in_rope(&slash, (slash.len() - 2)..slash.len(), None), "seleção não abre /");

        // Digitação contínua (já não-vazio, sem `/`, fora de edição de fila / Central / prévia) não redesenha `Bottom`.
        assert!(!should_redraw_bottom_on_change(false, false, false, false, false, false, false));
        // Transição vazio -> não-vazio e não-vazio -> vazio redesenha para atualizar o botão Enviar/Parar.
        assert!(should_redraw_bottom_on_change(false, false, true, false, false, false, false));
        assert!(should_redraw_bottom_on_change(false, false, false, true, false, false, false));
        // Abrir, digitar ou fechar `/` redesenha.
        assert!(should_redraw_bottom_on_change(false, true, false, false, false, false, false));
        assert!(should_redraw_bottom_on_change(true, true, false, false, false, false, false));
        assert!(should_redraw_bottom_on_change(true, false, false, false, false, false, false));
        // Edição de fila, brilho da Central e prévia da aba seguem redesenhando.
        assert!(should_redraw_bottom_on_change(false, false, false, false, true, false, false));
        assert!(should_redraw_bottom_on_change(false, false, false, false, false, true, false));
        assert!(should_redraw_bottom_on_change(false, false, false, false, false, false, true));
    }

    #[tokio::test]
    async fn local_token_recovery_uses_local_env_token_after_401_on_loopback() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else { break };
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let ok = req.contains("Bearer fresh-local-token");
                let resp = if ok {
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n[]"
                } else {
                    "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}"
                };
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let port = addr.port();
        let url = format!("http://{addr}");
        let stale = crate::api::Api::new(&url, "old-token").unwrap();
        let err_401 = crate::api::Failure { status: Some(401), detail: "unauthorized".into(), code: None, retry_after: None, uncertain: false };
        let err_500 = crate::api::Failure { status: Some(500), detail: "boom".into(), code: None, retry_after: None, uncertain: false };

        // Token local novo aceito na mesma porta da instalação local: recupera sem mostrar erro.
        let recovered = super::try_local_token_recovery(&stale, &url, "old-token", false, &err_401, move || Some((port, "fresh-local-token".into()))).await;
        assert_eq!(recovered.as_ref().map(|(t, s)| (t.as_str(), s.len())), Some(("fresh-local-token", 0)));

        // Outra porta loopback (ex.: túnel SSH para outro servidor) nunca recebe o token da instalação local.
        let other_port = port.wrapping_add(1);
        assert!(super::try_local_token_recovery(&stale, &url, "old-token", false, &err_401, move || Some((other_port, "fresh-local-token".into()))).await.is_none());

        // Token local igual ao recusado não tenta de novo nem entra em loop.
        assert!(super::try_local_token_recovery(&stale, &url, "old-token", false, &err_401, move || Some((port, " old-token ".into()))).await.is_none());

        // Token local também recusado devolve None para cair na tela de erro.
        assert!(super::try_local_token_recovery(&stale, &url, "old-token", false, &err_401, move || Some((port, "still-wrong".into()))).await.is_none());

        // Convite, erro não-auth e endereço não-loopback nunca leem nem enviam o token local.
        assert!(super::try_local_token_recovery(&stale, &url, "old-token", true, &err_401, || panic!("convite não lê token local")).await.is_none());
        assert!(super::try_local_token_recovery(&stale, &url, "old-token", false, &err_500, || panic!("500 não lê token local")).await.is_none());
        let remote_url = format!("http://0.0.0.0:{port}");
        let remote = crate::api::Api::new(&remote_url, "old-token").unwrap();
        assert!(super::try_local_token_recovery(&remote, &remote_url, "old-token", false, &err_401, || panic!("remoto não lê token local")).await.is_none());

        server.abort();
    }
}
