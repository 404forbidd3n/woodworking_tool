//! Controls for the block being built. The 3D view is the rest of the window.

use std::ops::RangeInclusive;

use bevy::prelude::*;
use bevy_egui::{egui, EguiContext};

use crate::layout::model::{BoardShape, CustomBoard, CustomRole, LegStyle};
use crate::theme;

use super::{
    BuilderChrome, ComponentPlan, ComponentPlannerCamera, CustomLibrary, PendingBuilderAction,
};

/// egui system for the planner window: the toolbar and the sidebar. It also
/// records how much space they take in [`BuilderChrome`].
pub fn draw(
    mut contexts: Query<&mut EguiContext, With<ComponentPlannerCamera>>,
    mut plan: ResMut<ComponentPlan>,
    mut library: ResMut<CustomLibrary>,
    mut chrome: ResMut<BuilderChrome>,
) {
    let Ok(mut context) = contexts.single_mut() else {
        return;
    };
    let ctx = context.get_mut();
    theme::apply_theme(ctx);

    let redo_modifiers = egui::Modifiers {
        command: true,
        shift: true,
        ..default()
    };
    let redo_shortcut = ctx.input_mut(|input| {
        input.consume_key(redo_modifiers, egui::Key::Z)
            || input.consume_key(egui::Modifiers::COMMAND, egui::Key::Y)
    });
    let undo_shortcut = !redo_shortcut
        && ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::Z));
    if undo_shortcut && plan.undo() {
        plan.status = "Undone.".into();
    } else if redo_shortcut && plan.redo() {
        plan.status = "Redone.".into();
    }

    let mut viewport_ui = egui::Ui::new(
        ctx.clone(),
        "component_viewport".into(),
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(ctx.viewport_rect()),
    );
    let toolbar = egui::Panel::top("component_toolbar")
        .frame(theme::toolbar_frame())
        .show(&mut viewport_ui, |ui| {
            draw_toolbar(ui, &mut plan, &mut library)
        });
    chrome.toolbar = toolbar.response.rect.height();

    let side_max = (ctx.viewport_rect().width() * 0.42).clamp(320.0, 460.0);
    let side = egui::Panel::left("component_parts")
        .resizable(true)
        .default_size(360.0)
        .max_size(side_max)
        .frame(theme::sidebar_frame())
        .show(&mut viewport_ui, |ui| {
            draw_sidebar(ui, &mut plan, &mut library)
        });
    chrome.sidebar = side.response.rect.right();
}

/// Title shown in the component planner toolbar, with a `*` marker when the
/// block has unsaved changes.
pub(crate) fn toolbar_title(dirty: bool) -> &'static str {
    if dirty {
        "Component planner *"
    } else {
        "Component planner"
    }
}

/// Title, Save type, New block, Undo / Redo, and the status message.
fn draw_toolbar(ui: &mut egui::Ui, plan: &mut ComponentPlan, library: &mut CustomLibrary) {
    if !plan.is_dirty() {
        plan.cancel_pending_action();
    }
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(toolbar_title(plan.is_dirty()))
                .strong()
                .size(16.0)
                .color(theme::heading()),
        );
        if ui.button("Save type").clicked() {
            library.save_plan(plan);
        }
        if ui.button("New block").clicked() {
            plan.request_new_block();
        }
        if ui
            .add_enabled(plan.can_undo(), egui::Button::new("Undo"))
            .clicked()
            && plan.undo()
        {
            plan.status = "Undone.".into();
        }
        if ui
            .add_enabled(plan.can_redo(), egui::Button::new("Redo"))
            .clicked()
            && plan.redo()
        {
            plan.status = "Redone.".into();
        }
        if !plan.status.is_empty() {
            ui.label(egui::RichText::new(plan.status.as_str()).color(theme::muted()));
        }
    });
    if let Some(action) = plan.pending_action.clone() {
        ui.add_space(4.0);
        egui::Frame::new()
            .fill(theme::chip())
            .corner_radius(egui::CornerRadius::same(4))
            .inner_margin(egui::Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let prompt = match &action {
                        PendingBuilderAction::NewBlock => {
                            "Discard unsaved changes and start a new block?".to_owned()
                        }
                        PendingBuilderAction::LoadType(block) => {
                            format!("Discard unsaved changes and load {}?", block.name)
                        }
                    };
                    ui.label(
                        egui::RichText::new(prompt)
                            .strong()
                            .color(egui::Color32::from_rgb(255, 186, 150)),
                    );
                    if ui.button("Discard").clicked() {
                        plan.confirm_pending_action();
                    }
                    let escape = ui.input(|input| input.key_pressed(egui::Key::Escape));
                    if ui.button("Cancel").clicked() || escape {
                        plan.cancel_pending_action();
                    }
                });
            });
    }
}

