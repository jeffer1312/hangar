//! O quadro `sessions` da lista ao vivo: a lista inteira ou, para quem anunciou `list_delta=1`, o que mudou desde o
//! último retrato que a conexão recebeu. O par no app é o `packages/core/src/sessionList.ts`.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use hangar_api::session::SessionRow;
use serde_json::json;

/// O que um leitor vê da lista: o nome e o JSON de cada linha, na ordem dela.
#[derive(Clone, Debug)]
pub struct ListView { rev: Arc<str>, rows: Arc<Vec<(String, String)>> }

impl ListView {
    /// `rev` é só deste retrato: não se repete nem depois de o servidor reiniciar.
    pub fn new<'a>(rev: &str, rows: impl IntoIterator<Item = &'a SessionRow>) -> serde_json::Result<Self> {
        let rows: Vec<(String, String)> = rows.into_iter()
            .map(|row| serde_json::to_string(row).map(|json| (row.name.clone(), json)))
            .collect::<serde_json::Result<_>>()?;
        Ok(Self { rev: rev.into(), rows: Arc::new(rows) })
    }

    pub fn rev(&self) -> &str { &self.rev }

    pub fn same_rows(&self, other: &Self) -> bool { self.rows == other.rows }

    /// A lista inteira, no formato que todo cliente lê.
    pub fn array(&self) -> String {
        let rows: Vec<&str> = self.rows.iter().map(|(_, json)| json.as_str()).collect();
        format!("[{}]", rows.join(","))
    }

    /// Sem `last`, ou quando a diferença não é menor, sai a lista inteira, sem `base`.
    pub fn frame(&self, last: Option<&Self>) -> String {
        let array_len = self.rows.iter().map(|(_, json)| json.len() + 1).sum::<usize>() + 1;
        last.and_then(|last| self.delta(last)).filter(|delta| delta.len() < array_len)
            .unwrap_or_else(|| format!("{{\"seq\":{},\"rows\":{}}}", json!(&*self.rev), self.array()))
    }

    fn names(&self) -> impl Iterator<Item = &str> { self.rows.iter().map(|(name, _)| name.as_str()) }

    /// `None` com nome repetido, que não identifica a linha.
    fn delta(&self, base: &Self) -> Option<String> {
        let before: HashMap<&str, &str> = base.rows.iter().map(|(name, json)| (name.as_str(), json.as_str())).collect();
        let now: HashSet<&str> = self.names().collect();
        if before.len() != base.rows.len() || now.len() != self.rows.len() { return None; }
        let changed: Vec<&str> = self.rows.iter()
            .filter(|(name, json)| before.get(name.as_str()).copied() != Some(json.as_str()))
            .map(|(_, json)| json.as_str()).collect();
        let removed: Vec<&str> = base.names().filter(|name| !now.contains(name)).collect();
        // O cliente troca a linha no lugar e põe a nova no fim: a ordem só vai quando não é essa.
        let kept = base.names().filter(|name| now.contains(name)).chain(self.names().filter(|name| !before.contains_key(name)));
        let order = if kept.eq(self.names()) { String::new() } else { format!(",\"order\":{}", json!(self.names().collect::<Vec<_>>())) };
        Some(format!("{{\"base\":{},\"seq\":{},\"rows\":[{}],\"removed\":{}{order}}}",
            json!(&*base.rev), json!(&*self.rev), changed.join(","), json!(removed)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn rows(value: &Value) -> Vec<SessionRow> { serde_json::from_value(value.clone()).unwrap() }

    /// Os mesmos casos do `sessionList.test.ts` do core, com as linhas completas como o servidor as manda.
    #[test]
    fn frames_match_the_ones_the_app_applies() {
        let all: Value = serde_json::from_str(include_str!("../../../../packages/core/src/sessionList.fixtures.json")).unwrap();
        for case in all["cases"].as_array().unwrap() {
            let before = ListView::new("r1", &rows(&case["before"])).unwrap();
            let after = ListView::new("r2", &rows(&case["after"])).unwrap();
            let sent: Value = serde_json::from_str(&after.frame(Some(&before))).unwrap();
            let mut expected = case["frame"].clone();
            expected["rows"] = serde_json::to_value(rows(&case["frame"]["rows"])).unwrap();
            assert_eq!(sent, expected, "{}", case["name"]);
        }
    }

    #[test]
    fn the_array_is_the_list_every_client_already_reads() {
        let list = rows(&json!([{"name": "a", "status_line": "x \"y\" │ z"}, {"name": "b"}]));
        let view = ListView::new("r1", &list).unwrap();
        assert_eq!(view.array(), serde_json::to_string(&list).unwrap());
        assert_eq!(ListView::new("r1", &[]).unwrap().array(), "[]");
        let first: Value = serde_json::from_str(&view.frame(None)).unwrap();
        assert_eq!(first, json!({"seq": "r1", "rows": list}), "o primeiro quadro é a lista inteira, sem `base`");
    }
}
