//! Storage attic with a framed opening, a loft ladder and a standing-seam hip roof.
use super::*;
use multicad_precision::PortableMath as _;

const PITCH: f64 = 30.;
const RAFTER: f64 = 220.;
const DECK: f64 = 26.;
const COVER: f64 = 0.8;
const SOFFIT: f64 = 18.;
const HIP: f64 = 90.; // horizontal width of each cheek of the hip
const RUN: f64 = 5000.;
const OVERHANG: f64 = 550.;

fn rise(run: f64) -> f64 {
    run * PITCH.to_radians().portable_tan()
}

impl House {
    pub(super) fn attic(&mut self) -> Result {
        self.loft_floor()?;
        self.ladder()?;
        let roof = model::RoofDefinition {
            output: output(),
            level: self.attic_level,
            outline: [
                [-700., -700.],
                [12700., -700.],
                [12700., 9300.],
                [-700., 9300.],
            ]
            .map(|p| p.map(length))
            .into(),
            offset: length(RAFTER - rise(OVERHANG)),
            thickness: length(DECK),
            pitch: angle(PITCH),
            direction: angle(0.),
        };
        let edit = model::prepare_roof_construction(
            &self.s,
            self.s.revision(),
            actor(),
            None,
            "Hipped roof",
            &roof,
            &model::RoofConstruction {
                shape: model::RoofShape::Hip,
                base_material: Some(self.colors["Roof deck"]),
                covering: Some((length(COVER), self.colors["Standing seam steel"])),
            },
        )?;
        self.s.commit(edit.prepared)?;
        self.roof.extend(edit.outputs.iter().map(|o| o.body));

        let ridge = self.beam(
            "Ridge purlin",
            [4300., 4300.],
            [7700., 4300.],
            rise(RUN - OVERHANG - 80.) - 260.,
            160.,
            260.,
        )?;
        self.roof.push(ridge);
        for side in EAVES {
            side.frame(self)?;
        }
        Ok(())
    }

    fn beam(
        &mut self,
        name: &str,
        a: [f64; 2],
        b: [f64; 2],
        base: f64,
        width: f64,
        depth: f64,
    ) -> Result<Id> {
        let member = model::StructuralMember {
            output: output(),
            level: Some(self.attic_level),
            offset: length(base),
            start: a.map(length),
            kind: model::StructuralKind::Beam { end: b.map(length) },
            width: length(width),
            depth: length(depth),
        };
        let edit = model::prepare_structural(
            &self.s,
            self.s.revision(),
            actor(),
            None,
            name,
            &member,
            Some(self.colors["Spruce"]),
        )?;
        self.s.commit(edit.prepared)?;
        Ok(member.output.body)
    }

    fn loft_floor(&mut self) -> Result {
        let slab = model::SlabDefinition {
            output: output(),
            level: self.attic_level,
            kind: model::SlabKind::Slab,
            outline: [
                [-150., -150.],
                [12150., -150.],
                [12150., 8750.],
                [-150., 8750.],
            ]
            .map(|p| p.map(length))
            .into(),
            thickness: Some(length(DECK)),
            holes: vec![model::SlabHole {
                id: Id::new(),
                center: [6000., 2700.].map(length),
                width: length(800.),
                depth: length(1400.),
                rotation_deg: 0.,
            }],
            room_walls: vec![],
            pedestal: None,
        };
        let edit = model::prepare_slab(
            &self.s,
            self.s.revision(),
            actor(),
            "Attic floor with ladder opening",
            &slab,
            Some(self.colors["Roof deck"]),
        )?;
        self.s.commit(edit.prepared)?;
        self.attic_parts.push(slab.output.body);

        // Room linings stop at the partitions and on all four sides of the hatch.
        for (i, [x0, x1, y0, y1]) in [
            [150., 4440., 150., 3140.],
            [150., 4440., 3260., 8450.],
            [7560., 11850., 150., 3140.],
            [7560., 11850., 3260., 8450.],
            [4560., 7440., 150., 2000.],
            [4560., 7440., 3400., 8450.],
            [4560., 5600., 2000., 3400.],
            [6400., 7440., 2000., 3400.],
        ]
        .into_iter()
        .enumerate()
        {
            let body = self.block(
                &format!("Loft lining {}", i + 1),
                [x0, y0, 6660.],
                [x1 - x0, y1 - y0, 40.],
                "Porcelain",
            )?;
            self.attic_parts.push(body);
        }

        // Joists span the hall walls. The two trimmers carry the cut joist
        // ends to the full members immediately either side of the opening.
        let mut index = 0;
        let mut joist = |a, b| -> Result {
            index += 1;
            let name = format!("Attic joist {index}");
            let id = self.beam(&name, a, b, -300., 80., 300. - DECK)?;
            self.attic_parts.push(id);
            Ok(())
        };
        for y in [
            -110., 580., 1270., 1960., 3440., 4100., 4760., 5420., 6080., 6740., 7400., 8060.,
            8710.,
        ] {
            joist([-70., y], [12070., y])?;
        }
        for x in [-110., 12110.] {
            joist([x, -150.], [x, 8750.])?;
        }
        for x in [5560., 6440.] {
            joist([x, 2000.], [x, 3400.])?;
        }
        joist([-70., 2700.], [5520., 2700.])?;
        joist([6480., 2700.], [12070., 2700.])
    }

