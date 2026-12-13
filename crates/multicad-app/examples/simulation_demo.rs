//! Generate the two standalone simulation examples into a new output directory.
//! cargo run --locked -p multicad-app --example simulation_demo -- OUTPUT
#[path = "support/example_materials.rs"]
#[allow(dead_code)]
mod materials;
#[path = "support/model_preview.rs"]
mod model_preview;
use multicad_core::{
    assembly_inspection::{OccurrencePair, SavedMotionStudy},
    commands::{Actor, Channel, Request, Session},
    document::{Document, EntityData, EntityId, Mutation},
    hierarchy::{self, Action, ContainerKind},
    model::{
        self, ComponentPlacementRequest, JointAnchor, JointCoordinate, JointKind, JointLimit,
        JointLimits, JointParameters, JointRequest, MotionDrive, MotionFollower, PrimitiveFrame,
        PrimitiveParameters, PrimitiveRequest, angle, length,
    },
    project_file::{self, ProjectFile, info::FileInfo},
    simulation::{self, ForceStudy},
};
use multicad_model::Compiler;
use std::path::Path;

type Error = Box<dyn std::error::Error>;

fn actor() -> Actor {
    Actor::local(Channel::CommandLine)
}

struct Demo {
    session: Session,
    parts: Vec<EntityId>,
}

