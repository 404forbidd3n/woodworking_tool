//! The main egui pass: the toolbar on top, the sidebar on the left, and the
//! docked Properties panel next to it.
//!
//! [`sidebar`] is the Bevy system. It reads the undo/redo/save shortcuts,
//! lays out the panels, and then records how much of the window they cover
//! in [`SidebarWidth`] and [`ToolbarHeight`], so the 3D view knows which
//! clicks are its own.
//!
//! The sidebar is a column of collapsible sections. Each section has its own
//! function below, in the same order they appear on screen:
//!
//! 1. [`view_section`] — camera presets and the snap grid
//! 2. [`room_section`] — room size, walls, doors and windows, utility pipes
//! 3. [`furniture_section`] — floor and wall cabinets
//! 4. [`customs_section`] — blocks saved from the component planner
//! 5. [`surfaces_section`] — worktops and tabletops
//! 6. [`appliances_section`] — fridge, oven, sinks, ...
//! 7. [`in_room_section`] — a list of every piece in the room
//! 8. [`selected_section`] — what is selected, and a button to edit it

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy_egui::{egui, EguiContexts};

use super::files::{begin_dialog, perform_history, save_layout};
use super::library::library_button;
use super::properties::{draw_context_menu, draw_properties_panel};
use super::spawn::{add_custom, add_piece, despawn_all};
use super::toolbar::draw_toolbar;
use super::widgets::mm_row;
use super::{PropertiesUi, SidebarWidth, ToolbarHeight};
use crate::builder::{ComponentWindow, CustomLibrary};
use crate::cutting::{CutJob, CutWindow};
use crate::layout::history::History;
use crate::layout::model::{
    example_layout, sanitize_openings, CornerStyle, Editor, Furniture, Kind, Opening, OpeningKind,
    PendingRoomAction, PipeColor, Placement, Room, Selection, WallSide, JOLLY_DEFAULT_MM,
};
use crate::layout::project::{DialogRequest, NativeDialog};
use crate::layout::view::OrbitCamera;
use crate::theme::{self, dropdown, toolbar_frame};

/// The query every sidebar section reads pieces through.
type Pieces<'w, 's> = Query<'w, 's, (Entity, &'static mut Furniture, &'static mut Transform)>;

/// Live room document state edited by the toolbar and sidebar.
#[derive(SystemParam)]
pub struct RoomDocument<'w, 's> {
    pub commands: Commands<'w, 's>,
    pub pieces: Pieces<'w, 's>,
    pub selection: ResMut<'w, Selection>,
    pub room: ResMut<'w, Room>,
    pub editor: ResMut<'w, Editor>,
    pub camera: Query<'w, 's, &'static mut OrbitCamera>,
    pub history: ResMut<'w, History>,
}

/// Panel layout measurements and Properties UI state owned by [`sidebar`].
#[derive(SystemParam)]
pub struct SidebarPanels<'w> {
    properties: ResMut<'w, PropertiesUi>,
    sidebar_width: ResMut<'w, SidebarWidth>,
    toolbar_height: ResMut<'w, ToolbarHeight>,
}

/// Cross-window planner resources touched by the toolbar and Customs list.
#[derive(SystemParam)]
pub struct PlannerLinks<'w> {
    pub cut_job: ResMut<'w, CutJob>,
    pub cut_window: ResMut<'w, CutWindow>,
    pub component_window: ResMut<'w, ComponentWindow>,
    pub library: Res<'w, CustomLibrary>,
}

// ---------------------------------------------------------------------------
// The system
// ---------------------------------------------------------------------------

