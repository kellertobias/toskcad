//! Planar tracing references own their encoded image. The display rectangle
//! has no physical thickness and never enters a body, a cut list or a mass.
use super::{compact, invalid};
use crate::{
    commands::{Actor, CommandError, Prepared, Request, Session},
    document::{Definition, Document, DocumentError, Entity, EntityData, EntityId, Mutation},
    project_file::{ContentHash, FileLimits},
    references::ReferenceFrame,
};
use image::{ImageFormat, ImageReader};
use serde::{Deserialize, Serialize};
use std::io::{Cursor, Read};

pub const KIND: &str = "import.reference_image";
pub const CAPABILITY: &str = "import.reference_image.1";
const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_SIDE: u32 = 4096;
const MAX_PIXELS: u64 = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Depth {
    Behind,
    Model,
    Front,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    /// Origin at the image centre, u right and v up.
    pub frame: ReferenceFrame,
    pub width_mm: f64,
    pub depth: Depth,
    pub opacity: f32,
}

impl Placement {
    pub fn validate(self) -> Result<(), DocumentError> {
        self.frame.validate().map_err(invalid)?;
        if !(0.001..=1e7).contains(&self.width_mm) || !(0.0..=1.0).contains(&self.opacity) {
            return Err(invalid(
                "Choose an image width from 0.001 to 10000000 mm and opacity from 0 to 100%",
            ));
        }
        Ok(())
    }
    /// Clockwise in image space, starting at top left. All consumers use
    /// the same orientation and locked aspect ratio.
    pub fn corners(self, [w, h]: [u32; 2]) -> [[f64; 3]; 4] {
        let half = self.width_mm / 2.;
        let rise = half * f64::from(h) / f64::from(w);
        let f = self.frame;
        [(-half, rise), (half, rise), (half, -rise), (-half, -rise)]
            .map(|(x, y)| std::array::from_fn(|i| f.origin_mm[i] + x * f.u[i] + y * f.v[i]))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Image {
    pub placement: Placement,
    pub size: [u32; 2],
    pub hash: ContentHash,
    packed: String,
}

fn check_size([w, h]: [u32; 2]) -> Result<u64, DocumentError> {
    let count = u64::from(w) * u64::from(h);
    if w.max(h) > MAX_SIDE || !(1..=MAX_PIXELS).contains(&count) {
        return Err(invalid(
            "Resize the image to at most 4096 pixels per side and 8 megapixels",
        ));
    }
    Ok(count)
}

fn decode(bytes: &[u8]) -> Result<image::RgbaImage, DocumentError> {
    let error = || invalid("Choose a readable PNG or JPEG image");
    if bytes.len() > MAX_BYTES {
        return Err(invalid("Choose an image of at most 8 MiB"));
    }
    let format = image::guess_format(bytes).map_err(|_| error())?;
    if !matches!(format, ImageFormat::Jpeg | ImageFormat::Png) {
        return Err(error());
    }
    let reader = || {
        let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        limits.max_alloc = Some(128 * 1024 * 1024);
        reader.limits(limits);
        reader
    };
    check_size(reader().into_dimensions().map_err(|_| error())?.into())?;
    Ok(reader().decode().map_err(|_| error())?.into_rgba8())
}

impl Image {
    pub fn import(reader: impl Read) -> Result<Self, DocumentError> {
        let mut bytes = Vec::new();
        reader
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| invalid(e.to_string()))?;
        let decoded = decode(&bytes)?;
        Ok(Self {
            hash: ContentHash::of(&bytes),
            packed: compact::encode(&bytes),
            size: decoded.dimensions().into(),
            placement: Placement {
                frame: ReferenceFrame {
                    origin_mm: [0.; 3],
                    u: [1., 0., 0.],
                    v: [0., 1., 0.],
                },
                width_mm: 100.,
                depth: Depth::Behind,
                opacity: 0.8,
            },
        })
    }

    pub fn rgba(&self) -> Result<Vec<u8>, DocumentError> {
        self.validate()?;
        let error =
            || invalid("Embedded reference image does not match its saved size or checksum");
        let bytes = compact::decode(&self.packed).ok_or_else(error)?;
        if ContentHash::of(&bytes) != self.hash {
            return Err(error());
        }
        let decoded = decode(&bytes)?;
        if decoded.dimensions() != self.size.into() {
            return Err(error());
        }
        Ok(decoded.into_raw())
    }

    pub(crate) fn validate(&self) -> Result<(), DocumentError> {
        check_size(self.size)?;
        self.placement.validate()?;
        if self.packed.is_empty() || self.packed.len() > MAX_BYTES.div_ceil(3) * 4 {
            return Err(invalid("Missing or oversized embedded reference image"));
        }
        Ok(())
    }
}

pub fn is_image(data: &EntityData) -> bool {
    matches!(data, EntityData::Extension {definition,..} if definition.type_id == KIND)
}
pub fn images(document: &Document) -> impl Iterator<Item = &Entity> {
    document.entities().filter(|e| is_image(&e.data))
}
pub fn read(entity: &Entity) -> Result<Image, DocumentError> {
    if let EntityData::Extension { definition, inputs } = &entity.data
        && definition.type_id == KIND
        && definition.schema_version == 1
        && inputs.is_empty()
    {
        let image: Image =
            serde_json::from_value(definition.data.clone()).map_err(|e| invalid(e.to_string()))?;
        image.validate()?;
        return Ok(image);
    }
    Err(invalid("Choose a supported reference image"))
}

pub(crate) fn validate_document(
    document: &Document,
    verify_pixels: bool,
) -> Result<(), DocumentError> {
    let mut total = 0;
    for entity in images(document) {
        let image = read(entity)?;
        total += check_size(image.size)?;
        if total > MAX_PIXELS * 2 {
            return Err(invalid(
                "Reduce the total reference image resolution to 16 megapixels",
            ));
        }
        if verify_pixels {
            image.rgba()?;
        }
    }
    Ok(())
}

/// Insert or reposition one image. Passing None removes an existing reference.
pub fn prepare(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    id: EntityId,
    value: Option<(&str, &Image)>,
) -> Result<Prepared, CommandError> {
    let existing = session.document().get(id);
    if existing.is_some_and(|e| !is_image(&e.data)) || id.is_nil() || id == session.document().id()
    {
        return Err(invalid("Choose a reference image to edit").into());
    }
    let (label, edit) = if let Some((name, image)) = value {
        image.rgba()?;
        let data = EntityData::Extension {
            definition: Definition {
                type_id: KIND.into(),
                schema_version: 1,
                data: serde_json::to_value(image).map_err(|e| invalid(e.to_string()))?,
            },
            inputs: vec![],
        };
        let mut entity = Entity::new(name, data);
        entity.id = id;
        if let Some(old) = existing {
            entity.description.clone_from(&old.description);
            ("Edit reference image", Mutation::Replace(entity))
        } else {
            ("Place reference image", Mutation::Insert(entity))
        }
    } else {
        return crate::hierarchy::prepare(
            session,
            expected_revision,
            actor,
            crate::hierarchy::Action::Delete { id },
        )
        .map(|edit| edit.prepared);
    };
    let prepared = session.prepare(Request {
        expected_revision,
        actor,
        label: label.into(),
        edits: vec![edit],
    })?;
    validate_document(prepared.document(), false)?;
    if serde_json::to_vec(prepared.document())
        .map_err(|e| invalid(e.to_string()))?
        .len() as u64
        > FileLimits::default().maximum_source_bytes
    {
        return Err(
            invalid("Embedding the image would exceed the project's source size limit").into(),
        );
    }
    Ok(prepared)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        commands::Channel,
        project_file::{self, ProjectFile},
    };
    fn encoded(format: ImageFormat) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        image::RgbImage::from_pixel(8, 4, image::Rgb([255, 0, 40]))
            .write_to(&mut bytes, format)
            .unwrap();
        bytes.into_inner()
    }
    #[test]
    fn both_formats_travel_without_a_file_and_edit_transactionally() {
        for format in [ImageFormat::Png, ImageFormat::Jpeg] {
            let path = tempfile::NamedTempFile::new().unwrap();
            std::fs::write(path.path(), encoded(format)).unwrap();
            let mut image = Image::import(path.reopen().unwrap()).unwrap();
            path.close().unwrap();
            let mut s = Session::new(Document::new("Trace").unwrap()).unwrap();
            let actor = || Actor::local(Channel::Ui);
            let id = EntityId::new();
            s.commit(prepare(&s, s.revision(), actor(), id, Some(("Elevation", &image))).unwrap())
                .unwrap();
            image.placement = Placement {
                frame: ReferenceFrame {
                    origin_mm: [2., 4., 8.],
                    u: [0., 1., 0.],
                    v: [0., 0., 1.],
                },
                width_mm: 40.,
                depth: Depth::Model,
                opacity: 0.65,
            };
            s.commit(prepare(&s, s.revision(), actor(), id, Some(("Elevation", &image))).unwrap())
                .unwrap();
            assert!(prepare(&s, 0, actor(), id, None).is_err());
            let project = ProjectFile::new(s.document().clone()).unwrap();
            assert!(project.capabilities().contains(CAPABILITY));
            let mut out = Vec::new();
            project_file::write(&project, &mut out, FileLimits::default()).unwrap();
            let saved = project_file::read(
                &mut &out[..],
                FileLimits::default(),
                &project_file::supported_capabilities(),
            )
            .unwrap()
            .project;
            let stored = read(saved.document.get(id).unwrap()).unwrap();
            assert_eq!(stored, image);
            assert_eq!(stored.rgba().unwrap().len(), 8 * 4 * 4);
            assert_eq!(stored.placement.corners(stored.size)[0], [2., -16., 18.]);
            let hide = crate::hierarchy::prepare(
                &s,
                s.revision(),
                actor(),
                crate::hierarchy::Action::SetVisible { id, visible: false },
            )
            .unwrap();
            s.commit(hide.prepared).unwrap();
            s.commit(prepare(&s, s.revision(), actor(), id, None).unwrap())
                .unwrap();
            assert!(images(s.document()).next().is_none());
            assert!(!s.document().hierarchy().hidden.contains(&id));
            s.undo(s.revision(), actor()).unwrap();
            assert!(s.document().hierarchy().hidden.contains(&id));
            assert_eq!(read(s.document().get(id).unwrap()).unwrap(), image);
        }
    }
    #[test]
    fn invalid_files_transforms_and_checksums_are_refused() {
        assert!(Image::import(&b"bad"[..]).is_err());
        assert!(check_size([4096, 4096]).is_err());
        let mut image = Image::import(&encoded(ImageFormat::Png)[..]).unwrap();
        image.placement.width_mm = f64::NAN;
        assert!(image.rgba().is_err());
        image.placement.width_mm = 100.;
        image.hash = ContentHash::of(b"changed");
        assert!(image.rgba().is_err());
    }
}
