//! Local editor locations and workspaces never come from the project file.
//! A link records the last applied source hash. Never overwrite an editor buffer.
use super::{ContentHash, EntityId, Language, egui, text};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
};

const CONFIG: &str = r#"{
  "compilerOptions": {
    "target": "ES2020", "lib": ["ES2020"], "types": [],
    "strict": true, "noImplicitAny": false, "noEmit": true,
    "allowJs": true, "checkJs": true
  },
  "include": ["toskcad.d.ts", "generator.ts", "generator.js"]
}"#;

fn installed(path: &Path) -> bool {
    path.is_absolute()
        && (path.is_file()
            || (cfg!(target_os = "macos")
                && path.extension().is_some_and(|s| s == "app")
                && path.is_dir()))
}
fn editors() -> Vec<PathBuf> {
    let mut found = vec![];
    if cfg!(target_os = "macos") {
        let mut dirs = vec![PathBuf::from("/Applications")];
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join("Applications"));
        }
        for dir in dirs {
            for app in [
                "Visual Studio Code.app",
                "Zed.app",
                "Cursor.app",
                "Sublime Text.app",
                "VSCodium.app",
            ] {
                found.push(dir.join(app));
            }
        }
    }
    if cfg!(windows) {
        for dir in ["LOCALAPPDATA", "ProgramFiles", "ProgramFiles(x86)"]
            .into_iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
        {
            for base in [dir.join("Programs"), dir] {
                for exe in [
                    "Microsoft VS Code/Code.exe",
                    "Cursor/Cursor.exe",
                    "Zed/Zed.exe",
                    "Sublime Text/sublime_text.exe",
                    "Notepad++/notepad++.exe",
                ] {
                    found.push(base.join(exe));
                }
            }
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            for bin in ["code", "codium", "zed", "cursor", "subl", "kate", "gedit"] {
                found.push(dir.join(if cfg!(windows) {
                    format!("{bin}.exe")
                } else {
                    bin.into()
                }));
            }
        }
    }
    found.retain(|p| installed(p));
    found.dedup();
    found
}

fn write_setting(path: &Path, value: &str) -> std::io::Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    file.write_all(value.as_bytes())?;
    file.persist(path)?;
    Ok(())
}

