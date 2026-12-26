//! Os casos capturados do Python da base (`tests/contract/*.json`, copiados da captura R4 em
//! `contract/pacote/`) rodados contra `tailscale-dns-name`: código, stdout e stderr.
use std::path::Path;

use hangar_install_setup::tailscale;
use serde_json::Value;

fn captures(prefix: &str) -> Vec<(String, Value)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/contract");
    let mut found: Vec<(String, Value)> = std::fs::read_dir(&dir).unwrap().map(|entry| entry.unwrap().path())
        .filter(|path| path.file_name().unwrap().to_string_lossy().starts_with(prefix))
        .map(|path| {
            let data: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            (data["case"].as_str().unwrap().to_owned(), data)
        }).collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(!found.is_empty(), "nenhuma captura {prefix}");
    found
}

#[test]
fn tailscale_dns_name_matches_the_python_captures() {
    for (case, data) in captures("tailscale__") {
        let status = &data["harness"]["stub_config"]["tailscale"]["status"];
        // Sem `tailscale` instalado, o pipe entrega a entrada vazia.
        let stdin = status["stdout"].as_str().unwrap_or("");
        let printed = data["output"]["stdout"]["text"].as_str().unwrap();
        let name = printed.lines().find_map(|line| line.strip_prefix("nome=[")?.strip_suffix(']'));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = tailscale::run(&[], stdin.as_bytes(), &mut out, &mut err);
        match name {
            Some(name) => {
                assert_eq!((code, String::from_utf8(out).unwrap()), (0, format!("{name}\n")), "{case}");
            }
            None => {
                assert!(printed.contains("Tailscale sem login"), "{case}: {printed}");
                assert_eq!((code, out.len()), (1, 0), "{case}");
            }
        }
        assert!(err.is_empty(), "{case}: stderr");
    }
}
