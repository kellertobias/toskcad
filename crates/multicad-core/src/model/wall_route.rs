//! Canonical straight and curved wall routes, shared by authoring and native evaluation.
use super::{MAX_WALL_POINTS, source::invalid};
use crate::{
    document::{Document, DocumentError, EntityData, EntityId},
    sketch::{Frame, Geometry},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const JOIN_TOLERANCE_MM: f64 = 1e-5;

/// The exact route comes from either the Wall tool or selected sketch curves.
/// Drawn curves are expressed in world X/Y millimeters. Selected curve IDs are
/// resolved from their sketch each time the wall rebuilds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case", deny_unknown_fields)]
pub enum WallRoute {
    Drawn {
        curves: Vec<Geometry>,
    },
    Sketch {
        sketch: EntityId,
        curves: Vec<EntityId>,
    },
}

/// An ordered route in the coordinate system supplied to [`resolve_wall_route`].
/// The result preserves the first selected curve's direction; a full circle
/// runs counterclockwise in the supplied plane.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedWallRoute {
    pub curves: Vec<Geometry>,
    pub closed: bool,
}

impl WallRoute {
    pub(super) fn validate(&self) -> Result<(), DocumentError> {
        match self {
            Self::Drawn { curves } => resolve_wall_route(curves).map(drop),
            Self::Sketch { sketch, curves } => {
                if sketch.is_nil() {
                    return Err(invalid("Select an existing sketch for the wall route"));
                }
                check_count(curves.len())?;
                check_ids(curves.iter().copied())
            }
        }
    }

    pub(super) fn check_source(&self, document: &Document) -> Result<(), DocumentError> {
        if let Self::Sketch { sketch, .. } = self
            && !matches!(document.get(*sketch).map(|entity| &entity.data),
                Some(EntityData::Sketch { definition, .. })
                    if [crate::sketch::TYPE, crate::constraint_sketch::source::TYPE]
                        .contains(&definition.type_id.as_str()))
        {
            return Err(invalid("A wall route needs a supported source sketch"));
        }
        Ok(())
    }

    /// Retrieve the selected atoms from the current solved sketch. Other curves
    /// in that sketch do not participate in the route.
    pub fn selected_curves(&self, solved: &[Geometry]) -> Result<Vec<Geometry>, DocumentError> {
        match self {
            Self::Drawn { curves } => Ok(curves.clone()),
            Self::Sketch { curves, .. } => selected_route_curves(solved, curves),
        }
    }
}

pub(super) fn selected_route_curves(
    solved: &[Geometry],
    curves: &[EntityId],
) -> Result<Vec<Geometry>, DocumentError> {
    check_count(curves.len())?;
    check_ids(curves.iter().copied())?;
    let by_id: BTreeMap<_, _> = solved.iter().map(|curve| (curve.id(), curve)).collect();
    curves
        .iter()
        .map(|id| {
            by_id
                .get(id)
                .map(|curve| (*curve).clone())
                .ok_or_else(|| invalid(format!("Route curve {id} is missing from its sketch")))
        })
        .collect()
}

/// Map solved route primitives from a horizontal sketch into world X/Y.
pub fn horizontal_route_curves(
    curves: Vec<Geometry>,
    frame: Frame,
) -> Result<Vec<Geometry>, DocumentError> {
    if frame.u[2].abs().max(frame.v[2].abs()) > 1e-9 {
        return Err(invalid("Choose a horizontal sketch for the route"));
    }
    let world = |p| {
        let [x, y, _] = frame.point(p);
        [x, y]
    };
    curves
        .into_iter()
        .map(|curve| {
            Ok(match curve {
                Geometry::Line { id, a, b } => Geometry::Line {
                    id,
                    a: world(a),
                    b: world(b),
                },
                Geometry::Arc {
                    id,
                    center,
                    a,
                    b,
                    clockwise,
                } => Geometry::Arc {
                    id,
                    center: world(center),
                    a: world(a),
                    b: world(b),
                    clockwise: clockwise ^ (frame.n[2] < 0.),
                },
                Geometry::Circle {
                    id,
                    center,
                    radius_mm,
                } => Geometry::Circle {
                    id,
                    center: world(center),
                    radius_mm,
                },
                Geometry::BSpline { id, poles, basis } => Geometry::BSpline {
                    id,
                    poles: poles.into_iter().map(world).collect(),
                    basis,
                },
                Geometry::Rectangle { .. } => {
                    return Err(invalid(
                        "Select individual line, arc, circle, or spline curves for the route",
                    ));
                }
            })
        })
        .collect()
}

