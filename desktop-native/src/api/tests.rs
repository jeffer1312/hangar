use super::*;
// O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
use core::prelude::v1::test;

#[test]
fn media_url_keeps_the_token_out_of_the_url() {
    // Endereço só deste teste: a tabela de rotas é global e outros testes a mudam.
    let api = Api::new("http://stream-test.invalid:8765", "fixture-owner").unwrap();
    let (url, token) = api.media_url("s 1", &Source::Upload("a b.mp4".into())).unwrap();
    assert_eq!(url, "http://stream-test.invalid:8765/api/sessions/s%201/uploads/a%20b.mp4");
    assert_eq!(token, "fixture-owner");
    let (url, _) = api.media_url("s", &Source::Cited("/tmp/v.mov".into())).unwrap();
    assert_eq!(url, "http://stream-test.invalid:8765/api/sessions/s/file?path=%2Ftmp%2Fv.mov");
    assert!(!url.contains("fixture-owner"));
    assert!(api.media_url("s", &Source::Transcript("x".into(), 0)).is_none());
    // O anexo do Assistente é da máquina, não de uma sessão: a rota dele ignora o nome passado.
    let (url, _) = api.media_url("assistant", &Source::Assistant("1-ab.mp4".into())).unwrap();
    assert_eq!(url, "http://stream-test.invalid:8765/api/assistant/uploads/1-ab.mp4");
}

#[test]
fn page_url_keeps_path_and_ticket_over_the_route_to_the_server() {
    let open = "http://127.0.0.1:8765/api/sessions/minha%20sessao/pages/p1?page_ticket=abc";
    let lan = Url::parse("http://192.168.0.7:8765/").unwrap();
    assert_eq!(rebase_page_url(&lan, open).unwrap().as_str(), "http://192.168.0.7:8765/api/sessions/minha%20sessao/pages/p1?page_ticket=abc");
    let prefixed = Url::parse("https://casa.tail.ts.net/hangar/").unwrap();
    assert_eq!(rebase_page_url(&prefixed, open).unwrap().as_str(), "https://casa.tail.ts.net/hangar/api/sessions/minha%20sessao/pages/p1?page_ticket=abc");
    let here = Url::parse("http://127.0.0.1:8765").unwrap();
    assert_eq!(rebase_page_url(&here, open).unwrap().as_str(), open, "desta máquina fica igual");
    assert!(rebase_page_url(&lan, "http://127.0.0.1:8765/api/costs?x=1").is_none(), "só página de sessão");
    assert!(rebase_page_url(&lan, "file:///api/sessions/a/pages/b").is_none());
    assert!(rebase_page_url(&lan, "nao e url").is_none());
    assert_eq!(page_url_problem("http://127.0.0.1:8765/api/costs?x=1"), "path");
    assert_eq!(page_url_problem("file:///api/sessions/a/pages/b"), "scheme");
    assert_eq!(page_url_problem("nao e url"), "unparseable");
}

#[test]
fn media_wait_follows_the_core_contract() {
    let done = json!({"status": "done", "frames": ["/u/f1.jpg", 3, "/u/f2.jpg"], "transcript": "oi"});
    assert_eq!(media_wait(Some(200), Some(&done)), MediaWait::Done(vec!["/u/f1.jpg".into(), "/u/f2.jpg".into()], "oi".into()));
    assert_eq!(media_wait(Some(200), Some(&json!({"status": "done", "frames": ["/u/f1.jpg"]}))), MediaWait::Done(vec!["/u/f1.jpg".into()], String::new()));
    assert_eq!(media_wait(Some(200), Some(&json!({"status": "done", "transcript": "oi"}))), MediaWait::Done(vec![], "oi".into()));
    assert_eq!(media_wait(Some(200), Some(&json!({"status": "done"}))), MediaWait::GiveUp(MediaGap::Empty), "nada extraído é desistência");
    assert_eq!(media_wait(Some(200), Some(&json!({"status": "done", "frames": [], "transcript": "  "}))), MediaWait::GiveUp(MediaGap::Empty));
    assert_eq!(media_wait(Some(200), Some(&json!({"status": "pending"}))), MediaWait::Pending);
    assert_eq!(media_wait(Some(404), Some(&json!({"detail": {"code": "upload_media_unknown"}}))), MediaWait::GiveUp(MediaGap::Unknown), "sem registro: segue só com o vídeo");
    assert_eq!(media_wait(Some(403), None), MediaWait::GiveUp(MediaGap::Refused(403)));
    for retry in [Some(408), Some(429), Some(500), Some(503), None] { assert_eq!(media_wait(retry, None), MediaWait::Retry, "{retry:?}"); }
    assert_eq!(media_wait(Some(200), None), MediaWait::Retry, "corpo ilegível");
    assert_eq!(media_wait(Some(200), Some(&json!({"status": "outro"}))), MediaWait::Retry);
}

#[tokio::test(start_paused = true)]
async fn media_request_outlives_the_overall_deadline_once_it_started() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    // Tarefa bloqueante viva impede o avanço automático do relógio pausado: sem ela, o runtime ocioso à espera do
    // socket pularia para o próximo timer (o prazo do pedido) e o tempo andaria sem o teste mandar.
    let (hold, held) = std::sync::mpsc::channel::<()>();
    let no_auto_advance = tokio::task::spawn_blocking(move || { let _ = held.recv(); });
    let (received, on_received) = tokio::sync::oneshot::channel::<()>();
    let (release, on_release) = tokio::sync::oneshot::channel::<()>();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut stream = BufReader::new(stream);
        let mut request = String::new();
        loop {
            let mut line = String::new();
            assert!(stream.read_line(&mut line).await.unwrap() > 0);
            request.push_str(&line);
            if line == "\r\n" { break; }
        }
        assert!(request.starts_with("GET /api/sessions/fixture/upload-media?id=m1 "), "{request}");
        received.send(()).unwrap();
        // Responde depois do prazo geral, como o servidor que segura o pedido esperando a mídia.
        on_release.await.unwrap();
        let body = r#"{"status":"done","frames":["/u/f1.jpg"],"transcript":"oi"}"#;
        let reply = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        stream.write_all(reply.as_bytes()).await.unwrap();
    });
    let api = super::Api::new(&format!("http://{address}"), "fixture-owner").unwrap();
    let (got, ()) = tokio::join!(
        api.upload_media_within("fixture", "m1", Duration::from_millis(100), Duration::from_secs(5)),
        async {
            on_received.await.unwrap();
            tokio::time::advance(Duration::from_millis(300)).await;
            release.send(()).unwrap();
        },
    );
    assert_eq!(got, Ok((vec!["/u/f1.jpg".to_owned()], "oi".to_owned())));
    server.await.unwrap();
    drop(hold);
    no_auto_advance.await.unwrap();
}

