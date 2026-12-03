//! Saving, loading, the native file dialogs, and undo / redo.
//!
//! Save writes straight to the current path. "Save As" and "Load" open a
//! native file dialog on another thread ([`NativeDialog`]); the
//! [`finish_native_dialog`] system checks every frame whether the user has
//! picked a file and then saves or loads it.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::window::RequestRedraw;

use crate::cutting::CutJob;
use crate::layout::history::History;
use crate::layout::model::{
    read_project, resolve_layout_path, write_project, Editor, Furniture, ProjectFile, ReadError,
    Room, Selection, DEFAULT_LAYOUT_FILE,
};
use crate::layout::project::{self, DialogRequest, LayoutSnapshot, NativeDialog};
use crate::layout::view::{self, OrbitCamera};

use super::toolbar::layout_label;

// ---------------------------------------------------------------------------
// Save and load
// ---------------------------------------------------------------------------

/// Save to the current path ([`DEFAULT_LAYOUT_FILE`] if none). The result goes to the
/// status message in the toolbar.
pub(super) fn save_layout(
    editor: &mut Editor,
    room: &Room,
    pieces: &Query<(Entity, &mut Furniture, &mut Transform)>,
    cut_job: &CutJob,
    history: &mut History,
) {
    let target = if editor.path.trim().is_empty() {
        DEFAULT_LAYOUT_FILE.to_owned()
    } else {
        editor.path.clone()
    };
    save_layout_at(&target, editor, room, pieces, cut_job, history);
}

/// Write the current room to `target_path`, updating `editor.path`, history,
/// and status only when writing succeeds.
fn save_layout_at(
    target_path: &str,
    editor: &mut Editor,
    room: &Room,
    pieces: &Query<(Entity, &mut Furniture, &mut Transform)>,
    cut_job: &CutJob,
    history: &mut History,
) {
    let path = resolve_layout_path(target_path);
    let files: Vec<_> = pieces
        .iter()
        .map(|(_, furniture, transform)| view::piece_file(furniture, transform))
        .collect();
    let snapshot = project::from_files(room, editor, files);
    editor.status = match write_current(&path, &snapshot, cut_job) {
        Ok(()) => {
            editor.path = target_path.to_owned();
            history.mark_saved(snapshot);
            editor.cancel_pending_action();
            "Saved".into()
        }
        Err(message) => message,
    };
    info!("{}", editor.status);
}

/// Build a [`ProjectFile`] from a live snapshot and write it to `path`.
fn write_current(
    path: &std::path::Path,
    snapshot: &LayoutSnapshot,
    cut_job: &CutJob,
) -> Result<(), String> {
    let file = ProjectFile {
        version: 3,
        snap_enabled: snapshot.snap_enabled,
        snap_mm: snapshot.snap_mm,
        room: snapshot.room.clone(),
        pieces: snapshot.pieces.clone(),
        cut_list: cut_job.to_file(),
    };
    write_project(path, &file)
}

/// Room and document state accessed when applying a completed native file dialog.
#[derive(SystemParam)]
pub struct DialogScene<'w, 's> {
    commands: Commands<'w, 's>,
    pieces: Query<'w, 's, (Entity, &'static mut Furniture, &'static mut Transform)>,
    room: ResMut<'w, Room>,
    editor: ResMut<'w, Editor>,
    selection: ResMut<'w, Selection>,
    camera: Query<'w, 's, &'static mut OrbitCamera>,
    cut_job: ResMut<'w, CutJob>,
    history: ResMut<'w, History>,
}

/// Replace the room with the file at `path`, and frame the camera on it.
/// Returns `true` when loaded; a missing or broken file leaves the room alone
/// and says why.
fn load_layout(path: &std::path::Path, scene: &mut DialogScene) -> bool {
    let path_str = path.display().to_string();
    let resolved = resolve_layout_path(&path_str);
    let existing: Vec<Entity> = scene.pieces.iter().map(|(entity, _, _)| entity).collect();
    match read_project(&resolved.to_string_lossy()) {
        Ok(file) => {
            let file = file.sanitized();
            *scene.cut_job = CutJob::from_file(&file.cut_list);
            project::restore(
                project::from_project(&file),
                &mut scene.commands,
                &mut scene.room,
                &mut scene.editor,
                &mut scene.selection,
                &existing,
            );
            if let Ok(mut orbit) = scene.camera.single_mut() {
                orbit.frame_room(&scene.room);
            }
            scene.editor.path = path_str;
            scene.editor.cancel_pending_action();
            scene.editor.status = "Loaded".into();
            true
        }
        Err(ReadError::Missing) => {
            scene.editor.status = format!("No file named {}", layout_label(&path_str));
            false
        }
        Err(ReadError::Invalid(message)) => {
            scene.editor.status = message;
            false
        }
    }
}

/// Open the native Save As or Open dialog, unless one is already open.
pub(super) fn begin_dialog(
    dialogs: &mut NativeDialog,
    editor: &mut Editor,
    request: DialogRequest,
) {
    if dialogs.is_open() {
        return;
    }
    match request {
        DialogRequest::Save => dialogs.begin_save(&editor.path),
        DialogRequest::Open => dialogs.begin_open(&editor.path),
    }
    editor.status = "Choose a file".into();
}

/// Applies a finished Load or Save As dialog. The panel itself stays open
/// without stopping the 3D window.
pub fn finish_native_dialog(
    mut dialogs: NonSendMut<NativeDialog>,
    mut redraws: MessageWriter<RequestRedraw>,
    mut scene: DialogScene,
) {
    if dialogs.is_open() {
        redraws.write(RequestRedraw);
    }
    let Some((request, path)) = dialogs.poll() else {
        return;
    };
    let Some(path) = path else {
        scene.editor.status = "Cancelled".into();
        return;
    };
    match request {
        DialogRequest::Save => {
            let target = path.display().to_string();
            save_layout_at(
                &target,
                &mut scene.editor,
                &scene.room,
                &scene.pieces,
                &scene.cut_job,
                &mut scene.history,
            );
        }
        DialogRequest::Open => {
            if load_layout(&path, &mut scene) {
                scene.history.reset();
            }
        }
    }
}

/// Undo (`redo == false`) or redo one step. The current state is pushed on
/// the opposite stack so the step can be reversed.
pub(super) fn perform_history(
    redo: bool,
    history: &mut History,
    commands: &mut Commands,
    room: &mut Room,
    editor: &mut Editor,
    selection: &mut Selection,
    pieces: &Query<(Entity, &mut Furniture, &mut Transform)>,
) {
    let files = pieces
        .iter()
        .map(|(_, furniture, transform)| view::piece_file(furniture, transform))
        .collect();
    let current = project::from_files(room, editor, files);
    let target = if redo {
        history.redo(current)
    } else {
        history.undo(current)
    };
    if let Some(target) = target {
        let existing: Vec<_> = pieces.iter().map(|(entity, _, _)| entity).collect();
        project::restore(target, commands, room, editor, selection, &existing);
        editor.status = if redo { "Redone" } else { "Undone" }.into();
    }
}
