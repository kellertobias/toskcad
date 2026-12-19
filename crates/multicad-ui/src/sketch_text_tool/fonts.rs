//! Discover local outlines off the render thread. A project can select an
//! exact face from this catalog, never supply a filename.
use super::{TextFont, TextStyle, egui};
use multicad_core::constraint_sketch::text::{SystemFont, system_font_faces};
use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};

struct Installed {
    name: String,
    index: u32,
    file: PathBuf,
    digest: [u8; 32],
}

fn read(path: &Path) -> Option<Vec<u8>> {
    let meta = path.metadata().ok()?;
    if !meta.is_file() || meta.len() > 64 * 1024 * 1024 {
        return None;
    }
    std::fs::read(path).ok()
}
fn scan(root: &Path, depth: usize, out: &mut Vec<Installed>) {
    let Ok(items) = std::fs::read_dir(root) else {
        return;
    };
    for entry in items.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let file = entry.path();
        if kind.is_dir() && depth > 0 {
            scan(&file, depth - 1, out);
        }
        if kind.is_file()
            && file
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| {
                    matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "ttf" | "ttc" | "otf" | "otc"
                    )
                })
            && let Some(data) = read(&file)
        {
            let faces = system_font_faces(&data);
            if faces.is_empty() {
                continue;
            }
            let digest = SystemFont::fingerprint(&data);
            out.extend(faces.into_iter().map(|(index, name)| Installed {
                name,
                index,
                file: file.clone(),
                digest,
            }));
        }
    }
}
fn discover() -> Vec<Installed> {
    let mut list = vec![];
    #[cfg(target_os = "macos")]
    let roots = [
        Some(PathBuf::from("/System/Library/Fonts")),
        Some(PathBuf::from("/Library/Fonts")),
        folder("HOME", "Library/Fonts"),
    ];
    #[cfg(windows)]
    let roots = [
        folder("WINDIR", "Fonts"),
        folder("LOCALAPPDATA", "Microsoft/Windows/Fonts"),
    ];
    #[cfg(not(any(windows, target_os = "macos")))]
    let roots = [
        Some(PathBuf::from("/usr/share/fonts")),
        Some(PathBuf::from("/usr/local/share/fonts")),
        folder("HOME", ".fonts"),
        folder("XDG_DATA_HOME", "fonts").or_else(|| folder("HOME", ".local/share/fonts")),
    ];
    for root in roots.into_iter().flatten() {
        scan(&root, 6, &mut list);
    }
    list.sort_by_cached_key(|f| (f.name.to_lowercase(), f.file.clone(), f.index));
    list
}
fn folder(var: &str, path: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(|p| PathBuf::from(p).join(path))
}
fn catalog(ctx: &egui::Context) -> Option<&'static [Installed]> {
    static DATA: OnceLock<Vec<Installed>> = OnceLock::new();
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new()
            .name("sketch fonts".into())
            .spawn(move || {
                let _ = DATA.set(discover());
                ctx.request_repaint();
            });
    });
    DATA.get().map(Vec::as_slice)
}
pub(super) type Lookup = ([u8; 32], u32, String);
pub(super) fn picker(
    ui: &mut egui::Ui,
    draft: &mut TextStyle,
    last: &mut Option<Lookup>,
) -> Result<(), String> {
    let list = catalog(ui.ctx());
    let mut choice = None;
    ui.label(crate::localization::text("Font"));
    crate::controls::inspector_combo(ui, "sketch-text-font")
        .selected_text(draft.font_name())
        .show_ui(ui, |ui| {
            for face in TextFont::ALL {
                if ui
                    .selectable_label(
                        draft.system_font.is_none() && draft.font == face,
                        face.label(),
                    )
                    .clicked()
                {
                    draft.system_font = None;
                    draft.font = face;
                }
            }
            ui.separator();
            if let Some(list) = list {
                for face in list {
                    if ui
                        .selectable_label(
                            draft.system_font.as_ref().is_some_and(|s| {
                                s.digest() == face.digest && s.index() == face.index
                            }),
                            &face.name,
                        )
                        .clicked()
                    {
                        choice = Some(face);
                    }
                }
            } else {
                ui.spinner();
            }
        });
    if let Some(face) = choice {
        *last = None;
        let data = read(&face.file).ok_or("Font file unavailable")?;
        let font =
            SystemFont::from_bytes(&data, face.index, &draft.text).map_err(|e| e.to_string())?;
        draft.system_font = Some(Box::new(font));
    } else if let Some(stored) = &draft.system_font
        && !stored.covers(&draft.text)
        && let Some(list) = list
    {
        let key = (stored.digest(), stored.index(), draft.text.clone());
        if last.as_ref() == Some(&key) {
            return Ok(());
        }
        *last = Some(key);
        for face in list
            .iter()
            .filter(|f| f.digest == stored.digest() && f.index == stored.index())
        {
            if let Some(data) = read(&face.file)
                && stored.matches(&data)
            {
                let font = SystemFont::from_bytes(&data, face.index, &draft.text)
                    .map_err(|e| e.to_string())?;
                draft.system_font = Some(Box::new(font));
                break;
            }
        }
    } else {
        *last = None;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    #[test]
    fn font_catalog_uses_the_file_and_face_that_were_listed() {
        let mut list = vec![];
        super::scan(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../multicad-core/fonts")
                .as_path(),
            0,
            &mut list,
        );
        let face = list.iter().find(|f| f.name.contains("Cantarell")).unwrap();
        let data = super::read(&face.file).unwrap();
        assert_eq!(
            super::SystemFont::from_bytes(&data, face.index, "CAD")
                .unwrap()
                .name(),
            face.name
        );
    }
    #[test]
    #[ignore = "manual installed font check depends on local system fonts"]
    fn installed_fonts_on_host() {
        let list = super::discover();
        let mut usable = 0;
        for face in &list {
            if let Some(data) = super::read(&face.file)
                && let Ok(font) = super::SystemFont::from_bytes(&data, face.index, "CAD 12")
            {
                assert_eq!(font.name(), face.name);
                usable += 1;
            }
        }
        eprintln!("{usable} out of {} local faces can draw CAD 12", list.len());
        assert!(usable > 0);
    }
}
