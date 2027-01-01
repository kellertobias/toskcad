//! Authored drawing pages. Model views are separate linked content providers;
//! creating paper never creates geometry or illustrative model projections.
mod annotations;
mod detail;
pub use detail::{DetailCrop, detail_guides};
pub mod dxf;
mod guides;
mod layout;
mod part_filters;
pub mod pdf;
mod projections;
pub mod render;
mod scale;
mod sheet_render;
mod source;
pub mod svg;
mod title_block;
mod transactions;
mod views;
pub use annotations::*;
pub use guides::*;
pub use layout::*;
pub use part_filters::*;
pub use projections::*;
pub use scale::*;
pub use sheet_render::*;
pub use source::*;
pub use title_block::{
    CELL_MM, FRAME_MM, LABEL_MM, LOGO_PNG, PITCH, TITLE_LABEL_GAP_MM, TITLE_MM, TITLE_PAD_MM,
    TitleField, VALUE_MM, logo_idat, logo_size,
};
pub use transactions::*;
pub use views::*;
