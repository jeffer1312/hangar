use std::path::Path;

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::Connection;

use super::*;

const RED: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const BLUE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

struct Office {
    root: tempfile::TempDir,
    members: Vec<String>,
    memberships: BTreeMap<String, String>,
}

impl Office {
    fn new() -> Self {
        let office = Self {
            root: tempfile::tempdir().unwrap(),
            memberships: BTreeMap::from([
                ("ana".into(), "1".repeat(64)),
                ("bia".into(), "2".repeat(64)),
                ("caio".into(), "3".repeat(64)),
            ]),
            members: vec!["ana".into(), "bia".into(), "caio".into()],
        };
        create(&office.admin(), "Portal").unwrap();
        office
    }

    fn admin(&self) -> Context<'_> {
        Context {
            root: self.root.path(),
            project: RED,
            org: "empresa",
            account: "ana",
            members: &self.members,
            memberships: &self.memberships,
            local: true,
        }
    }

    fn member(&self) -> Context<'_> {
        Context {
            account: "bia",
            local: false,
            ..self.admin()
        }
    }

    fn grant(&self, account: &str, role: Option<Role>) {
        run(
            &self.admin(),
            Request::Grant {
                account: account.to_owned(),
                role,
            },
        )
        .unwrap();
    }
}

fn time() -> DateTime<Utc> {
    DateTime::from_timestamp(1_800_000_000, 0).unwrap()
}

fn run(ctx: &Context<'_>, request: Request) -> Result<Response, Error> {
    ledger::execute(ctx, request, time())
}

fn draft() -> Draft {
    Draft {
        id: None,
        expected_revision: 0,
        title: "Retenção".into(),
        body: "Conservar apenas a decisão.".into(),
        rationale: "Reduz a exposição.".into(),
        applies_to: "Equipe de suporte".into(),
    }
}

fn preview(ctx: &Context<'_>, draft: &Draft) -> String {
    let response = run(
        ctx,
        Request::Preview {
            digest: preview_digest(draft).unwrap(),
        },
    )
    .unwrap();
    let preview = response.preview.unwrap();
    assert!(preview.draft.is_none());
    preview.token
}

fn submit(ctx: &Context<'_>, draft: Draft) -> Request {
    let token = preview(ctx, &draft);
    Request::Publish { draft, token }
}

fn query(text: &str) -> Request {
    Request::Search {
        query: text.to_owned(),
        before: None,
    }
}

fn path(root: &Path) -> std::path::PathBuf {
    root.join("projects").join(RED).join("decisions.sqlite3")
}

#[test]
fn membership_needs_an_explicit_project_grant_and_local_administrator() {
    let office = Office::new();
    let admin = office.admin();
    let member = office.member();
    assert_eq!(authorize(&admin).unwrap(), Role::Admin);
    assert!(matches!(authorize(&member), Err(Error::UnknownProject)));
    assert!(matches!(
        run(&member, query("")),
        Err(Error::UnknownProject)
    ));
    office.grant("bia", Some(Role::Reader));
    assert_eq!(authorize(&member).unwrap(), Role::Reader);
    let publisher = Request::Grant {
        account: "bia".into(),
        role: Some(Role::Publisher),
    };
    assert!(matches!(
        run(&member, publisher.clone()),
        Err(Error::UnknownProject)
    ));
    let impersonator = Context {
        local: false,
        ..office.admin()
    };
    assert!(matches!(
        run(&impersonator, publisher),
        Err(Error::UnknownProject)
    ));
    assert!(matches!(
        run(
            &member,
            Request::Preview {
                digest: preview_digest(&draft()).unwrap()
            }
        ),
        Err(Error::UnknownProject)
    ));
    let blue = Context {
        project: BLUE,
        ..office.admin()
    };
    create(&blue, "Pedidos").unwrap();
    assert!(matches!(
        run(
            &Context {
                project: BLUE,
                ..office.member()
            },
            query("")
        ),
        Err(Error::UnknownProject)
    ));
    assert!(matches!(
        run(
            &Context {
                org: "outra",
                ..office.member()
            },
            query("")
        ),
        Err(Error::UnknownProject)
    ));
    office.grant("bia", None);
    assert!(matches!(authorize(&member), Err(Error::UnknownProject)));
    assert!(matches!(
        run(
            &admin,
            Request::Grant {
                account: "intruso".into(),
                role: Some(Role::Reader)
            }
        ),
        Err(Error::UnknownProject)
    ));
    assert!(!office.root.path().join("private").exists());
}

