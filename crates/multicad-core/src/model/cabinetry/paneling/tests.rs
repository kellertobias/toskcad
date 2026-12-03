use super::*;
use crate::{
    commands::Channel,
    materials::LibraryDefinition,
    model::{PanelRequest, PanelShape, prepare_panel, prepare_panel_edit, resolve_panel},
    project_file::{self, ProjectFile},
};
use PanelEdgeProfile::{Groove, Square, Tongue};

fn stock(physical: [f64; 2], layout: Option<PanelStockLayout>) -> (Document, EntityId) {
    let document = Document::new("Paneling fixture").unwrap();
    let material = Entity::new(
        "OSB",
        EntityData::Material {
            density_kg_m3: None,
            color_rgba: [175, 140, 90, 255],
            section_hatch: None,
        },
    );
    let stock = LibraryDefinition::Stock(crate::materials::Stock {
        material: material.id,
        specification: StockKind::Panel {
            thickness_mm: 19.,
            length_mm: physical[0],
            width_mm: physical[1],
            grain: Grain::AlongLength,
        },
        paneling: layout,
    })
    .entity(EntityId::new(), "Factory panel")
    .unwrap();
    let id = stock.id;
    let document = document
        .edited(&[Mutation::Insert(material), Mutation::Insert(stock)])
        .unwrap();
    (document, id)
}

fn input(stock: EntityId, width_mm: f64, height_mm: f64) -> PanelingInput {
    PanelingInput {
        stock,
        plane: PanelPlane::Xz,
        origin_mm: [10., 20., 30.],
        width_mm,
        height_mm,
        stagger: true,
    }
}

fn osb_wall() -> (Document, EditablePaneling) {
    let (document, stock) = stock(
        [2200., 750.],
        Some(PanelStockLayout {
            cover_length_mm: 2190.,
            cover_width_mm: 745.,
            edges: [Groove, Tongue, Groove, Tongue],
        }),
    );
    let layout = EditablePaneling {
        input: input(stock, 1500., 1490.),
        tiles: [[0., 0.], [-1440., 745.], [750., 745.]]
            .map(|from| {
                let mut tile = PanelingTile::new(from, [2190., 745.]);
                tile.trim([1500., 1490.]).unwrap();
                tile
            })
            .to_vec(),
    };
    (document, layout)
}

