//! Open-top planning cabs. The same nominal section drives the solids and
//! the floor plan. These envelopes do not specify a lift installation.
use super::{Builder, CommandError, DocumentError, EntityId, Kind, Source};

type Span = [i32; 2];
const OPENING_X: Span = [-460, 460];
const OPENING_Y: Span = [-530, 530];
const RUNG_X: Span = [-220, 220];
const RUNG_Y: Span = [410, 450];

struct Block {
    name: String,
    x: Span,
    y: Span,
    z: Span,
}

impl Block {
    fn at_cut(&self) -> bool {
        (self.z[0]..self.z[1]).contains(&1200)
    }
}

// X is measured from the cab or service shaft center, Y from mid-depth (front is negative),
// and Z from the base. The drive bay adds 350 mm on the right, so the cab
// retains its 1600 mm width in both catalog sizes.
struct Lift {
    width: i32,
    depth: i32,
    center: i32,
    blocks: Vec<Block>,
}

impl Lift {
    fn new(kind: Kind) -> Self {
        if kind == Kind::ServiceShaft {
            Self::shaft_frame(true)
        } else {
            Self::landing(kind, true, true)
        }
    }

    fn landing(kind: Kind, base: bool, served: bool) -> Self {
        let weighted = matches!(
            kind,
            Kind::LiftCounterweight | Kind::LiftCounterweightThrough
        );
        let through = matches!(
            kind,
            Kind::LiftHydraulicThrough | Kind::LiftCounterweightThrough
        );
        let mut lift = Self {
            width: if weighted { 1950 } else { 1600 },
            center: if weighted { -175 } else { 0 },
            depth: 1800,
            blocks: vec![],
        };
        // Only the pinned base level contains a car and a moving weight.
        let z = [if base { 90 } else { 0 }, 2400];
        if base {
            lift.add("Cab floor", [-800, 800], [-900, 900], [0, 90]);
        }
        lift.add("Left cab wall", [-800, -730], [-900, 900], z);
        lift.add("Right cab wall", [730, 800], [-900, 900], z);
        if base {
            lift.add("Handrail", [-730, -690], [-650, 650], [990, 1040]);
            lift.add("Cab controls", [710, 730], [-690, -530], [900, 1430]);
        }
        if served {
            lift.entrance("Front", false);
            if !base {
                lift.add("Front sill support", [-730, 730], [-900, -800], [0, 90]);
            }
        } else {
            lift.add("Front shaft wall", [-730, 730], [-900, -800], z);
        }
        if through && served {
            lift.entrance("Rear", true);
            if !base {
                lift.add("Rear sill support", [-730, 730], [800, 900], [0, 90]);
            }
        } else {
            lift.add("Rear cab wall", [-730, 730], [800, 900], z);
        }
        if weighted {
            if base {
                lift.add("Counterweight bay floor", [800, 1150], [-900, 900], [0, 90]);
            }
            lift.add("Outer shaft wall", [1100, 1150], [-900, 900], z);
            lift.add("Front shaft return", [800, 1100], [-900, -820], z);
            lift.add("Rear shaft return", [800, 1100], [820, 900], z);
            lift.add("Front guide rail", [920, 980], [-450, -410], z);
            lift.add("Rear guide rail", [920, 980], [410, 450], z);
            if base {
                lift.add("Counterweight", [880, 1020], [-410, 410], [440, 1900]);
                lift.add("Lower weight beam", [870, 1030], [-410, 410], [400, 440]);
                lift.add("Upper weight beam", [870, 1030], [-410, 410], [1900, 1940]);
            }
        }
        lift
    }

    fn shaft() -> Self {
        Self {
            width: 1200,
            depth: 1200,
            center: 0,
            blocks: vec![],
        }
    }

