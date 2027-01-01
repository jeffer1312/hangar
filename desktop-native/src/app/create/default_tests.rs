use super::*;
use core::prelude::v1::test;
use ::gpui::{TestAppContext, VisualTestContext};

fn dialog(cx: &mut TestAppContext) -> (Entity<NewSession>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let cx = cx.add_empty_window();
    let dialog = cx.update(|window, cx| cx.new(|cx| NewSession::new(Link {
        api: Api::new("http://127.0.0.1:1", "fixture-owner").unwrap(),
        runtime: Arc::new(Runtime::new().unwrap()), tx: async_channel::unbounded().0,
        connection: 1, servers: Vec::new(), servers_rev: 0,
    }, None, window, cx)));
    (dialog, cx)
}

fn choice(model: &str) -> (String, String, String) {
    (model.into(), "high".into(), "bypassPermissions".into())
}

#[::gpui::test]
fn stale_save_reply_does_not_release_a_newer_save_or_replace_its_default(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    cx.update(|window, cx| view.update(cx, |dialog, cx| {
        dialog.default_save_seq = 2;
        dialog.default_saving = true;
        dialog.saved_default = Some(choice("current"));
        let scope = dialog.models.seq;
        dialog.receive(CreateReply::HarnessDefaultSaved(1, scope, Ok(Some(choice("stale")))), window, cx);
        assert!(dialog.default_saving);
        assert_eq!(dialog.saved_default, Some(choice("current")));
        dialog.receive(CreateReply::HarnessDefaultSaved(2, scope, Ok(Some(choice("new")))), window, cx);
        assert!(!dialog.default_saving);
        assert_eq!(dialog.saved_default, Some(choice("new")));
    }));
}

#[::gpui::test]
fn changing_scope_keeps_the_save_pending_and_ignores_its_old_default(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    cx.update(|window, cx| view.update(cx, |dialog, cx| {
        let old_scope = dialog.models.seq;
        dialog.default_save_seq = 1;
        dialog.default_saving = true;
        dialog.load_models(window, cx);
        assert!(dialog.default_saving);
        let current_scope = dialog.models.seq;
        dialog.receive_models(current_scope, Ok(json!({"models":[]})), Default::default(), Ok(Some(choice("current"))), window, cx);
        dialog.receive_models(old_scope, Ok(json!({"models":[]})), Default::default(), Ok(Some(choice("stale"))), window, cx);
        assert!(dialog.default_saving);
        assert_eq!(dialog.saved_default, Some(choice("current")));
        dialog.receive(CreateReply::HarnessDefaultSaved(1, old_scope, Ok(Some(choice("stale")))), window, cx);
        assert!(!dialog.default_saving);
        assert_eq!(dialog.saved_default, Some(choice("current")));
    }));
}

#[::gpui::test]
fn failed_save_stays_visible_after_changing_scope_without_replacing_the_current_default(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    cx.update(|window, cx| view.update(cx, |dialog, cx| {
        let old_scope = dialog.models.seq;
        dialog.models.start();
        dialog.default_save_seq = 1;
        dialog.default_saving = true;
        dialog.saved_default = Some(choice("current"));
        dialog.receive(CreateReply::HarnessDefaultSaved(1, old_scope, Err(Failure::local("fixture-error"))), window, cx);
        assert!(!dialog.default_saving);
        assert_eq!(dialog.saved_default, Some(choice("current")));
        assert!(dialog.error.as_ref().is_some_and(|error| error.contains("fixture-error")));
    }));
}

#[::gpui::test]
fn changing_server_invalidates_the_old_save_reply(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    cx.update(|window, cx| view.update(cx, |dialog, cx| {
        let old_scope = dialog.models.seq;
        dialog.default_save_seq = 1;
        dialog.default_saving = true;
        dialog.servers.set(Ok(vec![ServerChoice { key: "other".into(), label: "Outra máquina".into(),
            address: "http://127.0.0.1:2".into(), token: "fixture-owner".into(), offline: false, id: "other".into() }]));
        dialog.pick_machine("other".into(), window, cx);
        assert!(!dialog.default_saving);
        assert!(dialog.default_save_seq > 1);
        dialog.receive_models(dialog.models.seq, Ok(json!({"models":[]})), Default::default(), Ok(Some(choice("other"))), window, cx);
        dialog.receive(CreateReply::HarnessDefaultSaved(1, old_scope, Ok(Some(choice("stale")))), window, cx);
        assert!(!dialog.default_saving);
        assert_eq!(dialog.saved_default, Some(choice("other")));
    }));
}

