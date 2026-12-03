//! Unit tests for the room model: geometry, file loading, and helpers.
//!
//! Run them with `cargo test`.

use bevy::prelude::*;

use super::*;

fn point_in_solid(part: &Solid, point: Vec3) -> bool {
    let local = part.rotation.inverse() * (point - part.translation);
    local.x.abs() <= part.size.x * 0.5
        && local.y.abs() <= part.size.y * 0.5
        && local.z.abs() <= part.size.z * 0.5
}

#[test]
fn drawers_split_the_front_into_equal_bands() {
    let furniture = Furniture::new(Kind::Drawers { count: 3 }, 600.0, 720.0, 560.0);
    let fronts: Vec<_> = solids(&furniture)
        .into_iter()
        .filter(|solid| matches!(solid.role, Surface::Front(_)))
        .collect();
    assert_eq!(fronts.len(), 3);
    let mut centers: Vec<_> = fronts.iter().map(|solid| solid.translation.y).collect();
    centers.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let first_gap = centers[1] - centers[0];
    let second_gap = centers[2] - centers[1];
    assert!((first_gap - second_gap).abs() < 1.0e-4);
    // The stack starts near the bottom and ends near the top, not bunched in the middle.
    let leg_height = furniture.leg_height_meters();
    assert!(centers[0] - leg_height < 200.0 / MM_PER_METER);
    assert!(centers[2] - leg_height > 500.0 / MM_PER_METER);
    let roles: Vec<_> = solids(&furniture)
        .into_iter()
        .filter_map(|solid| match solid.role {
            Surface::Front(index) => Some(index),
            _ => None,
        })
        .collect();
    assert_eq!(roles, vec![0, 1, 2]);
}

#[test]
fn jolly_cabinet_has_a_full_height_jolly_left_and_drawers_right() {
    let (furniture, y_mm) = Kind::JollyDrawers {
        drawers: 3,
        jolly_mm: JOLLY_DEFAULT_MM,
    }
    .preset(Placement::Floor);
    assert_eq!(
        (furniture.width_mm, furniture.height_mm, y_mm),
        (600.0, 780.0, 0.0)
    );
    assert_eq!(furniture.kind.front_count(), 4);
    assert_eq!(furniture.legs, LegStyle::Plastic100);

    let parts = solids(&furniture);
    let front = |index: u8| {
        parts
            .iter()
            .find(|solid| solid.role == Surface::Front(index))
            .copied()
            .unwrap()
    };
    let jolly = front(0);
    let height = furniture.height_mm / MM_PER_METER;
    assert!(jolly.size.y > height - 0.01, "jolly is not full height");
    assert!(jolly.translation.x < 0.0, "jolly is not on the left");
    assert!((jolly.size.x - 0.1955).abs() < 1.0e-4);

    let drawers: Vec<_> = (1..=3).map(front).collect();
    for drawer in &drawers {
        assert!(drawer.translation.x > 0.0, "drawer is not on the right");
        assert!(drawer.size.y < height / 3.0);
        // Drawers stop one gap short of the jolly: no overlap in X.
        let jolly_right = jolly.translation.x + jolly.size.x * 0.5;
        let drawer_left = drawer.translation.x - drawer.size.x * 0.5;
        assert!((drawer_left - jolly_right - GAP_METERS).abs() < 1.0e-4);
    }
    assert!(drawers[0].translation.y < drawers[1].translation.y);
    assert!(drawers[1].translation.y < drawers[2].translation.y);
}

#[test]
fn jolly_width_stays_inside_the_cabinet() {
    assert_eq!(jolly_width_mm(600.0, 200), 200.0);
    assert_eq!(jolly_width_mm(600.0, 20), JOLLY_MIN_MM);
    assert_eq!(jolly_width_mm(600.0, 900), 500.0);
    assert_eq!(jolly_width_mm(150.0, 200), 75.0);
}

#[test]
fn jolly_pull_is_a_long_vertical_bar() {
    let furniture = Kind::JollyDrawers {
        drawers: 2,
        jolly_mm: JOLLY_DEFAULT_MM,
    }
    .preset(Placement::Floor)
    .0;
    let parts = solids(&furniture);
    let handles: Vec<_> = parts
        .iter()
        .filter(|solid| solid.role == Surface::Handle)
        .collect();
    assert_eq!(handles.len(), 3);
    let jolly = handles
        .iter()
        .find(|solid| solid.translation.x < 0.0)
        .unwrap();
    assert!(
        jolly.size.y > jolly.size.x * 10.0,
        "jolly pull is not upright"
    );
    assert!(jolly.size.y >= 0.3);
    for drawer in handles.iter().filter(|solid| solid.translation.x > 0.0) {
        assert!(
            drawer.size.x > drawer.size.y,
            "drawer pull is not horizontal"
        );
    }
}

#[test]
fn every_front_gets_a_black_edge_band_behind_it() {
    for kind in [
        Kind::Drawers { count: 3 },
        Kind::JollyDrawers {
            drawers: 2,
            jolly_mm: 200,
        },
        Kind::HingedDoors { doors: 2 },
        Kind::LiftDoor,
        Kind::SlidingDoors,
        Kind::Corner {
            style: CornerStyle::DoubleDoor,
        },
    ] {
        let furniture = Furniture::new(kind, 600.0, 720.0, 600.0);
        let parts = solids(&furniture);
        let fronts: Vec<_> = parts
            .iter()
            .filter(|solid| matches!(solid.role, Surface::Front(_)))
            .collect();
        let edges: Vec<_> = parts
            .iter()
            .filter(|solid| solid.role == Surface::Edge)
            .collect();
        assert_eq!(fronts.len(), edges.len(), "{kind:?}");
        for (front, edge) in fronts.iter().zip(&edges) {
            assert_eq!(front.translation, edge.translation, "{kind:?}");
            assert_eq!(front.rotation, edge.rotation, "{kind:?}");
        }
    }
    let band = edge_band_size(Vec3::new(0.4, 0.2, 0.018));
    assert!((band.x - (0.4 + FRONT_EDGE_METERS * 2.0)).abs() < 1.0e-6);
    assert!((band.y - (0.2 + FRONT_EDGE_METERS * 2.0)).abs() < 1.0e-6);
    assert!((band.z - 0.017).abs() < 1.0e-6);
}

