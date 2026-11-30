//! Sheets against closed-form areas and bounds, malformed open shells, the
//! solid view of mixed files and written read-back.
use super::*;
use crate::brep::mesh;
use crate::step_read::brep::read_solids;
use std::f64::consts::PI;

const TOLERANCE: f64 = 1e-7;

const FRUSTUM: &str =
    include_str!("../../../../multicad-app/tests/fixtures/exchange/corpus/occt-cone-frustum.step");

/// Numbered Part 21 records written one helper at a time.
struct Text {
    next: u32,
    body: String,
}

impl Text {
    fn new() -> Self {
        Self {
            next: 1,
            body: String::new(),
        }
    }

    fn add(&mut self, record: String) -> u32 {
        let id = self.next;
        self.next += 1;
        self.body.push_str(&format!("#{id}={record};\n"));
        id
    }

    fn point(&mut self, p: [f64; 3]) -> u32 {
        self.add(format!(
            "CARTESIAN_POINT('',({:?},{:?},{:?}))",
            p[0], p[1], p[2]
        ))
    }

    fn direction(&mut self, d: [f64; 3]) -> u32 {
        self.add(format!("DIRECTION('',({:?},{:?},{:?}))", d[0], d[1], d[2]))
    }

    fn frame(&mut self, origin: [f64; 3], z: [f64; 3], x: [f64; 3]) -> u32 {
        let (o, z, x) = (self.point(origin), self.direction(z), self.direction(x));
        self.add(format!("AXIS2_PLACEMENT_3D('',#{o},#{z},#{x})"))
    }

    fn vertex(&mut self, p: [f64; 3]) -> u32 {
        let point = self.point(p);
        self.add(format!("VERTEX_POINT('',#{point})"))
    }

    fn line(&mut self, a: (u32, [f64; 3]), b: (u32, [f64; 3])) -> u32 {
        let d = [b.1[0] - a.1[0], b.1[1] - a.1[1], b.1[2] - a.1[2]];
        let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let origin = self.point(a.1);
        let direction = self.direction(d.map(|x| x / length));
        let vector = self.add(format!("VECTOR('',#{direction},1.)"));
        let line = self.add(format!("LINE('',#{origin},#{vector})"));
        self.add(format!("EDGE_CURVE('',#{},#{},#{line},.T.)", a.0, b.0))
    }

    fn circle(&mut self, frame: u32, radius: f64, a: u32, b: u32) -> u32 {
        let circle = self.add(format!("CIRCLE('',#{frame},{radius:?})"));
        self.add(format!("EDGE_CURVE('',#{a},#{b},#{circle},.T.)"))
    }

    fn face(&mut self, uses: &[(u32, bool)], surface: u32, same_sense: bool) -> u32 {
        let oriented: Vec<String> = uses
            .iter()
            .map(|&(edge, forward)| {
                let sense = if forward { ".T." } else { ".F." };
                format!(
                    "#{}",
                    self.add(format!("ORIENTED_EDGE('',*,*,#{edge},{sense})"))
                )
            })
            .collect();
        let edge_loop = self.add(format!("EDGE_LOOP('',({}))", oriented.join(",")));
        let bound = self.add(format!("FACE_BOUND('',#{edge_loop},.T.)"));
        let sense = if same_sense { ".T." } else { ".F." };
        self.add(format!("ADVANCED_FACE('',(#{bound}),#{surface},{sense})"))
    }

    fn surface_model(&mut self, keyword: &str, faces: &[u32]) -> u32 {
        let list: Vec<String> = faces.iter().map(|f| format!("#{f}")).collect();
        let shell = self.add(format!("{keyword}('',({}))", list.join(",")));
        self.add(format!("SHELL_BASED_SURFACE_MODEL('',(#{shell}))"))
    }