#[test]
fn preview_binds_payload_actor_project_revision_and_live_audience() {
    let office = Office::new();
    office.grant("bia", Some(Role::Publisher));
    let member = office.member();
    let admin = office.admin();
    let blue = Context {
        project: BLUE,
        ..office.admin()
    };
    create(&blue, "Pedidos").unwrap();
    let token = preview(&admin, &draft());
    let publish = Request::Publish {
        draft: draft(),
        token: token.clone(),
    };
    assert!(matches!(
        run(&member, publish.clone()),
        Err(Error::Conflict)
    ));
    assert!(matches!(run(&blue, publish.clone()), Err(Error::Conflict)));
    for changed in [
        Draft {
            body: "Texto diferente".into(),
            ..draft()
        },
        Draft {
            rationale: "Outra razão".into(),
            ..draft()
        },
        Draft {
            applies_to: "Outra equipe".into(),
            ..draft()
        },
        Draft {
            id: Some(BLUE.into()),
            expected_revision: 1,
            ..draft()
        },
    ] {
        assert!(matches!(
            run(
                &admin,
                Request::Publish {
                    draft: changed,
                    token: token.clone()
                }
            ),
            Err(Error::Conflict)
        ));
    }
    office.grant("caio", Some(Role::Reader));
    assert!(matches!(run(&admin, publish), Err(Error::Conflict)));
    let expired = submit(&member, draft());
    assert!(matches!(
        ledger::execute(&member, expired, time() + TimeDelta::minutes(10)),
        Err(Error::Conflict)
    ));
    assert!(run(&admin, Request::Status).unwrap().decisions.is_empty());
}

#[test]
fn departure_revokes_the_grant_but_keeps_published_authorship() {
    let office = Office::new();
    office.grant("bia", Some(Role::Publisher));
    let member = office.member();
    run(&member, submit(&member, draft())).unwrap();
    let pending = submit(&member, draft());
    let without = ["ana".to_string(), "caio".to_string()];
    let removed = Context {
        members: &without,
        ..office.member()
    };
    assert!(matches!(authorize(&removed), Err(Error::UnknownProject)));
    assert!(matches!(
        run(&member, query("")),
        Err(Error::UnknownProject)
    ));
    office.grant("bia", Some(Role::Publisher));
    assert!(matches!(run(&member, pending), Err(Error::Conflict)));
    let retained = run(&office.admin(), query("retencao")).unwrap();
    assert_eq!(retained.decisions[0].author, "bia");
}

#[test]
fn revision_conflicts_and_withdrawal_cannot_be_bypassed_by_replaying_a_ticket() {
    let office = Office::new();
    office.grant("bia", Some(Role::Publisher));
    office.grant("caio", Some(Role::Publisher));
    let member = office.member();
    let other = Context {
        account: "caio",
        ..office.member()
    };
    let admin = office.admin();
    let publish = submit(&member, draft());
    let first = run(&member, publish.clone()).unwrap();
    let id = first.decisions[0].id.clone();
    assert_eq!(first.sequence, 1);
    assert_eq!(run(&member, publish.clone()).unwrap().sequence, 1);
    let update = Draft {
        id: Some(id.clone()),
        expected_revision: 1,
        body: "Remover o conteúdo sensível.".into(),
        ..draft()
    };
    assert!(matches!(
        run(&other, submit(&other, update.clone())),
        Err(Error::UnknownProject)
    ));
    let stale = submit(&member, update.clone());
    let edited = run(&admin, submit(&admin, update)).unwrap();
    assert_eq!(edited.decisions[0].revision, 2);
    assert_eq!(edited.decisions[0].author, "bia");
    assert_eq!(edited.decisions[0].editor, "ana");
    assert!(matches!(run(&member, stale), Err(Error::Conflict)));
    assert!(
        run(&member, query("Conservar"))
            .unwrap()
            .decisions
            .is_empty()
    );
    assert_eq!(
        run(&member, query("sensivel")).unwrap().decisions[0].revision,
        2
    );
    let retire = Request::Withdraw {
        id: id.clone(),
        expected_revision: 2,
    };
    assert!(matches!(
        run(&other, retire.clone()),
        Err(Error::UnknownProject)
    ));
    assert!(run(&member, retire.clone()).unwrap().decisions.is_empty());
    assert_eq!(run(&member, retire).unwrap().sequence, 3);
    assert!(run(&member, publish).unwrap().decisions.is_empty());
    assert!(run(&other, query("sensivel")).unwrap().decisions.is_empty());
    let db = Connection::open(path(office.root.path())).unwrap();
    let audit:(String,i64,bool)=db.query_row(
        "SELECT editor,revision,withdrawn FROM revisions WHERE id=? ORDER BY sequence DESC LIMIT 1",
        [id],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?))
    ).unwrap();
    assert_eq!(audit, ("bia".into(), 3, true));
}

