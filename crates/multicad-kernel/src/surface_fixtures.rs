//! STEP text of simple exact surface bodies, for tests of surface workflows.
//!
//! Each sheet is built as an exact open boundary, validated as a sheet and
//! written by the Rust STEP writer, so its text reads back as one surface
//! body. These are test fixtures, not a surface-modeling API.
use multicad_rust_kernel::brep::{self, Boundary, Curve, Edge, Face, Frame, Loop, Shell};
use multicad_rust_kernel::step::Writer;

const TOLERANCE: f64 = 1e-7;

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let n = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    a.map(|v| v / n)
}

fn write(boundary: Boundary) -> Result<String, String> {
    let sheet = brep::Sheet::new(boundary, TOLERANCE, None).map_err(|e| format!("{e:?}"))?;
    let mut writer = Writer::new();
    writer.append_sheet(&sheet).map_err(|e| format!("{e:?}"))?;
    writer.finish().map_err(|e| format!("{e:?}"))
}

/// A flat polygon through `points`, in order. Its face normal follows the
/// right-hand rule around the points.
pub fn planar_sheet_step(points: &[[f64; 3]]) -> Result<String, String> {
    let n = points.len();
    if n < 3 {
        return Err("A polygon needs three points".into());
    }
    let x = unit(sub(points[1], points[0]));
    let z = unit(cross(
        sub(points[1], points[0]),
        sub(points[n - 1], points[0]),
    ));
    let frame = Frame {
        origin: points[0],
        x,
        y: cross(z, x),
        z,
    };
    let edges = (0..n)
        .map(|i| {
            let (a, b) = (points[i], points[(i + 1) % n]);
            Edge::new(
                Curve::Line {
                    origin: a,
                    direction: sub(b, a),
                },
                [i, (i + 1) % n],
                [a, b],
                TOLERANCE,
            )
            .map_err(|e| format!("{e:?}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    write(Boundary {
        vertices: points.to_vec(),
        edges,
        faces: vec![Face {
            surface: brep::Surface::Plane(frame),
            same_sense: true,
            loops: vec![Loop {
                uses: (0..n).map(|i| (i, true)).collect(),
                vertex: None,
            }],
        }],
        shells: vec![Shell {
            faces: vec![0],
            reversed: false,
        }],
    })
}

/// A circular-cylinder face about the axis through `origin` along `axis`,
/// with angles measured from `x`. `angles` trims it to a patch between two
/// rulings; `None` makes a whole band with one seam. `heights` bound it
/// along the axis. `outward` points the face normal away from the axis.
pub fn cylinder_sheet_step(
    origin: [f64; 3],
    axis: [f64; 3],
    x: [f64; 3],
    radius: f64,
    angles: Option<[f64; 2]>,
    heights: [f64; 2],
    outward: bool,
) -> Result<String, String> {
    use multicad_precision::PortableMath as _;
    let z = unit(axis);
    let x = unit(x);
    let y = cross(z, x);
    let at = |angle: f64, height: f64| -> [f64; 3] {
        let (s, c) = angle.portable_sin_cos();
        std::array::from_fn(|i| origin[i] + radius * (c * x[i] + s * y[i]) + height * z[i])
    };
    let circle = |height: f64| Curve::Circle {
        frame: Frame {
            origin: std::array::from_fn(|i| origin[i] + height * z[i]),
            x,
            y,
            z,
        },
        radius,
    };
    let ruling = |angle: f64| Curve::Line {
        origin: at(angle, heights[0]),
        direction: z.map(|v| v * (heights[1] - heights[0])),
    };
    let e = |edge: Result<Edge, brep::Error>| edge.map_err(|e| format!("{e:?}"));
    let (vertices, edges, mut uses) = match angles {
        Some([a, b]) => {
            let vertices = vec![
                at(a, heights[0]),
                at(b, heights[0]),
                at(b, heights[1]),
                at(a, heights[1]),
            ];
            let edges = vec![
                e(Edge::new(
                    circle(heights[0]),
                    [0, 1],
                    [vertices[0], vertices[1]],
                    TOLERANCE,
                ))?,
                e(Edge::new(
                    ruling(b),
                    [1, 2],
                    [vertices[1], vertices[2]],
                    TOLERANCE,
                ))?,
                e(Edge::new(
                    circle(heights[1]),
                    [3, 2],
                    [vertices[3], vertices[2]],
                    TOLERANCE,
                ))?,
                e(Edge::new(
                    ruling(a),
                    [0, 3],
                    [vertices[0], vertices[3]],
                    TOLERANCE,
                ))?,
            ];
            (
                vertices,
                edges,
                vec![(0, true), (1, true), (2, false), (3, false)],
            )
        }
        None => {
            let vertices = vec![at(0., heights[0]), at(0., heights[1])];
            let edges = vec![
                e(Edge::new(
                    circle(heights[0]),
                    [0, 0],
                    [vertices[0], vertices[0]],
                    TOLERANCE,
                ))?,
                e(Edge::new(
                    ruling(0.),
                    [0, 1],
                    [vertices[0], vertices[1]],
                    TOLERANCE,
                ))?,
                e(Edge::new(
                    circle(heights[1]),
                    [1, 1],
                    [vertices[1], vertices[1]],
                    TOLERANCE,
                ))?,
            ];
            (
                vertices,
                edges,
                vec![(0, true), (1, true), (2, false), (1, false)],
            )
        }
    };
    if !outward {
        uses.reverse();
        for use_ in &mut uses {
            use_.1 = !use_.1;
        }
    }
    write(Boundary {
        vertices,
        edges,
        faces: vec![Face {
            surface: brep::Surface::Cylinder {
                frame: Frame { origin, x, y, z },
                radius,
            },
            same_sense: outward,
            loops: vec![Loop { uses, vertex: None }],
        }],
        shells: vec![Shell {
            faces: vec![0],
            reversed: false,
        }],
    })
}