    /// A millimetre/radian file whose representation holds `items`.
    fn file(mut self, items: &[u32]) -> String {
        let length = self.add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))".into());
        let angle = self.add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))".into());
        let solid = self.add("(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT())".into());
        let uncertainty = self.add(format!(
            "UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-07),#{length},'','')"
        ));
        let context = self.add(format!(
            "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{uncertainty}))\
             GLOBAL_UNIT_ASSIGNED_CONTEXT((#{length},#{angle},#{solid}))REPRESENTATION_CONTEXT('',''))"
        ));
        let list: Vec<String> = items.iter().map(|i| format!("#{i}")).collect();
        self.add(format!(
            "SHAPE_REPRESENTATION('',({}),#{context})",
            list.join(",")
        ));
        format!(
            "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','','');\n\
             FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n{}ENDSEC;\nEND-ISO-10303-21;\n",
            self.body
        )
    }
}

/// A 2 by 3 mm rectangle on z = 0 as two faces meeting along x = 1.
fn plane_faces(text: &mut Text, flip_second: bool) -> Vec<u32> {
    let p = [
        [0., 0., 0.],
        [1., 0., 0.],
        [2., 0., 0.],
        [2., 3., 0.],
        [1., 3., 0.],
        [0., 3., 0.],
    ];
    let v: Vec<(u32, [f64; 3])> = p.iter().map(|&q| (text.vertex(q), q)).collect();
    let e = [
        text.line(v[0], v[1]),
        text.line(v[1], v[2]),
        text.line(v[2], v[3]),
        text.line(v[3], v[4]),
        text.line(v[4], v[5]),
        text.line(v[5], v[0]),
        text.line(v[1], v[4]),
    ];
    let frame = text.frame([0.; 3], [0., 0., 1.], [1., 0., 0.]);
    let plane = text.add(format!("PLANE('',#{frame})"));
    let a = text.face(
        &[(e[0], true), (e[6], true), (e[4], true), (e[5], true)],
        plane,
        true,
    );
    let b = if flip_second {
        // The same region stated about the other side: the shared edge is
        // then used twice in one direction.
        text.face(
            &[(e[6], true), (e[3], false), (e[2], false), (e[1], false)],
            plane,
            false,
        )
    } else {
        text.face(
            &[(e[1], true), (e[2], true), (e[3], true), (e[6], false)],
            plane,
            true,
        )
    };
    vec![a, b]
}

/// An open cylinder, radius 2 and 5 tall about the z axis, without caps.
fn tube_face(text: &mut Text) -> u32 {
    let (a, b) = ([2., 0., 0.], [2., 0., 5.]);
    let (va, vb) = (text.vertex(a), text.vertex(b));
    let low = text.frame([0.; 3], [0., 0., 1.], [1., 0., 0.]);
    let high = text.frame([0., 0., 5.], [0., 0., 1.], [1., 0., 0.]);
    let bottom = text.circle(low, 2., va, va);
    let top = text.circle(high, 2., vb, vb);
    let seam = text.line((va, a), (vb, b));
    let support = text.frame([0.; 3], [0., 0., 1.], [1., 0., 0.]);
    let cylinder = text.add(format!("CYLINDRICAL_SURFACE('',#{support},2.)"));
    text.face(
        &[(bottom, true), (seam, true), (top, false), (seam, false)],
        cylinder,
        true,
    )
}

/// A quarter of a torus, major radius 4 and minor 1 about z, between the
/// half planes x = 0 and y = 0 on the positive side: a bent open tube.
fn bend_face(text: &mut Text) -> u32 {
    let (a, b) = ([5., 0., 0.], [0., 5., 0.]);
    let (va, vb) = (text.vertex(a), text.vertex(b));
    let start = text.frame([4., 0., 0.], [0., 1., 0.], [1., 0., 0.]);
    let end = text.frame([0., 4., 0.], [-1., 0., 0.], [0., 1., 0.]);
    let equator = text.frame([0.; 3], [0., 0., 1.], [1., 0., 0.]);
    let first = text.circle(start, 1., va, va);
    let last = text.circle(end, 1., vb, vb);
    let seam = text.circle(equator, 5., va, vb);
    let support = text.frame([0.; 3], [0., 0., 1.], [1., 0., 0.]);
    let torus = text.add(format!("TOROIDAL_SURFACE('',#{support},4.,1.)"));
    text.face(
        &[(first, true), (seam, true), (last, false), (seam, false)],
        torus,
        true,
    )
}

