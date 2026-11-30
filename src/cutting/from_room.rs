//! Turn the cabinets already in the room into rectangles to cut.
//!
//! Carcass clearances follow the supplied board's panel thickness (defaulting
//! to the 18 mm panels the 3D view draws). This is a starting list, not a
//! joinery drawing: no grooves, no door gaps beyond the small gap already used
//! on the fronts, and no hardware.

use crate::layout::model::{
    equal_spans, finite_or, jolly_width_mm, m_to_mm, mm_to_m, CornerStyle, CustomRole, Furniture,
    Kind, GAP_METERS, PANEL_METERS,
};

use super::job::{CutPart, PartRole};

/// Panels for one piece cut from stock of `panel_thickness_mm` (clamped to
/// 3–60 mm, falling back to the 18 mm default when non-finite). Appliances are
/// skipped: they are bought, not cut from the sheet.
pub fn parts_from_furniture(furniture: &Furniture, panel_thickness_mm: f32) -> Vec<CutPart> {
    if furniture.kind.is_appliance() {
        return Vec::new();
    }
    let name = furniture.name.trim();
    let name = if name.is_empty() {
        furniture.label()
    } else {
        name
    };
    let width = furniture.width_mm.max(1.0);
    let height = furniture.height_mm.max(1.0);
    let depth = furniture.depth_mm.max(1.0);
    let panel = finite_or(panel_thickness_mm, m_to_mm(PANEL_METERS)).clamp(3.0, 60.0);

    match furniture.kind {
        Kind::Countertop | Kind::Tabletop => vec![named(name, PartRole::Top, width, depth, 1)],
        Kind::Table => {
            let mut parts = vec![named(name, PartRole::Top, width, depth, 1)];
            let leg = (height - 30.0).max(40.0);
            parts.push(named(name, PartRole::Custom, 50.0, leg, 4));
            parts.last_mut().unwrap().name = format!("{name} leg");
            parts
        }
        Kind::OpenShelves { shelves } => {
            let mut parts = carcass(name, width, height, depth, panel);
            parts.push(named(
                name,
                PartRole::Shelf,
                (width - panel * 2.0).max(1.0),
                depth,
                shelves.clamp(1, 10) as u32,
            ));
            parts
        }
        Kind::Drawers { count } => {
            cabinet(name, width, height, depth, panel, furniture.kind, count)
        }
        Kind::JollyDrawers { drawers, jolly_mm } => {
            jolly_parts(name, width, height, depth, panel, jolly_mm, drawers)
        }
        Kind::HingedDoors { doors } => {
            cabinet(name, width, height, depth, panel, furniture.kind, doors)
        }
        Kind::LiftDoor | Kind::SlidingDoors => {
            cabinet(name, width, height, depth, panel, furniture.kind, 1)
        }
        Kind::Corner { style } => corner_parts(name, width, height, depth, panel, style),
        Kind::Custom => custom_parts(name, furniture),
        Kind::Refrigerator
        | Kind::Dishwasher
        | Kind::ElectricOven
        | Kind::CoffeeMachine
        | Kind::Microwave
        | Kind::InductionHob
        | Kind::SquareSink
        | Kind::RoundSink
        | Kind::DoubleSink
        | Kind::SinkFaucet
        | Kind::CentralHeatingBoiler
        | Kind::AirConditioner
        | Kind::Pipe { .. } => Vec::new(),
    }
}

