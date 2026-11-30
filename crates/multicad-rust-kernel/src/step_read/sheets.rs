//! Surface models beside solids: open sheets read as their own kind.
//!
//! A `SHELL_BASED_SURFACE_MODEL` holds shells that enclose nothing. Each of
//! its shells is read as one [`Sheet`], never promoted to a solid and never
//! dropped. Solid readers see a [`solid_view`] of the same file in which the
//! surface models, and only what they alone reach, are removed; the sheets
//! are read from the original text.
use super::ReadError;
use super::brep::{Admission, MAX_DECLARED_TOLERANCE_MM, Source, validate_pcurve_input_admitting};
use super::part21::{self, Entity, Value};
use crate::brep::{self, Boundary, Interrupt, Sheet, Solid};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

const SURFACE_MODEL: &str = "SHELL_BASED_SURFACE_MODEL";
const SOLIDS: [&str; 2] = ["MANIFOLD_SOLID_BREP", "BREP_WITH_VOIDS"];

/// Every solid and every sheet of a flat file, each in file order.
#[derive(Clone, Debug)]
pub struct Model {
    pub solids: Vec<Solid>,
    pub sheets: Vec<Sheet>,
}

/// True when `input` parses and holds a `SHELL_BASED_SURFACE_MODEL`.
pub fn has_surface_models(input: &str) -> bool {
    part21::parse(input).is_ok_and(|entities| {
        entities
            .values()
            .flatten()
            .any(|entity| entity.name == SURFACE_MODEL)
    })
}

fn has(entities: &BTreeMap<u32, Vec<Entity<'_>>>, id: u32, names: &[&str]) -> bool {
    entities
        .get(&id)
        .is_some_and(|parts| parts.iter().any(|part| names.contains(&part.name)))
}

fn references(value: &Value<'_>, out: &mut Vec<u32>) {
    match value {
        Value::Reference(id) => out.push(*id),
        Value::List(items) => items.iter().for_each(|item| references(item, out)),
        Value::Typed(entity) => entity.args.iter().for_each(|arg| references(arg, out)),
        _ => {}
    }
}

/// Every record reached from `roots`, the roots included.
fn reach(entities: &BTreeMap<u32, Vec<Entity<'_>>>, roots: &[u32]) -> BTreeSet<u32> {
    let mut reached = BTreeSet::new();
    let mut pending = roots.to_vec();
    while let Some(id) = pending.pop() {
        if !reached.insert(id) {
            continue;
        }
        for part in entities.get(&id).into_iter().flatten() {
            part.args
                .iter()
                .for_each(|arg| references(arg, &mut pending));
        }
    }
    reached
}

/// How a kept record refers to removed records.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    /// Not at all.
    None,
    /// Only as items of lists that keep at least one other item.
    Listed,
    /// As a whole argument, or as every item of a list: the record goes too.
    Whole,
}