#[test]
fn induction_hob_is_a_thin_plate_on_the_worktop() {
    let (hob, y_mm) = Kind::InductionHob.preset(Placement::Floor);
    let worktop = Kind::Countertop.preset(Placement::Floor);
    assert_eq!(y_mm, worktop.1 + worktop.0.height_mm);
    assert!(hob.kind.is_appliance());
    assert_eq!(hob.legs, LegStyle::None);
    let size = hob.size_meters();
    assert!((size.y - 0.006).abs() < 1.0e-6, "hob height was clamped");
    let parts = solids(&hob);
    let zones = parts
        .iter()
        .filter(|solid| solid.role == Surface::ApplianceRound(1))
        .count();
    assert_eq!(zones, 4);
    let top = parts
        .iter()
        .map(|solid| solid.translation.y + solid.size.y * 0.5)
        .fold(0.0, f32::max);
    assert!(top < 0.01, "hob sticks up {top} m");
}

#[test]
fn thin_slabs_keep_their_thickness_when_loaded() {
    let piece = |kind: &str, height: f32| {
        format!(
            r#"{{"kind": {{"type": "{kind}"}}, "width_mm": 600.0, "height_mm": {height},
                "depth_mm": 520.0, "x_mm": 0.0, "y_mm": 720.0, "z_mm": 0.0, "turns": 0}}"#
        )
    };
    let json = format!(
        r#"{{"version": 3, "snap_enabled": true, "snap_mm": 50.0,
            "room": {{"width_mm": 4200.0, "depth_mm": 3000.0, "wall_height_mm": 2400.0, "show_walls": true}},
            "pieces": [{}, {}]}}"#,
        piece("countertop", 38.0),
        piece("induction_hob", 6.0),
    );
    let file: ProjectFile = serde_json::from_str(&json).unwrap();
    let file = file.sanitized();
    assert_eq!(file.pieces[0].height_mm, 38.0);
    assert_eq!(file.pieces[1].height_mm, 6.0);
}

#[test]
fn each_kind_has_the_expected_number_of_boxes() {
    // Every front also gets one black edge band.
    let cases = [
        (Kind::Drawers { count: 3 }, 18),
        (
            Kind::JollyDrawers {
                drawers: 2,
                jolly_mm: 200,
            },
            19,
        ),
        (Kind::HingedDoors { doors: 1 }, 12),
        (Kind::HingedDoors { doors: 2 }, 15),
        (Kind::LiftDoor, 8),
        (Kind::SlidingDoors, 15),
        (Kind::Table, 5),
        (Kind::Countertop, 1),
        (Kind::Tabletop, 1),
        (Kind::OpenShelves { shelves: 3 }, 12),
        (Kind::Refrigerator, 4),
        (Kind::Dishwasher, 3),
        (Kind::ElectricOven, 4),
        (Kind::CoffeeMachine, 6),
        (Kind::Microwave, 4),
        (Kind::InductionHob, 10),
        (Kind::SquareSink, 11),
        (Kind::RoundSink, 27),
        (Kind::DoubleSink, 14),
        (Kind::SinkFaucet, 4),
        (Kind::CentralHeatingBoiler, 5),
        (Kind::AirConditioner, 7),
    ];
    for (kind, expected) in cases {
        let furniture = Furniture::new(kind, 600.0, 720.0, 560.0);
        assert_eq!(solids(&furniture).len(), expected, "{kind:?}");
    }
}

#[test]
fn kitchen_sinks_are_open_wash_basins() {
    for kind in [Kind::SquareSink, Kind::RoundSink, Kind::DoubleSink] {
        let furniture = Furniture::new(kind, 600.0, 180.0, 500.0);
        let parts = solids(&furniture);
        let top = parts
            .iter()
            .map(|part| part.translation.y + part.size.y * 0.5)
            .fold(0.0, f32::max);
        let sample = Vec3::new(0.12, top - 0.03, 0.0);
        assert!(
            parts.iter().all(|part| !point_in_solid(part, sample)),
            "{kind:?} covers the top of its basin"
        );
        assert!(
            parts.iter().any(|part| part.translation.y < 0.02),
            "{kind:?} has no basin floor"
        );
    }
}

#[test]
fn ray_hits_a_box_in_front_and_misses_one_beside_it() {
    let min = Vec3::new(-0.3, 0.0, -0.3);
    let max = Vec3::new(0.3, 0.7, 0.3);
    let hit = ray_aabb(
        Vec3::new(0.0, 0.3, 2.0),
        Vec3::new(0.0, 0.0, -1.0),
        min,
        max,
    );
    assert!(hit.is_some());
    let miss = ray_aabb(
        Vec3::new(2.0, 0.3, 2.0),
        Vec3::new(0.0, 0.0, -1.0),
        min,
        max,
    );
    assert!(miss.is_none());
}

#[test]
fn layout_file_is_in_the_project_folder() {
    let path = resolve_layout_path("layout.json");
    assert!(path.is_absolute());
    assert_eq!(path.parent(), Some(project_dir()));
    assert_eq!(
        path.file_name().and_then(|name| name.to_str()),
        Some("layout.json")
    );
    let nested = resolve_layout_path("jobs/client.json");
    assert_eq!(
        nested.parent().and_then(|dir| dir.file_name()),
        Some(std::ffi::OsStr::new("jobs"))
    );
    assert!(nested.starts_with(project_dir()));
}

