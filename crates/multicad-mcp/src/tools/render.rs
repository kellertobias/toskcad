//! Render tools: render scenes stored in the document, Part appearances
//! (kept apart from manufacturing Material, stock and hatch) and the Blender
//! handoff written into the export folder.
use super::{Request, ToolResult, commit, id, revision_guard, snapshot};
use crate::{
    error::ToolError,
    host::{Host, Target, with},
};
use multicad_core::{
    document::EntityId,
    materials::{
        self, Appearance, Assignment, HatchPattern, HatchStyle, LibraryDefinition, MaterialStyle,
        StockKind, StockPattern,
    },
    model::{self, Projection, RenderCamera, RenderDisplay, RenderLight, RenderScene},
};
use multicad_model::export::Exporter;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use std::path::PathBuf;

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DisplayArg {
    Shaded,
    ShadedEdges,
    Xray,
    Wireframe,
}
#[derive(Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum LightArg {
    /// A sun: strength in W/m² (Blender's unit) along `direction`, the way
    /// the light travels.
    Sun {
        name: String,
        direction: [f64; 3],
        strength_w_m2: f64,
        #[serde(default)]
        color_rgb: Option<[u8; 3]>,
    },
    /// A point light: power in W (Blender's unit) at a position in millimeters.
    Point {
        name: String,
        position_mm: [f64; 3],
        power_w: f64,
        #[serde(default)]
        color_rgb: Option<[u8; 3]>,
    },
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenderSceneArgs {
    pub expected_revision: u64,
    /// Render scene ID to replace; omit to create one.
    #[serde(default)]
    pub scene: Option<String>,
    pub name: String,
    /// Camera position and target in world millimeters; +Z stays up.
    pub camera_eye_mm: [f64; 3],
    pub camera_target_mm: [f64; 3],
    /// Vertical field of view in degrees (default 40). Ignored when
    /// `orthographic_height_mm` is given.
    #[serde(default)]
    pub fov_deg: Option<f64>,
    /// Visible height of an orthographic camera in millimeters.
    #[serde(default)]
    pub orthographic_height_mm: Option<f64>,
    /// Background color (default light grey).
    #[serde(default)]
    pub background_rgb: Option<[u8; 3]>,
    #[serde(default)]
    pub lights: Vec<LightArg>,
    #[serde(default)]
    pub display: Option<DisplayArg>,
    /// Parts to hand off; omit for the whole project.
    #[serde(default)]
    pub parts: Vec<String>,
    /// Leave removable FDM aids out of the handoff (default true).
    #[serde(default)]
    pub exclude_aids: Option<bool>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateAppearanceArgs {
    pub expected_revision: u64,
    pub name: String,
    pub color_rgba: [u8; 4],
    /// 0–1 (default 0.6).
    #[serde(default)]
    pub roughness: Option<f64>,
    /// 0–1 (default 0).
    #[serde(default)]
    pub metallic: Option<f64>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AssignAppearanceArgs {
    pub expected_revision: u64,
    pub part: String,
    /// An appearance definition; omit to clear the Part's own appearance.
    #[serde(default)]
    pub appearance: Option<String>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HandoffArgs {
    pub scene: String,
    /// Bare file stem: ASCII letters, digits, '-' or '_'. Writes STEM.glb and
    /// STEM.render.json inside the export folder.
    pub name: String,
}

pub(super) fn set_render_scene(
    host: &dyn Host,
    call: &Request,
    args: RenderSceneArgs,
) -> ToolResult {
    let white = [255, 255, 255];
    let mut scene = RenderScene {
        studio: Default::default(),
        camera: RenderCamera {
            eye_mm: args.camera_eye_mm,
            target_mm: args.camera_target_mm,
            projection: match args.orthographic_height_mm {
                Some(height_mm) => Projection::Orthographic { height_mm },
                None => Projection::Perspective {
                    fov_deg: args.fov_deg.unwrap_or(40.),
                },
            },
        },
        background_rgb: args
            .background_rgb
            .unwrap_or(RenderScene::default().background_rgb),
        lights: args
            .lights
            .into_iter()
            .map(|l| match l {
                LightArg::Sun {
                    name,
                    direction,
                    strength_w_m2,
                    color_rgb,
                } => RenderLight::Sun {
                    name,
                    direction,
                    strength_w_m2,
                    color_rgb: color_rgb.unwrap_or(white),
                },
                LightArg::Point {
                    name,
                    position_mm,
                    power_w,
                    color_rgb,
                } => RenderLight::Point {
                    name,
                    position_mm,
                    power_w,
                    color_rgb: color_rgb.unwrap_or(white),
                },
            })
            .collect(),
        display: match args.display {
            Some(DisplayArg::ShadedEdges) => RenderDisplay::ShadedEdges,
            Some(DisplayArg::Xray) => RenderDisplay::Xray,
            Some(DisplayArg::Wireframe) => RenderDisplay::Wireframe,
            _ => RenderDisplay::Shaded,
        },
        parts: args.parts.iter().map(|p| id(p)).collect::<Result<_, _>>()?,
        exclude_aids: args.exclude_aids.unwrap_or(true),
    };
    let edit = args.scene.as_deref().map(id).transpose()?;
    let call = call.clone();
    with(host, move |target| {
        revision_guard(target, args.expected_revision)?;
        if let Some(id) = edit {
            scene.studio = model::read_render_scene(target.session().document(), id)?.studio;
        }
        let (scene_id, prepared) = model::prepare_render_scene(
            target.session(),
            args.expected_revision,
            call.actor.clone(),
            edit,
            &args.name,
            &scene,
        )?;
        let revision = commit(target, &call, prepared)?;
        Ok(json!({ "revision": revision, "scene": scene_id }))
    })?
}

pub(super) fn create_appearance(
    host: &dyn Host,
    call: &Request,
    args: CreateAppearanceArgs,
) -> ToolResult {
    let defaults = Appearance::default();
    let entity = LibraryDefinition::Appearance(Appearance {
        color_rgba: args.color_rgba,
        roughness: args.roughness.unwrap_or(defaults.roughness),
        metallic: args.metallic.unwrap_or(defaults.metallic),
    })
    .entity(EntityId::new(), args.name.clone())
    .map_err(ToolError::from)?;
    let appearance = entity.id;
    let call = call.clone();
    with(host, move |target| {
        revision_guard(target, args.expected_revision)?;
        let prepared = materials::prepare_library(
            target.session(),
            args.expected_revision,
            call.actor.clone(),
            &[entity],
        )?;
        let revision = commit(target, &call, prepared)?;
        Ok(json!({ "revision": revision, "appearance": appearance }))
    })?
}

/// Change only a Part's appearance; its Material, stock and hatch are kept.
pub(super) fn assign_appearance(
    host: &dyn Host,
    call: &Request,
    args: AssignAppearanceArgs,
) -> ToolResult {
    let part = id(&args.part)?;
    let appearance = args.appearance.as_deref().map(id).transpose()?;
    let call = call.clone();
    with(host, move |target| {
        revision_guard(target, args.expected_revision)?;
        let mut assignment = Assignment::from_part(target.session().document(), part)?;
        assignment.appearance = appearance;
        let prepared = materials::prepare_assignment(
            target.session(),
            args.expected_revision,
            call.actor.clone(),
            &[part],
            &assignment,
        )?;
        let revision = commit(target, &call, prepared)?;
        Ok(json!({ "revision": revision, "part": part, "appearance": appearance }))
    })?
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StockAppearanceArgs {
    pub expected_revision: u64,
    /// Panel, profile, or sheet stock whose material owns the shared pattern.
    pub stock: String,
    /// material_color, solid_wood, osb, esb, mdf, plywood, metal_mesh, or diamond_plate.
    #[schemars(with = "String")]
    pub pattern: StockPattern,
}

pub(super) fn set_stock_appearance(
    host: &dyn Host,
    call: &Request,
    args: StockAppearanceArgs,
) -> ToolResult {
    let stock = id(&args.stock)?;
    let call = call.clone();
    with(host, move |target| {
        revision_guard(target, args.expected_revision)?;
        let session = target.session();
        let document = session.document();
        let entity = document
            .get(stock)
            .ok_or_else(|| ToolError::invalid("Choose existing stock"))?;
        let Some(LibraryDefinition::Stock(spec)) = materials::read(entity)? else {
            return Err(ToolError::invalid("Choose existing stock"));
        };
        if matches!(spec.specification, StockKind::Print { .. }) {
            return Err(ToolError::invalid("Choose panel, profile, or sheet stock"));
        }
        let material = spec.material;
        let (appearance, mut style) = materials::material_style(document, material)?
            .unwrap_or_else(|| (EntityId::new(), MaterialStyle::new(material)));
        style.stock_pattern = Some(args.pattern);
        let revision =
            commit_material_style(target, &call, args.expected_revision, appearance, style)?;
        Ok(
            json!({ "revision": revision, "stock": stock, "material": material, "appearance": appearance, "pattern": args.pattern }),
        )
    })?
}

fn commit_material_style(
    target: &mut dyn Target,
    call: &Request,
    expected_revision: u64,
    style_id: EntityId,
    style: MaterialStyle,
) -> Result<u64, ToolError> {
    let session = target.session();
    let mut entity =
        LibraryDefinition::MaterialStyle(style).entity(style_id, "Material defaults")?;
    if let Some(previous) = session.document().get(style_id) {
        entity.name.clone_from(&previous.name);
        entity.description.clone_from(&previous.description);
    }
    let prepared =
        materials::prepare_library(session, expected_revision, call.actor.clone(), &[entity])?;
    commit(target, call, prepared)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DrawingFill {
    /// none, solid, lines, cross, alternating, dots, small_crosses, brick, concrete, or grass.
    #[schemars(with = "String")]
    pattern: HatchPattern,
    color_rgb: Option<[u8; 3]>,
    /// Counterclockwise angle in degrees (default 45).
    angle_deg: Option<f64>,
    /// Positive spacing on paper in millimeters (default 3).
    spacing_mm: Option<f64>,
    /// Positive line width on paper up to the spacing (default 0.18 mm).
    line_width_mm: Option<f64>,
}

impl From<DrawingFill> for HatchStyle {
    fn from(fill: DrawingFill) -> Self {
        let defaults = Self::default();
        Self {
            pattern: fill.pattern,
            color_rgb: fill.color_rgb,
            angle_deg: fill.angle_deg.unwrap_or(defaults.angle_deg),
            spacing_mm: fill.spacing_mm.unwrap_or(defaults.spacing_mm),
            line_width_mm: fill.line_width_mm.unwrap_or(defaults.line_width_mm),
        }
    }
}

// Missing fields use serde's default (no edit). Explicit null clears the style.
fn drawing_edit<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<Option<HatchStyle>>, D::Error> {
    Ok(Some(
        Option::<DrawingFill>::deserialize(input)?.map(Into::into),
    ))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MaterialDrawingStyleArgs {
    pub expected_revision: u64,
    pub material: String,
    /// Visible uncut faces. Null restores clear paper.
    #[serde(default, deserialize_with = "drawing_edit")]
    #[schemars(with = "Option<DrawingFill>")]
    pub drawing_surface: Option<Option<HatchStyle>>,
    /// Section faces. Null restores the material's linked or inline hatch.
    #[serde(default, deserialize_with = "drawing_edit")]
    #[schemars(with = "Option<DrawingFill>")]
    pub drawing_cut: Option<Option<HatchStyle>>,
}

pub(super) fn set_material_drawing_style(
    host: &dyn Host,
    call: &Request,
    args: MaterialDrawingStyleArgs,
) -> ToolResult {
    let material = id(&args.material)?;
    let call = call.clone();
    with(host, move |target| {
        revision_guard(target, args.expected_revision)?;
        if args.drawing_surface.is_none() && args.drawing_cut.is_none() {
            return Err(ToolError::invalid("Supply drawing_surface or drawing_cut"));
        }
        let document = target.session().document();
        let (style_id, mut style) = materials::material_style(document, material)?
            .unwrap_or_else(|| (EntityId::new(), MaterialStyle::new(material)));
        if let Some(surface) = args.drawing_surface {
            style.drawing_surface = surface;
        }
        if let Some(cut) = args.drawing_cut {
            style.drawing_cut = cut;
        }
        let revision =
            commit_material_style(target, &call, args.expected_revision, style_id, style)?;
        Ok(json!({ "revision": revision, "material": material, "style": style_id }))
    })?
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenderExportArgs {
    /// Saved scene ID from list_render_scenes or set_render_scene.
    pub scene: String,
    /// Bare .png file name. Existing files are never replaced.
    pub file_name: String,
    /// Width in pixels (default 1920, max 8192).
    pub width: Option<u32>,
    /// Height in pixels (default 1080, max 8192). At most 8,847,360 pixels total.
    pub height: Option<u32>,
    /// If supplied, reject a render from any other revision.
    pub expected_revision: Option<u64>,
}

pub(super) fn list_render_scenes(host: &dyn Host, _: &Request, _: super::NoArgs) -> ToolResult {
    let (document, revision, _) = snapshot(host)?;
    let mut scenes = Vec::new();
    for entity in model::render_scenes(&document) {
        let config = model::read_render_scene(&document, entity.id)?;
        scenes.push(json!({"scene": entity.id, "name": entity.name, "settings": config}));
    }
    Ok(json!({"revision":revision, "scenes":scenes}))
}

pub(super) fn export_render(host: &dyn Host, call: &Request, args: RenderExportArgs) -> ToolResult {
    call.check()?;
    let (document, revision, path) =
        super::output::source(host, &args.file_name, &["png"], args.expected_revision)?;
    let scene = id(&args.scene)?;
    model::read_render_scene(&document, scene)?;
    let width = args.width.unwrap_or(1920);
    let height = args.height.unwrap_or(1080);
    let render = host
        .png_renderer()
        .ok_or_else(|| ToolError::new("unavailable", "This host has no Studio renderer"))?;
    let model = super::compile(&document, revision, call)?;
    let bytes = call.finish(
        render(&document, model.snapshot(), scene, width, height)
            .map_err(|e| ToolError::new("export_failed", e).involving(scene)),
    )?;
    let path = super::output::publish(host, call, revision, path, &bytes)?;
    Ok(
        json!({"revision":revision,"scene":scene,"path":path,"format":"png","width":width,"height":height,"bytes":bytes.len()}),
    )
}

pub(super) fn blender_handoff(host: &dyn Host, call: &Request, args: HandoffArgs) -> ToolResult {
    let directory = host.scope().export_directory.ok_or_else(|| {
        ToolError::new(
            "out_of_scope",
            "No export folder is in scope; start the server with --export-dir",
        )
    })?;
    let scene = id(&args.scene)?;
    let (document, revision, _) = snapshot(host)?;
    let interrupt = || call.cancelled();
    let package = Exporter::default()
        .render_handoff_with_backend(
            &document,
            revision,
            scene,
            &args.name,
            call.backend,
            Some(&interrupt),
        )
        .map_err(|e| ToolError::new("export_failed", e.message))?;
    let files = [
        (format!("{}.glb", args.name), package.glb.clone()),
        (
            format!("{}.render.json", args.name),
            package.manifest_json(),
        ),
    ];
    let mut written = vec![];
    for (name, bytes) in &files {
        let path: PathBuf = directory.join(name);
        let partial = directory.join(format!(".{name}.partial"));
        let result = std::fs::write(&partial, bytes)
            .and_then(|()| std::fs::rename(&partial, &path))
            .map_err(|e| ToolError::new("export_failed", e.to_string()));
        if let Err(error) = result {
            let _ = std::fs::remove_file(&partial);
            return Err(error);
        }
        written.push(json!({ "file": name, "bytes": bytes.len() }));
    }
    let m = &package.manifest;
    Ok(json!({
        "revision": revision,
        "files": written,
        "glb_sha256": m.glb_sha256,
        "parts": m.parts.len(),
        "excluded_aids": m.excluded_aids.len(),
        "triangles": m.triangles,
        "scope": "One GLB in meters (Z-up restored on import) with the scene camera and lights, plus a manifest. Use export_render for a native PNG.",
        "notes": m.notes,
    }))
}
