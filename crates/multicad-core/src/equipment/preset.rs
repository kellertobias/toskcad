//! Deterministic generic source definitions, not manufacturer models.
use super::*;
use crate::{
    commands::{Actor, Channel, CommandError, Request, Session},
    constraint_sketch::{
        Axis, ConstraintKind, Curve, CurveKind, Dimension, Point,
        source::Source,
        text::{SketchText, TextAlignment, TextAnchor, TextFont, TextStyle},
    },
    document::{Mutation, Placement},
    model::{self, AssemblyRequest, PrimitiveFrame, PrimitiveParameters, PrimitiveRequest},
    parameters::BoundExpression,
    sketch::Datum,
    symbols::{self, SymbolAuthorRequest, SymbolDefinition, SymbolKind, SymbolPlan},
};
mod furniture;
mod lift;
pub use lift::{shaft_aperture, shaft_blocks, shaft_plan_blocks, vertical_blocks};

fn actor() -> Actor {
    Actor::local(Channel::Mcp)
}

const CASE_FRONT: &str = "-$depth * 0.48";
const DOOR_HINGE_FRONT: &str = "-$depth / 2";
const DROP_DOOR_THICKNESS: &str = "$depth * $height / ($depth + $height) * 0.04";
const DRUM_RADIUS: &str = "$width * $height / ($width + $height) * 0.44";
const LAUNDRY_DOOR_THICKNESS: &str = "$width * 0.025";
const FRIDGE_HINGE: &str = "-$width * 0.47";
const FRIDGE_DOOR_THICKNESS: &str = "$width * 0.035";
const FRIDGE_DOOR_REACH: &str = "$width * 0.94";

struct DropDoor {
    name: &'static str,
    width_fraction: f64,
    reach: &'static str,
    bottom: &'static str,
}
impl DropDoor {
    fn for_kind(kind: Kind) -> Option<Self> {
        match kind {
            Kind::Dishwasher => Some(Self {
                name: "Open dishwasher door",
                width_fraction: 0.96,
                reach: "$height * 0.84",
                bottom: "0.03",
            }),
            Kind::CookerOven => Some(Self {
                name: "Open oven door",
                width_fraction: 0.88,
                reach: "$height * 0.62",
                bottom: "0.08",
            }),
            _ => None,
        }
    }

    fn outside_y(&self) -> String {
        format!("({DOOR_HINGE_FRONT}) - ({})", self.reach)
    }
}

