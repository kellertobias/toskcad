//! Bounded inspection and typed edits of the canonical hierarchy.
use super::*;
use multicad_core::{
    commands::Session,
    document::Document,
    hierarchy::{self, Action, ContainerKind},
};
use std::collections::BTreeMap;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct List {
    parent: Option<String>,
    kind: Option<Kind>,
    offset: Option<usize>,
    limit: Option<usize>,
}

#[derive(Deserialize, JsonSchema, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Group,
    Level,
    Assembly,
    Part,
    Instance,
}

pub(super) fn list(host: &dyn Host, _: &Request, args: List) -> ToolResult {
    let parent = args.parent.as_deref().map(id).transpose()?;
    with(host, move |target| {
        let session = target.session();
        let doc = session.document();
        let tree = hierarchy::Index::new(doc).map_err(|e| ToolError::invalid(e.to_string()))?;
        let limit = args.limit.unwrap_or(100).clamp(1, 500);
        let offset = args.offset.unwrap_or_default();
        let mut entries = Vec::new();
        let mut total = 0;
        for entity in doc.entities().filter(|e| model::is_submodel(e)) {
            let kind = match &entity.data {
                EntityData::Group {} => Kind::Group,
                EntityData::Assembly { .. } => Kind::Assembly,
                EntityData::Part { .. } => Kind::Part,
                EntityData::Instance { .. } => Kind::Instance,
                _ => Kind::Level,
            };
            if args.kind.as_ref().is_some_and(|k| k != &kind) {
                continue;
            }
            let owner = tree
                .parent(entity.id)
                .map_err(|e| ToolError::invalid(e.to_string()))?;
            if parent.is_some() && parent != owner {
                continue;
            }
            total += 1;
            if total <= offset || entries.len() >= limit {
                continue;
            }
            let mut item = json!({"id":entity.id,"name":entity.name,"kind":kind,"parent":owner});
            match &entity.data {
                EntityData::Instance { component, .. } => item["component"] = json!(component),
                EntityData::Part { features, .. } => item["features"] = json!(features),
                EntityData::Assembly { instances } => item["members"] = json!(instances),
                _ => {}
            }
            entries.push(item);
        }
        Ok(json!({"revision":session.revision(),"submodels":entries,"total":total,"offset":offset}))
    })?
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Focus {
    submodel: String,
    offset: Option<usize>,
    limit: Option<usize>,
}

fn inspect(
    doc: &Document,
    revision: u64,
    focus: EntityId,
    call: &Request,
    offset: usize,
    limit: usize,
) -> ToolResult {
    let (result, stats) = call.finish(
        Compiler {
            omit_display: true,
            ..Default::default()
        }
        .evaluate_submodel(
            doc,
            revision,
            focus,
            call.backend,
            Some(&|| call.cancelled()),
        ),
    )?;
    let leaves = &result.snapshot().leaf_occurrences;
    let mut counts = BTreeMap::new();
    for leaf in leaves.values() {
        counts
            .entry(leaf.producer)
            .or_insert((leaf.component, 0usize))
            .1 += 1;
    }
    let features: Vec<_> = counts
        .iter()
        .skip(offset)
        .take(limit)
        .map(|(key, (component, count))| {
            json!({
                "feature": key,
                "part": component,
                "name": doc.get(*key).map(|e| &e.name),
                "occurrences": count
            })
        })
        .collect();
    Ok(json!({
        "revision": revision, "submodel": focus, "leaves": leaves.len(),
        "features": features, "total_producers": counts.len(),
        "evaluated": stats.evaluated.len(), "reused": stats.reused.len(),
        "uncacheable": stats.uncacheable.len(),
        "composed": stats.composition_evaluated.len(),
        "placements_reused": stats.composition_reused.len()
    }))
}

pub(super) fn evaluate(host: &dyn Host, call: &Request, args: Focus) -> ToolResult {
    let (doc, rev, _) = snapshot(host)?;
    inspect(
        &doc,
        rev,
        id(&args.submodel)?,
        call,
        args.offset.unwrap_or_default(),
        args.limit.unwrap_or(100).clamp(1, 500),
    )
}

fn dimensions(session: &Session, q: &[Quantity; 3]) -> Result<[Dimension; 3], ToolError> {
    let length = |i: usize| {
        q[i].dimension(session.document(), session.parameters())
            .map(|v| v.0)
    };
    Ok([length(0)?, length(1)?, length(2)?])
}
fn ids(values: &[String]) -> Result<Vec<EntityId>, ToolError> {
    values.iter().map(|s| id(s)).collect()
}

struct Change {
    prepared: Prepared,
    focus: EntityId,
    geometry: bool,
}
fn change(
    host: &dyn Host,
    call: &Request,
    revision: u64,
    build: impl FnOnce(&Session, Actor) -> Result<Change, ToolError> + Send + 'static,
) -> ToolResult {
    let actor = call.actor.clone();
    let Change {
        prepared,
        focus,
        geometry,
    } = with(host, move |target| {
        revision_guard(target, revision)?;
        build(target.session(), actor)
    })??;
    let mut out = if geometry {
        inspect(prepared.document(), revision, focus, call, 0, 50)?
    } else {
        json!({"submodel":focus})
    };
    let owned = call.clone();
    out["revision"] = json!(with(host, move |target| commit(target, &owned, prepared))??);
    Ok(out)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Create {
    expected_revision: u64,
    name: String,
    definition: Definition,
}
#[derive(Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Definition {
    Group {
        parent: Option<String>,
    },
    Box {
        size: [Quantity; 3],
    },
    Assembly {
        members: Vec<String>,
        #[serde(default)]
        definition_parts: Vec<String>,
    },
}
pub(super) fn create(host: &dyn Host, call: &Request, args: Create) -> ToolResult {
    let rev = args.expected_revision;
    change(host, call, rev, move |s, a| {
        Ok(match args.definition {
            Definition::Group { parent } => {
                let p = hierarchy::prepare(
                    s,
                    rev,
                    a,
                    Action::Create {
                        kind: ContainerKind::Group,
                        name: args.name,
                        parent: parent.as_deref().map(id).transpose()?,
                    },
                )?;
                Change {
                    prepared: p.prepared,
                    focus: p
                        .created
                        .ok_or_else(|| ToolError::invalid("Missing group"))?,
                    geometry: false,
                }
            }
            Definition::Box { size } => {
                let r = model::PrimitiveRequest::new(
                    args.name,
                    model::PrimitiveParameters::Box {
                        size: dimensions(s, &size)?,
                        frame: Default::default(),
                    },
                );
                Change {
                    prepared: model::prepare_primitive(s, rev, a, &r)?.prepared,
                    focus: r.body,
                    geometry: true,
                }
            }
            Definition::Assembly {
                members,
                definition_parts,
            } => {
                let r =
                    model::AssemblyRequest::new(args.name, ids(&members)?, ids(&definition_parts)?);
                Change {
                    prepared: model::prepare_assembly(s, rev, a, &r)?.prepared,
                    focus: r.assembly,
                    geometry: true,
                }
            }
        })
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    expected_revision: u64,
    submodel: String,
    change: EditKind,
}
#[derive(Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum EditKind {
    Rename {
        name: String,
    },
    MoveHere {
        entries: Vec<String>,
    },
    Assembly {
        members: Vec<String>,
        definition_parts: Vec<String>,
    },
    Box {
        feature: String,
        size: [Quantity; 3],
    },
    Slab {
        feature: String,
        thickness: Quantity,
    },
}
pub(super) fn edit(host: &dyn Host, call: &Request, args: Edit) -> ToolResult {
    let rev = args.expected_revision;
    let focus = id(&args.submodel)?;
    change(host, call, rev, move |s, a| {
        let doc = s.document();
        let source = doc
            .get(focus)
            .filter(|e| model::is_submodel(e))
            .ok_or_else(|| ToolError::invalid("Unknown sub-model"))?;
        let check = |feature: &str| {
            let f = id(feature)?;
            if !matches!(&source.data, EntityData::Part{features,..} if features.contains(&f)) {
                return Err(ToolError::invalid("Select the part that owns this feature"));
            }
            Ok(f)
        };
        let (prepared, geometry) = match args.change {
            EditKind::Rename { name } => (
                hierarchy::prepare(s, rev, a, Action::Rename { id: focus, name })?.prepared,
                false,
            ),
            EditKind::MoveHere { entries } => {
                if !matches!(source.data, EntityData::Group {}) {
                    return Err(ToolError::invalid("Choose a destination group"));
                }
                (
                    hierarchy::prepare(
                        s,
                        rev,
                        a,
                        Action::Move {
                            entries: ids(&entries)?,
                            parent: Some(focus),
                            before: None,
                        },
                    )?
                    .prepared,
                    false,
                )
            }
            EditKind::Assembly {
                members,
                definition_parts,
            } => {
                let mut r = model::AssemblyRequest::existing(doc, focus)?;
                r.members = ids(&members)?;
                r.definition_parts = ids(&definition_parts)?;
                (model::prepare_assembly_edit(s, rev, a, &r)?.prepared, true)
            }
            EditKind::Box { feature, size } => {
                let f = check(&feature)?;
                let mut p = model::read_primitive(doc, f)?.parameters;
                let model::PrimitiveParameters::Box { size: old, .. } = &mut p else {
                    return Err(ToolError::invalid("Choose a box feature"));
                };
                *old = dimensions(s, &size)?;
                (
                    model::prepare_primitive_edit(s, rev, a, f, &p)?.prepared,
                    true,
                )
            }
            EditKind::Slab { feature, thickness } => {
                let f = check(&feature)?;
                let mut slab = model::read_slab(doc, f)?;
                slab.thickness = Some(thickness.dimension(doc, s.parameters())?.0);
                (
                    model::prepare_slab_edit(s, rev, a, f, &slab)?.prepared,
                    true,
                )
            }
        };
        Ok(Change {
            prepared,
            focus,
            geometry,
        })
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Place {
    expected_revision: u64,
    submodel: String,
    /// False creates a placement. True moves an existing instance by this delta.
    #[serde(default)]
    move_existing: bool,
    name: Option<String>,
    translation: Option<[Quantity; 3]>,
    pivot: Option<[Quantity; 3]>,
    axis: Option<[f64; 3]>,
    angle: Option<Quantity>,
}
pub(super) fn place(host: &dyn Host, call: &Request, args: Place) -> ToolResult {
    let rev = args.expected_revision;
    let focus = id(&args.submodel)?;
    change(host, call, rev, move |s, a| {
        let mut t = model::NumericTransform::default();
        if let Some(q) = args.translation {
            t.translation = dimensions(s, &q)?;
        }
        if let Some(q) = args.pivot {
            t.pivot = dimensions(s, &q)?;
        }
        if let Some(v) = args.axis {
            t.axis = v;
        }
        if let Some(q) = args.angle {
            t.angle = q.angle_dimension(s.document(), "rotation")?;
        }
        if args.move_existing {
            if args.name.is_some() {
                return Err(ToolError::invalid("Rename separately when moving"));
            }
            let r = model::InstanceMoveRequest::new(focus, t);
            Ok(Change {
                prepared: model::prepare_instance_moves(s, rev, a, &[r])?.prepared,
                focus,
                geometry: true,
            })
        } else {
            let mut r = model::ComponentPlacementRequest::new(focus, t);
            if let Some(name) = args.name {
                r.name = name;
            }
            Ok(Change {
                prepared: model::prepare_place_component(s, rev, a, &r)?.prepared,
                focus: r.instance,
                geometry: true,
            })
        }
    })
}