#[test]
fn refuses_private_data_in_all_fields_before_preview_or_indexing() {
    let secret = format!("sk-{}", "A".repeat(22));
    for text in [
        "Senha = exemplo",
        "Minha senha é exemplo",
        "A chave de API é restrita",
        "Cookie: teste",
        "Veja $HOME/Documentos",
        "Veja %USERPROFILE%/Documents",
        "Leia memory/private/arquivo",
        "Abrir .aws/credentials",
        &secret,
        "Authorization: Bearer token",
        "Veja [[nota-privada]]",
        "file:///arquivo",
        "Acesse https://intra.exemplo/pedido",
        "C:\\Users\\ana\\contas",
        "Leia /home/ana/doc",
        "Abrir ~/.ssh/config",
        "Contato ana@example.org",
        "10.0.0.25",
        "Usuário: pergunta\nAssistente: resposta",
        r#"{"role":"user","content":"conversa"}"#,
        "<hangar-memory>texto",
        "api\u{200b}_key=valor",
        "session_id: interna",
    ] {
        for proposal in [
            Draft {
                title: text.into(),
                ..draft()
            },
            Draft {
                body: text.into(),
                ..draft()
            },
            Draft {
                rationale: text.into(),
                ..draft()
            },
            Draft {
                applies_to: text.into(),
                ..draft()
            },
        ] {
            assert!(matches!(preview_digest(&proposal), Err(Error::Invalid)));
        }
        assert!(matches!(validate_query(text), Err(Error::Invalid)));
    }
    assert!(matches!(
        validate(&Draft {
            title: "á".repeat(101),
            ..draft()
        }),
        Err(Error::Invalid)
    ));
    validate(&Draft {
        body: "Conservar #154 em src/lib.rs.\nUsar o formato 16/9.".into(),
        ..draft()
    })
    .unwrap();
}

#[test]
fn pages_are_ordered_by_project_sequence_and_keep_fts_operators_literal() {
    let office = Office::new();
    let admin = office.admin();
    for i in 0..21 {
        let draft = Draft {
            title: format!("Consulta {i}"),
            ..draft()
        };
        run(&admin, submit(&admin, draft)).unwrap();
    }
    let first = run(&admin, query("consulta")).unwrap();
    assert_eq!(first.decisions[0].sequence, 21);
    assert_eq!(first.next_before, Some(2));
    let rest = run(
        &admin,
        Request::Search {
            query: "consulta".into(),
            before: first.next_before,
        },
    )
    .unwrap();
    assert_eq!(rest.decisions.len(), 1);
    assert_eq!(rest.decisions[0].sequence, 1);
    assert_eq!(rest.next_before, None);
    assert!(
        run(&admin, query("consulta OR inexistente"))
            .unwrap()
            .decisions
            .is_empty()
    );
    assert!(run(&admin, query("*")).unwrap().decisions.is_empty());
}

#[test]
fn invalid_paths_and_unknown_schema_never_replace_an_existing_registry() {
    let office = Office::new();
    let admin = office.admin();
    assert!(matches!(create(&admin, "Outro"), Err(Error::Conflict)));
    assert!(matches!(
        create(
            &Context {
                project: "../fora",
                ..office.admin()
            },
            "Outro"
        ),
        Err(Error::UnknownProject)
    ));
    let file = path(office.root.path());
    Connection::open(&file)
        .unwrap()
        .execute_batch("PRAGMA user_version=42")
        .unwrap();
    assert!(matches!(
        run(&admin, Request::Status),
        Err(Error::Unavailable)
    ));
    assert_eq!(
        Connection::open(&file)
            .unwrap()
            .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        42
    );
}

#[test]
fn replacing_a_membership_does_not_restore_access_or_old_authorship() {
    let mut office = Office::new();
    office.grant("bia", Some(Role::Publisher));
    let original = run(&office.member(), submit(&office.member(), draft())).unwrap();
    assert!(original.decisions[0].can_revise);
    let stale = submit(&office.member(), draft());
    office.memberships.insert("bia".into(), "4".repeat(64));
    assert!(matches!(
        authorize(&office.member()),
        Err(Error::UnknownProject)
    ));
    office.grant("bia", Some(Role::Publisher));
    assert!(matches!(run(&office.member(), stale), Err(Error::Conflict)));
    let update = Draft {
        id: Some(original.decisions[0].id.clone()),
        expected_revision: 1,
        body: "Tentativa de substituir a publicação antiga.".into(),
        ..draft()
    };
    assert!(matches!(
        run(&office.member(), submit(&office.member(), update)),
        Err(Error::UnknownProject)
    ));
    assert_eq!(
        run(&office.member(), query("Conservar"))
            .unwrap()
            .decisions
            .len(),
        1
    );
    let visible = run(&office.member(), Request::Status).unwrap();
    assert!(!visible.decisions[0].can_revise);
    office.memberships.insert("ana".into(), "5".repeat(64));
    assert!(matches!(
        authorize(&office.admin()),
        Err(Error::UnknownProject)
    ));
    assert!(matches!(
        authorize(&office.member()),
        Err(Error::UnknownProject)
    ));
}