    // Only the shared open frame and ladder are pinned. The first member
    // stays in the equipment frame so the owner can append local solids.
    fn shaft_frame(base: bool) -> Self {
        let mut frame = Self::shaft();
        for (side, post, rail) in [
            ("Left", [-600, -530], [-255, -220]),
            ("Right", [530, 600], [220, 255]),
        ] {
            frame.add(&format!("{side} front post"), post, [-600, -530], [0, 2400]);
            frame.add(&format!("{side} rear post"), post, [490, 600], [0, 2400]);
            frame.add(&format!("{side} ladder rail"), rail, [400, 475], [0, 2400]);
            frame.add(
                &format!("{side} ladder bracket"),
                rail,
                [475, 530],
                [0, 2400],
            );
        }
        if base {
            frame.blocks.extend(Self::shaft_ties().blocks);
            for i in 0..8 {
                frame.add(
                    &format!("Ladder rung {}", i + 1),
                    RUNG_X,
                    RUNG_Y,
                    [130 + 300 * i, 170 + 300 * i],
                );
            }
        }
        frame
    }

    fn shaft_ties() -> Self {
        let mut ties = Self::shaft();
        ties.add("Left ladder tie", [-530, -255], [490, 530], [2350, 2400]);
        ties.add("Right ladder tie", [255, 530], [490, 530], [2350, 2400]);
        ties
    }

    fn shaft_walls() -> Self {
        let mut walls = Self::shaft();
        walls.add("Left shaft wall", [-600, -530], [-530, 490], [0, 2400]);
        walls.add("Right shaft wall", [530, 600], [-530, 490], [0, 2400]);
        walls.add("Rear shaft wall", [-530, 530], [530, 600], [0, 2400]);
        walls
    }

    fn shaft_front(served: bool) -> Self {
        let mut front = Self::shaft();
        if served {
            front.add("Left hatch jamb", [-530, -400], [-600, -530], [0, 2400]);
            front.add("Right hatch jamb", [400, 530], [-600, -530], [0, 2400]);
            front.add("Hatch sill", [-400, 400], [-600, -530], [0, 200]);
            front.add("Access hatch", [-400, 400], [-578, -548], [200, 1900]);
            front.add("Hatch latch", [300, 345], [-600, -578], [950, 1300]);
            front.add("Hatch lintel", [-400, 400], [-600, -530], [1900, 2400]);
        } else {
            front.add("Front shaft wall", [-530, 530], [-600, -530], [0, 2400]);
        }
        front
    }

    fn floor_hatch() -> Self {
        let mut hatch = Self::shaft();
        let [left, right] = OPENING_X;
        let [front, rear] = OPENING_Y;
        hatch.add("Front hatch frame", [-530, 530], [-600, front], [0, 65]);
        hatch.add("Rear hatch frame", [-530, 530], [rear, 600], [0, 65]);
        hatch.add("Left hatch frame", [-530, left], OPENING_Y, [0, 65]);
        hatch.add("Right hatch frame", [right, 530], OPENING_Y, [0, 65]);
        // Leave the rear of the aperture open around the ladder.
        hatch.add("Floor hatch lid", OPENING_X, [front, 390], [0, 50]);
        hatch.add("Floor hatch latch", [-65, 65], [-465, -410], [50, 64]);
        hatch.add("Left hatch hinge", [-380, -245], [346, 390], [50, 64]);
        hatch.add("Right hatch hinge", [245, 380], [346, 390], [50, 64]);
        hatch
    }

    fn shaft_plan(served: bool, floor_hatches: bool) -> Self {
        let mut plan = Self::shaft_frame(false);
        plan.blocks.extend(Self::shaft_ties().blocks);
        // All rungs project to the same rectangle.
        plan.add("Ladder rung", RUNG_X, RUNG_Y, [130, 170]);
        if floor_hatches {
            if served {
                plan.blocks.extend(Self::floor_hatch().blocks);
            }
        } else {
            plan.blocks.extend(Self::shaft_walls().blocks);
            plan.blocks.extend(
                Self::shaft_front(served)
                    .blocks
                    .into_iter()
                    .filter(Block::at_cut),
            );
        }
        plan
    }

    fn add(&mut self, name: &str, x: Span, y: Span, z: Span) {
        self.blocks.push(Block {
            name: name.into(),
            x,
            y,
            z,
        });
    }