/// Everything on the left: help text, name, "Add a board" buttons, the list
/// of boards, saved types, and the editor for the selected board.
fn draw_sidebar(ui: &mut egui::Ui, plan: &mut ComponentPlan, library: &mut CustomLibrary) {
    egui::ScrollArea::vertical()
        .id_salt("component_sidebar")
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(
                    "Drag a board to move it. Shift-drag raises it. Arrow keys nudge it, or pan the camera when nothing is selected. Ctrl+arrows pans too. Middle-drag or Alt-drag orbits. Right-drag pans. R rotates, D duplicates, and Delete removes the selected board.",
                )
                .color(theme::muted()),
            );
            ui.add_space(6.0);
            ui.label(egui::RichText::new("Name").color(theme::muted()));
            ui.text_edit_singleline(&mut plan.name);
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new("Add a board")
                    .strong()
                    .color(theme::heading()),
            );
            ui.horizontal_wrapped(|ui| {
                for role in CustomRole::ALL {
                    if ui.button(role.label()).clicked() {
                        let mut board = role.default_board();
                        let count = plan.boards.iter().filter(|saved| saved.role == role).count();
                        board.x_mm += count as f32 * 40.0;
                        push_board(plan, board);
                    }
                }
            });
            ui.add_space(4.0);
            ui.label(egui::RichText::new("Shapes").color(theme::muted()));
            ui.horizontal_wrapped(|ui| {
                if ui.button("Triangle wall").clicked() {
                    push_board(plan, triangle_wall(BoardShape::Triangle));
                }
                if ui.button("Right triangle").clicked() {
                    push_board(plan, triangle_wall(BoardShape::RightTriangle));
                }
            });
            ui.label(egui::RichText::new("Legs").color(theme::muted()));
            ui.horizontal_wrapped(|ui| {
                for style in [
                    LegStyle::Plastic100,
                    LegStyle::Plastic150,
                    LegStyle::Metal100,
                    LegStyle::Metal150,
                    LegStyle::Wood100,
                ] {
                    if ui.button(style.label()).clicked() {
                        let count = plan
                            .boards
                            .iter()
                            .filter(|board| board.role == CustomRole::Leg)
                            .count();
                        push_board(plan, CustomBoard::leg_at(style, count));
                    }
                }
            });
            if ui.button("Add drawer").clicked() {
                plan.record_undo();
                let count = plan
                    .boards
                    .iter()
                    .filter(|board| board.role == CustomRole::Drawer)
                    .count();
                let set = CustomBoard::drawer_set(count);
                plan.boards.extend(set);
                plan.selected = Some(plan.boards.len() - 1);
                plan.mesh_dirty = true;
            }
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new("In this block")
                    .strong()
                    .color(theme::heading()),
            );
            if plan.boards.is_empty() {
                ui.label(
                    egui::RichText::new("Nothing added yet.")
                        .color(theme::muted()),
                );
            } else {
                let mut remove = None;
                for (index, board) in plan.boards.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let title = if board.shape == BoardShape::Box {
                            board.role.label().to_owned()
                        } else {
                            format!("{} · {}", board.role.label(), board.shape.label())
                        };
                        if ui
                            .selectable_label(plan.selected == Some(index), title)
                            .clicked()
                        {
                            plan.selected = Some(index);
                            plan.ui_field_editing = None;
                        }
                        if ui.button("Delete").clicked() {
                            remove = Some(index);
                        }
                    });
                }
                if let Some(index) = remove {
                    plan.remove_board(index);
                }
            }
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new("Saved types")
                    .strong()
                    .color(theme::heading()),
            );
            if library.types.is_empty() {
                ui.label(
                    egui::RichText::new("Nothing saved yet.")
                        .color(theme::muted()),
                );
            } else {
                let mut load = None;
                let mut rename_start = None;
                let mut rename_commit = None;
                let mut rename_cancel = false;
                let mut delete = None;
                for block in &library.types {
                    if plan.rename_target.as_deref() == Some(block.name.as_str()) {
                        ui.horizontal(|ui| {
                            let response = ui.add(
                                egui::TextEdit::singleline(&mut plan.rename_draft)
                                    .desired_width(150.0),
                            );
                            let enter = response.lost_focus()
                                && ui.input(|input| input.key_pressed(egui::Key::Enter));
                            let escape =
                                ui.input(|input| input.key_pressed(egui::Key::Escape));
                            if ui.small_button("Save").clicked() || enter {
                                rename_commit =
                                    Some((block.name.clone(), plan.rename_draft.clone()));
                            }
                            if ui.small_button("Cancel").clicked() || escape {
                                rename_cancel = true;
                            }
                        });
                    } else {
                        ui.horizontal(|ui| {
                            if ui
                                .selectable_label(plan.name == block.name, block.name.as_str())
                                .clicked()
                            {
                                load = Some(block.clone());
                            }
                            if ui.small_button("Rename").clicked() {
                                rename_start = Some(block.name.clone());
                            }
                            if ui.small_button("Delete").clicked() {
                                delete = Some(block.name.clone());
                            }
                        });
                    }
                }
                if let Some(block) = load {
                    plan.request_load_type(block);
                }
                if let Some(name) = rename_start {
                    plan.begin_rename(&name);
                }
                if rename_cancel {
                    plan.cancel_rename();
                }
                if let Some((old_name, new_name)) = rename_commit {
                    library.rename_type(&old_name, &new_name, plan);
                }
                if let Some(name) = delete {
                    library.delete_type(&name, plan);
                }
            }

            let Some(index) = plan.selected.filter(|index| *index < plan.boards.len()) else {
                plan.ui_field_editing = None;
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new("Select a board, or add one.")
                        .color(theme::muted()),
                );
                return;
            };
            ui.separator();
            ui.label(
                egui::RichText::new(plan.boards[index].role.label())
                    .strong()
                    .color(theme::heading()),
            );
            ui.horizontal_wrapped(|ui| {
                for role in CustomRole::ALL {
                    if ui
                        .selectable_label(plan.boards[index].role == role, role.label())
                        .clicked()
                        && plan.boards[index].role != role
                    {
                        plan.record_undo();
                        plan.boards[index].role = role;
                        if role == CustomRole::Leg && plan.boards[index].leg == LegStyle::None {
                            plan.boards[index].leg = LegStyle::Plastic100;
                        }
                        plan.mesh_dirty = true;
                    }
                }
            });
            ui.label(egui::RichText::new("Shape").color(theme::muted()));
            ui.horizontal_wrapped(|ui| {
                for shape in BoardShape::ALL {
                    if ui
                        .selectable_label(plan.boards[index].shape == shape, shape.label())
                        .clicked()
                        && plan.boards[index].shape != shape
                    {
                        plan.record_undo();
                        plan.boards[index].shape = shape;
                        plan.boards[index].rest_on_floor();
                        plan.mesh_dirty = true;
                    }
                }
            });
            if plan.boards[index].role == CustomRole::Leg {
                ui.label(egui::RichText::new("Leg type").color(theme::muted()));
                ui.horizontal_wrapped(|ui| {
                    for style in [
                        LegStyle::Plastic100,
                        LegStyle::Plastic150,
                        LegStyle::Metal100,
                        LegStyle::Metal150,
                        LegStyle::Wood100,
                    ] {
                        if ui
                            .selectable_label(plan.boards[index].leg == style, style.label())
                            .clicked()
                            && plan.boards[index].leg != style
                        {
                            plan.record_undo();
                            plan.boards[index].leg = style;
                            plan.boards[index].height_mm = style.height_mm().max(40.0);
                            plan.boards[index].rest_on_floor();
                            plan.mesh_dirty = true;
                        }
                    }
                });
            }
            let before_fields = plan.snapshot();
            let board = &mut plan.boards[index];
            let mut field_edit = FieldEdit::default();
            field_edit |= deg_field(ui, "Yaw", &mut board.yaw_deg);
            field_edit |= deg_field(ui, "Pitch", &mut board.pitch_deg);
            field_edit |= deg_field(ui, "Roll", &mut board.roll_deg);
            field_edit |= mm_field(ui, BoardField::Width, &mut board.width_mm);
            field_edit |= mm_field(ui, BoardField::Height, &mut board.height_mm);
            field_edit |= mm_field(ui, BoardField::Depth, &mut board.depth_mm);
            field_edit |= mm_field(ui, BoardField::X, &mut board.x_mm);
            field_edit |= mm_field(ui, BoardField::Y, &mut board.y_mm);
            field_edit |= mm_field(ui, BoardField::Z, &mut board.z_mm);
            if board.shape == BoardShape::Box {
                field_edit |= mm_field(ui, BoardField::HoleWidth, &mut board.hole_width_mm);
                field_edit |= mm_field(ui, BoardField::HoleHeight, &mut board.hole_height_mm);
                field_edit |= mm_field(ui, BoardField::HoleX, &mut board.hole_x_mm);
                field_edit |= mm_field(ui, BoardField::HoleY, &mut board.hole_y_mm);
            }
            if let Some(label) = field_edit.changed {
                board.sanitize_and_rest();
                let changed = *board != before_fields.boards[index];
                if changed {
                    let key = Some((index, label));
                    if plan.ui_field_editing != key {
                        plan.push_undo_snapshot(before_fields);
                        plan.ui_field_editing = key;
                    }
                    plan.mesh_dirty = true;
                }
            }
            let active_key = field_edit.active.map(|label| (index, label));
            if active_key != plan.ui_field_editing {
                plan.ui_field_editing = None;
            }
            if plan.boards[index].shape == BoardShape::Box {
                ui.label(
                    egui::RichText::new(
                        "The hole is cut through the depth. Set either size to 0 mm for a solid board.",
                    )
                    .color(theme::muted()),
                );
            }
            ui.horizontal(|ui| {
                if ui.button("Duplicate board").clicked() {
                    plan.duplicate_board(index);
                }
                if ui.button("Delete board").clicked() {
                    plan.remove_board(index);
                }
            });
        });
}