/// Liga e desliga tudo o que a aparência guarda: cada `bool` vira o contrário.
fn flipped(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Bool(on) => serde_json::Value::Bool(!on),
        serde_json::Value::Object(map) => serde_json::Value::Object(map.into_iter().map(|(k, v)| (k, flipped(v))).collect()),
        other => other,
    }
}

/// Trava da abertura única: o corpo da criação sai só do que está nesta tela. Nenhuma preferência
/// guardada neste computador (o `appearance.json`) entra nele; o padrão de abertura é do servidor.
#[::gpui::test]
fn the_open_body_does_not_depend_on_what_this_computer_saved(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    cx.update(|_, cx| view.update(cx, |dialog, cx| {
        for provider in ["claude", "codex", "pi", "omp", "kimi", "antigravity", "opencode"] {
            dialog.provider = provider;
            let plain = crate::appearance::with_test_appearance(crate::appearance::Appearance::default(), || dialog.open_body("s", "/p", "", cx));
            let all_on = serde_json::from_value(flipped(serde_json::to_value(crate::appearance::Appearance::default()).unwrap())).unwrap();
            let changed = crate::appearance::with_test_appearance(all_on, || dialog.open_body("s", "/p", "", cx));
            assert_eq!(plain, changed, "{provider}: o corpo mudou com a aparência guardada");
        }
    }));
}

#[::gpui::test]
fn the_baton_takes_the_codex_permission_only_without_a_terminal(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    cx.update(|_, cx| view.update(cx, |dialog, cx| {
        dialog.provider = "codex";
        dialog.permission = "Ask for approval".into();
        dialog.headless_owner = Some(true);
        dialog.headless = true;
        let body = dialog.baton_body("s", "/p", cx);
        assert_eq!((&body["headless"], &body["permission_mode"]), (&json!(true), &json!("Ask for approval")));

        dialog.headless = false;
        let body = dialog.baton_body("s", "/p", cx);
        assert_eq!((&body["headless"], &body["permission_mode"]), (&json!(false), &Value::Null), "com terminal o servidor recusa o campo");

        dialog.provider = "claude";
        dialog.permission = "plan".into();
        assert_eq!(dialog.baton_body("s", "/p", cx)["permission_mode"], json!("plan"));
    }));
}

#[::gpui::test]
fn home_mode_pill_applies_to_this_conversation_only(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    cx.update(|window, cx| view.update(cx, |dialog, cx| {
        dialog.provider = "claude";
        dialog.jev.loading = true;
        dialog.choose_mode(false, window, cx);
        assert!(dialog.headless && !dialog.headless_touched, "a escolha antes da leitura do padrão não vale");

        dialog.jev.loading = false;
        dialog.headless_owner = Some(false);
        assert!(dialog.headless_inherited());
        assert_eq!(dialog.open_body("s", "/p", "", cx)["headless"], Value::Null, "sem escolha, quem decide é o servidor");

        dialog.headless_owner = Some(true);
        dialog.choose_mode(false, window, cx);
        assert!(!dialog.headless_saving, "a pílula nunca grava o padrão do servidor");
        assert_eq!(dialog.open_body("s", "/p", "", cx)["headless"], json!(false));
    }));
}