fn sheets(text: &str) -> brep::Result<Vec<Sheet>> {
    read_sheets(text, TOLERANCE, None)
}

fn one(text: &str) -> Sheet {
    let mut all = sheets(text).unwrap();
    assert_eq!(all.len(), 1);
    all.remove(0)
}

fn assert_bounds(sheet: &Sheet, expected: [[f64; 3]; 2]) {
    let bounds = sheet.bounds_mm();
    for side in 0..2 {
        for axis in 0..3 {
            assert!(
                (bounds[side][axis] - expected[side][axis]).abs() <= 1e-6,
                "{bounds:?} != {expected:?}"
            );
        }
    }
}

/// Mesh area, unpaired sides, the parameter area the cells cover and the
/// measured deviation. Every border edge of the sheet is a run of sides
/// used by one triangle; inner sides are used twice in opposite directions.
fn mesh_measures(sheet: &Sheet, deflection: f64) -> (f64, usize, f64, f64) {
    let options = mesh::Options {
        deflection_mm: deflection,
        angle_rad: 0.3,
        triangle_limit: 200_000,
    };
    let mesh = mesh::tessellate_sheet(sheet, options, None).unwrap();
    let mut sides = BTreeMap::<(u32, u32), i32>::new();
    let mut area = 0.;
    for triangle in &mesh.triangles {
        let [a, b, c] = triangle.map(|i| mesh.positions[i as usize]);
        let (ab, ac) = (crate::brep::sub(b, a), crate::brep::sub(c, a));
        area += 0.5 * crate::brep::norm(crate::brep::cross(ab, ac));
        for i in 0..3 {
            let (p, q) = (triangle[i], triangle[(i + 1) % 3]);
            *sides.entry((p.min(q), p.max(q))).or_default() += if p < q { 1 } else { -1 };
        }
    }
    assert!(sides.values().all(|n| n.abs() <= 1), "folded mesh");
    let unpaired = sides.values().filter(|&&n| n != 0).count();
    let covered: f64 = mesh
        .cells
        .iter()
        .map(|cell| {
            let [a, b, c] = cell.uv;
            0.5 * ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]))
        })
        .sum();
    // Every mesh vertex lies on the exact surface of its face.
    let surface = &sheet.boundary().faces[0].surface;
    for (cell, triangle) in mesh.cells.iter().zip(&mesh.triangles) {
        for (uv, &vertex) in cell.uv.iter().zip(triangle) {
            let exact = surface.evaluate(*uv).0;
            let at = mesh.positions[vertex as usize];
            assert!(crate::brep::distance(exact, at) <= 1e-9);
        }
    }
    (area, unpaired, covered.abs(), mesh.maximum_deviation_mm)
}

#[test]
fn plane_tube_and_bend_sheets_match_their_closed_forms() {
    let mut text = Text::new();
    let faces = plane_faces(&mut text, false);
    let model = text.surface_model("OPEN_SHELL", &faces);
    let plane = one(&text.file(&[model]));
    assert!((plane.area_mm2() - 6.).abs() <= 1e-9);
    assert_eq!(plane.faces().len(), 2);
    assert_bounds(&plane, [[0., 0., 0.], [2., 3., 0.]]);
    assert_eq!(plane.border_edges().len(), 6);

    let mut text = Text::new();
    let face = tube_face(&mut text);
    let model = text.surface_model("OPEN_SHELL", &[face]);
    let tube = one(&text.file(&[model]));
    assert!((tube.area_mm2() - 20. * PI).abs() <= 1e-6 * 20. * PI);
    assert!(tube.area_error_mm2() <= 1e-6);
    assert_bounds(&tube, [[-2., -2., 0.], [2., 2., 5.]]);
    assert_eq!(tube.border_edges().len(), 2);

    let mut text = Text::new();
    let face = bend_face(&mut text);
    let model = text.surface_model("OPEN_SHELL", &[face]);
    let bend = one(&text.file(&[model]));
    // Pappus: the minor circle's length swept by its centre's quarter turn.
    let expected = 2. * PI * 1. * (4. * PI / 2.);
    assert!(
        (bend.area_mm2() - expected).abs() <= 1e-6 * expected,
        "{}",
        bend.area_mm2()
    );
    assert_bounds(&bend, [[0., 0., -1.], [5., 5., 1.]]);
}

