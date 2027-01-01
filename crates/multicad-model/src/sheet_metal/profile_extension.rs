//! A developable face join grows the web or a terminal straight leg.
//! Certify the same added material in the folded solid and developed blank.
use super::{
    CutProfile, SheetLayout, curved, flat_contours, inset, polygon_edges,
    profile_cut::{project_folded_profile, transform},
    rebuild_rust_flat,
};
use crate::{GeometryBackend, ModelError, error, sheet_forming::FlatFrame};
use multicad_core::{
    document::EntityId,
    manufacturing::{PlanarContours, PlanarEdge, PlanarLoop},
    model::{CutoutFace, StripSegment},
    references::Origin,
};
use multicad_kernel::{
    BooleanOperation, CurvedEdge2d, CurvedProfile, GeometryPolicy, PlaneFrame, Solid,
};
use multicad_precision::PortableMath as _;

const EDGE: &str =
    "Extend across one free straight edge, clear of an existing bend and other openings";
const LEG: &str = "Extend a flange across the full width of its free straight end";

pub(crate) fn build_profile_extension(
    previous: &SheetLayout,
    sheet: &Solid,
    feature: EntityId,
    face: CutoutFace,
    profile: CutProfile,
    origins: &[Origin],
    policy: GeometryPolicy,
) -> Result<(Solid, SheetLayout), ModelError> {
    let fail = |message: String| error(Some(feature), message);
    if profile.backend != GeometryBackend::Rust || profile.developed {
        return Err(fail(
            "Choose a live planar sheet face for a developable extension".into(),
        ));
    }
    if !profile.geometry.holes.is_empty() {
        return Err(fail(
            "Choose one closed extension profile without openings".into(),
        ));
    }
    let thickness = previous.thickness_mm;
    let (frame, normal) = previous
        .space()
        .face_frame(face, &previous.flanges)
        .map_err(fail)?;
    let outline = project_folded_profile(&profile.geometry, frame, normal, thickness, policy)
        .map_err(fail)?;
    if outline
        .iter()
        .any(|edge| !matches!(edge, CurvedEdge2d::Line { .. }))
    {
        return Err(fail(
            "Use straight sketch edges for a sheet extension".into(),
        ));
    }

    let flat = flat_contours(previous, policy).map_err(fail)?;
    let mut next = previous.clone();
    let tolerance = policy.linear_tolerance_mm;
    let (local, developed_frame) = match face {
        CutoutFace::Base => (previous.base.clone(), FlatFrame::BASE),
        CutoutFace::Flange { index } => {
            let flange = &previous.flanges[index as usize];
            let (width, leg) = (flange.width, flange.flange.leg_mm);
            (
                CurvedProfile {
                    frame: PlaneFrame::default(),
                    outer: polygon_edges(&[[0., 0.], [width, 0.], [width, leg], [0., leg]]),
                    holes: vec![],
                },
                FlatFrame::flange(
                    flange,
                    flange.flange.leg_offset_mm(thickness, previous.k_factor),
                ),
            )
        }
    };
    let union = ProfileUnion {
        feature,
        thickness,
        origins,
        policy,
    };
    let (support, local_area) = union
        .contours(local, outline.clone())
        .map_err(|cause| fail(format!("{EDGE}. {cause}")))?;
    let added = support.area_mm2() - local_area;
    if added <= policy.minimum_feature_mm * policy.minimum_feature_mm {
        return Err(fail(format!("{EDGE}; the sketch must add material")));
    }
    let support_outer = outer(&support).map_err(fail)?;
    match face {
        CutoutFace::Base => grow_web(
            &mut next,
            support_outer,
            &outline,
            feature,
            origins,
            tolerance,
        ),
        CutoutFace::Flange { index } => {
            let flange = &mut next.flanges[index as usize];
            let length =
                leg_length(support_outer, flange.width, flange.flange.leg_mm, tolerance).ok_or(LEG);
            let Some(StripSegment::Straight { length_mm }) = flange.flange.segments.last_mut()
            else {
                return Err(fail(LEG.into()));
            };
            let length = length.map_err(|message| fail(message.into()))?;
            *length_mm = length;
            flange.flange.leg_mm = length;
            Ok(())
        }
    }
    .map_err(fail)?;

    let flat_outline = transform(
        &outline,
        |point| developed_frame.point(point),
        developed_frame.reflected(),
    )
    .map_err(fail)?;
    let (mut blank, _) = union
        .contours(planar_profile(&flat).map_err(fail)?, flat_outline)
        .map_err(|cause| fail(format!("The extension cannot unfold. {cause}")))?;
    blank.frame = flat.frame;
    let openings_unchanged = same_openings(&flat, &blank, tolerance);
    if !openings_unchanged || !matches_amount(blank.area_mm2() - flat.area_mm2(), added) {
        return Err(fail(
            "The extension would overlap the flat pattern, a bend or an existing opening".into(),
        ));
    }

    next.has_profile_extension = true;
    next.developed = None;
    next.developed_refusal = None;
    let folded = if next.flanges.is_empty() {
        rebuild_rust_flat(&mut next, feature, policy)?
    } else {
        let base_origins = next.rust_base_origins.clone().unwrap_or_default();
        inset::build(&mut next, &base_origins, policy)
            .map_err(|cause| fail(format!("{EDGE}. {cause}")))?
    };
    let before = sheet.volume_mm3().map_err(|e| fail(e.to_string()))?;
    let after = folded.volume_mm3().map_err(|e| fail(e.to_string()))?;
    if folded.solid_count().map_err(|e| fail(e.to_string()))? != 1
        || !matches_amount(after - before, added * thickness)
    {
        return Err(fail(
            "The extension does not form one sheet of the original thickness".into(),
        ));
    }
    let rebuilt_blank = flat_contours(&next, policy).map_err(fail)?;
    if !(matches_amount(rebuilt_blank.area_mm2(), blank.area_mm2())
        && same_openings(&rebuilt_blank, &blank, tolerance))
    {
        return Err(fail(
            "The folded sheet and its flat pattern disagree about the extension".into(),
        ));
    }
    next.developed = Some(blank);
    Ok((folded, next))
}