#[::gpui::test]
fn the_google_account_follows_the_owner_order_only_without_a_terminal(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    cx.update(|window, cx| view.update(cx, |dialog, cx| {
        dialog.provider = "antigravity";
        dialog.agy.value = Some(Ok(serde_json::from_value(json!([
            {"id":"default", "padrao":true, "pasta":"/h/.gemini", "logado":true, "termos_aceitos":true},
            {"id":"trabalho", "padrao":false, "pasta":"/h/.antigravity-trabalho", "logado":true, "termos_aceitos":true, "suggested":true}
        ])).unwrap()));
        dialog.jev.loading = true;
        dialog.settle_agy_account(window, cx);
        assert_eq!(dialog.agy_route(), "default", "o modo do servidor ainda não foi lido");

        dialog.jev.loading = false;
        dialog.headless_owner = Some(true);
        dialog.choose_mode(true, window, cx);
        assert_eq!(dialog.open_body("s", "/p", "", cx)["config_dir"], json!("/h/.antigravity-trabalho"));
        dialog.choose_mode(false, window, cx);
        assert_eq!((dialog.agy_route(), dialog.headless_on()), ("default", false), "o terminal volta à padrão");

        dialog.choose_mode(true, window, cx);
        dialog.choose_agy_account("default".into(), window, cx);
        assert_eq!(dialog.open_body("s", "/p", "", cx)["config_dir"], json!("default"), "a escolhida à mão não segue a ordem");

        // Tarefa salva: a padrão guardada fica, e a automática não vira fixa sozinha.
        dialog.agy_touched = false;
        dialog.scheduled_original = Some(json!({"config_dir": "default"}));
        assert_eq!(dialog.agy_requested_dir().as_deref(), Some("default"));
        dialog.scheduled_original = Some(json!({}));
        assert_eq!(dialog.agy_requested_dir(), None);
        dialog.scheduled_original = Some(json!({"config_dir": "default"}));
        dialog.provider = "kimi";
        assert_eq!(dialog.agy_requested_dir(), None, "a conta do Antigravity não vai para outro agente");
        dialog.provider = "antigravity";
        (dialog.scheduled, dialog.scheduled_original) = (true, None);
        assert_eq!(dialog.agy_requested_dir(), None, "a tarefa nova sem escolha segue a ordem quando roda");
    }));
}

#[::gpui::test]
fn an_open_screen_follows_a_new_account_order_unless_the_account_was_picked(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    cx.update(|window, cx| view.update(cx, |dialog, cx| {
        let catalog = || Ok(json!({"models": [{"id": "opus", "efforts": ["high"]}, {"id": "sonnet"}]}));
        dialog.provider = "claude";
        dialog.configs.set(Ok(serde_json::from_value(json!([{"path": "/a", "label": "A", "active": true}, {"path": "/b", "label": "B"}])).unwrap()));
        dialog.suggestion_pending = None;
        dialog.follow_account_order("codex", cx);
        assert_eq!(dialog.suggestion_pending, None, "a ordem de outro agente não mexe nesta tela");
        dialog.account_touched = true;
        dialog.follow_account_order("claude", cx);
        assert_eq!(dialog.suggestion_pending, None, "a escolhida à mão fica");
        dialog.account_touched = false;
        dialog.follow_account_order("claude", cx);
        assert_eq!(dialog.suggestion_pending, Some(dialog.configs.seq));

        (dialog.config, dialog.model, dialog.model_choice_touched) = (Some("/a".into()), "opus".into(), true);
        let suggestion = |dialog: &NewSession, turn| CreateReply::ConfigSuggestion(dialog.configs.seq, dialog.models.seq, turn, Ok(json!({"path": "/b"})));
        let late = suggestion(dialog, dialog.suggestion_turn - 1);
        dialog.receive(late, window, cx);
        assert_eq!(dialog.config.as_deref(), Some("/a"), "resposta de antes da última troca não vale");
        let current = suggestion(dialog, dialog.suggestion_turn);
        dialog.receive(current, window, cx);
        assert_eq!(dialog.config.as_deref(), Some("/b"));
        dialog.receive(CreateReply::Models(dialog.models.seq, catalog(), Default::default(), Ok(None)), window, cx);
        assert_eq!(dialog.model, "opus", "o modelo escolhido à mão continua na conta nova");

        dialog.provider = "codex";
        let list = json!([{"id": "a", "name": "A", "is_default": true, "auth": {"status": "connected"}},
            {"id": "b", "name": "B", "auth": {"status": "connected"}}]);
        dialog.codex.set(Ok(serde_json::from_value(list.clone()).unwrap()));
        (dialog.codex_account, dialog.codex_touched) = ("a".into(), true);
        dialog.follow_account_order("codex", cx);
        assert!(!dialog.codex.loading, "a escolhida à mão fica");
        dialog.codex_touched = false;
        dialog.follow_account_order("codex", cx);
        let models = dialog.models.seq;
        dialog.receive(CreateReply::Codex(dialog.codex.seq, Ok(list.clone())), window, cx);
        assert_eq!((dialog.codex_account.as_str(), dialog.models.seq), ("a", models), "a mesma conta não relê o catálogo");
        let mut first_b = list;
        first_b[1]["suggested"] = json!(true);
        dialog.follow_account_order("codex", cx);
        dialog.receive(CreateReply::Models(models, catalog(), Default::default(), Ok(None)), window, cx);
        (dialog.model, dialog.effort) = ("opus".into(), "high".into());
        dialog.receive(CreateReply::Codex(dialog.codex.seq, Ok(first_b)), window, cx);
        assert_eq!(dialog.codex_account, "b");
        dialog.receive(CreateReply::Models(dialog.models.seq, catalog(), Default::default(), Ok(None)), window, cx);
        assert_eq!((dialog.model.as_str(), dialog.effort.as_str()), ("opus", "high"));
        dialog.follow_account_order("codex", cx);
        dialog.receive(CreateReply::Codex(dialog.codex.seq, Ok(json!("inválida"))), window, cx);
        assert_eq!((dialog.codex_account.as_str(), dialog.model.as_str()), ("b", "opus"), "a releitura que falhou não apaga a escolha");
        assert!(dialog.codex_ready() && dialog.error.is_some(), "o envio continua, com a falha à vista");
    }));
}

