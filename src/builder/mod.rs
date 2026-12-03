//! The component planner builds a furniture type from loose boards in 3D.
//!
//! A saved type is written to `customs.json` in the project folder and listed
//! in the Customs section of the room. Width, height, and depth on a placed
//! piece scale every board together.

mod scene;
mod ui;

use std::path::{Path, PathBuf};

use bevy::camera::visibility::RenderLayers;
use bevy::camera::RenderTarget;
use bevy::ecs::schedule::ScheduleLabel;
use bevy::prelude::*;
use bevy::window::WindowRef;
use bevy_egui::EguiSchedule;
use serde::{Deserialize, Serialize};

use crate::layout::model::{project_dir, write_atomic, CustomBoard, CustomType};

pub use scene::{
    configure_gizmos, draw_stage, nudge_selection, pointer, sync_preview, BuilderGizmos,
};
pub use ui::draw as ui_draw;

/// The builder is drawn on this layer so it stays out of the room camera.
pub const BUILDER_LAYER: usize = 1;
/// Parked away from the room as well, in case a mesh misses its layer.
pub const BUILDER_OFFSET: Vec3 = Vec3::new(40.0, 0.0, 0.0);
/// Maximum number of undo/redo snapshots kept for [`ComponentPlan`].
pub const PLAN_HISTORY_LIMIT: usize = 20;

/// Runs only for the component planner window.
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
pub struct ComponentPlannerPass;

/// Marks the component planner's OS window.
#[derive(Component)]
pub struct ComponentPlannerWindow;

/// Marks the 3D camera that renders into the component planner window.
/// egui for that window is attached to this camera too.
#[derive(Component)]
pub struct ComponentPlannerCamera;

/// Parent entity of the preview meshes. Its children are rebuilt by
/// `scene::sync_preview` whenever the plan changes.
#[derive(Component)]
pub struct BuilderPreview;

/// Entities that make up the open component planner window. All `None`
/// while the window is closed. `requested` is set by the toolbar button and
/// consumed by [`open_requested`] on the next frame.
#[derive(Resource)]
pub struct ComponentWindow {
    window: Option<Entity>,
    camera: Option<Entity>,
    preview: Option<Entity>,
    light: Option<Entity>,
    requested: bool,
}

impl Default for ComponentWindow {
    fn default() -> Self {
        Self {
            window: None,
            camera: None,
            preview: None,
            light: None,
            requested: false,
        }
    }
}

/// Ask for the component planner window. It opens on the next `Update`.
pub fn request_open(state: &mut ComponentWindow) {
    state.requested = true;
}

/// System: open the component planner window when it was requested.
///
/// Spawns four entities: the OS window, a 3D camera aimed at it, the preview
/// root for the board meshes, and a pair of lights. All of them live on
/// [`BUILDER_LAYER`] so the room camera never draws them.
pub fn open_requested(
    mut commands: Commands,
    mut state: ResMut<ComponentWindow>,
    mut plan: ResMut<ComponentPlan>,
    windows: Query<Entity, With<ComponentPlannerWindow>>,
) {
    if !state.requested {
        return;
    }
    state.requested = false;
    if let Some(entity) = state.window {
        if windows.is_empty() || windows.get(entity).is_ok() {
            return;
        }
    }
    let mut resolution = bevy::window::WindowResolution::default();
    resolution.set(1280.0, 800.0);
    let window = commands
        .spawn((
            Window {
                title: "Component planner".into(),
                resolution,
                ..default()
            },
            ComponentPlannerWindow,
        ))
        .id();
    let orbit = plan.orbit;
    let camera = commands
        .spawn((
            Camera3d::default(),
            Camera {
                order: 2,
                ..default()
            },
            orbit.pose(),
            ComponentPlannerCamera,
            RenderLayers::layer(BUILDER_LAYER),
            RenderTarget::Window(WindowRef::Entity(window)),
            EguiSchedule::new(ComponentPlannerPass),
        ))
        .id();
    let preview = commands
        .spawn((
            BuilderPreview,
            Name::new("Custom block"),
            Transform::from_translation(BUILDER_OFFSET),
            Visibility::default(),
            RenderLayers::layer(BUILDER_LAYER),
        ))
        .id();
    let light = commands
        .spawn((
            Transform::from_translation(BUILDER_OFFSET),
            Visibility::default(),
            RenderLayers::layer(BUILDER_LAYER),
        ))
        .with_children(|parent| {
            parent.spawn((
                DirectionalLight {
                    illuminance: 11000.0,
                    shadow_maps_enabled: true,
                    ..default()
                },
                Transform::from_xyz(2.2, 3.6, 1.6).looking_at(Vec3::new(0.0, 0.35, 0.0), Vec3::Y),
                RenderLayers::layer(BUILDER_LAYER),
            ));
            parent.spawn((
                DirectionalLight {
                    illuminance: 3500.0,
                    shadow_maps_enabled: false,
                    ..default()
                },
                Transform::from_xyz(-1.6, 2.2, 2.4).looking_at(Vec3::new(0.0, 0.35, 0.0), Vec3::Y),
                RenderLayers::layer(BUILDER_LAYER),
            ));
        })
        .id();
    state.window = Some(window);
    state.camera = Some(camera);
    state.preview = Some(preview);
    state.light = Some(light);
    plan.mesh_dirty = true;
}

/// System: the user closed the planner window. Despawn its camera,
/// preview, and lights so nothing keeps rendering into a dead window.
pub fn on_window_closed(
    mut removed: RemovedComponents<ComponentPlannerWindow>,
    mut state: ResMut<ComponentWindow>,
    mut commands: Commands,
) {
    for entity in removed.read() {
        if state.window == Some(entity) {
            if let Some(camera) = state.camera.take() {
                commands.entity(camera).despawn();
            }
            if let Some(preview) = state.preview.take() {
                commands.entity(preview).despawn();
            }
            if let Some(light) = state.light.take() {
                commands.entity(light).despawn();
            }
            state.window = None;
        }
    }
}

/// What the current mouse drag in the planner is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum DragKind {
    #[default]
    Idle,
    Orbit,
    Pan,
    Move,
}

/// State of a mouse drag in the planner, from press to release.
///
/// `start_mm` and `hit` are captured on press so the board moves by the
/// distance the cursor travelled, not to wherever the cursor is.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BuilderDrag {
    pub kind: DragKind,
    pub button: MouseButton,
    pub moved: f32,
    pub index: Option<usize>,
    pub start_mm: Vec3,
    pub hit: Vec3,
    pub plane_y: f32,
    pub cursor: Vec2,
    pub lift_mm: f32,
    pub undo_recorded: bool,
}

