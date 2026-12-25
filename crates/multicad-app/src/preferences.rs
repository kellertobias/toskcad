//! User-local application preferences file (CAD-187). It lives beside the
//! recent-project metadata, never inside a project, and is replaced
//! atomically under a persistent lock shared by every instance.
use multicad_ui::preferences::{
    PreferenceStore, Preferences,
    portable::{invalid, read_preferences, write_preferences},
};
use std::{
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
};

pub struct PreferenceFileStore {
    path: PathBuf,
}
impl Default for PreferenceFileStore {
    fn default() -> Self {
        let recovery = crate::files::ProjectStore::default().recovery_directory;
        Self::new(
            recovery
                .parent()
                .unwrap_or(&recovery)
                .join("preferences.json"),
        )
    }
}
impl PreferenceFileStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }
    fn parent(&self) -> &Path {
        self.path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
    }
    fn lock(&self) -> Result<File, String> {
        let name = self
            .path
            .file_name()
            .ok_or_else(|| invalid("choose a preferences filename"))?;
        fs::create_dir_all(self.parent()).map_err(invalid)?;
        let mut lock_name = std::ffi::OsString::from(".");
        lock_name.push(name);
        lock_name.push(".lock");
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.parent().join(lock_name))
            .map_err(invalid)?;
        lock.lock().map_err(invalid)?;
        Ok(lock)
    }
}
impl PreferenceStore for PreferenceFileStore {
    fn load(&mut self) -> Result<Option<Preferences>, String> {
        let metadata = match fs::symlink_metadata(&self.path) {
            Ok(metadata) => metadata,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(invalid(e)),
        };
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err(invalid("expected a regular file"));
        }
        let _lock = self.lock()?;
        read_preferences(&self.path).map(Some)
    }
    fn save(&mut self, preferences: &Preferences) -> Result<(), String> {
        let _lock = self.lock()?;
        write_preferences(&self.path, preferences)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_ui::preferences::portable::encode;
    use multicad_ui::{
        localization::LanguagePreference,
        preferences::{
            LengthUnit,
            portable::{MAX_BYTES, decode},
        },
        registry::{Mode, Registry},
    };
    use serde_json::Value;
    #[test]
    fn legacy_project_and_contextual_sketch_preferences_survive_the_navigation_revision() {
        let registry = Registry::default();
        let mut expected = Preferences::defaults(&registry);
        expected.set_visible(Mode::Sketch, "Edit", false).unwrap();
        let mut old: Value = serde_json::from_slice(&encode(&expected).unwrap()).unwrap();
        old.as_object_mut().unwrap().remove("scale_step_percent");
        old.as_object_mut().unwrap().remove("language");
        old.as_object_mut()
            .unwrap()
            .remove("hide_model_start_guide");
        let modes = old["workbenches"].as_object_mut().unwrap();
        let project = modes.remove("Project").unwrap();
        modes.insert("Parameters".into(), project);
        let mut loaded = decode(&serde_json::to_vec(&old).unwrap()).unwrap();
        loaded.normalize(&registry);
        assert_eq!(loaded, expected);
        assert!(
            !loaded.workbenches[&Mode::Sketch]
                .iter()
                .find(|entry| entry.title == "Edit")
                .unwrap()
                .visible
        );
        assert!(loaded.workbenches.contains_key(&Mode::Motion));
    }
    #[test]
    fn preferences_survive_restart_through_the_file_store() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("state/preferences.json");
        let registry = Registry::default();
        let mut store = PreferenceFileStore::new(path.clone());
        assert_eq!(store.load().unwrap(), None);
        let mut preferences = Preferences::defaults(&registry);
        preferences.language = LanguagePreference::German;
        preferences.length_unit = LengthUnit::Inch;
        preferences.ui_scale_percent = 75;
        preferences.scale_step_percent = 25;
        preferences.title_logo = false;
        preferences.hide_model_start_guide = true;
        preferences.drawing_blueprint = true;
        preferences.set_visible(Mode::Model, "Wood", false).unwrap();
        preferences
            .move_workbench(Mode::Model, "Mechanical", -2)
            .unwrap();
        store.save(&preferences).unwrap();
        // A new process reads exactly the saved preferences back.
        let mut restarted = PreferenceFileStore::new(path.clone());
        let mut loaded = restarted.load().unwrap().unwrap();
        loaded.normalize(&registry);
        assert_eq!(loaded, preferences);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"length_unit\": \"in\""), "{text}");
        assert!(text.contains("\"language\": \"de\""), "{text}");
        // Restore defaults overwrites the stored choice.
        let defaults = Preferences::defaults(&registry);
        restarted.save(&defaults).unwrap();
        assert!(
            !fs::read_to_string(&path)
                .unwrap()
                .contains("hide_model_start_guide")
        );
        assert_eq!(
            PreferenceFileStore::new(path).load().unwrap(),
            Some(defaults)
        );
    }
    #[test]
    fn read_only_transfer_to_a_second_profile_survives_restart() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("first/preferences.json");
        let target = root.path().join("second/preferences.json");
        let media = root.path().join("transfer");
        fs::create_dir(&media).unwrap();
        let file = media.join("settings.json");
        let registry = Registry::default();
        let mut prefs = Preferences::defaults(&registry);
        prefs.language = LanguagePreference::German;
        prefs.length_unit = LengthUnit::Inch;
        prefs.scale_step_percent = 12;
        prefs.move_workbench(Mode::Model, "Wood", 1).unwrap();
        prefs.set_visible(Mode::Sketch, "Edit", false).unwrap();
        PreferenceFileStore::new(source.clone())
            .save(&prefs)
            .unwrap();
        fs::copy(source, &file).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&media, fs::Permissions::from_mode(0o555)).unwrap();
        }
        let result = read_preferences(&file);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&media, fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(fs::read_dir(media).unwrap().count(), 1);
        let mut imported = result.unwrap();
        imported.normalize(&registry);
        PreferenceFileStore::new(target.clone())
            .save(&imported)
            .unwrap();
        assert_eq!(
            PreferenceFileStore::new(target).load().unwrap(),
            Some(prefs)
        );
    }

    #[test]
    fn foreign_corrupt_or_out_of_range_files_are_rejected() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("preferences.json");
        for bytes in [
            &b"not json"[..],
            br#"{"application":"toskcad.preferences","version":1,"length_unit":"mm","workbenches":{},"title_logo":true,"ui_scale_percent":49}"#,
            br#"{"application":"toskcad.preferences","version":1,"length_unit":"mm","workbenches":{},"title_logo":true,"ui_scale_percent":201}"#,
            br#"{"application":"toskcad.preferences","version":1,"length_unit":"mm","workbenches":{},"title_logo":true,"ui_scale_percent":75.5}"#,
            br#"{"application":"multicad.preferences","version":1,"length_unit":"mm","workbenches":{},"title_logo":true,"drawing_blueprint":"blue"}"#,
            br#"{"application":"other","version":1,"length_unit":"mm","workbenches":{},"title_logo":true}"#,
            br#"{"application":"multicad.preferences","version":2,"length_unit":"mm","workbenches":{},"title_logo":true}"#,
            br#"{"application":"multicad.preferences","version":1,"length_unit":"cm","workbenches":{},"title_logo":true}"#,
            br#"{"application":"multicad.preferences","version":1,"length_unit":"mm","workbenches":{"Woodshop":[]},"title_logo":true}"#,
            br#"{"application":"multicad.preferences","version":1,"length_unit":"mm","workbenches":{"Model":[{"title":"Wood"}]},"title_logo":true}"#,
            br#"{"application":"multicad.preferences","version":1,"length_unit":"mm","workbenches":{},"title_logo":true,"extra":1}"#,
            br#"{"application":"multicad.preferences","version":1,"length_unit":"mm","workbenches":{}}"#,
            br#"{"application":"multicad.preferences","version":1,"length_unit":"mm","workbenches":{},"title_logo":"no"}"#,
            br#"{"application":"multicad.preferences","version":1,"length_unit":"mm","workbenches":{},"title_logo":true,"scale_step_percent":0}"#,
            br#"{"application":"multicad.preferences","version":1,"length_unit":"mm","workbenches":{},"title_logo":true,"scale_step_percent":101}"#,
            br#"{"application":"multicad.preferences","version":1,"length_unit":"mm","workbenches":{},"title_logo":true,"scale_step_percent":1.5}"#,
        ] {
            fs::write(&path, bytes).unwrap();
            assert!(
                PreferenceFileStore::new(path.clone()).load().is_err(),
                "{}",
                String::from_utf8_lossy(bytes)
            );
        }
        fs::write(&path, vec![b' '; MAX_BYTES + 1]).unwrap();
        assert!(PreferenceFileStore::new(path).load().is_err());
    }
}