#[test]
fn only_the_old_server_refusal_of_delivery_falls_back_to_the_queue() {
    let old = json!({"detail":[{"type":"extra_forbidden","loc":["body","delivery"],"msg":"Extra inputs are not permitted","input":"conversation"}]});
    assert!(rejects_delivery_field(Some(&old)));
    for other in [
        json!({"detail":[{"type":"missing","loc":["body","text"],"msg":"Field required"}]}),
        json!({"detail":[{"type":"extra_forbidden","loc":["body","jev_task"]}]}),
        json!({"detail":{"code":"erro_corpo_invalido","msg":"x"}}),
        json!({"detail":"Unprocessable Entity"}),
    ] {
        assert!(!rejects_delivery_field(Some(&other)), "{other}");
    }
    assert!(!rejects_delivery_field(None));
}

#[test]
fn delivery_reads_whether_the_server_took_it_into_the_conversation() {
    let queued: Delivery = serde_json::from_value(json!({"ok": true, "delivered": true, "conversation": false})).unwrap();
    assert_eq!(queued.conversation, Some(false));
    let plain: Delivery = serde_json::from_value(json!({"ok": true})).unwrap();
    assert_eq!(plain.conversation, None);
}

#[test]
fn coded_not_found_is_not_needs_rust() {
    let missing = json!({"detail": {"code": "erro_sessao_inexistente", "msg": "x"}});
    assert!(share_refusal(404, &missing).is_none());
    let python = json!({"detail": {"code": "share_needs_rust_server", "msg": "x"}});
    assert!(matches!(share_refusal(404, &python), Some(ShareFailure::NeedsRust)));
    assert!(matches!(share_refusal(405, &json!({"detail": "Method Not Allowed"})), Some(ShareFailure::NeedsRust)));
}

#[test]
fn same_credential_needs_address_and_token() {
    let api = Api::new("http://127.0.0.1:8765", "fixture-a").unwrap();
    assert!(api.same_credential(&Api::new("http://127.0.0.1:8765/", " fixture-a ").unwrap()));
    assert!(!api.same_credential(&Api::new("http://127.0.0.1:8765", "fixture-b").unwrap()));
    assert!(!api.same_credential(&Api::new("http://127.0.0.2:8765", "fixture-a").unwrap()));
}

#[test]
fn music_rides_only_on_the_list_stream_of_this_machine() {
    let here = Api::new("http://127.0.0.1:18771", "fixture-a").unwrap();
    let there = Api::new("http://10.9.8.7:18771", "fixture-a").unwrap();
    assert_eq!(here.stream_url(None, "", true).query(), Some("music=1"));
    assert_eq!(here.stream_url(None, "", false).query(), None, "player desligado não liga a leitura no servidor");
    assert_eq!(there.stream_url(None, "", true).query(), None);
    assert!(!here.stream_url(Some("s"), "", true).query().unwrap_or_default().contains("music"), "o stream da conversa não liga o player");
}

#[test]
fn pair_accept_without_level_is_view() {
    let old: PairAccepted = serde_json::from_value(json!({"ok": true, "alias": "a", "owner": "Ana", "session": "Y"})).unwrap();
    assert_eq!(old.level, PairLevel::View);
    let new: PairAccepted = serde_json::from_value(json!({"alias": "a", "owner": "Ana", "session": "Y", "level": "full"})).unwrap();
    assert_eq!((new.level, new.level.wire()), (PairLevel::Full, "full"));
}

#[test]
fn dictation_client_defaults_to_no_organization_without_loading_any_model() {
    let api = Api::new("http://127.0.0.1:8765", "fixture-owner").unwrap();
    let url = api.transcribe_url(Some("destination"), None, true, Some("briefing"));
    let query: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
    assert_eq!(query.get("organization_mode").map(String::as_str), Some("none"));
    assert_eq!(query.get("limpar").map(String::as_str), Some("0"));
    assert!(!query.contains_key("estilo"));
    assert!(!query.contains_key("organization_model"));
}

#[test]
fn update_channel_errors_translate_with_branch_parameter() {
    let message = failure_detail(Some(json!({"detail": {"code": "update_channel_missing",
        "params": {"branch": "test/channel"}, "msg": "server fallback"}})), 400);
    assert!(message.contains("test/channel"), "{message}");
    assert!(!message.contains("{branch}"));
    assert_ne!(message, "server fallback");
}

#[test]
fn file_page_refusals_use_the_app_sentence() {
    for code in ["file_page_too_large", "file_page_not_utf8", "file_page_not_html", "file_page_empty"] {
        let message = failure_detail(Some(json!({"detail": {"code": code, "params": {}, "msg": "pt cru"}})), 413);
        assert_eq!(message, crate::i18n::tr_shared(code, &[]), "{code}");
        assert_ne!(message, code, "{code} sem frase em messages/*.json");
    }
}

#[test]
fn refused_memory_export_names_the_note_in_the_app_sentence() {
    for english in [false, true] {
        crate::i18n::english_in_this_thread(english);
        let message = failure_detail(Some(json!({"detail": {"code": "memory_note_unreadable",
            "params": {"note": "notes/fila"}, "msg": "texto do servidor"}})), 409);
        assert_eq!(message, crate::i18n::tr_shared("memory_note_unreadable", &[("note", "notes/fila")]));
        assert!(message.contains("notes/fila"), "{message}");
        assert_ne!(message, "texto do servidor");
    }
}

#[test]
fn slash_command_refused_with_queued_messages_has_its_own_sentence() {
    let waiting = failure_detail(Some(json!({"detail": {"code": "erro_comando_nao_executado", "msg": "pt cru",
        "params": {"comando": "/clear", "motivo": "queue_waiting"}}})), 400);
    assert_eq!(waiting, crate::i18n::tr_shared("command_refused_queue_waiting", &[]));
    let other = failure_detail(Some(json!({"detail": {"code": "erro_comando_nao_executado", "msg": "pt cru",
        "params": {"comando": "/help", "motivo": "keyboard_loan"}}})), 400);
    assert!(other.contains("/help") && other.contains("keyboard_loan") && !other.contains("{comando}"), "{other}");
}

#[test]
fn subagent_message_refusals_translate_by_code_with_the_reason() {
    for code in ["erro_subagente_mensagem_sem_terminal", "erro_subagente_mensagem_sem_plugin", "erro_subagente_inexistente",
        "erro_subagente_mensagem_sem_resposta"] {
        let message = failure_detail(Some(json!({"detail": {"code": code}})), 409);
        assert_eq!(message, crate::i18n::tr_web(code, &Default::default()).unwrap());
    }
    let refused = failure_detail(Some(json!({"detail": {"code": "erro_subagente_mensagem_recusada", "reason": "agente ocupado"}})), 409);
    assert!(refused.contains("agente ocupado") && !refused.contains("{reason}"), "{refused}");
    let nested = failure_detail(Some(json!({"detail": {"code": "erro_subagente_mensagem_recusada", "params": {"reason": "x1"}}})), 409);
    assert!(nested.contains("x1"), "{nested}");
}

