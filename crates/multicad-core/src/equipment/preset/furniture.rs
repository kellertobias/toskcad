//! Furniture dimensions include the chairs and the full height of backs or screens.
//! Each visible plan outline uses the same parametric coordinates as its solid.
use super::*;
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Finish {
    White,
    Linen,
    Oak,
    Upholstery,
    Graphite,
    Screen,
}

impl Finish {
    fn material(self, id: EntityId) -> Entity {
        let (name, color_rgba) = match self {
            Self::White => ("White furniture", [250, 250, 248, 255]),
            Self::Linen => ("White linen", [231, 234, 237, 255]),
            Self::Oak => ("Natural oak", [191, 143, 92, 255]),
            Self::Upholstery => ("Woven upholstery", [86, 116, 117, 255]),
            Self::Graphite => ("Graphite finish", [56, 61, 68, 255]),
            Self::Screen => ("Display glass", [74, 120, 161, 255]),
        };
        let mut entity = Entity::new(
            name,
            EntityData::Material {
                color_rgba,
                density_kg_m3: None,
                section_hatch: None,
            },
        );
        entity.id = id;
        entity
    }
}

// Bounds in thousandths of the corresponding dimension. The origin is at the
// floor in the centre of the complete set. Integer bounds keep shared faces exact.
struct Piece {
    name: &'static str,
    xy: [i32; 4],
    z: [i32; 2],
    finish: Finish,
    in_plan: bool,
}

fn piece(name: &'static str, xy: [i32; 4], z: [i32; 2], finish: Finish) -> Piece {
    Piece {
        name,
        xy,
        z,
        finish,
        in_plan: true,
    }
}

impl Piece {
    fn hidden(mut self) -> Self {
        self.in_plan = false;
        self
    }
}

fn bed() -> Vec<Piece> {
    use Finish::*;
    vec![
        piece(
            "Recessed bed plinth",
            [-420, -440, 420, 425],
            [0, 155],
            Linen,
        )
        .hidden(),
        piece("White bed frame", [-500, -500, 500, 475], [155, 345], White),
        piece("Headboard", [-500, 475, 500, 500], [0, 1000], White),
        piece("Mattress", [-472, -483, 472, 467], [345, 535], Linen),
        piece("Duvet", [-462, -470, 462, 200], [535, 607], White),
        piece(
            "Folded duvet edge",
            [-462, 138, 462, 200],
            [607, 634],
            Linen,
        ),
        piece("Left pillow", [-429, 238, -21, 437], [535, 670], White),
        piece("Right pillow", [21, 238, 429, 437], [535, 670], White),
    ]
}

fn dining(centres: &[i32], half_width: i32, inner: i32) -> Vec<Piece> {
    use Finish::*;
    let mut parts = vec![piece(
        "Dining tabletop",
        [-500, -222, 500, 222],
        [790, 830],
        Oak,
    )];
    for x in [-445, 445] {
        for y in [-173, 173] {
            parts
                .push(piece("Table leg", [x - 17, y - 19, x + 17, y + 19], [0, 790], Oak).hidden());
        }
    }
    for &x in centres {
        for side in [-1, 1] {
            // Mirror each chair about the table so both rows face inward.
            let rect = |left: i32, near: i32, right: i32, far: i32| {
                let (y0, y1) = if side == 1 {
                    (near, far)
                } else {
                    (-far, -near)
                };
                [x + left, y0, x + right, y1]
            };
            let w = half_width;
            parts.push(piece(
                "Dining chair seat",
                rect(-w, inner, w, 500),
                [447, 500],
                Upholstery,
            ));
            for dx in [-w + 17, w - 17] {
                for dy in [inner + 19, 481] {
                    parts.push(
                        piece(
                            "Chair leg",
                            rect(dx - 9, dy - 10, dx + 9, dy + 10),
                            [0, 447],
                            Oak,
                        )
                        .hidden(),
                    );
                }
                parts.push(
                    piece(
                        "Chair back upright",
                        rect(dx - 9, 471, dx + 9, 491),
                        [500, 760],
                        Oak,
                    )
                    .hidden(),
                );
            }
            parts.push(piece(
                "Dining chair back",
                rect(-w + 4, 469, w - 4, 493),
                [760, 1000],
                Oak,
            ));
        }
    }
    parts
}

fn desk() -> Vec<Piece> {
    use Finish::*;
    let mut parts = vec![
        piece("Desktop", [-500, -78, 500, 500], [520, 552], Oak),
        piece("Drawer pedestal", [-482, -35, -202, 464], [0, 520], White).hidden(),
        piece("Desk right end", [456, -35, 482, 464], [0, 520], Graphite).hidden(),
        piece("Monitor foot", [-24, 268, 176, 412], [552, 565], Graphite),
        piece("Monitor stand", [55, 350, 97, 384], [565, 810], Graphite).hidden(),
        piece(
            "Monitor bezel",
            [-144, 313, 296, 350],
            [680, 1000],
            Graphite,
        ),
        piece("Monitor screen", [-135, 310, 287, 313], [699, 990], Screen).hidden(),
        piece("Keyboard", [-75, 35, 227, 134], [552, 568], Graphite),
        piece("Mouse", [266, 47, 309, 122], [552, 574], White),
        piece(
            "Office chair seat",
            [-82, -500, 234, -168],
            [298, 345],
            Upholstery,
        ),
        piece(
            "Office chair back",
            [-70, -492, 222, -460],
            [345, 697],
            Upholstery,
        ),
        piece("Chair column", [55, -353, 97, -311], [48, 298], Graphite).hidden(),
        piece("Chair base", [-78, -348, 230, -316], [0, 48], Graphite).hidden(),
        piece("Chair front foot", [60, -316, 92, -182], [0, 48], Graphite).hidden(),
        piece("Chair rear foot", [60, -482, 92, -348], [0, 48], Graphite).hidden(),
    ];
    for z in [25, 190, 355] {
        parts.push(piece("Drawer front", [-480, -49, -204, -35], [z, z + 156], White).hidden());
        parts.push(
            piece(
                "Drawer pull",
                [-383, -65, -301, -49],
                [z + 111, z + 125],
                Graphite,
            )
            .hidden(),
        );
    }
    parts
}

