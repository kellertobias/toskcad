//! Coordinate input in model or paper millimetres. No screen coordinates.
use super::*;
use multicad_precision::PortableMath as _;

fn number(value: &str) -> Result<f64, String> {
    value
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && v.abs() <= 1e9)
        .ok_or_else(|| format!("Invalid coordinate '{value}'"))
}

pub(super) fn path(args: &[&str]) -> Result<(Vec<[f64; 2]>, bool), String> {
    let closed = args.last() == Some(&"closed");
    let values = if closed {
        &args[..args.len() - 1]
    } else {
        args
    };
    if values.len() < 4 || !values.len().is_multiple_of(2) {
        return Err("Use path X1 Y1 X2 Y2 ... [closed] in millimetres".into());
    }
    let points = values
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| Ok([number(p[0])?, number(p[1])?]))
        .collect::<Result<Vec<_>, String>>()?;
    Ok((points, closed))
}

impl Application {
    pub(super) fn spatial_command(
        &mut self,
        operation: &str,
        args: &[&str],
        channel: Channel,
    ) -> Result<(), String> {
        let mode = self.mode;
        let p = self.current_mut();
        match operation {
            "camera" if matches!(mode, Mode::Model | Mode::Sketch | Mode::Motion) => {
                use crate::navigation::AxisView;
                let camera = &mut p.sketch.camera;
                match args {
                    ["fit"] => p.sketch.request_fit(),
                    ["home"] => p.sketch.home_view(),
                    ["pan", x, y] => camera.pan(egui::vec2(number(x)? as f32, number(y)? as f32)),
                    ["orbit", yaw, pitch] => camera.orbit(
                        egui::vec2(
                            (number(yaw)? as f32).to_radians(),
                            (number(pitch)? as f32).to_radians(),
                        ) * 100.,
                    ),
                    ["zoom", factor] => {
                        let factor = number(factor)? as f32;
                        if factor <= 0. {
                            return Err("Zoom needs a positive factor".into());
                        }
                        camera.zoom(factor.portable_ln() * 500.);
                    }
                    [name] => {
                        let axis = match *name {
                            "front" => AxisView::NegativeY,
                            "back" => AxisView::PositiveY,
                            "top" => AxisView::PositiveZ,
                            "bottom" => AxisView::NegativeZ,
                            "left" => AxisView::NegativeX,
                            "right" => AxisView::PositiveX,
                            _ => {
                                return Err(
                                    "Choose front, back, top, bottom, left, right, fit or home"
                                        .into(),
                                );
                            }
                        };
                        camera.orient(axis);
                    }
                    _ => {
                        return Err(
                            "Use camera orbit YAW PITCH, camera pan DX DY or camera zoom FACTOR"
                                .into(),
                        );
                    }
                }
                self.message = format!("Camera · {}", args.join(" "));
            }
            "paper" if mode == Mode::Drawings => {
                match args {
                    ["references"] => {
                        self.message = p.drawings.dimension_references(&p.session, None)?;
                        self.command_history_open = true;
                        return Ok(());
                    }
                    ["ref", number] => {
                        self.message = p.drawings.dimension_references(
                            &p.session,
                            Some(number.parse().map_err(|_| "Use paper ref N")?),
                        )?;
                        return Ok(());
                    }
                    ["finish"] => p.drawings.finish_placement()?,
                    ["cancel"] => {
                        p.drawings.cancel_canvas_tool();
                    }
                    [x, y, rest @ ..] => {
                        let point = [number(x)?, number(y)?];
                        if p.drawings.measuring() && rest.is_empty() {
                            self.message =
                                p.drawings
                                    .dimension_coordinate(&mut p.session, point, channel)?;
                            return Ok(());
                        }
                        if p.drawings.view_placement_active() {
                            if !rest.is_empty() {
                                return Err("Model views need only paper X Y".into());
                            }
                            p.drawings.place_view(point)?;
                        } else {
                            if !rest.is_empty() && p.drawings.pending_note_text().is_none() {
                                return Err("Only a text note accepts text after X Y".into());
                            }
                            p.drawings.placement_click(point, false)?;
                            if !rest.is_empty() {
                                *p.drawings.pending_note_text().ok_or("Begin a note first")? =
                                    rest.join(" ");
                                p.drawings.finish_placement()?;
                            }
                        }
                    }
                    _ => {
                        return Err(
                            "Use paper X Y [NOTE TEXT], paper finish or paper cancel".into()
                        );
                    }
                }
                self.message = p
                    .drawings
                    .placement_prompt()
                    .unwrap_or_else(|| "Drawing placement updated".into());
            }
            "at" if mode == Mode::Model => {
                let (wall, point) = match args {
                    [x, y] => (false, [number(x)?, number(y)?]),
                    ["wall", segment, offset] => (true, [number(segment)?, number(offset)?]),
                    _ => return Err("Use at X Y or at wall SEGMENT OFFSET_MM".into()),
                };
                p.sketch
                    .command_position(&p.session, &p.resources, point, wall, channel)?;
                self.message = "Position staged · Apply when ready or discard".into();
            }
            "path" if mode == Mode::Model => {
                let (points, closed) = path(args)?;
                p.sketch
                    .command_path(&p.session, &p.resources, &points, closed, channel)?;
                self.message =
                    "Path preview requested. Type apply when ready or discard to cancel.".into();
            }
            "paper" => return Err("Start a drawing placement first".into()),
            _ => return Err("Use this command in Model".into()),
        }
        Ok(())
    }
}
