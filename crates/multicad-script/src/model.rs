//! Persist the program beside ordinary sketch and extrusion entities. Only
//! explicit preparation runs the program, never document loading or rebuild.
use super::{MAX_SOURCE, Script, runtime};
use multicad_core::{
    commands::{Actor, Prepared, Request, Session},
    constraint_sketch::{
        Constraint, ConstraintKind, Curve, CurveKind, Point, Shape, ShapeKind, Sketch,
        source::Source,
    },
    document::{Definition, Document, Entity, EntityData, EntityId, Link, Mutation},
    model::{
        self, BodyOutput, Extent, ExtrudeDefinition, ExtrudeParameters, Operation, ProfileSource,
        Termination,
    },
    project_file::ContentHash,
    sketch::Datum,
    sketch_regions,
};
use serde::{Deserialize, Serialize};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const TYPE: &str = "script.generator";
const EDITED: &str =
    "Generated geometry was edited manually. Create a new generator to keep those edits.";

#[derive(Clone, Debug, PartialEq)]
pub struct Generator {
    pub id: EntityId,
    pub script: Script,
    pub sketch: EntityId,
    pub feature: EntityId,
    pub body: EntityId,
}

#[derive(Clone, Debug)]
pub struct Preview {
    pub prepared: Prepared,
    pub generator: Generator,
    pub messages: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    script: Script,
    fingerprint: ContentHash,
}

// Output identities belong to the generator, never to an arbitrary target
// named by a script or supplied in imported extension metadata.
fn owned(id: EntityId, role: &str) -> EntityId {
    let hash = ContentHash::of(format!("{TYPE}/1/{id}/{role}").as_bytes());
    EntityId::from_uuid_bits(u128::from_be_bytes(hash.0[..16].try_into().unwrap()))
}

impl Generator {
    fn new(id: EntityId, script: Script) -> Self {
        Self {
            id,
            script,
            sketch: owned(id, "sketch"),
            feature: owned(id, "feature"),
            body: owned(id, "body"),
        }
    }

    fn links(&self) -> Vec<Link> {
        vec![
            Link::new(self.sketch, "sketch"),
            Link::new(self.feature, "feature"),
            Link::new(self.body, "body"),
        ]
    }

    fn read(entity: &Entity) -> Option<(Self, ContentHash)> {
        let EntityData::Extension { definition, inputs } = &entity.data else {
            return None;
        };
        if definition.type_id != TYPE || definition.schema_version != 1 {
            return None;
        }
        let record: Record = serde_json::from_value(definition.data.clone()).ok()?;
        if record.script.source.len() > MAX_SOURCE
            || record.script.inputs.len() > 32
            || record.script.inputs.iter().any(|(name, value)| {
                name.trim().is_empty()
                    || name.len() > 64
                    || name.chars().any(char::is_control)
                    || !value.is_finite()
            })
        {
            return None;
        }
        let generator = Self::new(entity.id, record.script);
        (*inputs == generator.links()).then_some((generator, record.fingerprint))
    }

    fn check_outputs(&self, document: &Document, expected: ContentHash) -> Result<(), String> {
        let data = |id| document.get(id).map(|e| &e.data).ok_or(EDITED);
        let plane_id = owned(self.id, "plane");
        let plane = data(plane_id)?;
        let sketch = data(self.sketch)?;
        let feature = data(self.feature)?;
        let EntityData::Part { features, .. } = data(self.body)? else {
            return Err(EDITED.into());
        };
        // Later operations may extend the Part. Its first producer and the
        // source geometry we would replace must still be the originals.
        if features.first() != Some(&self.feature)
            || !matches!(sketch, EntityData::Sketch { plane, .. } if *plane == plane_id)
            || fingerprint(plane, sketch, feature)? != expected
        {
            return Err(EDITED.into());
        }
        let source = model::read_extrude(document, self.feature).map_err(|_| EDITED)?;
        if source.output.body != self.body
            || source.profile.sketch_id() != Some(self.sketch)
            || source.operation != Operation::NewBody
        {
            return Err(EDITED.into());
        }
        Ok(())
    }
}

