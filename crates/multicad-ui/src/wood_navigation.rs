//! Wood command intents reuse the existing native configuration workflows.
use crate::{
    icons::Icon,
    modeling::ModelingTool,
    registry::{Command, Tool},
    ribbon_ui::{Entry, Group},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Batten,
    Drill,
    Groove,
    Pocket,
    Hardware,
    Screw,
}
impl Preset {
    pub const ALL: [Self; 6] = [
        Self::Batten,
        Self::Drill,
        Self::Groove,
        Self::Pocket,
        Self::Hardware,
        Self::Screw,
    ];
    pub fn id(self) -> &'static str {
        match self {
            Self::Batten => "batten",
            Self::Drill => "drill",
            Self::Groove => "groove",
            Self::Pocket => "pocket",
            Self::Hardware => "wood-hardware",
            Self::Screw => "wood-screw-pilot",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Batten => "Batten",
            Self::Drill => "Drill",
            Self::Groove => "Groove",
            Self::Pocket => "Pocket",
            Self::Hardware => "Create screw",
            Self::Screw => "Screw pilot",
        }
    }
    pub fn tool(self) -> ModelingTool {
        match self {
            Self::Batten => ModelingTool::Member,
            Self::Drill | Self::Groove | Self::Pocket => ModelingTool::Machining,
            Self::Hardware => ModelingTool::MechanicalPart,
            Self::Screw => ModelingTool::ScrewConnection,
        }
    }
}
pub fn tools() -> Vec<Tool> {
    Preset::ALL
        .into_iter()
        .filter(|preset| *preset != Preset::Hardware)
        .map(|preset| Tool {
            id: preset.id(),
            label: preset.label(),
            icon: preset.tool().icon(),
            action: Command::WoodPreset(preset),
            aliases: match preset {
                Preset::Batten => &["timber", "kantholz", "latte", "wood-batten"],
                Preset::Drill => &["drilling", "panel-drill"],
                Preset::Groove => &["dado", "rabbet"],
                Preset::Pocket => &["panel-pocket"],
                Preset::Hardware => &[],
                Preset::Screw => &["wood-screw", "pilot-hole", "wood screw with pilot hole"],
            },
        })
        .chain([
            Tool {
                id: "wood-joint",
                label: "Joint",
                icon: Icon::Link,
                action: Command::Modeling(ModelingTool::Joint),
                aliases: &[],
            },
            Tool {
                id: "wood-cabinet",
                label: "Cabinet",
                icon: ModelingTool::Cabinet.icon(),
                action: Command::Modeling(ModelingTool::Cabinet),
                aliases: &[],
            },
        ])
        .collect()
}
pub fn tab_tools() -> Vec<&'static str> {
    vec![
        "panel",
        "paneling",
        "paneling-existing",
        "batten",
        "wood-screw-pilot",
        "drill",
        "groove",
        "pocket",
        "wood-joint",
        "system32",
        "wood-cabinet",
        "wood-box",
        "cut-list",
        "cabinet",
        "joint",
        "machining",
        "domino",
    ]
}
pub fn groups() -> Vec<Group> {
    vec![
        Group {
            label: "Create",
            entries: vec![Entry::Tool("panel"), Entry::Tool("batten")],
        },
        Group {
            label: "Modify",
            entries: vec![
                Entry::Tool("drill"),
                Entry::Tool("groove"),
                Entry::Tool("wood-screw-pilot"),
                Entry::Tool("pocket"),
                Entry::Tool("wood-joint"),
            ],
        },
        Group {
            label: "",
            entries: vec![Entry::Menu {
                label: "Assistance",
                icon: Icon::Assistance,
                tools: vec!["wood-cabinet", "wood-box", "paneling", "paneling-existing"],
                unavailable: None,
                split: false,
            }],
        },
        Group {
            label: "Output",
            entries: vec![Entry::Tool("cut-list")],
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{Mode, Registry};

    #[test]
    fn wood_groups_expose_real_workflows_without_a_peer_domino_tool() {
        let registry = Registry::default();
        let groups = groups();
        assert_eq!(
            groups.iter().map(|group| group.label).collect::<Vec<_>>(),
            ["Create", "Modify", "", "Output"]
        );
        assert!(
            groups
                .iter()
                .flat_map(|group| &group.entries)
                .all(|entry| { !matches!(entry, Entry::Tool("paneling" | "paneling-existing")) })
        );
        let ids = groups
            .iter()
            .flat_map(|group| group.entries.iter())
            .flat_map(|entry| match entry {
                Entry::Tool(id) => vec![*id],
                Entry::Menu {
                    tools, unavailable, ..
                } => {
                    assert!(unavailable.is_none());
                    tools.clone()
                }
            })
            .collect::<Vec<_>>();
        assert!(!ids.contains(&"domino"));
        assert!(!ids.contains(&"system32"));
        for id in ids {
            assert!(registry.tool(id).is_some(), "{id}");
        }
        for preset in Preset::ALL {
            let (title, action) = if preset == Preset::Hardware {
                (
                    "Mechanical",
                    Command::Modeling(ModelingTool::MechanicalPart),
                )
            } else {
                ("Wood", Command::WoodPreset(preset))
            };
            assert_eq!(registry.resolve(preset.id()).unwrap().action, action);
            assert_eq!(
                registry.location(Command::WoodPreset(preset)),
                Some((Mode::Model, title))
            );
        }
        assert_eq!(
            registry.resolve("pocket").unwrap().action,
            Command::WoodPreset(Preset::Pocket)
        );
        assert_eq!(
            registry.resolve("drill").unwrap().action,
            Command::WoodPreset(Preset::Drill)
        );
        for query in ["wood screw", "pilot hole"] {
            assert!(
                registry
                    .search(query)
                    .iter()
                    .any(|tool| { tool.action == Command::WoodPreset(Preset::Screw) })
            );
        }
        assert_eq!(
            registry.resolve("groove").unwrap().action,
            Command::WoodPreset(Preset::Groove)
        );
        assert_eq!(
            registry.resolve("domino").unwrap().action,
            Command::Modeling(ModelingTool::LooseTenon)
        );
    }
}
