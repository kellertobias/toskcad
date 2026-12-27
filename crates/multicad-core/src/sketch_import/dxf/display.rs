//! Model-space content that is useful for viewing but cannot form a sketch.
use super::{Affine, Artwork, Diagnostics, ImportError, P, Record, fail};
use multicad_precision::PortableMath as _;
use std::collections::BTreeMap;

#[derive(Debug)]
pub struct Preview {
    pub artwork: Artwork,
    /// When true, coordinates, lengths and label heights use raw drawing units.
    /// Otherwise they share the artwork's millimetre coordinate system.
    pub unitless: bool,
    pub labels: Vec<Label>,
    pub fills: Vec<Fill>,
    pub points: Vec<Point>,
}

#[derive(Debug)]
pub struct Point {
    pub layer: String,
    pub at: P,
}

#[derive(Debug)]
pub struct Label {
    pub layer: String,
    pub text: String,
    pub at: P,
    pub height: f64,
    /// Counterclockwise in the drawing's Y-up frame, in radians.
    pub angle: f64,
    /// Horizontal fraction from the left and vertical fraction from the baseline.
    pub align: P,
}

#[derive(Debug)]
pub struct Fill {
    pub layer: String,
    pub points: Vec<P>,
}

pub(super) const MAX_ITEMS: usize = 250_000;

#[derive(Clone, Copy)]
pub(super) struct Frame<'a> {
    pub transform: Affine,
    pub layer: &'a str,
    pub depth: u8,
}

struct Block<'a> {
    records: &'a [Record<'a>],
    anchor: &'a Record<'a>,
    cost: usize,
}

pub(super) struct Details<'a> {
    pub labels: Vec<Label>,
    pub fills: Vec<Fill>,
    pub points: Vec<Point>,
    blocks: BTreeMap<String, Block<'a>>,
    remaining: usize,
}

fn point(record: &Record, code: i32) -> Result<P, ImportError> {
    Ok([record.required(code)?, record.required(code + 10)?])
}

fn checked(p: P) -> Result<P, ImportError> {
    if !p.iter().all(|v| v.is_finite() && v.abs() < 1e12) {
        return fail("DXF display coordinates are outside the preview range");
    }
    Ok(p)
}

impl<'a> Details<'a> {
    pub fn new(records: &'a [Record<'a>]) -> Self {
        let mut blocks = BTreeMap::new();
        for group in records.split(|record| record.kind == "ENDBLK") {
            if let Some((anchor, records)) = group.split_first()
                && anchor.kind == "BLOCK"
                && let Some(name) = anchor.text(2)
            {
                // Charge the expanded group on every reference, including ignored
                // entities and long labels, before following nested INSERTs.
                let cost = group
                    .iter()
                    .map(|r| {
                        r.kind.len() + 16 + r.codes.iter().map(|(_, v)| v.len() + 8).sum::<usize>()
                    })
                    .sum();
                blocks.insert(
                    name.to_ascii_uppercase(),
                    Block {
                        records,
                        anchor,
                        cost,
                    },
                );
            }
        }
        Self {
            labels: Vec::new(),
            fills: Vec::new(),
            points: Vec::new(),
            blocks,
            remaining: 64 * 1024 * 1024,
        }
    }

    pub fn charge(&mut self, cost: usize) -> Result<(), ImportError> {
        self.remaining = self
            .remaining
            .checked_sub(cost)
            .ok_or_else(|| ImportError("DXF exceeds the block expansion budget".into()))?;
        Ok(())
    }

    pub fn insert<'b>(
        &mut self,
        record: &Record,
        frame: Frame,
        layer: &'b str,
        diagnostics: &mut Diagnostics,
    ) -> Result<Option<(&'a [Record<'a>], Frame<'b>)>, ImportError> {
        let name = record.text(2).unwrap_or_default().to_ascii_uppercase();
        let Some(&Block {
            anchor,
            records,
            cost,
        }) = self.blocks.get(&name)
        else {
            diagnostics.add("dxf.insert", "Missing block definitions were skipped");
            return Ok(None);
        };
        let Some(up) = record.extrusion()? else {
            diagnostics.add("dxf.tilted_ocs", "Blocks outside the XY plane were skipped");
            return Ok(None);
        };
        if record.int(70)? > 1 || record.int(71)? > 1 {
            diagnostics.add("dxf.array", "Arrays of block references were skipped");
            return Ok(None);
        }
        if frame.depth >= 16 {
            return fail("DXF contains recursive or deeply nested blocks");
        }
        self.charge(cost)?;
        let [x, y] = point(record, 10)?;
        let [bx, by] = point(anchor, 10)?;
        let sx = record.number(41)?.unwrap_or(1.);
        let sy = record.number(42)?.unwrap_or(1.);
        let angle = record.number(50)?.unwrap_or(0.).to_radians();
        let transform = frame
            .transform
            .then_after(Affine::scale(if up { 1. } else { -1. }, 1.))
            .then_after(Affine::translate(x, y))
            .then_after(Affine::rotate(angle))
            .then_after(Affine::scale(sx, sy))
            .then_after(Affine::translate(-bx, -by));
        if !transform.finite() {
            return fail("DXF block transform is degenerate or out of range");
        }
        Ok(Some((
            records,
            Frame {
                transform,
                layer,
                depth: frame.depth + 1,
            },
        )))
    }

    pub fn annotation(
        &mut self,
        record: &Record,
        mut transform: Affine,
        layer: &str,
        diagnostics: &mut Diagnostics,
    ) -> Result<(), ImportError> {
        if self.labels.len() + self.fills.len() + self.points.len() >= MAX_ITEMS {
            return fail("DXF exceeds the preview annotation budget");
        }
        // POINT coordinates are in world space, even with an extrusion vector.
        if record.kind == "POINT" {
            self.points.push(Point {
                layer: layer.into(),
                at: checked(transform.apply(point(record, 10)?))?,
            });
            return Ok(());
        }
        match record.extrusion()? {
            Some(true) => {}
            Some(false) => transform = transform.then_after(Affine::scale(-1., 1.)),
            None => {
                diagnostics.add(
                    "dxf.tilted_ocs",
                    "Annotations outside the XY plane were skipped",
                );
                return Ok(());
            }
        }
        if matches!(record.kind, "SOLID" | "TRACE") {
            // DXF stores the last two corners in reverse boundary order.
            // A triangle repeats its third corner.
            let mut points = Vec::with_capacity(4);
            for code in [10, 11, 13, 12] {
                if code == 13 && record.text(13).is_none() {
                    continue;
                }
                points.push(checked(transform.apply(point(record, code)?))?);
            }
            points.dedup();
            if convex(&points) {
                self.fills.push(Fill {
                    layer: layer.into(),
                    points,
                });
            } else {
                diagnostics.add("dxf.solid", "Degenerate or non-convex fills were skipped");
            }
        } else if let Some(label) = label(record, transform, layer)? {
            self.labels.push(label);
        } else {
            diagnostics.add("dxf.text", "Empty or invalid labels were skipped");
        }
        Ok(())
    }
}