#[test]
fn attached_layout_round_trips_updates_and_removes_without_replacing_the_panel() {
    let (document, stock) = stock(
        [1800., 750.],
        Some(PanelStockLayout {
            cover_length_mm: 1790.,
            cover_width_mm: 745.,
            edges: [Groove, Tongue, Groove, Tongue],
        }),
    );
    let actor = || Actor::local(Channel::Ui);
    let mut session = Session::new(document).unwrap();
    let request = PanelRequest::new(
        "Large OSB panel",
        PanelDefinition {
            output: BodyOutput {
                body: EntityId::new(),
            },
            source: PanelSource::Rectangle {
                stock,
                plane: PanelPlane::Xz,
                origin: [10., 20., 30.].map(length),
                length: length(3000.),
                width: length(2000.),
            },
            grain: GrainAxis::Free,
            edges: PanelEdges::default(),
            oversize: None,
        },
    );
    let prepared = prepare_panel(&session, 0, actor(), &request).unwrap();
    session.commit(prepared.prepared).unwrap();
    let source = request.body;
    let before = session.document().clone();
    assert_eq!(paneling_source(&before, source), Some(source));
    assert_eq!(paneling_source(&before, request.feature), None);
    let input = paneling_source_input(&before, source).unwrap();
    assert_eq!(input.stock, stock);
    assert_eq!(input.plane, PanelPlane::Xy);
    assert_eq!(input.origin_mm, [0.; 3]);
    assert_eq!([input.width_mm, input.height_mm], [3000., 2000.]);
    let layout = EditablePaneling::automatic(&before, &input).unwrap();
    let id = EntityId::new();
    let save = PanelingAttachmentRequest::Save {
        source,
        id,
        layout: layout.clone(),
    };
    let prepared = prepare_paneling_attachment(&session, 1, actor(), &save).unwrap();
    assert!(prepared.outputs.is_empty());
    assert_eq!(session.document(), &before);
    session.commit(prepared.prepared).unwrap();
    let applied = session.document().clone();
    assert_eq!(applied.entities().count(), before.entities().count() + 1);
    assert_eq!(applied.get(source), before.get(source));
    assert_eq!(applied.get(request.feature), before.get(request.feature));
    assert_eq!(applied.hierarchy(), before.hierarchy());
    assert!(has_attached_paneling(&applied, source));
    for tile in &layout.tiles {
        assert!(applied.get(tile.body).is_none() && applied.get(tile.feature).is_none());
    }
    let saved = attached_paneling_for(&applied, source).unwrap().unwrap();
    let pieces = saved.pieces.as_ref().unwrap();
    assert_eq!(pieces.len(), 6);
    assert_eq!(
        pieces[0].factory_edges,
        [Some(Groove), Some(Tongue), Some(Groove), Some(Tongue)]
    );
    assert_eq!(
        [pieces[0].cut_length_mm, pieces[0].cut_width_mm],
        [1800., 750.]
    );
    assert_eq!(saved.id, id);
    assert_eq!(saved.layout, layout);
    assert_eq!(paneling_attachments(&applied).unwrap()[&source], saved);
    session.undo(2, actor()).unwrap();
    assert_eq!(session.document(), &before);
    session.redo(3, actor()).unwrap();
    assert_eq!(session.document(), &applied);

    let file = ProjectFile::new(applied.clone()).unwrap();
    assert!(file.capabilities().contains(PANELING_ATTACHMENT_CAPABILITY));
    let mut bytes = vec![];
    project_file::write(&file, &mut bytes, Default::default()).unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    assert_eq!(reopened.document, applied);
    assert_eq!(
        attached_paneling_for(&reopened.document, source).unwrap(),
        Some(saved)
    );

    let mut stock_entity = applied.get(stock).unwrap().clone();
    let Some(LibraryDefinition::Stock(mut specification)) =
        crate::materials::read(&stock_entity).unwrap()
    else {
        panic!("panel stock")
    };
    specification.paneling.as_mut().unwrap().cover_length_mm -= 5.;
    stock_entity = LibraryDefinition::Stock(specification)
        .entity(stock, &stock_entity.name)
        .unwrap();
    let changed_stock = applied.edited(&[Mutation::Replace(stock_entity)]).unwrap();
    validate_paneling(&changed_stock).unwrap();
    let stale_stock = attached_paneling_for(&changed_stock, source)
        .unwrap()
        .unwrap();
    assert!(stale_stock.pieces.is_none());
    assert_eq!(stale_stock.layout, layout);

    let mut session = Session::new(reopened.document).unwrap();
    let mut panel = request.panel;
    let PanelSource::Rectangle {
        length: panel_length,
        ..
    } = &mut panel.source
    else {
        panic!("rectangular source")
    };
    *panel_length = length(3200.);
    let prepared = prepare_panel_edit(&session, 0, actor(), request.feature, &panel).unwrap();
    session.commit(prepared.prepared).unwrap();
    let stale = attached_paneling_for(session.document(), source)
        .unwrap()
        .unwrap();
    assert!(stale.pieces.is_none());
    assert_eq!(stale.layout.input.width_mm, 3200.);
    assert_eq!(stale.layout.tiles, layout.tiles);
    assert!(prepare_paneling_attachment(&session, 1, actor(), &save).is_err());
    let layout = EditablePaneling::automatic(session.document(), &stale.layout.input).unwrap();
    let updated = PanelingAttachmentRequest::Save { source, id, layout };
    let prepared = prepare_paneling_attachment(&session, 1, actor(), &updated).unwrap();
    session.commit(prepared.prepared).unwrap();
    let updated = session.document().clone();
    let saved = attached_paneling_for(&updated, source).unwrap().unwrap();
    assert_eq!(saved.id, id);
    assert!(saved.pieces.is_some());
    assert_eq!(read_panel(&updated, request.feature).unwrap(), panel);
    let remove = PanelingAttachmentRequest::Remove { source, id };
    let prepared = prepare_paneling_attachment(&session, 2, actor(), &remove).unwrap();
    session.commit(prepared.prepared).unwrap();
    assert!(!has_attached_paneling(session.document(), source));
    assert_eq!(
        attached_paneling_for(session.document(), source).unwrap(),
        None
    );
    assert_eq!(session.document().get(source), updated.get(source));
    assert_eq!(
        read_panel(session.document(), request.feature).unwrap(),
        panel
    );
    session.undo(3, actor()).unwrap();
    assert_eq!(session.document(), &updated);
}

