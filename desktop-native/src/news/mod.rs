//! Animações das novidades da atualização: cada uma é desenhada com as mesmas partes do app que ela mostra.

mod video;
pub(crate) use video::{ICON_PLAY, NewsVideo, hosted_media, slot as video_slot};

mod account_order;
mod account_tags;
mod agent_branches;
mod agent_call;
mod agent_number;
mod api_keys;
mod assistant;
mod agy_account;
mod agent_fix;
mod agent_mcps;
mod agy_terms;
mod antigravity;
mod auto_continue;
mod auto_report;
mod bench;
mod bench_duel;
mod bench_request;
mod browser_downloads;
mod browser_popout;
mod presentation;
mod visual_page;
mod browser_use;
mod browser_tabs;
mod central_beta;
mod central_bento;
mod central_composer;
mod central_widgets;
mod claude_notices;
mod cliproxy_wizard;
mod notice_actions;
mod new_coordination;
mod codex_activity;
mod code_comments;
mod compact_idle;
mod compact_limit;
mod computer_steps;
mod context_chips;
mod expanded_top_actions;
mod assistant_board;
mod assistant_engines;
mod composer_history;
mod connect_approval;
mod connect_devices;
mod connect_email;
mod connect_remove_computer;
mod connect_sign_in;
mod company_connect;
mod company_invites_bar;
mod company_photos;
mod pair_access_level;
mod webhooks_connect;
mod conversation_gallery;
mod desktop_tool_look;
mod steps_look;
mod dictation_pill;
mod login_browser;
mod login_expiring;
mod memory_dream;
mod memory_map;
mod private_memory;
mod model_handoff;
mod model_mention;
mod my_messages;
mod music_player;
mod claude_providers;
mod new_chat_menus;
mod new_chat_mode;
mod new_conversation;
mod no_project;
mod new_folder_root;
mod own_assistant;
mod password_vault;
mod placement_suggest;
mod plugins;
mod plugin_float;
mod question_pill;
mod questions_panel;
mod ready_themes;
mod appearance_sections;
mod resource_catalog;
mod proxy_update;
mod adopt_cliproxy;
mod scheduled_tasks;
mod scheduled_hidden;
mod scheduled_machines;
mod scheduled_session;
mod scheduled_webhook;
mod heavy_commands;
mod hide_from_list;
mod group_tags;
mod health_icon;
mod health_machines;
mod image_reveal;
mod linked_children;
mod lettered_answers;
mod limit_switch;
mod machine_move;
mod kimi_permissions;
mod rename_suggestion;
mod row_layout;
mod search_conversations;
mod server_status;
mod session_description;
mod session_ports;
mod session_order;
mod session_tree;
mod sleep_hidden;
mod slack_app;
mod google_app;
mod remote_integrations;
mod speech_pause;
mod voice_orb;
mod voice_providers;
mod speed_choice;
mod session_vault;
mod telemetry_consent;
mod tour;
mod transcription_models;
mod tours_by_area;
mod tree_actions;
mod settings_groups;
mod updates_manual;
mod usage_card_harnesses;
mod tutorial_gallery;
mod visual_card_dismiss;
mod visual_screens;
mod worktree_fresh;
mod reviews;
mod tickets;
mod work_review;
mod whatsapp_readonly;
mod whatsapp_draft;
mod week_limit;
mod costs_renewal;
mod costs_limit;
mod night_mode;
mod window_layout;
mod working_orb;
mod live_line;

use std::{cell::Cell, time::{Duration, Instant}};
use gpui_kit::*;