/// Conta a 95% ou mais escolhida à mão cede a vez à de mais folga; "abrir nela mesmo assim" volta para ela e o pedido
/// leva `force_account`; desfazer troca de novo.
#[::gpui::test]
fn an_account_over_the_limit_can_be_forced_and_undone(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    cx.update(|window, cx| view.update(cx, |dialog, cx| {
        dialog.provider = "claude";
        dialog.configs.set(Ok(serde_json::from_value(json!([
            {"path": "/a", "label": "A", "active": true}, {"path": "/b", "label": "B", "active": false}])).unwrap()));
        dialog.quotas.set(Ok(serde_json::from_value(json!([
            {"id": "claude:/a", "estado": "lida", "janelas": [{"rotulo": "5h", "pct": 2.0}, {"rotulo": "7d", "pct": 97.0},
                {"rotulo": "Fable", "pct": 99.0, "por_modelo": true}]},
            {"id": "claude:/b", "estado": "lida", "janelas": [{"rotulo": "7d", "pct": 40.0}]}])).unwrap()));

        dialog.pick_account("/a".into(), window, cx);
        assert_eq!((dialog.config.as_deref(), dialog.switched_from.as_deref()), (Some("/b"), Some("/a")));
        let body = dialog.open_body("s", "/p", "", cx);
        assert_eq!((&body["config_dir"], body.get("force_account")), (&json!("/b"), None));

        dialog.force_switched_account(window, cx);
        let body = dialog.open_body("s", "/p", "", cx);
        assert_eq!((&body["config_dir"], &body["force_account"]), (&json!("/a"), &json!(true)));
        // A janela que decide a troca, mesmo a de um modelo.
        assert_eq!(dialog.forced_window(), Some(("Fable".to_owned(), 99.0)));

        dialog.undo_forced_account(window, cx);
        assert_eq!((dialog.config.as_deref(), dialog.switched_from.as_deref(), dialog.force_account), (Some("/b"), Some("/a"), false));
        assert_eq!(dialog.open_body("s", "/p", "", cx).get("force_account"), None);

        // Abaixo do limite, a escolha fica e não há o que forçar.
        dialog.pick_account("/b".into(), window, cx);
        assert_eq!((dialog.config.as_deref(), dialog.switched_from.as_deref()), (Some("/b"), None));
    }));
}

#[::gpui::test]
fn saved_agy_manual_comes_back_when_the_server_mode_arrives_headless(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    cx.update(|window, cx| view.update(cx, |dialog, cx| {
        dialog.set_provider("antigravity", window, cx);
        let scope = dialog.models.seq;
        let saved = Some((String::new(), String::new(), "manual".to_owned()));
        dialog.receive_models(scope, Ok(json!({"models":[]})), Default::default(), Ok(saved), window, cx);
        assert_eq!(dialog.permission, "", "antes do modo do servidor a lista é a do terminal, sem o manual");
        let seq = dialog.jev.seq;
        dialog.receive(CreateReply::Config(seq, (true, Ok(Some(json!({"campos": {"headless_default": {"valor": true}}}))))), window, cx);
        assert_eq!(dialog.permission, "manual");
        dialog.set_headless(false, false, window, cx);
        assert_eq!(dialog.permission, "", "com terminal o manual sai");
    }));
}

