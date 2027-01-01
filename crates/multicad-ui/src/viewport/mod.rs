//! Immutable display scenes. Native geometry ownership stays with the evaluator.
mod reference_mesh;
pub use reference_mesh::append_mesh_references;
mod scene;
pub(crate) use scene::IMPORT_PREVIEW_COLOR;
pub use scene::*;
mod architecture_plan;
pub use architecture_plan::ArchitecturePlan;
pub(crate) use architecture_plan::{PlanReferenceSide, paint_plan_references};
mod gpu;
#[cfg(test)]
pub(crate) use gpu::painted_scene;
pub(crate) use gpu::{
    ORIGIN_AXES, ReferencePlane, elevation_backdrop, install, native_origin_axes_available,
    paint_export_frame, paint_frame_marker, record_export_view,
};
mod picking;
pub use gpu::{ReferenceSelection, Selection, install_renderer, paint_scene, paint_scene_section};
pub use picking::{PickFilter, PickOptions};
mod feed;
pub use feed::{BackendFactory, ReferenceEvaluation, SceneBackend, SceneFeed, SceneReply};
mod interaction;
pub use interaction::Interaction;
mod grid;
mod ground;
pub(crate) use ground::paint_ground;
mod overlay;
pub use grid::{floor_grid, grid_step};
pub use overlay::overlay_painter;
pub(crate) use overlay::{GUIDE_COLOR, REFERENCE_COLOR, paint_reference_guides};
mod quality;
pub use quality::{DisplayQuality, Refinement};
mod section;
pub use section::{SectionPlane, SectionView};

mod visibility;
pub use visibility::VisibilityFilter;
pub(crate) use visibility::source_visible;
mod welds;
pub(crate) use welds::{ViewportWelds, paint_sheet_marks};
