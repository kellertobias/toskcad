//! Native mechanical imports: reading STEP and KiCad files from disk, and
//! building STEP bodies, boards and component Parts from their document
//! records.
use crate::{GeometryBackend, ModelError, error};
use multicad_core::{
    document::{Document, DocumentError, EntityId},
    model::imports::{
        self, ComponentDefinition, ImportedSolid, KicadImport, OutlineEdge, SolidSignature,
        StepEncoding, StepFile, SurfaceSignature,
    },
    project_file::ContentHash,
    references::Origin,
};
use multicad_kernel::{
    BooleanOperation, CurvedEdge2d, CurvedProfile, GeometryPolicy, PlaneFrame, RigidTransform,
    Solid, Surface,
};
use multicad_precision::PortableMath as _;
use std::{
    io::Read,
    path::{Path, PathBuf},
};

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Refuse an import candidate that would publish broken driving references.
/// Compilation retains these diagnostics for inspection and repair; import
/// transactions must check them before replacing the last valid source.
pub fn validate_references(document: &Document, model: &crate::Model) -> Result<(), ModelError> {
    let report = model
        .snapshot()
        .references
        .for_model(document)
        .map_err(|e| error(None, e))?;
    if report.all_resolved() {
        return Ok(());
    }
    if let Some(diagnostic) = report.entries.iter().find(|entry| {
        !matches!(
            entry.resolution,
            multicad_core::references::Resolution::Resolved { .. }
        )
    }) {
        return Err(error(
            Some(diagnostic.address.owner),
            format!(
                "Import requires reference repair: {} ({})",
                diagnostic.role, diagnostic.address.reference
            ),
        ));
    }
    let (&owner, cause) = report
        .external_errors
        .iter()
        .next()
        .expect("unresolved external reference");
    Err(error(
        Some(owner),
        format!("Import requires reference repair: {cause}"),
    ))
}

/// Read a STEP file into importable solids with the default geometry
/// provider, matching [`read_kicad_file`].
pub fn read_step_file(path: &Path) -> Result<StepFile, ModelError> {
    read_step_file_with_backend(path, GeometryBackend::default())
}

/// Read a STEP file into importable OpenCascade solids with their signatures.
fn read_step_file_open_cascade(path: &Path) -> Result<StepFile, ModelError> {
    let bytes = std::fs::read(path)
        .map_err(|e| error(None, format!("Cannot read {}: {e}", path.display())))?;
    let policy = GeometryPolicy::default();
    let mut solids = vec![];
    for (name, brep) in Solid::step_solids(path).map_err(|e| error(None, e))? {
        let solid = Solid::from_brep(&brep, policy).map_err(|e| error(None, e))?;
        let signature = step_signature(&solid).map_err(|e| error(None, e))?;
        solids.push((name, brep, signature));
    }
    if solids.is_empty() {
        return Err(error(None, format!("{} holds no solids", path.display())));
    }
    Ok(StepFile {
        file_name: file_name(path),
        path: Some(path.display().to_string()),
        content: ContentHash::of(&bytes),
        encoding: StepEncoding::OpenCascadeBrep,
        solids,
        surfaces: vec![],
        surface_text: None,
    })
}

