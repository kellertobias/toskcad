//! Generate Linden House and its checked drawing set. See docs/architecture/demo-projects.md.
mod attic;
mod building;
mod canopy;
mod furniture;
#[path = "../support/example_hierarchy.rs"]
#[allow(dead_code)]
mod hierarchy;
mod interior;
#[path = "../support/native_preview.rs"]
mod native_preview;
mod sheets;
mod site;

use multicad_core::{
    commands::{Actor, Channel, Request, Session},
    document::{Document, Entity, EntityData, EntityId as Id, Placement},
    materials::{self, Assignment},
    model::{
        self, BodyOutput, PrimitiveFrame, PrimitiveParameters, PrimitiveRequest, angle, length,
    },
    project_file::{self, ProjectFile, info::FileInfo},
};
use multicad_model::Compiler;
use std::{fs, path::Path};
type Error = Box<dyn std::error::Error>;
type Result<T = ()> = std::result::Result<T, Error>;
const TITLE: &str = "Linden House and Workshop";
const LEVELS: [(&str, f64); 3] = [
    ("Basement", -2000.),
    ("Ground floor", 1000.),
    ("Upper floor", 4000.),
];
fn actor() -> Actor {
    Actor::local(Channel::CommandLine)
}
fn output() -> BodyOutput {
    BodyOutput { body: Id::new() }
}

fn paint(s: &mut Session, ids: &[Id], material: Id) -> Result {
    s.commit(materials::prepare_assignment(
        s,
        s.revision(),
        actor(),
        ids,
        &Assignment {
            material: Some(material),
            stock: None,
            appearance: None,
            hatch: None,
        },
    )?)?;
    Ok(())
}

#[derive(Default)]
struct Floor {
    structure: Vec<Id>,
    plan: Vec<Id>,
    trim: Vec<Id>,
}
struct House {
    s: Session,
    colors: std::collections::BTreeMap<&'static str, Id>,
    levels: [Id; 3],
    floors: [Floor; 3],
    site: Vec<Id>,
    attic_level: Id,
    attic_parts: Vec<Id>,
    roof: Vec<Id>,
    entrance: Vec<Id>,
}
impl House {
    fn palette(title: &str) -> Result<(Document, std::collections::BTreeMap<&'static str, Id>)> {
        let mut doc = Document::new(title)?;
        let mut colors = std::collections::BTreeMap::new();
        for (name, [r, g, b], density) in [
            ("Lime render", [242, 232, 210], 1600.),
            ("Concrete", [150, 147, 136], 2400.),
            ("Slate", [57, 72, 86], 2700.),
            ("Oak", [178, 113, 62], 700.),
            ("Spruce", [209, 157, 101], 450.),
            ("Roof deck", [190, 140, 80], 540.),
            ("Standing seam steel", [65, 87, 100], 7850.),
            ("Glazing", [76, 127, 148], 2500.),
            ("Porcelain", [236, 240, 238], 2200.),
            ("Zinc", [91, 107, 111], 7100.),
            ("Asphalt", [76, 82, 86], 2300.),
            ("Lawn", [117, 153, 95], 1250.),
            ("Sandstone", [211, 193, 158], 2200.),
            ("Teal", [39, 108, 116], 350.),
            ("Linen", [222, 210, 182], 300.),
        ] {
            let material = Entity::new(
                name,
                EntityData::Material {
                    density_kg_m3: Some(density),
                    color_rgba: [r, g, b, 255],
                    section_hatch: None,
                },
            );
            colors.insert(name, material.id);
            doc.insert(material)?;
        }
        Ok((doc, colors))
    }
    fn new() -> Result<Self> {
        let (doc, colors) = Self::palette(TITLE)?;
        let mut s = Session::new(doc)?;
        let mut levels = [Id::nil(); 3];
        for (i, (name, z)) in LEVELS.into_iter().enumerate() {
            let (id, edit) = model::prepare_level(
                &s,
                s.revision(),
                actor(),
                name,
                &model::LevelDefinition {
                    elevation: length(z),
                    height: length(3000.),
                    slab_thickness: length(300.),
                },
            )?;
            s.commit(edit)?;
            levels[i] = id;
        }
        let (attic_level, attic) = model::prepare_level(
            &s,
            s.revision(),
            actor(),
            "Attic",
            &model::LevelDefinition {
                elevation: length(7000.),
                height: length(2800.),
                slab_thickness: length(26.),
            },
        )?;
        s.commit(attic)?;
        Ok(Self {
            s,
            attic_level,
            attic_parts: vec![],
            colors,
            levels,
            floors: Default::default(),
            site: vec![],
            roof: vec![],
            entrance: vec![],
        })
    }

