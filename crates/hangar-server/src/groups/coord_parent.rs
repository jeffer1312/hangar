//! Enriquecimento no lado do pai para retornos (`[de: <filha>] [filha] ...`) e recados diretos
//! (`[de: <filha>] ...` promovidos a `[filha-recado]`) quando o Beta "Nova coordenação" está ligado.
//! Roda na máquina do pai (tanto para filha local via `write_input_entry` quanto para filha remota
//! via `POST /api/sessions/{name}/input`, incluindo pai adormecido/abrindo/unowned), garantindo que
//! a contagem de irmãs ativas, a marcação de recado de filha e a injeção única das regras reflitam
//! o estado real visto pelo pai.
use crate::routes::AppState;
use hangar_api::session::SessionRow;
use hangar_delegation::coord_marker::{
    child_sender, coordinator_rules_text, parse_peer_header, promote_to_child_direct,
    promote_to_child_return, siblings_footer,
};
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

/// Função pura para enriquecer um retorno `[de: <filha>] [filha] ...` ou recado direto de filha
/// ligada (`[de: <filha>] ...`, promovido a `[filha-recado]` — ou `[filha]` quando `automatic_return`
/// indica retorno automático vindo de filha remota com Beta desligado).
/// Retorna `(texto_enriquecido, commit_pendente)` — o chamador confirma o commit apenas após entrega OK.
pub(crate) fn enrich_with_rows(
    beta: bool,
    parent_name: &str,
    text: &str,
    rows: Option<&[SessionRow]>,
    linked_children: &[String],
    automatic_return: bool,
    should_inject_rules: impl FnOnce(&str) -> bool,
) -> (String, Option<RulesCommit>) {
    if !beta || already_enriched(text) {
        return (text.to_owned(), None);
    }
    let already_tagged_sender = child_sender(text);
    let untagged_peer = if already_tagged_sender.is_none() {
        parse_peer_header(text).map(|(sender, _)| sender)
    } else {
        None
    };
    if already_tagged_sender.is_none() && untagged_peer.is_none() {
        return (text.to_owned(), None);
    }

    let (base_text, sender): (std::borrow::Cow<'_, str>, &str) = match already_tagged_sender {
        Some(sender) => (std::borrow::Cow::Borrowed(text), sender),
        None => {
            let Some(peer) = untagged_peer else {
                return (text.to_owned(), None);
            };
            let is_local_child = !peer.contains("::")
                && rows.is_some_and(|all| all.iter().any(|r| r.name == peer && r.linked_by.as_deref() == Some(parent_name)));
            let is_sidecar_child = linked_children.iter().any(|child| child == peer);
            if !is_local_child && !is_sidecar_child {
                return (text.to_owned(), None);
            }
            let promoted = if automatic_return {
                promote_to_child_return(text)
            } else {
                promote_to_child_direct(text)
            };
            match promoted {
                Some((promoted, s)) => (std::borrow::Cow::Owned(promoted), s),
                None => return (text.to_owned(), None),
            }
        }
    };

    let Some(all) = rows else {
        tracing::warn!(
            code = "coord_parent_rows_unavailable",
            parent = %parent_name,
            "nova coordenação: snapshot da lista indisponível ao enriquecer retorno da filha"
        );
        return (base_text.into_owned(), None);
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
        (format!("{base_text}\n\n{}\n{footer}", coordinator_rules_text()), commit)
    } else {
        (format!("{base_text}\n\n{footer}"), None)
    }
}

/// As filhas que o arquivo de grupo da mãe guarda, inclusive as de outra máquina, que não estão na lista daqui.
pub(super) async fn linked_children(st: &AppState, parent_name: &str) -> Vec<String> {
    linked_children_read(st, parent_name).await.unwrap_or_default()
}