#[test]
fn snap_and_quarter_turns_stay_on_the_grid() {
    assert!((snap_to_step(0.126, 0.05) - 0.15).abs() < 1.0e-5);
    assert!((snap_to_step(0.126, 0.0) - 0.126).abs() < 1.0e-5);
    let rotation = rotation_from_turns(3);
    assert_eq!(quarter_turns(rotation), 3);
    assert_eq!(quarter_turns(rotation_from_turns(4)), 0);
}

#[test]
fn stage_one_json_loads_with_stage_two_defaults() {
    let json = r#"{
        "version": 1,
        "snap_enabled": true,
        "snap_mm": 50.0,
        "room": {
            "width_mm": 4200.0,
            "depth_mm": 3000.0,
            "wall_height_mm": 2400.0,
            "show_walls": true
        },
        "pieces": [{
            "kind": {"type": "drawers", "count": 3},
            "width_mm": 600.0,
            "height_mm": 720.0,
            "depth_mm": 560.0,
            "x_mm": 300.0,
            "y_mm": 0.0,
            "z_mm": 280.0,
            "turns": 0
        }]
    }"#;
    let file: ProjectFile = serde_json::from_str(json).unwrap();
    let file = file.sanitized();
    assert_eq!(file.version, 1);
    assert_eq!(file.pieces[0].name, "Drawer Base Cabinet");
    assert_eq!(file.pieces[0].finishes.fronts.len(), 3);
    assert_eq!(file.pieces[0].placement, Placement::Floor);
    assert_eq!(file.pieces[0].legs, LegStyle::Plastic100);
    assert_eq!(file.cut_list.board_width_mm, 2440.0);
    assert!(file.cut_list.parts.is_empty());
}

#[test]
fn finish_and_selection_helpers_round_trip() {
    let mut finish = Finish::default();
    finish.preset = FinishPreset::Custom;
    finish.color = [12, 34, 56];
    let encoded = serde_json::to_string(&finish).unwrap();
    let decoded: Finish = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded.rgb(), [12, 34, 56]);

    let mut world = World::new();
    let first = world.spawn_empty().id();
    let second = world.spawn_empty().id();
    let mut selection = Selection::default();
    selection.set_only(first);
    selection.toggle(second);
    assert!(selection.contains(first) && selection.contains(second));
    assert_eq!(selection.primary, Some(second));
    selection.toggle(second);
    assert_eq!(selection.primary, Some(first));
}

#[test]
fn stage_four_presets_and_legacy_box_migrate() {
    let legacy: Kind = serde_json::from_str(r#"{"type":"box"}"#).unwrap();
    assert_eq!(legacy, Kind::OpenShelves { shelves: 3 });

    let (floor, floor_y) = Kind::Drawers { count: 3 }.preset(Placement::Floor);
    assert_eq!(floor_y, 0.0);
    assert_eq!(floor.legs, LegStyle::Plastic100);
    assert_eq!(floor.depth_mm, 560.0);

    let (wall, wall_y) = Kind::Drawers { count: 3 }.preset(Placement::Wall);
    assert_eq!(wall_y, 1400.0);
    assert_eq!(wall.legs, LegStyle::None);
    assert_eq!(wall.depth_mm, 350.0);
}

#[test]
fn room_openings_are_clamped_to_their_wall() {
    let mut openings = vec![Opening {
        kind: OpeningKind::Window,
        wall: WallSide::Left,
        offset_mm: 9000.0,
        width_mm: 4000.0,
        height_mm: 2000.0,
        sill_mm: 1800.0,
    }];
    sanitize_openings(4200.0, 3000.0, 2400.0, &mut openings);
    assert_eq!(openings[0].width_mm, 3000.0);
    assert_eq!(openings[0].offset_mm, 0.0);
    assert_eq!(openings[0].sill_mm, 400.0);
}

#[test]
fn pipes_are_round_pieces_with_one_or_two_members() {
    let vertical = Kind::Pipe {
        horizontal: false,
        count: 2,
        color: PipeColor::Gray,
    };
    let (furniture, y) = vertical.preset(Placement::Floor);
    assert_eq!(y, 0.0);
    assert_eq!(furniture.legs, LegStyle::None);
    let parts = solids(&furniture);
    assert_eq!(parts.len(), 2);
    assert!(parts.iter().all(|part| part.role == Surface::Pipe));
    assert!(parts.iter().all(|part| part.size.y > part.size.x));

    let horizontal = Kind::Pipe {
        horizontal: true,
        count: 1,
        color: PipeColor::Blue,
    };
    let (furniture, y) = horizontal.preset(Placement::Floor);
    assert_eq!(y, 500.0);
    let parts = solids(&furniture);
    assert_eq!(parts.len(), 1);
    assert!(parts[0].size.x > parts[0].size.y);
    assert!((parts[0].size.y - 0.02).abs() < 0.001);

    let saved: RoomFile = serde_json::from_str(
        r#"{
            "width_mm": 4200.0,
            "depth_mm": 3000.0,
            "wall_height_mm": 2400.0,
            "show_walls": true
        }"#,
    )
    .unwrap();
    let walls = saved.resolved_walls();
    assert!(walls.back && walls.left && walls.right);
    assert!(!walls.front);

    let minimal: Kind = serde_json::from_str(r#"{"type":"pipe"}"#).unwrap();
    assert_eq!(
        minimal,
        Kind::Pipe {
            horizontal: false,
            count: 1,
            color: PipeColor::Gray
        }
    );
}

#[test]
fn saved_pipes_preserve_thin_and_long_dimensions_on_load() {
    let pipe_json = |horizontal: bool, count: u8, w: f32, h: f32, d: f32| {
        format!(
            r#"{{"kind": {{"type": "pipe", "horizontal": {horizontal}, "count": {count}, "color": "gray"}},
                "width_mm": {w}, "height_mm": {h}, "depth_mm": {d},
                "x_mm": 0.0, "y_mm": 0.0, "z_mm": 0.0, "turns": 0}}"#
        )
    };
    let cases = [
        // Single vertical pipes: min diameter, standard diameter + long run
        (false, 1, 8.0, 800.0, 8.0),
        (false, 1, 20.0, 8500.0, 20.0),
        // Double vertical pipes: standard pair and max editor diameter (200 + 80 = 280 mm span)
        (false, 2, 100.0, 10000.0, 20.0),
        (false, 2, 280.0, 10000.0, 200.0),
        // Single horizontal pipes: thin 8 mm, 40 mm + max 10000 mm length
        (true, 1, 1000.0, 8.0, 8.0),
        (true, 1, 10000.0, 40.0, 40.0),
        // Double horizontal pipes: 20 mm pair and max editor diameter pair (280 mm span)
        (true, 2, 8500.0, 100.0, 20.0),
        (true, 2, 10000.0, 280.0, 200.0),
    ];
    let pieces = cases
        .iter()
        .map(|&(horizontal, count, w, h, d)| pipe_json(horizontal, count, w, h, d))
        .collect::<Vec<_>>()
        .join(",");
    let json = format!(
        r#"{{"version": 3, "snap_enabled": true, "snap_mm": 50.0,
            "room": {{"width_mm": 4200.0, "depth_mm": 3000.0, "wall_height_mm": 2400.0, "show_walls": true}},
            "pieces": [{pieces}]}}"#
    );

    let file: ProjectFile = serde_json::from_str(&json).unwrap();
    let sanitized = file.sanitized();
    // Serialize and reload again to confirm a full JSON round-trip preserves exact sizes.
    let reencoded = serde_json::to_string(&sanitized).unwrap();
    let reloaded: ProjectFile = serde_json::from_str::<ProjectFile>(&reencoded)
        .unwrap()
        .sanitized();

    for (index, &(horizontal, count, w, h, d)) in cases.iter().enumerate() {
        let piece = &reloaded.pieces[index];
        assert_eq!(
            (piece.width_mm, piece.height_mm, piece.depth_mm),
            (w, h, d),
            "pipe case {index} (horizontal={horizontal}, count={count})"
        );

        let furniture = Furniture::new(piece.kind, piece.width_mm, piece.height_mm, piece.depth_mm);
        let parts = solids(&furniture);
        assert_eq!(parts.len(), usize::from(count));
        let expected_diameter = mm_to_m(d);
        assert!(
            (parts[0].size.z - expected_diameter).abs() < 1.0e-5,
            "pipe case {index} diameter was altered: {:?}",
            parts[0].size
        );
    }
}

