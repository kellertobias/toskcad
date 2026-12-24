//! Architecture navigation refers to shared tools and canonical equipment kinds.
use crate::{
    icons::Icon,
    registry::{Command, Tool},
    ribbon_ui::{Entry, Group},
};
use multicad_core::equipment::{Category as EquipmentCategory, Kind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Water,
    Electrical,
    Heating,
    Furniture,
    Lifts,
    Landscaping,
}
impl Category {
    pub const ALL: [Self; 6] = [
        Self::Water,
        Self::Electrical,
        Self::Heating,
        Self::Furniture,
        Self::Lifts,
        Self::Landscaping,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Water => "Water",
            Self::Electrical => "Electrical",
            Self::Heating => "Heating",
            Self::Furniture => "Furniture",
            Self::Lifts => "Lifts",
            Self::Landscaping => "Landscaping",
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::Water => "architecture-water",
            Self::Electrical => "architecture-electrical",
            Self::Heating => "architecture-heating",
            Self::Furniture => "architecture-furniture",
            Self::Lifts => "architecture-lifts",
            Self::Landscaping => "architecture-landscaping",
        }
    }
    pub fn workspace(self) -> &'static str {
        match self {
            Self::Water => "Architecture / Water",
            Self::Electrical => "Architecture / Electrical",
            Self::Heating => "Architecture / Heating",
            Self::Furniture => "Architecture / Furniture",
            Self::Lifts => "Architecture / Lifts",
            Self::Landscaping => "Architecture / Landscaping",
        }
    }
    pub fn icon(self) -> Icon {
        match self {
            Self::Water => Icon::Water,
            Self::Electrical => Icon::Electrical,
            Self::Heating => Icon::Heating,
            Self::Furniture => Icon::Furniture,
            Self::Lifts => Icon::Lift,
            Self::Landscaping => Icon::Plant,
        }
    }
    pub fn from_workspace(workspace: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.workspace() == workspace)
    }
    pub(crate) fn adjacent(self, forward: bool) -> Option<Self> {
        let index = Self::ALL.iter().position(|category| *category == self)?;
        let next = if forward {
            index.checked_add(1)
        } else {
            index.checked_sub(1)
        }?;
        Self::ALL.get(next).copied()
    }
    pub fn contains(self, kind: Kind) -> bool {
        match self {
            Self::Water => {
                kind.preset().category == EquipmentCategory::Sanitary
                    || matches!(kind, Kind::WashingMachine | Kind::Dishwasher)
            }
            Self::Electrical => kind.preset().category == EquipmentCategory::ElectricalLighting,
            Self::Heating => kind.preset().category == EquipmentCategory::Heating,
            Self::Furniture => matches!(
                kind.preset().category,
                EquipmentCategory::Appliances | EquipmentCategory::Furniture
            ),
            Self::Lifts => kind.preset().category == EquipmentCategory::Lifts,
            Self::Landscaping => false,
        }
    }
    pub fn for_equipment(kind: Kind) -> Self {
        match kind.preset().category {
            EquipmentCategory::ElectricalLighting => Self::Electrical,
            EquipmentCategory::Heating => Self::Heating,
            EquipmentCategory::Sanitary => Self::Water,
            EquipmentCategory::Appliances | EquipmentCategory::Furniture => Self::Furniture,
            EquipmentCategory::Lifts => Self::Lifts,
        }
    }
}
struct PresetTool {
    kind: Kind,
    id: &'static str,
    label: &'static str,
    aliases: &'static [&'static str],
}
macro_rules! presets { ($(($kind:ident,$slug:literal,$label:literal,[$($alias:literal),*])),+ $(,)?)=>{ const PRESETS: &[PresetTool] = &[$(PresetTool{kind:Kind::$kind,id:concat!("equipment-",$slug),label:$label,aliases:&[$($alias),*]}),+]; }; }
presets!(
    (
        PowerOutletTypeF,
        "power-outlet-type-f",
        "Socket",
        ["socket", "outlet", "power-outlet"]
    ),
    (
        DoublePowerOutletTypeF,
        "double-power-outlet-type-f",
        "Double socket",
        ["double-socket"]
    ),
    (
        TriplePowerOutletTypeF,
        "triple-power-outlet-type-f",
        "Triple socket",
        ["triple-socket"]
    ),
    (
        DataOutletRj45,
        "data-outlet-rj45",
        "Data socket",
        ["data-outlet", "rj45"]
    ),
    (
        TvAntennaOutlet,
        "tv-antenna-outlet",
        "TV socket",
        ["tv-socket"]
    ),
    (Switch, "switch", "Switch", ["switch", "wall-switch"]),
    (
        CeilingLuminaire,
        "ceiling-luminaire",
        "Ceiling light",
        ["ceiling-light"]
    ),
    (
        WallLuminaire,
        "wall-luminaire",
        "Wall light",
        ["wall-light"]
    ),
    (
        LampHolderE27,
        "lamp-holder-e27",
        "Lamp holder",
        ["lamp-holder", "e27"]
    ),
    (Radiator, "radiator", "Radiator", ["radiator"]),
    (
        KitchenSink,
        "kitchen-sink",
        "Kitchen sink",
        ["kitchen-sink", "sink"]
    ),
    (Washbasin, "washbasin", "Washbasin", ["washbasin"]),
    (Toilet, "toilet", "Toilet", ["toilet"]),
    (Bathtub, "bathtub", "Bathtub", ["bathtub"]),
    (Shower, "shower", "Shower", ["shower"]),
    (
        CookerOven,
        "cooker-oven",
        "Cooker / oven",
        ["cooker", "oven"]
    ),
    (Cooktop, "cooktop", "Cooktop", ["cooktop"]),
    (
        WashingMachine,
        "washing-machine",
        "Washing machine",
        ["washing-machine"]
    ),
    (Dryer, "dryer", "Dryer", ["dryer"]),
    (
        Refrigerator,
        "refrigerator",
        "Refrigerator",
        ["refrigerator", "fridge"]
    ),
    (Dishwasher, "dishwasher", "Dishwasher", ["dishwasher"]),
    (
        JunctionBox,
        "junction-box",
        "Junction box",
        ["junction-box"]
    ),
    (Bed, "bed", "Bed", ["bed", "single-bed"]),
    (
        DiningTableTwo,
        "dining-table-two",
        "Table for 2",
        ["dining-table-two", "table-2"]
    ),
    (
        DiningTableFour,
        "dining-table-four",
        "Table for 4",
        ["dining-table-four", "table-4", "dining-table"]
    ),
    (
        DiningTableSix,
        "dining-table-six",
        "Table for 6",
        ["dining-table-six", "table-6"]
    ),
    (
        ComputerDesk,
        "computer-desk",
        "Computer desk",
        ["computer-desk", "desk"]
    ),
    (
        ServiceShaft,
        "service-shaft",
        "Service shaft",
        ["service-shaft", "utility-shaft", "riser"]
    ),
    (
        LiftHydraulic,
        "lift-hydraulic",
        "Hydraulic lift",
        ["lift", "elevator", "hydraulic-lift"]
    ),
    (
        LiftHydraulicThrough,
        "lift-hydraulic-through",
        "Hydraulic through lift",
        ["through-lift", "hydraulic-through-lift"]
    ),
    (
        LiftCounterweight,
        "lift-counterweight",
        "Counterweight lift",
        ["counterweight-lift"]
    ),
    (
        LiftCounterweightThrough,
        "lift-counterweight-through",
        "Counterweight through lift",
        ["counterweight-through-lift"]
    ),
);
pub(crate) fn equipment_label(kind: Kind) -> &'static str {
    PRESETS
        .iter()
        .find(|preset| preset.kind == kind)
        .map_or_else(|| kind.preset().name, |preset| preset.label)
}

