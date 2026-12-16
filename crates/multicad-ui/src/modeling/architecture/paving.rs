use super::*;
use crate::localization::text;
use model::{PathGrade, PavingDefinition, PavingKind};

pub(super) struct Fields {
    pub(super) material: Option<EntityId>,
    kind: PavingKind,
    width: DimensionField,
    follow: bool,
    ends: [DimensionField; 2],
}
impl Fields {
    pub(super) fn new(doc: &Document) -> Result<Self, String> {
        let site = model::ground(doc).map_err(|e| e.to_string())?;
        let z = site.as_ref().map_or(0., |(_, g)| g.elevation_mm);
        Ok(Self {
            material: None,
            kind: PavingKind::Walkway,
            width: mm(1200.)?,
            follow: site.is_some(),
            ends: [mm(z)?, mm(z)?],
        })
    }
    pub(super) fn existing(doc: &Document, p: &PavingDefinition) -> Result<Self, String> {
        let mut f = Self::new(doc)?;
        if let Some(EntityData::Part { material, .. }) = doc.get(p.output.body).map(|e| &e.data) {
            f.material = *material;
        }
        f.kind = p.kind;
        f.width = DimensionField::from_dimension(&p.width, "mm")?;
        if let PathGrade::Graded { start, end } = &p.grade {
            f.follow = false;
            f.ends = structural::pair(&[start.clone(), end.clone()])?;
        }
        Ok(f)
    }
    pub(super) fn definition(
        &self,
        doc: &Document,
        path: &OutlineEditor,
        body: EntityId,
    ) -> Result<PavingDefinition, String> {
        let grade = if self.follow {
            let (site, _) = model::ground(doc)
                .map_err(|e| e.to_string())?
                .ok_or("Define Ground to follow the site grade")?;
            PathGrade::Ground { site }
        } else {
            PathGrade::Graded {
                start: self.ends[0].resolve(doc)?,
                end: self.ends[1].resolve(doc)?,
            }
        };
        Ok(PavingDefinition {
            output: BodyOutput { body },
            kind: self.kind,
            route: path.dimensions(doc)?,
            width: self.width.resolve(doc)?,
            grade,
        })
    }
    pub(super) fn show(&mut self, ui: &mut egui::Ui, doc: &Document) -> bool {
        let before = self.kind;
        ui.horizontal_wrapped(|ui| {
            for kind in [PavingKind::Walkway, PavingKind::Driveway] {
                ui.selectable_value(&mut self.kind, kind, text(kind.label()));
            }
        });
        let mut changed = before != self.kind;
        if changed {
            let default = |kind| {
                if kind == PavingKind::Walkway {
                    1200.
                } else {
                    3200.
                }
            };
            if self.width.resolve(doc) == Ok(length(default(before))) {
                self.width.set_exact_literal(default(self.kind), "mm");
            }
        }
        changed |= self
            .width
            .show(ui, text("Width"), text("Measured across the centreline"));
        changed |= structural::material_picker(ui, doc, &mut self.material);
        let site = model::ground(doc).ok().flatten().is_some();
        if site {
            changed |= ui
                .checkbox(&mut self.follow, text("Follow ground"))
                .changed();
        } else {
            ui.small(text("Define Ground to follow the site grade"));
        }
        if !self.follow {
            changed |= structural::fields(
                ui,
                &mut self.ends,
                [text("Start elevation"), text("End elevation")],
            );
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paved_path_edits_the_same_driveway_and_uses_the_open_route_command() {
        let mut s = Session::new(Document::new("Site").unwrap()).unwrap();
        let mut panel =
            ArchitecturePanel::new(s.document(), "Access".into(), ArchitectureKind::Paving)
                .unwrap();
        let points = [[0., 0.], [5000., 0.], [5000., 5000.]];
        assert!(panel.command_path(&points, true).is_err());
        panel.command_path(&points, false).unwrap();
        let f = panel.paving.as_mut().unwrap();
        f.kind = PavingKind::Driveway;
        f.width = mm(3600.).unwrap();
        f.ends[1] = mm(600.).unwrap();
        let p = panel
            .request(s.document(), true)
            .unwrap()
            .prepare(&s, Actor::local(multicad_core::commands::Channel::Ui))
            .unwrap();
        let feature = p.outputs[0].feature;
        s.commit(p.prepared).unwrap();
        let targets = plan_targets(s.document(), None);
        assert!(targets.corners.contains(&points[2]));
        assert!(plan_targets(s.document(), Some(feature)).corners.is_empty());
        let mut edit = ArchitecturePanel::existing(s.document(), feature, "Access".into()).unwrap();
        let ArchitectureCommand::Paving { path, .. } = edit.request(s.document(), true).unwrap()
        else {
            panic!()
        };
        assert_eq!(*path, model::read_paving(s.document(), feature).unwrap());
        edit.command_path(&points[..2], false).unwrap();
        let p = edit
            .request(s.document(), true)
            .unwrap()
            .prepare(&s, Actor::local(multicad_core::commands::Channel::Ui))
            .unwrap();
        assert_eq!(p.outputs[0].feature, feature);
        assert_eq!(
            model::read_paving(p.prepared.document(), feature)
                .unwrap()
                .route
                .len(),
            2
        );
    }
}
