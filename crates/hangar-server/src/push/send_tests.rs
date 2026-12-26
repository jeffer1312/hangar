//! Casos de envio e concorrência do push.
use super::*;
use crate::orchestration::codec;

#[tokio::test]
async fn guest_push_gate_uses_shared_last_good_owner_and_current_life() {
    use crate::{
        accounts::{AccountService, environment::AccountEnvironment},
        auth::TrustedHosts,
        config::Config,
        login_guests::{Service, Settings},
        routes::AppState,
        share::life::{LifeProbe, Lives},
    };
    struct Probe(Mutex<String>);
    impl LifeProbe for Probe {
        fn birth<'a>(&'a self, _: &'a str) -> futures_util::future::BoxFuture<'a, Option<u64>> {
            Box::pin(async { None })
        }
        fn has_session<'a>(
            &'a self,
            _: &'a str,
        ) -> futures_util::future::BoxFuture<'a, Option<bool>> {
            Box::pin(async { Some(true) })
        }
        fn sidecar(&self, _: &str) -> Option<(String, bool)> {
            Some((self.0.lock().unwrap().clone(), false))
        }
        fn sidecar_exists(&self, _: &str) -> bool {
            true
        }
    }
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("guests.json");
    let service = Service::new(Settings {
        guests: file.clone(),
        vault: home.path().join("vault.json"),
        runtime_config: home.path().join("runtime-config.json"),
        sync_enabled: false,
        bootstrap: String::new(),
        secret: b"fixture".to_vec(),
        secure: false,
        rate_max: 10.into(),
        rate_window: 300.into(),
    });
    service
        .store
        .create(
            "Ana",
            home.path().to_str().unwrap(),
            false,
            false,
            "ana".into(),
            "guest".into(),
        )
        .unwrap();
    service.store.claim("s", "ana", None).unwrap();
    let probe = Arc::new(Probe(Mutex::new("first-life".into())));
    let lives = Arc::new(Lives::new(probe.clone(), Arc::default()));
    assert!(service.lives.set(lives.clone()).is_ok());
    let mut state = AppState::new(Config {
        listen: "127.0.0.1:1".parse().unwrap(),
        internal_secret: "fixture".into(),
        auth_token: "owner".into(),
        log_path: None,
        trusted: TrustedHosts::parse(""),
    });
    state.accounts = AccountService::new(AccountEnvironment::from_pairs([
        ("HOME", home.path().to_str().unwrap()),
        ("USERPROFILE", home.path().to_str().unwrap()),
    ]));
    state.share = None;
    state.login_guests = Arc::new(service);
    let state = Arc::new(state);
    let sender = Sender::from_state(state).unwrap();
    assert!(
        sender.gate("s").await.hidden_guest,
        "GUE-022: o produtor usa o cadastro compartilhado"
    );
    std::fs::write(&file, b"{").unwrap();
    assert!(
        sender.gate("s").await.hidden_guest,
        "D02: leitura inválida conserva a última posse válida"
    );
    *probe.0.lock().unwrap() = "second-life".into();
    lives.life("s", true).await;
    assert!(
        !sender.gate("s").await.hidden_guest,
        "GUE-022: outra vida não herda o silêncio do convidado"
    );
    assert_eq!(std::fs::read(&file).unwrap(), b"{");
}

/// Título e corpo do aviso num idioma.
fn words(out: &Outgoing, locale: &str) -> (String, String) { (out.title_suffix(locale), (out.body)(locale)) }

/// O aviso do rascunho de WhatsApp é a frase fixa: nada da conversa, do número nem do texto.
#[test]
fn the_whatsapp_draft_push_says_only_that_a_draft_waits() {
    let out = Outgoing::whatsapp_draft("s0", "d1".into());
    assert_eq!(words(&out, "pt"), ("WhatsApp".to_owned(), "Rascunho de WhatsApp aguardando aprovação".to_owned()));
    assert_eq!((out.body)("en"), "WhatsApp draft awaiting approval");
    assert!(out.list);
    assert_eq!(out.opens, Some(Opens::WhatsAppDraft { draft_id: "d1".into() }), "o app abre a folha pelo aviso");
}

#[test]
fn the_vault_push_opens_its_request() {
    let out = Outgoing::vault_request("s0", "r1".into(), "s0".into(), "GitHub".into());
    assert_eq!(words(&out, "pt"), ("Cofre de senhas".to_owned(), "s0 pede GitHub".to_owned()));
    assert!(out.list);
    assert_eq!(out.opens, Some(Opens::Vault { request_id: "r1".into() }));
}