#[test]
fn missing_or_invalid_membership_never_grants_a_project() {
    let mut office = Office::new();
    office.grant("bia", Some(Role::Reader));
    office.memberships.remove("bia");
    assert!(matches!(
        authorize(&office.member()),
        Err(Error::UnknownProject)
    ));
    office.memberships.insert("bia".into(), "antigo".into());
    let grant = Request::Grant {
        account: "bia".into(),
        role: Some(Role::Reader),
    };
    assert!(matches!(
        run(&office.admin(), grant),
        Err(Error::UnknownProject)
    ));
    office.memberships.remove("ana");
    assert!(matches!(
        authorize(&office.admin()),
        Err(Error::UnknownProject)
    ));
    let other = Context {
        project: BLUE,
        ..office.admin()
    };
    assert!(matches!(
        create(&other, "Separado"),
        Err(Error::UnknownProject)
    ));
}

#[test]
fn a_stale_revision_records_only_one_conflict_for_each_operation() {
    let office = Office::new();
    let admin = office.admin();
    let created = run(&admin, submit(&admin, draft())).unwrap();
    let id = created.decisions[0].id.clone();
    let edit = Draft {
        id: Some(id.clone()),
        expected_revision: 1,
        ..draft()
    };
    let rejected = submit(
        &admin,
        Draft {
            body: "Não publicar esta revisão.".into(),
            ..edit.clone()
        },
    );
    run(
        &admin,
        submit(
            &admin,
            Draft {
                body: "Versão em vigor.".into(),
                ..edit
            },
        ),
    )
    .unwrap();
    for request in [
        rejected,
        Request::Withdraw {
            id: id.clone(),
            expected_revision: 1,
        },
    ] {
        assert!(matches!(run(&admin, request.clone()), Err(Error::Conflict)));
        assert!(matches!(run(&admin, request), Err(Error::Conflict)));
    }
    let response = run(&admin, Request::Status).unwrap();
    assert_eq!(response.sequence, 2);
    assert_eq!(response.decisions[0].body, "Versão em vigor.");
    let db = Connection::open(path(office.root.path())).unwrap();
    let records=db.prepare("SELECT operation,expected,observed FROM conflicts WHERE id=? AND actor='ana' ORDER BY operation")
        .unwrap().query_map([id],|row|Ok((row.get::<_,String>(0)?,row.get::<_,i64>(1)?,row.get::<_,i64>(2)?)))
        .unwrap().collect::<Result<Vec<_>,_>>().unwrap();
    assert_eq!(
        records,
        vec![("publish".into(), 1, 2), ("withdraw".into(), 1, 2)]
    );
}

#[test]
fn decomposed_accents_preserve_complete_search_terms() {
    let office = Office::new();
    let admin = office.admin();
    let proposal = Draft {
        title: "Revisão".into(),
        ..draft()
    };
    run(&admin, submit(&admin, proposal)).unwrap();
    let result = run(&admin, query("revisa\u{0303}o")).unwrap();
    assert_eq!(result.decisions.len(), 1);
    assert_eq!(result.decisions[0].title, "Revisão");
}

#[test]
fn credential_labels_do_not_match_the_suffix_of_an_unrelated_word() {
    let text = "Use hotkey=ctrl no formulário.";
    let proposal = Draft {
        body: text.into(),
        ..draft()
    };
    validate(&proposal).unwrap();
    validate_query(text).unwrap();
    for private in [
        "key=valor",
        "key: exemplo",
        "API_KEY=valor",
        "SERVICE_TOKEN=valor",
        "accessToken: exemplo",
        "apiKey: exemplo",
        "clientSecret = exemplo",
        "dbPassword=exemplo",
    ] {
        assert!(matches!(validate_query(private), Err(Error::Invalid)));
        assert!(matches!(
            validate(&Draft {
                body: private.into(),
                ..draft()
            }),
            Err(Error::Invalid)
        ));
    }
}