#[test]
fn saved_pipes_and_cabinets_clamp_out_of_range_dimensions() {
    let json = r#"{
        "version": 3,
        "snap_enabled": true,
        "snap_mm": 50.0,
        "room": {"width_mm": 4200.0, "depth_mm": 3000.0, "wall_height_mm": 2400.0, "show_walls": true},
        "pieces": [
            {
                "kind": {"type": "pipe", "horizontal": false, "count": 1, "color": "gray"},
                "width_mm": 2.0, "height_mm": 15000.0, "depth_mm": 2.0,
                "x_mm": 0.0, "y_mm": 0.0, "z_mm": 0.0, "turns": 0
            },
            {
                "kind": {"type": "pipe", "horizontal": true, "count": 2, "color": "blue"},
                "width_mm": 12000.0, "height_mm": 100.0, "depth_mm": 3.0,
                "x_mm": 0.0, "y_mm": 500.0, "z_mm": 0.0, "turns": 0
            },
            {
                "kind": {"type": "pipe", "horizontal": false, "count": 2, "color": "black"},
                "width_mm": 7000.0, "height_mm": 4.0, "depth_mm": 4000.0,
                "x_mm": 0.0, "y_mm": 0.0, "z_mm": 0.0, "turns": 0
            },
            {
                "kind": {"type": "pipe", "horizontal": true, "count": 2, "color": "gray"},
                "width_mm": 5.0, "height_mm": 5000.0, "depth_mm": 20.0,
                "x_mm": 0.0, "y_mm": 500.0, "z_mm": 0.0, "turns": 0
            },
            {
                "kind": {"type": "drawers", "count": 3},
                "width_mm": 20.0, "height_mm": 20.0, "depth_mm": 20.0,
                "x_mm": 0.0, "y_mm": 0.0, "z_mm": 0.0, "turns": 0
            },
            {
                "kind": {"type": "drawers", "count": 3},
                "width_mm": 9000.0, "height_mm": 5000.0, "depth_mm": 4000.0,
                "x_mm": 0.0, "y_mm": 0.0, "z_mm": 0.0, "turns": 0
            },
            {
                "kind": {"type": "countertop"},
                "width_mm": 20.0, "height_mm": 2.0, "depth_mm": 20.0,
                "x_mm": 0.0, "y_mm": 720.0, "z_mm": 0.0, "turns": 0
            },
            {
                "kind": {"type": "induction_hob"},
                "width_mm": 590.0, "height_mm": 1.0, "depth_mm": 520.0,
                "x_mm": 0.0, "y_mm": 758.0, "z_mm": 0.0, "turns": 0
            }
        ]
    }"#;

    let file: ProjectFile = serde_json::from_str::<ProjectFile>(json)
        .unwrap()
        .sanitized();

    // Vertical single pipe: diameter < 8 -> 8, length > 10000 -> 10000.
    assert_eq!(
        (
            file.pieces[0].width_mm,
            file.pieces[0].height_mm,
            file.pieces[0].depth_mm
        ),
        (PIPE_MIN_DIAMETER_MM, PIPE_MAX_LENGTH_MM, PIPE_MIN_DIAMETER_MM)
    );
    // Horizontal double pipe: length clamped to 10000, cross-section span preserved, depth -> 8.
    assert_eq!(
        (
            file.pieces[1].width_mm,
            file.pieces[1].height_mm,
            file.pieces[1].depth_mm
        ),
        (PIPE_MAX_LENGTH_MM, 100.0, PIPE_MIN_DIAMETER_MM)
    );
    // Vertical double pipe: non-length axes clamp to 6000 / 3000, below-min length clamps to 8.
    assert_eq!(
        (
            file.pieces[2].width_mm,
            file.pieces[2].height_mm,
            file.pieces[2].depth_mm
        ),
        (6000.0, PIPE_MIN_DIAMETER_MM, 3000.0)
    );
    // Horizontal double pipe: below-min length clamps to 8, cross-section max clamps to 4000.
    assert_eq!(
        (
            file.pieces[3].width_mm,
            file.pieces[3].height_mm,
            file.pieces[3].depth_mm
        ),
        (PIPE_MIN_DIAMETER_MM, 4000.0, 20.0)
    );
    // Cabinet below-min clamps to 50 mm on all axes.
    assert_eq!(
        (
            file.pieces[4].width_mm,
            file.pieces[4].height_mm,
            file.pieces[4].depth_mm
        ),
        (50.0, 50.0, 50.0)
    );
    // Cabinet above-max clamps to 6000 / 4000 / 3000 mm.
    assert_eq!(
        (
            file.pieces[5].width_mm,
            file.pieces[5].height_mm,
            file.pieces[5].depth_mm
        ),
        (6000.0, 4000.0, 3000.0)
    );
    // Thin slabs keep 4 mm min height while width/depth still clamp at 50 mm.
    assert_eq!(
        (
            file.pieces[6].width_mm,
            file.pieces[6].height_mm,
            file.pieces[6].depth_mm
        ),
        (50.0, 4.0, 50.0)
    );
    assert_eq!(file.pieces[7].height_mm, 4.0);
}

