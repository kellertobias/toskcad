use super::*;
use multicad_core::{
    drawings::{self, *},
    sketch,
};
use multicad_model::Model;
#[path = "../support/architecture_sheet.rs"]
mod sheet;
use sheet::*;

fn page(number: &str, title: &str, mut v: DrawingView, scale: u32, notes: &[&str]) -> Page {
    let mut p = Page::new(number);
    p.settings.paper = PaperSize::A3;
    v.scale = Scale {
        numerator: 1,
        denominator: scale,
    };
    p.settings.scale = v.scale;
    p.info = DrawingInfo {
        title: title.into(),
        author: "ToskCAD".into(),
        project: TITLE.into(),
        revision: "A".into(),
        checker: "Concept study".into(),
    };
    p.views.push(v);
    p.annotations.push(note(
        [20., 21.],
        &format!(
            "LINDEN HOUSE     /     {number}     /     {}",
            title.to_uppercase()
        ),
    ));
    for (i, text) in notes.iter().enumerate() {
        p.annotations.push(note([322., 56. + 9. * i as f64], text));
    }
    p.annotations.push(note(
        [20., 276.],
        "Dimensions in mm    /    Concept study    /    Not for construction",
    ));
    p
}
const X: [f64; 3] = [1., 0., 0.];
const Y: [f64; 3] = [0., 1., 0.];
const Z: [f64; 3] = [0., 0., 1.];