fn check_count(count: usize) -> Result<(), DocumentError> {
    if !(1..=MAX_WALL_POINTS).contains(&count) {
        return Err(invalid(format!(
            "A wall route needs 1–{MAX_WALL_POINTS} curves"
        )));
    }
    Ok(())
}

fn check_ids(ids: impl IntoIterator<Item = EntityId>) -> Result<(), DocumentError> {
    let mut seen = BTreeSet::new();
    for id in ids {
        if id.is_nil() || !seen.insert(id) {
            return Err(invalid("Wall route curves need distinct identities"));
        }
    }
    Ok(())
}

fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    a.into_iter()
        .zip(b)
        .all(|(a, b)| (a - b).abs() <= JOIN_TOLERANCE_MM)
}

fn endpoints(curve: &Geometry) -> Result<[[f64; 2]; 2], DocumentError> {
    match curve {
        Geometry::Line { a, b, .. } | Geometry::Arc { a, b, .. } => Ok([*a, *b]),
        Geometry::BSpline { poles, .. } => Ok([poles[0], poles[poles.len() - 1]]),
        Geometry::Circle { .. } => Err(invalid("A full circle is a complete wall route")),
        Geometry::Rectangle { .. } => Err(invalid("Select the individual lines of the wall route")),
    }
}

fn reversed(curve: &Geometry) -> Geometry {
    let mut curve = curve.clone();
    match &mut curve {
        Geometry::Line { a, b, .. } => std::mem::swap(a, b),
        Geometry::Arc {
            a, b, clockwise, ..
        } => {
            std::mem::swap(a, b);
            *clockwise = !*clockwise;
        }
        Geometry::BSpline { poles, basis, .. } => {
            poles.reverse();
            *basis = basis.reversed();
        }
        Geometry::Circle { .. } | Geometry::Rectangle { .. } => {
            unreachable!("only connected route atoms are reversed")
        }
    }
    curve
}

struct Vertex {
    point: [f64; 2],
    curves: Vec<usize>,
}

fn vertex_for(
    vertices: &mut Vec<Vertex>,
    point: [f64; 2],
    curve: usize,
) -> Result<usize, DocumentError> {
    let mut hits = vertices
        .iter()
        .enumerate()
        .filter_map(|(index, vertex)| near(point, vertex.point).then_some(index));
    let Some(index) = hits.next() else {
        vertices.push(Vertex {
            point,
            curves: vec![curve],
        });
        return Ok(vertices.len() - 1);
    };
    if hits.next().is_some() {
        return Err(invalid("Wall route endpoints overlap ambiguously"));
    }
    let curves = &mut vertices[index].curves;
    if curves.len() >= 2 {
        return Err(invalid(
            "The wall route branches; select one continuous path",
        ));
    }
    curves.push(curve);
    Ok(index)
}

