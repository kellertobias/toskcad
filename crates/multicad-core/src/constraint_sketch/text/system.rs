//! Portable subset of an installed TrueType face. Filesystem discovery lives
//! in the UI. Documents cannot specify files to open.
use super::*;
use skrifa::{
    MetadataProvider,
    raw::{FileRef, TableProvider},
    string::StringId,
};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SystemFont {
    name: String,
    index: u32,
    digest: [u8; 32],
    cap_height: f64,
    line_pitch: f64,
    glyphs: BTreeMap<char, Glyph>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Glyph {
    pub(super) advance: f64,
    pub(super) contours: Vec<Vec<Span>>,
}

fn name(face: &skrifa::FontRef) -> Option<String> {
    // Only quadratic outlines and installable or editable embedding flags.
    face.glyf().ok()?;
    if !matches!(face.os2().ok()?.fs_type(), 0 | 8) {
        return None;
    }
    let name = face
        .localized_strings(StringId::FULL_NAME)
        .english_or_first()?
        .to_string();
    (valid_name(&name) && face.charmap().map('H').is_some()).then_some(name)
}
fn valid_name(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control)
}
pub fn system_font_faces(bytes: &[u8]) -> Vec<(u32, String)> {
    let Ok(file) = FileRef::new(bytes) else {
        return vec![];
    };
    file.fonts()
        .take(256)
        .enumerate()
        .filter_map(|(i, f)| {
            let face = f.ok()?;
            let label = name(&face)?;
            Font::from_file(face, None).ok()?;
            Some((i as u32, label))
        })
        .collect()
}
impl SystemFont {
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn index(&self) -> u32 {
        self.index
    }
    pub fn digest(&self) -> [u8; 32] {
        self.digest
    }
    pub fn fingerprint(bytes: &[u8]) -> [u8; 32] {
        Sha256::digest(bytes).into()
    }
    pub fn matches(&self, bytes: &[u8]) -> bool {
        self.digest == Self::fingerprint(bytes)
    }
    pub fn covers(&self, text: &str) -> bool {
        text.chars()
            .all(|c| c == '\n' || self.glyphs.contains_key(&c))
    }
    pub fn from_bytes(bytes: &[u8], index: u32, text: &str) -> Result<Self, DocumentError> {
        let face = skrifa::FontRef::from_index(bytes, index)
            .map_err(|_| invalid("Cannot read that installed font"))?;
        let name = name(&face).ok_or_else(|| {
            invalid("Choose a TrueType face that supports editable embedding and subsetting")
        })?;
        let font = Font::from_file(face, None)?;
        let mut glyphs = BTreeMap::new();
        if text.chars().count() > MAX_TEXT_CHARS {
            return Err(invalid("Shorten the text before choosing a font"));
        }
        for c in text.chars().filter(|c| *c != '\n') {
            if !supported_char(c) {
                return Err(invalid(format!("Unsupported text character {c:?}")));
            }
            if let std::collections::btree_map::Entry::Vacant(slot) = glyphs.entry(c) {
                slot.insert(Glyph {
                    advance: font.advance(c)?,
                    contours: font.glyph(c)?,
                });
            }
        }
        let stored = Self {
            name,
            index,
            digest: Self::fingerprint(bytes),
            cap_height: font.cap_height,
            line_pitch: font.line_pitch,
            glyphs,
        };
        stored.validate(text)?;
        Ok(stored)
    }
    pub(super) fn get(&self, c: char) -> Result<&Glyph, DocumentError> {
        self.glyphs.get(&c).ok_or_else(|| {
            invalid(format!(
                "Install the original {} for {c:?} or select another font",
                self.name
            ))
        })
    }
    pub(super) fn validate(&self, text: &str) -> Result<(), DocumentError> {
        let metric = |x: f64| (1.0..=1e6).contains(&x);
        if !valid_name(&self.name)
            || !metric(self.cap_height)
            || !metric(self.line_pitch)
            || self.glyphs.len() > MAX_TEXT_CHARS
        {
            return Err(invalid("Invalid saved font metrics"));
        }
        let mut count = 0;
        for (&c, g) in &self.glyphs {
            count += g.contours.len();
            if !supported_char(c)
                || !metric(g.advance)
                || g.contours.is_empty() != (c == ' ')
                || count > MAX_TEXT_CONTOURS
            {
                return Err(invalid(format!("Invalid or oversized outline for {c:?}")));
            }
            for spans in &g.contours {
                if spans.len() < 2
                    || spans.len() > (MAX_CONTOUR_POLES - 1) / 2
                    || spans[0].start != spans[spans.len() - 1].end
                    || spans.windows(2).any(|p| p[0].end != p[1].start)
                    || spans.iter().any(|s| {
                        s.start == s.end
                            || [s.start, s.control, s.end]
                                .into_iter()
                                .flatten()
                                .any(|v| !v.is_finite() || v.abs() > 1e6)
                    })
                {
                    return Err(invalid(format!("Unsupported or broken outline for {c:?}")));
                }
            }
        }
        let mut expanded = 0;
        for c in text.chars().filter(|c| *c != '\n') {
            expanded += self.get(c)?.contours.len();
            if expanded > MAX_TEXT_CONTOURS {
                return Err(invalid("Text exceeds the glyph contour budget"));
            }
        }
        Ok(())
    }
}
impl TextStyle {
    pub fn font_name(&self) -> &str {
        self.system_font
            .as_deref()
            .map_or_else(|| self.font.label(), SystemFont::name)
    }
    pub(super) fn face(&self) -> Result<Font<'_>, DocumentError> {
        match self.system_font.as_deref() {
            Some(data) => Ok(Font {
                face: Face::Saved(data),
                cap_height: data.cap_height,
                line_pitch: data.line_pitch,
            }),
            None => Font::load(self.font),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn subset_reopens_without_file_and_preserves_exact_outlines() {
        let mut t = SketchText {
            id: EntityId::new(),
            style: TextStyle::new("Hi\nA B", 4., [2., 3.]),
        };
        t.style.anchor = TextAnchor::Center;
        t.style.rotation_deg = 22.;
        t.style.alignment = TextAlignment::Right;
        let expected = t.contours().unwrap();
        let data = CANTARELL_REGULAR;
        assert!(!system_font_faces(data).is_empty());
        let installed = SystemFont::from_bytes(data, 0, &t.style.text).unwrap();
        assert!(installed.matches(data));
        assert!(!installed.matches(TextFont::HackRegular.data()));
        t.style.system_font = Some(Box::new(installed));
        let mut loaded: SketchText =
            serde_json::from_slice(&serde_json::to_vec(&t).unwrap()).unwrap();
        assert_eq!(loaded.contours().unwrap(), expected);
        loaded.style.text.push('Z');
        assert!(
            loaded
                .contours()
                .unwrap_err()
                .to_string()
                .contains("Install")
        );
        loaded.style.text.pop();
        loaded
            .style
            .system_font
            .as_mut()
            .unwrap()
            .glyphs
            .get_mut(&'H')
            .unwrap()
            .contours[0]
            .clear();
        assert!(loaded.contours().is_err());
        assert!(system_font_faces(b"bad font").is_empty());
    }
}
