use super::*;
use crate::localization::text;
use multicad_core::{
    materials::{HatchPattern, HatchStyle},
    model::{BodyOutput, ColumnTop, StructuralKind, StructuralMember},
    parameters::{EvaluatedParameters, Unit},
};

type Pair = [DimensionField; 2];
struct Glazing {
    columns: DimensionField,
    rows: DimensionField,
    glass: DimensionField,
}
pub(super) struct Fields {
    glazing: Option<Glazing>,
    start: Pair,
    end: Option<Pair>,
    offset: DimensionField,
    width: DimensionField,
    depth: DimensionField,
    height: DimensionField,
    top: Option<EntityId>,
    hatch: HatchStyle,
    pub material: Option<EntityId>,
    pick: Option<usize>,
}
pub(super) fn pair(d: &[Dimension; 2]) -> Result<Pair, String> {
    Ok([
        DimensionField::from_dimension(&d[0], "mm")?,
        DimensionField::from_dimension(&d[1], "mm")?,
    ])
}
pub(super) fn fields(ui: &mut egui::Ui, p: &mut Pair, labels: [&str; 2]) -> bool {
    let mut changed = false;
    ui.columns(2, |cols| {
        for i in 0..2 {
            changed |= p[i].show_compact(&mut cols[i], labels[i], labels[i], labels[i]);
        }
    });
    changed
}
impl Fields {
    pub fn new(kind: ArchitectureKind) -> Result<Option<Self>, String> {
        if !matches!(
            kind,
            ArchitectureKind::Beam | ArchitectureKind::Column | ArchitectureKind::CurtainWall
        ) {
            return Ok(None);
        }
        let beam = kind == ArchitectureKind::Beam;
        let curtain = kind == ArchitectureKind::CurtainWall;
        Ok(Some(Self {
            glazing: if curtain {
                Some(Glazing {
                    columns: mm(1200.)?,
                    rows: mm(1500.)?,
                    glass: mm(20.)?,
                })
            } else {
                None
            },
            start: [mm(0.)?, mm(0.)?],
            end: if beam || curtain {
                Some([mm(3000.)?, mm(0.)?])
            } else {
                None
            },
            offset: mm(if beam { 2400. } else { 0. })?,
            width: mm(if curtain { 60. } else { 200. })?,
            depth: mm(if beam {
                300.
            } else if curtain {
                140.
            } else {
                200.
            })?,
            height: mm(2700.)?,
            top: None,
            hatch: HatchStyle {
                pattern: HatchPattern::Cross,
                angle_deg: 0.,
                spacing_mm: 1.5,
                ..Default::default()
            },
            material: None,
            pick: Some(0),
        }))
    }
    pub fn existing(doc: &Document, s: &StructuralMember) -> Result<Self, String> {
        let mut top = None;
        let mut height = mm(2700.)?;
        let mut hatch = HatchStyle::default();
        let end = match &s.kind {
            StructuralKind::Beam { end } => Some(pair(end)?),
            StructuralKind::Column { top: t, hatch: h } => {
                match t {
                    ColumnTop::Height(d) => height = DimensionField::from_dimension(d, "mm")?,
                    ColumnTop::Level(id) => top = Some(*id),
                }
                hatch = h.clone();
                None
            }
        };
        let material = match doc.get(s.output.body).map(|e| &e.data) {
            Some(EntityData::Part { material, .. }) => *material,
            _ => return Err("Missing building member".into()),
        };
        Ok(Self {
            glazing: None,
            start: pair(&s.start)?,
            end,
            offset: DimensionField::from_dimension(&s.offset, "mm")?,
            width: DimensionField::from_dimension(&s.width, "mm")?,
            depth: DimensionField::from_dimension(&s.depth, "mm")?,
            height,
            top,
            hatch,
            material,
            pick: None,
        })
    }
    pub fn existing_curtain(w: &model::CurtainWall) -> Result<Self, String> {
        let mut f = Self::new(ArchitectureKind::CurtainWall)?.ok_or("Missing curtain fields")?;
        let field = |d| DimensionField::from_dimension(d, "mm");
        f.start = pair(&w.start)?;
        f.end = Some(pair(&w.end)?);
        f.offset = field(&w.offset)?;
        f.width = field(&w.face_width)?;
        f.depth = field(&w.frame_depth)?;
        f.glazing = Some(Glazing {
            columns: field(&w.column_spacing)?,
            rows: field(&w.row_spacing)?,
            glass: field(&w.glass_thickness)?,
        });
        match &w.top {
            ColumnTop::Height(d) => f.height = field(d)?,
            ColumnTop::Level(l) => f.top = Some(*l),
        }
        f.pick = None;
        Ok(f)
    }
    fn top(&self, doc: &Document) -> Result<ColumnTop, String> {
        Ok(match self.top {
            Some(l) => ColumnTop::Level(l),
            None => ColumnTop::Height(self.height.resolve(doc)?),
        })
    }
    pub fn curtain(
        &self,
        doc: &Document,
        body: EntityId,
        level: Option<EntityId>,
    ) -> Result<model::CurtainWall, String> {
        if self.pick.is_some() {
            return Err(text(self.hint()).to_string());
        }
        let grid = self.glazing.as_ref().ok_or("Missing grid")?;
        let end = self.end.as_ref().ok_or("Missing wall end")?;
        Ok(model::CurtainWall {
            output: BodyOutput { body },
            level,
            start: [self.start[0].resolve(doc)?, self.start[1].resolve(doc)?],
            end: [end[0].resolve(doc)?, end[1].resolve(doc)?],
            offset: self.offset.resolve(doc)?,
            top: self.top(doc)?,
            face_width: self.width.resolve(doc)?,
            frame_depth: self.depth.resolve(doc)?,
            column_spacing: grid.columns.resolve(doc)?,
            row_spacing: grid.rows.resolve(doc)?,
            glass_thickness: grid.glass.resolve(doc)?,
        })
    }
    fn hint(&self) -> &'static str {
        if self.glazing.is_some() {
            return if self.pick == Some(1) {
                "Pick the curtain wall end"
            } else {
                "Pick the curtain wall start"
            };
        }
        match (&self.end, self.pick) {
            (Some(_), Some(1)) => "Pick the beam end",
            (Some(_), _) => "Pick the beam start",
            _ => "Pick the column center",
        }
    }
    pub fn member(
        &self,
        doc: &Document,
        body: EntityId,
        level: Option<EntityId>,
    ) -> Result<StructuralMember, String> {
        if self.pick.is_some() {
            return Err(text(self.hint()).to_string());
        }
        let resolve =
            |p: &Pair| -> Result<_, String> { Ok([p[0].resolve(doc)?, p[1].resolve(doc)?]) };
        let kind = if let Some(end) = &self.end {
            StructuralKind::Beam { end: resolve(end)? }
        } else {
            let top = self.top(doc)?;
            StructuralKind::Column {
                top,
                hatch: self.hatch.clone(),
            }
        };
        Ok(StructuralMember {
            output: BodyOutput { body },
            level,
            offset: self.offset.resolve(doc)?,
            start: resolve(&self.start)?,
            width: self.width.resolve(doc)?,
            depth: self.depth.resolve(doc)?,
            kind,
        })
    }
    pub fn viewport(
        &mut self,
        doc: &Document,
        params: &EvaluatedParameters,
        z: f64,
        view: TerminationViewport<'_>,
    ) -> bool {
        let Some(pick) = self.pick else { return false };
        let Some(pointer) = view.pointer.filter(|p| view.rect.contains(*p)) else {
            return false;
        };
        let value = |field: &DimensionField| {
            field
                .resolve(doc)
                .ok()?
                .value_in(Unit::Millimeter, Some(params))
                .ok()
        };
        let frame = multicad_core::sketch::Frame {
            origin: [0., 0., z + value(&self.offset).unwrap_or_default()],
            ..multicad_core::sketch::Datum::Xy.frame()
        };
        let Some(p) = view.camera.on_plane(pointer, view.rect, frame) else {
            return false;
        };
        let color = egui::Color32::LIGHT_YELLOW;
        view.painter.circle_filled(pointer, 3., color);
        let line = |a, b| {
            if let Some(segment) = view
                .camera
                .segment(frame.point(a), frame.point(b), view.rect)
            {
                view.painter
                    .line_segment(segment, egui::Stroke::new(1.5, color));
            }
        };
        let w = value(if self.glazing.is_some() {
            &self.depth
        } else {
            &self.width
        })
        .unwrap_or(0.)
            / 2.;
        if pick == 1 {
            let start = self.start.each_ref().map(|f| value(f).unwrap_or(0.));
            line(start, p);
            let (x, y) = (p[0] - start[0], p[1] - start[1]);
            let k = w / (x * x + y * y).sqrt().max(1e-8);
            for s in [-k, k] {
                line(
                    [start[0] - s * y, start[1] + s * x],
                    [p[0] - s * y, p[1] + s * x],
                );
            }
        } else if self.end.is_none() {
            let d = value(&self.depth).unwrap_or(0.) / 2.;
            let corners = [[-w, -d], [w, -d], [w, d], [-w, d]].map(|[a, b]| [p[0] + a, p[1] + b]);
            for i in 0..4 {
                line(corners[i], corners[(i + 1) % 4]);
            }
        }
        if !view.clicked {
            return false;
        }
        let fields = if pick == 1 {
            self.end.as_mut().expect("two-point placement")
        } else {
            &mut self.start
        };
        for (f, v) in fields.iter_mut().zip(p) {
            f.set_exact_literal(v, "mm");
        }
        self.pick = (pick == 0 && self.end.is_some()).then_some(1);
        true
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        doc: &Document,
        levels: &[(EntityId, String)],
        level: &mut Option<EntityId>,
    ) -> bool {
        let mut changed = false;
        if self.pick.is_some() {
            ui.strong(text(self.hint()));
        }
        let action = if self.pick.is_some() {
            "Use coordinates"
        } else {
            "Pick in viewport"
        };
        if ui.button(text(action)).clicked() {
            self.pick = self.pick.is_none().then_some(0);
            changed = true
        }
        ui.label(text("Base level"));
        changed |= ArchitecturePanel::level_combo(
            ui,
            "structural-base",
            levels,
            level,
            Some(text("Project origin")),
        );
        changed |= self
            .offset
            .show(ui, "Offset", "Height above the base level");
        if let Some(end) = &mut self.end {
            changed |= fields(ui, &mut self.start, ["Start X", "Start Y"]);
            changed |= fields(ui, end, ["End X", "End Y"]);
        } else {
            changed |= fields(ui, &mut self.start, ["Center X", "Center Y"]);
        }
        if self.end.is_none() || self.glazing.is_some() {
            ui.label(text("Top level"));
            changed |= ArchitecturePanel::level_combo(
                ui,
                "structural-top",
                levels,
                &mut self.top,
                Some(text("Fixed height")),
            );
            if self.top.is_none() {
                changed |= self.height.show(ui, "Height", "Height above the base");
            }
        }
        if let Some(grid) = &mut self.glazing {
            ui.strong(text("Glazing grid"));
            ui.small(text(
                "Equal bays fit the run within these maximum spacings.",
            ));
            ui.columns(2, |cols| {
                changed |= grid.columns.show(
                    &mut cols[0],
                    text("Bay width"),
                    text("Maximum horizontal spacing"),
                );
                changed |= grid.rows.show(
                    &mut cols[1],
                    text("Row height"),
                    text("Maximum vertical spacing"),
                );
            });
            ui.strong(text("Mullions"));
            ui.columns(2, |cols| {
                changed |= self
                    .width
                    .show(&mut cols[0], text("Width"), text("Frame face width"));
                changed |= self
                    .depth
                    .show(&mut cols[1], text("Depth"), text("Frame depth"));
            });
            changed |= grid.glass.show(
                ui,
                text("Glass thickness"),
                text("Centered within the frame"),
            );
            return changed;
        }
        ui.columns(2, |cols| {
            changed |= self.width.show(&mut cols[0], "Width", "Section width");
            changed |= self.depth.show(&mut cols[1], "Depth", "Section depth");
        });
        changed |= material_picker(ui, doc, &mut self.material);
        if self.end.is_none() {
            ui.label(text("Column hatch"));
            controls::inspector_combo(ui, "column-hatch")
                .selected_text(text(self.hatch.pattern.label()))
                .show_ui(ui, |ui| {
                    for p in HatchPattern::ALL {
                        changed |= ui
                            .selectable_value(&mut self.hatch.pattern, p, text(p.label()))
                            .changed();
                    }
                });
            if !matches!(self.hatch.pattern, HatchPattern::None | HatchPattern::Solid) {
                ui.horizontal(|ui| {
                    ui.label(text("Paper spacing"));
                    changed |= ui
                        .add(
                            egui::DragValue::new(&mut self.hatch.spacing_mm)
                                .range(self.hatch.line_width_mm..=100.)
                                .speed(0.1)
                                .suffix(" mm"),
                        )
                        .changed();
                });
            }
        }
        changed
    }
}

