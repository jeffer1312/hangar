use hangar_resource_catalog::InactiveReason;
use serde_json::{Value, json};
use std::fs;

#[test]
fn expanded_skill_and_tool_preserve_the_instructions_and_the_complete_schema() {
    let home = tempfile::tempdir().unwrap();
    let folder = home.path().join(".hangar/current/skills/sample");
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("SKILL.md"),
        "---\r\nname: sample\r\ndescription: Resumo\r\n---\r\n## Uso\r\n\r\n1. Abra a página.\r\n",
    )
    .unwrap();
    let tool = json!({"name":"lookup","description":"Busca","inputSchema":{"type":"object","required":["id"],"properties":{"id":{"type":"integer"}}},"outputSchema":{"type":"string"}});
    let entry = hangar_resource_catalog::ToolEntry {
        tool: tool.clone(),
        inactive_reason: None,
        load: None,
    };
    let report = hangar_resource_catalog::inventory_entries(home.path(), &[entry]).unwrap();
    assert_eq!(report["skills"][0]["description"], "Resumo");
    assert_eq!(
        report["skills"][0]["details"],
        "## Uso\n\n1. Abra a página.\n"
    );
    let details: Value =
        serde_json::from_str(report["tools"][0]["details"].as_str().unwrap()).unwrap();
    assert_eq!(details, tool);
}

#[test]
fn skill_whose_header_closes_at_the_end_of_the_file_is_listed_without_instructions() {
    let home = tempfile::tempdir().unwrap();
    let folder = home.path().join(".hangar/current/skills/bare");
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("SKILL.md"),
        "---\nname: bare\ndescription: Só o cabeçalho\n---",
    )
    .unwrap();
    let report = hangar_resource_catalog::inventory_entries(home.path(), &[]).unwrap();
    assert_eq!(report["skills"][0]["name"], "bare");
    assert_eq!(report["skills"][0]["details"], "");
}

#[test]
fn inactive_resources_keep_their_estimates_and_explain_why_they_are_unavailable() {
    let home = tempfile::tempdir().unwrap();
    for name in ["orquestrar", "whatsapp", "hangar-preview"] {
        let folder = home.path().join(".hangar/current/skills").join(name);
        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: Resumo\n---\nInstruções\n"),
        )
        .unwrap();
    }
    hangar_optional_skills::write_orchestration_enabled(home.path(), false).unwrap();
    let tools = [hangar_resource_catalog::ToolEntry {
        tool: json!({"name": "whatsapp_chats", "description": "Lista conversas"}),
        inactive_reason: Some(InactiveReason::WhatsappNotInstalled),
        load: None,
    }];
    let report = hangar_resource_catalog::inventory_entries(home.path(), &tools).unwrap();
    let skills = report["skills"].as_array().unwrap();
    let skill = |name: &str| skills.iter().find(|item| item["name"] == name).unwrap();
    assert!(skill("hangar-preview").get("inactive_reason").is_none());
    assert_eq!(
        skill("orquestrar")["inactive_reason"],
        "orchestration_disabled"
    );
    assert_eq!(
        skill("whatsapp")["inactive_reason"],
        "whatsapp_not_installed"
    );
    assert!(skill("orquestrar")["catalog"].as_u64().unwrap() > 0);
    assert_eq!(
        report["tools"][0]["inactive_reason"],
        "whatsapp_not_installed"
    );
    assert!(report["tools"][0]["catalog"].as_u64().unwrap() > 0);

    hangar_optional_skills::write_orchestration_enabled(home.path(), true).unwrap();
    let refreshed = hangar_resource_catalog::inventory_entries(home.path(), &tools).unwrap();
    let orchestration = refreshed["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == "orquestrar")
        .unwrap();
    assert!(orchestration.get("inactive_reason").is_none());

    let entries = [
        hangar_resource_catalog::ToolEntry {
            tool: json!({"name": "webhooks", "description": "Pontes públicas"}),
            inactive_reason: Some(InactiveReason::ConnectNotLinked),
            load: Some(180),
        },
        hangar_resource_catalog::ToolEntry {
            tool: json!({"name": "remote_read", "description": "Lê arquivo remoto"}),
            inactive_reason: Some(InactiveReason::NoPeersConfigured),
            load: Some(320),
        },
    ];
    let with_entries = hangar_resource_catalog::inventory_entries(home.path(), &entries).unwrap();
    assert_eq!(with_entries["tools"][0]["inactive_reason"], "connect_not_linked");
    assert_eq!(with_entries["tools"][0]["load"], 180);
    assert_eq!(with_entries["tools"][1]["inactive_reason"], "no_peers_configured");
    assert_eq!(with_entries["tools"][1]["load"], 320);
}