/// The egui system for the main window. See the top of this file.
pub fn sidebar(
    mut contexts: EguiContexts,
    mut doc: RoomDocument,
    mut panels: SidebarPanels,
    mut planners: PlannerLinks,
    mut dialogs: NonSendMut<NativeDialog>,
) {
    let Ok(ctx) = contexts.ctx_mut() else {
        return;
    };
    theme::apply_theme(ctx);

    // --- Keyboard shortcuts egui would otherwise swallow -------------------

    // Cmd+S is read here so it still saves when Project is collapsed.
    let save_shortcut =
        ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::S));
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
    if save_shortcut {
        save_layout(
            &mut doc.editor,
            &doc.room,
            &doc.pieces,
            &planners.cut_job,
            &mut doc.history,
        );
    }
    if undo_shortcut {
        perform_history(
            false,
            &mut doc.history,
            &mut doc.commands,
            &mut doc.room,
            &mut doc.editor,
            &mut doc.selection,
            &doc.pieces,
        );
    } else if redo_shortcut {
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

    // --- Toolbar across the top --------------------------------------------

    // egui 0.36 draws panels into a root Ui instead of straight onto the context.
    // The toolbar is added first, so it spans the full width above the sidebar.
    let mut viewport_ui = egui::Ui::new(
        ctx.clone(),
        "viewport".into(),
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(ctx.viewport_rect()),
    );
    let toolbar = egui::Panel::top("toolbar")
        .frame(toolbar_frame())
        .show(&mut viewport_ui, |ui| {
            draw_toolbar(ui, &mut doc, &mut planners, &mut dialogs);
        });
    panels.toolbar_height.0 = toolbar.response.rect.height();

    // --- Sidebar on the left -----------------------------------------------

    let panel = egui::Panel::left("tools")
        .resizable(true)
        .default_size(300.0)
        .frame(theme::sidebar_frame())
        .show(&mut viewport_ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                view_section(
                    ui,
                    &mut doc.camera,
                    &mut doc.editor,
                    &doc.room,
                    &doc.selection,
                    &doc.pieces,
                );
                room_section(ui, &mut doc.commands, &mut doc.room, &mut doc.selection);
                furniture_section(ui, &mut doc.commands, &doc.room, &mut doc.selection);
                customs_section(
                    ui,
                    &mut doc.commands,
                    &doc.room,
                    &mut doc.selection,
                    &planners.library,
                );
                surfaces_section(ui, &mut doc.commands, &doc.room, &mut doc.selection);
                appliances_section(ui, &mut doc.commands, &doc.room, &mut doc.selection);
                in_room_section(ui, &mut doc);
                selected_section(ui, &doc.selection, &doc.pieces, &mut panels.properties);
            });
        });

    // --- Properties panel, docked to the right of the sidebar --------------

    // Properties docks beside the sidebar, so the 3D view treats both as one strip.
    let mut chrome_right = panel.response.rect.right();
    if panels.properties.open {
        let docked = egui::Panel::left("properties")
            .resizable(true)
            .default_size(680.0)
            .frame(theme::sidebar_frame())
            .show(&mut viewport_ui, |ui| {
                draw_properties_panel(
                    ui,
                    &mut panels.properties,
                    &mut doc.commands,
                    &mut doc.pieces,
                    &mut doc.selection,
                    &doc.room,
                );
            });
        chrome_right = docked.response.rect.right();
    }
    panels.sidebar_width.0 = chrome_right;
    draw_context_menu(ctx, &mut panels.properties);
    if let Some(confirmed) =
        draw_pending_action_dialog(ctx, &mut doc.editor, doc.history.is_dirty())
    {
        match confirmed {
            PendingRoomAction::Load => {
                begin_dialog(&mut dialogs, &mut doc.editor, DialogRequest::Open)
            }
            PendingRoomAction::Clear => {
                clear_room(&mut doc.commands, &doc.pieces, &mut doc.editor, &mut doc.selection)
            }
            PendingRoomAction::ExampleKitchen => {
                apply_example_kitchen(
                    &mut doc.commands,
                    &doc.pieces,
                    &doc.room,
                    &mut doc.editor,
                    &mut doc.selection,
                    &mut doc.camera,
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Sidebar sections, top to bottom
// ---------------------------------------------------------------------------

/// Camera presets ("Corner", "Front", "Top", framing) and the snap grid.
fn view_section(
    ui: &mut egui::Ui,
    camera: &mut Query<&mut OrbitCamera>,
    editor: &mut ResMut<Editor>,
    room: &Room,
    selection: &Selection,
    pieces: &Pieces,
) {
    dropdown(ui, "View", false, |ui| {
        ui.horizontal(|ui| {
            if ui.button("Corner").clicked() {
                if let Ok(mut orbit) = camera.single_mut() {
                    orbit.corner_view();
                }
            }
            if ui.button("Front").clicked() {
                if let Ok(mut orbit) = camera.single_mut() {
                    orbit.front_view();
                }
            }
            if ui.button("Top").clicked() {
                if let Ok(mut orbit) = camera.single_mut() {
                    orbit.top_view();
                }
            }
        });
        ui.horizontal(|ui| {
            if ui.button("Frame room").clicked() {
                if let Ok(mut orbit) = camera.single_mut() {
                    orbit.frame_room(room);
                }
            }
            if ui.button("Frame piece").clicked() {
                if let Some(entity) = selection.primary {
                    if let Ok((_, furniture, transform)) = pieces.get(entity) {
                        let base = transform.translation;
                        let size = furniture.size_meters();
                        if let Ok(mut orbit) = camera.single_mut() {
                            orbit.frame_piece(base, size);
                        }
                    }
                }
            }
        });
        ui.separator();
        let mut snap_enabled = editor.snap_enabled;
        if ui
            .checkbox(&mut snap_enabled, "Snap moves to a grid")
            .changed()
        {
            editor.snap_enabled = snap_enabled;
        }
        let mut snap_mm = editor.snap_mm;
        if mm_row(ui, "Step", &mut snap_mm, 1.0..=500.0) {
            editor.snap_mm = snap_mm;
        }
    });
}

/// Wall visibility, and (behind the "Enable room editing" lock) the room
/// size, doors and windows, and utility pipes.
fn room_section(
    ui: &mut egui::Ui,
    commands: &mut Commands,
    room: &mut ResMut<Room>,
    selection: &mut Selection,
) {
    dropdown(ui, "Room", true, |ui| {
        // Which walls are drawn. Always available.
        let mut show_walls = room.show_walls;
        if ui.checkbox(&mut show_walls, "Show walls").changed() {
            room.show_walls = show_walls;
            room.dirty = true;
        }
        let mut edit_enabled = room.edit_enabled;
        if ui
            .checkbox(&mut edit_enabled, "Enable room editing")
            .changed()
        {
            room.edit_enabled = edit_enabled;
        }
        let mut show_measurements = room.show_measurements;
        if ui
            .checkbox(&mut show_measurements, "Show room measurements")
            .changed()
        {
            room.show_measurements = show_measurements;
        }
        ui.add_enabled_ui(room.show_walls, |ui| {
            for side in WallSide::ALL {
                let mut visible = room.walls.visible(side);
                if ui.checkbox(&mut visible, side.label()).changed() {
                    room.walls.set(side, visible);
                    room.dirty = true;
                }
            }
        });
        ui.weak("Hide a wall to look through that side.");

        // Everything below changes the room itself, so it is locked by default.
        ui.add_enabled_ui(room.edit_enabled, |ui| {
            let mut width = room.width_mm;
            let mut depth = room.depth_mm;
            let mut height = room.wall_height_mm;
            if mm_row(ui, "Width", &mut width, 500.0..=30000.0)
                | mm_row(ui, "Depth", &mut depth, 500.0..=30000.0)
                | mm_row(ui, "Wall height", &mut height, 500.0..=6000.0)
            {
                room.width_mm = width;
                room.depth_mm = depth;
                room.wall_height_mm = height;
                room.dirty = true;
            }

            // Doors and windows: one framed group per opening.
            ui.separator();
            ui.strong("Doors & windows");
            let mut remove = None;
            let opening_count = room.openings.len();
            for index in 0..opening_count {
                let mut opening = room.openings[index].clone();
                let mut opening_changed = false;
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt(("opening_kind", index))
                            .selected_text(match opening.kind {
                                OpeningKind::Door => "Door",
                                OpeningKind::Window => "Window",
                            })
                            .show_ui(ui, |ui| {
                                opening_changed |= ui
                                    .selectable_value(&mut opening.kind, OpeningKind::Door, "Door")
                                    .changed();
                                opening_changed |= ui
                                    .selectable_value(
                                        &mut opening.kind,
                                        OpeningKind::Window,
                                        "Window",
                                    )
                                    .changed();
                            });
                        egui::ComboBox::from_id_salt(("opening_wall", index))
                            .selected_text(opening.wall.label())
                            .show_ui(ui, |ui| {
                                for wall in WallSide::ALL {
                                    opening_changed |= ui
                                        .selectable_value(&mut opening.wall, wall, wall.label())
                                        .changed();
                                }
                            });
                        if ui.button("Remove").clicked() {
                            remove = Some(index);
                        }
                    });
                    opening_changed |=
                        mm_row(ui, "Position", &mut opening.offset_mm, 0.0..=30000.0);
                    opening_changed |= mm_row(ui, "Width", &mut opening.width_mm, 100.0..=10000.0);
                    opening_changed |=
                        mm_row(ui, "Height", &mut opening.height_mm, 100.0..=6000.0);
                    if opening.kind == OpeningKind::Window {
                        opening_changed |=
                            mm_row(ui, "Sill height", &mut opening.sill_mm, 0.0..=5000.0);
                    } else if opening.sill_mm != 0.0 {
                        opening.sill_mm = 0.0;
                        opening_changed = true;
                    }
                });
                if opening_changed {
                    room.openings[index] = opening;
                    room.dirty = true;
                }
            }
            if let Some(index) = remove {
                room.openings.remove(index);
                room.dirty = true;
            }
            ui.horizontal(|ui| {
                if ui.button("Add door").clicked() {
                    room.openings.push(Opening::door());
                    room.dirty = true;
                }
                if ui.button("Add window").clicked() {
                    room.openings.push(Opening::window());
                    room.dirty = true;
                }
            });
            // Keep every opening inside its wall after any edit above.
            if room.dirty {
                let (width_mm, depth_mm, wall_height_mm) =
                    (room.width_mm, room.depth_mm, room.wall_height_mm);
                sanitize_openings(width_mm, depth_mm, wall_height_mm, &mut room.openings);
            }

            // Pipes are pieces like any other, but they belong to the room.
            ui.separator();
            ui.strong("Utility pipes");
            ui.weak("Drag pipes like cabinets while room editing is on.");
            ui.horizontal(|ui| {
                for (label, horizontal) in
                    [("Add vertical pipe", false), ("Add horizontal pipe", true)]
                {
                    if ui.button(label).clicked() {
                        let kind = Kind::Pipe {
                            horizontal,
                            count: 1,
                            color: PipeColor::Gray,
                        };
                        let entity = add_piece(commands, room, kind, Placement::Floor);
                        selection.set_only(entity);
                    }
                }
            });
        });
    });
}

