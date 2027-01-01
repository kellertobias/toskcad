//! Wavefront polygon references. Material libraries, textures and other
//! external files are never opened. Only vertex positions become geometry.
use super::{MAX_MESH_TRIANGLES, MAX_MESH_VERTICES, MeshGeometry, MeshUnit};
use crate::sketch::dot;
use std::str::SplitAsciiWhitespace;

const MAX_CORNERS: usize = 4096;
const MAX_LINE_BYTES: usize = 512 * 1024;
const MAX_POLYGON_WORK: usize = 64_000_000;

pub(super) fn read(bytes: &[u8]) -> Result<(MeshGeometry, Option<MeshUnit>), String> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "Expected a text OBJ file")?
        .trim_start_matches('\u{feff}');
    let mut reader = Reader {
        work: MAX_POLYGON_WORK,
        ..Default::default()
    };
    let mut continued = String::new();
    for (i, line) in text.lines().enumerate() {
        if line.len() + continued.len() > MAX_LINE_BYTES || line.contains('\0') {
            return Err(format!("Invalid or oversized OBJ line {}", i + 1));
        }
        let line = line.trim();
        if let Some(prefix) = line.strip_suffix('\\')
            && !line.contains('#')
        {
            continued.push_str(prefix);
            continued.push(' ');
            continue;
        }
        let record = if continued.is_empty() {
            line
        } else {
            continued.push_str(line);
            continued.as_str()
        };
        reader
            .record(record)
            .map_err(|why| format!("OBJ line {}: {why}", i + 1))?;
        continued.clear();
    }
    if !continued.is_empty() {
        return Err("Incomplete OBJ continuation".into());
    }
    Ok((reader.mesh, reader.unit))
}

#[derive(Default)]
struct Reader {
    mesh: MeshGeometry,
    unit: Option<MeshUnit>,
    textures: usize,
    normals: usize,
    face: Vec<u32>,
    work: usize,
}

impl Reader {
    fn record(&mut self, line: &str) -> Result<(), &'static str> {
        if let Some((label, value)) = line.strip_prefix('#').and_then(|s| s.split_once(':'))
            && label.trim().eq_ignore_ascii_case("units")
        {
            let unit = match value.trim().to_ascii_lowercase().as_str() {
                "mm" | "millimeter" | "millimeters" => MeshUnit::Millimeter,
                "cm" | "centimeter" | "centimeters" => MeshUnit::Centimeter,
                "m" | "meter" | "meters" => MeshUnit::Meter,
                "in" | "inch" | "inches" => MeshUnit::Inch,
                "ft" | "foot" | "feet" => MeshUnit::Foot,
                _ => return Err("unsupported source unit"),
            };
            if self.unit.replace(unit).is_some_and(|prior| prior != unit) {
                return Err("conflicting source units");
            }
        }
        let mut words = line
            .split('#')
            .next()
            .unwrap_or_default()
            .split_ascii_whitespace();
        match words.next() {
            None => (),
            Some("v") => {
                if self.mesh.vertices.len() >= MAX_MESH_VERTICES {
                    return Err("vertex budget exceeded");
                }
                // Permit optional rational weights and RGB(A) extensions.
                let (xyz, count) = coordinates(words)?;
                if !matches!(count, 3 | 4 | 6 | 7) {
                    return Err("invalid vertex");
                }
                self.mesh.vertices.push(xyz);
            }
            Some("vt") => {
                if !(1..=3).contains(&coordinates(words)?.1) {
                    return Err("invalid texture coordinate");
                }
                self.textures += 1;
            }
            Some("vn") => {
                if coordinates(words)?.1 != 3 {
                    return Err("invalid normal");
                }
                self.normals += 1;
            }
            Some("f") => {
                self.face.clear();
                for corner in words {
                    if self.face.len() == MAX_CORNERS {
                        return Err("too many vertices on one face");
                    }
                    let mut fields = corner.split('/');
                    let vertex =
                        index(fields.next().unwrap_or_default(), self.mesh.vertices.len())?;
                    if let Some(texture) = fields.next() {
                        let normal = fields.next();
                        if !texture.is_empty() || normal.is_none() {
                            index(texture, self.textures)?;
                        }
                        if let Some(normal) = normal {
                            index(normal, self.normals)?;
                        }
                        if fields.next().is_some() {
                            return Err("invalid face corner");
                        }
                    }
                    self.face.push(vertex);
                }
                triangulate(&mut self.mesh, &mut self.face, &mut self.work)?;
            }
            // Metadata and non-face annotations have no effect on a mesh.
            Some("o" | "g" | "s" | "mtllib" | "usemtl" | "l" | "p" | "vp") => (),
            Some(_) => return Err("unsupported OBJ directive"),
        }
        Ok(())
    }
}

