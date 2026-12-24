use super::*;
use crate::document::{Document, DocumentError, EntityData, EntityId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticKind {
    Missing,
    WrongKind,
    DefinitionChanged,
    MaterialMismatch,
    UnsupportedLegacyHatch,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Diagnostic {
    pub owner: EntityId,
    pub target: EntityId,
    pub role: String,
    pub kind: DiagnosticKind,
    pub message: String,
}
fn problem(
    owner: EntityId,
    target: EntityId,
    role: &str,
    kind: DiagnosticKind,
    message: impl Into<String>,
) -> Diagnostic {
    Diagnostic {
        owner,
        target,
        role: role.into(),
        kind,
        message: message.into(),
    }
}
pub fn part_properties(
    document: &Document,
    part: EntityId,
) -> Result<Option<(EntityId, PartProperties)>, DocumentError> {
    for e in document.entities() {
        if let Some(LibraryDefinition::PartProperties(p)) = read(e)?
            && p.part == part
        {
            return Ok(Some((e.id, p)));
        }
    }
    Ok(None)
}
pub fn material_style(
    document: &Document,
    material: EntityId,
) -> Result<Option<(EntityId, MaterialStyle)>, DocumentError> {
    for e in document.entities() {
        if let Some(LibraryDefinition::MaterialStyle(p)) = read(e)?
            && p.material == material
        {
            return Ok(Some((e.id, p)));
        }
    }
    Ok(None)
}
pub fn stock_appearance(
    document: &Document,
    stock: EntityId,
) -> Result<Option<(EntityId, StockAppearance)>, DocumentError> {
    for entity in document.entities() {
        if let Some(LibraryDefinition::StockAppearance(appearance)) = read(entity)?
            && appearance.stock == stock
        {
            return Ok(Some((entity.id, appearance)));
        }
    }
    Ok(None)
}
fn matches_role(document: &Document, id: EntityId, role: &str) -> bool {
    let Some(e) = document.get(id) else {
        return false;
    };
    match role {
        "part" => matches!(e.data, EntityData::Part { .. }),
        "material" => matches!(e.data, EntityData::Material { .. }),
        _ => matches!(
            (role, read(e)),
            ("stock", Ok(Some(LibraryDefinition::Stock(_))))
                | ("appearance", Ok(Some(LibraryDefinition::Appearance(_))))
                | ("hatch", Ok(Some(LibraryDefinition::Hatch(_))))
        ),
    }
}
pub fn diagnostics(document: &Document) -> Result<Vec<Diagnostic>, DocumentError> {
    let mut output = Vec::new();
    for entity in document.entities() {
        let Some(def) = read(entity)? else { continue };
        for l in def.links() {
            if document.get(l.target).is_none() {
                output.push(problem(
                    entity.id,
                    l.target,
                    &l.role,
                    DiagnosticKind::Missing,
                    format!("Missing {} definition {}", l.role, l.target),
                ));
            } else if !matches_role(document, l.target, &l.role) {
                output.push(problem(
                    entity.id,
                    l.target,
                    &l.role,
                    DiagnosticKind::WrongKind,
                    format!("{} is not a {} definition", l.target, l.role),
                ));
            }
        }
        let refs = match &def {
            LibraryDefinition::MaterialStyle(s) => {
                vec![(&s.appearance, "appearance"), (&s.hatch, "hatch")]
            }
            LibraryDefinition::PartProperties(s) => vec![
                (&s.material, "material"),
                (&s.stock, "stock"),
                (&s.appearance, "appearance"),
                (&s.hatch, "hatch"),
            ],
            _ => vec![],
        };
        for (binding, role) in refs {
            if let Some(binding) = binding
                && let Some(target) = document.get(binding.id)
                && fingerprint(target)? != binding.content
            {
                output.push(problem(
                    entity.id,
                    binding.id,
                    role,
                    DiagnosticKind::DefinitionChanged,
                    format!(
                        "{} definition changed; review and reassign to acknowledge",
                        target.name
                    ),
                ));
            }
        }
        if let LibraryDefinition::PartProperties(p) = def
            && let Some(part) = document.get(p.part)
            && let EntityData::Part { material, .. } = &part.data
        {
            if p.material.as_ref().map(|r| r.id) != *material {
                output.push(problem(
                    entity.id,
                    p.part,
                    "material",
                    DiagnosticKind::MaterialMismatch,
                    "Part material changed outside its assignment; review the stock and overrides",
                ));
            }
            if let Some(stock) = p.stock
                && let Some(e) = document.get(stock.id)
                && let Some(LibraryDefinition::Stock(s)) = read(e)?
                && Some(s.material) != *material
            {
                output.push(problem(
                    entity.id,
                    stock.id,
                    "stock",
                    DiagnosticKind::MaterialMismatch,
                    "Stock belongs to a different manufacturing material",
                ));
            }
        }
    }
    for entity in document.entities() {
        if let EntityData::Material {
            section_hatch: Some(hatch),
            ..
        } = &entity.data
            && hatch.type_id != "materials.hatch.inline"
        {
            output.push(problem(
                entity.id,
                entity.id,
                "hatch",
                DiagnosticKind::UnsupportedLegacyHatch,
                format!(
                    "Material {} uses unsupported section hatch {}",
                    entity.name, hatch.type_id
                ),
            ));
        }
    }
    // Legacy Part.material references are also visible in this single report.
    for e in document.entities() {
        if let EntityData::Part {
            material: Some(id), ..
        } = &e.data
        {
            if document.get(*id).is_none() {
                output.push(problem(
                    e.id,
                    *id,
                    "material",
                    DiagnosticKind::Missing,
                    "Part material is missing",
                ));
            } else if !matches_role(document, *id, "material") {
                output.push(problem(
                    e.id,
                    *id,
                    "material",
                    DiagnosticKind::WrongKind,
                    "Part material has the wrong entity kind",
                ));
            }
        }
    }
    Ok(output)
}
#[derive(Clone, Debug, PartialEq)]
pub struct EffectiveProperties {
    pub material: Option<EntityId>,
    pub stock: Option<(EntityId, Stock)>,
    pub appearance: Appearance,
    /// Resolved section hatch including any explicit part override.
    pub hatch: Option<HatchStyle>,
    /// Optional fill of visible uncut faces, independent of the model appearance.
    pub drawing_surface: Option<HatchStyle>,
    pub diagnostics: Vec<Diagnostic>,
}
/// Broken explicit assignments return an error rather than falling through to an
/// unrelated default. Changed-content warnings retain the live linked definition.
pub fn resolve(document: &Document, part: EntityId) -> Result<EffectiveProperties, DocumentError> {
    Resolver::new(document)?.resolve(part)
}
/// Immutable per-document metadata index for batched scene and drawing publication.
/// Build once per source revision, then resolve each Part without whole-catalog scans.
pub struct Resolver<'a> {
    document: &'a Document,
    parts: BTreeMap<EntityId, (EntityId, PartProperties)>,
    styles: BTreeMap<EntityId, (EntityId, MaterialStyle)>,
    stock_materials: BTreeMap<EntityId, EntityId>,
    stock_patterns: BTreeMap<EntityId, StockPattern>,
    diagnostics: BTreeMap<EntityId, Vec<Diagnostic>>,
}
impl<'a> Resolver<'a> {
    pub fn new(document: &'a Document) -> Result<Self, DocumentError> {
        let mut parts = BTreeMap::new();
        let mut styles = BTreeMap::new();
        let mut stock_materials = BTreeMap::new();
        let mut stock_patterns = BTreeMap::new();
        for entity in document.entities() {
            match read(entity)? {
                Some(LibraryDefinition::PartProperties(p)) => {
                    parts.insert(p.part, (entity.id, p));
                }
                Some(LibraryDefinition::MaterialStyle(p)) => {
                    styles.insert(p.material, (entity.id, p));
                }
                Some(LibraryDefinition::Stock(p)) => {
                    stock_materials.insert(entity.id, p.material);
                }
                Some(LibraryDefinition::StockAppearance(p)) => {
                    stock_patterns.insert(p.stock, p.pattern);
                }
                _ => {}
            }
        }
        let mut by_owner: BTreeMap<EntityId, Vec<Diagnostic>> = BTreeMap::new();
        for diagnostic in diagnostics(document)? {
            by_owner
                .entry(diagnostic.owner)
                .or_default()
                .push(diagnostic);
        }
        Ok(Self {
            document,
            parts,
            styles,
            stock_materials,
            stock_patterns,
            diagnostics: by_owner,
        })
    }
    pub fn resolve(&self, part: EntityId) -> Result<EffectiveProperties, DocumentError> {
        let document = self.document;
        let e = document.get(part).ok_or(DocumentError::Missing(part))?;
        let EntityData::Part { material, .. } = &e.data else {
            return Err(DocumentError::Invalid(format!("{part} is not a Part")));
        };
        self.resolve_assignment(Some(part), *material, self.parts.get(&part).cloned())
    }
    /// An explicit Part finish takes precedence over generated face colors.
    pub fn has_part_appearance(&self, part: EntityId) -> bool {
        self.parts
            .get(&part)
            .is_some_and(|(_, props)| props.appearance.is_some())
    }
    pub fn stock_pattern(&self, stock: EntityId) -> StockPattern {
        self.stock_materials.get(&stock).map_or_else(
            || self.stock_patterns.get(&stock).copied().unwrap_or_default(),
            |&material| self.stock_pattern_for(stock, material),
        )
    }

    /// Resolve material appearance for a stock, including an editor's draft material assignment.
    pub fn stock_pattern_for(&self, stock: EntityId, material: EntityId) -> StockPattern {
        self.styles
            .get(&material)
            .and_then(|(_, style)| style.stock_pattern)
            .or_else(|| self.stock_patterns.get(&stock).copied())
            .unwrap_or_default()
    }

    pub fn has_saved_stock_appearances(&self, material: EntityId) -> bool {
        self.stock_patterns
            .keys()
            .any(|stock| self.stock_materials.get(stock) == Some(&material))
    }

    pub fn has_stock_patterns(&self) -> bool {
        self.stock_materials.iter().any(|(&stock, &material)| {
            self.stock_pattern_for(stock, material) != StockPattern::MaterialColor
        })
    }
    /// Resolve a material carried by an exact component, without inventing a
    /// temporary Part or inheriting unrelated Part stock/appearance overrides.
    pub fn resolve_material(
        &self,
        material: EntityId,
    ) -> Result<EffectiveProperties, DocumentError> {
        let source = self
            .document
            .get(material)
            .ok_or(DocumentError::Missing(material))?;
        if !matches!(source.data, EntityData::Material { .. }) {
            return Err(DocumentError::Invalid(format!(
                "{material} is not a Material"
            )));
        }
        self.resolve_assignment(None, Some(material), None)
    }
    fn resolve_assignment(
        &self,
        part: Option<EntityId>,
        material: Option<EntityId>,
        props: Option<(EntityId, PartProperties)>,
    ) -> Result<EffectiveProperties, DocumentError> {
        let document = self.document;
        let style = material.and_then(|m| self.styles.get(&m));
        let owners = [part, props.as_ref().map(|s| s.0), style.map(|s| s.0)];
        let part_hatch = props.as_ref().and_then(|(_, p)| p.hatch.as_ref());
        let cut = style.and_then(|(_, s)| s.drawing_cut.as_ref());
        let related: Vec<_> = owners
            .into_iter()
            .flatten()
            .flat_map(|id| self.diagnostics.get(&id).into_iter().flatten().cloned())
            .filter(|d| {
                let inherited = style.is_some_and(|v| v.0 == d.owner);
                let overridden = match d.role.as_str() {
                    "appearance" => props.as_ref().is_some_and(|(_, p)| p.appearance.is_some()),
                    "hatch" => part_hatch.is_some() || cut.is_some(),
                    _ => false,
                };
                !(inherited && overridden)
            })
            .collect();
        if let Some(d) = related
            .iter()
            .find(|d| d.kind != DiagnosticKind::DefinitionChanged)
        {
            return Err(DocumentError::Invalid(d.message.clone()));
        }
        let style = style.map(|(_, s)| s);
        // A part overrides even an authored section fill. The legacy inline
        // material hatch is used only when both style sources are absent.
        let linked_hatch = match (part_hatch, cut) {
            (None, None) => style.and_then(|s| s.hatch.as_ref()),
            _ => part_hatch,
        };
        let mut appearance = Appearance::default();
        let mut hatch = cut.cloned();
        if let Some(id) = material {
            let source = document.get(id).ok_or(DocumentError::Missing(id))?;
            if let EntityData::Material {
                color_rgba,
                section_hatch,
                ..
            } = &source.data
            {
                appearance.color_rgba = *color_rgba;
                if let Some(def) = section_hatch
                    && linked_hatch.is_none()
                    && hatch.is_none()
                {
                    if def.type_id == "materials.hatch.inline" && def.schema_version == 1 {
                        let value: HatchStyle = serde_json::from_value(def.data.clone())
                            .map_err(|e| DocumentError::Invalid(e.to_string()))?;
                        LibraryDefinition::Hatch(value.clone()).validate()?;
                        hatch = Some(value);
                    } else {
                        return Err(DocumentError::Invalid(format!(
                            "Material {id} uses unsupported legacy section hatch {}",
                            def.type_id
                        )));
                    }
                }
            }
        }
        let ar = props
            .as_ref()
            .and_then(|(_, p)| p.appearance.as_ref())
            .or_else(|| style.and_then(|p| p.appearance.as_ref()));
        if let Some(r) = ar
            && let Some(LibraryDefinition::Appearance(a)) =
                read(document.get(r.id).ok_or(DocumentError::Missing(r.id))?)?
        {
            appearance = a;
        }
        if let Some(r) = linked_hatch
            && let Some(LibraryDefinition::Hatch(h)) =
                read(document.get(r.id).ok_or(DocumentError::Missing(r.id))?)?
        {
            hatch = Some(h);
        }
        let stock = props
            .and_then(|(_, p)| p.stock)
            .map(|r| -> Result<_, DocumentError> {
                let Some(LibraryDefinition::Stock(s)) =
                    read(document.get(r.id).ok_or(DocumentError::Missing(r.id))?)?
                else {
                    return Err(DocumentError::Invalid("Invalid stock reference".into()));
                };
                Ok((r.id, s))
            })
            .transpose()?;
        Ok(EffectiveProperties {
            material,
            stock,
            appearance,
            hatch,
            drawing_surface: style.and_then(|s| s.drawing_surface.clone()),
            diagnostics: related,
        })
    }
}