/// Floor and wall-mounted cabinets. Each button adds one piece in the middle
/// of the room and selects it.
fn furniture_section(
    ui: &mut egui::Ui,
    commands: &mut Commands,
    room: &Room,
    selection: &mut Selection,
) {
    dropdown(ui, "Add Furniture", false, |ui| {
        ui.strong("Floor");
        for (label, kind) in [
            ("Drawer Base Cabinet", Kind::Drawers { count: 3 }),
            (
                "Jolly + Drawer Base Cabinet",
                Kind::JollyDrawers {
                    drawers: 2,
                    jolly_mm: JOLLY_DEFAULT_MM,
                },
            ),
            ("Door Base Cabinet", Kind::HingedDoors { doors: 2 }),
            ("Sliding-Door Cabinet", Kind::SlidingDoors),
            ("Open Shelf Cabinet", Kind::OpenShelves { shelves: 3 }),
            (
                "Corner Base, Shelves",
                Kind::Corner {
                    style: CornerStyle::ShelfDoors,
                },
            ),
            (
                "Corner Base, Double Door",
                Kind::Corner {
                    style: CornerStyle::DoubleDoor,
                },
            ),
            ("Work Table", Kind::Table),
        ] {
            if library_button(ui, label, kind).clicked() {
                let entity = add_piece(commands, room, kind, Placement::Floor);
                selection.set_only(entity);
            }
        }
        ui.add_space(6.0);
        ui.strong("Wall mounted");
        for (label, kind) in [
            ("Wall Door Cabinet", Kind::HingedDoors { doors: 2 }),
            ("Wall Lift-Up Cabinet", Kind::LiftDoor),
            ("Wall Drawer Cabinet", Kind::Drawers { count: 3 }),
            (
                "Corner Wall, Shelves",
                Kind::Corner {
                    style: CornerStyle::ShelfDoors,
                },
            ),
            (
                "Corner Wall, Double Door",
                Kind::Corner {
                    style: CornerStyle::DoubleDoor,
                },
            ),
        ] {
            if library_button(ui, label, kind).clicked() {
                let entity = add_piece(commands, room, kind, Placement::Wall);
                selection.set_only(entity);
            }
        }
    });
}