fn coordinates(words: SplitAsciiWhitespace<'_>) -> Result<([f64; 3], usize), &'static str> {
    let mut xyz = [0.; 3];
    let mut count = 0;
    for word in words {
        let value = word.parse::<f64>().map_err(|_| "invalid coordinate")?;
        if !value.is_finite() || count == 7 {
            return Err("unexpected or non-finite coordinate");
        }
        if count < 3 {
            xyz[count] = value;
        }
        count += 1;
    }
    Ok((xyz, count))
}

fn index(word: &str, count: usize) -> Result<u32, &'static str> {
    let n = word.parse::<i64>().map_err(|_| "invalid index")?;
    let i = if n < 0 { count as i64 + n } else { n - 1 };
    if (0..count as i64).contains(&i) {
        Ok(i as u32)
    } else {
        Err("index out of range")
    }
}

type Point = [f64; 3];

fn sub(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] - b[i])
}

fn cross(a: Point, b: Point) -> Point {
    [[1, 2], [2, 0], [0, 1]].map(|[i, j]| a[i] * b[j] - a[j] * b[i])
}

fn triangulate(
    mesh: &mut MeshGeometry,
    face: &mut Vec<u32>,
    work: &mut usize,
) -> Result<(), &'static str> {
    let n = face.len();
    if n < 3 {
        return Err("face needs three vertices");
    }
    if mesh.triangles.len() + n - 2 > MAX_MESH_TRIANGLES {
        return Err("triangle budget exceeded");
    }
    let point = |i: u32| mesh.vertices[i as usize];
    let origin = point(face[0]);
    let local = |i| sub(point(i), origin);
    // Sum signed, translated triangle normals to avoid cancellation for
    // faces remote from the origin. Their direction preserves input winding.
    let mut normal = [0.; 3];
    for pair in face[1..].windows(2) {
        let area = cross(local(pair[0]), local(pair[1]));
        normal = std::array::from_fn(|i| normal[i] + area[i]);
    }
    let length = dot(normal, normal).sqrt();
    if !length.is_finite() || length == 0. {
        return Err("degenerate face");
    }
    if n == 3 {
        mesh.triangles.push([face[0], face[1], face[2]]);
        return Ok(());
    }
    let normal = normal.map(|v| v / length);
    let span = face
        .iter()
        .map(|&i| local(i).into_iter().map(f64::abs).fold(0., f64::max))
        .fold(0., f64::max);
    if face
        .iter()
        .any(|&i| dot(normal, local(i)).abs() > 1e-7 * span)
    {
        return Err("nonplanar polygon, triangulate it before import");
    }
    let turn = |a, b, c| {
        dot(
            normal,
            cross(sub(point(b), point(a)), sub(point(c), point(a))),
        )
    };
    let eps = 32. * f64::EPSILON * span * span;
    let separated = |a, b, c, d| {
        let (x, y) = (turn(a, b, c), turn(a, b, d));
        (x > eps && y > eps) || (x < -eps && y < -eps)
    };
    // Ear clipping assumes a simple loop. Refuse non-adjacent contacts,
    // including crossed loops with non-zero signed area.
    spend(work, n * n)?;
    for i in 0..n {
        let (a, b) = (face[i], face[(i + 1) % n]);
        for j in i + 2..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            let (c, d) = (face[j], face[(j + 1) % n]);
            if !separated(a, b, c, d)
                && !separated(c, d, a, b)
                && !(0..3).any(|axis| {
                    let [a, b, c, d] = [a, b, c, d].map(|i| point(i)[axis]);
                    a.max(b) < c.min(d) || c.max(d) < a.min(b)
                })
            {
                return Err("self-intersecting face");
            }
        }
    }
    while face.len() > 3 {
        let mut ear = None;
        for i in 0..face.len() {
            let (a, b, c) = (
                face[i],
                face[(i + 1) % face.len()],
                face[(i + 2) % face.len()],
            );
            spend(work, face.len())?;
            if turn(a, b, c) > eps
                && !face.iter().any(|&p| {
                    p != a
                        && p != b
                        && p != c
                        && turn(a, b, p) >= -eps
                        && turn(b, c, p) >= -eps
                        && turn(c, a, p) >= -eps
                })
            {
                mesh.triangles.push([a, b, c]);
                ear = Some((i + 1) % face.len());
                break;
            }
        }
        face.remove(ear.ok_or("cannot triangulate this face")?);
    }
    if turn(face[0], face[1], face[2]) <= eps {
        return Err("degenerate polygon");
    }
    mesh.triangles.push([face[0], face[1], face[2]]);
    Ok(())
}