#[test]
fn sheet_meshes_cover_the_trimmed_domain_and_keep_the_border() {
    let mut text = Text::new();
    let faces = [tube_face(&mut text), bend_face(&mut text)];
    // Two separate models: the tube and the bend do not touch.
    let tube = text.surface_model("OPEN_SHELL", &faces[..1]);
    let bend = text.surface_model("OPEN_SHELL", &faces[1..]);
    let both = sheets(&text.file(&[tube, bend])).unwrap();
    assert_eq!(both.len(), 2);
    // Parameter rectangles: the tube's full turn by its height, the bend's
    // quarter turn by the minor circle's full turn.
    for (sheet, domain) in both.iter().zip([2. * PI * 5., PI / 2. * 2. * PI]) {
        for deflection in [0.05, 0.005] {
            let (_, unpaired, covered, deviation) = mesh_measures(sheet, deflection);
            assert!(deviation <= deflection);
            assert!((covered - domain).abs() <= 1e-9 * domain);
            assert!(unpaired > 0);
        }
        assert_eq!(sheet.border_edges().len(), 2);
    }
    // The tube's inscribed mesh converges to its exact area from below.
    let exact = both[0].area_mm2();
    let (coarse, ..) = mesh_measures(&both[0], 0.05);
    let (fine, ..) = mesh_measures(&both[0], 0.005);
    assert!(coarse <= fine && fine < exact && (exact - fine) / exact < 1e-3);
    let interrupt = || true;
    let stop: &dyn Fn() -> bool = &interrupt;
    let options = mesh::Options {
        deflection_mm: 0.01,
        angle_rad: 0.3,
        triangle_limit: 100_000,
    };
    assert_eq!(
        mesh::tessellate_sheet(&both[0], options, Some(stop)).unwrap_err(),
        brep::Error::Cancelled
    );
}

#[test]
fn malformed_open_shells_are_refused_with_their_kind() {
    // A face turned over against its neighbour uses their edge twice in
    // one direction.
    let mut text = Text::new();
    let faces = plane_faces(&mut text, true);
    let model = text.surface_model("OPEN_SHELL", &faces);
    assert_eq!(
        sheets(&text.file(&[model])).unwrap_err(),
        brep::Error::Invalid
    );
    // A malformed piece refuses the file even beside a valid one.
    let mut text = Text::new();
    let mut faces = plane_faces(&mut text, true);
    faces.push(tube_face(&mut text));
    let model = text.surface_model("OPEN_SHELL", &faces);
    assert_eq!(
        sheets(&text.file(&[model])).unwrap_err(),
        brep::Error::Invalid
    );
    // An oriented shell is refused rather than turned over by guess.
    let mut text = Text::new();
    let face = tube_face(&mut text);
    let shell = text.add(format!("OPEN_SHELL('',(#{face}))"));
    let oriented = text.add(format!("ORIENTED_OPEN_SHELL('',*,#{shell},.F.)"));
    let model = text.add(format!("SHELL_BASED_SURFACE_MODEL('',(#{oriented}))"));
    assert!(sheets(&text.file(&[model])).is_err());
    // A surface model outside every representation is not placed.
    let mut text = Text::new();
    let face = tube_face(&mut text);
    let model = text.surface_model("OPEN_SHELL", &[face]);
    let axis = text.frame([0.; 3], [0., 0., 1.], [1., 0., 0.]);
    let _ = model;
    assert_eq!(
        sheets(&text.file(&[axis])).unwrap_err(),
        brep::Error::Unsupported
    );
    // A file without solids or sheets has nothing to read.
    let mut text = Text::new();
    let axis = text.frame([0.; 3], [0., 0., 1.], [1., 0., 0.]);
    assert_eq!(
        sheets(&text.file(&[axis])).unwrap_err(),
        brep::Error::Unsupported
    );
    // Cancelled before any work.
    let mut text = Text::new();
    let face = tube_face(&mut text);
    let model = text.surface_model("OPEN_SHELL", &[face]);
    let stop: &dyn Fn() -> bool = &|| true;
    assert_eq!(
        read_sheets(&text.file(&[model]), TOLERANCE, Some(stop)).unwrap_err(),
        brep::Error::Cancelled
    );
}

