//! ViewModel for session statistics display.
//!
//! Manages the state for displaying session statistics in the overlay panel.
//! Tracks games played, placements, and calculates aggregate statistics.

use crate::data::database::SessionStats;

/// ViewModel for session statistics panel.
///
/// Tracks the current session's statistics and provides computed values
/// for display in the UI. This is designed to be updated from game events
/// and read by the session panel for rendering.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionViewModel {
    /// Number of games played in this session
    games_played: u32,
    /// Sum of all placements (for calculating average)
    total_placement: u32,
    /// Count of top 4 finishes (placement <= 4)
    top4_count: u32,
    /// Count of first place finishes
    first_place_count: u32,
    /// Current session ID from the database
    current_session_id: Option<i64>,
    /// Whether the session panel should be visible
    is_visible: bool,
}

impl Default for SessionViewModel {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionViewModel {
    /// Create a new empty session viewmodel.
    #[must_use]
    pub fn new() -> Self {
        Self {
            games_played: 0,
            total_placement: 0,
            top4_count: 0,
            first_place_count: 0,
            current_session_id: None,
            is_visible: true,
        }
    }

    /// Create a viewmodel from database session stats.
    #[must_use]
    pub fn from_stats(stats: &SessionStats, session_id: i64) -> Self {
        Self {
            games_played: stats.games_played,
            total_placement: stats.total_placement,
            top4_count: stats.top4_count,
            first_place_count: stats.first_place_count,
            current_session_id: Some(session_id),
            is_visible: true,
        }
    }

    /// Add a game result to the session statistics.
    ///
    /// # Arguments
    /// * `placement` - The placement achieved (1-8)
    pub fn add_game(&mut self, placement: i32) {
        self.games_played += 1;
        self.total_placement += placement as u32;
        if placement <= 4 {
            self.top4_count += 1;
        }
        if placement == 1 {
            self.first_place_count += 1;
        }
    }

    /// Get the number of games played.
    #[must_use]
    pub fn games_played(&self) -> u32 {
        self.games_played
    }

    /// Get the total placement sum.
    #[must_use]
    pub fn total_placement(&self) -> u32 {
        self.total_placement
    }

    /// Get the top 4 count.
    #[must_use]
    pub fn top4_count(&self) -> u32 {
        self.top4_count
    }

    /// Get the first place count.
    #[must_use]
    pub fn first_place_count(&self) -> u32 {
        self.first_place_count
    }

    /// Calculate the average placement.
    ///
    /// Returns `None` if no games have been played.
    #[must_use]
    pub fn avg_placement(&self) -> Option<f32> {
        if self.games_played == 0 {
            None
        } else {
            Some(self.total_placement as f32 / self.games_played as f32)
        }
    }

    /// Calculate the top 4 rate as a percentage.
    ///
    /// Returns `None` if no games have been played.
    #[must_use]
    pub fn top4_rate(&self) -> Option<f32> {
        if self.games_played == 0 {
            None
        } else {
            Some((self.top4_count as f32 / self.games_played as f32) * 100.0)
        }
    }

    /// Reset the session with a new session ID.
    ///
    /// Clears all statistics and sets the new session ID.
    pub fn reset_session(&mut self, new_session_id: i64) {
        self.games_played = 0;
        self.total_placement = 0;
        self.top4_count = 0;
        self.first_place_count = 0;
        self.current_session_id = Some(new_session_id);
    }

    /// Get the current session ID.
    #[must_use]
    pub fn current_session_id(&self) -> Option<i64> {
        self.current_session_id
    }

    /// Set the current session ID.
    pub fn set_session_id(&mut self, session_id: i64) {
        self.current_session_id = Some(session_id);
    }

    /// Check if the session panel is visible.
    #[must_use]
    pub fn is_visible(&self) -> bool {
        self.is_visible
    }

    /// Set the visibility of the session panel.
    pub fn set_visible(&mut self, visible: bool) {
        self.is_visible = visible;
    }