impl Default for BuilderDrag {
    fn default() -> Self {
        Self {
            kind: DragKind::Idle,
            button: MouseButton::Left,
            moved: 0.0,
            index: None,
            start_mm: Vec3::ZERO,
            hit: Vec3::ZERO,
            plane_y: 0.0,
            cursor: Vec2::ZERO,
            lift_mm: 0.0,
            undo_recorded: false,
        }
    }
}

/// The planner's orbit camera. Same idea as the room's `OrbitCamera`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BuilderOrbit {
    pub focus: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}

impl Default for BuilderOrbit {
    fn default() -> Self {
        Self {
            focus: BUILDER_OFFSET + Vec3::Y * 0.4,
            yaw: 2.2,
            pitch: 0.55,
            distance: 2.6,
        }
    }
}

impl BuilderOrbit {
    /// The camera transform for these angles.
    pub fn pose(self) -> Transform {
        let pitch = self.pitch.clamp(0.08, 1.45);
        let horizontal = self.distance * pitch.cos();
        let eye = self.focus
            + Vec3::new(
                horizontal * self.yaw.cos(),
                self.distance * pitch.sin(),
                horizontal * self.yaw.sin(),
            );
        Transform::from_translation(eye).looking_at(self.focus, Vec3::Y)
    }

    /// Same screen pan as a right-drag in the room.
    pub fn pan_screen(&mut self, x: f32, y: f32) {
        if x == 0.0 && y == 0.0 {
            return;
        }
        let pose = self.pose();
        let right = pose.rotation * Vec3::X;
        let up = pose.rotation * Vec3::Y;
        let step = (self.distance * 0.08).clamp(0.05, 2.0);
        self.focus += right * x * step + up * y * step;
    }
}

/// Default name for a fresh empty block.
const DEFAULT_BLOCK_NAME: &str = "New block";

/// A destructive planner action waiting for user confirmation because the
/// current block has unsaved changes.
#[derive(Clone, Debug, PartialEq)]
pub enum PendingBuilderAction {
    NewBlock,
    LoadType(CustomType),
}

/// One undoable snapshot of the boards and selection in [`ComponentPlan`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PlanSnapshot {
    pub boards: Vec<CustomBoard>,
    pub selected: Option<usize>,
}

/// The block currently being edited. It is not in the room until it is saved
/// and then chosen from Customs.
#[derive(Resource)]
pub struct ComponentPlan {
    pub name: String,
    pub boards: Vec<CustomBoard>,
    pub selected: Option<usize>,
    pub mesh_dirty: bool,
    pub status: String,
    pub(crate) drag: BuilderDrag,
    pub(crate) orbit: BuilderOrbit,
    pub(crate) rename_target: Option<String>,
    pub(crate) rename_draft: String,
    pub(crate) ui_field_editing: Option<(usize, &'static str)>,
    pub pending_action: Option<PendingBuilderAction>,
    saved_name: String,
    saved_boards: Vec<CustomBoard>,
    undo_stack: Vec<PlanSnapshot>,
    redo_stack: Vec<PlanSnapshot>,
}

impl Default for ComponentPlan {
    fn default() -> Self {
        Self {
            name: DEFAULT_BLOCK_NAME.into(),
            boards: Vec::new(),
            selected: None,
            mesh_dirty: true,
            status: String::new(),
            drag: BuilderDrag::default(),
            orbit: BuilderOrbit::default(),
            rename_target: None,
            rename_draft: String::new(),
            ui_field_editing: None,
            pending_action: None,
            saved_name: DEFAULT_BLOCK_NAME.into(),
            saved_boards: Vec::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }
}

impl ComponentPlan {
    /// True when the current block's name or boards differ from the last saved
    /// or loaded baseline. A fresh empty block with the default name is clean.
    pub fn is_dirty(&self) -> bool {
        self.name.trim() != self.saved_name.trim() || self.boards != self.saved_boards
    }

    /// Record the current name and boards as the clean saved baseline.
    pub fn mark_saved(&mut self) {
        self.saved_name = self.name.trim().to_owned();
        self.saved_boards = self.boards.clone();
        self.pending_action = None;
    }

    /// Start an empty block immediately when clean, or queue confirmation when
    /// there are unsaved changes.
    pub fn request_new_block(&mut self) {
        if self.is_dirty() {
            self.pending_action = Some(PendingBuilderAction::NewBlock);
        } else {
            self.new_block();
        }
    }

    /// Load a saved type immediately when clean, or queue confirmation when
    /// there are unsaved changes.
    pub fn request_load_type(&mut self, block: CustomType) {
        if self.is_dirty() {
            self.pending_action = Some(PendingBuilderAction::LoadType(block));
        } else {
            self.load_type(&block);
        }
    }

    /// Discard unsaved changes and run the queued destructive action.
    pub fn confirm_pending_action(&mut self) -> bool {
        let Some(action) = self.pending_action.take() else {
            return false;
        };
        match action {
            PendingBuilderAction::NewBlock => self.new_block(),
            PendingBuilderAction::LoadType(block) => self.load_type(&block),
        }
        true
    }

    /// Dismiss the queued confirmation without modifying the current block.
    pub fn cancel_pending_action(&mut self) {
        self.pending_action = None;
    }

    /// Capture the current boards and selection as an undo snapshot.
    pub(crate) fn snapshot(&self) -> PlanSnapshot {
        PlanSnapshot {
            boards: self.boards.clone(),
            selected: self.selected,
        }
    }

