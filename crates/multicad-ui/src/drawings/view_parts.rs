use crate::{controls, egui, localization::text};
use multicad_core::{
    document::{Document, EntityData, EntityId},
    drawings::ViewPartFilter,
    hierarchy::Index,
};
use std::collections::BTreeSet;

pub(super) struct Node {
    id: EntityId,
    part: Option<EntityId>,
    children: Vec<Node>,
}

impl Node {
    fn branch(id: EntityId, children: Vec<Self>) -> Self {
        Self {
            id,
            part: None,
            children,
        }
    }

    pub(super) fn show(
        self,
        ui: &mut egui::Ui,
        document: &Document,
        filter: &ViewPartFilter,
        editable: bool,
    ) -> Option<(EntityId, bool)> {
        let name = document.get(self.id)?.name.as_str();
        ui.push_id(self.id, |ui| {
            if let Some(part) = self.part {
                let mut visible = filter.shows(document, part);
                return ui
                    .add_enabled(editable, egui::Checkbox::new(&mut visible, name))
                    .on_hover_text(text(
                        "Show or hide this part in the view; one undoable edit",
                    ))
                    .on_disabled_hover_text(text(
                        "Select this sheet and apply or discard its edits first",
                    ))
                    .changed()
                    .then_some((part, visible));
            }
            controls::inspector_collapsing_open(ui, "part-branch", name, true, |ui| {
                let mut changed = None;
                for child in self.children {
                    if let Some(change) = child.show(ui, document, filter, editable) {
                        changed = Some(change);
                    }
                }
                changed
            })
            .body_returned
            .flatten()
        })
        .inner
    }
}

pub(super) fn tree(document: &Document, sources: &[EntityId]) -> Vec<Node> {
    let hierarchy = Index::new(document).ok();
    let mut roots = vec![];
    let mut visiting = BTreeSet::new();
    for &source in sources {
        let Some(node) = source_node(document, hierarchy.as_ref(), source, &mut visiting) else {
            continue;
        };
        let mut parents = vec![];
        if let Some(hierarchy) = &hierarchy {
            let mut current = source;
            while let Ok(Some(parent)) = hierarchy.parent(current) {
                parents.push(parent);
                current = parent;
            }
        }
        parents.reverse();
        insert(&mut roots, &parents, node);
    }
    roots
}

fn insert(nodes: &mut Vec<Node>, ancestors: &[EntityId], node: Node) {
    if let Some((&id, ancestors)) = ancestors.split_first() {
        let position = nodes.iter().position(|existing| existing.id == id);
        let index = position.unwrap_or_else(|| {
            nodes.push(Node::branch(id, vec![]));
            nodes.len() - 1
        });
        insert(&mut nodes[index].children, ancestors, node);
    } else if let Some(existing) = nodes.iter_mut().find(|existing| existing.id == node.id) {
        for child in node.children {
            insert(&mut existing.children, &[], child);
        }
    } else {
        nodes.push(node);
    }
}

fn source_node(
    document: &Document,
    hierarchy: Option<&Index<'_>>,
    id: EntityId,
    visiting: &mut BTreeSet<EntityId>,
) -> Option<Node> {
    let entity = document.get(id)?;
    if !visiting.insert(id) {
        return None;
    }
    let node = match &entity.data {
        EntityData::Part { .. } => Some(Node {
            id,
            part: Some(id),
            children: vec![],
        }),
        EntityData::Instance { component, .. } => {
            source_node(document, hierarchy, *component, visiting).map(|mut node| {
                node.id = id;
                node
            })
        }
        EntityData::Assembly { .. } | EntityData::Group { .. } => {
            let children = hierarchy
                .and_then(|index| index.children(Some(id)).ok())
                .unwrap_or_default()
                .into_iter()
                .filter_map(|id| source_node(document, hierarchy, id, visiting))
                .collect::<Vec<_>>();
            (!children.is_empty()).then(|| Node::branch(id, children))
        }
        _ => None,
    };
    visiting.remove(&id);
    node
}