#[::gpui::test]
fn the_default_permission_names_the_mode_the_server_will_use(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    cx.update(|_, cx| view.update(cx, |dialog, _| {
        let bypass = || Some("bypassPermissions".to_owned());
        let named = tr("create_permission_default_as").replace("{mode}", &tr("mode_bypassPermissions"));
        for provider in ["antigravity", "opencode"] {
            dialog.provider = provider;
            dialog.account_mode = crate::api::AccountMode { terminal: bypass(), headless: bypass() };
            assert_eq!(dialog.permission_shown(""), named, "{provider}");
            assert_eq!(dialog.permission_shown("plan"), tr("mode_plan"), "{provider}: o modo escolhido vence");
        }
        dialog.account_mode = Default::default();
        assert_eq!(dialog.permission_shown(""), tr("create_permission_default_opencode"));
    }));
}

fn pair_dialog(cx: &mut TestAppContext) -> (Entity<NewSession>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let cx = cx.add_empty_window();
    let dialog = cx.update(|window, cx| cx.new(|cx| NewSession::for_pair_accept(Link {
        api: Api::new("http://127.0.0.1:1", "fixture-owner").unwrap(),
        runtime: Arc::new(Runtime::new().unwrap()), tx: async_channel::unbounded().0,
        connection: 1, servers: Vec::new(), servers_rev: 0,
    }, window, cx)));
    (dialog, cx)
}

/// O aceite de par manda o mesmo pedido da nova conversa; sem pasta escolhida o `cwd` fica de fora e o servidor usa a
/// pasta pessoal, como antes.
#[::gpui::test]
fn pair_body_sends_the_chosen_folder_and_leaves_cwd_out_without_one(cx: &mut TestAppContext) {
    let (view, cx) = pair_dialog(cx);
    cx.update(|_, cx| view.update(cx, |dialog, cx| {
        let body = dialog.pair_body("revisao-api", cx);
        assert_eq!(body["name"], json!("revisao-api"));
        assert_eq!(body["provider"], json!("claude"));
        assert!(body.get("cwd").is_none());
        dialog.picked = Some("/r/app".into());
        assert_eq!(dialog.pair_body("revisao-api", cx)["cwd"], json!("/r/app"));
        dialog.picked = Some(NO_PROJECT_CWD.into());
        assert!(dialog.pair_body("revisao-api", cx).get("cwd").is_none());
    }));
}

/// A sessão do aceite nasce na máquina da caixa da Empresa: trocar de máquina não vale ali.
#[::gpui::test]
fn pair_session_keeps_the_inbox_machine(cx: &mut TestAppContext) {
    let (view, cx) = pair_dialog(cx);
    cx.update(|window, cx| view.update(cx, |dialog, cx| {
        dialog.servers.set(Ok(vec![ServerChoice { key: "other".into(), label: "Outra máquina".into(),
            address: "http://127.0.0.1:2".into(), token: "fixture-owner".into(), offline: false, id: "other".into() }]));
        let before = dialog.link.api.identity();
        dialog.pick_machine("other".into(), window, cx);
        assert_eq!(dialog.link.api.identity(), before);
    }));
}

/// Worktree nova sem branch digitada no aceite: a branch é o nome do aceite normalizado, válido para o Git, e é a mesma
/// que a validação confere.
#[::gpui::test]
fn pair_new_worktree_branch_is_the_accept_name_normalized(cx: &mut TestAppContext) {
    let (view, cx) = pair_dialog(cx);
    cx.update(|_, cx| view.update(cx, |dialog, cx| {
        dialog.picked = Some("/r/app".into());
        dialog.new_branch = true;
        dialog.set_pair_name("Revisão API".into(), cx);
        assert_eq!(dialog.pair_body("Revisão API", cx)["branch"], json!("Revisao-API"));
        assert_eq!(dialog.wanted_branch(cx), "Revisao-API");
        assert_eq!(dialog.pair_body("***", cx)["branch"], json!("sessao"));
    }));
}

