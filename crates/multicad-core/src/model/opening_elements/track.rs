//! Shared wall-local footprints for sliding leaves, shutters and overhead
//! doors. The opening runs from x = 0 to width, with +y on the inside.
use super::super::wall::TrackDoorStyle;
use super::{
    DOOR_LEAF_MM, GLAZING_MM, OPENING_FRAME_MM, OpeningPiece, OpeningPieceRole as Role,
    PlanSymbols, oriented_piece,
};

type Line = [[f64; 2]; 2];

#[derive(Clone, Copy)]
struct Rect {
    x: [f64; 2],
    y: [f64; 2],
}

impl Rect {
    fn outline(self) -> [Line; 4] {
        let [a, b] = self.x;
        let [c, d] = self.y;
        [
            [[a, c], [b, c]],
            [[b, c], [b, d]],
            [[b, d], [a, d]],
            [[a, d], [a, c]],
        ]
    }

    fn piece(self, role: Role, z: [f64; 2]) -> OpeningPiece {
        oriented_piece(role, [0., 0.], [1., 0.], self.x, self.y, z)
    }
}

fn centered(center: f64, width: f64) -> [f64; 2] {
    [center - width / 2., center + width / 2.]
}

struct Layout {
    jambs: [Rect; 2],
    /// Closed leaves with horizontal travel (-1 or +1), or zero for lift.
    leaves: Vec<(Rect, f64)>,
    overhead: Vec<Rect>,
    top: f64,
    rail: f64,
    style: TrackDoorStyle,
}

impl Layout {
    fn new(style: TrackDoorStyle, width: f64, height: f64, thickness: f64) -> Self {
        use TrackDoorStyle::*;
        let half = width / 2.;
        let face = thickness / 2.;
        let f = OPENING_FRAME_MM.min(width / 8.).min(height / 8.);
        let rail = f * 0.8;
        let mut layout = Self {
            jambs: [[0., f], [width - f, width]].map(|x| Rect {
                x,
                y: [-face, face],
            }),
            leaves: vec![],
            overhead: vec![],
            top: height - rail,
            rail,
            style,
        };
        match style {
            SlideStart | SlideEnd | BiParting => {
                let t = DOOR_LEAF_MM.min(f);
                let y = [face + 0.2 * t, face + 1.2 * t];
                let track = match style {
                    SlideStart => [-width, width],
                    SlideEnd => [0., 2. * width],
                    _ => [-half, width + half],
                };
                if style != SlideEnd {
                    let end = if style == BiParting { half } else { width };
                    layout.leaves.push((Rect { x: [0., end], y }, -1.));
                }
                if style != SlideStart {
                    let start = if style == BiParting { half } else { 0. };
                    layout.leaves.push((
                        Rect {
                            x: [start, width],
                            y,
                        },
                        1.,
                    ));
                }
                layout.overhead.push(Rect {
                    x: track,
                    y: [face, face + 1.4 * t],
                });
            }
            Bypass => {
                // Both leaves can travel across the other within the reveal.
                let t = DOOR_LEAF_MM.min(f).min(0.7 * face);
                for (x, direction) in [
                    ([f, half + 0.5 * f], 1.),
                    ([half - 0.5 * f, width - f], -1.),
                ] {
                    let y = centered(direction * 0.65 * t, t);
                    layout.leaves.push((Rect { x, y }, direction));
                    layout.overhead.push(Rect {
                        x: [f, width - f],
                        y: centered(direction * 0.65 * t, 1.2 * t),
                    });
                }
            }
            RollerInside | RollerOutside | Sectional => {
                let sign = if style == RollerOutside { -1. } else { 1. };
                let center = sign * (face + 0.7 * f);
                let y = centered(center, 1.4 * f);
                for jamb in &mut layout.jambs {
                    jamb.y = y;
                }
                let t = if style == Sectional { rail } else { 0.4 * f };
                layout.leaves.push((
                    Rect {
                        x: [f, width - f],
                        y: centered(center, t),
                    },
                    0.,
                ));
                if style == Sectional {
                    // A pair of horizontal runners behind the vertical guides.
                    for jamb in layout.jambs {
                        layout.overhead.push(Rect {
                            x: jamb.x,
                            y: [face, face + height],
                        });
                    }
                } else {
                    let coil = (height * 0.13).clamp(f * 3., f * 6.);
                    layout.overhead.push(Rect {
                        x: [0., width],
                        y: centered(sign * (face + coil / 2.), coil),
                    });
                    layout.rail = coil;
                }
                layout.top = height;
            }
        }
        layout
    }

    fn symbols(&self) -> PlanSymbols {
        let mut plan = PlanSymbols::default();
        for jamb in self.jambs {
            plan.lines.extend(jamb.outline());
        }
        for r in &self.overhead {
            plan.overhead.extend(r.outline());
        }
        for &(leaf, travel) in &self.leaves {
            plan.lines.extend(leaf.outline());
            let [a, b] = leaf.x;
            let x = a.midpoint(b);
            let sign = leaf.y[0].signum();
            let outer = if sign < 0. { leaf.y[0] } else { leaf.y[1] };
            if travel == 0. {
                let length = ((b - a) * 0.18).min(450.);
                plan.lines
                    .extend(arrow([x, outer + sign * length * 0.65], [0., sign], length));
            } else {
                let length = (b - a) * 0.5;
                let y = outer + sign * length * 0.25;
                plan.lines.extend(arrow([x, y], [travel, 0.], length));
            }
        }
        plan
    }

