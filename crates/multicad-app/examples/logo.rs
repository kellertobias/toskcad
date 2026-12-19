//! Rebuild the editable XY sketch and the independent 1:1 drafting sheet.
//! cargo run -p multicad-app --example logo -- NEW_DIRECTORY
use multicad_core::{
    commands::{Actor, Channel, Request, Session},
    constraint_sketch::{Curve, CurveKind, source::Source},
    document::{Document, EntityId},
    drawings::{self, Annotation, AnnotationKind, DraftGeometry, Page},
    exchange::{self, Pages, Recipe, RecipeOutput, SetDefinition},
    project_file::{self, ProjectFile, info::FileInfo},
    sketch::Datum,
};
use multicad_model::{Compiler, DrawingProviders};
use multicad_precision::PortableMath as _;
use std::{fs, path::PathBuf};
type Error = Box<dyn std::error::Error>;
type Point = [f64; 2];
const NAME: &str = "ToskCAD logo";

// Coordinates follow the approved blueprint in assets/branding. At 10 px/mm
// the emblem and lettering fit across landscape A4 with room for witnesses.
fn paper([x, y]: Point) -> Point {
    [38. + x / 10., 52. + y / 10.]
}
fn ink(page: &mut Page, kind: AnnotationKind) {
    page.annotations.push(Annotation {
        id: EntityId::new(),
        kind,
    });
}
const GUIDE: f64 = 0.11;
// The crown and foot keep their original 37.2 mm span. Derive the
// remaining outside vertices from the same circle, including both bevels.
const CENTER: Point = [454., 372.];
const CROWN: Point = [472., 186.];
const TIP_X: f64 = 552.;
fn radius() -> f64 {
    (CROWN[0] - CENTER[0]).portable_hypot(CROWN[1] - CENTER[1])
}
fn left(y: f64) -> Point {
    let dy = y - CENTER[1];
    [CENTER[0] - (radius() * radius() - dy * dy).sqrt(), y]
}
fn upper_tip() -> Point {
    let dx = TIP_X - CENTER[0];
    [TIP_X, CENTER[1] - (radius() * radius() - dx * dx).sqrt()]
}
fn mirror([x, y]: Point) -> Point {
    [x, 2. * CENTER[1] - y]
}
fn guides(page: &mut Page) {
    // Blueprint centre lines, baseline and counters in source pixels.
    let mut line = |a: Point, b: Point, dashed: bool| {
        let span = (b[0] - a[0]).portable_hypot(b[1] - a[1]);
        let n = if dashed {
            (span / 21.).ceil() as usize
        } else {
            1
        };
        let at = |t: f64| paper(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t / n as f64));
        for j in 0..n {
            ink(
                page,
                AnnotationKind::Draft {
                    geometry: DraftGeometry::Line {
                        a: at(j as f64),
                        b: at(j as f64 + if dashed { 0.73 } else { 1. }),
                    },
                    line_width_mm: GUIDE,
                },
            );
        }
    };
    for (y, l, r) in [
        (197., 181., 382.),
        (237., 582., 2053.),
        (250., 131., 350.),
        (269., 178., 282.),
        (337., 777., 1276.),
        (379., 178., 776.),
        (379., 1278., 2035.),
        (422., 776., 990.),
        (489., 179., 282.),
        (509., 111., 2050.),
        (559., 181., 498.),
    ] {
        line([l, y], [r, y], true);
    }
    for (x, t, b) in [
        (199., 166., 580.),
        (left(287.)[0], 243., 500.),
        (349., 128., 269.),
        (472., 129., 601.),
        (577., 127., 288.),
        (722., 230., 536.),
        (826., 223., 527.),
        (883., 311., 536.),
        (1053., 314., 524.),
        (1148., 206., 535.),
        (1296., 207., 535.),
        (1420., 217., 527.),
        (1509., 264., 333.),
        (1509., 422., 489.),
        (1535., 206., 537.),
        (1656., 216., 527.),
        (1780., 206., 537.),
        (1819., 233., 524.),
        (1896., 236., 529.),
        (2012., 206., 536.),
    ] {
        line(
            [x, t],
            [x, b],
            x == 472. || x == 883. || x == 1420. || x == 1656.,
        );
    }
    for (a, b) in [
        (left(287.), [370., 312.]),
        (mirror(left(287.)), [387., 463.]),
        ([408., 431.], [408., 459.]),
        ([408., 459.], [552., 518.]),
        ([382., 292.], [440., 232.]),
        ([440., 232.], [552., 273.]),
        ([472., 558.], [523., 586.]),
        ([552., 467.], [617., 526.]),
        ([1327., 305.], [1358., 334.]),
        ([1470., 327.], [1518., 279.]),
        ([1470., 429.], [1518., 477.]),
    ] {
        line(a, b, true);
    }
    for [cx, cy] in [[1420., 378.], [1510., 288.], [1510., 468.]] {
        for d in [-7., 7.] {
            line([cx - 7., cy - d], [cx + 7., cy + d], false);
        }
    }
    // The short witness arrows in the reference are part of the mark.
    for (a, b) in [
        ([349., 142.], [577., 142.]),
        ([1306., 550.], [1528., 550.]),
        ([515., 580.], [606., 518.]),
    ] {
        line(a, b, false);
        for (start, end) in [(a, b), (b, a)] {
            let [x, y] = [end[0] - start[0], end[1] - start[1]];
            let length = x.portable_hypot(y);
            for s in [-4., 4.] {
                line(
                    start,
                    [
                        start[0] + (x * 13. - s * y) / length,
                        start[1] + (y * 13. + s * x) / length,
                    ],
                    false,
                );
            }
        }
    }
    for x in [1306., 1528.] {
        line([x, 516.], [x, 565.], false);
    }
    for i in 0..24 {
        ink(
            page,
            AnnotationKind::Draft {
                geometry: DraftGeometry::Arc {
                    center: paper([1420., 378.]),
                    radius_mm: 9.9,
                    start_deg: 45. + 11.25 * i as f64,
                    sweep_deg: 8.6,
                },
                line_width_mm: GUIDE,
            },
        );
    }
}
fn strokes(page: &mut Page) {
    let mut path = |points: &[Point], line_width_mm| {
        for p in points.windows(2) {
            ink(
                page,
                AnnotationKind::Draft {
                    geometry: DraftGeometry::Line {
                        a: paper(p[0]),
                        b: paper(p[1]),
                    },
                    line_width_mm,
                },
            );
        }
    };
    path(
        &[
            left(287.),
            left(265.),
            CROWN,
            upper_tip(),
            [552., 275.],
            [525., 290.],
            [495., 276.],
            [408., 319.],
            [408., 431.],
            [474., 464.],
            [482., 463.],
            [509., 448.],
            [552., 469.],
            mirror(upper_tip()),
            mirror(CROWN),
            mirror(left(265.)),
            mirror(left(287.)),
            left(287.),
        ],
        0.5,
    );
    for line in [
        &[left(265.), [382., 292.], [408., 319.]][..],
        &[
            [532., CROWN[1] + 0.75 * (upper_tip()[1] - CROWN[1])],
            [382., 292.],
            [369., 312.],
            [369., 444.],
            [387., 463.],
            [472., 505.],
            [552., 469.],
        ],
        &[[408., 431.], [387., 463.]],
        &[[472., 505.], [472., 558.]],
        &[[495., 276.], [506., 272.], [525., 290.]],
    ] {
        path(line, 0.38)
    }
    // Rotated TOSK
    for line in [
        &[[205., 474.], [205., 432.]][..],
        &[[205., 450.], [263., 450.]],
        &[[205., 456.], [263., 456.]],
        &[[263., 445.], [263., 461.]],
        &[[205., 312.], [205., 328.]],
        &[[263., 312.], [263., 328.]],
        &[[205., 320.], [263., 320.]],
        &[[238., 320.], [205., 287.]],
        &[[231., 313.], [263., 286.]],
    ] {
        path(line, 0.4)
    }
    for line in [
        &[[618., 254.], [826., 254.]][..],
        &[[716., 254.], [716., 506.]],
        &[[727., 254.], [727., 506.]],
        &[[1148., 249.], [1148., 506.]],
        &[[1158., 249.], [1158., 506.]],
        &[[1158., 429.], [1248., 339.]],
        &[[1183., 404.], [1265., 506.]],
        &[[1549., 506.], [1656., 249.], [1760., 506.]],
        &[[1588.55, 411.], [1721.55, 411.]],
        &[[1883., 250.], [1819., 250.], [1819., 506.], [1883., 506.]],
    ] {
        path(line, 0.56)
    }
    for [a, b] in [
        [[618., 246.], [618., 264.]],
        [[826., 246.], [826., 264.]],
        [[705., 506.], [738., 506.]],
        [[1005., 467.], [1005., 493.]],
        [[1100., 328.], [1100., 365.]],
        [[1138., 249.], [1161., 249.]],
        [[1138., 506.], [1168., 506.]],
        [[1234., 339.], [1261., 339.]],
        [[1253., 506.], [1279., 506.]],
        [[1538., 506.], [1561., 506.]],
        [[1746., 506.], [1772., 506.]],
        [[1807., 250.], [1832., 250.]],
        [[1807., 506.], [1832., 506.]],
    ] {
        path(&[a, b], 0.44);
    }

    // Smooth lower-case s and the smaller rotated S share a centerline.
    for small in [false, true] {
        let mut line = Vec::new();
        for [a, b, c, d] in [
            [[1100., 360.], [1075., 321.], [1007., 340.], [1008., 381.]],
            [[1008., 381.], [1009., 423.], [1103., 413.], [1103., 459.]],
            [[1103., 459.], [1103., 507.], [1034., 524.], [1005., 476.]],
        ] {
            for i in 0..12 {
                let t = i as f64 / 12.;
                let u = 1. - t;
                let [x, y] = std::array::from_fn(|j| {
                    u * u * u * a[j]
                        + 3. * u * u * t * b[j]
                        + 3. * u * t * t * c[j]
                        + t * t * t * d[j]
                });
                line.push(if small {
                    [234. + (y - 422.) * 0.34, 353. - (x - 1054.) * 0.32]
                } else {
                    [x, y]
                });
            }
        }
        line.push(if small {
            [252.36, 368.68]
        } else {
            [1005., 476.]
        });
        path(&line, if small { 0.4 } else { 0.64 });
    }
    for (center, radius_mm, start_deg, sweep_deg) in [
        ([234., 402.], 2.2, 0., 360.),
        ([883., 422.], 8.2, 0., 360.),
        ([883., 422.], 0.72, 0., 360.),
        ([1420., 378.], 12.8, 45., 270.),
        ([1883., 378.], 12.8, -90., 180.),
    ] {
        let center = paper(center);
        let geometry = if sweep_deg == 360. {
            DraftGeometry::Circle { center, radius_mm }
        } else {
            DraftGeometry::Arc {
                center,
                radius_mm,
                start_deg,
                sweep_deg,
            }
        };
        ink(
            page,
            AnnotationKind::Draft {
                geometry,
                line_width_mm: if radius_mm < 1. {
                    1.5
                } else if radius_mm < 3. {
                    0.4
                } else if radius_mm < 10. {
                    0.72
                } else {
                    0.52
                },
            },
        );
    }
    ink(
        page,
        AnnotationKind::Draft {
            geometry: DraftGeometry::Circle {
                center: paper(CENTER),
                radius_mm: radius() / 10.,
            },
            line_width_mm: GUIDE,
        },
    );
}
fn dimensions(page: &mut Page) {
    for (a, b, offset_mm) in [
        ([205., 560.], [2011., 560.], -22.),
        ([left(287.)[0], 186.], [TIP_X, 186.], 16.),
        ([left(287.)[0], 186.], [left(287.)[0], 558.], -25.),
        ([205., 286.], [205., 474.], -6.),
        ([618., 254.], [826., 254.], 12.),
        ([801., 422.], [965., 422.], -20.),
        ([1148., 249.], [1656., 249.], 15.),
        ([1549., 506.], [1760., 506.], -11.),
        ([2011., 250.], [2011., 506.], 12.),
    ] {
        ink(
            page,
            AnnotationKind::DraftDimension {
                a: paper(a),
                b: paper(b),
                offset_mm,
                precision: 1,
                paper_space: true,
            },
        );
    }
    for (position_mm, text) in [
        (
            [35., 31.],
            "TC-01    /    ToskCAD logo     /     Construction dimensions",
        ),
        (
            [35., 158.],
            "Measure between stroke centres. Print at actual size (100%).",
        ),
    ] {
        ink(
            page,
            AnnotationKind::Note {
                position_mm,
                text: text.into(),
            },
        );
    }
}
fn sketch(session: &mut Session, page: &Page) -> Result<(), Error> {
    let actor = Actor::local(Channel::CommandLine);
    let (id, edits) = Source::create(Datum::Xy, "ToskCAD lettering and emblem")?;
    session.commit(session.prepare(Request {
        expected_revision: session.revision(),
        actor: actor.clone(),
        label: "Create artwork sketch".into(),
        edits,
    })?)?;
    let mut source = Source::read(session.document(), id)?.0;
    let point = |s: &mut Source, [x, y]: Point| {
        let p = [x - 58.5, 107.8 - y];
        if let Some(q) = s.sketch.points.iter().find(|q| {
            (q.position_mm[0] - p[0]).abs() < 1e-8 && (q.position_mm[1] - p[1]).abs() < 1e-8
        }) {
            q.id
        } else {
            s.add_point(p)
        }
    };
    for a in &page.annotations {
        let AnnotationKind::Draft {
            ref geometry,
            line_width_mm,
        } = a.kind
        else {
            continue;
        };
        match *geometry {
            DraftGeometry::Line { a, b } => {
                let start = point(&mut source, a);
                let end = point(&mut source, b);
                source.add_line(start, end);
            }
            DraftGeometry::Circle { center, radius_mm } => {
                let c = point(&mut source, center);
                source.add_circle(c, radius_mm);
                if line_width_mm == GUIDE {
                    source
                        .sketch
                        .curves
                        .last_mut()
                        .expect("added circle")
                        .construction = true;
                }
            }
            DraftGeometry::Arc {
                center: [x, y],
                radius_mm,
                start_deg,
                sweep_deg,
            } => {
                let at = |deg: f64| {
                    [
                        x + radius_mm * deg.to_radians().portable_cos(),
                        y - radius_mm * deg.to_radians().portable_sin(),
                    ]
                };
                let kind = CurveKind::Arc {
                    center: point(&mut source, [x, y]),
                    start: point(&mut source, at(start_deg)),
                    end: point(&mut source, at(start_deg + sweep_deg)),
                    clockwise: false,
                };
                source.sketch.curves.push(Curve {
                    id: EntityId::new(),
                    construction: false,
                    kind,
                });
            }
            DraftGeometry::Hatch { .. } => unreachable!(),
        }
    }
    let edit = multicad_solver::prepare_edit(session, session.revision(), actor, id, source)?;
    session.commit(edit.preview.ok_or("Logo sketch failed to solve")?)?;
    Ok(())
}
fn main() -> Result<(), Error> {
    let dir = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("Pass a new output directory")?,
    );
    let actor = Actor::local(Channel::CommandLine);
    let mut session = Session::new(Document::new(NAME)?)?;
    let mut page = Page::new("TC-01");
    page.info.title = "Logo construction".into();
    page.info.author = "ToskCAD".into();
    page.info.project = NAME.into();
    page.info.revision = "C".into();
    strokes(&mut page);
    sketch(&mut session, &page)?;
    // Dashes are paper-space construction marks, not separate sketch entities.
    guides(&mut page);
    dimensions(&mut page);
    let sheet = page.id;
    let (book, create) = drawings::prepare_create(
        &session,
        session.revision(),
        actor.clone(),
        NAME,
        Some(page),
    )?;
    session.commit(create)?;
    let export = SetDefinition {
        pages: Pages::Project,
        recipes: vec![Recipe {
            id: EntityId::new(),
            name: "Logo".into(),
            output: RecipeOutput::Pdf,
        }],
        ..Default::default()
    };
    session.commit(exchange::prepare_set(
        &session,
        session.revision(),
        actor.clone(),
        EntityId::new(),
        "Logo sheet",
        &export,
    )?)?;
    let info=FileInfo{name:NAME.into(),description:"Edit the centre lines in the XY sketch. Drawings contains an independent 1:1 construction sheet with editable strokes and measurements.".into(),..Default::default()};
    session.commit(session.prepare(Request {
        expected_revision: session.revision(),
        actor,
        label: "Describe artwork".into(),
        edits: project_file::info::edits(session.document(), &info)?,
    })?)?;
    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(session.document().clone())?,
        &mut bytes,
        Default::default(),
    )?;
    let doc = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )?
    .project
    .document;
    let model = Compiler::default().compile(&doc, 0)?;
    let e = model.drawing_page(&doc, 0, &DrawingProviders::default(), sheet)?;
    let pdf = drawings::pdf::book_pdf(&doc, 0, &[(book, sheet)], &e)?;
    let svg = drawings::svg::page_svg(&doc, 0, book, sheet, &e)?;
    fs::create_dir(&dir)?;
    fs::write(dir.join("toskcad-logo.tcd"), bytes)?;
    fs::write(dir.join("toskcad-logo.pdf"), pdf)?;
    fs::write(dir.join("toskcad-logo.svg"), svg)?;
    Ok(())
}