#[test]
fn costs_failure_shows_the_translated_reason_with_its_code() {
    let message = failure_detail(Some(json!({"ok": false, "error_code": "costs_no_disk", "message": "índice de custos indisponível",
        "detail": {"code": "costs_no_disk", "params": {"motivo": "índice de custos indisponível"},
            "msg": "índice de custos indisponível — costs_no_disk"}})), 503);
    assert_eq!(message, crate::i18n::tr_web("costs_no_disk", &Default::default()).unwrap());
    assert!(message.contains("(costs_no_disk)"), "{message}");
    let info = failure_detail(Some(json!({"detail": {"code": "internal_info", "params": {}, "msg": "x — internal_info"}})), 503);
    assert_eq!(info, crate::i18n::tr_web("history_internal_info", &Default::default()).unwrap());
}

#[test]
fn group_errors_use_the_shared_phrase_with_lists_joined() {
    for code in ["groups_need_rust_server", "erro_grupo_peer_nao_registrado", "erro_grupo_fusao_entre_donos", "erro_contrato_mudou", "erro_link_remoto"] {
        let message = failure_detail(Some(json!({"detail": {"code": code, "params": {"servidor": "casa"}, "msg": "frase fixa do servidor"}})), 409);
        assert_ne!(message, "frase fixa do servidor", "{code}");
        assert!(!message.contains('{'), "{code}: {message}");
    }
    let warning = json!({"code": "erro_grupo_membro_nao_confirmado", "params": {"membros": ["casa::a", "casa::b"]}, "msg": "x"});
    let text = group_text(&warning).unwrap();
    assert!(text.contains("casa::a; casa::b"), "{text}");
}

#[test]
fn pairing_and_session_group_errors_use_the_phrase_of_the_ui_language() {
    crate::i18n::english_in_this_thread(true);
    let detail = |code: &str| failure_detail(Some(json!({"detail": {"code": code, "params": {}, "msg": "frase fixa do servidor"}})), 409);
    assert_eq!(detail("erro_sessao_sem_grupo"), "session is not in a group");
    // Etiqueta do grupo: as recusas da rota nova em frase, nunca o `msg` do servidor.
    for code in ["erro_sem_grupo", "erro_grupo_cor_invalida", "erro_grupo_etiqueta_invalida", "erro_grupo_dono_antigo"] {
        let text = detail(code);
        assert!(text != "frase fixa do servidor" && !text.starts_with("erro_") && !text.contains('{'), "{code}: {text}");
    }
    for code in ["erro_pareamento_desfeito", "erro_sessao_nao_pareada", "erro_peer_nao_avisado", "erro_group_message_tempestade"] {
        assert_ne!(detail(code), "frase fixa do servidor", "{code}");
    }
}

#[test]
fn night_errors_use_the_phrase_of_the_code() {
    for code in ["erro_night_invalid", "erro_night_hour_invalid", "erro_night_guard_failed", "erro_night_closing", "erro_night_unavailable", "erro_night_item_missing",
        "erro_night_session_gone"] {
        let text = failure_detail(Some(json!({"detail": {"code": code, "params": {}, "msg": "frase fixa do servidor"}})), 409);
        assert!(text != "frase fixa do servidor" && !text.contains("night_"), "{code}: {text}");
    }
}

#[test]
fn plugin_errors_use_the_phrase_of_the_code_with_the_cli_message() {
    crate::i18n::english_in_this_thread(false);
    let detail = |code: &str, params: Value| failure_detail(Some(json!({"detail": {"code": code, "params": params, "msg": "msg cru"}})), 409);
    assert_eq!(detail("plugins_busy", json!({})), "Outra mudança de plugins está rodando. Espere ela terminar.");
    assert_eq!(detail("plugins_cli_failed", json!({"message": "boom"})), "O Claude Code recusou a operação: boom");
    assert_eq!(detail("plugins_cli_failed", json!({})), "O Claude Code recusou a operação.");
}

#[test]
fn close_warning_translates_each_nested_reason_and_keeps_unknown_text() {
    let need = crate::i18n::tr_web("groups_need_rust_server", &Default::default()).unwrap();
    let warning = json!({"code": "erro_pareamento_saida_falhou", "msg": "aviso de saída falhou: s1: texto cru", "params": {"avisos": [
        {"sessao": "s1", "erro": {"code": "groups_need_rust_server", "params": {}, "msg": "texto cru"}},
        {"sessao": "s2", "erro": {"code": "codigo_sem_frase", "params": {}, "msg": "motivo do servidor"}}]}});
    let text = warning_text(&warning);
    assert!(text.contains(&format!("s1: {need}")), "{text}");
    assert!(text.contains("s2: motivo do servidor") && !text.contains("texto cru"), "{text}");
    assert_eq!(warning_text(&json!({"code": "codigo_sem_frase", "msg": "cru"})), "cru");
}

#[test]
fn interaction_errors_use_the_shared_phrase_not_the_server_message() {
    for code in ["erro_interacao_sem_identidade", "erro_interacao_desatualizada", "erro_interacao_indisponivel",
        "erro_parar_so_claude", "erro_parar_plugin_antigo", "erro_parar_sem_plugin"] {
        let message = failure_detail(Some(json!({"detail": {"code": code, "params": {}, "msg": "frase fixa do servidor"}})), 409);
        assert_eq!(message, crate::i18n::tr_web(code, &Default::default()).unwrap(), "{code}");
    }
}

#[test]
fn backend_error_detail_keeps_string_and_object_messages() {
    assert_eq!(failure_detail(Some(json!({"detail": "plain rejection"})), 400), "plain rejection");
    assert_eq!(failure_detail(Some(json!({"detail": {"code": "turn_missing", "params": {}, "msg": "Nenhum turno ativo"}})), 409), "Nenhum turno ativo");
    assert_eq!(failure_detail(Some(json!({"detail": {"code": "turn_missing", "params": {}}})), 409), "turn_missing");
    assert_eq!(failure_detail(Some(json!({"detail": [{"msg": "at most 40 characters"}]})), 422), "at most 40 characters");
    for code in ["session_transfer_source_changed", "session_transfer_restore_failed"] {
        assert_eq!(failure_detail(Some(json!({"detail": {"code":code, "msg":"backend reason", "params":{}}})), 409),
            format!("{code}: backend reason"));
        assert_eq!(failure_detail(Some(json!({"detail": {"code":code, "params":{}}})), 409), code);
    }
    // Atalhos do projeto: a frase traduzida pelo código leva o motivo do backend, de `params.detalhe` ou do `msg`.
    let pasta = failure_detail(Some(json!({"detail": {"code": "erro_shortcut_pasta", "params": {"detalhe": "pasta nao existe: /x"}, "msg": "pasta nao existe: /x"}})), 400);
    assert!(pasta != "pasta nao existe: /x" && pasta.contains("pasta nao existe: /x"), "{pasta}");
    let items = failure_detail(Some(json!({"detail": {"code": "erro_project_shortcuts", "params": {}, "msg": "item 1 (shell) com pasta vazia"}})), 400);
    assert!(items != "item 1 (shell) com pasta vazia" && items.contains("item 1 (shell) com pasta vazia"), "{items}");
}

