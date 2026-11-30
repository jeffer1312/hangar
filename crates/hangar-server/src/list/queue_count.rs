//! Quantas mensagens esperam a vez na fila do Hangar de cada sessão (as do painel "Na fila"), para a
//! linha da lista do dono.
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use hangar_api::session::SessionRow;

use crate::queue_feed::{Marker, marker};

/// Fila não se leu: só diário, a linha sai com zero.
pub(crate) const UNREADABLE: &str = "list_queue_unreadable";

/// Arquivo de estado da fila de cada entrada aberta no runtime (`RuntimeRegistry::queue_files`):
/// chave → (nome, caminho, início da vida).
pub(crate) type QueueFiles = BTreeMap<String, (String, PathBuf, f64)>;

/// Última contagem por arquivo: fila sem gravação nova desde o tique anterior não é relida.
#[derive(Default)]
pub(crate) struct QueueCounts { last: Mutex<HashMap<PathBuf, (Marker, f64, u32)>> }

impl QueueCounts {
    /// Lê disco: chamar fora do runtime. Sessão sem entrada no runtime fica com zero.
    pub(crate) fn fill(&self, rows: &mut [SessionRow], files: &QueueFiles) {
        let mut last = self.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut next = HashMap::new();
        for row in rows.iter_mut() {
            let Some((path, created)) = file_of(row, files) else { row.queue_waiting = 0; continue };
            let (waiting, keep) = count(&row.name, path, created, last.get(path));
            row.queue_waiting = waiting;
            if let Some(keep) = keep { next.insert(path.to_path_buf(), keep); }
        }
        // Só fica o que esta rodada viu: sessão fechada não segura memória.
        *last = next;
    }
}

/// A entrada da própria vida da linha; sem ela, a única com o mesmo nome.
fn file_of<'a>(row: &SessionRow, files: &'a QueueFiles) -> Option<(&'a Path, f64)> {
    let by_key = super::links::runtime_key(row.lifecycle_id.as_deref()).and_then(|key| files.get(key)).filter(|(name, ..)| *name == row.name);
    let (_, path, created) = by_key.or_else(|| {
        let mut named = files.values().filter(|(name, ..)| *name == row.name);
        let one = named.next()?;
        named.next().is_none().then_some(one)
    })?;
    Some((path.as_path(), *created))
}

/// O mesmo corte do painel e da drenagem (`waiting_ids`). A marca é a de antes da leitura: uma gravação
/// no meio dela faz o tique seguinte reler. Falha conta zero e não guarda a marca.
fn count(name: &str, path: &Path, created: f64, previous: Option<&(Marker, f64, u32)>) -> (u32, Option<(Marker, f64, u32)>) {
    let unreadable = |reason| { super::facts::note("rust.list_queue_unreadable", name, UNREADABLE.into(), reason); (0, None) };
    let mark = match marker(path) {
        Ok(Some(mark)) => mark,
        Ok(None) => return (0, None),
        Err(_) => return unreadable("a fila da sessão não se leu; a linha sai sem a contagem"),
    };
    if let Some(kept) = previous.filter(|(m, c, _)| *m == mark && *c == created) { return (kept.2, Some(*kept)); }
    let Ok(waiting) = crate::runtime::queue::waiting_in(path, created) else {
        return unreadable("a fila da sessão não se leu; a linha sai sem a contagem");
    };
    let n = u32::try_from(waiting).unwrap_or(u32::MAX);
    (n, Some((mark, created, n)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::protocol::ClockSample;
    use crate::runtime::queue::{Action, State, Store};
    use serde_json::json;

    fn row(name: &str, life: &str) -> SessionRow {
        serde_json::from_value(json!({"name": name, "provider": "claude", "lifecycle_id": life})).unwrap()
    }

    /// Esperando conta; reivindicada, entregue ou selada num lote não; e a contagem nova muda a assinatura.
    #[test]
    fn queue_waiting_counts_only_waiting_rows_and_changes_the_signature() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("runtime").join("k.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let clock = ClockSample { monotonic_s: 0.0, epoch_s: 10.0 };
        let mut store = Store::open(&path, &dir.path().join("projection"), State::new("k", 1, "s", vec![])).unwrap();
        for id in ["a", "b", "c", "d"] {
            store.exec(1, id, clock, Action::Append { text: format!("texto {id}"), delivered: false, ts: Some(10.0),
                pre_transcript: false, entry_id: Some(id.into()) }).unwrap();
        }
        let files: QueueFiles = BTreeMap::from([("k".to_owned(), ("s".to_owned(), path.clone(), 0.0))]);
        let counts = QueueCounts::default();
        let mut rows = vec![row("s", "k:k"), row("other", "k:x")];
        counts.fill(&mut rows, &files);
        assert_eq!((rows[0].queue_waiting, rows[1].queue_waiting), (4, 0), "sem entrada no runtime, zero");
        let four = super::super::sig::list_sig(&rows);

        store.exec(1, "claim", clock, Action::Claim { min_ts: 0.0, limit: Some(1), entry_id: Some("a".into()) }).unwrap();
        counts.fill(&mut rows, &files);
        assert_eq!(rows[0].queue_waiting, 3, "a reivindicada para entrega sai da conta");
        assert_ne!(four, super::super::sig::list_sig(&rows), "a contagem nova republica a lista");

        store.exec(1, "batch", clock, Action::ClaimBatch { min_ts: 0.0 }).unwrap();
        counts.fill(&mut rows, &files);
        assert_eq!(rows[0].queue_waiting, 0, "as seladas no lote não esperam mais");
        assert!(serde_json::to_value(&rows[0]).unwrap().get("queue_waiting").is_none(), "zero não vai ao JSON");

        // A de antes da vida não seria entregue: o corte é o do início da vida, como no painel.
        store.exec(1, "e", clock, Action::Append { text: "texto e".into(), delivered: false, ts: Some(10.0),
            pre_transcript: false, entry_id: Some("e".into()) }).unwrap();
        let later: QueueFiles = BTreeMap::from([("k".to_owned(), ("s".to_owned(), path.clone(), 50.0))]);
        counts.fill(&mut rows, &later);
        assert_eq!(rows[0].queue_waiting, 0);
        counts.fill(&mut rows, &files);
        assert_eq!(rows[0].queue_waiting, 1);
    }

    /// Fila ilegível não derruba a linha: zero, e a falha vai ao diário.
    #[test]
    fn unreadable_queue_counts_zero() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("k.json");
        std::fs::write(&path, b"{nao e json").unwrap();
        let files: QueueFiles = BTreeMap::from([("k".to_owned(), ("ilegivel-fila".to_owned(), path, 0.0))]);
        let mut rows = vec![row("ilegivel-fila", "k:k")];
        rows[0].queue_waiting = 7;
        QueueCounts::default().fill(&mut rows, &files);
        assert_eq!(rows[0].queue_waiting, 0);
        assert!(super::super::facts::notes_for("ilegivel-fila").iter().any(|code| code == UNREADABLE));
    }
}
