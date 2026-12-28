//! Qual player o cartão mostra.

use crate::model::{Playback, Player, PlayerId};

/// Escolhe entre os players visíveis. A escolha manual que existe vence, mesmo com outro tocando;
/// sem ela, entre os que tocam, o último usado, senão o primeiro por `id`; ninguém tocando, o último
/// usado, senão o primeiro. `None` sem players visíveis.
pub(crate) fn pick_active(players: &[Player], manual: Option<&PlayerId>, last_used: Option<&PlayerId>) -> Option<PlayerId> {
    let visible: Vec<&Player> = players.iter().filter(|p| p.is_visible()).collect();
    let listed = |among: &[&Player], wanted: Option<&PlayerId>| wanted.filter(|w| among.iter().any(|p| p.id == **w)).cloned();
    let first = |among: &[&Player]| among.iter().map(|p| &p.id).min().cloned();
    if let Some(chosen) = listed(&visible, manual) {
        return Some(chosen);
    }
    let playing: Vec<&Player> = visible.iter().copied().filter(|p| p.playback == Playback::Playing).collect();
    let pool = if playing.is_empty() { &visible } else { &playing };
    listed(pool, last_used).or_else(|| first(pool))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::fixtures::{id, player};

    #[test]
    fn active_manual_that_exists_wins_over_one_playing() {
        let players = [player("a", Playback::Playing), player("b", Playback::Paused)];
        assert_eq!(pick_active(&players, Some(&id("b")), Some(&id("a"))), Some(id("b")));
    }

    #[test]
    fn active_manual_that_vanished_is_ignored() {
        let players = [player("a", Playback::Paused), player("b", Playback::Playing)];
        assert_eq!(pick_active(&players, Some(&id("sumiu")), None), Some(id("b")));
    }

    #[test]
    fn active_two_playing_and_last_used_paused_picks_first_playing_by_id() {
        let players = [player("c", Playback::Paused), player("b", Playback::Playing), player("a", Playback::Playing)];
        assert_eq!(pick_active(&players, None, Some(&id("c"))), Some(id("a")));
    }

    #[test]
    fn active_two_playing_with_last_used_among_them_picks_it() {
        let players = [player("a", Playback::Playing), player("b", Playback::Playing)];
        assert_eq!(pick_active(&players, None, Some(&id("b"))), Some(id("b")));
    }

    #[test]
    fn active_nobody_playing_picks_last_used_then_first() {
        let players = [player("a", Playback::Paused), player("b", Playback::Paused)];
        assert_eq!(pick_active(&players, None, Some(&id("b"))), Some(id("b")));
        assert_eq!(pick_active(&players, None, Some(&id("sumiu"))), Some(id("a")));
    }

    #[test]
    fn active_no_players_is_none() {
        assert_eq!(pick_active(&[], Some(&id("a")), Some(&id("a"))), None);
    }

    #[test]
    fn active_stopped_without_track_is_not_visible_nor_chosen() {
        let mut idle = player("a", Playback::Stopped);
        idle.track = None;
        assert!(!idle.is_visible());
        assert!(player("b", Playback::Stopped).is_visible());
        let mut paused = player("c", Playback::Paused);
        paused.track = None;
        assert!(paused.is_visible());

        assert_eq!(pick_active(&[idle.clone()], Some(&id("a")), Some(&id("a"))), None);
        assert_eq!(pick_active(&[idle, paused], None, None), Some(id("c")));
    }
}