impl House {
    pub(super) fn views(&mut self) -> Result {
        let s = &mut self.s;
        for (name, origin, normal) in [
            ("Cellar plan", [6000., 4300., -680.], [0., 0., -1.]),
            ("Living rooms", [6000., 4300., 2350.], [0., 0., -1.]),
            ("Bath and bedrooms", [6000., 4300., 5440.], [0., 0., -1.]),
            ("Attic framing", [6000., 4300., 7800.], [0., 0., -1.]),
            ("Cross section", [6000., 5300., 0.], Y),
            ("Stair section", [6500., 4300., 0.], [-1., 0., 0.]),
        ] {
            let (_, edit) = sketch::prepare_reference_plane(
                s,
                s.revision(),
                actor(),
                None,
                name,
                origin,
                normal,
            )?;
            s.commit(edit)?;
        }
        let camera = |eye_mm, target_mm, fov_deg| model::RenderCamera {
            eye_mm,
            target_mm,
            projection: model::Projection::Perspective { fov_deg },
        };
        let scene = model::RenderScene {
            camera: camera([19500., -21900., 12800.], [6000., 1650., 2880.], 34.),
            studio: model::StudioSettings {
                camera_name: "Street".into(),
                background: model::RenderBackground::Gradient {
                    bottom_rgb: [251, 241, 222],
                },
                other_cameras: vec![
                    model::NamedCamera {
                        name: "Workshop".into(),
                        camera: camera([2300., 370., -550.], [2030., 2610., -1050.], 76.),
                        focus: None,
                    },
                    model::NamedCamera {
                        name: "Attic".into(),
                        camera: camera([8500., 4550., 8320.], [5900., 3450., 7600.], 68.),
                        focus: None,
                    },
                    model::NamedCamera {
                        name: "Garden".into(),
                        camera: camera([-13000., 22200., 12500.], [6100., 5000., 3000.], 34.),
                        focus: None,
                    },
                    model::NamedCamera {
                        name: "Bathroom".into(),
                        camera: camera([4050., 3540., 5570.], [1580., 6780., 4900.], 64.),
                        focus: None,
                    },
                ],
                ..Default::default()
            },
            background_rgb: [161, 199, 223],
            lights: vec![
                model::RenderLight::Point {
                    name: "Workshop light".into(),
                    position_mm: [2250., 1270., 450.],
                    power_w: 130.,
                    color_rgb: [255, 245, 224],
                },
                model::RenderLight::Point {
                    name: "Loft light".into(),
                    position_mm: [6600., 4000., 8750.],
                    power_w: 100.,
                    color_rgb: [255, 238, 211],
                },
                model::RenderLight::Sun {
                    name: "Morning".into(),
                    direction: [-0.65, 0.82, -1.],
                    strength_w_m2: 3.2,
                    color_rgb: [255, 244, 227],
                },
                model::RenderLight::Point {
                    name: "Bathroom light".into(),
                    position_mm: [2300., 5600., 6320.],
                    power_w: 110.,
                    color_rgb: [255, 241, 222],
                },
            ],
            ..Default::default()
        };
        let (_, edit) =
            model::prepare_render_scene(s, s.revision(), actor(), None, "Linden Street", &scene)?;
        s.commit(edit)?;
        let model = Compiler::default()
            .compile(s.document(), s.revision())
            .map_err(|e| {
                let item = e.entity.and_then(|id| s.document().get(id));
                format!(
                    "Rebuilding {} failed: {e}",
                    item.map_or("house", |e| &e.name)
                )
            })?;
        let mut footprint = self.site.clone();
        footprint.extend(&self.entrance);
        footprint.extend(&self.roof);
        let mut site = view("Site and roof", footprint, [6000., 625., 0.], X, Y);
        site.position_mm = [165., 138.];
        let mut pages = vec![page(
            "A-01",
            "Site and roof plan",
            site,
            125,
            &[
                "SITE KEY",
                "North is up",
                "Street on south boundary",
                "Road width   6 000",
                "Footpath   1 500",
                "Grade datum   0",
                "West bank   +520",
                "Roof pitch   30 degrees",
                "Eaves   550",
            ],
        )];
        for (i, (names, legend)) in [
            (
                ["Workshop", "Storage", "Plant", "Laundry"],
                [
                    "Clear height   2 700",
                    "Base slab   300",
                    "High windows above grade",
                ],
            ),
            (
                ["Study", "Lounge", "Library", "Kitchen and dining"],
                [
                    "Raised entry   +1 000",
                    "Six entrance risers",
                    "Ramp at west side",
                ],
            ),
            (
                ["Guest room", "Bathroom", "Bedroom 2", "Main bedroom"],
                [
                    "Bath and separate shower",
                    "WC, basin and vanity",
                    "See bathroom camera",
                ],
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let floor = &self.floors[i];
            let outside = floor.structure[0];
            let mut entities: Vec<_> = floor
                .structure
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != 1)
                .map(|(_, id)| *id)
                .chain(floor.plan.iter().copied())
                .collect();
            if i == 2 {
                // Show the stair arriving from below on the upper landing plan.
                entities.push(
                    *self.floors[1]
                        .structure
                        .last()
                        .ok_or("Missing bedroom stair")?,
                );
            }
            let mut v = view(LEVELS[i].0, entities, [6000., 4300., LEVELS[i].1], X, Y);
            v.position_mm = [167., 138.];
            let mut p = page(
                &format!("A-0{}", i + 2),
                LEVELS[i].0,
                v.clone(),
                50,
                &legend,
            );
            for (text, [x, y]) in names.into_iter().zip([
                [2150., 1650.],
                [2440., 5010.],
                [9630., 1650.],
                [9500., 4260.],
            ]) {
                p.annotations.push(centered(
                    [167. + (x - 6000.) / 50., 138. - (y - 4300.) / 50.],
                    text,
                ));
            }
            p.annotations.push(centered([167., 171.], "Hall"));
            p.annotations.push(note(
                [322., 100.],
                &format!("Floor level   {:+.0}", LEVELS[i].1),
            ));
            for (axis, high, direction, offset) in [
                (X, 12150., LinearDirection::Horizontal, -25.),
                (Y, 8750., LinearDirection::Vertical, -17.),
            ] {
                p.annotations.push(dimension(
                    v.id,
                    face(&model, outside, axis.map(|n| -n), 150.)?,
                    face(&model, outside, axis, high)?,
                    direction,
                    offset,
                ));
            }
            // Chain the clear widths between the perimeter and the two hall walls.
            let west = floor.structure[2];
            let east = floor.structure[4];
            for (left, x0, right, x1) in [
                (outside, 150., west, 4440.),
                (west, 4560., east, 7440.),
                (east, 7560., outside, 11850.),
            ] {
                p.annotations.push(dimension(
                    v.id,
                    face(&model, left, X, x0)?,
                    face(&model, right, [-1., 0., 0.], -x1)?,
                    LinearDirection::Horizontal,
                    -19.,
                ));
            }
            pages.push(p);
        }
        let mut solids = self
            .floors
            .iter()
            .flat_map(|f| f.structure.iter().copied())
            .collect::<Vec<_>>();
        solids.extend(&self.attic_parts);
        solids.extend(&self.roof);
        let mut section = view(
            "A-A through flights",
            solids.clone(),
            [6500., 4300., 3800.],
            Y,
            Z,
        );
        section.position_mm = [164., 147.];
        section.kind = ViewKind::Section {
            offset_mm: 0.,
            range: SectionRange::Depth { depth_mm: 1900. },
            window: SectionWindow {
                u_mm: Some([-6550., 6550.]),
                v_mm: None,
            },
        };
        let mut cut = page(
            "A-05",
            "Stair section A-A",
            section,
            50,
            &[
                "SECTION A-A",
                "Looking west at X = 6 500",
                "Floor spacing   3 000",
                "Slabs   300",
                "Exposed basement wall   700",
                "18 risers per level",
                "Tread going   270",
                "Attic floor   +7 000",
                "Hip roof   30 degrees",
            ],
        );
        for (z, label) in [
            (6700., "Wall head"),
            (4000., "Upper floor"),
            (1000., "Entrance"),
            (700., "Soffit"),
            (0., "Street grade"),
            (-2000., "Basement"),
        ] {
            cut.annotations.push(note(
                [
                    31.,
                    146. - (z - 3800.) / 50. - if z == 0. { 2. } else { 0. },
                ],
                &format!("{z:+.0}  {label}"),
            ));
        }
        pages.push(cut);
        solids.extend(&self.entrance);
        solids.extend(self.floors.iter().flat_map(|f| f.trim.iter().copied()));
        let mut front = view("Street elevation", solids, [6000., 0., 3800.], X, Z);
        front.position_mm = [163., 145.];
        pages.push(page(
            "A-06",
            "South elevation",
            front,
            55,
            &[
                "STREET FRONT",
                "Raised threshold   +1 000",
                "Wall head   +6 700",
                "Hip roof   30 degrees",
                "Basement lights above grade",
            ],
        ));
        let mut attic = view(
            "Attic framing",
            self.attic_parts.iter().chain(&self.roof).copied().collect(),
            [6000., 4300., 7800.],
            X,
            Y,
        );
        attic.position_mm = [165., 138.];
        attic.kind = ViewKind::Section {
            offset_mm: 0.,
            range: SectionRange::Depth { depth_mm: 1150. },
            window: SectionWindow {
                u_mm: None,
                v_mm: None,
            },
        };
        pages.push(page(
            "A-07",
            "Attic and roof framing",
            attic,
            50,
            &[
                "STORAGE ATTIC",
                "Cut height   +7 800",
                "Floor level   +7 000",
                "Ladder opening   800 x 1 400",
                "Spruce joists   80 x 274",
                "Floor decking   26",
                "ROOF",
                "Pitch   30 degrees",
                "Rafters   220 vertical",
                "Decking   26 vertical",
                "Standing seam steel   0.8",
                "Raised seams   35",
            ],
        ));
        let s = &mut self.s;
        let mut pages = pages.into_iter();
        let (book, edit) = drawings::prepare_create(s, s.revision(), actor(), TITLE, pages.next())?;
        s.commit(edit)?;
        for page in pages {
            s.commit(drawings::prepare(
                s,
                s.revision(),
                actor(),
                book,
                PageAction::Add(page),
            )?)?;
        }
        Ok(())
    }
}
pub(super) fn export(doc: &Document, model: &Model, dir: &Path) -> Result {
    let book = drawings::books(doc).next().ok_or("Missing drawing book")?;
    let pages = drawings::read(doc, book)?
        .pages
        .into_iter()
        .map(|p| (book, p.id))
        .collect::<Vec<_>>();
    let evaluation = model.drawings(doc, 0, &Default::default())?;
    fs::write(
        dir.join("Linden House.pdf"),
        drawings::pdf::book_pdf(doc, 0, &pages, &evaluation)?,
    )?;
    println!("Verified {} sheets", pages.len());
    Ok(())
}
