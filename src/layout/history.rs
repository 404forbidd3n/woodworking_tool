//! Small document-level undo and redo history.
//!
//! A snapshot is cheaper and safer than a command for this application: a
//! room contains only a few dozen lightweight records. Continuous drags are
//! coalesced while an input is held, so one accidental drag is one undo step.

use bevy::prelude::*;

use super::model::{Editor, Furniture, Room};
use super::project::{self, LayoutSnapshot};

/// How many undo steps are kept.
const HISTORY_LIMIT: usize = 10;

/// The undo and redo stacks.
///
/// - `last_seen` is the state at the end of the previous frame
/// - `pending_before` is the state from before the change that is still in
///   progress (a drag that has not been released yet)
/// - `saved` is the clean baseline (the last saved or loaded state, or the
///   initial state observed at startup)
#[derive(Resource, Default)]
pub struct History {
    undo: Vec<LayoutSnapshot>,
    redo: Vec<LayoutSnapshot>,
    last_seen: Option<LayoutSnapshot>,
    pending_before: Option<LayoutSnapshot>,
    saved: Option<LayoutSnapshot>,
}

impl History {
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// True when the document differs from the last saved or loaded baseline.
    pub fn is_dirty(&self) -> bool {
        match (&self.saved, &self.last_seen) {
            (Some(saved), Some(current)) => current != saved,
            _ => false,
        }
    }

    /// Mark `snapshot` as the clean saved state without discarding undo history.
    /// Any in-progress or not-yet-observed edit leading up to `snapshot` is
    /// committed as an undo step so undoing after further edits can still
    /// return to the saved snapshot.
    pub fn mark_saved(&mut self, snapshot: LayoutSnapshot) {
        let previous = self.last_seen.take();
        if let Some(before) = self.pending_before.take() {
            if before != snapshot {
                push_limited(&mut self.undo, before);
                self.redo.clear();
            }
        } else if let Some(previous) = previous {
            if previous != snapshot {
                push_limited(&mut self.undo, previous);
                self.redo.clear();
            }
        }
        self.saved = Some(snapshot.clone());
        self.last_seen = Some(snapshot);
    }

    /// Clear undo/redo stacks and baseline so the next observation becomes the
    /// clean state (used after loading a file).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Record the latest document snapshot. The first observation establishes
    /// the clean baseline; subsequent changes open an undo step that commits
    /// once `input_active` becomes `false`.
    pub fn observe(&mut self, current: LayoutSnapshot, input_active: bool) {
        let Some(previous) = self.last_seen.clone() else {
            if self.saved.is_none() {
                self.saved = Some(current.clone());
            }
            self.last_seen = Some(current);
            return;
        };
        if current != previous {
            if self.pending_before.is_none() {
                self.pending_before = Some(previous);
                self.redo.clear();
            }
            self.last_seen = Some(current);
        }
        if !input_active {
            if let Some(before) = self.pending_before.take() {
                push_limited(&mut self.undo, before);
            }
        }
    }

    /// Step back. `current` goes onto the redo stack, and the returned snapshot
    /// is what the room should become.
    pub fn undo(&mut self, current: LayoutSnapshot) -> Option<LayoutSnapshot> {
        let target = self.undo.pop()?;
        self.redo.push(current);
        self.last_seen = Some(target.clone());
        self.pending_before = None;
        Some(target)
    }

    /// Step forward again. The reverse of [`Self::undo`].
    pub fn redo(&mut self, current: LayoutSnapshot) -> Option<LayoutSnapshot> {
        let target = self.redo.pop()?;
        push_limited(&mut self.undo, current);
        self.last_seen = Some(target.clone());
        self.pending_before = None;
        Some(target)
    }
}

/// Push, dropping the oldest entry once [`HISTORY_LIMIT`] is reached.
fn push_limited(stack: &mut Vec<LayoutSnapshot>, snapshot: LayoutSnapshot) {
    if stack.len() == HISTORY_LIMIT {
        stack.remove(0);
    }
    stack.push(snapshot);
}