    fn ladder(&mut self) -> Result {
        // A 5:12:13 incline uses stock dimensions with exact decimal lengths, between the hall doors and clear of the stair below.
        // The narrow edge of each stile ends flush with the attic decking.
        let dy = 5. / 13.;
        let dz = 12. / 13.;
        let foot = 3400. - 1235.;
        for (side, x) in [("west", 5680.), ("east", 6275.)] {
            let request = PrimitiveRequest::new(
                format!("Loft ladder · {side} stile"),
                PrimitiveParameters::Box {
                    size: [45., 3211., 93.6].map(length),
                    frame: PrimitiveFrame {
                        origin: [x, foot, 4000.].map(length),
                        u: [1., 0., 0.],
                        v: [0., dy, dz],
                    },
                },
            );
            let s = &mut self.s;
            s.commit(model::prepare_primitive(s, s.revision(), actor(), &request)?.prepared)?;
            paint(s, &[request.body], self.colors["Oak"])?;
            self.attic_parts.push(request.body);
        }
        // Leave the high end of the ladder clear for stepping onto the floor.
        for (side, x) in [("west", 5540.), ("east", 6400.)] {
            for y in [2000., 3340.] {
                let post = self.block(
                    &format!("Loft ladder · {side} post {y}"),
                    [x, y, 7000.],
                    [60., 60., 850.],
                    "Oak",
                )?;
                self.attic_parts.push(post);
            }
            let rail = self.block(
                &format!("Loft ladder · {side} rail"),
                [x, 2000., 7850.],
                [60., 1400., 50.],
                "Oak",
            )?;
            self.attic_parts.push(rail);
        }
        let rail = self.block(
            "Loft ladder · end rail",
            [5540., 1950., 7850.],
            [920., 50., 50.],
            "Oak",
        )?;
        self.attic_parts.push(rail);
        for i in 1..12 {
            let h = f64::from(i) * 250.;
            let id = self.block(
                &format!("Loft ladder · tread {i}"),
                [5725., foot + h * 5. / 12. - 80., 4000. + h],
                [550., 60., 32.],
                "Oak",
            )?;
            self.attic_parts.push(id);
        }
        Ok(())
    }
}

// A local (along eave, uphill run) frame for each facet. Cutting the strips
// at the two hip lines keeps every jack rafter and seam on its own facet.
struct Eave {
    name: &'static str,
    corner: [f64; 2],
    tangent: [f64; 2],
    bearing: f64,
    width: f64,
}
const EAVES: [Eave; 4] = [
    Eave {
        name: "Street",
        corner: [-700., -700.],
        tangent: [1., 0.],
        bearing: 90.,
        width: 13400.,
    },
    Eave {
        name: "East",
        corner: [12700., -700.],
        tangent: [0., 1.],
        bearing: 180.,
        width: 10000.,
    },
    Eave {
        name: "Garden",
        corner: [12700., 9300.],
        tangent: [-1., 0.],
        bearing: -90.,
        width: 13400.,
    },
    Eave {
        name: "West",
        corner: [-700., 9300.],
        tangent: [0., -1.],
        bearing: 0.,
        width: 10000.,
    },
];