pub(super) struct External {
    home: PathBuf,
    project: EntityId,
    choices: Vec<PathBuf>,
    editor: String,
    workspace: Option<EntityId>,
    base: String,
    broken: bool,
    choose: bool,
    pub(super) browse: bool,
}
impl External {
    pub fn new(home: PathBuf, project: EntityId) -> Self {
        let choices = editors();
        let saved = fs::read_to_string(home.join("editor.txt"))
            .ok()
            .map(PathBuf::from)
            .filter(|p| installed(p));
        let editor = saved
            .as_ref()
            .or(choices.first())
            .map_or_else(String::new, |p| p.display().to_string());
        Self {
            home,
            project,
            choices,
            browse: false,
            choose: editor.is_empty(),
            editor,
            workspace: None,
            base: String::new(),
            broken: false,
        }
    }
    fn link(&self, id: EntityId) -> PathBuf {
        self.home.join(format!("{}-{id}.link", self.project))
    }
    pub fn attach(&mut self, id: Option<EntityId>, source: &str) {
        self.workspace = None;
        self.broken = false;
        self.base = ContentHash::of(source.as_bytes()).to_string();
        let Some(id) = id else { return };
        match fs::read_to_string(self.link(id)) {
            Ok(data) => {
                if let Some((dir, hash)) = data.split_once('\n')
                    && let Ok(uuid) = EntityId::parse(dir)
                {
                    self.workspace = Some(uuid);
                    self.base = hash.into();
                } else {
                    self.broken = true;
                }
            }
            Err(e) => self.broken = e.kind() != std::io::ErrorKind::NotFound,
        }
    }
    pub fn linked(&self) -> bool {
        self.workspace.is_some() || self.broken
    }
    pub fn save_link(&self, id: EntityId, source: &str) -> Result<(), String> {
        if let Some(dir) = self.workspace {
            write_setting(
                &self.link(id),
                &format!("{dir}\n{}", ContentHash::of(source.as_bytes())),
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
    fn path(&self, language: Language) -> Option<PathBuf> {
        self.workspace
            .map(|id| self.home.join(id.to_string()).join(language.file()))
    }
    pub fn read(&self, language: Language, current: &str) -> Result<String, String> {
        if self.broken {
            return Err(text("Invalid editor link. Disconnect it to use the project copy.").into());
        }
        let Some(path) = self.path(language) else {
            return Ok(current.into());
        };
        let mut disk = String::new();
        let missing = |e: std::io::Error| format!("{} · {e}", path.display());
        let meta = fs::symlink_metadata(&path).map_err(missing)?;
        if !meta.is_file() || meta.len() > multicad_script::MAX_SOURCE as u64 {
            return Err(text("Choose a regular script file up to 32 KiB.").into());
        }
        fs::File::open(&path)
            .map_err(missing)?
            .take(multicad_script::MAX_SOURCE as u64 + 1)
            .read_to_string(&mut disk)
            .map_err(missing)?;
        if disk.len() > multicad_script::MAX_SOURCE {
            return Err(text("Script exceeds 32 KiB.").into());
        }
        if current != disk && ContentHash::of(current.as_bytes()).to_string() != self.base {
            return Err(text("Project and editor sources differ. Reconcile them or disconnect to keep the project copy.").into());
        }
        Ok(disk)
    }
    pub fn read_for_run(&mut self, language: Language, current: &str) -> Result<String, String> {
        let disk = self.read(language, current)?;
        self.base = ContentHash::of(disk.as_bytes()).to_string();
        Ok(disk)
    }
    fn create(&mut self, language: Language, code: &str) -> Result<(), String> {
        let id = EntityId::new();
        let dir = self.home.join(id.to_string());
        fs::create_dir_all(&self.home).map_err(|e| e.to_string())?;
        fs::create_dir(&dir).map_err(|e| e.to_string())?;
        for (file, data) in [
            (language.file(), code),
            ("toskcad.d.ts", multicad_script::DECLARATIONS),
            ("tsconfig.json", CONFIG),
        ] {
            fs::File::create_new(dir.join(file))
                .and_then(|mut f| f.write_all(data.as_bytes()))
                .map_err(|e| e.to_string())?;
        }
        self.workspace = Some(id);
        self.base = ContentHash::of(code.as_bytes()).to_string();
        Ok(())
    }
    fn open(&mut self, id: Option<EntityId>, language: Language, code: &str) -> Result<(), String> {
        let editor = PathBuf::from(self.editor.trim());
        if !installed(&editor) {
            self.choose = true;
            return Err(text("Choose an installed editor or enter its full path.").into());
        }
        if !self.linked() {
            self.create(language, code)?;
            if let Some(id) = id {
                self.save_link(id, code)?;
            }
        }
        let source = self.path(language).ok_or("Missing editor workspace")?;
        if !source.is_file() {
            return Err(format!("Missing script file: {}", source.display()));
        }
        let mut cmd = if cfg!(target_os = "macos") && editor.extension().is_some_and(|e| e == "app")
        {
            let mut c = Command::new("/usr/bin/open");
            c.args(["-g", "-a"]).arg(&editor);
            c
        } else {
            Command::new(&editor)
        };
        let mut child = cmd
            .arg(source.parent().unwrap())
            .arg(source)
            .spawn()
            .map_err(|e| e.to_string())?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        self.choose = false;
        write_setting(&self.home.join("editor.txt"), self.editor.trim()).map_err(|e| e.to_string())
    }
    pub fn select_editor(&mut self, path: &Path) -> Result<(), String> {
        if !installed(path) {
            return Err(text("Choose an installed editor or enter its full path.").into());
        }
        self.editor = path.display().to_string();
        Ok(())
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        id: Option<EntityId>,
        language: Language,
        code: &str,
    ) -> Result<bool, String> {
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            if ui.button(text("Choose editor")).clicked() {
                self.choose = !self.choose;
            }
            if ui.button(text("Open in editor")).clicked() {
                self.open(id, language, code)?;
                changed = true;
            }
            Ok::<(), String>(())
        })
        .inner?;
        if self.choose {
            self.browse |= ui.button(text("Browse…")).clicked();
            for path in &self.choices {
                let name = path.file_stem().unwrap_or_default().to_string_lossy();
                ui.selectable_value(&mut self.editor, path.display().to_string(), name.as_ref())
                    .on_hover_text(path.display().to_string());
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.editor)
                    .desired_width(f32::INFINITY)
                    .hint_text(text("Full editor path")),
            );
        }
        if self.linked() {
            ui.small(text(
                "Save in the editor before running. Run script reads the saved file.",
            ));
            if let Some(path) = self.path(language) {
                ui.horizontal(|ui| {
                    if ui.small_button(text("Copy path")).clicked() {
                        ui.ctx().copy_text(path.display().to_string());
                    }
                    ui.label(egui::RichText::new(path.display().to_string()).small());
                });
            }
            if ui
                .button(text("Disconnect editor and keep current source"))
                .clicked()
            {
                if let Some(id) = id
                    && let Err(e) = fs::remove_file(self.link(id))
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    return Err(e.to_string());
                }
                self.workspace = None;
                self.broken = false;
                changed = true;
            }
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn generator_workspace_reads_each_save_and_protects_conflicting_copies() {
        let dir = tempfile::tempdir().unwrap();
        let doc = EntityId::new();
        for lang in [Language::TypeScript, Language::JavaScript] {
            let mut workspace = External::new(dir.path().into(), doc);
            let id = EntityId::new();
            workspace.create(lang, "original").unwrap();
            workspace.save_link(id, "original").unwrap();
            let path = workspace.path(lang).unwrap();
            let root = path.parent().unwrap();
            assert_eq!(
                fs::read_to_string(root.join("toskcad.d.ts")).unwrap(),
                multicad_script::DECLARATIONS
            );
            let config: serde_json::Value =
                serde_json::from_str(&fs::read_to_string(root.join("tsconfig.json")).unwrap())
                    .unwrap();
            assert!(
                config["include"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| v == lang.file())
            );
            assert_eq!(config["compilerOptions"]["noImplicitAny"], false);
            fs::write(&path, "editor").unwrap();
            let mut reopened = External::new(dir.path().into(), doc);
            reopened.attach(Some(id), "original");
            assert!(reopened.read_for_run(lang, "changed project").is_err());
            assert_eq!(reopened.read_for_run(lang, "original").unwrap(), "editor");
            fs::write(&path, "next").unwrap();
            assert_eq!(reopened.read_for_run(lang, "editor").unwrap(), "next");
            fs::remove_file(&path).unwrap();
            assert!(reopened.read_for_run(lang, "next").is_err());
        }
    }
}