fn fingerprint(
    plane: &EntityData,
    sketch: &EntityData,
    feature: &EntityData,
) -> Result<ContentHash, String> {
    serde_json::to_vec(&(plane, sketch, feature))
        .map(|bytes| ContentHash::of(&bytes))
        .map_err(|e| e.to_string())
}

pub fn generators(document: &Document) -> Vec<Generator> {
    document
        .entities()
        .filter_map(|e| Generator::read(e).map(|(generator, _)| generator))
        .collect()
}

fn profile(id: EntityId, [w, h]: [f64; 2], holes: &[([f64; 2], f64)]) -> Source {
    let mut sketch = Sketch::default();
    let corners = [[0., 0.], [w, 0.], [w, h], [0., h]];
    let points = [0, 1, 2, 3].map(|i| owned(id, &format!("corner/{i}")));
    let sides = [0, 1, 2, 3].map(|i| owned(id, &format!("edge/{i}")));
    for (i, position_mm) in corners.into_iter().enumerate() {
        sketch.points.push(Point {
            id: points[i],
            position_mm,
        });
        let line = sides[i];
        sketch.curves.push(Curve {
            id: line,
            construction: false,
            kind: CurveKind::Line {
                start: points[i],
                end: points[(i + 1) % 4],
            },
        });
        sketch.constraints.push(Constraint {
            id: owned(id, &format!("axis/{i}")),
            reference: false,
            kind: if i % 2 == 0 {
                ConstraintKind::Horizontal { line }
            } else {
                ConstraintKind::Vertical { line }
            },
        });
    }
    sketch.shapes.push(Shape {
        id: owned(id, "rectangle"),
        kind: ShapeKind::Rectangle,
        name: "Plate".into(),
        curves: sides.to_vec(),
        modifies: None,
        helpers: vec![],
    });
    // The runtime emits rows in increasing Y. Adding a column must not
    // reassign a previous row's hole references to a different row.
    let mut row = 0;
    let mut column = 0;
    for (i, &(position_mm, radius_mm)) in holes.iter().enumerate() {
        if i > 0 && holes[i - 1].0[1] != position_mm[1] {
            row += 1;
            column = 0;
        }
        let hole = owned(id, &format!("hole/{row}/{column}"));
        let center = owned(hole, "center");
        sketch.points.push(Point {
            id: center,
            position_mm,
        });
        sketch.curves.push(Curve {
            id: hole,
            construction: false,
            kind: CurveKind::Circle { center, radius_mm },
        });
        sketch.shapes.push(Shape {
            id: owned(hole, "shape"),
            kind: ShapeKind::Circle,
            name: format!("Hole {}.{}", row + 1, column + 1),
            curves: vec![hole],
            modifies: None,
            helpers: vec![],
        });
        column += 1;
    }
    Source {
        u: Datum::Xy.frame().u,
        sketch,
    }
}

pub fn prepare(
    session: &Session,
    actor: Actor,
    id: Option<EntityId>,
    script: Script,
    cancel: Arc<AtomicBool>,
) -> Result<Preview, String> {
    prepare_named(session, actor, id, script, cancel, None)
}

