//! Versioned settings for both the local profile and portable JSON files.
use super::{
    DEFAULT_SCALE_STEP_PERCENT, LanguagePreference, LengthUnit, Mode, Preferences,
    WorkbenchPreference,
};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{Read, Write},
    path::Path,
};
pub const MAX_BYTES: usize = 64 * 1024;
const APPLICATION: &str = "toskcad.preferences";
const VERSION: u64 = 1;

pub fn invalid(message: impl std::fmt::Display) -> String {
    format!("Preferences file: {message}")
}
fn fields(value: &Value, expected: &[&str]) -> Result<(), String> {
    let object = value
        .as_object()
        .ok_or_else(|| invalid("expected an object"))?;
    if object.len() != expected.len() || expected.iter().any(|key| !object.contains_key(*key)) {
        return Err(invalid("unknown or missing fields"));
    }
    Ok(())
}
pub fn decode(bytes: &[u8]) -> Result<Preferences, String> {
    if bytes.len() > MAX_BYTES {
        return Err(invalid("file exceeds 64 KiB"));
    }
    let value: Value = serde_json::from_slice(bytes).map_err(invalid)?;
    let mut expected = vec![
        "application",
        "version",
        "length_unit",
        "workbenches",
        "title_logo",
    ];
    if value.get("ui_scale_percent").is_some() {
        expected.push("ui_scale_percent");
    }
    if value.get("scale_step_percent").is_some() {
        expected.push("scale_step_percent");
    }
    if value.get("language").is_some() {
        expected.push("language");
    }
    if value.get("drawing_blueprint").is_some() {
        expected.push("drawing_blueprint");
    }
    if value.get("hide_model_start_guide").is_some() {
        expected.push("hide_model_start_guide");
    }
    fields(&value, &expected)?;
    if !matches!(
        value["application"].as_str(),
        Some(APPLICATION | "multicad.preferences")
    ) || value["version"].as_u64() != Some(VERSION)
    {
        return Err(invalid("foreign application or unsupported version"));
    }
    let length_unit = value["length_unit"]
        .as_str()
        .and_then(LengthUnit::from_symbol)
        .ok_or_else(|| invalid("length unit must be \"mm\" or \"in\""))?;
    let modes = value["workbenches"]
        .as_object()
        .ok_or_else(|| invalid("workbenches must be an object"))?;
    let mut workbenches = BTreeMap::new();
    for (name, entries) in modes {
        let mode = Mode::from_stored_name(name)
            .ok_or_else(|| invalid(format!("unknown mode {name:?}")))?;
        let entries = entries
            .as_array()
            .ok_or_else(|| invalid("workbench list must be an array"))?;
        let mut list = Vec::with_capacity(entries.len());
        for entry in entries {
            fields(entry, &["title", "visible"])?;
            list.push(WorkbenchPreference {
                title: entry["title"]
                    .as_str()
                    .ok_or_else(|| invalid("workbench title must be a string"))?
                    .into(),
                visible: entry["visible"]
                    .as_bool()
                    .ok_or_else(|| invalid("workbench visibility must be a boolean"))?,
            });
        }
        if workbenches.insert(mode, list).is_some() {
            return Err(invalid("duplicate workbench mode"));
        }
    }
    let title_logo = value["title_logo"]
        .as_bool()
        .ok_or_else(|| invalid("title_logo must be a boolean"))?;
    let scale_step_percent = match value.get("scale_step_percent") {
        Some(percent) => percent
            .as_u64()
            .and_then(|percent| u8::try_from(percent).ok())
            .ok_or_else(|| invalid("scale_step_percent must be a whole percentage"))?,
        None => DEFAULT_SCALE_STEP_PERCENT,
    };
    let language = match value.get("language") {
        Some(value) => value
            .as_str()
            .and_then(LanguagePreference::from_stored_name)
            .ok_or_else(|| invalid("language must be \"system\", \"de\" or \"en\""))?,
        None => LanguagePreference::System,
    };
    let preferences = Preferences {
        language,
        title_logo,
        drawing_blueprint: value
            .get("drawing_blueprint")
            .map(|v| {
                v.as_bool()
                    .ok_or_else(|| invalid("drawing_blueprint must be a boolean"))
            })
            .transpose()?
            .unwrap_or(false),
        hide_model_start_guide: match value.get("hide_model_start_guide") {
            Some(value) => value
                .as_bool()
                .ok_or_else(|| invalid("hide_model_start_guide must be a boolean"))?,
            None => false,
        },
        length_unit,
        ui_scale_percent: match value.get("ui_scale_percent") {
            Some(percent) => percent
                .as_u64()
                .and_then(|n| u8::try_from(n).ok())
                .ok_or_else(|| invalid("ui_scale_percent must be a whole percentage"))?,
            None => 100,
        },
        scale_step_percent,
        workbenches,
    };
    preferences.validate().map_err(invalid)?;
    Ok(preferences)
}
pub fn encode(preferences: &Preferences) -> Result<Vec<u8>, String> {
    preferences.validate().map_err(invalid)?;
    let mut modes = Map::new();
    for (mode, entries) in &preferences.workbenches {
        modes.insert(
            mode.title().into(),
            entries
                .iter()
                .map(|e| json!({"title": e.title, "visible": e.visible}))
                .collect(),
        );
    }
    let mut value = json!({
        "application": APPLICATION,
        "version": VERSION,
        "language": preferences.language.stored_name(),
        "length_unit": preferences.length_unit.symbol(),
        "workbenches": modes,
        "title_logo": preferences.title_logo,
        "scale_step_percent": preferences.scale_step_percent,
    });
    if preferences.ui_scale_percent != 100 {
        value["ui_scale_percent"] = preferences.ui_scale_percent.into();
    }
    if preferences.drawing_blueprint {
        value["drawing_blueprint"] = Value::Bool(true);
    }
    if preferences.hide_model_start_guide {
        value["hide_model_start_guide"] = Value::Bool(true);
    }
    let bytes = serde_json::to_vec_pretty(&value).map_err(invalid)?;
    if bytes.len() > MAX_BYTES {
        return Err(invalid("file exceeds 64 KiB"));
    }
    Ok(bytes)
}
// Portable files may be on read-only media. Never create a profile lock there.
pub fn read_preferences(path: &Path) -> Result<Preferences, String> {
    if !fs::symlink_metadata(path).map_err(invalid)?.is_file() {
        return Err(invalid("expected a regular file"));
    }
    let mut bytes = vec![];
    File::open(path)
        .map_err(invalid)?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(invalid)?;
    decode(&bytes)
}

pub(crate) fn export_preferences(path: &Path, preferences: &Preferences) -> Result<(), String> {
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
    {
        return Err(invalid("Choose a .json filename"));
    }
    write_preferences(path, preferences)
}

pub fn write_preferences(path: &Path, prefs: &Preferences) -> Result<(), String> {
    let bytes = encode(prefs)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(invalid)?;
    temporary.write_all(&bytes).map_err(invalid)?;
    temporary.flush().map_err(invalid)?;
    temporary.as_file().sync_all().map_err(invalid)?;
    temporary.persist(path).map_err(invalid)?;
    #[cfg(unix)]
    File::open(parent)
        .and_then(|directory| directory.sync_all())
        .map_err(|e| {
            invalid(format!(
                "saved, but directory durability could not be confirmed: {e}"
            ))
        })?;
    Ok(())
}
