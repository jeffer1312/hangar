//! O Sonho esquece os projetos que a memória esqueceu: a escolha e os cursores deles saem do estado.
use super::{Paths, RUNNING, with_state_lock};
use crate::routes::AppState;
use hangar_dream::state::State;

/// `Ok(false)` com rodada em andamento: ela grava o estado inteiro que leu no começo e desfaria a
/// limpeza, então quem chama tenta de novo na volta seguinte.
pub(crate) fn forget_projects(st: &AppState, ids: &[String]) -> Result<bool, String> {
    with_state_lock(|| {
        if RUNNING.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
            return Ok(false);
        }
        let path = Paths::of(st).state();
        let mut state = State::load(&path).map_err(|e| format!("dream_state_unreadable: {e}"))?;
        let before = state.clone();
        for id in ids {
            let key = format!("memory:{id}");
            let cursor = format!("{key}/");
            state.projects.remove(&key);
            state.cursors.retain(|name, _| !name.starts_with(&cursor));
        }
        if state != before {
            state.save(&path).map_err(|e| format!("dream_io: {e}"))?;
        }
        Ok(true)
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::{TESTS, state};
    use super::*;

    #[tokio::test]
    async fn forgetting_drops_the_project_and_its_cursors_but_waits_for_the_round() {
        let _t = TESTS.lock().await;
        let home = tempfile::tempdir().unwrap();
        let st = state(home.path());
        let (a, b) = ("a".repeat(64), "b".repeat(64));
        let mut saved = State::default();
        saved.projects.insert(format!("memory:{a}"), Default::default());
        saved.projects.insert(format!("memory:{b}"), Default::default());
        saved.cursors.insert(format!("memory:{a}/decisions/regra"), 3);
        saved.cursors.insert(format!("memory:{b}/decisions/outra"), 4);
        saved.cursors.insert("notebook/sessao.jsonl".into(), 5);
        let path = Paths::of(&st).state();
        saved.save(&path).unwrap();

        *RUNNING.lock().unwrap() = Some("20261218-010000-abcd".into());
        let during = forget_projects(&st, std::slice::from_ref(&a));
        *RUNNING.lock().unwrap() = None;
        assert_eq!(during, Ok(false));
        assert_eq!(State::load(&path).unwrap(), saved, "nada muda durante a rodada");

        assert_eq!(forget_projects(&st, std::slice::from_ref(&a)), Ok(true));
        let after = State::load(&path).unwrap();
        assert!(!after.projects.contains_key(&format!("memory:{a}")));
        assert!(after.projects.contains_key(&format!("memory:{b}")));
        assert_eq!(after.cursors.keys().cloned().collect::<Vec<_>>(), vec![format!("memory:{b}/decisions/outra"), "notebook/sessao.jsonl".to_owned()]);
    }
}