/// O corpo é a frase do Assistente, cortada como as outras.
#[test]
fn the_assistant_push_opens_the_message() {
    let out = |text: &str| Outgoing::assistant("m1".into(), text.into());
    let short = out("Chegou e-mail do banco");
    assert_eq!(words(&short, "pt"), ("Assistente".to_owned(), "Chegou e-mail do banco".to_owned()));
    assert_eq!(short.title_suffix("en"), "Assistant");
    assert!(short.list);
    assert_eq!(short.opens, Some(Opens::Assistant { message_id: "m1".into() }));
    assert_eq!((out(&"a".repeat(300)).body)("pt"), format!("{}…", "a".repeat(159)));
}

/// O fim da rodada da bancada leva o id da rodada: o app abre a página da bancada da máquina pelo aviso. A frase sai
/// no idioma do aparelho, com os nomes e o motivo como o servidor os tem.
#[test]
fn the_bench_push_names_the_run_for_the_app() {
    let end = |state: hangar_bench::Phase, headline: Option<hangar_bench::Headline>, error: Option<&str>| hangar_bench::Finished {
        run_id: "r-1".into(), kind: None, state, headline, error: error.map(str::to_owned), serial: 1,
    };
    let tie = hangar_bench::Headline::Tie { a: "A".into(), b: "B".into(), points: 2.0, margin: Some(5.0) };
    let done = Outgoing::bench(end(hangar_bench::Phase::Done, Some(tie), None));
    assert_eq!(words(&done, "pt"), ("Bancada".to_owned(), "Bancada terminou. Empate entre A e B: a diferença de 2.0 pontos cabe na margem de 5.0".to_owned()));
    assert_eq!(words(&done, "en"), ("Agent bench".to_owned(), "Bench finished. Tie between A and B: the 2.0-point difference is within the 5.0 margin".to_owned()));
    assert!(done.list);
    assert_eq!(done.opens, Some(Opens::Bench { run_id: "r-1".into() }));
    let win = hangar_bench::Headline::Win { winner: "A".into(), loser: "B".into(), points: 12.5, cases: 3 };
    assert_eq!((Outgoing::bench(end(hangar_bench::Phase::Done, Some(win), None)).body)("en"), "Bench finished. A beat B by 12.5 points in 3 cases");
    let braces = hangar_bench::Headline::Win { winner: "A{b}".into(), loser: "B".into(), points: 1.0, cases: 2 };
    assert_eq!((Outgoing::bench(end(hangar_bench::Phase::Done, Some(braces), None)).body)("pt"), "Bancada terminou. A{b} venceu B por 1.0 pontos em 2 casos", "o nome não vira modelo");
    let cut = Outgoing::bench(end(hangar_bench::Phase::Interrupted, None, Some("teto atingido")));
    assert_eq!(((cut.body)("pt"), (cut.body)("en")), ("Bancada interrompida: teto atingido".to_owned(), "Bench interrupted: teto atingido".to_owned()));
    let duel = |state, error| Outgoing::bench(hangar_bench::Finished { kind: Some(hangar_bench::Kind::Duel), ..end(state, None, error) });
    let ready = duel(hangar_bench::Phase::Done, None);
    assert_eq!(((ready.body)("pt"), (ready.body)("en")), ("Duelo pronto. Já dá para votar.".to_owned(), "Your duel is ready to vote.".to_owned()));
    assert_eq!((duel(hangar_bench::Phase::Interrupted, Some("sem login")).body)("pt"), "Bancada interrompida: sem login");
    let answers = Outgoing::bench(hangar_bench::Finished { kind: Some(hangar_bench::Kind::Request), ..end(hangar_bench::Phase::Done, None, None) });
    assert_eq!(((answers.body)("pt"), (answers.body)("en")), ("As respostas ficaram prontas. Já dá para escolher.".to_owned(), "The answers are ready. Pick your favorite.".to_owned()));
}

#[test]
fn assistant_push_shows_plain_text() {
    let text = "**Bom dia!**\n\n- [Revisar o PR 12](assistant-card:abc) pede **você**\n* Ler o Slack\n2. Responder o Bob";
    assert_eq!(Notice::Assistant(text.into()).body("pt"), "Bom dia!\nRevisar o PR 12 pede você\nLer o Slack\nResponder o Bob");
}