fn spend(remaining: &mut usize, amount: usize) -> Result<(), &'static str> {
    *remaining = remaining
        .checked_sub(amount)
        .ok_or("polygon triangulation budget exceeded")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::imports::{
        MeshReference,
        mesh_file::{MeshFormat, decode_mesh_file, read_mesh_file},
    };

    #[test]
    fn reads_named_objects_and_toskcad_units_once_with_a_placement_override() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("two.OBJ");
        let obj = "# ToskCAD OBJ export\n# units: inch\no First\nv 0 0 0\nv 2 0 0\nv 0 1 0\nf 1 2 3\no Second\nv 0 0 3\nf 1 4 2\n";
        std::fs::write(&path, obj).unwrap();
        let mesh = read_mesh_file(&path).unwrap();
        assert_eq!(mesh.format, MeshFormat::Obj);
        assert_eq!(mesh.declared_unit, Some(MeshUnit::Inch));
        let mut reference = MeshReference::from_import("two.OBJ".into(), &mesh).unwrap();
        assert_eq!(
            reference.geometry_mm().unwrap().bounds(),
            Some([[0.; 3], [50.8, 25.4, 3. * 25.4]])
        );
        reference.source_unit = MeshUnit::Centimeter;
        assert_eq!(
            reference.geometry_mm().unwrap().bounds(),
            Some([[0.; 3], [20., 10., 30.]])
        );
    }

    #[test]
    fn negative_indices_resolve_per_stream_and_material_files_are_not_required() {
        let obj = b"mtllib missing.mtl\nusemtl Blue\nv 0 0 0 1 0 0\nv 2 0 0\nv 2 3 0\nv 0 3 0\nvt 0 0\nvt 1 0\nvn 0 0 1\nf -4/-1/-1 -3/-2/-1 \\\n -2/1/1 -1/2/1 # quad\nf 1//1 2//1 3//1\nf 4/1 1/2 2/1\n";
        let mesh = decode_mesh_file(MeshFormat::Obj, obj).unwrap();
        assert_eq!(mesh.declared_unit, None);
        assert_eq!(
            mesh.geometry.triangles,
            [[0, 1, 2], [0, 2, 3], [0, 1, 2], [3, 0, 1]]
        );
        let reference = MeshReference::from_import("quad.obj".into(), &mesh).unwrap();
        assert_eq!(
            reference.geometry_mm().unwrap().bounds(),
            Some([[0.; 3], [2., 3., 0.]])
        );
    }

    #[test]
    fn concave_vertical_face_conserves_area_and_winding() {
        let vertices = "v 50 0 0\nv 50 5 0\nv 50 5 4\nv 50 3 1\nv 50 0 4\n";
        for (face, sign) in [("f 1 2 3 4 5", 1.), ("f 5 4 3 2 1", -1.)] {
            let mesh = decode_mesh_file(MeshFormat::Obj, format!("{vertices}{face}").as_bytes())
                .unwrap()
                .geometry;
            assert_eq!(mesh.triangles.len(), 3);
            let mut area = 0.;
            for triangle in mesh.triangles {
                let [a, b, c] = triangle.map(|index| mesh.vertices[index as usize]);
                let signed = cross(sub(b, a), sub(c, a))[0] * 0.5;
                assert!(signed * sign > 0.);
                area += signed;
            }
            assert_eq!(area, 12.5 * sign);
        }
    }

    #[test]
    fn invalid_indices_malformed_polygons_and_excess_work_are_rejected() {
        let vertices = "v 0 0 0\nv 4 0 0\nv 4 4 0\nv 0 3 0\n";
        for record in [
            "f 1 2 0",
            "f 1 2 -5",
            "f 1 2 5",
            "f 1 2 3//1",
            "f 1 2 3/1",
            "f 1 2 3/",
            "f 1 2 2",
            "f 1 2 4 3",
            "v 0 2 1\nf 1 2 3 5",
            "v NaN 0 0\nf 1 2 3",
            "f 1 2 3\n# units: cm\n# units: inch",
            "f 1 2 3\ncall external.obj",
        ] {
            assert!(
                decode_mesh_file(MeshFormat::Obj, format!("{vertices}{record}").as_bytes())
                    .is_err(),
                "{record}"
            );
        }
        let mut reader = Reader::default();
        for line in vertices.lines() {
            reader.record(line).unwrap();
        }
        assert!(reader.record("f 1 2 3 4").unwrap_err().contains("budget"));
        assert!(
            reader
                .record(&format!("f {}", "1 ".repeat(MAX_CORNERS + 1)))
                .is_err()
        );
    }
}