/// Verify the source with the selected geometry provider before preparing an import.
pub fn read_step_file_with_backend(
    path: &Path,
    backend: GeometryBackend,
) -> Result<StepFile, ModelError> {
    if backend == GeometryBackend::OpenCascade {
        return read_step_file_open_cascade(path);
    }
    let read_error = |cause| error(None, format!("Cannot read {}: {cause}", path.display()));
    // Files up to the Rust readers' own cap are read; the document keeps at
    // most the stored-source budget, compacting a larger file losslessly.
    let read_limit = imports::compact::MAX_STEP_READ_BYTES;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(read_error)?
        .take(read_limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(read_error)?;
    if bytes.len() > read_limit {
        return Err(error(
            None,
            format!(
                "Rust STEP source exceeds the {} MiB read limit",
                read_limit / (1024 * 1024)
            ),
        ));
    }
    let content = ContentHash::of(&bytes);
    let source = String::from_utf8(bytes).map_err(|cause| {
        error(
            None,
            format!(
                "Rust STEP source {} must contain UTF-8 text: {cause}",
                path.display()
            ),
        )
    })?;
    let imported =
        Solid::import_rust_step_model(&source, EntityId::new(), GeometryPolicy::default())
            .map_err(|e| error(None, format!("Cannot import {}: {e}", path.display())))?;
    let solid_signature = imported
        .solid
        .as_ref()
        .map(step_signature)
        .transpose()
        .map_err(|e| error(None, e))?;
    let surfaces: Vec<(String, SurfaceSignature)> = imported
        .surfaces
        .iter()
        .map(|surface| (String::new(), surface_signature(surface)))
        .collect();
    // A Rust STEP source becomes one Part. Its original text stores all
    // independently closed members and their relative placements together,
    // and every surface beside them. Above the stored-source budget the
    // exact text is kept compact; that compact form must itself fit the
    // unchanged budget.
    let (encoding, stored) = if source.len() > imports::MAX_STEP_BREP_BYTES {
        let compact = imports::compact::compact_step_text(&source);
        if compact.len() > imports::MAX_STEP_BREP_BYTES {
            return Err(error(
                None,
                format!(
                    "Rust STEP source is {:.1} MiB even when compacted; the document stores at most {} MiB per file",
                    compact.len() as f64 / 1048576.,
                    imports::MAX_STEP_BREP_BYTES / (1024 * 1024)
                ),
            ));
        }
        (StepEncoding::RustStepCompact, compact)
    } else {
        (StepEncoding::RustStep, source)
    };
    let (solids, surface_text) = match solid_signature {
        Some(signature) => (vec![("Solid".into(), stored, signature)], None),
        None => (vec![], Some(stored)),
    };
    Ok(StepFile {
        file_name: file_name(path),
        path: Some(path.display().to_string()),
        content,
        encoding,
        solids,
        surfaces,
        surface_text,
    })
}

/// Area and bounds of an imported sheet.
pub fn surface_signature(surface: &Surface) -> SurfaceSignature {
    let bounds = surface.bounds();
    SurfaceSignature {
        area_mm2: surface.area_mm2(),
        min: bounds.min,
        max: bounds.max,
    }
}

fn stored_text(text: &str, encoding: StepEncoding) -> Result<std::borrow::Cow<'_, str>, String> {
    if encoding == StepEncoding::RustStepCompact {
        imports::compact::expand_step_text(text)
            .map(std::borrow::Cow::Owned)
            .map_err(|e| e.to_string())
    } else {
        Ok(std::borrow::Cow::Borrowed(text))
    }
}

