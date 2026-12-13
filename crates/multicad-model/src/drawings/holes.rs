//! Resolve the picked native rim against current feature history. A circular
//! projection alone is never evidence of a drilled or threaded hole.
use super::*;
use multicad_core::{
    inspection::GeometryReference,
    model::{self, ResolvedThread, ThreadFamily, ThreadHand},
    parameters::{self, EvaluatedParameters},
    references::AnalyticGeometry,
};
use std::cell::{OnceCell, RefCell};

pub(super) struct Catalog<'a> {
    document: &'a Document,
    parameters: OnceCell<Option<EvaluatedParameters>>,
    drills: RefCell<BTreeMap<EntityId, Vec<model::ResolvedHole>>>,
}
fn number(x: f64) -> String {
    let s = format!("{x:.6}");
    s.trim_end_matches('0').trim_end_matches('.').into()
}
fn drill(d: f64, depth: Option<f64>) -> String {
    let end = depth.map_or_else(|| "THRU".into(), |x| format!("{} DEEP", number(x)));
    format!("Ø{} {end}", number(d))
}
fn thread(feature: EntityId, family: ThreadFamily, t: &ResolvedThread) -> HoleDetails {
    let diameter_mm = t.nominal_major_radius_mm * 2.;
    let mut name = if let Some(pipe) = &t.pipe {
        pipe.designation.clone()
    } else if let Some(npt) = &t.npt {
        npt.designation.clone()
    } else if let Some(fit) = &t.fit {
        fit.designation.clone()
    } else {
        let prefix = match family {
            ThreadFamily::IsoMetric => "M".into(),
            ThreadFamily::Trapezoidal => "Tr".into(),
            _ => format!("{} Ø", family.label()),
        };
        format!("{prefix}{} x {}", number(diameter_mm), number(t.pitch_mm))
    };
    if t.hand == ThreadHand::Left {
        name.push_str(" LH");
    }
    if t.starts > 1 {
        name.push_str(&format!(" {} STARTS", t.starts));
    }
    HoleDetails {
        feature,
        diameter_mm,
        text: format!("{name}  {} DEEP", number(t.length_mm)),
    }
}
fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}
impl<'a> Catalog<'a> {
    pub(super) fn new(document: &'a Document) -> Self {
        Self {
            document,
            parameters: OnceCell::new(),
            drills: RefCell::default(),
        }
    }
    pub(super) fn included(
        &self,
        model: &Model,
        page: &Page,
        view: &DrawingView,
        source: EntityId,
    ) -> bool {
        let part = model
            .snapshot()
            .occurrences
            .get(&source)
            .map_or(source, |o| o.component);
        view.kind == ViewKind::Projection
            && view_parts(self.document, view).contains(&part)
            && page
                .part_filter(view.id)
                .is_none_or(|f| f.shows(self.document, part))
    }

