//! Model → Metal → Frame (CAD-440): draw a frame of profile stock as lines.
//!
//! The form holds a working copy of the `weldment.frame` source. Clicks on
//! the drawing plane add nodes and members (snapping to nodes and 15°
//! steps); typed segments add polar nodes whose length keeps any
//! `=$parameter`, at an angle relative to the previous member. Joints are
//! derived by the core at every node and drawn as badges; clicking a node
//! opens its joint editor. Clicking a leg corner also opens a dropdown at
//! the corner listing its constructions: arrow keys cycle and preview the
//! highlighted one, Enter applies it as the node's joint override, Esc
//! restores the previous joint. Nothing is written until Apply, which commits
//! one `prepare_frame` transaction; Discard keeps the source.
use super::{
    FormStamp, OutlineKey, PreviewState, TerminationViewport,
    dimension::DimensionField,
    form::{self, FormAction, ModelEvent, ModelRequest},
    gizmo::PlacementViewport,
    member_placement::{MemberPlacement, Pose},
    value_entry::format_number,
};
use crate::{camera::Camera, controls, egui};
use multicad_core::{
    commands::{Actor, Session},
    document::{Document, EntityId},
    model::{
        self, ChainSegment, ConnectionKind, FrameCorner, FrameDefinition, FrameFastener,
        FrameMemberRequest, FramePlane, FrameRequest, FrameSide, JointOverride, ModelPrepared,
        NodeJoint, NodePosition, ProfileConnectionKind, angle, length,
    },
    parameters::{EvaluatedParameters, Unit},
    sketch::Frame,
};
use multicad_precision::PortableMath as _;
use std::collections::BTreeMap;

const PICK_PX: f32 = 9.;
const NO_PLANE: &str =
    "That click does not hit the drawing plane; turn the view toward it or choose another plane";
fn distance3(a: [f64; 3], b: [f64; 3]) -> f64 {
    let d: [f64; 3] = std::array::from_fn(|i| b[i] - a[i]);
    multicad_core::sketch::dot(d, d).sqrt()
}
const ANGLE_STEP_DEG: f64 = 15.;
const ANGLE_SNAP_DEG: f64 = 4.;

/// The typed frame intent sent to native preview and Apply.
#[derive(Clone, Debug)]
pub struct FrameCommand {
    pub request: FrameRequest,
    pub editing: bool,
}
impl FrameCommand {
    pub(super) fn prepare(&self, session: &Session, actor: Actor) -> Result<ModelPrepared, String> {
        model::prepare_frame(session, session.revision(), actor, &self.request)
            .map_err(|e| e.to_string())
    }
    /// Whether `feature` is a member feature of the edited frame.
    pub(super) fn edits(&self, document: &Document, feature: EntityId) -> bool {
        self.editing
            && model::frame_member_features(document, self.request.frame)
                .iter()
                .any(|(_, f)| *f == feature)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DrawPlane {
    Top,
    Front,
    Side,
}
impl DrawPlane {
    const ALL: [Self; 3] = [Self::Top, Self::Front, Self::Side];
    fn label(self) -> &'static str {
        match self {
            Self::Top => "Top (XY)",
            Self::Front => "Front (XZ)",
            Self::Side => "Side (YZ)",
        }
    }
    fn plane(self) -> FramePlane {
        let mut plane = FramePlane::xy();
        (plane.u, plane.normal) = match self {
            Self::Top => ([1., 0., 0.], [0., 0., 1.]),
            Self::Front => ([1., 0., 0.], [0., -1., 0.]),
            Self::Side => ([0., 1., 0.], [1., 0., 0.]),
        };
        plane
    }
}
/// Planes a frame can be drawn on: the three datum planes, each level at
/// its elevation (kept as its own dimension, so a parameter-driven level
/// moves the frame), and every work or sketch plane of the document.
pub(crate) fn plane_choices(document: &Document) -> Vec<(String, FramePlane)> {
    let mut out: Vec<(String, FramePlane)> = DrawPlane::ALL
        .into_iter()
        .map(|p| (p.label().to_owned(), p.plane()))
        .collect();
    for level in model::levels(document) {
        if let Ok(definition) = model::read_level(document, level.id) {
            let mut plane = DrawPlane::Top.plane();
            plane.origin[2] = definition.elevation.clone();
            out.push((format!("Level {}", level.name), plane));
        }
    }
    for entity in document.entities() {
        if let multicad_core::document::EntityData::Plane {
            origin_mm, normal, ..
        } = &entity.data
        {
            let n = *normal;
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            if len < 1e-12 {
                continue;
            }
            let n = n.map(|c| c / len);
            // u: world X square to the normal, or world Y for planes facing X.
            let seed = if n[0].abs() > 0.9 {
                [0., 1., 0.]
            } else {
                [1., 0., 0.]
            };
            let d = seed[0] * n[0] + seed[1] * n[1] + seed[2] * n[2];
            let u = [seed[0] - d * n[0], seed[1] - d * n[1], seed[2] - d * n[2]];
            let ul = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt();
            out.push((
                format!("Plane {}", entity.name),
                FramePlane {
                    origin: origin_mm.map(length),
                    u: u.map(|c| c / ul),
                    normal: n,
                },
            ));
        }
    }
    out
}
const SIDES: [(FrameSide, &str); 6] = [
    (FrameSide::Inner, "Inner edge on the line"),
    (FrameSide::Outer, "Outer edge on the line"),
    (FrameSide::Center, "Centered on the line"),
    (FrameSide::Left, "Left of the line"),
    (FrameSide::Right, "Right of the line"),
    (FrameSide::Centroid, "Centroid on the line"),
];
fn side_label(side: FrameSide) -> &'static str {
    SIDES
        .iter()
        .find(|(s, _)| *s == side)
        .map_or("Centered on the line", |(_, l)| l)
}

/// What a joint report was computed for: the form state, the document
/// revision, and a node being moved with its rounded position.
type ReportKey = (u64, u64, Option<(EntityId, [i64; 3])>);

/// The corner dropdown open at a leg corner.
#[derive(Clone, Debug, PartialEq)]
struct CornerMenu {
    node: EntityId,
    highlighted: usize,
    /// The node's override when the dropdown opened, restored by Esc.
    before: Option<JointOverride>,
}

#[derive(Default)]
struct FrameViewportOverlay {
    nodes: BTreeMap<EntityId, [f64; 3]>,
    probe: Option<(EntityId, [f64; 3])>,
}

pub struct FramePanel {
    stamp: FormStamp,
    frame: EntityId,
    name: String,
    editing: bool,
    definition: FrameDefinition,
    stock: Option<EntityId>,
    /// Feature and Part ids of members new in this edit, created once so
    /// Preview and Apply commit the same identities.
    new_members: BTreeMap<EntityId, FrameMemberRequest>,
    /// Member names of applied members, for labels.
    names: BTreeMap<EntityId, String>,
    drawing: bool,
    first_point_entry: crate::point_entry::PlanPointEntry,
    /// The next viewport click picks a planar face as the drawing plane.
    picking_face: bool,
    face_label: Option<String>,
    /// The nodes of the chain being drawn, with the member that reached each.
    chain: Vec<(EntityId, Option<EntityId>)>,
    hover: Option<[f64; 2]>,
    moving: Option<EntityId>,
    selected_node: Option<EntityId>,
    selected_member: Option<EntityId>,
    corner_menu: Option<CornerMenu>,
    /// New members run along the frame plane's normal (legs).
    z_lock: bool,
    /// A temporary drawing plane through two members, with its label.
    temp_plane: Option<(Frame, String)>,
    /// The pointer's point in the world while drawing or moving.
    hover_world: Option<[f64; 3]>,
    /// World-space presentation from the last interactive viewport pass.
    viewport_overlay: FrameViewportOverlay,
    start: [DimensionField; 2],
    segment_length: DimensionField,
    segment_angle: DimensionField,
    gap_text: String,
    report: Option<(ReportKey, Result<Vec<NodeJoint>, String>)>,
    /// Placed section outlines at both ends of every member, from the
    /// same candidate the badges come from.
    sections: Vec<[Vec<[f64; 3]>; 2]>,
    dragging: bool,
    drag_from: Option<[f64; 2]>,
    error: Option<String>,
    counter: usize,
    direct_member: Option<EntityId>,
    placement: MemberPlacement,
}

