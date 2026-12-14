//! Surface bodies: open sheets kept beside solids.
//!
//! A [`Surface`] is its own type, not a [`Solid`]: it has area, bounds,
//! faces, a display mesh, topology, placement and STEP, and deliberately no
//! volume, mass, Boolean, section hatch or manufacturing mesh. Code that
//! needs an inside cannot be handed a surface.
//!
//! The same calls compile for a solid:
//! ```no_run
//! use multicad_kernel::{BooleanOperation, GeometryPolicy, MeshOptions, Solid};
//! fn uses(solid: &Solid, other: &Solid) {
//!     let _ = solid.volume_mm3();
//!     let _ = solid.manufacturing_mesh(MeshOptions::default());
//!     let _ = solid.boolean(other, BooleanOperation::Subtract, GeometryPolicy::default());
//! }
//! ```
//! and not for a surface:
//! ```compile_fail
//! fn volume(surface: &multicad_kernel::Surface) {
//!     let _ = surface.volume_mm3();
//! }
//! ```
//! ```compile_fail
//! fn print(surface: &multicad_kernel::Surface) {
//!     let _ = surface.manufacturing_mesh(multicad_kernel::MeshOptions::default());
//! }
//! ```
//! ```compile_fail
//! use multicad_kernel::{BooleanOperation, GeometryPolicy, Solid, Surface};
//! fn cut(solid: &Solid, surface: &Surface) {
//!     let _ = solid.boolean(surface, BooleanOperation::Subtract, GeometryPolicy::default());
//! }
//! ```
//! ```compile_fail
//! fn requires_send<T: Send>() {}
//! requires_send::<multicad_kernel::Surface>();
//! ```
use super::*;
use multicad_core::references::{
    AnalyticGeometry, ReferenceFrame, TopologyElement, TopologyKey, TopologyKind, TopologySnapshot,
};
use multicad_rust_kernel::brep::{self, Curve};
use multicad_rust_kernel::step_read::sheets;
use std::collections::{BTreeMap, BTreeSet};

const OPERATION: &str = "surface body";

fn failure(cause: brep::Error) -> GeometryError {
    let (kind, message) = match cause {
        brep::Error::Invalid => (
            GeometryErrorKind::InvalidResult,
            "A surface model piece is not a valid open shell: an edge is used twice in one direction, a trim loop is broken or a vertex lies off its edges or faces",
        ),
        brep::Error::Unsupported => (
            GeometryErrorKind::Unsupported,
            "Surface model is outside the retained Rust families",
        ),
        brep::Error::Limit => (
            GeometryErrorKind::Limit,
            "Surface model exceeds the Rust budget",
        ),
        brep::Error::Cancelled => (GeometryErrorKind::Cancelled, "Surface import superseded"),
    };
    error(OPERATION, kind, message)
}

/// One open sheet with the identity of the import that produced it.
#[derive(Clone)]
pub struct Surface {
    sheet: Rc<brep::Sheet>,
    feature: EntityId,
    /// Face, edge and vertex roles taken from the sheet's own geometry.
    roles: Rc<[Vec<String>; 3]>,
    policy: GeometryPolicy,
}

impl std::fmt::Debug for Surface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Surface")
            .field("feature", &self.feature)
            .field("faces", &self.sheet.faces().len())
            .field("area_mm2", &self.sheet.area_mm2())
            .finish()
    }
}

/// The solids and surfaces of one STEP file: every solid of the file in
/// one solid (or none), and every sheet as its own surface.
pub struct StepModel {
    pub solid: Option<Solid>,
    pub surfaces: Vec<Surface>,
}

/// Roles from geometry alone, as for imported solids; equal geometry is
/// told apart by occurrence. They depend on neither file order nor record
/// numbers, so a rewritten or reordered file keeps every reference.
fn roles(sheet: &brep::Sheet) -> [Vec<String>; 3] {
    let boundary = sheet.boundary();
    let mut seen = BTreeMap::<String, u32>::new();
    let mut role = |kind: &str, values: Vec<f64>| {
        let base = step_import::feature_origin(EntityId::new(), kind, values).role;
        let count = seen.entry(base.clone()).or_default();
        *count += 1;
        if *count == 1 {
            base
        } else {
            format!("{base}#{count}")
        }
    };
    let flat = |points: &[[f64; 3]]| points.iter().flatten().copied().collect::<Vec<_>>();
    let faces = sheet
        .faces()
        .iter()
        .map(|face| {
            role(
                "surface-face",
                flat(&[face.centroid_mm, [face.area_mm2, 0., 0.]]),
            )
        })
        .collect();
    let edges = boundary
        .edges
        .iter()
        .map(|edge| {
            let middle = edge.curve.evaluate(0.5 * (edge.range[0] + edge.range[1])).0;
            let ends = edge.vertices.map(|vertex| boundary.vertices[vertex]);
            role("surface-edge", flat(&[ends[0], middle, ends[1]]))
        })
        .collect();
    let vertices = boundary
        .vertices
        .iter()
        .map(|&point| role("surface-vertex", flat(&[point])))
        .collect();
    [faces, edges, vertices]
}