    fn entrance(&mut self, side: &str, rear: bool) {
        // Mirror the full portal and its recessed, center-opening door leaves.
        for (name, x, [a, b], z) in [
            ("left jamb", [-730, -470], [-900, -800], [90, 2200]),
            ("right jamb", [470, 730], [-900, -800], [90, 2200]),
            ("threshold", [-470, 470], [-900, -800], [90, 110]),
            ("left door panel", [-470, -4], [-862, -827], [110, 2200]),
            ("right door panel", [4, 470], [-862, -827], [110, 2200]),
            ("header", [-730, 730], [-892, -800], [2200, 2400]),
            ("floor indicator", [-100, 100], [-900, -892], [2250, 2350]),
        ] {
            let y = if rear { [-b, -a] } else { [a, b] };
            self.add(&format!("{side} {name}"), x, y, z);
        }
    }

    fn x(&self, x: i32) -> String {
        self.width_dimension(x + self.center)
    }

    fn width_dimension(&self, value: i32) -> String {
        format!("$width * {value} / {}", self.width)
    }
    fn depth(&self, value: i32) -> String {
        format!("$depth * {value} / {}", self.depth)
    }
}

fn height(value: i32) -> String {
    format!("$height * {value} / 2400")
}

impl Builder {
    pub(super) fn lift_geometry(&mut self) -> Result<(), CommandError> {
        let lift = Lift::new(self.kind);
        for block in &lift.blocks {
            let [x, right] = block.x;
            let [y, back] = block.y;
            let [z, top] = block.z;
            self.box_at(
                &block.name,
                [
                    &lift.width_dimension(right - x),
                    &lift.depth(back - y),
                    &height(top - z),
                ],
                [&lift.x(x), &lift.depth(y), &height(z)],
            )?;
        }
        Ok(())
    }

    pub(super) fn lift_plan(
        &mut self,
        source: &mut Source,
        origin: EntityId,
    ) -> Result<(), DocumentError> {
        let plan = if self.kind == Kind::ServiceShaft {
            Lift::shaft_plan(true, false)
        } else {
            // Exclude the deck and lintel from the plan cut.
            let mut lifts = Lift::new(self.kind);
            lifts.blocks.retain(Block::at_cut);
            lifts
        };
        for block in &plan.blocks {
            self.rectangle(
                source,
                origin,
                [
                    &plan.x(block.x[0]),
                    &plan.depth(block.y[0]),
                    &plan.x(block.x[1]),
                    &plan.depth(block.y[1]),
                ],
            )?;
        }
        Ok(())
    }
}

// Axis-aligned solids in equipment-local coordinates, before placement.
type VerticalBlock = (String, [f64; 3], [f64; 3]);

impl Lift {
    fn append(
        &self,
        output: &mut Vec<VerticalBlock>,
        label: &str,
        [width, depth, _]: [f64; 3],
        bottom: f64,
        top: f64,
    ) {
        if top <= bottom {
            return;
        }
        let point = |x, y, z| {
            [
                width * f64::from(x + self.center) / f64::from(self.width),
                depth * f64::from(y) / f64::from(self.depth),
                bottom + (top - bottom) * (f64::from(z) / 2400.),
            ]
        };
        for b in &self.blocks {
            let at = |i: usize| point(b.x[i], b.y[i], b.z[i]);
            output.push((format!("{label} · {}", b.name), at(0), at(1)));
        }
    }
}

fn ladder_rungs(output: &mut Vec<VerticalBlock>, [w, d, h]: [f64; 3], bottom: f64, top: f64) {
    if top <= bottom {
        return;
    }
    // Subdivide the entire run, not each landing, so uneven floor gaps do
    // not leave a missing or doubled rung at the wall joins.
    let count = ((top - bottom) * 8. / h).round().clamp(1., 2048.) as usize;
    let pitch = (top - bottom) / count as f64;
    let half = (h / 120.).min(pitch / 4.);
    for i in 0..count {
        let center = bottom + (i as f64 + 0.5) * pitch;
        let edge = |j: usize, z| {
            [
                w * f64::from(RUNG_X[j]) / 1200.,
                d * f64::from(RUNG_Y[j]) / 1200.,
                z,
            ]
        };
        output.push((
            format!("Upper ladder rung {}", i + 1),
            edge(0, center - half),
            edge(1, center + half),
        ));
    }
}

