//! Suspended finishes hosted by the inner faces of a closed wall loop.
use super::*;
use crate::model::{ceiling_rooms, room_slab};

pub const CEILING_TYPE: &str = "architecture.ceiling";
pub const CEILING_CAPABILITY: &str = "architecture.ceiling.1";
pub const CEILING_PANEL_MM: f64 = 12.;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CeilingDefinition {
    pub output: BodyOutput,
    pub level: EntityId,
    pub walls: Vec<EntityId>,
    /// None means above the finished floor. Otherwise measure down from this slab.
    pub upper_slab: Option<EntityId>,
    pub distance: Dimension,
    pub grid: Option<CeilingGrid>,
    pub recess: Option<CeilingRecess>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CeilingGrid {
    pub size: [Dimension; 2],
    pub offset: [Dimension; 2],
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CeilingRecess {
    pub width: Dimension,
    pub depth: Dimension,
}
#[derive(Clone, Debug)]
pub struct ResolvedCeiling {
    pub room: Vec<[f64; 2]>,
    pub field: Vec<[f64; 2]>,
    pub underside_mm: f64,
    pub recess_mm: f64,
    pub grid: Option<[[f64; 2]; 2]>,
}

fn slab_above(
    doc: &Document,
    params: &EvaluatedParameters,
    id: EntityId,
    room: &[[f64; 2]],
    floor: f64,
) -> Option<f64> {
    if !matches!(
        doc.get(id)?.data,
        EntityData::Feature {
            suppressed: false,
            ..
        }
    ) {
        return None;
    }
    let slab = read_slab(doc, id).ok()?;
    if slab.kind != SlabKind::Slab {
        return None;
    }
    let resolved = resolve_slab(doc, params, &slab).ok()?;
    let covers = room.iter().all(|&p| {
        point_in_polygon(p, &resolved.outline) || distance_to_boundary(p, &resolved.outline) < 1e-4
    });
    (resolved.bottom_mm > floor && covers).then_some(resolved.bottom_mm)
}
/// Return the closest real overhead floor, without inferring one from a wall height.
pub fn ceiling_upper_slab(
    doc: &Document,
    params: &EvaluatedParameters,
    level: EntityId,
    room: &[[f64; 2]],
) -> Option<EntityId> {
    let z = resolve_level(doc, params, level).ok()?.elevation_mm;
    slabs(doc)
        .filter_map(|s| Some((s.id, slab_above(doc, params, s.id, room, z)?)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}
impl CeilingDefinition {
    fn inputs(&self) -> Result<Vec<Link>, DocumentError> {
        if self.walls.is_empty()
            || self.walls.len() > MAX_SLAB_POINTS
            || self.walls.windows(2).any(|w| w[0] >= w[1])
        {
            return Err(invalid("Choose one closed room for the ceiling"));
        }
        let mut dims = vec![&self.distance];
        if let Some(g) = &self.grid {
            dims.extend(&g.size);
            dims.extend(&g.offset);
        }
        if let Some(r) = &self.recess {
            dims.extend([&r.width, &r.depth]);
        }
        check_all(&dims)?;
        let mut links = parameter_links(dims);
        links.push(Link::new(self.level, "level"));
        links.extend(
            self.walls
                .iter()
                .map(|&id| Link::new(id, format!("room_wall/{id}"))),
        );
        if let Some(slab) = self.upper_slab {
            links.push(Link::new(slab, "upper_slab"));
        }
        Ok(links)
    }
    pub fn resolve(
        &self,
        doc: &Document,
        params: &EvaluatedParameters,
    ) -> Result<ResolvedCeiling, DocumentError> {
        self.inputs()?;
        let mm = |d| number(d, Unit::Millimeter, params);
        let floor = resolve_level(doc, params, self.level)?.elevation_mm;
        let room = ceiling_rooms(doc, params, self.level)
            .remove(&self.walls)
            .ok_or_else(|| {
                invalid("Close the room boundary or choose another room for the ceiling")
            })?;
        validate_slab_outline(&room)?;
        let distance = mm(&self.distance)?;
        let upper = self
            .upper_slab
            .map(|id| {
                slab_above(doc, params, id, &room, floor)
                    .ok_or_else(|| invalid("No slab above this room. Use Height above floor."))
            })
            .transpose()?;
        let underside_mm = upper.map_or(floor + distance, |z| z - distance);
        let (field, recess_mm) = if let Some(r) = &self.recess {
            let width = mm(&r.width)?;
            let depth = mm(&r.depth)?;
            if width <= 0.001 || depth <= 0.001 {
                return Err(invalid("Recess width and depth must be positive"));
            }
            let field = room_slab::inset(&room, width)
                .filter(|points| {
                    inside_outline(&room, points) && validate_slab_outline(points).is_ok()
                })
                .ok_or_else(|| invalid("Reduce the recess width to fit all room corners"))?;
            (field, depth)
        } else {
            (room.clone(), 0.)
        };
        if underside_mm <= floor
            || upper.is_some_and(|z| underside_mm + recess_mm + CEILING_PANEL_MM > z)
        {
            return Err(invalid(
                "Leave space above the floor and below the slab for the 12 mm ceiling and recess",
            ));
        }
        let grid = if let Some(g) = &self.grid {
            let size = [mm(&g.size[0])?, mm(&g.size[1])?];
            if size.iter().any(|&v| v <= 2.) {
                return Err(invalid("Tile dimensions must exceed the 2 mm joint"));
            }
            Some([size, [mm(&g.offset[0])?, mm(&g.offset[1])?]])
        } else {
            None
        };
        Ok(ResolvedCeiling {
            room,
            field,
            underside_mm,
            recess_mm,
            grid,
        })
    }
}

pub fn read_ceiling(doc: &Document, id: EntityId) -> Result<CeilingDefinition, DocumentError> {
    let (ceiling, links): (CeilingDefinition, _) = feature(doc, id, CEILING_TYPE)?;
    check_links(&links, &ceiling.inputs()?)?;
    check_output(doc, id, ceiling.output.body)?;
    read_level(doc, ceiling.level)?;
    Ok(ceiling)
}

pub fn prepare_ceiling(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    existing: Option<EntityId>,
    name: &str,
    ceiling: &CeilingDefinition,
) -> Result<ModelPrepared, CommandError> {
    ceiling.resolve(session.document(), session.parameters())?;
    let inputs = ceiling.inputs()?;
    let body = ceiling.output.body;
    let definition = definition(CEILING_TYPE, ceiling)?;
    if let Some(feature) = existing {
        if read_ceiling(session.document(), feature)?.output != ceiling.output {
            return Err(error("A ceiling edit keeps the original Part"));
        }
        edit(
            session,
            expected_revision,
            actor,
            "Edit ceiling",
            feature,
            definition,
            inputs,
            body,
            vec![],
        )
    } else {
        create(
            session,
            expected_revision,
            actor,
            "Create ceiling",
            ArchitectureRequest {
                feature: EntityId::new(),
                body,
                name: name.into(),
                definition,
                inputs,
                material: None,
            },
            vec![],
        )
    }
}