fn use_of(parts: &[Entity<'_>], removed: &BTreeSet<u32>) -> Use {
    fn visit(value: &Value<'_>, removed: &BTreeSet<u32>, found: &mut Use) {
        match value {
            Value::Reference(id) if removed.contains(id) => *found = Use::Whole,
            Value::List(items) => {
                let gone = items
                    .iter()
                    .filter(|item| matches!(item, Value::Reference(id) if removed.contains(id)))
                    .count();
                if gone > 0 && gone == items.len() {
                    *found = Use::Whole;
                } else if gone > 0 && *found == Use::None {
                    *found = Use::Listed;
                }
                for item in items {
                    if !matches!(item, Value::Reference(_)) {
                        visit(item, removed, found);
                    }
                }
            }
            Value::Typed(entity) => {
                let mut refs = Vec::new();
                entity
                    .args
                    .iter()
                    .for_each(|arg| references(arg, &mut refs));
                if refs.iter().any(|id| removed.contains(id)) {
                    *found = Use::Whole;
                }
            }
            _ => {}
        }
    }
    let mut found = Use::None;
    for part in parts {
        for arg in &part.args {
            visit(arg, removed, &mut found);
            if found == Use::Whole {
                return found;
            }
        }
    }
    found
}

/// `record` without the references to `removed` and the comma that
/// separated each from its neighbour. Quoted strings are copied
/// unchanged, comments dropped; the record's own leading name is kept.
fn without(record: &str, removed: &BTreeSet<u32>) -> String {
    let bytes = record.as_bytes();
    let mut keep = vec![true; bytes.len()];
    let mut i = 0;
    let mut first = true;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\'' {
                        if bytes.get(i + 1) == Some(&b'\'') {
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
                i += 1;
            }
            // Comments carry no meaning; an edited record drops them so a
            // separator next to one is still found.
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let end = record[i + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |end| i + 4 + end);
                keep[i..end].iter_mut().for_each(|k| *k = false);
                i = end;
            }
            b'#' => {
                let start = i;
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                let own = std::mem::replace(&mut first, false);
                let id = record[start + 1..i].parse::<u32>().ok();
                if own || !id.is_some_and(|id| removed.contains(&id)) {
                    continue;
                }
                keep[start..i].iter_mut().for_each(|k| *k = false);
                // The following separator, else the preceding one.
                let mut after = i;
                while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                    after += 1;
                }
                if bytes.get(after) == Some(&b',') {
                    keep[i..=after].iter_mut().for_each(|k| *k = false);
                    i = after + 1;
                } else {
                    let mut before = start;
                    while before > 0
                        && (bytes[before - 1].is_ascii_whitespace() || !keep[before - 1])
                    {
                        before -= 1;
                    }
                    if before > 0 && bytes[before - 1] == b',' && keep[before - 1] {
                        keep[before - 1..start].iter_mut().for_each(|k| *k = false);
                    }
                }
            }
            _ => i += 1,
        }
    }
    bytes
        .iter()
        .zip(keep)
        .filter_map(|(&byte, keep)| keep.then_some(byte as char))
        .collect::<String>()
}

/// The file with its surface models removed, for the solid readers: each
/// surface model, every record that only surface models reach, and every
/// record that would refer to a removed one as a whole argument (such as
/// the styling of a sheet face) is left out; representation lists drop
/// their removed items. The input itself when it holds no surface model,
/// and `None` when it holds no solid.
pub fn solid_view(input: &str) -> Result<Option<Cow<'_, str>>, ReadError> {
    let entities = part21::parse(input)?;
    let models: Vec<u32> = entities
        .keys()
        .copied()
        .filter(|&id| has(&entities, id, &[SURFACE_MODEL]))
        .collect();
    let solids: Vec<u32> = entities
        .keys()
        .copied()
        .filter(|&id| has(&entities, id, &SOLIDS))
        .collect();
    if solids.is_empty() {
        return Ok(None);
    }
    if models.is_empty() {
        return Ok(Some(Cow::Borrowed(input)));
    }
    let kept = reach(&entities, &solids);
    let mut removed: BTreeSet<u32> = reach(&entities, &models)
        .into_iter()
        .filter(|id| !kept.contains(id))
        .collect();
    // A solid record reached from a surface model would be removed with
    // it; such a file mixes the two and is not split.
    if models.iter().any(|id| kept.contains(id)) {
        return Err(ReadError::Unsupported);
    }
    let mut edited = BTreeSet::new();
    loop {
        let mut grew = false;
        edited.clear();
        for (&id, parts) in &entities {
            if removed.contains(&id) {
                continue;
            }
            match use_of(parts, &removed) {
                Use::None => {}
                Use::Listed => {
                    edited.insert(id);
                }
                Use::Whole => {
                    // Solid topology never refers to a sheet-only record.
                    if kept.contains(&id) && parts.iter().any(|p| super::compound::topology(p.name))
                    {
                        return Err(ReadError::Invalid);
                    }
                    removed.insert(id);
                    grew = true;
                }
            }
        }
        if !grew {
            break;
        }
    }
    check(
        !solids.iter().any(|id| removed.contains(id)),
        ReadError::Invalid,
    )?;
    let spans = part21::record_spans(input)?;
    let mut view = String::with_capacity(input.len());
    let mut at = 0;
    // Spans are keyed by id, not position: rebuild in file order.
    let mut ordered: Vec<(usize, usize, u32)> =
        spans.iter().map(|(&id, &(s, e))| (s, e, id)).collect();
    ordered.sort_unstable();
    for (start, end, id) in ordered {
        let (drop, edit) = (removed.contains(&id), edited.contains(&id));
        if !drop && !edit {
            continue;
        }
        view.push_str(&input[at..start]);
        if edit {
            view.push_str(&without(&input[start..end], &removed));
        }
        at = end;
    }
    view.push_str(&input[at..]);
    // The view must parse and hold no surface model.
    let parsed = part21::parse(&view)?;
    check(
        !parsed.values().flatten().any(|e| e.name == SURFACE_MODEL),
        ReadError::Invalid,
    )?;
    Ok(Some(Cow::Owned(view)))
}