#[test]
fn pipe_size_meters_respects_kind_minimums() {
    let thin_pipe = Furniture::new(
        Kind::Pipe {
            horizontal: false,
            count: 1,
            color: PipeColor::Gray,
        },
        8.0,
        800.0,
        8.0,
    );
    assert_eq!(thin_pipe.size_meters(), Vec3::new(0.008, 0.8, 0.008));

    let tiny_pipe = Furniture::new(
        Kind::Pipe {
            horizontal: true,
            count: 1,
            color: PipeColor::Blue,
        },
        2.0,
        2.0,
        2.0,
    );
    assert_eq!(tiny_pipe.size_meters(), Vec3::new(0.008, 0.008, 0.008));

    let tiny_cabinet = Furniture::new(Kind::Drawers { count: 2 }, 20.0, 20.0, 20.0);
    assert_eq!(tiny_cabinet.size_meters(), Vec3::new(0.05, 0.05, 0.05));

    let thin_hob = Furniture::new(Kind::InductionHob, 20.0, 2.0, 20.0);
    assert_eq!(thin_hob.size_meters(), Vec3::new(0.05, 0.004, 0.05));
}

#[test]
fn corner_shelf_cabinet_has_two_doors_and_shelves() {
    let furniture = Furniture::new(
        Kind::Corner {
            style: CornerStyle::ShelfDoors,
        },
        600.0,
        720.0,
        600.0,
    );
    let parts = solids(&furniture);
    let fronts = parts
        .iter()
        .filter(|solid| matches!(solid.role, Surface::Front(_)))
        .count();
    assert_eq!(fronts, 2);
    let shelves = parts
        .iter()
        .filter(|solid| {
            solid.role == Surface::Carcass(2) && solid.size.x < 0.4 && solid.size.z < 0.4
        })
        .count();
    assert!(shelves >= 2, "{shelves}");
}

#[test]
fn corner_double_door_spans_the_opening() {
    let furniture = Furniture::new(
        Kind::Corner {
            style: CornerStyle::DoubleDoor,
        },
        600.0,
        720.0,
        600.0,
    );
    let parts = solids(&furniture);
    let fronts: Vec<_> = parts
        .into_iter()
        .filter(|solid| matches!(solid.role, Surface::Front(_)))
        .collect();
    assert_eq!(fronts.len(), 2);
    let delta = fronts[1].translation - fronts[0].translation;
    assert!(delta.x.abs() > 0.05);
    assert!(delta.z.abs() > 0.05);
    assert_ne!(fronts[0].rotation, Quat::IDENTITY);
}

#[test]
fn glass_door_adds_a_pane_inside_a_frame() {
    let mut furniture = Furniture::new(Kind::HingedDoors { doors: 1 }, 600.0, 720.0, 560.0);
    furniture.doors = DoorStyle::Glass;
    let parts = solids(&furniture);
    assert!(parts.iter().any(|solid| solid.role == Surface::Glass));
    assert!(
        parts
            .iter()
            .filter(|solid| matches!(solid.role, Surface::Front(_)))
            .count()
            >= 4
    );
}

#[test]
fn older_pieces_load_with_solid_doors() {
    let piece: PieceFile = serde_json::from_str(
        r#"{
            "kind": {"type": "hinged_doors", "doors": 2},
            "width_mm": 600.0,
            "height_mm": 720.0,
            "depth_mm": 560.0,
            "x_mm": 0.0,
            "y_mm": 0.0,
            "z_mm": 0.0,
            "turns": 0
        }"#,
    )
    .unwrap();
    assert_eq!(piece.doors, DoorStyle::Solid);
}

