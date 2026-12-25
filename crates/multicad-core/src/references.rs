//! Persistent source intent is separate from evaluation-local topology indices.
//! Resolution uses provenance and explicit boundary intent, never nearest-face
//! guessing. Missing or ambiguous results remain inspectable and repairable.
use crate::{
    commands::{Actor, CommandError, ErrorCode, Prepared, Request, Session},
    document::{Document, EntityData, EntityId, Link, Mutation},
};
use multicad_precision::PortableMath as _;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};
mod analytic;
mod dependency;
pub use analytic::AnalyticGeometry;
pub use dependency::dependency_hash;
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TopologyKind {
    Face,
    Edge,
    Vertex,
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Origin {
    pub source: EntityId,
    pub role: String,
}
impl Origin {
    fn validate(&self) -> Result<(), String> {
        if self.source.is_nil() || self.role.trim().is_empty() || self.role.len() > 256 {
            Err("Invalid geometry provenance".into())
        } else {
            Ok(())
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attachment {
    pub anchor: Origin,
    pub offset_mm: [f64; 3],
    pub angle_rad: f64,
    /// Orient the anchor frame so its normal leaves the face's actual
    /// material side before the offset and angle apply. Absent in files
    /// written before CAD-382, which keep the semantic source frame as is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outward: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeometryIntent {
    pub id: EntityId,
    pub kind: TopologyKind,
    pub origins: BTreeSet<Origin>,
    /// Explicit repair can distinguish fragments by their adjacent provenance.
    pub boundary: Option<BTreeSet<Origin>>,
    pub attachment: Option<Attachment>,
}
/// Maximum source aliases in one topology or intent set.
pub const MAX_GEOMETRY_ORIGINS: usize = 1024;

fn origins_valid(origins: &BTreeSet<Origin>) -> Result<(), String> {
    if origins.len() > MAX_GEOMETRY_ORIGINS {
        return Err("Geometry provenance budget exceeded".into());
    }
    for origin in origins {
        origin.validate()?;
    }
    Ok(())
}
impl GeometryIntent {
    pub fn validate(&self) -> Result<(), String> {
        if self.id.is_nil() || self.origins.is_empty() {
            return Err("Geometry reference needs an identity and source provenance".into());
        }
        origins_valid(&self.origins)?;
        if let Some(boundary) = &self.boundary {
            origins_valid(boundary)?;
        }
        if let Some(attachment) = &self.attachment
            && (self.kind != TopologyKind::Face
                || !self.origins.contains(&attachment.anchor)
                || attachment
                    .offset_mm
                    .iter()
                    .any(|v| !v.is_finite() || v.abs() > 1e9)
                || !attachment.angle_rad.is_finite()
                || attachment.angle_rad.abs() > 1e6)
        {
            return Err("Invalid planar attachment intent".into());
        }
        Ok(())
    }
    /// Capture the selected element. A fragment discriminator is included only
    /// when its source provenance alone names multiple current elements.
    pub fn capture(snapshot: &TopologySnapshot, key: TopologyKey) -> Result<Self, String> {
        snapshot.validate()?;
        let candidate = snapshot
            .elements
            .iter()
            .find(|e| e.key == key)
            .ok_or("Selected topology is missing")?;
        if candidate.origins.is_empty() {
            return Err("Selected topology has no stable source provenance".into());
        }
        let mut intent = Self {
            id: EntityId::new(),
            kind: key.kind,
            origins: candidate.origins.clone(),
            boundary: None,
            attachment: None,
        };
        if matching(&intent, snapshot).len() != 1 {
            intent.boundary = Some(candidate.boundary.clone());
        }
        if matching(&intent, snapshot).len() != 1 {
            return Err("Selected fragment cannot be named uniquely from its provenance".into());
        }
        intent.validate()?;
        Ok(intent)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReferenceFrame {
    pub origin_mm: [f64; 3],
    pub u: [f64; 3],
    pub v: [f64; 3],
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}
impl ReferenceFrame {
    pub fn normal(self) -> [f64; 3] {
        [
            self.u[1] * self.v[2] - self.u[2] * self.v[1],
            self.u[2] * self.v[0] - self.u[0] * self.v[2],
            self.u[0] * self.v[1] - self.u[1] * self.v[0],
        ]
    }
    pub fn validate(self) -> Result<(), String> {
        if self
            .origin_mm
            .iter()
            .chain(&self.u)
            .chain(&self.v)
            .any(|v| !v.is_finite())
            || self.origin_mm.iter().any(|v| v.abs() > 1e9)
            || (dot(self.u, self.u) - 1.).abs() > 1e-9
            || (dot(self.v, self.v) - 1.).abs() > 1e-9
            || dot(self.u, self.v).abs() > 1e-9
        {
            Err("Invalid reference frame".into())
        } else {
            Ok(())
        }
    }
    /// The same frame seen from the other side: the normal reverses, `u`
    /// and the origin stay.
    fn reversed(self) -> Self {
        Self {
            v: self.v.map(|v| -v),
            ..self
        }
    }
    fn attached(self, attachment: &Attachment) -> Self {
        let n = self.normal();
        let origin_mm = std::array::from_fn(|i| {
            self.origin_mm[i]
                + self.u[i] * attachment.offset_mm[0]
                + self.v[i] * attachment.offset_mm[1]
                + n[i] * attachment.offset_mm[2]
        });
        let (s, c) = attachment.angle_rad.portable_sin_cos();
        Self {
            origin_mm,
            u: std::array::from_fn(|i| self.u[i] * c + self.v[i] * s),
            v: std::array::from_fn(|i| self.v[i] * c - self.u[i] * s),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TopologyKey {
    pub kind: TopologyKind,
    pub ordinal: u32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnchoredFrame {
    pub origin: Origin,
    pub frame: ReferenceFrame,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TopologyElement {
    pub key: TopologyKey,
    pub origins: BTreeSet<Origin>,
    pub boundary: BTreeSet<Origin>,
    /// Semantic source frames, not arbitrary current surface UV origins.
    pub frames: Vec<AnchoredFrame>,
    /// Current B-rep geometry, never sampled display edges or authored intent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<AnalyticGeometry>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TopologySnapshot {
    pub owner: EntityId,
    pub revision: u64,
    pub elements: TopologyElements,
}
/// The element list of a [`TopologySnapshot`]. Clones share one immutable
/// list; the first mutation of a shared list copies it (copy on write), so
/// every owner observes exactly the values it would hold with its own copy.
/// Re-stamping or re-owning a snapshot therefore no longer copies elements.
/// Serialized exactly like a plain list.
#[derive(Clone, Default)]
pub struct TopologyElements(Arc<ElementList>);

/// Repeated instances keep the exact world geometry computed by the kernel.
/// Their unchanged ancestry and boundary sets stay on the definition until
/// a caller actually needs to enumerate the placed elements.
#[derive(Default)]
struct ElementList {
    elements: OnceLock<Vec<TopologyElement>>,
    placement: Option<PlacedElements>,
}
struct PlacedElements {
    definition: TopologyElements,
    geometry: Vec<Option<AnalyticGeometry>>,
    frames: Vec<ReferenceFrame>,
}
impl ElementList {
    fn values(&self) -> &Vec<TopologyElement> {
        self.elements.get_or_init(|| {
            let Some(placed) = &self.placement else {
                return Vec::new();
            };
            let mut elements = placed.definition.to_vec();
            for (element, geometry) in elements.iter_mut().zip(&placed.geometry) {
                element.geometry = *geometry;
            }
            for (frame, world) in elements
                .iter_mut()
                .flat_map(|e| &mut e.frames)
                .zip(&placed.frames)
            {
                frame.frame = *world;
            }
            elements
        })
    }
}
impl Clone for ElementList {
    fn clone(&self) -> Self {
        Self {
            elements: OnceLock::from(self.values().clone()),
            placement: None,
        }
    }
}
impl TopologyElements {
    /// Share only identical topology. Preserve the actual transformed analytic
    /// descriptors and frames verbatim, including kernel rounding.
    pub fn share_provenance(&mut self, definition: &Self) {
        if self.len() != definition.len()
            || self.is_empty()
            || self.iter().zip(definition).any(|(a, b)| {
                a.key != b.key
                    || a.origins != b.origins
                    || a.boundary != b.boundary
                    || !a
                        .frames
                        .iter()
                        .map(|f| &f.origin)
                        .eq(b.frames.iter().map(|f| &f.origin))
            })
        {
            return;
        }
        let placement = PlacedElements {
            definition: definition.clone(),
            geometry: self.iter().map(|e| e.geometry).collect(),
            frames: self
                .iter()
                .flat_map(|e| e.frames.iter().map(|f| f.frame))
                .collect(),
        };
        self.0 = Arc::new(ElementList {
            elements: OnceLock::new(),
            placement: Some(placement),
        });
    }
    /// Estimate the additional resident topology of a placement, excluding
    /// immutable provenance already charged to its definition. Accounting
    /// must not force a lazy element list to materialize.
    pub fn estimated_storage_bytes(&self) -> usize {
        let compact = self.0.placement.as_ref().map_or(0, |placed| {
            std::mem::size_of_val(placed.geometry.as_slice())
                + std::mem::size_of_val(placed.frames.as_slice())
        });
        let expanded = self
            .0
            .elements
            .get()
            .map_or(0, |list| list.len().saturating_mul(1280));
        compact.saturating_add(expanded)
    }
    /// Count without allocating element lists for inactive components.
    pub fn len(&self) -> usize {
        self.0
            .placement
            .as_ref()
            .map_or_else(|| self.0.values().len(), |p| p.geometry.len())
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// The owned list, copied only when it is still shared.
    pub fn into_vec(self) -> Vec<TopologyElement> {
        self.0.values();
        Arc::unwrap_or_clone(self.0)
            .elements
            .into_inner()
            .expect("materialized elements")
    }
}
impl PartialEq for TopologyElements {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}
impl std::fmt::Debug for TopologyElements {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.as_slice().fmt(f)
    }
}
impl std::ops::Deref for TopologyElements {
    type Target = Vec<TopologyElement>;
    fn deref(&self) -> &Self::Target {
        self.0.values()
    }
}
impl std::ops::DerefMut for TopologyElements {
    fn deref_mut(&mut self) -> &mut Self::Target {
        let list = Arc::make_mut(&mut self.0);
        list.values();
        list.placement = None;
        list.elements.get_mut().expect("materialized elements")
    }
}
impl From<Vec<TopologyElement>> for TopologyElements {
    fn from(elements: Vec<TopologyElement>) -> Self {
        Self(Arc::new(ElementList {
            elements: OnceLock::from(elements),
            placement: None,
        }))
    }
}
impl From<TopologyElements> for Vec<TopologyElement> {
    fn from(elements: TopologyElements) -> Self {
        elements.into_vec()
    }
}
impl FromIterator<TopologyElement> for TopologyElements {
    fn from_iter<I: IntoIterator<Item = TopologyElement>>(iter: I) -> Self {
        Vec::from_iter(iter).into()
    }
}
impl Extend<TopologyElement> for TopologyElements {
    fn extend<I: IntoIterator<Item = TopologyElement>>(&mut self, iter: I) {
        std::ops::DerefMut::deref_mut(self).extend(iter)
    }
}
impl IntoIterator for TopologyElements {
    type Item = TopologyElement;
    type IntoIter = std::vec::IntoIter<TopologyElement>;
    fn into_iter(self) -> Self::IntoIter {
        self.into_vec().into_iter()
    }
}
impl<'a> IntoIterator for &'a TopologyElements {
    type Item = &'a TopologyElement;
    type IntoIter = std::slice::Iter<'a, TopologyElement>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl<'a> IntoIterator for &'a mut TopologyElements {
    type Item = &'a mut TopologyElement;
    type IntoIter = std::slice::IterMut<'a, TopologyElement>;
    fn into_iter(self) -> Self::IntoIter {
        std::ops::DerefMut::deref_mut(self).iter_mut()
    }
}
impl Serialize for TopologyElements {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.as_slice().serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for TopologyElements {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Vec::deserialize(deserializer).map(Self::from)
    }
}
impl TopologySnapshot {
    pub fn validate(&self) -> Result<(), String> {
        if self.owner.is_nil() || self.elements.len() > 100_000 {
            return Err("Invalid topology snapshot identity/budget".into());
        }
        let mut keys = BTreeSet::new();
        for element in &self.elements {
            if !keys.insert(element.key) {
                return Err("Duplicate evaluation-local topology key".into());
            }
            origins_valid(&element.origins)?;
            origins_valid(&element.boundary)?;
            if let Some(geometry) = element.geometry {
                geometry.validate()?;
                if geometry.topology_kind() != element.key.kind {
                    return Err("Analytic geometry kind differs from its topology element".into());
                }
            }
            if element.frames.len() > element.origins.len() {
                return Err("Frame provenance budget exceeded".into());
            }
            let mut frame_origins = BTreeSet::new();
            for anchored in &element.frames {
                let origin = &anchored.origin;
                let frame = &anchored.frame;
                if !frame_origins.insert(origin) {
                    return Err("Duplicate planar source frame".into());
                }
                if element.key.kind != TopologyKind::Face || !element.origins.contains(origin) {
                    return Err("Frame is not attached to a face source".into());
                }
                frame.validate()?;
            }
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Resolution {
    Resolved {
        key: TopologyKey,
        frame: Option<ReferenceFrame>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        geometry: Option<AnalyticGeometry>,
    },
    Missing,
    MissingSource,
    Ambiguous {
        candidates: Vec<TopologyKey>,
    },
    Stale {
        snapshot_revision: u64,
    },
    UnavailableFrame,
    Invalid {
        message: String,
    },
}
fn matching<'a>(
    intent: &GeometryIntent,
    snapshot: &'a TopologySnapshot,
) -> Vec<&'a TopologyElement> {
    snapshot
        .elements
        .iter()
        .filter(|e| {
            e.key.kind == intent.kind
                && intent.origins.is_subset(&e.origins)
                && intent.boundary.as_ref().is_none_or(|b| *b == e.boundary)
        })
        .collect()
}
/// A face's semantic source frame seen from outside the material: when its
/// normal opposes the face's current B-rep plane normal, the normal reverses
/// (`u` and the origin stay). Without planar B-rep geometry nothing is guessed.
pub fn outward_frame(element: &TopologyElement, frame: ReferenceFrame) -> ReferenceFrame {
    match element.geometry {
        Some(AnalyticGeometry::Plane { frame: face })
            if dot(frame.normal(), face.normal()) < 0. =>
        {
            frame.reversed()
        }
        _ => frame,
    }
}
pub fn resolve(intent: &GeometryIntent, snapshot: &TopologySnapshot, revision: u64) -> Resolution {
    resolve_with_validation(intent, snapshot, revision, || snapshot.validate())
}

fn resolve_with_validation(
    intent: &GeometryIntent,
    snapshot: &TopologySnapshot,
    revision: u64,
    validate_snapshot: impl FnOnce() -> Result<(), String>,
) -> Resolution {
    if let Err(message) = intent.validate().and_then(|()| validate_snapshot()) {
        return Resolution::Invalid { message };
    }
    if snapshot.revision != revision {
        return Resolution::Stale {
            snapshot_revision: snapshot.revision,
        };
    }
    let matches = matching(intent, snapshot);
    if matches.is_empty() {
        return Resolution::Missing;
    }
    if matches.len() > 1 {
        return Resolution::Ambiguous {
            candidates: matches.iter().map(|e| e.key).collect(),
        };
    }
    let element = matches[0];
    let frame = if let Some(attachment) = &intent.attachment {
        let Some(frame) = element
            .frames
            .iter()
            .find(|f| f.origin == attachment.anchor)
            .map(|f| &f.frame)
        else {
            return Resolution::UnavailableFrame;
        };
        let frame = if attachment.outward {
            outward_frame(element, *frame)
        } else {
            *frame
        };
        let frame = frame.attached(attachment);
        if let Err(message) = frame.validate() {
            return Resolution::Invalid { message };
        }
        Some(frame)
    } else {
        None
    };
    Resolution::Resolved {
        key: element.key,
        frame,
        geometry: element.geometry,
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ReferenceAddress {
    pub owner: EntityId,
    pub reference: EntityId,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub address: ReferenceAddress,
    pub source: EntityId,
    pub role: String,
    pub intent: GeometryIntent,
    pub resolution: Resolution,
    pub affected: Vec<EntityId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dependency_hash: Option<crate::project_file::ContentHash>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReferenceReport {
    pub revision: u64,
    pub entries: Vec<Diagnostic>,
    #[serde(default)]
    pub external_results: BTreeMap<EntityId, crate::sketch_external::ExternalResultReceipt>,
    #[serde(default)]
    pub external_errors: BTreeMap<EntityId, String>,
    /// Exact native supporting-face wires for derived sketch region formation.
    /// These are evaluated receipts, never authored/projected sketch curves.
    #[serde(default)]
    pub sketch_supports: BTreeMap<EntityId, Result<crate::sketch_regions::SketchSupport, String>>,
}
impl ReferenceReport {
    /// Geometry publication omits validated non-driving measurements and export
    /// face bindings. The complete report remains available for inspection/repair.
    pub fn for_model(&self, document: &Document) -> Result<Self, String> {
        let mut entries = Vec::with_capacity(self.entries.len());
        let mut pins = BTreeMap::new();
        for diagnostic in &self.entries {
            if crate::exchange::is_non_driving_planar_reference(document, diagnostic) {
                continue;
            }
            let measurement = matches!(document.get(diagnostic.address.owner).map(|e|&e.data),Some(EntityData::Extension{definition,..})if definition.type_id==crate::inspection::TYPE_ID);
            if !measurement {
                entries.push(diagnostic.clone());
                continue;
            }
            if let std::collections::btree_map::Entry::Vacant(entry) =
                pins.entry(diagnostic.address.owner)
            {
                let pin = crate::inspection::read(document, diagnostic.address.owner)
                    .map_err(|e| e.to_string())?;
                entry.insert(pin);
            }
            let pin = &pins[&diagnostic.address.owner];
            let reference = match diagnostic.role.as_str() {
                "measurement.a" => &pin.query.a,
                "measurement.b" => &pin.query.b,
                _ => {
                    return Err(
                        "Non-driving measurement diagnostic has an unknown canonical role".into(),
                    );
                }
            };
            if diagnostic.address.reference != reference.intent.id
                || diagnostic.intent != reference.intent
                || diagnostic.source != reference.source
            {
                return Err(
                    "Non-driving measurement diagnostic differs from its canonical owner".into(),
                );
            }
        }
        Ok(Self {
            revision: self.revision,
            entries,
            external_results: self.external_results.clone(),
            external_errors: self.external_errors.clone(),
            sketch_supports: self.sketch_supports.clone(),
        })
    }
    pub fn all_resolved(&self) -> bool {
        self.external_errors.is_empty()
            && self
                .entries
                .iter()
                .all(|e| matches!(e.resolution, Resolution::Resolved { .. }))
    }
    pub fn get(&self, address: ReferenceAddress) -> Option<&Diagnostic> {
        self.entries.iter().find(|e| e.address == address)
    }
}
pub fn inspect(
    document: &Document,
    revision: u64,
    snapshots: &BTreeMap<EntityId, TopologySnapshot>,
) -> ReferenceReport {
    ReferenceInspector::new(document, revision).inspect(snapshots)
}

/// Reuse the source-only part of reference inspection while exact topology
/// arrives incrementally. Each call resolves every intent against the supplied
/// current topology; no resolved face or edge result is carried between calls.
pub struct ReferenceInspector {
    report: ReferenceReport,
    missing_sources: BTreeSet<EntityId>,
}

impl ReferenceInspector {
    pub fn new(document: &Document, revision: u64) -> Self {
        let mut entries = vec![];
        let mut missing_sources = BTreeSet::new();
        let mut hashes = BTreeMap::new();
        let mut affected_by_owner = BTreeMap::new();
        let graph = std::sync::OnceLock::new();
        for entity in document.entities() {
            for link in entity.references() {
                let Some(intent) = link.geometry else {
                    continue;
                };
                if document.get(link.target).is_none() {
                    missing_sources.insert(link.target);
                }
                let affected = affected_by_owner.entry(entity.id).or_insert_with(|| {
                    graph
                        .get_or_init(|| crate::document::AffectedIndex::new(document).ok())
                        .as_ref()
                        .map_or_else(Vec::new, |graph| graph.affected(entity.id))
                });
                entries.push(Diagnostic {
                    address: ReferenceAddress {
                        owner: entity.id,
                        reference: intent.id,
                    },
                    source: link.target,
                    role: link.role,
                    intent,
                    resolution: Resolution::MissingSource,
                    affected: affected.clone(),
                    dependency_hash: *hashes
                        .entry(link.target)
                        .or_insert_with(|| dependency_hash(document, link.target).ok()),
                });
            }
        }
        let report = ReferenceReport {
            revision,
            entries,
            external_results: BTreeMap::new(),
            sketch_supports: BTreeMap::new(),
            external_errors: document
                .entities()
                .filter(|e| crate::sketch_external::is_occurrence_reference(document, e.id))
                .map(|e| (
                    e.id,
                    "Occurrence sketch reference requires a current exact native result receipt".into(),
                ))
                .collect(),
        };
        Self {
            report,
            missing_sources,
        }
    }

    pub fn inspect(&self, snapshots: &BTreeMap<EntityId, TopologySnapshot>) -> ReferenceReport {
        let mut report = self.report.clone();
        // The snapshots are immutable for this inspection. Several intents can
        // share a source, including intents used by different features.
        let mut validation = BTreeMap::new();
        for entry in &mut report.entries {
            if self.missing_sources.contains(&entry.source) {
                continue;
            }
            entry.resolution = match snapshots.get(&entry.source) {
                None => Resolution::MissingSource,
                Some(snapshot) if snapshot.owner != entry.source => Resolution::Invalid {
                    message: "Topology snapshot belongs to another source".into(),
                },
                Some(snapshot) => {
                    resolve_with_validation(&entry.intent, snapshot, report.revision, || {
                        validation
                            .entry(entry.source)
                            .or_insert_with(|| snapshot.validate())
                            .clone()
                    })
                }
            };
        }
        report
    }
}
/// Authored datum coordinates are never a fallback for unresolved attachments.
pub(crate) fn plane_frame(
    document: &Document,
    plane: EntityId,
    u: [f64; 3],
    evaluated: Option<(u64, &ReferenceReport)>,
) -> Result<crate::sketch::Frame, crate::document::DocumentError> {
    use crate::document::DocumentError;
    let invalid = |message: &str| DocumentError::Invalid(message.into());
    let Some(EntityData::Plane {
        origin_mm,
        normal,
        anchor,
    }) = document.get(plane).map(|e| &e.data)
    else {
        return Err(invalid("Sketch plane is missing"));
    };
    if anchor
        .as_ref()
        .is_some_and(|link| link.role == crate::sketch::OFFSET_PLANE_ROLE)
    {
        return crate::sketch::offset_plane_frame(document, plane, u, evaluated);
    }
    if let Some(link) = anchor
        && let Some(intent) = &link.geometry
    {
        let Some((revision, report)) = evaluated else {
            return Err(invalid(
                "Attached sketch requires current reference evaluation",
            ));
        };
        let diagnostic = report
            .get(ReferenceAddress {
                owner: plane,
                reference: intent.id,
            })
            .ok_or_else(|| invalid("Sketch attachment has no reference diagnostic"))?;
        if report.revision != revision
            || diagnostic.intent != *intent
            || diagnostic.source != link.target
        {
            return Err(invalid(
                "Sketch attachment evaluation is stale or belongs to another source",
            ));
        }
        let Resolution::Resolved {
            frame: Some(frame), ..
        } = diagnostic.resolution
        else {
            return Err(invalid(
                "Sketch attachment is unresolved or has no planar frame",
            ));
        };
        frame.validate().map_err(DocumentError::Invalid)?;
        return Ok(crate::sketch::Frame {
            origin: frame.origin_mm,
            u: frame.u,
            v: frame.v,
            n: frame.normal(),
        });
    }
    let n = *normal;
    Ok(crate::sketch::Frame {
        origin: *origin_mm,
        u,
        n,
        v: [
            n[1] * u[2] - n[2] * u[1],
            n[2] * u[0] - n[0] * u[2],
            n[0] * u[1] - n[1] * u[0],
        ],
    })
}
/// A failed reference attempt retains the last valid presentation. The host
/// supplies its actual document revision; stale reports cannot publish a result.
pub struct ReferenceGate<T> {
    visible: Option<T>,
    attempt: Option<ReferenceReport>,
}
impl<T> Default for ReferenceGate<T> {
    fn default() -> Self {
        Self {
            visible: None,
            attempt: None,
        }
    }
}
impl<T> ReferenceGate<T> {
    pub fn visible(&self) -> Option<&T> {
        self.visible.as_ref()
    }
    pub fn report(&self) -> Option<&ReferenceReport> {
        self.attempt.as_ref()
    }
    pub fn consider(
        &mut self,
        revision: u64,
        candidate: T,
        report: ReferenceReport,
    ) -> Result<bool, String> {
        if report.revision != revision
            || self.attempt.as_ref().is_some_and(|r| r.revision > revision)
        {
            return Err("Stale reference report cannot publish".into());
        }
        let valid = report.all_resolved();
        self.attempt = Some(report);
        if valid {
            self.visible = Some(candidate);
        }
        Ok(valid)
    }
}
fn command_error(code: ErrorCode, message: impl Into<String>) -> CommandError {
    CommandError {
        code,
        message: message.into(),
        involved: vec![],
        parameter: None,
    }
}
fn links_mut(data: &mut EntityData) -> Vec<&mut Link> {
    match data {
        EntityData::Plane { anchor, .. } => anchor.iter_mut().collect(),
        EntityData::Parameter { inputs, .. }
        | EntityData::Sketch { inputs, .. }
        | EntityData::Feature { inputs, .. }
        | EntityData::Drawing { inputs, .. }
        | EntityData::ExportSet { inputs, .. }
        | EntityData::Extension { inputs, .. } => inputs.iter_mut().collect(),
        _ => vec![],
    }
}
pub struct RepairPreview {
    pub prepared: Prepared,
    pub affected: Vec<EntityId>,
    pub selected: TopologyKey,
}
/// Repair binds an explicitly chosen current candidate. No evaluation-local
/// ordinal is stored; provenance and a boundary discriminator replace intent.
pub fn prepare_repair(
    session: &Session,
    revision: u64,
    actor: Actor,
    address: ReferenceAddress,
    snapshot: &TopologySnapshot,
    selected: TopologyKey,
    anchor: Option<Origin>,
) -> Result<RepairPreview, CommandError> {
    if session.revision() != revision {
        return Err(command_error(
            ErrorCode::StaleRevision,
            "Reference repair requires the current source revision",
        ));
    }
    let edit = repair_edit(
        session.document(),
        revision,
        address,
        snapshot,
        selected,
        anchor,
    )?;
    let affected = session.document().affected([address.owner])?;
    let prepared = session.prepare(Request {
        expected_revision: revision,
        actor,
        label: "Repair geometry reference".into(),
        edits: vec![edit],
    })?;
    Ok(RepairPreview {
        prepared,
        affected,
        selected,
    })
}
/// The replacement of one reference owner that binds `selected`. `document`
/// may be an uncommitted candidate at `revision`, such as a staged repair set.
pub fn repair_edit(
    document: &Document,
    revision: u64,
    address: ReferenceAddress,
    snapshot: &TopologySnapshot,
    selected: TopologyKey,
    anchor: Option<Origin>,
) -> Result<Mutation, CommandError> {
    if snapshot.revision != revision {
        return Err(command_error(
            ErrorCode::StaleRevision,
            "Reference repair requires the current source revision",
        ));
    }
    if document.get(snapshot.owner).is_none() {
        return Err(command_error(
            ErrorCode::InvalidRequest,
            "Replacement source is missing",
        ));
    }
    snapshot
        .validate()
        .map_err(|e| command_error(ErrorCode::InvalidRequest, e))?;
    let candidate = snapshot
        .elements
        .iter()
        .find(|e| e.key == selected)
        .ok_or_else(|| {
            command_error(ErrorCode::InvalidRequest, "Replacement topology is missing")
        })?;
    let mut entity = document
        .get(address.owner)
        .ok_or_else(|| command_error(ErrorCode::InvalidRequest, "Reference owner is missing"))?
        .clone();
    let old = links_mut(&mut entity.data)
        .into_iter()
        .find(|l| {
            l.geometry
                .as_ref()
                .is_some_and(|i| i.id == address.reference)
        })
        .ok_or_else(|| command_error(ErrorCode::InvalidRequest, "Geometry reference is missing"))?;
    let intent = old.geometry.as_ref().expect("geometry intent");
    if intent.kind != selected.kind {
        return Err(command_error(
            ErrorCode::InvalidRequest,
            "Replacement topology has the wrong kind",
        ));
    }
    let mut replacement = GeometryIntent::capture(snapshot, selected)
        .map_err(|e| command_error(ErrorCode::InvalidRequest, e))?;
    replacement.id = intent.id;
    if let Some(attachment) = &intent.attachment {
        let origin = anchor
            .or_else(|| {
                candidate
                    .frames
                    .iter()
                    .any(|f| f.origin == attachment.anchor)
                    .then(|| attachment.anchor.clone())
            })
            .or_else(|| (candidate.frames.len() == 1).then(|| candidate.frames[0].origin.clone()))
            .ok_or_else(|| {
                command_error(
                    ErrorCode::InvalidRequest,
                    "Choose the replacement planar source frame",
                )
            })?;
        if !candidate.frames.iter().any(|f| f.origin == origin) {
            return Err(command_error(
                ErrorCode::InvalidRequest,
                "Replacement has no requested planar source frame",
            ));
        }
        replacement.attachment = Some(Attachment {
            anchor: origin,
            ..attachment.clone()
        });
    }
    if !matches!(resolve(&replacement,snapshot,revision),Resolution::Resolved{key,..} if key==selected)
    {
        return Err(command_error(
            ErrorCode::InvalidRequest,
            "Replacement reference remains ambiguous or has no frame",
        ));
    }
    old.target = snapshot.owner;
    old.geometry = Some(replacement);
    Ok(Mutation::Replace(entity))
}