fn check(ok: bool, error: ReadError) -> Result<(), ReadError> {
    if ok { Ok(()) } else { Err(error) }
}

fn convert(error: ReadError) -> brep::Error {
    match error {
        ReadError::Invalid => brep::Error::Invalid,
        ReadError::Unsupported => brep::Error::Unsupported,
        ReadError::Limit => brep::Error::Limit,
    }
}

/// Construct every boundary at `tolerance`; on an invalid result widen to
/// the file's declared uncertainty exactly as solids are read: capped at
/// [`MAX_DECLARED_TOLERANCE_MM`] with vertices re-derived, and a file that
/// agrees only beyond the cap is unsupported.
fn construct<T>(
    input: &str,
    tolerance: f64,
    interrupt: Interrupt<'_>,
    build: &dyn Fn(Boundary, f64) -> brep::Result<T>,
    pick: &dyn Fn((Vec<Boundary>, Vec<Boundary>)) -> Vec<Boundary>,
) -> brep::Result<Vec<T>> {
    brep::checkpoint(interrupt)?;
    let source = Source::parse_model(input, tolerance).map_err(convert)?;
    check(!source.is_assembly(), ReadError::Unsupported).map_err(convert)?;
    let attempt = |source: &Source<'_>, rederive: Option<f64>| -> brep::Result<Vec<T>> {
        let boundaries = pick(source.model_boundaries().map_err(convert)?);
        boundaries
            .into_iter()
            .map(|boundary| {
                brep::checkpoint(interrupt)?;
                match rederive {
                    None => build(boundary, tolerance),
                    Some(wider) => {
                        let (boundary, _) = brep::vertex::rederive(&boundary, wider)?;
                        build(boundary, wider)
                    }
                }
            })
            .collect()
    };
    let strict = attempt(&source, None);
    let declared = source.declared_uncertainty();
    let Some(wider) = declared
        .map(|d| d.min(MAX_DECLARED_TOLERANCE_MM))
        .filter(|&w| w > tolerance)
    else {
        return strict;
    };
    if !matches!(strict, Err(brep::Error::Invalid)) {
        return strict;
    }
    let capped = Source::parse_model(input, wider).map_err(convert)?;
    let result = attempt(&capped, Some(wider));
    let declared = declared.unwrap_or(wider);
    if !matches!(result, Err(brep::Error::Invalid)) || declared <= wider {
        return result;
    }
    let own = Source::parse_model(input, declared).map_err(convert)?;
    match attempt(&own, Some(declared)) {
        Ok(_) => Err(brep::Error::Unsupported),
        Err(error) => Err(error),
    }
}