/// Rebuild every surface body of the document from its source's stored
/// text. Each sheet is found in that text by its saved signature, never by
/// position, and must match it; a text is read once however many surface
/// bodies it holds. Surfaces carry the surface body's identity in their
/// topology names, and each is moved rigidly by its body's placement.
pub fn build_step_surfaces(
    document: &Document,
    parameters: &multicad_core::parameters::EvaluatedParameters,
    policy: GeometryPolicy,
) -> Result<std::collections::BTreeMap<EntityId, (EntityId, Surface)>, ModelError> {
    let mut read: std::collections::BTreeMap<ContentHash, Vec<Surface>> = Default::default();
    let mut built = std::collections::BTreeMap::new();
    for entity in imports::step_surfaces(document) {
        let id = entity.id;
        let e = |cause: String| error(Some(id), cause);
        let body = imports::read_step_surface(document, id).map_err(|c| e(c.to_string()))?;
        let source =
            imports::read_step_source(document, body.source).map_err(|c| e(c.to_string()))?;
        let saved = source
            .surface(&body.surface)
            .ok_or_else(|| e(format!("The STEP import has no surface {}", body.surface)))?;
        let text = source
            .surface_text_of(saved)
            .ok_or_else(|| e("The STEP surface has no stored geometry".into()))?;
        let key = ContentHash::of(text.as_bytes());
        if let std::collections::btree_map::Entry::Vacant(slot) = read.entry(key) {
            let expanded = stored_text(text, source.encoding).map_err(e)?;
            let surfaces = Surface::import_rust_step_surfaces(&expanded, body.source, policy)
                .map_err(|c| e(c.to_string()))?;
            slot.insert(surfaces);
        }
        let candidates: Vec<&Surface> = read[&key]
            .iter()
            .filter(|surface| saved.signature.same_shape(&surface_signature(surface)))
            .collect();
        let [found] = candidates.as_slice() else {
            return Err(e(if candidates.is_empty() {
                "Embedded Rust STEP geometry has no surface matching the saved signature".into()
            } else {
                "Embedded Rust STEP geometry holds several surfaces matching one saved signature"
                    .into()
            }));
        };
        // Name the surface after its body, so references follow the body.
        let renamed = found.with_feature(id);
        let placed = if body.placement.is_empty() {
            renamed
        } else {
            let pose = body.pose(parameters).map_err(|c| e(c.to_string()))?;
            renamed
                .transformed(RigidTransform {
                    rotation: pose.rotation,
                    translation_mm: pose.translation_mm,
                })
                .map_err(|c| e(c.to_string()))?
        };
        built.insert(id, (body.source, placed));
    }
    for e in document.entities() {
        if !matches!(&e.data,multicad_core::document::EntityData::Extension{definition,..} if definition.type_id==multicad_core::model::PATCH_TYPE)
        {
            continue;
        }
        let source =
            multicad_core::model::read_patch(document, e.id).map_err(|c| error(Some(e.id), c))?;
        let (_, surface) = built
            .get(&source.surface)
            .ok_or_else(|| error(Some(e.id), "Missing patch source"))?;
        let patch = surface
            .patch_surface(&source, e.id, policy)
            .map_err(|c| error(Some(e.id), c))?;
        built.insert(e.id, (source.surface, patch));
    }
    Ok(built)
}

fn step_signature(solid: &Solid) -> Result<SolidSignature, multicad_kernel::GeometryError> {
    let b = solid.bounds()?;
    Ok(SolidSignature {
        volume_mm3: solid.volume_mm3()?,
        min: b.min,
        max: b.max,
    })
}

