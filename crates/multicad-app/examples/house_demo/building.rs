use super::*;
use model::{
    Hinge, Justification, Opening, OpeningKind, StairForm, Swing, Turn, WallDefinition, WallRequest,
};
use multicad_precision::PortableMath as _;

fn opening(opening_type: Id, segment: usize, offset: f64) -> Opening {
    Opening {
        id: Id::new(),
        segment,
        opening_type,
        door_orientation: None,
        offset: length(offset),
        width: None,
        height: None,
        sill: None,
    }
}
impl House {
    fn wall_type(&mut self, name: &str, thickness: f64, color: &str) -> Result<Id> {
        let s = &mut self.s;
        let (id, edit) = model::prepare_wall_type(
            s,
            s.revision(),
            actor(),
            name,
            &model::WallTypeDefinition {
                thickness: length(thickness),
                height: length(2700.),
                justification: Justification::Center,
                material: Some(self.colors[color]),
            },
        )?;
        s.commit(edit)?;
        Ok(id)
    }
    fn opening_type(&mut self, name: &str, kind: OpeningKind, [w, h, z]: [f64; 3]) -> Result<Id> {
        let s = &mut self.s;
        let (id, edit) = model::prepare_opening_type(
            s,
            s.revision(),
            actor(),
            name,
            &model::OpeningTypeDefinition {
                kind,
                width: length(w),
                height: length(h),
                sill: length(z),
            },
        )?;
        s.commit(edit)?;
        Ok(id)
    }
    fn wall(
        &mut self,
        i: usize,
        name: &str,
        wall_type: Id,
        path: &[[f64; 2]],
        openings: Vec<Opening>,
    ) -> Result<Id> {
        let s = &mut self.s;
        let closed = path.len() == 4;
        let request = WallRequest::new(
            name,
            WallDefinition {
                route: None,
                tilt_deg: 0.,
                stair_cut: None,
                automatic_slab: closed,
                layer_placement: None,
                output: output(),
                wall_type,
                path: path.iter().map(|p| p.map(length)).collect(),
                closed,
                level: Some(self.levels[i]),
                base_z: length(0.),
                thickness: None,
                height: None,
                justification: None,
                openings,
                cutouts: vec![],
            },
        );
        let result = model::prepare_wall(s, s.revision(), actor(), &request)?;
        s.commit(result.prepared)?;
        self.floors[i]
            .structure
            .extend(result.outputs.iter().map(|o| o.body));
        if closed {
            paint(s, &[result.outputs[1].body], self.colors["Concrete"])?;
        }
        Ok(result.outputs[0].feature)
    }
    pub(super) fn structure(&mut self) -> Result {
        let exterior = self.wall_type("Insulated masonry", 300., "Lime render")?;
        let basement = self.wall_type("Foundation wall", 300., "Concrete")?;
        let partition = self.wall_type("Stud partition", 120., "Porcelain")?;
        let door = |swing| OpeningKind::Door {
            hinge: Hinge::Start,
            swing,
        };
        let west = self.opening_type("West door", door(Swing::Left), [900., 2100., 0.])?;
        let east = self.opening_type("East door", door(Swing::Right), [900., 2100., 0.])?;
        let entry = self.opening_type("Oak entrance", door(Swing::Left), [1200., 2250., 0.])?;
        let window =
            self.opening_type("Garden window", OpeningKind::Window, [2100., 1500., 800.])?;
        let vent = self.opening_type("Cellar light", OpeningKind::Window, [1300., 390., 2150.])?;
        for (i, (level, z)) in LEVELS.into_iter().enumerate() {
            let mut openings = Vec::new();
            // Segment distances run east, north, west and south in that order.
            for (seg, mid) in [
                (0, 2200.),
                (0, 9800.),
                (1, 1650.),
                (1, 6200.),
                (2, 2200.),
                (2, 9800.),
                (3, 2400.),
                (3, 6950.),
                (0, 6000.),
                (2, 6000.),
            ] {
                if seg == 0 && ((mid == 6000. && i < 2) || (i == 0 && mid == 2200.)) {
                    continue;
                }
                let (ty, w, h, sill) = if i == 0 {
                    (vent, 1300., 390., 2150.)
                } else if mid == 6000. {
                    (window, 1200., 1400., 900.)
                } else if i == 2 && (seg == 2 && mid == 9800. || seg == 3 && mid == 2400.) {
                    (window, 1500., 900., 1400.)
                } else {
                    (window, 2100., 1500., 800.)
                };
                openings.push(Opening {
                    width: Some(length(w)),
                    height: Some(length(h)),
                    sill: Some(length(sill)),
                    ..opening(ty, seg, mid - w / 2.)
                });
                let (x, y) = match seg {
                    0 => (mid, 0.),
                    1 => (12000., mid),
                    2 => (12000. - mid, 8600.),
                    _ => (0., 8600. - mid),
                };
                let pane = (w - 64.) / 2.;
                for (name, width, depth, shift, base, height, color) in [
                    (
                        "Left pane",
                        pane,
                        32.,
                        -(pane + 64.) / 2.,
                        55.,
                        h - 55.,
                        "Glazing",
                    ),
                    (
                        "Right pane",
                        pane,
                        32.,
                        (pane + 64.) / 2.,
                        55.,
                        h - 55.,
                        "Glazing",
                    ),
                    ("Centre mullion", 64., 112., 0., 55., h - 55., "Slate"),
                    ("Projecting sill", w, 360., 0., 0., 55., "Zinc"),
                ] {
                    let [x, y] = if seg % 2 == 0 {
                        [x + shift, y]
                    } else {
                        [x, y + shift]
                    };
                    let [dx, dy] = if seg % 2 == 0 {
                        [width, depth]
                    } else {
                        [depth, width]
                    };
                    let id = self.block(
                        &format!("{level} W{:02} {name}", openings.len()),
                        [x - dx / 2., y - dy / 2., z + sill + base],
                        [dx, dy, height],
                        color,
                    )?;
                    self.floors[i].trim.push(id);
                }
            }
            if i == 1 {
                openings.push(opening(entry, 0, 5400.));
            }
            let outer = self.wall(
                i,
                &format!("{level} perimeter"),
                if i == 0 { basement } else { exterior },
                &[[0., 0.], [12000., 0.], [12000., 8600.], [0., 8600.]],
                openings,
            )?;
            for (side, x, ty, a, b) in [
                ("west", 4500., west, 150., 4440.),
                ("east", 7500., east, 7560., 11850.),
            ] {
                self.wall(
                    i,
                    &format!("{level} {side} hall wall"),
                    partition,
                    &[[x, 150.], [x, 8450.]],
                    vec![opening(ty, 0, 950.), opening(ty, 0, 3270.)],
                )?;
                self.wall(
                    i,
                    &format!("{level} {side} divider"),
                    partition,
                    &[[a, 3200.], [b, 3200.]],
                    vec![],
                )?;
            }
            if i == 2 {
                let s = &mut self.s;
                let ceiling = model::prepare_ceiling(
                    s,
                    s.revision(),
                    actor(),
                    None,
                    "Loft lining",
                    &model::CeilingDefinition {
                        output: output(),
                        level: self.levels[i],
                        walls: vec![outer],
                        upper_slab: None,
                        distance: length(2660.),
                        grid: None,
                        recess: None,
                    },
                )?;
                s.commit(ceiling.prepared)?;
                self.roof.push(ceiling.outputs[0].body);
            }
        }
        for i in 0..2 {
            let stair = model::StairDefinition {
                output: output(),
                level: self.levels[i],
                to_level: Some(self.levels[i + 1]),
                to_pedestal: None,
                slab_thickness: Some(length(150.)),
                automatic_stairwell: true,
                form: StairForm::HalfTurn { turn: Turn::Left },
                start: [6500., 4900.].map(length),
                direction_deg: 90.,
                width: length(1000.),
                risers: 18,
                going: length(270.),
            };
            let s = &mut self.s;
            let edit = model::prepare_stair(
                s,
                s.revision(),
                actor(),
                ["Cellar stair", "Bedroom stair"][i],
                &stair,
                Some(self.colors["Oak"]),
            )?;
            s.commit(edit.prepared)?;
            self.floors[i].structure.push(stair.output.body);
        }
        self.hips()
    }
    fn hips(&mut self) -> Result {
        let [a, b, c, d] = [
            [-700., -700.],
            [12700., -700.],
            [12700., 9300.],
            [-700., 9300.],
        ];
        let (l, r) = ([4300., 4300.], [7700., 4300.]);
        let pitch = 23_f64;
        let s = &mut self.s;
        for (side, bearing, points) in [
            ("Street", 90., vec![a, b, r, l]),
            ("East", 180., vec![b, c, r]),
            ("Garden", -90., vec![c, d, l, r]),
            ("West", 0., vec![d, a, l]),
        ] {
            let roof = model::RoofDefinition {
                output: output(),
                level: self.levels[2],
                outline: points.into_iter().map(|p| p.map(length)).collect(),
                offset: length(2700. - 550. * pitch.to_radians().portable_tan()),
                thickness: length(180.),
                pitch: angle(pitch),
                direction: angle(bearing),
            };
            let edit = model::prepare_roof(
                s,
                s.revision(),
                actor(),
                None,
                &format!("{side} pitch"),
                &roof,
            )?;
            s.commit(edit.prepared)?;
            self.roof.push(roof.output.body);
        }
        paint(s, &self.roof[..1], self.colors["Porcelain"])?;
        paint(s, &self.roof[1..], self.colors["Slate"])
    }
}