/// Blocks saved in the component planner.
fn customs_section(
    ui: &mut egui::Ui,
    commands: &mut Commands,
    room: &Room,
    selection: &mut Selection,
    library: &CustomLibrary,
) {
    dropdown(ui, "Customs", false, |ui| {
        if library.types.is_empty() {
            ui.label("Save a block in the Component planner and it will be listed here.");
        } else {
            for block in &library.types {
                if library_button(ui, block.name.as_str(), Kind::Custom).clicked() {
                    let entity = add_custom(commands, room, block);
                    selection.set_only(entity);
                }
            }
        }
    });
}

/// Loose worktops and tabletops.
fn surfaces_section(
    ui: &mut egui::Ui,
    commands: &mut Commands,
    room: &Room,
    selection: &mut Selection,
) {
    dropdown(ui, "Add Surfaces", false, |ui| {
        for (label, kind) in [
            ("Kitchen Worktop", Kind::Countertop),
            ("Tabletop", Kind::Tabletop),
        ] {
            if library_button(ui, label, kind).clicked() {
                let entity = add_piece(commands, room, kind, Placement::Floor);
                selection.set_only(entity);
            }
        }
    });
}

/// Appliances. Most stand on the floor; the boiler and air conditioner hang
/// on the wall.
fn appliances_section(
    ui: &mut egui::Ui,
    commands: &mut Commands,
    room: &Room,
    selection: &mut Selection,
) {
    dropdown(ui, "Add Appliances", false, |ui| {
        for (label, kind, placement) in [
            ("Refrigerator", Kind::Refrigerator, Placement::Floor),
            ("Dishwasher", Kind::Dishwasher, Placement::Floor),
            ("Electric Oven", Kind::ElectricOven, Placement::Floor),
            ("Coffee Machine", Kind::CoffeeMachine, Placement::Floor),
            ("Microwave", Kind::Microwave, Placement::Floor),
            ("Induction Hob", Kind::InductionHob, Placement::Floor),
            ("Square Kitchen Sink", Kind::SquareSink, Placement::Floor),
            ("Round Kitchen Sink", Kind::RoundSink, Placement::Floor),
            (
                "Double-Bowl Kitchen Sink",
                Kind::DoubleSink,
                Placement::Floor,
            ),
            (
                "Kitchen Faucet / Water Pipe",
                Kind::SinkFaucet,
                Placement::Floor,
            ),
            (
                "Central Heating Boiler",
                Kind::CentralHeatingBoiler,
                Placement::Wall,
            ),
            ("Air Conditioner", Kind::AirConditioner, Placement::Wall),
        ] {
            if library_button(ui, label, kind).clicked() {
                let entity = add_piece(commands, room, kind, placement);
                selection.set_only(entity);
            }
        }
    });
}

