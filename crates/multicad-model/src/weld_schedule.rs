//! Weld schedule, member cut groups and weld-plan drawing annotations. The
//! schedule shows every solved weld in authored order with new rows placed
//! by the current world positions of their joints.
//! These records are documentation for drawings and schedules (CAD-89), not
//! welding procedures, distortion, strength or heat-input calculations.
use crate::{MemberRecord, Model, ModelError, error};
use multicad_core::{
    constraint_sketch::Dimension,
    document::{Document, DocumentError, EntityId},
    drawings::{Annotation, AnnotationKind, DrawingView, WeldSide, WeldSymbol, view_coordinates},
    model::{
        self, ConnectionKind, EndCut, ResolvedConnection, ResolvedMember, WeldDefinition,
        WeldScheduleRow, WeldScheduleStatus,
    },
    parameters::{EvaluatedParameters, Unit},
};
use multicad_precision::PortableMath as _;
use std::collections::{BTreeMap, BTreeSet};

#[path = "weld_display.rs"]
mod display;

#[derive(Clone, Debug, PartialEq)]
pub struct WeldRecord {
    pub weld: EntityId,
    pub mark: String,
    /// The sequence holding the weld and its 1-based step, if sequenced.
    pub sequence: Option<EntityId>,
    pub step: Option<usize>,
    pub step_note: String,
    pub schedule_status: WeldScheduleStatus,
    pub connection: EntityId,
    pub connection_name: String,
    pub kind: ConnectionKind,
    /// Member Parts in connection order (terminating or branch first).
    pub members: [EntityId; 2],
    pub member_names: [String; 2],
    /// Where the member paths meet, in world millimeters.
    pub position: [f64; 3],
    /// A point and normal on the first member's resolved joint interface.
    pub joint_plane: ([f64; 3], [f64; 3]),
    /// Outside perimeter of the first member's plane-cut end, measured on
    /// the cut plane; none for copes.
    pub joint_perimeter_mm: Option<f64>,
    /// The weld preparation of the joint's cut ends, for frame joints that
    /// bevel them (CAD-444).
    pub prep: Option<model::ResolvedPrep>,
    pub symbol: WeldSymbol,
    pub side: WeldSide,
    pub size_mm: Option<f64>,
    pub length_mm: Option<f64>,
    pub all_around: bool,
    pub field: bool,
    pub process: String,
    pub notes: String,
}

/// Identical member cuts: same stock, overall length and end treatments.
#[derive(Clone, Debug, PartialEq)]
pub struct CutGroup {
    pub quantity: usize,
    pub parts: Vec<EntityId>,
    pub names: Vec<String>,
    pub stock: EntityId,
    pub designation: String,
    pub length_mm: f64,
    /// End treatments as (kind label, angle), start then end of the first
    /// member in the group.
    pub ends: [(String, f64); 2],
    /// The long point section face of each angled plane-cut end, start then
    /// end of the first member in the group.
    pub long_faces: [Option<&'static str>; 2],
    /// With two angled plane-cut ends: whether their long points lie on the
    /// "same face", "opposite faces" or "adjacent faces" of the section. It
    /// does not change when a member is turned end for end.
    pub long_points: Option<&'static str>,
}
/// End treatment labels with angles in hundredths of a degree.
type EndKey = [(String, i64); 2];
/// How the long points of a member's two ends relate.
fn long_points(r: &MemberRecord) -> Option<&'static str> {
    let (a, b) = (r.ends[0].long_point?, r.ends[1].long_point?);
    let d: f64 = (0..3).map(|i| a.direction[i] * b.direction[i]).sum();
    Some(if d > 0.5 {
        "same face"
    } else if d < -0.5 {
        "opposite faces"
    } else {
        "adjacent faces"
    })
}
/// An end treatment's label: the joint kind, with its weld preparation
/// ("butt, bevel 45° land 1 mm").
fn end_label(e: &crate::EndRecord) -> String {
    let kind = e.kind.map_or("square".to_owned(), |k| k.label().to_owned());
    match e.prep {
        Some(p) => format!(
            "{kind}, {} {}° land {} mm",
            p.groove.label(),
            number(Some(p.angle_deg)),
            number(Some(p.land_mm))
        ),
        None => kind,
    }
}
/// A sequenced weld's sequence, 1-based step and note.
type Step = (EntityId, usize, String);
fn end_key(r: &MemberRecord) -> EndKey {
    let key = |e: &crate::EndRecord| (end_label(e), (e.angle_deg * 100.).round() as i64);
    let mut ends = [key(&r.ends[0]), key(&r.ends[1])];
    // A member turned end for end is the same cut.
    ends.sort();
    ends
}
/// Group member records into identical cuts with a quantity. Lengths match
/// within 0.01 mm, angles within 0.01° and the long points of two angled
/// ends must relate the same way.
pub fn group_cuts(records: &[MemberRecord]) -> Vec<CutGroup> {
    let mut groups: Vec<(CutGroup, EndKey, i64)> = vec![];
    for r in records {
        let (ends, length) = (end_key(r), (r.length_mm * 100.).round() as i64);
        let relation = long_points(r);
        if let Some((g, ..)) = groups.iter_mut().find(|(g, e, l)| {
            g.stock == r.stock && *e == ends && *l == length && g.long_points == relation
        }) {
            g.quantity += 1;
            g.parts.push(r.part);
            g.names.push(r.name.clone());
            continue;
        }
        let label = |e: &crate::EndRecord| (end_label(e), e.angle_deg);
        groups.push((
            CutGroup {
                quantity: 1,
                parts: vec![r.part],
                names: vec![r.name.clone()],
                stock: r.stock,
                designation: r.designation.clone(),
                length_mm: r.length_mm,
                ends: [label(&r.ends[0]), label(&r.ends[1])],
                long_faces: r.ends.each_ref().map(|e| e.long_point.map(|p| p.face)),
                long_points: relation,
            },
            ends,
            length,
        ));
    }
    groups.into_iter().map(|(g, ..)| g).collect()
}

