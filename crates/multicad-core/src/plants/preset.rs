//! Generic editable context geometry, with an independently authored linked plan.
use super::*;
use crate::{
    commands::{Actor, Channel, CommandError, Request, Session},
    constraint_sketch::{Axis, ConstraintKind, Curve, CurveKind, Dimension, Point, source::Source},
    document::{Mutation, Placement},
    model::{self, AssemblyRequest, PrimitiveFrame, PrimitiveParameters, PrimitiveRequest},
    parameters::BoundExpression,
    sketch::Datum,
    sketch_regions::{BoundaryIntent, RegionIntent},
};
fn actor() -> Actor {
    Actor::local(Channel::Mcp)
}
fn apply(session: &mut Session, edits: Vec<Mutation>) -> Result<(), CommandError> {
    session.apply(Request {
        expected_revision: session.revision(),
        actor: actor(),
        label: "Author generic plant".into(),
        edits,
    })?;
    Ok(())
}
fn dimension(document: &Document, text: &str) -> Result<Dimension, DocumentError> {
    Ok(Dimension::Expression {
        expression: BoundExpression::bind(document, text, "mm", None)
            .map_err(|e| invalid(e.to_string()))?,
    })
}
mod plan;

fn colored_part(
    session: &mut Session,
    part: EntityId,
    material: EntityId,
) -> Result<(), CommandError> {
    let mut entity = session
        .document()
        .get(part)
        .expect("prepared plant Part")
        .clone();
    let EntityData::Part {
        material: appearance,
        ..
    } = &mut entity.data
    else {
        unreachable!("plant geometry produces a Part");
    };
    *appearance = Some(material);
    apply(session, vec![Mutation::Replace(entity)])
}

fn material(id: EntityId, name: &str, color_rgba: [u8; 4]) -> Entity {
    let mut entity = Entity::new(
        name,
        EntityData::Material {
            density_kg_m3: None,
            color_rgba,
            section_hatch: None,
        },
    );
    entity.id = id;
    entity
}

/// An authored meridian revolves into an exact native foliage mass. Every
/// station is dimensioned in the same XZ profile; width and height do not
/// depend on mesh scaling or independent stand-in model dimensions.
fn foliage(
    session: &mut Session,
    kind: PlantKind,
    id: impl Fn(u32) -> EntityId,
) -> Result<EntityId, CommandError> {
    let (label, height, spread, clearance, radii, base_z) = match kind {
        PlantKind::Tree => (
            "Tree crown",
            6000.,
            4000.,
            2400.,
            [0.09, 0.48, 0.72, 0.9, 0.98, 1., 0.93, 0.79, 0.6, 0.37, 0.08],
            "$crown_clearance",
        ),
        PlantKind::Shrub => (
            "Shrub foliage",
            800.,
            1000.,
            0.,
            [
                0.54, 0.83, 0.97, 1., 0.96, 0.89, 0.78, 0.64, 0.48, 0.29, 0.09,
            ],
            "0 mm",
        ),
    };
    let stations = [
        0., 0.045, 0.11, 0.19, 0.28, 0.39, 0.51, 0.64, 0.77, 0.90, 1.,
    ];
    let (original, mut edits) = Source::create(Datum::Xz, &format!("{label} meridian"))?;
    let profile = id(11100);
    for edit in &mut edits {
        if let Mutation::Insert(entity) = edit {
            if entity.id == original {
                entity.id = profile;
                if let EntityData::Sketch { plane, .. } = &mut entity.data {
                    *plane = id(11101);
                }
            } else {
                entity.id = id(11101);
            }
        }
    }
    apply(session, edits)?;
    let document = session.document();
    let mut source = Source::read(document, profile)?.0;
    let reference = id(11102);
    source.sketch.points.push(Point {
        id: reference,
        position_mm: [0., -100.],
    });
    source.add_constraint(ConstraintKind::Fix { point: reference });
    source
        .sketch
        .constraints
        .last_mut()
        .expect("fixed reference")
        .id = id(11103);

    let positions = std::iter::once((0., 0.))
        .chain(radii.into_iter().zip(stations))
        .chain(std::iter::once((0., 1.)));
    let mut points = Vec::new();
    for (index, (ratio, station)) in positions.enumerate() {
        let offset = index as u32 * 4;
        let point = id(1110 + offset);
        source.sketch.points.push(Point {
            id: point,
            position_mm: [
                0.5 * spread * ratio,
                clearance + (height - clearance) * station,
            ],
        });
        let radial = if ratio == 0. {
            model::length(0.)
        } else {
            dimension(document, &format!("=$spread * {}", ratio / 2.))?
        };
        let axial = dimension(
            document,
            &format!("=100 mm + ({base_z}) + ($height - ({base_z})) * {station}"),
        )?;
        for (in_axis, measured, ordinal) in [(Axis::X, radial, 1), (Axis::Y, axial, 2)] {
            source.add_constraint(ConstraintKind::Distance {
                a: reference,
                b: point,
                axis: in_axis,
                dimension: measured,
            });
            source
                .sketch
                .constraints
                .last_mut()
                .expect("meridian dimension")
                .id = id(1110 + offset + ordinal);
        }
        points.push(point);
    }
    for (index, (&start, &end)) in points.iter().zip(points.iter().cycle().skip(1)).enumerate() {
        source.sketch.curves.push(Curve {
            id: id(1180 + index as u32),
            construction: false,
            kind: CurveKind::Line { start, end },
        });
    }
    let region = RegionIntent {
        outer: BoundaryIntent {
            curves: source.sketch.curves.iter().map(|curve| curve.id).collect(),
        },
        holes: Default::default(),
    };
    let mut request = model::RevolveRequest::new(profile, vec![region], Default::default());
    let output = &mut request.outputs[0];
    output.name = label.into();
    output.feature = id(13);
    output.body = id(14);
    let edits = source.replace(document, profile)?;
    apply(session, edits)?;
    session
        .commit(model::prepare_revolve(session, session.revision(), actor(), &request)?.prepared)?;
    Ok(request.outputs[0].body)
}