/// A frustum solid and the tube sheet in one representation, with the
/// tube's face styled and that styling listed in a presentation.
fn mixed() -> String {
    let frustum = read_solids(FRUSTUM, TOLERANCE, None).unwrap().remove(0);
    let tube = one(&{
        let mut text = Text::new();
        let face = tube_face(&mut text);
        let model = text.surface_model("OPEN_SHELL", &[face]);
        text.file(&[model])
    });
    let written = crate::step::write_model(&[&frustum], &[&tube]).unwrap();
    let parsed = part21::parse(&written).unwrap();
    let sheet_face = *parsed
        .iter()
        .find(|(_, parts)| parts[0].name == "OPEN_SHELL")
        .map(|(_, parts)| match &parts[0].args[1] {
            Value::List(items) => match &items[0] {
                Value::Reference(id) => id,
                _ => unreachable!(),
            },
            _ => unreachable!(),
        })
        .unwrap();
    let solid_face = *parsed
        .iter()
        .find(|(_, parts)| parts[0].name == "CLOSED_SHELL")
        .map(|(_, parts)| match &parts[0].args[1] {
            Value::List(items) => match &items[0] {
                Value::Reference(id) => id,
                _ => unreachable!(),
            },
            _ => unreachable!(),
        })
        .unwrap();
    let styling = format!(
        "#90001=COLOUR_RGB('',1.,0.,0.);\n\
         #90002=PRESENTATION_STYLE_ASSIGNMENT((#90001));\n\
         #90003=STYLED_ITEM('color',(#90002),#{sheet_face});\n\
         #90004=STYLED_ITEM('color',(#90002),#{solid_face});\n\
         #90005=MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION('',(#90003,#90004),$);\n\
         ENDSEC;\nEND-ISO-10303-21;"
    );
    written.replacen("ENDSEC;\nEND-ISO-10303-21;", &styling, 1)
}

#[test]
fn a_shell_whose_faces_do_not_meet_is_one_sheet_per_piece() {
    // A tube, a two-face rectangle and a bend in one open shell: three
    // pieces, every face kept, none merged, in the order of their faces.
    let mut text = Text::new();
    let mut faces = vec![tube_face(&mut text)];
    faces.extend(plane_faces(&mut text, false));
    faces.push(bend_face(&mut text));
    let model = text.surface_model("OPEN_SHELL", &faces);
    let read = sheets(&text.file(&[model])).unwrap();
    let areas: Vec<f64> = read.iter().map(Sheet::area_mm2).collect();
    let counts: Vec<usize> = read.iter().map(|s| s.faces().len()).collect();
    assert_eq!(counts, [1, 2, 1]);
    for (area, expected) in areas.iter().zip([20. * PI, 6., 4. * PI * PI]) {
        assert!((area - expected).abs() <= 1e-6 * expected, "{areas:?}");
    }
    // Each piece keeps only its own records and writes and reads back.
    assert_eq!(read[1].boundary().edges.len(), 7);
    assert_eq!(read[1].boundary().vertices.len(), 6);
    let written = crate::step::write_model(&[], &read.iter().collect::<Vec<_>>()).unwrap();
    verify_sheets(&written, &read.iter().collect::<Vec<_>>(), 1e-6).unwrap();
    // A connected shell is one piece, returned whole.
    let one = &read[1];
    assert_eq!(super::super::brep::pieces(one.boundary()).len(), 1);
}

