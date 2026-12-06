//! Decisão pura da próxima conta ou harness após atingir limite de uso.

use hangar_quota_priority::Priority;

use crate::config::{Harness, LimitSwitchConfig};

/// Conta candidata avaliada pela decisão de troca por limite.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub credential_id: String,
    pub harness: Harness,
    pub label: String,
    pub logged_in: bool,
    pub spent: bool,
    pub max_pct: Option<f64>,
    /// `None`: a ordem sai só do `max_pct`.
    pub priority: Option<Priority>,
}

/// Resultado da decisão de troca automática ao bater o limite.
#[derive(Clone, Debug, PartialEq)]
pub enum Decision {
    Switch {
        target: Candidate,
        cross_harness: bool,
    },
    Stay(&'static str),
}

/// Escolhe o destino da troca automática com base na configuração, na conta atual e nas candidatas.
pub fn decide(
    config: &LimitSwitchConfig,
    current_harness: Harness,
    current_credential_id: &str,
    candidates: &[Candidate],
    full_pct: f64,
) -> Decision {
    if !config.enabled {
        return Decision::Stay("limit_switch_disabled");
    }

    if let Some(target) = best_in_harness(
        config,
        current_harness,
        current_credential_id,
        candidates,
        full_pct,
    ) {
        Decision::Switch {
            target,
            cross_harness: false,
        }
    } else if !config.allow_cross_harness {
        Decision::Stay("limit_switch_no_room")
    } else {
        match best_cross_harness(
            config,
            current_harness,
            current_credential_id,
            candidates,
            full_pct,
        ) {
            Some(target) => Decision::Switch {
                target,
                cross_harness: true,
            },
            None => Decision::Stay("limit_switch_no_room"),
        }
    }
}

fn best_cross_harness(
    config: &LimitSwitchConfig,
    current_harness: Harness,
    current_credential_id: &str,
    candidates: &[Candidate],
    full_pct: f64,
) -> Option<Candidate> {
    for &harness in &config.harness_order {
        if harness == current_harness {
            continue;
        }
        if let Some(target) =
            best_in_harness(config, harness, current_credential_id, candidates, full_pct)
        {
            return Some(target);
        }
    }
    None
}

fn best_in_harness(
    config: &LimitSwitchConfig,
    harness: Harness,
    current_credential_id: &str,
    candidates: &[Candidate],
    full_pct: f64,
) -> Option<Candidate> {
    let mut best_measured: Option<(&Candidate, Priority)> = None;
    let mut first_unread: Option<&Candidate> = None;

    for candidate in candidates {
        if candidate.harness != harness
            || !is_eligible(config, current_credential_id, candidate, full_pct)
        {
            continue;
        }

        match candidate.max_pct {
            Some(pct) => {
                let priority = candidate.priority.unwrap_or_else(|| Priority::from_usage(pct));
                if best_measured.is_none_or(|(_, best)| priority > best) {
                    best_measured = Some((candidate, priority));
                }
            }
            // Conta Claude sem cota lida fica fora, como na abertura (`quotas::suggestion`): ela pode estar cheia.
            None if harness == Harness::Claude => {}
            None => {
                if first_unread.is_none() {
                    first_unread = Some(candidate);
                }
            }
        }
    }

    best_measured
        .map(|(candidate, _)| candidate)
        .or(first_unread)
        .cloned()
}

fn is_eligible(
    config: &LimitSwitchConfig,
    current_credential_id: &str,
    candidate: &Candidate,
    full_pct: f64,
) -> bool {
    candidate.logged_in
        && !candidate.spent
        && candidate.credential_id != current_credential_id
        && !config
            .disabled_accounts
            .iter()
            .any(|id| id == &candidate.credential_id)
        && candidate
            .max_pct
            .is_none_or(|pct| pct.is_finite() && pct < full_pct)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL_PCT: f64 = 99.0;

    fn candidate(
        credential_id: &str,
        harness: Harness,
        logged_in: bool,
        spent: bool,
        max_pct: Option<f64>,
    ) -> Candidate {
        Candidate {
            credential_id: credential_id.to_owned(),
            harness,
            label: format!("label-{credential_id}"),
            logged_in,
            spent,
            max_pct,
            priority: None,
        }
    }

    #[test]
    fn decide_stays_when_disabled() {
        let config = LimitSwitchConfig {
            enabled: false,
            ..LimitSwitchConfig::default()
        };
        let candidates = vec![candidate(
            "claude:b",
            Harness::Claude,
            true,
            false,
            Some(10.0),
        )];

        assert_eq!(
            decide(&config, Harness::Claude, "claude:a", &candidates, FULL_PCT),
            Decision::Stay("limit_switch_disabled")
        );
    }

    #[test]
    fn decide_skips_same_account() {
        let config = LimitSwitchConfig::default();
        let candidates = vec![candidate(
            "claude:a",
            Harness::Claude,
            true,
            false,
            Some(5.0),
        )];

        assert_eq!(
            decide(&config, Harness::Claude, "claude:a", &candidates, FULL_PCT),
            Decision::Stay("limit_switch_no_room")
        );
    }

    #[test]
    fn decide_skips_disabled_accounts() {
        let config = LimitSwitchConfig {
            disabled_accounts: vec!["claude:b".to_owned()],
            ..LimitSwitchConfig::default()
        };
        let candidates = vec![
            candidate("claude:b", Harness::Claude, true, false, Some(5.0)),
            candidate("claude:c", Harness::Claude, true, false, Some(40.0)),
        ];

        assert_eq!(
            decide(&config, Harness::Claude, "claude:a", &candidates, FULL_PCT),
            Decision::Switch {
                target: candidates[1].clone(),
                cross_harness: false,
            }
        );
    }

    #[test]
    fn decide_skips_logged_out_and_spent_accounts() {
        let config = LimitSwitchConfig::default();
        let candidates = vec![
            candidate("claude:no-login", Harness::Claude, false, false, Some(0.0)),
            candidate("claude:spent", Harness::Claude, true, true, Some(0.0)),
        ];

        assert_eq!(
            decide(&config, Harness::Claude, "claude:a", &candidates, FULL_PCT),
            Decision::Stay("limit_switch_no_room")
        );
    }

    #[test]
    fn decide_skips_accounts_at_or_above_full_pct_and_non_finite() {
        let config = LimitSwitchConfig::default();
        let candidates = vec![
            candidate("claude:at-limit", Harness::Claude, true, false, Some(99.0)),
            candidate("claude:over", Harness::Claude, true, false, Some(100.0)),
            candidate("claude:nan", Harness::Claude, true, false, Some(f64::NAN)),
            candidate(
                "claude:inf",
                Harness::Claude,
                true,
                false,
                Some(f64::INFINITY),
            ),
            candidate(
                "claude:neg-inf",
                Harness::Claude,
                true,
                false,
                Some(f64::NEG_INFINITY),
            ),
        ];

        assert_eq!(
            decide(&config, Harness::Claude, "claude:a", &candidates, FULL_PCT),
            Decision::Stay("limit_switch_no_room")
        );
    }

    #[test]
    fn decide_prefers_same_harness_over_other_harness_with_more_room() {
        let config = LimitSwitchConfig::default();
        let candidates = vec![
            candidate("codex:free", Harness::Codex, true, false, Some(1.0)),
            candidate("claude:tight", Harness::Claude, true, false, Some(90.0)),
        ];

        assert_eq!(
            decide(&config, Harness::Claude, "claude:a", &candidates, FULL_PCT),
            Decision::Switch {
                target: candidates[1].clone(),
                cross_harness: false,
            }
        );
    }

    #[test]
    fn decide_picks_lowest_usage_within_same_harness() {
        let config = LimitSwitchConfig::default();
        let candidates = vec![
            candidate("claude:high", Harness::Claude, true, false, Some(80.0)),
            candidate("claude:low", Harness::Claude, true, false, Some(20.0)),
            candidate("claude:mid", Harness::Claude, true, false, Some(50.0)),
        ];

        assert_eq!(
            decide(&config, Harness::Claude, "claude:a", &candidates, FULL_PCT),
            Decision::Switch {
                target: candidates[1].clone(),
                cross_harness: false,
            }
        );
    }

    #[test]
    fn decide_prefers_the_claude_week_that_resets_first() {
        let config = LimitSwitchConfig::default();
        let week = |pct: f64, hours: f64| hangar_quota_priority::claude_priority(
            &[serde_json::json!({"rotulo": "7d", "pct": pct, "reset_ts": hours * 3600.0})], 0.0);
        let mut later = candidate("claude:later", Harness::Claude, true, false, Some(40.0));
        later.priority = week(40.0, 72.0);
        let mut soon = candidate("claude:soon", Harness::Claude, true, false, Some(70.0));
        soon.priority = week(70.0, 9.0);
        let candidates = vec![later, soon];

        assert_eq!(
            decide(&config, Harness::Claude, "claude:a", &candidates, FULL_PCT),
            Decision::Switch {
                target: candidates[1].clone(),
                cross_harness: false,
            }
        );
    }

    #[test]
    fn decide_follows_custom_harness_order_across_harnesses() {
        let config = LimitSwitchConfig {
            harness_order: vec![
                Harness::Kimi,
                Harness::Codex,
                Harness::Antigravity,
                Harness::Claude,
            ],
            ..LimitSwitchConfig::default()
        };
        let candidates = vec![
            candidate("agy:free", Harness::Antigravity, true, false, Some(5.0)),
            candidate("codex:busy", Harness::Codex, true, false, Some(70.0)),
            candidate("kimi:mid", Harness::Kimi, true, false, Some(50.0)),
        ];

        assert_eq!(
            decide(&config, Harness::Claude, "claude:a", &candidates, FULL_PCT),
            Decision::Switch {
                target: candidates[2].clone(),
                cross_harness: true,
            }
        );
    }

    #[test]
    fn decide_stays_when_cross_harness_is_disallowed() {
        let config = LimitSwitchConfig {
            allow_cross_harness: false,
            ..LimitSwitchConfig::default()
        };
        let candidates = vec![candidate(
            "antigravity:free",
            Harness::Antigravity,
            true,
            false,
            Some(10.0),
        )];

        assert_eq!(
            decide(&config, Harness::Claude, "claude:a", &candidates, FULL_PCT),
            Decision::Stay("limit_switch_no_room")
        );
    }

    #[test]
    fn decide_prefers_measured_quota_over_unread_in_same_harness() {
        let config = LimitSwitchConfig::default();
        let candidates = vec![
            candidate("claude:unread", Harness::Claude, true, false, None),
            candidate("claude:measured", Harness::Claude, true, false, Some(85.0)),
        ];

        assert_eq!(
            decide(&config, Harness::Claude, "claude:a", &candidates, FULL_PCT),
            Decision::Switch {
                target: candidates[1].clone(),
                cross_harness: false,
            }
        );
    }

    #[test]
    fn decide_falls_back_to_first_unread_logged_in_candidate() {
        let config = LimitSwitchConfig::default();
        let candidates = vec![
            candidate("kimi:no-login", Harness::Kimi, false, false, None),
            candidate("kimi:first-unread", Harness::Kimi, true, false, None),
            candidate("kimi:second-unread", Harness::Kimi, true, false, None),
        ];

        assert_eq!(
            decide(&config, Harness::Kimi, "kimi:a", &candidates, FULL_PCT),
            Decision::Switch {
                target: candidates[1].clone(),
                cross_harness: false,
            }
        );
    }

    #[test]
    fn decide_never_picks_a_claude_account_without_a_read_quota() {
        let config = LimitSwitchConfig {
            allow_cross_harness: false,
            ..LimitSwitchConfig::default()
        };
        let candidates = vec![candidate("claude:unread", Harness::Claude, true, false, None)];

        assert_eq!(
            decide(&config, Harness::Claude, "claude:a", &candidates, FULL_PCT),
            Decision::Stay("limit_switch_no_room")
        );
        assert_eq!(
            decide(&LimitSwitchConfig::default(), Harness::Codex, "codex:a", &candidates, FULL_PCT),
            Decision::Stay("limit_switch_no_room")
        );
    }

    #[test]
    fn decide_stays_with_no_room_when_no_candidate_is_eligible() {
        let config = LimitSwitchConfig::default();
        assert_eq!(
            decide(&config, Harness::Claude, "claude:a", &[], FULL_PCT),
            Decision::Stay("limit_switch_no_room")
        );
    }
}