#[test]
fn manual_paneling_derives_cut_sizes_and_reports_equal_area_overlap_and_gap() {
    let (document, mut layout) = osb_wall();
    let draft = draft_paneling(&document, &layout).unwrap();
    assert!(draft.issues.is_empty());
    assert_eq!(
        draft
            .plan
            .pieces
            .iter()
            .map(|piece| [piece.cut_length_mm, piece.cut_width_mm])
            .collect::<Vec<_>>(),
        [[1500., 750.], [760., 750.], [750., 750.]]
    );
    assert_eq!(
        draft.plan.pieces[1].factory_edges,
        [None, Some(Tongue), Some(Groove), Some(Tongue)]
    );
    assert_eq!(
        draft.plan.pieces[2].factory_edges,
        [Some(Groove), None, Some(Groove), Some(Tongue)]
    );

    layout.tiles[2].origin_mm[0] = 749.;
    let invalid = draft_paneling(&document, &layout).unwrap();
    assert!(invalid.issues.contains(&PanelingIssue::Overlap {
        first: 1,
        second: 2,
        rect: PanelingRect {
            min: [749., 745.],
            max: [750., 1490.]
        }
    }));
    assert!(invalid.issues.contains(&PanelingIssue::Gap(PanelingRect {
        min: [1499., 745.],
        max: [1500., 1490.],
    })));

    layout.tiles[2].origin_mm[0] = 750.;
    layout.tiles[2].turn = PanelingTurn::Half;
    let invalid = draft_paneling(&document, &layout).unwrap();
    assert!(invalid.issues.iter().any(|issue| matches!(issue,
        PanelingIssue::Seam { first: 0, second: 2, segment, .. }
            if *segment == [[750., 745.], [1500., 745.]]
    )));
}

#[test]
fn manual_paneling_reopens_retains_part_ids_and_undoes_one_seam_edit() {
    let (document, layout) = osb_wall();
    let actor = || Actor::local(Channel::Ui);
    let mut session = Session::new(document).unwrap();
    let request =
        PanelingRequest::edit_layout(session.document(), "Test wall", layout.clone(), None)
            .unwrap();
    let prepared = prepare_paneling(&session, 0, actor(), &request).unwrap();
    session.commit(prepared.prepared).unwrap();
    let before = session.document().clone();
    let closed = ProjectFile::new(before.clone()).unwrap();
    assert!(closed.capabilities().contains(EDITABLE_PANELING_CAPABILITY));
    let mut bytes = vec![];
    project_file::write(&closed, &mut bytes, Default::default()).unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    let saved = paneling_layout_for(&reopened.document, request.component)
        .unwrap()
        .unwrap();
    assert_eq!(saved.layout, layout);
    let mut session = Session::new(reopened.document).unwrap();
    let mut edited = saved.layout;
    edited.tiles[1].resize(0, 760., [2190., 745.]).unwrap();
    edited.tiles[1].origin_mm[0] = 0.;
    edited.tiles[2].resize(0, 740., [2190., 745.]).unwrap();
    edited.tiles[2].origin_mm[0] = 760.;
    let changed = PanelingRequest::edit_layout(
        session.document(),
        saved.name,
        edited.clone(),
        Some(saved.id),
    )
    .unwrap();
    let prepared = prepare_paneling(&session, session.revision(), actor(), &changed).unwrap();
    assert_eq!(prepared.outputs, request.outputs);
    session.commit(prepared.prepared).unwrap();
    let pieces = paneling_pieces(session.document()).unwrap();
    let left = pieces[&layout.tiles[1].body];
    let right = pieces[&layout.tiles[2].body];
    assert_eq!([left.cover_length_mm, left.cut_length_mm], [760., 770.]);
    assert_eq!(
        [right.u_mm, right.cover_length_mm, right.cut_length_mm],
        [760., 740., 740.]
    );
    assert_eq!(
        paneling_layout_for(session.document(), saved.id.component)
            .unwrap()
            .unwrap()
            .layout,
        edited
    );
    session.undo(session.revision(), actor()).unwrap();
    assert_eq!(session.document(), &before);
}

#[test]
fn existing_automatic_paneling_can_open_in_the_2d_editor() {
    let (document, layout) = osb_wall();
    let actor = Actor::local(Channel::Ui);
    let mut session = Session::new(document).unwrap();
    let plan = plan_paneling(session.document(), &layout.input).unwrap();
    let request = PanelingRequest::new("Older wall", plan.clone());
    let prepared = prepare_paneling(&session, 0, actor, &request).unwrap();
    session.commit(prepared.prepared).unwrap();
    let saved = paneling_layout_for(session.document(), request.component)
        .unwrap()
        .unwrap();
    let drafted = draft_paneling(session.document(), &saved.layout).unwrap();
    assert!(drafted.issues.is_empty());
    assert_eq!(drafted.plan.pieces, plan.pieces);
    assert_eq!(
        saved
            .layout
            .tiles
            .iter()
            .map(|tile| tile.body)
            .collect::<Vec<_>>(),
        request
            .outputs
            .iter()
            .map(|output| output.body)
            .collect::<Vec<_>>()
    );
}