    /// Toggle the visibility of the session panel.
    pub fn toggle_visible(&mut self) {
        self.is_visible = !self.is_visible;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_new_viewmodel() {
        let vm = SessionViewModel::new();
        assert_eq!(vm.games_played(), 0);
        assert_eq!(vm.total_placement(), 0);
        assert_eq!(vm.top4_count(), 0);
        assert_eq!(vm.first_place_count(), 0);
        assert!(vm.current_session_id().is_none());
        assert!(vm.is_visible());
    }

    #[test]
    fn test_default_viewmodel() {
        let vm = SessionViewModel::default();
        assert_eq!(vm.games_played(), 0);
        assert!(vm.is_visible());
    }

    #[test]
    fn test_from_stats() {
        let stats = SessionStats {
            games_played: 5,
            total_placement: 20,
            top4_count: 3,
            first_place_count: 1,
        };
        let vm = SessionViewModel::from_stats(&stats, 42);

        assert_eq!(vm.games_played(), 5);
        assert_eq!(vm.total_placement(), 20);
        assert_eq!(vm.top4_count(), 3);
        assert_eq!(vm.first_place_count(), 1);
        assert_eq!(vm.current_session_id(), Some(42));
    }

    #[test]
    fn test_add_game_first_place() {
        let mut vm = SessionViewModel::new();
        vm.add_game(1);

        assert_eq!(vm.games_played(), 1);
        assert_eq!(vm.total_placement(), 1);
        assert_eq!(vm.top4_count(), 1);
        assert_eq!(vm.first_place_count(), 1);
    }

    #[test]
    fn test_add_game_top4() {
        let mut vm = SessionViewModel::new();
        vm.add_game(4);

        assert_eq!(vm.games_played(), 1);
        assert_eq!(vm.total_placement(), 4);
        assert_eq!(vm.top4_count(), 1);
        assert_eq!(vm.first_place_count(), 0);
    }

    #[test]
    fn test_add_game_bottom4() {
        let mut vm = SessionViewModel::new();
        vm.add_game(5);

        assert_eq!(vm.games_played(), 1);
        assert_eq!(vm.total_placement(), 5);
        assert_eq!(vm.top4_count(), 0);
        assert_eq!(vm.first_place_count(), 0);
    }

    #[test]
    fn test_add_multiple_games() {
        let mut vm = SessionViewModel::new();
        vm.add_game(1); // 1st place
        vm.add_game(3); // top 4
        vm.add_game(5); // bottom 4
        vm.add_game(8); // last place

        assert_eq!(vm.games_played(), 4);
        assert_eq!(vm.total_placement(), 17); // 1+3+5+8
        assert_eq!(vm.top4_count(), 2);
        assert_eq!(vm.first_place_count(), 1);
    }

    #[test]
    fn test_avg_placement_empty() {
        let vm = SessionViewModel::new();
        assert!(vm.avg_placement().is_none());
    }

    #[test]
    fn test_avg_placement_calculated() {
        let mut vm = SessionViewModel::new();
        vm.add_game(2);
        vm.add_game(4);
        vm.add_game(6);

        let avg = vm.avg_placement().unwrap();
        assert!((avg - 4.0).abs() < 0.001); // (2+4+6)/3 = 4.0
    }

    #[test]
    fn test_top4_rate_empty() {
        let vm = SessionViewModel::new();
        assert!(vm.top4_rate().is_none());
    }

    #[test]
    fn test_top4_rate_calculated() {
        let mut vm = SessionViewModel::new();
        vm.add_game(1); // top 4
        vm.add_game(3); // top 4
        vm.add_game(5); // not top 4
        vm.add_game(7); // not top 4

        let rate = vm.top4_rate().unwrap();
        assert!((rate - 50.0).abs() < 0.001); // 2/4 = 50%
    }

    #[test]
    fn test_top4_rate_all_top4() {
        let mut vm = SessionViewModel::new();
        vm.add_game(1);
        vm.add_game(2);
        vm.add_game(3);

        let rate = vm.top4_rate().unwrap();
        assert!((rate - 100.0).abs() < 0.001);
    }

    #[test]
    fn test_reset_session() {
        let mut vm = SessionViewModel::new();
        vm.add_game(1);
        vm.add_game(2);
        vm.set_session_id(10);

        vm.reset_session(20);

        assert_eq!(vm.games_played(), 0);
        assert_eq!(vm.total_placement(), 0);
        assert_eq!(vm.top4_count(), 0);
        assert_eq!(vm.first_place_count(), 0);
        assert_eq!(vm.current_session_id(), Some(20));
    }

    #[test]
    fn test_set_session_id() {
        let mut vm = SessionViewModel::new();
        assert!(vm.current_session_id().is_none());

        vm.set_session_id(123);
        assert_eq!(vm.current_session_id(), Some(123));
    }

    #[test]
    fn test_visibility() {
        let mut vm = SessionViewModel::new();
        assert!(vm.is_visible());

        vm.set_visible(false);
        assert!(!vm.is_visible());

        vm.set_visible(true);
        assert!(vm.is_visible());
    }

    #[test]
    fn test_toggle_visible() {
        let mut vm = SessionViewModel::new();
        assert!(vm.is_visible());

        vm.toggle_visible();
        assert!(!vm.is_visible());

        vm.toggle_visible();
        assert!(vm.is_visible());
    }

    #[test]
    fn test_viewmodel_clone() {
        let mut vm = SessionViewModel::new();
        vm.add_game(1);
        vm.set_session_id(42);

        let cloned = vm.clone();
        assert_eq!(vm, cloned);
    }
}