/// A cópia nova parte da principal do remoto, dita sem ele, e a base que a pessoa escolheu não é trocada.
#[::gpui::test]
fn a_new_copy_shows_where_it_starts_from_and_keeps_the_chosen_base(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    cx.update(|_, cx| view.update(cx, |dialog, _| {
        let checkout = |main: &str| serde_json::from_value::<Checkout>(json!({"current": "dev", "branches": ["dev", "main"], "remotes": [], "dirty": false, "main_base": main})).unwrap();
        dialog.checkout.set(Ok(Some(checkout("origin/main"))));
        assert_eq!(dialog.place_key(), menu_stage::HERE);
        dialog.new_branch = true;
        assert_eq!(dialog.place_key(), menu_stage::NEW);
        assert_eq!((dialog.chosen_base().as_str(), dialog.base_shown().as_str()), ("origin/main", "main"));
        assert_eq!(dialog.place_label(open_branch), Some(tr_shared("new_chat_pill_copy", &[("branch", "main")])));
        dialog.base = "dev".into();
        dialog.checkout.set(Ok(Some(checkout("origin/trunk"))));
        assert_eq!((dialog.chosen_base().as_str(), dialog.base_shown().as_str()), ("dev", "dev"));
        (dialog.new_branch, dialog.existing) = (false, Some("/wt/copia".into()));
        assert_eq!(dialog.place_key(), "/wt/copia");
    }));
}

/// A escolha fecha o menu depois do desenho dela; sem movimento, ou sem mudança, na hora. Voltar a mexer cancela o fechamento.
#[::gpui::test]
fn a_menu_closes_after_its_choice_and_at_once_without_motion(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    let choose = |changed: bool, still: bool, cx: &mut VisualTestContext| cx.update(|_, cx| {
        cx.set_reduce_motion(still);
        view.update(cx, |dialog, cx| {
            dialog.menu.set(Some(Menu::Account));
            dialog.settle_menu(changed, menu_stage::ACCOUNT_HOLD, cx);
            dialog.menu.get()
        })
    });
    assert_eq!(choose(true, true, cx), None);
    assert_eq!(choose(false, false, cx), None);
    assert_eq!(choose(true, false, cx), Some(Menu::Account));
    cx.executor().advance_clock(Duration::from_secs(5));
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| view.read(cx).menu.get()), None);
    choose(true, false, cx);
    cx.update(|_, cx| view.update(cx, |dialog, _| dialog.motion.stay()));
    cx.executor().advance_clock(Duration::from_secs(5));
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| view.read(cx).menu.get()), Some(Menu::Account));
}

/// Escolher a pasta no menu o deixa à vista até o caminho chegar nela; escolher a que já valia fecha na hora.
#[::gpui::test]
fn a_folder_picked_in_the_menu_lands_before_the_menu_closes(cx: &mut TestAppContext) {
    let (view, cx) = pair_dialog(cx);
    let pick = |path: &str, cx: &mut VisualTestContext| cx.update(|window, cx| {
        cx.set_reduce_motion(false);
        view.update(cx, |dialog, cx| {
            dialog.menu.set(Some(Menu::Folder));
            dialog.folder_event(&FolderPickerEvent::Picked(path.to_owned()), window, cx);
            (dialog.picked.clone(), dialog.menu.get(), dialog.motion.landing().map(str::to_owned))
        })
    });
    assert_eq!(pick("/r/app", cx), (Some("/r/app".into()), Some(Menu::Folder), Some("/r/app".into())));
    cx.executor().advance_clock(Duration::from_secs(5));
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| view.read(cx).menu.get()), None);
    assert_eq!(pick("/r/app", cx).1, None);
}

/// O nome automático da branch no compacto acompanha as sessões, as branches e a pasta: cada uma muda o que já está tomado.
#[::gpui::test]
fn the_automatic_branch_name_follows_what_it_is_made_of(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    cx.update(|_, cx| view.update(cx, |dialog, cx| {
        (dialog.compact, dialog.picked) = (true, Some("/r/app".into()));
        assert_eq!(dialog.wanted_branch(cx), "app");
        dialog.sessions.set(Ok(vec![SessionInfo { name: "app".into(), ..Default::default() }]));
        assert_eq!(dialog.wanted_branch(cx), "app-2");
        dialog.checkout.set(Ok(Some(serde_json::from_value(json!({"current": "main", "branches": ["main", "app-2"], "remotes": [], "dirty": false})).unwrap())));
        assert_eq!(dialog.wanted_branch(cx), "app-3");
        dialog.picked = Some("/r/web".into());
        assert_eq!(dialog.wanted_branch(cx), "web");
    }));
}