/// Options for reading a board from disk.
#[derive(Clone, Debug)]
pub struct KicadOptions {
    /// Keep drilled holes at least this wide (mounting holes by default).
    pub min_hole_mm: f64,
    pub default_height_mm: f64,
    pub components: Option<Vec<String>>,
    /// When set, models outside this folder are treated as missing.
    pub model_root: Option<PathBuf>,
    /// Keep a board viewable even if a linked STEP file cannot be decoded.
    pub allow_unsupported_models: bool,
}
impl Default for KicadOptions {
    fn default() -> Self {
        Self {
            min_hole_mm: 2.,
            default_height_mm: 5.,
            components: None,
            model_root: None,
            allow_unsupported_models: false,
        }
    }
}
/// Resolve a footprint model path: `${KIPRJMOD}` is the board folder, other
/// variables come from the environment, and a `.wrl` model is looked up as
/// `.step` or `.stp` beside it.
fn resolve_model(board_dir: &Path, path: &str, scoped: bool) -> Option<PathBuf> {
    // An MCP exchange can mirror the KiCad library layout directly.
    // Never consult the host environment for client-supplied variables.
    if let Some((variable, relative)) = path.strip_prefix("${").and_then(|s| s.split_once("}/"))
        && let Some(version) = variable
            .strip_prefix("KICAD")
            .and_then(|s| s.strip_suffix("_3DMODEL_DIR"))
        && version.bytes().all(|b| b.is_ascii_digit())
    {
        let local = board_dir.join(relative.replace('/', std::path::MAIN_SEPARATOR_STR));
        if let Some(found) = step_candidate(local) {
            return Some(found);
        }
        if scoped {
            return None;
        }
        if std::env::var_os(variable).is_none() {
            let library = if cfg!(target_os = "macos") {
                PathBuf::from("/Applications/KiCad/KiCad.app/Contents/SharedSupport/3dmodels")
            } else if cfg!(windows) {
                PathBuf::from(std::env::var_os("ProgramFiles")?)
                    .join("KiCad")
                    .join(format!("{version}.0"))
                    .join("share/kicad/3dmodels")
            } else {
                PathBuf::from("/usr/share/kicad/3dmodels")
            };
            return step_candidate(library.join(relative));
        }
    }
    let mut text = path.to_owned();
    // Bound nested library substitutions, including cyclic definitions.
    for _ in 0..16 {
        let Some(start) = text.find("${") else { break };
        let end = text[start..].find('}')? + start;
        let var = &text[start + 2..end];
        let value = if var == "KIPRJMOD" {
            board_dir.display().to_string()
        } else if scoped {
            return None;
        } else {
            std::env::var(var).ok()?
        };
        text.replace_range(start..=end, &value);
        if text.len() > 32768 {
            return None;
        }
    }
    if text.contains("${") {
        return None;
    }
    // Canonical Windows board/environment paths can have a verbatim prefix.
    // Unlike ordinary Windows paths, those do not accept KiCad's '/' separator.
    #[cfg(windows)]
    let text = text.replace('/', "\\");
    let base = PathBuf::from(&text);
    let base = if base.is_relative() {
        board_dir.join(base)
    } else {
        base
    };
    step_candidate(base)
}
fn step_candidate(base: PathBuf) -> Option<PathBuf> {
    let ext = base.extension().map(|e| e.to_string_lossy().to_lowercase());
    let candidates = match ext.as_deref() {
        Some("step" | "stp") => vec![base.clone()],
        _ => vec![base.with_extension("step"), base.with_extension("stp")],
    };
    candidates.into_iter().find(|p| p.is_file())
}

/// Read a board and every selected footprint model that can be found.
pub fn read_kicad_file(path: &Path, options: &KicadOptions) -> Result<KicadImport, ModelError> {
    read_kicad_file_with_backend(path, options, GeometryBackend::default())
}

pub fn read_kicad_file_with_backend(
    path: &Path,
    options: &KicadOptions,
    backend: GeometryBackend,
) -> Result<KicadImport, ModelError> {
    const MAX_BOARD_BYTES: u64 = 64 * 1024 * 1024;
    let mut text = String::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_BOARD_BYTES + 1).read_to_string(&mut text))
        .map_err(|e| error(None, format!("Cannot read {}: {e}", path.display())))?;
    if text.len() as u64 > MAX_BOARD_BYTES {
        return Err(error(None, "The KiCad board exceeds 64 MiB"));
    }
    let mut board =
        imports::kicad::read_board(&text, options.min_hole_mm).map_err(|e| error(None, e))?;
    // Resolve KIPRJMOD from an absolute path even when launched as
    // "toskcad board.kicad_pcb" or with a relative subdirectory.
    let absolute = std::path::absolute(path).map_err(|e| error(None, e))?;
    let dir = absolute.parent().unwrap_or(Path::new("."));
    let mut models = vec![];
    for fp in &board.footprints {
        if options
            .components
            .as_ref()
            .is_some_and(|r| !r.contains(&fp.reference))
        {
            continue;
        }
        let Some(m) = fp.models.first() else { continue };
        if fp.models.len() > 1 {
            board.unsupported.push(format!(
                "{}: only the first of {} model references is used",
                fp.reference,
                fp.models.len()
            ));
        }
        if m.scale != [1.; 3] {
            board
                .unsupported
                .push(format!("{}: scaled model (envelope used)", fp.reference));
            continue;
        }
        let inside = |p: &Path| {
            options.model_root.as_ref().is_none_or(|root| {
                match (p.canonicalize(), root.canonicalize()) {
                    (Ok(p), Ok(root)) => p.starts_with(root),
                    _ => false,
                }
            })
        };
        if let Some(found) =
            resolve_model(dir, &m.path, options.model_root.is_some()).filter(|p| inside(p))
        {
            match read_step_file_with_backend(&found, backend) {
                Ok(file) if !file.solids.is_empty() => models.push((fp.reference.clone(), file)),
                Err(e) if !options.allow_unsupported_models => return Err(e),
                _ => board.unsupported.push(format!(
                    "{}: no supported STEP solid in {} (envelope used)",
                    fp.reference, m.path
                )),
            }
        }
    }
    Ok(KicadImport {
        file_name: file_name(path),
        content: ContentHash::of(text.as_bytes()),
        board,
        components: options.components.clone(),
        default_height_mm: options.default_height_mm,
        models,
    })
}