/// Prove the trims of every edge, sheets' included, before reading.
fn verify_trims(input: &str, tolerance: f64, interrupt: Interrupt<'_>) -> brep::Result<()> {
    validate_pcurve_input_admitting(input, tolerance, interrupt, Admission::Model)
        .map(|_| ())
        .map_err(|e| {
            if e.cancelled {
                brep::Error::Cancelled
            } else {
                convert(e.kind)
            }
        })
}

/// Read, validate and integrate every sheet of a flat file: each shell of
/// each surface model, in file order. A file with product structure is
/// refused; solids beside the sheets are read but not returned.
pub fn read_sheets(
    input: &str,
    tolerance: f64,
    interrupt: Interrupt<'_>,
) -> brep::Result<Vec<Sheet>> {
    verify_trims(input, tolerance, interrupt)?;
    construct(
        input,
        tolerance,
        interrupt,
        &|boundary, tol| Sheet::new(boundary, tol, interrupt),
        &|(_, sheets)| sheets,
    )
}

/// Read every retained solid and every sheet of a flat file. Solids are
/// built by the generic retained provider only; family recognition belongs
/// to the callers that rebuild solids from [`solid_view`].
pub fn read_model(input: &str, tolerance: f64, interrupt: Interrupt<'_>) -> brep::Result<Model> {
    verify_trims(input, tolerance, interrupt)?;
    let sheets = construct(
        input,
        tolerance,
        interrupt,
        &|boundary, tol| Sheet::new(boundary, tol, interrupt),
        &|(_, sheets)| sheets,
    )?;
    let solids = construct(
        input,
        tolerance,
        interrupt,
        &|boundary, tol| Solid::new(boundary, tol, interrupt),
        &|(solids, _)| solids,
    )?;
    Ok(Model { solids, sheets })
}

/// Verify that `source` holds exactly the `expected` sheets, in order: the
/// same counts of faces, edges and vertices, the same vertex positions and
/// face areas within `tolerance`, and the same total area within the two
/// quadrature bounds. Returns the total area read back.
pub fn verify_sheets(source: &str, expected: &[&Sheet], tolerance: f64) -> brep::Result<f64> {
    let sheets = read_sheets(source, tolerance, None)?;
    let invalid = brep::Error::Invalid;
    brep::ensure(sheets.len() == expected.len(), invalid)?;
    let mut area = 0.;
    for (read, expected) in sheets.iter().zip(expected) {
        let (a, b) = (read.boundary(), expected.boundary());
        brep::ensure(
            a.faces.len() == b.faces.len()
                && a.edges.len() == b.edges.len()
                && a.vertices.len() == b.vertices.len(),
            invalid,
        )?;
        let sorted = |points: &[brep::Point]| {
            let mut points = points.to_vec();
            points.sort_by(|p, q| p.partial_cmp(q).unwrap_or(std::cmp::Ordering::Equal));
            points
        };
        let close = |x: f64, y: f64, scale: f64| (x - y).abs() <= tolerance * scale.max(1.);
        let (pa, pb) = (sorted(&a.vertices), sorted(&b.vertices));
        brep::ensure(
            pa.iter()
                .zip(&pb)
                .all(|(p, q)| (0..3).all(|i| close(p[i], q[i], 1.))),
            invalid,
        )?;
        let areas = |sheet: &Sheet| {
            let mut areas: Vec<f64> = sheet.faces().iter().map(|face| face.area_mm2).collect();
            areas.sort_by(f64::total_cmp);
            areas
        };
        brep::ensure(
            areas(read)
                .iter()
                .zip(areas(expected))
                .all(|(&x, y)| close(x, y, y)),
            invalid,
        )?;
        let bound = read.area_error_mm2() + expected.area_error_mm2() + tolerance * read.area_mm2();
        brep::ensure(
            (read.area_mm2() - expected.area_mm2()).abs() <= bound,
            invalid,
        )?;
        area += read.area_mm2();
    }
    Ok(area)
}

#[cfg(test)]
mod tests;
