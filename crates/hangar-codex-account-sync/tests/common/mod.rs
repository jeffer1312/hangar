//! Par de contas do Codex, origem e destino, dos testes de preparo.
use hangar_codex_account_sync::Paths;
use serde_json::Value;
use std::path::PathBuf;

pub struct Fixture {
    pub directory: tempfile::TempDir,
    pub source: PathBuf,
    pub destination: PathBuf,
}
impl Fixture {
    pub fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        // A identidade persistida é canônica; o nome curto de TEMP não é a chave da conta.
        let root =
            hangar_core::fs::without_verbatim(std::fs::canonicalize(directory.path()).unwrap());
        let source = root.join(".codex");
        let destination = root.join(".codex-work");
        std::fs::create_dir(&source).unwrap();
        std::fs::create_dir(&destination).unwrap();
        Self {
            directory,
            source,
            destination,
        }
    }
    pub fn paths(&self) -> Paths<'_> {
        Paths {
            home: self.directory.path(),
            source: &self.source,
            destination: &self.destination,
        }
    }
    pub fn source(&self, name: &str, data: &str) {
        let path = self.source.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, data).unwrap();
    }
    pub fn target(&self, name: &str, data: &str) {
        let path = self.destination.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, data).unwrap();
    }
    pub fn config(&self, name: &str) -> Value {
        toml::from_str(&std::fs::read_to_string(self.destination.join(name)).unwrap()).unwrap()
    }
}
pub fn has(value: &Value, code: &str) -> bool {
    value["issues"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["code"] == code)
}