#[test]
fn transfer_refusals_show_specific_localized_reasons_without_private_message() {
    for (code, pt, en) in [
        ("session_transfer_context_budget_exceeded", "não cabe na capacidade", "does not fit"),
        ("session_transfer_model_capacity_unknown", "confirmar a capacidade", "capacity could not be verified"),
        ("session_transfer_model_media_unsupported", "não aceita as imagens", "does not support the images"),
        ("session_transfer_codex_version_unsupported", "versão instalada", "installed Codex version"),
        ("session_transfer_login_required", "Entre na conta", "Sign in"),
        ("session_transfer_account_full", "sem cota", "no quota"),
        ("session_transfer_invalid_model_choice", "catálogo", "catalog"),
        ("session_transfer_queue_pending", "mensagens na fila", "Messages are queued"),
        ("session_transfer_source_busy", "permissão pendente", "pending question or approval"),
        ("session_transfer_busy", "trocando de agente", "switching agents"),
        ("session_transfer_resume_unsupported", "transferência", "transfer"),
    ] {
        let text = failure_detail(Some(json!({"detail": {"code": code,
            "msg": "private-payload", "params": {"model": "chosen", "estimated": 123, "limit": 100}}})), 409);
        assert!(text.contains(pt) || text.contains(en), "{code}: {text}");
        assert!(!text.contains("private-payload") && !text.contains(code));
        for (source, expected) in [(include_str!("../../../messages/pt.json"), pt), (include_str!("../../../messages/en.json"), en)] {
            let catalog: Value = serde_json::from_str(source).unwrap();
            assert!(catalog[code].as_str().unwrap().contains(expected));
        }
    }
    let detailed = failure_detail(Some(json!({"detail": {"code": "session_transfer_context_budget_exceeded",
        "msg": "private-payload", "params": {"estimated": 512_000, "limit": 450_000}}})), 409);
    assert!(detailed.contains("512k") && detailed.contains("450k"), "{detailed}");
    let plain = failure_detail(Some(json!({"detail": {"code": "session_transfer_context_budget_exceeded",
        "msg": "private-payload", "params": {}}})), 409);
    assert!(!plain.contains("{estimated}") && !plain.contains("{limit}"), "{plain}");
}

#[test]
fn session_open_and_lifecycle_refusals_use_the_web_sentence() {
    for code in ["codex_terminal_starting", "runtime_unhealthy", "erro_conta_criadora", "erro_criadora_ilegivel",
        "erro_modo_padrao_ilegivel", "erro_cliproxy_conta", "session_patch_stale", "lifecycle_busy", "heal_not_needed",
        "relaunch_policy_forbids_bypass", "lifecycle_kill", "relaunch_ipc", "heal_backoff"] {
        let text = failure_detail(Some(json!({"detail": {"code": code, "params": {}, "msg": "texto-do-servidor"}})), 409);
        assert!(text != "texto-do-servidor" && text != code, "{code}: {text}");
    }
    let text = failure_detail(Some(json!({"detail": {"code": "erro_codex_escolha_invalida", "params": {"erro": "xhigh"}, "msg": "x"}})), 422);
    assert!(text != "x" && text.contains("xhigh"), "{text}");
    let text = failure_detail(Some(json!({"detail": {"code": "erro_cwd_inexistente", "params": {"cwd": "/sumiu"}, "msg": "x"}})), 400);
    assert!(text != "x" && text.contains("/sumiu"), "{text}");
}

#[test]
fn opencode_refusals_use_the_web_sentence_and_keep_the_reason_of_the_service() {
    let detail = |code: &str| failure_detail(Some(json!({"detail": {"code": code, "params": {}, "msg": "texto-do-servidor"}})), 409);
    for code in ["opencode_missing", "opencode_old_version", "opencode_service_old", "opencode_service_in_session", "opencode_conversation_gone",
        "opencode_stop_failed", "opencode_offline", "opencode_answer_invalid", "opencode_model_invalid", "opencode_unsupported",
        "opencode_sidecar_unreadable", "opencode_entry_conflict", "opencode_not_ready", "erro_rota_so_opencode"] {
        assert!(!detail(code).contains("texto-do-servidor") && detail(code) != code, "{code}");
    }
    for code in ["opencode_service_failed", "opencode_service_refused", "opencode_conversation_failed", "opencode_provider_refused"] {
        assert!(detail(code).ends_with("texto-do-servidor") && detail(code) != "texto-do-servidor", "{code}");
    }
}

#[test]
fn claude_life_change_refusals_use_the_web_sentence() {
    for code in ["erro_troca_modo", "erro_recarregar", "erro_retomar", "erro_recarregar_sem_terminal"] {
        let text = failure_detail(Some(json!({"detail": {"code": code, "params": {"erro": "pane sumiu (lifecycle_kill)"}, "msg": "x"}})), 409);
        assert!(text != "x" && text.contains("pane sumiu (lifecycle_kill)"), "{code}: {text}");
    }
}

#[test]
fn resume_refusals_use_the_web_sentence() {
    let text = failure_detail(Some(json!({"detail": {"code": "erro_resume_so_claude", "params": {"provider": "pi"}, "msg": "x"}})), 409);
    assert!(text != "x" && text.contains("pi") && text.contains("Claude"), "{text}");
    let text = failure_detail(Some(json!({"detail": {"code": "erro_resume_sem_claude", "params": {}, "msg": "x"}})), 409);
    assert!(text != "x" && !text.contains("erro_resume_sem_claude"), "{text}");
    let text = failure_detail(Some(json!({"detail": {"code": "erro_session_id_invalido", "params": {}, "msg": "session_id invalido"}})), 422);
    assert!(text != "session_id invalido" && !text.contains("erro_session_id_invalido"), "{text}");
}

#[test]
fn mod_press_refusals_use_the_web_sentence() {
    let text = failure_detail(Some(json!({"detail": {"code": "erro_mod_botao_ambiguo", "params": {"rotulo": "fechar"}, "msg": "x"}})), 409);
    assert!(text != "erro_mod_botao_ambiguo" && text.contains("fechar"), "{text}");
}

#[test]
fn the_envelope_code_goes_into_the_failure() {
    let guard = json!({"ok": false, "detail": {"code": "erro_mod_guarda_indisponivel", "params": {"motivo": "x"}, "msg": "x"}});
    assert_eq!(envelope_code(Some(&guard)).as_deref(), Some("erro_mod_guarda_indisponivel"));
    assert_eq!(envelope_code(Some(&json!({"code": "api_key_rejected", "detail": "texto"}))).as_deref(), Some("api_key_rejected"));
    assert_eq!(envelope_code(Some(&json!({"detail": "texto"}))), None);
    assert_eq!(envelope_code(Some(&json!({"detail": [{"msg": "campo"}]}))), None);
    assert_eq!(envelope_code(None), None);
}