impl FramePanel {
    pub fn new(document: &Document, name: String) -> Result<Self, String> {
        let mut definition = FrameDefinition::new(DrawPlane::Top.plane());
        definition.side = FrameSide::Inner;
        let stock = super::weldment::profile_stock_specs(document, false)
            .first()
            .map(|s| s.0);
        Self::with(name, EntityId::new(), definition, stock, false)
    }
    fn with(
        name: String,
        frame: EntityId,
        definition: FrameDefinition,
        stock: Option<EntityId>,
        editing: bool,
    ) -> Result<Self, String> {
        let field = |v: f64, unit: &'static str| {
            DimensionField::from_dimension(
                &multicad_core::constraint_sketch::Dimension::Literal {
                    value: v,
                    unit: unit.into(),
                },
                unit,
            )
        };
        Ok(Self {
            stamp: FormStamp::new(),
            frame,
            name,
            editing,
            definition,
            stock,
            new_members: BTreeMap::new(),
            names: BTreeMap::new(),
            drawing: false,
            first_point_entry: Default::default(),
            chain: vec![],
            hover: None,
            moving: None,
            selected_node: None,
            selected_member: None,
            corner_menu: None,
            z_lock: false,
            temp_plane: None,
            hover_world: None,
            viewport_overlay: FrameViewportOverlay::default(),
            start: [field(0., "mm")?, field(0., "mm")?],
            segment_length: field(1000., "mm")?,
            segment_angle: field(0., "deg")?,
            gap_text: String::new(),
            report: None,
            sections: vec![],
            dragging: false,
            drag_from: None,
            error: None,
            counter: 0,
            direct_member: None,
            placement: MemberPlacement::default(),
            picking_face: false,
            face_label: None,
        })
    }
    /// Reopen the frame that member `feature` belongs to.
    pub fn existing(document: &Document, feature: EntityId) -> Result<Self, String> {
        let member = model::read_member(document, feature).map_err(|e| e.to_string())?;
        let model::MemberPath::FrameMember { frame, .. } = member.path else {
            return Err("This member is not part of a frame".into());
        };
        let definition = model::read_frame(document, frame).map_err(|e| e.to_string())?;
        let name = document
            .get(frame)
            .map(|e| e.name.clone())
            .unwrap_or_default();
        let mut panel = Self::with(name, frame, definition, Some(member.stock), true)?;
        for (m, f) in model::frame_member_features(document, frame) {
            if let Ok(source) = model::read_member(document, f) {
                let part = document
                    .get(source.output.body)
                    .map(|e| e.name.clone())
                    .unwrap_or_default();
                panel.names.insert(m, part);
            }
        }
        panel.counter = panel.names.len();
        Ok(panel)
    }
    pub fn stamp(&self) -> FormStamp {
        self.stamp
    }
    pub(crate) fn inspector_title(&self) -> &'static str {
        if self.editing { "Edit frame" } else { "Frame" }
    }
    pub fn label(&self) -> &'static str {
        if self.editing { "Edit frame" } else { "Frame" }
    }
    pub(super) fn select_stock(&mut self, stock: EntityId) {
        self.stock = Some(stock);
        if let Some(request) = self
            .direct_member
            .and_then(|id| self.new_members.get_mut(&id))
        {
            request.stock = stock;
        }
        self.changed();
    }
    fn changed(&mut self) {
        self.stamp.changed();
        self.error = None;
    }
    fn member_name(&self, member: EntityId) -> String {
        self.new_members
            .get(&member)
            .map(|r| r.name.clone())
            .or_else(|| self.names.get(&member).cloned())
            .unwrap_or_else(|| "Member".into())
    }
    fn begin_direct_member(&mut self, existing: Option<EntityId>) -> Result<(), String> {
        let member = if let Some(member) = existing {
            member
        } else {
            if self.stock.is_none() {
                return Err("Choose profile stock before placing a member".into());
            }
            let start = self.definition.add_node(NodePosition::Absolute {
                u: length(0.),
                v: length(0.),
                w: None,
            });
            let end = self.definition.add_node(NodePosition::Absolute {
                u: length(1000.),
                v: length(0.),
                w: None,
            });
            let id = self.definition.add_member(start, end);
            self.definition.members.last_mut().expect("new member").side = Some(FrameSide::Center);
            self.register(id)?;
            self.changed();
            id
        };
        self.direct_member = Some(member);
        self.placement = MemberPlacement::default();
        self.selected_member = Some(member);
        self.selected_node = None;
        self.drawing = false;
        self.moving = None;
        self.chain.clear();
        self.hover_world = None;
        self.viewport_overlay.probe = None;
        self.dismiss_corner_menu();
        Ok(())
    }
    fn placement_pose(
        &self,
        document: &Document,
        parameters: &EvaluatedParameters,
    ) -> Result<Pose, String> {
        let member = self
            .direct_member
            .and_then(|id| self.definition.member(id))
            .ok_or("Choose a frame member")?;
        let evaluated = self
            .definition
            .evaluate(parameters)
            .map_err(|error| error.to_string())?;
        let rotation = model::frame_member_feature(document, self.frame, member.id)
            .and_then(|feature| model::read_member(document, feature).ok())
            .and_then(|source| source.rotation);
        let mut roll_deg = 0.;
        for dimension in member.roll.iter().chain(rotation.iter()) {
            roll_deg += dimension.value_in(Unit::Degree, Some(parameters))?;
        }
        Ok(Pose {
            points: [evaluated.nodes[&member.start], evaluated.nodes[&member.end]],
            roll_deg,
            reference: Some([self.definition.plane.u, self.definition.plane.normal]),
        })
    }
    fn apply_placement(
        &mut self,
        before: Pose,
        after: Pose,
        parameters: &EvaluatedParameters,
    ) -> Result<(), String> {
        let id = self.direct_member.ok_or("Choose a frame member")?;
        let member = self.definition.member(id).ok_or("Choose a frame member")?;
        let evaluated = self
            .definition
            .evaluate(parameters)
            .map_err(|error| error.to_string())?;
        let nodes = [member.start, member.end];
        let mut draft = self.definition.clone();
        let delta = after.roll_deg - before.roll_deg;
        if delta != 0. {
            let previous = member
                .roll
                .as_ref()
                .map(|value| value.value_in(Unit::Degree, Some(parameters)))
                .transpose()?
                .unwrap_or(0.);
            draft
                .members
                .iter_mut()
                .find(|member| member.id == id)
                .expect("member retained")
                .roll = Some(angle(previous + delta));
        }
        let same_point = |a: [f64; 3], b: [f64; 3]| {
            let scale = a.into_iter().chain(b).map(f64::abs).fold(1., f64::max);
            distance3(a, b) <= 1e-8 + 16. * f64::EPSILON * scale
        };
        let moved = std::array::from_fn(|i| !same_point(before.points[i], after.points[i]));
        let linked = nodes.map(|id| {
            draft.node(id).is_some_and(|node| {
                matches!(
                    node.position,
                    NodePosition::Polar { .. } | NodePosition::Along { .. }
                )
            })
        });
        let place = |absolute: [bool; 2]| -> Result<FrameDefinition, String> {
            let mut next = draft.clone();
            for (i, node) in nodes.into_iter().enumerate() {
                if absolute[i] {
                    let [u, v, w] = draft.plane_coordinates(&evaluated, after.points[i]);
                    next.set_node(
                        node,
                        NodePosition::Absolute {
                            u: length(u),
                            v: length(v),
                            w: (w != 0.).then(|| length(w)),
                        },
                    )
                    .map_err(|error| error.to_string())?;
                }
            }
            let solved = next
                .evaluate(parameters)
                .map_err(|error| error.to_string())?;
            if (0..2).any(|i| !same_point(solved.nodes[&nodes[i]], after.points[i])) {
                return Err("The frame endpoints could not reach the requested positions".into());
            }
            Ok(next)
        };
        let next = match moved {
            // A rigid translation may still satisfy one endpoint's Polar or
            // Along definition. Keep the link when just one edit is enough.
            [true, true] => [([true, false], linked[1]), ([false, true], linked[0])]
                .into_iter()
                .filter(|&(_, preserve_link)| preserve_link)
                .find_map(|(positions, _)| place(positions).ok())
                .map_or_else(|| place(moved), Ok),
            _ => place(moved).or_else(|error| {
                let fixed_link = (0..2).any(|i| !moved[i] && linked[i]);
                if moved.contains(&true) && fixed_link {
                    place([true, true])
                } else {
                    Err(error)
                }
            }),
        }?;
        self.definition = next;
        self.changed();
        Ok(())
    }
    pub(super) fn placement_active(&self) -> bool {
        self.direct_member.is_some()
    }
    pub(super) fn placement_dragging(&self) -> bool {
        self.placement_active() && self.placement.dragging()
    }
    pub(super) fn placement_fit(
        &mut self,
        session: &Session,
        camera: crate::camera::Camera,
        rect: egui::Rect,
    ) -> Option<[[f64; 3]; 2]> {
        let pose = self
            .placement_pose(session.document(), session.parameters())
            .ok()?;
        self.placement.take_fit(pose, camera, rect)
    }
    pub(super) fn placement_viewport(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        input: &PlacementViewport<'_>,
        references: super::MemberPlacementReferences,
    ) -> (bool, bool) {
        let Ok(pose) = self.placement_pose(session.document(), session.parameters()) else {
            return (false, false);
        };
        let document = session.document();
        let excluded_part = self
            .direct_member
            .and_then(|member| model::frame_member_feature(document, self.frame, member))
            .and_then(|feature| model::read_member(document, feature).ok())
            .map(|member| member.output.body);
        let references = super::MemberPlacementReferences {
            excluded_part,
            ..references
        };
        match self
            .placement
            .viewport(ui, input, session.parameters(), pose, references)
        {
            Ok(edit) => {
                if let Some(after) = edit.pose {
                    match self.apply_placement(pose, after, session.parameters()) {
                        Ok(()) => {
                            self.viewport_overlay.nodes = self
                                .positions(&self.definition, session.parameters())
                                .unwrap_or_default();
                            return (true, edit.owned);
                        }
                        Err(error) => self.error = Some(error),
                    }
                }
                (false, edit.owned)
            }
            Err(error) => {
                self.error = Some(error);
                (false, true)
            }
        }
    }

    pub fn request(&self, document: &Document, enabled: bool) -> Result<FrameCommand, String> {
        self.request_for(&self.definition, document, enabled)
    }
    fn request_for(
        &self,
        definition: &FrameDefinition,
        document: &Document,
        enabled: bool,
    ) -> Result<FrameCommand, String> {
        if !enabled {
            return Err("Native modeling is unavailable".into());
        }
        if self.name.trim().is_empty() {
            return Err("Name the frame".into());
        }
        if definition.members.is_empty() {
            return Err("Draw at least one member: click two points or type a segment".into());
        }
        for m in self.new_members.values() {
            model::read_profile_stock(document, m.stock).map_err(|e| e.to_string())?;
        }
        Ok(FrameCommand {
            request: FrameRequest {
                frame: self.frame,
                name: self.name.trim().into(),
                definition: definition.clone(),
                members: definition
                    .members
                    .iter()
                    .filter_map(|m| self.new_members.get(&m.id).cloned())
                    .collect(),
            },
            editing: self.editing,
        })
    }
    pub fn model_request(
        &self,
        document: &Document,
        enabled: bool,
    ) -> Result<ModelRequest, String> {
        Ok(ModelRequest::Frame(Box::new(
            self.request(document, enabled)?,
        )))
    }

    // --- Geometry ------------------------------------------------------------

    fn plane_frame(&self, parameters: &EvaluatedParameters) -> Frame {
        let p = &self.definition.plane;
        let origin = std::array::from_fn(|i| {
            p.origin[i]
                .value_in(Unit::Millimeter, Some(parameters))
                .unwrap_or(0.)
        });
        Frame {
            origin,
            u: p.u,
            v: p.v(),
            n: p.normal,
        }
    }
    fn positions(
        &self,
        definition: &FrameDefinition,
        parameters: &EvaluatedParameters,
    ) -> Option<BTreeMap<EntityId, [f64; 3]>> {
        definition.evaluate(parameters).ok().map(|f| f.nodes)
    }
    fn to_plane(frame: &Frame, p: [f64; 3]) -> [f64; 2] {
        let d = [
            p[0] - frame.origin[0],
            p[1] - frame.origin[1],
            p[2] - frame.origin[2],
        ];
        let dot = |a: [f64; 3]| d[0] * a[0] + d[1] * a[1] + d[2] * a[2];
        [dot(frame.u), dot(frame.v)]
    }
    /// The in-plane direction of the last chain member, in degrees.
    fn last_angle(&self, parameters: &EvaluatedParameters) -> Option<f64> {
        let (_, member) = self.chain.last()?;
        let m = self.definition.member((*member)?)?;
        let frame = self.plane_frame(parameters);
        let nodes = self.positions(&self.definition, parameters)?;
        let (a, b) = (
            Self::to_plane(&frame, nodes[&m.start]),
            Self::to_plane(&frame, nodes[&m.end]),
        );
        Some((b[1] - a[1]).portable_atan2(b[0] - a[0]).to_degrees())
    }
    fn snap(
        &self,
        raw: [f64; 2],
        nodes: &[(EntityId, [f64; 2])],
        last: Option<[f64; 2]>,
        directions: &[f64],
        tolerance: f64,
    ) -> ([f64; 2], Option<EntityId>) {
        if let Some((id, p)) = nodes
            .iter()
            .map(|(id, p)| (id, p, (p[0] - raw[0]).portable_hypot(p[1] - raw[1])))
            .filter(|(.., d)| *d <= tolerance)
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(id, p, _)| (*id, *p))
        {
            return (p, Some(id));
        }
        if let Some(l) = last {
            let (dx, dy) = (raw[0] - l[0], raw[1] - l[1]);
            let r = dx.portable_hypot(dy);
            let a = dy.portable_atan2(dx).to_degrees();
            // 15° steps from the plane axes and from every member drawn
            // (which includes parallel and perpendicular to each), and the
            // exact directions of existing members.
            let wrap = |d: f64| (d + 540.).rem_euclid(360.) - 180.;
            let step = std::iter::once(0.)
                .chain(directions.iter().copied())
                .map(|base| base + (wrap(a - base) / ANGLE_STEP_DEG).round() * ANGLE_STEP_DEG)
                .min_by(|x, y| wrap(a - x).abs().total_cmp(&wrap(a - y).abs()))
                .unwrap_or(a);
            if r > 0. && wrap(a - step).abs() <= ANGLE_SNAP_DEG {
                let r = r.round();
                let (s, c) = step.to_radians().portable_sin_cos();
                return ([l[0] + r * c, l[1] + r * s], None);
            }
        }
        ([raw[0].round(), raw[1].round()], None)
    }

    // --- Edits ---------------------------------------------------------------

    fn register(&mut self, member: EntityId) -> Result<(), String> {
        let stock = self
            .stock
            .ok_or("Choose profile stock before drawing members")?;
        self.counter += 1;
        let name = format!("{} member {}", self.name.trim(), self.counter);
        self.new_members
            .insert(member, FrameMemberRequest::new(member, name, stock));
        Ok(())
    }
    /// The frame plane, or the temporary plane being drawn on.
    fn active_frame(&self, parameters: &EvaluatedParameters) -> Frame {
        self.temp_plane
            .as_ref()
            .map_or_else(|| self.plane_frame(parameters), |(f, _)| *f)
    }
    /// The fixed node position at the world point `p`, in frame plane
    /// coordinates.
    fn point_position(
        &self,
        parameters: &EvaluatedParameters,
        p: [f64; 3],
    ) -> Result<NodePosition, String> {
        let evaluated = self
            .definition
            .evaluate(parameters)
            .map_err(|e| e.to_string())?;
        let [u, v, w] = self
            .definition
            .plane_coordinates(&evaluated, p)
            .map(|x| (x * 1e6).round() / 1e6);
        Ok(NodePosition::Absolute {
            u: length(u),
            v: length(v),
            w: (w.abs() > 1e-9).then(|| length(w)),
        })
    }
    fn point_node(
        &mut self,
        parameters: &EvaluatedParameters,
        p: [f64; 3],
    ) -> Result<EntityId, String> {
        let position = self.point_position(parameters, p)?;
        Ok(self.definition.add_node(position))
    }
    /// Whether nothing refers to `node` any more.
    fn unused(&self, node: EntityId) -> bool {
        !self
            .definition
            .members
            .iter()
            .any(|m| m.start == node || m.end == node)
            && !self.definition.nodes.iter().any(|n| match &n.position {
                NodePosition::Polar { from, .. } => *from == node,
                _ => false,
            })
    }
    /// A click while drawing: start, extend or close the chain at a node,
    /// a station on a member (a T or X), or a new point. Drawing straight on
    /// through a plain node keeps one member.
    fn draw_click(
        &mut self,
        parameters: &EvaluatedParameters,
        world: [f64; 3],
        hit: Option<EntityId>,
        station: Option<(EntityId, f64)>,
    ) -> Result<bool, String> {
        let node = match (hit, station) {
            (Some(node), _) => node,
            (None, Some((member, distance))) => self
                .definition
                .add_station(member, length(distance), false)
                .map_err(|e| e.to_string())?,
            (None, None) => self.point_node(parameters, world)?,
        };
        let Some(&(last, previous)) = self.chain.last() else {
            self.chain.push((node, None));
            return Ok(true);
        };
        if last == node {
            return Ok(false);
        }
        let closes = self.chain.len() >= 3 && self.chain[0].0 == node;
        if let Some(previous) = previous
            && !closes
            && self.runs_straight_on(parameters, previous, node)
        {
            if let Some(m) = self
                .definition
                .members
                .iter_mut()
                .find(|m| m.id == previous)
            {
                m.end = node;
            }
            if self.unused(last) {
                self.definition.nodes.retain(|n| n.id != last);
                self.definition.joints.retain(|j| j.node != last);
            }
            self.chain.pop();
            self.chain.push((node, Some(previous)));
            return Ok(true);
        }
        let member = self.definition.add_member(last, node);
        self.register(member)?;
        self.chain.push((node, Some(member)));
        if closes {
            self.drawing = false;
            self.chain.clear();
        }
        Ok(true)
    }
    /// Whether ending `member` at `node` keeps it straight, to the snapping
    /// accuracy of clicked points (fixed points are stored to 1e-6 mm): the
    /// node lies on the member's line beyond its end, and nothing else
    /// meets that end.
    fn runs_straight_on(
        &self,
        parameters: &EvaluatedParameters,
        member: EntityId,
        node: EntityId,
    ) -> bool {
        let (Some(m), Some(nodes)) = (
            self.definition.member(member),
            self.positions(&self.definition, parameters),
        ) else {
            return false;
        };
        let (a, b, c) = (nodes[&m.start], nodes[&m.end], nodes[&node]);
        let unit = |d: [f64; 3]| {
            let l = distance3([0.; 3], d);
            (l > 1e-9).then(|| d.map(|x| x / l))
        };
        let (Some(d1), Some(d2)) = (
            unit(std::array::from_fn(|i| b[i] - a[i])),
            unit(std::array::from_fn(|i| c[i] - b[i])),
        ) else {
            return false;
        };
        let cross = [
            d1[1] * d2[2] - d1[2] * d2[1],
            d1[2] * d2[0] - d1[0] * d2[2],
            d1[0] * d2[1] - d1[1] * d2[0],
        ];
        let others = self
            .definition
            .members
            .iter()
            .any(|x| x.id != member && (x.start == m.end || x.end == m.end));
        let station = matches!(
            self.definition.node(m.end).map(|n| &n.position),
            Some(NodePosition::Along { .. })
        );
        !others
            && !station
            && distance3([0.; 3], cross) < 1e-6
            && multicad_core::sketch::dot(d1, d2) > 0.
    }
    /// With the Z lock: a member from the chain's node along the frame
    /// plane's normal by `rise`; the chain then ends, so the next click
    /// starts the next leg.
    fn add_rise(
        &mut self,
        parameters: &EvaluatedParameters,
        rise: multicad_core::constraint_sketch::Dimension,
    ) -> Result<(), String> {
        let from = self
            .chain
            .last()
            .ok_or("With the Z lock on, click the node the member rises from first")?
            .0;
        let created = self
            .definition
            .add_chain(
                parameters,
                from,
                &[ChainSegment {
                    length: length(0.),
                    angle: angle(0.),
                    rise: Some(rise),
                }],
                false,
            )
            .map_err(|e| e.to_string())?;
        for m in &created {
            self.register(*m)?;
        }
        self.chain.clear();
        Ok(())
    }
    /// Add the typed segment: its length (kept as typed, with any
    /// `=$parameter`) at the typed angle relative to the previous member.
    fn add_segment(
        &mut self,
        document: &Document,
        parameters: &EvaluatedParameters,
    ) -> Result<(), String> {
        let length_dim = self.segment_length.resolve(document)?;
        if self.z_lock {
            return self.add_rise(parameters, length_dim);
        }
        let relative = self
            .segment_angle
            .resolve(document)?
            .value_in(Unit::Degree, Some(parameters))
            .map_err(|e| e.to_string())?;
        if let Some((plane, _)) = self.temp_plane {
            // On a temporary plane a typed segment ends at a fixed point.
            let (last, previous) = *self
                .chain
                .last()
                .ok_or("On a temporary plane, click the node the segment starts from first")?;
            let nodes = self
                .positions(&self.definition, parameters)
                .ok_or("The frame cannot be evaluated")?;
            let heading = previous
                .and_then(|m| self.definition.member(m))
                .map(|m| {
                    let (a, b) = (
                        plane.coordinates(nodes[&m.start]),
                        plane.coordinates(nodes[&m.end]),
                    );
                    (b[1] - a[1]).portable_atan2(b[0] - a[0]).to_degrees()
                })
                .unwrap_or(0.);
            let l = length_dim
                .value_in(Unit::Millimeter, Some(parameters))
                .map_err(|e| e.to_string())?;
            let (sin, cos) = (heading + relative).to_radians().portable_sin_cos();
            let at = plane.coordinates(nodes[&last]);
            let end = plane.point([at[0] + l * cos, at[1] + l * sin]);
            self.draw_click(parameters, end, None, None)?;
            return Ok(());
        }
        if self.chain.is_empty() {
            let u = self.start[0].resolve(document)?;
            let v = self.start[1].resolve(document)?;
            let node = self
                .definition
                .add_node(NodePosition::Absolute { u, v, w: None });
            self.chain.push((node, None));
        }
        let absolute = self.last_angle(parameters).unwrap_or(0.) + relative;
        let from = self.chain.last().expect("chain start").0;
        let before: Vec<EntityId> = self.definition.members.iter().map(|m| m.id).collect();
        let created = self
            .definition
            .add_chain(
                parameters,
                from,
                &[ChainSegment {
                    length: length_dim,
                    angle: angle(absolute),
                    rise: None,
                }],
                false,
            )
            .map_err(|e| e.to_string())?;
        let node = self.definition.nodes.last().expect("new node").id;
        for m in &created {
            self.register(*m)?;
        }
        // A straight continuation extended the previous member instead.
        let member = created.first().copied().or_else(|| {
            self.definition
                .members
                .iter()
                .find(|m| before.contains(&m.id) && m.end == node)
                .map(|m| m.id)
        });
        self.chain.push((node, member));
        Ok(())
    }
    fn close_loop(&mut self) -> Result<(), String> {
        if self.chain.len() < 3 {
            return Err("Draw at least two members before closing the loop".into());
        }
        let (first, last) = (self.chain[0].0, self.chain.last().unwrap().0);
        let member = self.definition.add_member(last, first);
        self.register(member)?;
        self.chain.clear();
        self.drawing = false;
        Ok(())
    }
    /// Remove the last node of the chain with the member that reached it.
    fn remove_last(&mut self) -> bool {
        let Some((node, member)) = self.chain.pop() else {
            return false;
        };
        if let Some(member) = member {
            let _ = self.definition.remove_member(member);
            self.new_members.remove(&member);
        }
        let used = self
            .definition
            .members
            .iter()
            .any(|m| m.start == node || m.end == node)
            || self.definition.nodes.iter().any(|n| match &n.position {
                NodePosition::Polar { from, .. } => *from == node,
                _ => false,
            });
        if !used {
            self.definition.nodes.retain(|n| n.id != node);
        }
        true
    }
    /// Enter, Escape or Backspace while drawing; `None` when the key is the
    /// form's (Apply or Cancel).
    pub(super) fn outline_key(&mut self, key: OutlineKey) -> Option<bool> {
        if let Some(menu) = self.corner_menu.take() {
            return match key {
                // Enter keeps the highlighted construction and lets the form
                // apply it: one transaction, one Undo step.
                OutlineKey::Finish => {
                    self.set_corner(menu.node, FrameCorner::ALL[menu.highlighted], &menu.before);
                    None
                }
                OutlineKey::Cancel => {
                    self.restore_joint(menu.node, menu.before);
                    Some(true)
                }
                OutlineKey::RemoveLast => {
                    self.corner_menu = Some(menu);
                    Some(false)
                }
            };
        }
        if self.moving.take().is_some() {
            self.viewport_overlay.probe = None;
            return Some(false);
        }
        if !self.drawing && self.chain.is_empty() {
            return None;
        }
        let changed = match key {
            OutlineKey::RemoveLast => self.remove_last(),
            OutlineKey::Finish | OutlineKey::Cancel => {
                // Enter ends the chain; Esc cancels the pending segment.
                self.drawing = false;
                self.chain.clear();
                self.hover = None;
                self.hover_world = None;
                false
            }
        };
        if changed {
            self.changed();
        }
        Some(changed)
    }
    fn reverse_member(&mut self, member: EntityId) {
        if let Some(m) = self.definition.members.iter_mut().find(|m| m.id == member) {
            std::mem::swap(&mut m.start, &mut m.end);
            // Left and right look along the member: reversing keeps the
            // section on the same physical side.
            m.side = m.side.map(|s| match s {
                FrameSide::Left => FrameSide::Right,
                FrameSide::Right => FrameSide::Left,
                other => other,
            });
        }
    }

    // --- Joint badges ----------------------------------------------------------

    /// Recompute joint badges and section outlines when the source, the
    /// document or a moving node changed. A moving node is evaluated at its
    /// live position, so badges and sections follow a drag.
    fn refresh_report(&mut self, session: &Session, probe: Option<(EntityId, [f64; 3])>) {
        let key: ReportKey = (
            self.stamp.revision,
            session.revision(),
            probe.map(|(n, p)| (n, p.map(|x| x.round() as i64))),
        );
        if self.report.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let mut definition = self.definition.clone();
        if let Some((node, p)) = probe
            && let Ok(position) = self.point_position(session.parameters(), p)
        {
            let _ = definition.set_node(node, position);
        }
        let mut sections = vec![];
        let result = (|| -> Result<Vec<NodeJoint>, String> {
            let command = self.request_for(&definition, session.document(), true)?;
            let actor = Actor::local(multicad_core::commands::Channel::Ui);
            let prepared = command.prepare(session, actor)?;
            let document = prepared.prepared.document();
            let parameters = session.parameters();
            for (member, feature) in model::frame_member_features(document, self.frame) {
                let source = model::read_member(document, feature).map_err(|e| e.to_string())?;
                let segment = model::frame_member_path(document, parameters, self.frame, member)
                    .map_err(|e| e.to_string())?;
                let m = model::resolve_member(document, parameters, &source, segment)
                    .map_err(|e| e.to_string())?;
                let start = m.start_offset_mm();
                sections.push([
                    m.outline_world(start),
                    m.outline_world(start + m.length_mm()),
                ]);
            }
            model::frame_joint_report(document, parameters, self.frame).map_err(|e| e.to_string())
        })();
        self.sections = sections;
        self.report = Some((key, result));
    }
    fn badge(joint: &NodeJoint) -> (String, bool) {
        if joint.problem.is_some() {
            return ("!".into(), true);
        }
        // Slot profiles (CAD-442): F universal end fastener, F∟ angle
        // bracket, B→ a butt left without a fastener.
        let fastener = joint.fasteners.iter().find_map(|f| f.kind);
        let mut text = match (joint.fasteners.is_empty(), fastener) {
            (false, Some(ProfileConnectionKind::AngleBracket)) => "F∟".to_owned(),
            (false, Some(_)) => "F".to_owned(),
            (false, None) => "B→".to_owned(),
            (true, _) => String::new(),
        };
        if !text.is_empty() {
            if joint.overridden {
                text.push('*');
            }
            return (text, false);
        }
        let mut text = match joint.pairs.first().map(|p| p.kind) {
            Some(ConnectionKind::Miter) => "M".to_owned(),
            Some(ConnectionKind::Butt) => "B→".to_owned(),
            Some(ConnectionKind::Cope) => "C".to_owned(),
            Some(ConnectionKind::Overlap) => "O".to_owned(),
            Some(ConnectionKind::Notch) => "N".to_owned(),
            Some(ConnectionKind::TabSlot) => "T".to_owned(),
            None => "–".to_owned(),
        };
        if joint.overridden {
            text.push('*');
        }
        (text, false)
    }
    /// The joint shown for a node, if any.
    pub fn joint(&self, node: EntityId) -> Option<&NodeJoint> {
        match &self.report {
            Some((_, Ok(joints))) => joints.iter().find(|j| j.node == node),
            _ => None,
        }
    }
    /// Draw, pick and move; returns whether the source changed. Nodes and
    /// members are picked where they show on screen; new points lie on the
    /// frame plane or the temporary plane; the Z lock draws along the frame
    /// plane's normal.
    pub fn viewport(&mut self, session: &Session, view: TerminationViewport<'_>) -> bool {
        if self.direct_member.is_some() {
            self.viewport_overlay = FrameViewportOverlay {
                nodes: self
                    .positions(&self.definition, session.parameters())
                    .unwrap_or_default(),
                probe: None,
            };
            self.refresh_report(session, None);
            self.paint(view.painter, view.rect, view.camera, &self.viewport_overlay);
            return false;
        }
        if self.picking_face {
            self.viewport_overlay = FrameViewportOverlay::default();
            self.hover_world = None;
            if view.clicked && view.pointer.is_some_and(|p| view.rect.contains(p)) {
                self.picking_face = false;
                match Self::face_plane(session.document(), &view) {
                    Ok((plane, label)) => {
                        self.definition.plane = plane;
                        self.face_label = Some(label);
                        self.changed();
                        return true;
                    }
                    Err(e) => self.error = Some(e),
                }
            }
            return false;
        }
        let parameters = session.parameters();
        let frame = self.active_frame(parameters);
        let ctx = view.painter.ctx();
        let waiting_for_first = self.drawing && self.chain.is_empty() && !self.z_lock;
        let typed_first = if waiting_for_first {
            self.first_point_entry.show(ctx, view.rect)
        } else {
            self.first_point_entry.reset(ctx);
            None
        };
        let base = self.plane_frame(parameters);
        let tolerance = (PICK_PX / view.camera.scale.max(1e-6)) as f64;
        let nodes_world = self
            .positions(&self.definition, parameters)
            .unwrap_or_default();
        let screen = |w: [f64; 3]| {
            let s = view.camera.project(w.map(|v| v as f32), view.rect);
            egui::pos2(s[0], s[1])
        };
        let inside = view.pointer.filter(|p| view.rect.contains(*p));
        let raw = inside.and_then(|p| view.camera.on_plane(p, view.rect, frame));
        // The node under the pointer: nodes on the active plane first, then
        // the one more members meet at, then the nearest.
        let on_plane = |p: &[f64; 3]| {
            multicad_core::sketch::dot(std::array::from_fn(|i| p[i] - frame.origin[i]), frame.n)
                .abs()
                <= 1e-6
        };
        let incident = |id: &EntityId| {
            self.definition
                .members
                .iter()
                .filter(|m| m.start == *id || m.end == *id)
                .count()
        };
        let picked: Option<EntityId> = inside.and_then(|pointer| {
            let mut near: Vec<(EntityId, f32, bool, usize)> = nodes_world
                .iter()
                .filter(|(id, _)| Some(**id) != self.moving)
                .map(|(id, p)| (*id, screen(*p).distance(pointer), on_plane(p), incident(id)))
                .filter(|(_, d, ..)| *d <= PICK_PX)
                .collect();
            near.sort_by(|a, b| b.2.cmp(&a.2).then(b.3.cmp(&a.3)).then(a.1.total_cmp(&b.1)));
            near.first().map(|n| n.0)
        });
        // The member under the pointer and how far along it, for selection
        // and for stations (midpoints snap).
        let member_hit: Option<(EntityId, f64)> = inside.and_then(|pointer| {
            self.definition
                .members
                .iter()
                .filter_map(|m| {
                    let (a, b) = (nodes_world.get(&m.start)?, nodes_world.get(&m.end)?);
                    let (sa, sb) = (screen(*a), screen(*b));
                    let d = sb - sa;
                    let l2 = d.length_sq();
                    if l2 <= 1. {
                        return None;
                    }
                    let t = ((pointer - sa).dot(d) / l2).clamp(0., 1.);
                    let dist = (sa + d * t).distance(pointer);
                    let t = if (t - 0.5).abs() * l2.sqrt() <= PICK_PX {
                        0.5
                    } else {
                        t
                    };
                    let length = distance3(*a, *b);
                    (dist <= PICK_PX).then_some((m.id, (f64::from(t) * length).round(), dist))
                })
                .min_by(|x, y| x.2.total_cmp(&y.2))
                .map(|(m, d, _)| (m, d))
        });
        let last_world = self
            .chain
            .last()
            .and_then(|(n, _)| nodes_world.get(n).copied());
        let anchor = last_world
            .filter(|p| on_plane(p))
            .map(|p| frame.coordinates(p))
            .filter(|_| self.drawing);
        let directions: Vec<f64> = self
            .definition
            .members
            .iter()
            .filter_map(|m| {
                let (a, b) = (nodes_world.get(&m.start)?, nodes_world.get(&m.end)?);
                let (a, b) = (frame.coordinates(*a), frame.coordinates(*b));
                ((b[0] - a[0]).portable_hypot(b[1] - a[1]) > 1e-6)
                    .then(|| (b[1] - a[1]).portable_atan2(b[0] - a[0]).to_degrees())
            })
            .collect();
        // With the Z lock: the point on the normal through the chain's node
        // nearest the pointer's ray.
        let rise: Option<f64> = (self.z_lock && self.drawing)
            .then_some(())
            .and(last_world.zip(inside))
            .and_then(|(l, pointer)| {
                let ray = view.camera.ray(pointer, view.rect)?;
                let (o, d, n) = (ray.origin(), ray.direction(), base.n);
                let dot = multicad_core::sketch::dot;
                let w0: [f64; 3] = std::array::from_fn(|i| l[i] - o[i]);
                let (b, c, e, dn) = (dot(n, d), dot(d, d), dot(d, w0), dot(n, w0));
                let denominator = c - b * b;
                (denominator.abs() > 1e-9).then(|| ((b * e - c * dn) / denominator).round())
            });
        let snapped: Option<([f64; 2], Option<EntityId>)> = match picked {
            Some(node) => Some((frame.coordinates(nodes_world[&node]), Some(node))),
            None => raw.map(|r| self.snap(r, &[], anchor, &directions, tolerance)),
        };
        self.hover = snapped.map(|s| s.0);
        self.hover_world = match (rise, last_world) {
            (Some(r), Some(l)) => Some(std::array::from_fn(|i| l[i] + base.n[i] * r)),
            _ => snapped.map(|(p, hit)| hit.map_or_else(|| frame.point(p), |n| nodes_world[&n])),
        };
        let mut changed = false;
        // Dragging a node: press on it, move, release to place it. A press
        // that does not move stays a click that selects the node.
        let (pressed, released) = view
            .painter
            .ctx()
            .input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released()));
        if pressed
            && !self.drawing
            && self.moving.is_none()
            && let Some(node) = picked
        {
            self.moving = Some(node);
            self.dragging = true;
            self.drag_from = inside.map(|p| [f64::from(p.x), f64::from(p.y)]);
        }
        let mut consumed = false;
        if self.dragging && released {
            self.dragging = false;
            let from = self.drag_from.take();
            let node = self.moving.take();
            if let (Some(node), Some(from)) = (node, from) {
                let moved = inside.is_some_and(|p| {
                    (f64::from(p.x) - from[0]).portable_hypot(f64::from(p.y) - from[1]) >= 2.
                });
                match (moved, raw) {
                    (true, Some(to)) => {
                        let to = self.snap(to, &[], None, &directions, tolerance).0;
                        changed |= self.place(node, frame.point(to), parameters);
                    }
                    // A press that did not move is a click on the node.
                    _ => self.select_node(node, parameters),
                }
                consumed = true;
            }
        }
        if let Some(point) = typed_first {
            match self.draw_click(parameters, frame.point(point), None, None) {
                Ok(placed) => changed |= placed,
                Err(error) => self.error = Some(error),
            }
        } else if view.clicked && inside.is_some() && !consumed {
            if let Some(node) = self.moving.take() {
                match raw {
                    Some(to) => {
                        let to = self.snap(to, &[], None, &directions, tolerance).0;
                        changed |= self.place(node, frame.point(to), parameters);
                    }
                    None => self.error = Some(NO_PLANE.into()),
                }
            } else if self.drawing && self.z_lock {
                match (self.chain.last(), picked, rise) {
                    (None, Some(node), _) => {
                        self.chain.push((node, None));
                    }
                    (None, None, _) => {
                        self.error =
                            Some("With the Z lock on, click the node the member rises from".into());
                    }
                    (Some(_), _, Some(r)) if r.abs() >= 1. => {
                        match self.add_rise(parameters, length(r)) {
                            Ok(()) => changed = true,
                            Err(e) => self.error = Some(e),
                        }
                    }
                    (Some(_), ..) => {
                        self.error = Some(
                            "Move the pointer along the plane normal to set the rise, or type it"
                                .into(),
                        );
                    }
                }
            } else if self.drawing {
                let station = if picked.is_none() { member_hit } else { None };
                let world = match (picked, station, raw) {
                    (Some(node), ..) => Some(nodes_world[&node]),
                    (None, Some(_), _) => Some([0.; 3]),
                    (None, None, Some(_)) => self.hover_world,
                    (None, None, None) => None,
                };
                match world {
                    None => self.error = Some(NO_PLANE.into()),
                    Some(world) => match self.draw_click(parameters, world, picked, station) {
                        Ok(c) => {
                            changed |= c;
                            if c && waiting_for_first {
                                self.first_point_entry.reset(ctx);
                            }
                        }
                        Err(e) => self.error = Some(e),
                    },
                }
            } else if let Some(node) = picked {
                self.select_node(node, parameters);
            } else {
                self.dismiss_corner_menu();
                self.selected_member = member_hit.map(|(m, _)| m);
                self.selected_node = None;
                if self.selected_member.is_none() && raw.is_none() {
                    self.error = Some(NO_PLANE.into());
                }
            }
        }
        if changed {
            self.changed();
        }
        changed |= self.corner_keys(&view);
        let probe = if self.dragging {
            self.moving
                .zip(raw.map(|r| frame.point(self.snap(r, &[], None, &directions, tolerance).0)))
        } else {
            None
        };
        self.refresh_report(session, probe);
        let overlay = FrameViewportOverlay {
            nodes: if changed {
                self.positions(&self.definition, parameters)
                    .unwrap_or_default()
            } else {
                nodes_world
            },
            probe,
        };
        self.paint(view.painter, view.rect, view.camera, &overlay);
        changed |= self.corner_dropdown(&view, &overlay.nodes);
        self.viewport_overlay = overlay;
        changed
    }
    /// Arrow keys cycle the open corner dropdown, unless a field has the
    /// keyboard.
    fn corner_keys(&mut self, view: &TerminationViewport<'_>) -> bool {
        let Some(menu) = &self.corner_menu else {
            return false;
        };
        let ctx = view.painter.ctx();
        if ctx.egui_wants_keyboard_input() {
            return false;
        }
        let (down, up) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
            )
        });
        let n = FrameCorner::ALL.len();
        let step = usize::from(down) + (n - 1) * usize::from(up);
        if step.is_multiple_of(n) {
            return false;
        }
        let next = (menu.highlighted + step) % n;
        self.highlight_corner(next);
        true
    }
    /// The dropdown at the corner: every construction, the highlighted one
    /// selected; clicking an entry highlights and previews it.
    fn corner_dropdown(
        &mut self,
        view: &TerminationViewport<'_>,
        nodes: &BTreeMap<EntityId, [f64; 3]>,
    ) -> bool {
        let Some(menu) = self.corner_menu.clone() else {
            return false;
        };
        let Some(world) = nodes.get(&menu.node) else {
            return false;
        };
        let s = view.camera.project(world.map(|v| v as f32), view.rect);
        let at = egui::pos2(s[0], s[1]) + egui::vec2(14., 10.);
        let mut clicked = None;
        egui::Area::new(egui::Id::new(("frame-corner-menu", menu.node)))
            .order(egui::Order::Foreground)
            .fixed_pos(at)
            .show(view.painter.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.label(egui::RichText::new(crate::localization::text("Corner")).strong());
                    for (i, corner) in FrameCorner::ALL.iter().enumerate() {
                        if ui
                            .selectable_label(i == menu.highlighted, corner.label())
                            .clicked()
                        {
                            clicked = Some(i);
                        }
                    }
                    ui.weak(crate::localization::text(
                        "↑ ↓ choose · Enter apply · Esc cancel",
                    ));
                });
            });
        match clicked {
            Some(i) if i != menu.highlighted => {
                self.highlight_corner(i);
                true
            }
            _ => false,
        }
    }
    /// Store `corner` as the node's construction, keeping its gap.
    fn set_corner(&mut self, node: EntityId, corner: FrameCorner, before: &Option<JointOverride>) {
        let joint = JointOverride {
            node,
            corner: Some(corner),
            gap: before.as_ref().and_then(|j| j.gap.clone()),
            ..Default::default()
        };
        if self.definition.joint(node) != Some(&joint) {
            self.definition.set_joint(joint);
            self.changed();
        }
    }
    fn restore_joint(&mut self, node: EntityId, before: Option<JointOverride>) {
        if self.definition.joint(node) == before.as_ref() {
            return;
        }
        self.definition.joints.retain(|j| j.node != node);
        if let Some(joint) = before {
            self.definition.joints.push(joint);
        }
        self.changed();
    }
    /// Close an open corner dropdown without choosing: the previous joint
    /// comes back.
    fn dismiss_corner_menu(&mut self) {
        if let Some(menu) = self.corner_menu.take() {
            self.restore_joint(menu.node, menu.before);
        }
    }
    /// Highlight entry `index` of the open dropdown and preview it.
    fn highlight_corner(&mut self, index: usize) {
        let Some(menu) = self.corner_menu.as_mut() else {
            return;
        };
        menu.highlighted = index % FrameCorner::ALL.len();
        let (node, corner, before) = (
            menu.node,
            FrameCorner::ALL[menu.highlighted],
            menu.before.clone(),
        );
        self.set_corner(node, corner, &before);
    }
    /// Split `member` at its station `node`; the new member takes the same
    /// stock.
    fn split(
        &mut self,
        document: &Document,
        parameters: &EvaluatedParameters,
        member: EntityId,
        node: EntityId,
    ) -> Result<(), String> {
        let stock = self
            .member_stock(document, member)
            .or(self.stock)
            .ok_or("Choose profile stock first")?;
        let created = self
            .definition
            .split_member(parameters, member, node)
            .map_err(|e| e.to_string())?;
        self.counter += 1;
        let name = format!("{} member {}", self.name.trim(), self.counter);
        self.new_members
            .insert(created, FrameMemberRequest::new(created, name, stock));
        Ok(())
    }
    /// The plane through two members meeting at `node`, with u along the
    /// first; none when they are parallel.
    fn plane_through(
        &self,
        parameters: &EvaluatedParameters,
        node: EntityId,
        a: EntityId,
        b: EntityId,
    ) -> Option<Frame> {
        let nodes = self.positions(&self.definition, parameters)?;
        let origin = nodes[&node];
        let away = |m: EntityId| {
            let m = self.definition.member(m)?;
            let other = if m.start == node { m.end } else { m.start };
            let d: [f64; 3] = std::array::from_fn(|i| nodes[&other][i] - origin[i]);
            let l = distance3([0.; 3], d);
            (l > 1e-9).then(|| d.map(|x| x / l))
        };
        let (u, w) = (away(a)?, away(b)?);
        let dot = multicad_core::sketch::dot;
        let along = dot(u, w);
        let v: [f64; 3] = std::array::from_fn(|i| w[i] - u[i] * along);
        let l = distance3([0.; 3], v);
        if l < 1e-6 {
            return None;
        }
        let v = v.map(|x| x / l);
        let n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        Some(Frame { origin, u, v, n })
    }
    fn select_node(&mut self, node: EntityId, parameters: &EvaluatedParameters) {
        if self.corner_menu.as_ref().is_some_and(|m| m.node != node) {
            self.dismiss_corner_menu();
        }
        if self.corner_menu.is_none() && model::is_leg_corner(&self.definition, parameters, node) {
            let before = self.definition.joint(node).cloned();
            let highlighted = before
                .as_ref()
                .and_then(|j| j.corner)
                .and_then(|c| FrameCorner::ALL.iter().position(|x| *x == c))
                .unwrap_or(0);
            self.corner_menu = Some(CornerMenu {
                node,
                highlighted,
                before,
            });
            // The highlighted entry previews from the moment it shows.
            self.highlight_corner(highlighted);
        }
        self.selected_node = Some(node);
        self.selected_member = None;
        self.gap_text = self
            .definition
            .joint(node)
            .and_then(|j| j.gap.as_ref())
            .map(|g| {
                format!(
                    "{} mm",
                    g.value_in(Unit::Millimeter, Some(parameters)).unwrap_or(0.)
                )
            })
            .unwrap_or_default();
    }
    /// The plane of the planar model face under the pointer: its semantic
    /// face frame, with the frame's u axis.
    fn face_plane(
        document: &Document,
        view: &TerminationViewport<'_>,
    ) -> Result<(FramePlane, String), String> {
        let scene = view
            .scene
            .ok_or("Wait for the current model before picking a face")?;
        let pointer = view.pointer.ok_or("Point at a face")?;
        let ray = view
            .camera
            .ray(pointer, view.rect)
            .ok_or("Point at a face")?;
        let hit = scene
            .pick_face_section(ray, view.section)
            .ok_or("That click hits no model face; click a flat face of a body")?;
        let occurrence = scene
            .instances()
            .iter()
            .find(|i| i.id == hit.instance && i.geometry == hit.geometry)
            .ok_or("That face is no longer shown")?;
        if occurrence.transform != Default::default() {
            return Err("Faces of placed occurrences cannot be drawn on yet; pick a face of an unplaced body".into());
        }
        let snapshot = scene
            .geometry_snapshot(hit.geometry)
            .ok_or("The face has no current topology; wait for the model to rebuild")?;
        let frame = snapshot
            .elements
            .iter()
            .find(|e| e.key == hit.key)
            .and_then(|e| e.frames.first())
            .ok_or("Choose a flat face; curved faces cannot hold a frame plane")?
            .frame;
        frame.validate()?;
        let n = frame.normal();
        let name = document
            .entities()
            .find_map(|e| match &e.data {
                multicad_core::document::EntityData::Part { features, .. }
                    if features.contains(&hit.geometry) =>
                {
                    Some(e.name.clone())
                }
                _ => None,
            })
            .unwrap_or_else(|| "a body".into());
        Ok((
            FramePlane {
                origin: frame.origin_mm.map(length),
                u: frame.u,
                normal: n,
            },
            format!("Face of {name}"),
        ))
    }
    /// Rewrite a node's own position to a fixed point; nodes that depend on
    /// it follow.
    fn place(&mut self, node: EntityId, world: [f64; 3], parameters: &EvaluatedParameters) -> bool {
        let mut probe = self.definition.clone();
        match self.point_position(parameters, world).and_then(|position| {
            probe
                .set_node(node, position)
                .and_then(|_| probe.evaluate(parameters).map(|_| ()))
                .map_err(|e| e.to_string())
        }) {
            Ok(()) => {
                self.definition = probe;
                true
            }
            Err(e) => {
                self.error = Some(e);
                false
            }
        }
    }
    /// Reproject the current shared draft into a pane that owns no Frame input.
    pub(super) fn paint_passive_viewport(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        camera: Camera,
    ) {
        if self.picking_face {
            return;
        }
        let painter = painter.with_clip_rect(rect);
        self.paint(&painter, rect, camera, &self.viewport_overlay);
        if let Some(member) = self.direct_member.and_then(|id| self.definition.member(id))
            && let (Some(&start), Some(&end)) = (
                self.viewport_overlay.nodes.get(&member.start),
                self.viewport_overlay.nodes.get(&member.end),
            )
        {
            self.placement
                .paint_passive_markers(&painter, rect, camera, [start, end]);
        }
    }

    fn paint(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        camera: Camera,
        overlay: &FrameViewportOverlay,
    ) {
        let screen = |p: [f64; 3]| {
            let s = camera.project(p.map(|v| v as f32), rect);
            egui::pos2(s[0], s[1])
        };
        let FrameViewportOverlay { nodes, probe } = overlay;
        let at = |id: EntityId| match *probe {
            Some((n, p)) if n == id => Some(p),
            _ => nodes.get(&id).copied(),
        };
        let line = egui::Color32::from_rgb(64, 196, 255);
        let accent = egui::Color32::from_rgb(255, 176, 64);
        let bad = egui::Color32::from_rgb(255, 80, 80);
        let font = egui::FontId::proportional(11.);
        // The real placed section at both ends of every member, joined
        // along its edges: the section preview while drawing.
        let section = egui::Stroke::new(
            1.,
            egui::Color32::from_rgba_unmultiplied(160, 200, 230, 150),
        );
        let current_report = self
            .report
            .as_ref()
            .is_some_and(|(key, _)| key.0 == self.stamp.revision);
        for [a, b] in self.sections.iter().filter(|_| current_report) {
            for outline in [a, b] {
                let points: Vec<egui::Pos2> = outline.iter().map(|p| screen(*p)).collect();
                painter.add(egui::Shape::closed_line(points, section));
            }
            let step = (a.len() / 8).max(1);
            for (p, q) in a.iter().zip(b).step_by(step) {
                painter.line_segment([screen(*p), screen(*q)], section);
            }
        }
        // The temporary plane's axes at its origin.
        if let Some((plane, _)) = &self.temp_plane {
            let o = screen(plane.origin);
            for axis in [plane.u, plane.v] {
                let tip = screen(std::array::from_fn(|i| plane.origin[i] + axis[i] * 150.));
                painter.line_segment([o, tip], egui::Stroke::new(1., accent));
            }
        }
        for m in &self.definition.members {
            let (Some(a), Some(b)) = (at(m.start), at(m.end)) else {
                continue;
            };
            let selected = self.selected_member == Some(m.id);
            let color = if selected { accent } else { line };
            let (sa, sb) = (screen(a), screen(b));
            painter.line_segment(
                [sa, sb],
                egui::Stroke::new(if selected { 3. } else { 2. }, color),
            );
            let l = distance3(a, b);
            let dir = (sb - sa).normalized();
            painter.text(
                sa + (sb - sa) / 2. + egui::vec2(-dir.y, dir.x) * 12.,
                egui::Align2::CENTER_CENTER,
                format!("{} mm", format_number(l.round())),
                font.clone(),
                color,
            );
        }
        for id in nodes.keys() {
            let Some(p) = at(*id) else { continue };
            let s = screen(p);
            let selected = self.selected_node == Some(*id);
            painter.circle_filled(
                s,
                if selected { 5. } else { 3.5 },
                if selected { accent } else { line },
            );
            if current_report && let Some(joint) = self.joint(*id) {
                let (text, refused) = Self::badge(joint);
                let pos = s + egui::vec2(10., -14.);
                let galley = painter.layout_no_wrap(text, font.clone(), egui::Color32::WHITE);
                let rect = egui::Rect::from_min_size(pos, galley.size()).expand(3.);
                painter.rect_filled(
                    rect,
                    3.,
                    if refused {
                        bad
                    } else {
                        egui::Color32::from_rgb(40, 60, 90)
                    },
                );
                painter.galley(pos, galley, egui::Color32::WHITE);
            }
        }
        // The pending segment from the last chain node.
        if self.drawing
            && let (Some(hover), Some((last, _))) = (self.hover_world, self.chain.last())
            && let Some(l) = at(*last)
        {
            painter.line_segment([screen(l), screen(hover)], egui::Stroke::new(1.5, accent));
            let length = distance3(l, hover);
            let text = if self.z_lock {
                let rise = multicad_core::sketch::dot(
                    std::array::from_fn(|i| hover[i] - l[i]),
                    self.definition.plane.normal,
                );
                format!("rise {} mm", format_number(rise.round()))
            } else {
                format!("{} mm", format_number(length.round()))
            };
            painter.text(
                screen(hover) + egui::vec2(12., 12.),
                egui::Align2::LEFT_TOP,
                text,
                font,
                accent,
            );
        }
    }

    // --- Inspector ---------------------------------------------------------------

    /// The stock a frame member is made of: requested, or its feature's.
    /// Whether only item Line 8 members meet at `node` (CAD-442).
    fn is_slot_node(&self, document: &Document, node: EntityId) -> bool {
        let station = match self.definition.node(node).map(|n| &n.position) {
            Some(NodePosition::Along { member, .. }) => Some(*member),
            _ => None,
        };
        let ids: Vec<EntityId> = self
            .definition
            .members
            .iter()
            .filter(|m| m.start == node || m.end == node)
            .map(|m| m.id)
            .chain(station)
            .collect();
        ids.len() >= 2
            && ids.iter().all(|m| {
                self.member_stock(document, *m)
                    .and_then(|stock| model::read_profile_stock(document, stock).ok())
                    .and_then(|stock| model::ProfileSection::from_stock(&stock).ok())
                    .is_some_and(|section| section.is_item_line_8_40x40())
            })
    }
    fn member_stock(&self, document: &Document, member: EntityId) -> Option<EntityId> {
        if let Some(r) = self.new_members.get(&member) {
            return Some(r.stock);
        }
        let feature = model::frame_member_feature(document, self.frame, member)?;
        model::read_member(document, feature).ok().map(|m| m.stock)
    }
    /// The selected member's section with its offset and roll as callouts
    /// linked to their fields (CAD-395).
    fn placement_diagram(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        parameters: &EvaluatedParameters,
        member: EntityId,
    ) -> bool {
        use super::diagram::{DiagramLink, Notation};
        use crate::materials::profile_picker as picker;
        const ACROSS: &str = "frame.offset.across";
        const UP: &str = "frame.offset.up";
        const ROLL: &str = "frame.roll";
        let Some(spec) = self
            .member_stock(document, member)
            .and_then(|id| document.get(id))
            .and_then(|e| multicad_core::materials::read(e).ok().flatten())
            .and_then(|d| match d {
                multicad_core::materials::LibraryDefinition::Stock(s) => Some(s.specification),
                _ => None,
            })
        else {
            return false;
        };
        let Some(section) = picker::section(&spec) else {
            return false;
        };
        let Some(m) = self.definition.member(member).cloned() else {
            return false;
        };
        let mm = |d: &multicad_core::constraint_sketch::Dimension, unit| {
            d.value_in(unit, Some(parameters)).unwrap_or(0.)
        };
        let mut across = m
            .offset
            .as_ref()
            .map_or(0., |o| mm(&o[0], Unit::Millimeter));
        let mut up = m
            .offset
            .as_ref()
            .map_or(0., |o| mm(&o[1], Unit::Millimeter));
        let mut roll = m.roll.as_ref().map_or(0., |r| mm(r, Unit::Degree));
        let (w, h) = (section.width_mm as f32, section.height_mm as f32);
        let size = w.max(h);
        let diagram = picker::art(&section)
            .leader(
                ACROSS,
                [w, h / 2.],
                [w + 0.35 * size, h * 0.2],
                Notation::Length,
                "Offset across",
            )
            .leader(
                UP,
                [w / 2., h],
                [-0.45 * size, h + 0.25 * size],
                Notation::Length,
                "Offset up",
            )
            .leader(
                ROLL,
                [w * 0.85, h * 0.85],
                [w + 0.3 * size, h + 0.3 * size],
                Notation::Angle,
                "Roll",
            );
        let id = ui.make_persistent_id("frame-placement-link");
        let mut link: DiagramLink = ui.data(|d| d.get_temp(id)).unwrap_or_default();
        let value = |key| match key {
            ACROSS => format!("{} mm", format_number(across)),
            UP => format!("{} mm", format_number(up)),
            _ => format!("{}°", format_number(roll)),
        };
        link.diagram(ui, "frame-placement-diagram", &diagram, 160., &value);
        let mut changed = false;
        let signed = -1e6..=1e6;
        changed |= picker::linked_value(
            ui,
            &mut link,
            ACROSS,
            "Offset across",
            &mut across,
            "Shift the section along its width after placing it",
            signed.clone(),
            " mm",
        );
        changed |= picker::linked_value(
            ui,
            &mut link,
            UP,
            "Offset up",
            &mut up,
            "Shift the section along its height after placing it",
            signed,
            " mm",
        );
        changed |= picker::linked_value(
            ui,
            &mut link,
            ROLL,
            "Roll",
            &mut roll,
            "Turn the section about the member axis",
            -360.0..=360.0,
            "°",
        );
        ui.data_mut(|d| d.insert_temp(id, link));
        if changed && let Some(target) = self.definition.members.iter_mut().find(|x| x.id == member)
        {
            target.offset = (across != 0. || up != 0.).then(|| [length(across), length(up)]);
            target.roll = (roll != 0.).then(|| angle(roll));
        }
        changed
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        enabled: bool,
        preview: PreviewState<'_>,
    ) -> Option<ModelEvent> {
        let parameters = &match multicad_core::parameters::evaluate(document) {
            Ok(p) => p,
            Err(e) => {
                ui.colored_label(ui.visuals().error_fg_color, e.to_string());
                return None;
            }
        };
        controls::inspector_layout(ui);
        crate::controls::inspector_tool_label(ui, self.inspector_title());
        if self.direct_member.is_none() {
            ui.small(crate::localization::text("Draw profile members as lines. Joints are made at every node: equal sections mitre, different sections butt with the larger through, round tubes cope."));
        }
        let mut changed = false;
        // The last refusal shows first, where it stays in view.
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if self.direct_member.is_none()
            && let Some((_, label)) = &self.temp_plane
        {
            ui.label(label.clone());
            if ui
                .button(crate::localization::text("Back to the frame plane"))
                .clicked()
            {
                self.temp_plane = None;
                self.chain.clear();
            }
        }
        // Selected member.
        if self.direct_member.is_none()
            && let Some(member) = self.selected_member
            && self.definition.member(member).is_some()
        {
            ui.separator();
            ui.strong(self.member_name(member));
            if ui
                .button(crate::localization::text("Adjust member in 3D"))
                .clicked()
                && let Err(error) = self.begin_direct_member(Some(member))
            {
                self.error = Some(error);
            }
            let own = self.definition.member(member).and_then(|m| m.side);
            controls::inspector_combo(ui, "frame-member-side")
                .selected_text(own.map_or("Frame placement", side_label))
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(
                            own.is_none(),
                            crate::localization::text("Frame placement"),
                        )
                        .clicked()
                    {
                        if let Some(m) = self.definition.members.iter_mut().find(|m| m.id == member)
                        {
                            m.side = None;
                        }
                        changed = true;
                    }
                    for (side, label) in SIDES {
                        if ui.selectable_label(own == Some(side), label).clicked() {
                            if let Some(m) =
                                self.definition.members.iter_mut().find(|m| m.id == member)
                            {
                                m.side = Some(side);
                            }
                            changed = true;
                        }
                    }
                });
            ui.horizontal(|ui| {
                if ui.button(crate::localization::text("Reverse")).clicked() {
                    self.reverse_member(member);
                    changed = true;
                }
                if ui
                    .button(crate::localization::text("Delete member"))
                    .clicked()
                {
                    match self.definition.remove_member(member) {
                        Ok(()) => {
                            self.new_members.remove(&member);
                            self.selected_member = None;
                            self.direct_member = None;
                            changed = true;
                        }
                        Err(e) => self.error = Some(e.to_string()),
                    }
                }
            });
            changed |= self.placement_diagram(ui, document, parameters, member);
        }
        // Joint editor for the selected node.
        if self.direct_member.is_none()
            && let Some(node) = self.selected_node
            && self.definition.node(node).is_some()
        {
            ui.separator();
            ui.strong(crate::localization::text("Joint"));
            if ui
                .button(crate::localization::text("Move node"))
                .on_hover_text(crate::localization::text(
                    "Then click the node's new place on the plane",
                ))
                .clicked()
            {
                self.moving = Some(node);
            }
            if let Some(problem) = self.joint(node).and_then(|j| j.problem.clone()) {
                ui.colored_label(ui.visuals().error_fg_color, problem);
            }
            let mut joint = self
                .definition
                .joint(node)
                .cloned()
                .unwrap_or(JointOverride {
                    node,
                    ..Default::default()
                });
            let before = joint.clone();
            let mut picked = false;
            if let Some(corner) = joint.corner {
                ui.label(crate::localization::localized_format!(
                    "Corner: {}",
                    "Ecke: {}",
                    corner.label()
                ));
            }
            ui.horizontal_wrapped(|ui| {
                for (kind, label) in [
                    (None, "Automatic"),
                    (Some(ConnectionKind::Miter), "Mitre"),
                    (Some(ConnectionKind::Butt), "Butt"),
                    (Some(ConnectionKind::Cope), "Cope"),
                    (Some(ConnectionKind::Overlap), "Overlap"),
                    (Some(ConnectionKind::Notch), "Notch"),
                    (Some(ConnectionKind::TabSlot), "Tab and slot"),
                ] {
                    if ui.selectable_label(joint.kind == kind, label).clicked() {
                        picked = true;
                        joint.kind = kind;
                        if matches!(kind, Some(ConnectionKind::Miter | ConnectionKind::Overlap)) {
                            joint.through = None;
                        }
                    }
                }
            });
            let incident: Vec<EntityId> = self
                .definition
                .members
                .iter()
                .filter(|m| m.start == node || m.end == node)
                .map(|m| m.id)
                .collect();
            ui.label(crate::localization::text("Through member"));
            controls::inspector_combo(ui, "frame-joint-through")
                .selected_text(joint.through.map_or("Automatic".to_owned(), |m| {
                    format!("{} through", self.member_name(m))
                }))
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(
                            joint.through.is_none(),
                            crate::localization::text("Automatic"),
                        )
                        .clicked()
                    {
                        picked = true;
                        joint.through = None;
                    }
                    for m in &incident {
                        let label = format!("{} through", self.member_name(*m));
                        if ui
                            .selectable_label(joint.through == Some(*m), label)
                            .clicked()
                        {
                            picked = true;
                            joint.through = Some(*m);
                        }
                    }
                });
            // Slot profiles butt with a fastener instead of a weld gap.
            let slot = self.is_slot_node(document, node);
            if slot {
                ui.label(crate::localization::text("Fastener"));
                let label = |f: Option<FrameFastener>| {
                    f.map_or(
                        "Automatic (universal end, else angle bracket)",
                        FrameFastener::label,
                    )
                };
                controls::inspector_combo(ui, "frame-joint-fastener")
                    .selected_text(label(joint.fastener))
                    .show_ui(ui, |ui| {
                        for choice in std::iter::once(None).chain(FrameFastener::ALL.map(Some)) {
                            if ui
                                .selectable_label(joint.fastener == choice, label(choice))
                                .clicked()
                            {
                                picked = true;
                                joint.fastener = choice;
                            }
                        }
                    });
            }
            if !slot {
                ui.label(crate::localization::text(
                    "Weld gap (mm, empty = frame default 0 mm)",
                ));
                let gap = ui.add(
                    crate::controls::inspector_text_edit(&mut self.gap_text)
                        .id_salt("frame-joint-gap")
                        .hint_text("0"),
                );
                if gap.changed() {
                    joint.gap = if self.gap_text.trim().is_empty() {
                        None
                    } else {
                        let mut field = self.segment_length.clone();
                        field.text = self.gap_text.clone();
                        field.resolve(document).ok()
                    };
                }
                // Weld preparation, built as exact chamfers on the cut
                // ends (CAD-444), and the node's weld records.
                ui.label(crate::localization::text("Weld preparation"));
                let groove = joint.prep.as_ref().map(|p| p.groove);
                ui.horizontal_wrapped(|ui| {
                    for (choice, label) in [
                        (None, "None"),
                        (Some(model::Groove::Bevel), "Bevel"),
                        (Some(model::Groove::V), "V groove"),
                    ] {
                        if ui.selectable_label(groove == choice, label).clicked() {
                            joint.prep = choice.map(|groove| model::WeldPrep {
                                groove,
                                angle: joint
                                    .prep
                                    .as_ref()
                                    .map_or_else(|| model::angle(30.), |p| p.angle.clone()),
                                land: joint.prep.as_ref().and_then(|p| p.land.clone()),
                            });
                        }
                    }
                });
                if let Some(prep) = joint.prep.as_mut() {
                    let value = |d: &multicad_core::constraint_sketch::Dimension, unit| {
                        d.value_in(unit, Some(parameters)).unwrap_or_default()
                    };
                    let mut angle = value(&prep.angle, multicad_core::parameters::Unit::Degree);
                    let mut land = prep.land.as_ref().map_or(0., |d| {
                        value(d, multicad_core::parameters::Unit::Millimeter)
                    });
                    ui.horizontal(|ui| {
                        ui.label(crate::localization::text("Bevel angle (deg)"));
                        if ui
                            .add(egui::DragValue::new(&mut angle).range(1.0..=89.0))
                            .changed()
                        {
                            prep.angle = model::angle(angle);
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(crate::localization::text("Root face (mm)"));
                        if ui
                            .add(
                                egui::DragValue::new(&mut land)
                                    .range(0.0..=100.0)
                                    .speed(0.1),
                            )
                            .changed()
                        {
                            prep.land = (land > 0.).then(|| model::length(land));
                        }
                    });
                }
                ui.checkbox(
                    &mut joint.weld,
                    crate::localization::text("Create weld record"),
                );
                // Gussets and end caps are Parts of Project sheet stock.
                let sheets: Vec<(EntityId, String)> = document
                    .entities()
                    .filter(|e| {
                        matches!(
                            multicad_core::materials::read(e).ok().flatten(),
                            Some(multicad_core::materials::LibraryDefinition::Stock(
                                multicad_core::materials::Stock {
                                    specification:
                                        multicad_core::materials::StockKind::Sheet { .. },
                                    ..
                                }
                            ))
                        )
                    })
                    .map(|e| (e.id, e.name.clone()))
                    .collect();
                let sheet_name = |id: EntityId| {
                    sheets
                        .iter()
                        .find(|(s, _)| *s == id)
                        .map_or("Missing sheet stock".to_owned(), |(_, n)| n.clone())
                };
                if incident.len() == 2 {
                    let mut on = joint.gusset.is_some();
                    if ui
                        .checkbox(&mut on, crate::localization::text("Gusset"))
                        .changed()
                    {
                        joint.gusset = match (on, sheets.first()) {
                            (true, Some((stock, _))) => Some(model::GussetSpec {
                                stock: *stock,
                                leg: model::length(100.),
                                chamfer: None,
                            }),
                            (true, None) => {
                                self.error = Some(
                                    "Add sheet stock in Project → Materials for gussets".into(),
                                );
                                None
                            }
                            (false, _) => None,
                        };
                    }
                    if let Some(g) = joint.gusset.as_mut() {
                        controls::inspector_combo(ui, "frame-gusset-stock")
                            .selected_text(sheet_name(g.stock))
                            .show_ui(ui, |ui| {
                                for (id, name) in &sheets {
                                    if ui.selectable_label(g.stock == *id, name).clicked() {
                                        g.stock = *id;
                                    }
                                }
                            });
                        let mm = |d: &multicad_core::constraint_sketch::Dimension| {
                            d.value_in(
                                multicad_core::parameters::Unit::Millimeter,
                                Some(parameters),
                            )
                            .unwrap_or_default()
                        };
                        let mut leg = mm(&g.leg);
                        let mut chamfer = g.chamfer.as_ref().map_or(0., mm);
                        ui.horizontal(|ui| {
                            ui.label(crate::localization::text("Gusset leg (mm)"));
                            if ui
                                .add(egui::DragValue::new(&mut leg).range(1.0..=5000.0))
                                .changed()
                            {
                                g.leg = model::length(leg);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label(crate::localization::text("Corner chamfer (mm)"));
                            if ui
                                .add(egui::DragValue::new(&mut chamfer).range(0.0..=5000.0))
                                .changed()
                            {
                                g.chamfer = (chamfer > 0.).then(|| model::length(chamfer));
                            }
                        });
                    }
                }
                if incident.len() == 1 {
                    let mut on = joint.end_cap.is_some();
                    if ui
                        .checkbox(&mut on, crate::localization::text("End cap"))
                        .changed()
                    {
                        joint.end_cap = match (on, sheets.first()) {
                            (true, Some((stock, _))) => Some(model::EndCapSpec { stock: *stock }),
                            (true, None) => {
                                self.error = Some(
                                    "Add sheet stock in Project → Materials for end caps".into(),
                                );
                                None
                            }
                            (false, _) => None,
                        };
                    }
                    if let Some(c) = joint.end_cap.as_mut() {
                        controls::inspector_combo(ui, "frame-end-cap-stock")
                            .selected_text(sheet_name(c.stock))
                            .show_ui(ui, |ui| {
                                for (id, name) in &sheets {
                                    if ui.selectable_label(c.stock == *id, name).clicked() {
                                        c.stock = *id;
                                    }
                                }
                            });
                    }
                }
            }
            // Member order where three or more members end here.
            let ends: Vec<EntityId> = incident.clone();
            let station = matches!(
                self.definition.node(node).map(|n| &n.position),
                Some(NodePosition::Along { .. })
            );
            if ends.len() >= 3 && !station && !slot {
                let mut order = joint.order.clone().unwrap_or_else(|| {
                    // The derived order: the member others are cut against
                    // first.
                    let through = self.joint(node).and_then(|j| {
                        let mut counts = BTreeMap::<EntityId, usize>::new();
                        for p in &j.pairs {
                            *counts.entry(p.members[1]).or_default() += 1;
                        }
                        counts.into_iter().max_by_key(|(_, c)| *c).map(|(m, _)| m)
                    });
                    let mut order: Vec<EntityId> = through.into_iter().collect();
                    order.extend(ends.iter().copied().filter(|m| Some(*m) != through));
                    order
                });
                ui.label(crate::localization::text("Member order (the first runs through; each later one is cut against the earlier ones)"));
                let mut moved = None;
                for (k, m) in order.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let name = self.member_name(*m);
                        ui.label(format!(
                            "{}. {}{}",
                            k + 1,
                            name,
                            if k == 0 { " (through)" } else { "" }
                        ));
                        if k > 0 && ui.small_button(format!("Move {name} up")).clicked() {
                            moved = Some(k);
                        }
                    });
                }
                if let Some(k) = moved {
                    order.swap(k - 1, k);
                    joint.order = Some(order);
                    joint.through = None;
                    joint.corner = None;
                    self.corner_menu = None;
                }
            }
            // Split a member at its station; merge two collinear members.
            if let Some(NodePosition::Along { member, .. }) =
                self.definition.node(node).map(|n| n.position.clone())
                && ui
                    .button(format!("Split {} here", self.member_name(member)))
                    .on_hover_text(crate::localization::text(
                        "The member keeps its Part up to this node; a new member continues",
                    ))
                    .clicked()
            {
                match self.split(document, parameters, member, node) {
                    Ok(()) => changed = true,
                    Err(e) => self.error = Some(e),
                }
            }
            if let [a, b] = ends.as_slice()
                && !station
                && {
                    let mut probe = self.definition.clone();
                    probe.merge_members(parameters, *a, *b).is_ok()
                }
                && ui
                    .button(format!(
                        "Merge {} and {}",
                        self.member_name(*a),
                        self.member_name(*b)
                    ))
                    .on_hover_text(crate::localization::text(
                        "The first member runs on and keeps its Part",
                    ))
                    .clicked()
            {
                match self.definition.merge_members(parameters, *a, *b) {
                    Ok(()) => {
                        self.new_members.remove(b);
                        self.selected_node = None;
                        changed = true;
                    }
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
            // A temporary drawing plane through two members meeting here.
            if self.temp_plane.is_none() {
                for (i, a) in ends.iter().enumerate() {
                    for b in ends.iter().skip(i + 1) {
                        let Some(plane) = self.plane_through(parameters, node, *a, *b) else {
                            continue;
                        };
                        let label = format!(
                            "Draw on the plane of {} and {}",
                            self.member_name(*a),
                            self.member_name(*b)
                        );
                        if ui.button(&label).clicked() {
                            self.dismiss_corner_menu();
                            self.temp_plane =
                                Some((plane, label.replacen("Draw on", "Drawing on", 1)));
                            self.drawing = true;
                            self.z_lock = false;
                            self.chain.clear();
                            self.selected_node = None;
                        }
                    }
                }
            }
            if picked {
                // A joint kind or through member replaces a corner
                // construction and a member order.
                joint.corner = None;
                joint.order = None;
                self.corner_menu = None;
            }
            if joint != before {
                if let Some(menu) = self.corner_menu.as_mut() {
                    // Keep a typed gap when the dropdown restores or applies.
                    menu.before.get_or_insert_with(|| JointOverride {
                        node,
                        ..Default::default()
                    });
                    if let Some(b) = menu.before.as_mut() {
                        b.gap = joint.gap.clone();
                    }
                }
                self.definition.set_joint(joint);
                changed = true;
            }
        }
        ui.separator();
        ui.label(crate::localization::text("Frame name"));
        changed |= ui
            .add_enabled(
                !self.editing,
                crate::controls::inspector_text_edit(&mut self.name)
                    .desired_width(ui.available_width()),
            )
            .changed();
        // Plane: chosen before the first node.
        if self.direct_member.is_none() {
            ui.label(crate::localization::text("Drawing plane"));
            let choices = plane_choices(document);
            let current = choices
                .iter()
                .find(|(_, p)| *p == self.definition.plane)
                .map(|(label, _)| label.clone());
            let empty = self.definition.nodes.is_empty();
            ui.add_enabled_ui(empty, |ui| {
                controls::inspector_combo(ui, "frame-plane")
                    .selected_text(
                        current
                            .clone()
                            .or_else(|| self.face_label.clone())
                            .unwrap_or_else(|| "Custom plane".into()),
                    )
                    .show_ui(ui, |ui| {
                        for (label, plane) in &choices {
                            if ui
                                .selectable_label(current.as_ref() == Some(label), label)
                                .clicked()
                            {
                                self.definition.plane = plane.clone();
                                self.face_label = None;
                                changed = true;
                            }
                        }
                    });
                let label = if self.picking_face {
                    "Click a planar face…"
                } else {
                    "Pick a planar face"
                };
                if ui
                    .button(label)
                    .on_hover_text(crate::localization::text(
                        "Then click a flat face of a model body to draw on it",
                    ))
                    .clicked()
                {
                    self.picking_face = !self.picking_face;
                    self.drawing = false;
                }
            });
        }
        // Profile stock with pictures and plain names.
        ui.label(crate::localization::text("Profile stock"));
        let stocks = super::weldment::profile_stock_specs(document, false);
        let stock_kind = crate::materials::ToolStock::Profile;
        let selected = self
            .stock
            .and_then(|id| stocks.iter().find(|(s, ..)| *s == id))
            .map_or_else(
                || crate::localization::text("Choose profile stock").to_owned(),
                |(_, spec, name)| {
                    crate::materials::profile_picker::description(spec)
                        .unwrap_or_else(|| name.clone())
                },
            );
        let create = if stocks.is_empty() {
            stock_kind.show_empty_state(ui)
        } else {
            controls::inspector_combo(ui, "frame-stock")
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    ui.set_min_width(260.);
                    for (id, spec, name) in &stocks {
                        let is = self.stock == Some(*id);
                        if crate::materials::profile_picker::stock_row(ui, is, spec, name).clicked()
                            && !is
                        {
                            self.select_stock(*id);
                            changed = true;
                        }
                    }
                    ui.button(crate::localization::text("New profile stock…"))
                        .clicked()
                })
                .inner
                .unwrap_or(false)
        };
        if create {
            return Some(ModelEvent::CreateStock(stock_kind));
        }
        if let Some(member) = self.direct_member {
            ui.strong(self.member_name(member));
            if let Ok(pose) = self.placement_pose(document, parameters)
                && let Some(after) = self.placement.show(ui, pose, true)
            {
                match self.apply_placement(pose, after, parameters) {
                    Ok(()) => changed = true,
                    Err(error) => self.error = Some(error),
                }
            }
            if ui
                .button(crate::localization::text("Finish member placement"))
                .clicked()
            {
                self.direct_member = None;
            }
        } else if ui
            .add_enabled(
                self.stock.is_some(),
                egui::Button::new(crate::localization::text("Place member in 3D")),
            )
            .clicked()
        {
            match self.begin_direct_member(None) {
                Ok(()) => changed = true,
                Err(error) => self.error = Some(error),
            }
        }
        if self.direct_member.is_none() {
            ui.label(crate::localization::text("Section placement"));
            controls::inspector_combo(ui, "frame-side")
                .selected_text(side_label(self.definition.side))
                .show_ui(ui, |ui| {
                    for (side, label) in SIDES {
                        if ui
                            .selectable_label(self.definition.side == side, label)
                            .clicked()
                        {
                            self.definition.side = side;
                            changed = true;
                        }
                    }
                });
            ui.separator();
            if self.moving.is_some() {
                ui.small(crate::localization::text(
                    "Click the new position on the plane; Esc keeps the node where it is.",
                ));
            }
            ui.separator();
            // Drawing.
            let draw_label = if self.drawing {
                "Stop drawing"
            } else {
                "Draw in viewport"
            };
            ui.horizontal(|ui| {
                if ui.button(draw_label).clicked() {
                    self.direct_member = None;
                    self.drawing = !self.drawing;
                    self.chain.clear();
                    self.dismiss_corner_menu();
                }
                ui.small(crate::localization::localized_format!(
                    "{} members · {} nodes",
                    "Profile: {} · Knoten: {}",
                    self.definition.members.len(),
                    self.definition.nodes.len()
                ));
            });
            if ui
                .checkbox(
                    &mut self.z_lock,
                    crate::localization::text("Z lock (draw along the plane normal)"),
                )
                .changed()
            {
                self.chain.clear();
            }
            if self.drawing {
                ui.small(if self.z_lock {
                "Click the node a member rises from, then click along the normal or type the rise. Each rise ends its member."
            } else {
                "Click nodes on the plane, or on a member for a T; click the first node to close the loop. Backspace removes the last node, Esc cancels the pending segment, Enter ends the chain."
            });
            }
            if self.chain.is_empty() && !self.z_lock && self.temp_plane.is_none() {
                ui.horizontal(|ui| {
                    changed |= self.start[0].show_compact(
                        ui,
                        "frame-start-u",
                        "Start u",
                        "First node, along the plane's u axis",
                    );
                    changed |= self.start[1].show_compact(
                        ui,
                        "frame-start-v",
                        "Start v",
                        "First node, along the plane's v axis",
                    );
                });
            }
            ui.label(if self.z_lock {
                format!(
                    "Rise along the plane normal ({}, negative goes down)",
                    self.segment_length.unit()
                )
            } else {
                format!("Segment length ({})", self.segment_length.unit())
            });
            let length_response = ui.add(
                crate::controls::inspector_text_edit(&mut self.segment_length.text)
                    .id_salt("frame-segment-length")
                    .hint_text(crate::localization::text("1000, 1 m, 39 in or =$width")),
            );
            ui.label(crate::localization::text(
                "Turn from the previous member (deg, counterclockwise)",
            ));
            let angle_response = ui.add(
                crate::controls::inspector_text_edit(&mut self.segment_angle.text)
                    .id_salt("frame-segment-angle")
                    .hint_text("90"),
            );
            // Enter in the length field adds the segment; the turn is set first.
            let entered =
                length_response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let _ = angle_response;
            ui.horizontal(|ui| {
                if ui
                    .button(crate::localization::text("Add segment"))
                    .clicked()
                    || entered
                {
                    match self.add_segment(document, parameters) {
                        Ok(()) => changed = true,
                        Err(e) => self.error = Some(e),
                    }
                }
                if ui
                    .add_enabled(
                        self.chain.len() >= 3,
                        egui::Button::new(crate::localization::text("Close loop")),
                    )
                    .clicked()
                {
                    match self.close_loop() {
                        Ok(()) => changed = true,
                        Err(e) => self.error = Some(e),
                    }
                }
            });
        }
        ui.separator();
        form::preview_status(ui, self.stamp, preview);
        let validation = self.request(document, enabled);
        if let Err(error) = &validation {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if let Some((_, Err(error))) = &self.report
            && validation.is_ok()
        {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        let action = form::actions(ui, validation.is_ok(), changed, self.stamp, preview);
        if action == Some(FormAction::Cancel) {
            return Some(ModelEvent::Cancel);
        }
        if changed {
            self.changed();
            if action != Some(FormAction::Preview) {
                return Some(ModelEvent::Changed);
            }
        }
        match action {
            Some(FormAction::Preview) => match self.model_request(document, enabled) {
                Ok(request) => Some(ModelEvent::Preview {
                    stamp: self.stamp,
                    request,
                }),
                Err(error) => {
                    self.error = Some(error);
                    None
                }
            },
            Some(FormAction::Apply)
                if preview.ready(self.stamp) && self.request(document, enabled).is_ok() =>
            {
                Some(ModelEvent::Apply)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modeling::diagram::harness::{self, WIDTHS};
    use multicad_core::{
        commands::Channel,
        document::{Entity, EntityData},
        materials::{LibraryDefinition, ProfileShape, Stock, StockKind, prepare_library},
    };

    fn session() -> Session {
        let mut s = Session::new(Document::new("Frame panel").unwrap()).unwrap();
        let steel = Entity::new(
            "Steel",
            EntityData::Material {
                density_kg_m3: Some(7850.),
                color_rgba: [120, 124, 130, 255],
                section_hatch: None,
            },
        );
        let stock = LibraryDefinition::Stock(Stock {
            material: steel.id,
            paneling: None,
            specification: StockKind::Profile {
                designation: "L 40×40×4".into(),
                length_mm: 6000.,
                width_mm: 40.,
                height_mm: 40.,
                wall_mm: Some(4.),
                shape: ProfileShape::Angle,
                section: None,
                corner_radius_mm: None,
                web_mm: None,
                standard_size: None,
                saw_kerf_mm: None,
            },
        })
        .entity(EntityId::new(), "L 40×40×4")
        .unwrap();
        s.commit(prepare_library(&s, 0, Actor::local(Channel::Ui), &[steel, stock]).unwrap())
            .unwrap();
        s
    }

    #[test]
    fn passive_frame_view_reprojects_the_pending_segment_and_keeps_input_in_the_active_view() {
        let session = session();
        let mut panel = FramePanel::new(session.document(), "Frame".into()).unwrap();
        panel.segment_length.text = "100".into();
        panel
            .add_segment(session.document(), session.parameters())
            .unwrap();
        panel.drawing = true;

        let size = egui::vec2(400., 340.);
        let primary = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let secondary = primary.translate(egui::vec2(size.x, 0.));
        let input = |events| egui::RawInput {
            screen_rect: Some(primary.union(secondary)),
            events,
            ..Default::default()
        };
        let primary_camera = Camera {
            yaw: Camera::PLAN_YAW,
            pitch: std::f32::consts::FRAC_PI_2,
            target: [50., 40., 0.],
            scale: 2.,
            ..Camera::default()
        };
        let secondary_camera = Camera {
            yaw: Camera::PLAN_YAW + 0.6,
            pitch: 0.6,
            ..primary_camera
        };
        let screen = |camera: Camera, rect, point| {
            let [x, y, _] = camera.project(point, rect);
            egui::pos2(x, y)
        };
        let ctx = egui::Context::default();
        ctx.run_ui(input(vec![]), |ui| {
            let changed = panel.viewport(
                &session,
                TerminationViewport {
                    scene: None,
                    report: None,
                    camera: primary_camera,
                    rect: primary,
                    pointer: Some(screen(primary_camera, primary, [100., 80., 0.])),
                    clicked: false,
                    painter: &ui.painter_at(primary),
                    section: None,
                },
            );
            assert!(!changed);
        })
        .drop_without_applying_deltas();
        assert!(distance3(panel.hover_world.unwrap(), [100., 80., 0.]) < 1e-8);

        let passive = |panel: &FramePanel, events| {
            ctx.run_ui(input(events), |ui| {
                panel.paint_passive_viewport(
                    &ui.painter_at(secondary),
                    secondary,
                    secondary_camera,
                );
            })
        };
        let has_segment = |output: &egui::FullOutput, a, b| {
            let screen = |p| screen(secondary_camera, secondary, p);
            output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::LineSegment { points, .. }
                    if points[0].distance(screen(a)) < 0.01 && points[1].distance(screen(b)) < 0.01)
            })
        };
        let click = egui::Event::PointerButton {
            pos: secondary.center(),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        };
        let source = panel.definition.clone();
        let stamp = panel.stamp();
        let output = passive(&panel, vec![click]);
        assert!(has_segment(&output, [0., 0., 0.], [100., 0., 0.]));
        assert!(has_segment(&output, [100., 0., 0.], [100., 80., 0.]));
        output.drop_without_applying_deltas();
        assert_eq!(panel.definition, source);
        assert_eq!(panel.stamp(), stamp);

        assert_eq!(panel.outline_key(OutlineKey::Cancel), Some(false));
        let output = passive(&panel, vec![]);
        assert!(has_segment(&output, [0., 0., 0.], [100., 0., 0.]));
        assert!(!has_segment(&output, [100., 0., 0.], [100., 80., 0.]));
        output.drop_without_applying_deltas();
        assert_eq!(panel.definition, source);
    }

    #[test]
    fn direct_member_moves_keep_the_fixed_endpoint_and_preserve_links_that_still_fit() {
        let session = session();
        let document = session.document().clone();
        let parameters = session.parameters();
        let absolute = |u, v| NodePosition::Absolute {
            u: length(u),
            v: length(v),
            w: None,
        };
        let mut panel = FramePanel::new(&document, "Frame".into()).unwrap();
        let start = panel.definition.add_node(absolute(0., 0.));
        let polar = NodePosition::Polar {
            from: start,
            length: length(100.),
            angle: angle(0.),
            rise: Some(length(20.)),
        };
        let end = panel.definition.add_node(polar.clone());
        let member = panel.definition.add_member(start, end);
        panel.begin_direct_member(Some(member)).unwrap();

        let before = panel.placement_pose(&document, parameters).unwrap();
        let shift = [30., -10., 15.];
        let translated = Pose {
            points: before
                .points
                .map(|point| std::array::from_fn(|axis| point[axis] + shift[axis])),
            roll_deg: 30.,
            ..before
        };
        panel
            .apply_placement(before, translated, parameters)
            .unwrap();
        assert_eq!(panel.definition.node(end).unwrap().position, polar);
        let placed = panel.placement_pose(&document, parameters).unwrap();
        assert_eq!(placed.points, translated.points);
        assert!((placed.roll_deg - translated.roll_deg).abs() < 1e-8);

        let endpoint_edit = Pose {
            points: [[60., -20., 25.], placed.points[1]],
            ..placed
        };
        panel
            .apply_placement(placed, endpoint_edit, parameters)
            .unwrap();
        assert!(matches!(
            panel.definition.node(end).unwrap().position,
            NodePosition::Absolute { .. }
        ));
        let placed = panel.placement_pose(&document, parameters).unwrap();
        assert_eq!(placed.points, endpoint_edit.points);
        assert_eq!(placed.roll_deg, endpoint_edit.roll_deg);

        let mut panel = FramePanel::new(&document, "Station frame".into()).unwrap();
        let start = panel.definition.add_node(absolute(0., 0.));
        let offset = NodePosition::Polar {
            from: start,
            length: length(20.),
            angle: angle(90.),
            rise: None,
        };
        let support_start = panel.definition.add_node(offset.clone());
        let support_end = panel.definition.add_node(absolute(200., 20.));
        let support = panel.definition.add_member(support_start, support_end);
        let end = panel
            .definition
            .add_station(support, length(80.), false)
            .unwrap();
        let member = panel.definition.add_member(start, end);
        panel.begin_direct_member(Some(member)).unwrap();
        let before = panel.placement_pose(&document, parameters).unwrap();
        // Moving Start also shortens the station's supporting member below
        // 80 mm, so the linked station cannot even be evaluated in this draft.
        let endpoint_edit = Pose {
            points: [[190., 30., 0.], before.points[1]],
            ..before
        };
        panel
            .apply_placement(before, endpoint_edit, parameters)
            .unwrap();
        let placed = panel.placement_pose(&document, parameters).unwrap();
        for i in 0..2 {
            assert!(distance3(placed.points[i], endpoint_edit.points[i]) < 1e-8);
        }
        assert_eq!(
            panel.definition.node(support_start).unwrap().position,
            offset
        );
        let draft = panel.definition.clone();
        let collision = Pose {
            points: [[200., 20., 0.], placed.points[1]],
            ..placed
        };
        assert!(
            panel
                .apply_placement(placed, collision, parameters)
                .is_err()
        );
        assert_eq!(panel.definition, draft);
        assert_eq!(session.document(), &document);
    }

    #[test]
    fn the_placement_diagram_links_offset_and_roll_callouts_to_their_fields() {
        let session = session();
        let document = session.document().clone();
        for width in WIDTHS {
            let mut panel = FramePanel::new(&document, "Frame".into()).unwrap();
            panel.add_segment(&document, session.parameters()).unwrap();
            panel.selected_member = Some(panel.definition.members[0].id);
            let ctx = egui::Context::default();
            let mut show = |ui: &mut egui::Ui| {
                panel.show(ui, &document, true, PreviewState::Idle);
            };
            harness::edit_through_callout(&ctx, width, "Offset across 0 mm", "-15", &mut show);
            harness::edit_through_callout(&ctx, width, "∠ Roll 0°", "90", &mut show);
            let m = &panel.definition.members[0];
            assert_eq!(
                m.offset.as_ref().map(|o| o[0].clone()),
                Some(length(-15.)),
                "{width}"
            );
            assert_eq!(m.roll, Some(angle(90.)), "{width}");
        }
    }
}