pub(crate) fn build_step_body(
    document: &Document,
    id: EntityId,
    policy: GeometryPolicy,
    backend: GeometryBackend,
) -> Result<Solid, ModelError> {
    let e = |e: DocumentError| error(Some(id), e);
    let body = imports::read_step_body(document, id).map_err(e)?;
    let source = imports::read_step_source(document, body.source).map_err(e)?;
    let solid = source.solid(&body.solid).ok_or_else(|| {
        error(
            Some(id),
            format!("The STEP import has no solid {}", body.solid),
        )
    })?;
    if backend == GeometryBackend::Rust && source.encoding == StepEncoding::OpenCascadeBrep {
        return Err(error(
            Some(id),
            "This STEP body contains embedded OpenCascade geometry. Import the original STEP file with the Rust backend.",
        ));
    }
    step_geometry(solid, source.encoding, id, policy)
}

fn step_geometry(
    saved: &ImportedSolid,
    encoding: StepEncoding,
    id: EntityId,
    policy: GeometryPolicy,
) -> Result<Solid, ModelError> {
    let model_error = |e| error(Some(id), e);
    if encoding == StepEncoding::OpenCascadeBrep {
        return Solid::from_brep(&saved.brep, policy).map_err(model_error);
    }
    let expanded;
    let text = if encoding == StepEncoding::RustStepCompact {
        expanded = imports::compact::expand_step_text(&saved.brep)
            .map_err(|e| error(Some(id), e.to_string()))?;
        expanded.as_str()
    } else {
        saved.brep.as_str()
    };
    // A mixed file's stored text also holds its surfaces; its solids are
    // rebuilt alone, as they were imported.
    let solid = Solid::import_rust_step_model(text, id, policy)
        .map_err(model_error)?
        .solid
        .ok_or_else(|| error(Some(id), "Embedded Rust STEP geometry holds no solid"))?;
    let actual = step_signature(&solid).map_err(model_error)?;
    if (actual.volume_mm3 - saved.signature.volume_mm3).abs() > actual.volume_mm3.max(1.) * 1e-9
        || actual
            .min
            .into_iter()
            .chain(actual.max)
            .zip(saved.signature.min.into_iter().chain(saved.signature.max))
            .any(|(a, b)| (a - b).abs() > policy.linear_tolerance_mm)
    {
        return Err(error(
            Some(id),
            "Embedded Rust STEP geometry differs from the saved solid signature",
        ));
    }
    Ok(solid)
}

