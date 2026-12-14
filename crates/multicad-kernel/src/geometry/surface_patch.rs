//! Surface patches reuse the exact trim curves. The display tessellation
//! never participates in loop extraction or sewing.
use super::*;
use multicad_core::model::{Continuity, PatchDefinition};
use multicad_core::references::TopologyKind;
use multicad_rust_kernel::brep::{self, Boundary, Curve, Face, Frame, Loop, Point, Shell};
use std::collections::BTreeMap;

fn sub(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] - b[i])
}
fn unit(v: Point) -> Result<Point, GeometryError> {
    let n = dot(v, v).sqrt();
    if n <= 1e-12 {
        return Err(input("The gap does not bound a usable area"));
    }
    Ok(v.map(|x| x / n))
}
fn reversed(trim: &Loop) -> Loop {
    Loop {
        uses: trim.uses.iter().rev().map(|&(i, d)| (i, !d)).collect(),
        vertex: None,
    }
}
fn planar(b: &Boundary, trim: &Loop, tol: f64) -> Result<Frame, GeometryError> {
    let invalid = || input("Select a planar gap bounded by straight edges or one complete circle");
    if let [(i, d)] = trim.uses.as_slice()
        && let Curve::Circle { mut frame, .. } = b.edges[*i].curve
    {
        if !d {
            frame.y = frame.y.map(|q| -q);
            frame.z = frame.z.map(|q| -q);
        }
        return Ok(frame);
    }
    let mut points = vec![];
    for &(i, d) in &trim.uses {
        let e = &b.edges[i];
        if !matches!(e.curve, Curve::Line { .. }) {
            return Err(invalid());
        }
        points.push(b.vertices[e.vertices[usize::from(!d)]]);
    }
    if points.len() < 3 {
        return Err(invalid());
    }
    let origin = points[0];
    let x = unit(sub(points[1], origin))?;
    let mut area = [0.; 3];
    for pair in points.windows(2) {
        let n = cross(sub(pair[0], origin), sub(pair[1], origin));
        area = std::array::from_fn(|i| area[i] + n[i]);
    }
    let z = unit(area)?;
    if points.iter().any(|&p| dot(z, sub(p, origin)).abs() > tol) {
        return Err(invalid());
    }
    Ok(Frame {
        origin,
        x,
        y: cross(z, x),
        z,
    })
}
fn opening(
    sheet: &brep::Sheet,
    seed: usize,
    continuity: Continuity,
) -> Result<Face, GeometryError> {
    let b = sheet.boundary();
    let border: BTreeSet<_> = sheet.border_edges().into_iter().collect();
    let bad = || input("Choose a free edge on a single closed, unbranched boundary");
    if !border.contains(&seed) {
        return Err(bad());
    }
    let mut outgoing = BTreeMap::new();
    let mut start = None;
    for face in &b.faces {
        for (index, trim) in face.loops.iter().enumerate() {
            // An inner trim is already a complete boundary on its own
            // support. Continuing that same surface matches every derivative.
            if index > 0
                && trim.uses.iter().any(|e| e.0 == seed)
                && trim.uses.iter().all(|e| border.contains(&e.0))
                && (matches!(face.surface, brep::Surface::Plane(_))
                    || (index >= 2 && matches!(face.surface, brep::Surface::Cylinder { .. })))
            {
                return Ok(Face {
                    surface: face.surface.clone(),
                    same_sense: face.same_sense,
                    loops: vec![reversed(trim)],
                });
            }
            for &(i, d) in &trim.uses {
                if !border.contains(&i) {
                    continue;
                }
                let vs = b.edges[i].vertices;
                let (from, to) = (vs[usize::from(d)], vs[usize::from(!d)]);
                if outgoing.insert(from, (to, (i, !d))).is_some() {
                    return Err(bad());
                }
                if i == seed {
                    start = Some(from)
                }
            }
        }
    }
    if continuity != Continuity::G0 {
        return Err(input(
            "G1 and G2 need an inner trim on one continuous plane or cylinder. Use G0 to cap a sharp rim.",
        ));
    }
    let first = start.ok_or_else(bad)?;
    let mut p = first;
    let mut trim = Loop::default();
    loop {
        let (next, e) = outgoing.remove(&p).ok_or_else(bad)?;
        trim.uses.push(e);
        if next == first {
            break;
        }
        p = next;
    }
    let plane = planar(b, &trim, sheet.tolerance())?;
    if b.faces.iter().any(|f| matches!(&f.surface,brep::Surface::Plane(frame) if dot(frame.z,plane.z).abs()>1.-1e-10 && dot(plane.z,sub(frame.origin,plane.origin)).abs()<=sheet.tolerance()) && f.loops.iter().any(|l|l.uses.iter().any(|e|e.0==seed))){
        return Err(input("This is an outside perimeter. Select the inner gap to avoid overlapping the sheet"));
    }
    Ok(Face {
        surface: brep::Surface::Plane(plane),
        same_sense: true,
        loops: vec![trim],
    })
}