fn matches_amount(actual: f64, expected: f64) -> bool {
    (actual - expected).abs() <= 1e-6 * expected.abs().max(1.)
}

fn outer(contours: &PlanarContours) -> Result<&[PlanarEdge], String> {
    let mut wires = contours.loops.iter().filter(|wire| wire.outer);
    match (wires.next(), wires.next()) {
        (Some(wire), None) => Ok(&wire.edges),
        _ => Err("The extension must produce one connected outline".into()),
    }
}

fn planar_profile(contours: &PlanarContours) -> Result<CurvedProfile, String> {
    Ok(CurvedProfile {
        frame: PlaneFrame::default(),
        outer: outer(contours)?.iter().map(curved).collect(),
        holes: contours
            .loops
            .iter()
            .filter(|wire| !wire.outer)
            .map(|wire| wire.edges.iter().map(curved).collect())
            .collect(),
    })
}

/// Use the exact parallel-profile Boolean for both local face and flat blank.
struct ProfileUnion<'a> {
    feature: EntityId,
    thickness: f64,
    origins: &'a [Origin],
    policy: GeometryPolicy,
}

impl ProfileUnion<'_> {
    fn contours(
        &self,
        mut support: CurvedProfile,
        outline: Vec<CurvedEdge2d>,
    ) -> Result<(PlanarContours, f64), String> {
        let frame = PlaneFrame::default();
        support.frame = frame;
        let support_edges = support.outer.len() + support.holes.iter().map(Vec::len).sum::<usize>();
        let support_origins: Vec<_> = (0..support_edges)
            .map(|index| Origin {
                source: self.feature,
                role: format!("sheet.extension.support.{index}"),
            })
            .collect();
        let extrude = |profile: &CurvedProfile, origins: &[Origin]| {
            Solid::rust_extrude_normal_profile_named(
                profile,
                self.thickness,
                self.feature,
                origins,
                self.policy,
            )
            .map_err(|e| e.to_string())
        };
        let support = extrude(&support, &support_origins)?;
        let support_area = support.volume_mm3().map_err(|e| e.to_string())? / self.thickness;
        let extension = extrude(
            &CurvedProfile {
                frame,
                outer: outline,
                holes: vec![],
            },
            self.origins,
        )?;
        let combined = support
            .boolean(&extension, BooleanOperation::Union, self.policy)
            .map_err(|e| e.to_string())?
            .ok_or("The extension produced no sheet material")?;
        if combined.solid_count().map_err(|e| e.to_string())? != 1 {
            return Err("The extension must produce one connected outline".into());
        }
        let faces = combined.faces().map_err(|e| e.to_string())?;
        let mut caps = faces.iter().filter(|face| {
            face.plane.is_some_and(|(point, normal)| {
                normal[2] < -1. + 1e-9 && point[2].abs() <= self.policy.linear_tolerance_mm
            })
        });
        let (Some(face), None) = (caps.next(), caps.next()) else {
            return Err("The extension must produce one flat face".into());
        };
        let contours = combined
            .planar_face_contours(face.index, frame)
            .map_err(|e| e.to_string())?;
        Ok((contours, support_area))
    }
}