#[test]
fn custom_block_scales_from_the_designed_size() {
    let mut block = CustomType::empty("Wide");
    block.boards.push(CustomBoard {
        role: CustomRole::Wall,
        width_mm: 18.0,
        height_mm: 100.0,
        depth_mm: 40.0,
        x_mm: -50.0,
        y_mm: 50.0,
        z_mm: 0.0,
        yaw_deg: 0.0,
        pitch_deg: 0.0,
        roll_deg: 0.0,
        turns: 0,
        ..CustomRole::Wall.default_board()
    });
    block.boards.push(CustomBoard {
        role: CustomRole::Wall,
        width_mm: 18.0,
        height_mm: 100.0,
        depth_mm: 40.0,
        x_mm: 50.0,
        y_mm: 50.0,
        z_mm: 0.0,
        yaw_deg: 0.0,
        pitch_deg: 0.0,
        roll_deg: 0.0,
        turns: 0,
        ..CustomRole::Wall.default_board()
    });
    block.recompute_nominal();
    let designed = block.scaled_solids(block.width_mm, block.height_mm, block.depth_mm);
    let wider = block.scaled_solids(block.width_mm * 2.0, block.height_mm, block.depth_mm);
    let designed_gap = (designed[1].translation.x - designed[0].translation.x).abs();
    let wider_gap = (wider[1].translation.x - wider[0].translation.x).abs();
    assert!((wider_gap - designed_gap * 2.0).abs() < 0.001);
    assert!((wider[0].size.y - designed[0].size.y).abs() < 0.001);
    // The bottoms of both walls stay on the floor when only the width changes.
    let designed_bottom = designed[0].translation.y - designed[0].size.y * 0.5;
    let wider_bottom = wider[0].translation.y - wider[0].size.y * 0.5;
    assert!(designed_bottom.abs() < 0.001);
    assert!(wider_bottom.abs() < 0.001);
}

#[test]
fn a_quarter_turn_swaps_a_boards_width_and_depth() {
    let mut block = CustomType::empty("Turned");
    block.boards.push(CustomBoard {
        role: CustomRole::Plank,
        width_mm: 200.0,
        height_mm: 18.0,
        depth_mm: 40.0,
        x_mm: 0.0,
        y_mm: 9.0,
        z_mm: 0.0,
        yaw_deg: 0.0,
        pitch_deg: 0.0,
        roll_deg: 0.0,
        turns: 1,
        ..CustomRole::Plank.default_board()
    });
    block.recompute_nominal();
    assert!((block.width_mm - 40.0).abs() < 0.1);
    assert!((block.depth_mm - 200.0).abs() < 0.1);
    block.sanitize();
    assert_eq!(block.boards[0].turns, 0);
    assert!((block.boards[0].yaw_deg - 90.0).abs() < 0.01);
    let solid = &block.scaled_solids(block.width_mm, block.height_mm, block.depth_mm)[0];
    assert_ne!(solid.rotation, Quat::IDENTITY);
}

#[test]
fn a_pitched_board_stands_up_like_a_roof() {
    let board = CustomBoard {
        role: CustomRole::Plank,
        width_mm: 80.0,
        height_mm: 18.0,
        depth_mm: 200.0,
        x_mm: 0.0,
        y_mm: 0.0,
        z_mm: 0.0,
        yaw_deg: 0.0,
        pitch_deg: 90.0,
        roll_deg: 0.0,
        turns: 0,
        ..CustomRole::Plank.default_board()
    };
    let half = board.world_half_mm();
    assert!((half.x - 40.0).abs() < 0.2);
    assert!((half.y - 100.0).abs() < 0.2);
    assert!((half.z - 9.0).abs() < 0.2);
}

#[test]
fn a_hole_splits_a_board_into_a_frame() {
    let mut board = CustomRole::Door.default_board();
    board.hole_width_mm = 200.0;
    board.hole_height_mm = 300.0;
    assert!(board.pieces_mm().len() >= 4);
    let mut block = CustomType::empty("Open");
    block.boards.push(board);
    block.recompute_nominal();
    let solids = block.scaled_solids(block.width_mm, block.height_mm, block.depth_mm);
    assert!(solids.len() >= 4);
    assert!(solids.iter().all(|solid| solid.shape == BoardShape::Box));
}

#[test]
fn a_triangle_wall_keeps_its_shape() {
    let mut board = CustomRole::Wall.default_board();
    board.shape = BoardShape::Triangle;
    let mut block = CustomType::empty("Gable");
    block.boards.push(board);
    block.recompute_nominal();
    let solids = block.scaled_solids(block.width_mm, block.height_mm, block.depth_mm);
    assert_eq!(solids.len(), 1);
    assert_eq!(solids[0].shape, BoardShape::Triangle);
}

#[test]
fn custom_board_sanitize_and_rest_clamps_sizes_holes_and_positions() {
    let mut low = CustomBoard {
        width_mm: -250.0,
        height_mm: 0.0,
        depth_mm: -0.5,
        x_mm: -25000.0,
        y_mm: -500.0,
        z_mm: -12000.0,
        hole_width_mm: -120.0,
        hole_height_mm: -0.1,
        hole_x_mm: -9000.0,
        hole_y_mm: -4001.0,
        ..CustomRole::Door.default_board()
    };
    low.sanitize_and_rest();
    assert_eq!((low.width_mm, low.height_mm, low.depth_mm), (1.0, 1.0, 1.0));
    assert_eq!((low.x_mm, low.y_mm, low.z_mm), (-10000.0, 0.5, -10000.0));
    assert_eq!((low.hole_width_mm, low.hole_height_mm), (0.0, 0.0));
    assert_eq!((low.hole_x_mm, low.hole_y_mm), (-4000.0, -4000.0));

    let mut high = CustomBoard {
        width_mm: 9999.0,
        height_mm: 5000.0,
        depth_mm: 4001.0,
        x_mm: 15000.0,
        y_mm: 20000.0,
        z_mm: 10001.0,
        hole_width_mm: 8000.0,
        hole_height_mm: 4500.0,
        hole_x_mm: 7500.0,
        hole_y_mm: 4001.0,
        ..CustomRole::Door.default_board()
    };
    high.sanitize_and_rest();
    assert_eq!(
        (high.width_mm, high.height_mm, high.depth_mm),
        (4000.0, 4000.0, 4000.0)
    );
    assert_eq!((high.x_mm, high.y_mm, high.z_mm), (10000.0, 10000.0, 10000.0));
    assert_eq!((high.hole_width_mm, high.hole_height_mm), (4000.0, 4000.0));
    assert_eq!((high.hole_x_mm, high.hole_y_mm), (4000.0, 4000.0));
}