/// An L-shaped corner cabinet: two-piece top and bottom, three sides, two
/// backs, and the fronts for its style.
fn corner_parts(
    name: &str,
    width: f32,
    height: f32,
    depth: f32,
    panel: f32,
    style: CornerStyle,
) -> Vec<CutPart> {
    let arm = 350.0_f32.min(width * 0.62).min(depth * 0.62);
    let extra_w = (width - arm).max(40.0);
    let extra_d = (depth - arm).max(40.0);
    let inner_width = (width - panel * 2.0).max(1.0);
    let inner_height = (height - panel * 2.0).max(1.0);
    let mut parts = vec![
        named(name, PartRole::Side, arm, height, 2),
        named(name, PartRole::Side, extra_d, height, 1),
        named(name, PartRole::Top, width, arm, 1),
        named(name, PartRole::Top, arm, extra_d, 1),
        named(name, PartRole::Bottom, width, arm, 1),
        named(name, PartRole::Bottom, arm, extra_d, 1),
        named(name, PartRole::Back, inner_width, inner_height, 1),
        named(name, PartRole::Back, extra_d, inner_height, 1),
    ];
    match style {
        CornerStyle::ShelfDoors => {
            parts.push(named(
                name,
                PartRole::Door,
                (extra_w - 6.0).max(1.0),
                (height - 6.0).max(1.0),
                1,
            ));
            parts.push(named(
                name,
                PartRole::Door,
                (extra_d - 6.0).max(1.0),
                (height - 6.0).max(1.0),
                1,
            ));
            parts.push(named(name, PartRole::Shelf, arm, arm, 2));
        }
        CornerStyle::DoubleDoor => {
            let span = ((extra_w * extra_w + extra_d * extra_d).sqrt() * 0.5).max(40.0);
            parts.push(named(
                name,
                PartRole::Door,
                span,
                (height - 6.0).max(1.0),
                2,
            ));
        }
    }
    parts
}

/// The jolly + drawers cabinet: carcass, the divider between the two bays,
/// one full-height jolly front, and the drawer fronts on the right.
/// Fronts leave a 3 mm gap at each outer edge and one 3 mm seam between bays.
fn jolly_parts(
    name: &str,
    width: f32,
    height: f32,
    depth: f32,
    panel: f32,
    jolly_mm: u16,
    drawers: u8,
) -> Vec<CutPart> {
    let jolly = jolly_width_mm(width, jolly_mm);
    let mut parts = carcass(name, width, height, depth, panel);
    parts.push(named(
        name,
        PartRole::Divider,
        (depth - panel).max(1.0),
        (height - panel * 2.0).max(1.0),
        1,
    ));
    parts.push(CutPart {
        name: format!("{name} jolly"),
        role: PartRole::DrawerFront,
        width_mm: (jolly - 4.5).max(1.0),
        height_mm: (height - 6.0).max(1.0),
        quantity: 1,
    });
    let drawer_width = (width - jolly - 4.5).max(1.0);
    parts.extend(
        bands(height, drawers.clamp(1, 10))
            .into_iter()
            .map(|(index, band)| CutPart {
                name: format!("{name} drawer {index}"),
                role: PartRole::DrawerFront,
                width_mm: drawer_width,
                height_mm: band,
                quantity: 1,
            }),
    );
    parts
}

/// One rectangle per board of a custom block, scaled to the placed size.
/// The two largest dimensions are the face that gets cut.
fn custom_parts(name: &str, furniture: &Furniture) -> Vec<CutPart> {
    let Some(block) = furniture.custom.as_ref() else {
        return Vec::new();
    };
    let sx = furniture.width_mm / block.width_mm.max(1.0);
    let sy = furniture.height_mm / block.height_mm.max(1.0);
    let sz = furniture.depth_mm / block.depth_mm.max(1.0);
    let mut parts = Vec::new();
    for board in &block.boards {
        let role = match board.role {
            CustomRole::Door => PartRole::Door,
            CustomRole::Drawer => PartRole::DrawerFront,
            CustomRole::Bottom => PartRole::Bottom,
            CustomRole::Top => PartRole::Top,
            CustomRole::Wall => PartRole::Side,
            CustomRole::Back => PartRole::Back,
            CustomRole::Plank => PartRole::Shelf,
            CustomRole::Leg => PartRole::Custom,
        };
        for (size_mm, _) in board.pieces_mm() {
            let mut span = [size_mm.x * sx, size_mm.y * sy, size_mm.z * sz];
            span.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
            parts.push(named(name, role, span[0].max(1.0), span[1].max(1.0), 1));
        }
    }
    parts
}