fn mm(d: &Option<Dimension>, p: &EvaluatedParameters) -> Result<Option<f64>, DocumentError> {
    d.as_ref()
        .map(|d| {
            d.value_in(Unit::Millimeter, Some(p))
                .map_err(|e| DocumentError::Invalid(e.to_string()))
        })
        .transpose()
}
/// Perimeter of the member's outside where the plane cut meets it: each
/// outline point is moved along the axis onto the cut plane.
fn cut_perimeter(member: &ResolvedMember, point: [f64; 3], normal: [f64; 3], angle: f64) -> f64 {
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    if member.section.shape == multicad_core::materials::ProfileShape::Round {
        // An ellipse with semi-axes r and r / cos(angle), by Ramanujan's
        // second approximation.
        let a = member.section.width_mm / 2.;
        let b = a / angle.to_radians().portable_cos();
        let h = ((a - b) / (a + b)).powi(2);
        return std::f64::consts::PI * (a + b) * (1. + 3. * h / (10. + (4. - 3. * h).sqrt()));
    }
    let axis = member.frame.axis;
    let s = member.axial(point);
    let projected: Vec<[f64; 3]> = member
        .outline_world(s)
        .into_iter()
        .map(|q| {
            let t = dot([point[0] - q[0], point[1] - q[1], point[2] - q[2]], normal)
                / dot(axis, normal);
            [q[0] + axis[0] * t, q[1] + axis[1] * t, q[2] + axis[2] * t]
        })
        .collect();
    (0..projected.len())
        .map(|i| {
            let (a, b) = (projected[i], projected[(i + 1) % projected.len()]);
            ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2)).sqrt()
        })
        .sum()
}

struct SolvedWeld {
    kind: ConnectionKind,
    members: [EntityId; 2],
    first_member: ResolvedMember,
    joint: ResolvedConnection,
    prep: Option<model::ResolvedPrep>,
}

impl SolvedWeld {
    fn joint_plane(&self) -> ([f64; 3], [f64; 3]) {
        self.joint.treatments[0].map_or(
            (self.joint.point, self.first_member.frame.axis),
            |treatment| match treatment.cut {
                EndCut::Plane { point, normal }
                | EndCut::Cope { point, normal, .. }
                | EndCut::Notch { point, normal, .. }
                | EndCut::Tabbed { point, normal, .. } => (point, normal),
            },
        )
    }
}