    // Supplement native architectural features with editable trim and furniture.
    fn block(&mut self, name: &str, origin: [f64; 3], size: [f64; 3], finish: &str) -> Result<Id> {
        let request = PrimitiveRequest::new(
            name,
            PrimitiveParameters::Box {
                size: size.map(length),
                frame: PrimitiveFrame {
                    origin: origin.map(length),
                    ..Default::default()
                },
            },
        );
        let s = &mut self.s;
        s.commit(model::prepare_primitive(s, s.revision(), actor(), &request)?.prepared)?;
        paint(s, &[request.body], self.colors[finish])?;
        Ok(request.body)
    }
    fn organize(&mut self) -> Result {
        hierarchy::group(&mut self.s, None, "Linden Street", self.site.clone())?;
        hierarchy::group(&mut self.s, None, "Entrance", self.entrance.clone())?;
        for (i, f) in self.floors.iter().enumerate() {
            let parent = Some(hierarchy::container(
                &mut self.s,
                None,
                LEVELS[i].0,
                multicad_core::hierarchy::ContainerKind::Group,
            )?);
            hierarchy::group(&mut self.s, parent, "Structure", f.structure.clone())?;
            hierarchy::group(&mut self.s, parent, "Windows and doors", f.trim.clone())?;
            hierarchy::group(&mut self.s, parent, "Furnishings", f.plan.clone())?;
        }
        // Expose the frame without hiding each seam and sheet individually.
        for (name, members) in [("Attic", &self.attic_parts), ("Hipped roof", &self.roof)] {
            let parent = hierarchy::container(
                &mut self.s,
                None,
                name,
                multicad_core::hierarchy::ContainerKind::Group,
            )?;
            let mut groups = std::collections::BTreeMap::<_, Vec<Id>>::new();
            for &id in members {
                let part = &self.s.document().get(id).ok_or("Missing attic part")?.name;
                let group = if part.starts_with("Loft ladder") {
                    "Ladder"
                } else if part.starts_with("Loft lining") {
                    "Ceiling"
                } else if part.starts_with("Attic ") {
                    "Floor and joists"
                } else if part.ends_with("Base") {
                    "Decking"
                } else if part.ends_with("Covering")
                    || part.contains("Standing seam")
                    || part.ends_with("cap")
                {
                    "Metal covering"
                } else if part.ends_with("fascia") || part.ends_with("Soffit") {
                    "Fascia and soffit"
                } else {
                    "Timber frame"
                };
                groups.entry(group).or_default().push(id);
            }
            for (name, ids) in groups {
                hierarchy::group(&mut self.s, Some(parent), name, ids)?;
            }
        }
        Ok(())
    }
}

fn save(mut s: Session, dir: &Path, cover: Option<&String>) -> Result {
    let preview = if let Some(path) = cover {
        let mut reader =
            png::Decoder::new(std::io::BufReader::new(fs::File::open(path)?)).read_info()?;
        let mut buf = vec![0; reader.output_buffer_size().ok_or("Invalid cover size")?];
        let frame = reader.next_frame(&mut buf)?;
        let size = [frame.width as usize, frame.height as usize];
        use multicad_ui::egui::ColorImage;
        let image = match frame.color_type {
            png::ColorType::Rgba => ColorImage::from_rgba_unmultiplied(size, &buf),
            png::ColorType::Rgb => ColorImage::from_rgb(size, &buf),
            _ => return Err("Use an RGB or RGBA cover".into()),
        };
        Some(multicad_ui::preview_capture::preview_from(&image)?)
    } else {
        let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/house.tcd");
        let old = multicad_model::project_references::open_project(&shipped)?;
        project_file::info::read(&old)?.preview
    };
    let description = "Explore a two-storey home and its basement workshop. Choose Cellar plan for the welded bench and cabinet. Related examples open the editable furniture. In Model try \
        ‘cutaway use Living rooms’ or ‘cutaway use Bath and bedrooms’. The basement rises 700 mm \
        above grade, then a 300 mm slab carries the entrance floor. Open Drawings for the plans \
        and sections, or Render for the street, garden, bathroom and attic cameras. In Architecture, \
        drag the cut height down to explore the timber roof. Concept study only. \
        In Simulation → Forces open Entrance canopy. The fixed concrete header carries four independent steel brackets. \
        Adjust forces on panels 1–4 (90, 120, 165, 240 N down and 25 N outward each, gravity off). \
        Connections compares each DIN 571 screw and assumed DuoPower plug against the library value for dry C20/25. \
        The 180 mm contact arm is assumed. No sharing between panels, screw bending or header anchorage check. This is not a safety assessment.";
    let edits = project_file::info::edits(
        s.document(),
        &FileInfo {
            name: TITLE.into(),
            description: description.into(),
            preview,
            capture_on_save: true,
        },
    )?;
    s.commit(s.prepare(Request {
        expected_revision: s.revision(),
        actor: actor(),
        label: "Example information".into(),
        edits,
    })?)?;
    let path = dir.join("house.tcd");
    project_file::write(
        &ProjectFile::new(s.document().clone())?,
        &mut fs::File::create_new(&path)?,
        Default::default(),
    )?;
    println!("Reopening {}", path.display());
    let doc = project_file::read(
        &mut fs::File::open(&path)?,
        Default::default(),
        &project_file::supported_capabilities(),
    )?
    .project
    .document;
    let model = Compiler::default().compile(&doc, 0)?;
    if !model.snapshot().references.for_model(&doc)?.all_resolved() {
        return Err("Unresolved references".into());
    }
    sheets::export(&doc, &model, dir)
}
fn main() -> Result {
    let mut args = std::env::args().skip(1).collect::<Vec<_>>();
    let reuse_furniture = args.last().is_some_and(|s| s == "--reuse-furniture");
    if reuse_furniture {
        args.pop();
    }
    let dir = Path::new(
        args.first()
            .ok_or("Usage: house_demo OUTPUT_DIRECTORY [COVER.png] [--reuse-furniture]")?,
    );
    fs::create_dir_all(dir)?;
    let mut house = House::new()?;
    house.structure()?;
    house.landscape()?;
    house.furnish()?;
    furniture::install(&mut house, dir, reuse_furniture)?;
    house.organize()?;
    house.canopy()?;
    house.views()?;
    save(house.s, dir, args.get(1))
}