    fn pieces(&self) -> Vec<OpeningPiece> {
        let mut out = vec![];
        for jamb in self.jambs {
            out.push(jamb.piece(Role::Frame, [0., self.top]));
        }
        for track in &self.overhead {
            out.push(track.piece(Role::Frame, [self.top, self.top + self.rail]));
        }
        for &(leaf, travel) in &self.leaves {
            if travel == 0. {
                self.curtain(leaf, &mut out);
            } else {
                out.push(leaf.piece(Role::Leaf, [0., self.top]));
                let [a, b] = leaf.x;
                let grip = (b - a).min(self.top) * 0.065;
                let x = if travel < 0. { b - grip } else { a + grip };
                let thickness = leaf.y[1] - leaf.y[0];
                // Flush pulls keep the overlapping bypass leaves clear.
                let depth = thickness * 0.1;
                let y = if leaf.y[0] < 0. {
                    [leaf.y[0] - depth, leaf.y[0]]
                } else {
                    [leaf.y[1], leaf.y[1] + depth]
                };
                out.push(
                    Rect {
                        x: centered(x, grip * 0.45),
                        y,
                    }
                    .piece(Role::Frame, centered(self.top * 0.48, grip * 2.)),
                );
            }
            motion(&mut out, leaf, self.top, travel);
        }
        out
    }

    fn curtain(&self, leaf: Rect, out: &mut Vec<OpeningPiece>) {
        let sectional = self.style == TrackDoorStyle::Sectional;
        let count = if sectional {
            (self.top / 500.).round().clamp(3., 10.) as usize
        } else {
            (self.top / 80.).round().clamp(6., 64.) as usize
        };
        let pitch = self.top / count as f64;
        let [a, b] = leaf.x;
        let [front, back] = leaf.y;
        let mid = front.midpoint(back);
        // Recessed seams close the curtain while keeping each slat legible.
        let seam = (pitch * 0.06).min(7.);
        for i in 0..count {
            let z = i as f64 * pitch;
            let end = z + pitch;
            let start = if i == 0 { 0. } else { z + seam };
            if i != 0 {
                out.push(
                    Rect {
                        x: leaf.x,
                        y: centered(mid, (back - front) * 0.5),
                    }
                    .piece(Role::Frame, [z, start]),
                );
            }
            if sectional && i == count - 2 {
                let inset = pitch * 0.22;
                out.push(leaf.piece(Role::Leaf, [start, start + inset]));
                out.push(leaf.piece(Role::Leaf, [end - inset, end]));
                let glass = centered(mid, GLAZING_MM.min(back - front));
                let band = [start + inset, end - inset];
                let cells = ((b - a) / 700.).round().clamp(2., 6.) as usize;
                let span = (b - a) / cells as f64;
                for j in 0..cells {
                    let x = a + j as f64 * span;
                    let opening = [x + span * 0.1, x + span * 0.9];
                    out.push(
                        Rect {
                            x: [x, opening[0]],
                            ..leaf
                        }
                        .piece(Role::Leaf, band),
                    );
                    out.push(
                        Rect {
                            x: opening,
                            y: glass,
                        }
                        .piece(Role::Glazing, band),
                    );
                    out.push(
                        Rect {
                            x: [opening[1], x + span],
                            ..leaf
                        }
                        .piece(Role::Leaf, band),
                    );
                }
            } else {
                out.push(leaf.piece(Role::Leaf, [start, end]));
            }
        }
    }
}

fn arrow([x, y]: [f64; 2], [u, v]: [f64; 2], length: f64) -> [Line; 3] {
    let tail = [x - u * length / 2., y - v * length / 2.];
    let tip = [x + u * length / 2., y + v * length / 2.];
    let wing = |s: f64| {
        [
            tip[0] - (u + s * v) * length * 0.18,
            tip[1] - (v - s * u) * length * 0.18,
        ]
    };
    [[tail, tip], [tip, wing(-1.)], [tip, wing(1.)]]
}

fn motion(out: &mut Vec<OpeningPiece>, leaf: Rect, height: f64, travel: f64) {
    let [a, b] = leaf.x;
    let size = (b - a).min(height);
    let half = (size * 0.009).min((leaf.y[1] - leaf.y[0]) * 0.05);
    let direction = if travel == 0. { [0., 1.] } else { [travel, 0.] };
    let position = [a.midpoint(b), height * 0.45];
    for stroke in arrow(position, direction, size * 0.4) {
        for y in [leaf.y[0] - half, leaf.y[1] + half] {
            out.push(super::motion_piece(
                stroke,
                [y - half, y + half],
                size * 0.009,
            ));
        }
    }
}

/// A local picker symbol using an illustrative sectional door height.
pub fn track_door_plan_symbols(
    style: TrackDoorStyle,
    width_mm: f64,
    wall_thickness_mm: f64,
) -> PlanSymbols {
    track_door_plan_at_height(style, width_mm, width_mm * 0.8, wall_thickness_mm)
}

/// Door symbol in wall-local millimetres. Height determines the reach of
/// sectional runners and the size of the roller housing.
pub fn track_door_plan_at_height(
    style: TrackDoorStyle,
    width: f64,
    height: f64,
    thickness: f64,
) -> PlanSymbols {
    if [width, height, thickness]
        .iter()
        .any(|v| !v.is_finite() || *v <= 0.)
    {
        return PlanSymbols::default();
    }
    Layout::new(style, width, height, thickness).symbols()
}

pub(super) fn track_door_pieces(
    style: TrackDoorStyle,
    width: f64,
    height: f64,
    thickness: f64,
) -> Vec<OpeningPiece> {
    Layout::new(style, width, height, thickness).pieces()
}
