//! Manufacturer tables are intentionally distinct. KOP characteristic
//! resistances are not working loads or grades of the DIN 571 envelope.
use super::{ConnectionCheck, positive};
use crate::{
    document::{Document, EntityId},
    materials,
    model::{self, AssemblyEvaluationInfo, AssemblyLeafReceipt, OccurrencePath},
    parameters::EvaluatedParameters,
    project_file::ContentHash,
};
use multicad_precision::PortableMath as _;
use serde::{Deserialize, Serialize};

pub const FISCHER: &str = "https://fiproductmedia.azureedge.net/media/Load%20Tables/Load%20Tables%20fischer/LT_01_DUOPOWER-EN.pdf";
pub const KOP: &str =
    "https://www.rothoblaas.com/attachments/09_KOP_EN.pdf?id=271700&si=250&st=product#page=4";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Base {
    Concrete,
    Brick,
    SandLime,
    Aac2,
    Aac4,
    Plasterboard,
    Fibreboard,
    TimberParallel,
    TimberAcross,
}

impl Base {
    pub const ALL: [Base; 9] = [
        Self::Concrete,
        Self::Brick,
        Self::SandLime,
        Self::Aac2,
        Self::Aac4,
        Self::Plasterboard,
        Self::Fibreboard,
        Self::TimberParallel,
        Self::TimberAcross,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Concrete => "Concrete ≥ C20/25",
            Self::Brick => "Solid brick ≥ Mz 12",
            Self::SandLime => "Solid sand-lime ≥ KS 12",
            Self::Aac2 => "Aerated concrete ≥ AAC 2",
            Self::Aac4 => "Aerated concrete ≥ AAC 4",
            Self::Plasterboard => "Gypsum plasterboard · 12.5 mm",
            Self::Fibreboard => "Gypsum fibreboard · 12.5 mm",
            Self::TimberParallel => "Timber · shear along grain",
            Self::TimberAcross => "Timber · shear across grain",
        }
    }

    /// Suggestions only. A material name is never a strength declaration.
    pub fn suggest(name: &str) -> Option<Self> {
        let name = name.to_lowercase();
        if name.contains("aac 4") {
            Some(Self::Aac4)
        } else if name.contains("aac 2") {
            Some(Self::Aac2)
        } else if name.contains("aerated") || name.contains("porenbeton") {
            None
        } else if name.contains("concrete") || name.contains("beton") {
            Some(Self::Concrete)
        } else if name.contains("plasterboard") || name.contains("gipskarton") {
            Some(Self::Plasterboard)
        } else if name.contains("gypsum fibreboard") || name.contains("gipsfaser") {
            Some(Self::Fibreboard)
        } else if name.contains("sand-lime") || name.contains("kalksand") {
            Some(Self::SandLime)
        } else if name.contains("brick") || name.contains("ziegel") {
            Some(Self::Brick)
        } else if name.contains("timber")
            || name.contains("solid wood")
            || name.contains("vollholz")
        {
            Some(Self::TimberAcross)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Installation {
    pub base: Base,
    pub receiver: usize,
    pub diameter_mm: u8,
    pub length_mm: u16,
    pub grip_mm: f64,
    pub contact_mm: Option<f64>,
    pub stamp: ContentHash,
    /// Position on the receiver face and unit heading of the placed screw.
    pub origin_mm: [f64; 3],
    pub direction: i8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rating {
    Wall {
        plug: &'static str,
        recommended_n: f64,
        hole_mm: u8,
        depth_mm: u8,
        edge_mm: u8,
    },
    Timber {
        shear_n: f64,
        withdrawal_n: f64,
        head_n: f64,
        tension_n: f64,
        yield_nm: f64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Comparison {
    pub tension_n: f64,
    pub resultant_n: f64,
    pub rating: Rating,
    /// Wall plug only. Characteristic timber data has no working-load verdict.
    pub ratio: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedScrew {
    pub diameter_mm: u8,
    pub length_mm: u16,
    pub axis: usize,
    pub direction: i8,
    pub head: [f64; 3],
}

pub fn placed_screw(
    doc: &Document,
    params: &EvaluatedParameters,
    leaf: &AssemblyLeafReceipt,
) -> Option<PlacedScrew> {
    let source = model::read_mechanical_part(doc, leaf.producer).ok()?;
    if source.output.body != leaf.component
        || !source
            .provenance
            .as_ref()?
            .catalog_id
            .starts_with("toskcad.sourced.wood-screw.bitork-din571.")
    {
        return None;
    }
    let part = source.parameters.resolve(params).ok()?;
    let pose = part.mount_pose().then(leaf.pose).ok()?;
    let model::ResolvedMechanicalPart::WoodScrew { parameters: s } = part else {
        return None;
    };
    let axis = pose.vector([0., 0., 1.]);
    let index = axis.iter().position(|v| v.abs() > 1. - 1e-10)?;
    let diameter_mm = s.nominal_diameter_mm as u8;
    let length_mm = s.underhead_length_mm as u16;
    if f64::from(diameter_mm) != s.nominal_diameter_mm
        || f64::from(length_mm) != s.underhead_length_mm
    {
        return None;
    }
    Some(PlacedScrew {
        diameter_mm,
        length_mm,
        axis: index,
        direction: axis[index].signum() as i8,
        head: pose.translation_mm,
    })
}

pub fn receiver_material(
    doc: &Document,
    leaf: &AssemblyLeafReceipt,
) -> Result<EntityId, &'static str> {
    let props = materials::resolve(doc, leaf.component)
        .map_err(|_| "Cannot read the receiving material.")?;
    let assigned = props
        .material
        .or_else(|| props.stock.map(|(_, s)| s.material));
    if let Ok(wall) = model::read_wall(doc, leaf.producer) {
        return match model::read_wall_construction(doc, wall.wall_type)
            .map_err(|_| "Cannot read the wall construction.")?
        {
            model::WallTypeConstruction::Uniform(w) => assigned
                .or(w.material)
                .ok_or("Assign a material to the receiving part."),
            model::WallTypeConstruction::Layered(w) => {
                let mut layers =
                    w.layers.layers.iter().filter(|l| {
                        !matches!(l.construction, model::WallLayerKind::Coating { .. })
                    });
                match (layers.next().map(|l| &l.construction), layers.next()) {
                    (Some(model::WallLayerKind::Solid { material, .. }), None) => Ok(*material),
                    _ => Err("Layered walls need a separate check of the anchoring layer."),
                }
            }
        };
    }
    assigned.ok_or("Assign a material to the receiving part.")
}

impl Installation {
    pub fn rating(self) -> Result<Rating, &'static str> {
        use Base::*;
        if self.receiver > 1
            || !positive(self.grip_mm)
            || !self.contact_mm.is_none_or(positive)
            || !self.origin_mm.iter().all(|v| v.is_finite())
            || !matches!(self.direction, 1 | -1)
        {
            return Err("Check the fixture thickness and contact arm.");
        }
        let d = self.diameter_mm;
        let l = self.length_mm;
        // Rothoblaas KOP, EN sheet 09-25 pp. 3-5. Characteristic kN
        // converted to N. Predrilled timber/timber only, rho_k = 385.
        if matches!(self.base, TimberParallel | TimberAcross) {
            let (parallel, across, withdrawal_n) = match (d, l) {
                (8, 60) => (3460., 2820., 3610.),
                (8, 70) => (3700., 2960., 4210.),
                (8, 80) => (3960., 3120., 4810.),
                (8, 100) => (4050., 3470., 6010.),
                (10, 80) => (5500., 4410., 6410.),
                (10, 100) => (6130., 4790., 8010.),
                _ => return Err("No KOP timber table for this screw size."),
            };
            if (self.grip_mm - 0.4 * f64::from(l)).abs() > 1e-6 {
                return Err("KOP needs a side member 40% of the screw length and 60% penetration.");
            }
            let (head_n, tension_n, yield_nm) = if d == 8 {
                (3320., 13000., 16.9)
            } else {
                (5610., 21230., 30.)
            };
            return Ok(Rating::Timber {
                shear_n: if self.base == TimberParallel {
                    parallel
                } else {
                    across
                },
                withdrawal_n,
                head_n,
                tension_n,
                yield_nm,
            });
        }
        // fischer LT_01_DUOPOWER-EN. Single plug, specified screw diameter
        // only. First matching short plug, never infer a deeper installation.
        let (i, plug, hole_mm, depth_mm, edge_mm, penetration) = match d {
            4 => (0, "5 × 25", 5, 35, 30, 29.),
            5 => (1, "6 × 30", 6, 40, 35, 35.),
            6 => (2, "8 × 40", 8, 50, 50, 46.),
            8 => (3, "10 × 50", 10, 60, 65, 58.),
            10 => (4, "12 × 60", 12, 90, 80, 70.),
            _ => return Err("No DuoPower table for this wood screw diameter."),
        };
        if f64::from(l) - self.grip_mm + 1e-6 < penetration {
            return Err("Screw too short for the fixture and plug.");
        }
        let recommended_n = match self.base {
            Concrete => [400., 950., 1100., 2150., 3300.],
            Brick => [300., 500., 620., 1200., 1300.],
            SandLime => [500., 1000., 1250., 2200., 2800.],
            Aac2 => [50., 100., 100., 200., 240.],
            Aac4 => [250., 380., 420., 600., 1000.],
            Plasterboard => [120., 150., 150., 150., 0.],
            Fibreboard => [240., 330., 350., 500., 0.],
            TimberParallel | TimberAcross => unreachable!(),
        }[i];
        if recommended_n == 0. {
            return Err("No recommended load for this plug and substrate.");
        }
        Ok(Rating::Wall {
            plug,
            recommended_n,
            hole_mm,
            depth_mm,
            edge_mm,
        })
    }

    pub(super) fn compare(
        self,
        axis: usize,
        shear: f64,
        normal: f64,
        moment: [f64; 3],
    ) -> Result<Comparison, String> {
        let opening = moment[(axis + 1) % 3].portable_hypot(moment[(axis + 2) % 3]);
        if moment[axis].abs() > 1e-9 {
            return Err("Torsion requires a separate anchor analysis.".into());
        }
        let lift = if opening > 1e-9 {
            opening * 1000.
                / self
                    .contact_mm
                    .ok_or("Enter the contact arm for this opening moment.")?
        } else {
            0.
        };
        let tension_n = lift + (-normal * f64::from(self.direction)).max(0.);
        let resultant_n = shear.portable_hypot(tension_n);
        if !resultant_n.is_finite() {
            return Err("Connection demand is outside the calculation range.".into());
        }
        let rating = self.rating()?;
        let ratio = match rating {
            Rating::Wall { recommended_n, .. } => Some(resultant_n / recommended_n),
            Rating::Timber { .. } => None,
        };
        Ok(Comparison {
            tension_n,
            resultant_n,
            rating,
            ratio,
        })
    }
}

/// Capture the actual placement and material. A saved confirmation only
/// applies while these inputs still match, never to a replacement part.
pub fn installation(
    doc: &Document,
    params: &EvaluatedParameters,
    info: &AssemblyEvaluationInfo,
    link: &[OccurrencePath; 2],
    screw: &OccurrencePath,
    setup: Setup,
) -> Result<(usize, Installation), &'static str> {
    let find = |p: &OccurrencePath| {
        info.leaves
            .iter()
            .find(|l| &l.path == p)
            .ok_or("Choose a current placed part.")
    };
    let receiver = find(link.get(setup.receiver).ok_or("Choose a receiving part.")?)?;
    let fixture = find(&link[1 - setup.receiver])?;
    if link.contains(screw) {
        return Err("Choose a separate screw for this joint.");
    }
    let leaf = find(screw)?;
    let installed = placed_screw(doc, params, leaf)
        .ok_or("Select a placed DIN 571 library screw aligned to a world axis.")?;
    let material = receiver_material(doc, receiver)?;
    let signature = (
        receiver,
        fixture,
        leaf,
        doc.get(material),
        doc.get(receiver.producer),
        doc.get(fixture.producer),
        doc.get(leaf.producer),
        receiver_material(doc, fixture)
            .ok()
            .and_then(|id| doc.get(id)),
    );
    let stamp = ContentHash::of(
        &serde_json::to_vec(&signature).map_err(|_| "Cannot read the receiving material.")?,
    );
    let mut origin_mm = installed.head;
    origin_mm[installed.axis] += setup.grip_mm * f64::from(installed.direction);
    Ok((
        installed.axis,
        Installation {
            base: setup.base,
            receiver: setup.receiver,
            grip_mm: setup.grip_mm,
            contact_mm: setup.contact_mm,
            diameter_mm: installed.diameter_mm,
            length_mm: installed.length_mm,
            direction: installed.direction,
            stamp,
            origin_mm,
        },
    ))
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Setup {
    pub receiver: usize,
    pub base: Base,
    pub grip_mm: f64,
    pub contact_mm: Option<f64>,
}

impl Installation {
    pub(super) fn verify(
        self,
        doc: &Document,
        params: &EvaluatedParameters,
        info: &AssemblyEvaluationInfo,
        check: &ConnectionCheck,
    ) -> Result<(), String> {
        let marker = check.markers.first().ok_or("Choose one library screw.")?;
        let actual = installation(
            doc,
            params,
            info,
            &check.link,
            marker,
            Setup {
                receiver: self.receiver,
                base: self.base,
                grip_mm: self.grip_mm,
                contact_mm: self.contact_mm,
            },
        )?;
        if actual != (check.axis, self) {
            return Err("The screw or material changed. Confirm the installation again.".into());
        }
        Ok(())
    }

    pub(super) fn check_position(
        self,
        axis: usize,
        parts: [[[f64; 3]; 2]; 2],
    ) -> Result<(), String> {
        let [lo, hi] = parts[self.receiver];
        let [front, back] = parts[1 - self.receiver];
        let positive = self.direction == 1;
        let face = if positive { lo[axis] } else { hi[axis] };
        let joint = if positive { back[axis] } else { front[axis] };
        if (face - self.origin_mm[axis]).abs() > 1e-4
            || (face - joint).abs() > 1e-4
            || (back[axis] - front[axis] - self.grip_mm).abs() > 1e-4
            || (0..3).any(|i| {
                i != axis
                    && (self.origin_mm[i] < lo[i].max(front[i])
                        || self.origin_mm[i] > hi[i].min(back[i]))
            })
        {
            return Err(
                "Check screw seating, fixture thickness and contact at the receiver.".into(),
            );
        }
        let thickness = hi[axis] - lo[axis];
        let penetration = f64::from(self.length_mm) - self.grip_mm;
        let mut depth = penetration;
        if let Rating::Wall {
            depth_mm, edge_mm, ..
        } = self.rating()?
        {
            depth = depth.max(f64::from(depth_mm));
            if self.base == Base::Concrete
                && (0..3).any(|i| {
                    i != axis
                        && (self.origin_mm[i] - lo[i]).min(hi[i] - self.origin_mm[i])
                            < f64::from(edge_mm)
                })
            {
                return Err("The concrete edge distance is below the plug minimum.".into());
            }
        }
        if matches!(self.base, Base::Plasterboard | Base::Fibreboard) {
            if (thickness - 12.5).abs() > 1e-4 {
                return Err("This rating requires one 12.5 mm board.".into());
            }
        } else if thickness + 1e-4 < depth {
            return Err("The receiving part is too thin for this installation.".into());
        }
        Ok(())
    }
}

/// Geometry envelopes omit thread and point details. Use the existing
/// supplier weight only while every reference dimension still matches.
pub(super) fn library_mass_kg(
    doc: &Document,
    leaf: &AssemblyLeafReceipt,
    params: &mut Option<EvaluatedParameters>,
) -> Option<f64> {
    #[derive(Deserialize)]
    struct Table {
        entries: Vec<Entry>,
    }
    #[derive(Deserialize)]
    struct Entry {
        id: String,
        source_weight_g: f64,
    }
    static TABLE: std::sync::OnceLock<Table> = std::sync::OnceLock::new();
    let source = model::read_mechanical_part(doc, leaf.producer).ok()?;
    let reference = source.provenance.as_ref()?;
    let id = reference.catalog_id.strip_prefix("toskcad.sourced.")?;
    if source.output.body != leaf.component || reference.revision != "wood screw curation 1" {
        return None;
    }
    let table = TABLE.get_or_init(|| {
        serde_json::from_str(include_str!(
            "../../../../library/wood-screws-curation.json"
        ))
        .expect("validated wood screw catalog")
    });
    let entry = table.entries.iter().find(|e| e.id == id)?;
    if params.is_none() {
        *params = crate::parameters::evaluate(doc).ok();
    }
    source
        .matches_reference_dimensions(params.as_ref()?)
        .ok()?
        .then_some(entry.source_weight_g / 1000.)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn plug() -> Installation {
        Installation {
            base: Base::Concrete,
            diameter_mm: 6,
            length_mm: 60,
            grip_mm: 14.,
            contact_mm: Some(60.),
            receiver: 0,
            stamp: ContentHash::of(b"test"),
            direction: 1,
            origin_mm: [0.; 3],
        }
    }
    #[test]
    fn duopower_recommendations_use_resultant_not_independent_limits() {
        let a = plug();
        let d = a.compare(1, 660., -880., [0.; 3]).unwrap();
        assert_eq!(d.resultant_n, 1100.);
        assert_eq!(d.ratio, Some(1.));
        assert_eq!(
            a.compare(1, 0., 300., [6., 0., 0.]).unwrap().tension_n,
            100.
        );
        assert!(a.compare(1, 0., 0., [0., 1., 0.]).is_err());
        assert!(
            Installation {
                contact_mm: None,
                ..a
            }
            .compare(1, 10., 0., [0., 0., 1.])
            .is_err()
        );
        for (base, expected) in [
            (Base::Brick, 620.),
            (Base::SandLime, 1250.),
            (Base::Plasterboard, 150.),
            (Base::Aac2, 100.),
            (Base::Aac4, 420.),
            (Base::Fibreboard, 350.),
        ] {
            let d = Installation { base, ..a }
                .compare(1, expected, 0., [0.; 3])
                .unwrap();
            assert_eq!(d.ratio, Some(1.));
        }
        assert!(
            Installation {
                grip_mm: 14.01,
                ..a
            }
            .rating()
            .is_err()
        );
        assert!(
            Installation {
                diameter_mm: 7,
                ..a
            }
            .rating()
            .is_err()
        );
        assert!(
            Installation {
                diameter_mm: 10,
                length_mm: 100,
                base: Base::Plasterboard,
                ..a
            }
            .rating()
            .is_err()
        );
    }
    #[test]
    fn placement_must_reach_supported_face_with_adequate_clearance() {
        let wall = [[-100., 0., -100.], [100., 80., 100.]];
        let plate = [[-80., -14., -80.], [80., 0., 80.]];
        let a = plug();
        a.check_position(1, [wall, plate]).unwrap();
        for pos in [[51., 0., 0.], [0., -1., 0.], [0., 0., -99.]] {
            assert!(
                Installation {
                    origin_mm: pos,
                    ..a
                }
                .check_position(1, [wall, plate])
                .is_err()
            );
        }
        assert!(
            Installation {
                base: Base::Plasterboard,
                ..a
            }
            .check_position(1, [wall, plate])
            .is_err()
        );
        assert!(a.check_position(1, [plate, wall]).is_err());
    }
    #[test]
    fn kop_characteristic_limits_never_become_working_loads() {
        let a = Installation {
            base: Base::TimberParallel,
            diameter_mm: 8,
            length_mm: 80,
            grip_mm: 32.,
            ..plug()
        };
        let result = a.compare(1, 3960., 0., [0.; 3]).unwrap();
        assert_eq!(result.ratio, None);
        assert_eq!(
            result.rating,
            Rating::Timber {
                shear_n: 3960.,
                withdrawal_n: 4810.,
                head_n: 3320.,
                tension_n: 13000.,
                yield_nm: 16.9
            }
        );
        assert!(matches!(
            Installation {
                base: Base::TimberAcross,
                ..a
            }
            .rating(),
            Ok(Rating::Timber { shear_n: 3120., .. })
        ));
        assert!(Installation { grip_mm: 28., ..a }.rating().is_err());
        assert!(
            Installation {
                length_mm: 90,
                grip_mm: 36.,
                ..a
            }
            .rating()
            .is_err()
        );
    }
}