/// A clickable list of every piece in the room, plus "Example kitchen" and
/// "Clear". Pipes are listed but only selectable while room editing is on.
fn in_room_section(ui: &mut egui::Ui, doc: &mut RoomDocument) {
    dropdown(ui, "In the room", false, |ui| {
        // (entity, row label, is it a pipe)
        let rows: Vec<(Entity, String, bool)> = doc
            .pieces
            .iter()
            .map(|(entity, furniture, _)| {
                (
                    entity,
                    format!(
                        "{}   {:.0} × {:.0} × {:.0}",
                        furniture.label(),
                        furniture.width_mm,
                        furniture.height_mm,
                        furniture.depth_mm
                    ),
                    furniture.kind.is_pipe(),
                )
            })
            .collect();
        if rows.is_empty() {
            ui.label("Nothing yet.");
        }
        for (entity, label, is_pipe) in &rows {
            let selected = doc.selection.contains(*entity);
            let row = ui.add_enabled(
                doc.room.edit_enabled || !is_pipe,
                egui::Button::selectable(selected, label),
            );
            if row.clicked() {
                doc.selection.set_only(*entity);
            }
        }
        ui.horizontal(|ui| {
            if ui.button("Example kitchen").clicked()
                && doc
                    .editor
                    .request_action(PendingRoomAction::ExampleKitchen, doc.history.is_dirty())
            {
                apply_example_kitchen(
                    &mut doc.commands,
                    &doc.pieces,
                    &doc.room,
                    &mut doc.editor,
                    &mut doc.selection,
                    &mut doc.camera,
                );
            }
            if ui.button("Clear").clicked()
                && doc
                    .editor
                    .request_action(PendingRoomAction::Clear, doc.history.is_dirty())
            {
                clear_room(
                    &mut doc.commands,
                    &doc.pieces,
                    &mut doc.editor,
                    &mut doc.selection,
                );
            }
        });
    });
}

