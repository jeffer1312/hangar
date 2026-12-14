#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Scope {
    pub name: String,
    pub life: String,
}

pub(super) fn private_scope(
    name: &str,
    life: Option<&str>,
    shared: bool,
    transferring: bool,
) -> Option<Scope> {
    let life = life.filter(|id| !id.trim().is_empty())?;
    (!shared && !transferring && !name.trim().is_empty()).then(|| Scope {
        name: name.to_owned(),
        life: life.to_owned(),
    })
}

pub(super) fn accept_project(current: &mut Option<String>, incoming: Option<&str>) -> bool {
    let Some(key) = incoming.filter(|key| !key.is_empty()) else {
        return false;
    };
    current.get_or_insert_with(|| key.to_owned()) == key
}

#[cfg(test)]
mod tests {
    use super::{accept_project, private_scope};

    #[test]
    fn memory_scope_is_fixed_until_reload() {
        let mut current = None;
        assert!(accept_project(&mut current, Some("original")));
        assert!(!accept_project(&mut current, Some("outro")));
        assert!(!accept_project(&mut current, None));
        assert_eq!(current.as_deref(), Some("original"));
        assert!(!accept_project(&mut None, Some("")));
    }

    #[test]
    fn memory_scope_needs_a_private_live_session() {
        let first = private_scope("a", Some("1"), false, false).expect("sessão privada");
        assert_ne!(Some(first), private_scope("a", Some("2"), false, false));
        assert!(private_scope("a", Some("1"), true, false).is_none());
        assert!(private_scope("a", Some("1"), false, true).is_none());
        assert!(private_scope("a", Some(""), false, false).is_none());
        assert!(private_scope("a", None, false, false).is_none());
    }
}
