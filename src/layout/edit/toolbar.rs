//! The bar across the top of the window: app name, open file, the two
//! planner buttons in the middle, and Undo / Redo / Load / Save on the right.

use bevy_egui::egui;

use super::files::{begin_dialog, perform_history, save_layout};
use super::sidebar::{PlannerLinks, RoomDocument};
use crate::builder;
use crate::cutting;
use crate::layout::model::{resolve_layout_path, PendingRoomAction};
use crate::layout::project::{DialogRequest, NativeDialog};
use crate::theme;

/// The top bar. See the top of this file.
pub(super) fn draw_toolbar(
    ui: &mut egui::Ui,
    doc: &mut RoomDocument,
    planners: &mut PlannerLinks,
    dialogs: &mut NativeDialog,
) {
    let cream = theme::ink();
    let muted = theme::muted();
    let error = doc.editor.status.starts_with("Could") || doc.editor.status.starts_with("No file");
    ui.horizontal(|ui| {
        ui.set_min_height(48.0);
        let origin = ui.cursor().min;
        let full_width = ui.available_width();
        ui.set_min_width(full_width);
        ui.label(
            egui::RichText::new("Woodworking")
                .strong()
                .size(16.0)
                .color(theme::heading()),
        );
        ui.add_space(6.0);
        egui::Frame::new()
            .fill(theme::chip())
            .corner_radius(egui::CornerRadius::same(6))
            .inner_margin(egui::Margin::symmetric(10, 4))
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(toolbar_file_label(
                        &doc.editor.path,
                        doc.history.is_dirty(),
                    ))
                    .strong()
                    .color(cream),
                );
            });
        let planner = |label: &str| {
            egui::Button::new(egui::RichText::new(label).size(16.0).strong())
                .min_size(egui::vec2(210.0, 40.0))
        };
        let gap = 12.0;
        let button_size = egui::vec2(210.0, 40.0);
        let pair = button_size.x * 2.0 + gap;
        let x = origin.x + (full_width - pair) * 0.5;
        let y = origin.y + 4.0;
        if ui
            .put(
                egui::Rect::from_min_size(egui::pos2(x, y), button_size),
                planner("Cut planner"),
            )
            .clicked()
        {
            cutting::request_open(&mut planners.cut_window);
        }
        if ui
            .put(
                egui::Rect::from_min_size(egui::pos2(x + button_size.x + gap, y), button_size),
                planner("Component planner"),
            )
            .clicked()
        {
            builder::request_open(&mut planners.component_window);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add_enabled(doc.history.can_redo(), egui::Button::new("Redo"))
                .clicked()
            {
                perform_history(
                    true,
                    &mut doc.history,
                    &mut doc.commands,
                    &mut doc.room,
                    &mut doc.editor,
                    &mut doc.selection,
                    &doc.pieces,
                );
            }
            if ui
                .add_enabled(doc.history.can_undo(), egui::Button::new("Undo"))
                .clicked()
            {
                perform_history(
                    false,
                    &mut doc.history,
                    &mut doc.commands,
                    &mut doc.room,
                    &mut doc.editor,
                    &mut doc.selection,
                    &doc.pieces,
                );
            }
            if ui.button("Load").clicked()
                && doc
                    .editor
                    .request_action(PendingRoomAction::Load, doc.history.is_dirty())
            {
                begin_dialog(dialogs, &mut doc.editor, DialogRequest::Open);
            }
            if ui.button("Save").clicked() {
                save_layout(
                    &mut doc.editor,
                    &doc.room,
                    &doc.pieces,
                    &planners.cut_job,
                    &mut doc.history,
                );
            }
            if ui.button("Save As").clicked() {
                begin_dialog(dialogs, &mut doc.editor, DialogRequest::Save);
            }
            if !doc.editor.status.is_empty() {
                let color = if error {
                    egui::Color32::from_rgb(255, 186, 150)
                } else {
                    muted
                };
                ui.label(egui::RichText::new(doc.editor.status.as_str()).color(color));
            }
        });
    });
}

/// The name shown in the toolbar. A file inside the project folder is shown
/// without the long folder path.
pub(super) fn layout_label(path: &str) -> String {
    let resolved = resolve_layout_path(path);
    resolved
        .strip_prefix(crate::layout::model::project_dir())
        .map(|relative| relative.display().to_string())
        .unwrap_or_else(|_| resolved.display().to_string())
}

/// Toolbar chip text for the active file, with a `*` marker when there are
/// unsaved edits.
pub(super) fn toolbar_file_label(path: &str, dirty: bool) -> String {
    let label = layout_label(path);
    if dirty {
        format!("{label} *")
    } else {
        label
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_file_label_marks_unsaved_changes_with_asterisk() {
        assert_eq!(toolbar_file_label("layout.json", false), "layout.json");
        assert_eq!(toolbar_file_label("layout.json", true), "layout.json *");
        assert_eq!(
            toolbar_file_label("jobs/kitchen.json", false),
            "jobs/kitchen.json"
        );
        assert_eq!(
            toolbar_file_label("jobs/kitchen.json", true),
            "jobs/kitchen.json *"
        );
    }
}