impl Model {
    fn snapshot_member(
        &self,
        document: &Document,
        parameters: &EvaluatedParameters,
        part: EntityId,
    ) -> Result<ResolvedMember, ModelError> {
        let feature = model::member_feature(document, part)
            .ok_or_else(|| error(Some(part), "The welded Part is no longer a member"))?;
        let e = |e: DocumentError| error(Some(feature), e);
        let source = model::read_member(document, feature).map_err(e)?;
        let segment = self
            .snapshot()
            .member_paths
            .get(&feature)
            .ok_or_else(|| error(Some(feature), "The welded member was not evaluated"))?;
        let pose = model::panel_pose_after(document, parameters, part, feature).map_err(e)?;
        model::resolve_member(document, parameters, &source, *segment)
            .map(|m| m.transformed(pose))
            .map_err(e)
    }
    fn solve_weld(
        &self,
        document: &Document,
        parameters: &EvaluatedParameters,
        id: EntityId,
        weld: &WeldDefinition,
    ) -> Result<SolvedWeld, ModelError> {
        let e = |cause: DocumentError| error(Some(id), cause);
        if let Some(frame_joint) = weld.frame_joint {
            let frame = model::frame_weld_joint(document, parameters, weld.connection, frame_joint)
                .map_err(e)?;
            let [first_member, _] = frame.members;
            return Ok(SolvedWeld {
                kind: frame.pair.kind,
                members: frame.parts,
                first_member,
                joint: frame.connection,
                prep: frame.prep,
            });
        }
        let source = model::read_connection(document, weld.connection).map_err(e)?;
        let [first, second] = source.members;
        let first_member = self.snapshot_member(document, parameters, first)?;
        let second_member = self.snapshot_member(document, parameters, second)?;
        let gap = source.gap_mm(parameters).map_err(e)?;
        let joint = source
            .resolve(&first_member, &second_member, gap)
            .map_err(e)?;
        Ok(SolvedWeld {
            kind: source.kind,
            members: source.members,
            first_member,
            joint,
            prep: None,
        })
    }
    /// Every weld in suggested or saved schedule order.
    pub fn weld_schedule(&self, document: &Document) -> Result<Vec<WeldRecord>, ModelError> {
        let parameters =
            multicad_core::parameters::evaluate(document).map_err(|e| error(None, e))?;
        let mut authored_order = Vec::new();
        let mut authored_steps = BTreeMap::<EntityId, Step>::new();
        for s in model::sequences(document) {
            let sequence =
                model::read_sequence(document, s.id).map_err(|e| error(Some(s.id), e))?;
            for (i, step) in sequence
                .steps
                .into_iter()
                .filter(|step| document.get(step.weld).is_some())
                .enumerate()
            {
                authored_order.push(step.weld);
                authored_steps.insert(step.weld, (s.id, i + 1, step.note));
            }
        }
        let saved_order = model::weld_schedule_order(document).map_err(|e| error(None, e))?;
        let anchors = saved_order.as_deref().unwrap_or(&authored_order);
        let name = |id: EntityId| document.get(id).map(|e| e.name.clone()).unwrap_or_default();
        let mut out = vec![];
        for id in model::welds(document).map(|entity| entity.id) {
            let e = |e: DocumentError| error(Some(id), e);
            let weld = model::read_weld(document, id).map_err(e)?;
            let solved = self.solve_weld(document, &parameters, id, &weld)?;
            let joint_perimeter_mm = match solved.joint.treatments[0] {
                Some(t) => match t.cut {
                    EndCut::Plane { point, normal } => Some(cut_perimeter(
                        &solved.first_member,
                        point,
                        normal,
                        t.angle_deg,
                    )),
                    EndCut::Cope { .. } | EndCut::Notch { .. } | EndCut::Tabbed { .. } => None,
                },
                None => None,
            };
            let (sequence, step, step_note) = match authored_steps.remove(&id) {
                Some((s, i, note)) => (Some(s), Some(i), note),
                None => (None, None, String::new()),
            };
            out.push(WeldRecord {
                weld: id,
                mark: weld.mark.trim().to_owned(),
                sequence,
                step,
                step_note,
                schedule_status: WeldScheduleStatus::Suggested,
                connection: weld.connection,
                connection_name: name(weld.connection),
                kind: solved.kind,
                members: solved.members,
                member_names: solved.members.map(name),
                prep: solved.prep,
                position: solved.joint.point,
                joint_plane: solved.joint_plane(),
                joint_perimeter_mm,
                symbol: weld.symbol,
                side: weld.side,
                size_mm: mm(&weld.size, &parameters).map_err(e)?,
                length_mm: mm(&weld.length, &parameters).map_err(e)?,
                all_around: weld.all_around,
                field: weld.field,
                process: weld.process,
                notes: weld.notes,
            });
        }
        Ok(schedule_order(
            out,
            anchors,
            saved_order.is_some() || !authored_order.is_empty(),
        ))
    }

    pub fn weld_schedule_rows(
        &self,
        document: &Document,
    ) -> Result<Vec<WeldScheduleRow>, ModelError> {
        Ok(self
            .weld_schedule(document)?
            .into_iter()
            .map(|record| WeldScheduleRow {
                weld: record.weld,
                mark: record.mark,
                joint: record.connection_name,
                notes: join_notes(&record.step_note, &record.notes, "\n"),
                status: record.schedule_status,
            })
            .collect())
    }
}