impl Surface {
    pub(super) fn from_sheet(
        sheet: brep::Sheet,
        feature: EntityId,
        policy: GeometryPolicy,
    ) -> Self {
        let roles = Rc::new(roles(&sheet));
        Self {
            sheet: Rc::new(sheet),
            feature,
            roles,
            policy,
        }
    }

    /// Every sheet of a STEP file's surface models, in file order. A file
    /// without surface models has none; product structure is refused.
    pub fn import_rust_step_surfaces(
        input: &str,
        feature: EntityId,
        policy: GeometryPolicy,
    ) -> Result<Vec<Self>, GeometryError> {
        policy.validate()?;
        if feature.is_nil() {
            return Err(error(
                OPERATION,
                GeometryErrorKind::Input,
                "STEP import needs a source identity",
            ));
        }
        if !sheets::has_surface_models(input) {
            return Ok(vec![]);
        }
        let sheets =
            sheets::read_sheets(input, policy.linear_tolerance_mm, None).map_err(failure)?;
        Ok(sheets
            .into_iter()
            .map(|sheet| Self::from_sheet(sheet, feature, policy))
            .collect())
    }

    /// The exact sheet this surface keeps.
    pub fn sheet(&self) -> &brep::Sheet {
        &self.sheet
    }

    pub fn feature(&self) -> EntityId {
        self.feature
    }

    pub fn policy(&self) -> GeometryPolicy {
        self.policy
    }

    /// Area of the trimmed faces.
    pub fn area_mm2(&self) -> f64 {
        self.sheet.area_mm2()
    }

    /// Measured quadrature convergence of [`Self::area_mm2`].
    pub fn area_error_mm2(&self) -> f64 {
        self.sheet.area_error_mm2()
    }

    pub fn bounds(&self) -> Bounds {
        let [min, max] = self.sheet.bounds_mm();
        Bounds { min, max }
    }

    pub fn faces(&self) -> Vec<Face> {
        self.sheet
            .faces()
            .iter()
            .zip(&self.sheet.boundary().faces)
            .enumerate()
            .map(|(index, (properties, face))| Face {
                index: index as u32,
                plane: match &face.surface {
                    brep::Surface::Plane(frame) => Some((
                        frame.origin,
                        frame.z.map(|x| if face.same_sense { x } else { -x }),
                    )),
                    _ => None,
                },
                center_mm: properties.centroid_mm,
                area_mm2: properties.area_mm2,
            })
            .collect()
    }

    /// Display triangles turned about each face's stated normal. A sheet
    /// has two sides and no outside: viewers draw both.
    pub fn display_mesh(&self, options: MeshOptions) -> Result<Mesh, GeometryError> {
        if !(self.policy.linear_tolerance_mm.max(0.001)..=self.policy.maximum_coordinate_mm)
            .contains(&options.linear_deflection_mm)
            || !(0.01..=1.).contains(&options.angular_deflection_rad)
            || !(1..=5_000_000).contains(&options.maximum_triangles)
        {
            return Err(error(
                "mesh",
                GeometryErrorKind::Input,
                "Invalid mesh options",
            ));
        }
        let options = brep::mesh::Options {
            deflection_mm: options.linear_deflection_mm,
            angle_rad: options.angular_deflection_rad,
            triangle_limit: options.maximum_triangles as usize,
        };
        let mesh = brep::mesh::tessellate_sheet(&self.sheet, options, None).map_err(failure)?;
        crate::rust_display::mesh(Ok(mesh.display()))
    }