struct Builder {
    session: Session,
    base: u32,
    next: u32,
    members: Vec<EntityId>,
    parts: Vec<EntityId>,
    size: [EntityId; 3],
    kind: Kind,
}
impl Builder {
    fn id(&self, role: u32) -> EntityId {
        EntityId::parse(&format!(
            "cad20300-0000-4000-8000-{:012x}",
            self.base + role
        ))
        .expect("fixed equipment identity")
    }
    fn fresh(&mut self) -> EntityId {
        let id = self.id(self.next);
        self.next += 1;
        id
    }
    fn apply(&mut self, edits: Vec<Mutation>) -> Result<(), CommandError> {
        self.session.apply(Request {
            expected_revision: self.session.revision(),
            actor: actor(),
            label: "Author generic equipment".into(),
            edits,
        })?;
        Ok(())
    }
    fn dimension(&self, text: &str) -> Result<Dimension, DocumentError> {
        Ok(Dimension::Expression {
            expression: BoundExpression::bind(
                self.session.document(),
                &format!("={text}"),
                "mm",
                None,
            )
            .map_err(|e| invalid(e.to_string()))?,
        })
    }
    fn new(kind: Kind) -> Result<Self, CommandError> {
        let index = Kind::ALL
            .iter()
            .position(|k| *k == kind)
            .expect("catalog kind") as u32
            + 1;
        let base = index * 10000;
        let name = kind.preset().name;
        let mut wire =
            serde_json::to_value(Document::new(name)?).map_err(|e| invalid(e.to_string()))?;
        wire["id"] = serde_json::to_value(EntityId::parse(&format!(
            "cad20300-0000-4000-8000-{:012x}",
            base + 1
        ))?)
        .expect("identity");
        let document = serde_json::from_value(wire).map_err(|e| invalid(e.to_string()))?;
        let mut this = Self {
            session: Session::new(document)?,
            base,
            next: 100,
            members: vec![],
            parts: vec![],
            size: [EntityId::nil(); 3],
            kind,
        };
        for (index, (name, value)) in ["width", "depth", "height"]
            .into_iter()
            .zip(kind.preset().size_mm)
            .enumerate()
        {
            let mut entity = Entity::new(
                name,
                EntityData::Parameter {
                    expression: value.to_string(),
                    unit: "mm".into(),
                    exposed: true,
                    inputs: vec![],
                },
            );
            entity.id = this.id(2 + index as u32);
            this.size[index] = entity.id;
            this.apply(vec![Mutation::Insert(entity)])?;
        }
        Ok(this)
    }
    fn z(&self, fraction: &str) -> String {
        let base = match self.kind.preset().mount {
            MountClass::WallCenter => "-$height / 2",
            MountClass::CeilingTop | MountClass::CounterTop => "-$height",
            _ => "0 mm",
        };
        format!("({base}) + $height * ({fraction})")
    }
    fn front(&self) -> &'static str {
        if matches!(
            self.kind.preset().mount,
            MountClass::WallCenter | MountClass::WallBottom
        ) {
            "-$depth"
        } else {
            "-$depth / 2"
        }
    }
    fn primitive(
        &mut self,
        name: &str,
        parameters: PrimitiveParameters,
    ) -> Result<(), CommandError> {
        let mut request = PrimitiveRequest::new(name, parameters);
        request.feature = self.fresh();
        request.body = self.fresh();
        self.session.commit(
            model::prepare_primitive(&self.session, self.session.revision(), actor(), &request)?
                .prepared,
        )?;
        let mut instance = Entity::new(
            name,
            EntityData::Instance {
                component: request.body,
                placement: Placement::default(),
                placement_source: None,
            },
        );
        instance.id = self.fresh();
        self.members.push(instance.id);
        self.parts.push(request.body);
        self.apply(vec![Mutation::Insert(instance)])
    }
    fn box_at(
        &mut self,
        name: &str,
        size: [&str; 3],
        origin: [&str; 3],
    ) -> Result<(), CommandError> {
        let size = [
            self.dimension(size[0])?,
            self.dimension(size[1])?,
            self.dimension(size[2])?,
        ];
        let origin = [
            self.dimension(origin[0])?,
            self.dimension(origin[1])?,
            self.dimension(origin[2])?,
        ];
        self.primitive(
            name,
            PrimitiveParameters::Box {
                size,
                frame: PrimitiveFrame {
                    origin,
                    ..Default::default()
                },
            },
        )
    }
    fn box_z(
        &mut self,
        name: &str,
        size: [&str; 3],
        xy: [&str; 2],
        z: &str,
    ) -> Result<(), CommandError> {
        let z = self.z(z);
        self.box_at(name, size, [xy[0], xy[1], &z])
    }
    fn cylinder(
        &mut self,
        name: &str,
        radius: &str,
        height: &str,
        xyz: [&str; 3],
        front: bool,
    ) -> Result<(), CommandError> {
        let v = if front { [0., 0., 1.] } else { [0., 1., 0.] };
        self.cylinder_on(name, radius, height, xyz, [[1., 0., 0.], v])
    }

    fn cylinder_on(
        &mut self,
        name: &str,
        radius: &str,
        height: &str,
        xyz: [&str; 3],
        [u, v]: [[f64; 3]; 2],
    ) -> Result<(), CommandError> {
        let frame = PrimitiveFrame {
            origin: [
                self.dimension(xyz[0])?,
                self.dimension(xyz[1])?,
                self.dimension(xyz[2])?,
            ],
            u,
            v,
        };
        self.primitive(
            name,
            PrimitiveParameters::Cylinder {
                radius: self.dimension(radius)?,
                height: self.dimension(height)?,
                frame,
            },
        )
    }
    fn cylinder_z(
        &mut self,
        name: &str,
        radius: &str,
        height: &str,
        xy: [&str; 2],
        z: &str,
    ) -> Result<(), CommandError> {
        let z = self.z(z);
        self.cylinder(name, radius, height, [xy[0], xy[1], &z], false)
    }
    fn basin(&mut self, name: &str) -> Result<(), CommandError> {
        self.box_z(
            &format!("{name} bottom"),
            ["$width", "$depth", "$height * 0.08"],
            ["-$width / 2", "-$depth / 2"],
            "0",
        )?;
        for (x, label) in [("-$width / 2", "left rim"), ("$width * 0.45", "right rim")] {
            self.box_z(
                label,
                ["$width * 0.05", "$depth", "$height * 0.92"],
                [x, "-$depth / 2"],
                "0.08",
            )?;
        }
        for (y, label) in [("-$depth / 2", "front rim"), ("$depth * 0.42", "back rim")] {
            self.box_z(
                label,
                ["$width * 0.9", "$depth * 0.08", "$height * 0.92"],
                ["-$width * 0.45", y],
                "0.08",
            )?;
        }
        Ok(())
    }
    fn geometry(&mut self) -> Result<(), CommandError> {
        let radius = "$width * $depth / ($width + $depth) * 0.45";
        match self.kind {
            Kind::Bed
            | Kind::DiningTableTwo
            | Kind::DiningTableFour
            | Kind::DiningTableSix
            | Kind::ComputerDesk => self.furniture_geometry()?,
            Kind::LiftHydraulic
            | Kind::LiftHydraulicThrough
            | Kind::LiftCounterweight
            | Kind::LiftCounterweightThrough
            | Kind::ServiceShaft => self.lift_geometry()?,
            Kind::JunctionBox => {
                self.box_z(
                    "Junction box enclosure",
                    ["$width", "$depth * 0.88", "$height"],
                    ["-$width / 2", "-$depth * 0.88"],
                    "0",
                )?;
                self.box_z(
                    "Junction box cover",
                    ["$width", "$depth * 0.12", "$height"],
                    ["-$width / 2", "-$depth"],
                    "0",
                )?;
            }
            Kind::PowerOutletTypeF
            | Kind::DoublePowerOutletTypeF
            | Kind::TriplePowerOutletTypeF
            | Kind::DataOutletRj45
            | Kind::TvAntennaOutlet
            | Kind::Switch => {
                self.box_z(
                    "Wall faceplate",
                    ["$width", "$depth * 0.3", "$height"],
                    ["-$width / 2", "-$depth * 0.3"],
                    "0",
                )?;
                let n = match self.kind {
                    Kind::DoublePowerOutletTypeF => 2,
                    Kind::TriplePowerOutletTypeF => 3,
                    _ => 1,
                };
                for i in 0..n {
                    let x = format!("$width * {}", (i as f64 + 0.5) / n as f64 - 0.5);
                    let z = self.z("0.5");
                    let r = format!("$width * $height / ($width + $height) * {}", 0.6 / n as f64);
                    if self.kind == Kind::Switch {
                        self.box_z(
                            "Switch rocker",
                            ["$width * 0.7", "$depth * 0.7", "$height * 0.7"],
                            ["-$width * 0.35", "-$depth"],
                            "0.15",
                        )?;
                    } else {
                        self.cylinder(
                            "Socket / port face",
                            &r,
                            "$depth * 0.7",
                            [&x, "-$depth * 0.3", &z],
                            true,
                        )?;
                    }
                }
            }
            Kind::CeilingLuminaire | Kind::LampHolderE27 => {
                self.box_z(
                    "Ceiling mounting plate",
                    ["$width", "$depth", "$height * 0.12"],
                    ["-$width / 2", "-$depth / 2"],
                    "0.88",
                )?;
                self.cylinder_z(
                    if self.kind == Kind::LampHolderE27 {
                        "Lamp holder body"
                    } else {
                        "Luminaire diffuser"
                    },
                    radius,
                    "$height * 0.88",
                    ["0 mm", "0 mm"],
                    "0",
                )?;
                if self.kind == Kind::LampHolderE27 {
                    self.cylinder_z(
                        "Holder base ring",
                        radius,
                        "$height * 0.1",
                        ["0 mm", "0 mm"],
                        "0",
                    )?;
                }
            }
            Kind::WallLuminaire => {
                self.box_z(
                    "Luminaire wall plate",
                    ["$width", "$depth * 0.2", "$height"],
                    ["-$width / 2", "-$depth * 0.2"],
                    "0",
                )?;
                self.box_z(
                    "Wall light diffuser",
                    ["$width * 0.8", "$depth * 0.8", "$height * 0.75"],
                    ["-$width * 0.4", "-$depth"],
                    "0.125",
                )?;
            }
            Kind::Radiator => {
                self.box_z(
                    "Radiator panel",
                    ["$width", "$depth * 0.6", "$height"],
                    ["-$width / 2", "-$depth * 0.6"],
                    "0",
                )?;
                for i in 0..12 {
                    let x = format!("$width * {}", -0.46 + i as f64 * 0.08);
                    self.box_z(
                        "Radiator fin",
                        ["$width * 0.04", "$depth * 0.4", "$height * 0.94"],
                        [&x, "-$depth"],
                        "0.03",
                    )?;
                }
            }
            Kind::KitchenSink | Kind::Washbasin | Kind::Bathtub => {
                self.basin(if self.kind == Kind::Bathtub {
                    "Tub"
                } else {
                    "Basin"
                })?;
                if self.kind == Kind::KitchenSink {
                    self.box_z(
                        "Draining board",
                        ["$width * 0.35", "$depth * 0.84", "$height * 0.08"],
                        ["$width * 0.1", "-$depth * 0.42"],
                        "0.92",
                    )?;
                }
            }
            Kind::Toilet => {
                self.box_z(
                    "Toilet pedestal",
                    ["$width * 0.55", "$depth * 0.6", "$height * 0.43"],
                    ["-$width * 0.275", "-$depth * 0.4"],
                    "0",
                )?;
                for (x, name) in [
                    ("-$width / 2", "Seat left"),
                    ("$width * 0.38", "Seat right"),
                ] {
                    self.box_z(
                        name,
                        ["$width * 0.12", "$depth * 0.7", "$height * 0.08"],
                        [x, "-$depth / 2"],
                        "0.43",
                    )?;
                }
                for (y, name) in [
                    ("-$depth / 2", "Seat front"),
                    ("$depth * 0.12", "Seat rear"),
                ] {
                    self.box_z(
                        name,
                        ["$width * 0.76", "$depth * 0.08", "$height * 0.08"],
                        ["-$width * 0.38", y],
                        "0.43",
                    )?;
                }
                self.box_z(
                    "Toilet cistern",
                    ["$width * 0.9", "$depth * 0.3", "$height * 0.49"],
                    ["-$width * 0.45", "$depth * 0.2"],
                    "0.51",
                )?;
            }
            Kind::Shower => {
                self.box_z(
                    "Shower tray",
                    ["$width", "$depth", "$height * 0.025"],
                    ["-$width / 2", "-$depth / 2"],
                    "0",
                )?;
                for x in ["-$width / 2", "$width * 0.475"] {
                    for y in ["-$depth / 2", "$depth * 0.475"] {
                        self.box_z(
                            "Shower enclosure post",
                            ["$width * 0.025", "$depth * 0.025", "$height * 0.975"],
                            [x, y],
                            "0.025",
                        )?;
                    }
                }
                self.box_z(
                    "Shower rear rail",
                    ["$width * 0.95", "$depth * 0.025", "$height * 0.025"],
                    ["-$width * 0.475", "$depth * 0.475"],
                    "0.975",
                )?;
            }
            Kind::Cooktop => {
                self.box_z(
                    "Cooktop slab",
                    ["$width", "$depth", "$height * 0.6"],
                    ["-$width / 2", "-$depth / 2"],
                    "0",
                )?;
                self.burners("0.6", "$height * 0.4")?;
            }
            Kind::CookerOven
            | Kind::WashingMachine
            | Kind::Dryer
            | Kind::Refrigerator
            | Kind::Dishwasher => {
                let body_h = if self.kind == Kind::CookerOven {
                    "$height * 0.96"
                } else {
                    "$height"
                };
                self.box_z(
                    "Appliance case",
                    ["$width", "$depth * 0.98", body_h],
                    ["-$width / 2", CASE_FRONT],
                    "0",
                )?;
                self.box_z(
                    "Appliance control strip",
                    ["$width * 0.96", "$depth * 0.02", "$height * 0.08"],
                    ["-$width * 0.48", "-$depth / 2"],
                    "0.9",
                )?;
                self.open_appliance_door()?;
                if self.kind == Kind::CookerOven {
                    self.burners("0.96", "$height * 0.04")?;
                }
            }
        }
        Ok(())
    }

    fn open_appliance_door(&mut self) -> Result<(), CommandError> {
        if let Some(door) = DropDoor::for_kind(self.kind) {
            let width = format!("$width * {}", door.width_fraction);
            let left = format!("-$width * {}", door.width_fraction / 2.);
            let depth = format!("({}) + $depth * 0.02", door.reach);
            self.box_z(
                door.name,
                [&width, &depth, DROP_DOOR_THICKNESS],
                [&left, &door.outside_y()],
                door.bottom,
            )?;
            if self.kind == Kind::Dishwasher {
                for x in [
                    "-$width * 0.3",
                    "-$width * 0.1",
                    "$width * 0.1",
                    "$width * 0.3",
                ] {
                    let y = format!("({}) + $height * 0.13", door.outside_y());
                    let z = format!("({}) + ({DROP_DOOR_THICKNESS})", self.z(door.bottom));
                    self.box_at(
                        "Dishwasher rack rail",
                        ["$width * 0.02", "$height * 0.55", "$height * 0.01"],
                        [x, &y, &z],
                    )?;
                }
            }
        } else if self.kind == Kind::Refrigerator {
            let outside = format!("({DOOR_HINGE_FRONT}) - ({FRIDGE_DOOR_REACH})");
            let depth = format!("({FRIDGE_DOOR_REACH}) + $depth * 0.02");
            for (bottom, height) in [("0.03", "$height * 0.28"), ("0.33", "$height * 0.55")] {
                self.box_z(
                    "Open refrigerator door",
                    [FRIDGE_DOOR_THICKNESS, &depth, height],
                    [FRIDGE_HINGE, &outside],
                    bottom,
                )?;
            }
        } else {
            let z = self.z("0.5");
            let hinge = format!("-({DRUM_RADIUS})");
            let door_y = format!("({DOOR_HINGE_FRONT}) - ({DRUM_RADIUS})");
            self.cylinder(
                "Laundry drum",
                DRUM_RADIUS,
                "$depth * 0.02",
                ["0 mm", CASE_FRONT, &z],
                true,
            )?;
            self.box_z(
                "Laundry door hinge",
                [LAUNDRY_DOOR_THICKNESS, "$depth * 0.03", "$height * 0.1"],
                [&hinge, DOOR_HINGE_FRONT],
                "0.45",
            )?;
            self.cylinder_on(
                "Open circular laundry door",
                DRUM_RADIUS,
                LAUNDRY_DOOR_THICKNESS,
                [&hinge, &door_y, &z],
                [[0., 1., 0.], [0., 0., 1.]],
            )?;
        }
        Ok(())
    }
    fn burners(&mut self, z: &str, height: &str) -> Result<(), CommandError> {
        for x in ["-$width * 0.25", "$width * 0.25"] {
            for y in ["-$depth * 0.25", "$depth * 0.25"] {
                self.cylinder_z(
                    "Cooktop burner",
                    "$width * $depth / ($width + $depth) * 0.2",
                    height,
                    [x, y],
                    z,
                )?;
            }
        }
        Ok(())
    }
    fn plan(&mut self, name: &str, mark: bool) -> Result<EntityId, CommandError> {
        let (original, mut edits) = Source::create(Datum::Xy, name)?;
        let sketch = self.fresh();
        let plane = self.fresh();
        for edit in &mut edits {
            if let Mutation::Insert(entity) = edit {
                if entity.id == original {
                    entity.id = sketch;
                    if let EntityData::Sketch { plane: p, .. } = &mut entity.data {
                        *p = plane;
                    }
                } else {
                    entity.id = plane;
                }
            }
        }
        self.apply(edits)?;
        let mut source = Source::read(self.session.document(), sketch)?.0;
        let origin = self.fresh();
        source.sketch.points.push(Point {
            id: origin,
            position_mm: [0., 0.],
        });
        source.add_constraint(ConstraintKind::Fix { point: origin });
        source.sketch.constraints.last_mut().expect("fix").id = self.fresh();
        if mark {
            self.mark(&mut source, origin)?;
        } else if self.kind.preset().category == Category::Lifts {
            self.lift_plan(&mut source, origin)?;
        } else if self.kind.preset().category == Category::Furniture {
            self.furniture_plan(&mut source, origin)?;
        } else {
            let front = self.front();
            let back = if front == "-$depth" {
                "0 mm"
            } else {
                "$depth / 2"
            };
            self.rectangle(
                &mut source,
                origin,
                ["-$width / 2", front, "$width / 2", back],
            )?;
            match self.kind {
                Kind::KitchenSink | Kind::Washbasin | Kind::Bathtub => {
                    self.rectangle(
                        &mut source,
                        origin,
                        [
                            "-$width * 0.43",
                            "-$depth * 0.39",
                            if self.kind == Kind::KitchenSink {
                                "$width * 0.05"
                            } else {
                                "$width * 0.43"
                            },
                            "$depth * 0.39",
                        ],
                    )?;
                }
                Kind::Toilet => {
                    self.rectangle(
                        &mut source,
                        origin,
                        [
                            "-$width * 0.45",
                            "$depth * 0.2",
                            "$width * 0.45",
                            "$depth / 2",
                        ],
                    )?;
                    self.rectangle(
                        &mut source,
                        origin,
                        [
                            "-$width * 0.33",
                            "-$depth * 0.4",
                            "$width * 0.33",
                            "$depth * 0.1",
                        ],
                    )?;
                }
                Kind::Shower => {
                    self.line(
                        &mut source,
                        origin,
                        ["-$width / 2", "-$depth / 2"],
                        ["$width / 2", "$depth / 2"],
                    )?;
                    self.line(
                        &mut source,
                        origin,
                        ["-$width / 2", "$depth / 2"],
                        ["$width / 2", "-$depth / 2"],
                    )?;
                }
                Kind::Radiator => {
                    for i in 1..8 {
                        let x = format!("$width * {}", -0.5 + i as f64 / 8.);
                        self.line(&mut source, origin, [&x, "-$depth"], [&x, "0 mm"])?;
                    }
                }
                Kind::CookerOven | Kind::Cooktop => {
                    for x in ["-$width * 0.25", "$width * 0.25"] {
                        for y in ["-$depth * 0.25", "$depth * 0.25"] {
                            self.circle(
                                &mut source,
                                origin,
                                [x, y],
                                "$width * $depth / ($width + $depth) * 0.2",
                            )?;
                        }
                    }
                }
                _ => {}
            }
            self.open_appliance_plan(&mut source, origin)?;
        }
        let edits = source.replace(self.session.document(), sketch)?;
        self.apply(edits)?;
        Ok(sketch)
    }

    fn open_appliance_plan(
        &mut self,
        source: &mut Source,
        origin: EntityId,
    ) -> Result<(), DocumentError> {
        if let Some(door) = DropDoor::for_kind(self.kind) {
            let left = format!("-$width * {}", door.width_fraction / 2.);
            let right = format!("$width * {}", door.width_fraction / 2.);
            let outside = door.outside_y();
            self.rectangle(source, origin, [&left, &outside, &right, CASE_FRONT])?;
            if self.kind == Kind::Dishwasher {
                let rail_start = format!("({outside}) + $height * 0.13");
                let rail_end = format!("({rail_start}) + $height * 0.55");
                self.line(
                    source,
                    origin,
                    ["-$width * 0.36", &rail_end],
                    ["$width * 0.36", &rail_end],
                )?;
                for x in [
                    "-$width * 0.3",
                    "-$width * 0.1",
                    "$width * 0.1",
                    "$width * 0.3",
                ] {
                    self.line(source, origin, [x, &rail_start], [x, &rail_end])?;
                }
            }
        } else if matches!(self.kind, Kind::WashingMachine | Kind::Dryer) {
            let hinge = format!("-({DRUM_RADIUS})");
            let door_edge = format!("({hinge}) + ({LAUNDRY_DOOR_THICKNESS})");
            let outside = format!("({DOOR_HINGE_FRONT}) - ({DRUM_RADIUS}) * 2");
            self.rectangle(
                source,
                origin,
                [&hinge, &outside, &door_edge, DOOR_HINGE_FRONT],
            )?;
            self.circle(
                source,
                origin,
                ["0 mm", "0 mm"],
                "$width * $depth / ($width + $depth) * 0.6",
            )?;
            if self.kind == Kind::WashingMachine {
                self.circle(
                    source,
                    origin,
                    ["0 mm", "0 mm"],
                    "$width * $depth / ($width + $depth) * 0.43",
                )?;
            }
        } else if self.kind == Kind::Refrigerator {
            let outside = format!("({DOOR_HINGE_FRONT}) - ({FRIDGE_DOOR_REACH})");
            let edge = format!("({FRIDGE_HINGE}) + ({FRIDGE_DOOR_THICKNESS})");
            self.rectangle(source, origin, [FRIDGE_HINGE, &outside, &edge, CASE_FRONT])?;
            self.line(
                source,
                origin,
                ["-$width * 0.42", "$depth * 0.25"],
                ["$width * 0.42", "$depth * 0.25"],
            )?;
        }
        Ok(())
    }
    fn point(
        &mut self,
        s: &mut Source,
        origin: EntityId,
        xy: [&str; 2],
    ) -> Result<EntityId, DocumentError> {
        let id = self.fresh();
        let values = self.session.parameters();
        let x = self.dimension(xy[0])?;
        let y = self.dimension(xy[1])?;
        s.sketch.points.push(Point {
            id,
            position_mm: [
                x.value_in(Unit::Millimeter, Some(values))
                    .map_err(invalid)?,
                y.value_in(Unit::Millimeter, Some(values))
                    .map_err(invalid)?,
            ],
        });
        for (axis, dimension) in [(Axis::X, x), (Axis::Y, y)] {
            s.add_constraint(ConstraintKind::Distance {
                a: origin,
                b: id,
                axis,
                dimension,
            });
            s.sketch.constraints.last_mut().expect("coordinate").id = self.fresh();
        }
        Ok(id)
    }
    fn line(
        &mut self,
        s: &mut Source,
        origin: EntityId,
        a: [&str; 2],
        b: [&str; 2],
    ) -> Result<(), DocumentError> {
        let a = self.point(s, origin, a)?;
        let b = self.point(s, origin, b)?;
        s.sketch.curves.push(Curve {
            id: self.fresh(),
            construction: false,
            kind: CurveKind::Line { start: a, end: b },
        });
        Ok(())
    }
    fn rectangle(
        &mut self,
        s: &mut Source,
        origin: EntityId,
        r: [&str; 4],
    ) -> Result<(), DocumentError> {
        let mut points = vec![];
        for xy in [[r[0], r[1]], [r[2], r[1]], [r[2], r[3]], [r[0], r[3]]] {
            points.push(self.point(s, origin, xy)?);
        }
        for i in 0..4 {
            s.sketch.curves.push(Curve {
                id: self.fresh(),
                construction: false,
                kind: CurveKind::Line {
                    start: points[i],
                    end: points[(i + 1) % 4],
                },
            });
        }
        Ok(())
    }
    fn circle(
        &mut self,
        s: &mut Source,
        origin: EntityId,
        xy: [&str; 2],
        radius: &str,
    ) -> Result<(), DocumentError> {
        let center = self.point(s, origin, xy)?;
        let curve = self.fresh();
        let radius = self.dimension(radius)?;
        s.sketch.curves.push(Curve {
            id: curve,
            construction: false,
            kind: CurveKind::Circle {
                center,
                radius_mm: radius
                    .value_in(Unit::Millimeter, Some(self.session.parameters()))
                    .map_err(invalid)?,
            },
        });
        s.add_constraint(ConstraintKind::Radius {
            curve,
            dimension: radius,
        });
        s.sketch.constraints.last_mut().expect("radius").id = self.fresh();
        Ok(())
    }
    fn mark(&mut self, s: &mut Source, origin: EntityId) -> Result<(), DocumentError> {
        let code = match self.kind {
            Kind::PowerOutletTypeF => "F",
            Kind::DoublePowerOutletTypeF => "2F",
            Kind::TriplePowerOutletTypeF => "3F",
            Kind::DataOutletRj45 => "RJ",
            Kind::TvAntennaOutlet => "TV",
            Kind::Switch => "S",
            Kind::JunctionBox => "JB",
            Kind::CeilingLuminaire | Kind::WallLuminaire => "L",
            Kind::LampHolderE27 => "LH",
            _ => "",
        };
        if self.kind.preset().category == Category::ElectricalLighting {
            if matches!(self.kind, Kind::CeilingLuminaire | Kind::WallLuminaire) {
                self.circle(s, origin, ["0 mm", "0 mm"], "0.5 mm")?;
                self.line(s, origin, ["-0.35 mm", "-0.35 mm"], ["0.35 mm", "0.35 mm"])?;
                self.line(s, origin, ["-0.35 mm", "0.35 mm"], ["0.35 mm", "-0.35 mm"])?;
            } else if matches!(
                self.kind,
                Kind::PowerOutletTypeF
                    | Kind::DoublePowerOutletTypeF
                    | Kind::TriplePowerOutletTypeF
                    | Kind::LampHolderE27
            ) {
                self.circle(s, origin, ["0 mm", "0 mm"], "0.5 mm")?;
            } else {
                self.rectangle(s, origin, ["-0.5 mm", "-0.5 mm", "0.5 mm", "0.5 mm"])?;
            }
        }
        if !code.is_empty() && !matches!(self.kind, Kind::CeilingLuminaire | Kind::WallLuminaire) {
            s.sketch.texts.push(SketchText {
                id: self.fresh(),
                style: TextStyle {
                    path: None,
                    system_font: None,
                    text: code.into(),
                    font: TextFont::HackRegular,
                    height_mm: if self.kind.preset().category == Category::ElectricalLighting {
                        0.55
                    } else {
                        1.0
                    },
                    position_mm: [0., 0.],
                    anchor: TextAnchor::Center,
                    rotation_deg: 0.,
                    alignment: TextAlignment::Center,
                },
            });
        }
        Ok(())
    }
    fn finish(mut self) -> Result<SymbolDefinition, CommandError> {
        self.geometry()?;
        let mut root = AssemblyRequest::new(
            self.kind.preset().name,
            self.members.clone(),
            self.parts.clone(),
        );
        root.assembly = self.id(10);
        root.metadata = self.id(11);
        self.session.commit(
            model::prepare_assembly(&self.session, self.session.revision(), actor(), &root)?
                .prepared,
        )?;
        let footprint = self.plan("Physical equipment footprint", false)?;
        let has_mark = self.kind.preset().category == Category::ElectricalLighting;
        let mark = if has_mark {
            Some(self.plan("Generic equipment plan mark", true)?)
        } else {
            None
        };
        let preset = self.kind.preset();
        let template = Template {
            component: root.assembly,
            kind: self.kind,
            width_parameter: self.size[0],
            depth_parameter: self.size[1],
            height_parameter: self.size[2],
            footprint,
            mark,
            convention: PlanConvention::ToskCadGenericV1,
            power_connector: preset.power_connector,
            mark_paper_mm: mark.map(|_| 3.5),
            mount: preset.mount,
            supports_built_in: preset.supports_built_in,
            supports_standalone: preset.supports_standalone,
        };
        let metadata = self.id(12);
        self.apply(vec![Mutation::Insert(template.entity(metadata)?)])?;
        let mut author = SymbolAuthorRequest::new(
            preset.name,
            root.assembly,
            SymbolKind::Dynamic,
            self.size.to_vec(),
            Some(SymbolPlan::new(footprint)),
        );
        author.definition = self.id(13);
        author.symbol = self.id(14);
        if matches!(
            self.kind,
            Kind::CookerOven
                | Kind::WashingMachine
                | Kind::Dryer
                | Kind::Refrigerator
                | Kind::Dishwasher
        ) {
            author.revision = "2".into();
        }
        self.session.commit(
            symbols::prepare_author(&self.session, self.session.revision(), actor(), &author)?
                .prepared,
        )?;
        symbols::read_definition(self.session.document(), author.definition).map_err(Into::into)
    }
}
pub fn generic_definition(kind: Kind) -> Result<SymbolDefinition, CommandError> {
    Builder::new(kind)?.finish()
}