pub(super) fn material_picker(
    ui: &mut egui::Ui,
    doc: &Document,
    material: &mut Option<EntityId>,
) -> bool {
    let materials = doc
        .entities()
        .filter(|e| matches!(e.data, EntityData::Material { .. }))
        .map(|e| (e.id, e.name.clone()))
        .collect::<Vec<_>>();
    ui.label(text("Material"));
    ArchitecturePanel::level_combo(
        ui,
        "member-material",
        &materials,
        material,
        Some(text("Unassigned")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::commands::Channel;
    #[test]
    fn architecture_picks_and_reopens_a_beam_and_column() {
        let (mut session, levels, _, _) = crate::architecture_view::tests::building();
        let ctx = egui::Context::default();
        let camera = crate::camera::Camera {
            roll: 0.,
            yaw: 0.,
            pitch: std::f32::consts::FRAC_PI_2,
            target: [0., 0., 0.],
            scale: 0.1,
            perspective: false,
        };
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 600.));
        for kind in [
            ArchitectureKind::Beam,
            ArchitectureKind::Column,
            ArchitectureKind::CurtainWall,
        ] {
            let mut panel =
                ArchitecturePanel::new(session.document(), kind.label().into(), kind).unwrap();
            panel.seed_new_level(session.document(), Some(levels[0]));
            let actor = || Actor::local(Channel::Ui);
            let pick = |panel: &mut ArchitecturePanel, p: [f32; 3]| {
                let pos = camera.project(p, rect);
                let mut changed = false;
                let mut output = ctx.run_ui(Default::default(), |ui| {
                    changed |= panel.viewport(
                        session.document(),
                        session.revision(),
                        session.parameters(),
                        TerminationViewport {
                            scene: None,
                            report: None,
                            camera,
                            rect,
                            pointer: Some(egui::pos2(pos[0], pos[1])),
                            clicked: true,
                            painter: ui.painter(),
                            section: None,
                        },
                    );
                });
                output.textures_delta.clear();
                assert!(changed);
            };
            assert!(panel.request(session.document(), true).is_err());
            pick(&mut panel, [200., 300., 0.]);
            if kind != ArchitectureKind::Column {
                assert!(panel.request(session.document(), true).is_err());
                pick(&mut panel, [1200., 500., 0.]);
                if kind == ArchitectureKind::CurtainWall {
                    panel.member.as_mut().unwrap().top = Some(levels[1]);
                }
            } else {
                panel.member.as_mut().unwrap().top = Some(levels[1]);
            }
            let prepared = panel
                .request(session.document(), true)
                .unwrap()
                .prepare(&session, actor())
                .unwrap();
            let id = prepared.outputs[0].feature;
            session.commit(prepared.prepared).unwrap();
            if kind == ArchitectureKind::CurtainWall {
                let wall = model::read_curtain_wall(session.document(), id).unwrap();
                assert_eq!(wall.top, ColumnTop::Level(levels[1]));
                assert!((number(&wall.end[1]).unwrap() - 500.).abs() < 0.01);
                let mut edit =
                    ArchitecturePanel::existing(session.document(), id, "Curtain wall".into())
                        .unwrap();
                let fields = edit.member.as_mut().unwrap();
                fields.glazing.as_mut().unwrap().columns = mm(700.).unwrap();
                let request = edit.request(session.document(), true).unwrap();
                assert_eq!(request.edit_id(), Some(id));
                session
                    .commit(request.prepare(&session, actor()).unwrap().prepared)
                    .unwrap();
                let saved = model::read_curtain_wall(session.document(), id).unwrap();
                assert_eq!(saved.column_spacing, length(700.));
                assert_eq!(saved.output, wall.output);
                continue;
            }
            let member = model::read_structural(session.document(), id).unwrap();
            assert!((number(&member.start[0]).unwrap() - 200.).abs() < 0.01);
            let mut edit =
                ArchitecturePanel::existing(session.document(), id, "Member".into()).unwrap();
            let fields = edit.member.as_mut().unwrap();
            fields.width = mm(260.).unwrap();
            if let Some(end) = &mut fields.end {
                end[0] = mm(1700.).unwrap()
            } else {
                fields.top = None;
                fields.height = mm(2800.).unwrap()
            }
            let request = edit.request(session.document(), true).unwrap();
            assert_eq!(request.edit_id(), Some(id));
            session
                .commit(request.prepare(&session, actor()).unwrap().prepared)
                .unwrap();
            let saved = model::read_structural(session.document(), id).unwrap();
            assert_eq!(saved.output, member.output);
            assert_eq!(saved.width, length(260.));
            match saved.kind {
                StructuralKind::Beam { end } => assert_eq!(end[0], length(1700.)),
                StructuralKind::Column { top, .. } => {
                    assert_eq!(top, ColumnTop::Height(length(2800.)))
                }
            }
        }
    }
}