/// Add a board, select it, and record undo.
fn push_board(plan: &mut ComponentPlan, board: CustomBoard) {
    plan.record_undo();
    plan.boards.push(board);
    plan.selected = Some(plan.boards.len() - 1);
    plan.mesh_dirty = true;
}

/// A gable that sits on top of the default 720 mm cabinet.
fn triangle_wall(shape: BoardShape) -> CustomBoard {
    let mut board = CustomRole::Wall.default_board();
    board.shape = shape;
    board.width_mm = 564.0;
    board.height_mm = 220.0;
    board.depth_mm = 18.0;
    board.x_mm = 0.0;
    board.y_mm = 830.0;
    board.z_mm = -271.0;
    board
}

/// Edit state returned by numeric inspector fields so continuous drags coalesce
/// into a single undo entry per field.
#[derive(Clone, Copy, Default)]
struct FieldEdit {
    changed: Option<&'static str>,
    active: Option<&'static str>,
}

impl std::ops::BitOrAssign for FieldEdit {
    fn bitor_assign(&mut self, rhs: Self) {
        if self.changed.is_none() {
            self.changed = rhs.changed;
        }
        if self.active.is_none() {
            self.active = rhs.active;
        }
    }
}

/// Labeled angle field, -180° to 180°.
fn deg_field(ui: &mut egui::Ui, label: &'static str, value: &mut f32) -> FieldEdit {
    ui.horizontal(|ui| {
        ui.add_sized([52.0, 18.0], egui::Label::new(label));
        let response = ui.add(
            egui::DragValue::new(value)
                .range(-180.0..=180.0)
                .speed(0.5)
                .suffix("°"),
        );
        FieldEdit {
            changed: response.changed().then_some(label),
            active: (response.dragged() || response.has_focus()).then_some(label),
        }
    })
    .inner
}