pub(crate) fn equipment_artwork(kind: Kind) -> crate::icons::Glyph {
    PRESETS
        .iter()
        .find(|preset| preset.kind == kind)
        .and_then(|preset| {
            crate::tool_artwork::tool_artwork(crate::registry::Mode::Model, preset.id)
        })
        .map_or_else(
            || crate::icons::Glyph::Vector(equipment_icon(kind)),
            |(id, art)| crate::icons::Glyph::Art(id, art),
        )
}

fn equipment_icon(kind: Kind) -> Icon {
    match kind {
        Kind::CeilingLuminaire | Kind::WallLuminaire | Kind::LampHolderE27 => Icon::Light,
        Kind::JunctionBox => Icon::Box,
        _ if kind.preset().category == EquipmentCategory::Appliances => Icon::Appliance,
        _ => Category::for_equipment(kind).icon(),
    }
}
pub fn tools() -> Vec<Tool> {
    let mut tools: Vec<_> = PRESETS
        .iter()
        .map(|p| Tool {
            id: p.id,
            label: p.label,
            icon: equipment_icon(p.kind),
            action: Command::EquipmentPreset(p.kind),
            aliases: p.aliases,
        })
        .collect();
    tools.extend(Category::ALL.map(|category| Tool {
        id: category.id(),
        label: category.label(),
        icon: category.icon(),
        action: Command::ArchitectureCategory(category),
        aliases: match category {
            Category::Water => &["water", "plumbing"],
            Category::Electrical => &["electrical", "lighting", "light"],
            Category::Heating => &["heating"],
            Category::Furniture => &["furniture"],
            Category::Lifts => &["lifts", "elevators"],
            Category::Landscaping => &["landscaping"],
        },
    }));
    tools.push(Tool {
        id: "ground",
        label: "Ground",
        icon: Icon::Grid,
        action: Command::Extension("ground"),
        aliases: &["terrain", "site-ground"],
    });
    tools.push(Tool {
        id: "architecture-back",
        label: "Back",
        icon: Icon::Back,
        action: Command::ArchitectureParent,
        aliases: &["back-to-architecture", "close-category"],
    });
    tools
}
fn group(label: &'static str, ids: &[&'static str]) -> Group {
    Group {
        label,
        entries: ids.iter().map(|id| Entry::Tool(id)).collect(),
    }
}
pub fn groups(category: Option<Category>) -> Vec<Group> {
    let Some(category) = category else {
        let menu = |label, icon, tools| Entry::Menu {
            label,
            icon,
            tools,
            unavailable: None,
            split: false,
        };
        return vec![
            group(
                "Building",
                &[
                    "level",
                    "wall",
                    "stairs",
                    "ramp",
                    "door",
                    "window-tool",
                    "vertical-cutout",
                ],
            ),
            Group {
                label: "Layout",
                entries: vec![
                    menu(
                        "Structure",
                        Icon::Box,
                        vec![
                            "floor-slab",
                            "pedestal",
                            "beam",
                            "column",
                            "ceiling",
                            "roof",
                            "curtain-wall",
                        ],
                    ),
                    menu(
                        "Guides & clearances",
                        Icon::Page,
                        vec!["drawing-guide", "service-envelope"],
                    ),
                ],
            },
            group(
                "Place",
                &[
                    "equipment",
                    "place-from-file",
                    "architecture-water",
                    "architecture-electrical",
                    "architecture-heating",
                    "architecture-furniture",
                    "architecture-lifts",
                    "architecture-landscaping",
                ],
            ),
        ];
    };
    match category {
        Category::Water => vec![
            group(
                "Fixtures",
                &[
                    "equipment-kitchen-sink",
                    "equipment-washbasin",
                    "equipment-toilet",
                    "equipment-bathtub",
                    "equipment-shower",
                ],
            ),
            group(
                "Appliances",
                &["equipment-washing-machine", "equipment-dishwasher"],
            ),
            group("Library", &["library"]),
        ],
        Category::Electrical => vec![
            group(
                "Connections",
                &[
                    "equipment-switch",
                    "equipment-power-outlet-type-f",
                    "equipment-junction-box",
                    "equipment-double-power-outlet-type-f",
                    "equipment-triple-power-outlet-type-f",
                    "equipment-data-outlet-rj45",
                    "equipment-tv-antenna-outlet",
                ],
            ),
            group(
                "Lighting",
                &[
                    "equipment-ceiling-luminaire",
                    "equipment-wall-luminaire",
                    "equipment-lamp-holder-e27",
                ],
            ),
        ],
        Category::Heating => vec![
            group("Heating", &["equipment-radiator"]),
            group("Library", &["library"]),
        ],
        Category::Furniture => vec![
            group("Create", &["cabinet", "panel"]),
            group(
                "Bedroom & office",
                &["equipment-bed", "equipment-computer-desk"],
            ),
            group(
                "Dining",
                &[
                    "equipment-dining-table-two",
                    "equipment-dining-table-four",
                    "equipment-dining-table-six",
                ],
            ),
            group(
                "Appliances",
                &[
                    "equipment-cooker-oven",
                    "equipment-cooktop",
                    "equipment-washing-machine",
                    "equipment-dryer",
                    "equipment-refrigerator",
                    "equipment-dishwasher",
                ],
            ),
            group("Library", &["library"]),
        ],
        Category::Lifts => vec![
            group("Services", &["equipment-service-shaft"]),
            group(
                "Front doors",
                &["equipment-lift-hydraulic", "equipment-lift-counterweight"],
            ),
            group(
                "Front and rear doors",
                &[
                    "equipment-lift-hydraulic-through",
                    "equipment-lift-counterweight-through",
                ],
            ),
        ],
        Category::Landscaping => vec![
            group("Create", &["ground", "paved-path", "plant", "fence"]),
            group("Library", &["library"]),
        ],
    }
}
/// The shared registry retains every real command for search and workbench routing.
pub fn tab_tools() -> Vec<&'static str> {
    let mut ids = vec![];
    for category in std::iter::once(None).chain(Category::ALL.into_iter().map(Some)) {
        for group in groups(category) {
            for entry in group.entries {
                let tools = match &entry {
                    Entry::Tool(id) => std::slice::from_ref(id),
                    Entry::Menu { tools, .. } => tools,
                };
                for &id in tools {
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }
            }
        }
    }
    ids.push("architecture-back");
    ids
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{modeling::ModelingTool, registry::Registry};
    #[test]
    fn architecture_groups_expose_real_commands_and_every_canonical_equipment_family() {
        let registry = Registry::default();
        let root = groups(None);
        let ids: Vec<_> = root[0]
            .entries
            .iter()
            .map(|entry| match entry {
                Entry::Tool(id) => *id,
                _ => panic!("explicit creation command"),
            })
            .collect();
        assert_eq!(
            ids,
            [
                "level",
                "wall",
                "stairs",
                "ramp",
                "door",
                "window-tool",
                "vertical-cutout"
            ]
        );
        assert!(matches!(&root[1].entries[..],
            [Entry::Menu { tools: members, .. }, Entry::Menu { tools: planning, .. }]
            if members == &["floor-slab", "pedestal","beam","column","ceiling","roof","curtain-wall"] && planning == &["drawing-guide", "service-envelope"]
        ));
        let placement: Vec<_> = root[2]
            .entries
            .iter()
            .map(|entry| match entry {
                Entry::Tool(id) => *id,
                _ => panic!("explicit placement or category launcher"),
            })
            .collect();
        assert_eq!(placement[..2], ["equipment", "place-from-file"]);
        assert_eq!(placement[2..], Category::ALL.map(Category::id));
        let mut offered = std::collections::BTreeSet::new();
        for category in Category::ALL {
            for group in groups(Some(category)) {
                for entry in group.entries {
                    let Entry::Tool(id) = entry else {
                        panic!("explicit category tool")
                    };
                    assert_ne!(
                        id, "architecture-back",
                        "category navigation uses the tab row"
                    );
                    let tool = registry.tool(id).expect("live catalog command");
                    if let Command::EquipmentPreset(kind) = tool.action {
                        assert!(category.contains(kind));
                        offered.insert(kind);
                    }
                }
            }
        }
        assert_eq!(offered, Kind::ALL.into_iter().collect());
        let electrical = groups(Some(Category::Electrical));
        assert_eq!(electrical[0].label, "Connections");
        let required: Vec<_> = electrical[0]
            .entries
            .iter()
            .take(3)
            .map(|entry| match entry {
                Entry::Tool(id) => registry.tool(id).unwrap().label,
                _ => panic!(),
            })
            .collect();
        assert_eq!(required, ["Switch", "Socket", "Junction box"]);
        assert!(
            groups(Some(Category::Furniture))
                .iter()
                .any(|g| g.label == "Appliances")
        );
        for category in Category::ALL {
            assert_eq!(
                Category::from_workspace(category.workspace()),
                Some(category)
            );
        }
    }
    #[test]
    fn category_keyboard_order_reaches_the_parent_at_both_ends() {
        assert_eq!(Category::Water.adjacent(false), None);
        for pair in Category::ALL.windows(2) {
            assert_eq!(pair[0].adjacent(true), Some(pair[1]));
            assert_eq!(pair[1].adjacent(false), Some(pair[0]));
        }
        assert_eq!(Category::Landscaping.adjacent(true), None);
    }

    #[test]
    fn finder_aliases_choose_specific_families_and_architecture_forms() {
        let registry = Registry::default();
        for (name, kind) in [
            ("switch", Kind::Switch),
            ("socket", Kind::PowerOutletTypeF),
            ("junction-box", Kind::JunctionBox),
            ("radiator", Kind::Radiator),
            ("sink", Kind::KitchenSink),
            ("fridge", Kind::Refrigerator),
            ("bed", Kind::Bed),
            ("dining-table-two", Kind::DiningTableTwo),
            ("dining-table-four", Kind::DiningTableFour),
            ("dining-table-six", Kind::DiningTableSix),
            ("computer-desk", Kind::ComputerDesk),
            ("lift", Kind::LiftHydraulic),
            ("service-shaft", Kind::ServiceShaft),
            ("through-lift", Kind::LiftHydraulicThrough),
            ("counterweight-lift", Kind::LiftCounterweight),
            ("counterweight-through-lift", Kind::LiftCounterweightThrough),
        ] {
            assert_eq!(
                registry.parse_line(name).unwrap().0,
                Command::EquipmentPreset(kind)
            );
        }
        assert_eq!(
            registry.parse_line("washer").unwrap().0,
            Command::Modeling(ModelingTool::MechanicalPart)
        );
        assert_eq!(
            registry.parse_line("equipment").unwrap().0,
            Command::Modeling(ModelingTool::Equipment)
        );
        assert_eq!(
            registry.parse_line("stairs").unwrap().0,
            Command::Modeling(ModelingTool::Stair)
        );
        for (alias, tool) in [
            ("levels", ModelingTool::Level),
            ("slab", ModelingTool::Slab),
            ("pedestal", ModelingTool::Pedestal),
            ("beam", ModelingTool::Beam),
            ("column", ModelingTool::Column),
            ("ceiling", ModelingTool::Ceiling),
            ("roof", ModelingTool::Roof),
            ("curtain-wall", ModelingTool::CurtainWall),
            ("envelope", ModelingTool::ServiceEnvelope),
            ("drawing-guide", ModelingTool::DrawingGuide),
        ] {
            assert_eq!(
                registry.parse_line(alias).unwrap().0,
                Command::Modeling(tool)
            );
            assert!(tab_tools().contains(&tool.id()));
        }
        assert_eq!(
            registry.parse_line("electrical").unwrap().0,
            Command::ArchitectureCategory(Category::Electrical)
        );
        assert!(tab_tools().contains(&"architecture-back"));
        for alias in [
            "architecture-back",
            "back-to-architecture",
            "close-category",
        ] {
            assert_eq!(
                registry.parse_line(alias).unwrap().0,
                Command::ArchitectureParent
            );
        }
    }
}