#[test]
fn new_mod_refusals_use_the_web_sentence() {
    for code in ["erro_mod_sem_digitacao", "erro_mod_desenho_vencido", "erro_mod_dialogo_aberto",
        "erro_mod_rascunho_no_prompt", "erro_mod_painel_nao_alcancavel", "erro_mod_fechar_recusado",
        "erro_mod_guarda_indisponivel", "erro_mod_painel_inexistente", "erro_mod_convidado"] {
        let text = failure_detail(Some(json!({"detail": {"code": code, "params": {}, "msg": "texto-do-servidor"}})), 409);
        assert!(text != code && text != "texto-do-servidor", "{code}: {text}");
    }
}

#[test]
fn external_pair_errors_use_the_web_sentence_with_the_refusal_detail() {
    let refused = failure_detail(Some(json!({"detail": {"code": "erro_par_recusado", "params": {"detalhe": "convite vencido"}, "msg": "x"}})), 400);
    assert!(refused != "erro_par_recusado" && refused.contains("convite vencido"), "{refused}");
    let down = failure_detail(Some(json!({"detail": {"code": "erro_par_fora_do_ar", "params": {}, "msg": "raw"}})), 502);
    assert!(down != "raw" && down != "erro_par_fora_do_ar", "{down}");
}

#[test]
fn share_prerequisite_is_read_from_the_409_body() {
    let body = json!({"detail": {"code": "erro_compartilhar_pre_requisito", "msg": "x",
        "params": {"missing": ["operator", "funnel"], "fix": "sudo tailscale set --operator=$USER"}}});
    assert_eq!(share_blocked(&body), Some(SharePrereqs { missing: vec!["operator".into(), "funnel".into()],
        fix: "sudo tailscale set --operator=$USER".into(), enable_url: None }));
    let empty = json!({"detail": {"code": "erro_compartilhar_pre_requisito", "params": {"missing": [], "fix": "https://login.tailscale.com/admin"}}});
    assert_eq!(share_blocked(&empty), Some(SharePrereqs { fix: "https://login.tailscale.com/admin".into(), ..Default::default() }));
    let funnel = json!({"detail": {"code": "erro_compartilhar_pre_requisito",
        "params": {"missing": ["funnel"], "fix": "libere", "enable_url": "https://login.tailscale.com/f/funnel?node=n1"}}});
    assert_eq!(share_blocked(&funnel).and_then(|p| p.enable_url).as_deref(), Some("https://login.tailscale.com/f/funnel?node=n1"));
    for bad in [json!("javascript:alert(1)"), json!("https://login.tailscale.com.evil.io/f"), json!(7)] {
        let body = json!({"detail": {"code": "erro_compartilhar_pre_requisito", "params": {"missing": ["funnel"], "fix": "libere", "enable_url": bad}}});
        let prereqs = share_blocked(&body).expect("still a prerequisite");
        assert_eq!((prereqs.missing, prereqs.enable_url), (vec!["funnel".to_owned()], None));
    }
    let direct: SharePrereqs = serde_json::from_value(json!({"missing": ["funnel"], "enable_url": "javascript:alert(1)"})).unwrap();
    assert_eq!(direct.enable_url, None);
    assert_eq!(share_blocked(&json!({"detail": {"code": "erro_outro", "params": {"missing": ["a"], "fix": "b"}}})), None);
    assert_eq!(share_blocked(&json!({"detail": "texto"})), None);
}

#[test]
fn guest_out_of_scope_keeps_its_code() {
    let body = json!({"detail": {"code": "erro_fora_do_convite", "params": {}, "msg": "fora da sessao compartilhada"}});
    assert_eq!(failure_detail(Some(body), 403), "erro_fora_do_convite");
}

#[test]
fn file_errors_keep_the_reason_but_search_keeps_its_message() {
    for (status, code) in [(409, "erro_arq_mudou_no_disco"), (409, "erro_arq_em_uso"),
        (409, "erro_arq_sumiu"), (409, "erro_arq_escrita_falhou"),
        (413, "erro_arq_grande_demais"), (415, "erro_arq_binario"), (403, "erro_arq_area_do_git")] {
        assert_eq!(failure_detail(Some(json!({"detail": {"code": code, "params": {"msg": "fixed"}, "msg": "fixed"}})), status), code);
    }
    assert_eq!(failure_detail(Some(json!({"detail": {"code": "erro_arq_busca_falhou",
        "params": {"msg": "search failed"}, "msg": "search failed"}})), 500), "search failed");
}

#[test]
fn saved_audio_is_transcribed_by_name_and_fresh_audio_carries_no_name() {
    let api = Api::new("http://127.0.0.1:8765", "t").unwrap();
    let options=DictationOptions{mode:"external_api".into(),rust_capable:true,..Default::default()};
    let url = api.transcribe_url_with_options(Some("minha sessão"), Some("ditado 1.wav"), true, Some("prosa"),&options);
    assert!(url.path().ends_with("/api/sessions/minha%20sess%C3%A3o/transcribe"), "{url}");
    let query: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    assert_eq!(query, [("limpar".to_owned(), "1".to_owned()), ("organization_mode".to_owned(),"external_api".to_owned()),("include_recent_messages".to_owned(),"false".to_owned()),("estilo".to_owned(), "prosa".to_owned()),
        ("arquivo".to_owned(), "ditado 1.wav".to_owned())]);
    let absolute = api.transcribe_url(Some("s"), Some("/home/u/.hangar/uploads/p-1a/s1/ditado.wav"), false, None);
    assert_eq!(absolute.query_pairs().find(|(k, _)| k == "arquivo").map(|(_, v)| v.into_owned()).as_deref(),
        Some("/home/u/.hangar/uploads/p-1a/s1/ditado.wav"), "o caminho absoluto vai inteiro, para valer depois do /clear");
    let fresh = api.transcribe_url(Some("s"), None, false, Some("prosa"));
    assert_eq!(fresh.query(), Some("limpar=0"), "sem limpar o estilo não vai, e áudio novo não leva nome");
}

#[tokio::test]
async fn oauth_callback_request_asks_for_json() {
    let (address, server) = post_server(input_reply("200 OK", r#"{"ok":true}"#)).await;
    let api = Api::new(&address, "fixture-owner").unwrap();
    let reply = api.server_send_query(Method::GET, &["integrations", "oauth", "callback"], &[("state", "s")], None, 5).await.unwrap();
    assert_eq!(reply, json!({"ok": true}));
    let (head, _) = server.await.unwrap();
    assert!(head.starts_with("GET /api/integrations/oauth/callback?state=s "), "{head}");
    assert!(head.to_ascii_lowercase().contains("accept: application/json\r\n"), "{head}");
}

#[tokio::test]
async fn review_regression_reader_asset_keeps_root_and_citation_scopes_separate_from_external_auth() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        for scope in ["root", "cited", "remote"] {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(stream);
            let mut request = String::new();
            loop {
                let mut line = String::new();
                assert!(stream.read_line(&mut line).await.unwrap() > 0);
                request.push_str(&line);
                if line == "\r\n" { break; }
            }
            let uri = request.lines().next().unwrap().split_whitespace().nth(1).unwrap();
            let url = url::Url::parse(&format!("http://fixture{uri}")).unwrap();
            let authenticated = request.lines().any(|line| line.eq_ignore_ascii_case("authorization: Bearer fixture-owner"));
            assert_eq!(authenticated, scope != "remote");
            if scope != "remote" {
                assert_eq!(url.path(), "/api/sessions/fixture/file");
                assert_eq!(url.query_pairs().find(|(key, _)| key == "path").map(|(_, value)| value.into_owned()).as_deref(), Some("docs/assets/example.png"));
                assert_eq!(url.query_pairs().find(|(key, _)| key == "root").map(|(_, value)| value.into_owned()).as_deref(), (scope == "root").then_some("1"));
            }
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nPNG\0").await.unwrap();
        }
    });
    let api = super::Api::new(&format!("http://{address}"), "fixture-owner").unwrap();
    for source in [super::Source::Workspace("docs/assets/example.png".into()), super::Source::Cited("docs/assets/example.png".into()), super::Source::Remote(format!("http://{address}/external.png"))] {
        assert_eq!(api.fetch("fixture", &source).await.unwrap(), b"PNG\0");
    }
    server.await.unwrap();
}