thread_local! {
    /// O redesenho já marcado: cada render só marca outro se o dele cair antes. Um redesenho vale para todas as
    /// animações da janela, e cada uma marca de novo o seu próximo degrau.
    static NEXT_REPAINT: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Redesenha a janela daqui a `secs`, no próximo degrau do roteiro. Só é marcado enquanto a animação é desenhada:
/// fechou o modal, para.
pub(super) fn repaint_in(secs: f32, window: &mut Window, cx: &mut App) {
    // Margem para o timer não acordar um pouco antes do degrau e desenhar o quadro velho.
    let at = Instant::now() + Duration::from_secs_f32(secs) + Duration::from_millis(5);
    if NEXT_REPAINT.get().is_some_and(|next| next > Instant::now() && next <= at) { return; }
    NEXT_REPAINT.set(Some(at));
    window.spawn(cx, async move |cx| {
        cx.background_executor().timer(at.saturating_duration_since(Instant::now())).await;
        let _ = cx.update(|window, _| window.refresh());
    }).detach();
}

/// Desenha a animação na largura do cartão. `started` é quando o cartão apareceu: o ciclo conta dele.
pub type NewsAnimation = fn(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement;

/// A animação pelo nome do arquivo da novidade (`animacao:`); nome desconhecido = cartão só com texto.
pub fn animation(name: &str) -> Option<NewsAnimation> {
    match name {
        "kimi-permissions" => Some(kimi_permissions::render),
        "limite-semanal" => Some(week_limit::render),
        "custos-desde-renovacao" => Some(costs_renewal::render),
        "custos-limite-contas" => Some(costs_limit::render),
        "historico-compositor" => Some(composer_history::render),
        "computer-steps" => Some(computer_steps::render),
        "assistente-proprio" => Some(own_assistant::render),
        "assistente-motores" => Some(assistant_engines::render),
        "my-messages" => Some(my_messages::render),
        "apresentacao-do-agente" => Some(presentation::render),
        "comparacao-em-pagina" => Some(visual_page::render),
        "navegador-da-sessao" => Some(browser_use::render),
        "codex-atividade" => Some(codex_activity::render),
        "etiquetas-maquina-conta" => Some(account_tags::render),
        "sugestao-de-nome" => Some(rename_suggestion::render),
        "tour-nativo" => Some(tour::render),
        "tours-por-area" => Some(tours_by_area::render),
        "cofre-de-senhas" => Some(password_vault::render),
        "relatorio-automatico" => Some(auto_report::render),
        "pedido-na-sessao" => Some(session_vault::render),
        "login-navegador" => Some(login_browser::render),
        "ocultar-da-lista" => Some(hide_from_list::render),
        "busca-conversas" => Some(search_conversations::render),
        "revelacao-imagem" => Some(image_reveal::render),
        "adormecer-ocultas" => Some(sleep_hidden::render),
        "sem-projeto" => Some(no_project::render),
        "nova-pasta-raiz" => Some(new_folder_root::render),
        "menus-da-conversa-nova" => Some(new_chat_menus::render),
        "modo-da-conversa" => Some(new_chat_mode::render),
        "pilula-do-ditado" => Some(dictation_pill::render),
        "pausar-fala" => Some(speech_pause::render),
        "voz-codex-ou-google" => Some(voice_providers::render),
        "orbe-da-voz" => Some(voice_orb::render),
        "hangar-connect" => Some(connect_approval::render),
        "worktree-atualizada" => Some(worktree_fresh::render),
        "compactar-parada" => Some(compact_idle::render),
        "limite-do-autocompact" => Some(compact_limit::render),
        "plugins-do-claude" => Some(plugins::render),
        "revisoes-pr-mr" => Some(reviews::render),
        "tickets-board" => Some(tickets::render),
        "scheduled-tasks" => Some(scheduled_tasks::render),
        "tarefas-agendadas-ocultas" => Some(scheduled_hidden::render),
        "sessao-da-tarefa-agendada" => Some(scheduled_session::render),
        "tarefa-por-webhook" => Some(scheduled_webhook::render),
        "tarefas-de-todas-as-maquinas" => Some(scheduled_machines::render),
        "settings-groups" => Some(settings_groups::render),
        "atualizacoes-e-manual" => Some(updates_manual::render),
        "tutorial-gallery" => Some(tutorial_gallery::render),
        "estilo-claude-desktop" => Some(desktop_tool_look::render),
        "ramos-subagentes" => Some(agent_branches::render),
        "estilo-etapas" => Some(steps_look::render),
        "sonho-da-memoria" => Some(memory_dream::render),
        "memory-habits" => Some(private_memory::habits),
        "memory-team" => Some(private_memory::team),
        "memory-each-message" => Some(private_memory::each_message),
        "memory-first-prompt" => Some(private_memory::first_prompt),
        "memory-sync" => Some(private_memory::sync),
        "memory-semantic" => Some(private_memory::semantic),
        "private-memory" => Some(private_memory::render),
        "avisos-do-claude" => Some(claude_notices::render),
        "acoes-dos-avisos" => Some(notice_actions::render),
        "tela-de-status" => Some(server_status::render),
        "consertar-com-agente" => Some(agent_fix::render),
        "revisao-do-trabalho" => Some(work_review::render),
        "comentar-linhas" => Some(code_comments::render),
        "seletor-de-modelos" => Some(model_handoff::render),
        "provedores-do-claude" => Some(claude_providers::render),
        "cliproxy-assistente" => Some(cliproxy_wizard::render),
        "velocidade-ultra-fast" => Some(speed_choice::render),
        "atualizar-cliproxy" => Some(proxy_update::render),
        "entregar-cliproxy" => Some(adopt_cliproxy::render),
        "conversa-nova" => Some(new_conversation::render),
        "galeria-da-conversa" => Some(conversation_gallery::render),
        "whatsapp-somente-leitura" => Some(whatsapp_readonly::render),
        "whatsapp-draft" => Some(whatsapp_draft::render),
        "entrar-pelo-connect" => Some(connect_sign_in::render),
        "email-do-connect" => Some(connect_email::render),
        "connect-remover-computador" => Some(connect_remove_computer::render),
        "aparelhos-do-connect" => Some(connect_devices::render),
        "portas-da-sessao" => Some(session_ports::render),
        "antigravity" => Some(antigravity::render),
        "opencode" => Some(antigravity::opencode),
        "termos-antigravity" => Some(agy_terms::render),
        "antigravity-outra-conta" => Some(agy_account::render),
        "contagens-anonimas" => Some(telemetry_consent::render),
        "maquina-sugerida" => Some(placement_suggest::render),
        "comandos-pesados" => Some(heavy_commands::render),
        "continuar-depois-da-queda" => Some(auto_continue::render),
        "skills-mcp" => Some(resource_catalog::render),
        "filhas-ligadas" => Some(linked_children::render),
        "linhas-das-sessoes" => Some(row_layout::render),
        "grupos-cores-etiquetas" => Some(group_tags::render),
        "navegador-abas" => Some(browser_tabs::render),
        "navegador-downloads" => Some(browser_downloads::render),
        "destacar-navegador" => Some(browser_popout::render),
        "descricao-da-sessao" => Some(session_description::render),
        "troca-automatica-agentes" => Some(limit_switch::render),
        "perguntas-no-painel" => Some(questions_panel::render),
        "pergunta-na-pilula" => Some(question_pill::render),
        "letras-clicaveis" => Some(lettered_answers::render),
        "ordem-manual" => Some(session_order::render),
        "arvore-das-sessoes" => Some(session_tree::render),
        "saude-do-hangar" => Some(health_icon::render),
        "saude-outras-maquinas" => Some(health_machines::render),
        "empresa-connect" => Some(company_connect::render),
        "company-invites-bar" => Some(company_invites_bar::render),
        "fotos-da-empresa" => Some(company_photos::render),
        "pair-access-level" => Some(pair_access_level::render),
        "antes-e-depois-da-tela" => Some(visual_screens::render),
        "dispensar-cartao-visual" => Some(visual_card_dismiss::render),
        "cartao-em-chips" => Some(context_chips::render),
        "botoes-da-tela-grande" => Some(expanded_top_actions::render),
        "temas-prontos" => Some(ready_themes::render),
        "appearance-sections" => Some(appearance_sections::render),
        "webhooks-connect" => Some(webhooks_connect::render),
        "mcps-dos-agentes" => Some(agent_mcps::render),
        "slack-um-clique" => Some(slack_app::render),
        "google-um-clique" => Some(google_app::render),
        "integracoes-entre-maquinas" => Some(remote_integrations::render),
        "continuar-em-outra-maquina" | "levar-o-grupo" => Some(machine_move::render),
        "central-beta" => Some(central_beta::render),
        "central-bento" => Some(central_bento::render),
        "central-caixa-de-conversa" => Some(central_composer::render),
        "central-widgets" => Some(central_widgets::render),
        "mapa-da-memoria" => Some(memory_map::render),
        "janela-de-plugin" => Some(plugin_float::render),
        "acoes-arvore-arquivos" => Some(tree_actions::render),
        "api-keys" => Some(api_keys::render),
        "aviso-login-vencendo" => Some(login_expiring::render),
        "assistente" => Some(assistant::render),
        "assistente-do-seu-jeito" => Some(assistant_board::render),
        "numero-de-agente" => Some(agent_number::render),
        "ligacao-do-assistente" => Some(agent_call::render),
        "ordem-das-contas" => Some(account_order::render),
        "usage-card-by-harness" => Some(usage_card_harnesses::render),
        "bancada-de-agentes" => Some(bench::render),
        "duelo-de-layout" => Some(bench_duel::render),
        "fazer-um-pedido" => Some(bench_request::render),
        "nova-coordenacao" => Some(new_coordination::render),
        "modo-noite" => Some(night_mode::render),
        "bolinha-do-trabalho" => Some(working_orb::render),
        "folha-unica" => Some(window_layout::render),
        "linha-ao-vivo" => Some(live_line::render),
        "modelo-com-arroba" => Some(model_mention::render),
        "modelos-transcricao" => Some(transcription_models::render),
        "maquina-principal" => Some(crate::app::main_machine::news::render),
        "apps-de-fora" => Some(crate::app::outside_apps::news::render),
        "player-do-pc" => Some(music_player::render),
        _ => None,
    }
}

/// `HANGAR_NATIVE_PREVIEW=<nome>` (build de debug, `cargo build` em desktop-native): abre a animação num diálogo, para
/// ver e fotografar sem o modal da atualização.
#[cfg(debug_assertions)]
pub fn open_preview(name: String, window: &mut Window, cx: &mut App) {
    use gpui_kit::component::WindowExt;
    let Some(draw) = animation(&name) else { eprintln!("novidades: animação desconhecida: {name}"); return; };
    let started = Instant::now();
    window.open_dialog(cx, move |dialog, window, cx| {
        crate::app::popup::dialog(dialog).w(px(560.)).title(name.clone()).child(draw(started, px(520.), window, cx))
    });
}
