//! Enriquecimento no lado do pai para retornos `[de: <filha>] [filha] ...` quando o Beta
//! "Nova coordenação" está ligado.
//! Roda na máquina do pai (tanto para filha local via `write_input_entry` quanto para filha remota
//! via `POST /api/sessions/{name}/input`, incluindo pai adormecido/abrindo/unowned), garantindo que
//! a contagem de irmãs ativas e a injeção única das regras reflitam o estado real visto pelo pai.
use crate::routes::AppState;
use hangar_api::session::SessionRow;
use hangar_delegation::coord_marker::{child_sender, coordinator_rules_text, siblings_footer};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

/// Rastreia `(parent_name -> life_key)` em que as regras curtas de coordenação já foram entregues.
static INJECTED_RULES: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

const MAX_TRACKED_PARENTS: usize = 512;

/// Alça para confirmar a injeção única das regras SOMENTE depois que a entrega no pai tiver sucesso.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RulesCommit {
    parent_name: String,
    life_key: String,
}

impl RulesCommit {
    pub(crate) fn confirm(self) {
        let mut seen = INJECTED_RULES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        record_injection(&mut seen, &self.parent_name, &self.life_key);
    }
}

fn parent_life_key(parent: &SessionRow, parent_name: &str) -> String {
    parent
        .jsonl
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| parent_name.to_owned())
}

fn needs_injection(seen: &HashMap<String, String>, parent_name: &str, life_key: &str) -> bool {
    seen.get(parent_name).map(String::as_str) != Some(life_key)
}

fn record_injection(seen: &mut HashMap<String, String>, parent_name: &str, life_key: &str) {
    if seen.len() >= MAX_TRACKED_PARENTS && !seen.contains_key(parent_name) {
        seen.clear();
    }
    seen.insert(parent_name.to_owned(), life_key.to_owned());
}

/// Só considera já enriquecido se o rodapé `[coord: ...]` estiver no fim do texto (não citado no corpo).
fn already_enriched(text: &str) -> bool {
    let trimmed = text.trim_end();
    if !trimmed.ends_with(']') {
        return false;
    }
    let last_line = trimmed.rsplit('\n').next().unwrap_or(trimmed);
    last_line.starts_with("[coord: ")
}

/// Função pura para enriquecer um retorno `[de: <filha>] [filha] ...` no lado do pai.
/// Retorna `(texto_enriquecido, commit_pendente)` — o chamador confirma o commit apenas após entrega OK.
pub(crate) fn enrich_with_rows(
    beta: bool,
    parent_name: &str,
    text: &str,
    rows: Option<&[SessionRow]>,
    should_inject_rules: impl FnOnce(&str) -> bool,
) -> (String, Option<RulesCommit>) {
    if !beta || already_enriched(text) {
        return (text.to_owned(), None);
    }
    let Some(sender) = child_sender(text) else {
        return (text.to_owned(), None);
    };
    let Some(all) = rows else {
        tracing::warn!(
            code = "coord_parent_rows_unavailable",
            parent = %parent_name,
            "nova coordenação: snapshot da lista indisponível ao enriquecer retorno da filha"
        );
        return (text.to_owned(), None);
    };
    let sender_is_remote = sender.contains("::");
    let parent_row = all.iter().find(|r| r.name == parent_name);
    let orq_groups = crate::list::reply::orq_groups(all.iter());
    let is_orq = parent_row.is_some_and(|r| {
        r.orq_arbiter.is_some()
            || r.pair_gid.as_deref().is_some_and(|g| {
                orq_groups.iter().any(|og| og == g)
                    || all.iter().any(|other| other.pair_gid.as_deref() == Some(g) && other.orq_arbiter.is_some())
            })
    });
    let has_remote_peers = sender_is_remote
        || parent_row
            .and_then(|r| r.pair_peers.as_ref())
            .is_some_and(|peers| peers.iter().any(|peer| peer.contains("::")));

    let mut active_local: Vec<String> = all
        .iter()
        .filter(|r| {
            r.linked_by.as_deref() == Some(parent_name)
                && (sender_is_remote || r.name != sender)
                && matches!(r.state.as_str(), "working" | "awaiting_input")
        })
        .map(|r| r.name.clone())
        .collect();
    active_local.sort();
    active_local.dedup();

    let footer = siblings_footer(&active_local, has_remote_peers);
    let commit = match parent_row {
        Some(row) if !is_orq => {
            let life_key = parent_life_key(row, parent_name);
            if should_inject_rules(&life_key) {
                Some(RulesCommit {
                    parent_name: parent_name.to_owned(),
                    life_key,
                })
            } else {
                None
            }
        }
        _ => None,
    };

    if commit.is_some() {
        (format!("{text}\n\n{}\n{footer}", coordinator_rules_text()), commit)
    } else {
        (format!("{text}\n\n{footer}"), None)
    }
}

