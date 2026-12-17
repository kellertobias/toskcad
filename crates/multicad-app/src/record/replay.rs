//! Strict 30 fps UI playback. Each returned vector is the next RawInput frame.
//! The application is borrowed immutably, including during recorded edits.
use super::*;
use crate::capture::manual::select_pointer;
use std::collections::VecDeque;

const WAIT_LIMIT: u32 = 120;
const WIDTH: f32 = 1360.;
const HEIGHT: f32 = 765.;

#[derive(Debug)]
enum Target {
    Label(String),
    Field(String),
    Pixel(egui::Pos2),
    World([f32; 3]),
}

#[derive(Debug)]
enum Gesture {
    Click,
    Extend,
    Hover,
    Drag(egui::Pos2),
    Ready,
}

#[derive(Debug)]
enum Step {
    Point(Target, Gesture),
    Text { replace: bool, value: String },
    Key(egui::Key),
    Wheel(f32, egui::MouseWheelUnit),
    Wait(usize),
    Scene,
    PngSaved,
    Revision(u64),
}

fn pixel(x: f32, y: f32) -> Result<egui::Pos2, Error> {
    if !(0.0..WIDTH).contains(&x) || !(0.0..HEIGHT).contains(&y) {
        return Err(format!("Point ({x}, {y}) outside {WIDTH} × {HEIGHT}").into());
    }
    Ok(egui::pos2(x, y))
}

fn numbers<const N: usize>(arg: &str) -> Result<[f32; N], Error> {
    let values = arg
        .split(',')
        .map(|s| s.trim().parse::<f32>())
        .collect::<Result<Vec<_>, _>>()?;
    if values.len() != N || values.iter().any(|v| !v.is_finite()) {
        return Err(format!("Expected {N} finite numbers in {arg}").into());
    }
    Ok(std::array::from_fn(|i| values[i]))
}

impl Step {
    fn parse(step: &str) -> Result<Self, Error> {
        use Gesture::*;
        use Target::*;
        let (op, arg) = step.split_once(':').ok_or("Expected action:argument")?;
        if arg.is_empty() || arg.chars().any(char::is_control) {
            return Err(
                "Supply a nonempty argument, using key:Enter or key:Tab for special keys".into(),
            );
        }
        Ok(match op {
            "click" => Self::Point(Label(arg.into()), Click),
            "field" => Self::Point(Field(arg.into()), Click),
            "ready" => Self::Point(Label(arg.into()), Ready),
            "hover-label" => Self::Point(Label(arg.into()), Hover),
            "extend-label" => Self::Point(Label(arg.into()), Extend),
            "extend-world" => Self::Point(World(numbers(arg)?), Extend),
            "extend" => {
                let [x, y] = numbers(arg)?;
                Self::Point(Pixel(pixel(x, y)?), Extend)
            }
            "world" => Self::Point(World(numbers(arg)?), Click),
            "hover-world" => Self::Point(World(numbers(arg)?), Hover),
            "at" | "hover" => {
                let [x, y] = numbers(arg)?;
                Self::Point(Pixel(pixel(x, y)?), if op == "at" { Click } else { Hover })
            }
            "drag" => {
                let [x, y, a, b] = numbers(arg)?;
                Self::Point(Pixel(pixel(x, y)?), Drag(pixel(a, b)?))
            }
            "type" | "write" if arg.chars().count() <= 512 => Self::Text {
                replace: op == "type",
                value: arg.into(),
            },
            "key" => Self::Key(egui::Key::from_name(arg).ok_or("Unknown egui key")?),
            "wheel" => Self::Wheel(numbers::<1>(arg)?[0], egui::MouseWheelUnit::Point),
            "zoom" => Self::Wheel(numbers::<1>(arg)?[0], egui::MouseWheelUnit::Line),
            "wait" => {
                let count = arg.parse()?;
                if !(1..=1800).contains(&count) {
                    return Err("Wait must be 1–1800 frames".into());
                }
                Self::Wait(count)
            }
            "scene" if arg == "ready" => Self::Scene,
            "png" if arg == "saved" => Self::PngSaved,
            "revision" => Self::Revision(arg.parse()?),
            _ => return Err(format!("Unsupported action or oversized argument: {op}").into()),
        })
    }
}

