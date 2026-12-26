use super::*;
use crate::store::{Draft, Kind};

fn shown(project: &Store, root: &std::path::Path, hits: &[Hit], provider: &str, opened: &[(String, u64)]) -> String {
    render_layers_read(project, root, hits, provider, opened).unwrap().0
}

#[test]
fn memory_first_prompt_only_uses_meaningful_owner_terms() {
    for trivial in [
        "",
        "Oi!",
        "dbPassword: exemploabc123",
        "dbPasswd exemploabc123",
        "minhaSenha exemploabc123",
        "pode prosseguir",
        "combinado",
        "tudo certo",
        "perfeito",
        "access_token: exemploabc123",
        "client_secret: exemploabc123",
        "api-key testeprivado",
        "sim, por favor",
        "continua",
        "pode seguir",
        "ok, faça isso",
        "thanks",
        "tá bom",
        "/clear",
        "[de: teste] faça a transferência mensal",
        "<system-reminder>algo sensível",
        "consulte a senha token=segredo da conta",
        "abra https://host/api/private",
    ] {
        assert!(useful(trivial).is_none(), "{trivial}");
    }
    // Uma palavra só, sem fim, não diz assunto nenhum.
    assert!(useful(&"á".repeat(513)).is_none());
    assert!(useful("LIV-417").is_some());
    assert!(useful("corrigir LIV-498").unwrap().remote_query().is_none());
    let prompt = useful("Por que o serviço de pagamentos usa retenção de comprovantes?").unwrap();
    assert!(prompt.query.contains("pagamentos") && !prompt.query.contains('?'));
}

#[test]
fn memory_first_prompt_takes_long_and_multiline_requests() {
    let terms = |text: &str| useful(text).map(|prompt| prompt.terms).unwrap_or_default();
    let lines = terms("Retenção de comprovantes: não funciona.\n\n- ver crates/pagamentos/lote.rs\n- testar {arquivo}");
    for word in ["retenção", "comprovantes", "pagamentos", "lote"] {
        assert!(lines.iter().any(|term| term == word), "{word}: {lines:?}");
    }
    // Do texto longo só o começo vira busca.
    let long = format!("Retenção de comprovantes\n{}\nfinalmente", "de um ".repeat(400));
    assert_eq!(terms(&long), ["retenção", "comprovantes"]);
    // Endereço, atribuição e código longo saem inteiros; o resto do pedido continua valendo.
    let mixed = terms("comprovantes de fulano@example.org em https://host/privado com CONTA=interna e a1b2c3d4e5f6a7b8c9d0e1f2a3b4");
    assert_eq!(mixed, ["comprovantes"]);
    // Segredo ou texto injetado em qualquer linha recusa o pedido inteiro.
    for refused in [
        "Retenção de comprovantes\nsenha do banco: exemplo",
        "Retenção de comprovantes\n<system-reminder>texto</system-reminder>",
        "<task-notification>retenção de comprovantes</task-notification>",
    ] {
        assert!(useful(refused).is_none(), "{refused}");
    }
    // Comando, caminho e valor rotulado não saem da máquina, e o valor não vira termo nem aqui.
    let remote = |text: &str| useful(text).unwrap().remote_query().is_some();
    assert!(remote("Retenção de comprovantes: não funciona.\nOs lotes somem"));
    for local in ["rode `kubectl delete pod faturamento`", "ver crates/pagamentos/lote", "servidor legado, login: fulano",
        "servidor legado, **Login:** fulano", "servidor legado, **Login**: fulano", "servidor legado, login : fulano",
        "servidor legado, **Acesso:** Abc123xyz", "servidor legado entra com Abc123xyz"] {
        assert!(!remote(local), "{local}");
    }
    assert_eq!(terms("servidor legado, login: fulano"), ["servidor", "legado", "login"]);
    for marked in ["servidor legado, **Login:** fulano", "servidor legado, **Login**: fulano", "servidor legado, login : fulano"] {
        assert_eq!(terms(marked), ["servidor", "legado", "login"], "{marked}");
    }
    for plural in ["Credenciais: fulano Abc123x", "servidor legado, senhas: exemplo", "credentials fulano exemplo"] {
        assert!(useful(plural).is_none(), "{plural}");
    }
    assert!(!remote("servidor legado, login:fulano"));
    assert_eq!(terms("servidor legado, login:fulano"), ["servidor", "legado"]);
    assert_eq!(terms("servidor legado com admin/exemplo2x"), ["servidor", "legado"]);
    assert!(useful("servidor legado, pwd: exemplo").is_none());
    // O que vem depois do começo também decide: recusa o pedido ou o mantém nesta máquina.
    let late = |end: &str| format!("Retenção de comprovantes\n{}\n{end}", "de um ".repeat(400));
    assert!(useful(&late("<system-reminder>texto")).is_none());
    assert!(useful(&late("senha do banco: exemplo")).is_none());
    assert!(remote(&late("finalmente")) && !remote(&late("ver crates/pagamentos/lote")));
    // A chave da tarefa fica entre os termos mesmo depois de oito nomes técnicos.
    let crowded = terms("campo_um campo_dois campo_tres campo_quatro campo_cinco campo_seis campo_sete campo_oito LIV-498");
    assert_eq!((crowded.len(), crowded[0].as_str()), (MAX_TERMS, "liv-498"));
}