/// A standard box cabinet: carcass plus fronts.
fn cabinet(
    name: &str,
    width: f32,
    height: f32,
    depth: f32,
    panel: f32,
    kind: Kind,
    count: u8,
) -> Vec<CutPart> {
    let mut parts = carcass(name, width, height, depth, panel);
    parts.extend(fronts(kind, name, width, height, count));
    parts
}

/// Two sides, a top, a bottom, and a back, all from `panel`-thick stock.
fn carcass(name: &str, width: f32, height: f32, depth: f32, panel: f32) -> Vec<CutPart> {
    let inner_width = (width - panel * 2.0).max(1.0);
    let inner_height = (height - panel * 2.0).max(1.0);
    vec![
        named(name, PartRole::Side, depth, height, 2),
        named(name, PartRole::Top, inner_width, depth, 1),
        named(name, PartRole::Bottom, inner_width, depth, 1),
        named(name, PartRole::Back, inner_width, inner_height, 1),
    ]
}

/// Doors or drawer fronts, sized the same way the 3D view draws them.
fn fronts(kind: Kind, name: &str, width: f32, height: f32, count: u8) -> Vec<CutPart> {
    match kind {
        Kind::Drawers { .. } => bands(height, count.max(1))
            .into_iter()
            .map(|(index, band)| CutPart {
                name: format!("{name} drawer {index}"),
                role: PartRole::DrawerFront,
                width_mm: (width - 6.0).max(1.0),
                height_mm: band,
                quantity: 1,
            })
            .collect(),
        Kind::HingedDoors { .. } => {
            let doors = count.clamp(1, 2);
            bands(width, doors)
                .into_iter()
                .map(|(index, band)| CutPart {
                    name: format!("{name} door {index}"),
                    role: PartRole::Door,
                    width_mm: band,
                    height_mm: (height - 6.0).max(1.0),
                    quantity: 1,
                })
                .collect()
        }
        Kind::LiftDoor => vec![named(
            name,
            PartRole::Door,
            (width - 6.0).max(1.0),
            (height - 6.0).max(1.0),
            1,
        )],
        Kind::SlidingDoors => vec![named(
            name,
            PartRole::Door,
            width * 0.55,
            (height - 6.0).max(1.0),
            2,
        )],
        _ => Vec::new(),
    }
}

/// Equal bands along `length`, in millimeters, numbered from 1.
fn bands(length: f32, count: u8) -> Vec<(usize, f32)> {
    equal_spans(mm_to_m(length), count, GAP_METERS)
        .into_iter()
        .enumerate()
        .map(|(index, (_, band))| (index + 1, m_to_mm(band).max(1.0)))
        .collect()
}