/// `None`: o arquivo não foi lido, e não se sabe quem está ligado.
pub(super) async fn linked_children_read(st: &AppState, parent_name: &str) -> Option<Vec<String>> {
    let Some(groups) = &st.groups else { return Some(Vec::new()) };
    match groups.link(parent_name).await {
        Ok(Some(sidecar)) => Some(sidecar.linked_children),
        Ok(None) => Some(Vec::new()),
        Err(err) => {
            tracing::warn!(
                code = "coord_parent_sidecar_read_failed",
                parent = %parent_name,
                error = %err,
                "falha ao ler linked_children do pai"
            );
            None
        }
    }
}

/// Ponto de entrada usado no `/input` (incl. asleep/opening/unowned) e no `write_input_entry`.
pub(crate) async fn enrich_child_return(
    st: &AppState,
    parent_name: &str,
    text: &str,
    automatic_return: bool,
) -> (String, Option<RulesCommit>) {
    let beta = crate::coordination_beta::enabled(st);
    if !beta || already_enriched(text) || parse_peer_header(text).is_none() {
        return (text.to_owned(), None);
    }
    let snapshot = st.hub.observe().rows().or_else(|| st.list.last_rows());
    let rows = snapshot.as_deref().map(Vec::as_slice);
    // Só lê o sidecar do pai quando o recado ainda não tem tag `[filha]`/`[filha-recado]`
    // e não foi reconhecido como filha local no snapshot (cobre filhas remotas e boot frio).
    let needs_sidecar = child_sender(text).is_none()
        && parse_peer_header(text).is_some_and(|(peer, _)| {
            peer.contains("::")
                || !rows.is_some_and(|all| all.iter().any(|r| r.name == peer && r.linked_by.as_deref() == Some(parent_name)))
        });
    let linked_children = if needs_sidecar { linked_children(st, parent_name).await } else { Vec::new() };
    enrich_with_rows(beta, parent_name, text, rows, &linked_children, automatic_return, |life_key| {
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
        assert_eq!(enrich_with_rows(false, "pai", msg, None, &[], false, |_| true).0, msg);
        assert_eq!(enrich_with_rows(true, "pai", msg, None, &[], false, |_| true), (msg.to_owned(), None));
        let peer = "[de: par] [contrato] oi";
        assert_eq!(enrich_with_rows(true, "pai", peer, None, &[], false, |_| true).0, peer);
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
        let (first, commit) = enrich_with_rows(true, "pai", msg, Some(&rows), &[], false, |life| {
            needs_injection(&seen, "pai", life)
        });
        assert!(first.contains("[regras de coordenação]"));
        // Filha local homônima `api` não é ocultada pelo retorno remoto `casa::api`.
        assert!(first.contains("[coord: outras filhas ainda ativas aqui: api, filha-c]"));
        let commit = commit.expect("commit esperado na primeira entrega");

        // Antes de confirmar (simula entrega 503), a segunda tentativa ainda injeta regras.
        let (retry, retry_commit) = enrich_with_rows(true, "pai", msg, Some(&rows), &[], false, |life| {
            needs_injection(&seen, "pai", life)
        });
        assert!(retry.contains("[regras de coordenação]"));
        assert!(retry_commit.is_some());

        // Depois de confirmar, a entrega seguinte não repete as regras.
        record_injection(&mut seen, &commit.parent_name, &commit.life_key);
        let (second, second_commit) = enrich_with_rows(true, "pai", msg, Some(&rows), &[], false, |life| {
            needs_injection(&seen, "pai", life)
        });
        assert!(!second.contains("[regras de coordenação]"));
        assert!(second_commit.is_none());

        // Idempotente quando o rodapé já está no fim.
        assert_eq!(enrich_with_rows(true, "pai", &second, Some(&rows), &[], false, |_| true).0, second);
    }

    #[test]
    fn skips_rules_in_orq_group_even_for_non_arbiter_member() {
        let mut exec = row("exec-1", "idle", None, Some(vec!["arb"]), None);
        exec.pair_gid = Some("g-orq".into());
        let mut arb = row("arb", "idle", None, Some(vec!["exec-1"]), Some("arb"));
        arb.pair_gid = Some("g-orq".into());
        let rows = vec![exec, arb];
        let msg = "[de: casa::filha-remota] [filha] pronto";
        let (out, commit) = enrich_with_rows(true, "exec-1", msg, Some(&rows), &[], false, |_| true);
        assert!(!out.contains("[regras de coordenação]"));
        assert!(commit.is_none());
        assert!(out.contains("confira filhas em outras máquinas se houver"));
    }

    #[test]
    fn promotes_direct_send_from_local_and_remote_linked_child_and_ignores_horizontal_peer() {
        let rows = vec![
            row("pai", "idle", None, Some(vec!["web", "pss", "casa::ui", "par-horizontal"]), None),
            row("web", "working", Some("pai"), None, None),
            row("pss", "working", Some("pai"), None, None),
            row("par-horizontal", "idle", None, Some(vec!["pai"]), None),
        ];
        let direct = "[de: web] ANDAMENTO W1 entregue no commit 6057c794e";
        let (out, commit) = enrich_with_rows(true, "pai", direct, Some(&rows), &[], false, |_| true);
        assert!(out.starts_with("[de: web] [filha-recado] ANDAMENTO W1 entregue no commit 6057c794e"));
        assert!(out.contains("[regras de coordenação]"));
        assert!(out.contains("[coord: outras filhas ainda ativas aqui: pss]"));
        assert!(commit.is_some());

        // Filha remota registrada em `linked_children` do sidecar do pai também é promovida no lado do pai.
        let sidecar_children = vec!["casa::ui".to_owned()];
        let remote_direct = "[de: casa::ui] ANDAMENTO tela pronta";
        let (rem_out, rem_commit) = enrich_with_rows(true, "pai", remote_direct, Some(&rows), &sidecar_children, false, |_| true);
        assert!(rem_out.starts_with("[de: casa::ui] [filha-recado] ANDAMENTO tela pronta"));
        assert!(rem_out.contains("[regras de coordenação]"));
        assert!(rem_commit.is_some());

        // Retorno automático vindo de filha remota com Beta desligado preserva `[filha]` (Retorno), não `[filha-recado]`.
        let remote_auto = "[de: casa::ui] Concluí a entrega.";
        let (auto_out, _) = enrich_with_rows(true, "pai", remote_auto, Some(&rows), &sidecar_children, true, |_| false);
        assert!(auto_out.starts_with("[de: casa::ui] [filha] Concluí a entrega."));
        assert!(!auto_out.contains("[filha-recado]"));

        // Mesmo sem snapshot `rows` no boot frio, filha reconhecida pelo sidecar ainda recebe `[filha-recado]`.
        let (cold_out, cold_commit) = enrich_with_rows(true, "pai", remote_direct, None, &sidecar_children, false, |_| true);
        assert_eq!(cold_out, "[de: casa::ui] [filha-recado] ANDAMENTO tela pronta");
        assert!(cold_commit.is_none());

        // Par horizontal sem `linked_by == pai` nem em `linked_children` não é promovido nem enriquecido.
        let peer_msg = "[de: par-horizontal] contrato pronto";
        let (peer_out, peer_commit) = enrich_with_rows(true, "pai", peer_msg, Some(&rows), &sidecar_children, false, |_| true);
        assert_eq!(peer_out, peer_msg);
        assert!(peer_commit.is_none());

        // Já marcado como `[filha-recado]` não duplica a tag.
        let already = "[de: casa::ui] [filha-recado] ANDAMENTO pronto";
        let (dup_out, _) = enrich_with_rows(true, "pai", already, Some(&rows), &sidecar_children, false, |_| false);
        assert!(dup_out.starts_with("[de: casa::ui] [filha-recado] ANDAMENTO pronto"));
        assert!(!dup_out.contains("[filha-recado] [filha-recado]"));
    }
}