#[test]
fn custom_board_sanitize_and_rest_replaces_non_finite_values() {
    let mut board = CustomBoard {
        width_mm: f32::NAN,
        height_mm: f32::INFINITY,
        depth_mm: f32::NEG_INFINITY,
        x_mm: f32::NAN,
        y_mm: f32::NEG_INFINITY,
        z_mm: f32::INFINITY,
        yaw_deg: f32::NAN,
        pitch_deg: f32::INFINITY,
        roll_deg: f32::NEG_INFINITY,
        hole_width_mm: f32::NAN,
        hole_height_mm: f32::INFINITY,
        hole_x_mm: f32::NEG_INFINITY,
        hole_y_mm: f32::NAN,
        ..CustomRole::Plank.default_board()
    };
    board.sanitize_and_rest();
    assert_eq!(
        (board.width_mm, board.height_mm, board.depth_mm),
        (18.0, 18.0, 18.0)
    );
    assert_eq!((board.x_mm, board.y_mm, board.z_mm), (0.0, 9.0, 0.0));
    assert_eq!((board.yaw_deg, board.pitch_deg, board.roll_deg), (0.0, 0.0, 0.0));
    assert_eq!((board.hole_width_mm, board.hole_height_mm), (0.0, 0.0));
    assert_eq!((board.hole_x_mm, board.hole_y_mm), (0.0, 0.0));
}

#[test]
fn custom_board_sanitize_and_rest_keeps_tilted_board_above_floor() {
    let mut pitched = CustomBoard {
        width_mm: 80.0,
        height_mm: 18.0,
        depth_mm: 200.0,
        x_mm: 120.0,
        y_mm: 0.0,
        z_mm: -40.0,
        yaw_deg: 25.0,
        pitch_deg: 90.0,
        roll_deg: 0.0,
        ..CustomRole::Plank.default_board()
    };
    pitched.sanitize_and_rest();
    assert!((pitched.y_mm - 100.0).abs() < 0.2, "pitched y={}", pitched.y_mm);
    assert_eq!((pitched.x_mm, pitched.z_mm), (120.0, -40.0));
    assert!((pitched.yaw_deg - 25.0).abs() < 1.0e-4);
    assert!((pitched.pitch_deg - 90.0).abs() < 1.0e-4);

    let mut rolled = CustomBoard {
        width_mm: 400.0,
        height_mm: 20.0,
        depth_mm: 100.0,
        y_mm: -100.0,
        pitch_deg: 30.0,
        roll_deg: 45.0,
        ..CustomRole::Plank.default_board()
    };
    rolled.sanitize_and_rest();
    let clearance = rolled.world_half_mm().y;
    assert!(clearance > 100.0, "tilted clearance should exceed flat half-height");
    assert!((rolled.y_mm - clearance).abs() < 1.0e-4);

    // A board already floating above its floor clearance keeps its elevation.
    let mut elevated = rolled.clone();
    elevated.y_mm = 850.0;
    elevated.sanitize_and_rest();
    assert_eq!(elevated.y_mm, 850.0);
}

struct TestTempDir {
    path: std::path::PathBuf,
}

impl TestTempDir {
    fn new(label: &str) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);

        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("woodworking_test_{label}_{pid}_{id}"));
        std::fs::create_dir_all(&path).expect("create test temp dir");
        Self { path }
    }

    fn path(&self) -> &std::path::Path {
        &self.path
    }
}

