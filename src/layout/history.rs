//! Small document-level undo and redo history.
//!
//! A snapshot is cheaper and safer than a command for this application: a
//! room contains only a few dozen lightweight records. Continuous drags are
//! coalesced while an input is held, so one accidental drag is one undo step.

use bevy::ecs::system::SystemParam;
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

    /// True before the first snapshot has been observed (at startup or after
    /// [`Self::reset`]).
    pub fn needs_initial(&self) -> bool {
        self.last_seen.is_none()
    }

    /// True while a change is in progress and waiting for input release to
    /// commit one undo step.
    pub fn has_pending(&self) -> bool {
        self.pending_before.is_some()
    }

    /// Commit any pending undo step once `input_active` becomes `false`.
    /// Returns `true` if a step was pushed onto the undo stack.
    pub fn commit_pending_if_idle(&mut self, input_active: bool) -> bool {
        if input_active {
            return false;
        }
        let Some(before) = self.pending_before.take() else {
            return false;
        };
        push_limited(&mut self.undo, before);
        true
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
        self.commit_pending_if_idle(input_active);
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

/// Mouse and keyboard input state read by [`track_history`].
#[derive(SystemParam)]
pub struct HistoryInputs<'w> {
    mouse: Res<'w, ButtonInput<MouseButton>>,
    keys: Res<'w, ButtonInput<KeyCode>>,
}

impl HistoryInputs<'_> {
    fn is_active(&self) -> bool {
        self.mouse.get_pressed().next().is_some() || self.keys.get_pressed().next().is_some()
    }
}

/// Filter matching any furniture piece whose data or transform changed this frame.
type ChangedPiece = (
    With<Furniture>,
    Or<(Changed<Furniture>, Changed<Transform>)>,
);