    pub(super) fn lookup(
        &self,
        model: &Model,
        edge: &GeometryReference,
        geometry: AnalyticGeometry,
    ) -> Option<HoleDetails> {
        let AnalyticGeometry::CircularArc {
            frame,
            radius_mm,
            sweep_rad,
            ..
        } = geometry
        else {
            return None;
        };
        if (sweep_rad.abs() - std::f64::consts::TAU).abs() > 1e-6 {
            return None;
        }
        let snapshot = model.snapshot();
        let doc = self.document;
        let (part, pose) = snapshot
            .occurrences
            .get(&edge.source)
            .map_or((edge.source, model::RigidPose::default()), |o| {
                (o.component, o.pose)
            });
        let EntityData::Part { features, .. } = &doc.get(part)?.data else {
            return None;
        };
        let p = self
            .parameters
            .get_or_init(|| parameters::evaluate(doc).ok())
            .as_ref()?;
        let local = pose.inverse().ok()?;
        let center = local.point(frame.origin_mm);
        let normal = local.vector(frame.normal());
        let on_axis = |entry: [f64; 3], axis: [f64; 3]| {
            let d = std::array::from_fn(|i| center[i] - entry[i]);
            let axial = multicad_core::sketch::dot(d, axis);
            let projected = std::array::from_fn(|i| entry[i] + axis[i] * axial);
            distance(projected, center) < 1e-5
                && multicad_core::sketch::dot(normal, axis).abs() > 1. - 1e-8
        };
        let buried = model.solid(part).and_then(|s| s.buried_thread_mouths());
        let mut threads = Vec::new();
        let mut matches = Vec::new();
        for &id in features {
            let EntityData::Feature {
                definition,
                suppressed: false,
                ..
            } = &doc.get(id)?.data
            else {
                continue;
            };
            match definition.type_id.as_str() {
                model::MACHINING_CUT_TYPE => {
                    let Some(origin) = edge
                        .intent
                        .origins
                        .iter()
                        .find(|o| o.source == id && o.role.starts_with("machining."))
                    else {
                        continue;
                    };
                    let cut = model::read_machining_cut(doc, id).ok()?;

                    let index: usize = origin
                        .role
                        .strip_prefix(&format!("machining.{}.", cut.operation))?
                        .strip_suffix(".0")?
                        .parse()
                        .ok()?;
                    let mut drills = self.drills.borrow_mut();
                    if let std::collections::btree_map::Entry::Vacant(slot) = drills.entry(id) {
                        let op = model::read_machining(doc, cut.operation).ok()?;
                        if op.suppressed {
                            continue;
                        }
                        slot.insert(
                            model::resolve_machining_before(doc, p, &op, part, Some(id))
                                .ok()?
                                .holes,
                        );
                    }
                    let hole = drills.get(&id)?.get(index)?;
                    let exit =
                        std::array::from_fn(|i| hole.center[i] + hole.axis[i] * hole.depth_mm);
                    if (hole.diameter_mm - 2. * radius_mm).abs() < 1e-5
                        && on_axis(hole.center, hole.axis)
                        && (distance(center, hole.center) < 1e-5
                            || (hole.through && distance(center, exit) < 1e-5))
                    {
                        matches.push(HoleDetails {
                            feature: id,
                            diameter_mm: hole.diameter_mm,
                            text: drill(hole.diameter_mm, (!hole.through).then_some(hole.depth_mm)),
                        });
                    }
                }
                model::THREAD_TYPE => {
                    let def = model::read_thread(doc, id).ok()?;
                    if def.mode != model::ThreadMode::CutInternal {
                        continue;
                    }
                    let t = def.parameters.resolve(p, def.mode).ok()?;
                    let end =
                        std::array::from_fn(|i| t.frame.origin[i] + t.length_mm * t.frame.n[i]);
                    let mouth = buried.is_some_and(|(source, points, r)| {
                        source == id
                            && (radius_mm - r).abs() < 1e-5
                            && points.iter().any(|&p| distance(p, center) < 1e-5)
                    });
                    if mouth
                        || (on_axis(t.frame.origin, t.frame.n)
                            && (distance(t.frame.origin, center) < 1e-5
                                || distance(end, center) < 1e-5)
                            && radius_mm <= t.major_radius_mm + 1e-5
                            && radius_mm >= t.major_radius_mm - 1.5 * t.pitch_mm)
                    {
                        threads.push(thread(id, def.parameters.family, &t));
                    }
                }
                model::CONNECTION_RECEIVER_TYPE => {
                    if !edge.intent.origins.iter().any(|o| o.source == id) {
                        continue;
                    }
                    let def = model::read_connection_receiver(doc, id).ok()?;
                    let topology = snapshot
                        .shapes
                        .iter()
                        .map(|(id, s)| (*id, s.topology.clone()))
                        .collect();
                    let revision = snapshot.stamp.revision;
                    let receiver = def.resolve_current(doc, p, revision, &topology).ok()?;
                    let placement = def.local_pose(doc, p, revision, &topology).ok()?;
                    if !on_axis(placement.translation_mm, placement.vector([0., 0., 1.])) {
                        continue;
                    }
                    if let (model::ConnectionReceiverCut::Tapped { thread: spec }, Some(t)) =
                        (&def.cut, &receiver.thread)
                    {
                        matches.push(thread(id, spec.family, t));
                    } else if (radius_mm * 2. - receiver.diameter_mm).abs() < 1e-5 {
                        matches.push(HoleDetails {
                            feature: id,
                            diameter_mm: receiver.diameter_mm,
                            text: drill(receiver.diameter_mm, receiver.depth_mm),
                        });
                    }
                }
                _ => {}
            }
        }
        match threads.len() {
            0 => (matches.len() == 1).then(|| matches.remove(0)),
            1 => threads.pop(),
            _ => None,
        }
    }
}