impl Target {
    fn resolve(&self, app: &Application, output: &egui::FullOutput) -> Result<egui::Pos2, Error> {
        let pos = match self {
            Self::Pixel(pos) => *pos,
            Self::Field(label) => field_position(output, label)?,
            Self::Label(label) => control(output, label)?,
            Self::World(point) => {
                let sketch = &app.current().sketch;
                let rect = sketch.viewport_rect.ok_or("No visible model viewport")?;
                let [x, y, z] = sketch.camera.project(*point, rect);
                let pos = egui::pos2(x, y);
                if z <= 0. || !rect.contains(pos) {
                    return Err(format!(
                        "World point projects outside the viewport: {x}, {y}, depth {z}"
                    )
                    .into());
                }
                pos
            }
        };
        if let Some(tree) = &output.platform_output.accesskit_update
            && tree.nodes.iter().any(|(_, node)| {
                let matches = match self {
                    Self::Label(label) => node.label() == Some(label.as_str()),
                    Self::Field(_) => node.role() == egui::accesskit::Role::TextInput,
                    _ => false,
                };
                matches
                    && node.is_disabled()
                    && node.bounds().is_some_and(|b| {
                        (b.x0..=b.x1).contains(&f64::from(pos.x))
                            && (b.y0..=b.y1).contains(&f64::from(pos.y))
                    })
            })
        {
            return Err("Control is disabled".into());
        }
        pixel(pos.x, pos.y)
    }
}

type Frame = Vec<egui::Event>;

struct Input {
    cursor: egui::Pos2,
    frames: VecDeque<Frame>,
}

impl Input {
    fn pause(&mut self, frames: usize) {
        self.frames
            .resize_with(self.frames.len() + frames, Vec::new);
    }

    fn glide(&mut self, to: egui::Pos2, dragging: bool) {
        let distance = self.cursor.distance(to);
        let speed = if dragging { 34. } else { 64. };
        let frames = (distance / speed).ceil().clamp(4., 25.) as u32;
        for i in 1..=frames {
            let t = i as f32 / frames as f32;
            let pos = self.cursor.lerp(to, t * t * (3. - 2. * t));
            self.frames.push_back(vec![egui::Event::PointerMoved(pos)]);
        }
        self.cursor = to;
        self.pause(1);
    }

    fn click(&mut self, pos: egui::Pos2, gesture: &Gesture) {
        self.cursor = pos;
        let extend = matches!(gesture, Gesture::Extend);
        self.frames.push_back(select_pointer(pos, true, extend));
        self.pause(2);
        if let Gesture::Drag(end) = gesture {
            self.glide(*end, true);
        }
        self.frames
            .push_back(select_pointer(self.cursor, false, extend));
        self.pause(3);
    }

    fn key(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
        for pressed in [true, false] {
            let mut events = vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            }];
            if modifiers != egui::Modifiers::NONE {
                if pressed {
                    events.insert(0, egui::Event::ModifiersChanged(modifiers));
                } else {
                    events.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
                }
            }
            self.frames.push_back(events);
        }
        self.pause(1);
    }

    fn type_text(&mut self, replace: bool, value: &str) {
        if replace {
            self.key(egui::Key::A, egui::Modifiers::COMMAND);
        }
        for (i, c) in value.chars().enumerate() {
            self.frames
                .push_back(vec![egui::Event::Text(c.to_string())]);
            self.pause(if c == ' ' { 4 } else { [2, 3, 2, 1, 3][i % 5] });
        }
        self.pause(2);
    }
}

pub(super) struct Replay {
    steps: Vec<Step>,
    index: usize,
    attempts: u32,
    input: Input,
}

