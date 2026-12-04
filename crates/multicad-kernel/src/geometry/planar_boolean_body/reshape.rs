//! A local move of one edge or vertex of a convex box-like planar solid.
use super::*;
use multicad_core::references::TopologyElement;

fn unsupported() -> GeometryError {
    error(
        "Move edge or vertex",
        GeometryErrorKind::Unsupported,
        "Select an edge or vertex of a convex solid with six straight quadrilateral faces",
    )
}

fn invalid() -> GeometryError {
    error(
        "Move edge or vertex",
        GeometryErrorKind::InvalidResult,
        "This move would collapse the solid or create an unsupported concave or crossed face; use a smaller displacement",
    )
}

fn checkpoint(interrupt: Option<&dyn Fn() -> bool>) -> Result<(), GeometryError> {
    if interrupt.is_some_and(|check| check()) {
        return Err(planar_error(Error::Cancelled));
    }
    Ok(())
}

fn index_of(points: &[Point], point: Point) -> Option<usize> {
    points.iter().position(|&candidate| candidate == point)
}

fn unit(vector: Point) -> Option<Point> {
    let length = norm(vector);
    (length > 0. && length.is_finite()).then(|| vector.map(|component| component / length))
}

fn supports(ring: &[Point], points: &[Point], policy: GeometryPolicy) -> bool {
    let a = ring[0];
    let b = subtract(ring[1], a);
    let c = subtract(ring[2], a);
    let Some(normal) = unit(cross(b, c)) else {
        return false;
    };
    let distance = |p| dot(normal, subtract(p, a));
    let tolerance = policy.linear_tolerance_mm;
    ring.iter().all(|&p| distance(p).abs() <= tolerance)
        && points.iter().all(|&p| distance(p) <= tolerance)
        && points
            .iter()
            .any(|&p| distance(p) < -policy.minimum_feature_mm)
}

fn replacement_rings(
    ring: [usize; 4],
    points: &[Point],
    policy: GeometryPolicy,
) -> Result<Vec<Vec<usize>>, GeometryError> {
    if supports(&ring.map(|i| points[i]), points, policy) {
        return Ok(vec![ring.to_vec()]);
    }
    let [a, b, c, d] = ring;
    // Keep the entire old perimeter. If its four points leave a plane,
    // choose only a diagonal whose two outward triangles support the body.
    [[[a, b, c], [a, c, d]], [[a, b, d], [b, c, d]]]
        .into_iter()
        .find(|pair| {
            pair.iter()
                .all(|triangle| supports(&triangle.map(|i| points[i]), points, policy))
        })
        .map(|pair| pair.map(|triangle| triangle.to_vec()).to_vec())
        .ok_or_else(invalid)
}

fn anchor_on_plane(
    anchor: &AnchoredFrame,
    point: Point,
    normal: Point,
    tangent: Point,
) -> AnchoredFrame {
    let offset = dot(anchor.frame.u, normal);
    let projected = std::array::from_fn(|i| anchor.frame.u[i] - offset * normal[i]);
    let u = if norm(projected) > 1e-8 {
        unit(projected).unwrap_or(tangent)
    } else {
        tangent
    };
    let offset = dot(subtract(anchor.frame.origin_mm, point), normal);
    let sign = if dot(anchor.frame.normal(), normal) < 0. {
        -1.
    } else {
        1.
    };
    AnchoredFrame {
        origin: anchor.origin.clone(),
        frame: ReferenceFrame {
            origin_mm: std::array::from_fn(|i| anchor.frame.origin_mm[i] - offset * normal[i]),
            u,
            v: cross(normal, u).map(|component| sign * component),
        },
    }
}

pub(super) struct FiniteAncestry {
    origins: BTreeSet<Origin>,
    boundary: BTreeSet<Origin>,
    reverse: bool,
}

impl FiniteAncestry {
    fn inherit(element: &TopologyElement, reverse: bool) -> Self {
        Self {
            origins: element.origins.clone(),
            boundary: element.boundary.clone(),
            reverse,
        }
    }