/// Creates a self-contained symbol source. No botanical or supplier dimensions
/// are inferred: these are explicitly generic planned-size defaults.
pub fn generic_definition(kind: PlantKind) -> Result<symbols::SymbolDefinition, CommandError> {
    let name = match kind {
        PlantKind::Tree => "Generic tree",
        PlantKind::Shrub => "Generic shrub",
    };
    let id = |role: u32| {
        EntityId::parse(&format!(
            "cad20200-0000-4000-8000-{:012x}",
            role + if kind == PlantKind::Tree {
                0x1000
            } else {
                0x2000
            }
        ))
        .expect("fixed plant identity")
    };
    let mut wire =
        serde_json::to_value(Document::new(name)?).map_err(|e| invalid(e.to_string()))?;
    wire["id"] = serde_json::to_value(id(1)).expect("identity serialization");
    let document = serde_json::from_value(wire).map_err(|e| invalid(e.to_string()))?;
    let mut session = Session::new(document)?;
    let mut parameter = |role: u32, name: &str, value: &str| -> Result<EntityId, CommandError> {
        let mut entity = Entity::new(
            name,
            EntityData::Parameter {
                expression: value.into(),
                unit: "mm".into(),
                exposed: true,
                inputs: vec![],
            },
        );
        entity.id = id(role);
        apply(&mut session, vec![Mutation::Insert(entity)])?;
        Ok(id(role))
    };
    let height = parameter(
        2,
        "height",
        if kind == PlantKind::Tree {
            "6000"
        } else {
            "800"
        },
    )?;
    let spread = parameter(
        3,
        "spread",
        if kind == PlantKind::Tree {
            "4000"
        } else {
            "1000"
        },
    )?;
    let tree_parameters = if kind == PlantKind::Tree {
        Some(PlantTreeParameters {
            trunk_diameter: parameter(6, "trunk_diameter", "300")?,
            crown_clearance: parameter(7, "crown_clearance", "=$height * 0.4")?,
            root_diameter: parameter(8, "root_diameter", "4800")?,
            root_depth: parameter(9, "root_depth", "850")?,
        })
    } else {
        None
    };
    let bark = id(4);
    let leaves = id(5);
    let (foliage_name, foliage_color) = match kind {
        PlantKind::Tree => ("Tree leaves", [65, 123, 63, 255]),
        PlantKind::Shrub => ("Shrub leaves", [87, 136, 55, 255]),
    };
    let mut materials = vec![Mutation::Insert(material(
        leaves,
        foliage_name,
        foliage_color,
    ))];
    if kind == PlantKind::Tree {
        materials.push(Mutation::Insert(material(
            bark,
            "Tree bark",
            [120, 84, 55, 255],
        )));
    }
    apply(&mut session, materials)?;
    let mut members = vec![];
    let mut parts = vec![];
    let mut add_part =
        |session: &mut Session, part, occurrence, appearance| -> Result<(), CommandError> {
            colored_part(session, part, appearance)?;
            let name = &session.document().get(part).expect("plant Part").name;
            let mut instance = Entity::new(
                name,
                EntityData::Instance {
                    component: part,
                    placement: Placement::default(),
                    placement_source: None,
                },
            );
            instance.id = occurrence;
            members.push(instance.id);
            parts.push(part);
            apply(session, vec![Mutation::Insert(instance)])
        };
    if kind == PlantKind::Tree {
        let d = |text| dimension(session.document(), text);
        let mut request = PrimitiveRequest::new(
            "Tree trunk",
            PrimitiveParameters::Cylinder {
                radius: d("=$trunk_diameter / 2")?,
                height: d("=$crown_clearance + ($height - $crown_clearance) * 0.3")?,
                frame: PrimitiveFrame::default(),
            },
        );
        request.feature = id(10);
        request.body = id(11);
        session.commit(
            model::prepare_primitive(&session, session.revision(), actor(), &request)?.prepared,
        )?;
        add_part(&mut session, request.body, id(12), bark)?;
    }
    let foliage = foliage(&mut session, kind, id)?;
    add_part(&mut session, foliage, id(15), leaves)?;
    let mut assembly = AssemblyRequest::new(name, members, parts);
    assembly.assembly = id(20);
    assembly.metadata = id(21);
    session.commit(
        model::prepare_assembly(&session, session.revision(), actor(), &assembly)?.prepared,
    )?;
    let (original_plan, mut edits) = Source::create(Datum::Xy, "Canopy footprint")?;
    let plan = id(30);
    for edit in &mut edits {
        if let Mutation::Insert(entity) = edit {
            if entity.id == original_plan {
                entity.id = plan;
                if let EntityData::Sketch { plane, .. } = &mut entity.data {
                    *plane = id(31);
                }
            } else {
                entity.id = id(31);
            }
        }
    }
    apply(&mut session, edits)?;
    let mut source = Source::read(session.document(), plan)?.0;
    plan::draw(&session, &mut source, &id, kind, spread)?;
    let edits = source.replace(session.document(), plan)?;
    apply(&mut session, edits)?;
    let template = PlantTemplate {
        component: assembly.assembly,
        kind,
        height_parameter: height,
        spread_parameter: spread,
        plan,
        tree_parameters,
    };
    apply(
        &mut session,
        vec![Mutation::Insert(template.entity(id(50))?)],
    )?;
    let mut request = symbols::SymbolAuthorRequest::new(
        name,
        assembly.assembly,
        symbols::SymbolKind::Dynamic,
        [height, spread]
            .into_iter()
            .chain(
                tree_parameters
                    .into_iter()
                    .flat_map(PlantTreeParameters::fields)
                    .map(|(id, _)| id),
            )
            .collect(),
        Some(symbols::SymbolPlan::new(plan)),
    );
    request.definition = id(60);
    request.symbol = id(61);
    request.revision = "2".into();
    session.commit(
        symbols::prepare_author(&session, session.revision(), actor(), &request)?.prepared,
    )?;
    symbols::read_definition(session.document(), request.definition).map_err(Into::into)
}
