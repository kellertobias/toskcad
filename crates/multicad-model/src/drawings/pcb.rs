//! Make nominal footprint dimensions explicit when checking clearances.
//! Resolve the material part, not just the occurrence selected on the page.
//! Components clipped away by a section or hidden by a filter have no vectors.
use super::*;
use multicad_core::model::imports;

pub(super) fn warnings(
    document: &Document,
    vectors: &[DrawingVector],
    warnings: &mut Vec<String>,
) -> Result<(), ModelError> {
    if imports::components(document).next().is_none() {
        return Ok(());
    }
    let parts: BTreeSet<_> = vectors.iter().map(|v| v.material_part).collect();
    let mut nominal = Vec::new();
    let mut removed = Vec::new();
    for id in parts {
        if let Some(component) =
            imports::component_for_part(document, id).map_err(|e| error(Some(id), e))?
        {
            let fp = component.footprint;
            let name = if fp.reference.is_empty() {
                fp.library
            } else {
                fp.reference
            };
            if component.missing {
                removed.push(name);
            } else if component.model.is_none() {
                nominal.push(name);
            }
        }
    }
    for (mut names, message) in [
        (
            nominal,
            "KiCad footprint envelopes have approximate dimensions. Verify clearances with STEP models",
        ),
        (
            removed,
            "These KiCad components were removed from the source board",
        ),
    ] {
        if names.is_empty() {
            continue;
        }
        names.sort();
        if names.len() > 4 {
            let more = names.len() - 4;
            names.truncate(4);
            names.push(format!("+{more}"));
        }
        warnings.push(format!("{message} ({})", names.join(", ")));
    }
    Ok(())
}
