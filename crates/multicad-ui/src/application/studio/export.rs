//! Render a saved camera without creating a window, changing the active
//! studio draft or reading pixels from the user's current viewport.
use super::{Document, EntityId, RenderArea, Scene, Studio, raster};
use multicad_core::project_file::ContentHash;
use std::sync::Arc;

/// Bound CPU raster buffers before scheduling any model evaluation.
pub fn validate_render_size(width: u32, height: u32) -> Result<(), String> {
    if !(1..=8192).contains(&width)
        || !(1..=8192).contains(&height)
        || width * height > raster::MAX_PIXELS as u32
    {
        return Err("Choose dimensions from 1 to 8192 pixels, up to 8,847,360 pixels total".into());
    }
    Ok(())
}

/// Encode a full quality Studio still from an evaluated document snapshot.
/// The caller is responsible for checking the live revision before publishing.
pub fn render_scene_png(
    doc: &Document,
    source: &Arc<Scene>,
    scene_id: EntityId,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, String> {
    validate_render_size(width, height)?;
    let mut studio = Studio::default();
    studio.select(doc, scene_id)?;
    let hash = ContentHash::document(doc)?;
    if !source.is_full_model()
        || source
            .model_evaluation()
            .is_none_or(|m| m.source_hash != hash)
    {
        return Err("Rendering requires a complete evaluation of the current document".into());
    }
    let scene = studio.render_source(source, doc, source.stamp().revision)?;
    if scene.instances().is_empty() {
        return Err("No visible parts in this view".into());
    }
    let config = studio.scope(doc, &scene)?;
    let (looks, overrides) = studio.surface_looks(doc, &scene)?;
    let area = RenderArea::full([width as usize, height as usize]);
    let image = raster::render(&scene, &config, &looks, &overrides, area)?;
    crate::preview_capture::encode_png(&image)
}
