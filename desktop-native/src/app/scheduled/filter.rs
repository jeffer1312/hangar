#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Filter {
    #[default]
    All,
    Active,
    Paused,
}

impl Filter {
    pub(super) fn includes(self, enabled: bool) -> bool {
        match self {
            Self::All => true,
            Self::Active => enabled,
            Self::Paused => !enabled,
        }
    }
}

/// A máquina `key` entra na lista com o filtro de máquina `chosen` (`None` = todas as máquinas).
pub(super) fn shows_machine(chosen: Option<&str>, key: &str) -> bool {
    chosen.is_none_or(|chosen| chosen == key)
}

#[cfg(test)]
mod tests {
    use super::{Filter, shows_machine};

    #[test]
    fn machine_filter_keeps_only_the_chosen_machine_and_all_keeps_every_one() {
        let rows = [("casa", "daily", true), ("vps", "backup", false), ("casa", "ci", false)];
        let shown = |machine: Option<&str>, filter: Filter| {
            rows.iter()
                .filter(|(key, _, enabled)| shows_machine(machine, key) && filter.includes(*enabled))
                .map(|(_, name, _)| *name)
                .collect::<Vec<_>>()
        };
        assert_eq!(shown(None, Filter::All), ["daily", "backup", "ci"]);
        assert_eq!(shown(Some("casa"), Filter::All), ["daily", "ci"]);
        assert_eq!(shown(Some("casa"), Filter::Paused), ["ci"]);
        assert_eq!(shown(Some("outra"), Filter::All), Vec::<&str>::new());
    }

    #[test]
    fn active_and_paused_filters_are_disjoint_and_all_keeps_both() {
        let rows = [("daily", true), ("release", false), ("ci", true)];
        let shown = |filter: Filter| {
            rows.iter()
                .filter(|(_, enabled)| filter.includes(*enabled))
                .map(|(name, _)| *name)
                .collect::<Vec<_>>()
        };
        assert_eq!(shown(Filter::All), ["daily", "release", "ci"]);
        assert_eq!(shown(Filter::Active), ["daily", "ci"]);
        assert_eq!(shown(Filter::Paused), ["release"]);
    }
}