#[test]
fn turned_tile_keeps_its_swapped_grain_and_rejects_mismatched_archive_receipts() {
    let (document, stock) = stock([100., 60.], None);
    let mut tile = PanelingTile::new([0., 0.], [100., 60.]);
    tile.turn = PanelingTurn::Quarter;
    let layout = EditablePaneling {
        input: input(stock, 60., 100.),
        tiles: vec![tile],
    };
    let mut session = Session::new(document).unwrap();
    let actor = Actor::local(Channel::Ui);
    let request =
        PanelingRequest::edit_layout(session.document(), "Turned panel", layout, None).unwrap();
    let prepared = prepare_paneling(&session, 0, actor, &request).unwrap();
    session.commit(prepared.prepared).unwrap();
    let panel = read_panel(session.document(), tile.feature).unwrap();
    assert_eq!(panel.grain, GrainAxis::V);
    let pieces = paneling_pieces(session.document()).unwrap();
    let cut = pieces[&tile.body];
    assert_eq!([cut.cut_length_mm, cut.cut_width_mm], [60., 100.]);
    let mut provenance = session.document().get(request.provenance).unwrap().clone();
    let EntityData::Extension { definition, .. } = &mut provenance.data else {
        unreachable!()
    };
    definition.data["layout"]["tiles"][0]["origin_mm"][0] = serde_json::json!(1.);
    assert!(
        session
            .document()
            .edited(&[Mutation::Replace(provenance)])
            .and_then(|doc| validate_paneling(&doc))
            .is_err()
    );
}

#[test]
fn alternate_course_centers_the_osb_seam_and_preserves_inward_profiles() {
    let (document, stock) = stock(
        [2200., 380.],
        Some(PanelStockLayout {
            cover_length_mm: 2180.,
            cover_width_mm: 350.,
            edges: [Groove, Tongue, Groove, Tongue],
        }),
    );
    let plan = plan_paneling(&document, &input(stock, 1500., 640.)).unwrap();
    let [base, left, right] = plan.pieces.as_slice() else {
        panic!("expected one whole course followed by two centered pieces")
    };
    assert_eq!([base.cover_length_mm, base.cover_width_mm], [1500., 350.]);
    assert_eq!([left.u_mm, right.u_mm], [0., 750.]);
    assert_eq!([left.v_mm, right.v_mm], [350., 350.]);
    assert_eq!([left.cover_length_mm, right.cover_length_mm], [750., 750.]);
    assert_eq!([left.cover_width_mm, right.cover_width_mm], [290., 290.]);
    assert_eq!(left.factory_edges, [None, Some(Tongue), Some(Groove), None]);
    assert_eq!(
        right.factory_edges,
        [Some(Groove), None, Some(Groove), None]
    );
    assert_eq!([left.cut_length_mm, right.cut_length_mm], [770., 750.]);
    assert_eq!([left.cut_width_mm, right.cut_width_mm], [290., 290.]);
    assert_eq!(base.cut_width_mm, 380.);
}

#[test]
fn long_courses_stagger_by_half_stock_and_layouts_bound_piece_count() {
    let (document, stock) = stock([400., 120.], None);
    let plan = plan_paneling(&document, &input(stock, 1000., 200.)).unwrap();
    let rows = |course| {
        plan.pieces
            .iter()
            .filter(|piece| piece.course == course)
            .map(|piece| (piece.u_mm, piece.cover_length_mm))
            .collect::<Vec<_>>()
    };
    assert_eq!(rows(1), [(0., 400.), (400., 400.), (800., 200.)]);
    assert_eq!(rows(2), [(0., 200.), (200., 400.), (600., 400.)]);
    assert!(
        plan_paneling(&document, &input(stock, 10_000., 8_000.))
            .unwrap_err()
            .to_string()
            .contains("512-piece")
    );
}

#[test]
fn incompatible_factory_seams_name_both_pieces_and_edges() {
    let (document, stock) = stock(
        [2200., 350.],
        Some(PanelStockLayout {
            cover_length_mm: 2180.,
            cover_width_mm: 350.,
            edges: [Tongue, Tongue, Square, Square],
        }),
    );
    let paneling = input(stock, 1500., 640.);
    let details = plan_paneling_detailed(&document, &paneling).unwrap_err();
    assert_eq!(
        details,
        PanelingError::IncompatibleSeam {
            first: PanelingSeamSide {
                course: 2,
                position: 1,
                edge: PanelEdgeName::UEnd,
                profile: Some(Tongue),
            },
            second: PanelingSeamSide {
                course: 2,
                position: 2,
                edge: PanelEdgeName::UStart,
                profile: Some(Tongue),
            },
        }
    );
    let error = plan_paneling(&document, &paneling).unwrap_err().to_string();
    assert_eq!(error, details.to_string());
    assert!(
        error.contains("Course 2 · panel 1 right edge (tongue)"),
        "{error}"
    );
    assert!(
        error.contains("Course 2 · panel 2 left edge (tongue)"),
        "{error}"
    );
}

