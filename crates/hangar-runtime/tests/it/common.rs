//! Os arquivos gravados pelo Python e a comparação com eles.
use std::path::PathBuf;

use hangar_transcript::pyjson;
use serde_json::Value;

pub fn golden(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../backend/tests/fixtures/contract/golden").join(name);
    let raw = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    pyjson::loads_lossless(&raw).expect("golden é JSON")
}

/// Forma canônica para comparar: a mesma serialização dos dois lados, chaves ordenadas.
pub fn canon(v: &Value) -> String {
    pyjson::dumps(v, true)
}