/// Clear local XY slab opening at an enabled horizontal hatch. The lid
/// leaves room within this rectangle for both ladder rails and the rungs.
pub fn shaft_aperture([width, depth, _]: [f64; 3]) -> [[f64; 2]; 2] {
    [0, 1].map(|i| {
        [
            width * f64::from(OPENING_X[i]) / 1200.,
            depth * f64::from(OPENING_Y[i]) / 1200.,
        ]
    })
}

/// Full plan for one storey, including the shared ladder and corner posts.
/// Horizontal hatch furniture is projected from the floor. Vertical doors
/// and walls are cut halfway up their storey.
pub fn shaft_plan_blocks(
    size_mm: [f64; 3],
    served: bool,
    floor_hatches: bool,
) -> Vec<VerticalBlock> {
    let mut output = vec![];
    Lift::shaft_plan(served, floor_hatches).append(&mut output, "Plan", size_mm, 0., size_mm[2]);
    output
}

/// Add access details at all enabled levels, including the host. The open
/// frame and ladder up to the first storey's height are already pinned.
pub fn shaft_blocks(
    size_mm: [f64; 3],
    stops: &[(f64, bool)],
    floor_hatches: bool,
) -> Vec<VerticalBlock> {
    let Some(&(last, _)) = stops.last() else {
        return vec![];
    };
    let height = size_mm[2];
    let top = last + height;
    let mut output = vec![];
    if last > 0. {
        Lift::shaft_frame(false).append(&mut output, "Upper", size_mm, height, top);
        Lift::shaft_ties().append(&mut output, "Upper", size_mm, last, top);
        ladder_rungs(&mut output, size_mm, height, top);
    }
    let access = if floor_hatches {
        Lift::floor_hatch()
    } else {
        Lift::shaft_front(true)
    };
    let mut plain = Lift::shaft();
    if !floor_hatches {
        Lift::shaft_walls().append(&mut output, "Enclosure", size_mm, 0., top);
        plain = Lift::shaft_front(false);
    }
    fill_landings(&mut output, size_mm, stops, 0, top, &plain, &access);
    output
}

// One uninterrupted wall through each group of disabled levels. An empty
// wall profile leaves these levels open in floor-hatch mode.
fn fill_landings(
    output: &mut Vec<VerticalBlock>,
    size_mm: [f64; 3],
    stops: &[(f64, bool)],
    start: usize,
    top: f64,
    wall: &Lift,
    landing: &Lift,
) {
    let mut cursor = if start == 0 { 0. } else { size_mm[2] };
    for (i, &(elevation, served)) in stops.iter().enumerate().skip(start) {
        if served {
            wall.append(output, &format!("Shaft {i}"), size_mm, cursor, elevation);
            cursor = elevation + size_mm[2];
            landing.append(
                output,
                &format!("Landing {}", i + 1),
                size_mm,
                elevation,
                cursor,
            );
        }
    }
    wall.append(output, "Upper shaft", size_mm, cursor, top);
}