fn convex(points: &[P]) -> bool {
    let n = points.len();
    let turn = |i: usize| {
        let [a, b, c] = [points[i], points[(i + 1) % n], points[(i + 2) % n]];
        (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0])
    };
    (0..n).all(|i| turn(i) > 0.) || (0..n).all(|i| turn(i) < 0.)
}

fn label(record: &Record, transform: Affine, layer: &str) -> Result<Option<Label>, ImportError> {
    let mut angle = record.number(50)?.unwrap_or(0.).to_radians();
    let (text, at, align) = if record.kind == "MTEXT" {
        let text = record
            .codes
            .iter()
            .filter_map(|&(code, value)| matches!(code, 1 | 3).then_some(value))
            .collect::<String>()
            .replace("\\P", "\n")
            .replace("\\~", " ");
        if let (Some(x), Some(y)) = (record.number(11)?, record.number(21)?) {
            angle = y.portable_atan2(x);
        }
        let anchor = record.int(71)?.clamp(1, 9) - 1;
        (
            text,
            point(record, 10)?,
            [(anchor % 3) as f64 / 2., 1. - (anchor / 3) as f64 / 2.],
        )
    } else {
        let x = record.int(72)?;
        let y = record.int(73)?;
        let anchor = if (x != 0 || y != 0) && record.text(11).is_some() && x != 3 && x != 5 {
            11
        } else {
            10
        };
        let align = [
            match x {
                1 | 4 => 0.5,
                2 => 1.,
                _ => 0.,
            },
            match y {
                3 => 1.,
                2 => 0.5,
                _ if x == 4 => 0.5,
                _ => 0.,
            },
        ];
        (
            record.text(1).unwrap_or_default().to_owned(),
            point(record, anchor)?,
            align,
        )
    };
    // These are also the symbol escapes emitted by drawings::dxf::render_dxf.
    let text = text
        .replace(['\0', '\r'], "")
        .replace("%%d", "°")
        .replace("%%D", "°")
        .replace("%%p", "±")
        .replace("%%P", "±")
        .replace("%%c", "Ø")
        .replace("%%C", "Ø");
    let (s, c) = angle.portable_sin_cos();
    let [x, y] = transform.linear([c, s]);
    let [u, v] = transform.linear([-s, c]);
    let height = record.required(40)? * u.portable_hypot(v);
    if text.is_empty() || !(height > 0. && height < 1e12) {
        return Ok(None);
    }
    Ok(Some(Label {
        layer: layer.into(),
        text,
        at: checked(transform.apply(at))?,
        angle: y.portable_atan2(x),
        align,
        height,
    }))
}