/// Ponto de entrada usado no `/input` (incl. asleep/opening/unowned) e no `write_input_entry`.
pub(crate) fn enrich_child_return(st: &AppState, parent_name: &str, text: &str) -> (String, Option<RulesCommit>) {
    let beta = crate::coordination_beta::enabled(st);
    if !beta || already_enriched(text) || child_sender(text).is_none() {
        return (text.to_owned(), None);
    }
    let snapshot = st.hub.observe().rows().or_else(|| st.list.last_rows());
    let rows = snapshot.as_deref().map(Vec::as_slice);
    enrich_with_rows(beta, parent_name, text, rows, |life_key| {
        let seen = INJECTED_RULES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        needs_injection(&seen, parent_name, life_key)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(name: &str, state: &str, linked_by: Option<&str>, peers: Option<Vec<&str>>, orq: Option<&str>) -> SessionRow {
        serde_json::from_value(json!({
            "name": name,
            "provider": "claude",
            "state": state,
            "linked_by": linked_by,
            "pair_peers": peers,
            "orq_arbiter": orq,
            "jsonl": format!("/tmp/{name}.jsonl"),
        }))
        .unwrap()
    }

    #[test]
    fn skips_when_beta_off_or_not_child_channel_or_rows_missing() {
        let msg = "[de: filha-a] [filha] pronto";
        assert_eq!(enrich_with_rows(false, "pai", msg, None, |_| true).0, msg);
        assert_eq!(enrich_with_rows(true, "pai", msg, None, |_| true), (msg.to_owned(), None));
        let peer = "[de: par] [contrato] oi";
        assert_eq!(enrich_with_rows(true, "pai", peer, None, |_| true).0, peer);
    }

    #[test]
    fn injects_rules_only_after_commit_and_keeps_homonymous_local_sibling() {
        let rows = vec![
            row("pai", "idle", None, Some(vec!["filha-a", "api", "filha-c"]), None),
            row("filha-a", "idle", Some("pai"), None, None),
            row("api", "working", Some("pai"), None, None),
            row("filha-c", "awaiting_input", Some("pai"), None, None),
        ];
        let mut seen = HashMap::new();
        let msg = "[de: casa::api] [filha] citei [coord: exemplo] no diff";
        let (first, commit) = enrich_with_rows(true, "pai", msg, Some(&rows), |life| {
            needs_injection(&seen, "pai", life)
        });
        assert!(first.contains("[regras de coordenação]"));
        // Filha local homônima `api` não é ocultada pelo retorno remoto `casa::api`.
        assert!(first.contains("[coord: outras filhas ainda ativas aqui: api, filha-c]"));
        let commit = commit.expect("commit esperado na primeira entrega");

        // Antes de confirmar (simula entrega 503), a segunda tentativa ainda injeta regras.
        let (retry, retry_commit) = enrich_with_rows(true, "pai", msg, Some(&rows), |life| {
            needs_injection(&seen, "pai", life)
        });
        assert!(retry.contains("[regras de coordenação]"));
        assert!(retry_commit.is_some());

        // Depois de confirmar, a entrega seguinte não repete as regras.
        record_injection(&mut seen, &commit.parent_name, &commit.life_key);
        let (second, second_commit) = enrich_with_rows(true, "pai", msg, Some(&rows), |life| {
            needs_injection(&seen, "pai", life)
        });
        assert!(!second.contains("[regras de coordenação]"));
        assert!(second_commit.is_none());

        // Idempotente quando o rodapé já está no fim.
        assert_eq!(enrich_with_rows(true, "pai", &second, Some(&rows), |_| true).0, second);
    }

    #[test]
    fn skips_rules_in_orq_group_even_for_non_arbiter_member() {
        let mut exec = row("exec-1", "idle", None, Some(vec!["arb"]), None);
        exec.pair_gid = Some("g-orq".into());
        let mut arb = row("arb", "idle", None, Some(vec!["exec-1"]), Some("arb"));
        arb.pair_gid = Some("g-orq".into());
        let rows = vec![exec, arb];
        let msg = "[de: casa::filha-remota] [filha] pronto";
        let (out, commit) = enrich_with_rows(true, "exec-1", msg, Some(&rows), |_| true);
        assert!(!out.contains("[regras de coordenação]"));
        assert!(commit.is_none());
        assert!(out.contains("confira filhas em outras máquinas se houver"));
    }
}
