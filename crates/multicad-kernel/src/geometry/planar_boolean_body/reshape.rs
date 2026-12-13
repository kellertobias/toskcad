//! A local move of a planar face, straight edge or vertex.
use super::*;
use multicad_core::references::TopologyElement;

fn unsupported() -> GeometryError {
    error(
        "Move face, edge or vertex",
        GeometryErrorKind::Unsupported,
        "Select a straight extrusion cap or a face, edge or vertex of a convex box",
    )
}

fn invalid() -> GeometryError {
    error(
        "Move face, edge or vertex",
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

fn move_polygon_cap(
    stock: &PlacedPolygon,
    start: bool,
    delta: Point,
    policy: GeometryPolicy,
) -> Result<Solid, GeometryError> {
    use multicad_rust_kernel::linear_sweep::{MAX_PROFILE_VERTICES, Sweep};
    if !stock.pockets.is_empty() || stock.bore_treatments.is_some() {
        return Err(unsupported());
    }
    let mut frame = stock.frame;
    let relative = if start {
        frame.origin = std::array::from_fn(|i| frame.origin[i] + delta[i]);
        delta.map(|v| -v)
    } else {
        delta
    };
    if stock.reverse_sweep {
        frame.v = frame.v.map(|x| -x);
    }
    let height = stock.prism.height().as_f64() + dot(frame.normal(), relative);
    if height < policy.minimum_feature_mm {
        return Err(invalid());
    }
    let offset = [frame.u, frame.v].map(|axis| dot(axis, relative));
    if offset == [0.; 2] {
        let prism = PolygonPrism::with_circular_holes(
            stock.prism.rings().to_vec(),
            stock.prism.circular_holes().to_vec(),
            stock
                .prism
                .height()
                .checked_add(construction::exact(dot(frame.normal(), relative))?)
                .map_err(|_| invalid())?,
        )
        .map_err(|_| invalid())?;
        let (origins, reversed): (Vec<_>, Vec<_>) = stock.edges.iter().cloned().unzip();
        return Solid::from_polygon_prism_sweep(
            prism,
            PlaneFrame {
                origin: frame.origin,
                ..stock.frame
            },
            stock.reverse_sweep,
            stock.feature,
            &origins,
            &reversed,
            policy,
        );
    }
    // A lateral offset makes the walls oblique. A circular bore would
    // require a different surface representation, so refuse it explicitly.
    if !stock.prism.circular_holes().is_empty() {
        return Err(error(
            "Move face",
            GeometryErrorKind::Unsupported,
            "Move a face with circular holes along its normal",
        ));
    }
    let mut edges = stock.edges.to_vec();
    let mut first = 0;
    let mut base = Vec::new();
    for ring in stock.prism.rings() {
        let mut points: Vec<_> = ring.iter().map(|p| p.map(Rational::as_f64)).collect();
        if stock.reverse_sweep {
            for p in &mut points {
                p[1] = -p[1];
            }
            points[1..].reverse();
            let wire = &mut edges[first..first + ring.len()];
            wire.reverse();
            for (_, reversed) in wire {
                *reversed = !*reversed;
            }
        }
        first += ring.len();
        base.push(points);
    }
    let mut top = base.clone();
    for point in top.iter_mut().flatten() {
        *point = std::array::from_fn(|i| point[i] + offset[i]);
    }
    let sweep = Sweep::with_profile_budget(base, top, height, MAX_PROFILE_VERTICES)
        .map_err(|_| invalid())?;
    Solid::from_linear_sweep(
        sweep,
        frame,
        stock.feature,
        edges,
        offset,
        stock.reverse_sweep,
        policy,
    )
}

impl Solid {
    /// Move the selected boundary vertices exactly once. Publish an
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
                "Move face, edge or vertex",
                GeometryErrorKind::Input,
                "Enter a nonzero displacement within model precision",
            ));
        }
        if !self.uses_rust_geometry() || self.solid_count()? != 1 {
            return Err(unsupported());
        }
        if self.topology_snapshot(topology.owner, topology.revision)? != *topology {
            return Err(error(
                "Move face, edge or vertex",
                GeometryErrorKind::Input,
                "The selection does not belong to the current source solid",
            ));
        }
        if target.kind == TopologyKind::Face && target.ordinal < 2 {
            let start = target.ordinal == 0;
            let cap = if let Some((linear, frame)) = self.linear_body() {
                Some(linear.move_cap(frame, start, delta_mm, policy)?)
            } else if let Some(stock) = self.polygon_prism() {
                Some(move_polygon_cap(stock, start, delta_mm, policy)?)
            } else {
                None
            };
            if let Some(mut result) = cap {
                result.rust_origins.clone_from(&self.rust_origins);
                checkpoint(interrupt)?;
                return Ok(result);
            }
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
            Some(AnalyticGeometry::Plane { .. }) => {
                let index = source_faces
                    .iter()
                    .position(|&i| topology.elements[i].key == target)
                    .ok_or_else(unsupported)?;
                rings[index].clone()
            }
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
                let anchors = if element.key == target {
                    let mut anchors = element.frames.clone();
                    for anchor in &mut anchors {
                        anchor.frame.origin_mm =
                            std::array::from_fn(|i| anchor.frame.origin_mm[i] + delta_mm[i]);
                    }
                    anchors
                } else if indices.iter().all(|&i| points[i] == moved[i]) {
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
    fn reshape_extrusion_caps_preserves_inner_wires_and_named_edges() {
        use crate::{Profile, ProfileEdge};
        let policy = GeometryPolicy::default();
        let owner = EntityId::new();
        let mut profile = Profile::rectangle(8., 6.);
        let hole = [[1., 1.], [3., 1.], [3., 2.], [1., 2.]];
        profile.holes.push(
            (0..4)
                .map(|i| ProfileEdge::Line {
                    a: hole[i],
                    b: hole[(i + 1) % 4],
                })
                .collect(),
        );
        let origins: Vec<_> = (0..8)
            .map(|i| Origin {
                source: owner,
                role: format!("profile.{i}"),
            })
            .collect();
        for height in [-3., 3.] {
            let linear = construction::profile(&profile, height, owner, &origins, policy).unwrap();
            let exact = |n| Rational::new(n, 1).unwrap();
            let rings = [
                [[0, 0], [8, 0], [8, 6], [0, 6]],
                [[1, 1], [1, 2], [3, 2], [3, 1]],
            ]
            .map(|wire| wire.map(|p| p.map(exact)).to_vec())
            .to_vec();
            let polygon = Solid::from_polygon_prism_sweep(
                PolygonPrism::new(rings, exact(3)).unwrap(),
                PlaneFrame::default(),
                height < 0.,
                owner,
                &origins,
                &[false; 8],
                policy,
            )
            .unwrap();
            for solid in [linear, polygon] {
                let original = solid
                    .with_component_origin(EntityId::new(), EntityId::new())
                    .unwrap();
                let topology = original.topology_snapshot(owner, 0).unwrap();
                for ordinal in [0, 1] {
                    let key = TopologyKey {
                        kind: TopologyKind::Face,
                        ordinal,
                    };
                    let z = if ordinal == 0 { 0. } else { height };
                    let outward = if ordinal == 0 {
                        -height.signum()
                    } else {
                        height.signum()
                    };
                    for delta in [[2., -1., outward], [0., 0., outward]] {
                        let edit = EntityId::new();
                        let moved = original
                            .rust_reshape_planar(&topology, key, delta, edit, policy, None)
                            .unwrap();
                        assert!((moved.volume_mm3().unwrap() - 184.).abs() < 1e-6);
                        let result = moved.topology_snapshot(edit, 1).unwrap();
                        let mut count = 0;
                        for element in &topology.elements {
                            let capture = GeometryIntent::capture(&topology, element.key).unwrap();
                            let Resolution::Resolved { key: after, .. } =
                                references::resolve(&capture, &result, 1)
                            else {
                                panic!("lost {:?}", element.key);
                            };
                            if let Some(AnalyticGeometry::Point { position_mm }) = element.geometry
                            {
                                let expected = if position_mm[2] == z {
                                    count += 1;
                                    std::array::from_fn(|i| position_mm[i] + delta[i])
                                } else {
                                    position_mm
                                };
                                assert_eq!(
                                    result
                                        .elements
                                        .iter()
                                        .find(|e| e.key == after)
                                        .unwrap()
                                        .geometry,
                                    Some(AnalyticGeometry::Point {
                                        position_mm: expected
                                    })
                                );
                            }
                        }
                        assert_eq!(count, 8);
                    }
                    assert!(
                        original
                            .rust_reshape_planar(
                                &topology,
                                key,
                                [1., 0., -4. * outward],
                                EntityId::new(),
                                policy,
                                None
                            )
                            .is_err()
                    );
                }
            }
        }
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