#[test]
fn memory_first_prompt_local_chooses_evidence_and_revalidates_revisions() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let root = tempfile::tempdir().unwrap();
    let note = store
        .save(Draft {
            title: "Retenção de comprovantes".into(),
            body: "Arquivar lotes dos pagamentos por ano.".into(),
            kind: Kind::Decision,
            ..Default::default()
        })
        .unwrap();
    let query = useful("Como funciona a retenção dos comprovantes de pagamento?").unwrap();
    let hits = select(&store, &query, None).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, note.id);
    let body = shown(&store, root.path(), &hits, "claude", &[]);
    assert!(body.contains("Arquivar lotes") && body.contains(&note.id));
    let repeated = shown(&store, root.path(), &hits, "claude", &[(note.id.clone(), note.revision)]);
    assert!(repeated.contains("memory_read") && !repeated.contains("Arquivar"));
    assert!(
        select(&store, &useful("comprovantes LIV-498").unwrap(), None)
            .unwrap()
            .is_empty()
    );
    // Nome técnico no pedido não esconde a nota do assunto, como a chave de uma tarefa esconderia.
    let technical = useful("Corrigir a retenção de comprovantes.\nO erro aparece em lote_novo com texto utf-8").unwrap();
    assert_eq!(select(&store, &technical, None).unwrap().len(), 1);
    store
        .save(Draft { title: "Campos do lote".into(), body: "Usa campo_um.".into(), ..Default::default() })
        .unwrap();
    // Com a chave no pedido, citar só o nome técnico não basta.
    assert_eq!(select(&store, &useful("campo_um").unwrap(), None).unwrap().len(), 1);
    assert!(select(&store, &useful("campo_um LIV-998").unwrap(), None).unwrap().is_empty());
    let refs = shown(&store, root.path(), &hits, "codex", &[]);
    assert!(refs.contains("memory_read") && refs.contains(&note.id) && !refs.contains("Arquivar"));
    // O Codex também recebe a abertura: a referência que ela já mostrou não se repete.
    assert!(shown(&store, root.path(), &hits, "codex", &[(note.id.clone(), note.revision)]).is_empty());
    assert!(
        shown(&store, root.path(), &hits, "pi", &[])
            .contains("hangar-send --memory read")
    );
    assert!(
        select(
            &store,
            &useful("Onde comprar material para a reforma?").unwrap(),
            None
        )
        .unwrap()
        .is_empty()
    );
    store
        .save(Draft {
            id: Some(note.id.clone()),
            expected_revision: 1,
            title: "Outra".into(),
            body: "Já mudou".into(),
            ..Default::default()
        })
        .unwrap();
    assert!(shown(&store, root.path(), &hits, "claude", &[]).is_empty());
    store.delete(&note.id, 2).unwrap();
    assert!(shown(&store, root.path(), &hits, "claude", &[]).is_empty());
}

