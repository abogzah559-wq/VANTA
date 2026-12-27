//! Which player is shown. Choosing one sends no playback command. Only a
//! player that starts playing takes over; a change of its track or of its
//! buttons does not.
//!
//! A port of Muelle 0.1.34's `apps/dock/src/media/selection.rs` (MIT), with
//! its tests.

/// A player as the selection sees it.
#[derive(Clone, Copy, Default)]
pub(super) struct Candidate {
    pub id: u64,
    /// It has a track open: playing, paused or changing.
    pub available: bool,
    pub playing: bool,
    /// The order in which it last started playing.
    pub started: u64,
}

impl Candidate {
    /// Records the player's state; whether it has just started playing.
    pub fn observe(&mut self, available: bool, playing: bool, order: u64) -> bool {
        let started = playing && !self.playing;
        if started {
            self.started = order;
        }
        self.available = available;
        self.playing = playing;
        started
    }
}

/// The player shown, and the one chosen by hand while that choice holds.
#[derive(Default)]
pub(super) struct Selection {
    pub selected: Option<u64>,
    manual: Option<(u64, u64)>,
}

impl Selection {
    /// Chooses `id` by hand, at `order`, if it is available.
    pub fn select(&mut self, id: u64, order: u64, candidates: &[Candidate]) {
        if candidates
            .iter()
            .any(|candidate| candidate.id == id && candidate.available)
        {
            self.manual = Some((id, order));
        }
    }

    /// The player to show: the one chosen by hand, until it closes or
    /// another starts playing after it; otherwise the playing one that
    /// started last. Ties, and paused players, keep the one shown first,
    /// then Windows' current session (`system`).
    pub fn update(&mut self, candidates: &[Candidate], system: Option<u64>) -> Option<u64> {
        self.manual = self.manual.filter(|(id, order)| {
            candidates
                .iter()
                .any(|candidate| candidate.id == *id && candidate.available)
                && !candidates.iter().any(|candidate| {
                    candidate.id != *id && candidate.playing && candidate.started > *order
                })
        });
        self.selected = self.manual.map(|(id, _)| id).or_else(|| {
            candidates
                .iter()
                .filter(|candidate| candidate.available)
                .max_by_key(|candidate| {
                    (
                        candidate.playing,
                        if candidate.playing {
                            candidate.started
                        } else {
                            0
                        },
                        Some(candidate.id) == self.selected,
                        Some(candidate.id) == system,
                        candidate.started,
                    )
                })
                .map(|candidate| candidate.id)
        });
        self.selected
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player(id: u64, playing: bool, started: u64) -> Candidate {
        Candidate {
            id,
            available: true,
            playing,
            started,
        }
    }

    #[test]
    fn starting_playback_replaces_the_primary_but_opening_a_paused_app_does_not() {
        let mut selection = Selection::default();
        let mut players = [player(1, true, 1), player(2, false, 0)];
        assert_eq!(selection.update(&players, Some(2)), Some(1));
        players[1].observe(true, true, 2);
        assert_eq!(selection.update(&players, Some(1)), Some(2));
        assert!(!players[1].observe(true, true, 3));
        assert_eq!(players[1].started, 2);
    }

    #[test]
    fn manual_selection_survives_updates_until_another_player_starts() {
        let mut selection = Selection::default();
        let mut players = [player(1, true, 1), player(2, false, 0)];
        selection.select(2, 2, &players);
        assert_eq!(selection.update(&players, Some(1)), Some(2));
        assert_eq!(selection.update(&players, Some(1)), Some(2));
        players[0].observe(true, false, 3);
        players[0].observe(true, true, 4);
        assert_eq!(selection.update(&players, Some(2)), Some(1));
    }

    #[test]
    fn pausing_or_closing_the_primary_falls_back_to_a_playing_session() {
        let mut selection = Selection::default();
        let mut players = [player(1, true, 1), player(2, true, 2)];
        assert_eq!(selection.update(&players, None), Some(2));
        players[1].observe(true, false, 3);
        assert_eq!(selection.update(&players, Some(2)), Some(1));
        selection.select(2, 3, &players);
        assert_eq!(selection.update(&players, None), Some(2));
        assert_eq!(selection.update(&players[..1], None), Some(1));
        assert_eq!(selection.update(&[], None), None);
    }

    #[test]
    fn startup_uses_windows_for_ties_and_retains_the_last_paused_session() {
        let mut selection = Selection::default();
        let mut players = [player(1, true, 0), player(2, true, 0)];
        assert_eq!(selection.update(&players, Some(1)), Some(1));
        assert_eq!(selection.update(&players, Some(2)), Some(1));
        for player in &mut players {
            player.observe(true, false, 1);
        }
        assert_eq!(selection.update(&players, Some(2)), Some(1));
    }
}