/// Millimeter fields shown in the selected-board inspector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BoardField {
    Width,
    Height,
    Depth,
    X,
    Y,
    Z,
    HoleWidth,
    HoleHeight,
    HoleX,
    HoleY,
}

impl BoardField {
    /// Label displayed next to the field.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Width => "Width",
            Self::Height => "Height",
            Self::Depth => "Depth",
            Self::X => "X",
            Self::Y => "Y",
            Self::Z => "Z",
            Self::HoleWidth => "Hole W",
            Self::HoleHeight => "Hole H",
            Self::HoleX => "Hole X",
            Self::HoleY => "Hole Y",
        }
    }

    /// Allowed millimeter range for this field, shared with [`CustomBoard::sanitize`].
    pub(crate) const fn range_mm(self) -> RangeInclusive<f32> {
        match self {
            Self::Width | Self::Height | Self::Depth => CustomBoard::SIZE_RANGE_MM,
            Self::X | Self::Y | Self::Z => CustomBoard::POSITION_RANGE_MM,
            Self::HoleWidth | Self::HoleHeight => CustomBoard::HOLE_SIZE_RANGE_MM,
            Self::HoleX | Self::HoleY => CustomBoard::HOLE_OFFSET_RANGE_MM,
        }
    }
}

/// Labeled millimeter field clamped to the field's allowed range.
fn mm_field(ui: &mut egui::Ui, field: BoardField, value: &mut f32) -> FieldEdit {
    let label = field.label();
    ui.horizontal(|ui| {
        ui.add_sized([52.0, 18.0], egui::Label::new(label));
        let response = ui.add(
            egui::DragValue::new(value)
                .range(field.range_mm())
                .speed(1.0)
                .suffix(" mm"),
        );
        FieldEdit {
            changed: response.changed().then_some(label),
            active: (response.dragged() || response.has_focus()).then_some(label),
        }
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn board_field_ranges_match_custom_board_bounds() {
        for field in [BoardField::Width, BoardField::Height, BoardField::Depth] {
            let range = field.range_mm();
            assert_eq!(range, CustomBoard::SIZE_RANGE_MM, "{field:?}");
            assert_eq!(range, 1.0..=4000.0, "{field:?}");
            assert!(*range.start() > 0.0, "{field:?} must disallow <= 0");
            assert!(!range.contains(&0.0), "{field:?} must disallow 0");
            assert!(!range.contains(&-1.0), "{field:?} must disallow negatives");
            assert!(range.contains(&1.0), "{field:?} must allow min size");
            assert!(range.contains(&4000.0), "{field:?} must allow max size");
        }

        for field in [BoardField::HoleWidth, BoardField::HoleHeight] {
            let range = field.range_mm();
            assert_eq!(range, CustomBoard::HOLE_SIZE_RANGE_MM, "{field:?}");
            assert_eq!(range, 0.0..=4000.0, "{field:?}");
            assert!(!range.contains(&-0.1), "{field:?} must disallow negatives");
            assert!(range.contains(&0.0), "{field:?} must allow 0 (solid)");
            assert!(range.contains(&4000.0), "{field:?} must allow max hole size");
        }

        for field in [BoardField::X, BoardField::Y, BoardField::Z] {
            let range = field.range_mm();
            assert_eq!(range, CustomBoard::POSITION_RANGE_MM, "{field:?}");
            assert_eq!(range, -10000.0..=10000.0, "{field:?}");
            assert_eq!(*range.start(), -*range.end(), "{field:?} must be symmetric");
        }

        for field in [BoardField::HoleX, BoardField::HoleY] {
            let range = field.range_mm();
            assert_eq!(range, CustomBoard::HOLE_OFFSET_RANGE_MM, "{field:?}");
            assert_eq!(range, -4000.0..=4000.0, "{field:?}");
            assert_eq!(*range.start(), -*range.end(), "{field:?} must be symmetric");
        }
    }

    #[test]
    fn board_field_labels_cover_all_inspector_fields() {
        let cases = [
            (BoardField::Width, "Width"),
            (BoardField::Height, "Height"),
            (BoardField::Depth, "Depth"),
            (BoardField::X, "X"),
            (BoardField::Y, "Y"),
            (BoardField::Z, "Z"),
            (BoardField::HoleWidth, "Hole W"),
            (BoardField::HoleHeight, "Hole H"),
            (BoardField::HoleX, "Hole X"),
            (BoardField::HoleY, "Hole Y"),
        ];
        for (field, expected) in cases {
            assert_eq!(field.label(), expected);
        }
    }

    #[test]
    fn toolbar_title_marks_unsaved_changes_with_asterisk() {
        assert_eq!(toolbar_title(false), "Component planner");
        assert_eq!(toolbar_title(true), "Component planner *");
    }
}