/// A principal só é "atualizada agora" depois de um fetch ou pull que deu certo nesta abertura: a data do último fetch, aqui sempre
/// recente, muda também quando ele falha.
#[::gpui::test]
fn the_main_branch_is_fresh_only_after_a_read_that_worked_in_this_opening(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    cx.update(|window, cx| view.update(cx, |dialog, cx| {
        let status = || json!({"repo": true, "current": "main", "upstream": "origin/main", "last_fetch": 9e15});
        dialog.picked = Some("/r/app".into());
        dialog.receive(CreateReply::Git(0, Ok(status())), window, cx);
        assert!(!dialog.fetched_now());
        dialog.receive(CreateReply::GitDone(folder_git::GitAction::Fetch, String::new(), Err(Failure::local("fixture-error"))), window, cx);
        assert!(!dialog.fetched_now(), "o fetch falhou");
        dialog.receive(CreateReply::GitDone(folder_git::GitAction::Refresh, String::new(), Err(Failure::local("fixture-error"))), window, cx);
        assert!(!dialog.fetched_now(), "o fetch automático falhou");
        assert_eq!(dialog.git_label(), Some((tr("folder_git_label"), false)), "sem ler as remotas, nada de dizer que está em dia");
        dialog.receive(CreateReply::GitDone(folder_git::GitAction::Fetch, String::new(), Ok(status())), window, cx);
        assert!(dialog.fetched_now());
        assert_eq!(dialog.git_label(), Some((tr("folder_git_up_to_date"), false)));
        dialog.git_opened(cx);
        assert!(!dialog.fetched_now(), "outra abertura do menu");
        dialog.receive(CreateReply::GitDone(folder_git::GitAction::Pull, String::new(), Ok(status())), window, cx);
        assert!(dialog.fetched_now());
    }));
}

/// O menu de onde o agente trabalha sozinho na janela.
struct PlaceMenu(Entity<NewSession>);

impl Render for PlaceMenu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().w(px(430.)).child(self.0.update(cx, |dialog, cx| dialog.render_stage_menu(Menu::Branch, px(600.), cx)))
    }
}

/// A leitura do Git e o fetch pedido que falham aparecem no começo do menu, sem entrar em "Git desta pasta", e saem quando dão certo; o
/// fetch que o menu faz sozinho falha calado.
#[::gpui::test]
fn a_failed_git_read_shows_where_the_place_menu_opens(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    cx.update(|window, cx| {
        cx.set_reduce_motion(true);
        view.update(cx, |dialog, _| {
            dialog.picked = Some("/r/app".into());
            dialog.checkout.set(Ok(Some(serde_json::from_value(json!({"current": "main", "branches": ["main"], "remotes": [], "dirty": false})).unwrap())));
        });
        let host = cx.new(|_| PlaceMenu(view.clone()));
        window.replace_root(cx, |window, cx| gpui_kit::component::Root::new(host, window, cx));
    });
    let mut warned = |reply: CreateReply| {
        cx.update(|window, cx| view.update(cx, |dialog, cx| { dialog.receive(reply, window, cx); }));
        cx.update(|window, cx| { let _ = window.draw(cx); });
        (cx.debug_bounds("new-chat-git-warning").is_some(), cx.update(|_, cx| view.read(cx).git_warning()))
    };
    let failure = || Failure::local("fixture-error");
    let status = || json!({"repo": true, "current": "main"});
    let (shown, text) = warned(CreateReply::Git(0, Err(failure())));
    assert!(shown && text.is_some_and(|text| text.contains("fixture-error")));
    assert_eq!(warned(CreateReply::Git(0, Ok(status()))), (false, None));
    assert_eq!(warned(CreateReply::GitDone(folder_git::GitAction::Refresh, String::new(), Err(failure()))), (false, None));
    let (shown, text) = warned(CreateReply::GitDone(folder_git::GitAction::Fetch, String::new(), Err(failure())));
    assert!(shown && text.is_some_and(|text| text.contains("fixture-error")));
    assert_eq!(warned(CreateReply::GitDone(folder_git::GitAction::Fetch, String::new(), Ok(status()))), (false, None));
}