    /// Push a pre-captured snapshot onto the undo stack and clear redo.
    pub(crate) fn push_undo_snapshot(&mut self, snapshot: PlanSnapshot) {
        if self.undo_stack.len() == PLAN_HISTORY_LIMIT {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(snapshot);
        self.redo_stack.clear();
    }

    /// Save the current plan state before a discrete edit.
    pub fn record_undo(&mut self) {
        let snapshot = self.snapshot();
        self.push_undo_snapshot(snapshot);
        self.ui_field_editing = None;
    }

    /// True when at least one undo step is available.
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// True when at least one redo step is available.
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Step back to the previous snapshot. Returns `true` when state changed.
    pub fn undo(&mut self) -> bool {
        let Some(target) = self.undo_stack.pop() else {
            return false;
        };
        let current = self.snapshot();
        if self.redo_stack.len() == PLAN_HISTORY_LIMIT {
            self.redo_stack.remove(0);
        }
        self.redo_stack.push(current);
        self.boards = target.boards;
        self.selected = target.selected.filter(|index| *index < self.boards.len());
        self.mesh_dirty = true;
        self.drag.kind = DragKind::Idle;
        self.ui_field_editing = None;
        true
    }

    /// Step forward to the next snapshot. Returns `true` when state changed.
    pub fn redo(&mut self) -> bool {
        let Some(target) = self.redo_stack.pop() else {
            return false;
        };
        let current = self.snapshot();
        if self.undo_stack.len() == PLAN_HISTORY_LIMIT {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(current);
        self.boards = target.boards;
        self.selected = target.selected.filter(|index| *index < self.boards.len());
        self.mesh_dirty = true;
        self.drag.kind = DragKind::Idle;
        self.ui_field_editing = None;
        true
    }

    /// Clear all undo and redo history.
    pub fn clear_history(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.ui_field_editing = None;
    }

    /// Reset to an empty block and clear edit history.
    pub fn new_block(&mut self) {
        self.name = DEFAULT_BLOCK_NAME.into();
        self.boards.clear();
        self.selected = None;
        self.mesh_dirty = true;
        self.status = "Started an empty block.".into();
        self.drag.kind = DragKind::Idle;
        self.clear_history();
        self.cancel_rename();
        self.mark_saved();
    }

    /// Begin inline renaming for a saved custom type.
    pub(crate) fn begin_rename(&mut self, name: &str) {
        self.rename_target = Some(name.to_owned());
        self.rename_draft = name.to_owned();
    }

    /// Close the inline rename editor without applying changes.
    pub(crate) fn cancel_rename(&mut self) {
        self.rename_target = None;
        self.rename_draft.clear();
    }

    /// Clone a board slightly offset along X, select the copy, and record undo.
    pub fn duplicate_board(&mut self, index: usize) -> Option<usize> {
        let mut copy = self.boards.get(index)?.clone();
        self.record_undo();
        copy.x_mm += 40.0;
        copy.sanitize_and_rest();
        self.boards.push(copy);
        let copy_index = self.boards.len() - 1;
        self.selected = Some(copy_index);
        self.mesh_dirty = true;
        Some(copy_index)
    }

    /// Delete one board and keep the selection pointing at the same board
    /// (or at nothing, if the selected board was the one removed).
    pub fn remove_board(&mut self, index: usize) {
        if index >= self.boards.len() {
            return;
        }
        self.record_undo();
        self.boards.remove(index);
        self.selected = match self.selected {
            Some(selected) if selected == index => None,
            Some(selected) if selected > index => Some(selected - 1),
            other => other,
        };
        self.mesh_dirty = true;
    }

    /// Start editing a saved type. Saving again with the same name replaces it.
    pub fn load_type(&mut self, block: &CustomType) {
        self.name = block.name.clone();
        self.boards = block.boards.clone();
        self.selected = None;
        self.mesh_dirty = true;
        self.status = format!("Editing {}", block.name);
        self.drag.kind = DragKind::Idle;
        self.clear_history();
        self.cancel_rename();
        self.mark_saved();
    }
}

/// Saved custom types. `customs.json` lives next to the program and is
/// gitignored with the other project files.
#[derive(Resource, Clone, Debug, Default)]
pub struct CustomLibrary {
    pub types: Vec<CustomType>,
}

/// How much of the planner window the egui panels cover, in pixels.
/// Clicks inside this area belong to egui, not to the 3D view.
#[derive(Resource, Clone, Copy, Debug)]
pub struct BuilderChrome {
    pub sidebar: f32,
    pub toolbar: f32,
}

impl Default for BuilderChrome {
    fn default() -> Self {
        Self {
            sidebar: 360.0,
            toolbar: 48.0,
        }
    }
}

impl CustomLibrary {
    /// Read `customs.json`. A missing or broken file gives an empty library.
    pub fn load() -> Self {
        let path = customs_path();
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        let Ok(file) = serde_json::from_str::<CustomLibraryFile>(&text) else {
            return Self::default();
        };
        let mut library = Self { types: file.types };
        for block in &mut library.types {
            block.sanitize();
        }
        library
    }

    /// Save the plan being edited into the library and write `path`.
    /// A type with the same name is replaced. Returns `true` on success and
    /// writes the result into `plan.status`.
    pub fn save_plan_at_path(&mut self, plan: &mut ComponentPlan, path: &Path) -> bool {
        let name = plan.name.trim();
        if name.is_empty() {
            plan.status = "Name the block before saving.".into();
            return false;
        }
        if plan.boards.is_empty() {
            plan.status = "Add a board before saving.".into();
            return false;
        }
        let mut block = CustomType {
            name: name.to_owned(),
            boards: plan.boards.clone(),
            width_mm: 1.0,
            height_mm: 1.0,
            depth_mm: 1.0,
        };
        block.sanitize();
        let saved_name = block.name.clone();
        let saved_boards = block.boards.clone();
        let previous = if let Some(existing) = self
            .types
            .iter_mut()
            .find(|saved| saved.name == block.name)
        {
            Some(std::mem::replace(existing, block))
        } else {
            self.types.push(block);
            None
        };
        if let Err(error) = self.write_to_path(path) {
            if let Some(previous) = previous {
                if let Some(existing) = self
                    .types
                    .iter_mut()
                    .find(|saved| saved.name == saved_name)
                {
                    *existing = previous;
                }
            } else {
                self.types.pop();
            }
            plan.status = format!("Could not save ({error}).");
            return false;
        }
        let updated = previous.is_some();
        plan.name = saved_name;
        if plan.boards != saved_boards {
            plan.boards = saved_boards;
            plan.mesh_dirty = true;
        }
        plan.mark_saved();
        plan.status = if updated {
            format!("Updated {}.", plan.name)
        } else {
            format!("Saved {}.", plan.name)
        };
        true
    }

    /// Save the plan being edited into the library and write `customs.json`.
    /// A type with the same name is replaced. The result is shown in
    /// `plan.status`.
    pub fn save_plan(&mut self, plan: &mut ComponentPlan) {
        self.save_plan_at_path(plan, &customs_path());
    }

    /// Remove the saved type named `name` and write the updated library to `path`.
    ///
    /// Returns `Ok(true)` when removed, `Ok(false)` when no type had that name,
    /// or `Err` if writing fails (leaving in-memory types unchanged).
    pub fn delete_type_at_path(&mut self, name: &str, path: &Path) -> Result<bool, String> {
        let Some(index) = self.types.iter().position(|saved| saved.name == name) else {
            return Ok(false);
        };
        let removed = self.types.remove(index);
        if let Err(error) = self.write_to_path(path) {
            self.types.insert(index, removed);
            return Err(format!("Could not save ({error})."));
        }
        Ok(true)
    }

    /// Delete a saved type at `path`, clearing matching rename/pending-load
    /// state on `plan` and updating `plan.status`.
    pub fn delete_type_for_plan_at_path(
        &mut self,
        name: &str,
        plan: &mut ComponentPlan,
        path: &Path,
    ) {
        match self.delete_type_at_path(name, path) {
            Ok(true) => {
                if plan.rename_target.as_deref() == Some(name) {
                    plan.cancel_rename();
                }
                if matches!(
                    &plan.pending_action,
                    Some(PendingBuilderAction::LoadType(block)) if block.name == name
                ) {
                    plan.cancel_pending_action();
                }
                plan.status = format!("Deleted {name}.");
            }
            Ok(false) => {
                plan.status = format!("{name} was not found.");
            }
            Err(error) => {
                plan.status = error;
            }
        }
    }

    /// Delete a saved type from `customs.json` and update `plan.status`.
    pub fn delete_type(&mut self, name: &str, plan: &mut ComponentPlan) {
        self.delete_type_for_plan_at_path(name, plan, &customs_path());
    }

    /// Rename a saved type and write the updated library to `path`.
    ///
    /// Rejects an empty trimmed name, a missing `old_name`, or a collision with
    /// a different saved type. Rolls back the in-memory rename if writing fails.
    pub fn rename_type_at_path(
        &mut self,
        old_name: &str,
        new_name: &str,
        path: &Path,
    ) -> Result<(), String> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Err("Name cannot be empty.".into());
        }
        let Some(index) = self.types.iter().position(|saved| saved.name == old_name) else {
            return Err(format!("{old_name} was not found."));
        };
        if self
            .types
            .iter()
            .enumerate()
            .any(|(i, saved)| i != index && saved.name == trimmed)
        {
            return Err(format!("A type named {trimmed} already exists."));
        }
        if self.types[index].name == trimmed {
            return Ok(());
        }
        let previous = std::mem::replace(&mut self.types[index].name, trimmed.to_owned());
        if let Err(error) = self.write_to_path(path) {
            self.types[index].name = previous;
            return Err(format!("Could not save ({error})."));
        }
        Ok(())
    }