#[test]
fn mixed_files_read_every_solid_and_every_sheet() {
    let text = mixed();
    assert!(has_surface_models(&text));
    // Solid readers keep refusing the whole file: none of it is dropped.
    assert_eq!(
        read_solids(&text, TOLERANCE, None).unwrap_err(),
        brep::Error::Unsupported
    );
    let model = read_model(&text, TOLERANCE, None).unwrap();
    assert_eq!((model.solids.len(), model.sheets.len()), (1, 1));
    assert!((model.sheets[0].area_mm2() - 20. * PI).abs() <= 1e-6 * 20. * PI);
    // The solid view holds the solid alone, with its own styling kept.
    let view = solid_view(&text).unwrap().unwrap();
    assert!(!has_surface_models(&view));
    assert!(!view.contains("#90003=") && view.contains("#90004="));
    assert!(view.contains("PRESENTATION_REPRESENTATION('',(#90004),$)"));
    assert!(!super::super::brep::has_unowned_topology(&view));
    let solids = read_solids(&view, TOLERANCE, None).unwrap();
    assert_eq!(solids.len(), 1);
    assert!((solids[0].volume_mm3() - model.solids[0].volume_mm3()).abs() <= 1e-9);
    // Sheet-only and solid-only files.
    assert!(solid_view(FRUSTUM).unwrap().is_some_and(|v| v == FRUSTUM));
    let mut surface = Text::new();
    let face = tube_face(&mut surface);
    let model = surface.surface_model("OPEN_SHELL", &[face]);
    let surface = surface.file(&[model]);
    assert!(solid_view(&surface).unwrap().is_none());
    assert!(read_sheets(FRUSTUM, TOLERANCE, None).unwrap().is_empty());
    // Written models read back as the same solids and sheets.
    let read = read_model(&text, TOLERANCE, None).unwrap();
    let again = crate::step::write_model(
        &read.solids.iter().collect::<Vec<_>>(),
        &read.sheets.iter().collect::<Vec<_>>(),
    )
    .unwrap();
    let area = verify_sheets(&again, &read.sheets.iter().collect::<Vec<_>>(), 1e-6).unwrap();
    assert!((area - 20. * PI).abs() <= 1e-6 * 20. * PI);
    let moved = read.sheets[0]
        .moved(&|p| [p[0] + 1., p[1], p[2]], &|v| v)
        .unwrap();
    assert!(verify_sheets(&again, &[&moved], 1e-6).is_err());
}

#[test]
fn a_closed_shell_in_a_surface_model_stays_a_sheet() {
    // Only an inside makes a solid; a closed shell stated as a surface
    // model keeps its stated kind and has area but no volume.
    let frustum = read_solids(FRUSTUM, TOLERANCE, None).unwrap().remove(0);
    let written = crate::step::write_model(&[&frustum], &[]).unwrap();
    let as_surface = written
        .replace("MANIFOLD_SOLID_BREP('',", "SHELL_BASED_SURFACE_MODEL('',(")
        .replace("ADVANCED_BREP_SHAPE_REPRESENTATION", "SHAPE_REPRESENTATION");
    // Close the extra list parenthesis opened above.
    let as_surface = {
        let at = as_surface.find("SHELL_BASED_SURFACE_MODEL('',(").unwrap();
        let end = at + as_surface[at..].find(");").unwrap();
        format!("{}));{}", &as_surface[..end], &as_surface[end + 2..])
    };
    let model = read_model(&as_surface, TOLERANCE, None).unwrap();
    assert_eq!((model.solids.len(), model.sheets.len()), (0, 1));
    let area: f64 = frustum.faces().iter().map(|f| f.area_mm2).sum();
    assert!((model.sheets[0].area_mm2() - area).abs() <= 1e-6 * area);
    assert!(model.sheets[0].border_edges().is_empty());
}

#[test]
fn record_edits_keep_strings_comments_and_neighbours() {
    let removed: BTreeSet<u32> = [7, 9].into_iter().collect();
    assert_eq!(
        without("#3=SHAPE_REPRESENTATION('#7,',(#1, #7 ,#8),#2)", &removed),
        "#3=SHAPE_REPRESENTATION('#7,',(#1, #8),#2)"
    );
    assert_eq!(without("#3=X((#1,/* #9, */#9))", &removed), "#3=X((#1))");
    assert_eq!(without("#7=X((#1,#9))", &removed), "#7=X((#1))");
    assert_eq!(without("#3=X((#9,#7,#1))", &removed), "#3=X((#1))");
    assert_eq!(
        without("#3=X(('it''s #9',#9,#1))", &removed),
        "#3=X(('it''s #9',#1))"
    );
}
