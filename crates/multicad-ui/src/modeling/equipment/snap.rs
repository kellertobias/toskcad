//! Translate a vertical run against finite, parallel faces in plan. The
//! accepted XY is used for both the viewport outline and the host attachment.
use super::{EquipmentPanel, TerminationViewport};
use crate::{egui, localization::text};
use multicad_core::{
    document::{Document, EntityData, EntityId},
    equipment::{self, Kind, ShaftAccess, VerticalRun},
    model,
    parameters::EvaluatedParameters,
};
use multicad_precision::PortableMath as _;

type Point = [f64; 2];
const EPS: f64 = 1e-6;
const RANGE: f32 = 14.;

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn along(p: Point, axis: Point, mm: f64) -> Point {
    [p[0] + axis[0] * mm, p[1] + axis[1] * mm]
}

fn delta(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn left(axis: Point) -> Point {
    [-axis[1], axis[0]]
}

fn overlaps(a: [f64; 2], b: [f64; 2]) -> bool {
    a[0].max(b[0]) + EPS < a[1].min(b[1])
}

struct Body {
    center: Point,
    axes: [Point; 2],
    half: Point,
    z: [f64; 2],
    // Stair pieces use their walking direction as +X. Equipment fronts are -Y.
    equipment: Option<Kind>,
    doors: Vec<[f64; 2]>,
}

impl Body {
    fn equipment(
        kind: Kind,
        size: [f64; 3],
        [x, y, z]: [f64; 3],
        axis: Point,
        run: Option<&VerticalRun>,
        stops: &[(f64, bool)],
    ) -> Self {
        let [w, d, h] = size;
        let pit = run.and_then(|r| r.pit_depth_mm).unwrap_or_default();
        let room = run
            .and_then(|r| r.machine_room_height_mm)
            .unwrap_or_default();
        let rise = stops.last().map_or(0., |s| s.0);
        let doors = if run.and_then(|r| r.access) == Some(ShaftAccess::FloorHatches) {
            vec![]
        } else {
            stops
                .iter()
                .filter(|s| s.1)
                .map(|s| [z + s.0, z + s.0 + h])
                .collect()
        };
        Self {
            center: [x, y],
            axes: [axis, left(axis)],
            half: [w * 0.5, d * 0.5],
            z: [z - pit, z + rise + h + room],
            equipment: Some(kind),
            doors,
        }
    }

    fn stair(piece: &model::StairPiece) -> Self {
        let [a, b, c, _] = piece.plan_corners();
        let (low, high) = piece
            .profile
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), p| {
                (low.min(p[1]), high.max(p[1]))
            });
        Self {
            center: along(a, delta(c, a), 0.5),
            axes: [piece.along, left(piece.along)],
            half: [dot(delta(b, a), piece.along) * 0.5, piece.width_mm * 0.5],
            z: [piece.base_z_mm + low, piece.base_z_mm + high],
            equipment: None,
            doors: vec![],
        }
    }

    fn allows(&self, axis: usize, sign: f64, other: &Self) -> bool {
        let Some(kind) = self.equipment else {
            return axis == 1;
        };
        let through = matches!(
            kind,
            Kind::LiftHydraulicThrough | Kind::LiftCounterweightThrough
        );
        axis == 0
            || (sign > 0. && !through)
            || !self.doors.iter().any(|&door| overlaps(door, other.z))
    }

    // Test all separating axes, including those of a third, differently
    // rotated neighbor. Flush contacts must be allowed on both objects.
    fn clear(&self, center: Point, other: &Self) -> bool {
        if !overlaps(self.z, other.z) {
            return true;
        }
        let offset = delta(other.center, center);
        let mut touching = false;
        let mut blocked = false;
        for (a, b, sign) in [(self, other, 1.), (other, self, -1.)] {
            for (i, n) in a.axes.into_iter().enumerate() {
                let separation = dot(offset, n) * sign;
                let extent =
                    dot(n, b.axes[0]).abs() * b.half[0] + dot(n, b.axes[1]).abs() * b.half[1];
                let gap = separation.abs() - a.half[i] - extent;
                if gap > EPS {
                    return true;
                }
                if gap >= -EPS {
                    touching = true;
                    blocked |= !a.allows(i, separation, b);
                }
            }
        }
        touching && !blocked
    }
}

pub(super) struct Targets {
    source: Document,
    bodies: Vec<Body>,
}