/// Additional geometry for a validated floor run. The catalog component owns
/// the first landing at zero. Stops are ascending offsets and service flags.
/// Only served levels interrupt the plain wall with a door or hatch.
/// The pit and machine room options apply to lifts only.
pub fn vertical_blocks(
    kind: Kind,
    size_mm: [f64; 3],
    stops: &[(f64, bool)],
    pit_depth_mm: Option<f64>,
    machine_room_height_mm: Option<f64>,
) -> Vec<VerticalBlock> {
    let Some(&(last, _)) = stops.last() else {
        return vec![];
    };
    if kind.preset().category != super::Category::Lifts {
        return vec![];
    }
    let [width, depth, height] = size_mm;
    let (x, y) = (width / 2., depth / 2.);
    if kind == Kind::ServiceShaft {
        return shaft_blocks(size_mm, stops, false);
    }
    let wall = Lift::landing(kind, false, false);
    let landing = Lift::landing(kind, false, true);
    let mut output = vec![];
    if let Some(pit) = pit_depth_mm {
        let floor = -pit * 0.92;
        output.push(("Pit floor".into(), [-x, -y, -pit], [x, y, floor]));
        wall.append(&mut output, "Pit", size_mm, floor, 0.);
    }
    let top = last + height;
    fill_landings(&mut output, size_mm, stops, 1, top, &wall, &landing);
    if let Some(h) = machine_room_height_mm {
        // A separate plant room spans the whole head of the shaft, including
        // the counterweight bay. Leave it open on top to reveal the drive.
        let deck = top + h * 0.08;
        let end = top + h;
        let (u, v) = (x * 0.92, y * 0.92);
        for (role, min, max) in [
            ("deck", [-x, -y, top], [x, y, deck]),
            ("left wall", [-x, -y, deck], [-u, y, end]),
            ("right wall", [u, -y, deck], [x, y, end]),
            ("front wall", [-u, -y, deck], [u, -v, end]),
            ("rear wall", [-u, v, deck], [u, y, end]),
            (
                "drive",
                [-x * 0.45, -y * 0.25, deck],
                [x * 0.45, y * 0.25, top + h * 0.58],
            ),
        ] {
            output.push((format!("Machine room {role}"), min, max));
        }
    }
    output
}

#[test]
fn door_and_shaft_variants_share_their_nominal_envelope_without_colliding() {
    for (kind, through, shaft) in [
        (Kind::LiftHydraulic, false, false),
        (Kind::LiftHydraulicThrough, true, false),
        (Kind::LiftCounterweight, false, true),
        (Kind::LiftCounterweightThrough, true, true),
    ] {
        let lift = Lift::new(kind);
        let doors = |side: &str| {
            lift.blocks
                .iter()
                .filter(|b| b.name.starts_with(side) && b.name.ends_with("door panel"))
                .count()
        };
        assert_eq!(doors("Front"), 2);
        assert_eq!(doors("Rear"), if through { 2 } else { 0 });
        assert_eq!(
            lift.blocks.iter().any(|b| b.name == "Rear cab wall"),
            !through
        );
        assert_eq!(lift.blocks.iter().any(|b| b.name == "Counterweight"), shaft);
        assert_eq!(kind.preset().size_mm[0], f64::from(lift.width));
        assert_eq!(
            lift.blocks.iter().map(|b| b.x[1]).max(),
            Some(lift.width - 800)
        );
        for (i, b) in lift.blocks.iter().enumerate() {
            for c in &lift.blocks[..i] {
                let separate = |a: Span, b: Span| a[1] <= b[0] || b[1] <= a[0];
                assert!(
                    separate(b.x, c.x) || separate(b.y, c.y) || separate(b.z, c.z),
                    "{kind:?}: {} overlaps {}",
                    b.name,
                    c.name
                );
            }
        }
    }
}

