//! Independent, editable furniture projects. The house holds one-way native
//! references. The example catalog supplies navigation in the other direction.
use super::*;
use multicad_model::project_references;

type Block = (&'static str, [f64; 3], [f64; 3], &'static str);

fn table([w, d, h]: [f64; 3]) -> Vec<Block> {
    let mut parts = vec![("Oak top", [0., 0., h - 32.], [w, d, 32.], "Oak")];
    for (name, x, y) in [
        ("Front left", 65., 65.),
        ("Front right", w - 125., 65.),
        ("Back left", 65., d - 125.),
        ("Back right", w - 125., d - 125.),
    ] {
        parts.push((name, [x, y, 0.], [60., 60., h - 32.], "Oak"));
    }
    for (name, y) in [("Front apron", 76.), ("Back apron", d - 99.)] {
        parts.push((name, [125., y, h - 112.], [w - 250., 23., 80.], "Oak"));
    }
    parts
}

// Wall units stand against the west wall, facing +X.
fn shelves([d, w, h]: [f64; 3], count: usize) -> Vec<Block> {
    let mut parts = vec![
        ("Left side", [0., 0., 0.], [d, 20., h], "Oak"),
        ("Right side", [0., w - 20., 0.], [d, 20., h], "Oak"),
    ];
    for i in 0..count {
        let z = (h - 24.) * i as f64 / (count - 1) as f64;
        parts.push((
            [
                "Bottom",
                "Shelf one",
                "Shelf two",
                "Shelf three",
                "Shelf four",
                "Top",
            ][if i == count - 1 { 5 } else { i }],
            [0., 20., z],
            [d, w - 40., 24.],
            "Oak",
        ));
    }
    parts
}

fn write(dir: &Path, file: &str, title: &str, parts: Vec<Block>) -> Result {
    let (doc, colors) = House::palette(title)?;
    let mut s = Session::new(doc)?;
    let mut ids = vec![];
    let mut palette = std::collections::BTreeMap::new();
    for (name, origin, size, color) in parts {
        let request = PrimitiveRequest::new(
            name,
            PrimitiveParameters::Box {
                size: size.map(length),
                frame: PrimitiveFrame {
                    origin: origin.map(length),
                    ..Default::default()
                },
            },
        );
        s.commit(model::prepare_primitive(&s, s.revision(), actor(), &request)?.prepared)?;
        paint(&mut s, &[request.body], colors[color])?;
        ids.push(request.body);
        let EntityData::Material {
            color_rgba: [r, g, b, _],
            ..
        } = s.document().get(colors[color]).unwrap().data
        else {
            unreachable!()
        };
        palette.insert(name, [r, g, b].map(|v| f32::from(v) / 255.));
    }
    hierarchy::group(&mut s, None, title, ids)?;
    let model = Compiler::default().compile(s.document(), s.revision())?;
    let preview = native_preview::render_preview_with_color(s.document(), &model, false, |name| {
        palette.get(name).copied().unwrap_or([0.72, 0.49, 0.3])
    })?;
    let edits = project_file::info::edits(
        s.document(),
        &FileInfo {
            name: title.into(),
            description: format!(
                "{title} for Linden House and Workshop. Expand {title} in Model to edit each solid. Use Related examples in Project to see it in the house."
            ),
            preview: Some(preview),
            capture_on_save: true,
        },
    )?;
    s.commit(s.prepare(Request {
        expected_revision: s.revision(),
        actor: actor(),
        label: "Furniture preview".into(),
        edits,
    })?)?;
    project_file::write(
        &ProjectFile::new(s.document().clone())?,
        &mut fs::File::create_new(dir.join(file))?,
        Default::default(),
    )?;
    Ok(())
}