/// Observe document changes after commands have been applied. Holding a mouse
/// button or key leaves the transaction open; releasing it commits one step.
pub fn track_history(
    mut history: ResMut<History>,
    room: Res<Room>,
    editor: Res<Editor>,
    pieces: Query<(&Furniture, &Transform)>,
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
) {
    let current = project::capture(&room, &editor, &pieces);
    let input_active = mouse.get_pressed().next().is_some() || keys.get_pressed().next().is_some();
    history.observe(current, input_active);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::model::RoomFile;

    fn snapshot(value: f32) -> LayoutSnapshot {
        LayoutSnapshot {
            room: RoomFile {
                width_mm: value,
                depth_mm: 3000.0,
                wall_height_mm: 2400.0,
                show_walls: true,
                walls: None,
                edit_enabled: false,
                openings: Vec::new(),
            },
            pieces: Vec::new(),
            snap_enabled: true,
            snap_mm: 50.0,
        }
    }

    #[test]
    fn history_is_bounded_and_new_edit_clears_redo() {
        let mut history = History::default();
        for index in 0..12 {
            push_limited(&mut history.undo, snapshot(index as f32));
        }
        assert_eq!(history.undo.len(), HISTORY_LIMIT);
        let current = snapshot(20.0);
        assert!(history.undo(current.clone()).is_some());
        assert!(history.can_redo());
        history.redo.clear();
        assert!(!history.can_redo());
    }

    #[test]
    fn history_tracks_dirty_across_startup_edit_undo_redo_and_save() {
        let mut history = History::default();
        assert!(!history.is_dirty());

        let s0 = snapshot(4000.0);
        let s1 = snapshot(4200.0);
        let s2 = snapshot(4400.0);

        // First observation establishes a clean baseline.
        history.observe(s0.clone(), false);
        assert!(!history.is_dirty());
        assert!(!history.can_undo());

        // Editing marks the document dirty and records an undo step on release.
        history.observe(s1.clone(), false);
        assert!(history.is_dirty());
        assert!(history.can_undo());

        // Undoing back to the saved snapshot clears dirty.
        let undone = history.undo(s1.clone()).expect("undo to s0");
        assert_eq!(undone, s0);
        assert!(!history.is_dirty());
        assert!(history.can_redo());

        // Redoing moves away from the saved baseline again.
        let redone = history.redo(s0.clone()).expect("redo to s1");
        assert_eq!(redone, s1);
        assert!(history.is_dirty());

        // Saving updates the clean baseline without discarding undo history.
        history.mark_saved(s1.clone());
        assert!(!history.is_dirty());
        assert!(history.can_undo());

        // Further edits mark dirty; undoing back to s1 returns to clean.
        history.observe(s2.clone(), false);
        assert!(history.is_dirty());
        assert_eq!(history.undo(s2.clone()), Some(s1.clone()));
        assert!(!history.is_dirty());

        // Undoing past the saved snapshot (to s0) is dirty relative to s1;
        // redoing back to s1 becomes clean again.
        assert_eq!(history.undo(s1.clone()), Some(s0.clone()));
        assert!(history.is_dirty());
        assert_eq!(history.redo(s0), Some(s1));
        assert!(!history.is_dirty());
    }

    #[test]
    fn history_mark_saved_mid_drag_and_before_observe_preserves_clean_baseline_and_undo() {
        let mut history = History::default();
        let s0 = snapshot(4000.0);
        let s1 = snapshot(4200.0);
        let s2 = snapshot(4500.0);
        let s3 = snapshot(4800.0);

        history.observe(s0.clone(), false);
        // Active drag changes state without releasing input yet.
        history.observe(s1.clone(), true);
        assert!(history.is_dirty());
        assert!(!history.can_undo());

        // Saving while input is still active commits s0 as undo and marks s1 clean.
        history.mark_saved(s1.clone());
        assert!(!history.is_dirty());
        assert!(history.can_undo());

        // Continuing the drag to s2 and releasing records s1 (the saved snapshot) on undo.
        history.observe(s2.clone(), true);
        history.observe(s2.clone(), false);
        assert!(history.is_dirty());
        assert_eq!(history.undo(s2), Some(s1.clone()));
        assert!(!history.is_dirty());

        // Saving immediately after an edit before `observe` runs marks s3 clean and preserves s1 on undo.
        history.mark_saved(s3.clone());
        assert!(!history.is_dirty());
        assert_eq!(history.undo(s3), Some(s1));
        assert!(history.is_dirty());
    }

    #[test]
    fn history_reset_clears_stacks_and_reestablishes_clean_baseline() {
        let mut history = History::default();
        let s0 = snapshot(4000.0);
        let s1 = snapshot(4200.0);
        let loaded = snapshot(5000.0);
        let edited_loaded = snapshot(5200.0);

        history.observe(s0, false);
        history.observe(s1.clone(), false);
        let _ = history.undo(s1);
        assert!(history.can_redo());

        history.reset();
        assert!(!history.can_undo());
        assert!(!history.can_redo());
        assert!(!history.is_dirty());

        // Next observation after load becomes the fresh clean baseline.
        history.observe(loaded.clone(), false);
        assert!(!history.is_dirty());
        assert!(!history.can_undo());

        history.observe(edited_loaded.clone(), false);
        assert!(history.is_dirty());
        assert_eq!(history.undo(edited_loaded), Some(loaded));
        assert!(!history.is_dirty());
    }
}
