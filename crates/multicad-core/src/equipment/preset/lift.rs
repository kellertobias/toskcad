//! Open-top planning cabs. The same nominal section drives the solids and
//! the floor plan. These envelopes do not specify a lift installation.
use super::{Builder, CommandError, DocumentError, EntityId, Kind, Source};

type Span = [i32; 2];

struct Block {
    name: String,
    x: Span,
    y: Span,
    z: Span,
}

// X is measured from the cab center, Y from mid-depth (front is negative),
// and Z from the base. The drive bay adds 350 mm on the right, so the cab
// retains its 1600 mm width in both catalog sizes.
struct Lift {
    width: i32,
    blocks: Vec<Block>,
}

impl Lift {
    fn new(kind: Kind) -> Self {
        let weighted = matches!(
            kind,
            Kind::LiftCounterweight | Kind::LiftCounterweightThrough
        );
        let mut lift = Self {
            width: if weighted { 1950 } else { 1600 },
            blocks: vec![],
        };
        lift.add("Cab floor", [-800, 800], [-900, 900], [0, 90]);
        lift.add("Left cab wall", [-800, -730], [-900, 900], [90, 2400]);
        lift.add("Right cab wall", [730, 800], [-900, 900], [90, 2400]);
        lift.add("Handrail", [-730, -690], [-650, 650], [990, 1040]);
        lift.add("Cab controls", [710, 730], [-690, -530], [900, 1430]);
        lift.entrance("Front", false);
        if matches!(
            kind,
            Kind::LiftHydraulicThrough | Kind::LiftCounterweightThrough
        ) {
            lift.entrance("Rear", true);
        } else {
            lift.add("Rear cab wall", [-730, 730], [800, 900], [90, 2400]);
        }
        if weighted {
            lift.add("Counterweight bay floor", [800, 1150], [-900, 900], [0, 90]);
            lift.add("Outer shaft wall", [1100, 1150], [-900, 900], [90, 2400]);
            lift.add("Front shaft return", [800, 1100], [-900, -820], [90, 2400]);
            lift.add("Rear shaft return", [800, 1100], [820, 900], [90, 2400]);
            lift.add("Front guide rail", [920, 980], [-450, -410], [90, 2400]);
            lift.add("Rear guide rail", [920, 980], [410, 450], [90, 2400]);
            lift.add("Counterweight", [880, 1020], [-410, 410], [440, 1900]);
            lift.add("Lower weight beam", [870, 1030], [-410, 410], [400, 440]);
            lift.add("Upper weight beam", [870, 1030], [-410, 410], [1900, 1940]);
        }
        lift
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
        self.width_dimension(x - (self.width - 1600) / 2)
    }

    fn width_dimension(&self, value: i32) -> String {
        format!("$width * {value} / {}", self.width)
    }
}

fn depth(value: i32) -> String {
    format!("$depth * {value} / 1800")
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
                    &depth(back - y),
                    &height(top - z),
                ],
                [&lift.x(x), &depth(y), &height(z)],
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
                        &depth(block.y[0]),
                        &lift.x(block.x[1]),
                        &depth(block.y[1]),
                    ],
                )?;
            }
        }
        Ok(())
    }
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