impl Replay {
    pub(super) fn new(steps: &[String]) -> Result<Self, Error> {
        let steps = steps
            .iter()
            .enumerate()
            .map(|(i, s)| Step::parse(s).map_err(|e| format!("Step {} ({s}): {e}", i + 1)))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            steps,
            index: 0,
            attempts: 0,
            input: Input {
                cursor: egui::pos2(WIDTH / 2., HEIGHT / 2.),
                frames: VecDeque::new(),
            },
        })
    }

    pub(super) fn next(
        &mut self,
        app: &Application,
        ctx: &egui::Context,
        output: &egui::FullOutput,
    ) -> Result<Option<Frame>, Error> {
        if let Some(frame) = self.input.frames.pop_front() {
            if self.attempts > 0 {
                self.attempts += 1;
            }
            return Ok(Some(frame));
        }
        let Some(step) = self.steps.get(self.index) else {
            return Ok(None);
        };
        self.attempts += 1;
        let retry = |reason: &str| -> Result<Option<Frame>, Error> {
            if self.attempts < WAIT_LIMIT {
                Ok(Some(Vec::new()))
            } else {
                Err(format!(
                    "Step {} {step:?} after {} frames: {reason}",
                    self.index + 1,
                    self.attempts
                )
                .into())
            }
        };
        match step {
            Step::Point(target, gesture) => {
                let pos = match target.resolve(app, output) {
                    Ok(pos) => pos,
                    Err(e) => return retry(&e.to_string()),
                };
                match gesture {
                    Gesture::Ready => {}
                    _ if self.input.cursor.distance(pos) > 0.5 => {
                        if self.attempts >= WAIT_LIMIT {
                            return retry("Target kept moving");
                        }
                        // Re-read the live layout after travel before pressing.
                        self.input.glide(pos, false);
                        return Ok(self.input.frames.pop_front());
                    }
                    Gesture::Click | Gesture::Extend | Gesture::Drag(_) => {
                        self.input.click(pos, gesture)
                    }
                    Gesture::Hover => {
                        self.input.cursor = pos;
                        self.input
                            .frames
                            .push_back(vec![egui::Event::PointerMoved(pos)]);
                    }
                }
            }
            Step::Text { replace, value } => {
                if *replace && !ctx.text_edit_focused() {
                    return retry("No focused text input");
                }
                self.input.type_text(*replace, value);
            }
            Step::Key(key) => self.input.key(*key, egui::Modifiers::NONE),
            Step::Wheel(amount, unit) => {
                self.input.frames.push_back(vec![
                    egui::Event::PointerMoved(self.input.cursor),
                    egui::Event::MouseWheel {
                        phase: egui::TouchPhase::Move,
                        unit: *unit,
                        delta: egui::vec2(0., *amount),
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
                self.input.pause(7);
            }
            Step::Wait(n) => self.input.pause(*n),
            Step::Scene => {
                let p = app.current();
                if !p
                    .scene
                    .is_current(p.session.document().id(), p.session.revision())
                {
                    if let Some(error) = p.scene.error() {
                        return Err(error.to_owned().into());
                    }
                    if self.attempts < 1800 {
                        return Ok(Some(vec![]));
                    }
                    return Err("Timed out waiting for the current model".into());
                }
                self.input.pause(5);
            }
            Step::PngSaved => {
                let (message, failed) = app.status();
                if failed {
                    return Err(message.to_owned().into());
                }
                if !message.starts_with("Exported viewport PNG to ") {
                    if self.attempts < 1800 {
                        return Ok(Some(vec![]));
                    }
                    return Err(format!("Timed out waiting for the PNG export. {message}").into());
                }
            }
            Step::Revision(expected) => {
                let actual = app.current().session.revision();
                if actual != *expected {
                    return retry(&format!("Actual session revision {actual}"));
                }
            }
        }
        self.index += 1;
        self.attempts = 0;
        Ok(Some(self.input.frames.pop_front().unwrap_or_default()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_hidden_actions_and_bad_coordinates_before_capture() {
        for invalid in [
            "invoke:box",
            "at:10,765",
            "world:NaN,0,1",
            "drag:5,6,7",
            "wait:50000",
            "png:../file.png",
            "key:UnknownKey",
            "click:",
        ] {
            let error = Replay::new(&["click:Model".into(), invalid.into()])
                .err()
                .unwrap();
            assert!(error.to_string().contains("Step 2"), "{error}");
        }
        let steps = [
            "ready:Model",
            "extend-label:Axle",
            "field:Width",
            "type:23",
            "key:Enter",
            "world:10,20,0",
            "wheel:-75",
            "revision:1",
            "png:saved",
        ]
        .map(String::from);
        assert!(Replay::new(&steps).is_ok());
    }

    #[test]
    fn dragging_moves_with_button_down_and_releases_at_endpoint() {
        let start = egui::pos2(30., 80.);
        let end = egui::pos2(350., 150.);
        let mut replay = Replay::new(&[]).unwrap();
        replay.input.click(start, &Gesture::Drag(end));
        let mut down = false;
        let mut moves = 0;
        for event in replay.input.frames.iter().flatten() {
            match event {
                egui::Event::PointerButton { pos, pressed, .. } => {
                    assert_ne!(down, *pressed);
                    down = *pressed;
                    assert_eq!(*pos, if down { start } else { end });
                }
                egui::Event::PointerMoved(_) if down => moves += 1,
                _ => {}
            }
        }
        assert!(!down && moves > 2);
    }

    #[test]
    fn replaces_once_then_types_individual_characters_with_frame_gaps() {
        let mut replay = Replay::new(&[]).unwrap();
        replay.input.type_text(true, "1:ä");
        let frames = replay.input.frames;
        assert!(frames[0].iter().any(|e| matches!(e, egui::Event::Key {
            key: egui::Key::A, pressed: true, modifiers, ..
        } if modifiers.command)));
        let typed = frames
            .iter()
            .enumerate()
            .filter_map(|(i, f)| match f.as_slice() {
                [egui::Event::Text(s)] => Some((i, s.as_str())),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            typed.iter().map(|(_, s)| *s).collect::<Vec<_>>(),
            ["1", ":", "ä"]
        );
        assert!(typed.windows(2).all(|p| p[1].0 > p[0].0 + 1));
    }
}