    /// Rename a saved type at `path`, keeping `plan`'s name, saved baseline,
    /// and status in sync when editing the renamed type.
    pub fn rename_type_for_plan_at_path(
        &mut self,
        old_name: &str,
        new_name: &str,
        plan: &mut ComponentPlan,
        path: &Path,
    ) {
        let trimmed = new_name.trim();
        match self.rename_type_at_path(old_name, trimmed, path) {
            Ok(()) => {
                if plan.name.trim() == old_name {
                    plan.name = trimmed.to_owned();
                }
                if plan.saved_name.trim() == old_name {
                    plan.saved_name = trimmed.to_owned();
                }
                if let Some(PendingBuilderAction::LoadType(block)) = &mut plan.pending_action {
                    if block.name == old_name {
                        block.name = trimmed.to_owned();
                    }
                }
                if plan.rename_target.as_deref() == Some(old_name) {
                    plan.cancel_rename();
                }
                plan.status = if old_name == trimmed {
                    format!("Kept {trimmed}.")
                } else {
                    format!("Renamed {old_name} to {trimmed}.")
                };
            }
            Err(error) => {
                plan.status = error;
            }
        }
    }

    /// Rename a saved type in `customs.json`, updating `plan.name` when editing
    /// it and reporting the result in `plan.status`.
    pub fn rename_type(&mut self, old_name: &str, new_name: &str, plan: &mut ComponentPlan) {
        self.rename_type_for_plan_at_path(old_name, new_name, plan, &customs_path());
    }