#[tokio::test]
async fn download_lands_on_disk_through_the_part_and_a_cut_body_leaves_nothing() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        for whole in [true, false] {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(stream);
            let mut request = String::new();
            loop {
                let mut line = String::new();
                assert!(stream.read_line(&mut line).await.unwrap() > 0);
                request.push_str(&line);
                if line == "\r\n" { break; }
            }
            // O token vai só no cabeçalho, nunca na URL.
            assert!(request.lines().any(|line| line.eq_ignore_ascii_case("authorization: Bearer fixture-owner")));
            assert!(!request.lines().next().unwrap().contains("fixture-owner"));
            let reply: &[u8] = if whole { b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\nhello world" }
                else { b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\nhell" };
            stream.write_all(reply).await.unwrap();
        }
    });
    let dir = std::env::temp_dir().join(format!("hangar-api-download-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let api = super::Api::new(&format!("http://{address}"), "fixture-owner").unwrap();
    let source = super::Source::Upload("relatorio.pdf".into());
    let mut seen = Vec::new();
    let target = dir.join("relatorio.pdf");
    let saved = api.download("fixture", &source, target.clone(), |done, total| seen.push((done, total))).await.unwrap();
    assert_eq!(saved.as_deref(), Some(target.as_path()));
    assert_eq!(std::fs::read(&target).unwrap(), b"hello world");
    // Nenhum `.part` sobra, nem do inteiro nem do cortado.
    let left = || std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect::<Vec<_>>();
    assert_eq!(left(), ["relatorio.pdf"]);
    assert_eq!(seen.last(), Some(&(11, Some(11))));
    let cut = dir.join("cortado.pdf");
    assert!(api.download("fixture", &source, cut.clone(), |_, _| {}).await.is_err());
    assert_eq!(left(), ["relatorio.pdf"]);
    server.await.unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn saved_dictation_transports_the_frozen_options_and_preserves_raw_failures() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    for mode in ["external_api", "harness"] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let response = json!({"text":"  confirme o ditado salvo  ", "raw":"  confirme o ditado salvo  ",
            "estilo_aplicado":"cru", "organization_mode":mode,
            "organization_code":"dictation_model_unavailable", "aviso":"Modelo indisponível; a transcrição foi preservada."});
        let body = response.to_string();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(stream);
            let mut request = String::new();
            loop {
                let mut line = String::new();
                assert!(stream.read_line(&mut line).await.unwrap() > 0);
                request.push_str(&line);
                if line == "\r\n" { break; }
            }
            let uri = request.lines().next().unwrap().split_whitespace().nth(1).unwrap();
            assert!(request.starts_with("POST "));
            let url = Url::parse(&format!("http://{address}{uri}")).unwrap();
            let query: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
            assert_eq!(url.path(), "/api/sessions/destination/transcribe");
            for (key, value) in [("arquivo", "saved-dictation.wav"), ("limpar", "1"),
                ("organization_mode", mode), ("estilo", "briefing"),
                ("generation", "k:frozen"),
                ("organization_account", "fixture-account"), ("include_recent_messages", "true")] {
                assert_eq!(query.get(key).map(String::as_str), Some(value));
            }
            assert_eq!(query.get("organization_model").map(String::as_str), if mode == "harness" { Some("organization-model") } else { None });
            assert!(request.to_ascii_lowercase().contains("authorization: bearer fixture-token\r\n"));
            let length = request.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:").map(|length| length.trim().parse::<usize>().unwrap())).unwrap_or(0);
            assert_eq!(length, 0, "áudio salvo não pode ser reenviado");
            assert!(!request.to_ascii_lowercase().contains("transfer-encoding:"));
            stream.get_mut().write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
        });
        let api = Api::new(&format!("http://{address}"), "fixture-token").unwrap();
        let options = DictationOptions { mode:mode.into(), model:(mode == "harness").then(|| "organization-model".into()),
            generation:Some("k:frozen".into()), account:Some("fixture-account".into()),
            rust_capable:true, include_recent_messages:true };
        let result = api.dictate_saved("destination", "saved-dictation.wav", Some("briefing"), &options).await.unwrap();
        server.await.unwrap();
        assert_eq!(result, response, "a falha da organização conserva o cru e sua causa");
    }
}

#[tokio::test]
async fn queue_panel_actions_send_method_path_and_body_of_the_owner_routes() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let mut seen = Vec::new();
        for _ in 0..4 {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(stream);
            let mut head = String::new();
            loop {
                let mut line = String::new();
                assert!(stream.read_line(&mut line).await.unwrap() > 0);
                head.push_str(&line);
                if line == "\r\n" { break; }
            }
            assert!(head.to_ascii_lowercase().contains("authorization: bearer fixture-token\r\n"));
            let length = head.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:").map(|n| n.trim().parse::<usize>().unwrap())).unwrap_or(0);
            let mut body = vec![0; length];
            stream.read_exact(&mut body).await.unwrap();
            let line = head.lines().next().unwrap().to_owned();
            let body = (!body.is_empty()).then(|| serde_json::from_slice::<Value>(&body).unwrap());
            seen.push((line.split_whitespace().take(2).collect::<Vec<_>>().join(" "), body));
            let reply = r#"{"ok":true,"steered":true}"#;
            stream.get_mut().write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).as_bytes()).await.unwrap();
        }
        seen
    });
    let api = Api::new(&format!("http://{address}"), "fixture-token").unwrap();
    use crate::interaction::Action;
    for action in [Action::QueueEdit("e 1".into(), "novo".into()), Action::QueueCancel("e 1".into()), Action::QueueSteer("e 1".into()),
        Action::QueueReorder("e 1".into(), None)] {
        let reply = api.request("a b", action.method(), &action.path(), action.query(), action.queue_body(), action.seconds()).await.unwrap();
        assert_eq!(reply["steered"], true);
    }
    assert_eq!(server.await.unwrap(), vec![
        ("PATCH /api/sessions/a%20b/queue/e%201".to_owned(), Some(json!({"text": "novo"}))),
        ("DELETE /api/sessions/a%20b/queue/e%201?only_waiting=true".to_owned(), None),
        ("POST /api/sessions/a%20b/queue/e%201/steer".to_owned(), None),
        ("POST /api/sessions/a%20b/queue/reorder".to_owned(), Some(json!({"id": "e 1", "before_id": null}))),
    ]);
}