#[test]
fn served_landings_share_one_continuous_shaft_across_skipped_levels() {
    let stops = [(0., true), (2850., false), (6300., true), (8700., true)];
    for kind in [
        Kind::LiftHydraulic,
        Kind::LiftHydraulicThrough,
        Kind::LiftCounterweight,
        Kind::LiftCounterweightThrough,
        Kind::ServiceShaft,
    ] {
        let size = kind.preset().size_mm;
        if kind != Kind::ServiceShaft {
            assert!(vertical_blocks(kind, size, &stops[..1], None, None).is_empty());
        }
        let shaft = kind == Kind::ServiceShaft;
        let blocks = vertical_blocks(
            kind,
            size,
            &stops,
            (!shaft).then_some(1250.),
            (!shaft).then_some(1800.),
        );
        let continuous = |role: &str| {
            let mut cursor = size[2];
            for (name, low, high) in &blocks {
                if low[2] >= size[2] && name.ends_with(role) {
                    assert_eq!(low[2], cursor, "{kind:?}: {name}");
                    cursor = high[2];
                }
            }
            assert_eq!(cursor, 11100., "{kind:?}: discontinuous {role}");
        };
        let count = |role: &str| {
            blocks
                .iter()
                .filter(|(name, _, _)| name.ends_with(role))
                .count()
        };
        let through = matches!(
            kind,
            Kind::LiftHydraulicThrough | Kind::LiftCounterweightThrough
        );
        assert_eq!(count("Access hatch"), if shaft { 3 } else { 0 });
        assert_eq!(count("Front left door panel"), if shaft { 0 } else { 2 });
        assert_eq!(count("Rear left door panel"), if through { 2 } else { 0 });
        if shaft {
            continuous("Left ladder rail");
            continuous("Right ladder rail");
            assert_eq!(
                blocks
                    .iter()
                    .filter(|(name, _, _)| name.starts_with("Upper ladder rung"))
                    .count(),
                29
            );
        } else {
            continuous("Left cab wall");
            assert_eq!(blocks.first().unwrap().1[2], -1250.);
            assert!(
                blocks
                    .iter()
                    .any(|(name, _, max)| name == "Machine room left wall" && max[2] == 12900.)
            );
            if size[0] == 1950. {
                continuous("Outer shaft wall");
                continuous("Front guide rail");
            }
        }
        let mut all = vec![];
        Lift::new(kind).append(&mut all, "Base", size, 0., size[2]);
        all.extend(blocks);

        assert_disjoint(&all);
        for (name, min, max) in all {
            if name.contains("door panel") || name.ends_with("Access hatch") {
                assert!(
                    max[2] <= size[2] || min[2] >= 6300.,
                    "opening on bypassed floor"
                );
            }
        }
    }
}

#[cfg(test)]
fn assert_disjoint(blocks: &[VerticalBlock]) {
    for (i, (name, min, max)) in blocks.iter().enumerate() {
        assert!((0..3).all(|axis| min[axis] < max[axis]), "{name}");
        for (other, a, b) in &blocks[..i] {
            assert!(
                (0..3).any(|axis| min[axis] >= b[axis] || max[axis] <= a[axis]),
                "{name} intersects {other}"
            );
        }
    }
}

#[test]
fn shaft_access_and_plan_follow_the_same_stops_including_first_and_last() {
    let size = [900., 1600., 2000.];
    let mut base = vec![];
    Lift::new(Kind::ServiceShaft).append(&mut base, "Base", size, 0., size[2]);
    assert!(
        base.iter()
            .all(|(name, _, _)| !name.contains("wall") && !name.contains("hatch"))
    );
    let [low, high] = shaft_aperture(size);
    for (_, min, max) in base
        .iter()
        .filter(|(name, _, _)| name.contains("ladder rail"))
    {
        assert!((0..2).all(|i| min[i] >= low[i] && max[i] <= high[i]));
    }
    for floor in [false, true] {
        let role = if floor {
            "Floor hatch lid"
        } else {
            "Access hatch"
        };
        for mask in 0..8 {
            let stops = [
                (0., mask & 1 != 0),
                (3100., mask & 2 != 0),
                (5100., mask & 4 != 0),
            ];
            let mut blocks = base.clone();
            blocks.extend(shaft_blocks(size, &stops, floor));
            assert_disjoint(&blocks);
            assert_eq!(
                blocks
                    .iter()
                    .any(|(name, _, _)| name.contains("shaft wall")),
                !floor
            );
            for (z, served) in stops {
                let plan = shaft_plan_blocks(size, served, floor);
                assert!(
                    plan.iter()
                        .any(|(name, _, _)| name.ends_with("Ladder rung"))
                );
                let projected = plan.iter().find(|(name, _, _)| name.ends_with(role));
                let opening = blocks.iter().find(|(name, min, _)| {
                    name.ends_with(role) && min[2] >= z && min[2] < z + size[2]
                });
                assert_eq!(opening.is_some(), served);
                assert_eq!(projected.is_some(), served);
                if let (Some((_, a, b)), Some((_, min, max))) = (projected, opening) {
                    assert_eq!(a[..2], min[..2]);
                    assert_eq!(b[..2], max[..2]);
                    if floor {
                        assert_eq!(min[..2], low);
                        assert_eq!(max[0], high[0]);
                        assert!(max[1] < high[1]);
                        assert_eq!(min[2], z);
                    }
                }
            }
        }
    }
}