    /// Write the whole library to `path` atomically.
    pub fn write_to_path(&self, path: &Path) -> std::io::Result<()> {
        let file = CustomLibraryFile {
            types: self.types.clone(),
        };
        let text = serde_json::to_string_pretty(&file).map_err(std::io::Error::other)?;
        write_atomic(path, text.as_bytes())
    }
}

/// On-disk shape of `customs.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct CustomLibraryFile {
    types: Vec<CustomType>,
}

/// `customs.json` in the project folder.
fn customs_path() -> PathBuf {
    project_dir().join("customs.json")
}

/// Startup system: load the saved custom types.
pub fn load_saved(mut library: ResMut<CustomLibrary>) {
    *library = CustomLibrary::load();
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use crate::layout::model::CustomRole;

    use super::*;

    struct TestTempDir {
        path: PathBuf,
    }

    impl TestTempDir {
        fn new(label: &str) -> Self {
            static NEXT_ID: AtomicU64 = AtomicU64::new(0);
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let pid = std::process::id();
            let path = std::env::temp_dir().join(format!("woodworking_builder_{label}_{pid}_{id}"));
            std::fs::create_dir_all(&path).expect("create test temp dir");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TestTempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn assert_no_tmp_files(dir: &Path) {
        let stray: Vec<_> = std::fs::read_dir(dir)
            .expect("read test directory")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name())
            .filter(|name| name.to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(
            stray.is_empty(),
            "unexpected leftover .tmp files in {}: {stray:?}",
            dir.display()
        );
    }

    fn sample_custom_type(name: &str) -> CustomType {
        let mut block = CustomType::empty(name);
        block.boards.push(CustomRole::Wall.default_board());
        block.sanitize();
        block
    }

    #[test]
    fn custom_library_write_to_path_creates_parents_writes_valid_json_and_overwrites() {
        let dir = TestTempDir::new("customs_write");
        let path = dir.path().join("nested").join("customs.json");

        let mut library = CustomLibrary {
            types: vec![sample_custom_type("Shelf Unit")],
        };
        library
            .write_to_path(&path)
            .expect("initial CustomLibrary::write_to_path");
        assert_no_tmp_files(path.parent().unwrap());

        let text = std::fs::read_to_string(&path).expect("read customs.json");
        let parsed: CustomLibraryFile =
            serde_json::from_str(&text).expect("parse written customs.json");
        assert_eq!(parsed.types.len(), 1);
        assert_eq!(parsed.types[0].name, "Shelf Unit");
        assert_eq!(parsed.types[0].boards.len(), 1);

        // Overwrite with an updated library and confirm valid JSON and no stray .tmp files.
        library.types.push(sample_custom_type("Corner Box"));
        library
            .write_to_path(&path)
            .expect("overwrite CustomLibrary::write_to_path");
        assert_no_tmp_files(path.parent().unwrap());

        let updated_text = std::fs::read_to_string(&path).expect("read updated customs.json");
        let updated: CustomLibraryFile =
            serde_json::from_str(&updated_text).expect("parse updated customs.json");
        assert_eq!(updated.types.len(), 2);
        assert_eq!(updated.types[0].name, "Shelf Unit");
        assert_eq!(updated.types[1].name, "Corner Box");
    }

    #[test]
    fn custom_library_write_to_path_cleans_up_and_preserves_existing_on_failure() {
        let dir = TestTempDir::new("customs_fail");
        let library = CustomLibrary {
            types: vec![sample_custom_type("Bench")],
        };

        // Target is an existing directory: rename fails and temp file is removed.
        let occupied_dir = dir.path().join("customs_dir");
        std::fs::create_dir(&occupied_dir).expect("create occupied dir");
        assert!(library.write_to_path(&occupied_dir).is_err());
        assert_no_tmp_files(dir.path());

        // Existing valid file is preserved when a subsequent write into a read-only parent fails.
        let save_dir = dir.path().join("saved");
        let file_path = save_dir.join("customs.json");
        library
            .write_to_path(&file_path)
            .expect("write initial customs.json");
        let original_text = std::fs::read_to_string(&file_path).expect("read initial customs.json");

        // Non-directory parent (target beneath existing file) fails without altering the file.
        assert!(library.write_to_path(&file_path.join("child.json")).is_err());
        assert_eq!(
            std::fs::read_to_string(&file_path).expect("read customs.json after parent error"),
            original_text
        );
        assert_no_tmp_files(&save_dir);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            struct RestoreMode<'a>(&'a Path, u32);
            impl Drop for RestoreMode<'_> {
                fn drop(&mut self) {
                    let _ =
                        std::fs::set_permissions(self.0, std::fs::Permissions::from_mode(self.1));
                }
            }

            let original_mode = std::fs::metadata(&save_dir).unwrap().permissions().mode();
            std::fs::set_permissions(&save_dir, std::fs::Permissions::from_mode(0o555))
                .expect("make save_dir read-only");
            let _restore = RestoreMode(&save_dir, original_mode);

            let probe = save_dir.join(".writable_probe");
            let root_bypass = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&probe)
                .is_ok();
            if root_bypass {
                let _ = std::fs::remove_file(&probe);
            } else {
                let updated = CustomLibrary {
                    types: vec![sample_custom_type("Should Not Overwrite")],
                };
                assert!(
                    updated.write_to_path(&file_path).is_err(),
                    "write into read-only dir must fail"
                );
                assert_eq!(
                    std::fs::read_to_string(&file_path).expect("read preserved customs.json"),
                    original_text
                );
                assert_no_tmp_files(&save_dir);
            }
        }
    }

    #[test]
    fn custom_library_delete_type_at_path_removes_existing_and_writes_atomically() {
        let dir = TestTempDir::new("delete_existing");
        let path = dir.path().join("customs.json");
        let mut library = CustomLibrary {
            types: vec![
                sample_custom_type("Shelf Unit"),
                sample_custom_type("Corner Box"),
            ],
        };
        library.write_to_path(&path).expect("write initial library");

        let removed = library
            .delete_type_at_path("Shelf Unit", &path)
            .expect("delete existing type");
        assert!(removed);
        assert_eq!(library.types.len(), 1);
        assert_eq!(library.types[0].name, "Corner Box");
        assert_no_tmp_files(dir.path());

        let text = std::fs::read_to_string(&path).expect("read customs.json after delete");
        let parsed: CustomLibraryFile =
            serde_json::from_str(&text).expect("parse customs.json after delete");
        assert_eq!(parsed.types.len(), 1);
        assert_eq!(parsed.types[0].name, "Corner Box");
    }

    #[test]
    fn custom_library_delete_type_at_path_missing_returns_false_without_writing() {
        let dir = TestTempDir::new("delete_missing");
        let path = dir.path().join("customs.json");
        let mut library = CustomLibrary {
            types: vec![sample_custom_type("Shelf Unit")],
        };

        let removed = library
            .delete_type_at_path("Nonexistent", &path)
            .expect("delete missing type");
        assert!(!removed);
        assert_eq!(library.types.len(), 1);
        assert_eq!(library.types[0].name, "Shelf Unit");
        assert!(
            !path.exists(),
            "missing delete should not write customs.json"
        );
    }

    #[test]
    fn custom_library_delete_type_at_path_rolls_back_on_write_failure() {
        let dir = TestTempDir::new("delete_rollback");
        let occupied_dir = dir.path().join("customs_dir");
        std::fs::create_dir(&occupied_dir).expect("create occupied dir");

        let mut library = CustomLibrary {
            types: vec![
                sample_custom_type("First"),
                sample_custom_type("Second"),
                sample_custom_type("Third"),
            ],
        };

        let err = library
            .delete_type_at_path("Second", &occupied_dir)
            .expect_err("writing to directory must fail");
        assert!(err.contains("Could not save"));
        let names: Vec<_> = library.types.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, vec!["First", "Second", "Third"]);
        assert_no_tmp_files(dir.path());
    }

    #[test]
    fn custom_library_rename_type_at_path_trims_updates_and_writes_atomically() {
        let dir = TestTempDir::new("rename_success");
        let path = dir.path().join("customs.json");
        let mut library = CustomLibrary {
            types: vec![
                sample_custom_type("Shelf Unit"),
                sample_custom_type("Corner Box"),
            ],
        };
        library.write_to_path(&path).expect("write initial library");

        library
            .rename_type_at_path("Shelf Unit", "  Wall Shelf  ", &path)
            .expect("rename type");
        assert_eq!(library.types[0].name, "Wall Shelf");
        assert_eq!(library.types[1].name, "Corner Box");
        assert_no_tmp_files(dir.path());

        let text = std::fs::read_to_string(&path).expect("read customs.json after rename");
        let parsed: CustomLibraryFile =
            serde_json::from_str(&text).expect("parse customs.json after rename");
        assert_eq!(parsed.types[0].name, "Wall Shelf");
        assert_eq!(parsed.types[1].name, "Corner Box");
    }

    #[test]
    fn custom_library_rename_type_at_path_rejects_empty_missing_and_duplicate() {
        let dir = TestTempDir::new("rename_reject");
        let path = dir.path().join("customs.json");
        let mut library = CustomLibrary {
            types: vec![
                sample_custom_type("Shelf Unit"),
                sample_custom_type("Corner Box"),
            ],
        };

        assert!(library.rename_type_at_path("Shelf Unit", "", &path).is_err());
        assert!(library
            .rename_type_at_path("Shelf Unit", "   \t  ", &path)
            .is_err());
        assert!(library
            .rename_type_at_path("Missing Type", "New Name", &path)
            .is_err());
        assert!(library
            .rename_type_at_path("Shelf Unit", "Corner Box", &path)
            .is_err());
        assert!(library
            .rename_type_at_path("Shelf Unit", "  Corner Box  ", &path)
            .is_err());

        let names: Vec<_> = library.types.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, vec!["Shelf Unit", "Corner Box"]);
        assert!(
            !path.exists(),
            "rejected renames should not write customs.json"
        );
    }

    #[test]
    fn custom_library_rename_type_at_path_same_name_is_clean_noop() {
        let dir = TestTempDir::new("rename_noop");
        let occupied_dir = dir.path().join("customs_dir");
        std::fs::create_dir(&occupied_dir).expect("create occupied dir");

        let mut library = CustomLibrary {
            types: vec![sample_custom_type("Shelf Unit")],
        };

        library
            .rename_type_at_path("Shelf Unit", "Shelf Unit", &occupied_dir)
            .expect("exact same-name rename is a no-op");
        library
            .rename_type_at_path("Shelf Unit", "  Shelf Unit  ", &occupied_dir)
            .expect("trimmed same-name rename is a no-op");
        assert_eq!(library.types[0].name, "Shelf Unit");
    }

    #[test]
    fn custom_library_rename_type_at_path_rolls_back_on_write_failure() {
        let dir = TestTempDir::new("rename_rollback");
        let occupied_dir = dir.path().join("customs_dir");
        std::fs::create_dir(&occupied_dir).expect("create occupied dir");

        let mut library = CustomLibrary {
            types: vec![sample_custom_type("Shelf Unit")],
        };

        let err = library
            .rename_type_at_path("Shelf Unit", "Renamed Shelf", &occupied_dir)
            .expect_err("writing to directory must fail");
        assert!(err.contains("Could not save"));
        assert_eq!(library.types[0].name, "Shelf Unit");
        assert_no_tmp_files(dir.path());
    }

    #[test]
    fn component_plan_undo_redo_restores_boards_selection_and_mesh_dirty() {
        let mut plan = ComponentPlan {
            mesh_dirty: false,
            ..Default::default()
        };
        assert!(!plan.can_undo());
        assert!(!plan.can_redo());
        assert!(!plan.undo());
        assert!(!plan.redo());
        assert!(!plan.mesh_dirty);

        // Edit 1: add a board and select index 0.
        plan.record_undo();
        let mut board0 = CustomRole::Wall.default_board();
        board0.x_mm = 100.0;
        plan.boards.push(board0);
        plan.selected = Some(0);

        // Edit 2: move board0 and add board1, selecting index 1.
        plan.record_undo();
        plan.boards[0].x_mm = 250.0;
        let mut board1 = CustomRole::Plank.default_board();
        board1.x_mm = 400.0;
        plan.boards.push(board1);
        plan.selected = Some(1);
        plan.drag.kind = DragKind::Move;
        plan.ui_field_editing = Some((1, "X"));
        plan.mesh_dirty = false;

        assert!(plan.can_undo());
        assert!(!plan.can_redo());

        // Undo Edit 2.
        assert!(plan.undo());
        assert_eq!(plan.boards.len(), 1);
        assert_eq!(plan.boards[0].x_mm, 100.0);
        assert_eq!(plan.selected, Some(0));
        assert!(plan.mesh_dirty);
        assert_eq!(plan.drag.kind, DragKind::Idle);
        assert_eq!(plan.ui_field_editing, None);
        assert!(plan.can_undo());
        assert!(plan.can_redo());

        // Undo Edit 1.
        plan.mesh_dirty = false;
        assert!(plan.undo());
        assert!(plan.boards.is_empty());
        assert_eq!(plan.selected, None);
        assert!(plan.mesh_dirty);
        assert!(!plan.can_undo());
        assert!(plan.can_redo());

        // Redo Edit 1.
        plan.mesh_dirty = false;
        assert!(plan.redo());
        assert_eq!(plan.boards.len(), 1);
        assert_eq!(plan.boards[0].x_mm, 100.0);
        assert_eq!(plan.selected, Some(0));
        assert!(plan.mesh_dirty);

        // Redo Edit 2.
        plan.mesh_dirty = false;
        assert!(plan.redo());
        assert_eq!(plan.boards.len(), 2);
        assert_eq!(plan.boards[0].x_mm, 250.0);
        assert_eq!(plan.boards[1].x_mm, 400.0);
        assert_eq!(plan.selected, Some(1));
        assert!(plan.mesh_dirty);
        assert!(!plan.can_redo());
    }

    #[test]
    fn component_plan_undo_history_is_bounded_at_plan_history_limit() {
        let mut plan = ComponentPlan::default();
        let mut board = CustomRole::Wall.default_board();
        board.x_mm = 0.0;
        plan.boards.push(board);
        plan.selected = Some(0);

        let total_edits = PLAN_HISTORY_LIMIT + 5;
        for step in 1..=total_edits {
            plan.record_undo();
            plan.boards[0].x_mm = step as f32 * 10.0;
        }

        let mut undo_count = 0;
        while plan.undo() {
            undo_count += 1;
        }
        assert_eq!(undo_count, PLAN_HISTORY_LIMIT);
        // Oldest 5 snapshots (0..=4) were evicted; earliest reachable state is step 5.
        assert_eq!(plan.boards[0].x_mm, 50.0);
        assert!(!plan.can_undo());
        assert!(plan.can_redo());

        let mut redo_count = 0;
        while plan.redo() {
            redo_count += 1;
        }
        assert_eq!(redo_count, PLAN_HISTORY_LIMIT);
        assert_eq!(plan.boards[0].x_mm, total_edits as f32 * 10.0);
        assert!(!plan.can_redo());
    }

    #[test]
    fn component_plan_new_edit_clears_redo_stack() {
        let mut plan = ComponentPlan::default();
        plan.boards.push(CustomRole::Wall.default_board());
        plan.selected = Some(0);

        plan.record_undo();
        plan.boards[0].x_mm = 50.0;
        plan.record_undo();
        plan.boards[0].x_mm = 100.0;

        assert!(plan.undo());
        assert_eq!(plan.boards[0].x_mm, 50.0);
        assert!(plan.can_redo());

        // Recording a fresh edit discards the redo branch.
        plan.record_undo();
        plan.boards[0].x_mm = 75.0;
        assert!(!plan.can_redo());
        assert!(!plan.redo());

        assert!(plan.undo());
        assert_eq!(plan.boards[0].x_mm, 50.0);
    }

    #[test]
    fn component_plan_new_block_and_load_type_clear_history_and_rename() {
        let mut plan = ComponentPlan::default();
        plan.boards.push(CustomRole::Wall.default_board());
        plan.selected = Some(0);
        plan.record_undo();
        plan.boards[0].x_mm = 50.0;
        plan.record_undo();
        plan.boards[0].x_mm = 100.0;
        assert!(plan.undo());
        plan.begin_rename("Shelf Unit");
        plan.mesh_dirty = false;

        assert!(plan.can_undo());
        assert!(plan.can_redo());
        assert_eq!(plan.rename_target.as_deref(), Some("Shelf Unit"));

        plan.new_block();
        assert!(plan.boards.is_empty());
        assert_eq!(plan.selected, None);
        assert!(plan.mesh_dirty);
        assert!(!plan.can_undo());
        assert!(!plan.can_redo());
        assert_eq!(plan.rename_target, None);
        assert!(plan.rename_draft.is_empty());

        // Build history and rename state again, then load a saved type.
        plan.boards.push(CustomRole::Plank.default_board());
        plan.record_undo();
        plan.boards[0].x_mm = 60.0;
        plan.record_undo();
        plan.boards[0].x_mm = 120.0;
        assert!(plan.undo());
        plan.begin_rename("Corner Box");
        plan.mesh_dirty = false;

        let saved = sample_custom_type("Saved Bench");
        plan.load_type(&saved);
        assert_eq!(plan.name, "Saved Bench");
        assert_eq!(plan.boards, saved.boards);
        assert_eq!(plan.selected, None);
        assert!(plan.mesh_dirty);
        assert!(!plan.can_undo());
        assert!(!plan.can_redo());
        assert_eq!(plan.rename_target, None);
        assert!(plan.rename_draft.is_empty());
    }

    #[test]
    fn component_plan_duplicate_board_offsets_selects_and_undoes_cleanly() {
        let mut plan = ComponentPlan::default();
        let mut board = CustomRole::Wall.default_board();
        board.x_mm = 100.0;
        board.sanitize_and_rest();
        plan.boards.push(board.clone());
        plan.selected = Some(0);
        plan.mesh_dirty = false;

        let copy_index = plan
            .duplicate_board(0)
            .expect("duplicate existing board");
        assert_eq!(copy_index, 1);
        assert_eq!(plan.boards.len(), 2);
        assert_eq!(plan.boards[0].x_mm, 100.0);
        assert_eq!(plan.boards[1].x_mm, 140.0);
        assert_eq!(plan.boards[1].width_mm, board.width_mm);
        assert_eq!(plan.boards[1].height_mm, board.height_mm);
        assert_eq!(plan.selected, Some(1));
        assert!(plan.mesh_dirty);
        assert!(plan.can_undo());

        assert!(plan.undo());
        assert_eq!(plan.boards.len(), 1);
        assert_eq!(plan.boards[0].x_mm, 100.0);
        assert_eq!(plan.selected, Some(0));

        assert!(plan.redo());
        assert_eq!(plan.boards.len(), 2);
        assert_eq!(plan.boards[1].x_mm, 140.0);
        assert_eq!(plan.selected, Some(1));
    }

    #[test]
    fn component_plan_duplicate_board_clamps_near_bounds_and_handles_out_of_bounds() {
        let mut plan = ComponentPlan::default();
        let mut edge_board = CustomRole::Wall.default_board();
        edge_board.x_mm = 9980.0;
        edge_board.y_mm = -50.0;
        plan.boards.push(edge_board);
        plan.selected = Some(0);
        plan.mesh_dirty = false;

        // Out-of-bounds index returns None without recording undo or marking mesh dirty.
        assert_eq!(plan.duplicate_board(5), None);
        assert_eq!(plan.boards.len(), 1);
        assert_eq!(plan.selected, Some(0));
        assert!(!plan.can_undo());
        assert!(!plan.mesh_dirty);

        // Duplicating near +10000 mm clamps X to 10000 mm and rests the copy on the floor.
        let copy_index = plan
            .duplicate_board(0)
            .expect("duplicate edge board");
        assert_eq!(copy_index, 1);
        assert_eq!(plan.boards[1].x_mm, *CustomBoard::POSITION_RANGE_MM.end());
        assert!(plan.boards[1].y_mm >= plan.boards[1].world_half_mm().y - 1e-3);
        assert_eq!(plan.selected, Some(1));
        assert!(plan.mesh_dirty);
    }

    #[test]
    fn component_plan_dirty_lifecycle_across_edits_undo_redo_and_save() {
        let dir = TestTempDir::new("plan_dirty_lifecycle");
        let path = dir.path().join("customs.json");
        let mut library = CustomLibrary::default();
        let mut plan = ComponentPlan::default();

        // Default empty block starts clean; whitespace around name does not mark dirty.
        assert!(!plan.is_dirty());
        plan.name = "  New block  ".into();
        assert!(!plan.is_dirty());

        // Adding a board makes the plan dirty; undoing back to empty makes it clean.
        plan.record_undo();
        let mut board = CustomRole::Wall.default_board();
        board.width_mm = 0.0; // unsanitized dimension to verify sanitization on save
        board.y_mm = -20.0;
        plan.boards.push(board);
        assert!(plan.is_dirty());

        assert!(plan.undo());
        assert!(!plan.is_dirty());
        assert!(plan.redo());
        assert!(plan.is_dirty());

        // Saving with trailing whitespace and unsanitized board writes sanitized data
        // and leaves the plan clean.
        plan.name = "  Wall Unit  ".into();
        plan.mesh_dirty = false;
        assert!(library.save_plan_at_path(&mut plan, &path));
        assert_eq!(plan.name, "Wall Unit");
        assert!(plan.boards[0].width_mm >= 1.0);
        assert!(plan.mesh_dirty);
        assert!(!plan.is_dirty());
        assert_eq!(plan.status, "Saved Wall Unit.");
        assert_eq!(library.types.len(), 1);
        assert_eq!(library.types[0].name, "Wall Unit");
        assert_eq!(library.types[0].boards, plan.boards);
        assert_no_tmp_files(dir.path());

        // Further edit marks dirty; undoing back to the saved boards returns to clean.
        plan.record_undo();
        plan.boards[0].x_mm += 50.0;
        assert!(plan.is_dirty());
        assert!(plan.undo());
        assert!(!plan.is_dirty());
    }

    #[test]
    fn custom_library_save_plan_at_path_failure_rolls_back_and_preserves_dirty() {
        let dir = TestTempDir::new("plan_save_fail");
        let occupied_dir = dir.path().join("customs_dir");
        std::fs::create_dir(&occupied_dir).expect("create occupied dir");

        let mut library = CustomLibrary::default();
        let mut plan = ComponentPlan {
            name: "   ".into(),
            ..Default::default()
        };

        // Rejecting empty name or empty boards leaves dirty state intact.
        assert!(plan.is_dirty());
        assert!(!library.save_plan_at_path(&mut plan, &occupied_dir));
        assert!(plan.is_dirty());
        assert!(library.types.is_empty());

        plan.name = "Shelf".into();
        assert!(!library.save_plan_at_path(&mut plan, &occupied_dir));
        assert!(plan.is_dirty());
        assert!(library.types.is_empty());

        // Write failure on new type rolls back `library.types` and keeps `plan` dirty.
        plan.boards.push(CustomRole::Wall.default_board());
        assert!(plan.is_dirty());
        assert!(!library.save_plan_at_path(&mut plan, &occupied_dir));
        assert!(plan.is_dirty());
        assert!(library.types.is_empty());
        assert!(plan.status.starts_with("Could not save"));
        assert_no_tmp_files(dir.path());

        // Write failure when updating an existing type restores the previous entry and keeps dirty.
        let existing = sample_custom_type("Shelf");
        library.types.push(existing.clone());
        plan.boards.push(CustomRole::Plank.default_board());
        assert!(!library.save_plan_at_path(&mut plan, &occupied_dir));
        assert!(plan.is_dirty());
        assert_eq!(library.types.len(), 1);
        assert_eq!(library.types[0], existing);
        assert!(plan.status.starts_with("Could not save"));
        assert_no_tmp_files(dir.path());
    }

    #[test]
    fn component_plan_destructive_actions_confirm_when_dirty_and_run_when_clean() {
        let mut plan = ComponentPlan::default();
        let shelf = sample_custom_type("Shelf");
        let bench = sample_custom_type("Bench");

        // Clean state runs LoadType and NewBlock immediately with no pending confirmation.
        plan.request_load_type(shelf.clone());
        assert_eq!(plan.pending_action, None);
        assert_eq!(plan.name, "Shelf");
        assert_eq!(plan.boards, shelf.boards);
        assert!(!plan.is_dirty());

        plan.request_new_block();
        assert_eq!(plan.pending_action, None);
        assert_eq!(plan.name, DEFAULT_BLOCK_NAME);
        assert!(plan.boards.is_empty());
        assert!(!plan.is_dirty());
        assert!(!plan.confirm_pending_action());

        // Dirty state queues NewBlock without discarding edits until confirmed.
        plan.name = "Custom Draft".into();
        plan.boards.push(CustomRole::Wall.default_board());
        assert!(plan.is_dirty());

        plan.request_new_block();
        assert_eq!(plan.pending_action, Some(PendingBuilderAction::NewBlock));
        assert_eq!(plan.name, "Custom Draft");
        assert_eq!(plan.boards.len(), 1);

        // Cancelling dismisses the prompt and keeps unsaved edits.
        plan.cancel_pending_action();
        assert_eq!(plan.pending_action, None);
        assert_eq!(plan.boards.len(), 1);
        assert!(plan.is_dirty());

        // Confirming NewBlock discards edits and returns to a clean empty block.
        plan.request_new_block();
        assert!(plan.confirm_pending_action());
        assert_eq!(plan.pending_action, None);
        assert_eq!(plan.name, DEFAULT_BLOCK_NAME);
        assert!(plan.boards.is_empty());
        assert!(!plan.is_dirty());

        // Dirty state queues LoadType and loads it only upon confirmation.
        plan.boards.push(CustomRole::Plank.default_board());
        assert!(plan.is_dirty());
        plan.request_load_type(bench.clone());
        assert_eq!(
            plan.pending_action,
            Some(PendingBuilderAction::LoadType(bench.clone()))
        );
        assert_eq!(plan.name, DEFAULT_BLOCK_NAME);

        assert!(plan.confirm_pending_action());
        assert_eq!(plan.pending_action, None);
        assert_eq!(plan.name, "Bench");
        assert_eq!(plan.boards, bench.boards);
        assert!(!plan.is_dirty());
    }

    #[test]
    fn custom_library_rename_type_for_plan_at_path_preserves_clean_and_dirty_state() {
        let dir = TestTempDir::new("rename_for_plan");
        let path = dir.path().join("customs.json");
        let shelf = sample_custom_type("Shelf");
        let bench = sample_custom_type("Bench");
        let mut library = CustomLibrary {
            types: vec![shelf.clone(), bench.clone()],
        };
        library.write_to_path(&path).expect("write initial library");

        // Renaming a clean currently-loaded type (even with whitespace around plan.name) stays clean.
        let mut plan = ComponentPlan::default();
        plan.load_type(&shelf);
        plan.name = "  Shelf  ".into();
        assert!(!plan.is_dirty());

        library.rename_type_for_plan_at_path("Shelf", "Wall Shelf", &mut plan, &path);
        assert_eq!(plan.name, "Wall Shelf");
        assert!(!plan.is_dirty());

        // Renaming a modified currently-loaded type keeps it dirty.
        plan.boards[0].x_mm += 30.0;
        assert!(plan.is_dirty());
        plan.request_load_type(bench.clone());
        assert_eq!(
            plan.pending_action,
            Some(PendingBuilderAction::LoadType(bench))
        );

        library.rename_type_for_plan_at_path("Wall Shelf", "Tall Shelf", &mut plan, &path);
        assert_eq!(plan.name, "Tall Shelf");
        assert!(plan.is_dirty());

        // Renaming the type referenced by a queued LoadType updates the queued action name.
        library.rename_type_for_plan_at_path("Bench", "Work Bench", &mut plan, &path);
        assert!(matches!(
            &plan.pending_action,
            Some(PendingBuilderAction::LoadType(block)) if block.name == "Work Bench"
        ));
    }

    #[test]
    fn custom_library_delete_type_for_plan_at_path_clears_stale_pending_load_and_rename() {
        let dir = TestTempDir::new("delete_for_plan");
        let path = dir.path().join("customs.json");
        let shelf = sample_custom_type("Shelf");
        let bench = sample_custom_type("Bench");
        let mut library = CustomLibrary {
            types: vec![shelf.clone(), bench.clone()],
        };
        library.write_to_path(&path).expect("write initial library");

        let mut plan = ComponentPlan::default();
        plan.boards.push(CustomRole::Plank.default_board());
        assert!(plan.is_dirty());

        // Deleting an unrelated type keeps a queued LoadType for Shelf intact.
        plan.request_load_type(shelf.clone());
        plan.begin_rename("Shelf");
        library.delete_type_for_plan_at_path("Bench", &mut plan, &path);
        assert_eq!(
            plan.pending_action,
            Some(PendingBuilderAction::LoadType(shelf))
        );
        assert_eq!(plan.rename_target.as_deref(), Some("Shelf"));
        assert_eq!(plan.status, "Deleted Bench.");

        // Deleting Shelf clears both the stale queued LoadType and inline rename state.
        library.delete_type_for_plan_at_path("Shelf", &mut plan, &path);
        assert_eq!(plan.pending_action, None);
        assert_eq!(plan.rename_target, None);
        assert_eq!(plan.status, "Deleted Shelf.");

        // Deleting a type does not clear a queued NewBlock action.
        let extra = sample_custom_type("Extra");
        library.types.push(extra);
        plan.request_new_block();
        library.delete_type_for_plan_at_path("Extra", &mut plan, &path);
        assert_eq!(plan.pending_action, Some(PendingBuilderAction::NewBlock));
    }
}