    /// Edge polylines of every boundary edge within `deflection_mm`.
    pub fn display_edges(&self, deflection_mm: f64) -> Result<Vec<DisplayEdge>, GeometryError> {
        if !(deflection_mm.is_finite() && deflection_mm > 0.) {
            return Err(error(
                "display edges",
                GeometryErrorKind::Input,
                "Edge deflection must be positive",
            ));
        }
        self.sheet
            .boundary()
            .edges
            .iter()
            .enumerate()
            .map(|(index, edge)| {
                Ok(DisplayEdge {
                    index: index as u32,
                    points_mm: edge.polyline(deflection_mm, 0.3).map_err(failure)?,
                })
            })
            .collect()
    }

    /// Edges on the free border, by ordinal.
    pub fn border_edges(&self) -> Vec<u32> {
        self.sheet
            .border_edges()
            .into_iter()
            .map(|edge| edge as u32)
            .collect()
    }

    /// Topology with semantic origins of this import: each face, edge and
    /// vertex is named by its geometry, so names survive save, reopen and
    /// re-export; evaluation ordinals are not references.
    pub fn topology(&self, owner: EntityId, revision: u64) -> TopologySnapshot {
        let boundary = self.sheet.boundary();
        let name = |kind: usize, index: usize| Origin {
            source: self.feature,
            role: self.roles[kind][index].clone(),
        };
        let mut edge_faces = vec![BTreeSet::new(); boundary.edges.len()];
        let mut vertex_faces = vec![BTreeSet::new(); boundary.vertices.len()];
        for (index, face) in boundary.faces.iter().enumerate() {
            for trim in &face.loops {
                if let Some(vertex) = trim.vertex {
                    vertex_faces[vertex].insert(name(0, index));
                }
                for &(edge, _) in &trim.uses {
                    edge_faces[edge].insert(name(0, index));
                    for vertex in boundary.edges[edge].vertices {
                        vertex_faces[vertex].insert(name(0, index));
                    }
                }
            }
        }
        let frame = |frame: &brep::Frame, flip: bool| ReferenceFrame {
            origin_mm: frame.origin,
            u: frame.x,
            v: if flip { frame.y.map(|x| -x) } else { frame.y },
        };
        let mut elements = Vec::new();
        for (index, face) in boundary.faces.iter().enumerate() {
            elements.push(TopologyElement {
                key: TopologyKey {
                    kind: TopologyKind::Face,
                    ordinal: index as u32,
                },
                origins: [name(0, index)].into_iter().collect(),
                boundary: Default::default(),
                frames: vec![],
                geometry: match &face.surface {
                    brep::Surface::Plane(plane) => Some(AnalyticGeometry::Plane {
                        frame: frame(plane, !face.same_sense),
                    }),
                    _ => None,
                },
            });
        }
        for (index, edge) in boundary.edges.iter().enumerate() {
            let [start, end] = edge.range;
            let geometry = match &edge.curve {
                Curve::Line { .. } => {
                    let [a_mm, b_mm] = edge.vertices.map(|vertex| boundary.vertices[vertex]);
                    Some(AnalyticGeometry::Line { a_mm, b_mm })
                }
                Curve::Circle {
                    frame: placement,
                    radius,
                } => Some(AnalyticGeometry::CircularArc {
                    frame: frame(placement, false),
                    radius_mm: *radius,
                    start_rad: start,
                    sweep_rad: end - start,
                }),
                _ => None,
            };
            elements.push(TopologyElement {
                key: TopologyKey {
                    kind: TopologyKind::Edge,
                    ordinal: index as u32,
                },
                origins: edge_faces[index]
                    .iter()
                    .cloned()
                    .chain([name(1, index)])
                    .collect(),
                boundary: edge_faces[index].clone(),
                frames: vec![],
                geometry,
            });
        }
        for (index, &position_mm) in boundary.vertices.iter().enumerate() {
            elements.push(TopologyElement {
                key: TopologyKey {
                    kind: TopologyKind::Vertex,
                    ordinal: index as u32,
                },
                origins: vertex_faces[index]
                    .iter()
                    .cloned()
                    .chain([name(2, index)])
                    .collect(),
                boundary: vertex_faces[index].clone(),
                frames: vec![],
                geometry: Some(AnalyticGeometry::Point { position_mm }),
            });
        }
        TopologySnapshot {
            owner,
            revision,
            elements: elements.into(),
        }
    }