impl Eave {
    fn xy(&self, [t, d]: [f64; 2]) -> [f64; 2] {
        let [a, b] = self.tangent;
        [
            self.corner[0] + a * t - b * d,
            self.corner[1] + b * t + a * d,
        ]
    }
    fn frame(&self, house: &mut House) -> Result {
        let w = self.width;
        let long = w > 2. * RUN;
        let eave = -rise(OVERHANG);
        let skin = RAFTER + DECK + COVER;
        let extra = if long { 30. } else { 0. };
        let [x, y] = self.xy([-extra, -30.]);
        let [x1, y1] = self.xy([w + extra, 0.]);
        let fascia = house.block(
            &format!("{} fascia", self.name),
            [x.min(x1), y.min(y1), 7000. + eave - SOFFIT],
            [(x1 - x).abs(), (y1 - y).abs(), skin + SOFFIT],
            "Slate",
        )?;
        house.roof.push(fascia);

        let mut strip = |label: &str,
                         points: [[f64; 2]; 4],
                         offset: f64,
                         thickness: f64,
                         material: &str|
         -> Result {
            let low = points.iter().map(|p| p[1]).fold(RUN, f64::min);
            let roof = model::RoofDefinition {
                output: output(),
                level: house.attic_level,
                outline: points.map(|p| self.xy(p).map(length)).into(),
                offset: length(eave + rise(low) + offset),
                thickness: length(thickness),
                pitch: angle(PITCH),
                direction: angle(self.bearing),
            };
            let s = &mut house.s;
            let edit = model::prepare_roof_construction(
                s,
                s.revision(),
                actor(),
                None,
                &format!("{} · {label}", self.name),
                &roof,
                &model::RoofConstruction {
                    base_material: Some(house.colors[material]),
                    ..Default::default()
                },
            )?;
            s.commit(edit.prepared)?;
            house.roof.push(roof.output.body);
            Ok(())
        };
        // Close the projecting eaves between the fascia and wall head.
        strip(
            "Soffit",
            [
                [0., 0.],
                [w, 0.],
                [w - OVERHANG, OVERHANG],
                [OVERHANG, OVERHANG],
            ],
            -SOFFIT,
            SOFFIT,
            "Spruce",
        )?;
        // At the two triangular ends the pair of hip cheeks meet on the
        // centreline. The long facets continue the cheeks to the ridge.
        for (end, mirror) in [("left", false), ("right", true)] {
            let inner = if long {
                [RUN + HIP, RUN]
            } else {
                [RUN, RUN - HIP]
            };
            let mut profile = [[0., 0.], [HIP, 0.], inner, [RUN, RUN]];
            if mirror {
                profile = profile.map(|[x, y]| [w - x, y]);
                profile.reverse();
            }
            strip(&format!("{end} hip rafter"), profile, 0., RAFTER, "Spruce")?;
            strip(&format!("{end} hip cap"), profile, skin, 30., "Zinc")?;
        }
        if long {
            strip(
                "Ridge cap",
                [
                    [RUN, RUN - HIP],
                    [w - RUN, RUN - HIP],
                    [w - RUN - HIP, RUN],
                    [RUN + HIP, RUN],
                ],
                skin,
                30.,
                "Zinc",
            )?;
        }
        let count = if long { 11 } else { 8 };
        for i in 0..count {
            let mid = (f64::from(i) + 0.5) * w / f64::from(count);
            let profile = |half: f64, stop: f64| {
                let left = mid - half;
                let right = mid + half;
                let end = |t: f64| (t.min(w - t) - HIP).min(stop);
                [
                    [left, 0.],
                    [right, 0.],
                    [right, end(right)],
                    [left, end(left)],
                ]
            };
            strip(
                &format!("Rafter {}", i + 1),
                profile(45., RUN),
                0.,
                RAFTER,
                "Spruce",
            )?;
            strip(
                &format!("Standing seam {}", i + 1),
                profile(12., RUN - HIP),
                skin,
                35.,
                "Zinc",
            )?;
        }
        Ok(())
    }
}
