//! Presentation language. Callers must pass app-authored messages, never document data.
use std::{cell::Cell, collections::HashMap, sync::LazyLock};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    English,
    German,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LanguagePreference {
    #[default]
    System,
    German,
    English,
}

impl LanguagePreference {
    pub(crate) const ALL: [Self; 3] = [Self::System, Self::German, Self::English];

    pub fn from_stored_name(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|choice| choice.stored_name() == value)
    }

    pub fn stored_name(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::German => "de",
            Self::English => "en",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::System => text("System default"),
            Self::German => "Deutsch",
            Self::English => "English",
        }
    }

    pub fn resolve(self, system: Language) -> Language {
        match self {
            Self::System => system,
            Self::German => Language::German,
            Self::English => Language::English,
        }
    }
}

impl Language {
    pub fn tag(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::German => "de",
        }
    }

    pub fn from_system_tag(tag: &str) -> Self {
        let primary = tag.trim().split(['-', '_', '.', '@']).next();
        if primary.is_some_and(|primary| primary.eq_ignore_ascii_case("de")) {
            Self::German
        } else {
            Self::English
        }
    }

    pub fn system() -> Self {
        #[cfg(target_os = "macos")]
        return Self::from_system_tag(&crate::native_window::preferred_language());

        #[cfg(target_os = "windows")]
        return windows_language();

        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        ["LC_ALL", "LC_MESSAGES", "LANGUAGE", "LANG"]
            .into_iter()
            .filter_map(|name| std::env::var(name).ok())
            .find(|value| !value.trim().is_empty())
            .map_or(Self::English, |tag| {
                Self::from_system_tag(tag.split(':').next().unwrap_or(""))
            })
    }

    pub fn text(self, source: &str) -> &str {
        if self == Self::German {
            GERMAN.get(source).copied().unwrap_or(source)
        } else {
            source
        }
    }
}

// The Windows locale API is a no-argument query with no pointers or ownership transfer.
#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
fn windows_language() -> Language {
    let lang_id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
    if lang_id & 0x03ff == 0x07 {
        Language::German
    } else {
        Language::English
    }
}

static GERMAN: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    include_str!("localization/de.tsv")
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .collect()
});

thread_local! {
    static ACTIVE: Cell<Language> = const { Cell::new(Language::English) };
}

/// The UI scopes language to each application frame and command invocation.
pub(crate) struct Scope(Language);

pub(crate) fn enter(language: Language) -> Scope {
    Scope(ACTIVE.replace(language))
}

impl Drop for Scope {
    fn drop(&mut self) {
        ACTIVE.set(self.0);
    }
}

pub fn current() -> Language {
    ACTIVE.get()
}

pub fn text(source: &str) -> &str {
    current().text(source)
}

/// Localized app feedback at the presentation boundary. Raw errors can still
/// be used for diagnostics, command protocol results, or comparisons.
pub(crate) fn feedback(source: impl AsRef<str>) -> String {
    text(source.as_ref()).to_owned()
}

/// Both language variants use Rust's format checker and the same arguments.
macro_rules! localized_format {
    ($english:literal, $german:literal $($arguments:tt)*) => {
        if $crate::localization::current() == $crate::localization::Language::German {
            format!($german $($arguments)*)
        } else {
            format!($english $($arguments)*)
        }
    };
}
pub(crate) use localized_format;

/// Interpolate an app-authored message after looking up its template. Values
/// are copied unchanged, including names with braces or English tool names.
pub(crate) fn message(template: &str, values: &[(&str, &str)]) -> String {
    let mut remaining = text(template);
    let mut result = String::new();
    while let Some((before, after)) = remaining.split_once('{') {
        let Some((key, rest)) = after.split_once('}') else {
            break;
        };
        result.push_str(before);
        if let Some((_, value)) = values.iter().find(|(name, _)| *name == key) {
            result.push_str(value);
        } else {
            result.push('{');
            result.push_str(key);
            result.push('}');
        }
        remaining = rest;
    }
    result.push_str(remaining);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn german_covers_registered_tools_and_workbenches() {
        use crate::ribbon_ui::{Entry, groups};
        use std::collections::BTreeSet;

        let registry = crate::registry::Registry::default();
        let mut labels = BTreeSet::new();
        labels.extend(registry.tools.iter().map(|tool| tool.label));
        for workspace in &registry.workspaces {
            labels.insert(workspace.mode.title());
            for tab in &workspace.tabs {
                labels.insert(tab.title);
                for group in groups(workspace.mode, tab) {
                    labels.insert(group.label);
                    for entry in group.entries {
                        if let Entry::Menu { label, .. } = entry {
                            labels.insert(label);
                        }
                    }
                }
            }
        }
        let missing: Vec<_> = labels
            .into_iter()
            .filter(|key| !key.is_empty() && !GERMAN.contains_key(key))
            .collect();
        assert!(
            missing.is_empty(),
            "Missing catalog entries:\n{}",
            missing.join("\n")
        );
    }

    #[test]
    fn primary_system_language_and_explicit_overrides() {
        for tag in ["de", "de-AT", "de_DE.UTF-8", "DE_ch@euro"] {
            assert_eq!(Language::from_system_tag(tag), Language::German);
        }
        for tag in ["en-GB", "fr-CH", "C", "C.UTF-8", ""] {
            assert_eq!(Language::from_system_tag(tag), Language::English);
        }
        assert_eq!(
            LanguagePreference::English.resolve(Language::German),
            Language::English
        );
        assert_eq!(
            LanguagePreference::German.resolve(Language::English),
            Language::German
        );
        assert_eq!(
            LanguagePreference::System.resolve(Language::German),
            Language::German
        );
    }

    #[test]
    fn catalogs_have_unique_nonempty_entries_and_language_scopes_unwind() {
        let entries = include_str!("localization/de.tsv").lines();
        assert_eq!(entries.clone().count(), GERMAN.len());
        assert!(
            entries
                .into_iter()
                .all(|line| line.split_once('\t').is_some_and(|(en, de)| {
                    !en.trim().is_empty() && !de.trim().is_empty() && !de.contains('\t')
                }))
        );
        let german = enter(Language::German);
        assert_eq!(text("Settings"), "Einstellungen");
        assert_eq!(
            message(
                "Recent-project history: {error}",
                &[("error", "Wood {tab}")]
            ),
            "Verlauf der zuletzt verwendeten Projekte: Wood {tab}"
        );
        {
            let _english = enter(Language::English);
            assert_eq!(text("Settings"), "Settings");
        }
        assert_eq!(text("Settings"), "Einstellungen");
        drop(german);
        assert_eq!(current(), Language::English);
    }
}