/// A recusa de conta em uso com a lista vira o que perguntar; sem lista (servidor antigo) ou vazia, erro comum.
#[test]
fn account_in_use_refusal_carries_its_holders() {
    let held = json!({"detail": {"code": "erro_processos_usam_conta", "msg": "x", "params": {"pids": [1572, 42180],
        "sessoes": ["web"], "processos": [{"pid": 1572, "nome": "claude.exe", "sessao": null}, {"pid": 42180, "nome": null, "sessao": "term-login-1"}]}}});
    assert_eq!(account_holders(&held), Some(AccountHolders { sessions: vec!["web".into()], processes: vec![
        HeldProcess { pid: 1572, name: Some("claude.exe".into()), session: None },
        HeldProcess { pid: 42180, name: None, session: Some("term-login-1".into()) }] }));
    let old = json!({"detail": {"code": "erro_sessao_usa_conta", "msg": "x", "params": {"nome": "web"}}});
    assert_eq!(account_holders(&old), None);
    let empty = json!({"detail": {"code": "erro_sessao_usa_conta", "params": {"sessoes": [], "processos": []}}});
    assert_eq!(account_holders(&empty), None);
    let other = json!({"detail": {"code": "erro_conta_cheia", "params": {"sessoes": ["web"]}}});
    assert_eq!(account_holders(&other), None);
}

#[tokio::test]
async fn message_source_request_distinguishes_an_automatic_shortcut_failure() {
    let (address, server) = post_server(input_reply("200 OK", r#"{"ok":true}"#)).await;
    let api = Api::new(&address, "fixture-owner").unwrap();
    api.send_automatic("a", "oi").await.unwrap();
    let (head, bytes) = server.await.unwrap();
    assert!(head.starts_with("POST /api/sessions/a/input "));
    assert!(head.to_ascii_lowercase().contains("x-hangar-message-source: hangar\r\n"));
    assert!(!head.to_ascii_lowercase().contains("x-hangar-client"), "automático não leva o cliente");
    assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), json!({"text":"oi","steer":false}));
}

#[tokio::test]
async fn message_source_request_marks_only_new_person_messages() {
    async fn check(path: &str, body: Value, source: Option<&str>, send: impl AsyncFnOnce(Api)) {
        let reply = input_reply("200 OK", r#"{"ok":true,"results":{"a":{"ok":true}}}"#);
        let (address, server) = post_server(reply).await;
        send(Api::new(&address, "fixture-owner").unwrap()).await;
        let (head, bytes) = server.await.unwrap();
        assert!(head.starts_with(&format!("POST /api/{path} ")), "{head}");
        assert!(head.to_ascii_lowercase().contains("authorization: bearer fixture-owner\r\n"));
        let sources: Vec<_> = head.lines().filter_map(|line| line.split_once(':'))
            .filter(|(key, _)| key.eq_ignore_ascii_case("X-Hangar-Message-Source"))
            .map(|(_, value)| value.trim()).collect();
        assert_eq!(sources, source.as_slice(), "{path}");
        let client = head.to_ascii_lowercase().contains("x-hangar-client: desktop\r\n");
        assert_eq!(client, source == Some("person"), "{path}: X-Hangar-Client só na mensagem da pessoa");
        // Computador sem nome legível manda a mensagem sem o cabeçalho.
        let named = crate::app::computer_name().is_some_and(|name| header::HeaderValue::from_str(&name).is_ok());
        let machine = head.to_ascii_lowercase().contains("x-hangar-machine: ");
        assert_eq!(machine, named && source == Some("person"), "{path}: X-Hangar-Machine só na mensagem da pessoa");
        assert_eq!(if bytes.is_empty() { Value::Null } else { serde_json::from_slice(&bytes).unwrap() }, body);
    }

    let text = "[de: outra] oi";
    check("sessions/a/input", json!({"text": text, "steer": false}), Some("person"),
        async |api| { api.send("a", text).await.unwrap(); }).await;
    check("sessions/a/input", json!({"text": text, "steer": true}), Some("person"),
        async |api| { api.send_direct("a", text).await.unwrap(); }).await;
    check("sessions/a/input", json!({"text": text, "delivery": "conversation"}), Some("person"),
        async |api| { api.send_conversation("a", text).await.unwrap(); }).await;
    check("sessions/a/input", json!({"text": text, "jev_task": "a", "jev_message": "b"}), Some("person"),
        async |api| { api.send_decided("a", text, "a", "b").await.unwrap(); }).await;
    check("sessions/a/steer", json!({"text": text}), Some("person"),
        async |api| { api.steer_text("a", text).await.unwrap(); }).await;
    check("sessions/a/steer", Value::Null, None,
        async |api| { api.act("a", &["steer"], None, false, 10).await.unwrap(); }).await;
    check("sessions/a/answer", json!({"answers":[]}), Some("person"),
        async |api| { api.act("a", &["answer"], Some(json!({"answers":[]})), false, 10).await.unwrap(); }).await;
    check("broadcast", json!({"names":["a"], "text": text}), Some("person"),
        async |api| { api.broadcast(&["a".into()], text).await.unwrap(); }).await;
    check("sessions", json!({"name":"a","initial_prompt":text}), Some("person"), async |api| {
        api.server_send(Method::POST, &["sessions"], Some(json!({"name":"a","initial_prompt":text})), 10).await.unwrap();
    }).await;
    check("sessions", json!({"name":"a"}), None, async |api| {
        api.server_send(Method::POST, &["sessions"], Some(json!({"name":"a"})), 10).await.unwrap();
    }).await;
}

/// Servidor de um pedido só: lê o POST inteiro e devolve `reply` (vazio: fecha sem responder).
async fn post_server(reply: String) -> (String, tokio::task::JoinHandle<(String, Vec<u8>)>) {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut stream = BufReader::new(stream);
        let (mut head, mut length) = (String::new(), 0usize);
        loop {
            let mut line = String::new();
            assert!(stream.read_line(&mut line).await.unwrap() > 0);
            head.push_str(&line);
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") { length = value.trim().parse().unwrap(); }
            if line == "\r\n" { break; }
        }
        let mut body = vec![0; length];
        stream.read_exact(&mut body).await.unwrap();
        stream.write_all(reply.as_bytes()).await.unwrap();
        (head, body)
    });
    (address, server)
}