fn grow_web(
    layout: &mut SheetLayout,
    outer: &[PlanarEdge],
    outline: &[CurvedEdge2d],
    feature: EntityId,
    origins: &[Origin],
    tolerance: f64,
) -> Result<(), String> {
    let line = |edge: &CurvedEdge2d| match *edge {
        CurvedEdge2d::Line { a, b } => Ok([a, b]),
        _ => Err(EDGE.to_string()),
    };
    let old = layout
        .base
        .outer
        .iter()
        .map(line)
        .collect::<Result<Vec<_>, _>>()?;
    let new = outer
        .iter()
        .map(|edge| line(&curved(edge)))
        .collect::<Result<Vec<_>, _>>()?;
    let locations: Vec<_> = old
        .iter()
        .map(|edge| {
            new.iter()
                .position(|candidate| contains(*candidate, *edge, tolerance))
        })
        .collect();
    if locations
        .iter()
        .filter(|location| location.is_none())
        .count()
        != 1
    {
        return Err(EDGE.into());
    }
    for flange in &mut layout.flanges {
        let Some(location) = locations[flange.base_edge] else {
            return Err(EDGE.into());
        };
        // A retained hinge cannot extend or shrink with the web edge.
        if !contains(old[flange.base_edge], new[location], tolerance) {
            return Err(EDGE.into());
        }
        flange.base_edge = location;
    }
    let old_origins = layout
        .rust_base_origins
        .as_ref()
        .filter(|origins| origins.len() >= old.len())
        .ok_or("The sheet is missing its authored web edges")?;
    let authored: Vec<_> = outline.iter().map(line).collect::<Result<Vec<_>, _>>()?;
    let mut assigned = std::collections::BTreeSet::new();
    let mut edge_origins: Vec<_> = new
        .iter()
        .enumerate()
        .map(|(index, edge)| {
            locations
                .iter()
                .position(|location| *location == Some(index))
                .map(|i| old_origins[i].clone())
                .or_else(|| {
                    authored.iter().zip(origins).find_map(|(source, origin)| {
                        (contains(*source, *edge, tolerance) && assigned.insert(origin.clone()))
                            .then(|| origin.clone())
                    })
                })
                .unwrap_or_else(|| Origin {
                    source: feature,
                    role: format!("sheet.extension.edge.{index}"),
                })
        })
        .collect();
    edge_origins.extend_from_slice(&old_origins[old.len()..]);
    layout.rust_base_origins = Some(edge_origins);
    layout.base.outer = outer.iter().map(curved).collect();
    Ok(())
}

fn contains([a, b]: [[f64; 2]; 2], points: [[f64; 2]; 2], tolerance: f64) -> bool {
    let d = [b[0] - a[0], b[1] - a[1]];
    let length = d[0].portable_hypot(d[1]);
    if length <= tolerance {
        return false;
    }
    let direction = d.map(|c| c / length);
    points.into_iter().all(|p| {
        let [x, y] = [p[0] - a[0], p[1] - a[1]];
        let along = x * direction[0] + y * direction[1];
        let across = x * direction[1] - y * direction[0];
        across.abs() <= tolerance && along >= -tolerance && along <= length + tolerance
    })
}

fn leg_length(outer: &[PlanarEdge], width: f64, old: f64, tolerance: f64) -> Option<f64> {
    let length = outer
        .iter()
        .map(|edge| edge.ends().0[1])
        .fold(f64::NEG_INFINITY, f64::max);
    let points = [[0., 0.], [width, 0.], [width, length], [0., length]];
    (outer.len() == points.len()
        && length > old + tolerance
        && points.into_iter().all(|point| {
            outer.iter().any(
                |edge| matches!(edge, PlanarEdge::Line { a, .. } if near(*a, point, tolerance)),
            )
        }))
    .then_some(length)
}