#[test]
fn incompatible_courses_report_top_and_bottom_profiles() {
    let (document, stock) = stock(
        [2200., 350.],
        Some(PanelStockLayout {
            cover_length_mm: 2200.,
            cover_width_mm: 350.,
            edges: [Square, Square, Tongue, Square],
        }),
    );
    assert_eq!(
        plan_paneling_detailed(&document, &input(stock, 1500., 640.)).unwrap_err(),
        PanelingError::IncompatibleSeam {
            first: PanelingSeamSide {
                course: 1,
                position: 1,
                edge: PanelEdgeName::VEnd,
                profile: Some(Square),
            },
            second: PanelingSeamSide {
                course: 2,
                position: 1,
                edge: PanelEdgeName::VStart,
                profile: Some(Tongue),
            },
        }
    );
}

#[test]
fn one_apply_preserves_rectangle_sources_cut_provenance_and_undo() {
    let (document, stock) = stock(
        [400., 150.],
        Some(PanelStockLayout {
            cover_length_mm: 400.,
            cover_width_mm: 145.,
            edges: [Square, Square, Groove, Tongue],
        }),
    );
    let mut session = Session::new(document.clone()).unwrap();
    let plan = plan_paneling(
        &document,
        &PanelingInput {
            stagger: false,
            ..input(stock, 650., 200.)
        },
    )
    .unwrap();
    let request = PanelingRequest::new("Workshop wall", plan.clone());
    let actor = || Actor::local(Channel::Ui);
    let prepared = prepare_paneling(&session, 0, actor(), &request).unwrap();
    assert_eq!(session.document(), &document);
    let outputs = prepared.outputs;
    session.commit(prepared.prepared).unwrap();
    assert_eq!(session.revision(), 1);
    let applied = session.document();
    assert!(matches!(
        applied.get(request.component).unwrap().data,
        EntityData::Assembly { .. }
    ));
    assert_eq!(
        applied.hierarchy().members[&request.component].len(),
        2 * outputs.len()
    );
    let metadata = paneling_pieces(applied).unwrap();
    for (output, piece) in outputs.iter().zip(&plan.pieces) {
        assert_eq!(paneling_source(applied, output.body), None);
        let panel = read_panel(applied, output.feature).unwrap();
        assert!(matches!(&panel.source, PanelSource::Rectangle { .. }));
        let resolved = resolve_panel(applied, session.parameters(), &panel).unwrap();
        let PanelShape::Box(panel) = resolved.shape else {
            panic!("expected ordinary installed rectangle")
        };
        assert_eq!(panel.origin, [10. + piece.u_mm, 20., 30. + piece.v_mm]);
        assert_eq!(
            [panel.length_mm, panel.width_mm, panel.thickness_mm],
            [piece.cover_length_mm, piece.cover_width_mm, 19.]
        );
        assert_eq!(metadata[&output.body], *piece);
    }
    let file = ProjectFile::new(applied.clone()).unwrap();
    assert!(file.capabilities().contains(PANELING_CAPABILITY));
    let mut bytes = vec![];
    project_file::write(&file, &mut bytes, Default::default()).unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    assert_eq!(paneling_pieces(&reopened.document).unwrap(), metadata);
    let saved = session.document().clone();
    let resized = &outputs[0];
    let mut panel = read_panel(&saved, resized.feature).unwrap();
    let PanelSource::Rectangle { width, .. } = &mut panel.source else {
        unreachable!("checked rectangle");
    };
    *width = length(130.);
    let mut entity = saved.get(resized.feature).unwrap().clone();
    let EntityData::Feature { definition, .. } = &mut entity.data else {
        unreachable!("checked feature");
    };
    *definition = panel.definition().unwrap();
    let edited = saved.edited(&[Mutation::Replace(entity)]).unwrap();
    let updated = paneling_pieces(&edited).unwrap();
    assert_eq!(updated.len(), metadata.len() - 1);
    assert!(!updated.contains_key(&resized.body));
    session.undo(1, actor()).unwrap();
    assert_eq!(session.document(), &document);
    session.redo(2, actor()).unwrap();
    assert_eq!(session.document(), &saved);
    assert!(prepare_paneling(&session, 0, actor(), &request).is_err());
}