fn input_reply(status: &str, body: &str) -> String {
    format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

async fn send_through(reply: String) -> Failure {
    let (address, server) = post_server(reply).await;
    let failure = super::Api::new(&address, "fixture-owner").unwrap().send("fixture", "oi").await.unwrap_err();
    let (head, _) = server.await.unwrap();
    assert!(head.starts_with("POST /api/sessions/fixture/input "), "{head}");
    failure
}

async fn history_page(reply: String) -> Result<Option<Vec<String>>, Failure> {
    let (address, server) = post_server(reply).await;
    let page = super::Api::new(&address, "fixture-owner").unwrap().history_before("fixture", "ev:1", 400).await;
    let (head, _) = server.await.unwrap();
    assert!(head.starts_with("GET /api/sessions/fixture/history?before=ev%3A1&limit=400 "), "{head}");
    page.map(|events| events.map(|events| events.into_iter().map(|event| event.id).collect()))
}

#[tokio::test]
async fn history_before_reads_one_page_and_says_when_only_the_whole_history_works() {
    let tail = input_reply("200 OK", r#"[{"kind":"assistant_msg","id":"a","text":"oi"}]"#);
    let page = tail.replacen("\r\n", "\r\nX-Hangar-History-Page: before\r\n", 1);
    assert_eq!(history_page(page).await.unwrap(), Some(vec!["a".to_owned()]));
    assert_eq!(history_page(tail).await.unwrap(), None, "servidor antigo devolve a cauda");
    let conflict = |code: &str| input_reply("409 Conflict", &format!(r#"{{"detail":{{"code":"{code}","params":{{}},"msg":"x"}}}}"#));
    assert_eq!(history_page(conflict("history_cursor_missing")).await.unwrap(), None, "o evento saiu do transcript");
    assert_eq!(history_page(conflict("outro")).await.unwrap_err().status, Some(409), "outro conflito é erro");
}

#[tokio::test]
async fn send_to_a_refused_port_is_not_sent() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let failure = super::Api::new(&format!("http://{address}"), "fixture-owner").unwrap().send("fixture", "oi").await.unwrap_err();
    assert!(!failure.uncertain, "{failure:?}");
    assert_eq!(failure.detail, "send_not_sent");
    assert_eq!(failure.status, None);
}

#[tokio::test]
async fn send_cut_after_connect_stays_uncertain() {
    let failure = send_through(String::new()).await;
    assert!(failure.uncertain, "{failure:?}");
    assert_eq!(failure.detail, "delivery_uncertain");
}

#[tokio::test]
async fn send_503_with_code_is_a_refusal() {
    let unhealthy = send_through(input_reply("503 Service Unavailable",
        r#"{"detail":{"code":"runtime_unhealthy","params":{},"msg":"runtime unhealthy"}}"#)).await;
    assert!(!unhealthy.uncertain, "{unhealthy:?}");
    assert_eq!(unhealthy.status, Some(503));
    assert_eq!(unhealthy.code.as_deref(), Some("runtime_unhealthy"));
    assert_eq!(Some(unhealthy.detail), crate::i18n::tr_web("runtime_unhealthy", &std::collections::HashMap::new()));
    let no_runtime = send_through(input_reply("503 Service Unavailable",
        r#"{"detail":{"code":"runtime_unavailable","params":{},"msg":"sem registro"}}"#)).await;
    assert!(!no_runtime.uncertain, "{no_runtime:?}");
    assert_eq!(no_runtime.code.as_deref(), Some("runtime_unavailable"));
    let starting = send_through(input_reply("503 Service Unavailable", r#"{"detail":"server_starting"}"#)).await;
    assert!(!starting.uncertain, "{starting:?}");
    assert_eq!(starting.status, Some(503));
    assert_eq!(starting.code, None);
    assert_eq!(starting.detail, "server_starting");
}

#[tokio::test]
async fn send_503_reply_lost_and_bare_502_stay_uncertain() {
    let lost = send_through(input_reply("503 Service Unavailable",
        r#"{"detail":{"code":"runtime_reply_lost","params":{},"msg":"reply lost"}}"#)).await;
    assert!(lost.uncertain, "{lost:?}");
    assert_eq!(lost.code.as_deref(), Some("runtime_reply_lost"));
    let bare = send_through(input_reply("502 Bad Gateway", "")).await;
    assert!(bare.uncertain, "{bare:?}");
    assert_eq!(bare.status, Some(502));
    let proxy = send_through(input_reply("503 Service Unavailable", "")).await;
    assert!(proxy.uncertain, "503 sem código: {proxy:?}");
    let timeout = send_through(input_reply("408 Request Timeout", "")).await;
    assert!(timeout.uncertain, "408: {timeout:?}");
}

/// A fila da Pi/omp/Kimi que ainda abre grava a linha e depois pode falhar com o código do ator: reenviar duplicaria.
#[tokio::test]
async fn send_503_with_a_code_from_after_the_write_stays_uncertain() {
    for code in ["other_terminal_life_changed", "queue_io"] {
        let body = format!(r#"{{"detail":{{"code":"{code}","params":{{}},"msg":"x"}}}}"#);
        let failure = send_through(input_reply("503 Service Unavailable", &body)).await;
        assert!(failure.uncertain, "{code}: {failure:?}");
        assert_eq!(failure.code.as_deref(), Some(code));
    }
}

#[test]
fn expected_http_suppresses_only_intentional_not_applicable_replies() {
    assert!(super::is_expected_http("GET", "/api/fs/branches", 404, Some("erro_criacao_sessao")));
    assert!(super::is_expected_http("GET", "/hangar/api/fs/branches", 404, Some("erro_criacao_sessao")));
    assert!(super::is_expected_http("GET", "/api/hangar/api/fs/branches", 404, None));
    assert!(super::is_expected_http("GET", "/api/fs/branches", 404, None));
    assert!(super::is_expected_http("GET", "/api/cotas/sugestao", 404, None));
    assert!(super::is_expected_http("GET", "/api/transcription/models", 405, None));
    assert!(super::is_expected_http("GET", "/hangar/api/orgs/invites", 409, Some("connect_not_linked")));
    assert!(super::is_expected_http("GET", "/api/orgs/invites", 409, Some("connect_not_linked")));
    assert!(super::is_expected_http("GET", "/api/orgs/invites", 409, Some("connect_unlinked")));
    assert!(super::is_expected_http("PUT", "/api/sessions/prewarm", 422, Some("erro_prewarm_nao_suportado")));
    assert!(super::is_expected_http("GET", "/api/sessions/fixture/history", 409, Some("history_cursor_missing")));
    assert!(!super::is_expected_http("GET", "/api/sessions/fixture/history", 409, Some("outro")));

    // Erros reais nas mesmas rotas continuam sendo registrados.
    assert!(!super::is_expected_http("GET", "/api/fs/branches", 500, None));
    assert!(!super::is_expected_http("GET", "/api/fs/branches", 409, Some("erro_criacao_sessao")));
    assert!(!super::is_expected_http("GET", "/api/cotas/sugestao", 503, None));
    assert!(!super::is_expected_http("GET", "/api/orgs/invites", 409, Some("connect_account_machine_unknown")));
    assert!(!super::is_expected_http("GET", "/api/orgs/invites", 502, None));
    assert!(!super::is_expected_http("PUT", "/api/sessions/prewarm", 503, Some("erro_prewarm_nao_subiu")));
    assert!(!super::is_expected_http("PUT", "/api/sessions/prewarm", 400, Some("erro_cwd_inexistente")));
}
