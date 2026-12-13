//! Choose the installed product, never infer a strength grade from appearance.
use super::*;
use simulation::catalog::{self, Base, Installation, Rating};

#[derive(Default)]
pub(super) struct Picker {
    pub screw: Option<OccurrencePath>,
    receiver: Option<usize>,
    base: Option<Base>,
    contact: String,
    confirmed: Option<Installation>,
}

impl Picker {
    pub fn load(check: &ConnectionCheck, install: Installation, reversed: bool) -> Self {
        let install = Installation {
            receiver: install.receiver ^ usize::from(reversed),
            ..install
        };
        Self {
            screw: check.markers.first().cloned(),
            receiver: Some(install.receiver),
            base: Some(install.base),
            contact: install
                .contact_mm
                .map(|v| v.to_string())
                .unwrap_or_default(),
            confirmed: Some(install),
        }
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        scene: &Scene,
        link: &[OccurrencePath; 2],
        work: &Workspace,
    ) -> Result<(usize, Installation), &'static str> {
        let doc = session.document();
        let info = scene
            .assembly_evaluation()
            .ok_or("Rebuild the model before calculating loads.")?;
        let name = |p: &OccurrencePath| work.names.get(p).map_or("—", String::as_str);
        let screws: Vec<_> = info
            .leaves
            .iter()
            .filter(|l| work.names.contains_key(&l.path) && !link.contains(&l.path))
            .filter_map(|leaf| {
                catalog::placed_screw(doc, session.parameters(), leaf).map(|s| (&leaf.path, s))
            })
            .collect();
        if screws.is_empty() {
            return Err("Place a DIN 571 wood screw from Library on a world axis first.");
        }
        if self.screw.is_none() {
            self.screw = work
                .single()
                .filter(|p| screws.iter().any(|(path, _)| path == p))
                .cloned()
                .or_else(|| (screws.len() == 1).then(|| screws[0].0.clone()));
        }
        let screw_label = |(path, s): &(&OccurrencePath, catalog::PlacedScrew)| {
            format!("{} × {} mm · {}", s.diameter_mm, s.length_mm, name(path))
        };
        ui.label(text("Placed screw"));
        controls::inspector_combo(ui, "placed-screw")
            .selected_text(
                screws
                    .iter()
                    .find(|(p, _)| Some(*p) == self.screw.as_ref())
                    .map(screw_label)
                    .unwrap_or_else(|| text("Choose a screw").into()),
            )
            .show_ui(ui, |ui| {
                for choice in &screws {
                    if ui
                        .selectable_value(
                            &mut self.screw,
                            Some(choice.0.clone()),
                            screw_label(choice),
                        )
                        .changed()
                    {
                        self.confirmed = None;
                    }
                }
            });
        let (marker, screw) = screws
            .iter()
            .find(|(p, _)| Some(*p) == self.screw.as_ref())
            .ok_or("Choose a screw")?;
        if work
            .study
            .connections
            .iter()
            .any(|c| !matches_link(&c.link, link) && c.markers.contains(*marker))
        {
            return Err("Assign each part to only one connection for coloring.");
        }
        let mut receiver = self
            .receiver
            .unwrap_or_else(|| usize::from(work.study.fixed.contains(&link[1])));
        ui.label(text("Receiving part"));
        controls::inspector_combo(ui, "receiving-part")
            .selected_text(name(&link[receiver]))
            .show_ui(ui, |ui| {
                for (i, p) in link.iter().enumerate() {
                    if ui.selectable_value(&mut receiver, i, name(p)).changed() {
                        self.base = None;
                        self.confirmed = None;
                    }
                }
            });
        self.receiver = Some(receiver);
        let leaf = |i: usize| {
            info.leaves
                .iter()
                .find(|l| l.path == link[i])
                .ok_or("Choose a current placed part.")
        };
        let material = catalog::receiver_material(doc, leaf(receiver)?)?;
        let material_name = &doc
            .get(material)
            .ok_or("Assign a material to the receiving part.")?
            .name;
        ui.label(format!("{} · {}", text("Material"), material_name));
        let [lo, hi] = scene
            .native_leaf_bounds(leaf(1 - receiver)?)
            .ok_or("Rebuild the model before calculating loads.")?;
        let grip_mm = hi[screw.axis] - lo[screw.axis];
        ui.label(format!("{} · {:.2} mm", text("Fixture thickness"), grip_mm));
        if self.base.is_none() {
            self.base = Base::suggest(material_name);
        }
        controls::inspector_combo(ui, "rated-base")
            .selected_text(
                self.base
                    .map_or(text("Choose substrate"), |b| text(b.label())),
            )
            .show_ui(ui, |ui| {
                for base in Base::ALL {
                    if ui
                        .selectable_value(&mut self.base, Some(base), text(base.label()))
                        .changed()
                    {
                        self.confirmed = None;
                    }
                }
            });
        let base = self
            .base
            .ok_or("Choose the verified substrate and grade.")?;
        NumericField::new(text("Contact arm"), "mm")
            .hint(text("If the load opens the joint"))
            .help(text(
                "Distance from the screw to the compression line for this load direction.",
            ))
            .show(ui, &mut self.contact);
        let contact_mm = if self.contact.trim().is_empty() {
            None
        } else {
            Some(positive(&self.contact).ok_or("Enter a positive contact arm.")?)
        };
        let (axis, install) = catalog::installation(
            doc,
            session.parameters(),
            info,
            link,
            marker,
            catalog::Setup {
                receiver,
                base,
                grip_mm,
                contact_mm,
            },
        )?;
        match install.rating()? {
            Rating::Wall {
                plug,
                recommended_n,
                hole_mm,
                depth_mm,
                edge_mm,
            } => {
                ui.strong(format!("fischer DuoPower {plug} · {recommended_n} N"));
                ui.label(format!(
                    "{} Ø{hole_mm} × ≥{depth_mm} mm",
                    text("Drill hole")
                ));
                if base == Base::Concrete {
                    ui.label(format!("{} ≥ {edge_mm} mm", text("Concrete edge distance")));
                }
                ui.weak(text("Single plug, dry base ≤24 °C. Verify screw grip, thread, spacings, edges and drill depth."));
                ui.hyperlink_to(text("Manufacturer load table"), catalog::FISCHER);
            }
            Rating::Timber {
                shear_n,
                withdrawal_n,
                head_n,
                tension_n,
                yield_nm,
            } => {
                ui.strong(format!(
                    "Rothoblaas KOP{}{}",
                    install.diameter_mm, install.length_mm
                ));
                for (key, n) in [
                    ("Shear", shear_n),
                    ("Pullout", withdrawal_n),
                    ("Head pull-through", head_n),
                    ("Tension", tension_n),
                ] {
                    ui.label(format!("{} · {n} N", text(key)));
                }
                ui.label(format!("{} · {yield_nm} N·m", text("Yield moment")));
                ui.weak(text("Characteristic only. Predrilled timber to timber, both ρk = 385 kg/m³, screw across grain. Verify spacing and grain direction."));
                ui.hyperlink_to(text("Manufacturer load table"), catalog::KOP);
            }
        }
        if self.confirmed != Some(install) {
            self.confirmed = None;
        }
        let mut confirmed = self.confirmed.is_some();
        if ui
            .checkbox(
                &mut confirmed,
                text("Confirm product, substrate and installation"),
            )
            .changed()
        {
            self.confirmed = confirmed.then_some(install);
        }
        if !confirmed {
            return Err("Verify the match before comparing loads.");
        }
        Ok((axis, install))
    }
}

pub(super) fn results(ui: &mut egui::Ui, d: &ConnectionDemand, r: catalog::Comparison) {
    controls::form_section(ui, text("Single fastener"), None);
    for (name, n) in [
        ("Shear", d.shear_n),
        ("Tension", r.tension_n),
        ("Resultant", r.resultant_n),
    ] {
        ui.label(format!("{} · {:.1} N", text(name), n));
    }
    if let Some(ratio) = r.ratio {
        let (label, color) = if ratio > 1. {
            ("Plug recommendation exceeded", ui.visuals().error_fg_color)
        } else {
            ("Of recommended plug load", ui.visuals().strong_text_color())
        };
        ui.colored_label(color, format!("{} · {:.1}%", text(label), ratio * 100.));
        ui.weak(text(
            "Assumes direct contact. Check screw bending and fixture strength separately.",
        ));
    } else {
        ui.weak(text(
            "Design factors required. Characteristic values are not working loads.",
        ));
    }
}