/// Check a single continuous chain and normalize its order and direction.
/// No curve is fitted, sampled, or extended here.
pub fn resolve_wall_route(curves: &[Geometry]) -> Result<ResolvedWallRoute, DocumentError> {
    check_count(curves.len())?;
    check_ids(curves.iter().map(Geometry::id))?;
    for curve in curves {
        curve.validate()?;
    }
    if let [Geometry::Circle { .. }] = curves {
        return Ok(ResolvedWallRoute {
            curves: curves.to_vec(),
            closed: true,
        });
    }
    let mut vertices = vec![];
    let mut edges = Vec::with_capacity(curves.len());
    for (index, curve) in curves.iter().enumerate() {
        let [a, b] = endpoints(curve)?;
        if near(a, b) {
            if matches!(curves, [Geometry::BSpline { .. }]) {
                return Ok(ResolvedWallRoute {
                    curves: curves.to_vec(),
                    closed: true,
                });
            }
            return Err(invalid(
                "One wall route curve closes onto itself inside the chain",
            ));
        }
        edges.push([
            vertex_for(&mut vertices, a, index)?,
            vertex_for(&mut vertices, b, index)?,
        ]);
    }
    let ends: Vec<_> = vertices
        .iter()
        .enumerate()
        .filter_map(|(i, v)| (v.curves.len() == 1).then_some(i))
        .collect();
    let (closed, mut current) = match ends.as_slice() {
        [] => (true, edges[0][0]),
        [start, _] => (false, *start),
        _ => return Err(invalid("Select one connected wall path")),
    };
    let mut visited = vec![false; curves.len()];
    let mut ordered = Vec::with_capacity(curves.len());
    for _ in curves {
        let index = vertices[current]
            .curves
            .iter()
            .copied()
            .find(|i| !visited[*i])
            .ok_or_else(|| invalid("Select one connected wall path"))?;
        visited[index] = true;
        let [a, b] = edges[index];
        let reverse = current == b;
        current = if reverse { a } else { b };
        ordered.push((index, reverse));
    }
    if !closed
        && ordered
            .iter()
            .any(|&(index, reverse)| index == 0 && reverse)
    {
        ordered.reverse();
        for (_, reverse) in &mut ordered {
            *reverse = !*reverse;
        }
    }
    let curves = ordered
        .into_iter()
        .map(|(index, reverse)| {
            if reverse {
                reversed(&curves[index])
            } else {
                curves[index].clone()
            }
        })
        .collect();
    Ok(ResolvedWallRoute { curves, closed })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        commands::{Actor, Channel, Session},
        constraint_sketch::SplineBasis,
        model::{
            BodyOutput, CURVED_WALL_CAPABILITY, CURVED_WALL_SCHEMA, Justification, NewType,
            NewTypeKind, WallChange, WallDefinition, WallRequest, WallTypeDefinition, length,
            prepare_wall_change, read_wall, resolve_wall,
        },
        project_file::{self, FileLimits, ProjectFile},
        sketch::Datum,
    };

    fn line(a: [f64; 2], b: [f64; 2]) -> Geometry {
        Geometry::Line {
            id: EntityId::new(),
            a,
            b,
        }
    }

    #[test]
    fn mixed_selected_route_preserves_analytic_atoms_and_reverses_the_spline_exactly() {
        let line = line([0., 0.], [100., 0.]);
        let arc = Geometry::Arc {
            id: EntityId::new(),
            center: [100., 100.],
            a: [100., 0.],
            b: [200., 100.],
            clockwise: false,
        };
        let mut basis = SplineBasis::open_uniform(3, 4).unwrap();
        basis.weights = Some(vec![1., 2., 3., 1.]);
        let spline = Geometry::BSpline {
            id: EntityId::new(),
            poles: vec![[400., 200.], [350., 220.], [275., 130.], [200., 100.]],
            basis,
        };
        let selected = WallRoute::Sketch {
            sketch: EntityId::new(),
            curves: vec![arc.id(), spline.id(), line.id()],
        };
        let extra = Geometry::Circle {
            id: EntityId::new(),
            center: [800., 800.],
            radius_mm: 100.,
        };
        let curves = [extra, line.clone(), arc.clone(), spline.clone()];
        let route = resolve_wall_route(&selected.selected_curves(&curves).unwrap()).unwrap();
        assert!(!route.closed);
        assert_eq!(route.curves[0], line);
        assert_eq!(route.curves[1], arc);
        let Geometry::BSpline { id, poles, basis } = &route.curves[2] else {
            panic!("expected a reversed native spline");
        };
        assert_eq!(*id, spline.id());
        assert_eq!(
            poles,
            &[[200., 100.], [275., 130.], [350., 220.], [400., 200.]]
        );
        assert_eq!(basis.weights.as_deref(), Some(&[1., 3., 2., 1.][..]));
        assert!(selected.selected_curves(&curves[..3]).is_err());
    }

    #[test]
    fn a_full_round_route_is_closed_while_a_branch_or_gap_is_refused() {
        let circle = Geometry::Circle {
            id: EntityId::new(),
            center: [10., 20.],
            radius_mm: 1200.,
        };
        let path = resolve_wall_route(std::slice::from_ref(&circle)).unwrap();
        assert!(path.closed);
        assert_eq!(path.curves, [circle]);
        let first = line([0., 0.], [100., 0.]);
        let second = line([100., 0.], [150., 50.]);
        let branch = line([100., 0.], [150., -50.]);
        assert!(
            resolve_wall_route(&[first, second.clone(), branch])
                .unwrap_err()
                .to_string()
                .contains("branches")
        );
        assert!(
            resolve_wall_route(&[second, line([250., 0.], [300., 0.])])
                .unwrap_err()
                .to_string()
                .contains("connected")
        );
    }

    #[test]
    fn a_sketch_route_round_trips_as_a_link_and_keeps_wall_overrides() {
        let actor = || Actor::local(Channel::Ui);
        let mut document = Document::new("Curved hall").unwrap();
        let (sketch, edits) = crate::sketch::create(Datum::Xy, "Wall guide").unwrap();
        document = document.edited(&edits).unwrap();
        let circle = Geometry::Circle {
            id: EntityId::new(),
            center: [0., 0.],
            radius_mm: 1500.,
        };
        document = document
            .edited(&crate::sketch::append(&document, sketch, circle.clone()).unwrap())
            .unwrap();
        let mut session = Session::new(document).unwrap();
        let ty = NewType::new(
            "Uniform wall",
            NewTypeKind::Wall(WallTypeDefinition {
                thickness: length(100.),
                height: length(2400.),
                justification: Justification::Center,
                material: None,
            }),
        );
        let route = WallRoute::Sketch {
            sketch,
            curves: vec![circle.id()],
        };
        let wall = WallDefinition {
            route: Some(route.clone()),
            output: BodyOutput {
                body: EntityId::new(),
            },
            wall_type: ty.id,
            layer_placement: None,
            path: vec![],
            closed: false,
            tilt_deg: 0.,
            stair_cut: None,
            automatic_slab: false,
            level: None,
            base_z: length(300.),
            thickness: Some(length(180.)),
            height: Some(length(2600.)),
            justification: Some(Justification::Right),
            openings: vec![],
            cutouts: vec![],
        };
        let request = WallRequest::new("Circular hall", wall);
        let prepared =
            prepare_wall_change(&session, 0, actor(), &[ty], &WallChange::Create(&request))
                .unwrap();
        session.commit(prepared.prepared).unwrap();
        let source = session.document().get(request.feature).unwrap();
        let EntityData::Feature {
            definition, inputs, ..
        } = &source.data
        else {
            panic!("expected a native wall feature");
        };
        assert_eq!(definition.schema_version, CURVED_WALL_SCHEMA);
        assert!(
            inputs
                .iter()
                .any(|link| link.target == sketch && link.role == "route_sketch")
        );
        let project = ProjectFile::new(session.document().clone()).unwrap();
        assert!(project.capabilities().contains(CURVED_WALL_CAPABILITY));
        let limits = FileLimits::default();
        let mut bytes = vec![];
        project_file::write(&project, &mut bytes, limits).unwrap();
        let mut supported = project_file::supported_capabilities();
        supported.remove(CURVED_WALL_CAPABILITY);
        let error = project_file::read(&mut bytes.as_slice(), limits, &supported)
            .expect_err("older clients must retain the saved route without truncation");
        assert!(error.contains(CURVED_WALL_CAPABILITY), "{error}");
        supported.insert(CURVED_WALL_CAPABILITY.into());
        let reopened = project_file::read(&mut bytes.as_slice(), limits, &supported)
            .unwrap()
            .project
            .document;
        let stored = read_wall(&reopened, request.feature).unwrap();
        assert_eq!(stored.route, Some(route));
        assert!(!stored.closed && stored.path.is_empty());
        let revision = Session::new(reopened).unwrap();
        let native_inputs =
            resolve_wall(revision.document(), revision.parameters(), &stored).unwrap();
        assert_eq!(
            (native_inputs.base_z_mm, native_inputs.height_mm),
            (300., 2600.)
        );
        assert_eq!(native_inputs.thickness_mm, 180.);
        assert_eq!(native_inputs.physical_face_offsets().unwrap(), (0., -180.));
        assert!(native_inputs.segments().is_err());
    }
}
