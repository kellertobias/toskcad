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
            [315., 287.],
            [328., 265.],
            [472., 186.],
            [557., 229.],
            [557., 273.],
            [525., 290.],
            [495., 276.],
            [408., 319.],
            [408., 431.],
            [474., 464.],
            [482., 463.],
            [509., 448.],
            [547., 467.],
            [547., 518.],
            [472., 558.],
            [329., 487.],
            [315., 466.],
            [315., 287.],
        ],
        0.5,
    );
    for line in [
        &[[328., 265.], [382., 292.], [408., 319.]][..],
        &[
            [532., 216.],
            [382., 292.],
            [369., 312.],
            [369., 444.],
            [387., 463.],
            [472., 505.],
            [547., 467.],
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
        &[[205., 453.], [263., 453.]],
        &[[205., 320.], [263., 320.]],
        &[[238., 320.], [205., 287.]],
        &[[231., 313.], [263., 286.]],
    ] {
        path(line, 0.4)
    }
    for line in [
        &[[618., 254.], [826., 254.]][..],
        &[[721., 254.], [721., 506.]],
        &[[1153., 249.], [1153., 506.]],
        &[[1153., 434.], [1248., 339.]],
        &[[1183., 404.], [1265., 506.]],
        &[[1549., 506.], [1656., 249.], [1760., 506.]],
        &[[1588.55, 411.], [1721.55, 411.]],
        &[[1883., 250.], [1819., 250.], [1819., 506.], [1883., 506.]],
    ] {
        path(line, 0.64)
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
                line_width_mm: if radius_mm < 3. { 0.4 } else { 0.64 },
            },
        );
    }
}
fn dimensions(page: &mut Page) {
    for (a, b, offset_mm) in [
        ([205., 560.], [2011., 560.], -22.),
        ([315., 186.], [557., 186.], 12.),
        ([315., 186.], [315., 558.], -23.),
        ([205., 286.], [205., 474.], -6.),
        ([618., 254.], [826., 254.], 12.),
        ([801., 422.], [965., 422.], -20.),
        ([1153., 249.], [1656., 249.], 15.),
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
        let AnnotationKind::Draft { ref geometry, .. } = a.kind else {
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
    page.info.revision = "A".into();
    strokes(&mut page);
    sketch(&mut session, &page)?;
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