/// A part named after its piece, e.g. "Sink base side".
fn named(owner: &str, role: PartRole, width: f32, height: f32, quantity: u32) -> CutPart {
    let name = if role == PartRole::Custom && owner.ends_with("leg") {
        owner.to_owned()
    } else {
        format!("{owner} {}", role.label().to_lowercase())
    };
    CutPart {
        name,
        role,
        width_mm: width,
        height_mm: height,
        quantity,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::model::Kind;

    #[test]
    fn drawer_cabinet_lists_carcass_and_fronts() {
        let cabinet = Furniture::new(Kind::Drawers { count: 3 }, 600.0, 720.0, 560.0);
        let parts = parts_from_furniture(&cabinet, 18.0);
        let roles: Vec<_> = parts.iter().map(|part| part.role).collect();
        assert_eq!(
            roles,
            vec![
                PartRole::Side,
                PartRole::Top,
                PartRole::Bottom,
                PartRole::Back,
                PartRole::DrawerFront,
                PartRole::DrawerFront,
                PartRole::DrawerFront,
            ]
        );
        assert_eq!(parts[0].quantity, 2);
        assert!(parts
            .iter()
            .all(|part| part.width_mm > 0.0 && part.height_mm > 0.0));
    }

    #[test]
    fn jolly_cabinet_lists_divider_jolly_and_drawers() {
        let kind = Kind::JollyDrawers {
            drawers: 2,
            jolly_mm: 200,
        };
        let cabinet = Furniture::new(kind, 600.0, 780.0, 560.0);
        let parts = parts_from_furniture(&cabinet, 18.0);
        let roles: Vec<_> = parts.iter().map(|part| part.role).collect();
        assert_eq!(
            roles,
            vec![
                PartRole::Side,
                PartRole::Top,
                PartRole::Bottom,
                PartRole::Back,
                PartRole::Divider,
                PartRole::DrawerFront,
                PartRole::DrawerFront,
                PartRole::DrawerFront,
            ]
        );
        let jolly = &parts[5];
        assert_eq!(jolly.width_mm, 195.5);
        assert_eq!(jolly.height_mm, 774.0);
        assert_eq!(parts[6].width_mm, 395.5);
        assert!(parts[6].height_mm < 400.0);
    }

    #[test]
    fn appliances_are_not_cut_from_the_sheet() {
        let fridge = Furniture::new(Kind::Refrigerator, 600.0, 1800.0, 600.0);
        assert!(parts_from_furniture(&fridge, 18.0).is_empty());
    }

    #[test]
    fn open_cabinet_exports_its_shelves() {
        let cabinet = Furniture::new(Kind::OpenShelves { shelves: 4 }, 600.0, 720.0, 560.0);
        let parts = parts_from_furniture(&cabinet, 18.0);
        let shelf = parts
            .iter()
            .find(|part| part.role == PartRole::Shelf)
            .unwrap();
        assert_eq!(shelf.quantity, 4);
        assert_eq!(shelf.width_mm, 564.0);
    }

    #[test]
    fn standard_cabinets_scale_carcass_and_shelves_with_board_thickness() {
        let drawers = Furniture::new(Kind::Drawers { count: 3 }, 600.0, 720.0, 560.0);
        let at_16 = parts_from_furniture(&drawers, 16.0);
        let at_22 = parts_from_furniture(&drawers, 22.0);

        // Sides stay at outer dimensions regardless of stock thickness.
        assert_eq!(at_16[0].role, PartRole::Side);
        assert_eq!((at_16[0].width_mm, at_16[0].height_mm), (560.0, 720.0));
        assert_eq!(at_16[0], at_22[0]);

        // Top, bottom, and back clearances follow `width - 2*panel` and `height - 2*panel`.
        assert_eq!(at_16[1].role, PartRole::Top);
        assert_eq!((at_16[1].width_mm, at_16[1].height_mm), (568.0, 560.0));
        assert_eq!((at_22[1].width_mm, at_22[1].height_mm), (556.0, 560.0));
        assert_eq!(at_16[2].role, PartRole::Bottom);
        assert_eq!((at_16[2].width_mm, at_16[2].height_mm), (568.0, 560.0));
        assert_eq!((at_22[2].width_mm, at_22[2].height_mm), (556.0, 560.0));
        assert_eq!(at_16[3].role, PartRole::Back);
        assert_eq!((at_16[3].width_mm, at_16[3].height_mm), (568.0, 688.0));
        assert_eq!((at_22[3].width_mm, at_22[3].height_mm), (556.0, 676.0));

        // Drawer fronts stay unchanged across board thicknesses.
        assert_eq!(&at_16[4..], &at_22[4..]);

        // Hinged door fronts stay unchanged while carcass adapts.
        let doors = Furniture::new(Kind::HingedDoors { doors: 2 }, 800.0, 720.0, 560.0);
        let doors_16 = parts_from_furniture(&doors, 16.0);
        let doors_22 = parts_from_furniture(&doors, 22.0);
        assert_eq!(doors_16[1].width_mm, 768.0);
        assert_eq!(doors_22[1].width_mm, 756.0);
        assert_eq!(&doors_16[4..], &doors_22[4..]);

        // Open shelves use the supplied board thickness for shelf span too.
        let open = Furniture::new(Kind::OpenShelves { shelves: 3 }, 600.0, 720.0, 560.0);
        let shelf_16 = parts_from_furniture(&open, 16.0)
            .into_iter()
            .find(|part| part.role == PartRole::Shelf)
            .unwrap();
        let shelf_22 = parts_from_furniture(&open, 22.0)
            .into_iter()
            .find(|part| part.role == PartRole::Shelf)
            .unwrap();
        assert_eq!((shelf_16.width_mm, shelf_16.height_mm), (568.0, 560.0));
        assert_eq!((shelf_22.width_mm, shelf_22.height_mm), (556.0, 560.0));

        // Worktops keep outer dimensions regardless of board thickness.
        let top = Furniture::new(Kind::Countertop, 1200.0, 40.0, 600.0);
        assert_eq!(
            parts_from_furniture(&top, 16.0),
            parts_from_furniture(&top, 22.0)
        );
    }

    #[test]
    fn jolly_cabinet_divider_and_carcass_use_board_thickness() {
        let kind = Kind::JollyDrawers {
            drawers: 2,
            jolly_mm: 200,
        };
        let cabinet = Furniture::new(kind, 600.0, 780.0, 560.0);
        let at_16 = parts_from_furniture(&cabinet, 16.0);
        let at_18 = parts_from_furniture(&cabinet, 18.0);
        let at_22 = parts_from_furniture(&cabinet, 22.0);

        let divider_16 = at_16.iter().find(|p| p.role == PartRole::Divider).unwrap();
        let divider_22 = at_22.iter().find(|p| p.role == PartRole::Divider).unwrap();
        // Divider is (depth - panel) x (height - 2*panel).
        assert_eq!((divider_16.width_mm, divider_16.height_mm), (544.0, 748.0));
        assert_eq!((divider_22.width_mm, divider_22.height_mm), (538.0, 736.0));

        // Carcass top/bottom/back also scale with panel thickness.
        assert_eq!(at_16[1].width_mm, 568.0);
        assert_eq!(at_22[1].width_mm, 556.0);
        assert_eq!((at_16[3].width_mm, at_16[3].height_mm), (568.0, 748.0));
        assert_eq!((at_22[3].width_mm, at_22[3].height_mm), (556.0, 736.0));

        // Sides and fronts stay unaffected by board thickness.
        assert_eq!(at_16[0], at_18[0]);
        assert_eq!(at_22[0], at_18[0]);
        assert_eq!(&at_16[5..], &at_18[5..]);
        assert_eq!(&at_22[5..], &at_18[5..]);
    }

    #[test]
    fn corner_cabinet_backs_use_board_thickness() {
        for style in [CornerStyle::ShelfDoors, CornerStyle::DoubleDoor] {
            let corner = Furniture::new(Kind::Corner { style }, 900.0, 720.0, 900.0);
            let at_16 = parts_from_furniture(&corner, 16.0);
            let at_22 = parts_from_furniture(&corner, 22.0);

            let backs_16: Vec<_> = at_16.iter().filter(|p| p.role == PartRole::Back).collect();
            let backs_22: Vec<_> = at_22.iter().filter(|p| p.role == PartRole::Back).collect();
            assert_eq!(backs_16.len(), 2);
            assert_eq!(backs_22.len(), 2);

            // Main back: (width - 2*panel) x (height - 2*panel).
            assert_eq!((backs_16[0].width_mm, backs_16[0].height_mm), (868.0, 688.0));
            assert_eq!((backs_22[0].width_mm, backs_22[0].height_mm), (856.0, 676.0));
            // Secondary back: extra_d (900 - 350 = 550) x (height - 2*panel).
            assert_eq!((backs_16[1].width_mm, backs_16[1].height_mm), (550.0, 688.0));
            assert_eq!((backs_22[1].width_mm, backs_22[1].height_mm), (550.0, 676.0));

            // Non-back parts (sides, tops, bottoms, shelves, doors) stay unchanged.
            let non_backs_16: Vec<_> = at_16.iter().filter(|p| p.role != PartRole::Back).collect();
            let non_backs_22: Vec<_> = at_22.iter().filter(|p| p.role != PartRole::Back).collect();
            assert_eq!(non_backs_16, non_backs_22);
        }
    }

    #[test]
    fn invalid_and_extreme_board_thicknesses_are_sanitized() {
        let cabinet = Furniture::new(Kind::Drawers { count: 2 }, 600.0, 720.0, 560.0);
        let default_18 = parts_from_furniture(&cabinet, 18.0);
        let clamped_min = parts_from_furniture(&cabinet, 3.0);
        let clamped_max = parts_from_furniture(&cabinet, 60.0);

        // Non-finite thicknesses fall back to the 18 mm default.
        for non_finite in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(parts_from_furniture(&cabinet, non_finite), default_18);
        }

        // Below 3 mm clamps to 3 mm.
        assert_eq!((clamped_min[1].width_mm, clamped_min[3].height_mm), (594.0, 714.0));
        for thin in [-10.0, 0.0, 2.5] {
            assert_eq!(parts_from_furniture(&cabinet, thin), clamped_min);
        }

        // Above 60 mm clamps to 60 mm.
        assert_eq!((clamped_max[1].width_mm, clamped_max[3].height_mm), (480.0, 600.0));
        for thick in [75.0, 250.0] {
            assert_eq!(parts_from_furniture(&cabinet, thick), clamped_max);
        }
    }

    #[test]
    fn narrow_and_shallow_cabinets_never_collapse_below_one_mm() {
        // 80 x 80 x 40 mm with 60 mm panels would yield negative clearances without `.max(1.0)`.
        let open = Furniture::new(Kind::OpenShelves { shelves: 2 }, 80.0, 80.0, 40.0);
        let open_parts = parts_from_furniture(&open, 60.0);
        assert_eq!(open_parts[1].width_mm, 1.0); // Top
        assert_eq!(open_parts[2].width_mm, 1.0); // Bottom
        assert_eq!((open_parts[3].width_mm, open_parts[3].height_mm), (1.0, 1.0)); // Back
        assert_eq!(open_parts[4].width_mm, 1.0); // Shelf

        let jolly = Furniture::new(
            Kind::JollyDrawers {
                drawers: 2,
                jolly_mm: 50,
            },
            80.0,
            80.0,
            40.0,
        );
        let jolly_parts = parts_from_furniture(&jolly, 60.0);
        let divider = jolly_parts
            .iter()
            .find(|p| p.role == PartRole::Divider)
            .unwrap();
        assert_eq!((divider.width_mm, divider.height_mm), (1.0, 1.0));

        let corner = Furniture::new(
            Kind::Corner {
                style: CornerStyle::ShelfDoors,
            },
            80.0,
            80.0,
            40.0,
        );
        let corner_parts = parts_from_furniture(&corner, 60.0);
        let corner_backs: Vec<_> = corner_parts
            .iter()
            .filter(|p| p.role == PartRole::Back)
            .collect();
        assert_eq!(
            (corner_backs[0].width_mm, corner_backs[0].height_mm),
            (1.0, 1.0)
        );
        assert_eq!(corner_backs[1].height_mm, 1.0);

        for parts in [&open_parts, &jolly_parts, &corner_parts] {
            assert!(parts.iter().all(|p| {
                p.width_mm.is_finite()
                    && p.height_mm.is_finite()
                    && p.width_mm >= 1.0
                    && p.height_mm >= 1.0
            }));
        }
    }
}