/// The extension entity owns the name. Its stable ID still owns every generated reference.
pub fn prepare_named(
    session: &Session,
    actor: Actor,
    id: Option<EntityId>,
    mut script: Script,
    cancel: Arc<AtomicBool>,
    name: Option<&str>,
) -> Result<Preview, String> {
    let name = name.map(str::trim);
    if name.is_some_and(|n| n.is_empty() || n.len() > 128 || n.chars().any(char::is_control)) {
        return Err("Enter a script name of up to 128 bytes".into());
    }
    let document = session.document();
    if let Some(id) = id {
        let (old, hash) = document
            .get(id)
            .and_then(Generator::read)
            .ok_or("Missing or invalid generator record or output links")?;
        old.check_outputs(document, hash)?;
    }
    let plan = runtime::run(&script, cancel.clone())?;
    script.inputs = plan.inputs;
    let generator = Generator::new(id.unwrap_or_default(), script);
    let plane_id = owned(generator.id, "plane");
    let plane = EntityData::Plane {
        origin_mm: [0.; 3],
        normal: Datum::Xy.frame().n,
        anchor: None,
    };
    let source = profile(
        generator.id,
        plan.size.ok_or("Missing rectangle")?,
        &plan.holes,
    );
    let sketch = EntityData::Sketch {
        plane: plane_id,
        definition: source.definition().map_err(|e| e.to_string())?,
        inputs: vec![],
    };
    let extraction = sketch_regions::extract(&source);
    let region = extraction
        .regions
        .iter()
        .find(|region| region.outer.edges.len() == 4 && region.holes.len() == plan.holes.len())
        .filter(|_| extraction.diagnostics.is_empty())
        .ok_or("The rectangle and holes do not form one valid plate profile")?
        .intent();
    let extrusion = ExtrudeDefinition {
        profile: ProfileSource {
            sketch: generator.sketch,
            region,
        }
        .into(),
        output: BodyOutput {
            body: generator.body,
        },
        parameters: ExtrudeParameters {
            extent: Extent::OneSided {
                end: Termination::Distance {
                    distance: model::length(plan.thickness.ok_or("Missing thickness")?),
                },
            },
            ..Default::default()
        },
        operation: Operation::NewBody,
        targets: vec![],
        keep_tools: false,
    };
    let feature = EntityData::Feature {
        definition: extrusion.definition().map_err(|e| e.to_string())?,
        inputs: extrusion.inputs(&[]).map_err(|e| e.to_string())?,
        suppressed: false,
    };
    let record = Record {
        script: generator.script.clone(),
        fingerprint: fingerprint(&plane, &sketch, &feature)?,
    };
    let extension = EntityData::Extension {
        definition: Definition {
            type_id: TYPE.into(),
            schema_version: 1,
            data: serde_json::to_value(record).map_err(|e| e.to_string())?,
        },
        inputs: generator.links(),
    };
    let mut edits = Vec::new();
    if id.is_none() {
        let body = EntityData::Part {
            features: vec![generator.feature],
            material: None,
            tags: Default::default(),
        };
        edits.push(insert(plane_id, "Plate datum", plane));
        edits.push(insert(generator.body, "Generated plate", body));
    }
    for (target, default_name, data) in [
        (generator.sketch, "Plate profile", sketch),
        (generator.feature, "Plate extrusion", feature),
        (generator.id, "Plate generator", extension),
    ] {
        edits.push(if id.is_some() {
            let mut existing = document.get(target).ok_or(EDITED)?.clone();
            if target == generator.id
                && let Some(n) = name
            {
                existing.name = n.to_owned();
            }
            existing.data = data;
            Mutation::Replace(existing)
        } else {
            let label = if target == generator.id {
                name.unwrap_or(default_name)
            } else {
                default_name
            };
            insert(target, label, data)
        });
    }
    let prepared = session
        .prepare_scoped(Request {
            expected_revision: session.revision(),
            actor,
            label: if id.is_some() {
                "Regenerate scripted plate"
            } else {
                "Generate scripted plate"
            }
            .into(),
            edits,
        })
        .map_err(|e| e.to_string())?;
    if cancel.load(Ordering::Relaxed) {
        return Err("Generator cancelled".into());
    }
    Ok(Preview {
        prepared,
        generator,
        messages: plan.messages,
    })
}

fn insert(id: EntityId, name: &str, data: EntityData) -> Mutation {
    Mutation::Insert(Entity {
        id,
        name: name.into(),
        data,
        description: String::new(),
    })
}