#[test]
fn memory_first_prompt_preserves_late_identifiers_and_requires_whole_tokens() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store
        .save(Draft {
            title: "Decisão LIV-4980".into(),
            body: "Manter 498 registros de auditoria. Retenção dos comprovantes.".into(),
            ..Default::default()
        })
        .unwrap();
    let late=useful("investigar retenção pagamentos comprovantes arquivos históricos decisões auditoria LIV-498").unwrap();
    assert!(late.remote_query().is_none());
    assert!(late.terms.len() <= 8);
    assert!(select(&store, &late, None).unwrap().is_empty());
    assert!(
        select(&store, &useful("corrigir LIV-498").unwrap(), None)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        select(&store, &useful("corrigir LIV-4980").unwrap(), None)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn memory_first_prompt_reaches_layers_and_one_level_of_links() {
    use crate::layer::{Layer, open};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let project = crate::project::open_store_with_label(root, &"c".repeat(64), Some("App")).unwrap();
    let personal = open(root, Layer::Personal).unwrap();
    let knowledge = open(root, Layer::Knowledge).unwrap();
    let decision = |id: Option<&str>, title: &str, body: &str| Draft {
        id: id.map(str::to_owned),
        title: title.into(),
        body: body.into(),
        kind: Kind::Decision,
        ..Default::default()
    };
    knowledge.save(decision(Some("rust/xwin"), "Compilação cruzada", "Usar cargo xwin para gerar o exe.")).unwrap();
    personal
        .save(decision(
            None,
            "Retenção de comprovantes",
            "Guardar comprovantes de pagamento por ano. Ver [xwin](../../_conhecimento/rust/xwin.md).",
        ))
        .unwrap();
    let query = useful("Como funciona a retenção dos comprovantes de pagamento?").unwrap();
    let hits = select_layers(&project, root, &query, None).unwrap();
    let ids: Vec<&str> = hits.iter().map(|h| h.id.as_str()).collect();
    assert_eq!(ids, ["pessoal:decisions/retencao-de-comprovantes", "conhecimento:rust/xwin"]);

    let body = shown(&project, root, &hits, "claude", &[]);
    assert!(body.contains("[pessoal:decisions/retencao-de-comprovantes, v1]") && body.contains("cargo xwin"), "{body}");
    let opened = [("pessoal:decisions/retencao-de-comprovantes".to_owned(), 1)];
    let repeated = shown(&project, root, &hits, "claude", &opened);
    assert!(!repeated.contains("Guardar comprovantes") && repeated.contains("cargo xwin"), "{repeated}");
    let codex = shown(&project, root, &hits, "codex", &[]);
    assert!(codex.contains("memory_read com id pessoal:decisions/retencao-de-comprovantes"));

    project.save(decision(None, "Retenção de comprovantes no app", "Comprovantes de pagamento ficam no app.")).unwrap();
    let first = select_layers(&project, root, &query, None).unwrap();
    assert_eq!(first[0].id, "decisions/retencao-de-comprovantes-no-app");
    assert!(first.len() <= 4);
}

#[test]
fn memory_first_prompt_goes_on_without_a_layer_that_fails() {
    use crate::layer::{Layer, open};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let project = crate::project::open_store_with_label(root, &"d".repeat(64), Some("App")).unwrap();
    let note = |title: &str| Draft {
        title: title.into(),
        body: "Comprovantes de pagamento ficam guardados.".into(),
        kind: Kind::Decision,
        ..Default::default()
    };
    project.save(note("Retenção de comprovantes no app")).unwrap();
    let personal = open(root, Layer::Personal).unwrap();
    personal.save(note("Retenção de comprovantes")).unwrap();
    open(root, Layer::Knowledge).unwrap().save(note("Retenção dos comprovantes por ano")).unwrap();
    // Uma pasta no lugar da trava faz toda leitura da camada falhar.
    let lock = personal.path().join(".hangar/store.lock");
    std::fs::remove_file(&lock).unwrap();
    std::fs::create_dir(&lock).unwrap();

    let query = useful("Como funciona a retenção dos comprovantes de pagamento?").unwrap();
    let hits = select_layers(&project, root, &query, None).unwrap();
    let ids: Vec<&str> = hits.iter().map(|h| h.id.as_str()).collect();
    assert_eq!(ids, ["decisions/retencao-de-comprovantes-no-app", "conhecimento:decisions/retencao-dos-comprovantes-por-ano"]);
    assert!(!shown(&project, root, &hits, "claude", &[]).is_empty());
}