    pub(super) fn restore(&self, element: &mut TopologyElement) {
        element.origins.clone_from(&self.origins);
        element.boundary.clone_from(&self.boundary);
        if self.reverse
            && let Some(AnalyticGeometry::Line { a_mm, b_mm }) = &mut element.geometry
        {
            std::mem::swap(a_mm, b_mm);
        }
    }
}

impl Solid {
    /// Move only the selected analytic edge endpoints or vertex. Publish an
    /// exact closed planar boundary and preserve every original finite edge.
    pub fn rust_reshape_planar(
        &self,
        topology: &TopologySnapshot,
        target: TopologyKey,
        delta_mm: Point,
        feature: EntityId,
        policy: GeometryPolicy,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<Self, GeometryError> {
        checkpoint(interrupt)?;
        policy.validate()?;
        policy.point(delta_mm)?;
        if norm(delta_mm) < policy.minimum_feature_mm {
            return Err(error(
                "Move edge or vertex",
                GeometryErrorKind::Input,
                "Enter a nonzero displacement within model precision",
            ));
        }
        if !self.uses_rust_geometry() || self.solid_count()? != 1 {
            return Err(unsupported());
        }
        if self.topology_snapshot(topology.owner, topology.revision)? != *topology {
            return Err(error(
                "Move edge or vertex",
                GeometryErrorKind::Input,
                "The selection does not belong to the current source solid",
            ));
        }
        let (rings, source_faces) = convex_faces(self, topology, policy).ok_or_else(unsupported)?;
        if rings.len() != 6 || rings.iter().any(|ring| ring.len() != 4) {
            return Err(unsupported());
        }
        ConvexPiece::new(rings.clone(), policy.linear_tolerance_mm).map_err(|_| unsupported())?;
        let mut points = vec![];
        let mut vertices = vec![];
        let mut edges = BTreeMap::new();
        for element in &topology.elements {
            if let Some(AnalyticGeometry::Point { position_mm }) = element.geometry {
                points.push(position_mm);
                vertices.push(element);
            }
        }
        for element in &topology.elements {
            if let Some(AnalyticGeometry::Line { a_mm, b_mm }) = element.geometry {
                let a = index_of(&points, a_mm).ok_or_else(unsupported)?;
                let b = index_of(&points, b_mm).ok_or_else(unsupported)?;
                if edges
                    .insert([a.min(b), a.max(b)], ([a, b], element))
                    .is_some()
                {
                    return Err(unsupported());
                }
            }
        }
        if points.len() != 8 || edges.len() != 12 {
            return Err(unsupported());
        }
        let selected = topology
            .elements
            .iter()
            .find(|element| element.key == target);
        let mut moved = points.clone();
        let selected_points = match selected.and_then(|element| element.geometry) {
            Some(AnalyticGeometry::Line { a_mm, b_mm }) => vec![a_mm, b_mm],
            Some(AnalyticGeometry::Point { position_mm }) => vec![position_mm],
            _ => return Err(unsupported()),
        };
        for point in selected_points {
            let index = index_of(&points, point).ok_or_else(unsupported)?;
            moved[index] = std::array::from_fn(|i| point[i] + delta_mm[i]);
            policy.point(moved[index])?;
        }
        for (i, &point) in moved.iter().enumerate() {
            for &other in &moved[..i] {
                if norm(subtract(point, other)) < policy.minimum_feature_mm {
                    return Err(invalid());
                }
            }
        }

        let mut faces = vec![];
        let mut face_labels = vec![];
        for (ring, source) in rings.iter().zip(source_faces) {
            checkpoint(interrupt)?;
            let element = &topology.elements[source];
            let indices = ring
                .iter()
                .map(|&point| index_of(&points, point).ok_or_else(unsupported))
                .collect::<Result<Vec<_>, _>>()?;
            let indices: [usize; 4] = indices.try_into().map_err(|_| unsupported())?;
            let replacements = replacement_rings(indices, &moved, policy)?;
            let split = replacements.len() > 1;
            for indices in replacements {
                let face: Vec<_> = indices.iter().map(|&index| moved[index]).collect();
                let mut origins: Vec<_> = element.origins.iter().cloned().collect();
                if split {
                    let mut triangle = indices.clone();
                    triangle.sort_unstable();
                    origins.push(Origin {
                        source: feature,
                        role: format!(
                            "reshape.facet.{}.{}.{}",
                            triangle[0], triangle[1], triangle[2]
                        ),
                    });
                }
                let a = subtract(face[1], face[0]);
                let b = subtract(face[2], face[0]);
                let normal = unit(cross(a, b)).ok_or_else(invalid)?;
                let tangent = unit(a).ok_or_else(invalid)?;
                let anchors = if indices.iter().all(|&i| points[i] == moved[i]) {
                    element.frames.clone()
                } else {
                    element
                        .frames
                        .iter()
                        .map(|anchor| anchor_on_plane(anchor, face[0], normal, tangent))
                        .collect()
                };
                faces.push(face);
                face_labels.push((origins, anchors));
            }
        }
        let tolerance = policy.linear_tolerance_mm;
        let piece = ConvexPiece::new(faces.clone(), tolerance).map_err(|_| invalid())?;
        let shell = Union::from_planar_rings(&faces, tolerance).map_err(|_| invalid())?;
        if shell.vertices().len() != moved.len() {
            return Err(invalid());
        }
        let mut result = PlanarBooleanBody::build_labeled(
            shell,
            feature,
            policy,
            Some(Material::Positive(vec![piece])),
            PlaneFrame::default(),
            |i, _, _| std::mem::take(&mut face_labels[i]),
        )?;
        let SolidBody::PlanarBoolean(body, _) = &mut result.body else {
            unreachable!("certified reshape covers a planar shell");
        };
        let body = Rc::get_mut(body).expect("new reshape owns its shell");
        let indices = body
            .geometry
            .vertices()
            .iter()
            .map(|&point| index_of(&moved, point).ok_or_else(invalid))
            .collect::<Result<Vec<_>, _>>()?;
        for (output, &input) in indices.iter().enumerate() {
            let key = TopologyKey {
                kind: TopologyKind::Vertex,
                ordinal: output as u32,
            };
            body.reshaped_ancestry
                .insert(key, FiniteAncestry::inherit(vertices[input], false));
        }
        for (ordinal, (ends, _)) in body.edges.iter().enumerate() {
            let key = TopologyKey {
                kind: TopologyKind::Edge,
                ordinal: ordinal as u32,
            };
            let [a, b] = ends.map(|i| indices[i]);
            if let Some(([first, _], source)) = edges.remove(&[a.min(b), a.max(b)]) {
                body.reshaped_ancestry
                    .insert(key, FiniteAncestry::inherit(source, first != a));
            } else {
                // A new crease is not a descendant of an old perimeter edge.
                body.reshaped_ancestry.insert(
                    key,
                    FiniteAncestry {
                        origins: BTreeSet::from([Origin {
                            source: feature,
                            role: format!("reshape.crease.{}.{}", a.min(b), a.max(b)),
                        }]),
                        boundary: BTreeSet::new(),
                        reverse: false,
                    },
                );
            }
        }
        if !edges.is_empty() {
            return Err(invalid());
        }
        checkpoint(interrupt)?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::references::{self, GeometryIntent, Resolution};

    fn stock() -> (Solid, TopologySnapshot) {
        let feature = EntityId::new();
        let stock = Solid::rust_box(
            feature.uuid_bits(),
            [100, 80, 60].map(|size| multicad_rust_kernel::Rational::new(size, 1).unwrap()),
            PlaneFrame::default(),
            GeometryPolicy::default(),
        )
        .unwrap();
        let topology = stock.topology_snapshot(feature, 0).unwrap();
        (stock, topology)
    }

    #[test]
    fn moving_a_box_edge_preserves_named_endpoints_and_the_other_vertices() {
        let (stock, topology) = stock();
        let edge = topology
            .elements
            .iter()
            .find(|element| match element.geometry {
                Some(AnalyticGeometry::Line { a_mm, b_mm }) => {
                    [a_mm, b_mm].iter().all(|p| p[0] == 100. && p[1] == 0.)
                }
                _ => false,
            })
            .unwrap();
        let edit = EntityId::new();
        let reshaped = stock
            .rust_reshape_planar(
                &topology,
                edge.key,
                [10., 0., 0.],
                edit,
                GeometryPolicy::default(),
                None,
            )
            .unwrap();
        assert_eq!(reshaped.solid_count().unwrap(), 1);
        assert!((reshaped.volume_mm3().unwrap() - 504000.).abs() < 1e-6);
        let after = reshaped.topology_snapshot(edit, 1).unwrap();
        let resolve = |source: &TopologyElement| {
            let intent = GeometryIntent::capture(&topology, source.key).unwrap();
            let Resolution::Resolved { key, .. } = references::resolve(&intent, &after, 1) else {
                panic!("lost original {:?} ancestry", source.key);
            };
            after
                .elements
                .iter()
                .find(|element| element.key == key)
                .unwrap()
                .geometry
                .unwrap()
        };
        let Some(AnalyticGeometry::Line { a_mm, b_mm }) = edge.geometry else {
            unreachable!()
        };
        let move_point = |[x, y, z]: Point| [x + 10., y, z];
        assert_eq!(
            resolve(edge),
            AnalyticGeometry::Line {
                a_mm: move_point(a_mm),
                b_mm: move_point(b_mm)
            }
        );
        for vertex in topology
            .elements
            .iter()
            .filter(|element| element.key.kind == TopologyKind::Vertex)
        {
            let Some(AnalyticGeometry::Point { position_mm }) = vertex.geometry else {
                unreachable!()
            };
            let expected = if position_mm == a_mm || position_mm == b_mm {
                move_point(position_mm)
            } else {
                position_mm
            };
            assert_eq!(
                resolve(vertex),
                AnalyticGeometry::Point {
                    position_mm: expected
                }
            );
        }
    }

    #[test]
    fn moving_a_box_vertex_rebuilds_its_faces_and_rejects_collapse() {
        let (stock, topology) = stock();
        let point = [100., 80., 60.];
        let vertex = topology
            .elements
            .iter()
            .find(|element| {
                element.geometry == Some(AnalyticGeometry::Point { position_mm: point })
            })
            .unwrap();
        let intent = GeometryIntent::capture(&topology, vertex.key).unwrap();
        let edit = EntityId::new();
        let policy = GeometryPolicy::default();
        let reshaped = stock
            .rust_reshape_planar(&topology, vertex.key, [10., 0., 0.], edit, policy, None)
            .unwrap();
        assert_eq!(reshaped.solid_count().unwrap(), 1);
        assert!((reshaped.volume_mm3().unwrap() - 496000.).abs() < 1e-6);
        assert!(
            reshaped.faces().unwrap().len() > 6,
            "the right wall must split into planar facets"
        );
        let after = reshaped.topology_snapshot(edit, 1).unwrap();
        let Resolution::Resolved { key, .. } = references::resolve(&intent, &after, 1) else {
            panic!("moved vertex lost its original identity")
        };
        assert_eq!(
            after
                .elements
                .iter()
                .find(|element| element.key == key)
                .unwrap()
                .geometry,
            Some(AnalyticGeometry::Point {
                position_mm: [110., 80., 60.]
            })
        );
        let refused = stock
            .rust_reshape_planar(&topology, vertex.key, [-100., 0., 0.], edit, policy, None)
            .err()
            .unwrap();
        assert_eq!(refused.kind, GeometryErrorKind::InvalidResult);
        let another = stock
            .transformed(crate::RigidTransform {
                translation_mm: [200., 0., 0.],
                ..Default::default()
            })
            .unwrap();
        let stale = another
            .rust_reshape_planar(&topology, vertex.key, [10., 0., 0.], edit, policy, None)
            .err()
            .unwrap();
        assert_eq!(stale.kind, GeometryErrorKind::Input);
        assert!((stock.volume_mm3().unwrap() - 480000.).abs() < 1e-6);
    }
}