fn edge(e: &OutlineEdge) -> CurvedEdge2d {
    match e {
        OutlineEdge::Line { a, b } => CurvedEdge2d::Line { a: *a, b: *b },
        OutlineEdge::Arc {
            center,
            a,
            b,
            clockwise,
        } => CurvedEdge2d::Arc {
            center: *center,
            a: *a,
            b: *b,
            clockwise: *clockwise,
        },
        OutlineEdge::Circle { center, radius } => CurvedEdge2d::Circle {
            center: *center,
            radius_mm: *radius,
        },
    }
}
/// The board: its outline extruded by the thickness from z = 0, with
/// cutouts and drilled holes as profile holes.
pub(crate) fn build_board(
    document: &Document,
    id: EntityId,
    policy: GeometryPolicy,
    backend: GeometryBackend,
) -> Result<Solid, ModelError> {
    let board = imports::read_board(document, id).map_err(|e| error(Some(id), e))?;
    let mut holes: Vec<Vec<CurvedEdge2d>> = board
        .cutouts
        .iter()
        .map(|l| l.iter().map(edge).collect())
        .collect();
    holes.extend(board.holes.iter().map(|h| {
        vec![CurvedEdge2d::Circle {
            center: h.center,
            radius_mm: h.diameter / 2.,
        }]
    }));
    let outer: Vec<_> = board.outer.iter().map(edge).collect();
    let profile = CurvedProfile {
        frame: PlaneFrame::default(),
        outer,
        holes,
    };
    let roles = (0..profile.outer.len() + profile.holes.iter().map(Vec::len).sum::<usize>())
        .map(|i| Origin {
            source: id,
            role: format!("board.edge.{i}"),
        })
        .collect::<Vec<_>>();
    extrude_kicad_profile(&profile, board.thickness_mm, id, &roles, policy, backend)
        .map_err(|e| error(Some(id), e))
}

fn extrude_kicad_profile(
    profile: &CurvedProfile,
    thickness_mm: f64,
    feature: EntityId,
    origins: &[Origin],
    policy: GeometryPolicy,
    backend: GeometryBackend,
) -> Result<Solid, multicad_kernel::GeometryError> {
    match backend {
        GeometryBackend::Rust => Solid::rust_extrude_normal_profile_named(
            profile,
            thickness_mm,
            feature,
            origins,
            policy,
        ),
        GeometryBackend::OpenCascade => Solid::extrude_curved_profile_vector_named(
            profile,
            [0., 0., thickness_mm],
            feature,
            origins,
            policy,
        ),
    }
}

fn rotate_z(deg: f64) -> [[f64; 3]; 3] {
    let (s, c) = deg.to_radians().portable_sin_cos();
    [[c, -s, 0.], [s, c, 0.], [0., 0., 1.]]
}
fn multiply(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}
/// Footprint placement: front footprints sit on the board top; back ones
/// are turned over about X and hang below z = 0.
fn placement(c: &ComponentDefinition, thickness: f64) -> RigidTransform {
    let fp = &c.footprint;
    let flip = if fp.back {
        [[1., 0., 0.], [0., -1., 0.], [0., 0., -1.]]
    } else {
        [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]
    };
    RigidTransform {
        rotation: multiply(rotate_z(fp.rotation_deg), flip),
        translation_mm: [fp.at[0], fp.at[1], if fp.back { 0. } else { thickness }],
    }
}
// Match STEP_PCB_MODEL::getModelLocation in KiCad. Component-local angles
// have the opposite sign to the footprint angle. Apply X, then Y, then Z,
// before translating to the footprint and flipping back-side parts.
fn kicad_orientation([x, y, z]: [f64; 3]) -> [[f64; 3]; 3] {
    let (sx, cx) = (-x).to_radians().portable_sin_cos();
    let (sy, cy) = (-y).to_radians().portable_sin_cos();
    let rx = [[1., 0., 0.], [0., cx, -sx], [0., sx, cx]];
    let ry = [[cy, 0., sy], [0., 1., 0.], [-sy, 0., cy]];
    multiply(rotate_z(-z), multiply(ry, rx))
}

