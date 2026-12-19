//! Four isolated bracket loads. The solver cannot derive the reaction split
//! for a continuous plate with several parallel paths to the same support.
use super::*;
use multicad_core::{
    simulation::{
        self, ConnectionCheck, ConnectionKind, ForceInput, ForceStudy,
        catalog::{self, Base, Setup},
    },
    symbols::{self, SymbolPlaceRequest},
};
use std::f64::consts::FRAC_1_SQRT_2;

impl House {
    pub(super) fn canopy(&mut self) -> Result {
        let lib = project_file::read(
            &mut &include_bytes!("../../../../library/wood-screw-bitork-din571-d6-l60.tcd")[..],
            Default::default(),
            &project_file::supported_capabilities(),
        )?
        .project;
        let (_, definition) = symbols::definitions(&lib.document)?
            .pop()
            .ok_or("Missing DIN 571")?;
        let imported = symbols::prepare_import(&self.s, self.s.revision(), actor(), &definition)?;
        let screw = imported.definition;
        self.s.commit(imported.prepared)?;

        // The masonry facade ends at y=-150. The separate header is the fixed
        // boundary and the receiver for the plugs, clear of the door and fins.
        let header = self.block(
            "Fixed header · C20/25",
            [5280., -250., 3280.],
            [1440., 100., 360.],
            "Concrete",
        )?;
        let mut members = vec![header];
        let mut bays = Vec::new();
        for (i, downward) in [90., 120., 165., 240.].into_iter().enumerate() {
            let n = i + 1;
            let x = 5460. + 360. * i as f64;
            let plate = self.block(
                &format!("Wall plate {n}"),
                [x - 45., -264., 3290.],
                [90., 14., 310.],
                "Standing seam steel",
            )?;
            let arm = self.block(
                &format!("Bracket arm {n}"),
                [x - 12., -1380., 3540.],
                [24., 1116., 60.],
                "Standing seam steel",
            )?;
            let panel = self.block(
                &format!("Canopy panel {n}"),
                [x - 179., -1464., 3600.],
                [358., 1200., 6.],
                "Standing seam steel",
            )?;
            let s = &mut self.s;
            let placement = SymbolPlaceRequest::new(
                s.document(),
                screw,
                &format!("Canopy screw {n} · DIN 571 6 × 60"),
                Default::default(),
                Placement {
                    translation_mm: [x, -264., 3490.],
                    rotation_xyzw: [-FRAC_1_SQRT_2, 0., 0., FRAC_1_SQRT_2],
                },
            )?;
            s.commit(symbols::prepare_place(s, s.revision(), actor(), &placement)?.prepared)?;
            members.extend([plate, arm, panel, placement.instance]);
            bays.push((plate, arm, panel, placement.instance, downward));
        }
        let s = &mut self.s;
        let name = "Entrance canopy";
        hierarchy::group(s, None, name, members.clone())?;
        // Include the solids in the site and elevation drawing selections
        // without moving them from the study scope into the entrance group.
        self.entrance.extend(members);
        let scope = hierarchy::container(
            s,
            None,
            name,
            multicad_core::hierarchy::ContainerKind::Group,
        )?;
        let info = Compiler {
            omit_display: true,
            ..Compiler::default()
        }
        .compile(s.document(), s.revision())?
        .assembly_evaluation();
        let path = |id| {
            info.leaves
                .iter()
                .find(|l| l.path.root == id || l.component == id)
                .map(|l| l.path.clone())
                .ok_or("Missing canopy component")
        };
        let mut study = ForceStudy {
            scope: Some(scope),
            fixed: [path(header)?].into(),
            acceleration_m_s2: [0.; 3],
            fallback_modulus_mpa: 200_000.,
            ..Default::default()
        };
        for (plate, arm, panel, screw, downward) in bays {
            let link = [path(header)?, path(plate)?];
            let marker = path(screw)?;
            let (axis, install) = catalog::installation(
                s.document(),
                s.parameters(),
                &info,
                &link,
                &marker,
                Setup {
                    receiver: 0,
                    base: Base::Concrete,
                    grip_mm: 14.,
                    contact_mm: Some(180.),
                },
            )?;
            study.rigid_links.extend([
                link.clone(),
                [path(plate)?, path(arm)?],
                [path(arm)?, path(panel)?],
                [path(plate)?, marker.clone()],
            ]);
            study.connections.push(ConnectionCheck {
                link,
                axis,
                markers: [marker].into(),
                kind: ConnectionKind::Library { install },
            });
            study.inputs.insert(
                path(panel)?,
                ForceInput {
                    force_n: [0., -25., -downward],
                    ..Default::default()
                },
            );
        }
        simulation::save_force_study(s, &info, &study, name, None)?;
        Ok(())
    }
}