/// Remove all furniture (leaving utility pipes in place).
fn clear_room(
    commands: &mut Commands,
    pieces: &Pieces,
    editor: &mut Editor,
    selection: &mut Selection,
) {
    despawn_all(commands, pieces);
    selection.clear();
    editor.status = "Room cleared.".into();
}

/// Replace all furniture with the built-in example kitchen and frame the room.
fn apply_example_kitchen(
    commands: &mut Commands,
    pieces: &Pieces,
    room: &Room,
    editor: &mut Editor,
    selection: &mut Selection,
    camera: &mut Query<&mut OrbitCamera>,
) {
    despawn_all(commands, pieces);
    for (furniture, transform) in example_layout() {
        commands.spawn((furniture, transform));
    }
    selection.clear();
    if let Ok(mut orbit) = camera.single_mut() {
        orbit.frame_room(room);
    }
    editor.status = "Example kitchen placed.".into();
}

/// Confirmation prompt shown when a destructive room action would discard
/// unsaved changes. Returns the confirmed action when the user chooses to
/// discard unsaved edits.
fn draw_pending_action_dialog(
    ctx: &egui::Context,
    editor: &mut ResMut<Editor>,
    dirty: bool,
) -> Option<PendingRoomAction> {
    let action = editor.pending_action?;
    if !dirty {
        editor.cancel_pending_action();
        return None;
    }
    let (message, confirm_label) = match action {
        PendingRoomAction::Load => (
            "Discard unsaved changes and load another project?",
            "Discard & Load",
        ),
        PendingRoomAction::Clear => (
            "Discard unsaved changes and clear all furniture from the room?",
            "Discard & Clear",
        ),
        PendingRoomAction::ExampleKitchen => (
            "Discard unsaved changes and replace the room with the example kitchen?",
            "Discard & Replace",
        ),
    };
    let mut confirm = false;
    let mut cancel = ctx.input(|input| input.key_pressed(egui::Key::Escape));
    egui::Window::new("Unsaved changes")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            ui.label(message);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(confirm_label).clicked() {
                    confirm = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
    if confirm {
        editor.take_pending_action()
    } else {
        if cancel {
            editor.cancel_pending_action();
        }
        None
    }
}

/// The name of the primary selection and a button that opens Properties.
fn selected_section(
    ui: &mut egui::Ui,
    selection: &Selection,
    pieces: &Pieces,
    properties: &mut PropertiesUi,
) {
    dropdown(ui, "Selected", false, |ui| {
        let primary = selection.primary.and_then(|entity| pieces.get(entity).ok());
        if let Some((_, furniture, _)) = primary {
            ui.label(furniture.name.as_str());
            if selection.entities.len() > 1 {
                ui.weak(format!("{} pieces selected", selection.entities.len()));
            }
        } else {
            ui.label("Click a piece, or add one.");
        }
        if ui.button("Open Properties").clicked() {
            properties.open = true;
        }
    });
}
