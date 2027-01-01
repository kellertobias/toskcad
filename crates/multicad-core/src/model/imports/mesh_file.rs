//! Bounded triangle-mesh readers for visual workpiece references.
mod obj;
mod three_mf;

use serde::{Deserialize, Serialize};
use std::{collections::HashMap, io::Read, path::Path};

pub const MAX_MESH_FILE_BYTES: usize = 64 * 1024 * 1024;
pub(crate) const MAX_MESH_VERTICES: usize = 750_000;
pub(crate) const MAX_MESH_TRIANGLES: usize = 1_000_000;
const MAX_COORDINATE_MM: f64 = 1e7;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeshFormat {
    Stl,
    Obj,
    ThreeMf,
}

impl MeshFormat {
    pub fn selectable_unit(self) -> bool {
        matches!(self, Self::Stl | Self::Obj)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeshUnit {
    Micron,
    #[default]
    Millimeter,
    Centimeter,
    Meter,
    Inch,
    Foot,
}

impl MeshUnit {
    pub const STL_CHOICES: [Self; 5] = [
        Self::Millimeter,
        Self::Centimeter,
        Self::Meter,
        Self::Inch,
        Self::Foot,
    ];

    pub fn to_mm(self) -> f64 {
        match self {
            Self::Micron => 0.001,
            Self::Millimeter => 1.,
            Self::Centimeter => 10.,
            Self::Meter => 1000.,
            Self::Inch => 25.4,
            Self::Foot => 304.8,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Micron => "Micrometers (µm)",
            Self::Millimeter => "Millimeters (mm)",
            Self::Centimeter => "Centimeters (cm)",
            Self::Meter => "Meters (m)",
            Self::Inch => "Inches (in)",
            Self::Foot => "Feet (ft)",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshGeometry {
    pub vertices: Vec<[f64; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

impl MeshGeometry {
    pub fn validate(&self) -> Result<(), String> {
        if self.vertices.len() > MAX_MESH_VERTICES || self.triangles.len() > MAX_MESH_TRIANGLES {
            return Err("The mesh exceeds the reference geometry budget".into());
        }
        if self.triangles.is_empty() {
            return Err("The file contains no mesh triangles".into());
        }
        if self
            .vertices
            .iter()
            .flatten()
            .any(|coordinate| !coordinate.is_finite() || coordinate.abs() > MAX_COORDINATE_MM)
        {
            return Err("Mesh coordinates must be finite and within the model range".into());
        }
        if self
            .triangles
            .iter()
            .flatten()
            .any(|&index| index as usize >= self.vertices.len())
        {
            return Err("A mesh triangle refers to a missing vertex".into());
        }
        Ok(())
    }

    pub fn bounds(&self) -> Option<[[f64; 3]; 2]> {
        let mut points = self
            .triangles
            .iter()
            .flatten()
            .map(|&index| self.vertices[index as usize]);
        let first = points.next()?;
        Some(points.fold([first; 2], |[mut low, mut high], point| {
            for axis in 0..3 {
                low[axis] = low[axis].min(point[axis]);
                high[axis] = high[axis].max(point[axis]);
            }
            [low, high]
        }))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImportedMesh {
    pub format: MeshFormat,
    /// 3MF vertices are already in millimeters. STL and OBJ retain their
    /// original coordinates so changing the source unit never loses precision.
    pub geometry: MeshGeometry,
    pub declared_unit: Option<MeshUnit>,
}

pub fn read_mesh_file(path: &Path) -> Result<ImportedMesh, String> {
    let format = match path.extension().and_then(|ext| ext.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("stl") => MeshFormat::Stl,
        Some(ext) if ext.eq_ignore_ascii_case("obj") => MeshFormat::Obj,
        Some(ext) if ext.eq_ignore_ascii_case("3mf") => MeshFormat::ThreeMf,
        _ => return Err("Choose an STL, OBJ or 3MF file".into()),
    };
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    if file.metadata().map_err(|error| error.to_string())?.len() > MAX_MESH_FILE_BYTES as u64 {
        return Err("The mesh file exceeds 64 MiB".into());
    }
    let mut bytes = vec![];
    file.take(MAX_MESH_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    decode_mesh_file(format, &bytes)
}

pub fn decode_mesh_file(format: MeshFormat, bytes: &[u8]) -> Result<ImportedMesh, String> {
    if bytes.len() > MAX_MESH_FILE_BYTES {
        return Err("The mesh file exceeds 64 MiB".into());
    }
    let (geometry, declared_unit) = match format {
        MeshFormat::Stl => (read_stl(bytes)?, None),
        MeshFormat::Obj => obj::read(bytes)?,
        MeshFormat::ThreeMf => {
            let (geometry, unit) = three_mf::read(bytes)?;
            (geometry, Some(unit))
        }
    };
    geometry.validate()?;
    Ok(ImportedMesh {
        format,
        geometry,
        declared_unit,
    })
}

fn read_stl(bytes: &[u8]) -> Result<MeshGeometry, String> {
    let mut mesh = MeshGeometry::default();
    let mut vertices = HashMap::new();
    let mut facet = |points: [[f64; 3]; 3]| -> Result<(), String> {
        if mesh.triangles.len() >= MAX_MESH_TRIANGLES {
            return Err("The STL exceeds the triangle budget".into());
        }
        let mut triangle = [0; 3];
        for (index, point) in triangle.iter_mut().zip(points) {
            if point.iter().any(|coordinate| !coordinate.is_finite()) {
                return Err("STL vertices must be finite".into());
            }
            let key = point.map(|coordinate| {
                if coordinate == 0. {
                    0
                } else {
                    coordinate.to_bits()
                }
            });
            *index = *vertices.entry(key).or_insert_with(|| {
                let next = mesh.vertices.len() as u32;
                mesh.vertices.push(point);
                next
            });
            if mesh.vertices.len() > MAX_MESH_VERTICES {
                return Err("The STL exceeds the vertex budget".into());
            }
        }
        mesh.triangles.push(triangle);
        Ok(())
    };
    let binary = bytes.get(80..84).and_then(|count| {
        let count = u32::from_le_bytes(count.try_into().ok()?) as usize;
        (count.checked_mul(50)?.checked_add(84)? == bytes.len()).then_some(&bytes[84..])
    });
    if let Some(binary) = binary {
        for record in binary.as_chunks::<50>().0 {
            let points = record[12..48].as_chunks::<4>().0;
            facet(std::array::from_fn(|point| {
                std::array::from_fn(|axis| f64::from(f32::from_le_bytes(points[point * 3 + axis])))
            }))?;
        }
    } else {
        read_ascii_stl(bytes, facet)?;
    }
    Ok(mesh)
}

fn read_ascii_stl(
    bytes: &[u8],
    mut facet: impl FnMut([[f64; 3]; 3]) -> Result<(), String>,
) -> Result<(), String> {
    let malformed = || "Unreadable STL facet or binary facet count".to_owned();
    let text = std::str::from_utf8(bytes)
        .map_err(|_| malformed())?
        .trim_start_matches('\u{feff}');
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let starts = |line: &str, keyword: &str| {
        line.split_ascii_whitespace()
            .next()
            .is_some_and(|word| word.eq_ignore_ascii_case(keyword))
    };
    while let Some(header) = lines.next() {
        if !starts(header, "solid") {
            return Err(malformed());
        }
        loop {
            let line = lines.next().ok_or_else(malformed)?;
            if starts(line, "endsolid") {
                break;
            }
            if !starts(line, "facet")
                || !lines.next().is_some_and(|line| {
                    line.split_ascii_whitespace()
                        .map(str::to_ascii_lowercase)
                        .eq(["outer", "loop"])
                })
            {
                return Err(malformed());
            }
            let mut points = [[0.; 3]; 3];
            for point in &mut points {
                let mut words = lines.next().ok_or_else(malformed)?.split_ascii_whitespace();
                if !words
                    .next()
                    .is_some_and(|word| word.eq_ignore_ascii_case("vertex"))
                {
                    return Err(malformed());
                }
                for coordinate in point {
                    *coordinate = words
                        .next()
                        .ok_or_else(malformed)?
                        .parse()
                        .map_err(|_| malformed())?;
                }
                if words.next().is_some() {
                    return Err(malformed());
                }
            }
            for end in ["endloop", "endfacet"] {
                if !lines
                    .next()
                    .is_some_and(|line| line.eq_ignore_ascii_case(end))
                {
                    return Err(malformed());
                }
            }
            facet(points)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::imports::MeshReference;
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    #[test]
    fn ordinary_binary_and_ascii_stl_share_the_selected_source_scale() {
        let mut binary = vec![0; 84];
        binary[..5].copy_from_slice(b"solid");
        binary[80..84].copy_from_slice(&1_u32.to_le_bytes());
        binary.extend_from_slice(&[0; 12]);
        for value in [0_f32, 0., 0., 2., 0., 0., 0., 1., 0.] {
            binary.extend_from_slice(&value.to_le_bytes());
        }
        binary.extend_from_slice(&[0; 2]);
        let ascii = b"solid machine\n facet normal 0 0 1\n outer   loop\n vertex 0 0 0\n vertex 2 0 0\n vertex 0 1 0\n endloop\n endfacet\nendsolid machine\n";
        let binary = decode_mesh_file(MeshFormat::Stl, &binary).unwrap();
        let ascii = decode_mesh_file(MeshFormat::Stl, ascii).unwrap();
        assert_eq!(binary, ascii);
        assert_eq!(binary.declared_unit, None);
        let mut reference = MeshReference::from_import("machine.stl".into(), &binary).unwrap();
        reference.source_unit = MeshUnit::Inch;
        assert_eq!(
            reference.geometry_mm().unwrap().bounds(),
            Some([[0.; 3], [50.8, 25.4, 0.]])
        );
        assert!(decode_mesh_file(MeshFormat::Stl, b"unreadable").is_err());
    }

    fn transformed_3mf(reflect: bool) -> Vec<u8> {
        let root = r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel" Target="/3D/machine.model"/></Relationships>"#;
        let model = r#"<model unit="centimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02" xmlns:p="http://schemas.microsoft.com/3dmanufacturing/production/2015/06" requiredextensions="p"><resources><object id="82" type="model"><components><component p:path="/3D/objects/frame.model" objectid="37" transform="1 0 0 0 1 0 0 0 1 4 2 1"/></components></object></resources><build><item objectid="82" transform="0 1 0 -1 0 0 0 0 1 10 20 30"/></build></model>"#;
        let frame = r#"<model unit="centimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"><resources><object id="37" type="model"><mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="2" y="0" z="0"/><vertex x="0" y="1" z="0"/><vertex x="0" y="0" z="3"/></vertices><triangles><triangle v1="0" v2="2" v3="1"/><triangle v1="0" v2="1" v3="3"/><triangle v1="0" v2="3" v3="2"/><triangle v1="1" v2="2" v3="3"/></triangles></mesh></object></resources><build/></model>"#;
        let model = if reflect {
            model
                .replace(
                    "xmlns:p=",
                    "xmlns:decoy=\"https://example.test/decoy\" xmlns:p=",
                )
                .replace(
                    "<item objectid=",
                    "<item decoy:path=\"/3D/missing.model\" objectid=",
                )
                .replace("0 1 0 -1 0 0 0 0 1 10 20 30", "0 1 0 1 0 0 0 0 1 10 20 30")
        } else {
            model.to_owned()
        };
        let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
        let deflated =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, xml) in [
            ("_rels/.rels", root),
            ("3D/machine.model", &model),
            ("3D/objects/frame.model", frame),
        ] {
            zip.start_file(name, deflated).unwrap();
            zip.write_all(xml.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn deflated_3mf_uses_relationships_units_and_composes_build_and_component_transforms() {
        let decoded = decode_mesh_file(MeshFormat::ThreeMf, &transformed_3mf(false)).unwrap();
        assert_eq!(decoded.declared_unit, Some(MeshUnit::Centimeter));
        assert_eq!(decoded.geometry.triangles.len(), 4);
        assert_eq!(
            decoded.geometry.bounds(),
            Some([[70., 240., 310.], [80., 260., 340.]])
        );
        let reference = MeshReference::from_import("machine.3mf".into(), &decoded).unwrap();
        assert_eq!(reference.geometry_mm().unwrap(), decoded.geometry);
    }

    #[test]
    fn a_mirrored_build_preserves_winding_and_ignores_a_foreign_path_attribute() {
        let geometry = decode_mesh_file(MeshFormat::ThreeMf, &transformed_3mf(true))
            .unwrap()
            .geometry;
        assert_eq!(
            geometry.bounds(),
            Some([[120., 240., 310.], [130., 260., 340.]])
        );
        let volume: f64 = geometry
            .triangles
            .iter()
            .map(|corners| {
                let [a, b, c] = corners.map(|index| geometry.vertices[index as usize]);
                (a[0] * (b[1] * c[2] - b[2] * c[1])
                    + a[1] * (b[2] * c[0] - b[0] * c[2])
                    + a[2] * (b[0] * c[1] - b[1] * c[0]))
                    / 6.
            })
            .sum();
        assert!((volume - 1000.).abs() < 1e-8, "signed volume {volume}");
    }
}