fn near(a: [f64; 2], b: [f64; 2], tolerance: f64) -> bool {
    (a[0] - b[0]).portable_hypot(a[1] - b[1]) <= tolerance
}

fn same_openings(a: &PlanarContours, b: &PlanarContours, tolerance: f64) -> bool {
    let holes =
        |contours: &PlanarContours| contours.loops.iter().filter(|wire| !wire.outer).count();
    holes(a) == holes(b)
        && a.loops.iter().filter(|wire| !wire.outer).all(|wire| {
            b.loops
                .iter()
                .filter(|candidate| !candidate.outer)
                .any(|candidate| same_wire(wire, candidate, tolerance))
        })
}

fn same_wire(a: &PlanarLoop, b: &PlanarLoop, tolerance: f64) -> bool {
    if let (Some((a_center, a_radius)), Some((b_center, b_radius))) =
        (circle(a, tolerance), circle(b, tolerance))
    {
        return near(a_center, b_center, tolerance) && (a_radius - b_radius).abs() <= tolerance;
    }
    let same_edge = |a: &PlanarEdge, b: &PlanarEdge| match (a, b) {
        (PlanarEdge::Line { a: a1, b: a2 }, PlanarEdge::Line { a: b1, b: b2 }) => {
            near(*a1, *b1, tolerance) && near(*a2, *b2, tolerance)
        }
        (
            PlanarEdge::Arc {
                a: a1,
                b: a2,
                center: ac,
                sweep_rad: asw,
            },
            PlanarEdge::Arc {
                a: b1,
                b: b2,
                center: bc,
                sweep_rad: bsw,
            },
        ) => {
            near(*ac, *bc, tolerance)
                && (asw - bsw).abs() <= 1e-8
                && near(*a1, *b1, tolerance)
                && near(*a2, *b2, tolerance)
        }
        _ => false,
    };
    a.edges.len() == b.edges.len()
        && (0..b.edges.len()).any(|start| {
            a.edges
                .iter()
                .enumerate()
                .all(|(index, edge)| same_edge(edge, &b.edges[(start + index) % b.edges.len()]))
        })
}

