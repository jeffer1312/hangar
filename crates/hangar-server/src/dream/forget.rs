//! O Sonho esquece os projetos que a memória esqueceu: a escolha e os cursores deles saem do estado.
use super::round::private::PREFIX;
use super::{Paths, RUNNING, load_state, with_state_lock};
use crate::host::MemoryState;

/// `Ok(false)` com rodada em andamento: ela grava o estado inteiro que leu no começo e desfaria a
/// limpeza, então quem chama tenta de novo na volta seguinte.
pub(crate) fn forget_projects(st: &MemoryState, ids: &[String]) -> Result<bool, String> {
    with_state_lock(|| {
        if RUNNING.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
            return Ok(false);
        }
        let mut state = load_state(st)?;
        let before = state.clone();
        for id in ids {
            let key = format!("{PREFIX}{id}");
            let cursor = format!("{key}/");
            state.projects.remove(&key);
            state.cursors.retain(|name, _| !name.starts_with(&cursor));
            state.swept.retain(|name, _| !name.starts_with(&cursor));
            state.dropped.retain(|name, _| !name.starts_with(&cursor));
        }
        if state != before {
            state.save(&Paths::of(st).state()).map_err(|e| format!("dream_io: {e}"))?;
        }
        Ok(true)
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::{TESTS, state};
    use super::*;
    use hangar_dream::state::{Drops, State};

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
        saved.swept.insert(format!("memory:{a}/decisions/regra"), 3);
        saved.swept.insert(format!("memory:{b}/decisions/outra"), 4);
        saved.dropped.insert(format!("memory:{a}/decisions/regra"), Drops { revision: 3, rounds: 1 });
        saved.dropped.insert(format!("memory:{b}/decisions/outra"), Drops { revision: 4, rounds: 2 });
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
        assert_eq!(after.swept.keys().cloned().collect::<Vec<_>>(), vec![format!("memory:{b}/decisions/outra")]);
        assert_eq!(after.dropped.keys().cloned().collect::<Vec<_>>(), vec![format!("memory:{b}/decisions/outra")]);
    }

    #[tokio::test]
    async fn undoing_a_round_does_not_bring_a_forgotten_project_back() {
        let _t = TESTS.lock().await;
        let home = tempfile::tempdir().unwrap();
        let st = state(home.path());
        let (a, b) = ("a".repeat(64), "b".repeat(64));
        hangar_memory::forget::add(&st.hangar_dir.join("memory"), std::slice::from_ref(&a)).unwrap();
        State::default().save(&Paths::of(&st).state()).unwrap();
        let record = |id: &str| crate::dream::round::RunRecord {
            run_id: "20261218-010000-abcd".into(),
            project: format!("memory:{id}"),
            at: chrono::DateTime::from_timestamp(0, 0).unwrap(),
            cost_usd: 0.0,
            places: Vec::new(),
            cursors_before: [(format!("memory:{id}/decisions/regra"), Some(3))].into(),
            last_dream_before: None,
            deferred_before: Default::default(),
            swept: Vec::new(),
            dropped_before: [(format!("memory:{id}/decisions/regra"), Some(Drops { revision: 3, rounds: 2 }))].into(),
            dropped: Vec::new(),
            criteria_version: hangar_dream::run::review::CRITERIA_VERSION,
        };
        crate::dream::routes::reread_restored(&st, &[record(&a), record(&b)], true).unwrap();
        let after = State::load(&Paths::of(&st).state()).unwrap();
        assert_eq!(after.projects.keys().cloned().collect::<Vec<_>>(), vec![format!("memory:{b}")]);
        assert_eq!(after.cursors.keys().cloned().collect::<Vec<_>>(), vec![format!("memory:{b}/decisions/regra")]);
        // A conta das recusas volta com os cursores, e só no projeto que ainda existe.
        assert_eq!(after.dropped, std::collections::BTreeMap::from([(format!("memory:{b}/decisions/regra"), Drops { revision: 3, rounds: 2 })]));
    }
}