    /// The same surface under a rigid placement. Its names move with it.
    pub fn transformed(&self, transform: RigidTransform) -> Result<Self, GeometryError> {
        transform.validate(self.policy)?;
        let map = |p: [f64; 3]| {
            let turned = transform.vector(p);
            std::array::from_fn(|i| turned[i] + transform.translation_mm[i])
        };
        let linear = |v: [f64; 3]| transform.vector(v);
        Ok(Self {
            sheet: Rc::new(self.sheet.moved(&map, &linear).map_err(failure)?),
            feature: self.feature,
            roles: Rc::clone(&self.roles),
            policy: self.policy,
        })
    }

    /// The same sheet named for another source identity: its roles keep
    /// their geometry and take `feature` as their source.
    pub fn with_feature(&self, feature: EntityId) -> Self {
        Self {
            feature,
            ..self.clone()
        }
    }

    /// True when both keep the same sheet.
    pub fn same_geometry(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.sheet, &other.sheet)
    }
}

fn step_failure(
    operation: &'static str,
    cause: multicad_rust_kernel::step::StepError,
) -> GeometryError {
    use multicad_rust_kernel::step::StepError;
    let kind = match cause {
        StepError::Unsupported => GeometryErrorKind::Unsupported,
        StepError::Limit => GeometryErrorKind::Limit,
        _ => GeometryErrorKind::InvalidResult,
    };
    error(operation, kind, format!("{cause:?}"))
}

/// One STEP text holding `solids` and `surfaces` in one representation.
/// The written surfaces are read back and verified against their sheets
/// before the text is returned.
pub fn step_model_text(solids: &[&Solid], surfaces: &[&Surface]) -> Result<String, GeometryError> {
    use multicad_rust_kernel::step;
    let operation = "write STEP";
    if solids.is_empty() && surfaces.is_empty() {
        return Err(error(
            operation,
            GeometryErrorKind::Input,
            "Nothing to write",
        ));
    }
    let mut writer = step::Writer::new();
    for solid in solids {
        if !solid.supports_step_export() || solid.assembly_occurrences().is_some() {
            return Err(error(
                operation,
                GeometryErrorKind::Unsupported,
                "Solids written beside surfaces need flat Rust STEP geometry",
            ));
        }
        solid
            .append_step(&mut writer)
            .map_err(|cause| step_failure(operation, cause))?;
    }
    for surface in surfaces {
        writer
            .append_sheet(&surface.sheet)
            .map_err(|cause| step_failure(operation, cause))?;
    }
    let text = writer
        .finish()
        .map_err(|cause| step_failure(operation, cause))?;
    if !surfaces.is_empty() {
        let tolerance = surfaces
            .iter()
            .map(|s| s.policy.linear_tolerance_mm)
            .fold(0., f64::max);
        let expected: Vec<&brep::Sheet> = surfaces.iter().map(|s| s.sheet.as_ref()).collect();
        sheets::verify_sheets(&text, &expected, tolerance).map_err(|cause| {
            error(
                operation,
                GeometryErrorKind::InvalidResult,
                format!(
                    "Written surfaces do not read back: {:?}",
                    failure(cause).message
                ),
            )
        })?;
    }
    Ok(text)
}

impl Solid {
    /// Import a STEP file's solids and surfaces apart: the solids through
    /// [`Solid::import_rust_step`] on the file's solid view, every sheet as
    /// its own [`Surface`]. A file with neither is refused. Nothing is
    /// promoted from one kind to the other or dropped.
    pub fn import_rust_step_model(
        input: &str,
        feature: EntityId,
        policy: GeometryPolicy,
    ) -> Result<StepModel, GeometryError> {
        if !sheets::has_surface_models(input) {
            return Ok(StepModel {
                solid: Some(Self::import_rust_step(input, feature, policy)?),
                surfaces: vec![],
            });
        }
        let surfaces = Surface::import_rust_step_surfaces(input, feature, policy)?;
        let view = sheets::solid_view(input).map_err(|cause| {
            failure(match cause {
                multicad_rust_kernel::step_read::ReadError::Invalid => brep::Error::Invalid,
                multicad_rust_kernel::step_read::ReadError::Unsupported => brep::Error::Unsupported,
                multicad_rust_kernel::step_read::ReadError::Limit => brep::Error::Limit,
            })
        })?;
        let solid = match view {
            Some(view) => Some(Self::import_rust_step(&view, feature, policy)?),
            None => None,
        };
        Ok(StepModel { solid, surfaces })
    }
}

#[cfg(test)]
mod tests;
