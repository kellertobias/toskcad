use super::*;
use crate::localization::text;
use model::{PathGrade, PavingDefinition, PavingKind, RampDatum};

pub(super) struct Fields {
    pub(super) material: Option<EntityId>,
    kind: PavingKind,
    width: DimensionField,
    follow: bool,
    references: [Option<RampDatum>; 2],
    ends: [DimensionField; 2],
}
impl Fields {
    pub(super) fn new(doc: &Document, ramp: bool) -> Result<Self, String> {
        let site = model::ground(doc).map_err(|e| e.to_string())?;
        let z = site.as_ref().map_or(0., |(_, g)| g.elevation_mm);
        Ok(Self {
            material: None,
            kind: if ramp {
                PavingKind::Ramp
            } else {
                PavingKind::Walkway
            },
            width: mm(1200.)?,
            follow: !ramp && site.is_some(),
            references: [None, None],
            ends: [mm(z)?, mm(if ramp { z + 300. } else { z })?],
        })
    }
    pub(super) fn existing(doc: &Document, p: &PavingDefinition) -> Result<Self, String> {
        let mut f = Self::new(doc, p.kind == PavingKind::Ramp)?;
        if let Some(EntityData::Part { material, .. }) = doc.get(p.output.body).map(|e| &e.data) {
            f.material = *material;
        }
        f.kind = p.kind;
        f.width = DimensionField::from_dimension(&p.width, "mm")?;
        if let PathGrade::Graded { start, end } = &p.grade {
            f.follow = false;
            f.ends = structural::pair(&[start.clone(), end.clone()])?;
        }
        if let PathGrade::Ramp { ends } = &p.grade {
            for (i, e) in ends.iter().enumerate() {
                if let RampDatum::Elevation { value } = e {
                    f.ends[i] = DimensionField::from_dimension(value, "mm")?;
                } else {
                    f.references[i] = Some(e.clone());
                }
            }
        }
        Ok(f)
    }
    pub(super) fn definition(
        &self,
        doc: &Document,
        path: &OutlineEditor,
        body: EntityId,
    ) -> Result<PavingDefinition, String> {
        let grade = if self.kind == PavingKind::Ramp {
            let datum = |i: usize| -> Result<RampDatum, String> {
                if let Some(r) = &self.references[i] {
                    Ok(r.clone())
                } else {
                    Ok(RampDatum::Elevation {
                        value: self.ends[i].resolve(doc)?,
                    })
                }
            };
            PathGrade::Ramp {
                ends: Box::new([datum(0)?, datum(1)?]),
            }
        } else if self.follow {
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
        let path = PavingDefinition {
            output: BodyOutput { body },
            kind: self.kind,
            route: path.dimensions(doc)?,
            width: self.width.resolve(doc)?,
            grade,
        };
        Ok(path)
    }
    pub(super) fn show(&mut self, ui: &mut egui::Ui, doc: &Document) -> bool {
        let before = self.kind;
        if self.kind != PavingKind::Ramp {
            ui.horizontal_wrapped(|ui| {
                for kind in [PavingKind::Walkway, PavingKind::Driveway] {
                    ui.selectable_value(&mut self.kind, kind, text(kind.label()));
                }
            });
        }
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
        if self.kind == PavingKind::Ramp {
            return self.show_datums(ui, doc) || changed;
        }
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

    fn show_datums(&mut self, ui: &mut egui::Ui, doc: &Document) -> bool {
        let mut options = vec![(None, text("Custom elevation").to_owned())];
        options.extend(model::levels(doc).map(|e| {
            (
                Some(RampDatum::Level { id: e.id }),
                format!("{} · {}", text("Level"), e.name),
            )
        }));
        options.extend(model::slabs(doc).map(|e| {
            (
                Some(RampDatum::Landing { id: e.id }),
                format!("{} · {}", text("Landing"), e.name),
            )
        }));
        if let Ok(Some((id, _))) = model::ground(doc) {
            options.push((Some(RampDatum::Ground { id }), text("Ground").to_owned()));
        }
        for e in model::paved_paths(doc) {
            if let Ok(path) = model::read_paving(doc, e.id)
                && path.kind != PavingKind::Ramp
            {
                for (end, label) in [(false, "Start"), (true, "End")] {
                    options.push((
                        Some(RampDatum::Paving { id: e.id, end }),
                        format!("{} · {}", e.name, text(label)),
                    ));
                }
            }
        }
        let mut changed = false;
        for (i, link) in self.references.iter_mut().enumerate() {
            ui.label(text(["Start reference", "End reference"][i]));
            let current = options
                .iter()
                .find(|(d, _)| d == link)
                .map_or(text("Missing reference"), |(_, s)| s.as_str());
            controls::inspector_combo(ui, ("ramp-reference", i))
                .selected_text(current)
                .show_ui(ui, |ui| {
                    for (datum, name) in &options {
                        changed |= ui
                            .selectable_value(link, datum.clone(), name.as_str())
                            .changed();
                    }
                });
            if link.is_none() {
                changed |= self.ends[i].show(
                    ui,
                    text(["Start elevation", "End elevation"][i]),
                    text("Elevation"),
                );
            }
        }
        changed
    }
    pub(super) fn resolve(
        doc: &Document,
        path: &PavingDefinition,
    ) -> Result<model::ResolvedPaving, String> {
        let parameters = multicad_core::parameters::evaluate(doc).map_err(|e| e.to_string())?;
        path.resolve(doc, &parameters).map_err(|e| e.to_string())
    }
    pub(super) fn summary(
        &self,
        ui: &mut egui::Ui,
        doc: &Document,
        path: &mut OutlineEditor,
        body: EntityId,
    ) {
        if path.len() != 2 {
            ui.small(text("Pick two points for the ramp"));
            return;
        }
        if let Ok(p) = self.definition(doc, path, body)
            && let Ok(r) = Self::resolve(doc, &p)
        {
            for (i, d) in self.references.iter().enumerate() {
                if matches!(d, Some(RampDatum::Paving { .. })) {
                    path.set_corner(i, r.route[i]);
                }
            }
            ui.label(format!(
                "{} {:.1} mm · {} {:+.2}%",
                text("Run"),
                r.run_mm,
                text("Grade"),
                r.grade_percent()
            ));
            ui.label(format!(
                "{:.1} mm → {:.1} mm",
                r.elevations[0], r.elevations[1]
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ramp_reopens_with_its_references_and_rejects_flat_or_bent_routes() {
        let mut s = Session::new(Document::new("Garage").unwrap()).unwrap();
        let actor = Actor::local(multicad_core::commands::Channel::Ui);
        let mut panel =
            ArchitecturePanel::new(s.document(), "Entry".into(), ArchitectureKind::Ramp).unwrap();
        panel
            .command_path(&[[0., 0.], [4800., 0.], [5000., 100.]], false)
            .unwrap();
        assert!(panel.request(s.document(), true).is_err());
        panel.command_path(&[[0., 0.], [4800., 0.]], false).unwrap();
        panel.paving.as_mut().unwrap().ends[1] = mm(0.).unwrap();
        assert!(panel.request(s.document(), true).is_err());
        panel.paving.as_mut().unwrap().ends[1] = mm(240.).unwrap();
        let p = panel
            .request(s.document(), true)
            .unwrap()
            .prepare(&s, actor)
            .unwrap();
        let feature = p.outputs[0].feature;
        s.commit(p.prepared).unwrap();
        let mut edit = ArchitecturePanel::existing(s.document(), feature, "Entry".into()).unwrap();
        assert_eq!(edit.kind, ArchitectureKind::Ramp);
        let ArchitectureCommand::Paving { path, .. } = edit.request(s.document(), true).unwrap()
        else {
            panic!()
        };
        assert_eq!(*path, model::read_paving(s.document(), feature).unwrap());
        edit.paving.as_mut().unwrap().width = mm(3500.).unwrap();
        let ArchitectureCommand::Paving { path, .. } = edit.request(s.document(), true).unwrap()
        else {
            panic!()
        };
        assert_eq!(path.width, length(3500.));
    }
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