/// A component uses its linked STEP model or a courtyard envelope.
pub(crate) fn build_component(
    document: &Document,
    id: EntityId,
    policy: GeometryPolicy,
    backend: GeometryBackend,
) -> Result<Solid, ModelError> {
    let e = |e: DocumentError| error(Some(id), e);
    let c = imports::read_component(document, id).map_err(e)?;
    let board = imports::read_board(document, c.board).map_err(e)?;
    let place = placement(&c, board.thickness_mm);
    if let Some(model) = c.model {
        let source = imports::read_step_source(document, model).map_err(e)?;
        if backend == GeometryBackend::Rust && source.encoding == StepEncoding::OpenCascadeBrep {
            return Err(error(
                Some(id),
                "This KiCad component contains embedded OpenCascade geometry. Link a Rust STEP import for its footprint model.",
            ));
        }
        let mut solid: Option<Solid> = None;
        for s in source.solids.iter().filter(|s| !s.missing) {
            let next = step_geometry(s, source.encoding, id, policy)?;
            solid = Some(match solid {
                None => next,
                Some(prev) => prev
                    .boolean(&next, BooleanOperation::Union, policy)
                    .map_err(|e| error(Some(id), e))?
                    .ok_or_else(|| error(Some(id), "The component model is empty"))?,
            });
        }
        let solid = solid.ok_or_else(|| error(Some(id), "The component model has no solids"))?;
        // Manually linked models may have no prior placement metadata.
        let local = c
            .footprint
            .models
            .first()
            .map_or_else(RigidTransform::default, |m| RigidTransform {
                rotation: kicad_orientation(m.rotate),
                translation_mm: m.offset,
            });
        return solid
            .transformed(local)
            .and_then(|s| s.transformed(place))
            .map_err(|e| error(Some(id), e));
    }
    let [lo, hi] = c.footprint.envelope;
    let corners = [
        [lo[0], lo[1]],
        [hi[0], lo[1]],
        [hi[0], hi[1]],
        [lo[0], hi[1]],
    ];
    let profile = CurvedProfile {
        frame: PlaneFrame::default(),
        outer: (0..4)
            .map(|i| CurvedEdge2d::Line {
                a: corners[i],
                b: corners[(i + 1) % 4],
            })
            .collect(),
        holes: vec![],
    };
    let roles: Vec<_> = (0..4)
        .map(|i| Origin {
            source: id,
            role: format!("component.envelope.{i}"),
        })
        .collect();
    extrude_kicad_profile(&profile, c.height_mm, id, &roles, policy, backend)
        .and_then(|s| s.transformed(place))
        .map_err(|e| error(Some(id), e))
}

impl crate::Model {
    /// STEP text of `parts` and `surfaces` in one representation: each
    /// Part's current solid, each surface body as a surface model. The
    /// written surfaces are read back and verified before returning.
    pub fn step_with_surfaces(
        &self,
        parts: &[EntityId],
        surfaces: &[EntityId],
    ) -> Result<String, ModelError> {
        let snapshot = self.snapshot();
        let solids = parts
            .iter()
            .map(|part| {
                let producer = snapshot
                    .bodies
                    .get(part)
                    .ok_or_else(|| error(Some(*part), "Choose a current final Part"))?;
                self.solid(*producer)
                    .ok_or_else(|| error(Some(*part), "The Part has no current solid"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let sheets = surfaces
            .iter()
            .map(|id| {
                self.surface(*id)
                    .ok_or_else(|| error(Some(*id), "Choose a current surface body"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        multicad_kernel::step_model_text(&solids, &sheets).map_err(|e| error(None, e))
    }
}

#[cfg(test)]
mod path_tests {
    use super::resolve_model;

    #[test]
    fn forward_slash_models_resolve_beside_a_canonical_board_directory() {
        let directory = tempfile::tempdir().unwrap();
        let board_dir = directory.path().canonicalize().unwrap();
        let models = board_dir.join("models with spaces");
        std::fs::create_dir(&models).unwrap();
        let model = models.join("button.step");
        std::fs::write(&model, b"path resolution fixture").unwrap();
        for path in [
            "${KIPRJMOD}/models with spaces/button.step",
            "${KIPRJMOD}/models with spaces/button.wrl",
            "models with spaces/button.step",
            "${KICAD9_3DMODEL_DIR}/models with spaces/button.wrl",
        ] {
            let found = resolve_model(&board_dir, path, false).expect(path);
            assert_eq!(found.canonicalize().unwrap(), model.canonicalize().unwrap());
        }
        assert!(resolve_model(&board_dir, "${KIPRJMOD}/missing.step", false).is_none());
    }
}