pub(super) fn install(house: &mut House, dir: &Path, reuse: bool) -> Result {
    let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let pantry = shelves([600., 2300., 2100.], 6);
    // Rotate the shelving unit in the room to face west.
    let mut linen = shelves([450., 660., 2040.], 5);
    linen.push(("Linen door", [450., 2., 2.], [20., 656., 2036.], "Spruce"));
    let mut wardrobe = shelves([560., 1700., 2120.], 3);
    for (name, y) in [("Left door", 2.), ("Right door", 851.)] {
        wardrobe.push((name, [560., y, 0.], [20., 847., 2120.], "Spruce"));
        wardrobe.push((
            if y == 2. { "Left pull" } else { "Right pull" },
            [580., if y == 2. { 790. } else { 890. }, 870.],
            [25., 20., 360.],
            "Zinc",
        ));
    }
    let mut bed = vec![
        ("Headboard", [0., 2195., 0.], [2020., 45., 960.], "Oak"),
        ("Footboard", [0., 0., 0.], [2020., 45., 330.], "Oak"),
        ("Left rail", [0., 45., 95.], [40., 2150., 235.], "Oak"),
        ("Right rail", [1980., 45., 95.], [40., 2150., 235.], "Oak"),
        (
            "Centre support",
            [990., 45., 95.],
            [40., 2150., 215.],
            "Oak",
        ),
        ("Mattress", [40., 45., 330.], [1940., 2150., 250.], "Linen"),
        (
            "Left pillow",
            [165., 1730., 580.],
            [750., 370., 125.],
            "Linen",
        ),
        (
            "Right pillow",
            [1105., 1730., 580.],
            [750., 370., 125.],
            "Linen",
        ),
        ("Coverlet", [40., 45., 580.], [1940., 1510., 65.], "Teal"),
    ];
    for i in 0..14 {
        bed.push((
            "Spruce slat",
            [40., 60. + i as f64 * 153., 310.],
            [1940., 110., 20.],
            "Spruce",
        ));
    }
    for (file, title, level, xyz, parts) in [
        (
            "welded-workbench.tcd",
            "Workbench",
            0,
            [500., 2050., 0.],
            vec![],
        ),
        ("cabinet.tcd", "Cabinet", 0, [2870., 2600., 0.], vec![]),
        (
            "pantry-shelves.tcd",
            "Pantry shelves",
            0,
            [11620., 2780., 0.],
            pantry,
        ),
        (
            "kitchen-base.tcd",
            "Kitchen base",
            1,
            [9330., 7860., 0.],
            vec![
                ("Left end", [0., 0., 0.], [24., 580., 670.], "Oak"),
                ("Right end", [1326., 0., 0.], [24., 580., 670.], "Oak"),
                ("Base", [24., 0., 80.], [1302., 580., 22.], "Oak"),
                ("Left door", [25., 0., 103.], [648., 20., 565.], "Spruce"),
                ("Right door", [677., 0., 103.], [648., 20., 565.], "Spruce"),
            ],
        ),
        (
            "dining-table.tcd",
            "Dining table",
            1,
            [8720., 5100., 0.],
            table([1850., 950., 760.]),
        ),
        (
            "reading-table.tcd",
            "Reading table",
            1,
            [1450., 5800., 0.],
            table([1600., 770., 420.]),
        ),
        (
            "sofa.tcd",
            "Sofa",
            1,
            [230., 4490., 0.],
            vec![
                ("Base", [0., 0., 0.], [900., 2110., 310.], "Oak"),
                ("Back", [0., 0., 310.], [180., 2110., 510.], "Teal"),
                ("Arm left", [180., 0., 310.], [720., 145., 280.], "Teal"),
                ("Arm right", [180., 1965., 310.], [720., 145., 280.], "Teal"),
                (
                    "Cushion one",
                    [180., 145., 310.],
                    [720., 905., 140.],
                    "Linen",
                ),
                (
                    "Cushion two",
                    [180., 1060., 310.],
                    [720., 905., 140.],
                    "Linen",
                ),
            ],
        ),
        (
            "window-seat.tcd",
            "Window seat",
            1,
            [740., 7480., 0.],
            vec![
                ("Seat", [0., 0., 310.], [3080., 880., 40.], "Oak"),
                ("Cushion", [0., 0., 350.], [3080., 880., 120.], "Teal"),
                ("Left end", [0., 0., 0.], [40., 880., 310.], "Oak"),
                ("Centre", [1520., 0., 0.], [40., 880., 310.], "Oak"),
                ("Right end", [3040., 0., 0.], [40., 880., 310.], "Oak"),
            ],
        ),
        ("bed.tcd", "Bed", 2, [8630., 6140., 0.], bed),
        ("wardrobe.tcd", "Wardrobe", 2, [7660., 5700., 0.], wardrobe),
        (
            "vanity.tcd",
            "Vanity",
            2,
            [156., 4230., 0.],
            vec![
                ("Carcass", [0., 0., 0.], [440., 940., 650.], "Oak"),
                ("Lower drawer", [440., 2., 30.], [20., 936., 292.], "Spruce"),
                (
                    "Upper drawer",
                    [440., 2., 326.],
                    [20., 936., 320.],
                    "Spruce",
                ),
                ("Upper pull", [460., 150., 490.], [28., 640., 26.], "Zinc"),
                ("Lower pull", [460., 150., 206.], [28., 640., 26.], "Zinc"),
            ],
        ),
        (
            "mirror.tcd",
            "Mirror",
            2,
            [150., 4240., 1020.],
            vec![
                ("Backing", [0., 0., 0.], [20., 920., 890.], "Oak"),
                ("Glass", [20., 16., 16.], [10., 888., 858.], "Glazing"),
            ],
        ),
        (
            "linen-cabinet.tcd",
            "Linen cabinet",
            2,
            [168., 3340., 0.],
            linen,
        ),
        (
            "towel-rail.tcd",
            "Towel rail",
            2,
            [4350., 7040., 650.],
            vec![
                ("Rail", [40., 0., 570.], [50., 900., 50.], "Zinc"),
                ("Bath towel", [0., 180., 0.], [40., 540., 610.], "Teal"),
            ],
        ),
    ] {
        let source = if reuse || parts.is_empty() {
            sources.join(file)
        } else {
            write(dir, file, title, parts)?;
            dir.join(file)
        };
        let [x, y, z] = xyz;
        let placement = Placement {
            translation_mm: [x, y, z + LEVELS[level].1],
            rotation_xyzw: if file == "pantry-shelves.tcd" {
                [0., 0., 1., 0.]
            } else {
                [0., 0., 0., 1.]
            },
        };
        let s = &mut house.s;
        let p = project_references::prepare_reference_file(
            s,
            s.revision(),
            actor(),
            None,
            &source,
            title,
            placement,
        )?;
        house.floors[level].plan.push(p.instances[0]);
        s.commit(p.prepared)?;
        println!("Linked {file}");
    }
    Ok(())
}