impl Drop for TestTempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn assert_no_tmp_files(dir: &std::path::Path) {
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

#[test]
fn write_atomic_creates_missing_parents_and_leaves_no_tmp_files() {
    let dir = TestTempDir::new("atomic_create");
    let target = dir.path().join("nested").join("deep").join("data.json");

    write_atomic(&target, br#"{"ok": true}"#).expect("write_atomic into missing parents");

    assert_eq!(
        std::fs::read_to_string(&target).expect("read written file"),
        r#"{"ok": true}"#
    );
    assert_no_tmp_files(target.parent().unwrap());
}

#[test]
fn write_atomic_overwrites_existing_file_without_leaving_tmp_files() {
    let dir = TestTempDir::new("atomic_overwrite");
    let target = dir.path().join("layout.json");

    write_atomic(&target, b"{\"version\":1,\"payload\":\"longer initial content\"}")
        .expect("initial write");
    assert_no_tmp_files(dir.path());

    // Overwriting with shorter content must replace the entire file with no trailing bytes.
    write_atomic(&target, b"{\"version\":2}").expect("overwrite write");
    assert_eq!(
        std::fs::read_to_string(&target).expect("read overwritten file"),
        "{\"version\":2}"
    );
    assert_no_tmp_files(dir.path());
}

#[test]
fn write_atomic_cleans_up_temp_file_when_target_is_a_directory() {
    let dir = TestTempDir::new("atomic_target_dir");
    let existing_dir = dir.path().join("occupied");
    std::fs::create_dir(&existing_dir).expect("create target directory");
    let sentinel = existing_dir.join("keep.txt");
    std::fs::write(&sentinel, b"still here").expect("write sentinel");

    let result = write_atomic(&existing_dir, b"should fail");
    assert!(result.is_err(), "renaming onto a directory must fail");
    assert_no_tmp_files(dir.path());
    assert!(existing_dir.is_dir());
    assert_eq!(
        std::fs::read_to_string(&sentinel).expect("read sentinel"),
        "still here"
    );
}

#[test]
fn write_atomic_rejects_missing_filename_and_non_directory_parent() {
    for invalid in [
        std::path::Path::new(""),
        std::path::Path::new("/"),
        std::path::Path::new(".."),
    ] {
        let error = write_atomic(invalid, b"data").expect_err("path without filename must fail");
        assert_eq!(
            error.kind(),
            std::io::ErrorKind::InvalidInput,
            "unexpected error kind for {}",
            invalid.display()
        );
    }

    let dir = TestTempDir::new("atomic_file_parent");
    let blocker = dir.path().join("regular_file");
    std::fs::write(&blocker, b"original content").expect("create blocker file");

    let result = write_atomic(&blocker.join("child.json"), b"new content");
    assert!(result.is_err(), "non-directory parent must fail");
    assert_eq!(
        std::fs::read_to_string(&blocker).expect("read blocker"),
        "original content"
    );
    assert_no_tmp_files(dir.path());
}

#[test]
fn write_project_round_trips_overwrites_and_preserves_on_failure() {
    let dir = TestTempDir::new("project_round_trip");
    let path = dir.path().join("saves").join("kitchen.json");

    let mut project = ProjectFile {
        version: 3,
        snap_enabled: true,
        snap_mm: 25.0,
        room: RoomFile {
            width_mm: 4200.0,
            depth_mm: 3000.0,
            wall_height_mm: 2400.0,
            show_walls: true,
            walls: Some(WallVisibility::legacy(true)),
            edit_enabled: false,
            openings: Vec::new(),
        },
        pieces: vec![PieceFile {
            kind: Kind::Drawers { count: 3 },
            name: "Base Drawers".into(),
            width_mm: 600.0,
            height_mm: 720.0,
            depth_mm: 560.0,
            x_mm: 300.0,
            y_mm: 0.0,
            z_mm: 280.0,
            turns: 0,
            placement: Placement::Floor,
            legs: LegStyle::Plastic100,
            doors: DoorStyle::Solid,
            custom: None,
            finishes: PartFinishes {
                fronts: vec![Finish::default(); 3],
                ..PartFinishes::default()
            },
        }],
        cut_list: CutListFile::default(),
    };

    write_project(&path, &project).expect("initial write_project");
    assert_no_tmp_files(path.parent().unwrap());

    let loaded = match read_project(path.to_str().unwrap()) {
        Ok(file) => file,
        Err(ReadError::Missing) => panic!("written project file was missing"),
        Err(ReadError::Invalid(message)) => panic!("written project file was invalid: {message}"),
    };
    assert_eq!(loaded.version, 3);
    assert_eq!(loaded.snap_mm, 25.0);
    assert_eq!(loaded.room, project.room);
    assert_eq!(loaded.pieces, project.pieces);
    assert_eq!(loaded.cut_list, project.cut_list);

    // Overwrite the existing file with updated data.
    project.snap_mm = 10.0;
    project.pieces[0].name = "Updated Drawers".into();
    write_project(&path, &project).expect("overwrite write_project");
    assert_no_tmp_files(path.parent().unwrap());

    let reloaded = match read_project(path.to_str().unwrap()) {
        Ok(file) => file,
        Err(ReadError::Missing) => panic!("overwritten project file was missing"),
        Err(ReadError::Invalid(message)) => {
            panic!("overwritten project file was invalid: {message}")
        }
    };
    assert_eq!(reloaded.snap_mm, 10.0);
    assert_eq!(reloaded.pieces[0].name, "Updated Drawers");

    // Failing write onto a directory cleans up its temp file without disturbing saved files.
    let bad_dir = path.parent().unwrap().join("bad_target");
    std::fs::create_dir(&bad_dir).expect("create bad target dir");
    assert!(write_project(&bad_dir, &project).is_err());
    assert_no_tmp_files(path.parent().unwrap());

    // Preserve existing file contents when writing into a read-only parent directory fails.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        struct RestoreMode<'a>(&'a std::path::Path, u32);
        impl Drop for RestoreMode<'_> {
            fn drop(&mut self) {
                let _ =
                    std::fs::set_permissions(self.0, std::fs::Permissions::from_mode(self.1));
            }
        }

        let saved_before = std::fs::read_to_string(&path).expect("read saved project before");
        let parent = path.parent().unwrap();
        let original_mode = std::fs::metadata(parent).unwrap().permissions().mode();
        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o555))
            .expect("make parent read-only");
        let _restore = RestoreMode(parent, original_mode);

        let probe = parent.join(".writable_probe");
        let root_bypass = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
            .is_ok();
        if root_bypass {
            let _ = std::fs::remove_file(&probe);
        } else {
            let mut failed_update = project.clone();
            failed_update.snap_mm = 99.0;
            assert!(
                write_project(&path, &failed_update).is_err(),
                "write into read-only dir must fail"
            );
            assert_eq!(
                std::fs::read_to_string(&path).expect("read saved project after failed write"),
                saved_before
            );
            assert_no_tmp_files(parent);
        }
    }
}

#[test]
fn editor_pending_action_runs_immediately_when_clean_and_queues_when_dirty() {
    let mut editor = Editor::default();
    assert_eq!(editor.pending_action, None);

    // Clean state executes immediately and never queues confirmation.
    assert!(editor.request_action(PendingRoomAction::Load, false));
    assert_eq!(editor.pending_action, None);
    assert!(editor.request_action(PendingRoomAction::Clear, false));
    assert_eq!(editor.pending_action, None);

    // Dirty state queues confirmation and returns false.
    assert!(!editor.request_action(PendingRoomAction::Clear, true));
    assert_eq!(editor.pending_action, Some(PendingRoomAction::Clear));

    // Requesting a different destructive action while dirty replaces the queued one.
    assert!(!editor.request_action(PendingRoomAction::ExampleKitchen, true));
    assert_eq!(
        editor.pending_action,
        Some(PendingRoomAction::ExampleKitchen)
    );

    // Confirming consumes the queued action once.
    assert_eq!(
        editor.take_pending_action(),
        Some(PendingRoomAction::ExampleKitchen)
    );
    assert_eq!(editor.take_pending_action(), None);

    // Cancelling dismisses any queued action.
    assert!(!editor.request_action(PendingRoomAction::Load, true));
    editor.cancel_pending_action();
    assert_eq!(editor.pending_action, None);

    // Requesting while clean also clears any previously queued action.
    assert!(!editor.request_action(PendingRoomAction::Load, true));
    assert!(editor.request_action(PendingRoomAction::Load, false));
    assert_eq!(editor.pending_action, None);
}