fn layout(kind: Kind) -> Vec<Piece> {
    match kind {
        Kind::Bed => bed(),
        Kind::DiningTableTwo => dining(&[0], 170, 230),
        Kind::DiningTableFour => dining(&[-237, 237], 126, 238),
        Kind::DiningTableSix => dining(&[-317, 0, 317], 100, 252),
        Kind::ComputerDesk => desk(),
        _ => unreachable!("only furniture uses a furniture layout"),
    }
}

fn scaled(axis: &str, value: i32) -> String {
    format!("${axis} * {}", f64::from(value) / 1000.)
}

impl Builder {
    pub(super) fn furniture_geometry(&mut self) -> Result<(), CommandError> {
        let mut edits = Vec::new();
        let mut materials = BTreeMap::new();
        for piece in layout(self.kind) {
            let [x0, y0, x1, y1] = piece.xy;
            let [z0, z1] = piece.z;
            self.box_at(
                piece.name,
                [
                    &scaled("width", x1 - x0),
                    &scaled("depth", y1 - y0),
                    &scaled("height", z1 - z0),
                ],
                [
                    &scaled("width", x0),
                    &scaled("depth", y0),
                    &scaled("height", z0),
                ],
            )?;
            let material = *materials.entry(piece.finish).or_insert_with(|| {
                let id = self.fresh();
                edits.push(Mutation::Insert(piece.finish.material(id)));
                id
            });
            let id = *self.parts.last().expect("furniture solid");
            let mut part = self
                .session
                .document()
                .get(id)
                .ok_or(DocumentError::Missing(id))?
                .clone();
            let EntityData::Part {
                material: assigned, ..
            } = &mut part.data
            else {
                unreachable!("primitives produce parts")
            };
            *assigned = Some(material);
            edits.push(Mutation::Replace(part));
        }
        self.apply(edits)
    }

    pub(super) fn furniture_plan(
        &mut self,
        source: &mut Source,
        origin: EntityId,
    ) -> Result<(), DocumentError> {
        for piece in layout(self.kind).into_iter().filter(|p| p.in_plan) {
            let [x0, y0, x1, y1] = piece.xy;
            self.rectangle(
                source,
                origin,
                [
                    &scaled("width", x0),
                    &scaled("depth", y0),
                    &scaled("width", x1),
                    &scaled("depth", y1),
                ],
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn furniture_plans_match_full_envelopes_and_solids_have_disjoint_interiors() {
        for kind in Kind::ALL
            .into_iter()
            .filter(|k| k.preset().category == Category::Furniture)
        {
            let parts = layout(kind);
            let plan = parts.iter().filter(|p| p.in_plan);
            assert_eq!(plan.clone().map(|p| p.xy[0]).min(), Some(-500));
            assert_eq!(plan.clone().map(|p| p.xy[1]).min(), Some(-500));
            assert_eq!(plan.clone().map(|p| p.xy[2]).max(), Some(500));
            assert_eq!(plan.map(|p| p.xy[3]).max(), Some(500));
            assert_eq!(parts.iter().map(|p| p.z[0]).min(), Some(0));
            assert_eq!(parts.iter().map(|p| p.z[1]).max(), Some(1000));
            for (i, p) in parts.iter().enumerate() {
                let [left, front, right, back] = p.xy;
                assert!(left >= -500 && front >= -500 && right <= 500 && back <= 500);
                assert!(left < right && front < back && p.z[0] < p.z[1]);
                for other in &parts[..i] {
                    assert!(
                        left >= other.xy[2]
                            || right <= other.xy[0]
                            || front >= other.xy[3]
                            || back <= other.xy[1]
                            || p.z[0] >= other.z[1]
                            || p.z[1] <= other.z[0],
                        "{kind:?}: {} overlaps {}",
                        p.name,
                        other.name
                    );
                }
            }
        }
    }

    #[test]
    fn dining_plans_show_tabletop_and_each_separate_seat_and_back() {
        for (kind, seats) in [
            (Kind::DiningTableTwo, 2),
            (Kind::DiningTableFour, 4),
            (Kind::DiningTableSix, 6),
        ] {
            let parts = layout(kind);
            let plan = parts.iter().filter(|p| p.in_plan);
            assert_eq!(plan.clone().count(), 1 + 2 * seats);
            for name in ["Dining chair seat", "Dining chair back"] {
                assert_eq!(plan.clone().filter(|p| p.name == name).count(), seats);
            }
        }
    }
}
