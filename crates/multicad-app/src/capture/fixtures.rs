//! Small, real parametric sources for the manual. No saved user files are changed.
use super::*;
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Entity, EntityData},
    materials::{Grain, LibraryDefinition, ProfileShape, Stock, StockKind, prepare_library},
    model::{self, length},
    project_file::ProjectFile,
};

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}

pub fn wall() -> Result<ProjectFile, Error> {
    let mut session = Session::new(Document::new("Ground floor openings")?)?;
    let (level, prepared) = model::prepare_level(
        &session,
        0,
        actor(),
        "Ground",
        &model::LevelDefinition {
            elevation: length(0.),
            height: length(2800.),
            slab_thickness: length(180.),
        },
    )?;
    session.commit(prepared)?;
    let kind = model::NewType::new(
        "Wall 200",
        model::NewTypeKind::Wall(model::WallTypeDefinition {
            thickness: length(200.),
            height: length(2800.),
            justification: model::Justification::Center,
            material: None,
        }),
    );
    let wall = model::WallRequest::new(
        "Living room wall",
        model::WallDefinition {
            route: None,
            tilt_deg: 0.,
            stair_cut: None,
            automatic_slab: false,
            layer_placement: None,
            output: model::BodyOutput {
                body: EntityId::new(),
            },
            wall_type: kind.id,
            path: [[0., 0.], [5200., 0.]].map(|at| at.map(length)).to_vec(),
            closed: false,
            level: Some(level),
            base_z: length(0.),
            thickness: None,
            height: None,
            justification: None,
            openings: vec![],
            cutouts: vec![],
        },
    );
    let prepared = model::prepare_wall_change(
        &session,
        session.revision(),
        actor(),
        &[kind],
        &model::WallChange::Create(&wall),
    )?;
    session.commit(prepared.prepared)?;
    Ok(ProjectFile::new(session.document().clone())?)
}

pub fn boards(flush: bool) -> Result<ProjectFile, Error> {
    let mut s = Session::new(Document::new("Shelf corner")?)?;
    let birch = Entity::new(
        "Birch",
        EntityData::Material {
            density_kg_m3: None,
            color_rgba: [210, 180, 140, 255],
            section_hatch: None,
        },
    );
    let stock = |specification| {
        LibraryDefinition::Stock(Stock {
            material: birch.id,
            paneling: None,
            specification,
        })
    };
    let ply = stock(StockKind::Panel {
        thickness_mm: 18.,
        length_mm: 2500.,
        width_mm: 1250.,
        grain: Grain::AlongLength,
    })
    .entity(EntityId::new(), "Plywood 18")?;
    let bar = stock(StockKind::Profile {
        designation: "Birch batten".into(),
        length_mm: 2000.,
        width_mm: 40.,
        height_mm: 30.,
        wall_mm: None,
        shape: ProfileShape::Rectangular,
        section: None,
        corner_radius_mm: None,
        web_mm: None,
        standard_size: None,
        saw_kerf_mm: None,
    })
    .entity(EntityId::new(), "Birch 40 × 30")?;
    let stock = ply.id;
    s.commit(prepare_library(&s, 0, actor(), &[birch, ply, bar])?)?;
    for (name, plane, len) in [
        ("Shelf board", model::PanelPlane::Xy, 600.),
        ("Side panel", model::PanelPlane::Yz, 320.),
    ] {
        let request = model::PanelRequest::new(
            name,
            model::PanelDefinition {
                output: model::BodyOutput {
                    body: EntityId::new(),
                },
                source: model::PanelSource::Rectangle {
                    stock,
                    plane,
                    origin: [
                        if flush && plane == model::PanelPlane::Xy {
                            18.
                        } else {
                            0.
                        },
                        0.,
                        0.,
                    ]
                    .map(length),
                    length: length(len),
                    width: length(320.),
                },
                grain: model::GrainAxis::U,
                edges: Default::default(),
                oversize: None,
            },
        );
        let p = model::prepare_panel(&s, s.revision(), actor(), &request)?;
        s.commit(p.prepared)?;
    }
    Ok(ProjectFile::new(s.document().clone())?)
}

pub fn hardware() -> Result<Vec<LibraryEntry>, String> {
    [
        "bearing-open-608",
        "nut-din934-1987-m3",
        "screw-iso10642-2004-m3-l12",
    ]
    .into_iter()
    .map(|name| {
        let path = PathBuf::from(format!("library/{name}.tcd"));
        let card = project_file::card(
            &mut std::fs::File::open(&path).map_err(|e| e.to_string())?,
            Default::default(),
            &project_file::supported_capabilities(),
        )?;
        Ok(LibraryEntry {
            origin: multicad_ui::library::LibraryOrigin::Bundled,
            id: card.document,
            document: card.document,
            path,
            name: card.info.name,
            description: card.info.description,
            preview: card.info.preview,
            registered_unix_ms: 0,
            tags: vec![],
            symbol_definitions: card.symbol_definitions,
            mechanical_parts: card.mechanical_parts,
            problem: card.info_error,
        })
    })
    .collect()
}

/// Reuse the example's actual stock library without putting its finished model behind the preview.
pub fn stock_only(example: &str) -> Result<ProjectFile, Error> {
    let source = project_file::read(
        &mut std::fs::File::open(format!("examples/{example}.tcd"))?,
        Default::default(),
        &project_file::supported_capabilities(),
    )?
    .project;
    let mut entities = Vec::new();
    for entity in source.document.entities() {
        if matches!(entity.data, EntityData::Material { .. })
            || multicad_core::materials::read(entity)?
                .is_some_and(|value| !matches!(value, LibraryDefinition::PartProperties(_)))
        {
            entities.push(entity.clone());
        }
    }
    let mut session = Session::new(Document::new("Stock example")?)?;
    session.commit(prepare_library(&session, 0, actor(), &entities)?)?;
    Ok(ProjectFile::new(session.document().clone())?)
}

pub(super) fn roll() -> Result<ProjectFile, Error> {
    let mut session = Session::new(Document::new("Roll")?)?;
    let request = model::PrimitiveRequest::new(
        "Roll",
        model::PrimitiveParameters::Cylinder {
            radius: length(25.),
            height: length(60.),
            frame: Default::default(),
        },
    );
    let draft = model::prepare_primitive(&session, 0, actor(), &request)?;
    session.commit(draft.prepared)?;
    Ok(ProjectFile::new(session.document().clone())?)
}