impl Targets {
    fn collect(document: &Document, params: &EvaluatedParameters, skip: Option<EntityId>) -> Self {
        let index = multicad_core::hierarchy::Index::new(document).ok();
        let visible = |id| {
            index
                .as_ref()
                .is_none_or(|i| crate::viewport::source_visible(document, i, id).unwrap_or(false))
        };
        let mut bodies: Vec<_> = document
            .entities()
            .filter_map(|entity| {
                let EntityData::Extension { definition, .. } = &entity.data else {
                    return None;
                };
                if definition.type_id != multicad_core::symbols::INSTANCE_TYPE
                    || Some(entity.id) == skip
                {
                    return None;
                }
                let item = equipment::resolve(document, params, entity.id).ok()??;
                let kind = item.template.kind;
                if kind.preset().category != equipment::Category::Lifts || !visible(item.instance) {
                    return None;
                }
                let pose = model::resolve_instance_pose(document, item.instance, params).ok()?;
                if pose.rotation[2][2] < 1. - 1e-8 {
                    return None;
                }
                let run = item.settings.vertical.as_ref();
                let stops = match run {
                    Some(r) => r
                        .stops(document, params, item.attachment?.1.floor, item.size_mm[2])
                        .ok()?,
                    None => vec![(0., true)],
                };
                Some(Body::equipment(
                    kind,
                    item.size_mm,
                    pose.translation_mm,
                    [pose.rotation[0][0], pose.rotation[1][0]],
                    run,
                    &stops,
                ))
            })
            .collect();
        for entity in model::stairs(document) {
            if matches!(
                entity.data,
                EntityData::Feature {
                    suppressed: true,
                    ..
                }
            ) {
                continue;
            }
            let Ok(stair) = model::read_stair(document, entity.id) else {
                continue;
            };
            if !visible(stair.output.body)
                || matches!(stair.form, model::StairForm::AroundLift{lift,..} if Some(lift)==skip)
            {
                continue;
            }
            if let Ok(resolved) = model::resolve_stair(document, params, &stair) {
                bodies.extend(resolved.pieces.iter().map(Body::stair));
            }
        }
        Self {
            source: document.clone(),
            bodies,
        }
    }
}

pub(super) struct Contact {
    xy: Point,
    line: [Point; 2],
    label: &'static str,
}

impl Contact {
    pub(super) fn paint(&self, view: &TerminationViewport<'_>, z: f64) {
        let [a, b] = self.line.map(|[x, y]| [x, y, z]);
        let Some(edge) = view.camera.segment(a, b, view.rect) else {
            return;
        };
        let color = egui::Color32::from_rgb(255, 195, 70);
        view.painter
            .line_segment(edge, egui::Stroke::new(4., color));
        for p in edge {
            view.painter.circle_filled(p, 4., color);
        }
        view.painter.text(
            edge[0].lerp(edge[1], 0.5) - egui::vec2(0., 8.),
            egui::Align2::CENTER_BOTTOM,
            text(self.label),
            egui::FontId::proportional(13.),
            color,
        );
    }
}

fn nearest(
    moving: &Body,
    targets: &[Body],
    screen: impl Fn(Point) -> egui::Pos2,
) -> Option<Contact> {
    let source = screen(moving.center);
    let mut best = None;
    let mut distance = RANGE;
    for target in targets.iter().filter(|b| overlaps(b.z, moving.z)) {
        let offset = delta(moving.center, target.center);
        for (i, axis) in target.axes.into_iter().enumerate() {
            let Some(j) = moving
                .axes
                .iter()
                .position(|&a| dot(a, left(axis)).abs() < 1e-9)
            else {
                continue;
            };
            let sign = dot(offset, axis).signum();
            if !target.allows(i, sign, moving)
                || !moving.allows(j, -sign * dot(axis, moving.axes[j]), target)
            {
                continue;
            }
            let shift = sign * (target.half[i] + moving.half[j]) - dot(offset, axis);
            let aligned = along(moving.center, axis, shift);
            let pull = source.distance(screen(aligned));
            if shift.abs() > moving.half[j] || pull > distance {
                continue;
            }
            let tangent = left(axis);
            let d = dot(offset, tangent);
            let (a, b) = (target.half[1 - i], moving.half[1 - j]);
            // Near a shared midpoint or a flush end, align both coordinates.
            // Otherwise slide freely along the chosen face.
            let mut offsets = [0., a - b, b - a];
            offsets.sort_by(|x, y| (d - *x).abs().total_cmp(&(d - *y).abs()));
            for u in offsets.into_iter().chain([d]) {
                let (low, high) = ((u - b).max(-a), (u + b).min(a));
                let xy = along(aligned, tangent, u - d);
                if low + EPS >= high
                    || (u - d).abs() > b
                    || source.distance(screen(xy)) > RANGE
                    || !targets.iter().all(|body| moving.clear(xy, body))
                {
                    continue;
                }
                let face = along(target.center, axis, sign * target.half[i]);
                best = Some(Contact {
                    xy,
                    line: [along(face, tangent, low), along(face, tangent, high)],
                    label: match target.equipment {
                        None => "Stair side",
                        Some(Kind::ServiceShaft) => "Shaft face",
                        Some(_) => "Lift face",
                    },
                });
                distance = pull;
                break;
            }
        }
    }
    best
}

