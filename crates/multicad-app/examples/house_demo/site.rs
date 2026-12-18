use super::*;
use model::{PathGrade as Grade, PavingKind as P, RampDatum};
use multicad_core::plants::{self, PlantKind};

impl House {
    fn path(
        &mut self,
        name: &str,
        kind: P,
        route: &[[f64; 2]],
        width: f64,
        grade: Grade,
        color: &str,
    ) -> Result {
        let s = &mut self.s;
        let def = model::PavingDefinition {
            output: output(),
            kind,
            route: route.iter().map(|p| p.map(length)).collect(),
            width: length(width),
            grade,
        };
        let edit = model::prepare_paving(
            s,
            s.revision(),
            actor(),
            None,
            name,
            &def,
            Some(self.colors[color]),
        )?;
        s.commit(edit.prepared)?;
        self.site.push(def.output.body);
        Ok(())
    }
    fn plant(
        &mut self,
        name: &str,
        kind: PlantKind,
        position: [f64; 3],
        height: f64,
        spread: f64,
    ) -> Result {
        let s = &mut self.s;
        let request = plants::PlantPlaceRequest::new(
            s,
            plants::generic_definition(kind)?,
            name.into(),
            height,
            spread,
            Placement {
                translation_mm: position,
                ..Default::default()
            },
        )?;
        s.commit(plants::prepare_place(s, s.revision(), actor(), &request)?)?;
        self.site.push(request.placement.instance);
        Ok(())
    }
    pub(super) fn landscape(&mut self) -> Result {
        let s = &mut self.s;
        s.commit(model::prepare_ground(
            s,
            s.revision(),
            actor(),
            Some(&model::GroundDefinition {
                elevation_mm: 0.,
                patches: vec![model::GradePatch {
                    center_mm: [-2600., 5900.],
                    half_size_mm: [2000., 3800.],
                    rise_mm: 520.,
                }],
            }),
        )?)?;
        let site = model::ground(s.document())?.ok_or("Missing grade")?.0;
        let flat = |z| Grade::Graded {
            start: length(z),
            end: length(z),
        };
        // Keep an opening through the lawn over the entire basement footprint.
        for (name, y, width, x0, x1) in [
            ("West bank", 4300., 8900., -6500., -150.),
            ("East lawn", 4300., 8900., 12150., 18500.),
            ("Back garden", 11000., 4500., -6500., 18500.),
            ("West border", -1575., 2850., -6500., -5850.),
            ("Hedge bed", -2225., 1550., -4550., 5000.),
            ("Ramp bed", -800., 1300., -4100., 5000.),
            ("East verge", -1575., 2850., 7000., 18500.),
            ("South verge", -11250., 1500., -6500., 18500.),
        ] {
            self.path(
                name,
                P::Walkway,
                &[[x0, y], [x1, y]],
                width,
                Grade::Ground { site },
                "Lawn",
            )?;
        }
        self.path(
            "Linden Street carriageway",
            P::Driveway,
            &[[-6500., -7500.], [18500., -7500.]],
            6000.,
            flat(-75.),
            "Asphalt",
        )?;
        self.path(
            "Footpath",
            P::Walkway,
            &[[-6500., -3750.], [18500., -3750.]],
            1500.,
            flat(0.),
            "Sandstone",
        )?;
        self.path(
            "Garden approach",
            P::Walkway,
            &[[-5200., -3000.], [-5200., -800.], [-4100., -800.]],
            1300.,
            flat(0.),
            "Sandstone",
        )?;
        self.path(
            "Side ramp",
            P::Ramp,
            &[[-4100., -800.], [5000., -800.]],
            1300.,
            Grade::Ramp {
                ends: Box::new([
                    RampDatum::Ground { id: site },
                    RampDatum::Level { id: self.levels[1] },
                ]),
            },
            "Concrete",
        )?;
        for j in 0..7 {
            let id = self.block(
                &format!("Centre line {}", j + 1),
                [-6000. + j as f64 * 3600., -7560., -75.],
                [1800., 120., 4.],
                "Porcelain",
            )?;
            self.site.push(id);
        }
        for (name, x, y, z, height, spread) in [
            ("West linden", -2600., 5900., 520., 7350., 4200.),
            ("Garden linden", 13400., 10900., 0., 6900., 4300.),
            ("Street linden", 16400., -1000., 0., 5100., 3100.),
            ("Orchard", 1500., 11100., 0., 5300., 3400.),
        ] {
            self.plant(name, PlantKind::Tree, [x, y, z], height, spread)?;
        }
        for (index, x) in [300., 1470., 2640., 3810., 8120., 9290., 10460., 11630.]
            .into_iter()
            .enumerate()
        {
            self.plant(
                &format!("Hedge {}", index + 1),
                PlantKind::Shrub,
                [x, -2220., 0.],
                if index % 2 == 0 { 940. } else { 790. },
                1130.,
            )?;
        }
        for j in 0..5 {
            let id = self.block(
                &format!("Approach tread {}", j + 1),
                [5000., -3000. + 310. * j as f64, 0.],
                [2000., 310., (1. + j as f64) * 1000. / 6.],
                "Sandstone",
            )?;
            self.entrance.push(id);
        }
        for (name, pos, size, color) in [
            (
                "Landing",
                [5000., -1450., 0.],
                [2000., 1300., 1000.],
                "Sandstone",
            ),
            (
                "Entrance door",
                [5400., -50., 1000.],
                [1200., 82., 2250.],
                "Oak",
            ),
            (
                "Pull handle",
                [5510., -120., 1810.],
                [48., 70., 620.],
                "Slate",
            ),
            (
                "Entry canopy",
                [4440., -1760., 3460.],
                [3120., 1610., 150.],
                "Slate",
            ),
            (
                "Porch screen",
                [7260., -1580., 0.],
                [120., 1430., 3460.],
                "Oak",
            ),
        ] {
            let id = self.block(name, pos, size, color)?;
            self.entrance.push(id);
        }
        for j in 0..5 {
            let id = self.block(
                &format!("Cedar fin {}", j + 1),
                [4540. + 160. * j as f64, -330., 1000.],
                [80., 180., 2460.],
                "Oak",
            )?;
            self.entrance.push(id);
        }
        Ok(())
    }
}
