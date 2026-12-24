//! Open-top planning cabs. The same nominal section drives the solids and
//! the floor plan. These envelopes do not specify a lift installation.
use super::{Builder, CommandError, DocumentError, EntityId, Kind, Source};

type Span = [i32; 2];
const RUNG_X: Span = [-220, 220];
const RUNG_Y: Span = [410, 450];

struct Block {
    name: String,
    x: Span,
    y: Span,
    z: Span,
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
        Self::landing(kind, true, true)
    }

    fn landing(kind: Kind, base: bool, served: bool) -> Self {
        if kind == Kind::ServiceShaft {
            return Self::service_shaft(base, served);
        }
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

    fn service_shaft(base: bool, served: bool) -> Self {
        let mut shaft = Self {
            width: 1200,
            depth: 1200,
            center: 0,
            blocks: vec![],
        };
        // An open riser, with no slab across the ladder at upper levels.
        let z = [0, 2400];
        shaft.add("Left shaft wall", [-600, -530], [-600, 600], z);
        shaft.add("Right shaft wall", [530, 600], [-600, 600], z);
        shaft.add("Rear shaft wall", [-530, 530], [530, 600], z);
        if served {
            shaft.add("Left hatch jamb", [-530, -400], [-600, -530], z);
            shaft.add("Right hatch jamb", [400, 530], [-600, -530], z);
            shaft.add("Hatch sill", [-400, 400], [-600, -530], [0, 200]);
            shaft.add("Access hatch", [-400, 400], [-578, -548], [200, 1900]);
            shaft.add("Hatch latch", [300, 345], [-600, -578], [950, 1300]);
            shaft.add("Hatch lintel", [-400, 400], [-600, -530], [1900, 2400]);
        } else {
            shaft.add("Front shaft wall", [-530, 530], [-600, -530], z);
        }
        for (side, x) in [("Left", [-255, -220]), ("Right", [220, 255])] {
            shaft.add(&format!("{side} ladder rail"), x, [400, 475], z);
            // Continuous rail backing fixed to the rear wall.
            shaft.add(&format!("{side} ladder bracket"), x, [475, 530], z);
        }
        if base {
            for i in 0..8 {
                shaft.add(
                    &format!("Ladder rung {}", i + 1),
                    RUNG_X,
                    RUNG_Y,
                    [130 + 300 * i, 170 + 300 * i],
                );
            }
        }
        shaft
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
        let lift = Lift::new(self.kind);
        // Cut halfway up the cab so the deck, sill and lintel never close
        // the door openings in plan. The side bay stays outside the cabin.
        for block in &lift.blocks {
            if (block.z[0]..block.z[1]).contains(&1200) {
                self.rectangle(
                    source,
                    origin,
                    [
                        &lift.x(block.x[0]),
                        &lift.depth(block.y[0]),
                        &lift.x(block.x[1]),
                        &lift.depth(block.y[1]),
                    ],
                )?;
            }
        }
        // Project a single rung between the stiles. The section plane
        // itself lies between rungs, so a literal cut would hide the ladder.
        if self.kind == Kind::ServiceShaft {
            self.rectangle(
                source,
                origin,
                [
                    &lift.x(RUNG_X[0]),
                    &lift.depth(RUNG_Y[0]),
                    &lift.x(RUNG_X[1]),
                    &lift.depth(RUNG_Y[1]),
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
    let ladder = kind == Kind::ServiceShaft;
    let wall = Lift::landing(kind, false, false);
    let landing = Lift::landing(kind, false, true);
    let mut output = vec![];
    if let Some(pit) = pit_depth_mm.filter(|_| !ladder) {
        let floor = -pit * 0.92;
        output.push(("Pit floor".into(), [-x, -y, -pit], [x, y, floor]));
        wall.append(&mut output, "Pit", size_mm, floor, 0.);
    }
    let mut cursor = height;
    let top = last + height;
    for (i, &(elevation, served)) in stops.iter().enumerate().skip(1) {
        if served {
            wall.append(
                &mut output,
                &format!("Shaft {i}"),
                size_mm,
                cursor,
                elevation,
            );
            cursor = elevation + height;
            landing.append(
                &mut output,
                &format!("Landing {}", i + 1),
                size_mm,
                elevation,
                cursor,
            );
        }
    }
    wall.append(&mut output, "Upper shaft", size_mm, cursor, top);
    if ladder {
        ladder_rungs(&mut output, size_mm, height, top);
    }
    if let Some(h) = machine_room_height_mm.filter(|_| !ladder) {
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
        assert!(vertical_blocks(kind, size, &stops[..1], None, None).is_empty());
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
        assert_eq!(count("Access hatch"), if shaft { 2 } else { 0 });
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
        for (i, (name, min, max)) in all.iter().enumerate() {
            assert!((0..3).all(|axis| min[axis] < max[axis]), "{kind:?}: {name}");
            if name.contains("door panel") || name.ends_with("Access hatch") {
                assert!(
                    max[2] <= size[2] || min[2] >= 6300.,
                    "opening on bypassed floor"
                );
            }
            for (other, a, b) in &all[..i] {
                assert!(
                    (0..3).any(|axis| min[axis] >= b[axis] || max[axis] <= a[axis]),
                    "{kind:?}: {name} intersects {other}"
                );
            }
        }
    }
}

#[test]
fn resized_shaft_aligns_access_and_ladder_with_the_base_floor() {
    let size = [900., 1600., 2000.];
    let blocks = vertical_blocks(
        Kind::ServiceShaft,
        size,
        &[(0., true), (3100., true)],
        None,
        None,
    );
    let mut base = vec![];
    Lift::new(Kind::ServiceShaft).append(&mut base, "Base", size, 0., size[2]);
    for role in [
        "Access hatch",
        "Left ladder rail",
        "Right ladder rail",
        "Left shaft wall",
    ] {
        let bounds = |group: &[VerticalBlock]| {
            let (_, min, max) = group
                .iter()
                .find(|(name, _, _)| name.ends_with(role))
                .unwrap();
            [min[0], min[1], max[0], max[1]]
        };
        assert_eq!(bounds(&base), bounds(&blocks));
    }
}