fn circle(wire: &PlanarLoop, tolerance: f64) -> Option<([f64; 2], f64)> {
    let PlanarEdge::Arc { a, center, .. } = wire.edges.first()? else {
        return None;
    };
    let radius = (a[0] - center[0]).portable_hypot(a[1] - center[1]);
    let mut total = 0.;
    for edge in &wire.edges {
        let PlanarEdge::Arc {
            a,
            center: arc_center,
            sweep_rad,
            ..
        } = *edge
        else {
            return None;
        };
        let arc_radius = (a[0] - arc_center[0]).portable_hypot(a[1] - arc_center[1]);
        if !near(*center, arc_center, tolerance) || (radius - arc_radius).abs() > tolerance {
            return None;
        }
        total += sweep_rad;
    }
    ((total.abs() - std::f64::consts::TAU).abs() <= 1e-8).then_some((*center, radius))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Compiler, sheet_metal::bend_records};
    use multicad_core::{
        commands::{Actor, Channel, Session},
        document::{Document, Entity, EntityData},
        materials::{LibraryDefinition, Stock, StockKind, prepare_library},
        model::{
            self, BendDirection, BodyOutput, Cutout, CutoutShape, Flange, FlangeKind, PanelPlane,
            SheetBase, SheetDefinition, SheetRequest, angle, length,
        },
    };

    #[test]
    fn bent_sheet_profile_extension_grows_the_native_web_and_free_flange_end() {
        let actor = Actor::local(Channel::Ui);
        let mut session = Session::new(Document::new("Bent sheet extension").unwrap()).unwrap();
        let material = Entity::new(
            "Aluminium",
            EntityData::Material {
                density_kg_m3: None,
                color_rgba: [182, 188, 202, 255],
                section_hatch: None,
            },
        );
        let stock = LibraryDefinition::Stock(Stock {
            material: material.id,
            paneling: None,
            specification: StockKind::Sheet {
                thickness_mm: 2.,
                length_mm: 1000.,
                width_mm: 500.,
                inside_bend_radius_mm: 2.,
                k_factor: 0.4,
            },
        })
        .entity(EntityId::new(), "Aluminium 2 mm")
        .unwrap();
        let request = SheetRequest::new(
            "Bent sheet",
            SheetDefinition {
                output: BodyOutput {
                    body: EntityId::new(),
                },
                stock: stock.id,
                placement: None,
                base: SheetBase::Rectangle {
                    plane: PanelPlane::Xy,
                    origin: [length(0.), length(0.), length(0.)],
                    length: length(200.),
                    width: length(100.),
                },
                reverse: false,
                inside_radius: None,
                k_factor: None,
                flanges: vec![Flange {
                    edge: 0,
                    kind: FlangeKind::Bend { angle: angle(90.) },
                    direction: BendDirection::Up,
                    length: length(35.),
                    inside_radius: None,
                    start_inset: None,
                    end_inset: None,
                    relief: None,
                }],
                cutouts: vec![Cutout {
                    face: CutoutFace::Base,
                    shape: CutoutShape::Circle {
                        center: [length(90.), length(50.)],
                        diameter: length(10.),
                    },
                }],
                welds: vec![],
                etchings: vec![],
                fasteners: vec![],
            },
        );
        session
            .commit(prepare_library(&session, 0, actor.clone(), &[material, stock]).unwrap())
            .unwrap();
        let prepared = model::prepare_sheet(&session, session.revision(), actor, &request).unwrap();
        let feature = request.feature;
        let compiler = Compiler {
            omit_display: true,
            ..Default::default()
        };
        let model = compiler
            .compile_with_backend(
                prepared.prepared.document(),
                session.revision() + 1,
                GeometryBackend::Rust,
                None,
            )
            .unwrap();
        let initial = &model.snapshot().sheet_layouts[&feature];
        let initial_solid = model.solid(feature).unwrap();
        let policy = compiler.policy;
        let add = |layout: &SheetLayout, solid: &Solid, face, points: [[f64; 2]; 4]| {
            let (frame, _) = layout.space().face_frame(face, &layout.flanges).unwrap();
            let feature = EntityId::new();
            let origins = (0..4)
                .map(|index| Origin {
                    source: EntityId::new(),
                    role: format!("line.{index}"),
                })
                .collect::<Vec<_>>();
            build_profile_extension(
                layout,
                solid,
                feature,
                face,
                CutProfile {
                    geometry: CurvedProfile {
                        frame,
                        outer: polygon_edges(&points),
                        holes: vec![],
                    },
                    developed: false,
                    backend: GeometryBackend::Rust,
                },
                &origins,
                policy,
            )
        };
        let crossing = add(
            initial,
            initial_solid,
            CutoutFace::Base,
            [[60., -15.], [140., -15.], [140., 25.], [60., 25.]],
        )
        .err()
        .unwrap();
        assert!(
            crossing.message.contains("free straight edge"),
            "{crossing}"
        );
        assert!(crossing.message.contains("existing bend"), "{crossing}");

        let (web_solid, web) = add(
            initial,
            initial_solid,
            CutoutFace::Base,
            [[60., 80.], [140., 80.], [140., 125.], [60., 125.]],
        )
        .unwrap();
        let (leg_solid, leg) = add(
            &web,
            &web_solid,
            CutoutFace::Flange { index: 0 },
            [[0., 33.], [200., 33.], [200., 45.], [0., 45.]],
        )
        .unwrap();
        let before = flat_contours(initial, policy).unwrap();
        for (solid, layout, expected) in [(&web_solid, &web, 2000.), (&leg_solid, &leg, 4000.)] {
            let flat = flat_contours(layout, policy).unwrap();
            assert!(same_openings(&before, &flat, policy.linear_tolerance_mm));
            let gained = flat.area_mm2() - before.area_mm2();
            assert!(matches_amount(gained, expected), "{gained}");
            let volume = solid.volume_mm3().unwrap() - initial_solid.volume_mm3().unwrap();
            assert!(
                matches_amount(volume, expected * initial.thickness_mm),
                "{volume}"
            );
            assert_eq!(solid.solid_count().unwrap(), 1);
            assert_eq!(bend_records(layout), bend_records(initial));
        }
    }
}
