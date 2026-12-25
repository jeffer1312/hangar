//! A observação das entradas do terminal mora em `hangar-telemetry-marks`; aqui fica quem diz se a sessão é só do dono.
pub(crate) use hangar_telemetry_marks::terminal::{
    Watch, answer, changed, codex, codex_history, codex_thread, dispatch, guest_input, initial, new_antigravity,
};

pub(crate) fn owner_in(st: &crate::routes::AppState, name: &str) -> bool {
    if st.share_unavailable || st.login_guests.opening_owner(name).is_some()
        || st.login_guests.store.seen_by_any_guest(name, None).unwrap_or(true)
        || st.share.as_ref().is_some_and(|share| share.store.unreadable() || share.pairs.unreadable()
            || share.store.session_has_active(name) || !share.pairs.by_local(name).is_empty())
    {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_source_terminal_guest_or_share() {
        let home = tempfile::tempdir().unwrap();
        let mut st = super::super::test_app_state(home.path(), true);
        let dirs = crate::list::discover_other::Dirs { home: home.path().into(), claude: home.path().join(".claude"),
            codex_home: home.path().join(".codex"), pi_sessions: home.path().join("pi"), omp_config: home.path().join("omp"),
            omp_agent: home.path().join("omp/agent"), kimi_home: home.path().join("kimi") };
        st.login_guests = std::sync::Arc::new(crate::login_guests::Service::uninitialized(home.path(), &dirs.claude));
        st.share = None;
        st.share_unavailable = true;
        assert!(!owner_in(&st, "local"));
        st.share_unavailable = false;
        st.share = crate::share::from_env(Some(home.path().join("shares.json")), Some(&dirs), "missing-test-mux".into(), None);
        assert!(owner_in(&st, "local"));
        st.login_guests.hold_opening("local", "externo");
        assert!(!owner_in(&st, "local"));
        st.login_guests.release_opening("local");
        st.share.as_ref().unwrap().store.create("local", None, crate::share::store::Kind::Pair, false).unwrap();
        assert!(!owner_in(&st, "local"));
    }
}
