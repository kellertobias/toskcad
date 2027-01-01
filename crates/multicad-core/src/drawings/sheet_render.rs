use super::source::{invalid, text};
use crate::{
    document::{Document, DocumentError, EntityId},
    model::imports::raster::Image,
};
use serde::{Deserialize, Deserializer, Serialize};
use std::sync::Arc;

pub const SHEET_RENDER_CAPABILITY: &str = "drawings.sheet_render.1";

/// A frozen Studio image in paper millimetres. Neither a model source nor a
/// reference plane is required to show or export this page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SheetRender {
    pub id: EntityId,
    pub name: String,
    /// Top left, measured from the top left of the sheet.
    pub position_mm: [f64; 2],
    pub width_mm: f64,
    /// Keep the compressed payload shared while editing a draft page.
    #[serde(
        serialize_with = "Image::serialize",
        deserialize_with = "deserialize_image"
    )]
    pub image: Arc<Image>,
}

fn deserialize_image<'de, D: Deserializer<'de>>(data: D) -> Result<Arc<Image>, D::Error> {
    Image::deserialize(data).map(Arc::new)
}

impl SheetRender {
    pub fn new(
        name: String,
        position_mm: [f64; 2],
        width_mm: f64,
        png: &[u8],
    ) -> Result<Self, DocumentError> {
        let render = Self {
            id: EntityId::new(),
            name,
            position_mm,
            width_mm,
            image: Arc::new(Image::import(png)?),
        };
        render.validate()?;
        Ok(render)
    }

    pub fn height_mm(&self) -> f64 {
        let [w, h] = self.image.size;
        self.width_mm * f64::from(h) / f64::from(w)
    }

    pub fn rect_mm(&self) -> [f64; 4] {
        let [x, y] = self.position_mm;
        [x, y, x + self.width_mm, y + self.height_mm()]
    }

    pub(super) fn validate(&self) -> Result<(), DocumentError> {
        text(&self.name, 256)?;
        if self.id.is_nil() || self.name.trim().is_empty() {
            return Err(invalid("A drawing render needs a name and an identity"));
        }
        self.image.validate()?;
        if self.width_mm < 1. || !self.rect_mm().iter().all(|v| v.is_finite()) {
            return Err(invalid(
                "Choose a finite position and a render width of at least 1 mm",
            ));
        }
        Ok(())
    }

    pub(super) fn pixel_count(&self) -> u64 {
        let [w, h] = self.image.size;
        u64::from(w) * u64::from(h)
    }
}

pub(super) fn check_render_budget(pixels: u64) -> Result<(), DocumentError> {
    if pixels > 16 * 1024 * 1024 {
        return Err(invalid(
            "Reduce the total drawing render resolution to 16 megapixels",
        ));
    }
    Ok(())
}

/// Verify checksums and dimensions at the file boundary, not on every UI read.
pub(crate) fn verify_sheet_renders(document: &Document) -> Result<(), DocumentError> {
    for id in super::books(document) {
        for page in super::read(document, id)?.pages {
            for render in page.renders {
                render.image.rgba()?;
            }
        }
    }
    Ok(())
}