impl Demo {
    fn new(name: &str) -> Result<Self, Error> {
        Ok(Self {
            session: Session::new(Document::new(name)?)?,
            parts: Vec::new(),
        })
    }
    fn part(&mut self, name: &str, shape: PrimitiveParameters) -> Result<EntityId, Error> {
        let r = PrimitiveRequest::new(name, shape);
        let s = &mut self.session;
        let p = model::prepare_primitive(s, s.revision(), actor(), &r)?;
        s.commit(p.prepared)?;
        self.parts.push(r.body);
        Ok(r.body)
    }
    fn block(&mut self, name: &str, origin: [f64; 3], size: [f64; 3]) -> Result<EntityId, Error> {
        self.part(
            name,
            PrimitiveParameters::Box {
                size: size.map(length),
                frame: PrimitiveFrame {
                    origin: origin.map(length),
                    ..Default::default()
                },
            },
        )
    }
    fn group(&mut self, name: &str, entries: Vec<EntityId>) -> Result<EntityId, Error> {
        let s = &mut self.session;
        let create = hierarchy::prepare(
            s,
            s.revision(),
            actor(),
            Action::Create {
                kind: ContainerKind::Group,
                name: name.into(),
                parent: None,
            },
        )?;
        let group = create.created.ok_or("Group not created")?;
        s.commit(create.prepared)?;
        let edit = hierarchy::prepare(
            s,
            s.revision(),
            actor(),
            Action::Move {
                entries,
                parent: Some(group),
                before: None,
            },
        )?;
        s.commit(edit.prepared)?;
        Ok(group)
    }
    fn finish(mut self, path: &Path, description: &str) -> Result<(), Error> {
        let s = &mut self.session;
        let model = Compiler::default().compile(s.document(), s.revision())?;
        let leaves = &model.snapshot().leaf_occurrences;
        // Both examples use each authored part exactly once. Never render or
        // weigh the unplaced source in addition to the moving occurrence.
        if leaves.len() != self.parts.len() {
            return Err("Each example part must have exactly one physical occurrence".into());
        }
        let solids = self
            .parts
            .iter()
            .map(|&part| {
                let (path, _) = leaves
                    .iter()
                    .find(|(_, leaf)| leaf.component == part)
                    .ok_or("Example part has no physical placement")?;
                Ok::<_, Error>((
                    part,
                    model.leaf_solid(path).ok_or("Missing physical solid")?,
                ))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let image = model_preview::render_preview(s.document(), solids)?;
        let info = FileInfo {
            name: s.document().name().into(),
            description: description.into(),
            preview: Some(multicad_ui::preview_capture::preview_from(&image)?),
            capture_on_save: true,
        };
        let edits = project_file::info::edits(s.document(), &info)?;
        s.apply(Request {
            expected_revision: s.revision(),
            actor: actor(),
            label: "Set example information".into(),
            edits,
        })?;
        let mut bytes = Vec::new();
        project_file::write(
            &ProjectFile::new(s.document().clone())?,
            &mut bytes,
            Default::default(),
        )?;
        std::fs::write(path, bytes)?;
        Ok(())
    }
}

fn bookcase(output: &Path) -> Result<(), Error> {
    let mut d = Demo::new("Bookcase with heavy books")?;
    let base = d.block("Plinth", [0.; 3], [1000., 320., 44.])?;
    let left = d.block("Left upright", [0., 0., 44.], [24., 320., 1056.])?;
    let right = d.block("Right upright", [976., 0., 44.], [24., 320., 1056.])?;
    let cap = d.block("Top", [0., 0., 1100.], [1000., 320., 24.])?;
    let mut timber = vec![base, left, right, cap];
    let mut contents = timber.clone();
    let mut books: [Vec<EntityId>; 4] = Default::default();
    let mut links = vec![(base, left), (base, right), (left, cap), (right, cap)];
    let mut rows = Vec::new();
    let mut adjustable = Vec::new();
    for (i, count) in [14, 11, 8].into_iter().enumerate() {
        let level = i + 1;
        let z = 70. + i as f64 * 345.;
        let shelf = d.block(&format!("Shelf {level}"), [24., 0., z], [952., 320., 19.])?;
        timber.push(shelf);
        links.extend([(left, shelf), (right, shelf)]);
        let mut members = vec![shelf];
        for j in 0..count {
            let width = 60.;
            let depth = 252. + (j % 3) as f64 * 8.;
            let height = 262. + ((j * 7 + i) % 5) as f64 * 10.;
            let x = 500. + (j as f64 - count as f64 * 0.5) * 64. + 2.;
            let book = d.block(
                &format!("Volume {level}.{}", j + 1),
                [x, 160. - depth / 2., z + 19.],
                [width, depth, height],
            )?;
            books[(j + i) % 4].push(book);
            if j == count / 2 {
                adjustable.push(book);
            }
            members.push(book);
        }
        // Each book's weight is carried by its own shelf. Grouped translations
        // avoid inferring adhesive joints or stiffness from the covers.
        let row = d.group(&format!("Loaded shelf {level}"), members)?;
        contents.push(row);
        rows.push(row);
    }
    let scope = d.group("Bookcase", contents)?;
    let s = &mut d.session;
    materials::assign_new(
        s,
        &timber,
        materials::material("Birch plywood", 670., [205, 164, 111, 255]),
    )?;
    for (volumes, (name, color)) in books.iter().zip([
        ("Clothbound atlas", [43, 112, 123, 255]),
        ("Reference volume", [173, 76, 51, 255]),
        ("Illustrated plates", [52, 76, 112, 255]),
        ("Archive volume", [202, 149, 60, 255]),
    ]) {
        materials::assign_new(s, volumes, materials::material(name, 1000., color))?;
    }
    let model = Compiler::default().compile(s.document(), s.revision())?;
    let info = model.assembly_evaluation();
    let path = |id| {
        info.leaves
            .iter()
            .find(|l| l.component == id)
            .map(|l| l.path.clone())
            .ok_or("Missing bookcase member")
    };
    let mut study = ForceStudy {
        scope: Some(scope),
        one_part: rows.into_iter().collect(),
        fixed: [path(base)?].into(),
        ..Default::default()
    };
    for (a, b) in links {
        study.rigid_links.push([path(a)?, path(b)?]);
    }
    for id in adjustable {
        study.inputs.insert(path(id)?, Default::default());
    }
    simulation::save_force_study(s, &info, &study, "Heavy books", None)?;
    d.finish(&output.join("heavy-books.tcd"),"Open Simulation → Forces and select Heavy books. Compare the three loaded shelves in Deformation or inspect the center of mass in Balance. Each row moves with its shelf. The plinth is fixed. Adjust the mass of one volume per row under Adjust forces. This example uses a 10,000 MPa reference modulus.")
}
struct Moving {
    instance: EntityId,
    driver: EntityId,
}

impl Demo {
    fn moving(
        &mut self,
        part: EntityId,
        parent: Option<EntityId>,
        pivot: [f64; 3],
        kind: JointKind,
        limits: JointLimits,
    ) -> Result<Moving, Error> {
        let s = &mut self.session;
        let mut placement = ComponentPlacementRequest::new(part, Default::default());
        placement.name = s.document().get(part).ok_or("Missing source")?.name.clone();
        let p = model::prepare_place_component(s, s.revision(), actor(), &placement)?;
        s.commit(p.prepared)?;
        // Both anchors are in the as-drawn coordinate system. The revolute
        // normal points toward the viewer (-Y), the slider normal along X.
        let (u, v) = if kind == JointKind::Slider {
            ([0., 1., 0.], [0., 0., 1.])
        } else {
            ([1., 0., 0.], [0., 0., 1.])
        };
        let frame = JointAnchor::Frame {
            frame: Box::new(PrimitiveFrame {
                origin: pivot.map(length),
                u,
                v,
            }),
        };
        let r = JointRequest::new(
            placement.instance,
            JointParameters {
                kind,
                parent,
                moving: frame.clone(),
                target: frame,
                limits,
                ..Default::default()
            },
            vec![],
        );
        let p = model::prepare_joint(s, s.revision(), actor(), &r)?;
        s.commit(p.prepared)?;
        Ok(Moving {
            instance: placement.instance,
            driver: r.driver,
        })
    }
    fn pin(&mut self, name: &str, x: f64, parent: Option<EntityId>) -> Result<EntityId, Error> {
        let p = self.part(
            name,
            PrimitiveParameters::Cylinder {
                radius: length(5.),
                height: length(27.),
                frame: PrimitiveFrame {
                    origin: [x, -2., 95.].map(length),
                    u: [1., 0., 0.],
                    v: [0., 0., 1.],
                },
            },
        )?;
        if parent.is_some() {
            self.moving(p, parent, [0.; 3], JointKind::Fixed, Default::default())?;
        }
        Ok(p)
    }
    fn mechanism(
        &mut self,
        group: &str,
        mut stationary: Vec<EntityId>,
        name: &str,
        moving: Vec<EntityId>,
    ) -> Result<(), Error> {
        let s = &mut self.session;
        let members = moving.iter().map(|part| {
            s.document().entities()
                .find(|e| matches!(e.data, EntityData::Instance { component, .. } if component == *part))
                .map(|e| e.id)
                .ok_or("Missing mechanism placement")
        }).collect::<Result<Vec<_>, _>>()?;
        let assembly = model::AssemblyRequest::new(name, members, moving);
        let prepared = model::prepare_assembly(s, s.revision(), actor(), &assembly)?;
        s.commit(prepared.prepared)?;

        // Keep each definition beside its same-name member so the model tree
        // exposes one row with the editable part history.
        let organize = hierarchy::prepare(
            s,
            s.revision(),
            actor(),
            Action::Move {
                entries: assembly.definition_parts,
                parent: Some(assembly.assembly),
                before: None,
            },
        )?;
        s.commit(organize.prepared)?;
        let mut placement = ComponentPlacementRequest::new(assembly.assembly, Default::default());
        placement.name = name.into();
        let prepared = model::prepare_place_component(s, s.revision(), actor(), &placement)?;
        s.commit(prepared.prepared)?;
        stationary.extend([assembly.assembly, placement.instance]);
        self.group(group, stationary)?;
        Ok(())
    }

    fn study(
        &mut self,
        name: &str,
        driver: &Moving,
        reference: EntityId,
        followers: Vec<MotionFollower>,
    ) -> Result<(), Error> {
        let s = &mut self.session;
        let leaves = model::transfer_occurrence_catalog(s.document())?;
        let path = |id| {
            leaves
                .iter()
                .find(|l| l.path.root == id || l.path.members.contains(&id))
                .map(|l| l.path.clone())
                .ok_or("Missing demonstration part")
        };
        let (coordinate, start, end, step) = if model::read_joint(s.document(), driver.driver)?
            .0
            .parameters
            .kind
            == JointKind::Slider
        {
            (JointCoordinate::Z, length(0.), length(240.), length(60.))
        } else {
            (
                JointCoordinate::Rotation,
                angle(0.),
                angle(180.),
                angle(30.),
            )
        };
        let study = SavedMotionStudy {
            pairs: vec![OccurrencePair {
                a: path(driver.instance)?,
                b: path(reference)?,
            }],
            joint: driver.driver,
            coordinate,
            start,
            end,
            step,
            followers,
            contact_tolerance_mm: 1e-6,
            required_clearance_mm: 0.,
        };
        study.query(s)?.validate_motion(s.document())?;
        s.apply(Request {
            expected_revision: s.revision(),
            actor: actor(),
            label: name.into(),
            edits: vec![Mutation::Insert(study.entity(EntityId::new(), name)?)],
        })?;
        Ok(())
    }
}

fn translation(min: f64, max: f64) -> JointLimits {
    JointLimits {
        translation: [
            None,
            None,
            Some(JointLimit {
                min: length(min),
                max: length(max),
            }),
        ],
        rotation: None,
    }
}
fn rotation(min: f64, max: f64) -> JointLimits {
    JointLimits {
        rotation: Some(JointLimit {
            min: angle(min),
            max: angle(max),
        }),
        ..Default::default()
    }
}

fn mechanisms(output: &Path) -> Result<(), Error> {
    let mut d = Demo::new("Linked motion mechanisms")?;
    let plate = d.block("Mounting plate", [-78., 0., 8.], [360., 12., 246.])?;
    let guide = d.block("Slide guide", [58., -10., 72.], [208., 10., 46.])?;
    let crank = d.block("Crank arm", [-10., -16., 85.], [70., 12., 20.])?;
    let slide = d.block("Piston", [177., -16., 80.], [46., 6., 30.])?;
    let rod = d.block("Connecting rod", [42., -24., 87.], [166., 8., 16.])?;
    let arm = d.moving(
        crank,
        None,
        [0., 0., 95.],
        JointKind::Revolute,
        rotation(0., 180.),
    )?;
    let piston = d.moving(
        slide,
        None,
        [0.; 3],
        JointKind::Slider,
        translation(-100., 0.),
    )?;
    let link = d.moving(
        rod,
        Some(piston.instance),
        [200., 0., 95.],
        JointKind::Revolute,
        rotation(-20., 20.),
    )?;
    let pins = [
        d.pin("Pivot", 0., None)?,
        d.pin("Crank pin", 50., Some(arm.instance))?,
        d.pin("Piston pin", 200., Some(piston.instance))?,
    ];
    let track = d.block("Stationary rail", [-50., -7., 180.], [292., 7., 57.])?;
    let middle = d.block("Middle rail", [-46., -14., 189.], [284., 7., 39.])?;
    let inner = d.block("Inner rail", [-42., -21., 198.], [276., 7., 21.])?;
    let mid = d.moving(
        middle,
        None,
        [0.; 3],
        JointKind::Slider,
        translation(0., 120.),
    )?;
    let tip = d.moving(
        inner,
        None,
        [0.; 3],
        JointKind::Slider,
        translation(0., 240.),
    )?;
    materials::assign_new(
        &mut d.session,
        &[plate],
        materials::material("Backing", 2700., [55, 81, 104, 255]),
    )?;
    materials::hardware_steel(&mut d.session, &[guide, track, rod])?;
    materials::assign_new(
        &mut d.session,
        &[middle, slide],
        materials::material("Blue anodized aluminum", 2700., [35, 153, 176, 255]),
    )?;
    materials::assign_new(
        &mut d.session,
        &[inner, crank],
        materials::material("Orange anodized aluminum", 2700., [227, 133, 44, 255]),
    )?;
    materials::assign_new(
        &mut d.session,
        &pins,
        materials::material("Brass", 8500., [212, 182, 89, 255]),
    )?;
    d.mechanism(
        "Three-stage rail",
        vec![track],
        "Moving rails",
        vec![middle, inner],
    )?;
    d.mechanism(
        "Crank and slider",
        vec![guide, pins[0]],
        "Crank linkage",
        vec![crank, slide, rod, pins[1], pins[2]],
    )?;
    d.study(
        "Telescopic rail",
        &tip,
        track,
        vec![MotionFollower {
            joint: mid.driver,
            coordinate: JointCoordinate::Z,
            offset: 0.,
            drive: MotionDrive::Ratio { ratio: 0.5 },
        }],
    )?;
    d.study(
        "Crank and slider",
        &arm,
        piston.instance,
        vec![
            MotionFollower {
                joint: piston.driver,
                coordinate: JointCoordinate::Z,
                offset: 0.,
                drive: MotionDrive::CrankSlider {
                    radius_mm: 50.,
                    rod_mm: 150.,
                    reversed: true,
                },
            },
            MotionFollower {
                joint: link.driver,
                coordinate: JointCoordinate::Rotation,
                offset: 0.,
                drive: MotionDrive::CrankRod {
                    radius_mm: 50.,
                    rod_mm: 150.,
                    reversed: true,
                },
            },
        ],
    )?;
    d.finish(&output.join("linked-motion.tcd"),"Open Simulation → Motion → Studies. In Telescopic rail, move the orange rail 240 mm and watch the blue middle rail move 120 mm. In Crank and slider, rotate the 50 mm crank from 0° to 180°. A 150 mm rod constrains the piston to 100 mm of travel. Pins are schematic.")
}

fn main() -> Result<(), Error> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("Supply a new output directory")?;
    let output = Path::new(&path);
    std::fs::create_dir(output)?;
    bookcase(output)?;
    mechanisms(output)
}
