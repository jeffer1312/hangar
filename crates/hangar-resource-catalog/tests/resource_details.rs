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
    let report =
        hangar_resource_catalog::inventory(home.path(), std::slice::from_ref(&tool)).unwrap();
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
    fs::write(folder.join("SKILL.md"), "---\nname: bare\ndescription: Só o cabeçalho\n---").unwrap();
    let report = hangar_resource_catalog::inventory(home.path(), &[]).unwrap();
    assert_eq!(report["skills"][0]["name"], "bare");
    assert_eq!(report["skills"][0]["details"], "");
}