/// Observe document changes after commands have been applied. Holding a mouse
/// button or key leaves the transaction open; releasing it commits one step.
///
/// Only captures a full room snapshot when initial state is missing or a
/// tracked resource/component changed, while still committing pending drag
/// transactions on the frame input is released.
pub fn track_history(
    mut history: ResMut<History>,
    room: Res<Room>,
    editor: Res<Editor>,
    pieces: Query<(&Furniture, &Transform)>,
    changed_pieces: Query<(), ChangedPiece>,
    mut removed: RemovedComponents<Furniture>,
    inputs: HistoryInputs,
) {
    let any_removed = removed.read().count() > 0;
    let changed = history.needs_initial()
        || room.is_changed()
        || editor.is_changed()
        || !changed_pieces.is_empty()
        || any_removed;

    if !changed && !history.has_pending() {
        return;
    }

    let input_active = inputs.is_active();
    if changed {
        let current = project::capture(&room, &editor, &pieces);
        history.observe(current, input_active);
    } else {
        history.commit_pending_if_idle(input_active);
    }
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

    #[test]
    fn history_needs_initial_and_has_pending_track_lifecycle() {
        let mut history = History::default();
        assert!(history.needs_initial());
        assert!(!history.has_pending());

        let s0 = snapshot(4000.0);
        let s1 = snapshot(4200.0);

        history.observe(s0, false);
        assert!(!history.needs_initial());
        assert!(!history.has_pending());

        history.observe(s1, true);
        assert!(!history.needs_initial());
        assert!(history.has_pending());
        assert!(!history.can_undo());

        history.reset();
        assert!(history.needs_initial());
        assert!(!history.has_pending());
    }

    #[test]
    fn history_commit_pending_if_idle_commits_once_on_release() {
        let mut history = History::default();
        assert!(!history.commit_pending_if_idle(true));
        assert!(!history.commit_pending_if_idle(false));

        let s0 = snapshot(4000.0);
        let s1 = snapshot(4300.0);

        history.observe(s0.clone(), false);
        assert!(!history.commit_pending_if_idle(false));

        // Active input leaves the edit pending without pushing to undo yet.
        history.observe(s1.clone(), true);
        assert!(history.has_pending());
        assert!(!history.can_undo());
        assert!(!history.commit_pending_if_idle(true));
        assert!(history.has_pending());
        assert!(!history.can_undo());

        // Releasing input commits once without calling `observe` again.
        assert!(history.commit_pending_if_idle(false));
        assert!(!history.has_pending());
        assert!(history.can_undo());

        // Calling again when nothing is pending is a no-op.
        assert!(!history.commit_pending_if_idle(false));
        assert_eq!(history.undo(s1), Some(s0));
        assert!(!history.can_undo());
    }

    #[test]
    fn track_history_commits_on_release_and_tracks_piece_removals() {
        use crate::layout::model::Kind;

        let mut world = World::new();
        world.insert_resource(History::default());
        world.insert_resource(Room::default());
        world.insert_resource(Editor::default());
        world.insert_resource(ButtonInput::<MouseButton>::default());
        world.insert_resource(ButtonInput::<KeyCode>::default());

        let piece = world
            .spawn((
                Furniture::new(Kind::Drawers { count: 3 }, 600.0, 720.0, 600.0),
                Transform::from_xyz(1.0, 0.0, 1.0),
            ))
            .id();
        let camera_like = world.spawn(Transform::from_xyz(0.0, 2.0, 5.0)).id();

        let mut schedule = Schedule::default();
        schedule.add_systems(track_history);

        // Frame 1: captures initial baseline.
        schedule.run(&mut world);
        {
            let history = world.resource::<History>();
            assert!(!history.needs_initial());
            assert!(!history.has_pending());
            assert!(!history.can_undo());
            assert!(!history.is_dirty());
        }

        // Frame 2: moving a non-furniture entity (such as the orbit camera)
        // must not match `ChangedPiece` or trigger a history capture.
        world.clear_trackers();
        world
            .entity_mut(camera_like)
            .get_mut::<Transform>()
            .unwrap()
            .translation
            .x = 3.0;
        assert!(world
            .query_filtered::<(), ChangedPiece>()
            .iter(&world)
            .next()
            .is_none());
        schedule.run(&mut world);
        {
            let history = world.resource::<History>();
            assert!(!history.has_pending());
            assert!(!history.can_undo());
            assert!(!history.is_dirty());
        }

        // Frame 3: dragging a furniture piece while mouse button is held opens
        // a pending step without committing it yet.
        world.clear_trackers();
        world
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        world
            .entity_mut(piece)
            .get_mut::<Transform>()
            .unwrap()
            .translation
            .x = 2.0;
        assert!(world
            .query_filtered::<(), ChangedPiece>()
            .iter(&world)
            .next()
            .is_some());
        schedule.run(&mut world);
        {
            let history = world.resource::<History>();
            assert!(history.has_pending());
            assert!(!history.can_undo());
            assert!(history.is_dirty());
        }

        // Frame 4: releasing mouse button with no component changes still
        // commits the pending drag step.
        world.clear_trackers();
        world
            .resource_mut::<ButtonInput<MouseButton>>()
            .release(MouseButton::Left);
        schedule.run(&mut world);
        {
            let history = world.resource::<History>();
            assert!(!history.has_pending());
            assert!(history.can_undo());
            assert!(history.is_dirty());
        }

        // Frame 5: despawning the piece triggers RemovedComponents<Furniture>
        // and records a new undo step.
        world.clear_trackers();
        world.despawn(piece);
        schedule.run(&mut world);
        let mut history = world.resource_mut::<History>();
        let empty = LayoutSnapshot {
            room: snapshot(4000.0).room,
            pieces: Vec::new(),
            snap_enabled: true,
            snap_mm: 50.0,
        };
        let undone_delete = history.undo(empty).expect("undo piece deletion");
        assert_eq!(undone_delete.pieces.len(), 1);
    }
}
