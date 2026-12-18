use super::*;
use multicad_core::equipment::{self, CeilingDatum, HostPlacement, Kind};

impl House {
    fn fixture(&mut self, i: usize, kind: Kind, xy: [f64; 2], rotation: f64) -> Result {
        let preset = kind.preset();
        let host = if kind == Kind::CeilingLuminaire {
            HostPlacement::Ceiling {
                xy: xy.map(length),
                datum: CeilingDatum::LevelUnderside,
                drop: length(45.),
                rotation: angle(rotation),
            }
        } else {
            HostPlacement::Floor {
                xy: xy.map(length),
                height: length(preset.mounting_height_mm),
                rotation: angle(rotation),
            }
        };
        let s = &mut self.s;
        let request = equipment::EquipmentPlaceRequest::new(
            s,
            equipment::generic_definition(kind)?,
            preset.name.into(),
            preset.size_mm,
            self.levels[i],
            host,
        )?;
        s.commit(equipment::prepare_place(
            s,
            s.revision(),
            actor(),
            &request,
        )?)?;
        self.floors[i].plan.push(request.placement.instance);
        Ok(())
    }
    pub(super) fn furnish(&mut self) -> Result {
        for (i, kind, xy, rotation) in [
            (0, Kind::WashingMachine, [8000., 8100.], 0.),
            (0, Kind::Dryer, [8700., 8100.], 0.),
            (1, Kind::Refrigerator, [8080., 8040.], 0.),
            (1, Kind::CookerOven, [8900., 8120.], 0.),
            (1, Kind::KitchenSink, [10100., 8150.], 0.),
            (1, Kind::Dishwasher, [11100., 8120.], 0.),
            (2, Kind::Bathtub, [2240., 8050.], 0.),
            (2, Kind::Shower, [640., 7930.], 0.),
            (2, Kind::Toilet, [4040., 6410.], -90.),
            (2, Kind::Washbasin, [380., 4700.], 90.),
            (2, Kind::CeilingLuminaire, [2310., 5550.], 0.),
        ] {
            self.fixture(i, kind, xy, rotation)?;
        }
        for (i, name, [x, y, z], size, color) in [
            (
                0,
                "Workbench",
                [300., 7500., 0.],
                [2700., 800., 900.],
                "Oak",
            ),
            (
                0,
                "Pantry shelves",
                [11020., 480., 0.],
                [600., 2300., 2100.],
                "Oak",
            ),
            (
                1,
                "Kitchen base",
                [9330., 7860., 0.],
                [1350., 580., 670.],
                "Oak",
            ),
            (
                1,
                "Dining table",
                [8720., 5100., 0.],
                [1850., 950., 760.],
                "Oak",
            ),
            (
                1,
                "Window seat",
                [740., 7480., 0.],
                [3080., 880., 470.],
                "Teal",
            ),
            (
                1,
                "Reading table",
                [1450., 5800., 0.],
                [1600., 770., 420.],
                "Oak",
            ),
            (
                2,
                "Bed frame",
                [8630., 6140., 0.],
                [2020., 2240., 330.],
                "Oak",
            ),
            (
                2,
                "Mattress",
                [8670., 6180., 330.],
                [1940., 2160., 250.],
                "Linen",
            ),
            (2, "Vanity", [156., 4230., 0.], [460., 940., 650.], "Oak"),
            (
                2,
                "Mirror",
                [150., 4240., 1020.],
                [30., 920., 890.],
                "Glazing",
            ),
            (
                2,
                "Basin mixer",
                [240., 4650., 850.],
                [48., 48., 180.],
                "Zinc",
            ),
            (
                2,
                "Mixer spout",
                [288., 4650., 990.],
                [170., 48., 40.],
                "Zinc",
            ),
            (
                2,
                "Linen cabinet",
                [168., 3340., 0.],
                [470., 660., 2040.],
                "Oak",
            ),
            (
                2,
                "Towel rail",
                [4390., 7040., 1220.],
                [50., 900., 50.],
                "Zinc",
            ),
            (
                2,
                "Bath towel",
                [4350., 7220., 650.],
                [40., 540., 610.],
                "Teal",
            ),
            (
                2,
                "Shower column",
                [179., 7900., 860.],
                [45., 45., 1300.],
                "Zinc",
            ),
            (
                2,
                "Rain head",
                [224., 7780., 2120.],
                [430., 270., 40.],
                "Zinc",
            ),
            (
                2,
                "Tub filler",
                [3140., 8010., 0.],
                [56., 56., 735.],
                "Zinc",
            ),
            (
                2,
                "Tub spout",
                [2940., 8010., 680.],
                [200., 56., 55.],
                "Zinc",
            ),
            (
                2,
                "Shower control",
                [150., 7820., 1040.],
                [29., 200., 120.],
                "Zinc",
            ),
            (
                2,
                "Shower bracket",
                [150., 7900., 1930.],
                [29., 45., 45.],
                "Zinc",
            ),
            (
                2,
                "Drawer pull",
                [616., 4380., 490.],
                [28., 640., 26.],
                "Zinc",
            ),
            (
                2,
                "Lower pull",
                [616., 4380., 206.],
                [28., 640., 26.],
                "Zinc",
            ),
            (2, "Bath mat", [870., 4240., 0.], [610., 920., 16.], "Teal"),
        ] {
            let id = self.block(name, [x, y, z + LEVELS[i].1], size, color)?;
            self.floors[i].plan.push(id);
        }
        Ok(())
    }
}