impl EquipmentPanel {
    pub(super) fn snap_vertical(
        &mut self,
        document: &Document,
        params: &EvaluatedParameters,
        view: &TerminationViewport<'_>,
        z: f64,
        raw: Point,
        point: &mut Point,
    ) -> Option<Contact> {
        let floor = self.floor?;
        let stops = self
            .vertical
            .as_ref()
            .map(|r| r.stops(document, params, floor, self.size[2]))
            .transpose()
            .ok()?
            .unwrap_or_else(|| vec![(0., true)]);
        let (sin, cos) = self.rotation.to_radians().portable_sin_cos();
        let moving = Body::equipment(
            self.kind,
            self.size,
            [raw[0], raw[1], z],
            [cos, sin],
            self.vertical.as_ref(),
            &stops,
        );
        if self
            .targets
            .as_ref()
            .is_none_or(|cache| &cache.source != document)
        {
            self.targets = Some(Targets::collect(document, params, self.existing));
        }
        let targets = &self.targets.as_ref()?.bodies;
        let found = nearest(&moving, targets, |[x, y]| {
            let [x, y, _] = view
                .camera
                .project([x as f32, y as f32, z as f32], view.rect);
            egui::pos2(x, y)
        });
        if let Some(snap) = &found {
            *point = snap.xy;
        } else if !targets.iter().all(|other| moving.clear(*point, other)) {
            // Grid rounding must not produce an apparent snap to a doorway.
            *point = raw;
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{camera::Camera, modeling::equipment::EquipmentCommand};
    use multicad_core::commands::{Actor, Channel};

    fn body(kind: Kind, xy: Point, axis: Point) -> Body {
        Body::equipment(
            kind,
            kind.preset().size_mm,
            [xy[0], xy[1], 0.],
            axis,
            None,
            &[(0., true)],
        )
    }
    fn find(moving: &Body, targets: &[Body]) -> Option<Point> {
        nearest(moving, targets, |[x, y]| egui::pos2(x as f32, y as f32)).map(|hit| hit.xy)
    }

    #[test]
    fn only_finite_parallel_contacts_on_clear_faces_are_accepted() {
        let right = [1., 0.];
        let left = [-1., 0.];
        let shaft = |p, axis| body(Kind::ServiceShaft, p, axis);
        let lift = [body(Kind::LiftHydraulic, [0., 0.], right)];
        assert_eq!(find(&shaft([1405., 4.], right), &lift), Some([1400., 0.]));
        assert_eq!(
            find(&shaft([1405., 302.], [0., 1.]), &lift),
            Some([1400., 300.])
        );
        assert_eq!(find(&shaft([4., 1507.], left), &lift), Some([0., 1500.]));
        for moving in [
            shaft([0., 1505.], right),      // own front to a closed back
            shaft([0., -1505.], left),      // front to front
            shaft([1406., 0.], [0., -1.]),  // own front to a side
            shaft([1406., 1501.], right),   // no common interval
            shaft([1415., 0.], right),      // outside screen tolerance
            shaft([1406., 0.], [0.8, 0.6]), // skew
        ] {
            assert_eq!(find(&moving, &lift), None);
        }
        let through = body(Kind::LiftHydraulicThrough, [0., 0.], right);
        assert_eq!(find(&shaft([0., 1505.], left), &[through]), None);
        let blocker = shaft([1550., 450.], [0.8, 0.6]);
        let [target] = lift;
        assert_eq!(find(&shaft([1406., 0.], right), &[target, blocker]), None);
    }

    #[test]
    fn a_door_blocks_only_the_levels_it_serves() {
        let axis = [1., 0.];
        let lift = [Body::equipment(
            Kind::LiftHydraulic,
            [1600., 1800., 2400.],
            [0.; 3],
            axis,
            None,
            &[(0., true), (3000., false), (6000., true)],
        )];
        let at = |z| {
            Body::equipment(
                Kind::ServiceShaft,
                [1200., 1200., 2300.],
                [0., -1504., z],
                axis,
                None,
                &[(0., true)],
            )
        };
        assert_eq!(find(&at(0.), &lift), None);
        assert_eq!(find(&at(3000.), &lift), Some([0., -1500.]));
        assert_eq!(find(&at(6000.), &lift), None);
        assert_eq!(find(&at(8400.), &lift), None);
        let mut upper = at(6000.);
        upper.center = [1407., 0.];
        assert_eq!(find(&upper, &lift), Some([1400., 0.]));
    }

    #[test]
    fn rotated_stair_accepts_its_flight_sides_but_not_its_ends() {
        let (s, [ground, upper], _, _) = crate::architecture_view::tests::building();
        let stair = model::StairDefinition {
            output: model::BodyOutput {
                body: EntityId::new(),
            },
            level: ground,
            to_level: Some(upper),
            to_pedestal: None,
            automatic_stairwell: false,
            slab_thickness: None,
            form: model::StairForm::Straight,
            start: [model::length(0.), model::length(0.)],
            direction_deg: 90.,
            width: model::length(1000.),
            risers: 16,
            going: model::length(260.),
        };
        let steps = model::resolve_stair(s.document(), s.parameters(), &stair).unwrap();
        let target = [Body::stair(&steps.pieces[0])];
        let moving = body(Kind::ServiceShaft, [1108., 2079.], [1., 0.]);
        let [x, y] = find(&moving, &target).unwrap();
        assert!((x - 1100.).abs() < EPS && (y - 2080.).abs() < EPS);
        assert_eq!(
            find(&body(Kind::ServiceShaft, [0., 4765.], [-1., 0.]), &target),
            None
        );
    }

    #[test]
    fn pointer_preview_click_and_moving_use_the_same_unrounded_rotated_contact() {
        let (mut session, [floor, _], _, _) = crate::architecture_view::tests::building();
        let mut lift = EquipmentPanel::new(session.document());
        lift.select(Kind::LiftCounterweight);
        lift.floor = Some(floor);
        lift.rotation = 31.;
        lift.size[0] = 2010.;
        lift.xy = [233., 439.];
        lift.placed = true;
        let command = lift.request(session.document()).unwrap();
        let EquipmentCommand::Place(request) = &command else {
            panic!()
        };
        let prepared = command
            .prepare(&session, Actor::local(Channel::Ui))
            .unwrap();
        session.commit(prepared.prepared).unwrap();
        let doc = session.document();
        let (sin, cos) = lift.rotation.to_radians().portable_sin_cos();
        let expected = along(lift.xy, [cos, sin], 1605.);
        let raw = along(expected, [cos, sin], 12.);
        let mut panel = EquipmentPanel::new(doc);
        panel.select(Kind::ServiceShaft);
        panel.floor = Some(floor);
        panel.rotation = 121.;
        let camera = Camera {
            roll: 0.,
            yaw: Camera::PLAN_YAW,
            pitch: std::f32::consts::FRAC_PI_2,
            scale: 0.25,
            target: [expected[0] as f32, expected[1] as f32, 0.],
            perspective: false,
        };
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 800.));
        let [x, y, _] = camera.project([raw[0] as f32, raw[1] as f32, 0.], rect);
        let ctx = egui::Context::default();
        let pick = |panel: &mut EquipmentPanel, clicked, modifiers| {
            let out = ctx.run_ui(
                egui::RawInput {
                    events: vec![egui::Event::ModifiersChanged(modifiers)],
                    ..Default::default()
                },
                |ui| {
                    panel.viewport(
                        doc,
                        TerminationViewport {
                            scene: None,
                            report: None,
                            camera,
                            rect,
                            pointer: Some(egui::pos2(x, y)),
                            clicked,
                            painter: ui.painter(),
                            section: None,
                        },
                    );
                },
            );
            let cue = out.shapes.iter().any(
                |clip| matches!(&clip.shape,egui::Shape::Text(t) if t.galley.text()=="Lift face"),
            );
            out.drop_without_applying_deltas();
            cue
        };
        assert!(pick(&mut panel, false, egui::Modifiers::NONE));
        assert!(!panel.placed);
        assert!(pick(&mut panel, true, egui::Modifiers::NONE));
        let EquipmentCommand::Place(placed) = panel.request(doc).unwrap() else {
            panic!()
        };
        let [x, y, _] = placed
            .attachment
            .resolve(doc, session.parameters())
            .unwrap()
            .pose
            .translation_mm;
        assert!((x - expected[0]).abs() < EPS && (y - expected[1]).abs() < EPS);
        panel.begin_move();
        assert!(!pick(&mut panel, true, egui::Modifiers::SHIFT));
        assert!(delta(panel.xy, raw).iter().all(|v| v.abs() < 0.001));
        panel.begin_move();
        panel.face_snap = false;
        assert!(!pick(&mut panel, true, egui::Modifiers::NONE));
        assert_eq!(panel.xy, raw.map(|v| (v / 100.).round() * 100.));
        let mut edit = EquipmentPanel::existing(doc, request.placement.record).unwrap();
        edit.begin_move();
        assert!(!pick(&mut edit, true, egui::Modifiers::NONE));
        assert!(edit.targets.as_ref().unwrap().bodies.is_empty());
    }
}