impl Surface {
    fn patch_face(&self, source: &PatchDefinition) -> Result<Face, GeometryError> {
        let snapshot = self.topology(source.surface, 0);
        let seed = snapshot
            .elements
            .iter()
            .find(|e| {
                e.key.kind == TopologyKind::Edge
                    && e.origins
                        .difference(&e.boundary)
                        .any(|o| o.role == source.edge)
            })
            .ok_or_else(|| input("The selected Patch edge is missing. Reselect the gap."))?;
        opening(self.sheet(), seed.key.ordinal as usize, source.continuity)
    }
    pub fn patch_surface(
        &self,
        source: &PatchDefinition,
        id: EntityId,
        policy: GeometryPolicy,
    ) -> Result<Surface, GeometryError> {
        let mut face = self.patch_face(source)?;
        let b = self.sheet().boundary();
        let mut patch = Boundary::default();
        let mut ids = BTreeMap::new();
        for (i, _) in &mut face.loops[0].uses {
            let mut edge = b.edges[*i].clone();
            for v in &mut edge.vertices {
                *v = *ids.entry(*v).or_insert_with(|| {
                    patch.vertices.push(b.vertices[*v]);
                    patch.vertices.len() - 1
                });
            }
            *i = patch.edges.len();
            patch.edges.push(edge);
        }
        patch.faces.push(face);
        patch.shells.push(Shell {
            faces: vec![0],
            reversed: false,
        });
        let sheet = brep::Sheet::new(patch, policy.linear_tolerance_mm, None)
            .map_err(|_| input("This boundary does not form a valid patch surface"))?;
        Ok(Surface::from_sheet(sheet, id, policy))
    }
    pub fn patch_join(
        &self,
        source: &PatchDefinition,
        id: EntityId,
        policy: GeometryPolicy,
    ) -> Result<Solid, GeometryError> {
        let face = self.patch_face(source)?;
        let mut b = self.sheet().boundary().clone();
        b.shells[0].faces.push(b.faces.len());
        b.faces.push(face);
        let solid=brep::Solid::new(b,policy.linear_tolerance_mm,None).map_err(|_|input("Patch did not close a valid solid. Keep it as a surface or close the other openings first."))?;
        Solid::from_assembled_brep(solid, id, policy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn source(
        surface: &Surface,
        id: EntityId,
        seed: u32,
        continuity: Continuity,
    ) -> PatchDefinition {
        let snap = surface.topology(id, 1);
        let edge = snap
            .elements
            .iter()
            .find(|e| e.key.kind == TopologyKind::Edge && e.key.ordinal == seed)
            .unwrap();
        PatchDefinition {
            surface: id,
            edge: edge
                .origins
                .difference(&edge.boundary)
                .next()
                .unwrap()
                .role
                .clone(),
            continuity,
            body: None,
        }
    }
    #[test]
    fn exact_inner_trim_and_joined_cap() {
        let frame = Frame {
            origin: [0.; 3],
            x: [1., 0., 0.],
            y: [0., 1., 0.],
            z: [0., 0., 1.],
        };
        let top = Frame {
            origin: [0., 0., 8.],
            ..frame
        };
        let policy = GeometryPolicy::default();
        let id = EntityId::new();
        let loop_of = |edge, d| Loop {
            uses: vec![(edge, d)],
            vertex: None,
        };
        let build = |caps: bool| {
            let mut b = Boundary::default();
            for (i, (f, r)) in [
                (frame, 6.),
                (if caps { top } else { frame }, if caps { 6. } else { 2. }),
            ]
            .into_iter()
            .enumerate()
            {
                let p = [r, 0., f.origin[2]];
                b.vertices.push(p);
                b.edges.push(
                    brep::Edge::new(
                        Curve::Circle {
                            frame: f,
                            radius: r,
                        },
                        [i, i],
                        [p, p],
                        policy.linear_tolerance_mm,
                    )
                    .unwrap(),
                );
            }
            b.faces.push(Face {
                surface: if caps {
                    brep::Surface::Cylinder { frame, radius: 6. }
                } else {
                    brep::Surface::Plane(frame)
                },
                same_sense: true,
                loops: vec![loop_of(0, true), loop_of(1, false)],
            });
            if caps {
                b.faces.push(Face {
                    surface: brep::Surface::Plane(frame),
                    same_sense: false,
                    loops: vec![loop_of(0, false)],
                })
            }
            b.shells.push(Shell {
                faces: (0..b.faces.len()).collect(),
                reversed: false,
            });
            Surface::from_sheet(
                brep::Sheet::new(b, policy.linear_tolerance_mm, None).unwrap(),
                id,
                policy,
            )
        };
        let sheet = build(false);
        for c in [Continuity::G0, Continuity::G1, Continuity::G2] {
            let patch = sheet
                .patch_surface(&source(&sheet, id, 1, c), EntityId::new(), policy)
                .unwrap();
            assert!((patch.area_mm2() - 4. * std::f64::consts::PI).abs() < 1e-6);
            assert_eq!(patch.border_edges().len(), 1);
        }
        let open = build(true);
        let mut cap = source(&open, id, 1, Continuity::G0);
        cap.body = Some(EntityId::new());
        let solid = open.patch_join(&cap, EntityId::new(), policy).unwrap();
        assert_eq!(solid.solid_count().unwrap(), 1);
        assert!((solid.volume_mm3().unwrap() - 288. * std::f64::consts::PI).abs() < 1e-6);
    }
}