fn schedule_order(
    mut records: Vec<WeldRecord>,
    anchors: &[EntityId],
    has_saved_order: bool,
) -> Vec<WeldRecord> {
    if records.is_empty() {
        return records;
    }
    let mut axes = [0, 1, 2];
    let spreads: [f64; 3] = std::array::from_fn(|axis| {
        let (min, max) =
            records
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), record| {
                    (
                        min.min(record.position[axis]),
                        max.max(record.position[axis]),
                    )
                });
        max - min
    });
    // Visit joints along the longest extent of the work, using the other
    // coordinates and the unique weld mark to break ties deterministically.
    axes.sort_by(|&a, &b| spreads[b].total_cmp(&spreads[a]).then(a.cmp(&b)));
    records.sort_by(|a, b| {
        axes.iter()
            .map(|&axis| a.position[axis].total_cmp(&b.position[axis]))
            .find(|ordering| !ordering.is_eq())
            .unwrap_or_else(|| a.mark.cmp(&b.mark))
    });
    if !has_saved_order {
        return records;
    }
    let anchored: BTreeSet<_> = anchors.iter().copied().collect();
    let mut before = BTreeMap::new();
    let mut saved = BTreeMap::new();
    let mut inserted = Vec::new();
    // Gather new rows before their next spatial neighbor. Visiting the saved
    // anchors below keeps every authored relative order intact.
    for mut record in records {
        if anchored.contains(&record.weld) {
            record.schedule_status = WeldScheduleStatus::Saved;
            before.insert(record.weld, std::mem::take(&mut inserted));
            saved.insert(record.weld, record);
        } else {
            record.schedule_status = WeldScheduleStatus::Inserted;
            inserted.push(record);
        }
    }
    let mut ordered = Vec::new();
    for anchor in anchors {
        if let Some(record) = saved.remove(anchor) {
            ordered.extend(before.remove(anchor).unwrap_or_default());
            ordered.push(record);
        }
    }
    ordered.extend(inserted);
    ordered
}

pub(crate) fn join_notes(step_note: &str, weld_note: &str, separator: &str) -> String {
    [step_note, weld_note]
        .into_iter()
        .filter(|note| !note.is_empty())
        .collect::<Vec<_>>()
        .join(separator)
}

fn number(v: Option<f64>) -> String {
    v.map_or(String::new(), |v| {
        let s = format!("{v:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    })
}
fn symbol_label(s: WeldSymbol) -> &'static str {
    match s {
        WeldSymbol::Fillet => "fillet",
        WeldSymbol::SquareGroove => "square groove",
        WeldSymbol::VGroove => "V groove",
        WeldSymbol::BevelGroove => "bevel groove",
        WeldSymbol::Plug => "plug",
        WeldSymbol::Spot => "spot",
        WeldSymbol::Seam => "seam",
    }
}
pub(crate) fn weld_annotation(
    record: &WeldRecord,
    id: EntityId,
    points_mm: [[f64; 2]; 2],
    mark: String,
) -> Annotation {
    let tail = if record.process.is_empty() {
        mark
    } else {
        format!("{mark} {}", record.process)
    };
    Annotation {
        id,
        kind: AnnotationKind::Weld {
            points_mm: points_mm.to_vec(),
            symbol: record.symbol,
            side: record.side,
            size: number(record.size_mm),
            length: number(record.length_mm),
            all_around: record.all_around,
            field: record.field,
            tail,
        },
    }
}
/// Weld-plan annotations for one drawing view: a weld symbol whose arrow
/// points at each weld's joint projected into the view, tailed with the
/// weld mark and process, and a sequence table at `table_mm`. They are page
/// content placed from the current schedule; they do not follow later
/// geometry edits until the plan is placed again.
pub fn weld_plan_annotations(
    records: &[WeldRecord],
    view: &DrawingView,
    table_mm: [f64; 2],
) -> Vec<Annotation> {
    let mut out: Vec<Annotation> = records
        .iter()
        .map(|r| {
            let p = view.paper_point(view_coordinates(view, r.position));
            weld_annotation(
                r,
                EntityId::new(),
                [p, [p[0] + 8., p[1] - 8.]],
                r.mark.clone(),
            )
        })
        .collect();
    let rows = records
        .iter()
        .enumerate()
        .map(|(index, r)| {
            vec![
                (index + 1).to_string(),
                r.mark.clone(),
                r.kind.label().into(),
                format!("{} / {}", r.member_names[0], r.member_names[1]),
                symbol_label(r.symbol).into(),
                number(r.size_mm),
                r.process.clone(),
                join_notes(&r.notes, &r.step_note, "; "),
            ]
        })
        .collect();
    out.push(Annotation {
        id: EntityId::new(),
        kind: AnnotationKind::Table {
            position_mm: table_mm,
            title: "Weld sequence".into(),
            columns: [
                "Step", "Weld", "Joint", "Members", "Symbol", "Size", "Process", "Notes",
            ]
            .map(String::from)
            .to_vec(),
            rows,
            widths_mm: vec![10., 12., 14., 44., 22., 10., 18., 40.],
            row_height_mm: 6.,
            schedule: None,
        },
    });
    out
}
